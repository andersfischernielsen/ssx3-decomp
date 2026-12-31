//! The EA stream files' headers, requests, filters and taps as owned Rust state.
//!
//! EA REAL's `stream.c` (`../devvydont-ssx3/src/ealib/realfile/stream.c`, `include/ealib/stream.h`)
//! lays one stream file out at the start of a caller-supplied block: the 0x180-byte header
//! (`STREAMHEADERtag`, 'STRM'), `requests` request records of 0x124 bytes (`STREAMREQUESTtag`),
//! `filters` filters of 0xc bytes (`FILTERSTRUCTtag`), `taps` taps of 0x10 bytes
//! (`TAPSTRUCTtag`), then the data ring from the next 64-byte boundary to the end of the block.
//! This module is the one typed definition of the header and the arrays: [`StreamFile`] (with
//! [`StreamFileRequest`], [`Filter`], [`Tap`]), owned by [`StreamFiles`] in
//! `c.state::<StreamFiles>()` ([`files`]).
//!
//! Field names follow the C++ (`stream.h`); the Rust ports named the same offsets differently in
//! every file (`ealib.rs`, `ea_stream_file.rs`, `misc_3/6/7/8/11/12.rs`), and some of those names
//! are wrong (a table at the end of this file maps every one of them to its field). Every field's
//! doc starts with its offset in the old layout. Widths and signedness are the C++ ones (`int`
//! is `i32`, a pointer into the ring or the caller's memory is a `u32` guest address); where the
//! old code compares a field unsigned, the doc says so.
//!
//! **Handles.** What the callers keep stays a guest address:
//! - a tap handle (what `STREAM_create` and `STREAM_taphandle` return, what every `STREAM_*`
//!   entry point takes as `handle`) is the guest address of the tap's 0x10-byte entry in the old
//!   layout ([`Layout::tap`]); `STREAM_create`'s result is tap 1's entry (`tap[0]`), which is
//!   **not** the block address. `validatehandle` (`*handle` is the header, whose first word must
//!   be 'STRM') becomes [`StreamFiles::validate`]: the tap map, then the file's
//!   [`StreamFile::id_ok`];
//! - the header address (the caller's block, [`StreamFile::block`]) is the key of
//!   [`StreamFiles::files`] and the user data the EAFile requests carry back to the read / open /
//!   close callbacks;
//! - a request is its index into [`StreamFile::requests`]; its id word (`slot | serial * 0x100`)
//!   is what callers hold and is unchanged.
//!
//! **What stays guest memory:** the ring (`actualbufferstart .. bufferend`), the chunk headers in
//! it (type -1 wrap, -2 released, size with the tap number in the top byte: [`chunk`]), the bytes
//! the disc read and the memory copies write; the EAFile layer's records; the strings the callers
//! pass (names are copied into [`Name`]s); the caller's block outside the header and arrays.
//!
//! **What disappears:** the mutex at `+4` (`MUTEX`, `EAMutex_*`): one loop, nothing else runs
//! inside a `STREAM_*` call and only these functions read its words. The request-id serial at
//! [`addr::REQUEST_SERIAL`] (`stream_requestidcounter`) becomes [`StreamFiles::serial`], adopted
//! from guest RAM once ([`files`]); only `getfreerequest` read or wrote it.

use ssx3_ee_rt::Cpu;
use std::collections::BTreeMap;

/// The guest addresses, sizes and limits of the old layout.
pub mod addr {
    /// `stream_requestidcounter` (`D_00519C18`): the request-id serial, in steps of 0x100, never
    /// 0. Only `getfreerequest` (`StreamFile_AllocRequest`, 0x3dfcd8) reads or writes it.
    pub const REQUEST_SERIAL: u32 = 0x0051_9c18;
    /// The header (`STREAMHEADERtag`, `SF_FIXED`).
    pub const HEADER_SIZE: u32 = 0x180;
    /// A request record (`STREAMREQUESTtag`, `RQ_SIZE`).
    pub const REQUEST_SIZE: u32 = 0x124;
    /// A filter (`FILTERSTRUCTtag`, `SFC_ENTRY_SIZE`).
    pub const FILTER_SIZE: u32 = 0xc;
    /// A tap (`TAPSTRUCTtag`).
    pub const TAP_SIZE: u32 = 0x10;
    /// `STREAM_HEADER_ID`: the header's id word, the bytes "STRM" (`SF_SIGNATURE`,
    /// `STREAM_SIGNATURE`).
    pub const HEADER_ID: u32 = 0x4d52_5453;
    /// The bytes of a name (`fname[255]` and the pad byte after it; `MEM_clear(fname, 0x100)`).
    pub const NAME_SIZE: usize = 0x100;
    /// The name bytes `STREAM_queuefile` copies (`strncpy(node->fname, name, 0xff)`,
    /// `REQ_NAME_BYTES`).
    pub const NAME_COPY: u32 = 0xff;
    /// The fewest data bytes `STREAM_create` accepts after [`super::overhead`].
    pub const MIN_DATA: i32 = 0x1800;
    /// The fewest requests `STREAM_create` accepts.
    pub const MIN_REQUESTS: i32 = 2;
    /// The most requests `STREAM_create` accepts (the id's slot is its low byte).
    pub const MAX_REQUESTS: i32 = 0x100;
    /// The most filters `STREAM_create` accepts (at least 1).
    pub const MAX_FILTERS: i32 = 0x10;
    /// `prioritylow` after `STREAM_create`.
    pub const PRIORITY_LOW: i32 = 150;
    /// `priorityhigh` after `STREAM_create`.
    pub const PRIORITY_HIGH: i32 = 50;
}

/// The chunk headers in the ring (`STREAMCHUNKHDR`, 8 bytes). They stay guest data: these are
/// the values the old code reads and writes there.
pub mod chunk {
    /// The header's size.
    pub const HEADER_SIZE: u32 = 8;
    /// `type` -1: a wrap marker, the data goes on at `bufferstart` (`CHUNK_WRAP`).
    pub const WRAP: u32 = 0xffff_ffff;
    /// `type` -2: released, or no tap took it (`SF_CHUNK_RELEASED`).
    pub const RELEASED: u32 = 0xffff_fffe;
    /// `size`: the low 24 bits are the size once `parsechunks` tagged it (`CHUNK_SIZE_MASK`).
    pub const SIZE_MASK: u32 = 0x00ff_ffff;
    /// `size`: the top byte is the tap number once tagged (`CHUNK_TAG_MASK`; `tapnum << 24`).
    pub const TAP_MASK: u32 = 0xff00_0000;
    /// The shift of the tap number in `size`.
    pub const TAP_SHIFT: u32 = 24;
}

// --- The block layout. ------------------------------------------------------------------------

