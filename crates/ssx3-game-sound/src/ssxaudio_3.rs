//! `src/sound/ssxAudio.cpp`: speech ducking, mix ramps, rider rating/listener selection, the
//! listener-view range queries, the callback stop and `PlayStream`, as typed native Rust
//! (cluster n20, list `list-n20-sound-ssxaudio-3`).
//!
//! Guest state stays in guest RAM at its address and layout (other areas and register-level code
//! still read it), accessed through named offsets below from the C++ reference. Calls to every
//! other function stay `gcall`-style guest calls by address (`call_args`, forwarding the full
//! arguments the old bodies leave set) so the call logs match. The two view-range loops are
//! dispatcher-shaped in the generated code (resume at a loop head after an unwind at the
//! back-edge event check); the native bodies are plain structured loops with no event check.
//! The audio system's virtual-base pointers are typed words (`ssx3_game_base::vbase`), and a
//! position a holder keeps is the typed rider's own when it points there.
//!
//! Floats: the FPU arithmetic (mul/add/sub/div, total-order compares, float/int conversions) goes
//! through [`FpuF32`] in the old instruction order; the 4D squared distance of the view queries is
//! reproduced lane by lane with [`VuF32`] (VU0 FMAC rounding: `sub`, `mul`, `adda`, `madda`,
//! `madd`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and their saves, stale
//! registers/VU0 residue, and the back-edge event checks (no thread switch in the single-loop
//! machine). Kernel services: none.

use crate::abi::{arg, arg64, c_lt_s, farg, ret, set_ret};
use crate::call::Unwound;
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, SND_PLAY_OPTS, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio,
    with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{GameCamera, Rider, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Helpers. ----------------------------------------------------------------------------------

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    Addr(a).read_fpu(c)
}

/// Call `target` with whole 64-bit words in `a0`..`a3`, `t0`..`t3` (unlisted registers zeroed),
/// returning the whole 64-bit `v0`. Guest calls stay by address so the call logs match.
fn call_args(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 8))?.v0)
}

/// The music system's `cStreamSys` of the audio system at `sys` (`cMusicSys::_vb$10cStreamSys`,
/// the typed word when it is live), as the old body's sign-extending `lw` left it.
fn music_streams(c: &mut Cpu, sys: u32) -> u64 {
    sx(audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE))
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_v0(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_v0_64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_i32(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        ret(c);
    }
}

// --- Guest functions called by address. --------------------------------------------------------

const AUDIO_GET_SPEECH_MODE: u32 = 0x0029_f088;
const AUDIO_SET_DUCK_GAIN: u32 = 0x0028_9830;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_CHAR_INT_GET_OVERALL_RATING: u32 = 0x0014_8950;
const SSX_AUDIO_SYSTEM_IS_IN_GAME: u32 = 0x0028_b1b0;
const SSX_AUDIO_SYSTEM_GET_LISTENER_COUNT: u32 = 0x0028_8ce8;
const SSX_AUDIO_SYSTEM_GET_VIEW: u32 = 0x0028_b210;
const SSX_AUDIO_SYSTEM_GET_VIEW_POS: u32 = 0x0028_8ac0;
const SSX_AUDIO_SYSTEM_IS_CLOSER_TO_SECOND_VIEW: u32 = 0x0028_8940;
const SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const BANK_MONITOR_STOP_BY_CALLBACK: u32 = 0x002a_d410;
const STREAM_ARRAY_QUEUE: u32 = 0x002a_ad78;
const SND_PLAY_PARAMS_SET_RADIUS_VANISH: u32 = 0x002a_9988;
const BANK_MONITOR_ADD_INSTANCE: u32 = 0x002a_cfe0;
const STREAM_ARRAY_GET_STREAM: u32 = 0x002a_b188;
const SOUND_REQUEST_SET_STREAM: u32 = 0x002a_bcf8;
const MEMSET: u32 = 0x0041_6210;

// --- SSXAudioSystem fields (include/sound/ssxaudio.h). -----------------------------------------

#[cfg(test)]
const AUD_STREAM_BASE: u32 = 0x118;
#[cfg(test)]
const AUD_TICK: u32 = 0x6864;
const AUD_SPEECH_LEVELS: u32 = 0x6868;
#[cfg(test)]
const AUD_LEVEL_COUNT: u32 = 0x6c50;
#[cfg(test)]
const AUD_LEVEL_RATE: u32 = 0x6c54;
#[cfg(test)]
const AUD_PLAYING: u32 = 0x6c58;
#[cfg(test)]
const AUD_STEP_STATE: u32 = 0x6c60;
#[cfg(test)]
const AUD_GAIN_STEP: u32 = 0x6c64;
#[cfg(test)]
const AUD_GAIN: u32 = 0x6c68;
#[cfg(test)]
const AUD_TARGET: u32 = 0x6c6c;
/// `gp + 0x2a74`: the speech stream (its stream rate at `+0x2c`).
const GP_SPEECH_STREAM: u32 = 0x2a74;

// Mix ramp fields (`cSSXAudio` mix state).
#[cfg(test)]
const MIX_DIRTY: u32 = 0x6410;
#[cfg(test)]
const MIX_DELTA: u32 = 0x6414;
#[cfg(test)]
const MIX_CUR: u32 = 0x63e4;
#[cfg(test)]
const MIX_TARGET_FROM_CUR: u32 = 0x5c;
#[cfg(test)]
const MIX_CHAN_SCALED: u32 = 0x62c8;
#[cfg(test)]
const MIX_MASTER: u32 = 0x6308;
const GP_MIX_WEIGHTS: u32 = 0x43c;
const MIX_CHANNELS: u32 = 11;
const MIX_OUTPUTS: u32 = 10;

// Rider fields.
const RIDER_CONTROLLER: u32 = 0x6c0;
const RLI_POS_OBJECT: u32 = 0x6c0;

/// `cRider::mPosition`, the position a rider's sounds keep a pointer to.
const RIDER_POSITION: u32 = 0x110;

const F_100: FpuF32 = FpuF32(0x42c8_0000);
const F_NEG_ONE: u32 = 0xbf80_0000;

// `cSndPlayOpts` / stream-system layout used by `PlayStream` (include/sound/bankmonitor.h).
const SND_OPTS_M_DEFAULT: u32 = 0x04;
const SND_OPTS_M_CURRENT: u32 = 0x20;
const SND_OPTS_M_POSITION: u32 = 0x24;
const SND_OPTS_M_POS_STATIC: u32 = 0x34;
const SND_OPTS_M_BASE_VOL: u32 = 0x38;
const SND_OPTS_M_VOL_CONTROL: u32 = 0x3c;
const SND_OPTS_M_CALLBACK: u32 = 0x40;
const SND_OPTS_M_PTR: u32 = 0x60;
const SND_OPTS_M_VIEWPORT: u32 = 0x64;
const SND_OPTS_M_VANISH: u32 = 0x68;
const SND_OPTS_M_RADIUS: u32 = 0x6c;
const SND_OPTS_M_DELAY: u32 = 0x70;
const SND_OPTS_M_EXTERNAL_VOL: u32 = 0x74;
const SND_OPTS_M_MAP_TO_MAX_VOL: u32 = 0x78;
const SND_OPTS_M_CLOSE_ON_END: u32 = 0x7c;
const SND_OPTS_M_TWO_PLAYER_PAN: u32 = 0x80;
const SND_OPTS_M_TWO_PLAYER_SIDE: u32 = 0x84;
const SND_OPTS_OFFSET_IN_BANK: u32 = 0x1d8;
const SND_OPTS_SIZE: u32 = 0x18;
const GP_DEFAULT_RADIUS: i32 = -0x465c;
const GP_TWO_PLAYER_FLAG: u32 = 0x0053_5c11;

// --- SSXAudioSystem_UpdateSpeechDucking (0x289688). ------------------------------------------

