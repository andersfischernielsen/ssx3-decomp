//! `src/fe/uitemplatemap.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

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
// Callees (generated shard functions, reached through their override slots).

pub(crate) mod callee {

















}

/// Cross-shard calls the generator emitted as `call_indirect` (no alias).
pub(crate) mod table {

}

// ---------------------------------------------------------------------------
// Menus / race progress / crowd.

// ---------------------------------------------------------------------------
// Overlay screens.

// ---------------------------------------------------------------------------
// EventSelect_IsEventUnlocked (0x0000200d00).

// ---------------------------------------------------------------------------
// EventSelect_OnWidgetAction (0x2018a8).

/// Callees of `EventSelect_OnWidgetAction`.
mod action {
































}

/// `gp`-relative globals of the event-select screen.
mod es {










}







// ----------------------------------------------------------- shared tails

// ------------------------------------------------- 1, 2: row colours

// ------------------------------------------------------------ 5: accept

// -------------------------------------------------------------- 6: back

// ---------------------------------------------------------- 7: map tab





































// ---------------------------------------------------------------------------
// EventSelect_RefreshPeakList (`cUITemplate_MAP_setupPeakInfo`).































#[cfg(test)]
pub(crate) const OC758_CTRL: u32 = crate::difftest::DATA + 0x20_0000;

#[cfg(test)]
pub(crate) const OC758_MAGIC: u32 = 0x0758_c0de;







#[cfg(test)]
pub(crate) mod tests {
    use super::*;






    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;






















    use ssx3_ee as ee;

    // ---------------------------------------------------------------- overlay







    use crate::difftest::elf_image;






    // ----------------------------------------- FEAsyncManager_LoadSlot.

    // --------------------------------------- EventSelect (event map UI).


    use crate::difftest::fill;


















    use std::sync::atomic::AtomicUsize;

    /// The fakes' gate word and the fixture objects, clear of the fakes' call
    /// log (`DATA + 0x10_0000`) and pointer range (`DATA .. DATA + 0x4_0000`).
    pub(crate) const OC777_CTRL: u32 = DATA + 0x2c_0000;

    pub(crate) const OC777_MAGIC: u32 = 0x4f43_3737 + 0x77;

    /// Address whose gated fake unwinds (pc = 0xdead_xxxx) whenever it is
    /// called; 0 for none.
    pub(crate) const OC777_UNWIND_ADDR: u32 = OC777_CTRL + 4;

    /// Per fake address (index in `OC777_ADDRS`): result mask word and result
    /// value word. Call k (k < 32) of that address returns the value in `v0`
    /// when bit k of the mask is set.
    pub(crate) const OC777_PAT: u32 = DATA + 0x2c_1000;

    /// Per fake address: how many times it was called.
    pub(crate) const OC777_CNT: u32 = DATA + 0x2c_2000;

    pub(crate) const OC777_OBJ: u32 = DATA + 0x30_0000;


