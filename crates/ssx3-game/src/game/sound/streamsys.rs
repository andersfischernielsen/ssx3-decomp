//! `src/sound/streamsys.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;

use crate::call::Frame;















use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    
    
    
    
    (
        0x002a_a428,
        stream_buffer_get_state,
        "StreamBuffer_GetState",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x002a_a068,
        stream_buffer_get_request_status,
        "StreamBuffer_GetRequestStatus",
    ),
    
    (
        0x002a_a108,
        stream_buffer_get_time_remaining,
        "StreamBuffer_GetTimeRemaining",
    ),
    (
        0x002a_a1b8,
        stream_buffer_is_playing,
        "StreamBuffer_IsPlaying",
    ),
    
    
    
    
    
    
    
    
    (
        0x002a_a210,
        stream_buffer_get_current_request,
        "StreamBuffer_GetCurrentRequest",
    ),
    
    
    (0x002a_a320, stream_buffer_queue, "StreamBuffer_Queue"),
    
    
    
    
    
    
    
    
    
    (
        0x002a_a0c0,
        stream_buffer_get_request_position,
        "StreamBuffer_GetRequestPosition",
    ),
    (
        0x002a_a150,
        stream_buffer_has_buffered,
        "StreamBuffer_HasBuffered",
    ),
    (
        0x002a_a188,
        stream_buffer_is_request_pending,
        "StreamBuffer_IsRequestPending",
    ),
    (
        0x002a_a1e8,
        stream_buffer_clear_prebuffer,
        "StreamBuffer_ClearPrebuffer",
    ),
    
    (
        0x002a_a260,
        stream_buffer_get_request_length,
        "StreamBuffer_GetRequestLength",
    ),
    
    
    (
        0x002a_a398,
        stream_buffer_queue_from_big,
        "StreamBuffer_QueueFromBig",
    ),
    
    
    
    
    
    
    
    
    (
        0x002a_af78,
        stream_array_is_request_done,
        "StreamArray_IsRequestDone",
    ),
    (
        0x002a_afd0,
        stream_array_is_request_playing,
        "StreamArray_IsRequestPlaying",
    ),
    
    
    
    
    
    
    
    
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {








    pub(crate) use crate::game::sound::icepick::worldtriggermanager::callee::STREAM_BUFFER_GET_STATUS;



}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}





// ---------------------------------------------------------------------------
// Stream array.


// ---------------------------------------------------------------------------
// Bank monitor.



/// `int StreamBuffer_GetState(StreamBuffer *b)` (0x002aa428): fill a stack
/// status block and return its first word.
pub fn stream_buffer_get_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x20);
        frame.save_ra(c, 0x10);
        c.g[A1][0] = sx(frame.at(c, 0));
        call_ptr(c, callee::STREAM_BUFFER_GET_STATUS, 0x002a_a438)?;
        let block = frame.at(c, 0);
        c.g[V0][0] = Addr(block).lw(c);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}


// ---------------------------------------------------------------------------
// Stream array / speech / song / music player.




// ---------------------------------------------------------------------------
// Audio / streaming.







pub(crate) mod bank_range {





}


// ---------------------------------------------------------------------------
// StreamBuffer_GetStatus (0x2aa020, streamsys.cpp)




/// StreamBuffer field: the SND stream id.
#[cfg(test)]
pub(crate) const SB_STREAM: u32 = 0x8;


// ---------------------------------------------------------------------------
// StreamArray_UpdateAll (0x2aac28, streamsys.cpp)





// ---------------------------------------------------------------------------
// StreamBuffer_UpdateVolume (0x2a9f80)







// ---------------------------------------------------------------------------
// StreamBuffer_GetRequestStatus (0x2aa068, streamsys.cpp)

/// `SND_Lock` / `SND_Unlock` (sound library lock, through the table).
pub(crate) const SBRS_SND_LOCK: u32 = 0x003b_58a0;

pub(crate) const SBRS_SND_UNLOCK: u32 = 0x003b_58d8;

/// `SNDSTRM_GetRequestStatus(int request, SndRequestStatus* out)` (another shard).
pub(crate) const SBRS_SNDSTRM_GET_REQUEST_STATUS: u32 = 0x003b_7c40;

/// `StreamBuffer_GetStatus(self, SndStreamStatus* out)`.
pub(crate) const SBRS_STREAM_BUFFER_GET_STATUS: Callee = Callee {
    addr: 0x002a_a020,
    f: ee::s08::StreamBuffer_GetStatus,
};

/// SndStreamStatus field: the id of the stream's current request.
pub(crate) const SBRS_STATUS_REQUEST: u32 = 0x4;

/// `int StreamBuffer_GetRequestStatus(StreamBuffer* self, SndRequestStatus*
/// out, SndStreamStatus* scratch)` (0x2aa068): reads the stream status into
/// `scratch` (or a frame-local buffer when null), then, under the sound
/// library lock, `SNDSTRM_GetRequestStatus(status.request, out)`; returns its
/// result.
pub fn stream_buffer_get_request_status(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 22;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        // movn: the caller's status buffer, else the frame's own.
        c.g[S0][0] = if c.g[A2][0] != 0 {
            c.g[A2][0]
        } else {
            c.g[SP][0]
        };
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[S0][0];
        SBRS_STREAM_BUFFER_GET_STATUS.call(c, 0x002a_a08c)?;
        call_ptr(c, SBRS_SND_LOCK, 0x002a_a094)?;
        let status = r32(c, S0);
        c.g[A0][0] = Addr(status.wrapping_add(SBRS_STATUS_REQUEST)).lw(c);
        c.g[A1][0] = c.g[S1][0];
        call_ptr(c, SBRS_SNDSTRM_GET_REQUEST_STATUS, 0x002a_a0a0)?;
        c.g[S0][0] = c.g[V0][0];
        call_ptr(c, SBRS_SND_UNLOCK, 0x002a_a0a8)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0x20);
        frame.restore(c, S0, 0x30);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// StreamArray_GetState (0x2aae08, streamsys.cpp)




// ---------------------------------------------------------------------------
// StreamBuffer_IsPlaying (0x2aa1b8)
// ---------------------------------------------------------------------------

/// SndRequestStatus: the request's state (2 = playing).
pub(crate) const SBIP_REQUEST_STATE_PLAYING: u64 = 2;

/// `bool StreamBuffer_IsPlaying(StreamBuffer* self)` (0x2aa1b8): whether the
/// stream's current request is playing (`StreamBuffer_GetRequestStatus` into
/// a frame-local status, state == 2).
pub fn stream_buffer_is_playing(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x20);
        c.g[A2][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        Callee {
            addr: 0x002a_a068,
            f: ee::s08::f_002aa068,
        }
        .call(c, 0x002a_a1cc)?;
        let state = Addr(sp(c)).lw(c);
        frame.restore_ra(c, 0x10);
        c.g[V0][0] = (state == SBIP_REQUEST_STATE_PLAYING) as u64;
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// BankMonitorInstance_Reset








// ---------------------------------------------------------------------------
// BankMonitorInstance_FadeOut (0x2ac180, streamsys.cpp)











// ---------------------------------------------------------------------------
// StreamArray_GetTimeRemaining (0x2aae78, sound/streamsys.cpp)




// ---------------------------------------------------------------------------
// StreamBuffer_GetTimeRemaining (0x2aa108)
// ---------------------------------------------------------------------------

/// `StreamBuffer_GetRequestStatus(self, status, scratch)`.
pub(crate) const STREAM_BUFFER_GET_REQUEST_STATUS: Callee = Callee {
    addr: 0x002a_a068,
    f: ee::s08::StreamBuffer_GetRequestStatus,
};

/// Request status record (on the stack): state (2 = playing) and the
/// remaining time at +8.
pub(crate) const SB_REQ_STATE: u32 = 0x0;

pub(crate) const SB_REQ_REMAINING: u32 = 0x8;

pub(crate) const SB_REQ_PLAYING: u64 = 2;

/// `float StreamBuffer_GetTimeRemaining(StreamBuffer* self)` (0x2aa108):
/// asks for the current request's status (into a stack record); while it
/// is playing (state 2) returns its remaining time as a float, else 0.
pub fn stream_buffer_get_time_remaining(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x20);
        c.g[A2][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        STREAM_BUFFER_GET_REQUEST_STATUS.call(c, 0x002a_a11c)?;
        let state = Addr(frame.at(c, SB_REQ_STATE)).lw(c);
        c.g[V1][0] = state;
        c.g[V0][0] = SB_REQ_PLAYING;
        frame.restore_ra(c, 0x10);
        if state == SB_REQ_PLAYING {
            c.cycles += 3;
            let remaining = Addr(frame.at(c, SB_REQ_REMAINING)).lw(c);
            c.g[V0][0] = remaining;
            abi::set_fpr(c, 0, FpuF32::from_i32(remaining as i32));
        } else {
            c.cycles += 3;
            abi::set_fpr(c, 0, FpuF32::ZERO);
        }
        c.cycles += 2;
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// StreamArray_IsPlaying.



// ---------------------------------------------------------------------------
// BankMonitorInstance_UpdateDistance (0x2abd48)




// ---------------------------------------------------------------------------
// BankMonitorInstance_Play (0x2ac220, streamsys.cpp).


// 24-byte descriptor



// -> descriptors, 0x18 each


// inline words


// -> words


// -> words (clamped to 0..127)


// -> words


// inline 8-byte entries


// -> 16-byte envelopes


// 1: bank patch, 2: MIDI, 3: none

















// ---------------------------------------------------------------------------
// BankMonitorInstance_FadeVolume (0x2acb80)








// ---------------------------------------------------------------------------
// StreamArray_GetCurrentRequest (0x2ab150)
// ---------------------------------------------------------------------------



// ---------------------------------------------------------------------------
// StreamBuffer_SetPan (0x2a9ed8)
// ---------------------------------------------------------------------------





// ---------------------------------------------------------------------------
// 0x002aa210 StreamBuffer_GetCurrentRequest

/// `int StreamBuffer_GetCurrentRequest(StreamBuffer *self)` (0x2aa210): ask
/// the SND layer for the buffer's status; -1 when it has no request, else
/// the request's index (the second status word).
pub fn stream_buffer_get_current_request(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x20);
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        Callee {
            addr: 0x002a_a020,
            f: ee::s08::StreamBuffer_GetStatus,
        }
        .call(c, 0x002a_a220)?;
        c.g[V1][0] = Addr(c.g[SP][0] as u32).lw(c);
        let no_request = c.g[V1][0] == 0;
        c.g[V0][0] = 0xffff_ffff_ffff_ffffu64;
        if !no_request {
            c.cycles += 1;
            c.g[V0][0] = Addr(c.g[SP][0] as u32).off(4).lw(c);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// StreamBuffer_Queue (0x2aa320)

/// The stream's big-file handle (`self+0x74`).
pub const STREAM_BUFFER_BIG: u32 = 0x74;

/// The stream handle (`self+8`).
pub const STREAM_BUFFER_HANDLE: u32 = 0x8;

/// The stream's inline request buffer (`self+0x14`).
pub const STREAM_BUFFER_INLINE: u32 = 0x14;

/// `BigFile_FindEntry` (0x3e2ce0).
pub const BIG_FILE_FIND_ENTRY: u32 = 0x003e_2ce0;

/// `SNDSTRM_Queue` (0x3b78d8).
pub const OC331_SNDSTRM_QUEUE: u32 = 0x003b_78d8;

/// `int StreamBuffer_Queue(void* self, int handle, void* src, int off)`
/// (0x2aa320): queue a stream request. When the stream has a big-file
/// handle, look the entry up first (its size at `sp`) and add it to the
/// offset; then `SNDSTRM_Queue(stream, handle, buffer, off)`, where the
/// buffer is `src` for the big-file case and the caller's `src` otherwise.
pub fn stream_buffer_queue(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x10);
        c.g[A0][0] = Addr(r32(c, S0).wrapping_add(STREAM_BUFFER_BIG)).lw(c);
        let has_big = c.g[A0][0] != 0;
        c.g[S2][0] = c.g[A3][0];
        if has_big {
            c.cycles += 10;
            c.g[A1][0] = c.g[A2][0];
            c.g[A3][0] = c.g[SP][0];
            c.g[A2][0] = 0;
            c.g[T0][0] = 0;
            call_ptr(c, BIG_FILE_FIND_ENTRY, 0x002a_a364)?;
            c.g[A3][0] = Addr(c.g[SP][0] as u32).lw(c);
            c.g[A1][0] = c.g[S1][0];
            c.g[A0][0] = Addr(r32(c, S0).wrapping_add(STREAM_BUFFER_HANDLE)).lw(c);
            c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(STREAM_BUFFER_INLINE));
            c.g[A3][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A3][0] as u32));
        } else {
            c.cycles += 2;
            c.g[A0][0] = Addr(r32(c, S0).wrapping_add(STREAM_BUFFER_HANDLE)).lw(c);
        }
        c.cycles += 8;
        call_ptr(c, OC331_SNDSTRM_QUEUE, 0x002a_a380)?;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}









