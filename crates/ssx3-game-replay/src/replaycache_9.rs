//! `src/replay/replaycache.cpp`, part 9, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-replay-replaycache-9`): the accessors of the three instrument-sequence track kinds
//! (span, event, ramp). Each kind has the same five leaves: the address of its value slot, a
//! word it keeps, its type code, its channel and an "is started" flag.
//!
//! A track object keeps the channel at `+0xc` and the started word at `+0x8`; the value slot and
//! the extra word (`v05`) sit at a different offset per kind (constants below). None of the
//! functions calls anything, so there are no fakes.
//!
//! Not reproduced on purpose: cycle charges and the register leftovers (the old bodies leave only
//! `v0` and `ra`).

use crate::abi::{arg, ret, set_ret};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Offset of the channel word (all kinds).
const TRACK_CHANNEL: u32 = 0xc;
/// Offset of the started word (all kinds).
const TRACK_STARTED: u32 = 0x8;

const SPAN_VALUE: u32 = 0x28;
const SPAN_V05: u32 = 0x24;
const SPAN_TYPE: u32 = 2;

/// `InSeq_SpanTrackGetValuePtr(track)`: the address of the value slot.
pub fn span_track_get_value_ptr(track: u32) -> u32 {
    track.wrapping_add(SPAN_VALUE)
}

/// `InSeq_SpanTrack_v05(track)`: the word at `+0x24`.
pub fn span_track_v05(c: &mut Cpu, track: u32) -> u32 {
    c.lw(track.wrapping_add(SPAN_V05)) as u32
}

/// `InSeq_SpanTrackGetType()`: the track kind code.
pub fn span_track_get_type() -> u32 {
    SPAN_TYPE
}

/// `InSeq_SpanTrackGetChannel(track)`.
pub fn span_track_get_channel(c: &mut Cpu, track: u32) -> u32 {
    c.lw(track.wrapping_add(TRACK_CHANNEL)) as u32
}

/// `InSeq_SpanTrackIsStarted(track)`: the started word is non-zero.
pub fn span_track_is_started(c: &mut Cpu, track: u32) -> bool {
    c.lw(track.wrapping_add(TRACK_STARTED)) as u32 != 0
}

const EVENT_VALUE: u32 = 0x20;
const EVENT_V05: u32 = 0x1c;
const EVENT_TYPE: u32 = 3;

/// `InSeq_EventTrackGetValuePtr(track)`: the address of the value slot.
pub fn event_track_get_value_ptr(track: u32) -> u32 {
    track.wrapping_add(EVENT_VALUE)
}

/// `InSeq_EventTrack_v05(track)`: the word at `+0x1c`.
pub fn event_track_v05(c: &mut Cpu, track: u32) -> u32 {
    c.lw(track.wrapping_add(EVENT_V05)) as u32
}

/// `InSeq_EventTrackGetType()`: the track kind code.
pub fn event_track_get_type() -> u32 {
    EVENT_TYPE
}

/// `InSeq_EventTrackGetChannel(track)`.
pub fn event_track_get_channel(c: &mut Cpu, track: u32) -> u32 {
    c.lw(track.wrapping_add(TRACK_CHANNEL)) as u32
}

/// `InSeq_EventTrackIsStarted(track)`: the started word is non-zero.
pub fn event_track_is_started(c: &mut Cpu, track: u32) -> bool {
    c.lw(track.wrapping_add(TRACK_STARTED)) as u32 != 0
}

const RAMP_VALUE: u32 = 0x24;
const RAMP_V05: u32 = 0x20;
const RAMP_TYPE: u32 = 1;

/// `InSeq_RampTrackGetValuePtr(track)`: the address of the value slot.
pub fn ramp_track_get_value_ptr(track: u32) -> u32 {
    track.wrapping_add(RAMP_VALUE)
}

/// `InSeq_RampTrack_v05(track)`: the word at `+0x20`.
pub fn ramp_track_v05(c: &mut Cpu, track: u32) -> u32 {
    c.lw(track.wrapping_add(RAMP_V05)) as u32
}

/// `InSeq_RampTrackGetType()`: the track kind code.
pub fn ramp_track_get_type() -> u32 {
    RAMP_TYPE
}

/// `InSeq_RampTrackGetChannel(track)`.
pub fn ramp_track_get_channel(c: &mut Cpu, track: u32) -> u32 {
    c.lw(track.wrapping_add(TRACK_CHANNEL)) as u32
}

