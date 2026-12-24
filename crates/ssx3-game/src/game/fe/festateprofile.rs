//! `src/fe/festateprofile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees, under the names the generated bodies give them.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// `cFEStateProfileLoad_v38` (0x18f0b8): when the profile mode is not 2,
// toggle the two option widgets (`on` selects `!on`) and remember the state.

// ---------------------------------------------------------------------------
// 0x0018eb40 FEScreenSelectProfile_OnWidgetAction
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    use crate::difftest::Rng;
    use crate::difftest::fakes;

    use std::collections::BTreeSet;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    // Fixture objects, all in DATA+0x240000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).
    pub(crate) const OC843_CTRL: u32 = DATA + 0x24_0000;

    pub(crate) const OC843_MAGIC: u32 = 0x4f43_3834;

    pub(crate) const OC843_SELF: u32 = DATA + 0x24_1000;

    pub(crate) const OC843_SELF_VT: u32 = DATA + 0x24_2000;

    pub(crate) const OC843_UI: u32 = DATA + 0x24_3000;

    pub(crate) const OC843_MP: u32 = DATA + 0x24_4000;

    pub(crate) const OC843_MC: u32 = DATA + 0x24_5000;

    pub(crate) const OC843_MC_VT: u32 = DATA + 0x24_6000;

    pub(crate) const OC843_WIDGET: u32 = DATA + 0x24_7000;

    pub(crate) const OC843_WIDGET_VT: u32 = DATA + 0x24_8000;

    pub(crate) const OC843_APP: u32 = DATA + 0x24_9000;

    /// Per-callee result lists: 0x80 bytes per `target & 0xfff`.
    pub(crate) const OC843_MAIL: u32 = DATA + 0x28_0000;

    /// Self's vtable: `displayFileOK`, `triggerDisplayState`, `setMenuHighlight`.
    pub(crate) const OC843_SELF_SLOTS: [u32; 3] = [0x150, 0x118, 0x158];

    /// The memory card's vtable: `IsAvailable`, `IsFormatted`, `IsActionable`,
    /// `IsFileSlotDisabled`, `HasFileName`, `GetTitleString`, `GetFileDate`,
    /// `GetFileTime`.
    pub(crate) const OC843_MC_SLOTS: [u32; 8] =
        [0x1a8, 0x1b8, 0x1b0, 0x210, 0x218, 0x70, 0x78, 0x80];

    /// A text widget's vtable: `setStatic`, `setVisible`, `setUseStaticColour`.
    pub(crate) const OC843_WIDGET_SLOTS: [u32; 3] = [0x40, 0x48, 0xc8];

    /// The mailbox of the callee at `target`: `[count, next, v0 values...]`.
    pub(crate) fn oc843_mail(target: u32) -> u32 {
        OC843_MAIL + (target & 0xfff) * 0x80
    }

    /// Make the callee at `target` return `vals` in turn (cycling) in `v0`.
    pub(crate) fn oc843_force(c: &mut Cpu, target: u32, vals: &[u64]) {
        assert!(vals.len() <= 14);
        let m = oc843_mail(target);
        c.bus.write64(m, vals.len() as u64);
        c.bus.write64(m + 8, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(m + 16 + 8 * i as u32, *v);
        }
    }

    /// A fake callee: logs the call like `fakes::fake_call`, then returns the
    /// next forced result of its mailbox, unless the call unwound.
    pub(crate) fn oc843_fake_call(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        let m = oc843_mail(target);
        let n = c.bus.read64(m);
        if c.pc == ra && n != 0 {
            let i = c.bus.read64(m + 8);
            c.g[V0][0] = c.bus.read64(m + 16 + 8 * (i % n) as u32);
            c.bus.write64(m + 8, i + 1);
        }
    }

    /// The machine's miss hook (vtable slots pointing at `FAKE`).
    pub(crate) fn oc843_miss(c: &mut Cpu, target: u32) {
        oc843_fake_call(c, target);
    }

    macro_rules! oc843_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC843_CTRL) != OC843_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc843_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc843_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc843_fakes!(
        (
            oc843_fake_227f80,
            OC843_PREV_227F80,
            ee::s05::OVERRIDE_00227F80,
            ee::s05::f_00227f80__generated,
            0x0022_7f80
        ),
        (
            oc843_fake_1d8240,
            OC843_PREV_1D8240,
            ee::s04::OVERRIDE_001D8240,
            ee::s04::f_001d8240__generated,
            0x001d_8240
        ),
        (
            oc843_fake_241710,
            OC843_PREV_241710,
            ee::s06::OVERRIDE_00241710,
            ee::s06::f_00241710__generated,
            0x0024_1710
        ),
        (
            oc843_fake_317670,
            OC843_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc843_fake_39d860,
            OC843_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc843_fake_3a0d00,
            OC843_PREV_3A0D00,
            ee::s13::OVERRIDE_003A0D00,
            ee::s13::f_003a0d00__generated,
            0x003a_0d00
        ),
        (
            oc843_fake_3a0e90,
            OC843_PREV_3A0E90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated,
            0x003a_0e90
        ),
        (
            oc843_fake_417828,
            OC843_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc843_fake_1d97e0,
            OC843_PREV_1D97E0,
            ee::s04::OVERRIDE_001D97E0,
            ee::s04::f_001d97e0__generated,
            0x001d_97e0
        ),
    );

    /// Vtable slot `off` of `vt`: a random `this` delta, the method a fake
    /// whose mailbox key is its own address.
    pub(crate) fn oc843_slot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32) {
        let delta = (r.next_u32() % 9) * 4;
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE + off + 4);
    }

    /// The fake address of the method in vtable slot `off`.
    pub(crate) fn oc843_method(off: u32) -> u32 {
        fakes::FAKE + off + 4
    }

    /// `n` random 0/1 results, 1 with the chance `(m - 1) / m`.
    pub(crate) fn oc843_bits(r: &mut Rng, n: usize, m: u32) -> Vec<u64> {
        (0..n).map(|_| (r.next_u32() % m != 0) as u64).collect()
    }

    /// The screen, the card manager and its card, all methods fakes with
    /// forced results; every seed a different mix of card states.
    pub(crate) fn oc843_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x18_f2b8, 48);
        c.hooks.miss = oc843_miss;
        oc843_install_fakes();
        c.bus.write32(OC843_CTRL, OC843_MAGIC);
        c.pc = 0x0018_f2b8;
        c.g[A0][0] = sx(OC843_SELF);

        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC843_APP);
        let action = match r.next_u32() % 3 {
            0 => 2,
            n => n - 1,
        };
        c.bus.write32(GAME_GP.wrapping_sub(0x1b08), action);
        for i in 0..4 {
            c.bus.write32(0x004c_66c8 + 4 * i, r.next_u32());
        }

        c.bus.write32(OC843_SELF + 8, OC843_SELF_VT);
        c.bus.write32(OC843_SELF + 0x40, OC843_UI);
        let status = if r.next_u32() % 2 == 0 {
            3
        } else {
            r.next_u32() % 5
        };
        c.bus.write32(OC843_SELF + 0x214, status);
        for off in OC843_SELF_SLOTS {
            oc843_slot(c, &mut r, OC843_SELF_VT, off);
        }
        c.bus.write32(OC843_MP + 0x428, r.next_u32() % 4);
        c.bus.write32(OC843_MP + 0x434, OC843_MC);
        c.bus.write32(OC843_MC, OC843_MC_VT);
        for off in OC843_MC_SLOTS {
            oc843_slot(c, &mut r, OC843_MC_VT, off);
        }
        c.bus.write32(OC843_WIDGET + 8, OC843_WIDGET_VT);
        for off in OC843_WIDGET_SLOTS {
            oc843_slot(c, &mut r, OC843_WIDGET_VT, off);
        }

        oc843_force(c, 0x0022_7f80, &[OC843_MP as u64]);
        oc843_force(c, 0x0039_d860, &[OC843_WIDGET as u64]);
        // displayFileOK: a few answers in turn (RefreshSlots reads it too).
        let n = 1 + (r.next_u32() % 3) as usize;
        let ok = oc843_bits(&mut r, n, 3);
        oc843_force(c, oc843_method(0x150), &ok);
        // IsAvailable: constant, so that RefreshSlots (called when there is
        // no card) cannot recurse back into the function.
        let avail = (r.next_u32() % 4 != 0) as u64;
        oc843_force(c, oc843_method(0x1a8), &[avail]);
        // checkNextAvailableDevice: -1 (none) or a device, left then right.
        let next: Vec<u64> = (0..2)
            .map(|_| if r.next_u32() % 2 == 0 { u64::MAX } else { 3 })
            .collect();
        oc843_force(c, 0x001d_97e0, &next);
        let has = oc843_bits(&mut r, 6, 2);
        oc843_force(c, oc843_method(0x218), &has);
        let disabled = oc843_bits(&mut r, 6, 2);
        oc843_force(c, oc843_method(0x210), &disabled);
        let formatted = oc843_bits(&mut r, 6, 4);
        oc843_force(c, oc843_method(0x1b8), &formatted);
        let actionable = oc843_bits(&mut r, 6, 3);
        oc843_force(c, oc843_method(0x1b0), &actionable);
    }

    /// The fixture reaches the function's branches: the no-card message, the
    /// screen state change, titles, static colours, dates and times, both
    /// arrows, and unwinds.
    #[test]
    fn fe_profile_load_refresh_profile_list_fixture_paths() {
        let generated: GuestFn = ee::s02::f_0018f2b8__generated;
        let mut targets = BTreeSet::new();
        let mut counts = BTreeSet::new();
        let mut unwinds = 0;
        for seed in 0..300 {
            let mut c = crate::difftest::fresh();
            oc843_setup(&mut c, seed);
            generated(&mut c);
            unwinds += (c.pc & 0xffff_0000 == 0xdead_0000) as u32;
            let n = c.bus.read32(fakes::LOG_COUNT);
            counts.insert(n);
            for i in 0..n {
                targets.insert(c.bus.read32(fakes::LOG_START + 0x220 * i));
            }
        }
        for t in [
            0x001d_8240,
            0x0024_1710,
            0x001d_97e0,
            0x003a_0e90,
            0x0041_7828,
            oc843_method(0x118),
            oc843_method(0x158),
            oc843_method(0x40),
            oc843_method(0x48),
            oc843_method(0xc8),
            oc843_method(0x70),
            oc843_method(0x78),
            oc843_method(0x80),
        ] {
            assert!(targets.contains(&t), "never called: {t:#x}");
        }
        assert!(counts.len() >= 15, "call counts {counts:?}");
        assert!(unwinds > 20, "unwinds {unwinds}");
    }

    // Layout of the fixture (all below DATA + 0x100000, the fakes' log).

    macro_rules! oc844_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC844_CTRL) != OC844_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc844_fake_call(c, $addr, $idx);
                }
            )*
        };
    }

    oc844_fakes!();
}