// ---------------------------------------------------------------------------
// Irradiance_Load (0x0038acd0): already hand-written in `game/render/irradiance.rs`
// (deliberately not installed there: FILE_load waits on the IOP queue). Skipped.
// PATH_StopTracks (0x003d2a68): a `loop { match pc` block dispatcher (resumable
// at its back-edge heads) with no `__entries` twin. Skipped for the orchestrator's
// `port_dispatcher.py`.



/// `StreamBuffer_GetStatus` (0x2aa020): fills the 3-word status record.
pub(crate) const GET_STATUS_OF_BUFFER: Callee = Callee {
    addr: 0x002a_a020,
    f: ee::s08::f_002aa020,
};

/// `StreamBuffer_GetRequestStatus` (0x2aa068): the current request's status.
pub(crate) const GET_REQUEST_STATUS_OF_BUFFER: Callee = Callee {
    addr: 0x002a_a068,
    f: ee::s08::f_002aa068,
};

/// `SNDSTRM_SetPrebuffer` (0x3b7d80), called through the function table.
pub(crate) const SNDSTRM_SET_PREBUFFER_ADDR: u32 = 0x003b_7d80;

/// `SndRequestStatus.state` of a request that is playing.
pub(crate) const REQUEST_PLAYING: u64 = 2;

/// `float StreamBuffer_GetRequestPosition(StreamBuffer* self)` (0x2aa0c0): the
/// current request's status into a frame-local record; while it is playing
/// (state 2), the record's `a` word as a float, else 0.0. The state test leaves
/// `v0` at 2 on the zero path, as the generated body does.
pub fn stream_buffer_get_request_position(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x20);
        c.g[A2][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        GET_REQUEST_STATUS_OF_BUFFER.call(c, 0x002a_a0d4)?;
        let state = Addr(frame.at(c, 0)).lw(c);
        c.g[V1][0] = state;
        c.g[V0][0] = REQUEST_PLAYING;
        frame.restore_ra(c, 0x10);
        c.cycles += 3;
        if state == REQUEST_PLAYING {
            c.g[V0][0] = Addr(frame.at(c, 0x4)).lw(c);
            abi::set_fpr(c, 0, FpuF32::from_i32(c.g[V0][0] as u32 as i32));
        } else {
            abi::set_fpr(c, 0, FpuF32::ZERO);
        }
        c.cycles += 2;
        frame.close(c);
        Ok(())
    })
}

/// `bool StreamBuffer_HasBuffered(StreamBuffer* self, int minVal)` (0x2aa150):
/// the status record's `b` word is at least `minVal` (signed).
pub fn stream_buffer_has_buffered(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        GET_STATUS_OF_BUFFER.call(c, 0x002a_a168)?;
        c.g[V0][0] = Addr(frame.at(c, 0x8)).lw(c);
        frame.restore_ra(c, 0x10);
        let below = (c.g[V0][0] as i64) < (c.g[S0][0] as i64);
        c.g[V0][0] = (below as u64) ^ 1;
        frame.restore(c, S0, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `bool StreamBuffer_IsRequestPending(StreamBuffer* self)` (0x2aa188): the
/// current request's state is 1.
pub fn stream_buffer_is_request_pending(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x20);
        c.g[A2][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        GET_REQUEST_STATUS_OF_BUFFER.call(c, 0x002a_a19c)?;
        let state = Addr(frame.at(c, 0)).lw(c);
        frame.restore_ra(c, 0x10);
        c.g[V0][0] = ((state ^ 1) < 1) as u64;
        frame.close(c);
        Ok(())
    })
}

/// `void StreamBuffer_ClearPrebuffer(StreamBuffer* self)` (0x2aa1e8): the
/// stream's status record gives the stream handle `a`; the prebuffer of that
/// handle is cleared (`SNDSTRM_SetPrebuffer(handle, 0)`).
pub fn stream_buffer_clear_prebuffer(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x20);
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        GET_STATUS_OF_BUFFER.call(c, 0x002a_a1f8)?;
        c.g[A0][0] = Addr(frame.at(c, 0x4)).lw(c);
        c.g[A1][0] = 0;
        call_ptr(c, SNDSTRM_SET_PREBUFFER_ADDR, 0x002a_a204)?;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}



// ---------------------------------------------------------------------------
// StreamBuffer_GetRequestLength (0x2aa260)

/// The request status record `StreamBuffer_GetRequestStatus` fills: the state
/// at +0 (2 = playing) and two lengths at +4 and +8.
pub(crate) const SRL_STATE: u32 = 0x0;

pub(crate) const SRL_LENGTH_A: u32 = 0x4;

pub(crate) const SRL_LENGTH_B: u32 = 0x8;

pub(crate) const SRL_PLAYING: u64 = 2;

/// `StreamBuffer_GetRequestStatus(self, out, scratch)` (0x2aa068).
pub(crate) const SRL_GET_REQUEST_STATUS: Callee = Callee {
    addr: 0x002a_a068,
    f: ee::s08::StreamBuffer_GetRequestStatus,
};

