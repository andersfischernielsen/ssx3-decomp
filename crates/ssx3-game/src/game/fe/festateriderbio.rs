//! `src/fe/festateriderbio.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Frame;
pub(crate) use crate::game::wscript::wscriptman::p;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0018_3d08,
    cfestateubertrick_set_button_icon,
    "cFEStateUberTrick_SetButtonIcon",
)];

/// Direct calls through the generated function (which dispatches into the
/// replacement when one is installed).
pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const SOUND_MANAGER_REF_DTOR: Callee = Callee {
        addr: 0x002a_dee8,
        f: ee::s08::f_002adee8,
    };
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

/// `void cFEStateUberTrick_SetButtonIcon(self, Rect* rect)` (0x183d08): pass
/// the rect's size (scaled) to the icon widget, or hide it when there is no
/// rect.
pub fn cfestateubertrick_set_button_icon(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A1][0];
        c.swc1(20, frame.at(c, 0x40));
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        let no_rect = c.g[S0][0] == 0;
        c.mov_s(20, 12);
        if !no_rect {
            c.cycles += 33;
            c.g[V0][0] = Addr(p(r32(c, S1), 8)).lw(c);
            c.g[A1][0] = c.g[SP][0];
            c.g[A0][0] = Addr(p(r32(c, V0), 0xa0)).lh(c);
            c.g[V1][0] = Addr(p(r32(c, V0), 0xa4)).lw(c);
            let getpos = r32(c, V1);
            c.g[A0][0] = sx(p(r32(c, S1), r32(c, A0)));
            call_ptr(c, getpos, 0x0018_3d44)?;
            c.lwc1(4, p(r32(c, S0), 0xc));
            c.g[A1][0] = c.g[SP][0];
            c.lwc1(2, p(r32(c, S0), 0x14));
            c.lwc1(3, p(r32(c, S0), 0x10));
            c.lwc1(1, p(r32(c, S0), 0x18));
            c.g[AT][0] = 0x43800000;
            c.mtc1(1, 0);
            c.sub_s(2, 2, 3);
            c.sub_s(1, 1, 4);
            c.g[V1][0] = Addr(p(r32(c, S1), 8)).lw(c);
            c.mul_s(0, 20, 0);
            c.mul_s(1, 1, 0);
            c.mul_s(2, 2, 0);
            c.swc1(1, p(r32(c, SP), 4));
            c.swc1(2, r32(c, SP));
            c.g[A0][0] = Addr(p(r32(c, V1), 0xa8)).lh(c);
            c.g[V0][0] = Addr(p(r32(c, V1), 0xac)).lw(c);
            let setpos = r32(c, V0);
            c.g[A0][0] = sx(p(r32(c, S1), r32(c, A0)));
            call_ptr(c, setpos, 0x0018_3d90)?;
            c.g[V1][0] = Addr(p(r32(c, S1), 8)).lw(c);
            c.g[A1][0] = 1;
            c.g[A0][0] = Addr(p(r32(c, V1), 0x48)).lh(c);
            c.g[V0][0] = Addr(p(r32(c, V1), 0x4c)).lw(c);
            let show = r32(c, V0);
            c.g[A0][0] = sx(p(r32(c, S1), r32(c, A0)));
            call_ptr(c, show, 0x0018_3da8)?;
        } else {
            c.cycles += 7;
            c.g[V0][0] = Addr(p(r32(c, S1), 8)).lw(c);
            c.g[A1][0] = 0;
            c.g[A0][0] = Addr(p(r32(c, V0), 0x48)).lh(c);
            c.g[V1][0] = Addr(p(r32(c, V0), 0x4c)).lw(c);
            let show = r32(c, V1);
            c.g[A0][0] = sx(p(r32(c, S1), r32(c, A0)));
            call_ptr(c, show, 0x0018_3dc8)?;
        }
        c.lq(S0, frame.at(c, 0x30));
        c.cycles += 5;
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        c.lwc1(20, frame.at(c, 0x40));
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cFEStateRiderDetail_OnActivate.

