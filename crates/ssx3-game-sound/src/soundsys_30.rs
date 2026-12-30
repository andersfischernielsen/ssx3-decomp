//! `soundsys_30` (sound system): the rider bindings sound pushes
//! (`SSXAudioSystem_PlayAnimEventSound50/52`, the `cSSXAudio_BindingsOff` /
//! `cSSXAudio_UndoBindings` bodies), `SSXAudioSystem_SetMissionMenuFlag` and
//! `SSXAudioSystem_OnMissionEnd` (`cSSXAudio_BigChallengeBegin`)
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-30`).
//!
//! The audio system, the bank manager and its embedded monitor/play-queue block, the rider and
//! the push tables stay in guest RAM at their addresses and layouts because other areas are
//! still register-level; fields are accessed through named offsets (`include/sound/ssxaudio.h`,
//! `bankmonitor.h`, `controller.h`). Calls to every other function stay `gcall`/`gvcall` by
//! address, so the call logs match the generated bodies' (same-unit calls included). The
//! `MONITOR_DestroyAll1` call hands its 8-byte pointer-to-member callback in `a1`, so it goes
//! through `call_ptr` with the full 64-bit value (constants from `orig/SLUS_207.72`).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the `v0`
//! leftovers of the void functions, and stale argument registers the callees ignore (handled by
//! the dropped-argument audit). Kernel services: none (all calls are game functions).

use crate::call::{Unwound, gvcall};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio,
};
use ssx3_game_base::race::{Ai, read_rider};
use ssx3_game_base::vbase::vbase;

use crate::soundsys_10::{bm, bm_mut, set_position};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const C_MONITOR_MONITOR_DESTROY_ALL1: u32 = 0x002a_dde0;
const C_BE_GET_INTERFACE: u32 = 0x0014_dd58;
const C_BE_MISSION_INTERFACE_GET_AUDIO_TYPE: u32 = 0x0015_47a0;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem`: the bank manager's virtual-base word (`cBankSys::_vb$12cBankManager`, `+0`),
/// the push bank/sample tables (`+4`/`+8`), the stream system's virtual-base word
/// (`cMusicSys::_vb$10cStreamSys`, `+0x118`, the `cMusicSys` base; its target's own first word
/// names the bank manager), the cMusicSys vptr (`+0x5558`) and the big-challenge / radio fields
/// (`+0x5fd0`/`+0x5fd4`/`+0x5fd8`/`+0x608c`). The virtual-base words are read with
/// `audio_vbase`/`vbase`.
#[cfg(test)]
const AUDIO_SYS_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const AUDIO_SYS_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const AUDIO_SYS_PUSH_SAMPLE: u32 = 0x8;
const AUDIO_SYS_ROOT_HOLDER: u32 = SsxAudio::MUSIC_SYS_VBASE;
#[cfg(test)]
const AUDIO_SYS_CUR_BIG_CHALLENGE_TYPE: u32 = 0x5fd0;
#[cfg(test)]
const AUDIO_SYS_IN_BIG_CHALLENGE: u32 = 0x5fd4;
#[cfg(test)]
const AUDIO_SYS_BIG_CHALLENGE_STARTING: u32 = 0x5fd8;
#[cfg(test)]
const AUDIO_SYS_RADIO_MODE: u32 = 0x608c;
/// `cMusicSys` base at `+0x118`, vptr at `+0x5558`: the vtable slot offset is `0x5440`.
const AUDIO_SYS_MUSIC_VTABLE_OFF: u32 = 0x5558 - 0x118;

/// `Rider`: position/source.
const RIDER_SOURCE: u32 = 0x110;

/// The race-manager AI rider 0 pointer (`((cAI*)cAudioInterface_getAI())->Riders[0]`).
#[cfg(test)]
const AI_RIDERS_0: u32 = 0x28;

/// `cBankManager` / `cBankMonitor`: the monitor/queue base inside the manager (`+0x1d8`), the
/// current push count (`+0x1f4`), 24-byte record template (`+0x1dc`), inline source table
/// (`+0x1fc`), gains table (`+0x214`) and listener table (`+0x23c`). Queue-relative tables:
/// record pointers (`+0x20`), tables 0x34/0x38/0x3c, slot array (`+0x40`), parameters
/// (`+0x60`..`+0x84`).
const MON_QUEUE: u32 = 0x1d8;
#[cfg(test)]
const MON_PUSH_COUNT: u32 = 0x1f4;
const MON_TEMPLATE: u32 = 0x1dc;
#[cfg(test)]
const Q_RECORDS: u32 = 0x20;
const Q_SLOTS: u32 = 0x40;
const RECORD_SIZE: u32 = 0x18;