    /// Gated fakes for the callees that have an override slot. A fake logs
    /// the call (every register) like `fakes::fake_call`, then the fixture can
    /// script its result (`oc777_pat`) or make it unwind (`OC777_UNWIND_ADDR`).
    macro_rules! oc777_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            const OC777_ADDRS: &[u32] = &[$($addr),*];
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC777_CTRL) != OC777_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc777_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc777_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    pub(crate) fn oc777_index(addr: u32) -> u32 {
        OC777_ADDRS
            .iter()
            .position(|&a| a == addr)
            .expect("fake address") as u32
    }

    /// One gated fake call: the logged call of `fakes::fake_call`, then the
    /// scripted result and the scripted unwind.
    pub(crate) fn oc777_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let idx = oc777_index(addr);
        let k = c.bus.read32(OC777_CNT + 4 * idx);
        c.bus.write32(OC777_CNT + 4 * idx, k + 1);
        if k < 32 && (c.bus.read32(OC777_PAT + 8 * idx) >> k) & 1 != 0 {
            let v = c.bus.read32(OC777_PAT + 8 * idx + 4);
            c.g[V0][0] = sx(v);
        }
        if addr == c.bus.read32(OC777_UNWIND_ADDR) {
            let n = c.bus.read32(fakes::LOG_COUNT);
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// Open the gate (both machines of a diff get their own).
    pub(crate) fn oc777_gate(c: &mut Cpu) {
        c.bus.write32(OC777_CTRL, OC777_MAGIC);
    }

    oc777_fakes!(
        (
            oc777_fake_00202ad8,
            OC777_PREV_00202AD8,
            ee::s05::OVERRIDE_00202AD8,
            ee::s05::f_00202ad8__generated,
            0x0020_2ad8
        ),
        (
            oc777_fake_00203d40,
            OC777_PREV_00203D40,
            ee::s05::OVERRIDE_00203D40,
            ee::s05::f_00203d40__generated,
            0x0020_3d40
        ),
        (
            oc777_fake_00317670,
            OC777_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc777_fake_00317e30,
            OC777_PREV_00317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc777_fake_00287920,
            OC777_PREV_00287920,
            ee::s07::OVERRIDE_00287920,
            ee::s07::f_00287920__generated,
            0x0028_7920
        ),
        (
            oc777_fake_00285be0,
            OC777_PREV_00285BE0,
            ee::s07::OVERRIDE_00285BE0,
            ee::s07::f_00285be0__generated,
            0x0028_5be0
        ),
        (
            oc777_fake_00287968,
            OC777_PREV_00287968,
            ee::s07::OVERRIDE_00287968,
            ee::s07::f_00287968__generated,
            0x0028_7968
        ),
        (
            oc777_fake_00287f00,
            OC777_PREV_00287F00,
            ee::s07::OVERRIDE_00287F00,
            ee::s07::f_00287f00__generated,
            0x0028_7f00
        ),
        (
            oc777_fake_00289bb8,
            OC777_PREV_00289BB8,
            ee::s07::OVERRIDE_00289BB8,
            ee::s07::f_00289bb8__generated,
            0x0028_9bb8
        ),
        (
            oc777_fake_0028b830,
            OC777_PREV_0028B830,
            ee::s07::OVERRIDE_0028B830,
            ee::s07::f_0028b830__generated,
            0x0028_b830
        ),
        (
            oc777_fake_0028a728,
            OC777_PREV_0028A728,
            ee::s07::OVERRIDE_0028A728,
            ee::s07::f_0028a728__generated,
            0x0028_a728
        ),
        (
            oc777_fake_0028b320,
            OC777_PREV_0028B320,
            ee::s07::OVERRIDE_0028B320,
            ee::s07::f_0028b320__generated,
            0x0028_b320
        ),
        (
            oc777_fake_0028b1d8,
            OC777_PREV_0028B1D8,
            ee::s07::OVERRIDE_0028B1D8,
            ee::s07::f_0028b1d8__generated,
            0x0028_b1d8
        ),
        (
            oc777_fake_002b4388,
            OC777_PREV_002B4388,
            ee::s08::OVERRIDE_002B4388,
            ee::s08::f_002b4388__generated,
            0x002b_4388
        ),
        (
            oc777_fake_002a77f8,
            OC777_PREV_002A77F8,
            ee::s08::OVERRIDE_002A77F8,
            ee::s08::f_002a77f8__generated,
            0x002a_77f8
        ),
        (
            oc777_fake_002a7890,
            OC777_PREV_002A7890,
            ee::s08::OVERRIDE_002A7890,
            ee::s08::f_002a7890__generated,
            0x002a_7890
        ),
        (
            oc777_fake_002a7bf8,
            OC777_PREV_002A7BF8,
            ee::s08::OVERRIDE_002A7BF8,
            ee::s08::f_002a7bf8__generated,
            0x002a_7bf8
        ),
        (
            oc777_fake_002a7f90,
            OC777_PREV_002A7F90,
            ee::s08::OVERRIDE_002A7F90,
            ee::s08::f_002a7f90__generated,
            0x002a_7f90
        ),
        (
            oc777_fake_002a7ff8,
            OC777_PREV_002A7FF8,
            ee::s08::OVERRIDE_002A7FF8,
            ee::s08::f_002a7ff8__generated,
            0x002a_7ff8
        ),
        (
            oc777_fake_002b49c0,
            OC777_PREV_002B49C0,
            ee::s08::OVERRIDE_002B49C0,
            ee::s08::f_002b49c0__generated,
            0x002b_49c0
        ),
        (
            oc777_fake_002a78f8,
            OC777_PREV_002A78F8,
            ee::s08::OVERRIDE_002A78F8,
            ee::s08::f_002a78f8__generated,
            0x002a_78f8
        ),
        (
            oc777_fake_002a78e0,
            OC777_PREV_002A78E0,
            ee::s08::OVERRIDE_002A78E0,
            ee::s08::f_002a78e0__generated,
            0x002a_78e0
        ),
        (
            oc777_fake_002a7a20,
            OC777_PREV_002A7A20,
            ee::s08::OVERRIDE_002A7A20,
            ee::s08::f_002a7a20__generated,
            0x002a_7a20
        ),
        (
            oc777_fake_002a7c68,
            OC777_PREV_002A7C68,
            ee::s08::OVERRIDE_002A7C68,
            ee::s08::f_002a7c68__generated,
            0x002a_7c68
        ),
        (
            oc777_fake_002aab98,
            OC777_PREV_002AAB98,
            ee::s08::OVERRIDE_002AAB98,
            ee::s08::f_002aab98__generated,
            0x002a_ab98
        ),
        (
            oc777_fake_002b0348,
            OC777_PREV_002B0348,
            ee::s08::OVERRIDE_002B0348,
            ee::s08::f_002b0348__generated,
            0x002b_0348
        ),
        (
            oc777_fake_0029f378,
            OC777_PREV_0029F378,
            ee::s08::OVERRIDE_0029F378,
            ee::s08::f_0029f378__generated,
            0x0029_f378
        ),
        (
            oc777_fake_003b8160,
            OC777_PREV_003B8160,
            ee::s13::OVERRIDE_003B8160,
            ee::s13::f_003b8160__generated,
            0x003b_8160
        ),
        (
            oc777_fake_004166f4,
            OC777_PREV_004166F4,
            ee::s15::OVERRIDE_004166F4,
            ee::s15::f_004166f4__generated,
            0x0041_66f4
        ),
        (
            oc777_fake_00417828,
            OC777_PREV_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc777_fake_0041aa88,
            OC777_PREV_0041AA88,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041_aa88
        ),
        (
            oc777_fake_00418ef8,
            OC777_PREV_00418EF8,
            ee::s15::OVERRIDE_00418EF8,
            ee::s15::f_00418ef8__generated,
            0x0041_8ef8
        ),
        (
            oc777_fake_0014bdb8,
            OC777_PREV_0014BDB8,
            ee::s01::OVERRIDE_0014BDB8,
            ee::s01::f_0014bdb8__generated,
            0x0014_bdb8
        ),
        (
            oc777_fake_0014d448,
            OC777_PREV_0014D448,
            ee::s01::OVERRIDE_0014D448,
            ee::s01::f_0014d448__generated,
            0x0014_d448
        ),
        (
            oc777_fake_0019cbe0,
            OC777_PREV_0019CBE0,
            ee::s03::OVERRIDE_0019CBE0,
            ee::s03::f_0019cbe0__generated,
            0x0019_cbe0
        ),
        (
            oc777_fake_0019cc30,
            OC777_PREV_0019CC30,
            ee::s03::OVERRIDE_0019CC30,
            ee::s03::f_0019cc30__generated,
            0x0019_cc30
        ),
        (
            oc777_fake_0019da10,
            OC777_PREV_0019DA10,
            ee::s03::OVERRIDE_0019DA10,
            ee::s03::f_0019da10__generated,
            0x0019_da10
        ),
        (
            oc777_fake_0019dc20,
            OC777_PREV_0019DC20,
            ee::s03::OVERRIDE_0019DC20,
            ee::s03::f_0019dc20__generated,
            0x0019_dc20
        ),
        (
            oc777_fake_003e1908,
            OC777_PREV_003E1908,
            ee::s14::OVERRIDE_003E1908,
            ee::s14::f_003e1908__generated,
            0x003e_1908
        ),
    );

    /// Arms oc797's gated callee fakes in a machine.
    pub(crate) const OC797_CTRL: u32 = DATA + 0x30_0000;

    pub(crate) const OC797_MAGIC: u32 = 0x0797_f4ce;

    /// Word the speech fake's forced result is read from (0: the fake's own).
    pub(crate) const OC797_MAIL: u32 = DATA + 0x30_0010;

    /// The fake callee: logs the call, then returns the forced `v0` of the
    /// mailbox (stored +1) unless it unwound.
    pub(crate) fn oc797_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(OC797_MAIL);
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 1) as u64;
        }
    }

    macro_rules! oc797_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC797_CTRL) != OC797_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc797_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc797_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc797_fakes!(
        (
            oc797_fk_39e390,
            OC797_PREV_39E390,
            ee::s13::OVERRIDE_0039E390,
            ee::s13::f_0039e390__generated,
            0x0039_e390
        ),
        (
            oc797_fk_3d7ec8,
            OC797_PREV_3D7EC8,
            ee::s14::OVERRIDE_003D7EC8,
            ee::s14::f_003d7ec8__generated,
            0x003d_7ec8
        ),
    );


    // The file-load chain (EAFile_AllocRequest spins on test data): stop it
    // at the slotted entry points.


    /// Gate word of the peak-goal / event-list screen fakes (in the machine's
    /// own RAM).
    const EV_CTRL: u32 = DATA + 0x38_0000;

    const EV_MAGIC: u32 = 0x0814_ee57;

    /// The widget every `UIScreen_FindObject` fake returns (vtable `EV_VT`).
    const EV_OBJ: u32 = DATA + 0x3a_0000;

    const EV_VT: u32 = DATA + 0x3a_1000;

    /// Every callee the three screen builders call: all of them are faked
    /// (their real chains reach the disc loader and the string formatters,
    /// which run away on test data).
    const EV_ADDRS: [u32; 42] = [
        0x0031_7670,
        0x0039_d860,
        0x0020_8438,
        0x0041_7828,
        0x003a_0e90,
        0x0014_dc80,
        0x0014_dd58,
        0x0041_65a8,
        0x003a_0c50,
        0x002c_2540,
        0x0014_4c60,
        0x002c_26d0,
        0x001f_d190,
        0x0020_0b50,
        0x0020_0d00,
        0x0039_e8b8,
        0x0039_e948,
        0x003a_1000,
        0x0015_8890,
        0x0015_8870,
        0x0015_7bf0,
        0x002c_27c0,
        0x002c_2508,
        0x0015_8910,
        0x0019_8af0,
        0x0020_6690,
        0x0020_4ff0,
        0x0014_a080,
        0x0015_43e0,
        0x0015_4368,
        0x0015_35c0,
        0x0015_3390,
        0x0015_88b0,
        0x0015_09f8,
        0x003a_0d00,
        0x0015_42a0,
        0x0015_50e8,
        0x0014_5870,
        0x0015_3520,
        0x0015_3350,
        0x0015_42e0,
        0x0020_a1a8,
    ];

    fn ev_idx(addr: u32) -> u32 {
        EV_ADDRS
            .iter()
            .position(|&a| a == addr)
            .expect("fake address") as u32
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns a
    /// small number (`UIScreen_FindObject`: the widget), forced to 0 or 1 for
    /// the calls the fixture's masks pick (bit n = nth call of that callee).
    /// The BELibrary instance, interface and rider results stay the fake's
    /// pointers.
    fn ev_fake_call(c: &mut Cpu, addr: u32) {
        let i = ev_idx(addr);
        let (zero, one, count) = (
            EV_CTRL + 0x100 + 4 * i,
            EV_CTRL + 0x200 + 4 * i,
            EV_CTRL + 0x300 + 4 * i,
        );
        let n = c.bus.read32(count);
        c.bus.write32(count, n.wrapping_add(1));
        let (zm, om) = (c.bus.read32(zero), c.bus.read32(one));
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let bit = |m: u32| n < 32 && m >> n & 1 != 0;
        if addr == 0x0039_d860 {
            c.g[V0][0] = if bit(zm) { 0 } else { EV_OBJ as u64 };
        } else if !matches!(addr, 0x0014_dc80 | 0x0014_dd58 | 0x0014_a080) {
            c.g[V0][0] = if bit(zm) {
                0
            } else if bit(om) {
                1
            } else {
                c.g[V0][0] >> 4 & 3
            };
        }
    }

    macro_rules! ev_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(EV_CTRL) != EV_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    ev_fake_call(c, $addr);
                }
            )*
            fn ev_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    ev_fakes!(
        (
            ev_fk_00317670,
            EV_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            ev_fk_0039d860,
            EV_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            ev_fk_00208438,
            EV_PREV_00208438,
            ee::s05::OVERRIDE_00208438,
            ee::s05::f_00208438__generated,
            0x0020_8438
        ),
        (
            ev_fk_00417828,
            EV_PREV_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            ev_fk_003a0e90,
            EV_PREV_003A0E90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated,
            0x003a_0e90
        ),
        (
            ev_fk_0014dc80,
            EV_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            ev_fk_0014dd58,
            EV_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            ev_fk_004165a8,
            EV_PREV_004165A8,
            ee::s15::OVERRIDE_004165A8,
            ee::s15::f_004165a8__generated,
            0x0041_65a8
        ),
        (
            ev_fk_003a0c50,
            EV_PREV_003A0C50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            ev_fk_002c2540,
            EV_PREV_002C2540,
            ee::s08::OVERRIDE_002C2540,
            ee::s08::f_002c2540__generated,
            0x002c_2540
        ),
        (
            ev_fk_00144c60,
            EV_PREV_00144C60,
            ee::s01::OVERRIDE_00144C60,
            ee::s01::f_00144c60__generated,
            0x0014_4c60
        ),
        (
            ev_fk_002c26d0,
            EV_PREV_002C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002c_26d0
        ),
        (
            ev_fk_001fd190,
            EV_PREV_001FD190,
            ee::s04::OVERRIDE_001FD190,
            ee::s04::f_001fd190__generated,
            0x001f_d190
        ),
        (
            ev_fk_00200b50,
            EV_PREV_00200B50,
            ee::s05::OVERRIDE_00200B50,
            ee::s05::f_00200b50__generated,
            0x0020_0b50
        ),
        (
            ev_fk_00200d00,
            EV_PREV_00200D00,
            ee::s05::OVERRIDE_00200D00,
            ee::s05::f_00200d00__generated,
            0x0020_0d00
        ),
        (
            ev_fk_0039e8b8,
            EV_PREV_0039E8B8,
            ee::s13::OVERRIDE_0039E8B8,
            ee::s13::f_0039e8b8__generated,
            0x0039_e8b8
        ),
        (
            ev_fk_0039e948,
            EV_PREV_0039E948,
            ee::s13::OVERRIDE_0039E948,
            ee::s13::f_0039e948__generated,
            0x0039_e948
        ),
        (
            ev_fk_003a1000,
            EV_PREV_003A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            ev_fk_00158890,
            EV_PREV_00158890,
            ee::s01::OVERRIDE_00158890,
            ee::s01::f_00158890__generated,
            0x0015_8890
        ),
        (
            ev_fk_00158870,
            EV_PREV_00158870,
            ee::s01::OVERRIDE_00158870,
            ee::s01::f_00158870__generated,
            0x0015_8870
        ),
        (
            ev_fk_00157bf0,
            EV_PREV_00157BF0,
            ee::s01::OVERRIDE_00157BF0,
            ee::s01::f_00157bf0__generated,
            0x0015_7bf0
        ),
        (
            ev_fk_002c27c0,
            EV_PREV_002C27C0,
            ee::s08::OVERRIDE_002C27C0,
            ee::s08::f_002c27c0__generated,
            0x002c_27c0
        ),
        (
            ev_fk_002c2508,
            EV_PREV_002C2508,
            ee::s08::OVERRIDE_002C2508,
            ee::s08::f_002c2508__generated,
            0x002c_2508
        ),
        (
            ev_fk_00158910,
            EV_PREV_00158910,
            ee::s01::OVERRIDE_00158910,
            ee::s01::f_00158910__generated,
            0x0015_8910
        ),
        (
            ev_fk_00198af0,
            EV_PREV_00198AF0,
            ee::s03::OVERRIDE_00198AF0,
            ee::s03::f_00198af0__generated,
            0x0019_8af0
        ),
        (
            ev_fk_00206690,
            EV_PREV_00206690,
            ee::s05::OVERRIDE_00206690,
            ee::s05::f_00206690__generated,
            0x0020_6690
        ),
        (
            ev_fk_00204ff0,
            EV_PREV_00204FF0,
            ee::s05::OVERRIDE_00204FF0,
            ee::s05::f_00204ff0__generated,
            0x0020_4ff0
        ),
        (
            ev_fk_0014a080,
            EV_PREV_0014A080,
            ee::s01::OVERRIDE_0014A080,
            ee::s01::f_0014a080__generated,
            0x0014_a080
        ),
        (
            ev_fk_001543e0,
            EV_PREV_001543E0,
            ee::s01::OVERRIDE_001543E0,
            ee::s01::f_001543e0__generated,
            0x0015_43e0
        ),
        (
            ev_fk_00154368,
            EV_PREV_00154368,
            ee::s01::OVERRIDE_00154368,
            ee::s01::f_00154368__generated,
            0x0015_4368
        ),
        (
            ev_fk_001535c0,
            EV_PREV_001535C0,
            ee::s01::OVERRIDE_001535C0,
            ee::s01::f_001535c0__generated,
            0x0015_35c0
        ),
        (
            ev_fk_00153390,
            EV_PREV_00153390,
            ee::s01::OVERRIDE_00153390,
            ee::s01::f_00153390__generated,
            0x0015_3390
        ),
        (
            ev_fk_001588b0,
            EV_PREV_001588B0,
            ee::s01::OVERRIDE_001588B0,
            ee::s01::f_001588b0__generated,
            0x0015_88b0
        ),
        (
            ev_fk_001509f8,
            EV_PREV_001509F8,
            ee::s01::OVERRIDE_001509F8,
            ee::s01::f_001509f8__generated,
            0x0015_09f8
        ),
        (
            ev_fk_003a0d00,
            EV_PREV_003A0D00,
            ee::s13::OVERRIDE_003A0D00,
            ee::s13::f_003a0d00__generated,
            0x003a_0d00
        ),
        (
            ev_fk_001542a0,
            EV_PREV_001542A0,
            ee::s01::OVERRIDE_001542A0,
            ee::s01::f_001542a0__generated,
            0x0015_42a0
        ),
        (
            ev_fk_001550e8,
            EV_PREV_001550E8,
            ee::s01::OVERRIDE_001550E8,
            ee::s01::f_001550e8__generated,
            0x0015_50e8
        ),
        (
            ev_fk_00145870,
            EV_PREV_00145870,
            ee::s01::OVERRIDE_00145870,
            ee::s01::f_00145870__generated,
            0x0014_5870
        ),
        (
            ev_fk_00153520,
            EV_PREV_00153520,
            ee::s01::OVERRIDE_00153520,
            ee::s01::f_00153520__generated,
            0x0015_3520
        ),
        (
            ev_fk_00153350,
            EV_PREV_00153350,
            ee::s01::OVERRIDE_00153350,
            ee::s01::f_00153350__generated,
            0x0015_3350
        ),
        (
            ev_fk_001542e0,
            EV_PREV_001542E0,
            ee::s01::OVERRIDE_001542E0,
            ee::s01::f_001542e0__generated,
            0x0015_42e0
        ),
        (
            ev_fk_0020a1a8,
            EV_PREV_0020A1A8,
            ee::s05::OVERRIDE_0020A1A8,
            ee::s05::f_0020a1a8__generated,
            0x0020_a1a8
        ),
    );

    /// The shared fixture of the three builders: gated fakes armed, the
    /// widget and its vtable, random call masks (all-zero / all-one for some
    /// callees), the game mode words (`gp-0xb5c`..`gp-0xb4c`), the world with
    /// a fake-method vtable at `+0x8c`, and a `this` with random fields.
    /// Returns `this`.
    fn ev_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> u32 {
        let mut r = machine(c, seed, salt, calls);
        elf_image(c);
        ev_install_fakes();
        c.bus.write32(EV_CTRL, EV_MAGIC);
        c.bus.write32(EV_OBJ + 8, EV_VT);
        c.bus.write16(EV_VT + 0x48, 0);
        c.bus.write32(EV_VT + 0x4c, fakes::FAKE);
        for i in 0..EV_ADDRS.len() as u32 {
            let (z, o) = match (seed / 3 + i) % 6 {
                0 => (0, 0),
                1 => (u32::MAX, 0),
                2 => (0, u32::MAX),
                _ => (r.next_u32(), r.next_u32()),
            };
            c.bus.write32(EV_CTRL + 0x100 + 4 * i, z);
            c.bus.write32(EV_CTRL + 0x200 + 4 * i, o & !z);
        }
        let g = |off: u32| GAME_GP - off;
        c.bus.write32(g(0xb5c), seed % 6);
        c.bus.write32(g(0xb58), r.next_u32() % 3);
        c.bus.write32(g(0xb54), (seed / 6) % 4);
        c.bus.write32(g(0xb50), r.next_u32() % 4);
        c.bus.write32(g(0xb4c), r.next_u32() % 24);
        let (world, x, y) = (DATA + 0x31_0000, DATA + 0x32_0000, DATA + 0x33_0000);
        c.bus.write32(g(0x848), world);
        c.bus.write32(world + 0x8c, x);
        c.bus.write32(x + 4, y);
        c.bus.write16(y + 0x20, (r.next_u32() & 0x70) as u16);
        c.bus.write32(y + 0x24, fakes::FAKE);
        // (Away from the fakes' pointer results, which lie in DATA..DATA+0x40000.)
        let this = DATA + 0x30_0000;
        fill(c, &mut r, this, 0xc0);
        c.bus.write32(this + 0x2e8, DATA + 0x30_1000);
        c.bus.write32(this + 0x2ec, DATA + 0x30_1100);
        c.bus.write32(this + 0x2cc, seed % 2);
        // The stack the builders fill: random, so unwritten words differ.
        fill(c, &mut r, crate::difftest::SP - 0x400, 0x80);
        this
    }

    /// Several distinct paths (cycle totals) are taken over the seeds.
    #[test]
    fn event_select_setup_peak_texts_paths() {
        ev_paths(ee::s05::f_00200de8__generated, 0x200de8, 0x0020_0de8, 8);
    }

    #[test]
    fn event_select_refresh_peak_goals_paths() {
        ev_paths(ee::s05::f_00205098__generated, 0x205098, 0x0020_5098, 8);
    }

    #[test]
    fn event_select_refresh_event_list_paths() {
        ev_paths(ee::s05::f_00207430__generated, 0x207430, 0x0020_7430, 8);
    }

    /// The set of cycle totals of the generated body over 200 fixtures has at
    /// least `min` members (so the seeds really reach different paths).
    fn ev_paths(generated: fn(&mut Cpu), salt: u64, entry: u32, min: usize) {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let mut c = crate::difftest::fresh();
            let this = ev_fixture(&mut c, seed, salt, 0);
            c.pc = entry;
            c.g[A0][0] = sx(this);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= min, "only {} paths: {seen:?}", seen.len());
    }







}
