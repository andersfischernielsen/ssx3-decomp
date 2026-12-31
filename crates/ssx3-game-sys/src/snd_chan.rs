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
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;
// The functions over the channel table moved to `snd::channels`; their old paths stay.
pub use crate::snd::channels::*;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

const SINF: u32 = 0x003b_c770;
const COSF: u32 = 0x003b_c840;
const MEM_GET_FREE_PERCENT: u32 = 0x003c_6240;
const SHUTDOWN_AND_CLEAR: u32 = 0x003c_5e08;

// --- Guest data. -------------------------------------------------------------------------------

/// The second block (`SNDDRV_state`, `0x510000 - 0x5300`).
const SYNC: u32 = 0x0050_ad00;
/// The MIDI sequence table: `0x70` bytes a sequence (`0x510000 - 0x5ee0`).
const SEQS: u32 = 0x0050_a120;

// State block fields.

// Second block fields: the SPU memory block list.
const SY_BLOCK_COUNT: u32 = 0x1a98;
const SY_SPU_START: u32 = 0x1a9a;
const SY_SPU_END: u32 = 0x1a9c;
const SY_REVERB_WORK: u32 = 0x1a9e;
const SY_BLOCK_LIST: u32 = 0x1aa0;

// Channel fields (`CHANPUB`, 0x8c bytes).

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

/// The sequence record of `seq`.
fn seq_addr(seq: u32) -> u32 {
    SEQS.wrapping_add(seq.wrapping_mul(0x70))
}

// --- Channel parameters. -----------------------------------------------------------------------

// --- DSP chains. -------------------------------------------------------------------------------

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

// --- Shutdown and small wrappers. --------------------------------------------------------------

/// `int SND_MemCheckFree(void)` (0x3b5c40): the free percentage of the sound memory.
pub fn mem_check_free(c: &mut Cpu) -> R<u32> {
    gcall(c, MEM_GET_FREE_PERCENT, NO_ARGS)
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

fn a_midi_process_event(c: &mut Cpu) {
    adapt(c, e_midi_process_event)
}

fn e_midi_process_event(c: &mut Cpu, a: &Args) -> Done {
    midi_process_event(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_mem_check_free(c: &mut Cpu) {
    adapt(c, e_mem_check_free)
}

fn e_mem_check_free(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(mem_check_free(c)?))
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

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_5c40, a_mem_check_free, "SND_MemCheckFree"),
    (0x003b_94b0, a_midi_process_event, "SNDMIDI_ProcessEvent"),
    (0x003b_c000, a_calc_pan_gains, "SND_CalcPanGains"),
    (
        0x003b_c910,
        a_timer_shutdown_callback,
        "SND_TimerShutdownCallback",
    ),
    (0x003c_4ec8, a_spu_mem_get_free, "SNDI_SpuMemGetFree"),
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

    // --- Channel parameters. ------------------------------------------------------------------

    // --- DSP chains. --------------------------------------------------------------------------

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

    // --- Shutdown and small wrappers. ---------------------------------------------------------

    #[test]
    fn mem_check_free_boundary() {
        store_v0!(t, a_mem_check_free);
        run(t, 0x003b_5c40, 8, &|c, r, _| answer(c, 4, r.next_u32()));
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
