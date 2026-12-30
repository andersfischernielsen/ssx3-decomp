//! The EE side of the EA sound driver (`SND_Ee*`, `MIX_*` in the C++ reference): the software
//! mixer for the EE voices and the driver thread's pass, native (`docs/plans/single-loop.md`,
//! cluster n5, list `list-n5-snd_ee-1.txt`).
//!
//! The mixer keeps the dry output planes, voice render block and scratch buffer in Rust.
//! The mixer state (`sndmix`, 0x515b40, `SNDMIXSTATE`) and its voices (`SNDMIXVOICE`, 0x60 bytes
//! each, `sndmix.smv`) stay in guest RAM where the rest of the sound library (still register
//! level) reads and writes them; every function here reaches them through the named offsets
//! below (the C++ field names). The DSP/filter nodes, the allocator, the SIF kick and the
//! sound-library callbacks are called by address (`gcall`).
//!
//! What the register-level bodies had and these do not: cycle charges, the frames' saved
//! registers, the event delivery in their loops (native code charges no cycles), stack garbage.
//! The float argument registers `f12`/`f13` are set where the old bodies loaded a gain or level
//! there (the mix callbacks take `f12`; the boundary oracle compares both registers at every
//! call). The little stack buffers a callee reads through a pointer (the start parameters, the
//! filter parameter pairs, the outputs array of `SND_EeMix`) are lent below `sp` while the
//! callee runs (`scratch::lend`).
//!
//! `SND_EeThread` (0x3c19a8) was a never-ending loop around a semaphore wait; the thread is a
//! job (`game/bx/loopjobs.rs: snd_job`) that waits for a count of IOP ticks in typed machine
//! state and runs one pass per tick. The pass is [`ee_thread_pass`]; the guest entry itself
//! halts with a message (nothing can wait for it in a plain call).

use crate::abi::{arg, farg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, madd4};
use crate::snd_state::{
    output_channels, output_rate, read_hooks, read_set, spdif_mode, voices_iop, voices_spu,
};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Bus, Cpu};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// Cache slot addresses, never the result of the replacement check.
macro_rules! native_port {
    ($at:expr, $port:expr) => {{
        static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
        !SLOT
            .get_or_init(|| ssx3_game_base::ports::slot($at))
            .rehooked($port)
    }};
}

pub(super) use native_port;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still register-level (called by address). --------------------------------

/// `SND_Lock` / `SND_Unlock` (the SND mutex), `SND_MemAlloc(size)`, `SND_MemFree(p)`.
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
#[cfg(test)]
const LOWPASS_SET_PARAMS: u32 = 0x003c_a8a0;
#[cfg(test)]
const HIGHPASS_SET_CUTOFF: u32 = 0x003c_a9d8;
#[cfg(test)]
const MIX_DECLICK16: u32 = 0x003c_7600;
#[cfg(test)]
const RESAMPLE_SET_RATE: u32 = 0x003c_b538;
#[cfg(test)]
const MIX_ADD_RAMP16: u32 = 0x003c_7828;
/// The EE mixer's own entries (called by address from each other).
const VOICE_MIX_RAMP: u32 = 0x003c_7ab0;
const VOICE_FINISH: u32 = 0x003c_8430;
const VOICE_STOP: u32 = 0x003c_8468;
const MIX_BLOCK_FN: u32 = 0x003c_85d0;
const MIX_FN: u32 = 0x003c_8968;
const MIXER_INIT_MIX_FUNC: u32 = 0x003c_8128;
/// `SND_EeMixScaledVu0`, the mix routine `MIX_reset` installs.
const MIX_SCALED: u32 = 0x003c_bb78;
/// `SNDI_New` / `SNDI_Delete` and their installers (`CODASetNew` / `CODASetDelete`).
const DEC_ALLOC_FN: u32 = 0x003c_7cc0;
const DEC_FREE_FN: u32 = 0x003c_7ce0;
const REGISTER_PCM16: u32 = 0x003c_9268;
const REGISTER_EAXA: u32 = 0x003c_92b0;
const REGISTER_UTK: u32 = 0x003c_92f8;
const MEMSET: u32 = 0x0041_6210;
const RUN_CHANGE_CALLBACKS: u32 = 0x003b_54e0;
const MEM_COPY: u32 = 0x003c_51e8;
const RELEASE_FINISHED_VOICES: u32 = 0x003c_1298;
const SAVE_SPR_DMA: u32 = 0x003c_09b8;
const RESTORE_SPR_DMA: u32 = 0x003c_0a60;
const RUN_STREAM_CALLBACKS: u32 = 0x003c_7080;

// --- Guest data. ---------------------------------------------------------------------------------

/// `sndmix` (`SNDMIXSTATE`, 0x1e4 bytes): the software mixer's state.
const MIXER: u32 = 0x0051_5b40;
/// `mc.inputchannels` (the voices) and `mc.outputchannels` (the buses), bytes.
const IN_CHANNELS: u32 = 0x4;
const OUT_CHANNELS: u32 = 0x5;
/// `mc.chanovercallback`: the hook a finished voice is reported through.
const CHAN_OVER_CALLBACK: u32 = 0x8;
/// `outputframeincr` (u16): bytes the output pointers advance per slice.
const OUTPUT_FRAME_INCR: u32 = 0xc;
/// `resamplequality` (byte).
const RESAMPLE_QUALITY: u32 = 0xe;
/// `unk_0F`: the effect (wet) bus is on while it is nonzero.
const WET_ACTIVE: u32 = 0xf;
/// `fxadd`: the post-mix hook.
const POST_MIX: u32 = 0x10;
/// `punalignedtempbuf[2]` and `ptempbuf[2]`; `ptempbuf[0]` is the filter scratch buffer,
/// `ptempbuf[1]` the block a voice renders into.
const UNALIGNED_TEMPBUF: u32 = 0xa8;
const TEMPBUF: u32 = 0xb0;
/// `punalignedmixbuf[6]` and `pmixbuf[6]`.
const UNALIGNED_MIXBUF: u32 = 0xb8;
const MIXBUF: u32 = 0xd0;
/// `stoppedvoiceaccdry[6]` / `stoppedvoiceaccwet`: leftover levels of stopped voices.
const STOPPED_DRY: u32 = 0xe8;
const STOPPED_WET: u32 = 0x100;
/// `outputfilterhead[6]` and, per bus, `ft16s[i]` (0x1c bytes each: `+0x18` u16, `+0x1a` byte).
const OUTPUT_FILTER_HEAD: u32 = 0x104;
const FT16S: u32 = 0x134;
const FT16_SIZE: u32 = 0x1c;
/// `smv`: the voice array; `mix`: the mix routine (`(n, src, dst, gain in f12)`).
const SMV: u32 = 0x1dc;
const MIX: u32 = 0x1e0;
/// Bytes of the fast-RAM pool left (the word after the state block).
const POOL_LEFT: u32 = 0x1e4;
/// Per bus (relative to its `pmixbuf` slot): the bus's effect node (`plps`) and output stage
/// (`outputfilterhead`).
const BUS_FX: u32 = 0x4c;
const BUS_OUT: u32 = 0x34;

/// The effect-send buffer (`MIX_fxSendBuffer`).
const FX_SEND_BUFFER: u32 = 0x0051_5d80;
/// The word after the buffer's 0x1800 bytes that mixing into it clears.
const FX_SEND_FLAG: u32 = FX_SEND_BUFFER + 0x1800;

/// `SNDMIXVOICE` (0x60 bytes).
const VOICE_SIZE: u32 = 0x60;
const V_STATUS: u32 = 0x0;
const V_GAIN_CHANGED: u32 = 0x1;
const V_DRY_PREV: u32 = 0x4;
const V_DRY_GAIN: u32 = 0x1c;
const V_WET_PREV: u32 = 0x34;
const V_WET_GAIN: u32 = 0x38;
const V_LAST_MIXED: u32 = 0x3c;
const V_FILTER_HEAD: u32 = 0x40;
const V_GETFRAME: u32 = 0x44;
const V_PUPS: u32 = 0x48;
const V_PTSS: u32 = 0x4c;
const V_RESAMPLER: u32 = 0x50;
const V_CLIP: u32 = 0x54;
const V_LOWPASS: u32 = 0x58;
const V_HIGHPASS: u32 = 0x5c;
/// A filter node: `restorefn` (+4), the next node (+8), the order (+0x18, u16), the requester
/// byte (+0x1a).
const N_RESTORE: u32 = 0x4;
const N_NEXT: u32 = 0x8;
const N_ORDER: u32 = 0x18;
const N_REQUESTER: u32 = 0x1a;

/// The driver state (`sndgs`, 0x50a8e8): the channel array and the thread's hooks (its settings,
/// the output rate, the voice counts and the fast-RAM pool, are typed: `snd_state`).
const SND_STATE: u32 = 0x0050_a8e8;
#[cfg(test)]
const S_POOL_ADDR: u32 = 0x64;
#[cfg(test)]
const S_POOL_SIZE: u32 = 0x68;
#[cfg(test)]
const S_RATE: u32 = 0x2a;
#[cfg(test)]
const S_SPEAKERS: u32 = 0x47;
#[cfg(test)]
const S_OUTPUT_MODE: u32 = 0x49;
#[cfg(test)]
const S_EE_VOICE_BASE: u32 = 0x2f;
#[cfg(test)]
const S_VOICE_BASE: u32 = 0x30;
const S_CHANNELS: u32 = 0x1f0;
const S_TICKS: u32 = 0x1c0;
const S_HOOK_A: u32 = 0x328;
const S_HOOK_B: u32 = 0x32c;
const S_TAG_WORD: u32 = 0x330;
/// A channel record (`0x8c` bytes): the sub-voice indices (`+6`, five halfwords) and the master
/// channel (`+0x28`, -1 for none).
const CHANNEL_SIZE: u32 = 0x8c;
const CH_SUBVOICES: u32 = 0x6;
const CH_MASTER: u32 = 0x28;

/// The second driver block (0x50ad00): the thread's flags and its output buffers.
const SND_SYNC: u32 = 0x0050_ad00;
const Y_SERVICE_FLAG: u32 = 0x1aa8;
const Y_MIX_FLAG: u32 = 0x1aad;
const Y_SPR_FLAG: u32 = 0x1aae;
const Y_BLOCK_SIZE: u32 = 0x1ab0;
const Y_MIX_OUTS: u32 = 0x1abc;
const Y_COPY_DST: u32 = 0x1ac0;
const Y_OUT_HOOK_ARG: u32 = 0x1adc;
const Y_OUT_HOOK_SIZE: u32 = 0x1af4;
const Y_OUT_HOOK_BUF: u32 = 0x1afc;
const Y_STATUS_DST: u32 = 0x800;
const Y_STATUS_SRC: u32 = 0xa40;
const Y_STATUS_BYTES: u32 = 0x240;
const Y_SWAP_A: u32 = 0xcb4;
const Y_SWAP_B: u32 = 0xcb8;
/// Globals: the pre-mix hook, the last hook, the output hook, the tag buffer.
const PRE_MIX_HOOK: u32 = 0x0044_c46c;
const LAST_HOOK: u32 = 0x0044_c470;
#[cfg(test)]
const OUTPUT_HOOK: u32 = 0x0050_c848;
const TAG_BUFFER: u32 = 0x0050_c800;
/// The resampler's mode byte (`D_0050AA62`).
const RESAMPLE_MODE: u32 = 0x0050_aa62;

// --- Helpers. --------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

fn rd16s(c: &mut Cpu, a: u32) -> i32 {
    c.lh(a) as u16 as i16 as i32
}

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn rd8s(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as u8 as i8 as i32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

/// The voice record `index` of the mixer.
fn voice_at(c: &mut Cpu, index: u32) -> u32 {
    rd32(c, MIXER + SMV).wrapping_add(index.wrapping_mul(VOICE_SIZE))
}

/// The number of outputs, as the signed value the loops compare against.
fn buses(c: &mut Cpu) -> i32 {
    rd8(c, MIXER + OUT_CHANNELS) as i32
}

fn is_zero(bits: u32) -> bool {
    FpuF32(bits).eq_s(FpuF32::ZERO)
}

/// `SND_MemAlloc(size)` into `slot`, then the node header every DSP node gets: `restorefn`
/// cleared, the order (`order`) and, optionally, the requester byte. Returns the node.
fn new_node(c: &mut Cpu, slot: u32, size: u32, order: u32, requester: Option<u32>) -> R<u32> {
    let node = crate::snd_memory::call_mem_alloc(c, size)?;
    wr32(c, slot, node);
    wr32(c, node + N_RESTORE, 0);
    let at = rd32(c, slot);
    wr16(c, at + N_ORDER, order);
    if let Some(r) = requester {
        let at = rd32(c, slot);
        wr8(c, at + N_REQUESTER, r);
    }
    Ok(node)
}

/// Unlink the node in `slot` from the voice's chain, free it and clear the slot.
fn drop_node(c: &mut Cpu, voice: u32, slot: u32) -> R<()> {
    let node = rd32(c, slot);
    crate::snd_dsp::call_dsp_remove(c, voice + V_FILTER_HEAD, node)?;
    let node = rd32(c, slot);
    crate::snd_memory::call_mem_free(c, node)?;
    wr32(c, slot, 0);
    Ok(())
}

/// Link the node in `slot` into the voice's chain (sorted by order).
fn link_node(c: &mut Cpu, voice: u32, slot: u32) -> R<()> {
    let node = rd32(c, slot);
    crate::snd_memory::call_dsp_insert_sorted(c, voice + V_FILTER_HEAD, node)?;
    Ok(())
}

/// Round `slot`'s pointer up to 64 bytes, a word at a time (as the old loop did).
fn align64(c: &mut Cpu, slot: u32) {
    let mut p = rd32(c, slot);
    while p & 0x3f != 0 {
        p = p.wrapping_add(4);
        wr32(c, slot, p);
    }
}

// --- Voice setup. ------------------------------------------------------------------------------------

/// `void SND_EeVoiceSetVolume(int voice, int channel, float volume)` (0x3c8560,
/// `SNDMIX_setdrygain`): the wanted gain of one output channel; the voice's gains are marked
/// changed.
pub fn voice_set_volume(c: &mut Cpu, voice: u32, channel: u32, volume: u32) {
    let at = voice_at(c, voice).wrapping_add(channel << 2);
    wr32(c, at + V_DRY_GAIN, volume);
    let v = voice_at(c, voice);
    wr8(c, v + V_GAIN_CHANGED, 1);
}

/// `void SND_EeVoiceSetAuxSend(int voice, int send, float level)` (0x3c8598,
/// `SNDMIX_setwetgain`): the wanted effect-send gain; the gains are marked changed.
pub fn voice_set_aux_send(c: &mut Cpu, voice: u32, send: u32, level: u32) {
    let at = voice_at(c, voice).wrapping_add(send << 2);
    wr32(c, at + V_WET_GAIN, level);
    let v = voice_at(c, voice);
    wr8(c, v + V_GAIN_CHANGED, 1);
}

/// `void SND_EeVoiceActivate(int voice)` (0x3c83a0, `MIX_play`): the voice starts from its
/// wanted gains (the current ones are set to them, the last mixed sample cleared) and is
/// playing (state 2).
pub fn voice_activate(c: &mut Cpu, voice: u32) {
    let v = voice_at(c, voice);
    wr32(c, v + V_LAST_MIXED, 0);
    wr8(c, v + V_GAIN_CHANGED, 0);
    // The effect send (one bus).
    let wet = rd32(c, v + V_WET_GAIN);
    wr32(c, v + V_WET_PREV, wet);
    // The outputs.
    if buses(c) != 0 {
        let mut i = 0u32;
        loop {
            let g = rd32(c, v + V_DRY_GAIN + 4 * i);
            wr32(c, v + V_DRY_PREV + 4 * i, g);
            i += 1;
            if (i as i32) >= buses(c) {
                break;
            }
        }
    }
    wr8(c, v + V_STATUS, 2);
}

/// `void SND_EeVoiceStop(int voice)` (0x3c8468, `MIX_stop`): the voice's last mixed sample times
/// its current gains is added to the leftover levels (`MIXI_interpolateto0` fades them out), its
/// filter nodes are released (`restorefn`) and freed, and it is idle (state 0). PS2 float
/// arithmetic: the sums reach the guest.
pub fn voice_stop(c: &mut Cpu, voice: u32) -> R<()> {
    let v = voice_at(c, voice);
    let prev = FpuF32(rd32(c, v + V_WET_PREV));
    let last = FpuF32(rd32(c, v + V_LAST_MIXED));
    let acc = FpuF32(rd32(c, MIXER + STOPPED_WET));
    wr32(c, MIXER + STOPPED_WET, (acc + prev * last).0);
    if buses(c) != 0 {
        let mut i = 0u32;
        loop {
            let prev = FpuF32(rd32(c, v + V_DRY_PREV + 4 * i));
            let last = FpuF32(rd32(c, v + V_LAST_MIXED));
            let acc = FpuF32(rd32(c, MIXER + STOPPED_DRY + 4 * i));
            wr32(c, MIXER + STOPPED_DRY + 4 * i, (acc + prev * last).0);
            i += 1;
            if (i as i32) >= buses(c) {
                break;
            }
        }
    }
    // The filter chain: `restorefn(node)` when set, then free the node. (At least one node, as
    // the old loop ran.)
    loop {
        let node = rd32(c, v + V_FILTER_HEAD);
        let restore = rd32(c, node + N_RESTORE);
        if restore != 0 {
            gcall(c, restore, [node])?;
        }
        let node = rd32(c, v + V_FILTER_HEAD);
        let next = rd32(c, node + N_NEXT);
        crate::snd_memory::call_mem_free(c, node)?;
        wr32(c, v + V_FILTER_HEAD, next);
        if next == 0 {
            break;
        }
    }
    wr8(c, v + V_STATUS, 0);
    Ok(())
}

/// `void SND_EeVoiceFinish(int voice)` (0x3c8430, `MIXI_stop`): stop the voice, then report it
/// through the mixer's `chanovercallback`.
pub fn voice_finish(c: &mut Cpu, voice: u32) -> R<()> {
    call_voice_stop(c, voice)?;
    let hook = rd32(c, MIXER + CHAN_OVER_CALLBACK);
    gcall(c, hook, [voice])?;
    Ok(())
}

/// The arguments of `SND_EeVoiceStart` (`MIX_playinit`): the register ones, then the stack ones.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceStart {
    /// The mixer voice.
    pub id: u32,
    /// The sample format (8, 10, 4, 22, 16, 23 pick the decoder row).
    pub fmt: u32,
    /// The play type (1: mono, 0: stereo, others: other).
    pub ch: u32,
    pub a: u32,
    pub b: u32,
    /// The time-stretch data, or 0.
    pub strm: u32,
    pub c: u32,
    pub g: u32,
    /// Stack arguments 9 and 10 (`d`, `f`; `f` also picks the variant of play type 1).
    pub d: u32,
    pub f: u32,
    /// Stack argument 13 (the platform version) and 14 (the order byte stored in every node).
    pub e: u32,
    pub prio: u32,
}

/// `void SND_EeVoiceStart(...)` (0x3c8158, `MIX_playinit`): builds the voice's decoder (the
/// format's start function gets a `SND_MemAlloc` block and the parameter block, and is linked into
/// the voice's chain with order 0xf0) and, for stretched sounds, a time-stretch node (order 0xc8);
/// the voice is set up (state 1).
pub fn voice_start(c: &mut Cpu, p: VoiceStart) -> R<()> {
    let ent = voice_at(c, p.id);
    for off in [
        V_FILTER_HEAD,
        V_PUPS,
        V_RESAMPLER,
        V_LOWPASS,
        V_HIGHPASS,
        V_PTSS,
    ] {
        wr32(c, ent + off, 0);
    }
    // The decoder table row (-1 for an unknown format: the table is then read one row early, as
    // the old index arithmetic did) and column.
    let row: i32 = match p.fmt {
        8 => 0,
        0xa => 1,
        4 => 2,
        0x16 => 3,
        0x10 => 4,
        0x17 => 5,
        _ => -1,
    };
    let col: u32 = if p.ch == 1 {
        if (p.f as i32) < 1 { 0 } else { 1 }
    } else if p.ch != 0 {
        0
    } else {
        2
    };
    let index = (col << 2).wrapping_add((row as u32).wrapping_mul(12));
    let start_slot = (MIXER + 0x18).wrapping_add(index);
    if rd32(c, start_slot) != 0 {
        let size = rd32(c, (MIXER + 0x60).wrapping_add(index));
        new_node(c, ent + V_PUPS, size, 0xf0, Some(p.prio))?;
        let flag = rd8(c, RESAMPLE_MODE);
        let start_fn = rd32(c, start_slot);
        let node = rd32(c, ent + V_PUPS);
        let result = lend(c, 0x30, |c, blk| -> R<u32> {
            // `UNPACKINITPARAMS`: the arguments, the constant 1 (16-bit output), the voice, the
            // resampler mode and the result slot (the decoder's get-frame function).
            wr32(c, blk, p.a);
            wr32(c, blk + 0x4, p.b);
            wr32(c, blk + 0x8, p.c);
            wr32(c, blk + 0xc, p.g);
            wr32(c, blk + 0x10, p.d);
            wr32(c, blk + 0x14, p.f);
            wr32(c, blk + 0x18, 1);
            wr32(c, blk + 0x1c, p.id);
            wr32(c, blk + 0x20, flag);
            wr32(c, blk + 0x24, p.e);
            wr32(c, blk + 0x28, 0);
            gcall(c, start_fn, [node, blk])?;
            Ok(rd32(c, blk + 0x28))
        })?;
        wr32(c, ent + V_GETFRAME, result);
        link_node(c, ent, ent + V_PUPS)?;
    }
    if p.strm != 0 {
        // The stretch stage names no voice for the non-mono play types.
        let voice_arg = if p.ch != 0 { u32::MAX } else { p.id };
        new_node(c, ent + V_PTSS, 0x1828, 0xc8, Some(p.prio))?;
        let node = rd32(c, ent + V_PTSS);
        crate::snd_dsp::call_dsp_stretch_init(c, node, p.strm, voice_arg)?;
        link_node(c, ent, ent + V_PTSS)?;
    }
    wr8(c, ent + V_STATUS, 1);
    Ok(())
}

/// `void SND_EeVoiceSetPitch(int voice, int pitch)` (0x3c8a88, `MIX_setpitch`): the resampling
/// ratio, at most 0x20000 (2.0 in 16.16); the voice's resampler node is created (order 0xa0)
/// and linked in on first use.
pub fn voice_set_pitch(c: &mut Cpu, voice: u32, pitch: i32) -> R<()> {
    let rate = pitch.min(0x2_0000);
    let ent = voice_at(c, voice);
    if rd32(c, ent + V_RESAMPLER) == 0 {
        new_node(c, ent + V_RESAMPLER, 0x38, 0xa0, Some(0))?;
        let _big = (rd8(c, MIXER + RESAMPLE_QUALITY) >= 0x32) as u32;
        let _mode = rd8(c, RESAMPLE_MODE);
        let node = rd32(c, ent + V_RESAMPLER);
        crate::snd_dsp::call_dsp_resample_init(c, node)?;
        link_node(c, ent, ent + V_RESAMPLER)?;
    }
    let node = rd32(c, ent + V_RESAMPLER);
    crate::snd_dsp::call_dsp_resample_set_rate(c, node, rate as u32)?;
    Ok(())
}

/// `void SND_EeVoiceSetTimeStretch(int voice, float ratio)` (0x3c8b40, `MIX_settimemult`): pass
/// the ratio to the voice's time-stretch node, if it has one.
pub fn voice_set_time_stretch(c: &mut Cpu, voice: u32, ratio: u32) -> R<()> {
    let ent = voice_at(c, voice);
    let node = rd32(c, ent + V_PTSS);
    if node != 0 {
        crate::snd_dsp::call_stretch_set_ratio(c, node, ratio)?;
    }
    Ok(())
}

/// `void SND_EeVoiceSetDistortion(int voice, int amount)` (0x3c8b80, `MIX_setClipFilter`): a
/// positive amount sets the voice's clipping filter (a node of order 0x78, created and linked in
/// on first use); zero or less unlinks and frees it.
pub fn voice_set_distortion(c: &mut Cpu, voice: u32, amount: i32) -> R<()> {
    let ent = voice_at(c, voice);
    if amount <= 0 {
        if rd32(c, ent + V_CLIP) != 0 {
            drop_node(c, ent, ent + V_CLIP)?;
        }
        return Ok(());
    }
    if rd32(c, ent + V_CLIP) == 0 {
        new_node(c, ent + V_CLIP, 0x50, 0x78, None)?;
        let node = rd32(c, ent + V_CLIP);
        crate::snd_dsp::call_dsp_distortion_init(c, node)?;
        link_node(c, ent, ent + V_CLIP)?;
    }
    let node = rd32(c, ent + V_CLIP);
    crate::snd_dsp::call_dsp_distortion_set_amount(c, node, amount as u32)?;
    Ok(())
}