/// `int STREAM_overhead(int requests, int filters, int taps)` (0x3e06b0): the bookkeeping bytes
/// of a stream file, `requests * 0x124 + filters * 0xc + 0x180 + taps * 0x10 + 0x40` (the 0x40
/// covers the ring's alignment), on 32-bit words that wrap.
pub fn overhead(requests: u32, filters: u32, taps: u32) -> u32 {
    requests
        .wrapping_mul(addr::REQUEST_SIZE)
        .wrapping_add(filters.wrapping_mul(addr::FILTER_SIZE))
        .wrapping_add(addr::HEADER_SIZE)
        .wrapping_add(taps.wrapping_mul(addr::TAP_SIZE))
        .wrapping_add(0x40)
}

/// `readblocksize` for `avail` data bytes (`size - STREAM_overhead(..)`, signed): 0x800 below
/// 0x4000, then 0x1000, 0x2000, 0x4000 up to 0x20000, else 0x8000 (`STREAM_create`).
pub fn read_block_size(avail: i32) -> i32 {
    if avail < 0x4000 {
        0x800
    } else if avail < 0x8000 {
        0x1000
    } else if avail < 0x1_0000 {
        0x2000
    } else if avail < 0x2_0000 {
        0x4000
    } else {
        0x8000
    }
}

/// Where `STREAM_create` put each part of a stream file in the caller's block: guest addresses,
/// on 32-bit words that wrap, as the old code computed them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The header: the block itself (`mem`).
    pub header: u32,
    /// `request`: the request array, right after the header (`mem + 0x180`).
    pub requests: u32,
    /// `filter`: the filter array, after the requests.
    pub filters: u32,
    /// `tap`: the tap array, after the filters. Tap `i`'s entry is a tap handle
    /// ([`Layout::tap`]).
    pub taps: u32,
    /// One past the tap array: the end of what this state replaced ([`Layout::span`]).
    pub arrays_end: u32,
    /// `actualbufferstart`: the ring, `(arrays_end & !0x3f) + 0x40`.
    pub ring: u32,
}

impl Layout {
    /// The layout of a stream file at `block` with these counts (`STREAM_create`'s pointer
    /// arithmetic).
    pub fn new(block: u32, requests: u32, filters: u32, taps: u32) -> Self {
        let req = block.wrapping_add(addr::HEADER_SIZE);
        let fil = req.wrapping_add(requests.wrapping_mul(addr::REQUEST_SIZE));
        let tap = fil.wrapping_add(filters.wrapping_mul(addr::FILTER_SIZE));
        let end = tap.wrapping_add(taps.wrapping_mul(addr::TAP_SIZE));
        Self {
            header: block,
            requests: req,
            filters: fil,
            taps: tap,
            arrays_end: end,
            ring: (end & !0x3f).wrapping_add(0x40),
        }
    }

    /// The guest address of tap `index`'s entry (`&tap[index]`, 0-based; tap number
    /// `index + 1`): its tap handle.
    pub fn tap(&self, index: usize) -> u32 {
        self.taps
            .wrapping_add((index as u32).wrapping_mul(addr::TAP_SIZE))
    }

    /// The guest address of request `index`'s old record (`&request[index]`).
    pub fn request(&self, index: usize) -> u32 {
        self.requests
            .wrapping_add((index as u32).wrapping_mul(addr::REQUEST_SIZE))
    }

    /// The guest address of filter `index`'s old entry (`&filter[index]`).
    pub fn filter(&self, index: usize) -> u32 {
        self.filters
            .wrapping_add((index as u32).wrapping_mul(addr::FILTER_SIZE))
    }

    /// The bytes this state replaced, the header and the three arrays (not the alignment gap,
    /// not the ring), as `(address, length)`.
    pub fn span(&self) -> (u32, u32) {
        (self.header, self.arrays_end.wrapping_sub(self.header))
    }
}

/// The guest address of tap `index`'s entry (0-based) of the stream file at `header` with
/// `requests` requests and `filters` filters: the tap handle callers keep for it.
pub fn tap_addr(header: u32, requests: u32, filters: u32, index: usize) -> u32 {
    Layout::new(header, requests, filters, 0).tap(index)
}

// --- Names. -----------------------------------------------------------------------------------

/// A NUL-terminated name of at most 0x100 bytes: the header's `fname[255]` with the pad byte
/// after it (`MEM_clear(fname, 0x100)` clears both; `strcpy` from a 255-byte request name can
/// write its NUL into the pad), or a request's `fname[255]` with its pad byte (never written by
/// the stream code; 0 here).
///
/// `Default` is all zeros (the cleared name). The EAFile layer takes names by guest pointer and
/// copies them (`EAFile_QueueOpen`: `strncpy(.., 0x100)`); hand it a copy lent below `sp`
/// (`ssx3_game_base::scratch::lend`, [`Name::store`]).
#[derive(Clone, PartialEq, Eq)]
pub struct Name(pub [u8; addr::NAME_SIZE]);

impl Default for Name {
    fn default() -> Self {
        Self([0; addr::NAME_SIZE])
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Name({:?})", String::from_utf8_lossy(self.c_str()))
    }
}

impl Name {
    /// `strncpy(dst, src, n)` from the guest string at `src` into a cleared name: the bytes up to
    /// the first NUL or `n` bytes (at most 0x100), the rest zero. A name of `n` bytes or more has
    /// no NUL inside the first `n` bytes, as with `strncpy`.
    pub fn strncpy(c: &mut Cpu, src: u32, n: u32) -> Self {
        let mut out = Self::default();
        let n = (n as usize).min(addr::NAME_SIZE);
        for (i, b) in out.0.iter_mut().enumerate().take(n) {
            let v = c.lbu(src.wrapping_add(i as u32)) as u8;
            if v == 0 {
                break;
            }
            *b = v;
        }
        out
    }

    /// The bytes before the first NUL (all of them when there is none): what `strcmp` and
    /// `strcpy` see.
    pub fn c_str(&self) -> &[u8] {
        let end = self.0.iter().position(|&b| b == 0).unwrap_or(self.0.len());
        &self.0[..end]
    }

    /// `strcpy(self, src)`: `src`'s string and its NUL over this name; the bytes after the NUL
    /// are kept, as `strcpy` keeps them. A 0x100-byte string has no room for its NUL and is cut
    /// (the old `strcpy` would have written it into `fhandle`).
    pub fn strcpy_from(&mut self, src: &Name) {
        let s = src.c_str();
        let n = s.len().min(addr::NAME_SIZE);
        self.0[..n].copy_from_slice(&s[..n]);
        if n < addr::NAME_SIZE {
            self.0[n] = 0;
        }
    }

    /// Store all 0x100 bytes at guest address `at` (a copy for a callee that takes a name by
    /// pointer).
    pub fn store(&self, c: &mut Cpu, at: u32) {
        for (i, &b) in self.0.iter().enumerate() {
            c.sb(at.wrapping_add(i as u32), u64::from(b));
        }
    }
}

// --- The records. -----------------------------------------------------------------------------

/// `STREAMSTATE` (`state`, header +0x38): 0 idle, 1 running, 2 stopped. `Other` keeps a word the
/// old code never stores, so a read gives back what was written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadState {
    /// 0 (`IDLE`): nothing queued or being read (`STREAM_create`, `startnextrequest` with no
    /// request left, `STREAM_kill` from stopped).
    #[default]
    Idle,
    /// 1 (`RUNNING`): a request is being read (`STREAM_queuefile` / `queuemem` from idle,
    /// `STREAM_release` from stopped).
    Running,
    /// 2 (`STOPPED`): no room in the ring for the next read (`restartstream`); the next
    /// `STREAM_release` restarts it.
    Stopped,
    /// Any other word.
    Other(u32),
}