/// `sSndCallback` pointer-to-member constants in `.sdata` (`D_004A3648`..): `{delta/index,
/// function}` as loaded by the old `ldl`/`ldr` pair (high word is the function pointer).
const CB_POST_MUSIC_REQUEST: u64 = 0x0028_e088_ffff_0000;
const CB_HANDLE_MUSIC_CHANGE_EVENT: u64 = 0x0028_e548_ffff_0000;
const CB_RETRY_SWITCH_TO_NEXT_SONG: u64 = 0x0028_e068_ffff_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `f` with full 64-bit argument registers `a0`.. (unspecified lanes zeroed) and return
/// the whole 64-bit `v0`. Used where the old body passes an 8-byte pointer-to-member value in
/// `a1` or forwards a whole 64-bit register (the `gcall` slice truncates each word to 32 bits).
fn call_wide(c: &mut Cpu, f: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, f, &Args::whole_zeroed(&args[..args.len().min(4)], 4))?.v0)
}

/// A word of the audio system around the play-option queue at `queue` (`monitor + 0x1d8`).
fn qd<T>(c: &mut Cpu, queue: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, queue, BANK_MONITOR, f)
}

/// Push an entry into the monitor's play queue: bump the count, copy the 24-byte template,
/// clear the slot tables and write the default parameters (100/90/50, base volume 127,
/// close-on-end 1), then write bank 0 / `sample` on the system's push tables and 127 on the
/// root monitor's volume table; returns the root monitor's record pointer and the clamped
/// volume byte. Every table access re-reads the count and table base as the old body does.
fn push_anim_voice(c: &mut Cpu, sys: u32, monitor: u32, sample: u32) -> R<(u32, u32)> {
    let queue = monitor.wrapping_add(MON_QUEUE);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    bm_mut(c, monitor, |a| a.opts_inst = count.wrapping_add(1) as i32);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    // 24-byte template copy (three unaligned doublewords, loaded and stored in order).
    for i in [0u32, 8, 16] {
        let w = Addr(monitor.wrapping_add(MON_TEMPLATE + i)).read_u64_unaligned(c);
        Addr(record.wrapping_add(i)).write_u64_unaligned(c, w);
    }
    // monitor->source[count] = 0
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    set_position(c, monitor, count, 0);
    // table 0x34[count] = 0
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let base34 = bm(c, monitor, |a| a.opts_pos_static);
    wr32(c, base34.wrapping_add(count.wrapping_shl(2)), 0);
    // table 0x38[count] = sign-extended first byte of the record template entry
    let count_a3 = bm(c, monitor, |a| a.opts_inst as u32);
    let count_a0 = bm(c, monitor, |a| a.opts_inst as u32);
    let rec_base = bm(c, monitor, |a| a.opts_current);
    let base38 = bm(c, monitor, |a| a.opts_base_vol);
    let first = c.lb(rec_base.wrapping_add(count_a0.wrapping_mul(RECORD_SIZE))) as u32;
    wr32(c, base38.wrapping_add(count_a3.wrapping_shl(2)), first);
    // table 0x3c[count] = 0
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let base3c = bm(c, monitor, |a| a.opts_vol_control);
    wr32(c, base3c.wrapping_add(count.wrapping_shl(2)), 0);
    // memset(&queue->slots[count], 0, 8): the callback slot of the new entry
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let slot = queue
        .wrapping_add(count.wrapping_shl(3))
        .wrapping_add(Q_SLOTS);
    let _ = c.lend_at(&[slot], |c| ssx3_game_libc::mem::call_memset(c, slot, 0, 8))?;
    // Default parameters (all zero except the 0x70 entry, 0x78 and 0x7c).
    push_table(c, monitor, |a| a.opts_ptr, 2, 0, 0);
    push_table(c, monitor, |a| a.opts_viewport, 2, 0, 0);
    push_table(c, monitor, |a| a.opts_vanish, 2, 0, 0);
    push_table(c, monitor, |a| a.opts_radius, 2, 0, 0);
    push_table(c, monitor, |a| a.opts_delay, 4, 4, 0);
    push_table(c, monitor, |a| a.opts_delay, 4, 0, 0x64);
    push_table(c, monitor, |a| a.opts_delay, 4, 8, 0x5a);
    push_table(c, monitor, |a| a.opts_delay, 4, 0xc, 0x32);
    push_table(c, monitor, |a| a.opts_external_vol, 2, 0, 0);
    push_table(c, monitor, |a| a.opts_two_player_pan, 2, 0, 0);
    push_table(c, monitor, |a| a.opts_two_player_side, 2, 0, 0);
    push_table(c, monitor, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    push_table(c, monitor, |a| a.opts_close_on_end, 2, 0, 1);
    // sys->pushBank[count] = 0; sys->pushSample[count] = sample.
    let mon_bank = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let banks = read_audio(c, sys, |a| a.bank_sys_bank);
    let count = bm(c, mon_bank, |a| a.opts_inst as u32);
    wr32(c, banks.wrapping_add(count.wrapping_shl(2)), 0);
    let mon_sample = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let samples = read_audio(c, sys, |a| a.bank_sys_patch);
    let count = bm(c, mon_sample, |a| a.opts_inst as u32);
    wr32(c, samples.wrapping_add(count.wrapping_shl(2)), sample);
    // Root monitor: volume[count] = 127, then clamp the record's volume byte.
    let holder = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let root = vbase(c, holder);
    let root_queue = root.wrapping_add(MON_QUEUE);
    let count = bm(c, root, |a| a.opts_inst as u32);
    let vol_table = bm(c, root, |a| a.opts_base_vol);
    wr32(c, vol_table.wrapping_add(count.wrapping_shl(2)), 0x7f);
    let count_a0 = bm(c, root, |a| a.opts_inst as u32);
    let count_v1 = qd(c, root_queue, |a| a.opts_inst as u32);
    let vol_base = bm(c, root, |a| a.opts_base_vol);
    let rec_off = count_a0.wrapping_mul(RECORD_SIZE);
    let root_records = bm(c, root, |a| a.opts_current);
    let vol_addr = vol_base.wrapping_add(count_v1.wrapping_shl(2));
    let record_ptr = root_records.wrapping_add(rec_off);
    let v = c.lw(vol_addr) as i64;
    let byte = if v >= 127 {
        0x7f
    } else if v < 0 {
        0
    } else {
        c.lbu(vol_addr) as u32
    };
    Ok((record_ptr, byte))
}

/// `table[count] = value` (or `+extra`) of the inlined play-options push, re-reading the
/// count and the table base (`field`) each time as the old body does.
fn push_table(
    c: &mut Cpu,
    monitor: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let base = bm(c, monitor, field);
    wr32(
        c,
        base.wrapping_add(count.wrapping_shl(shift))
            .wrapping_add(extra),
        value,
    );
}

// --- SSXAudioSystem_PlayAnimEventSound50/52 (cSSXAudio_BindingsOff / UndoBindings). ------------

fn play_anim_event_voice(c: &mut Cpu, sys: u32, rider: u32, sample: u32) -> R<()> {
    let human = read_rider(c, rider, |r| r.is_human);
    let local = if human == 0 {
        false
    } else {
        read_rider(c, rider, |r| r.is_local) != 0
    };
    if !local {
        return Ok(());
    }
    let monitor = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let (record_ptr, volume_byte) = push_anim_voice(c, sys, monitor, sample)?;
    c.sb(record_ptr, volume_byte as u64);
    let holder = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let _ = crate::audio_update::call_get_channel_gain_ptr(c, sys, 5, 0)?;
    let gain = c.g[V0][0] as u32;
    let root = vbase(c, holder);
    let count = bm(c, root, |a| a.opts_inst as u32);
    let gains = bm(c, root, |a| a.opts_vol_control);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain);
    let holder2 = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let root2 = vbase(c, holder2);
    let count2 = bm(c, root2, |a| a.opts_inst as u32);
    set_position(c, root2, count2, rider.wrapping_add(RIDER_SOURCE));
    let holder3 = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let _ = crate::ssxaudio_3::call_ssx_audio_system_get_rider_listener_index(c, sys, rider)?;
    let listener = c.g[V0][0] as u32;
    let root3 = vbase(c, holder3);
    let count3 = bm(c, root3, |a| a.opts_inst as u32);
    let listeners = bm(c, root3, |a| a.opts_viewport);
    wr32(c, listeners.wrapping_add(count3.wrapping_shl(2)), listener);
    let _ = crate::soundsys_15::call_audio_play_pushed_sound(c, sys)?;
    Ok(())
}

