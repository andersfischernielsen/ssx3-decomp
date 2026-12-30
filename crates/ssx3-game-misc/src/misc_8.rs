//! `misc_8` (misc), native (cluster n32, list `list-n32-misc-misc-8`): EA RefPack
//! decompression, the stream chunk parser and read callbacks, and the pad actuator DMA paths.
//!
//! Stream files, pad slot tables and the debug flag stay in guest RAM at their real layouts,
//! through the named offsets below. Calls into code that is still register-level (the chunk
//! classifier, the EA mutex, the file queue, `EAFile_ReleaseRequest`, `StreamFile_IssueRead`,
//! the SIF/DMA layer, `scePrintf` and the same-unit stream functions) stay `gcall`s by address,
//! so the call logs match the old bodies'.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an
//! event due). `StreamFile_ParseChunks` keeps its loop-head resume state in the typed
//! [`SfpcState`] (the generated wrapper routes non-entry pcs to the generated twin). The one
//! guest stack buffer is the 16-byte `sceSifDmaData` structure that `libpad_SendActDma` lends
//! to `sceSifSetDma` in the old frame size (`0x150`). Kernel services: none. No function is
//! held out of `TYPED`.

#[cfg(test)]
const STREAM_FILE_PARSE_CHUNKS: u32 = 0x003d_fed0;
#[cfg(test)]
const EA_MUTEX_LOCK: u32 = 0x003e_5700;
#[cfg(test)]
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;
use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

#[cfg(test)]
const STREAM_FILE_ISSUE_READ: u32 = 0x003e_03d0;
#[cfg(test)]
const STREAM_FILE_START_NEXT_REQUEST: u32 = 0x003e_0270;
#[cfg(test)]
const EA_FILE_RELEASE_REQUEST: u32 = 0x003d_d310;
#[cfg(test)]
const EA_FILE_QUEUE_OPEN: u32 = 0x003d_d4e8;
#[cfg(test)]
const EA_FILE_QUEUE_CLOSE: u32 = 0x003d_d5a0;
const EA_FILE_SET_REQUEST_CALLBACK: u32 = 0x003d_cf70;
#[cfg(test)]
const STR_CMP: u32 = 0x0041_65a8;
#[cfg(test)]
const STR_CPY: u32 = 0x0041_66f4;
/// The SIF/DMA layer and the libpad helpers.
#[cfg(test)]
const SCE_SIF_DMA_STAT: u32 = 0x0042_4140;
#[cfg(test)]
const SCE_SIF_SET_DMA: u32 = 0x0042_4160;
#[cfg(test)]
const SYNC_DCACHE: u32 = 0x0042_4698;
const SCE_PRINTF: u32 = 0x0042_5c60;
#[cfg(test)]
const LIBPAD_GET_DMA_BUFFER: u32 = 0x003f_f9a8;
#[cfg(test)]
const LIBPAD_SEND_ACT_DMA: u32 = 0x003f_f390;

// --- Helpers. ---------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rd8(c: &mut Cpu, a: u32) -> u8 {
    c.lbu(a) as u8
}

fn wr8(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

// --- RefPack_Decode (0x003b49d0). -------------------------------------------------------------

const RP_HEADER_FOUR: u32 = 0x8000;
const RP_HEADER_PACKED: u32 = 0x100;

/// Literal copies: 2-byte, 3-byte, 4-byte, long and end forms.
const RP_LIT_2: u32 = 0x003b_4ac0;
const RP_MATCH_2: u32 = 0x003b_4b00;
const RP_LIT_3: u32 = 0x003b_4b58;
const RP_MATCH_3: u32 = 0x003b_4b98;
const RP_LIT_4: u32 = 0x003b_4bf8;
const RP_MATCH_4: u32 = 0x003b_4c48;
const RP_LIT_LONG: u32 = 0x003b_4c90;
const RP_LIT_END: u32 = 0x003b_4cd0;
/// Main control-loop back-edge heads (`long literal` / other commands).
const RP_LOOP_LONG: u32 = 0x003b_4a88;
const RP_LOOP_OTHER: u32 = 0x003b_4a8c;

/// Copy `count` bytes from `src` to `dst`, byte by byte (the match copies may overlap and must
/// stay forward), checking for events at the old loop head after every non-final byte.
fn refpack_copy_bytes(
    c: &mut Cpu,
    mut src: u32,
    mut dst: u32,
    count: u32,
    head: u32,
) -> (u32, u32) {
    let mut left = count;
    while left != 0 {
        let b = rd8(c, src);
        src = src.wrapping_add(1);
        wr8(c, dst, b);
        dst = dst.wrapping_add(1);
        left -= 1;
        if left != 0 && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    (src, dst)
}

/// `int RefPack_Decode(u8* dst, const u8* src, int* consumed)` (0x3b49d0): EA RefPack (QFS)
/// decompression. The header gives the unpacked size (3 or 4 big-endian bytes, after an
/// optional packed-size field when flag 0x100 is set); then control bytes: `0xxxxxxx` (2-byte
/// form: 0-3 literals, a 3-10 byte match up to 1 KiB back), `10xxxxxx` (3-byte form: 4-67
/// bytes up to 16 KiB back), `110xxxxx` (4-byte form: 5-1028 bytes up to 128 KiB back),
/// `111xxxxx` below 0xfc (4-112 literals), and 0xfc-0xff (0-3 literals, end). Returns the
/// unpacked size (0 for a null `src`) and stores the bytes read to `*consumed` if given.
pub fn refpack_decode(c: &mut Cpu, dst: u32, src: u32, consumed: u32) -> u32 {
    let mut out = dst;
    let mut p = src;
    let mut size = 0u32;
    if src != 0 {
        let h0 = rd8(c, src) as u32;
        let h1 = rd8(c, src.wrapping_add(1)) as u32;
        let flags = h0.wrapping_shl(8).wrapping_add(h1);
        let four = (flags & RP_HEADER_FOUR) != 0;
        let packed = (flags & RP_HEADER_PACKED) != 0;
        if four {
            p = if packed {
                src.wrapping_add(6)
            } else {
                src.wrapping_add(2)
            };
            let mut s = 0u32;
            for _ in 0..4 {
                s = s.wrapping_shl(8) | rd8(c, p) as u32;
                p = p.wrapping_add(1);
            }
            size = s;
        } else {
            p = if packed {
                src.wrapping_add(5)
            } else {
                src.wrapping_add(2)
            };
            let mut s = 0u32;
            for _ in 0..3 {
                s = s.wrapping_shl(8) | rd8(c, p) as u32;
                p = p.wrapping_add(1);
            }
            size = s;
        }

        let mut ctl = rd8(c, p) as u32;
        p = p.wrapping_add(1);
        loop {
            if (ctl & 0x80) == 0 {
                // 0ooccrrr oooooooo: r literals, then c+3 bytes from o+1 back.
                let second = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let lit = ctl & 3;
                if lit != 0 {
                    let (np, no) = refpack_copy_bytes(c, p, out, lit, RP_LIT_2);
                    p = np;
                    out = no;
                }
                let offset = ((ctl & 0x60) << 3) | second;
                let len = ((ctl & 0x1c) >> 2) + 3;
                let ref_at = out.wrapping_sub(1).wrapping_sub(offset);
                let (_, no) = refpack_copy_bytes(c, ref_at, out, len, RP_MATCH_2);
                out = no;
                ctl = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, RP_LOOP_OTHER);
                }
            } else if (ctl & 0x40) == 0 {
                // 10cccccc rroooooo oooooooo: r literals, c+4 bytes.
                let second = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let third = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let lit = second >> 6;
                if lit != 0 {
                    let (np, no) = refpack_copy_bytes(c, p, out, lit, RP_LIT_3);
                    p = np;
                    out = no;
                }
                let offset = ((second & 0x3f) << 8) | third;
                let len = (ctl & 0x3f) + 4;
                let ref_at = out.wrapping_sub(1).wrapping_sub(offset);
                let (_, no) = refpack_copy_bytes(c, ref_at, out, len, RP_MATCH_3);
                out = no;
                ctl = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, RP_LOOP_OTHER);
                }
            } else if (ctl & 0x20) == 0 {
                // 110occrr oooooooo oooooooo cccccccc: r literals, then the long match.
                let second = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let third = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let fourth = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                let lit = ctl & 3;
                if lit != 0 {
                    let (np, no) = refpack_copy_bytes(c, p, out, lit, RP_LIT_4);
                    p = np;
                    out = no;
                }
                let high = ((ctl & 0x10) >> 4) << 16;
                let offset = high | (second << 8) | third;
                let len = ((ctl & 0x0c) << 6) + fourth + 5;
                let ref_at = out.wrapping_sub(1).wrapping_sub(offset);
                let (_, no) = refpack_copy_bytes(c, ref_at, out, len, RP_MATCH_4);
                out = no;
                ctl = rd8(c, p) as u32;
                p = p.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, RP_LOOP_OTHER);
                }
            } else {
                // 111rrrrr: (r+1)*4 literals, or the end code (0xfc-0xff).
                let run = ((ctl & 0x1f) << 2) + 4;
                if run <= 0x70 {
                    let (np, no) = refpack_copy_bytes(c, p, out, run, RP_LIT_LONG);
                    p = np;
                    out = no;
                    if event_due(c) {
                        deliver_event_here(c, RP_LOOP_LONG);
                    }
                    ctl = rd8(c, p) as u32;
                    p = p.wrapping_add(1);
                    continue;
                }
                let lit = ctl & 3;
                if lit != 0 {
                    let (np, _) = refpack_copy_bytes(c, p, out, lit, RP_LIT_END);
                    p = np;
                }
                break;
            }
        }
    }
    let used = p.wrapping_sub(src);
    if consumed != 0 {
        wr32(c, consumed, used);
    }
    size
}

