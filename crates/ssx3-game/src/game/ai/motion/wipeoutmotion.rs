//! `src/ai/motion/wipeoutmotion.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Rider wipeout.

pub(crate) mod wipeout_pose {}

// ---------------------------------------------------------------------------
// RiderWipeoutState_CastGroundRay (0x138960, wipeoutmotion.cpp)

// ---------------------------------------------------------------------------
// RiderWipeoutState_PostUpdateAir (0x137860)

// ---------------------------------------------------------------------------
// RiderWipeoutState_UpdateAir.

// ---------------------------------------------------------------------------
// RiderWipeoutState_Enter (0x136c40)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// RiderWipeoutState_SetVelocity (0x136de0)

// ---------------------------------------------------------------------------
// RiderWipeoutState_UpdateGround (0x137d18, wipeoutmotion.cpp)

// ---------------------------------------------------------------------------
// RiderWipeoutState_PostUpdateRootPose (0x137138)

// ---------------------------------------------------------------------------
// RiderWipeoutState_PostUpdateGround (0x138640)

#[cfg(test)]
pub(crate) mod tests {

    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    use crate::difftest::DATA;

    // ------------------------------------------------------ rider wipeout

    use crate::difftest::fakes::{self};

    // ------------------------------------------- RiderWipeoutState_PostUpdateAir

    // --------------------------------------- RiderWipeoutState_SetVelocity

    // ------------------------------------------- shared gated fakes

    /// Control block of this module's gated fakes: the magic word (without
    /// it they run the body they replaced), the `PopFront` queue (cursor at
    /// +0x10, results at +0x20, 0-terminated) and per-target results.
    pub(crate) const OC360_CTRL: u32 = DATA + 0x7_0000;

    pub(crate) const OC360_MAGIC: u32 = 0x0360_f00d;

    pub(crate) const OC360_POP_NEXT: u32 = OC360_CTRL + 0x10;

    pub(crate) const OC360_POP_QUEUE: u32 = OC360_CTRL + 0x20;

    /// What `AnimSeqList_PushAnim` returns, and the base of the sequences
    /// `AnimSeqList_GetAt` returns (0x100 apart).
    pub(crate) const OC360_NEW_SEQ: u32 = OC360_CTRL + 0x8;

    pub(crate) const OC360_SEQS: u32 = OC360_CTRL + 0xc;

    /// The contact distance and hit `Nash_FindClosestContact` returns.
    pub(crate) const OC360_DIST: u32 = OC360_CTRL + 0x40;

    pub(crate) const OC360_HIT: u32 = OC360_CTRL + 0x100;

    /// Scripted result queues: a cursor word, then 8 results (the last
    /// one repeats).
    pub(crate) const OC360_SELECT_QUEUE: u32 = OC360_CTRL + 0x200;

    pub(crate) const OC360_BUILD_QUEUE: u32 = OC360_CTRL + 0x240;

    pub(crate) fn oc360_next(c: &mut Cpu, queue: u32) -> u32 {
        let n = c.bus.read32(queue);
        c.bus.write32(queue, n + 1);
        c.bus.read32(queue + 4 + 4 * n.min(7))
    }

    /// What `AnimController_IsLayerAnimFinished` and
    /// `AnimController_GetLayerAnimEntry` return.
    pub(crate) const OC360_LAYER_FINISHED: u32 = OC360_CTRL + 0x4c;

    pub(crate) const OC360_LAYER_ENTRY: u32 = OC360_CTRL + 0x50;

    /// What `AI_CountRidersOnPath` returns.
    pub(crate) const OC360_COUNT: u32 = OC360_CTRL + 0x48;

    /// What `UIStateMgr_GetActiveState` returns.
    pub(crate) const OC360_ACTIVE_STATE: u32 = OC360_CTRL + 0x44;

    /// A logged fake (`fakes::fake`, which may unwind) with scripted
    /// answers.
    pub(crate) fn oc360_fake(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        let (a1, a2, a3) = (c.g[A1][0] as u32, c.g[A2][0] as u32, c.g[A3][0] as u32);
        fakes::fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        match target {
            0x0030_b208 => {
                let n = c.bus.read32(OC360_POP_NEXT);
                c.bus.write32(OC360_POP_NEXT, n + 1);
                c.g[V0][0] = c.bus.read32(OC360_POP_QUEUE + 4 * n.min(7)) as u64;
            }
            // AnimSeqList_PushAnim / PushLoopingAnim: the new sequence.
            0x0031_4518 | 0x0031_4588 => c.g[V0][0] = c.bus.read32(OC360_NEW_SEQ) as u64,
            // AnimSeqList_GetAt(list, i): sequence i.
            0x0031_4760 => {
                c.g[V0][0] = (c.bus.read32(OC360_SEQS) + 0x100 * (a1 & 7)) as u64;
            }
            // SPCH_SelectRequestForChannel / SPCH_BuildSentenceWithFallback:
            // scripted queues (sign-extended).
            0x003d_7a50 => c.g[V0][0] = sx(oc360_next(c, OC360_SELECT_QUEUE)),
            0x003d_a418 => c.g[V0][0] = sx(oc360_next(c, OC360_BUILD_QUEUE)),
            // Path_GetClosestPoint(path, &pos, &out, &dist = a3, 1).
            0x0026_a428 => {
                let d = c.bus.read32(OC360_DIST);
                c.bus.write32(a3, d);
            }
            // AI_CountRidersOnPath: the scripted count.
            0x0010_fc30 => c.g[V0][0] = c.bus.read32(OC360_COUNT) as u64,
            // AnimController_IsLayerAnimFinished / GetLayerAnimEntry.
            0x0031_2ae8 => c.g[V0][0] = c.bus.read32(OC360_LAYER_FINISHED) as u64,
            0x0031_1ae8 => c.g[V0][0] = c.bus.read32(OC360_LAYER_ENTRY) as u64,
            // SSXAudioSystem_IsSpeechVolumeOn: off (the grunt returns at once).
            0x0029_f0a0 => c.g[V0][0] = 0,
            // UIStateMgr_GetActiveState: the scripted state (or 0).
            0x0039_fa88 => c.g[V0][0] = c.bus.read32(OC360_ACTIVE_STATE) as u64,
            // Nash_FindClosestContact(.., hit = a2, ..): the hit and the
            // distance.
            0x0033_6850 => {
                for i in 0..0x18 {
                    let w = c.bus.read32(OC360_HIT + 4 * i);
                    c.bus.write32(a2 + 4 * i, w);
                }
                c.f[0] = c.bus.read32(OC360_DIST);
            }
            _ => {}
        }
    }

    macro_rules! oc360_gated {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC360_CTRL) != OC360_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                oc360_fake(c, $addr);
            }
        };
    }
    pub(crate) use oc360_gated;

    // ------------------------------------------- RiderWipeoutState_PostUpdateRootPose

    // ------------------------------------------- RiderWipeoutState_PostUpdateGround
}
