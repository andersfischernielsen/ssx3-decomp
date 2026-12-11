//! `src/fe/festatecharsetup.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Animation controller.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    // --------------------------------------------------- animation controller

    pub(crate) use crate::game::sound::bankmonitor::tests::oc774_mail;
    pub(crate) use crate::game::sound::bankmonitor::tests::OC774_CTRL;
    pub(crate) use crate::game::sound::bankmonitor::tests::OC774_MAGIC;

    /// Arm the gated fakes in this machine.
    pub(crate) fn oc774_arm(c: &mut Cpu) {
        c.bus.write32(OC774_CTRL, OC774_MAGIC);
    }

    /// Make the fake for `addr` return `v` in `v0` (stored +3).
    pub(crate) fn oc774_force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(oc774_mail(addr), v.wrapping_add(3));
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc774_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(oc774_mail(addr), 1);
    }

    pub(crate) const OC774_OBJ: u32 = DATA + 0x1_0000;

    pub(crate) const OC774_WORLD: u32 = DATA + 0x2_0000;

    pub(crate) const OC774_MOD: u32 = DATA + 0x2_1000;

    pub(crate) const OC774_UI: u32 = DATA + 0x2_2000;

    pub(crate) const OC774_AUDIO: u32 = DATA + 0x4_0000;

    /// The word that arms oc787's callee fakes in a machine's RAM.
    pub(crate) const OC787_CTRL: u32 = DATA + 0x32_0000;

    pub(crate) const OC787_MAGIC: u32 = 0x0787_f4ce;

    /// Arm the gated fakes in this machine.
    pub(crate) fn oc787_arm(c: &mut Cpu) {
        c.bus.write32(OC787_CTRL, OC787_MAGIC);
    }

    /// Object area of the fixtures (inside `DATA..DATA+0xfffff`; the fakes'
    /// pointer results land in `DATA..DATA+0x3fff0`, which the fixtures only
    /// use as opaque pointers).
    pub(crate) const OC787_OBJ: u32 = DATA + 0x1000;

    /// Fixed fixture structures above the object area.
    pub(crate) const OC787_AUX: u32 = DATA + 0xc_0000;
}