fn a_refpack_decode(c: &mut Cpu) {
    adapt(c, e_refpack_decode)
}

fn e_refpack_decode(c: &mut Cpu, a: &Args) -> Done {
    let dst = a.w(0);
    let src = a.w(1);
    let consumed = a.w(2);
    Ok(Out::word(refpack_decode(c, dst, src, consumed)))
}

// --- StreamFile_ParseChunks (0x003dfed0). -----------------------------------------------------

const SFPC_ENTRY: u32 = 0x003d_fed0;
/// The loop head the trampoline re-enters at after an unwind (0x3dff08).
const SFPC_HEAD: u32 = 0x003d_ff08;
const SFPC_END: u32 = 0x003e_00d8;

/// StreamFile fields: its mutex (+4), the per-class chunk tallies (+0x24, 16-byte entries
/// `{.., .., bytes +8, first chunk +0xc}` for class 1..), the low-water mark (+0x44), the
/// "needs refill" flag (+0x48), the parsed byte count (+0x4c), the parse cursor (+0x54), the
/// fill cursor (+0x58) and the stream header (+0x60).
const SFPC_MUTEX: u32 = 0x4;
const SFPC_TALLIES: u32 = 0x24;
const SFPC_LOW_WATER: u32 = 0x44;
const SFPC_NEEDS_REFILL: u32 = 0x48;
const SFPC_PARSED: u32 = 0x4c;
const SFPC_CURSOR: u32 = 0x54;
const SFPC_FILL: u32 = 0x58;
const SFPC_HEADER: u32 = 0x60;

/// Header fields: the stream state (+4; 4 = shutting down) and the id of the end-of-stream
/// chunk (+0x11c).
const SFPC_HDR_STATE: u32 = 0x4;
const SFPC_HDR_END_ID: u32 = 0x11c;
const SFPC_STATE_CLOSING: u32 = 4;

/// Chunk header: `{id, bytes | class << 24}`.
const SFPC_CHUNK_BYTES: u32 = 0x4;
/// Tally entry fields.
const SFPC_TALLY_BYTES: u32 = 0x8;
const SFPC_TALLY_FIRST: u32 = 0xc;

/// Resumable state for the one event back-edge head (`SFPC_HEAD`). The old body kept these in
/// registers/spills; the typed loop keeps them here across an event unwind.
#[derive(Default, Clone, Copy)]
struct SfpcState {
    this: u32,
    header: u32,
    chunk: u32,
    len: u32,
    cursor: u32,
    chunk_type: u32,
}

/// Pad `len` so that `cursor + len` ends 64-byte aligned (`s7 = -64`).
fn sfpc_align64(len: u32, cursor: u32) -> u32 {
    let low = cursor & 0x3f;
    let padded = len.wrapping_add(low).wrapping_add(0x3f) & 0xffff_ffc0;
    padded.wrapping_sub(low)
}

/// `void StreamFile_OnRead` and `StreamFile_StartNextRequest` callbacks.
const SNR_ON_OPEN: u32 = 0x003e_00d8;
const SNR_ON_CLOSE: u32 = 0x003e_0118;

/// One complete chunk at the `SFPC_HEAD` entry. Returns `Some(v)` to finish with `v`, `None` to
/// reload the fill/cursor at the loop top.
fn sfpc_process_chunk(
    c: &mut Cpu,
    this: u32,
    header: u32,
    chunk: u32,
    mut len: u32,
    cursor: u32,
    chunk_type: u32,
) -> R<Option<u32>> {
    let end_id = rd32(c, header.wrapping_add(SFPC_HDR_END_ID));
    if chunk_type == end_id {
        len = sfpc_align64(len, cursor);
    }
    let _ = crate::misc_7::call_stream_file_classify_chunk(c, this, chunk)?;
    let tap_full = c.g[V0][0];
    let tap_negative = (tap_full as i64) < 0;
    let tap = tap_full as u32;
    if tap_negative {
        // Unknown chunk: mark it dead and skip it (under the mutex, unless shutting down).
        let mutex = this.wrapping_add(SFPC_MUTEX);
        ssx3_game_sys::ea_mutex::call_lock(c, mutex)?;
        let state = rd32(c, header.wrapping_add(SFPC_HDR_STATE));
        let busy = (state ^ SFPC_STATE_CLOSING) == 0;
        if !busy {
            wr32(c, chunk, 0xffff_fffe);
            let cursor = rd32(c, this.wrapping_add(SFPC_CURSOR)).wrapping_add(len);
            wr32(c, this.wrapping_add(SFPC_CURSOR), cursor);
        }
        ssx3_game_sys::ea_mutex::call_unlock(c, mutex)?;
        if !busy {
            let ctype = rd32(c, chunk);
            let end_id = rd32(c, header.wrapping_add(SFPC_HDR_END_ID));
            if ctype != end_id {
                Ok(None)
            } else {
                Ok(Some(1))
            }
        } else if rd32(c, chunk) == rd32(c, header.wrapping_add(SFPC_HDR_END_ID)) {
            Ok(Some(0))
        } else {
            let cursor = rd32(c, this.wrapping_add(SFPC_CURSOR));
            let newlen = sfpc_align64(len, cursor);
            wr32(
                c,
                chunk.wrapping_add(SFPC_CHUNK_BYTES),
                (tap << 24) | newlen,
            );
            Ok(Some(0))
        }
    } else {
        // Known chunk: tag it with its class, tally it and advance the cursors.
        wr32(c, chunk.wrapping_add(SFPC_CHUNK_BYTES), len | (tap << 24));
        let mutex = this.wrapping_add(SFPC_MUTEX);
        ssx3_game_sys::ea_mutex::call_lock(c, mutex)?;
        let state = rd32(c, header.wrapping_add(SFPC_HDR_STATE));
        let busy = (state ^ SFPC_STATE_CLOSING) == 0;
        if !busy {
            let tallies = rd32(c, this.wrapping_add(SFPC_TALLIES));
            let tally = tallies.wrapping_add(tap.wrapping_shl(4)).wrapping_sub(0x10);
            let bytes = rd32(c, tally.wrapping_add(SFPC_TALLY_BYTES)).wrapping_add(len);
            wr32(c, tally.wrapping_add(SFPC_TALLY_BYTES), bytes);
            if bytes == len {
                wr32(c, tally.wrapping_add(SFPC_TALLY_FIRST), chunk);
            }
            let parsed = rd32(c, this.wrapping_add(SFPC_PARSED));
            let cursor_now = rd32(c, this.wrapping_add(SFPC_CURSOR));
            let low = rd32(c, this.wrapping_add(SFPC_LOW_WATER));
            let new_parsed = parsed.wrapping_add(len);
            let new_cursor = cursor_now.wrapping_add(len);
            wr32(c, this.wrapping_add(SFPC_PARSED), new_parsed);
            let was_below = (sx(parsed) as i64) < (sx(low) as i64);
            wr32(c, this.wrapping_add(SFPC_CURSOR), new_cursor);
            if was_below {
                let still_below = (sx(new_parsed) as i64) < (sx(low) as i64);
                if !still_below {
                    wr32(c, this.wrapping_add(SFPC_NEEDS_REFILL), 0);
                }
            }
        }
        ssx3_game_sys::ea_mutex::call_unlock(c, mutex)?;
        if !busy {
            let ctype = rd32(c, chunk);
            let end_id = rd32(c, header.wrapping_add(SFPC_HDR_END_ID));
            if ctype != end_id {
                Ok(None)
            } else {
                Ok(Some(1))
            }
        } else if rd32(c, chunk) == rd32(c, header.wrapping_add(SFPC_HDR_END_ID)) {
            Ok(Some(0))
        } else {
            let cursor_now = rd32(c, this.wrapping_add(SFPC_CURSOR));
            let newlen = sfpc_align64(len, cursor_now);
            wr32(
                c,
                chunk.wrapping_add(SFPC_CHUNK_BYTES),
                (tap << 24) | newlen,
            );
            Ok(Some(0))
        }
    }
}

