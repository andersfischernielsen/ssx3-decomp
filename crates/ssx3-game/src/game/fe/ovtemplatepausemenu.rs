//! `src/fe/ovtemplatepausemenu.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::guest::Addr;
#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Memory helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lw(c)
}

#[inline(always)]
pub(crate) fn sw(c: &mut Cpu, a: u32, v: u64) {
    Addr(a).sw(c, v);
}

// ---------------------------------------------------------------------------
// Pause-menu template initialisers (five modes, same shape).

// ---------------------------------------------------------------------------
// Pause menu.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::elf_image;
    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    /// `D_0048DCD4`: the immutable empty `cBXString` buffer.
    pub(crate) const EMPTY: u32 = 0x0048_dcd4;

    /// `D_004A3E90`: the global empty-`cBXString` pointer (`gp+0xda0`).
    pub(crate) const EMPTY_PTR: u32 = 0x004a_3e90;

    /// Scrambled registers, fake hooks, a game-like `gp`, the BELibrary dummy
    /// and the static empty string the string code compares against.
    pub(crate) fn setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x1000);
        c.bus.write32(GAME_GP.wrapping_sub(0x1efc), 0);
        c.bus.write32(EMPTY_PTR, EMPTY);
        c.bus.write32(EMPTY - 0xc, 0xffff_ffff);
        c.bus.write32(EMPTY - 8, 0);
        c.bus.write32(EMPTY, 0);
        r
    }

    // -------------------------------------------------------- pause-menu modes

    // ----------------------------------------------------------- pause menu

    use std::sync::atomic::AtomicUsize;

    /// Gate word of this module's callee fakes (in the machine's RAM): the
    /// fakes only act when it holds `OC982_MAGIC`, so other tests that reach
    /// the same override slots run the real callees.
    pub(crate) const OC982_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const OC982_MAGIC: u32 = 0x9820_c0de;

    /// The overlay object (`a0`).
    pub(crate) const OC982_SELF: u32 = DATA + 0x5_0000;

    /// The world (`gp - 0x848`) and what hangs off it.
    pub(crate) const OC982_WORLD: u32 = DATA + 0x6_0000;

    pub(crate) const OC982_GAME: u32 = DATA + 0x6_1000;

    pub(crate) const OC982_IFACE: u32 = DATA + 0x6_2000;

    pub(crate) const OC982_IFACE_VT: u32 = DATA + 0x6_3000;

    pub(crate) const OC982_MODEMAN: u32 = DATA + 0x6_4000;

    /// The callee fakes: a call logs everything the caller set up (so the
    /// register dance is compared) and returns a pointer, or 0 where the
    /// seed's zero mask says so.
    pub(crate) fn oc982_fake_call(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let mask = c.bus.read64(OC982_CTRL + 8);
        if n < 64 && (mask >> n) & 1 == 1 {
            c.g[V0][0] = 0;
        }
    }

    macro_rules! oc982_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC982_CTRL) != OC982_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc982_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc982_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc982_fakes!(
        (
            oc982_fake_00144be0,
            OC982_PREV_00144BE0,
            ee::s01::OVERRIDE_00144BE0,
            ee::s01::f_00144be0__generated,
            0x00144be0
        ),
        (
            oc982_fake_00144bf0,
            OC982_PREV_00144BF0,
            ee::s01::OVERRIDE_00144BF0,
            ee::s01::f_00144bf0__generated,
            0x00144bf0
        ),
        (
            oc982_fake_00145750,
            OC982_PREV_00145750,
            ee::s01::OVERRIDE_00145750,
            ee::s01::f_00145750__generated,
            0x00145750
        ),
        (
            oc982_fake_00146a70,
            OC982_PREV_00146A70,
            ee::s01::OVERRIDE_00146A70,
            ee::s01::f_00146a70__generated,
            0x00146a70
        ),
        (
            oc982_fake_00146e98,
            OC982_PREV_00146E98,
            ee::s01::OVERRIDE_00146E98,
            ee::s01::f_00146e98__generated,
            0x00146e98
        ),
        (
            oc982_fake_0014a080,
            OC982_PREV_0014A080,
            ee::s01::OVERRIDE_0014A080,
            ee::s01::f_0014a080__generated,
            0x0014a080
        ),
        (
            oc982_fake_0014dc80,
            OC982_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014dc80
        ),
        (
            oc982_fake_0014dd58,
            OC982_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014dd58
        ),
        (
            oc982_fake_0014ee58,
            OC982_PREV_0014EE58,
            ee::s01::OVERRIDE_0014EE58,
            ee::s01::f_0014ee58__generated,
            0x0014ee58
        ),
        (
            oc982_fake_0014eec8,
            OC982_PREV_0014EEC8,
            ee::s01::OVERRIDE_0014EEC8,
            ee::s01::f_0014eec8__generated,
            0x0014eec8
        ),
        (
            oc982_fake_00155130,
            OC982_PREV_00155130,
            ee::s01::OVERRIDE_00155130,
            ee::s01::f_00155130__generated,
            0x00155130
        ),
        (
            oc982_fake_00155190,
            OC982_PREV_00155190,
            ee::s01::OVERRIDE_00155190,
            ee::s01::f_00155190__generated,
            0x00155190
        ),
        (
            oc982_fake_00155208,
            OC982_PREV_00155208,
            ee::s01::OVERRIDE_00155208,
            ee::s01::f_00155208__generated,
            0x00155208
        ),
        (
            oc982_fake_00157b08,
            OC982_PREV_00157B08,
            ee::s01::OVERRIDE_00157B08,
            ee::s01::f_00157b08__generated,
            0x00157b08
        ),
        (
            oc982_fake_00195ff0,
            OC982_PREV_00195FF0,
            ee::s02::OVERRIDE_00195FF0,
            ee::s02::f_00195ff0__generated,
            0x00195ff0
        ),
        (
            oc982_fake_001f8df8,
            OC982_PREV_001F8DF8,
            ee::s04::OVERRIDE_001F8DF8,
            ee::s04::f_001f8df8__generated,
            0x001f8df8
        ),
        (
            oc982_fake_001fd190,
            OC982_PREV_001FD190,
            ee::s04::OVERRIDE_001FD190,
            ee::s04::f_001fd190__generated,
            0x001fd190
        ),
        (
            oc982_fake_0020a1a8,
            OC982_PREV_0020A1A8,
            ee::s05::OVERRIDE_0020A1A8,
            ee::s05::f_0020a1a8__generated,
            0x0020a1a8
        ),
        (
            oc982_fake_0020a380,
            OC982_PREV_0020A380,
            ee::s05::OVERRIDE_0020A380,
            ee::s05::f_0020a380__generated,
            0x0020a380
        ),
        (
            oc982_fake_0020ab50,
            OC982_PREV_0020AB50,
            ee::s05::OVERRIDE_0020AB50,
            ee::s05::f_0020ab50__generated,
            0x0020ab50
        ),
        (
            oc982_fake_0020d110,
            OC982_PREV_0020D110,
            ee::s05::OVERRIDE_0020D110,
            ee::s05::f_0020d110__generated,
            0x0020d110
        ),
        (
            oc982_fake_0020d190,
            OC982_PREV_0020D190,
            ee::s05::OVERRIDE_0020D190,
            ee::s05::f_0020d190__generated,
            0x0020d190
        ),
        (
            oc982_fake_00231ab8,
            OC982_PREV_00231AB8,
            ee::s06::OVERRIDE_00231AB8,
            ee::s06::f_00231ab8__generated,
            0x00231ab8
        ),
        (
            oc982_fake_00258790,
            OC982_PREV_00258790,
            ee::s06::OVERRIDE_00258790,
            ee::s06::f_00258790__generated,
            0x00258790
        ),
        (
            oc982_fake_00289b70,
            OC982_PREV_00289B70,
            ee::s07::OVERRIDE_00289B70,
            ee::s07::f_00289b70__generated,
            0x00289b70
        ),
        (
            oc982_fake_00289bb8,
            OC982_PREV_00289BB8,
            ee::s07::OVERRIDE_00289BB8,
            ee::s07::f_00289bb8__generated,
            0x00289bb8
        ),
        (
            oc982_fake_0028b180,
            OC982_PREV_0028B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028b180
        ),
        (
            oc982_fake_00294f78,
            OC982_PREV_00294F78,
            ee::s08::OVERRIDE_00294F78,
            ee::s08::f_00294f78__generated,
            0x00294f78
        ),
        (
            oc982_fake_002c2508,
            OC982_PREV_002C2508,
            ee::s08::OVERRIDE_002C2508,
            ee::s08::f_002c2508__generated,
            0x002c2508
        ),
        (
            oc982_fake_002c2540,
            OC982_PREV_002C2540,
            ee::s08::OVERRIDE_002C2540,
            ee::s08::f_002c2540__generated,
            0x002c2540
        ),
        (
            oc982_fake_002c26d0,
            OC982_PREV_002C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002c26d0
        ),
        (
            oc982_fake_00317670,
            OC982_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x00317670
        ),
        (
            oc982_fake_00317d70,
            OC982_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x00317d70
        ),
        (
            oc982_fake_00397cc0,
            OC982_PREV_00397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x00397cc0
        ),
        (
            oc982_fake_0039b960,
            OC982_PREV_0039B960,
            ee::s13::OVERRIDE_0039B960,
            ee::s13::f_0039b960__generated,
            0x0039b960
        ),
        (
            oc982_fake_0039c778,
            OC982_PREV_0039C778,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039c778
        ),
        (
            oc982_fake_0039c870,
            OC982_PREV_0039C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039c870
        ),
        (
            oc982_fake_0039d860,
            OC982_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039d860
        ),
        (
            oc982_fake_0039e8b8,
            OC982_PREV_0039E8B8,
            ee::s13::OVERRIDE_0039E8B8,
            ee::s13::f_0039e8b8__generated,
            0x0039e8b8
        ),
        (
            oc982_fake_0039e948,
            OC982_PREV_0039E948,
            ee::s13::OVERRIDE_0039E948,
            ee::s13::f_0039e948__generated,
            0x0039e948
        ),
        (
            oc982_fake_0039f190,
            OC982_PREV_0039F190,
            ee::s13::OVERRIDE_0039F190,
            ee::s13::f_0039f190__generated,
            0x0039f190
        ),
        (
            oc982_fake_0039f320,
            OC982_PREV_0039F320,
            ee::s13::OVERRIDE_0039F320,
            ee::s13::f_0039f320__generated,
            0x0039f320
        ),
        (
            oc982_fake_003a0c50,
            OC982_PREV_003A0C50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a0c50
        ),
        (
            oc982_fake_003a0d00,
            OC982_PREV_003A0D00,
            ee::s13::OVERRIDE_003A0D00,
            ee::s13::f_003a0d00__generated,
            0x003a0d00
        ),
        (
            oc982_fake_003a0e90,
            OC982_PREV_003A0E90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated,
            0x003a0e90
        ),
        (
            oc982_fake_003a1000,
            OC982_PREV_003A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a1000
        ),
        (
            oc982_fake_004139f8,
            OC982_PREV_004139F8,
            ee::s15::OVERRIDE_004139F8,
            ee::s15::f_004139f8__generated,
            0x004139f8
        ),
        (
            oc982_fake_00416210,
            OC982_PREV_00416210,
            ee::s15::OVERRIDE_00416210,
            ee::s15::f_00416210__generated,
            0x00416210
        ),
        (
            oc982_fake_00417828,
            OC982_PREV_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x00417828
        ),
    );

    /// A test machine with the game image (jump tables, `.lit4`), the callee
    /// fakes armed, and a per-seed zero mask for the fakes' results.
    pub(crate) fn oc982_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        elf_image(c);
        oc982_install_fakes();
        c.bus.write32(OC982_CTRL, OC982_MAGIC);
        let noise = |r: &mut Rng| (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        let mask = match seed % 5 {
            0 => 0,
            1 => u64::MAX,
            _ => noise(&mut r) & noise(&mut r),
        };
        c.bus.write64(OC982_CTRL + 8, mask);
        r
    }

    /// The world with the interface object whose vtable the front end calls
    /// through (`world+0x8c -> +4 -> +0x20 / +0x24`), the game (`+0x84`) and
    /// the game-mode manager (`+0xc0`).
    pub(crate) fn oc982_world(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC982_WORLD);
        c.bus.write32(OC982_WORLD + 0x84, OC982_GAME);
        c.bus.write32(OC982_WORLD + 0x8c, OC982_IFACE);
        c.bus.write32(OC982_IFACE + 4, OC982_IFACE_VT);
        c.bus
            .write16(OC982_IFACE_VT + 0x20, (r.next_u32() % 64 * 4) as u16);
        c.bus.write32(OC982_IFACE_VT + 0x24, fakes::FAKE);
        c.bus.write32(OC982_WORLD + 0xc0, OC982_MODEMAN);
        c.bus.write32(OC982_WORLD + 0x78, DATA + 0x6_5000);
    }

    /// The distinct cycle totals the generated body takes over the seeds
    /// (a path count: the fixtures must reach different arms).
    pub(crate) fn oc982_path_count(
        generated: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) -> usize {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        seen.len()
    }

    // -- 0x001f8168 OVScreenPauseFreeride_Init -------------------------------

    // -- 0x001f8948 OVScreenPauseFreeride_OnWidgetAction ---------------------
}
