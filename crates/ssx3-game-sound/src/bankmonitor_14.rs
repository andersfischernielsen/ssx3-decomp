//! `bankmonitor_14` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-14`): the PATH
//! platform track handle/aux-send leaves, the speech instance bank/pointer destructor and the
//! speech instance/system getters, setters and event requests.
//!
//! The platform track records (`pathxSND_players` at `0x4d3e98`), the speech instances, the
//! speech system and its stream array / bank manager / sound manager chain stay in guest RAM at
//! their game addresses and layouts, through the named offsets below. Calls to every other
//! function stay `gcall`s by address, so the call logs and argument lanes match the generated
//! bodies' (`SpeechSystem_LoadSpeechInf` forwards its `section` lane in `a2`; the request and
//! flush wrappers keep the old lanes to `SPCH_ServiceChannel`/`SpeechSystem_RequestEvent`).
//! `SpeechSystem_dtor` builds the same g++ 2.95 stack copies of the two speech vtable tables
//! (`0x4838a0`, `0x4838c0`) in a lent block of the old frame size (`0x90`) when `flags == 0`, and
//! stores those addresses into the objects.
//!
//! `PATH_PlatGetTrackStatus` holds the driver's answers as Rust values and has a value form,
//! [`track_position`], for `PATH_TrackGetBeatPos`.
//!
//! Floats: `SpeechSystem_RequestEvent` compares its `f12` radius against `0.0` with the PS2 total
//! order (`FpuF32::lt`) and stores the `f12` bits when positive. Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers (apart from the dtor's lent vtable frame),
//! the `f20` save/restore and its temporary `0.0` in `SpeechSystem_RequestEvent` (no callee sees
//! it), event delivery at loop back edges beyond the old checks, the stale argument registers for
//! callees that ignore them, and the `v0` leftovers of void functions. Kernel services: none.

use crate::abi::{ret, set_ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::guest_call;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
use ssx3_game_base::audio::{SPEECH_SYS, read_audio_base, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::pathfinder::{read_player, read_request, with_player, with_request};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::snd_util::get_sound_info_value;
use ssx3_game_sys::sndstrm::{get_request_status_value, get_status_value};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SND_SYS_LEAVE_CRITICAL: u32 = 0x003b_58d8;
const SND_TIME_REMAINING: u32 = 0x003b_8ad8;
#[cfg(test)]
const SND_GET_VOLUME: u32 = 0x003b_86c0;
const SNDSTRM_GET_VOLUME: u32 = 0x003b_7f18;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `pathxSND_players[24]` (the players are `ssx3_game_base::pathfinder::PathPlayer`s) and the
/// player fields the fixtures write.
const PLAT_PLAYERS: u32 = 0x004d_3e98;
#[cfg(test)]
const PL_HANDLE: u32 = 0x0;
#[cfg(test)]
const PL_FX_LEVEL: u32 = 0x10;
#[cfg(test)]
const PL_ELAPSED: u32 = 0x48;
#[cfg(test)]
const PL_REMAINING: u32 = 0x4c;
#[cfg(test)]
const PL_IS_BANK_PLAYER: u32 = 0x64;

/// A player's requests (`PathRequest`s) follow each other at this stride.
const RQ_STRIDE: u32 = 0xc;

/// The states of a stream request.
const STATE_INACTIVE: u32 = 0;
const STATE_QUEUED: u32 = 1;
const STATE_PLAYING: u32 = 2;

const NO_HANDLE: u32 = u32::MAX;
const ERR_NO_PLAYER: i32 = -1;
const ERR_NO_STREAM: i32 = -2;
const ERR_HANDLE: u32 = -8i32 as u32;

const MS_PER_TICK: u32 = 10;
const MS_PER_SECOND: u32 = 0x447a_0000;

/// `gp` words: the speech system (`gc`), its bank count and its flush flag.
const GP_SPEECH_SYSTEM: u32 = 0x6c4;
const GP_SPEECH_MONITOR: u32 = 0x6c8;
const GP_SPEECH_FLUSH: u32 = 0x6cc;

/// `SpeechSystem` fields.
const SPEECH_SYS_VTABLE: u32 = 0x1bc;

/// `SpeechInstance` fields: stream slot (`+4`), bank list (`+0xec/+0xf0/+0xf4`), the
/// pointer-pair tables (`+0xcc/+0xd0` and the two words at `+0x8d4` per entry), and the
/// request-event fields (`+0x8c4`, `+0x8c8`, `+0x8cc`, `+0x8d0`, `+0x8f4`).
const SPEECH_INST_STREAM: u32 = 0x4;
const SPEECH_INST_ENTRY_B: u32 = 0xcc;
const SPEECH_INST_ENTRY_A: u32 = 0xd0;
const SPEECH_INST_ENTRY_COUNT: u32 = 0xec;
const SPEECH_INST_BANK_COUNT: u32 = 0xf0;
const SPEECH_INST_BANKS: u32 = 0xf4;
const SPEECH_INST_PARAM_8C4: u32 = 0x8c4;
const SPEECH_INST_PARAM_8C8: u32 = 0x8c8;
const SPEECH_INST_POSITION: u32 = 0x8cc;
const SPEECH_INST_USER_INFO: u32 = 0x8d0;
const SPEECH_INST_ENTRY_WORDS: u32 = 0x8d4;
const SPEECH_INST_RADIUS: u32 = 0x8f4;

/// `cSoundSys`/`cBankManager` vtable fields and the speech vtable `.rodata` tables.
const SOUNDSYS_VTABLE_SLOT: u32 = 0x4;
const SOUNDSYS_SOUNDSYS_PTR: u32 = 0x1d8;
const BANKMANAGER_VTABLE: u32 = 0x1d4;
const BANKMANAGER_MONITOR_VTABLE: u32 = 0xab0;
const SPEECH_SOUNDSYS_BASE: u32 = 0x1c0;
const SPEECH_BANKMANAGER_BASE: u32 = 0x1c8;
const VT_SPEECH_SYSTEM: u32 = 0x0048_3870;
const VT_SPEECH_SOUNDSYS: u32 = 0x0048_38a0;
const VT_SPEECH_BANKMANAGER: u32 = 0x0048_38c0;
const VT_SPEECH_BANKMONITOR: u32 = 0x0048_3b48;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp_word(c: &mut Cpu, off: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_add(off))
}

fn set_gp_word(c: &mut Cpu, off: u32, v: u32) {
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(off), v);
}

/// Copy `count` quadwords from `src` to `dst` (`.rodata` vtable tables into the lent frame).
fn copy_qwords(c: &mut Cpu, src: u32, dst: u32, count: u32) {
    for i in 0..count {
        let q = c.ld(src.wrapping_add(8 * i));
        c.sd(dst.wrapping_add(8 * i), q);
    }
}

/// The array of speech instances of `this`, 0 for none.
fn speech_instances(c: &mut Cpu, this: u32) -> u32 {
    read_audio_base(c, this, SPEECH_SYS, |a| a.speech_instance)
}

/// The speech instance in channel `index` of `this`, read anew at the old body's load points.
fn speech_instance_at(c: &mut Cpu, this: u32, slot_off: u32) -> u32 {
    let array = speech_instances(c, this);
    rd32(c, array.wrapping_add(slot_off))
}

// --- PATH platform tracks. ---------------------------------------------------------------------

/// `int PATH_PlatGetTrackHandle(int idx)` (0x2af480): the player's dry level word at `+0x14`,
/// or -8 for an empty slot.
pub fn path_plat_get_track_handle(c: &mut Cpu, idx: u32) -> u32 {
    let slot = PLAT_PLAYERS.wrapping_add(idx.wrapping_shl(2));
    let player = rd32(c, slot);
    if player == 0 {
        0xffff_fff8
    } else {
        read_player(c, player, |p| p.dry_level)
    }
}

