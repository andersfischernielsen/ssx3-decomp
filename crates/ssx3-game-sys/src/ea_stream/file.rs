//! The EA stream files' setup, requests, setters and queries over typed state (EA REAL
//! `stream.c`; moved from `ealib.rs`, `ea_stream_file.rs`, `ssx3-game-misc/src/misc_11.rs` and
//! `misc_12.rs`): `STREAM_overhead` / `STREAM_create` / `STREAM_destroy`, `STREAM_kill` /
//! `STREAM_cancelrequest`, queueing a file range or a memory block (`STREAM_queuefile` /
//! `STREAM_queuemem`), the request pool (`getfreerequest`, `queuerequest`, `freerequest`,
//! `locaterequest1`), the setters (`STREAM_setpriority`, `setgreedylevel`, `setgreedystate`,
//! `setfilter`) and queries (`STREAM_taphandle`, `tapnum`, `state`, `buffersize`, `bufferusage`,
//! `gettable`, `isendofstream`, `taprequestid`, `requeststate`), `validatehandle` and
//! `inbetween`.
//!
//! The header, the requests, the filters and the taps are [`StreamFile`] values in
//! [`files`](super::state::files); a request is its index into [`StreamFile::requests`]. Every
//! entry point takes a tap handle (the guest address of the tap's old 0x10-byte entry,
//! [`StreamFiles::validate`](super::state::StreamFiles::validate)); the internal functions take
//! the header (block) address, as the old ones took the header pointer. The chunk headers in
//! the ring (the kill and cancel walks read and write them) and the caller's chunk list
//! `STREAM_queuemem` measures go through [`super::ring`] (the typed state's bytes in an owned
//! ring, guest memory elsewhere); `STREAM_destroy` gives an owned ring back to guest memory
//! ([`ring::release`]) before the record is dropped. What stays guest memory is used as before:
//! the caller's name `STREAM_queuefile` copies (into [`Name`]), the out-words of
//! `validatehandle` called by address, and the EAFile layer (called through its `call_*`
//! wrappers).
//!
//! The read side (`restartstream`, `startnextrequest`, `decbufferusage`, `STREAM_get`,
//! `STREAM_release`, the callbacks) is `super::read`, called as plain Rust.
//!
//! Not reproduced on purpose (besides cycle charges, saved registers and register garbage):
//! - the mutex at `header + 4` (`EAMutex_Init` / `Lock` / `Unlock` / `Destroy`): one loop,
//!   nothing else runs inside these functions;
//! - the header and array writes into the caller's block, and `MEM_clear(fname, 0x100)`: those
//!   bytes are the typed state now (owned by the guard in guard builds); `strncpy` into a request
//!   is [`Name::strncpy`] (no guest call);
//! - writes and reads through a null request pointer (`freerequest` with no `prev` / `next`
//!   where the list says there must be one, `STREAM_kill` whose queue emptied, `taprequestid`
//!   with no first request while a tap holds data): they halt with a message;
//! - the request records' guest addresses inside the typed code: the register adapters of the
//!   pool functions still take and return them (the old layout,
//!   [`Layout::request`](super::state::Layout::request)).

use super::read;
use super::ring;
use super::state::{
    Filter, Name, ReadState, RequestKind, RequestState, StreamFile, addr, chunk, files,
    guard_moved_ranges, guard_release, overhead,
};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::{GuestFn, PortSlot};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use std::sync::OnceLock;

type R<T> = Result<T, Unwound>;

// --- Constants. ------------------------------------------------------------------------------

/// What `validatehandle` answers for a bad handle (and what the setters left in `v0` then).
const INVALID: u32 = 1;
/// `STREAM_destroy`: the priority of the synchronous close of the open file
/// (`FILESYS_closesync(fhandle, 100)`).
const CLOSE_PRIORITY: u32 = 100;
/// Polls of `STREAM_destroy` for the stream to leave the reading state before the machine stops
/// (only a timer callback can finish the read in flight).
const DESTROY_POLLS: u32 = 0x10_0000;

// --- Helpers. --------------------------------------------------------------------------------

/// A halt: the machine stops with a message; the caller returns at once.
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Unwound
}

#[cfg(test)]
fn rw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn ww(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, u64::from(v));
}

/// The open stream file at `header` (a header a validated handle or the read side gave).
fn file(c: &mut Cpu, header: u32) -> &mut StreamFile {
    files(c)
        .file_mut(header)
        .unwrap_or_else(|| panic!("EA stream files: no stream file at {header:#x}"))
}

/// The index of the request whose old record is at `at` (an adapter's argument), `None` when
/// `at` is no request record of `f`.
fn request_index(f: &StreamFile, at: u32) -> Option<usize> {
    let off = at.wrapping_sub(f.layout().requests);
    let i = (off / addr::REQUEST_SIZE) as usize;
    (off.is_multiple_of(addr::REQUEST_SIZE) && i < f.requests.len()).then_some(i)
}

/// The old record address of request `req` (0 for none), what the register-level pool
/// functions handed out.
fn request_addr(f: &StreamFile, req: Option<usize>) -> u32 {
    req.map_or(0, |i| f.layout().request(i))
}

// --- Validation and the ring test. -------------------------------------------------------------

/// What a valid stream handle answers: its stream header and its tap entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ValidStream {
    /// The stream header (the caller's block; the old `*strmptr`).
    pub stream: u32,
    /// The tap handle itself (the old `*tapptr`).
    pub channel: u32,
}

/// `int validatehandle(int** handle, int** strmptr, int*** tapptr)` (0x3dfbd0,
/// `StreamFile_Validate`) for typed callers: the header and the tap handle of a valid handle,
/// `None` for 0 or an address that is no tap of an open stream file ([`StreamFiles::validate`]).
/// A handle whose low word is 0 was invalid in the old code too.
///
/// [`StreamFiles::validate`]: super::state::StreamFiles::validate
pub fn stream_file_validate_value(c: &mut Cpu, handle: u64) -> Option<ValidStream> {
    let handle = handle as u32;
    files(c).validate(handle).map(|(header, _)| ValidStream {
        stream: header,
        channel: handle,
    })
}

/// `validatehandle` (0x3dfbd0) with its two out-words (guest memory of a register-level
/// caller): 1 and nothing stored for a bad handle; otherwise the tap handle at `channel_out`,
/// then the header at `stream_out`, and 0.
pub fn stream_file_validate(c: &mut Cpu, handle: u64, stream_out: u32, channel_out: u32) -> u32 {
    match stream_file_validate_value(c, handle) {
        None => INVALID,
        Some(v) => {
            ww(c, channel_out, v.channel);
            ww(c, stream_out, v.stream);
            0
        }
    }
}

/// `int inbetween(u32 start, u32 end, u32 addr)` (0x3dfc08, `StreamFile_RingInRange`): whether
/// `pos` lies in `[start, end)` of a ring, where a range with `end` below `start` wraps past the
/// top. Unsigned compares.
pub fn ring_in_range(start: u32, end: u32, pos: u32) -> bool {
    if end < start {
        pos >= start || pos < end
    } else {
        pos >= start && pos < end
    }
}

/// [`ring_in_range`] on whole 64-bit registers, as a register-level caller hands them over (the
/// compiled leaf compares the registers unsigned).
pub fn stream_file_ring_in_range(start: u64, end: u64, pos: u64) -> bool {
    if end < start {
        pos >= start || pos < end
    } else {
        pos >= start && pos < end
    }
}

// --- The request pool. -------------------------------------------------------------------------

/// `STREAMREQUESTtag* getfreerequest(STREAMHEADERtag* strm)` (0x3dfcd8,
/// `StreamFile_AllocRequest`): pop the free list and give the request the next serial
/// ([`StreamFiles::next_serial`](super::state::StreamFiles::next_serial)) above its slot byte;
/// `None` when no request is free (the serial does not move then) or no stream file is at
/// `header`.
pub fn alloc_request(c: &mut Cpu, header: u32) -> Option<usize> {
    let s = files(c);
    let req = s.file(header)?.free_req?;
    let serial = s.next_serial();
    let f = s.file_mut(header)?;
    let r = &mut f.requests[req];
    let next = r.next;
    r.id = (r.id & 0xff) | serial;
    f.free_req = next;
    Some(req)
}

