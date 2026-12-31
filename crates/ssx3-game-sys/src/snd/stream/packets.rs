//! The SND packet player (`spktplay.c`, `SNDPKTPLAY_*` / `SNDPKTPLAYI_*`) over typed state
//! (`docs/porting/sound-native.md`, "The streams"): one [`PacketChan`] per open stream in
//! [`SndStreams::packets`], the queued callbacks in [`SndStreams::events`].
//!
//! A stream's service pass submits the chunks it parsed ([`push_block`]); the stream decoders
//! take them back one channel at a time ([`pop_block`], a [`Block`] by value) and report what
//! they played ([`release_bytes`]); the mixer thread delivers the queued callbacks at the end of
//! its pass ([`run_callbacks`]), which feed the stream's request bookkeeping and release the
//! chunks to the stream file (`crate::snd::stream::feed`). [`start_channel`] allocates and starts
//! the voices of a stream, [`stop_slot`] stops them; [`alloc_slot`] / [`free_slot`] open and
//! close a packet slot.
//!
//! What stays guest memory: the sample data the entries point at (the stream file ring), the
//! time-stretch blocks behind `ptsdata` (SND heap, freed here with `SND_MemFree`), the request
//! record and out-words `SND_NextVoiceGroup` / `SND_GetGroupVoiceRange` / `SND_AllocVoices`
//! take by pointer, and the sample format and attributes `SND_ChannelStartStreamVoices` reads by
//! pointer (both lent on the guest stack for the call; they were the stream record's `cursf` /
//! `cursa`). Calls inside the stream library are plain Rust; calls into the rest of SND go
//! through `crate::snd::{channels, play, voice_out}` and `crate::snd_memory`.
//!
//! Not reproduced on purpose: the platform hooks (`SNDPLATFORM_packetplaycreate`,
//! `..destroy`, `..mem`: three stubs returning 0) and `SNDPKTPLAY_stopunsupported` are plain
//! calls; the packet channel's stored callbacks are always the two stream callbacks (an enum:
//! a queued event whose channel holds the other one halts, where the old code called whatever
//! the word held); a packet slot that is not open halts where the old code read through a zero
//! pointer; a format with more than six channels halts (the old loops ran past the six-element
//! arrays). `SNDPKTPLAY_create` starts the channel's fields at zero where the old record kept
//! whatever the caller's block held (`SNDPKTPLAY_start` resets what it reads first). The packet
//! channel's address in `ppc[]` is now the slot itself.

use super::state::{
    Block, Packet, PacketCallback, PacketChan, PacketEvent, PacketEventKind, PlayOpts, SampleAttr,
    SampleFormat, SndStreams, slot_count, streams,
};
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::snd::state::snd;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// `SND_Lock` / `SND_Unlock` (still called by address, as the driver does).
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;

/// No room in the entry ring (`SNDPKTPLAY_submit`).
pub const ERR_FULL: u32 = -13i32 as u32;
/// No free packet slot (`SNDPKTPLAY_create`), or no voices (`SNDPKTPLAY_start`'s `shandle`).
pub const ERR_NO_SLOT: i32 = -9;
/// The platform packet could not be created (`SNDPKTPLAY_create`).
pub const ERR_PLATFORM: i32 = -6;
/// "Not supported" (`SNDPKTPLAY_stopunsupported`).
pub const ERR_UNSUPPORTED: u32 = -15i32 as u32;
/// The priority `SNDPKTPLAY_start` asks `SND_AllocVoices` for.
const VOICE_PRIORITY: u32 = 0x65;
/// The fixed part of a packet slot (`SNDSTRM_CalcRingSize`: the channel and one spare entry).
const SLOT_OVERHEAD: u32 = super::state::addr::SLOT_OVERHEAD;

// The frame `SNDPKTPLAY_start` lends its guest callees (the old frame's size and offsets).
/// The frame's size.
const START_FRAME: u32 = 0x190;
/// The voice request `SND_NextVoiceGroup` reads: the channel count byte (`+3`) and the render
/// mode halfword (`+0x18`).
const RQ_CHANNELS: u32 = 0x03;
const RQ_RENDER_MODE: u32 = 0x18;
/// The sample format and attributes lent to `SND_ChannelStartStreamVoices` (free bytes of the
/// old frame).
const LENT_FORMAT: u32 = 0x20;
const LENT_ATTR: u32 = 0x28;
/// `SND_GetGroupVoiceRange`'s two out-words, `SND_AllocVoices`' handle out-word and
/// `SND_NextVoiceGroup`'s cursor.
const LOWEST: u32 = 0xd0;
const HIGHEST: u32 = 0xd4;
const HANDLE: u32 = 0xd8;
const CURSOR: u32 = 0xdc;

// --- Helpers. ----------------------------------------------------------------------------------

/// Packet slot `slot`; halts when it is not open (the old code read through `ppc[slot]` = 0).
fn chan_mut<'a>(s: &'a mut SndStreams, slot: u32, what: &str) -> &'a mut PacketChan {
    match s.packet_mut(slot as usize) {
        Some(q) => q,
        None => panic!("SND streams: {what} on packet slot {slot:#x}, which is not open"),
    }
}

/// An entry index (`playpacket[]`, `releasepacket`, `submitpacket`, read as signed halfwords).
fn entry_index(i: i16, what: &str) -> usize {
    usize::try_from(i)
        .unwrap_or_else(|_| panic!("SND streams: {what}: negative packet entry index {i}"))
}

/// The channel count of a format as the per-channel loops use it; halts past the six-element
/// arrays the old loops ran over.
fn channel_count(format: SampleFormat, what: &str) -> usize {
    let n = usize::from(format.channels);
    assert!(
        n <= 6,
        "SND streams: {what}: a stream format with {n} channels (at most 6)"
    );
    n
}