/// `void SND_EeVoiceSetHighpass(int voice, int cutoff)` (0x3c8c30, `MIX_sethighpass`): a positive
/// cutoff (Hz) sets the voice's FIR high-pass node (0x120 bytes, order 0x50, created and linked in
/// on first use) to `{cutoff << 8, rate << 8}`; zero or less unlinks and frees it.
pub fn voice_set_highpass(c: &mut Cpu, voice: u32, cutoff: i32) -> R<()> {
    let ent = voice_at(c, voice);
    if cutoff <= 0 {
        if rd32(c, ent + V_HIGHPASS) != 0 {
            drop_node(c, ent, ent + V_HIGHPASS)?;
        }
        return Ok(());
    }
    if rd32(c, ent + V_HIGHPASS) == 0 {
        new_node(c, ent + V_HIGHPASS, 0x120, 0x50, Some(0))?;
        let node = rd32(c, ent + V_HIGHPASS);
        crate::snd_dsp::call_dsp_fir_highpass_init(c, node)?;
        link_node(c, ent, ent + V_HIGHPASS)?;
    }
    let rate = output_rate(c);
    lend(c, 0x10, |c, params| {
        wr32(c, params, (cutoff as u32) << 8);
        wr32(c, params + 4, rate << 8);
        let node = rd32(c, ent + V_HIGHPASS);
        crate::snd_dsp::call_dsp_fir_highpass_set_cutoff(c, node, params)?;
        Ok(())
    })
}

/// `void SND_EeVoiceSetLowpass(int voice, float cutoff)` (0x3c8d00): a cutoff below 1.0 (a
/// fraction of the output rate) sets the voice's low-pass node (0x28 bytes, order 0x28, created
/// and linked in on first use) to `{round(cutoff * rate) << 7, rate << 8, 0x100}`; 1.0 or more
/// unlinks and frees it. PS2 float arithmetic: the product and the rounding reach the guest.
pub fn voice_set_lowpass(c: &mut Cpu, voice: u32, cutoff: u32) -> R<()> {
    let cutoff = FpuF32(cutoff);
    let ent = voice_at(c, voice);
    if !cutoff.lt(FpuF32::ONE) {
        if rd32(c, ent + V_LOWPASS) != 0 {
            drop_node(c, ent, ent + V_LOWPASS)?;
        }
        return Ok(());
    }
    if rd32(c, ent + V_LOWPASS) == 0 {
        new_node(c, ent + V_LOWPASS, 0x28, 0x28, Some(0))?;
        let node = rd32(c, ent + V_LOWPASS);
        crate::snd_dsp::call_dsp_lowpass_init(c, node)?;
        link_node(c, ent, ent + V_LOWPASS)?;
    }
    let rate = output_rate(c);
    let scaled = cutoff * FpuF32::from_i32(rate as i32);
    // Round half away from zero (add +-0.5, truncate).
    let half = if scaled.lt(FpuF32::ZERO) {
        FpuF32(0xbf00_0000)
    } else {
        FpuF32(0x3f00_0000)
    };
    let cut = ((half + scaled).to_i32() as u32) << 7;
    lend(c, 0x10, |c, params| {
        wr32(c, params + 4, rate << 8);
        wr32(c, params, cut);
        wr32(c, params + 8, 0x100);
        // The old body leaves the scaled cutoff in f12 (compared at the call).
        c.f[12] = scaled.0;
        let node = rd32(c, ent + V_LOWPASS);
        crate::snd_dsp::call_dsp_lowpass_set_params(c, node, params)?;
        Ok(())
    })
}

// --- Voice queries. ------------------------------------------------------------------------------------

/// The channel index of voice `voice`: the voice plus the two index bases of the driver state.
fn channel_index(c: &mut Cpu, voice: u32) -> u32 {
    let a = voices_spu(c);
    let b = voices_iop(c);
    voice.wrapping_add(a).wrapping_add(b)
}

/// The master channel of channel `index` (a halfword, -1 for none).
fn channel_master(c: &mut Cpu, index: u32) -> i32 {
    let chans = rd32(c, SND_STATE + S_CHANNELS);
    rd16s(
        c,
        chans.wrapping_add(index.wrapping_mul(CHANNEL_SIZE)) + CH_MASTER,
    )
}

/// `int SND_EeVoiceGetMasterChannel(int voice)` (0x3ce0e0, `SNDDRV_getmastervoice`): the
/// voice's master channel, or its own channel index when it has none.
pub fn voice_get_master_channel(c: &mut Cpu, voice: u32) -> u32 {
    let index = channel_index(c, voice);
    let master = channel_master(c, index);
    if master == -1 { index } else { master as u32 }
}

/// `int SND_EeVoiceGetSubIndex(int voice)` (0x3ce118, `SNDDRV_getsamplechan`): the 1-based slot
/// (1..5) of the voice's channel among its master's sub-voice halfwords, 0 when it has no master
/// or is not listed.
pub fn voice_get_sub_index(c: &mut Cpu, voice: u32) -> u32 {
    let index = channel_index(c, voice);
    let master = channel_master(c, index);
    if master == -1 {
        return 0;
    }
    let chans = rd32(c, SND_STATE + S_CHANNELS);
    let subs = chans
        .wrapping_add((master as u32).wrapping_mul(CHANNEL_SIZE))
        .wrapping_add(CH_SUBVOICES);
    for slot in 1..=5u32 {
        if rd16s(c, subs.wrapping_add(2 * (slot - 1))) == index as i32 {
            return slot;
        }
    }
    0
}

// --- The mixer. ---------------------------------------------------------------------------------------

/// `void SND_EeMixerInitMixFunc()` (0x3c8128, `MIX_reset`): the mix routine and the output step
/// (0x400 bytes per slice).
pub fn mixer_init_mix_func(c: &mut Cpu) {
    wr32(c, MIXER + MIX, MIX_SCALED);
    wr16(c, MIXER + OUTPUT_FRAME_INCR, 0x400);
}

/// `void SND_EeMixerSetMode(int quality)` (0x3c8148, `MIX_setresamplequality`).
pub fn mixer_set_mode(c: &mut Cpu, quality: u32) {
    wr8(c, MIXER + RESAMPLE_QUALITY, quality);
}

/// One buffer of `SND_EeMixerInit`: from the fast-RAM pool while it has `size` bytes left, else
/// `SND_MemAlloc`. The raw pointer goes into both arrays (`raw`, `aligned`, slot `i`); the second
/// is then aligned.
fn take_buffer(c: &mut Cpu, pool: &mut u32, size: u32, arrays: (u32, u32), i: u32) -> R<()> {
    let (raw, aligned) = arrays;
    let left = rd32(c, MIXER + POOL_LEFT);
    if left >= size {
        wr32(c, MIXER + raw + 4 * i, *pool);
        wr32(c, MIXER + aligned + 4 * i, *pool);
        wr32(c, MIXER + POOL_LEFT, left - size);
        *pool = pool.wrapping_add(size);
    } else {
        let p = crate::snd_memory::call_mem_alloc(c, size)?;
        wr32(c, MIXER + raw + 4 * i, p);
        wr32(c, MIXER + aligned + 4 * i, p);
    }
    align64(c, MIXER + aligned + 4 * i);
    Ok(())
}

/// `void SND_EeMixerInit(const SndMixerConfig *cfg)` (0x3c7d00, `MIX_create`): installs the decoder
/// allocator, copies the 12-byte configuration into the mixer, and under the SND lock takes two
/// 0x2058-byte scratch buffers and one 0x840-byte buffer per output from the fast-RAM pool (or
/// `SND_MemAlloc`; the working pointers are aligned to 64 bytes) and allocates and clears the
/// voice array (0x60 bytes per input); then registers the decoders and the mix routine and gives
/// each output a clip stage on its filter chain and a cleared 0x800-byte buffer.
pub fn mixer_init(c: &mut Cpu, cfg: u32) -> R<()> {
    crate::snd_dec::call_dec_set_alloc_func(c, DEC_ALLOC_FN)?;
    crate::snd_dec::call_dec_set_free_func(c, DEC_FREE_FN)?;
    wr8(c, MIXER + WET_ACTIVE, 0);
    let mut config = [0u8; 12];
    for (i, b) in config.iter_mut().enumerate() {
        *b = c.lbu(cfg.wrapping_add(i as u32)) as u8;
    }
    for (i, b) in config.iter().enumerate() {
        c.sb(MIXER + i as u32, *b as u64);
    }
    gcall(c, SND_LOCK, NO_ARGS)?;
    let mut pool = read_set(c, |s| s.fast_ram_addr);
    let size = read_set(c, |s| s.fast_ram_size);
    wr32(c, MIXER + POOL_LEFT, size);
    for i in 0..2 {
        take_buffer(c, &mut pool, 0x2058, (UNALIGNED_TEMPBUF, TEMPBUF), i)?;
    }
    let scratch = scratch_base(c);
    if crate::snd_memory::in_heap(c, scratch, Scratch::SIZE) {
        c.object::<Scratch>(scratch);
    }
    let block = rd32(c, MIXER + TEMPBUF + 4);
    if crate::snd_memory::in_heap(c, block, RenderBlock::SIZE) {
        c.object::<RenderBlock>(block);
    }
    if buses(c) != 0 {
        let mut i = 0u32;
        loop {
            take_buffer(c, &mut pool, 0x840, (UNALIGNED_MIXBUF, MIXBUF), i)?;
            i += 1;
            if (i as i32) >= buses(c) {
                break;
            }
        }
    }
    let inputs = rd8(c, MIXER + IN_CHANNELS);
    if inputs != 0 {
        let voices = crate::snd_memory::call_mem_alloc(c, inputs * VOICE_SIZE)?;
        wr32(c, MIXER + SMV, voices);
        let bytes = rd8(c, MIXER + IN_CHANNELS) * VOICE_SIZE;
        ssx3_game_libc::mem::call_memset(c, voices, 0, bytes)?;
    }
    gcall(c, SND_UNLOCK, NO_ARGS)?;
    gcall(c, REGISTER_PCM16, NO_ARGS)?;
    gcall(c, REGISTER_EAXA, NO_ARGS)?;
    gcall(c, REGISTER_UTK, NO_ARGS)?;
    gcall(c, MIXER_INIT_MIX_FUNC, NO_ARGS)?;
    if buses(c) != 0 {
        let mut i = 0u32;
        loop {
            let head = MIXER + OUTPUT_FILTER_HEAD + 4 * i;
            let ft = MIXER + FT16S + FT16_SIZE * i;
            wr32(c, head, 0);
            crate::snd_dsp::call_dsp_clip16_init(c, ft)?;
            wr16(c, ft + 0x18, 0);
            wr8(c, ft + 0x1a, 0);
            crate::snd_memory::call_dsp_insert_sorted(c, head, ft)?;
            let buf = rd32(c, MIXER + MIXBUF + 4 * i);
            ssx3_game_libc::mem::call_memset(c, buf, 0, DryBus::SIZE)?;
            if crate::snd_memory::in_heap(c, buf, DryBus::SIZE) {
                c.object::<DryBus>(buf);
            }
            i += 1;
            if (i as i32) >= buses(c) {
                break;
            }
        }
    }
    Ok(())
}

ssx3_ee_rt::guest_struct! {
    /// One aligned output plane. The allocation's alignment slop stays in RAM.
    pub(super) struct DryBus: 0x800 {
        0 => pub(super) samples: [u32; 512],
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// The first 512 words of ptempbuf[1] hold a rendered voice or FX return.
    /// A filter's extra workspace past that stays in the 0x2058 allocation.
    pub(super) struct RenderBlock: 0x800 {
        0 => pub(super) samples: [u32; 512],
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// ptempbuf[0], including room for a decoder's end padding.
    pub(super) struct Scratch: 0x2000 {
        0 => pub(super) samples: [u32; 2048],
    }
    partial: true
}

pub(super) fn scratch_base(c: &mut Cpu) -> u32 {
    rd32(c, MIXER + TEMPBUF)
}

/// A contiguous word buffer with a guest cursor. Resolve its backing
/// once, before entering the kernel. The caller checks the entire range.
pub(super) struct Words<'a> {
    pub(super) base: u32,
    pub(super) samples: Option<&'a mut [u32]>,
}
impl Words<'_> {
    pub(super) fn guest() -> Self {
        Self {
            base: 0,
            samples: None,
        }
    }

    pub(super) fn copy(&mut self, bus: &mut Bus, at: u32, samples: &[u32]) {
        if let Some(dst) = &mut self.samples {
            let i = (at.wrapping_sub(self.base) >> 2) as usize;
            dst[i..i + samples.len()].copy_from_slice(samples);
        } else {
            for (i, &v) in samples.iter().enumerate() {
                bus.write32(at.wrapping_add(4 * i as u32), v);
            }
        }
    }

    #[inline]
    pub(super) fn get(&self, bus: &mut Bus, at: u32) -> u32 {
        match &self.samples {
            Some(s) => s[(at.wrapping_sub(self.base) >> 2) as usize],
            None => bus.read32(at),
        }
    }

    #[inline]
    pub(super) fn write(&mut self, bus: &mut Bus, at: u32, v: u32) {
        match &mut self.samples {
            Some(s) => s[(at.wrapping_sub(self.base) >> 2) as usize] = v,
            None => bus.write32(at, v),
        }
    }
}

pub(super) const RAMP_BYTES: u32 = 16 * 4;

/// Fast sends start at a plane boundary or just after the 16-sample ramp.
/// Foreign senders may use other offsets or cross an allocation boundary.
/// Overlapping guest buffers need the original load and store order.
pub(super) fn with_mix(
    c: &mut Cpu,
    src: u32,
    dst: u32,
    bytes: u32,
    f: impl FnOnce(&mut Bus, Option<&mut [u32]>, Option<&mut [u32]>),
) {
    let mut kernel = Some(f);
    for offset in [0, RAMP_BYTES] {
        if bytes > DryBus::SIZE - offset {
            break;
        }
        let base = dst.wrapping_sub(offset);
        c.with_live_buffers::<RenderBlock, DryBus, _>(src, base, |bus, block, plane| {
            if let (Some(block), Some(plane)) = (block, plane) {
                kernel.take().unwrap()(
                    bus,
                    Some(&mut block.samples),
                    Some(&mut plane.samples[(offset / 4) as usize..]),
                );
            }
        });
        if kernel.is_none() {
            return;
        }
    }
    c.lend_span(src, bytes, |c| {
        c.lend_span(dst, bytes, |c| kernel.unwrap()(&mut c.bus, None, None))
    });
}

fn last_sample(c: &mut Cpu, block: u32, count: u32) -> u32 {
    c.with_live::<RenderBlock, _>(block, |bus, render| {
        let i = count.wrapping_sub(1);
        match render.and_then(|b| b.samples.get(i as usize)) {
            Some(&word) => word,
            None => bus.read32(block.wrapping_add(i << 2)),
        }
    })
}

/// Publish the mixer buffers at replaceable audio processing entries.
/// This is not a blanket loan around control calls such as voice stop,
/// restore or the channel-over callback. Include any extra stage arguments.
pub(super) fn lend_mix_buffers<T>(
    c: &mut Cpu,
    extra: &[u32],
    call: impl FnOnce(&mut Cpu) -> T,
) -> T {
    let mut buffers = extra.to_vec();
    buffers.push(scratch_base(c));
    buffers.push(rd32(c, MIXER + TEMPBUF + 4));
    for i in 0..buses(c) as u32 {
        buffers.push(rd32(c, MIXER + MIXBUF + 4 * i));
    }
    if rd32(c, MIXER + SMV) != 0 {
        for i in 0..rd8(c, MIXER + IN_CHANNELS) {
            let voice = voice_at(c, i);
            let node = rd32(c, voice + V_RESAMPLER);
            if node != 0 {
                buffers.push(node.wrapping_add(crate::snd_dsp::RS_FRAME));
            }
            // A replaced filter or ramp can call a replaced decoder itself.
            let node = rd32(c, voice + V_PUPS);
            if node != 0 {
                let method = rd32(c, node);
                buffers.extend(crate::snd_dec::private_decoder(c, method, node));
            }
        }
    }
    c.lend_whole(&buffers, call)
}

fn bus_call<T>(c: &mut Cpu, buffers: &[u32], native: bool, call: impl FnOnce(&mut Cpu) -> T) -> T {
    if native {
        call(c)
    } else {
        lend_mix_buffers(c, buffers, call)
    }
}

fn send(c: &mut Cpu, mix: u32, n: u32, src: u32, dst: u32) -> R<()> {
    bus_call(
        c,
        &[src, dst],
        mix == MIX_SCALED && native_port!(MIX_SCALED, a_mix_scaled),
        |c| gcall(c, mix, [n, src, dst]),
    )?;
    Ok(())
}

/// Filters can use either argument as scratch. Only a replacement can
/// also reach unrelated mixer buffers through the mixer globals.
fn render_block(
    c: &mut Cpu,
    render: u32,
    node: u32,
    n: u32,
    scratch: u32,
    block: u32,
    voice: Option<u32>,
) -> R<i32> {
    let run = |c: &mut Cpu| gcall(c, render, [node, n, scratch, block]).map(|v| v as i32);
    if crate::snd_dsp::native_filter(render) {
        if render == crate::snd_dsp::RESAMPLE_PROCESS {
            return run(c);
        }
        c.lend_whole(&[scratch, block], run)
    } else {
        // A voice passed directly can be outside the mixer's voice list.
        let resampler = voice.map_or(node, |v| rd32(c, v + V_RESAMPLER));
        let history = resampler.wrapping_add(crate::snd_dsp::RS_FRAME);
        let decoder = crate::snd_dec::private_decoder(c, render, node).unwrap_or(0);
        lend_mix_buffers(c, &[history, decoder], run)
    }
}

fn clear_bus(c: &mut Cpu, buf: u32, count: u32) -> R<()> {
    let bytes = count << 2;
    if count <= DryBus::SIZE / 4
        && let Some(&(_, port, _)) = ssx3_game_libc::mem::TYPED.iter().find(|e| e.0 == MEMSET)
        && let Some(native) = c.with_live::<DryBus, _>(buf, |_, plane| {
            let plane = plane?;
            let native = native_port!(MEMSET, port);
            if native {
                plane.samples[..count as usize].fill(0);
            }
            Some(native)
        })
    {
        if !native {
            lend_mix_buffers(c, &[buf], |c| {
                // Stays on `gcall`: the slot check above found a replacement.
                gcall(c, MEMSET, [buf, 0, bytes])
            })?;
        }
        return Ok(());
    }
    // A guest pointer or oversized clear can overlap a live plane.
    lend_mix_buffers(c, &[buf], |c| {
        c.lend_span(buf, bytes, |c| {
            ssx3_game_libc::mem::call_memset(c, buf, 0, bytes)
        })
    })?;
    Ok(())
}

/// One send of [`voice_mix_ramp`]: from the current level (`cur_at`) to the wanted one
/// (`want_at`) over the block (`SND_MixAddRamp16`, the ends in `f12`/`f13`), then the current
/// level is the wanted one; with no change, the block is added at the steady level through the
/// mixer's `mix` routine unless that level is 0.
fn ramp_send(c: &mut Cpu, cur_at: u32, want_at: u32, buffer: u32) -> R<()> {
    let cur = rd32(c, cur_at);
    let want = rd32(c, want_at);
    c.f[12] = cur;
    c.f[13] = want;
    if !FpuF32(cur).eq_s(FpuF32(want)) {
        let block = rd32(c, MIXER + TEMPBUF + 4);
        crate::snd_dsp::call_mix_add_ramp16(c, block, buffer, c.f[12], c.f[13])?;
        let want = rd32(c, want_at);
        wr32(c, cur_at, want);
        return Ok(());
    }
    if is_zero(want) {
        return Ok(());
    }
    let mix = rd32(c, MIXER + MIX);
    c.f[12] = want;
    let block = rd32(c, MIXER + TEMPBUF + 4);
    send(c, mix, 0x10, block, buffer)?;
    Ok(())
}

/// `int SND_EeVoiceMixRamp(EeVoice *v)` (0x3c7ab0, `SNDMIXI_volramp`): mixes the first 16 frames
/// of a voice whose gains changed, ramping each level from the current to the wanted value. The
/// voice's source renders the block first (`node->fn(node, 16, scratch, block, 0)`); when it
/// renders nothing the levels jump to their targets and the result is 0, else the block's last
/// sample is kept, the effect send (if on) and each output are mixed and the result is 16.
pub fn voice_mix_ramp(c: &mut Cpu, voice: u32) -> R<u32> {
    let source = rd32(c, voice + V_FILTER_HEAD);
    let scratch = scratch_base(c);
    let render = rd32(c, source);
    let block = rd32(c, MIXER + TEMPBUF + 4);
    let got = render_block(c, render, source, 16, scratch, block, Some(voice))?;
    if got > 0 {
        let block = rd32(c, MIXER + TEMPBUF + 4);
        let last = last_sample(c, block, 16);
        wr32(c, voice + V_LAST_MIXED, last);
        if rd8s(c, MIXER + WET_ACTIVE) != 0 {
            ramp_send(c, voice + V_WET_PREV, voice + V_WET_GAIN, FX_SEND_BUFFER)?;
        }
        if buses(c) != 0 {
            let mut i = 0u32;
            loop {
                let buf = rd32(c, MIXER + MIXBUF + 4 * i);
                let (cur_at, want_at) = (voice + V_DRY_PREV + 4 * i, voice + V_DRY_GAIN + 4 * i);
                ramp_send(c, cur_at, want_at, buf)?;
                i += 1;
                if (i as i32) >= buses(c) {
                    break;
                }
            }
        }
        Ok(0x10)
    } else {
        let want = rd32(c, voice + V_WET_GAIN);
        wr32(c, voice + V_WET_PREV, want);
        if buses(c) != 0 {
            let mut i = 0u32;
            loop {
                let want = rd32(c, voice + V_DRY_GAIN + 4 * i);
                wr32(c, voice + V_DRY_PREV + 4 * i, want);
                i += 1;
                if (i as i32) >= buses(c) {
                    break;
                }
            }
        }
        Ok(0)
    }
}

/// One playing voice of [`mix_block`]: finish its gain ramp, render the rest of the block from its
/// source and mix the result into every output (and the effect bus) it sends to. A source that
/// reports a negative count has run out: the voice is finished.
fn mix_voice(c: &mut Cpu, j: u32, voice: u32, n: u32) -> R<()> {
    let mut skip = 0u32;

    let left = if rd8s(c, voice + V_GAIN_CHANGED) == 0 {
        n
    } else {
        skip = call_voice_mix_ramp(c, voice)?;
        wr8(c, voice + V_GAIN_CHANGED, 0);
        n.wrapping_sub(skip)
    };
    if left == 0 {
        return Ok(());
    }
    let node = rd32(c, voice + V_FILTER_HEAD);
    let scratch = scratch_base(c);
    let render = rd32(c, node);
    let block = rd32(c, MIXER + TEMPBUF + 4);
    let got = render_block(c, render, node, left, scratch, block, Some(voice))?;
    if got < 0 {
        call_voice_finish(c, j)?;
        return Ok(());
    }
    if got == 0 {
        return Ok(());
    }
    let got = got as u32;
    // The last mixed sample.
    let block = rd32(c, MIXER + TEMPBUF + 4);
    let last = last_sample(c, block, got);
    wr32(c, voice + V_LAST_MIXED, last);
    let offset = skip << 2;
    // The outputs the voice sends to.
    if buses(c) != 0 {
        let mut i = 0u32;
        loop {
            let gain = rd32(c, voice + V_DRY_GAIN + 4 * i);
            c.f[12] = gain;
            if !is_zero(gain) {
                let dst = rd32(c, MIXER + MIXBUF + 4 * i).wrapping_add(offset);
                let mix = rd32(c, MIXER + MIX);
                let block = rd32(c, MIXER + TEMPBUF + 4);
                send(c, mix, got, block, dst)?;
            }
            i += 1;
            if (i as i32) >= buses(c) {
                break;
            }
        }
    }
    // The effect bus (one).
    if rd8s(c, MIXER + WET_ACTIVE) != 0 {
        let gain = rd32(c, voice + V_WET_GAIN);
        c.f[12] = gain;
        if !is_zero(gain) {
            let mix = rd32(c, MIXER + MIX);
            let block = rd32(c, MIXER + TEMPBUF + 4);
            send(c, mix, got, block, FX_SEND_BUFFER.wrapping_add(offset))?;
            wr32(c, FX_SEND_FLAG, 0);
        }
    }
    Ok(())
}