/// `void SSXAudioSystem_UpdateSpeechDucking(SSXAudioSystem* self)` (0x289688): duck the music
/// under speech. While a speech envelope plays, every other tick its next level is looked up
/// (`tick * rate / streamRate`; past the end the envelope stops) and turned into a target gain
/// (1 below the first threshold, else 1 or 0 by speech mode), then the gain ramps there. The
/// gain is applied with `SetDuckGain` on the tick the target is set and while ramping.
pub fn ssx_audio_system_update_speech_ducking(c: &mut Cpu, this: u64) -> R<()> {
    let t = this as u32;
    if read_audio(c, t, |a| a.valid_rms_data) != 0 {
        let tick = read_audio(c, t, |a| a.rms_frame_tick) as u32;
        let sign = tick >> 31;
        let even = (((tick.wrapping_add(sign) as i32) >> 1) as u32) << 1;
        if tick == even {
            let (level_rate, target_in) = read_audio(c, t, |a| {
                (
                    a.rms_data_frame_rate as u32,
                    FpuF32::from_f32(a.rms_final_value),
                )
            });
            with_audio(c, t, |a| {
                a.rms_step_frame = 0;
                a.rms_cur_value = target_in.to_f32();
            });
            let g = gp(c);
            let stream = rd32(c, g.wrapping_add(GP_SPEECH_STREAM));
            let level_count = read_audio(c, t, |a| a.rms_size) as i64;
            let product = tick.wrapping_mul(level_rate);
            let scaled = FpuF32::from_i32(product as i32);
            let stream_rate = rdf(c, stream.wrapping_add(0x2c));
            let quotient = scaled.div(stream_rate);
            let idx_i32 = quotient.to_i32();
            let idx_bits = idx_i32 as u32;
            let idx_wide = sx(idx_bits) as i64;
            if idx_wide >= level_count {
                with_audio(c, t, |a| {
                    a.valid_rms_data = 0;
                    a.rms_final_value = FpuF32::ONE.to_f32();
                });
            } else {
                let level_addr = t.wrapping_add(idx_bits).wrapping_add(AUD_SPEECH_LEVELS);
                let level = c.lb(level_addr) as i64;
                if level <= 0 {
                    with_audio(c, t, |a| a.rms_final_value = FpuF32::ONE.to_f32());
                } else {
                    let mode = call_args(c, AUDIO_GET_SPEECH_MODE, &[this, 0])?;
                    let (gain_last, gain_high, th0, th1, th2) = if mode == 2 {
                        (FpuF32::ZERO, FpuF32::ONE, 0i64, 0i64, 0x1ei64)
                    } else {
                        (FpuF32::ONE, FpuF32::ONE, 0x1ei64, 0x28i64, 0x32i64)
                    };
                    let target = if level < th0 {
                        FpuF32::ONE
                    } else if level < th1 {
                        gain_high
                    } else if level < th2 {
                        gain_high
                    } else {
                        gain_last
                    };
                    with_audio(c, t, |a| a.rms_final_value = target.to_f32());
                }
            }
            with_audio(c, t, |a| {
                a.rms_frame_tick = a.rms_frame_tick.wrapping_add(1);
                let target = FpuF32::from_f32(a.rms_final_value);
                let gain = FpuF32::from_f32(a.rms_cur_value);
                a.rms_step_value = (target - gain).to_f32();
            });
        } else {
            with_audio(c, t, |a| a.rms_frame_tick = tick.wrapping_add(1) as i32);
        }
    }
    let step = read_audio(c, t, |a| a.rms_step_frame);
    if i64::from(step) > 0 {
        return Ok(());
    }
    if step != 0 {
        let next = with_audio(c, t, |a| {
            let gain = FpuF32::from_f32(a.rms_cur_value);
            let gain_step = FpuF32::from_f32(a.rms_step_value);
            let next = gain + gain_step;
            a.rms_cur_value = next.to_f32();
            next
        });
        c.f[12] = next.0;
    } else {
        let target_bits = read_audio(c, t, |a| FpuF32::from_f32(a.rms_final_value)).0;
        c.f[12] = target_bits;
    }
    call_args(c, AUDIO_SET_DUCK_GAIN, &[this])?;
    with_audio(c, t, |a| {
        a.rms_step_frame = a.rms_step_frame.wrapping_add(1)
    });
    Ok(())
}

fn a_ssx_audio_system_update_speech_ducking(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_speech_ducking)
}

fn e_ssx_audio_system_update_speech_ducking(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    ssx_audio_system_update_speech_ducking(c, this)?;
    Ok(Out::VOID)
}

// --- SSXAudioSystem_UpdateMixRamp (0x2887f8). --------------------------------------------------

/// `void SSXAudioSystem_UpdateMixRamp(SSXAudioSystem* self)` (0x2887f8): while a mix ramp runs,
/// step each of the eleven channels toward its target (clamping and stopping the step on
/// arrival, keeping the ramp running otherwise), rescale each stepping channel by its level and
/// recompute the ten master outputs from the gp gain table.
pub fn ssx_audio_system_update_mix_ramp(c: &mut Cpu, this: u32) {
    if read_audio(c, this, |a| a.mixing) == 0 {
        return;
    }
    with_audio(c, this, |a| a.mixing = 0);
    let zero = FpuF32::ZERO;
    for ch in 0..MIX_CHANNELS as usize {
        with_audio(c, this, |a| mix_channel(a, ch, zero));
    }
    let g = gp(c);
    let mut coeff = [FpuF32::ZERO; MIX_OUTPUTS as usize];
    for k in 0..MIX_OUTPUTS {
        coeff[k as usize] = rdf(c, g.wrapping_add(GP_MIX_WEIGHTS + 4 * k));
    }
    with_audio(c, this, |a| {
        // The master level is the applied volume of control 4.
        let master = FpuF32::from_f32(a.sound_volume[4].applied_volume);
        let mut out = [FpuF32::ZERO; MIX_OUTPUTS as usize];
        for k in 0..MIX_OUTPUTS as usize {
            out[k] = master * coeff[k];
        }
        for k in 0..MIX_OUTPUTS as usize {
            a.character_volume[k] = out[k].to_f32();
        }
    });
}

/// One control of the ramp: step its mix level toward the target (stopping the step on arrival,
/// keeping the ramp running otherwise) and rescale its applied volume.
fn mix_channel(a: &mut SsxAudio, ch: usize, zero: FpuF32) {
    let delta = FpuF32::from_f32(a.mix_step[ch]);
    if delta.eq_s(zero) {
        return;
    }
    let new_cur = FpuF32::from_f32(a.mix_level[ch]) + delta;
    a.mix_level[ch] = new_cur.to_f32();
    let falling = delta.lt(zero);
    let target = FpuF32::from_f32(a.mix_final_value[ch]);
    let arrived = if falling {
        new_cur.le(target)
    } else {
        target.le(new_cur)
    };
    if arrived {
        a.mix_level[ch] = target.to_f32();
        a.mix_step[ch] = 0.0;
    } else {
        a.mixing = 1;
    }
    let base = FpuF32::from_f32(a.sound_volume[ch].ducked_volume);
    let cur = FpuF32::from_f32(a.mix_level[ch]);
    a.sound_volume[ch].applied_volume = (base * cur).to_f32();
}

fn a_ssx_audio_system_update_mix_ramp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    ssx_audio_system_update_mix_ramp(c, this);
    done_void(c, ra, Ok(()));
}

// --- SSXAudioSystem_GetRiderRatingTier (0x289c18). --------------------------------------------

/// `int SSXAudioSystem_GetRiderRatingTier(self, Rider* rider)` (0x289c18): asks the rider's
/// controller (embedded at `+0x6c0`, vtable slot 0x38) for its character, rates it with
/// `BECharInt_GetOverallRating` on the BE library's interface 3, and returns 0 below 4, 1 below
/// 8, else 2.
pub fn ssx_audio_system_get_rider_rating_tier(c: &mut Cpu, this: u64, rider: u64) -> R<u32> {
    let instance = call_args(c, BE_LIBRARY_GET_INSTANCE, &[this])?;
    let iface = call_args(c, BE_LIBRARY_GET_INTERFACE, &[instance, 3])?;
    let rider_low = rider as u32;
    let vt = rd32(c, rider_low.wrapping_add(RIDER_CONTROLLER)) as u64;
    let delta = c.lh((vt as u32).wrapping_add(0x38));
    let method = rd32(c, (vt as u32).wrapping_add(0x3c));
    let controller = sx(rider_low.wrapping_add(RIDER_CONTROLLER));
    let adjusted = sx((controller as u32).wrapping_add(delta as u32));
    let char_id = call_args(c, method, &[adjusted])?;
    let rating = call_args(c, BE_CHAR_INT_GET_OVERALL_RATING, &[iface, char_id])? as i64;
    let tier = if rating < 4 {
        0
    } else if rating < 8 {
        1
    } else {
        2
    };
    Ok(tier)
}

fn a_ssx_audio_system_get_rider_rating_tier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, rider) = (arg64(c, 0), arg64(c, 1));
    let r = ssx_audio_system_get_rider_rating_tier(c, this, rider);
    done_v0(c, ra, r);
}

// --- SSXAudioSystem_GetRiderListenerIndex (0x288a20). -----------------------------------------

/// `int SSXAudioSystem_GetRiderListenerIndex(self, Rider* rider)` (0x288a20): which listener
/// hears this rider: 0 outside the game; the rider's fixed index when it has one
/// (`+0x874` set, `+0x87c` nonzero); 0 with one listener; else whether the rider's
/// position is closer to the second view.
pub fn ssx_audio_system_get_rider_listener_index(c: &mut Cpu, this: u64, rider: u64) -> R<u64> {
    let in_game = call_args(c, SSX_AUDIO_SYSTEM_IS_IN_GAME, &[this])?;
    if in_game == 0 {
        return Ok(0);
    }
    let rider_low = rider as u32;
    let (flag, on, index) = read_rider(c, rider_low, |r| (r.is_human, r.is_local, r.view_index));
    // `sltu` against zero on the loaded word: any nonzero value, negative ones too.
    let has_fixed = flag != 0 && on != 0;
    if has_fixed {
        return Ok(index as i64 as u64);
    }
    let count = call_args(c, SSX_AUDIO_SYSTEM_GET_LISTENER_COUNT, &[this])?;
    let object = sx(rider_low.wrapping_add(RLI_POS_OBJECT));
    if count == 1 {
        return Ok(0);
    }
    let vt = rd32(c, rider_low.wrapping_add(RLI_POS_OBJECT)) as u64;
    let delta = c.lh((vt as u32).wrapping_add(0x28));
    let method = rd32(c, (vt as u32).wrapping_add(0x2c));
    let adjusted = sx((object as u32).wrapping_add(delta as u32));
    let pos = call_args(c, method, &[adjusted, object])?;
    call_args(c, SSX_AUDIO_SYSTEM_IS_CLOSER_TO_SECOND_VIEW, &[this, pos])
}

