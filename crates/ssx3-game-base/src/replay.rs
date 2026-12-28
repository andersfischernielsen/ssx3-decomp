//! The replay (`docs/plans/typed-state.md`, `target/gate/native/rp/plan.md`): `cReplay` and its
//! frames, four typed parts each keyed at its own address.
//!
//! - [`Replay`]: the manager's own words at `replay` (state, ticks, links, the save writer).
//! - [`ReplayFrame`] (`cReplayFrame`, 0x38): 16 at `replay + 0x2c + k * 0x38`, and one in each
//!   playback manager at `+0x14`: the stream header (`block`, the cursors, the size), the links,
//!   the frame type and ticks. The vptr stays guest.
//! - [`ReplayFrameList`] (`cReplayFrameList`, 0xc): the frame list at `+0x3b0` and the free list
//!   at `+0x3bc`.
//! - [`ReplayHighlight`] (`cReplayHighlight`, 0xb4): two at `replay + 0x494 + i * 0xb4`.
//!
//! The links stay `u32` frame addresses, as the guest holds them: each is the key of the frame
//! it points to.
//!
//! What stays guest: the recorded bytes (every frame's Frame Block, the save buffers, the input
//! caches' command frames: the file boundary), the frame vptrs, the save and load file formats
//! and the playback manager's own words.

use crate::race::metrix::RiderStats;
use ssx3_ee_rt::Cpu;

/// The replay's allocation (`new(0x688, "Replay")`).
pub const REPLAY_SIZE: u32 = 0x688;
/// The first frame.
pub const FRAMES_AT: u32 = 0x2c;
/// The distance between two frames.
pub const FRAME_STRIDE: u32 = 0x38;
/// Frames in a replay.
pub const FRAMES: u32 = 16;
/// `FrameList`.
pub const FRAME_LIST_AT: u32 = 0x3b0;
/// `FreeFrameList`.
pub const FREE_FRAME_LIST_AT: u32 = 0x3bc;
/// The first highlight.
pub const HIGHLIGHTS_AT: u32 = 0x494;
/// The distance between two highlights.
pub const HIGHLIGHT_STRIDE: u32 = 0xb4;
/// Highlights in a replay.
pub const HIGHLIGHTS: u32 = 2;
/// The frame in a playback manager.
pub const PLAYBACK_MAN_FRAME: u32 = 0x14;

/// The address of frame `k` of the replay at `replay`.
pub fn frame_addr(replay: u32, k: u32) -> u32 {
    replay.wrapping_add(FRAMES_AT + k * FRAME_STRIDE)
}

/// The address of highlight `i` of the replay at `replay`.
pub fn highlight_addr(replay: u32, i: u32) -> u32 {
    replay.wrapping_add(HIGHLIGHTS_AT + i * HIGHLIGHT_STRIDE)
}

/// Whether a replay state plays back (`State != 0 && State < 10`, signed).
pub fn is_playback(state: u32) -> bool {
    state != 0 && (state as i32) < 10
}

