//! `soundsys_13` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-13`): the crowd
//! source-parameter setter and pitch-bend callback, the listener-view distance test, the
//! ambience loop start and the wipeout-recovery speech.
//!
//! The audio system, bank monitor, crowd voice, rider scripting objects, speech system and its
//! event contexts stay in guest RAM at their addresses and layout because other areas are still
//! register-level; fields are accessed through the named offsets below. Calls to every other
//! function stay `gcall`/`call_ptr` by address, so the call logs match the old bodies' (same-unit
//! calls included).
//!
//! `SSXAudioSystem_RiderSay207D` (0x2a0560) is native: `Math_SinCos` is the pure core
//! `ssx3_game_util::math_sincos::sin_cos` (no stack words), the heading vector `(cos, sin, 0, 0)`
//! is a Rust value, and the two direction dot products are `VuF32` math in the old VU0 macro order
//! on it and the riders' direction vectors; every other callee is still a `gcall` by address.
//!
//! Floats: the VU0 distance math of `IsCloserToSecondView` and the heading dot products of
//! `RiderSay207D` are `VuF32` math in the old VU0 operation order (`vsub`, `vmul`, then
//! `adda`/`madda`/`madd` with `vf6.x = 1.0`), bit for bit; the VF registers, `ACC.x` they wrote
//! are left in VU0 with their final values (and at the calls in between, the values the old body
//! left there). The comparisons use `FpuF32` (`c.lt.s`/`c.le.s` total order); the speech context
//! compares through the explicit `f12`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (also the stack
//! copies of `IsCloserToSecondView`'s vectors and the 128-bit `v0`/`v1` loads between them, its
//! `qmfc2`/`mtc1` copies of the two lengths in `a0`/`v1` and `f1`/`f0` and the `c.lt.s` condition
//! bit, and `RiderSay207D`'s copies of the dot products in `a0`/`v1`), the VU0 MAC/status flags,
//! the stale argument registers left for callees that ignore them, the `v0` leftovers of void
//! functions and the stack-local key copy of `StartAmbienceLoop` (the same unaligned 8-byte copy
//! goes straight from `.data` to the queue slot). Kernel services: none (all calls are game functions).

#[cfg(test)]
const CROWD_UPDATE_PITCH_BEND: u32 = 0x002a_68b0;
#[cfg(test)]
const FIND_VIEW_IN_RANGE: u32 = 0x0028_8b40;
use crate::abi::{mult, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, mul4, sub4, vu0_scratch};
use crate::sound_state::BankMonitorInstance;
use crate::soundsys_10::{bm, bm_mut, set_callback, set_position, table_set};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameCamera, GameModule, read_rider};
use ssx3_game_base::script_engine::{read_script_engine, script_engine};
use ssx3_game_base::vbase::vbase;
use ssx3_game_util::math_sincos::sin_cos;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SET_EVENT_CONTEXT: u32 = 0x002b_1458;

// --- Guest state. ------------------------------------------------------------------------------

/// `CrowdAudio` instance: 12-byte sources from `+0x20` (`+0` active, `+4` the value).
#[cfg(test)]
const CROWD_SOURCE_ACTIVE: u32 = 0x20;

/// `BankMonitorInstance`: the crowd-audio owner pointer read by the pitch-bend callback.
#[cfg(test)]
const VOICE_OWNER: u32 = 0x80;

/// `SSXAudioSystem` fields: the bank manager's virtual-base word (`cBankSys::_vb$12cBankManager`,
/// `+0`), push bank/sample arrays (`+4`, `+8`), the stream system's virtual-base word
/// (`cMusicSys::_vb$10cStreamSys`, `+0x118`, whose own first word names the bank manager), the
/// speech system subobject (`+0x5560`), the ambience loop gain (`+0x5830`) and started flag
/// (`+0x5834`). The virtual-base words are read with `audio_vbase`/`vbase`.
#[cfg(test)]
const AUDIO_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const AUDIO_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const AUDIO_PUSH_SAMPLE: u32 = 0x8;
#[cfg(test)]
const AUDIO_SND_ROOT: u32 = SsxAudio::MUSIC_SYS_VBASE;
const AUDIO_SPEECH_SYS: u32 = 0x5560;
const AMBIENCE_LOOP_GAIN: u32 = 0x5830;
#[cfg(test)]
const AMBIENCE_LOOP_STARTED: u32 = 0x5834;

/// `BankMonitor` / its push queue (at monitor `+0x1d8`): count (`+0x1f4`), 24-byte entry template
/// (`+0x1dc`), record table (`+0x1f8`), inline handle table (`+0x1fc`), slot array (`+0x40` of
/// the queue), and table pointers (`+0x34`, `+0x38`, `+0x3c` = gains, `+0x60`..`+0x84`).
const MON_QUEUE: u32 = 0x1d8;
#[cfg(test)]
const MON_PUSH_COUNT: u32 = 0x1f4;
#[cfg(test)]
const MON_PUSH_RECORDS: u32 = 0x1f8;
const MON_PUSH_TEMPLATE: u32 = 0x1dc;
const MON_PUSH_RECORD_SIZE: u32 = 0x18;
const MON_PUSH_SLOTS: u32 = 0x40;
/// The 8-byte callback key the ambience loop is pushed with (`.data` 0x4a3680).
const AMBIENCE_LOOP_KEY: u32 = 0x004a_3680;

/// `Rider`: the scripting-object vtable pointer (`+0x6c0`, an embedded object the typed rider does
/// not name).
const RIDER_SCRIPT_OBJ: u32 = 0x6c0;

/// Scripting-object vtable slots used here: `IsAI` (`+0x48`) and `GetPosition` (`+0x28`).
const VT_IS_AI: u32 = 0x48;
const VT_POSITION: u32 = 0x28;
/// The scripting object's direction getter slot (`+0x10`).
const VT_DIRECTION: u32 = 0x10;
/// `SSXAudioSystem`: the last-say time (`+0x582c`) and the world clock object field it is
/// compared with (`clock + 0xc` -> `+8`).
#[cfg(test)]
const AUDIO_LAST_SAY: u32 = 0x582c;
#[cfg(test)]
const CLOCK_TIME_PTR: u32 = 0xc;
#[cfg(test)]
const CLOCK_TIME: u32 = 0x8;
/// `RiderSay207D`: the minimum gap since the last say, in 60 Hz frames (10 s at any rate).
const SAY_MIN_GAP_FRAMES60: u32 = 600;
/// The speech lines of the overtake exchange.
const LINE_PASSED_RIVAL: u32 = 0x2080;
const LINE_PASSER_RIVAL: u32 = 0x207d;
const LINE_PASSED_ENEMY: u32 = 0x2081;
const LINE_PASSER_ENEMY: u32 = 0x207f;

/// `gp`-relative speech post-hook pointer (`+0x173c`) and listener radius (`+0x5e8`).
const GP_SPEECH_POST_HOOK: u32 = 0x173c;
const GP_LISTENER_RADIUS: u32 = 0x5e8;
/// `gp`-relative heading-difference thresholds (`-0x456c`, `-0x4568`, `-0x4564`) of
/// `RiderSay207D`.
const GP_SAY_NEAR: u32 = 0x456c;
const GP_SAY_FAR: u32 = 0x4568;
const GP_SAY_CLOSE: u32 = 0x4564;

/// The speech lines posted by `SpeechWipeoutRecover` for the three track categories.
const LINE_CAT1: u32 = 0x2088;
const LINE_CAT2: u32 = 0x20a0;
const LINE_OTHER: u32 = 0x20a1;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

// --- CrowdAudio_InstanceSetSourceParam (0x2a5cd8). ---------------------------------------------

/// `void CrowdAudio_InstanceSetSourceParam(Instance* inst, int source, int value)` (0x2a5cd8):
/// set an active source's parameter; a negative 64-bit source index is ignored.
pub fn crowd_audio_instance_set_source_param(c: &mut Cpu, inst: u32, source: u64, value: u64) {
    if (source as i64) < 0 {
        return;
    }
    let index = source as u32;
    if index < 15 {
        let active = c.read_object::<crate::sound_state::CrowdInstance, _>(inst, |i| {
            i.sources[index as usize][0]
        }) != 0;
        if active {
            c.object::<crate::sound_state::CrowdInstance>(inst).sources[index as usize][1] =
                value as u32;
        }
        return;
    }
    // A source index past the fifteen slots reads and writes outside the instance in
    // the old body, at the word the index names; it is lent for those two accesses.
    let slot = inst
        .wrapping_add(0x20)
        .wrapping_add(index.wrapping_mul(0xc));
    c.lend_at(&[slot], |c| {
        if c.bus.read32(slot) != 0 {
            c.bus.write32(slot.wrapping_add(4), value as u32);
        }
    });
}

// --- CrowdAudio_PitchBendCallback (0x2a77a8). --------------------------------------------------

/// `void CrowdAudio_PitchBendCallback(void* ctx, BankMonitorInstance* voice, float dt)`
/// (0x2a77a8): call `CrowdAudio_UpdatePitchBend(voice->owner, voice, dt)`; `ctx`, `a2`/`a3` and
/// `f12` are not read beyond the forwarded voice and float.
pub fn crowd_audio_pitch_bend_callback(c: &mut Cpu, voice: u32) -> R<()> {
    let owner = c.read_object::<BankMonitorInstance, _>(voice, |i| i.owner);
    let _ = crate::soundsys_14::call_crowd_audio_update_pitch_bend(c, owner, voice, c.f[12])?;
    Ok(())
}

// --- SSXAudioSystem_IsCloserToSecondView (0x288940). -------------------------------------------

