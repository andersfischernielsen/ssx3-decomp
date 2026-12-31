//! Feeding a stream (`docs/porting/sound-native.md`, "The streams"): the service pass the SND
//! driver runs for every open stream (`SNDSTRMI_service`), the chunk parsers it hands each
//! stream file chunk to (`SNDSTRMI_parsechunk`, `SNDSTRMI_parseheader`, `SNDSTRMI_parsedata`),
//! the voice start (`SNDSTRMI_startstream`), the two packet player callbacks
//! (`SNDSTRMI_framescallback`, `SNDSTRMI_releasecallback`), the data rate of a format
//! (`SNDSTRMI_calcdatarate`) and a typed core of `SND_ParseStreamHeader`.
//!
//! The stream records, their requests and the packet player are [`SndStreams`] (`streams(c)`):
//! a stream is its id (the slot of `sndss[]`), a request its index into
//! [`StreamChannel::requests`], a packet channel its slot. Calls inside the streams area are
//! plain Rust ([`super::packets`], [`super::channels`]).
//!
//! The stream file ring: the chunks are guest addresses (positions), their bytes are read and
//! written through [`crate::ea_stream::ring`] (the typed ring of a stream file sound created,
//! guest memory for any other ring and for bank data parsed by the same header parser),
//! including ParseData's two ring writes (the chunk address in the word before the first
//! channel's samples, the request handle in the chunk's first word: `SNDSTRMI_releasecallback`
//! finds the chunk and its stream through them).
//!
//! What stays guest memory: the `STREAM_*` functions (`STREAM_get`, `STREAM_release`, called by
//! address), the SND heap blocks behind `ptsdata` (allocated and filled by the header parser
//! through `SND_MemAlloc` / `SND_MemCopy`; a payload in an owned ring is copied with
//! [`ring::copy`] instead of `SND_MemCopy`), the user-data message
//! to the driver's event callbacks (lent guest memory, `gcall`), and the `SND_Lock` /
//! `SND_Unlock` calls by address (as the rest of SND makes them).
//!
//! Not reproduced on purpose:
//! - the guest frames of the old bodies (ParseData's lent `SNDPACKET`, ParseHeader's lent
//!   descriptor) and the `memcmp` calls of ParseHeader (record `!=` compares the same bytes);
//! - `SND_ParseStreamHeader`'s guest calls that only filled its own guest outputs (`memset`,
//!   `SND_InitPatchParams`, `SND_ParseNextTag`, `SND_ParsePtHeader`): the typed core builds the
//!   records as values; the tag reader starts with zero value / payload / length words where the
//!   old lent record held stale stack bytes (only a first tag with a payload of 5 bytes or more
//!   that is read as a value would see the difference);
//! - the old bodies' reads and writes through a null request (a frames event with no queued
//!   request, a header or data chunk with no request to parse into, a stream record that is not
//!   open): they halt with a message;
//! - a fifth user data tag in one header (the old parsers wrote it over `userdatasize[0]` and
//!   past the record): it halts;
//! - a stream filter definition (`filter[0]`): nothing in the game sets one (`SNDSTRMI_create`
//!   clears it), so `SNDSTRMI_startstream` halts instead of lending a guest copy to
//!   `SND_ApplyChannelParams`.

use super::state::{
    Packet, PlayState, SampleAttr, SampleFormat, StreamChannel, StreamRequest, slot_count, streams,
};
use crate::call::{Unwound, gcall};
use crate::ea_stream::ring;
use crate::snd::state::snd;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `SND_Lock` / `SND_Unlock`.
const LOCK: u32 = 0x003b_58a0;
const UNLOCK: u32 = 0x003b_58d8;
/// `STREAM_get(tap)`: the next chunk of a stream file tap (a ring address), or 0.
const STREAM_GET: u32 = 0x003e_12e0;
/// `STREAM_release(tap, chunk)`: give a chunk back to its stream file.
const STREAM_RELEASE: u32 = 0x003e_13e8;

// --- The chunks in the ring. -----------------------------------------------------------------

/// `SCDl` (sample data) and `SCHl` (stream header), the chunk's first word.
const TAG_DATA: u32 = 0x6c44_4353;
const TAG_HEADER: u32 = 0x6c48_4353;
/// A data chunk: the frame count (`+8`), the per-channel sample offsets (from `+0xc`, relative
/// to the end of the offset table).
const CH_FRAMES: u32 = 0x08;
const CH_OFFSETS: u32 = 0x0c;

/// Chunks taken per service pass when the stream is not playing.
const CHUNKS_PER_PASS: i32 = 8;
/// Rounds of `SNDSTRMI_framescallback` before the head request is retired unconditionally.
const CONSUME_ROUNDS: u32 = 200;
/// The user data entries a sample's attributes hold (`puserdata[4]`).
const MAX_USER_DATA: usize = 4;

// --- Helpers. --------------------------------------------------------------------------------

/// A halt: the machine stops with a message; the caller returns at once.
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Unwound
}

/// A ring byte (or a byte of bank data parsed by the same code).
fn rd8(c: &mut Cpu, a: u32) -> u32 {
    u32::from(ring::read8(c, a))
}

/// A ring word (or a word of bank data), at `a` rounded down to a word as `lw` read it.
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    ring::read32(c, a & !3)
}

/// Store the ring word `v` at `a` rounded down to a word, as `sw` stored it.
fn ring_wr32(c: &mut Cpu, a: u32, v: u32) {
    ring::write32(c, a & !3, v);
}

/// A word of guest memory that is never a ring (the lent message, the caller's out-structs).
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Store `bytes` at `at` a byte at a time (any alignment).
fn write_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
    for (i, b) in bytes.iter().enumerate() {
        c.sb(at.wrapping_add(i as u32), u64::from(*b));
    }
}

/// Stream `id`'s tap handle (`streamhandle`); halts when the stream is not open (the old body
/// read it through the null record).
fn tap_of(c: &mut Cpu, id: usize, who: &str) -> R<u32> {
    let tap = streams(c).channel(id).map(|ch| ch.tap);
    match tap {
        Some(tap) => Ok(tap),
        None => Err(halt(c, &format!("{who}: stream {id} is not open"))),
    }
}

/// Stream `id`'s packet slot (`packetinstancehandle`); halts when the stream is not open or has
/// no slot (an open stream always has one: `SNDSTRMI_create` gives up without).
fn packet_of(c: &mut Cpu, id: usize, who: &str) -> R<u32> {
    let slot = streams(c).channel(id).and_then(StreamChannel::packet_slot);
    match slot {
        Some(slot) => Ok(slot as u32),
        None => Err(halt(c, &format!("{who}: stream {id} has no packet slot"))),
    }
}

/// The stream whose old record address (`sndss[id]`, the block) is `rec`: what a guest caller
/// that still holds a record pointer means. Halts for an address no open stream has.
fn stream_of_record(c: &mut Cpu, rec: u32, who: &str) -> R<usize> {
    let found = streams(c)
        .channels
        .iter()
        .position(|ch| ch.as_ref().is_some_and(|ch| ch.record_addr() == rec));
    match found {
        Some(id) => Ok(id),
        None => Err(halt(
            c,
            &format!("{who}: {rec:#x} is not the record of an open stream"),
        )),
    }
}