/// `int PATH_PlatSetAuxSend(int idx, int effectBus, int sendLevel)` (0x2af4e0): under the sound
/// lock, set the bank player's (`mIsBankPlayer != 0`) or stream player's effect send and keep the
/// send level at `+0x10`; returns the send result, or -8 for an empty slot.
pub fn path_plat_set_aux_send_2(c: &mut Cpu, idx: u32, effect_bus: u32, send_level: u32) -> R<u32> {
    let slot = PLAT_PLAYERS.wrapping_add(idx.wrapping_shl(2));
    let player = rd32(c, slot);
    let mut result = 0xffff_fff8u32;
    if player != 0 {
        ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
        let (handle, is_bank) = read_player(c, player, |p| (p.handle, p.is_bank != 0));
        result = if is_bank {
            ssx3_game_sys::snd_util::call_set_aux_send(c, handle, effect_bus, send_level)?
        } else {
            ssx3_game_sys::sndstrm::call_adapt_set_aux_send(c, handle, effect_bus, send_level)?
        };
        ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
        with_player(c, player, |p| p.fx_level = send_level);
    }
    Ok(result)
}

// --- PATH_PlatGetTrackStatus. ------------------------------------------------------------------

/// Where a track is in what it plays, in milliseconds; both are 0 if nobody knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TrackPosition {
    pub elapsed_ms: u32,
    pub remaining_ms: u32,
}

/// Where [`track_status`] puts the position.
enum PositionOutput<'a> {
    Owned(&'a mut TrackPosition),
    /// The addresses of the elapsed and the remaining time.
    Guest([u32; 2]),
}

impl PositionOutput<'_> {
    fn set_elapsed(&mut self, c: &mut Cpu, ms: u32) {
        match self {
            Self::Owned(position) => position.elapsed_ms = ms,
            Self::Guest([elapsed, _]) => wr32(c, *elapsed, ms),
        }
    }

    fn set_remaining(&mut self, c: &mut Cpu, ms: u32) {
        match self {
            Self::Owned(position) => position.remaining_ms = ms,
            Self::Guest([_, remaining]) => wr32(c, *remaining, ms),
        }
    }

    fn remaining(&self, c: &mut Cpu) -> u32 {
        match self {
            Self::Owned(position) => position.remaining_ms,
            Self::Guest([_, remaining]) => rd32(c, *remaining),
        }
    }

    /// Whether the caller wants neither time.
    fn is_none(&self) -> bool {
        matches!(self, Self::Guest([0, 0]))
    }

    /// What the player keeps: the game stores the two output addresses where
    /// `PATH_PlatRefreshStatus` keeps milliseconds. An owned position has none: 0, the time the
    /// game gives when it does not know one.
    fn addresses(&self) -> [u32; 2] {
        match self {
            Self::Owned(_) => [0; 2],
            Self::Guest(addresses) => *addresses,
        }
    }
}

/// `int PATH_PlatGetTrackStatus(int track, int* elapsed, int* remaining)` (0x2aec58): asks the
/// sound driver what `track` plays, brings the player up to date and tells how far it is. -1
/// without a player, -2 if the player has no sound, else 0.
pub fn path_plat_get_track_status(c: &mut Cpu, track: u32, elapsed: u32, remaining: u32) -> R<i32> {
    track_status(c, track, &mut PositionOutput::Guest([elapsed, remaining]))
}

/// [`path_plat_get_track_status`] for typed callers, without the code: the position is 0 when
/// there is one.
pub(crate) fn track_position(c: &mut Cpu, track: u32) -> R<TrackPosition> {
    let mut position = TrackPosition::default();
    track_status(c, track, &mut PositionOutput::Owned(&mut position))?;
    Ok(position)
}

fn track_status(c: &mut Cpu, track: u32, out: &mut PositionOutput<'_>) -> R<i32> {
    let player = rd32(c, PLAT_PLAYERS.wrapping_add(track.wrapping_shl(2)));
    out.set_elapsed(c, 0);
    out.set_remaining(c, 0);
    if player == 0 {
        return Ok(ERR_NO_PLAYER);
    }
    let handle = with_player(c, player, |p| {
        p.busy = 1;
        p.handle
    });
    if (handle as i32) < 0 {
        return Ok(ERR_NO_STREAM);
    }
    with_player(c, player, |p| p.dirty = 1);
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    // `lb`: the byte sign-extended (the old body leaves it in `v0`).
    let is_bank = read_player(c, player, |p| p.is_bank as i8 as i64 as u64);
    let (status, left) = if is_bank != 0 {
        bank_track_status(c, player, is_bank, out)?
    } else {
        stream_track_status(c, player, out)?
    };
    let [elapsed, remaining] = out.addresses();
    with_player(c, player, |p| {
        p.elapsed = elapsed;
        p.remaining = remaining;
        p.status = status;
        p.dirty = 0;
    });
    c.g[V0][0] = left;
    guest_call::call_words(c, SND_SYS_LEAVE_CRITICAL, &[])?;
    Ok(0)
}

fn request(c: &mut Cpu, player: u32, idx: u32) -> u32 {
    read_player(c, player, |p| p.requests).wrapping_add(idx.wrapping_mul(RQ_STRIDE))
}

/// A player of a bank's sound `patch`, which it plays as its first request. Returns the
/// player's new status and what the game has in `v0` then, `is_bank` at first.
fn bank_track_status(
    c: &mut Cpu,
    player: u32,
    is_bank: u64,
    out: &mut PositionOutput<'_>,
) -> R<(u32, u64)> {
    let patch = read_player(c, player, |p| p.patch);
    if (patch as i32) < 0 {
        return Ok((ERR_HANDLE, is_bank));
    }
    let first = request(c, player, 0);
    if (read_request(c, first, |r| r.handle) as i32) < 0 {
        return Ok((ERR_HANDLE, sx(first)));
    }
    let bank = read_player(c, player, |p| p.handle);
    let sound = get_sound_info_value(c, bank, patch)?;
    let status = sound.code as u32;
    if sound.code >= 0 {
        let first = request(c, player, 0);
        let voice = sx(read_request(c, first, |r| r.handle));
        let ticks = guest_call::call_words(c, SND_TIME_REMAINING, &[voice])?;
        if (ticks as i64) < 0 {
            out.set_remaining(c, 0);
            let first = request(c, player, 0);
            with_request(c, first, |r| r.handle = NO_HANDLE);
            return Ok((status, sx(first)));
        }
        out.set_remaining(c, (ticks as u32).wrapping_mul(MS_PER_TICK));
        let seconds = float_from_u32(sound.sample_count).div(FpuF32::from_i32(sound.rate.into()));
        let length_ms = (seconds * FpuF32(MS_PER_SECOND)).to_i32() as u32;
        let remaining = out.remaining(c);
        out.set_elapsed(c, length_ms.wrapping_sub(remaining));
    }
    let remaining = out.remaining(c);
    let first = request(c, player, 0);
    with_request(c, first, |r| r.position = remaining);
    let first = request(c, player, 0);
    let length = read_request(c, first, |r| r.length);
    with_player(c, player, |p| p.buffered = length);
    let voice = read_request(c, first, |r| r.handle);
    let volume = ssx3_game_sys::snd::call_get_volume(c, voice)?;
    with_player(c, player, |p| p.volume = volume);
    let first = request(c, player, 0);
    let voice = read_request(c, first, |r| r.handle);
    with_player(c, player, |p| p.current = voice);
    Ok((status, sx(first)))
}

/// A player of a stream: its position is that of the last request that is playing. Returns the
/// player's new status and what the game has in `v0` then.
fn stream_track_status(c: &mut Cpu, player: u32, out: &mut PositionOutput<'_>) -> R<(u32, u64)> {
    let handle = read_player(c, player, |p| p.handle);
    let stream = get_status_value(c, handle)?;
    with_player(c, player, |p| p.buffered = 0);
    if stream.state as i32 >= request_count(c, player) {
        with_player(c, player, |p| p.busy = 0);
    }
    let mut idx = 0;
    let mut more = request_count(c, player) > 0;
    while more {
        update_request(c, player, idx, out)?;
        idx += 1;
        more = (idx as i32) < request_count(c, player);
        if more && event_due(c) {
            deliver_event_here(c, 0x002a_ee10);
        }
    }
    let handle = sx(read_player(c, player, |p| p.handle));
    let volume = guest_call::call_words(c, SNDSTRM_GET_VOLUME, &[handle])?;
    with_player(c, player, |p| p.volume = volume as u32);
    Ok((stream.code, volume))
}

fn request_count(c: &mut Cpu, player: u32) -> i32 {
    read_player(c, player, |p| p.request_count as i32)
}