fn a_ssx_audio_system_get_rider_listener_index(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, rider) = (arg64(c, 0), arg64(c, 1));
    let r = ssx_audio_system_get_rider_listener_index(c, this, rider);
    done_v0_64(c, ra, r);
}

// --- View-range queries: 4D squared distance through VuF32. ------------------------------------

/// The quadword at `pos`, a position a holder keeps (the old `lqc2`): a typed rider's own position
/// (`&rider.position`) when one lives there, else the guest bytes through a window.
fn held_position(c: &mut Cpu, pos: u32) -> [u32; 4] {
    let rider = pos.wrapping_sub(RIDER_POSITION);
    if pos & 15 == 0 && c.live_object::<Rider>(rider).is_some() {
        return read_rider(c, rider, |r| r.position).map(f32::to_bits);
    }
    let pq = c.peek_at(&[pos], |c| c.bus.read128(pos));
    [
        pq as u32,
        (pq >> 32) as u32,
        (pq >> 64) as u32,
        (pq >> 96) as u32,
    ]
}

/// One view `view` minus `pos` as the VU0 macro sequence computes it: four differences in
/// VU0 lanes (`sub`), the squares (`mul`), and their running sum (`adda`, `madda`, `madd` with
/// `vf6.x = vf0 + vf0.w = 1.0`): `((x² + y²) + z²) + w²`. Returns the x-lane bits of the
/// squared distance and the z difference.
fn view_delta(c: &mut Cpu, view: u32, pos: u32) -> (VuF32, VuF32) {
    // `view` is `GetViewPos` = the camera's eye (`GameCamera + 0x20`).
    let v = c.read_object::<GameCamera, _>(view.wrapping_sub(0x20), |g| g.eye);
    let p = held_position(c, pos);
    let d = [
        VuF32(v[0]) - VuF32(p[0]),
        VuF32(v[1]) - VuF32(p[1]),
        VuF32(v[2]) - VuF32(p[2]),
        VuF32(v[3]) - VuF32(p[3]),
    ];
    let sq = [d[0] * d[0], d[1] * d[1], d[2] * d[2], d[3] * d[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let dist = VuF32::madd(acc, VuF32::ONE, sq[3]);
    (dist, d[2])
}

/// `int SSXAudioSystem_FindViewInRange(void* self, sAudV4* pos, float radius)` (0x288b40): the
/// index of the first listener view within `radius * 100` of `pos` (squared 4D VU0 distance),
/// else -1.
pub fn ssx_audio_find_view_in_range(c: &mut Cpu, this: u64, pos: u32, radius: FpuF32) -> R<i32> {
    let scaled = radius * F_100;
    let radius_sq = scaled * scaled;
    let mut index: i32 = 0;
    loop {
        let count = call_args(c, SSX_AUDIO_SYSTEM_GET_LISTENER_COUNT, &[this])? as i64;
        if !((index as i64) < count) {
            return Ok(-1);
        }
        let view = call_args(c, SSX_AUDIO_SYSTEM_GET_VIEW_POS, &[this, sx(index as u32)])? as u32;
        let (dist, _) = view_delta(c, view, pos);
        if c_lt_s(c, FpuF32(dist.0), radius_sq) {
            return Ok(index);
        }
        index = index.wrapping_add(1);
    }
}

fn a_ssx_audio_find_view_in_range(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, pos, radius) = (arg64(c, 0), arg(c, 1), farg(c, 0));
    let r = ssx_audio_find_view_in_range(c, this, pos, radius);
    done_i32(c, ra, r);
}

/// `SSXAudioSystem_GetViewPos(self, int index)` (0x288ac0): the position of listener view
/// `index` (`SSXAudioSystem_GetView(index) + 0x20`).
pub fn ssx_audio_get_view_pos(c: &mut Cpu, index: u64) -> R<u32> {
    let view = call_args(c, SSX_AUDIO_SYSTEM_GET_VIEW, &[index, index])? as u32;
    Ok(sx(view.wrapping_add(0x20)) as u32)
}

fn a_ssx_audio_get_view_pos(c: &mut Cpu) {
    adapt(c, e_ssx_audio_get_view_pos)
}

fn e_ssx_audio_get_view_pos(c: &mut Cpu, a: &Args) -> Done {
    let index = a.d(1);
    Ok(Out::word(ssx_audio_get_view_pos(c, index)?))
}

/// `bool SSXAudioSystem_IsAnyViewInRange(self, const Vec4* pos, float radius)` (0x288c08):
/// whether any listener view lies within `radius` metres (`radius * 100` units, squared) of
/// `pos` and in front of it (`(view - pos).z > 0`).
pub fn ssx_audio_system_is_any_view_in_range(
    c: &mut Cpu,
    this: u64,
    pos: u32,
    radius: FpuF32,
) -> R<u32> {
    let scaled = radius * F_100;
    let radius_sq = scaled * scaled;
    let mut index: i32 = 0;
    loop {
        let count = call_args(c, SSX_AUDIO_SYSTEM_GET_LISTENER_COUNT, &[this])? as i64;
        if !((index as i64) < count) {
            return Ok(0);
        }
        let view = call_args(c, SSX_AUDIO_SYSTEM_GET_VIEW_POS, &[this, sx(index as u32)])? as u32;
        let (dist, dz) = view_delta(c, view, pos);
        if c_lt_s(c, FpuF32(dist.0), radius_sq) && c_lt_s(c, FpuF32::ZERO, FpuF32(dz.0)) {
            return Ok(1);
        }
        index = index.wrapping_add(1);
    }
}

fn a_ssx_audio_system_is_any_view_in_range(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, pos, radius) = (arg64(c, 0), arg(c, 1), farg(c, 0));
    let r = ssx_audio_system_is_any_view_in_range(c, this, pos, radius);
    done_v0(c, ra, r);
}

// --- SSXAudioSystem_StopByCallback (0x285f80). ------------------------------------------------

/// `void SSXAudioSystem_StopByCallback(self, Pair p)` (0x285f80): forward the 64-bit callback
/// pair to the bank monitor `(**(self+0x118)) + 0x1d8`.
pub fn ssx_audio_system_stop_by_callback(c: &mut Cpu, this: u32, pair: u64) -> R<()> {
    let holder = music_streams(c, this);
    let object = vbase(c, holder as u32);
    let monitor = sx(object.wrapping_add(0x1d8));
    call_args(c, BANK_MONITOR_STOP_BY_CALLBACK, &[monitor, pair])?;
    Ok(())
}

fn a_ssx_audio_system_stop_by_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, pair) = (arg(c, 0), arg64(c, 1));
    let r = ssx_audio_system_stop_by_callback(c, this, pair);
    done_void(c, ra, r);
}

// --- SSXAudioSystem_PlayStream (0x2854f8). ----------------------------------------------------

/// `mInst` of the play options of the `cBankManager` at `bank`.
fn opts_inst(c: &mut Cpu, bank: u32) -> u32 {
    read_audio_base(c, bank, BANK_MANAGER, |a| a.opts_inst as u32)
}

/// Set `mInst`.
fn set_opts_inst(c: &mut Cpu, bank: u32, v: u32) {
    with_audio_base(c, bank, BANK_MANAGER, |a| a.opts_inst = v as i32);
}

/// The pointer to a per-level array of the play options at `opts` (`cSndPlayOpts`), by its old
/// byte offset `field`.
fn opts_array(c: &mut Cpu, opts: u32, field: u32) -> u32 {
    read_audio_base(c, opts, SND_PLAY_OPTS, |a| match field {
        SND_OPTS_M_CURRENT => a.opts_current,
        SND_OPTS_M_POS_STATIC => a.opts_pos_static,
        SND_OPTS_M_BASE_VOL => a.opts_base_vol,
        SND_OPTS_M_VOL_CONTROL => a.opts_vol_control,
        SND_OPTS_M_PTR => a.opts_ptr,
        SND_OPTS_M_VIEWPORT => a.opts_viewport,
        SND_OPTS_M_VANISH => a.opts_vanish,
        SND_OPTS_M_RADIUS => a.opts_radius,
        SND_OPTS_M_DELAY => a.opts_delay,
        SND_OPTS_M_EXTERNAL_VOL => a.opts_external_vol,
        SND_OPTS_M_MAP_TO_MAX_VOL => a.opts_map_to_max_vol,
        SND_OPTS_M_CLOSE_ON_END => a.opts_close_on_end,
        SND_OPTS_M_TWO_PLAYER_PAN => a.opts_two_player_pan,
        SND_OPTS_M_TWO_PLAYER_SIDE => a.opts_two_player_side,
        _ => unreachable!("no play-option array at {field:#x}"),
    })
}

