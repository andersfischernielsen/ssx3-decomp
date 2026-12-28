//! `soundsys_23` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-23`):
//! `SSXAudioSystem_PlayGroundWallHitSound`, `SSXAudioSystem_OnRiderReset`,
//! `SSXAudioSystem_LoadTriggerBank`, `SSXAudioSystem_EmptyTriggerUpdate` and
//! `SSXAudioSystem_OnStartLight`.
//!
//! The audio system is a typed object (`ssx3_game_base::audio::SsxAudio`): its named fields (the
//! bank and patch tables, the boost reference, the song and music-gate words) are read through
//! `read_audio`, and the play options' and bank manager's named words the push block reaches
//! through the manager pointer by offset through `soundsys_20::mgr_word`/`opts_word`. The push
//! queue's monitor pointer (`sys+0`) and the held sound-manager reference (`sys+0x118`,
//! `*(sys+0x118)` = the root monitor it points at) are typed virtual-base words (`audio_vbase`,
//! `vbase`); the vptrs, the queue records/parameter tables and the music object stay guest bytes (the rider's fields go through `read_rider`). Every guest call stays a
//! `gcall` by address so the call logs match the generated bodies' (including the six-word
//! `SSXAudioSystem_TrackSound` call and the five-word `SSXAudioSystem_PlayMusic` call).
//!
//! Floats: `PlayGroundWallHitSound` sets the raw `100.0f` / `-1.0f` words for `f12` / `f13`
//! before `SndPlayParams_SetRadiusVanish`, and `OnStartLight` sets `2.0f` for `MusicPlayer_FadeOut`;
//! no FPU arithmetic happens here.
//!
//! `SSXAudioSystem_LoadTriggerBank` (0x29b818) is native: the bank path is formatted by the
//! owned `sprintf` (`ssx3_game_sys::printf::sprintf_guest_format`, `"%s%s%s%s"` over the guest
//! strings `data/`, `sys+0x587c`, `name` and `.bnk`) into a Rust byte vector; only the single
//! `SndBankMan_LoadBankAsync` (0x28bd10) call gets a `with_stack` buffer that typed code filled
//! (the accepted bridge). No legacy callee writes that scratch and no typed code reads it back.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the `v0`/`v1`
//! leftovers of void functions, and stale argument registers left for callees that do not read
//! them. Kernel services: none (all calls are guest calls).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::soundsys_20::{mgr_word, opts_word, set_mgr_word};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::vbase::vbase;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SSX_AUDIO_IS_TRACKED_SOUND_PLAYING: u32 = 0x0029_5028;
const MEMSET: u32 = 0x0041_6210;
const SSX_AUDIO_GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const SND_PLAY_PARAMS_SET_RADIUS_VANISH: u32 = 0x002a_9988;
const SSX_AUDIO_GET_RIDER_LISTENER_INDEX: u32 = 0x0028_8a20;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const SSX_AUDIO_TRACK_SOUND: u32 = 0x0029_5628;

const SSX_AUDIO_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const SSX_AUDIO_STOP_WIPEOUT_LOOP: u32 = 0x0029_6e20;
const SSX_AUDIO_STOP_WIPEOUT_LOOP2: u32 = 0x0029_7438;
const SSX_AUDIO_STOP_BOOST_SOUND: u32 = 0x0029_92d8;
const SSX_AUDIO_FIND_RIDER: u32 = 0x0028_5d98;
const SSX_AUDIO_RESET_MUSIC_FADE_IN: u32 = 0x0028_f108;

const STRCMP: u32 = 0x0041_65a8;
const SND_BANK_UNLOAD: u32 = 0x0028_bce8;
const STRCPY: u32 = 0x0041_66f4;
#[cfg(test)]
const SPRINTF: u32 = 0x0041_7828;
const SND_BANK_LOAD_ASYNC: u32 = 0x0028_bd10;