/// `f` on request `req` of stream `id`; halts when the stream is no longer open.
fn with_request<T>(
    c: &mut Cpu,
    id: usize,
    req: usize,
    who: &str,
    f: impl FnOnce(&mut StreamRequest) -> T,
) -> R<T> {
    match streams(c).channel_mut(id) {
        Some(ch) => Ok(f(&mut ch.requests[req])),
        None => Err(halt(c, &format!("{who}: stream {id} closed under it"))),
    }
}

/// `f` on stream `id`; halts when the stream is not open.
fn with_stream<T>(
    c: &mut Cpu,
    id: usize,
    who: &str,
    f: impl FnOnce(&mut StreamChannel) -> T,
) -> R<T> {
    match streams(c).channel_mut(id) {
        Some(ch) => Ok(f(ch)),
        None => Err(halt(c, &format!("{who}: stream {id} is not open"))),
    }
}

// --- The data rate. --------------------------------------------------------------------------

/// `int SNDSTRMI_calcdatarate(SNDSAMPLEFORMAT* sf)` (0x3b6948, `SNDSTRM_CalcDataRate`): the
/// bytes per second a format consumes: `rate * channels * k >> 8` with `k` the codec's bytes per
/// 256 samples (5: 0x92, 10: 0x88, 4: 0x33, 22: 0x66, 8: 0x200, anything else 0); codecs 16 and
/// 23 return `channels * 8`. The products wrap at 32 bits, the shift is arithmetic.
pub fn calc_data_rate(f: &SampleFormat) -> u32 {
    let rate = u32::from(f.sample_rate);
    let channels = u32::from(f.channels);
    let per_256: u32 = match f.sample_rep {
        5 => 0x92,
        10 => 0x88,
        4 => 0x33,
        0x16 => 0x66,
        8 => 0x200,
        0x10 | 0x17 => return channels << 3,
        _ => 0,
    };
    (rate.wrapping_mul(channels).wrapping_mul(per_256) as i32 >> 8) as u32
}

// --- The packet player's callbacks. ----------------------------------------------------------

/// `void SNDSTRMI_releasecallback(void* samples, void* client)` (0x3b6ad8,
/// `SNDSTRM_ReleaseChunkCallback`): a packet entry was released; `data` is its `psamples[0]`.
/// The chunk's address sits in the ring word before the samples and the chunk's first byte is
/// its stream (ParseData wrote both); the chunk goes back to that stream's file
/// (`STREAM_release`). The client (`stream`) is not used, as in the C++: the stream comes from
/// the chunk.
pub fn release_callback(c: &mut Cpu, data: u32, _stream: usize) -> R<()> {
    release_chunk(c, data)
}

/// The body of [`release_callback`].
fn release_chunk(c: &mut Cpu, data: u32) -> R<()> {
    let chunk = rd32(c, data.wrapping_sub(4));
    let id = rd8(c, chunk) as usize;
    let tap = tap_of(c, id, "SNDSTRMI_releasecallback")?;
    gcall(c, STREAM_RELEASE, [tap, chunk])?;
    Ok(())
}

/// `void SNDSTRMI_framescallback(int chan, unsigned n, SNDSTREAMCHANNEL* stream)` (0x3b6b10,
/// `SNDSTRM_ConsumeCallback`): `n` frames of stream `stream` were played. The head request
/// advances by at most what it has outstanding (the rest carries over to the next head) and is
/// retired (`SNDSTRMI_removerequest`) once its position reaches its total. After 200 rounds the
/// head is retired unconditionally. The packet slot (`_slot`) is not used, as in the C++.
pub fn frames_callback(c: &mut Cpu, _slot: u32, n: u32, stream: usize) -> R<()> {
    const WHO: &str = "SNDSTRMI_framescallback";
    let mut n = n;
    let mut rounds = 0u32;
    loop {
        rounds += 1;
        let head = streams(c)
            .channel(stream)
            .and_then(|ch| ch.allocated.front().copied());
        let Some(req) = head else {
            return Err(halt(
                c,
                &format!(
                    "{WHO}: stream {stream} has no queued request (the C++ reads through null)"
                ),
            ));
        };
        if rounds > CONSUME_ROUNDS {
            let handle = with_request(c, stream, req, WHO, |rq| rq.handle)?;
            super::channels::retire_request(c, handle);
            return Ok(());
        }
        let (carry, done, handle) = with_request(c, stream, req, WHO, |rq| {
            let mut carry = 0;
            if rq.outstanding < n {
                carry = n - rq.outstanding;
                n -= carry;
            }
            rq.current = rq.current.wrapping_add(n);
            rq.outstanding = rq.outstanding.wrapping_sub(n);
            (carry, rq.current >= rq.total, rq.handle)
        })?;
        if done {
            super::channels::retire_request(c, handle);
        }
        if carry == 0 {
            return Ok(());
        }
        n = carry;
    }
}

// --- The service pass. -----------------------------------------------------------------------

/// A stream with a pending format switch ran dry: the next format and attributes become the
/// current ones (`cursf = newsf`, `cursa = newsa`), the next attributes' `ptsdata[0]` is
/// cleared, the packet player is stopped (`SNDPKTPLAY_stop`) and the voice started again
/// (`SNDSTRMI_startstream`).
fn restart_stream(c: &mut Cpu, id: usize) -> R<()> {
    const WHO: &str = "SNDSTRMI_service";
    with_stream(c, id, WHO, |ch| {
        ch.cur_format = ch.new_format;
        ch.cur_attr = ch.new_attr;
        ch.new_attr.ts_data[0] = 0;
    })?;
    let slot = packet_of(c, id, WHO)?;
    super::packets::stop_slot(c, slot)?;
    start_playback(c, id)?;
    Ok(())
}

/// One stream of [`service`]: nothing for a stream that is not open or has no queued request.
fn service_stream(c: &mut Cpu, id: usize) -> R<()> {
    const WHO: &str = "SNDSTRMI_service";
    let state = match streams(c).channel(id) {
        Some(ch) if !ch.allocated.is_empty() => ch.state,
        _ => return Ok(()),
    };
    if state == PlayState::SwitchPending {
        // A format switch is pending: wait for the packet player to run dry.
        let slot = packet_of(c, id, WHO)?;
        let frames = super::packets::get_buffered_bytes(c, slot);
        if (frames as i32) > 0 {
            return Ok(());
        }
        restart_stream(c, id)?;
    }
    if super::channels::is_prebuffering(c, id)? {
        return Ok(());
    }
    let mut chunks = CHUNKS_PER_PASS;
    let playing = with_stream(c, id, WHO, |ch| ch.state == PlayState::Playing)?;
    if playing {
        let slot = packet_of(c, id, WHO)?;
        chunks = super::packets::get_free_blocks(c, slot);
        if chunks <= 0 {
            return Ok(());
        }
    }
    // A missing chunk keeps the last chunk's answer (none yet: stop).
    let mut read_more = false;
    loop {
        chunks = chunks.wrapping_sub(1);
        let tap = tap_of(c, id, WHO)?;
        let chunk = gcall(c, STREAM_GET, [tap])?;
        if chunk != 0 {
            read_more = handle_chunk(c, id, chunk)? != 0;
        }
        if !read_more || chunks <= 0 {
            return Ok(());
        }
    }
}

