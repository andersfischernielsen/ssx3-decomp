//! `src/sound/icepick/worldtriggermanager.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct-call targets (dossier callees, found by address in `generated/ee`).
pub(crate) mod callee {}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// World sound octree.

// ---------------------------------------------------------------------------
// Helpers.

/// A `gp_2`-relative global.
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// WorldTriggerManager_FlagAllActive.

// ---------------------------------------------------------------------------
// World trigger manager.

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// 0x002b63d0 WorldTriggerManager_GetTriggerInfo
// ---------------------------------------------------------------------------

pub(crate) mod emitter {}

// ---------------------------------------------------------------------------
// cWorldSound_RefreshNearbyEmitters (0x2b75d0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// WorldTriggerManager_Update (0x2b5d78)

// ------------------------------------------------------- cWorldSound_Update

// ---------------------------------------------------------------------------
// WorldSound_ComputeFalloff (0x002b82b8)

// ---------------------------------------------------------------------------
// 0x002b5f60 WorldTriggerManager_PlayTriggerSound

// ---------------------------------------------------------------------------
// 0x002b8190 cWorldSound_GetTriggerIds

// ---------------------------------------------------------------------------
// WorldTriggerInstance_Update (0x2b4c38).

// SSXAudioSystem_GetInstance

// SSXAudioSystem_FindRider

// SSXAudioSystem_GetChannelGainPtr

// Audio_PlayPushedSound

// ---------------------------------------------------------------------------
// cWorldSound_InsertEmitter (0x2b7318)

#[cfg(test)]
pub(crate) mod tests {

    use crate::difftest::events::driven;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // Looping helpers.

    driven!(gen_flag_all_active, ssx3_ee::s08::f_002b6a68__generated);

    // ----------------------------------------------------------- triggers

    // -- 0x002b63d0 WorldTriggerManager_GetTriggerInfo ------------------

    // -- 0x002b8190 cWorldSound_GetTriggerIds --------------------------------

    driven!(oc325_gen_trigger_ids, ee::s08::f_002b8190__generated);

    macro_rules! oc784_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC784_CTRL) != OC784_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc784_fake_call(c, $addr);
                }
            )*
        };
    }

    oc784_fakes!();

    /// Gated fakes of the callees (hooked once per process; with the gate off
    /// they run the body they replaced).
    macro_rules! oc1548_fakes {
        ($($fake:ident, $prev:ident, $addr:literal, $slot:path, $gen:path;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1548_CTRL) != OC1548_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*

        };
    }

    oc1548_fakes! {}

    // WorldPainter_StaticInit's callee cWorldSound_StaticInit.
}
