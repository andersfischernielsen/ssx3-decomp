//! The SND streams' channel table, request lists and packet player as owned Rust state.
//!
//! The EA SND stream library (`sst.c`, `spktplay.c`) keeps one record per open stream
//! (`SNDSTREAMCHANNEL`, 0x138 bytes) and its request nodes (`SNDSTREAMREQUEST`, 0x28 bytes) at
//! the start of the caller's memory block, the packet player channel of the stream
//! (`SNDPACKETCHAN`, 0x7c bytes and `maxpackets` entries of 0x20) right after them, the table of
//! open streams `sndss[32]` (0x50a0a0) and the packet player state `sndpps` (0x5157b8: the
//! queued callbacks and `ppc[32]`) in guest RAM. This module is their one typed definition:
//! [`StreamChannel`] (with [`StreamRequest`]), [`PacketChan`] (with [`PacketEntry`]) and the
//! queued [`PacketEvent`]s, owned together by [`SndStreams`] in `c.state::<SndStreams>()`.
//!
//! Field names follow the C++ (`../devvydont-ssx3/include/ealib/sst.h`, `snd.h` ~930-1040,
//! `sfilter.h` `SNDFILTERDEF`) where the ports agree with it, else what the ports do with the
//! field. Every field's doc starts with its offset in the old layout. Widths and signedness are
//! the ones the old ports' loads use (`rb`/`rh`/`rw` of `sndstrm.rs` are `lbu`/`lhu`/`lw`, then
//! cast as the code compares); where that differs from the C++ the doc says so.
//!
//! What stays a guest address stays `u32`: the STREAM tap handle (`streamhandle`, the guest
//! address of the tap entry in the EA stream file header, typed in a later step), the caller's
//! block, the sample pointers into the stream file ring (`psamples`), the SND heap blocks
//! behind `ptsdata` / `puserdata`, and the filter functions of a [`FilterDef`].
//!
//! The four records that are still handed to or received from SND functions by guest pointer
//! during the transition (`SND_ParseStreamHeader` fills a [`SampleFormat`] and a
//! [`SampleAttr`], `SND_ChannelStartStreamVoices` reads them, `SND_ApplyChannelParams` reads a
//! [`FilterDef`], `SNDSTRMI_create` copies the caller's [`PlayOpts`]) have `read` / `write`
//! codecs at their old guest layout, byte for byte (a read and a write round-trip every byte;
//! `==` on two of them is the old `memcmp`, padding included). The linked records (channel,
//! request, packet channel) have no codec: nothing outside the stream library reads them
//! (survey §5), and their list links and pointers become indices.
//!
//! A table at the end of the file maps every offset constant of `sndstrm.rs` to its field.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::guest_struct::GuestField;
use std::collections::VecDeque;

/// The guest addresses and sizes of the old layouts.
pub mod addr {
    /// `sndss[32]` (`SNDSTREAMCHANNEL*`, `D_0050A0A0`): the open streams' records, by stream
    /// id. Also read by `snd_lookup::get_stream` (`SNDSTRMI_getstreamptr`).
    pub const STREAMS: u32 = 0x0050_a0a0;
    /// The size of `sndss[]` (32 pointers).
    pub const STREAMS_SIZE: u32 = 0x80;
    /// `sndpps` (`SNDPACKETSTATE`, `D_005157B8`): `callbackindex` (+0), `spcb[96]` (+4, 8 bytes
    /// each), `ppc[32]` (+0x304, `SNDPACKETCHAN*` by packet slot).
    pub const PACKETS: u32 = 0x0051_57b8;
    /// The size of `sndpps`.
    pub const PACKETS_SIZE: u32 = 0x384;
    /// `sndpps.spcb` (`PPS_EVENTS`).
    pub const PACKET_EVENTS: u32 = PACKETS + 4;
    /// `sndpps.ppc` (`PPS_INSTANCES`).
    pub const PACKET_CHANS: u32 = PACKETS + 0x304;

    /// A stream record (`SNDSTREAMCHANNEL`, `STREAM_SIZE`).
    pub const CHANNEL_SIZE: u32 = 0x138;
    /// A request node (`SNDSTREAMREQUEST`, `RQ_SIZE`).
    pub const REQUEST_SIZE: u32 = 0x28;
    /// A packet player channel without its entries (`SNDPACKETCHAN` up to `pe`, `PQ_ENTRIES`).
    pub const PACKET_CHAN_SIZE: u32 = 0x7c;
    /// A packet entry (`SNDPACKETENTRY`, `1 << PQ_ENTRY_SIZE_SHIFT`).
    pub const PACKET_ENTRY_SIZE: u32 = 0x20;
    /// A queued packet callback (`SNDIPACKETCALLBACK`, `PPS_EVENT_SIZE`).
    pub const PACKET_EVENT_SIZE: u32 = 8;
    /// The fixed part of a packet slot (`SNDSTRM_CalcRingSize`: `frames * 32 + 0x9c`): the
    /// channel and one spare entry (the C++ `pe[1]`).
    pub const SLOT_OVERHEAD: u32 = 0x9c;

    /// `SNDSTRMI_releasecallback` (`SNDSTRM_ReleaseChunkCallback`): the packet channels'
    /// `preleasefunc`.
    pub const RELEASE_CALLBACK: u32 = 0x003b_6ad8;
    /// `SNDSTRMI_framescallback` (`SNDSTRM_ConsumeCallback`): the packet channels'
    /// `pframesfunc`.
    pub const FRAMES_CALLBACK: u32 = 0x003b_6b10;
}

/// The slots of `sndss[]` and `sndpps.ppc[]` in the old layout.
pub const MAX_SLOTS: usize = 32;
/// The queued callbacks `sndpps.spcb[]` holds.
pub const MAX_EVENTS: usize = 96;

// --- Guest access for the serializers. -------------------------------------------------------

/// `len` bytes at `at` (both multiples of 4), loaded a word at a time.
fn load(c: &mut Cpu, at: u32, len: u32) -> Vec<u8> {
    debug_assert!(
        at & 3 == 0 && len & 3 == 0,
        "SND streams: unaligned load at {at:#x}"
    );
    let mut out = Vec::with_capacity(len as usize);
    for i in (0..len).step_by(4) {
        out.extend_from_slice(&(c.lw(at.wrapping_add(i)) as u32).to_le_bytes());
    }
    out
}

/// Store `bytes` (a multiple of 4) at `at` a word at a time.
fn store(c: &mut Cpu, at: u32, bytes: &[u8]) {
    debug_assert!(
        at & 3 == 0 && bytes.len() & 3 == 0,
        "SND streams: unaligned store at {at:#x}"
    );
    for (i, w) in bytes.chunks(4).enumerate() {
        let word = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
        c.sw(at.wrapping_add((i * 4) as u32), word as u64);
    }
}

