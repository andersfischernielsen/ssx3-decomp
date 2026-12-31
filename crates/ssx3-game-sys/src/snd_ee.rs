//! The EE side of the EA sound driver (`SND_Ee*`, `MIX_*` in the C++ reference): the guest entry
//! points of the software mixer and the driver thread's pass (`docs/porting/sound-native.md`).
//!
//! The mixer itself (`sndmix`, its voices, the effect-send buffer and the effect bank) is owned
//! Rust state: [`crate::snd::mixer`]. What stays here: the register adapters of the mixer's
//! entries (their addresses in [`TYPED`]), the `call_*` wrappers the rest of the sound library
//! calls them through, and [`ee_thread_pass`].
//!
//! `SND_EeThread` (0x3c19a8) was a never-ending loop around a semaphore wait; the thread is a
//! job (`game/bx/loopjobs.rs: snd_job`) that waits for a count of IOP ticks in typed machine
//! state and runs one pass per tick. The pass is [`ee_thread_pass`]; the guest entry itself
//! halts with a message (nothing can wait for it in a plain call).

use crate::abi::{arg, farg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::snd::graph;
use crate::snd::mixer::{
    self, VoiceStart, fx_build, fx_disable, fx_free, fx_load, fx_lookup_param, fx_process,
    mixer_init, mixer_init_mix_func, mixer_set_mode, mixer_shutdown, set_output_buffer,
    voice_activate, voice_add_dsp, voice_finish, voice_get_master_channel, voice_get_position,
    voice_get_sub_index, voice_remove_dsp, voice_set_aux_send, voice_set_distortion,
    voice_set_highpass, voice_set_lowpass, voice_set_pitch, voice_set_time_stretch,
    voice_set_volume, voice_start, voice_stop,
};
use crate::snd::state::snd;
use crate::snd_state::{output_channels, read_hooks, spdif_mode};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still register-level (called by address). --------------------------------

const RUN_CHANGE_CALLBACKS: u32 = 0x003b_54e0;
const MEM_COPY: u32 = 0x003c_51e8;
const RELEASE_FINISHED_VOICES: u32 = 0x003c_1298;
const SAVE_SPR_DMA: u32 = 0x003c_09b8;
const RESTORE_SPR_DMA: u32 = 0x003c_0a60;
const RUN_STREAM_CALLBACKS: u32 = 0x003c_7080;

// --- Guest data. ---------------------------------------------------------------------------------

// The driver state the thread uses (`sndgs` +0x1c0 the update tick it counts missed frames in,
// +0x328 / +0x32c the profile hooks, +0x330 the server tick it publishes as the tag word) and
// the lock hooks it calls first and last (`gMutexLockFn` 0x44c46c, `gMutexUnlockFn` 0x44c470)
// are `snd(c).driver` (`crate::snd::state`).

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
/// The tag buffer.
const TAG_BUFFER: u32 = 0x0050_c800;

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

fn rd8s(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as u8 as i8 as i32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `SND_EeMixBlock` with the guest array of plane pointers.
fn mix_block(c: &mut Cpu, outs: u32, count: u32) -> R<()> {
    mixer::mix_block_guest(c, outs, count)
}

/// `SND_EeMix` with the guest array of plane pointers.
fn mix(c: &mut Cpu, outs: u32, len: i32) -> R<()> {
    mixer::mix(c, outs, len)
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
    let pre = snd(c).driver.lock_hook;
    gcall(c, pre, NO_ARGS)?;
    let hook = snd(c).driver.profile_enter;
    if hook != 0 {
        gcall(c, hook, NO_ARGS)?;
    }
    crate::snd_handles::call_service(c, 0x5eu32)?;
    if (rd32(c, SND_SYNC + Y_SERVICE_FLAG) as i32) < 0 {
        let d = &mut snd(c).driver;
        d.update_tick = d.update_tick.wrapping_add(1);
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
    let tag = snd(c).driver.server_tick;
    let a = rd32(c, SND_SYNC + Y_SWAP_A);
    wr32(c, a, tag);
    let b = rd32(c, SND_SYNC + Y_SWAP_B);
    // (The old body loaded the tag again here: the store through `a` could have changed the
    // guest word. The field is out of the store's reach.)
    wr32(c, b, tag);
    crate::kernel::call_cache_nothing_a_424020(c)?;
    // The tag buffer's SIF DMA goes out with interrupts off.
    c.di();
    crate::sif::call_sce_sif_set_dma_a(c, TAG_BUFFER, 1)?;
    c.ei();
    let hook = snd(c).driver.profile_leave;
    if hook != 0 {
        gcall(c, hook, NO_ARGS)?;
    }
    let last = snd(c).driver.unlock_hook;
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
    adapt(c, e_voice_activate)
}

fn e_voice_activate(c: &mut Cpu, a: &Args) -> Done {
    let v = a.w(0);
    voice_activate(c, v);
    Ok(Out::VOID)
}

fn a_voice_stop(c: &mut Cpu) {
    adapt(c, e_voice_stop)
}

fn e_voice_stop(c: &mut Cpu, a: &Args) -> Done {
    let v = a.w(0);
    voice_stop(c, v)?;
    Ok(Out::VOID)
}

fn a_voice_finish(c: &mut Cpu) {
    adapt(c, e_voice_finish)
}

fn e_voice_finish(c: &mut Cpu, a: &Args) -> Done {
    let v = a.w(0);
    voice_finish(c, v)?;
    Ok(Out::VOID)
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
    adapt(c, e_voice_get_master_channel)
}

fn e_voice_get_master_channel(c: &mut Cpu, a: &Args) -> Done {
    let v = a.w(0);
    Ok(Out::word(voice_get_master_channel(c, v)))
}

fn a_voice_get_sub_index(c: &mut Cpu) {
    adapt(c, e_voice_get_sub_index)
}

fn e_voice_get_sub_index(c: &mut Cpu, a: &Args) -> Done {
    let v = a.w(0);
    Ok(Out::word(voice_get_sub_index(c, v)))
}

/// `SND_EeVoiceMixRamp` (0x3c7ab0) takes a guest voice record; the voices are native
/// ([`crate::snd::mixer::Voice`]) and only the mixer ramps them: a guest call halts.
fn a_voice_mix_ramp(c: &mut Cpu) {
    (c.hooks.fatal)(
        c,
        0x003c_7ab0,
        "SND_EeVoiceMixRamp called by address: the mixer's voices are native (snd::mixer)",
    );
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
    adapt(c, e_mixer_init)
}

fn e_mixer_init(c: &mut Cpu, a: &Args) -> Done {
    let cfg = a.w(0);
    mixer_init(c, cfg)?;
    Ok(Out::VOID)
}

fn a_mixer_init_mix_func(c: &mut Cpu) {
    adapt(c, e_mixer_init_mix_func)
}

fn e_mixer_init_mix_func(c: &mut Cpu, _: &Args) -> Done {
    mixer_init_mix_func(c);
    Ok(Out::VOID)
}

fn a_mixer_set_mode(c: &mut Cpu) {
    adapt(c, e_mixer_set_mode)
}

fn e_mixer_set_mode(c: &mut Cpu, a: &Args) -> Done {
    let q = a.w(0);
    mixer_set_mode(c, q);
    Ok(Out::VOID)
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

// --- The effect bus, the mixer's shutdown and the voices' DSP chain. ---------------------------------

/// `void SND_EeMixScaledVu0(int words, float *src, float *dst)` (0x3cbb78) called by address on
/// guest buffers: `dst[i] += src[i] * scale` over `words` floats (`scale` is `f12`; both
/// pointers rounded down to 16 bytes, as the old loads did), with [`graph::mix_scaled`].
/// `words` must be a positive multiple of 16 (the old loop never ended otherwise: it halts).
/// (The native mixer calls `graph::mix_scaled` on its own buffers.)
fn a_mix_scaled(c: &mut Cpu) {
    let (words, src, dst, scale) = (arg(c, 0), arg(c, 1), arg(c, 2), c.f[12]);
    let bytes = words << 2;
    if bytes == 0 || bytes & 0x3f != 0 {
        (c.hooks.fatal)(
            c,
            0x003c_bb78,
            "SND_EeMixScaledVu0: the word count is not a positive multiple of 16",
        );
        return;
    }
    let (s, d) = (src & !0xf, dst & !0xf);
    let src_words: Vec<FpuF32> = (0..words)
        .map(|i| FpuF32(rd32(c, s.wrapping_add(4 * i))))
        .collect();
    let mut dst_words: Vec<FpuF32> = (0..words)
        .map(|i| FpuF32(rd32(c, d.wrapping_add(4 * i))))
        .collect();
    graph::mix_scaled(&src_words, &mut dst_words, FpuF32(scale));
    for (i, v) in (0u32..).zip(&dst_words) {
        wr32(c, d.wrapping_add(4 * i), v.0);
    }
    ret(c);
}

fn a_set_output_buffer(c: &mut Cpu) {
    adapt(c, e_set_output_buffer)
}

fn e_set_output_buffer(c: &mut Cpu, a: &Args) -> Done {
    let buf = a.w(0);
    set_output_buffer(c, buf);
    Ok(Out::VOID)
}

fn a_fx_lookup_param(c: &mut Cpu) {
    let (a, b, code) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let v = fx_lookup_param(c, a, b, code);
    set_ret(c, v);
    ret(c);
}

fn a_fx_disable(c: &mut Cpu) {
    adapt(c, e_fx_disable)
}

fn e_fx_disable(c: &mut Cpu, _: &Args) -> Done {
    fx_disable(c)?;
    Ok(Out::VOID)
}

fn a_fx_free(c: &mut Cpu) {
    adapt(c, e_fx_free)
}

fn e_fx_free(c: &mut Cpu, _: &Args) -> Done {
    fx_free(c)?;
    Ok(Out::VOID)
}

fn a_fx_process(c: &mut Cpu) {
    adapt(c, e_fx_process)
}

fn e_fx_process(c: &mut Cpu, a: &Args) -> Done {
    let n = a.w(0);
    fx_process(c, n)?;
    Ok(Out::VOID)
}

fn a_fx_build(c: &mut Cpu) {
    adapt(c, e_fx_build)
}

fn e_fx_build(c: &mut Cpu, a: &Args) -> Done {
    let rate = a.w(0);
    fx_build(c, rate)?;
    Ok(Out::VOID)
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
    adapt(c, e_mixer_shutdown)
}

fn e_mixer_shutdown(c: &mut Cpu, _: &Args) -> Done {
    mixer_shutdown(c)?;
    Ok(Out::VOID)
}

fn a_voice_get_position(c: &mut Cpu) {
    adapt(c, e_voice_get_position)
}

fn e_voice_get_position(c: &mut Cpu, a: &Args) -> Done {
    let v = a.w(0);
    Ok(Out::word(voice_get_position(c, v)?))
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
    (0x003c_85d0, a_mix_block, "SND_EeMixBlock"),
    (0x003c_8968, a_mix, "SND_EeMix"),
    (0x003c_7ab0, a_voice_mix_ramp, "SND_EeVoiceMixRamp"),
    (0x003c_8560, a_voice_set_volume, "SND_EeVoiceSetVolume"),
    (0x003c_8158, a_voice_start, "SND_EeVoiceStart"),
    (0x003c_8468, a_voice_stop, "SND_EeVoiceStop"),
    (0x003c_8a88, a_voice_set_pitch, "SND_EeVoiceSetPitch"),
    (0x003c_8c30, a_voice_set_highpass, "SND_EeVoiceSetHighpass"),
    (0x003c_8d00, a_voice_set_lowpass, "SND_EeVoiceSetLowpass"),
    (0x003c_83a0, a_voice_activate, "SND_EeVoiceActivate"),
    (
        0x003c_8b80,
        a_voice_set_distortion,
        "SND_EeVoiceSetDistortion",
    ),
    (0x003c_8430, a_voice_finish, "SND_EeVoiceFinish"),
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
    (0x003c_8128, a_mixer_init_mix_func, "SND_EeMixerInitMixFunc"),
    (0x003c_8148, a_mixer_set_mode, "SND_EeMixerSetMode"),
    (0x003c_bb78, a_mix_scaled, "SND_EeMixScaledVu0"),
    (0x003c_c848, a_fx_disable, "SND_EeFxDisable"),
    (0x003c_bc00, a_set_output_buffer, "SND_EeSetOutputBuffer"),
    (0x003c_bc20, a_fx_lookup_param, "SND_EeFxLookupParam"),
    (0x003c_bc58, a_fx_process, "SND_EeFxProcess"),
    (0x003c_c070, a_fx_build, "SND_EeFxBuild"),
    (0x003c_c630, a_fx_load, "SND_EeFxLoad"),
    (0x003c_bec8, a_fx_free, "SND_EeFxFree"),
    (
        0x003c_7aa8,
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

    // -- 0x3c19a8 SND_EeThread ---------------------------------------------------------------------
}