/// `void SSXAudioSystem_PlayAnimEventSound50(SSXAudioSystem* self, Rider* rider)`
/// (0x0029bcf8, `cSSXAudio::BindingsOff`): for a human local rider, push bank 0 / sample 0x51
/// on the monitor's play queue, store the rider position/listener and play it.
pub fn ssx_audio_system_play_anim_event_sound50(c: &mut Cpu, sys: u32, rider: u32) -> R<()> {
    play_anim_event_voice(c, sys, rider, 0x51)
}

/// `void SSXAudioSystem_PlayAnimEventSound52(SSXAudioSystem* self, Rider* rider)`
/// (0x0029c088, `cSSXAudio::UndoBindings`): same as 50 with sample 0x52.
pub fn ssx_audio_system_play_anim_event_sound52(c: &mut Cpu, sys: u32, rider: u32) -> R<()> {
    play_anim_event_voice(c, sys, rider, 0x52)
}

// --- SSXAudioSystem_SetMissionMenuFlag. --------------------------------------------------------

/// `void SSXAudioSystem_SetMissionMenuFlag(SSXAudioSystem* self)` (0x0029d6d0): sets the
/// mission-menu starting word at `self + 0x5fd8` to 1; the old body leaves `v0 = 1`.
pub fn ssxaudio_set_mission_menu_flag(c: &mut Cpu, sys: u32) -> u32 {
    with_audio(c, sys, |a| a.big_challenge_starting = 1);
    1
}