// --- Sizes and the platform hooks. -------------------------------------------------------------

/// `int SNDPKTPLAY_stopunsupported(void)` (0x3c6ce0, `SNDSTRM_StopSlotUnsupported`): -15, the
/// "not supported" error.
pub fn stop_slot_unsupported() -> u32 {
    ERR_UNSUPPORTED
}

/// `SNDPLATFORM_packetplaymem`, `SNDPLATFORM_packetplaycreate` and
/// `SNDPLATFORM_packetplaydestroy` (0x3ce198, 0x3ce1a0, 0x3ce1a8,
/// `SNDSTRM_SlotMemStub_ReturnZero`, `SNDSTRM_AllocSlotStub_ReturnZero`,
/// `SNDSTRM_FreeSlotStub_ReturnZero`): the platform packet player's hooks, which do nothing on
/// this platform. Return 0.
pub fn platform_stub() -> u32 {
    0
}

/// `int SNDPKTPLAY_calcringsize(int frames)` (0x3c65e0, `SNDSTRM_CalcRingSize`):
/// `frames * 32 + 0x9c`, the bytes of a packet channel with `frames` entries and the spare one.
pub fn calc_ring_size(frames: u32) -> u32 {
    (frames << 5).wrapping_add(SLOT_OVERHEAD)
}

/// `int SNDPKTPLAY_overhead(int frames)` (0x3c65f0, `SNDSTRM_CalcSlotMemSize`): the ring size
/// plus the platform's packet overhead (0 on this platform).
pub fn calc_slot_mem_size(frames: u32) -> u32 {
    calc_ring_size(frames).wrapping_add(platform_stub())
}

// --- Slots. ------------------------------------------------------------------------------------

/// `int SNDPKTPLAY_create(preleasefunc, pframesfunc, pclientdata, mem, size)` (0x3c6620,
/// `SNDSTRM_AllocSlot`): under the sound lock, take the first free packet slot below the stream
/// count, create its platform packet and set the channel up: `(size - 0x9c) / 32` entries (the
/// size minus the platform's overhead; stored as a halfword), the platform memory `mem`, the two
/// callbacks and the client (the stream id), no voice. Returns the slot, -6 when the platform
/// create failed, -9 when no slot is free. `mem` is the slot's place in the caller's block (the
/// old record's address), kept as the channel's `pplatformmem`.
pub fn alloc_slot(
    c: &mut Cpu,
    on_release: PacketCallback,
    on_frames: PacketCallback,
    client: usize,
    mem: u32,
    size: u32,
) -> R<i32> {
    gcall(c, SND_LOCK, NO_ARGS)?;
    let count = slot_count(c);
    let s = streams(c);
    s.grow(count);
    let Some(slot) = (0..count).find(|&i| s.packet(i).is_none()) else {
        gcall(c, SND_UNLOCK, NO_ARGS)?;
        return Ok(ERR_NO_SLOT);
    };
    if (platform_stub() as i32) < 0 {
        gcall(c, SND_UNLOCK, NO_ARGS)?;
        return Ok(ERR_PLATFORM);
    }
    let size = size.wrapping_sub(platform_stub());
    let max_packets = (size.wrapping_sub(SLOT_OVERHEAD) >> 5) as u16 as i16;
    streams(c).packets[slot] = Some(PacketChan::new(
        max_packets,
        mem,
        on_release,
        on_frames,
        client,
    ));
    gcall(c, SND_UNLOCK, NO_ARGS)?;
    Ok(slot as i32)
}

/// `int SNDPKTPLAY_destroy(int slot)` (0x3c6da0, `SNDSTRM_FreeSlot`): destroy the platform
/// packet of the slot and free the slot (`ppc[slot] = 0`). A slot past the table was never
/// open (the old code wrote past `ppc[]`): nothing.
pub fn free_slot(c: &mut Cpu, slot: u32) {
    platform_stub();
    if let Some(q) = streams(c).packets.get_mut(slot as usize) {
        *q = None;
    }
}

// --- Submitting and taking packets. ------------------------------------------------------------

/// `int SNDPKTPLAY_submitspace(int slot)` (0x3c6c28, `SNDSTRM_GetFreeBlocks`): the entries a
/// submit can still fill: `maxpackets - 1` minus the highest outstanding count of the channels
/// (each a signed halfword, counted from 0).
pub fn get_free_blocks(c: &mut Cpu, slot: u32) -> i32 {
    let q = chan_mut(streams(c), slot, "SNDPKTPLAY_submitspace");
    let channels = channel_count(q.format, "SNDPKTPLAY_submitspace");
    let mut most = 0i32;
    for &pending in &q.outstanding[..channels] {
        let pending = i32::from(pending);
        if pending >= most {
            most = pending;
        }
    }
    i32::from(q.max_packets).wrapping_sub(most).wrapping_sub(1)
}

/// `int SNDPKTPLAY_framesoutstanding(int slot)` (0x3c6c98, `SNDSTRM_GetBufferedBytes`): the
/// frames the slot still has to play: submitted and not yet taken (`totalframes`) plus taken
/// and not yet played (`outstandingframes`), wrapping at 32 bits.
pub fn get_buffered_bytes(c: &mut Cpu, slot: u32) -> u32 {
    let q = chan_mut(streams(c), slot, "SNDPKTPLAY_framesoutstanding");
    q.total_frames.wrapping_add(q.outstanding_frames)
}

