//! `src/fe/festatelodge.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Flow;
use crate::call::Frame;

pub(crate) use crate::game::fe::fepopupmisc::oc969_sw_reg;

pub(crate) use crate::game::sound::bankmonitor::p;
use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x001f_3790, cfe_state_lodge_init, "cFEStateLodge_Init"),
    (
        0x001f_4218,
        cfe_state_lodge_rider_detail_on_widget_created,
        "cFEStateLodgeRiderDetail_OnWidgetCreated",
    ),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// `void cFEStateLodge_Init(self)` (0x1f3790): create the lodge screen, play
/// its first frame, select the lodge bank and start its music.
pub fn cfe_state_lodge_init(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S1, 0x10);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0);
        let this = c.g[A0][0];
        c.g[S1][0] = this;
        c.g[A0][0] = 0x4a0000;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2318));
        c.g[S0][0] = Addr(p(this as u32, 0x10)).lw(c);
        call_ptr(c, 0x0031_7670, 0x001f_37b4)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S1][0];
        c.g[A3][0] = 0;
        call_ptr(c, 0x0039_7cc0, 0x001f_37c8)?;
        let missing = c.g[V0][0] == 0;
        c.sw(p(c.g[S1][0] as u32, 0x40), c.g[V0][0]);
        if !missing {
            c.cycles += 4;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            call_ptr(c, 0x0039_c870, 0x001f_37e0)?;
        }
        c.cycles += 24;
        call_ptr(c, 0x0014_dc80, 0x001f_37e8)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
        call_ptr(c, 0x0014_dd58, 0x001f_37f4)?;
        c.g[A1][0] = Addr(p(c.g[S1][0] as u32, 0x44)).lb(c);
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0014_74c8, 0x001f_3800)?;
        c.sw(p(c.g[S1][0] as u32, 0x48), c.g[V0][0]);
        c.g[V0][0] = 0x440000;
        c.sw(p(c.g[V0][0] as u32, 0x1b14), 0);
        call_ptr(c, 0x0028_b180, 0x001f_3810)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
        call_ptr(c, 0x0028_f140, 0x001f_381c)?;
        c.g[V0][0] = 0x12;
        c.sw(p(c.g[S1][0] as u32, 0x54), 0);
        c.sw(p(c.g[S1][0] as u32, 0x50), c.g[V0][0]);
        c.sw(p(c.g[S1][0] as u32, 0x4c), 0);
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// FE state: lodge rider detail.

/// One name test of `cFEStateLodgeRiderDetail_OnWidgetCreated`: the name hash
/// of `0x470000 - off` (a call to `0x317670`, returning to `ret_addr`) is
/// compared with the state's `+0x38` word. On a match `code` is stored at
/// `+0x18` (3 cycles) and true is returned.
pub(crate) fn oc969_widget_name_test(
    c: &mut Cpu,
    off: u32,
    ret_addr: u32,
    code: u64,
) -> Result<bool, crate::call::Unwound> {
    c.g[A0][0] = 0x47_0000;
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(off));
    call_ptr(c, 0x0031_7670, ret_addr)?;
    let matched = c.g[S0][0] == c.g[V0][0];
    c.g[A0][0] = 0x47_0000;
    if matched {
        c.cycles += 3;
        c.g[V0][0] = code;
        let store_at = (c.g[S1][0] as u32).wrapping_add(0x18);
        oc969_sw_reg(c, store_at, V0);
    }
    Ok(matched)
}