impl ReadState {
    /// The state of the old word.
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::Idle,
            1 => Self::Running,
            2 => Self::Stopped,
            v => Self::Other(v),
        }
    }

    /// The old word (`STREAM_state`'s result).
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Idle => 0,
            Self::Running => 1,
            Self::Stopped => 2,
            Self::Other(v) => v,
        }
    }
}

/// `STREAMREQUESTSTATE` (`state`, request +4): 0 free, 1 pending, 2 executing, 3 completed,
/// 4 cancelled. `Other` keeps a word the old code never stores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RequestState {
    /// 0 (`FREE`): on the free list (`STREAM_create`, `freerequest`).
    #[default]
    Free,
    /// 1 (`PENDING`): queued, not started (`queuerequest`).
    Pending,
    /// 2 (`EXECUTING`): being read (`startnextrequest`).
    Executing,
    /// 3 (`COMPLETED`): all read (`readcallback`).
    Completed,
    /// 4 (`CANCELED`): cancelled (`STREAM_cancelrequest`, `STREAM_kill`).
    Cancelled,
    /// Any other word.
    Other(u32),
}

impl RequestState {
    /// The state of the old word.
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::Free,
            1 => Self::Pending,
            2 => Self::Executing,
            3 => Self::Completed,
            4 => Self::Cancelled,
            v => Self::Other(v),
        }
    }

    /// The old word (`STREAM_requeststate`'s result).
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Free => 0,
            Self::Pending => 1,
            Self::Executing => 2,
            Self::Completed => 3,
            Self::Cancelled => 4,
            Self::Other(v) => v,
        }
    }
}

/// `READTYPE` (`type`, request +0x10): where a request's data comes from. The old code only
/// stores 0 and 1 and only tests `== 1`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RequestKind {
    /// 0: a file, read through the EAFile layer from `parm` on (`STREAM_queuefile`).
    #[default]
    File,
    /// 1: a memory block of `parm` bytes at `address`, copied into the ring
    /// (`STREAM_queuemem`).
    Memory,
}

impl RequestKind {
    /// The old word.
    pub fn as_u32(self) -> u32 {
        match self {
            Self::File => 0,
            Self::Memory => 1,
        }
    }
}

/// One request (`STREAMREQUESTtag`, 0x124 bytes): one queued file range or memory block.
///
/// The old records' `prev` / `next` pointers are indices into [`StreamFile::requests`] (`None`
/// for the old 0), with the old list semantics exactly: the free list is singly linked through
/// `next` from [`StreamFile::free_req`]; the queue is doubly linked from
/// [`StreamFile::first_req`] to [`StreamFile::last_req`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamFileRequest {
    /// +0x000: `id`: the slot index in the low byte (`STREAM_create`), ORed with the serial
    /// (`getfreerequest`: `(u8)id | serial`). What `STREAM_queuefile` / `queuemem` return and
    /// `locaterequest1` compares as a whole word.
    pub id: u32,
    /// +0x004: `state`.
    pub state: RequestState,
    /// +0x008: `prev`: the request before it in the queue (`queuerequest`, `freerequest`).
    pub prev: Option<usize>,
    /// +0x00c: `next`: the request after it in the queue, or on the free list.
    pub next: Option<usize>,
    /// +0x010: `type`.
    pub kind: RequestKind,
    /// +0x014: `fname[255]` (and the pad byte +0x113): the file name, `strncpy(.., 0xff)` from
    /// the caller's string (`STREAM_queuefile`).
    pub fname: Name,
    /// +0x114: `address`: a memory request's next source byte (guest address; `restartstream`
    /// advances it by each copy).
    pub address: u32,
    /// +0x118: `parm`: a file request's start offset (to `foffset`), a memory request's length
    /// (compared signed with `foffset + avail` / `foffset + n`).
    pub parm: i32,
    /// +0x11c: `endchunkid`: the chunk type that ends the request (`parsechunks` compares the
    /// chunk's `type` word with it and pads that chunk to 64 bytes).
    pub end_chunk_id: u32,
    /// +0x120: `datastart`: `datatail` when the request started (`startnextrequest`); compared
    /// unsigned (`inbetween`) by `restartstream` and `STREAM_taprequestid`.
    pub data_start: u32,
}

/// One filter (`FILTERSTRUCTtag`, 0xc bytes): chunks whose `type & mask == value` go to tap
/// `tapnum` (`filterchunk`, first match wins; no match is -2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// +0x0: `mask` (`STREAM_create` 0).
    pub mask: u32,
    /// +0x4: `value` (`STREAM_create` 0).
    pub value: u32,
    /// +0x8: `tapnum`: the tap number (1-based), or -1 / -2 (no tap: the chunk is marked
    /// released); `STREAM_create` 1.
    pub tapnum: i32,
}

impl Filter {
    /// The filter `STREAM_create` installs: everything to tap 1.
    pub const CREATED: Filter = Filter {
        mask: 0,
        value: 0,
        tapnum: 1,
    };
}

/// One tap (`TAPSTRUCTtag`, 0x10 bytes): one consumer of the stream file. Its handle is the
/// guest address of its old entry ([`StreamFile::tap_addr`]); the old `stream` word (+0x0, the
/// header) is the file the tap belongs to ([`StreamFiles::taps`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tap {
    /// +0x4: `tapnum`: its index + 1 (`STREAM_tapnum`'s result; the top byte `parsechunks` puts
    /// in a chunk's `size` for this tap, `STREAM_get` compares it shifted by 24).
    pub tapnum: i32,
    /// +0x8: `gettable`: the bytes of tagged chunks this tap has not taken yet (`parsechunks`
    /// adds, `STREAM_get` subtracts; tested `> 0` signed and `== 0`).
    pub gettable: i32,
    /// +0xc: `getptr`: the tap's next chunk (a ring address; `parsechunks` sets it when
    /// `gettable` was 0, `STREAM_get` walks it on). Not written by `STREAM_create` (the old word
    /// was whatever the block held; 0 here); only read while `gettable > 0`.
    pub getptr: u32,
}

