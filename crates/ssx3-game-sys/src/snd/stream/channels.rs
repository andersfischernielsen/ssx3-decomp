//! The SND streams' channels and their requests over typed state: opening a stream in the
//! caller's memory block and closing it, queueing requests on it, finding and retiring them,
//! the status queries, the prebuffer test and the setters of the public `SNDSTRM_*` API
//! (`sst.c`; moved from `sndstrm.rs` and, for `SNDSTRM_GetStream` / `SNDSTRM_Queue`, from
//! `snd_lookup.rs`).
//!
//! A stream is its id (the index into [`SndStreams::channels`](super::state::SndStreams), the
//! low byte of each request handle); a request is its index into
//! [`StreamChannel::requests`]. The record (`SNDSTREAMCHANNEL`), the request nodes and their two
//! lists are no longer guest memory: what `SNDSTRMI_create` laid out at the start of the caller's
//! block is now a [`StreamChannel`] that keeps the block's address and size. What stays guest
//! memory is used as before: the rest of the block (the EA stream file `STREAM_create` builds
//! there, whose ring the typed state then owns, or nothing for a borrowed tap), the caller's
//! play options (copied in), the guest out-structs of the two status calls, the SND heap blocks
//! behind `ptsdata` (freed by `SNDSTRM_purge`). The `STREAM_*` functions, the SND voice functions and the SND lock are
//! called by address or through their `call_*` wrappers, after the borrow of
//! [`streams`] has ended; the packet player (`packets.rs`) is called as plain Rust.
//!
//! Not reproduced on purpose (besides cycle charges, saved registers and register garbage):
//! - the record and list writes into the caller's block (`memset` of the record, the request
//!   nodes' links, `SND_ListInit` / `SND_ListPushFront` / `SND_ListPopFront` /
//!   `SND_ListPushBack` / `SND_ListRemove`, the `memset` of a request and of the formats and
//!   attributes): those bytes are the typed state now (owned by the guard in guard builds);
//! - `SND_UMul32x32` (four `__muldi3` partial products) is the exact 64-bit product it computed,
//!   taken natively; `SND_UDiv64by32`'s shift-and-subtract quotient is kept
//!   ([`crate::snd::udiv64by32`]);
//! - `LO`/`HI` of the 32-bit divisions;
//! - `SNDSTRMI_removerequest` on a handle no stream knows, and `SNDSTRMI_queue` with an empty
//!   free list after its own test, linked through address 0 and corrupted guest memory: they
//!   halt with a message. `SNDSTRM_purge` with more than six channels freed words past
//!   `ptsdata[]`: it halts. `SNDSTRM_status` whose first request is no longer found read its
//!   rate from address 0x10: it halts (the handle comes from the request list itself);
//! - the direct calls (`call_*`) no longer set the argument registers and `pc` before running the
//!   typed body: nothing register-level runs between them.

use crate::call::{Unwound, gcall};
use crate::snd::state::snd;
use crate::snd::stream::packets;
use crate::snd::stream::state::{
    PacketCallback, PlayOpts, PlayState, SampleAttr, SampleFormat, StreamChannel, StreamRequest,
    addr, guard_block, guard_moved_ranges, slot_count, streams,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::{GuestFn, PortSlot};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use std::sync::OnceLock;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions called by address. ------------------------------------------------------

/// `SND_Lock` / `SND_Unlock`.
const LOCK: u32 = 0x003b_58a0;
const UNLOCK: u32 = 0x003b_58d8;
/// `STREAM_queue` (a file range): `(tap, offset, size, endchunkid)`.
const STREAM_QUEUE_RANGE: u32 = 0x003e_0c88;
/// `STREAM_gettable` (`StreamFile_GetChannelBytes`): the bytes buffered for a tap.
const STREAM_GET_CHANNEL_BYTES: u32 = 0x003e_14c8;

/// `SNDSTRMI_service` (`SNDSTRM_Service`): the driver service callback the first open stream
/// registers (the entry point stays, `feed.rs`).
const SERVICE: u32 = 0x003b_71d8;
/// `SNDSTRMI_destroyall` (`SNDSTRM_CloseAll`): the driver's stream restore hook.
const CLOSE_ALL: u32 = 0x003b_69d8;

// --- Constants. ------------------------------------------------------------------------------

/// No such stream or request.
const ERR_HANDLE: u32 = -8i32 as u32;
/// No free stream slot (also: no packet slot, no stream file).
const ERR_NO_SLOT: u32 = -9i32 as u32;
/// No free request node.
const ERR_FULL: u32 = -13i32 as u32;
/// `SCEl`: the end chunk id the stream file queues each request up to.
const TAG_QUEUE: u32 = 0x6c45_4353;
/// The byte count the buffered-time estimates are capped at.
const BYTES_CAP: u32 = 0x003d_0900;
/// The largest pitch multiplier `SNDSTRM_pitchmult` stores.
const MAX_PITCH: u32 = 0x4000;
/// The request serial's step (the low byte is the stream id).
const SERIAL_STEP: u32 = 0x100;

// --- Helpers. --------------------------------------------------------------------------------

/// `divu`'s quotient: `n / d`, all ones for a zero divisor (the EE's answer).
fn divu(n: u32, d: u32) -> u32 {
    n.checked_div(d).unwrap_or(u32::MAX)
}

/// `x * 1000 / rate` with the old 64-bit helpers: the exact product (`SND_UMul32x32`) and
/// `SND_UDiv64by32`'s quotient.
fn ms64(x: u32, rate: u32) -> u32 {
    crate::snd::udiv64by32(u64::from(x) * 1000, rate)
}

/// Open stream `id` (a stream the caller knows is open).
fn chan(c: &mut Cpu, id: usize) -> &mut StreamChannel {
    streams(c)
        .channel_mut(id)
        .unwrap_or_else(|| panic!("SND streams: stream {id} is not open"))
}

/// The packet slot of open stream `id` (the old word; never negative: `SNDSTRMI_create`
/// publishes a stream only with a slot).
fn packet_of(c: &mut Cpu, id: usize) -> u32 {
    chan(c, id).packet as u32
}

/// The stream whose old record address is `rec` (an adapter's argument from register-level
/// code), `None` when no open stream has it.
fn id_of_record(c: &mut Cpu, rec: u32) -> Option<usize> {
    streams(c)
        .channels
        .iter()
        .position(|ch| ch.as_ref().is_some_and(|ch| ch.record_addr() == rec))
}

/// The old guest address of request `req` of stream `id` (`block + 0x138 + 0x28 * req`), what
/// the register-level entry points handed out.
fn request_addr(c: &mut Cpu, id: usize, req: usize) -> u32 {
    let block = chan(c, id).record_addr();
    block
        .wrapping_add(addr::CHANNEL_SIZE)
        .wrapping_add((req as u32).wrapping_mul(addr::REQUEST_SIZE))
}

/// The caller's play options at `at` (`SNDPLAYOPTS`, 0x18 bytes), read a byte at a time as the
/// old copy did (the caller's struct need not be word-aligned).
fn read_opts(c: &mut Cpu, at: u32) -> PlayOpts {
    let bytes: Vec<u8> = (0..PlayOpts::SIZE)
        .map(|i| c.lbu(at.wrapping_add(i)) as u8)
        .collect();
    PlayOpts::from_bytes(&bytes)
}

/// Guest outputs of the status calls stay guest memory (the caller's struct); the value forms
/// fill words.
enum StatusOutput<'a> {
    Owned(&'a mut [u32]),
    Guest(u32),
}

impl StatusOutput<'_> {
    fn write(&mut self, c: &mut Cpu, index: usize, value: u32) {
        match self {
            Self::Owned(words) => words[index] = value,
            Self::Guest(base) => {
                c.sw(base.wrapping_add(4 * index as u32), u64::from(value));
            }
        }
    }

    fn read(&self, c: &mut Cpu, index: usize) -> u32 {
        match self {
            Self::Owned(words) => words[index],
            Self::Guest(base) => c.lw(base.wrapping_add(4 * index as u32)) as u32,
        }
    }
}