/// `int StreamFile_ParseChunks(StreamFile* self)` (0x3dfed0): walks the chunks between the parse
/// cursor and the fill cursor. Each complete chunk is classified; under the stream's mutex (and
/// unless the stream is shutting down) an unknown chunk is marked dead (id -2), a known one is
/// tagged with its class (`bytes | class << 24`), added to its class tally and to the parsed
/// byte count (clearing the "needs refill" flag when that crosses the low-water mark), and the
/// cursor moves past it. The end-of-stream chunk (or one whose length already carries a class
/// tag) is padded to 64-byte alignment and ends the walk with 1; a shutdown or an incomplete
/// chunk ends it with 0. Dispatcher-shaped: resumes at [`SFPC_HEAD`]. `stream` (the incoming
/// `self`) counts only at the entry; a resume takes its own from the saved state.
pub fn stream_file_parse_chunks(c: &mut Cpu, stream: u32) -> R<Option<u32>> {
    let entry = c.pc;
    let this;
    let header;
    let mut resume = None;
    match entry {
        SFPC_ENTRY => {
            this = stream;
            header = rd32(c, this.wrapping_add(SFPC_HEADER));
        }
        SFPC_HEAD => {
            let st = *c.state::<SfpcState>();
            this = st.this;
            header = st.header;
            resume = Some(st);
        }
        pc => {
            c.jump_out(pc, SFPC_ENTRY, SFPC_END);
            return Ok(None);
        }
    }
    if let Some(st) = resume
        && let Some(v) =
            sfpc_process_chunk(c, this, header, st.chunk, st.len, st.cursor, st.chunk_type)?
    {
        return Ok(Some(v));
    }
    loop {
        let fill = rd32(c, this.wrapping_add(SFPC_FILL));
        let cursor = rd32(c, this.wrapping_add(SFPC_CURSOR));
        let chunk = cursor;
        let diff = sx(fill.wrapping_sub(cursor)) as i64;
        if diff < 8 {
            return Ok(Some(0));
        }
        let mut len = rd32(c, chunk.wrapping_add(SFPC_CHUNK_BYTES));
        let mut chunk_cursor = cursor;
        if (len & 0xff00_0000) != 0 {
            len = 8;
            wr32(c, chunk.wrapping_add(SFPC_CHUNK_BYTES), 8);
            let end_id = rd32(c, header.wrapping_add(SFPC_HDR_END_ID));
            wr32(c, chunk, end_id);
            chunk_cursor = rd32(c, this.wrapping_add(SFPC_CURSOR));
        }
        let fill_now = rd32(c, this.wrapping_add(SFPC_FILL));
        let end = sx(chunk_cursor.wrapping_add(len));
        if sx(fill_now) < end {
            return Ok(Some(0));
        }
        let chunk_type = rd32(c, chunk);
        let st = SfpcState {
            this,
            header,
            chunk,
            len,
            cursor: chunk_cursor,
            chunk_type,
        };
        if event_due(c) {
            *c.state::<SfpcState>() = st;
            if back_edge_unwinds(c, SFPC_HEAD) {
                return Err(Unwound);
            }
        }
        if let Some(v) = sfpc_process_chunk(c, this, header, chunk, len, chunk_cursor, chunk_type)?
        {
            return Ok(Some(v));
        }
    }
}

fn a_stream_file_parse_chunks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stream = arg(c, 0);
    if let Ok(Some(v)) = stream_file_parse_chunks(c, stream) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- StreamFile_OnRead (0x003e0170). ----------------------------------------------------------

/// StreamFile fields: its mutex (+4), the priority/read-ahead word (+0x40), the fill cursor
/// (+0x58), the stream header (+0x60), the bytes read so far (+0x170), the EAFile request
/// (+0x174) and the requested length (+0x178).
const SFR_MUTEX: u32 = 0x4;
const SFR_FIELD_40: u32 = 0x40;
const SFR_FILL: u32 = 0x58;
const SFR_HEADER: u32 = 0x60;
const SFR_BYTES_READ: u32 = 0x170;
const SFR_REQUEST: u32 = 0x174;
const SFR_REQUEST_LEN: u32 = 0x178;

/// Header fields: the stream state (+4; 3 = done, 4 = closing), the source kind (+0x10;
/// 1 = memory, no EAFile request) and the total size (+0x118).
const SFR_HDR_STATE: u32 = 0x4;
const SFR_HDR_SOURCE: u32 = 0x10;
const SFR_HDR_SIZE: u32 = 0x118;
const SFR_STATE_DONE: u32 = 3;
const SFR_STATE_CLOSING: u32 = 4;

/// `void StreamFile_OnRead(int, int, StreamFile* file)` (0x3e0170): the read-completion
/// callback. Counts the bytes that arrived (the requested length for a memory source, else what
/// `EAFile_ReleaseRequest` reports), advances the fill cursor and parses the new chunks. When
/// the stream is closing, finished (end of the source, a short read) or an end chunk was
/// parsed, marks it done (state 3, under the mutex, unless closing) and starts the next request;
/// otherwise issues the next read.
pub fn stream_file_on_read(c: &mut Cpu, file: u32) -> R<()> {
    let header = rd32(c, file.wrapping_add(SFR_HEADER));
    let source = rd32(c, header.wrapping_add(SFR_HDR_SOURCE));
    let (finished, arrived, bytes_read);
    if source == 1 {
        let len = rd32(c, file.wrapping_add(SFR_REQUEST_LEN));
        let read = rd32(c, file.wrapping_add(SFR_BYTES_READ));
        let size = rd32(c, header.wrapping_add(SFR_HDR_SIZE));
        let total = sx(read.wrapping_add(len));
        let below_end = (total as i64) < (sx(size) as i64);
        finished = !below_end;
        arrived = len;
        bytes_read = read;
    } else {
        let request = rd32(c, file.wrapping_add(SFR_REQUEST));
        let released_low = ssx3_game_sys::eafile::call_adapt_release_request(c, request)?;
        let released_full = c.g[V0][0];
        let len = rd32(c, file.wrapping_add(SFR_REQUEST_LEN));
        finished = (released_full as i64) < (sx(len) as i64);
        arrived = released_low;
        bytes_read = rd32(c, file.wrapping_add(SFR_BYTES_READ));
    }
    let fill = rd32(c, file.wrapping_add(SFR_FILL));
    let new_read = bytes_read.wrapping_add(arrived);
    let new_fill = fill.wrapping_add(arrived);
    wr32(c, file.wrapping_add(SFR_BYTES_READ), new_read);
    wr32(c, file.wrapping_add(SFR_FILL), new_fill);
    let _ = call_stream_file_parse_chunks(c, file)?;
    let parsed = c.g[V0][0];
    let closing = rd32(c, header.wrapping_add(SFR_HDR_STATE)) == SFR_STATE_CLOSING;
    if closing {
        let priority = rd32(c, file.wrapping_add(SFR_FIELD_40));
        call_stream_file_start_next_request(c, file, priority)?;
        return Ok(());
    }
    if !finished && parsed == 0 {
        let priority = rd32(c, file.wrapping_add(SFR_FIELD_40));
        ssx3_game_sys::ealib::call_adapt_issue_read(c, file, priority.wrapping_sub(1))?;
        return Ok(());
    }
    let mutex = file.wrapping_add(SFR_MUTEX);
    ssx3_game_sys::ea_mutex::call_lock(c, mutex)?;
    if rd32(c, header.wrapping_add(SFR_HDR_STATE)) != SFR_STATE_CLOSING {
        wr32(c, header.wrapping_add(SFR_HDR_STATE), SFR_STATE_DONE);
    }
    ssx3_game_sys::ea_mutex::call_unlock(c, mutex)?;
    let priority = rd32(c, file.wrapping_add(SFR_FIELD_40));
    call_stream_file_start_next_request(c, file, priority)?;
    Ok(())
}

fn a_stream_file_on_read(c: &mut Cpu) {
    adapt(c, e_stream_file_on_read)
}