// --- SSXAudioSystem_OnMissionEnd (cSSXAudio_BigChallengeBegin). --------------------------------

/// `void SSXAudioSystem_OnMissionEnd(SSXAudioSystem* self, int mission)` (0x0029d6e0,
/// `cSSXAudio::BigChallengeBegin`): clear the big-challenge starting flag, end rider 0's
/// wipeout slide/tumble and uber-spin sounds; if the music overlay is armed, send event 8
/// when in radio mode and clear it; return when `mRadioModeID == 2`; when the song tag is
/// 1..3 destroy the three front-end callback timers, set the last music state 18, pick a
/// random song and start location music; otherwise store the mission's audio type at
/// `mCurBigChallengeType`, map it to the track (-1 for 0/4/others), start the overlay (if it
/// starts, set the track and `mInBigChallenge = 1`) and clear the overlay armed flag.
pub fn ssx_audio_system_on_mission_end(c: &mut Cpu, sys: u32, mission: u64) -> R<()> {
    let bank = sys.wrapping_add(AUDIO_SYS_ROOT_HOLDER);
    with_audio(c, sys, |a| a.big_challenge_starting = 0);

    let _ = crate::audio_update::call_get_race_man(c)?;
    let ai = c.g[V0][0] as u32;
    let rider = c.read_object::<Ai, _>(ai, |a| a.riders[0]);
    let _ = crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop(c, rider)?;

    let _ = crate::audio_update::call_get_race_man(c)?;
    let ai = c.g[V0][0] as u32;
    let rider = c.read_object::<Ai, _>(ai, |a| a.riders[0]);
    let _ = crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop_2(c, rider)?;

    let _ = crate::rider_events::call_stop_trick_meter_sound(c, sys, 0)?;

    let _ = crate::bankmonitor_3::call_music_player_are_loops_active(c, bank)?;
    if c.g[V0][0] != 0 {
        let _ = crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, sys)?;
        if c.g[V0][0] != 0 {
            let _ = gvcall(c, bank, AUDIO_SYS_MUSIC_VTABLE_OFF, 3, &[8])?;
        }
        let _ = crate::bankmanager_2::call_music_player_clear_loops_active(c, bank)?;
    }

    let radio_mode = read_audio(c, sys, |a| a.radio_mode_id) as u32;
    if radio_mode == 2 {
        return Ok(());
    }

    let tag = crate::bankmonitor_3::call_music_player_get_song_tag(c, bank)?;
    if tag.wrapping_sub(1) < 3 {
        for cb in [
            CB_POST_MUSIC_REQUEST,
            CB_HANDLE_MUSIC_CHANGE_EVENT,
            CB_RETRY_SWITCH_TO_NEXT_SONG,
        ] {
            let holder = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
            let root = vbase(c, holder);
            let monitor = root.wrapping_add(MON_QUEUE);
            let _ = call_wide(c, C_MONITOR_MONITOR_DESTROY_ALL1, &[sx(monitor), cb])?;
        }
        let _ = crate::bankmanager::call_ssx_audio_system_set_music_state(c, sys, 18)?;
        let _ = crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, sys)?;
        let _ =
            crate::bankmanager_4::call_ssx_audio_system_play_music(c, sys, 0, 0, 0xffff_ffff, 0)?;
        return Ok(());
    }

    let _ = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let be_reg = c.g[V0][0];
    let iface_reg = call_wide(c, C_BE_GET_INTERFACE, &[be_reg, 10])?;
    let kind_reg = call_wide(
        c,
        C_BE_MISSION_INTERFACE_GET_AUDIO_TYPE,
        &[iface_reg, mission],
    )?;
    let kind = kind_reg as u32;
    with_audio(c, sys, |a| a.cur_big_challenge_type = kind as i32);
    let mut track = 0xffff_ffffu32;
    if kind_reg < 5 {
        track = match kind {
            1 => 0x21,
            2 => 0x22,
            3 => 0x26,
            _ => 0xffff_ffff,
        };
    }
    let _ = crate::bankmonitor_15::call_music_player_attach_loop_bank(c, bank)?;
    if c.g[V0][0] != 0 {
        let _ = gvcall(c, bank, AUDIO_SYS_MUSIC_VTABLE_OFF, 4, &[track])?;
        with_audio(c, sys, |a| a.in_big_challenge = 1);
    }
    let _ = crate::bankmanager_2::call_music_player_clear_loops_active(c, bank)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_play_anim_event_sound50(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_anim_event_sound50)
}