// --- Looking streams and requests up. --------------------------------------------------------

/// `SNDSTREAMCHANNEL* SNDSTRMI_getstreamptr(int id)` (0x3b6a38, `SNDSTRM_GetStream`): stream
/// `id` when it is open, `None` for a free slot or an id out of range. The range test is on the
/// whole signed register (against the stream count).
pub fn get_stream(c: &mut Cpu, id: u64) -> Option<usize> {
    if id as i64 >= slot_count(c) as i64 || (id as i64) < 0 {
        return None;
    }
    let id = id as usize;
    streams(c).channel(id).map(|_| id)
}

/// [`get_stream`] for an id word (sign-extended, as the old direct calls passed it).
pub fn lookup(c: &mut Cpu, id: u32) -> Option<usize> {
    get_stream(c, sx(id))
}

/// `SNDSTREAMREQUEST* SNDSTRMI_getrequestptr(int handle)` (0x3b7a70, `SNDSTRM_FindRequest`): the
/// request with this handle in the queued list of its stream (`handle & 0xff`), first from the
/// front; `None` for a negative handle, a stream that is not open or an unknown handle. The
/// request is an index into the stream's [`StreamChannel::requests`]; its stream is
/// `handle & 0xff`.
pub fn find_request(c: &mut Cpu, handle: u32) -> Option<usize> {
    if (handle as i32) < 0 {
        return None;
    }
    let id = lookup(c, handle & 0xff)?;
    let ch = streams(c).channel(id)?;
    ch.allocated
        .iter()
        .copied()
        .find(|&r| ch.requests[r].handle == handle)
}

/// `void SNDSTRMI_removerequest(int handle)` (0x3b6a70, `SNDSTRM_RetireRequest`): take the
/// request off its stream's queued list, put it on the front of the free list, and forget it
/// as the parsing request. Halts for a handle no stream knows (the old body linked through
/// address 0).
pub fn retire_request(c: &mut Cpu, handle: u32) {
    let Some(req) = find_request(c, handle) else {
        panic!("SNDSTRMI_removerequest: no stream has request {handle:#x}");
    };
    let ch = chan(c, (handle & 0xff) as usize);
    if let Some(at) = ch.allocated.iter().position(|&r| r == req) {
        ch.allocated.remove(at);
    }
    ch.free.push(req);
    if ch.parsing == Some(req) {
        ch.parsing = None;
    }
}

/// `int SNDSTRMI_numcreated(void)` (0x3b7410, `SNDSTRM_CountOpen`): the open streams below the
/// stream count.
pub fn count_open(c: &mut Cpu) -> u32 {
    let count = slot_count(c);
    let s = streams(c);
    (0..count).filter(|&i| s.channel(i).is_some()).count() as u32
}

// --- Opening and closing. --------------------------------------------------------------------

/// `int SNDSTRMI_create(opts, n, maxChunks, buf, size, tap, fromtap)` (0x3b7450,
/// `SNDSTRM_Open`): open a stream in the caller's memory `block` (`size` bytes). The first free
/// slot below the stream count (none: -9) gets a cleared record with `requests` request nodes,
/// all free (a count that is not positive gives none); the packet player's slot is created in
/// the block after them (`SNDSTRM_CalcSlotMemSize(max_chunks)` bytes, `SNDPKTPLAY_create`: its
/// negative answer, -9 or -6, is returned as it is). Then either the caller's tap `tap` is adopted (`from_tap` nonzero; flagged
/// borrowed) or a stream file is created in the rest of the block (`STREAM_create(requests +
/// 2, 1, 1, ...)`, called as Rust; failure: the packet slot is freed, -9), whose ring then
/// becomes the typed state's ([`crate::ea_stream::ring::own`]). The play options (0x18 bytes at
/// `opts`) are copied in, the first open stream registers the service callback and the restore
/// hook, the stream is published, an own stream file gets a third of its buffer size as low
/// water mark, and the stream is purged (reset). Returns the stream id.
///
/// A stream that fails after its packet slot was made is never published, as before (the old
/// record's bytes in the block were left behind).
#[allow(clippy::too_many_arguments)]
pub fn open(
    c: &mut Cpu,
    opts: u32,
    requests: u32,
    max_chunks: u32,
    block: u32,
    size: u32,
    tap: u32,
    from_tap: u32,
) -> R<u32> {
    let count = slot_count(c);
    let s = streams(c);
    s.grow(count);
    let Some(id) = (0..count).find(|&i| s.channel(i).is_none()) else {
        return Ok(ERR_NO_SLOT);
    };
    let request_bytes = requests.wrapping_mul(addr::REQUEST_SIZE);
    let packet_mem = block
        .wrapping_add(addr::CHANNEL_SIZE)
        .wrapping_add(request_bytes);
    let ring = packets::calc_slot_mem_size(max_chunks);
    let left = size
        .wrapping_sub(addr::CHANNEL_SIZE)
        .wrapping_sub(request_bytes)
        .wrapping_sub(ring);
    let file_mem = packet_mem.wrapping_add(ring);
    let nodes = if (requests as i32) > 0 {
        requests as usize
    } else {
        0
    };
    let mut ch = StreamChannel::new(block, size, nodes);
    let packet_size = packets::calc_slot_mem_size(max_chunks);
    let packet = packets::alloc_slot(
        c,
        PacketCallback::StreamRelease,
        PacketCallback::StreamFrames,
        id,
        packet_mem,
        packet_size,
    )?;
    ch.packet = packet;
    if packet < 0 {
        return Ok(packet as u32);
    }
    let packet = packet as u32;
    if from_tap != 0 {
        ch.from_tap = true;
        ch.tap = tap;
    } else {
        let file =
            crate::ea_stream::file::create(c, requests.wrapping_add(2), 1, 1, file_mem, left);
        if file == 0 {
            packets::free_slot(c, packet);
            return Ok(ERR_NO_SLOT);
        }
        // The ring of a stream file sound made is the typed state's (`from_tap` streams keep
        // theirs in guest memory: their consumers still read it there).
        let header = crate::ea_stream::state::files(c)
            .validate(file)
            .map(|(header, _)| header);
        if let Some(header) = header {
            crate::ea_stream::ring::own(c, header);
        }
        ch.tap = file;
        ch.from_tap = false;
    }
    ch.last_request = 0;
    ch.voice = -1;
    ch.opts = read_opts(c, opts);
    if count_open(c) == 0 {
        crate::snd::call_add_service_callback(c, SERVICE)?;
        // The driver's hook that closes every stream (`streamrestore`).
        snd(c).driver.stream_restore_hook = CLOSE_ALL;
    }
    let own_file = (!ch.from_tap).then_some(ch.tap);
    streams(c).channels[id] = Some(ch);
    guard_moved_ranges(c);
    guard_block(c, id, true);
    if let Some(file) = own_file {
        let buffer = crate::ea_stream::file::get_buffer_size(c, file);
        set_low_water(c, id as u32, ((buffer as i32) / 3) as u32)?;
    }
    chan(c, id).new_attr.ts_data[0] = 0;
    stop(c, id as u32)?;
    Ok(id as u32)
}