fn e_stream_file_on_read(c: &mut Cpu, a: &Args) -> Done {
    let file = a.w(2);
    stream_file_on_read(c, file)?;
    Ok(Out::VOID)
}

// --- StreamFile_StartNextRequest (0x003e0270). ------------------------------------------------

/// StreamFile fields: its mutex (+4), the read state (+0x38), the parse / fill cursors
/// (+0x54 / +0x58), the current request (+0x60), the open file's name (+0x6c), its pending
/// close/open file request (+0x16c / +0x174) and the bytes left to read (+0x170).
const SNR_MUTEX: u32 = 0x4;
const SNR_READ_STATE: u32 = 0x38;
const SNR_CURSOR: u32 = 0x54;
const SNR_FILL: u32 = 0x58;
const SNR_REQUEST: u32 = 0x60;
const SNR_NAME: u32 = 0x6c;
const SNR_FILE: u32 = 0x16c;
const SNR_LEFT: u32 = 0x170;
const SNR_FILE_REQUEST: u32 = 0x174;

/// Request fields: state (+4; 1 = ready, 2 = started), next (+0xc), kind (+0x10; 1 =
/// in-memory), file name (+0x14), size (+0x118), the cursor at its start (+0x120).
const SNR_REQ_STATE: u32 = 0x4;
const SNR_REQ_NEXT: u32 = 0xc;
const SNR_REQ_KIND: u32 = 0x10;
const SNR_REQ_NAME: u32 = 0x14;
const SNR_REQ_SIZE: u32 = 0x118;
const SNR_REQ_START: u32 = 0x120;

/// `void StreamFile_StartNextRequest(StreamFile* self, int priority)` (0x3e0270): under the
/// stream's mutex, picks the request to stream (the current one if ready, else the next queued
/// one); with none, the stream goes idle (read state 0). Otherwise the request is marked started
/// at the parse cursor, the fill cursor is reset to it and, for an in-memory request or one on
/// the already open file, reading starts at once (`StreamFile_IssueRead`); a different file is
/// remembered by name and opened (or the old one closed first) through the file queue, with
/// `StreamFile_OnOpen` / `OnClose` as callbacks.
pub fn stream_file_start_next_request(c: &mut Cpu, this: u32, priority: u32) -> R<()> {
    let mutex = this.wrapping_add(SNR_MUTEX);
    ssx3_game_sys::ea_mutex::call_lock(c, mutex)?;
    let mut idle = true;
    let request = rd32(c, this.wrapping_add(SNR_REQUEST));
    if request != 0 {
        let state = rd32(c, request.wrapping_add(SNR_REQ_STATE));
        if state == 1 {
            idle = false;
        } else {
            let next = rd32(c, request.wrapping_add(SNR_REQ_NEXT));
            if next != 0 {
                wr32(c, this.wrapping_add(SNR_REQUEST), next);
                idle = false;
            }
        }
    }
    let mut job = 0u32;
    if idle {
        wr32(c, this.wrapping_add(SNR_READ_STATE), 0);
    } else {
        job = rd32(c, this.wrapping_add(SNR_REQUEST));
        let cursor = rd32(c, this.wrapping_add(SNR_CURSOR));
        wr32(c, job.wrapping_add(SNR_REQ_STATE), 2);
        wr32(c, job.wrapping_add(SNR_REQ_START), cursor);
    }
    ssx3_game_sys::ea_mutex::call_unlock(c, mutex)?;
    if idle {
        return Ok(());
    }
    let cursor = rd32(c, this.wrapping_add(SNR_CURSOR));
    wr32(c, this.wrapping_add(SNR_FILL), cursor);
    let kind = rd32(c, job.wrapping_add(SNR_REQ_KIND));
    let mut read_now = true;
    if kind != 1 {
        let size = rd32(c, job.wrapping_add(SNR_REQ_SIZE));
        let this_name = this.wrapping_add(SNR_NAME);
        let req_name = job.wrapping_add(SNR_REQ_NAME);
        wr32(c, this.wrapping_add(SNR_LEFT), size);
        let _ = ssx3_game_libc::mem::call_strcmp(c, req_name, this_name)?;
        let same = c.g[V0][0] == 0;
        if !same {
            read_now = false;
            ssx3_game_libc::mem::call_strcpy(c, this_name, req_name)?;
            let file = rd32(c, this.wrapping_add(SNR_FILE));
            let (queued_full, callback) = if file == 0 {
                let _ =
                    ssx3_game_sys::eafile::call_adapt_queue_open(c, this_name, 1, priority, this)?;
                (c.g[V0][0], SNR_ON_OPEN)
            } else {
                let _ = ssx3_game_sys::eafile::call_adapt_queue_close(c, file, priority, this)?;
                (c.g[V0][0], SNR_ON_CLOSE)
            };
            wr32(c, this.wrapping_add(SNR_FILE_REQUEST), queued_full as u32);
            if queued_full != 0 {
                let queued = queued_full as u32;
                gcall(c, EA_FILE_SET_REQUEST_CALLBACK, [queued, callback])?;
            }
        }
    } else {
        wr32(c, this.wrapping_add(SNR_LEFT), 0);
    }
    if read_now {
        ssx3_game_sys::ealib::call_adapt_issue_read(c, this, priority)?;
    }
    Ok(())
}

fn a_stream_file_start_next_request(c: &mut Cpu) {
    adapt(c, e_stream_file_start_next_request)
}

fn e_stream_file_start_next_request(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    let priority = a.w(1);
    stream_file_start_next_request(c, this, priority)?;
    Ok(Out::VOID)
}

// --- libpad_SendActDma (0x003ff390). ----------------------------------------------------------

/// libpad's per-port/slot state table (0x526250): 0x70 bytes per port, 0x1c per slot.
const PAD_SLOTS: u32 = 0x0052_6250;
const PAD_PORT_STRIDE: u32 = 0x70;
const PAD_SLOT_STRIDE: u32 = 0x1c;
/// Slot fields: actuator packet buffer (+4), IOP destination (+8), last DMA id (+0xc).
const PAD_ACT_BUF: u32 = 0x4;
const PAD_IOP_DEST: u32 = 0x8;
const PAD_DMA_ID: u32 = 0xc;
/// libpad's debug-print flag (0x4515cc) and the "busy" message (0x497888).
const PAD_DEBUG_BASE: u32 = 0x0045_0000;
const PAD_DEBUG_FLAG: u32 = 0x15cc;
const PAD_BUSY_MSG: u32 = 0x0049_7888;
/// The 16-byte `sceSifDmaData` record lent to `sceSifSetDma`.
const PAD_DMA_RECORD: u32 = 0x10;

/// `int libpad_SendActDma(int port, int slot)` (0x3ff390): send the slot's actuator (vibration)
/// packet to the IOP. If the previous DMA is still running (`sceSifDmaStat >= 0`) it gives up
/// (printing a message when libpad debugging is on) and returns 0; otherwise it bumps the packet
/// counter, writes back the buffer, DMAs 0x20 bytes into the IOP's double-buffered destination
/// and records the DMA id (returns 1; 0 and the message when `sceSifSetDma` fails).
pub fn libpad_send_act_dma(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    let slot_entry = PAD_SLOTS
        .wrapping_add(port.wrapping_mul(PAD_PORT_STRIDE))
        .wrapping_add(slot.wrapping_mul(PAD_SLOT_STRIDE));
    let act = rd32(c, slot_entry.wrapping_add(PAD_ACT_BUF));
    let dma_id = rd32(c, slot_entry.wrapping_add(PAD_DMA_ID));
    let mut busy = false;
    if dma_id != 0 {
        let _ = ssx3_game_sys::sif::call_sce_sif_dma_stat_a(c, dma_id)?;
        let stat = c.g[V0][0];
        busy = (stat as i64) >= 0;
    }
    if !busy {
        let counter = rd32(c, act).wrapping_add(1);
        let dest_base = rd32(c, slot_entry.wrapping_add(PAD_IOP_DEST));
        let half = (counter & 1) << 5;
        let dest = dest_base.wrapping_add(half);
        let _buf_end = act.wrapping_add(0x1f);
        wr32(c, act, counter);
        ssx3_game_sys::kernel::call_dcache_guarded_a_424698(c)?;
        let (id_low, id_full) = lend(c, PAD_DMA_RECORD, |c, base| -> R<(u32, u64)> {
            wr32(c, base, act);
            wr32(c, base.wrapping_add(4), dest);
            wr32(c, base.wrapping_add(8), 0x20);
            wr32(c, base.wrapping_add(0xc), 0);
            let low = ssx3_game_sys::sif::call_sce_sif_set_dma_a(c, base, 1)?;
            Ok((low, c.g[V0][0]))
        })?;
        if id_full != 0 {
            wr32(c, slot_entry.wrapping_add(PAD_DMA_ID), id_low);
            return Ok(1);
        }
    }
    if rd32(c, PAD_DEBUG_BASE.wrapping_add(PAD_DEBUG_FLAG)) != 0 {
        gcall(c, SCE_PRINTF, [PAD_BUSY_MSG])?;
    }
    Ok(0)
}