/// `void queuerequest(STREAMHEADERtag* strm, STREAMREQUESTtag* req)` (0x3dfd58,
/// `StreamFile_EnqueueRequest`): mark the request pending with no next and append it to the
/// queue; an empty queue makes it first, current and last.
pub fn enqueue_request(c: &mut Cpu, header: u32, req: usize) {
    let f = file(c, header);
    f.requests[req].next = None;
    f.requests[req].state = RequestState::Pending;
    match f.last_req {
        None => {
            f.requests[req].prev = None;
            f.first_req = Some(req);
            f.cur_req = Some(req);
            f.last_req = Some(req);
        }
        Some(last) => {
            f.requests[req].prev = Some(last);
            f.requests[last].next = Some(req);
            f.last_req = Some(req);
        }
    }
}

/// `STREAMREQUESTtag* locaterequest1(STREAMHEADERtag* stream, int requestId)` (0x3dfdd0,
/// `StreamFile_LookupRequest`): the request in slot `id & 0xff` (compared signed with the
/// request count) when its id is `id` and it is in use; `None` otherwise, also when no stream
/// file is at `header`.
pub fn lookup_request(c: &mut Cpu, header: u32, id: u32) -> Option<usize> {
    let f = files(c).file(header)?;
    let slot = id & 0xff;
    if slot as i32 >= f.requests.len() as i32 {
        return None;
    }
    let r = &f.requests[slot as usize];
    (r.id == id && r.state != RequestState::Free).then_some(slot as usize)
}

/// `void freerequest(STREAMHEADERtag* stream, STREAMREQUESTtag* n)` (0x3dfe18,
/// `StreamFile_FreeRequest`): unlink the request from the queue (`firstreq` / `lastreq`, else
/// its neighbours; `curreq` moves to its next, else its previous request), mark it free and push
/// it on the free list. Its `prev` stays as it was.
///
/// A request with no `prev` that is not first (or no `next` that is not last) was written
/// through a null pointer: that cannot happen with a well-formed queue, and panics.
pub fn free_request(c: &mut Cpu, header: u32, req: usize) {
    let f = file(c, header);
    let (prev, next) = (f.requests[req].prev, f.requests[req].next);
    if f.first_req == Some(req) {
        f.first_req = next;
    } else {
        match prev {
            Some(p) => f.requests[p].next = next,
            None => {
                panic!("freerequest: request {req} of {header:#x} is not first and has no prev")
            }
        }
    }
    if f.last_req == Some(req) {
        f.last_req = prev;
    } else {
        match next {
            Some(n) => f.requests[n].prev = prev,
            None => panic!("freerequest: request {req} of {header:#x} is not last and has no next"),
        }
    }
    if f.cur_req == Some(req) {
        f.cur_req = next.or(prev);
    }
    f.requests[req].state = RequestState::Free;
    f.requests[req].next = f.free_req;
    f.free_req = Some(req);
}

// --- Create, destroy, kill, cancel. ------------------------------------------------------------

/// `int STREAM_overhead(int requests, int filters, int taps)` (0x3e06b0,
/// `StreamFile_CalcMemSize`): the bookkeeping bytes of a stream file ([`overhead`]).
pub fn calc_mem_size(requests: u32, filters: u32, taps: u32) -> u32 {
    overhead(requests, filters, taps)
}

/// `void* STREAM_create(int requests, int filters, int taps, char* mem, int size)` (0x3e06d8,
/// `StreamFile_Create`): check the counts (2 to 0x100 requests, 1 to 0x10 filters, 1 to
/// `filters` taps, at least 0x1800 data bytes after [`overhead`]; all signed) and open the
/// stream file in `mem`: the typed record ([`StreamFile::new`]: the ring at its old place in the
/// block, the tap handles at the old tap entries), owned by the guard in guard builds. Returns
/// tap 1's handle, or 0 when a check fails.
pub fn create(c: &mut Cpu, requests: u32, filters: u32, taps: u32, mem: u32, size: u32) -> u32 {
    let avail = size.wrapping_sub(overhead(requests, filters, taps)) as i32;
    if avail < addr::MIN_DATA {
        return 0;
    }
    if (requests as i32) < addr::MIN_REQUESTS || (requests as i32) > addr::MAX_REQUESTS {
        return 0;
    }
    if filters.wrapping_sub(1) >= addr::MAX_FILTERS as u32 {
        return 0;
    }
    if (taps as i32) <= 0 || (filters as i32) < (taps as i32) {
        return 0;
    }
    let f = StreamFile::new(
        mem,
        size,
        requests as usize,
        filters as usize,
        taps as usize,
    );
    let handle = f.tap_addr(0);
    files(c).insert(f);
    guard_moved_ranges(c, mem);
    handle
}

/// `void STREAM_destroy(int handle)` (0x3e0a28, `StreamFile_Destroy`): kill the stream
/// ([`cancel_all`]), wait while a read is in flight (state running: `THREAD_iscurrent` /
/// `SYNCTASK_run` (`EATimer_ServiceCallbacks`) / `THREAD_yield`, as before), clear the id, give
/// an owned ring's bytes back to guest memory ([`ring::release`]) and drop the record, then close
/// the open file (`FILESYS_closesync(fhandle, 100)`).
///
/// The result is what the old body left in `v0`: 1 for a bad handle, the close's result, or the
/// header when no file was open.
pub fn destroy(c: &mut Cpu, handle: u32) -> R<u32> {
    let Some((header, _)) = files(c).validate(handle) else {
        return Ok(INVALID);
    };
    cancel_all(c, handle)?;
    let mut polls = 0u32;
    while file(c, header).state == ReadState::Running {
        if crate::eafile::call_adapt_thread_is_current(c, 0)? != 0 {
            crate::ealib::call_adapt_timer_service_callbacks(c, 0)?;
        }
        crate::eafile::call_adapt_thread_yield(c, 0)?;
        polls += 1;
        if polls >= DESTROY_POLLS && file(c, header).state == ReadState::Running {
            return Err(halt(
                c,
                "STREAM_destroy: the stream never left the reading state",
            ));
        }
    }
    let fhandle = {
        let f = file(c, header);
        f.id_ok = false;
        f.fhandle
    };
    ring::release(c, header);
    guard_release(c, header);
    files(c).remove(header);
    if fhandle == 0 {
        return Ok(header);
    }
    crate::eafile::call_adapt_close(c, fhandle, CLOSE_PRIORITY)
}

/// `void STREAM_kill(int handle)` (0x3e1110, `StreamFile_CancelAll`): cancel the last request
/// while it is pending or executing ([`cancel_request`]), free the requests before the current
/// one, mark the current one cancelled, empty every tap, give back the whole buffer usage
/// (`decbufferusage`), turn the ring's chunks from `datastart` to `datatail` into released
/// chunks, and when stopped (state 2) reset the ring (when the walk ended at `bufferstart`) or
/// pad the last chunk to a 64-byte `datatail`, and go idle. Nothing without a queued request.
pub fn cancel_all(c: &mut Cpu, handle: u32) -> R<()> {
    let Some((header, _)) = files(c).validate(handle) else {
        return Ok(());
    };
    let Some(mut last) = file(c, header).last_req else {
        return Ok(());
    };
    loop {
        let (state, id) = {
            let r = &file(c, header).requests[last];
            (r.state.as_u32(), r.id)
        };
        if state.wrapping_sub(1) >= 2 {
            break;
        }
        cancel_request(c, handle, id)?;
        let now = file(c, header).last_req;
        last = match now {
            Some(r) => r,
            None => {
                return Err(halt(
                    c,
                    "STREAM_kill: the queue emptied while cancelling (read through a null request)",
                ));
            }
        };
    }
    loop {
        let (first, cur) = {
            let f = file(c, header);
            (f.first_req, f.cur_req)
        };
        if first == cur {
            break;
        }
        let Some(first) = first else {
            return Err(halt(
                c,
                "STREAM_kill: no first request before the current one",
            ));
        };
        free_request(c, header, first);
    }
    let cur = file(c, header).cur_req;
    let Some(cur) = cur else {
        return Err(halt(c, "STREAM_kill: no current request to mark cancelled"));
    };
    let usage = {
        let f = file(c, header);
        f.requests[cur].state = RequestState::Cancelled;
        for t in &mut f.taps {
            t.gettable = 0;
        }
        f.buffer_usage as u32
    };
    read::consume_bytes(c, header, usage)?;
    // Released chunks over the ring from `datastart` to `datatail`.
    let (mut at, tail) = {
        let f = file(c, header);
        (f.data_start, f.data_tail)
    };
    let mut size = 0u32;
    while at != tail {
        if ring::read32(c, at) != chunk::WRAP {
            size = ring::read32(c, at.wrapping_add(4)) & chunk::SIZE_MASK;
            ring::write32(c, at, chunk::RELEASED);
            ring::write32(c, at.wrapping_add(4), size);
            at = at.wrapping_add(size);
        } else {
            at = file(c, header).buffer_start;
        }
    }
    let f = file(c, header);
    if f.state != ReadState::Stopped {
        return Ok(());
    }
    if at == f.buffer_start {
        f.data_tail = f.actual_buffer_start;
        f.buffer_start = f.data_tail;
    } else {
        let tail = f.data_tail;
        let pad = match 0x40 - (tail & 0x3f) {
            0x40 => 0,
            p => p,
        };
        let last_chunk = tail.wrapping_sub(size);
        f.data_tail = tail.wrapping_add(pad);
        f.state = ReadState::Idle;
        ring::write32(c, last_chunk.wrapping_add(4), size.wrapping_add(pad));
        return Ok(());
    }
    f.state = ReadState::Idle;
    Ok(())
}