/// `InSeq_RampTrackIsStarted(track)`: the started word is non-zero.
pub fn ramp_track_is_started(c: &mut Cpu, track: u32) -> bool {
    c.lw(track.wrapping_add(TRACK_STARTED)) as u32 != 0
}

// --- Register adapters. -------------------------------------------------------------------------

macro_rules! leaf {
    ($name:ident, |$c:ident| $value:expr) => {
        fn $name($c: &mut Cpu) {
            let v: u32 = $value;
            set_ret($c, v);
            ret($c);
        }
    };
}

leaf!(a_span_value_ptr, |c| span_track_get_value_ptr(arg(c, 0)));
leaf!(a_span_v05, |c| {
    let t = arg(c, 0);
    span_track_v05(c, t)
});
leaf!(a_span_type, |_c| span_track_get_type());
leaf!(a_span_channel, |c| {
    let t = arg(c, 0);
    span_track_get_channel(c, t)
});
leaf!(a_span_started, |c| {
    let t = arg(c, 0);
    span_track_is_started(c, t) as u32
});

leaf!(a_event_value_ptr, |c| event_track_get_value_ptr(arg(c, 0)));
leaf!(a_event_v05, |c| {
    let t = arg(c, 0);
    event_track_v05(c, t)
});
leaf!(a_event_type, |_c| event_track_get_type());
leaf!(a_event_channel, |c| {
    let t = arg(c, 0);
    event_track_get_channel(c, t)
});
leaf!(a_event_started, |c| {
    let t = arg(c, 0);
    event_track_is_started(c, t) as u32
});

