//! `src/object/multiparticle.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::fepopup::at as at_2;
pub(crate) use crate::game::fe::fepopup::ld;
pub(crate) use crate::game::fe::fepopup::lw_9 as lw_3;
pub(crate) use crate::game::fe::fepopup::sw_4 as sw;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// AnimCombo_v52 (0x00359140).

/// `cAnimCombo` fields used here.
pub(crate) mod anim_combo {}

// ---------------------------------------------------------------------------
// Particles / modifiers.

// ---------------------------------------------------------------------------
// Animation objects.

// ---------------------------------------------------------------------------
// Rail manager.

// -------------------------------------------- MultiParticle_EmitAtInstances

// ---------------------------------------------------------------------------
// SplineModifier_ctor (0x359460)
// ---------------------------------------------------------------------------

// AnimSpeed2 (float)

// CurrTime2 (float)

// ToTime2 (float): the clamp

// AnimActive2 (byte)

// AnimComplete2 (byte)

// Stop (byte)

// AnimType: the object the step runs on

// Delay (int, frames to wait)

// CurrTime: the frame time

// FrameEnd (float)

// FrameStart (float)

// Flags (halfword)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    pub(crate) use crate::game::fe::fepopup::tests::base_14 as base_6;
    pub(crate) use crate::game::fe::fepopup::tests::check_all_3 as check_all;

    use ssx3_ee as ee;

    // gp - 0x4618: the 0.01 gain step

    // -----------------------------------------------------------------------
    // 0x359228 AnimDelta_ctor.

    pub(crate) const RAIL_MAN: u32 = DATA + 0x1_0000;

    pub(crate) const RAIL_REF: u32 = DATA + 0x1_1000;

    pub(crate) const RAIL_PART: u32 = DATA + 0x1_2000;

    pub(crate) const RAIL_NODE: u32 = DATA + 0x1_3000;

    // -------------------------------------------- MultiParticle_EmitAtInstances
}
