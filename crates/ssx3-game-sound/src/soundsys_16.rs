//! `soundsys_16` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-16`):
//! `SSXAudioSystem_StartBoardSurfaceLoop`.
//!
//! The audio system, its two monitor-like roots (`sys->monitor` and `*sys->sndRoot`), the
//! rider and the bank monitor's push-queue tables stay in guest RAM at their addresses and
//! layout; fields are accessed through named offsets. Every guest call stays a `gcall` by
//! address so the call log matches the old body's. The two loop-key copies from `.rodata`
//! (`0x4a3690`/`0x4a3698`), the push-queue entry copies and the root-monitor volume clamp
//! keep the old unaligned 64-bit accesses, the re-reads of counts/table pointers across
//! stores, and the local-path capture of `sys->sndRoot` before the calls that may change it.
//! The two roots are virtual-base words (`cBankSys::_vb$12cBankManager` at `+0`,
//! `cMusicSys::_vb$10cStreamSys` at `+0x118` and the stream system's own first word), read with
//! `audio_vbase`/`vbase`: the typed words once the creator adopted them.
//!
//! Floats: the only float values are the two parameters (`100.0f`, `-1.0f`) handed to
//! `SndPlayParams_SetRadiusVanish` as `f12`/`f13`; they are raw IEEE bit patterns, no FPU
//! arithmetic is done here.
//!
//! Not reproduced on purpose: cycle charges, the old stack frame and saved registers (the
//! old 8-byte stack temporary of the key copy is gone: the copy goes straight between the
//! two guest addresses), and stale argument registers the old body leaves for callees that
//! do not read them (`a1` of `SndPlayParams_SetRadiusVanish` and `Audio_PlayPushedSound`,
//! `a2`/`a3` of `GetSurfaceBank`/`GetChannelGainPtr`/etc.).

const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const AUDIO_SYSTEM_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const AUDIO_SYSTEM_GET_SURFACE_BANK: u32 = 0x0029_17b8;
const SND_PLAY_PARAMS_SET_RADIUS_VANISH: u32 = 0x002a_9988;
use crate::abi::arg;
use crate::call::Unwound;
use crate::call::gcall;
use crate::guest::Addr;
use crate::soundsys_10::{bm, bm_mut, set_callback, set_position, table_set};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest state and offsets. ------------------------------------------------------------------

/// Rider fields: listener index, is-human, is-local, sound source position.
const RIDER_SOURCE: u32 = 0x110;

/// `SSXAudioSystem`: the bank manager's virtual-base word (`cBankSys::_vb$12cBankManager`), the
/// push-bank and push-sample tables, the stream system's virtual-base word
/// (`cMusicSys::_vb$10cStreamSys`, whose own first word names the monitor that plays). The
/// virtual-base words are read with `audio_vbase`/`vbase` (typed once adopted).
#[cfg(test)]
const SYS_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const SYS_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const SYS_PUSH_SAMPLE: u32 = 0x8;
#[cfg(test)]
const SYS_SND_ROOT: u32 = SsxAudio::MUSIC_SYS_VBASE;

/// Bank monitor: the inline push queue (`+0x1d8`) and its entry count (`+0x1f4`).
const PUSH_QUEUE: u32 = 0x1d8;
#[cfg(test)]
const PUSH_COUNT: u32 = 0x1f4;

/// The audio mode byte at `0x535c11` (2: record the replay listener).
const AUDIO_MODE: u32 = 0x0053_5c11;

/// The two 8-byte loop keys in `.rodata` (local human, other riders).
const LOCAL_LOOP_KEY: u32 = 0x004a_3690;
const REMOTE_LOOP_KEY: u32 = 0x004a_3698;