fn update_request(c: &mut Cpu, player: u32, idx: u32, out: &mut PositionOutput<'_>) -> R<()> {
    let entry = request(c, player, idx);
    with_request(c, entry, |r| r.position = 0);
    let entry = request(c, player, idx);
    let handle = read_request(c, entry, |r| r.handle);
    if (handle as i32) < 0 {
        return Ok(());
    }
    let status = get_request_status_value(c, handle)?;
    let left_ms = match status.state {
        STATE_QUEUED => {
            let entry = request(c, player, idx);
            read_request(c, entry, |r| r.length)
        }
        STATE_INACTIVE | STATE_PLAYING => {
            out.set_elapsed(c, status.position_ms);
            out.set_remaining(c, status.remaining_ms);
            // The length of the request, for a caller that wants neither time.
            if out.is_none() {
                let entry = request(c, player, idx);
                let length = read_request(c, entry, |r| r.length);
                out.set_remaining(c, length);
            }
            out.remaining(c)
        }
        _ => {
            let entry = request(c, player, idx);
            with_request(c, entry, |r| r.handle = NO_HANDLE);
            return Ok(());
        }
    };
    let entry = request(c, player, idx);
    with_request(c, entry, |r| r.position = left_ms);
    with_player(c, player, |p| {
        p.pos_total = p.pos_total.wrapping_add(left_ms);
        p.buffered = p.buffered.wrapping_add(status.outstanding_ms);
    });
    let more_to_load = (status.outstanding_ms as i32) < status.remaining_ms as i32;
    if status.state == STATE_QUEUED || more_to_load {
        with_player(c, player, |p| p.busy = 0);
    }
    let handle = read_request(c, entry, |r| r.handle);
    with_player(c, player, |p| p.current = handle);
    Ok(())
}

/// The compiler's unsigned conversion: a word with the top bit set is halved, rounding to odd,
/// and the float doubled.
pub(crate) fn float_from_u32(v: u32) -> FpuF32 {
    if (v as i32) < 0 {
        let half = FpuF32::from_i32((v >> 1 | v & 1) as i32);
        half + half
    } else {
        FpuF32::from_i32(v as i32)
    }
}

// --- Speech instances and system. --------------------------------------------------------------

/// `cSpeechInstance::~cSpeechInstance(this, flags)` (0x2afb38): destroy the bank objects (count
/// at `+0xf0`, pointers at `+0xf4`), subtract the count from `gp+0x6c8`, free the two words of
/// each entry at `+0x8d4` (`+0xec` entries) and the `+0xd0`/`+0xcc` pointer pair, destroy the
/// instance's stream on the speech system's stream array (`gp+0x6c4`), and delete the object
/// when `flags & 1`.
pub fn speech_instance_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let bank_count = c.lw(this.wrapping_add(SPEECH_INST_BANK_COUNT)) as i32;
    if bank_count > 0 {
        let mut i: i32 = 0;
        let mut bank_ptr = this.wrapping_add(SPEECH_INST_BANKS);
        loop {
            let bank = rd32(c, bank_ptr);
            if bank != 0 {
                crate::bankmonitor_2::call_speech_bank_dtor(c, bank, 3)?;
            }
            let count = c.lw(this.wrapping_add(SPEECH_INST_BANK_COUNT)) as i32;
            i = i.wrapping_add(1);
            let more = (i as i64) < (count as i64);
            bank_ptr = bank_ptr.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002a_fb80);
            }
        }
    }
    let monitor = gp_word(c, GP_SPEECH_MONITOR);
    let banks = rd32(c, this.wrapping_add(SPEECH_INST_BANK_COUNT));
    set_gp_word(c, GP_SPEECH_MONITOR, monitor.wrapping_sub(banks));
    let entry_count = c.lw(this.wrapping_add(SPEECH_INST_ENTRY_COUNT)) as i32;
    if entry_count > 0 {
        let mut idx: i32 = 0;
        loop {
            let next = idx.wrapping_add(1);
            let off = (idx as u32).wrapping_shl(3);
            let mut word_ptr = this.wrapping_add(SPEECH_INST_ENTRY_WORDS).wrapping_add(off);
            let mut inner: i32 = 1;
            loop {
                let word = rd32(c, word_ptr);
                inner = inner.wrapping_sub(1);
                if word != 0 {
                    ssx3_game_mem::block_alloc::call_free(c, word)?;
                }
                word_ptr = word_ptr.wrapping_add(4);
                if !(inner >= 0) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002a_fbe8);
                }
            }
            let pair_a = this.wrapping_add(SPEECH_INST_ENTRY_A).wrapping_add(off);
            let pair_b = this.wrapping_add(SPEECH_INST_ENTRY_B).wrapping_add(off);
            let a = rd32(c, pair_a);
            if a != 0 {
                let b = rd32(c, pair_b);
                ssx3_game_mem::block_alloc::call_free(c, b)?;
                wr32(c, pair_a, 0);
                wr32(c, pair_b, 0);
            }
            let count = c.lw(this.wrapping_add(SPEECH_INST_ENTRY_COUNT)) as i32;
            idx = next;
            let more = (idx as i64) < (count as i64);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002a_fbd8);
            }
        }
    }
    let speech = gp_word(c, GP_SPEECH_SYSTEM);
    let stream_slot = rd32(c, this.wrapping_add(SPEECH_INST_STREAM));
    let array = rd32(c, speech);
    crate::streamsys::call_stream_array_destroy_stream(c, array, stream_slot)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `bool SpeechInstance_IsPlaying(SpeechInstance* this)` (0x2b07c0): whether the stream array
/// (`gp+0x6c4` -> stream array) reports this instance's stream (`+4`) as playing.
pub fn speech_instance_is_playing(c: &mut Cpu, this: u32) -> R<u32> {
    let speech = gp_word(c, GP_SPEECH_SYSTEM);
    let array = rd32(c, speech);
    let stream = rd32(c, this.wrapping_add(SPEECH_INST_STREAM));
    crate::streamsys::call_stream_array_is_playing(c, array, stream)
}

/// `void SpeechInstance_SetParam8c4(SpeechInstance* this, int value)` (0x2b07e8).
pub fn speech_instance_set_param8c4(c: &mut Cpu, this: u32, value: u32) {
    wr32(c, this.wrapping_add(SPEECH_INST_PARAM_8C4), value);
}

/// `void SpeechInstance_SetParam8c8(SpeechInstance* this, int value)` (0x2b07f0).
pub fn speech_instance_set_param8c8(c: &mut Cpu, this: u32, value: u32) {
    wr32(c, this.wrapping_add(SPEECH_INST_PARAM_8C8), value);
}

