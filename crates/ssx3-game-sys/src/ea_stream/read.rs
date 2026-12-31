//! The read side of the EA stream files (EA REAL `stream.c`): the disc or memory reads into the
//! ring (`restartstream`), the EAFile callbacks (`readcallback`, `opencallback`,
//! `closecallback`), the move to the next queued request (`startnextrequest`), the chunk walk
//! that hands the new chunks to the taps (`parsechunks`, `filterchunk`), the buffer accounting
//! (`decbufferusage`) and the two calls the consumers make for every chunk (`STREAM_get`,
//! `STREAM_release`).
//!
//! The header, the requests, the filters and the taps are the typed [`StreamFile`] of
//! [`super::state`] (`files(c)`). The internal functions take the header (block) address, the key
//! of [`super::state::StreamFiles::files`] and the user data the EAFile layer hands the three
//! callbacks; `STREAM_get` and `STREAM_release` take a tap handle (the guest address of the tap's
//! old entry, [`super::state::StreamFiles::validate`]). Calls inside the stream-file area are
//! plain Rust ([`super::file`] for the request pool).
//!
//! The ring (`actualbufferstart .. bufferend`) and the chunk headers in it (the wrap marker, the
//! released mark, the tap number in the size's top byte) are read and written through
//! [`super::ring`]: the typed state's bytes when it owns the ring, guest memory otherwise;
//! positions stay guest addresses. The compaction move and the memory requests' copy
//! (`MEM_copy`) are [`ring::copy`]. What stays guest memory: the EAFile layer
//! (`EAFile_QueueRead` / `QueueOpen` / `QueueClose` / `ReleaseRequest` / `SetRequestPriority`
//! through their typed functions, `EAFile_SetRequestCallback` by address, as before; the disc
//! read itself stores at `dataend` through [`ring::write_bytes`]). The header's file name goes to
//! `EAFile_QueueOpen` as a copy lent below `sp`.
//!
//! Not reproduced on purpose:
//! - the stream file's mutex (`EAMutex_Lock` / `Unlock` on `sf+4`): one loop, nothing else runs
//!   inside these functions;
//! - event delivery at the loop heads of `parsechunks` and `STREAM_get`, and `parsechunks`'
//!   resume point (`SfpcState`): native code charges no cycles, so no event becomes due inside
//!   them; the walk is a plain loop;
//! - the `strcmp` / `strcpy` calls of `startnextrequest`: both names are typed
//!   ([`super::state::Name`]), compared and copied in Rust;
//! - `v0` of the functions the C++ declares `void` (`decbufferusage`, `opencallback`): the old
//!   bodies left the low-water word, 1 or the last call's `v0` there;
//! - the C++'s null dereferences: `restartstream` with no first or current request,
//!   `parsechunks` / `readcallback` with no current request, and a filter's tap number outside
//!   the tap array (the old code read guest address `0 + offset` or wrote past the taps): they
//!   halt with a message;
//! - the whole-register (64-bit) compares of the handle and of `STREAM_release`'s chunk with
//!   `bufferstart`: on the 32-bit words the compiled callers pass (sign-extended), the unsigned
//!   32-bit compare is the same.

use super::ring;
use super::state::chunk as hdr;
use super::state::{Filter, Name, ReadState, RequestKind, RequestState, StreamFile, files};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::{GuestFn, PortSlot};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;
use std::sync::OnceLock;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `EAFile_SetRequestCallback(request, callback)` (`FILESYS_callbackop`, 0x3dcf70): stores the
/// callback and calls it at once when the request already has a result (register-level).
const EA_FILE_SET_REQUEST_CALLBACK: u32 = 0x003d_cf70;

/// The guest addresses of the three callbacks the EAFile requests carry (this file's entries).
const ON_READ: u32 = 0x003e_0170;
const ON_OPEN: u32 = 0x003e_00d8;
const ON_CLOSE: u32 = 0x003e_0118;

/// `EAFile_QueueOpen`'s mode for a stream file (read).
const OPEN_READ: u32 = 1;

// --- Helpers. ---------------------------------------------------------------------------------

/// Stop the machine with a message.
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Unwound
}

/// `EA_MemCopy(dst, src, n)` into the ring ([`ring::copy`], a forward byte copy); nothing for
/// `n <= 0`, as `EA_MemCopy` does nothing then.
fn mem_copy(c: &mut Cpu, dst: u32, src: u32, n: i32) {
    if n > 0 {
        ring::copy(c, dst, src, n as u32);
    }
}

/// Run `f` on the open stream file whose header is at `header`; halt when there is none (the
/// old code would have worked on whatever the address held).
fn with_file<T>(c: &mut Cpu, header: u32, f: impl FnOnce(&mut StreamFile) -> T) -> R<T> {
    if let Some(sf) = files(c).file_mut(header) {
        return Ok(f(sf));
    }
    Err(halt(
        c,
        &format!("ea_stream: {header:#x} is not an open stream file"),
    ))
}

/// The stream file's current request (`curreq`); halt where the C++ dereferences a null one.
fn current(c: &mut Cpu, header: u32, who: &str) -> R<usize> {
    match with_file(c, header, |f| f.cur_req)? {
        Some(i) => Ok(i),
        None => Err(halt(
            c,
            &format!("{who}: stream file {header:#x} has no current request"),
        )),
    }
}

/// `inbetween(start, end, addr)` (0x3dfc08): whether `addr` lies in the ring range
/// `[start, end)`, where `end` below `start` wraps (unsigned compares).
fn inbetween(start: u32, end: u32, addr: u32) -> bool {
    if end >= start {
        (start..end).contains(&addr)
    } else {
        !(end..start).contains(&addr)
    }
}

/// `ALIGN64(n, p)`: `n` padded so that `p + n` ends on a 64-byte boundary (int arithmetic that
/// wraps).
fn align64(len: u32, at: u32) -> u32 {
    let low = at & 0x3f;
    (len.wrapping_add(low).wrapping_add(0x3f) & !0x3f).wrapping_sub(low)
}

/// Hand a name to `EAFile_QueueOpen` (which copies 0x100 bytes from its pointer) as a copy lent
/// below `sp`; the request id it returns.
fn queue_open(c: &mut Cpu, header: u32, name: &Name, priority: u32) -> R<u32> {
    lend(c, 0x100, |c, at| {
        name.store(c, at);
        crate::eafile::call_adapt_queue_open(c, at, OPEN_READ, priority, header)
    })
}

// --- decbufferusage (StreamFile_ConsumeBytes, 0x3dfc48). --------------------------------------

