//! `soundsys_9` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-9`): the pending DJ
//! speech flush, the airborne-rider walk, the uber-speech tracker, the looping-effect check, the
//! remote surface-loop wrapper, the wall-hit sound trigger, `CrowdAudio_Update`, the rider
//! air-state update, `CrowdAudio_GetInstanceReaction`, `SSXAudioSystem_CalcSurfaceLoopGroup1`
//! and `SSXAudioSystem_IsTrackedSoundPlaying`.
//!
//! The audio system, rider, crowd and tracked-sound ring stay in guest RAM at their game
//! addresses and layout because other areas and register-level callees still read them, through
//! the named offsets below. Calls to every other function stay `gcall` / `call_words` by address
//! so the call logs match the old bodies (same-unit calls included). Full-width argument and
//! return values (the 64-bit `FindRider` (-1) sentinel, tracked-sound keys/handles, PlayTrigger
//! and TrackSound handles, the incoming object/self registers the old bodies preserve across
//! their calls) are forwarded in all 64 bits with `call_words`.
//!
//! Floats: `SSXAudioSystem_CalcSurfaceLoopGroup1` and `SSXAudioSystem_UpdateRiderAirState` use
//! [`FpuF32`] in the old instruction order; the 4D VU0 length in `SSXAudioSystem_PlayWallHitSound`
//! is computed with [`VuF32`] lane operations (`mul`, `add`, `madd`, `sqrt`) instead of the VU0
//! register file. `SSXAudioSystem_CalcSurfaceLoopGroup1` copies the two `.rodata` curves into its
//! old 0xb0-byte scratch frame (one 0x28-byte buffer lent to each `Audio_EvalCurve5` call).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the stale argument
//! registers the old bodies leave behind for callees that do not read them, the `f0`/`v0`
//! leftovers of void functions, the LO/HI scratch of `mult`, the VU0 register/ACC/Q leftovers of
//! the wall-hit length calculation, and the callee-saved `f20` save/restore of
//! `SSXAudioSystem_UpdateRiderAirState` (the air time is a Rust value). Kernel services: none
//! (the sound lock calls are guest calls), and the event check at the back edge of
//! `SSXAudioSystem_IsTrackedSoundPlaying`'s ring walk.
//!
//! The stream system's virtual-base word (`+0x118`) and its own first word are read with
//! `audio_vbase`/`vbase`: the typed words once the creator adopted them. The wall-hit sound reads
//! the rider controller's velocity through a pointer a virtual call returns (`peek_at` window; no
//! value core for it yet).