/// `void STREAM_cancelrequest(int handle, int id)` (0x3e0e90, `StreamFile_CancelRequest`):
/// free a pending request; mark an executing or completed one cancelled and throw away the
/// chunks it delivered: its ring range runs from its `datastart` (`datastart` of the stream for
/// the first request) to the next started request's `datastart` (else `datatail`). A tap whose
/// read position lies before the range (`inbetween(datastart, from, getptr)`) has its chunks in
/// the range released in the ring (taken off its `gettable` and the buffer usage); a tap whose
/// read position is inside the range is drained through `STREAM_get` / `STREAM_release`.
pub fn cancel_request(c: &mut Cpu, handle: u32, id: u32) -> R<()> {
    let Some((header, _)) = files(c).validate(handle) else {
        return Ok(());
    };
    let range = match lookup_request(c, header, id) {
        None => None,
        Some(req) => match file(c, header).requests[req].state {
            RequestState::Cancelled => None,
            RequestState::Pending => {
                free_request(c, header, req);
                None
            }
            _ => {
                let f = file(c, header);
                f.requests[req].state = RequestState::Cancelled;
                let head = f.data_start;
                let from = if f.first_req == Some(req) {
                    head
                } else {
                    f.requests[req].data_start
                };
                let to = match f.requests[req].next {
                    Some(n) if f.requests[n].state != RequestState::Pending => {
                        f.requests[n].data_start
                    }
                    _ => f.data_tail,
                };
                Some((head, from, to))
            }
        },
    };
    let Some((head, from, to)) = range else {
        return Ok(());
    };
    let count = file(c, header).taps.len();
    for i in 0..count {
        let (tap_handle, tap) = {
            let f = file(c, header);
            (f.tap_addr(i), f.taps[i])
        };
        if tap.gettable <= 0 {
            continue;
        }
        if !ring_in_range(head, from, tap.getptr) {
            if ring_in_range(from, to, tap.getptr) {
                loop {
                    let taken = read::get_chunk(c, tap_handle)?;
                    read::release_chunk(c, tap_handle, taken)?;
                    let t = file(c, header).taps[i];
                    if t.gettable <= 0 || !ring_in_range(from, to, t.getptr) {
                        break;
                    }
                }
            }
        } else if from != to {
            let tag = (tap.tapnum as u32) << chunk::TAP_SHIFT;
            let mut at = from;
            loop {
                if ring::read32(c, at) == chunk::WRAP {
                    at = file(c, header).buffer_start;
                } else {
                    let word = ring::read32(c, at.wrapping_add(4));
                    let len = word & chunk::SIZE_MASK;
                    if word & chunk::TAP_MASK == tag {
                        let t = &mut file(c, header).taps[i];
                        t.gettable = t.gettable.wrapping_sub(len as i32);
                        read::consume_bytes(c, header, len)?;
                        ring::write32(c, at, chunk::RELEASED);
                        ring::write32(c, at.wrapping_add(4), len);
                    }
                    at = at.wrapping_add(len);
                }
                if at == to {
                    break;
                }
            }
        }
    }
    Ok(())
}

// --- Queueing. ---------------------------------------------------------------------------------

/// `int STREAM_queuefile(int handle, char* name, int offset, int endchunkid)` (0x3e0c88,
/// `StreamFile_QueueRange`): queue file `name` from `offset` up to the chunk of type
/// `endchunkid`: a free request (file type, the name copied as `strncpy(.., 0xff)` does, the
/// offset in `parm`) appended to the queue; an idle stream turns running and starts it
/// (`startnextrequest` at `priorityhigh` when greedy, else `prioritylow`). Returns the request's
/// id, 0 for a bad handle or no free request.
pub fn queue_range(c: &mut Cpu, handle: u32, name: u32, offset: u32, endchunkid: u32) -> R<u32> {
    let Some((header, _)) = files(c).validate(handle) else {
        return Ok(0);
    };
    let Some(req) = alloc_request(c, header) else {
        return Ok(0);
    };
    let fname = Name::strncpy(c, name, addr::NAME_COPY);
    {
        let r = &mut file(c, header).requests[req];
        r.kind = RequestKind::File;
        r.fname = fname;
        r.parm = offset as i32;
        r.end_chunk_id = endchunkid;
    }
    enqueue_request(c, header, req);
    let start = {
        let f = file(c, header);
        let idle = f.state == ReadState::Idle;
        if idle {
            f.state = ReadState::Running;
        }
        let priority = if f.greedy_state != 0 {
            f.priority_high
        } else {
            f.priority_low
        };
        idle.then_some(priority as u32)
    };
    if let Some(priority) = start {
        read::start_next_request(c, header, priority)?;
    }
    Ok(file(c, header).requests[req].id)
}

/// `int STREAM_queuemem(int handle, char* data, int n, int key)` (0x3e0d80,
/// `StreamFile_QueueFile`): queue the memory block at `data` (`n` bytes; with `n` 0 the guest
/// chunk list up to and including the chunk of type `key`, its sizes summed): a free request
/// (memory type, `address` the data, `parm` the length, `endchunkid` the key) appended to the
/// queue; an idle stream turns running and starts it (`startnextrequest` at priority 0).
/// Returns the request's id, 0 for a bad handle or no free request.
pub fn queue_file(c: &mut Cpu, handle: u32, data: u32, n: u32, key: u32) -> R<u32> {
    let Some((header, _)) = files(c).validate(handle) else {
        return Ok(0);
    };
    let Some(req) = alloc_request(c, header) else {
        return Ok(0);
    };
    let mut len = n;
    if len == 0 {
        let mut p = data;
        if ring::read32(c, p) != key {
            loop {
                let size = ring::read32(c, p.wrapping_add(4));
                p = p.wrapping_add(size);
                len = len.wrapping_add(size);
                if ring::read32(c, p) == key {
                    break;
                }
            }
        }
        len = len.wrapping_add(ring::read32(c, p.wrapping_add(4)));
    }
    {
        let r = &mut file(c, header).requests[req];
        r.parm = len as i32;
        r.address = data;
        r.end_chunk_id = key;
        r.kind = RequestKind::Memory;
    }
    enqueue_request(c, header, req);
    let idle = {
        let f = file(c, header);
        let idle = f.state == ReadState::Idle;
        if idle {
            f.state = ReadState::Running;
        }
        idle
    };
    if idle {
        read::start_next_request(c, header, 0)?;
    }
    Ok(file(c, header).requests[req].id)
}

// --- Setters. ----------------------------------------------------------------------------------

/// `void STREAM_setpriority(int handle, int priority, int lowBufPriority)` (0x3e0ad8,
/// `StreamFile_SetPriority`): `prioritylow` and `priorityhigh`. The result is what the old body
/// left in `v0`: the header, or 1 for a bad handle.
pub fn set_priority(c: &mut Cpu, handle: u32, priority: u32, high: u32) -> u32 {
    let Some((header, _)) = files(c).validate(handle) else {
        return INVALID;
    };
    let f = file(c, header);
    f.priority_low = priority as i32;
    f.priority_high = high as i32;
    header
}