/// `void decbufferusage(STREAMHEADERtag* stream, int size)` (`StreamFile_ConsumeBytes`,
/// 0x3dfc48): lowers `bufferusage` by `n`; when that takes it from at least `greedylevel` to
/// below it (signed), the file turns greedy (`greedystate = 1`) and, while it is reading
/// (state 1), its pending read (`fop`) gets `priorityhigh` again (`EAFile_SetRequestPriority`).
pub fn consume_bytes(c: &mut Cpu, header: u32, n: u32) -> R<()> {
    let raise = with_file(c, header, |f| {
        let old = f.buffer_usage;
        let nw = old.wrapping_sub(n as i32);
        f.buffer_usage = nw;
        let lim = f.greedy_level;
        if old >= lim && nw < lim {
            f.greedy_state = 1;
            if f.state == ReadState::Running {
                return Some((f.fop, f.priority_high as u32));
            }
        }
        None
    })?;
    if let Some((fop, priority)) = raise {
        crate::eafile::call_adapt_set_request_priority(c, fop, priority)?;
    }
    Ok(())
}

// --- filterchunk (StreamFile_ClassifyChunk, 0x3dfe88). ----------------------------------------

/// The tap number of a chunk type `key`: the first filter whose `key & mask == value`, or -2.
pub fn classify(filters: &[Filter], key: u32) -> i32 {
    filters
        .iter()
        .find(|fl| key & fl.mask == fl.value)
        .map_or(-2, |fl| fl.tapnum)
}

/// `int filterchunk(STREAMHEADERtag* stream, STREAMCHUNKHDR* chunk)` (`StreamFile_ClassifyChunk`,
/// 0x3dfe88): the tap number for the chunk at `chunk` (its type word, in the ring) by the file's
/// filters ([`classify`]); -2 when no filter matches.
pub fn classify_chunk(c: &mut Cpu, header: u32, chunk: u32) -> R<i32> {
    let key = ring::read32(c, chunk);
    with_file(c, header, |f| classify(&f.filters, key))
}

// --- parsechunks (StreamFile_ParseChunks, 0x3dfed0). ------------------------------------------

/// `int parsechunks(STREAMHEADERtag* self)` (`StreamFile_ParseChunks`, 0x3dfed0): hands the newly
/// read chunks to the taps. Walks the chunk headers in the ring from `datatail` while a whole
/// header (`dataend - datatail >= 8`, signed) and the whole chunk are in. A size with its top
/// byte set is a padding chunk: it becomes an 8-byte chunk of the current request's
/// `endchunkid`. The end chunk (type `endchunkid`) is padded to end on 64 bytes. A chunk no
/// filter takes is marked released (-2) and skipped; any other is tagged with its tap number
/// (`size | tapnum << 24`), added to the tap's `gettable` (its first chunk becomes `getptr`) and
/// to `bufferusage` (`greedystate` clears when that reaches `greedylevel`), and `datatail` moves
/// past it. A cancelled current request (state 4) stops the walk, padding the chunk to 64 bytes
/// unless it is the end chunk. Returns 1 at the end chunk, else 0.
pub fn parse_chunks(c: &mut Cpu, header: u32) -> R<u32> {
    let cur = with_file(c, header, |f| f.cur_req)?;
    loop {
        let (tail, end) = with_file(c, header, |f| (f.data_tail, f.data_end))?;
        if (end.wrapping_sub(tail) as i32) < hdr::HEADER_SIZE as i32 {
            return Ok(0);
        }
        let Some(cur) = cur else {
            return Err(halt(
                c,
                &format!("parsechunks: stream file {header:#x} has no current request"),
            ));
        };
        let end_id = with_file(c, header, |f| f.requests[cur].end_chunk_id)?;
        let chunk = tail;
        let mut len = ring::read32(c, chunk.wrapping_add(4));
        if len & hdr::TAP_MASK != 0 {
            ring::write32(c, chunk, end_id);
            len = hdr::HEADER_SIZE;
            ring::write32(c, chunk.wrapping_add(4), len);
        }
        if end < tail.wrapping_add(len) {
            return Ok(0);
        }
        if ring::read32(c, chunk) == end_id {
            len = align64(len, tail);
        }
        let tapnum = classify_chunk(c, header, chunk)?;
        let busy = if tapnum < 0 {
            let busy = with_file(c, header, |f| {
                let busy = f.requests[cur].state == RequestState::Cancelled;
                if !busy {
                    f.data_tail = f.data_tail.wrapping_add(len);
                }
                busy
            })?;
            if !busy {
                ring::write32(c, chunk, hdr::RELEASED);
            }
            busy
        } else {
            ring::write32(
                c,
                chunk.wrapping_add(4),
                len | ((tapnum as u32) << hdr::TAP_SHIFT),
            );
            let tallied = with_file(c, header, |f| {
                if f.requests[cur].state == RequestState::Cancelled {
                    return Some(true);
                }
                let tap = f.taps.get_mut((tapnum as usize).wrapping_sub(1))?;
                tap.gettable = tap.gettable.wrapping_add(len as i32);
                if tap.gettable as u32 == len {
                    tap.getptr = chunk;
                }
                let old = f.buffer_usage;
                let nw = old.wrapping_add(len as i32);
                f.buffer_usage = nw;
                f.data_tail = f.data_tail.wrapping_add(len);
                let lim = f.greedy_level;
                if old < lim && nw >= lim {
                    f.greedy_state = 0;
                }
                Some(false)
            })?;
            match tallied {
                Some(busy) => busy,
                None => {
                    return Err(halt(
                        c,
                        &format!(
                            "parsechunks: stream file {header:#x}: a filter's tap {tapnum} is no tap"
                        ),
                    ));
                }
            }
        };
        if busy {
            if ring::read32(c, chunk) != end_id {
                let tail = with_file(c, header, |f| f.data_tail)?;
                let padded = align64(len, tail);
                ring::write32(
                    c,
                    chunk.wrapping_add(4),
                    padded | ((tapnum as u32) << hdr::TAP_SHIFT),
                );
            }
            return Ok(0);
        }
        if ring::read32(c, chunk) == end_id {
            return Ok(1);
        }
    }
}

// --- restartstream (StreamFile_IssueRead, 0x3e03d0). ------------------------------------------

