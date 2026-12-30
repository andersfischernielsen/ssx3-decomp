//! `soundsys_14` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-14`): the crowd
//! pitch-bend updater, the rider speed-volume and edge/surface curve helpers, the wipeout crowd
//! reaction, boost-tick reset, speech category/voice/speech-state queries and the rider-say
//! 2077 line, plus the two wipeout-loop stop wrappers.
//!
//! The audio system, its speech system, riders, crowd table, bank monitor and the `.rodata`
//! audio curves stay in guest RAM at their game addresses and layout because other areas and
//! register-level callees still read them; fields are accessed through named offsets below.
//! Every callee stays a `gcall` (or full-register `call_ptr` where the old body forwards whole
//! 64-bit argument registers) by address so the call logs match the generated bodies' (same-unit
//! calls included).
//!
//! Floats: all FPU arithmetic goes through `FpuF32` in the exact operation order of the twin
//! (pitch-bend time/curve, edge-loop level smoothing, curve outputs and 4096 pitch scale), and
//! the VU0 length reduction of `SSXAudioSystem_GetRiderSpeedVolume` is `VuF32` math in the old
//! VU0 operation order (`vmul`, `adda`/`madda`/`madd` with `vf6.x = 1.0`, `vsqrt`), bit for bit,
//! with the VF registers, `ACC.x` and `Q` it wrote left in VU0 as the old body leaves them. The edge-loop curve
//! buffers (two 0x28-byte `.rodata` curves) are copied with the old unaligned `ldl`/`ldr`
//! pairs into a stack scratch buffer lent to `Audio_EvalCurve5`; the scratch is not read back
//! by typed code.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent curve buffers), the stale argument registers the old bodies leave behind for
//! callees that ignore them, the `cfc2` copy of `Q` in `v1` and the VU0 MAC/status flags of
//! `GetRiderSpeedVolume`, and the `v0` leftovers of void functions. Kernel services: none.

use crate::board_loops::LoopOutput;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, mul4, vu0_scratch};
use crate::sound_state::{BankMonitorInstance, CrowdInstance};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Rider, read_rider, with_rider};
use ssx3_game_base::scratch;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const AUDIO_EVAL_CURVE5: u32 = 0x0029_0b58;
const CALC_SURFACE_LOOP_GROUP1: u32 = 0x0029_3740;
const SET_FADE_MODE: u32 = 0x0028_7f00;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `CrowdAudio`: pitch-bend curve index (`+0x184`) and time left (`+0x188`).
#[cfg(test)]
const BEND_CURVE: u32 = 0x184;
#[cfg(test)]
const BEND_TIME: u32 = 0x188;
/// `gp + 0x608` points at the crowd sound table; entries are 0x54 bytes and the bend fields
/// start 0x1c into an entry (`+0x48` fall, `+0x4c` rise, `+0x50` depth).
const CROWD_TABLE_GP: u32 = 0x608;
const CROWD_ENTRY_SIZE: u32 = 0x54;
const CROWD_ENTRY_BEND: u32 = 0x1c;
const BEND_FALL: u32 = 0x48;
const BEND_RISE: u32 = 0x4c;
const BEND_DEPTH: u32 = 0x50;

/// `BankMonitorInstance`: sound handle at `+4`.
#[cfg(test)]
const VOICE_HANDLE: u32 = 4;
/// `Rider`: the audio object with the virtual methods (`+0x6c0`, `cBeing`, left in guest RAM).
const RIDER_AUDIO: u32 = 0x6c0;
const CAPSULE_CHANNEL_PITCH: u32 = 0x5fe8;

/// `SSXAudioSystem`: the stream system's virtual-base word (`cMusicSys::_vb$10cStreamSys`,
/// `+0x118`, read with `audio_vbase`; the stream system's own `_vb$12cBankManager` with `vbase`),
/// the speech subobject (`+0x5560`), the category gain table (`+0x5730`) and current speech
/// category (`+0x5738`), plus the edge-loop levels (`+0x5990`) and the two remote/surface level
/// tables.
#[cfg(test)]
const AUDIO_SOUND_ROOT: u32 = SsxAudio::MUSIC_SYS_VBASE;
const AUDIO_SPEECH: u32 = 0x5560;
const AUDIO_CATEGORY_GAIN: u32 = 0x5730;
#[cfg(test)]
const AUDIO_CATEGORY: u32 = 0x5738;
const EDGE_LEVELS: u32 = 0x5990;
const BANK_MONITOR_OFFSET: u32 = 0x1d8;
#[cfg(test)]
const INSTANCE_ID: u32 = 0x80;

/// `.rodata` five-point curves (`AudioTable`: five times at +0, five values at +0x14).
const AECT_TABLE: u32 = 0x0044_5898;
const AECT_CURVE_SIZE: u32 = 0x28;
const EDGE_VOLUME_CURVE: u32 = 0x0048_2cb8;
const EDGE_PITCH_CURVE: u32 = 0x0048_2ce0;