/// `.to_bits()` of the radius `100.0f` and vanish `-1.0f` passed to
/// `SndPlayParams_SetRadiusVanish`.
const RADIUS_100: u32 = 0x42c8_0000;
const VANISH_MINUS_1: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The `b_291fa4` tail of the volume clamp: reload `table38[idx]`; below 127 return its low
/// byte, otherwise 127.
fn clamp_tail(c: &mut Cpu, monitor: u32, table38: u32) -> u32 {
    let idx = bm(c, monitor, |a| a.opts_inst as u32);
    let v = c.lw(table38.wrapping_add(idx.wrapping_mul(4)));
    if (v as i64) < 127 {
        let idx = bm(c, monitor, |a| a.opts_inst as u32);
        c.lbu(table38.wrapping_add(idx.wrapping_mul(4))) as u32
    } else {
        0x7f
    }
}

// --- SSXAudioSystem_StartBoardSurfaceLoop. -----------------------------------------------------

/// `void SSXAudioSystem_StartBoardSurfaceLoop(SSXAudioSystem* sys, Rider* rider, int surface)`
/// (0x291c88): start the looping board-on-snow sound of a surface. A new entry goes on the
/// bank monitor's push queue (bank `GetSurfaceBank(surface)`, sample `surface * 8 + 4` for a
/// human local rider and `+ 6` for others), with the entry parameters, source, loop key,
/// object and (local only) listener/replay fields, then `Audio_PlayPushedSound(sys)`.
pub fn ssx_audio_system_start_board_surface_loop(
    c: &mut Cpu,
    sys: u32,
    rider: u32,
    surface: u32,
) -> R<()> {
    let (human, local) = read_rider(c, rider, |r| (r.is_human, r.is_local));
    let local_human = human != 0 && local != 0;
    if local_human {
        start_local_loop(c, sys, rider, surface)
    } else {
        start_remote_loop(c, sys, rider, surface)
    }
}