/// `int SNDPKTPLAY_submit(int slot, SNDPACKET* packet)` (0x3c6ab8, `SNDSTRM_PushBlock`): queue
/// a packet. Fails with -13 when a channel's outstanding count has reached `maxpackets - 1`.
/// Otherwise the entry at the submit index gets the packet's frame word (31-bit count and the
/// continuation bit), the sequence number and one sample address per channel, every channel's
/// outstanding count goes up, the frames (31 bits) are added to `totalframes`, and the sequence
/// number and the submit index (wrapping at `maxpackets`) advance. Returns the packet's
/// sequence number.
pub fn push_block(c: &mut Cpu, slot: u32, packet: &Packet) -> u32 {
    let q = chan_mut(streams(c), slot, "SNDPKTPLAY_submit");
    let channels = channel_count(q.format, "SNDPKTPLAY_submit");
    let last = i32::from(q.max_packets).wrapping_sub(1);
    if q.outstanding[..channels]
        .iter()
        .any(|&pending| i32::from(pending) >= last)
    {
        return ERR_FULL;
    }
    let at = entry_index(q.submit, "SNDPKTPLAY_submit");
    let sequence = q.last_packet;
    let e = &mut q.entries[at];
    e.set_word(packet.word());
    e.handle = sequence;
    for i in 0..channels {
        e.samples[i] = packet.samples[i];
        q.outstanding[i] = q.outstanding[i].wrapping_add(1);
    }
    q.total_frames = q.total_frames.wrapping_add(packet.word() & 0x7fff_ffff);
    q.last_packet = sequence.wrapping_add(1);
    q.submit = q.submit.wrapping_add(1);
    if q.submit >= q.max_packets {
        q.submit = 0;
    }
    sequence
}

/// [`push_block`] with the packet in guest memory (`SNDPACKET`: the frame word at `+4`, the
/// sample addresses from `+0xc`, one per channel of the slot's format): the guest entry's form.
pub fn push_block_from(c: &mut Cpu, slot: u32, block: u32) -> u32 {
    let channels = {
        let q = chan_mut(streams(c), slot, "SNDPKTPLAY_submit");
        channel_count(q.format, "SNDPKTPLAY_submit")
    };
    let word = c.lw(block.wrapping_add(4)) as u32;
    let mut packet = Packet {
        frames: word & 0x7fff_ffff,
        continuation: word >> 31 != 0,
        samples: [0; 6],
    };
    for (i, s) in packet.samples.iter_mut().take(channels).enumerate() {
        *s = c.lw(block.wrapping_add(0xc + 4 * i as u32)) as u32;
    }
    push_block(c, slot, &packet)
}

/// `void* SNDPKTPLAYI_get(int slot, int chan, int* len, int* flag)` (0x3c6de0,
/// `SNDSTRM_PopBlock`): the stream decoders' input. First, when every channel has taken more
/// packets than were released, the entry at the release index is released (a release event
/// with its first sample address is queued; the release index wraps at `maxpackets`). Then, if
/// channel `reader` has an entry outstanding, it is taken: its read index and taken count
/// advance (the index wraps at `maxpackets`), its outstanding count drops, and once every
/// channel has taken it (walking the channels in order, stopping at the first that has not) its
/// frames move from `totalframes` to `outstandingframes`. Returns the entry for that channel
/// (its sample address, a 0 address as `u32::MAX`; the frame count sign-extended from bit 30;
/// the continuation bit), `None` when the channel has nothing outstanding (the old 0 return
/// with the out-words left alone).
pub fn pop_block(c: &mut Cpu, slot: u32, reader: u32) -> Option<Block> {
    let s = streams(c);
    let (released, block) = {
        let q = chan_mut(s, slot, "SNDPKTPLAYI_get");
        let readers = channel_count(q.format, "SNDPKTPLAYI_get");
        let mut released = None;
        if q.processed[..readers]
            .iter()
            .all(|&taken| q.master_release < taken)
        {
            let at = entry_index(q.release, "SNDPKTPLAYI_get");
            // The release callback is always set (the old `preleasefunc != 0` test).
            released = Some(PacketEvent {
                kind: PacketEventKind::Release,
                chan: slot as u16,
                value: q.entries[at].samples[0],
            });
            q.release = q.release.wrapping_add(1);
            q.master_release = q.master_release.wrapping_add(1);
            if q.release >= q.max_packets {
                q.release = 0;
            }
        }
        let r = reader as usize;
        let block = if q.outstanding[r] == 0 {
            None
        } else {
            let at = entry_index(q.play[r], "SNDPKTPLAYI_get");
            let e = q.entries[at];
            q.play[r] = q.play[r].wrapping_add(1);
            q.processed[r] = q.processed[r].wrapping_add(1);
            // Has every channel taken it? The old loop runs once even with no channels.
            let mut all = true;
            let mut seen = 0usize;
            loop {
                let taken = q.processed[seen];
                seen += 1;
                if q.master_current >= taken {
                    all = false;
                    break;
                }
                if seen >= readers {
                    break;
                }
            }
            if all {
                q.master_current = q.master_current.wrapping_add(1);
                let frames = e.frames_signed() as u32;
                q.total_frames = q.total_frames.wrapping_sub(frames);
                q.outstanding_frames = q.outstanding_frames.wrapping_add(frames);
            }
            if q.play[r] >= q.max_packets {
                q.play[r] = 0;
            }
            q.outstanding[r] = q.outstanding[r].wrapping_sub(1);
            let samples = e.samples[r];
            Some(Block {
                samples: if samples == 0 { u32::MAX } else { samples },
                frames: e.frames_signed(),
                continuation: e.continuation,
            })
        };
        (released, block)
    };
    if let Some(ev) = released {
        s.post(ev);
    }
    block
}

