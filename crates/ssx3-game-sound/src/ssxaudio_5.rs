//! `src/sound/ssxAudio.cpp`, native (cluster n20, list `list-n20-sound-ssxaudio-5`):
//! the `cSSXAudio` constructor (`SSXAudioSystem_ctor`, 0x00284c68).
//!
//! The audio system and the objects it points at stay in guest RAM at their layout, through the
//! named offsets from `sound/ssxaudio.h`. Its five virtual-base pointers are typed words
//! (`ssx3_game_base::vbase`): an in-charge construction writes them, and adopts them once every
//! base constructor has returned (no register-level constructor writes one behind a typed word).
//! The constructor's not-in-charge vtable copies are compatibility writes: g++ 2.95 stores
//! pointers to the copied and rebased tables in the object's vptr fields, so they live at the old
//! frame's offsets below `sp` (the typed body opens a frame of the old size, 0x130), with the
//! same content and rebased deltas as the old body.
//!
//! Calls into every other function stay `call_ptr` calls by address with all eight argument
//! registers set explicitly (several arguments are whole 64-bit registers the old body forwards
//! untouched: the audio mode, heap, bank/stream counts and the applied-volume pointer), so the
//! call logs match the old bodies. `.lit4` constants and the `.data` strings passed by address are
//! read from guest memory as the old bodies do.
//!
//! Not reproduced on purpose: cycle charges, register saves, the stale argument registers the
//! old bodies leave for callees that do not read them, the back-edge event checks of the
//! constructor's fixed member-clear loops, and its dead no-op loop (`l_284fc0`) with its 3
//! register-only iterations. Kernel services: none.