fn a_libpad_send_act_dma(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let port = arg(c, 0);
    let slot = arg(c, 1);
    if let Ok(v) = libpad_send_act_dma(c, port, slot) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- scePadSetActDirect (0x00400190). ---------------------------------------------------------

/// Slot field: the pad's DMA receive buffer (two 0x80-byte halves; the current one has the
/// connection state byte at +0x72, 1 = stable).
const PAD_STATE_STABLE: u8 = 1;
const PAD_DMA_STATE: u32 = 0x72;
/// Actuator packet: command (+4) = 1, length (+8) = 6, the six motor bytes at +0xc.
const PAD_ACT_CMD: u32 = 0x4;
const PAD_ACT_LEN: u32 = 0x8;
const PAD_ACT_DATA: u32 = 0xc;
const PAD_ACT_BYTES: u32 = 6;

/// `int scePadSetActDirect(int port, int slot, const u8* data)` (0x400190): set the vibration
/// motors of a connected pad. Returns 0 unless the pad's state is "stable"; then copies the six
/// actuator bytes into the slot's actuator packet (command 1, length 6) and sends it
/// (`libpad_SendActDma`), returning 1 when that succeeded.
pub fn sce_pad_set_act_direct(c: &mut Cpu, port: u32, slot: u32, data: u32) -> R<u32> {
    let dma = crate::misc_5::call_libpad_get_dma_buffer(c, port, slot)?;
    if rd8(c, dma.wrapping_add(PAD_DMA_STATE)) != PAD_STATE_STABLE {
        return Ok(0);
    }
    let slot_entry = PAD_SLOTS
        .wrapping_add(port.wrapping_mul(PAD_PORT_STRIDE))
        .wrapping_add(slot.wrapping_mul(PAD_SLOT_STRIDE));
    let packet = rd32(c, slot_entry.wrapping_add(PAD_ACT_BUF));
    let dst = packet.wrapping_add(PAD_ACT_DATA);
    let mut i = 0u32;
    loop {
        let b = rd8(c, data.wrapping_add(i));
        wr8(c, dst.wrapping_add(i), b);
        i = i.wrapping_add(1);
        let more = (i as i64) < PAD_ACT_BYTES as i64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0040_01f0);
        }
    }
    wr32(c, packet.wrapping_add(PAD_ACT_CMD), 1);
    wr32(c, packet.wrapping_add(PAD_ACT_LEN), PAD_ACT_BYTES);
    let _ = call_libpad_send_act_dma(c, port, slot)?;
    let sent = c.g[V0][0];
    Ok(((sent ^ 1) == 0) as u32)
}