leaf!(a_ramp_value_ptr, |c| ramp_track_get_value_ptr(arg(c, 0)));
leaf!(a_ramp_v05, |c| {
    let t = arg(c, 0);
    ramp_track_v05(c, t)
});
leaf!(a_ramp_type, |_c| ramp_track_get_type());
leaf!(a_ramp_channel, |c| {
    let t = arg(c, 0);
    ramp_track_get_channel(c, t)
});
leaf!(a_ramp_started, |c| {
    let t = arg(c, 0);
    ramp_track_is_started(c, t) as u32
});

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x00275328, a_span_value_ptr, "InSeq_SpanTrackGetValuePtr"),
    (0x00275330, a_span_v05, "InSeq_SpanTrack_v05"),
    (0x00275338, a_span_type, "InSeq_SpanTrackGetType"),
    (0x00275340, a_span_channel, "InSeq_SpanTrackGetChannel"),
    (0x00275348, a_span_started, "InSeq_SpanTrackIsStarted"),
    (0x00275358, a_event_value_ptr, "InSeq_EventTrackGetValuePtr"),
    (0x00275360, a_event_v05, "InSeq_EventTrack_v05"),
    (0x00275368, a_event_type, "InSeq_EventTrackGetType"),
    (0x00275370, a_event_channel, "InSeq_EventTrackGetChannel"),
    (0x00275378, a_event_started, "InSeq_EventTrackIsStarted"),
    (0x00275388, a_ramp_value_ptr, "InSeq_RampTrackGetValuePtr"),
    (0x00275390, a_ramp_v05, "InSeq_RampTrack_v05"),
    (0x00275398, a_ramp_type, "InSeq_RampTrackGetType"),
    (0x002753a0, a_ramp_channel, "InSeq_RampTrackGetChannel"),
    (0x002753a8, a_ramp_started, "InSeq_RampTrackIsStarted"),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    /// The boundary oracle for functions that call nothing (no minimum call count).
    fn boundary_leaf(
        old: fn(&mut ssx3_ee_rt::Cpu),
        typed: fn(&mut ssx3_ee_rt::Cpu),
        seeds: u32,
        setup: &dyn Fn(&mut ssx3_ee_rt::Cpu, u32),
    ) {
        crate::difftest::fakes::boundary_mapped(
            old,
            typed,
            seeds,
            setup,
            crate::difftest::fakes::kernel_map,
            &[],
        )
    }

    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{Rng, DATA};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 100;
    /// Fixture data lives in `DATA+0x78000..0x80000`.
    const OBJ: u32 = DATA + 0x78000;

    fn run(old: fn(&mut Cpu), typed: fn(&mut Cpu), entry: u32, with_obj: bool) {
        boundary_leaf(old, typed, SEEDS, &|c, seed| {
            let mut r: Rng = fakes::machine(c, seed, 0x7c09_0000 ^ entry as u64, 0);
            c.pc = entry;
            c.g[A0][0] = sx(OBJ);
            if with_obj {
                for w in 0..16 {
                    // Words: random, with zero and sign-bit values mixed in so the started
                    // test sees zero, small, and negative words.
                    let v = match r.next_u32() % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 0x8000_0000,
                        _ => r.next_u32(),
                    };
                    c.bus.write32(OBJ + 4 * w, v);
                }
            } else {
                c.g[A0][0] = sx(r.next_u32());
            }
        });
    }

    /// `InSeq_SpanTrackGetValuePtr` (0x275328) against the generated body.
    #[test]
    fn span_track_value_ptr_boundary() {
        run(
            ssx3_ee::s07::f_00275328__generated,
            a_span_value_ptr,
            0x275328,
            false,
        );
    }

    /// `InSeq_SpanTrack_v05` (0x275330) against the generated body.
    #[test]
    fn span_track_v05_boundary() {
        run(
            ssx3_ee::s07::f_00275330__generated,
            a_span_v05,
            0x275330,
            true,
        );
    }

    /// `InSeq_SpanTrackGetType` (0x275338) against the generated body.
    #[test]
    fn span_track_type_boundary() {
        run(
            ssx3_ee::s07::f_00275338__generated,
            a_span_type,
            0x275338,
            false,
        );
    }

    /// `InSeq_SpanTrackGetChannel` (0x275340) against the generated body.
    #[test]
    fn span_track_channel_boundary() {
        run(
            ssx3_ee::s07::f_00275340__generated,
            a_span_channel,
            0x275340,
            true,
        );
    }

    /// `InSeq_SpanTrackIsStarted` (0x275348) against the generated body; the object's words are zero, one, negative and random.
    #[test]
    fn span_track_started_boundary() {
        run(
            ssx3_ee::s07::f_00275348__generated,
            a_span_started,
            0x275348,
            true,
        );
    }

    /// `InSeq_EventTrackGetValuePtr` (0x275358) against the generated body.
    #[test]
    fn event_track_value_ptr_boundary() {
        run(
            ssx3_ee::s07::f_00275358__generated,
            a_event_value_ptr,
            0x275358,
            false,
        );
    }

    /// `InSeq_EventTrack_v05` (0x275360) against the generated body.
    #[test]
    fn event_track_v05_boundary() {
        run(
            ssx3_ee::s07::f_00275360__generated,
            a_event_v05,
            0x275360,
            true,
        );
    }

    /// `InSeq_EventTrackGetType` (0x275368) against the generated body.
    #[test]
    fn event_track_type_boundary() {
        run(
            ssx3_ee::s07::f_00275368__generated,
            a_event_type,
            0x275368,
            false,
        );
    }

    /// `InSeq_EventTrackGetChannel` (0x275370) against the generated body.
    #[test]
    fn event_track_channel_boundary() {
        run(
            ssx3_ee::s07::f_00275370__generated,
            a_event_channel,
            0x275370,
            true,
        );
    }

    /// `InSeq_EventTrackIsStarted` (0x275378) against the generated body; the object's words are zero, one, negative and random.
    #[test]
    fn event_track_started_boundary() {
        run(
            ssx3_ee::s07::f_00275378__generated,
            a_event_started,
            0x275378,
            true,
        );
    }

    /// `InSeq_RampTrackGetValuePtr` (0x275388) against the generated body.
    #[test]
    fn ramp_track_value_ptr_boundary() {
        run(
            ssx3_ee::s07::f_00275388__generated,
            a_ramp_value_ptr,
            0x275388,
            false,
        );
    }

    /// `InSeq_RampTrack_v05` (0x275390) against the generated body.
    #[test]
    fn ramp_track_v05_boundary() {
        run(
            ssx3_ee::s07::f_00275390__generated,
            a_ramp_v05,
            0x275390,
            true,
        );
    }

    /// `InSeq_RampTrackGetType` (0x275398) against the generated body.
    #[test]
    fn ramp_track_type_boundary() {
        run(
            ssx3_ee::s07::f_00275398__generated,
            a_ramp_type,
            0x275398,
            false,
        );
    }

    /// `InSeq_RampTrackGetChannel` (0x2753a0) against the generated body.
    #[test]
    fn ramp_track_channel_boundary() {
        run(
            ssx3_ee::s07::f_002753a0__generated,
            a_ramp_channel,
            0x2753a0,
            true,
        );
    }

    /// `InSeq_RampTrackIsStarted` (0x2753a8) against the generated body; the object's words are zero, one, negative and random.
    #[test]
    fn ramp_track_started_boundary() {
        run(
            ssx3_ee::s07::f_002753a8__generated,
            a_ramp_started,
            0x2753a8,
            true,
        );
    }
}