/// `int SSXAudioSystem_IsCloserToSecondView(SSXAudioSystem* self, const Vec4* pos)`
/// (0x288940): 0 with fewer than two listener views, else 1 when view 1's squared distance to
/// `pos` is not greater than view 0's (the old `!(dot0 < dot1)` test, `c.lt.s` order).
///
/// VU0 is left as the old body leaves it: at the second `GetViewPos` call `vf3` holds view 0's
/// eye, `vf4` the vector at `pos` and `vf5` their difference; at the end `vf3`/`vf5` hold view
/// 1's difference and `vf4`, `vf6.x` and `ACC.x` the steps of its squared length.
pub fn ssx_audio_is_closer_to_second_view(c: &mut Cpu, this: u32, pos: u32) -> R<u32> {
    let _ = crate::ssxaudio_2::call_get_listener_count(c, this)?;
    if (c.g[V0][0] as i64) < 2 {
        return Ok(0);
    }
    let _ = crate::ssxaudio_3::call_ssx_audio_get_view_pos(c, 0)?;
    let p0 = c.g[V0][0] as u32;
    let first = eye_offset(c, p0, pos);
    vu0_scratch::set_vf(c, 3, 0b1111, vec4(first.eye));
    vu0_scratch::set_vf(c, 4, 0b1111, vec4(first.pos));
    vu0_scratch::set_vf(c, 5, 0b1111, vec4(first.diff));
    let _ = crate::ssxaudio_3::call_ssx_audio_get_view_pos(c, 1)?;
    let p1 = c.g[V0][0] as u32;
    let second = eye_offset(c, p1, pos);
    let dot0 = squared_length(first.diff);
    let dot1 = squared_length(second.diff);
    vu0_scratch::set_vf(c, 3, 0b1111, vec4(second.diff));
    vu0_scratch::set_vf(c, 5, 0b1111, vec4(second.diff));
    dot1.leave(c);
    Ok(if !dot0.value().lt(dot1.value()) { 1 } else { 0 })
}

/// The eye of a view, the vector at `pos` and their difference (`vsub`, all four lanes).
struct EyeOffset {
    eye: [VuF32; 4],
    pos: [VuF32; 4],
    diff: [VuF32; 4],
}

/// The eye of the view whose position record is at `view` (its camera `0x20` before it), less
/// the vector at `pos` (read as `lqc2` reads it: the low four address bits ignored).
fn eye_offset(c: &mut Cpu, view: u32, pos: u32) -> EyeOffset {
    let eye = c
        .read_object::<GameCamera, _>(view.wrapping_sub(0x20), |g| g.eye)
        .map(VuF32);
    // Usually a rider's position, which is typed.
    let pos = c.peek_span(pos & !0xf, 16, |c| vec_lanes(Addr(pos & !0xf).read_vec4(c)));
    EyeOffset {
        eye,
        pos,
        diff: sub4(eye, pos),
    }
}

/// The dot product of `v` with itself (all four lanes), as the old VU0 sequence makes it.
fn squared_length(v: [VuF32; 4]) -> VuDot {
    vu_dot(v, v)
}

/// The steps of the old VU0 dot-product sequence: `vf6.x = vf0.x + vf0.w` (1.0), `vf4 = vf3 *
/// vf5`, `ACC.x = vf4.x + vf4.y`, `ACC.x += vf6.x * vf4.z`, `vf4.x = ACC.x + vf6.x * vf4.w`.
#[derive(Clone, Copy)]
struct VuDot {
    /// `vf6.x`.
    one: VuF32,
    /// `vf4`: the lane products, with the dot product in x.
    prod: [VuF32; 4],
    /// `ACC.x`.
    acc: VuF32,
}

impl VuDot {
    /// The dot product, as the FPU reads it after `qmfc2`/`mtc1`.
    fn value(&self) -> FpuF32 {
        FpuF32(self.prod[0].0)
    }

    /// Leave `vf4`, `vf6.x` and `ACC.x` as the old sequence does.
    fn leave(&self, c: &mut Cpu) {
        vu0_scratch::set_vf(c, 4, 0b1111, vec4(self.prod));
        vu0_scratch::set_vf(c, 6, 0b1000, x_lane(self.one));
        vu0_scratch::set_acc(c, 0b1000, x_lane(self.acc));
    }
}

/// `a . b` over four lanes in the old VU0 order (`a` in `vf3`, `b` in `vf5`).
fn vu_dot(a: [VuF32; 4], b: [VuF32; 4]) -> VuDot {
    let one = VuF32::ZERO + VuF32::ONE;
    let p = mul4(a, b);
    let acc = VuF32::madd(p[0] + p[1], one, p[2]);
    let dot = VuF32::madd(acc, one, p[3]);
    VuDot {
        one,
        prod: [dot, p[1], p[2], p[3]],
        acc,
    }
}

fn vec_lanes(v: Vec4) -> [VuF32; 4] {
    [v.x, v.y, v.z, v.w]
}

fn vec4(v: [VuF32; 4]) -> Vec4 {
    let [x, y, z, w] = v;
    Vec4 { x, y, z, w }
}

/// A vector with `x` in its x lane (for a write of the x lane alone).
fn x_lane(x: VuF32) -> Vec4 {
    Vec4 {
        x,
        ..Vec4::default()
    }
}

// --- SSXAudioSystem_StartAmbienceLoop (0x2910e0). ---------------------------------------------

/// `void SSXAudioSystem_StartAmbienceLoop(SSXAudioSystem* sys)` (0x2910e0): once, push sample
/// 0x20 of bank 0 on the monitor's play queue (volume/pan 100/90/50/127, the system's ambience
/// gain, the ambience key), play it (`Audio_PlayPushedSound`) and mark it started.
pub fn ssx_audio_system_start_ambience_loop(c: &mut Cpu, sys: u32) -> R<()> {
    if read_audio(c, sys, |a| a.wind_playing) != 0 {
        return Ok(());
    }
    let mon = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    // New queue entry: count += 1, then copy the 24-byte template into the record.
    let count = bm(c, mon, |a| a.opts_inst as u32);
    bm_mut(c, mon, |a| a.opts_inst = count.wrapping_add(1) as i32);
    let count = bm(c, mon, |a| a.opts_inst as u32);
    let records = bm(c, mon, |a| a.opts_current);
    let off = mult(c, count, MON_PUSH_RECORD_SIZE);
    let record = records.wrapping_add(off);
    let w0 = Addr(mon.wrapping_add(MON_PUSH_TEMPLATE)).read_u64_unaligned(c);
    let w1 = Addr(mon.wrapping_add(MON_PUSH_TEMPLATE + 8)).read_u64_unaligned(c);
    let w2 = Addr(mon.wrapping_add(MON_PUSH_TEMPLATE + 16)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, w0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(record.wrapping_add(16)).write_u64_unaligned(c, w2);
    // Inline handle array entry = 0.
    let count = bm(c, mon, |a| a.opts_inst as u32);
    set_position(c, mon, count, 0);
    // Table 0x34 entry = 0.
    table_set(c, mon, |a| a.opts_pos_static, 4, 0, 0);
    // Table 0x38 entry = sign-extended first byte of the new record.
    let count = bm(c, mon, |a| a.opts_inst as u32);
    let base38 = bm(c, mon, |a| a.opts_base_vol);
    let records = bm(c, mon, |a| a.opts_current);
    let rec_off = mult(c, count, MON_PUSH_RECORD_SIZE);
    let first = c.lb(records.wrapping_add(rec_off)) as u32;
    wr32(c, base38.wrapping_add(count.wrapping_shl(2)), first);
    // Table 0x3c entry = 0.
    table_set(c, mon, |a| a.opts_vol_control, 4, 0, 0);
    // memset(&queue.slots[count], 0, 8).
    let count = bm(c, mon, |a| a.opts_inst as u32);
    let slot = mon
        .wrapping_add(MON_QUEUE)
        .wrapping_add(MON_PUSH_SLOTS)
        .wrapping_add(count.wrapping_shl(3));
    c.lend_at(&[slot], |c| ssx3_game_libc::mem::call_memset(c, slot, 0, 8))?;
    // The remaining entry parameters.
    table_set(c, mon, |a| a.opts_ptr, 4, 0, 0);
    table_set(c, mon, |a| a.opts_viewport, 4, 0, 0);
    table_set(c, mon, |a| a.opts_vanish, 4, 0, 0);
    table_set(c, mon, |a| a.opts_radius, 4, 0, 0);
    table_set(c, mon, |a| a.opts_delay, 16, 4, 0);
    table_set(c, mon, |a| a.opts_delay, 16, 0, 0x64);
    table_set(c, mon, |a| a.opts_delay, 16, 8, 0x5a);
    table_set(c, mon, |a| a.opts_delay, 16, 0xc, 0x32);
    table_set(c, mon, |a| a.opts_external_vol, 4, 0, 0);
    table_set(c, mon, |a| a.opts_two_player_pan, 4, 0, 0);
    table_set(c, mon, |a| a.opts_two_player_side, 4, 0, 0);
    table_set(c, mon, |a| a.opts_map_to_max_vol, 4, 0, 0x7f);
    table_set(c, mon, |a| a.opts_close_on_end, 4, 0, 1);
    // pushBank[count] = 0; pushSample[count] = 0x20.
    let mon_now = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let bank_base = read_audio(c, sys, |a| a.bank_sys_bank);
    let count = bm(c, mon_now, |a| a.opts_inst as u32);
    wr32(c, bank_base.wrapping_add(count.wrapping_shl(2)), 0);
    let mon_now = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let sample_base = read_audio(c, sys, |a| a.bank_sys_patch);
    let count = bm(c, mon_now, |a| a.opts_inst as u32);
    wr32(c, sample_base.wrapping_add(count.wrapping_shl(2)), 0x20);
    // Through (*sys->sndRoot): gains[count] = &sys->ambienceGain (the typed `wind_volume`; the
    // bank monitor reads the gain through this pointer and resolves it where it uses it).
    let root = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let root_mon = vbase(c, root);
    let count = bm(c, root_mon, |a| a.opts_inst as u32);
    let gains = bm(c, root_mon, |a| a.opts_vol_control);
    wr32(
        c,
        gains.wrapping_add(count.wrapping_shl(2)),
        sys.wrapping_add(AMBIENCE_LOOP_GAIN),
    );
    // Table 0x7c[count] = 0.
    let root = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let root_mon = vbase(c, root);
    let count = bm(c, root_mon, |a| a.opts_inst as u32);
    let table = bm(c, root_mon, |a| a.opts_close_on_end);
    wr32(c, table.wrapping_add(count.wrapping_shl(2)), 0);
    // Slots[count] = the 8-byte ambience key (the old body copied it from .data through a
    // stack-local pair of ldl/ldr and sdl/sdr).
    let root = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let root_mon = vbase(c, root);
    let key = Addr(AMBIENCE_LOOP_KEY).read_u64_unaligned(c);
    let count = bm(c, root_mon, |a| a.opts_inst as u32);
    set_callback(c, root_mon, count, key);
    let _ = crate::soundsys_15::call_audio_play_pushed_sound(c, sys)?;
    with_audio(c, sys, |a| a.wind_playing = 1);
    Ok(())
}

// --- SSXAudioSystem_SpeechWipeoutRecover (0x2a02d8). -------------------------------------------

/// Register a speech event context for `line`: `SetEventContext(speech, 0, line, rider,
/// Rider_GetCharacter(rider), 0, 0, f12 = 0.0f)`; whether it was accepted.
fn speech_set_context(c: &mut Cpu, speech: u32, rider: u32, line: u32) -> R<bool> {
    let _ = ssx3_game_ai::rider_16::call_rider_get_character(c, rider)?;
    let character = c.g[V0][0];
    let args = Args::whole(&[sx(speech), 0, line as u64, sx(rider), character, 0, 0]).float(0, 0);
    Ok(icall(c, SET_EVENT_CONTEXT, &args)?.v0 != 0)
}

/// Post a line through the speech post hook (`gp+0x173c`) with speech mask and priority.
fn speech_post_line(c: &mut Cpu, line: u32, mask: u64, priority: u64) -> R<()> {
    let _ = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, line)?;
    let id = c.g[V0][0];
    let hook = c.lw(gp(c).wrapping_add(GP_SPEECH_POST_HOOK)) as u32;
    icall(c, hook, &Args::whole(&[id, 2, mask, priority]))?;
    Ok(())
}

