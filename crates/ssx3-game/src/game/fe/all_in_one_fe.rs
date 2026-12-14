//! `src/fe/all_in_one_fe.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use crate::game::fe::fepopup::oc508_vtable_dtor;
#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Vtable of the overlay state base class (`cOVState_vtbl`, 0x474e08).
pub(crate) const OC999_OV_STATE_VTBL: u32 = 0x0047_4e08;

/// Destructor of an overlay YN dialog (`cOVState` subclass): installs
/// `cOVState_vtbl` at +8 and runs the base `UIState` destructor (0x39e390).
/// The generated body, through the shared vtable-dtor helper.
pub(crate) fn oc999_yn_dtor(c: &mut Cpu, ret_addr: u32) -> crate::call::Flow {
    oc508_vtable_dtor(c, sx(OC999_OV_STATE_VTBL), 0x0039_e390, ret_addr)
}

// The `cOVState` screens below derive from the UI state base: its constructor
// at 0x39e2a0 and destructor at 0x39e390, both reached through the function
// table (`call_ptr`). Their vtables sit in the game image at 0x47xxxx (the
// `+8` word of each object). Offsets of the state fields: `+0x48` done
// transition, `+0x4c` allow pause menu, `+0x54` remove PDA, `+0x58` chat
// buffer (u16), `+0x98` overlay id, `+0x9c` ping start tick, `+0xa0` display
// aux info flag, `+0xc4` thread.

/// Base `cOVState` vtable (game image 0x474e08): the first vptr of every
/// pause, options and in-game error state built here.
pub(crate) const OV_STATE_VTBL_BASE: u32 = 0x0047_4e08;

/// The high half loaded into the constructors' argument register before the
/// `str_sp_b[0]` read (`lhu` at +0x2088): the chat buffer's initial word.
pub(crate) const OV_STR_SP_B_HI: u32 = 0x004a_0000;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    pub(crate) use crate::game::fe::fepopupmisc::tests::SEEDS_12 as SEEDS;

    use std::sync::atomic::AtomicUsize;

    /// Fixture for the overlay dialogs: a machine with the object at DATA+0x2000.
    pub(crate) fn oc999_yn_setup(c: &mut Cpu, seed: u32, entry: u32) {
        machine(c, seed, entry as u64, 2);
        c.g[A0][0] = (DATA + 0x2000) as u64;
        c.g[A2][0] = (seed % 5) as u64;
        c.pc = entry;
    }

    /// Gate word of the oc1012 fakes (a fixture address of this machine only).
    pub(crate) const GATE: u32 = DATA + 0x0020_1200;

    pub(crate) const MAGIC: u32 = 0x0c10_1200;

    pub(crate) static OC1012_PREV_39E2A0: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1012_PREV_39E390: AtomicUsize = AtomicUsize::new(0);

    /// The gated fake for the UIState base: logs the call like `fake_call`
    /// while the gate word is set, else runs the previous body.
    pub(crate) fn oc1012_gated(
        c: &mut Cpu,
        target: u32,
        prev: &AtomicUsize,
        generated: fn(&mut Cpu),
    ) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, prev, generated);
        }
        fakes::fake_call(c, target);
    }

    pub(crate) fn oc1012_fake_39e2a0(c: &mut Cpu) {
        oc1012_gated(
            c,
            0x0039_e2a0,
            &OC1012_PREV_39E2A0,
            ee::s13::f_0039e2a0__generated,
        )
    }

    pub(crate) fn oc1012_fake_39e390(c: &mut Cpu) {
        oc1012_gated(
            c,
            0x0039_e390,
            &OC1012_PREV_39E390,
            ee::s13::f_0039e390__generated,
        )
    }

    pub(crate) fn oc1012_install_fakes() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E2A0),
            oc1012_fake_39e2a0,
            &OC1012_PREV_39E2A0,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E390),
            oc1012_fake_39e390,
            &OC1012_PREV_39E390,
        );
    }

    /// Scramble the machine (the `calls` fake unwinds at a random call) and
    /// arm the UIState fakes for this machine.
    pub(crate) fn oc1012_object(c: &mut Cpu, seed: u32, salt: u64, calls: u32) {
        machine(c, seed, salt, calls);
        c.bus.write32(GATE, MAGIC);
    }
}