fn a_sce_pad_set_act_direct(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let port = arg(c, 0);
    let slot = arg(c, 1);
    let data = arg(c, 2);
    if let Ok(v) = sce_pad_set_act_direct(c, port, slot, data) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// StreamFile_StartNextRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_file_start_next_request(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e0270;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_file_start_next_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = x0;
        let priority = x1;
        if stream_file_start_next_request(c, this, priority).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libpad_SendActDma called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libpad_send_act_dma(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ff390;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_libpad_send_act_dma)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let port = x0;
        let slot = x1;
        if let Ok(v) = libpad_send_act_dma(c, port, slot) {
            set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_ParseChunks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_file_parse_chunks(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dfed0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_file_parse_chunks)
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
        let stream = x0;
        if let Ok(Some(v)) = stream_file_parse_chunks(c, stream) {
            set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_49d0, a_refpack_decode, "RefPack_Decode"),
    (
        0x003d_fed0,
        a_stream_file_parse_chunks,
        "StreamFile_ParseChunks",
    ),
    (0x003e_0170, a_stream_file_on_read, "StreamFile_OnRead"),
    (
        0x003e_0270,
        a_stream_file_start_next_request,
        "StreamFile_StartNextRequest",
    ),
    (0x003f_f390, a_libpad_send_act_dma, "libpad_SendActDma"),
    (0x0040_0190, a_sce_pad_set_act_direct, "scePadSetActDirect"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, S0, S1, S2, S6, S7, SP, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_8`).
    const GATE: u32 = DATA + 0x4980;
    const MAGIC: u32 = 0x5e32_0029;

    /// The private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    /// Config words used by the gated fakes (zeroed by `prepare`).
    const CFG_UNWIND: u32 = FIX + 0x10;
    const CFG_LOCK_MUTATE: u32 = FIX + 0x14;
    const CFG_RELEASED: u32 = FIX + 0x18;
    const CFG_PARSED: u32 = FIX + 0x1c;
    const CFG_OPEN: u32 = FIX + 0x20;
    const CFG_CLOSE: u32 = FIX + 0x24;
    const CFG_DMA_STAT: u32 = FIX + 0x28;
    const CFG_SET_DMA: u32 = FIX + 0x2c;
    const CFG_SEND: u32 = FIX + 0x30;
    const CFG_JOURNAL: u32 = FIX + 0x200;

    const ENTRY_REFPAK: u32 = 0x003b_49d0;
    const ENTRY_PARSE_CHUNKS: u32 = 0x003d_fed0;
    const ENTRY_ON_READ: u32 = 0x003e_0170;
    const ENTRY_START_NEXT: u32 = 0x003e_0270;
    const ENTRY_SEND_ACT_DMA: u32 = 0x003f_f390;
    const ENTRY_SET_ACT_DIRECT: u32 = 0x0040_0190;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn unwind_if_armed(c: &mut Cpu, target: u32) -> bool {
        if c.bus.read32(CFG_UNWIND) == target {
            c.g[V0][0] = sx(0);
            c.pc = 0xdead_0000;
            true
        } else {
            false
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_lock s14 OVERRIDE_003E5700 f_003e5700__generated |c| {
            if unwind_if_armed(c, EA_MUTEX_LOCK) { return; }
            let mutate = c.bus.read32(CFG_LOCK_MUTATE);
            if mutate != 0 { c.bus.write32(mutate, 4); }
            answer(c, 0);
        };
        fake_unlock s14 OVERRIDE_003E5760 f_003e5760__generated |c| {
            if unwind_if_armed(c, EA_MUTEX_UNLOCK) { return; }
            answer(c, 0);
        };
        fake_release_request s14 OVERRIDE_003DD310 f_003dd310__generated |c| {
            if unwind_if_armed(c, EA_FILE_RELEASE_REQUEST) { return; }
            let v = c.bus.read32(CFG_RELEASED);
            answer(c, v);
        };
        fake_parse_chunks s14 OVERRIDE_003DFED0 f_003dfed0__generated |c| {
            if unwind_if_armed(c, STREAM_FILE_PARSE_CHUNKS) { return; }
            let v = c.bus.read32(CFG_PARSED);
            answer(c, v);
        };
        fake_start_next_request s14 OVERRIDE_003E0270 f_003e0270__generated |c| {
            if unwind_if_armed(c, STREAM_FILE_START_NEXT_REQUEST) { return; }
            answer(c, 0);
        };
        fake_issue_read s14 OVERRIDE_003E03D0 f_003e03d0__generated |c| {
            if unwind_if_armed(c, STREAM_FILE_ISSUE_READ) { return; }
            answer(c, 0);
        };
        fake_queue_open s14 OVERRIDE_003DD4E8 f_003dd4e8__generated |c| {
            if unwind_if_armed(c, EA_FILE_QUEUE_OPEN) { return; }
            let v = c.bus.read32(CFG_OPEN);
            answer(c, v);
        };
        fake_queue_close s14 OVERRIDE_003DD5A0 f_003dd5a0__generated |c| {
            if unwind_if_armed(c, EA_FILE_QUEUE_CLOSE) { return; }
            let v = c.bus.read32(CFG_CLOSE);
            answer(c, v);
        };
        fake_set_callback s14 OVERRIDE_003DCF70 f_003dcf70__generated |c| {
            if unwind_if_armed(c, EA_FILE_SET_REQUEST_CALLBACK) { return; }
            answer(c, 0);
        };
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            if unwind_if_armed(c, STR_CMP) { return; }
            let a = c.g[A0][0] as u32;
            let b = c.g[A1][0] as u32;
            let mut i = 0u32;
            loop {
                let x = c.bus.read8(a.wrapping_add(i)) as u8;
                let y = c.bus.read8(b.wrapping_add(i)) as u8;
                if x != y {
                    answer(c, (x as i32 - y as i32) as u32);
                    return;
                }
                if x == 0 || i >= 0x100 {
                    answer(c, 0);
                    return;
                }
                i = i.wrapping_add(1);
            }
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            if unwind_if_armed(c, STR_CPY) { return; }
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i = 0u32;
            loop {
                let b = c.bus.read8(src.wrapping_add(i)) as u8;
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 || i >= 0x100 {
                    break;
                }
                i = i.wrapping_add(1);
            }
            answer(c, dst);
        };
        fake_dma_stat s15 OVERRIDE_00424140 f_00424140__generated |c| {
            if unwind_if_armed(c, SCE_SIF_DMA_STAT) { return; }
            let v = c.bus.read32(CFG_DMA_STAT);
            answer(c, v);
        };
        fake_sync_dcache s15 OVERRIDE_00424698 f_00424698__generated |c| {
            if unwind_if_armed(c, SYNC_DCACHE) { return; }
            answer(c, 0);
        };
        fake_set_dma s15 OVERRIDE_00424160 f_00424160__generated |c| {
            if unwind_if_armed(c, SCE_SIF_SET_DMA) { return; }
            let src = c.g[A0][0] as u32;
            for i in 0..4u32 {
                let w = c.bus.read32(src.wrapping_add(4 * i));
                c.bus.write32(CFG_JOURNAL + 4 * i, w);
            }
            let v = c.bus.read32(CFG_SET_DMA);
            answer(c, v);
        };
        fake_printf s15 OVERRIDE_00425C60 f_00425c60__generated |c| {
            if unwind_if_armed(c, SCE_PRINTF) { return; }
            answer(c, 0);
        };
        fake_get_dma_buffer s15 OVERRIDE_003FF9A8 f_003ff9a8__generated |c| {
            if unwind_if_armed(c, LIBPAD_GET_DMA_BUFFER) { return; }
            answer(c, FIX + 0x4000);
        };
        fake_send_act_dma s15 OVERRIDE_003FF390 f_003ff390__generated |c| {
            if unwind_if_armed(c, LIBPAD_SEND_ACT_DMA) { return; }
            let v = c.bus.read32(CFG_SEND);
            answer(c, v);
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..12u32 {
            c.bus.write32(FIX + 0x10 + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn put_name(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
    }

    // --- RefPack_Decode. ----------------------------------------------------------------------

    /// A random RefPack stream: header (3- or 4-byte sizes, with or without the packed-size
    /// field), then every command form with random literal counts, lengths and offsets, and an
    /// end code with 0-3 trailing literals.
    fn refpack_stream(r: &mut Rng, seed: u32) -> Vec<u8> {
        let mut s = Vec::new();
        let four = seed % 2 == 1;
        let skip = seed % 4 >= 2;
        let flags: u16 = 0x10fb | (if four { 0x8000 } else { 0 }) | (if skip { 0x100 } else { 0 });
        s.extend_from_slice(&flags.to_be_bytes());
        let width = if four { 4 } else { 3 };
        for _ in 0..if skip { 2 } else { 1 } {
            let v = r.next_u32();
            s.extend_from_slice(&v.to_be_bytes()[4 - width..]);
        }
        let lit = |r: &mut Rng, s: &mut Vec<u8>, n: u32| {
            for _ in 0..n {
                s.push(r.next_u32() as u8);
            }
        };
        let n = r.next_u32() % 9;
        for _ in 0..n {
            let rl = r.next_u32() % 4;
            match r.next_u32() % 4 {
                0 => {
                    let len = 3 + r.next_u32() % 8;
                    let off = r.next_u32() % 1024;
                    s.push((((off >> 8) << 5) | ((len - 3) << 2) | rl) as u8);
                    s.push(off as u8);
                }
                1 => {
                    let len = 4 + r.next_u32() % 64;
                    let off = r.next_u32() % 0x4000;
                    s.push((0x80 | (len - 4)) as u8);
                    s.push(((rl << 6) | (off >> 8)) as u8);
                    s.push(off as u8);
                }
                2 => {
                    let len = 5 + r.next_u32() % 300;
                    let off = r.next_u32() % 0x2_0000;
                    s.push((0xc0 | ((off >> 16) << 4) | (((len - 5) >> 8) << 2) | rl) as u8);
                    s.push((off >> 8) as u8);
                    s.push(off as u8);
                    s.push((len - 5) as u8);
                }
                _ => {
                    let k = r.next_u32() % 28;
                    s.push((0xe0 | k) as u8);
                    lit(r, &mut s, (k + 1) * 4);
                    continue;
                }
            }
            lit(r, &mut s, rl);
        }
        let rl = r.next_u32() % 4;
        s.push((0xfc | rl) as u8);
        lit(r, &mut s, rl);
        s
    }

    fn new_refpack_decode(c: &mut Cpu) {
        a_refpack_decode(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: 3- and 4-byte headers, with and without the 0x100 packed-size field;
    /// null source; null and non-null consumed; all five command forms (2-byte, 3-byte, 4-byte,
    /// long literal and end); zero and nonzero literal runs; overlapping match copies; the
    /// trailing 0-3 literals. Unreachable: the long-literal `v1 == -1` skip arm (its count is
    /// always >= 4), and the event back-edge checks (60 Hz fixtures never make an event due).
    #[test]
    fn refpack_decode_boundary() {
        const SRC: u32 = FIX + 0x10000;
        const DST: u32 = FIX + 0x20000;
        const USED: u32 = FIX + 0x100;
        fakes::boundary_mapped(
            new_refpack_decode,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_REFPAK);
                for (i, b) in refpack_stream(&mut r, seed).into_iter().enumerate() {
                    c.bus.write8(SRC + i as u32, b);
                }
                c.g[A0][0] = sx(DST);
                c.g[A1][0] = if seed % 13 == 0 { 0 } else { sx(SRC) };
                c.g[A2][0] = if seed % 5 == 0 { 0 } else { sx(USED) };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StreamFile_ParseChunks. --------------------------------------------------------------

    fn new_parse_chunks(c: &mut Cpu) {
        a_stream_file_parse_chunks(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: fill shorter than a header; incomplete last chunk; complete known and
    /// unknown chunks; end-of-stream chunk (with 64-byte alignment); class-tagged length
    /// rewritten to the end id; shutting-down state 4 on the unknown and known paths (busy
    /// padding and known end-id exit); class tallies first-chunk and subsequent-chunk arms;
    /// low-water crossing clearing and not clearing `needs_refill`; multiple chunks per walk;
    /// the loop-head resume entry with the frame already open; lock/unlock unwind propagation.
    /// Not reached: the unknown-classifier end-id arms (the fixture's classifier table
    /// classifies the end id as class 3; frontier: a classifier returning -2 for the end id),
    /// and the loop event check (cycles stay below `next_event`).
    #[test]
    fn stream_file_parse_chunks_boundary() {
        fakes::boundary(new_parse_chunks, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_PARSE_CHUNKS);
            let this = FIX + 0x1000;
            let header = FIX + 0x2000;
            let classes = FIX + 0x3000;
            let tallies = FIX + 0x4000;
            let end_id = 0x454e_4421u32;
            let ids = [0x4141_0001u32, 0x4242_0002, end_id];
            c.g[A0][0] = sx(this);
            c.bus.write32(this + SFPC_HEADER, header);
            c.bus.write32(
                header + SFPC_HDR_STATE,
                if seed % 5 == 0 { 4 } else { r.next_u32() % 4 },
            );
            c.bus.write32(header + SFPC_HDR_END_ID, end_id);
            c.bus.write32(this + 0x1c, classes);
            c.bus.write32(this + 0x20, 3);
            for (i, id) in ids.iter().enumerate() {
                let e = classes + 12 * i as u32;
                c.bus.write32(e, 0xffff_ffff);
                c.bus.write32(e + 4, *id);
                c.bus.write32(e + 8, i as u32 + 1);
            }
            c.bus.write32(this + SFPC_TALLIES, tallies);
            for k in 0..3u32 {
                let n = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    r.next_u32() & 0xfff
                };
                c.bus.write32(tallies + 16 * k + SFPC_TALLY_BYTES, n);
                c.bus
                    .write32(tallies + 16 * k + SFPC_TALLY_FIRST, r.next_u32());
            }
            c.bus.write32(this + SFPC_PARSED, r.next_u32() & 0xfff);
            c.bus.write32(this + SFPC_LOW_WATER, r.next_u32() & 0xfff);
            c.bus.write32(this + SFPC_NEEDS_REFILL, 1);
            let start = FIX + 0x8000 + 4 * (r.next_u32() % 16);
            let mut p = start;
            let nchunks = if seed % 11 == 0 { 0 } else { (seed % 4) as u32 };
            for _ in 0..nchunks {
                let id = match r.next_u32() % 3 {
                    0 => ids[0],
                    1 => ids[1],
                    _ => 0x5555_0000 | (r.next_u32() & 0xffff),
                };
                let len = 8 + 4 * (r.next_u32() % 16);
                c.bus.write32(p, id);
                c.bus.write32(p + 4, len);
                p += len;
            }
            match seed % 3 {
                0 => {
                    c.bus.write32(p, end_id);
                    c.bus.write32(p + 4, 8 + 4 * (r.next_u32() % 8));
                    p += 0x80;
                }
                1 => {
                    c.bus.write32(p, 0x5555_0000 | (r.next_u32() & 0xffff));
                    c.bus.write32(p + 4, (1 + r.next_u32() % 3) << 24 | 0x10);
                    p += 0x80;
                }
                _ => {}
            }
            c.bus.write32(this + SFPC_CURSOR, start);
            let fill = match seed % 6 {
                0 => start.wrapping_add(seed % 8),
                1 => p.wrapping_sub(1 + r.next_u32() % 0x40).max(start),
                _ => p,
            };
            c.bus.write32(this + SFPC_FILL, fill);
            if seed % 13 == 5 && fill >= start.wrapping_add(8) && p >= start.wrapping_add(8) {
                // Re-entry at the loop head: frame open, first chunk loaded. The old body
                // reads the frame registers; the typed state mirrors the same point.
                let frame = crate::difftest::SP - 0x90;
                c.g[SP][0] = frame as u64;
                c.bus.write64(frame, c.g[RA][0]);
                let raw_len = c.bus.read32(start + 4);
                let mut len = raw_len & 0xff_ffff;
                let mut ctype = c.bus.read32(start);
                if (raw_len & 0xff00_0000) != 0 {
                    // The loop-head entry follows the class-tagged length rewrite: length 8
                    // and the id replaced by the end id, in memory and in the loaded frame.
                    len = 8;
                    c.bus.write32(start + 4, len);
                    ctype = end_id;
                    c.bus.write32(start, ctype);
                }
                c.g[S0][0] = sx(this);
                c.g[S6][0] = sx(header);
                c.g[S7][0] = sx(0xffff_ffc0);
                c.g[S2][0] = sx(start);
                c.g[A0][0] = sx(start);
                c.g[S1][0] = sx(len);
                c.g[V1][0] = sx(ctype);
                *c.state::<SfpcState>() = SfpcState {
                    this,
                    header,
                    chunk: start,
                    len,
                    cursor: start,
                    chunk_type: ctype,
                };
                c.pc = SFPC_HEAD;
            }
            let unwind = match seed {
                14 => EA_MUTEX_LOCK,
                26 => EA_MUTEX_UNLOCK,
                _ => 0,
            };
            if unwind != 0 {
                c.bus.write32(CFG_UNWIND, unwind);
            }
        });
    }

    // --- StreamFile_OnRead. -------------------------------------------------------------------

    fn new_on_read(c: &mut Cpu) {
        a_stream_file_on_read(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: memory source at/past its end and before it; EAFile source with short
    /// reads (`released < len`, including high-bit/negative released), exact and long reads;
    /// closing stream 4 taking the direct next-request path; finished, parsed-end and further
    /// read paths; the mutex state re-check seeing closing 4 (skipping the state-3 store) and
    /// storing state 3; unwind propagation at the release request, parser, lock, unlock, start
    /// and issue-read calls. Unreachable: none of the source branches; the event check is not
    /// due in 60 Hz fixtures.
    #[test]
    fn stream_file_on_read_boundary() {
        fakes::boundary(new_on_read, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ON_READ);
            let file = FIX + 0x1000;
            let header = FIX + 0x2000;
            let case = seed % 10;
            c.g[A2][0] = sx(file);
            let memory = matches!(case, 0 | 1 | 2 | 3 | 8);
            let closing = matches!(case, 3 | 7);
            let parsed = match case {
                2 | 6 => 1,
                4 | 5 | 7 => (seed / 10) % 2,
                _ => 0,
            };
            let len = if memory {
                r.next_u32() & 0xfff
            } else {
                1 + (r.next_u32() & 0xfff)
            };
            let bytes_read = r.next_u32() & 0x3fff;
            let mut size = 0u32;
            let _ = size;
            let mut released = 0u32;
            match case {
                0 | 3 | 8 => {
                    let total = bytes_read.wrapping_add(len);
                    size = total;
                }
                1 => {
                    let total = bytes_read.wrapping_add(len);
                    size = total.wrapping_add(1);
                }
                2 => {
                    let total = bytes_read.wrapping_add(len);
                    size = total.wrapping_add(1);
                }
                4 => {
                    released = len.wrapping_sub(1);
                    size = r.next_u32() & 0x1_ffff;
                }
                5 => {
                    released = len;
                    size = r.next_u32() & 0x1_ffff;
                }
                6 => {
                    released = len.wrapping_add(1);
                    size = r.next_u32() & 0x1_ffff;
                }
                7 => {
                    released = r.next_u32() & 0xfff;
                    size = r.next_u32() & 0x1_ffff;
                }
                _ => {
                    released = 0xffff_ffff;
                    size = r.next_u32() & 0x1_ffff;
                }
            }
            c.bus.write32(file + SFR_HEADER, header);
            c.bus.write32(
                header + SFR_HDR_SOURCE,
                if memory { 1 } else { 2 + (r.next_u32() & 3) },
            );
            c.bus.write32(
                header + SFR_HDR_STATE,
                if closing { 4 } else { r.next_u32() % 4 },
            );
            c.bus.write32(header + SFR_HDR_SIZE, size);
            c.bus.write32(file + SFR_REQUEST_LEN, len);
            c.bus.write32(file + SFR_BYTES_READ, bytes_read);
            c.bus.write32(file + SFR_FILL, r.next_u32() & 0xffff);
            c.bus.write32(
                file + SFR_REQUEST,
                if seed % 4 == 0 { 0 } else { FIX + 0x4000 },
            );
            c.bus.write32(file + SFR_FIELD_40, r.next_u32() & 0xff);
            c.bus.write32(CFG_RELEASED, released);
            c.bus.write32(CFG_PARSED, parsed);
            if case == 8 {
                c.bus.write32(CFG_LOCK_MUTATE, header + SFR_HDR_STATE);
            }
            let unwind = match seed {
                4 => EA_FILE_RELEASE_REQUEST,
                10 => STREAM_FILE_PARSE_CHUNKS,
                20 => EA_MUTEX_UNLOCK,
                30 => STREAM_FILE_START_NEXT_REQUEST,
                11 => STREAM_FILE_ISSUE_READ,
                40 => EA_MUTEX_LOCK,
                _ => 0,
            };
            if unwind != 0 {
                c.bus.write32(CFG_UNWIND, unwind);
            }
        });
    }

    // --- StreamFile_StartNextRequest. ---------------------------------------------------------

    fn new_start_next(c: &mut Cpu) {
        a_stream_file_start_next_request(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: no current request; current ready (state 1); current not ready with a
    /// queued next request (and without one); in-memory request; file request with matching
    /// name; file request with a different name, no open file / open file, queue answer zero /
    /// nonzero, open and close callbacks; all unwind propagation sites. Unreachable: none of the
    /// request branches; the event loops are not present in this body.
    #[test]
    fn stream_file_start_next_request_boundary() {
        fakes::boundary(new_start_next, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_START_NEXT);
            let this = FIX + 0x1000;
            let req = FIX + 0x2000;
            let next_req = FIX + 0x3000;
            let case = seed % 12;
            let priority = r.next_u32() & 7;
            let cursor = r.next_u32() & 0xffff;
            c.g[A0][0] = sx(this);
            c.g[A1][0] = sx(priority);
            c.bus.write32(this + SNR_READ_STATE, 1 + r.next_u32() % 2);
            c.bus.write32(this + SNR_CURSOR, cursor);
            c.bus.write32(this + SNR_FILL, r.next_u32());
            c.bus.write32(this + SNR_FILE_REQUEST, r.next_u32());
            c.bus.write32(this + SNR_LEFT, r.next_u32());
            put_name(c, this + SNR_NAME, b"track01.big\0");
            let mut curreq = req;
            let mut state = 1;
            let mut next_ptr = 0u32;
            let mut kind = 1u32;
            let mut same = true;
            let mut file = 0u32;
            let mut open = 0u32;
            let mut close = 0u32;
            match case {
                0 => curreq = 0,
                1 => kind = 1,
                2 => {
                    state = 2;
                    next_ptr = next_req;
                    kind = 1;
                }
                3 => {
                    state = 2;
                    next_ptr = 0;
                }
                4 => {
                    kind = 2;
                    same = true;
                }
                5 => {
                    kind = 2;
                    same = false;
                    file = 0;
                    open = FIX + 0x7000;
                }
                6 => {
                    kind = 2;
                    same = false;
                    file = 0;
                    open = 0;
                }
                7 => {
                    kind = 2;
                    same = false;
                    file = FIX + 0x8000;
                    close = FIX + 0x8004;
                }
                8 => {
                    kind = 2;
                    same = false;
                    file = FIX + 0x8000;
                    close = 0;
                }
                9 => {
                    state = 3;
                    next_ptr = next_req;
                    kind = 2;
                    same = true;
                }
                10 => {
                    state = 2;
                    next_ptr = next_req;
                    kind = 2;
                    same = false;
                    file = FIX + 0x8000;
                    close = FIX + 0x8008;
                }
                _ => {
                    kind = 2;
                    same = false;
                    file = 0;
                    open = FIX + 0x7008;
                }
            }
            c.bus.write32(this + SNR_REQUEST, curreq);
            c.bus.write32(this + SNR_FILE, file);
            let name: &[u8] = if same {
                b"track01.big\0"
            } else {
                b"other.big\0"
            };
            for q in [req, next_req] {
                c.bus.write32(q + SNR_REQ_KIND, kind);
                c.bus.write32(q + SNR_REQ_SIZE, r.next_u32() & 0xffff);
                c.bus.write32(q + SNR_REQ_START, r.next_u32());
                put_name(c, q + SNR_REQ_NAME, name);
            }
            c.bus.write32(req + SNR_REQ_STATE, state);
            c.bus.write32(req + SNR_REQ_NEXT, next_ptr);
            c.bus.write32(next_req + SNR_REQ_STATE, 1);
            c.bus.write32(next_req + SNR_REQ_NEXT, 0);
            c.bus.write32(CFG_OPEN, open);
            c.bus.write32(CFG_CLOSE, close);
            let unwind = match seed {
                53 => EA_MUTEX_LOCK,
                29 => EA_MUTEX_UNLOCK,
                6 => STR_CMP,
                41 => STR_CPY,
                25 => STREAM_FILE_ISSUE_READ,
                17 => EA_FILE_QUEUE_OPEN,
                8 => EA_FILE_QUEUE_CLOSE,
                7 => EA_FILE_SET_REQUEST_CALLBACK,
                _ => 0,
            };
            if unwind != 0 {
                c.bus.write32(CFG_UNWIND, unwind);
            }
        });
    }

    // --- libpad_SendActDma. -------------------------------------------------------------------

    fn new_send_act_dma(c: &mut Cpu) {
        a_libpad_send_act_dma(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: no previous DMA id and a present one; DMA-stat busy (`>= 0`) with
    /// debug print off/on; DMA-stat idle (including negative/high-bit results); SetDma failure
    /// with debug print off/on; SetDma success (ordinary and high-bit ids); both packet-counter
    /// parities / half-buffer offsets; unwind propagation at DmaStat, SyncDCache, SetDma and
    /// scePrintf. The 16-byte DMA record is journalled by the fake.
    #[test]
    fn libpad_send_act_dma_boundary() {
        fakes::boundary(new_send_act_dma, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SEND_ACT_DMA);
            let case = seed % 10;
            let port = (seed / 2) % 2;
            let slot = (seed / 4) % 4;
            let entry = PAD_SLOTS + port * PAD_PORT_STRIDE + slot * PAD_SLOT_STRIDE;
            let act = FIX + 0x4000;
            let dest_base = FIX + 0x5000 + 0x20 * (r.next_u32() % 4);
            let (has_id, stat, setdma, debug) = match case {
                0 => (false, 0u32, 0u32, 0u32),
                1 => (false, 0, 0, 1),
                2 => (false, 0, 0x77, 0),
                3 => (true, 0, 0, 0),
                4 => (true, 0, 0, 1),
                5 => (true, 0xffff_ffff, 0x1234, 0),
                6 => (true, 0x8000_0000, 0, 0),
                7 => (true, 0xffff_ffff, 0, 1),
                8 => (true, 0xffff_ffff, 0x8000_0000, 0),
                _ => (false, 0, 0xffff_ffff, 0),
            };
            let dma_id = if has_id {
                if seed % 3 == 0 {
                    0x8000_0000 | (r.next_u32() & 0xff)
                } else {
                    1 + (r.next_u32() & 0xff)
                }
            } else {
                0
            };
            c.bus.write32(entry + PAD_ACT_BUF, act);
            c.bus.write32(entry + PAD_IOP_DEST, dest_base);
            c.bus.write32(entry + PAD_DMA_ID, dma_id);
            let counter = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => r.next_u32(),
                _ => 2,
            };
            c.bus.write32(act, counter);
            for i in 1..8 {
                c.bus.write32(act + 4 * i, r.next_u32());
            }
            c.bus.write32(PAD_DEBUG_BASE + PAD_DEBUG_FLAG, debug);
            c.bus.write32(CFG_DMA_STAT, stat);
            c.bus.write32(CFG_SET_DMA, setdma);
            let unwind = match seed {
                0 => SYNC_DCACHE,
                10 => SCE_SIF_SET_DMA,
                1 => SCE_PRINTF,
                3 => SCE_SIF_DMA_STAT,
                _ => 0,
            };
            if unwind != 0 {
                c.bus.write32(CFG_UNWIND, unwind);
            }
            c.g[A0][0] = sx(port);
            c.g[A1][0] = sx(slot);
        });
    }

    // --- scePadSetActDirect. ------------------------------------------------------------------

    fn new_set_act_direct(c: &mut Cpu) {
        a_sce_pad_set_act_direct(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: unstable pad state (early 0), stable pad state with the six-byte copy
    /// and the command/length writes, `libpad_SendActDma` answering 1, 0, 2, -1 and high-bit
    /// values; unwind propagation at `libpad_GetDmaBuffer` and `libpad_SendActDma`. The packet is
    /// pre-filled and compared word for word, so only the six motor bytes and +4/+8 are written.
    /// Not reached: the copy-loop event check (cycles stay below `next_event`).
    #[test]
    fn sce_pad_set_act_direct_boundary() {
        fakes::boundary(new_set_act_direct, 120, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SET_ACT_DIRECT);
            let case = seed % 8;
            let port = seed % 2;
            let slot = (seed / 2) % 4;
            let entry = PAD_SLOTS + port * PAD_PORT_STRIDE + slot * PAD_SLOT_STRIDE;
            let dma = FIX + 0x4000;
            let packet = FIX + 0x5000;
            let data = FIX + 0x6000 + 4 * (r.next_u32() % 4);
            let stable = case != 0;
            let send = match case {
                1 => 1u32,
                2 => 0,
                3 => 2,
                4 => 0xffff_ffff,
                5 => 0x8000_0000,
                6 => 1,
                7 => 0x1234,
                _ => 1,
            };
            c.bus.write32(entry + PAD_ACT_BUF, packet);
            c.bus.write32(entry + PAD_IOP_DEST, FIX + 0x7000);
            c.bus.write32(entry + PAD_DMA_ID, r.next_u32() & 0xff);
            let state = if stable {
                1
            } else if seed % 2 == 0 {
                0
            } else {
                2
            };
            c.bus.write8(dma + PAD_DMA_STATE, state);
            for i in 0..8 {
                c.bus.write32(packet + 4 * i, r.next_u32());
                c.bus.write32(data + 4 * i, r.next_u32());
            }
            c.bus.write32(CFG_SEND, send);
            let unwind = match seed {
                9 => LIBPAD_GET_DMA_BUFFER,
                17 => LIBPAD_SEND_ACT_DMA,
                _ => 0,
            };
            if unwind != 0 {
                c.bus.write32(CFG_UNWIND, unwind);
            }
            c.g[A0][0] = sx(port);
            c.g[A1][0] = sx(slot);
            c.g[A2][0] = sx(data);
        });
    }
}