/// `void STREAM_setgreedylevel(int handle, int threshold)` (0x3e0b28,
/// `StreamFile_SetLowWater`): the greedy level; when the buffer usage lies on the other side of
/// the new level than of the old one, the greedy state follows ([`set_starved`] with
/// `usage < level`). The result is what the old body left in `v0`: 1 for a bad handle,
/// [`set_starved`]'s, or whether the usage was below the old level.
pub fn set_low_water(c: &mut Cpu, handle: u32, level: u32) -> R<u32> {
    let Some((header, _)) = files(c).validate(handle) else {
        return Ok(INVALID);
    };
    let (below_new, below_old) = {
        let f = file(c, header);
        let old = f.greedy_level;
        f.greedy_level = level as i32;
        let usage = f.buffer_usage;
        (usage < level as i32, usage < old)
    };
    if below_new != below_old {
        return set_starved(c, handle, below_new as u32);
    }
    Ok(below_old as u32)
}

/// `void STREAM_setgreedystate(int handle, int greedyState)` (0x3e0b98,
/// `StreamFile_SetStarved`): the greedy state as given; turning it on while reading (state
/// running) raises the pending EAFile request (`fop`) to `priorityhigh`
/// (`EAFile_SetRequestPriority`). The result is what the old body left in `v0`: 1 for a bad
/// handle, the header when turned off, the state word when not reading, else the EAFile call's.
pub fn set_starved(c: &mut Cpu, handle: u32, greedy: u32) -> R<u32> {
    let Some((header, _)) = files(c).validate(handle) else {
        return Ok(INVALID);
    };
    let (state, fop, high) = {
        let f = file(c, header);
        f.greedy_state = greedy;
        (f.state, f.fop, f.priority_high)
    };
    if greedy == 0 {
        return Ok(header);
    }
    if state != ReadState::Running {
        return Ok(state.as_u32());
    }
    crate::eafile::call_adapt_set_request_priority(c, fop, high as u32)
}

/// `void STREAM_setfilter(int handle, int channel, int typeMask, int typeValue, int tapNum)`
/// (0x3e0948, `StreamFile_SetChannelFilter`): filter `channel` (1-based) of an idle stream sends
/// chunks whose `type & mask == value` to tap `tapnum` (> 0, or -1 / -2, at most the tap
/// count); the last filter takes only the catch-all (mask and value 0). The result is what the
/// old body left in `v0`: the filter's old table offset (`(channel - 1) * 0xc`) when stored; 1
/// for a bad handle, 0 for a channel `<= 0`, 1 past the table, `mask | value` for a non-catch-all
/// last filter, -2 for a bad tap number, 1 past the taps, the state word when not idle.
pub fn set_channel_filter(
    c: &mut Cpu,
    handle: u32,
    channel: u32,
    mask: u32,
    value: u32,
    tapnum: u32,
) -> u32 {
    let Some((header, _)) = files(c).validate(handle) else {
        return INVALID;
    };
    if (channel as i32) <= 0 {
        return 0;
    }
    let f = file(c, header);
    let count = f.filters.len() as u32;
    if (count as i32) < (channel as i32) {
        return 1;
    }
    if channel == count && (mask | value) != 0 {
        return mask | value;
    }
    let tap = tapnum as i32;
    if tap <= 0 && tap != -1 && tap != -2 {
        return -2i32 as u32;
    }
    if (f.taps.len() as i32) < tap {
        return 1;
    }
    if f.state != ReadState::Idle {
        return f.state.as_u32();
    }
    f.filters[(channel - 1) as usize] = Filter {
        mask,
        value,
        tapnum: tap,
    };
    channel
        .wrapping_mul(addr::FILTER_SIZE)
        .wrapping_sub(addr::FILTER_SIZE)
}

// --- Queries. ----------------------------------------------------------------------------------

/// `TAPSTRUCTtag* STREAM_taphandle(int handle, int k)` (0x3e0bf8, `StreamFile_GetChannel`): the
/// handle of tap `k` (1-based; its old entry), 0 for a bad handle or tap number (signed).
pub fn get_channel(c: &mut Cpu, handle: u32, k: u32) -> u32 {
    let Some((header, _)) = files(c).validate(handle) else {
        return 0;
    };
    let f = file(c, header);
    let k = k as i32;
    if k <= 0 || (f.taps.len() as i32) < k {
        return 0;
    }
    f.tap_addr((k - 1) as usize)
}

/// `int STREAM_tapnum(int handle)` (0x3e0c58, `StreamFile_GetChannelId`): the handle's tap
/// number, 0 for a bad handle.
pub fn get_channel_id(c: &mut Cpu, handle: u32) -> u32 {
    let Some((header, tap)) = files(c).validate(handle) else {
        return 0;
    };
    file(c, header).taps[tap].tapnum as u32
}

/// `int STREAM_gettable(int handle)` (0x3e14c8, `StreamFile_GetChannelBytes`): the bytes the
/// handle's tap has ready (`gettable`), 0 for a bad handle.
pub fn get_channel_bytes(c: &mut Cpu, handle: u32) -> u32 {
    let Some((header, tap)) = files(c).validate(handle) else {
        return 0;
    };
    file(c, header).taps[tap].gettable as u32
}

/// `int STREAM_state(int handle)` (0x3e14f8, `StreamFile_GetReadState`): the state word (0
/// idle, 1 running, 2 stopped), 0 for a bad handle.
pub fn get_read_state(c: &mut Cpu, handle: u32) -> u32 {
    let Some((header, _)) = files(c).validate(handle) else {
        return 0;
    };
    file(c, header).state.as_u32()
}

/// `int STREAM_isendofstream(int handle)` (0x3e1530, `StreamFile_IsIdle`): 1 when the stream is
/// idle and the handle's tap has nothing left, else 0 (also for a bad handle).
pub fn is_idle(c: &mut Cpu, handle: u32) -> u32 {
    let Some((header, tap)) = files(c).validate(handle) else {
        return 0;
    };
    let f = file(c, header);
    (f.state == ReadState::Idle && f.taps[tap].gettable == 0) as u32
}

/// `int STREAM_buffersize(void* handle)` (0x3e1580, `StreamFile_GetBufferSize`):
/// `bufferend - actualbufferstart`, 0 for a bad handle.
pub fn get_buffer_size(c: &mut Cpu, handle: u32) -> u32 {
    let Some((header, _)) = files(c).validate(handle) else {
        return 0;
    };
    let f = file(c, header);
    f.buffer_end.wrapping_sub(f.actual_buffer_start)
}

/// `int STREAM_bufferusage(int handle)` (0x3e15b8, `StreamFile_GetBufferedBytes`): the buffer
/// usage, 0 for a bad handle.
pub fn get_buffered_bytes(c: &mut Cpu, handle: u32) -> u32 {
    let Some((header, _)) = files(c).validate(handle) else {
        return 0;
    };
    file(c, header).buffer_usage as u32
}

/// `int STREAM_taprequestid(int tapHandle)` (0x3e15e8, `StreamFile_GetChunkRequest`): the id of
/// the request the tap is reading: from the first request on, the last one before a pending
/// request, the end of the queue, or the request whose ring range (`[datastart of the stream or
/// of the request before, datastart of the next)`) holds the tap's `getptr`. 0 for a bad handle
/// or an empty tap.
pub fn get_chunk_request(c: &mut Cpu, handle: u32) -> R<u32> {
    let Some((header, tap)) = files(c).validate(handle) else {
        return Ok(0);
    };
    let (first, mut edge, want, gettable) = {
        let f = file(c, header);
        let t = f.taps[tap];
        (f.first_req, f.data_start, t.getptr, t.gettable)
    };
    if gettable == 0 {
        return Ok(0);
    }
    let Some(mut node) = first else {
        return Err(halt(
            c,
            "STREAM_taprequestid: a tap holds data but the queue is empty",
        ));
    };
    let f = file(c, header);
    while let Some(next) = f.requests[node].next {
        let r = &f.requests[next];
        if r.state == RequestState::Pending {
            break;
        }
        let end = r.data_start;
        if ring_in_range(edge, end, want) {
            break;
        }
        node = next;
        edge = end;
    }
    Ok(f.requests[node].id)
}

/// `int STREAM_requeststate(int handle, int requestId)` (0x3e16b0,
/// `StreamFile_GetRequestStatus`): the request's state word ([`RequestState::as_u32`]), 0 for a
/// bad handle or an unknown request.
pub fn get_request_status(c: &mut Cpu, handle: u32, id: u32) -> u32 {
    let Some((header, _)) = files(c).validate(handle) else {
        return 0;
    };
    match lookup_request(c, header, id) {
        Some(req) => file(c, header).requests[req].state.as_u32(),
        None => 0,
    }
}