/// `int SNDSTRM_create(opts, maxRequests, maxChunks, mem, memSize)` (0x3b7818,
/// `SNDSTRM_Create`): [`open`] with an own stream file.
pub fn create(
    c: &mut Cpu,
    opts: u32,
    max_requests: u32,
    max_chunks: u32,
    mem: u32,
    size: u32,
) -> R<u32> {
    open(c, opts, max_requests, max_chunks, mem, size, 0, 0)
}

/// `int SNDSTRM_createFromFileStream(tap, opts, maxRequests, maxChunks, mem, memSize)`
/// (0x3b7e38, `SNDSTRM_OpenEx`): [`open`] on the caller's stream file tap (borrowed).
pub fn open_ex(
    c: &mut Cpu,
    tap: u32,
    opts: u32,
    max_requests: u32,
    max_chunks: u32,
    mem: u32,
    size: u32,
) -> R<u32> {
    open(c, opts, max_requests, max_chunks, mem, size, tap, 1)
}

/// `int SNDSTRM_destroy(int stream)` (0x3b7838, `SNDSTRM_Close`): purge the stream
/// ([`stop`]); when it is the last open one remove the service callback and clear the restore
/// hook; free its packet slot, drop it from the table and destroy its stream file unless the
/// file is the caller's. Returns 0, or -8 for a stream that is not open.
pub fn close(c: &mut Cpu, id: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    stop(c, id)?;
    if count_open(c) == 1 {
        crate::snd_util::call_remove_service_callback(c, SERVICE)?;
        snd(c).driver.stream_restore_hook = 0;
    }
    let packet = packet_of(c, s);
    let (from_tap, tap) = {
        let ch = chan(c, s);
        (ch.from_tap, ch.tap)
    };
    // Release the block's bytes while the packet slot still counts in its span.
    guard_block(c, s, false);
    packets::free_slot(c, packet);
    streams(c).channels[s] = None;
    if !from_tap {
        crate::ea_stream::file::destroy(c, tap)?;
    }
    Ok(0)
}

/// `int SNDSTRMI_destroyall(void)` (0x3b69d8, `SNDSTRM_CloseAll`): close every stream id below
/// the stream count (read again after each), in order. Returns 0.
pub fn close_all(c: &mut Cpu) -> R<u32> {
    let mut i = 0usize;
    while i < slot_count(c) {
        close(c, i as u32)?;
        i += 1;
    }
    Ok(0)
}

/// `int SNDSTRM_purge(int stream)` (0x3b78f8, `SNDSTRM_Stop`): under the sound lock, stop the
/// stream's packet slot when it has a voice (`SNDPKTPLAY_stop`), clear the voice, cancel the
/// reads of an own stream file (`STREAM_cancelall`), free the next attributes' time-stretch
/// blocks (one per channel of the next format, when the first is set), move every queued
/// request to the free list, clear the parsing request and the state and zero both formats and
/// attribute sets. Returns 0, or -8 for a stream that is not open.
pub fn stop(c: &mut Cpu, id: u32) -> R<u32> {
    gcall(c, LOCK, NO_ARGS)?;
    let Some(s) = lookup(c, id) else {
        gcall(c, UNLOCK, NO_ARGS)?;
        return Ok(ERR_HANDLE);
    };
    if chan(c, s).voice >= 0 {
        let packet = packet_of(c, s);
        packets::stop_slot(c, packet)?;
    }
    let (from_tap, tap) = {
        let ch = chan(c, s);
        ch.voice = -1;
        (ch.from_tap, ch.tap)
    };
    if !from_tap {
        crate::ea_stream::file::cancel_all(c, tap)?;
    }
    let first = chan(c, s).new_attr.ts_data[0];
    if first != 0 && chan(c, s).new_format.channels != 0 {
        let mut done = 0usize;
        loop {
            let Some(&block) = chan(c, s).new_attr.ts_data.get(done) else {
                panic!("SNDSTRM_purge: stream {s} has more than six channels to free");
            };
            done += 1;
            crate::snd_memory::call_mem_free(c, block)?;
            if done >= usize::from(chan(c, s).new_format.channels) {
                break;
            }
        }
    }
    let ch = chan(c, s);
    while let Some(r) = ch.allocated.pop_front() {
        ch.free.push(r);
    }
    ch.state = PlayState::Idle;
    ch.parsing = None;
    ch.cur_format = SampleFormat::default();
    ch.new_format = SampleFormat::default();
    ch.cur_attr = SampleAttr::default();
    ch.new_attr = SampleAttr::default();
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(0)
}

/// `int SNDSTRM_overheadtap(int maxRequests, int maxChunks)` (0x3b7ac8, `SNDSTRM_CalcMemSize`):
/// `maxRequests * 0x28 + 0x138` plus the packet slot for `maxChunks`
/// (`SNDSTRM_CalcSlotMemSize`).
pub fn calc_mem_size(max_requests: u32, max_chunks: u32) -> u32 {
    max_requests
        .wrapping_mul(addr::REQUEST_SIZE)
        .wrapping_add(addr::CHANNEL_SIZE)
        .wrapping_add(packets::calc_slot_mem_size(max_chunks))
}

/// `int SNDSTRM_overhead(int maxRequests, int maxChunks)` (0x3b7b00, `SNDSTRM_CalcMemSizeEx`):
/// [`calc_mem_size`] plus the stream file's (`STREAM_overhead(maxRequests + 2, 1, 1)`).
pub fn calc_mem_size_ex(max_requests: u32, max_chunks: u32) -> u32 {
    let streams = calc_mem_size(max_requests, max_chunks);
    let files = crate::ea_stream::file::calc_mem_size(max_requests.wrapping_add(2), 1, 1);
    streams.wrapping_add(files)
}

// --- Queueing. -------------------------------------------------------------------------------

/// `int SNDSTRMI_queue(int stream, int hold, int a2, int a3, int mode)` (0x3b76e8,
/// `SNDSTRM_QueueRequest`): queue a request on stream `id`. `mode` 0 queues the file range
/// (`a2`, `a3`: `STREAM_queue`), mode 1 the whole file `a2` (`STREAM_queuefile`), any other mode
/// takes `a3` as the stream file's request id. Under the sound lock, the free list's head is
/// cleared and queued with the next serial (steps of 0x100, back to 0 when it turns negative)
/// or'ed with `id`, and the hold; returns that handle. -8 for a stream that is not open, -13
/// for no free node, -1 when the file queue failed.
pub fn queue_request(c: &mut Cpu, id: u32, hold: u32, a2: u32, a3: u32, mode: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let (free, tap) = {
        let ch = chan(c, s);
        (ch.free.len(), ch.tap)
    };
    if free == 0 {
        return Ok(ERR_FULL);
    }
    let file_request = match mode {
        0 => gcall(c, STREAM_QUEUE_RANGE, [tap, a2, a3, TAG_QUEUE])?,
        1 => crate::ea_stream::file::queue_file(c, tap, a2, 0, TAG_QUEUE)?,
        _ => a3,
    };
    if file_request == 0 {
        return Ok(u32::MAX);
    }
    gcall(c, LOCK, NO_ARGS)?;
    let handle = {
        let ch = chan(c, s);
        let Some(node) = ch.free.pop() else {
            panic!("SNDSTRMI_queue: stream {s} lost its free requests");
        };
        ch.allocated.push_back(node);
        let mut serial = ch.last_request.wrapping_add(SERIAL_STEP);
        if (serial as i32) < 0 {
            serial = 0;
        }
        ch.last_request = serial;
        let handle = serial | id;
        ch.requests[node] = StreamRequest {
            file_request,
            handle,
            hold: hold as i32,
            ..StreamRequest::default()
        };
        handle
    };
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(handle)
}