/// `void SNDSTRMI_service(void)` (0x3b71d8, `SNDSTRM_Service`, the SND driver's service
/// callback): under the sound lock, for each stream with queued requests: a stream with a
/// pending format switch waits until the packet player has no frames left, then takes the next
/// format, stops and restarts the voice; then, unless it is still held
/// (`SNDSTRMI_isheld`), it is fed chunks from its stream file: as many as the packet player has
/// free entries when playing, else up to 8, until a chunk answers "stop" (a header) or, before
/// any chunk was parsed, the file has none.
pub fn service(c: &mut Cpu) -> R<()> {
    gcall(c, LOCK, NO_ARGS)?;
    let mut id = 0usize;
    while id < slot_count(c) {
        service_stream(c, id)?;
        id += 1;
    }
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(())
}

// --- The chunk parsers. ----------------------------------------------------------------------

/// `int SNDSTRMI_parsechunk(int slot, int* chunk)` (0x3b7080, `SNDSTRM_HandleChunk`): dispatch
/// a chunk of stream `id` by its tag: `SCDl` data goes to [`parse_data`] (returns 1), an `SCHl`
/// header to [`parse_header`] (returns 0), anything else back to the stream's file (returns 1).
pub fn handle_chunk(c: &mut Cpu, id: usize, chunk: u32) -> R<u32> {
    let tag = rd32(c, chunk);
    if tag == TAG_DATA {
        parse_data(c, id, chunk)?;
        Ok(1)
    } else if tag == TAG_HEADER {
        parse_header(c, id, chunk)?;
        Ok(0)
    } else {
        let tap = tap_of(c, id, "SNDSTRMI_parsechunk")?;
        gcall(c, STREAM_RELEASE, [tap, chunk])?;
        Ok(1)
    }
}

/// `void SNDSTRMI_parsedata(SNDSTREAMCHANNEL* s, int* chunk)` (0x3b6ea8, `SNDSTRM_ParseData`):
/// turn an `SCDl` chunk of stream `id` into a packet: the frame count (the chunk's `+8`, low 31
/// bits) and each channel's sample address (`chunk + 0xc + 4 * channels + offset[i]`), the
/// chunk fields byte-swapped when the parsing request is big-endian. An empty chunk goes back to
/// the file (`STREAM_release`). Otherwise the chunk's address is written into the ring word
/// before the first channel's samples and the request's handle into the chunk's first word
/// (both read back by [`release_callback`]), the request's outstanding frames grow by the
/// count, the packet (with the request's continuation bit) is submitted
/// (`SNDPKTPLAY_submit`) and the request is marked continued.
pub fn parse_data(c: &mut Cpu, id: usize, chunk: u32) -> R<()> {
    const WHO: &str = "SNDSTRMI_parsedata";
    let found = streams(c).channel(id).map(|ch| {
        (
            ch.parsing.map(|r| (r, ch.requests[r])),
            ch.cur_format.channels,
            ch.tap,
        )
    });
    let (req, rq, channels, tap) = match found {
        Some((Some((req, rq)), channels, tap)) => (req, rq, u32::from(channels), tap),
        Some((None, ..)) => {
            return Err(halt(
                c,
                &format!(
                    "{WHO}: stream {id} has no request to parse into (the C++ reads through null)"
                ),
            ));
        }
        None => return Err(halt(c, &format!("{WHO}: stream {id} is not open"))),
    };
    if channels > 6 {
        return Err(halt(
            c,
            &format!("{WHO}: stream {id} has {channels} channels (a packet holds six)"),
        ));
    }
    let fix = |v: u32| if rq.big_endian { v.swap_bytes() } else { v };
    // The frame count and the offset table, one read of the ring (word-aligned as the old
    // `lw`s read each field).
    let mut fields = [0u8; 4 + 4 * 6];
    let fields = &mut fields[..4 + 4 * channels as usize];
    ring::read_bytes(c, chunk.wrapping_add(CH_FRAMES) & !3, fields);
    let word = |i: usize| {
        u32::from_le_bytes([
            fields[4 * i],
            fields[4 * i + 1],
            fields[4 * i + 2],
            fields[4 * i + 3],
        ])
    };
    let count = fix(word(0)) & 0x7fff_ffff;
    let offsets = chunk.wrapping_add(CH_OFFSETS);
    let data = offsets.wrapping_add(channels << 2);
    let mut samples = [0u32; 6];
    for (i, s) in samples.iter_mut().enumerate().take(channels as usize) {
        *s = data.wrapping_add(fix(word(1 + i)));
    }
    if count == 0 {
        gcall(c, STREAM_RELEASE, [tap, chunk])?;
        return Ok(());
    }
    // The ring words: the chunk before the first channel's samples, the handle in the chunk.
    if channels != 0 {
        ring_wr32(c, samples[0].wrapping_sub(4), chunk);
    }
    ring_wr32(c, chunk, rq.handle);
    let continuation = with_request(c, id, req, WHO, |rq| {
        rq.outstanding = rq.outstanding.wrapping_add(count);
        rq.continuation
    })?;
    let packet = Packet {
        frames: count,
        continuation,
        samples,
    };
    let slot = packet_of(c, id, WHO)?;
    super::packets::push_block(c, slot, &packet);
    with_request(c, id, req, WHO, |rq| rq.continuation = true)?;
    Ok(())
}

