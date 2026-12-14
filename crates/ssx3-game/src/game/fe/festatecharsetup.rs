//! `src/fe/festatecharsetup.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Frame;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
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

/// The destructor-chain helper the front-end state dtors call (0x39e390).
pub(crate) const OC437_BASE_DTOR: u32 = 0x0039_e390;

/// A front-end state destructor: `this->vtable(+8) = 0x470000 - vtable_lo`,
/// then the base destructor helper (0x39e390) with the caller's `a0`/`a1`.
pub(crate) fn oc437_fe_state_dtor(c: &mut Cpu, vtable_lo: u32, ret_to: u32) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = 0x47_0000;
        frame.save_ra(c, 0);
        c.g[V1][0] = c.g[A0][0];
        c.g[V0][0] = sx(0x47_0000u32.wrapping_sub(vtable_lo));
        c.sw((c.g[V1][0] as u32).wrapping_add(8), c.g[V0][0]);
        call_ptr(c, OC437_BASE_DTOR, ret_to)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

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
