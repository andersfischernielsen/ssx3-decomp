//! `src/fe/festateriderbiodetail.cpp`: hand-written replacements (moved from the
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
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Rider bio: format the character's display name into the bio's text object.

/// `GetHashValue32(const char*)`.
pub(crate) const OC846_HASH: u32 = 0x0031_7670;

/// `cUIScreen_getObjectByHashName(screen, hash)`.
pub(crate) const OC846_GET_OBJECT: u32 = 0x0039_d860;

/// `cUIEngine_addScreenByHashName(engine, state, hash, 0)`.
#[cfg(test)]
pub(crate) const OC846_ADD_SCREEN: u32 = 0x0039_7cc0;

/// `cBE_getRider(be, 1)`.
#[cfg(test)]
pub(crate) const OC846_GET_RIDER: u32 = 0x0014_dd58;

/// Rider page lookup (`a1` = the character byte at +0x44).
#[cfg(test)]
pub(crate) const OC846_RIDER_PAGE: u32 = 0x0014_7488;

/// Table base 0x460000 / 0x4a0000 the string addresses are built from.
pub(crate) const OC846_LO: u32 = 0x0046_0000;

pub(crate) const OC846_HI: u32 = 0x004a_0000;

/// `cFEStateRiderBio` fields.
pub(crate) const OC846_BIO_SCREEN: u32 = 0x40;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::fakes::machine;
    use crate::difftest::DATA;
    use ssx3_ee as ee;
    use std::sync::atomic::AtomicUsize;

    use crate::difftest::fakes;
    use crate::difftest::Rng;
    use crate::difftest::GAME_GP;

    // Fixture objects, all in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).
    pub(crate) const OC846_BASE: u32 = DATA + 0x20_0000;

    pub(crate) const OC846_CTRL: u32 = OC846_BASE;

    pub(crate) const OC846_MAGIC: u32 = 0x4f43_8460;

    /// Mailbox: result of `addScreenByHashName` (0 = null screen).
    pub(crate) const OC846_MAIL_SCREEN: u32 = OC846_BASE + 0x10;

    /// Mailbox: nonzero makes `getObjectByHashName` return null.
    pub(crate) const OC846_MAIL_NULL_OBJ: u32 = OC846_BASE + 0x14;

    /// Mailbox: the rider page `0x147488` returns.
    pub(crate) const OC846_MAIL_PAGE: u32 = OC846_BASE + 0x18;

    /// A UI object: +8 its vtable, whose +0x48 / +0x4c is `{delta, method}`.
    pub(crate) const OC846_UIOBJ: u32 = OC846_BASE + 0x1000;

    pub(crate) const OC846_UIVT: u32 = OC846_BASE + 0x2000;

    /// The rider object (`cBE_getRider`): +0xc its vtable (+0x10 / +0x14).
    pub(crate) const OC846_RIDER: u32 = OC846_BASE + 0x3000;

    pub(crate) const OC846_RIDER_VT: u32 = OC846_BASE + 0x4000;

    pub(crate) const OC846_SCREEN: u32 = OC846_BASE + 0x6000;

    /// The `cFEStateRiderBio` / `cFEStateProfileLoad` under test.
    pub(crate) const OC846_STATE: u32 = OC846_BASE + 0x8000;

    pub(crate) const OC846_WORLD: u32 = OC846_BASE + 0x9000;

    /// The fake callee: logs the call like `fakes::fake_call`, then gives the
    /// callees that return objects the fixture's objects.
    pub(crate) fn oc846_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let null_obj = c.bus.read32(OC846_MAIL_NULL_OBJ) != 0;
        let screen = c.bus.read32(OC846_MAIL_SCREEN);
        let page = c.bus.read32(OC846_MAIL_PAGE);
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        match addr {
            OC846_GET_OBJECT => c.g[V0][0] = if null_obj { 0 } else { OC846_UIOBJ as u64 },
            OC846_ADD_SCREEN => c.g[V0][0] = screen as u64,
            OC846_GET_RIDER => c.g[V0][0] = OC846_RIDER as u64,
            OC846_RIDER_PAGE => c.g[V0][0] = page as u64,
            _ => {}
        }
    }

    macro_rules! oc846_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC846_CTRL) != OC846_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc846_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc846_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc846_fakes!(
        (
            oc846_fake_317670,
            OC846_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc846_fake_39d860,
            OC846_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc846_fake_39e948,
            OC846_PREV_39E948,
            ee::s13::OVERRIDE_0039E948,
            ee::s13::f_0039e948__generated,
            0x0039_e948
        ),
        (
            oc846_fake_39e8b8,
            OC846_PREV_39E8B8,
            ee::s13::OVERRIDE_0039E8B8,
            ee::s13::f_0039e8b8__generated,
            0x0039_e8b8
        ),
        (
            oc846_fake_417828,
            OC846_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc846_fake_397cc0,
            OC846_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc846_fake_39c870,
            OC846_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc846_fake_39a568,
            OC846_PREV_39A568,
            ee::s13::OVERRIDE_0039A568,
            ee::s13::f_0039a568__generated,
            0x0039_a568
        ),
        (
            oc846_fake_14dc80,
            OC846_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc846_fake_14dd58,
            OC846_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc846_fake_147488,
            OC846_PREV_147488,
            ee::s01::OVERRIDE_00147488,
            ee::s01::f_00147488__generated,
            0x0014_7488
        ),
        (
            oc846_fake_227f80,
            OC846_PREV_227F80,
            ee::s05::OVERRIDE_00227F80,
            ee::s05::f_00227f80__generated,
            0x0022_7f80
        ),
        (
            oc846_fake_3a1000,
            OC846_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            oc846_fake_191228,
            OC846_PREV_191228,
            ee::s02::OVERRIDE_00191228,
            ee::s02::f_00191228__generated,
            0x0019_1228
        ),
    );

    /// The shared fixture: the machine with the fakes armed, the UI object and
    /// rider vtables, the mailboxes and the state object (`this` in a0).
    /// `salt` is the function's address.
    pub(crate) fn oc846_setup(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        c.bus.write32(OC846_CTRL, OC846_MAGIC);
        c.bus.write32(GAME_GP - 0x848, OC846_WORLD);
        // Object vtable: slot +0x48 {delta, method}.
        c.bus.write32(OC846_UIOBJ + 8, OC846_UIVT);
        c.bus
            .write16(OC846_UIVT + 0x48, (r.next_u32() & 0xfc) as u16);
        c.bus.write32(OC846_UIVT + 0x4c, fakes::FAKE);
        // Rider: +0xc vtable, slot +0x10 {delta, method}.
        c.bus.write32(OC846_RIDER + 0xc, OC846_RIDER_VT);
        c.bus
            .write16(OC846_RIDER_VT + 0x10, (r.next_u32() & 0xfc) as u16);
        c.bus.write32(OC846_RIDER_VT + 0x14, fakes::FAKE + 0x10);
        c.bus.write32(
            OC846_MAIL_SCREEN,
            if seed % 4 == 0 { 0 } else { OC846_SCREEN },
        );
        c.bus
            .write32(OC846_MAIL_NULL_OBJ, ((seed / 4) % 3 == 0) as u32);
        c.bus.write32(OC846_MAIL_PAGE, (seed / 3) % 10);
        // The state: the screen (+0x40), the character (+0x44), the rider
        // page (+0x48), the shown page (+0x4c).
        c.bus.write32(OC846_STATE + 0x10, r.next_u32());
        c.bus.write32(OC846_STATE + 0x40, OC846_SCREEN);
        c.bus.write8(OC846_STATE + 0x44, r.next_u32() as u8);
        c.bus.write32(OC846_STATE + 0x48, (seed / 7) % 10);
        c.bus.write32(OC846_STATE + 0x4c, 0);
        c.g[A0][0] = sx(OC846_STATE);
        r
    }
}