/// The push-queue entry shared by both paths: fetch the bank, increment the count, copy the
/// 24-byte template from `monitor+0x1dc`, clear the entry's tables, zero its 8-byte key slot
/// with `memset`, fill its parameter arrays, record the bank and sample, then zero the
/// root-monitor volume word, clamp it into the entry's first byte and store that byte.
fn push_entry(c: &mut Cpu, sys: u32, surface: u32, sample: u32) -> R<()> {
    let bank = gcall(c, AUDIO_SYSTEM_GET_SURFACE_BANK, [sys, surface])?;
    let monitor = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let sample_index = surface.wrapping_shl(3).wrapping_add(sample);
    let queue = monitor.wrapping_add(PUSH_QUEUE);
    let count_before = bm(c, monitor, |a| a.opts_inst as u32);
    bm_mut(c, monitor, |a| {
        a.opts_inst = count_before.wrapping_add(1) as i32
    });
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let record_table = bm(c, monitor, |a| a.opts_current);
    let record = count.wrapping_mul(0x18).wrapping_add(record_table);
    let q0 = Addr(monitor.wrapping_add(0x1dc)).read_u64_unaligned(c);
    let q1 = Addr(monitor.wrapping_add(0x1e4)).read_u64_unaligned(c);
    let q2 = Addr(monitor.wrapping_add(0x1ec)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, q0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, q2);

    // The inline source array at monitor+0x1fc.
    let count_src = bm(c, monitor, |a| a.opts_inst as u32);
    set_position(c, monitor, count_src, 0);
    table_set(c, monitor, |a| a.opts_pos_static, 4, 0, 0);
    // Table 0x38[count] = the copied record's first byte (sign-extended).
    let count_38 = bm(c, monitor, |a| a.opts_inst as u32);
    let rec_table_38 = bm(c, monitor, |a| a.opts_current);
    let table38 = bm(c, monitor, |a| a.opts_base_vol);
    let record_38 = count_38.wrapping_mul(0x18).wrapping_add(rec_table_38);
    let first_byte = c.lb(record_38) as u32;
    wr32(
        c,
        table38.wrapping_add(count_38.wrapping_mul(4)),
        first_byte,
    );
    table_set(c, monitor, |a| a.opts_vol_control, 4, 0, 0);

    // memset(&queue->slots[count], 0, 8).
    let memset_count = bm(c, monitor, |a| a.opts_inst as u32);
    let slot = queue
        .wrapping_add(memset_count.wrapping_mul(8))
        .wrapping_add(0x40);
    c.lend_at(&[slot], |c| ssx3_game_libc::mem::call_memset(c, slot, 0, 8))?;

    // Entry parameters: volume 100, pan pair 90/50, 127 and flag 1.
    table_set(c, monitor, |a| a.opts_ptr, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_viewport, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_vanish, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_radius, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_delay, 16, 4, 0);
    table_set(c, monitor, |a| a.opts_delay, 16, 0, 0x64);
    table_set(c, monitor, |a| a.opts_delay, 16, 8, 0x5a);
    table_set(c, monitor, |a| a.opts_delay, 16, 0xc, 0x32);
    table_set(c, monitor, |a| a.opts_external_vol, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_two_player_pan, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_two_player_side, 4, 0, 0);
    table_set(c, monitor, |a| a.opts_map_to_max_vol, 4, 0, 0x7f);
    table_set(c, monitor, |a| a.opts_close_on_end, 4, 0, 1);

    // sys->pushBank[count] = bank; sys->pushSample[count] = sample_index.
    let monitor_bank = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let push_bank = read_audio(c, sys, |a| a.bank_sys_bank);
    let count_bank = bm(c, monitor_bank, |a| a.opts_inst as u32);
    wr32(c, push_bank.wrapping_add(count_bank.wrapping_mul(4)), bank);
    let monitor_sample = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let push_sample = read_audio(c, sys, |a| a.bank_sys_patch);
    let count_sample = bm(c, monitor_sample, |a| a.opts_inst as u32);
    wr32(
        c,
        push_sample.wrapping_add(count_sample.wrapping_mul(4)),
        sample_index,
    );

    // Root monitor: zero the volume word, clamp it to 0..127 and store the byte in the
    // entry's first byte.
    let root = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let root_mon = vbase(c, root);
    let root_count = bm(c, root_mon, |a| a.opts_inst as u32);
    let table38_zero = bm(c, root_mon, |a| a.opts_base_vol);
    wr32(c, table38_zero.wrapping_add(root_count.wrapping_mul(4)), 0);
    let count_rec = bm(c, root_mon, |a| a.opts_inst as u32);
    let idx0 = bm(c, root_mon, |a| a.opts_inst as u32);
    let table38_clamp = bm(c, root_mon, |a| a.opts_base_vol);
    let rec_table_clamp = bm(c, root_mon, |a| a.opts_current);
    let clamp_record = count_rec.wrapping_mul(0x18).wrapping_add(rec_table_clamp);
    let value = c.lw(table38_clamp.wrapping_add(idx0.wrapping_mul(4)));
    let clamped = if (value as i64) < 127 {
        let idx1 = bm(c, root_mon, |a| a.opts_inst as u32);
        let v1 = c.lw(table38_clamp.wrapping_add(idx1.wrapping_mul(4)));
        if (v1 as i64) < 0 {
            0
        } else {
            clamp_tail(c, root_mon, table38_clamp)
        }
    } else {
        clamp_tail(c, root_mon, table38_clamp)
    };
    c.sb(clamp_record, clamped as u64);
    Ok(())
}