ssx3_ee_rt::guest_struct! {
    /// `cReplay`'s own words (the frames, the two lists and the highlights are parts).
    pub struct Replay: 0x688 {
        0x000 =>
            /// `State`.
            pub state: u32,
        0x004 =>
            /// `SaveState`.
            pub save_state: u32,
        0x008 =>
            /// `MaxFrames`.
            pub max_frames: i32,
        0x00c =>
            /// `MaxPlayerHighlights`.
            pub max_player_highlights: i32,
        0x010 =>
            /// `MaxChapters`.
            pub max_chapters: i32,
        0x014 =>
            /// `FrameBlockSize`.
            pub frame_block_size: u32,
        0x018 =>
            /// `SaveFrameTicks`.
            pub save_frame_ticks: i32,
        0x01c =>
            /// `SkipFrameTicks`.
            pub skip_frame_ticks: i32,
        0x020 =>
            /// `SkipFrame`.
            pub skip_frame: u32,
        0x024 =>
            /// `RestoreCamera`.
            pub restore_camera: u32,
        0x028 =>
            /// `PadNum`.
            pub pad_num: u32,
        0x3ac =>
            /// `NextCandidate`: a frame address.
            pub next_candidate: u32,
        0x3c8 =>
            /// `RecordTick`.
            pub record_tick: i32,
        0x3cc =>
            /// `EndRecordTick`.
            pub end_record_tick: i32,
        0x3d0 =>
            /// `SaveFrame`: a frame address.
            pub save_frame: u32,
        0x3d4 =>
            /// `InstantReplayFrame`: a frame address.
            pub instant_replay_frame: u32,
        0x3d8 =>
            /// `InstantReplayStats`.
            pub instant_replay_stats: RiderStats,
        0x484 =>
            /// `PlaybackTick`.
            pub playback_tick: i32,
        0x488 =>
            /// `PlaybackFrame`: a frame address.
            pub playback_frame: u32,
        0x48c =>
            /// `InputCache`: the two `cReplayCache` addresses.
            pub input_cache: [u32; 2],
        0x5fc =>
            /// `Chapters`: bit masks.
            pub chapters: [u32; 2],
        0x604 =>
            /// `NextFrame`.
            pub next_frame: u32,
        0x608 =>
            /// `Loaded`.
            pub loaded: u32,
        0x60c =>
            /// `EndReplay`.
            pub end_replay: u32,
        0x610 =>
            /// `ReplayError`.
            pub replay_error: u32,
        0x614 =>
            /// `ShowError`.
            pub show_error: i32,
        0x618 =>
            /// `Cmd`.
            pub cmd: u32,
        0x61c =>
            /// `AutoReplay`.
            pub auto_replay: u32,
        0x620 =>
            /// `InstantReplay`.
            pub instant_replay: u32,
        0x624 =>
            /// `StartInstantReplay`.
            pub start_instant_replay: u32,
        0x628 =>
            /// `PauseRecord`.
            pub pause_record: u32,
        0x62c =>
            /// `PauseRecordTick`.
            pub pause_record_tick: i32,
        0x630 =>
            /// `CurrentReplayCamIndex`.
            pub current_replay_cam_index: i32,
        0x634 =>
            /// `CurrentInstantReplayCamIndex`.
            pub current_instant_replay_cam_index: i32,
        0x638 =>
            /// `WriteState`.
            pub write_state: u32,
        0x63c =>
            /// `WriteBlock`: a guest buffer.
            pub write_block: u32,
        0x640 =>
            /// `WriteTmp`: a guest buffer.
            pub write_tmp: u32,
        0x644 =>
            /// `WriteSrc`.
            pub write_src: u32,
        0x648 =>
            /// `WriteSrcSize`.
            pub write_src_size: i32,
        0x64c =>
            /// `WriteSize`.
            pub write_size: i32,
        0x650 =>
            /// `WriteData`.
            pub write_data: u32,
        0x654 =>
            /// `WriteIndex`.
            pub write_index: i32,
        0x658 =>
            /// `WriteIndexMax`.
            pub write_index_max: i32,
        0x65c =>
            /// `WriteFrame`: a frame address.
            pub write_frame: u32,
        0x660 =>
            /// `WriteBlockData`.
            pub write_block_data: u32,
        0x664 =>
            /// `WriteBlockDataSize`.
            pub write_block_data_size: i32,
        0x668 =>
            /// `WriteFrameCount`.
            pub write_frame_count: i32,
        0x66c =>
            /// `WriteCmdFrame`.
            pub write_cmd_frame: u32,
        0x670 =>
            /// `WriteCmdFrameSize`.
            pub write_cmd_frame_size: i32,
        0x674 =>
            /// `WriteCacheSave`: points into `WriteTmp`.
            pub write_cache_save: u32,
        0x678 =>
            /// `WriteSaveSize`.
            pub write_save_size: i32,
        0x67c =>
            /// `WriteRemaining`.
            pub write_remaining: i32,
        0x680 =>
            /// `WriteCheckSum`: `Size`, `CheckSum`.
            pub write_check_sum: [u32; 2],
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `cReplayFrame` with its `cReplayFramePtr` base (the vptr at `+0` stays guest).
    pub struct ReplayFrame: 0x38 {
        0x04 =>
            /// `Block`: the Frame Block, a guest buffer.
            pub block: u32,
        0x08 =>
            /// `WriteData`: the write cursor.
            pub write_data: u32,
        0x0c =>
            /// `ReadData`: the read cursor.
            pub read_data: u32,
        0x10 =>
            /// `Size`.
            pub size: i32,
        0x14 =>
            /// `Next`.
            pub next: u32,
        0x18 =>
            /// `Prev`.
            pub prev: u32,
        0x1c =>
            /// `FrameType.Type`.
            pub frame_type: u16,
        0x1e =>
            /// `FrameType.Highlights`: a bit per player.
            pub highlights: u8,
        0x1f =>
            /// `FrameType.Chapter`.
            pub chapter: u8,
        0x20 =>
            /// `Ranking`.
            pub ranking: [i32; 2],
        0x28 =>
            /// `HighlightEndTick`.
            pub highlight_end_tick: [i32; 2],
        0x30 =>
            /// `FrameStartTick`.
            pub frame_start_tick: i32,
        0x34 =>
            /// `FrameEndTick`.
            pub frame_end_tick: i32,
    }
    partial: true
}

impl ReplayFrame {
    /// `FrameType` as the one word the guest loads and stores.
    pub fn frame_type_word(&self) -> u32 {
        self.frame_type as u32 | (self.highlights as u32) << 16 | (self.chapter as u32) << 24
    }

    /// Store `FrameType` from its word.
    pub fn set_frame_type_word(&mut self, w: u32) {
        self.frame_type = w as u16;
        self.highlights = (w >> 16) as u8;
        self.chapter = (w >> 24) as u8;
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cReplayFrameList`.
    pub struct ReplayFrameList: 0xc {
        0x0 =>
            /// `Tail`: the oldest frame.
            pub tail: u32,
        0x4 =>
            /// `Head`: the newest frame (`addFrame` appends here).
            pub head: u32,
        0x8 =>
            /// `NumFrames`.
            pub num_frames: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cReplayHighlight`.
    pub struct ReplayHighlight: 0xb4 {
        0x00 =>
            /// `PlayerId`: -1 marks a free slot.
            pub player_id: i32,
        0x04 =>
            /// `Stats`.
            pub stats: RiderStats,
        0xb0 =>
            /// `Frame`: a frame address.
            pub frame: u32,
    }
}

/// Adopt the replay at `replay`: the header, the two lists and the two highlights (each frame is
/// adopted by its constructor, [`adopt_replay_frame`]).
pub fn adopt_replay(c: &mut Cpu, replay: u32) {
    c.object::<Replay>(replay);
    c.object::<ReplayFrameList>(replay.wrapping_add(FRAME_LIST_AT));
    c.object::<ReplayFrameList>(replay.wrapping_add(FREE_FRAME_LIST_AT));
    for i in 0..HIGHLIGHTS {
        c.object::<ReplayHighlight>(highlight_addr(replay, i));
    }
}

/// Adopt the frame at `frame`.
pub fn adopt_replay_frame(c: &mut Cpu, frame: u32) {
    c.object::<ReplayFrame>(frame);
}

/// Write back and drop the replay's own parts (not its frames).
pub fn release_replay(c: &mut Cpu, replay: u32) {
    c.release_object(replay);
    c.release_object(replay.wrapping_add(FRAME_LIST_AT));
    c.release_object(replay.wrapping_add(FREE_FRAME_LIST_AT));
    for i in 0..HIGHLIGHTS {
        c.release_object(highlight_addr(replay, i));
    }
}

/// Write back and drop the frame at `frame`.
pub fn release_replay_frame(c: &mut Cpu, frame: u32) {
    c.release_object(frame);
}

/// The replay's `State`.
pub fn replay_state(c: &mut Cpu, replay: u32) -> u32 {
    read_replay(c, replay, |r| r.state)
}

/// Read the replay at `at` (typed when live, else the guest words).
pub fn read_replay<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&Replay) -> R) -> R {
    c.read_object(at, f)
}

