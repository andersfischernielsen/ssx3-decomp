//! `src/camera/script/scriptcontroller.cpp`: hand-written replacements (moved from the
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

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

/// Return addresses of the four `GetView` bodies: the addresses their calls
/// come back to, relative to the function's entry.
pub(crate) mod ret {}

/// Fields of the script camera both code paths read.
pub(crate) mod camera {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Small helpers.

// ---------------------------------------------------------------------------
// Script camera views.

// ---------------------------------------------------------------------------
// Script camera algorithms: the reset hook forwards to `self->v05()`.

// ---------------------------------------------------------------------------
// Script camera algorithm.

// ---------------------------------------------------------------------------
// `ScriptCamController_dtor` (0x001690d0).
//
// `void ScriptCamController::~ScriptCamController()`: install the class
// vtable, release and `delete` the two script elements, free the element
// array, then run the base destructor.

// ---------------------------------------------------------------------------
// Register and memory helpers.

// ---------------------------------------------------------------------------
// Script camera.

// ---------------------------------------------------------------------------
// ScriptCamController_Update (0x169368)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::DATA;

    // ---------------------------------------------------------------- camera

    // ------------------------------------------------------- script camera

    /// Fixture for the mid chase updates: `self` at DATA+0x1000 with random
    /// float fields, in the machine's scrambled registers.
    #[allow(dead_code)]
    pub(crate) fn mid_chase_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x0e37_0636 ^ entry as u64, 16);
        c.pc = entry;
        let this = DATA + 0x1000;
        c.g[A0][0] = sx(this);
        for i in 0..0x180 {
            c.bus.write32(this + i * 4, r.edge_f32());
        }
    }
}