/// A record with a fixed guest layout: the struct, its field table and its codec.
macro_rules! record {
    (
        $(#[$meta:meta])*
        pub struct $name:ident : $size:literal {
            $( $off:literal => $(#[$fmeta:meta])* pub $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct $name {
            $( $(#[$fmeta])* pub $field: $ty, )*
        }

        impl $name {
            /// The record's size in the old layout.
            pub const SIZE: u32 = $size;
            /// Offset and size of every field in the old layout, in order.
            pub const LAYOUT: &'static [(u32, u32)] =
                &[ $( ($off, <$ty as GuestField>::SIZE as u32) ),* ];

            /// Decode the old layout (little-endian; `b` holds at least `SIZE` bytes).
            pub fn from_bytes(b: &[u8]) -> Self {
                Self { $( $field: <$ty as GuestField>::from_le(&b[$off..]), )* }
            }

            /// Encode the old layout.
            pub fn to_bytes(&self) -> [u8; $size] {
                let mut out = [0u8; $size];
                $( GuestField::to_le(&self.$field, &mut out[$off..]); )*
                out
            }

            /// The record at guest address `at` (4-aligned), in the old layout. For tests and
            /// the transition.
            pub fn read(c: &mut Cpu, at: u32) -> Self {
                Self::from_bytes(&load(c, at, $size))
            }

            /// Store the record at guest address `at` (4-aligned), in the old layout, every
            /// byte. For tests and the transition.
            pub fn write(&self, c: &mut Cpu, at: u32) {
                store(c, at, &self.to_bytes());
            }

            /// `n` records from the guest table at `at` (transitional).
            pub fn read_table(c: &mut Cpu, at: u32, n: usize) -> Vec<Self> {
                (0..n)
                    .map(|i| Self::read(c, at.wrapping_add((i as u32).wrapping_mul($size))))
                    .collect()
            }

            /// Store `records` as the guest table at `at` (transitional).
            pub fn write_table(c: &mut Cpu, at: u32, records: &[Self]) {
                for (i, r) in records.iter().enumerate() {
                    r.write(c, at.wrapping_add((i as u32).wrapping_mul($size)));
                }
            }
        }

        impl GuestField for $name {
            const SIZE: usize = $size;
            fn from_le(b: &[u8]) -> Self {
                Self::from_bytes(b)
            }
            fn to_le(&self, out: &mut [u8]) {
                out[..$size].copy_from_slice(&self.to_bytes());
            }
        }
    };
}

// --- The records handed to SND functions by pointer. -----------------------------------------

record! {
    /// A sample format (`SNDSAMPLEFORMAT`, 4 bytes, `snd.h:106`): a stream's current and next
    /// format (`cursf` +0x14, `newsf` +0x18 of the stream record), the packet channel's copy
    /// (+0x60). `SND_ParseStreamHeader` fills it; a zero `sample_rate` means "no format yet"
    /// (`SNDSTRM_status`, `SNDSTRMI_parseheader`).
    pub struct SampleFormat: 0x4 {
        0x0 =>
            /// +0: `samplerate` (`lhu`): the frames per second (`ST_CURSF`, `ST_NEWSF`).
            pub sample_rate: u16,
        0x2 =>
            /// +2: `channels` (`lbu`): bounds every per-channel loop (`ST_CHANNELS`,
            /// `ST_NEWSF_CHANNELS`, `PQ_CHANNELS`). At most 6 in the data; a larger count would
            /// have made the old loops run past the six-element arrays.
            pub channels: u8,
        0x3 =>
            /// +3: `samplerep` (`lbu`): the codec (5 EA-XA, 10, 4, 0x16, 8, 0x10, 0x17: see
            /// `SNDSTRMI_calcdatarate`); `SND_ChannelStartStreamVoices`' `params + 3`.
            pub sample_rep: u8,
    }
}

record! {
    /// A sample's attributes (`SNDSAMPLEATTR`, 0x68 bytes, `snd.h:132`): a stream's current and
    /// next attributes (`cursa` +0x1c, `newsa` +0x84 of the stream record). `SND_ParseStreamHeader`
    /// fills them (`SND_InitPatchParams` first: vol 0x7f, pan 0x40, rendermode 8, the rest 0);
    /// `SNDPKTPLAY_start` reads them into the voice record (`setup_voice`) and hands them to
    /// `SND_ChannelStartStreamVoices` as its `desc`.
    pub struct SampleAttr: 0x68 {
        0x00 =>
            /// +0x00: `detune` (`lhu` then `as i16`): the voice's `initialdetune`.
            pub detune: i16,
        0x02 =>
            /// +0x02: `priority` (no access in the stream ports).
            pub priority: i8,
        0x03 =>
            /// +0x03: `vol` (`lbu` then `as i8`): the voice's `builtinvol`.
            pub volume: i8,
        0x04 =>
            /// +0x04: `pan` (no access in the stream ports).
            pub pan: i8,
        0x05 =>
            /// +0x05: `fxlevel0` (`lbu` then `as i8`): the voice's `progfxlevel[0]`.
            pub fx_level: i8,
        0x06 =>
            /// +0x06: `bendrange` (`lbu` then `as i8 as i32`): the voice's `bendrange`, times 100.
            pub bend_range: i8,
        0x07 =>
            /// +0x07: `platformver` (`lbu`): the priority byte `SND_ChannelStartStreamVoices` hands
            /// each `SND_EeVoiceStart` (`desc + 7`).
            pub platform_ver: u8,
        0x08 =>
            /// +0x08: `rendermode` (`lhu`): the render mode `SNDPKTPLAY_start` asks voices for.
            pub render_mode: u16,
        0x0a =>
            /// +0x0a: padding (no access in the ports; compared by `memcmp`).
            pub pad_0a: [u8; 2],
        0x0c =>
            /// +0x0c: `azimuth[6]` (`lhu`): the voice's `azimuthOffsets[]`, one per channel.
            pub azimuth: [u16; 6],
        0x18 =>
            /// +0x18: `ptsdata[6]`: guest addresses of the per-channel time-stretch blocks (SND
            /// heap, `SND_MemAlloc`; freed by `SNDSTRM_purge` / `SNDPKTPLAY_stop`), or 0
            /// (`ST_NEWSA_PTS` is `newsa.ptsdata[0]`; `desc + 0x18 + 4 * i`; `attr + 0x18 + 4 * i`
            /// in `SNDPKTPLAY_start`). A nonzero `newsa.ptsdata[0]` also counts as a change in
            /// `SNDSTRMI_parseheader`.
            pub ts_data: [u32; 6],
        0x30 =>
            /// +0x30: `tsdatasize[6]` (no access in the stream ports).
            pub ts_data_size: [i32; 6],
        0x48 =>
            /// +0x48: `puserdata[4]`: guest addresses of the pending user data entries (SND heap),
            /// 0 ends the list (`ST_MARKERS`); `SNDSTRMI_parseheader` reports and clears them.
            pub user_data: [u32; 4],
        0x58 =>
            /// +0x58: `userdatasize[4]` (`lw`, passed through to the message; `ST_MARKER_SIZES`).
            pub user_data_size: [u32; 4],
    }
}

record! {
    /// Play options (`SNDPLAYOPTS`, 0x18 bytes, `snd.h` ~65): a stream's `po` (+0xec of the
    /// stream record), copied from the caller's options by `SNDSTRMI_create` and changed by the
    /// `SNDSTRM_set*` setters; `SNDPKTPLAY_start` reads it into the voice record.
    pub struct PlayOpts: 0x18 {
        0x00 =>
            /// +0x00: `vol` (`lbu` then `as i8`; `ST_VOLUME`, `ST_PO`): `SNDSTRM_setVolume`,
            /// `SNDSTRM_fadeVolume`; `SNDSTRM_getVolume`'s answer once the voice is gone.
            pub volume: i8,
        0x01 =>
            /// +0x01: `bend` (`lbu` then `as i8`): the voice's `pitchbend`.
            pub bend: i8,
        0x02 =>
            /// +0x02: `keynum` (no access in the stream ports).
            pub key: i8,
        0x03 =>
            /// +0x03: `velocity` (no access in the stream ports).
            pub velocity: i8,
        0x04 =>
            /// +0x04: `drylevel` (`lbu` then `as i8`; `ST_FX`): `SNDSTRM_setDryLevel`
            /// (`SetFxEnable`); the voice's `drylevel`.
            pub dry_level: i8,
        0x05 =>
            /// +0x05: `fxlevel0` (`lbu` then `as i8`; `ST_AUX_SEND`): `SNDSTRM_setFxLevel`
            /// (`SetAuxSend`); the voice's `fxsendlevel[0]`.
            pub fx_level: i8,
        0x06 =>
            /// +0x06: padding (no access in the ports).
            pub pad_06: [u8; 2],
        0x08 =>
            /// +0x08: `azimuth` (`lhu`; `ST_PAN_LEFT`, misnamed): `SNDSTRM_set3dPos`' first value;
            /// the voice's `azimuth`.
            pub azimuth: u16,
        0x0a =>
            /// +0x0a: `elevation` (`sh` only; `ST_PAN_RIGHT`, misnamed): `SNDSTRM_set3dPos`'
            /// second value.
            pub elevation: i16,
        0x0c =>
            /// +0x0c: `pitchmult` (`lhu`; `ST_PITCH`): `SNDSTRM_pitchmult` (at most 0x4000); the
            /// voice's `progpitch`.
            pub pitch_mult: u16,
        0x0e =>
            /// +0x0e: `timemult` (`lhu`; `ST_PARAM6A`): `SNDSTRM_timemult`
            /// (`SetChannelParam6a`); `SND_ChannelStartStreamVoices`' stretch argument.
            pub time_mult: u16,
        0x10 =>
            /// +0x10: `tempomult` (no access in the stream ports).
            pub tempo_mult: u16,
        0x12 =>
            /// +0x12: `filteramount` (`lhu`): `SND_ChannelStartStreamVoices`' distortion
            /// argument.
            pub filter_amount: u16,
        0x14 =>
            /// +0x14: `lowpasscutoff` (`lhu`; `ST_LOWPASS`): `SNDSTRM_setLowPass`;
            /// `SND_ChannelStartStreamVoices`' low pass.
            pub lowpass: u16,
        0x16 =>
            /// +0x16: `highpasscutoff` (`lhu`): `SND_ChannelStartStreamVoices`' high pass.
            pub highpass: u16,
    }
}

record! {
    /// A filter definition (`SNDFILTERDEF`, 0x18 bytes, `sfilter.h:601`): a stream's `filter[0]`
    /// (+0x104 of the stream record). `SNDSTRMI_create` clears it and nothing in the game sets
    /// it, so `filter` is 0 in practice; `SNDSTRMI_startstream` hands it to
    /// `SND_ApplyChannelParams` (`SNDCTRL_filteradd`) when `filter` is set.
    pub struct FilterDef: 0x18 {
        0x00 =>
            /// +0x00: `id`: passed to `filterinit`.
            pub id: i32,
        0x04 =>
            /// +0x04: `statesize`: the filter state's allocation size.
            pub state_size: i32,
        0x08 =>
            /// +0x08: `priority`: the filter node's priority.
            pub priority: i32,
        0x0c =>
            /// +0x0c: `filterinit`: guest function called on the new state.
            pub init: u32,
        0x10 =>
            /// +0x10: `filter`: guest function, the node's filter (`ST_FILTER_FN`, `lw`, tested
            /// `!= 0`).
            pub filter: u32,
        0x14 =>
            /// +0x14: `filterrestore`: guest function, the node's restore function.
            pub restore: u32,
    }
}

// --- Stream channels. ------------------------------------------------------------------------

/// A stream's play state (`SNDSTREAMCHANNEL::state`, a signed byte, `ST_STATE`; the old code
/// loads it `lbu` then `as i8`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i8)]
pub enum PlayState {
    /// 0: not started (no header parsed since the last purge).
    #[default]
    Idle = 0,
    /// 1: the voice is playing (`SNDSTRMI_startstream`).
    Playing = 1,
    /// 2: a header with a new format arrived while playing; `SNDSTRMI_service` waits for the
    /// packet player to run dry, then switches (`SNDSTRMI_parseheader`).
    SwitchPending = 2,
}

impl PlayState {
    /// The state of the old byte, `None` for a value the old code never stored.
    pub fn from_i8(v: i8) -> Option<Self> {
        match v {
            0 => Some(Self::Idle),
            1 => Some(Self::Playing),
            2 => Some(Self::SwitchPending),
            _ => None,
        }
    }

    /// The old byte.
    pub fn as_i8(self) -> i8 {
        self as i8
    }
}

/// One request of a stream (`SNDSTREAMREQUEST`, 0x28 bytes, `sst.h:51`): one queued file range
/// or memory block. `Default` is the node `SNDSTRMI_queue` clears (`memset`) before filling it.
///
/// The old node's links (`node` +0 `next`, +4 `prev`) are the order of
/// [`StreamChannel::allocated`] / [`StreamChannel::free`]; the request is the index into
/// [`StreamChannel::requests`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamRequest {
    /// +0x08: `streamrequestid` (`RQ_FILE_REQUEST`): the EA stream file's request id
    /// (`STREAM_queuefile` / `STREAM_queuemem`, or the caller's for `SNDSTRM_queueFileRequest`).
    pub file_request: u32,
    /// +0x0c: `sndrequesthandle` (`RQ_HANDLE`): `lastsndrequesthandle | stream id`, what the
    /// caller holds; its low byte is the stream id. Compared with the caller's handle as a word.
    pub handle: u32,
    /// +0x10: `avgdatarate` (`RQ_RATE`): bytes per second, from `SNDSTRMI_calcdatarate`; 0
    /// until the header is parsed.
    pub rate: u32,
    /// +0x14: `currentframe` (`RQ_CURRENT`): frames played.
    pub current: u32,
    /// +0x18: `totalframes` (`RQ_TOTAL`): the header's frame count. The C++ says `int`; every
    /// old use is unsigned (`current >= total` in the frames callback, `total - current` for the
    /// status), so it is a `u32` here.
    pub total: u32,
    /// +0x1c: `outstandingframes` (`RQ_OUTSTANDING`): frames submitted and not yet played.
    pub outstanding: u32,
    /// +0x20: `holdtime` (`RQ_HOLD`): ms to prebuffer before feeding; negative holds forever,
    /// 0 none (`SNDSTRM_modifyhold` stores its argument's low halfword sign-extended). The one
    /// unsigned compare (`ms >= hold` in `SNDSTRMI_isheld`) only runs for a positive hold.
    pub hold: i32,
    /// +0x24: `continuation` (`RQ_CONTINUATION`, a byte the old code only sets to 0 or 1): set
    /// once a data block of the request was submitted (the next block's continuation bit);
    /// cleared by the header. `SNDSTRM_requeststatus` reads 0 as "not active".
    pub continuation: bool,
    /// +0x25: `isgeneric` (`RQ_SWAP`, read `!= 0`): the chunk fields are big-endian.
    /// `SND_ParseStreamHeader` sets it.
    pub big_endian: bool,
}

/// One open stream (`SNDSTREAMCHANNEL`, 0x138 bytes, `sst.h:84`), at the start of the caller's
/// memory block.
///
/// `Default` is the record `SNDSTRMI_create` clears (`memset` 0x138) with no requests; build an
/// open one with [`StreamChannel::new`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamChannel {
    /// The caller's memory block (`buf` of `SNDSTRMI_create`): the old record's guest address,
    /// what `sndss[id]` held. The block stays the caller's (allocated and freed by the game);
    /// its first bytes (record, requests, packet slot) are owned by this state in guard builds
    /// ([`guard_block`]), the rest is the EA stream file (or unused for a borrowed tap).
    pub block: u32,
    /// The block's size (`size` of `SNDSTRMI_create`).
    pub block_size: u32,
    /// +0x00: `streamhandle` (`ST_FILE`): the EA stream file's tap handle, a guest address
    /// (what `STREAM_get` / `STREAM_release` / `STREAM_gettable` take); the stream's own file
    /// (`STREAM_create` in the rest of the block) or the caller's (`from_tap`).
    pub tap: u32,
    /// +0x04: `shandle` (`ST_VOICE`): the SND voice handle, -1 for none (tested `>= 0` as a
    /// word by `SNDSTRM_purge`; handed to the SND voice functions as the whole word).
    pub voice: i32,
    /// +0x08: `packetinstancehandle` (`ST_PACKET`): the packet slot (index into
    /// [`SndStreams::packets`]); `SNDSTRMI_create` stores `SNDPKTPLAY_create`'s result, which
    /// may be negative (the stream is then not opened). See [`StreamChannel::packet_slot`].
    pub packet: i32,
    /// +0x0c: `lastsndrequesthandle` (`ST_LAST_HANDLE`): the request serial, in steps of
    /// 0x100, back to 0 when it turns negative (tested `as i32 < 0`).
    pub last_request: u32,
    /// +0x10: `state` (`ST_STATE`).
    pub state: PlayState,
    /// +0x11: `fromtap` (`ST_BORROWED`, a byte only set to 0 or 1, tested `== 0`): the tap is the
    /// caller's (`SNDSTRM_createFromFileStream`): never cancelled or destroyed here.
    pub from_tap: bool,
    /// +0x14: `cursf` (`ST_CURSF`): the playing format.
    pub cur_format: SampleFormat,
    /// +0x18: `newsf` (`ST_NEWSF`): the format of the last parsed header.
    pub new_format: SampleFormat,
    /// +0x1c: `cursa` (`ST_CURSA`): the playing attributes.
    pub cur_attr: SampleAttr,
    /// +0x84: `newsa` (`ST_NEWSA`): the attributes of the last parsed header.
    pub new_attr: SampleAttr,
    /// +0xec: `po` (`ST_PO`): the play options.
    pub opts: PlayOpts,
    /// +0x104: `filter[1]` (`ST_FILTER`).
    pub filter: FilterDef,
    /// The request nodes (the `n` records of 0x28 bytes after the stream record, `+0x138 + 0x28
    /// * i`). Indices into this are what the lists and [`parsing`](Self::parsing) hold.
    pub requests: Vec<StreamRequest>,
    /// +0x11c: `allocatedrequests` (`ST_ALLOCATED`; `items` +0x124 is `len()`): the queued
    /// requests in order, FIFO (`SND_ListPushBack` / `SND_ListPopFront` / `SND_ListRemove`).
    /// The front is the playing request (the old head); a node's `next` is the index after it.
    pub allocated: VecDeque<usize>,
    /// +0x128: `freerequests` (`ST_FREE`; `items` +0x130 is `len()`, read `as i32 > 0`): the free
    /// requests, LIFO: the old list's head is the **last** element; `SND_ListPushFront` is
    /// `push`, `SND_ListPopFront` is `pop`. `SNDSTRMI_create` pushes nodes `0..n` in order (the
    /// first request taken is `n - 1`).
    pub free: Vec<usize>,
    /// +0x134: `parsingrequest` (`ST_PARSING`): the request whose data the stream is parsing,
    /// `None` for the old 0.
    pub parsing: Option<usize>,
}

impl StreamChannel {
    /// The cleared record of `SNDSTRMI_create` in `block` (`size` bytes) with `requests`
    /// request nodes, all on the free list (pushed in order: [`free`](Self::free) is
    /// `0..requests`). Every other field is the cleared value; the caller sets the packet, the
    /// tap, `from_tap`, the voice (-1) and the options as `SNDSTRMI_create` does.
    pub fn new(block: u32, block_size: u32, requests: usize) -> Self {
        Self {
            block,
            block_size,
            requests: vec![StreamRequest::default(); requests],
            free: (0..requests).collect(),
            ..Self::default()
        }
    }

    /// [`packet`](Self::packet) as an index into [`SndStreams::packets`], `None` when negative.
    pub fn packet_slot(&self) -> Option<usize> {
        usize::try_from(self.packet).ok()
    }

    /// The old record's guest address (`sndss[id]`, the old `pclientdata` and the old
    /// `this` of every `SNDSTRMI_*`): [`block`](Self::block).
    pub fn record_addr(&self) -> u32 {
        self.block
    }
}

// --- The packet player. ----------------------------------------------------------------------

/// A packet channel's stored callback (`SNDPACKETCHAN::preleasefunc` +0x54,
/// `pframesfunc` +0x58). `SNDSTRMI_create` is the only caller of `SNDPKTPLAY_create`, so the
/// two are always these: anything else halts where the old code would `gcall` it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketCallback {
    /// `SNDSTRMI_releasecallback` (0x3b6ad8, `SNDSTRM_ReleaseChunkCallback`): kind 1 events
    /// (`fn(value, client)`).
    StreamRelease,
    /// `SNDSTRMI_framescallback` (0x3b6b10, `SNDSTRM_ConsumeCallback`): kind 0 events
    /// (`fn(chan, value, client)`).
    StreamFrames,
}

impl PacketCallback {
    /// The callback a guest function address names, `None` for any other address (0 included).
    pub fn from_addr(at: u32) -> Option<Self> {
        match at {
            addr::RELEASE_CALLBACK => Some(Self::StreamRelease),
            addr::FRAMES_CALLBACK => Some(Self::StreamFrames),
            _ => None,
        }
    }

    /// The guest function address the old word held.
    pub fn addr(self) -> u32 {
        match self {
            Self::StreamRelease => addr::RELEASE_CALLBACK,
            Self::StreamFrames => addr::FRAMES_CALLBACK,
        }
    }
}

/// One queued packet (`SNDPACKETENTRY`, 0x20 bytes, `snd.h:933`): a stream file chunk's
/// samples, one pointer per channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PacketEntry {
    /// +0x00: `handle`: the packet's sequence number (`lastpackethandle` when it was submitted).
    pub handle: u32,
    /// +0x04 bits 0..31: `numframes` (`int : 31`): the low 31 bits of the word, as submitted
    /// (`SNDPKTPLAY_submit` copies the packet's word whole). `SNDPKTPLAYI_get` reads it
    /// sign-extended from bit 30 (`<< 1 >> 1`): [`PacketEntry::frames_signed`].
    pub frames: u32,
    /// +0x04 bit 31: `continuation`.
    pub continuation: bool,
    /// +0x08: `psamples[6]`: guest addresses of the channels' samples in the stream file ring
    /// (`SNDSTRMI_parsedata`: `chunk + 0xc + 4 * channels + offset[i]`). `samples[0]` is the
    /// release event's value; the word before it in the ring holds the chunk address
    /// (`SNDSTRMI_releasecallback` reads `data - 4`).
    pub samples: [u32; 6],
}

impl PacketEntry {
    /// The old `+4` word: `frames | continuation << 31`.
    pub fn word(&self) -> u32 {
        (self.frames & 0x7fff_ffff) | (u32::from(self.continuation) << 31)
    }

    /// Split an old `+4` word.
    pub fn set_word(&mut self, word: u32) {
        self.frames = word & 0x7fff_ffff;
        self.continuation = word >> 31 != 0;
    }

    /// `numframes` as `SNDPKTPLAYI_get` reads it: the 31 bits sign-extended (`(w << 1) >> 1`,
    /// arithmetic), what its `len` out-word and the frame counters get.
    pub fn frames_signed(&self) -> i32 {
        ((self.frames << 1) as i32) >> 1
    }
}

/// A packet player channel (`SNDPACKETCHAN`, 0x7c bytes and the entries, `snd.h:967`): one per
/// open stream, in the stream's block after its requests, indexed by packet slot
/// (`sndpps.ppc[slot]`).
///
/// The old record was not cleared by `SNDPKTPLAY_create` (only the fields it stores, and
/// `SNDPKTPLAY_start` resets the counters); [`PacketChan::new`] starts every other field at 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PacketChan {
    /// +0x00: `shandle` (`PQ_SHANDLE`): the voice handle `SNDPKTPLAY_start` got, -1 none
    /// (`SNDPKTPLAY_create`, `SNDPKTPLAY_stop`), -9 no voices, or the platform start's error.
    pub voice: i32,
    /// +0x04: `lastpackethandle` (`PQ_SEQUENCE`): the next packet's sequence number.
    pub last_packet: u32,
    /// +0x08: `masterReleasePacket` (`PQ_WR`): packets released (compared unsigned with
    /// [`processed`](Self::processed)).
    pub master_release: u32,
    /// +0x0c: `masterCurrentPacket` (`PQ_RD`): packets every channel has taken (compared
    /// unsigned).
    pub master_current: u32,
    /// +0x10: `numPacketsProcessed[6]` (`PQ_POS`): packets each channel has taken.
    pub processed: [u32; 6],
    /// +0x28: `playpacket[6]` (`PQ_RIDX`): each channel's next entry index (`lhu`, incremented
    /// as a halfword, compared and indexed as a signed halfword).
    pub play: [i16; 6],
    /// +0x34: `outstandingpackets[6]` (`PQ_CNT`): each channel's entries not yet taken (`lhu`
    /// then `as i16`; tested `== 0` by `SNDPKTPLAYI_get`).
    pub outstanding: [i16; 6],
    /// +0x40: `maxpackets` (`PQ_SIZE`, `SLOT_RING`): the entries
    /// (`(size - 0x9c) >> 5` stored as a halfword, read `as i16`). Equals `entries.len()` when
    /// not negative.
    pub max_packets: i16,
    /// +0x42: `masterpacketchan` (`PQ_MASTER`, `lbu` then `as i8`, compared with the reader as
    /// an `int`): the channel whose frames count (`SND_ChannelFindMaxVoice`).
    pub master_chan: i8,
    /// +0x44: `releasepacket` (`PQ_WIDX`): the next entry to release.
    pub release: i16,
    /// +0x46: `submitpacket` (`PQ_SUBMIT`): the next entry to fill.
    pub submit: i16,
    /// +0x48: `totalframes` (`PQ_BYTES_A`): frames submitted, not yet taken by every channel.
    pub total_frames: u32,
    /// +0x4c: `outstandingframes` (`PQ_BYTES_B`): frames taken, not yet played (`SNDSTRMI_service`
    /// tests the sum with [`total_frames`](Self::total_frames) `as i32 > 0`).
    pub outstanding_frames: u32,
    /// +0x50: `pplatformmem` (`SLOT_START`): the slot's guest address (the platform's memory
    /// starts there: its overhead is 0 on this platform).
    pub platform_mem: u32,
    /// +0x54: `preleasefunc` (`PQ_RELEASE_FN`, `SLOT_RELEASE_FN`).
    pub on_release: PacketCallback,
    /// +0x58: `pframesfunc` (`PQ_FRAMES_FN`, `SLOT_FRAMES_FN`).
    pub on_frames: PacketCallback,
    /// +0x5c: `pclientdata` (`PQ_USER`, `SLOT_USER`): the stream id the callbacks get. The old
    /// word was the stream record's address ([`StreamChannel::record_addr`]).
    pub client: usize,
    /// +0x60: `sampleformat` (`PQ_FORMAT`; `channels` +0x62 is `PQ_CHANNELS`): the playing
    /// format, copied by `SNDPKTPLAY_start`.
    pub format: SampleFormat,
    /// +0x64: `ptsdata[6]` (`PQ_PTS`): the attributes' time-stretch blocks (guest SND heap
    /// addresses), freed by `SNDPKTPLAY_stop`.
    pub ts_data: [u32; 6],
    /// +0x7c: `pe[maxpackets]` (`PQ_ENTRIES`): the entry ring. The old `entry_at(q, idx)` is
    /// `entries[idx as i16 as usize]` (the indices stay in `0..max_packets`).
    pub entries: Vec<PacketEntry>,
}

