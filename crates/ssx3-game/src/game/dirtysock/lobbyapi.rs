//! The lobby client of `src/dirtysock/` (`LobbyApi_*`) with the NetGame link
//! and utility layers under it (`NetGameLink*`, `NetGameUtil*`) and
//! `ProtoPing*`: hand-written replacements. The reference names no file for
//! them (they sit in the anonymous `seg_2DCAE8`), so this unit is placed by
//! hand, beside `buddyapi.rs`.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {

    // This unit's own functions, called through their slots.
}

// ---------------------------------------------------------------------------
// The `LobbyApi` object. Field names here and parameter names in the port
// docs below are provisional, read from how these functions use them.

// Request-queue node layout (0x44 bytes): `+0x00` request id, `+0x04` tag,
// `+0x38`/`+0x3c` the two words `AddRequest` stores, `+0x40` next link
// (all `?`).

// Ping-request node: `+0x04` is `'ping'`, `+0x08` the pinged address,
// `+0x0c` the reply deadline, `+0x18` the name, `+0x40` next (all `?`).

// ---------------------------------------------------------------------------
// NetGameLink* (link-object lifecycle and ring-buffer I/O).
//
// Link-object words read by more than one port. The buffers are shared with
// the IOP and accessed through uncached (`0x2000_0000 |`) addresses. Names
// are provisional, inferred from use.

// ---------------------------------------------------------------------------
// NetGameUtil* (matchmaking RPC wrappers).

// ---------------------------------------------------------------------------
// ProtoPing* (the ping channel).

#[cfg(test)]
pub(crate) mod tests {

    use crate::difftest::events::{check_events, driven, Events};

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    driven!(gen_copy_stats, ee::s14::f_003e6878__generated);

    // Totals: in flight 21, idle 114, first call 256 (aligned stats copy)
    // and 338 (unaligned).

    // Totals: no `out` 12, empty 18, a packet 75/96/117/138 (by length).

    // Totals by arm (seed % 8): drained 235; peek 112/154 and peek-last
    // 321/363 (by length); copy too small 30; copy 282/490 (source aligned or
    // not); refill refused 41, same sequence 69, new sequence 78 (copy too
    // small) and 330 (copied).

    // Totals: window full 36 (packet 40), sent 125 (packet 129).

    // Totals: default name 101, given name 99.

    // Totals: default name 107, given name 105.

    // -----------------------------------------------------------------------
    // The lobby fixtures: one `LobbyApi` object, the game's image, and gated
    // fakes for the heap and the tick.

    // Fixture regions (clear of the logging fake's pointers at 0x800000-
    // 0x83fff0 below and its call log at 0x900000 above).

    thread_local! {
        /// Re-entries of a hand body at each resume head ([`counted!`]);
        /// `drive`'s own count pools both sides.
        static HAND_RESUMES: std::cell::RefCell<std::collections::BTreeMap<u32, u32>> =
            const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    }

    /// Count a hand body's re-entries: every call with `pc` other than the
    /// function's entry is a resume at a loop head.
    pub(crate) fn count_resume(c: &Cpu, entry: u32) {
        if c.pc != entry {
            HAND_RESUMES.with(|r| *r.borrow_mut().entry(c.pc).or_default() += 1);
        }
    }

    /// `check_events`, then require that the hand side itself was re-entered
    /// at each of `heads` (pass a [`counted!`] hand).
    pub(crate) fn check_resumes(
        name: &str,
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        heads: &[u32],
        setup: &dyn Fn(&mut Cpu, u32) -> Events,
    ) {
        HAND_RESUMES.with(|r| r.borrow_mut().clear());
        check_events(generated, hand, seeds, setup);
        let got = HAND_RESUMES.with(|r| std::mem::take(&mut *r.borrow_mut()));
        for h in heads {
            assert!(
                got.get(h).copied().unwrap_or(0) > 0,
                "{name}: the hand side never resumed at {h:#x} ({got:x?})"
            );
        }
    }

    // Seed digits: count (% 3), flag (/ 3 % 2), re-arm tick (/ 6 % 4: never,
    // 3 or exactly 6 ticks ago, long ago), `lenp` (/ 24 % 3), `out`
    // (/ 72 % 2). Totals: flagged 17; a reply taken with
    // the flag set 28/44 (no `lenp`, without/with `out`), 75/91 (`lenp`
    // kept), 79/95 (`lenp` capped); re-armed after a reply 1883..1950 (the
    // same six, plus the cache invalidate); no reply: re-arm too recent 147,
    // re-arm 236 (never armed) and 360 (stale), with an empty buffer 1872
    // and 1996 (plus the invalidate).

    driven!(pings_gen, ee::s14::f_003e7c40__generated);

    driven!(reset_gen, ee::s14::f_003e80c0__generated);

    driven!(select_list_gen, ee::s14::f_003e8368__generated);

    driven!(destroy_list_gen, ee::s14::f_003e8688__generated);

    driven!(send_gen_driven, ee::s14::f_003e8b10__generated);

    driven!(trim_rank_gen, ee::s14::f_003e9160__generated);

    driven!(pick_room_gen, ee::s14::f_003e9378__generated);

    use ssx3_ee_rt::Cpu;

    driven!(gen_update_driven, ee::s14::f_003e95c8__generated);
}