/// `int SNDSTRM_queue(int stream, int hold, int a2, int a3)` (0x3b78d8, `SNDSTRM_Queue`):
/// [`queue_request`] of the file range (`a2`, `a3`), mode 0.
pub fn queue(c: &mut Cpu, id: u32, hold: u32, a2: u32, a3: u32) -> R<u32> {
    queue_request(c, id, hold, a2, a3, 0)
}

/// `int SNDSTRM_queueFileRequest(int stream, int hold, int request)` (0x3b7de8,
/// `SNDSTRM_QueueFile`): [`queue_request`] of the stream file's request `request`, mode 2.
pub fn queue_file(c: &mut Cpu, id: u32, hold: u32, request: u32) -> R<u32> {
    queue_request(c, id, hold, 0, request, 2)
}

/// `int SNDSTRM_queueMemory(int stream, int hold, int buffer, int offset)` (0x3b7e10,
/// `SNDSTRM_QueueFileOffset`): [`queue_request`] of the whole file at `buffer + offset`, mode 1.
/// The C++ says `void`; the handle is what `v0` held.
pub fn queue_file_offset(c: &mut Cpu, id: u32, hold: u32, buffer: u32, offset: u32) -> R<u32> {
    queue_request(c, id, hold, buffer.wrapping_add(offset), 0, 1)
}

/// `int SNDSTRM_modifyhold(int handle, int hold)` (0x3b7d80, `SNDSTRM_SetPrebuffer`): under the
/// sound lock, set the hold time of the request (the low halfword of `hold`, sign-extended); 0,
/// or -8 when the request is unknown.
pub fn set_prebuffer(c: &mut Cpu, handle: u32, hold: u32) -> R<u32> {
    gcall(c, LOCK, NO_ARGS)?;
    let mut result = ERR_HANDLE;
    if let Some(req) = find_request(c, handle) {
        result = 0;
        chan(c, (handle & 0xff) as usize).requests[req].hold = i32::from(hold as u16 as i16);
    }
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(result)
}

/// `int SNDSTRMI_isheld(SNDSTREAMCHANNEL* s)` (0x3b70f8, `SNDSTRM_IsPrebuffering`): whether
/// stream `id` still holds its parsing request back (prebuffering). No parsing request, a zero
/// data rate or a zero hold: no; a negative hold: yes. Else the buffered time
/// (`min(bytes, 4e6) * 1000 / rate` ms, the tap's bytes from `STREAM_gettable`) is compared with
/// the hold (unsigned): reached, or the file read to its end (`STREAM_state` 2), or (with no
/// free request left) the file idle (state 0), clears the hold and answers no; otherwise yes.
pub fn is_prebuffering(c: &mut Cpu, id: usize) -> R<bool> {
    let (req, rate, hold, tap) = {
        let ch = chan(c, id);
        let Some(req) = ch.parsing else {
            return Ok(false);
        };
        let rq = ch.requests[req];
        (req, rq.rate, rq.hold, ch.tap)
    };
    if rate == 0 {
        return Ok(false);
    }
    if hold < 0 {
        return Ok(true);
    }
    if hold == 0 {
        return Ok(false);
    }
    let bytes = gcall(c, STREAM_GET_CHANNEL_BYTES, [tap])?;
    let (rate, hold) = {
        let rq = chan(c, id).requests[req];
        (rq.rate, rq.hold)
    };
    let ms = divu(bytes.min(BYTES_CAP).wrapping_mul(1000), rate);
    let done = if ms >= hold as u32 {
        true
    } else if crate::ea_stream::file::get_read_state(c, tap) == 2 {
        true
    } else if (chan(c, id).free.len() as i32) > 0 {
        return Ok(true);
    } else {
        crate::ea_stream::file::get_read_state(c, tap) == 0
    };
    if done {
        chan(c, id).requests[req].hold = 0;
        return Ok(false);
    }
    Ok(true)
}

// --- Status. ---------------------------------------------------------------------------------

/// A request status, including the exact return code and all four initialized output words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestStatus {
    pub code: u32,
    /// 0 inactive, 1 queued, 2 current, 3 unknown; also 0 when `code` is an error.
    pub state: u32,
    pub position_ms: u32,
    pub remaining_ms: u32,
    pub outstanding_ms: u32,
}

/// A stream status, including the exact return code and all three initialized output words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamStatus {
    pub code: u32,
    /// The number of queued requests.
    pub state: u32,
    pub request_handle: u32,
    pub buffered_ms: u32,
}

/// `int SNDSTRM_requeststatus(int handle, SNDSTRMREQUESTSTATUS* st)` (0x3b7c40,
/// `SNDSTRM_GetRequestStatus`): fill the caller's `st` (four words, cleared first) for a
/// request.
///
/// A negative handle, or one whose stream (low byte) is not open, returns -8. Otherwise returns
/// 0 with `st[0]` the state: 3 when the request is unknown, 0 when it is not active (no data
/// block submitted yet), 2 when it is the stream's playing request (the front of the queue) and
/// 1 when it is queued behind it. For active requests `st[1]` and `st[2]` are the position
/// (`currentframe`) and what is left (`totalframes - currentframe`) in milliseconds at the
/// stream's rate (playing: the current format's, queued: the next format's; 64-bit
/// `x * 1000 / rate`), and `st[3]` is `outstandingframes * 1000 / rate` (32-bit).
pub fn get_request_status(c: &mut Cpu, handle: u32, st: u32) -> R<u32> {
    Ok(request_status(c, handle, &mut StatusOutput::Guest(st)))
}

/// [`get_request_status`] into a value. An invalid handle leaves four zero words.
pub fn get_request_status_value(c: &mut Cpu, handle: u32) -> R<RequestStatus> {
    let mut words = [0; 4];
    let code = request_status(c, handle, &mut StatusOutput::Owned(&mut words));
    Ok(RequestStatus {
        code,
        state: words[0],
        position_ms: words[1],
        remaining_ms: words[2],
        outstanding_ms: words[3],
    })
}

fn request_status(c: &mut Cpu, handle: u32, st: &mut StatusOutput<'_>) -> u32 {
    for i in 0..4 {
        st.write(c, i, 0);
    }
    if (handle as i32) < 0 {
        return ERR_HANDLE;
    }
    let Some(s) = lookup(c, handle & 0xff) else {
        return ERR_HANDLE;
    };
    let Some(req) = find_request(c, handle) else {
        st.write(c, 0, 3);
        return 0;
    };
    let (rq, playing, cur_rate, new_rate) = {
        let ch = chan(c, s);
        (
            ch.requests[req],
            ch.allocated.front() == Some(&req),
            ch.cur_format.sample_rate,
            ch.new_format.sample_rate,
        )
    };
    if !rq.continuation {
        st.write(c, 0, 0);
        return 0;
    }
    let rate = u32::from(if playing {
        st.write(c, 0, 2);
        cur_rate
    } else {
        st.write(c, 0, 1);
        new_rate
    });
    st.write(c, 1, ms64(rq.current, rate));
    st.write(c, 2, ms64(rq.total.wrapping_sub(rq.current), rate));
    st.write(c, 3, divu(rq.outstanding.wrapping_mul(1000), rate));
    0
}

/// `int SNDSTRM_status(int stream, SNDSTRMSTATUS* out)` (0x3b7b48, `SNDSTRM_GetStatus`): fill
/// the caller's `out` (three words, cleared last to first) with stream `id`'s queued request
/// count, the handle of its playing request and how many milliseconds of audio are buffered:
/// the packet player's frames `* 1000 / rate` at the current format; when that is 0, the tap's
/// bytes (`STREAM_gettable`, capped at 0x3d0900) `* 1000` over the playing request's data rate
/// (unless that rate is 0). Nothing past the count without requests, nothing past the handle
/// without a current format. Returns -8 for a stream that is not open, else 0.
pub fn get_status(c: &mut Cpu, id: u32, out: u32) -> R<u32> {
    stream_status(c, id, &mut StatusOutput::Guest(out))
}