/// `void restartstream(STREAMHEADERtag* strm, int priority)` (`StreamFile_IssueRead`, 0x3e03d0):
/// starts the next read of the current request.
///
/// Moves `datastart` past the wrap (-1: to `bufferstart`) and released (-2: by its size) chunks;
/// frees ([`super::file::free_request`]) the first requests while the next one is no longer
/// pending and its data (`datastart - 1`) is outside `[datastart, dataend)`. Then finds room at
/// `dataend`: up to `datastart - 65` when the data wrapped, else up to `bufferend - 0x40`; with
/// less than `readblocksize` there, the unread data (`datatail .. dataend`) moves to the ring's
/// start (`MEM_copy`; `bufferstart` keeps its 64-byte phase unless the request is in memory),
/// leaving a wrap marker, if it fits before `datastart`. No room: state 2 (stopped). A memory
/// request copies up to its end (`MEM_copy` from `address`) and completes at once
/// ([`on_read`]); a file request queues a read of `readblocksize` bytes at `priority`
/// (`EAFile_QueueRead`) with [`on_read`] as its callback.
pub fn issue_read(c: &mut Cpu, header: u32, priority: u32) -> R<()> {
    // Skip the wrap and released chunks at datastart.
    loop {
        let (start, tail, buffer_start) =
            with_file(c, header, |f| (f.data_start, f.data_tail, f.buffer_start))?;
        if start == tail {
            break;
        }
        let next = match ring::read32(c, start) {
            hdr::WRAP => buffer_start,
            hdr::RELEASED => start.wrapping_add(ring::read32(c, start.wrapping_add(4))),
            _ => break,
        };
        with_file(c, header, |f| f.data_start = next)?;
    }
    // Free the first requests whose data has been consumed.
    loop {
        let first = with_file(c, header, |f| f.first_req)?;
        let Some(first) = first else {
            return Err(halt(
                c,
                &format!("restartstream: stream file {header:#x} has no first request"),
            ));
        };
        let done = with_file(c, header, |f| {
            let Some(next) = f.requests[first].next else {
                return false;
            };
            let rq = &f.requests[next];
            rq.state != RequestState::Pending
                && !inbetween(f.data_start, f.data_end, rq.data_start.wrapping_sub(1))
        })?;
        if !done {
            break;
        }
        super::file::free_request(c, header, first);
    }
    // Find the room at dataend.
    let (rd, wr, buffer_end, block) = with_file(c, header, |f| {
        (f.data_start, f.data_end, f.buffer_end, f.read_block_size)
    })?;
    let mut avail = if wr < rd {
        rd.wrapping_sub(wr).wrapping_sub(65) as i32
    } else {
        buffer_end.wrapping_sub(wr).wrapping_sub(0x40) as i32
    };
    if wr >= rd && avail < block {
        // Move the unread data to the ring's start.
        let cur = current(c, header, "restartstream")?;
        let (memory, tail, buffer_start, actual) = with_file(c, header, |f| {
            (
                f.requests[cur].kind == RequestKind::Memory,
                f.data_tail,
                f.buffer_start,
                f.actual_buffer_start,
            )
        })?;
        let used = wr.wrapping_sub(tail) as i32;
        let mut space = rd.wrapping_sub(buffer_start) as i32;
        if !memory {
            space = space.wrapping_sub(0x40);
        }
        if space < used.wrapping_add(1) {
            with_file(c, header, |f| f.state = ReadState::Stopped)?;
            return Ok(());
        }
        let start = if used & 0x3f == 0 || memory {
            actual
        } else {
            actual.wrapping_sub(used.wrapping_rem(0x40).wrapping_sub(0x40) as u32)
        };
        with_file(c, header, |f| f.buffer_start = start)?;
        mem_copy(c, start, tail, used);
        // A wrap marker where the data was.
        ring::write32(c, tail.wrapping_add(4), hdr::HEADER_SIZE);
        ring::write32(c, tail, hdr::WRAP);
        let new_end = start.wrapping_add(used as u32);
        with_file(c, header, |f| {
            f.data_tail = start;
            f.data_end = new_end;
        })?;
        if ring::read32(c, rd) == hdr::WRAP {
            with_file(c, header, |f| f.data_start = start)?;
            avail = buffer_end.wrapping_sub(new_end).wrapping_sub(0x40) as i32;
        } else {
            avail = rd.wrapping_sub(new_end).wrapping_sub(1) as i32;
        }
        if avail < block {
            with_file(c, header, |f| f.state = ReadState::Stopped)?;
            return Ok(());
        }
    } else if avail < block {
        with_file(c, header, |f| f.state = ReadState::Stopped)?;
        return Ok(());
    }
    // Fill it.
    let cur = current(c, header, "restartstream")?;
    let (kind, fhandle, foffset, data_end) = with_file(c, header, |f| {
        (f.requests[cur].kind, f.fhandle, f.foffset, f.data_end)
    })?;
    if kind == RequestKind::Memory {
        let (n, from) = with_file(c, header, |f| {
            let rq = &f.requests[cur];
            let n = if rq.parm < foffset.wrapping_add(avail) {
                rq.parm.wrapping_sub(foffset)
            } else {
                avail
            };
            f.read_size = n;
            (n, rq.address)
        })?;
        mem_copy(c, data_end, from, n);
        with_file(c, header, |f| {
            let rq = &mut f.requests[cur];
            rq.address = rq.address.wrapping_add(n as u32);
        })?;
        return on_read(c, header);
    }
    with_file(c, header, |f| f.read_size = block)?;
    let fop = crate::eafile::ea_file_queue_read(
        c,
        fhandle,
        foffset as u32,
        data_end,
        block as u32,
        priority,
        header,
    )?;
    with_file(c, header, |f| f.fop = fop)?;
    if fop != 0 {
        gcall(c, EA_FILE_SET_REQUEST_CALLBACK, [fop, ON_READ])?;
    }
    Ok(())
}

// --- readcallback (StreamFile_OnRead, 0x3e0170). ----------------------------------------------