/// [`pop_block`] with the frame count and the continuation flag written to the guest words
/// `len_out` / `flag_out` (only when an entry was taken): the guest entry's form. Returns the
/// sample address, 0 for none.
pub fn pop_block_into(c: &mut Cpu, slot: u32, reader: u32, len_out: u32, flag_out: u32) -> u32 {
    match pop_block(c, slot, reader) {
        Some(b) => {
            c.sw(len_out, b.frames as u32 as u64);
            c.sw(flag_out, b.flag_word() as u64);
            b.samples
        }
        None => 0,
    }
}

/// `void SNDPKTPLAYI_freeframes(int slot, int chan, int frames)` (0x3c7010,
/// `SNDSTRM_ReleaseBytes`): when `reader` is the slot's master channel (its signed byte compared
/// with the whole argument), take `frames` off `outstandingframes` and queue a frames event
/// `{slot, frames}` (the frames callback is always set).
pub fn release_bytes(c: &mut Cpu, slot: u32, reader: u32, frames: u32) {
    let s = streams(c);
    let q = chan_mut(s, slot, "SNDPKTPLAYI_freeframes");
    if reader as i32 != i32::from(q.master_chan) {
        return;
    }
    q.outstanding_frames = q.outstanding_frames.wrapping_sub(frames);
    s.post(PacketEvent {
        kind: PacketEventKind::Frames,
        chan: slot as u16,
        value: frames,
    });
}

/// `void SNDPKTPLAYI_flushcallbackdata(void)` (0x3c7080, `SNDSTRM_RunCallbacks`): deliver the
/// queued events in order (events queued by a callback are delivered in the same pass): a
/// frames event calls the slot's frames callback (`SNDSTRMI_framescallback(slot, frames,
/// stream)`), a release event its release callback (`SNDSTRMI_releasecallback(samples,
/// stream)`), with the slot's client (the stream id). Then the queue is emptied.
pub fn run_callbacks(c: &mut Cpu) -> R<()> {
    if !streams(c).events.is_empty() {
        let mut i = 0usize;
        loop {
            let ev = streams(c).events[i];
            let (on_frames, on_release, client) = {
                let q = chan_mut(
                    streams(c),
                    u32::from(ev.chan),
                    "SNDPKTPLAYI_flushcallbackdata",
                );
                (q.on_frames, q.on_release, q.client)
            };
            match (ev.kind, on_frames, on_release) {
                (PacketEventKind::Frames, PacketCallback::StreamFrames, _) => {
                    super::feed::frames_callback(c, u32::from(ev.chan), ev.value, client)?;
                }
                (PacketEventKind::Release, _, PacketCallback::StreamRelease) => {
                    super::feed::release_callback(c, ev.value, client)?;
                }
                (kind, frames, release) => panic!(
                    "SND streams: a {kind:?} event for packet slot {} whose callbacks are \
                     {frames:?} / {release:?}",
                    ev.chan
                ),
            }
            i += 1;
            if i >= streams(c).events.len() {
                break;
            }
        }
    }
    streams(c).events.clear();
    Ok(())
}

// --- Starting and stopping. --------------------------------------------------------------------

/// `int SNDPKTPLAY_start(int slot, SNDSAMPLEFORMAT* sf, SNDSAMPLEATTR* sa, SNDPLAYOPTS* po)`
/// (0x3c6760, `SNDSTRM_StartChannel`): reset the slot from the format (its copy, the sequence,
/// the frame counts, the marks and indices, one reader per channel; the attributes'
/// time-stretch blocks become the channel's), then for each render mode `SND_NextVoiceGroup`
/// offers: ask its voice range, allocate the format's channels (priority 0x65); if that fails
/// the slot's voice is -9 and the next mode is tried; otherwise the voice handle is stored, the
/// master channel found, the voice record filled from the format, attributes and options
/// (`setup_voice`, the per-channel azimuths, the format), pitch, volume and send calculated
/// and the platform player started (`SND_ChannelStartStreamVoices`); if that fails the voices
/// are released, the error is stored and the next mode is tried. Returns the slot's voice word
/// (the voice handle, -9, or the platform's error).
pub fn start_channel(
    c: &mut Cpu,
    slot: u32,
    format: SampleFormat,
    attr: &SampleAttr,
    opts: &PlayOpts,
) -> R<i32> {
    let channels = channel_count(format, "SNDPKTPLAY_start");
    let voices = u32::from(format.channels);
    {
        let q = chan_mut(streams(c), slot, "SNDPKTPLAY_start");
        q.format = format;
        q.last_packet = 0;
        q.total_frames = 0;
        q.outstanding_frames = 0;
        q.master_current = 0;
        q.master_release = 0;
        q.submit = 0;
        q.release = 0;
        for i in 0..channels {
            q.processed[i] = 0;
            q.outstanding[i] = 0;
            q.play[i] = 0;
            q.ts_data[i] = attr.ts_data[i];
        }
    }
    lend(c, START_FRAME, |c, sp| -> R<i32> {
        // The voice request and the group cursor `SND_NextVoiceGroup` reads by pointer.
        c.sb(sp.wrapping_add(RQ_CHANNELS), u64::from(format.channels));
        c.sh(sp.wrapping_add(RQ_RENDER_MODE), u64::from(attr.render_mode));
        c.sw(sp.wrapping_add(CURSOR), 0);
        loop {
            let mode = crate::snd::play::call_next_voice_group(c, sp.wrapping_add(CURSOR), sp)?;
            if mode == 0 {
                break;
            }
            crate::snd::play::call_get_group_voice_range(
                c,
                mode,
                sp.wrapping_add(LOWEST),
                sp.wrapping_add(HIGHEST),
            )?;
            let lowest = c.lw(sp.wrapping_add(LOWEST)) as u32;
            let highest = c.lw(sp.wrapping_add(HIGHEST)) as u32;
            let voice = crate::snd::play::call_alloc_voices(
                c,
                voices,
                VOICE_PRIORITY,
                sp.wrapping_add(HANDLE),
                lowest,
                highest,
            )?;
            let handle = c.lw(sp.wrapping_add(HANDLE)) as u32;
            if (voice as i32) < 0 {
                chan_mut(streams(c), slot, "SNDPKTPLAY_start").voice = ERR_NO_SLOT;
                continue;
            }
            chan_mut(streams(c), slot, "SNDPKTPLAY_start").voice = handle as i32;
            let master = crate::snd::play::call_channel_find_max_voice(c, voice, voices)?;
            chan_mut(streams(c), slot, "SNDPKTPLAY_start").master_chan = master as u8 as i8;
            let v = voice as usize;
            setup_voice(c, v, attr, opts);
            {
                let ch = &mut snd(c).channels[v];
                ch.voice_azimuths[..channels].copy_from_slice(&attr.azimuth[..channels]);
                ch.frames = 0;
                ch.sustain_end = -1;
                ch.sample_rate = format.sample_rate;
                ch.sample_rep = format.sample_rep;
                ch.render_flags = mode as u16;
                ch.voice_count = format.channels;
                ch.pitch_cache = 0;
            }
            crate::snd::channels::call_channel_calc_pitch(c, voice)?;
            crate::snd::channels::call_channel_calc_volume(c, voice)?;
            crate::snd::voice_out::call_channel_calc_send(c, 0, voice)?;
            let result = start_stream_voices(c, sp, voice, format, attr, opts)?;
            if result >= 0 {
                break;
            }
            // Failed: release the voices and keep the error.
            for i in 0..channels {
                let h = snd(c).channels[v].voices[i];
                crate::snd::channels::call_channel_release(c, h as i32 as u32)?;
            }
            chan_mut(streams(c), slot, "SNDPKTPLAY_start").voice = result;
        }
        Ok(chan_mut(streams(c), slot, "SNDPKTPLAY_start").voice)
    })
}