/// `int SNDSTRMI_parseheader(int slot, int* chunk)` (0x3b6bd0, `SNDSTRM_ParseHeader`): an `SCHl`
/// chunk of stream `id` starts its next request (the one after the parsing request, or the
/// first queued when none is parsing). The header (`chunk + 8`, [`parse_stream_header_value`])
/// becomes the stream's next format and attributes and the request's frame total and byte
/// order; the request is no longer continued. Each pending user data entry is reported to the
/// driver's event callbacks (a lent message `{3, data, size, _, request handle}`) and cleared.
/// The chunk goes back to the file, the request gets its data rate. When the format or the
/// attributes changed (or the new attributes bring time-stretch data): a stream with a current
/// format is put in state 2 (switch pending, [`service`] restarts it once it ran dry) and the
/// function returns; otherwise the new format becomes the current one. A stream not playing is
/// then started ([`start_playback`]). Returns 0.
pub fn parse_header(c: &mut Cpu, id: usize, chunk: u32) -> R<u32> {
    const WHO: &str = "SNDSTRMI_parseheader";
    // The request after the parsing one (`parsingrequest->next`), else the queue's head.
    let next = with_stream(c, id, WHO, |ch| {
        let req = match ch.parsing {
            Some(p) => match ch.allocated.iter().position(|&r| r == p) {
                Some(at) => Ok(ch.allocated.get(at + 1).copied()),
                None => Err(p),
            },
            None => Ok(ch.allocated.front().copied()),
        };
        if let Ok(req) = req {
            ch.parsing = req;
        }
        req
    })?;
    let req = match next {
        Ok(Some(req)) => req,
        Ok(None) => {
            return Err(halt(
                c,
                &format!(
                    "{WHO}: stream {id} has no request for a header (the C++ writes through null)"
                ),
            ));
        }
        Err(p) => {
            return Err(halt(
                c,
                &format!("{WHO}: stream {id}'s parsing request {p} is not queued"),
            ));
        }
    };
    let h = parse_stream_header_value(c, 0, chunk.wrapping_add(8))?;
    with_stream(c, id, WHO, |ch| {
        ch.new_format = h.format;
        ch.new_attr = h.attr;
        let rq = &mut ch.requests[req];
        rq.big_endian = h.generic;
        rq.continuation = false;
        rq.total = h.frames;
    })?;
    // Pending user data entries go to the driver's event callbacks.
    lend(c, 0x20, |c, msg| -> R<()> {
        let mut i = 0usize;
        loop {
            let entry = with_stream(c, id, WHO, |ch| {
                if i >= MAX_USER_DATA || ch.new_attr.user_data[i] == 0 {
                    return None;
                }
                let data = ch.new_attr.user_data[i];
                let size = ch.new_attr.user_data_size[i];
                ch.new_attr.user_data[i] = 0;
                ch.new_attr.user_data_size[i] = 0;
                Some((data, size, ch.requests[req].handle))
            })?;
            let Some((data, size, handle)) = entry else {
                return Ok(());
            };
            wr32(c, msg, 3);
            wr32(c, msg.wrapping_add(4), data);
            wr32(c, msg.wrapping_add(8), size);
            wr32(c, msg.wrapping_add(0x10), handle);
            if snd(c).driver.event_callback_count > 0 {
                let mut j = 0usize;
                loop {
                    let f = snd(c).driver.event_callbacks[j];
                    j += 1;
                    gcall(c, f, [msg])?;
                    let count = snd(c).driver.event_callback_count as i32;
                    if (j as i32) >= count {
                        break;
                    }
                }
            }
            i += 1;
        }
    })?;
    let tap = tap_of(c, id, WHO)?;
    gcall(c, STREAM_RELEASE, [tap, chunk])?;
    let switch = with_stream(c, id, WHO, |ch| {
        ch.requests[req].rate = calc_data_rate(&ch.new_format);
        let changed = ch.cur_format != ch.new_format
            || ch.cur_attr != ch.new_attr
            || ch.new_attr.ts_data[0] != 0;
        if changed {
            if ch.cur_format.sample_rate != 0 {
                ch.state = PlayState::SwitchPending;
                return true;
            }
            ch.cur_format = ch.new_format;
            ch.cur_attr = ch.new_attr;
            ch.new_attr.ts_data[0] = 0;
        }
        false
    })?;
    if switch {
        return Ok(0);
    }
    let playing = with_stream(c, id, WHO, |ch| ch.state == PlayState::Playing)?;
    if !playing {
        start_playback(c, id)?;
        with_stream(c, id, WHO, |ch| ch.state = PlayState::Playing)?;
    }
    Ok(0)
}

/// `void SNDSTRMI_startstream(SNDSTREAMCHANNEL* s)` (0x3b68b8, `SNDSTRM_StartPlayback`): start
/// the packet player of stream `id` on its current format, attributes and play options
/// (`SNDPKTPLAY_start`; the result is the stream's voice handle) and mark the stream playing.
/// The C++ then adds `filter[0]` when its function is set (`SNDCTRL_filteradd`); nothing in the
/// game sets one, so a set filter halts. Returns 1 (what the old body left in `v0`).
pub fn start_playback(c: &mut Cpu, id: usize) -> R<u32> {
    const WHO: &str = "SNDSTRMI_startstream";
    let slot = packet_of(c, id, WHO)?;
    let (format, attr, opts) = with_stream(c, id, WHO, |ch| (ch.cur_format, ch.cur_attr, ch.opts))?;
    let voice = super::packets::start_channel(c, slot, format, &attr, &opts)?;
    let filter = with_stream(c, id, WHO, |ch| {
        ch.voice = voice;
        ch.filter.filter
    })?;
    if filter != 0 {
        return Err(halt(
            c,
            &format!("{WHO}: stream {id} has a filter definition (nothing in the game sets one)"),
        ));
    }
    with_stream(c, id, WHO, |ch| ch.state = PlayState::Playing)?;
    Ok(1)
}

// --- SND_ParseStreamHeader. ------------------------------------------------------------------

/// What `SND_ParseStreamHeader` makes of a stream header: the sample format (`hdr`), the
/// attributes (`out`), the extra words (`extra`: the frame total, then six per-channel data
/// offsets) and the `*isGstr` byte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamHeader {
    /// `hdr`: rate, channels, codec.
    pub format: SampleFormat,
    /// `out`: the patch parameters (`SNDSAMPLEATTR`).
    pub attr: SampleAttr,
    /// `extra[0]`: the total frames (tag 0x85).
    pub frames: u32,
    /// `extra[1..7]`: the per-channel data offsets (tags 0x88, 0x89, 0x94, 0x95, 0xa2, 0xa3),
    /// made absolute or relative by the attribute flags.
    pub offsets: [u32; 6],
    /// `*isGstr`: the header was a "GSTR" (PT) header; for a stream request its `isgeneric`
    /// (big-endian chunk fields).
    pub generic: bool,
}

/// The patch parameters `SND_InitPatchParams` sets: volume 0x7f, pan 0x40, render mode 8,
/// everything else zero.
fn patch_defaults() -> SampleAttr {
    SampleAttr {
        volume: 0x7f,
        pan: 0x40,
        render_mode: 8,
        ..SampleAttr::default()
    }
}

/// The tag reader of `SND_ParseNextTag` (its guest record `{p, tag, value, payload, len}`) as a
/// value; the tags stay in guest memory (the ring or a bank image). As in the old record, the
/// value is only replaced by a tag with a payload of at most four bytes; the others leave the
/// previous tag's value.
#[derive(Clone, Copy, Debug, Default)]
struct Tags {
    p: u32,
    tag: u32,
    value: u32,
    payload: u32,
    len: u32,
}

impl Tags {
    fn at(p: u32) -> Self {
        Self {
            p,
            ..Self::default()
        }
    }

    /// `int SND_ParseNextTag(TagStream* s)` (0x3c7388): skip 0xfc padding, read the next tag
    /// byte; 0xff ends the list (`false`); 0xfd and 0xfe are bare markers; otherwise the length
    /// byte (0xff: a 4-byte big-endian length follows), the payload pointer and length, a payload
    /// of up to 4 bytes decoded as a big-endian value (`SND_ReadBigEndian`), and the read pointer
    /// moves past the payload.
    fn next(&mut self, c: &mut Cpu) -> R<bool> {
        if rd8(c, self.p) == 0xfc {
            loop {
                self.p = self.p.wrapping_add(1);
                if rd8(c, self.p) != 0xfc {
                    break;
                }
            }
        }
        let p = self.p;
        self.tag = rd8(c, p);
        if self.tag == 0xff {
            return Ok(false);
        }
        self.p = p.wrapping_add(1);
        if self.tag == 0xfd || self.tag == 0xfe {
            return Ok(true);
        }
        self.len = rd8(c, p.wrapping_add(1));
        if self.len == 0xff {
            self.len = crate::snd::read_big_endian(c, p.wrapping_add(2), 4)?;
            self.p = self.p.wrapping_add(4);
        }
        self.payload = self.p.wrapping_add(1);
        self.p = self.payload;
        if self.len < 5 {
            self.value = crate::snd::read_big_endian(c, self.payload, self.len as i32)?;
        }
        self.p = self.p.wrapping_add(self.len);
        Ok(true)
    }
}