impl PacketChan {
    /// The channel `SNDPKTPLAY_create` sets up: `max_packets` entries, voice -1, the platform
    /// memory, the callbacks and the client; everything else 0.
    pub fn new(
        max_packets: i16,
        platform_mem: u32,
        on_release: PacketCallback,
        on_frames: PacketCallback,
        client: usize,
    ) -> Self {
        Self {
            voice: -1,
            last_packet: 0,
            master_release: 0,
            master_current: 0,
            processed: [0; 6],
            play: [0; 6],
            outstanding: [0; 6],
            max_packets,
            master_chan: 0,
            release: 0,
            submit: 0,
            total_frames: 0,
            outstanding_frames: 0,
            platform_mem,
            on_release,
            on_frames,
            client,
            format: SampleFormat::default(),
            ts_data: [0; 6],
            entries: vec![PacketEntry::default(); usize::try_from(max_packets).unwrap_or(0)],
        }
    }

    /// The bytes of the old slot (`SNDSTRM_CalcRingSize(maxpackets)`: the channel, the entries
    /// and the spare entry), what `SNDSTRMI_create` reserved in the block.
    pub fn slot_size(&self) -> u32 {
        (self.max_packets as i32 as u32)
            .wrapping_mul(addr::PACKET_ENTRY_SIZE)
            .wrapping_add(addr::SLOT_OVERHEAD)
    }
}