/// `gp`-relative constants.
const GP_CROWD_TABLE: u32 = CROWD_TABLE_GP;
const GP_EDGE_THRESHOLD: u32 = 0x45b0;
const GP_WIPEOUT_SPLIT: u32 = 0x45a0;
const GP_FADE_A: u32 = 0x457c;
const GP_FADE_B: u32 = 0x4578;
const GP_RADIUS: u32 = 0x5e8;
const GP_POST_HOOK: u32 = 0x173c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// `call_ptr` with all four argument registers forwarded whole 64-bit, returning the full
/// 64-bit `v0` of the callee.
fn call_full(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

/// A float of the crowd bend table (`gp + 0x608` points at the audio system, whose `crowd_data`
/// the voice reads): peeked where it is read, as the table may be a typed object.
fn crowd_bend(c: &mut Cpu, at: u32) -> FpuF32 {
    c.peek_at(&[at], |c| rdf(c, at))
}

/// `levels[index]`, the last edge level of the edge loop (`last_carve_edging`, the ten floats at
/// `this + 0x5990`; an index past them stays a guest read).
fn edge_level(c: &mut Cpu, this: u32, index: u32, at: u32) -> FpuF32 {
    match read_audio(c, this, |a| {
        a.last_carve_edging.get(index as usize).map(|v| v.to_bits())
    }) {
        Some(bits) => FpuF32(bits),
        None => rdf(c, at),
    }
}

/// Set `levels[index]` (see [`edge_level`]).
fn set_edge_level(c: &mut Cpu, this: u32, index: u32, at: u32, v: FpuF32) {
    let typed = with_audio(c, this, |a| {
        a.last_carve_edging
            .get_mut(index as usize)
            .map(|slot| *slot = f32::from_bits(v.0))
    });
    if typed.is_none() {
        c.bus.write32(at, v.0);
    }
}

// --- CrowdAudio_UpdatePitchBend. ---------------------------------------------------------------

/// `void CrowdAudio_UpdatePitchBend(CrowdAudio* self, BankMonitorInstance* voice, float dt)`
/// (0x2a68b0): a voice whose handle is negative is reset; otherwise, while the bend time left
/// is positive, count it down by `dt` and set the voice's pitch bend from the curve (rising
/// while `left <= rise`, falling past it; centre `0x40` when no time remains).
pub fn crowd_audio_update_pitch_bend(c: &mut Cpu, self_: u32, voice: u32, dt: FpuF32) -> R<()> {
    let handle = sx(c.read_object::<BankMonitorInstance, _>(voice, |i| i.handle));
    if (handle as i64) < 0 {
        crate::streamsys::call_bank_monitor_instance_reset(c, voice)?;
        return Ok(());
    }
    let time = FpuF32(c.read_object::<CrowdInstance, _>(self_, |i| i.volume));
    if time.le(FpuF32::ZERO) {
        return Ok(());
    }
    let curve = c.read_object::<CrowdInstance, _>(self_, |i| i.cheer_kind);
    let left = time - dt;
    let g = gp(c);
    let table = rd32(c, g.wrapping_add(GP_CROWD_TABLE));
    c.object::<CrowdInstance>(self_).volume = left.0;
    c.f[12] = left.0;
    let bend = table
        .wrapping_add(curve.wrapping_mul(CROWD_ENTRY_SIZE))
        .wrapping_add(CROWD_ENTRY_BEND);
    let rise = crowd_bend(c, bend.wrapping_add(BEND_RISE));
    let scaled = if rise.lt(left) {
        let over = left - rise;
        let fall = crowd_bend(c, bend.wrapping_add(BEND_FALL));
        let depth = crowd_bend(c, bend.wrapping_add(BEND_DEPTH));
        let remaining = fall - over;
        Some((depth * remaining).div(fall))
    } else if FpuF32::ZERO.lt(left) {
        let depth = crowd_bend(c, bend.wrapping_add(BEND_DEPTH));
        Some((depth * left).div(rise))
    } else {
        None
    };
    let mut pitch = 0x40u32;
    if let Some(v) = scaled {
        pitch = (v.to_i32() as u32).wrapping_add(0x40);
    }
    let handle = c.read_object::<BankMonitorInstance, _>(voice, |i| i.handle);
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    ssx3_game_sys::snd_chan::call_set_pitch_bend(c, handle, pitch)?;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(())
}

// --- SSXAudioSystem_GetRiderSpeedVolume. -------------------------------------------------------

/// `int SSXAudioSystem_GetRiderSpeedVolume(void* self, Rider* rider)` (0x290c40): the rider
/// physics object's virtual speed vector, its length (the old VU0 sequence over all four lanes,
/// then `vsqrt`) into `f12`, curve table 3 at that speed and the truncated value clamped to
/// 0..127.
///
/// VU0 is left as the old body leaves it at the curve call: `vf3` the speed vector, `vf4`,
/// `vf6.x` and `ACC.x` the steps of its squared length, `Q` the length.
pub fn ssx_audio_system_get_rider_speed_volume(c: &mut Cpu, rider: u32) -> R<u64> {
    let audio = rider.wrapping_add(RIDER_AUDIO);
    let vt = rd32(c, audio);
    let delta = c.lh(vt.wrapping_add(0x10)) as u32;
    let func = rd32(c, vt.wrapping_add(0x14));
    let recv = audio.wrapping_add(delta);
    let speed_vec = gcall(c, func, [recv, audio])?;
    let v = c.peek_at(&[speed_vec], |c| Addr(speed_vec & !0xf).read_vec4(c));
    let speed = speed_length(v);
    vu0_scratch::set_vf(c, 3, 0b1111, v);
    speed.leave(c);
    call_audio_eval_curve_table(c, 3, speed.q.0)?;
    let raw = FpuF32(c.f[0]).to_i32();
    Ok(raw.clamp(0, 127) as u64)
}

/// The steps of the old VU0 length sequence on `vf3`: `vf6.x = vf0.x + vf0.w` (1.0), `vf4 =
/// vf3 * vf3`, `ACC.x = vf4.x + vf4.y`, `ACC.x += vf6.x * vf4.z`, `vf4.x = ACC.x + vf6.x *
/// vf4.w`, `Q = sqrt(vf4.x)`.
#[derive(Clone, Copy)]
struct VuLength {
    /// `vf6.x`.
    one: VuF32,
    /// `vf4`: the lane squares, with their sum in x.
    prod: Vec4,
    /// `ACC.x`.
    acc: VuF32,
    /// `Q`: the length.
    q: VuF32,
}

impl VuLength {
    /// Leave `vf4`, `vf6.x`, `ACC.x` and `Q` as the old sequence does.
    fn leave(&self, c: &mut Cpu) {
        vu0_scratch::set_vf(c, 4, 0b1111, self.prod);
        vu0_scratch::set_vf(c, 6, 0b1000, x_lane(self.one));
        vu0_scratch::set_acc(c, 0b1000, x_lane(self.acc));
        vu0_scratch::set_q(c, self.q);
    }
}

/// The length of `v` over all four lanes in the old VU0 order.
fn speed_length(v: Vec4) -> VuLength {
    let one = VuF32::ZERO + VuF32::ONE;
    let [x, y, z, w] = mul4([v.x, v.y, v.z, v.w], [v.x, v.y, v.z, v.w]);
    let acc = VuF32::madd(x + y, one, z);
    let sum = VuF32::madd(acc, one, w);
    VuLength {
        one,
        prod: Vec4 { x: sum, y, z, w },
        acc,
        q: VuF32::sqrt(sum),
    }
}

/// A vector with `x` in its x lane (for a write of the x lane alone).
fn x_lane(x: VuF32) -> Vec4 {
    Vec4 {
        x,
        ..Vec4::default()
    }
}

// --- SSXAudioSystem_CalcSurfaceLoopRemoteGroup1. -----------------------------------------------

/// `void SSXAudioSystem_CalcSurfaceLoopRemoteGroup1(SSXAudioSystem* self, Rider* rider,
/// int* volume, int* pitch)` (0x293b70): forwarding wrapper to
/// `SSXAudioSystem_CalcSurfaceLoopGroup1` (0x293740) with the same four arguments.
pub fn ssx_audio_system_calc_surface_loop_remote_group1(c: &mut Cpu, a: [u64; 4]) -> R<()> {
    call_full(c, CALC_SURFACE_LOOP_GROUP1, a)?;
    Ok(())
}

// --- SSXAudioSystem_CalcEdgeLoopGroup1. --------------------------------------------------------

/// `void SSXAudioSystem_CalcEdgeLoopGroup1(SSXAudioSystem* self, Rider* rider, int* volume,
/// int* pitch)` (0x293dc0): the group-1 board-edge loop level from the rider's factors
/// (`+0x750 + +0x754`, times `speed * 10` under the 0.1 threshold), the edge index from the
/// rider audio virtual (slot 0x38), a jump adjustment (half falling, an eighth rising) past the
/// threshold, the level stored in `self+0x5990[index]`, and the two `.rodata` curves evaluated
/// for volume and pitch.
pub fn ssx_audio_system_calc_edge_loop_group1(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    volume: u32,
    pitch: u32,
) -> R<()> {
    let mut out = LoopOutput::words(volume, pitch);
    edge_loop_group1(c, this, rider, &mut out)
}

/// The two curves lent to `Audio_EvalCurve5`: the volume curve at `+0`, the pitch curve at
/// `+0x30` (the old frame's offsets).
const EDGE_CURVES_BYTES: u32 = 0x60;

/// The body of [`ssx_audio_system_calc_edge_loop_group1`] over either kind of output.
pub(crate) fn edge_loop_group1(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    out: &mut LoopOutput<'_>,
) -> R<()> {
    let g = gp(c);
    let threshold = rdf(c, g.wrapping_sub(GP_EDGE_THRESHOLD));
    let (speed, level_b, level_a, pressure) = read_rider(c, rider, |x| {
        (
            FpuF32::from_f32(x.audio_speed),
            FpuF32::from_f32(x.audio_edging),
            FpuF32::from_f32(x.audio_braking),
            FpuF32::from_f32(x.audio_pressure),
        )
    });
    let quiet = speed.lt(threshold);
    let mut level = level_b + level_a;
    if quiet {
        let scaled = level * speed;
        level = scaled * FpuF32(0x4120_0000);
    }
    let audio = rider.wrapping_add(RIDER_AUDIO);
    let vt = rd32(c, audio);
    let delta = c.lh(vt.wrapping_add(0x38)) as u32;
    let func = rd32(c, vt.wrapping_add(0x3c));
    let recv = audio.wrapping_add(delta);
    c.f[12] = speed.0;
    let [volume, pitch] = out.pointers();
    let index = gcall(c, func, [recv, audio, volume as u32, pitch as u32])?;
    let levels_at = this
        .wrapping_add(EDGE_LEVELS)
        .wrapping_add(index.wrapping_shl(2));
    let prev = edge_level(c, this, index, levels_at);
    let diff = prev - level;
    let dist = diff.abs();
    if threshold.lt(dist) {
        if level.lt(prev) {
            let step = (prev - level) * FpuF32(0x3f00_0000);
            level = prev - step;
        } else if prev.lt(level) {
            let step = (level - prev) * FpuF32(0x3e00_0000);
            level = prev + step;
        }
    }
    set_edge_level(c, this, index, levels_at, level);
    scratch::lend(c, EDGE_CURVES_BYTES, |c, base| -> R<()> {
        for i in 0..5u32 {
            let off = 8 * i;
            let v = Addr(EDGE_VOLUME_CURVE.wrapping_add(off)).read_u64_unaligned(c);
            Addr(base.wrapping_add(off)).write_u64_unaligned(c, v);
        }
        for i in 0..5u32 {
            let off = 8 * i;
            let v = Addr(EDGE_PITCH_CURVE.wrapping_add(off)).read_u64_unaligned(c);
            Addr(base.wrapping_add(0x30 + off)).write_u64_unaligned(c, v);
        }
        let a2_lane = Addr(EDGE_PITCH_CURVE.wrapping_add(0x10)).read_u64_unaligned(c);
        // The game copies the curve's fourth doubleword through `v0`, which the evaluator leaves.
        c.g[V0][0] = Addr(EDGE_PITCH_CURVE.wrapping_add(0x18)).read_u64_unaligned(c);
        c.f[12] = level.0;
        call_full(
            c,
            AUDIO_EVAL_CURVE5,
            [base as u64, 0x0048_0000, a2_lane, 0x0048_2ce0],
        )?;
        let vol = FpuF32(c.f[0]).to_i32() as u32;
        out.set_volume(c, vol);
        let pitch_table = base.wrapping_add(0x30);
        c.f[12] = pressure.0;
        call_full(
            c,
            AUDIO_EVAL_CURVE5,
            [pitch_table as u64, 0x0048_0000, a2_lane, 0x0048_2ce0],
        )?;
        let scaled = FpuF32(c.f[0]) * FpuF32(0x4580_0000);
        c.f[0] = scaled.0;
        let pitch_value = scaled.to_i32() as u32;
        out.set_pitch(c, pitch_value);
        Ok(())
    })
}

// --- SSXAudioSystem_PlayWipeoutCrowdReaction. --------------------------------------------------

/// `void SSXAudioSystem_PlayWipeoutCrowdReaction(SSXAudioSystem* sys, Rider* rider, float v)`
/// (0x2961f0): when the rider is the followed one, play the crowd reaction for the wipeout
/// magnitude in `f12` (silenced/anticipate, 0, 1 or 2 by the 0.25 and `.lit4` split) and reset
/// the music fade-in.
pub fn ssxaudiosystem_play_wipeout_crowd_reaction(
    c: &mut Cpu,
    sys: u32,
    rider: u64,
    v: FpuF32,
) -> R<()> {
    let rider_lo = rider as u32;
    let replay = crate::audio_update::call_is_replay_playing(c)?;
    let mut voice = 0xffff_ffffu32;
    if replay == 0 {
        let (human, local, view) =
            read_rider(c, rider_lo, |x| (x.is_human, x.is_local, x.view_index));
        if human != 0 && local != 0 {
            voice = view as u32;
        }
    } else {
        voice = 0;
    }
    let found = crate::audio_update::call_find_rider(c, voice)?;
    if sx(found) != rider {
        return Ok(());
    }
    let abs_v = FpuF32(v.0 & 0x7fff_ffff);
    c.f[12] = abs_v.0;
    if abs_v.le(FpuF32::ZERO) {
        crate::soundsys_7::call_crowd_audio_stop_anticipate(c, sys, voice)?;
        crate::bankmanager_4::call_ssx_audio_system_reset_music_fade_in(c, sys, rider_lo)?;
        return Ok(());
    }
    if abs_v.lt(FpuF32(0x3e80_0000)) {
        crate::soundsys_7::call_crowd_audio_play_fall(c, sys, 0, voice)?;
    } else {
        let g = gp(c);
        let split = rdf(c, g.wrapping_sub(GP_WIPEOUT_SPLIT));
        if abs_v.lt(split) {
            crate::soundsys_7::call_crowd_audio_play_fall(c, sys, 1, voice)?;
        } else {
            crate::soundsys_7::call_crowd_audio_play_fall(c, sys, 2, voice)?;
        }
    }
    crate::bankmanager_4::call_ssx_audio_system_reset_music_fade_in(c, sys, rider_lo)?;
    Ok(())
}

// --- SSXAudioSystem_ResetBoostTickPitch. -------------------------------------------------------

/// `void SSXAudioSystem_ResetBoostTickPitch(CpuManager* manager, Rider* rider)` (0x29ab08):
/// when both rider tick enables are set, write pitch `0x1000` to the channel's manager
/// halfword.
pub fn ssx_audio_system_reset_boost_tick_pitch(c: &mut Cpu, manager: u32, rider: u32) -> R<()> {
    let (human, local, view) = read_rider(c, rider, |x| (x.is_human, x.is_local, x.view_index));
    if human != 0 && local != 0 {
        let channel = view as u32;
        let at = manager
            .wrapping_add(channel.wrapping_shl(1))
            .wrapping_add(CAPSULE_CHANNEL_PITCH);
        let typed = with_audio(c, manager, |a| {
            a.boost_bar_pitch_mult
                .get_mut(channel as usize)
                .map(|slot| *slot = 0x1000)
        });
        if typed.is_none() {
            c.sh(at, 0x1000);
        }
    }
    Ok(())
}

// --- SSXAudioSystem_GetSpeechCategory. ---------------------------------------------------------

/// `int SSXAudioSystem_GetSpeechCategory(SSXAudioSystem* self, int flag, const char* name)`
/// (0x29eee0): when `flag` is zero, classify the speech name into DJ (`DJ_` with the sound
/// module present: 2, else 0xB), PA (`PA_`: 3), Arcade (`Arcade`: 0xA) or other (4), store it
/// at `self+0x5738` and return the stored word; otherwise return -1 without storing.
pub fn ssxaudiosystem_get_speech_category(c: &mut Cpu, this: u32, flag: u64, name: u32) -> R<u64> {
    if flag != 0 {
        return Ok(0xffff_ffff_ffff_ffff);
    }
    let b0 = c.lbu(name) as u32;
    let mut category = 4u32;
    if b0 == b'D' as u32
        && c.lb(name.wrapping_add(1)) == b'J' as i64 as u64
        && c.lb(name.wrapping_add(2)) == b'_' as i64 as u64
    {
        let has_module = crate::asyncsys::call_ssx_audio_system_is_in_game(c)?;
        category = if has_module == 0 { 0xb } else { 2 };
    } else if b0 == b'P' as u32
        && c.lb(name.wrapping_add(1)) == b'A' as i64 as u64
        && c.lb(name.wrapping_add(2)) == b'_' as i64 as u64
    {
        category = 3;
    } else if b0 == b'A' as u32
        && c.lb(name.wrapping_add(1)) == b'r' as i64 as u64
        && c.lb(name.wrapping_add(2)) == b'c' as i64 as u64
        && c.lb(name.wrapping_add(3)) == b'a' as i64 as u64
        && c.lb(name.wrapping_add(4)) == b'd' as i64 as u64
        && c.lb(name.wrapping_add(5)) == b'e' as i64 as u64
    {
        category = 0xa;
    }
    with_audio(c, this, |a| a.speech_volume_id = category as i32);
    Ok(sx(read_audio(c, this, |a| a.speech_volume_id) as u32))
}

// --- SSXAudioSystem_GetGruntVoice. -------------------------------------------------------------

/// `int SSXAudioSystem_GetGruntVoice(SSXAudioSystem* self, Rider* rider)` (0x29f378): the
/// grunt voice for the rider's character kind (kinds 14/16/21 -> 6, kind 0 -> the rider's
/// character voice, anything else -> 7).
pub fn ssx_audio_system_get_grunt_voice(c: &mut Cpu, rider: u32) -> R<u64> {
    ssx3_game_ai::rider_16::call_rider_get_player_character_info(c, rider)?;
    let kind = c.g[V0][0] as i64;
    if kind == 14 {
        return Ok(6);
    }
    if kind < 15 {
        if kind == 0 {
            ssx3_game_ai::rider_16::call_rider_get_character(c, rider)?;
            return Ok(c.g[V0][0]);
        }
        return Ok(7);
    }
    if kind == 16 || kind == 21 {
        return Ok(6);
    }
    Ok(7)
}

// --- SSXAudioSystem_StopCharacterSpeech. -------------------------------------------------------

/// `int SSXAudioSystem_StopCharacterSpeech(SSXAudioSystem* self, int id)` (0x2a1028): stop the
/// speech instance carrying `id`; 1 when there is no current request or the instance was
/// stopped, 0 when there is no voice or the voice belongs to another id.
pub fn ssx_audio_system_stop_character_speech(c: &mut Cpu, this: u32, id: u64) -> R<u64> {
    let speech = this.wrapping_add(AUDIO_SPEECH);
    let slot = crate::bankmonitor_2::call_speech_system_get_instance_stream_slot(c, speech, 0)?;
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    crate::streamsys_2::call_stream_array_get_current_request(c, root, slot)?;
    let request_full = c.g[V0][0];
    if (request_full as i64) < 0 {
        return Ok(1);
    }
    let request = request_full as u32;
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let sound = vbase(c, root);
    let bm = sound.wrapping_add(BANK_MONITOR_OFFSET);
    let instance = crate::bank_lookup::call_bank_monitor_find_instance(c, bm, request, 3)?;
    if instance != 0 {
        let voice_id = sx(c.read_object::<BankMonitorInstance, _>(instance, |i| i.owner));
        if voice_id != id {
            return Ok(0);
        }
        ssx3_game_fe::menu_audio_support::call_stop_speech_adapter(c, speech, 0)?;
        return Ok(1);
    }
    Ok(0)
}

// --- SSXAudioSystem_IsCharacterSpeaking. -------------------------------------------------------

/// `int SSXAudioSystem_IsCharacterSpeaking(SSXAudioSystem* self, int id)` (0x2a10c0): 1 when the
/// speech stream slot's current request has a voice whose id equals `id`.
pub fn ssx_audio_system_is_character_speaking(c: &mut Cpu, this: u32, id: u64) -> R<u64> {
    let speech = this.wrapping_add(AUDIO_SPEECH);
    let slot = crate::bankmonitor_2::call_speech_system_get_instance_stream_slot(c, speech, 0)?;
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    crate::streamsys_2::call_stream_array_get_current_request(c, root, slot)?;
    let request_full = c.g[V0][0];
    if (request_full as i64) < 0 {
        return Ok(0);
    }
    let request = request_full as u32;
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let sound = vbase(c, root);
    let bm = sound.wrapping_add(BANK_MONITOR_OFFSET);
    let instance = crate::bank_lookup::call_bank_monitor_find_instance(c, bm, request, 3)?;
    if instance == 0 {
        return Ok(0);
    }
    let voice_id = sx(c.read_object::<BankMonitorInstance, _>(instance, |i| i.owner));
    Ok(if (voice_id ^ id) == 0 { 1 } else { 0 })
}

// --- Audio_EvalCurveTable. ---------------------------------------------------------------------

/// `float Audio_EvalCurveTable(int i, float x)` (0x290c10): evaluate the five-point curve at
/// `&D_00445898[i]` (0x28 bytes each) at `x` in `f12` through `Audio_EvalCurve5`.
pub fn audio_eval_curve_table(c: &mut Cpu, i: u32, x: FpuF32) -> R<FpuF32> {
    let at = i.wrapping_mul(AECT_CURVE_SIZE).wrapping_add(AECT_TABLE);
    crate::soundsys::call_audio_eval_curve5(c, at, x.0)?;
    Ok(FpuF32(c.f[0]))
}

// --- SSXAudioSystem_StopWipeoutLoop / _2. ------------------------------------------------------

/// Stop one wipeout loop handle on the bank monitor with a 0.75 s fade and mark it unused.
fn stop_wipeout_loop(c: &mut Cpu, rider: u32, second: bool) -> R<()> {
    let handle_of = |x: &Rider| {
        if second {
            x.wipeout_tumble_handle
        } else {
            x.wipeout_slide_handle
        }
    };
    if read_rider(c, rider, handle_of) < 0 {
        return Ok(());
    }
    let instance = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let root = audio_vbase(c, instance, SsxAudio::MUSIC_SYS_VBASE);
    let handle = read_rider(c, rider, handle_of) as u32;
    let sound = vbase(c, root);
    c.f[12] = 0x3f40_0000;
    let bm = sound.wrapping_add(BANK_MONITOR_OFFSET);
    crate::bank_lookup::call_bank_monitor_stop_handle(c, bm, handle, 1, c.f[12])?;
    with_rider(c, rider, |x| {
        if second {
            x.wipeout_tumble_handle = -1;
        } else {
            x.wipeout_slide_handle = -1;
        }
    });
    Ok(())
}

/// `void SSXAudioSystem_StopWipeoutLoop(unused, Rider* rider)` (0x296e20): stop the rider's
/// first wipeout loop (`+0x774`).
pub fn ssx_audio_system_stop_wipeout_loop(c: &mut Cpu, rider: u32) -> R<()> {
    stop_wipeout_loop(c, rider, false)
}

/// `void SSXAudioSystem_StopWipeoutLoop2(unused, Rider* rider)` (0x297438): stop the rider's
/// second wipeout loop (`+0x778`).
pub fn ssx_audio_system_stop_wipeout_loop_2(c: &mut Cpu, rider: u32) -> R<()> {
    stop_wipeout_loop(c, rider, true)
}

// --- SSXAudioSystem_GetSpeechCategoryVolume. ---------------------------------------------------

/// `float* SSXAudioSystem_GetSpeechCategoryVolume(SSXAudioSystem* self, int voice, int type,
/// int channel)` (0x29f000): 0 when `voice` is non-zero; type 2 sets the fade mode from the
/// two `gp` constants and then looks up the channel gain; type 0xB returns `self+0x5730`;
/// every other type goes straight to the channel gain lookup.
pub fn ssx_audio_system_get_speech_category_volume(
    c: &mut Cpu,
    this: u64,
    voice: u64,
    ty: u64,
    channel: u64,
) -> R<u64> {
    if voice != 0 {
        return Ok(0);
    }
    if ty == 2 {
        let g = gp(c);
        let fa = c.bus.read32(g.wrapping_sub(GP_FADE_A));
        let fb = c.bus.read32(g.wrapping_sub(GP_FADE_B));
        c.f[12] = fa;
        c.f[13] = fb;
        call_full(c, SET_FADE_MODE, [this, 0, ty, channel])?;
    }
    if ty == 0xb {
        let low = this as u32;
        return Ok(sx(low.wrapping_add(AUDIO_CATEGORY_GAIN)));
    }
    call_full(c, GET_CHANNEL_GAIN_PTR, [this, ty, channel, channel])
}

// --- SSXAudioSystem_GetGruntBankId. ------------------------------------------------------------

/// `int SSXAudioSystem_GetGruntBankId(void* self, Rider* rider)` (0x29f620): ask the rider's
/// audio object (vtable slot 0x38) whether it has an audio bank; 0xF when it does, 0xE
/// otherwise.
pub fn ssx_audio_system_get_grunt_bank_id(c: &mut Cpu, rider: u32) -> R<u64> {
    let audio = rider.wrapping_add(RIDER_AUDIO);
    let vt = rd32(c, audio);
    let delta = c.lh(vt.wrapping_add(0x38)) as u32;
    let func = rd32(c, vt.wrapping_add(0x3c));
    let recv = audio.wrapping_add(delta);
    let res = gcall(c, func, [recv, audio])?;
    Ok(if res == 0 { 0xe } else { 0xf })
}

// --- SSXAudioSystem_RiderSay2077. --------------------------------------------------------------

/// `void SSXAudioSystem_RiderSay2077(SSXAudioSystem* sys, Rider* rider, int play)`
/// (0x2a0e70): the 2077 rider line: speech-volume/replay/followed-rider/progress/instance/view
/// gates, a grunt, the human+local check, and the masked speech event context (with the speech
/// id and post hook when accepted).
pub fn ssx_audio_system_rider_say_2077(c: &mut Cpu, sys: u32, rider: u64, play: u64) -> R<()> {
    let rider_lo = rider as u32;
    let play_lo = play as u32;
    if crate::soundsys_12::call_ssx_audio_system_is_speech_volume_on(c, sys)? == 0 {
        return Ok(());
    }
    if crate::audio_update::call_is_replay_playing(c)? != 0 {
        return Ok(());
    }
    let audio = rider_lo.wrapping_add(RIDER_AUDIO);
    let vt = rd32(c, audio);
    let delta = c.lh(vt.wrapping_add(0x48)) as u32;
    let func = rd32(c, vt.wrapping_add(0x4c));
    let recv = audio.wrapping_add(delta);
    let check = gcall(c, func, [recv, audio, play_lo])?;
    let need_follow = if check != 0 {
        true
    } else {
        read_rider(c, rider_lo, |x| x.is_local) == 0
    };
    if need_follow {
        let found = crate::audio_update::call_find_rider(c, 0xffff_ffff)?;
        if sx(found) != rider {
            return Ok(());
        }
    }
    let progress = FpuF32::from_f32(read_rider(c, rider_lo, |x| x.finish_time));
    if FpuF32::ZERO.le(progress) {
        return Ok(());
    }
    let speech = sys.wrapping_add(AUDIO_SPEECH);
    if crate::bankmonitor_5::call_speech_system_is_instance_ready(c, speech, 0)? == 0 {
        return Ok(());
    }
    let vt2 = rd32(c, audio);
    let delta2 = c.lh(vt2.wrapping_add(0x28)) as u32;
    let func2 = rd32(c, vt2.wrapping_add(0x2c));
    let recv2 = audio.wrapping_add(delta2);
    let pos = gcall(c, func2, [recv2, 0, play_lo])?;
    let g = gp(c);
    let radius = c.bus.read32(g.wrapping_add(GP_RADIUS));
    let in_range = crate::ssxaudio_3::call_ssx_audio_find_view_in_range(c, sys, pos, radius)?;
    if (in_range as i32) < 0 {
        return Ok(());
    }
    crate::soundsys_19::call_ssx_audio_system_play_rider_grunt(c, sys, rider_lo, 2, 0)?;
    if play == 0 {
        return Ok(());
    }
    let (human, local) = read_rider(c, rider_lo, |x| (x.is_human, x.is_local));
    if human == 0 || local == 0 {
        return Ok(());
    }
    let mask = crate::soundsys_15::call_ssx_audio_system_get_rider_speech_mask(c, rider_lo)?;
    let ch = ssx3_game_ai::rider_16::call_rider_get_character(c, rider_lo)?;
    let accepted = crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x2077, rider_lo, ch, 0, 0, 0,
    )?;
    if accepted == 0 {
        return Ok(());
    }
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x2077)?;
    let g = gp(c);
    let post = rd32(c, g.wrapping_add(GP_POST_HOOK));
    gcall(c, post, [id, 1, mask, rider_lo])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_crowd_audio_update_pitch_bend(c: &mut Cpu) {
    adapt(c, e_crowd_audio_update_pitch_bend)
}