/// [`get_status`] into a value. A stream that is not open leaves three zero words.
pub fn get_status_value(c: &mut Cpu, id: u32) -> R<StreamStatus> {
    let mut words = [0; 3];
    let code = stream_status(c, id, &mut StatusOutput::Owned(&mut words))?;
    Ok(StreamStatus {
        code,
        state: words[0],
        request_handle: words[1],
        buffered_ms: words[2],
    })
}

fn stream_status(c: &mut Cpu, id: u32, out: &mut StatusOutput<'_>) -> R<u32> {
    out.write(c, 2, 0);
    out.write(c, 1, 0);
    out.write(c, 0, 0);
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let (count, front, rate) = {
        let ch = chan(c, s);
        let front = ch.allocated.front().map(|&r| ch.requests[r].handle);
        (
            ch.allocated.len() as u32,
            front,
            u32::from(ch.cur_format.sample_rate),
        )
    };
    out.write(c, 0, count);
    let Some(handle) = front else {
        return Ok(0);
    };
    out.write(c, 1, handle);
    if rate == 0 {
        return Ok(0);
    }
    // Buffered milliseconds.
    let packet = packet_of(c, s);
    let frames = packets::get_buffered_bytes(c, packet);
    let ms = divu(frames.wrapping_mul(1000), rate);
    out.write(c, 2, ms);
    if ms != 0 {
        return Ok(0);
    }
    // Nothing buffered: from the request's data rate and the tap's bytes instead.
    let request = out.read(c, 1);
    let Some(req) = find_request(c, request) else {
        panic!("SNDSTRM_status: stream {s}'s playing request {request:#x} is gone");
    };
    let rq_stream = (request & 0xff) as usize;
    if chan(c, rq_stream).requests[req].rate == 0 {
        return Ok(0);
    }
    let tap = chan(c, s).tap;
    let bytes = gcall(c, STREAM_GET_CHANNEL_BYTES, [tap])?;
    let total = chan(c, rq_stream).requests[req].rate;
    let ms = divu(bytes.min(BYTES_CAP).wrapping_mul(1000), total);
    out.write(c, 2, ms);
    Ok(0)
}

// --- Setters. --------------------------------------------------------------------------------

/// `int SNDSTRM_setVolume(int stream, int volume)` (0x3b7e70, `SNDSTRM_SetVolume`): store the
/// volume byte in the play options and set the voice's volume (`SND_SetVolume`); 0, or -8 for a
/// stream that is not open.
pub fn set_volume(c: &mut Cpu, id: u32, volume: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let voice = {
        let ch = chan(c, s);
        ch.opts.volume = volume as u8 as i8;
        ch.voice as u32
    };
    crate::snd::call_set_volume(c, voice, volume)?;
    Ok(0)
}

/// `int SNDSTRM_getVolume(int stream)` (0x3b7f18, `SNDSTRM_GetVolume`): the volume of the
/// stream's voice (`SND_GetVolume`), or the play options' volume (signed) when the voice is gone
/// (a negative answer); -8 for a stream that is not open.
pub fn get_volume(c: &mut Cpu, id: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let voice = chan(c, s).voice as u32;
    let volume = crate::snd::call_get_volume(c, voice)?;
    if (volume as i32) < 0 {
        return Ok(i32::from(chan(c, s).opts.volume) as u32);
    }
    Ok(volume)
}

/// `int SNDSTRM_fadeVolume(int stream, int fadeTime, int volume)` (0x3b7eb0,
/// `SNDSTRM_FadeVolume`): store the target volume byte and start the voice's volume ramp
/// (`SND_AutoVol(voice, fadeTime / 10, volume)`, a signed division); 0, or -8 for a stream that
/// is not open.
pub fn fade_volume(c: &mut Cpu, id: u32, fade_time: u32, volume: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let voice = {
        let ch = chan(c, s);
        ch.opts.volume = volume as u8 as i8;
        ch.voice as u32
    };
    crate::snd::call_fade_volume(c, voice, (fade_time as i32 / 10) as u32, volume)?;
    Ok(0)
}

/// `int SNDSTRM_set3dPos(int stream, int azimuth, int elevation)` (0x3b7f60, `SNDSTRM_SetPan`):
/// store both halfwords in the play options and set them on the voice (`SND_SetPan`); 0, or -8
/// for a stream that is not open.
pub fn set_pan(c: &mut Cpu, id: u32, azimuth: u32, elevation: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let voice = {
        let ch = chan(c, s);
        ch.opts.azimuth = azimuth as u16;
        ch.opts.elevation = elevation as u16 as i16;
        ch.voice as u32
    };
    crate::snd_handles::call_set_pan(c, voice, azimuth, elevation)?;
    Ok(0)
}

/// `int SNDSTRM_pitchmult(int stream, int pitch)` (0x3b7fb8, `SNDSTRM_SetPitch`): the pitch
/// multiplier, at most 0x4000 (signed compare), goes into the play options (halfword) and to the
/// voice (`SND_SetPitch`); 0, or -8 for a stream that is not open.
pub fn set_pitch(c: &mut Cpu, id: u32, pitch: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let pitch = if (pitch as i32) < MAX_PITCH as i32 + 1 {
        pitch
    } else {
        MAX_PITCH
    };
    let voice = {
        let ch = chan(c, s);
        ch.opts.pitch_mult = pitch as u16;
        ch.voice as u32
    };
    crate::snd_handles::call_set_pitch(c, voice, pitch)?;
    Ok(0)
}

/// `int SNDSTRM_setLowPass(int stream, int cutoff)` (0x3b80a0, `SNDSTRM_SetLowpass`): the cutoff
/// goes into the play options (halfword) and to the voice (`SND_SetLowpass`); 0, or -8 for a
/// stream that is not open.
pub fn set_lowpass(c: &mut Cpu, id: u32, cutoff: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let voice = {
        let ch = chan(c, s);
        ch.opts.lowpass = cutoff as u16;
        ch.voice as u32
    };
    crate::snd_fx::call_set_lowpass(c, voice, cutoff)?;
    Ok(0)
}

/// `int SNDSTRM_setDryLevel(int stream, int level)` (0x3b8010, `SNDSTRM_SetFxEnable`): the
/// level byte goes into the play options and to the voice (`SND_SetFxEnable`); 0, or -8 for a
/// stream that is not open.
pub fn set_fx_enable(c: &mut Cpu, id: u32, level: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let voice = {
        let ch = chan(c, s);
        ch.opts.dry_level = level as u8 as i8;
        ch.voice as u32
    };
    crate::snd_fx::call_set_fx_enable(c, voice, level)?;
    Ok(0)
}

/// `int SNDSTRM_setFxLevel(int stream, int bus, int level)` (0x3b8050, `SNDSTRM_SetAuxSend`):
/// the level byte goes into the play options and to the voice (`SND_SetAuxSend(voice, bus,
/// level)`); 0, or -8 for a stream that is not open.
pub fn set_aux_send(c: &mut Cpu, id: u32, bus: u32, level: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let voice = {
        let ch = chan(c, s);
        ch.opts.fx_level = level as u8 as i8;
        ch.voice as u32
    };
    crate::snd_util::call_set_aux_send(c, voice, bus, level)?;
    Ok(0)
}