/// `float StreamBuffer_GetRequestLength(StreamBuffer* self)` (0x2aa260):
/// asks for the current request's status (into a stack record); while it is
/// playing (state 2) returns the sum of its two lengths as a float, else 0.
pub fn stream_buffer_get_request_length(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x20);
        c.g[A2][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        SRL_GET_REQUEST_STATUS.call(c, 0x002a_a274)?;
        let state = Addr(frame.at(c, SRL_STATE)).lw(c);
        c.g[V1][0] = state;
        c.g[V0][0] = SRL_PLAYING;
        let playing = state == SRL_PLAYING;
        frame.restore_ra(c, 0x10);
        if playing {
            c.cycles += 5;
            c.g[V0][0] = Addr(frame.at(c, SRL_LENGTH_A)).lw(c);
            c.g[V1][0] = Addr(frame.at(c, SRL_LENGTH_B)).lw(c);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
            let length = crate::ps2f::FpuF32::from_i32(c.g[V0][0] as u32 as i32);
            crate::abi::set_fpr(c, 0, length);
        } else {
            c.cycles += 3;
            crate::abi::set_fpr(c, 0, crate::ps2f::FpuF32::ZERO);
        }
        c.cycles += 2;
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// StreamBuffer_Pause (0x2aa2b0) and StreamBuffer_Resume (0x2aa2e8)




/// StreamBuffer field: the SND stream handle.
#[cfg(test)]
pub(crate) const SBP_HANDLE: u32 = 0x8;




// ---------------------------------------------------------------------------
// StreamBuffer_QueueFromBig (0x2aa398)

/// `SNDSTRM` big-file decoder lookup, `BigFile_FindEntry` (0x3e2ce0).
pub(crate) const SQB_BIG_FIND_ENTRY: u32 = 0x003e_2ce0;

/// `SNDSTRM_Queue(handle, a, b, offset)` (0x3b78d8).
pub(crate) const SQB_SNDSTRM_QUEUE: u32 = 0x003b_78d8;

/// StreamBuffer fields: the big-file decoder, the SND stream handle and the
/// base of the queued offset.
pub(crate) const SQB_DECODER: u32 = 0x74;

pub(crate) const SQB_HANDLE: u32 = 0x8;

pub(crate) const SQB_OFFSET: u32 = 0x14;

/// `int StreamBuffer_QueueFromBig(StreamBuffer* self, int a, int b, int off)`
/// (0x2aa398): with a big-file decoder (+0x74), looks up the decoder entry
/// (its size goes to a stack slot) and queues the request on the SND stream
/// at `off` plus that size; without a decoder, returns 0.
pub fn stream_buffer_queue_from_big(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x10);
        c.g[A0][0] = Addr(r32(c, S0).wrapping_add(SQB_DECODER)).lw(c);
        let has_decoder = c.g[A0][0] != 0;
        c.g[S2][0] = c.g[A3][0];
        if has_decoder {
            c.cycles += 10;
            c.g[A3][0] = c.g[SP][0];
            c.g[A1][0] = 0;
            c.g[T0][0] = 0;
            call_ptr(c, SQB_BIG_FIND_ENTRY, 0x002a_a3d8)?;
            c.g[A3][0] = Addr(frame.at(c, 0)).lw(c);
            c.g[A1][0] = c.g[S1][0];
            c.g[A0][0] = Addr(r32(c, S0).wrapping_add(SQB_HANDLE)).lw(c);
            c.g[A2][0] = sx(r32(c, S0).wrapping_add(SQB_OFFSET));
            c.g[A3][0] = sx(r32(c, S2).wrapping_add(r32(c, A3)));
            call_ptr(c, SQB_SNDSTRM_QUEUE, 0x002a_a3f0)?;
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// StreamBuffer_SetStreamParam (0x2aa448)



// ---------------------------------------------------------------------------
// StreamArray_CreateStreamEx (0x2aa870)








// ---------------------------------------------------------------------------
// StreamArray_PauseAll (0x2aac98) and StreamArray_ResumeAll (0x2aad08)








/// `StreamArray::buffers`: the pointer to the array of `StreamBuffer*` slots.
#[cfg(test)]
pub(crate) const SAQ_BUFFERS: u32 = 0x8;

/// SND lock, `SNDSTRM_GetRequestStatus` and SND unlock, as the request-state
/// wrappers call them (through the function table).
pub(crate) const SAIR_SND_LOCK: u32 = 0x003b_58a0;

pub(crate) const SAIR_SND_UNLOCK: u32 = 0x003b_58d8;

pub(crate) const SAIR_REQUEST_STATUS: u32 = 0x003b_7c40;





/// `bool StreamArray_IsRequestDone(StreamArray* self, int handle)` (0x2aaf78,
/// streamsys.cpp `cStreamSys_STREAM_IsRequestedDequeued`): true when the
/// request `handle` reports state 3 (done) or the status query failed. The
/// query runs under the SND lock: `SNDSTRM_GetRequestStatus(handle, st)`
/// fills `st[0]` with the state and returns the result in s0.
pub fn stream_array_is_request_done(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A1][0];
        call_ptr(c, SAIR_SND_LOCK, 0x002a_af8c)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, SAIR_REQUEST_STATUS, 0x002a_af98)?;
        c.g[S0][0] = c.g[V0][0];
        call_ptr(c, SAIR_SND_UNLOCK, 0x002a_afa0)?;
        c.g[V1][0] = Addr(sp(c)).lw(c);
        c.g[V0][0] = 3;
        let done = c.g[V1][0] == c.g[V0][0];
        c.g[A0][0] = 0;
        c.cycles += 2;
        if done {
            c.g[A0][0] = 1;
        } else {
            // The status query's result: below zero means failure, which
            // also counts as done.
            let failed = (c.g[S0][0] as i64) < 0;
            if failed {
                c.cycles += 2;
                c.g[A0][0] = 1;
            }
        }
        frame.restore(c, S0, 0x20);
        c.cycles += 4;
        c.g[V0][0] = c.g[A0][0];
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `bool StreamArray_IsRequestPlaying(StreamArray* self, int handle)`
/// (0x2aafd0): true when the request `handle` reports state 2 (playing) and
/// the status query did not fail. Same query as `StreamArray_IsRequestDone`.
pub fn stream_array_is_request_playing(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A1][0];
        call_ptr(c, SAIR_SND_LOCK, 0x002a_afe4)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, SAIR_REQUEST_STATUS, 0x002a_aff0)?;
        c.g[S0][0] = c.g[V0][0];
        call_ptr(c, SAIR_SND_UNLOCK, 0x002a_aff8)?;
        c.g[V1][0] = Addr(sp(c)).lw(c);
        c.g[V0][0] = 2;
        c.g[A0][0] = 0;
        if c.g[V1][0] == c.g[V0][0] {
            c.cycles += 2;
            c.g[V0][0] = ((c.g[S0][0] as i64) < 0) as u64;
            c.g[A0][0] = c.g[V0][0] ^ 0x1;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x20);
        c.g[V0][0] = c.g[A0][0];
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}