// --- Register adapters. ----------------------------------------------------------------------

fn a_validate(c: &mut Cpu) {
    adapt(c, e_validate)
}

fn e_validate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_file_validate(c, a.d(0), a.w(1), a.w(2))))
}

fn a_ring_in_range(c: &mut Cpu) {
    adapt(c, e_ring_in_range)
}

fn e_ring_in_range(_: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        stream_file_ring_in_range(a.d(0), a.d(1), a.d(2)) as u32
    ))
}

/// The open stream file at `header` for an adapter, or a halt.
fn adapter_file(c: &mut Cpu, header: u32, who: &str) -> Result<(), Unwound> {
    if files(c).file(header).is_some() {
        Ok(())
    } else {
        Err(halt(c, &format!("{who}: no stream file at {header:#x}")))
    }
}

/// The request whose old record is `at` in the stream file at `header`, or a halt.
fn adapter_request(c: &mut Cpu, header: u32, at: u32, who: &str) -> Result<usize, Unwound> {
    adapter_file(c, header, who)?;
    match request_index(file(c, header), at) {
        Some(i) => Ok(i),
        None => Err(halt(
            c,
            &format!("{who}: {at:#x} is no request of the stream file at {header:#x}"),
        )),
    }
}

fn a_alloc_request(c: &mut Cpu) {
    adapt(c, e_alloc_request)
}

/// The old answer: the request's old record address, 0 when none is free.
fn e_alloc_request(c: &mut Cpu, a: &Args) -> Done {
    let header = a.w(0);
    adapter_file(c, header, "StreamFile_AllocRequest")?;
    let req = alloc_request(c, header);
    Ok(Out::word(request_addr(file(c, header), req)))
}

fn a_enqueue_request(c: &mut Cpu) {
    adapt(c, e_enqueue_request)
}

fn e_enqueue_request(c: &mut Cpu, a: &Args) -> Done {
    let header = a.w(0);
    let req = adapter_request(c, header, a.w(1), "StreamFile_EnqueueRequest")?;
    enqueue_request(c, header, req);
    Ok(Out::VOID)
}

fn a_lookup_request(c: &mut Cpu) {
    adapt(c, e_lookup_request)
}

/// The old answer: the request's old record address, 0 when not found.
fn e_lookup_request(c: &mut Cpu, a: &Args) -> Done {
    let header = a.w(0);
    adapter_file(c, header, "StreamFile_LookupRequest")?;
    let req = lookup_request(c, header, a.w(1));
    Ok(Out::word(request_addr(file(c, header), req)))
}

fn a_free_request(c: &mut Cpu) {
    adapt(c, e_free_request)
}

/// The old `v0`: the free list's head before the push (its old record address, 0 for none).
fn e_free_request(c: &mut Cpu, a: &Args) -> Done {
    let header = a.w(0);
    let req = adapter_request(c, header, a.w(1), "StreamFile_FreeRequest")?;
    let old_free = {
        let f = file(c, header);
        request_addr(f, f.free_req)
    };
    free_request(c, header, req);
    Ok(Out::word(old_free))
}

fn a_calc_mem_size(c: &mut Cpu) {
    adapt(c, e_calc_mem_size)
}

fn e_calc_mem_size(_: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(calc_mem_size(a.w(0), a.w(1), a.w(2))))
}

fn a_create(c: &mut Cpu) {
    adapt(c, e_create)
}

fn e_create(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(create(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))))
}

fn a_set_channel_filter(c: &mut Cpu) {
    adapt(c, e_set_channel_filter)
}

fn e_set_channel_filter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_channel_filter(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )))
}

fn a_destroy(c: &mut Cpu) {
    adapt(c, e_destroy)
}

fn e_destroy(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(destroy(c, a.w(0))?))
}

fn a_set_priority(c: &mut Cpu) {
    adapt(c, e_set_priority)
}

fn e_set_priority(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_priority(c, a.w(0), a.w(1), a.w(2))))
}

fn a_set_low_water(c: &mut Cpu) {
    adapt(c, e_set_low_water)
}

fn e_set_low_water(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_low_water(c, a.w(0), a.w(1))?))
}

fn a_set_starved(c: &mut Cpu) {
    adapt(c, e_set_starved)
}

fn e_set_starved(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_starved(c, a.w(0), a.w(1))?))
}

fn a_get_channel(c: &mut Cpu) {
    adapt(c, e_get_channel)
}

fn e_get_channel(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_channel(c, a.w(0), a.w(1))))
}

fn a_get_channel_id(c: &mut Cpu) {
    adapt(c, e_get_channel_id)
}

fn e_get_channel_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_channel_id(c, a.w(0))))
}

fn a_queue_range(c: &mut Cpu) {
    adapt(c, e_queue_range)
}

fn e_queue_range(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(queue_range(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_queue_file(c: &mut Cpu) {
    adapt(c, e_queue_file)
}

fn e_queue_file(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(queue_file(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_cancel_request(c: &mut Cpu) {
    adapt(c, e_cancel_request)
}

fn e_cancel_request(c: &mut Cpu, a: &Args) -> Done {
    cancel_request(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cancel_all(c: &mut Cpu) {
    adapt(c, e_cancel_all)
}

fn e_cancel_all(c: &mut Cpu, a: &Args) -> Done {
    cancel_all(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_get_channel_bytes(c: &mut Cpu) {
    adapt(c, e_get_channel_bytes)
}

fn e_get_channel_bytes(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_channel_bytes(c, a.w(0))))
}

fn a_get_read_state(c: &mut Cpu) {
    adapt(c, e_get_read_state)
}

fn e_get_read_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_read_state(c, a.w(0))))
}

fn a_is_idle(c: &mut Cpu) {
    adapt(c, e_is_idle)
}

fn e_is_idle(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(is_idle(c, a.w(0))))
}

fn a_get_buffer_size(c: &mut Cpu) {
    adapt(c, e_get_buffer_size)
}

fn e_get_buffer_size(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_buffer_size(c, a.w(0))))
}

fn a_get_buffered_bytes(c: &mut Cpu) {
    adapt(c, e_get_buffered_bytes)
}

fn e_get_buffered_bytes(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_buffered_bytes(c, a.w(0))))
}

fn a_get_chunk_request(c: &mut Cpu) {
    adapt(c, e_get_chunk_request)
}

fn e_get_chunk_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_chunk_request(c, a.w(0))?))
}

fn a_get_request_status(c: &mut Cpu) {
    adapt(c, e_get_request_status)
}

fn e_get_request_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_request_status(c, a.w(0), a.w(1))))
}

/// The replacements of this file: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_fbd0, a_validate, "StreamFile_Validate"),
    (0x003d_fc08, a_ring_in_range, "StreamFile_RingInRange"),
    (0x003d_fcd8, a_alloc_request, "StreamFile_AllocRequest"),
    (0x003d_fd58, a_enqueue_request, "StreamFile_EnqueueRequest"),
    (0x003d_fdd0, a_lookup_request, "StreamFile_LookupRequest"),
    (0x003d_fe18, a_free_request, "StreamFile_FreeRequest"),
    (0x003e_06b0, a_calc_mem_size, "StreamFile_CalcMemSize"),
    (0x003e_06d8, a_create, "StreamFile_Create"),
    (
        0x003e_0948,
        a_set_channel_filter,
        "StreamFile_SetChannelFilter",
    ),
    (0x003e_0a28, a_destroy, "StreamFile_Destroy"),
    (0x003e_0ad8, a_set_priority, "StreamFile_SetPriority"),
    (0x003e_0b28, a_set_low_water, "StreamFile_SetLowWater"),
    (0x003e_0b98, a_set_starved, "StreamFile_SetStarved"),
    (0x003e_0bf8, a_get_channel, "StreamFile_GetChannel"),
    (0x003e_0c58, a_get_channel_id, "StreamFile_GetChannelId"),
    (0x003e_0c88, a_queue_range, "StreamFile_QueueRange"),
    (0x003e_0d80, a_queue_file, "StreamFile_QueueFile"),
    (0x003e_0e90, a_cancel_request, "StreamFile_CancelRequest"),
    (0x003e_1110, a_cancel_all, "StreamFile_CancelAll"),
    (
        0x003e_14c8,
        a_get_channel_bytes,
        "StreamFile_GetChannelBytes",
    ),
    (0x003e_14f8, a_get_read_state, "StreamFile_GetReadState"),
    (0x003e_1530, a_is_idle, "StreamFile_IsIdle"),
    (0x003e_1580, a_get_buffer_size, "StreamFile_GetBufferSize"),
    (
        0x003e_15b8,
        a_get_buffered_bytes,
        "StreamFile_GetBufferedBytes",
    ),
    (
        0x003e_15e8,
        a_get_chunk_request,
        "StreamFile_GetChunkRequest",
    ),
    (
        0x003e_16b0,
        a_get_request_status,
        "StreamFile_GetRequestStatus",
    ),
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