/// What a packet event asks for (`SNDIPACKETCALLBACK::type`, `u16`): `SNDPKTPLAYI_flushcallbackdata`
/// calls `pframesfunc` for 0 and `preleasefunc` for anything else (only 0 and 1 are posted).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum PacketEventKind {
    /// 0: frames played (`SNDPKTPLAYI_freeframes` on the master channel); the value is the
    /// frame count.
    Frames = 0,
    /// 1: an entry released (`SNDPKTPLAYI_get` once every channel passed it, when the channel
    /// has a release callback); the value is the entry's `samples[0]`.
    Release = 1,
}

/// A queued packet callback (`SNDIPACKETCALLBACK`, 8 bytes: `sndpps.spcb[i]`); the queue is
/// [`SndStreams::events`] (`callbackindex` is its length, at most [`MAX_EVENTS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacketEvent {
    /// +0: `type`.
    pub kind: PacketEventKind,
    /// +2: `chan` (`u16`): the packet slot (stored `as u16`, read back `lhu` to index
    /// `ppc[]`).
    pub chan: u16,
    /// +4: `u`: the frame count, or the released entry's `samples[0]`.
    pub value: u32,
}

/// A packet as `SNDSTRMI_parsedata` builds it and `SNDPKTPLAY_submit` takes it (`SNDPACKET`,
/// 0x24 bytes, lent on the guest stack by the old code): the entry to queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Packet {
    /// +0x04 bits 0..31: `numframes` (the chunk's count `& 0x7fffffff`).
    pub frames: u32,
    /// +0x04 bit 31: `continuation` (the request's `continuation & 1`).
    pub continuation: bool,
    /// +0x0c: `psamples[6]`: the channels' sample addresses in the ring (only the first
    /// `format.channels` are set and copied).
    pub samples: [u32; 6],
}