const MUSIC_PLAYER_GET_SONG_TAG: u32 = 0x002b_49e0;
const MUSIC_PLAYER_FADE_OUT: u32 = 0x002b_3d48;
const SSX_AUDIO_SELECT_RANDOM_SONG: u32 = 0x0028_d488;
const SSX_AUDIO_PLAY_MUSIC: u32 = 0x0028_cf98;
const MUSIC_PLAYER_PAUSE: u32 = 0x002b_3a70;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem`: the push-queue monitor (`+0`), the push-bank and push-sample tables
/// (`+4` / `+8`), the held sound-manager reference (`+0x118`) and the countdown/music fields of
/// `OnStartLight` (`+0x530`, `+0x59e4`, `+0x627c`), plus the trigger-bank slot (`+0x5838`) and
/// path prefix (`+0x587c`).
#[cfg(test)]
const SELF_MGR: u32 = 0x0000;
#[cfg(test)]
const SELF_BANK_TABLE: u32 = 0x0004;
#[cfg(test)]
const SELF_SAMPLE_TABLE: u32 = 0x0008;
const SELF_HOLDER: u32 = 0x0118;
#[cfg(test)]
const SELF_SONG_ACTIVE: u32 = 0x0530;
#[cfg(test)]
const SELF_BOOST_ACTIVE: u32 = 0x59e4;
const SELF_BANK_NAME: u32 = 0x5838;
const SELF_PATH_PREFIX: u32 = 0x587c;
#[cfg(test)]
const SELF_MUSIC_GATE: u32 = 0x627c;

/// The monitor/queue fields shared by the push entry: the inline queue at `+0x1d8`, the current
/// slot (`+0x1f4`), the 24-byte template (`+0x1dc`), the inline target/source array (`+0x1fc`),
/// the gain pointer table (`+0x214`), the listener table (`+0x23c`), the duration (`+0x260`) and
/// the queue table pointers.
const MGR_SUB: u32 = 0x1d8;
const MGR_CUR: u32 = 0x1f4;
const MGR_TGT: u32 = 0x1fc;
const MGR_TEMPLATE: u32 = 0x1dc;
const MGR_GAIN: u32 = 0x214;
const MGR_LISTENER: u32 = 0x23c;
const MGR_DURATION: u32 = 0x260;
const MGR_BANK_TABLE: u32 = 0xacc;

const SUB_RECORDS: u32 = 0x20;
const SUB_34: u32 = 0x34;
const SUB_38: u32 = 0x38;
const SUB_3C: u32 = 0x3c;
const SUB_60: u32 = 0x60;
const SUB_64: u32 = 0x64;
const SUB_68: u32 = 0x68;
const SUB_6C: u32 = 0x6c;
const SUB_70: u32 = 0x70;
const SUB_74: u32 = 0x74;
const SUB_78: u32 = 0x78;
const SUB_7C: u32 = 0x7c;
const SUB_80: u32 = 0x80;
const SUB_84: u32 = 0x84;
const SUB_SLOTS: u32 = 0x40;

/// `Rider` fields used here: the human/local flags, the sound source pointer holder and the
/// view object's position word referenced by index `0x110`.
const RIDER_SOURCE: u32 = 0x110;

/// `.rodata`: the empty bank name byte read while clearing the current bank name, and the
/// format pieces passed to `sprintf`.
const EMPTY_NAME: u32 = 0x004a_35a8;
const PATH_FORMAT: u32 = 0x0048_2dc8;
const DATA_PREFIX: u32 = 0x004a_3590;
const BNK_SUFFIX: u32 = 0x004a_36c8;

/// The raw `f12`/`f13` words: `100.0f`, `-1.0f` and `2.0f`.
const RADIUS_100: u32 = 0x42c8_0000;
const MINUS_ONE: u32 = 0xbf80_0000;
const FADE_TWO: u32 = 0x4000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `table[cur] = value` for the queue's per-slot tables: the current slot is re-read from
/// `mgr+0x1f4` and the table base from `queue+off` on every store.
fn queue_store(c: &mut Cpu, mgr: u32, queue: u32, off: u32, shift: u32, field: u32, value: u32) {
    let cur = mgr_word(c, mgr, MGR_CUR);
    let base = opts_word(c, queue, off);
    let at = base
        .wrapping_add(cur.wrapping_shl(shift))
        .wrapping_add(field);
    wr32(c, at, value);
}

/// The pushed-voice entry shared by `PlayGroundWallHitSound` (sample 0x36), `OnRiderReset`
/// (0x7b) and `OnStartLight` (0x4e): increment the push count, copy the 24-byte template into
/// the ring record, zero the target and parameter tables, memset the 8-byte slot, fill the
/// entry parameters and record bank 0 / `sample` in the system's push arrays. Each table store
/// re-reads the current count and table pointer at its original point.
fn push_voice_entry(c: &mut Cpu, self_: u32, sample: u32) -> R<()> {
    let mgr = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let queue = mgr.wrapping_add(MGR_SUB);

    let cur_old = mgr_word(c, mgr, MGR_CUR);
    set_mgr_word(c, mgr, MGR_CUR, cur_old.wrapping_add(1));

    // Template copy: read all three unaligned qwords, then store them into the ring record.
    let cur = mgr_word(c, mgr, MGR_CUR);
    let records = opts_word(c, queue, SUB_RECORDS);
    let record = records.wrapping_add(cur.wrapping_mul(0x18));
    let w0 = Addr(mgr.wrapping_add(MGR_TEMPLATE)).read_u64_unaligned(c);
    let w1 = Addr(mgr.wrapping_add(MGR_TEMPLATE + 8)).read_u64_unaligned(c);
    let w2 = Addr(mgr.wrapping_add(MGR_TEMPLATE + 16)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, w0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(record.wrapping_add(16)).write_u64_unaligned(c, w2);

    // The inline target array at mgr+0x1fc.
    let cur = mgr_word(c, mgr, MGR_CUR);
    set_mgr_word(c, mgr, cur.wrapping_shl(2).wrapping_add(MGR_TGT), 0);

    queue_store(c, mgr, queue, SUB_34, 2, 0, 0);

    // table38[cur] = the signed first byte of the copied record.
    let cur = mgr_word(c, mgr, MGR_CUR);
    let records2 = opts_word(c, queue, SUB_RECORDS);
    let table38 = opts_word(c, queue, SUB_38);
    let record2 = records2.wrapping_add(cur.wrapping_mul(0x18));
    let first_byte = c.lb(record2) as u32;
    wr32(c, table38.wrapping_add(cur.wrapping_shl(2)), first_byte);

    queue_store(c, mgr, queue, SUB_3C, 2, 0, 0);

    // memset(&queue->slots[count], 0, 8).
    let cur = mgr_word(c, mgr, MGR_CUR);
    let slot = queue
        .wrapping_add(cur.wrapping_shl(3))
        .wrapping_add(SUB_SLOTS);
    // The slot is a play-option callback (a named field): lent to the memset.
    let _ = c.lend_at(&[slot], |c| gcall(c, MEMSET, [slot, 0, 8]))?;

    queue_store(c, mgr, queue, SUB_60, 2, 0, 0);
    queue_store(c, mgr, queue, SUB_64, 2, 0, 0);
    queue_store(c, mgr, queue, SUB_68, 2, 0, 0);
    queue_store(c, mgr, queue, SUB_6C, 2, 0, 0);
    queue_store(c, mgr, queue, SUB_70, 4, 4, 0);
    queue_store(c, mgr, queue, SUB_70, 4, 0, 0x64);
    queue_store(c, mgr, queue, SUB_70, 4, 8, 0x5a);
    queue_store(c, mgr, queue, SUB_70, 4, 0xc, 0x32);
    queue_store(c, mgr, queue, SUB_74, 2, 0, 0);
    queue_store(c, mgr, queue, SUB_80, 2, 0, 0);
    queue_store(c, mgr, queue, SUB_84, 2, 0, 0);
    queue_store(c, mgr, queue, SUB_78, 2, 0, 0x7f);
    queue_store(c, mgr, queue, SUB_7C, 2, 0, 1);

    // pushBank[count] = 0; pushSample[count] = sample (the monitor is re-read from self).
    let mgr_b = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let bank_table = read_audio(c, self_, |a| a.bank_sys_bank);
    let cur = mgr_word(c, mgr_b, MGR_CUR);
    wr32(c, bank_table.wrapping_add(cur.wrapping_shl(2)), 0);
    let mgr_s = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let sample_table = read_audio(c, self_, |a| a.bank_sys_patch);
    let cur = mgr_word(c, mgr_s, MGR_CUR);
    wr32(c, sample_table.wrapping_add(cur.wrapping_shl(2)), sample);
    Ok(())
}

/// Store `GetChannelGainPtr`'s answer into the root monitor's gain table: the holder
/// (`sys+0x118`) is captured before the call, the root monitor is read from it afterwards, then
/// the current slot and gain table pointer are read from the root.
fn store_gain(c: &mut Cpu, holder: u32, gain: u32) {
    let root = vbase(c, holder);
    let cur = mgr_word(c, root, MGR_CUR);
    let gain_table = mgr_word(c, root, MGR_GAIN);
    wr32(c, gain_table.wrapping_add(cur.wrapping_shl(2)), gain);
}

// --- SSXAudioSystem_PlayGroundWallHitSound. ----------------------------------------------------

/// `void SSXAudioSystem_PlayGroundWallHitSound(SSXAudioSystem* self, Rider* rider)`
/// (0x2989a8): for a human, local rider (+0x874 set, +0x87c > 0) that has no wall-hit sound
/// tracked yet (`IsTrackedSoundPlaying(self, 6, 0)`), pushes the wall-hit voice (sample 0x36)
/// onto the push queue, sets its gain channel (5), radius 100 / vanish -1, listener index and
/// source pointer, plays it and tracks it (`TrackSound(self, 6, handle, duration + 0x32, 0, 0)`).
pub fn ssx_audio_system_play_ground_wall_hit_sound(c: &mut Cpu, self_: u32, rider: u32) -> R<()> {
    let (human, local) = read_rider(c, rider, |x| (x.is_human, x.is_local));
    if human != 0 && local != 0 {
        let _ = gcall(c, SSX_AUDIO_IS_TRACKED_SOUND_PLAYING, [self_, 6, 0])?;
        if c.g[V0][0] == 0 {
            push_voice_entry(c, self_, 0x36)?;

            let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
            let gain = gcall(c, SSX_AUDIO_GET_CHANNEL_GAIN_PTR, [self_, 5, 0])?;
            c.f[12] = RADIUS_100;
            c.f[13] = MINUS_ONE;
            store_gain(c, holder, gain);

            let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
            let root = vbase(c, holder);
            let _ = gcall(
                c,
                SND_PLAY_PARAMS_SET_RADIUS_VANISH,
                [root.wrapping_add(MGR_SUB)],
            )?;

            let holder_l = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
            let listener = gcall(c, SSX_AUDIO_GET_RIDER_LISTENER_INDEX, [self_, rider])?;
            let root_l = vbase(c, holder_l);
            let cur_l = mgr_word(c, root_l, MGR_CUR);
            let listener_table = mgr_word(c, root_l, MGR_LISTENER);
            wr32(
                c,
                listener_table.wrapping_add(cur_l.wrapping_shl(2)),
                listener,
            );

            let holder_s = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
            let root_s = vbase(c, holder_s);
            let cur_s = mgr_word(c, root_s, MGR_CUR);
            set_mgr_word(
                c,
                root_s,
                cur_s.wrapping_shl(2).wrapping_add(MGR_TGT),
                rider.wrapping_add(RIDER_SOURCE),
            );

            let handle = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [self_])?;
            let holder_t = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
            let root_t = vbase(c, holder_t);
            let duration = mgr_word(c, root_t, MGR_DURATION);
            let _ = gcall(
                c,
                SSX_AUDIO_TRACK_SOUND,
                [self_, 6, handle, duration.wrapping_add(0x32), 0, 0],
            )?;
        }
    }
    Ok(())
}

// --- SSXAudioSystem_OnRiderReset. --------------------------------------------------------------

/// `void SSXAudioSystem_OnRiderReset(SSXAudioSystem* sys, Rider* rider)` (0x29a220): when the
/// rider is human and local and no replay is playing, pushes the voice-123 entry onto the push
/// queue, attaches the channel-5 gain and starts it; then stops the wipeout loops, stops the
/// boost sound while `sys+0x59e4 > 0`, and when `rider` is the focus rider (`FindRider(sys, -1)`
/// compares the whole 64-bit value) calls `SSXAudioSystem_ResetMusicFadeIn(sys, rider)`.
pub fn ssx_audio_system_on_rider_reset(c: &mut Cpu, self_: u32, rider: u64) -> R<()> {
    let rider_low = rider as u32;
    let (human, local) = read_rider(c, rider_low, |x| (x.is_human, x.is_local));
    if human != 0 && local != 0 {
        let _ = gcall(c, SSX_AUDIO_IS_REPLAY_PLAYING, [self_])?;
        if c.g[V0][0] == 0 {
            push_voice_entry(c, self_, 0x7b)?;

            let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
            let gain = gcall(c, SSX_AUDIO_GET_CHANNEL_GAIN_PTR, [self_, 5, 0])?;
            store_gain(c, holder, gain);
            let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [self_])?;
        }
    }

    let _ = gcall(c, SSX_AUDIO_STOP_WIPEOUT_LOOP, [self_, rider_low])?;
    let _ = gcall(c, SSX_AUDIO_STOP_WIPEOUT_LOOP2, [self_, rider_low])?;
    if (read_audio(c, self_, |a| a.turbo_ref) as i64) > 0 {
        let _ = gcall(c, SSX_AUDIO_STOP_BOOST_SOUND, [self_, rider_low])?;
    }
    let _ = gcall(c, SSX_AUDIO_FIND_RIDER, [self_, 0xffff_ffff])?;
    let found = c.g[V0][0];
    if rider == found {
        let _ = gcall(c, SSX_AUDIO_RESET_MUSIC_FADE_IN, [self_, rider_low])?;
    }
    Ok(())
}

// --- SSXAudioSystem_LoadTriggerBank. -----------------------------------------------------------

/// Run `f` with a scratch frame of `bytes` bytes below `sp`; restore `sp` only when `f` succeeded.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// `int SSXAudioSystem_LoadTriggerBank(SSXAudioSystem* sys, const char* name, int* rec)`
/// (0x29b818): set `*rec = 3`; compare `name` with the current bank name at `sys+0x5838`; when
/// it differs and the old record's status is 0 or 1, clear the name byte and unload the old
/// bank. Then, by the status word of record `*rec` in `sys`'s bank table (`(sys+0x118)` ->
/// root -> `+0xacc`, stride 0x60): 1 returns 1 (already loaded); 0 copies the name, formats the
/// path `"%s%s%s%s"` (`data/`, `sys+0x587c`, `name`, `.bnk`) with `sprintf` into the old stack
/// frame's 0x100-byte buffer and starts `SndBankMan_LoadBankAsync`; every other outcome returns
/// -1.
///
/// The path is an owned byte vector (the owned `sprintf`); the one `LoadBankAsync` call is lent
/// a typed-filled, NUL-terminated copy (at least the old 0x110-byte frame).
pub fn ssx_audio_system_load_trigger_bank(c: &mut Cpu, sys: u32, name: u32, rec: u32) -> R<u32> {
    wr32(c, rec, TRIGGER_BANK);
    load_trigger_bank_core(c, sys, name)
}

/// The bank record the trigger loader always uses (`*rec = 3`).
const TRIGGER_BANK: u32 = 3;

/// [`ssx_audio_system_load_trigger_bank`] on a value: the record is always
/// [`TRIGGER_BANK`], so typed callers pass no record word.
pub fn load_trigger_bank_core(c: &mut Cpu, sys: u32, name: u32) -> R<u32> {
    let _ = gcall(c, STRCMP, [name, sys.wrapping_add(SELF_BANK_NAME)])?;
    let cmp = c.g[V0][0];

    if cmp != 0 {
        let holder = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
        let rec_word = TRIGGER_BANK;
        let root = vbase(c, holder);
        let bank_table = mgr_word(c, root, MGR_BANK_TABLE);
        let entry = rec_word.wrapping_mul(0x60).wrapping_add(bank_table);
        let status = c.lw(entry) as i64;
        if status >= 0 {
            if status < 2 {
                let first = c.lbu(EMPTY_NAME) as u32;
                c.sb(sys.wrapping_add(SELF_BANK_NAME), first as u64);
                let root2 = vbase(c, holder);
                let rec2 = TRIGGER_BANK;
                let _ = gcall(c, SND_BANK_UNLOAD, [root2, rec2])?;
            } else if status == 2 {
                return Ok(0xffff_ffff);
            }
        }
    }

    let holder = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let rec_word = TRIGGER_BANK;
    let root = vbase(c, holder);
    let bank_table = mgr_word(c, root, MGR_BANK_TABLE);
    let entry = rec_word.wrapping_mul(0x60).wrapping_add(bank_table);
    let status = c.lw(entry) as i64;
    if status == 1 {
        return Ok(1);
    }
    if !(0..2).contains(&status) {
        return Ok(0xffff_ffff);
    }

    let _ = gcall(c, STRCPY, [sys.wrapping_add(SELF_BANK_NAME), name])?;
    let path = sprintf_guest_format(
        c,
        PATH_FORMAT,
        &[
            Arg::GuestStr(DATA_PREFIX),
            Arg::GuestStr(sys.wrapping_add(SELF_PATH_PREFIX)),
            Arg::GuestStr(name),
            Arg::GuestStr(BNK_SUFFIX),
        ],
    );
    let size = (path.len() as u32).wrapping_add(0x11).max(0x110);
    with_stack(c, size, |c, buf| {
        for (i, b) in path.iter().enumerate() {
            c.sb(buf.wrapping_add(i as u32), *b as u64);
        }
        c.sb(buf.wrapping_add(path.len() as u32), 0);
        let holder = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
        let root = vbase(c, holder);
        let rec_word = TRIGGER_BANK;
        let _ = gcall(c, SND_BANK_LOAD_ASYNC, [root, rec_word, buf, 0x100])?;
        Ok(())
    })?;
    Ok(0xffff_ffff)
}

// --- SSXAudioSystem_EmptyTriggerUpdate. --------------------------------------------------------

/// `void SSXAudioSystem::EmptyTriggerUpdate()` (0x29b960): does nothing.
pub fn ssx_audio_system_empty_trigger_update() {}

// --- SSXAudioSystem_OnStartLight. --------------------------------------------------------------

/// `void SSXAudioSystem_OnStartLight(cSSXAudio* self, int mode)` (0x29c420,
/// `cSSXAudio_CountdownBeep`): unless a replay is playing, pushes the countdown beep voice
/// (sample 0x4e), attaches the channel-5 gain and starts it. Then:
/// - `mode == 3`: when the current song tag is 201, 1, 2 or 3 and `self+0x627c` is set, fades the
///   music out (`MusicPlayer_FadeOut(&self->music, 2.0f)`);
/// - `mode == 1`: when no song is active (`self+0x530 == 0`) or the tag is one of those four, and
///   `self+0x627c` is set, selects a random song, starts the music (`PlayMusic(self, 0, 0, -1, 0)`)
///   and pauses it (`MusicPlayer_Pause(&self->music)`).
///
/// The compares of `mode` and the song tag keep the whole 64-bit register value.
pub fn ssx_audio_on_start_light(c: &mut Cpu, self_: u32, mode: u64) -> R<()> {
    let _ = gcall(c, SSX_AUDIO_IS_REPLAY_PLAYING, [self_])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }

    push_voice_entry(c, self_, 0x4e)?;

    let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let gain = gcall(c, SSX_AUDIO_GET_CHANNEL_GAIN_PTR, [self_, 5, 0])?;
    store_gain(c, holder, gain);
    let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [self_])?;

    let music = self_.wrapping_add(SELF_HOLDER);
    if mode == 3 {
        let _ = gcall(c, MUSIC_PLAYER_GET_SONG_TAG, [music])?;
        let tag = c.g[V0][0];
        let known = tag == 201 || tag == 1 || tag == 2 || tag == 3;
        if known && read_audio(c, self_, |a| a.race_music_on) != 0 {
            c.f[12] = FADE_TWO;
            let _ = gcall(c, MUSIC_PLAYER_FADE_OUT, [music])?;
        }
    }

    if mode != 1 {
        return Ok(());
    }

    let _ = gcall(c, MUSIC_PLAYER_GET_SONG_TAG, [music])?;
    let tag = c.g[V0][0];
    let active = read_audio(c, self_, |a| a.music_song_playing);
    let known = tag == 201 || tag == 1 || tag == 2 || tag == 3;
    if active != 0 && !known {
        return Ok(());
    }
    if read_audio(c, self_, |a| a.race_music_on) == 0 {
        return Ok(());
    }

    let _ = gcall(c, SSX_AUDIO_SELECT_RANDOM_SONG, [self_])?;
    let _ = gcall(c, SSX_AUDIO_PLAY_MUSIC, [self_, 0, 0, 0xffff_ffff, 0])?;
    let _ = gcall(c, MUSIC_PLAYER_PAUSE, [music])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_play_ground_wall_hit_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_ground_wall_hit_sound(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_on_rider_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_on_rider_reset(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_load_trigger_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_load_trigger_bank(c, arg(c, 0), arg(c, 1), arg(c, 2));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_empty_trigger_update(c: &mut Cpu) {
    ssx_audio_system_empty_trigger_update();
    ret(c);
}

fn a_ssx_audio_on_start_light(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_on_start_light(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_89a8,
        a_ssx_audio_system_play_ground_wall_hit_sound,
        "SSXAudioSystem_PlayGroundWallHitSound",
    ),
    (
        0x0029_a220,
        a_ssx_audio_system_on_rider_reset,
        "SSXAudioSystem_OnRiderReset",
    ),
    (
        0x0029_b818,
        a_ssx_audio_system_load_trigger_bank,
        "SSXAudioSystem_LoadTriggerBank",
    ),
    (
        0x0029_b960,
        a_ssx_audio_system_empty_trigger_update,
        "SSXAudioSystem_EmptyTriggerUpdate",
    ),
    (
        0x0029_c420,
        a_ssx_audio_on_start_light,
        "SSXAudioSystem_OnStartLight",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};

    const GATE: u32 = DATA + 0x2440;
    const MAGIC: u32 = 0x5e20_0035;

    const CFG: u32 = DATA + 0x10000;
    const LOG: u32 = DATA + 0x10100;
    const RESULT: u32 = DATA + 0x10400;

    const CFG_TRACKED: u32 = 0x00;
    const CFG_REPLAY: u32 = 0x08;
    const CFG_GAIN: u32 = 0x10;
    const CFG_LISTENER: u32 = 0x14;
    const CFG_HANDLE: u32 = 0x18;
    const CFG_STRCMP: u32 = 0x20;
    const CFG_FIND_RIDER: u32 = 0x28;
    const CFG_TAG: u32 = 0x30;

    const LOG_TRACK: u32 = LOG;
    const LOG_LOAD: u32 = DATA + 0x10800;
    const LOG_PLAY: u32 = LOG + 0x60;

    const SELF: u32 = DATA + 0x20000;
    const MGR: u32 = DATA + 0x21000;
    const ROOT: u32 = DATA + 0x22000;
    const HOLDER: u32 = DATA + 0x23000;
    const RIDER: u32 = DATA + 0x24000;
    const TBL: u32 = DATA + 0x30000;
    const RECORDS: u32 = TBL;
    const BANK_TABLE: u32 = TBL + 0x200;
    const SAMPLE_TABLE: u32 = TBL + 0x240;
    const T34: u32 = TBL + 0x300;
    const T38: u32 = TBL + 0x340;
    const T3C: u32 = TBL + 0x380;
    const T60: u32 = TBL + 0x3c0;
    const T64: u32 = TBL + 0x400;
    const T68: u32 = TBL + 0x440;
    const T6C: u32 = TBL + 0x480;
    const T70: u32 = TBL + 0x4c0;
    const T74: u32 = TBL + 0x500;
    const T78: u32 = TBL + 0x540;
    const T7C: u32 = TBL + 0x580;
    const T80: u32 = TBL + 0x5c0;
    const T84: u32 = TBL + 0x600;
    const GAIN_TBL: u32 = DATA + 0x38000;
    const LISTENER_TBL: u32 = DATA + 0x38100;

    const SYS: u32 = DATA + 0x20000;
    const SYS_HOLDER: u32 = DATA + 0x28000;
    const SYS_ROOT: u32 = DATA + 0x29000;
    const REC: u32 = DATA + 0x2a000;
    const BANK: u32 = DATA + 0x2b000;
    const NAME: u32 = DATA + 0x2c000;

    // Real function addresses stand in for configurable virtual/indirect targets only when a
    // gated hook replaces the override slot; every callee here is a real address hooked above.

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    /// The NUL-terminated string at `a` (bounded; fixture strings are short).
    fn cstr_at(c: &mut Cpu, a: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..0x200u32 {
            let b = c.bus.read8(a.wrapping_add(i));
            if b == 0 {
                break;
            }
            out.push(b);
        }
        out
    }

    /// Write `s` and a NUL at `at`.
    fn put_str(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn drop_sprintf(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == SPRINTF {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_tracked s08 OVERRIDE_00295028 f_00295028__generated |c| {
            let v = c.bus.read64(CFG + CFG_TRACKED);
            answer64(c, v)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG + CFG_GAIN);
            answer(c, v)
        };
        fake_radius s08 OVERRIDE_002A9988 f_002a9988__generated |c| answer(c, 0);
        fake_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let v = c.bus.read32(CFG + CFG_LISTENER);
            answer(c, v)
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_HANDLE);
            answer(c, v)
        };
        fake_track_sound s08 OVERRIDE_00295628 f_00295628__generated |c| {
            c.bus.write64(LOG_TRACK, c.g[A0][0]);
            c.bus.write64(LOG_TRACK + 8, c.g[A1][0]);
            c.bus.write64(LOG_TRACK + 16, c.g[A2][0]);
            c.bus.write64(LOG_TRACK + 24, c.g[A3][0]);
            c.bus.write64(LOG_TRACK + 32, c.g[T0][0]);
            c.bus.write64(LOG_TRACK + 40, c.g[T1][0]);
            answer(c, 0)
        };
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read64(CFG + CFG_REPLAY);
            answer64(c, v)
        };
        fake_stop_wipeout s08 OVERRIDE_00296E20 f_00296e20__generated |c| answer(c, 0);
        fake_stop_wipeout2 s08 OVERRIDE_00297438 f_00297438__generated |c| answer(c, 0);
        fake_stop_boost s08 OVERRIDE_002992D8 f_002992d8__generated |c| answer(c, 0);
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read64(CFG + CFG_FIND_RIDER);
            answer64(c, v)
        };
        fake_reset_fade s07 OVERRIDE_0028F108 f_0028f108__generated |c| answer(c, 0);
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            let v = c.bus.read64(CFG + CFG_STRCMP);
            answer64(c, v)
        };
        fake_unload s07 OVERRIDE_0028BCE8 f_0028bce8__generated |c| answer(c, 0);
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| answer(c, 0);
        // The old body's `sprintf(buf, "%s%s%s%s", a2, a3, t0, t1)`, formatted independently of
        // the owned `sprintf` under test; the typed side makes no such call (dropped by the map).
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            let dest = c.g[A0][0] as u32;
            let mut out = Vec::new();
            for r in [A2, A3, T0, T1] {
                let at = c.g[r][0] as u32;
                out.extend(cstr_at(c, at));
            }
            for (i, b) in out.iter().enumerate() {
                c.bus.write8(dest.wrapping_add(i as u32), *b);
            }
            c.bus.write8(dest.wrapping_add(out.len() as u32), 0);
            answer(c, 0)
        };
        // `SndBankMan_LoadBankAsync(root, rec, path, 0x100)`: journal every argument lane and
        // the path text the callee would read.
        fake_load_bank s07 OVERRIDE_0028BD10 f_0028bd10__generated |c| {
            for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
                let v = if i == 2 { 0xfeed_0000 } else { c.g[r][0] };
                c.bus.write64(LOG_LOAD + 8 * i as u32, v);
            }
            let at = c.g[A2][0] as u32;
            let path = cstr_at(c, at);
            c.bus.write32(LOG_LOAD + 0x20, path.len() as u32);
            for (i, b) in path.iter().enumerate() {
                c.bus.write8(LOG_LOAD + 0x24 + i as u32, *b);
            }
            answer(c, 0)
        };
        fake_song_tag s08 OVERRIDE_002B49E0 f_002b49e0__generated |c| {
            let v = c.bus.read64(CFG + CFG_TAG);
            answer64(c, v)
        };
        fake_fade_out s08 OVERRIDE_002B3D48 f_002b3d48__generated |c| answer(c, 0);
        fake_select_song s07 OVERRIDE_0028D488 f_0028d488__generated |c| answer(c, 0);
        fake_play_music s07 OVERRIDE_0028CF98 f_0028cf98__generated |c| {
            c.bus.write64(LOG_PLAY, c.g[T0][0]);
            answer(c, 0)
        };
        fake_pause s08 OVERRIDE_002B3A70 f_002b3a70__generated |c| answer(c, 0);
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let n = c.g[A2][0] as u32;
            for i in 0..n.min(0x100) {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer(c, dst)
        };
    }

    fn old_load_trigger_bank(c: &mut Cpu) {
        ssx3_ee::s08::f_0029b818__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_load_trigger_bank(c: &mut Cpu) {
        a_ssx_audio_system_load_trigger_bank(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Common sound-system/queue state: a distinct push monitor (`SELF` -> `MGR`) and a root
    /// monitor reached through `SELF+0x118` -> `HOLDER` -> `ROOT`.
    fn sound_state(c: &mut Cpu, r: &mut Rng, cur: u32, root_cur: u32) {
        fill(c, r, SELF, 0x130 / 4);
        fill(c, r, MGR, 0x280 / 4);
        fill(c, r, ROOT, 0x280 / 4);
        fill(c, r, HOLDER, 0x40 / 4);
        fill(c, r, TBL, 0x640 / 4);
        fill(c, r, GAIN_TBL, 0x40 / 4);
        fill(c, r, LISTENER_TBL, 0x40 / 4);

        put32(c, SELF + SELF_MGR, MGR);
        put32(c, SELF + SELF_BANK_TABLE, BANK_TABLE);
        put32(c, SELF + SELF_SAMPLE_TABLE, SAMPLE_TABLE);
        put32(c, SELF + SELF_HOLDER, HOLDER);
        put32(c, HOLDER, ROOT);

        put32(c, MGR + MGR_SUB + SUB_RECORDS, RECORDS);
        put32(c, MGR + MGR_SUB + SUB_34, T34);
        put32(c, MGR + MGR_SUB + SUB_38, T38);
        put32(c, MGR + MGR_SUB + SUB_3C, T3C);
        put32(c, MGR + MGR_SUB + SUB_60, T60);
        put32(c, MGR + MGR_SUB + SUB_64, T64);
        put32(c, MGR + MGR_SUB + SUB_68, T68);
        put32(c, MGR + MGR_SUB + SUB_6C, T6C);
        put32(c, MGR + MGR_SUB + SUB_70, T70);
        put32(c, MGR + MGR_SUB + SUB_74, T74);
        put32(c, MGR + MGR_SUB + SUB_78, T78);
        put32(c, MGR + MGR_SUB + SUB_7C, T7C);
        put32(c, MGR + MGR_SUB + SUB_80, T80);
        put32(c, MGR + MGR_SUB + SUB_84, T84);
        put32(c, MGR + MGR_CUR, cur);
        put32(c, ROOT + MGR_CUR, root_cur);
        put32(c, ROOT + MGR_GAIN, GAIN_TBL);
        put32(c, ROOT + MGR_LISTENER, LISTENER_TBL);
        put32(c, CFG + CFG_GAIN, r.next_u32());
        put32(c, CFG + CFG_LISTENER, r.next_u32());
        put32(c, CFG + CFG_HANDLE, r.next_u32());
    }

    /// Odd seeds: the virtual-base words at `at` typed, their blocks wrong.
    fn adopt_vbases(c: &mut Cpu, seed: u32, at: &[u32]) {
        if seed % 2 == 1 {
            for &a in at {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, a);
            }
        }
    }

    // --- SSXAudioSystem_PlayGroundWallHitSound. -------------------------------------------------

    // Branches: human 0 (return); human 1, local 0 (return); local nonzero with 0x80000000;
    // IsTrackedSoundPlaying nonzero, high-word-only nonzero (full 64-bit check) and zero; push
    // block with current slots 0..3 and distinct push/root monitors, template copy, table38
    // signed byte, memset slot, all parameter tables, push bank/sample; gain store, radius
    // 100/-1 (f12/f13), listener, source, play handle and TrackSound six-word call. No unwind
    // (the test fakes answer normally).
    #[test]
    fn ssx_audio_system_play_ground_wall_hit_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002989a8__generated,
            a_ssx_audio_system_play_ground_wall_hit_sound,
            32,
            &|c, seed| {
                c.pc = 0x0029_89a8;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_89a8, 0);
                arm(c);
                fill(c, &mut r, RIDER, 0x880 / 4);
                sound_state(c, &mut r, seed % 4, (seed / 4) % 4);
                let mode = seed % 8;
                let human = if mode == 0 { 0 } else { 1 };
                let local = match mode {
                    0 | 1 => 0,
                    2 => 0x8000_0000,
                    _ => 1,
                };
                put32(c, RIDER + RIDER_HUMAN, human);
                put32(c, RIDER + RIDER_LOCAL, local);
                let tracked: u64 = match mode {
                    3 => 1,
                    4 => 1u64 << 32,
                    5 => 0xffff_ffff_ffff_ffff,
                    _ => 0,
                };
                put64(c, CFG + CFG_TRACKED, tracked);
                adopt_vbases(c, seed, &[SELF + SELF_MGR, SELF + SELF_HOLDER, HOLDER]);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(RIDER);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    // --- SSXAudioSystem_OnRiderReset. -----------------------------------------------------------

    // Branches: human 0/1, local 0/1/nonzero sign-extended; IsReplayPlaying zero, one,
    // high-word-only nonzero and -1 (full 64-bit check); push block with current slots 0..3,
    // template/table writes, memset, gain store and PlayPushedSound; StopWipeoutLoop and
    // StopWipeoutLoop2 always; boost word 0 / negative / positive; FindRider equal (whole 64-bit
    // rider, including nonzero high words), equal low only with different high word, and
    // different low word, with ResetMusicFadeIn only on the full match.
    #[test]
    fn ssx_audio_system_on_rider_reset_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029a220__generated,
            a_ssx_audio_system_on_rider_reset,
            48,
            &|c, seed| {
                c.pc = 0x0029_a220;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_a220, 0);
                arm(c);
                fill(c, &mut r, RIDER, 0x880 / 4);
                sound_state(c, &mut r, seed % 4, (seed / 4) % 4);
                let m = seed % 12;
                let human = if m == 0 { 0 } else { 1 };
                let local = match m {
                    0 | 1 => 0,
                    2 => 0x8000_0000,
                    _ => 1,
                };
                put32(c, RIDER + RIDER_HUMAN, human);
                put32(c, RIDER + RIDER_LOCAL, local);
                let replay: u64 = match (seed / 12) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 1u64 << 32,
                    _ => 0xffff_ffff_ffff_ffff,
                };
                put64(c, CFG + CFG_REPLAY, replay);
                let rider_high = if seed % 3 == 0 {
                    r.next_u32() as u64
                } else {
                    0
                };
                let rider = (rider_high << 32) | RIDER as u64;
                let found = match m % 5 {
                    0 => rider,
                    1 => rider ^ (1u64 << 32),
                    2 => ((rider_high.wrapping_add(1) as u64) << 32) | RIDER as u64,
                    3 => 0xffff_ffff_ffff_ffff,
                    _ => rider as u32 as u64,
                };
                put64(c, CFG + CFG_FIND_RIDER, found);
                let boost = match m % 4 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 1,
                    _ => 0x8000_0000,
                };
                put32(c, SELF + SELF_BOOST_ACTIVE, boost);
                adopt_vbases(c, seed, &[SELF + SELF_MGR, SELF + SELF_HOLDER, HOLDER]);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = rider;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    // --- SSXAudioSystem_LoadTriggerBank. --------------------------------------------------------

    // Branches: strcmp equal, nonzero, high-word-only nonzero and -1; first status negative, 0,
    // 1, 2 and >2 (unload only for 0/1; status 2 returns -1 before the second block; other
    // outcomes reach the block); second status 1 (return 1), 2/>2/negative (return -1), and 0
    // (strcpy, owned sprintf, LoadBankAsync, return -1); the empty-name byte at the real .rodata
    // address is seeded nonzero/zero. The result is journaled to RESULT because the boundary does
    // not compare v0 itself. The old body's `sprintf` call is dropped from the comparison (the
    // typed side formats the path itself); the path text and every `LoadBankAsync` argument are
    // journaled in RAM by the fake, so the owned formatting is compared against the old frame
    // buffer's contents. Not reachable: nothing (every branch is reached by the seeds).
    #[test]
    fn ssx_audio_system_load_trigger_bank_boundary() {
        fakes::boundary_mapped(
            old_load_trigger_bank,
            new_load_trigger_bank,
            40,
            &|c, seed| {
                c.pc = 0x0029_b818;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_b818, 0);
                arm(c);
                fill(c, &mut r, SYS, 0x5900 / 4);
                fill(c, &mut r, SYS_HOLDER, 0x40 / 4);
                fill(c, &mut r, SYS_ROOT, 0xb00 / 4);
                fill(c, &mut r, BANK, 0x200 / 4);
                fill(c, &mut r, NAME, 0x40 / 4);
                put32(c, SYS + SELF_HOLDER, SYS_HOLDER);
                put32(c, SYS_HOLDER, SYS_ROOT);
                put32(c, SYS_ROOT + MGR_BANK_TABLE, BANK);
                put32(c, REC, r.next_u32());
                let (cmp, status): (u64, u32) = match seed % 20 {
                    0 => (0, 0),
                    1 => (0, 1),
                    2 => (0, 2),
                    3 => (0, (-1i32) as u32),
                    4 => (0, 3),
                    5 => (1, 0),
                    6 => (1, 1),
                    7 => (1, 2),
                    8 => (1, (-1i32) as u32),
                    9 => (1, 3),
                    10 => (1u64 << 32, 0),
                    11 => (1u64 << 32, 1),
                    12 => (0xffff_ffff_ffff_ffff, 0),
                    13 => (0, 0x8000_0000),
                    14 => (1, 0x8000_0000),
                    15 => (0, 0x7fff_ffff),
                    16 => (1, 0x7fff_ffff),
                    17 => (0, 0xffff_ffff),
                    18 => (1, 0xffff_ffff),
                    _ => (0, 0),
                };
                put64(c, CFG + CFG_STRCMP, cmp);
                put32(c, BANK + 3 * 0x60, status);
                let empty = if seed % 3 == 0 {
                    0
                } else {
                    (r.next_u32() & 0xff) as u8
                };
                c.bus.write8(EMPTY_NAME, empty);
                // The .rodata the old `sprintf` was given and the owned one reads, plus short
                // NUL-terminated path prefix and name strings.
                // `MB_CUR_MAX` (0x455140) as the game has it: the owned `sprintf` reads it.
                put32(c, 0x0045_5140, 1);
                put_str(c, PATH_FORMAT, b"%s%s%s%s");
                put_str(c, DATA_PREFIX, b"data/");
                put_str(c, BNK_SUFFIX, b".bnk");
                let prefix_len = 1 + r.next_u32() as usize % 12;
                let prefix: Vec<u8> = (0..prefix_len)
                    .map(|_| b'a' + (r.next_u32() % 26) as u8)
                    .collect();
                put_str(
                    c,
                    SYS + SELF_PATH_PREFIX,
                    if seed % 7 == 3 { &[][..] } else { &prefix[..] },
                );
                let name_len = r.next_u32() as usize % 24;
                let name: Vec<u8> = (0..name_len)
                    .map(|_| b'0' + (r.next_u32() % 40) as u8)
                    .collect();
                put_str(c, NAME, &name);
                c.bus.write64(LOG_LOAD, 0);
                adopt_vbases(c, seed, &[SYS + SELF_HOLDER, SYS_HOLDER]);
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(NAME);
                c.g[A2][0] = sx(REC);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            drop_sprintf,
            &[],
        );
    }

    // --- SSXAudioSystem_EmptyTriggerUpdate. -----------------------------------------------------

    // No calls and no guest writes: compared with boundary_mapped (kernel_map) so the zero
    // fake-call floor is not applied. Branches: the single return path.
    #[test]
    fn ssx_audio_system_empty_trigger_update_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_0029b960__generated,
            a_ssx_audio_system_empty_trigger_update,
            8,
            &|c, seed| {
                c.pc = 0x0029_b960;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_b960, 0);
                arm(c);
                fill(c, &mut r, CFG, 0x80 / 4);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SSXAudioSystem_OnStartLight. -----------------------------------------------------------

    // Branches: IsReplayPlaying zero, nonzero and high-word-only; push block with slots 0..3 and
    // distinct monitors; mode full-64-bit compare against 3 and 1 (including high-word-only
    // values 3 and 1); mode 3 with tags 201, 1, 2, 3, other, 0, high-word-only 201 and -1, gate
    // word 0/nonzero, fade f12 = 2.0; mode 1 with active 0 and nonzero, the same tags, gate word
    // 0/nonzero and SelectRandomSong/PlayMusic/Pause (five-word call with a3 = -1, t0 = 0).
    #[test]
    fn ssx_audio_system_on_start_light_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029c420__generated,
            a_ssx_audio_on_start_light,
            96,
            &|c, seed| {
                c.pc = 0x0029_c420;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_c420, 0);
                arm(c);
                sound_state(c, &mut r, seed % 4, (seed / 4) % 4);
                let m = seed % 12;
                let mode: u64 = match m {
                    0 => 3,
                    1 => 1,
                    2 => 0,
                    3 => 2,
                    4 => (1u64 << 32) | 3,
                    5 => (1u64 << 32) | 1,
                    6 => 3,
                    7 => 1,
                    8 => 3,
                    9 => 1,
                    10 => 0,
                    _ => 3,
                };
                let replay: u64 = match seed % 5 {
                    0 => 0,
                    1 => 0,
                    2 => 1,
                    3 => 1u64 << 32,
                    _ => 0xffff_ffff_ffff_ffff,
                };
                let tag: u64 = match (seed / 12) % 8 {
                    0 => 201,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 0,
                    6 => (1u64 << 32) | 201,
                    _ => 0xffff_ffff_ffff_ffff,
                };
                put64(c, CFG + CFG_REPLAY, replay);
                put64(c, CFG + CFG_TAG, tag);
                put32(
                    c,
                    SELF + SELF_SONG_ACTIVE,
                    if (seed / 5) % 2 == 0 { 0 } else { 1 },
                );
                put32(
                    c,
                    SELF + SELF_MUSIC_GATE,
                    if (seed / 7) % 2 == 0 { 0 } else { 1 },
                );
                adopt_vbases(c, seed, &[SELF + SELF_MGR, SELF + SELF_HOLDER, HOLDER]);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = mode;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }
}