/// `validatehandle` (`StreamFile_Validate`) called directly, with its out-words.
pub fn call_validate(c: &mut Cpu, x0: u32, x1: u32, x2: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003d_fbd0, &SLOT, a_validate, &[x0, x1, x2], |c| {
        Ok(stream_file_validate(c, sx(x0), x1, x2))
    })
}

/// `inbetween` (`StreamFile_RingInRange`) called directly.
pub fn call_ring_in_range(c: &mut Cpu, x0: u32, x1: u32, x2: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(
        c,
        0x003d_fc08,
        &SLOT,
        a_ring_in_range,
        &[x0, x1, x2],
        |_| Ok(ring_in_range(x0, x1, x2) as u32),
    )
}

/// `getfreerequest` (`StreamFile_AllocRequest`) called directly: the request's old record
/// address, 0 when none is free.
pub fn call_stream_file_alloc_request(c: &mut Cpu, x0: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003d_fcd8, &SLOT, a_alloc_request, &[x0], |c| {
        adapter_file(c, x0, "StreamFile_AllocRequest")?;
        let req = alloc_request(c, x0);
        Ok(request_addr(file(c, x0), req))
    })
}

/// `queuerequest` (`StreamFile_EnqueueRequest`) called directly with a request's old record
/// address.
pub fn call_stream_file_enqueue_request(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003d_fd58, &SLOT, a_enqueue_request, &[x0, x1], |c| {
        let req = adapter_request(c, x0, x1, "StreamFile_EnqueueRequest")?;
        enqueue_request(c, x0, req);
        Ok(0)
    })
}

/// `locaterequest1` (`StreamFile_LookupRequest`) called directly: the request's old record
/// address, 0 when not found.
pub fn call_adapt_lookup_request(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003d_fdd0, &SLOT, a_lookup_request, &[x0, x1], |c| {
        adapter_file(c, x0, "StreamFile_LookupRequest")?;
        let req = lookup_request(c, x0, x1);
        Ok(request_addr(file(c, x0), req))
    })
}

/// `STREAM_overhead` (`StreamFile_CalcMemSize`) called directly.
pub fn call_adapt_calc_mem_size(c: &mut Cpu, x0: u32, x1: u32, x2: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(
        c,
        0x003e_06b0,
        &SLOT,
        a_calc_mem_size,
        &[x0, x1, x2],
        |_| Ok(calc_mem_size(x0, x1, x2)),
    )
}

/// `STREAM_destroy` (`StreamFile_Destroy`) called directly.
pub fn call_adapt_destroy(c: &mut Cpu, x0: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003e_0a28, &SLOT, a_destroy, &[x0], |c| destroy(c, x0))
}

/// `STREAM_setgreedylevel` (`StreamFile_SetLowWater`) called directly.
pub fn call_adapt_set_low_water(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003e_0b28, &SLOT, a_set_low_water, &[x0, x1], |c| {
        set_low_water(c, x0, x1)
    })
}

/// `STREAM_setgreedystate` (`StreamFile_SetStarved`) called directly.
pub fn call_adapt_set_starved(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003e_0b98, &SLOT, a_set_starved, &[x0, x1], |c| {
        set_starved(c, x0, x1)
    })
}

/// `STREAM_queuemem` (`StreamFile_QueueFile`) called directly.
pub fn call_adapt_queue_file(c: &mut Cpu, x0: u32, x1: u32, x2: u32, x3: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(
        c,
        0x003e_0d80,
        &SLOT,
        a_queue_file,
        &[x0, x1, x2, x3],
        |c| queue_file(c, x0, x1, x2, x3),
    )
}

/// `STREAM_cancelrequest` (`StreamFile_CancelRequest`) called directly (0: the function is
/// `void`).
pub fn call_adapt_cancel_request(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003e_0e90, &SLOT, a_cancel_request, &[x0, x1], |c| {
        cancel_request(c, x0, x1).map(|()| 0)
    })
}

/// `STREAM_kill` (`StreamFile_CancelAll`) called directly (0: the function is `void`).
pub fn call_adapt_cancel_all(c: &mut Cpu, x0: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003e_1110, &SLOT, a_cancel_all, &[x0], |c| {
        cancel_all(c, x0).map(|()| 0)
    })
}

/// `STREAM_state` (`StreamFile_GetReadState`) called directly.
pub fn call_adapt_get_read_state(c: &mut Cpu, x0: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003e_14f8, &SLOT, a_get_read_state, &[x0], |c| {
        Ok(get_read_state(c, x0))
    })
}