/// One stream file (`STREAMHEADERtag`, 0x180 bytes, at the start of the caller's block) with its
/// arrays.
///
/// `Default` is an all-zero header with no arrays; [`StreamFile::new`] is the header
/// `STREAM_create` leaves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamFile {
    /// The caller's block (`mem` of `STREAM_create`): the old header's guest address, the key of
    /// [`StreamFiles::files`], the user data of the EAFile requests. The block stays the
    /// caller's; its header and arrays are owned by this state in guard builds
    /// ([`guard_moved_ranges`]).
    pub block: u32,
    /// +0x000: `id` == 'STRM' ([`addr::HEADER_ID`]): `STREAM_create` stores it, `STREAM_destroy`
    /// clears it (then [`StreamFiles::remove`] drops the file); `validatehandle` tests it.
    pub id_ok: bool,
    /// +0x014 / +0x018: `request` / `requests`: the request records (`requests` is `len()`,
    /// compared signed with the id's slot by `locaterequest1`).
    pub requests: Vec<StreamFileRequest>,
    /// +0x01c / +0x020: `filter` / `filters` (`filters` is `len()`).
    pub filters: Vec<Filter>,
    /// +0x024 / +0x028: `tap` / `taps` (`taps` is `len()`). `taps[i]` is tap number `i + 1`.
    pub taps: Vec<Tap>,
    /// +0x02c: `actualbufferstart`: the ring's start (64-byte aligned past the arrays,
    /// [`Layout::ring`]).
    pub actual_buffer_start: u32,
    /// +0x030: `bufferstart`: where the data goes on after a wrap marker; `restartstream` moves
    /// it below `actualbufferstart` to keep the 64-byte phase of the data it compacts. Compared
    /// unsigned (as a whole register) by `STREAM_release`.
    pub buffer_start: u32,
    /// +0x034: `bufferend`: the end of the block (`mem + size`).
    pub buffer_end: u32,
    /// +0x038: `state` (`volatile int`).
    pub state: ReadState,
    /// +0x03c: `prioritylow` (150): the read priority while the buffer is above the greedy
    /// level (`STREAM_setpriority`'s first value; `STREAM_queuefile` / `STREAM_release` pick it
    /// when `greedystate` is 0). Passed to EAFile as a word.
    pub priority_low: i32,
    /// +0x040: `priorityhigh` (50): the read priority below the greedy level, and of the
    /// callbacks' reads (`readcallback` restarts at `priorityhigh - 1`). Passed as a word.
    pub priority_high: i32,
    /// +0x044: `greedylevel`: the buffered bytes below which the file reads greedily (compared
    /// signed with `bufferusage`).
    pub greedy_level: i32,
    /// +0x048: `greedystate`: nonzero while greedy. `parsechunks` stores 0, `decbufferusage` 1,
    /// `STREAM_setgreedystate` the caller's word as it is; tested `== 0` / `!= 0`.
    pub greedy_state: u32,
    /// +0x04c: `bufferusage`: the bytes of tagged chunks not yet released (`parsechunks` adds,
    /// `decbufferusage` subtracts; `STREAM_bufferusage`'s result).
    pub buffer_usage: i32,
    /// +0x050: `datastart`: the oldest chunk still in use (ring address; `restartstream` skips
    /// the wrap and released chunks there).
    pub data_start: u32,
    /// +0x054: `datatail`: the first chunk `parsechunks` has not handed out yet.
    pub data_tail: u32,
    /// +0x058: `dataend`: the end of the bytes read (`readcallback` adds each read).
    pub data_end: u32,
    /// +0x05c: `firstreq`: the head of the queue (oldest request still holding data).
    pub first_req: Option<usize>,
    /// +0x060: `curreq`: the request being read (`startnextrequest` moves it on; `freerequest`
    /// moves it to a neighbour).
    pub cur_req: Option<usize>,
    /// +0x064: `lastreq`: the tail of the queue.
    pub last_req: Option<usize>,
    /// +0x068: `freereq`: the head of the free list (`getfreerequest` pops, `freerequest`
    /// pushes).
    pub free_req: Option<usize>,
    /// +0x06c: `fname[255]` and the pad byte +0x16b: the name of the open (or opening) file
    /// (`startnextrequest` copies the request's; `closecallback` opens it). Hand it to
    /// `EAFile_QueueOpen` as a lent copy ([`Name::store`]).
    pub fname: Name,
    /// +0x16c: `fhandle`: the open EAFile handle, 0 for none (`opencallback` stores
    /// `EAFile_ReleaseRequest`'s result).
    pub fhandle: u32,
    /// +0x170: `foffset`: the file offset of the next read (or the bytes of a memory request
    /// copied so far); compared signed with the request's `parm`.
    pub foffset: i32,
    /// +0x174: `fop`: the pending EAFile request id (open, close or read).
    pub fop: u32,
    /// +0x178: `readsize`: the bytes of the read in flight (compared signed with what a file
    /// read returned: a short read ends the request).
    pub read_size: i32,
    /// +0x17c: `readblocksize`: the bytes of one file read and the room a read needs
    /// ([`read_block_size`]); compared signed with the room.
    pub read_block_size: i32,
    /// The ring's bytes (`actual_buffer_start .. buffer_end`) when this state owns them
    /// ([`super::ring::own`]): the guest bytes there are then unused. `None`: the ring is guest
    /// memory (files whose consumers still read chunks through guest pointers).
    pub ring: Option<Vec<u8>>,
}

impl StreamFile {
    /// The stream file `STREAM_create` leaves in `block` (`size` bytes) with these counts: the
    /// arrays at their old addresses ([`Layout`]), the ring from [`Layout::ring`] to
    /// `block + size` with `datastart = datatail = dataend = bufferstart = actualbufferstart`,
    /// priorities 150 / 50, the name cleared, request `i` with id `i` and state free chained
    /// `0 -> 1 -> .. -> n-1` on the free list, every filter [`Filter::CREATED`], tap `i` with
    /// number `i + 1` and nothing gettable.
    ///
    /// The argument checks of `STREAM_create` (the counts, [`addr::MIN_DATA`]) are the caller's.
    pub fn new(block: u32, size: u32, requests: usize, filters: usize, taps: usize) -> Self {
        let lay = Layout::new(block, requests as u32, filters as u32, taps as u32);
        let avail = size.wrapping_sub(overhead(requests as u32, filters as u32, taps as u32));
        let requests = (0..requests)
            .map(|i| StreamFileRequest {
                id: i as u32,
                next: (i + 1 < requests).then_some(i + 1),
                ..StreamFileRequest::default()
            })
            .collect::<Vec<_>>();
        let free_req = (!requests.is_empty()).then_some(0);
        Self {
            block,
            id_ok: true,
            requests,
            filters: vec![Filter::CREATED; filters],
            taps: (0..taps)
                .map(|i| Tap {
                    tapnum: i as i32 + 1,
                    ..Tap::default()
                })
                .collect(),
            actual_buffer_start: lay.ring,
            buffer_start: lay.ring,
            buffer_end: block.wrapping_add(size),
            state: ReadState::Idle,
            priority_low: addr::PRIORITY_LOW,
            priority_high: addr::PRIORITY_HIGH,
            greedy_level: 0,
            greedy_state: 0,
            buffer_usage: 0,
            data_start: lay.ring,
            data_tail: lay.ring,
            data_end: lay.ring,
            first_req: None,
            cur_req: None,
            last_req: None,
            free_req,
            fname: Name::default(),
            fhandle: 0,
            foffset: 0,
            fop: 0,
            read_size: 0,
            read_block_size: read_block_size(avail as i32),
            ring: None,
        }
    }