/// `void SSXAudioSystem_SpeechWipeoutRecover(SSXAudioSystem* sys, Rider* rider)` (0x2a02d8):
/// the "back on the board" speech after a wipeout. Only with speech volume on, outside replays,
/// before the finish, for the followed rider when the rider is an AI or not a local human, with
/// the speech instance ready and a listener view in range; then posts the line for the track's
/// category (1: 0x2088, 2: 0x20a0, else 0x20a1) with priority 1 (track group 5 or event mode 4)
/// or 3.
pub fn ssx_audio_speech_wipeout_recover(c: &mut Cpu, sys: u32, rider: u32) -> R<()> {
    let _ = crate::soundsys_12::call_ssx_audio_system_is_speech_volume_on(c, sys)?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = crate::audio_update::call_is_replay_playing(c)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let progress = FpuF32::from_f32(read_rider(c, rider, |x| x.finish_time));
    if FpuF32::ZERO.le(progress) {
        return Ok(());
    }
    let obj = rider.wrapping_add(RIDER_SCRIPT_OBJ);
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(VT_IS_AI)) as u32;
    let target = rd32(c, vt.wrapping_add(VT_IS_AI).wrapping_add(4));
    let _ = gcall(c, target, [obj.wrapping_add(delta)])?;
    let mut ai_or_nonlocal = c.g[V0][0] != 0;
    if !ai_or_nonlocal {
        let local = read_rider(c, rider, |x| x.is_local);
        if local == 0 {
            ai_or_nonlocal = true;
        }
    }
    if ai_or_nonlocal {
        let _ = crate::audio_update::call_find_rider(c, u32::MAX)?;
        if c.g[V0][0] != sx(rider) {
            return Ok(());
        }
    }
    let speech = sys.wrapping_add(AUDIO_SPEECH_SYS);
    let _ = crate::bankmonitor_5::call_speech_system_is_instance_ready(c, speech, 0)?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = crate::soundsys_15::call_ssx_audio_system_get_rider_speech_mask(c, rider)?;
    let mask = c.g[V0][0];
    let _ = crate::bankmanager_2::call_ssx_audio_system_is_track_group5(c, sys)?;
    let mut priority = 1u64;
    if c.g[V0][0] == 0 {
        let _ = crate::soundsys_4::call_ssx_audio_system_is_event_mode4(c)?;
        if c.g[V0][0] == 0 {
            priority = 3;
        }
    }
    // Heard by a listener view?
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(VT_POSITION)) as u32;
    let target = rd32(c, vt.wrapping_add(VT_POSITION).wrapping_add(4));
    let _ = gcall(c, target, [obj.wrapping_add(delta)])?;
    let pos = c.g[V0][0] as u32;
    let radius = c.bus.read32(gp(c).wrapping_add(GP_LISTENER_RADIUS));
    let _ = crate::ssxaudio_3::call_ssx_audio_find_view_in_range(c, sys, pos, radius)?;
    if (c.g[V0][0] as i64) < 0 {
        return Ok(());
    }
    // Track category picks the line.
    let _ = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
    let _lib = c.g[V0][0] as u32;
    let _ = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let _iface = c.g[V0][0] as u32;
    let _ = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let track_ptr = c.g[V0][0] as u32;
    let track_id = rd32(c, track_ptr);
    let _ = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, track_id)?;
    let category = c.g[V0][0];
    if category == 1 {
        if !speech_set_context(c, speech, rider, LINE_CAT1)? {
            return Ok(());
        }
        speech_post_line(c, LINE_CAT1, mask, priority)?;
        return Ok(());
    }
    if category == 2 {
        if !speech_set_context(c, speech, rider, LINE_CAT2)? {
            return Ok(());
        }
        speech_post_line(c, LINE_CAT2, mask, priority)?;
        return Ok(());
    }
    if !speech_set_context(c, speech, rider, LINE_OTHER)? {
        return Ok(());
    }
    speech_post_line(c, LINE_OTHER, mask, priority)?;
    Ok(())
}

// --- SSXAudioSystem_RiderSay207D (0x2a0560). ----------------------------------------------------

/// Call the scripting object's virtual method at `slot` (`{ short delta; short; fn }`): the
/// object is `rider + 0x6c0`, its vtable pointer is read now, `this = obj + delta`.
fn script_vcall(c: &mut Cpu, rider: u32, slot: u32) -> R<u64> {
    let obj = rider.wrapping_add(RIDER_SCRIPT_OBJ);
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let target = rd32(c, vt.wrapping_add(slot).wrapping_add(4));
    let _ = gcall(c, target, [obj.wrapping_add(delta)])?;
    Ok(c.g[V0][0])
}

/// `IsAI() || !local`: the rider speaks for itself only when it is an AI rider or not a local
/// human (the scripting object's `IsAI`, then the local flag `rider + 0x87c`).
fn is_ai_or_nonlocal(c: &mut Cpu, rider: u32) -> R<bool> {
    if script_vcall(c, rider, VT_IS_AI)? != 0 {
        return Ok(true);
    }
    Ok(read_rider(c, rider, |x| x.is_local) == 0)
}

/// `dir . v` as the old VU0 macro sequence computes it (`vmul`, then the x lane of
/// `adda`/`madda`/`madd` over y, z and w): the four-lane dot product of the heading `dir`
/// (`vf3`) and a rider's direction vector (`vf5`).
fn heading_dot(dir: [VuF32; 4], v: [VuF32; 4]) -> VuDot {
    vu_dot(dir, v)
}

/// The 16-byte vector at `at`, as `lqc2` reads it (the low four address bits ignored).
fn direction_at(c: &mut Cpu, at: u32) -> [VuF32; 4] {
    c.peek_at(&[at], |c| vec_lanes(Addr(at & !0xf).read_vec4(c)))
}

/// Post a speech line through the post hook (`gp + 0x173c`) with `argc` arguments: the
/// `SPCH_MakeId(1, 0, line)` id, `argc`, the speech mask and the priority (and `extra` in `t0`
/// for the three-argument form).
fn speech_post_say(
    c: &mut Cpu,
    line: u32,
    argc: u64,
    mask: u64,
    priority: u64,
    extra: Option<u64>,
) -> R<()> {
    let _ = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, line)?;
    let id = c.g[V0][0];
    let hook = c.lw(gp(c).wrapping_add(GP_SPEECH_POST_HOOK)) as u32;
    let args = Args::whole(&[id, argc, mask, priority]);
    let args = match extra {
        Some(t0) => args.int(4, t0),
        None => args,
    };
    icall(c, hook, &args)?;
    Ok(())
}