/// `int SNDSTRM_timemult(int stream, int param)` (0x3b80e0, `SNDSTRM_SetChannelParam6a`): the
/// parameter's low halfword goes into the play options (`timemult`) and the parameter to the
/// voice (`SND_SetChannelParam6a`); 0, or -8 for a stream that is not open.
pub fn set_channel_param6a(c: &mut Cpu, id: u32, param: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let voice = {
        let ch = chan(c, s);
        ch.opts.time_mult = param as u16;
        ch.voice as u32
    };
    crate::snd_chan::call_set_channel_param6a(c, voice, param)?;
    Ok(0)
}

/// `int SNDSTRM_SetLowWater(int stream, int mark)` (0x3b8120): the stream file gets the low
/// water mark (`STREAM_setgreedylevel`); 0, or -8 for a stream that is not open.
pub fn set_low_water(c: &mut Cpu, id: u32, mark: u32) -> R<u32> {
    let Some(s) = lookup(c, id) else {
        return Ok(ERR_HANDLE);
    };
    let tap = chan(c, s).tap;
    crate::ea_stream::file::set_low_water(c, tap, mark)?;
    Ok(0)
}

// --- Register adapters. ----------------------------------------------------------------------

fn a_get_stream(c: &mut Cpu) {
    adapt(c, e_get_stream)
}

/// The old answer: the record's address (the caller's block), 0 when not open.
fn e_get_stream(c: &mut Cpu, a: &Args) -> Done {
    let rec = match get_stream(c, a.d(0)) {
        Some(s) => chan(c, s).record_addr(),
        None => 0,
    };
    Ok(Out::word(rec))
}

fn a_find_request(c: &mut Cpu) {
    adapt(c, e_find_request)
}

/// The old answer: the request's address in the old layout, 0 when not found.
fn e_find_request(c: &mut Cpu, a: &Args) -> Done {
    let handle = a.w(0);
    let at = match find_request(c, handle) {
        Some(req) => request_addr(c, (handle & 0xff) as usize, req),
        None => 0,
    };
    Ok(Out::word(at))
}

fn a_retire_request(c: &mut Cpu) {
    adapt(c, e_retire_request)
}

fn e_retire_request(c: &mut Cpu, a: &Args) -> Done {
    retire_request(c, a.w(0));
    Ok(Out::VOID)
}

fn a_count_open(c: &mut Cpu) {
    adapt(c, e_count_open)
}

fn e_count_open(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(count_open(c)))
}

fn a_open(c: &mut Cpu) {
    adapt(c, e_open)
}

fn e_open(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(open(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        a.w(6),
    )?))
}

fn a_create(c: &mut Cpu) {
    adapt(c, e_create)
}

fn e_create(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(create(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_open_ex(c: &mut Cpu) {
    adapt(c, e_open_ex)
}

fn e_open_ex(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(open_ex(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
    )?))
}

fn a_close(c: &mut Cpu) {
    adapt(c, e_close)
}

fn e_close(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(close(c, a.w(0))?))
}

fn a_close_all(c: &mut Cpu) {
    adapt(c, e_close_all)
}

fn e_close_all(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(close_all(c)?))
}

fn a_stop(c: &mut Cpu) {
    adapt(c, e_stop)
}

fn e_stop(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stop(c, a.w(0))?))
}

fn a_calc_mem_size(c: &mut Cpu) {
    adapt(c, e_calc_mem_size)
}

fn e_calc_mem_size(_: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(calc_mem_size(a.w(0), a.w(1))))
}

fn a_calc_mem_size_ex(c: &mut Cpu) {
    adapt(c, e_calc_mem_size_ex)
}

fn e_calc_mem_size_ex(_: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(calc_mem_size_ex(a.w(0), a.w(1))))
}

fn a_queue_request(c: &mut Cpu) {
    adapt(c, e_queue_request)
}

fn e_queue_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(queue_request(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_queue(c: &mut Cpu) {
    adapt(c, e_queue)
}

fn e_queue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(queue(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_queue_file(c: &mut Cpu) {
    adapt(c, e_queue_file)
}

fn e_queue_file(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(queue_file(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_queue_file_offset(c: &mut Cpu) {
    adapt(c, e_queue_file_offset)
}

fn e_queue_file_offset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(queue_file_offset(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_set_prebuffer(c: &mut Cpu) {
    adapt(c, e_set_prebuffer)
}

fn e_set_prebuffer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_prebuffer(c, a.w(0), a.w(1))?))
}

fn a_is_prebuffering(c: &mut Cpu) {
    adapt(c, e_is_prebuffering)
}

/// The register-level argument is the old record's address; it names the stream whose block
/// starts there.
fn e_is_prebuffering(c: &mut Cpu, a: &Args) -> Done {
    let rec = a.w(0);
    let Some(id) = id_of_record(c, rec) else {
        panic!("SNDSTRMI_isheld: {rec:#x} is not the record of an open stream");
    };
    Ok(Out::word(u32::from(is_prebuffering(c, id)?)))
}

fn a_get_request_status(c: &mut Cpu) {
    adapt(c, e_get_request_status)
}

fn e_get_request_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_request_status(c, a.w(0), a.w(1))?))
}

fn a_get_status(c: &mut Cpu) {
    adapt(c, e_get_status)
}

fn e_get_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_status(c, a.w(0), a.w(1))?))
}

fn a_set_volume(c: &mut Cpu) {
    adapt(c, e_set_volume)
}

fn e_set_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_volume(c, a.w(0), a.w(1))?))
}

fn a_get_volume(c: &mut Cpu) {
    adapt(c, e_get_volume)
}

fn e_get_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_volume(c, a.w(0))?))
}

fn a_fade_volume(c: &mut Cpu) {
    adapt(c, e_fade_volume)
}

fn e_fade_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fade_volume(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_set_pan(c: &mut Cpu) {
    adapt(c, e_set_pan)
}

fn e_set_pan(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_pan(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_set_pitch(c: &mut Cpu) {
    adapt(c, e_set_pitch)
}

fn e_set_pitch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_pitch(c, a.w(0), a.w(1))?))
}

fn a_set_lowpass(c: &mut Cpu) {
    adapt(c, e_set_lowpass)
}

fn e_set_lowpass(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_lowpass(c, a.w(0), a.w(1))?))
}

fn a_set_fx_enable(c: &mut Cpu) {
    adapt(c, e_set_fx_enable)
}

fn e_set_fx_enable(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_fx_enable(c, a.w(0), a.w(1))?))
}

fn a_set_aux_send(c: &mut Cpu) {
    adapt(c, e_set_aux_send)
}

fn e_set_aux_send(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_aux_send(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_set_channel_param6a(c: &mut Cpu) {
    adapt(c, e_set_channel_param6a)
}

fn e_set_channel_param6a(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_channel_param6a(c, a.w(0), a.w(1))?))
}

fn a_set_low_water(c: &mut Cpu) {
    adapt(c, e_set_low_water)
}

fn e_set_low_water(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_low_water(c, a.w(0), a.w(1))?))
}