/// `mPosition[top] = pos`; a level past the four is written as the old body did, into the bytes
/// that follow.
fn set_position(c: &mut Cpu, opts: u32, top: u32, pos: u32) {
    if top < 4 {
        with_audio_base(c, opts, SND_PLAY_OPTS, |a| {
            a.opts_position[top as usize] = pos
        });
    } else {
        let slot = opts
            .wrapping_add(SND_OPTS_M_POSITION)
            .wrapping_add(top.wrapping_shl(2));
        wr32(c, slot, pos);
    }
}

/// A per-level array slot: `lw(*(opts + field)) + (mInst << shift)`.
fn play_slot(c: &mut Cpu, bank: u32, opts: u32, field: u32, shift: u32) -> u32 {
    let top = opts_inst(c, bank);
    let base = opts_array(c, opts, field);
    base.wrapping_add(top.wrapping_shl(shift))
}

/// `int SSXAudioSystem_PlayStream(self, id, name, a3, target, a5, a6, engine, float radius,
/// int a8)` (0x2854f8): queues stream `id` on the stream array; when the handle is nonnegative,
/// pushes a fresh play-params level (defaults: delay 100/90/50, pan `0x7f`, priority 1), sets
/// the vanish radius (`radius`, or 100 / the engine default when `radius <= 0`), records `a6`
/// and the target (and which view it is closer to), marks replay-mirrored engine streams in
/// two-player mode, adds a bank-monitor instance with the stream attached, pops the level and
/// returns the handle. `a8` is the ninth integer argument on the caller's stack.
pub fn ssx_audio_system_play_stream(
    c: &mut Cpu,
    this: u64,
    id: u64,
    name: u64,
    a3: u64,
    target: u64,
    a5: u64,
    a6: u64,
    engine: u64,
    radius: FpuF32,
    a8: u64,
) -> R<u64> {
    let this_low = this as u32;
    let vb = music_streams(c, this_low);
    let handle = call_args(c, STREAM_ARRAY_QUEUE, &[vb, id, a5, name, a3])?;
    if (handle as i64) < 0 {
        return Ok(handle);
    }

    // Push the play-params level: ++mInst, copy the default descriptor, clear/initialize the
    // per-level arrays.
    let vb = music_streams(c, this_low) as u32;
    let bank = vbase(c, vb);
    let opts = bank.wrapping_add(SND_OPTS_OFFSET_IN_BANK);
    let new_top = opts_inst(c, bank).wrapping_add(1);
    set_opts_inst(c, bank, new_top);
    let top = opts_inst(c, bank);
    let descs = opts_array(c, opts, SND_OPTS_M_CURRENT);
    let entry = descs.wrapping_add(top.wrapping_mul(SND_OPTS_SIZE));
    let src = opts.wrapping_add(SND_OPTS_M_DEFAULT);
    let mut bytes = [0u8; SND_OPTS_SIZE as usize];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(entry.wrapping_add(i as u32), b);
    }
    let top = opts_inst(c, bank);
    set_position(c, opts, top, 0);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_POS_STATIC, 2);
    wr32(c, slot, 0);
    let top = opts_inst(c, bank);
    let descs = opts_array(c, opts, SND_OPTS_M_CURRENT);
    let cur_entry = descs.wrapping_add(top.wrapping_mul(SND_OPTS_SIZE));
    let vol = c.lb(cur_entry);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_BASE_VOL, 2);
    c.sw(slot, vol);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_VOL_CONTROL, 2);
    wr32(c, slot, 0);
    let top = opts_inst(c, bank);
    let cb_dst = opts
        .wrapping_add(SND_OPTS_M_CALLBACK)
        .wrapping_add(top.wrapping_shl(3));
    // The callback record is a named field of the play options: `memset` clears its bytes.
    c.lend_at(&[cb_dst], |c| call_args(c, MEMSET, &[sx(cb_dst), 0, 8]))?;
    let slot = play_slot(c, bank, opts, SND_OPTS_M_PTR, 2);
    wr32(c, slot, 0);
    let radius_le_zero = radius.le(FpuF32::ZERO);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_VIEWPORT, 2);
    wr32(c, slot, 0);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_VANISH, 2);
    wr32(c, slot, 0);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_RADIUS, 2);
    wr32(c, slot, 0);
    let delay = play_slot(c, bank, opts, SND_OPTS_M_DELAY, 4);
    wr32(c, delay.wrapping_add(4), 0);
    wr32(c, delay, 0x64);
    wr32(c, delay.wrapping_add(8), 0x5a);
    wr32(c, delay.wrapping_add(0xc), 0x32);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_EXTERNAL_VOL, 2);
    wr32(c, slot, 0);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_TWO_PLAYER_PAN, 2);
    wr32(c, slot, 0);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_TWO_PLAYER_SIDE, 2);
    wr32(c, slot, 0);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_MAP_TO_MAX_VOL, 2);
    wr32(c, slot, 0x7f);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_CLOSE_ON_END, 2);
    wr32(c, slot, 1);

    // Vanish radius and radius: explicit radius, or 100 / gp default when radius <= 0.
    if !radius_le_zero {
        let vb = music_streams(c, this_low) as u32;
        let arr = vbase(c, vb);
        let params = sx(arr.wrapping_add(SND_OPTS_OFFSET_IN_BANK));
        c.f[12] = radius.0;
        c.f[13] = F_NEG_ONE;
        call_args(c, SND_PLAY_PARAMS_SET_RADIUS_VANISH, &[params])?;
    } else {
        let vb = music_streams(c, this_low) as u32;
        let arr = vbase(c, vb);
        let default_radius = if engine == 0 {
            F_100
        } else {
            let g = gp(c);
            rdf(c, g.wrapping_add(GP_DEFAULT_RADIUS as u32))
        };
        c.f[12] = default_radius.0;
        c.f[13] = F_NEG_ONE;
        let params = sx(arr.wrapping_add(SND_OPTS_OFFSET_IN_BANK));
        call_args(c, SND_PLAY_PARAMS_SET_RADIUS_VANISH, &[params])?;
    }

    // mPtr[top] = a6.
    let vb = music_streams(c, this_low) as u32;
    let bank = vbase(c, vb);
    let opts = bank.wrapping_add(SND_OPTS_OFFSET_IN_BANK);
    let slot = play_slot(c, bank, opts, SND_OPTS_M_PTR, 2);
    wr32(c, slot, a6 as u32);

    if target != 0 {
        let vb = music_streams(c, this_low) as u32;
        let bank = vbase(c, vb);
        let opts = bank.wrapping_add(SND_OPTS_OFFSET_IN_BANK);
        let top = opts_inst(c, bank);
        set_position(c, opts, top, target as u32);
        let closer_vb = music_streams(c, this_low);
        let closer = call_args(
            c,
            SSX_AUDIO_SYSTEM_IS_CLOSER_TO_SECOND_VIEW,
            &[this, target],
        )?;
        let arr = vbase(c, closer_vb as u32);
        let opts = arr.wrapping_add(SND_OPTS_OFFSET_IN_BANK);
        let slot = play_slot(c, arr, opts, SND_OPTS_M_VIEWPORT, 2);
        wr32(c, slot, closer as u32);
    }

    // Engine streams in two-player mode outside replays: mirrored.
    let instance = call_args(c, BE_LIBRARY_GET_INSTANCE, &[])?;
    let iface = call_args(c, BE_LIBRARY_GET_INTERFACE, &[instance, 0])?;
    let vb_final = if iface == 0 {
        music_streams(c, this_low)
    } else if c.lb(GP_TWO_PLAYER_FLAG) != 2 {
        music_streams(c, this_low)
    } else if engine == 0 {
        music_streams(c, this_low)
    } else {
        let replay = call_args(c, SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING, &[this])?;
        if replay != 0 {
            music_streams(c, this_low)
        } else {
            let vb = music_streams(c, this_low) as u32;
            let bank = vbase(c, vb);
            let opts = bank.wrapping_add(SND_OPTS_OFFSET_IN_BANK);
            let slot = play_slot(c, bank, opts, SND_OPTS_M_TWO_PLAYER_PAN, 2);
            wr32(c, slot, 1);
            let vb = music_streams(c, this_low) as u32;
            let bank = vbase(c, vb);
            let opts = bank.wrapping_add(SND_OPTS_OFFSET_IN_BANK);
            let slot = play_slot(c, bank, opts, SND_OPTS_M_TWO_PLAYER_SIDE, 2);
            wr32(c, slot, a8 as u32);
            music_streams(c, this_low)
        }
    };

    // BankMonitor_AddInstance(opts, handle, 0x7f, 3); attach the stream.
    let bank = vbase(c, vb_final as u32);
    let opts = sx(bank.wrapping_add(SND_OPTS_OFFSET_IN_BANK));
    let instance = call_args(c, BANK_MONITOR_ADD_INSTANCE, &[opts, handle, 0x7f, 3])?;
    let vb = if instance == 0 {
        music_streams(c, this_low)
    } else {
        let vb = music_streams(c, this_low);
        let stream = call_args(c, STREAM_ARRAY_GET_STREAM, &[vb, id])?;
        call_args(c, SOUND_REQUEST_SET_STREAM, &[instance, stream, name, a3])?;
        music_streams(c, this_low)
    };

    // Pop the level; return the handle.
    let bank = vbase(c, vb as u32);
    let top = opts_inst(c, bank);
    let pop = sx(top.wrapping_sub(1));
    set_opts_inst(c, bank, pop as u32);
    Ok(handle)
}