/// The local human rider's loop: audio prelude, push entry, then gain/source/key/object,
/// listener index, radius/vanish, optional replay flag and view, and the play call.
fn start_local_loop(c: &mut Cpu, sys: u32, rider: u32, surface: u32) -> R<()> {
    let iface = gcall(c, BELIBRARY_GET_INSTANCE, [sys])?;
    gcall(c, BELIBRARY_GET_INTERFACE, [iface, 0])?;
    let mode = c.lb(AUDIO_MODE);
    let mut replay_flag: u32 = 0;
    if mode == 2 {
        let playing = gcall(c, AUDIO_SYSTEM_IS_REPLAY_PLAYING, [sys])?;
        replay_flag = (playing == 0) as u32;
    }
    push_entry(c, sys, surface, 4)?;

    // gain[count] = GetChannelGainPtr(sys, 6, 0); the root pointer is captured before the call.
    let root_before_gain = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, sys, 6, 0)?;
    let mon_gain = vbase(c, root_before_gain);
    let count_gain = bm(c, mon_gain, |a| a.opts_inst as u32);
    let table_gain = bm(c, mon_gain, |a| a.opts_vol_control);
    wr32(c, table_gain.wrapping_add(count_gain.wrapping_mul(4)), gain);

    // source[count] = &rider->position (inline array at monitor+0x1fc).
    let rider_source = rider.wrapping_add(RIDER_SOURCE);
    let root_src = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_src = vbase(c, root_src);
    let count_src = bm(c, mon_src, |a| a.opts_inst as u32);
    set_position(c, mon_src, count_src, rider_source);

    // key[count] = the 8-byte local loop key at 0x4a3690.
    let root_key = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_key = vbase(c, root_key);
    let key = Addr(LOCAL_LOOP_KEY).read_u64_unaligned(c);
    let count_key = bm(c, mon_key, |a| a.opts_inst as u32);
    set_callback(c, mon_key, count_key, key);

    // object[count] = rider.
    let root_obj = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_obj = vbase(c, root_obj);
    let count_obj = bm(c, mon_obj, |a| a.opts_inst as u32);
    let table_obj = bm(c, mon_obj, |a| a.opts_ptr);
    wr32(c, table_obj.wrapping_add(count_obj.wrapping_mul(4)), rider);

    // listener[count] = GetRiderListenerIndex(sys, rider); the root pointer is captured
    // before the call and its monitor read after it.
    let root_before_listener = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let listener =
        crate::ssxaudio_3::call_ssx_audio_system_get_rider_listener_index(c, sys, rider)?;
    let mon_listener = vbase(c, root_before_listener);
    let count_listener = bm(c, mon_listener, |a| a.opts_inst as u32);
    let table_listener = bm(c, mon_listener, |a| a.opts_viewport);
    c.f[12] = RADIUS_100;
    c.f[13] = VANISH_MINUS_1;
    wr32(
        c,
        table_listener.wrapping_add(count_listener.wrapping_mul(4)),
        listener,
    );

    // table 0x254[count] = 0.
    let root_254 = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_254 = vbase(c, root_254);
    let count_254 = bm(c, mon_254, |a| a.opts_inst as u32);
    let table_254 = bm(c, mon_254, |a| a.opts_close_on_end);
    wr32(c, table_254.wrapping_add(count_254.wrapping_mul(4)), 0);

    // SndPlayParams_SetRadiusVanish(&root->queue, 100.0f, -1.0f).
    let root_radius = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_radius = vbase(c, root_radius);
    let queue_radius = mon_radius.wrapping_add(PUSH_QUEUE);
    gcall(c, SND_PLAY_PARAMS_SET_RADIUS_VANISH, [queue_radius])?;

    if replay_flag != 0 {
        // table 0x258[count] = 1 and table 0x25c[count] = rider->view.
        let root_flag = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
        let mon_flag = vbase(c, root_flag);
        let count_flag = bm(c, mon_flag, |a| a.opts_inst as u32);
        let table_flag = bm(c, mon_flag, |a| a.opts_two_player_pan);
        wr32(c, table_flag.wrapping_add(count_flag.wrapping_mul(4)), 1);
        let root_view = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
        let view = read_rider(c, rider, |r| r.view_index) as u32;
        let mon_view = vbase(c, root_view);
        let count_view = bm(c, mon_view, |a| a.opts_inst as u32);
        let table_view = bm(c, mon_view, |a| a.opts_two_player_side);
        wr32(c, table_view.wrapping_add(count_view.wrapping_mul(4)), view);
    }
    crate::soundsys_15::call_audio_play_pushed_sound(c, sys)?;
    Ok(())
}