/// `SND_ChannelStartStreamVoices(slot, voice, timemult, filteramount, lowpass, highpass, sf,
/// sa)` (0x3ce1b0) for [`start_channel`], with the format and the attributes lent in its frame
/// (`sp`; the callee reads `sf + 3`, `sa + 7` and `sa + 0x18 + 4 * i`). Its result (always 0).
fn start_stream_voices(
    c: &mut Cpu,
    sp: u32,
    voice: u32,
    format: SampleFormat,
    attr: &SampleAttr,
    opts: &PlayOpts,
) -> R<i32> {
    let (sf, sa) = (sp.wrapping_add(LENT_FORMAT), sp.wrapping_add(LENT_ATTR));
    format.write(c, sf);
    attr.write(c, sa);
    crate::snd::voice_out::channel_start_stream_voices(
        c,
        voice,
        u32::from(opts.time_mult),
        u32::from(opts.filter_amount),
        u32::from(opts.lowpass),
        u32::from(opts.highpass),
        sf,
        sa,
    )?;
    Ok(0)
}

/// The voice record of channel `v` filled from the attributes and play options of a starting
/// stream (the C++ initialiser of `SNDPKTPLAY_start`; the old names of three fields were off:
/// `VC_FADE` is `builtinazimuth`, `VC_PATCHKEY` is `fadePer100Hz`, `VC_ISMASTER` is `patchkey`
/// and the byte after it `ismaster`).
fn setup_voice(c: &mut Cpu, v: usize, attr: &SampleAttr, opts: &PlayOpts) {
    let ch = &mut snd(c).channels[v];
    ch.builtin_azimuth = 0;
    ch.bank = -1;
    ch.azimuth = opts.azimuth;
    ch.detune = attr.detune;
    ch.fade_step = 0;
    ch.prog_pitch = opts.pitch_mult;
    ch.env_ticks = 0x7fff_ffff;
    ch.env_level = 0x7f_0000;
    ch.volume = i32::from(opts.volume) << 16;
    ch.env_step = 0;
    ch.builtin_vol = attr.volume;
    ch.env_segments = 1;
    ch.pitch_bend = opts.bend;
    ch.env_segment = 0;
    ch.release_segment = 0;
    ch.prog_fx_level = attr.fx_level;
    ch.dry_level = opts.dry_level;
    ch.fx_send_level = opts.fx_level;
    ch.patch_key = 0;
    ch.patch_master = 0;
    ch.bend_range = i32::from(attr.bend_range).wrapping_mul(100) as i16;
    ch.envelope = 0;
    ch.vol_table = 0;
    ch.bend_table = 0;
    ch.vol_lfo = 0;
    ch.pitch_lfo = 0;
}

/// `int SNDPKTPLAY_stop(int slot)` (0x3c6ce8, `SNDSTRM_StopSlot`): stop the slot's voice
/// (`SND_Stop`), deliver the queued events ([`run_callbacks`]), release the slot's frames
/// ([`stop_slot_unsupported`], nothing on this platform), mark the slot voiceless (-1) and free
/// each channel's time-stretch block that is set (`SND_MemFree`; the words keep their values).
pub fn stop_slot(c: &mut Cpu, slot: u32) -> R<()> {
    let voice = chan_mut(streams(c), slot, "SNDPKTPLAY_stop").voice;
    crate::snd::channels::call_stop(c, voice as u32)?;
    run_callbacks(c)?;
    stop_slot_unsupported();
    let channels = {
        let q = chan_mut(streams(c), slot, "SNDPKTPLAY_stop");
        q.voice = -1;
        channel_count(q.format, "SNDPKTPLAY_stop")
    };
    for i in 0..channels {
        let block = chan_mut(streams(c), slot, "SNDPKTPLAY_stop").ts_data[i];
        if block != 0 {
            crate::snd_memory::call_mem_free(c, block)?;
        }
    }
    Ok(())
}