/// The replacements of this file: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_6a38, a_get_stream, "SNDSTRM_GetStream"),
    (0x003b_7a70, a_find_request, "SNDSTRM_FindRequest"),
    (0x003b_6a70, a_retire_request, "SNDSTRM_RetireRequest"),
    (0x003b_7410, a_count_open, "SNDSTRM_CountOpen"),
    (0x003b_7450, a_open, "SNDSTRM_Open"),
    (0x003b_7818, a_create, "SNDSTRM_Create"),
    (0x003b_7e38, a_open_ex, "SNDSTRM_OpenEx"),
    (0x003b_7838, a_close, "SNDSTRM_Close"),
    (0x003b_69d8, a_close_all, "SNDSTRM_CloseAll"),
    (0x003b_78f8, a_stop, "SNDSTRM_Stop"),
    (0x003b_7ac8, a_calc_mem_size, "SNDSTRM_CalcMemSize"),
    (0x003b_7b00, a_calc_mem_size_ex, "SNDSTRM_CalcMemSizeEx"),
    (0x003b_76e8, a_queue_request, "SNDSTRM_QueueRequest"),
    (0x003b_78d8, a_queue, "SNDSTRM_Queue"),
    (0x003b_7de8, a_queue_file, "SNDSTRM_QueueFile"),
    (0x003b_7e10, a_queue_file_offset, "SNDSTRM_QueueFileOffset"),
    (0x003b_7d80, a_set_prebuffer, "SNDSTRM_SetPrebuffer"),
    (0x003b_70f8, a_is_prebuffering, "SNDSTRM_IsPrebuffering"),
    (
        0x003b_7c40,
        a_get_request_status,
        "SNDSTRM_GetRequestStatus",
    ),
    (0x003b_7b48, a_get_status, "SNDSTRM_GetStatus"),
    (0x003b_7e70, a_set_volume, "SNDSTRM_SetVolume"),
    (0x003b_7f18, a_get_volume, "SNDSTRM_GetVolume"),
    (0x003b_7eb0, a_fade_volume, "SNDSTRM_FadeVolume"),
    (0x003b_7f60, a_set_pan, "SNDSTRM_SetPan"),
    (0x003b_7fb8, a_set_pitch, "SNDSTRM_SetPitch"),
    (0x003b_80a0, a_set_lowpass, "SNDSTRM_SetLowpass"),
    (0x003b_8010, a_set_fx_enable, "SNDSTRM_SetFxEnable"),
    (0x003b_8050, a_set_aux_send, "SNDSTRM_SetAuxSend"),
    (
        0x003b_80e0,
        a_set_channel_param6a,
        "SNDSTRM_SetChannelParam6a",
    ),
    (0x003b_8120, a_set_low_water, "SNDSTRM_SetLowWater"),
];

// --- Direct calls. ---------------------------------------------------------------------------

type Slot = OnceLock<PortSlot>;

/// A direct call of this file's entry point at `at` (the `call_*` functions of
/// `tools/direct_calls.py`): the typed `body` on the caller's arguments `x`, or the slot by
/// address when something re-hooked it after the ports were installed (a test's fake,
/// `SSX3_DIRECT`).
fn direct(
    c: &mut Cpu,
    at: u32,
    slot: &'static Slot,
    mine: GuestFn,
    x: &[u32],
    body: impl FnOnce(&mut Cpu) -> R<u32>,
) -> R<u32> {
    if slot
        .get_or_init(|| ssx3_game_base::ports::slot(at))
        .rehooked(mine)
    {
        return gcall(c, at, x);
    }
    let mut ints = [0u64; 8];
    for (lane, v) in ints.iter_mut().zip(x) {
        *lane = sx(*v);
    }
    let _call = ssx3_game_base::ports::Direct::enter(at, ints);
    body(c)
}

/// `SNDSTRM_Create` called directly.
pub fn call_adapt_create(c: &mut Cpu, x0: u32, x1: u32, x2: u32, x3: u32, x4: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(
        c,
        0x003b_7818,
        &SLOT,
        a_create,
        &[x0, x1, x2, x3, x4],
        |c| create(c, x0, x1, x2, x3, x4),
    )
}

/// `SNDSTRM_Close` called directly.
pub fn call_adapt_close(c: &mut Cpu, x0: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_7838, &SLOT, a_close, &[x0], |c| close(c, x0))
}

/// `SNDSTRM_Stop` called directly.
pub fn call_adapt_stop(c: &mut Cpu, x0: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_78f8, &SLOT, a_stop, &[x0], |c| stop(c, x0))
}

/// `SNDSTRM_Queue` called directly.
pub fn call_queue(c: &mut Cpu, x0: u32, x1: u32, x2: u32, x3: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_78d8, &SLOT, a_queue, &[x0, x1, x2, x3], |c| {
        queue(c, x0, x1, x2, x3)
    })
}

/// `SNDSTRM_QueueFileOffset` called directly.
pub fn call_adapt_queue_file_offset(c: &mut Cpu, x0: u32, x1: u32, x2: u32, x3: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(
        c,
        0x003b_7e10,
        &SLOT,
        a_queue_file_offset,
        &[x0, x1, x2, x3],
        |c| queue_file_offset(c, x0, x1, x2, x3),
    )
}

/// `SNDSTRM_SetPrebuffer` called directly.
pub fn call_adapt_set_prebuffer(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_7d80, &SLOT, a_set_prebuffer, &[x0, x1], |c| {
        set_prebuffer(c, x0, x1)
    })
}

/// `SNDSTRM_GetStatus` called directly.
pub fn call_adapt_get_status(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_7b48, &SLOT, a_get_status, &[x0, x1], |c| {
        get_status(c, x0, x1)
    })
}

/// `SNDSTRM_SetVolume` called directly.
pub fn call_adapt_set_volume(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_7e70, &SLOT, a_set_volume, &[x0, x1], |c| {
        set_volume(c, x0, x1)
    })
}

/// `SNDSTRM_GetVolume` called directly.
pub fn call_adapt_get_volume(c: &mut Cpu, x0: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_7f18, &SLOT, a_get_volume, &[x0], |c| {
        get_volume(c, x0)
    })
}

/// `SNDSTRM_FadeVolume` called directly.
pub fn call_adapt_fade_volume(c: &mut Cpu, x0: u32, x1: u32, x2: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_7eb0, &SLOT, a_fade_volume, &[x0, x1, x2], |c| {
        fade_volume(c, x0, x1, x2)
    })
}

/// `SNDSTRM_SetPan` called directly.
pub fn call_adapt_set_pan(c: &mut Cpu, x0: u32, x1: u32, x2: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_7f60, &SLOT, a_set_pan, &[x0, x1, x2], |c| {
        set_pan(c, x0, x1, x2)
    })
}

/// `SNDSTRM_SetPitch` called directly.
pub fn call_adapt_set_pitch(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_7fb8, &SLOT, a_set_pitch, &[x0, x1], |c| {
        set_pitch(c, x0, x1)
    })
}

/// `SNDSTRM_SetFxEnable` called directly.
pub fn call_adapt_set_fx_enable(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_8010, &SLOT, a_set_fx_enable, &[x0, x1], |c| {
        set_fx_enable(c, x0, x1)
    })
}

/// `SNDSTRM_SetAuxSend` called directly.
pub fn call_adapt_set_aux_send(c: &mut Cpu, x0: u32, x1: u32, x2: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003b_8050, &SLOT, a_set_aux_send, &[x0, x1, x2], |c| {
        set_aux_send(c, x0, x1, x2)
    })
}

