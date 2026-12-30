//! `soundsys_34` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-34`): the
//! `SSXAudioSystem` DJ result-chatter picker, the PA line wrappers (`20C3`, `20C7`), the
//! arcade announcer wrappers (`20A9`, `2133`), the DJ chatter dispatcher, the section-speech
//! query and the crowd stream done callback.
//!
//! The audio system object stays in guest RAM at its game address and layout because other
//! areas are still register-level; fields are accessed through named offsets. Calls to every
//! other function stay `gcall`s by address so the call logs match the old bodies' (the
//! same-unit `PlayDJResultChatter`/`PlayDJChatter`/`DJSay*` calls included, as well as the
//! dynamic post hook at `gp + 0x173c` and the jump table at `0x4830d0` of the DJ chatter
//! dispatcher). Floats: the finish-time compare of the arcade wrappers uses `FpuF32` (the
//! PS2 total order); the context float is the `f12 = 0` the old bodies put in via
//! `mtc1`/`mov.s`. Not reproduced on purpose: cycle charges, stack frames and saved
//! registers, event delivery in the loops of `PlayDJChatter`/`PlayDJResultChatter` (native
//! code charges no cycles), stale argument lanes for callees that do not read them, and the
//! out-of-range `0x580c` index in `PlayDJResultChatter` (real values are -1 or 0..2; anything
//! else read the old stack frame beyond the three candidate flags). Kernel services: none
//! (the crowd callback's lock calls are guest calls).

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::guest_call;
use crate::ps2f::FpuF32;
use crate::streamsys::{STATE_UNKNOWN, locked_request_status};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{ai_table_word, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CROWD_PLAY_TRICK: u32 = 0x002a_73a8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem`: speech system at `+0x5560`, the stream system's virtual-base word
/// (`cMusicSys::_vb$10cStreamSys`, `+0x118`, read with `audio_vbase`; its target's own
/// `_vb$12cBankManager` with `vbase`).
const SYS_SPEECH: u32 = 0x5560;
#[cfg(test)]
const SYS_MUSIC_BASE: u32 = SsxAudio::MUSIC_SYS_VBASE;
/// `cSndPlayOpts::_vb$9cSoundSys` at `bank_manager + 0x1d8` (`audio + 0x6e70`,
/// [`SsxAudio::OPTS_VBASE`]): the `cSoundSys` handed to `Audio_Rand`, read with `vbase`.
const MANAGER_OPTS_VBASE: u32 = 0x1d8;
/// Speech post hook function pointer (`SPCH_QueueEvent`).
const GP_SPEECH_POST: u32 = 0x173c;

/// `PlayDJChatter` fields: pending flag (`+0x5790`), busy flag (`+0x6258`), used-line mask
/// (`+0x573c`), queued line index (`+0x5798`), flag at `+0x578c`.
#[cfg(test)]
const DJ_PENDING: u32 = 0x5790;
#[cfg(test)]
const DJ_BUSY: u32 = 0x6258;
#[cfg(test)]
const DJ_LINE_MASK: u32 = 0x573c;
#[cfg(test)]
const DJ_LINE_INDEX: u32 = 0x5798;
#[cfg(test)]
const DJ_FLAG_578C: u32 = 0x578c;

/// `PlayDJResultChatter` fields: pending (`+0x57f8`), candidate-list flag (`+0x57fc`), the
/// three candidate words (`+0x5800`, `+0x5804`, `+0x5808`), last-picked index (`+0x580c`),
/// the track id/context word (`+0x5810`), the location id (`+0x5814`) and the location-enabled
/// flag (`+0x6254`).
#[cfg(test)]
const DJR_PENDING: u32 = 0x57f8;
#[cfg(test)]
const DJR_CANDIDATE_LIST: u32 = 0x57fc;
#[cfg(test)]
const DJR_CAND0: u32 = 0x5800;
#[cfg(test)]
const DJR_CAND1: u32 = 0x5804;
#[cfg(test)]
const DJR_CAND2: u32 = 0x5808;
#[cfg(test)]
const DJR_LAST: u32 = 0x580c;
#[cfg(test)]
const DJR_TRACK_ID: u32 = 0x5810;
#[cfg(test)]
const DJR_LOCATION: u32 = 0x5814;
#[cfg(test)]
const DJR_LOCATION_ON: u32 = 0x6254;

/// The interface's race-active flag (`interface + 0x14`).
const IFACE_RACE_FLAG: u32 = 0x14;
/// The PA line 0x20c7 `newRace` state byte (`lb 0x535c11`) and ranking pair (`0x536730`,
/// `0x536734`).
const RACE_STATE_BYTE: u32 = 0x0053_5c11;
const RANKING_TABLE: u32 = 0x0053_6730;

/// The rider's finish time float (`+0x470`), checked by the arcade wrappers and the section
/// speech flag (`+0x5818`).
#[cfg(test)]
const SECTION_PENDING: u32 = 0x5818;
/// The monitor's stream handle word (`+0x1c`) used by the crowd callback.
const MONITOR_STREAM: u32 = 0x1c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// The tail of `PlayDJChatter` (`0x2a313c`): set bit `s5` of the used-line mask, dispatch the
/// matching `DJSay*` line when `s5 < 8`, then cancel the pending speech instance. The mask is
/// re-read here (the reset/category path may have set bit 3).
fn dj_chatter_tail(c: &mut Cpu, this: u32, s5: i64) -> R<()> {
    let mask = read_audio(c, this, |a| a.used_between_events_picks as u32);
    let bit = 1u32.wrapping_shl((s5 as u32) & 31);
    with_audio(c, this, |a| {
        a.used_between_events_picks = (mask | bit) as i32
    });
    if (s5 as u64) < 8 {
        match s5 as u32 {
            0 => {
                let _ = crate::soundsys_3::call_ssx_audio_system_dj_say_20ca(c, this)?;
            }
            1 => {
                let _ = crate::soundsys_3::call_ssx_audio_system_dj_say_20e9(c, this, u32::MAX)?;
            }
            2 => {
                let _ = crate::soundsys_3::call_dj_say_20c8(c, this)?;
            }
            3 => {
                let _ = crate::soundsys_33::call_ssx_audio_system_dj_say_210b(c, this)?;
            }
            4 => {
                let _ = crate::soundsys_3::call_ssx_audio_system_dj_say_212c(c, this)?;
            }
            5 => {
                let _ = crate::soundsys_3::call_dj_say_20e7(c, this)?;
            }
            6 => {
                let _ = crate::soundsys_3::call_dj_say_20e8(c, this)?;
            }
            _ => {
                let _ = crate::soundsys_3::call_dj_say_20c9(c, this)?;
            }
        }
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    let _ = crate::bankmonitor_9::call_speech_system_cancel_pending_instance(c, speech, 0)?;
    Ok(())
}

/// The random-line pick of `PlayDJChatter` (`0x2a2f34`..`0x2a3084`): count the unused lines
/// (at most 8 or 5 bits), reset the mask and resolve the track category/reward when none is
/// unused, then pick one unused line with `Audio_Rand` and set its bit.
fn dj_chatter_pick(c: &mut Cpu, this: u32, a1: u64) -> R<()> {
    let limit: i64 = if a1 == 0 { 8 } else { 5 };
    let mask = read_audio(c, this, |a| a.used_between_events_picks as u32);
    let mut unused: u32 = 0;
    if limit != 0 {
        let mut idx: u32 = 0;
        loop {
            let bit = (((mask as i32) >> (idx & 31)) ^ 1) & 1;
            idx = idx.wrapping_add(1);
            let more = (idx as i32 as i64) < limit;
            unused = unused.wrapping_add(bit as u32);
            if more {
                continue;
            }
            break;
        }
    }
    let mut s3 = unused;
    if s3 == 0 {
        with_audio(c, this, |a| a.used_between_events_picks = 0_i32);
        s3 = limit as u32;
        let _ = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
        let _be = c.g[V0][0] as u32;
        let _ = ssx3_game_be::library::call_be_library_get_interface(c, 1)?;
        let _iface = c.g[V0][0] as u32;
        let _ = ssx3_game_be::player_queries::call_human_rider(c, 0)?;
        let rider = c.g[V0][0] as u32;
        let _ = ssx3_game_be::player_queries::call_character(c, rider)?;
        let ch = (((c.g[V0][0] as u32 as i32) << 24) >> 24) as u32;
        let _ = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
        let _be2 = c.g[V0][0] as u32;
        let _ = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
        let _iface2 = c.g[V0][0] as u32;
        let _ = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
        let info = c.g[V0][0] as u32;
        let track = rd32(c, info);
        let _ = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, track)?;
        let cat = c.g[V0][0];
        let s4: u32 = if cat == 1 {
            14
        } else if (cat ^ 2) == 0 {
            15
        } else {
            16
        };
        let _ = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
        let _be3 = c.g[V0][0] as u32;
        let _ = ssx3_game_be::library::call_be_library_get_interface(c, 0xd)?;
        let _s1 = c.g[V0][0] as u32;
        let _ =
            ssx3_game_be::beintreward_2::call_be_reward_int_get_event_best_place(c, 0, ch, 4, s4)?;
        let first = c.g[V0][0];
        let first_ok = !first != 0;
        let _ =
            ssx3_game_be::beintreward_2::call_be_reward_int_get_event_best_place(c, 0, ch, 5, s4)?;
        let second = c.g[V0][0];
        let second_ok = !second != 0;
        if first_ok && second_ok {
            let m = read_audio(c, this, |a| a.used_between_events_picks as u32) | 0x8;
            with_audio(c, this, |a| a.used_between_events_picks = m as i32);
        }
    }
    let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let mgr = vbase(c, sys);
    let _rng = vbase(c, mgr.wrapping_add(MANAGER_OPTS_VBASE));
    let _ = crate::bankmonitor::call_audio_rand(c)?;
    let rand = (c.g[V0][0] as u32) & 0x7fff;
    let product = (rand as i32).wrapping_mul(s3 as i32) as u32;
    let q = product / 0x7fff;
    let target = q.wrapping_add(1);
    let mut s5: i64 = 0;
    if (target as i32 as i64) > 0 {
        let mask = read_audio(c, this, |a| a.used_between_events_picks as u32);
        let mut count: u32 = 0;
        let mut idx: u32 = 0;
        loop {
            let bit = (((mask as i32) >> (idx & 31)) ^ 1) & 1;
            count = count.wrapping_add(bit as u32);
            let more = (count as i32 as i64) < (target as i32 as i64);
            if more {
                idx = idx.wrapping_add(1);
                continue;
            }
            break;
        }
        s5 = idx as i32 as i64;
    }
    dj_chatter_tail(c, this, s5)
}

// --- DJ chatter. -------------------------------------------------------------------------------

/// `void SSXAudioSystem_PlayDJChatter(SSXAudioSystem* self, int pickAny)` (0x2a2e50): when no
/// line is pending and speech is idle, mark line 0 pending and play it; otherwise consult
/// `PlayDJResultChatter`, play the queued line (`+0x5798`) or pick an unused line
/// (`Audio_Rand` over the unused bits of `+0x573c`, resetting the mask and resolving the
/// location/category remark when all limited lines were used).
pub fn ssx_audio_system_play_dj_chatter(c: &mut Cpu, this: u32, a1: u64) -> R<()> {
    if read_audio(c, this, |a| a.peak_intro_done as u32) == 0
        && read_audio(c, this, |a| a.bonus_line_queued as u32) == 0
    {
        let mask = read_audio(c, this, |a| a.used_between_events_picks as u32) | 0x80;
        with_audio(c, this, |a| a.peak_intro_done = 1_i32);
        with_audio(c, this, |a| a.queued_between_events_pick = 3_i32);
        with_audio(c, this, |a| a.used_between_events_picks = mask as i32);
        with_audio(c, this, |a| a.first_time_on_peak = 0_i32);
        return dj_chatter_tail(c, this, 0);
    }
    let _ = call_ssx_audio_system_play_dj_result_chatter(c, this)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let v1 = read_audio(c, this, |a| a.queued_between_events_pick as i64 as u64);
    if v1 == u64::MAX {
        return dj_chatter_pick(c, this, a1);
    }
    if read_audio(c, this, |a| a.bonus_line_queued as u32) != 0 {
        return dj_chatter_pick(c, this, a1);
    }
    let s5 = v1 as i64;
    with_audio(c, this, |a| a.queued_between_events_pick = u32::MAX as i32);
    dj_chatter_tail(c, this, s5)
}

/// `int SSXAudioSystem_PlayDJResultChatter(SSXAudioSystem* self)` (0x2a4770): returns 0 when
/// no result chatter is pending, or when a no-candidate remark is suppressed; otherwise picks
/// among the selected result remarks (`+0x5800`, `+0x5804`, `+0x5808` against the track group
/// limit 24/27) or the location remark, plays it and stores the chosen index at `+0x580c`.
pub fn ssx_audio_system_play_dj_result_chatter(c: &mut Cpu, this: u32) -> R<u32> {
    if read_audio(c, this, |a| a.event_result_pending as u32) == 0 {
        return Ok(0);
    }
    with_audio(c, this, |a| a.event_result_pending = 0_i32);
    let mut flags = [0u32; 3];
    let mut selected: i64 = 0;
    if read_audio(c, this, |a| a.event_finished as u32) != 0 {
        let v04 = if read_audio(c, this, |a| a.event_result_place as i64 as u64) != 0 {
            read_audio(c, this, |a| a.event_result_frags as i64 as u64) as i64
        } else {
            selected = 1;
            flags[0] = 1;
            read_audio(c, this, |a| a.event_result_frags as i64 as u64) as i64
        };
        if !(v04 < 5) {
            selected = ((selected as u32).wrapping_add(1)) as i32 as i64;
            flags[1] = 1;
        }
        let id = read_audio(c, this, |a| a.event_result_location as u32);
        let _ = crate::bankmanager_2::call_ssx_audio_system_is_track_id_group0(c, id)?;
        let cutoff: u32 = if c.g[V0][0] != 0 {
            0x1b
        } else {
            let _ = crate::bankmanager_2::call_ssx_audio_system_is_track_id_group1(c, id)?;
            if c.g[V0][0] != 0 {
                0x1b
            } else {
                let _ = crate::bankmanager_2::call_ssx_audio_system_is_track_id_group3(c, id)?;
                if c.g[V0][0] != 0 { 0x1b } else { 0x18 }
            }
        };
        let w08 = read_audio(c, this, |a| a.event_result_uber_tricks as i64 as u64) as i64;
        if !(w08 < cutoff as i64) {
            selected = ((selected as u32).wrapping_add(1)) as i32 as i64;
            flags[2] = 1;
        }
    }
    with_audio(c, this, |a| a.event_finished = 0_i32);
    if selected == 0 {
        if read_audio(c, this, |a| a.in_transport as u32) == 0 {
            return Ok(0);
        }
        if read_audio(c, this, |a| a.last_transport_track as i64 as u64) == 0x17 {
            return Ok(0);
        }
        let id = read_audio(c, this, |a| a.last_transport_track as u32);
        let _ = crate::soundsys_4::call_ssx_audio_system_is_track_id_group5(c, id)?;
        if c.g[V0][0] != 0 {
            let _ = call_ssx_audio_system_play_dj_chatter(c, this, 0)?;
            return Ok(1);
        }
        let _ = crate::bankmanager_2::call_ssx_audio_system_is_track_id_group4(c, id)?;
        if c.g[V0][0] != 0 {
            let _ = crate::soundsys_3::call_ssx_audio_system_dj_say_20e9(c, this, id)?;
            return Ok(1);
        }
        let _ = crate::soundsys_3::call_ssx_audio_system_dj_say_20cc(c, this, id)?;
        return Ok(1);
    }
    if selected >= 2 {
        let last = read_audio(c, this, |a| a.last_event_result_line as i64 as u64);
        if last != u64::MAX {
            let slot = last as u32;
            if (slot as usize) < 3 && flags[slot as usize] != 0 {
                flags[slot as usize] = 0;
                selected = ((selected as u32).wrapping_sub(1)) as i32 as i64;
            }
        }
    }
    let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let mgr = vbase(c, sys);
    let _rng = vbase(c, mgr.wrapping_add(MANAGER_OPTS_VBASE));
    let _ = crate::bankmonitor::call_audio_rand(c)?;
    let rand = (c.g[V0][0] as u32) & 0x7fff;
    let product = (rand as i32).wrapping_mul(selected as i32) as u32;
    let q = product / 0x7fff;
    let target = q.wrapping_add(1);
    let mut s1: u32 = u32::MAX;
    if (target as i32 as i64) > 0 {
        let mut remaining = target as i32 as i64;
        let mut i: u32 = 0;
        loop {
            if flags.get(i as usize).copied().unwrap_or(0) != 0 {
                remaining = ((remaining as u32).wrapping_sub(1)) as i32 as i64;
            }
            let more = remaining > 0;
            s1 = s1.wrapping_add(1);
            if more {
                i += 1;
                continue;
            }
            break;
        }
    }
    match s1 {
        0 => {
            let _ = crate::soundsys_3::call_ssx_audio_system_dj_say_2102(c, this)?;
        }
        1 => {
            let id = read_audio(c, this, |a| a.event_result_location as u32);
            let _ = crate::soundsys_4::call_ssx_audio_system_dj_say212e(c, this, id)?;
        }
        2 => {
            let id = read_audio(c, this, |a| a.event_result_location as u32);
            let _ = crate::soundsys_4::call_ssx_audio_system_dj_say212f(c, this, id)?;
        }
        _ => {}
    }
    with_audio(c, this, |a| a.last_event_result_line = s1 as i32);
    Ok(1)
}

// --- PA lines. ---------------------------------------------------------------------------------

/// `void SSXAudioSystem_PASay20C3(SSXAudioSystem* self)` (0x2a3400): when PA speech is on and
/// not in replay, set the 20C3 event context and post it with the language mask and the
/// speech-context mask (`argc = 2`).
pub fn ssx_audio_system_pa_say_20c3(c: &mut Cpu, this: u32) -> R<()> {
    let _ = crate::soundsys_2::call_audio_is_pa_speech_on(c, this)?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = crate::audio_update::call_is_replay_playing(c)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    let _ = crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20c3, 0, 0xb, 0, 0, c.f[12],
    )?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let language = c.g[V0][0] as u32;
    let _ = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
    let _be = c.g[V0][0] as u32;
    let _ = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let _iface = c.g[V0][0] as u32;
    let _ = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let info = c.g[V0][0] as u32;
    let track = rd32(c, info);
    let _ = crate::soundsys_25::call_ssx_audio_system_get_speech_context_mask(c, track, u32::MAX)?;
    let mask = c.g[V0][0] as u32;
    let _ = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20c3)?;
    let id = c.g[V0][0] as u32;
    let hook = rd32(c, gp(c, GP_SPEECH_POST));
    let _ = gcall(c, hook, [id, 2, language, mask])?;
    Ok(())
}

/// `void SSXAudioSystem_PASay20C7(SSXAudioSystem* self)` (0x2a3860): when PA speech is on and
/// not in replay, set the 20C7 event context, resolve the voice index from the race state /
/// ranking table (or 8 when the race is not active), and post the line (`argc = 3`, voice
/// index in `t0`).
pub fn ssx_audio_system_pa_say_20c7(c: &mut Cpu, this: u32) -> R<()> {
    let _ = crate::soundsys_2::call_audio_is_pa_speech_on(c, this)?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = crate::audio_update::call_is_replay_playing(c)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let mut s0: u32 = 0;
    let _ = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _be = c.g[V0][0] as u32;
    let _ = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    if c.lb(RACE_STATE_BYTE) == 2 {
        let a1 = c.lw(RANKING_TABLE) as i64;
        let v0 = c.lw(RANKING_TABLE.wrapping_add(4)) as i64;
        s0 = (v0 < a1) as u32;
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    let _ = crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20c7, 0, 0xb, 0, 0, c.f[12],
    )?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let offset = s0 << 2;
    let _ = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let language = c.g[V0][0] as u32;
    let _ = crate::audio_update::call_get_race_man(c)?;
    let race = c.g[V0][0] as u32;
    let rider = ai_table_word(c, race, s0);
    let _ = crate::soundsys_15::call_ssx_audio_system_get_rider_voice_mask(c, this, rider)?;
    let voice_mask = c.g[V0][0] as u32;
    let _ = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _be2 = c.g[V0][0] as u32;
    let _ = ssx3_game_be::library::call_be_library_get_interface(c, 0xd)?;
    let iface = c.g[V0][0] as u32;
    let use_ranking =
        c.lb(RACE_STATE_BYTE) == 2 || rd32(c, iface.wrapping_add(IFACE_RACE_FLAG)) != 0;
    let voice: u32 = if !use_ranking {
        8
    } else {
        let v = c.lw(RANKING_TABLE.wrapping_add(offset));
        if v == 0 {
            1
        } else if v == 1 {
            2
        } else if v == 2 {
            4
        } else {
            0
        }
    };
    let _ = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20c7)?;
    let id = c.g[V0][0] as u32;
    let hook = rd32(c, gp(c, GP_SPEECH_POST));
    let _ = gcall(c, hook, [id, 3, language, voice_mask, voice])?;
    Ok(())
}

// --- Arcade lines. -----------------------------------------------------------------------------

/// `void SSXAudioSystem_ArcadeSay20A9(SSXAudioSystem* self, Rider* rider, int n)`
/// (0x2a3ce8): the arcade announcer's checkpoint/uber line. Plays only while arcade speech is
/// on, the rider is non-null and unfinished (`mFinishTime < 0`), the rider is the focus rider
/// or `n == 1`, replay is off and `n != 0`.
pub fn ssx_audio_system_arcade_say_20a9(c: &mut Cpu, this: u32, rider: u64, n: u64) -> R<()> {
    let _ = crate::soundsys_2::call_audio_is_arcade_speech_on(c, this)?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    if rider == 0 {
        return Ok(());
    }
    let finish = FpuF32::from_f32(read_rider(c, rider as u32, |x| x.finish_time));
    if FpuF32::ZERO.le(finish) {
        return Ok(());
    }
    if n != 1 {
        let _ = crate::audio_update::call_find_rider(c, u32::MAX)?;
        if rider != c.g[V0][0] {
            return Ok(());
        }
    }
    let _ = crate::audio_update::call_is_replay_playing(c)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    if n == 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    let _ = crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20a9, 0, 0xc, 0, 0, c.f[12],
    )?;
    if c.g[V0][0] != 0 {
        let _ = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20a9)?;
        let id = c.g[V0][0] as u32;
        let hook = rd32(c, gp(c, GP_SPEECH_POST));
        let _ = gcall(c, hook, [id, 1, n as u32])?;
    }
    Ok(())
}

/// `void SSXAudioSystem_ArcadeSay2133(SSXAudioSystem* self, Obj* obj, int event)`
/// (0x2a3de0): the arcade line for event 0x2133; the same gates as `ArcadeSay20A9` without
/// the focus-rider test.
pub fn ssx_audio_system_arcade_say_2133(c: &mut Cpu, this: u32, obj: u64, ev: u32) -> R<()> {
    let _ = crate::soundsys_2::call_audio_is_arcade_speech_on(c, this)?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    if obj == 0 {
        return Ok(());
    }
    let finish = FpuF32::from_f32(read_rider(c, obj as u32, |x| x.finish_time));
    if FpuF32::ZERO.le(finish) {
        return Ok(());
    }
    let _ = crate::audio_update::call_is_replay_playing(c)?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    let _ = crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x2133, 0, 0xc, 0, 0, c.f[12],
    )?;
    if c.g[V0][0] != 0 {
        let _ = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x2133)?;
        let id = c.g[V0][0] as u32;
        let hook = rd32(c, gp(c, GP_SPEECH_POST));
        let _ = gcall(c, hook, [id, 1, ev])?;
    }
    Ok(())
}

// --- Section speech query. ---------------------------------------------------------------------

/// `bool SSXAudioSystem_IsSectionSpeechPending(SSXAudioSystem* self)` (0x2a4a38): true when
/// the section-speech flag (`+0x5818`) is set and `IsCharacterSpeaking(self, 10)` returns a
/// positive 64-bit value.
pub fn ssx_audio_system_is_section_speech_pending(c: &mut Cpu, this: u32) -> R<u32> {
    if read_audio(c, this, |a| a.scripted_dj_line as u32) == 0 {
        return Ok(0);
    }
    let _ = crate::soundsys_14::call_ssx_audio_system_is_character_speaking(c, this, 0xa)?;
    Ok((0u64 < c.g[V0][0]) as u32)
}

// --- Crowd stream done callback. ---------------------------------------------------------------

/// `bool SSXAudioSystem_CrowdStreamDoneCallback(CrowdAudio* self, Monitor* m)` (0x2a3aa0): play
/// the crowd's first trick sample once the driver no longer knows the monitor's stream request;
/// false while the request lives, and for a request without a stream.
///
/// `this` is a whole register because `CrowdAudio_PlayTrick` gets it unchanged.
pub fn ssx_audio_system_crowd_stream_done_callback(
    c: &mut Cpu,
    this: u64,
    monitor: u32,
) -> R<bool> {
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    // `monitor` is a timer record inside the audio system, read through a peek.
    let handle_at = monitor.wrapping_add(MONITOR_STREAM);
    let handle = c.peek_at(&[handle_at], |c| rd32(c, handle_at));
    let request = locked_request_status(c, handle)?;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    if (request.code as i32) < 0 || request.state != STATE_UNKNOWN {
        return Ok(false);
    }
    // What the game has in `v0` when it calls.
    c.g[V0][0] = 0;
    guest_call::call_words(c, CROWD_PLAY_TRICK, &[this, 0, 0])?;
    Ok(true)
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

fn a_ssx_audio_system_play_dj_chatter(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_dj_chatter)
}

fn e_ssx_audio_system_play_dj_chatter(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_play_dj_chatter(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_play_dj_result_chatter(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_dj_result_chatter)
}

fn e_ssx_audio_system_play_dj_result_chatter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_play_dj_result_chatter(
        c,
        a.w(0),
    )?))
}

fn a_ssx_audio_system_pa_say_20c3(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_pa_say_20c3)
}

fn e_ssx_audio_system_pa_say_20c3(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_pa_say_20c3(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_pa_say_20c7(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_pa_say_20c7)
}

fn e_ssx_audio_system_pa_say_20c7(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_pa_say_20c7(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_arcade_say_20a9(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_arcade_say_20a9)
}

fn e_ssx_audio_system_arcade_say_20a9(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_arcade_say_20a9(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_arcade_say_2133(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_arcade_say_2133)
}

fn e_ssx_audio_system_arcade_say_2133(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_arcade_say_2133(c, a.w(0), a.d(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_is_section_speech_pending(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_section_speech_pending)
}

fn e_ssx_audio_system_is_section_speech_pending(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_section_speech_pending(
        c,
        a.w(0),
    )?))
}

fn a_ssx_audio_system_crowd_stream_done_callback(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_crowd_stream_done_callback)
}

fn e_ssx_audio_system_crowd_stream_done_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        ssx_audio_system_crowd_stream_done_callback(c, a.d(0), a.w(1)).map(u32::from)?,
    ))
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_PlayDJChatter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_play_dj_chatter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2e50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_play_dj_chatter)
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
        let r = ssx_audio_system_play_dj_chatter(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_PlayDJResultChatter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_play_dj_result_chatter(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4770;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_play_dj_result_chatter)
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
        let r = ssx_audio_system_play_dj_result_chatter(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsSectionSpeechPending called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_section_speech_pending(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4a38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_section_speech_pending)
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
        let r = ssx_audio_system_is_section_speech_pending(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_PASay20C3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_pa_say_20c3(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a3400;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_pa_say_20c3)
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
        let r = ssx_audio_system_pa_say_20c3(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ArcadeSay2133 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_arcade_say_2133(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a3de0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_arcade_say_2133)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = ssx_audio_system_arcade_say_2133(c, x0, ssx3_ee_rt::cpu::sx(x1), x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_2e50,
        a_ssx_audio_system_play_dj_chatter,
        "SSXAudioSystem_PlayDJChatter",
    ),
    (
        0x002a_3400,
        a_ssx_audio_system_pa_say_20c3,
        "SSXAudioSystem_PASay20C3",
    ),
    (
        0x002a_3860,
        a_ssx_audio_system_pa_say_20c7,
        "SSXAudioSystem_PASay20C7",
    ),
    (
        0x002a_3ce8,
        a_ssx_audio_system_arcade_say_20a9,
        "SSXAudioSystem_ArcadeSay20A9",
    ),
    (
        0x002a_3de0,
        a_ssx_audio_system_arcade_say_2133,
        "SSXAudioSystem_ArcadeSay2133",
    ),
    (
        0x002a_4770,
        a_ssx_audio_system_play_dj_result_chatter,
        "SSXAudioSystem_PlayDJResultChatter",
    ),
    (
        0x002a_4a38,
        a_ssx_audio_system_is_section_speech_pending,
        "SSXAudioSystem_IsSectionSpeechPending",
    ),
    (
        0x002a_3aa0,
        a_ssx_audio_system_crowd_stream_done_callback,
        "SSXAudioSystem_CrowdStreamDoneCallback",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const RIDER_FINISH_TIME: u32 = 0x470;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::driver_fakes::{self, LOCK, OBJECT, REQUEST_SHAPES, Row, UNLOCK};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// Adopt the three virtual-base words of the `Audio_Rand` chain (`THIS+0x118`, `SYS`,
    /// `MGR+0x1d8`; their blocks made stale) on about half the seeds, after every raw write.
    fn adopt_vbases(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in [THIS + SYS_MUSIC_BASE, SYS, MGR + MANAGER_OPTS_VBASE] {
                crate::difftest::adopt_stale::<VbPtr>(c, at);
            }
        }
    }

    const RACE_MAN_RIDERS: u32 = 0x28;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv`, `soundsys_34`).
    const GATE: u32 = DATA + 0x24f0;
    const MAGIC: u32 = 0x5e20_0040;

    // Scripted answers: DATA + 0x10000 .. 0x10090.
    const CFG: u32 = DATA + 0x10000;
    const CFG_PA_ON: u32 = 0x00;
    const CFG_ARCADE_ON: u32 = 0x04;
    const CFG_REPLAY: u32 = 0x08;
    const CFG_SET_CTX: u32 = 0x0c;
    const CFG_LANGUAGE: u32 = 0x10;
    const CFG_BE: u32 = 0x14;
    const CFG_IFACE: u32 = 0x18;
    const CFG_TRACK: u32 = 0x1c;
    const CFG_CATEGORY: u32 = 0x20;
    const CFG_CTX_MASK: u32 = 0x24;
    const CFG_MAKE_ID: u32 = 0x28;
    const CFG_QUEUE: u32 = 0x2c;
    const CFG_RIDER: u32 = 0x30;
    const CFG_CHAR: u32 = 0x34;
    const CFG_BEST4_LO: u32 = 0x38;
    const CFG_BEST5_LO: u32 = 0x40;
    const CFG_RAND: u32 = 0x48;
    const CFG_PDJ: u32 = 0x4c;
    const CFG_G0: u32 = 0x50;
    const CFG_G1: u32 = 0x54;
    const CFG_G3: u32 = 0x58;
    const CFG_G4: u32 = 0x5c;
    const CFG_G5: u32 = 0x60;
    const CFG_CHAR_SPK_LO: u32 = 0x64;
    const CFG_FOCUS_LO: u32 = 0x6c;
    const CFG_RESULT_LO: u32 = 0x7c;
    const CFG_BE2: u32 = 0x84;
    const CFG_RACE_MAN: u32 = 0x88;
    const CFG_VOICE: u32 = 0x8c;

    // Result and argument journals: DATA + 0x10100 .. 0x10200.
    const RESULT: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10200;
    const J_SET_T0: u32 = JOURNAL;
    const J_SET_T1: u32 = JOURNAL + 8;
    const J_SET_T2: u32 = JOURNAL + 0x10;
    const J_BEST_T0: u32 = JOURNAL + 0x18;
    const J_Q_T0: u32 = JOURNAL + 0x20;

    // Fixture objects: DATA + 0x20000 .. 0x30000.
    const THIS: u32 = DATA + 0x20000;
    const SYS: u32 = DATA + 0x27000;
    const MGR: u32 = DATA + 0x27100;
    const BE: u32 = DATA + 0x28000;
    const IFACE: u32 = DATA + 0x28100;
    const BE2: u32 = DATA + 0x28200;
    const TRACK_INFO: u32 = DATA + 0x28400;
    const RACE_MAN: u32 = DATA + 0x28500;
    const RIDER: u32 = DATA + 0x28600;
    const OBJ: u32 = DATA + 0x28700;

    /// `SPCH_QueueEvent` (0x003d76f0), the real post-hook target installed at `gp + 0x173c`.
    const POST_HOOK: u32 = 0x003d_76f0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write32(a, v as u32);
        c.bus.write32(a.wrapping_add(4), (v >> 32) as u32);
    }

    fn cfg(c: &mut Cpu, off: u32, v: u32) {
        c.bus.write32(CFG + off, v);
    }

    fn read64(c: &mut Cpu, a: u32) -> u64 {
        let lo = c.bus.read32(a) as u64;
        let hi = c.bus.read32(a.wrapping_add(4)) as u64;
        lo | (hi << 32)
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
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
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_pa_on s08 OVERRIDE_0029F128 f_0029f128__generated |c| {
            let v = c.bus.read32(CFG + CFG_PA_ON);
            answer(c, v)
        };
        fake_arcade_on s08 OVERRIDE_0029F160 f_0029f160__generated |c| {
            let v = c.bus.read32(CFG + CFG_ARCADE_ON);
            answer(c, v)
        };
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG + CFG_REPLAY);
            answer(c, v)
        };
        fake_set_event_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            c.bus.write64(J_SET_T0, c.g[T0][0]);
            c.bus.write64(J_SET_T1, c.g[T1][0]);
            c.bus.write64(J_SET_T2, c.g[T2][0]);
            let v = c.bus.read32(CFG + CFG_SET_CTX);
            answer(c, v)
        };
        fake_get_language_mask s08 OVERRIDE_0029F198 f_0029f198__generated |c| {
            let v = c.bus.read32(CFG + CFG_LANGUAGE);
            answer(c, v)
        };
        fake_get_be_library s07 OVERRIDE_0028B1E8 f_0028b1e8__generated |c| {
            let v = c.bus.read32(CFG + CFG_BE2);
            answer(c, v)
        };
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read32(CFG + CFG_BE);
            answer(c, v)
        };
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let v = c.bus.read32(CFG + CFG_IFACE);
            answer(c, v)
        };
        fake_track_info s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            let v = c.bus.read32(CFG + CFG_TRACK);
            answer(c, v)
        };
        fake_get_human_rider s01 OVERRIDE_00146E98 f_00146e98__generated |c| {
            let v = c.bus.read32(CFG + CFG_RIDER);
            answer(c, v)
        };
        fake_get_character s01 OVERRIDE_00147398 f_00147398__generated |c| {
            let v = c.bus.read32(CFG + CFG_CHAR);
            answer(c, v)
        };
        fake_track_to_category s08 OVERRIDE_002A1E20 f_002a1e20__generated |c| {
            let v = c.bus.read32(CFG + CFG_CATEGORY);
            answer(c, v)
        };
        fake_get_race_man s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            let v = c.bus.read32(CFG + CFG_RACE_MAN);
            answer(c, v)
        };
        fake_rider_voice s08 OVERRIDE_002A1D48 f_002a1d48__generated |c| {
            let v = c.bus.read32(CFG + CFG_VOICE);
            answer(c, v)
        };
        fake_context_mask s08 OVERRIDE_002A1BD8 f_002a1bd8__generated |c| {
            let v = c.bus.read32(CFG + CFG_CTX_MASK);
            answer(c, v)
        };
        fake_best_place s01 OVERRIDE_00158910 f_00158910__generated |c| {
            c.bus.write64(J_BEST_T0, c.g[T0][0]);
            let a3 = c.g[A3][0] as u32;
            let off = if a3 == 4 { CFG_BEST4_LO } else { CFG_BEST5_LO };
            let v = read64(c, CFG + off);
            answer64(c, v)
        };
        fake_audio_rand s08 OVERRIDE_002ADF60 f_002adf60__generated |c| {
            let v = c.bus.read32(CFG + CFG_RAND);
            answer(c, v)
        };
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            let v = c.bus.read32(CFG + CFG_MAKE_ID);
            answer(c, v)
        };
        fake_queue_event s14 OVERRIDE_003D76F0 f_003d76f0__generated |c| {
            let argc = c.g[A1][0];
            let t0 = if argc >= 3 { c.g[T0][0] } else { 0 };
            c.bus.write64(J_Q_T0, t0);
            let v = c.bus.read32(CFG + CFG_QUEUE);
            answer(c, v)
        };
        fake_is_character_speaking s08 OVERRIDE_002A10C0 f_002a10c0__generated |c| {
            let v = read64(c, CFG + CFG_CHAR_SPK_LO);
            answer64(c, v)
        };
        fake_focus_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = read64(c, CFG + CFG_FOCUS_LO);
            answer64(c, v)
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| {
            answer(c, 0)
        };
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| {
            answer(c, 0)
        };
        fake_play_dj_result s08 OVERRIDE_002A4770 f_002a4770__generated |c| {
            let v = read64(c, CFG + CFG_RESULT_LO);
            answer64(c, v)
        };
        fake_play_dj_chatter s08 OVERRIDE_002A2E50 f_002a2e50__generated |c| {
            let v = c.bus.read32(CFG + CFG_PDJ);
            answer(c, v)
        };
        fake_group0 s08 OVERRIDE_002A40E0 f_002a40e0__generated |c| {
            let v = c.bus.read32(CFG + CFG_G0);
            answer(c, v)
        };
        fake_group1 s08 OVERRIDE_002A4158 f_002a4158__generated |c| {
            let v = c.bus.read32(CFG + CFG_G1);
            answer(c, v)
        };
        fake_group3 s08 OVERRIDE_002A4238 f_002a4238__generated |c| {
            let v = c.bus.read32(CFG + CFG_G3);
            answer(c, v)
        };
        fake_group4 s08 OVERRIDE_002A4030 f_002a4030__generated |c| {
            let v = c.bus.read32(CFG + CFG_G4);
            answer(c, v)
        };
        fake_group5 s08 OVERRIDE_002A3FD8 f_002a3fd8__generated |c| {
            let v = c.bus.read32(CFG + CFG_G5);
            answer(c, v)
        };
        fake_dj_20ca s08 OVERRIDE_002A2188 f_002a2188__generated |c| {
            answer(c, 0)
        };
        fake_dj_20e9 s08 OVERRIDE_002A23D0 f_002a23d0__generated |c| {
            answer(c, 0)
        };
        fake_dj_20c8 s08 OVERRIDE_002A2018 f_002a2018__generated |c| {
            answer(c, 0)
        };
        fake_dj_210b s08 OVERRIDE_002A2A10 f_002a2a10__generated |c| {
            answer(c, 0)
        };
        fake_dj_212c s08 OVERRIDE_002A2B88 f_002a2b88__generated |c| {
            answer(c, 0)
        };
        fake_dj_20e7 s08 OVERRIDE_002A2260 f_002a2260__generated |c| {
            answer(c, 0)
        };
        fake_dj_20e8 s08 OVERRIDE_002A2318 f_002a2318__generated |c| {
            answer(c, 0)
        };
        fake_dj_20c9 s08 OVERRIDE_002A20D0 f_002a20d0__generated |c| {
            answer(c, 0)
        };
        fake_dj_2102 s08 OVERRIDE_002A2938 f_002a2938__generated |c| {
            answer(c, 0)
        };
        fake_dj_212e s08 OVERRIDE_002A2CF0 f_002a2cf0__generated |c| {
            answer(c, 0)
        };
        fake_dj_212f s08 OVERRIDE_002A2DA0 f_002a2da0__generated |c| {
            answer(c, 0)
        };
        fake_dj_20cc s08 OVERRIDE_002A24B0 f_002a24b0__generated |c| {
            answer(c, 0)
        };
        fake_cancel_pending s08 OVERRIDE_002B1758 f_002b1758__generated |c| {
            answer(c, 0)
        };
    }

    /// A scrambled machine at `entry`, fakes armed, and the script/journal words cleared.
    fn base_fixture(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        for i in 0..0x90u32 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x40u32 / 4 {
            c.bus.write32(RESULT + 4 * i, 0);
        }
        put32(c, GAME_GP + GP_SPEECH_POST, POST_HOOK);
        put32(c, TRACK_INFO, 1);
        cfg(c, CFG_BE, BE);
        cfg(c, CFG_BE2, BE2);
        cfg(c, CFG_IFACE, IFACE);
        cfg(c, CFG_TRACK, TRACK_INFO);
        cfg(c, CFG_RACE_MAN, RACE_MAN);
        let _ = r.next_u32();
        r
    }

    const DJ_LINE_TABLE: u32 = 0x0048_30d0;

    fn write_table(c: &mut Cpu) {
        const TABLE: [u32; 8] = [
            0x002a_30bc,
            0x002a_30cc,
            0x002a_30e0,
            0x002a_30f0,
            0x002a_3100,
            0x002a_3110,
            0x002a_3120,
            0x002a_3130,
        ];
        for (i, w) in TABLE.iter().enumerate() {
            c.bus.write32(DJ_LINE_TABLE.wrapping_add(4 * i as u32), *w);
        }
    }

    // --- SSXAudioSystem_IsSectionSpeechPending (0x2a4a38). --------------------------------------
    // Branches: flag zero (no call, 0), flag set with a zero / nonzero / sign-only / high-only
    // 64-bit IsCharacterSpeaking answer.

    fn new_is_section(c: &mut Cpu) {
        a_ssx_audio_system_is_section_speech_pending(c);
        c.bus.write32(RESULT, c.g[V0][0] as u32);
    }

    #[test]
    fn ssx_audio_system_is_section_speech_pending_boundary() {
        fakes::boundary(new_is_section, 80, &|c, seed| {
            let mut r = base_fixture(c, seed, 0x2a4a38, 0x002a_4a38);
            put32(
                c,
                THIS + SECTION_PENDING,
                if seed % 5 == 0 { 0 } else { 1 + seed % 3 },
            );
            let v: u64 = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x0000_0001_0000_0000,
                4 => 0x8000_0000_0000_0000,
                _ => {
                    let lo = r.next_u32() as u64;
                    let hi = r.next_u32() as u64;
                    lo | (hi << 32)
                }
            };
            put64(c, CFG + CFG_CHAR_SPK_LO, v);
            c.g[A0][0] = sx(THIS);
        });
    }

    // --- SSXAudioSystem_PASay20C3 (0x2a3400). --------------------------------------------------
    // Branches: PA speech off, replay playing, event context rejected, accepted (language, BE,
    // interface, track info, context mask, MakeId, two-argument post hook with f12 = 0).

    #[test]
    fn ssx_audio_system_pa_say_20c3_boundary() {
        fakes::boundary(a_ssx_audio_system_pa_say_20c3, 100, &|c, seed| {
            let mut r = base_fixture(c, seed, 0x2a3400, 0x002a_3400);
            let mode = seed % 6;
            cfg(c, CFG_PA_ON, (mode != 0) as u32);
            cfg(c, CFG_REPLAY, (mode == 1) as u32);
            cfg(c, CFG_SET_CTX, (mode != 2) as u32);
            cfg(c, CFG_LANGUAGE, r.next_u32() | 1);
            cfg(c, CFG_CTX_MASK, r.next_u32() | 1);
            cfg(c, CFG_MAKE_ID, r.next_u32() | 1);
            cfg(c, CFG_QUEUE, r.next_u32());
            put32(c, TRACK_INFO, r.next_u32() | 1);
            c.g[A0][0] = sx(THIS);
        });
    }

    // --- SSXAudioSystem_PASay20C7 (0x2a3860). --------------------------------------------------
    // Branches: PA speech off, replay playing, context rejected, race-state byte 2 with both
    // signed ranking comparisons (S0 = 0/1), race flag at interface+0x14 zero/nonzero, ranking
    // words 0/1/2/other (voice index 1/2/4/0) and the non-racing voice index 8.

    #[test]
    fn ssx_audio_system_pa_say_20c7_boundary() {
        fakes::boundary(a_ssx_audio_system_pa_say_20c7, 120, &|c, seed| {
            let mut r = base_fixture(c, seed, 0x2a3860, 0x002a_3860);
            let mode = seed % 6;
            cfg(c, CFG_PA_ON, (mode != 0) as u32);
            cfg(c, CFG_REPLAY, (mode == 1) as u32);
            cfg(c, CFG_SET_CTX, (mode != 2) as u32);
            cfg(c, CFG_LANGUAGE, r.next_u32() | 1);
            cfg(c, CFG_VOICE, r.next_u32() | 1);
            cfg(c, CFG_MAKE_ID, r.next_u32() | 1);
            cfg(c, CFG_QUEUE, r.next_u32());
            let race_byte: u8 = if seed % 4 == 0 {
                2
            } else {
                [0u8, 1, 3, 0xff][(seed / 4 % 4) as usize]
            };
            c.bus.write8(RACE_STATE_BYTE, race_byte);
            let words = [0i32, 1, 2, 3, -1, 0x20];
            let w0 = words[(seed / 3 % 6) as usize];
            let w4 = words[(seed / 5 % 6) as usize];
            c.bus.write32(RANKING_TABLE, w0 as u32);
            c.bus.write32(RANKING_TABLE.wrapping_add(4), w4 as u32);
            put32(c, RACE_MAN + RACE_MAN_RIDERS, r.next_u32() | 1);
            put32(c, RACE_MAN + RACE_MAN_RIDERS + 4, r.next_u32() | 1);
            put32(
                c,
                IFACE + IFACE_RACE_FLAG,
                if seed % 3 == 0 { 0 } else { 1 + seed % 2 },
            );
            c.g[A0][0] = sx(THIS);
        });
    }

    // --- SSXAudioSystem_ArcadeSay20A9 (0x2a3ce8). ----------------------------------------------
    // Branches: arcade speech off, null rider, finished rider (positive/zero/NaN finish time)
    // and unfinished rider (negative), focus rider equal/mismatch (including high-word-only
    // differences), n == 1 bypassing the focus query, replay on, n == 0, context rejected,
    // accepted post hook (argc 1, f12 = 0, n in a2 checked as full 64-bit).

    #[test]
    fn ssx_audio_system_arcade_say_20a9_boundary() {
        fakes::boundary(a_ssx_audio_system_arcade_say_20a9, 140, &|c, seed| {
            let mut r = base_fixture(c, seed, 0x2a3ce8, 0x002a_3ce8);
            let mode = seed % 6;
            cfg(c, CFG_ARCADE_ON, (mode != 0) as u32);
            cfg(c, CFG_REPLAY, (mode == 1) as u32);
            cfg(c, CFG_SET_CTX, (mode != 2) as u32);
            cfg(c, CFG_MAKE_ID, r.next_u32());
            cfg(c, CFG_QUEUE, r.next_u32());
            let rider: u64 = match seed % 7 {
                0 => 0,
                1 => RIDER as u64,
                2 => (RIDER as u64) | (1u64 << 32),
                3 => (RIDER as u64) | (0x8000_0000u64 << 32),
                4 => (RIDER as u64) | (1u64 << 32),
                _ => {
                    let hi = (r.next_u32() & 3) as u64;
                    (RIDER as u64) | (hi << 32)
                }
            };
            let finish = [
                0x3f80_0000u32,
                0xbf80_0000,
                0x7fc0_0000,
                0xffc0_0000,
                0x8000_0000,
            ][(seed / 7 % 5) as usize];
            put32(c, RIDER + RIDER_FINISH_TIME, finish);
            let n: u64 = match (seed / 5) % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0x0000_0001_0000_0001,
                4 => 0xffff_ffff_ffff_ffff,
                _ => (r.next_u32() & 3) as u64,
            };
            let focus: u64 = if n == 0 {
                rider
            } else {
                match seed % 4 {
                    0 => rider,
                    1 => (rider as u32) as u64,
                    2 => rider ^ (1u64 << 33),
                    _ => r.next_u32() as u64,
                }
            };
            put64(c, CFG + CFG_FOCUS_LO, focus);
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = rider;
            c.g[A2][0] = n;
        });
    }

    // --- SSXAudioSystem_ArcadeSay2133 (0x2a3de0). ----------------------------------------------
    // Branches: arcade speech off, null object, finished/unfinished, replay on, context
    // rejected, accepted post hook (argc 1, event 0x2133, f12 = 0).

    #[test]
    fn ssx_audio_system_arcade_say_2133_boundary() {
        fakes::boundary(a_ssx_audio_system_arcade_say_2133, 120, &|c, seed| {
            let mut r = base_fixture(c, seed, 0x2a3de0, 0x002a_3de0);
            let mode = seed % 6;
            cfg(c, CFG_ARCADE_ON, (mode != 0) as u32);
            cfg(c, CFG_REPLAY, (mode == 1) as u32);
            cfg(c, CFG_SET_CTX, (mode != 2) as u32);
            cfg(c, CFG_MAKE_ID, r.next_u32());
            cfg(c, CFG_QUEUE, r.next_u32());
            let obj: u64 = match seed % 7 {
                0 => 0,
                1 => OBJ as u64,
                2 => (OBJ as u64) | (1u64 << 32),
                3 => (OBJ as u64) | (0x8000_0000u64 << 32),
                _ => {
                    let hi = (r.next_u32() & 3) as u64;
                    (OBJ as u64) | (hi << 32)
                }
            };
            let finish = [
                0x3f80_0000u32,
                0xbf80_0000,
                0x7fc0_0000,
                0xffc0_0000,
                0x8000_0000,
            ][(seed / 7 % 5) as usize];
            put32(c, OBJ + RIDER_FINISH_TIME, finish);
            let ev = if seed % 4 == 0 { r.next_u32() } else { 0x2133 };
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = obj;
            c.g[A2][0] = ev as u64;
        });
    }

    // --- SSXAudioSystem_PlayDJResultChatter (0x2a4770). ----------------------------------------
    // Branches: pending clear/zero, candidate list absent, all candidate combinations
    // (+0x5800 zero/nonzero, +0x5804 <5/>=5 including negative, +0x5808 below/at the 24/27
    // track-group cutoff, group0/group1/group3 short-circuits), no-candidate location remarks
    // (+0x6254 zero, location 0x17, group 5/4/other), removal of last-picked flag (last -1/0/1/2
    // selected or not), Audio_Rand picks over every selected flag, and the three DJSay* calls.

    fn new_play_dj_result(c: &mut Cpu) {
        a_ssx_audio_system_play_dj_result_chatter(c);
        c.bus.write32(RESULT, c.g[V0][0] as u32);
    }

    #[test]
    fn ssx_audio_system_play_dj_result_chatter_boundary() {
        fakes::boundary(new_play_dj_result, 320, &|c, seed| {
            let mut r = base_fixture(c, seed, 0x2a4770, 0x002a_4770);
            put32(c, THIS + DJR_PENDING, if seed % 11 == 0 { 0 } else { 1 });
            put32(
                c,
                THIS + DJR_CANDIDATE_LIST,
                if seed % 7 == 0 { 0 } else { 1 },
            );
            put32(
                c,
                THIS + DJR_CAND0,
                if (seed / 2) % 2 == 0 {
                    0
                } else {
                    1 + (r.next_u32() % 5) | 1
                },
            );
            put32(
                c,
                THIS + DJR_CAND1,
                [0u32, 4, 5, 6, 0xffff_ffff][(seed / 3 % 5) as usize],
            );
            put32(
                c,
                THIS + DJR_CAND2,
                [0x10u32, 0x17, 0x18, 0x1a, 0x1b, 0x1c, 0xffff_ffff][(seed / 5 % 7) as usize],
            );
            put32(
                c,
                THIS + DJR_LAST,
                [u32::MAX, 0, 1, 2][(seed / 7 % 4) as usize],
            );
            put32(
                c,
                THIS + DJR_TRACK_ID,
                match (seed / 11) % 4 {
                    0 => 0,
                    1 => 0x15,
                    2 => r.next_u32(),
                    _ => 0x14,
                },
            );
            put32(
                c,
                THIS + DJR_LOCATION,
                [0x17u32, 0, 3, 5, 0x20, r.next_u32()][(seed / 13 % 6) as usize],
            );
            put32(
                c,
                THIS + DJR_LOCATION_ON,
                if seed % 5 == 0 { 0 } else { 1 + seed % 2 },
            );
            let g = (seed / 7) % 32;
            cfg(c, CFG_G0, g & 1);
            cfg(c, CFG_G1, (g >> 1) & 1);
            cfg(c, CFG_G3, (g >> 2) & 1);
            cfg(c, CFG_G4, (g >> 3) & 1);
            cfg(c, CFG_G5, (g >> 4) & 1);
            cfg(c, CFG_PDJ, 1);
            cfg(
                c,
                CFG_RAND,
                [0u32, 0x7ffe, 0x4000, 0x8000, r.next_u32() & 0x7ffe][(seed / 3 % 5) as usize],
            );
            put32(c, THIS + SYS_MUSIC_BASE, SYS);
            put32(c, SYS, MGR);
            put32(c, MGR + MANAGER_OPTS_VBASE, r.next_u32());
            c.g[A0][0] = sx(THIS);
            adopt_vbases(c, seed);
        });
    }

    // --- SSXAudioSystem_PlayDJChatter (0x2a2e50). ----------------------------------------------
    // Branches: initial idle path (mask |0x80, index 3, pending 1, flag 0x578c cleared, line 0
    // played and pending cancelled); PlayDJResultChatter nonzero (including high-word-only) early
    // return; queued line index -1/busy selection path; direct queued line 0..7 plus 8 and a
    // negative index (mask bit, dispatch skip); the unused-bit count for pickAny 0 (8 bits) and
    // nonzero (5 bits, including high-word-only nonzero); all bits used -> mask reset, category
    // 1/2/other (14/15/16), character sign extension, reward results both/one not -1 (full
    // 64-bit), Audio_Rand pick; every DJSay dispatch arm and the CancelPendingInstance call.

    #[test]
    fn ssx_audio_system_play_dj_chatter_boundary() {
        fakes::boundary(a_ssx_audio_system_play_dj_chatter, 320, &|c, seed| {
            let mut r = base_fixture(c, seed, 0x2a2e50, 0x002a_2e50);
            write_table(c);
            let case = seed / 20;
            let k = seed % 20;
            put32(c, THIS + DJ_PENDING, 0);
            put32(c, THIS + DJ_BUSY, 0);
            put32(c, THIS + DJ_LINE_INDEX, u32::MAX);
            put32(c, THIS + DJ_FLAG_578C, 0x1234);
            put32(
                c,
                THIS + DJ_LINE_MASK,
                [0x55u32, 0x00, 0x0f, 0xaa, 0x1f, 0xff, 0x81, 0x7f][(k % 8) as usize],
            );
            put64(c, CFG + CFG_RESULT_LO, 0);
            let a1: u64 = match k % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => 0x0000_0001_0000_0000 | 1,
            };
            match case {
                0 => {
                    // Idle path: both flags clear.
                    put32(c, THIS + DJ_PENDING, 0);
                    put32(c, THIS + DJ_BUSY, 0);
                }
                1 => {
                    // Pending clear but speech busy: result path.
                    put32(c, THIS + DJ_PENDING, 0);
                    put32(c, THIS + DJ_BUSY, 1);
                    put32(c, THIS + DJ_LINE_INDEX, 0);
                }
                2 => {
                    // Result chatter pending: nonzero, early return.
                    put32(c, THIS + DJ_PENDING, 1);
                    put32(c, THIS + DJ_LINE_INDEX, 0);
                    put64(c, CFG + CFG_RESULT_LO, 1);
                }
                3 => {
                    // Nonzero only in the high word: still nonzero (full 64-bit check).
                    put32(c, THIS + DJ_PENDING, 1);
                    put32(c, THIS + DJ_LINE_INDEX, 0);
                    put64(c, CFG + CFG_RESULT_LO, 0x0000_0001_0000_0000);
                }
                4 | 5 => {
                    // Direct queued line path.
                    put32(c, THIS + DJ_PENDING, 1);
                    put32(c, THIS + DJ_BUSY, 0);
                    let line = [0u32, 1, 2, 3, 4, 5, 6, 7, 8, 0xffff_fffe][k as usize % 10];
                    put32(c, THIS + DJ_LINE_INDEX, line);
                }
                _ => {
                    // Selection / pick path.
                    put32(c, THIS + DJ_PENDING, 1);
                    if k % 2 == 0 {
                        put32(c, THIS + DJ_BUSY, 1);
                        put32(c, THIS + DJ_LINE_INDEX, 0);
                    } else {
                        put32(c, THIS + DJ_BUSY, 0);
                        put32(c, THIS + DJ_LINE_INDEX, u32::MAX);
                    }
                    let mask = if case % 2 == 0 {
                        // All limited bits used -> reset path.
                        if a1 == 0 { 0xff } else { 0x1f }
                    } else {
                        [0x00u32, 0x01, 0x02, 0x15, 0x55, 0xaa, 0x7f, 0xfe][k as usize % 8]
                    };
                    put32(c, THIS + DJ_LINE_MASK, mask);
                    cfg(c, CFG_CATEGORY, [1u32, 2, 4, 0][(k / 2 % 4) as usize]);
                    cfg(
                        c,
                        CFG_CHAR,
                        [0x41u32, 0x80, 0xff, 0x7f][(k / 3 % 4) as usize],
                    );
                    let best4: u64 = match k % 5 {
                        0 => u64::MAX,
                        1 => 0,
                        2 => u64::MAX,
                        3 => 0x0000_0000_ffff_ffff,
                        _ => read64(c, CFG + CFG_BEST4_LO).wrapping_add(k as u64 + 1),
                    };
                    let best5: u64 = match k % 5 {
                        0 => u64::MAX,
                        1 => u64::MAX,
                        2 => 0,
                        3 => 0xffff_ffff_0000_0000,
                        _ => r.next_u32() as u64,
                    };
                    put64(c, CFG + CFG_BEST4_LO, best4);
                    put64(c, CFG + CFG_BEST5_LO, best5);
                    cfg(
                        c,
                        CFG_RAND,
                        [0u32, 0x7fff, 0x4000, 0xffff_ffff, r.next_u32()][(k % 5) as usize],
                    );
                    cfg(c, CFG_RIDER, 1 + r.next_u32() % 6);
                    cfg(c, CFG_MAKE_ID, r.next_u32());
                    cfg(c, CFG_QUEUE, r.next_u32());
                    put32(c, THIS + SYS_MUSIC_BASE, SYS);
                    put32(c, SYS, MGR);
                    put32(c, MGR + MANAGER_OPTS_VBASE, r.next_u32());
                }
            }
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = a1;
            adopt_vbases(c, seed);
        });
    }

    // --- SSXAudioSystem_CrowdStreamDoneCallback (0x2a3aa0). -------------------------------------

    /// Every shape of a request. Its handle in the monitor may change when the lock is taken; the
    /// receiver has a random upper half.
    #[test]
    fn ssx_audio_system_crowd_stream_done_callback_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_3aa0,
            table: TYPED,
            seeds: 96,
            unwind_seeds: 24,
            fixture: |c, r, s, seed| {
                let handle = driver_fakes::driver_stream(c, r, s, None, seed % REQUEST_SHAPES);
                put32(c, OBJECT + MONITOR_STREAM, handle);
                driver_fakes::change_under_lock(r, s, OBJECT + MONITOR_STREAM);
                c.g[A0][0] = driver_fakes::rand64(r);
                c.g[A1][0] = driver_fakes::pointer(r, OBJECT);
            },
            exits: &[
                (&[LOCK, UNLOCK], Some(0)),
                (&[LOCK, UNLOCK, CROWD_PLAY_TRICK], Some(1)),
            ],
            kept: &[],
            watch: &[],
        });
    }
}