/// `cFEStateLodgeRiderDetail_OnWidgetCreated` (0x001f4218): picks the
/// widget's code from its name hash. The state's name hash (`+0x38`) is
/// compared with the hashes of seven fixed names; the first match stores its
/// code at `+0x18`. With no match among the first seven, the eighth name
/// selects the rider's stat block and fills the stat fields from the
/// interface.
pub fn cfe_state_lodge_rider_detail_on_widget_created(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S1, 0x10);
        frame.save_ra(c, 0x00);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S0, 0x20);
        c.g[S0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x38)).lw(c);
        'e0: {
            'e1: {
                if oc969_widget_name_test(c, 0x0000_10b0, 0x001f_423c, 0x9)? {
                    break 'e1;
                }
                c.cycles += 4;
                if oc969_widget_name_test(c, 0x0000_10a0, 0x001f_4258, 0xa)? {
                    break 'e1;
                }
                c.cycles += 4;
                if oc969_widget_name_test(c, 0x0000_1090, 0x001f_4274, 0xb)? {
                    break 'e1;
                }
                c.cycles += 4;
                if oc969_widget_name_test(c, 0x0000_1080, 0x001f_4290, 0xc)? {
                    break 'e1;
                }
                c.cycles += 4;
                if oc969_widget_name_test(c, 0x0000_1070, 0x001f_42ac, 0xd)? {
                    break 'e1;
                }
                c.cycles += 4;
                if oc969_widget_name_test(c, 0x0000_1060, 0x001f_42c8, 0xe)? {
                    break 'e1;
                }
                c.cycles += 4;
                if oc969_widget_name_test(c, 0x0000_1050, 0x001f_42e4, 0xf)? {
                    break 'e1;
                }
                c.cycles += 4;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1040));
                call_ptr(c, 0x0031_7670, 0x001f_4300)?;
                if c.g[S0][0] != c.g[V0][0] {
                    frame.restore(c, S0, 0x20);
                    break 'e0;
                }
                c.cycles += 25;
                call_ptr(c, 0x0014_dc80, 0x001f_4310)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0x1;
                call_ptr(c, 0x0014_dd58, 0x001f_431c)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = 0;
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0014_6e98, 0x001f_432c)?;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0014_7398, 0x001f_4338)?;
                c.g[S0][0] = sx((c.g[V0][0] as u32) << 24);
                c.g[S0][0] = sx(((c.g[S0][0] as u32) as i32 >> 24) as u32);
                call_ptr(c, 0x0014_dc80, 0x001f_4344)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0x2;
                call_ptr(c, 0x0014_dd58, 0x001f_4350)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = 0;
                call_ptr(c, 0x0014_eec8, 0x001f_4360)?;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x003a_0c50, 0x001f_436c)?;
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x20);
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0x00);
        frame.close(c);
        Ok(())
    })
}

/// `UIState_ctor` (0x39e2a0), called through the function table.
pub(crate) const UISTATE_CTOR_ADDR: u32 = 0x0039_e2a0;