/// `SNDSTRM_SetChannelParam6a` called directly.
pub fn call_adapt_set_channel_param6a(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(
        c,
        0x003b_80e0,
        &SLOT,
        a_set_channel_param6a,
        &[x0, x1],
        |c| set_channel_param6a(c, x0, x1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine with eight stream slots and empty tables of that size.
    fn machine() -> Box<Cpu> {
        let mut c = Cpu::detached();
        c.bus.write8(crate::snd_state::SNDGS + 0x46, 8);
        let n = slot_count(&mut c);
        streams(&mut c).grow(n);
        c
    }

    /// Stream `id` open with `n` free requests (no file, no voice).
    fn open_at(c: &mut Cpu, id: usize, n: usize) {
        let mut ch = StreamChannel::new(0x0020_0000 + 0x4000 * id as u32, 0x4000, n);
        ch.voice = -1;
        ch.packet = id as i32;
        streams(c).channels[id] = Some(ch);
    }

    /// Queue a request with `handle` on stream `id` as `SNDSTRMI_queue` does; its index.
    fn queue_at(c: &mut Cpu, id: usize, handle: u32) -> usize {
        let ch = chan(c, id);
        let r = ch.free.pop().expect("a free request");
        ch.requests[r] = StreamRequest {
            handle,
            ..StreamRequest::default()
        };
        ch.allocated.push_back(r);
        r
    }

    #[test]
    fn streams_are_looked_up_below_the_stream_count() {
        let mut c = machine();
        assert_eq!(count_open(&mut c), 0);
        open_at(&mut c, 0, 2);
        open_at(&mut c, 5, 2);
        assert_eq!(count_open(&mut c), 2);
        assert_eq!(get_stream(&mut c, 5), Some(5));
        assert_eq!(get_stream(&mut c, 1), None);
        assert_eq!(get_stream(&mut c, 8), None);
        assert_eq!(get_stream(&mut c, u64::MAX), None);
        // An id word is sign-extended: -1 is out of range, not slot 0xffffffff.
        assert_eq!(lookup(&mut c, u32::MAX), None);
        assert_eq!(lookup(&mut c, 0), Some(0));
        // The old answer of the entry point is the record address, the caller's block.
        assert_eq!(chan(&mut c, 5).record_addr(), 0x0021_4000);
        assert_eq!(id_of_record(&mut c, 0x0021_4000), Some(5));
        assert_eq!(id_of_record(&mut c, 0x0021_4004), None);
    }

    #[test]
    fn requests_are_found_by_handle_and_retired_to_the_free_head() {
        let mut c = machine();
        open_at(&mut c, 3, 4);
        // Free in push order: the first taken is the last node.
        let a = queue_at(&mut c, 3, 0x103);
        let b = queue_at(&mut c, 3, 0x203);
        assert_eq!((a, b), (3, 2));
        assert_eq!(find_request(&mut c, 0x203), Some(2));
        assert_eq!(find_request(&mut c, 0x303), None);
        assert_eq!(find_request(&mut c, 0x8000_0203), None);
        // Stream 4 is not open.
        assert_eq!(find_request(&mut c, 0x204), None);
        assert_eq!(request_addr(&mut c, 3, 2), 0x0020_c000 + 0x138 + 2 * 0x28);

        chan(&mut c, 3).parsing = Some(a);
        retire_request(&mut c, 0x103);
        let ch = chan(&mut c, 3);
        assert_eq!(ch.allocated.iter().copied().collect::<Vec<_>>(), vec![2]);
        assert_eq!(ch.free, vec![0, 1, 3]);
        assert_eq!(ch.parsing, None);
        retire_request(&mut c, 0x203);
        assert!(chan(&mut c, 3).allocated.is_empty());
        assert_eq!(chan(&mut c, 3).free.last(), Some(&2));
    }

    #[test]
    #[should_panic(expected = "no stream has request")]
    fn retiring_an_unknown_request_halts() {
        let mut c = machine();
        open_at(&mut c, 1, 2);
        retire_request(&mut c, 0x101);
    }

    #[test]
    fn request_status_states_and_milliseconds() {
        let mut c = machine();
        assert_eq!(
            get_request_status_value(&mut c, 0x8000_0000).expect("no guest call"),
            RequestStatus {
                code: ERR_HANDLE,
                state: 0,
                position_ms: 0,
                remaining_ms: 0,
                outstanding_ms: 0
            }
        );
        assert_eq!(
            get_request_status_value(&mut c, 0x102)
                .expect("no guest call")
                .code,
            ERR_HANDLE
        );
        open_at(&mut c, 2, 4);
        // Unknown request: state 3.
        let st = get_request_status_value(&mut c, 0x102).expect("no guest call");
        assert_eq!((st.code, st.state), (0, 3));
        let playing = queue_at(&mut c, 2, 0x102);
        let queued = queue_at(&mut c, 2, 0x202);
        // Not active yet: state 0.
        let st = get_request_status_value(&mut c, 0x102).expect("no guest call");
        assert_eq!((st.code, st.state, st.position_ms), (0, 0, 0));
        {
            let ch = chan(&mut c, 2);
            ch.cur_format.sample_rate = 22050;
            ch.new_format.sample_rate = 32000;
            for (r, cur, total) in [(playing, 22050, 66150), (queued, 16000, 32000)] {
                let rq = &mut ch.requests[r];
                rq.continuation = true;
                rq.current = cur;
                rq.total = total;
                rq.outstanding = 2205;
            }
        }
        let st = get_request_status_value(&mut c, 0x102).expect("no guest call");
        assert_eq!(
            (st.state, st.position_ms, st.remaining_ms, st.outstanding_ms),
            (2, 1000, 2000, 100)
        );
        let st = get_request_status_value(&mut c, 0x202).expect("no guest call");
        assert_eq!(
            (st.state, st.position_ms, st.remaining_ms, st.outstanding_ms),
            (1, 500, 500, 68)
        );
        // The 64-bit product does not wrap where the 32-bit one would.
        chan(&mut c, 2).requests[playing].current = 0x0100_0000;
        let st = get_request_status_value(&mut c, 0x102).expect("no guest call");
        assert_eq!(
            st.position_ms,
            (u64::from(0x0100_0000u32) * 1000 / 22050) as u32
        );
        // A zero rate: the EE's all-ones quotient for the 32-bit division.
        chan(&mut c, 2).cur_format.sample_rate = 0;
        let st = get_request_status_value(&mut c, 0x102).expect("no guest call");
        assert_eq!(st.outstanding_ms, u32::MAX);
    }

    #[test]
    fn stream_status_stops_at_the_count_and_the_handle() {
        let mut c = machine();
        let st = get_status_value(&mut c, 1).expect("no guest call");
        assert_eq!((st.code, st.state, st.request_handle), (ERR_HANDLE, 0, 0));
        open_at(&mut c, 1, 4);
        let st = get_status_value(&mut c, 1).expect("no guest call");
        assert_eq!((st.code, st.state, st.request_handle), (0, 0, 0));
        queue_at(&mut c, 1, 0x101);
        queue_at(&mut c, 1, 0x201);
        // No current format yet: the count and the playing request's handle only.
        let st = get_status_value(&mut c, 1).expect("no guest call");
        assert_eq!(
            (st.code, st.state, st.request_handle, st.buffered_ms),
            (0, 2, 0x101, 0)
        );
    }

    #[test]
    fn the_prebuffer_test_answers_early_without_the_file() {
        let mut c = machine();
        open_at(&mut c, 0, 2);
        assert!(!is_prebuffering(&mut c, 0).expect("no guest call"));
        let r = queue_at(&mut c, 0, 0x100);
        chan(&mut c, 0).parsing = Some(r);
        // No data rate yet.
        chan(&mut c, 0).requests[r].hold = -1;
        assert!(!is_prebuffering(&mut c, 0).expect("no guest call"));
        chan(&mut c, 0).requests[r].rate = 44100;
        assert!(is_prebuffering(&mut c, 0).expect("no guest call"));
        chan(&mut c, 0).requests[r].hold = 0;
        assert!(!is_prebuffering(&mut c, 0).expect("no guest call"));
    }

    #[test]
    fn the_memory_sizes_add_the_record_the_requests_and_the_slot() {
        // SNDSTRM_overheadtap(8, 300): 0x138 + 8 * 0x28 and 300 entries of the packet slot.
        assert_eq!(calc_mem_size(8, 300), 0x278 + 300 * 32 + 0x9c);
        assert_eq!(calc_mem_size(2, 150), 0x188 + 150 * 32 + 0x9c);
        assert_eq!(divu(7, 0), u32::MAX);
        assert_eq!(ms64(u32::MAX, 1000), u32::MAX);
    }
}