#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;



    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;






















    use ssx3_ee as ee;






    #[test]
    fn stream_buffer_get_state_matches() {
        check(
            ee::s08::f_002aa428__generated,
            stream_buffer_get_state,
            100,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a428, 0);
                c.g[A0][0] = (DATA + 0x1000) as u64;
                for i in 0..8u32 {
                    c.bus.write32(DATA + 0x1000 + 4 * i, r.next_u32() % 4);
                }
            },
        );
    }





    // ------------------------------------------------------------- streaming





    // ----------------------------------------------------------------- streams



    // -- 0x002ac7f0 BankMonitorInstance_UpdateRange --------------------------





    /// StreamBuffer_GetRequestStatus: caller's status buffer or the frame's,
    /// an unknown SND stream (status zeroed: request 0) or a known one with
    /// a request id that is negative (-8 early out) or unknown; fake lock
    /// hooks, real StreamBuffer_GetStatus / SNDSTRM_GetRequestStatus.
    #[test]
    fn stream_buffer_get_request_status_matches() {
        const SELF: u32 = DATA + 0x20_0000;
        const OUT: u32 = SELF + 0x100;
        const SCRATCH: u32 = SELF + 0x200;
        const STREAM: u32 = SELF + 0x1000;
        const REQ: u32 = SELF + 0x2000;
        check(
            ee::s08::f_002aa068__generated,
            stream_buffer_get_request_status,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a068, 4);
                c.pc = 0x002a_a068;
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(OUT);
                c.g[A2][0] = if seed % 2 == 0 { 0 } else { sx(SCRATCH) };
                // SND lock / unlock hooks.
                c.bus.write32(0x0045_0000 - 0x3b94, FAKE);
                c.bus.write32(0x0045_0000 - 0x3b90, FAKE + 0x10);
                // One stream slot.
                c.bus.write8(0x0051_0000 - 0x56d2, 1);
                c.bus.write32(0x0051_0000 - 0x5f60, STREAM);
                let id = if seed % 3 == 0 {
                    1 + r.next_u32() % 4
                } else {
                    0
                };
                c.bus.write32(SELF + 0x8, id);
                c.bus.write32(
                    STREAM + 0x124,
                    if seed % 5 == 1 { 0 } else { r.next_u32() | 1 },
                );
                c.bus.write32(STREAM + 0x11c, REQ);
                c.bus.write32(
                    REQ + 0xc,
                    if seed % 4 < 2 {
                        0x8000_0000 | r.next_u32()
                    } else {
                        r.next_u32() & 0x7fff_ffff
                    },
                );
                c.bus.write16(STREAM + 0x14, 0);
                c.bus
                    .write8(0x0051_0000 - 0x5718 + 0x176, r.next_u32() as u8);
            },
        );
    }


    /// `StreamBuffer_IsPlaying`: the fixture of
    /// `stream_buffer_get_request_status_matches` (fake lock hooks, one SND
    /// stream slot, known/unknown streams and requests), with the status
    /// word in the frame preset to 2 (playing) or junk where the real
    /// callees leave it alone.
    #[test]
    fn stream_buffer_is_playing_matches() {
        use crate::difftest::{check, SP};
        const SELF: u32 = DATA + 0x20_0000;
        const STREAM: u32 = SELF + 0x1000;
        const REQ: u32 = SELF + 0x2000;
        check(
            ee::s08::f_002aa1b8__generated,
            stream_buffer_is_playing,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a1b8, 4);
                c.pc = 0x002a_a1b8;
                c.g[A0][0] = sx(SELF);
                c.bus
                    .write32(SP - 0x20, if seed % 2 == 0 { 2 } else { r.next_u32() % 4 });
                c.bus.write32(0x0045_0000 - 0x3b94, FAKE);
                c.bus.write32(0x0045_0000 - 0x3b90, FAKE + 0x10);
                c.bus.write8(0x0051_0000 - 0x56d2, 1);
                c.bus.write32(0x0051_0000 - 0x5f60, STREAM);
                let id = if seed % 3 == 0 {
                    1 + r.next_u32() % 4
                } else {
                    0
                };
                c.bus.write32(SELF + 0x8, id);
                c.bus.write32(
                    STREAM + 0x124,
                    if seed % 5 == 1 { 0 } else { r.next_u32() | 1 },
                );
                c.bus.write32(STREAM + 0x11c, REQ);
                c.bus.write32(
                    REQ + 0xc,
                    if seed % 4 < 2 {
                        0x8000_0000 | r.next_u32()
                    } else {
                        r.next_u32() & 0x7fff_ffff
                    },
                );
                c.bus.write16(STREAM + 0x14, 0);
                c.bus
                    .write8(0x0051_0000 - 0x5718 + 0x176, r.next_u32() as u8);
            },
        );
    }




    /// StreamBuffer_GetTimeRemaining: the real StreamBuffer_GetRequestStatus
    /// chain (fake SND lock/unlock hooks, some unwinding) on one SND stream
    /// whose idle status hands request id 0 on: the request playing (head
    /// of the list: state 2, remaining time from its byte counters and the
    /// sample rate), queued behind another (state 1), inactive (state 0) or
    /// not found (state 3).
    #[test]
    fn stream_buffer_get_time_remaining_matches() {
        use crate::difftest::fakes::{machine, FAKE};
        use crate::difftest::{check, DATA};
        const SELF: u32 = DATA + 0x20_0000;
        const STREAM: u32 = SELF + 0x1000;
        const HEAD: u32 = SELF + 0x2000;
        const REQ: u32 = SELF + 0x2100;
        check(
            ssx3_ee::s08::f_002aa108__generated,
            stream_buffer_get_time_remaining,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a108, 4);
                c.pc = 0x002a_a108;
                c.g[A0][0] = sx(SELF);
                // SND lock / unlock hooks.
                c.bus.write32(0x0045_0000 - 0x3b94, FAKE);
                c.bus.write32(0x0045_0000 - 0x3b90, FAKE + 0x10);
                // One stream slot (SND stream 0), idle: status 0, request id 0.
                c.bus.write8(0x0051_0000 - 0x56d2, 1);
                c.bus.write32(0x0051_0000 - 0x5f60, STREAM);
                c.bus.write32(SELF + 0x8, 0);
                c.bus.write32(STREAM + 0x124, 0);
                c.bus
                    .write16(STREAM + 0x14, 1 + (r.next_u32() % 48000) as u16);
                c.bus
                    .write16(STREAM + 0x18, 1 + (r.next_u32() % 48000) as u16);
                c.bus
                    .write8(0x0051_0000 - 0x5718 + 0x176, r.next_u32() as u8);
                // Request list: REQ (id 0) first, behind HEAD (id 1), or absent.
                let case = seed % 4;
                let first = if case == 1 { HEAD } else { REQ };
                c.bus.write32(STREAM + 0x11c, first);
                c.bus.write32(HEAD, REQ);
                c.bus.write32(HEAD + 0xc, 1);
                c.bus.write32(REQ, 0);
                c.bus.write32(REQ + 0xc, if case == 3 { 7 } else { 0 });
                c.bus.write8(
                    REQ + 0x24,
                    if case == 2 {
                        0
                    } else {
                        1 + r.next_u32() as u8 % 4
                    },
                );
                let done = r.next_u32() & 0xf_ffff;
                c.bus.write32(REQ + 0x14, done);
                c.bus.write32(REQ + 0x18, done + (r.next_u32() & 0xf_ffff));
                c.bus.write32(REQ + 0x1c, r.next_u32() & 0xffff);
            },
        );
    }



    // -----------------------------------------------------------------------
    // BankMonitorInstance_Play.






    /// A StreamBuffer with a known, unknown or empty SND stream, with and
    /// without a request; the SND lock / unlock hooks are fakes.
    #[test]
    fn stream_buffer_get_current_request_matches() {
        use crate::difftest::fakes::{machine, FAKE};
        const SELF: u32 = DATA + 0x20_0000;
        const STREAM: u32 = DATA + 0x22_0000;
        const REQ: u32 = DATA + 0x24_0000;
        check(
            ee::s08::f_002aa210__generated,
            stream_buffer_get_current_request,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a210, 2);
                c.pc = 0x002a_a210;
                c.bus.write32(0x0045_0000 - 0x3b94, FAKE);
                c.bus.write32(0x0045_0000 - 0x3b90, FAKE + 0x10);
                c.bus.write8(0x0051_0000 - 0x56d2, 1);
                c.bus.write32(0x0051_0000 - 0x5f60, STREAM);
                let id = if seed % 3 == 0 {
                    1 + r.next_u32() % 4
                } else {
                    0
                };
                c.bus.write32(SELF + 0x8, id);
                c.bus.write32(
                    STREAM + 0x124,
                    if seed % 3 == 1 { 0 } else { r.next_u32() | 1 },
                );
                c.bus.write32(STREAM + 0x11c, REQ);
                c.bus.write32(REQ + 0xc, r.next_u32());
                c.bus.write16(STREAM + 0x14, 0);
                c.bus
                    .write8(0x0051_0000 - 0x5718 + 0x176, r.next_u32() as u8);
                c.g[A0][0] = sx(SELF);
            },
        );
    }

    pub(crate) use crate::game::lib::snd::tests::snd_world;

    /// `StreamBuffer_Queue`: the real `SNDSTRM_Queue` takes its "no such
    /// stream" short path (no stream table); handles positive and negative.
    #[test]
    fn stream_buffer_queue_matches() {
        check(
            ee::s08::f_002aa320__generated,
            stream_buffer_queue,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2aa320, 0);
                let this = DATA;
                // (The big-file branch is not exercised: it runs the
                // `BigFile_FindEntry` dispatcher, whose zeroed-data path
                // could not be bounded.)
                c.bus.write32(this + STREAM_BUFFER_BIG, 0);
                let handle = if seed % 3 == 0 {
                    0xffff_ffff
                } else {
                    r.next_u32() % 0x100
                };
                c.bus.write32(this + STREAM_BUFFER_HANDLE, handle);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(DATA + 0x1_8000);
                c.g[A2][0] = sx(DATA + 0x1_9000);
                c.g[A3][0] = (r.next_u32() % 0x4000) as u64;
                c.pc = 0x002a_a320;
            },
        );
    }

    // ------------------------------------------------------ StreamArray_Queue


    // ------------------------------------------------ StreamBuffer_SetPitch


    // ------------------------------------------------ SoundRequest_SetStream





    use std::sync::atomic::AtomicUsize;

    /// The fakes' gate word and the fixture objects, clear of the fakes' call
    /// log (`DATA + 0x10_0000`) and pointer range (`DATA .. DATA + 0x4_0000`).
    pub(crate) const OC775_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC775_MAGIC: u32 = 0x4f43_3737 + 5;

    pub(crate) const OC775_OBJ: u32 = DATA + 0x30_0000;

    /// Gated fakes for the callees that have an override slot.
    macro_rules! oc775_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC775_CTRL) != OC775_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            fn oc775_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc775_fakes!(
        (
            oc775_fake_002aa7f0,
            OC775_PREV_002AA7F0,
            ee::s08::OVERRIDE_002AA7F0,
            ee::s08::f_002aa7f0__generated,
            0x002a_a7f0
        ),
        (
            oc775_fake_002ade88,
            OC775_PREV_002ADE88,
            ee::s08::OVERRIDE_002ADE88,
            ee::s08::f_002ade88__generated,
            0x002a_de88
        ),
        (
            oc775_fake_00317e30,
            OC775_PREV_00317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc775_fake_003b5a28,
            OC775_PREV_003B5A28,
            ee::s13::OVERRIDE_003B5A28,
            ee::s13::f_003b5a28__generated,
            0x003b_5a28
        ),
        (
            oc775_fake_002948a0,
            OC775_PREV_002948A0,
            ee::s07::OVERRIDE_002948A0,
            ee::s07::f_002948a0__generated,
            0x0029_48a0
        ),
        (
            oc775_fake_002a4590,
            OC775_PREV_002A4590,
            ee::s08::OVERRIDE_002A4590,
            ee::s08::f_002a4590__generated,
            0x002a_4590
        ),
        (
            oc775_fake_00287968,
            OC775_PREV_00287968,
            ee::s07::OVERRIDE_00287968,
            ee::s07::f_00287968__generated,
            0x0028_7968
        ),
        (
            oc775_fake_002b0e60,
            OC775_PREV_002B0E60,
            ee::s08::OVERRIDE_002B0E60,
            ee::s08::f_002b0e60__generated,
            0x002b_0e60
        ),
        (
            oc775_fake_00317530,
            OC775_PREV_00317530,
            ee::s10::OVERRIDE_00317530,
            ee::s10::f_00317530__generated,
            0x0031_7530
        ),
        (
            oc775_fake_00317550,
            OC775_PREV_00317550,
            ee::s10::OVERRIDE_00317550,
            ee::s10::f_00317550__generated,
            0x0031_7550
        ),
        (
            oc775_fake_0014dc80,
            OC775_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc775_fake_0014dd58,
            OC775_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc775_fake_0014bd78,
            OC775_PREV_0014BD78,
            ee::s01::OVERRIDE_0014BD78,
            ee::s01::f_0014bd78__generated,
            0x0014_bd78
        ),
        (
            oc775_fake_0014af10,
            OC775_PREV_0014AF10,
            ee::s01::OVERRIDE_0014AF10,
            ee::s01::f_0014af10__generated,
            0x0014_af10
        ),
        (
            oc775_fake_00397c40,
            OC775_PREV_00397C40,
            ee::s13::OVERRIDE_00397C40,
            ee::s13::f_00397c40__generated,
            0x0039_7c40
        ),
        (
            oc775_fake_001a2b00,
            OC775_PREV_001A2B00,
            ee::s03::OVERRIDE_001A2B00,
            ee::s03::f_001a2b00__generated,
            0x001a_2b00
        ),
        (
            oc775_fake_0019ce68,
            OC775_PREV_0019CE68,
            ee::s03::OVERRIDE_0019CE68,
            ee::s03::f_0019ce68__generated,
            0x0019_ce68
        ),
        (
            oc775_fake_001a0498,
            OC775_PREV_001A0498,
            ee::s03::OVERRIDE_001A0498,
            ee::s03::f_001a0498__generated,
            0x001a_0498
        ),
        (
            oc775_fake_00317d70,
            OC775_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc775_fake_001a0720,
            OC775_PREV_001A0720,
            ee::s03::OVERRIDE_001A0720,
            ee::s03::f_001a0720__generated,
            0x001a_0720
        ),
        (
            oc775_fake_001a2e20,
            OC775_PREV_001A2E20,
            ee::s03::OVERRIDE_001A2E20,
            ee::s03::f_001a2e20__generated,
            0x001a_2e20
        ),
        (
            oc775_fake_0028b180,
            OC775_PREV_0028B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc775_fake_003de670,
            OC775_PREV_003DE670,
            ee::s14::OVERRIDE_003DE670,
            ee::s14::f_003de670__generated,
            0x003d_e670
        ),
        (
            oc775_fake_00391708,
            OC775_PREV_00391708,
            ee::s12::OVERRIDE_00391708,
            ee::s12::f_00391708__generated,
            0x0039_1708
        ),
    );



    /// `Font_ctor` (already hand-written in `lightman`): default UV transforms
    /// and colours into a random font object, then `Font_Load` (a gated
    /// fake, unwinding on some seeds).
    #[test]
    fn font_ctor_matches() {
        oc775_install_fakes();
        check(
            ee::s12::f_003915e8__generated,
            crate::game::render::lightman::font_ctor,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x775d, 1);
                c.bus.write32(OC775_CTRL, OC775_MAGIC);
                for w in 0..0x20u32 {
                    c.bus.write32(OC775_OBJ + 4 * w, r.next_u32());
                }
                c.g[A0][0] = sx(OC775_OBJ);
                c.g[A1][0] = sx(DATA + 0x20_0000);
                c.g[A2][0] = (seed % 3) as u64;
            },
        );
    }






    /// Gate word of this test's callee fakes (in the machine's own RAM).
    const FL_CTRL: u32 = DATA + 0x38_0000;

    const FL_MAGIC: u32 = 0x0815_f1a0;

    /// Every callee of the function under test; all are faked (the real
    /// chains reach the disc loader and the state constructors, which run
    /// away on test data).
    const FL_ADDRS: [u32; 17] = [
        0x0031_7530,
        0x0031_7550,
        0x0014_dc80,
        0x0014_dd58,
        0x0014_bd78,
        0x0014_af10,
        0x0039_7c40,
        0x001a_2b00,
        0x0019_ce68,
        0x001a_0498,
        0x0031_7d70,
        0x001a_0720,
        0x001a_2e20,
        0x0038_acd0,
        0x0028_b180,
        0x0028_5fb0,
        0x002c_6e98,
    ];

    fn fl_idx(addr: u32) -> u32 {
        FL_ADDRS
            .iter()
            .position(|&a| a == addr)
            .expect("fake address") as u32
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns a
    /// small number (the allocator, constructors and library lookups keep
    /// the fake's pointer), or 0 for the calls the fixture's per-callee mask
    /// picks (bit n = nth call of that callee: a failed allocation, a
    /// missing object).
    fn fl_fake_call(c: &mut Cpu, addr: u32) {
        let i = fl_idx(addr);
        let (mask, count) = (FL_CTRL + 0x100 + 4 * i, FL_CTRL + 0x300 + 4 * i);
        let n = c.bus.read32(count);
        c.bus.write32(count, n.wrapping_add(1));
        let zm = c.bus.read32(mask);
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let zero = n < 32 && zm >> n & 1 != 0;
        if zero {
            c.g[V0][0] = 0;
        } else if !matches!(
            addr,
            0x0014_dc80 | 0x0014_dd58 | 0x0031_7d70 | 0x0028_b180 | 0x001a_0720 | 0x001a_2e20
        ) {
            c.g[V0][0] >>= 4;
            c.g[V0][0] &= 3;
        }
    }

    macro_rules! fl_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(FL_CTRL) != FL_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fl_fake_call(c, $addr);
                }
            )*
            fn fl_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    fl_fakes!(
        (
            fl_fk_00317530,
            FL_PREV_00317530,
            ee::s10::OVERRIDE_00317530,
            ee::s10::f_00317530__generated,
            0x0031_7530
        ),
        (
            fl_fk_00317550,
            FL_PREV_00317550,
            ee::s10::OVERRIDE_00317550,
            ee::s10::f_00317550__generated,
            0x0031_7550
        ),
        (
            fl_fk_0014dc80,
            FL_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            fl_fk_0014dd58,
            FL_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            fl_fk_0014bd78,
            FL_PREV_0014BD78,
            ee::s01::OVERRIDE_0014BD78,
            ee::s01::f_0014bd78__generated,
            0x0014_bd78
        ),
        (
            fl_fk_0014af10,
            FL_PREV_0014AF10,
            ee::s01::OVERRIDE_0014AF10,
            ee::s01::f_0014af10__generated,
            0x0014_af10
        ),
        (
            fl_fk_00397c40,
            FL_PREV_00397C40,
            ee::s13::OVERRIDE_00397C40,
            ee::s13::f_00397c40__generated,
            0x0039_7c40
        ),
        (
            fl_fk_001a2b00,
            FL_PREV_001A2B00,
            ee::s03::OVERRIDE_001A2B00,
            ee::s03::f_001a2b00__generated,
            0x001a_2b00
        ),
        (
            fl_fk_0019ce68,
            FL_PREV_0019CE68,
            ee::s03::OVERRIDE_0019CE68,
            ee::s03::f_0019ce68__generated,
            0x0019_ce68
        ),
        (
            fl_fk_001a0498,
            FL_PREV_001A0498,
            ee::s03::OVERRIDE_001A0498,
            ee::s03::f_001a0498__generated,
            0x001a_0498
        ),
        (
            fl_fk_00317d70,
            FL_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            fl_fk_001a0720,
            FL_PREV_001A0720,
            ee::s03::OVERRIDE_001A0720,
            ee::s03::f_001a0720__generated,
            0x001a_0720
        ),
        (
            fl_fk_001a2e20,
            FL_PREV_001A2E20,
            ee::s03::OVERRIDE_001A2E20,
            ee::s03::f_001a2e20__generated,
            0x001a_2e20
        ),
        (
            fl_fk_0038acd0,
            FL_PREV_0038ACD0,
            ee::s12::OVERRIDE_0038ACD0,
            ee::s12::f_0038acd0__generated,
            0x0038_acd0
        ),
        (
            fl_fk_0028b180,
            FL_PREV_0028B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            fl_fk_00285fb0,
            FL_PREV_00285FB0,
            ee::s07::OVERRIDE_00285FB0,
            ee::s07::f_00285fb0__generated,
            0x0028_5fb0
        ),
        (
            fl_fk_002c6e98,
            FL_PREV_002C6E98,
            ee::s08::OVERRIDE_002C6E98,
            ee::s08::f_002c6e98__generated,
            0x002c_6e98
        ),
    );

    /// Arm the fakes and give each callee a random call mask (none, all, or
    /// random bits, by seed and callee).
    fn fl_arm(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fl_install_fakes();
        c.bus.write32(FL_CTRL, FL_MAGIC);
        for i in 0..FL_ADDRS.len() as u32 {
            let z = match (seed / 5 + i) % 5 {
                0 | 1 => 0,
                2 => u32::MAX,
                _ => r.next_u32(),
            };
            c.bus.write32(FL_CTRL + 0x100 + 4 * i, z);
        }
    }

    /// The fixture of `FEModule_Load`: the module object with a valid UI
    /// object at `+0xc`, the progress object (`gp+0x2a74`), the engine
    /// (`gp-0x854`) and the world (`gp-0x848`) with fake-method vtables, and
    /// the locale object (`world+0x8c`) whose language byte and loaded-table
    /// slots vary by seed (the real, unslotted `FELocale_LoadFETables` runs
    /// on it; its allocation and string table load are faked).
    fn fl_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) {
        let mut r = machine(c, seed, salt, calls);
        crate::difftest::elf_image(c);
        fl_arm(c, &mut r, seed);
        let g = |off: u32| GAME_GP - off;
        let this = DATA + 0x30_0000;
        fill(c, &mut r, this, 0x40);
        let ui = DATA + 0x30_1000;
        fill(c, &mut r, ui, 0x20);
        c.bus.write32(this + 0xc, ui);
        c.bus.write32(GAME_GP + 0x2a74, DATA + 0x30_2000);
        let (engine, evt) = (DATA + 0x30_4000, DATA + 0x30_5000);
        c.bus.write32(g(0x854), engine);
        c.bus.write32(engine + 0x10d8, evt);
        c.bus.write16(evt + 0x160, (r.next_u32() & 0x70) as u16);
        c.bus.write32(evt + 0x164, FAKE);
        let (world, locale, cam, cam_vt) = (
            DATA + 0x31_0000,
            DATA + 0x32_0000,
            DATA + 0x31_1000,
            DATA + 0x31_2000,
        );
        c.bus.write32(g(0x848), world);
        c.bus.write32(world + 0x8c, locale);
        c.bus.write32(world + 0x88, r.next_u32());
        c.bus.write32(world + 0x7c, cam);
        c.bus.write32(cam + 0xa0, cam_vt);
        c.bus.write16(cam_vt + 0x18, 0);
        c.bus.write32(cam_vt + 0x1c, FAKE);
        for i in 0..8 {
            c.bus.write32(
                locale + 8 + 4 * i,
                if (seed / 5 + i) % 3 == 0 {
                    DATA + 0x32_1000
                } else {
                    0
                },
            );
        }
        c.bus
            .write8(locale + 1, [0u8, 1, 2, 3, 4, 9][(seed % 6) as usize]);
        c.g[A0][0] = sx(this);
        c.pc = 0x001a_1ec0;
    }


    /// Several distinct paths (cycle totals) are taken over the seeds.
    #[test]
    fn fe_module_load_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = crate::difftest::fresh();
            fl_fixture(&mut c, seed, 0x1a1ec0, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s03::f_001a1ec0__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 5, "only {} paths: {seen:?}", seen.len());
    }

    use std::ptr::addr_of_mut;

    /// Gate of this module's fakes: a word in the machine's RAM, written by
    /// the fixtures that want the fakes to answer (else the previous body runs).
    pub(crate) const OC1036_CTRL: u32 = DATA + 0x2e_8000;

    pub(crate) const OC1036_MAGIC: u32 = 0x1036_c0de;

    pub(crate) static OC1036_PREV_FREE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1036_PREV_DELETE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1036_PREV_SNDSTRM_CREATE: AtomicUsize = AtomicUsize::new(0);

    /// `EA_MemFree` (0x317e98): records the call and returns.
    pub(crate) fn oc1036_fake_free(c: &mut Cpu) {
        if c.bus.read32(OC1036_CTRL) != OC1036_MAGIC {
            return fakes::fall_back(c, &OC1036_PREV_FREE, ee::s10::f_00317e98__generated);
        }
        fakes::fake_call(c, 0x0031_7e98);
    }

    /// `__builtin_delete` (0x317e50): records the call and returns.
    pub(crate) fn oc1036_fake_delete(c: &mut Cpu) {
        if c.bus.read32(OC1036_CTRL) != OC1036_MAGIC {
            return fakes::fall_back(c, &OC1036_PREV_DELETE, ee::s10::f_00317e50__generated);
        }
        fakes::fake_call(c, 0x0031_7e50);
    }

    /// `SNDSTRM_Create` (0x3b7818): records the call and returns.
    pub(crate) fn oc1036_fake_sndstrm_create(c: &mut Cpu) {
        if c.bus.read32(OC1036_CTRL) != OC1036_MAGIC {
            return fakes::fall_back(
                c,
                &OC1036_PREV_SNDSTRM_CREATE,
                ee::s13::f_003b7818__generated,
            );
        }
        fakes::fake_call(c, 0x003b_7818);
    }

    /// Install the gated fakes (once per process).
    pub(crate) fn oc1036_install() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc1036_fake_free,
            &OC1036_PREV_FREE,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            oc1036_fake_delete,
            &OC1036_PREV_DELETE,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B7818),
            oc1036_fake_sndstrm_create,
            &OC1036_PREV_SNDSTRM_CREATE,
        );
    }

    pub(crate) fn oc1036_gate_on(c: &mut Cpu) {
        c.bus.write32(OC1036_CTRL, OC1036_MAGIC);
    }

    /// The stream object of the status readers, its stream slot and request.
    pub(crate) const SELF: u32 = DATA + 0x20_0000;

    pub(crate) const STREAM: u32 = SELF + 0x1000;

    pub(crate) const REQ: u32 = SELF + 0x2000;

    /// The status readers' world (as the GetStatus / GetRequestStatus tests):
    /// SND lock hooks, one stream slot whose request list holds `REQ`. The
    /// request is playing on even seeds (state byte 2), else another state.
    pub(crate) fn stream_world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(0x0045_0000 - 0x3b94, FAKE);
        c.bus.write32(0x0045_0000 - 0x3b90, FAKE + 0x10);
        c.bus.write8(0x0051_0000 - 0x56d2, 1);
        c.bus.write32(0x0051_0000 - 0x5f60, STREAM);
        let id = if seed % 3 == 0 {
            1 + r.next_u32() % 4
        } else {
            0
        };
        c.bus.write32(SELF + 0x8, id);
        c.bus.write32(
            STREAM + 0x124,
            if seed % 5 == 1 { 0 } else { r.next_u32() | 1 },
        );
        c.bus.write32(STREAM + 0x11c, REQ);
        c.bus.write32(REQ, 0);
        c.bus.write32(
            REQ + 0xc,
            if seed % 4 < 2 {
                0x8000_0000 | r.next_u32()
            } else {
                r.next_u32() & 0x7fff_ffff
            },
        );
        c.bus.write8(
            REQ + 0x24,
            if seed % 2 == 0 {
                2
            } else {
                1 + (r.next_u32() % 4) as u8
            },
        );
        c.bus
            .write16(STREAM + 0x14, 1 + (r.next_u32() % 48000) as u16);
        c.bus
            .write16(STREAM + 0x18, 1 + (r.next_u32() % 48000) as u16);
        let done = r.next_u32() & 0xf_ffff;
        c.bus.write32(REQ + 0x14, done);
        c.bus.write32(REQ + 0x18, done + (r.next_u32() & 0xf_ffff));
        c.bus.write32(REQ + 0x1c, r.next_u32() & 0xffff);
        c.bus
            .write8(0x0051_0000 - 0x5718 + 0x176, r.next_u32() as u8);
    }

    #[test]
    fn stream_buffer_get_request_position_matches() {
        check(
            ee::s08::f_002aa0c0__generated,
            stream_buffer_get_request_position,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a0c0, 4);
                c.pc = 0x002a_a0c0;
                c.g[A0][0] = sx(SELF);
                stream_world(c, &mut r, seed);
            },
        );
    }

    #[test]
    fn stream_buffer_has_buffered_matches() {
        check(
            ee::s08::f_002aa150__generated,
            stream_buffer_has_buffered,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a150, 4);
                c.pc = 0x002a_a150;
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(if seed % 2 == 0 {
                    r.next_u32() % 4
                } else {
                    r.next_u32()
                });
                stream_world(c, &mut r, seed);
            },
        );
    }

    #[test]
    fn stream_buffer_is_request_pending_matches() {
        check(
            ee::s08::f_002aa188__generated,
            stream_buffer_is_request_pending,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a188, 4);
                c.pc = 0x002a_a188;
                c.g[A0][0] = sx(SELF);
                stream_world(c, &mut r, seed);
            },
        );
    }

    #[test]
    fn stream_buffer_clear_prebuffer_matches() {
        oc1036_install();
        check(
            ee::s08::f_002aa1e8__generated,
            stream_buffer_clear_prebuffer,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a1e8, 4);
                oc1036_gate_on(c);
                c.pc = 0x002a_a1e8;
                c.g[A0][0] = sx(SELF);
                stream_world(c, &mut r, seed);
            },
        );
    }



    /// StreamBuffer_GetRequestLength: the request status on one SND stream
    /// slot (as the time-remaining test sets it up), with the request's state
    /// 2 (playing) on about a quarter of the seeds and idle, unknown or
    /// zero-state requests on the others: the sum of the two lengths, or 0.
    #[test]
    fn stream_buffer_get_request_length_matches() {
        const SELF: u32 = DATA + 0x20_0000;
        const STREAM: u32 = SELF + 0x1000;
        const REQ: u32 = SELF + 0x2100;
        check(
            ee::s08::f_002aa260__generated,
            stream_buffer_get_request_length,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a260, 4);
                c.pc = 0x002a_a260;
                c.g[A0][0] = sx(SELF);
                // SND lock / unlock hooks.
                c.bus.write32(0x0045_0000 - 0x3b94, FAKE);
                c.bus.write32(0x0045_0000 - 0x3b90, FAKE + 0x10);
                // One stream slot (SND stream 0).
                c.bus.write8(0x0051_0000 - 0x56d2, 1);
                c.bus.write32(0x0051_0000 - 0x5f60, STREAM);
                c.bus.write32(SELF + SBP_HANDLE, 0);
                c.bus.write32(STREAM + 0x124, 0);
                c.bus
                    .write16(STREAM + 0x14, 1 + (r.next_u32() % 48000) as u16);
                c.bus
                    .write16(STREAM + 0x18, 1 + (r.next_u32() % 48000) as u16);
                c.bus
                    .write8(0x0051_0000 - 0x5718 + 0x176, r.next_u32() as u8);
                c.bus.write32(STREAM + 0x11c, REQ);
                let case = seed % 4;
                c.bus.write32(REQ, 0);
                c.bus.write32(REQ + 0xc, if case == 3 { 7 } else { 0 });
                let state = match case {
                    1 => 2,
                    2 => 0,
                    _ => 1 + r.next_u32() as u8 % 4,
                };
                c.bus.write8(REQ + 0x24, state);
                let done = r.next_u32() & 0xf_ffff;
                c.bus.write32(REQ + 0x14, done);
                c.bus.write32(REQ + 0x18, done + (r.next_u32() & 0xf_ffff));
                c.bus.write32(REQ + 0x1c, r.next_u32() & 0xffff);
            },
        );
    }



    /// StreamBuffer_QueueFromBig, the no-decoder path (+0x74 zero): returns 0
    /// after the frame is restored. The decoder path runs the big-file lookup
    /// (BigFile_FindEntry), which cannot be bounded on zeroed data (as in
    /// stream_buffer_queue_matches), so it is not exercised here.
    #[test]
    fn stream_buffer_queue_from_big_matches() {
        check(
            ee::s08::f_002aa398__generated,
            stream_buffer_queue_from_big,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_a398, 0);
                c.pc = 0x002a_a398;
                let sb = DATA + 0x100;
                c.bus.write32(sb + SQB_DECODER, 0);
                c.bus.write32(sb + SQB_HANDLE, r.next_u32());
                c.bus.write32(sb + SQB_OFFSET, r.next_u32());
                c.g[A0][0] = sx(sb);
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = (r.next_u32() % 0x4000) as u64;
            },
        );
    }


    /// The stream array of every fixture (its list at `LIST`, the buffer
    /// every slot points at, one SND stream with one request).
    pub(crate) const ARRAY: u32 = DATA + 0x20_0000;

    pub(crate) const LIST: u32 = ARRAY + 0x40;

    pub(crate) const BUFFER: u32 = ARRAY + 0x400;

    pub(crate) const STREAM_2: u32 = ARRAY + 0x1000;

    pub(crate) const REQ_2: u32 = ARRAY + 0x2000;

    /// `StreamBuffer::stream` (the SND stream id) and `StreamBuffer::dec`
    /// (the decoder: null takes the short path of `QueueFromBig`).
    pub(crate) const BUFFER_STREAM: u32 = 0x8;

    pub(crate) const BUFFER_DEC: u32 = 0x74;

    /// The stream fixture of the `StreamBuffer_IsPlaying` test: the SND lock
    /// hooks are fakes, one live SND stream with one request (handle at
    /// `REQ + 0xc`), and every array slot holds `BUFFER` except `empty`.
    pub(crate) fn stream_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, empty: Option<u32>) {
        c.bus.write32(ARRAY + SAQ_BUFFERS, LIST);
        for i in 0..4u32 {
            let entry = if empty == Some(i) { 0 } else { BUFFER };
            c.bus.write32(LIST + 4 * i, entry);
        }
        let id = if seed % 3 == 0 {
            1 + r.next_u32() % 4
        } else {
            0
        };
        c.bus.write32(BUFFER + BUFFER_STREAM, id);
        c.bus.write32(BUFFER + BUFFER_DEC, 0);
        c.bus.write32(0x0045_0000 - 0x3b94, FAKE);
        c.bus.write32(0x0045_0000 - 0x3b90, FAKE + 0x10);
        c.bus.write8(0x0051_0000 - 0x56d2, 1);
        c.bus.write32(0x0051_0000 - 0x5f60, STREAM_2);
        c.bus.write32(
            STREAM_2 + 0x124,
            if seed % 5 == 1 { 0 } else { r.next_u32() | 1 },
        );
        c.bus.write32(STREAM_2 + 0x11c, REQ_2);
        c.bus.write32(
            REQ_2 + 0xc,
            if seed % 6 < 3 {
                0x8000_0000 | r.next_u32()
            } else {
                r.next_u32() % 4
            },
        );
        c.bus.write16(STREAM_2 + 0x14, 0);
        c.bus
            .write8(0x0051_0000 - 0x5718 + 0x176, r.next_u32() as u8);
    }

    /// A request handle: the fixture's request (found) or a random one.
    pub(crate) fn handle(c: &mut Cpu, r: &mut Rng, seed: u32) -> u64 {
        let h = if seed % 4 == 0 {
            r.next_u32()
        } else {
            c.bus.read32(REQ_2 + 0xc)
        };
        h as i32 as i64 as u64
    }

    use crate::game::mem::memstd::tests::norm_miss;

    /// Our stream fixture (kept for the ported-libs tests below): plants
    /// the stream pointer at `SND_STREAMS` with handle-less-vs-backed
    /// (`+0x124`), request (`+0x11c`) and buffered (`+0x14`) steering.
    pub(crate) fn stream_fixture_2(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        const SELF: u32 = DATA + 0x20_0000;
        const STREAM: u32 = SELF + 0x1000;
        const REQ: u32 = SELF + 0x2000;
        c.bus.write32(0x0045_0000 - 0x3b94, FAKE);
        c.bus.write32(0x0045_0000 - 0x3b90, FAKE + 0x10);
        c.bus.write8(0x0051_0000 - 0x56d2, 1);
        c.bus.write32(0x0051_0000 - 0x5f60, STREAM);
        let id = if seed % 3 == 0 {
            1 + r.next_u32() % 4
        } else {
            0
        };
        c.bus.write32(SELF + SB_STREAM, id);
        c.bus.write32(
            STREAM + 0x124,
            if seed % 3 == 1 { 0 } else { r.next_u32() | 1 },
        );
        c.bus.write32(STREAM + 0x11c, REQ);
        c.bus.write32(REQ + 0xc, r.next_u32());
        c.bus.write16(STREAM + 0x14, 0);
        c.bus
            .write8(0x0051_0000 - 0x5718 + 0x176, r.next_u32() as u8);
        SELF
    }


    /// Steer the request the status callees resolve.
    pub(crate) fn request_steering_2(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const REQ: u32 = DATA + 0x20_0000 + 0x2000;
        c.bus.write32(
            REQ + 0xc,
            match seed % 3 {
                0 => 0,
                1 => 0x8000_0000 | r.next_u32(),
                _ => r.next_u32() & 0x7fff_ffff,
            },
        );
        c.bus.write8(REQ + 0x24, ((seed / 3) % 2) as u8 * 0x11);
        c.bus.write8(DATA + 0x5024, ((seed / 6) % 2) as u8 * 0x22);
    }






    #[test]
    fn stream_array_is_request_done_matches() {
        check(
            ee::s08::f_002aaf78__generated,
            stream_array_is_request_done,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_af78, 4);
                c.pc = 0x002a_af78;
                stream_fixture(c, &mut r, seed, None);
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = handle(c, &mut r, seed);
            },
        );
    }

    #[test]
    fn stream_array_is_request_playing_matches() {
        check(
            ee::s08::f_002aafd0__generated,
            stream_array_is_request_playing,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_afd0, 4);
                c.pc = 0x002a_afd0;
                stream_fixture(c, &mut r, seed, None);
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = handle(c, &mut r, seed);
            },
        );
    }



    /// Gate word magic of the fakes below (written into the machine's RAM).
    pub(crate) const OC1045_MAGIC: u32 = 0x1045_c0de;

    /// Fake k keeps its gate, call counter and forced results in its own
    /// block of machine RAM (never in statics).
    pub(crate) const OC1045_BASE: u32 = DATA + 0x20_0000;

    pub(crate) fn oc1045_gate(k: u32) -> u32 {
        OC1045_BASE + k * 0x1000
    }

    /// Arm fake `k`: gate on, counter zero, forced results for its first calls.
    pub(crate) fn oc1045_arm(c: &mut Cpu, k: u32, results: &[u32]) {
        let g = oc1045_gate(k);
        c.bus.write32(g, OC1045_MAGIC);
        c.bus.write32(g + 4, 0);
        for (i, v) in results.iter().enumerate() {
            c.bus.write32(g + 0x100 + 4 * (i as u32), *v);
        }
    }

    /// Take fake `k`'s next call number and its forced result (0 after the
    /// armed results run out).
    pub(crate) fn oc1045_next(c: &mut Cpu, k: u32) -> u32 {
        let g = oc1045_gate(k);
        let n = c.bus.read32(g + 4);
        c.bus.write32(g + 4, n + 1);
        if n < 16 {
            c.bus.read32(g + 0x100 + 4 * n)
        } else {
            0
        }
    }

    /// A callee fake for an override slot. Gate off: the body the slot held
    /// when the fake was hooked. Gate on: a forced result in v0, return to ra.
    macro_rules! oc1045_fake {
        ($fake:ident, $prev:ident, $k:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(oc1045_gate($k)) != OC1045_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let v = oc1045_next(c, $k);
                c.g[V0][0] = sx(v);
                c.cycles += 4;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    oc1045_fake!(
        oc1045_fake_stream_param,
        OC1045_PREV_STREAM_PARAM,
        0,
        ee::s08::f_002aa448__generated
    );

    oc1045_fake!(
        oc1045_fake_poll,
        OC1045_PREV_POLL,
        1,
        ee::s08::f_002abb80__generated
    );

    oc1045_fake!(
        oc1045_fake_pitch,
        OC1045_PREV_PITCH,
        2,
        ee::s08::f_002abe78__generated
    );

    oc1045_fake!(
        oc1045_fake_volume,
        OC1045_PREV_VOLUME,
        3,
        ee::s08::f_002abf60__generated
    );

    oc1045_fake!(
        oc1045_fake_seqpause,
        OC1045_PREV_SEQPAUSE,
        4,
        ee::s13::f_003b9d00__generated
    );

    oc1045_fake!(
        oc1045_fake_inst_dtor,
        OC1045_PREV_INST_DTOR,
        5,
        ee::s08::f_002aba18__generated
    );

    oc1045_fake!(
        oc1045_fake_base_dtor,
        OC1045_PREV_BASE_DTOR,
        6,
        ee::s08::f_002adac8__generated
    );

    oc1045_fake!(
        oc1045_fake_sm_dtor,
        OC1045_PREV_SM_DTOR,
        7,
        ee::s08::f_002adee8__generated
    );

    oc1045_fake!(
        oc1045_fake_table_a,
        OC1045_PREV_TABLE_A,
        8,
        ee::s10::f_00317e98__generated
    );

    oc1045_fake!(
        oc1045_fake_table_b,
        OC1045_PREV_TABLE_B,
        9,
        ee::s10::f_00317e50__generated
    );

    oc1045_fake!(
        oc1045_fake_find,
        OC1045_PREV_FIND,
        10,
        ee::s08::f_002ad550__generated
    );

    oc1045_fake!(
        oc1045_fake_fade,
        OC1045_PREV_FADE,
        11,
        ee::s08::f_002acb80__generated
    );

    /// Hook every fake once per process (gates are off unless a test arms them).
    pub(crate) fn oc1045_hook_all() {
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AA448),
            oc1045_fake_stream_param,
            &OC1045_PREV_STREAM_PARAM,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002ABB80),
            oc1045_fake_poll,
            &OC1045_PREV_POLL,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002ABE78),
            oc1045_fake_pitch,
            &OC1045_PREV_PITCH,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002ABF60),
            oc1045_fake_volume,
            &OC1045_PREV_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B9D00),
            oc1045_fake_seqpause,
            &OC1045_PREV_SEQPAUSE,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002ABA18),
            oc1045_fake_inst_dtor,
            &OC1045_PREV_INST_DTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002ADAC8),
            oc1045_fake_base_dtor,
            &OC1045_PREV_BASE_DTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002ADEE8),
            oc1045_fake_sm_dtor,
            &OC1045_PREV_SM_DTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc1045_fake_table_a,
            &OC1045_PREV_TABLE_A,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            oc1045_fake_table_b,
            &OC1045_PREV_TABLE_B,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AD550),
            oc1045_fake_find,
            &OC1045_PREV_FIND,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002ACB80),
            oc1045_fake_fade,
            &OC1045_PREV_FADE,
        );
    }




    // ---------- Stream coverage for the ported libs ----------
    // Our stream tests, renamed with `_live` (live-fixture stream), run
    // against main's bodies. Keepers pin paths or assert properties
    // main's tests do not cover.

    use crate::difftest::events::driven;

    use crate::difftest::require_paths;

    driven!(pause_live_gen, ee::s08::f_002aac98__generated);

    

    driven!(resume_live_gen, ee::s08::f_002aad08__generated);







    /// `StreamBuffer_QueueFromBig`: no entry reads 0; a live entry runs the
    /// real find-and-queue.
    #[test]
    fn stream_buffer_queue_from_big_live_matches() {
        check(
            ee::s08::f_002aa398__generated,
            stream_buffer_queue_from_big,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x002a_a398, 0);
                c.hooks.miss = norm_miss;
                let this = stream_fixture_2(c, &mut r, seed);
                snd_world(c, &mut r, true);
                c.bus.write32(this + 0x14, 0xaaaa_0000 + seed);
                c.bus.write32(
                    this + 0x74,
                    match seed % 3 {
                        0 => 0,
                        1 => 0xbbbb_0000 + seed,
                        _ => 0,
                    },
                );
                c.g[A0][0] = this as u64;
                c.g[A1][0] = [0u64, 0x100, 0xffff_ffff][seed as usize % 3];
                c.g[A2][0] = [0u64, 1, 0xabcd_0000][seed as usize % 3];
                c.g[A3][0] = (seed % 2) as u64;
                c.g[T0][0] = (seed % 3) as u64;
                c.pc = 0x002a_a398;
            },
        );
        require_paths(
            ee::s08::f_002aa398__generated,
            60,
            &[18, 291],
            &|c, seed| {
                let mut r = machine(c, seed, 0x002a_a398, 0);
                c.hooks.miss = norm_miss;
                let this = stream_fixture_2(c, &mut r, seed);
                snd_world(c, &mut r, true);
                c.bus.write32(this + 0x14, 0xaaaa_0000 + seed);
                c.bus.write32(
                    this + 0x74,
                    match seed % 3 {
                        0 => 0,
                        1 => 0xbbbb_0000 + seed,
                        _ => 0,
                    },
                );
                c.g[A0][0] = this as u64;
                c.g[A1][0] = [0u64, 0x100, 0xffff_ffff][seed as usize % 3];
                c.g[A2][0] = [0u64, 1, 0xabcd_0000][seed as usize % 3];
                c.g[A3][0] = (seed % 2) as u64;
                c.g[T0][0] = (seed % 3) as u64;
                c.pc = 0x002a_a398;
            },
        );
    }

    /// `StreamBuffer_GetRequestLength`: the summed words as a float when the
    /// status is 2, else the constant 2.
    #[test]
    fn stream_buffer_get_request_length_live_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, seed, 0x002a_a260, 0);
            c.hooks.miss = norm_miss;
            snd_world(c, &mut r, true);
            // Plant the fixture stream after the world, so the
            // request steering below steers a live request.
            let this = stream_fixture_2(c, &mut r, seed);
            request_steering_2(c, &mut r, seed);
            c.g[A0][0] = this as u64;
            c.pc = 0x002a_a260;
        };
        check(
            ee::s08::f_002aa260__generated,
            stream_buffer_get_request_length,
            100,
            &setup,
        );
        require_paths(
            ee::s08::f_002aa260__generated,
            100,
            &[200, 231, 237, 1338],
            &setup,
        );
    }


    /// `StreamBuffer_GetRequestPosition`: status 2 reads the position word
    /// as a float, anything else reads 0.0.
    #[test]
    fn stream_buffer_get_request_position_live_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, seed, 0x002a_a0c0, 0);
            c.hooks.miss = norm_miss;
            snd_world(c, &mut r, true);
            // Plant the fixture stream after the world, so the
            // request steering below steers a live request.
            let this = stream_fixture_2(c, &mut r, seed);
            request_steering_2(c, &mut r, seed);
            c.g[A0][0] = this as u64;
            c.pc = 0x002a_a0c0;
        };
        check(
            ee::s08::f_002aa0c0__generated,
            stream_buffer_get_request_position,
            100,
            &setup,
        );
        require_paths(
            ee::s08::f_002aa0c0__generated,
            100,
            &[200, 231, 237, 1336],
            &setup,
        );
    }


    /// `StreamBuffer_HasBuffered`: the buffered count crosses the steered
    /// threshold both ways.
    #[test]
    fn stream_buffer_has_buffered_live_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, seed, 0x002a_a150, 0);
            c.hooks.miss = norm_miss;
            snd_world(c, &mut r, true);
            // Plant the fixture stream after the world.
            let this = stream_fixture_2(c, &mut r, seed);
            // Buffered halves for even seeds, so the live stream actually
            // buffers (else every threshold-1 seed reads 0).
            if seed % 2 == 0 {
                c.bus.write16(this + 0x1000 + 0x14, 0x20);
                c.bus.write16(this + 0x1000 + 0x18, 0x40);
            }
            c.g[A0][0] = this as u64;
            c.g[A1][0] = [0u64, 1, 0x7fff_ffff, 0xffff_ffff][seed as usize % 4];
            c.pc = 0x002a_a150;
        };
        check(
            ee::s08::f_002aa150__generated,
            stream_buffer_has_buffered,
            100,
            &setup,
        );
        require_paths(
            ee::s08::f_002aa150__generated,
            100,
            &[95, 104, 109, 146, 157],
            &setup,
        );
    }

    /// `StreamBuffer_IsRequestPending`: status 0 and 2 both read
    /// not-pending (status 1 is unreached on this single-request fixture;
    /// see the branch table).
    #[test]
    fn stream_buffer_is_request_pending_live_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, seed, 0x002a_a188, 0);
            snd_world(c, &mut r, true);
            // Plant the fixture stream after the world so the SND_STREAMS
            // pointer (0x50a0a0) is the fixture's live stream, not the
            // world's: the +0x124/+0x11c/+0x14 steering is actually read.
            let this = stream_fixture_2(c, &mut r, seed);
            c.g[A0][0] = this as u64;
            c.g[A1][0] = 0xeeee_0000 + seed as u64;
            c.pc = 0x002a_a188;
        };
        check(
            ee::s08::f_002aa188__generated,
            stream_buffer_is_request_pending,
            100,
            &setup,
        );
        // The fixture stream must be live: handle-less seeds resolve no
        // request (status 3), while backed seeds resolve 0 or 2 (pre-fix
        // every seed reads the world's stream, whose node is always
        // found: only 0 or 2, never 3).
        const OUT: u32 = DATA + 0x30_0000;
        let mut statuses = std::collections::BTreeSet::new();
        for seed in 0..crate::difftest::seed_count(100) {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            c.g[A1][0] = OUT as u64;
            c.g[A2][0] = 0;
            c.pc = 0x002a_a068;
            crate::difftest::run_generated(&mut c, stream_buffer_get_request_status);
            statuses.insert(c.bus.read32(OUT));
        }
        assert!(
            statuses.contains(&3),
            "request status never leaves 0/2: {statuses:?}"
        );
    }

    /// `StreamBuffer_ClearPrebuffer`: the real `GetStatus` reads the
    /// fixture stream, and the real `SetPrebuffer` clears (or refuses) the
    /// resulting handle, on both sides.
    #[test]
    fn stream_buffer_clear_prebuffer_live_matches() {
        check(
            ee::s08::f_002aa1e8__generated,
            stream_buffer_clear_prebuffer,
            100,
            &|c, seed| {
                let mut r = machine(c, seed, 0x002a_a1e8, 0);
                let this = stream_fixture_2(c, &mut r, seed);
                snd_world(c, &mut r, true);
                c.g[A0][0] = this as u64;
                c.pc = 0x002a_a1e8;
            },
        );
    }


    /// `StreamArray_IsRequestDone`: 1 for a negative handle, else 1 only
    /// when the status is 3 (unreached on this fixture; the status is 0 or
    /// 2 here).
    #[test]
    fn stream_array_is_request_done_live_matches() {
        check(
            ee::s08::f_002aaf78__generated,
            stream_array_is_request_done,
            100,
            &|c, seed| {
                let mut r = machine(c, seed, 0x002a_af78, 0);
                c.hooks.miss = norm_miss;
                snd_world(c, &mut r, true);
                c.bus.write8(DATA + 0x5024, ((seed / 3) % 2) as u8 * 0x22);
                c.g[A0][0] = 0xdada_0000 + seed as u64;
                c.g[A1][0] = match seed % 3 {
                    0 => 0xffff_ffff_ffff_ffff - (seed % 100) as u64,
                    1 => 0,
                    _ => 1 + (seed % 100) as u64,
                };
                c.pc = 0x002a_af78;
            },
        );
        require_paths(
            ee::s08::f_002aaf78__generated,
            100,
            &[78, 90, 133, 1238],
            &|c, seed| {
                let mut r = machine(c, seed, 0x002a_af78, 0);
                c.hooks.miss = norm_miss;
                snd_world(c, &mut r, true);
                c.bus.write8(DATA + 0x5024, ((seed / 3) % 2) as u8 * 0x22);
                c.g[A0][0] = 0xdada_0000 + seed as u64;
                c.g[A1][0] = match seed % 3 {
                    0 => 0xffff_ffff_ffff_ffff - (seed % 100) as u64,
                    1 => 0,
                    _ => 1 + (seed % 100) as u64,
                };
                c.pc = 0x002a_af78;
            },
        );
    }

    /// `StreamArray_IsRequestPlaying`: 1 for a non-negative handle with
    /// status 2, else 0.
    #[test]
    fn stream_array_is_request_playing_live_matches() {
        check(
            ee::s08::f_002aafd0__generated,
            stream_array_is_request_playing,
            100,
            &|c, seed| {
                let mut r = machine(c, seed, 0x002a_afd0, 0);
                c.hooks.miss = norm_miss;
                snd_world(c, &mut r, true);
                c.bus.write8(DATA + 0x5024, ((seed / 3) % 2) as u8 * 0x22);
                c.g[A0][0] = 0xdbdb_0000 + seed as u64;
                c.g[A1][0] = match seed % 3 {
                    0 => 0xffff_ffff_ffff_ffff - (seed % 100) as u64,
                    1 => 0,
                    _ => 1 + (seed % 100) as u64,
                };
                c.pc = 0x002a_afd0;
            },
        );
        require_paths(
            ee::s08::f_002aafd0__generated,
            100,
            &[75, 87, 132, 1239],
            &|c, seed| {
                let mut r = machine(c, seed, 0x002a_afd0, 0);
                c.hooks.miss = norm_miss;
                snd_world(c, &mut r, true);
                c.bus.write8(DATA + 0x5024, ((seed / 3) % 2) as u8 * 0x22);
                c.g[A0][0] = 0xdbdb_0000 + seed as u64;
                c.g[A1][0] = match seed % 3 {
                    0 => 0xffff_ffff_ffff_ffff - (seed % 100) as u64,
                    1 => 0,
                    _ => 1 + (seed % 100) as u64,
                };
                c.pc = 0x002a_afd0;
            },
        );
    }








}