/// `void SSXAudioSystem_RiderSay207D(SSXAudioSystem* sys, Rider* a, Rider* b)` (0x2a0560,
/// `cSSXAudio_SpeakOvertake`): the taunt exchange when rider `a` passes rider `b`. Only with
/// speech volume on, the script engine's `mPlayingNISList` equal to 2, outside replays, with both
/// riders in a state `0x123168` accepts, at least 600 clock ticks after the last say, both
/// riders before the finish (progress below 0), the pair audible to the followed rider (one of
/// them is the followed rider unless both are AI or non-local humans), the speech instance
/// ready and both riders in the same listener view. The heading `(cos, sin)` of `b` is dotted
/// with both riders' direction vectors; the difference must lie between the near and far
/// thresholds. Then, by their rivalry (`GetRiderRivalry`): 2 posts lines 0x2081 (for `a`, if its
/// event context is accepted) and 0x207f (for `b`); 0 or 1 posts 0x2080 (for `a`, three-argument
/// form with the voice mask `| 0x1000`) and 0x207d (for `b`); anything else says nothing. The
/// priority word is 2 when the difference reaches the close threshold, else 1.
///
/// `Math_SinCos` is the pure core (no stack out-words); the heading vector and both dot products
/// are Rust values, left in VU0 (`vf3` the heading, `vf5` the direction, `vf4`/`vf6.x`/`ACC.x` the
/// dot product's steps) as the old body leaves them at each later call. The `t0` word of the
/// two-argument posts is not set (the hook reads it only for `argc == 3`).
pub fn ssx_audio_system_rider_say_207d(c: &mut Cpu, sys: u32, a: u32, b: u32) -> R<()> {
    let _ = crate::soundsys_12::call_ssx_audio_system_is_speech_volume_on(c, sys)?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let engine = script_engine(c);
    if read_script_engine(c, engine, |e| e.playing_nis_list) != 2 {
        return Ok(());
    }
    let _ = crate::audio_update::call_is_replay_playing(c)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let _ = ssx3_game_ai::rider_16::call_rider_get_player_character_info(c, a)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let _ = ssx3_game_ai::rider_16::call_rider_get_player_character_info(c, b)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let _ = crate::audio_update::call_get_game_module(c)?;
    let clock = c.g[V0][0] as u32;
    let time_ptr = c.read_object::<GameModule, _>(clock, |g| g.ai);
    let last = read_audio(c, sys, |a| a.grunt_cycle) as u32;
    let now = c.read_object::<Ai, _>(time_ptr, |a| a.tick) as u32;
    let gap = ssx3_game_base::tick::ticks_from_frames60(c, SAY_MIN_GAP_FRAMES60);
    if i64::from(now.wrapping_sub(last) as i32) < i64::from(gap) {
        return Ok(());
    }
    if FpuF32::ZERO.le(FpuF32::from_f32(read_rider(c, a, |x| x.finish_time))) {
        return Ok(());
    }
    if FpuF32::ZERO.le(FpuF32::from_f32(read_rider(c, b, |x| x.finish_time))) {
        return Ok(());
    }
    let a_self = is_ai_or_nonlocal(c, a)?;
    let b_self = is_ai_or_nonlocal(c, b)?;
    let _ = crate::audio_update::call_find_rider(c, u32::MAX)?;
    let followed = c.g[V0][0];
    if a_self && b_self && sx(a) != followed && sx(b) != followed {
        return Ok(());
    }
    let speech = sys.wrapping_add(AUDIO_SPEECH_SYS);
    let _ = crate::bankmonitor_5::call_speech_system_is_instance_ready(c, speech, 0)?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    // Both riders must be heard by the same listener view.
    let pos_a = script_vcall(c, a, VT_POSITION)? as u32;
    let radius = c.bus.read32(gp(c).wrapping_add(GP_LISTENER_RADIUS));
    let _ = crate::ssxaudio_3::call_ssx_audio_find_view_in_range(c, sys, pos_a, radius)?;
    let view_a = c.g[V0][0];
    if (view_a as i64) < 0 {
        return Ok(());
    }
    let pos_b = script_vcall(c, b, VT_POSITION)? as u32;
    let radius = c.bus.read32(gp(c).wrapping_add(GP_LISTENER_RADIUS));
    let _ = crate::ssxaudio_3::call_ssx_audio_find_view_in_range(c, sys, pos_b, radius)?;
    if view_a != c.g[V0][0] {
        return Ok(());
    }
    // Heading of b against both riders' directions.
    let heading = FpuF32::from_f32(read_rider(c, b, |x| x.path_heading));
    let (sin, cos) = sin_cos(heading);
    let dir = [VuF32(cos.0), VuF32(sin.0), VuF32::ZERO, VuF32::ZERO];
    let dir_a = script_vcall(c, a, VT_DIRECTION)? as u32;
    let va = direction_at(c, dir_a);
    let dot_a = heading_dot(dir, va);
    // VU0 at the next call: the heading in `vf3`, rider a's direction in `vf5`, its product.
    vu0_scratch::set_vf(c, 3, 0b1111, vec4(dir));
    vu0_scratch::set_vf(c, 5, 0b1111, vec4(va));
    dot_a.leave(c);
    let dir_b = script_vcall(c, b, VT_DIRECTION)? as u32;
    let vb = direction_at(c, dir_b);
    let dot_b = heading_dot(dir, vb);
    vu0_scratch::set_vf(c, 5, 0b1111, vec4(vb));
    dot_b.leave(c);
    let diff = dot_a.value() - dot_b.value();
    let near = FpuF32(c.lw(gp(c).wrapping_sub(GP_SAY_NEAR)) as u32);
    if !near.lt(diff) {
        return Ok(());
    }
    let far = FpuF32(c.lw(gp(c).wrapping_sub(GP_SAY_FAR)) as u32);
    if !diff.lt(far) {
        return Ok(());
    }
    let _ = crate::soundsys_15::call_ssx_audio_system_get_rider_speech_mask(c, a)?;
    let mask_a = c.g[V0][0];
    let _ = crate::soundsys_15::call_ssx_audio_system_get_rider_voice_mask(c, sys, b)?;
    let voice_b = c.g[V0][0];
    let _ = crate::soundsys_15::call_ssx_audio_system_get_rider_speech_mask(c, b)?;
    let mask_b = c.g[V0][0];
    let close = FpuF32(c.lw(gp(c).wrapping_sub(GP_SAY_CLOSE)) as u32);
    let priority = if close.le(diff) { 2u64 } else { 1 };
    let _ = crate::soundsys_15::call_ssx_audio_system_get_rider_rivalry(c, sys, a, b)?;
    let rivalry = c.g[V0][0];
    if rivalry == 2 {
        if speech_set_context(c, speech, a, LINE_PASSED_ENEMY)? {
            speech_post_say(c, LINE_PASSED_ENEMY, 2, mask_a, priority, None)?;
        }
        if !speech_set_context(c, speech, b, LINE_PASSER_ENEMY)? {
            return Ok(());
        }
        speech_post_say(c, LINE_PASSER_ENEMY, 2, mask_b, priority, None)?;
        return Ok(());
    }
    if rivalry >= 2 {
        return Ok(());
    }
    if speech_set_context(c, speech, a, LINE_PASSED_RIVAL)? {
        speech_post_say(
            c,
            LINE_PASSED_RIVAL,
            3,
            mask_a,
            priority,
            Some(voice_b | 0x1000),
        )?;
    }
    if !speech_set_context(c, speech, b, LINE_PASSER_RIVAL)? {
        return Ok(());
    }
    speech_post_say(c, LINE_PASSER_RIVAL, 2, mask_b, priority, None)?;
    Ok(())
}

/// Read a 32-bit word as a `lw` leaves it (sign-extended).
#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Store the low 32 bits of `v` with `sw`.
#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_crowd_audio_instance_set_source_param(c: &mut Cpu) {
    adapt(c, e_crowd_audio_instance_set_source_param)
}

fn e_crowd_audio_instance_set_source_param(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_instance_set_source_param(c, a.w(0), a.d(1), a.d(2));
    Ok(Out::VOID)
}

fn a_crowd_audio_pitch_bend_callback(c: &mut Cpu) {
    adapt(c, e_crowd_audio_pitch_bend_callback)
}