/// `void SND_EeMixBlock(short **outs, int count)` (0x3c85d0, `MIX_audioslice`): one block of the
/// software mixer. The leftover levels of stopped voices fade out (`SND_MixDeclick16`) into the
/// effect bus and every output buffer (cleared first); each playing voice (state 2) is mixed in;
/// then the post-mix hook runs and every output goes through its effect node (when it has one) and
/// its output stage into `outs[i]`.
pub fn mix_block(c: &mut Cpu, outs: u32, count: u32) -> R<()> {
    // The effect bus's leftover.
    if rd8s(c, MIXER + WET_ACTIVE) != 0 {
        let level = rd32(c, MIXER + STOPPED_WET);
        if !is_zero(level) {
            crate::snd_dsp::call_mix_declick16(c, MIXER + STOPPED_WET, FX_SEND_BUFFER)?;
        }
    }
    // Clear every output buffer and fade its leftover in.
    if buses(c) != 0 {
        let mut i = 0u32;
        loop {
            let level_at = MIXER + STOPPED_DRY + 4 * i;
            let buf = rd32(c, MIXER + MIXBUF + 4 * i);
            clear_bus(c, buf, count)?;
            let level = rd32(c, level_at);
            if !is_zero(level) {
                let buf = rd32(c, MIXER + MIXBUF + 4 * i);
                crate::snd_dsp::call_mix_declick16(c, level_at, buf)?;
            }
            i += 1;
            if (i as i32) >= buses(c) {
                break;
            }
        }
    }
    // The voices.
    if rd8(c, MIXER + IN_CHANNELS) != 0 {
        let mut j = 0u32;
        loop {
            let voice = voice_at(c, j);
            if rd8s(c, voice + V_STATUS) == 2 {
                mix_voice(c, j, voice, count)?;
            }
            j += 1;
            if (j as i32) >= rd8(c, MIXER + IN_CHANNELS) as i32 {
                break;
            }
        }
    }
    // The post-mix hook.
    let hook = rd32(c, MIXER + POST_MIX);
    if hook != 0 {
        let post = |c: &mut Cpu| gcall(c, hook, [count]);
        bus_call(
            c,
            &[],
            hook == FX_PROCESS && native_port!(FX_PROCESS, a_fx_process),
            post,
        )?;
    }
    // Every output through its effect and output stage.
    if buses(c) != 0 {
        let mut i = 0u32;
        loop {
            let bus = MIXER + MIXBUF + 4 * i;
            let fx = rd32(c, bus + BUS_FX);
            if fx != 0 {
                let src = rd32(c, bus);
                let scratch = scratch_base(c);
                let render = rd32(c, fx);
                let effect = |c: &mut Cpu| gcall(c, render, [fx, count, src, scratch]);
                if crate::snd_dsp::native_filter(render) {
                    c.lend_whole(&[src, scratch], effect)?;
                } else {
                    lend_mix_buffers(c, &[], effect)?;
                }
                let out = rd32(c, bus + BUS_OUT);
                let samples = scratch_base(c);
                let clip = rd32(c, out);
                let dst = rd32(c, outs.wrapping_add(4 * i));
                let run = |c: &mut Cpu| gcall(c, clip, [out, count, samples, dst]);
                if crate::snd_dsp::native_filter(clip) {
                    c.lend_whole(&[samples, dst], run)?;
                } else {
                    lend_mix_buffers(c, &[dst], run)?;
                }
            } else {
                let out = rd32(c, bus + BUS_OUT);
                let src = rd32(c, bus);
                let render = rd32(c, out);
                let dst = rd32(c, outs.wrapping_add(4 * i));
                bus_call(
                    c,
                    &[src],
                    render == crate::snd_dsp::CLIP16_PROCESS
                        && native_port!(
                            crate::snd_dsp::CLIP16_PROCESS,
                            crate::snd_dsp::a_dsp_clip16_process
                        ),
                    |c| gcall(c, render, [out, count, src, dst]),
                )?;
            }
            i += 1;
            if (i as i32) >= buses(c) {
                break;
            }
        }
    }
    Ok(())
}

/// `void SND_EeMix(int **outs, int len)` (0x3c8968, `MIX_audio`): mix `len` samples in blocks of up
/// to 0x200. The output pointers are copied to a local array that `SND_EeMixBlock` gets and that
/// advances by the mixer's output step after each block.
pub fn mix(c: &mut Cpu, outs: u32, len: i32) -> R<()> {
    let count = rd8(c, MIXER + OUT_CHANNELS);
    lend(c, 0x20, |c, buf| {
        for i in 0..count {
            let p = rd32(c, outs.wrapping_add(4 * i));
            wr32(c, buf + 4 * i, p);
        }
        let mut left = len;
        while left > 0 {
            let n = if left < 513 { left } else { 0x200 };
            call_mix_block(c, buf, n as u32)?;
            let any = rd8(c, MIXER + OUT_CHANNELS);
            left = left.wrapping_sub(0x200);
            if any != 0 {
                let step = rd16(c, MIXER + OUTPUT_FRAME_INCR);
                for i in 0..rd8(c, MIXER + OUT_CHANNELS) {
                    let p = rd32(c, buf + 4 * i).wrapping_add(step);
                    wr32(c, buf + 4 * i, p);
                }
            }
        }
        Ok(())
    })
}

// --- The driver thread. ----------------------------------------------------------------------------------

/// One pass of `SND_EeThread` (0x3c19a8, `SNDDRV_thread`) after its wait returned (the job calls
/// it once per IOP tick). With the mix flag clear it does nothing. Otherwise: the pre-mix and
/// optional hooks, `SND_Service(0x5e)` (a missed frame is counted when the service flag is
/// negative), the change callbacks, a copy of the 0x240-byte voice status block, release of
/// finished voices, save of the scratchpad DMA state when its flag is set, one block through
/// `SND_EeMix`, the block handed to the output hook (when one is set) or copied, the DMA state restored, the stream
/// callbacks, the two buffer words set to the tag word, a cache flush, the tag buffer's SIF DMA
/// with interrupts off, and the last two hooks.
///
/// The game also saves VU0's registers to 0x50c910 before the mix and restores them after it. This
/// mixer does not use VU0, so both calls are left out.
pub fn ee_thread_pass(c: &mut Cpu) -> R<()> {
    if rd8s(c, SND_SYNC + Y_MIX_FLAG) == 0 {
        return Ok(());
    }
    let pre = rd32(c, PRE_MIX_HOOK);
    gcall(c, pre, NO_ARGS)?;
    let hook = rd32(c, SND_STATE + S_HOOK_A);
    if hook != 0 {
        gcall(c, hook, NO_ARGS)?;
    }
    crate::snd_handles::call_service(c, 0x5eu32)?;
    if (rd32(c, SND_SYNC + Y_SERVICE_FLAG) as i32) < 0 {
        let n = rd32(c, SND_STATE + S_TICKS).wrapping_add(1);
        wr32(c, SND_STATE + S_TICKS, n);
    }
    gcall(c, RUN_CHANGE_CALLBACKS, NO_ARGS)?;
    let status = [
        SND_SYNC + Y_STATUS_DST,
        SND_SYNC + Y_STATUS_SRC,
        Y_STATUS_BYTES,
    ];
    gcall(c, MEM_COPY, status)?;
    gcall(c, RELEASE_FINISHED_VOICES, NO_ARGS)?;
    if rd16(c, SND_SYNC + Y_SPR_FLAG) != 0 {
        gcall(c, SAVE_SPR_DMA, NO_ARGS)?;
    }
    let size = rd16s(c, SND_SYNC + Y_BLOCK_SIZE);
    call_mix(c, SND_SYNC + Y_MIX_OUTS, size as u32)?;
    let out_hook = read_hooks(c, |h| h.encode_frame);
    if spdif_mode(c) & 2 != 0 {
        // S/PDIF: the encoder's hook, unset (0) when the native driver takes the speaker
        // channels as they are (the game's DTS mode without its encoder).
        if out_hook != 0 {
            let size = rd32(c, SND_SYNC + Y_OUT_HOOK_SIZE);
            let buf = rd32(c, SND_SYNC + Y_OUT_HOOK_BUF);
            gcall(c, out_hook, [SND_SYNC + Y_OUT_HOOK_ARG, size, buf])?;
        }
    } else if output_channels(c) == 1 {
        let n = rd16s(c, SND_SYNC + Y_BLOCK_SIZE) as u32;
        let dst = rd32(c, SND_SYNC + Y_COPY_DST);
        let src = rd32(c, SND_SYNC + Y_MIX_OUTS);
        crate::snd_memory::call_mem_copy(c, dst, src, n << 1)?;
    }
    if rd16(c, SND_SYNC + Y_SPR_FLAG) != 0 {
        gcall(c, RESTORE_SPR_DMA, NO_ARGS)?;
    }
    gcall(c, RUN_STREAM_CALLBACKS, NO_ARGS)?;
    // The two buffer words get the tag word.
    let tag = rd32(c, SND_STATE + S_TAG_WORD);
    let a = rd32(c, SND_SYNC + Y_SWAP_A);
    wr32(c, a, tag);
    let b = rd32(c, SND_SYNC + Y_SWAP_B);
    let tag = rd32(c, SND_STATE + S_TAG_WORD);
    wr32(c, b, tag);
    crate::kernel::call_cache_nothing_a_424020(c)?;
    // The tag buffer's SIF DMA goes out with interrupts off.
    c.di();
    crate::sif::call_sce_sif_set_dma_a(c, TAG_BUFFER, 1)?;
    c.ei();
    let hook = rd32(c, SND_STATE + S_HOOK_B);
    if hook != 0 {
        gcall(c, hook, NO_ARGS)?;
    }
    let last = rd32(c, LAST_HOOK);
    gcall(c, last, NO_ARGS)?;
    Ok(())
}

// --- Register adapters. ---------------------------------------------------------------------------------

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

fn a_voice_set_volume(c: &mut Cpu) {
    let (v, ch, vol) = (arg(c, 0), arg(c, 1), farg(c, 0).0);
    voice_set_volume(c, v, ch, vol);
    ret(c);
}

fn a_voice_set_aux_send(c: &mut Cpu) {
    let (v, send, level) = (arg(c, 0), arg(c, 1), farg(c, 0).0);
    voice_set_aux_send(c, v, send, level);
    ret(c);
}

fn a_voice_activate(c: &mut Cpu) {
    let v = arg(c, 0);
    voice_activate(c, v);
    ret(c);
}

fn a_voice_stop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = arg(c, 0);
    let r = voice_stop(c, v);
    done_void(c, ra, r);
}

fn a_voice_finish(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = arg(c, 0);
    let r = voice_finish(c, v);
    done_void(c, ra, r);
}

fn a_voice_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let d = rd32(c, sp);
    let f = rd32(c, sp.wrapping_add(8));
    let e = rd32(c, sp.wrapping_add(0x20));
    let prio = rd32(c, sp.wrapping_add(0x28));
    let p = VoiceStart {
        id: arg(c, 0),
        fmt: arg(c, 1),
        ch: arg(c, 2),
        a: arg(c, 3),
        b: arg(c, 4),
        strm: arg(c, 5),
        c: arg(c, 6),
        g: arg(c, 7),
        d,
        f,
        e,
        prio,
    };
    let r = voice_start(c, p).map(|_| 1);
    done(c, ra, r);
}

fn a_voice_set_pitch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (v, pitch) = (arg(c, 0), arg(c, 1) as i32);
    let r = voice_set_pitch(c, v, pitch);
    done_void(c, ra, r);
}

fn a_voice_set_time_stretch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (v, ratio) = (arg(c, 0), arg(c, 1));
    let r = voice_set_time_stretch(c, v, ratio);
    done_void(c, ra, r);
}

fn a_voice_set_distortion(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (v, amount) = (arg(c, 0), arg(c, 1) as i32);
    let r = voice_set_distortion(c, v, amount);
    done_void(c, ra, r);
}

fn a_voice_set_highpass(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (v, cutoff) = (arg(c, 0), arg(c, 1) as i32);
    let r = voice_set_highpass(c, v, cutoff);
    done_void(c, ra, r);
}

fn a_voice_set_lowpass(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (v, cutoff) = (arg(c, 0), c.f[12]);
    let r = voice_set_lowpass(c, v, cutoff);
    done_void(c, ra, r);
}

fn a_voice_get_master_channel(c: &mut Cpu) {
    let v = arg(c, 0);
    let r = voice_get_master_channel(c, v);
    set_ret(c, r);
    ret(c);
}

fn a_voice_get_sub_index(c: &mut Cpu) {
    let v = arg(c, 0);
    let r = voice_get_sub_index(c, v);
    set_ret(c, r);
    ret(c);
}

fn a_voice_mix_ramp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = arg(c, 0);
    let r = voice_mix_ramp(c, v);
    done(c, ra, r);
}

fn a_mix_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (outs, count) = (arg(c, 0), arg(c, 1));
    let r = mix_block(c, outs, count);
    done_void(c, ra, r);
}

fn a_mix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (outs, len) = (arg(c, 0), arg(c, 1) as i32);
    let r = mix(c, outs, len);
    done_void(c, ra, r);
}

fn a_mixer_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let cfg = arg(c, 0);
    let r = mixer_init(c, cfg);
    done_void(c, ra, r);
}

fn a_mixer_init_mix_func(c: &mut Cpu) {
    mixer_init_mix_func(c);
    ret(c);
}

fn a_mixer_set_mode(c: &mut Cpu) {
    let q = arg(c, 0);
    mixer_set_mode(c, q);
    ret(c);
}

/// The guest entry of the driver thread: the thread is a job that calls [`ee_thread_pass`]; a
/// plain call would have to wait for the next IOP tick with nothing else able to run.
fn a_ee_thread(c: &mut Cpu) {
    (c.hooks.fatal)(
        c,
        0x003c_19a8,
        "SND_EeThread called as a function: the sound thread is a job (loopjobs::snd_job)",
    );
}

// --- List 2: the effect bus, the mixer's shutdown and the voices' DSP chain. ---------------------------

const FX_FREE: u32 = 0x003c_bec8;
const FX_BUILD: u32 = 0x003c_c070;
const FX_DISABLE: u32 = 0x003c_c848;
const FX_LOOKUP: u32 = 0x003c_bc20;
/// `SND_EeFxProcess`, the post-mix hook `SND_EeFxLoad` installs.
const FX_PROCESS: u32 = 0x003c_bc58;
const MIXER_SHUTDOWN_STUB: u32 = 0x003c_7aa8;

/// `wetbusactive` (+0x14 of the mixer): where the effect send goes when the IOP runs the effect.
const WET_BUS: u32 = 0x14;

/// The effect bank's state: the description in use (`SNDMIXI_fxDescPtr`), the node table, the
/// per-output slots, the record and link cursors (copies), the channel layout and its index.
const FX_DESC_PTR: u32 = 0x0051_5d40;
const FX_ENTRIES: u32 = 0x0051_5d44;
const FX_SLOTS: u32 = 0x0051_5d48;
const FX_REC_COPY: u32 = 0x0051_5d4c;
const FX_LINK_COPY: u32 = 0x0051_5d50;
const FX_INDEX: u32 = 0x0051_5d54;
const FX_CHANNELS: u32 = 0x0051_5d58;
/// The 0x38-byte header copy (`SNDMIXI_fxDesc`): `ver` at +2, the node counts at +8 and the link
/// counts at +0x20 (six big-endian words each, one per channel layout).
const FX_DESC: u32 = 0x0051_75c0;
const FX_REC_CURSOR: u32 = 0x0051_75f8;
const FX_LINK_CURSOR: u32 = 0x0051_75fc;
/// The number of node records of the layout (`D_00517600`).
const FX_COUNT: u32 = 0x0051_7600;
/// The loaded flag (`D_0044E898`), the node-size table (bytes per node kind), the record-size
/// table (bytes per record kind), the route table and the output-slot parameter table.
const FX_LOADED: u32 = 0x0044_e898;
const FX_NODE_SIZES: u32 = 0x0044_e848;
const FX_RECORD_SIZES: u32 = 0x0044_e870;
const FX_ROUTES: u32 = 0x0044_e164;
const FX_PARAMS: u32 = 0x0044_e770;

fn read_be(c: &mut Cpu, p: u32, size: u32) -> R<u32> {
    crate::snd::call_read_big_endian(c, p, size)
}

/// `void SND_EeMixScaledVu0(int words, float *src, float *dst)` (0x3cbb78): `dst[i] += src[i] *
/// scale` over `words` floats (`scale` is the argument `f12`), 16 words per pass with VU0's
/// arithmetic (a pass reads its source and destination before it writes). `words` must be a
/// positive multiple of 16 (the old loop never ended otherwise: it halts).
pub fn mix_scaled(c: &mut Cpu, words: u32, src: u32, dst: u32, scale: u32) {
    let bytes = words << 2;
    if bytes == 0 || bytes & 0x3f != 0 {
        (c.hooks.fatal)(
            c,
            0x003c_bb78,
            "SND_EeMixScaledVu0: the word count is not a positive multiple of 16",
        );
        return;
    }
    let k = [VuF32(scale); 4];
    let (s, d) = (src & !0xf, dst & !0xf);
    with_mix(c, s, d, bytes, |bus, block, dry| {
        // Read both groups before the first store. This also covers
        // aliases, where a later pass must see this pass's writes.
        let src = block.map(|b| b.as_chunks::<4>().0.as_chunks::<4>().0);
        let mut dst = dry.map(|b| b.as_chunks_mut::<4>().0.as_chunks_mut::<4>().0);
        let mix = |x: [u32; 4], y: [u32; 4]| madd4(y.map(VuF32), x.map(VuF32), k).map(|v| v.0);
        for i in 0..(bytes / 64) as usize {
            let offset = 64 * i as u32;
            let mut read = |base: u32| {
                std::array::from_fn(|q| {
                    std::array::from_fn(|l| {
                        bus.read32(base.wrapping_add(offset + 16 * q as u32 + 4 * l as u32))
                    })
                })
            };
            let [a, b, c, e] = src.map_or_else(|| read(s), |v| v[i]);
            let [w, x, y, z] = dst.as_ref().map_or_else(|| read(d), |v| v[i]);
            let out = [mix(a, w), mix(b, x), mix(c, y), mix(e, z)];
            if let Some(v) = &mut dst {
                v[i] = out;
            } else {
                for (j, word) in out.into_iter().flatten().enumerate() {
                    bus.write32(d.wrapping_add(offset + 4 * j as u32), word);
                }
            }
        }
    });
}

/// `void SND_EeSetOutputBuffer(u32 buf)` (0x3cbc00): the effect send's destination (`wetbusactive`).
pub fn set_output_buffer(c: &mut Cpu, buf: u32) {
    wr32(c, MIXER + WET_BUS, buf);
}

/// `int SND_EeFxLookupParam(int effectChannels, int mixerChannels, int code)` (0x3cbc20): one byte
/// of the output-slot table (6 by 0x24 bytes per layout pair).
pub fn fx_lookup_param(c: &mut Cpu, effect_channels: u32, mixer_channels: u32, code: u32) -> u32 {
    let at = FX_PARAMS
        .wrapping_add(code)
        .wrapping_add(mixer_channels.wrapping_sub(1).wrapping_mul(6))
        .wrapping_sub(1)
        .wrapping_add(effect_channels.wrapping_sub(1).wrapping_mul(0x24));
    rd8(c, at)
}

/// `void SND_EeFxDisable(void)` (0x3cc848, `MIX_stopSoftwareFx`): the post-mix hook is cleared,
/// the effect graph freed and the effect bus turned off.
pub fn fx_disable(c: &mut Cpu) -> R<()> {
    wr32(c, MIXER + POST_MIX, 0);
    gcall(c, FX_FREE, NO_ARGS)?;
    wr8(c, MIXER + WET_ACTIVE, 0);
    Ok(())
}

/// Skip `k` records of the node list at `at` (each as long as its kind's record size).
fn skip_records(c: &mut Cpu, mut at: u32, k: i32) -> u32 {
    if k > 0 {
        for _ in 0..k {
            let kind = rd8(c, at);
            at = at.wrapping_add(rd32(c, FX_RECORD_SIZES.wrapping_add(kind << 2)));
        }
    }
    at
}

/// `void SND_EeFxFree(void)` (0x3cbec8): when the effect is loaded, every node of the graph gets
/// its release callback and is freed, then the node table and the output-slot table; the bank's
/// cursors and loaded flag are cleared and the send buffer cleared.
pub fn fx_free(c: &mut Cpu) -> R<()> {
    if rd32(c, FX_LOADED) == 0 {
        return Ok(());
    }
    let index = rd32(c, FX_INDEX);
    let desc = rd32(c, FX_DESC_PTR);
    let count = read_be(c, desc.wrapping_add(index << 2).wrapping_add(4), 4)? as i32;
    if count > 0 {
        for i in 0..count as u32 {
            let off = i << 2;
            let table = rd32(c, FX_ENTRIES);
            let node = rd32(c, table.wrapping_add(off));
            let release = rd32(c, node.wrapping_add(4));
            if release != 0 {
                gcall(c, release, [node])?;
                let table = rd32(c, FX_ENTRIES);
                let node = rd32(c, table.wrapping_add(off));
                wr32(c, node.wrapping_add(4), 0);
            }
            let table = rd32(c, FX_ENTRIES);
            let node = rd32(c, table.wrapping_add(off));
            if node != 0 {
                crate::snd_memory::call_mem_free(c, node)?;
                let table = rd32(c, FX_ENTRIES);
                wr32(c, table.wrapping_add(off), 0);
            }
        }
    }
    let table = rd32(c, FX_ENTRIES);
    if table != 0 {
        crate::snd_memory::call_mem_free(c, table)?;
        wr32(c, FX_ENTRIES, 0);
    }
    for i in 0..6u32 {
        let slots = rd32(c, FX_SLOTS);
        let at = slots.wrapping_add(i << 2);
        if rd32(c, at) != 0 {
            wr32(c, at, 0);
        }
    }
    let slots = rd32(c, FX_SLOTS);
    if slots != 0 {
        crate::snd_memory::call_mem_free(c, slots)?;
        wr32(c, FX_SLOTS, 0);
    }
    wr32(c, FX_REC_CURSOR, 0);
    wr32(c, FX_LINK_CURSOR, 0);
    wr32(c, FX_LINK_COPY, 0);
    wr32(c, FX_REC_COPY, 0);
    wr32(c, FX_LOADED, 0);
    ssx3_game_libc::mem::call_memset(c, FX_SEND_BUFFER, 0, 0x800)?;
    Ok(())
}

/// `void SND_EeFxProcess(int n)` (0x3cbc58, `SNDMIXI_runFx`): the effect bus after each mix slice
/// of `n` samples. With a send destination (`wetbusactive`) the send buffer is copied there and
/// cleared. Otherwise the effect idles out after 3000 slices without send input (the counter
/// after the buffer); when the layout has nodes the send feeds the graph and every output node
/// not yet done is pulled and mixed into its output and, by the route table, the outputs it
/// covers; then the send buffer is cleared.
pub fn fx_process(c: &mut Cpu, n: u32) -> R<()> {
    let wet = rd32(c, MIXER + WET_BUS);
    if wet != 0 {
        crate::snd_memory::call_mem_copy(c, wet, FX_SEND_BUFFER, n << 2)?;
        ssx3_game_libc::mem::call_memset(c, FX_SEND_BUFFER, 0, n << 2)?;
        return Ok(());
    }
    let scratch = scratch_base(c);
    let wet_buffer = rd32(c, MIXER + TEMPBUF + 4);
    let used = rd32(c, FX_SEND_FLAG).wrapping_add(1);
    wr32(c, FX_SEND_FLAG, used);
    if (used as i32) >= 3000 {
        return Ok(());
    }
    let channels = rd32(c, FX_CHANNELS);
    let desc = rd32(c, FX_DESC_PTR);
    if read_be(c, desc.wrapping_add(channels << 2).wrapping_add(4), 4)? != 0 {
        let index = rd32(c, FX_COUNT);
        let nodes = rd32(c, FX_ENTRIES);
        let source = rd32(c, nodes.wrapping_add(index << 2));
        crate::snd_dsp::call_dsp_buffer_source_init(c, source, FX_SEND_BUFFER)?;
        if rd8(c, MIXER + OUT_CHANNELS) != 0 {
            let mut done = [false; 256];
            let mut i = 0u32;
            loop {
                if !done[i as usize] {
                    let slots = rd32(c, FX_SLOTS);
                    let obj = rd32(c, slots.wrapping_add(i << 2).wrapping_add(4));
                    if obj != 0 {
                        let render = rd32(c, obj);
                        c.g[T0][0] = sx(i + 1);
                        render_block(c, render, obj, n, scratch, wet_buffer, None)?;
                        let mix = rd32(c, MIXER + MIX);
                        let dst = rd32(c, MIXER + MIXBUF + (i << 2));
                        c.f[12] = 0x3f80_0000;
                        send(c, mix, n, wet_buffer, dst)?;
                        let layout = rd32(c, FX_CHANNELS);
                        let outs = rd8(c, MIXER + OUT_CHANNELS);
                        let mut route = FX_ROUTES
                            .wrapping_add(layout.wrapping_mul(0xd8))
                            .wrapping_add(outs.wrapping_mul(0x24))
                            .wrapping_add(i.wrapping_mul(6));
                        done[i as usize] = true;
                        if outs != 0 {
                            let mut j = 0u32;
                            loop {
                                let target = rd8s(c, route);
                                if target >= 0 {
                                    let mix = rd32(c, MIXER + MIX);
                                    let dst = rd32(c, MIXER + MIXBUF + ((target as u32) << 2));
                                    c.f[12] = 0x3f80_0000;
                                    send(c, mix, n, wet_buffer, dst)?;
                                    let target = rd8s(c, route);
                                    done[target as usize] = true;
                                }
                                j += 1;
                                route = route.wrapping_add(1);
                                if (j as i32) >= rd8(c, MIXER + OUT_CHANNELS) as i32 {
                                    break;
                                }
                            }
                        }
                    }
                }
                i += 1;
                if (i as i32) >= rd8(c, MIXER + OUT_CHANNELS) as i32 {
                    break;
                }
            }
        }
    }
    ssx3_game_libc::mem::call_memset(c, FX_SEND_BUFFER, 0, n << 2)?;
    Ok(())
}

/// The node of the graph at table offset `off`.
fn fx_node(c: &mut Cpu, off: u32) -> u32 {
    let table = rd32(c, FX_ENTRIES);
    rd32(c, table.wrapping_add(off))
}

