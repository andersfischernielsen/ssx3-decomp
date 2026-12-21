//! `src/camera/cameracontroller.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Camera algorithms.

// ---------------------------------------------------------------------------
// Camera controller / algorithm constructors.

// ---------------------------------------------------------------------------
// Camera controllers.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    pub(crate) use crate::game::be::bedbreward::tests::call_setup;

    // -----------------------------------------------------------------------
    // Camera controller / algorithm constructors.

    // -----------------------------------------------------------------------
    // 0x15ce98 ManualCamController_ResetForRider.

    pub(crate) fn heap_block(c: &mut Cpu, size: u32) -> u32 {
        const MEM_HEAP: u32 = 0x004f_f250;
        call_setup(
            c,
            0x0032_0058,
            ssx3_ee::s10::f_00320058,
            &[MEM_HEAP as u64, 16, size as u64],
        ) as u32
    }

    use crate::difftest::fakes::ptr;

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::oc437_setup;

    /// Like [`oc437_covered`] but only `check`: for callees whose gated fake is
    /// not reached through the override slot; the real callee runs on the
    /// fixture, which keeps it short (zeroed list heads, negative counts).
    pub(crate) fn oc437_checked(
        generated: fn(&mut Cpu),
        hand: fn(&mut Cpu),
        entry: u32,
        init: &dyn Fn(&mut Cpu, &mut crate::difftest::Rng, u32),
    ) {
        check(generated, hand, 300, &|c, seed| {
            let mut r = oc437_setup(c, seed, entry, 0);
            let obj = ptr(&mut r);
            c.g[A0][0] = obj as u64;
            crate::difftest::fill(c, &mut r, obj, 0x300 / 4);
            init(c, &mut r, seed);
        });
    }
}