fn a_ssx_audio_system_play_stream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let a8 = c.lw(sp);
    let args = [
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    ];
    let radius = farg(c, 0);
    let r = ssx_audio_system_play_stream(
        c, args[0], args[1], args[2], args[3], args[4], args[5], args[6], args[7], radius, a8,
    );
    done_v0_64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_GetRiderListenerIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_rider_listener_index(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00288a20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_rider_listener_index)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let (this, rider) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        let r = ssx_audio_system_get_rider_listener_index(c, this, rider);
        done_v0_64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetRiderRatingTier called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_rider_rating_tier(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00289c18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_rider_rating_tier)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let (this, rider) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        let r = ssx_audio_system_get_rider_rating_tier(c, this, rider);
        done_v0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetViewPos called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_get_view_pos(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00288ac0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_get_view_pos)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let index = ssx3_ee_rt::cpu::sx(x1);
        let r = ssx_audio_get_view_pos(c, index);
        done_v0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_FindViewInRange called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_find_view_in_range(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00288b40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_find_view_in_range)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let (this, pos, radius) = (
            ssx3_ee_rt::cpu::sx(x0),
            x1,
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        let r = ssx_audio_find_view_in_range(c, this, pos, radius);
        done_i32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_9688,
        a_ssx_audio_system_update_speech_ducking,
        "SSXAudioSystem_UpdateSpeechDucking",
    ),
    (
        0x0028_87f8,
        a_ssx_audio_system_update_mix_ramp,
        "SSXAudioSystem_UpdateMixRamp",
    ),
    (
        0x0028_9c18,
        a_ssx_audio_system_get_rider_rating_tier,
        "SSXAudioSystem_GetRiderRatingTier",
    ),
    (
        0x0028_8a20,
        a_ssx_audio_system_get_rider_listener_index,
        "SSXAudioSystem_GetRiderListenerIndex",
    ),
    (
        0x0028_8b40,
        a_ssx_audio_find_view_in_range,
        "SSXAudioSystem_FindViewInRange",
    ),
    (
        0x0028_8ac0,
        a_ssx_audio_get_view_pos,
        "SSXAudioSystem_GetViewPos",
    ),
    (
        0x0028_8c08,
        a_ssx_audio_system_is_any_view_in_range,
        "SSXAudioSystem_IsAnyViewInRange",
    ),
    (
        0x0028_5f80,
        a_ssx_audio_system_stop_by_callback,
        "SSXAudioSystem_StopByCallback",
    ),
    (
        0x0028_54f8,
        a_ssx_audio_system_play_stream,
        "SSXAudioSystem_PlayStream",
    ),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin through `fakes::boundary_mapped`.

#[cfg(test)]
mod tests {
    use super::*;
    const RLI_FIXED_FLAG: u32 = 0x874;
    const RLI_FIXED_ON: u32 = 0x87c;
    const RLI_FIXED_INDEX: u32 = 0x870;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    // Gate word and magic (`target/gate/native/n20/gates.tsv` row `ssxaudio_3`).
    const GATE: u32 = DATA + 0x2550;
    const MAGIC: u32 = 0x5e20_0046;

    // Script/answers and journals, inside DATA+0x10000..0x40000.
    const ANS: u32 = DATA + 0x10000;
    const UNWIND_BASE: u32 = DATA + 0x11000;
    const REC: u32 = DATA + 0x12000;
    const RESULT: u32 = DATA + 0x13000;
    const OUTCOME: u32 = DATA + 0x13008;

    const I_INSTANCE: u32 = 0;
    const I_INTERFACE: u32 = 1;
    const I_RATING: u32 = 2;
    const I_IS_IN_GAME: u32 = 3;
    const I_COUNT: u32 = 4;
    const I_CLOSER: u32 = 5;
    const I_REPLAY: u32 = 6;
    const I_QUEUE: u32 = 7;
    const I_ADD_INSTANCE: u32 = 8;
    const I_GET_STREAM: u32 = 9;
    const I_MODE: u32 = 10;
    const I_VIEW: u32 = 11;
    const U_VIEW_POS: u32 = 12;
    const U_DUCK: u32 = 13;
    const U_RADIUS: u32 = 14;
    const U_STOP: u32 = 15;
    const U_SET_STREAM: u32 = 16;
    const U_MEMSET: u32 = 17;

    // Fixture regions.
    const FIND_THIS: u32 = DATA + 0x30000;
    const FIND_POS: u32 = DATA + 0x32000;
    /// A typed rider whose own position the view queries are handed (0xb40 bytes).
    const FIND_RIDER: u32 = DATA + 0x36000;
    const FIND_VIEWS: u32 = DATA + 0x34000;
    const VIEW_POS_BASE: u32 = FIND_VIEWS;

    const PS_SELF: u32 = DATA + 0x20000;
    const PS_VB: u32 = DATA + 0x20200;
    const PS_BANK: u32 = DATA + 0x21000;
    const PS_OPTS: u32 = PS_BANK + SND_OPTS_OFFSET_IN_BANK;
    const PS_ARRAYS: u32 = DATA + 0x23000;
    const PS_DESCS: u32 = DATA + 0x24000;
    const PS_INSTANCE: u32 = DATA + 0x25000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Whether this seed takes the typed path (about half the seeds, a hash of the seed).
    fn typed_seed(seed: u32) -> bool {
        seed.wrapping_mul(0x9e37_79b9) >> 31 == 1
    }

