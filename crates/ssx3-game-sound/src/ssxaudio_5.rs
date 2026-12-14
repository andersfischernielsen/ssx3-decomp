//! `src/sound/ssxAudio.cpp`, native (cluster n20, list `list-n20-sound-ssxaudio-5`):
//! the `cSSXAudio` constructor (`SSXAudioSystem_ctor`, 0x00284c68) and the world audio load
//! (`SSXAudioSystem_LoadWorldAudio`, 0x002862a8).
//!
//! The audio system and the objects it points at stay in guest RAM at their layout, through the
//! named offsets from `sound/ssxaudio.h` and the `cFileParser` layout (`sound/fileparser.h`).
//! The constructor's not-in-charge vtable copies are compatibility writes: g++ 2.95 stores
//! pointers to the copied and rebased tables in the object's vptr fields, so they live at the old
//! frame's offsets below `sp` (the typed body opens a frame of the old size, 0x130), with the
//! same content and rebased deltas as the old body. The world load's parser, `ext`, `key`, `name`,
//! `val` and `msg` buffers live in a scratch frame of the old size (0xad0) at the old offsets,
//! because the register-level parser calls and `strcpy`/`sprintf` read and write through them.
//!
//! Calls into every other function stay `call_ptr` calls by address with all eight argument
//! registers set explicitly (several arguments are whole 64-bit registers the old body forwards
//! untouched: the audio mode, heap, bank/stream counts, the `be` object and the applied-volume
//! pointer), so the call logs match the old bodies. `.lit4` constants and the `.data` strings
//! copied or passed by address are read from guest memory as the old bodies do.
//!
//! Not reproduced on purpose: cycle charges, register saves, the stale argument registers the
//! old bodies leave for callees that do not read them, the event timing of the three fixed
//! member-clear loops in the constructor beyond their old `event_due` back-edge checks (their
//! body writes no state in the first loop and fixed memory ranges in the others), and the
//! constructor's dead no-op loop (`l_284fc0`) with its 3 register-only iterations. The world
//! load's parser loops keep the old `event_due` back-edge checks. Kernel services: none.

use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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

const INIT_SOUND_LEVELS: u32 = 0x0028_8d18;
const ASYNC_INIT: u32 = 0x0028_a1e8;
const FILE_PARSER_CTOR: u32 = 0x002a_77f8;
const FILE_PARSER_FIND_SECTION: u32 = 0x002a_7bf8;
const FILE_PARSER_IS_EOF: u32 = 0x002a_7f90;
const FILE_PARSER_GET_NAME: u32 = 0x002a_7da0;
const FILE_PARSER_ASSIGN_STRING: u32 = 0x002a_7ff8;
const FILE_PARSER_FIND_NEXT_SECTION: u32 = 0x002a_7b08;
const FILE_PARSER_DTOR: u32 = 0x002a_7890;
const STRCASECMP: u32 = 0x0041_aa88;
const STRCMP: u32 = 0x0041_65a8;
const STRCPY: u32 = 0x0041_66f4;
const SPRINTF: u32 = 0x0041_7828;
const BANK_SYNC_LOAD: u32 = 0x0028_bc58;
const BANK_ALLOC_MEM: u32 = 0x0028_bda8;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const CROWD_SYS_INIT: u32 = 0x002a_6d78;
const LOAD_GRUNT_BANKS: u32 = 0x0029_f3f8;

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