/// `int SNDPKTPLAYI_voicetopackethandle(int key)` (0x3ce378, `SNDSTRM_FindByChannel`): the
/// first open packet slot (below the stream count) whose voice handle resolves
/// (`SND_HandleToChannel`) to channel `key`, or -1 (`u32::MAX`).
pub fn find_by_channel(c: &mut Cpu, key: u32) -> R<u32> {
    let mut i = 0usize;
    while i < slot_count(c) {
        let voice = streams(c).packet(i).map(|q| q.voice);
        if let Some(voice) = voice
            && crate::snd::channels::call_handle_to_channel(c, voice as u32)? == key
        {
            return Ok(i as u32);
        }
        i += 1;
    }
    Ok(u32::MAX)
}

// --- Register adapters. ------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_stop_slot_unsupported(c: &mut Cpu) {
    adapt(c, e_stop_slot_unsupported)
}

fn e_stop_slot_unsupported(_: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(stop_slot_unsupported()))
}

fn a_platform_stub(c: &mut Cpu) {
    adapt(c, e_platform_stub)
}

fn e_platform_stub(_: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(platform_stub()))
}

fn a_calc_ring_size(c: &mut Cpu) {
    adapt(c, e_calc_ring_size)
}

fn e_calc_ring_size(_: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(calc_ring_size(a.w(0))))
}

fn a_calc_slot_mem_size(c: &mut Cpu) {
    adapt(c, e_calc_slot_mem_size)
}

fn e_calc_slot_mem_size(_: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(calc_slot_mem_size(a.w(0))))
}

fn a_alloc_slot(c: &mut Cpu) {
    adapt(c, e_alloc_slot)
}

/// The guest form takes the callbacks as function addresses and the client as the stream
/// record's address. Only `SNDSTRMI_create` calls it, and that is typed: a register-level
/// caller would hand a record pointer the typed state has no id for, so it halts.
fn e_alloc_slot(_: &mut Cpu, a: &Args) -> Done {
    panic!(
        "SND streams: SNDPKTPLAY_create (0x3c6620) called from guest code \
         (release {:#x}, frames {:#x}, client {:#x}): the client must be a stream id",
        a.w(0),
        a.w(1),
        a.w(2)
    )
}

fn a_free_slot(c: &mut Cpu) {
    adapt(c, e_free_slot)
}

fn e_free_slot(c: &mut Cpu, a: &Args) -> Done {
    free_slot(c, a.w(0));
    Ok(Out::word(0))
}

fn a_get_free_blocks(c: &mut Cpu) {
    adapt(c, e_get_free_blocks)
}

fn e_get_free_blocks(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_free_blocks(c, a.w(0)) as u32))
}

fn a_get_buffered_bytes(c: &mut Cpu) {
    adapt(c, e_get_buffered_bytes)
}

fn e_get_buffered_bytes(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_buffered_bytes(c, a.w(0))))
}

fn a_push_block(c: &mut Cpu) {
    adapt(c, e_push_block)
}

fn e_push_block(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(push_block_from(c, a.w(0), a.w(1))))
}

fn a_pop_block(c: &mut Cpu) {
    adapt(c, e_pop_block)
}

fn e_pop_block(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(pop_block_into(c, a.w(0), a.w(1), a.w(2), a.w(3))))
}

fn a_release_bytes(c: &mut Cpu) {
    adapt(c, e_release_bytes)
}