/// `STREAM_buffersize` (`StreamFile_GetBufferSize`) called directly.
pub fn call_adapt_get_buffer_size(c: &mut Cpu, x0: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003e_1580, &SLOT, a_get_buffer_size, &[x0], |c| {
        Ok(get_buffer_size(c, x0))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ea_stream::state::Layout;

    const BLOCK: u32 = 0x0010_0000;
    const SIZE: u32 = 0x2_0000;

    /// A machine with one stream file of 4 requests, 2 filters and 2 taps at [`BLOCK`]: tap 1's
    /// handle.
    fn open() -> (Box<Cpu>, u32) {
        let mut c = Cpu::detached();
        let h = create(&mut c, 4, 2, 2, BLOCK, SIZE);
        assert_ne!(h, 0);
        (c, h)
    }

    #[test]
    fn create_checks_and_lays_out() {
        let (mut c, h) = open();
        let lay = Layout::new(BLOCK, 4, 2, 2);
        assert_eq!(h, lay.tap(0));
        assert_eq!(files(&mut c).validate(h), Some((BLOCK, 0)));
        let f = files(&mut c).file(BLOCK).expect("open").clone();
        assert_eq!(f.actual_buffer_start, lay.ring);
        assert_eq!(f.buffer_end, BLOCK + SIZE);
        assert_eq!(f.free_req, Some(0));
        assert_eq!(calc_mem_size(4, 2, 2), overhead(4, 2, 2));
        // The checks, each failing alone.
        let mut d = Cpu::detached();
        let room = |r, f, t| overhead(r, f, t) + 0x1800;
        assert_eq!(create(&mut d, 4, 2, 2, BLOCK, room(4, 2, 2) - 1), 0);
        assert_ne!(create(&mut d, 4, 2, 2, BLOCK, room(4, 2, 2)), 0);
        assert_eq!(create(&mut d, 1, 2, 2, BLOCK, SIZE), 0);
        assert_eq!(create(&mut d, 0x101, 2, 2, BLOCK, 0x10_0000), 0);
        assert_ne!(create(&mut d, 0x100, 2, 2, BLOCK, 0x10_0000), 0);
        assert_eq!(create(&mut d, 4, 0, 1, BLOCK, SIZE), 0);
        assert_eq!(create(&mut d, 4, 0x11, 1, BLOCK, SIZE), 0);
        assert_eq!(create(&mut d, 4, 2, 0, BLOCK, SIZE), 0);
        assert_eq!(create(&mut d, 4, 2, 3, BLOCK, SIZE), 0);
        assert_eq!(create(&mut d, 4, 2, -1i32 as u32, BLOCK, SIZE), 0);
    }

    #[test]
    fn validate_and_the_ring_test() {
        let (mut c, h) = open();
        assert_eq!(
            stream_file_validate_value(&mut c, u64::from(h)),
            Some(ValidStream {
                stream: BLOCK,
                channel: h
            })
        );
        assert_eq!(stream_file_validate_value(&mut c, 0), None);
        assert_eq!(stream_file_validate_value(&mut c, u64::from(BLOCK)), None);
        let out = 0x0030_0000;
        c.sw(out, 0xdead);
        c.sw(out + 4, 0xbeef);
        assert_eq!(
            stream_file_validate(&mut c, u64::from(h + 4), out, out + 4),
            1
        );
        assert_eq!((rw(&mut c, out), rw(&mut c, out + 4)), (0xdead, 0xbeef));
        assert_eq!(stream_file_validate(&mut c, u64::from(h), out, out + 4), 0);
        assert_eq!((rw(&mut c, out), rw(&mut c, out + 4)), (BLOCK, h));
        for (s, e, p, want) in [
            (10, 20, 10, true),
            (10, 20, 19, true),
            (10, 20, 20, false),
            (10, 20, 9, false),
            (10, 10, 10, false),
            (20, 10, 25, true),
            (20, 10, 5, true),
            (20, 10, 15, false),
            (0xffff_fff0, 0x10, 0xffff_fff8, true),
        ] {
            assert_eq!(ring_in_range(s, e, p), want, "{s:#x}..{e:#x} {p:#x}");
            assert_eq!(
                stream_file_ring_in_range(u64::from(s), u64::from(e), u64::from(p)),
                want
            );
        }
    }

    #[test]
    fn the_request_pool_follows_the_lists() {
        let (mut c, _) = open();
        files(&mut c).serial = 0x0000_0700;
        let a = alloc_request(&mut c, BLOCK).expect("free");
        let b = alloc_request(&mut c, BLOCK).expect("free");
        let d = alloc_request(&mut c, BLOCK).expect("free");
        assert_eq!((a, b, d), (0, 1, 2));
        let f = file(&mut c, BLOCK);
        assert_eq!(f.requests[a].id, 0x800);
        assert_eq!(f.requests[b].id, 0x901);
        assert_eq!(f.requests[d].id, 0xa02);
        assert_eq!(f.free_req, Some(3));
        // Not queued yet: state free, so not found.
        assert_eq!(lookup_request(&mut c, BLOCK, 0x901), None);
        for r in [a, b, d] {
            enqueue_request(&mut c, BLOCK, r);
        }
        let f = file(&mut c, BLOCK).clone();
        assert_eq!(
            (f.first_req, f.cur_req, f.last_req),
            (Some(0), Some(0), Some(2))
        );
        assert_eq!(f.requests[1].prev, Some(0));
        assert_eq!(f.requests[1].next, Some(2));
        assert_eq!(f.requests[1].state, RequestState::Pending);
        assert_eq!(lookup_request(&mut c, BLOCK, 0x901), Some(1));
        assert_eq!(lookup_request(&mut c, BLOCK, 0x902), None);
        assert_eq!(lookup_request(&mut c, BLOCK, 0x905), None);
        assert_eq!(lookup_request(&mut c, 0x0020_0000, 0x901), None);
        // Free the middle, then the current head (current moves to its next).
        free_request(&mut c, BLOCK, 1);
        let f = file(&mut c, BLOCK).clone();
        assert_eq!(f.requests[0].next, Some(2));
        assert_eq!(f.requests[2].prev, Some(0));
        assert_eq!(f.free_req, Some(1));
        assert_eq!(f.requests[1].next, Some(3));
        assert_eq!(f.requests[1].state, RequestState::Free);
        free_request(&mut c, BLOCK, 0);
        let f = file(&mut c, BLOCK).clone();
        assert_eq!(
            (f.first_req, f.cur_req, f.last_req),
            (Some(2), Some(2), Some(2))
        );
        // The last one: current falls back to its prev (none).
        free_request(&mut c, BLOCK, 2);
        let f = file(&mut c, BLOCK).clone();
        assert_eq!((f.first_req, f.cur_req, f.last_req), (None, None, None));
        assert_eq!(f.free_req, Some(2));
        // Four free again; the fifth alloc finds none and keeps the serial.
        for _ in 0..4 {
            assert!(alloc_request(&mut c, BLOCK).is_some());
        }
        let serial = files(&mut c).serial;
        assert_eq!(alloc_request(&mut c, BLOCK), None);
        assert_eq!(files(&mut c).serial, serial);
    }

    #[test]
    fn queueing_on_a_running_stream() {
        let (mut c, h) = open();
        // Running: the queue calls do not start the read side.
        file(&mut c, BLOCK).state = ReadState::Running;
        let name = 0x0030_0000;
        for (i, &b) in b"tracks/a.big\0zz".iter().enumerate() {
            c.sb(name + i as u32, u64::from(b));
        }
        let id = queue_range(&mut c, h, name, 0x1234, 0x6c45_4353).expect("queued");
        let req = lookup_request(&mut c, BLOCK, id).expect("found");
        let r = file(&mut c, BLOCK).requests[req].clone();
        assert_eq!(r.kind, RequestKind::File);
        assert_eq!(r.fname.c_str(), b"tracks/a.big");
        assert_eq!((r.parm, r.end_chunk_id), (0x1234, 0x6c45_4353));
        assert_eq!(get_request_status(&mut c, h, id), 1);
        // A memory block measured from its chunk list up to the key chunk.
        let data = 0x0031_0000;
        for (at, word) in [
            (0, 1),
            (4, 0x10),
            (0x10, 2),
            (0x14, 0x20),
            (0x30, 9),
            (0x34, 0x18),
        ] {
            c.sw(data + at, word);
        }
        let id2 = queue_file(&mut c, h, data, 0, 9).expect("queued");
        let req2 = lookup_request(&mut c, BLOCK, id2).expect("found");
        let r2 = file(&mut c, BLOCK).requests[req2].clone();
        assert_eq!(r2.kind, RequestKind::Memory);
        assert_eq!((r2.parm, r2.address, r2.end_chunk_id), (0x48, data, 9));
        // The key first: only its size.
        let id3 = queue_file(&mut c, h, data + 0x30, 0, 9).expect("queued");
        let req3 = lookup_request(&mut c, BLOCK, id3).expect("found");
        assert_eq!(file(&mut c, BLOCK).requests[req3].parm, 0x18);
        // A given length is kept.
        let id4 = queue_file(&mut c, h, data, 0x77, 9).expect("queued");
        let req4 = lookup_request(&mut c, BLOCK, id4).expect("found");
        assert_eq!(file(&mut c, BLOCK).requests[req4].parm, 0x77);
        // No free request left; a bad handle.
        assert_eq!(queue_file(&mut c, h, data, 4, 9).expect("ran"), 0);
        assert_eq!(queue_range(&mut c, 0, name, 0, 0).expect("ran"), 0);
        // Cancelling a pending request frees it.
        cancel_request(&mut c, h, id4).expect("ran");
        assert_eq!(get_request_status(&mut c, h, id4), 0);
        assert_eq!(file(&mut c, BLOCK).last_req, Some(req3));
    }

    #[test]
    fn setters_and_queries() {
        let (mut c, h) = open();
        let t2 = get_channel(&mut c, h, 2);
        assert_eq!(t2, Layout::new(BLOCK, 4, 2, 2).tap(1));
        assert_eq!(
            (get_channel(&mut c, h, 0), get_channel(&mut c, h, 3)),
            (0, 0)
        );
        assert_eq!(
            (get_channel_id(&mut c, h), get_channel_id(&mut c, t2)),
            (1, 2)
        );
        assert_eq!(set_priority(&mut c, t2, 7, 3), BLOCK);
        assert_eq!(set_priority(&mut c, 4, 7, 3), 1);
        let f = file(&mut c, BLOCK).clone();
        assert_eq!((f.priority_low, f.priority_high), (7, 3));
        // The greedy level: crossing the usage sets the state (idle: no EAFile call).
        file(&mut c, BLOCK).buffer_usage = 0x100;
        // Turned on while idle: set_starved answers the state word.
        assert_eq!(set_low_water(&mut c, h, 0x200).expect("ran"), 0);
        assert_eq!(file(&mut c, BLOCK).greedy_state, 1);
        assert_eq!(set_low_water(&mut c, h, 0x300).expect("ran"), 1);
        assert_eq!(set_low_water(&mut c, h, 0x80).expect("ran"), BLOCK);
        assert_eq!(file(&mut c, BLOCK).greedy_state, 0);
        assert_eq!(set_starved(&mut c, h, 5).expect("ran"), 0);
        assert_eq!(file(&mut c, BLOCK).greedy_state, 5);
        // The filters.
        assert_eq!(set_channel_filter(&mut c, h, 0, 1, 1, 1), 0);
        assert_eq!(set_channel_filter(&mut c, h, 3, 0, 0, 1), 1);
        assert_eq!(set_channel_filter(&mut c, h, 2, 0xf0, 0, 1), 0xf0);
        assert_eq!(
            set_channel_filter(&mut c, h, 1, 0xff, 0x12, 0),
            -2i32 as u32
        );
        assert_eq!(set_channel_filter(&mut c, h, 1, 0xff, 0x12, 3), 1);
        assert_eq!(set_channel_filter(&mut c, h, 1, 0xff, 0x12, 2), 0);
        assert_eq!(set_channel_filter(&mut c, h, 2, 0, 0, -2i32 as u32), 0xc);
        let f = file(&mut c, BLOCK).clone();
        assert_eq!(
            f.filters,
            [
                Filter {
                    mask: 0xff,
                    value: 0x12,
                    tapnum: 2
                },
                Filter {
                    mask: 0,
                    value: 0,
                    tapnum: -2
                }
            ]
        );
        file(&mut c, BLOCK).state = ReadState::Stopped;
        assert_eq!(set_channel_filter(&mut c, h, 1, 0, 0, 1), 2);
        assert_eq!(get_read_state(&mut c, h), 2);
        // Sizes and counts.
        assert_eq!(
            get_buffer_size(&mut c, h),
            BLOCK + SIZE - Layout::new(BLOCK, 4, 2, 2).ring
        );
        assert_eq!(get_buffered_bytes(&mut c, h), 0x100);
        file(&mut c, BLOCK).taps[1].gettable = 0x40;
        assert_eq!(get_channel_bytes(&mut c, t2), 0x40);
        assert_eq!(get_channel_bytes(&mut c, h), 0);
        assert_eq!(is_idle(&mut c, h), 0);
        file(&mut c, BLOCK).state = ReadState::Idle;
        assert_eq!((is_idle(&mut c, h), is_idle(&mut c, t2)), (1, 0));
        // Bad handles.
        for q in [get_read_state, get_buffer_size, get_buffered_bytes, is_idle] {
            assert_eq!(q(&mut c, 0), 0);
        }
    }

    #[test]
    fn tap_request_id_walks_the_ranges() {
        let (mut c, h) = open();
        let ring = Layout::new(BLOCK, 4, 2, 2).ring;
        assert_eq!(get_chunk_request(&mut c, h).expect("ran"), 0);
        for r in 0..3 {
            let req = alloc_request(&mut c, BLOCK).expect("free");
            enqueue_request(&mut c, BLOCK, req);
            let f = file(&mut c, BLOCK);
            f.requests[req].state = RequestState::Completed;
            f.requests[req].data_start = ring + 0x1000 * r as u32;
        }
        let ids: Vec<u32> = file(&mut c, BLOCK).requests.iter().map(|r| r.id).collect();
        let f = file(&mut c, BLOCK);
        f.data_start = ring;
        f.taps[0].gettable = 8;
        for (pos, want) in [(0x10, 0), (0x1010, 1), (0x2010, 2), (0x8000, 2)] {
            file(&mut c, BLOCK).taps[0].getptr = ring + pos;
            assert_eq!(
                get_chunk_request(&mut c, h).expect("ran"),
                ids[want],
                "{pos:#x}"
            );
        }
        // A pending request ends the walk.
        file(&mut c, BLOCK).requests[2].state = RequestState::Pending;
        assert_eq!(get_chunk_request(&mut c, h).expect("ran"), ids[1]);
    }

    #[test]
    fn kill_releases_the_ring_and_resets_a_stopped_stream() {
        let (mut c, h) = open();
        let ring = Layout::new(BLOCK, 4, 2, 2).ring;
        // Two completed requests: nothing to cancel, the first is freed, the current cancelled.
        for _ in 0..2 {
            let req = alloc_request(&mut c, BLOCK).expect("free");
            enqueue_request(&mut c, BLOCK, req);
            file(&mut c, BLOCK).requests[req].state = RequestState::Completed;
        }
        file(&mut c, BLOCK).cur_req = Some(1);
        // Chunks at ring+0 (0x20 bytes, tap 1) and ring+0x20 (0x18 bytes, tap 2): datatail
        // ring+0x38, not on 64 bytes.
        for (at, word) in [
            (0, 0x10),
            (4, 0x0100_0020),
            (0x20, 0x11),
            (0x24, 0x0200_0018),
        ] {
            c.sw(ring + at, word);
        }
        {
            let f = file(&mut c, BLOCK);
            f.data_start = ring;
            f.data_tail = ring + 0x38;
            f.data_end = ring + 0x38;
            f.taps[0].gettable = 0x20;
            f.taps[1].gettable = 0x18;
            f.state = ReadState::Stopped;
        }
        cancel_all(&mut c, h).expect("ran");
        let f = file(&mut c, BLOCK).clone();
        assert_eq!(
            (f.first_req, f.cur_req, f.last_req),
            (Some(1), Some(1), Some(1))
        );
        assert_eq!(f.requests[1].state, RequestState::Cancelled);
        assert_eq!(f.requests[0].state, RequestState::Free);
        assert!(f.taps.iter().all(|t| t.gettable == 0));
        assert_eq!(rw(&mut c, ring), chunk::RELEASED);
        assert_eq!(rw(&mut c, ring + 4), 0x20);
        assert_eq!(rw(&mut c, ring + 0x20), chunk::RELEASED);
        // The last chunk padded to the 64-byte datatail.
        assert_eq!(rw(&mut c, ring + 0x24), 0x18 + 8);
        assert_eq!(f.data_tail, ring + 0x40);
        assert_eq!(f.state, ReadState::Idle);
        // No request queued: nothing happens.
        let (mut d, h2) = open();
        file(&mut d, BLOCK).state = ReadState::Stopped;
        cancel_all(&mut d, h2).expect("ran");
        assert_eq!(file(&mut d, BLOCK).state, ReadState::Stopped);
        // Destroy without an open file drops the record and its handles.
        assert_eq!(destroy(&mut d, h2).expect("ran"), BLOCK);
        assert!(files(&mut d).file(BLOCK).is_none());
        assert_eq!(files(&mut d).validate(h2), None);
        assert_eq!(destroy(&mut d, h2).expect("ran"), 1);
    }

    #[test]
    fn kill_and_destroy_on_an_owned_ring() {
        let (mut c, h) = open();
        let base = Layout::new(BLOCK, 4, 2, 2).ring;
        ring::own(&mut c, BLOCK);
        let req = alloc_request(&mut c, BLOCK).expect("free");
        enqueue_request(&mut c, BLOCK, req);
        file(&mut c, BLOCK).requests[req].state = RequestState::Completed;
        // Tap 1's chunk, a wrap marker, tap 2's chunk at bufferstart (the ring's start + 0x100).
        for (at, word) in [
            (0x100, 0x10),
            (0x104, 0x0100_0020),
            (0x120, chunk::WRAP),
            (0x124, 8),
            (0, 0x11),
            (4, 0x0200_0018),
        ] {
            ring::write32(&mut c, base + at, word);
        }
        {
            let f = file(&mut c, BLOCK);
            f.buffer_start = base;
            f.data_start = base + 0x100;
            f.data_tail = base + 0x18;
            f.data_end = base + 0x18;
            f.taps[0].gettable = 0x20;
            f.taps[1].gettable = 0x18;
            f.state = ReadState::Stopped;
        }
        cancel_all(&mut c, h).expect("ran");
        assert_eq!(ring::read32(&mut c, base + 0x100), chunk::RELEASED);
        assert_eq!(ring::read32(&mut c, base + 0x104), 0x20);
        assert_eq!(ring::read32(&mut c, base + 0x120), chunk::WRAP);
        assert_eq!(ring::read32(&mut c, base), chunk::RELEASED);
        // The last chunk padded to the 64-byte datatail.
        assert_eq!(ring::read32(&mut c, base + 4), 0x18 + 0x28);
        assert_eq!(file(&mut c, BLOCK).data_tail, base + 0x40);
        assert_eq!(file(&mut c, BLOCK).state, ReadState::Idle);
        // None of it reached the guest bytes under the ring.
        for at in [0, 4, 0x100, 0x104, 0x120] {
            assert_eq!(c.bus.read32(base + at), 0);
        }
        // Destroy gives the ring's bytes back to guest memory.
        assert_eq!(destroy(&mut c, h).expect("ran"), BLOCK);
        assert!(!ring::is_owned(&mut c, base));
        assert!(files(&mut c).rings.is_empty());
        assert_eq!(c.bus.read32(base + 0x100), chunk::RELEASED);
        assert_eq!(c.bus.read32(base + 4), 0x18 + 0x28);
    }
}
