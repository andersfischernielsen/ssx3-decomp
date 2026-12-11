//! `src/fe/messagecenter.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (the generated crate's readable aliases, which dispatch through
// their override slot exactly as the generated `jal`/`call_indirect` does).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Money / cash text hooks: format the value and hand the string to a text.

// ---------------------------------------------------------------------------
// `cFEStateRequestLine_SortSongList` (0x197ad8): stable-partition the song
// list by the selection mask into `list`: first the selected indices, then
// the unselected ones.

// ---------------------------------------------------------------------------
// Front end: request line.

// ---------------------------------------------------------------------------
// Request line: song count / slot icons.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    use crate::difftest::fakes;

    use crate::difftest::Rng;

    use std::sync::atomic::AtomicUsize;

    // The request line object (`cFEStateRequestLine`) and what it points at.

    // Fakes are active only while this word of the machine's RAM holds the magic.

    // Offsets in the request line.

    /// Gate word of the fakes: they only act in machines that hold the magic.
    pub(crate) const OC855_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC855_MAGIC: u32 = 0x0855_f4e5;

    /// Mailbox words (forced results) of the fakes, one per callee address.
    pub(crate) const OC855_MAIL: u32 = DATA + 0x30_0000;

    pub(crate) fn oc855_mail(addr: u32) -> u32 {
        OC855_MAIL + (addr & 0xf_fffc)
    }

    /// Make the fake for `addr` return `v` in `v0`.
    pub(crate) fn oc855_force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(oc855_mail(addr), v.wrapping_add(3));
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc855_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(oc855_mail(addr), 1);
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns
    /// the forced result of its mailbox (0 = the fake's pointer).
    pub(crate) fn oc855_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc855_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = match mail {
                1 => 0,
                m => (m - 3) as u64,
            };
        }
    }

    macro_rules! oc855_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC855_CTRL) != OC855_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc855_fake_call(c, $addr);
                }
            )*
            fn oc855_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc855_fakes!(
        (
            oc855_fake_28b180,
            OC855_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc855_fake_2b40f0,
            OC855_PREV_2B40F0,
            ee::s08::OVERRIDE_002B40F0,
            ee::s08::f_002b40f0__generated,
            0x002b_40f0
        ),
        (
            oc855_fake_2b4120,
            OC855_PREV_2B4120,
            ee::s08::OVERRIDE_002B4120,
            ee::s08::f_002b4120__generated,
            0x002b_4120
        ),
        (
            oc855_fake_317670,
            OC855_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc855_fake_3dbca0,
            OC855_PREV_3DBCA0,
            ee::s14::OVERRIDE_003DBCA0,
            ee::s14::f_003dbca0__generated,
            0x003d_bca0
        ),
        (
            oc855_fake_416810,
            OC855_PREV_416810,
            ee::s15::OVERRIDE_00416810,
            ee::s15::f_00416810__generated,
            0x0041_6810
        ),
        (
            oc855_fake_317e30,
            OC855_PREV_317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc855_fake_2c26d0,
            OC855_PREV_2C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002c_26d0
        ),
        (
            oc855_fake_3a0e90,
            OC855_PREV_3A0E90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated,
            0x003a_0e90
        ),
        (
            oc855_fake_317e98,
            OC855_PREV_317E98,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated,
            0x0031_7e98
        ),
        (
            oc855_fake_3a0c50,
            OC855_PREV_3A0C50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            oc855_fake_3a1000,
            OC855_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            oc855_fake_14dc80,
            OC855_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc855_fake_14dd58,
            OC855_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc855_fake_417828,
            OC855_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc855_fake_39e2a0,
            OC855_PREV_39E2A0,
            ee::s13::OVERRIDE_0039E2A0,
            ee::s13::f_0039e2a0__generated,
            0x0039_e2a0
        ),
        (
            oc855_fake_1a1cd0,
            OC855_PREV_1A1CD0,
            ee::s03::OVERRIDE_001A1CD0,
            ee::s03::f_001a1cd0__generated,
            0x001a_1cd0
        ),
        (
            oc855_fake_147488,
            OC855_PREV_147488,
            ee::s01::OVERRIDE_00147488,
            ee::s01::f_00147488__generated,
            0x0014_7488
        ),
        (
            oc855_fake_3e6448,
            OC855_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
        (
            oc855_fake_398380,
            OC855_PREV_398380,
            ee::s13::OVERRIDE_00398380,
            ee::s13::f_00398380__generated,
            0x0039_8380
        ),
        (
            oc855_fake_1a0508,
            OC855_PREV_1A0508,
            ee::s03::OVERRIDE_001A0508,
            ee::s03::f_001a0508__generated,
            0x001a_0508
        ),
        (
            oc855_fake_150928,
            OC855_PREV_150928,
            ee::s01::OVERRIDE_00150928,
            ee::s01::f_00150928__generated,
            0x0015_0928
        ),
        (
            oc855_fake_14aea8,
            OC855_PREV_14AEA8,
            ee::s01::OVERRIDE_0014AEA8,
            ee::s01::f_0014aea8__generated,
            0x0014_aea8
        ),
        (
            oc855_fake_14b478,
            OC855_PREV_14B478,
            ee::s01::OVERRIDE_0014B478,
            ee::s01::f_0014b478__generated,
            0x0014_b478
        ),
        (
            oc855_fake_14a130,
            OC855_PREV_14A130,
            ee::s01::OVERRIDE_0014A130,
            ee::s01::f_0014a130__generated,
            0x0014_a130
        ),
        (
            oc855_fake_146d98,
            OC855_PREV_146D98,
            ee::s01::OVERRIDE_00146D98,
            ee::s01::f_00146d98__generated,
            0x0014_6d98
        ),
        (
            oc855_fake_14b700,
            OC855_PREV_14B700,
            ee::s01::OVERRIDE_0014B700,
            ee::s01::f_0014b700__generated,
            0x0014_b700
        ),
        (
            oc855_fake_19da10,
            OC855_PREV_19DA10,
            ee::s03::OVERRIDE_0019DA10,
            ee::s03::f_0019da10__generated,
            0x0019_da10
        ),
        (
            oc855_fake_14bdb8,
            OC855_PREV_14BDB8,
            ee::s01::OVERRIDE_0014BDB8,
            ee::s01::f_0014bdb8__generated,
            0x0014_bdb8
        ),
        (
            oc855_fake_14ad28,
            OC855_PREV_14AD28,
            ee::s01::OVERRIDE_0014AD28,
            ee::s01::f_0014ad28__generated,
            0x0014_ad28
        ),
        (
            oc855_fake_14d7e8,
            OC855_PREV_14D7E8,
            ee::s01::OVERRIDE_0014D7E8,
            ee::s01::f_0014d7e8__generated,
            0x0014_d7e8
        ),
        (
            oc855_fake_418ef8,
            OC855_PREV_418EF8,
            ee::s15::OVERRIDE_00418EF8,
            ee::s15::f_00418ef8__generated,
            0x0041_8ef8
        ),
    );

    /// A machine with the fakes on, `calls` fake calls to unwind within.
    pub(crate) fn oc855_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc855_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC855_CTRL, OC855_MAGIC);
        r
    }

    pub(crate) fn oc855_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }
}
