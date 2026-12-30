//! `src/replay/replaycache.cpp`, part 9, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-replay-replaycache-9`): the accessors of the three instrument-sequence track kinds
//! (span, event, ramp). Each kind has the same five leaves: the address of its value slot, a
//! word it keeps, its type code, its channel and an "is started" flag.
//!
//! The channels are typed (`ssx3_game_base::inseq_state`, issue #407: span = block channel,
//! event = event channel, ramp = object channel): the channel is `mpOwner` (`+0xc`) and "started"
//! is `mpData` (`+0x8`) in every kind; the value slot (`GetValue`) and the extra word (`v05`,
//! `GetCustom`) differ per kind. The value pointer is an address inside the typed channel: its
//! readers take a window. None of the functions calls anything, so there are no fakes.
//!
//! Not reproduced on purpose: cycle charges and the register leftovers (the old bodies leave only
//! `v0` and `ra`).

use crate::abi::{ret, set_ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::{read_channel_block, read_channel_event, read_channel_object};

/// `mNumActiveBlocks` of a block channel.
const SPAN_VALUE: u32 = 0x28;
const SPAN_TYPE: u32 = 2;

/// `InSeq_SpanTrackGetValuePtr(track)`: the address of `mNumActiveBlocks`.
pub fn span_track_get_value_ptr(track: u32) -> u32 {
    track.wrapping_add(SPAN_VALUE)
}

/// `InSeq_SpanTrack_v05(track)`: `mpActiveBlockList`.
pub fn span_track_v05(c: &mut Cpu, track: u32) -> u32 {
    read_channel_block(c, track, |t| t.active_block_list)
}

/// `InSeq_SpanTrackGetType()`: the track kind code.
pub fn span_track_get_type() -> u32 {
    SPAN_TYPE
}

/// `InSeq_SpanTrackGetChannel(track)`: `mpOwner`.
pub fn span_track_get_channel(c: &mut Cpu, track: u32) -> u32 {
    read_channel_block(c, track, |t| t.owner)
}

/// `InSeq_SpanTrackIsStarted(track)`: `mpData` is non-zero.
pub fn span_track_is_started(c: &mut Cpu, track: u32) -> bool {
    read_channel_block(c, track, |t| t.data) != 0
}

/// `mNumActiveEvents` of an event channel.
const EVENT_VALUE: u32 = 0x20;
const EVENT_TYPE: u32 = 3;

/// `InSeq_EventTrackGetValuePtr(track)`: the address of `mNumActiveEvents`.
pub fn event_track_get_value_ptr(track: u32) -> u32 {
    track.wrapping_add(EVENT_VALUE)
}

/// `InSeq_EventTrack_v05(track)`: `mpEventArray`.
pub fn event_track_v05(c: &mut Cpu, track: u32) -> u32 {
    read_channel_event(c, track, |t| t.event_array)
}

/// `InSeq_EventTrackGetType()`: the track kind code.
pub fn event_track_get_type() -> u32 {
    EVENT_TYPE
}

/// `InSeq_EventTrackGetChannel(track)`: `mpOwner`.
pub fn event_track_get_channel(c: &mut Cpu, track: u32) -> u32 {
    read_channel_event(c, track, |t| t.owner)
}

/// `InSeq_EventTrackIsStarted(track)`: `mpData` is non-zero.
pub fn event_track_is_started(c: &mut Cpu, track: u32) -> bool {
    read_channel_event(c, track, |t| t.data) != 0
}

/// `mNumActiveObjects` of an object channel.
const RAMP_VALUE: u32 = 0x24;
const RAMP_TYPE: u32 = 1;

/// `InSeq_RampTrackGetValuePtr(track)`: the address of `mNumActiveObjects`.
pub fn ramp_track_get_value_ptr(track: u32) -> u32 {
    track.wrapping_add(RAMP_VALUE)
}

/// `InSeq_RampTrack_v05(track)`: `mpActiveObjectList`.
pub fn ramp_track_v05(c: &mut Cpu, track: u32) -> u32 {
    read_channel_object(c, track, |t| t.active_object_list)
}

/// `InSeq_RampTrackGetType()`: the track kind code.
pub fn ramp_track_get_type() -> u32 {
    RAMP_TYPE
}

/// `InSeq_RampTrackGetChannel(track)`: `mpOwner`.
pub fn ramp_track_get_channel(c: &mut Cpu, track: u32) -> u32 {
    read_channel_object(c, track, |t| t.owner)
}

/// `InSeq_RampTrackIsStarted(track)`: `mpData` is non-zero.
pub fn ramp_track_is_started(c: &mut Cpu, track: u32) -> bool {
    read_channel_object(c, track, |t| t.data) != 0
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

fn a_span_value_ptr(c: &mut Cpu) {
    adapt(c, e_span_value_ptr)
}

fn e_span_value_ptr(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = span_track_get_value_ptr(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_span_v05(c: &mut Cpu) {
    adapt(c, e_span_v05)
}

fn e_span_v05(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let t = a.w(0);
        span_track_v05(c, t)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

leaf!(a_span_type, |_c| span_track_get_type());
fn a_span_channel(c: &mut Cpu) {
    adapt(c, e_span_channel)
}

fn e_span_channel(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let t = a.w(0);
        span_track_get_channel(c, t)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_span_started(c: &mut Cpu) {
    adapt(c, e_span_started)
}

fn e_span_started(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let t = a.w(0);
        span_track_is_started(c, t) as u32
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_event_value_ptr(c: &mut Cpu) {
    adapt(c, e_event_value_ptr)
}

fn e_event_value_ptr(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = event_track_get_value_ptr(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_event_v05(c: &mut Cpu) {
    adapt(c, e_event_v05)
}

fn e_event_v05(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let t = a.w(0);
        event_track_v05(c, t)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

leaf!(a_event_type, |_c| event_track_get_type());
fn a_event_channel(c: &mut Cpu) {
    adapt(c, e_event_channel)
}

fn e_event_channel(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let t = a.w(0);
        event_track_get_channel(c, t)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_event_started(c: &mut Cpu) {
    adapt(c, e_event_started)
}

fn e_event_started(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let t = a.w(0);
        event_track_is_started(c, t) as u32
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_ramp_value_ptr(c: &mut Cpu) {
    adapt(c, e_ramp_value_ptr)
}

fn e_ramp_value_ptr(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = ramp_track_get_value_ptr(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_ramp_v05(c: &mut Cpu) {
    adapt(c, e_ramp_v05)
}

fn e_ramp_v05(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let t = a.w(0);
        ramp_track_v05(c, t)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

leaf!(a_ramp_type, |_c| ramp_track_get_type());
fn a_ramp_channel(c: &mut Cpu) {
    adapt(c, e_ramp_channel)
}

fn e_ramp_channel(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let t = a.w(0);
        ramp_track_get_channel(c, t)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_ramp_started(c: &mut Cpu) {
    adapt(c, e_ramp_started)
}

fn e_ramp_started(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let t = a.w(0);
        ramp_track_is_started(c, t) as u32
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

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

#[cfg(test)]
mod tests {
    /// The boundary oracle for functions that call nothing (no minimum call count).
    fn boundary_leaf(
        typed: fn(&mut ssx3_ee_rt::Cpu),
        seeds: u32,
        setup: &dyn Fn(&mut ssx3_ee_rt::Cpu, u32),
    ) {
        crate::difftest::fakes::boundary_mapped(
            typed,
            seeds,
            setup,
            crate::difftest::fakes::kernel_map,
            &[],
        )
    }

    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, adopt_stale};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::{
        ScriptChannelBlock, ScriptChannelEvent, ScriptChannelObject,
    };

    const SEEDS: u32 = 100;
    /// Fixture data lives in `DATA+0x78000..0x80000`.
    const OBJ: u32 = DATA + 0x78000;

    /// Adopt the channel of each kind at `OBJ`, its block stale.
    fn block(c: &mut Cpu, at: u32) {
        adopt_stale::<ScriptChannelBlock>(c, at);
    }
    fn event(c: &mut Cpu, at: u32) {
        adopt_stale::<ScriptChannelEvent>(c, at);
    }
    fn object(c: &mut Cpu, at: u32) {
        adopt_stale::<ScriptChannelObject>(c, at);
    }

    /// With `obj`, the channel at `OBJ` (adopted by `obj` on half of the seeds); without it a
    /// random argument.
    fn run(typed: fn(&mut Cpu), entry: u32, obj: Option<fn(&mut Cpu, u32)>) {
        boundary_leaf(typed, SEEDS, &|c, seed| {
            let mut r: Rng = fakes::machine(c, seed, 0x7c09_0000 ^ entry as u64, 0);
            c.pc = entry;
            c.g[A0][0] = sx(OBJ);
            if let Some(adopt) = obj {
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
                if r.next_u32() % 2 == 0 {
                    adopt(c, OBJ);
                }
            } else {
                c.g[A0][0] = sx(r.next_u32());
            }
        });
    }

    /// `InSeq_SpanTrackGetValuePtr` (0x275328) against the generated body.
    #[test]
    fn span_track_value_ptr_boundary() {
        run(a_span_value_ptr, 0x275328, None);
    }

    /// `InSeq_SpanTrack_v05` (0x275330) against the generated body.
    #[test]
    fn span_track_v05_boundary() {
        run(a_span_v05, 0x275330, Some(block));
    }

    /// `InSeq_SpanTrackGetType` (0x275338) against the generated body.
    #[test]
    fn span_track_type_boundary() {
        run(a_span_type, 0x275338, None);
    }

    /// `InSeq_SpanTrackGetChannel` (0x275340) against the generated body.
    #[test]
    fn span_track_channel_boundary() {
        run(a_span_channel, 0x275340, Some(block));
    }

    /// `InSeq_SpanTrackIsStarted` (0x275348) against the generated body; the object's words are zero, one, negative and random.
    #[test]
    fn span_track_started_boundary() {
        run(a_span_started, 0x275348, Some(block));
    }

    /// `InSeq_EventTrackGetValuePtr` (0x275358) against the generated body.
    #[test]
    fn event_track_value_ptr_boundary() {
        run(a_event_value_ptr, 0x275358, None);
    }

    /// `InSeq_EventTrack_v05` (0x275360) against the generated body.
    #[test]
    fn event_track_v05_boundary() {
        run(a_event_v05, 0x275360, Some(event));
    }

    /// `InSeq_EventTrackGetType` (0x275368) against the generated body.
    #[test]
    fn event_track_type_boundary() {
        run(a_event_type, 0x275368, None);
    }

    /// `InSeq_EventTrackGetChannel` (0x275370) against the generated body.
    #[test]
    fn event_track_channel_boundary() {
        run(a_event_channel, 0x275370, Some(event));
    }

    /// `InSeq_EventTrackIsStarted` (0x275378) against the generated body; the object's words are zero, one, negative and random.
    #[test]
    fn event_track_started_boundary() {
        run(a_event_started, 0x275378, Some(event));
    }

    /// `InSeq_RampTrackGetValuePtr` (0x275388) against the generated body.
    #[test]
    fn ramp_track_value_ptr_boundary() {
        run(a_ramp_value_ptr, 0x275388, None);
    }

    /// `InSeq_RampTrack_v05` (0x275390) against the generated body.
    #[test]
    fn ramp_track_v05_boundary() {
        run(a_ramp_v05, 0x275390, Some(object));
    }

    /// `InSeq_RampTrackGetType` (0x275398) against the generated body.
    #[test]
    fn ramp_track_type_boundary() {
        run(a_ramp_type, 0x275398, None);
    }

    /// `InSeq_RampTrackGetChannel` (0x2753a0) against the generated body.
    #[test]
    fn ramp_track_channel_boundary() {
        run(a_ramp_channel, 0x2753a0, Some(object));
    }

    /// `InSeq_RampTrackIsStarted` (0x2753a8) against the generated body; the object's words are zero, one, negative and random.
    #[test]
    fn ramp_track_started_boundary() {
        run(a_ramp_started, 0x2753a8, Some(object));
    }
}
