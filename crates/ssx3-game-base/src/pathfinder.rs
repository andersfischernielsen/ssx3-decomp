//! The Pathfinder music library's track records (`docs/plans/typed-state.md`, allocation tags
//! "PathfinderOverlay" and "PathfinderStream").
//!
//! `cSongInstance` allocates two blocks and hands each to `PATH_AddTrack`: the stream
//! (`PATH_AddTrack(0x11000001, .., 500, opts, 2, 150, block, 0x37000)`, two requests and 150
//! stream chunks) and the overlay (`PATH_getPlayerMemSize(1, 0)` bytes, `PATH_AddTrack(0x11000002,
//! .., 10, opts, 1, 0, block, 0x6a400)`, a bank player of one request). Each block holds one
//! track: the 0x110-byte track record at the block's start ([`PathTrack`]), its request table of
//! `count` 16-byte entries (guest bytes), the platform player ([`PathPlayer`], 0x70 bytes), the
//! player's request table of `count` 12-byte entries ([`PathRequest`]) and, for the stream, the
//! sound library's stream memory behind them (a raw buffer `SNDSTRM_create` gets). Every track,
//! player and request is adopted where `PATH_AddTrack` and `PATH_PlatAddTrack` build it.
//!
//! All three structs are `partial`: they own the named fields only. What stays guest bytes: the
//! track's name text (`+0x5c`, `+0xdc`; `strcpy`, `sprintf` and the name sanitiser fill and read
//! it by pointer) and the player's name (`+0x1c`) and play options (`+0x30`, a `SNDPLAYOPTS`
//! the sound library reads through the pointer). Freeing a block through `MEM_FreeInternal`
//! drops its objects.
//!
//! [`read_track`] and [`with_track`] (likewise `_player`, `_request`) use the guest bytes when no
//! typed object lives at the address (a fixture's). None adopts.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// A PATH track record (`sPathVoice`, 0x110 bytes) as `PATH_AddTrack` builds it in the
    /// caller's memory: which slot and map it is in, its control bytes, the three ramps (volume,
    /// effect send, dry level: a start tick and the start, spare and target bytes, negative
    /// while no ramp runs), the node it plays, the queue length, and the platform player's slot.
    pub struct PathTrack: 0x110 {
        0x00 =>
            /// The track's slot in its map (the lowest free bit of the path id).
            pub slot: u8,
        0x01 =>
            /// `PATH_SetTrackControlValue`'s control byte (the map byte at creation): the
            /// velocity the branches are selected by.
            pub control: u8,
        0x02 =>
            /// The control byte before the last change.
            pub prev: u8,
        0x03 =>
            /// Nonzero while the track is paused (the service skips it).
            pub paused: u8,
        0x04 =>
            /// The volume byte (`PATH_TrackSetVolume`; the debug byte at creation).
            pub volume: u8,
        0x08 =>
            /// The tick the volume ramp started at.
            pub level_tick: u32,
        0x0c =>
            /// The volume ramp's start, spare and target bytes (the target negative while no
            /// fade runs).
            pub level: [u8; 3],
        0x10 =>
            /// The tick the effect-send ramp started at.
            pub dry_tick: u32,
        0x14 =>
            /// The effect-send ramp's current, spare and target bytes.
            pub dry: [u8; 3],
        0x18 =>
            /// The tick the dry-level ramp started at.
            pub send_tick: u32,
        0x1c =>
            /// The dry-level ramp's current, spare and target bytes.
            pub send: [u8; 3],
        0x20 =>
            /// The flag word: the repeat count in bits 0..3, the plays in bits 4..8, the queued
            /// entries in bits 14..19.
            pub flags: u32,
        0x24 =>
            /// The track's length (the lead-in, in the service's units).
            pub lead: u32,
        0x2c =>
            /// The node whose repeat count the flags hold (0xffff at creation).
            pub fixed: u16,
        0x2e =>
            /// Fixed to 0xff at creation.
            pub fx: u8,
        0x2f =>
            /// Nonzero for a streamed track (`PATH_TrackAdvance`'s chord flag).
            pub streamed: u8,
        0x30 =>
            /// The current node's record (the track is active while it is set).
            pub header: u32,
        0x34 =>
            /// The scale applied to the platform volume (the node volume; negative: none).
            pub scale: i8,
        0x35 =>
            /// Zero at creation.
            pub b35: u8,
        0x36 =>
            /// The node index (negative: none).
            pub node: i16,
        0x38 =>
            /// 0xffff00ff at creation.
            pub word38: u32,
        0x3c =>
            /// 0xffff00ff at creation.
            pub word3c: u32,
        0x40 =>
            /// The length of one play of the node in milliseconds: the pattern's length, for a
            /// track in step with the master divided by the beats of the node's grid
            /// (`PATH_TrackSubmitQueue`; `PATH_TrackGetBeatPos` counts it per play left).
            pub play_ms: u32,
        0x44 =>
            /// The pattern's length in milliseconds, for a track in step divided by the rows of
            /// the node's grid.
            pub row_ms: u32,
        0x48 =>
            /// The time the next block is due.
            pub deadline: u32,
        0x4c =>
            /// The time the voice is stopped at (0: no stop pending).
            pub stop_at: u32,
        0x54 =>
            /// The platform player's slot (or the negative creation error).
            pub handle: u32,
        0x58 =>
            /// -1 once the track is created.
            pub active: u32,
        0xfc =>
            /// The track's request table (16-byte entries behind the record).
            pub req_table: u32,
        0x100 =>
            /// The status `PATH_TrackGetStatus` keeps (2, idle, at creation).
            pub word100: u32,
        0x104 =>
            /// The two counters `PATH_TrackPrepare` adds to the chosen request's (`+4`, `+8` of
            /// its entry) and compares with the request table's before it unloads or unlocks.
            pub pending: [u32; 2],
        0x10c =>
            /// The tick before which `PATH_TrackSubmitQueue` does not queue the track in step
            /// again (0: none).
            pub retry_tick: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// A platform player (`tPathPlayer`, 0x70 bytes; `pathxSND_players[24]` point at them).
    /// Its stream or bank handle, the levels last set, the play position and status the refresh
    /// keeps, and its request table.
    pub struct PathPlayer: 0x70 {
        0x00 =>
            /// The stream handle (a bank's handle for a bank player); negative: none.
            pub handle: u32,
        0x04 =>
            /// The bank player's patch.
            pub patch: u32,
        0x08 =>
            /// -1 at init; the pending fade target.
            pub pending: u32,
        0x0c =>
            /// The volume the refresh last read.
            pub volume: u32,
        0x10 =>
            /// The fx level (aux send).
            pub fx_level: u32,
        0x14 =>
            /// The dry level.
            pub dry_level: u32,
        0x18 =>
            /// The pause state: the low half holds the pitch to restore.
            pub pause: u32,
        0x28 =>
            /// The in-memory copy of a stream's data.
            pub preload_data: u32,
        0x2c =>
            /// How far the in-memory copy reaches.
            pub preload_size: u32,
        0x48 =>
            /// Milliseconds played.
            pub elapsed: u32,
        0x4c =>
            /// Milliseconds left.
            pub remaining: u32,
        0x50 =>
            /// Milliseconds buffered.
            pub buffered: u32,
        0x54 =>
            /// The sum of the requests' positions.
            pub pos_total: u32,
        0x58 =>
            /// Nonzero while the player has no queue to wait for.
            pub busy: u32,
        0x5c =>
            /// The handle of the request last found playing.
            pub current: u32,
        0x60 =>
            /// The sound library's status of the bank or stream.
            pub status: u32,
        0x64 =>
            /// Nonzero for a bank player.
            pub is_bank: u8,
        0x65 =>
            /// Nonzero when the status needs a refresh.
            pub dirty: u8,
        0x66 =>
            /// The request count.
            pub request_count: i8,
        0x6c =>
            /// The request table (12-byte entries behind the player).
            pub requests: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// One request of a platform player (`tPathRequest`, 12 bytes; adopted one by one at
    /// `requests + i * 12`).
    pub struct PathRequest: 0xc {
        0x0 =>
            /// The length of the request.
            pub length: u32,
        0x4 =>
            /// The sound or stream request handle (-1: none).
            pub handle: u32,
        0x8 =>
            /// The milliseconds left.
            pub position: u32,
    }
    partial: true
}

/// Read the track record at `addr` (the typed track when one lives there, else the guest bytes).
pub fn read_track<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&PathTrack) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the track record at `addr` (the typed track when one lives there, else the guest
/// bytes).
pub fn with_track<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut PathTrack) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the platform player at `addr`.
pub fn read_player<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&PathPlayer) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the platform player at `addr`.
pub fn with_player<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut PathPlayer) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the request at `addr`.
pub fn read_request<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&PathRequest) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the request at `addr`.
pub fn with_request<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut PathRequest) -> R) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        PathTrack::check_layout();
        assert_eq!(PathTrack::SIZE, 0x110);
        PathPlayer::check_layout();
        assert_eq!(PathPlayer::SIZE, 0x70);
        PathRequest::check_layout();
        assert_eq!(PathRequest::SIZE, 0xc);
    }

    #[test]
    fn a_view_reads_and_writes_the_bytes_but_does_not_adopt() {
        const AT: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        c.bus.write32(AT + 0x24, 77);
        c.bus.write8(AT + 0x3, 1);
        assert_eq!(read_track(&mut c, AT, |t| (t.lead, t.paused)), (77, 1));
        with_track(&mut c, AT, |t| t.node = -1);
        assert_eq!(c.bus.read16(AT + 0x36), 0xffff);
        assert!(c.live_object::<PathTrack>(AT).is_none());
    }

    #[test]
    fn a_partial_object_leaves_the_name_bytes_to_raw_code() {
        const AT: u32 = 0x0010_0200;
        let mut c = Cpu::detached();
        c.object::<PathTrack>(AT).slot = 3;
        c.bus.write8(AT + 0x5c, b'x');
        c.flush_objects();
        assert_eq!((c.bus.read8(AT), c.bus.read8(AT + 0x5c)), (3, b'x'));
    }
}