/// `cSpeechSys::~cSpeechSys(this, flags)` (0x2b0ae8): rewrite the system and nested manager
/// vtables (and, when `flags == 0`, build the two stack table copies and point the manager
/// objects at them), free the instance pointer at `+4`, clear `gp+0x6c4`, for `flags & 2`
/// destroy the stream array, bank manager and sound manager reference, and for `flags & 1`
/// delete the object.
pub fn speech_system_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    // The old 0x90-byte frame is lent whole: the two vtable copies in it stay in the managers'
    // vptrs.
    lend(c, 0x90, |c, local| -> R<()> {
        wr32(c, this.wrapping_add(SPEECH_SYS_VTABLE), VT_SPEECH_SYSTEM);
        let stream = rd32(c, this);
        let bank = rd32(c, stream);
        let sound = rd32(c, bank.wrapping_add(SOUNDSYS_SOUNDSYS_PTR));
        wr32(
            c,
            sound.wrapping_add(SOUNDSYS_VTABLE_SLOT),
            VT_SPEECH_SOUNDSYS,
        );
        let stream = rd32(c, this);
        let bank = rd32(c, stream);
        wr32(
            c,
            bank.wrapping_add(BANKMANAGER_MONITOR_VTABLE),
            VT_SPEECH_BANKMONITOR,
        );
        let stream = rd32(c, this);
        let bank = rd32(c, stream);
        wr32(
            c,
            bank.wrapping_add(BANKMANAGER_VTABLE),
            VT_SPEECH_BANKMANAGER,
        );
        if flags == 0 {
            copy_qwords(c, VT_SPEECH_SOUNDSYS, local, 4);
            let orig_sound = c.lhu(VT_SPEECH_SOUNDSYS.wrapping_add(8)) as u32;
            let stream = rd32(c, this);
            let bank = rd32(c, stream);
            let sound = rd32(c, bank.wrapping_add(SOUNDSYS_SOUNDSYS_PTR));
            wr32(c, sound.wrapping_add(SOUNDSYS_VTABLE_SLOT), local);
            let stream = rd32(c, this);
            let bank = rd32(c, stream);
            let sound = rd32(c, bank.wrapping_add(SOUNDSYS_SOUNDSYS_PTR));
            let delta = this.wrapping_sub(sound.wrapping_sub(SPEECH_SOUNDSYS_BASE));
            c.sh(local.wrapping_add(8), orig_sound.wrapping_add(delta) as u64);

            copy_qwords(c, VT_SPEECH_BANKMANAGER, local.wrapping_add(0x20), 7);
            let orig_bank = c.lhu(VT_SPEECH_BANKMANAGER.wrapping_add(8)) as u32;
            let stream = rd32(c, this);
            let bank = rd32(c, stream);
            wr32(
                c,
                bank.wrapping_add(BANKMANAGER_VTABLE),
                local.wrapping_add(0x20),
            );
            let stream = rd32(c, this);
            let bank = rd32(c, stream);
            let delta = this.wrapping_sub(bank.wrapping_sub(SPEECH_BANKMANAGER_BASE));
            c.sh(
                local.wrapping_add(0x28),
                orig_bank.wrapping_add(delta) as u64,
            );
        }
        let instance = speech_instances(c, this);
        if instance != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, instance)?;
        }
        let destroy_managers = flags & 2 != 0;
        set_gp_word(c, GP_SPEECH_SYSTEM, 0);
        if destroy_managers {
            let stream = rd32(c, this);
            crate::streamsys_4::call_stream_array_dtor(c, stream, 0)?;
            let stream = rd32(c, this);
            let bank = rd32(c, stream);
            crate::bankmanager_5::call_snd_bank_man_dtor(c, bank, 0)?;
            let stream = rd32(c, this);
            let bank = rd32(c, stream);
            let sound = rd32(c, bank.wrapping_add(SOUNDSYS_SOUNDSYS_PTR));
            crate::streamsys::call_sound_manager_ref_dtor(c, sound, 0)?;
        }
        if flags & 1 != 0 {
            ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
        }
        Ok(())
    })
}

/// `void SpeechSystem_LoadSpeechInf(SpeechSystem* this, int index, const char* section)`
/// (0x2b0f10): call `SpeechInstance_LoadSpeechInf(inst, index, section, 0)` for channel
/// `index` when it holds an instance (`a2` is a passed-through argument lane).
pub fn speech_system_load_speech_inf(c: &mut Cpu, this: u32, index: u32, section: u32) -> R<()> {
    let array = speech_instances(c, this);
    let instance = rd32(c, array.wrapping_add(index.wrapping_shl(2)));
    if instance != 0 {
        crate::speech_config::call_load_speech_inf(c, instance, index, section, 0)?;
    }
    Ok(())
}

/// `void SpeechSystem_SetInstanceParam8c4(SpeechSystem* this, int index, int value)`
/// (0x2b0fe8): `SpeechInstance_SetParam8c4(inst, value)` when the channel holds an instance.
pub fn speech_system_set_instance_param8c4(
    c: &mut Cpu,
    this: u32,
    index: u32,
    value: u32,
) -> R<()> {
    let array = speech_instances(c, this);
    let instance = rd32(c, array.wrapping_add(index.wrapping_shl(2)));
    if instance != 0 {
        call_speech_instance_set_param8c4(c, instance, value)?;
    }
    Ok(())
}

/// `void SpeechSystem_SetInstanceParam8c8(SpeechSystem* this, int index, int value)`
/// (0x2b1020): `SpeechInstance_SetParam8c8(inst, value)` when the channel holds an instance.
pub fn speech_system_set_instance_param_8c8(
    c: &mut Cpu,
    this: u32,
    index: u32,
    value: u32,
) -> R<()> {
    let array = speech_instances(c, this);
    let instance = rd32(c, array.wrapping_add(index.wrapping_shl(2)));
    if instance != 0 {
        call_speech_instance_set_param8c8(c, instance, value)?;
    }
    Ok(())
}

/// `void SpeechSystem_RequestEvent(SpeechSystem* this, int index, int playArg, void
/// (*callback)(int), int volumeArg, float radius)` (0x2b1058): store the position, the radius
/// (only when `radius > 0`) and the user info on the channel's instance, install the callback
/// pair when given, call `SPCH_ServiceChannel` with the old argument lanes, then clear the
/// callback pair and reset the instance's radius/position/user info (re-reading the array and
/// instance after the call as the old body does).
#[allow(clippy::too_many_arguments)]
pub fn speech_system_request_event(
    c: &mut Cpu,
    this: u32,
    index: u32,
    play_arg: u32,
    callback: u64,
    volume_arg: u32,
    radius: FpuF32,
) -> R<()> {
    let slot_off = index.wrapping_shl(2);
    let array = speech_instances(c, this);
    let instance = rd32(c, array.wrapping_add(slot_off));
    if instance == 0 {
        return Ok(());
    }
    wr32(c, instance.wrapping_add(SPEECH_INST_POSITION), play_arg);
    if FpuF32::ZERO.lt(radius) {
        let inst = speech_instance_at(c, this, slot_off);
        wr32(c, inst.wrapping_add(SPEECH_INST_RADIUS), radius.0);
    }
    let inst = speech_instance_at(c, this, slot_off);
    wr32(c, inst.wrapping_add(SPEECH_INST_USER_INFO), volume_arg);
    if callback != 0 {
        with_audio_base(c, this, SPEECH_SYS, |a| {
            a.speech_callback = callback as u32;
            a.speech_callback_instance = index as i32;
        });
    }
    ssx3_game_sys::speech::call_service_channel(c, index)?;
    let array = speech_instances(c, this);
    with_audio_base(c, this, SPEECH_SYS, |a| {
        a.speech_callback = 0;
        a.speech_callback_instance = -1;
    });
    let inst = rd32(c, array.wrapping_add(slot_off));
    wr32(c, inst.wrapping_add(SPEECH_INST_RADIUS), 0);
    let inst = speech_instance_at(c, this, slot_off);
    wr32(c, inst.wrapping_add(SPEECH_INST_POSITION), 0);
    let inst = speech_instance_at(c, this, slot_off);
    wr32(c, inst.wrapping_add(SPEECH_INST_USER_INFO), 0);
    Ok(())
}

/// `void SpeechSystem_FlushInstance(SpeechSystem* this, int index)` (0x2b1128): when the channel
/// holds an instance, set the flush flag (`gp+0x6cc`), call `SpeechSystem_RequestEvent(this,
/// index, 0, 0, 0)` with a zero `f12` four times, then clear the flag.
pub fn speech_system_flush_instance(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let array = speech_instances(c, this);
    let instance = rd32(c, array.wrapping_add(index.wrapping_shl(2)));
    if instance == 0 {
        return Ok(());
    }
    set_gp_word(c, GP_SPEECH_FLUSH, 1);
    let mut remaining: i32 = 3;
    loop {
        call_speech_system_request_event(c, this, index, 0, 0, 0, 0)?;
        remaining = remaining.wrapping_sub(1);
        if remaining >= 0 {
            if event_due(c) {
                deliver_event_here(c, 0x002b_1168);
            }
            continue;
        }
        break;
    }
    set_gp_word(c, GP_SPEECH_FLUSH, 0);
    Ok(())
}

/// `bool SpeechSystem_IsInstancePlaying(SpeechSystem* this, int index)` (0x2b11e8): whether the
/// channel holds an instance that is playing (0 when the channel is empty).
pub fn speech_system_is_instance_playing(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    let array = speech_instances(c, this);
    let slot = array.wrapping_add(index.wrapping_shl(2));
    let instance = rd32(c, slot);
    if instance == 0 {
        Ok(0)
    } else {
        call_speech_instance_is_playing(c, instance)
    }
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

fn a_path_plat_get_track_handle(c: &mut Cpu) {
    adapt(c, e_path_plat_get_track_handle)
}

fn e_path_plat_get_track_handle(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_plat_get_track_handle(c, a.w(0))))
}

fn a_path_plat_set_aux_send_2(c: &mut Cpu) {
    adapt(c, e_path_plat_set_aux_send_2)
}