    /// The old layout of this file's block.
    pub fn layout(&self) -> Layout {
        Layout::new(
            self.block,
            self.requests.len() as u32,
            self.filters.len() as u32,
            self.taps.len() as u32,
        )
    }

    /// Tap `index`'s handle (0-based; `&tap[index]`): `STREAM_create` returns `tap_addr(0)`,
    /// `STREAM_taphandle(handle, k)` returns `tap_addr(k - 1)`.
    pub fn tap_addr(&self, index: usize) -> u32 {
        self.layout().tap(index)
    }

    /// The guest bytes this state replaced for this file ([`Layout::span`]).
    pub fn span(&self) -> (u32, u32) {
        self.layout().span()
    }
}

// --- The machine's stream files. --------------------------------------------------------------

/// The open stream files, their tap handles and the request-id serial.
///
/// It lives in `c.state::<StreamFiles>()` ([`files`]). Borrow it briefly: never hold the borrow
/// across a call that can reach game code or another `STREAM_*` entry point (the EAFile calls
/// and their callbacks, `restartstream` calling `readcallback` for a memory request, memcpy into
/// the ring is fine); copy what you need out, make the call, borrow again.
#[derive(Default)]
pub struct StreamFiles {
    /// The stream files by header address ([`StreamFile::block`]).
    pub files: BTreeMap<u32, StreamFile>,
    /// Every tap handle of the files in [`StreamFiles::files`] (the guest address of its old
    /// entry) and its file: `(header address, tap index)`. Kept in step by
    /// [`StreamFiles::insert`] / [`StreamFiles::remove`]; do not edit it directly.
    pub taps: BTreeMap<u32, (u32, usize)>,
    /// `stream_requestidcounter` ([`addr::REQUEST_SERIAL`]): the last request serial handed out
    /// (a multiple of 0x100, 0 only before the first). Adopted from guest RAM by [`files`];
    /// step it with [`StreamFiles::next_serial`].
    pub serial: u32,
    /// The owned rings ([`StreamFile::ring`]) by start address: `start -> (end, header)`. Kept in
    /// step by [`super::ring::own`] and [`StreamFiles::remove`].
    pub rings: BTreeMap<u32, (u32, u32)>,
    /// Whether [`StreamFiles::serial`] holds the adopted guest value.
    adopted: bool,
}

impl StreamFiles {
    /// The stream file whose header is at `header`.
    pub fn file(&self, header: u32) -> Option<&StreamFile> {
        self.files.get(&header)
    }

    /// The stream file whose header is at `header`, mutably.
    pub fn file_mut(&mut self, header: u32) -> Option<&mut StreamFile> {
        self.files.get_mut(&header)
    }

    /// The file and tap of a tap handle: `(header address, tap index)`, `None` for an address
    /// that is no tap of an open file.
    pub fn tap(&self, handle: u32) -> Option<(u32, usize)> {
        self.taps.get(&handle).copied()
    }

    /// `validatehandle` (0x3dfbd0): `(header address, tap index)` of a tap handle whose file
    /// still has its id ([`StreamFile::id_ok`]); `None` (the old 1) otherwise, also for 0. The
    /// caller tests the whole 64-bit register for 0 where the old code did.
    pub fn validate(&self, handle: u32) -> Option<(u32, usize)> {
        let (header, tap) = self.tap(handle)?;
        self.file(header)
            .filter(|f| f.id_ok && tap < f.taps.len())
            .map(|_| (header, tap))
    }

    /// Store a new stream file (`STREAM_create`) and its tap handles. Every file whose block
    /// (`block .. bufferend`) shares bytes with the new one's is dropped first, with its taps:
    /// the new header overwrote it in the old layout.
    pub fn insert(&mut self, file: StreamFile) {
        let (lo, hi) = (file.block, file.buffer_end);
        let stale: Vec<u32> = self
            .files
            .values()
            .filter(|f| f.block < hi && lo < f.buffer_end)
            .map(|f| f.block)
            .collect();
        for header in stale {
            self.remove(header);
        }
        for i in 0..file.taps.len() {
            self.taps.insert(file.tap_addr(i), (file.block, i));
        }
        self.files.insert(file.block, file);
    }

    /// Drop the stream file at `header` and its tap handles (`STREAM_destroy`, after it cleared
    /// the id): its handles no longer validate, as the cleared id made them.
    pub fn remove(&mut self, header: u32) -> Option<StreamFile> {
        let file = self.files.remove(&header)?;
        if self
            .rings
            .get(&file.actual_buffer_start)
            .is_some_and(|&(_, h)| h == header)
        {
            self.rings.remove(&file.actual_buffer_start);
        }
        for i in 0..file.taps.len() {
            let at = file.tap_addr(i);
            if self.taps.get(&at).is_some_and(|&(h, _)| h == header) {
                self.taps.remove(&at);
            }
        }
        Some(file)
    }

    /// `getfreerequest`'s serial step: `serial += 0x100`, back to 0x100 when that wraps to 0;
    /// returns the new serial (ORed above the request's slot byte).
    pub fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(0x100);
        if self.serial == 0 {
            self.serial = 0x100;
        }
        self.serial
    }
}

/// The machine's [`StreamFiles`]. The first call adopts the request-id serial from guest RAM
/// ([`addr::REQUEST_SERIAL`]) and, in guard builds, owns that word: from then on it lives only
/// here.
pub fn files(c: &mut Cpu) -> &mut StreamFiles {
    if !c.state::<StreamFiles>().adopted {
        let serial = c.lw(addr::REQUEST_SERIAL) as u32;
        if ssx3_ee_rt::guard::ENABLED {
            c.bus.guard.own(addr::REQUEST_SERIAL, 4, true);
        }
        let s = c.state::<StreamFiles>();
        s.serial = serial;
        s.adopted = true;
    }
    c.state::<StreamFiles>()
}

/// Own the guest bytes of the header and arrays of the stream file at `header` ([`Layout::span`];
/// not the ring) in guard builds (`ssx3_ee_rt::guard`): a raw access to one of them is a stale
/// read or a lost write. Called by `STREAM_create` after it stored the file. Nothing for a file
/// that is not open.
pub fn guard_moved_ranges(c: &mut Cpu, header: u32) {
    guard_span(c, header, true);
}

/// Release what [`guard_moved_ranges`] owned (`STREAM_destroy`, before it drops the file).
pub fn guard_release(c: &mut Cpu, header: u32) {
    guard_span(c, header, false);
}

fn guard_span(c: &mut Cpu, header: u32, on: bool) {
    if !ssx3_ee_rt::guard::ENABLED {
        return;
    }
    let span = files(c).file(header).map(StreamFile::span);
    if let Some((at, len)) = span {
        c.bus.guard.own(at, len, on);
    }
}