/// The shape of the four `cFEState*_ctor_2` constructors (14 cycles): a
/// 0x20 frame holding `s0` and `ra`, `UIState_ctor(this, 0)` through the
/// function table returning to `ret`, then the vtable word `vtable` stored at
/// `this + 8`. `this` is read back from `s0` after the call.
pub(crate) fn fe_state_ctor_2_body(c: &mut Cpu, ret: u32, vtable: u32) -> Flow {
    c.cycles += 14;
    let frame = Frame::open(c, 0x20);
    c.g[A1][0] = 0;
    frame.save(c, S0, 0x10);
    frame.save_ra(c, 0);
    c.g[S0][0] = c.g[A0][0];
    call_ptr(c, UISTATE_CTOR_ADDR, ret)?;
    c.g[V0][0] = c.g[S0][0];
    c.g[V1][0] = sx(vtable);
    frame.restore_ra(c, 0);
    let this = c.g[S0][0] as u32;
    let value = c.g[V1][0];
    Addr(this.wrapping_add(8)).sw(c, value);
    frame.restore(c, S0, 0x10);
    frame.close(c);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes::machine;
    use crate::difftest::DATA;

    pub(crate) use crate::game::be::beprepoststate::tests::w;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_15 as base;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ2_4 as OBJ2;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ3_2 as OBJ3;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ_4 as OBJ;

    use ssx3_ee as ee;

    /// A screen-owning state: engine at +0x10, a screen created or not.
    pub(crate) fn screen_init(c: &mut Cpu, seed: u32, salt: u64) {
        let _ = base(c, seed, salt, 2);
        c.g[A0][0] = OBJ as u64;
        w(c, OBJ + 0x10, OBJ2);
        w(c, OBJ + 0x40, 0);
        w(c, OBJ + 0x44, (seed % 4) as u32);
        w(c, OBJ2 + 0x10, OBJ3);
    }

    #[test]
    fn cfe_state_lodge_init_matches() {
        check(
            ee::s04::f_001f3790__generated,
            cfe_state_lodge_init,
            6,
            &|c, seed| screen_init(c, seed, 0x001f_3790),
        );
    }

    use crate::difftest::fakes;
    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::fepopupmisc::tests::oc969_setup;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate word of this module's fakes: only machines holding the magic here
    /// take them (the fakes sit in shared override slots).
    pub(crate) const OC963_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC963_MAGIC: u32 = 0x0963_1f3a;

    /// Forced results (own mailbox): per callee `[flag, value]`.
    pub(crate) const OC963_FORCE: u32 = OC963_CTRL + 0x10;

    pub(crate) const OC963_F_OBJECT: u32 = 0;
    // UIScreen_FindObject (0x39d860)
    pub(crate) const OC963_F_OWNED: u32 = 1;
    // getNumOwnedCheatChars (0x1577a0)
    pub(crate) const OC963_F_COST: u32 = 2;
    // attribute level cost (0x150e50)
    pub(crate) const OC963_F_LOOKUP: u32 = 3;
    // UIScreen_LookupValue (0x39c778)

    pub(crate) const OC963_SELF: u32 = DATA + 0x20_1000;

    pub(crate) const OC963_ENG: u32 = DATA + 0x20_2000;

    pub(crate) const OC963_CUS: u32 = DATA + 0x20_3000;

    pub(crate) const OC963_CUSVT: u32 = DATA + 0x20_4000;

    pub(crate) const OC963_SCREEN: u32 = DATA + 0x20_5000;

    pub(crate) const OC963_WIDGET: u32 = DATA + 0x20_6000;

    pub(crate) const OC963_WVT: u32 = DATA + 0x20_7000;

    pub(crate) const OC963_WORLD: u32 = DATA + 0x20_9000;

    pub(crate) const OC963_LOC: u32 = DATA + 0x20_a000;

    pub(crate) const OC963_LOCVT: u32 = DATA + 0x20_b000;

    pub(crate) const OC963_SELFVT: u32 = DATA + 0x20_c000;

    /// A real leaf that returns 0 (a vtable slot pointing here answers null).
    pub(crate) const OC963_RET_ZERO: u32 = 0x0028_b180;

    /// The lodge "unlocked" table.
    pub(crate) const OC963_UNLOCKED: u32 = 0x0044_1af8;

    pub(crate) fn w_2(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A vtable slot `{delta (halfword), method}` at `vt + off`.
    pub(crate) fn oc963_slot(c: &mut Cpu, vt: u32, off: u32, target: u32, delta: u16) {
        c.bus.write16(vt + off, delta);
        c.bus.write32(vt + off + 4, target);
    }

    pub(crate) fn oc963_force(c: &mut Cpu, k: u32, v: u32) {
        c.bus.write32(OC963_FORCE + 8 * k, 1);
        c.bus.write32(OC963_FORCE + 8 * k + 4, v);
    }

    /// A method that answers null (a real leaf) or a nonzero pointer (a fake).
    pub(crate) fn oc963_method(r: &mut Rng) -> u32 {
        match r.next_u32() % 3 {
            0 => OC963_RET_ZERO,
            n => FAKE + 0x10 * n,
        }
    }

    /// A fake callee: logs the call like `fakes::fake_call`, then answers the
    /// forced result of the mailbox, if the test set one.
    pub(crate) fn oc963_hit(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let k = match addr {
            0x0039_d860 => OC963_F_OBJECT,
            0x0015_77a0 => OC963_F_OWNED,
            0x0015_0e50 => OC963_F_COST,
            0x0039_c778 => OC963_F_LOOKUP,
            _ => return,
        };
        if c.bus.read32(OC963_FORCE + 8 * k) != 0 {
            let v = c.bus.read32(OC963_FORCE + 8 * k + 4);
            c.g[V0][0] = sx(v);
        }
    }

    macro_rules! oc963_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC963_CTRL) != OC963_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc963_hit(c, $addr);
                }
            )*
            fn oc963_install() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc963_fakes!(
        (
            oc963_fake_0014dc80,
            OC963_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc963_fake_0014dd58,
            OC963_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc963_fake_00147170,
            OC963_PREV_00147170,
            ee::s01::OVERRIDE_00147170,
            ee::s01::f_00147170__generated,
            0x0014_7170
        ),
        (
            oc963_fake_00147488,
            OC963_PREV_00147488,
            ee::s01::OVERRIDE_00147488,
            ee::s01::f_00147488__generated,
            0x0014_7488
        ),
        (
            oc963_fake_001577a0,
            OC963_PREV_001577A0,
            ee::s01::OVERRIDE_001577A0,
            ee::s01::f_001577a0__generated,
            0x0015_77a0
        ),
        (
            oc963_fake_00150e50,
            OC963_PREV_00150E50,
            ee::s01::OVERRIDE_00150E50,
            ee::s01::f_00150e50__generated,
            0x0015_0e50
        ),
        (
            oc963_fake_0018eca0,
            OC963_PREV_0018ECA0,
            ee::s02::OVERRIDE_0018ECA0,
            ee::s02::f_0018eca0__generated,
            0x0018_eca0
        ),
        (
            oc963_fake_00182220,
            OC963_PREV_00182220,
            ee::s02::OVERRIDE_00182220,
            ee::s02::f_00182220__generated,
            0x0018_2220
        ),
        (
            oc963_fake_00317670,
            OC963_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc963_fake_00317d70,
            OC963_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc963_fake_0039c778,
            OC963_PREV_0039C778,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039_c778
        ),
        (
            oc963_fake_0039c870,
            OC963_PREV_0039C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc963_fake_0039f400,
            OC963_PREV_0039F400,
            ee::s13::OVERRIDE_0039F400,
            ee::s13::f_0039f400__generated,
            0x0039_f400
        ),
        (
            oc963_fake_0039d860,
            OC963_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc963_fake_0039f190,
            OC963_PREV_0039F190,
            ee::s13::OVERRIDE_0039F190,
            ee::s13::f_0039f190__generated,
            0x0039_f190
        ),
        (
            oc963_fake_0039f320,
            OC963_PREV_0039F320,
            ee::s13::OVERRIDE_0039F320,
            ee::s13::f_0039f320__generated,
            0x0039_f320
        ),
        (
            oc963_fake_0039f4c0,
            OC963_PREV_0039F4C0,
            ee::s13::OVERRIDE_0039F4C0,
            ee::s13::f_0039f4c0__generated,
            0x0039_f4c0
        ),
        (
            oc963_fake_0039e508,
            OC963_PREV_0039E508,
            ee::s13::OVERRIDE_0039E508,
            ee::s13::f_0039e508__generated,
            0x0039_e508
        ),
        (
            oc963_fake_001d99c8,
            OC963_PREV_001D99C8,
            ee::s04::OVERRIDE_001D99C8,
            ee::s04::f_001d99c8__generated,
            0x001d_99c8
        ),
        (
            oc963_fake_001cb030,
            OC963_PREV_001CB030,
            ee::s04::OVERRIDE_001CB030,
            ee::s04::f_001cb030__generated,
            0x001c_b030
        ),
        (
            oc963_fake_001cb418,
            OC963_PREV_001CB418,
            ee::s04::OVERRIDE_001CB418,
            ee::s04::f_001cb418__generated,
            0x001c_b418
        ),
        (
            oc963_fake_001cd088,
            OC963_PREV_001CD088,
            ee::s04::OVERRIDE_001CD088,
            ee::s04::f_001cd088__generated,
            0x001c_d088
        ),
        (
            oc963_fake_001ce3c8,
            OC963_PREV_001CE3C8,
            ee::s04::OVERRIDE_001CE3C8,
            ee::s04::f_001ce3c8__generated,
            0x001c_e3c8
        ),
        (
            oc963_fake_001ce408,
            OC963_PREV_001CE408,
            ee::s04::OVERRIDE_001CE408,
            ee::s04::f_001ce408__generated,
            0x001c_e408
        ),
        (
            oc963_fake_001f50b0,
            OC963_PREV_001F50B0,
            ee::s04::OVERRIDE_001F50B0,
            ee::s04::f_001f50b0__generated,
            0x001f_50b0
        ),
        (
            oc963_fake_001f5240,
            OC963_PREV_001F5240,
            ee::s04::OVERRIDE_001F5240,
            ee::s04::f_001f5240__generated,
            0x001f_5240
        ),
    );

    /// The lodge-state fixture: the state at `OC963_SELF` with its engine, the
    /// custom interface (vtable slots 0x20 next / 0x28 previous state), the
    /// screen, the locale manager and the unlocked table (all entries open).
    pub(crate) fn oc963_base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        oc963_install();
        let mut r = machine(c, seed, salt, 12);
        w_2(c, OC963_CTRL, OC963_MAGIC);
        w_2(c, GAME_GP.wrapping_sub(0x848), OC963_WORLD);
        w_2(c, OC963_WORLD + 0x8c, OC963_LOC);
        w_2(c, OC963_LOC + 4, OC963_LOCVT);
        oc963_slot(c, OC963_LOCVT, 0x20, FAKE + 0x40, 4 * (seed % 3) as u16);
        w_2(c, OC963_SELF + 0x10, OC963_ENG);
        w_2(c, OC963_SELF + 0x40, OC963_SCREEN);
        w_2(c, OC963_SELF + 8, OC963_SELFVT);
        w_2(c, OC963_ENG, OC963_CUS);
        w_2(c, OC963_CUS + 4, OC963_CUSVT);
        let next = oc963_method(&mut r);
        oc963_slot(c, OC963_CUSVT, 0x20, next, 8 * (seed % 2) as u16);
        let prev = oc963_method(&mut r);
        oc963_slot(c, OC963_CUSVT, 0x28, prev, 0);
        oc963_slot(c, OC963_SELFVT, 0x98, FAKE + 0x80, 4 * (seed % 5) as u16);
        w_2(c, OC963_WIDGET + 8, OC963_WVT);
        for i in 0..16 {
            w_2(c, OC963_UNLOCKED + 4 * i, 1);
        }
        c.bus.write8(OC963_SELF + 0x14, (r.next_u32() % 4) as u8);
        c.bus.write8(OC963_SELF + 0x15, (r.next_u32() % 16) as u8);
        c.g[A0][0] = sx(OC963_SELF);
        r
    }

    #[test]
    fn cfe_state_lodge_rider_detail_on_widget_created_matches() {
        check(
            ee::s04::f_001f4218__generated,
            cfe_state_lodge_rider_detail_on_widget_created,
            300,
            &|c, seed| {
                oc969_setup(c);
                fakes::machine(c, seed, 0x969_0007, 12);
                let state = DATA + 0x6600;
                let value = 0x1230_0000 + seed;
                // The step whose name hash matches (0..7; 8 = no match).
                let k = seed % 9;
                c.g[A0][0] = sx(DATA + 0x6700);
                c.g[A1][0] = sx(state);
                c.bus.write32(state + 0x38, value);
                if k < 8 {
                    c.bus.write32(fakes::LOG_RESULTS + 4 * k, value);
                }
            },
        );
    }

    /// A UI-state constructor: the base `UIState_ctor` is a real port, so the
    /// plain machine is enough. `self` lives at `DATA + 0x2000`.
    pub(crate) fn ui_state_ctor_2_case(generated: GuestFn, hand: GuestFn, entry: u32) {
        check(generated, hand, 200, &|c, seed| {
            machine(c, seed, entry as u64, 0);
            c.g[A0][0] = (DATA + 0x2000) as u64;
            c.pc = entry;
        });
    }
}