fn e_crowd_audio_update_pitch_bend(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let a1 = a.w(1);
    let f = a.f(0);
    crowd_audio_update_pitch_bend(c, a0, a1, f)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_get_rider_speed_volume(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_rider_speed_volume)
}

fn e_ssx_audio_system_get_rider_speed_volume(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.w(1);
    Ok(Out::raw(ssx_audio_system_get_rider_speed_volume(c, a1)?))
}

fn a_ssx_audio_system_calc_surface_loop_remote_group1(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_calc_surface_loop_remote_group1)
}

fn e_ssx_audio_system_calc_surface_loop_remote_group1(c: &mut Cpu, args: &Args) -> Done {
    let a = [args.d(0), args.d(1), args.d(2), args.d(3)];
    ssx_audio_system_calc_surface_loop_remote_group1(c, a)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_calc_edge_loop_group1(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_calc_edge_loop_group1)
}

fn e_ssx_audio_system_calc_edge_loop_group1(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let a1 = a.w(1);
    let a2 = a.w(2);
    let a3 = a.w(3);
    ssx_audio_system_calc_edge_loop_group1(c, a0, a1, a2, a3)?;
    Ok(Out::VOID)
}

fn a_ssxaudiosystem_play_wipeout_crowd_reaction(c: &mut Cpu) {
    adapt(c, e_ssxaudiosystem_play_wipeout_crowd_reaction)
}