impl Packet {
    /// The old `+4` word (`count | continuation << 31`), what the entry gets whole.
    pub fn word(&self) -> u32 {
        (self.frames & 0x7fff_ffff) | (u32::from(self.continuation) << 31)
    }
}

/// What `SNDPKTPLAYI_get` hands a stream decoder for one channel when that channel has an
/// entry pending (`None` stands for the old 0 return, the out-words left as they were).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    /// The return value: the entry's `samples[channel]`, a guest address in the ring; an entry
    /// word of 0 is returned as -1 (`u32::MAX`), as the old body did.
    pub samples: u32,
    /// The `*len` out-word: [`PacketEntry::frames_signed`].
    pub frames: i32,
    /// The `*flag` out-word's meaning: the entry's continuation bit
    /// ([`Block::flag_word`] is the word itself).
    pub continuation: bool,
}

impl Block {
    /// The old `*flag` word: the entry word `>> 31` arithmetic (-1 or 0).
    pub fn flag_word(&self) -> u32 {
        if self.continuation { u32::MAX } else { 0 }
    }
}

// --- The owner. ------------------------------------------------------------------------------

/// The SND streams' state: the open streams (`sndss[]`), the packet player channels
/// (`sndpps.ppc[]`) and the queued packet callbacks (`sndpps.spcb[]`, `callbackindex`).
///
/// It lives in `c.state::<SndStreams>()` ([`streams`]). Borrow it briefly: never hold the
/// borrow across a call that can reach game code or another stream entry point (`gcall` /
/// `icall` of a callback, the user-data clients, `SND_*` functions that call back, the
/// `STREAM_*` functions); copy what you need out, make the call, borrow again.
///
/// Indices are the old ones: `channels[id]` is stream `id` (`sndss[id]`, `id` the low byte of a
/// request handle), `packets[slot]` is packet slot `slot` (`ppc[slot]`). `None` is the old 0
/// pointer. The tables start empty and grow ([`SndStreams::grow`]) to the stream count
/// ([`slot_count`]) where the old code first walks them (`SNDSTRMI_create`,
/// `SNDPKTPLAY_create`); the accessors answer `None` past their length. A walk or a range test
/// over the stream ids still goes to [`slot_count`] as the old one did (`SNDSTRMI_getstreamptr`
/// tests `0 <= id < maxstreams` on the whole signed register): the tables never shrink. The old
/// tables had [`MAX_SLOTS`] entries and the next globals after them; a stream count above that
/// (never in the game: 8) is not modelled.
#[derive(Default)]
pub struct SndStreams {
    /// `sndss[]`: the open streams by stream id.
    pub channels: Vec<Option<StreamChannel>>,
    /// `sndpps.ppc[]`: the packet player channels by packet slot.
    pub packets: Vec<Option<PacketChan>>,
    /// `sndpps.spcb[0 .. callbackindex]`: the queued packet callbacks, delivered and cleared by
    /// `SNDPKTPLAYI_flushcallbackdata`. Post with [`SndStreams::post`].
    pub events: Vec<PacketEvent>,
}

impl SndStreams {
    /// Grow both tables to at least `n` slots (never shrinks).
    pub fn grow(&mut self, n: usize) {
        if self.channels.len() < n {
            self.channels.resize(n, None);
        }
        if self.packets.len() < n {
            self.packets.resize(n, None);
        }
    }

    /// Stream `id`, `None` when it is not open (or past the table).
    pub fn channel(&self, id: usize) -> Option<&StreamChannel> {
        self.channels.get(id).and_then(Option::as_ref)
    }

    /// Stream `id`, mutably.
    pub fn channel_mut(&mut self, id: usize) -> Option<&mut StreamChannel> {
        self.channels.get_mut(id).and_then(Option::as_mut)
    }

    /// Packet slot `slot`, `None` when it is free (or past the table).
    pub fn packet(&self, slot: usize) -> Option<&PacketChan> {
        self.packets.get(slot).and_then(Option::as_ref)
    }

    /// Packet slot `slot`, mutably.
    pub fn packet_mut(&mut self, slot: usize) -> Option<&mut PacketChan> {
        self.packets.get_mut(slot).and_then(Option::as_mut)
    }

    /// Queue a packet callback (`spcb[callbackindex++] = ev`). Halts past [`MAX_EVENTS`]: the
    /// old queue would have run over `ppc[]`.
    pub fn post(&mut self, ev: PacketEvent) {
        assert!(
            self.events.len() < MAX_EVENTS,
            "SND streams: more than {MAX_EVENTS} packet callbacks queued (sndpps.spcb overflow)"
        );
        self.events.push(ev);
    }

    /// The guest span of stream `id`'s block this state replaced: the record, its requests and
    /// its packet slot (`0x138 + n * 0x28 + SNDSTRM_CalcRingSize(maxpackets)` bytes from
    /// [`StreamChannel::block`]), as `(address, length)`; `None` when the stream is not open.
    pub fn block_span(&self, id: usize) -> Option<(u32, u32)> {
        let ch = self.channel(id)?;
        let mut len = addr::CHANNEL_SIZE
            .wrapping_add((ch.requests.len() as u32).wrapping_mul(addr::REQUEST_SIZE));
        if let Some(q) = ch.packet_slot().and_then(|p| self.packet(p)) {
            len = len.wrapping_add(q.slot_size());
        }
        Some((ch.block, len))
    }
}

/// The machine's [`SndStreams`].
pub fn streams(c: &mut Cpu) -> &mut SndStreams {
    c.state::<SndStreams>()
}

/// The stream count the old loops and range tests use (`sndgs.sso.set.maxstreams`, `+0x46`, a
/// byte): `crate::snd_state::max_streams(c) as u8`.
pub fn slot_count(c: &mut Cpu) -> usize {
    usize::from(crate::snd_state::max_streams(c) as u8)
}

