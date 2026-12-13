//! `src/fe/all_in_one_fe.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use crate::game::fe::fepopup::oc508_vtable_dtor;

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



#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;


    use crate::difftest::fakes::machine;



    /// Fixture for the overlay dialogs: a machine with the object at DATA+0x2000.
    pub(crate) fn oc999_yn_setup(c: &mut Cpu, seed: u32, entry: u32) {
        machine(c, seed, entry as u64, 2);
        c.g[A0][0] = (DATA + 0x2000) as u64;
        c.g[A2][0] = (seed % 5) as u64;
        c.pc = entry;
    }









}