// ---------------------------------------------------------------------------
// SndPlayParams_dtor.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes::vtable;

    use crate::difftest::DATA;

    pub(crate) use crate::game::ai::rider::tests::clear_2 as clear_3;
    pub(crate) use crate::game::sound::soundsys::tests::base_9 as base;

    pub(crate) use crate::game::sound::soundsys::tests::w;
    pub(crate) use crate::game::sound::soundsys::tests::wf;
    use ssx3_ee as ee;

    #[test]
    fn cfestateubertrick_set_button_icon_matches() {
        check(
            ee::s02::f_00183d08__generated,
            cfestateubertrick_set_button_icon,
            12,
            &|c, seed| {
                let mut r = base(c, seed, 0x183d08, 3);
                let this = DATA;
                clear_3(c, this, 0x400);
                c.g[A0][0] = this as u64;
                let rect = DATA + 0x200;
                clear_3(c, rect, 0x100);
                c.g[A1][0] = if seed % 3 == 0 { 0 } else { rect as u64 };
                c.f[12] = if seed % 2 == 0 {
                    1.0f32.to_bits()
                } else {
                    0.5f32.to_bits()
                };
                wf(c, rect + 0xc, 1.0);
                wf(c, rect + 0x10, 2.0);
                wf(c, rect + 0x14, 3.0);
                wf(c, rect + 0x18, 4.0);
                let vt = vtable(c, &mut r, &[0xa0, 0xa8, 0x48]);
                w(c, this + 8, vt);
            },
        );
    }

    use crate::difftest::fakes;
    use crate::game::main::loadscreens::tests::oc736_fake_call;
    use crate::game::main::loadscreens::tests::oc736_fixture;
    use crate::game::main::loadscreens::tests::FX_CTRL;
    use crate::game::main::loadscreens::tests::FX_IFVT;
    use crate::game::main::loadscreens::tests::FX_MAGIC;
    use std::sync::atomic::AtomicUsize;

    /// The rider-detail state (`this`), the popup / widget `item`, the UI
    /// manager chain and the screen object the lookups find.
    pub(crate) const OC827_THIS: u32 = DATA + 0x40_0000;

    pub(crate) const OC827_MGR: u32 = DATA + 0x40_2000;

    pub(crate) const OC827_OBJ: u32 = DATA + 0x40_3000;

    pub(crate) const OC827_VT: u32 = DATA + 0x40_4000;

    pub(crate) const OC827_SCR: u32 = DATA + 0x40_5000;

    pub(crate) const OC827_SVT: u32 = DATA + 0x40_6000;

    /// Gated fakes (gate: `FX_CTRL == FX_MAGIC`, written by `oc736_fixture`)
    /// for every callee with an override slot; with the gate off they run the
    /// body they replaced.
    macro_rules! oc827_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(FX_CTRL) != FX_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc736_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc827_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc827_fakes!(
        (
            oc827_fake_317670,
            OC827_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc827_fake_397cc0,
            OC827_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc827_fake_39c870,
            OC827_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc827_fake_182db8,
            OC827_PREV_182DB8,
            ee::s02::OVERRIDE_00182DB8,
            ee::s02::f_00182db8__generated,
            0x0018_2db8
        ),
        (
            oc827_fake_14dc80,
            OC827_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc827_fake_14dd58,
            OC827_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc827_fake_147488,
            OC827_PREV_147488,
            ee::s01::OVERRIDE_00147488,
            ee::s01::f_00147488__generated,
            0x0014_7488
        ),
        (
            oc827_fake_1a0570,
            OC827_PREV_1A0570,
            ee::s03::OVERRIDE_001A0570,
            ee::s03::f_001a0570__generated,
            0x001a_0570
        ),
        (
            oc827_fake_1a0508,
            OC827_PREV_1A0508,
            ee::s03::OVERRIDE_001A0508,
            ee::s03::f_001a0508__generated,
            0x001a_0508
        ),
        (
            oc827_fake_28b180,
            OC827_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc827_fake_28f140,
            OC827_PREV_28F140,
            ee::s07::OVERRIDE_0028F140,
            ee::s07::f_0028f140__generated,
            0x0028_f140
        ),
        (
            oc827_fake_1577a0,
            OC827_PREV_1577A0,
            ee::s01::OVERRIDE_001577A0,
            ee::s01::f_001577a0__generated,
            0x0015_77a0
        ),
        (
            oc827_fake_39e6b8,
            OC827_PREV_39E6B8,
            ee::s13::OVERRIDE_0039E6B8,
            ee::s13::f_0039e6b8__generated,
            0x0039_e6b8
        ),
        (
            oc827_fake_39d860,
            OC827_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc827_fake_186518,
            OC827_PREV_186518,
            ee::s02::OVERRIDE_00186518,
            ee::s02::f_00186518__generated,
            0x0018_6518
        ),
        (
            oc827_fake_1474a8,
            OC827_PREV_1474A8,
            ee::s01::OVERRIDE_001474A8,
            ee::s01::f_001474a8__generated,
            0x0014_74a8
        ),
        (
            oc827_fake_147138,
            OC827_PREV_147138,
            ee::s01::OVERRIDE_00147138,
            ee::s01::f_00147138__generated,
            0x0014_7138
        ),
        (
            oc827_fake_416810,
            OC827_PREV_416810,
            ee::s15::OVERRIDE_00416810,
            ee::s15::f_00416810__generated,
            0x0041_6810
        ),
        (
            oc827_fake_1831d0,
            OC827_PREV_1831D0,
            ee::s02::OVERRIDE_001831D0,
            ee::s02::f_001831d0__generated,
            0x0018_31d0
        ),
        (
            oc827_fake_317d70,
            OC827_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc827_fake_1cd088,
            OC827_PREV_1CD088,
            ee::s04::OVERRIDE_001CD088,
            ee::s04::f_001cd088__generated,
            0x001c_d088
        ),
        (
            oc827_fake_1ce3c8,
            OC827_PREV_1CE3C8,
            ee::s04::OVERRIDE_001CE3C8,
            ee::s04::f_001ce3c8__generated,
            0x001c_e3c8
        ),
        (
            oc827_fake_1ce408,
            OC827_PREV_1CE408,
            ee::s04::OVERRIDE_001CE408,
            ee::s04::f_001ce408__generated,
            0x001c_e408
        ),
        (
            oc827_fake_147170,
            OC827_PREV_147170,
            ee::s01::OVERRIDE_00147170,
            ee::s01::f_00147170__generated,
            0x0014_7170
        ),
        (
            oc827_fake_1cb418,
            OC827_PREV_1CB418,
            ee::s04::OVERRIDE_001CB418,
            ee::s04::f_001cb418__generated,
            0x001c_b418
        ),
        (
            oc827_fake_1a1cd0,
            OC827_PREV_1A1CD0,
            ee::s03::OVERRIDE_001A1CD0,
            ee::s03::f_001a1cd0__generated,
            0x001a_1cd0
        ),
        (
            oc827_fake_39f400,
            OC827_PREV_39F400,
            ee::s13::OVERRIDE_0039F400,
            ee::s13::f_0039f400__generated,
            0x0039_f400
        ),
        (
            oc827_fake_1887a0,
            OC827_PREV_1887A0,
            ee::s02::OVERRIDE_001887A0,
            ee::s02::f_001887a0__generated,
            0x0018_87a0
        ),
        (
            oc827_fake_39f320,
            OC827_PREV_39F320,
            ee::s13::OVERRIDE_0039F320,
            ee::s13::f_0039f320__generated,
            0x0039_f320
        ),
        (
            oc827_fake_39e318,
            OC827_PREV_39E318,
            ee::s13::OVERRIDE_0039E318,
            ee::s13::f_0039e318__generated,
            0x0039_e318
        ),
        (
            oc827_fake_3180b8,
            OC827_PREV_3180B8,
            ee::s10::OVERRIDE_003180B8,
            ee::s10::f_003180b8__generated,
            0x0031_80b8
        ),
        (
            oc827_fake_398380,
            OC827_PREV_398380,
            ee::s13::OVERRIDE_00398380,
            ee::s13::f_00398380__generated,
            0x0039_8380
        ),
        (
            oc827_fake_15a478,
            OC827_PREV_15A478,
            ee::s01::OVERRIDE_0015A478,
            ee::s01::f_0015a478__generated,
            0x0015_a478
        ),
        (
            oc827_fake_397840,
            OC827_PREV_397840,
            ee::s13::OVERRIDE_00397840,
            ee::s13::f_00397840__generated,
            0x0039_7840
        ),
        (
            oc827_fake_3978f0,
            OC827_PREV_3978F0,
            ee::s13::OVERRIDE_003978F0,
            ee::s13::f_003978f0__generated,
            0x0039_78f0
        ),
    );

    /// The common machine: fake hooks, the fakes' gate, the world, the
    /// back-end interface (`0x14dd58` answers `FX_IFACE`, whose vtable has the
    /// methods at +8 and +0x10 as fake calls) and a clean object page.
    pub(crate) fn oc827_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32) {
        oc827_install_fakes();
        let _ = oc736_fixture(c, seed, salt, calls);
        c.bus.write16(FX_IFVT + 0x10, 0x10 * (seed % 3) as u16);
        c.bus.write32(FX_IFVT + 0x14, fakes::FAKE + 0x30);
        c.bus.write8(OC827_THIS + 0x44, seed as u8);
        c.bus.write32(OC827_THIS + 0x10, OC827_MGR);
        c.bus.write32(OC827_MGR, OC827_OBJ);
        c.bus.write32(OC827_OBJ + 4, OC827_VT);
        c.bus.write32(OC827_SCR + 8, OC827_SVT);
        c.bus.write16(OC827_SVT + 0x48, 0x10 * (seed % 3) as u16);
        c.bus.write32(OC827_SVT + 0x4c, fakes::FAKE + 0x40);
    }
}