/// Another rider's loop: push entry (sample + 6), gain/source/remote key/object, radius/vanish
/// and the play call, with no listener or replay record.
fn start_remote_loop(c: &mut Cpu, sys: u32, rider: u32, surface: u32) -> R<()> {
    push_entry(c, sys, surface, 6)?;

    // gain[count] = GetChannelGainPtr(sys, 6, 0); the root pointer is captured before the call.
    let root_before_gain = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, sys, 6, 0)?;
    let mon_gain = vbase(c, root_before_gain);
    c.f[12] = RADIUS_100;
    c.f[13] = VANISH_MINUS_1;
    let count_gain = bm(c, mon_gain, |a| a.opts_inst as u32);
    let table_gain = bm(c, mon_gain, |a| a.opts_vol_control);
    wr32(c, table_gain.wrapping_add(count_gain.wrapping_mul(4)), gain);

    // source[count] = &rider->position (inline array at monitor+0x1fc).
    let rider_source = rider.wrapping_add(RIDER_SOURCE);
    let root_src = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_src = vbase(c, root_src);
    let count_src = bm(c, mon_src, |a| a.opts_inst as u32);
    set_position(c, mon_src, count_src, rider_source);

    // key[count] = the 8-byte remote loop key at 0x4a3698.
    let root_key = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_key = vbase(c, root_key);
    let key = Addr(REMOTE_LOOP_KEY).read_u64_unaligned(c);
    let count_key = bm(c, mon_key, |a| a.opts_inst as u32);
    set_callback(c, mon_key, count_key, key);

    // table 0x254[count] = 0.
    let root_254 = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_254 = vbase(c, root_254);
    let count_254 = bm(c, mon_254, |a| a.opts_inst as u32);
    let table_254 = bm(c, mon_254, |a| a.opts_close_on_end);
    wr32(c, table_254.wrapping_add(count_254.wrapping_mul(4)), 0);

    // object[count] = rider.
    let root_obj = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_obj = vbase(c, root_obj);
    let count_obj = bm(c, mon_obj, |a| a.opts_inst as u32);
    let table_obj = bm(c, mon_obj, |a| a.opts_ptr);
    wr32(c, table_obj.wrapping_add(count_obj.wrapping_mul(4)), rider);

    // SndPlayParams_SetRadiusVanish(&root->queue, 100.0f, -1.0f).
    let root_radius = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let mon_radius = vbase(c, root_radius);
    let queue_radius = mon_radius.wrapping_add(PUSH_QUEUE);
    gcall(c, SND_PLAY_PARAMS_SET_RADIUS_VANISH, [queue_radius])?;
    crate::soundsys_15::call_audio_play_pushed_sound(c, sys)?;
    Ok(())
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_ssx_audio_system_start_board_surface_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if ssx_audio_system_start_board_surface_loop(c, arg(c, 0), arg(c, 1), arg(c, 2)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_StartBoardSurfaceLoop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_start_board_surface_loop(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00291c88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_start_board_surface_loop)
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
        if ssx_audio_system_start_board_surface_loop(c, x0, x1, x2).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0029_1c88,
    a_ssx_audio_system_start_board_surface_loop,
    "SSXAudioSystem_StartBoardSurfaceLoop",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const RIDER_LISTENER_VIEW: u32 = 0x870;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, elf_image, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    const GATE: u32 = DATA + 0x23d0;
    const MAGIC: u32 = 0x5e20_002e;

    // Fixture objects and tables: DATA + 0x10000 .. + 0x40000.
    const SYS: u32 = DATA + 0x10000;
    const RIDER: u32 = DATA + 0x10400;
    const MON_A: u32 = DATA + 0x11000;
    const MON_B: u32 = DATA + 0x11400;
    const ROOT_PTR: u32 = DATA + 0x11800;
    const TABLES_A: u32 = DATA + 0x12000;
    const TABLES_B: u32 = DATA + 0x13000;
    const CFG: u32 = DATA + 0x14000;
    const CFG_IFACE: u32 = CFG + 0x0;
    const CFG_REPLAY: u32 = CFG + 0x4;

    // Per-monitor table offsets from the monitor's table base.
    const T_RECORD: u32 = 0x000;
    const T_34: u32 = 0x100;
    const T_38: u32 = 0x140;
    const T_3C: u32 = 0x180;
    const T_60: u32 = 0x1c0;
    const T_64: u32 = 0x200;
    const T_68: u32 = 0x240;
    const T_6C: u32 = 0x280;
    const T_70: u32 = 0x2c0;
    const T_74: u32 = 0x300;
    const T_78: u32 = 0x340;
    const T_7C: u32 = 0x380;
    const T_80: u32 = 0x3c0;
    const T_84: u32 = 0x400;
    const T_PUSH_BANK: u32 = 0x440;
    const T_PUSH_SAMPLE: u32 = 0x480;

    const SEEDS: u32 = 64;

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
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read32(CFG + CFG_IFACE);
            answer(c, v)
        };
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            answer(c, 0)
        };
        fake_is_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG + CFG_REPLAY);
            answer(c, v)
        };
        fake_surface_bank s07 OVERRIDE_002917B8 f_002917b8__generated |c| {
            let surface = c.g[A1][0] as i64;
            answer(c, if 3 < surface { 1 } else { 0x10 })
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let ptr = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u32;
            let len = c.g[A2][0] as u32;
            for i in 0..len {
                c.bus.write8(ptr.wrapping_add(i), val as u8);
            }
            answer(c, 0)
        };
        fake_channel_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0] as u32;
            let a2 = c.g[A2][0] as u32;
            answer(c, a0 ^ (a1 << 8) ^ (a2 << 16))
        };
        fake_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let sys = c.g[A0][0] as u32;
            let rider = c.g[A1][0] as u32;
            let view = c.bus.read32(rider.wrapping_add(RIDER_LISTENER_VIEW));
            answer(c, view.wrapping_add(sys & 1))
        };
        fake_radius_vanish s08 OVERRIDE_002A9988 f_002a9988__generated |c| {
            let queue = c.g[A0][0] as u32;
            let f12 = c.f[12];
            let f13 = c.f[13];
            answer(c, queue ^ f12 ^ f13)
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let sys = c.g[A0][0] as u32;
            answer(c, sys ^ 0x5a)
        };
    }

    /// Fill one monitor's queue pointer table fields. `table38` is the (possibly aliasing)
    /// pointer stored at queue+0x38.
    fn setup_monitor(c: &mut Cpu, mon: u32, base: u32, count: u32, table38: u32) {
        put32(c, mon + PUSH_COUNT, count);
        put32(c, mon + PUSH_QUEUE + 0x20, base + T_RECORD);
        put32(c, mon + PUSH_QUEUE + 0x34, base + T_34);
        put32(c, mon + PUSH_QUEUE + 0x38, table38);
        put32(c, mon + PUSH_QUEUE + 0x3c, base + T_3C);
        put32(c, mon + PUSH_QUEUE + 0x60, base + T_60);
        put32(c, mon + PUSH_QUEUE + 0x64, base + T_64);
        put32(c, mon + PUSH_QUEUE + 0x68, base + T_68);
        put32(c, mon + PUSH_QUEUE + 0x6c, base + T_6C);
        put32(c, mon + PUSH_QUEUE + 0x70, base + T_70);
        put32(c, mon + PUSH_QUEUE + 0x74, base + T_74);
        put32(c, mon + PUSH_QUEUE + 0x78, base + T_78);
        put32(c, mon + PUSH_QUEUE + 0x7c, base + T_7C);
        put32(c, mon + PUSH_QUEUE + 0x80, base + T_80);
        put32(c, mon + PUSH_QUEUE + 0x84, base + T_84);
    }

    /// Fixture:
    /// - human `0` -> remote; human `1`, local `0` -> remote; human `1`, local `1` -> local.
    /// - local path: audio mode 1 (no replay query) or 2 with IsReplayPlaying answering 0
    ///   (replay record written) or nonzero (record skipped); surfaces -1..20 give both banks.
    /// - root monitor: sometimes `sys->monitor` itself, sometimes a distinct monitor, and for
    ///   every fourth seed the distinct root monitor's volume table aliases its count field,
    ///   steering the clamp through its negative, low-byte (0..126) and >=127 branches; the
    ///   other seeds exercise the normal zero clamp.
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_1c88, 0);
        elf_image(c);
        arm(c);
        c.pc = 0x0029_1c88;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);

        fill(c, &mut r, SYS, 0x200 / 4);
        fill(c, &mut r, RIDER, 0xc00 / 4);
        fill(c, &mut r, MON_A, 0x400 / 4);
        fill(c, &mut r, MON_B, 0x400 / 4);
        fill(c, &mut r, ROOT_PTR, 0x40 / 4);
        fill(c, &mut r, TABLES_A, 0x1000 / 4);
        fill(c, &mut r, TABLES_B, 0x1000 / 4);
        fill(c, &mut r, CFG, 0x40 / 4);

        let human = if seed % 8 == 0 { 0u32 } else { 1u32 };
        let local = if seed % 5 == 0 { 0u32 } else { 1u32 };
        let mode = if seed % 3 == 0 { 1u8 } else { 2u8 };
        c.bus.write32(RIDER + RIDER_HUMAN, human);
        c.bus.write32(RIDER + RIDER_LOCAL, local);
        c.bus.write32(RIDER + RIDER_LISTENER_VIEW, r.next_u32() % 4);
        c.bus.write8(AUDIO_MODE, mode);

        put32(c, CFG + CFG_IFACE, DATA + 0x14800 + (seed % 4) * 0x10);
        put32(
            c,
            CFG + CFG_REPLAY,
            if seed % 2 == 0 { 0 } else { 1 + seed % 5 },
        );

        let alias = seed % 4 == 0;
        let root_mon = if alias {
            MON_B
        } else if seed % 3 == 0 {
            MON_A
        } else {
            MON_B
        };
        let count_sys = seed % 3;
        setup_monitor(c, MON_A, TABLES_A, count_sys, TABLES_A + T_38);
        if alias {
            let alias_count = 1 + ((seed / 4) % 2);
            let clamp_value = match (seed / 4) % 3 {
                0 => 0xffff_ff80u32, // negative: clamped to 0
                1 => 0x40,           // 0..126: low byte
                _ => 0x100,          // >=127: clamped to 127
            };
            let alias_tab38 = MON_B + PUSH_COUNT - alias_count * 4;
            setup_monitor(c, MON_B, TABLES_B, alias_count, alias_tab38);
            put32(c, alias_tab38, clamp_value);
        } else {
            let count_root = seed % 3;
            setup_monitor(c, MON_B, TABLES_B, count_root, TABLES_B + T_38);
        }

        put32(c, SYS + SYS_MONITOR, MON_A);
        put32(c, SYS + SYS_PUSH_BANK, TABLES_A + T_PUSH_BANK);
        put32(c, SYS + SYS_PUSH_SAMPLE, TABLES_A + T_PUSH_SAMPLE);
        put32(c, SYS + SYS_SND_ROOT, ROOT_PTR);
        put32(c, ROOT_PTR, root_mon);

        let surface = (((seed * 7) % 22) as i32).wrapping_sub(1);
        c.g[A0][0] = sx(SYS);
        c.g[A1][0] = sx(RIDER);
        c.g[A2][0] = sx(surface as u32);
        // The three virtual-base words, adopted (stale blocks) on about half the seeds.
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in [SYS + SYS_MONITOR, SYS + SYS_SND_ROOT, ROOT_PTR] {
                crate::difftest::adopt_stale::<VbPtr>(c, at);
            }
        }
    }

    /// Branches: human local vs other (both paths), local audio mode 1 vs 2, IsReplayPlaying
    /// 0 vs nonzero, surfaces -1..20 (both banks), same or distinct root monitor, count 0..2,
    /// root volume clamp negative / 0..126 / >=127 / normal zero, and unwinds are not used
    /// (the fakes return normally).
    #[test]
    fn ssx_audio_system_start_board_surface_loop_boundary() {
        fakes::boundary(
            a_ssx_audio_system_start_board_surface_loop,
            SEEDS,
            &|c, seed| setup(c, seed),
        );
    }
}