/// Change the replay at `at` (typed when live, else the guest words).
pub fn with_replay<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut Replay) -> R) -> R {
    c.with_view(at, f)
}

/// Read the frame at `at` (typed when live, else the guest words).
pub fn read_frame<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&ReplayFrame) -> R) -> R {
    c.read_object(at, f)
}

/// Change the frame at `at` (typed when live, else the guest words).
pub fn with_frame<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut ReplayFrame) -> R) -> R {
    c.with_view(at, f)
}

/// Read the frame list at `at` (typed when live, else the guest words).
pub fn read_frame_list<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&ReplayFrameList) -> R) -> R {
    c.read_object(at, f)
}

/// Change the frame list at `at` (typed when live, else the guest words).
pub fn with_frame_list<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut ReplayFrameList) -> R) -> R {
    c.with_view(at, f)
}

/// Read the highlight at `at` (typed when live, else the guest words).
pub fn read_highlight<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&ReplayHighlight) -> R) -> R {
    c.read_object(at, f)
}

/// Change the highlight at `at` (typed when live, else the guest words).
pub fn with_highlight<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut ReplayHighlight) -> R) -> R {
    c.with_view(at, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    const R: u32 = 0x0010_0000;

    fn pattern(n: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + 3) as u8).collect()
    }

    #[test]
    fn layouts() {
        Replay::check_layout();
        ReplayFrame::check_layout();
        ReplayFrameList::check_layout();
        ReplayHighlight::check_layout();
        assert_eq!(FRAMES_AT + FRAMES * FRAME_STRIDE, 0x3ac);
        assert_eq!(HIGHLIGHTS_AT + HIGHLIGHTS * HIGHLIGHT_STRIDE, 0x5fc);
        assert!(is_playback(1) && is_playback(9));
        assert!(!is_playback(0) && !is_playback(10));
        // Signed, as the guest compares it.
        assert!(is_playback(u32::MAX));
    }

    #[test]
    fn frame_type_word_round_trips() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(R, &pattern(0x38));
        let w = read_frame(&mut c, R, |f| f.frame_type_word());
        assert_eq!(w, c.bus.read32(R + 0x1c));
        with_frame(&mut c, R, |f| f.set_frame_type_word(0x1234_5678));
        assert_eq!(c.bus.read32(R + 0x1c), 0x1234_5678);
    }

    /// The 21 parts of one replay block change their own words and nothing else; the frame vptrs
    /// survive.
    #[test]
    fn parts_leave_their_neighbours_alone() {
        let mut c = Cpu::detached();
        let bytes = pattern(REPLAY_SIZE);
        c.bus.write_bytes(R, &bytes);
        let mut expect = bytes;
        let mut put = |at: u32, v: u32| {
            expect[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes());
        };
        adopt_replay(&mut c, R);
        for k in 0..FRAMES {
            adopt_replay_frame(&mut c, frame_addr(R, k));
        }

        let r = c.object::<Replay>(R);
        r.state = 3;
        r.pad_num = 1;
        r.next_candidate = 0x1111;
        r.write_check_sum = [7, 8];
        put(0x000, 3);
        put(0x028, 1);
        put(0x3ac, 0x1111);
        put(0x680, 7);
        put(0x684, 8);

        let f = c.object::<ReplayFrame>(frame_addr(R, 15));
        f.block = 0x2222;
        f.set_frame_type_word(0xaabb_ccdd);
        f.frame_end_tick = -5;
        let at = 0x2c + 15 * 0x38;
        put(at + 0x04, 0x2222);
        put(at + 0x1c, 0xaabb_ccdd);
        put(at + 0x34, -5i32 as u32);

        let l = c.object::<ReplayFrameList>(R + FREE_FRAME_LIST_AT);
        l.num_frames = 16;
        put(0x3bc + 8, 16);

        let h = c.object::<ReplayHighlight>(highlight_addr(R, 1));
        h.player_id = -1;
        h.frame = 0x3333;
        put(0x494 + 0xb4, u32::MAX);
        put(0x494 + 0xb4 + 0xb0, 0x3333);

        c.flush_objects();
        assert_eq!(c.bus.read_bytes(R, expect.len()), expect);
        release_replay(&mut c, R);
        for k in 0..FRAMES {
            release_replay_frame(&mut c, frame_addr(R, k));
        }
        assert_eq!(c.bus.read_bytes(R, expect.len()), expect);
    }
}