/// Make the node at table offset `off` the one its output slot `code` names.
fn fx_map_output(c: &mut Cpu, off: u32, code: u32) -> R<()> {
    let layout = rd32(c, FX_CHANNELS);
    let outs = rd8(c, MIXER + OUT_CHANNELS);
    let slot = call_fx_lookup_param(c, layout, outs, code)?;
    let node = fx_node(c, off);
    let slots = rd32(c, FX_SLOTS);
    wr32(c, slots.wrapping_add(slot << 2), node);
    Ok(())
}

/// Set up the node `off` of record kind `kind` (< 10) from its record `rec`; `p` is the four-word
/// parameter block the setters read.
fn fx_init_node(c: &mut Cpu, rate: u32, p: u32, off: u32, rec: u32, kind: u32) -> R<()> {
    let at = |k: u32| rec.wrapping_add(k);
    match kind {
        0 => {
            let node = fx_node(c, off);
            crate::snd_dsp::call_dsp_pass_thru_init(c, node)?;
        }
        1 => {
            let node = fx_node(c, off);
            let a = read_be(c, at(4), 2)?;
            wr32(c, p, a << 8);
            wr32(c, p + 4, rate << 8);
            let b = read_be(c, at(6), 2)?;
            wr32(c, p + 8, b);
            crate::snd_dsp::call_dsp_lowpass_init(c, node)?;
            crate::snd_dsp::call_dsp_lowpass_set_params(c, node, p)?;
        }
        2 => {
            let node = fx_node(c, off);
            let a = read_be(c, at(2), 2)?;
            wr32(c, p, a << 8);
            wr32(c, p + 4, rate << 8);
            crate::snd_dsp::call_dsp_fir_lowpass_init(c, node)?;
            crate::snd_dsp::call_dsp_fir_lowpass_set_cutoff(c, node, p)?;
        }
        3 => {
            let node = fx_node(c, off);
            let a = read_be(c, at(2), 2)?;
            wr32(c, p, a << 8);
            wr32(c, p + 4, rate << 8);
            crate::snd_dsp::call_dsp_fir_highpass_init(c, node)?;
            crate::snd_dsp::call_dsp_fir_highpass_set_cutoff(c, node, p)?;
        }
        4 => {
            let node = fx_node(c, off);
            let a = read_be(c, at(4), 2)?;
            wr32(c, p, a << 8);
            let b = read_be(c, at(6), 2)?;
            wr32(c, p + 4, b << 8);
            wr32(c, p + 8, rate << 8);
            crate::snd_dsp::call_dsp_fir_bandpass_init(c, node)?;
            crate::snd_dsp::call_dsp_fir_bandpass_set_range(c, node, p)?;
        }
        5 => {
            let node = fx_node(c, off);
            let a = read_be(c, at(2), 2)?;
            wr32(c, p, a << 8);
            wr32(c, p + 4, rate << 8);
            let b = read_be(c, at(4), 2)?;
            wr32(c, p + 8, b << 8);
            let d = read_be(c, at(6), 2)?;
            wr32(c, p + 12, d);
            crate::snd_dsp::call_dsp_resonator_init(c, node)?;
            crate::snd_dsp::call_dsp_resonator_set_params(c, node, p)?;
        }
        6 => {
            let node = fx_node(c, off);
            let a = read_be(c, at(2), 2)?;
            wr32(c, p, a);
            crate::snd_dsp::call_dsp_gain_init(c, node)?;
            crate::snd_dsp::call_dsp_gain_set_gain(c, node, p)?;
        }
        7 => {
            let node = fx_node(c, off);
            let a = read_be(c, at(2), 2)?;
            wr32(c, p, a);
            wr32(c, p + 4, rate << 8);
            let b = read_be(c, at(4), 2)?;
            wr32(c, p + 8, b << 8);
            crate::snd_dsp::call_dsp_allpass_init(c, node)?;
            crate::snd_dsp::call_dsp_allpass_set_params(c, node, p)?;
        }
        8 => {
            let node = fx_node(c, off);
            crate::snd_dsp::call_dsp_sum_init(c, node)?;
        }
        _ => {
            let node = fx_node(c, off);
            crate::snd_dsp::call_dsp_block_delay_init(c, node)?;
        }
    }
    Ok(())
}

/// Build node `i` from its record `rec`; the next record's address.
fn fx_build_node(c: &mut Cpu, rate: u32, p: u32, i: u32, rec: u32) -> R<u32> {
    let off = i << 2;
    let kind = rd8(c, rec);
    let size = rd32(c, FX_NODE_SIZES.wrapping_add(kind << 2));
    let node = crate::snd_memory::call_mem_alloc(c, size)?;
    let table = rd32(c, FX_ENTRIES);
    wr32(c, table.wrapping_add(off), node);
    let kind = rd8(c, rec);
    let node = fx_node(c, off);
    let size = rd32(c, FX_NODE_SIZES.wrapping_add(kind << 2));
    ssx3_game_libc::mem::call_memset(c, node, 0, size)?;
    for k in 0..4u32 {
        wr32(c, p + 4 * k, 0);
    }
    let kind = rd8(c, rec);
    if kind < 10 {
        fx_init_node(c, rate, p, off, rec, kind)?;
    }
    let channel = rd8(c, rec.wrapping_add(1));
    if channel != 0 {
        let desc = rd32(c, FX_DESC_PTR);
        let two = rd8(c, rec) == 9 && rd8(c, desc.wrapping_add(2)) >= 11;
        if two {
            fx_map_output(c, off, channel & 0xf)?;
            fx_map_output(c, off, channel >> 4)?;
        } else {
            let code = rd8(c, rec.wrapping_add(1));
            fx_map_output(c, off, code)?;
        }
    }
    let kind = rd8(c, rec);
    Ok(rec.wrapping_add(rd32(c, FX_RECORD_SIZES.wrapping_add(kind << 2))))
}

/// `void SND_EeFxBuild(int rate)` (0x3cc070, `SNDMIXI_buildFxGraph`): builds the effect graph from
/// the loaded bank. Allocates the output-slot table and the node table, then for every node record
/// (kind, output channel code, big-endian parameters) allocates and sets up the node of its kind
/// (pass-through, one-pole low-pass, FIR low/high/band-pass, resonator, gain, all-pass, sum, block
/// delay) with its parameters at the output `rate`, maps nodes with a channel code to their output
/// slot (a block-delay node of a bank from version 11 on covers two, one per nibble), connects the
/// nodes by the link list, primes the send buffer's idle counter and counts the records.
pub fn fx_build(c: &mut Cpu, rate: u32) -> R<()> {
    wr32(c, FX_DESC_PTR, FX_DESC);
    let slots = crate::snd_memory::call_mem_alloc(c, 0x1c)?;
    wr32(c, FX_SLOTS, slots);
    ssx3_game_libc::mem::call_memset(c, slots, 0, 0x1c)?;
    let layout = rd32(c, FX_CHANNELS);
    let desc = rd32(c, FX_DESC_PTR);
    let recs = rd32(c, FX_REC_CURSOR);
    let links = rd32(c, FX_LINK_CURSOR);
    let last = layout.wrapping_sub(1);
    wr32(c, FX_REC_COPY, recs);
    wr32(c, FX_LINK_COPY, links);
    let count = read_be(c, desc.wrapping_add(last << 2).wrapping_add(8), 4)? as i32;
    let table = crate::snd_memory::call_mem_alloc(c, (count as u32) << 2)?;
    wr32(c, FX_ENTRIES, table);
    if count > 0 {
        lend(c, 0x10, |c, p| -> R<()> {
            let mut rec = rd32(c, FX_REC_COPY);
            for i in 0..count as u32 {
                rec = fx_build_node(c, rate, p, i, rec)?;
            }
            Ok(())
        })?;
    }
    // The links.
    let mut link = rd32(c, FX_LINK_COPY);
    let mut i = 0i32;
    loop {
        let desc = rd32(c, FX_DESC_PTR);
        let n = read_be(c, desc.wrapping_add(last << 2).wrapping_add(0x20), 4)? as i32;
        if i >= n {
            break;
        }
        let from = read_be(c, link, 4)?;
        i += 1;
        let table = rd32(c, FX_ENTRIES);
        let from_at = from.wrapping_shl(2).wrapping_add(table);
        let to = read_be(c, link.wrapping_add(4), 4)?;
        let table = rd32(c, FX_ENTRIES);
        let a = rd8(c, link.wrapping_add(8));
        let b = rd8(c, link.wrapping_add(9));
        let from_node = rd32(c, from_at);
        let to_node = rd32(c, to.wrapping_shl(2).wrapping_add(table));
        link = link.wrapping_add(12);
        crate::snd_dsp::call_dsp_node_connect(c, from_node, to_node, a, b)?;
    }
    wr32(c, FX_SEND_FLAG, 3000);
    ssx3_game_libc::mem::call_memset(c, FX_SEND_BUFFER, 0, 0x800)?;
    let mut rec = rd32(c, FX_REC_COPY);
    wr32(c, FX_COUNT, 0);
    if rd8(c, rec) != 0 {
        loop {
            let kind = rd8(c, rec);
            let n = rd32(c, FX_COUNT).wrapping_add(1);
            wr32(c, FX_COUNT, n);
            rec = rec.wrapping_add(rd32(c, FX_RECORD_SIZES.wrapping_add(kind << 2)));
            if rd8(c, rec) == 0 {
                break;
            }
        }
    }
    Ok(())
}

/// `void SND_EeFxLoad(int outputRate, const u8 *data)` (0x3cc630, `MIX_startSoftwareFx`): loads an
/// effect and starts it. The current one is removed, the 0x38-byte header copied, the layout is
/// the mixer's output count or (when that layout has no nodes) the last one with nodes, the
/// node and link lists of that layout are located by walking the records of the layouts before
/// it, the graph is built and `SND_EeFxProcess` becomes the post-mix hook.
pub fn fx_load(c: &mut Cpu, rate: u32, data: u32) -> R<()> {
    let mut at = data.wrapping_add(0x38);
    gcall(c, FX_DISABLE, NO_ARGS)?;
    wr32(c, FX_LOADED, 1);
    crate::snd_memory::call_mem_copy(c, FX_DESC, data, 0x38)?;
    let counts = FX_DESC + 8;
    let mut last = (rd8(c, MIXER + OUT_CHANNELS) as i32).wrapping_sub(1);
    if read_be(c, counts.wrapping_add((last as u32) << 2), 4)? != 0 {
        let outs = rd8(c, MIXER + OUT_CHANNELS);
        wr32(c, FX_CHANNELS, outs);
    } else {
        // Trim the layouts with no nodes (the old loop was unbounded).
        loop {
            if read_be(c, counts.wrapping_add((last as u32) << 2), 4)? != 0 {
                break;
            }
            last -= 1;
            if last < -8 {
                (c.hooks.fatal)(c, 0x003c_c630, "SND_EeFxLoad: the effect has no nodes");
                return Ok(());
            }
        }
        wr32(c, FX_CHANNELS, (last as u32).wrapping_add(1));
    }
    let layout = rd32(c, FX_CHANNELS);
    wr32(c, FX_INDEX, layout);
    if last > 0 {
        let mut i = 0i32;
        loop {
            let off = (i as u32) << 2;
            i += 1;
            let k = read_be(c, counts.wrapping_add(off), 4)? as i32;
            at = skip_records(c, at, k);
            let links = read_be(c, (FX_DESC + 0x20).wrapping_add(off), 4)?;
            at = at.wrapping_add(links.wrapping_mul(12));
            if i >= last {
                break;
            }
        }
    }
    wr32(c, FX_REC_CURSOR, at);
    let k = read_be(c, counts.wrapping_add((last as u32) << 2), 4)? as i32;
    at = skip_records(c, at, k);
    wr32(c, FX_LINK_CURSOR, at);
    call_fx_build(c, rate)?;
    wr32(c, MIXER + POST_MIX, FX_PROCESS);
    wr8(c, MIXER + WET_ACTIVE, 1);
    Ok(())
}

/// `void SND_EeMixerShutdown(void)` (0x3c8018): releases the mixer's sound memory. Under the lock
/// the voice array (cleared) and the two scratch buffers and the output buffers are freed (a
/// pointer with the top flags set is only cleared), then the mixer is stopped through the stub
/// with 2.0 and the lock released.
pub fn mixer_shutdown(c: &mut Cpu) -> R<()> {
    gcall(c, SND_LOCK, NO_ARGS)?;
    let voices = rd32(c, MIXER + SMV);
    if voices != 0 {
        crate::snd_memory::call_mem_free(c, voices)?;
        wr32(c, MIXER + SMV, 0);
    }
    let scratch = scratch_base(c);
    if c.live_object::<Scratch>(scratch).is_some() {
        c.release_object(scratch);
    }
    let block = rd32(c, MIXER + TEMPBUF + 4);
    if c.live_object::<RenderBlock>(block).is_some() {
        c.release_object(block);
    }
    for k in 0..2u32 {
        release_buffer(c, MIXER + UNALIGNED_TEMPBUF + 4 * k)?;
    }
    if rd8(c, MIXER + OUT_CHANNELS) != 0 {
        let mut i = 0u32;
        loop {
            // Even a replacement free that bypasses SND_MemFree must see the
            // final samples and leave no live object behind.
            let buf = rd32(c, MIXER + MIXBUF + 4 * i);
            if c.live_object::<DryBus>(buf).is_some() {
                c.release_object(buf);
            }
            release_buffer(c, MIXER + UNALIGNED_MIXBUF + 4 * i)?;
            i += 1;
            if (i as i32) >= rd8(c, MIXER + OUT_CHANNELS) as i32 {
                break;
            }
        }
    }
    c.f[12] = 0x4000_0000;
    gcall(c, MIXER_SHUTDOWN_STUB, NO_ARGS)?;
    gcall(c, SND_UNLOCK, NO_ARGS)?;
    Ok(())
}

/// Free the buffer whose pointer is in `slot` and clear it; a pointer with the top flags
/// (`0x7000_0000`) is only cleared, none is left alone.
fn release_buffer(c: &mut Cpu, slot: u32) -> R<()> {
    let p = rd32(c, slot);
    if p & 0x7000_0000 == 0x7000_0000 {
        wr32(c, slot, 0);
    } else if p != 0 {
        crate::snd_memory::call_mem_free(c, p)?;
        wr32(c, slot, 0);
    }
    Ok(())
}

/// `int SND_EeVoiceGetPosition(int voice)` (0x3c8a40, `MIX_getframe`): the voice's position from
/// its `getframe` callback (called with the voice's `pups`); -1 without one.
pub fn voice_get_position(c: &mut Cpu, voice: u32) -> R<u32> {
    let v = voice_at(c, voice);
    let callback = rd32(c, v + V_GETFRAME);
    if callback == 0 {
        return Ok(u32::MAX);
    }
    let pups = rd32(c, v + V_PUPS);
    gcall(c, callback, [pups])
}

/// `void SND_EeVoiceAddDsp(int voice, int channel, FilterDesc *desc)` (0x3c8e28): a node of
/// `desc->statesize` bytes set up by the descriptor's `filterinit(node, desc->id, channel)`, its
/// priority, filter and restore callbacks copied in, the requester cleared, and inserted into the
/// voice's chain by priority.
pub fn voice_add_dsp(c: &mut Cpu, voice: u32, channel: u32, desc: u32) -> R<()> {
    let v = voice_at(c, voice);
    let size = rd32(c, desc + 4);
    let node = crate::snd_memory::call_mem_alloc(c, size)?;
    let id = rd32(c, desc);
    let init = rd32(c, desc + 0xc);
    gcall(c, init, [node, id, channel])?;
    let priority = rd16(c, desc + 8);
    wr16(c, node + N_ORDER, priority);
    let filter = rd32(c, desc + 0x10);
    wr32(c, node, filter);
    let restore = rd32(c, desc + 0x14);
    wr8(c, node + N_REQUESTER, 0);
    wr32(c, node + N_RESTORE, restore);
    crate::snd_memory::call_dsp_insert_sorted(c, v + V_FILTER_HEAD, node)?;
    Ok(())
}

/// `void SND_EeVoiceRemoveDsp(int voice, int filterOrder)` (0x3c8ec0): the first node of the voice's
/// chain with that priority gets its restore callback, is unlinked and freed; nothing when no node
/// has it. (`order` is the whole register: the old walk compared it as a 64-bit value.)
pub fn voice_remove_dsp(c: &mut Cpu, voice: u32, order: u64) -> R<()> {
    let v = voice_at(c, voice);
    let mut node = rd32(c, v + V_FILTER_HEAD);
    loop {
        if rd16(c, node.wrapping_add(N_ORDER)) as u64 == order {
            let restore = rd32(c, node.wrapping_add(N_RESTORE));
            if restore != 0 {
                gcall(c, restore, [node])?;
            }
            crate::snd_dsp::call_dsp_remove(c, v + V_FILTER_HEAD, node)?;
            crate::snd_memory::call_mem_free(c, node)?;
            return Ok(());
        }
        node = rd32(c, node.wrapping_add(N_NEXT));
        if node == 0 {
            return Ok(());
        }
    }
}

fn a_mix_scaled(c: &mut Cpu) {
    let (words, src, dst, scale) = (arg(c, 0), arg(c, 1), arg(c, 2), c.f[12]);
    mix_scaled(c, words, src, dst, scale);
    ret(c);
}

fn a_set_output_buffer(c: &mut Cpu) {
    let buf = arg(c, 0);
    set_output_buffer(c, buf);
    ret(c);
}

fn a_fx_lookup_param(c: &mut Cpu) {
    let (a, b, code) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let v = fx_lookup_param(c, a, b, code);
    set_ret(c, v);
    ret(c);
}

fn a_fx_disable(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fx_disable(c);
    done_void(c, ra, r);
}

fn a_fx_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fx_free(c);
    done_void(c, ra, r);
}

fn a_fx_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let n = arg(c, 0);
    let r = fx_process(c, n);
    done_void(c, ra, r);
}

fn a_fx_build(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rate = arg(c, 0);
    let r = fx_build(c, rate);
    done_void(c, ra, r);
}

fn a_fx_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rate, data) = (arg(c, 0), arg(c, 1));
    let r = fx_load(c, rate, data);
    done_void(c, ra, r);
}

/// `SND_EeMixerShutdownStub` (0x3c7aa8): nothing to do.
fn a_mixer_shutdown_stub(c: &mut Cpu) {
    ret(c);
}

fn a_mixer_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mixer_shutdown(c);
    done_void(c, ra, r);
}

fn a_voice_get_position(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = arg(c, 0);
    let r = voice_get_position(c, v);
    done(c, ra, r);
}

fn a_voice_add_dsp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (v, ch, desc) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = voice_add_dsp(c, v, ch, desc);
    done_void(c, ra, r);
}

fn a_voice_remove_dsp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (v, order) = (arg(c, 0), crate::abi::arg64(c, 1));
    let r = voice_remove_dsp(c, v, order);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