/// `void readcallback(int request, int status, STREAMHEADERtag* stream)` (`StreamFile_OnRead`,
/// 0x3e0170; the EAFile layer passes the header as the third argument): counts the bytes read (a
/// memory request its whole `readsize`; a file request what `EAFile_ReleaseRequest` returns for
/// `fop`), moves `foffset` and `dataend` on and parses the new chunks ([`parse_chunks`]). The
/// request is done at its end (`foffset + n >= parm`, memory), on a short read (file), at its end
/// chunk or when cancelled (state 4): it is marked done (3, unless cancelled) and the next
/// request starts at `priorityhigh` ([`start_next_request`]). Otherwise the next read goes out at
/// `priorityhigh - 1` ([`issue_read`]).
pub fn on_read(c: &mut Cpu, header: u32) -> R<()> {
    let cur = current(c, header, "readcallback")?;
    let (kind, read_size, fop) =
        with_file(c, header, |f| (f.requests[cur].kind, f.read_size, f.fop))?;
    let (n, flag) = if kind == RequestKind::Memory {
        let (foffset, parm) = with_file(c, header, |f| (f.foffset, f.requests[cur].parm))?;
        (read_size, foffset.wrapping_add(read_size) >= parm)
    } else {
        let n = crate::eafile::call_adapt_release_request(c, fop)? as i32;
        (n, n < read_size)
    };
    with_file(c, header, |f| {
        f.foffset = f.foffset.wrapping_add(n);
        f.data_end = f.data_end.wrapping_add(n as u32);
    })?;
    let finished = parse_chunks(c, header)?;
    let (cancelled, high) = with_file(c, header, |f| {
        (
            f.requests[cur].state == RequestState::Cancelled,
            f.priority_high as u32,
        )
    })?;
    if cancelled || flag || finished != 0 {
        if !cancelled {
            with_file(c, header, |f| {
                f.requests[cur].state = RequestState::Completed
            })?;
        }
        start_next_request(c, header, high)
    } else {
        issue_read(c, header, high.wrapping_sub(1))
    }
}

// --- opencallback (StreamFile_OnOpen, 0x3e00d8). ----------------------------------------------

/// `void opencallback(int request, int status, STREAMHEADERtag* stream)` (`StreamFile_OnOpen`,
/// 0x3e00d8): completes the open (`EAFile_ReleaseRequest(fop)`), keeps the file handle
/// (`fhandle`) and, when the file opened, starts reading at `priorityhigh` ([`issue_read`]).
pub fn on_open(c: &mut Cpu, header: u32) -> R<()> {
    let fop = with_file(c, header, |f| f.fop)?;
    let fhandle = crate::eafile::call_adapt_release_request(c, fop)?;
    let high = with_file(c, header, |f| {
        f.fhandle = fhandle;
        f.priority_high as u32
    })?;
    if fhandle != 0 {
        issue_read(c, header, high)?;
    }
    Ok(())
}

// --- closecallback (StreamFile_OnClose, 0x3e0118). --------------------------------------------

/// `void closecallback(int request, int status, STREAMHEADERtag* stream)` (`StreamFile_OnClose`,
/// 0x3e0118): completes the close (`EAFile_ReleaseRequest(fop)`) and opens the file named in
/// `fname` at `priorityhigh` (`EAFile_QueueOpen`, mode 1), with [`on_open`] as the callback of
/// the open when it was queued.
pub fn on_close(c: &mut Cpu, header: u32) -> R<()> {
    let fop = with_file(c, header, |f| f.fop)?;
    crate::eafile::call_adapt_release_request(c, fop)?;
    let (name, high) = with_file(c, header, |f| (f.fname.clone(), f.priority_high as u32))?;
    let op = queue_open(c, header, &name, high)?;
    with_file(c, header, |f| f.fop = op)?;
    if op != 0 {
        gcall(c, EA_FILE_SET_REQUEST_CALLBACK, [op, ON_OPEN])?;
    }
    Ok(())
}

// --- startnextrequest (StreamFile_StartNextRequest, 0x3e0270). --------------------------------

/// `void startnextrequest(STREAMHEADERtag* self, int priority)` (`StreamFile_StartNextRequest`,
/// 0x3e0270): moves the file on to the request to read: the current one while it is pending,
/// else the one after it. With none the file goes idle (state 0). Otherwise the request starts
/// (state 2, `datastart = datatail`) and `dataend` goes back to `datatail`. A memory request, or
/// a file request on the file already open (same name), reads at once ([`issue_read`] at
/// `priority`, `foffset` 0 or the request's `parm`); a different file is remembered in `fname`
/// and opened (`EAFile_QueueOpen`, callback [`on_open`]) or, while another is open, that one
/// closed first (`EAFile_QueueClose`, callback [`on_close`]), both at `priority`.
pub fn start_next_request(c: &mut Cpu, header: u32, priority: u32) -> R<()> {
    let job = with_file(c, header, |f| {
        let cur_req = f.cur_req;
        let job = match cur_req {
            None => None,
            Some(cur) if f.requests[cur].state == RequestState::Pending => Some(cur),
            Some(cur) => {
                let next = f.requests[cur].next;
                if next.is_some() {
                    f.cur_req = next;
                }
                next
            }
        };
        match job {
            None => f.state = ReadState::Idle,
            Some(j) => {
                let tail = f.data_tail;
                let rq = &mut f.requests[j];
                rq.state = RequestState::Executing;
                rq.data_start = tail;
                f.data_end = tail;
            }
        }
        job
    })?;
    let Some(job) = job else {
        return Ok(());
    };
    // `None`: read now; `Some((fhandle, name))`: open (or close first) a different file.
    let other = with_file(c, header, |f| {
        if f.requests[job].kind == RequestKind::Memory {
            f.foffset = 0;
            return None;
        }
        f.foffset = f.requests[job].parm;
        if f.requests[job].fname.c_str() == f.fname.c_str() {
            return None;
        }
        let name = f.requests[job].fname.clone();
        f.fname.strcpy_from(&name);
        Some((f.fhandle, f.fname.clone()))
    })?;
    let Some((fhandle, name)) = other else {
        return issue_read(c, header, priority);
    };
    let (op, callback) = if fhandle == 0 {
        (queue_open(c, header, &name, priority)?, ON_OPEN)
    } else {
        (
            crate::eafile::call_adapt_queue_close(c, fhandle, priority, header)?,
            ON_CLOSE,
        )
    };
    with_file(c, header, |f| f.fop = op)?;
    if op != 0 {
        gcall(c, EA_FILE_SET_REQUEST_CALLBACK, [op, callback])?;
    }
    Ok(())
}

// --- STREAM_get (StreamFile_GetChunk, 0x3e12e0). ----------------------------------------------

