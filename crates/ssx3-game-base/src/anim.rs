//! The animation controller and its data (`docs/plans/typed-state.md`): the rider's controller
//! (`cRiderAnim`, tag "RiderAnim", called `AnimController` in the old names), its six sequencers
//! (tag "Sequencers", `AnimSeqList`), the playing sequences (`cAnimSequence`, tag
//! "AnimSequence"), the database of loaded banks (`cAnimDataBase`, tag "AnimDataBase"), a bank
//! (`cAdfDataSource`, tag "AdfDataSource"), the game animation map (`cGameAnimMap`, tag
//! "GameAnimMap") and the channel caches (tag "AnimChanCache": a ring of [`ChanCacheNode`]s per
//! part).
//!
//! Each constructor adopts its object (a sequencer is adopted by `cAnimSequencer::init`, a ring
//! by `gGenCacheBucket`); frees drop them. Every reader and writer goes through the `read_*` and
//! `with_*` functions below, which act on the typed object when one lives at the pointer, else on
//! the guest bytes, so typed and untyped code agree at every step.
//!
//! What stays guest: the controller's vtable word (virtual calls load their targets through it),
//! a sequence's triggers (tag "AnimTrigger"), a bank's loaded archive (its headers, chunks, tags
//! and channel data: file data that `getFramePartData` also writes cache slots into), each
//! node's decoder state and the decoded channels behind it (`dcmpInitFrameAccessor` fills
//! them, the curve evaluation reads them through the pointer).

use ssx3_ee_rt::Cpu;

/// A pose (`tPose`): the position, then the orientation quaternion.
pub type Pose = [[f32; 4]; 2];

ssx3_ee_rt::guest_struct! {
    /// `cRiderAnim` (`cRiderAnimState`, `cRiderAnimBase`, then the rider links). Names from the
    /// reference C++ (`include/animation/rideranimbase.h`, `include/ai/rideranim.h`).
    pub struct RiderAnim: 0x70 {
        0x000 =>
            /// The AI animation playing on each sequencer (`CurrentAnimID[6]`; 0x1b6: none).
            pub current_anim_id: [i32; 6],
        0x018 =>
            /// Mirrored (`IsFlipped`, a word).
            pub is_flipped: i32,
        0x01c =>
            /// `FrameRateFactor`, copied to each new sequence's time scale.
            pub frame_rate_factor: f32,
        0x020 =>
            /// The bone mask copied to each new sequence (`GraftMask`; -1: all).
            pub graft_mask: u64,
        0x028 =>
            /// Alignment gap before the pose (`unk_028`).
            pub unk_028: [u32; 2],
        0x030 =>
            /// The orientation offset copied to each new sequence (`OrientationOffset`).
            pub orientation_offset: Pose,
        0x050 =>
            /// The six sequencers (`cAnimSequencer*`, one [`Sequencers`] block).
            pub sequencer: u32,
        0x054 =>
            /// The model the animation drives (`cAnimModel*`).
            pub anim_model: u32,
        0x05c =>
            /// Tail padding of the base (16-byte aligned by the pose).
            pub unk_05c: u32,
        0x060 =>
            /// The rider (`cRider*`, `linkToRider`).
            pub rider: u32,
        0x064 =>
            /// The front-end rider (`cFERider*`, `linkToFERider`).
            pub fe_rider: u32,
        0x068 =>
            /// Tail padding.
            pub unk_068: [u32; 2],
    }
    skip [(0x58, 0x4)]
}

/// Read the controller at `addr`: the typed one when one lives there, else its guest bytes.
pub fn read_anim<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&RiderAnim) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the controller at `addr`: the typed one when one lives there, else its guest bytes.
pub fn with_anim<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut RiderAnim) -> R) -> R {
    c.with_view(addr, f)
}

ssx3_ee_rt::guest_struct! {
    /// One sequencer (`cAnimSequencer`, 8 bytes): a counted list of the sequences playing on
    /// one channel, newest first. The controller's six live in one "Sequencers" block, each its
    /// own object at `sequencer + 8 * i`.
    pub struct Sequencer: 0x8 {
        0x0 =>
            /// The sequences in the list (`NumPlaying`).
            pub num_playing: i32,
        0x4 =>
            /// The first sequence (`PlayList`, linked through [`AnimSequence::next`]).
            pub play_list: u32,
    }
}

/// The bytes of one sequencer in the controller's block.
pub const SEQUENCER_SIZE: u32 = 0x8;
/// The sequencers of a controller.
pub const NUM_SEQUENCERS: u32 = 6;

/// Read the sequencer at `addr`.
pub fn read_sequencer<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&Sequencer) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the sequencer at `addr`.
pub fn with_sequencer<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut Sequencer) -> R) -> R {
    c.with_view(addr, f)
}