/// The driver's source-channel angle `srcchancfg3d[row][t]` (`sndgs + 0x2e0 + row * 0xc + 2 *
/// t`, through one flat offset as the old code read it). Halts past the table.
fn source_azimuth(c: &mut Cpu, row: u32, t: u32, who: &str) -> R<u16> {
    let k = (row.wrapping_mul(0xc).wrapping_add(t << 1) / 2) as usize;
    if k >= 36 {
        return Err(halt(
            c,
            &format!("{who}: channel row {row}, entry {t} is past the angle table"),
        ));
    }
    Ok(snd(c).driver.azimuths[k / 6][k % 6])
}

/// `SND_ParsePtHeader` (0x3bbda0, `SNDI_patchtohdrgen`) as a value, for a "GSTR" header: the
/// default patch parameters, the tag list at `src + 8`: platform tags (0x80..0xad) set the
/// header's values (`0x82` channels, `0x84` rate, `0x85` frames, `0xa0` codec; defaults 1,
/// 48000, 0, 10), each type-20 tag appends a user data entry (payload, length), the end tag
/// (0xfe) stops. Render mode 4, platform version 3, and the driver's source-channel angles of
/// the channel count.
fn parse_pt_header_value(c: &mut Cpu, src: u32) -> R<StreamHeader> {
    const WHO: &str = "SND_ParsePtHeader";
    let mut attr = patch_defaults();
    let mut platform = [0u32; 0x2e];
    platform[2] = 1;
    platform[4] = 0xbb80;
    platform[0x20] = 0xa;
    let mut pairs = 0usize;
    let mut tags = Tags::at(src.wrapping_add(8));
    while tags.next(c)? {
        let tag = tags.tag;
        if (tag as i32) < 43 {
            if tag == 20 {
                if pairs >= MAX_USER_DATA {
                    return Err(halt(c, &format!("{WHO}: more than four user data tags")));
                }
                attr.user_data[pairs] = tags.payload;
                attr.user_data_size[pairs] = tags.len;
                pairs += 1;
            }
        } else {
            let at = tag.wrapping_sub(0x80);
            if at < 0x2e {
                platform[at as usize] = tags.value;
            } else if tag == 0xfe {
                break;
            }
        }
    }
    let format = SampleFormat {
        sample_rate: platform[4] as u16,
        channels: platform[2] as u8,
        sample_rep: platform[0x20] as u8,
    };
    attr.render_mode = 4;
    attr.platform_ver = 3;
    let count = u32::from(format.channels);
    for t in 0..count {
        attr.azimuth[t as usize] = source_azimuth(c, count - 1, t, WHO)?;
    }
    Ok(StreamHeader {
        format,
        attr,
        frames: platform[5],
        offsets: [0; 6],
        generic: true,
    })
}

/// `SND_MemCopy(mem, payload, len)` of a time-stretch tag: a payload in an owned ring is copied
/// out of the ring ([`ring::copy`], a forward byte copy into the SND heap block, which is never a
/// ring); any other payload (a guest ring, bank data) keeps the guest call. For a source that
/// does not overlap the heap block `SND_MemCopy` copies `len` bytes when the length is positive
/// as a signed word (its count is the sign-extended register) and nothing otherwise; the ring
/// copy does the same.
fn copy_payload(c: &mut Cpu, mem: u32, payload: u32, len: u32) -> R<()> {
    let in_ring = ring::is_owned(c, payload)
        || (len != 0 && ring::is_owned(c, payload.wrapping_add(len - 1)));
    if !in_ring {
        crate::snd_memory::call_mem_copy(c, mem, payload, len)?;
    } else if (len as i32) > 0 {
        ring::copy(c, mem, payload, len);
    }
    Ok(())
}

/// The typed core of `void SND_ParseStreamHeader(int base, const u8* src, SNDSAMPLEFORMAT* hdr,
/// SNDSAMPLEATTR* out, u32* extra, u8* isGstr)` (0x3bb820): parse an EA stream header at `src`
/// (a tag list after a 4-byte magic, in guest memory). A "GSTR" header is a PT header
/// ([`parse_pt_header_value`], `generic`). Otherwise: 22050 Hz, mono, codec 5 and the default
/// patch parameters, then the tags; the time-stretch tags (0x98..0x9b, 0xa4, 0xa5) copy their
/// payload into a new SND heap block (`SND_MemAlloc`, `SND_MemCopy`: guest calls, the blocks
/// stay guest). After the tags every channel (last to first) gets its output angle (the
/// driver's table row for the channel count plus the low halfword of its base value; base
/// values are cleared for stereo on a stereo output) and its data offset made absolute
/// (`base +`, flags & 0x14 or no flags) or relative to the reference offset (flags & 0x308).
pub fn parse_stream_header_value(c: &mut Cpu, base: u32, src: u32) -> R<StreamHeader> {
    const WHO: &str = "SND_ParseStreamHeader";
    let mut magic = [0u8; 4];
    ring::read_bytes(c, src, &mut magic);
    let pt = magic[0] == b'P' && magic[1] == b'T';
    let gstr = !pt && magic == *b"GSTR";
    if gstr {
        return parse_pt_header_value(c, src);
    }
    let mut h = StreamHeader {
        format: SampleFormat {
            sample_rate: 0x5622,
            channels: 1,
            sample_rep: 5,
        },
        attr: patch_defaults(),
        ..StreamHeader::default()
    };
    // The per-channel base values (the old lent `vals[6]`).
    let mut vals = [0u32; 6];
    let mut markers = 0usize;
    let mut flags = 8u32;
    let mut reference = 0u32;
    let mut tags = Tags::at(src.wrapping_add(4));
    while tags.next(c)? {
        let v = tags.value;
        match tags.tag {
            0xa0 => h.format.sample_rep = v as u8,
            id @ 0x9c..=0x9f => vals[(id - 0x9c) as usize] = v,
            0xa6 => vals[4] = v,
            0xa7 => vals[5] = v,
            id @ (0x98..=0x9b | 0xa4 | 0xa5) => {
                let k = match id {
                    0x98..=0x9b => (id - 0x98) as usize,
                    0xa4 => 4,
                    _ => 5,
                };
                let len = tags.len;
                let mem = crate::snd_memory::call_mem_alloc(c, len)?;
                h.attr.ts_data[k] = mem;
                copy_payload(c, mem, tags.payload, len)?;
                h.attr.ts_data_size[k] = len as i32;
            }
            0x80 => h.attr.platform_ver = v as u8,
            0x82 => h.format.channels = v as u8,
            0x84 => h.format.sample_rate = v as u16,
            0x85 => h.frames = v,
            0x8a => reference = tags.payload,
            0x13 => h.attr.fx_level = v as i8,
            0x0a => h.attr.bend_range = v as i8,
            0x06 => h.attr.priority = v as i8,
            0x8c => flags = v,
            0x88 => h.offsets[0] = v,
            0x89 => h.offsets[1] = v,
            0x94 => h.offsets[2] = v,
            0x95 => h.offsets[3] = v,
            0xa2 => h.offsets[4] = v,
            0xa3 => h.offsets[5] = v,
            0x14 => {
                if markers >= MAX_USER_DATA {
                    return Err(halt(c, &format!("{WHO}: more than four user data tags")));
                }
                h.attr.user_data[markers] = tags.payload;
                h.attr.user_data_size[markers] = tags.len;
                markers += 1;
            }
            _ => {}
        }
    }
    // The flags are stored as a halfword and read back as one.
    h.attr.render_mode = flags as u16;
    let flags = u32::from(h.attr.render_mode);
    let channels = u32::from(h.format.channels);
    for n in (0..channels).rev() {
        // The driver's angle table, row `channels - 1` (past it: halt, the old code read on).
        let flat = channels.wrapping_sub(1).wrapping_mul(6).wrapping_add(n) as usize;
        let table = snd(c).driver.azimuths.as_flattened().get(flat).copied();
        let Some(table) = table else {
            return Err(halt(
                c,
                &format!("{WHO}: channel {n} of {channels} is past the angle table"),
            ));
        };
        let n = n as usize;
        if crate::snd_state::output_channels(c) == 2 && channels == 2 {
            vals[n] = 0;
        }
        h.attr.azimuth[n] = u32::from(table).wrapping_add(vals[n] & 0xffff) as u16;
        if flags & 0x14 != 0 || flags == 0 {
            h.offsets[n] = base.wrapping_add(h.offsets[n]);
        }
        if flags & 0x308 != 0 && reference != 0 {
            let at = rd32(c, reference);
            h.offsets[n] = if n != 0 {
                at.wrapping_add(h.offsets[n].wrapping_sub(h.offsets[0]))
            } else {
                at
            };
        }
    }
    Ok(h)
}

