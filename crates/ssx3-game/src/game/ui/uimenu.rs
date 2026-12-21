//! `src/ui/uimenu.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Frame;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x0039_c428, cuiprogress_set_value, "cUIProgress_SetValue")];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// UI pair / texture manager.

// ---------------------------------------------------------------------------
// UI objects.

// ---------------------------------------------------------------------------
// `UIMenu_Render` (0x0039b6a0).
//
// `void UIMenu::Render(UIMenu* self, float x, float y)`: refresh the scroll
// range, then walk the item list, offsetting each item by the menu position
// and issuing its render call.

pub(crate) mod oc445_callee {}

// ---------------------------------------------------------------------------
// UIMenu_SetSelection.

/// cUIProgress field offsets.
pub(crate) const CUIPROGRESS_ATTR: u32 = 0x14;

pub(crate) const CUIPROGRESS_BACKGROUND: u32 = 0x74;

pub(crate) const CUIPROGRESS_KNOB: u32 = 0x78;

pub(crate) const CUIPROGRESS_VALUE: u32 = 0x7c;

pub(crate) const CUIPROGRESS_NUM_VALUES: u32 = 0x80;

/// `cUIProgress_SetValue` (0x39c428): stores the value, reads the background
/// widget's size (vtable slot 0xa0, or the zero vector `0x4ff0d8` copy when
/// there is no background) and scales its size
/// by value / numValues (x when attr bit 0 is clear, y when set), then hands that size to the knob widget (vtable
/// slot 0xa8). No knob or no numValues: nothing is set.
pub fn cuiprogress_set_value(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x30);
        c.g[V0][0] = 0x0050_0000;
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        let this = c.g[S0][0] as u32;
        let a1 = c.g[A1][0];
        c.sw(this.wrapping_add(CUIPROGRESS_VALUE), a1);
        c.g[A2][0] = c.lw(this.wrapping_add(CUIPROGRESS_BACKGROUND)) as u64;
        c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xf28));
        let zero = c.g[A3][0] as u32;
        c.ldl(3, zero.wrapping_add(0x7));
        c.ldr(3, zero);
        c.g[A0][0] = c.lw(zero.wrapping_add(0x8));
        let buf = sp(c);
        c.sdl(3, buf.wrapping_add(0x7));
        c.sdr(3, buf);
        let a0 = c.g[A0][0];
        c.sw(buf.wrapping_add(0x8), a0);
        c.g[A1][0] = c.g[SP][0];
        if c.g[A2][0] != 0 {
            c.cycles += 5;
            let bg = c.g[A2][0] as u32;
            c.g[V0][0] = c.lw(bg.wrapping_add(0x8));
            let vt = c.g[V0][0] as u32;
            c.g[A0][0] = c.lh(vt.wrapping_add(0xa0));
            c.g[V1][0] = c.lw(vt.wrapping_add(0xa4));
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx(bg.wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0039_c47c)?;
        }
        c.cycles += 3;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(CUIPROGRESS_KNOB));
        if c.g[V0][0] == 0 {
            frame.restore(c, S0, 0x20);
        } else {
            c.cycles += 3;
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(CUIPROGRESS_NUM_VALUES));
            if c.g[V1][0] == 0 {
                frame.restore(c, S0, 0x20);
            } else {
                c.cycles += 5;
                let this = c.g[S0][0] as u32;
                c.g[V0][0] = c.lw(this.wrapping_add(CUIPROGRESS_ATTR));
                c.g[V0][0] ^= 0x1;
                c.g[V0][0] &= 0x1;
                let y_axis = c.g[V0][0] == 0;
                let buf = sp(c);
                c.lwc1(1, buf);
                if !y_axis {
                    c.cycles += 8;
                    c.lwc1(0, this.wrapping_add(CUIPROGRESS_VALUE));
                    c.cvt_s_w(0, 0);
                    c.mtc1(3, 2);
                    c.cvt_s_w(2, 2);
                    c.div_s(0, 0, 2);
                    c.mul_s(1, 1, 0);
                    c.swc1(1, buf);
                } else {
                    c.cycles += 8;
                    c.lwc1(0, this.wrapping_add(CUIPROGRESS_VALUE));
                    c.cvt_s_w(0, 0);
                    c.lwc1(1, buf.wrapping_add(0x4));
                    c.mtc1(3, 2);
                    c.cvt_s_w(2, 2);
                    c.div_s(0, 0, 2);
                    c.mul_s(1, 1, 0);
                    c.swc1(1, buf.wrapping_add(0x4));
                }
                c.cycles += 8;
                c.g[A2][0] = c.lw(this.wrapping_add(CUIPROGRESS_KNOB)) as u64;
                c.g[A1][0] = c.g[SP][0];
                let knob = c.g[A2][0] as u32;
                c.g[V0][0] = c.lw(knob.wrapping_add(0x8));
                let vt = c.g[V0][0] as u32;
                c.g[A0][0] = c.lh(vt.wrapping_add(0xa8));
                c.g[V1][0] = c.lw(vt.wrapping_add(0xac));
                let target = c.g[V1][0] as u32;
                c.g[A0][0] = sx(knob.wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, target, 0x0039_c504)?;
                frame.restore(c, S0, 0x20);
            }
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // ------------------------------------------------------------------
    // UI objects.

    // ------------------------------------------------------------------
    // UI render / texture manager.

    use crate::difftest::fakes::covered;

    /// SetValue with and without background and knob, both bar directions,
    /// zero and non-zero numValues; the widget calls are fakes (some unwind).
    #[test]
    fn cuiprogress_set_value_matches() {
        covered(
            ee::s13::f_0039c428__generated,
            cuiprogress_set_value,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x39c428, 2);
                let this = DATA + 0x1000;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = (r.next_u32() % 50) as u64;
                let bg = if seed % 5 == 0 { 0 } else { DATA + 0x2000 };
                let knob = if seed % 7 == 0 { 0 } else { DATA + 0x3000 };
                c.bus.write32(this + CUIPROGRESS_ATTR, r.next_u32());
                c.bus.write32(this + CUIPROGRESS_BACKGROUND, bg);
                c.bus.write32(this + CUIPROGRESS_KNOB, knob);
                c.bus.write32(
                    this + CUIPROGRESS_NUM_VALUES,
                    if seed % 3 == 0 { 0 } else { r.next_u32() % 40 },
                );
                let vt = fakes::vtable(c, &mut r, &[0xa0, 0xa8]);
                c.bus.write32(DATA + 0x2008, vt);
                c.bus.write32(DATA + 0x3008, vt);
                // The zero vector the size buffer is initialised from.
                let zero = 0x0050_0000u32 - 0xf28;
                for i in 0..3 {
                    c.bus.write32(zero + 4 * i, r.f32(100.0));
                }
            },
        );
    }

    pub(crate) use crate::game::fe::ovstatehud::tests::oc754_mail;
    pub(crate) use crate::game::fe::ovstatehud::tests::OC754_CTRL;
    pub(crate) use crate::game::fe::ovstatehud::tests::OC754_MAGIC;
    use std::sync::atomic::AtomicUsize;

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox unless it unwound.
    pub(crate) fn oc754_fake_call(c: &mut Cpu, addr: u32) {
        let a0 = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc754_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = match mail {
                1 => 0,
                2 => a0,
                m => (m - 3) as u64,
            };
        }
    }

    macro_rules! oc754_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC754_CTRL) != OC754_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc754_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc754_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc754_fakes!(
        (
            oc754_fk_4165a8,
            OC754_PREV_4165A8,
            ee::s15::OVERRIDE_004165A8,
            ee::s15::f_004165a8__generated,
            0x0041_65a8
        ),
        (
            oc754_fk_4166f4,
            OC754_PREV_4166F4,
            ee::s15::OVERRIDE_004166F4,
            ee::s15::f_004166f4__generated,
            0x0041_66f4
        ),
        (
            oc754_fk_417828,
            OC754_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc754_fk_28bce8,
            OC754_PREV_28BCE8,
            ee::s07::OVERRIDE_0028BCE8,
            ee::s07::f_0028bce8__generated,
            0x0028_bce8
        ),
        (
            oc754_fk_28bd10,
            OC754_PREV_28BD10,
            ee::s07::OVERRIDE_0028BD10,
            ee::s07::f_0028bd10__generated,
            0x0028_bd10
        ),
        (
            oc754_fk_28b180,
            OC754_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc754_fk_39ff78,
            OC754_PREV_39FF78,
            ee::s13::OVERRIDE_0039FF78,
            ee::s13::f_0039ff78__generated,
            0x0039_ff78
        ),
        (
            oc754_fk_39c870,
            OC754_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc754_fk_39c7c0,
            OC754_PREV_39C7C0,
            ee::s13::OVERRIDE_0039C7C0,
            ee::s13::f_0039c7c0__generated,
            0x0039_c7c0
        ),
        (
            oc754_fk_2c2508,
            OC754_PREV_2C2508,
            ee::s08::OVERRIDE_002C2508,
            ee::s08::f_002c2508__generated,
            0x002c_2508
        ),
        (
            oc754_fk_2b40f0,
            OC754_PREV_2B40F0,
            ee::s08::OVERRIDE_002B40F0,
            ee::s08::f_002b40f0__generated,
            0x002b_40f0
        ),
        (
            oc754_fk_317670,
            OC754_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc754_fk_317e30,
            OC754_PREV_317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc754_fk_11b698,
            OC754_PREV_11B698,
            ee::s00::OVERRIDE_0011B698,
            ee::s00::f_0011b698__generated,
            0x0011_b698
        ),
        (
            oc754_fk_2dcf28,
            OC754_PREV_2DCF28,
            ee::s09::OVERRIDE_002DCF28,
            ee::s09::f_002dcf28__generated,
            0x002d_cf28
        ),
        (
            oc754_fk_2e8560,
            OC754_PREV_2E8560,
            ee::s09::OVERRIDE_002E8560,
            ee::s09::f_002e8560__generated,
            0x002e_8560
        ),
        (
            oc754_fk_3e6448,
            OC754_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
    );
}