/* The old offset constants and the fields they name. `s` is the `StreamFiles` (`files(c)`), `f.`
   a `StreamFile` (`s.file(header)`), `rq.` a `StreamFileRequest` (`f.requests[i]`), `fl.` a
   `Filter` (`f.filters[i]`), `t.` a `Tap` (`f.taps[i]`). A header "address" is `f.block`, a tap
   handle `f.tap_addr(i)` (`s.validate(handle)` gives both), a request "address" its index `i`.

   STREAMHEADERtag (C++ name: ealib.rs | ea_stream_file.rs | misc_3 | misc_6 | misc_7 | misc_8 |
   misc_11 | misc_12)
     0x000 id               SF_MAGIC, SF_SIGNATURE (ealib); STREAM_SIGNATURE (ea_stream_file)
                            f.id_ok (rw(sf) == 'STRM'  ==  f.id_ok; ww(sf, 0) == f.id_ok = false)
     0x004 mutex            SF_MUTEX (ealib, misc_3, misc_6, misc_11); SFPC_MUTEX, SFR_MUTEX,
                            SNR_MUTEX (misc_8); STREAM_MUTEX (misc_12)
                            gone: no EAMutex_Init / Lock / Unlock / Destroy for stream files
     0x014 request          SF_REQS (ealib)                    f.requests (base: Layout::requests)
     0x018 requests         SF_NREQ (ealib)                    f.requests.len()
     0x01c filter           SF_SUBS (ealib, "sub-channels"); SFC_ENTRIES (misc_7)    f.filters
     0x020 filters          SF_NSUB (ealib); SFC_COUNT (misc_7)                      f.filters.len()
     0x024 tap              SF_BUFS (ealib, "buffer table"); SFPC_TALLIES (misc_8)   f.taps
                            (the entry address SF_BUFS + 16*i == f.tap_addr(i))
     0x028 taps             SF_NBUF (ealib)                    f.taps.len()
     0x02c actualbufferstart   SF_RING_START (ealib)           f.actual_buffer_start
     0x030 bufferstart      SF_RING_CUR (ealib); SF_RING (misc_3); SF_BUFFER_START (misc_6)
                            f.buffer_start
     0x034 bufferend        SF_RING_END (ealib); SF_BUFFER_END (misc_6)    f.buffer_end
     0x038 state            SF_STATE (ealib); SF_MODE, SF_MODE_STREAMING = 1 (misc_6, decbufferusage);
                            SF_READ_STATE, SF_STALLED = 2 (misc_6, STREAM_release); SNR_READ_STATE
                            (misc_8); SF_READ_STATE (misc_11); SFILE_HEADER_READ_STATE (misc_12)
                            f.state (ReadState::Running / Stopped; as_u32() for the word)
     0x03c prioritylow      SF_PRIORITY (ealib, misc_11); SF_READ_SIZE (misc_6, misnamed)
                            f.priority_low
     0x040 priorityhigh     SF_PRIORITY2 (ealib); STREAM_PRIORITY (ea_stream_file); SF_PRIORITY
                            (misc_6); SF_READ_SIZE_LOW (misc_6, misnamed); SFR_FIELD_40 (misc_8);
                            SF_URGENT_PRIORITY (misc_11)       f.priority_high
     0x044 greedylevel      SF_LOW_WATER (ealib, misc_6); SFPC_LOW_WATER (misc_8)    f.greedy_level
     0x048 greedystate      SF_STARVED (ealib); SF_NEEDS_REFILL, SF_LOW_WATER_HIT (misc_6);
                            SFPC_NEEDS_REFILL (misc_8); SF_URGENT (misc_11)          f.greedy_state
     0x04c bufferusage      SF_BUFFERED (ealib, misc_6); SFPC_PARSED (misc_8)        f.buffer_usage
     0x050 datastart        SF_RD (ealib, "read cursor")       f.data_start
     0x054 datatail         SF_PEND (ealib); SFPC_CURSOR, SNR_CURSOR (misc_8)        f.data_tail
     0x058 dataend          SF_WR (ealib); SFPC_FILL, SFR_FILL, SNR_FILL (misc_8)    f.data_end
     0x05c firstreq         SF_REQ_HEAD (ealib); STREAM_HEAD (misc_12)               f.first_req
     0x060 curreq           SF_REQ_TAIL, SF_SOURCE (ealib, misnamed); SFPC_HEADER, SFR_HEADER,
                            SNR_REQUEST (misc_8); STREAM_CURRENT (misc_12)           f.cur_req
     0x064 lastreq          SF_REQ_CANCEL (ealib, misnamed); STREAM_TAIL (misc_12)   f.last_req
     0x068 freereq          SF_REQS_SAVED (ealib, misnamed); STREAM_FREE (misc_12)   f.free_req
     0x06c fname[255]       SF_NAME (ealib); SNR_NAME (misc_8) f.fname (call_mem_zero(sf + SF_NAME,
                            0x100) == f.fname = Name::default(); the pointer handed to
                            EAFile_QueueOpen: a lent copy, Name::store)
     0x16c fhandle          SF_FILE (ealib); STREAM_FILE (ea_stream_file); SNR_FILE (misc_8)
                            f.fhandle
     0x170 foffset          SF_OFFSET (ealib); SFR_BYTES_READ, SNR_LEFT (misc_8)     f.foffset
     0x174 fop              SF_REQUEST (ealib); STREAM_REQUEST (ea_stream_file); SF_HANDLE
                            (misc_6); SFR_REQUEST, SNR_FILE_REQUEST (misc_8)         f.fop
     0x178 readsize         SF_CHUNK (ealib); SFR_REQUEST_LEN (misc_8)               f.read_size
     0x17c readblocksize    SF_MIN_READ (ealib)                f.read_block_size
     0x180 (size)           SF_FIXED (ealib)                   addr::HEADER_SIZE
     STREAM_CalcMemSize / calc_mem_size (ealib)                overhead(r, f, t)
     the ring / table address arithmetic of StreamFile_Create  Layout::new(block, r, f, t)
     the min_read ladder of StreamFile_Create                  read_block_size(avail)

   STREAMREQUESTtag (0x124)
     0x000 id               RQ_ID (ealib); REQ_ID (misc_11); "tag word" (misc_12)    rq.id
     0x004 state            RQ_STATE (ealib); SFPC_HDR_STATE, SFPC_STATE_CLOSING = 4, SFR_HDR_STATE,
                            SFR_STATE_DONE = 3, SFR_STATE_CLOSING = 4, SNR_REQ_STATE (misc_8);
                            REQUEST_STATE (misc_12)            rq.state (RequestState)
     0x008 prev             REQUEST_PREV (misc_12)             rq.prev
     0x00c next             RQ_NEXT (ealib); SNR_REQ_NEXT (misc_8); REQUEST_NEXT (misc_12)
                            rq.next
     0x010 type             RQ_KIND (ealib); SFR_HDR_SOURCE, SNR_REQ_KIND (misc_8); REQ_KIND
                            (misc_11)                          rq.kind (== 1: RequestKind::Memory)
     0x014 fname[255]       SNR_REQ_NAME (misc_8); REQ_NAME, REQ_NAME_BYTES = 0xff (misc_11)
                            rq.fname (gcall(STRNCPY, [req + REQ_NAME, name, 0xff]) ==
                            rq.fname = Name::strncpy(c, name, 0xff))
     0x114 address          RQ_SRC (ealib)                     rq.address
     0x118 parm             RQ_LEN (ealib); SFR_HDR_SIZE, SNR_REQ_SIZE (misc_8); REQ_OFFSET
                            (misc_11)                          rq.parm
     0x11c endchunkid       RQ_TERM (ealib); SFPC_HDR_END_ID (misc_8); REQ_SIZE (misc_11,
                            misnamed)                          rq.end_chunk_id
     0x120 datastart        RQ_END (ealib, misnamed); SNR_REQ_START (misc_8)         rq.data_start
     0x124 (size)           RQ_SIZE (ealib)                    addr::REQUEST_SIZE
     REQUEST_SERIAL 0x519c18 (misc_12)                         s.serial (s.next_serial())
     StreamFile_LookupRequest's index test against SF_NREQ     (id & 0xff) as i32 >=
                                                               f.requests.len() as i32

   FILTERSTRUCTtag (0xc)
     0x0 mask               entry + 0 (ealib "filter"); entry + 0 (misc_7)           fl.mask
     0x4 value              entry + 4 (ealib "param"); SFC_ENTRY_VALUE (misc_7)      fl.value
     0x8 tapnum             entry + 8 (ealib "limit"); SFC_ENTRY_RESULT (misc_7)     fl.tapnum
     0xc (size)             SFC_ENTRY_SIZE (misc_7); 0xc (ealib)   addr::FILTER_SIZE

   TAPSTRUCTtag (0x10); the entry address is the handle
     0x0 stream             entry + 0 (ealib); the word StreamFile_Validate reads
                            (ValidStream::stream)              s.tap(handle).0 / s.validate(handle)
     0x4 tapnum             entry + 4 (ealib "id"); CH_TAG (misc_3)                  t.tapnum
     0x8 gettable           entry + 8 (ealib); CH_QUEUED (misc_3); SFPC_TALLY_BYTES (misc_8);
                            SFILE_HANDLE_CHANNEL_BYTES (misc_12)                     t.gettable
     0xc getptr             entry + 0xc (ealib); CH_NEXT (misc_3); SFPC_TALLY_FIRST (misc_8)
                            t.getptr
     0x10 (size)            `<< 4` (ealib)                     addr::TAP_SIZE
     StreamFile_GetChannel's table + (index << 4) - 0x10       f.tap_addr(index - 1)
     ValidStream::channel                                      the handle; its tap index is
                                                               s.validate(handle).1

   Not this state (ring data, stays guest):
     CHUNK_WRAP, CHUNK_TAG_SIZE, CHUNK_SIZE_MASK, CHUNK_TAG_MASK (misc_3); SF_CHUNK_STATUS,
     SF_CHUNK_BYTES, SF_CHUNK_RELEASED (misc_6); SFPC_CHUNK_BYTES (misc_8); the 0xffff_ffff /
     0xffff_fffe words of ealib                                chunk::WRAP / RELEASED / SIZE_MASK /
                                                               TAP_MASK / TAP_SHIFT, read and
                                                               written in the ring as before
   Not offsets (call targets, loop heads, poll limits):
     STREAM_VALIDATE .. STREAM_ON_OPEN, EA_FILE_* (ealib); SFPC_ENTRY / SFPC_HEAD / SFPC_END,
     SNR_ON_OPEN / SNR_ON_CLOSE, STREAM_FILE_* , EA_FILE_* (misc_8); CHUNK_LOOP_HEAD (misc_3);
     STRNCPY (misc_11); STREAM_FILE_ISSUE_READ, EA_FILE_RELEASE_REQUEST (ea_stream_file);
     DESTROY_POLLS (ealib)
*/

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: u32 = 0x0010_0000;

    #[test]
    fn overhead_and_layout_follow_stream_create() {
        // 8 requests, 2 filters, 2 taps: STREAM_overhead's formula.
        assert_eq!(overhead(8, 2, 2), 8 * 292 + 2 * 12 + 0x180 + 2 * 16 + 0x40);
        let lay = Layout::new(BLOCK, 8, 2, 2);
        assert_eq!(lay.header, BLOCK);
        assert_eq!(lay.requests, BLOCK + 0x180);
        assert_eq!(lay.filters, BLOCK + 0x180 + 8 * 0x124);
        assert_eq!(lay.taps, lay.filters + 2 * 0xc);
        assert_eq!(lay.arrays_end, lay.taps + 2 * 0x10);
        // The ring: the arrays end at +0xad8, down to +0xac0, then 0x40 further.
        assert_eq!(lay.arrays_end, BLOCK + 0xad8);
        assert_eq!(lay.ring, BLOCK + 0xb00);
        assert_eq!(lay.ring & 0x3f, 0);
        // An end already on a 64-byte boundary still moves a whole 0x40 on.
        let even = Layout::new(0x0020_0000, 2, 1, 1);
        assert_eq!(
            even.arrays_end,
            0x0020_0000 + 0x180 + 2 * 0x124 + 0xc + 0x10
        );
        let aligned = Layout::new(0x0020_001c, 2, 1, 1);
        assert_eq!(aligned.arrays_end & 0x3f, 0);
        assert_eq!(aligned.ring, aligned.arrays_end + 0x40);
        // The ring never starts past what the overhead allowed for.
        for (r, f, t) in [(2, 1, 1), (8, 2, 2), (0x100, 0x10, 0x10), (3, 5, 4)] {
            for block in [BLOCK, BLOCK + 4, BLOCK + 0x3c, BLOCK + 0x24] {
                let lay = Layout::new(block, r, f, t);
                assert!(lay.ring - block <= overhead(r, f, t));
                assert!(lay.ring > lay.arrays_end);
            }
        }
        // Entries.
        assert_eq!(lay.tap(0), lay.taps);
        assert_eq!(lay.tap(1), lay.taps + 0x10);
        assert_eq!(lay.request(3), lay.requests + 3 * 0x124);
        assert_eq!(lay.filter(1), lay.filters + 0xc);
        assert_eq!(tap_addr(BLOCK, 8, 2, 1), lay.tap(1));
        assert_eq!(lay.span(), (BLOCK, 0xad8));
        // Wrapping words, as the old code computed them.
        let top = Layout::new(0xffff_ff00, 2, 1, 1);
        assert_eq!(top.requests, 0x80);
    }

    #[test]
    fn read_block_size_ladder() {
        for (avail, size) in [
            (i32::MIN, 0x800),
            (0x1800, 0x800),
            (0x3fff, 0x800),
            (0x4000, 0x1000),
            (0x7fff, 0x1000),
            (0x8000, 0x2000),
            (0xffff, 0x2000),
            (0x1_0000, 0x4000),
            (0x1_ffff, 0x4000),
            (0x2_0000, 0x8000),
            (i32::MAX, 0x8000),
        ] {
            assert_eq!(read_block_size(avail), size, "avail {avail:#x}");
        }
    }

    #[test]
    fn new_is_the_created_header() {
        let size = 0x2_0000;
        let f = StreamFile::new(BLOCK, size, 4, 3, 2);
        let lay = Layout::new(BLOCK, 4, 3, 2);
        assert!(f.id_ok);
        assert_eq!(f.layout(), lay);
        assert_eq!(f.actual_buffer_start, lay.ring);
        assert_eq!(f.buffer_start, lay.ring);
        assert_eq!(f.buffer_end, BLOCK + size);
        assert_eq!(
            (f.data_start, f.data_tail, f.data_end),
            (lay.ring, lay.ring, lay.ring)
        );
        assert_eq!((f.priority_low, f.priority_high), (150, 50));
        assert_eq!(f.state, ReadState::Idle);
        assert_eq!((f.first_req, f.cur_req, f.last_req), (None, None, None));
        assert_eq!(f.free_req, Some(0));
        // avail = 0x20000 - overhead(4, 3, 2) is below 0x20000: 0x4000.
        assert_eq!(f.read_block_size, 0x4000);
        // The free list 0 -> 1 -> 2 -> 3.
        let ids: Vec<u32> = f.requests.iter().map(|r| r.id).collect();
        assert_eq!(ids, [0, 1, 2, 3]);
        let nexts: Vec<Option<usize>> = f.requests.iter().map(|r| r.next).collect();
        assert_eq!(nexts, [Some(1), Some(2), Some(3), None]);
        assert!(f.requests.iter().all(|r| r.state == RequestState::Free));
        assert!(f.filters.iter().all(|&fl| fl == Filter::CREATED));
        let taps: Vec<(i32, i32)> = f.taps.iter().map(|t| (t.tapnum, t.gettable)).collect();
        assert_eq!(taps, [(1, 0), (2, 0)]);
        assert_eq!(f.tap_addr(0), lay.taps);
        assert_eq!(f.tap_addr(1), lay.taps + 0x10);
        assert_eq!(f.fname, Name::default());
    }

    #[test]
    fn states_round_trip_their_words() {
        for v in [0, 1, 2, 3, 7, u32::MAX] {
            assert_eq!(ReadState::from_u32(v).as_u32(), v);
        }
        assert_eq!(ReadState::from_u32(2), ReadState::Stopped);
        for v in [0, 1, 2, 3, 4, 5, u32::MAX] {
            assert_eq!(RequestState::from_u32(v).as_u32(), v);
        }
        assert_eq!(RequestState::from_u32(4), RequestState::Cancelled);
        assert_eq!(RequestKind::Memory.as_u32(), 1);
        assert_eq!(RequestKind::default().as_u32(), 0);
    }

    #[test]
    fn tap_map_follows_insert_and_remove() {
        let mut s = StreamFiles::default();
        let a = StreamFile::new(BLOCK, 0x1_0000, 4, 2, 2);
        let b = StreamFile::new(0x0020_0000, 0x8000, 2, 1, 1);
        let (a_t0, a_t1, b_t0) = (a.tap_addr(0), a.tap_addr(1), b.tap_addr(0));
        s.insert(a);
        s.insert(b);
        assert_eq!(s.tap(a_t0), Some((BLOCK, 0)));
        assert_eq!(s.tap(a_t1), Some((BLOCK, 1)));
        assert_eq!(s.tap(b_t0), Some((0x0020_0000, 0)));
        assert_eq!(s.validate(a_t1), Some((BLOCK, 1)));
        // The block itself and a non-tap address are no handles.
        assert_eq!(s.validate(BLOCK), None);
        assert_eq!(s.validate(0), None);
        assert_eq!(s.validate(a_t1 + 4), None);
        // A cleared id: the handles stop validating.
        s.file_mut(BLOCK).expect("open").id_ok = false;
        assert_eq!(s.validate(a_t0), None);
        assert_eq!(s.tap(a_t0), Some((BLOCK, 0)));
        // Remove drops the file and its handles only.
        assert!(s.remove(BLOCK).is_some());
        assert!(s.remove(BLOCK).is_none());
        assert_eq!(s.tap(a_t0), None);
        assert_eq!(s.tap(a_t1), None);
        assert_eq!(s.validate(b_t0), Some((0x0020_0000, 0)));
        // A new file over b's block replaces it and its handles.
        let c = StreamFile::new(0x0020_0000 + 0x40, 0x8000, 3, 2, 2);
        let c_t1 = c.tap_addr(1);
        s.insert(c);
        assert!(s.file(0x0020_0000).is_none());
        assert_eq!(s.tap(b_t0), None);
        assert_eq!(s.validate(c_t1), Some((0x0020_0040, 1)));
        assert_eq!(s.files.len(), 1);
        assert_eq!(s.taps.len(), 2);
    }

    #[test]
    fn the_serial_is_adopted_once() {
        let mut c = Cpu::detached();
        c.sw(addr::REQUEST_SERIAL, 0x0001_2300);
        assert_eq!(files(&mut c).serial, 0x0001_2300);
        // From then on the guest word is not read again (guard builds own it now: the fixture
        // releases it before writing).
        c.bus.guard.own(addr::REQUEST_SERIAL, 4, false);
        c.sw(addr::REQUEST_SERIAL, 0x0004_5600);
        assert_eq!(files(&mut c).serial, 0x0001_2300);
        assert_eq!(files(&mut c).next_serial(), 0x0001_2400);
        assert_eq!(files(&mut c).serial, 0x0001_2400);
        // The wrap skips 0.
        let mut s = StreamFiles {
            serial: 0xffff_ff00,
            ..StreamFiles::default()
        };
        assert_eq!(s.next_serial(), 0x100);
        assert_eq!(s.next_serial(), 0x200);
        // Guard builds own the header and arrays; elsewhere this does nothing.
        let f = StreamFile::new(BLOCK, 0x8000, 2, 1, 1);
        files(&mut c).insert(f);
        guard_moved_ranges(&mut c, BLOCK);
        guard_release(&mut c, BLOCK);
    }

    #[test]
    fn names_copy_like_strncpy_and_strcpy() {
        let mut c = Cpu::detached();
        let src = 0x0030_0000;
        for (i, &b) in b"stream.big\0junk".iter().enumerate() {
            c.sb(src + i as u32, u64::from(b));
        }
        let n = Name::strncpy(&mut c, src, addr::NAME_COPY);
        assert_eq!(n.c_str(), b"stream.big");
        assert!(n.0[10..].iter().all(|&b| b == 0));
        // `n` bytes and no NUL among them: no terminator.
        let cut = Name::strncpy(&mut c, src, 6);
        assert_eq!(cut.c_str(), b"stream");
        // strcpy keeps the bytes past the NUL.
        let mut dst = Name::default();
        dst.0[..15].copy_from_slice(b"aaaaaaaaaaaaaaa");
        dst.strcpy_from(&n);
        assert_eq!(dst.c_str(), b"stream.big");
        assert_eq!(&dst.0[11..15], b"aaaa");
        // A copy for a pointer-taking callee.
        let at = 0x0031_0000;
        dst.store(&mut c, at);
        let back = Name::strncpy(&mut c, at, 0x100);
        assert_eq!(back.c_str(), dst.c_str());
        assert_eq!(c.lbu(at + 12) as u8, b'a');
    }
}