/// `SND_ParseStreamHeader` over guest outputs (the old signature, for the guest entry and the
/// bank caller `SND_GetSoundInfo`): [`parse_stream_header_value`], then the format at `hdr`, the
/// attributes at `out`, the frame total and the six offsets at `extra` and, when `is_gstr` is
/// set, the generic byte there, each in its old layout.
pub fn parse_stream_header_into(
    c: &mut Cpu,
    base: u32,
    src: u32,
    hdr: u32,
    out: u32,
    extra: u32,
    is_gstr: u32,
) -> R<()> {
    let h = parse_stream_header_value(c, base, src)?;
    write_bytes(c, hdr, &h.format.to_bytes());
    write_bytes(c, out, &h.attr.to_bytes());
    wr32(c, extra, h.frames);
    for (i, off) in h.offsets.iter().enumerate() {
        wr32(c, extra.wrapping_add(4 + 4 * i as u32), *off);
    }
    if is_gstr != 0 {
        c.sb(is_gstr, u64::from(h.generic));
    }
    Ok(())
}

// --- Register adapters. ----------------------------------------------------------------------
//
// The guest entries keep the old signatures. Where the old argument was a stream record
// pointer (ParseData, StartPlayback, ConsumeCallback), the entry finds the open stream whose
// record address it is ([`stream_of_record`]); nothing outside this file calls those by
// address any more.

fn a_service(c: &mut Cpu) {
    adapt(c, e_service)
}

fn e_service(c: &mut Cpu, _: &Args) -> Done {
    service(c)?;
    Ok(Out::VOID)
}

fn a_handle_chunk(c: &mut Cpu) {
    adapt(c, e_handle_chunk)
}

fn e_handle_chunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(handle_chunk(c, a.w(0) as usize, a.w(1))?))
}

fn a_parse_header(c: &mut Cpu) {
    adapt(c, e_parse_header)
}

fn e_parse_header(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(parse_header(c, a.w(0) as usize, a.w(1))?))
}

fn a_parse_data(c: &mut Cpu) {
    adapt(c, e_parse_data)
}

fn e_parse_data(c: &mut Cpu, a: &Args) -> Done {
    let id = stream_of_record(c, a.w(0), "SNDSTRMI_parsedata")?;
    parse_data(c, id, a.w(1))?;
    Ok(Out::VOID)
}

fn a_start_playback(c: &mut Cpu) {
    adapt(c, e_start_playback)
}

fn e_start_playback(c: &mut Cpu, a: &Args) -> Done {
    let id = stream_of_record(c, a.w(0), "SNDSTRMI_startstream")?;
    Ok(Out::word(start_playback(c, id)?))
}

fn a_consume_callback(c: &mut Cpu) {
    adapt(c, e_consume_callback)
}

fn e_consume_callback(c: &mut Cpu, a: &Args) -> Done {
    let id = stream_of_record(c, a.w(2), "SNDSTRMI_framescallback")?;
    frames_callback(c, a.w(0), a.w(1), id)?;
    Ok(Out::VOID)
}

fn a_release_chunk_callback(c: &mut Cpu) {
    adapt(c, e_release_chunk_callback)
}

