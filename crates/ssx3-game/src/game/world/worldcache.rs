//! `src/world/worldcache.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// World block pool

// ---------------------------------------------------------------------------
// World block pool / section allocator.

// ---------------------------------------------------------------------------
// World cache hulls.

// ---------------------------------------------------------------------------
// World cache.

// ---------------------------------------------------------------------------
// World memory manager and cache.

pub(crate) mod streamer {}

// ---------------------------------------------------------------------------
// cWorldCache_UpdateHullLRU (0x3a8668)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cWorldCache_StreamerGetViewClearance (0x3a96e0)

pub(crate) mod world_cache_alloc {}

// ---------------------------------------------------------------------------
// 0x003a8cd0 cWorldCache_ResolveResource

// ---------------------------------------------------------------------------
// SectionAllocator_Alloc (0x3a7878)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------------
    // World cache.

    // ------------------------------------------------------------------
    // World memory manager and cache.

    use crate::difftest::events::driven;

    pub(crate) use crate::game::replay::playbackman::playback_man_read_input_frame;
    pub(crate) use crate::game::replay::playbackman::tests::read_input_frame_setup;

    driven!(gen_read_input_frame, ee::s07::f_0026ce50__generated);

    driven!(hand_read_input_frame, playback_man_read_input_frame);

    /// The same with events (delivered, or unwinding and re-entering at the
    /// loop heads) at the back edges.
    #[test]
    fn playback_man_read_input_frame_events_match() {
        use crate::difftest::events::{check_events, schedule};
        check_events(
            gen_read_input_frame,
            hand_read_input_frame,
            96,
            &|c, seed| {
                let mut r = Rng(0x26_ce50 ^ (seed as u64) << 20);
                crate::difftest::scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                // Play and record only (the loops).
                read_input_frame_setup(c, &mut r, (seed / 3) % 4);
                // The output pad already holds every button, so InputPad_Update
                // skips its memset (whose own event checks would take the
                // scheduled event outside this function's resume heads).
                c.bus.write32(DATA + 0x1000, 0x10);
                let mode = schedule(
                    c,
                    &mut r,
                    seed,
                    crate::game::replay::playbackman::playback::ENTRY,
                );
                c.g[GP][0] = GAME_GP as u64;
                c.next_event = c.cycles + 4 + (r.next_u32() % 40) as u64;
                mode
            },
        );
    }

    // -- 0x003a8a90 cWorldCache_AllocResource ----------------------------------
}