fn e_ssx_audio_system_play_anim_event_sound50(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_play_anim_event_sound50(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_play_anim_event_sound52(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_anim_event_sound52)
}

fn e_ssx_audio_system_play_anim_event_sound52(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_play_anim_event_sound52(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssxaudio_set_mission_menu_flag(c: &mut Cpu) {
    adapt(c, e_ssxaudio_set_mission_menu_flag)
}

fn e_ssxaudio_set_mission_menu_flag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssxaudio_set_mission_menu_flag(c, a.w(0))))
}

fn a_ssx_audio_system_on_mission_end(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_on_mission_end)
}

fn e_ssx_audio_system_on_mission_end(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_on_mission_end(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_OnMissionEnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_on_mission_end(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029d6e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_on_mission_end)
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
        let r = ssx_audio_system_on_mission_end(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_bcf8,
        a_ssx_audio_system_play_anim_event_sound50,
        "SSXAudioSystem_PlayAnimEventSound50",
    ),
    (
        0x0029_c088,
        a_ssx_audio_system_play_anim_event_sound52,
        "SSXAudioSystem_PlayAnimEventSound52",
    ),
    (
        0x0029_d6d0,
        a_ssxaudio_set_mission_menu_flag,
        "SSXAudioSystem_SetMissionMenuFlag",
    ),
    (
        0x0029_d6e0,
        a_ssx_audio_system_on_mission_end,
        "SSXAudioSystem_OnMissionEnd",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, T0, V0};
    use ssx3_game_base::race::Rider;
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

    // The offsets of typed fields, to fill the block.
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_30`).
    const GATE: u32 = DATA + 0x24b0;
    const MAGIC: u32 = 0x5e20_003c;

    // Fixture control block and result words: DATA + 0x10000 .. + 0x11000.
    const CFG: u32 = DATA + 0x10000;
    const CFG_AI: u32 = CFG + 0x00;
    const CFG_LOOPS: u32 = CFG + 0x04;
    const CFG_RADIO: u32 = CFG + 0x08;
    const CFG_TAG: u32 = CFG + 0x0c;
    const CFG_ATTACH: u32 = CFG + 0x10;
    const CFG_KIND: u32 = CFG + 0x14;
    const CFG_BE: u32 = CFG + 0x18;
    const CFG_IFACE: u32 = CFG + 0x1c;
    const CFG_T0: u32 = CFG + 0x20;
    const CFG_GAIN: u32 = CFG + 0x24;
    const CFG_LISTENER: u32 = CFG + 0x28;
    const CFG_PLAY: u32 = CFG + 0x2c;
    const RES: u32 = CFG + 0x30;

    // Fixture objects/tables: DATA + 0x12000 .. + 0x40000.
    const AI_OBJ: u32 = DATA + 0x12000;
    const HOLDER: u32 = DATA + 0x13000;
    const VT: u32 = DATA + 0x14000;
    const SYS_BASE: u32 = DATA + 0x20000;
    const SYS: u32 = DATA + 0x20000;
    const RIDER: u32 = DATA + 0x28000;
    const MON: u32 = DATA + 0x2a000;
    const ROOT_MON: u32 = DATA + 0x2b000;
    const HOLDER_B: u32 = DATA + 0x2c000;
    const PUSH_BANK: u32 = DATA + 0x2d000;
    const PUSH_SAMPLE: u32 = DATA + 0x2d100;
    const TABLES: u32 = DATA + 0x30000;
    const TABLES2: u32 = DATA + 0x33000;
    const MON2: u32 = DATA + 0x36000;

    const SYS_MUSIC_VPTR: u32 = 0x5558;
    const SEND_MUSIC_EVENT: u32 = 0x0028_f328;
    const SET_MUSIC_STATE: u32 = 0x0028_f3c8;
    const MISSION_END: u32 = 0x0029_d6e0;
    const SET_FLAG: u32 = 0x0029_d6d0;

    // Real rodata/data words of orig/SLUS_207.72 the old body reads.
    const SOUNDSYS_JUMP_TABLE: u32 = 0x0048_2de0;
    const SOUNDSYS_JUMP_WORDS: [u32; 5] = [
        0x0029_d888,
        0x0029_d870,
        0x0029_d878,
        0x0029_d880,
        0x0029_d888,
    ];
    const CALLBACK_WORDS: u32 = 0x004a_3648;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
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
                    $(hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_ai s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            let v = c.bus.read32(CFG + CFG_AI);
            answer(c, v)
        };
        fake_wipeout_slide s08 OVERRIDE_00296E20 f_00296e20__generated |c| answer(c, 0);
        fake_wipeout_tumble s08 OVERRIDE_00297438 f_00297438__generated |c| answer(c, 0);
        fake_end_uber_spin s08 OVERRIDE_0029B3C0 f_0029b3c0__generated |c| answer(c, 0);
        fake_is_overlay_armed s08 OVERRIDE_002B46E8 f_002b46e8__generated |c| {
            let v = c.bus.read32(CFG + CFG_LOOPS);
            answer(c, v)
        };
        fake_clear_overlay_armed s08 OVERRIDE_002B4708 f_002b4708__generated |c| answer(c, 0);
        fake_is_music_radio_mode s07 OVERRIDE_0028D960 f_0028d960__generated |c| {
            let v = c.bus.read32(CFG + CFG_RADIO);
            answer(c, v)
        };
        fake_get_song_tag s08 OVERRIDE_002B49E0 f_002b49e0__generated |c| {
            let v = c.bus.read32(CFG + CFG_TAG);
            answer(c, v)
        };
        fake_monitor_destroy_all1 s08 OVERRIDE_002ADDE0 f_002adde0__generated |c| answer(c, 0);
        fake_start_overlay s08 OVERRIDE_002B4620 f_002b4620__generated |c| {
            let v = c.bus.read32(CFG + CFG_ATTACH);
            answer(c, v)
        };
        fake_send_music_event s07 OVERRIDE_0028F328 f_0028f328__generated |c| answer(c, 0);
        fake_set_music_state s07 OVERRIDE_0028F3C8 f_0028f3c8__generated |c| answer(c, 0);
        fake_set_last_music_state s07 OVERRIDE_0028DEF0 f_0028def0__generated |c| answer(c, 0);
        fake_pick_random_song s07 OVERRIDE_0028D488 f_0028d488__generated |c| answer(c, 0);
        fake_start_location_music s07 OVERRIDE_0028CF98 f_0028cf98__generated |c| {
            let t0 = c.g[T0][0];
            c.bus.write64(CFG + CFG_T0, t0);
            answer(c, 0)
        };
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read32(CFG + CFG_BE);
            answer(c, v)
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let v = c.bus.read32(CFG + CFG_IFACE);
            answer(c, v)
        };
        fake_get_audio_type s01 OVERRIDE_001547A0 f_001547a0__generated |c| {
            let v = c.bus.read32(CFG + CFG_KIND);
            answer(c, v)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG + CFG_GAIN);
            answer(c, v)
        };
        fake_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let v = c.bus.read32(CFG + CFG_LISTENER);
            answer(c, v)
        };
        fake_play s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_PLAY);
            answer(c, v)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dest = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let count = c.g[A2][0] as u32;
            for i in 0..count {
                c.bus.write8(dest.wrapping_add(i), val);
            }
            answer(c, dest)
        };
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            fix(c, &mut r, seed);
        });
    }

    fn setup_monitor(c: &mut Cpu, r: &mut Rng, mon: u32, tables: u32, count: u32) {
        fill(c, r, mon, 0x300 / 4);
        put32(c, mon + MON_PUSH_COUNT, count);
        fill(c, r, mon + MON_TEMPLATE, 6);
        let mut next = tables;
        let records = next;
        fill(c, r, records, 0x100 / 4);
        put32(c, mon + MON_QUEUE + Q_RECORDS, records);
        next += 0x100;
        for (off, size) in [
            (0x34u32, 0x40u32),
            (0x38, 0x40),
            (0x3c, 0x40),
            (0x60, 0x40),
            (0x64, 0x40),
            (0x68, 0x40),
            (0x6c, 0x40),
            (0x70, 0x80),
            (0x74, 0x40),
            (0x78, 0x40),
            (0x7c, 0x40),
            (0x80, 0x40),
            (0x84, 0x40),
        ] {
            let table = next;
            fill(c, r, table, size / 4);
            put32(c, mon + MON_QUEUE + off, table);
            next += size;
        }
    }

    fn setup_anim(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SYS, 0x200 / 4);
        fill(c, r, RIDER, 0x900 / 4);
        fill(c, r, HOLDER_B, 4);
        fill(c, r, PUSH_BANK, 0x40);
        fill(c, r, PUSH_SAMPLE, 0x40);
        put32(c, SYS + AUDIO_SYS_MONITOR, MON);
        put32(c, SYS + AUDIO_SYS_PUSH_BANK, PUSH_BANK);
        put32(c, SYS + AUDIO_SYS_PUSH_SAMPLE, PUSH_SAMPLE);
        put32(c, SYS + AUDIO_SYS_ROOT_HOLDER, HOLDER_B);
        let root = if (r.next_u32() & 1) == 0 {
            MON
        } else {
            ROOT_MON
        };
        put32(c, HOLDER_B, root);
        let count = r.next_u32() % 4;
        let count2 = r.next_u32() % 4;
        setup_monitor(c, r, MON, TABLES, count);
        setup_monitor(c, r, ROOT_MON, TABLES2, count2);
        let human = match seed & 3 {
            0 => 0,
            _ => r.next_u32() | 1,
        };
        let local = match (seed >> 2) & 3 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            _ => r.next_u32() | 1,
        };
        put32(c, RIDER + RIDER_HUMAN, human);
        put32(c, RIDER + RIDER_LOCAL, local);
        put32(c, CFG + CFG_GAIN, r.next_u32());
        put32(c, CFG + CFG_LISTENER, r.next_u32());
        put32(c, CFG + CFG_PLAY, r.next_u32());
        c.g[A0][0] = sx(SYS);
        c.g[A1][0] = sx(RIDER);
        adopt_vbases(
            c,
            seed,
            &[
                SYS + AUDIO_SYS_MONITOR,
                SYS + AUDIO_SYS_ROOT_HOLDER,
                HOLDER_B,
            ],
        );
        hold_live::<Rider>(c, RIDER);
    }

    // --- PlayAnimEventSound50 boundary. --------------------------------------------------------

    // Branches: human 0 / nonzero; local 0 / 1 / -1 / random (early out vs full push); monitor
    // and root monitor the same or different with counts 0..3; template copy; table 0x38
    // signed first byte; memset slot; all parameter tables; push bank/sample; root volume
    // table; record volume byte; gain, source, listener tables and the play call. The clamp
    // reads the cell just written with 127 (the volume store precedes it), so its >=127 arm
    // runs here; the <0 and lbu arms need aliased table pointers to be reachable and are
    // converted for fidelity.
    #[test]
    fn ssx_audio_system_play_anim_event_sound50_boundary() {
        run(
            a_ssx_audio_system_play_anim_event_sound50,
            0x0029_bcf8,
            256,
            &|c, r, seed| setup_anim(c, r, seed),
        );
    }

    // --- PlayAnimEventSound52 boundary. --------------------------------------------------------

    // Same branches as sound50; sample 0x52 on the push-sample table.
    #[test]
    fn ssx_audio_system_play_anim_event_sound52_boundary() {
        run(
            a_ssx_audio_system_play_anim_event_sound52,
            0x0029_c088,
            256,
            &|c, r, seed| setup_anim(c, r, seed),
        );
    }

    // --- SetMissionMenuFlag boundary. ----------------------------------------------------------

    fn new_set_flag(c: &mut Cpu) {
        a_ssxaudio_set_mission_menu_flag(c);
        c.bus.write32(RES, c.g[V0][0] as u32);
    }

    // Leaf: store 1 at sys+0x5fd8 (overwriting a seeded random word) and leave v0 = 1.
    #[test]
    fn ssxaudio_set_mission_menu_flag_boundary() {
        fakes::boundary_mapped(
            new_set_flag,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ SET_FLAG as u64, 0);
                c.pc = SET_FLAG;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                let sys = SYS_BASE + 0x100 * (seed % 8);
                put32(
                    c,
                    sys.wrapping_add(AUDIO_SYS_BIG_CHALLENGE_STARTING),
                    r.next_u32(),
                );
                put32(c, RES, 0);
                c.g[A0][0] = sx(sys);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- OnMissionEnd boundary. ----------------------------------------------------------------

    // Branches: overlay armed 0 / nonzero; radio mode 0 / nonzero; clear overlay armed;
    // mRadioModeID 2 (early out) / 0 / 1 / 3 / -1; song tag in 1..3 (three
    // MONITOR_DestroyAll1 calls with the 64-bit pointer-to-member callback, SetLastMusicState
    // 18, PickRandomSong, StartLocationMusic with a3 = -1 and t0 = 0) / outside (0, 4, -1,
    // 0x80000000); audio type kinds 0..5 / -1 / 0x80000000 (switch cases 1,2,3 -> 33/34/38,
    // -1 otherwise); StartOverlay 0 / nonzero (vtable slot 4 SetMusicState with the track and
    // mInBigChallenge = 1); clear overlay armed.
    #[test]
    fn ssx_audio_system_on_mission_end_boundary() {
        run(
            a_ssx_audio_system_on_mission_end,
            MISSION_END,
            512,
            &|c, r, seed| {
                for (i, w) in SOUNDSYS_JUMP_WORDS.iter().enumerate() {
                    put32(c, SOUNDSYS_JUMP_TABLE + 4 * i as u32, *w);
                }
                for (i, cb) in [
                    CB_POST_MUSIC_REQUEST,
                    CB_HANDLE_MUSIC_CHANGE_EVENT,
                    CB_RETRY_SWITCH_TO_NEXT_SONG,
                ]
                .into_iter()
                .enumerate()
                {
                    c.bus.write64(CALLBACK_WORDS + 8 * i as u32, cb);
                }
                let sys = SYS_BASE + 0x400 * (seed % 3);
                let loops = (seed & 1) != 0;
                let radio = ((seed >> 1) & 1) != 0;
                let radio_mode = [2u32, 0, 1, 3, 0xffff_ffff][((seed / 4) % 5) as usize];
                let tag = [0u32, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000][((seed / 4) % 7) as usize];
                let attach = ((seed / 224) & 1) != 0;
                let kind =
                    [0u32, 1, 2, 3, 4, 5, 0xffff_ffff, 0x8000_0000][((seed / 3) % 8) as usize];
                put32(
                    c,
                    sys.wrapping_add(AUDIO_SYS_BIG_CHALLENGE_STARTING),
                    r.next_u32(),
                );
                put32(
                    c,
                    sys.wrapping_add(AUDIO_SYS_CUR_BIG_CHALLENGE_TYPE),
                    r.next_u32(),
                );
                put32(
                    c,
                    sys.wrapping_add(AUDIO_SYS_IN_BIG_CHALLENGE),
                    r.next_u32(),
                );
                put32(c, sys.wrapping_add(AUDIO_SYS_RADIO_MODE), radio_mode);
                put32(c, sys.wrapping_add(SYS_MUSIC_VPTR), VT);
                put32(c, sys.wrapping_add(AUDIO_SYS_ROOT_HOLDER), HOLDER);
                let root = if (r.next_u32() & 1) == 0 { MON } else { MON2 };
                put32(c, HOLDER, root);
                // Production cSSXAudio_cMusicSys_vtbl slots 3 and 4: delta -0x118, targets
                // cSSXAudio_SendMusicEvent / cSSXAudio_SetMusicState.
                c.bus.write16(VT + 0x18, 0xfee8);
                c.bus.write16(VT + 0x1a, 0);
                put32(c, VT + 0x1c, SEND_MUSIC_EVENT);
                c.bus.write16(VT + 0x20, 0xfee8);
                c.bus.write16(VT + 0x22, 0);
                put32(c, VT + 0x24, SET_MUSIC_STATE);
                let rider = match r.next_u32() & 3 {
                    0 => 0,
                    1 => RIDER,
                    _ => r.next_u32() | 1,
                };
                put32(c, AI_OBJ + AI_RIDERS_0, rider);
                put32(c, CFG + CFG_AI, AI_OBJ);
                put32(c, CFG + CFG_LOOPS, if loops { 1 } else { 0 });
                put32(c, CFG + CFG_RADIO, if radio { 1 } else { 0 });
                put32(c, CFG + CFG_TAG, tag);
                put32(c, CFG + CFG_ATTACH, if attach { 1 } else { 0 });
                put32(c, CFG + CFG_KIND, kind);
                put32(c, CFG + CFG_BE, DATA + 0x17000);
                put32(c, CFG + CFG_IFACE, DATA + 0x17100);
                c.bus.write64(CFG + CFG_T0, 0xdead_beef_dead_beef);
                let mission = match r.next_u32() & 3 {
                    0 => 0u64,
                    1 => 0x0000_0001_ffff_ffff,
                    2 => 0x1234_5678_8000_0000,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.g[A0][0] = sx(sys);
                c.g[A1][0] = mission;
                adopt_vbases(c, seed, &[sys + AUDIO_SYS_ROOT_HOLDER, HOLDER]);
            },
        );
    }
}