/// SND_EeMixerInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mixer_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7d00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mixer_init)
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
        let cfg = x0;
        let r = mixer_init(c, cfg);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeSetOutputBuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_output_buffer(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cbc00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_output_buffer)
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
        let buf = x0;
        set_output_buffer(c, buf);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceGetMasterChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_get_master_channel(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce0e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_get_master_channel)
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
        let v = x0;
        let r = voice_get_master_channel(c, v);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceGetSubIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_get_sub_index(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce118;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_get_sub_index)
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
        let v = x0;
        let r = voice_get_sub_index(c, v);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeMixerSetMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mixer_set_mode(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8148;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mixer_set_mode)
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
        let q = x0;
        mixer_set_mode(c, q);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceGetPosition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_get_position(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8a40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_get_position)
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
        let v = x0;
        let r = voice_get_position(c, v);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceSetPitch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_set_pitch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8a88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_set_pitch)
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
        let (v, pitch) = (x0, x1 as i32);
        let r = voice_set_pitch(c, v, pitch);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceAddDsp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_add_dsp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8e28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_add_dsp)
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
        let ra = c.g[RA][0];
        let (v, ch, desc) = (x0, x1, x2);
        let r = voice_add_dsp(c, v, ch, desc);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceRemoveDsp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_remove_dsp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8ec0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_remove_dsp)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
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
        let (v, order) = (x0, ssx3_ee_rt::cpu::sx(x1));
        let r = voice_remove_dsp(c, v, order);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeFxLoad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fx_load(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cc630;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fx_load)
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
        let (rate, data) = (x0, x1);
        let r = fx_load(c, rate, data);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceMixRamp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_mix_ramp(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7ab0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_mix_ramp)
    {
        let node = rd32(c, x0 + V_RESAMPLER);
        // Added by hand so a replacement sees the mixer buffers.
        return lend_mix_buffers(c, &[node.wrapping_add(crate::snd_dsp::RS_FRAME)], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0])
        });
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
        let v = x0;
        let r = voice_mix_ramp(c, v);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceStart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_start(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    x6: u32,
    x7: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8158;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_start)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5, x6, x7]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, x6 as u64, x7 as u64,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::T2][0] = ssx3_ee_rt::cpu::sx(x6);
    c.g[ssx3_ee_rt::cpu::reg::T3][0] = ssx3_ee_rt::cpu::sx(x7);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let sp = c.g[SP][0] as u32;
        let d = rd32(c, sp);
        let f = rd32(c, sp.wrapping_add(8));
        let e = rd32(c, sp.wrapping_add(0x20));
        let prio = rd32(c, sp.wrapping_add(0x28));
        let p = VoiceStart {
            id: x0,
            fmt: x1,
            ch: x2,
            a: x3,
            b: x4,
            strm: x5,
            c: x6,
            g: x7,
            d,
            f,
            e,
            prio,
        };
        let r = voice_start(c, p).map(|_| 1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceActivate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_activate(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c83a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_activate)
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
        let v = x0;
        voice_activate(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceFinish called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_finish(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8430;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_finish)
    {
        // Added by hand so a replacement sees the mixer buffers.
        return lend_mix_buffers(c, &[], |c| ssx3_game_base::call::gcall(c, AT, [x0]));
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
        let v = x0;
        let r = voice_finish(c, v);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceStop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8468;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_stop)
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
        let v = x0;
        let r = voice_stop(c, v);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeMixBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mix_block(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c85d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mix_block)
    {
        // Added by hand so a replacement sees the mixer buffers.
        return lend_mix_buffers(c, &[], |c| ssx3_game_base::call::gcall(c, AT, [x0, x1]));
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
        let (outs, count) = (x0, x1);
        let r = mix_block(c, outs, count);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeMix called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mix(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8968;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mix)
    {
        // Added by hand so a replacement sees the mixer buffers.
        return lend_mix_buffers(c, &[], |c| ssx3_game_base::call::gcall(c, AT, [x0, x1]));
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
        let (outs, len) = (x0, x1 as i32);
        let r = mix(c, outs, len);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeFxLookupParam called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fx_lookup_param(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cbc20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fx_lookup_param)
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
        let (a, b, code) = (x0, x1, x2);
        let v = fx_lookup_param(c, a, b, code);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeFxBuild called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fx_build(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cc070;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fx_build)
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
        let rate = x0;
        let r = fx_build(c, rate);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceSetVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_set_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8560;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_set_volume)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (v, ch, vol) = (x0, x1, ssx3_game_base::ps2f::FpuF32(f0).0);
        voice_set_volume(c, v, ch, vol);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EeVoiceSetAuxSend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voice_set_aux_send(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8598;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voice_set_aux_send)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (v, send, level) = (x0, x1, ssx3_game_base::ps2f::FpuF32(f0).0);
        voice_set_aux_send(c, v, send, level);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (MIX_BLOCK_FN, a_mix_block, "SND_EeMixBlock"),
    (MIX_FN, a_mix, "SND_EeMix"),
    (VOICE_MIX_RAMP, a_voice_mix_ramp, "SND_EeVoiceMixRamp"),
    (0x003c_8560, a_voice_set_volume, "SND_EeVoiceSetVolume"),
    (0x003c_8158, a_voice_start, "SND_EeVoiceStart"),
    (VOICE_STOP, a_voice_stop, "SND_EeVoiceStop"),
    (0x003c_8a88, a_voice_set_pitch, "SND_EeVoiceSetPitch"),
    (0x003c_8c30, a_voice_set_highpass, "SND_EeVoiceSetHighpass"),
    (0x003c_8d00, a_voice_set_lowpass, "SND_EeVoiceSetLowpass"),
    (0x003c_83a0, a_voice_activate, "SND_EeVoiceActivate"),
    (
        0x003c_8b80,
        a_voice_set_distortion,
        "SND_EeVoiceSetDistortion",
    ),
    (VOICE_FINISH, a_voice_finish, "SND_EeVoiceFinish"),
    (0x003c_8598, a_voice_set_aux_send, "SND_EeVoiceSetAuxSend"),
    (
        0x003c_8b40,
        a_voice_set_time_stretch,
        "SND_EeVoiceSetTimeStretch",
    ),
    (
        0x003c_e0e0,
        a_voice_get_master_channel,
        "SND_EeVoiceGetMasterChannel",
    ),
    (0x003c_e118, a_voice_get_sub_index, "SND_EeVoiceGetSubIndex"),
    (0x003c_19a8, a_ee_thread, "SND_EeThread"),
    (0x003c_7d00, a_mixer_init, "SND_EeMixerInit"),
    (
        MIXER_INIT_MIX_FUNC,
        a_mixer_init_mix_func,
        "SND_EeMixerInitMixFunc",
    ),
    (0x003c_8148, a_mixer_set_mode, "SND_EeMixerSetMode"),
    (0x003c_bb78, a_mix_scaled, "SND_EeMixScaledVu0"),
    (0x003c_c848, a_fx_disable, "SND_EeFxDisable"),
    (0x003c_bc00, a_set_output_buffer, "SND_EeSetOutputBuffer"),
    (FX_LOOKUP, a_fx_lookup_param, "SND_EeFxLookupParam"),
    (FX_PROCESS, a_fx_process, "SND_EeFxProcess"),
    (FX_BUILD, a_fx_build, "SND_EeFxBuild"),
    (0x003c_c630, a_fx_load, "SND_EeFxLoad"),
    (FX_FREE, a_fx_free, "SND_EeFxFree"),
    (
        MIXER_SHUTDOWN_STUB,
        a_mixer_shutdown_stub,
        "SND_EeMixerShutdownStub",
    ),
    (0x003c_8018, a_mixer_shutdown, "SND_EeMixerShutdown"),
    (0x003c_8a40, a_voice_get_position, "SND_EeVoiceGetPosition"),
    (0x003c_8e28, a_voice_add_dsp, "SND_EeVoiceAddDsp"),
    (0x003c_8ec0, a_voice_remove_dsp, "SND_EeVoiceRemoveDsp"),
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::fakes::{self, boundary_mapped, kernel_map};
    use crate::difftest::{DATA, Rng, SP as STACK};

    /// Fixture data (clear of the addresses the fakes return, `DATA .. DATA + 0x40000`).
    const BASE: u32 = DATA + 0x20_0000;
    const VOICES: u32 = BASE + 0x1000;
    const NODES: u32 = BASE + 0x3000;
    const CHANNELS: u32 = BASE + 0x2000;
    const OUTS: u32 = BASE + 0x100;
    const SCRATCH: u32 = BASE + 0x6000;
    const BLOCK: u32 = BASE + 0x7000;
    const BUS_BUFFERS: u32 = BASE + 0x8000;

    #[test]
    fn replaced_voice_ramp_reaches_clip() {
        fakes::in_child(module_path!(), "replaced_voice_ramp_reaches_clip", || {
            let mut c = crate::difftest::fresh();
            for &(at, port, _) in TYPED.iter().chain(crate::snd_dsp::TYPED) {
                assert!(ssx3_game_base::ports::set(at, port));
            }
            wr8(&mut c, MIXER + OUT_CHANNELS, 1);
            wr8(&mut c, MIXER + IN_CHANNELS, 1);
            wr32(&mut c, MIXER + SMV, VOICES);
            wr8(&mut c, VOICES + V_STATUS, 2);
            wr8(&mut c, VOICES + V_GAIN_CHANGED, 1);
            wr32(&mut c, MIXER + MIXBUF, BUS_BUFFERS);
            wr32(&mut c, MIXER + OUTPUT_FILTER_HEAD, NODES);
            wr32(&mut c, NODES, crate::snd_dsp::CLIP16_PROCESS);
            wr32(&mut c, NODES + 8, 0);
            wr32(&mut c, OUTS, BLOCK);
            c.object::<DryBus>(BUS_BUFFERS);
            assert!(native_port!(VOICE_MIX_RAMP, a_voice_mix_ramp));
            fakes::hook(VOICE_MIX_RAMP, |c| {
                let plane = rd32(c, MIXER + MIXBUF);
                wr32(c, plane, 5.0f32.to_bits());
                set_ret(c, 16);
                ret(c);
            });
            // The interception leaves the native slot in place.
            assert!(!native_port!(VOICE_MIX_RAMP, a_voice_mix_ramp));
            mix_block(&mut c, OUTS, 16).unwrap();
            let got = rd16(&mut c, BLOCK);
            assert_eq!(got, 5);
        });
    }

    #[test]
    fn oversized_filter_result() {
        fakes::in_child(module_path!(), "oversized_filter_result", || {
            for &(at, port, _) in TYPED.iter().chain(crate::snd_dsp::TYPED) {
                assert!(ssx3_game_base::ports::set(at, port));
            }
            let mut c = crate::difftest::fresh();
            wr32(&mut c, MIXER + TEMPBUF, BASE + 0xa000);
            wr32(&mut c, MIXER + TEMPBUF + 4, BLOCK);
            wr32(&mut c, MIXER + MIX, MIX_SCALED);
            wr8(&mut c, MIXER + OUT_CHANNELS, 1);
            wr32(&mut c, MIXER + MIXBUF, BUS_BUFFERS);
            wr32(&mut c, VOICES + V_DRY_GAIN, 1.0f32.to_bits());
            wr32(&mut c, VOICES + V_FILTER_HEAD, NODES);
            wr32(&mut c, NODES, fake_target(10));
            c.object::<DryBus>(BUS_BUFFERS);
            assert!(ssx3_game_base::ports::set(MIX_SCALED, a_mix_scaled));
            wr32(&mut c, BLOCK + 0x7fc, 2.0f32.to_bits());
            wr32(&mut c, BLOCK + 0x800, 3.0f32.to_bits());
            c.hooks.miss = |c, _| {
                set_ret(c, 1024);
                ret(c);
            };
            mix_voice(&mut c, 0, VOICES, 512).unwrap();
            assert_eq!(
                c.object::<DryBus>(BUS_BUFFERS).samples[511],
                2.0f32.to_bits()
            );
            assert_eq!(rd32(&mut c, BUS_BUFFERS + 0x800), 3.0f32.to_bits());
        });
    }

    #[test]
    fn interior_mix_destination() {
        let mut c = crate::difftest::fresh();
        wr32(&mut c, BLOCK, 3.0f32.to_bits());
        c.object::<DryBus>(BUS_BUFFERS);
        mix_scaled(&mut c, 16, BLOCK, BUS_BUFFERS + 128, 1.0f32.to_bits());
        c.flush_objects();
        assert_eq!(rd32(&mut c, BUS_BUFFERS + 128), 3.0f32.to_bits());
    }

    #[test]
    fn init_clears_old_planes() {
        fakes::in_child(module_path!(), "init_clears_old_planes", || {
            let c = &mut *crate::difftest::fresh();
            crate::snd::mem_init_heap(c, BASE, 0x4000);
            c.object::<DryBus>(BASE + 0x40).samples[3] = 9;
            // Return just after clearing and rebuilding the arena.
            fakes::hook(0x003b_4dd8, |c| {
                set_ret(c, u32::MAX);
                ret(c);
            });
            assert_eq!(crate::snd::init(c, BASE, 0x4000).unwrap(), u32::MAX);
            assert_eq!(rd32(c, BASE + 0x4c), 0);
            assert!(c.live_object::<DryBus>(BASE + 0x40).is_none());
            assert!(crate::snd_memory::in_heap(c, BASE + 0x3800, DryBus::SIZE));
            assert!(!crate::snd_memory::in_heap(c, BASE + 0x3804, DryBus::SIZE));
        });
    }

    // Keep the sentinel outside the 16 samples cleared by mix_block.
    macro_rules! plane_hook {
        ($name:ident, $entry:expr, $c:ident, $body:block) => {
            #[test]
            fn $name() {
                fakes::in_child(module_path!(), stringify!($name), || {
                    let $c = &mut *crate::difftest::fresh();
                    wr8($c, MIXER + OUT_CHANNELS, 1);
                    wr32($c, MIXER + MIXBUF, BUS_BUFFERS);
                    wr32($c, MIXER + OUTPUT_FILTER_HEAD, NODES);
                    wr32($c, NODES, crate::snd_dsp::CLIP16_PROCESS);
                    wr32($c, OUTS, BLOCK);
                    $c.object::<DryBus>(BUS_BUFFERS).samples[16] = 27;
                    fakes::hook($entry, |c| {
                        assert_eq!(rd32(c, BUS_BUFFERS + 64), 27);
                        wr32(c, BUS_BUFFERS + 64, 28);
                        ret(c);
                    });
                    $body
                    assert_eq!($c.object::<DryBus>(BUS_BUFFERS).samples[16], 28);
                });
            }
        };
    }

    plane_hook!(replaced_scaled_mix, MIX_SCALED, c, {
        send(c, MIX_SCALED, 16, BLOCK, BUS_BUFFERS).unwrap();
    });
    plane_hook!(replaced_wet_declick, MIX_DECLICK16, c, {
        wr8(c, MIXER + WET_ACTIVE, 1);
        wr32(c, MIXER + STOPPED_WET, 1.0f32.to_bits());
        mix_block(c, OUTS, 16).unwrap();
    });
    plane_hook!(replaced_effect, FX_PROCESS, c, {
        wr32(c, MIXER + POST_MIX, FX_PROCESS);
        mix_block(c, OUTS, 16).unwrap();
    });

    plane_hook!(replaced_ramp_send, MIX_ADD_RAMP16, c, {
        wr32(c, VOICES + V_DRY_GAIN, 1.0f32.to_bits());
        ramp_send(c, VOICES + V_DRY_PREV, VOICES + V_DRY_GAIN, BUS_BUFFERS).unwrap();
    });
    plane_hook!(replaced_voice_finish, VOICE_FINISH, c, {
        wr32(c, VOICES + V_FILTER_HEAD, NODES);
        wr32(c, NODES, fake_target(9));
        c.hooks.miss = |c, _| {
            set_ret(c, u32::MAX);
            ret(c);
        };
        mix_voice(c, 0, VOICES, 16).unwrap();
    });
    plane_hook!(replaced_declick, MIX_DECLICK16, c, {
        wr32(c, MIXER + STOPPED_DRY, 1.0f32.to_bits());
        mix_block(c, OUTS, 16).unwrap();
    });
    plane_hook!(replaced_clip, crate::snd_dsp::CLIP16_PROCESS, c, {
        mix_block(c, OUTS, 16).unwrap();
    });

    #[test]
    fn full_plane_after_ramp() {
        let c = &mut *crate::difftest::fresh();
        c.object::<DryBus>(BUS_BUFFERS).samples[511] = 1.0f32.to_bits();
        wr32(c, BLOCK + 495 * 4, 2.0f32.to_bits());
        wr32(c, BLOCK + 496 * 4, 4.0f32.to_bits());
        c.object::<RenderBlock>(BLOCK);
        mix_scaled(c, 512, BLOCK, BUS_BUFFERS + RAMP_BYTES, 1.0f32.to_bits());
        assert_eq!(
            c.object::<DryBus>(BUS_BUFFERS).samples[511],
            3.0f32.to_bits()
        );
        assert_eq!(rd32(c, BUS_BUFFERS + DryBus::SIZE), 4.0f32.to_bits());
    }

    #[test]
    fn intercepted_filters_see_the_planes() {
        fakes::in_child(module_path!(), "intercepted_filters_see_the_planes", || {
            for &(at, port, name) in crate::snd_dsp::TYPED {
                if !name.ends_with("Process") {
                    continue;
                }
                let c = &mut *crate::difftest::fresh();
                assert!(ssx3_game_base::ports::set(at, port));
                assert!(crate::snd_dsp::native_filter(at), "{name}");
                wr8(c, MIXER + OUT_CHANNELS, 1);
                wr32(c, MIXER + MIXBUF, BUS_BUFFERS);
                c.object::<DryBus>(BUS_BUFFERS).samples[0] = 17;
                fakes::hook(at, replace_plane);
                render_block(c, at, NODES, 16, SCRATCH, BLOCK, None).unwrap();
                assert_eq!(c.object::<DryBus>(BUS_BUFFERS).samples[0], 19, "{name}");
            }
        });
    }

    #[test]
    fn replaced_upstream_sees_the_plane() {
        fakes::in_child(module_path!(), "replaced_upstream_sees_the_plane", || {
            // Sum has two independent upstream calls. Let the first finish
            // on the second pass so the replacement gets the second input.
            for (name, second) in [
                ("SND_DspLowpass_Process", false),
                ("SND_DspDistortion_Process", false),
                ("SND_DspFirHighpass_Process", false),
                ("SND_DspFirBandpass_Process", false),
                ("SND_DspSum_Process", false),
                ("SND_DspSum_Process", true),
                ("SND_DspResonator_Process", false),
                ("SND_DspBlockDelay_Process", false),
                ("SND_DspAllpass_Process", false),
            ] {
                let c = &mut *crate::difftest::fresh();
                install_mixer_ports();
                let &(at, _, _) = crate::snd_dsp::TYPED.iter().find(|e| e.2 == name).unwrap();
                assert!(crate::snd_dsp::native_filter(at), "{name}");
                wr8(c, MIXER + OUT_CHANNELS, 1);
                wr32(c, MIXER + MIXBUF, BUS_BUFFERS);
                c.object::<DryBus>(BUS_BUFFERS).samples[0] = 17;
                let up = NODES + 0x400;
                wr32(c, NODES, at);
                wr32(c, NODES + 8, up);
                wr32(c, up, fake_target(9));
                if second {
                    wr32(c, NODES + 8, up + 0x40);
                    wr32(c, up + 0x40, fake_target(10));
                    wr32(c, NODES + 12, up);
                }
                // Preallocate 16 frames for sum and delay. Mark delay pending.
                if name == "SND_DspSum_Process" || name == "SND_DspBlockDelay_Process" {
                    wr32(c, NODES + 0x1c, NODES + 0x800);
                    wr32(c, NODES + 0x20, 16);
                    wr16(c, NODES + 0x26, 1);
                }
                c.hooks.miss = |c, target| {
                    if target == fake_target(10) {
                        set_ret(c, 16);
                    } else {
                        assert_eq!(target, fake_target(9));
                        assert_eq!(rd32(c, BUS_BUFFERS), 17);
                        wr32(c, BUS_BUFFERS, 19);
                        set_ret(c, 0);
                    }
                    ret(c);
                };
                render_block(c, at, NODES, 16, SCRATCH, BLOCK, None).unwrap();
                assert_eq!(
                    c.object::<DryBus>(BUS_BUFFERS).samples[0],
                    19,
                    "{name} second={second}"
                );
            }
        });
    }

    pub(crate) fn register_test_voice(c: &mut Cpu, decoder: u32) {
        wr32(c, MIXER + SMV, VOICES);
        wr8(c, MIXER + IN_CHANNELS, 1);
        wr32(c, VOICES + V_PUPS, decoder);
    }

    pub(crate) fn replaced_test_ramp(c: &mut Cpu, decoder: u32) {
        register_test_voice(c, decoder);
        wr32(c, VOICES + V_FILTER_HEAD, decoder);
        assert!(ssx3_game_base::ports::set(VOICE_MIX_RAMP, a_voice_mix_ramp));
        fakes::hook(VOICE_MIX_RAMP, |c| {
            let ra = c.g[RA][0];
            let node = rd32(c, arg(c, 0) + V_FILTER_HEAD);
            let method = rd32(c, node);
            let result = gcall(c, method, [node, 16, 0, 0]).unwrap();
            set_ret(c, result);
            c.g[RA][0] = ra;
            ret(c);
        });
        call_voice_mix_ramp(c, VOICES).unwrap();
    }

    pub(crate) fn mix_test_head(c: &mut Cpu, node: u32) {
        wr32(c, VOICES + V_FILTER_HEAD, node);
        mix_voice(c, 0, VOICES, 16).unwrap();
    }

    fn install_mixer_ports() {
        for &(at, port, _) in TYPED
            .iter()
            .chain(crate::snd_dsp::TYPED)
            .chain(crate::snd_dec::TYPED)
            .chain(crate::snd_memory::TYPED)
        {
            assert!(ssx3_game_base::ports::set(at, port));
        }
        for &(at, port, _) in ssx3_game_libc::mem::TYPED {
            assert!(ssx3_game_base::ports::set(at, port));
        }
    }

    /// The voice has ended. `SND_EeVoiceFinish` frees its resampler node,
    /// and the callback allocates the same block and writes raw bytes.
    #[test]
    fn wrapped_finish_keeps_reused_node() {
        fakes::in_child(module_path!(), "wrapped_finish_keeps_reused_node", || {
            let c = &mut *crate::difftest::fresh();
            install_mixer_ports();
            crate::snd::mem_init_heap(c, BASE, 0x8000);
            wr32(c, MIXER + SMV, VOICES + 0x20_0000);
            wr8(c, MIXER + IN_CHANNELS, 1);
            let v = VOICES + 0x20_0000;
            let node = crate::snd_memory::mem_alloc(c, 0x38);
            for i in (0..0x38).step_by(4) {
                wr32(c, node + i, 0);
            }
            crate::snd_dsp::dsp_resample_init(c, node);
            wr32(c, node + 0x1c, 0x8000);
            wr32(c, v + V_FILTER_HEAD, node);
            wr32(c, v + V_RESAMPLER, node);
            // Its source: ends at once. The link after the resampler, so the free loop takes it too.
            let src = crate::snd_memory::mem_alloc(c, 0x20);
            for i in (0..0x20).step_by(4) {
                wr32(c, src + i, 0);
            }
            wr32(c, src, fake_target(9));
            wr32(c, node + 8, src);
            wr32(c, MIXER + CHAN_OVER_CALLBACK, fake_target(8));
            c.hooks.miss = |c, t| {
                if t == fake_target(9) {
                    set_ret(c, u32::MAX);
                } else {
                    // The freed node's slot again, as plain guest bytes.
                    let p = crate::snd_memory::mem_alloc(c, 0x38);
                    wr32(c, OUTS, p);
                    wr32(c, p + crate::snd_dsp::RS_FRAME, 77);
                    set_ret(c, 0);
                }
                ret(c);
            };
            fakes::hook(VOICE_FINISH, fakes::fall_back);
            mix_voice(c, 0, v, 16).unwrap();
            assert_eq!(rd32(c, OUTS), node);
            assert!(
                c.live_object::<crate::snd_dsp::Frame>(node + crate::snd_dsp::RS_FRAME)
                    .is_none()
            );
            c.flush_objects();
            assert_eq!(rd32(c, node + crate::snd_dsp::RS_FRAME), 77);
        });
    }

    #[test]
    fn replaced_block_sees_other_voices_history() {
        fakes::in_child(
            module_path!(),
            "replaced_block_sees_other_voices_history",
            || {
                use crate::snd_dsp::{Frame, RS_FRAME};
                let c = &mut *crate::difftest::fresh();
                wr32(c, MIXER + SMV, VOICES);
                wr8(c, MIXER + IN_CHANNELS, 2);
                let voice = voice_at(c, 1);
                wr32(c, voice + V_RESAMPLER, NODES);
                c.object::<Frame>(NODES + RS_FRAME).samples[0] = 8;
                fakes::hook(MIX_BLOCK_FN, |c| {
                    assert_eq!(rd32(c, NODES + RS_FRAME), 8);
                    wr32(c, NODES + RS_FRAME, 10);
                    ret(c);
                });
                mix(c, OUTS, 16).unwrap();
                assert_eq!(c.object::<Frame>(NODES + RS_FRAME).samples[0], 10);
            },
        );
    }

    fn replace_plane(c: &mut Cpu) {
        assert_eq!(rd32(c, BUS_BUFFERS), 17);
        wr32(c, BUS_BUFFERS, 19);
        ret(c);
    }

    #[test]
    fn replaced_block_sees_planes() {
        fakes::in_child(module_path!(), "replaced_block_sees_planes", || {
            let c = &mut *crate::difftest::fresh();
            wr8(c, MIXER + OUT_CHANNELS, 1);
            wr32(c, MIXER + MIXBUF, BUS_BUFFERS);
            c.object::<DryBus>(BUS_BUFFERS).samples[0] = 17;
            fakes::hook(MIX_BLOCK_FN, replace_plane);
            mix(c, OUTS, 16).unwrap();
            assert_eq!(c.object::<DryBus>(BUS_BUFFERS).samples[0], 19);
        });
    }

    #[test]
    fn replaced_mixer_returns_planes_on_unwind() {
        fakes::in_child(
            module_path!(),
            "replaced_mixer_returns_planes_on_unwind",
            || {
                let c = &mut *crate::difftest::fresh();
                wr8(c, MIXER + OUT_CHANNELS, 1);
                wr32(c, MIXER + MIXBUF, BUS_BUFFERS);
                c.object::<DryBus>(BUS_BUFFERS).samples[0] = 17;
                wr8(c, SND_SYNC + Y_MIX_FLAG, 1);
                wr32(c, PRE_MIX_HOOK, MIXER_SHUTDOWN_STUB);
                for at in [
                    MIXER_SHUTDOWN_STUB,
                    0x003b_5540,
                    RUN_CHANGE_CALLBACKS,
                    MEM_COPY,
                    RELEASE_FINISHED_VOICES,
                ] {
                    fakes::hook(at, ret);
                }
                fakes::hook(MIX_FN, |c| {
                    replace_plane(c);
                    c.pc = 0xdead_0000;
                });
                assert!(ee_thread_pass(c).is_err());
                assert_eq!(c.object::<DryBus>(BUS_BUFFERS).samples[0], 19);
            },
        );
    }

    #[test]
    fn shutdown_publishes_before_replaced_free() {
        fakes::in_child(
            module_path!(),
            "shutdown_publishes_before_replaced_free",
            || {
                let c = &mut *crate::difftest::fresh();
                wr32(c, PRE_MIX_HOOK, MIXER_SHUTDOWN_STUB);
                wr32(c, 0x0044_c470, MIXER_SHUTDOWN_STUB);
                crate::snd::mem_init_heap(c, BASE, 0x10000);
                wr8(c, DATA + OUT_CHANNELS, 2);
                mixer_init(c, DATA).unwrap();
                let plane = rd32(c, MIXER + MIXBUF);
                c.object::<DryBus>(plane).samples[0] = 23;
                let scratch = scratch_base(c);
                c.object::<Scratch>(scratch).samples[0] = 29;
                fakes::hook(0x003b_5e98, ret);
                mixer_shutdown(c).unwrap();
                assert!(c.live_object::<DryBus>(plane).is_none());
                assert_eq!(rd32(c, plane), 23);
                assert!(c.live_object::<Scratch>(scratch).is_none());
                assert_eq!(rd32(c, scratch), 29);
            },
        );
    }

    #[test]
    fn second_effect_route_lends_its_destination() {
        fakes::in_child(
            module_path!(),
            "second_effect_route_lends_its_destination",
            || {
                let c = &mut *crate::difftest::fresh();
                let second = BUS_BUFFERS + 0x800;
                wr8(c, MIXER + OUT_CHANNELS, 2);
                wr32(c, MIXER + MIXBUF, BUS_BUFFERS);
                wr32(c, MIXER + MIXBUF + 4, second);
                wr32(c, MIXER + MIX, fake_target(5));
                wr32(c, MIXER + TEMPBUF + 4, BLOCK);
                wr32(c, FX_DESC_PTR, BASE);
                wr32(c, BASE + 4, 1);
                wr32(c, FX_ENTRIES, BASE + 0x100);
                wr32(c, BASE + 0x100, NODES);
                wr32(c, FX_SLOTS, BASE + 0x200);
                wr32(c, BASE + 0x204, NODES + 0x100);
                wr32(c, NODES + 0x100, fake_target(4));
                // Layout zero, two outputs. Channel zero also routes to one.
                wr8(c, FX_ROUTES + 0x48, 1);
                wr8(c, FX_ROUTES + 0x49, 0xff);
                c.object::<DryBus>(second).samples[0] = 11;
                c.hooks.miss = |c, target| {
                    if target == fake_target(5) {
                        let p = arg(c, 2);
                        let value = rd32(c, p);
                        wr32(c, p, value + 1);
                    }
                    set_ret(c, 16);
                    ret(c);
                };
                fx_process(c, 16).unwrap();
                assert_eq!(rd32(c, BUS_BUFFERS), 1);
                assert_eq!(c.object::<DryBus>(second).samples[0], 12);
            },
        );
    }

    #[test]
    fn dry_samples_survive_the_ramp_and_clip() {
        use crate::snd_dsp::{dsp_clip16_process, mix_add_ramp16, mix_declick16};

        let mut c = crate::difftest::fresh();
        let one = 1.0f32.to_bits();
        let two = 2.0f32.to_bits();
        // RAM starts at zero. Every result depends on the plane's existing value.
        c.object::<DryBus>(BUS_BUFFERS).samples.fill(two);
        for i in 0..32 {
            wr32(&mut c, BLOCK + 4 * i, one);
        }
        mix_add_ramp16(&mut c, BLOCK, BUS_BUFFERS, FpuF32(one), FpuF32(one));
        assert_eq!(
            c.object::<DryBus>(BUS_BUFFERS).samples[..16],
            [3.0f32.to_bits(); 16]
        );
        mix_scaled(&mut c, 32, BLOCK, BUS_BUFFERS + 64, two);
        assert_eq!(
            c.object::<DryBus>(BUS_BUFFERS).samples[16..48],
            [4.0f32.to_bits(); 32]
        );
        mix_scaled(&mut c, 16, BLOCK, BUS_BUFFERS, one);
        assert_eq!(
            c.object::<DryBus>(BUS_BUFFERS).samples[..16],
            [4.0f32.to_bits(); 16]
        );

        wr32(&mut c, BASE, 17.0f32.to_bits());
        mix_declick16(&mut c, BASE, BUS_BUFFERS);
        let plane = c.object::<DryBus>(BUS_BUFFERS);
        assert_eq!(plane.samples[0], 20.0f32.to_bits());
        assert_eq!(plane.samples[15], 5.0f32.to_bits());
        assert_eq!(rd32(&mut c, BASE), 0);
        assert_eq!(
            dsp_clip16_process(&mut c, NODES, 32, BUS_BUFFERS, OUTS).unwrap(),
            32
        );
        assert_eq!(rd16(&mut c, OUTS), 20);
        assert_eq!(rd16(&mut c, OUTS + 30), 5);
        assert_eq!(rd16(&mut c, OUTS + 62), 4);

        clear_bus(&mut c, BUS_BUFFERS, 16).unwrap();
        let plane = c.object::<DryBus>(BUS_BUFFERS);
        assert_eq!(plane.samples[..16], [0; 16]);
        assert_eq!(plane.samples[16], 4.0f32.to_bits());
        assert_eq!(plane.samples[511], two);
        assert_eq!(
            c.peek_span(BUS_BUFFERS + 64, 4, |c| rd32(c, BUS_BUFFERS + 64)),
            4.0f32.to_bits()
        );
    }

    #[test]
    fn dry_clear_live_and_hook() {
        fakes::in_child(module_path!(), "dry_clear_live_and_hook", || {
            let mut c = crate::difftest::fresh();
            let &(_, native, _) = ssx3_game_libc::mem::TYPED
                .iter()
                .find(|e| e.0 == MEMSET)
                .unwrap();
            assert!(ssx3_game_base::ports::set(MEMSET, native));
            c.object::<DryBus>(BUS_BUFFERS).samples.fill(19);
            clear_bus(&mut c, BUS_BUFFERS, 16).unwrap();
            let plane = c.object::<DryBus>(BUS_BUFFERS);
            assert_eq!(plane.samples[..16], [0; 16]);
            assert_eq!(plane.samples[16], 19);
            plane.samples[0] = 21;

            fakes::hook(MEMSET, |c| {
                let dst = arg(c, 0);
                assert_eq!([dst, arg(c, 1), arg(c, 2)], [BUS_BUFFERS, 0, 64]);
                assert_eq!(rd32(c, dst), 21);
                wr32(c, dst, 23);
                set_ret(c, dst);
                ret(c);
            });
            clear_bus(&mut c, BUS_BUFFERS, 16).unwrap();
            let plane = c.object::<DryBus>(BUS_BUFFERS);
            assert_eq!(plane.samples[0], 23);
            assert_eq!(plane.samples[16], 19);
        });
    }

    #[test]
    fn dry_foreign_stages_see_the_live_plane() {
        let mut c = crate::difftest::fresh();
        c.object::<DryBus>(BUS_BUFFERS).samples[16] = 7;
        c.hooks.miss = |c, target| {
            let p = match target {
                // Interior destination of a replacement mixer.
                t if t == fake_target(1) => arg(c, 2),
                // Output of the stage upstream of clip.
                t if t == fake_target(2) => arg(c, 3) + 64,
                // The post-mix hook and the per-plane effect.
                t if t == fake_target(3) => rd32(c, MIXER + MIXBUF) + 64,
                t if t == fake_target(4) => arg(c, 2) + 64,
                _ => panic!("unexpected stage {target:#x}"),
            };
            let word = rd32(c, p);
            wr32(c, p, word + 1);
            set_ret(c, 16);
            ret(c);
        };
        send(&mut c, fake_target(1), 16, BLOCK, BUS_BUFFERS + 64).unwrap();
        assert_eq!(c.object::<DryBus>(BUS_BUFFERS).samples[16], 8);
        wr32(&mut c, NODES + 8, NODES + 32);
        wr32(&mut c, NODES + 32, fake_target(2));
        c.object::<DryBus>(BUS_BUFFERS).samples[16] = 10;
        crate::snd_dsp::dsp_clip16_process(&mut c, NODES, 32, BUS_BUFFERS, OUTS).unwrap();
        assert_eq!(c.object::<DryBus>(BUS_BUFFERS).samples[16], 11);

        wr8(&mut c, MIXER + OUT_CHANNELS, 1);
        wr32(&mut c, MIXER + MIXBUF, BUS_BUFFERS);
        wr32(&mut c, MIXER + POST_MIX, fake_target(3));
        wr32(&mut c, MIXER + MIXBUF + BUS_FX, NODES + 32);
        wr32(&mut c, NODES + 32, fake_target(4));
        wr32(&mut c, MIXER + TEMPBUF, SCRATCH);
        wr32(&mut c, MIXER + OUTPUT_FILTER_HEAD, NODES);
        wr32(&mut c, NODES, crate::snd_dsp::CLIP16_PROCESS);
        wr32(&mut c, NODES + 8, 0);
        wr32(&mut c, OUTS, BLOCK);
        c.object::<DryBus>(BUS_BUFFERS).samples[16] = 20;
        mix_block(&mut c, OUTS, 16).unwrap();
        assert_eq!(c.object::<DryBus>(BUS_BUFFERS).samples[16], 22);
    }

    #[test]
    fn dry_free_compacts_and_reuses_the_slot() {
        use crate::snd_memory::{mem_alloc, mem_free};

        let mut c = crate::difftest::fresh();
        crate::snd::mem_init_heap(&mut c, BASE, 0x4000);
        let raw = mem_alloc(&mut c, 0x840);
        let next = mem_alloc(&mut c, 0x840);
        assert_eq!((raw, next), (BASE + 0x20, BASE + 0x860));
        let (a, b) = (raw + 32, next + 32);
        wr32(&mut c, raw, 55);
        c.object::<DryBus>(a).samples[511] = 11;
        c.object::<DryBus>(b).samples[0] = 22;
        mem_free(&mut c, a);
        assert!(c.live_object::<DryBus>(a).is_some());
        mem_free(&mut c, raw);
        assert!(c.live_object::<DryBus>(a).is_none());
        assert_eq!(rd32(&mut c, raw), 55);
        assert_eq!(rd32(&mut c, a + 0x7fc), 11);
        assert_eq!(rd32(&mut c, BASE + 0x3ff8), 0x840);
        assert_eq!(c.live_object::<DryBus>(b).unwrap().samples[0], 22);

        // A leftover view of the free gap must be discarded without writing it.
        c.object::<DryBus>(a).samples[511] = 99;
        assert_eq!(mem_alloc(&mut c, 0x840), raw);
        assert!(c.live_object::<DryBus>(a).is_none());
        assert_eq!(rd32(&mut c, a + 0x7fc), 11);
        crate::snd::mem_init_heap(&mut c, BASE, 0x4000);
        assert!(c.live_object::<DryBus>(b).is_none());
        assert_eq!(rd32(&mut c, b), 22);
    }

    #[test]
    fn dry_mixer_rebuilds_all_planes() {
        let mut c = crate::difftest::fresh();
        // Empty critical-section callbacks, no fast RAM or input voices.
        wr32(&mut c, 0x0044_c46c, MIXER_SHUTDOWN_STUB);
        wr32(&mut c, 0x0044_c470, MIXER_SHUTDOWN_STUB);
        crate::snd::mem_init_heap(&mut c, BASE, 0x10000);
        for planes in [2, 4, 6, 2] {
            wr8(&mut c, DATA + OUT_CHANNELS, planes);
            mixer_init(&mut c, DATA).unwrap();
            for i in 0..planes {
                // Header 0x20 + two rounded 0x2060 temporaries, then align to 64.
                let p = BASE + 0x4100 + 0x840 * i;
                assert_eq!(rd32(&mut c, MIXER + MIXBUF + 4 * i), p);
                let plane = c.live_object::<DryBus>(p).unwrap();
                assert_eq!(plane.samples, [0; 512]);
                plane.samples[511] = planes + i;
            }
            mixer_shutdown(&mut c).unwrap();
            for i in 0..planes {
                let p = BASE + 0x4100 + 0x840 * i;
                assert!(c.live_object::<DryBus>(p).is_none());
                assert_eq!(rd32(&mut c, p + 0x7fc), planes + i);
            }
            assert_eq!(rd32(&mut c, BASE + 0x14), 0);
        }
    }

    #[test]
    fn render_block_feeds_last_sample_and_sends() {
        use crate::snd_dsp::{dsp_resample_process, mix_add_ramp16};

        let mut c = crate::difftest::fresh();
        let one = 1.0f32.to_bits();
        c.object::<RenderBlock>(BLOCK).samples.fill(77);
        // Half speed on 0, 2, 4, ... gives exactly 0, 1, 2, ... . RAM
        // under both live planes still contains zero.
        wr32(&mut c, NODES + 0x1c, 0x8000);
        for i in 0..20 {
            wr32(&mut c, SCRATCH + 4 * i, ((2 * i) as f32).to_bits());
        }
        assert_eq!(
            dsp_resample_process(&mut c, NODES, 32, SCRATCH, BLOCK).unwrap(),
            32
        );
        let samples = &c.live_object::<RenderBlock>(BLOCK).unwrap().samples;
        assert_eq!(samples[1], one);
        assert_eq!(samples[31], 31.0f32.to_bits());
        assert_eq!(samples[32], 77);
        assert_eq!(last_sample(&mut c, BLOCK, 16), 15.0f32.to_bits());
        assert_eq!(last_sample(&mut c, BLOCK, 32), 31.0f32.to_bits());
        c.object::<DryBus>(BUS_BUFFERS).samples.fill(one);
        mix_add_ramp16(&mut c, BLOCK, BUS_BUFFERS, FpuF32(one), FpuF32(one));
        assert_eq!(
            c.object::<DryBus>(BUS_BUFFERS).samples[15],
            16.0f32.to_bits()
        );
        mix_scaled(&mut c, 32, BLOCK, BUS_BUFFERS + 64, one);
        assert_eq!(
            c.object::<DryBus>(BUS_BUFFERS).samples[47],
            32.0f32.to_bits()
        );
        mix_scaled(&mut c, 16, BLOCK, FX_SEND_BUFFER, one);
        assert_eq!(rd32(&mut c, FX_SEND_BUFFER + 60), 15.0f32.to_bits());
        assert_eq!(
            c.peek_span(BLOCK + 124, 4, |c| rd32(c, BLOCK + 124)),
            31.0f32.to_bits()
        );
    }

    #[test]
    fn render_overlap_loads_whole_groups_before_stores() {
        let mut c = crate::difftest::fresh();
        let one = 1.0f32.to_bits();
        c.object::<RenderBlock>(BLOCK).samples.fill(one);
        mix_scaled(&mut c, 32, BLOCK, BLOCK + 16, one);
        let samples = &c.live_object::<RenderBlock>(BLOCK).unwrap().samples;
        assert_eq!(samples[..4], [one; 4]);
        assert_eq!(samples[4..20], [2.0f32.to_bits(); 16]);
        // The next group sees the previous group's final four stores.
        assert_eq!(samples[20..24], [3.0f32.to_bits(); 4]);
        assert_eq!(samples[24..36], [2.0f32.to_bits(); 12]);

        // In-place interpolation must read all inputs before it overwrites them.
        let samples = &mut c.object::<RenderBlock>(BLOCK).samples;
        for i in 0..12 {
            samples[i] = ((2 * i) as f32).to_bits();
        }
        wr32(&mut c, NODES + 0x1c, 0x8000);
        crate::snd_dsp::dsp_resample_process(&mut c, NODES, 16, BLOCK, BLOCK).unwrap();
        assert_eq!(last_sample(&mut c, BLOCK, 16), 15.0f32.to_bits());
    }

    #[test]
    fn render_upstream_scratch_and_unity_history() {
        use crate::snd_dsp::dsp_resample_process;

        let mut c = crate::difftest::fresh();
        c.object::<RenderBlock>(BLOCK).samples[0] = 33;
        wr32(&mut c, NODES + 8, NODES + 64);
        wr32(&mut c, NODES + 64, fake_target(5));
        wr32(&mut c, NODES + 0x1c, 0x8000);
        c.hooks.miss = |c, target| {
            assert_eq!(target, fake_target(5));
            let scratch = arg(c, 2);
            let out = arg(c, 3);
            if scratch == BLOCK {
                assert_eq!(rd32(c, scratch), 33);
                wr32(c, scratch, 44);
                set_ret(c, u32::MAX);
            } else {
                assert_eq!(out, BLOCK + 8);
                assert_eq!(rd32(c, out), 55);
                for i in 0..16 {
                    wr32(c, out + 4 * i, 100 + i);
                }
                set_ret(c, 16);
            }
            ret(c);
        };
        assert_eq!(
            dsp_resample_process(&mut c, NODES, 16, SCRATCH, BLOCK).unwrap(),
            u32::MAX
        );
        assert_eq!(c.live_object::<RenderBlock>(BLOCK).unwrap().samples[0], 44);
        // Unity preserves the two untaken frame words before the shifted output.
        wr32(&mut c, NODES + 0x1c, 0x1_0000);
        wr16(&mut c, NODES + 0x26, 2);
        wr32(&mut c, NODES + 0x30, 7);
        wr32(&mut c, NODES + 0x34, 8);
        c.object::<RenderBlock>(BLOCK).samples[2] = 55;
        assert_eq!(
            dsp_resample_process(&mut c, NODES, 16, SCRATCH, BLOCK).unwrap(),
            16
        );
        assert_eq!(
            c.live_object::<RenderBlock>(BLOCK).unwrap().samples[..3],
            [7, 8, 100]
        );
        assert_eq!(rd32(&mut c, NODES + 0x28), 112);
        assert_eq!(rd32(&mut c, NODES + 0x34), 115);
    }

    #[test]
    fn render_replacements_see_the_block_and_return_it_on_unwind() {
        let mut c = crate::difftest::fresh();
        wr32(&mut c, MIXER + TEMPBUF + 4, BLOCK);
        wr32(&mut c, VOICES + V_FILTER_HEAD, NODES);
        wr32(&mut c, NODES, fake_target(6));
        c.object::<RenderBlock>(BLOCK).samples[0] = 17;
        c.hooks.miss = |c, target| {
            if target == fake_target(6) {
                let out = arg(c, 3);
                let first = rd32(c, out);
                wr32(c, out + 60, first + 1);
                wr32(c, out + 8, first + 2);
                set_ret(c, 3);
                ret(c);
            } else if target == fake_target(8) {
                let block = rd32(c, MIXER + TEMPBUF + 4);
                let word = rd32(c, block);
                wr32(c, block, word + 1);
                ret(c);
            } else {
                assert_eq!(target, fake_target(7));
                let src = arg(c, 1);
                assert_eq!(rd32(c, src), 31);
                wr32(c, src, 30);
                c.pc = 0xdead_0000;
            }
        };
        assert_eq!(voice_mix_ramp(&mut c, VOICES).unwrap(), 16);
        assert_eq!(rd32(&mut c, VOICES + V_LAST_MIXED), 18);
        c.object::<RenderBlock>(BLOCK).samples[0] = 23;
        mix_voice(&mut c, 0, VOICES, 32).unwrap();
        assert_eq!(rd32(&mut c, VOICES + V_LAST_MIXED), 25);
        c.object::<RenderBlock>(BLOCK).samples[0] = 28;
        wr32(&mut c, MIXER + POST_MIX, fake_target(8));
        mix_block(&mut c, OUTS, 16).unwrap();
        assert_eq!(c.live_object::<RenderBlock>(BLOCK).unwrap().samples[0], 29);
        // Leave RAM stale again before a replacement mixer unwinds.
        c.object::<RenderBlock>(BLOCK).samples[0] = 31;
        assert!(send(&mut c, fake_target(7), 16, BLOCK, BUS_BUFFERS).is_err());
        assert_eq!(c.live_object::<RenderBlock>(BLOCK).unwrap().samples[0], 30);
    }

    #[test]
    fn scratch_foreign_render_post_and_effect() {
        use crate::snd_dsp::{Frame, RS_FRAME};
        let mut c = crate::difftest::fresh();
        let scratch = BASE + 0xa000;
        wr32(&mut c, MIXER + TEMPBUF, scratch);
        wr32(&mut c, MIXER + TEMPBUF + 4, BLOCK);
        wr32(&mut c, VOICES + V_FILTER_HEAD, NODES);
        wr32(&mut c, VOICES + V_RESAMPLER, NODES + 64);
        wr32(&mut c, NODES, fake_target(10));
        c.object::<Scratch>(scratch).samples[0] = 17;
        c.object::<Frame>(NODES + 64 + RS_FRAME).samples[0] = 19;
        c.hooks.miss = |c, target| {
            if target == fake_target(10) {
                let p = arg(c, 2);
                assert_eq!(rd32(c, p), 17);
                assert_eq!(rd32(c, NODES + 64 + RS_FRAME), 19);
                wr32(c, p, 21);
                wr32(c, NODES + 64 + RS_FRAME, 23);
            } else if target == fake_target(11) {
                let p = scratch_base(c);
                assert_eq!(rd32(c, p), 25);
                wr32(c, p, 27);
            } else {
                assert_eq!(target, fake_target(12));
                let p = arg(c, 3);
                assert_eq!(rd32(c, p), 29);
                wr32(c, p, 7.0f32.to_bits());
            }
            set_ret(c, 0);
            ret(c);
        };
        mix_voice(&mut c, 0, VOICES, 16).unwrap();
        assert_eq!(c.object::<Scratch>(scratch).samples[0], 21);
        assert_eq!(c.object::<Frame>(NODES + 64 + RS_FRAME).samples[0], 23);
        c.object::<Scratch>(scratch).samples[0] = 25;
        wr32(&mut c, MIXER + POST_MIX, fake_target(11));
        mix_block(&mut c, OUTS, 16).unwrap();
        assert_eq!(c.object::<Scratch>(scratch).samples[0], 27);
        c.object::<Scratch>(scratch).samples[0] = 29;
        wr32(&mut c, MIXER + POST_MIX, 0);
        wr8(&mut c, MIXER + OUT_CHANNELS, 1);
        wr32(&mut c, MIXER + MIXBUF, BUS_BUFFERS);
        wr32(&mut c, MIXER + MIXBUF + BUS_FX, NODES + 32);
        wr32(&mut c, NODES + 32, fake_target(12));
        wr32(&mut c, MIXER + OUTPUT_FILTER_HEAD, NODES);
        wr32(&mut c, NODES, crate::snd_dsp::CLIP16_PROCESS);
        wr32(&mut c, OUTS, BLOCK);
        mix_block(&mut c, OUTS, 16).unwrap();
        assert_eq!(c.object::<Scratch>(scratch).samples[0], 7.0f32.to_bits());
        assert_eq!(rd16(&mut c, BLOCK), 7);
    }

    #[test]
    fn scratch_rate_hook() {
        fakes::in_child(module_path!(), "scratch_rate_hook", || {
            use crate::snd_dsp::{Frame, RS_FRAME};
            let mut c = crate::difftest::fresh();
            wr32(&mut c, MIXER + SMV, VOICES);
            wr32(&mut c, VOICES + V_RESAMPLER, NODES);
            c.object::<Frame>(NODES + RS_FRAME).samples[0] = 7;
            fakes::hook(RESAMPLE_SET_RATE, |c| {
                let p = arg(c, 0) + RS_FRAME;
                assert_eq!(rd32(c, p), 7);
                wr32(c, p, 9);
                ret(c);
            });
            voice_set_pitch(&mut c, 0, 0x8000).unwrap();
            assert_eq!(c.object::<Frame>(NODES + RS_FRAME).samples[0], 9);
        });
    }

    #[test]
    fn scratch_lifetime() {
        let mut c = crate::difftest::fresh();
        wr32(&mut c, 0x0044_c46c, MIXER_SHUTDOWN_STUB);
        wr32(&mut c, 0x0044_c470, MIXER_SHUTDOWN_STUB);
        crate::snd::mem_init_heap(&mut c, BASE, 0x10000);
        let p = BASE + 0x40;
        for value in [12, 34] {
            wr32(&mut c, p, value);
            mixer_init(&mut c, DATA).unwrap();
            assert_eq!(scratch_base(&mut c), p);
            let src = c.live_object::<Scratch>(p).unwrap();
            assert_eq!(src.samples[0], value);
            src.samples[2047] = value + 1;
            mixer_shutdown(&mut c).unwrap();
            assert!(c.live_object::<Scratch>(p).is_none());
            assert_eq!(rd32(&mut c, p + 0x1ffc), value + 1);
        }
    }

    #[test]
    fn render_lifetime_tracks_the_second_temporary() {
        let mut c = crate::difftest::fresh();
        wr32(&mut c, 0x0044_c46c, MIXER_SHUTDOWN_STUB);
        wr32(&mut c, 0x0044_c470, MIXER_SHUTDOWN_STUB);
        crate::snd::mem_init_heap(&mut c, BASE, 0x10000);
        let block = BASE + 0x2080;
        for value in [12, 34] {
            wr32(&mut c, block, value);
            mixer_init(&mut c, DATA).unwrap();
            assert_eq!(rd32(&mut c, MIXER + TEMPBUF + 4), block);
            let plane = c.live_object::<RenderBlock>(block).unwrap();
            assert_eq!(plane.samples[0], value);
            plane.samples[511] = value + 1;
            mixer_shutdown(&mut c).unwrap();
            assert!(c.live_object::<RenderBlock>(block).is_none());
            assert_eq!(rd32(&mut c, block + 0x7fc), value + 1);
        }
    }

    /// While `GATE` holds `MAGIC` the callees (reached through their override slots, or through
    /// the `miss` hook for addresses with no function) are fakes: they log the call, answer, and
    /// keep what they were given a pointer to.
    const GATE: u32 = DATA + 0x30_0000;
    const MAGIC: u32 = 0x5d_ee_0001;
    /// Forced answer of `SND_EeVoiceMixRamp`, the start function's result word and the capture
    /// counter.
    const RAMP_RESULT: u32 = GATE + 0x40;
    const START_RESULT: u32 = GATE + 0x44;
    const CAPTURE_N: u32 = GATE + 0x48;
    /// Where `store_v0` leaves the result.
    const RES: u32 = GATE + 0x50;
    /// Forced answers of the fake call targets `FAKE + 0x10 * k` (`0xffff_fffe`: answer 0).
    const BY_TARGET: u32 = GATE + 0x100;
    const CAPTURE: u32 = DATA + 0x31_0000;
    /// The decoder start function of `SND_EeVoiceStart`.
    const START: u32 = fakes::FAKE + 0x10;

    fn fake_target(k: u32) -> u32 {
        fakes::FAKE + 0x10 * k
    }

    /// Force the answer of fake target `k`.
    fn answer(c: &mut Cpu, k: u32, v: u32) {
        c.bus.write32(BY_TARGET + 4 * k, v);
    }

    /// The gated callee: keep the buffers a callee reads through a pointer (the stack is outside
    /// the compared RAM), log the call, then answer.
    fn callee(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let mixer_outs = c.bus.read32(MIXER + 4) >> 8 & 0xff;
        let kept = match target {
            LOWPASS_SET_PARAMS => Some((a1, 3)),
            HIGHPASS_SET_CUTOFF => Some((a1, 2)),
            START => Some((a1, 11)),
            MIX_BLOCK_FN => Some((a0, mixer_outs.min(8))),
            _ => None,
        };
        if let Some((p, words)) = kept {
            let n = c.bus.read32(CAPTURE_N);
            c.bus.write32(CAPTURE_N, n.wrapping_add(1));
            for i in 0..words {
                let w = c.bus.read32(p.wrapping_add(4 * i));
                c.bus.write32(CAPTURE + 0x30 * (n % 32) + 4 * i, w);
            }
        }
        fakes::fake_call(c, target);
        let forced = match target {
            t if (fakes::FAKE..fakes::FAKE + 0x400).contains(&t) => {
                c.bus.read32(BY_TARGET + (t - fakes::FAKE) / 4)
            }
            VOICE_MIX_RAMP => c.bus.read32(RAMP_RESULT),
            _ => 0,
        };
        match forced {
            0 => {}
            0xffff_fffe => c.g[V0][0] = 0,
            v => c.g[V0][0] = sx(v),
        }
        if target == START {
            let result = c.bus.read32(START_RESULT);
            c.bus.write32(a1.wrapping_add(0x28), result);
        }
    }

    fn miss_hook(c: &mut Cpu, target: u32) {
        callee(c, target);
    }

    macro_rules! slots {
        ($($name:ident $addr:literal $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    callee(c, $addr);
                }
            )*
            fn install() {
                $(
                    fakes::hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                fakes::hook(
                    0x0042_3de0,
                    fake_wait);
            }
        };
    }

    /// The mark of a pass that is over.
    const END_OF_PASS: u32 = 0xdead_0000;

    /// `WaitSema`: the old thread's wait for the next tick ends the old body (the pass is over).
    fn fake_wait(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        callee(c, 0x0042_3de0);
        c.pc = END_OF_PASS;
    }

    slots! {
        f_mem_alloc 0x003b_5c60 s13 OVERRIDE_003B5C60 f_003b5c60__generated;
        f_mem_free 0x003b_5e98 s13 OVERRIDE_003B5E98 f_003b5e98__generated;
        f_lock 0x003b_58a0 s13 OVERRIDE_003B58A0 f_003b58a0__generated;
        f_unlock 0x003b_58d8 s13 OVERRIDE_003B58D8 f_003b58d8__generated;
        f_service 0x003b_5540 s13 OVERRIDE_003B5540 f_003b5540__generated;
        f_change_callbacks 0x003b_54e0 s13 OVERRIDE_003B54E0 f_003b54e0__generated;
        f_mem_copy 0x003c_51e8 s13 OVERRIDE_003C51E8 f_003c51e8__generated;
        f_release_voices 0x003c_1298 s13 OVERRIDE_003C1298 f_003c1298__generated;
        f_save_vu0 0x003c_0858 s13 OVERRIDE_003C0858 f_003c0858__generated;
        f_restore_vu0 0x003c_08f8 s13 OVERRIDE_003C08F8 f_003c08f8__generated;
        f_save_spr 0x003c_09b8 s13 OVERRIDE_003C09B8 f_003c09b8__generated;
        f_restore_spr 0x003c_0a60 s13 OVERRIDE_003C0A60 f_003c0a60__generated;
        f_stream_callbacks 0x003c_7080 s13 OVERRIDE_003C7080 f_003c7080__generated;
        f_insert_sorted 0x003c_8f48 s14 OVERRIDE_003C8F48 f_003c8f48__generated;
        f_dsp_remove 0x003c_8fb0 s14 OVERRIDE_003C8FB0 f_003c8fb0__generated;
        f_resample_init 0x003c_bb28 s14 OVERRIDE_003CBB28 f_003cbb28__generated;
        f_resample_rate 0x003c_b538 s14 OVERRIDE_003CB538 f_003cb538__generated;
        f_lowpass_init 0x003c_a870 s14 OVERRIDE_003CA870 f_003ca870__generated;
        f_lowpass_params 0x003c_a8a0 s14 OVERRIDE_003CA8A0 f_003ca8a0__generated;
        f_highpass_init 0x003c_a990 s14 OVERRIDE_003CA990 f_003ca990__generated;
        f_highpass_cutoff 0x003c_a9d8 s14 OVERRIDE_003CA9D8 f_003ca9d8__generated;
        f_dist_init 0x003c_b528 s14 OVERRIDE_003CB528 f_003cb528__generated;
        f_dist_amount 0x003c_b4a8 s14 OVERRIDE_003CB4A8 f_003cb4a8__generated;
        f_stretch_ratio 0x003c_b110 s14 OVERRIDE_003CB110 f_003cb110__generated;
        f_stretch_init 0x003c_b280 s14 OVERRIDE_003CB280 f_003cb280__generated;
        f_clip16_init 0x003c_a7a0 s14 OVERRIDE_003CA7A0 f_003ca7a0__generated;
        f_declick 0x003c_7600 s14 OVERRIDE_003C7600 f_003c7600__generated;
        f_add_ramp 0x003c_7828 s14 OVERRIDE_003C7828 f_003c7828__generated;
        f_mix_ramp 0x003c_7ab0 s14 OVERRIDE_003C7AB0 f_003c7ab0__generated;
        f_finish 0x003c_8430 s14 OVERRIDE_003C8430 f_003c8430__generated;
        f_stop 0x003c_8468 s14 OVERRIDE_003C8468 f_003c8468__generated;
        f_mix_block 0x003c_85d0 s14 OVERRIDE_003C85D0 f_003c85d0__generated;
        f_mix 0x003c_8968 s14 OVERRIDE_003C8968 f_003c8968__generated;
        f_dec_alloc 0x003c_c918 s14 OVERRIDE_003CC918 f_003cc918__generated;
        f_dec_free 0x003c_c928 s14 OVERRIDE_003CC928 f_003cc928__generated;
        f_reg_pcm16 0x003c_9268 s14 OVERRIDE_003C9268 f_003c9268__generated;
        f_reg_eaxa 0x003c_92b0 s14 OVERRIDE_003C92B0 f_003c92b0__generated;
        f_reg_utk 0x003c_92f8 s14 OVERRIDE_003C92F8 f_003c92f8__generated;
        f_init_mix_func 0x003c_8128 s14 OVERRIDE_003C8128 f_003c8128__generated;
        f_memset 0x0041_6210 s15 OVERRIDE_00416210 f_00416210__generated;
        f_sif_set_dma 0x0042_4160 s15 OVERRIDE_00424160 f_00424160__generated;
    }

    /// The kernel's map, without the two calls [`ee_thread_pass`] leaves out.
    fn call_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] {
            0x003c_0858 | 0x003c_08f8 => fakes::Map::Drop(0),
            _ => kernel_map(c, call),
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twin needs `pc`), the callee
    /// fakes switched on, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        install();
        boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5dee_0000 ^ entry as u64, 0);
                c.pc = entry;
                c.hooks.miss = miss_hook;
                c.bus.write32(GATE, MAGIC);
                fix(c, &mut r, seed);
            },
            call_map,
            &[],
        );
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// The mixer: `inputs` voices at `VOICES` (random contents), `outs` buses.
    fn mixer(c: &mut Cpu, r: &mut Rng, inputs: u32, outs: u32) {
        c.bus.write8(MIXER + IN_CHANNELS, inputs as u8);
        c.bus.write8(MIXER + OUT_CHANNELS, outs as u8);
        c.bus.write32(MIXER + SMV, VOICES);
        for i in 0..0x60 * 8 / 4 {
            c.bus.write32(VOICES + 4 * i, r.next_u32());
        }
        for i in 0..6 {
            c.bus
                .write32(MIXER + MIXBUF + 4 * i, BUS_BUFFERS + 0x2000 * i);
        }
        c.bus.write32(MIXER + TEMPBUF, SCRATCH);
        c.bus.write32(MIXER + TEMPBUF + 4, BLOCK);
        for i in 0..0x400 {
            c.bus.write32(BLOCK + 4 * i, r.f32(1.0));
        }
    }

    /// A gain: zero, a random level, or a level from the edge cases.
    fn gain(r: &mut Rng) -> u32 {
        match r.next_u32() % 4 {
            0 => 0,
            1 => r.edge_f32(),
            _ => r.f32(1.0),
        }
    }

    // -- 0x3c8560 SND_EeVoiceSetVolume -------------------------------------------------------------

    /// Voices 0..7, channels 0..5, levels from the edge cases.
    #[test]
    fn snd_ee_voice_set_volume_matches() {
        run(a_voice_set_volume, 0x003c_8560, 100, &|c, r, seed| {
            mixer(c, r, 8, 0);
            c.g[A0][0] = sx(seed % 8);
            c.g[A1][0] = sx(seed / 8 % 6);
            c.f[12] = r.edge_f32();
        });
    }

    // -- 0x3c8598 SND_EeVoiceSetAuxSend ------------------------------------------------------------

    /// Sends 0..3 of voices 0..7.
    #[test]
    fn snd_ee_voice_set_aux_send_matches() {
        run(a_voice_set_aux_send, 0x003c_8598, 100, &|c, r, seed| {
            mixer(c, r, 8, 0);
            c.g[A0][0] = sx(seed % 8);
            c.g[A1][0] = sx(seed / 8 % 4);
            c.f[12] = r.edge_f32();
        });
    }

    // -- 0x3c83a0 SND_EeVoiceActivate --------------------------------------------------------------

    /// 0..6 outputs, voices 0..7 with random wanted gains.
    #[test]
    fn snd_ee_voice_activate_matches() {
        run(a_voice_activate, 0x003c_83a0, 100, &|c, r, seed| {
            mixer(c, r, 8, seed / 8 % 7);
            c.g[A0][0] = sx(seed % 8);
        });
    }

    // -- 0x3c8468 SND_EeVoiceStop ------------------------------------------------------------------

    /// Voices 0..7 with random levels and last sample, 0..5 outputs, 1..4 nodes whose release
    /// function is a fake or none; `SND_MemFree` is a fake.
    #[test]
    fn snd_ee_voice_stop_matches() {
        run(a_voice_stop, 0x003c_8468, 200, &|c, r, seed| {
            mixer(c, r, 8, seed / 8 % 6);
            let voice = seed % 8;
            let v = VOICES + VOICE_SIZE * voice;
            for i in 0..0x18 {
                c.bus.write32(v + 4 * i, r.f32(2.0));
            }
            for i in 0..8 {
                c.bus.write32(MIXER + STOPPED_DRY + 4 * i, r.f32(4.0));
            }
            c.bus.write32(MIXER + STOPPED_WET, r.f32(4.0));
            let n = 1 + r.next_u32() % 4;
            for k in 0..n {
                let node = NODES + 0x20 * k;
                let restore = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    fake_target(k)
                };
                c.bus.write32(node + N_RESTORE, restore);
                c.bus
                    .write32(node + N_NEXT, if k + 1 == n { 0 } else { node + 0x20 });
            }
            c.bus.write32(v + V_FILTER_HEAD, NODES);
            c.g[A0][0] = sx(voice);
        });
    }

    // -- 0x3c8430 SND_EeVoiceFinish ----------------------------------------------------------------

    /// The voice is stopped (`SND_EeVoiceStop` a fake), then reported through the hook.
    #[test]
    fn snd_ee_voice_finish_matches() {
        run(a_voice_finish, 0x003c_8430, 60, &|c, _r, seed| {
            c.bus.write32(MIXER + CHAN_OVER_CALLBACK, fake_target(2));
            c.g[A0][0] = sx(seed % 8);
        });
    }

    // -- 0x3c8158 SND_EeVoiceStart -----------------------------------------------------------------

    /// Every sample format (and an unknown one: the table is read one row early), play types
    /// 0, 1 (with the 10th argument below 1 or not), 2 and 5, with and without a decoder start
    /// function and with and without stretch data. The start function is a fake that answers
    /// through the parameter block; the block is kept and compared.
    #[test]
    fn snd_ee_voice_start_matches() {
        const CH: [u32; 4] = [0, 1, 2, 5];
        const F: [u32; 4] = [0, 1, 5, 0xffff_fffd];
        const FMT: [u32; 7] = [8, 0xa, 4, 0x16, 0x10, 0x17, 3];
        run(a_voice_start_v0, 0x003c_8158, 224, &|c, r, seed| {
            mixer(c, r, 8, 0);
            for row in 0..6 {
                for col in 0..3 {
                    let slot = row * 12 + col * 4;
                    let f = if r.next_u32() % 5 == 0 { 0 } else { START };
                    c.bus.write32(MIXER + 0x18 + slot, f);
                    c.bus
                        .write32(MIXER + 0x60 + slot, 0x40 + r.next_u32() % 0x400);
                }
            }
            for off in [0xc, 0x10, 0x14] {
                c.bus.write32(MIXER + off, 0);
            }
            c.bus.write32(START_RESULT, r.next_u32());
            c.bus.write8(RESAMPLE_MODE, r.next_u32() as u8);
            let strm = if seed / 112 % 2 == 0 {
                0
            } else {
                DATA + 0x20_5000
            };
            c.g[A0][0] = sx(seed % 8);
            c.g[A1][0] = sx(FMT[(seed % 7) as usize]);
            c.g[A2][0] = sx(CH[(seed / 7 % 4) as usize]);
            c.g[A3][0] = sx(r.next_u32());
            c.g[T0][0] = sx(r.next_u32());
            c.g[T1][0] = sx(strm);
            c.g[T2][0] = sx(r.next_u32());
            c.g[T3][0] = sx(r.next_u32());
            // The stack arguments: 9th, 10th, 13th and 14th.
            c.bus.write32(STACK, r.next_u32());
            c.bus.write32(STACK + 8, F[(seed / 28 % 4) as usize]);
            c.bus.write32(STACK + 0x20, r.next_u32());
            c.bus.write32(STACK + 0x28, r.next_u32());
        });
    }

    store_v0!(a_voice_start_v0, a_voice_start);

    // -- 0x3c8a88 SND_EeVoiceSetPitch --------------------------------------------------------------

    /// Pitches below, at and above 0x20000 (and negative); a voice with a resampler or without
    /// (created: `SND_MemAlloc` is a fake); both sides of the rate code.
    #[test]
    fn snd_ee_voice_set_pitch_matches() {
        run(a_voice_set_pitch, 0x003c_8a88, 300, &|c, r, seed| {
            mixer(c, r, 8, 0);
            let voice = seed % 8;
            let v = VOICES + VOICE_SIZE * voice;
            c.bus
                .write32(v + V_RESAMPLER, if seed % 3 == 0 { NODES } else { 0 });
            c.bus
                .write8(MIXER + RESAMPLE_QUALITY, (r.next_u32() % 100) as u8);
            c.bus.write8(RESAMPLE_MODE, (r.next_u32() % 3) as u8);
            c.g[A0][0] = sx(voice);
            c.g[A1][0] = match seed % 5 {
                0 => 0x2_0000,
                1 => 0x2_0001 + (r.next_u32() % 0x1_0000) as u64,
                2 => sx(0u32.wrapping_sub(r.next_u32() % 0x100)),
                _ => (r.next_u32() % 0x2_0000) as u64,
            };
        });
    }

    // -- 0x3c8b40 SND_EeVoiceSetTimeStretch --------------------------------------------------------

    /// Voices 0..7 with and without a stretch node.
    #[test]
    fn snd_ee_voice_set_time_stretch_matches() {
        run(a_voice_set_time_stretch, 0x003c_8b40, 100, &|c, r, seed| {
            mixer(c, r, 8, 0);
            let voice = seed % 8;
            let node = if seed % 3 == 0 { 0 } else { NODES };
            c.bus.write32(VOICES + VOICE_SIZE * voice + V_PTSS, node);
            c.g[A0][0] = sx(voice);
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    // -- 0x3c8b80 SND_EeVoiceSetDistortion ---------------------------------------------------------

    /// Amounts above 0 (the clip node created and linked, or present) and 0 or less (removed and
    /// freed, or absent).
    #[test]
    fn snd_ee_voice_set_distortion_matches() {
        run(a_voice_set_distortion, 0x003c_8b80, 200, &|c, r, seed| {
            mixer(c, r, 8, 0);
            let voice = seed % 8;
            let v = VOICES + VOICE_SIZE * voice;
            c.bus
                .write32(v + V_CLIP, if seed / 8 % 2 == 0 { 0 } else { NODES });
            c.g[A0][0] = sx(voice);
            c.g[A1][0] = match seed / 16 % 3 {
                0 => 0,
                1 => sx(0u32.wrapping_sub(1 + r.next_u32() % 100)),
                _ => sx(1 + r.next_u32() % 0x8000),
            };
        });
    }

    // -- 0x3c8c30 SND_EeVoiceSetHighpass -----------------------------------------------------------

    /// Cutoffs above 0 (the node created or present; the parameter pair is kept and compared)
    /// and 0 or less (removed or absent).
    #[test]
    fn snd_ee_voice_set_highpass_matches() {
        run(a_voice_set_highpass, 0x003c_8c30, 200, &|c, r, seed| {
            mixer(c, r, 8, 0);
            let voice = seed % 8;
            let v = VOICES + VOICE_SIZE * voice;
            c.bus
                .write32(v + V_HIGHPASS, if seed / 8 % 2 == 0 { 0 } else { NODES });
            c.bus.write16(SND_STATE + S_RATE, r.next_u32() as u16);
            c.g[A0][0] = sx(voice);
            c.g[A1][0] = match seed / 16 % 3 {
                0 => 0,
                1 => sx(0u32.wrapping_sub(1 + r.next_u32() % 100)),
                _ => sx(1 + r.next_u32() % 0x4000),
            };
        });
    }

    // -- 0x3c8d00 SND_EeVoiceSetLowpass ------------------------------------------------------------

    /// Cutoffs below 1.0 (positive and negative, so both rounding signs) with the node created or
    /// present (the parameter triple is kept and compared); cutoffs of 1.0 or more with a node to
    /// remove or none.
    #[test]
    fn snd_ee_voice_set_lowpass_matches() {
        run(a_voice_set_lowpass, 0x003c_8d00, 300, &|c, r, seed| {
            mixer(c, r, 8, 0);
            let voice = seed % 8;
            let v = VOICES + VOICE_SIZE * voice;
            c.bus
                .write32(v + V_LOWPASS, if seed / 8 % 2 == 0 { 0 } else { NODES });
            c.bus.write16(SND_STATE + S_RATE, r.next_u32() as u16);
            c.g[A0][0] = sx(voice);
            c.f[12] = match seed / 16 % 4 {
                0 => r.f32(1.0),
                1 => 0x3f80_0000,
                2 => r.edge_f32(),
                _ => 0x3f80_0000 + r.next_u32() % 0x0100_0000,
            };
        });
    }

    // -- 0x3ce0e0 SND_EeVoiceGetMasterChannel / 0x3ce118 SND_EeVoiceGetSubIndex -------------------

    store_v0!(a_get_master_v0, a_voice_get_master_channel);
    store_v0!(a_get_sub_index_v0, a_voice_get_sub_index);

    /// The channel array: 24 records of random halfwords; the voice's channel (`voice + the two
    /// bases`) gets no master, or one whose sub-voice list holds the channel at slot `k` (0..4)
    /// or not at all.
    fn channel_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write8(SND_STATE + S_VOICE_BASE, (seed / 5 % 3) as u8);
        c.bus
            .write8(SND_STATE + S_EE_VOICE_BASE, (seed / 15 % 3) as u8);
        c.bus.write32(SND_STATE + S_CHANNELS, CHANNELS);
        for i in 0..24 * CHANNEL_SIZE / 4 {
            c.bus.write32(CHANNELS + 4 * i, r.next_u32());
        }
        let voice = seed % 5;
        let index = voice + seed / 5 % 3 + seed / 15 % 3;
        let master = 9 + seed % 4;
        let at = CHANNELS + CHANNEL_SIZE * index;
        let m = if r.next_u32() % 3 == 0 {
            0xffff
        } else {
            master
        };
        c.bus.write16(at + CH_MASTER, m as u16);
        let slot = r.next_u32() % 7;
        if slot < 5 {
            c.bus.write16(
                CHANNELS + CHANNEL_SIZE * master + CH_SUBVOICES + 2 * slot,
                index as u16,
            );
        }
        c.g[A0][0] = sx(voice);
    }

    #[test]
    fn snd_ee_voice_get_master_channel_matches() {
        run(a_get_master_v0, 0x003c_e0e0, 300, &|c, r, seed| {
            channel_fixture(c, r, seed)
        });
    }

    #[test]
    fn snd_ee_voice_get_sub_index_matches() {
        run(a_get_sub_index_v0, 0x003c_e118, 300, &|c, r, seed| {
            channel_fixture(c, r, seed)
        });
    }

    // -- 0x3c8128 SND_EeMixerInitMixFunc / 0x3c8148 SND_EeMixerSetMode -----------------------------

    #[test]
    fn snd_ee_mixer_init_mix_func_matches() {
        run(a_mixer_init_mix_func, 0x003c_8128, 4, &|_c, _r, _seed| {});
    }

    #[test]
    fn snd_ee_mixer_set_mode_matches() {
        run(a_mixer_set_mode, 0x003c_8148, 40, &|c, r, _seed| {
            c.g[A0][0] = sx(r.next_u32());
        });
    }

    // -- 0x3c7d00 SND_EeMixerInit ------------------------------------------------------------------

    /// Configurations of 0..3 inputs and outputs; a pool with no room, room for one or both
    /// scratch buffers, or for everything (at addresses that need aligning), the rest from the
    /// fake `SND_MemAlloc`.
    #[test]
    fn snd_ee_mixer_init_matches() {
        const POOL: [u32; 5] = [
            0,
            0x2058,
            0x2058 * 2 + 0x840,
            0x2058 * 2 + 0x840 * 4,
            0x1_0000,
        ];
        run(a_mixer_init, 0x003c_7d00, 200, &|c, r, seed| {
            let cfg = BASE + 0x200;
            for i in 0..3 {
                c.bus.write32(cfg + 4 * i, r.next_u32());
            }
            c.bus.write8(cfg + 4, (seed / 5 % 4) as u8);
            c.bus.write8(cfg + 5, (seed / 20 % 4) as u8);
            c.bus
                .write32(SND_STATE + S_POOL_ADDR, BASE + 0x1_0000 + 4 * (seed % 7));
            c.bus
                .write32(SND_STATE + S_POOL_SIZE, POOL[(seed % 5) as usize]);
            // Whatever the mixer held (a random flag byte, voices).
            for i in 0..0x1e8 / 4 {
                c.bus.write32(MIXER + 4 * i, r.next_u32());
            }
            c.g[A0][0] = sx(cfg);
        });
    }

    // -- 0x3c7ab0 SND_EeVoiceMixRamp ---------------------------------------------------------------

    store_v0!(a_mix_ramp_v0, a_voice_mix_ramp);

    /// The source renders a positive count (ramping every send, equal levels at zero and not),
    /// zero or a negative count (the levels jump); 0..3 outputs, the effect bus on and off.
    #[test]
    fn snd_ee_voice_mix_ramp_matches() {
        run(a_mix_ramp_v0, 0x003c_7ab0, 300, &|c, r, seed| {
            mixer(c, r, 8, seed / 3 % 4);
            c.bus.write8(MIXER + WET_ACTIVE, (seed / 12 % 2) as u8);
            c.bus.write32(MIXER + MIX, fake_target(3));
            let voice = VOICES + VOICE_SIZE * (seed % 8);
            c.bus.write32(voice + V_FILTER_HEAD, NODES);
            c.bus.write32(NODES, fake_target(1));
            answer(
                c,
                1,
                match seed % 3 {
                    0 => 7,
                    1 => 0xffff_fffe,
                    _ => 0xffff_ffff,
                },
            );
            // Current and wanted levels: equal (zero or not) or different.
            for (cur, want) in std::iter::once((V_WET_PREV, V_WET_GAIN))
                .chain((0..6).map(|i| (V_DRY_PREV + 4 * i, V_DRY_GAIN + 4 * i)))
            {
                let w = gain(r);
                let cu = match r.next_u32() % 3 {
                    0 => w,
                    1 => 0,
                    _ => gain(r),
                };
                c.bus.write32(voice + cur, cu);
                c.bus.write32(voice + want, w);
            }
            c.g[A0][0] = sx(voice);
        });
    }

    // -- 0x3c85d0 SND_EeMixBlock -------------------------------------------------------------------

    /// 0..3 outputs (with and without an effect node), the effect bus on or off with a leftover
    /// or none, 0..3 voices (playing, set up or idle; gains changed or not) whose sources render
    /// a positive count, zero or a negative one (the voice is finished), a ramp result that
    /// leaves nothing to render, sends zero or not, the post-mix hook set or not.
    #[test]
    fn snd_ee_mix_block_matches() {
        run(a_mix_block, 0x003c_85d0, 400, &|c, r, seed| {
            let outs = r.next_u32() % 4;
            let inputs = r.next_u32() % 4;
            mixer(c, r, inputs, outs);
            c.bus.write8(MIXER + WET_ACTIVE, (r.next_u32() % 2) as u8);
            c.bus.write32(MIXER + MIX, fake_target(3));
            c.bus.write32(MIXER + CHAN_OVER_CALLBACK, fake_target(30));
            c.bus.write32(
                MIXER + POST_MIX,
                if r.next_u32() % 2 == 0 {
                    0
                } else {
                    fake_target(4)
                },
            );
            c.bus.write32(MIXER + STOPPED_WET, gain(r));
            for i in 0..6 {
                c.bus.write32(MIXER + STOPPED_DRY + 4 * i, gain(r));
                // The bus's effect node and output stage.
                let bus = MIXER + MIXBUF + 4 * i;
                let fx = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    NODES + 0x800 + 0x40 * i
                };
                c.bus.write32(bus + BUS_FX, fx);
                c.bus.write32(NODES + 0x800 + 0x40 * i, fake_target(8 + i));
                c.bus.write32(bus + BUS_OUT, NODES + 0xc00 + 0x40 * i);
                c.bus.write32(NODES + 0xc00 + 0x40 * i, fake_target(16 + i));
                c.bus.write32(OUTS + 4 * i, BASE + 0x10000 + 0x1000 * i);
            }
            for j in 0..4 {
                let voice = VOICES + VOICE_SIZE * j;
                let status = [2u8, 2, 1, 0][(r.next_u32() % 4) as usize];
                c.bus.write8(voice + V_STATUS, status);
                c.bus
                    .write8(voice + V_GAIN_CHANGED, (r.next_u32() % 2) as u8);
                c.bus.write32(voice + V_FILTER_HEAD, NODES + 0x40 * j);
                c.bus.write32(NODES + 0x40 * j, fake_target(20 + j));
                for i in 0..6 {
                    c.bus.write32(voice + V_DRY_GAIN + 4 * i, gain(r));
                }
                c.bus.write32(voice + V_WET_GAIN, gain(r));
                answer(
                    c,
                    20 + j,
                    match r.next_u32() % 4 {
                        0 => 0xffff_fffe,
                        1 => 0xffff_ffff,
                        _ => 1 + r.next_u32() % 0x40,
                    },
                );
            }
            c.bus.write32(
                RAMP_RESULT,
                match seed % 3 {
                    0 => 0x10,
                    1 => 0x8,
                    _ => 0,
                },
            );
            let count = [0x10u32, 0x40, 0x200][(seed / 3 % 3) as usize];
            c.g[A0][0] = sx(OUTS);
            c.g[A1][0] = sx(count);
        });
    }

    // -- 0x3c8968 SND_EeMix ------------------------------------------------------------------------

    /// Lengths from nothing (and negative) to several blocks (the 513 edge, exact multiples),
    /// 0..3 outputs; the pointer array each block gets is kept and compared.
    #[test]
    fn snd_ee_mix_matches() {
        const LENS: [i32; 9] = [0, -5, 1, 0x1ff, 0x200, 0x201, 0x400, 0x600, 0x7ff];
        run(a_mix, 0x003c_8968, 90, &|c, r, seed| {
            mixer(c, r, 0, seed / 9 % 4);
            c.bus
                .write16(MIXER + OUTPUT_FRAME_INCR, r.next_u32() as u16);
            for i in 0..6 {
                c.bus.write32(OUTS + 4 * i, r.next_u32());
            }
            c.g[A0][0] = sx(OUTS);
            c.g[A1][0] = sx(LENS[(seed % 9) as usize] as u32);
        });
    }

    // -- 0x3c19a8 SND_EeThread ---------------------------------------------------------------------

    fn typed_thread_pass(c: &mut Cpu) {
        let _ = ee_thread_pass(c);
        c.pc = END_OF_PASS;
    }

    /// Let [`ee_thread_pass`] mix on `c`, with every function it calls a fake.
    pub(crate) fn fake_mixing_pass(c: &mut Cpu) {
        install();
        c.hooks.miss = miss_hook;
        c.bus.write32(GATE, MAGIC);
        c.bus.write8(SND_SYNC + Y_MIX_FLAG, 1);
        c.bus.write32(PRE_MIX_HOOK, fake_target(1));
        c.bus.write32(LAST_HOOK, fake_target(2));
        c.bus.write32(SND_SYNC + Y_SWAP_A, BASE + 0x300);
        c.bus.write32(SND_SYNC + Y_SWAP_B, BASE + 0x310);
    }

    /// Idle passes (mix flag clear) and whole passes with the optional hooks, the scratchpad DMA
    /// branch, a missed frame (negative service flag), the output hook / plain copy / neither.
    #[test]
    fn snd_ee_thread_pass_matches() {
        run(typed_thread_pass, 0x003c_19a8, 300, &|c, r, seed| {
            let idle = seed % 5 == 0;
            let optional = |r: &mut Rng, k: u32| {
                if r.next_u32() % 2 == 0 {
                    0
                } else {
                    fake_target(k)
                }
            };
            c.cop0[12] = r.next_u32();
            c.bus.write8(
                SND_SYNC + Y_MIX_FLAG,
                if idle { 0 } else { 1 + r.next_u32() as u8 % 3 },
            );
            c.bus.write32(PRE_MIX_HOOK, fake_target(1));
            c.bus.write32(LAST_HOOK, fake_target(2));
            c.bus.write32(SND_STATE + S_HOOK_A, optional(r, 3));
            c.bus.write32(SND_STATE + S_HOOK_B, optional(r, 4));
            c.bus.write32(OUTPUT_HOOK, fake_target(5));
            c.bus.write32(SND_SYNC + Y_SERVICE_FLAG, r.next_u32());
            c.bus.write32(SND_STATE + S_TICKS, r.next_u32());
            c.bus.write32(SND_STATE + S_TAG_WORD, r.next_u32());
            let spr = if seed % 6 == 0 {
                1 + r.next_u32() as u16 % 0x100
            } else {
                0
            };
            c.bus.write16(SND_SYNC + Y_SPR_FLAG, spr);
            c.bus.write16(SND_SYNC + Y_BLOCK_SIZE, r.next_u32() as u16);
            for off in [
                Y_MIX_OUTS,
                Y_COPY_DST,
                Y_OUT_HOOK_ARG,
                Y_OUT_HOOK_SIZE,
                Y_OUT_HOOK_BUF,
            ] {
                c.bus.write32(SND_SYNC + off, r.next_u32());
            }
            c.bus.write8(SND_STATE + S_OUTPUT_MODE, r.next_u32() as u8);
            c.bus
                .write8(SND_STATE + S_SPEAKERS, (r.next_u32() % 3) as u8);
            c.bus.write32(SND_SYNC + Y_SWAP_A, BASE + 0x300);
            c.bus.write32(SND_SYNC + Y_SWAP_B, BASE + 0x310);
            // Keep the mixer's bus count (read by the capture of `SND_EeMix`'s array) small.
            c.bus.write8(MIXER + OUT_CHANNELS, 2);
        });
    }

    // -- List 2: the effect bus, the mixer's shutdown, the voices' DSP chain --------------------------

    /// Fixture data of list 2 (clear of the fakes' answers and of the fixtures above).
    const FX_BASE: u32 = DATA + 0x28_0000;

    /// Gated fakes of the effect graph's node functions and the effect entries: a setter that
    /// reads a parameter block through its second argument keeps `words` of it (as `callee` does
    /// for the filters of the voices).
    macro_rules! slots_fx {
        ($($name:ident $addr:literal $words:literal $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    keep_words(c, $words);
                    callee(c, $addr);
                }
            )*
            fn install_fx() {
                $(
                    fakes::hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::s14::$slot)),
                        $name);
                )*
            }
        };
    }

    /// Keep the first `words` words `a1` points to (the capture `callee` makes).
    fn keep_words(c: &mut Cpu, words: u32) {
        if words == 0 {
            return;
        }
        let p = c.g[A1][0] as u32;
        let n = c.bus.read32(CAPTURE_N);
        c.bus.write32(CAPTURE_N, n.wrapping_add(1));
        for i in 0..words {
            let w = c.bus.read32(p.wrapping_add(4 * i));
            c.bus.write32(CAPTURE + 0x30 * (n % 32) + 4 * i, w);
        }
    }

    slots_fx! {
        fx_disable_slot 0x003c_c848 0 OVERRIDE_003CC848 f_003cc848__generated;
        fx_free_slot 0x003c_bec8 0 OVERRIDE_003CBEC8 f_003cbec8__generated;
        fx_build_slot 0x003c_c070 0 OVERRIDE_003CC070 f_003cc070__generated;
        fx_source_slot 0x003c_f798 0 OVERRIDE_003CF798 f_003cf798__generated;
        fx_pass_slot 0x003c_f7b0 0 OVERRIDE_003CF7B0 f_003cf7b0__generated;
        fx_firlp_init_slot 0x003c_ee88 0 OVERRIDE_003CEE88 f_003cee88__generated;
        fx_firlp_cut_slot 0x003c_eed0 2 OVERRIDE_003CEED0 f_003ceed0__generated;
        fx_bp_init_slot 0x003c_efb0 0 OVERRIDE_003CEFB0 f_003cefb0__generated;
        fx_bp_range_slot 0x003c_eff8 3 OVERRIDE_003CEFF8 f_003ceff8__generated;
        fx_reson_init_slot 0x003c_f498 0 OVERRIDE_003CF498 f_003cf498__generated;
        fx_reson_params_slot 0x003c_f4d0 4 OVERRIDE_003CF4D0 f_003cf4d0__generated;
        fx_gain_init_slot 0x003c_f128 0 OVERRIDE_003CF128 f_003cf128__generated;
        fx_gain_set_slot 0x003c_f158 1 OVERRIDE_003CF158 f_003cf158__generated;
        fx_allpass_init_slot 0x003c_f998 0 OVERRIDE_003CF998 f_003cf998__generated;
        fx_allpass_params_slot 0x003c_f9d8 3 OVERRIDE_003CF9D8 f_003cf9d8__generated;
        fx_sum_init_slot 0x003c_f2c0 0 OVERRIDE_003CF2C0 f_003cf2c0__generated;
        fx_delay_init_slot 0x003c_f6f8 0 OVERRIDE_003CF6F8 f_003cf6f8__generated;
        fx_connect_slot 0x003c_90c0 0 OVERRIDE_003C90C0 f_003c90c0__generated;
    }

    /// The effect functions' map: the old bodies' `memset` of a local buffer on the stack (the
    /// typed side keeps its locals in Rust, and the parameter block it lays out itself) is not
    /// compared; the rest as `kernel_map`.
    fn fx_map(c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        let stacky = |v: u64| (STACK.wrapping_sub(0x4000)..STACK).contains(&(v as u32));
        if rec[0] as u32 == MEMSET && stacky(rec[1]) {
            return fakes::Map::Drop(rec[1]);
        }
        kernel_map(c, rec)
    }

    /// As `run`, with the effect fakes installed and `fx_map`.
    fn run_fx(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        install();
        install_fx();
        boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5dee_0000 ^ entry as u64, 0);
                c.pc = entry;
                c.hooks.miss = miss_hook;
                c.bus.write32(GATE, MAGIC);
                fix(c, &mut r, seed);
            },
            fx_map,
            &[],
        );
    }

    fn put_be(c: &mut Cpu, at: u32, v: u32, bytes: u32) {
        for k in 0..bytes {
            c.bus.write8(at + k, (v >> (8 * (bytes - 1 - k))) as u8);
        }
    }

    // -- 0x3cbb78 SND_EeMixScaledVu0 ---------------------------------------------------------------

    /// One to four passes of 16 words with zero, edge-case and random sources, destinations and
    /// scale; every fifth seed's destination overlaps its source (a pass reads before it writes).
    #[test]
    fn snd_ee_mix_scaled_vu0_matches() {
        run(a_mix_scaled, 0x003c_bb78, 120, &|c, r, seed| {
            let passes = 1 + seed % 4;
            let src = FX_BASE + 0x1000;
            let dst = if seed % 5 == 0 {
                src + 0x20
            } else {
                FX_BASE + 0x3000
            };
            for i in 0..passes * 16 + 16 {
                c.bus.write32(src + 4 * i, gain(r));
                c.bus.write32(FX_BASE + 0x3000 + 4 * i, gain(r));
            }
            c.g[A0][0] = sx(passes * 16);
            c.g[A1][0] = sx(src);
            c.g[A2][0] = sx(dst);
            c.f[12] = gain(r);
        });
    }

    thread_local! {
        static HALTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn count_halt(_: &mut Cpu, _: u32, _: &str) {
        HALTS.with(|h| h.set(h.get() + 1));
    }

    /// Word counts the old loop never finishes: one halt, nothing written.
    #[test]
    fn snd_ee_mix_scaled_vu0_halts_on_partial_pass() {
        let one = 1.0f32.to_bits();
        for words in [0, 8, 17] {
            let mut c = crate::difftest::fresh();
            c.hooks.fatal = count_halt;
            let (src, dst) = (FX_BASE + 0x1000, FX_BASE + 0x3000);
            for i in 0..32 {
                c.bus.write32(src + 4 * i, one);
                c.bus.write32(dst + 4 * i, one);
            }
            HALTS.with(|h| h.set(0));
            mix_scaled(&mut c, words, src, dst, one);
            assert_eq!(HALTS.with(|h| h.get()), 1, "{words} words");
            for i in 0..32 {
                assert_eq!(c.bus.read32(dst + 4 * i), one, "{words} words, word {i}");
            }
        }
    }

    // -- 0x3c7aa8 SND_EeMixerShutdownStub ----------------------------------------------------------

    #[test]
    fn snd_ee_mixer_shutdown_stub_matches() {
        run(a_mixer_shutdown_stub, 0x003c_7aa8, 4, &|c, _r, _seed| {
            c.f[12] = 0x4000_0000;
        });
    }

    // -- 0x3cbc00 SND_EeSetOutputBuffer ------------------------------------------------------------

    #[test]
    fn snd_ee_set_output_buffer_matches() {
        run(a_set_output_buffer, 0x003c_bc00, 30, &|c, r, _seed| {
            c.bus.write32(MIXER + WET_BUS, r.next_u32());
            c.g[A0][0] = sx(r.next_u32());
        });
    }

    // -- 0x3cbc20 SND_EeFxLookupParam --------------------------------------------------------------

    store_v0!(a_lookup_v0, a_fx_lookup_param);

    /// Layout and output counts 0..7 and codes 0..15 over a table of random bytes.
    #[test]
    fn snd_ee_fx_lookup_param_matches() {
        run(a_lookup_v0, 0x003c_bc20, 200, &|c, r, seed| {
            for i in 0..0x200 {
                c.bus.write8(FX_PARAMS - 0x100 + i, r.next_u32() as u8);
            }
            c.g[A0][0] = sx(seed % 8);
            c.g[A1][0] = sx(seed / 8 % 8);
            c.g[A2][0] = sx(r.next_u32() % 16);
        });
    }

    // -- 0x3cc848 SND_EeFxDisable ------------------------------------------------------------------

    #[test]
    fn snd_ee_fx_disable_matches() {
        run_fx(a_fx_disable, 0x003c_c848, 20, &|c, r, _seed| {
            c.bus.write32(MIXER + POST_MIX, r.next_u32());
            c.bus.write8(MIXER + WET_ACTIVE, r.next_u32() as u8);
        });
    }

    // -- 0x3cbec8 SND_EeFxFree ---------------------------------------------------------------------

    /// Not loaded (every seventh), no entries, one to four entries with and without a release
    /// callback and with empty entries, the output-slot table present or not, the node table
    /// present or not.
    #[test]
    fn snd_ee_fx_free_matches() {
        run_fx(a_fx_free, 0x003c_bec8, 300, &|c, r, seed| {
            let count = seed % 5;
            let index = 1 + seed / 5 % 3;
            c.bus.write32(FX_LOADED, if seed % 7 == 0 { 0 } else { 1 });
            c.bus.write32(FX_DESC_PTR, FX_DESC);
            c.bus.write32(FX_INDEX, index);
            put_be(c, FX_DESC + 4 + 4 * index, count, 4);
            let table = FX_BASE + 0x100;
            let objs = FX_BASE + 0x400;
            c.bus.write32(
                FX_ENTRIES,
                if count == 0 && seed % 2 == 0 {
                    0
                } else {
                    table
                },
            );
            for i in 0..count {
                let obj = objs + 0x40 * i;
                c.bus
                    .write32(table + 4 * i, if r.next_u32() % 4 == 0 { 0 } else { obj });
                let release = if r.next_u32() % 2 == 0 {
                    fake_target(1 + i)
                } else {
                    0
                };
                c.bus.write32(obj + 4, release);
            }
            let slots = FX_BASE + 0x800;
            c.bus
                .write32(FX_SLOTS, if seed % 3 == 2 { 0 } else { slots });
            for k in 0..6 {
                let v = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    r.next_u32()
                };
                c.bus.write32(slots + 4 * k, v);
            }
            for at in [FX_REC_CURSOR, FX_LINK_CURSOR, FX_LINK_COPY, FX_REC_COPY] {
                c.bus.write32(at, r.next_u32());
            }
        });
    }

    // -- 0x3cbc58 SND_EeFxProcess ------------------------------------------------------------------

    /// The send destination set (copy and clear) and not; the idle counter below, at and past 3000
    /// (including wrapped to negative); a layout with and without nodes; zero to six outputs; slots
    /// with and without a node; routes of -1 and of outputs, so outputs are marked done by others.
    #[test]
    fn snd_ee_fx_process_matches() {
        run_fx(a_fx_process, 0x003c_bc58, 900, &|c, r, seed| {
            // The old body's `done` flags live on its stack, cleared by a `memset` the map
            // drops: start them cleared.
            for k in 0..6 {
                c.bus.write32(STACK - 0xd0 + 4 * k, 0);
            }
            let outs = seed % 7;
            c.bus.write8(MIXER + OUT_CHANNELS, outs as u8);
            c.bus.write32(
                MIXER + WET_BUS,
                if seed % 6 == 0 { FX_BASE + 0x9000 } else { 0 },
            );
            c.bus.write32(MIXER + TEMPBUF, SCRATCH);
            c.bus.write32(MIXER + TEMPBUF + 4, BLOCK);
            c.bus.write32(MIXER + MIX, fake_target(7));
            for i in 0..6 {
                c.bus
                    .write32(MIXER + MIXBUF + 4 * i, BUS_BUFFERS + 0x2000 * i);
            }
            let counter = [0, 2998, 2999, 3000, 0x7fff_ffff, 0xffff_fff0][(seed / 6 % 6) as usize];
            c.bus.write32(FX_SEND_FLAG, counter);
            let layout = 1 + seed / 36 % 6;
            c.bus.write32(FX_CHANNELS, layout);
            c.bus.write32(FX_DESC_PTR, FX_DESC);
            let nodes = if seed % 4 == 1 { 0 } else { 1 + seed % 3 };
            put_be(c, FX_DESC + 4 + 4 * layout, nodes, 4);
            let index = r.next_u32() % 3;
            c.bus.write32(FX_COUNT, index);
            let table = FX_BASE + 0x100;
            c.bus.write32(FX_ENTRIES, table);
            for k in 0..3 {
                c.bus.write32(table + 4 * k, FX_BASE + 0x300 + 0x20 * k);
            }
            let slots = FX_BASE + 0x200;
            c.bus.write32(FX_SLOTS, slots);
            for k in 0..7 {
                let obj = FX_BASE + 0x1000 + 0x20 * k;
                c.bus
                    .write32(slots + 4 * k, if r.next_u32() % 3 == 0 { 0 } else { obj });
                c.bus.write32(obj, fake_target(8 + k));
            }
            for a in 0..0x60c {
                let v = if r.next_u32() % 3 == 0 {
                    0xff
                } else {
                    (r.next_u32() % 6) as u8
                };
                c.bus.write8(FX_ROUTES + a, v);
            }
            c.g[A0][0] = sx(1 + r.next_u32() % 0x200);
        });
    }

    // -- 0x3cc070 SND_EeFxBuild --------------------------------------------------------------------

    /// Node kinds 0..11 (every one, in rotation: 10 and 11 reach no setup), output codes zero and
    /// not, the block-delay node of a bank below and from version 11 (two slots), zero to twelve
    /// nodes and zero to four links, record sizes of 8, 12 and 16 bytes.
    #[test]
    fn snd_ee_fx_build_matches() {
        run_fx(a_fx_build, 0x003c_c070, 600, &|c, r, seed| {
            let outs = 1 + seed % 6;
            c.bus.write8(MIXER + OUT_CHANNELS, outs as u8);
            let layout = 1 + seed / 6 % 6;
            c.bus.write32(FX_CHANNELS, layout);
            let recs = FX_BASE + 0x2000;
            let links = FX_BASE + 0x6000;
            c.bus.write32(FX_REC_CURSOR, recs);
            c.bus.write32(FX_LINK_CURSOR, links);
            let count = [0u32, 1, 2, 5, 8, 12][(seed / 36 % 6) as usize];
            let nlinks = (seed / 7) % 5;
            put_be(c, FX_DESC + 8 + 4 * (layout - 1), count, 4);
            put_be(c, FX_DESC + 0x20 + 4 * (layout - 1), nlinks, 4);
            c.bus
                .write8(FX_DESC + 2, if seed % 2 == 0 { 8 } else { 12 });
            // The old body dispatches on the node kind through the jump table in the
            // executable's rodata (not loaded in the test machine): one block per kind.
            for (k, target) in [
                0x003c_c1c4u32,
                0x003c_c1dc,
                0x003c_c230,
                0x003c_c274,
                0x003c_c2b8,
                0x003c_c310,
                0x003c_c378,
                0x003c_c3b0,
                0x003c_c404,
                0x003c_c41c,
            ]
            .into_iter()
            .enumerate()
            {
                c.bus.write32(0x0049_59a0 + 4 * k as u32, target);
            }
            // (The node-size table has ten entries and ends where the record-size table
            // starts: writing more would clobber it.)
            for k in 0..10 {
                c.bus.write32(FX_NODE_SIZES + 4 * k, 0x20 + 0x10 * (k % 5));
            }
            for k in 0..16 {
                c.bus.write32(FX_RECORD_SIZES + 4 * k, 8 + 4 * (k % 3));
            }
            for a in 0..0x100 {
                c.bus.write8(FX_PARAMS - 0x80 + a, (r.next_u32() % 7) as u8);
            }
            let mut at = recs;
            for i in 0..count {
                let kind = (i + seed) % 12;
                c.bus.write8(at, kind as u8);
                let channel = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 0xff
                };
                c.bus.write8(at + 1, channel as u8);
                for k in 1..4 {
                    put_be(c, at + 2 * k, r.next_u32() & 0xffff, 2);
                }
                at += 8 + 4 * (kind % 3);
            }
            for i in 0..nlinks {
                let l = links + 12 * i;
                put_be(c, l, r.next_u32() % count.max(1), 4);
                put_be(c, l + 4, r.next_u32() % count.max(1), 4);
                c.bus.write8(l + 8, r.next_u32() as u8);
                c.bus.write8(l + 9, r.next_u32() as u8);
            }
            c.g[A0][0] = sx(r.next_u32() % 0x10000);
        });
    }

    // -- 0x3cc630 SND_EeFxLoad ---------------------------------------------------------------------

    /// One to six outputs; the last layout with nodes (every other seed) or trailing layouts with
    /// none to trim; zero to three nodes and links per layout walked.
    #[test]
    fn snd_ee_fx_load_matches() {
        run_fx(a_fx_load, 0x003c_c630, 400, &|c, r, seed| {
            let outs = 1 + seed % 6;
            c.bus.write8(MIXER + OUT_CHANNELS, outs as u8);
            let data = FX_BASE + 0x2000;
            for k in 0..16 {
                c.bus.write32(FX_RECORD_SIZES + 4 * k, 8 + 4 * (k % 4));
            }
            for a in 0..0x800 {
                c.bus.write8(data + a, (r.next_u32() % 16) as u8);
            }
            for k in 0..6 {
                let n = if k == 0 || r.next_u32() % 3 != 0 {
                    1 + r.next_u32() % 3
                } else {
                    0
                };
                put_be(c, FX_DESC + 8 + 4 * k, n, 4);
                put_be(c, FX_DESC + 0x20 + 4 * k, r.next_u32() % 4, 4);
            }
            if seed % 2 == 0 {
                put_be(c, FX_DESC + 8 + 4 * (outs - 1), 1 + seed % 3, 4);
            }
            c.g[A0][0] = sx(r.next_u32() % 0x10000);
            c.g[A1][0] = sx(data);
        });
    }

    // -- 0x3c8018 SND_EeMixerShutdown --------------------------------------------------------------

    /// With and without the voice array, zero to six outputs, buffer pointers that are plain,
    /// flagged (cleared without a free) and empty.
    #[test]
    fn snd_ee_mixer_shutdown_matches() {
        run(a_mixer_shutdown, 0x003c_8018, 300, &|c, r, seed| {
            c.bus.write8(MIXER + OUT_CHANNELS, (seed % 7) as u8);
            c.bus
                .write32(MIXER + SMV, if seed % 3 == 0 { 0 } else { FX_BASE + 0x100 });
            let mut slots = vec![MIXER + UNALIGNED_TEMPBUF, MIXER + UNALIGNED_TEMPBUF + 4];
            slots.extend((0..6).map(|i| MIXER + UNALIGNED_MIXBUF + 4 * i));
            for (k, slot) in slots.into_iter().enumerate() {
                let v = match r.next_u32() % 4 {
                    0 => 0,
                    1 => 0x7000_0000 | (r.next_u32() & 0x0fff_fff0),
                    _ => FX_BASE + 0x200 + 0x10 * k as u32,
                };
                c.bus.write32(slot, v);
            }
        });
    }

    // -- 0x3c8a40 SND_EeVoiceGetPosition -----------------------------------------------------------

    store_v0!(a_get_position_v0, a_voice_get_position);

    /// Voices 0..7, with and without a position callback.
    #[test]
    fn snd_ee_voice_get_position_matches() {
        run(a_get_position_v0, 0x003c_8a40, 60, &|c, r, seed| {
            mixer(c, r, 8, 0);
            let v = seed % 8;
            let voice = VOICES + VOICE_SIZE * v;
            c.bus.write32(
                voice + V_GETFRAME,
                if seed % 3 == 0 { 0 } else { fake_target(1) },
            );
            c.bus.write32(voice + V_PUPS, r.next_u32());
            c.g[A0][0] = sx(v);
        });
    }

    // -- 0x3c8e28 SND_EeVoiceAddDsp ----------------------------------------------------------------

    /// Voices 0..7 and random descriptors (state size, priority, callbacks).
    #[test]
    fn snd_ee_voice_add_dsp_matches() {
        run(a_voice_add_dsp, 0x003c_8e28, 80, &|c, r, seed| {
            mixer(c, r, 8, 0);
            let desc = FX_BASE + 0x200;
            c.bus.write32(desc, r.next_u32());
            c.bus.write32(desc + 4, 0x20 + r.next_u32() % 0x60);
            c.bus.write16(desc + 8, r.next_u32() as u16);
            c.bus.write32(desc + 0xc, fake_target(2));
            c.bus.write32(desc + 0x10, r.next_u32());
            c.bus.write32(desc + 0x14, r.next_u32());
            c.g[A0][0] = sx(seed % 8);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(desc);
        });
    }

    // -- 0x3c8ec0 SND_EeVoiceRemoveDsp -------------------------------------------------------------

    /// Chains of zero to four nodes (priorities 1..3, restore callback or none); the wanted
    /// priority at the head, in the middle, last, or absent.
    #[test]
    fn snd_ee_voice_remove_dsp_matches() {
        run(a_voice_remove_dsp, 0x003c_8ec0, 200, &|c, r, seed| {
            mixer(c, r, 8, 0);
            let v = seed % 8;
            let voice = VOICES + VOICE_SIZE * v;
            let len = seed / 8 % 5;
            let nodes = FX_BASE + 0x400;
            c.bus
                .write32(voice + V_FILTER_HEAD, if len == 0 { 0 } else { nodes });
            for k in 0..len {
                let n = nodes + 0x40 * k;
                c.bus.write16(n + N_ORDER, (1 + r.next_u32() % 3) as u16);
                c.bus
                    .write32(n + N_NEXT, if k + 1 < len { n + 0x40 } else { 0 });
                c.bus.write32(
                    n + N_RESTORE,
                    if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        fake_target(3)
                    },
                );
            }
            c.g[A0][0] = sx(v);
            c.g[A1][0] = sx(if seed % 4 == 3 {
                99
            } else {
                1 + r.next_u32() % 3
            });
        });
    }
}