use crate::abi::{arg, arg64};
use crate::board_loops::LoopOutput;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, CROWD_SYS, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio,
};
use ssx3_game_base::race::{Ai, GameModule, read_air_predictor, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// SSXAudioSystem_FlushPendingSpeech.
const DJ_SAY_20E5: u32 = 0x002a_26f0;
const DJ_SAY_212B: u32 = 0x002a_2ad0;
const DJ_SAY_20BA: u32 = 0x002a_2638;
const DJ_SAY_212C: u32 = 0x002a_2b88;
const DJ_SAY_212D: u32 = 0x002a_2c30;
const RIDER_SAY_20D3: u32 = 0x002a_1138;
const DJ_SAY_20CF: u32 = 0x002a_2860;
const PLAY_DJ_CHATTER: u32 = 0x002a_2e50;
const DJ_SAY_20CC: u32 = 0x002a_2568;
const DJ_SAY_20E6: u32 = 0x002a_27d8;
const RIDER_SAY_20B9: u32 = 0x002a_1400;
const GET_RACE_MAN: u32 = 0x0028_b1d8;

// SSXAudioSystem_UpdateAirborneRiders / UpdateRiderAirState.
const UPDATE_RIDER_AIR_STATE: u32 = 0x0029_4678;
const SET_RIDER_AIR_FLAG: u32 = 0x0029_4880;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const FIND_RIDER: u32 = 0x0028_5d98;
const RIDER_SAY_2083: u32 = 0x0029_fcc8;
const START_ANTICIPATE: u32 = 0x002a_7408;

// SSXAudioSystem_UpdateUberSpeech.
const GET_GAME_MODULE: u32 = 0x0028_b1c8;
const ARCADE_SAY_2133: u32 = 0x002a_3de0;

// SSXAudioSystem_UpdateLoopSfx.
const SND_LOCK: u32 = 0x003b_58a0;
const SND_IS_HANDLE_DONE: u32 = 0x003b_8ab8;
const SND_UNLOCK: u32 = 0x003b_58d8;
const STOP_LOOP_SFX: u32 = 0x0029_d678;
const START_LOOP_SFX: u32 = 0x0029_d370;

// SSXAudioSystem_CalcSurfaceLoopRemoteGroup0.
const CALC_SURFACE_LOOP_GROUP0: u32 = 0x0029_3538;

// SSXAudioSystem_PlayWallHitSound.
const FIND_VIEW_IN_RANGE: u32 = 0x0028_8b40;
const IS_TRACKED_SOUND_PLAYING: u32 = 0x0029_5028;
const EVAL_CURVE_TABLE: u32 = 0x0029_0c10;
const PLAY_TRIGGER_SOUND: u32 = 0x002b_5f60;
const TRACK_SOUND: u32 = 0x0029_5628;

// SSXAudioSystem_CalcSurfaceLoopGroup1.
const AUDIO_EVAL_CURVE5: u32 = 0x0029_0b58;

// SSXAudioSystem_IsTrackedSoundPlaying.
const BANK_MONITOR_FIND_INSTANCE: u32 = 0x002a_d550;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem` speech-request flags (`FlushPendingSpeech`).
#[cfg(test)]
const SPEECH_20E5: u32 = 0x5768;
#[cfg(test)]
const SPEECH_212B: u32 = 0x5784;
#[cfg(test)]
const SPEECH_20BA: u32 = 0x576c;
#[cfg(test)]
const SPEECH_212C: u32 = 0x577c;
#[cfg(test)]
const SPEECH_212D: u32 = 0x5770;
#[cfg(test)]
const SPEECH_RIDER_20D3: u32 = 0x5788;
#[cfg(test)]
const SPEECH_20CF: u32 = 0x5774;
#[cfg(test)]
const SPEECH_20CF_ARG: u32 = 0x5778;
#[cfg(test)]
const SPEECH_CHATTER_A: u32 = 0x574c;
#[cfg(test)]
const SPEECH_CHATTER_B: u32 = 0x5750;
#[cfg(test)]
const SPEECH_CHATTER_C: u32 = 0x5754;
#[cfg(test)]
const SPEECH_20CC: u32 = 0x5758;
#[cfg(test)]
const SPEECH_20CC_ARG: u32 = 0x575c;
#[cfg(test)]
const SPEECH_20E6: u32 = 0x5740;
#[cfg(test)]
const SPEECH_RIDER_20B9: u32 = 0x5744;
#[cfg(test)]
const SPEECH_RIDER_20B9_INDEX: u32 = 0x5748;

/// `SSXAudioSystem` fields used by these functions. `+0x118` is the stream system's
/// virtual-base word (`cMusicSys::_vb$10cStreamSys`), read with `audio_vbase`; the stream
/// system's own first word (the bank manager) is read with `vbase`.
#[cfg(test)]
const SYS_AUDIO: u32 = SsxAudio::MUSIC_SYS_VBASE;
#[cfg(test)]
const SYS_UBER_RIDER_ID: u32 = 0x5820;
#[cfg(test)]
const SYS_UBER_LAST_STATE: u32 = 0x581c;
#[cfg(test)]
const SYS_AIR_FLAGS: u32 = 0x59e8;
#[cfg(test)]
const SYS_LOOP_ACTIVE: u32 = 0x5fc4;
#[cfg(test)]
const SYS_LOOP_HANDLE: u32 = 0x5fc8;
const SYS_LEVELS: u32 = 0x59b8;
#[cfg(test)]
const SYS_RING_SIZE: u32 = 0x597c;
#[cfg(test)]
const SYS_RING_WORDS: u32 = 0x5980;
#[cfg(test)]
const SYS_RING_WRITE: u32 = 0x5984;
#[cfg(test)]
const SYS_RING_READ: u32 = 0x5988;

/// `RaceMan`: rider count and rider pointer array.
#[cfg(test)]
const RACE_COUNT: u32 = 0x78;
#[cfg(test)]
const RACE_RIDERS: u32 = 0x28;

/// `Rider` / `cController` fields.
const RIDER_CONTROLLER: u32 = 0x6c0;
const CONTROLLER_AI_INDEX_SLOT: u32 = 0x38;
const CONTROLLER_POS_SLOT: u32 = 0x28;
const CONTROLLER_VEL_SLOT: u32 = 0x10;

/// Anim/air-state fields and the air-time threshold (2.0 s).
const F_TWO: FpuF32 = FpuF32(0x4000_0000);

/// `SSXAudioSystem` speech/uber mode fields.
#[cfg(test)]
const UBER_GAME_MODE: u32 = 0x214;

/// `CrowdAudio` and its 0x190-byte instances (reaction at +0x18c).
#[cfg(test)]
const CROWD_COUNT: u32 = 0x14;
#[cfg(test)]
const CROWD_INSTANCES: u32 = 0x18;
const CROWD_INSTANCE_SIZE: u32 = 0x190;
#[cfg(test)]
const CROWD_INSTANCE_REACTION: u32 = 0x18c;

/// Wall-hit call: event sound table pointer, rider body, trigger manager and player clock.
const EVENT_SOUNDS_TABLE: u32 = 0x8c;
const TRIGGER_MANAGER_GP: u32 = 0x21e4;
#[cfg(test)]
const PLAYER_CLOCK: u32 = 0x260;
const WALLHIT_RADIUS: u32 = 0x42c8_0000; // 100.0f
const WALLHIT_TRACK_MS: u32 = 0x3e8;

/// Surface-loop curve tables (`.rodata`) and threshold (`gp - 0x45c0`).
const SURFACE_VOLUME_CURVE: u32 = 0x0048_2bc8;
const SURFACE_PITCH_CURVE: u32 = 0x0048_2bf0;
const SURFACE_THRESHOLD_GP: u32 = 0x45c0;
const F_QUARTER: FpuF32 = FpuF32(0x3e80_0000);
const F_TEN: FpuF32 = FpuF32(0x4120_0000);
const F_4096: FpuF32 = FpuF32(0x4580_0000);

/// Bank monitor embedded at `*audio + 0x1d8`.
const BANK_MONITOR_OFFSET: u32 = 0x1d8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with the eight argument registers prepared directly as 64-bit words
/// (`a0..a3`, `t0..t3`) and return its whole 64-bit `v0`. Unspecified lanes are zero, matching
/// the fresh argument setup of a native call; lanes the callee reads are always passed.
fn call_words(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
        c.g[reg][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The stack frame the old bodies use for their scratch buffers: `sp -= size`, restored when the
/// body finishes normally.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// One unaligned doubleword copy (`ldl`/`ldr` then `sdl`/`sdr`) used for the surface curves.
fn copy_dword(c: &mut Cpu, reg: usize, src: u32, dst: u32) {
    c.ldl(reg, src.wrapping_add(7));
    c.ldr(reg, src);
    c.sdl(reg, dst.wrapping_add(7));
    c.sdr(reg, dst);
}

/// One virtual method call on an object subobject: the slot is `{ short delta; short; fn }` at
/// `vt + slot_off`; `this = base + delta`. The callers that prepare `a1 = base` (the surface and
/// air-state code) use [`call_virtual_slot`]; the wall-hit calls prepare only `this`.
fn virtual_slot(c: &mut Cpu, vt: u32, base: u32, slot_off: u32) -> (u32, u32) {
    let delta = c.lh(vt.wrapping_add(slot_off)) as u32;
    let func = rd32(c, vt.wrapping_add(slot_off + 4));
    (base.wrapping_add(delta), func)
}

fn call_virtual_slot(c: &mut Cpu, vt: u32, base: u32, slot_off: u32) -> R<u64> {
    let (adj, func) = virtual_slot(c, vt, base, slot_off);
    call_words(c, func, &[sx(adj), sx(base), 0, 0, 0, 0, 0, 0])
}

fn call_virtual_this(c: &mut Cpu, vt: u32, base: u32, slot_off: u32) -> R<u64> {
    let (adj, func) = virtual_slot(c, vt, base, slot_off);
    call_words(c, func, &[sx(adj)])
}

/// Signed 32-bit `div` remainder (`LO`/`HI` hardware semantics, including division by zero).
fn sdiv_rem(n: u32, d: u32) -> (u32, u32) {
    let (n, d) = (n as i32, d as i32);
    let (q, r) = if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    };
    (q as u32, r as u32)
}

/// The tracked-sound ring word at record offset `idx` (in words from the read index), or -1 when
/// the ring is empty or `idx` is past the queued words. `write_snap`/`read_snap` are the
/// low 32-bit write/read indices captured at the loop head; the strip size and data pointer are
/// re-read as the old inlined helper does. Returns the sign-extended `lw` value.
fn ring_get(c: &mut Cpu, this: u32, idx: i64, write_snap: u32, read_snap: u32) -> u64 {
    if write_snap == read_snap {
        return u64::MAX;
    }
    let size = read_audio(c, this, |a| a.play_history.array_size as u32);
    let total = write_snap.wrapping_sub(read_snap).wrapping_add(size);
    let (_, rem) = sdiv_rem(total, size);
    let queued = rem as i32 as i64;
    let v1 = read_snap.wrapping_add(idx as u32);
    if !(idx < queued) {
        return u64::MAX;
    }
    let (_, slot_rem) = sdiv_rem(v1, size);
    let words = read_audio(c, this, |a| a.play_history.array);
    let addr = slot_rem.wrapping_shl(2).wrapping_add(words);
    c.lw(addr)
}

/// The smoothed surface-loop level of surface `surface` (`mLastGlide[10]`, raw float bits; a
/// surface past the ten words reads the bytes after them).
fn last_glide(c: &mut Cpu, this: u32, surface: u32) -> u32 {
    if (surface as usize) < 10 {
        read_audio(c, this, |a| a.last_glide[surface as usize].to_bits())
    } else {
        let at = this
            .wrapping_add(SYS_LEVELS)
            .wrapping_add(surface.wrapping_shl(2));
        c.bus.read32(at)
    }
}

fn set_last_glide(c: &mut Cpu, this: u32, surface: u32, bits: u32) {
    if (surface as usize) < 10 {
        with_audio(c, this, |a| {
            a.last_glide[surface as usize] = f32::from_bits(bits)
        });
    } else {
        let at = this
            .wrapping_add(SYS_LEVELS)
            .wrapping_add(surface.wrapping_shl(2));
        wr32(c, at, bits);
    }
}

// --- SSXAudioSystem_FlushPendingSpeech (0x2a43b8). -------------------------------------------

/// A pending-speech request word of the audio system.
type Pending = fn(&mut SsxAudio) -> &mut i32;

fn say_and_clear(c: &mut Cpu, this: u32, target: u32, args: &[u64], flag: Pending) -> R<()> {
    call_words(c, target, args)?;
    with_audio(c, this, |a| *flag(a) = 0);
    Ok(())
}

/// `void SSXAudioSystem_FlushPendingSpeech(SSXAudioSystem* self)` (0x2a43b8): play the first
/// pending DJ/rider line in priority order (clearing its request flag afterwards), then the
/// independent rider line 0x20b9 when requested and the race rider is present.
pub fn ssx_audio_system_flush_pending_speech(c: &mut Cpu, this64: u64) -> R<()> {
    let this = this64 as u32;
    // The requests in priority order (no guest call runs between the checks).
    let requests = read_audio(c, this, |a| {
        [
            a.pending_choice_line,
            a.pending_peak_line_8491,
            a.pending_peak_line_8378,
            a.pending_line_8492,
            a.pending_location_line,
            a.rider_remark_pending,
            a.song_announce_pending,
            a.pending_between_events_line,
            a.pending_between_events_line2,
            a.pending_bonus_between_events_line,
            a.pending_location_part_line,
            a.pending_line_8422,
        ]
    });
    match requests.iter().position(|&r| r != 0) {
        Some(0) => say_and_clear(c, this, DJ_SAY_20E5, &[this64, 0, 0], |a| {
            &mut a.pending_choice_line
        })?,
        Some(1) => say_and_clear(c, this, DJ_SAY_212B, &[this64], |a| {
            &mut a.pending_peak_line_8491
        })?,
        Some(2) => say_and_clear(c, this, DJ_SAY_20BA, &[this64], |a| {
            &mut a.pending_peak_line_8378
        })?,
        Some(3) => say_and_clear(c, this, DJ_SAY_212C, &[this64], |a| {
            &mut a.pending_line_8492
        })?,
        Some(4) => say_and_clear(c, this, DJ_SAY_212D, &[this64], |a| {
            &mut a.pending_location_line
        })?,
        Some(5) => say_and_clear(c, this, RIDER_SAY_20D3, &[this64, 0, 0], |a| {
            &mut a.rider_remark_pending
        })?,
        Some(6) => {
            let arg = sx(read_audio(c, this, |a| a.song_announce_num) as u32);
            say_and_clear(c, this, DJ_SAY_20CF, &[this64, arg], |a| {
                &mut a.song_announce_pending
            })?
        }
        Some(7) => say_and_clear(c, this, PLAY_DJ_CHATTER, &[this64, 0], |a| {
            &mut a.pending_between_events_line
        })?,
        Some(8) => say_and_clear(c, this, PLAY_DJ_CHATTER, &[this64, 0], |a| {
            &mut a.pending_between_events_line2
        })?,
        Some(9) => say_and_clear(c, this, PLAY_DJ_CHATTER, &[this64, 1], |a| {
            &mut a.pending_bonus_between_events_line
        })?,
        Some(10) => {
            let arg = sx(read_audio(c, this, |a| a.pending_location_part) as u32);
            say_and_clear(c, this, DJ_SAY_20CC, &[this64, arg], |a| {
                &mut a.pending_location_part_line
            })?
        }
        Some(_) => say_and_clear(c, this, DJ_SAY_20E6, &[this64], |a| {
            &mut a.pending_line_8422
        })?,
        None => {}
    }
    if read_audio(c, this, |a| a.pending_place_line) != 0 {
        let race = call_words(c, GET_RACE_MAN, &[])? as u32;
        let idx = read_audio(c, this, |a| a.place_line_rider as u32);
        let rider = ai_rider(c, race, idx, 0x002a_43b8)?;
        if rider != 0 {
            call_words(c, RIDER_SAY_20B9, &[this64, rider])?;
        }
        with_audio(c, this, |a| a.pending_place_line = 0);
    }
    Ok(())
}

/// The AI's rider pointer `index` as a `lw` leaves it (sign-extended); an index past the AI's six
/// riders halts at `pc`.
fn ai_rider(c: &mut Cpu, race: u32, index: u32, pc: u32) -> R<u64> {
    if index >= 6 {
        c.fatal(pc, "SSXAudioSystem: rider index past the AI's six riders");
        return Err(Unwound);
    }
    let rider = c.read_object::<Ai, _>(race, |a| a.riders[index as usize]);
    Ok(sx(rider))
}

// --- SSXAudioSystem_UpdateAirborneRiders (0x2947b0). ------------------------------------------

/// `void SSXAudioSystem_UpdateAirborneRiders(SSXAudioSystem* self)` (0x2947b0): for the six
/// rider slots, while the slot's airborne flag is set and the race has a rider there, update
/// that rider's air state; otherwise clear the flag.
pub fn ssx_audio_system_update_airborne_riders(c: &mut Cpu, this64: u64) -> R<()> {
    let this = this64 as u32;
    for i in 0..6u32 {
        let flag = read_audio(c, this, |a| a.need_lift[i as usize]);
        if flag != 0 {
            let race = call_words(c, GET_RACE_MAN, &[])? as u32;
            let count = c.read_object::<Ai, _>(race, |a| a.riders_allocated) as i64;
            let in_range = (sx(i) as i64) < count;
            let mut updated = false;
            if in_range {
                let race2 = call_words(c, GET_RACE_MAN, &[])? as u32;
                let rider = ai_rider(c, race2, i, 0x0029_47b0)?;
                if rider != 0 {
                    call_words(
                        c,
                        UPDATE_RIDER_AIR_STATE,
                        &[this64, rider, 0, 0, 0, 0, 0, 0],
                    )?;
                    updated = true;
                }
            }
            if !updated {
                with_audio(c, this, |a| a.need_lift[i as usize] = 0);
            }
        } else {
            with_audio(c, this, |a| a.need_lift[i as usize] = 0);
        }
        if i + 1 < 6 && event_due(c) {
            deliver_event_here(c, 0x0029_47d8);
        }
    }
    Ok(())
}

// --- SSXAudioSystem_UpdateUberSpeech (0x29b738). ----------------------------------------------

/// `void SSXAudioSystem_UpdateUberSpeech(SSXAudioSystem* self)` (0x29b738): outside replays,
/// follow the active rider; when it is the tracked rider (`+0x5820`) and its state just became 10
/// in game mode 4, say line 0x2133; remember the rider's state at `+0x581c`.
pub fn ssx_audio_update_uber_speech(c: &mut Cpu, this64: u64) -> R<()> {
    let this = this64 as u32;
    if call_words(c, IS_REPLAY_PLAYING, &[this64])? != 0 {
        return Ok(());
    }
    let rider64 = call_words(c, FIND_RIDER, &[this64, u64::MAX])?;
    let rider = rider64 as u32;
    let tracked = read_audio(c, this, |a| a.uber_view_index as u32);
    let id = read_rider(c, rider, |r| r.view_index) as u32;
    if id != tracked {
        with_audio(c, this, |a| a.uber_view_index = id as i32);
    } else {
        let state = read_rider(c, rider, |r| r.uber_level);
        if state == 10 {
            let last = read_audio(c, this, |a| a.last_uber_level);
            if last as u32 != state as u32 {
                let module = call_words(c, GET_GAME_MODULE, &[])? as u32;
                let mode = c.read_object::<GameModule, _>(module, |g| g.current_state_id);
                if mode == 4 {
                    call_words(c, ARCADE_SAY_2133, &[this64, rider64, 2])?;
                }
            }
        }
    }
    let final_state = read_rider(c, rider, |r| r.uber_level);
    with_audio(c, this, |a| a.last_uber_level = final_state as i32);
    Ok(())
}

// --- SSXAudioSystem_UpdateLoopSfx (0x29d610). -------------------------------------------------

/// `void SSXAudioSystem_UpdateLoopSfx(SSXAudioSystem* self)` (0x29d610): when a looping effect is
/// playing, check under the SND lock whether its handle is done; if so stop and restart it.
pub fn ssx_audio_system_update_loop_sfx(c: &mut Cpu, this64: u64) -> R<()> {
    let this = this64 as u32;
    if read_audio(c, this, |a| a.playing_tone) == 0 {
        return Ok(());
    }
    call_words(c, SND_LOCK, &[])?;
    let handle = sx(read_audio(c, this, |a| a.tone_handle) as u32);
    let answer = call_words(c, SND_IS_HANDLE_DONE, &[handle])?;
    let done = 0u64 < answer;
    call_words(c, SND_UNLOCK, &[])?;
    if done {
        c.f[12] = 0;
        call_words(c, STOP_LOOP_SFX, &[this64])?;
        call_words(c, START_LOOP_SFX, &[this64])?;
    }
    Ok(())
}

// --- SSXAudioSystem_CalcSurfaceLoopRemoteGroup0 (0x293b50). -----------------------------------

/// `void SSXAudioSystem_CalcSurfaceLoopRemoteGroup0(...)` (0x293b50): a pure forwarding wrapper
/// around `SSXAudioSystem_CalcSurfaceLoopGroup0`; all eight argument registers pass through
/// unchanged.
pub fn ssx_audio_system_calc_surface_loop_remote_group0(c: &mut Cpu, regs: [u64; 8]) -> R<()> {
    let _ = call_words(c, CALC_SURFACE_LOOP_GROUP0, &regs)?;
    Ok(())
}

// --- SSXAudioSystem_PlayWallHitSound (0x296088). ----------------------------------------------

/// `void SSXAudioSystem_PlayWallHitSound(SSXAudioSystem* self, Rider* rider, SoundEvent* evt,
/// int idx)` (0x296088): when a view is within 100 m and the event's sound `idx` is not already
/// tracked, choose its id (falling back to id 0), play it with a speed-derived 0..127 volume and
/// track it for the next 1000 ms of player clock.
pub fn ssx_audio_system_play_wall_hit_sound(
    c: &mut Cpu,
    this64: u64,
    rider64: u64,
    evt64: u64,
    idx64: u64,
) -> R<()> {
    let this = this64 as u32;
    let rider = rider64 as u32;
    let evt = evt64 as u32;
    if rd32(c, evt.wrapping_add(EVENT_SOUNDS_TABLE)) == 0 {
        return Ok(());
    }
    let base = rider.wrapping_add(RIDER_CONTROLLER);
    let vt = rd32(c, base);
    let pos = call_virtual_this(c, vt, base, CONTROLLER_POS_SLOT)?;
    c.f[12] = WALLHIT_RADIUS;
    let view = call_words(c, FIND_VIEW_IN_RANGE, &[this64, pos, evt64, idx64])?;
    if (view as i64) < 0 {
        return Ok(());
    }
    let tracked_playing = call_words(c, IS_TRACKED_SOUND_PLAYING, &[this64, evt64, idx64])?;
    if tracked_playing != 0 {
        return Ok(());
    }
    let vt = rd32(c, base);
    let vel_ptr = call_virtual_this(c, vt, base, CONTROLLER_VEL_SLOT)? as u32;
    let q = c.peek_at(&[vel_ptr], |c| c.bus.read128(vel_ptr));
    let lanes = [
        q as u32,
        (q >> 32) as u32,
        (q >> 64) as u32,
        (q >> 96) as u32,
    ];
    let sq = [
        VuF32(lanes[0]) * VuF32(lanes[0]),
        VuF32(lanes[1]) * VuF32(lanes[1]),
        VuF32(lanes[2]) * VuF32(lanes[2]),
        VuF32(lanes[3]) * VuF32(lanes[3]),
    ];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let dist = VuF32::madd(acc, VuF32::ONE, sq[3]);
    let len_bits = VuF32::sqrt(dist).0;
    c.f[12] = len_bits;
    call_words(c, EVAL_CURVE_TABLE, &[0])?;
    let mut volume = FpuF32(c.f[0]).to_i32() as i64;
    if !(volume < 128) {
        volume = 127;
    }
    if !((-1i64) < volume) {
        volume = 0;
    }
    let sounds = rd32(c, evt.wrapping_add(EVENT_SOUNDS_TABLE));
    let table_word = c.lw(sounds.wrapping_add(0x10));
    let table = table_word as u32;
    let count = c.lw(table);
    let gp = c.g[GP][0] as u32;
    let wtm = c.lw(gp.wrapping_add(TRIGGER_MANAGER_GP));
    let ids = table.wrapping_add(8);
    let idx_less_count = (idx64 as i64) < (count as i64);
    let mut idx_full = idx64;
    if !idx_less_count {
        idx_full = 0;
    }
    let at = (idx_full as u32).wrapping_shl(2).wrapping_add(ids);
    let id_at = c.lw(at);
    let id_ptr = if id_at != 0 { at } else { ids };
    let id = c.lw(id_ptr);
    let trigger = call_words(
        c,
        PLAY_TRIGGER_SOUND,
        &[wtm, evt64, id, rider64, volume as u64],
    )?;
    if (trigger as i64) < 0 {
        return Ok(());
    }
    let player = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let clock_obj = vbase(c, player);
    let clock = read_audio_base(c, clock_obj, BANK_MANAGER, |a| a.monitor_counter as u32);
    let until = sx(clock.wrapping_add(WALLHIT_TRACK_MS));
    call_words(
        c,
        TRACK_SOUND,
        &[this64, evt64, trigger, until, 0, idx_full],
    )?;
    Ok(())
}

// --- CrowdAudio_Update (0x2a6d18). ------------------------------------------------------------

/// `void CrowdAudio_Update(CrowdAudio* self)` (0x2a6d18): update each of the crowd instances
/// (`CrowdAudio_UpdateInstance`), re-reading the count and array pointer after every call.
pub fn crowd_audio_update(c: &mut Cpu, this: u32) -> R<()> {
    let count = read_audio_base(c, this, CROWD_SYS, |a| a.crowd_num_instances) as i64;
    if count > 0 {
        let mut i: u32 = 0;
        let mut off: u32 = 0;
        loop {
            let array = read_audio_base(c, this, CROWD_SYS, |a| a.crowd_instances);
            i = i.wrapping_add(1);
            let instance = array.wrapping_add(off);
            call_words(c, 0x002a_4e88, &[sx(instance)])?;
            let count_now = read_audio_base(c, this, CROWD_SYS, |a| a.crowd_num_instances) as i64;
            let more = (sx(i) as i64) < count_now;
            off = off.wrapping_add(CROWD_INSTANCE_SIZE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002a_6d40);
            }
        }
    }
    Ok(())
}

// --- SSXAudioSystem_UpdateRiderAirState (0x294678). -------------------------------------------

/// `void SSXAudioSystem_UpdateRiderAirState(SSXAudioSystem* self, Rider* rider)` (0x294678):
/// clear the rider's air flag when it lands; when airborne keep it clear, let the rider say line
/// 0x2083 and, if it is the followed rider with more than 2 s of air time, start the crowd's
/// anticipation.
pub fn ssx_audio_system_update_rider_air_state(c: &mut Cpu, this64: u64, rider64: u64) -> R<()> {
    let _this = this64 as u32;
    let rider = rider64 as u32;
    let anim = read_rider(c, rider, |r| r.air_predictor);
    let mode = read_air_predictor(c, anim, |a| a.sim_state as u32);
    let airborne = mode == 1 || mode == 3;
    let base = rider.wrapping_add(RIDER_CONTROLLER);
    let vt = rd32(c, base);
    if !airborne {
        let slot = call_virtual_slot(c, vt, base, CONTROLLER_AI_INDEX_SLOT)?;
        call_words(c, SET_RIDER_AIR_FLAG, &[this64, slot, 1, 0, 0, 0, 0, 0])?;
        return Ok(());
    }
    let slot = call_virtual_slot(c, vt, base, CONTROLLER_AI_INDEX_SLOT)?;
    call_words(c, SET_RIDER_AIR_FLAG, &[this64, slot, 0, 0, 0, 0, 0, 0])?;
    let anim = read_rider(c, rider, |r| r.air_predictor);
    let air_time = read_air_predictor(c, anim, |a| FpuF32::from_f32(a.total_air_time));
    call_words(c, RIDER_SAY_2083, &[this64, rider64])?;
    let replay = call_words(c, IS_REPLAY_PLAYING, &[this64])?;
    let choose: u64;
    if replay != 0 {
        choose = 0;
    } else {
        let human = read_rider(c, rider, |r| r.is_human);
        let mut human_ok = false;
        if human != 0 {
            let local = read_rider(c, rider, |r| r.is_local);
            // `sltu` against zero on the loaded word: any nonzero value, negative ones too.
            human_ok = local != 0;
        }
        if human_ok {
            choose = read_rider(c, rider, |r| r.view_index) as i64 as u64;
        } else {
            choose = u64::MAX;
        }
    }
    let followed = call_words(c, FIND_RIDER, &[this64, choose])?;
    if followed == rider64 && F_TWO.lt(air_time) {
        call_words(c, START_ANTICIPATE, &[this64, choose])?;
    }
    Ok(())
}

// --- CrowdAudio_GetInstanceReaction (0x2a77c8). -----------------------------------------------

/// `int CrowdAudio_GetInstanceReaction(CrowdAudio* self, int i)` (0x2a77c8): the reaction word of
/// instance `i` (`+0x18c` of its 0x190-byte record) when whole signed `i` is below the instance
/// count, else 0.
pub fn crowd_audio_get_instance_reaction(c: &mut Cpu, this: u32, i: u64) -> R<u64> {
    let count = read_audio_base(c, this, CROWD_SYS, |a| a.crowd_num_instances);
    if !((i as i64) < (count as i64)) {
        return Ok(0);
    }
    let base = read_audio_base(c, this, CROWD_SYS, |a| a.crowd_instances);
    let off = (i as u32).wrapping_mul(CROWD_INSTANCE_SIZE);
    let inst = base.wrapping_add(off);
    Ok(sx(c.read_object::<crate::sound_state::CrowdInstance, _>(
        inst,
        |x| x.reaction,
    )))
}

// --- SSXAudioSystem_CalcSurfaceLoopGroup1 (0x293740). ------------------------------------------

/// `void SSXAudioSystem_CalcSurfaceLoopGroup1(SSXAudioSystem* self, Rider* rider, int* volume,
/// int* pitch)` (0x293740): compute the smoothed board-surface loop level (speed factor,
/// sub-surface boost, quarter-way smoothing toward the surface's previous level), store it and
/// evaluate the volume and scaled-pitch curves through `Audio_EvalCurve5`.
pub fn ssx_audio_system_calc_surface_loop_group1(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    volume_out: u32,
    pitch_out: u32,
) -> R<()> {
    let mut out = LoopOutput::words(volume_out, pitch_out);
    surface_loop_group1(c, this, rider, &mut out)
}

/// The stack frame of the original, which it opens before anything else.
const SURFACE_LOOP_FRAME: u32 = 0xb0;

/// The body of [`ssx_audio_system_calc_surface_loop_group1`] over either kind of output,
/// in its own stack frame.
pub(crate) fn surface_loop_group1(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    out: &mut LoopOutput<'_>,
) -> R<()> {
    with_stack(c, SURFACE_LOOP_FRAME, |c, frame| {
        let gp = c.g[GP][0] as u32;
        let threshold = FpuF32(c.bus.read32(gp.wrapping_sub(SURFACE_THRESHOLD_GP)));
        let (edging, braking, f75c, speed) = read_rider(c, rider, |r| {
            (
                FpuF32(r.audio_edging.to_bits()),
                FpuF32(r.audio_braking.to_bits()),
                FpuF32(r.audio_speed.to_bits()),
                FpuF32(r.audio_pressure.to_bits()),
            )
        });
        let sum = edging + braking;
        let boost = f75c.lt(threshold);
        let factor = FpuF32::ONE - sum;
        let mut level = speed * factor;
        if boost {
            level = (level * f75c) * F_TEN;
        }
        let base = rider.wrapping_add(RIDER_CONTROLLER);
        let vt = rd32(c, base);
        let (adj, func) = virtual_slot(c, vt, base, CONTROLLER_AI_INDEX_SLOT);
        c.f[12] = f75c.0;
        let [volume_out, pitch_out] = out.pointers();
        let slot = call_words(
            c,
            func,
            &[sx(adj), sx(base), volume_out, pitch_out, 0, 0, 0, 0],
        )?;
        let surface = slot as u32;
        let prev = FpuF32(last_glide(c, this, surface));
        let diff = prev - level;
        let abs_diff = diff.abs();
        if threshold.lt(abs_diff) {
            if level.lt(prev) {
                let q = diff * F_QUARTER;
                level = prev - q;
            } else if prev.lt(level) {
                let q = (level - prev) * F_QUARTER;
                level = prev + q;
            }
        }
        for (i, reg) in [4usize, 6, 7, 4, 6].into_iter().enumerate() {
            let o = 8 * i as u32;
            copy_dword(
                c,
                reg,
                SURFACE_VOLUME_CURVE.wrapping_add(o),
                frame.wrapping_add(o),
            );
        }
        set_last_glide(c, this, surface, level.0);
        for (i, reg) in [2usize, 3, 6, 2, 3].into_iter().enumerate() {
            let o = 8 * i as u32;
            copy_dword(
                c,
                reg,
                SURFACE_PITCH_CURVE.wrapping_add(o),
                frame.wrapping_add(0x30 + o),
            );
        }
        c.f[12] = level.0;
        call_words(c, AUDIO_EVAL_CURVE5, &[sx(frame)])?;
        let volume_bits = FpuF32(c.f[0]).to_i32() as u32;
        out.set_volume(c, volume_bits);
        c.f[12] = level.0;
        call_words(c, AUDIO_EVAL_CURVE5, &[sx(frame.wrapping_add(0x30))])?;
        let pitch_f = FpuF32(c.f[0]) * F_4096;
        let pitch_bits = pitch_f.to_i32() as u32;
        out.set_pitch(c, pitch_bits);
        Ok(())
    })
}

// --- SSXAudioSystem_IsTrackedSoundPlaying (0x295028). -----------------------------------------

/// `bool SSXAudioSystem_IsTrackedSoundPlaying(SSXAudioSystem* self, int key, int subkey)`
/// (0x295028): whether a queued tracked-sound record has this key and subkey and is still
/// playing (handle 0, or a live bank-monitor instance for the handle).
pub fn ssx_audio_system_is_tracked_sound_playing(
    c: &mut Cpu,
    this: u32,
    key: u64,
    subkey: u64,
) -> R<u64> {
    let (write, read, size) = read_audio(c, this, |a| {
        (
            a.play_history.head as u32,
            a.play_history.tail as u32,
            a.play_history.array_size as u32,
        )
    });
    let total = write.wrapping_sub(read).wrapping_add(size);
    let (_, rem) = sdiv_rem(total, size);
    let queued = rem as i32 as i64;
    if queued > 0 {
        let mut write_snap = read_audio(c, this, |a| a.play_history.head as u32);
        let mut index: u32 = 0;
        loop {
            let read_snap = read_audio(c, this, |a| a.play_history.tail as u32);
            let key_word = ring_get(c, this, sx(index) as i64, write_snap, read_snap);
            let sub_index: u32 = index.wrapping_add(4);
            let sub_word = ring_get(c, this, sx(sub_index) as i64, write_snap, read_snap);
            let matched = key == key_word && subkey == sub_word;
            if !matched {
                index = index.wrapping_add(5);
            } else {
                let handle_index = sx(index.wrapping_add(1)) as i64;
                let handle = ring_get(c, this, handle_index, write_snap, read_snap);
                if handle == 0 {
                    return Ok(1);
                }
                let audio = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
                let sys = vbase(c, audio);
                let monitor = sys.wrapping_add(BANK_MONITOR_OFFSET);
                let got = call_words(c, BANK_MONITOR_FIND_INSTANCE, &[sx(monitor), handle, 1])?;
                index = index.wrapping_add(5);
                if got != 0 {
                    return Ok(1);
                }
            }
            if !((sx(index) as i64) < queued) {
                break;
            }
            write_snap = read_audio(c, this, |a| a.play_history.head as u32);
        }
    }
    Ok(0)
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

fn a_ssx_audio_system_flush_pending_speech(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_flush_pending_speech(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_update_airborne_riders(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_update_airborne_riders(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_update_uber_speech(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_update_uber_speech(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_update_loop_sfx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_update_loop_sfx(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_calc_surface_loop_remote_group0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let regs = [
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    ];
    let r = ssx_audio_system_calc_surface_loop_remote_group0(c, regs);
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_wall_hit_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        ssx_audio_system_play_wall_hit_sound(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_crowd_audio_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_update_rider_air_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_update_rider_air_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_audio_get_instance_reaction(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_get_instance_reaction(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ssx_audio_system_calc_surface_loop_group1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        ssx_audio_system_calc_surface_loop_group1(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_is_tracked_sound_playing(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_is_tracked_sound_playing(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_43b8,
        a_ssx_audio_system_flush_pending_speech,
        "SSXAudioSystem_FlushPendingSpeech",
    ),
    (
        0x0029_47b0,
        a_ssx_audio_system_update_airborne_riders,
        "SSXAudioSystem_UpdateAirborneRiders",
    ),
    (
        0x0029_b738,
        a_ssx_audio_update_uber_speech,
        "SSXAudioSystem_UpdateUberSpeech",
    ),
    (
        0x0029_d610,
        a_ssx_audio_system_update_loop_sfx,
        "SSXAudioSystem_UpdateLoopSfx",
    ),
    (
        0x0029_3b50,
        a_ssx_audio_system_calc_surface_loop_remote_group0,
        "SSXAudioSystem_CalcSurfaceLoopRemoteGroup0",
    ),
    (
        0x0029_6088,
        a_ssx_audio_system_play_wall_hit_sound,
        "SSXAudioSystem_PlayWallHitSound",
    ),
    (0x002a_6d18, a_crowd_audio_update, "CrowdAudio_Update"),
    (
        0x0029_4678,
        a_ssx_audio_system_update_rider_air_state,
        "SSXAudioSystem_UpdateRiderAirState",
    ),
    (
        0x002a_77c8,
        a_crowd_audio_get_instance_reaction,
        "CrowdAudio_GetInstanceReaction",
    ),
    (
        0x0029_3740,
        a_ssx_audio_system_calc_surface_loop_group1,
        "SSXAudioSystem_CalcSurfaceLoopGroup1",
    ),
    (
        0x0029_5028,
        a_ssx_audio_system_is_tracked_sound_playing,
        "SSXAudioSystem_IsTrackedSoundPlaying",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const ANIM_AIR_TIME: u32 = 0x98;
    const ANIM_AIR_MODE: u32 = 0xac;
    use super::*;
    const RIDER_ANIM: u32 = 0x788;
    const RIDER_PLAYER_ID: u32 = 0x870;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_HUMAN2: u32 = 0x87c;
    const RIDER_STATE: u32 = 0x2f4;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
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

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_9`).
    const GATE: u32 = DATA + 0x2360;
    const MAGIC: u32 = 0x5e20_0027;
    const SEEDS: u32 = 120;

    // Private fixture words: DATA + 0x10000 .. 0x14000.
    const CFG: u32 = DATA + 0x10000;
    const RES: u32 = CFG + 0x100;
    const CFG_REPLAY: u32 = CFG;
    const CFG_RACE: u32 = CFG + 0x08;
    const CFG_FIND: u32 = CFG + 0x10;
    const CFG_MODULE: u32 = CFG + 0x18;
    const CFG_AI: u32 = CFG + 0x20;
    const CFG_DONE: u32 = CFG + 0x28;
    const CFG_VIEW: u32 = CFG + 0x30;
    const CFG_TRACKED: u32 = CFG + 0x38;
    const CFG_CURVE: u32 = CFG + 0x40;
    const CFG_TRIGGER: u32 = CFG + 0x48;
    const CFG_FI_CTR: u32 = CFG + 0x50;
    const CFG_EVAL_CTR: u32 = CFG + 0x54;
    const CFG_CROWD_CTR: u32 = CFG + 0x58;
    const CFG_MUTATE: u32 = CFG + 0x5c;
    const CFG_CROWD_ALT: u32 = CFG + 0x60;
    const CFG_CROWD_COUNT: u32 = CFG + 0x64;
    const CFG_AIR_CTR: u32 = CFG + 0x68;
    const SCRIPT_FI: u32 = CFG + 0x800;
    const SCRIPT_EVAL: u32 = CFG + 0x880;
    const J_CALLEE: u32 = CFG + 0x1000;
    const J_PLAY: u32 = CFG + 0x1040;
    const J_TRACK: u32 = CFG + 0x1080;
    const J_AIR: u32 = CFG + 0x10c0;
    const J_SAY: u32 = CFG + 0x1140;
    const J_FIND: u32 = CFG + 0x1150;
    const J_REPLAY: u32 = CFG + 0x1160;
    const J_ARCADE: u32 = CFG + 0x1168;
    const J_START: u32 = CFG + 0x1180;
    const J_STOP: u32 = CFG + 0x1190;
    const J_LOOPSTART: u32 = CFG + 0x1198;
    const J_FI: u32 = CFG + 0x11a0;
    const J_VIEW: u32 = CFG + 0x1200;
    const J_SPEECH: u32 = CFG + 0x1210;
    const J_WTRACKED: u32 = CFG + 0x1218;
    const J_CROWD: u32 = CFG + 0x1230;

    // Fixture objects, also inside DATA + 0x20000 .. 0x33000.
    const CROWD_THIS: u32 = DATA + 0x20000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn journal(c: &mut Cpu, at: u32, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    macro_rules! speech_fake {
        ($name:ident, $slot:ident, $gen:ident) => {
            gated!($name, s08, $slot, $gen, |c| {
                journal(c, J_SPEECH, &[c.g[A0][0]]);
                answer(c, 0)
            });
        };
    }

    speech_fake!(fake_002a26f0, OVERRIDE_002A26F0, f_002a26f0__generated);
    speech_fake!(fake_002a2ad0, OVERRIDE_002A2AD0, f_002a2ad0__generated);
    speech_fake!(fake_002a2638, OVERRIDE_002A2638, f_002a2638__generated);
    speech_fake!(fake_002a2b88, OVERRIDE_002A2B88, f_002a2b88__generated);
    speech_fake!(fake_002a2c30, OVERRIDE_002A2C30, f_002a2c30__generated);
    speech_fake!(fake_002a1138, OVERRIDE_002A1138, f_002a1138__generated);
    speech_fake!(fake_002a2860, OVERRIDE_002A2860, f_002a2860__generated);
    speech_fake!(fake_002a2e50, OVERRIDE_002A2E50, f_002a2e50__generated);
    speech_fake!(fake_002a2568, OVERRIDE_002A2568, f_002a2568__generated);
    speech_fake!(fake_002a27d8, OVERRIDE_002A27D8, f_002a27d8__generated);

    gated!(
        fake_002a1400,
        s08,
        OVERRIDE_002A1400,
        f_002a1400__generated,
        |c| {
            journal(c, J_SPEECH, &[c.g[A0][0]]);
            journal(c, J_SAY, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0)
        }
    );

    gated!(
        fake_0028b1d8,
        s07,
        OVERRIDE_0028B1D8,
        f_0028b1d8__generated,
        |c| {
            let v = c.bus.read32(CFG_RACE);
            answer(c, sx(v))
        }
    );

    gated!(
        fake_00294678,
        s07,
        OVERRIDE_00294678,
        f_00294678__generated,
        |c| {
            let n = c.bus.read32(CFG_AIR_CTR);
            c.bus.write32(CFG_AIR_CTR, n.wrapping_add(1));
            let base = J_AIR + 16 * (n & 7);
            c.bus.write64(base, c.g[A0][0]);
            c.bus.write64(base + 8, c.g[A1][0]);
            answer(c, 0)
        }
    );

    gated!(
        fake_00288ae0,
        s07,
        OVERRIDE_00288AE0,
        f_00288ae0__generated,
        |c| {
            journal(c, J_REPLAY, &[c.g[A0][0]]);
            let v = c.bus.read64(CFG_REPLAY);
            answer(c, v)
        }
    );

    gated!(
        fake_00285d98,
        s07,
        OVERRIDE_00285D98,
        f_00285d98__generated,
        |c| {
            journal(c, J_FIND, &[c.g[A0][0], c.g[A1][0]]);
            let v = c.bus.read64(CFG_FIND);
            answer(c, v)
        }
    );

    gated!(
        fake_0028b1c8,
        s07,
        OVERRIDE_0028B1C8,
        f_0028b1c8__generated,
        |c| {
            let v = c.bus.read32(CFG_MODULE);
            answer(c, sx(v))
        }
    );

    gated!(
        fake_00293538,
        s07,
        OVERRIDE_00293538,
        f_00293538__generated,
        |c| {
            let regs = [
                c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
                c.g[T3][0],
            ];
            journal(c, J_CALLEE, &regs);
            answer(c, 0x0123_4567_89ab_cdef)
        }
    );

    gated!(
        fake_00290c10,
        s07,
        OVERRIDE_00290C10,
        f_00290c10__generated,
        |c| {
            c.f[0] = c.bus.read32(CFG_CURVE);
            answer(c, 0)
        }
    );

    gated!(
        fake_00290b58,
        s07,
        OVERRIDE_00290B58,
        f_00290b58__generated,
        |c| {
            let n = c.bus.read32(CFG_EVAL_CTR);
            c.bus.write32(CFG_EVAL_CTR, n.wrapping_add(1));
            c.f[0] = c.bus.read32(SCRIPT_EVAL + 4 * (n & 15));
            answer(c, 0)
        }
    );

    gated!(
        fake_00288b40,
        s07,
        OVERRIDE_00288B40,
        f_00288b40__generated,
        |c| {
            journal(c, J_VIEW, &[c.g[A0][0], c.g[A1][0]]);
            let v = c.bus.read64(CFG_VIEW);
            answer(c, v)
        }
    );

    gated!(
        fake_00295028,
        s08,
        OVERRIDE_00295028,
        f_00295028__generated,
        |c| {
            journal(c, J_WTRACKED, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
            let v = c.bus.read64(CFG_TRACKED);
            answer(c, v)
        }
    );

    gated!(
        fake_002b5f60,
        s08,
        OVERRIDE_002B5F60,
        f_002b5f60__generated,
        |c| {
            journal(
                c,
                J_PLAY,
                &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]],
            );
            let v = c.bus.read64(CFG_TRIGGER);
            answer(c, v)
        }
    );

    gated!(
        fake_00295628,
        s08,
        OVERRIDE_00295628,
        f_00295628__generated,
        |c| {
            journal(
                c,
                J_TRACK,
                &[
                    c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0],
                ],
            );
            answer(c, 0)
        }
    );

    gated!(
        fake_002ad550,
        s08,
        OVERRIDE_002AD550,
        f_002ad550__generated,
        |c| {
            let n = c.bus.read32(CFG_FI_CTR);
            c.bus.write32(CFG_FI_CTR, n.wrapping_add(1));
            let j = J_FI + 24 * (n & 3);
            c.bus.write64(j, c.g[A0][0]);
            c.bus.write64(j + 8, c.g[A1][0]);
            c.bus.write64(j + 16, c.g[A2][0]);
            let v = c.bus.read64(SCRIPT_FI + 8 * (n & 15));
            answer(c, v)
        }
    );

    gated!(
        fake_002a4e88,
        s08,
        OVERRIDE_002A4E88,
        f_002a4e88__generated,
        |c| {
            let n = c.bus.read32(CFG_CROWD_CTR);
            c.bus.write32(CFG_CROWD_CTR, n.wrapping_add(1));
            c.bus.write64(J_CROWD + 8 * (n & 7), c.g[A0][0]);
            if n == 0 {
                let mutate = c.bus.read32(CFG_MUTATE);
                if mutate & 1 != 0 {
                    let alt = c.bus.read32(CFG_CROWD_ALT);
                    c.bus.write32(CROWD_THIS + CROWD_INSTANCES, alt);
                }
                if mutate & 2 != 0 {
                    let count = c.bus.read32(CFG_CROWD_COUNT);
                    c.bus.write32(CROWD_THIS + CROWD_COUNT, count);
                }
            }
            answer(c, 0)
        }
    );

    gated!(
        fake_002a3de0,
        s08,
        OVERRIDE_002A3DE0,
        f_002a3de0__generated,
        |c| {
            journal(c, J_ARCADE, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
            answer(c, 0)
        }
    );

    gated!(
        fake_002a7408,
        s08,
        OVERRIDE_002A7408,
        f_002a7408__generated,
        |c| {
            journal(c, J_START, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0)
        }
    );

    gated!(
        fake_0029fcc8,
        s08,
        OVERRIDE_0029FCC8,
        f_0029fcc8__generated,
        |c| {
            journal(c, J_SAY, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0)
        }
    );

    gated!(
        fake_003b58a0,
        s13,
        OVERRIDE_003B58A0,
        f_003b58a0__generated,
        |c| answer(c, 0)
    );

    gated!(
        fake_003b8ab8,
        s13,
        OVERRIDE_003B8AB8,
        f_003b8ab8__generated,
        |c| {
            let v = c.bus.read64(CFG_DONE);
            answer(c, v)
        }
    );

    gated!(
        fake_003b58d8,
        s13,
        OVERRIDE_003B58D8,
        f_003b58d8__generated,
        |c| answer(c, 0)
    );

    gated!(
        fake_0029d678,
        s08,
        OVERRIDE_0029D678,
        f_0029d678__generated,
        |c| {
            journal(c, J_STOP, &[c.g[A0][0]]);
            answer(c, 0)
        }
    );

    gated!(
        fake_0029d370,
        s08,
        OVERRIDE_0029D370,
        f_0029d370__generated,
        |c| {
            journal(c, J_LOOPSTART, &[c.g[A0][0]]);
            answer(c, 0)
        }
    );

    gated!(
        fake_00140b80,
        s01,
        OVERRIDE_00140B80,
        f_00140b80__generated,
        |c| {
            let v = c.bus.read64(CFG_AI);
            answer(c, v)
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A26F0),
                fake_002a26f0,
                prev_cell(fake_002a26f0),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A2AD0),
                fake_002a2ad0,
                prev_cell(fake_002a2ad0),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A2638),
                fake_002a2638,
                prev_cell(fake_002a2638),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A2B88),
                fake_002a2b88,
                prev_cell(fake_002a2b88),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A2C30),
                fake_002a2c30,
                prev_cell(fake_002a2c30),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A1138),
                fake_002a1138,
                prev_cell(fake_002a1138),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A2860),
                fake_002a2860,
                prev_cell(fake_002a2860),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A2E50),
                fake_002a2e50,
                prev_cell(fake_002a2e50),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A2568),
                fake_002a2568,
                prev_cell(fake_002a2568),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A27D8),
                fake_002a27d8,
                prev_cell(fake_002a27d8),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A1400),
                fake_002a1400,
                prev_cell(fake_002a1400),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B1D8),
                fake_0028b1d8,
                prev_cell(fake_0028b1d8),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00294678),
                fake_00294678,
                prev_cell(fake_00294678),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288AE0),
                fake_00288ae0,
                prev_cell(fake_00288ae0),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00285D98),
                fake_00285d98,
                prev_cell(fake_00285d98),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B1C8),
                fake_0028b1c8,
                prev_cell(fake_0028b1c8),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00293538),
                fake_00293538,
                prev_cell(fake_00293538),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00290C10),
                fake_00290c10,
                prev_cell(fake_00290c10),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00290B58),
                fake_00290b58,
                prev_cell(fake_00290b58),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288B40),
                fake_00288b40,
                prev_cell(fake_00288b40),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_00295028),
                fake_00295028,
                prev_cell(fake_00295028),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B5F60),
                fake_002b5f60,
                prev_cell(fake_002b5f60),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_00295628),
                fake_00295628,
                prev_cell(fake_00295628),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AD550),
                fake_002ad550,
                prev_cell(fake_002ad550),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A4E88),
                fake_002a4e88,
                prev_cell(fake_002a4e88),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A3DE0),
                fake_002a3de0,
                prev_cell(fake_002a3de0),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7408),
                fake_002a7408,
                prev_cell(fake_002a7408),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029FCC8),
                fake_0029fcc8,
                prev_cell(fake_0029fcc8),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
                fake_003b58a0,
                prev_cell(fake_003b58a0),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B8AB8),
                fake_003b8ab8,
                prev_cell(fake_003b8ab8),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
                fake_003b58d8,
                prev_cell(fake_003b58d8),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029D678),
                fake_0029d678,
                prev_cell(fake_0029d678),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029D370),
                fake_0029d370,
                prev_cell(fake_0029d370),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00140B80),
                fake_00140b80,
                prev_cell(fake_00140b80),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, salt: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    // --- SSXAudioSystem_FlushPendingSpeech (0x2a43b8). ----------------------------------------
    //
    // Branches: no request, each of the 12 request flags, multiple requests (higher priority
    // plays, lower flag left set), and the independent rider line 0x20b9 with rider null/present.

    const F_THIS: u32 = DATA + 0x20000;
    const F_RACE: u32 = DATA + 0x30000;
    const F_RIDER: u32 = DATA + 0x31000;

    #[test]
    fn ssx_audio_system_flush_pending_speech_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002a43b8__generated,
            a_ssx_audio_system_flush_pending_speech,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x2a43b8, 0x002a_43b8);
                let this = F_THIS;
                let this64 = if seed % 7 == 0 {
                    (1u64 << 32) | this as u64
                } else {
                    sx(this)
                };
                c.g[A0][0] = this64;
                put32(c, CFG_RACE, F_RACE);
                const FLAGS: [u32; 13] = [
                    SPEECH_20E5,
                    SPEECH_212B,
                    SPEECH_20BA,
                    SPEECH_212C,
                    SPEECH_212D,
                    SPEECH_RIDER_20D3,
                    SPEECH_20CF,
                    SPEECH_CHATTER_A,
                    SPEECH_CHATTER_B,
                    SPEECH_CHATTER_C,
                    SPEECH_20CC,
                    SPEECH_20E6,
                    0,
                ];
                let pick = (seed % 13) as usize;
                let flag = FLAGS[pick];
                if flag != 0 {
                    put32(c, this.wrapping_add(flag), 1 + (r.next_u32() & 0xffff));
                }
                if seed % 5 == 0 && flag != 0 && flag != SPEECH_20E6 {
                    put32(c, this.wrapping_add(SPEECH_20E6), 3);
                }
                put32(c, this.wrapping_add(SPEECH_20CF_ARG), seed % 7);
                put32(c, this.wrapping_add(SPEECH_20CC_ARG), seed % 5);
                put32(
                    c,
                    this.wrapping_add(SPEECH_RIDER_20B9),
                    if seed % 4 == 0 { 0 } else { 1 + seed },
                );
                let idx = seed % 4;
                put32(c, this.wrapping_add(SPEECH_RIDER_20B9_INDEX), idx);
                put32(
                    c,
                    F_RACE.wrapping_add(RACE_RIDERS).wrapping_add(4 * idx),
                    if seed % 3 == 0 { 0 } else { F_RIDER },
                );
            },
        );
    }

    // --- SSXAudioSystem_UpdateAirborneRiders (0x2947b0). -------------------------------------
    //
    // Branches: flags clear/set, race count negative/zero/1..7, rider null/present, both calls
    // of GetRaceMan and the UpdateRiderAirState call.

    const A_THIS: u32 = DATA + 0x20000;
    const A_RACE: u32 = DATA + 0x30000;
    const A_RIDERS: u32 = DATA + 0x32000;

    #[test]
    fn ssx_audio_system_update_airborne_riders_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_002947b0__generated,
            a_ssx_audio_system_update_airborne_riders,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x2947b0, 0x0029_47b0);
                let this = A_THIS;
                let this64 = if seed % 6 == 0 {
                    (1u64 << 32) | this as u64
                } else {
                    sx(this)
                };
                c.g[A0][0] = this64;
                put32(c, CFG_RACE, A_RACE);
                put32(c, CFG_AIR_CTR, 0);
                let count = match seed % 7 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 1,
                    3 => 2,
                    4 => 6,
                    5 => 7,
                    _ => (seed / 7) % 8,
                };
                put32(c, A_RACE + RACE_COUNT, count);
                for i in 0..6u32 {
                    let flag = if (seed + i) % 4 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    };
                    put32(c, this + SYS_AIR_FLAGS + 4 * i, flag);
                    let rider = if (seed + i) % 5 == 0 {
                        0
                    } else {
                        A_RIDERS + 0x100 * i
                    };
                    put32(c, A_RACE + RACE_RIDERS + 4 * i, rider);
                }
            },
        );
    }

    // --- SSXAudioSystem_UpdateUberSpeech (0x29b738). ------------------------------------------
    //
    // Branches: replay playing 0/1/noncanonical-high; tracked rider same or different; state
    // not 10 / 10; last state equal or different; game mode not 4 / 4.

    const U_THIS: u32 = DATA + 0x20000;
    const U_RIDER: u32 = DATA + 0x30000;
    const U_MODULE: u32 = DATA + 0x31000;

    #[test]
    fn ssx_audio_update_uber_speech_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029b738__generated,
            a_ssx_audio_update_uber_speech,
            SEEDS,
            &|c, seed| {
                let _ = base(c, seed, 0x29b738, 0x0029_b738);
                let this = U_THIS;
                let this64 = if seed % 5 == 0 {
                    (1u64 << 32) | this as u64
                } else {
                    sx(this)
                };
                c.g[A0][0] = this64;
                put32(c, CFG_MODULE, U_MODULE);
                let replay = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    _ => 0,
                };
                put64(c, CFG_REPLAY, replay);
                let rider64 = if seed % 3 == 0 {
                    (0x1u64 << 32) | U_RIDER as u64
                } else {
                    sx(U_RIDER)
                };
                put64(c, CFG_FIND, rider64);
                let id = (seed / 4) % 3;
                let tracked = if (seed >> 4) & 1 != 0 {
                    id.wrapping_add(1)
                } else {
                    id
                };
                put32(c, U_RIDER + RIDER_PLAYER_ID, id);
                put32(c, this + SYS_UBER_RIDER_ID, tracked);
                let state = if (seed >> 5) & 1 != 0 { 10 } else { 3 };
                put32(c, U_RIDER + RIDER_STATE, state);
                let last = if (seed >> 6) & 1 != 0 { 10 } else { 0 };
                put32(c, this + SYS_UBER_LAST_STATE, last);
                let mode = if (seed >> 7) & 1 != 0 { 4 } else { 2 };
                put32(c, U_MODULE + UBER_GAME_MODE, mode);
            },
        );
    }

    // --- SSXAudioSystem_UpdateLoopSfx (0x29d610). --------------------------------------------
    //
    // Branches: loop active clear/set; handle-done answer 0, positive, -1 and noncanonical high;
    // stop and restart path.

    const L_THIS: u32 = DATA + 0x20000;

    #[test]
    fn ssx_audio_system_update_loop_sfx_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029d610__generated,
            a_ssx_audio_system_update_loop_sfx,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x29d610, 0x0029_d610);
                let this = L_THIS;
                let this64 = if seed % 5 == 0 {
                    (1u64 << 32) | this as u64
                } else {
                    sx(this)
                };
                c.g[A0][0] = this64;
                let active = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
                put32(c, this + SYS_LOOP_ACTIVE, active);
                let handle = if seed % 3 == 0 {
                    0x8000_0000 | (r.next_u32() & 0xff)
                } else {
                    r.next_u32() & 0xff
                };
                put32(c, this + SYS_LOOP_HANDLE, handle);
                let done = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => 0x1_0000_0000,
                    _ => seed as u64 + 1,
                };
                put64(c, CFG_DONE, done);
            },
        );
    }

    // --- SSXAudioSystem_CalcSurfaceLoopRemoteGroup0 (0x293b50). ------------------------------
    //
    // Branches: one forwarding call with every argument register a0..t3 arbitrary 64-bit values,
    // and the full 64-bit return value passed through.

    fn old_remote0(c: &mut Cpu) {
        ssx3_ee::s07::f_00293b50__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn new_remote0(c: &mut Cpu) {
        a_ssx_audio_system_calc_surface_loop_remote_group0(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    #[test]
    fn ssx_audio_system_calc_surface_loop_remote_group0_boundary() {
        fakes::boundary(old_remote0, new_remote0, 80, &|c, seed| {
            let mut r = base(c, seed, 0x293b50, 0x0029_3b50);
            for i in 0..8usize {
                c.g[A0 + i][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            }
        });
    }

    // --- SSXAudioSystem_PlayWallHitSound (0x296088). ------------------------------------------
    //
    // Branches: no sound table; FindViewInRange negative/zero/positive (also high-bit signed);
    // tracked sound already playing 0/1/full-high; volume clamp below 0, 0..127, >=128; table
    // count / idx in and out of range; id zero fallback; PlayTriggerSound failure/success with
    // full 64-bit handles; TrackSound clock+1000; rider position/velocity methods real through
    // the actual cRider vtable slot (getPosition 0x1408f0 and getVelocity 0x140910).

    const W_THIS: u32 = DATA + 0x20000;
    const W_RIDER: u32 = DATA + 0x21000;
    const W_EVT: u32 = DATA + 0x22000;
    const W_SOUNDS: u32 = DATA + 0x22100;
    const W_TABLE: u32 = DATA + 0x22200;
    const W_WTM: u32 = DATA + 0x23000;
    const W_PLAYER: u32 = DATA + 0x24000;
    const W_CLOCK: u32 = DATA + 0x24100;
    const W_VT: u32 = DATA + 0x25000;

    #[test]
    fn ssx_audio_system_play_wall_hit_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_00296088__generated,
            a_ssx_audio_system_play_wall_hit_sound,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x296088, 0x0029_6088);
                let this64 = if seed % 5 == 0 {
                    (0x1u64 << 32) | W_THIS as u64
                } else {
                    sx(W_THIS)
                };
                let rider64 = sx(W_RIDER);
                let evt64 = sx(W_EVT);
                let idx64: u64 = match seed % 8 {
                    0 => u64::MAX,
                    1 => sx(0xffff_fffe),
                    2 => (1u64 << 32) | 1,
                    3 => 0,
                    _ => (seed % 5) as u64,
                };
                c.g[A0][0] = this64;
                c.g[A1][0] = rider64;
                c.g[A2][0] = evt64;
                c.g[A3][0] = idx64;
                // Real cRider vtable for the controller subobject at rider+0x6c0: delta 0xf940.
                put32(c, W_RIDER + RIDER_CONTROLLER, W_VT);
                put32(c, W_VT + CONTROLLER_POS_SLOT, 0x0000_f940);
                put32(c, W_VT + CONTROLLER_POS_SLOT + 4, 0x0014_08f0);
                put32(c, W_VT + CONTROLLER_VEL_SLOT, 0x0000_f940);
                put32(c, W_VT + CONTROLLER_VEL_SLOT + 4, 0x0014_0910);
                for k in 0..4u32 {
                    put32(c, W_RIDER + 0x1e0 + 4 * k, r.edge_f32());
                    put32(c, W_RIDER + 0x110 + 4 * k, r.next_u32());
                }
                if seed % 11 == 0 {
                    put32(c, W_EVT + EVENT_SOUNDS_TABLE, 0);
                } else {
                    put32(c, W_EVT + EVENT_SOUNDS_TABLE, W_SOUNDS);
                    put32(c, W_SOUNDS + 0x10, W_TABLE);
                    let count = match seed % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        3 => 4,
                        _ => r.next_u32() % 5,
                    };
                    put32(c, W_TABLE, count);
                    for k in 0..4u32 {
                        let id = if r.next_u32() % 3 == 0 {
                            0
                        } else {
                            1 + r.next_u32() % 7
                        };
                        put32(c, W_TABLE + 8 + 4 * k, id);
                    }
                }
                put32(c, GAME_GP + TRIGGER_MANAGER_GP, W_WTM);
                put32(c, W_THIS + SYS_AUDIO, W_PLAYER);
                put32(c, W_PLAYER, W_CLOCK);
                put32(c, W_CLOCK + PLAYER_CLOCK, r.next_u32());
                let view = match seed % 6 {
                    0 => 0xffff_ffff_ffff_ffff,
                    1 => 0xffff_ffff_ffff_fffe,
                    2 => 0,
                    3 => 1,
                    4 => 0x1_0000_0000,
                    _ => (r.next_u32() % 4) as u64,
                };
                put64(c, CFG_VIEW, view);
                let tracked = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    3 => 0xffff_ffff_ffff_ffff,
                    _ => 0,
                };
                put64(c, CFG_TRACKED, tracked);
                let curve = match seed % 7 {
                    0 => (-5.0f32).to_bits(),
                    1 => 0.0f32.to_bits(),
                    2 => 25.0f32.to_bits(),
                    3 => 126.0f32.to_bits(),
                    4 => 127.0f32.to_bits(),
                    5 => 128.0f32.to_bits(),
                    _ => 5000.0f32.to_bits(),
                };
                put32(c, CFG_CURVE, curve);
                let trigger = match seed % 5 {
                    0 => 0xffff_ffff_ffff_ffff,
                    1 => 0xffff_ffff_ffff_fffb,
                    2 => 0,
                    3 => 5,
                    _ => (0x1u64 << 32) | 7,
                };
                put64(c, CFG_TRIGGER, trigger);
                adopt_vbases(c, seed, &[W_THIS + SYS_AUDIO, W_PLAYER]);
            },
        );
    }

    // --- CrowdAudio_Update (0x2a6d18). --------------------------------------------------------
    //
    // Branches: count <= 0, 0, positive; the fake instance update changes the array pointer and/or
    // count after the first call so the reload of both in the loop is exercised; the instance
    // argument is journaled per call.

    const C_ARR1: u32 = DATA + 0x21000;
    const C_ARR2: u32 = DATA + 0x22000;

    #[test]
    fn crowd_audio_update_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002a6d18__generated,
            a_crowd_audio_update,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x2a6d18, 0x002a_6d18);
                c.g[A0][0] = sx(CROWD_THIS);
                put32(c, CFG_CROWD_CTR, 0);
                let count: i32 = match seed % 8 {
                    0 => 0,
                    1 => -1,
                    2 => -5,
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    6 => 4,
                    _ => 1 + (r.next_u32() % 4) as i32,
                };
                put32(c, CROWD_THIS + CROWD_COUNT, count as u32);
                put32(c, CROWD_THIS + CROWD_INSTANCES, C_ARR1);
                let mode = (seed / 8) % 4;
                put32(c, CFG_MUTATE, mode as u32);
                put32(
                    c,
                    CFG_CROWD_ALT,
                    if (seed / 32) % 2 == 0 { C_ARR2 } else { C_ARR1 },
                );
                let new_count = match (seed / 64) % 4 {
                    0 => 0,
                    1 => 2,
                    2 => 4,
                    _ => 5,
                };
                put32(c, CFG_CROWD_COUNT, new_count);
            },
        );
    }

    // --- SSXAudioSystem_UpdateRiderAirState (0x294678). ---------------------------------------
    //
    // Branches: air mode 1/3 vs landed; landed/airborne virtual slot; SetRiderAirFlag real call
    // with valid, positive-high and negative-high slot values; replay 0/1/full-high; human/human2
    // combinations and player id (full sign-extended); FindRider equal/different in full 64 bits;
    // air time below/equal/above 2.0; anticipation start.

    const R_THIS: u32 = DATA + 0x20000;
    const R_RIDER: u32 = DATA + 0x30000;
    const R_ANIM: u32 = DATA + 0x31000;
    const R_VT: u32 = DATA + 0x32000;

    #[test]
    fn ssx_audio_system_update_rider_air_state_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_00294678__generated,
            a_ssx_audio_system_update_rider_air_state,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x294678, 0x0029_4678);
                let this = R_THIS;
                let this64 = if seed % 6 == 0 {
                    (1u64 << 32) | this as u64
                } else {
                    sx(this)
                };
                let rider = R_RIDER;
                let rider64 = if seed % 7 == 0 {
                    (0x2u64 << 32) | rider as u64
                } else {
                    sx(rider)
                };
                c.g[A0][0] = this64;
                c.g[A1][0] = rider64;
                for i in 0..6u32 {
                    put32(c, this + SYS_AIR_FLAGS + 4 * i, 0x1111_0000 + i);
                }
                put32(c, rider + RIDER_CONTROLLER, R_VT);
                put32(c, R_VT + CONTROLLER_AI_INDEX_SLOT, 0x0000_f940);
                put32(c, R_VT + CONTROLLER_AI_INDEX_SLOT + 4, 0x0014_0b80);
                put32(c, rider + RIDER_ANIM, R_ANIM);
                let mode = [1u32, 3, 0, 2, 4, 1][(seed % 6) as usize];
                put32(c, R_ANIM + ANIM_AIR_MODE, mode);
                let air_bits = match seed % 6 {
                    0 => (-1.0f32).to_bits(),
                    1 => 0.0f32.to_bits(),
                    2 => 1.999f32.to_bits(),
                    3 => 2.0f32.to_bits(),
                    4 => 2.001f32.to_bits(),
                    _ => r.edge_f32(),
                };
                put32(c, R_ANIM + ANIM_AIR_TIME, air_bits);
                let human = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => r.next_u32(),
                    _ => 1,
                };
                put32(c, rider + RIDER_HUMAN, human);
                let human2 = match (seed / 4) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000 | (r.next_u32() & 0xffff),
                    _ => r.next_u32(),
                };
                put32(c, rider + RIDER_HUMAN2, human2);
                put32(c, rider + RIDER_PLAYER_ID, r.next_u32());
                let replay = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    _ => 0,
                };
                put64(c, CFG_REPLAY, replay);
                let slot_idx = seed % 6;
                let slot64 = match (seed / 6) % 3 {
                    0 => slot_idx as u64,
                    1 => (0x1u64 << 32) | slot_idx as u64,
                    _ => 0xffff_ffff_0000_0000u64 | slot_idx as u64,
                };
                put64(c, CFG_AI, slot64);
                let find = match (seed / 18) % 4 {
                    0 => rider64,
                    1 => rider64 ^ (1u64 << 40),
                    2 => (0x3u64 << 32) | rider as u64,
                    _ => rider64,
                };
                put64(c, CFG_FIND, find);
            },
        );
    }

    // --- CrowdAudio_GetInstanceReaction (0x2a77c8). -------------------------------------------
    //
    // Branches: in-range / out-of-range from count 0, positive, negative; indices below/at/above
    // the count, negative and noncanonical high words in a1; leaf (boundary_mapped). The result
    // (sign-extended lw) is stored into RES for the RAM comparison.

    const CG_CROWD: u32 = DATA + 0x20000;
    const CG_INST: u32 = DATA + 0x21000;

    fn old_crowd_get(c: &mut Cpu) {
        ssx3_ee::s08::f_002a77c8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn new_crowd_get(c: &mut Cpu) {
        a_crowd_audio_get_instance_reaction(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    #[test]
    fn crowd_audio_get_instance_reaction_boundary() {
        fakes::boundary_mapped(
            old_crowd_get,
            new_crowd_get,
            200,
            &|c, seed| {
                let mut r = base(c, seed, 0x2a77c8, 0x002a_77c8);
                let count = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 5,
                    4 => 8,
                    5 => 0xffff_ffff,
                    _ => 0xffff_fffe,
                };
                put32(c, CG_CROWD + CROWD_COUNT, count);
                put32(c, CG_CROWD + CROWD_INSTANCES, CG_INST);
                for i in 0..8u32 {
                    fill(
                        c,
                        &mut r,
                        CG_INST + CROWD_INSTANCE_SIZE * i + CROWD_INSTANCE_REACTION,
                        1,
                    );
                }
                c.g[A0][0] = sx(CG_CROWD);
                let i: u64 = match seed % 10 {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    3 => 7,
                    4 => 8,
                    5 => u64::MAX,
                    6 => 0xffff_ffff_ffff_fff8,
                    7 => (1u64 << 32) | (seed % 8) as u64,
                    8 => (0xffff_ffffu64 << 32) | (seed % 8) as u64,
                    _ => (r.next_u32() % 10) as u64,
                };
                c.g[A1][0] = i;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SSXAudioSystem_CalcSurfaceLoopGroup1 (0x293740). -------------------------------------
    //
    // Branches: boost under/at/over threshold; surface index via the real cRider getAIIndex
    // vtable slot (faked at its real target 0x140b80) with high-word variants; previous level
    // below/above/equal/near and random; both quarter-way smoothing branches and the unchanged
    // path; the two stack curve copies (from real .rodata addresses) and both Audio_EvalCurve5
    // calls with the FPU level in f12; pitch/volume int results.

    const S_SYS: u32 = DATA + 0x20000;
    const S_RIDER: u32 = DATA + 0x30000;
    const S_VT: u32 = DATA + 0x31000;
    const S_PITCH: u32 = DATA + 0x32000;
    const S_VOL: u32 = DATA + 0x32004;

    #[test]
    fn ssx_audio_system_calc_surface_loop_group1_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_00293740__generated,
            a_ssx_audio_system_calc_surface_loop_group1,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x293740, 0x0029_3740);
                let case = seed % 8;
                let (threshold, f754, f750, f758, f75c): (u32, u32, u32, u32, u32) = match case {
                    0 | 1 | 2 => (0.3f32.to_bits(), 0, 0, 1.0f32.to_bits(), 10.0f32.to_bits()),
                    3 => (2.0f32.to_bits(), 0, 0, 1.0f32.to_bits(), 10.0f32.to_bits()),
                    4 => (1.0f32.to_bits(), 0, 0, 2.0f32.to_bits(), 0.5f32.to_bits()),
                    5 => (0.5f32.to_bits(), 0, 0, 1.0f32.to_bits(), 0.5f32.to_bits()),
                    6 => (
                        0.3f32.to_bits(),
                        2.0f32.to_bits(),
                        2.0f32.to_bits(),
                        1.0f32.to_bits(),
                        10.0f32.to_bits(),
                    ),
                    _ => (
                        r.edge_f32(),
                        r.edge_f32(),
                        r.edge_f32(),
                        r.edge_f32(),
                        r.edge_f32(),
                    ),
                };
                put32(c, GAME_GP.wrapping_sub(SURFACE_THRESHOLD_GP), threshold);
                put32(c, S_RIDER + 0x754, f754);
                put32(c, S_RIDER + 0x750, f750);
                put32(c, S_RIDER + 0x758, f758);
                put32(c, S_RIDER + 0x75c, f75c);
                put32(c, S_RIDER + RIDER_CONTROLLER, S_VT);
                put32(c, S_VT + CONTROLLER_AI_INDEX_SLOT, 0x0000_f940);
                put32(c, S_VT + CONTROLLER_AI_INDEX_SLOT + 4, 0x0014_0b80);
                let idx = (seed % 10) as u32;
                let slot64 = match (seed / 40) % 3 {
                    0 => idx as u64,
                    1 => (0x1u64 << 32) | idx as u64,
                    _ => 0xffff_ffff_0000_0000u64 | idx as u64,
                };
                put64(c, CFG_AI, slot64);
                let prev_bits: u32 = match case {
                    0 | 4 | 6 => 100.0f32.to_bits(),
                    1 => (-100.0f32).to_bits(),
                    2 | 5 => 1.0f32.to_bits(),
                    3 => 1.5f32.to_bits(),
                    _ => r.edge_f32(),
                };
                for i in 0..10u32 {
                    let bits = if case == 7 { r.edge_f32() } else { prev_bits };
                    put32(c, S_SYS + SYS_LEVELS + 4 * i, bits);
                }
                // Real .rodata curve tables (five dwords each, adjacent at 0x482bc8..0x482c18).
                fill(c, &mut r, SURFACE_PITCH_CURVE, 10);
                fill(c, &mut r, SURFACE_VOLUME_CURVE, 10);
                put32(c, CFG_EVAL_CTR, 0);
                for i in 0..16u32 {
                    let bits = match (seed as usize + i as usize) % 8 {
                        0 => 0.0f32.to_bits(),
                        1 => 1.5f32.to_bits(),
                        2 => (-2.25f32).to_bits(),
                        3 => 127.9f32.to_bits(),
                        4 => (-0.5f32).to_bits(),
                        5 => 100.25f32.to_bits(),
                        6 => 4095.99f32.to_bits(),
                        _ => r.edge_f32(),
                    };
                    put32(c, SCRIPT_EVAL + 4 * i, bits);
                }
                put32(c, S_PITCH, 0);
                put32(c, S_VOL, 0);
                c.g[A0][0] = sx(S_SYS);
                c.g[A1][0] = sx(S_RIDER);
                c.g[A2][0] = sx(S_PITCH);
                c.g[A3][0] = sx(S_VOL);
            },
        );
    }

    // --- SSXAudioSystem_IsTrackedSoundPlaying (0x295028). -------------------------------------
    //
    // Branches: ring empty (queued <= 0, size 0 division quirks), one or two records, key/subkey
    // match and mismatch (including noncanonical high bits in key/subkey), handle 0 and nonzero,
    // BankMonitor_FindInstance found/not found with full 64-bit answers and scripted repeats,
    // multiple loop iterations and the size-0 ring indexing path. Result stored into RES.

    const T_THIS: u32 = DATA + 0x20000;
    const T_AUDIO: u32 = DATA + 0x22000;
    const T_SYS: u32 = DATA + 0x22100;
    const T_RING: u32 = DATA + 0x23000;

    fn old_tracked(c: &mut Cpu) {
        ssx3_ee::s08::f_00295028__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn new_tracked(c: &mut Cpu) {
        a_ssx_audio_system_is_tracked_sound_playing(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    #[test]
    fn ssx_audio_system_is_tracked_sound_playing_boundary() {
        fakes::boundary(old_tracked, new_tracked, 240, &|c, seed| {
            let mut r = base(c, seed, 0x295028, 0x0029_5028);
            let this = T_THIS;
            c.g[A0][0] = sx(this);
            put32(c, this + SYS_AUDIO, T_AUDIO);
            put32(c, T_AUDIO, T_SYS);
            put32(c, CFG_FI_CTR, 0);
            for i in 0..16u32 {
                put64(c, SCRIPT_FI + 8 * i, 0);
            }
            let case = seed % 8;
            let needs_two = case == 5 || case == 6 || case == 7;
            let size: u32 = if needs_two {
                [15u32, 23, 40][((seed / 8) % 3) as usize]
            } else {
                [0u32, 9, 10, 15, 23, 40][((seed / 2) % 6) as usize]
            };
            let qwords: u32 = match case {
                0 => 0,
                1..=4 => 5,
                _ => 10,
            };
            let q_eff = if size == 0 {
                qwords
            } else {
                qwords.min(size - 1)
            };
            let (read, write) = if size == 0 {
                let read = ((seed / 8) % 4) as u32;
                (read, read.wrapping_add(qwords))
            } else {
                let read = r.next_u32() % size;
                (read, (read + q_eff) % size)
            };
            put32(c, this + SYS_RING_SIZE, size);
            put32(c, this + SYS_RING_WORDS, T_RING);
            put32(c, this + SYS_RING_READ, read);
            put32(c, this + SYS_RING_WRITE, write);
            fill(c, &mut r, T_RING, 128);
            let ring_at = |p: u32| -> u32 {
                if size == 0 {
                    T_RING + 4 * (read + p)
                } else {
                    T_RING + 4 * ((read + p) % size)
                }
            };
            let keyword = 1 + (seed % 3);
            let subword = seed % 2;
            let (key64, sub64) = if case == 4 {
                if (seed / 8) % 2 == 0 {
                    ((1u64 << 32) | keyword as u64, sx(subword))
                } else {
                    (sx(keyword), (1u64 << 32) | subword as u64)
                }
            } else {
                (sx(keyword), sx(subword))
            };
            let handle_nonzero: u32 = if (seed / 8) % 2 == 0 {
                5 + (seed % 5)
            } else {
                0x8000_0000 | (5 + (seed % 5))
            };
            let set_rec = |c: &mut Cpu, p: u32, kw: u32, sw: u32, handle: u32| {
                if p < q_eff {
                    c.bus.write32(ring_at(p), kw);
                }
                if p + 1 < q_eff {
                    c.bus.write32(ring_at(p + 1), handle);
                }
                if p + 4 < q_eff {
                    c.bus.write32(ring_at(p + 4), sw);
                }
            };
            let nz_script = |s: u32| -> u64 {
                match (s / 8) % 3 {
                    0 => 1,
                    1 => 0x1_0000_0000,
                    _ => u64::MAX,
                }
            };
            match case {
                1 => {
                    set_rec(c, 0, keyword, subword, handle_nonzero);
                    put64(c, SCRIPT_FI, 0);
                }
                2 => {
                    set_rec(c, 0, keyword, subword, 0);
                }
                3 => {
                    set_rec(c, 0, keyword, subword, handle_nonzero);
                    put64(c, SCRIPT_FI, nz_script(seed));
                }
                4 => {
                    set_rec(c, 0, keyword, subword, handle_nonzero);
                    put64(c, SCRIPT_FI, nz_script(seed));
                }
                5 => {
                    set_rec(c, 0, keyword.wrapping_add(1), subword, handle_nonzero);
                    set_rec(c, 5, keyword, subword, handle_nonzero);
                    put64(c, SCRIPT_FI, nz_script(seed));
                }
                6 => {
                    set_rec(c, 0, keyword, subword, handle_nonzero);
                    set_rec(c, 5, keyword, subword, 0);
                    put64(c, SCRIPT_FI, 0);
                }
                7 => {
                    set_rec(c, 0, keyword, subword, handle_nonzero);
                    set_rec(c, 5, keyword, subword, handle_nonzero);
                    put64(c, SCRIPT_FI, 0);
                    put64(c, SCRIPT_FI + 8, nz_script(seed));
                }
                _ => {}
            }
            c.g[A1][0] = key64;
            c.g[A2][0] = sub64;
            adopt_vbases(c, seed, &[this + SYS_AUDIO, T_AUDIO]);
        });
    }
}