fn e_crowd_audio_pitch_bend_callback(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_pitch_bend_callback(c, a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_is_closer_to_second_view(c: &mut Cpu) {
    adapt(c, e_ssx_audio_is_closer_to_second_view)
}

fn e_ssx_audio_is_closer_to_second_view(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_is_closer_to_second_view(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_ssx_audio_system_start_ambience_loop(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_start_ambience_loop)
}

fn e_ssx_audio_system_start_ambience_loop(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_start_ambience_loop(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_speech_wipeout_recover(c: &mut Cpu) {
    adapt(c, e_ssx_audio_speech_wipeout_recover)
}

fn e_ssx_audio_speech_wipeout_recover(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_speech_wipeout_recover(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_rider_say_207d(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_rider_say_207d)
}

fn e_ssx_audio_system_rider_say_207d(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_rider_say_207d(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_StartAmbienceLoop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_start_ambience_loop(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002910e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_start_ambience_loop)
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
        let r = ssx_audio_system_start_ambience_loop(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_RiderSay207D called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_rider_say_207d(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a0560;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_rider_say_207d)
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
        let r = ssx_audio_system_rider_say_207d(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_InstanceSetSourceParam called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_instance_set_source_param(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a5cd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_instance_set_source_param)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        crowd_audio_instance_set_source_param(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsCloserToSecondView called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_is_closer_to_second_view(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00288940;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_is_closer_to_second_view)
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
        let r = ssx_audio_is_closer_to_second_view(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_0560,
        a_ssx_audio_system_rider_say_207d,
        "SSXAudioSystem_RiderSay207D",
    ),
    (
        0x002a_5cd8,
        a_crowd_audio_instance_set_source_param,
        "CrowdAudio_InstanceSetSourceParam",
    ),
    (
        0x002a_77a8,
        a_crowd_audio_pitch_bend_callback,
        "CrowdAudio_PitchBendCallback",
    ),
    (
        0x0028_8940,
        a_ssx_audio_is_closer_to_second_view,
        "SSXAudioSystem_IsCloserToSecondView",
    ),
    (
        0x0029_10e0,
        a_ssx_audio_system_start_ambience_loop,
        "SSXAudioSystem_StartAmbienceLoop",
    ),
    (
        0x002a_02d8,
        a_ssx_audio_speech_wipeout_recover,
        "SSXAudioSystem_SpeechWipeoutRecover",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const RIDER_PROGRESS: u32 = 0x470;
    const RIDER_LOCAL: u32 = 0x87c;
    const RIDER_HEADING: u32 = 0x4cc;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, store32};
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::vbase::VbPtr;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_13`).
    const GATE: u32 = DATA + 0x23a0;
    const MAGIC: u32 = 0x5e20_002b;

    // Script/counter/result words: DATA + 0x10000 .. 0x10000 + 0x200.
    const RES: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10040;
    const CTX_JOURNAL: u32 = DATA + 0x18000;

    // Config words.
    const CFG_COUNT: u32 = 0x00;
    const CFG_VIEW0: u32 = 0x04;
    const CFG_VIEW1: u32 = 0x08;
    const CFG_VOL_ON: u32 = 0x0c;
    const CFG_REPLAY: u32 = 0x10;
    const CFG_FIND_RIDER: u32 = 0x14;
    const CFG_INSTANCE_READY: u32 = 0x18;
    const CFG_SPEECH_MASK: u32 = 0x1c;
    const CFG_GROUP5: u32 = 0x20;
    const CFG_MODE4: u32 = 0x24;
    const CFG_VIEW_RESULT: u32 = 0x28;
    const CFG_BE_LIB: u32 = 0x2c;
    const CFG_IFACE: u32 = 0x30;
    const CFG_TRACK_PTR: u32 = 0x34;
    const CFG_CATEGORY: u32 = 0x38;
    const CFG_CTX_ACCEPT: u32 = 0x3c;
    const CFG_CHARACTER: u32 = 0x40;
    const CFG_CTX_CALLS: u32 = 0x44;
    // RiderSay207D words.
    const CFG_STATE_A: u32 = 0x48;
    const CFG_STATE_B: u32 = 0x4c;
    const CFG_CLOCK: u32 = 0x50;
    const CFG_VOICE_MASK: u32 = 0x54;
    const CFG_RIVALRY: u32 = 0x58;
    const CFG_SPEECH_MASK_B: u32 = 0x60;
    const CFG_VIEW_N: u32 = 0x64;
    const CFG_VIEW_SPLIT: u32 = 0x68;
    const CFG_VIEW_RESULT2: u32 = 0x6c;
    const CFG_HOOK_N: u32 = 0x70;
    const CFG_MOVE: u32 = 0x74;

    // Fixture objects: DATA + 0x20000 .. 0x30000 (the rider spans +0x21000..+0x218a0).
    const SYS: u32 = DATA + 0x20000;
    const VOICE: u32 = DATA + 0x20200;
    const INST: u32 = DATA + 0x20300;
    const RIDER: u32 = DATA + 0x21000;
    const VT: u32 = DATA + 0x21a00;
    const VIEW0: u32 = DATA + 0x21b00;
    const VIEW1: u32 = DATA + 0x21c00;
    /// `Rider::position` of a rider of its own.
    const POS: u32 = POS_RIDER + 0x110;
    const POS_RIDER: u32 = DATA + 0x26000;
    const TRACK: u32 = DATA + 0x21e00;

    // `RiderSay207D` fixture: two riders with their own scripting vtables and direction
    // vectors, the clock objects and the game-state word.
    const RIDER_A: u32 = DATA + 0x28000;
    const VT_A: u32 = DATA + 0x28a00;
    const VEC_A: u32 = DATA + 0x28b00;
    const RIDER_B: u32 = DATA + 0x2a000;
    const VT_B: u32 = DATA + 0x2aa00;
    const VEC_B: u32 = DATA + 0x2ab00;
    const CLOCK: u32 = DATA + 0x2c000;
    const TIME_OBJ: u32 = DATA + 0x2c100;
    const ENGINE: u32 = DATA + 0x2c200;

    const MON: u32 = DATA + 0x22000;
    const MON2: u32 = DATA + 0x22400;
    const ROOT: u32 = DATA + 0x22800;
    const PUSH_BANK: u32 = DATA + 0x22900;
    const PUSH_SAMPLE: u32 = DATA + 0x22a00;
    const TABLES: u32 = DATA + 0x23000;

    /// The callback addresses used through the miss hook (unregistered -> fake_det).
    const HOOK_PTR: u32 = fakes::FAKE;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Gated fake for a callee that answers a word from `CFG+reg` (sign-extended like an int
    /// result), or runs a small body.
    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, $cfg:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let v = c.bus.read32(CFG + $cfg);
                answer(c, v);
            }
        };
        ($name:ident, $shard:ident, $slot:ident, $gen:ident |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    // --- CrowdAudio_InstanceSetSourceParam fake-free boundary. ---------------------------------

    gated_fake!(
        fake_crowd_update,
        s08,
        OVERRIDE_002A68B0,
        f_002a68b0__generated | c | {
            answer(c, 0);
        }
    );

    // --- IsCloserToSecondView fakes. -----------------------------------------------------------

    gated_fake!(
        fake_listener_count,
        s07,
        OVERRIDE_00288CE8,
        f_00288ce8__generated,
        CFG_COUNT
    );

    gated_fake!(
        fake_view_pos,
        s07,
        OVERRIDE_00288AC0,
        f_00288ac0__generated | c | {
            let index = c.g[A1][0] as u32 & 1;
            let v = c
                .bus
                .read32(CFG + if index == 0 { CFG_VIEW0 } else { CFG_VIEW1 });
            // The position is read again after this call.
            if index == 1 && c.bus.read32(CFG + CFG_MOVE) != 0 {
                store32(c, POS, 8.0f32.to_bits());
            }
            answer(c, v);
        }
    );

    // --- StartAmbienceLoop fakes. --------------------------------------------------------------

    gated_fake!(
        fake_memset,
        s15,
        OVERRIDE_00416210,
        f_00416210__generated | c | {
            let dest = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let count = c.g[A2][0] as u32;
            for i in 0..count {
                c.bus.write8(dest.wrapping_add(i), val);
            }
            c.g[V0][0] = c.g[A0][0];
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_play_pushed,
        s07,
        OVERRIDE_002906B8,
        f_002906b8__generated | c | {
            answer(c, 0);
        }
    );

    // --- SpeechWipeoutRecover fakes. -----------------------------------------------------------

    gated_fake!(
        fake_volume_on,
        s08,
        OVERRIDE_0029F0A0,
        f_0029f0a0__generated,
        CFG_VOL_ON
    );
    gated_fake!(
        fake_replay,
        s07,
        OVERRIDE_00288AE0,
        f_00288ae0__generated,
        CFG_REPLAY
    );
    gated_fake!(
        fake_find_rider,
        s07,
        OVERRIDE_00285D98,
        f_00285d98__generated,
        CFG_FIND_RIDER
    );
    gated_fake!(
        fake_instance_ready,
        s08,
        OVERRIDE_002B0E28,
        f_002b0e28__generated,
        CFG_INSTANCE_READY
    );
    // `GetRiderSpeechMask(rider)`: rider B has its own word (`RiderSay207D` asks for both).
    gated_fake!(
        fake_speech_mask,
        s08,
        OVERRIDE_0029F330,
        f_0029f330__generated | c | {
            let who = c.g[A0][0] as u32;
            let at = if who == RIDER_B {
                CFG_SPEECH_MASK_B
            } else {
                CFG_SPEECH_MASK
            };
            let v = c.bus.read32(CFG + at);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_group5,
        s08,
        OVERRIDE_002A3F90,
        f_002a3f90__generated,
        CFG_GROUP5
    );
    gated_fake!(
        fake_mode4,
        s08,
        OVERRIDE_002A4040,
        f_002a4040__generated,
        CFG_MODE4
    );
    // `FindViewInRange`: the second call answers its own word when `CFG_VIEW_SPLIT` is set.
    gated_fake!(
        fake_view_result,
        s07,
        OVERRIDE_00288B40,
        f_00288b40__generated | c | {
            let n = c.bus.read32(CFG + CFG_VIEW_N);
            c.bus.write32(CFG + CFG_VIEW_N, n.wrapping_add(1));
            let at = if n == 1 && c.bus.read32(CFG + CFG_VIEW_SPLIT) != 0 {
                CFG_VIEW_RESULT2
            } else {
                CFG_VIEW_RESULT
            };
            let v = c.bus.read32(CFG + at);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_be_library,
        s07,
        OVERRIDE_0028B1E8,
        f_0028b1e8__generated,
        CFG_BE_LIB
    );
    gated_fake!(
        fake_iface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        CFG_IFACE
    );
    gated_fake!(
        fake_track,
        s01,
        OVERRIDE_00144BC0,
        f_00144bc0__generated,
        CFG_TRACK_PTR
    );
    gated_fake!(
        fake_category,
        s08,
        OVERRIDE_002A1E20,
        f_002a1e20__generated,
        CFG_CATEGORY
    );
    gated_fake!(
        fake_character,
        s00,
        OVERRIDE_00123128,
        f_00123128__generated,
        CFG_CHARACTER
    );

    // `SpeechSystem_SetEventContext`: journal all argument lanes (including t0-t2 and f12)
    // and answer the scripted acceptance.
    gated_fake!(
        fake_set_event_context,
        s08,
        OVERRIDE_002B1458,
        f_002b1458__generated | c | {
            let idx = c.bus.read32(CFG + CFG_CTX_CALLS);
            c.bus.write32(CFG + CFG_CTX_CALLS, idx.wrapping_add(1));
            let base = CTX_JOURNAL + (idx & 7) * 0x40;
            for (i, r) in [A0, A1, A2, A3, T0, T1, T2].into_iter().enumerate() {
                c.bus.write64(base + 8 * i as u32, c.g[r][0]);
            }
            c.bus.write32(base + 0x38, c.f[12]);
            // One acceptance bit per call, in call order.
            let accepted = (c.bus.read32(CFG + CFG_CTX_ACCEPT) >> (idx & 31)) & 1;
            answer(c, accepted);
        }
    );

    // `SPCH_MakeId(1, 0, line)`: build the id from the line argument and answer it.
    gated_fake!(
        fake_make_id,
        s14,
        OVERRIDE_003D8008,
        f_003d8008__generated | c | {
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0] as u32;
            let line = c.g[A2][0] as u32;
            let id = (a0 & 0xff) << 24 | (a1 & 0xff) << 16 | (line & 0xffff);
            c.g[V0][0] = sx(id);
            c.pc = c.g[RA][0] as u32;
        }
    );

    // --- RiderSay207D fakes. -------------------------------------------------------------------

    // `0x123168(rider)`: a rider state, answered per rider.
    gated_fake!(
        fake_rider_state,
        s00,
        OVERRIDE_00123168,
        f_00123168__generated | c | {
            let who = c.g[A0][0] as u32;
            let at = if who == RIDER_B {
                CFG_STATE_B
            } else {
                CFG_STATE_A
            };
            let v = c.bus.read32(CFG + at);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_clock_owner,
        s07,
        OVERRIDE_0028B1C8,
        f_0028b1c8__generated,
        CFG_CLOCK
    );
    gated_fake!(
        fake_voice_mask,
        s08,
        OVERRIDE_002A1D48,
        f_002a1d48__generated,
        CFG_VOICE_MASK
    );
    // `GetRiderRivalry`: a whole 64-bit answer.
    gated_fake!(
        fake_rivalry,
        s08,
        OVERRIDE_002A1820,
        f_002a1820__generated | c | {
            c.g[V0][0] = c.bus.read64(CFG + CFG_RIVALRY);
            c.pc = c.g[RA][0] as u32;
        }
    );
    // The speech post hook of the `RiderSay207D` test (a real function address whose slot this
    // fake takes over): journal `(a0, a1, a2, a3, t0)`, `t0` only for the three-argument form.
    gated_fake!(
        fake_post_hook,
        s08,
        OVERRIDE_002B49E0,
        f_002b49e0__generated | c | {
            let n = c.bus.read32(CFG + CFG_HOOK_N);
            c.bus.write32(CFG + CFG_HOOK_N, n.wrapping_add(1));
            let base = DATA + 0x18400 + (n & 3) * 0x40;
            let argc = c.g[A1][0];
            for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
                c.bus.write64(base + 8 * i as u32, c.g[r][0]);
            }
            let t0 = if argc == 3 { c.g[T0][0] } else { 0 };
            c.bus.write64(base + 0x20, t0);
            answer(c, 0);
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x002a_68b0, fake_crowd_update);
            hook(0x0028_8ce8, fake_listener_count);
            hook(0x0028_8ac0, fake_view_pos);
            hook(0x0041_6210, fake_memset);
            hook(0x0029_06b8, fake_play_pushed);
            hook(0x0029_f0a0, fake_volume_on);
            hook(0x0028_8ae0, fake_replay);
            hook(0x0028_5d98, fake_find_rider);
            hook(0x002b_0e28, fake_instance_ready);
            hook(0x0029_f330, fake_speech_mask);
            hook(0x002a_3f90, fake_group5);
            hook(0x002a_4040, fake_mode4);
            hook(0x0028_8b40, fake_view_result);
            hook(0x0028_b1e8, fake_be_library);
            hook(0x0014_dd58, fake_iface);
            hook(0x0014_4bc0, fake_track);
            hook(0x002a_1e20, fake_category);
            hook(0x0012_3128, fake_character);
            hook(0x002b_1458, fake_set_event_context);
            hook(0x003d_8008, fake_make_id);
            hook(0x0012_3168, fake_rider_state);
            hook(0x0028_b1c8, fake_clock_owner);
            hook(0x002a_1d48, fake_voice_mask);
            hook(0x002a_1820, fake_rivalry);
            hook(0x002b_49e0, fake_post_hook);
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// A table pointer array inside the fixture range: the 14 queue table pointers.
    const TABLE_OFFSETS: [u32; 14] = [
        0x20, 0x34, 0x38, 0x3c, 0x60, 0x64, 0x68, 0x6c, 0x70, 0x74, 0x78, 0x7c, 0x80, 0x84,
    ];

    fn setup_monitor(c: &mut Cpu, r: &mut Rng, mon: u32, tables: u32, count: u32) {
        fill(c, r, mon, 0x280 / 4);
        put32(c, mon + MON_PUSH_COUNT, count);
        fill(c, r, mon + MON_PUSH_TEMPLATE, 6);
        for (i, off) in TABLE_OFFSETS.iter().enumerate() {
            let table = tables + 0x80 * i as u32;
            fill(c, r, table, 0x80 / 4);
            put32(c, mon + MON_QUEUE + *off, table);
        }
        let records = tables + 0x1000;
        fill(c, r, records, 0x80 / 4);
        put32(c, mon + MON_PUSH_RECORDS, records);
    }

    // --- CrowdAudio_InstanceSetSourceParam boundary. -------------------------------------------

    // Branches: negative 64-bit source (directly negative and high-word negative with a zero low
    // word: both return without any store), non-negative source (low word 0..8) with active or
    // inactive source slot; full 64-bit value stored low word; source 15, whose words are the
    // count and the handle after the fifteen.
    #[test]
    fn crowd_audio_instance_set_source_param_boundary() {
        fakes::boundary_mapped(
            a_crowd_audio_instance_set_source_param,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x2a5cd8, 0);
                c.pc = 0x002a_5cd8;
                arm(c);
                fill(c, &mut r, INST, 0x100 / 4);
                let source: u64 = match seed % 8 {
                    0 => u64::MAX,
                    1 => 0xffff_ffff_0000_0000,
                    2 => 0,
                    3 => 0x0000_0001_0000_0002,
                    4 => 15,
                    _ => (r.next_u32() % 8) as u64,
                };
                if (source as i64) >= 0 {
                    let idx = source as u32;
                    let active = if (seed / 8) % 2 == 0 { 1 } else { 0 };
                    put32(c, INST + CROWD_SOURCE_ACTIVE + 0xc * idx, active);
                }
                crate::sound_state::adopt_stale::<crate::sound_state::CrowdInstance>(c, INST);
                c.g[A0][0] = sx(INST);
                c.g[A1][0] = source;
                c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CrowdAudio_PitchBendCallback boundary. ------------------------------------------------

    // One branch (tail call): owner at voice+0x80 becomes a0, the voice stays a1 and f12 stays
    // dt; voice owner 0, fixture pointer or noncanonical; the callee is a fake.
    #[test]
    fn crowd_audio_pitch_bend_callback_boundary() {
        fakes::boundary(a_crowd_audio_pitch_bend_callback, 120, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x2a77a8, 0);
            c.pc = 0x002a_77a8;
            arm(c);
            fill(c, &mut r, VOICE, 0x90 / 4);
            let owner = match seed % 4 {
                0 => 0,
                1 => DATA + 0x20200,
                2 => 0x8000_0000 | r.next_u32(),
                _ => r.next_u32(),
            };
            put32(c, VOICE + VOICE_OWNER, owner);
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = sx(VOICE);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- SSXAudioSystem_IsCloserToSecondView boundary. -----------------------------------------

    fn new_is_closer(c: &mut Cpu) {
        a_ssx_audio_is_closer_to_second_view(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    // Branches: listener counts below two (0, 1, negative full values), two/three; view vectors
    // ordered closer/farther/equal (dot0 < dot1 and not, including equal distances and a far
    // view); the result is stored in RES for comparison as well.
    #[test]
    fn ssx_audio_is_closer_to_second_view_boundary() {
        fakes::boundary(new_is_closer, 160, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x288940, 0);
            c.pc = 0x0028_8940;
            arm(c);
            fill(c, &mut r, POS, 4);
            fill(c, &mut r, VIEW0, 4);
            fill(c, &mut r, VIEW1, 4);
            let w = r.next_u32();
            for (base, d) in [
                (POS, 0u32),
                (
                    VIEW0,
                    [0.0f32, 1.0, 2.0, 3.0, -0.0, -4.0][(seed % 6) as usize].to_bits(),
                ),
                (
                    VIEW1,
                    [0.0f32, 2.0, 1.0, 3.0, -0.0, 5.0][(seed / 6 % 6) as usize].to_bits(),
                ),
            ] {
                put32(c, base, d);
                put32(c, base + 4, 0);
                put32(c, base + 8, 0);
                put32(c, base + 12, w);
            }
            put32(
                c,
                CFG + CFG_COUNT,
                match seed % 11 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    4 => 2,
                    _ => 2 + (r.next_u32() % 2),
                },
            );
            put32(c, CFG + CFG_VIEW0, VIEW0);
            put32(c, CFG + CFG_VIEW1, VIEW1);
            put32(c, CFG + CFG_MOVE, (seed % 3 == 0) as u32);
            adopt_stale::<Rider>(c, POS_RIDER);
            c.g[A0][0] = sx(SYS);
            // The load drops the low four bits.
            c.g[A1][0] = sx(POS + if seed % 7 == 0 { 4 } else { 0 });
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.bus.write64(RES, 0);
        });
    }

    // --- SSXAudioSystem_StartAmbienceLoop boundary. --------------------------------------------

    // Branches: already started (nonzero flag, no calls), or the full push with 0..2 entries
    // queued before and the root monitor equal to or different from sys->monitor; the key is read
    // unaligned from .data, the queue tables/records/slots receive their fields, then memset and
    // play (fakes).
    #[test]
    fn ssx_audio_system_start_ambience_loop_boundary() {
        fakes::boundary(a_ssx_audio_system_start_ambience_loop, 120, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x2910e0, 0);
            c.pc = 0x0029_10e0;
            arm(c);
            put32(c, SYS + AUDIO_MONITOR, MON);
            put32(c, SYS + AUDIO_PUSH_BANK, PUSH_BANK);
            put32(c, SYS + AUDIO_PUSH_SAMPLE, PUSH_SAMPLE);
            put32(c, SYS + AUDIO_SND_ROOT, ROOT);
            put32(c, SYS + AMBIENCE_LOOP_GAIN, r.next_u32());
            put32(
                c,
                SYS + AMBIENCE_LOOP_STARTED,
                if seed % 4 == 0 {
                    1 + r.next_u32() % 3
                } else {
                    0
                },
            );
            let root_mon = if seed % 2 == 0 { MON } else { MON2 };
            put32(c, ROOT, root_mon);
            fill(c, &mut r, MON, 0x280 / 4);
            fill(c, &mut r, MON2, 0x280 / 4);
            fill(c, &mut r, PUSH_BANK, 0x100 / 4);
            fill(c, &mut r, PUSH_SAMPLE, 0x100 / 4);
            setup_monitor(c, &mut r, MON, TABLES, (seed / 2) % 3);
            setup_monitor(c, &mut r, MON2, TABLES + 0x2000, (seed / 3) % 3);
            let key = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.bus.write64(AMBIENCE_LOOP_KEY, key);
            c.g[A0][0] = sx(SYS);
            // The three virtual-base words, adopted (stale blocks) on about half the seeds.
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                for at in [SYS + AUDIO_MONITOR, SYS + AUDIO_SND_ROOT, ROOT] {
                    crate::difftest::adopt_stale::<VbPtr>(c, at);
                }
            }
        });
    }

    // --- SSXAudioSystem_SpeechWipeoutRecover boundary. -----------------------------------------

    fn vtable_slot(c: &mut Cpu, vt: u32, slot: u32, delta: i16, target: u32) {
        c.bus.write16(vt + slot, delta as u16);
        c.bus.write32(vt + slot + 4, target);
    }

    // Branches: speech volume off; replay; progress >= 0 (1.0, 0.0) vs negative; AI result true
    // or false with local flag zero/nonzero; follower match/mismatch (or no follower check);
    // speech instance not ready; track group 5 / event mode 4 / neither (priority 1 or 3);
    // listener view just in range (negative reject, zero or positive); all three track
    // categories with the event context accepted or rejected; the MakeId and post hook calls.
    // The post hook is an unregistered fake address (miss hook), so its arguments are compared by
    // the boundary trace; the event-context fake journals t0-t2 and f12 in RAM.
    #[test]
    fn ssx_audio_speech_wipeout_recover_boundary() {
        const RETURN_0: u32 = 0x0014_06c0;
        const GET_SELF: u32 = 0x0014_0ce0;
        fakes::boundary(a_ssx_audio_speech_wipeout_recover, 240, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x2a02d8, 0);
            c.pc = 0x002a_02d8;
            arm(c);
            fill(c, &mut r, SYS, 0x80 / 4);
            fill(c, &mut r, RIDER, 0x8a0 / 4);
            fill(c, &mut r, VT, 0x60 / 4);
            put32(c, GAME_GP + GP_SPEECH_POST_HOOK, HOOK_PTR);
            put32(c, GAME_GP + GP_LISTENER_RADIUS, r.next_u32());
            let group = seed % 12;
            let progress = match group {
                2 => 1.0f32,
                3 => 0.0,
                _ => -1.0 - (r.next_u32() % 100) as f32,
            };
            put32(c, RIDER + RIDER_PROGRESS, progress.to_bits());
            let pick = seed / 12;
            // AI / local check.
            let ai_mode = pick % 4;
            let target = match ai_mode {
                0 | 1 => RETURN_0,
                _ => GET_SELF,
            };
            vtable_slot(c, VT, VT_IS_AI, ((pick / 4) % 2) as i16 * 8 - 4, target);
            put32(c, RIDER + RIDER_LOCAL, (ai_mode % 2) as u32);
            put32(c, RIDER + RIDER_SCRIPT_OBJ, VT);
            // Position slot.
            let pos_target = if pick % 2 == 0 { RETURN_0 } else { GET_SELF };
            vtable_slot(
                c,
                VT,
                VT_POSITION,
                ((pick / 4) % 3) as i16 * 4 - 4,
                pos_target,
            );
            // Configuration words.
            put32(c, CFG + CFG_VOL_ON, if group == 0 { 0 } else { 1 });
            put32(c, CFG + CFG_REPLAY, if group == 1 { 1 } else { 0 });
            put32(
                c,
                CFG + CFG_FIND_RIDER,
                if (pick / 4) % 4 == 0 { 0 } else { RIDER },
            );
            put32(
                c,
                CFG + CFG_INSTANCE_READY,
                if pick % 7 == 0 { 0 } else { 1 },
            );
            put32(c, CFG + CFG_SPEECH_MASK, r.next_u32());
            let (g5, mode4) = match pick % 6 {
                0 | 1 => (1, 0),
                2 | 3 => (0, 1),
                _ => (0, 0),
            };
            put32(c, CFG + CFG_GROUP5, g5);
            put32(c, CFG + CFG_MODE4, mode4);
            put32(
                c,
                CFG + CFG_VIEW_RESULT,
                if pick % 9 == 5 {
                    0xffff_ffff
                } else if pick % 9 == 6 {
                    0x8000_0000
                } else {
                    r.next_u32() % 8
                },
            );
            put32(c, CFG + CFG_BE_LIB, DATA + 0x24000);
            put32(c, CFG + CFG_IFACE, DATA + 0x24100);
            put32(c, CFG + CFG_TRACK_PTR, TRACK);
            put32(c, TRACK, r.next_u32() % 22);
            let cat = [1u32, 2, 0, 3][((pick / 2) % 4) as usize];
            put32(c, CFG + CFG_CATEGORY, cat);
            put32(c, CFG + CFG_CTX_ACCEPT, (pick % 2) as u32);
            put32(c, CFG + CFG_CHARACTER, r.next_u32() % 16);
            put32(c, CFG + CFG_CTX_CALLS, 0);
            fill(c, &mut r, CTX_JOURNAL, 0x200 / 4);
            c.g[A0][0] = sx(SYS);
            c.g[A1][0] = sx(RIDER);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.g[GP][0] = GAME_GP as u64;
        });
    }

    // --- SSXAudioSystem_RiderSay207D boundary. -------------------------------------------------

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x0031_be50 {
            fakes::Map::Drop(0)
        } else if r[0] as u32 == 0x0014_0ce0 || r[0] as u32 == 0x0014_06c0 {
            // The virtual targets of the fixture (`GetSelf`, `Return0`) read only `this`
            // (`a0`); the old body leaves stale values in `a1`..`a3`, `f12` and `f13` (the
            // `Math_SinCos` out pointers, the other rider, a previous float) that a real
            // scripting-object getter never reads. Compare `this` alone.
            fakes::Map::As([r[0], r[1], 0, 0, 0, 0, 0])
        } else {
            match fakes::kernel_map(c, r) {
                // Integer-only callees (all but the two that may take a float): the old body
                // leaves the `Math_SinCos` floats in `f12`/`f13`, the pure core leaves others.
                // Their integer lanes are still compared (stale trailing lanes by the
                // trailing-zero rule).
                fakes::Map::Keep
                    if ![FIND_VIEW_IN_RANGE, CROWD_UPDATE_PITCH_BEND].contains(&(r[0] as u32)) =>
                {
                    fakes::Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0])
                }
                m => m,
            }
        }
    }

    // Branches (each gate fails in some seeds, a third of the seeds pass every early gate):
    // speech volume off; state word != 2; replay; either rider's `0x123168` nonzero; clock gap
    // below 600 (also negative as i32) or at/above it; either rider's progress >= 0; every
    // AI/local combination for both riders with the followed rider A, B or neither (the pair is
    // dropped only when both are AI/non-local and neither is followed); instance not ready;
    // view of rider A negative, view of B different (split) or equal; the heading difference
    // below the near threshold, above the far one, or between with and without reaching the
    // close threshold (priority 2 or 1); rivalry 2 (lines 0x2081 and 0x207f, every
    // acceptance combination), 0 and 1 (lines 0x2080 with argc 3 and the voice mask `| 0x1000`,
    // 0x207d), 3, `1 << 32 | 2` and -1 (nothing said). `Math_SinCos` is the pure core on the
    // typed side (the old body's call is dropped and runs for real with the `.lit4` words); the
    // hook journals `a0..a3` and `t0` (argc 3 only), the event context fake journals every lane.
    #[test]
    fn ssx_audio_system_rider_say_207d_boundary() {
        const RETURN_0: u32 = 0x0014_06c0;
        const GET_SELF: u32 = 0x0014_0ce0;
        const POST_HOOK: u32 = 0x002b_49e0;
        fakes::boundary_mapped(
            a_ssx_audio_system_rider_say_207d,
            480,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x2a0560, 0);
                c.pc = 0x002a_0560;
                arm(c);
                let gp = GAME_GP;
                c.g[GP][0] = gp as u64;
                // The `.lit4` words of the old `Math_SinCos`.
                for (off, w) in [
                    (0x2ec0u32, 0x3f22_f983u32),
                    (0x2ebc, 0x3fc9_0fdb),
                    (0x2eb8, 0x3638_ef1f),
                    (0x2eb4, 0xb950_0d03),
                    (0x2eb0, 0x3c08_8889),
                    (0x2eac, 0xbe2a_aaab),
                ] {
                    put32(c, gp.wrapping_sub(off), w);
                }
                fill(c, &mut r, SYS, 0x80 / 4);
                // A gate passes in every "deep" seed and in five of six others.
                let deep = seed % 3 == 0;
                let pass = |r: &mut Rng| deep || r.next_u32() % 6 != 0;
                put32(c, CFG + CFG_VOL_ON, pass(&mut r) as u32);
                put32(
                    c,
                    gp.wrapping_sub(ssx3_game_base::script_engine::GP_SCRIPT_ENGINE),
                    ENGINE,
                );
                let state_word = if pass(&mut r) {
                    2
                } else {
                    [0u32, 1, 3, 0x8000_0002, 0xffff_fffd][(r.next_u32() % 5) as usize]
                };
                put32(c, ENGINE + 0x550, state_word);
                put32(c, CFG + CFG_REPLAY, (!pass(&mut r)) as u32);
                put32(c, CFG + CFG_STATE_A, (!pass(&mut r)) as u32);
                put32(
                    c,
                    CFG + CFG_STATE_B,
                    (!pass(&mut r)) as u32 * (1 + r.next_u32() % 3),
                );
                // Clock: now - last as an i32 around 600.
                put32(c, CFG + CFG_CLOCK, CLOCK);
                put32(c, CLOCK + CLOCK_TIME_PTR, TIME_OBJ);
                let gap: u32 = if pass(&mut r) {
                    [600u32, 601, 5000, 0x7fff_0000][(r.next_u32() % 4) as usize]
                } else {
                    [0u32, 599, 1, 0xffff_fffb, 0x8000_0000][(r.next_u32() % 5) as usize]
                };
                let last = r.next_u32();
                put32(c, SYS + AUDIO_LAST_SAY, last);
                put32(c, TIME_OBJ + CLOCK_TIME, last.wrapping_add(gap));
                // Riders.
                for (rider, vt, vec) in [(RIDER_A, VT_A, VEC_A), (RIDER_B, VT_B, VEC_B)] {
                    fill(c, &mut r, rider, 0x8a0 / 4);
                    fill(c, &mut r, vt, 0x60 / 4);
                    for i in 0..4u32 {
                        put32(c, vec + 4 * i, r.f32(2.0));
                    }
                    let progress = if pass(&mut r) {
                        -1.0f32 - (r.next_u32() % 100) as f32
                    } else if r.next_u32() % 2 == 0 {
                        0.0
                    } else {
                        1.0 + (r.next_u32() % 4) as f32
                    };
                    put32(c, rider + RIDER_PROGRESS, progress.to_bits());
                    put32(c, rider + RIDER_SCRIPT_OBJ, vt);
                    put32(c, rider + RIDER_LOCAL, r.next_u32() % 2);
                    let is_ai = r.next_u32() % 2 == 0;
                    let obj = rider + RIDER_SCRIPT_OBJ;
                    vtable_slot(
                        c,
                        vt,
                        VT_IS_AI,
                        (r.next_u32() % 3) as i16 * 4 - 4,
                        if is_ai { GET_SELF } else { RETURN_0 },
                    );
                    vtable_slot(
                        c,
                        vt,
                        VT_POSITION,
                        (r.next_u32() % 3) as i16 * 4 - 4,
                        if r.next_u32() % 2 == 0 {
                            GET_SELF
                        } else {
                            RETURN_0
                        },
                    );
                    // The direction getter answers its own `this` = the vector, or null.
                    let delta = vec.wrapping_sub(obj) as i16;
                    vtable_slot(
                        c,
                        vt,
                        VT_DIRECTION,
                        delta,
                        if r.next_u32() % 9 == 0 {
                            RETURN_0
                        } else {
                            GET_SELF
                        },
                    );
                }
                put32(c, RIDER_B + RIDER_HEADING, r.f32(7.0));
                // The followed rider.
                let followed = match r.next_u32() % 4 {
                    0 => RIDER_A,
                    1 => RIDER_B,
                    2 => RIDER_A ^ 0x10,
                    _ => 0,
                };
                put32(
                    c,
                    CFG + CFG_FIND_RIDER,
                    if deep && r.next_u32() % 4 != 0 {
                        RIDER_A
                    } else {
                        followed
                    },
                );
                put32(c, CFG + CFG_INSTANCE_READY, pass(&mut r) as u32);
                // Listener views.
                let view_a = if pass(&mut r) {
                    r.next_u32() % 4
                } else {
                    [0xffff_ffffu32, 0x8000_0000][(r.next_u32() % 2) as usize]
                };
                put32(c, CFG + CFG_VIEW_RESULT, view_a);
                let split = r.next_u32() % 4 == 0 && !deep || (deep && r.next_u32() % 8 == 0);
                put32(c, CFG + CFG_VIEW_SPLIT, split as u32);
                put32(c, CFG + CFG_VIEW_RESULT2, view_a.wrapping_add(1) % 5);
                put32(c, gp.wrapping_add(GP_LISTENER_RADIUS), r.next_u32());
                // Thresholds: pass the near and far checks, fail one, with the close one on
                // either side.
                let (near, far, close) = match (seed / 3) % 5 {
                    0 => (-100.0f32, 100.0f32, -100.0f32),
                    1 => (-100.0, 100.0, 100.0),
                    2 => (100.0, 200.0, 0.0),
                    3 => (-100.0, -100.0, 0.0),
                    _ => (-100.0, 100.0, -100.0),
                };
                put32(c, gp.wrapping_sub(GP_SAY_NEAR), near.to_bits());
                put32(c, gp.wrapping_sub(GP_SAY_FAR), far.to_bits());
                put32(c, gp.wrapping_sub(GP_SAY_CLOSE), close.to_bits());
                // Masks, rivalry, acceptance.
                put32(c, CFG + CFG_SPEECH_MASK, r.next_u32());
                put32(c, CFG + CFG_SPEECH_MASK_B, r.next_u32());
                put32(c, CFG + CFG_VOICE_MASK, r.next_u32());
                let rivalry: u64 = [0, 1, 2, 2, 3, (1u64 << 32) | 2, u64::MAX, 0, 1, 2]
                    [(r.next_u32() % 10) as usize];
                c.bus.write64(CFG + CFG_RIVALRY, rivalry);
                put32(c, CFG + CFG_CTX_ACCEPT, r.next_u32() & 0xf);
                put32(c, CFG + CFG_CTX_CALLS, 0);
                put32(c, CFG + CFG_VIEW_N, 0);
                put32(c, CFG + CFG_HOOK_N, 0);
                put32(c, CFG + CFG_CHARACTER, r.next_u32() % 16);
                put32(c, gp.wrapping_add(GP_SPEECH_POST_HOOK), POST_HOOK);
                fill(c, &mut r, CTX_JOURNAL, 0x200 / 4);
                fill(c, &mut r, DATA + 0x18400, 0x100 / 4);
                if seed % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::script_engine::ScriptEngine>(
                        c, ENGINE,
                    );
                }
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(RIDER_A);
                c.g[A2][0] = sx(RIDER_B);
                c.g[A3][0] = 0;
            },
            drop_sin_cos,
            &[],
        );
    }
}

/// The VU0 math of this unit against the VU0 model's macro ops: edge-valued and random lanes,
/// with leftovers in every register the sequences touch, compared over VF0..VF7 and ACC.
#[cfg(test)]
mod vu0_tests {
    use super::*;
    use crate::difftest::Rng;
    use ssx3_ee_rt::vu0::{Src, W, Y, Z};

    /// Zeros, denormals, one, the smallest and largest normals, the PS2's largest values (no
    /// infinities or NaNs), and values whose products overflow or underflow.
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

    fn regs(c: &mut Cpu) -> ([[u32; 4]; 8], [u32; 4]) {
        let mut vf = [[0; 4]; 8];
        for (i, v) in vf.iter_mut().enumerate() {
            *v = c.vu0().vf(i);
        }
        (vf, c.vu0().acc())
    }

    /// The old bodies' dot-product sequence on `vf3` and `vf5`.
    fn dot_ops(c: &mut Cpu) {
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    }

    #[test]
    fn vu_math_matches_vu0() {
        let mut old = crate::difftest::fresh();
        let mut new = crate::difftest::fresh();
        let mut r = Rng(0x5e20_0013);
        for case in 0..20_000 {
            for reg in 1..8 {
                let v = vector(&mut r);
                old.vu0().set_vf(reg, v);
                new.vu0().set_vf(reg, v);
            }
            let acc = vector(&mut r);
            old.vu0().set_acc(acc);
            new.vu0().set_acc(acc);
            let (a, b) = (vector(&mut r), vector(&mut r));
            if case % 2 == 0 {
                // `eye_offset` then `squared_length`.
                old.vu0().set_vf(3, a);
                old.vu0().set_vf(4, b);
                old.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                let d = old.vu0().vf(5);
                old.vu0().set_vf(3, d);
                old.vu0().set_vf(5, d);
                dot_ops(&mut old);
                let diff = sub4(a.map(VuF32), b.map(VuF32));
                let dot = squared_length(diff);
                vu0_scratch::set_vf(&mut new, 3, 0b1111, vec4(diff));
                vu0_scratch::set_vf(&mut new, 4, 0b1111, vec4(b.map(VuF32)));
                vu0_scratch::set_vf(&mut new, 5, 0b1111, vec4(diff));
                dot.leave(&mut new);
                assert_eq!(old.vu0().vf(4)[0], dot.value().0, "{a:x?} {b:x?}");
            } else {
                // `heading_dot`.
                old.vu0().set_vf(3, a);
                old.vu0().set_vf(5, b);
                dot_ops(&mut old);
                let dot = heading_dot(a.map(VuF32), b.map(VuF32));
                vu0_scratch::set_vf(&mut new, 3, 0b1111, vec4(a.map(VuF32)));
                vu0_scratch::set_vf(&mut new, 5, 0b1111, vec4(b.map(VuF32)));
                dot.leave(&mut new);
            }
            assert_eq!(regs(&mut old), regs(&mut new), "{a:x?} {b:x?}");
        }
    }
}