/// The guest bytes of `sndss[]` and `sndpps` this state replaced, owned in guard builds
/// (`ssx3_ee_rt::guard`): a raw access to one of them is a stale read or a lost write. Called by
/// `SNDSTRMI_create` (once every reader of the old tables is native).
pub fn guard_moved_ranges(c: &mut Cpu) {
    if !ssx3_ee_rt::guard::ENABLED {
        return;
    }
    c.bus.guard.own(addr::STREAMS, addr::STREAMS_SIZE, true);
    c.bus.guard.own(addr::PACKETS, addr::PACKETS_SIZE, true);
}

/// Own (`on`, after `SNDSTRMI_create` stored the stream) or release (before `SNDSTRM_destroy`
/// drops it) the bytes of stream `id`'s block this state replaced ([`SndStreams::block_span`]),
/// in guard builds. Nothing for a stream that is not open.
pub fn guard_block(c: &mut Cpu, id: usize, on: bool) {
    if !ssx3_ee_rt::guard::ENABLED {
        return;
    }
    let span = streams(c).block_span(id);
    if let Some((at, len)) = span {
        c.bus.guard.own(at, len, on);
    }
}

/* The old offset constants of sndstrm.rs and the fields they name. `s` is the `SndStreams`
   (`streams(c)`), `ch.` a `StreamChannel`, `rq.` a `StreamRequest` (`ch.requests[i]`), `q.` a
   `PacketChan`, `e.` a `PacketEntry` (`q.entries[i]`), `ev.` a `PacketEvent`.

   Tables (sndstrm.rs ~1480-1491)
     STREAMS 0x50a0a0            s.channels (rw(STREAMS + 4*id) != 0  ==  s.channel(id).is_some();
                                 the word itself == ch.record_addr() == ch.block)
     SND_STATE, STATE_STREAM_COUNT 0x46 (tests)   slot_count(c)
     PPS 0x5157b8                addr::PACKETS; rw(PPS) (callbackindex) == s.events.len();
                                 ww(PPS, 0) == s.events.clear()
     PPS_EVENTS PPS+4            s.events[i] (PPS_EVENTS + 8*i)
     PPS_EVENT_SIZE 8            addr::PACKET_EVENT_SIZE; ev+0 = ev.kind, ev+2 = ev.chan,
                                 ev+4 = ev.value; posting = s.post(ev)
     PPS_INSTANCES PPS+0x304     s.packets (rw(PPS_INSTANCES + 4*slot) != 0 == s.packet(slot).is_some())
     instance(c, slot)           s.packet(slot)

   SNDSTREAMCHANNEL (~1493-1522, ~2514-2529, ~3207-3222)
     ST_FILE 0x00                ch.tap
     ST_VOICE 0x04               ch.voice
     ST_PACKET 0x08              ch.packet (index: ch.packet_slot())
     ST_LAST_HANDLE 0x0c         ch.last_request
     ST_STATE 0x10               ch.state (rb as i8 == 1 / 2: Playing / SwitchPending)
     ST_BORROWED 0x11            ch.from_tap
     ST_CURSF 0x14               ch.cur_format (rh(ST_CURSF) = .sample_rate)
     ST_CHANNELS 0x16            ch.cur_format.channels
     ST_NEWSF 0x18               ch.new_format
     ST_NEWSF_CHANNELS 0x1a      ch.new_format.channels
     ST_CURSA 0x1c               ch.cur_attr
     ST_NEWSA 0x84               ch.new_attr
     ST_NEWSA_PTS 0x9c           ch.new_attr.ts_data[0] (+ 4*i = ts_data[i])
     ST_SA_SIZE 0x68             SampleAttr::SIZE (copy / memset / memcmp of the attributes:
                                 assignment / SampleAttr::default() / !=)
     ST_MARKERS 0xcc             ch.new_attr.user_data (+ 4*i = user_data[i])
     ST_MARKER_SIZES 0xdc        ch.new_attr.user_data_size
     ST_PO, ST_VOLUME 0xec       ch.opts (.volume)
     ST_FX 0xf0                  ch.opts.dry_level
     ST_AUX_SEND 0xf1            ch.opts.fx_level
     ST_PAN_LEFT 0xf4            ch.opts.azimuth (misnamed)
     ST_PAN_RIGHT 0xf6           ch.opts.elevation (misnamed)
     ST_PITCH 0xf8               ch.opts.pitch_mult
     ST_PARAM6A 0xfa             ch.opts.time_mult
     ST_LOWPASS 0x100            ch.opts.lowpass
     ST_FILTER 0x104             ch.filter
     ST_FILTER_FN 0x114          ch.filter.filter
     ST_ALLOCATED 0x11c          ch.allocated (rw(ST_ALLOCATED), the head == ch.allocated.front())
     ST_ALLOCATED_ITEMS 0x124    ch.allocated.len()
     ST_FREE 0x128               ch.free (the head == ch.free.last(); push_front == push,
                                 pop_front == pop)
     ST_FREE_ITEMS 0x130         ch.free.len()
     ST_PARSING 0x134            ch.parsing
     STREAM_SIZE 0x138           addr::CHANNEL_SIZE
     PO_SIZE 0x18                PlayOpts::SIZE (copy(ST_PO, src, PO_SIZE) == PlayOpts::read(c, src))
     SND_ListInit(ST_ALLOCATED / ST_FREE), the push_front loop of SNDSTRMI_create
                                 StreamChannel::new(block, size, n)
     memset(stream, 0, STREAM_SIZE)   StreamChannel::new / ::default()

   SNDSTREAMREQUEST (~1525-1542); a request "address" is its index into ch.requests
     RQ_NEXT 0x00                the index after it in ch.allocated (0 at the end: None)
     RQ_FILE_REQUEST 0x08        rq.file_request
     RQ_HANDLE 0x0c              rq.handle
     RQ_RATE 0x10                rq.rate
     RQ_CURRENT 0x14             rq.current
     RQ_TOTAL 0x18               rq.total
     RQ_OUTSTANDING 0x1c         rq.outstanding
     RQ_HOLD 0x20                rq.hold
     RQ_CONTINUATION 0x24        rq.continuation
     RQ_SWAP 0x25                rq.big_endian
     RQ_SIZE 0x28                addr::REQUEST_SIZE; memset(node, 0, RQ_SIZE) == StreamRequest::default()

   SNDPACKETCHAN (~1544-1570, ~2537-2541, ~3215-3219)
     PQ_SHANDLE 0x00             q.voice (AllocSlot's ww(rec, -1): PacketChan::new)
     PQ_SEQUENCE 0x04            q.last_packet
     PQ_WR 0x08                  q.master_release
     PQ_RD 0x0c                  q.master_current
     PQ_POS 0x10                 q.processed[i] (+ 4*i)
     PQ_RIDX 0x28                q.play[i] (+ 2*i)
     PQ_CNT 0x34                 q.outstanding[i] (+ 2*i)
     PQ_SIZE, SLOT_RING 0x40     q.max_packets
     PQ_MASTER 0x42              q.master_chan
     PQ_WIDX 0x44                q.release
     PQ_SUBMIT 0x46              q.submit
     PQ_BYTES_A 0x48             q.total_frames
     PQ_BYTES_B 0x4c             q.outstanding_frames
     SLOT_START 0x50             q.platform_mem
     PQ_RELEASE_FN, SLOT_RELEASE_FN 0x54   q.on_release (PacketCallback::from_addr(RELEASE_CHUNK_CALLBACK))
     PQ_FRAMES_FN, SLOT_FRAMES_FN 0x58     q.on_frames (PacketCallback::from_addr(CONSUME_CALLBACK))
     PQ_USER, SLOT_USER 0x5c     q.client (the stream id; the old word was the record address)
     PQ_FORMAT 0x60              q.format (copy(PQ_FORMAT, format, 4))
     PQ_CHANNELS 0x62            q.format.channels
     PQ_PTS 0x64                 q.ts_data[i] (+ 4*i)
     PQ_ENTRIES 0x7c, PQ_ENTRY_SIZE_SHIFT 5, entry_at(q, idx)
                                 q.entries[idx as i16 as usize]
     (size - 0x9c) >> 5 of AllocSlot   PacketChan::new(max_packets, ..); CalcRingSize's 0x9c:
                                 addr::SLOT_OVERHEAD, PacketChan::slot_size()

   SNDPACKETENTRY (inline offsets of PushBlock / PopBlock, ~1840-1980)
     entry + 0                   e.handle
     entry + 4                   e.word() / e.set_word(w) (e.frames, e.continuation);
                                 (w << 1) as i32 >> 1 == e.frames_signed(); w as i32 >> 31 ==
                                 Block::flag_word()
     entry + 8 + 4*i             e.samples[i] (entry + 8: samples[0], the release event's value)

   SNDPACKET (ParseData's lent block, PushBlock's `block`, ~1853-1866, ~2320-2360)
     block + 4                   Packet::word() (Packet.frames, Packet.continuation)
     block + 0xc + 4*i           Packet.samples[i]
   PopBlock's result and out-words (~1955-1980)
     return value                Block.samples (0 -> u32::MAX); 0 return == None
     *len_out                    Block.frames
     *flag_out                   Block.flag_word() (Block.continuation)

   SNDSAMPLEFORMAT / SNDSAMPLEATTR / SNDPLAYOPTS by pointer (StartChannel, setup_voice,
   CalcDataRate, ~1741-1745, ~3029-3190)
     format + 0 / + 2 / + 3      SampleFormat.sample_rate / .channels / .sample_rep
     attr + 0                    SampleAttr.detune
     attr + 3 / + 5 / + 6        SampleAttr.volume / .fx_level / .bend_range
     attr + 8                    SampleAttr.render_mode
     attr + 0xc + 2*i            SampleAttr.azimuth[i]
     attr + 0x18 + 4*i           SampleAttr.ts_data[i]
     opts + 0 / + 1              PlayOpts.volume / .bend
     opts + 4 / + 5              PlayOpts.dry_level / .fx_level
     opts + 8                    PlayOpts.azimuth
     opts + 0xc                  PlayOpts.pitch_mult
     opts + 0xe / 0x12 / 0x14 / 0x16   PlayOpts.time_mult / .filter_amount / .lowpass / .highpass
                                 (SND_ChannelStartStreamVoices' four halfwords)

   Not this state:
     VC_VOICES 0x04, VC_AZIMUTH_OFFSETS 0x50   crate::snd::state::Channel (the voice record)
     CH_SAMPLES 0x08, CH_OFFSETS 0x0c, TAG_DATA, TAG_HEADER, TAG_QUEUE
                                 the chunk in the stream file ring: guest data (ParseData's
                                 two ring writes, `first - 4 = chunk` and `chunk + 0 = handle`,
                                 stay ring data while the ring is guest)
     StartChannel's lent sp + 3 / + 0x18 / + 0xd0 .. + 0xdc, ParseHeader's sp + 0 (frames) and
     sp + 0x20 .. + 0x10 (the user-data message {3, data, size, _, handle})
                                 locals and arguments of guest callees, not state
     ERR_FULL, ERR_HANDLE, ERR_UNSUPPORTED, ERR_NO_SLOT, ERR_PLATFORM, BYTES_CAP,
     CHUNKS_PER_PASS, CONSUME_ROUNDS, MAX_PITCH        constants, not offsets
     SND_CALLBACK_COUNT, SND_CALLBACKS (event_callbacks), stream_restore_hook, the voice records
                                 crate::snd::state (already typed)

   Outside sndstrm.rs:
     snd_lookup.rs STREAMS 0x50a0a0 (get_stream)        s.channel(id) (with the slot_count range test)
     snd/voice_out.rs SND_ChannelStartStreamVoices: desc + 7, desc + 0x18 + 4*i
                                 SampleAttr.platform_ver, .ts_data[i]; stream_params + 3:
                                 SampleFormat.sample_rep
     snd/channels.rs apply_channel_params(handle, dsp)  dsp: FilterDef (ST_FILTER)
     snd_ee.rs RunCallbacks by address, snd/eaxa.rs, snd/pcm16.rs, snd/utk.rs, snd/stretch.rs
     (PopBlock / ReleaseBytes / FindByChannel / GetBufferedBytes)
                                 the packet player functions over s.packets / s.events
*/