fn e_release_chunk_callback(c: &mut Cpu, a: &Args) -> Done {
    release_chunk(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_calc_data_rate(c: &mut Cpu) {
    adapt(c, e_calc_data_rate)
}

fn e_calc_data_rate(c: &mut Cpu, a: &Args) -> Done {
    let h = a.w(0);
    let format = SampleFormat {
        sample_rate: c.lhu(h) as u16,
        channels: c.lbu(h.wrapping_add(2)) as u8,
        sample_rep: c.lbu(h.wrapping_add(3)) as u8,
    };
    Ok(Out::word(calc_data_rate(&format)))
}

/// The replacements of this file: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_71d8, a_service, "SNDSTRM_Service"),
    (0x003b_7080, a_handle_chunk, "SNDSTRM_HandleChunk"),
    (0x003b_6bd0, a_parse_header, "SNDSTRM_ParseHeader"),
    (0x003b_6ea8, a_parse_data, "SNDSTRM_ParseData"),
    (0x003b_68b8, a_start_playback, "SNDSTRM_StartPlayback"),
    (0x003b_6b10, a_consume_callback, "SNDSTRM_ConsumeCallback"),
    (
        0x003b_6ad8,
        a_release_chunk_callback,
        "SNDSTRM_ReleaseChunkCallback",
    ),
    (0x003b_6948, a_calc_data_rate, "SNDSTRM_CalcDataRate"),
];

#[cfg(test)]
mod tests {
    use super::super::state::{PacketCallback, PacketChan};
    use super::*;

    /// Where the tests put guest bytes (a header, a chunk).
    const AT: u32 = 0x0010_0000;

    fn put(c: &mut Cpu, at: u32, bytes: &[u8]) {
        write_bytes(c, at, bytes);
    }

    #[test]
    fn data_rates_follow_the_codec_table() {
        let f = |rate, channels, rep| SampleFormat {
            sample_rate: rate,
            channels,
            sample_rep: rep,
        };
        assert_eq!(calc_data_rate(&f(22050, 1, 5)), (22050 * 0x92) >> 8);
        assert_eq!(calc_data_rate(&f(32000, 2, 10)), (32000 * 2 * 0x88) >> 8);
        assert_eq!(calc_data_rate(&f(48000, 2, 8)), 48000 * 2 * 2);
        assert_eq!(calc_data_rate(&f(44100, 6, 4)), (44100 * 6 * 0x33) >> 8);
        assert_eq!(calc_data_rate(&f(44100, 2, 0x16)), (44100 * 2 * 0x66) >> 8);
        assert_eq!(calc_data_rate(&f(44100, 3, 0x10)), 24);
        assert_eq!(calc_data_rate(&f(44100, 5, 0x17)), 40);
        assert_eq!(calc_data_rate(&f(44100, 2, 1)), 0);
        // The 32-bit product wraps and the shift is arithmetic.
        let wide = 0xffffu32.wrapping_mul(6).wrapping_mul(0x200);
        assert_eq!(calc_data_rate(&f(0xffff, 6, 8)), (wide as i32 >> 8) as u32);
    }

    #[test]
    fn the_tag_reader_skips_padding_and_reads_long_lengths() {
        let mut c = Cpu::detached();
        // 0xfc 0xfc, tag 0x84 len 2 0xac44, tag 0xfd, tag 0x10 len 0xff (6 bytes), 0xff.
        put(
            &mut c,
            AT,
            &[
                0xfc, 0xfc, 0x84, 2, 0xac, 0x44, 0xfd, 0x10, 0xff, 0, 0, 0, 6, 1, 2, 3, 4, 5, 6,
                0xff,
            ],
        );
        let mut t = Tags::at(AT);
        assert!(t.next(&mut c).unwrap());
        assert_eq!(
            (t.tag, t.len, t.value, t.payload),
            (0x84, 2, 0xffff_ac44, AT + 4)
        );
        assert!(t.next(&mut c).unwrap());
        assert_eq!(t.tag, 0xfd);
        assert!(t.next(&mut c).unwrap());
        // A six-byte payload leaves the last value in place.
        assert_eq!(
            (t.tag, t.len, t.value, t.payload),
            (0x10, 6, 0xffff_ac44, AT + 13)
        );
        assert!(!t.next(&mut c).unwrap());
        assert_eq!(t.p, AT + 19);
    }

    #[test]
    fn a_stream_header_parses_into_format_attributes_and_offsets() {
        let mut c = Cpu::detached();
        snd(&mut c).driver.azimuths[1] = [100, 200, 0, 0, 0, 0];
        put(
            &mut c,
            AT,
            &[
                b'P', b'T', 0, 0, // magic
                0x82, 1, 2, // channels 2
                0x84, 2, 0x7d, 0x00, // rate 32000
                0xa0, 1, 10, // codec 10
                0x85, 4, 0, 1, 0, 0, // frames 0x10000
                0x9c, 1, 5, // vals[0] = 5
                0x9d, 2, 0x01, 0x02, // vals[1] = 0x102
                0x88, 4, 0, 0, 0x10, 0, // offsets[0] = 0x1000
                0x89, 4, 0, 0, 0x20, 0, // offsets[1] = 0x2000
                0x13, 1, 0x40, // fx level
                0x14, 3, 9, 9, 9, // a user data entry
                0x80, 1, 7, // platform version
                0x8c, 1, 0x10, // flags 0x10: absolute offsets
                0xff,
            ],
        );
        let h = parse_stream_header_value(&mut c, 0x4000, AT).unwrap();
        assert_eq!(
            h.format,
            SampleFormat {
                sample_rate: 32000,
                channels: 2,
                sample_rep: 10
            }
        );
        assert_eq!(h.frames, 0x10000);
        assert_eq!(h.offsets, [0x5000, 0x6000, 0, 0, 0, 0]);
        assert_eq!(h.attr.azimuth[..2], [105, 0x102 + 200]);
        assert_eq!(
            (h.attr.volume, h.attr.pan, h.attr.fx_level),
            (0x7f, 0x40, 0x40)
        );
        assert_eq!((h.attr.render_mode, h.attr.platform_ver), (0x10, 7));
        assert_eq!(h.attr.user_data[0], AT + 0x2c);
        assert_eq!(h.attr.user_data_size[0], 3);
        assert!(!h.generic);

        // The pointer form writes the same records at their old layout.
        let (hdr, out, extra, flag) = (0x0020_0000, 0x0020_0010, 0x0020_0080, 0x0020_00a0);
        c.sb(flag, 0xaa);
        parse_stream_header_into(&mut c, 0x4000, AT, hdr, out, extra, flag).unwrap();
        assert_eq!(SampleFormat::read(&mut c, hdr), h.format);
        assert_eq!(SampleAttr::read(&mut c, out), h.attr);
        assert_eq!(rd32(&mut c, extra), 0x10000);
        assert_eq!(rd32(&mut c, extra + 8), 0x6000);
        assert_eq!(rd8(&mut c, flag), 0);
    }

    #[test]
    fn relative_offsets_follow_the_reference() {
        let mut c = Cpu::detached();
        put(
            &mut c,
            AT,
            &[
                b'P', b'T', 0, 0, // magic
                0x82, 1, 2, // channels 2
                0x88, 4, 0, 0, 0, 0x10, // offsets[0] = 0x10
                0x89, 4, 0, 0, 0, 0x30, // offsets[1] = 0x30
                0xfc, 0xfc, 0xfc, // padding: the reference payload lands at AT + 0x18
                0x8a, 4, 0x00, 0x80, 0, 0, // the reference: the word 0x8000
                0x8c, 2, 0x01, 0x00, // flags 0x100: relative offsets
                0xff,
            ],
        );
        assert_eq!(rd32(&mut c, AT + 0x18), 0x8000);
        let h = parse_stream_header_value(&mut c, 0x4000, AT).unwrap();
        assert_eq!(h.attr.render_mode, 0x100);
        assert_eq!(h.offsets[..2], [0x8000, 0x8020]);
    }

    #[test]
    fn a_gstr_header_is_a_pt_header() {
        let mut c = Cpu::detached();
        snd(&mut c).driver.azimuths[0] = [7, 0, 0, 0, 0, 0];
        put(
            &mut c,
            AT,
            &[
                b'G', b'S', b'T', b'R', 0, 0, 0, 0, // magic and four bytes before the tags
                0x85, 2, 0x01, 0x00, // frames 0x100
                0x14, 2, 1, 2,    // a user data pair
                0xfe, // end
                0x84, 2, 0x10, 0x00, // not read
                0xff,
            ],
        );
        let h = parse_stream_header_value(&mut c, 0, AT).unwrap();
        assert!(h.generic);
        assert_eq!(
            h.format,
            SampleFormat {
                sample_rate: 48000,
                channels: 1,
                sample_rep: 10
            }
        );
        assert_eq!(h.frames, 0x100);
        assert_eq!((h.attr.render_mode, h.attr.platform_ver), (4, 3));
        assert_eq!(h.attr.azimuth[0], 7);
        assert_eq!(
            (h.attr.user_data[0], h.attr.user_data_size[0]),
            (AT + 14, 2)
        );
    }

    /// Stream 3 open in a block, with a two-channel format, two queued requests (0 parsing)
    /// and packet slot 5.
    fn open_stream(c: &mut Cpu) {
        // Eight streams (`sndgs.sso.set.maxstreams`), as the game sets.
        c.bus.write8(crate::snd_state::SNDGS + 0x46, 8);
        let s = streams(c);
        s.grow(8);
        let mut ch = StreamChannel::new(0x0030_0000, 0x4000, 2);
        ch.packet = 5;
        ch.tap = 0x0031_0000;
        ch.cur_format = SampleFormat {
            sample_rate: 32000,
            channels: 2,
            sample_rep: 10,
        };
        ch.free.clear();
        ch.allocated.extend([0, 1]);
        ch.parsing = Some(0);
        ch.requests[0].handle = 0x103;
        ch.requests[0].total = 1000;
        ch.requests[1].handle = 0x203;
        ch.requests[1].total = 1000;
        s.channels[3] = Some(ch);
        let mut q = PacketChan::new(
            4,
            0x0030_0200,
            PacketCallback::StreamRelease,
            PacketCallback::StreamFrames,
            3,
        );
        q.format.channels = 2;
        s.packets[5] = Some(q);
    }

    #[test]
    fn a_data_chunk_becomes_a_packet_and_marks_the_ring() {
        let mut c = Cpu::detached();
        open_stream(&mut c);
        let chunk = AT;
        wr32(&mut c, chunk, TAG_DATA);
        wr32(&mut c, chunk + 4, 0x100);
        wr32(&mut c, chunk + CH_FRAMES, 0x8000_0040);
        wr32(&mut c, chunk + CH_OFFSETS, 8);
        wr32(&mut c, chunk + CH_OFFSETS + 4, 0x48);
        parse_data(&mut c, 3, chunk).unwrap();
        let data = chunk + CH_OFFSETS + 8;
        // The ring words: the chunk before channel 0's samples, the handle in the chunk.
        assert_eq!(rd32(&mut c, data + 8 - 4), chunk);
        assert_eq!(rd32(&mut c, chunk), 0x103);
        let s = streams(&mut c);
        let rq = s.channel(3).unwrap().requests[0];
        assert_eq!((rq.outstanding, rq.continuation), (0x40, true));
        let e = s.packet(5).unwrap().entries[0];
        assert_eq!((e.frames, e.continuation), (0x40, false));
        assert_eq!(e.samples[..2], [data + 8, data + 0x48]);

        // The next block of the request carries the continuation bit; big-endian fields swap.
        streams(&mut c).channel_mut(3).unwrap().requests[0].big_endian = true;
        let chunk = AT + 0x100;
        wr32(&mut c, chunk + CH_FRAMES, 0x2000_0000);
        wr32(&mut c, chunk + CH_OFFSETS, 0x1000_0000);
        wr32(&mut c, chunk + CH_OFFSETS + 4, 0x2000_0000);
        parse_data(&mut c, 3, chunk).unwrap();
        let data = chunk + CH_OFFSETS + 8;
        let s = streams(&mut c);
        assert_eq!(s.channel(3).unwrap().requests[0].outstanding, 0x60);
        let e = s.packet(5).unwrap().entries[1];
        assert_eq!((e.frames, e.continuation), (0x20, true));
        assert_eq!(e.samples[..2], [data + 0x10, data + 0x20]);
    }

    /// A stream file block whose ring the typed state owns; the ring's start.
    fn owned_ring(c: &mut Cpu) -> u32 {
        use crate::ea_stream::state::{StreamFile, files};
        const BLOCK: u32 = 0x0040_0000;
        let f = StreamFile::new(BLOCK, 0x4000, 4, 1, 1);
        let start = f.actual_buffer_start;
        files(c).insert(f);
        ring::own(c, BLOCK);
        assert!(ring::is_owned(c, start));
        start
    }

    #[test]
    fn a_data_chunk_in_an_owned_ring_is_read_and_marked_there() {
        let mut c = Cpu::detached();
        open_stream(&mut c);
        let chunk = owned_ring(&mut c) + 0x40;
        let mut bytes = Vec::new();
        for w in [TAG_DATA, 0x100, 0x8000_0040, 8, 0x48] {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        ring::write_bytes(&mut c, chunk, &bytes);
        assert_eq!(handle_chunk(&mut c, 3, chunk).unwrap(), 1);
        let data = chunk + CH_OFFSETS + 8;
        // The ring words went to the ring, not to the guest bytes under it.
        assert_eq!(rd32(&mut c, data + 8 - 4), chunk);
        assert_eq!(rd32(&mut c, chunk), 0x103);
        assert_eq!(c.bus.read32(chunk), 0);
        assert_eq!(c.bus.read32(data + 4), 0);
        let e = streams(&mut c).packet(5).unwrap().entries[0];
        assert_eq!(e.frames, 0x40);
        assert_eq!(e.samples[..2], [data + 8, data + 0x48]);
    }

    #[test]
    fn a_stream_header_in_an_owned_ring_parses_from_the_ring() {
        let mut c = Cpu::detached();
        let src = owned_ring(&mut c) + 0x10;
        ring::write_bytes(
            &mut c,
            src,
            &[
                b'P', b'T', 0, 0, // magic
                0x82, 1, 2, // channels 2
                0x84, 2, 0x7d, 0x00, // rate 32000
                0x85, 0xff, 0, 0, 0, 4, 0, 1, 0, 0, // frames 0x10000, long length form
                0x8c, 1, 0, // no flags
                0xff,
            ],
        );
        let h = parse_stream_header_value(&mut c, 0, src).unwrap();
        assert_eq!((h.format.channels, h.format.sample_rate), (2, 32000));
        assert_eq!(h.frames, 0x10000);
        assert_eq!(h.attr.render_mode, 0);
    }

    #[test]
    fn a_payload_in_an_owned_ring_is_copied_out_of_the_ring() {
        let mut c = Cpu::detached();
        let payload = owned_ring(&mut c) + 0x21;
        ring::write_bytes(&mut c, payload, &[1, 2, 3, 4, 5]);
        let mem = 0x0020_0000;
        copy_payload(&mut c, mem, payload, 5).unwrap();
        assert_eq!(c.bus.read_bytes(mem, 6), [1, 2, 3, 4, 5, 0]);
        // A length that is negative as a signed word copies nothing (as `SND_MemCopy`).
        copy_payload(&mut c, mem + 0x10, payload, 0x8000_0000).unwrap();
        assert_eq!(c.bus.read8(mem + 0x10), 0);
    }

    #[test]
    fn played_frames_advance_the_head_request() {
        let mut c = Cpu::detached();
        open_stream(&mut c);
        {
            let rq = &mut streams(&mut c).channel_mut(3).unwrap().requests[0];
            rq.outstanding = 300;
            rq.current = 100;
        }
        frames_callback(&mut c, 5, 200, 3).unwrap();
        let ch = streams(&mut c).channel(3).unwrap();
        assert_eq!(
            (ch.requests[0].current, ch.requests[0].outstanding),
            (300, 100)
        );
        assert_eq!(ch.allocated.front(), Some(&0));
    }

    #[test]
    fn a_finished_request_is_retired_and_the_rest_carries_over() {
        let mut c = Cpu::detached();
        open_stream(&mut c);
        {
            let ch = streams(&mut c).channel_mut(3).unwrap();
            ch.requests[0].outstanding = 50;
            ch.requests[0].current = 950;
            ch.requests[1].outstanding = 500;
        }
        frames_callback(&mut c, 5, 80, 3).unwrap();
        let ch = streams(&mut c).channel(3).unwrap();
        assert_eq!(ch.requests[0].current, 1000);
        assert_eq!(ch.allocated.front(), Some(&1));
        assert_eq!(
            (ch.requests[1].current, ch.requests[1].outstanding),
            (30, 470)
        );
    }

    #[test]
    fn a_record_address_names_its_stream() {
        let mut c = Cpu::detached();
        open_stream(&mut c);
        assert_eq!(stream_of_record(&mut c, 0x0030_0000, "test").ok(), Some(3));
    }
}