fn e_ssxaudiosystem_play_wipeout_crowd_reaction(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let a1 = a.d(1);
    let f = a.f(0);
    ssxaudiosystem_play_wipeout_crowd_reaction(c, a0, a1, f)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_reset_boost_tick_pitch(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_reset_boost_tick_pitch)
}

fn e_ssx_audio_system_reset_boost_tick_pitch(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let a1 = a.w(1);
    ssx_audio_system_reset_boost_tick_pitch(c, a0, a1)?;
    Ok(Out::VOID)
}

fn a_ssxaudiosystem_get_speech_category(c: &mut Cpu) {
    adapt(c, e_ssxaudiosystem_get_speech_category)
}

fn e_ssxaudiosystem_get_speech_category(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let a1 = a.d(1);
    let a2 = a.w(2);
    Ok(Out::raw(ssxaudiosystem_get_speech_category(c, a0, a1, a2)?))
}

fn a_ssx_audio_system_get_grunt_voice(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_grunt_voice)
}

fn e_ssx_audio_system_get_grunt_voice(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.w(1);
    Ok(Out::raw(ssx_audio_system_get_grunt_voice(c, a1)?))
}

fn a_ssx_audio_system_stop_character_speech(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_stop_character_speech)
}

fn e_ssx_audio_system_stop_character_speech(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let a1 = a.d(1);
    Ok(Out::raw(ssx_audio_system_stop_character_speech(c, a0, a1)?))
}

fn a_ssx_audio_system_is_character_speaking(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_character_speaking)
}

fn e_ssx_audio_system_is_character_speaking(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let a1 = a.d(1);
    Ok(Out::raw(ssx_audio_system_is_character_speaking(c, a0, a1)?))
}

fn a_audio_eval_curve_table(c: &mut Cpu) {
    adapt(c, e_audio_eval_curve_table)
}

fn e_audio_eval_curve_table(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let f = a.f(0);
    Ok(Out::fpu(audio_eval_curve_table(c, a0, f)?))
}

fn a_ssx_audio_system_stop_wipeout_loop(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_stop_wipeout_loop)
}

fn e_ssx_audio_system_stop_wipeout_loop(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.w(1);
    ssx_audio_system_stop_wipeout_loop(c, a1)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_stop_wipeout_loop_2(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_stop_wipeout_loop_2)
}

fn e_ssx_audio_system_stop_wipeout_loop_2(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.w(1);
    ssx_audio_system_stop_wipeout_loop_2(c, a1)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_get_speech_category_volume(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_speech_category_volume)
}

fn e_ssx_audio_system_get_speech_category_volume(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ssx_audio_system_get_speech_category_volume(
        c, a0, a1, a2, a3,
    )?))
}

fn a_ssx_audio_system_get_grunt_bank_id(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_grunt_bank_id)
}

fn e_ssx_audio_system_get_grunt_bank_id(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.w(1);
    Ok(Out::raw(ssx_audio_system_get_grunt_bank_id(c, a1)?))
}

fn a_ssx_audio_system_rider_say_2077(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_rider_say_2077)
}