#[cfg(test)]
mod tests {
    use super::*;

    /// A byte of a hashed image: different for every address and salt.
    fn hash(at: u32, salt: u32) -> u8 {
        ((at ^ salt.wrapping_mul(0x85eb_ca6b)).wrapping_mul(0x9e37_79b1) >> 24) as u8
    }

    fn fill(c: &mut Cpu, at: u32, len: u32, salt: u32) {
        for i in 0..len {
            c.bus.write8(at + i, hash(at + i, salt));
        }
    }

    fn bytes(c: &mut Cpu, at: u32, len: u32) -> Vec<u8> {
        (0..len).map(|i| c.bus.read8(at + i)).collect()
    }

    /// The fields tile `0 .. size` exactly.
    fn tiles(layout: &[(u32, u32)], size: u32) {
        let mut spans = layout.to_vec();
        spans.sort();
        let mut at = 0;
        for (off, len) in spans {
            assert_eq!(off, at, "a gap or an overlap at {at:#x}");
            at = off + len;
        }
        assert_eq!(at, size, "the fields end at {at:#x}");
    }

    /// Read a record from a hashed image, write it over another and compare every byte.
    fn round_trip<T: GuestField + PartialEq + std::fmt::Debug>(
        size: u32,
        read: fn(&mut Cpu, u32) -> T,
        write: fn(&T, &mut Cpu, u32),
    ) -> (Box<Cpu>, T) {
        const AT: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        fill(&mut c, AT, size, 1);
        let r = read(&mut c, AT);
        let mut d = Cpu::detached();
        fill(&mut d, AT, size, 2);
        write(&r, &mut d, AT);
        assert_eq!(bytes(&mut d, AT, size), bytes(&mut c, AT, size));
        (c, r)
    }

    #[test]
    fn layouts_tile_their_records_and_the_channel_record() {
        tiles(SampleFormat::LAYOUT, SampleFormat::SIZE);
        tiles(SampleAttr::LAYOUT, SampleAttr::SIZE);
        tiles(PlayOpts::LAYOUT, PlayOpts::SIZE);
        tiles(FilterDef::LAYOUT, FilterDef::SIZE);
        // The stream record's members in the old order, from `cursf`: the codecs' sizes put
        // each at its old offset (sst.h: newsf 0x18, cursa 0x1c, newsa 0x84, po 0xec, filter
        // 0x104, allocatedrequests 0x11c; two lists of 0xc and the parsing word end it).
        let mut at = 0x14;
        for (size, next) in [
            (SampleFormat::SIZE, 0x18),
            (SampleFormat::SIZE, 0x1c),
            (SampleAttr::SIZE, 0x84),
            (SampleAttr::SIZE, 0xec),
            (PlayOpts::SIZE, 0x104),
            (FilterDef::SIZE, 0x11c),
        ] {
            at += size;
            assert_eq!(at, next);
        }
        assert_eq!(at + 2 * 0xc + 4, addr::CHANNEL_SIZE);
        // The old constants that address inside the records: `newsa` (0x84) + `ptsdata`,
        // `puserdata`, `userdatasize`; `filter` (0x104) + `filter`.
        let off = |layout: &[(u32, u32)], i: usize| layout[i].0;
        assert_eq!(0x84 + off(SampleAttr::LAYOUT, 10), 0x9c); // ST_NEWSA_PTS
        assert_eq!(0x84 + off(SampleAttr::LAYOUT, 12), 0xcc); // ST_MARKERS
        assert_eq!(0x84 + off(SampleAttr::LAYOUT, 13), 0xdc); // ST_MARKER_SIZES
        assert_eq!(0x104 + off(FilterDef::LAYOUT, 4), 0x114); // ST_FILTER_FN
        assert_eq!(0xec + off(PlayOpts::LAYOUT, 13), 0x100); // ST_LOWPASS
        assert_eq!(
            addr::PACKET_CHANS - addr::PACKETS,
            4 + MAX_EVENTS as u32 * 8
        );
        assert_eq!(addr::PACKETS_SIZE, 0x304 + 4 * MAX_SLOTS as u32);
        assert_eq!(addr::STREAMS_SIZE, 4 * MAX_SLOTS as u32);
        assert_eq!(
            addr::SLOT_OVERHEAD,
            addr::PACKET_CHAN_SIZE + addr::PACKET_ENTRY_SIZE
        );
    }

    #[test]
    fn a_sample_format_round_trips() {
        let (mut c, f) = round_trip(4, SampleFormat::read, SampleFormat::write);
        assert_eq!(f.sample_rate, c.bus.read16(0x0010_0000));
        assert_eq!(f.channels, c.bus.read8(0x0010_0002));
        assert_eq!(f.sample_rep, c.bus.read8(0x0010_0003));
        assert_eq!(SampleFormat::from_bytes(&f.to_bytes()), f);
    }