/// `STREAMCHUNKHDR* STREAM_get(int tapHandle)` (`StreamFile_GetChunk`, 0x3e12e0): the tap's next
/// chunk (a ring address), or 0 for a bad handle or a tap with nothing `gettable`. Clears the tap
/// number in the chunk's size, takes the size off `gettable` and, while bytes are left, walks the
/// ring on (by size; a wrap marker goes to `bufferstart`) to the next chunk tagged for this tap,
/// the new `getptr`.
pub fn get_chunk(c: &mut Cpu, handle: u32) -> R<u32> {
    let Some((header, tap)) = files(c).validate(handle) else {
        return Ok(0);
    };
    let (gettable, chunk) = with_file(c, header, |f| (f.taps[tap].gettable, f.taps[tap].getptr))?;
    if gettable == 0 {
        return Ok(0);
    }
    let n = ring::read32(c, chunk.wrapping_add(4)) & hdr::SIZE_MASK;
    ring::write32(c, chunk.wrapping_add(4), n);
    let (rem, tag, buffer_start) = with_file(c, header, |f| {
        let t = &mut f.taps[tap];
        t.gettable = t.gettable.wrapping_sub(n as i32);
        (
            t.gettable,
            (t.tapnum as u32) << hdr::TAP_SHIFT,
            f.buffer_start,
        )
    })?;
    if rem > 0 {
        let mut next = chunk.wrapping_add(n);
        while ring::read32(c, next.wrapping_add(4)) & hdr::TAP_MASK != tag {
            next = if ring::read32(c, next) == hdr::WRAP {
                buffer_start
            } else {
                next.wrapping_add(ring::read32(c, next.wrapping_add(4)) & hdr::SIZE_MASK)
            };
        }
        with_file(c, header, |f| f.taps[tap].getptr = next)?;
    }
    Ok(chunk)
}

// --- STREAM_release (StreamFile_ReleaseChunk, 0x3e13e8). --------------------------------------

/// `void STREAM_release(int handle, STREAMCHUNKHDR* chunk)` (`StreamFile_ReleaseChunk`,
/// 0x3e13e8): gives a chunk back to its stream file. For a valid tap handle and a chunk inside
/// `[bufferstart, bufferend - 8]` that is not released yet: marks it released (-2 in the ring),
/// takes its size off the buffer usage ([`consume_bytes`]) and, when the file was stopped for
/// room (state 2), sets it running (1) and restarts the reads ([`issue_read`]) at `priorityhigh`
/// while greedy, else `prioritylow`.
pub fn release_chunk(c: &mut Cpu, handle: u32, chunk: u32) -> R<()> {
    let Some((header, _)) = files(c).validate(handle) else {
        return Ok(());
    };
    let (start, end) = with_file(c, header, |f| (f.buffer_start, f.buffer_end))?;
    if chunk < start || end.wrapping_sub(hdr::HEADER_SIZE) < chunk {
        return Ok(());
    }
    if ring::read32(c, chunk) == hdr::RELEASED {
        return Ok(());
    }
    let size = ring::read32(c, chunk.wrapping_add(4));
    ring::write32(c, chunk, hdr::RELEASED);
    consume_bytes(c, header, size)?;
    let restart = with_file(c, header, |f| {
        if f.state != ReadState::Stopped {
            return None;
        }
        f.state = ReadState::Running;
        Some(if f.greedy_state != 0 {
            f.priority_high as u32
        } else {
            f.priority_low as u32
        })
    })?;
    if let Some(priority) = restart {
        issue_read(c, header, priority)?;
    }
    Ok(())
}

// --- Register adapters. ----------------------------------------------------------------------
//
// The EAFile layer calls the three callbacks by address with the header as the third argument;
// the internal entries (IssueRead, StartNextRequest, ParseChunks, ClassifyChunk, ConsumeBytes)
// take the header as their first; GetChunk and ReleaseChunk take a tap handle.

fn a_issue_read(c: &mut Cpu) {
    adapt(c, e_issue_read)
}

fn e_issue_read(c: &mut Cpu, a: &Args) -> Done {
    issue_read(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_on_read(c: &mut Cpu) {
    adapt(c, e_on_read)
}

fn e_on_read(c: &mut Cpu, a: &Args) -> Done {
    on_read(c, a.w(2))?;
    Ok(Out::VOID)
}

fn a_on_open(c: &mut Cpu) {
    adapt(c, e_on_open)
}

fn e_on_open(c: &mut Cpu, a: &Args) -> Done {
    on_open(c, a.w(2))?;
    Ok(Out::VOID)
}

fn a_on_close(c: &mut Cpu) {
    adapt(c, e_on_close)
}

fn e_on_close(c: &mut Cpu, a: &Args) -> Done {
    on_close(c, a.w(2))?;
    Ok(Out::VOID)
}

fn a_start_next_request(c: &mut Cpu) {
    adapt(c, e_start_next_request)
}

fn e_start_next_request(c: &mut Cpu, a: &Args) -> Done {
    start_next_request(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_parse_chunks(c: &mut Cpu) {
    adapt(c, e_parse_chunks)
}

fn e_parse_chunks(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(parse_chunks(c, a.w(0))?))
}

fn a_classify_chunk(c: &mut Cpu) {
    adapt(c, e_classify_chunk)
}

fn e_classify_chunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(classify_chunk(c, a.w(0), a.w(1))? as u32))
}

fn a_consume_bytes(c: &mut Cpu) {
    adapt(c, e_consume_bytes)
}

fn e_consume_bytes(c: &mut Cpu, a: &Args) -> Done {
    consume_bytes(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_get_chunk(c: &mut Cpu) {
    adapt(c, e_get_chunk)
}

fn e_get_chunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_chunk(c, a.w(0))?))
}

fn a_release_chunk(c: &mut Cpu) {
    adapt(c, e_release_chunk)
}

fn e_release_chunk(c: &mut Cpu, a: &Args) -> Done {
    release_chunk(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this file: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_03d0, a_issue_read, "StreamFile_IssueRead"),
    (0x003e_0170, a_on_read, "StreamFile_OnRead"),
    (0x003e_00d8, a_on_open, "StreamFile_OnOpen"),
    (0x003e_0118, a_on_close, "StreamFile_OnClose"),
    (
        0x003e_0270,
        a_start_next_request,
        "StreamFile_StartNextRequest",
    ),
    (0x003d_fed0, a_parse_chunks, "StreamFile_ParseChunks"),
    (0x003d_fe88, a_classify_chunk, "StreamFile_ClassifyChunk"),
    (0x003d_fc48, a_consume_bytes, "StreamFile_ConsumeBytes"),
    (0x003e_12e0, a_get_chunk, "StreamFile_GetChunk"),
    (0x003e_13e8, a_release_chunk, "StreamFile_ReleaseChunk"),
];

// --- Direct calls. ---------------------------------------------------------------------------
//
// The old `call_*` names (`ealib::call_adapt_issue_read`, `misc_8::call_stream_file_*`,
// `misc_7::call_stream_file_classify_chunk`, `misc_6::call_stream_file_consume_bytes`). The
// void ones answer 0.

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

/// `StreamFile_IssueRead` (restartstream) called directly.
pub fn call_adapt_issue_read(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003e_03d0, &SLOT, a_issue_read, &[x0, x1], |c| {
        issue_read(c, x0, x1).map(|()| 0)
    })
}