fn e_ssx_audio_system_rider_say_2077(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    ssx_audio_system_rider_say_2077(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_IsCharacterSpeaking called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_character_speaking(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a10c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_character_speaking)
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
        let a0 = x0;
        let a1 = ssx3_ee_rt::cpu::sx(x1);
        let r = ssx_audio_system_is_character_speaking(c, a0, a1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StopCharacterSpeech called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_stop_character_speech(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a1028;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_stop_character_speech)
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
        let a0 = x0;
        let a1 = ssx3_ee_rt::cpu::sx(x1);
        let r = ssx_audio_system_stop_character_speech(c, a0, a1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Audio_EvalCurveTable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_eval_curve_table(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00290c10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_eval_curve_table)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let a0 = x0;
        let f = ssx3_game_base::ps2f::FpuF32(f0);
        let r = audio_eval_curve_table(c, a0, f);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetRiderSpeedVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_rider_speed_volume(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00290c40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_rider_speed_volume)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let a1 = x1;
        let r = ssx_audio_system_get_rider_speed_volume(c, a1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StopWipeoutLoop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_stop_wipeout_loop(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00296e20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_stop_wipeout_loop)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let a1 = x1;
        let r = ssx_audio_system_stop_wipeout_loop(c, a1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StopWipeoutLoop2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_stop_wipeout_loop_2(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00297438;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_stop_wipeout_loop_2)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let a1 = x1;
        let r = ssx_audio_system_stop_wipeout_loop_2(c, a1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetGruntVoice called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_grunt_voice(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029f378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_grunt_voice)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let a1 = x1;
        let r = ssx_audio_system_get_grunt_voice(c, a1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetGruntBankId called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_grunt_bank_id(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029f620;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_grunt_bank_id)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let a1 = x1;
        let r = ssx_audio_system_get_grunt_bank_id(c, a1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_UpdatePitchBend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_update_pitch_bend(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a68b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_update_pitch_bend)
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
        let ra = c.g[RA][0];
        let a0 = x0;
        let a1 = x1;
        let f = ssx3_game_base::ps2f::FpuF32(f0);
        let r = crowd_audio_update_pitch_bend(c, a0, a1, f);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_68b0,
        a_crowd_audio_update_pitch_bend,
        "CrowdAudio_UpdatePitchBend",
    ),
    (
        0x0029_0c40,
        a_ssx_audio_system_get_rider_speed_volume,
        "SSXAudioSystem_GetRiderSpeedVolume",
    ),
    (
        0x0029_3b70,
        a_ssx_audio_system_calc_surface_loop_remote_group1,
        "SSXAudioSystem_CalcSurfaceLoopRemoteGroup1",
    ),
    (
        0x0029_3dc0,
        a_ssx_audio_system_calc_edge_loop_group1,
        "SSXAudioSystem_CalcEdgeLoopGroup1",
    ),
    (
        0x0029_61f0,
        a_ssxaudiosystem_play_wipeout_crowd_reaction,
        "SSXAudioSystem_PlayWipeoutCrowdReaction",
    ),
    (
        0x0029_ab08,
        a_ssx_audio_system_reset_boost_tick_pitch,
        "SSXAudioSystem_ResetBoostTickPitch",
    ),
    (
        0x0029_eee0,
        a_ssxaudiosystem_get_speech_category,
        "SSXAudioSystem_GetSpeechCategory",
    ),
    (
        0x0029_f378,
        a_ssx_audio_system_get_grunt_voice,
        "SSXAudioSystem_GetGruntVoice",
    ),
    (
        0x002a_1028,
        a_ssx_audio_system_stop_character_speech,
        "SSXAudioSystem_StopCharacterSpeech",
    ),
    (
        0x002a_10c0,
        a_ssx_audio_system_is_character_speaking,
        "SSXAudioSystem_IsCharacterSpeaking",
    ),
    (
        0x0029_0c10,
        a_audio_eval_curve_table,
        "Audio_EvalCurveTable",
    ),
    (
        0x0029_6e20,
        a_ssx_audio_system_stop_wipeout_loop,
        "SSXAudioSystem_StopWipeoutLoop",
    ),
    (
        0x0029_7438,
        a_ssx_audio_system_stop_wipeout_loop_2,
        "SSXAudioSystem_StopWipeoutLoop2",
    ),
    (
        0x0029_f000,
        a_ssx_audio_system_get_speech_category_volume,
        "SSXAudioSystem_GetSpeechCategoryVolume",
    ),
    (
        0x0029_f620,
        a_ssx_audio_system_get_grunt_bank_id,
        "SSXAudioSystem_GetGruntBankId",
    ),
    (
        0x002a_0e70,
        a_ssx_audio_system_rider_say_2077,
        "SSXAudioSystem_RiderSay2077",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// Adopt the virtual-base words at `words` (their blocks made stale) on about half the
    /// seeds, after every raw write of the fixture.
    fn adopt_vbases(c: &mut Cpu, seed: u32, words: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for &at in words {
                crate::difftest::adopt_stale::<VbPtr>(c, at);
            }
        }
    }

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_14`).
    const GATE: u32 = DATA + 0x23b0;
    const MAGIC: u32 = 0x5e20_002c;

    // Raw rider offsets the fixtures write.
    const RIDER_LEVEL_B: u32 = 0x754;
    const RIDER_LEVEL_A: u32 = 0x750;
    const RIDER_PRESSURE: u32 = 0x758;
    const RIDER_SPEED: u32 = 0x75c;
    const RIDER_PROGRESS: u32 = 0x470;
    const RIDER_VIEW_INDEX: u32 = 0x870;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;
    const WIPEOUT_LOOP_HANDLE: u32 = 0x774;
    const WIPEOUT_LOOP_2_HANDLE: u32 = 0x778;

    // Result/journal and fake configuration words: DATA + 0x10000 .. 0x10100.
    const RES: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10010;
    const CFG_VOL_ON: u32 = CFG;
    const CFG_REPLAY: u32 = CFG + 0x4;
    const CFG_MASK: u32 = CFG + 0x8;
    const CFG_CHAR: u32 = CFG + 0xc;
    const CFG_PLAYER_CHAR: u32 = CFG + 0x10;
    const CFG_READY: u32 = CFG + 0x14;
    const CFG_SET_OK: u32 = CFG + 0x18;
    const CFG_SLOT: u32 = CFG + 0x1c;
    const CFG_REQUEST: u32 = CFG + 0x20;
    const CFG_INSTANCE: u32 = CFG + 0x24;
    const CFG_MODULE: u32 = CFG + 0x28;
    const CFG_GAIN: u32 = CFG + 0x2c;
    const CFG_RIDER: u32 = CFG + 0x30;
    const CFG_APP: u32 = CFG + 0x34;
    const CFG_ID: u32 = CFG + 0x38;
    const CFG_VT_A: u32 = CFG + 0x3c;
    const CFG_VT_B: u32 = CFG + 0x40;
    const CFG_VIEW: u32 = CFG + 0x44;
    const CFG_CURVE: u32 = CFG + 0x48;
    const JOURNAL: u32 = CFG + 0x50;

    // Real functions used as configurable virtual targets (their override slots are gated).
    const FAKE_VT_A: u32 = 0x0014_06c0;
    const FAKE_VT_B: u32 = 0x0014_0ce0;
    const FAKE_POST: u32 = 0x0014_06d0;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A small deterministic finite float from the bytes of a curve buffer.
    fn curve_bits(c: &mut Cpu, at: u32) -> u32 {
        let mut h: u32 = 0x3f80_0000;
        for i in 0..10u32 {
            h = h.rotate_left(7) ^ c.bus.read32(at.wrapping_add(4 * i));
        }
        (h & 0x007f_ffff) | 0x4080_0000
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
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_bank_reset s08 OVERRIDE_002ABB38 f_002abb38__generated |c| answer(c, 0);
        fake_curve5 s07 OVERRIDE_00290B58 f_00290b58__generated |c| {
            let cfg = c.bus.read32(CFG_CURVE);
            let bits = if cfg != 0 {
                cfg
            } else {
                let at = c.g[A0][0] as u32;
                curve_bits(c, at)
            };
            c.f[0] = bits;
            answer(c, 0)
        };
        fake_surface_group s07 OVERRIDE_00293740 f_00293740__generated |c| answer(c, 0);
        fake_volume_on s08 OVERRIDE_0029F0A0 f_0029f0a0__generated |c| {
            let v = c.bus.read32(CFG_VOL_ON);
            answer(c, v)
        };
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG_REPLAY);
            answer(c, v)
        };
        fake_play_grunt s08 OVERRIDE_0029F660 f_0029f660__generated |c| answer(c, 0);
        fake_speech_mask s08 OVERRIDE_0029F330 f_0029f330__generated |c| {
            let v = c.bus.read32(CFG_MASK);
            answer(c, v)
        };
        fake_get_char s00 OVERRIDE_00123128 f_00123128__generated |c| {
            let v = c.bus.read32(CFG_CHAR);
            answer(c, v)
        };
        fake_get_player_char s00 OVERRIDE_00123168 f_00123168__generated |c| {
            let v = c.bus.read32(CFG_PLAYER_CHAR);
            answer(c, v)
        };
        fake_speech_ready s08 OVERRIDE_002B0E28 f_002b0e28__generated |c| {
            let v = c.bus.read32(CFG_READY);
            answer(c, v)
        };
        fake_set_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            c.bus.write64(JOURNAL, c.g[T0][0]);
            c.bus.write64(JOURNAL + 8, c.g[T1][0]);
            c.bus.write64(JOURNAL + 16, c.g[T2][0]);
            let v = c.bus.read32(CFG_SET_OK);
            answer(c, v)
        };
        fake_stream_slot s08 OVERRIDE_002B1220 f_002b1220__generated |c| {
            let v = c.bus.read32(CFG_SLOT);
            answer(c, v)
        };
        fake_current_request s08 OVERRIDE_002AB150 f_002ab150__generated |c| {
            let v = c.bus.read32(CFG_REQUEST);
            answer(c, v)
        };
        fake_find_instance s08 OVERRIDE_002AD550 f_002ad550__generated |c| {
            let v = c.bus.read32(CFG_INSTANCE);
            answer(c, v)
        };
        fake_stop_instance s08 OVERRIDE_002B11B0 f_002b11b0__generated |c| answer(c, 0);
        fake_has_module s07 OVERRIDE_0028B1B0 f_0028b1b0__generated |c| {
            let v = c.bus.read32(CFG_MODULE);
            answer(c, v)
        };
        fake_fade_mode s07 OVERRIDE_00287F00 f_00287f00__generated |c| answer(c, 0);
        fake_gain_ptr s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG_GAIN);
            answer(c, v)
        };
        fake_reset_music s07 OVERRIDE_0028F108 f_0028f108__generated |c| answer(c, 0);
        fake_play_fall s08 OVERRIDE_002A73D8 f_002a73d8__generated |c| answer(c, 0);
        fake_stop_anticipate s08 OVERRIDE_002A7438 f_002a7438__generated |c| answer(c, 0);
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read32(CFG_RIDER);
            answer(c, v)
        };
        fake_get_app s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            let v = c.bus.read32(CFG_APP);
            answer(c, v)
        };
        fake_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| answer(c, 0);
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            let v = c.bus.read32(CFG_ID);
            answer(c, v)
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| answer(c, 0);
        fake_snd_set_pitch s13 OVERRIDE_003BC6B8 f_003bc6b8__generated |c| answer(c, 0);
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| answer(c, 0);
        fake_vt_a s01 OVERRIDE_001406C0 f_001406c0__generated |c| {
            let v = c.bus.read32(CFG_VT_A);
            answer(c, v)
        };
        fake_vt_b s01 OVERRIDE_00140CE0 f_00140ce0__generated |c| {
            let v = c.bus.read32(CFG_VT_B);
            answer(c, v)
        };
        fake_post s01 OVERRIDE_001406D0 f_001406d0__generated |c| answer(c, 0);
        fake_find_view s07 OVERRIDE_00288B40 f_00288b40__generated |c| {
            let v = c.bus.read32(CFG_VIEW);
            answer(c, v)
        };
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        const R: [usize; 4] = [A0, A1, A2, A3];
        for i in 0..4 {
            c.g[R[i]][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.pc = entry;
        arm(c);
        c.bus.write64(RES, 0);
        r
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = base(c, seed, entry);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = base(c, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RES, c.g[V0][0]);
            }
        };
    }

    // --- CrowdAudio_UpdatePitchBend. -----------------------------------------------------------

    // Branches: negative handle (reset call, return); idle time <= 0; positive time with
    // left > rise (falling), 0 < left <= rise (rising), left <= 0 (skip scaled, centre pitch),
    // and left past fall (negative truncated bend); SND lock/set/unlock calls.
    #[test]
    fn crowd_audio_update_pitch_bend_boundary() {
        const SELF: u32 = DATA + 0x11000;
        const VOICE: u32 = DATA + 0x11400;
        const TABLE: u32 = DATA + 0x11800;
        run(
            a_crowd_audio_update_pitch_bend,
            0x002a_68b0,
            240,
            &|c, r, seed| {
                fill(c, r, SELF, 0x1a0 / 4);
                fill(c, r, VOICE, 0x20 / 4);
                fill(c, r, TABLE, 0x200 / 4);
                c.bus.write32(GAME_GP + GP_CROWD_TABLE, TABLE);
                let handle = if seed % 6 == 0 {
                    r.next_u32() | 0x8000_0000
                } else {
                    r.next_u32() & 0x7fff_ffff
                };
                c.bus.write32(VOICE + VOICE_HANDLE, handle);
                let curve = r.next_u32() % 4;
                c.bus.write32(SELF + BEND_CURVE, curve);
                let bend = TABLE + curve * CROWD_ENTRY_SIZE + CROWD_ENTRY_BEND;
                let rise = 0.25 + (r.next_u32() % 100) as f32 / 100.0;
                let fall = 0.5 + (r.next_u32() % 100) as f32 / 100.0;
                c.bus.write32(bend + BEND_RISE, rise.to_bits());
                c.bus.write32(bend + BEND_FALL, fall.to_bits());
                c.bus
                    .write32(bend + BEND_DEPTH, ((r.next_u32() % 128) as f32).to_bits());
                let dt = 0.1f32;
                let time = match seed % 5 {
                    0 => -((r.next_u32() % 3) as f32),
                    1 => rise + 0.05 + dt,
                    2 => rise * 0.5 + dt,
                    3 => dt - 0.05,
                    _ => rise + fall + dt + 0.2,
                };
                c.bus.write32(SELF + BEND_TIME, time.to_bits());
                c.f[12] = dt.to_bits();
                set_args(c, &[SELF, VOICE, 0, 0]);
            },
        );
    }

    // --- SSXAudioSystem_GetRiderSpeedVolume. ---------------------------------------------------

    // Branches: VU0 length of the speed vector and curve output clamping (below 0, inside,
    // at/above 128, negative truncation); virtual call + table dispatch + curve call.
    #[test]
    fn ssx_audio_system_get_rider_speed_volume_boundary() {
        const BASE: u32 = DATA + 0x12000;
        const RIDER: u32 = BASE;
        const VT: u32 = BASE + 0x1000;
        const SPEED: u32 = BASE + 0x2000;
        let curves: [u32; 7] = [
            0.5f32.to_bits(),
            10.0f32.to_bits(),
            127.9f32.to_bits(),
            128.0f32.to_bits(),
            500.0f32.to_bits(),
            (-20.0f32).to_bits(),
            (-0.4f32).to_bits(),
        ];
        v0_pair!(new_290c40, a_ssx_audio_system_get_rider_speed_volume);
        run(new_290c40, 0x0029_0c40, 120, &|c, r, seed| {
            fill(c, r, RIDER, 0x700 / 4);
            fill(c, r, VT, 0x20 / 4);
            let delta = ((r.next_u32() as i16 as i32) & !3) as i16;
            c.bus.write16(VT + 0x10, delta as u16);
            c.bus.write32(VT + 0x14, FAKE_VT_A);
            c.bus.write32(RIDER + RIDER_AUDIO, VT);
            c.bus.write32(CFG_VT_A, SPEED);
            for i in 0..4u32 {
                let v = r.f32(50.0);
                c.bus.write32(SPEED + 4 * i, v);
            }
            let curve = curves[(seed % 7) as usize];
            c.bus.write32(CFG_CURVE, curve);
            set_args(c, &[0, RIDER, 0, 0]);
        });
    }

    // --- SSXAudioSystem_CalcSurfaceLoopRemoteGroup1. -------------------------------------------

    // Leaf wrapper: forwards all four whole 64-bit argument registers (including noncanonical
    // high words) to SSXAudioSystem_CalcSurfaceLoopGroup1.
    #[test]
    fn ssx_audio_system_calc_surface_loop_remote_group1_boundary() {
        run(
            a_ssx_audio_system_calc_surface_loop_remote_group1,
            0x0029_3b70,
            60,
            &|c, r, seed| {
                let hi = ((0x1000_0000u64 + seed as u64) << 32) | 0x0000_0001;
                let a0 = hi | (DATA + 0x12000 + 4 * (seed % 16)) as u64;
                let a1 = (0x2000_0000u64 << 32) | (DATA + 0x13000) as u64;
                let a2 = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                let a3 = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                // Keep the first two lanes canonical-ish pointers with occasional high words
                // too; all four are forwarded unchanged.
                c.g[A0][0] = a0;
                c.g[A1][0] = a1;
                c.g[A2][0] = a2;
                c.g[A3][0] = a3;
            },
        );
    }

    // --- SSXAudioSystem_CalcEdgeLoopGroup1. ----------------------------------------------------

    // Branches: speed under/over the threshold (quiet level scaling); virtual edge index;
    // previous level close (no adjustment), above (falling half-way), below (rising eighth-way);
    // curve copy and both Audio_EvalCurve5 calls; level stored at self+0x5990[index].
    #[test]
    fn ssx_audio_system_calc_edge_loop_group1_boundary() {
        const SELF: u32 = DATA + 0x20000;
        const RIDER: u32 = DATA + 0x28000;
        const VT: u32 = DATA + 0x2a000;
        const OUT_V: u32 = DATA + 0x2b000;
        const OUT_P: u32 = DATA + 0x2b008;
        run(
            a_ssx_audio_system_calc_edge_loop_group1,
            0x0029_3dc0,
            80,
            &|c, r, seed| {
                fill(c, r, RIDER, 0x800 / 4);
                fill(c, r, VT, 0x40 / 4);
                c.bus.write32(RIDER + RIDER_AUDIO, VT);
                let delta = ((r.next_u32() as i16 as i32) & !3) as i16;
                c.bus.write16(VT + 0x38, delta as u16);
                c.bus.write32(VT + 0x3c, FAKE_VT_A);
                let index = r.next_u32() % 10;
                c.bus.write32(CFG_VT_A, index);
                c.bus.write32(CFG_CURVE, 0);
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_EDGE_THRESHOLD), 0.25f32.to_bits());
                c.bus.write32(RIDER + RIDER_LEVEL_A, 0.5f32.to_bits());
                c.bus.write32(RIDER + RIDER_LEVEL_B, 0.5f32.to_bits());
                c.bus.write32(
                    RIDER + RIDER_PRESSURE,
                    ((r.next_u32() % 100) as f32 / 100.0).to_bits(),
                );
                let (speed, prev) = match seed % 5 {
                    0 => (0.0f32, 0.5f32),
                    1 => (0.0f32, 0.0f32),
                    2 => (1.0f32, 2.0f32),
                    3 => (1.0f32, 0.0f32),
                    _ => (1.0f32, 1.1f32),
                };
                c.bus.write32(RIDER + RIDER_SPEED, speed.to_bits());
                fill(c, r, SELF + EDGE_LEVELS, 10);
                c.bus
                    .write32(SELF + EDGE_LEVELS + 4 * index, prev.to_bits());
                fill(c, r, EDGE_VOLUME_CURVE, 10);
                fill(c, r, EDGE_PITCH_CURVE, 10);
                set_args(c, &[SELF, RIDER, OUT_V, OUT_P]);
            },
        );
    }

    // --- SSXAudioSystem_PlayWipeoutCrowdReaction. ----------------------------------------------

    // Branches: replay/no-replay voice-index resolution (untracked -> -1, tracked index,
    // replay -> 0); FindRider mismatch and match (including noncanonical high word of the rider
    // argument); |v| <= 0 (stop anticipate), < 0.25 (play fall 0), < split (fall 1),
    // >= split (fall 2); reset music fade-in on every reaction path.
    #[test]
    fn ssxaudiosystem_play_wipeout_crowd_reaction_boundary() {
        const SYS: u32 = DATA + 0x11000;
        const RIDER: u32 = DATA + 0x18000;
        let values: [u32; 8] = [
            0.0f32.to_bits(),
            (-0.0f32).to_bits(),
            0.125f32.to_bits(),
            0.249f32.to_bits(),
            0.25f32.to_bits(),
            0.5f32.to_bits(),
            2.0f32.to_bits(),
            (-0.3f32).to_bits(),
        ];
        run(
            a_ssxaudiosystem_play_wipeout_crowd_reaction,
            0x0029_61f0,
            200,
            &|c, r, seed| {
                fill(c, r, RIDER, 0x900 / 4);
                let mode = seed % 16;
                c.bus.write32(CFG_REPLAY, if mode == 0 { 1 } else { 0 });
                c.bus.write32(RIDER + 0x874, ((seed + 1) % 3 != 0) as u32);
                c.bus.write32(RIDER + 0x87c, ((seed + 2) % 4 != 0) as u32);
                let voice = match seed % 5 {
                    0 => 0,
                    1 => 1 + r.next_u32() % 4,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(RIDER + 0x870, voice);
                let mismatch = mode == 1 || mode == 3;
                let other = RIDER + 0x100;
                c.bus
                    .write32(CFG_RIDER, if mismatch { other } else { RIDER });
                let split = [0.5f32, 0.5, 0.0, 1.0, 0.25][(seed / 8 % 5) as usize];
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_WIPEOUT_SPLIT), split.to_bits());
                let v = if seed % 11 == 0 {
                    let bits = r.edge_f32();
                    if bits == 0 { 0x3f80_0000 } else { bits }
                } else {
                    values[(seed % 8) as usize]
                };
                c.f[12] = v;
                set_args(c, &[SYS, RIDER, 0, 0]);
                if mode == 15 {
                    // Noncanonical high word in the rider argument: the full 64-bit FindRider
                    // comparison rejects it even though the low address matches.
                    c.g[A1][0] = (0x1u64 << 32) | RIDER as u64;
                    c.bus.write32(CFG_REPLAY, 0);
                    c.bus.write32(RIDER + 0x874, 1);
                    c.bus.write32(RIDER + 0x87c, 1);
                    c.bus.write32(CFG_RIDER, RIDER);
                }
            },
        );
    }

    // --- SSXAudioSystem_ResetBoostTickPitch. ---------------------------------------------------

    // Leaf. Branches: first enable word zero/nonzero, second enable word zero/nonzero (only
    // both nonzero writes the pitch halfword at manager + channel*2 + 0x5fe8).
    #[test]
    fn ssx_audio_system_reset_boost_tick_pitch_boundary() {
        const MGR: u32 = DATA + 0x11000;
        const RIDER: u32 = DATA + 0x18000;
        run_leaf(
            a_ssx_audio_system_reset_boost_tick_pitch,
            0x0029_ab08,
            64,
            &|c, r, seed| {
                fill(c, r, MGR + CAPSULE_CHANNEL_PITCH, 8);
                let a = match seed % 4 {
                    0 => 0,
                    _ => r.next_u32() | 1,
                };
                let b = match (seed / 4) % 4 {
                    0 => 0,
                    _ => r.next_u32() | 1,
                };
                c.bus.write32(RIDER + RIDER_HUMAN, a);
                c.bus.write32(RIDER + RIDER_LOCAL, b);
                c.bus.write32(RIDER + RIDER_VIEW_INDEX, r.next_u32() % 8);
                set_args(c, &[MGR, RIDER, 0, 0]);
            },
        );
    }

    // --- SSXAudioSystem_GetSpeechCategory. -----------------------------------------------------

    // Branches: flag nonzero (returns -1, no store, including high-only 64-bit word); flag 0
    // with DJ_ (module absent -> 0xB, present -> 2), PA_ -> 3, Arcade -> 0xA, partial/mismatched
    // prefixes -> 4; category store/reload.
    #[test]
    fn ssxaudiosystem_get_speech_category_boundary() {
        const THIS: u32 = DATA + 0x11000;
        const NAME: u32 = DATA + 0x18000;
        let names: [&[u8]; 10] = [
            &b"DJ_pick1"[..],
            &b"DJ_x"[..],
            &b"DJ_"[..],
            &b"DJ"[..],
            &b"PA_x"[..],
            &b"Arcade"[..],
            &b"Arcadf"[..],
            &b"Arcax"[..],
            &b"AJ_x"[..],
            &b"Zzz"[..],
        ];
        v0_pair!(new_29eee0, a_ssxaudiosystem_get_speech_category);
        run(new_29eee0, 0x0029_eee0, 200, &|c, r, seed| {
            fill(c, r, THIS + AUDIO_CATEGORY, 4);
            let s = names[(seed % 10) as usize];
            for (i, b) in s.iter().enumerate() {
                c.bus.write8(NAME + i as u32, *b);
            }
            c.bus.write8(NAME + s.len() as u32, 0);
            c.bus
                .write32(CFG_MODULE, if seed % 3 == 0 { 0 } else { r.next_u32() | 1 });
            set_args(c, &[THIS, 0, NAME, 0]);
            if seed % 13 == 0 {
                c.g[A1][0] = 1;
            } else if seed % 17 == 0 {
                c.g[A1][0] = 1u64 << 32;
            }
        });
    }

    // --- SSXAudioSystem_GetGruntVoice. ---------------------------------------------------------

    // Branches: character kinds 14, 16, 21 -> 6; kind 0 -> Rider_GetCharacter answer (full
    // 64-bit return); other kinds (< 15, 15, > 21, negative) -> 7.
    #[test]
    fn ssx_audio_system_get_grunt_voice_boundary() {
        const RIDER: u32 = DATA + 0x18000;
        let chars: [u32; 10] = [14, 16, 21, 0, 15, 1, 13, 0xffff_ffff, 0x8000_0000, 32];
        v0_pair!(new_29f378, a_ssx_audio_system_get_grunt_voice);
        run(new_29f378, 0x0029_f378, 140, &|c, r, seed| {
            c.bus.write32(CFG_PLAYER_CHAR, chars[(seed % 10) as usize]);
            c.bus.write32(CFG_CHAR, r.next_u32());
            set_args(c, &[0, RIDER, 0, 0]);
        });
    }

    // --- SSXAudioSystem_StopCharacterSpeech. ---------------------------------------------------

    // Branches: request negative (returns 1, stops after two calls); instance 0 -> 0;
    // instance id differs -> 0; matches -> StopInstance and 1; id with high bit set; noncanonical
    // high word of the id argument -> 0.
    #[test]
    fn ssx_audio_system_stop_character_speech_boundary() {
        const THIS: u32 = DATA + 0x11000;
        const ROOT: u32 = DATA + 0x18000;
        const OBJ: u32 = DATA + 0x18100;
        const INST: u32 = DATA + 0x1a000;
        v0_pair!(new_2a1028, a_ssx_audio_system_stop_character_speech);
        run(new_2a1028, 0x002a_1028, 180, &|c, r, seed| {
            c.bus.write32(THIS + AUDIO_SOUND_ROOT, ROOT);
            c.bus.write32(ROOT, OBJ);
            let mode = seed % 6;
            let id: u64 = if mode == 4 {
                0x8000_0000
            } else {
                0x20 + (seed % 4) as u64
            };
            c.bus.write32(CFG_SLOT, r.next_u32() % 4);
            let (request, instance) = match mode {
                0 => (0xffff_ffffu32, 0u32),
                1 => (2 + r.next_u32() % 4, 0),
                2 => {
                    c.bus.write32(INST + INSTANCE_ID, (id as u32) ^ 1);
                    (3 + r.next_u32() % 4, INST)
                }
                3 => {
                    c.bus.write32(INST + INSTANCE_ID, id as u32);
                    (4 + r.next_u32() % 4, INST)
                }
                4 => {
                    c.bus.write32(INST + INSTANCE_ID, 0x8000_0000);
                    (5, INST)
                }
                _ => {
                    c.bus.write32(INST + INSTANCE_ID, id as u32);
                    (6, INST)
                }
            };
            c.bus.write32(CFG_REQUEST, request);
            c.bus.write32(CFG_INSTANCE, instance);
            set_args(c, &[THIS, id as u32, 0, 0]);
            c.g[A1][0] = if mode == 5 {
                (0x1u64 << 32) | id
            } else {
                sx(id as u32)
            };
            adopt_vbases(c, seed, &[THIS + AUDIO_SOUND_ROOT, ROOT]);
        });
    }

    // --- SSXAudioSystem_IsCharacterSpeaking. ---------------------------------------------------

    // Branches: request negative -> 0; no instance -> 0; instance id equal -> 1; differs -> 0;
    // high-bit id (whole-register XOR); noncanonical high word of the id argument -> 0.
    #[test]
    fn ssx_audio_system_is_character_speaking_boundary() {
        const THIS: u32 = DATA + 0x11000;
        const ROOT: u32 = DATA + 0x18000;
        const OBJ: u32 = DATA + 0x18100;
        const INST: u32 = DATA + 0x1a000;
        v0_pair!(new_2a10c0, a_ssx_audio_system_is_character_speaking);
        run(new_2a10c0, 0x002a_10c0, 160, &|c, r, seed| {
            c.bus.write32(THIS + AUDIO_SOUND_ROOT, ROOT);
            c.bus.write32(ROOT, OBJ);
            let mode = seed % 5;
            let id: u32 = if seed % 7 == 0 {
                0x8000_0000
            } else {
                0x40 + (seed % 4) as u32
            };
            c.bus.write32(CFG_SLOT, r.next_u32() % 4);
            c.bus.write32(
                CFG_REQUEST,
                if mode == 0 {
                    0xffff_ffff
                } else {
                    1 + r.next_u32() % 8
                },
            );
            if mode == 1 {
                c.bus.write32(CFG_INSTANCE, 0);
            } else {
                c.bus.write32(CFG_INSTANCE, INST);
                let stored = if mode == 2 || mode == 4 {
                    id
                } else if mode == 3 {
                    id ^ 1
                } else {
                    id
                };
                c.bus.write32(INST + INSTANCE_ID, stored);
            }
            set_args(c, &[THIS, id, 0, 0]);
            c.g[A1][0] = if mode == 4 {
                (0x1u64 << 32) | id as u64
            } else {
                sx(id)
            };
            adopt_vbases(c, seed, &[THIS + AUDIO_SOUND_ROOT, ROOT]);
        });
    }

    // --- Audio_EvalCurveTable. ----------------------------------------------------------------

    // Leaf-plus-curve: table address `0x445898 + i*0x28` and f12 forwarded to Audio_EvalCurve5;
    // the fake curve reads the selected curve bytes so the returned f0 depends on the index
    // and table contents.
    #[test]
    fn audio_eval_curve_table_boundary() {
        const TABLE: u32 = AECT_TABLE;
        let xs: [u32; 7] = [
            (-1.0f32).to_bits(),
            0.0f32.to_bits(),
            2.5f32.to_bits(),
            3.99f32.to_bits(),
            4.0f32.to_bits(),
            9.0f32.to_bits(),
            0x3f80_0000,
        ];
        fn new_aect(c: &mut Cpu) {
            a_audio_eval_curve_table(c);
            c.bus.write64(RES, c.f[0] as u64);
        }
        run(new_aect, 0x0029_0c10, 80, &|c, r, seed| {
            fill(c, r, TABLE, (5 * AECT_CURVE_SIZE) / 4);
            c.bus.write32(CFG_CURVE, 0);
            let i = seed % 5;
            c.f[12] = xs[(seed % 7) as usize];
            set_args(c, &[i, 0, 0, 0]);
        });
    }

    // --- SSXAudioSystem_StopWipeoutLoop / _2. --------------------------------------------------

    // Branches: negative handle (no calls); non-negative handle (GetInstance, StopHandle with
    // f12=0.75, handle reset to -1). The setup re-points the sound root and exercises the
    // two different handle offsets.
    fn wipeout_setup(c: &mut Cpu, r: &mut Rng, seed: u32, off: u32) {
        const RIDER: u32 = DATA + 0x18000;
        const INST: u32 = DATA + 0x1a000;
        const ROOT: u32 = DATA + 0x1b000;
        const SOUND: u32 = DATA + 0x1b100;
        fill(c, r, RIDER + 0x700, 0x90 / 4);
        let handle = match seed % 5 {
            0 => 0xffff_ffffu32,
            1 => 0x8000_0000u32,
            2 => r.next_u32() | 0x8000_0000,
            _ => r.next_u32() & 0x7fff_ffff,
        };
        c.bus.write32(RIDER + off, handle);
        c.bus.write32(INST + AUDIO_SOUND_ROOT, ROOT);
        c.bus.write32(ROOT, SOUND);
        c.bus.write32(GAME_GP + 0x410, INST);
        c.bus.write32(CFG_APP, INST);
        set_args(c, &[0, RIDER, 0, 0]);
        adopt_vbases(c, seed, &[INST + AUDIO_SOUND_ROOT, ROOT]);
    }

    #[test]
    fn ssx_audio_system_stop_wipeout_loop_boundary() {
        run(
            a_ssx_audio_system_stop_wipeout_loop,
            0x0029_6e20,
            120,
            &|c, r, seed| wipeout_setup(c, r, seed, WIPEOUT_LOOP_HANDLE),
        );
    }

    #[test]
    fn ssx_audio_system_stop_wipeout_loop_2_boundary() {
        run(
            a_ssx_audio_system_stop_wipeout_loop_2,
            0x0029_7438,
            120,
            &|c, r, seed| wipeout_setup(c, r, seed, WIPEOUT_LOOP_2_HANDLE),
        );
    }

    // --- SSXAudioSystem_GetSpeechCategoryVolume. -----------------------------------------------

    // Branches: voice nonzero (0, no calls, including high-only 64-bit); type 2 (fade-mode call
    // with gp f12/f13, then gain lookup); type 0xB (returns self+0x5730); other types (gain
    // lookup only); noncanonical 64-bit type/channel words keep the comparisons and forwarded
    // lanes exact.
    #[test]
    fn ssx_audio_system_get_speech_category_volume_boundary() {
        const THIS: u32 = DATA + 0x11000;
        v0_pair!(new_29f000, a_ssx_audio_system_get_speech_category_volume);
        run(new_29f000, 0x0029_f000, 180, &|c, r, seed| {
            fill(c, r, THIS + AUDIO_CATEGORY_GAIN, 0x10 / 4);
            c.bus.write32(GAME_GP.wrapping_sub(GP_FADE_A), r.f32(5.0));
            c.bus.write32(
                GAME_GP.wrapping_sub(GP_FADE_B),
                ((r.next_u32() % 100) as f32 / 10.0).to_bits(),
            );
            c.bus.write32(CFG_GAIN, r.next_u32());
            let (voice, ty, channel): (u64, u64, u64) = match seed % 10 {
                0 => (1, 0xb, 0),
                1 => (0, 2, (seed % 4) as u64),
                2 => (0, 0xb, 2),
                3 => (0, 0, 1),
                4 => (0, 0x2077, 3),
                5 => (1u64 << 32, 0xb, 0),
                6 => (0, (1u64 << 32) | 2, 1),
                7 => (0, (1u64 << 32) | 0xb, 1),
                8 => (0, 2, (0x2u64 << 32) | 3),
                _ => (
                    0,
                    [1u64, 3, 7, 0xb, 2][(seed / 10 % 5) as usize],
                    (seed % 4) as u64,
                ),
            };
            let this = THIS as u64;
            c.g[A0][0] = this;
            c.g[A1][0] = voice;
            c.g[A2][0] = ty;
            c.g[A3][0] = channel;
        });
    }

    // --- SSXAudioSystem_GetGruntBankId. --------------------------------------------------------

    // Branches: rider audio virtual returns 0 (0xE) or nonzero (0xF); virtual receiver delta.
    #[test]
    fn ssx_audio_system_get_grunt_bank_id_boundary() {
        const RIDER: u32 = DATA + 0x18000;
        const VT: u32 = DATA + 0x1a000;
        v0_pair!(new_29f620, a_ssx_audio_system_get_grunt_bank_id);
        run(new_29f620, 0x0029_f620, 80, &|c, r, seed| {
            fill(c, r, VT, 0x40 / 4);
            c.bus.write32(RIDER + RIDER_AUDIO, VT);
            let delta = ((r.next_u32() as i16 as i32) & !3) as i16;
            c.bus.write16(VT + 0x38, delta as u16);
            c.bus.write32(VT + 0x3c, FAKE_VT_A);
            let v = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                _ => r.next_u32() | 1,
            };
            c.bus.write32(CFG_VT_A, v);
            set_args(c, &[0, RIDER, 0, 0]);
        });
    }

    // --- SSXAudioSystem_RiderSay2077. ----------------------------------------------------------

    // Branches: speech volume off; replay playing; virtual "behind start" check true/false;
    // FindRider mismatch/match; progress >= 0 / < 0; speech instance not ready/ready; listener
    // view far/near; play=0/1; human/local gates; speech context rejected/accepted (grunt list,
    // mask, character, journaled T0..T2, SPCH id, post hook); full 64-bit play zero test and
    // rider compare.
    #[test]
    fn ssx_audio_system_rider_say_2077_boundary() {
        const SYS: u32 = DATA + 0x20000;
        const RIDER: u32 = DATA + 0x28000;
        const VT: u32 = DATA + 0x2a000;
        const POS: u32 = DATA + 0x2c000;
        run(
            a_ssx_audio_system_rider_say_2077,
            0x002a_0e70,
            240,
            &|c, r, seed| {
                fill(c, r, RIDER, 0x900 / 4);
                fill(c, r, VT, 0x60 / 4);
                c.bus.write32(RIDER + RIDER_AUDIO, VT);
                let delta1 = ((r.next_u32() as i16 as i32) & !3) as i16;
                c.bus.write16(VT + 0x48, delta1 as u16);
                c.bus.write32(VT + 0x4c, FAKE_VT_A);
                let delta2 = ((r.next_u32() as i16 as i32) & !3) as i16;
                c.bus.write16(VT + 0x28, delta2 as u16);
                c.bus.write32(VT + 0x2c, FAKE_VT_B);
                c.bus.write32(RIDER + RIDER_HUMAN, 1);
                c.bus.write32(RIDER + RIDER_LOCAL, 1);
                c.bus.write32(RIDER + RIDER_PROGRESS, (-1.0f32).to_bits());
                c.bus.write32(RIDER + RIDER_VIEW_INDEX, 2);
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_RADIUS), (10.0f32).to_bits());
                c.bus.write32(GAME_GP.wrapping_add(GP_POST_HOOK), FAKE_POST);
                c.bus.write32(CFG_VOL_ON, 1);
                c.bus.write32(CFG_REPLAY, 0);
                c.bus.write32(CFG_VT_A, 0);
                c.bus.write32(CFG_VT_B, POS);
                c.bus.write32(CFG_RIDER, RIDER);
                c.bus.write32(CFG_READY, 1);
                c.bus.write32(CFG_VIEW, 0);
                c.bus.write32(CFG_SET_OK, 1);
                c.bus.write32(CFG_MASK, r.next_u32());
                c.bus.write32(CFG_CHAR, r.next_u32());
                c.bus.write32(CFG_ID, r.next_u32());
                let mut play: u64 = 1;
                let mode = seed % 24;
                match mode {
                    0 => c.bus.write32(CFG_VOL_ON, 0),
                    1 => c.bus.write32(CFG_REPLAY, 1),
                    2 => {
                        c.bus.write32(CFG_VT_A, 1);
                        c.bus.write32(CFG_RIDER, RIDER + 0x40);
                    }
                    3 => {
                        c.bus.write32(CFG_VT_A, 1);
                        c.bus.write32(RIDER + RIDER_PROGRESS, 0.0f32.to_bits());
                    }
                    4 => {
                        c.bus.write32(RIDER + RIDER_LOCAL, 0);
                        c.bus.write32(CFG_RIDER, RIDER + 0x40);
                    }
                    5 => c.bus.write32(RIDER + RIDER_PROGRESS, 1.0f32.to_bits()),
                    6 => c.bus.write32(CFG_READY, 0),
                    7 => c.bus.write32(CFG_VIEW, 0xffff_ffff),
                    8 => play = 0,
                    9 => c.bus.write32(RIDER + RIDER_HUMAN, 0),
                    10 => {
                        c.bus.write32(RIDER + RIDER_LOCAL, 0);
                        c.bus.write32(RIDER + RIDER_HUMAN, 0);
                    }
                    11 => c.bus.write32(CFG_SET_OK, 1),
                    12 => c.bus.write32(CFG_SET_OK, 0),
                    13 => {
                        c.bus.write32(CFG_MASK, 0x8000_0000 | r.next_u32());
                        c.bus.write32(CFG_CHAR, 0x1234_5678);
                        c.bus.write32(CFG_ID, 0x9abc_def0);
                    }
                    14 => {
                        c.bus.write32(CFG_SET_OK, 0);
                        c.bus.write32(CFG_MASK, 0);
                        c.bus.write32(CFG_CHAR, 0xffff_ffff);
                    }
                    15 => {
                        c.bus.write32(CFG_VT_A, 1);
                        c.bus.write32(RIDER + RIDER_PROGRESS, 0.5f32.to_bits());
                    }
                    16 => c.bus.write32(RIDER + RIDER_PROGRESS, 0x8000_0000),
                    17 => {
                        c.bus.write32(CFG_SET_OK, 1);
                        c.bus.write32(GAME_GP.wrapping_add(GP_RADIUS), r.edge_f32());
                    }
                    18 => c.bus.write32(RIDER + RIDER_HUMAN, 0),
                    19 => {
                        c.bus.write32(RIDER + RIDER_LOCAL, 0);
                    }
                    20 => {
                        c.bus.write32(RIDER + RIDER_LOCAL, 0);
                        c.bus.write32(CFG_VIEW, 0xffff_ffff);
                    }
                    21 => {
                        c.bus.write32(CFG_VT_A, 1);
                        c.bus.write32(CFG_VIEW, 5);
                    }
                    22 => {
                        c.bus.write32(CFG_VT_A, 1);
                        c.bus.write32(CFG_RIDER, RIDER + 0x20);
                    }
                    _ => {
                        c.bus.write32(CFG_MASK, 0x8000_0001);
                        c.bus.write32(CFG_CHAR, 0x8765_4321);
                        c.bus.write32(CFG_ID, 0xdead_beef);
                    }
                }
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(RIDER);
                c.g[A2][0] = play;
                c.g[A3][0] = 0;
                c.f[12] = (0.5f32).to_bits();
            },
        );
    }
}

/// The VU0 length of `GetRiderSpeedVolume` against the VU0 model's macro ops: edge-valued and
/// random lanes, with leftovers in every register the sequence touches, compared over VF0..VF7,
/// ACC and Q.
#[cfg(test)]
mod vu0_tests {
    use super::*;
    use crate::difftest::Rng;
    use ssx3_ee_rt::vu0::{Src, W, Y, Z};

    /// Zeros, denormals, one, the smallest and largest normals, the PS2's largest values (no
    /// infinities or NaNs), negative squares for `vsqrt`, and values whose squares overflow or
    /// underflow.
    const EDGE: [u32; 13] = [
        0,
        0x8000_0000,
        1,
        0x807f_ffff,
        0x3f80_0000,
        0xbf80_0000,
        0x0080_0000,
        0x7f7f_ffff,
        0xff7f_ffff,
        0x7fff_ffff,
        0xffff_ffff,
        0x5f80_0000,
        0x1f80_0000,
    ];

    fn lane(r: &mut Rng) -> u32 {
        match r.next_u32() % 4 {
            0 => EDGE[(r.next_u32() % EDGE.len() as u32) as usize],
            1 => (r.next_u32() & 0x807f_ffff) | ((0x76 + r.next_u32() % 20) << 23),
            _ => r.next_u32(),
        }
    }

    fn vector(r: &mut Rng) -> [u32; 4] {
        [lane(r), lane(r), lane(r), lane(r)]
    }

    fn regs(c: &mut Cpu) -> ([[u32; 4]; 8], [u32; 4], u32) {
        let mut vf = [[0; 4]; 8];
        for (i, v) in vf.iter_mut().enumerate() {
            *v = c.vu0().vf(i);
        }
        let acc = c.vu0().acc();
        let q = c.vu0().read_ctrl(22);
        (vf, acc, q)
    }

    #[test]
    fn speed_length_matches_vu0() {
        let mut old = crate::difftest::fresh();
        let mut new = crate::difftest::fresh();
        let mut r = Rng(0x5e20_0014);
        for _ in 0..20_000 {
            for reg in 1..8 {
                let v = vector(&mut r);
                old.vu0().set_vf(reg, v);
                new.vu0().set_vf(reg, v);
            }
            let acc = vector(&mut r);
            old.vu0().set_acc(acc);
            new.vu0().set_acc(acc);
            let q = lane(&mut r);
            old.vu0().write_ctrl(22, q);
            new.vu0().write_ctrl(22, q);
            let v = vector(&mut r);
            old.vu0().set_vf(3, v);
            old.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            old.vu0().mul(0b1111, 4, 3, Src::Vec(3));
            old.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            old.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            old.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
            old.vu0().sqrt(4, 0);
            old.vu0().waitq();
            let v4 = crate::ps2f::Vec4 {
                x: VuF32(v[0]),
                y: VuF32(v[1]),
                z: VuF32(v[2]),
                w: VuF32(v[3]),
            };
            let len = speed_length(v4);
            vu0_scratch::set_vf(&mut new, 3, 0b1111, v4);
            len.leave(&mut new);
            assert_eq!(regs(&mut old), regs(&mut new), "{v:x?}");
        }
    }
}