use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::with_audio;
use ssx3_game_base::vbase::{adopt_vbases, audio_vbase_offsets, set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SOUND_SYS_CTOR: u32 = 0x002a_de88;
const BANK_MANAGER_CTOR: u32 = 0x0028_b9b8;
const STREAM_SYS_CTOR: u32 = 0x002a_a490;
const CONTROLLER_CTOR: u32 = 0x002a_b200;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const SET_CURR_VOLUME: u32 = 0x0028_7700;
const SET_PRESET: u32 = 0x0028_8f60;
const READ_PLAY_LIST_NAMES: u32 = 0x0028_9470;
const SELECT_PLAY_LIST: u32 = 0x0028_9520;
const LOAD_MIXES: u32 = 0x0028_7fc8;
const INIT_ATTACHED_SOUNDS: u32 = 0x0029_7f70;
const ADD_USER_DATA_CLIENT: u32 = 0x003b_5a28;
const RESET_LIFT: u32 = 0x0029_48a0;
const RESET_EVENT_RESULT: u32 = 0x002a_4590;
const OPEN_SPEECH_LANGUAGE: u32 = 0x0029_ed90;
const SPCH_INIT: u32 = 0x002b_0ce0;
const GET_CURR_APPLIED_VOLUME_PTR: u32 = 0x0028_7968;
const SPEECH_CREATE_INSTANCE: u32 = 0x002b_0e60;
const LOAD_LOADING_SCREEN_BANK: u32 = 0x0028_f700;
/// `cSSXAudio_HandleUserChunk`, passed as the user-data client callback.
const HANDLE_USER_CHUNK: u32 = 0x0028_9650;

// --- Guest data. -------------------------------------------------------------------------------

/// The vtables the constructor patches and the not-in-charge path copies to the stack.
const VT_SOUND_SYS: u32 = 0x0048_3708;
const VT_BANK_MONITOR: u32 = 0x0048_3648;
const VT_BANK_MANAGER: u32 = 0x0048_3728;
/// The audio system's own three vtable pointers stored by the constructor.
const VT_AUDIO_MUSIC: u32 = 0x0048_3688;
const VT_AUDIO_SPEECH: u32 = 0x0048_36d8;
const VT_AUDIO_MAIN: u32 = 0x0048_36b8;
/// The tag string passed to `operator new` for the play-history array.
const PLAY_HISTORY_TAG: u32 = 0x0048_2820;

/// `cController` / `cSSXAudio` layout (`sound/ssxaudio.h` and `sound/controller.h`).
const A_AUDIO_VPTR_0C: u32 = 0x000c;
const A_MUSIC_ROOT: u32 = 0x0118;
const A_MUSIC_VPTR: u32 = 0x5558;
const A_SPEECH_PART: u32 = 0x5560;
const A_SPEECH_VPTR: u32 = 0x571c;
const A_SOUND_SYS_AT: u32 = 0x6c90;
const A_BANK_MGR_AT: u32 = 0x6c98;
const A_BANK_SOUND_SYS_PTR_AT: u32 = 0x6e70;
const A_STREAM_SYS_AT: u32 = 0x7768;

/// `cBankManager` / `cBankMonitor` fields (`sound/bankmanager.h`).
const BM_SOUND_SYS_PTR: u32 = 0x01d8;
const BM_VPTR: u32 = 0x01d4;
const BM_MONITOR_VPTR: u32 = 0x0ab0;

/// `mPlayListName`: the playlist names (guest text buffers).
const A_PLAY_LIST_NAME: u32 = 0x60a4;

/// `cSpeechSys_CreateInstance`'s name argument (`str_CHAR`).
const STR_CHAR: u32 = 0x004a_3568;
/// The `.lit4` constant the constructors load: the master volume at `gp - 0x4660`.
const GP_MASTER_VOLUME: i32 = -0x4660;

/// The constructor's frame size and the offsets of its stack vtable copies.
const CTOR_FRAME: u32 = 0x130;
const FRAME_SOUND_VT: u32 = 0x000;
const FRAME_MONITOR_VT: u32 = 0x020;
const FRAME_BANK_VT: u32 = 0x060;

// --- Helpers. ----------------------------------------------------------------------------------

#[cfg(test)]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `jal target` with all eight argument registers (`a0`..`a3`, `t0`..`t3`) set to `regs`;
/// returns the whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Open a scratch frame of `size` bytes below `sp`, at the old body's frame base, and restore
/// `sp` on success (a callee that unwinds leaves the frame lowered, as the old body does).
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Copy `count` qwords from guest `src` to guest `dst` (the old bodies' `ld`/`sd` pairs).
fn copy_qwords(c: &mut Cpu, src: u32, dst: u32, count: u32) {
    for i in 0..count {
        let v = c.ld(src.wrapping_add(8 * i));
        c.sd(dst.wrapping_add(8 * i), v);
    }
}

/// The `cBankManager` of the audio system at `t`: the music system's `cStreamSys`
/// (`_vb$10cStreamSys`), then that one's `_vb$12cBankManager`.
fn bank_manager(c: &mut Cpu, t: u32) -> u32 {
    let streams = vbase(c, t.wrapping_add(A_MUSIC_ROOT));
    vbase(c, streams)
}

/// The `cSoundSys` of the audio system at `t`: its bank manager's monitor's `_vb$9cSoundSys`.
fn sound_sys(c: &mut Cpu, t: u32) -> u32 {
    let bank = bank_manager(c, t);
    vbase(c, bank.wrapping_add(BM_SOUND_SYS_PTR))
}

fn done_v0_64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- SSXAudioSystem_ctor. ----------------------------------------------------------------------

/// `char* cSSXAudio_cSSXAudio(cSSXAudio* self, int inCharge, int maxBanks, int maxStreams,
/// int audioMode)` (0x00284c68): constructs the sound system. In an in-charge construction it
/// wires and builds the `cSoundSys`, `cBankManager` and `cStreamSys` virtual bases; it always
/// builds the `cController` part, patches the three base vptrs (or copies and rebases the
/// not-in-charge vtables onto its stack frame), fills in the mixer/speech defaults, allocates
/// the 800-byte play-history array, loads the mixes and playlist, runs the speech initialisation
/// and loading-screen bank load, and returns `self` (whole incoming `a0`).
pub fn ssx_audio_system_ctor(
    c: &mut Cpu,
    self_: u64,
    in_charge: u64,
    max_banks: u64,
    max_streams: u64,
    heap: u64,
) -> R<u64> {
    let t = self_ as u32;
    with_stack(c, CTOR_FRAME, |c, frame| -> R<u64> {
        if in_charge != 0 {
            let stream = t.wrapping_add(A_STREAM_SYS_AT);
            let bank = t.wrapping_add(A_BANK_MGR_AT);
            let sound = t.wrapping_add(A_SOUND_SYS_AT);
            set_vbase(c, t, bank);
            set_vbase(c, t.wrapping_add(A_STREAM_SYS_AT), bank);
            set_vbase(c, t.wrapping_add(A_BANK_SOUND_SYS_PTR_AT), sound);
            set_vbase(c, t.wrapping_add(A_MUSIC_ROOT), stream);
            set_vbase(c, t.wrapping_add(A_SPEECH_PART), stream);

            call_full(c, SOUND_SYS_CTOR, [sx(sound), heap, 0, 0, 0, 0, 0, 0])?;
            let bank_obj = sx(vbase(c, t.wrapping_add(A_STREAM_SYS_AT)));
            call_full(
                c,
                BANK_MANAGER_CTOR,
                [bank_obj, 0, max_banks, heap, 0, 0, 0, 0],
            )?;
            let stream_obj = sx(vbase(c, t.wrapping_add(A_SPEECH_PART)));
            call_full(
                c,
                STREAM_SYS_CTOR,
                [stream_obj, 0, max_banks, max_streams, heap, 0, 0, 0],
            )?;
        }

        call_full(
            c,
            CONTROLLER_CTOR,
            [self_, 0, max_banks, max_streams, heap, 0, 0, 0],
        )?;
        if in_charge != 0 {
            // Every base is built: the links are the audio system's typed words from here on.
            adopt_vbases(c, t, &audio_vbase_offsets());
        }

        let sound = sound_sys(c, t);
        wr32(c, sound.wrapping_add(4), VT_SOUND_SYS);
        let bank = bank_manager(c, t);
        wr32(c, bank.wrapping_add(BM_MONITOR_VPTR), VT_BANK_MONITOR);
        let bank = bank_manager(c, t);
        wr32(c, bank.wrapping_add(BM_VPTR), VT_BANK_MANAGER);

        if in_charge == 0 {
            // g++ 2.95's not-in-charge vtable fix-up: copy and rebase the three vtables onto the
            // old frame's stack offsets, then point the object's vptrs at the copies.
            copy_qwords(c, VT_SOUND_SYS, frame.wrapping_add(FRAME_SOUND_VT), 4);
            let e1 = c.lhu(VT_SOUND_SYS.wrapping_add(8)) as u32;
            let e2 = c.lhu(VT_SOUND_SYS.wrapping_add(0x10)) as u32;
            let sound = sound_sys(c, t);
            wr32(c, sound.wrapping_add(4), frame.wrapping_add(FRAME_SOUND_VT));
            let base1 = sound.wrapping_sub(A_SOUND_SYS_AT);
            let delta1 = t.wrapping_sub(base1);
            c.sh(
                frame.wrapping_add(FRAME_SOUND_VT + 8),
                e1.wrapping_add(delta1) as u64,
            );
            c.sh(
                frame.wrapping_add(FRAME_SOUND_VT + 0x10),
                e2.wrapping_add(delta1) as u64,
            );

            copy_qwords(c, VT_BANK_MONITOR, frame.wrapping_add(FRAME_MONITOR_VT), 8);
            let m1 = c.lhu(VT_BANK_MONITOR.wrapping_add(8)) as u32;
            let m2 = c.lhu(VT_BANK_MONITOR.wrapping_add(0x10)) as u32;
            let m3 = c.lhu(VT_BANK_MONITOR.wrapping_add(0x18)) as u32;
            let m5 = c.lhu(VT_BANK_MONITOR.wrapping_add(0x28)) as u32;
            let m6 = c.lhu(VT_BANK_MONITOR.wrapping_add(0x30)) as u32;
            let bank = bank_manager(c, t);
            let base2 = bank.wrapping_sub(A_BANK_MGR_AT);
            let delta2 = t.wrapping_sub(base2);
            c.sh(
                frame.wrapping_add(FRAME_MONITOR_VT + 8),
                m1.wrapping_add(delta2) as u64,
            );
            c.sh(
                frame.wrapping_add(FRAME_MONITOR_VT + 0x10),
                m2.wrapping_add(delta2) as u64,
            );
            c.sh(
                frame.wrapping_add(FRAME_MONITOR_VT + 0x18),
                m3.wrapping_add(delta2) as u64,
            );
            c.sh(
                frame.wrapping_add(FRAME_MONITOR_VT + 0x28),
                m5.wrapping_add(delta2) as u64,
            );
            c.sh(
                frame.wrapping_add(FRAME_MONITOR_VT + 0x30),
                m6.wrapping_add(delta2) as u64,
            );
            wr32(
                c,
                bank.wrapping_add(BM_MONITOR_VPTR),
                frame.wrapping_add(FRAME_MONITOR_VT),
            );

            copy_qwords(c, VT_BANK_MANAGER, frame.wrapping_add(FRAME_BANK_VT), 7);
            let b1 = c.lhu(VT_BANK_MANAGER.wrapping_add(8)) as u32;
            c.sh(
                frame.wrapping_add(FRAME_BANK_VT + 8),
                b1.wrapping_add(delta2) as u64,
            );
            let bank = bank_manager(c, t);
            wr32(
                c,
                bank.wrapping_add(BM_VPTR),
                frame.wrapping_add(FRAME_BANK_VT),
            );
        }

        c.f[0] = 0x3f80_0000;
        with_audio(c, t, |a| {
            a.language_big_file = 0;
            a.grunt_patch_cycle = 0;
            a.pending_line_8422 = 0;
            a.pending_place_line = 0;
            a.pending_between_events_line = 0;
            a.pending_between_events_line2 = 0;
            a.pending_bonus_between_events_line = 0;
            a.pending_location_part_line = 0;
            a.pending_choice_line = 0;
            a.pending_peak_line_8378 = 0;
            a.pending_location_line = 0;
            a.song_announce_pending = 0;
            a.pending_line_8492 = 0;
            a.pending_peak_line_8491 = 0;
            a.rider_remark_pending = 0;
            a.first_time_on_peak = 0;
            a.scripted_dj_line = 0;
            a.uber_view_index = 0;
            a.stop_speech_on_resume = 0;
            a.play_history.head = 0;
            a.play_history.tail = 0;
        });
        wr32(c, t.wrapping_add(A_MUSIC_VPTR), VT_AUDIO_MUSIC);
        wr32(c, t.wrapping_add(A_SPEECH_VPTR), VT_AUDIO_SPEECH);
        wr32(c, t.wrapping_add(A_AUDIO_VPTR_0C), VT_AUDIO_MAIN);
        with_audio(c, t, |a| {
            a.front_end_dj_volume = f32::from_bits(0x3f80_0000);
            a.choice_line_first_time = 1;
            a.last_uber_level = -1;
            a.play_history.array_size = 200;
            a.speech_language = -1;
            a.unk_5764 = -1;
            a.line_8492_played = 1;
            a.peak_intro_done = 1;
            a.queued_between_events_pick = -1;
        });

        let history = call_full(
            c,
            OPERATOR_NEW,
            [800, u64::from(PLAY_HISTORY_TAG), 0, 0, 0, 0, 0, 0],
        )?;
        let one = f32::from_bits(0x3f80_0000);
        with_audio(c, t, |a| {
            a.play_history.array = history as u32;

            a.uber_spin_handle = -1;
            a.last_patch_rid = 0xffff_ffff;
            a.tone_handle = -1;
            a.in_big_challenge = 0;
            a.big_challenge_starting = 0;
        });

        c.f[0] = 0x3f80_0000;
        c.f[1] = c.f[0];
        with_audio(c, t, |a| {
            a.transport_track = 23;
            a.duck_stream = 3;
            a.rms_data_frame_rate = 60;
            a.last_mix = -1;
            a.play_intro_movie_with_dj = 1;
            a.audio_mode = heap as u32 as i32;
            a.avalanche_hit_index = -1;
            a.avalanche_instance_count = 0;
            a.radio_mode_id = 0;
            a.front_end_radio_mode_id = 0;
            a.radio_play_list = 0;
            a.in_transport = 0;
            a.race_music_on = 1;
            a.replay_music_started = 0;
            a.replay_song_playing = 0;
            a.last_playlist_song = -1;
            a.loading_loop_handle = -1;
            a.arcade_sfx = 0;
            a.dj_speech = 0;
            a.ducking = 0;
            a.duck_cur_value = one;
            a.duck_scale = one;
            a.stream_is_ducked = 0;
            a.audio_update_state = 0;
            a.valid_rms_data = 0;
            a.rms_step_frame = 1;
            a.jump_countdown = 0;
        });

        for k in 0..11usize {
            with_audio(c, t, |a| {
                a.duck_level[k] = one;
                a.mix_level[k] = one;
            });
        }

        let gp = c.g[GP][0] as u32;
        c.f[12] = c.bus.read32(gp.wrapping_add(GP_MASTER_VOLUME as u32));
        call_full(c, SET_CURR_VOLUME, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        with_audio(c, t, |a| a.preset = 0);
        call_full(c, SET_PRESET, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, READ_PLAY_LIST_NAMES, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            SELECT_PLAY_LIST,
            [
                self_,
                sx(t.wrapping_add(A_PLAY_LIST_NAME)),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        call_full(c, LOAD_MIXES, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, INIT_ATTACHED_SOUNDS, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            ADD_USER_DATA_CLIENT,
            [u64::from(HANDLE_USER_CHUNK), 0, 0, 0, 0, 0, 0, 0],
        )?;
        with_audio(c, t, |a| {
            a.sfx_paused = 0;
            a.audio_paused = 0;
        });

        for k in 0..2usize {
            with_audio(c, t, |a| {
                a.track_bank_loaded[k] = 0;
                a.track_bank_loaded_section[k] = -1;
            });
        }

        with_audio(c, t, |a| {
            a.boost_bar_previous_value = [0; 2];
            a.uber_sec_previous_value = [0; 2];
        });
        // The hit handles are cleared from the last down to the first.
        for k in (0..3usize).rev() {
            with_audio(c, t, |a| a.avalanche_hit_handles[k] = -1);
        }

        call_full(c, RESET_LIFT, [self_, 0, 0, 0, 0, 0, 0, 0])?;

        // The first-time-on-track flags are cleared from the last down to the first.
        for k in (0..23usize).rev() {
            with_audio(c, t, |a| a.first_time_on_track[k] = 0);
        }

        call_full(c, RESET_EVENT_RESULT, [self_, 1, 0, 0, 0, 0, 0, 0])?;
        call_full(c, OPEN_SPEECH_LANGUAGE, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        let speech = sx(t.wrapping_add(A_SPEECH_PART));
        call_full(c, SPCH_INIT, [speech, 0, 0, 0, 0, 0, 0, 0])?;
        let gain_ptr = call_full(c, GET_CURR_APPLIED_VOLUME_PTR, [self_, 4, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            SPEECH_CREATE_INSTANCE,
            [
                speech,
                0,
                0,
                u64::from(STR_CHAR),
                gain_ptr,
                1,
                0xffff_ffff_ffff_ffff,
                0,
            ],
        )?;
        call_full(c, LOAD_LOADING_SCREEN_BANK, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(self_)
    })
}

fn a_ssx_audio_system_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_ctor(
        c,
        crate::abi::arg64(c, 0),
        crate::abi::arg64(c, 1),
        crate::abi::arg64(c, 2),
        crate::abi::arg64(c, 3),
        crate::abi::arg64(c, 4),
    );
    done_v0_64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0028_4c68, a_ssx_audio_system_ctor, "SSXAudioSystem_ctor")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, fill};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2570;
    const MAGIC: u32 = 0x5e20_0048;

    const SELF: u32 = DATA + 0x10000;
    const ROOT: u32 = DATA + 0x20000;
    const BM: u32 = DATA + 0x20100;
    const SOUND_OBJ: u32 = DATA + 0x21000;
    const MONITOR: u32 = DATA + 0x21100;
    const ALLOC_OBJ: u32 = DATA + 0x22000;
    const RESULT_WORD: u32 = DATA + 0x23000;
    const OUTCOME_WORD: u32 = DATA + 0x23010;

    const CTRL: u32 = DATA + 0x30000;
    const COUNTER: u32 = CTRL;
    const UNWIND_AT: u32 = CTRL + 0x04;
    const GAIN_ANSWER: u32 = CTRL + 0x20;
    const CREATE_JOURNAL: u32 = CTRL + 0x4c0;
    const STREAM_SYS_T0_LOG: u32 = CTRL + 0x500;
    const CONTROLLER_T0_LOG: u32 = CTRL + 0x508;

    const SOUND_VTABLE: [u64; 4] = [
        0x1111_2222_0000_fff4,
        0x3333_4444_0000_fffc,
        0x5555_6666_0000_0008,
        0x7777_8888_0000_0004,
    ];
    const MONITOR_VTABLE: [u64; 8] = [
        0x0102_0304_0000_0000,
        0x1112_1314_0000_ffe8,
        0x2122_2324_0000_fff0,
        0x3132_3334_0000_000c,
        0x4142_4344_0000_0000,
        0x5152_5354_0000_ffe0,
        0x6162_6364_0000_0014,
        0x7172_7374_0000_0000,
    ];
    const BANK_VTABLE: [u64; 7] = [
        0x8182_8384_0000_0000,
        0x9192_9394_0000_ffdc,
        0xa1a2_a3a4_0000_0000,
        0xb1b2_b3b4_0000_0000,
        0xc1c2_c3c4_0000_0000,
        0xd1d2_d3d4_0000_0000,
        0xe1e2_e3e4_0000_0000,
    ];

    fn put_table(c: &mut Cpu, addr: u32, words: &[u64]) {
        for (i, &w) in words.iter().enumerate() {
            c.bus.write64(addr + 8 * i as u32, w);
        }
    }

    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n.wrapping_add(1));
        n
    }

    /// One fake per callee: gated by the module's word; off-gate falls back to the chained
    /// override (ultimately the generated body).
    macro_rules! fakes {
        ($(($fake:ident, $shard:ident, $slot:ident, $gen:ident, $addr:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($fake), ee::$shard::$gen);
                    }
                    dispatch(c, $addr);
                }
            )*
            fn install() {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ee::$shard::$slot),
                            $fake,
                            prev_cell($fake),
                        );
                    )*
                });
            }
        };
    }

    fakes!(
        (
            fake_002ade88,
            s08,
            OVERRIDE_002ADE88,
            f_002ade88__generated,
            SOUND_SYS_CTOR
        ),
        (
            fake_0028b9b8,
            s07,
            OVERRIDE_0028B9B8,
            f_0028b9b8__generated,
            BANK_MANAGER_CTOR
        ),
        (
            fake_002aa490,
            s08,
            OVERRIDE_002AA490,
            f_002aa490__generated,
            STREAM_SYS_CTOR
        ),
        (
            fake_002ab200,
            s08,
            OVERRIDE_002AB200,
            f_002ab200__generated,
            CONTROLLER_CTOR
        ),
        (
            fake_00317e30,
            s10,
            OVERRIDE_00317E30,
            f_00317e30__generated,
            OPERATOR_NEW
        ),
        (
            fake_00287700,
            s07,
            OVERRIDE_00287700,
            f_00287700__generated,
            SET_CURR_VOLUME
        ),
        (
            fake_00288f60,
            s07,
            OVERRIDE_00288F60,
            f_00288f60__generated,
            SET_PRESET
        ),
        (
            fake_00289470,
            s07,
            OVERRIDE_00289470,
            f_00289470__generated,
            READ_PLAY_LIST_NAMES
        ),
        (
            fake_00289520,
            s07,
            OVERRIDE_00289520,
            f_00289520__generated,
            SELECT_PLAY_LIST
        ),
        (
            fake_00287fc8,
            s07,
            OVERRIDE_00287FC8,
            f_00287fc8__generated,
            LOAD_MIXES
        ),
        (
            fake_00297f70,
            s08,
            OVERRIDE_00297F70,
            f_00297f70__generated,
            INIT_ATTACHED_SOUNDS
        ),
        (
            fake_003b5a28,
            s13,
            OVERRIDE_003B5A28,
            f_003b5a28__generated,
            ADD_USER_DATA_CLIENT
        ),
        (
            fake_002948a0,
            s07,
            OVERRIDE_002948A0,
            f_002948a0__generated,
            RESET_LIFT
        ),
        (
            fake_002a4590,
            s08,
            OVERRIDE_002A4590,
            f_002a4590__generated,
            RESET_EVENT_RESULT
        ),
        (
            fake_0029ed90,
            s08,
            OVERRIDE_0029ED90,
            f_0029ed90__generated,
            OPEN_SPEECH_LANGUAGE
        ),
        (
            fake_002b0ce0,
            s08,
            OVERRIDE_002B0CE0,
            f_002b0ce0__generated,
            SPCH_INIT
        ),
        (
            fake_00287968,
            s07,
            OVERRIDE_00287968,
            f_00287968__generated,
            GET_CURR_APPLIED_VOLUME_PTR
        ),
        (
            fake_002b0e60,
            s08,
            OVERRIDE_002B0E60,
            f_002b0e60__generated,
            SPEECH_CREATE_INSTANCE
        ),
        (
            fake_0028f700,
            s07,
            OVERRIDE_0028F700,
            f_0028f700__generated,
            LOAD_LOADING_SCREEN_BANK
        ),
    );

    fn dispatch(c: &mut Cpu, target: u32) {
        let n = next_call(c);
        let mut v0: u64 = 0;
        match target {
            SOUND_SYS_CTOR
            | BANK_MANAGER_CTOR
            | SET_CURR_VOLUME
            | SET_PRESET
            | READ_PLAY_LIST_NAMES
            | SELECT_PLAY_LIST
            | LOAD_MIXES
            | INIT_ATTACHED_SOUNDS
            | ADD_USER_DATA_CLIENT
            | RESET_LIFT
            | RESET_EVENT_RESULT
            | OPEN_SPEECH_LANGUAGE
            | SPCH_INIT
            | LOAD_LOADING_SCREEN_BANK => {}
            STREAM_SYS_CTOR => {
                c.bus.write64(STREAM_SYS_T0_LOG, c.g[T0][0]);
            }
            CONTROLLER_CTOR => {
                c.bus.write64(CONTROLLER_T0_LOG, c.g[T0][0]);
            }
            OPERATOR_NEW => {
                v0 = sx(ALLOC_OBJ);
            }
            GET_CURR_APPLIED_VOLUME_PTR => {
                v0 = c.bus.read64(GAIN_ANSWER);
            }
            SPEECH_CREATE_INSTANCE => {
                c.bus.write64(CREATE_JOURNAL, c.g[T0][0]);
                c.bus.write64(CREATE_JOURNAL + 8, c.g[T1][0]);
                c.bus.write64(CREATE_JOURNAL + 16, c.g[T2][0]);
            }
            _ => {}
        }
        c.g[V0][0] = v0;
        if n == rd32(c, UNWIND_AT) {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    // --- Fixtures and wrappers. ----------------------------------------------------------------

    fn record(c: &mut Cpu, ra: u32) {
        c.bus.write32(OUTCOME_WORD, if c.pc == ra { 1 } else { 2 });
        c.bus.write64(RESULT_WORD, c.g[V0][0]);
    }

    fn old_ctor(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        ee::s07::f_00284c68__generated(c);
        record(c, ra);
    }

    fn new_ctor(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_ssx_audio_system_ctor(c);
        record(c, ra);
    }

    fn ctor_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0028_4c68, 0);
        install();
        c.pc = 0x0028_4c68;
        c.g[RA][0] = sx(0x0040_0000 + 8 * (seed & 0x1ff));
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNTER, 0);
        let in_charge: u64 = match seed % 4 {
            0 => 0,
            1 => 1,
            2 => 1u64 << 32,
            _ => 0xffff_ffff_0000_0000,
        };
        let group = (seed / 4) % 16;
        let unwind = match group {
            1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            5 => 4,
            6 => 5,
            7 => 6,
            8 => 7,
            9 => 8,
            10 => 10,
            11 => 12,
            12 => 14,
            13 => 16,
            14 => 19,
            _ => u32::MAX,
        };
        c.bus.write32(UNWIND_AT, unwind);
        c.bus.write64(
            GAIN_ANSWER,
            (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32()),
        );
        c.bus
            .write32(GAME_GP.wrapping_add(GP_MASTER_VOLUME as u32), r.next_u32());
        put_table(c, VT_SOUND_SYS, &SOUND_VTABLE);
        put_table(c, VT_BANK_MONITOR, &MONITOR_VTABLE);
        put_table(c, VT_BANK_MANAGER, &BANK_VTABLE);
        fill(c, &mut r, SELF, 0x7780 / 4);
        if in_charge == 0 {
            fill(c, &mut r, ROOT, 4);
            fill(c, &mut r, BM, 0xb00 / 4);
            fill(c, &mut r, SOUND_OBJ, 8);
            fill(c, &mut r, MONITOR, 8);
            c.bus.write32(SELF + A_MUSIC_ROOT, ROOT);
            c.bus.write32(ROOT, BM);
            c.bus.write32(BM + BM_SOUND_SYS_PTR, SOUND_OBJ);
        }
        let self_ = if seed % 5 == 0 {
            (u64::from(r.next_u32()) << 32) | u64::from(SELF)
        } else {
            u64::from(SELF)
        };
        let max_banks = (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32());
        let max_streams = (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32());
        let heap = (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32());
        c.g[A0][0] = self_;
        c.g[A1][0] = in_charge;
        c.g[A2][0] = max_banks;
        c.g[A3][0] = max_streams;
        c.g[T0][0] = heap;
        // A not-in-charge construction finds its links typed on about half the seeds (an
        // in-charge one writes and adopts them itself).
        if in_charge == 0 && seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for w in [SELF + A_MUSIC_ROOT, ROOT, BM + BM_SOUND_SYS_PTR] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, w);
            }
        }
    }

    /// Branches: in-charge zero / one / high-half-only nonzero (whole-register test); the
    /// in-charge path constructs the three virtual bases and the controller, and the
    /// not-in-charge path copies and rebases the three vtables onto the old frame's offsets
    /// (the fixture fills the rodata tables with distinct deltas, including negative ones);
    /// the vptr patches and every scalar/array store; the 11-element duck/mix level loops;
    /// operator new's answer stored in the play-history array; the applied-volume getter's
    /// whole 64-bit result and the create-instance t0..t2 journal; every call unwinding at clock
    /// indices 0..19 (the non-call seeds leave none). Noncanonical whole args (self, maxBanks,
    /// maxStreams, heap) are preserved in the call log and t0 journals.
    #[test]
    fn ssx_audio_system_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            64,
            &|c, seed| ctor_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }
}