ssx3_ee_rt::guest_record! {
    /// One sub-animation of a sequence (`tSubAnim`, 0x1c bytes; the old names call it a track).
    pub struct SubAnim: 0x1c {
        0x00 =>
            /// The clip (`tAnimID`: bank in the low byte, clip index above).
            pub anim_id: u32,
        0x04 =>
            /// Seconds into the clip (`Time`).
            pub time: f32,
        0x08 =>
            /// `TimeScale`.
            pub time_scale: f32,
        0x0c =>
            /// The clip's length in seconds (`TotalTime`, `(frames - 1) / 30`).
            pub total_time: f32,
        0x10 =>
            /// `Weight`.
            pub weight: f32,
        0x14 =>
            /// Playing (`IsActive`, a word).
            pub is_active: i32,
        0x18 =>
            /// How it advances (`Type`, `eSequenceType`).
            pub kind: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cAnimSequence` (0xd0 bytes): one playing sequence of a sequencer. Names from the
    /// reference C++ (`include/animation/animsequencer.h`).
    pub struct AnimSequence: 0xd0 {
        0x000 =>
            /// The id it was started with (`SequenceID`).
            pub sequence_id: i32,
        0x004 =>
            /// Up to three blended sub-animations (`SubAnims[3]`).
            pub sub_anims: [SubAnim; 3],
        0x058 =>
            /// Alignment gap before the pose (`unk_058`).
            pub unk_058: [u32; 2],
        0x060 =>
            /// `OrientationOffset`.
            pub orientation_offset: Pose,
        0x080 =>
            /// Mirrored (`IsFlipped`, a word).
            pub is_flipped: i32,
        0x084 =>
            /// `Priority`.
            pub priority: i32,
        0x088 =>
            /// The bones it drives (`Mask`, 64 bits).
            pub mask: u64,
        0x090 =>
            /// `TimeScale`.
            pub time_scale: f32,
        0x094 =>
            /// `CurrentWeight`.
            pub current_weight: f32,
        0x098 =>
            /// `TargetWeight`.
            pub target_weight: f32,
        0x09c =>
            /// The fade's remaining seconds (`WeightTimer`).
            pub weight_timer: f32,
        0x0a0 =>
            /// Expire when the fade ends (`IsFadeOutExpire`, a word).
            pub is_fade_out_expire: i32,
        0x0a4 =>
            /// `EndFadeTime`.
            pub end_fade_time: f32,
        0x0a8 =>
            /// `StartFadeTime`.
            pub start_fade_time: f32,
        0x0ac =>
            /// The time and end triggers (`tTrigger*`, a guest list, tag "AnimTrigger").
            pub triggers: u32,
        0x0b0 =>
            /// The event bits raised (`Events.IsSet`).
            pub events_set: u64,
        0x0b8 =>
            /// The event bits changed this update (`Events.IsJustChanged`).
            pub events_changed: u64,
        0x0c0 =>
            /// The end was reached (`EndEvent`, a word).
            pub end_event: i32,
        0x0c4 =>
            /// Check the triggers at the current frame next update
            /// (`CheckTriggersAtCurrentFrame`, a word).
            pub check_triggers_at_current_frame: i32,
        0x0c8 =>
            /// The next sequence in the sequencer's list (`Next`).
            pub next: u32,
        0x0cc =>
            /// Tail padding.
            pub unk_0cc: u32,
    }
}

/// Read the sequence at `addr`.
pub fn read_sequence<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&AnimSequence) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the sequence at `addr`.
pub fn with_sequence<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut AnimSequence) -> R) -> R {
    c.with_view(addr, f)
}

ssx3_ee_rt::guest_struct! {
    /// `cAnimDataBase` (0x3fc bytes): the loaded banks by bank number (the low byte of an
    /// animation id). One instance, `cAnimDataBase::TheAnimDataBase`.
    pub struct AnimDataBase: 0x3fc {
        0x000 =>
            /// `DataSources[255]` (`cAdfDataSource*`; 0: none).
            pub data_sources: [u32; 255],
    }
}

/// Read the database at `addr`.
pub fn read_database<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&AnimDataBase) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the database at `addr`.
pub fn with_database<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut AnimDataBase) -> R) -> R {
    c.with_view(addr, f)
}

ssx3_ee_rt::guest_struct! {
    /// `cAdfDataSource` (0x18 bytes): a loaded animation bank, the sections of its archive.
    /// Names from the reference C++ (`include/animation/adfdatasource.h`).
    pub struct AdfDataSource: 0x18 {
        0x00 =>
            /// The loaded file it owns, or 0 (`Data`).
            pub data: u32,
        0x04 =>
            /// The archive header (`tAdfArchive*`).
            pub archive: u32,
        0x08 =>
            /// The clip headers (`tAdfAnimHeader*`, 0x14 bytes each).
            pub anims: u32,
        0x0c =>
            /// The chunk descriptors (`tAdfAnimChunk*`, 8 bytes each).
            pub chunks: u32,
        0x10 =>
            /// The tags (`tAdfTag*`, 4 bytes each).
            pub tags: u32,
        0x14 =>
            /// The packed channel data (`ChannelData`).
            pub channel_data: u32,
    }
}

/// Read the bank at `addr`.
pub fn read_source<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&AdfDataSource) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the bank at `addr`.
pub fn with_source<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut AdfDataSource) -> R) -> R {
    c.with_view(addr, f)
}

/// The game animations (`kGAD_Num`).
pub const NUM_GAME_ANIMS: usize = 518;

ssx3_ee_rt::guest_struct! {
    /// `cGameAnimMap` (0x1848 bytes): the game animations' name hashes, the order that sorts
    /// them, and each one's clip (`tAnimID`; -1: none). One instance,
    /// `cGameAnimMap::TheGameAnimMap`.
    pub struct GameAnimMap: 0x1848 {
        0x0000 =>
            /// `GameAnimHashes[518]`: the hash of each game animation's name.
            pub hashes: [u32; NUM_GAME_ANIMS],
        0x0818 =>
            /// `GameAnimSort[518]`: the game animations ordered by hash.
            pub sort: [u32; NUM_GAME_ANIMS],
        0x1030 =>
            /// `GameAnimMap[518]`: each game animation's clip.
            pub map: [u32; NUM_GAME_ANIMS],
    }
}

/// Read the map at `addr`.
pub fn read_game_anim_map<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&GameAnimMap) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the map at `addr`.
pub fn with_game_anim_map<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut GameAnimMap) -> R) -> R {
    c.with_view(addr, f)
}

ssx3_ee_rt::guest_struct! {
    /// One node of a part's channel cache (`tCmpChanCache`, 0x24 bytes): the chunk decoded into
    /// it and its ring links. A part's cache is a ring of 20 in one "AnimChanCache" block, each
    /// node its own object.
    pub struct ChanCacheNode: 0x24 {
        0x00 =>
            /// The chunk decoded here (`tAdfAnimChunk*`; 0: unused).
            pub anim_chunk: u32,
        0x1c =>
            /// The previous node of the ring (`prev`).
            pub prev: u32,
        0x20 =>
            /// The next node of the ring (`next`).
            pub next: u32,
    }
    skip [(0x4, 0x18)]
}

/// The decoder state in a node (`cmpAccess`, a `tCmpFrameAccessor` at `+4`): it stays guest,
/// because the decoder (`dcmpInitFrameAccessor`) fills it and the curve evaluation reads it
/// through the pointer `node + CHAN_CACHE_ACCESS`.
pub const CHAN_CACHE_ACCESS: u32 = 0x4;

/// The nodes of one channel cache ring, and the bytes of one node.
pub const CHAN_CACHE_NODES: u32 = 20;
pub const CHAN_CACHE_NODE_SIZE: u32 = 0x24;

/// Read the cache node at `addr`.
pub fn read_chan_node<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&ChanCacheNode) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the cache node at `addr`.
pub fn with_chan_node<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut ChanCacheNode) -> R) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        RiderAnim::check_layout();
        Sequencer::check_layout();
        AnimSequence::check_layout();
        AnimDataBase::check_layout();
        AdfDataSource::check_layout();
        GameAnimMap::check_layout();
        ChanCacheNode::check_layout();
        assert_eq!(AnimSequence::SIZE, 0xd0);
        assert_eq!(GameAnimMap::SIZE, 0x1848);
    }

    #[test]
    fn the_controller_keeps_its_vtable_word() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        c.bus.write32(base + 0x50, 0x1234_5670);
        c.bus.write32(base + 0x58, 0x0045_0000);
        c.object::<RiderAnim>(base);
        // Dispatch reads the vtable word raw; the object must not restore an old copy.
        c.bus.write32(base + 0x58, 0x0046_0000);
        with_anim(&mut c, base, |a| a.sequencer = 0x2222_0000);
        c.release_object(base);
        assert_eq!(c.bus.read32(base + 0x50), 0x2222_0000);
        assert_eq!(c.bus.read32(base + 0x58), 0x0046_0000);
    }

    #[test]
    fn a_sequence_reads_typed_or_raw() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        c.bus.write32(base + 0x04 + 0x1c + 0x10, 0x3f80_0000);
        c.bus.write32(base + 0xc8, 0x0011_0000);
        let (w, next) = read_sequence(&mut c, base, |s| (s.sub_anims[1].weight, s.next));
        assert_eq!((w.to_bits(), next), (0x3f80_0000, 0x0011_0000));
        c.object::<AnimSequence>(base);
        with_sequence(&mut c, base, |s| s.sub_anims[2].is_active = 1);
        assert_eq!(read_sequence(&mut c, base, |s| s.sub_anims[2].is_active), 1);
        c.release_object(base);
        assert_eq!(c.bus.read32(base + 0x04 + 2 * 0x1c + 0x14), 1);
    }
}