/// `cSSXAudio` scalar and array fields (`sound/ssxaudio.h`).
const A_LANGUAGE_BIG_FILE: u32 = 0x5728;
const A_SPEECH_LANGUAGE: u32 = 0x572c;
const A_FRONT_END_DJ_VOLUME: u32 = 0x5730;
const A_GRUNT_PATCH_CYCLE: u32 = 0x5734;
const A_PENDING_LINE_8422: u32 = 0x5740;
const A_PENDING_PLACE_LINE: u32 = 0x5744;
const A_PENDING_BETWEEN_EVENTS_LINE: u32 = 0x574c;
const A_PENDING_BETWEEN_EVENTS_LINE2: u32 = 0x5750;
const A_PENDING_BONUS_BETWEEN_EVENTS_LINE: u32 = 0x5754;
const A_PENDING_LOCATION_PART_LINE: u32 = 0x5758;
const A_UNK_5764: u32 = 0x5764;
const A_PENDING_CHOICE_LINE: u32 = 0x5768;
const A_PENDING_PEAK_LINE_8378: u32 = 0x576c;
const A_PENDING_LOCATION_LINE: u32 = 0x5770;
const A_SONG_ANNOUNCE_PENDING: u32 = 0x5774;
const A_PENDING_LINE_8492: u32 = 0x577c;
const A_LINE_8492_PLAYED: u32 = 0x5780;
const A_PENDING_PEAK_LINE_8491: u32 = 0x5784;
const A_RIDER_REMARK_PENDING: u32 = 0x5788;
const A_FIRST_TIME_ON_PEAK: u32 = 0x578c;
const A_PEAK_INTRO_DONE: u32 = 0x5790;
const A_CHOICE_LINE_FIRST_TIME: u32 = 0x5794;
const A_QUEUED_BETWEEN_EVENTS_PICK: u32 = 0x5798;
const A_FIRST_TIME_ON_TRACK_END: u32 = 0x57f4;
const A_SCRIPTED_DJ_LINE: u32 = 0x5818;
const A_LAST_UBER_LEVEL: u32 = 0x581c;
const A_UBER_VIEW_INDEX: u32 = 0x5820;
const A_STOP_SPEECH_ON_RESUME: u32 = 0x5828;
const A_USED_BANK: u32 = 0x5838;
const A_NEXT_USED_BANK: u32 = 0x5878;
const A_SWAP_BASE_PATH: u32 = 0x587c;
const A_PLAY_HISTORY_SIZE: u32 = 0x597c;
const A_PLAY_HISTORY_ARRAY: u32 = 0x5980;
const A_PLAY_HISTORY_HEAD: u32 = 0x5984;
const A_PLAY_HISTORY_TAIL: u32 = 0x5988;
const A_SFX_PAUSED: u32 = 0x5fb0;
const A_AUDIO_PAUSED: u32 = 0x5fb4;
const A_LAST_PATCH_RID: u32 = 0x5fc0;
const A_TONE_HANDLE: u32 = 0x5fc8;
const A_IN_BIG_CHALLENGE: u32 = 0x5fd4;
const A_BIG_CHALLENGE_STARTING: u32 = 0x5fd8;
const A_UBER_SPIN_HANDLE: u32 = 0x5fdc;
const A_BOOST_BAR_PREVIOUS: u32 = 0x5fe0;
const A_UBER_SEC_PREVIOUS: u32 = 0x5fec;
const A_AVALANCHE_HIT_HANDLES: u32 = 0x6030;
const A_AVALANCHE_HIT_INDEX: u32 = 0x603c;
const A_AVALANCHE_INSTANCE_COUNT: u32 = 0x6040;
const A_RADIO_MODE_ID: u32 = 0x608c;
const A_FRONT_END_RADIO_MODE_ID: u32 = 0x6090;
const A_RADIO_PLAYLIST: u32 = 0x6098;
const A_PLAY_LIST_NAME: u32 = 0x60a4;
const A_JUMP_COUNTDOWN: u32 = 0x6250;
const A_IN_TRANSPORT: u32 = 0x6254;
const A_RACE_MUSIC_ON: u32 = 0x627c;
const A_TRANSPORT_TRACK: u32 = 0x6284;
const A_REPLAY_MUSIC_STARTED: u32 = 0x6294;
const A_REPLAY_SONG_PLAYING: u32 = 0x6298;
const A_LAST_PLAYLIST_SONG: u32 = 0x62a4;
const A_LOADING_LOOP_HANDLE: u32 = 0x62a8;
const A_AUDIO_MODE: u32 = 0x62b0;
const A_ARCADE_SFX: u32 = 0x62b4;
const A_DJ_SPEECH: u32 = 0x62b8;
const A_DUCKING: u32 = 0x63c0;
const A_DUCK_CUR_VALUE: u32 = 0x63d0;
const A_DUCK_STREAM: u32 = 0x63d4;
const A_DUCK_SCALE: u32 = 0x63d8;
const A_STREAM_IS_DUCKED: u32 = 0x63dc;
const A_DUCK_LEVEL: u32 = 0x6394;
const A_MIX_LEVEL: u32 = 0x63e4;
const A_LAST_MIX: u32 = 0x646c;
const A_PRESET: u32 = 0x6470;
const A_AUDIO_UPDATE_STATE: u32 = 0x6474;
const A_RMS_DATA_FRAME_RATE: u32 = 0x6c54;
const A_VALID_RMS_DATA: u32 = 0x6c58;
const A_RMS_STEP_FRAME: u32 = 0x6c60;
const A_TRACK_BANK_LOADED: u32 = 0x6c70;
const A_TRACK_BANK_LOADED_SECTION: u32 = 0x6c78;
const A_PLAY_INTRO_MOVIE_WITH_DJ: u32 = 0x6c88;

/// Guest strings and globals used by the world load.
const GAME_PATH_BYTE: u32 = 0x0053_5c11;
const STR_GLOBAL: u32 = 0x004a_3570;
const STR_BASEPATH: u32 = 0x0048_28c0;
const STR_MAIN: u32 = 0x004a_3580;
const STR_FORMAT: u32 = 0x004a_3588;
const STR_DATA_PREFIX: u32 = 0x004a_3590;
const STR_WORLD_WORD: u32 = 0x004a_35a0;
const STR_WORLD_SHORT: u32 = 0x004a_35a4;
const STR_EMPTY: u32 = 0x004a_35a8;
const STR_BOARD: u32 = 0x004a_35b0;
const STR_CROWD: u32 = 0x004a_35b8;
const STR_AUX: u32 = 0x004a_35c0;
const STR_TRICKY: u32 = 0x004a_35c8;
const STR_LAND: u32 = 0x004a_35d0;
const STR_SPUBOARD: u32 = 0x0048_28d0;
const STR_MOUNTAIN: u32 = 0x0048_28e0;
const STR_TRANSPORT: u32 = 0x0048_28f0;
/// `cSpeechSys_CreateInstance`'s name argument (`str_CHAR`).
const STR_CHAR: u32 = 0x004a_3568;
/// The `.lit4` constants the constructors load: the master volume at `gp - 0x4660`, the
/// world banks file pointer at `gp + 0x464` and `str_H` at `gp + 0x468`.
const GP_MASTER_VOLUME: i32 = -0x4660;
const GP_BANKS_INF: u32 = 0x464;
const GP_STR_H: u32 = 0x468;

/// The constructor's frame size and the offsets of its stack vtable copies.
const CTOR_FRAME: u32 = 0x130;
const FRAME_SOUND_VT: u32 = 0x000;
const FRAME_MONITOR_VT: u32 = 0x020;
const FRAME_BANK_VT: u32 = 0x060;