fn e_release_bytes(c: &mut Cpu, a: &Args) -> Done {
    release_bytes(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_run_callbacks(c: &mut Cpu) {
    adapt(c, e_run_callbacks)
}

fn e_run_callbacks(c: &mut Cpu, _: &Args) -> Done {
    run_callbacks(c)?;
    Ok(Out::VOID)
}

fn a_start_channel(c: &mut Cpu) {
    adapt(c, e_start_channel)
}

/// The guest form reads the three records from guest memory (a register-level caller's).
fn e_start_channel(c: &mut Cpu, a: &Args) -> Done {
    let format = SampleFormat::read(c, a.w(1));
    let attr = SampleAttr::read(c, a.w(2));
    let opts = PlayOpts::read(c, a.w(3));
    Ok(Out::word(
        start_channel(c, a.w(0), format, &attr, &opts)? as u32
    ))
}

fn a_stop_slot(c: &mut Cpu) {
    adapt(c, e_stop_slot)
}

fn e_stop_slot(c: &mut Cpu, a: &Args) -> Done {
    stop_slot(c, a.w(0))?;
    Ok(Out::word(0))
}

fn a_find_by_channel(c: &mut Cpu) {
    adapt(c, e_find_by_channel)
}

fn e_find_by_channel(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(find_by_channel(c, a.w(0))?))
}

// --- Direct calls. -----------------------------------------------------------------------------

/// SNDSTRM_PopBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pop_block(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6de0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pop_block)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = pop_block_into(c, x0, x1, x2, x3);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_ReleaseBytes called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_release_bytes(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7010;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_release_bytes)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        release_bytes(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_FindByChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_by_channel(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_by_channel)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = find_by_channel(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_GetBufferedBytes called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_buffered_bytes(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6c98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_buffered_bytes)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = get_buffered_bytes(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_RunCallbacks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_run_callbacks(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7080;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_run_callbacks)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = run_callbacks(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003c_6ce0,
        a_stop_slot_unsupported,
        "SNDSTRM_StopSlotUnsupported",
    ),
    (0x003c_6de0, a_pop_block, "SNDSTRM_PopBlock"),
    (0x003c_7010, a_release_bytes, "SNDSTRM_ReleaseBytes"),
    (0x003c_7080, a_run_callbacks, "SNDSTRM_RunCallbacks"),
    (0x003c_6ab8, a_push_block, "SNDSTRM_PushBlock"),
    (0x003c_6c28, a_get_free_blocks, "SNDSTRM_GetFreeBlocks"),
    (
        0x003c_6c98,
        a_get_buffered_bytes,
        "SNDSTRM_GetBufferedBytes",
    ),
    (0x003c_6760, a_start_channel, "SNDSTRM_StartChannel"),
    (0x003c_6ce8, a_stop_slot, "SNDSTRM_StopSlot"),
    (0x003c_e378, a_find_by_channel, "SNDSTRM_FindByChannel"),
    (0x003c_65e0, a_calc_ring_size, "SNDSTRM_CalcRingSize"),
    (0x003c_65f0, a_calc_slot_mem_size, "SNDSTRM_CalcSlotMemSize"),
    (0x003c_6620, a_alloc_slot, "SNDSTRM_AllocSlot"),
    (0x003c_6da0, a_free_slot, "SNDSTRM_FreeSlot"),
    (
        0x003c_e198,
        a_platform_stub,
        "SNDSTRM_SlotMemStub_ReturnZero",
    ),
    (
        0x003c_e1a0,
        a_platform_stub,
        "SNDSTRM_AllocSlotStub_ReturnZero",
    ),
    (
        0x003c_e1a8,
        a_platform_stub,
        "SNDSTRM_FreeSlotStub_ReturnZero",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Open packet slot `slot` with `max` entries and a format of `channels` channels, client 3.
    fn open(c: &mut Cpu, slot: usize, max: i16, channels: u8) {
        let s = streams(c);
        s.grow(slot + 1);
        let mut q = PacketChan::new(
            max,
            0x0020_0000,
            PacketCallback::StreamRelease,
            PacketCallback::StreamFrames,
            3,
        );
        q.format.channels = channels;
        s.packets[slot] = Some(q);
    }

    fn packet(frames: u32, continuation: bool, base: u32) -> Packet {
        Packet {
            frames,
            continuation,
            samples: [base, base + 0x100, base + 0x200, 0, 0, 0],
        }
    }

    #[test]
    fn sizes_are_the_ring_and_the_spare_entry() {
        assert_eq!(calc_ring_size(300), 300 * 32 + 0x9c);
        assert_eq!(calc_ring_size(150), 0x135c);
        assert_eq!(calc_slot_mem_size(300), 0x261c);
        assert_eq!(platform_stub(), 0);
        assert_eq!(stop_slot_unsupported() as i32, -15);
    }

    #[test]
    fn a_submitted_packet_is_taken_by_each_channel_then_released() {
        let mut c = Cpu::detached();
        open(&mut c, 1, 4, 2);
        assert_eq!(get_free_blocks(&mut c, 1), 3);
        assert_eq!(push_block(&mut c, 1, &packet(0x40, false, 0x1000)), 0);
        assert_eq!(push_block(&mut c, 1, &packet(0x20, true, 0x2000)), 1);
        assert_eq!(get_free_blocks(&mut c, 1), 1);
        assert_eq!(get_buffered_bytes(&mut c, 1), 0x60);
        {
            let q = streams(&mut c).packet(1).expect("open").clone();
            assert_eq!((q.submit, q.last_packet, q.total_frames), (2, 2, 0x60));
            assert_eq!(q.outstanding[..2], [2, 2]);
            assert_eq!(q.entries[1].handle, 1);
            assert_eq!(q.entries[1].word(), 0x8000_0020);
            assert_eq!(q.entries[1].samples[1], 0x2100);
            // Only the format's channels are copied.
            assert_eq!(q.entries[1].samples[2], 0);
        }

        // Channel 0 takes the first packet: channel 1 has not, so the frames stay queued.
        let b = pop_block(&mut c, 1, 0).expect("pending");
        assert_eq!(
            b,
            Block {
                samples: 0x1000,
                frames: 0x40,
                continuation: false
            }
        );
        assert_eq!(b.flag_word(), 0);
        let q = streams(&mut c).packet(1).expect("open").clone();
        assert_eq!(
            (q.master_current, q.total_frames, q.outstanding_frames),
            (0, 0x60, 0)
        );
        // Channel 1 takes it too: every channel has, the frames move to the voices.
        let b = pop_block(&mut c, 1, 1).expect("pending");
        assert_eq!(b.samples, 0x1100);
        let q = streams(&mut c).packet(1).expect("open").clone();
        assert_eq!(
            (q.master_current, q.total_frames, q.outstanding_frames),
            (1, 0x20, 0x40)
        );
        assert!(streams(&mut c).events.is_empty());
        assert_eq!(get_buffered_bytes(&mut c, 1), 0x60);

        // The next take releases the first entry (a release event with its first sample).
        let b = pop_block(&mut c, 1, 0).expect("pending");
        assert_eq!(
            (b.samples, b.frames, b.flag_word()),
            (0x2000, 0x20, u32::MAX)
        );
        assert_eq!(
            streams(&mut c).events,
            vec![PacketEvent {
                kind: PacketEventKind::Release,
                chan: 1,
                value: 0x1000
            }]
        );
        let q = streams(&mut c).packet(1).expect("open").clone();
        assert_eq!((q.release, q.master_release), (1, 1));
        assert_eq!(q.outstanding[..2], [0, 1]);
        // Channel 0 has nothing left: no block, and no second release yet.
        assert_eq!(pop_block(&mut c, 1, 0), None);
        assert_eq!(streams(&mut c).events.len(), 1);
    }

    #[test]
    fn the_indices_wrap_and_a_full_ring_refuses() {
        let mut c = Cpu::detached();
        open(&mut c, 0, 3, 1);
        assert_eq!(push_block(&mut c, 0, &packet(1, false, 0x10)), 0);
        assert_eq!(push_block(&mut c, 0, &packet(2, false, 0x20)), 1);
        // Two outstanding of three: `maxpackets - 1` reached.
        assert_eq!(push_block(&mut c, 0, &packet(3, false, 0x30)), ERR_FULL);
        assert_eq!(get_free_blocks(&mut c, 0), 0);
        assert!(pop_block(&mut c, 0, 0).is_some());
        assert_eq!(push_block(&mut c, 0, &packet(3, false, 0x30)), 2);
        assert_eq!(streams(&mut c).packet(0).expect("open").submit, 0);
        assert!(pop_block(&mut c, 0, 0).is_some());
        let b = pop_block(&mut c, 0, 0).expect("third");
        assert_eq!(b.samples, 0x30);
        assert_eq!(streams(&mut c).packet(0).expect("open").play[0], 0);
    }

    #[test]
    fn a_zero_sample_address_comes_back_as_minus_one_and_bit_30_is_a_sign() {
        let mut c = Cpu::detached();
        open(&mut c, 0, 4, 1);
        let p = Packet {
            frames: 0x4000_0001,
            continuation: false,
            samples: [0; 6],
        };
        push_block(&mut c, 0, &p);
        let b = pop_block(&mut c, 0, 0).expect("pending");
        assert_eq!(b.samples, u32::MAX);
        assert_eq!(b.frames, -0x3fff_ffff);
        // The guest form writes the two words only when a block was taken.
        const OUT: u32 = 0x0010_0000;
        c.bus.write32(OUT, 0x1234);
        c.bus.write32(OUT + 4, 0x5678);
        assert_eq!(pop_block_into(&mut c, 0, 0, OUT, OUT + 4), 0);
        assert_eq!((c.bus.read32(OUT), c.bus.read32(OUT + 4)), (0x1234, 0x5678));
        let p = Packet {
            frames: 9,
            continuation: true,
            samples: [0x80, 0, 0, 0, 0, 0],
        };
        push_block(&mut c, 0, &p);
        assert_eq!(pop_block_into(&mut c, 0, 0, OUT, OUT + 4), 0x80);
        assert_eq!((c.bus.read32(OUT), c.bus.read32(OUT + 4)), (9, u32::MAX));
    }

    #[test]
    fn the_guest_packet_is_read_for_the_formats_channels() {
        let mut c = Cpu::detached();
        open(&mut c, 2, 8, 2);
        const BLOCK: u32 = 0x0010_0000;
        c.bus.write32(BLOCK + 4, 0x8000_0010);
        c.bus.write32(BLOCK + 0xc, 0x3000);
        c.bus.write32(BLOCK + 0x10, 0x3100);
        c.bus.write32(BLOCK + 0x14, 0x3200);
        assert_eq!(push_block_from(&mut c, 2, BLOCK), 0);
        let e = streams(&mut c).packet(2).expect("open").entries[0];
        assert_eq!((e.frames, e.continuation), (0x10, true));
        assert_eq!(e.samples, [0x3000, 0x3100, 0, 0, 0, 0]);
    }

    #[test]
    fn only_the_master_channel_releases_frames() {
        let mut c = Cpu::detached();
        open(&mut c, 0, 4, 2);
        {
            let q = streams(&mut c).packet_mut(0).expect("open");
            q.master_chan = 1;
            q.outstanding_frames = 100;
        }
        release_bytes(&mut c, 0, 0, 30);
        assert!(streams(&mut c).events.is_empty());
        release_bytes(&mut c, 0, 1, 30);
        assert_eq!(
            streams(&mut c).packet(0).expect("open").outstanding_frames,
            70
        );
        assert_eq!(
            streams(&mut c).events,
            vec![PacketEvent {
                kind: PacketEventKind::Frames,
                chan: 0,
                value: 30
            }]
        );
        // A master channel byte of -1 never matches a reader in 0..6, but matches -1.
        streams(&mut c).packet_mut(0).expect("open").master_chan = -1;
        release_bytes(&mut c, 0, u32::MAX, 5);
        assert_eq!(
            streams(&mut c).packet(0).expect("open").outstanding_frames,
            65
        );
    }

    #[test]
    fn freeing_a_slot_closes_it_and_no_events_is_a_no_op() {
        let mut c = Cpu::detached();
        open(&mut c, 3, 4, 1);
        free_slot(&mut c, 3);
        assert!(streams(&mut c).packet(3).is_none());
        free_slot(&mut c, 40);
        run_callbacks(&mut c).expect("nothing to deliver");
        assert!(streams(&mut c).events.is_empty());
    }

    #[test]
    #[should_panic(expected = "whose callbacks are")]
    fn an_event_on_the_wrong_callback_halts() {
        let mut c = Cpu::detached();
        open(&mut c, 0, 4, 1);
        streams(&mut c).packet_mut(0).expect("open").on_frames = PacketCallback::StreamRelease;
        streams(&mut c).post(PacketEvent {
            kind: PacketEventKind::Frames,
            chan: 0,
            value: 1,
        });
        let _ = run_callbacks(&mut c);
    }

    #[test]
    #[should_panic(expected = "not open")]
    fn a_closed_slot_halts() {
        let mut c = Cpu::detached();
        get_buffered_bytes(&mut c, 5);
    }
}