/// `StreamFile_StartNextRequest` called directly.
pub fn call_stream_file_start_next_request(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(
        c,
        0x003e_0270,
        &SLOT,
        a_start_next_request,
        &[x0, x1],
        |c| start_next_request(c, x0, x1).map(|()| 0),
    )
}

/// `StreamFile_ParseChunks` called directly.
pub fn call_stream_file_parse_chunks(c: &mut Cpu, x0: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003d_fed0, &SLOT, a_parse_chunks, &[x0], |c| {
        parse_chunks(c, x0)
    })
}

/// `StreamFile_ClassifyChunk` called directly.
pub fn call_stream_file_classify_chunk(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003d_fe88, &SLOT, a_classify_chunk, &[x0, x1], |c| {
        classify_chunk(c, x0, x1).map(|v| v as u32)
    })
}

/// `StreamFile_ConsumeBytes` called directly.
pub fn call_stream_file_consume_bytes(c: &mut Cpu, x0: u32, x1: u32) -> R<u32> {
    static SLOT: Slot = OnceLock::new();
    direct(c, 0x003d_fc48, &SLOT, a_consume_bytes, &[x0, x1], |c| {
        consume_bytes(c, x0, x1).map(|()| 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: u32 = 0x0010_0000;
    const SIZE: u32 = 0x8000;
    /// Chunk types: a header, an end chunk, one no filter takes.
    const HEAD: u32 = 0x6c48_4353;
    const END: u32 = 0x6c45_4353;
    const OTHER: u32 = 0x1234_5678;

    /// An open stream file at `BLOCK`: filters `HEAD -> tap 1`, `END -> tap 2`, request 0 being
    /// read with end chunk `END`. Returns the ring's start and tap 1's handle.
    fn open(c: &mut Cpu) -> (u32, u32) {
        let mut f = StreamFile::new(BLOCK, SIZE, 4, 3, 2);
        f.filters[0] = Filter {
            mask: !0,
            value: HEAD,
            tapnum: 1,
        };
        f.filters[1] = Filter {
            mask: !0,
            value: END,
            tapnum: 2,
        };
        f.filters[2] = Filter {
            mask: 0xffff_0000,
            value: 0x7f7f_0000,
            tapnum: 1,
        };
        f.requests[0].state = RequestState::Executing;
        f.requests[0].end_chunk_id = END;
        f.requests[0].next = None;
        f.first_req = Some(0);
        f.cur_req = Some(0);
        f.last_req = Some(0);
        f.free_req = Some(1);
        let (ring, tap) = (f.actual_buffer_start, f.tap_addr(0));
        files(c).insert(f);
        (ring, tap)
    }

    fn put_chunk(c: &mut Cpu, at: u32, ty: u32, size: u32) {
        c.sw(at, ty as u64);
        c.sw(at + 4, size as u64);
    }

    fn file(c: &mut Cpu) -> StreamFile {
        files(c).file(BLOCK).expect("open").clone()
    }

    #[test]
    fn filters_pick_the_first_match() {
        let filters = [
            Filter {
                mask: 0xff,
                value: 0x53,
                tapnum: 3,
            },
            Filter {
                mask: 0,
                value: 0,
                tapnum: 1,
            },
        ];
        assert_eq!(classify(&filters, 0x1234_5653), 3);
        assert_eq!(classify(&filters, 0x1234_5654), 1);
        assert_eq!(classify(&filters[..1], 0x1234_5654), -2);
        assert_eq!(classify(&[], 0), -2);
    }

    #[test]
    fn align64_ends_on_64_bytes() {
        assert_eq!(align64(0x18, 0x30), 0x50);
        assert_eq!(align64(0x40, 0x100), 0x40);
        assert_eq!(align64(8, 0x1000), 0x40);
        assert_eq!(align64(0, 0x1004), 0x3c);
        for (len, at) in [(1, 0x13), (0x41, 0x7f), (0x100, 0x3c)] {
            assert_eq!((at + align64(len, at)) & 0x3f, 0);
            assert!(align64(len, at) >= len);
        }
        assert!(inbetween(0x10, 0x20, 0x10));
        assert!(!inbetween(0x10, 0x20, 0x20));
        assert!(inbetween(0x20, 0x10, 0x30));
        assert!(inbetween(0x20, 0x10, 0x0f));
        assert!(!inbetween(0x20, 0x10, 0x15));
    }

    #[test]
    fn parse_tags_tallies_and_pads_the_end_chunk() {
        let mut c = Cpu::detached();
        let (ring, _) = open(&mut c);
        put_chunk(&mut c, ring, HEAD, 0x20);
        put_chunk(&mut c, ring + 0x20, OTHER, 0x10);
        put_chunk(&mut c, ring + 0x30, END, 0x18);
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.data_end = ring + 0x48;
        f.greedy_level = 0x40;
        f.greedy_state = 1;
        assert!(matches!(parse_chunks(&mut c, BLOCK), Ok(1)));
        // The header chunk is tap 1's, the unknown one released, the end chunk padded to 64.
        assert_eq!(c.lw(ring + 4) as u32, 0x20 | (1 << 24));
        assert_eq!(c.lw(ring + 0x20) as u32, hdr::RELEASED);
        assert_eq!(c.lw(ring + 0x24) as u32, 0x10);
        assert_eq!(c.lw(ring + 0x34) as u32, 0x50 | (2 << 24));
        let f = file(&mut c);
        assert_eq!((f.taps[0].gettable, f.taps[0].getptr), (0x20, ring));
        assert_eq!((f.taps[1].gettable, f.taps[1].getptr), (0x50, ring + 0x30));
        assert_eq!(f.buffer_usage, 0x70);
        assert_eq!(f.data_tail, ring + 0x80);
        assert_eq!(f.greedy_state, 0);
        // Less than a header, then a chunk that is not all in: nothing moves.
        files(&mut c).file_mut(BLOCK).expect("open").data_end = ring + 0x84;
        assert!(matches!(parse_chunks(&mut c, BLOCK), Ok(0)));
        put_chunk(&mut c, ring + 0x80, HEAD, 0x40);
        files(&mut c).file_mut(BLOCK).expect("open").data_end = ring + 0xa0;
        assert!(matches!(parse_chunks(&mut c, BLOCK), Ok(0)));
        assert_eq!(c.lw(ring + 0x84) as u32, 0x40);
        assert_eq!(file(&mut c).data_tail, ring + 0x80);
        // A second header chunk adds to tap 1 without moving its getptr.
        files(&mut c).file_mut(BLOCK).expect("open").data_end = ring + 0xc0;
        assert!(matches!(parse_chunks(&mut c, BLOCK), Ok(0)));
        let f = file(&mut c);
        assert_eq!((f.taps[0].gettable, f.taps[0].getptr), (0x60, ring));
        assert_eq!(f.data_tail, ring + 0xc0);
        // A size with its top byte set is an 8-byte end chunk, padded to 64.
        put_chunk(&mut c, ring + 0xc0, OTHER, 0x0100_0000);
        files(&mut c).file_mut(BLOCK).expect("open").data_end = ring + 0xc8;
        assert!(matches!(parse_chunks(&mut c, BLOCK), Ok(1)));
        assert_eq!(c.lw(ring + 0xc0) as u32, END);
        assert_eq!(c.lw(ring + 0xc4) as u32, 0x40 | (2 << 24));
        assert_eq!(file(&mut c).data_tail, ring + 0x100);
    }

    #[test]
    fn parse_stops_on_a_cancelled_request() {
        let mut c = Cpu::detached();
        let (ring, _) = open(&mut c);
        put_chunk(&mut c, ring, HEAD, 0x20);
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.data_end = ring + 0x20;
        f.requests[0].state = RequestState::Cancelled;
        assert!(matches!(parse_chunks(&mut c, BLOCK), Ok(0)));
        // Tagged and padded to 64, not tallied, datatail kept.
        assert_eq!(c.lw(ring + 4) as u32, 0x40 | (1 << 24));
        let f = file(&mut c);
        assert_eq!((f.taps[0].gettable, f.buffer_usage), (0, 0));
        assert_eq!(f.data_tail, ring);
        // An unknown chunk stays as it is.
        put_chunk(&mut c, ring, OTHER, 0x20);
        assert!(matches!(parse_chunks(&mut c, BLOCK), Ok(0)));
        assert_eq!(c.lw(ring) as u32, OTHER);
        assert_eq!(c.lw(ring + 4) as u32, 0x40 | (0xfe << 24));
    }

    #[test]
    fn get_walks_to_the_taps_next_chunk() {
        let mut c = Cpu::detached();
        let (ring, tap) = open(&mut c);
        // Tap 1's chunk, tap 2's, a wrap marker; tap 1's next one at bufferstart.
        put_chunk(&mut c, ring, HEAD, 0x20 | (1 << 24));
        put_chunk(&mut c, ring + 0x20, END, 0x10 | (2 << 24));
        put_chunk(&mut c, ring + 0x30, hdr::WRAP, 8);
        put_chunk(&mut c, ring + 0x200, HEAD, 0x30 | (1 << 24));
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.buffer_start = ring + 0x200;
        f.taps[0].gettable = 0x50;
        f.taps[0].getptr = ring;
        assert!(matches!(get_chunk(&mut c, tap), Ok(r) if r == ring));
        assert_eq!(c.lw(ring + 4) as u32, 0x20);
        let f = file(&mut c);
        assert_eq!((f.taps[0].gettable, f.taps[0].getptr), (0x30, ring + 0x200));
        // The last chunk: nothing left, getptr stays.
        assert!(matches!(get_chunk(&mut c, tap), Ok(r) if r == ring + 0x200));
        assert_eq!(c.lw(ring + 0x204) as u32, 0x30);
        let f = file(&mut c);
        assert_eq!((f.taps[0].gettable, f.taps[0].getptr), (0, ring + 0x200));
        // Empty tap, bad handles.
        assert!(matches!(get_chunk(&mut c, tap), Ok(0)));
        assert!(matches!(get_chunk(&mut c, 0), Ok(0)));
        assert!(matches!(get_chunk(&mut c, BLOCK), Ok(0)));
    }

    #[test]
    fn release_marks_and_counts_the_chunk() {
        let mut c = Cpu::detached();
        let (ring, tap) = open(&mut c);
        put_chunk(&mut c, ring + 0x40, HEAD, 0x20);
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.buffer_usage = 0x50;
        f.greedy_level = 0x40;
        f.state = ReadState::Idle;
        assert!(release_chunk(&mut c, tap, ring + 0x40).is_ok());
        assert_eq!(c.lw(ring + 0x40) as u32, hdr::RELEASED);
        let f = file(&mut c);
        // 0x50 -> 0x30 crossed the greedy level: greedy, no read to raise while idle.
        assert_eq!((f.buffer_usage, f.greedy_state), (0x30, 1));
        // Released already, outside the buffer, a bad handle: nothing.
        assert!(release_chunk(&mut c, tap, ring + 0x40).is_ok());
        put_chunk(&mut c, ring - 0x40, HEAD, 0x20);
        assert!(release_chunk(&mut c, tap, ring - 0x40).is_ok());
        let end = BLOCK + SIZE;
        put_chunk(&mut c, end - 4, HEAD, 0x20);
        assert!(release_chunk(&mut c, tap, end - 4).is_ok());
        put_chunk(&mut c, ring + 0x80, HEAD, 0x20);
        assert!(release_chunk(&mut c, 0, ring + 0x80).is_ok());
        assert_eq!(c.lw(ring - 0x40) as u32, HEAD);
        assert_eq!(c.lw(end - 4) as u32, HEAD);
        assert_eq!(c.lw(ring + 0x80) as u32, HEAD);
        assert_eq!(file(&mut c).buffer_usage, 0x30);
        // Above the level again: no change of the greedy state.
        files(&mut c).file_mut(BLOCK).expect("open").greedy_state = 0;
        files(&mut c).file_mut(BLOCK).expect("open").buffer_usage = 0x80;
        assert!(release_chunk(&mut c, tap, ring + 0x80).is_ok());
        let f = file(&mut c);
        assert_eq!((f.buffer_usage, f.greedy_state), (0x60, 0));
    }

    #[test]
    fn start_next_goes_idle_without_a_request() {
        let mut c = Cpu::detached();
        open(&mut c);
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.state = ReadState::Running;
        f.cur_req = None;
        assert!(start_next_request(&mut c, BLOCK, 50).is_ok());
        assert_eq!(file(&mut c).state, ReadState::Idle);
        // A finished current request with nothing after it: idle, curreq stays.
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.state = ReadState::Running;
        f.cur_req = Some(0);
        f.requests[0].state = RequestState::Completed;
        assert!(start_next_request(&mut c, BLOCK, 50).is_ok());
        let f = file(&mut c);
        assert_eq!((f.state, f.cur_req), (ReadState::Idle, Some(0)));
    }

    #[test]
    fn restart_skips_dead_chunks_and_stops_without_room() {
        let mut c = Cpu::detached();
        let (ring, _) = open(&mut c);
        // A released chunk, then a wrap marker at datastart; the unread data cannot move.
        put_chunk(&mut c, ring + 0x200, hdr::RELEASED, 0x40);
        put_chunk(&mut c, ring + 0x240, hdr::WRAP, 8);
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.data_start = ring + 0x200;
        f.data_tail = ring;
        f.data_end = BLOCK + SIZE - 0x50;
        f.state = ReadState::Running;
        assert!(issue_read(&mut c, BLOCK, 150).is_ok());
        let f = file(&mut c);
        assert_eq!(f.data_start, ring);
        assert_eq!(f.state, ReadState::Stopped);
        assert_eq!((f.data_tail, f.data_end), (ring, BLOCK + SIZE - 0x50));
        // Wrapped data with too little room before datastart: stopped too.
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.data_start = ring + 0x400;
        f.data_tail = ring + 0x400;
        f.data_end = ring + 0x100;
        f.state = ReadState::Running;
        assert!(issue_read(&mut c, BLOCK, 150).is_ok());
        assert_eq!(file(&mut c).state, ReadState::Stopped);
    }

    /// [`open`] with the ring owned by the typed state ([`ring::own`]).
    fn open_owned(c: &mut Cpu) -> (u32, u32) {
        let (base, tap) = open(c);
        ring::own(c, BLOCK);
        assert!(ring::is_owned(c, base));
        (base, tap)
    }

    fn put_owned(c: &mut Cpu, at: u32, ty: u32, size: u32) {
        ring::write32(c, at, ty);
        ring::write32(c, at + 4, size);
    }

    #[test]
    fn an_owned_ring_takes_the_chunk_header_writes() {
        let mut c = Cpu::detached();
        let (base, tap) = open_owned(&mut c);
        put_owned(&mut c, base, HEAD, 0x20);
        put_owned(&mut c, base + 0x20, OTHER, 0x10);
        put_owned(&mut c, base + 0x30, END, 0x18);
        files(&mut c).file_mut(BLOCK).expect("open").data_end = base + 0x48;
        assert!(matches!(parse_chunks(&mut c, BLOCK), Ok(1)));
        assert_eq!(ring::read32(&mut c, base + 4), 0x20 | (1 << 24));
        assert_eq!(ring::read32(&mut c, base + 0x20), hdr::RELEASED);
        assert_eq!(ring::read32(&mut c, base + 0x34), 0x50 | (2 << 24));
        // The guest bytes under the ring are untouched.
        for at in [0, 4, 0x20, 0x34] {
            assert_eq!(c.bus.read32(base + at), 0);
        }
        // STREAM_get clears the tap number, STREAM_release marks the chunk, in the ring.
        assert!(matches!(get_chunk(&mut c, tap), Ok(r) if r == base));
        assert_eq!(ring::read32(&mut c, base + 4), 0x20);
        assert!(release_chunk(&mut c, tap, base).is_ok());
        assert_eq!(ring::read32(&mut c, base), hdr::RELEASED);
        assert_eq!(c.bus.read32(base), 0);
        assert_eq!(file(&mut c).buffer_usage, 0x50);
    }

    #[test]
    fn a_memory_request_copies_into_an_owned_ring() {
        let mut c = Cpu::detached();
        let (base, _) = open_owned(&mut c);
        // The memory block (guest memory): a header chunk, one no filter takes, the end chunk.
        let src = 0x0030_0000;
        for (at, word) in [
            (0, HEAD),
            (4, 0x20),
            (0x20, OTHER),
            (0x24, 0x10),
            (0x30, END),
            (0x34, 0x18),
        ] {
            c.bus.write32(src + at, word);
        }
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.requests[0].kind = RequestKind::Memory;
        f.requests[0].parm = 0x48;
        f.requests[0].address = src;
        f.read_block_size = 0x100;
        f.state = ReadState::Running;
        assert!(issue_read(&mut c, BLOCK, 150).is_ok());
        // Copied, parsed and done: the request completes and the file goes idle.
        let f = file(&mut c);
        assert_eq!((f.data_end, f.data_tail), (base + 0x48, base + 0x80));
        assert_eq!(f.requests[0].state, RequestState::Completed);
        assert_eq!(f.requests[0].address, src + 0x48);
        assert_eq!(f.state, ReadState::Idle);
        assert_eq!(ring::read32(&mut c, base), HEAD);
        assert_eq!(ring::read32(&mut c, base + 4), 0x20 | (1 << 24));
        assert_eq!(ring::read32(&mut c, base + 0x20), hdr::RELEASED);
        assert_eq!(ring::read32(&mut c, base + 0x30), END);
        assert_eq!(c.bus.read32(base), 0);
        // The source is read, not changed.
        assert_eq!(c.bus.read32(src + 4), 0x20);
    }

    #[test]
    fn compaction_moves_the_unread_data_inside_an_owned_ring() {
        let mut c = Cpu::detached();
        let (base, _) = open_owned(&mut c);
        let wr = BLOCK + SIZE - 0x80;
        let tail = wr - 0x20;
        // The unread chunk at the top of the ring, the end chunk still in guest memory.
        put_owned(&mut c, tail, HEAD, 0x20);
        let src = 0x0030_0000;
        c.bus.write32(src, END);
        c.bus.write32(src + 4, 0x18);
        let f = files(&mut c).file_mut(BLOCK).expect("open");
        f.requests[0].kind = RequestKind::Memory;
        f.requests[0].parm = 0x18;
        f.requests[0].address = src;
        f.read_block_size = 0x100;
        f.data_start = tail;
        f.data_tail = tail;
        f.data_end = wr;
        f.state = ReadState::Running;
        assert!(issue_read(&mut c, BLOCK, 150).is_ok());
        // A wrap marker where the data was; the data at the ring's start, then the new chunk.
        assert_eq!(ring::read32(&mut c, tail), hdr::WRAP);
        assert_eq!(ring::read32(&mut c, tail + 4), hdr::HEADER_SIZE);
        assert_eq!(ring::read32(&mut c, base), HEAD);
        assert_eq!(ring::read32(&mut c, base + 4), 0x20 | (1 << 24));
        assert_eq!(ring::read32(&mut c, base + 0x20), END);
        assert_eq!(ring::read32(&mut c, base + 0x24), 0x20 | (2 << 24));
        assert_eq!((c.bus.read32(base), c.bus.read32(tail)), (0, 0));
        let f = file(&mut c);
        assert_eq!((f.data_start, f.buffer_start), (base, base));
        assert_eq!((f.data_end, f.data_tail), (base + 0x38, base + 0x40));
        assert_eq!(f.requests[0].state, RequestState::Completed);
        assert_eq!(f.state, ReadState::Idle);
    }
}