/// The world load's frame size and local buffer offsets.
const LOAD_FRAME: u32 = 0xad0;
const LOAD_EXT: u32 = 0x000;
const LOAD_KEY: u32 = 0x040;
const LOAD_PARSER: u32 = 0x0c0;
const LOAD_NAME: u32 = 0x8d0;
const LOAD_VAL: u32 = 0x950;
const LOAD_MSG: u32 = 0x9b0;
const LOAD_NAME_PTR_SLOT: u32 = 0xa20;
/// `cFileParser` fields relative to the parser object.
const PARSER_M_BASE_PTR: u32 = 0x04;
const PARSER_M_PTR: u32 = 0x08;
/// The world-load bank table keys and their bank slots.
const BANK_SLOTS: [(u32, u32); 9] = [
    (STR_MAIN, 0),
    (STR_BOARD, 1),
    (STR_SPUBOARD, 0x10),
    (STR_CROWD, 5),
    (STR_AUX, 6),
    (STR_TRICKY, 7),
    (STR_MOUNTAIN, 2),
    (STR_TRANSPORT, 4),
    (STR_LAND, 10),
];

// --- Helpers. ----------------------------------------------------------------------------------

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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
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
            wr32(c, t, bank);
            wr32(c, t.wrapping_add(A_STREAM_SYS_AT), bank);
            wr32(c, t.wrapping_add(A_BANK_SOUND_SYS_PTR_AT), sound);
            wr32(c, t.wrapping_add(A_MUSIC_ROOT), stream);
            wr32(c, t.wrapping_add(A_SPEECH_PART), stream);

            call_full(c, SOUND_SYS_CTOR, [sx(sound), heap, 0, 0, 0, 0, 0, 0])?;
            let bank_obj = c.lw(t.wrapping_add(A_STREAM_SYS_AT));
            call_full(
                c,
                BANK_MANAGER_CTOR,
                [bank_obj, 0, max_banks, heap, 0, 0, 0, 0],
            )?;
            let stream_obj = c.lw(t.wrapping_add(A_SPEECH_PART));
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

        let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
        let bank = rd32(c, root);
        let sound = rd32(c, bank.wrapping_add(BM_SOUND_SYS_PTR));
        wr32(c, sound.wrapping_add(4), VT_SOUND_SYS);
        let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
        let bank = rd32(c, root);
        wr32(c, bank.wrapping_add(BM_MONITOR_VPTR), VT_BANK_MONITOR);
        let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
        let bank = rd32(c, root);
        wr32(c, bank.wrapping_add(BM_VPTR), VT_BANK_MANAGER);

        if in_charge == 0 {
            // g++ 2.95's not-in-charge vtable fix-up: copy and rebase the three vtables onto the
            // old frame's stack offsets, then point the object's vptrs at the copies.
            copy_qwords(c, VT_SOUND_SYS, frame.wrapping_add(FRAME_SOUND_VT), 4);
            let e1 = c.lhu(VT_SOUND_SYS.wrapping_add(8)) as u32;
            let e2 = c.lhu(VT_SOUND_SYS.wrapping_add(0x10)) as u32;
            let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
            let bank = rd32(c, root);
            let sound = rd32(c, bank.wrapping_add(BM_SOUND_SYS_PTR));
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
            let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
            let bank = rd32(c, root);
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
            let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
            let bank = rd32(c, root);
            wr32(
                c,
                bank.wrapping_add(BM_VPTR),
                frame.wrapping_add(FRAME_BANK_VT),
            );
        }

        c.f[0] = 0x3f80_0000;
        for off in [
            A_LANGUAGE_BIG_FILE,
            A_GRUNT_PATCH_CYCLE,
            A_PENDING_LINE_8422,
            A_PENDING_PLACE_LINE,
            A_PENDING_BETWEEN_EVENTS_LINE,
            A_PENDING_BETWEEN_EVENTS_LINE2,
            A_PENDING_BONUS_BETWEEN_EVENTS_LINE,
            A_PENDING_LOCATION_PART_LINE,
            A_PENDING_CHOICE_LINE,
            A_PENDING_PEAK_LINE_8378,
            A_PENDING_LOCATION_LINE,
            A_SONG_ANNOUNCE_PENDING,
            A_PENDING_LINE_8492,
            A_PENDING_PEAK_LINE_8491,
            A_RIDER_REMARK_PENDING,
            A_FIRST_TIME_ON_PEAK,
            A_SCRIPTED_DJ_LINE,
            A_UBER_VIEW_INDEX,
            A_STOP_SPEECH_ON_RESUME,
            A_PLAY_HISTORY_HEAD,
            A_PLAY_HISTORY_TAIL,
        ] {
            wr32(c, t.wrapping_add(off), 0);
        }
        wr32(c, t.wrapping_add(A_MUSIC_VPTR), VT_AUDIO_MUSIC);
        wr32(c, t.wrapping_add(A_SPEECH_VPTR), VT_AUDIO_SPEECH);
        wr32(c, t.wrapping_add(A_AUDIO_VPTR_0C), VT_AUDIO_MAIN);
        wr32(c, t.wrapping_add(A_FRONT_END_DJ_VOLUME), 0x3f80_0000);
        wr32(c, t.wrapping_add(A_CHOICE_LINE_FIRST_TIME), 1);
        wr32(c, t.wrapping_add(A_LAST_UBER_LEVEL), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_PLAY_HISTORY_SIZE), 200);
        wr32(c, t.wrapping_add(A_SPEECH_LANGUAGE), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_UNK_5764), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_LINE_8492_PLAYED), 1);
        wr32(c, t.wrapping_add(A_PEAK_INTRO_DONE), 1);
        wr32(c, t.wrapping_add(A_QUEUED_BETWEEN_EVENTS_PICK), 0xffff_ffff);

        let history = call_full(
            c,
            OPERATOR_NEW,
            [800, u64::from(PLAY_HISTORY_TAG), 0, 0, 0, 0, 0, 0],
        )?;
        wr32(c, t.wrapping_add(A_PLAY_HISTORY_ARRAY), history as u32);

        wr32(c, t.wrapping_add(A_UBER_SPIN_HANDLE), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_LAST_PATCH_RID), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_TONE_HANDLE), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_IN_BIG_CHALLENGE), 0);
        wr32(c, t.wrapping_add(A_BIG_CHALLENGE_STARTING), 0);

        c.f[0] = 0x3f80_0000;
        c.f[1] = c.f[0];
        wr32(c, t.wrapping_add(A_TRANSPORT_TRACK), 23);
        wr32(c, t.wrapping_add(A_DUCK_STREAM), 3);
        wr32(c, t.wrapping_add(A_RMS_DATA_FRAME_RATE), 60);
        wr32(c, t.wrapping_add(A_LAST_MIX), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_PLAY_INTRO_MOVIE_WITH_DJ), 1);
        wr32(c, t.wrapping_add(A_AUDIO_MODE), heap as u32);
        wr32(c, t.wrapping_add(A_AVALANCHE_HIT_INDEX), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_AVALANCHE_INSTANCE_COUNT), 0);
        wr32(c, t.wrapping_add(A_RADIO_MODE_ID), 0);
        wr32(c, t.wrapping_add(A_FRONT_END_RADIO_MODE_ID), 0);
        c.sd(t.wrapping_add(A_RADIO_PLAYLIST), 0);
        wr32(c, t.wrapping_add(A_IN_TRANSPORT), 0);
        wr32(c, t.wrapping_add(A_RACE_MUSIC_ON), 1);
        wr32(c, t.wrapping_add(A_REPLAY_MUSIC_STARTED), 0);
        wr32(c, t.wrapping_add(A_REPLAY_SONG_PLAYING), 0);
        wr32(c, t.wrapping_add(A_LAST_PLAYLIST_SONG), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_LOADING_LOOP_HANDLE), 0xffff_ffff);
        wr32(c, t.wrapping_add(A_ARCADE_SFX), 0);
        wr32(c, t.wrapping_add(A_DJ_SPEECH), 0);
        wr32(c, t.wrapping_add(A_DUCKING), 0);
        wr32(c, t.wrapping_add(A_DUCK_CUR_VALUE), 0x3f80_0000);
        wr32(c, t.wrapping_add(A_DUCK_SCALE), 0x3f80_0000);
        wr32(c, t.wrapping_add(A_STREAM_IS_DUCKED), 0);
        wr32(c, t.wrapping_add(A_AUDIO_UPDATE_STATE), 0);
        wr32(c, t.wrapping_add(A_VALID_RMS_DATA), 0);
        wr32(c, t.wrapping_add(A_RMS_STEP_FRAME), 1);
        wr32(c, t.wrapping_add(A_JUMP_COUNTDOWN), 0);

        let mut duck_ptr = t.wrapping_add(A_DUCK_LEVEL);
        let mut mix_ptr = t.wrapping_add(A_MIX_LEVEL);
        for k in 0..11u32 {
            wr32(c, duck_ptr, 0x3f80_0000);
            wr32(c, mix_ptr, 0x3f80_0000);
            duck_ptr = duck_ptr.wrapping_add(4);
            mix_ptr = mix_ptr.wrapping_add(4);
            if k + 1 < 11 && crate::events::event_due(c) {
                crate::events::deliver_event_here(c, 0x0028_5070);
            }
        }

        let gp = c.g[GP][0] as u32;
        c.f[12] = c.bus.read32(gp.wrapping_add(GP_MASTER_VOLUME as u32));
        call_full(c, SET_CURR_VOLUME, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        wr32(c, t.wrapping_add(A_PRESET), 0);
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
        wr32(c, t.wrapping_add(A_SFX_PAUSED), 0);
        wr32(c, t.wrapping_add(A_AUDIO_PAUSED), 0);

        let mut loaded_ptr = t.wrapping_add(A_TRACK_BANK_LOADED);
        let mut section_ptr = t.wrapping_add(A_TRACK_BANK_LOADED_SECTION);
        let mut left = 1u32;
        loop {
            wr32(c, loaded_ptr, 0);
            left = left.wrapping_sub(1);
            wr32(c, section_ptr, 0xffff_ffff);
            loaded_ptr = loaded_ptr.wrapping_add(4);
            let more = (sx(left) as i64) >= 0;
            section_ptr = section_ptr.wrapping_add(4);
            if !more {
                break;
            }
            if crate::events::event_due(c) {
                crate::events::deliver_event_here(c, 0x0028_50f8);
            }
        }

        wr32(c, t.wrapping_add(A_BOOST_BAR_PREVIOUS), 0);
        let mut handle_ptr = t.wrapping_add(A_AVALANCHE_HIT_HANDLES + 8);
        wr32(c, t.wrapping_add(A_BOOST_BAR_PREVIOUS + 4), 0);
        wr32(c, t.wrapping_add(A_UBER_SEC_PREVIOUS), 0);
        wr32(c, t.wrapping_add(A_UBER_SEC_PREVIOUS + 4), 0);
        let mut left = 2u32;
        loop {
            wr32(c, handle_ptr, 0xffff_ffff);
            left = left.wrapping_sub(1);
            let more = (sx(left) as i64) >= 0;
            handle_ptr = handle_ptr.wrapping_sub(4);
            if !more {
                break;
            }
            if crate::events::event_due(c) {
                crate::events::deliver_event_here(c, 0x0028_5130);
            }
        }

        call_full(c, RESET_LIFT, [self_, 0, 0, 0, 0, 0, 0, 0])?;

        let mut track_ptr = t.wrapping_add(A_FIRST_TIME_ON_TRACK_END);
        let mut left = 0x16u32;
        loop {
            wr32(c, track_ptr, 0);
            left = left.wrapping_sub(1);
            let more = (sx(left) as i64) >= 0;
            track_ptr = track_ptr.wrapping_sub(4);
            if !more {
                break;
            }
            if crate::events::event_due(c) {
                crate::events::deliver_event_here(c, 0x0028_5160);
            }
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

// --- SSXAudioSystem_LoadWorldAudio. ------------------------------------------------------------

/// `void cSSXAudio_InGameLoad(cSSXAudio* self)` (0x002862a8): parses `banks.inf` (the GLOBAL
/// BASEPATH, then the WORLD section's keys and their `data/` + path + value bank names), queues
/// the MAIN, BOARD, SPUBOARD, CROWD, AUX, TRICKY, MOUNTAIN, TRANSPORT and LAND banks,
/// reserves slots 3 and 12, loads the crowd sounds for the race type and the grunt banks, marks
/// race music on and destroys the parser.
pub fn ssx_audio_system_load_world_audio(c: &mut Cpu, self_: u64) -> R<()> {
    let t = self_ as u32;
    with_stack(c, LOAD_FRAME, |c, frame| -> R<()> {
        let ext = frame.wrapping_add(LOAD_EXT);
        let key = frame.wrapping_add(LOAD_KEY);
        let parser = frame.wrapping_add(LOAD_PARSER);
        let name = frame.wrapping_add(LOAD_NAME);
        let val = frame.wrapping_add(LOAD_VAL);
        let msg = frame.wrapping_add(LOAD_MSG);

        let world_word = c.lw(STR_WORLD_WORD);
        c.sw(ext, world_word);
        let world_short = c.lhu(STR_WORLD_SHORT);
        c.sh(ext.wrapping_add(4), world_short);

        call_full(c, INIT_SOUND_LEVELS, [self_, 1, 0, 0, 0, 0, 0, 0])?;

        let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
        let queue = c.lw(root);
        call_full(c, ASYNC_INIT, [queue, 0, 0, 0, 0, 0, 0, 0])?;

        let used0 = c.lbu(STR_EMPTY) as u8;
        wr32(c, t.wrapping_add(A_NEXT_USED_BANK), 0);
        c.sb(t.wrapping_add(A_USED_BANK), u64::from(used0));
        let gp = c.g[GP][0] as u32;
        let banks_inf = c.lw(gp.wrapping_add(GP_BANKS_INF));
        call_full(
            c,
            FILE_PARSER_CTOR,
            [sx(parser), banks_inf, 0x100, 0, 0, 0, 0, 0],
        )?;

        let start = c.lw(parser.wrapping_add(PARSER_M_BASE_PTR));
        c.sw(parser.wrapping_add(PARSER_M_PTR), start);
        let found = call_full(
            c,
            FILE_PARSER_FIND_SECTION,
            [sx(parser), u64::from(STR_GLOBAL), 0, 0, 0, 0, 0, 0],
        )?;
        let mut restart = c.lw(parser.wrapping_add(PARSER_M_BASE_PTR)) as u32;
        if found != 0 {
            loop {
                let eof = call_full(c, FILE_PARSER_IS_EOF, [sx(parser), 0, 0, 0, 0, 0, 0, 0])?;
                let more = eof == 0;
                restart = c.lw(parser.wrapping_add(PARSER_M_BASE_PTR)) as u32;
                if !more {
                    break;
                }
                if crate::events::event_due(c) {
                    crate::events::deliver_event_here(c, 0x0028_6360);
                }
                let k = call_full(c, FILE_PARSER_GET_NAME, [sx(parser), 0, 0, 0, 0, 0, 0, 0])?;
                let cmp = call_full(
                    c,
                    STRCASECMP,
                    [k, u64::from(STR_BASEPATH), 0, 0, 0, 0, 0, 0],
                )?;
                if cmp == 0 {
                    call_full(
                        c,
                        FILE_PARSER_ASSIGN_STRING,
                        [sx(parser), u64::from(STR_BASEPATH), sx(key), 0, 0, 0, 0, 0],
                    )?;
                }
            }
        }

        wr32(c, frame.wrapping_add(LOAD_NAME_PTR_SLOT), name);
        let val_ptr = sx(val);
        let msg_ptr = sx(msg);
        wr32(c, parser.wrapping_add(PARSER_M_PTR), restart);

        'sections: loop {
            let section = call_full(
                c,
                FILE_PARSER_FIND_NEXT_SECTION,
                [sx(parser), 0, 0, 0, 0, 0, 0, 0],
            )?;
            if section == 0 {
                break 'sections;
            }
            if crate::events::event_due(c) {
                crate::events::deliver_event_here(c, 0x0028_63c0);
            }
            let cmp = call_full(c, STRCMP, [section, sx(ext), 0, 0, 0, 0, 0, 0])?;
            let name_ptr = c.lw(frame.wrapping_add(LOAD_NAME_PTR_SLOT));
            if cmp != 0 {
                continue 'sections;
            }
            call_full(c, STRCPY, [name_ptr, sx(key), 0, 0, 0, 0, 0, 0])?;
            let name_for_second = c.lw(frame.wrapping_add(LOAD_NAME_PTR_SLOT));
            call_full(
                c,
                STRCPY,
                [
                    sx(t.wrapping_add(A_SWAP_BASE_PATH)),
                    name_for_second,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let loaded_name = c.lw(frame.wrapping_add(LOAD_NAME_PTR_SLOT));

            loop {
                let eof = call_full(c, FILE_PARSER_IS_EOF, [sx(parser), 0, 0, 0, 0, 0, 0, 0])?;
                if eof != 0 {
                    break;
                }
                if crate::events::event_due(c) {
                    crate::events::deliver_event_here(c, 0x0028_63f0);
                }
                let k = call_full(c, FILE_PARSER_GET_NAME, [sx(parser), 0, 0, 0, 0, 0, 0, 0])?;
                call_full(
                    c,
                    FILE_PARSER_ASSIGN_STRING,
                    [
                        sx(parser),
                        u64::from(STR_BASEPATH),
                        loaded_name,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                let mut matched = None;
                for &(key_addr, slot) in BANK_SLOTS.iter() {
                    let cmp = call_full(c, STRCASECMP, [k, u64::from(key_addr), 0, 0, 0, 0, 0, 0])?;
                    if cmp == 0 {
                        matched = Some((key_addr, slot));
                        break;
                    }
                }
                if let Some((key_addr, slot)) = matched {
                    call_full(
                        c,
                        FILE_PARSER_ASSIGN_STRING,
                        [sx(parser), u64::from(key_addr), val_ptr, 0, 0, 0, 0, 0],
                    )?;
                    call_full(
                        c,
                        SPRINTF,
                        [
                            msg_ptr,
                            u64::from(STR_FORMAT),
                            u64::from(STR_DATA_PREFIX),
                            loaded_name,
                            val_ptr,
                            0,
                            0,
                            0,
                        ],
                    )?;
                    let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
                    let bank = c.lw(root);
                    call_full(
                        c,
                        BANK_SYNC_LOAD,
                        [bank, u64::from(slot), msg_ptr, 0, 0, 0, 0, 0],
                    )?;
                }
            }
        }

        let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
        let bank = c.lw(root);
        call_full(c, BANK_ALLOC_MEM, [bank, 3, 0x19000, 0, 0, 0, 0, 0])?;
        let root = rd32(c, t.wrapping_add(A_MUSIC_ROOT));
        let bank = c.lw(root);
        call_full(c, BANK_ALLOC_MEM, [bank, 0xc, 0x6a400, 0, 0, 0, 0, 0])?;
        let be = call_full(c, BE_GET_INSTANCE, [0, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
        let path_byte = c.lb(GAME_PATH_BYTE);
        let gp = c.g[GP][0] as u32;
        let str_h = c.lw(gp.wrapping_add(GP_STR_H));
        let mode = if path_byte == 2 { 2 } else { 1 };
        call_full(c, CROWD_SYS_INIT, [self_, str_h, sx(ext), mode, 5, 0, 0, 0])?;
        call_full(c, LOAD_GRUNT_BANKS, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        wr32(c, t.wrapping_add(A_RACE_MUSIC_ON), 1);
        call_full(c, FILE_PARSER_DTOR, [sx(parser), 2, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

fn a_ssx_audio_system_load_world_audio(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_load_world_audio(c, crate::abi::arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_4c68, a_ssx_audio_system_ctor, "SSXAudioSystem_ctor"),
    (
        0x0028_62a8,
        a_ssx_audio_system_load_world_audio,
        "SSXAudioSystem_LoadWorldAudio",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, DATA, GAME_GP};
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
    const COPY_MARKER: u32 = CTRL + 0x08;
    const FIND_GLOBAL: u32 = CTRL + 0x0c;
    const MATCH_GLOBAL: u32 = CTRL + 0x10;
    const MATCH_KEY: u32 = CTRL + 0x14;
    const START_WORD: u32 = CTRL + 0x18;
    const DTOR_ANSWER: u32 = CTRL + 0x1c;
    const GAIN_ANSWER: u32 = CTRL + 0x20;
    const BE_ANSWER: u32 = CTRL + 0x28;
    const IFACE_ANSWER: u32 = CTRL + 0x30;
    const EOF_N: u32 = CTRL + 0x40;
    const GETNAME_N: u32 = CTRL + 0x44;
    const NEXT_N: u32 = CTRL + 0x48;
    const STRCMP_N: u32 = CTRL + 0x4c;
    const SPRINTF_N: u32 = CTRL + 0x50;
    const ALLOC_N: u32 = CTRL + 0x54;
    const CROWD_N: u32 = CTRL + 0x58;
    const ISEOF_WORDS: u32 = CTRL + 0x100;
    const NEXT_WORDS: u32 = CTRL + 0x140;
    const STRCMP_WORDS: u32 = CTRL + 0x180;
    const SPRINTF_T0_LOG: u32 = CTRL + 0x400;
    const ALLOC_T0_LOG: u32 = CTRL + 0x440;
    const CROWD_T0_LOG: u32 = CTRL + 0x480;
    const CREATE_JOURNAL: u32 = CTRL + 0x4c0;
    const STREAM_SYS_T0_LOG: u32 = CTRL + 0x500;
    const CONTROLLER_T0_LOG: u32 = CTRL + 0x508;
    const NAME_POOL: u32 = DATA + 0x25000;
    const SECTION_POOL: u32 = DATA + 0x24000;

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

    fn next_for(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n.wrapping_add(1));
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
        (
            fake_00288d18,
            s07,
            OVERRIDE_00288D18,
            f_00288d18__generated,
            INIT_SOUND_LEVELS
        ),
        (
            fake_0028a1e8,
            s07,
            OVERRIDE_0028A1E8,
            f_0028a1e8__generated,
            ASYNC_INIT
        ),
        (
            fake_002a77f8,
            s08,
            OVERRIDE_002A77F8,
            f_002a77f8__generated,
            FILE_PARSER_CTOR
        ),
        (
            fake_002a7bf8,
            s08,
            OVERRIDE_002A7BF8,
            f_002a7bf8__generated,
            FILE_PARSER_FIND_SECTION
        ),
        (
            fake_002a7f90,
            s08,
            OVERRIDE_002A7F90,
            f_002a7f90__generated,
            FILE_PARSER_IS_EOF
        ),
        (
            fake_002a7da0,
            s08,
            OVERRIDE_002A7DA0,
            f_002a7da0__generated,
            FILE_PARSER_GET_NAME
        ),
        (
            fake_002a7ff8,
            s08,
            OVERRIDE_002A7FF8,
            f_002a7ff8__generated,
            FILE_PARSER_ASSIGN_STRING
        ),
        (
            fake_002a7b08,
            s08,
            OVERRIDE_002A7B08,
            f_002a7b08__generated,
            FILE_PARSER_FIND_NEXT_SECTION
        ),
        (
            fake_0041aa88,
            s15,
            OVERRIDE_0041AA88,
            f_0041aa88__generated,
            STRCASECMP
        ),
        (
            fake_004165a8,
            s15,
            OVERRIDE_004165A8,
            f_004165a8__generated,
            STRCMP
        ),
        (
            fake_004166f4,
            s15,
            OVERRIDE_004166F4,
            f_004166f4__generated,
            STRCPY
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            SPRINTF
        ),
        (
            fake_0028bc58,
            s07,
            OVERRIDE_0028BC58,
            f_0028bc58__generated,
            BANK_SYNC_LOAD
        ),
        (
            fake_0028bda8,
            s07,
            OVERRIDE_0028BDA8,
            f_0028bda8__generated,
            BANK_ALLOC_MEM
        ),
        (
            fake_0014dc80,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            BE_GET_INSTANCE
        ),
        (
            fake_0014dd58,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            BE_GET_INTERFACE
        ),
        (
            fake_002a6d78,
            s08,
            OVERRIDE_002A6D78,
            f_002a6d78__generated,
            CROWD_SYS_INIT
        ),
        (
            fake_0029f3f8,
            s08,
            OVERRIDE_0029F3F8,
            f_0029f3f8__generated,
            LOAD_GRUNT_BANKS
        ),
        (
            fake_002a7890,
            s08,
            OVERRIDE_002A7890,
            f_002a7890__generated,
            FILE_PARSER_DTOR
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
            INIT_SOUND_LEVELS | ASYNC_INIT | BANK_SYNC_LOAD | LOAD_GRUNT_BANKS => {}
            FILE_PARSER_CTOR => {
                let parser = c.g[A0][0] as u32;
                wr32(
                    c,
                    parser.wrapping_add(PARSER_M_BASE_PTR),
                    rd32(c, START_WORD),
                );
            }
            FILE_PARSER_FIND_SECTION => {
                v0 = u64::from(rd32(c, FIND_GLOBAL) & 1);
            }
            FILE_PARSER_IS_EOF => {
                let i = next_for(c, EOF_N) & 15;
                v0 = u64::from(rd32(c, ISEOF_WORDS + 4 * i) & 1);
            }
            FILE_PARSER_GET_NAME => {
                let i = next_for(c, GETNAME_N) & 15;
                v0 = sx(NAME_POOL + 8 * i);
            }
            FILE_PARSER_ASSIGN_STRING => {
                let out = c.g[A2][0] as u32;
                wr32(c, out, rd32(c, START_WORD));
            }
            FILE_PARSER_FIND_NEXT_SECTION => {
                let i = next_for(c, NEXT_N) & 15;
                let w = rd32(c, NEXT_WORDS + 4 * i);
                v0 = if w == 0 { 0 } else { sx(w) };
            }
            STRCASECMP => {
                let a1 = c.g[A1][0] as u32;
                let eq = if a1 == STR_BASEPATH {
                    rd32(c, MATCH_GLOBAL) != 0
                } else {
                    let wanted = rd32(c, MATCH_KEY);
                    wanted != 0 && a1 == wanted
                };
                v0 = if eq { 0 } else { 1 };
            }
            STRCMP => {
                let i = next_for(c, STRCMP_N) & 15;
                v0 = u64::from(rd32(c, STRCMP_WORDS + 4 * i) & 1);
            }
            STRCPY => {
                let dst = c.g[A0][0] as u32;
                wr32(c, dst, rd32(c, COPY_MARKER));
                v0 = sx(dst);
            }
            SPRINTF => {
                let i = next_for(c, SPRINTF_N) & 15;
                wr32(c, SPRINTF_T0_LOG + 4 * i, c.g[T0][0] as u32);
            }
            BANK_ALLOC_MEM => {
                let i = next_for(c, ALLOC_N) & 7;
                c.bus.write64(ALLOC_T0_LOG + 8 * i, c.g[T0][0]);
            }
            BE_GET_INSTANCE => {
                v0 = c.bus.read64(BE_ANSWER);
            }
            BE_GET_INTERFACE => {
                v0 = c.bus.read64(IFACE_ANSWER);
            }
            CROWD_SYS_INIT => {
                let i = next_for(c, CROWD_N) & 7;
                c.bus.write64(CROWD_T0_LOG + 8 * i, c.g[T0][0]);
            }
            FILE_PARSER_DTOR => {
                v0 = sx(rd32(c, DTOR_ANSWER));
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

    fn old_load(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        ee::s07::f_002862a8__generated(c);
        record(c, ra);
    }

    fn new_load(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_ssx_audio_system_load_world_audio(c);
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

    fn load_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0028_62a8, 0);
        install();
        c.pc = 0x0028_62a8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * (seed & 0x1ff));
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNTER, 0);
        let p = seed % 16;
        let group = seed / 16;
        let unwind = match group {
            0 => u32::MAX,
            1 => 0,
            2 => 3,
            3 => 7,
            4 => 10,
            5 => 14,
            _ => 21,
        };
        c.bus.write32(UNWIND_AT, unwind);
        for i in 0..16u32 {
            wr32(c, ISEOF_WORDS + 4 * i, 1);
            wr32(c, NEXT_WORDS + 4 * i, 0);
            wr32(c, STRCMP_WORDS + 4 * i, 1);
        }
        wr32(c, FIND_GLOBAL, 0);
        wr32(c, MATCH_GLOBAL, 0);
        wr32(c, MATCH_KEY, 0);
        wr32(c, START_WORD, r.next_u32() | 1);
        wr32(c, COPY_MARKER, r.next_u32());
        wr32(c, DTOR_ANSWER, r.next_u32());
        c.bus.write64(
            BE_ANSWER,
            (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32()),
        );
        c.bus.write64(
            IFACE_ANSWER,
            (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32()),
        );

        let sec1 = SECTION_POOL;
        let sec2 = SECTION_POOL + 0x40;
        match p {
            0 => {}
            1 => {
                wr32(c, FIND_GLOBAL, 1);
            }
            2 => {
                wr32(c, FIND_GLOBAL, 1);
                wr32(c, ISEOF_WORDS, 0);
                wr32(c, MATCH_GLOBAL, 1);
            }
            3 => {
                wr32(c, FIND_GLOBAL, 1);
                wr32(c, ISEOF_WORDS, 0);
                wr32(c, ISEOF_WORDS + 4, 0);
            }
            4 => {
                wr32(c, NEXT_WORDS, sec1);
                wr32(c, STRCMP_WORDS, 0);
            }
            5 => {
                wr32(c, NEXT_WORDS, sec1);
                wr32(c, NEXT_WORDS + 4, sec2);
                wr32(c, STRCMP_WORDS, 1);
                wr32(c, STRCMP_WORDS + 4, 0);
                wr32(c, ISEOF_WORDS, 0);
                wr32(c, MATCH_KEY, STR_MAIN);
            }
            6..=13 => {
                let keys = [
                    STR_BOARD,
                    STR_SPUBOARD,
                    STR_CROWD,
                    STR_AUX,
                    STR_TRICKY,
                    STR_MOUNTAIN,
                    STR_TRANSPORT,
                    STR_LAND,
                ];
                wr32(c, NEXT_WORDS, sec1);
                wr32(c, STRCMP_WORDS, 0);
                wr32(c, ISEOF_WORDS, 0);
                wr32(c, MATCH_KEY, keys[(p - 6) as usize]);
            }
            14 => {
                wr32(c, NEXT_WORDS, sec1);
                wr32(c, STRCMP_WORDS, 0);
                wr32(c, ISEOF_WORDS, 0);
                wr32(c, ISEOF_WORDS + 4, 0);
                wr32(c, MATCH_KEY, 0);
            }
            _ => {
                wr32(c, FIND_GLOBAL, 1);
                wr32(c, ISEOF_WORDS, 0);
                wr32(c, ISEOF_WORDS + 4, 0);
                wr32(c, MATCH_GLOBAL, 1);
                wr32(c, NEXT_WORDS, sec1);
                wr32(c, NEXT_WORDS + 4, sec2);
                wr32(c, STRCMP_WORDS, 1);
                wr32(c, STRCMP_WORDS + 4, 0);
                wr32(c, ISEOF_WORDS + 12, 0);
                wr32(c, ISEOF_WORDS + 16, 0);
                wr32(c, ISEOF_WORDS + 20, 1);
                wr32(c, MATCH_KEY, STR_CROWD);
            }
        }

        let path_byte: u8 = if seed % 3 == 0 {
            2
        } else {
            [0u8, 1, 0xfe, 0x7f][((seed / 3) % 4) as usize]
        };
        c.bus.write8(GAME_PATH_BYTE, path_byte);
        c.bus.write32(STR_WORLD_WORD, r.next_u32());
        c.bus.write16(STR_WORLD_SHORT, r.next_u32() as u16);
        c.bus.write8(STR_EMPTY, r.next_u32() as u8);
        c.bus.write32(
            GAME_GP.wrapping_add(GP_BANKS_INF),
            NAME_POOL + 0x800 + 0x10 * (seed % 8),
        );
        c.bus.write32(
            GAME_GP.wrapping_add(GP_STR_H),
            NAME_POOL + 0x900 + 0x10 * (seed % 8),
        );
        fill(c, &mut r, SELF + 0x100, 8);
        fill(c, &mut r, SELF + A_USED_BANK, 0x48 / 4);
        fill(c, &mut r, SELF + A_RACE_MUSIC_ON - 4, 3);
        c.bus.write32(SELF + A_MUSIC_ROOT, ROOT);
        c.bus.write32(ROOT, BM);
        let self_ = if seed % 5 == 0 {
            (u64::from(r.next_u32()) << 32) | u64::from(SELF)
        } else {
            u64::from(SELF)
        };
        c.g[A0][0] = self_;
    }

    /// Branches: the GLOBAL section absent / present and immediately EOF / with matching and
    /// non-matching BASEPATH keys; the WORLD section list empty, a mismatch section followed by
    /// a matching one, a matching section with an empty key loop; every bank key (MAIN, BOARD,
    /// SPUBOARD, CROWD, AUX, TRICKY, MOUNTAIN, TRANSPORT, LAND), a non-matching key and two
    /// keys in one section; the race-path byte 2 versus other values (CrowdSys_Init 2 vs 1);
    /// every call unwinding at indices 0, 3, 7, 10, 14, 21; noncanonical whole args and the
    /// whole 64-bit `be`/interface answers forwarded.
    #[test]
    fn ssx_audio_system_load_world_audio_boundary() {
        fakes::boundary_mapped(
            old_load,
            new_load,
            96,
            &|c, seed| load_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }
}