fn e_path_plat_set_aux_send_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_plat_set_aux_send_2(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_path_plat_get_track_status(c: &mut Cpu) {
    adapt(c, e_path_plat_get_track_status)
}

fn e_path_plat_get_track_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        path_plat_get_track_status(c, a.w(0), a.w(1), a.w(2)).map(|code| code as u32)?,
    ))
}

fn a_speech_instance_dtor(c: &mut Cpu) {
    adapt(c, e_speech_instance_dtor)
}

fn e_speech_instance_dtor(c: &mut Cpu, a: &Args) -> Done {
    speech_instance_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_speech_instance_is_playing(c: &mut Cpu) {
    adapt(c, e_speech_instance_is_playing)
}

fn e_speech_instance_is_playing(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_instance_is_playing(c, a.w(0))?))
}

fn a_speech_instance_set_param8c4(c: &mut Cpu) {
    adapt(c, e_speech_instance_set_param8c4)
}

fn e_speech_instance_set_param8c4(c: &mut Cpu, a: &Args) -> Done {
    speech_instance_set_param8c4(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_speech_instance_set_param8c8(c: &mut Cpu) {
    adapt(c, e_speech_instance_set_param8c8)
}

fn e_speech_instance_set_param8c8(c: &mut Cpu, a: &Args) -> Done {
    speech_instance_set_param8c8(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_speech_system_dtor(c: &mut Cpu) {
    adapt(c, e_speech_system_dtor)
}

fn e_speech_system_dtor(c: &mut Cpu, a: &Args) -> Done {
    speech_system_dtor(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_speech_system_load_speech_inf(c: &mut Cpu) {
    adapt(c, e_speech_system_load_speech_inf)
}

fn e_speech_system_load_speech_inf(c: &mut Cpu, a: &Args) -> Done {
    speech_system_load_speech_inf(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_speech_system_set_instance_param8c4(c: &mut Cpu) {
    adapt(c, e_speech_system_set_instance_param8c4)
}

fn e_speech_system_set_instance_param8c4(c: &mut Cpu, a: &Args) -> Done {
    speech_system_set_instance_param8c4(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_speech_system_set_instance_param_8c8(c: &mut Cpu) {
    adapt(c, e_speech_system_set_instance_param_8c8)
}

fn e_speech_system_set_instance_param_8c8(c: &mut Cpu, a: &Args) -> Done {
    speech_system_set_instance_param_8c8(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_speech_system_request_event(c: &mut Cpu) {
    adapt(c, e_speech_system_request_event)
}

fn e_speech_system_request_event(c: &mut Cpu, a: &Args) -> Done {
    speech_system_request_event(c, a.w(0), a.w(1), a.w(2), a.d(3), a.w(4), a.f(0))?;
    Ok(Out::VOID)
}

fn a_speech_system_flush_instance(c: &mut Cpu) {
    adapt(c, e_speech_system_flush_instance)
}

fn e_speech_system_flush_instance(c: &mut Cpu, a: &Args) -> Done {
    speech_system_flush_instance(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_speech_system_is_instance_playing(c: &mut Cpu) {
    adapt(c, e_speech_system_is_instance_playing)
}

fn e_speech_system_is_instance_playing(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_system_is_instance_playing(
        c,
        a.w(0),
        a.w(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// PATH_PlatSetAuxSend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_set_aux_send_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002af4e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_set_aux_send_2)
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
        let r = path_plat_set_aux_send_2(c, x0, x1, x2);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechInstance_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_instance_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002afb38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_instance_dtor)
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
        let r = speech_instance_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechInstance_SetParam8c4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_instance_set_param8c4(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b07e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_instance_set_param8c4)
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
        speech_instance_set_param8c4(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechInstance_SetParam8c8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_instance_set_param8c8(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b07f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_instance_set_param8c8)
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
        speech_instance_set_param8c8(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b0ae8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_dtor)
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
        let r = speech_system_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechInstance_IsPlaying called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_instance_is_playing(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b07c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_instance_is_playing)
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
        let r = speech_instance_is_playing(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_RequestEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_request_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b1058;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_request_event)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            x0 as u64,
            x1 as u64,
            x2 as u64,
            ssx3_ee_rt::cpu::sx(x3),
            x4 as u64,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = speech_system_request_event(
            c,
            x0,
            x1,
            x2,
            ssx3_ee_rt::cpu::sx(x3),
            x4,
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_ec58,
        a_path_plat_get_track_status,
        "PATH_PlatGetTrackStatus",
    ),
    (
        0x002a_f480,
        a_path_plat_get_track_handle,
        "PATH_PlatGetTrackHandle",
    ),
    (
        0x002a_f4e0,
        a_path_plat_set_aux_send_2,
        "PATH_PlatSetAuxSend",
    ),
    (0x002a_fb38, a_speech_instance_dtor, "SpeechInstance_dtor"),
    (
        0x002b_07c0,
        a_speech_instance_is_playing,
        "SpeechInstance_IsPlaying",
    ),
    (
        0x002b_07e8,
        a_speech_instance_set_param8c4,
        "SpeechInstance_SetParam8c4",
    ),
    (
        0x002b_07f0,
        a_speech_instance_set_param8c8,
        "SpeechInstance_SetParam8c8",
    ),
    (0x002b_0ae8, a_speech_system_dtor, "SpeechSystem_dtor"),
    (
        0x002b_0f10,
        a_speech_system_load_speech_inf,
        "SpeechSystem_LoadSpeechInf",
    ),
    (
        0x002b_0fe8,
        a_speech_system_set_instance_param8c4,
        "SpeechSystem_SetInstanceParam8c4",
    ),
    (
        0x002b_1020,
        a_speech_system_set_instance_param_8c8,
        "SpeechSystem_SetInstanceParam8c8",
    ),
    (
        0x002b_1058,
        a_speech_system_request_event,
        "SpeechSystem_RequestEvent",
    ),
    (
        0x002b_1128,
        a_speech_system_flush_instance,
        "SpeechSystem_FlushInstance",
    ),
    (
        0x002b_11e8,
        a_speech_system_is_instance_playing,
        "SpeechSystem_IsInstancePlaying",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use crate::driver_fakes::{self, BASE, LOCK, OBJECT, Row, Script, UNLOCK};
    use crate::path_fakes;
    use ssx3_game_base::audio::SsxAudio;

    const GATE: u32 = DATA + 0x2260;
    const MAGIC: u32 = 0x5e20_0017;
    const RESULT: u32 = DATA + 0x2e000;
    const CFG: u32 = DATA + 0x2f000;
    const LEAF_SEEDS: u32 = 40;

    const CFG_SERVICE_RET: u32 = 0x00;
    const CFG_PLAY_RET: u32 = 0x04;
    const CFG_FX_RET: u32 = 0x08;
    const CFG_FX_RET2: u32 = 0x0c;
    const CFG_MUTATE: u32 = 0x10;
    const CFG_SELF: u32 = 0x14;
    const CFG_ALT_ARRAY: u32 = 0x18;
    const CFG_ALT_INST: u32 = 0x1c;

    const FIX: u32 = DATA + 0x30000;
    /// Past the audio system the speech system at `FIX` is a part of.
    const PAST_AUDIO: u32 = FIX + 0x3000;
    /// The callback and its instance at the service call.
    const SERVICE_SAW: u32 = PAST_AUDIO + 0x2800;
    /// `speech_instance`, from the speech system.
    const SPEECH_SYS_INSTANCES: u32 = 0x4;

    // Real `.rodata` vtable words (orig/SLUS_207.72) at 0x4838a0 / 0x4838c0.
    const RODATA_SOUNDSYS: [u32; 8] = [
        0x0000_fe40,
        0x0000_0000,
        0x0000_fe40,
        0x002b_0ae8,
        0x0000_0000,
        0x002a_df80,
        0x0000_0000,
        0x0000_0000,
    ];
    const RODATA_BANKMGR: [u32; 14] = [
        0x0000_fe38,
        0x0000_0000,
        0x0000_fe38,
        0x002b_0ae8,
        0x0000_0000,
        0x0028_beb8,
        0x0000_0000,
        0x0028_bee0,
        0x0000_0000,
        0x0028_bf10,
        0x0000_0000,
        0x0028_bf38,
        0x0000_0000,
        0x0000_0000,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_words(c: &mut Cpu, base: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(base.wrapping_add(4 * i as u32), *w);
        }
    }

    fn write_dtor_rodata(c: &mut Cpu) {
        put_words(c, VT_SPEECH_SOUNDSYS, &RODATA_SOUNDSYS);
        put_words(c, VT_SPEECH_BANKMANAGER, &RODATA_BANKMGR);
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
        fake_snd_enter s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| answer(c, 0);
        fake_snd_leave s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| answer(c, 0);
        fake_snd_setfx s13 OVERRIDE_003B88C8 f_003b88c8__generated |c| {
            let v = c.bus.read32(CFG + CFG_FX_RET);
            answer(c, v)
        };
        fake_sndstrm_setfx s13 OVERRIDE_003B8050 f_003b8050__generated |c| {
            let v = c.bus.read32(CFG + CFG_FX_RET2);
            answer(c, v)
        };
        fake_speech_bank_dtor s08 OVERRIDE_002AF900 f_002af900__generated |c| answer(c, 0);
        fake_mem_free s06 OVERRIDE_002523A8 f_002523a8__generated |c| answer(c, 1);
        fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_stream_destroy s08 OVERRIDE_002AABD0 f_002aabd0__generated |c| answer(c, 0);
        fake_stream_playing s08 OVERRIDE_002AB028 f_002ab028__generated |c| {
            let v = c.bus.read32(CFG + CFG_PLAY_RET);
            answer(c, v)
        };
        fake_inst_playing s08 OVERRIDE_002B07C0 f_002b07c0__generated |c| {
            let v = c.bus.read32(CFG + CFG_PLAY_RET);
            answer(c, v)
        };
        fake_load_speech_inf s08 OVERRIDE_002B0088 f_002b0088__generated |c| answer(c, 0);
        fake_inst_set8c4 s08 OVERRIDE_002B07E8 f_002b07e8__generated |c| answer(c, 0);
        fake_inst_set8c8 s08 OVERRIDE_002B07F0 f_002b07f0__generated |c| answer(c, 0);
        fake_spch_service s14 OVERRIDE_003D8040 f_003d8040__generated |c| {
            // What the callback of the real service would find.
            let speech = c.bus.read32(CFG + CFG_SELF);
            let (callback, index) = read_audio_base(c, speech, SPEECH_SYS, |a| {
                (a.speech_callback, a.speech_callback_instance)
            });
            c.bus.write32(SERVICE_SAW, callback);
            c.bus.write32(SERVICE_SAW + 4, index as u32);
            if c.bus.read32(CFG + CFG_MUTATE) != 0 {
                let alt = c.bus.read32(CFG + CFG_ALT_ARRAY);
                let inst2 = c.bus.read32(CFG + CFG_ALT_INST);
                crate::difftest::store32(c, speech.wrapping_add(SPEECH_SYS_INSTANCES), alt);
                for k in 0..4u32 {
                    c.bus.write32(alt.wrapping_add(k.wrapping_mul(4)), inst2);
                }
            }
            let v = c.bus.read32(CFG + CFG_SERVICE_RET);
            answer(c, v)
        };
        fake_request_event s08 OVERRIDE_002B1058 f_002b1058__generated |c| answer(c, 0);
        fake_stream_dtor s08 OVERRIDE_002AA648 f_002aa648__generated |c| answer(c, 0);
        fake_bank_man_dtor s07 OVERRIDE_0028BB10 f_0028bb10__generated |c| answer(c, 0);
        fake_sound_ref_dtor s08 OVERRIDE_002ADEE8 f_002adee8__generated |c| answer(c, 0);
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| answer(c, 0);
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn run_leaf(typed: fn(&mut Cpu), fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            LEAF_SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
            arm(c);
        });
    }

    // --- PATH_PlatGetTrackHandle. --------------------------------------------------------------
    // Branches: empty slot (-8), or a player record whose +0x14 word is read.

    wrapped!(new_get_track_handle, a_path_plat_get_track_handle);

    #[test]
    fn path_plat_get_track_handle_boundary() {
        run_leaf(new_get_track_handle, &|c, r, seed| {
            c.pc = 0x002a_f480;
            for i in 0..24u32 {
                put32(c, PLAT_PLAYERS + 4 * i, 0);
            }
            let idx = (seed % 24) as u32;
            let player = FIX + 0x100 * (seed % 4);
            fill(c, r, player, 0x70 / 4);
            if seed % 5 != 0 {
                put32(c, PLAT_PLAYERS + 4 * idx, player);
            }
            c.g[A0][0] = sx(idx);
        });
    }

    // --- PATH_PlatSetAuxSend (0x2af4e0). -------------------------------------------------------
    // Branches: empty slot (-8, no calls); stream player (mIsBankPlayer 0 -> SNDSTRM_setFxLevel)
    // and bank player (nonzero -> SND_setFxLevel); send level stored at +0x10; the callee's
    // return value is returned; sound lock enter/leave around the send.

    wrapped!(new_aux_send, a_path_plat_set_aux_send_2);

    #[test]
    fn path_plat_set_aux_send_2_boundary() {
        run_calls(new_aux_send, 0x002a_f4e0, 160, &|c, r, seed| {
            for i in 0..24u32 {
                put32(c, PLAT_PLAYERS + 4 * i, 0);
            }
            let idx = (seed % 24) as u32;
            let player = FIX + 0x100 * (seed % 4);
            fill(c, r, player, 0x70 / 4);
            put32(c, player + PL_HANDLE, r.next_u32());
            put32(c, player + PL_FX_LEVEL, r.next_u32());
            let bank = match seed % 4 {
                0 => 0u8,
                1 => 1u8,
                2 => 0x80u8,
                _ => 0xffu8,
            };
            c.bus.write8(player + PL_IS_BANK_PLAYER, bank);
            if seed % 7 != 0 {
                put32(c, PLAT_PLAYERS + 4 * idx, player);
            }
            let fx = r.next_u32() as i32;
            let fx2 = (r.next_u32() | 1) as i32;
            put32(c, CFG + CFG_FX_RET, fx as u32);
            put32(c, CFG + CFG_FX_RET2, fx2 as u32);
            c.g[A0][0] = sx(idx);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
        });
    }

    // --- PATH_PlatGetTrackStatus. ------------------------------------------------------------

    /// The output words, in fixture memory.
    const TIMES: u32 = BASE + 0xf000;

    /// Every player of [`path_fakes::player`]; the caller wants both times, or neither.
    fn track_status_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let track = driver_fakes::pick(r, &[0, 1, 23]);
        path_fakes::player(c, r, s, track, seed % path_fakes::PLAYER_SHAPES);
        fill(c, r, TIMES, 8);
        fill(c, r, 0, 4);
        let [elapsed, remaining] = driver_fakes::pick(
            r,
            &[
                [TIMES, TIMES + 4],
                [TIMES, TIMES + 4],
                [TIMES, TIMES],
                [0, TIMES],
                [TIMES, 0],
                [0, 0],
            ],
        );
        c.g[A0][0] = driver_fakes::pointer(r, track);
        c.g[A1][0] = sx(elapsed);
        c.g[A2][0] = sx(remaining);
    }

    const TRACK_STATUS: Row = Row {
        entry: 0x002a_ec58,
        table: TYPED,
        seeds: 900,
        unwind_seeds: 45,
        fixture: track_status_fixture,
        exits: &[
            (&[], Some(-1i64 as u64)),
            (&[], Some(-2i64 as u64)),
            (&[LOCK, UNLOCK], Some(0)),
            // A bank's sound that is unknown, one whose voice is gone, and one that plays.
            (&[LOCK, SND_GET_VOLUME, UNLOCK], Some(0)),
            (&[LOCK, LOCK, UNLOCK, SND_TIME_REMAINING, UNLOCK], Some(0)),
            (
                &[
                    LOCK,
                    LOCK,
                    UNLOCK,
                    SND_TIME_REMAINING,
                    SND_GET_VOLUME,
                    UNLOCK,
                ],
                Some(0),
            ),
            (&[LOCK, SNDSTRM_GET_VOLUME, UNLOCK], Some(0)),
        ],
        kept: &[],
        watch: &[path_fakes::PLAYERS, 0..0x10],
    };

    #[test]
    fn path_plat_get_track_status_boundary() {
        driver_fakes::check(TRACK_STATUS);
    }

    #[test]
    fn track_position_matches_pointer() {
        // Outside the memory that is compared.
        const OUT: [u32; 2] = [BASE + 0x1_0000, BASE + 0x1_0004];
        for seed in 0..TRACK_STATUS.seeds {
            let by_value = driver_fakes::run_form(TRACK_STATUS, seed, |c| {
                let track = arg(c, 0);
                let position = track_position(c, track).unwrap();
                [position.elapsed_ms, position.remaining_ms]
            });
            let by_pointer = driver_fakes::run_form(TRACK_STATUS, seed, |c| {
                for at in OUT {
                    wr32(c, at, 0x5a5a_5a5a);
                }
                let track = arg(c, 0);
                path_plat_get_track_status(c, track, OUT[0], OUT[1]).unwrap();
                // The player keeps the addresses, for which the value form has 0.
                for (at, out) in [PL_ELAPSED, PL_REMAINING].into_iter().zip(OUT) {
                    if rd32(c, OBJECT + at) == out {
                        wr32(c, OBJECT + at, 0);
                    }
                }
                OUT.map(|at| rd32(c, at))
            });
            assert!(by_value == by_pointer, "seed {seed}");
        }
    }

    // --- SpeechInstance_dtor. ------------------------------------------------------------------
    // Branches: flags bit 0 clear/set (delete); bank count <= 0 / > 0 with null and non-null bank
    // slots (SpeechBank_dtor(ptr, 3)); entry count <= 0 / > 0 with zero and non-zero words in the
    // two-word +0x8d4 slots (MEM_Free); +0xd0 pointer absent, or present with a zero/non-zero
    // +0xcc pointer (MEM_Free and both words cleared); gp+0x6c8 subtracts the bank count; the
    // stream destroy call with the stream array and the instance's +4 slot.

    #[test]
    fn speech_instance_dtor_boundary() {
        run_calls(a_speech_instance_dtor, 0x002a_fb38, 120, &|c, r, seed| {
            let this = FIX;
            fill(c, r, this, 0x900 / 4);
            let banks = match seed % 6 {
                0 => 0i32,
                1 => -1,
                2 => 1,
                3 => 2,
                4 => 3,
                _ => (r.next_u32() % 4) as i32,
            };
            put32(c, this + SPEECH_INST_BANK_COUNT, banks as u32);
            for i in 0..4u32 {
                let bank = if (seed.wrapping_add(i) % 3) == 0 {
                    0
                } else {
                    FIX + 0x2000 + 0x40 * (i & 3)
                };
                put32(c, this + SPEECH_INST_BANKS + 4 * i, bank);
            }
            let entries = match seed % 5 {
                0 => 0i32,
                1 => -1,
                2 => 1,
                3 => 2,
                _ => (r.next_u32() % 4) as i32,
            };
            put32(c, this + SPEECH_INST_ENTRY_COUNT, entries as u32);
            for i in 0..3u32 {
                let w0 = if (seed.wrapping_add(i) % 3) == 0 {
                    0
                } else {
                    FIX + 0x2200 + 4 * i
                };
                let w1 = if (seed.wrapping_add(i) % 2) == 0 {
                    0
                } else {
                    FIX + 0x2300 + 4 * i
                };
                put32(c, this + SPEECH_INST_ENTRY_WORDS + 8 * i, w0);
                put32(c, this + SPEECH_INST_ENTRY_WORDS + 8 * i + 4, w1);
                let a = if (seed.wrapping_add(i) % 4) == 0 {
                    0
                } else {
                    FIX + 0x2400 + 8 * i
                };
                let b = if (seed.wrapping_add(i) % 3) == 0 {
                    0
                } else {
                    FIX + 0x2500 + 8 * i
                };
                put32(c, this + SPEECH_INST_ENTRY_A + 8 * i, a);
                put32(c, this + SPEECH_INST_ENTRY_B + 8 * i, b);
            }
            put32(c, this + SPEECH_INST_STREAM, r.next_u32());
            put32(c, GAME_GP + GP_SPEECH_MONITOR, r.next_u32());
            let speech = FIX + 0x3000;
            let array = FIX + 0x3100;
            put32(c, speech, array);
            put32(c, GAME_GP + GP_SPEECH_SYSTEM, speech);
            let flags = [0u32, 1, 2, 3][(seed % 4) as usize];
            c.g[A0][0] = sx(this);
            c.g[A1][0] = sx(flags);
        });
    }

    // --- SpeechInstance_IsPlaying. -------------------------------------------------------------
    // One branch: the stream array at `gp+0x6c4` -> first word answers for the instance's +4
    // stream; the callee's result is returned.

    wrapped!(new_inst_playing, a_speech_instance_is_playing);

    #[test]
    fn speech_instance_is_playing_boundary() {
        run_calls(new_inst_playing, 0x002b_07c0, 40, &|c, r, _| {
            let speech = FIX;
            let array = FIX + 0x100;
            let instance = FIX + 0x200;
            fill(c, r, instance, 0x20 / 4);
            put32(c, speech, array);
            put32(c, GAME_GP + GP_SPEECH_SYSTEM, speech);
            put32(c, instance + SPEECH_INST_STREAM, r.next_u32());
            put32(c, CFG + CFG_PLAY_RET, r.next_u32());
            c.g[A0][0] = sx(instance);
        });
    }

    // --- SpeechInstance_SetParam8c4 / 8c8. -----------------------------------------------------
    // One branch each: the low 32 bits of the value are stored at +0x8c4 / +0x8c8.

    #[test]
    fn speech_instance_set_param8c4_boundary() {
        run_leaf(a_speech_instance_set_param8c4, &|c, r, _| {
            c.pc = 0x002b_07e8;
            fill(c, r, FIX, 0x900 / 4);
            c.g[A0][0] = sx(FIX);
            c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        });
    }

    #[test]
    fn speech_instance_set_param8c8_boundary() {
        run_leaf(a_speech_instance_set_param8c8, &|c, r, _| {
            c.pc = 0x002b_07f0;
            fill(c, r, FIX, 0x900 / 4);
            c.g[A0][0] = sx(FIX);
            c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        });
    }

    // --- SpeechSystem_dtor. --------------------------------------------------------------------
    // Branches: flags == 0 (stack copies of the two vtable tables from .rodata at 0x4838a0 /
    // 0x4838c0 with their patched deltas and frame pointers stored into the objects) vs nonzero
    // (including high-word-only, low-bit-only and all-ones flags); the instance pointer at +4
    // null/non-null (EA_MemFree); flags & 2 clear (no manager calls) or set (StreamArray_dtor,
    // SndBankMan_dtor, SoundManagerRef_dtor in order); flags & 1 clear/set (operator delete);
    // gp+0x6c4 always cleared.

    #[test]
    fn speech_system_dtor_boundary() {
        run_calls(a_speech_system_dtor, 0x002b_0ae8, 160, &|c, r, seed| {
            write_dtor_rodata(c);
            fill(c, r, FIX, 0x5000 / 4);
            let this = FIX;
            let jitter = (seed % 4) * 0x10;
            let stream = PAST_AUDIO + jitter;
            let bank = PAST_AUDIO + 0x200 + (seed % 5) * 0x20;
            let sound = PAST_AUDIO + 0x1000 + (seed % 6) * 0x20;
            let instance = PAST_AUDIO + 0x1200;
            put32(c, this, stream);
            put32(c, stream, bank);
            put32(c, bank + SOUNDSYS_SOUNDSYS_PTR, sound);
            put32(
                c,
                this + SPEECH_SYS_INSTANCES,
                if seed % 4 == 0 { 0 } else { instance },
            );
            let flags: u64 = match seed % 10 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x0000_0001_0000_0000,
                5 => 0xffff_ffff_ffff_ffff,
                6 => 0x8000_0000_0000_0000,
                7 => 4,
                8 => 0x0000_0000_0000_0002,
                _ => 0,
            };
            // Two seeds in three hold the audio system typed, with its block stale.
            if seed % 3 != 0 {
                adopt_stale::<SsxAudio>(c, this - SPEECH_SYS);
            }
            c.g[A0][0] = sx(this);
            c.g[A1][0] = flags;
        });
    }

    // --- SpeechSystem_LoadSpeechInf. -----------------------------------------------------------
    // Branches: channel holds no instance (no call) or an instance (SpeechInstance_LoadSpeechInf
    // with a0=instance, a1=index, a2=the passed-through section lane, a3=0).

    #[test]
    fn speech_system_load_speech_inf_boundary() {
        run_calls(
            a_speech_system_load_speech_inf,
            0x002b_0f10,
            120,
            &|c, r, seed| {
                let this = FIX;
                let array = PAST_AUDIO + 0x400;
                fill(c, r, this, 0x20 / 4);
                put32(c, this + SPEECH_SYS_INSTANCES, array);
                let idx = (seed % 4) as u32;
                for i in 0..4u32 {
                    let inst = if i == idx && seed % 2 != 0 {
                        PAST_AUDIO + 0x800 + 0x40 * i
                    } else {
                        0
                    };
                    put32(c, array + 4 * i, inst);
                }
                adopt_stale::<SsxAudio>(c, this - SPEECH_SYS);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(idx);
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
            },
        );
    }

    // --- SpeechSystem_SetInstanceParam8c4 / 8c8. -----------------------------------------------
    // Branches: empty channel (no call) and occupied channel (SpeechInstance_SetParam8c4/8c8
    // with a0=instance, a1=value).

    #[test]
    fn speech_system_set_instance_param8c4_boundary() {
        run_calls(
            a_speech_system_set_instance_param8c4,
            0x002b_0fe8,
            120,
            &|c, r, seed| {
                let this = FIX;
                let array = PAST_AUDIO + 0x400;
                fill(c, r, this, 0x20 / 4);
                for i in 0..4u32 {
                    put32(c, array + 4 * i, 0);
                }
                put32(c, this + SPEECH_SYS_INSTANCES, array);
                let idx = (seed % 4) as u32;
                if seed % 2 != 0 {
                    put32(c, array + 4 * idx, PAST_AUDIO + 0x800 + 0x40 * idx);
                }
                adopt_stale::<SsxAudio>(c, this - SPEECH_SYS);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(idx);
                c.g[A2][0] = sx(r.next_u32());
            },
        );
    }

    #[test]
    fn speech_system_set_instance_param_8c8_boundary() {
        run_calls(
            a_speech_system_set_instance_param_8c8,
            0x002b_1020,
            120,
            &|c, r, seed| {
                let this = FIX;
                let array = PAST_AUDIO + 0x400;
                fill(c, r, this, 0x20 / 4);
                for i in 0..4u32 {
                    put32(c, array + 4 * i, 0);
                }
                put32(c, this + SPEECH_SYS_INSTANCES, array);
                let idx = (seed % 4) as u32;
                if seed % 2 != 0 {
                    put32(c, array + 4 * idx, PAST_AUDIO + 0x800 + 0x40 * idx);
                }
                adopt_stale::<SsxAudio>(c, this - SPEECH_SYS);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(idx);
                c.g[A2][0] = sx(r.next_u32());
            },
        );
    }

    // --- SpeechSystem_RequestEvent. ------------------------------------------------------------
    // Branches: empty channel (no calls, no stores); occupied channel with radius <= 0
    // (zero, -0.0, negative, denormal that compares as zero) or > 0 (positive float, stored at
    // +0x8f4); callback null (fields untouched before the call) or non-null (callback pair stored
    // at +0xc/+0x10); SPCH_ServiceChannel called with a0=index, a1=index, a2=playArg,
    // a3=callback, t0=volumeArg and f12=radius; after the call the callback pair is cleared,
    // radius/position/user-info reset, and on some seeds the fake swaps the channel array and
    // instance to check the old body's re-reads.

    #[test]
    fn speech_system_request_event_boundary() {
        run_calls(
            a_speech_system_request_event,
            0x002b_1058,
            200,
            &|c, r, seed| {
                let this = FIX;
                let array = PAST_AUDIO + 0x400;
                let alt_array = PAST_AUDIO + 0x600;
                let inst = PAST_AUDIO + 0x800;
                let inst2 = PAST_AUDIO + 0x1800;
                fill(c, r, this, 0x40 / 4);
                fill(c, r, array, 0x20 / 4);
                fill(c, r, alt_array, 0x20 / 4);
                fill(c, r, inst, 0x910 / 4);
                fill(c, r, inst2, 0x910 / 4);
                for i in 0..4u32 {
                    put32(c, array + 4 * i, 0);
                }
                put32(c, this + SPEECH_SYS_INSTANCES, array);
                let idx = (seed % 4) as u32;
                if seed % 5 != 0 {
                    put32(c, array + 4 * idx, inst);
                }
                let edge = r.edge_f32();
                let radii = [
                    0u32,
                    0x8000_0000,
                    0x0000_0001,
                    0x3f80_0000,
                    0xbf80_0000,
                    0x3fc0_0000,
                    0x4120_0000,
                    0xc120_0000,
                    0x7f7f_ffff,
                    edge,
                ];
                let radius = radii[(r.next_u32() as usize) % radii.len()];
                c.f[12] = radius;
                c.f[13] = r.next_u32();
                let callback = match seed % 6 {
                    0 => 0u64,
                    1 => 0x0000_0001_0000_0000u64,
                    2 => 0xffff_ffff_ffff_ffffu64,
                    _ => sx(r.next_u32() | 1),
                };
                put32(c, CFG + CFG_SERVICE_RET, r.next_u32());
                put32(c, CFG + CFG_MUTATE, if seed % 3 == 0 { 1 } else { 0 });
                put32(c, CFG + CFG_SELF, this);
                put32(c, CFG + CFG_ALT_ARRAY, alt_array);
                put32(c, CFG + CFG_ALT_INST, inst2);
                adopt_stale::<SsxAudio>(c, this - SPEECH_SYS);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(idx);
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = callback;
                c.g[T0][0] = sx(r.next_u32());
            },
        );
    }

    // --- SpeechSystem_FlushInstance. -----------------------------------------------------------
    // Branches: empty channel (no calls, gp+0x6cc unchanged) and occupied channel (sets
    // gp+0x6cc=1, calls SpeechSystem_RequestEvent(this, index, 0, 0, 0) with f12=0 four times,
    // clears gp+0x6cc; the fake does not touch the flag).

    #[test]
    fn speech_system_flush_instance_boundary() {
        run_calls(
            a_speech_system_flush_instance,
            0x002b_1128,
            120,
            &|c, r, seed| {
                let this = FIX;
                let array = PAST_AUDIO + 0x400;
                fill(c, r, this, 0x20 / 4);
                for i in 0..4u32 {
                    put32(c, array + 4 * i, 0);
                }
                put32(c, this + SPEECH_SYS_INSTANCES, array);
                let idx = (seed % 4) as u32;
                if seed % 2 != 0 {
                    put32(c, array + 4 * idx, PAST_AUDIO + 0x800 + 0x40 * idx);
                }
                put32(c, GAME_GP + GP_SPEECH_FLUSH, r.next_u32() | 1);
                adopt_stale::<SsxAudio>(c, this - SPEECH_SYS);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(idx);
            },
        );
    }

    // --- SpeechSystem_IsInstancePlaying. -------------------------------------------------------
    // Branches: empty channel returns 0 without a call; occupied channel calls
    // SpeechInstance_IsPlaying(instance) and returns its result.

    wrapped!(new_sys_playing, a_speech_system_is_instance_playing);

    #[test]
    fn speech_system_is_instance_playing_boundary() {
        run_calls(new_sys_playing, 0x002b_11e8, 120, &|c, r, seed| {
            let this = FIX;
            let array = PAST_AUDIO + 0x400;
            fill(c, r, this, 0x20 / 4);
            for i in 0..4u32 {
                put32(c, array + 4 * i, 0);
            }
            put32(c, this + SPEECH_SYS_INSTANCES, array);
            let idx = (seed % 4) as u32;
            if seed % 2 != 0 {
                put32(c, array + 4 * idx, PAST_AUDIO + 0x800 + 0x40 * idx);
            }
            put32(c, CFG + CFG_PLAY_RET, r.next_u32());
            adopt_stale::<SsxAudio>(c, this - SPEECH_SYS);
            c.g[A0][0] = sx(this);
            c.g[A1][0] = sx(idx);
        });
    }
}