    /// On [`typed_seed`]s: the virtual-base words the function reads are live typed words with
    /// wrong bytes behind them, after every raw write of the fixture.
    fn adopt_vbases_on(c: &mut Cpu, seed: u32, words: &[u32]) {
        if typed_seed(seed) {
            for &w in words {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, w);
            }
        }
    }

    /// The position the view queries get: on [`typed_seed`]s a live rider's own position.
    fn view_range_pos(seed: u32) -> u32 {
        if typed_seed(seed) {
            FIND_RIDER + RIDER_POSITION
        } else {
            FIND_POS
        }
    }

    /// After every raw write: the rider of [`view_range_pos`] is live, with wrong bytes behind it.
    fn adopt_view_range_rider(c: &mut Cpu, seed: u32) {
        if typed_seed(seed) {
            crate::difftest::adopt_stale::<Rider>(c, FIND_RIDER);
        }
    }

    fn set_ans(c: &mut Cpu, idx: u32, v: u64) {
        c.bus.write64(ANS + 16 * idx, v);
    }

    fn r64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn clear_slots(c: &mut Cpu) {
        for i in 0..32u32 {
            c.bus.write64(ANS + 16 * i, 0);
            c.bus.write32(UNWIND_BASE + 4 * i, 0);
        }
        c.bus.write64(REC, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(OUTCOME, 0);
    }

    macro_rules! gated_whole_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $idx:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    if c.bus.read32(UNWIND_BASE + 4 * $idx) != 0 {
                        c.pc = 0xdead_0000;
                        return;
                    }
                    let v = c.bus.read64(ANS + 16 * $idx);
                    let ra = c.g[RA][0] as u32;
                    c.g[V0][0] = v;
                    c.pc = ra;
                }
            )*
            fn arm_whole_fakes() {
                $( hook(ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)), $name); )*
            }
        };
    }

    macro_rules! gated_void_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $idx:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    if c.bus.read32(UNWIND_BASE + 4 * $idx) != 0 {
                        c.pc = 0xdead_0000;
                        return;
                    }
                    let ra = c.g[RA][0] as u32;
                    c.pc = ra;
                }
            )*
            fn arm_void_fakes() {
                $( hook(ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)), $name); )*
            }
        };
    }

    gated_whole_fakes! {
        fake_get_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated I_INSTANCE;
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated I_INTERFACE;
        fake_get_rating s01 OVERRIDE_00148950 f_00148950__generated I_RATING;
        fake_is_in_game s07 OVERRIDE_0028B1B0 f_0028b1b0__generated I_IS_IN_GAME;
        fake_get_listener_count s07 OVERRIDE_00288CE8 f_00288ce8__generated I_COUNT;
        fake_is_closer s07 OVERRIDE_00288940 f_00288940__generated I_CLOSER;
        fake_is_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated I_REPLAY;
        fake_bank_add s08 OVERRIDE_002ACFE0 f_002acfe0__generated I_ADD_INSTANCE;
        fake_get_stream s08 OVERRIDE_002AB188 f_002ab188__generated I_GET_STREAM;
        fake_speech_mode s08 OVERRIDE_0029F088 f_0029f088__generated I_MODE;
        fake_get_view s07 OVERRIDE_0028B210 f_0028b210__generated I_VIEW;
    }

    gated_void_fakes! {
        fake_set_duck_gain s07 OVERRIDE_00289830 f_00289830__generated U_DUCK;
        fake_set_radius_vanish s08 OVERRIDE_002A9988 f_002a9988__generated U_RADIUS;
        fake_bank_stop_by_callback s08 OVERRIDE_002AD410 f_002ad410__generated U_STOP;
        fake_set_stream s08 OVERRIDE_002ABCF8 f_002abcf8__generated U_SET_STREAM;
    }

    fn fake_stream_queue(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(UNWIND_BASE + 4 * I_QUEUE) != 0 {
            c.pc = 0xdead_0000;
            return;
        }
        let t0 = c.g[T0][0];
        let v = c.bus.read64(ANS + 16 * I_QUEUE);
        c.bus.write64(REC, t0);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_view_pos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(UNWIND_BASE + 4 * U_VIEW_POS) != 0 {
            c.pc = 0xdead_0000;
            return;
        }
        let idx = (c.g[A1][0] as u32) & 3;
        c.g[V0][0] = sx(VIEW_POS_BASE.wrapping_add(idx.wrapping_mul(16)));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(UNWIND_BASE + 4 * U_MEMSET) != 0 {
            c.pc = 0xdead_0000;
            return;
        }
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let n = (c.g[A2][0] as u32).min(0x100);
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        c.g[V0][0] = sx(dst);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        arm_whole_fakes();
        arm_void_fakes();
        hook(0x002a_ad78, fake_stream_queue);
        hook(0x0028_8ac0, fake_view_pos);
        hook(0x0041_6210, fake_memset);
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        arm(c);
        clear_slots(c);
        r
    }

    fn finish_void(c: &mut Cpu, ret: u32) {
        c.bus.write32(OUTCOME, if c.pc == ret { 1 } else { 2 });
    }

    fn finish_v0(c: &mut Cpu, ret: u32) {
        if c.pc == ret {
            c.bus.write32(OUTCOME, 1);
            c.bus.write64(RESULT, c.g[V0][0]);
        } else {
            c.bus.write32(OUTCOME, 2);
        }
    }

    macro_rules! pair {
        ($new:ident, $adapter:ident, $finish:ident) => {
            fn $new(c: &mut Cpu) {
                let r = c.g[RA][0] as u32;
                $adapter(c);
                $finish(c, r);
            }
        };
    }

    pair!(
        new_update_speech_ducking,
        a_ssx_audio_system_update_speech_ducking,
        finish_void
    );
    pair!(
        new_update_mix_ramp,
        a_ssx_audio_system_update_mix_ramp,
        finish_void
    );
    pair!(
        new_rating_tier,
        a_ssx_audio_system_get_rider_rating_tier,
        finish_v0
    );
    pair!(
        new_listener_index,
        a_ssx_audio_system_get_rider_listener_index,
        finish_v0
    );
    pair!(new_find_view, a_ssx_audio_find_view_in_range, finish_v0);
    pair!(new_view_pos, a_ssx_audio_get_view_pos, finish_v0);
    pair!(
        new_any_view,
        a_ssx_audio_system_is_any_view_in_range,
        finish_v0
    );
    pair!(
        new_stop_by_callback,
        a_ssx_audio_system_stop_by_callback,
        finish_void
    );
    pair!(new_play_stream, a_ssx_audio_system_play_stream, finish_v0);

    // --- UpdateSpeechDucking. -----------------------------------------------------------------

    #[test]
    fn ssx_audio_system_update_speech_ducking_boundary() {
        // Branches: speech not playing (step state sign paths); playing with odd tick and even
        // tick; envelope index past the end and in range; signed index/count boundaries; level
        // <= 0; level across the thresholds of modes 2 and others (whole-64 mode compare);
        // ramp states -1/0/1 and edge floats; unwinds at GetSpeechMode and SetDuckGain.
        fakes::boundary_mapped(
            new_update_speech_ducking,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_9688);
                let this = DATA + 0x20000;
                let stream = DATA + 0x21000;
                let this64 = if seed % 11 == 0 {
                    sx(this) | ((r.next_u32() as u64) << 32)
                } else {
                    sx(this)
                };
                c.g[A0][0] = this64;
                put32(c, GAME_GP.wrapping_add(GP_SPEECH_STREAM), stream);
                let rate = if seed % 13 == 0 {
                    r.edge_f32()
                } else {
                    [1.0f32, 2.0, 4.0, 0.5][(seed % 4) as usize].to_bits()
                };
                put32(c, stream + 0x2c, rate);
                put32(c, this + AUD_PLAYING, (seed % 5 != 0) as u32);
                let tick = match seed % 16 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0xffff_fffe,
                    4 => 0x8000_0000,
                    _ => r.next_u32() % 20,
                };
                put32(c, this + AUD_TICK, tick);
                put32(c, this + AUD_LEVEL_RATE, 1 + r.next_u32() % 4);
                let count = match seed % 23 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    _ => r.next_u32() % 100,
                };
                put32(c, this + AUD_LEVEL_COUNT, count);
                for i in 0..0x60u32 {
                    let v = (r.next_u32() % 90) as i32 - 10;
                    c.bus.write8(this + AUD_SPEECH_LEVELS + i, v as u8);
                }
                put32(
                    c,
                    this + AUD_STEP_STATE,
                    [0xffff_ffffu32, 0, 1, 0xffff_fffe][((seed / 3) % 4) as usize],
                );
                for off in [AUD_GAIN_STEP, AUD_GAIN, AUD_TARGET] {
                    let bits = if seed % 7 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(1.0)
                    };
                    put32(c, this + off, bits);
                }
                let mode = match seed % 9 {
                    0 => 0u64,
                    1 => 2,
                    2 => 2u64 | (1u64 << 32),
                    3 => 3,
                    4 => u64::MAX,
                    _ => 2,
                };
                set_ans(c, I_MODE, mode);
                if seed == 299 {
                    // Force the path into GetSpeechMode and unwind there.
                    put32(c, stream + 0x2c, 1.0f32.to_bits());
                    put32(c, this + AUD_PLAYING, 1);
                    put32(c, this + AUD_TICK, 0);
                    put32(c, this + AUD_LEVEL_RATE, 1);
                    put32(c, this + AUD_LEVEL_COUNT, 2);
                    c.bus.write8(this + AUD_SPEECH_LEVELS, 40);
                    put32(c, UNWIND_BASE + 4 * I_MODE, 1);
                }
                if seed == 298 {
                    // Force the path into SetDuckGain and unwind there.
                    put32(c, this + AUD_PLAYING, 0);
                    put32(c, this + AUD_STEP_STATE, 0);
                    put32(c, UNWIND_BASE + 4 * U_DUCK, 1);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UpdateMixRamp. -----------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_update_mix_ramp_boundary() {
        // Branches: idle (dirty 0); ramping with each channel idle (delta equal to zero,
        // including -0/denormal), rising or falling arriving (clamped, delta cleared) and not
        // arriving (dirty set), edge floats in the compares/multiply; the ten master outputs.
        fakes::boundary_mapped(
            new_update_mix_ramp,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_87f8);
                let this = DATA + 0x20000;
                c.g[A0][0] = sx(this);
                put32(
                    c,
                    this + MIX_DIRTY,
                    if seed % 9 == 0 { 0 } else { r.next_u32() | 1 },
                );
                for i in 0..MIX_CHANNELS {
                    let (cur, target, delta) = if seed % 5 == 0 {
                        let cur = if r.next_u32() % 4 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(2.0)
                        };
                        let target = if r.next_u32() % 4 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(2.0)
                        };
                        let delta = match r.next_u32() % 8 {
                            0 => 0.0f32.to_bits(),
                            1 => 0x8000_0000,
                            2 => 1,
                            3 => 0.05f32.to_bits(),
                            4 => (-0.05f32).to_bits(),
                            5 => 1.0f32.to_bits(),
                            6 => (-1.0f32).to_bits(),
                            _ => r.edge_f32(),
                        };
                        (cur, target, delta)
                    } else {
                        match (i + seed) % 5 {
                            0 => (0.5f32.to_bits(), 1.0f32.to_bits(), 1.0f32.to_bits()),
                            1 => (1.0f32.to_bits(), 0.0f32.to_bits(), (-1.0f32).to_bits()),
                            2 => (0.0f32.to_bits(), 1.0f32.to_bits(), 0.05f32.to_bits()),
                            3 => (1.0f32.to_bits(), 0.0f32.to_bits(), (-0.05f32).to_bits()),
                            _ => (0.5f32.to_bits(), 0.5f32.to_bits(), 0x8000_0000),
                        }
                    };
                    put32(c, this + MIX_CUR + 4 * i, cur);
                    put32(c, this + MIX_CUR + MIX_TARGET_FROM_CUR + 4 * i, target);
                    put32(c, this + MIX_DELTA + 4 * i, delta);
                    put32(c, this + MIX_CHAN_SCALED - 4 + 0x10 * i, r.f32(2.0));
                    put32(c, this + MIX_CHAN_SCALED + 0x10 * i, r.next_u32());
                }
                put32(c, this + MIX_MASTER, r.f32(1.0));
                for k in 0..MIX_OUTPUTS {
                    let bits = if seed % 11 == 0 && k == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(1.0)
                    };
                    put32(c, GAME_GP.wrapping_add(GP_MIX_WEIGHTS + 4 * k), bits);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetRiderRatingTier. ------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_get_rider_rating_tier_boundary() {
        // Branches: ratings below 4, 4..7 and 8 up (signed whole-64, including negative/high-bit
        // values), noncanonical instance/interface/method results, vtable delta, unwinds at
        // GetInstance, GetInterface and GetOverallRating.
        fakes::boundary_mapped(
            new_rating_tier,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_9c18);
                let this = DATA + 0x20000;
                let rider = DATA + 0x21000;
                let ctrl_vt = DATA + 0x22000;
                c.g[A0][0] = if seed % 7 == 0 {
                    sx(this) | ((r.next_u32() as u64) << 32)
                } else {
                    sx(this)
                };
                c.g[A1][0] = if seed % 11 == 0 {
                    sx(rider) | ((r.next_u32() as u64) << 32)
                } else {
                    sx(rider)
                };
                set_ans(c, I_INSTANCE, r64(&mut r));
                set_ans(c, I_INTERFACE, r64(&mut r));
                let rating = match seed % 16 {
                    0 => 0u64,
                    1 => 3,
                    2 => 4,
                    3 => 7,
                    4 => 8,
                    5 => u64::MAX,
                    6 => 0x8000_0000_0000_0000,
                    7 => (1u64 << 32) | 8,
                    _ => r.next_u32() as u64,
                };
                set_ans(c, I_RATING, rating);
                put32(c, rider + RIDER_CONTROLLER, ctrl_vt);
                c.bus.write16(ctrl_vt + 0x38, (r.next_u32() & 0x7c) as u16);
                put32(c, ctrl_vt + 0x3c, 0x0014_dc80);
                if seed == 297 {
                    put32(c, UNWIND_BASE + 4 * I_INSTANCE, 1);
                }
                if seed == 296 {
                    put32(c, UNWIND_BASE + 4 * I_INTERFACE, 1);
                }
                if seed == 295 {
                    put32(c, UNWIND_BASE + 4 * I_RATING, 1);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetRiderListenerIndex. ----------------------------------------------------------------

    #[test]
    fn ssx_audio_system_get_rider_listener_index_boundary() {
        // Branches: outside the game; fixed flag off or on word zero/positive/unsigned-high-bit;
        // fixed index returned; one listener (0); two listeners with the position method
        // (vtable delta, noncanonical result) and IsCloserToSecondView; unwinds at each call.
        fakes::boundary_mapped(
            new_listener_index,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_8a20);
                let this = DATA + 0x20000;
                let rider = DATA + 0x21000;
                let vt = DATA + 0x22000;
                c.g[A0][0] = if seed % 13 == 0 {
                    sx(this) | ((r.next_u32() as u64) << 32)
                } else {
                    sx(this)
                };
                c.g[A1][0] = if seed % 17 == 0 {
                    sx(rider) | ((r.next_u32() as u64) << 32)
                } else {
                    sx(rider)
                };
                put32(
                    c,
                    rider + RLI_FIXED_FLAG,
                    [0u32, 1, 0x8000_0000][(seed % 3) as usize],
                );
                put32(
                    c,
                    rider + RLI_FIXED_ON,
                    [0u32, 1, 0xffff_ffff, 0x8000_0000][((seed / 3) % 4) as usize],
                );
                put32(c, rider + RLI_FIXED_INDEX, r.next_u32());
                put32(c, rider + RLI_POS_OBJECT, vt);
                c.bus.write16(vt + 0x28, (r.next_u32() & 0xfffc) as u16);
                put32(c, vt + 0x2c, 0x0014_dc80);
                let in_game = match seed % 7 {
                    0 => 0u64,
                    1 => 1,
                    2 => 1u64 << 32,
                    _ => 1 + (r.next_u32() & 3) as u64,
                };
                set_ans(c, I_IS_IN_GAME, in_game);
                let count = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => (1u64 << 32) | 1,
                    4 => u64::MAX,
                    _ => 1 + (r.next_u32() % 3) as u64,
                };
                set_ans(c, I_COUNT, count);
                set_ans(c, I_INSTANCE, r64(&mut r));
                let closer = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 1u64 << 32,
                    _ => r64(&mut r),
                };
                set_ans(c, I_CLOSER, closer);
                if seed == 297 {
                    put32(c, UNWIND_BASE + 4 * I_IS_IN_GAME, 1);
                }
                if seed == 296 {
                    put32(c, UNWIND_BASE + 4 * I_COUNT, 1);
                    set_ans(c, I_IS_IN_GAME, 1);
                    put32(c, rider + RLI_FIXED_FLAG, 0);
                }
                if seed == 295 {
                    put32(c, UNWIND_BASE + 4 * I_CLOSER, 1);
                    set_ans(c, I_IS_IN_GAME, 1);
                    put32(c, rider + RLI_FIXED_FLAG, 0);
                    set_ans(c, I_COUNT, 2);
                    set_ans(c, I_INSTANCE, sx(vt));
                }
                if seed == 294 {
                    put32(c, UNWIND_BASE + 4 * I_INSTANCE, 1);
                    set_ans(c, I_IS_IN_GAME, 1);
                    put32(c, rider + RLI_FIXED_FLAG, 0);
                    set_ans(c, I_COUNT, 2);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- View-range queries. -------------------------------------------------------------------

    fn fb(x: f32) -> u32 {
        x.to_bits()
    }

    fn fill_view_range(c: &mut Cpu, r: &mut Rng, seed: u32) -> (u32, u64) {
        let at = view_range_pos(seed);
        let random_case = seed % 4 == 0;
        let radius = if random_case {
            r.edge_f32()
        } else {
            match seed % 7 {
                0 => 0.0f32,
                1 => -1.0,
                2 => 0.5,
                3 => 1.0,
                4 => 2.0,
                5 => 0.25,
                _ => ((seed % 5) as f32 + 1.0) * 0.5,
            }
            .to_bits()
        };
        let pos = if random_case {
            [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
        } else {
            [fb(100.0), fb(-50.0), fb(200.0), fb(1.0)]
        };
        put_vec(c, at, pos);
        let count = match seed % 6 {
            0 => 0u32,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            _ => {
                if random_case {
                    (seed / 5) % 5
                } else {
                    (seed / 2) % 5
                }
            }
        }
        .min(4);
        for i in 0..4u32 {
            let v = if random_case {
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
            } else {
                let near = ((seed >> (i + 1)) & 1) == 0;
                let sign_x = if ((seed >> (i + 3)) & 1) == 0 {
                    1.0f32
                } else {
                    -1.0f32
                };
                let sign_z = if ((seed >> (i + 5)) & 1) == 0 {
                    1.0f32
                } else {
                    -1.0f32
                };
                let (dx, dz, dw) = if near {
                    (
                        0.25 * sign_x,
                        0.25 * sign_z,
                        if ((seed >> (i + 7)) & 1) == 0 {
                            0.0
                        } else {
                            0.25
                        },
                    )
                } else {
                    (500.0 * sign_x, 500.0 * sign_z, 0.0)
                };
                [
                    fb(100.0 + dx),
                    fb(-50.0 + 0.125 * sign_x),
                    fb(200.0 + dz),
                    fb(1.0 + dw),
                ]
            };
            put_vec(c, FIND_VIEWS + 16 * i, v);
        }
        let count_answer = if seed % 17 == 0 {
            0x8000_0000_0000_0000u64 | (seed as u64 & 0xffff)
        } else {
            count as u64
        };
        (radius, count_answer)
    }

    #[test]
    fn ssx_audio_find_view_in_range_boundary() {
        // Branches: no views / signed-negative count (0 < count fails); views near or far in
        // 4D (including w), first/middle/none in range; radius zero/negative/positive/edge;
        // unwinds at GetListenerCount and GetViewPos.
        fakes::boundary_mapped(
            new_find_view,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_8b40);
                c.g[A0][0] = if seed % 19 == 0 {
                    sx(FIND_THIS) | ((r.next_u32() as u64) << 32)
                } else {
                    sx(FIND_THIS)
                };
                c.g[A1][0] = sx(view_range_pos(seed));
                let (radius, count_answer) = fill_view_range(c, &mut r, seed);
                c.f[12] = radius;
                set_ans(c, I_COUNT, count_answer);
                if seed == 298 {
                    put32(c, UNWIND_BASE + 4 * I_COUNT, 1);
                }
                if seed == 297 {
                    put32(c, UNWIND_BASE + 4 * U_VIEW_POS, 1);
                }
                adopt_view_range_rider(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_is_any_view_in_range_boundary() {
        // Branches: no views / signed-negative count; near and ahead (true), near behind, far,
        // radius zero/negative/positive/edge; unwinds at GetListenerCount and GetViewPos.
        fakes::boundary_mapped(
            new_any_view,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_8c08);
                c.g[A0][0] = if seed % 19 == 0 {
                    sx(FIND_THIS) | ((r.next_u32() as u64) << 32)
                } else {
                    sx(FIND_THIS)
                };
                c.g[A1][0] = sx(view_range_pos(seed));
                let (radius, count_answer) = fill_view_range(c, &mut r, seed);
                c.f[12] = radius;
                set_ans(c, I_COUNT, count_answer);
                if seed == 298 {
                    put32(c, UNWIND_BASE + 4 * I_COUNT, 1);
                }
                if seed == 297 {
                    put32(c, UNWIND_BASE + 4 * U_VIEW_POS, 1);
                }
                adopt_view_range_rider(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetViewPos. ---------------------------------------------------------------------------

    #[test]
    fn ssx_audio_get_view_pos_boundary() {
        // Whole-64 index forwarded as both a0 and a1; GetView's answer low word sign-extended
        // with +0x20; noncanonical answers; unwind at GetView.
        fakes::boundary_mapped(
            new_view_pos,
            100,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_8ac0);
                let idx = if seed % 3 == 0 {
                    r64(&mut r)
                } else {
                    sx(seed % 4)
                };
                c.g[A0][0] = r64(&mut r);
                c.g[A1][0] = idx;
                let answer = match seed % 5 {
                    0 => sx(DATA + 0x20000),
                    1 => r64(&mut r),
                    2 => sx(0x7fff_fff0),
                    3 => sx(0x8000_0000),
                    _ => r64(&mut r),
                };
                set_ans(c, I_VIEW, answer);
                if seed == 97 {
                    put32(c, UNWIND_BASE + 4 * I_VIEW, 1);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StopByCallback. -----------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_stop_by_callback_boundary() {
        // The monitor chain (this+0x118 -> holder word -> object +0x1d8) and a whole-64 pair,
        // including zero and noncanonical halves; unwind at StopByCallback.
        fakes::boundary_mapped(
            new_stop_by_callback,
            100,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_5f80);
                let this = DATA + 0x20000;
                let holder = DATA + 0x21000;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => (1u64 << 40) | (r.next_u32() as u64),
                    _ => r64(&mut r),
                };
                put32(c, this + AUD_STREAM_BASE, holder);
                let object = match seed % 5 {
                    0 => sx(0x8000_0000),
                    1 => sx(0xffff_ffff),
                    _ => sx(DATA + 0x22000) | ((r.next_u32() as u64) << 32),
                };
                c.bus.write64(holder, object);
                if seed == 97 {
                    put32(c, UNWIND_BASE + 4 * U_STOP, 1);
                }
                adopt_vbases_on(c, seed, &[this + AUD_STREAM_BASE, holder]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PlayStream. ---------------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_play_stream_boundary() {
        // Branches: queue negative / nonnegative whole-64 handles; push defaults and copy;
        // radius positive / zero-negative with engine default and 100; target zero / nonzero
        // (IsCloser result stored); NULL/nonzero interface, two-player flag, engine and replay
        // checks (mirror pan/side from a6/a8); AddInstance zero / nonzero (GetStream, SetStream);
        // unwinds at queue, memset, SetRadiusVanish, AddInstance and SetStream.
        fakes::boundary_mapped(
            new_play_stream,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_54f8);
                fill(c, &mut r, PS_SELF, 0x120 / 4);
                fill(c, &mut r, PS_BANK + SND_OPTS_OFFSET_IN_BANK, 0xc0 / 4);
                fill(c, &mut r, PS_ARRAYS, 0x400 / 4);
                fill(c, &mut r, PS_DESCS, 0x40);
                put32(c, PS_SELF + AUD_STREAM_BASE, PS_VB);
                put32(c, PS_VB, PS_BANK);
                put32(c, PS_OPTS + SND_OPTS_M_CURRENT, PS_DESCS);
                let fields = [
                    SND_OPTS_M_POS_STATIC,
                    SND_OPTS_M_BASE_VOL,
                    SND_OPTS_M_VOL_CONTROL,
                    SND_OPTS_M_PTR,
                    SND_OPTS_M_VIEWPORT,
                    SND_OPTS_M_VANISH,
                    SND_OPTS_M_RADIUS,
                    SND_OPTS_M_DELAY,
                    SND_OPTS_M_EXTERNAL_VOL,
                    SND_OPTS_M_MAP_TO_MAX_VOL,
                    SND_OPTS_M_CLOSE_ON_END,
                    SND_OPTS_M_TWO_PLAYER_PAN,
                    SND_OPTS_M_TWO_PLAYER_SIDE,
                ];
                for (i, off) in fields.into_iter().enumerate() {
                    put32(c, PS_OPTS + off, PS_ARRAYS + 0x40 * i as u32);
                }
                put32(c, PS_OPTS + 0x1c, r.next_u32() % 3);

                c.g[A0][0] = if seed % 11 == 0 {
                    sx(PS_SELF) | ((r.next_u32() as u64) << 32)
                } else {
                    sx(PS_SELF)
                };
                c.g[A1][0] = r64(&mut r);
                c.g[A2][0] = r64(&mut r);
                c.g[A3][0] = r64(&mut r);
                c.g[T0][0] = if seed % 3 == 0 { 0 } else { r64(&mut r) };
                c.g[T1][0] = r64(&mut r);
                c.g[T2][0] = r64(&mut r);
                c.g[T3][0] = if seed % 2 == 0 {
                    0
                } else if seed % 5 == 0 {
                    1u64 << 40
                } else {
                    r64(&mut r) | 1
                };
                c.f[12] = match seed % 8 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 0xbf80_0000,
                    3 => r.edge_f32(),
                    _ => r.f32(500.0) & 0x7fff_ffff,
                };
                c.bus.write32(crate::difftest::SP, r.next_u32());
                put32(
                    c,
                    GAME_GP.wrapping_add(GP_DEFAULT_RADIUS as u32),
                    r.edge_f32(),
                );
                c.bus.write8(
                    GP_TWO_PLAYER_FLAG as u32,
                    match seed % 7 {
                        0 => 0,
                        1 => 1,
                        2 => 3,
                        _ => 2,
                    },
                );

                let handle = match seed % 8 {
                    0 => u64::MAX,
                    1 => 0x0000_0000_ffff_ffff,
                    2 => 0x8000_0000_0000_0001,
                    3 => (1u64 << 40) | 3,
                    4 => (r.next_u32() % 50) as u64,
                    _ => r.next_u32() as u64,
                };
                set_ans(c, I_QUEUE, handle);
                set_ans(c, I_INSTANCE, r64(&mut r));
                set_ans(
                    c,
                    I_INTERFACE,
                    match seed % 4 {
                        0 => 0,
                        1 => 1u64 << 32,
                        2 => 1,
                        _ => r64(&mut r) | 1,
                    },
                );
                set_ans(
                    c,
                    I_REPLAY,
                    match seed % 3 {
                        0 => 0,
                        1 => 1,
                        _ => 1u64 << 40,
                    },
                );
                set_ans(c, I_CLOSER, r64(&mut r));
                set_ans(
                    c,
                    I_ADD_INSTANCE,
                    match seed % 5 {
                        0 => 0,
                        1 => 1u64 << 32,
                        2 => sx(PS_INSTANCE),
                        _ => r64(&mut r) | 1,
                    },
                );
                set_ans(c, I_GET_STREAM, r64(&mut r));

                if seed == 299 {
                    put32(c, UNWIND_BASE + 4 * I_QUEUE, 1);
                }
                if seed == 298 {
                    set_ans(c, I_QUEUE, 5);
                    put32(c, UNWIND_BASE + 4 * U_RADIUS, 1);
                }
                if seed == 297 {
                    set_ans(c, I_QUEUE, 5);
                    put32(c, UNWIND_BASE + 4 * I_ADD_INSTANCE, 1);
                }
                if seed == 296 {
                    set_ans(c, I_QUEUE, 5);
                    set_ans(c, I_ADD_INSTANCE, sx(PS_INSTANCE));
                    put32(c, UNWIND_BASE + 4 * U_SET_STREAM, 1);
                }
                if seed == 295 {
                    set_ans(c, I_QUEUE, 5);
                    put32(c, UNWIND_BASE + 4 * U_MEMSET, 1);
                }
                adopt_vbases_on(c, seed, &[PS_SELF + AUD_STREAM_BASE, PS_VB]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
