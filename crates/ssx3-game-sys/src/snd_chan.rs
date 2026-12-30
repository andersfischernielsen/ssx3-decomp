//! The SND library's channel parameters, DSP chains, pan tables, MIDI events and shutdown
//! (`docs/plans/single-loop.md`, cluster n5, list `list-n5-snd_chan-1`), split out of `snd.rs`
//! for build speed.
//!
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`]. The driver state stays in guest RAM where the register-level
//! sound code still reads it: the state block at `0x50a8e8` ([`STATE`]), the second block at
//! `0x50ad00` ([`SYNC`]), the channel table (`0x8c` bytes per channel), the MIDI sequence table
//! (`0x70` bytes per sequence), all through named offsets.
//!
//! Calls into code that is still register-level (and the functions of this unit that call each
//! other) stay `gcall`s by address, so the call logs match the old bodies'. Buffers a
//! register-level callee fills (the channel cursor of `SND_NextHandleChannel`, the settings
//! copy of `SND_GetConfig`, the tag parser of `SND_ParseNextTag`, the block pair of
//! `SND_SpuMemClampBlock`) are lent below `sp` (`scratch::lend`) for the duration of the call.
//!
//! Audio arithmetic: the pan angles go through [`FpuF32`] (PS2 rounding, the results reach guest
//! memory), everything else is integer arithmetic exactly as the old bodies did (including the
//! signed/unsigned loads: `lb` for the bend and the sequence type, `lh` for the voice numbers).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! register garbage (the scratch values the old bodies left in `v0`, `a1`.. and `f0`..); the
//! values the old bodies left in argument registers for their callees are not passed on either
//! (`gcall` zeroes them; the boundary oracle ignores trailing zero arguments). In
//! `SND_ParsePtHeader` the per-tag arrays the old body filled on its stack (the common tags'
//! values, the platform tags' second values) are never read and are dropped; a negative tag
//! (which would index below its stack array) is taken as an ignored common tag. In
//! `SNDMIDI_ProcessEvent` the stores to the cursor and the counter that a later store
//! overwrites are dropped.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::snd_state::{voices_iop, voices_spu};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

const SINF: u32 = 0x003b_c770;
const COSF: u32 = 0x003b_c840;
const IS_INITIALIZED: u32 = 0x003b_5440;
const SET_FX: u32 = 0x003b_82b8;
const FREE_PAN_TABLES: u32 = 0x003b_c530;
const STOP_ALL: u32 = 0x003b_8a38;
const IOP_SHUTDOWN: u32 = 0x003c_2268;
const LOCK: u32 = 0x003b_58a0;
const UNLOCK: u32 = 0x003b_58d8;
const MEM_CHECK_FREE: u32 = 0x003b_5c40;
const MEM_GET_FREE_PERCENT: u32 = 0x003c_6240;
const MUTEX_DELETE: u32 = 0x003c_3358;
const SHUTDOWN_AND_CLEAR: u32 = 0x003c_5e08;
const OUTPUT_LATENCY_IMPL: u32 = 0x003c_51e0;

// --- Guest data. -------------------------------------------------------------------------------

/// The driver state block (`SNDGLOBALSTATE`, `0x510000 - 0x5718`).
const STATE: u32 = 0x0050_a8e8;
/// The second block (`SNDDRV_state`, `0x510000 - 0x5300`).
const SYNC: u32 = 0x0050_ad00;
/// `float[voice][8]`: per-voice output gains, 32 bytes per voice.
const GAINS: u32 = 0x0050_bb98;
/// The MIDI sequence table: `0x70` bytes a sequence (`0x510000 - 0x5ee0`).
const SEQS: u32 = 0x0050_a120;
/// The pan table buffer pointer (`0x510000 - 0x53d0`).
const PAN_TABLE_PTR: u32 = 0x0050_ac30;
/// The channel-count rows of the patch header: `u16[6]` per count (`0x510000 - 0x5438`).
const CHAN_ROWS: u32 = 0x0050_abc8;

// State block fields.
#[cfg(test)]
/// The EE voice base (subtracted after `ST_COUNT_A`).
const ST_COUNT_B: u32 = 0x2f;
#[cfg(test)]
/// The first voice number of the IOP block.
const ST_COUNT_A: u32 = 0x30;
const ST_INSTALLED: u32 = 0x174;
/// The shutdown hook slots: restore hooks 1..3, the stream restore, the MIDI restore and the
/// bank remove.
const ST_HOOK1: u32 = 0x1d8;
const ST_HOOK2: u32 = 0x1dc;
const ST_HOOK3: u32 = 0x1e0;
const ST_BANK_REMOVE: u32 = 0x1e4;
const ST_MIDI_RESTORE: u32 = 0x1e8;
const ST_STREAM_RESTORE: u32 = 0x1ec;
const ST_CHANNELS: u32 = 0x1f0;
const ST_BANK_LIST: u32 = 0x1f4;

// Second block fields: the SPU memory block list.
const SY_BLOCK_COUNT: u32 = 0x1a98;
const SY_SPU_START: u32 = 0x1a9a;
const SY_SPU_END: u32 = 0x1a9c;
const SY_REVERB_WORK: u32 = 0x1a9e;
const SY_BLOCK_LIST: u32 = 0x1aa0;

// Channel fields (`CHANPUB`, 0x8c bytes).
const CH_SIZE: u32 = 0x8c;
/// `s16[]`: the channel's voice numbers (also the DSP slots).
const CH_VOICES: u32 = 0x04;
/// `u16`: render mode flags.
const CH_FLAGS: u32 = 0x24;
const CH_VOICE_COUNT: u32 = 0x23;
/// `s8`: the pitch bend.
const CH_BEND: u32 = 0x64;
/// `u16`: the time stretch parameter.
const CH_PARAM6A: u32 = 0x6a;
/// `s16`: the bend range (zero: no bend).
const CH_BEND_RANGE: u32 = 0x82;
/// `u16`: the pitch cache.
const CH_PITCH_CACHE: u32 = 0x86;

/// Render flag: SPU voices.
const F_SPU: u32 = 0x8;
/// Channel flag: has DSP slots.
const F_DSP: u32 = 0x4;
/// Render flag: IOP DSP voices.
const F_IOP: u32 = 0x100;

// MIDI sequence fields.
/// The event cursor.
const SQ_PTR: u32 = 0x08;
/// The argument of `SNDMIDI_Stop`.
const SQ_STOP_ARG: u32 = 0x10;
/// Ticks until the next event (a byte).
const SQ_COUNTER: u32 = 0x27;
/// The sequence type (an `s8`; 3 plays on through zero deltas).
const SQ_TYPE: u32 = 0x28;
/// The channel slots: `u32` per MIDI channel.
const SQ_SLOTS: u32 = 0x30;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

/// A signed byte (`lb`).
fn rds8(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as i8 as i32
}

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

/// A signed halfword (`lh`).
fn rds16(c: &mut Cpu, a: u32) -> i32 {
    c.lh(a) as i16 as i32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// The channel record of `index` (`channels + index * 0x8c`).
fn chan_addr(c: &mut Cpu, index: u32) -> u32 {
    rd32(c, STATE + ST_CHANNELS).wrapping_add(index.wrapping_mul(CH_SIZE))
}

/// The sequence record of `seq`.
fn seq_addr(seq: u32) -> u32 {
    SEQS.wrapping_add(seq.wrapping_mul(0x70))
}

/// The channels a handle plays on: `SND_NextHandleChannel(channel, &cursor)` until it answers
/// 0, `f` called with each channel index; `f` answers whether to go on.
fn walk_handle_channels(
    c: &mut Cpu,
    channel: u32,
    f: &mut dyn FnMut(&mut Cpu, u32) -> R<bool>,
) -> R<()> {
    lend(c, 0x10, |c, cursor| {
        wr32(c, cursor, 0xffff_ffff);
        loop {
            let more = crate::snd_handles::call_next_handle_channel(c, channel, cursor)?;
            let index = rd32(c, cursor);
            if more == 0 || !f(c, index)? {
                return Ok(());
            }
        }
    })
}

// --- Channel parameters. -----------------------------------------------------------------------

/// `int SND_SetChannelParam6a(int handle, int param)` (0x3b8838): every channel the handle
/// plays on gets `param` as its halfword at `+0x6a` and its time stretch re-applied. Returns 0.
pub fn set_channel_param6a(c: &mut Cpu, handle: u32, param: u32) -> R<u32> {
    let channel = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (channel as i32) >= 0 {
        walk_handle_channels(c, channel, &mut |c, index| {
            let rec = chan_addr(c, index);
            wr16(c, rec.wrapping_add(CH_PARAM6A), param);
            crate::snd::call_channel_apply_time_stretch(c, index, param)?;
            Ok(true)
        })?;
    }
    Ok(0)
}

/// `int SND_ApplyChannelParams(int handle, int dsp)` (0x3b8cc8; SNDCTRL_filteradd): the
/// channel of the handle (negative: nothing), then `SND_ChannelAddDsp(index, dsp)` for each
/// channel it plays on. Returns the lookup.
pub fn apply_channel_params(c: &mut Cpu, handle: u32, dsp: u32) -> R<u32> {
    let channel = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (channel as i32) >= 0 {
        walk_handle_channels(c, channel, &mut |c, index| {
            call_channel_add_dsp(c, index, dsp)?;
            Ok(true)
        })?;
    }
    Ok(channel)
}

/// `int SND_RemoveDsp(int handle, int dsp)` (0x3b8d30; SNDCTRL_filterremove): as
/// [`apply_channel_params`], with `SND_ChannelRemoveDsp`.
pub fn remove_dsp(c: &mut Cpu, handle: u32, dsp: u32) -> R<u32> {
    let channel = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (channel as i32) >= 0 {
        walk_handle_channels(c, channel, &mut |c, index| {
            call_channel_remove_dsp(c, index, dsp)?;
            Ok(true)
        })?;
    }
    Ok(channel)
}

/// `int SND_SetPitchBend(int handle, int bend)` (0x3bc6b8): sets the bend of the channels of a
/// handle and re-applies their pitch. Returns the handle's channel (negative: it has none), or
/// 0 when a channel already has that bend or has no bend range (the walk stops there).
pub fn set_pitch_bend(c: &mut Cpu, handle: u32, bend: i32) -> R<u32> {
    let channel = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (channel as i32) < 0 {
        return Ok(channel);
    }
    let mut stopped = false;
    walk_handle_channels(c, channel, &mut |c, index| {
        let rec = chan_addr(c, index);
        if rds8(c, rec.wrapping_add(CH_BEND)) == bend {
            stopped = true;
            return Ok(false);
        }
        if rds16(c, rec.wrapping_add(CH_BEND_RANGE)) == 0 {
            stopped = true;
            return Ok(false);
        }
        wr8(c, rec.wrapping_add(CH_BEND), bend as u32);
        wr16(c, rec.wrapping_add(CH_PITCH_CACHE), 0);
        crate::snd_handles::call_channel_calc_pitch(c, index)?;
        crate::snd::call_channel_apply_pitch(c, index)?;
        Ok(true)
    })?;
    Ok(if stopped { 0 } else { channel })
}

/// `uint SND_ChannelGetPosition(int ch)` (0x3c4318; SNDPLATFORM_getcurframe): the playback
/// position of a channel. SPU channels: the voice's progress in its gain block, scaled by
/// `0x1c / 16`; IOP channels: the word of the IOP table; EE channels ask
/// `SND_EeVoiceGetPosition`.
pub fn channel_get_position(c: &mut Cpu, ch: u32) -> R<u32> {
    let rec = chan_addr(c, ch);
    let flags = rd16(c, rec.wrapping_add(CH_FLAGS));
    if flags & F_SPU != 0 {
        let start = rd32(c, GAINS.wrapping_add(ch << 5).wrapping_add(0x18));
        let now = rd32(c, GAINS.wrapping_add(ch << 3).wrapping_sub(0x658));
        return Ok(now.wrapping_sub(start).wrapping_mul(0x1c) >> 4);
    }
    if flags & F_IOP != 0 {
        let first = voices_spu(c);
        let at = GAINS
            .wrapping_add(ch.wrapping_sub(first) << 3)
            .wrapping_sub(0x4d8);
        return Ok(rd32(c, at));
    }
    let skip = voices_spu(c).wrapping_add(voices_iop(c));
    crate::snd_ee::call_voice_get_position(c, ch.wrapping_sub(skip))
}

// --- DSP chains. -------------------------------------------------------------------------------

/// `int SND_ChannelAddDsp(int ch, int dsp)` (0x3c5068; SNDPLATFORM_filteradd): for a channel
/// with DSP slots (flag bit 2), `SND_EeVoiceAddDsp(slot voice - the EE base, index, dsp)` for
/// each of its voices. Returns 0, or -7 when the channel has no DSP slots.
pub fn channel_add_dsp(c: &mut Cpu, ch: u32, dsp: u32) -> R<u32> {
    let rec = chan_addr(c, ch);
    if rd16(c, rec.wrapping_add(CH_FLAGS)) & F_DSP == 0 {
        return Ok(-7i32 as u32);
    }
    if rd8(c, rec.wrapping_add(CH_VOICE_COUNT)) != 0 {
        let mut skip_b = voices_iop(c);
        let mut i: u32 = 0;
        loop {
            let skip_a = voices_spu(c);
            let voice = rds16(c, rec.wrapping_add(CH_VOICES).wrapping_add(i << 1)) as u32;
            let local = voice.wrapping_sub(skip_a.wrapping_add(skip_b));
            crate::snd_ee::call_voice_add_dsp(c, local, i, dsp)?;
            i = i.wrapping_add(1);
            if (i as i32) >= rd8(c, rec.wrapping_add(CH_VOICE_COUNT)) as i32 {
                break;
            }
            skip_b = voices_iop(c);
        }
    }
    Ok(0)
}

/// `int SND_ChannelRemoveDsp(int ch, int dsp)` (0x3c5128): the counterpart of
/// [`channel_add_dsp`]: `SND_EeVoiceRemoveDsp(slot voice - the EE base, dsp)`. Returns 0.
pub fn channel_remove_dsp(c: &mut Cpu, ch: u32, dsp: u32) -> R<u32> {
    let rec = chan_addr(c, ch);
    if rd16(c, rec.wrapping_add(CH_FLAGS)) & F_DSP != 0
        && rd8(c, rec.wrapping_add(CH_VOICE_COUNT)) != 0
    {
        let mut skip_b = voices_iop(c);
        let mut i: u32 = 0;
        loop {
            let skip_a = voices_spu(c);
            let voice = rds16(c, rec.wrapping_add(CH_VOICES).wrapping_add(i << 1)) as u32;
            let local = voice.wrapping_sub(skip_a.wrapping_add(skip_b));
            i = i.wrapping_add(1);
            crate::snd_ee::call_voice_remove_dsp(c, local, dsp)?;
            if (i as i32) >= rd8(c, rec.wrapping_add(CH_VOICE_COUNT)) as i32 {
                break;
            }
            skip_b = voices_iop(c);
        }
    }
    Ok(0)
}

// --- SPU memory. -------------------------------------------------------------------------------

/// `uint SNDI_SpuMemGetFree(int* out)` (0x3c4ec8; SNDPLATFORM_memlargestunused): the largest
/// free gap of the SPU memory. With no blocks listed the one gap between the SPU start and end
/// is clamped (`SND_SpuMemClampBlock`) and taken; otherwise the gaps before the first block,
/// between the blocks and after the last one (up to the reverb work area) are clamped and the
/// largest kept. `*out` gets its start; both `*out` and the result end up shifted left by 6
/// (`*out` is read first even when no gap stored a start).
pub fn spu_mem_get_free(c: &mut Cpu, out: u32) -> R<u32> {
    lend(c, 0x10, |c, buf| {
        let size = buf.wrapping_add(4);
        let mut best: i32 = 0;
        let store: Option<u32>;
        let count = rd16(c, SYNC + SY_BLOCK_COUNT);
        if count == 0 {
            let start = rd16(c, SYNC + SY_SPU_START);
            let end = rd16(c, SYNC + SY_SPU_END);
            wr32(c, buf, start);
            wr32(c, size, end.wrapping_sub(start));
            crate::snd_dsp::call_spu_mem_clamp_block(c, buf, size)?;
            store = Some(rd32(c, buf));
            best = rd32(c, size) as i32;
        } else {
            let mut i: i32 = 0;
            loop {
                let list = rd32(c, SYNC + SY_BLOCK_LIST);
                let entry = list.wrapping_add((i as u32) << 2);
                if i == 0 {
                    let first = rd16(c, entry);
                    wr32(c, buf, first);
                    wr32(c, size, first.wrapping_sub(0x141));
                } else {
                    let prev = list.wrapping_add(((i as u32) << 2).wrapping_sub(4));
                    let len = rd16(c, prev.wrapping_add(2));
                    let end = rd16(c, prev).wrapping_add(len);
                    wr32(c, buf, end);
                    let next = rd16(c, entry);
                    wr32(c, size, next.wrapping_sub(end));
                }
                crate::snd_dsp::call_spu_mem_clamp_block(c, buf, size)?;
                let gap = rd32(c, size) as i32;
                let start = rd32(c, buf);
                if best < gap {
                    best = gap;
                    wr32(c, out, start);
                }
                i = i.wrapping_add(1);
                if i >= rd16(c, SYNC + SY_BLOCK_COUNT) as i32 {
                    break;
                }
            }
            // The gap after the last block, up to the reverb work area.
            let list = rd32(c, SYNC + SY_BLOCK_LIST);
            let work = rd16(c, SYNC + SY_REVERB_WORK);
            let last = list.wrapping_add(((i as u32) << 2).wrapping_sub(4));
            let len = rd16(c, last.wrapping_add(2));
            let end = rd16(c, last).wrapping_add(len);
            wr32(c, buf, end);
            wr32(c, size, work.wrapping_sub(end));
            crate::snd_dsp::call_spu_mem_clamp_block(c, buf, size)?;
            let gap = rd32(c, size) as i32;
            let start = rd32(c, buf);
            if best < gap {
                best = gap;
                store = Some(start);
            } else {
                store = None;
            }
        }
        if let Some(start) = store {
            wr32(c, out, start);
        }
        let cur = rd32(c, out);
        wr32(c, out, cur << 6);
        Ok((best as u32) << 6)
    })
}

/// `SNDI_SpuMemGetFree` as an owned result (n47): `out0` is the word `*out` holds before the call
/// (the caller's own initial value); answers `(*out after, result)`. The gaps are clamped with the
/// value form of `SND_SpuMemClampBlock` instead of lending two scratch words to it, so the typed
/// caller (`PS2SoundManager_Init`) keeps the free-memory figure in Rust. Same arithmetic and
/// reads of the state block as [`spu_mem_get_free`].
pub fn spu_mem_get_free_value(c: &mut Cpu, out0: u32) -> R<(u32, u32)> {
    use crate::snd_dsp::spu_mem_clamp_value;
    let mut out = out0;
    let mut best: i32 = 0;
    let count = rd16(c, SYNC + SY_BLOCK_COUNT);
    if count == 0 {
        let start = rd16(c, SYNC + SY_SPU_START);
        let end = rd16(c, SYNC + SY_SPU_END);
        let (start, size) = spu_mem_clamp_value(c, start, end.wrapping_sub(start));
        out = start;
        best = size as i32;
    } else {
        let mut i: i32 = 0;
        loop {
            let list = rd32(c, SYNC + SY_BLOCK_LIST);
            let entry = list.wrapping_add((i as u32) << 2);
            let (from, size) = if i == 0 {
                let first = rd16(c, entry);
                (first, first.wrapping_sub(0x141))
            } else {
                let prev = list.wrapping_add(((i as u32) << 2).wrapping_sub(4));
                let len = rd16(c, prev.wrapping_add(2));
                let end = rd16(c, prev).wrapping_add(len);
                let next = rd16(c, entry);
                (end, next.wrapping_sub(end))
            };
            let (start, gap) = spu_mem_clamp_value(c, from, size);
            if best < gap as i32 {
                best = gap as i32;
                out = start;
            }
            i = i.wrapping_add(1);
            if i >= rd16(c, SYNC + SY_BLOCK_COUNT) as i32 {
                break;
            }
        }
        // The gap after the last block, up to the reverb work area.
        let list = rd32(c, SYNC + SY_BLOCK_LIST);
        let work = rd16(c, SYNC + SY_REVERB_WORK);
        let last = list.wrapping_add(((i as u32) << 2).wrapping_sub(4));
        let len = rd16(c, last.wrapping_add(2));
        let end = rd16(c, last).wrapping_add(len);
        let (start, gap) = spu_mem_clamp_value(c, end, work.wrapping_sub(end));
        if best < gap as i32 {
            best = gap as i32;
            out = start;
        }
    }
    Ok((out << 6, (best as u32) << 6))
}

// --- Pan gains and tables. ---------------------------------------------------------------------

/// `void SND_CalcPanGains(float* out, int to, int from, int angle)` (0x3bc000): the angles
/// (`u16` scaled to radians: `v / 65535 * 2 * pi`), the blend of `angle` between `from` and
/// `to` scaled to a quarter turn, and `out[0] = sin(blend)`, `out[1] = cos(blend)`.
pub fn calc_pan_gains(c: &mut Cpu, out: u32, to: i32, from: i32, angle: i32) -> R<()> {
    let full = FpuF32(0x477f_ff00); // 65535.0
    let pi = FpuF32(0x4049_0fdb);
    let half_pi = FpuF32(0x3fc9_0fdb);
    let radians = |v: i32| {
        let x = FpuF32::from_i32(v);
        (x.div(full) + x.div(full)) * pi
    };
    let (fa, fb, fc) = (radians(to), radians(from), radians(angle));
    let blend = (fc - fb).div(fa - fb) * half_pi;
    c.f[12] = blend.0;
    gcall(c, SINF, NO_ARGS)?;
    let sin = FpuF32(c.f[0]);
    wrf(c, out, sin);
    c.f[12] = blend.0;
    gcall(c, COSF, NO_ARGS)?;
    let cos = FpuF32(c.f[0]);
    wrf(c, out.wrapping_add(4), cos);
    Ok(())
}

/// `void SND_FreePanTables(void)` (0x3bc530): under the sound lock, frees the pan table
/// buffer. (The old body compares the address of the pointer, not its value: always freed.)
pub fn free_pan_tables(c: &mut Cpu) -> R<()> {
    gcall(c, LOCK, NO_ARGS)?;
    let table = rd32(c, PAN_TABLE_PTR);
    crate::snd_memory::call_mem_free(c, table)?;
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(())
}

// --- MIDI events. ------------------------------------------------------------------------------

/// `void SNDMIDI_ProcessEvent(int seq)` (0x3b94b0): the sequence's tick. The counter byte
/// (`+0x27`) is decremented; the event under the cursor (`{delta, status, data}`) is peeked at
/// for the end-of-track meta event (`0xf0 0x2f`: stop the sequence when its notes are
/// finished). When the counter reaches zero the events are run: note off/on, control change,
/// pitch bend (through their handlers), program change (the data byte stored in the channel's
/// slot) or the end of track (stop once the notes are finished, else rewind the cursor and try
/// again next tick); the counter is reloaded with the event's delta, and a zero delta in a
/// type-3 sequence runs the next event at once.
pub fn midi_process_event(c: &mut Cpu, seq: u32) -> R<()> {
    let sq = seq_addr(seq);
    let p = rd32(c, sq + SQ_PTR);
    let counter = rd8(c, sq + SQ_COUNTER).wrapping_sub(1) & 0xff;
    wr8(c, sq + SQ_COUNTER, counter);
    let status = rd8(c, p.wrapping_add(1));
    let data = rd8(c, p.wrapping_add(2));
    if status & 0xf0 == 0xf0 && data == 0x2f {
        if crate::ealib::call_adapt_midi_notes_finished(c, seq)? != 0 {
            let arg = rd32(c, sq + SQ_STOP_ARG);
            crate::ealib::call_adapt_midi_stop(c, arg)?;
        }
        return Ok(());
    }
    if counter != 0 {
        return Ok(());
    }
    loop {
        let p = rd32(c, sq + SQ_PTR);
        let delta = rd8(c, p);
        let status = rd8(c, p.wrapping_add(1));
        let data = rd8(c, p.wrapping_add(2));
        wr32(c, sq + SQ_PTR, p.wrapping_add(3));
        let channel = status & 0xf;
        let slot = sq.wrapping_add(channel << 2).wrapping_add(SQ_SLOTS);
        let mut next = delta;
        match status & 0xf0 {
            0x80 => {
                crate::ealib::call_adapt_midi_note_off(c, seq, channel, data)?;
            }
            0x90 => {
                crate::ealib::call_adapt_midi_note_on(c, seq, slot, channel, data)?;
            }
            0xb0 => {
                crate::ealib::call_adapt_midi_control_change(c, seq, slot, channel, data)?;
            }
            0xc0 => wr8(c, slot.wrapping_add(3), data),
            0xe0 => {
                crate::ealib::call_adapt_midi_pitch_bend(c, seq, slot, channel, data)?;
            }
            0xf0 if data == 0x2f => {
                if crate::ealib::call_adapt_midi_notes_finished(c, seq)? == 0 {
                    // Not finished: rewind the cursor to this event and look again next tick.
                    let at = rd32(c, sq + SQ_PTR).wrapping_sub(3);
                    wr32(c, sq + SQ_PTR, at);
                    next = 1;
                } else {
                    let arg = rd32(c, sq + SQ_STOP_ARG);
                    crate::ealib::call_adapt_midi_stop(c, arg)?;
                }
            }
            _ => {}
        }
        if next != 0 {
            wr8(c, sq + SQ_COUNTER, next);
            return Ok(());
        }
        if rds8(c, sq + SQ_TYPE) != 3 {
            wr8(c, sq + SQ_COUNTER, 0);
            return Ok(());
        }
    }
}

// --- Patch header. -----------------------------------------------------------------------------

/// `void SND_ParsePtHeader(.., void* src, uchar hdr[4], uchar out[0x68], uint* extra)`
/// (0x3bbda0; SNDI_patchtohdrgen): clears `hdr`, `out` and `extra`, sets the default patch
/// parameters and runs the tag parser over the list at `src + 8`. Platform tags (0x80..0xad)
/// set the values the header takes (`0x82`: the channel count, byte 2; `0x84`: the rate,
/// halfword 0; `0x85`: `*extra`; `0xa0`: byte 3; defaults 1, 48000, 0, 10); each type-20 tag
/// appends its two values to `out + 0x48` / `out + 0x58`; the end tag (0xfe) stops the parse.
/// `out` then gets the channel-table row of the channel count.
pub fn parse_pt_header(c: &mut Cpu, src: u32, hdr: u32, out: u32, extra: u32) -> R<()> {
    ssx3_game_libc::mem::call_memset(c, hdr, 0, 4)?;
    ssx3_game_libc::mem::call_memset(c, out, 0, 0x68)?;
    ssx3_game_libc::mem::call_memset(c, extra, 0, 0x1c)?;
    crate::snd::call_init_patch_params(c, out)?;
    // The parser record: { cursor, tag, value 1, value 2, value 3 }.
    let platform = lend(c, 0x20, |c, rec| -> R<[u32; 46]> {
        wr32(c, rec, src.wrapping_add(8));
        let mut platform = [0u32; 46];
        platform[2] = 1;
        platform[4] = 0xbb80;
        platform[0x20] = 0xa;
        let mut pairs: u32 = 0;
        while crate::snd::call_parse_next_tag(c, rec)? != 0 {
            let tag = rd32(c, rec.wrapping_add(4));
            if (tag as i32) < 43 {
                if tag == 20 {
                    let v2 = rd32(c, rec.wrapping_add(0xc));
                    wr32(c, out.wrapping_add(0x48).wrapping_add(pairs << 2), v2);
                    let v3 = rd32(c, rec.wrapping_add(0x10));
                    wr32(c, out.wrapping_add(0x58).wrapping_add(pairs << 2), v3);
                    pairs = pairs.wrapping_add(1);
                }
            } else {
                let at = tag.wrapping_sub(0x80);
                if at < 0x2e {
                    platform[at as usize] = rd32(c, rec.wrapping_add(8));
                } else if tag == 0xfe {
                    break;
                }
            }
        }
        Ok(platform)
    })?;
    wr8(c, hdr.wrapping_add(2), platform[2]);
    wr8(c, hdr.wrapping_add(3), platform[0x20]);
    wr16(c, hdr, platform[4]);
    wr32(c, extra, platform[5]);
    wr16(c, out.wrapping_add(8), 4);
    wr8(c, out.wrapping_add(7), 3);
    // The channel-table row for the channel count.
    let mut count = rd8(c, hdr.wrapping_add(2));
    if count != 0 {
        let mut t: u32 = 0;
        let mut dst = out.wrapping_add(0xc);
        loop {
            let row = count.wrapping_sub(1).wrapping_mul(0xc);
            let from = CHAN_ROWS.wrapping_add(t << 1).wrapping_add(row);
            let v = rd16(c, from);
            wr16(c, dst, v);
            t = t.wrapping_add(1);
            dst = dst.wrapping_add(2);
            count = rd8(c, hdr.wrapping_add(2));
            if (t as i32) >= count as i32 {
                break;
            }
        }
    }
    Ok(())
}

// --- Shutdown and small wrappers. --------------------------------------------------------------

/// `int SND_Shutdown(void)` (0x3b5320; SNDSYS_restore): when the sound system is up, stops it:
/// resets the FX buses, calls the restore hooks of the state block (those that are set),
/// frees the pan tables, stops all voices, removes the banks, shuts the IOP side down, frees
/// the channel and bank buffers under the lock and deletes the mutex. Returns the free
/// percentage of the sound memory, or -14 when not initialised.
pub fn shutdown(c: &mut Cpu) -> R<u32> {
    if gcall(c, IS_INITIALIZED, NO_ARGS)? == 0 {
        return Ok(-14i32 as u32);
    }
    // The fifth argument (`-1`) of `SND_SetFx`.
    c.g[T0][0] = u64::MAX;
    gcall(c, SET_FX, [0, 0, 0, 0xffff_ffff])?;
    for slot in [
        ST_HOOK1,
        ST_HOOK2,
        ST_HOOK3,
        ST_STREAM_RESTORE,
        ST_MIDI_RESTORE,
    ] {
        let hook = rd32(c, STATE + slot);
        if hook != 0 {
            gcall(c, hook, NO_ARGS)?;
        }
    }
    gcall(c, FREE_PAN_TABLES, NO_ARGS)?;
    gcall(c, STOP_ALL, NO_ARGS)?;
    let remove = rd32(c, STATE + ST_BANK_REMOVE);
    if remove != 0 {
        gcall(c, remove, [0xffff_ffff])?;
    }
    gcall(c, IOP_SHUTDOWN, NO_ARGS)?;
    gcall(c, LOCK, NO_ARGS)?;
    let chans = rd32(c, STATE + ST_CHANNELS);
    crate::snd_memory::call_mem_free(c, chans)?;
    let banks = rd32(c, STATE + ST_BANK_LIST);
    crate::snd_memory::call_mem_free(c, banks)?;
    gcall(c, UNLOCK, NO_ARGS)?;
    let free = gcall(c, MEM_CHECK_FREE, NO_ARGS)?;
    wr8(c, STATE + ST_INSTALLED, 0);
    gcall(c, MUTEX_DELETE, NO_ARGS)?;
    Ok(free)
}

/// `int SND_MemCheckFree(void)` (0x3b5c40): the free percentage of the sound memory.
pub fn mem_check_free(c: &mut Cpu) -> R<u32> {
    gcall(c, MEM_GET_FREE_PERCENT, NO_ARGS)
}

/// `int SND_GetOutputLatency(void)` (0x3b5f60): 0 when the sound system is not installed, else
/// the output latency of the backend.
pub fn get_output_latency(c: &mut Cpu) -> R<u32> {
    if rds8(c, STATE + ST_INSTALLED) != 0 {
        gcall(c, OUTPUT_LATENCY_IMPL, NO_ARGS)
    } else {
        Ok(0)
    }
}

/// `int SND_GetOutputLatencyImpl_ReturnZero(void)` (0x3c51e0): no output latency.
pub fn get_output_latency_impl_return_zero() -> u32 {
    0
}

/// `void SND_TimerShutdownCallback(void)` (0x3bc910): the exit handler of the timer: tears the
/// sound system down (`SND_ShutdownAndClear`).
pub fn timer_shutdown_callback(c: &mut Cpu) -> R<()> {
    gcall(c, SHUTDOWN_AND_CLEAR, NO_ARGS)?;
    Ok(())
}

/// What is lent for a `SND_GetConfig` copy (`SndOptions`, 0xd4 bytes).
const OPTIONS_BYTES: u32 = 0xd4;

/// The settings read-modify-write of the one-field setters: `SND_GetConfig(&cfg)`, `edit` the
/// copy, `SND_SetConfig(&cfg)`. Returns 0.
fn set_config_field(c: &mut Cpu, edit: impl FnOnce(&mut Cpu, u32)) -> R<u32> {
    lend(c, OPTIONS_BYTES, |c, cfg| {
        crate::snd::call_get_config(c, cfg)?;
        edit(c, cfg);
        crate::snd::call_set_config(c, cfg)?;
        Ok(0)
    })
}

/// `int SND_SetConfig28(short v)` (0x3c52f8): the settings' halfword at `+0x28` becomes `v`.
pub fn set_config28(c: &mut Cpu, v: u32) -> R<u32> {
    set_config_field(c, |c, cfg| wr16(c, cfg.wrapping_add(0x28), v))
}

/// `int SND_GetConfig28(int* out)` (0x3c5330): `*out` = the settings' halfword at `+0x28`.
/// Returns 0.
pub fn get_config28(c: &mut Cpu, out: u32) -> R<u32> {
    lend(c, OPTIONS_BYTES, |c, cfg| {
        crate::snd::call_get_config(c, cfg)?;
        let v = rd16(c, cfg.wrapping_add(0x28));
        wr32(c, out, v);
        Ok(0)
    })
}

/// `int SND_SetConfig46(uchar v)` (0x3c5368): the settings' byte at `+0x46` becomes `v`.
pub fn set_config46(c: &mut Cpu, v: u32) -> R<u32> {
    set_config_field(c, |c, cfg| wr8(c, cfg.wrapping_add(0x46), v))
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

fn a_set_channel_param6a(c: &mut Cpu) {
    adapt(c, e_set_channel_param6a)
}

fn e_set_channel_param6a(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_channel_param6a(c, a.w(0), a.w(1))?))
}

fn a_apply_channel_params(c: &mut Cpu) {
    adapt(c, e_apply_channel_params)
}

fn e_apply_channel_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(apply_channel_params(c, a.w(0), a.w(1))?))
}

fn a_remove_dsp(c: &mut Cpu) {
    adapt(c, e_remove_dsp)
}

fn e_remove_dsp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(remove_dsp(c, a.w(0), a.w(1))?))
}

fn a_set_pitch_bend(c: &mut Cpu) {
    adapt(c, e_set_pitch_bend)
}

fn e_set_pitch_bend(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_pitch_bend(c, a.w(0), a.w(1) as i32)?))
}

fn a_channel_get_position(c: &mut Cpu) {
    adapt(c, e_channel_get_position)
}

fn e_channel_get_position(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_get_position(c, a.w(0))?))
}

fn a_channel_add_dsp(c: &mut Cpu) {
    adapt(c, e_channel_add_dsp)
}

fn e_channel_add_dsp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_add_dsp(c, a.w(0), a.w(1))?))
}

fn a_channel_remove_dsp(c: &mut Cpu) {
    adapt(c, e_channel_remove_dsp)
}

fn e_channel_remove_dsp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_remove_dsp(c, a.w(0), a.w(1))?))
}

fn a_spu_mem_get_free(c: &mut Cpu) {
    adapt(c, e_spu_mem_get_free)
}

fn e_spu_mem_get_free(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(spu_mem_get_free(c, a.w(0))?))
}

fn a_calc_pan_gains(c: &mut Cpu) {
    adapt(c, e_calc_pan_gains)
}

fn e_calc_pan_gains(c: &mut Cpu, a: &Args) -> Done {
    calc_pan_gains(c, a.w(0), a.w(1) as i32, a.w(2) as i32, a.w(3) as i32)?;
    Ok(Out::VOID)
}

fn a_free_pan_tables(c: &mut Cpu) {
    adapt(c, e_free_pan_tables)
}

fn e_free_pan_tables(c: &mut Cpu, _: &Args) -> Done {
    free_pan_tables(c)?;
    Ok(Out::VOID)
}

fn a_midi_process_event(c: &mut Cpu) {
    adapt(c, e_midi_process_event)
}

fn e_midi_process_event(c: &mut Cpu, a: &Args) -> Done {
    midi_process_event(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_parse_pt_header(c: &mut Cpu) {
    adapt(c, e_parse_pt_header)
}

fn e_parse_pt_header(c: &mut Cpu, a: &Args) -> Done {
    parse_pt_header(c, a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_shutdown(c: &mut Cpu) {
    adapt(c, e_shutdown)
}

fn e_shutdown(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(shutdown(c)?))
}

fn a_mem_check_free(c: &mut Cpu) {
    adapt(c, e_mem_check_free)
}

fn e_mem_check_free(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(mem_check_free(c)?))
}

fn a_get_output_latency(c: &mut Cpu) {
    adapt(c, e_get_output_latency)
}

fn e_get_output_latency(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_output_latency(c)?))
}

fn a_get_output_latency_impl_return_zero(c: &mut Cpu) {
    adapt(c, e_get_output_latency_impl_return_zero)
}

fn e_get_output_latency_impl_return_zero(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, get_output_latency_impl_return_zero());
    Ok(Out::VOID)
}

fn a_timer_shutdown_callback(c: &mut Cpu) {
    adapt(c, e_timer_shutdown_callback)
}

fn e_timer_shutdown_callback(c: &mut Cpu, _: &Args) -> Done {
    timer_shutdown_callback(c)?;
    Ok(Out::VOID)
}

fn a_set_config28(c: &mut Cpu) {
    adapt(c, e_set_config28)
}

fn e_set_config28(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config28(c, a.w(0))?))
}

fn a_get_config28(c: &mut Cpu) {
    adapt(c, e_get_config28)
}

fn e_get_config28(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_config28(c, a.w(0))?))
}

fn a_set_config46(c: &mut Cpu) {
    adapt(c, e_set_config46)
}

fn e_set_config46(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config46(c, a.w(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// SND_SetPitchBend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_pitch_bend(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bc6b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_pitch_bend)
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
        let r = set_pitch_bend(c, x0, x1 as i32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelGetPosition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_get_position(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4318;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_get_position)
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
        let r = channel_get_position(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDI_SpuMemGetFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spu_mem_get_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4ec8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spu_mem_get_free)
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
        let r = spu_mem_get_free(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetChannelParam6a called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_channel_param6a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_channel_param6a)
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
        let r = set_channel_param6a(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ApplyChannelParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_channel_params(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8cc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_apply_channel_params)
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
        let r = apply_channel_params(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDMIDI_ProcessEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_midi_process_event(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b94b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_midi_process_event)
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
        let r = midi_process_event(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelAddDsp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_add_dsp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c5068;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_add_dsp)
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
        let r = channel_add_dsp(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelRemoveDsp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_remove_dsp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c5128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_remove_dsp)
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
        let r = channel_remove_dsp(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_CalcPanGains called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_calc_pan_gains(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bc000;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_calc_pan_gains)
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
        let ra = c.g[RA][0];
        let r = calc_pan_gains(c, x0, x1 as i32, x2 as i32, x3 as i32);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Shutdown called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_shutdown(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5320;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_shutdown)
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
        let r = shutdown(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ParsePtHeader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_pt_header(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bbda0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_pt_header)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = parse_pt_header(c, x1, x2, x3, x4);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_5320, a_shutdown, "SND_Shutdown"),
    (0x003b_5c40, a_mem_check_free, "SND_MemCheckFree"),
    (0x003b_5f60, a_get_output_latency, "SND_GetOutputLatency"),
    (0x003b_8838, a_set_channel_param6a, "SND_SetChannelParam6a"),
    (
        0x003b_8cc8,
        a_apply_channel_params,
        "SND_ApplyChannelParams",
    ),
    (0x003b_8d30, a_remove_dsp, "SND_RemoveDsp"),
    (0x003b_94b0, a_midi_process_event, "SNDMIDI_ProcessEvent"),
    (0x003b_bda0, a_parse_pt_header, "SND_ParsePtHeader"),
    (0x003b_c000, a_calc_pan_gains, "SND_CalcPanGains"),
    (0x003b_c530, a_free_pan_tables, "SND_FreePanTables"),
    (0x003b_c6b8, a_set_pitch_bend, "SND_SetPitchBend"),
    (
        0x003b_c910,
        a_timer_shutdown_callback,
        "SND_TimerShutdownCallback",
    ),
    (
        0x003c_4318,
        a_channel_get_position,
        "SND_ChannelGetPosition",
    ),
    (0x003c_4ec8, a_spu_mem_get_free, "SNDI_SpuMemGetFree"),
    (0x003c_5068, a_channel_add_dsp, "SND_ChannelAddDsp"),
    (0x003c_5128, a_channel_remove_dsp, "SND_ChannelRemoveDsp"),
    (
        0x003c_51e0,
        a_get_output_latency_impl_return_zero,
        "SND_GetOutputLatencyImpl_ReturnZero",
    ),
    (0x003c_52f8, a_set_config28, "SND_SetConfig28"),
    (0x003c_5330, a_get_config28, "SND_GetConfig28"),
    (0x003c_5368, a_set_config46, "SND_SetConfig46"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x9500;
    /// This file's gate and the answers of the fake callees (`ANS + 4 * k`).
    const GATE: u32 = DATA + 0x9400;
    const MAGIC: u32 = 0x5d00_00c1;
    const ANS: u32 = DATA + 0x9440;
    /// The channel cursor script (`SND_NextHandleChannel`): calls so far, calls that answer 1,
    /// the indices they store.
    const NEXT_N: u32 = DATA + 0x9420;
    const NEXT_K: u32 = DATA + 0x9424;
    const NEXT_IDX: u32 = DATA + 0x9460;
    /// The tag script (`SND_ParseNextTag`): calls so far, tags, and `{tag, v1, v2, v3}` per tag.
    const TAG_N: u32 = DATA + 0x9428;
    const TAG_K: u32 = DATA + 0x942c;
    const TAGS: u32 = DATA + 0x9600;
    /// What `SND_SetConfig` saw: the halfword at `+0x28`, the byte at `+0x46`.
    const SEEN28: u32 = DATA + 0x9430;
    const SEEN46: u32 = DATA + 0x9434;
    /// An address with no function behind it: calls to it are faked by the harness.
    const NOWHERE: u32 = 0x0068_0000;
    const CHANS: u32 = DATA + 0x1000;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_c100 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    /// A fake that answers the word `ANS + 4 * idx`.
    macro_rules! fake_ans {
        ($name:ident, $gen:path, $idx:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32(ANS + 4 * $idx));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    // Answer slots: 0 default, 1 handle lookup, 2 notes finished, 3 initialised, 4 free percent,
    // 5 memory check, 6 clamp limit (0x10, 0x11: the settings words).
    fake_ans!(f_htc, ssx3_game_base::difftest::fakes::deleted_body, 1);
    fake_ans!(
        f_time_stretch,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake_ans!(
        f_calc_pitch,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake_ans!(
        f_apply_pitch,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake_ans!(f_add_dsp, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(
        f_remove_dsp,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake_ans!(f_ee_pos, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(f_ee_add, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(
        f_ee_remove,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    /// `SND_Sinf` / `SND_Cosf`: the result in `f0` is a function of the argument `f12`.
    fn f_sinf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.f[12] ^ 0x1234_5678;
        c.pc = c.g[RA][0] as u32;
    }

    fn f_cosf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.f[12].wrapping_add(0x0f0f_0f0f);
        c.pc = c.g[RA][0] as u32;
    }
    fake_ans!(f_finished, ssx3_game_base::difftest::fakes::deleted_body, 2);
    fake_ans!(f_stop, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(f_note_on, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(f_note_off, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(f_cc, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(f_bend, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(
        f_init_patch,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake_ans!(f_is_init, ssx3_game_base::difftest::fakes::deleted_body, 3);
    fake_ans!(f_set_fx, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(f_free_pan, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(f_stop_all, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(
        f_iop_shutdown,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake_ans!(f_lock, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(f_unlock, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(f_mem_free, ssx3_game_base::difftest::fakes::deleted_body, 0);
    fake_ans!(
        f_check_free,
        ssx3_game_base::difftest::fakes::deleted_body,
        5
    );
    fake_ans!(
        f_free_percent,
        ssx3_game_base::difftest::fakes::deleted_body,
        4
    );
    fake_ans!(
        f_mutex_delete,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake_ans!(
        f_shutdown_clear,
        ssx3_game_base::difftest::fakes::deleted_body,
        0
    );
    fake_ans!(f_latency, ssx3_game_base::difftest::fakes::deleted_body, 0);

    /// `SND_NextHandleChannel(handle, cursor)`: the first `NEXT_K` calls store the next index of
    /// the script into `*cursor` and answer 1, then 0 (the cursor is left as it was).
    fn f_next(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(NEXT_N);
        c.bus.write32(NEXT_N, n + 1);
        if n < c.bus.read32(NEXT_K) {
            let cursor = c.g[A1][0] as u32;
            let idx = c.bus.read32(NEXT_IDX + 4 * (n % 8));
            c.bus.write32(cursor, idx);
            c.g[V0][0] = 1;
        } else {
            c.g[V0][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_ParseNextTag(record)`: the first `TAG_K` calls store the next `{tag, v1, v2, v3}`
    /// of the script at `record + 4` and answer 1, then 0.
    fn f_parse_tag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(TAG_N);
        c.bus.write32(TAG_N, n + 1);
        if n < c.bus.read32(TAG_K) {
            let rec = c.g[A0][0] as u32;
            for i in 0..4 {
                let v = c.bus.read32(TAGS + 16 * n + 4 * i);
                c.bus.write32(rec + 4 + 4 * i, v);
            }
            c.g[V0][0] = 1;
        } else {
            c.g[V0][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_GetConfig(cfg)`: the word at `+0x28` and the halfword at `+0x46` get answers.
    fn f_get_config(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let cfg = c.g[A0][0] as u32;
        let a = c.bus.read32(ANS + 0x40);
        let b = c.bus.read32(ANS + 0x44);
        c.bus.write32(cfg + 0x28, a);
        c.bus.write16(cfg + 0x46, b as u16);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_SetConfig(cfg)`: records the halfword at `+0x28` and the byte at `+0x46`.
    fn f_set_config(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let cfg = c.g[A0][0] as u32;
        let a = c.bus.read16(cfg + 0x28) as u32;
        let b = c.bus.read8(cfg + 0x46) as u32;
        c.bus.write32(SEEN28, a);
        c.bus.write32(SEEN46, b);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_SpuMemClampBlock(&addr, &size)`: `*size` = the smaller (signed) of `*size` and the
    /// limit `ANS[6]`.
    fn f_clamp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let size = c.g[A1][0] as u32;
        let s = c.bus.read32(size) as i32;
        let lim = c.bus.read32(ANS + 4 * 6) as i32;
        c.bus.write32(size, s.min(lim) as u32);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine; every answer is 0 (the clamp limit: none).
    fn arm(c: &mut Cpu) {
        macro_rules! slot {
            ($shard:ident, $name:ident, $fake:expr) => {
                (
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$name)),
                    $fake,
                )
            };
        }
        let slots: [(u32, fn(&mut Cpu)); 36] = [
            slot!(s13, OVERRIDE_003BA6E8, f_htc),
            slot!(s13, OVERRIDE_003BAA00, f_next),
            slot!(s13, OVERRIDE_003C3010, f_time_stretch),
            slot!(s13, OVERRIDE_003BA938, f_calc_pitch),
            slot!(s13, OVERRIDE_003C25E0, f_apply_pitch),
            slot!(s13, OVERRIDE_003C5068, f_add_dsp),
            slot!(s13, OVERRIDE_003C5128, f_remove_dsp),
            slot!(s14, OVERRIDE_003C8A40, f_ee_pos),
            slot!(s14, OVERRIDE_003C8E28, f_ee_add),
            slot!(s14, OVERRIDE_003C8EC0, f_ee_remove),
            slot!(s13, OVERRIDE_003BC770, f_sinf),
            slot!(s13, OVERRIDE_003BC840, f_cosf),
            slot!(s13, OVERRIDE_003B8EE8, f_finished),
            slot!(s13, OVERRIDE_003B9920, f_stop),
            slot!(s13, OVERRIDE_003B8F78, f_note_on),
            slot!(s13, OVERRIDE_003B9140, f_note_off),
            slot!(s13, OVERRIDE_003B91E0, f_cc),
            slot!(s13, OVERRIDE_003B93C8, f_bend),
            slot!(s13, OVERRIDE_003C7218, f_init_patch),
            slot!(s13, OVERRIDE_003C7388, f_parse_tag),
            slot!(s13, OVERRIDE_003B5440, f_is_init),
            slot!(s13, OVERRIDE_003B82B8, f_set_fx),
            slot!(s13, OVERRIDE_003BC530, f_free_pan),
            slot!(s13, OVERRIDE_003B8A38, f_stop_all),
            slot!(s13, OVERRIDE_003C2268, f_iop_shutdown),
            slot!(s13, OVERRIDE_003B58A0, f_lock),
            slot!(s13, OVERRIDE_003B58D8, f_unlock),
            slot!(s13, OVERRIDE_003B5E98, f_mem_free),
            slot!(s13, OVERRIDE_003B5C40, f_check_free),
            slot!(s13, OVERRIDE_003C6240, f_free_percent),
            slot!(s13, OVERRIDE_003C3358, f_mutex_delete),
            slot!(s13, OVERRIDE_003C5E08, f_shutdown_clear),
            slot!(s13, OVERRIDE_003C51E0, f_latency),
            slot!(s13, OVERRIDE_003B4DD8, f_get_config),
            slot!(s13, OVERRIDE_003B4FC0, f_set_config),
            slot!(s13, OVERRIDE_003C4AF8, f_clamp),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ANS + 4 * 6, 0x7fff_ffff);
    }

    /// Set the answer of the fake in slot `k`.
    fn answer(c: &mut Cpu, k: u32, v: u32) {
        c.bus.write32(ANS + 4 * k, v);
    }

    /// The channel table at `CHANS` (8 channels), the pointer in the state block.
    fn channels(c: &mut Cpu) {
        put32(c, STATE + ST_CHANNELS, CHANS);
    }

    /// The cursor script: `k` calls answer 1 with indices from the generator.
    fn script_next(c: &mut Cpu, r: &mut Rng, k: u32) {
        put32(c, NEXT_K, k);
        for i in 0..8 {
            put32(c, NEXT_IDX + 4 * i, r.next_u32() % 8);
        }
    }

    // --- Channel parameters. ------------------------------------------------------------------

    /// A negative lookup (nothing), a lookup with 0..4 channels; the parameter is stored as a
    /// halfword and passed whole.
    #[test]
    fn set_channel_param6a_boundary() {
        store_v0!(t, a_set_channel_param6a);
        run(t, 0x003b_8838, SEEDS, &|c, r, seed| {
            channels(c);
            let lookup = pick(r, &[0xffff_ffff, 0x8000_0000, 0, 3, 7]);
            answer(c, 1, lookup);
            script_next(c, r, seed % 5);
            args(c, &[r.next_u32(), r.next_u32()]);
        });
    }

    /// As the param test: the DSP is added to each channel the handle plays on; the result is
    /// the lookup, negative or not.
    #[test]
    fn apply_channel_params_boundary() {
        store_v0!(t, a_apply_channel_params);
        run(t, 0x003b_8cc8, SEEDS, &|c, r, seed| {
            channels(c);
            let lookup = pick(r, &[0xffff_ffff, 0x8000_0001, 0, 5, 0x7fff_ffff]);
            answer(c, 1, lookup);
            script_next(c, r, seed % 5);
            args(c, &[r.next_u32(), r.next_u32()]);
        });
    }

    #[test]
    fn remove_dsp_boundary() {
        store_v0!(t, a_remove_dsp);
        run(t, 0x003b_8d30, SEEDS, &|c, r, seed| {
            channels(c);
            let lookup = pick(r, &[0xffff_ffff, 0x8000_0001, 0, 5, 0x7fff_ffff]);
            answer(c, 1, lookup);
            script_next(c, r, seed % 5);
            args(c, &[r.next_u32(), r.next_u32()]);
        });
    }

    /// Lookup negative; 0..4 channels whose bend equals the new one (stops, result 0), whose
    /// bend range is zero (stops), or that change (bend byte, pitch cache cleared, pitch
    /// recalculated and applied); the new bend is an `s8` range value, also out of byte range.
    #[test]
    fn set_pitch_bend_boundary() {
        store_v0!(t, a_set_pitch_bend);
        run(t, 0x003b_c6b8, 600, &|c, r, seed| {
            channels(c);
            let lookup = pick(r, &[0xffff_ffff, 0, 2, 9]);
            answer(c, 1, lookup);
            script_next(c, r, seed % 5);
            for ch in 0..8 {
                let rec = CHANS + ch * CH_SIZE;
                let bend = pick(r, &[0, 1, 2, 0x7f, 0x80, 0xff]);
                put8(c, rec + CH_BEND, bend);
                let range = pick(r, &[0, 0, 1, 12, 0x8000, 0xffff]);
                put16(c, rec + CH_BEND_RANGE, range);
                put16(c, rec + CH_PITCH_CACHE, r.next_u32());
            }
            let bend = pick(r, &[0, 1, 2, 0x7f, 0xffff_ff80, 0xffff_ffff, 0x80, 0x1ff]);
            args(c, &[r.next_u32(), bend]);
        });
    }

    /// SPU, IOP (first voice 0..0x20) and EE channels, also both flags; counts and the
    /// gain/IOP tables are random.
    #[test]
    fn channel_get_position_boundary() {
        store_v0!(t, a_channel_get_position);
        run(t, 0x003c_4318, 600, &|c, r, _| {
            channels(c);
            for i in 0..0x400 {
                put32(c, GAINS - 0x700 + 4 * i, r.next_u32());
            }
            let first = pick(r, &[0, 1, 8, 0x20]);
            put8(c, STATE + ST_COUNT_A, first);
            let base = pick(r, &[0, 3, 0x10]);
            put8(c, STATE + ST_COUNT_B, base);
            for ch in 0..8 {
                let rec = CHANS + ch * CH_SIZE;
                let flags = pick(r, &[8, 0x100, 0, 0x108, 0x4, 0xc]);
                put16(c, rec + CH_FLAGS, flags);
            }
            answer(c, 0, r.next_u32());
            args(c, &[r.next_u32() % 8]);
        });
    }

    // --- DSP chains. --------------------------------------------------------------------------

    /// With and without the DSP flag, 0..6 voices (signed voice halfwords, counts of the first
    /// voice and the EE base).
    fn dsp_fixture(c: &mut Cpu, r: &mut Rng) {
        channels(c);
        let first = pick(r, &[0, 1, 0x18, 0xff]);
        put8(c, STATE + ST_COUNT_A, first);
        let base = pick(r, &[0, 2, 8, 0x80]);
        put8(c, STATE + ST_COUNT_B, base);
        let ch = r.next_u32() % 8;
        for i in 0..8 {
            let rec = CHANS + i * CH_SIZE;
            let flags = pick(r, &[4, 4, 4, 0, 0xc, 0x100]);
            put16(c, rec + CH_FLAGS, flags);
            let count = pick(r, &[0, 1, 2, 4, 6]);
            put8(c, rec + CH_VOICE_COUNT, count);
            for v in 0..6 {
                let small = r.next_u32() % 0x80;
                let voice = pick(r, &[0, 1, 0x20, 0xffff, 0x8000, small]);
                put16(c, rec + CH_VOICES + 2 * v, voice);
            }
        }
        answer(c, 0, r.next_u32());
        args(c, &[ch, r.next_u32()]);
    }

    #[test]
    fn channel_add_dsp_boundary() {
        store_v0!(t, a_channel_add_dsp);
        run(t, 0x003c_5068, 600, &|c, r, _| dsp_fixture(c, r));
    }

    #[test]
    fn channel_remove_dsp_boundary() {
        store_v0!(t, a_channel_remove_dsp);
        run(t, 0x003c_5128, 600, &|c, r, _| dsp_fixture(c, r));
    }

    // --- SPU memory. --------------------------------------------------------------------------

    /// No blocks (the one gap), 1..4 blocks with ascending starts and random lengths (also
    /// overlapping); the clamp limit is below, at and above the gaps (so the largest changes,
    /// and not); `*out` starts random.
    #[test]
    fn spu_mem_get_free_boundary() {
        store_v0!(t, a_spu_mem_get_free);
        run(t, 0x003c_4ec8, 900, &|c, r, seed| {
            let list = DATA + 0x2c00;
            let out = DATA + 0x2e00;
            put16(c, SYNC + SY_BLOCK_COUNT, seed % 5);
            let (ra, rb, rc) = (r.next_u32(), r.next_u32(), r.next_u32());
            let start = pick(r, &[0, 0x141, 0x300, ra & 0xffff]);
            put16(c, SYNC + SY_SPU_START, start);
            let end = pick(r, &[0x100, 0x1000, 0x8000, rb & 0xffff]);
            put16(c, SYNC + SY_SPU_END, end);
            let work = pick(r, &[0x2000, 0x7000, 0xffff, rc & 0xffff]);
            put16(c, SYNC + SY_REVERB_WORK, work);
            put32(c, SYNC + SY_BLOCK_LIST, list);
            let mut at = 0x141 + r.next_u32() % 0x400;
            for i in 0..4 {
                put16(c, list + 4 * i, at);
                put16(c, list + 4 * i + 2, r.next_u32() % 0x800);
                at = at.wrapping_add(r.next_u32() % 0xc00);
            }
            put32(c, out, r.next_u32());
            let limit = pick(r, &[0, 0x10, 0x400, 0x800, 0x7fff_ffff, 0xffff_fff0]);
            answer(c, 6, limit);
            args(c, &[out]);
        });
    }

    // --- Pan gains and tables. ----------------------------------------------------------------

    /// Angles in the u16 range and beyond, a zero denominator (`to == from`), negative values;
    /// the sine and cosine calls are faked (the blend is their `f12`).
    #[test]
    fn calc_pan_gains_boundary() {
        run(a_calc_pan_gains, 0x003b_c000, SEEDS, &|c, r, _| {
            let out = DATA + 0x2000;
            put32(c, out, r.next_u32());
            put32(c, out + 4, r.next_u32());
            let to = pick(
                r,
                &[0, 1, 0x3fff, 0x7fff, 0xffff, 0x1_0000, 0xffff_ffff, 100],
            );
            let from = pick(r, &[0, to, 0x4000, 0xffff, 0x8000, 0xffff_fffe, 7]);
            let angle = pick(r, &[0, 0x2000, 0xffff, 0x12345, 0xffff_ff00, 5]);
            args(c, &[out, to, from, angle]);
        });
    }

    #[test]
    fn free_pan_tables_boundary() {
        run(a_free_pan_tables, 0x003b_c530, 8, &|c, r, _| {
            put32(c, PAN_TABLE_PTR, r.next_u32());
        });
    }

    // --- MIDI events. -------------------------------------------------------------------------

    /// Streams of eight `{delta, status, data}` events (the last with a non-zero delta ends
    /// them): every status class (note off/on, control change, program change, bend, the end
    /// of track with and without finished notes, meta events that are not the end, classes
    /// without a handler), counters 0..2 (also wrapping), types 3 and others, an end-of-track
    /// peek at the cursor.
    #[test]
    fn midi_process_event_boundary() {
        run(a_midi_process_event, 0x003b_94b0, 1500, &|c, r, _| {
            let seq = r.next_u32() % 4;
            let sq = SEQS + seq * 0x70;
            let stream = DATA + 0x2000;
            const STATUS: [u32; 14] = [
                0x80, 0x90, 0xb0, 0xc0, 0xe0, 0xf0, 0xa0, 0xd0, 0x00, 0xf0, 0x9f, 0xbf, 0xc5, 0xe3,
            ];
            for e in 0..8 {
                let delta = if e == 7 {
                    pick(r, &[1, 5, 0xff])
                } else {
                    pick(r, &[0, 0, 0, 1, 7])
                };
                put8(c, stream + 3 * e, delta);
                let status = pick(r, &STATUS);
                let low = (r.next_u32() & 0xf) * (r.next_u32() & 1);
                put8(c, stream + 3 * e + 1, status | low);
                let rnd = r.next_u32() & 0xff;
                let data = pick(r, &[0x2f, 0x2f, 0x10, 0x7f, 0, rnd]);
                put8(c, stream + 3 * e + 2, data);
            }
            // Start at an event other than the first now and then.
            let start = stream + 3 * (r.next_u32() % 3);
            put32(c, sq + SQ_PTR, start);
            put32(c, sq + SQ_STOP_ARG, r.next_u32());
            let counter = pick(r, &[1, 1, 0, 2, 0xff]);
            put8(c, sq + SQ_COUNTER, counter);
            let kind = pick(r, &[3, 3, 0, 1, 0x83]);
            put8(c, sq + SQ_TYPE, kind);
            // The slot bytes the program change overwrites start random.
            for ch in 0..16 {
                put32(c, sq + SQ_SLOTS + 4 * ch, r.next_u32());
            }
            let finished = pick(r, &[0, 1]);
            answer(c, 2, finished);
            args(c, &[seq]);
        });
    }

    // --- Patch header. ------------------------------------------------------------------------

    /// 0..9 tags from the script: common tags (also 20, up to six of them, and 42/43 at the
    /// bound), platform tags (0x82, 0x84, 0x85, 0xa0 set the header; others and 0xad/0xae at
    /// the bound), the end tag in the middle or never; channel counts 1..8 (and 0, and 255 for
    /// the copy past the row).
    #[test]
    fn parse_pt_header_boundary() {
        run(a_parse_pt_header, 0x003b_bda0, 1200, &|c, r, seed| {
            let (hdr, out, extra) = (DATA + 0x2000, DATA + 0x2100, DATA + 0x2800);
            let src = DATA + 0x2900;
            // Dirty destinations: the clears are compared.
            for i in 0..0x30 {
                put32(c, out + 4 * i, r.next_u32());
            }
            put32(c, hdr, r.next_u32());
            for i in 0..8 {
                put32(c, extra + 4 * i, r.next_u32());
            }
            for i in 0..0x100 {
                put16(c, CHAN_ROWS + 2 * i, r.next_u32());
            }
            let k = seed % 10;
            put32(c, TAG_K, k);
            for t in 0..k {
                let kind = r.next_u32() % 8;
                let a = pick(r, &[0x82, 0x84, 0x85, 0xa0]);
                let b = pick(r, &[0xfe, 0x80, 0xad, 0xae, 0x7f, 42, 43, 0x7fff_ffff]);
                let common = r.next_u32() % 43;
                let platform = 0x80 + r.next_u32() % 0x2e;
                let d = pick(r, &[0x82, 0x85, 20, 0x84]);
                let tag = match kind {
                    0 => 20,
                    1 => a,
                    2 => b,
                    3 => common,
                    4 => platform,
                    _ => d,
                };
                let count = pick(r, &[1, 2, 3, 4, 6, 8, 0, 0x100, 0x101, 0xff]);
                let v1 = if tag == 0x82 { count } else { r.next_u32() };
                put32(c, TAGS + 16 * t, tag);
                put32(c, TAGS + 16 * t + 4, v1);
                put32(c, TAGS + 16 * t + 8, r.next_u32());
                put32(c, TAGS + 16 * t + 12, r.next_u32());
            }
            args(c, &[r.next_u32(), src, hdr, out, extra]);
        });
    }

    // --- Shutdown and small wrappers. ---------------------------------------------------------

    /// Not initialised (-14), initialised with every hook slot set or empty (bank remove,
    /// restore hooks, stream and MIDI restores), the free percentage handed back.
    #[test]
    fn shutdown_boundary() {
        store_v0!(t, a_shutdown);
        run(t, 0x003b_5320, 600, &|c, r, _| {
            let initialised = pick(r, &[0, 1, 0xff, 0xffff_ff00]);
            answer(c, 3, initialised);
            answer(c, 5, r.next_u32());
            for (i, off) in [
                ST_HOOK1,
                ST_HOOK2,
                ST_HOOK3,
                ST_BANK_REMOVE,
                ST_MIDI_RESTORE,
                ST_STREAM_RESTORE,
            ]
            .into_iter()
            .enumerate()
            {
                let v = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    NOWHERE + 0x100 * (i as u32 + 1)
                };
                put32(c, STATE + off, v);
            }
            put32(c, STATE + ST_CHANNELS, r.next_u32());
            put32(c, STATE + ST_BANK_LIST, r.next_u32());
            put8(c, STATE + ST_INSTALLED, 1);
        });
    }

    #[test]
    fn mem_check_free_boundary() {
        store_v0!(t, a_mem_check_free);
        run(t, 0x003b_5c40, 8, &|c, r, _| answer(c, 4, r.next_u32()));
    }

    /// Installed (also a negative byte) and not.
    #[test]
    fn get_output_latency_boundary() {
        store_v0!(t, a_get_output_latency);
        run(t, 0x003b_5f60, 40, &|c, r, _| {
            let installed = pick(r, &[0, 1, 0xff, 0x80]);
            put8(c, STATE + ST_INSTALLED, installed);
            answer(c, 0, r.next_u32());
        });
    }

    #[test]
    fn get_output_latency_impl_return_zero_boundary() {
        store_v0!(t, a_get_output_latency_impl_return_zero);
        // The fakes stay off: the real leaf runs on both sides.
        fakes::boundary_mapped(
            t,
            8,
            &|c, seed| {
                let _ = fakes::machine(c, seed, 0x5d00_c151, 0);
                c.pc = 0x003c_51e0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn timer_shutdown_callback_boundary() {
        run(a_timer_shutdown_callback, 0x003b_c910, 8, &|_, _, _| {});
    }

    /// The settings copy: the halfword at `+0x28` becomes the argument's low half (what
    /// `SND_SetConfig` saw is recorded), the byte at `+0x46` of the copy passes through.
    #[test]
    fn set_config28_boundary() {
        store_v0!(t, a_set_config28);
        run(t, 0x003c_52f8, 60, &|c, r, _| {
            answer(c, 0x10, r.next_u32());
            answer(c, 0x11, r.next_u32());
            args(c, &[r.next_u32()]);
        });
    }

    #[test]
    fn get_config28_boundary() {
        store_v0!(t, a_get_config28);
        run(t, 0x003c_5330, 60, &|c, r, _| {
            answer(c, 0x10, r.next_u32());
            let out = DATA + 0x2000;
            put32(c, out, r.next_u32());
            args(c, &[out]);
        });
    }

    #[test]
    fn set_config46_boundary() {
        store_v0!(t, a_set_config46);
        run(t, 0x003c_5368, 60, &|c, r, _| {
            answer(c, 0x10, r.next_u32());
            answer(c, 0x11, r.next_u32());
            args(c, &[r.next_u32()]);
        });
    }
}