    #[test]
    fn sample_attributes_round_trip_at_the_old_offsets() {
        const AT: u32 = 0x0010_0000;
        let (mut c, a) = round_trip(0x68, SampleAttr::read, SampleAttr::write);
        assert_eq!(a.detune, c.bus.read16(AT) as i16);
        assert_eq!(a.volume, c.bus.read8(AT + 3) as i8);
        assert_eq!(a.fx_level, c.bus.read8(AT + 5) as i8);
        assert_eq!(a.bend_range, c.bus.read8(AT + 6) as i8);
        assert_eq!(a.platform_ver, c.bus.read8(AT + 7));
        assert_eq!(a.render_mode, c.bus.read16(AT + 8));
        assert_eq!(a.azimuth[5], c.bus.read16(AT + 0xc + 10));
        assert_eq!(a.ts_data[0], c.bus.read32(AT + 0x18));
        assert_eq!(a.ts_data[5], c.bus.read32(AT + 0x18 + 20));
        assert_eq!(a.user_data[0], c.bus.read32(AT + 0x48));
        assert_eq!(a.user_data_size[3], c.bus.read32(AT + 0x58 + 12));
        // `==` is the old `memcmp`: one byte anywhere (padding included) makes them differ.
        for off in [0x0a, 0x31, 0x67] {
            let mut b = a.to_bytes();
            b[off] ^= 1;
            assert_ne!(SampleAttr::from_bytes(&b), a, "byte {off:#x}");
        }
    }

    #[test]
    fn play_options_round_trip_at_the_old_offsets() {
        const AT: u32 = 0x0010_0000;
        let (mut c, o) = round_trip(0x18, PlayOpts::read, PlayOpts::write);
        assert_eq!(o.volume, c.bus.read8(AT) as i8);
        assert_eq!(o.bend, c.bus.read8(AT + 1) as i8);
        assert_eq!(o.dry_level, c.bus.read8(AT + 4) as i8); // ST_FX - ST_PO
        assert_eq!(o.fx_level, c.bus.read8(AT + 5) as i8); // ST_AUX_SEND - ST_PO
        assert_eq!(o.azimuth, c.bus.read16(AT + 8)); // ST_PAN_LEFT - ST_PO
        assert_eq!(o.elevation, c.bus.read16(AT + 0xa) as i16); // ST_PAN_RIGHT - ST_PO
        assert_eq!(o.pitch_mult, c.bus.read16(AT + 0xc)); // ST_PITCH - ST_PO
        assert_eq!(o.time_mult, c.bus.read16(AT + 0xe)); // ST_PARAM6A - ST_PO
        assert_eq!(o.filter_amount, c.bus.read16(AT + 0x12));
        assert_eq!(o.lowpass, c.bus.read16(AT + 0x14)); // ST_LOWPASS - ST_PO
        assert_eq!(o.highpass, c.bus.read16(AT + 0x16));
    }

    #[test]
    fn a_filter_definition_round_trips() {
        const AT: u32 = 0x0010_0000;
        let (mut c, f) = round_trip(0x18, FilterDef::read, FilterDef::write);
        assert_eq!(f.id, c.bus.read32(AT) as i32);
        assert_eq!(f.filter, c.bus.read32(AT + 0x10)); // ST_FILTER_FN - ST_FILTER
        assert_eq!(f.restore, c.bus.read32(AT + 0x14));
        let mut c = Cpu::detached();
        fill(&mut c, AT, 3 * 0x18, 3);
        let defs = FilterDef::read_table(&mut c, AT, 3);
        let mut d = Cpu::detached();
        FilterDef::write_table(&mut d, AT, &defs);
        assert_eq!(bytes(&mut d, AT, 3 * 0x18), bytes(&mut c, AT, 3 * 0x18));
    }

    #[test]
    fn packet_words_split_and_join_as_the_old_bit_fields() {
        let mut e = PacketEntry::default();
        for word in [0u32, 1, 0x7fff_ffff, 0x8000_0000, 0xc000_0123, 0x4000_0000] {
            e.set_word(word);
            assert_eq!(e.word(), word);
            assert_eq!(e.frames_signed(), ((word << 1) as i32) >> 1, "{word:#x}");
            assert_eq!(e.continuation, (word as i32 >> 31) != 0);
            let b = Block {
                samples: 0,
                frames: e.frames_signed(),
                continuation: e.continuation,
            };
            assert_eq!(b.flag_word(), (word as i32 >> 31) as u32);
        }
        // Bit 30 set: `SNDPKTPLAYI_get` reads a negative count.
        e.set_word(0x4000_0001);
        assert_eq!(e.frames_signed(), -0x3fff_ffff);
        let p = Packet {
            frames: 0x123,
            continuation: true,
            samples: [0; 6],
        };
        assert_eq!(p.word(), 0x8000_0123);
    }

    #[test]
    fn packet_callbacks_are_the_two_stream_callbacks() {
        assert_eq!(
            PacketCallback::from_addr(0x003b_6ad8),
            Some(PacketCallback::StreamRelease)
        );
        assert_eq!(
            PacketCallback::from_addr(0x003b_6b10),
            Some(PacketCallback::StreamFrames)
        );
        assert_eq!(PacketCallback::from_addr(0), None);
        assert_eq!(PacketCallback::from_addr(0x003b_71d8), None);
        for cb in [PacketCallback::StreamRelease, PacketCallback::StreamFrames] {
            assert_eq!(PacketCallback::from_addr(cb.addr()), Some(cb));
        }
        assert_eq!(PacketEventKind::Frames as u16, 0);
        assert_eq!(PacketEventKind::Release as u16, 1);
        for s in [
            PlayState::Idle,
            PlayState::Playing,
            PlayState::SwitchPending,
        ] {
            assert_eq!(PlayState::from_i8(s.as_i8()), Some(s));
        }
        assert_eq!(PlayState::from_i8(3), None);
    }

    #[test]
    fn a_new_stream_has_its_requests_free_in_push_order() {
        let ch = StreamChannel::new(0x0020_0000, 0x35d8, 8);
        assert_eq!(ch.requests.len(), 8);
        assert_eq!(ch.free, (0..8).collect::<Vec<_>>());
        // The first request `SND_ListPopFront` takes is the last pushed.
        assert_eq!(ch.free.last(), Some(&7));
        assert!(ch.allocated.is_empty());
        assert_eq!((ch.parsing, ch.state, ch.voice), (None, PlayState::Idle, 0));
        assert_eq!(ch.packet_slot(), Some(0));
        let q = PacketChan::new(
            300,
            0x0020_0278,
            PacketCallback::StreamRelease,
            PacketCallback::StreamFrames,
            3,
        );
        assert_eq!((q.voice, q.entries.len()), (-1, 300));
        assert_eq!(q.slot_size(), 300 * 32 + 0x9c);
        assert!(
            PacketChan::new(
                -1,
                0,
                PacketCallback::StreamRelease,
                PacketCallback::StreamFrames,
                0
            )
            .entries
            .is_empty()
        );
    }

    #[test]
    fn the_tables_grow_to_the_stream_count_and_never_shrink() {
        let mut c = Cpu::detached();
        assert!(streams(&mut c).channels.is_empty());
        assert!(streams(&mut c).channel(0).is_none());
        c.bus.write8(crate::snd_state::SNDGS + 0x46, 8);
        let n = slot_count(&mut c);
        assert_eq!(n, 8);
        let s = streams(&mut c);
        s.grow(n);
        assert_eq!((s.channels.len(), s.packets.len()), (8, 8));
        assert!(s.channels.iter().all(Option::is_none));
        s.grow(4);
        assert_eq!(s.channels.len(), 8);

        s.channels[2] = Some(StreamChannel::new(0x0020_0000, 0x35d8, 8));
        s.channel_mut(2).expect("open").packet = 5;
        s.packets[5] = Some(PacketChan::new(
            300,
            0x0020_0278,
            PacketCallback::StreamRelease,
            PacketCallback::StreamFrames,
            2,
        ));
        assert!(s.channel(1).is_none() && s.channel(9).is_none());
        assert_eq!(s.packet(5).map(|q| q.client), Some(2));
        assert!(s.packet(40).is_none());
        // The record, eight requests and the 300-entry slot: SNDSTRM_overheadtap(8, 300).
        assert_eq!(
            s.block_span(2),
            Some((0x0020_0000, 0x138 + 8 * 0x28 + 300 * 32 + 0x9c))
        );
        assert_eq!(s.block_span(3), None);
        s.channel_mut(2).expect("open").packet = -9;
        assert_eq!(s.block_span(2), Some((0x0020_0000, 0x138 + 8 * 0x28)));

        for i in 0..MAX_EVENTS {
            s.post(PacketEvent {
                kind: PacketEventKind::Frames,
                chan: 5,
                value: i as u32,
            });
        }
        assert_eq!(s.events.len(), MAX_EVENTS);
        // Guard builds own the span; elsewhere this does nothing.
        guard_block(&mut c, 2, true);
        guard_block(&mut c, 2, false);
        guard_moved_ranges(&mut c);
    }

    #[test]
    #[should_panic(expected = "packet callbacks queued")]
    fn a_97th_event_halts() {
        let mut s = SndStreams::default();
        for _ in 0..=MAX_EVENTS {
            s.post(PacketEvent {
                kind: PacketEventKind::Release,
                chan: 0,
                value: 0,
            });
        }
    }
}
