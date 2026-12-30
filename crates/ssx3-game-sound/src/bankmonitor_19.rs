//! `bankmonitor_19` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-19`): the two
//! PATH voice ramp steppers, the music-player stream-handle/delay wrappers, the PATH platform
//! init, song-instance creation, the music base-volume fade step, the bank parameter-bank
//! reset/push helpers, the input-preprocessing tail thunk and the encoder buffer-size query.
//!
//! The game objects stay in guest RAM at their addresses and layouts because other areas are
//! still register-level; fields are accessed through named offsets. Calls to every other
//! function stay calls by address (with the full register arguments the old bodies leave set,
//! including the stale `a3` the path ramp calls carry and the eighth-register arguments of
//! `SongInstance_Create`), so the call logs match the old bodies'.
//!
//! The two ramp steppers use `FpuF32` for every operation and comparison (the PS2 divide,
//! truncate and compare rules are observable in the level argument and the branches), including
//! the unsigned-tick-to-float conversion sequence. `BankMonitor_ResetCurrentParams` /
//! `BankMonitor_PushDefaultParams` copy the 24-byte default record with the unaligned `ldl`/
//! `ldr`/`sdl`/`sdr` pairs (`Addr::read_u64_unaligned`/`write_u64_unaligned`), keep each
//! array-pointer and index read at its original point (the fixture includes a store aliasing
//! the index field), and leave the old `v0` (the `+0x7c` pointer word). `SongInstance_Create`
//! lends 0x10 bytes of stack only for the ninth (stack) constructor argument.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves (apart from
//! the ninth-argument word), stale scratch registers the old bodies leave for callees that do
//! not read them, and the unreachable negative-duration conversion branch of the two ramp
//! steppers (the 16-bit duration is zero-extended). Kernel services: none.

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::{GuestFn, call_indirect};
use ssx3_game_base::audio::{BANK_MONITOR, MUSIC_SYS, SsxAudio, read_audio_base, with_audio_base};
use ssx3_game_base::pathfinder::{PathTrack, read_track, with_track};
use ssx3_game_base::scratch::lend;

use crate::soundsys_10::set_position;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SONG_INSTANCE_GET_STREAM_HANDLE: u32 = 0x002b_2488;
const SONG_INSTANCE_APPLY_DELAY_PARAMS: u32 = 0x002b_2850;
const PATH_PLAT_SET_AUX_SEND: u32 = 0x002a_f4e0;
const PATH_PLAT_SET_DRY_LEVEL: u32 = 0x002a_f580;
const SND_REGISTER_CLIENT: u32 = 0x003b_5910;
const SND_REGISTER_SYNC_TASK: u32 = 0x003e_57f8;
const C_MEMMAN_ALLOC: u32 = 0x0031_7d70;
const SONG_INSTANCE_CTOR: u32 = 0x002b_1c50;
const PLAY_OPTS_RESET_DEFAULTS: u32 = 0x003b_a020;
const MEMSET: u32 = 0x0041_6210;
const INPUT_PREPROC_RUN: u32 = 0x0032_5f48;

// --- Guest data and offsets. -------------------------------------------------------------------

/// PATH player state: the selected player pointer at `0x450000 - 0xbe0` and the PATH tick at
/// `0x450000 - 0xbc8`.
const PATH_SELECTED_PLAYER: u32 = 0x0044_f420;
const PATH_TICK: u32 = 0x0044_f438;

/// The voice ramps (the voice is a `PathTrack`): the effect-send ramp keeps its current, spare
/// and target bytes in `dry` (`+0x14..`) with its start tick in `dry_tick` (`+0x10`) and uses
/// the player's second ramp setting (mode word `+0x20`, duration halfword `+0x1c`); the dry ramp
/// keeps them in `send` (`+0x1c..`) and `send_tick` (`+0x18`) and uses the third setting
/// (`+0x28` / `+0x24`).
#[derive(Clone, Copy)]
enum Ramp {
    Aux,
    Dry,
}

impl Ramp {
    /// The current, spare and target bytes.
    fn bytes(self, t: &PathTrack) -> [u8; 3] {
        match self {
            Ramp::Aux => t.dry,
            Ramp::Dry => t.send,
        }
    }

    /// The tick the ramp started at.
    fn tick(self, t: &PathTrack) -> u32 {
        match self {
            Ramp::Aux => t.dry_tick,
            Ramp::Dry => t.send_tick,
        }
    }

    /// Clear the ramp: the bytes -1, the tick 0.
    fn clear(self, t: &mut PathTrack) {
        match self {
            Ramp::Aux => {
                t.dry = [0xff; 3];
                t.dry_tick = 0;
            }
            Ramp::Dry => {
                t.send = [0xff; 3];
                t.send_tick = 0;
            }
        }
    }

    /// The player's mode word and duration halfword offsets.
    fn setting(self) -> (u32, u32) {
        match self {
            Ramp::Aux => (AUX_MODE, AUX_DUR),
            Ramp::Dry => (DRY_MODE, DRY_DUR),
        }
    }
}

const AUX_MODE: u32 = 0x20;
const AUX_DUR: u32 = 0x1c;
const DRY_MODE: u32 = 0x28;
const DRY_DUR: u32 = 0x24;

/// The voice offsets the fixture writes.
#[cfg(test)]
const AUX_CUR: u32 = 0x14;
#[cfg(test)]
const AUX_TARGET: u32 = 0x16;
#[cfg(test)]
const AUX_START: u32 = 0x10;
#[cfg(test)]
const DRY_CUR: u32 = 0x1c;
#[cfg(test)]
const DRY_TARGET: u32 = 0x1e;
#[cfg(test)]
const DRY_START: u32 = 0x18;

const MINUS_ONE_F32: u32 = 0xbf80_0000;
const TWENTY_FIVE_F32: u32 = 0x41c8_0000;

/// `MusicPlayer`: current song instance (`+0x408`), the fade record read by 0x2b3e20
/// (song pointer `+0x408`, step/cur floats `+0x40c`/`+0x410`, target int `+0x414`), and the
/// song instance's base-volume byte (`+0x40`).
#[cfg(test)]
const MP_SONG: u32 = 0x408;
#[cfg(test)]
const FADE_SONG: u32 = 0x408;
#[cfg(test)]
const FADE_STEP: u32 = 0x40c;
#[cfg(test)]
const FADE_CUR: u32 = 0x410;
#[cfg(test)]
const FADE_TARGET: u32 = 0x414;
const SONG_BASE_VOLUME: u32 = 0x40;

/// `PATH_PlatInit`: the 24 path-player slots at `0x4d3e98` (4 bytes each) and the 24 bank
/// records at `0x4d3ef8` (0x28 bytes each: three `-1` words and a zero at `+0x18`).
const PATH_PLAYER_SLOTS: u32 = 0x004d_3e98;
const PATH_PLAYER_SLOT_COUNT: u32 = 24;
const PATH_BANK_RECORDS: u32 = 0x004d_3ef8;
const PATH_BANK_RECORD_SIZE: u32 = 0x28;
const PATH_BANK_RECORD_CLEAR: u32 = 0x18;

/// `PATH_PlatInit` gp-relative words: the client callback/id, the registered print/alloc/free
/// hook table and the sync-task/update table.
const GP_CLIENT_ID: u32 = 0x6ac;
const GP_CLIENT_CB: u32 = 0x6a8;
const GP_HOOKS: u32 = 0x690;
const GP_ALLOC_FREE_A: u32 = 0x694;
const GP_ALLOC_FREE_B: u32 = 0x69c;
const GP_HOOK_PAIR_A: u32 = 0x6a0;
const GP_HOOK_PAIR_B: u32 = 0x6a4;

/// `cSongInstance_Create`: the 0xc4-byte allocation with the `"SongInstance"` tag at
/// `0x4833e0`; the constructor's stack argument sits at the caller's `sp+0`.
const SONG_INSTANCE_SIZE: u32 = 0xc4;
const SONG_INSTANCE_TAG: u32 = 0x0048_33e0;

/// The bank monitor base inside its bank manager (`bm + 0x1d8`).
const MONITOR_OFFSET: u32 = 0x1d8;

/// `cSndPlayOpts` parameter bank layout (offsets on the bank passed as `self`).
const OPT_DEFAULT: u32 = 0x04;
#[cfg(test)]
const OPT_INST: u32 = 0x1c;
#[cfg(test)]
const OPT_CURRENT: u32 = 0x20;
#[cfg(test)]
const OPT_POS_STATIC: u32 = 0x34;
#[cfg(test)]
const OPT_BASE_VOL: u32 = 0x38;
#[cfg(test)]
const OPT_VOL_CONTROL: u32 = 0x3c;
const OPT_CALLBACK: u32 = 0x40;
#[cfg(test)]
const OPT_PTR: u32 = 0x60;
#[cfg(test)]
const OPT_VIEWPORT: u32 = 0x64;
#[cfg(test)]
const OPT_VANISH: u32 = 0x68;
#[cfg(test)]
const OPT_RADIUS: u32 = 0x6c;
#[cfg(test)]
const OPT_DELAY: u32 = 0x70;
#[cfg(test)]
const OPT_EXTERNAL_VOL: u32 = 0x74;
#[cfg(test)]
const OPT_MAP_TO_MAX_VOL: u32 = 0x78;
#[cfg(test)]
const OPT_CLOSE_ON_END: u32 = 0x7c;
#[cfg(test)]
const OPT_TWO_PLAYER_PAN: u32 = 0x80;
#[cfg(test)]
const OPT_TWO_PLAYER_SIDE: u32 = 0x84;
const SNDPLAYOPTS_RECORD_SIZE: u32 = 0x18;
const CALLBACK_SLOT_SIZE: u32 = 8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A word of the audio system around the music system at `this`.
fn mu<T>(c: &mut Cpu, this: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, this, MUSIC_SYS, f)
}

/// Change the audio system around the music system at `this`.
fn mu_mut<T>(c: &mut Cpu, this: u32, f: impl FnOnce(&mut SsxAudio) -> T) -> T {
    with_audio_base(c, this, MUSIC_SYS, f)
}

/// A word of the audio system around the bank monitor / play options at `mon`.
fn mon_get<T>(c: &mut Cpu, mon: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, mon, BANK_MONITOR, f)
}

/// Change the audio system around the bank monitor / play options at `mon`.
fn mon_set<T>(c: &mut Cpu, mon: u32, f: impl FnOnce(&mut SsxAudio) -> T) -> T {
    with_audio_base(c, mon, BANK_MONITOR, f)
}

/// Call `f` with whole 64-bit `a0`..`a3` (leaving `t0`..`t3` untouched), returning to `JOB_RA`.
fn call_regs4(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<()> {
    icall(c, f, &Args::whole(&a))?;
    Ok(())
}

/// Call `f` with whole 64-bit `a0`..`a3` and `t0`..`t3`, returning to `JOB_RA`.
fn call_words8(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<()> {
    icall(c, f, &Args::whole(&a))?;
    Ok(())
}

/// The common epilogue of functions whose old body saves `ra` in a 0x10/0x20 frame.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- PATH voice ramp steppers. -----------------------------------------------------------------

/// `void PATHI_stepSendRamp(Voice* v)` (0x3d5cc0) and `void PATHI_stepDryRamp(Voice* v)`
/// (0x3d5ee8): step a voice's effect-send / dry-level ramp along the selected player's ramp
/// setting (mode 1 linear, 2 square, 3 inverse-25; other modes leave the curve at -1 and skip
/// the call), applying the finished target or the interpolated level through
/// `PATH_PlatSetAuxSend(handle, 0, level)` / `PATH_PlatSetDryLevel(handle, level)`, and
/// clearing the ramp to -1/0 once it has run out. All arithmetic uses `FpuF32` in the old
/// operation order (the level value, comparisons and truncated argument are observable).
fn step_ramp(c: &mut Cpu, track: u32, a3_in: u64, ramp: Ramp) -> R<()> {
    let dry = matches!(ramp, Ramp::Dry);
    let (mode_off, dur_off) = ramp.setting();
    // `lb`: the bytes sign-extended.
    let signed = |b: u8| b as i8 as i64 as u64;
    let player = rd32(c, PATH_SELECTED_PLAYER);
    let [cur_b, _, target_b] = read_track(c, track, |t| ramp.bytes(t)).map(signed);
    let mut diff = FpuF32::from_i32(target_b as i32) - FpuF32::from_i32(cur_b as i32);
    let mut curve = FpuF32(MINUS_ONE_F32);
    let mode_word = rd32(c, player.wrapping_add(mode_off));
    let dur = c.lhu(player.wrapping_add(dur_off)) as u32;
    let mode = mode_word & 0x7f;
    let pos = !diff.lt(FpuF32::ZERO);
    let tick = rd32(c, PATH_TICK);
    let start = read_track(c, track, |t| ramp.tick(t));
    let delta = tick.wrapping_sub(start);
    let ticks = if (delta as i32) >= 0 {
        FpuF32::from_i32(delta as i32)
    } else {
        let halved = (delta >> 1) | (delta & 1);
        let f = FpuF32::from_i32(halved as i32);
        f + f
    };
    let dur_f = FpuF32::from_i32(dur as i32);
    let mut elapsed = ticks.div(dur_f);
    let one = FpuF32::ONE;
    let packed = ((dur & 0xffff) << 16) | ((a3_in as u32) & 0xff00) | ((pos as u32) << 7) | mode;
    let packed64 = sx(packed);

    if one.le(elapsed) {
        let (handle, target) = read_track(c, track, |t| (sx(t.handle), signed(ramp.bytes(t)[2])));
        if dry {
            call_regs4(
                c,
                PATH_PLAT_SET_DRY_LEVEL,
                [handle, target, 0xffff_ffff_ffff_ff80u64, packed64],
            )?;
        } else {
            call_regs4(c, PATH_PLAT_SET_AUX_SEND, [handle, 0, target, packed64])?;
        }
        with_track(c, track, |t| ramp.clear(t));
        c.g[V0][0] = u64::MAX;
        return Ok(());
    }

    if pos {
        elapsed = one - elapsed;
    }
    match mode {
        2 => {
            let sq = elapsed * elapsed;
            curve = one - sq;
        }
        1 => curve = one - elapsed,
        3 => {
            let inv = one.div(elapsed);
            curve = inv.div(FpuF32(TWENTY_FIVE_F32));
        }
        _ => {}
    }
    let [cur, _, tgt] = read_track(c, track, |t| ramp.bytes(t)).map(signed);
    let low_is_target = (tgt as i64) < (cur as i64);
    let mut low = FpuF32::from_i32(cur as i32);
    if low_is_target {
        low = FpuF32::from_i32(tgt as i32);
    }
    if diff.lt(FpuF32::ZERO) {
        diff = -diff;
    }
    if !FpuF32::ZERO.le(curve) || !curve.le(FpuF32::ONE) {
        // The old body exits here with the `target < current` comparison flag in v0.
        c.g[V0][0] = low_is_target as u64;
        return Ok(());
    }
    let scaled = diff * curve;
    let value = low + scaled;
    let value_u32 = value.to_i32() as u32;
    let value64 = sx(value_u32);
    let handle = sx(read_track(c, track, |t| t.handle));
    if dry {
        call_regs4(
            c,
            PATH_PLAT_SET_DRY_LEVEL,
            [handle, value64, 0xffff_ffff_ffff_ff80u64, packed64],
        )?;
    } else {
        call_regs4(c, PATH_PLAT_SET_AUX_SEND, [handle, 0, value64, packed64])?;
    }
    Ok(())
}

/// `void PATH_TrackUpdateAuxSendFade(Voice* v)` (0x3d5cc0): step the effect-send ramp.
pub fn path_track_update_aux_send_fade(c: &mut Cpu, track: u32, a3_in: u64) -> R<()> {
    step_ramp(c, track, a3_in, Ramp::Aux)
}

/// `void PATH_TrackUpdateFade3(Voice* v)` (0x3d5ee8): step the dry-level ramp.
pub fn path_track_update_fade3(c: &mut Cpu, track: u32, a3_in: u64) -> R<()> {
    step_ramp(c, track, a3_in, Ramp::Dry)
}

// --- Music player wrappers. --------------------------------------------------------------------

/// `int MusicPlayer_GetSongStreamHandle(MusicPlayer* self)` (0x2bac38): the current song
/// instance's stream handle, or -1 without a song instance.
pub fn music_player_get_song_stream_handle(
    c: &mut Cpu,
    this: u32,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<()> {
    let song = mu(c, this, |a| a.music_song_instance as i32 as i64 as u64);
    if song == 0 {
        c.g[V0][0] = u64::MAX;
        return Ok(());
    }
    call_regs4(c, SONG_INSTANCE_GET_STREAM_HANDLE, [song, a1, a2, a3])
}

/// `void MusicPlayer_ApplyDelayParams(MusicPlayer* self, ...)` (0x2bac98): form the
/// `(song instance, self)` pair (the remaining register arguments are passed through).
pub fn music_player_apply_delay_params(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<()> {
    let song = mu(c, this as u32, |a| {
        a.music_song_instance as i32 as i64 as u64
    });
    call_regs4(c, SONG_INSTANCE_APPLY_DELAY_PARAMS, [song, this, a2, a3])
}

// --- PATH platform init. -----------------------------------------------------------------------

/// `int PATH_PlatInit(void* cb, int id)` (0x2ae048): clear the 24 path-player slots and bank
/// records, store the client callback/id in the gp block, register the 100 Hz client and the
/// sync task, and install the print/alloc/free hook table in the gp block. Returns the address
/// left in v0 (`0x2ae000`).
pub fn path_plat_init(c: &mut Cpu, a0: u64, a1: u64) -> R<()> {
    for i in 0..PATH_PLAYER_SLOT_COUNT {
        c.sw(PATH_PLAYER_SLOTS.wrapping_add(i * 4), 0);
        let base = PATH_BANK_RECORDS.wrapping_add(i * PATH_BANK_RECORD_SIZE);
        c.sw(base.wrapping_add(8), 0xffff_ffff);
        c.sw(base.wrapping_add(4), 0xffff_ffff);
        c.sw(base, 0xffff_ffff);
        c.sw(base.wrapping_add(PATH_BANK_RECORD_CLEAR), 0);
        if i + 1 < PATH_PLAYER_SLOT_COUNT && event_due(c) {
            deliver_event_here(c, 0x002a_e070);
        }
    }
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(GP_CLIENT_CB), a0 as u32);
    wr32(c, gp.wrapping_add(GP_CLIENT_ID), a1 as u32);
    call_regs4(c, SND_REGISTER_CLIENT, [a1, a1, u64::MAX, a0])?;
    let a3_after_first = c.g[A3][0];
    call_regs4(
        c,
        SND_REGISTER_SYNC_TASK,
        [sx(0x002a_e020), 5, 0x64, a3_after_first],
    )?;
    wr32(c, gp.wrapping_add(GP_HOOKS), 0x003e_6070);
    wr32(c, gp.wrapping_add(GP_ALLOC_FREE_A), 0x0041_75c8);
    wr32(c, gp.wrapping_add(GP_ALLOC_FREE_B), 0x0025_2fa0);
    wr32(c, gp.wrapping_add(GP_HOOK_PAIR_A), 0x0025_26b8);
    wr32(c, gp.wrapping_add(GP_HOOK_PAIR_B), 0x002a_e000);
    c.g[V0][0] = sx(0x002a_e000);
    Ok(())
}

// --- Song instance creation. -------------------------------------------------------------------

/// `SongInstance* SongInstance_Create(a0..a3, t0..t3)` (0x2b1b98): allocate the 0xc4-byte
/// song instance with the `"SongInstance"` tag and run the constructor with the arguments
/// forwarded (t0's low byte sign-extended into t1; t3's low word as the ninth stack argument).
pub fn song_instance_create(c: &mut Cpu, a: [u64; 8]) -> R<()> {
    let s0 = (a[4] as u8 as i8 as i64) as u64;
    // The constructor's ninth argument, at its `sp + 0`.
    lend(c, 0x10, |c, frame| {
        call_words8(
            c,
            C_MEMMAN_ALLOC,
            [
                SONG_INSTANCE_SIZE as u64,
                SONG_INSTANCE_TAG as u64,
                0,
                0,
                a[4],
                a[5],
                a[6],
                a[7],
            ],
        )?;
        let alloc_v0 = c.g[V0][0];
        c.sw(frame, a[7]);
        call_words8(
            c,
            SONG_INSTANCE_CTOR,
            [alloc_v0, a[0], a[1], a[2], a[3], s0, a[5], a[6]],
        )
    })
}

// --- Music base-volume fade. -------------------------------------------------------------------

/// `bool func_002B3E20(Fade* self)` (0x2b3e20): advance the current base volume by the step
/// (stored back), and write the song's base volume as the truncated current value while
/// fading or as the target byte once the target is reached; returns 1 at the target, 0 while
/// still fading.
pub fn bank_monitor_fade_step(c: &mut Cpu, this: u32) -> u32 {
    let step = FpuF32(mu(c, this, |a| a.music_fade_step.to_bits()));
    let cur = FpuF32(mu(c, this, |a| a.music_fade_volume.to_bits()));
    let new = cur + step;
    mu_mut(c, this, |a| a.music_fade_volume = f32::from_bits(new.0));
    let mut fading = false;
    if FpuF32::ZERO.lt(step) {
        let target = FpuF32::from_i32(mu(c, this, |a| a.music_fade_target));
        if new.lt(target) {
            fading = true;
        }
    }
    if !fading {
        let target = FpuF32::from_i32(mu(c, this, |a| a.music_fade_target));
        if step.lt(FpuF32::ZERO) && target.lt(new) {
            fading = true;
        }
    }
    if fading {
        let song = mu(c, this, |a| a.music_song_instance);
        // The old fading path reloads the stored current value (`+0x410`) and truncates it.
        let stored = FpuF32(mu(c, this, |a| a.music_fade_volume.to_bits()));
        let value = stored.to_i32() as u32;
        c.sb(song.wrapping_add(SONG_BASE_VOLUME), value as u64);
        0
    } else {
        let song = mu(c, this, |a| a.music_song_instance);
        let target = mu(c, this, |a| a.music_fade_target as i8 as i64 as u64);
        c.sb(song.wrapping_add(SONG_BASE_VOLUME), target);
        1
    }
}

// --- Bank parameter-bank helpers. --------------------------------------------------------------

/// `void BankMonitor_InitCurrentPlayParams(BankMonitor* self)` (0x2b9338): reset the current
/// play-params record at `*(self+0x20) + *(self+0x1c)*0x18` (remaining register arguments are
/// passed through to the callee).
pub fn bank_monitor_init_current_play_params(
    c: &mut Cpu,
    this: u32,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<()> {
    let kind = mon_get(c, this, |a| a.opts_inst as u32);
    let base = mon_get(c, this, |a| a.opts_current);
    let entry = base.wrapping_add(kind.wrapping_mul(SNDPLAYOPTS_RECORD_SIZE));
    call_regs4(c, PLAY_OPTS_RESET_DEFAULTS, [sx(entry), a1, a2, a3])
}

/// Store one word in a per-level array (`base[field] + (kind << shift) + extra`), re-reading
/// the level index and the array pointer at the old body's point.
fn opts_array_store(
    c: &mut Cpu,
    this: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let kind = mon_get(c, this, |a| a.opts_inst as u32);
    let base = mon_get(c, this, field);
    let at = base
        .wrapping_add(kind.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// Shared body of `BankMonitor_ResetCurrentParams` (0x2b93b8, `push == false`) and
/// `BankMonitor_PushDefaultParams` (0x2b95b0, `push == true`): copy the 24-byte default record
/// into `recs[kind]`, reset the per-level arrays, zero the callback slot with `memset`, and
/// store the default values from `+0x60` through `+0x7c`. The final `v0` is the old body's
/// leftover `+0x7c` array pointer.
fn opts_reset(c: &mut Cpu, this: u32, push: bool) -> R<()> {
    if push {
        let next = mon_get(c, this, |a| a.opts_inst as u32).wrapping_add(1);
        mon_set(c, this, |a| a.opts_inst = next as i32);
    }
    let kind = mon_get(c, this, |a| a.opts_inst as u32);
    let recs = mon_get(c, this, |a| a.opts_current);
    let rec = recs.wrapping_add(kind.wrapping_mul(SNDPLAYOPTS_RECORD_SIZE));
    let q0 = Addr(this.wrapping_add(OPT_DEFAULT)).read_u64_unaligned(c);
    let q1 = Addr(this.wrapping_add(OPT_DEFAULT + 8)).read_u64_unaligned(c);
    let q2 = Addr(this.wrapping_add(OPT_DEFAULT + 16)).read_u64_unaligned(c);
    Addr(rec).write_u64_unaligned(c, q0);
    Addr(rec.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(rec.wrapping_add(16)).write_u64_unaligned(c, q2);

    let kind = mon_get(c, this, |a| a.opts_inst as u32);
    set_position(c, this.wrapping_sub(MONITOR_OFFSET), kind, 0);
    opts_array_store(c, this, |a| a.opts_pos_static, 2, 0, 0);

    // vals[idx] = (int)(i8)recs[idx].first_byte, with the array address computed first.
    let kind_vals = mon_get(c, this, |a| a.opts_inst as u32);
    let base_vol = mon_get(c, this, |a| a.opts_base_vol);
    let vals_at = (kind_vals.wrapping_shl(2)).wrapping_add(base_vol);
    let kind_rec = mon_get(c, this, |a| a.opts_inst as u32);
    let recs_rec = mon_get(c, this, |a| a.opts_current);
    let rec_at = kind_rec
        .wrapping_mul(SNDPLAYOPTS_RECORD_SIZE)
        .wrapping_add(recs_rec);
    let first = c.lb(rec_at);
    wr32(c, vals_at, first as u32);
    opts_array_store(c, this, |a| a.opts_vol_control, 2, 0, 0);

    // memset(self + 0x40 + kind*8, 0, 8); a3 keeps the vals array address.
    let kind_blk = mon_get(c, this, |a| a.opts_inst as u32);
    let blk = this
        .wrapping_add(OPT_CALLBACK)
        .wrapping_add(kind_blk.wrapping_shl(3));
    c.lend_at(&[blk], |c| {
        call_regs4(
            c,
            MEMSET,
            [sx(blk), 0, CALLBACK_SLOT_SIZE as u64, sx(vals_at)],
        )
    })?;

    opts_array_store(c, this, |a| a.opts_ptr, 2, 0, 0);
    opts_array_store(c, this, |a| a.opts_viewport, 2, 0, 0);
    opts_array_store(c, this, |a| a.opts_vanish, 2, 0, 0);
    opts_array_store(c, this, |a| a.opts_radius, 2, 0, 0);
    opts_array_store(c, this, |a| a.opts_delay, 4, 4, 0);
    opts_array_store(c, this, |a| a.opts_delay, 4, 0, 0x64);
    opts_array_store(c, this, |a| a.opts_delay, 4, 8, 0x5a);
    opts_array_store(c, this, |a| a.opts_delay, 4, 0xc, 0x32);
    opts_array_store(c, this, |a| a.opts_external_vol, 2, 0, 0);
    opts_array_store(c, this, |a| a.opts_two_player_pan, 2, 0, 0);
    opts_array_store(c, this, |a| a.opts_two_player_side, 2, 0, 0);
    opts_array_store(c, this, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);

    let kind = mon_get(c, this, |a| a.opts_inst as u32);
    let base7c = mon_get(c, this, |a| a.opts_close_on_end as i32 as i64 as u64);
    let at = (kind.wrapping_shl(2)).wrapping_add(base7c as u32);
    wr32(c, at, 1);
    c.g[V0][0] = base7c;
    Ok(())
}

/// `void BankMonitor_ResetCurrentParams(BankMonitor* self)` (0x2b93b8): reset the current
/// play-params record in place.
pub fn bank_monitor_reset_current_params(c: &mut Cpu, this: u32) -> R<()> {
    opts_reset(c, this, false)
}

/// `void BankMonitor_PushDefaultParams(BankMonitor* self)` (0x2b95b0): increment the level
/// index and initialise the new level with the default record.
pub fn bank_monitor_push_default_params(c: &mut Cpu, this: u32) -> R<()> {
    opts_reset(c, this, true)
}

// --- Tail thunk and encoder sizes. -------------------------------------------------------------

/// `func_00325F44` (0x325f44): tail jump to `InputPreproc_Run` (0x325f48), leaving all
/// argument registers untouched.
pub fn func_00325f44(c: &mut Cpu) {
    c.pc = INPUT_PREPROC_RUN;
    call_indirect(c, INPUT_PREPROC_RUN);
}

/// `int SNDENC_BufferSizes(int mode, int quality, int* outStateSize, int* outWorkSize)`
/// (0x3beca0): quality below 0 or from 101 fails with -2 (signed 64-bit comparisons; the
/// table entry is 0xe0 below 34, 0x160 below 67, else 0x1e0); mode 1 has 4 channels and mode
/// 2 has 5, other modes fail with -1. Stores the state size
/// `(4w + 0x3c) * channels + 0xa8` and the work size `(2w + 0x200) * 4 + 0xc00` and returns 0.
pub fn snd_enc_buffer_sizes(
    c: &mut Cpu,
    mode: u64,
    quality: u64,
    out_state: u32,
    out_work: u32,
) -> u64 {
    let q = quality as i64;
    if q < 0 {
        return 0xffff_ffff_ffff_fffe;
    }
    let w = if q < 34 {
        0xe0u32
    } else if q < 67 {
        0x160
    } else if q < 101 {
        0x1e0
    } else {
        return 0xffff_ffff_ffff_fffe;
    };
    let channels = if mode == 1 {
        4u32
    } else if mode == 2 {
        5
    } else {
        return 0xffff_ffff_ffff_ffff;
    };
    let state = w
        .wrapping_shl(2)
        .wrapping_add(0x3c)
        .wrapping_mul(channels)
        .wrapping_add(0xa8);
    let work = w
        .wrapping_add(0x200)
        .wrapping_add(w)
        .wrapping_shl(2)
        .wrapping_add(0xc00);
    c.sw(out_state, state as u64);
    c.sw(out_work, work as u64);
    0
}

// --- Adapters. ---------------------------------------------------------------------------------

#[allow(dead_code)]
fn a_path_track_update_aux_send_fade(c: &mut Cpu) {
    adapt(c, e_path_track_update_aux_send_fade)
}

fn e_path_track_update_aux_send_fade(c: &mut Cpu, a: &Args) -> Done {
    path_track_update_aux_send_fade(c, a.w(0), a.d(3))?;
    Ok(Out::VOID)
}

#[allow(dead_code)]
fn a_path_track_update_fade3(c: &mut Cpu) {
    adapt(c, e_path_track_update_fade3)
}

fn e_path_track_update_fade3(c: &mut Cpu, a: &Args) -> Done {
    path_track_update_fade3(c, a.w(0), a.d(3))?;
    Ok(Out::VOID)
}

#[allow(dead_code)]
fn a_music_player_get_song_stream_handle(c: &mut Cpu) {
    adapt(c, e_music_player_get_song_stream_handle)
}

fn e_music_player_get_song_stream_handle(c: &mut Cpu, a: &Args) -> Done {
    music_player_get_song_stream_handle(c, a.w(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

#[allow(dead_code)]
fn a_music_player_apply_delay_params(c: &mut Cpu) {
    adapt(c, e_music_player_apply_delay_params)
}

fn e_music_player_apply_delay_params(c: &mut Cpu, a: &Args) -> Done {
    music_player_apply_delay_params(c, a.d(0), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

#[allow(dead_code)]
fn a_path_plat_init(c: &mut Cpu) {
    adapt(c, e_path_plat_init)
}

fn e_path_plat_init(c: &mut Cpu, a: &Args) -> Done {
    path_plat_init(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

#[allow(dead_code)]
fn a_song_instance_create(c: &mut Cpu) {
    adapt(c, e_song_instance_create)
}

fn e_song_instance_create(c: &mut Cpu, a: &Args) -> Done {
    let args = [
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
        a.d(5),
        a.d(6),
        a.d(7),
    ];
    song_instance_create(c, args)?;
    Ok(Out::VOID)
}

#[allow(dead_code)]
fn a_bank_monitor_fade_step(c: &mut Cpu) {
    adapt(c, e_bank_monitor_fade_step)
}

fn e_bank_monitor_fade_step(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_monitor_fade_step(c, a.w(0))))
}

#[allow(dead_code)]
fn a_bank_monitor_init_current_play_params(c: &mut Cpu) {
    adapt(c, e_bank_monitor_init_current_play_params)
}

fn e_bank_monitor_init_current_play_params(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_init_current_play_params(c, a.w(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

#[allow(dead_code)]
fn a_bank_monitor_reset_current_params(c: &mut Cpu) {
    adapt(c, e_bank_monitor_reset_current_params)
}

fn e_bank_monitor_reset_current_params(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_reset_current_params(c, a.w(0))?;
    Ok(Out::VOID)
}

#[allow(dead_code)]
fn a_bank_monitor_push_default_params(c: &mut Cpu) {
    adapt(c, e_bank_monitor_push_default_params)
}

fn e_bank_monitor_push_default_params(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_push_default_params(c, a.w(0))?;
    Ok(Out::VOID)
}

#[allow(dead_code)]
fn a_func_00325f44(c: &mut Cpu) {
    func_00325f44(c);
}

#[allow(dead_code)]
fn a_snd_enc_buffer_sizes(c: &mut Cpu) {
    adapt(c, e_snd_enc_buffer_sizes)
}

fn e_snd_enc_buffer_sizes(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(snd_enc_buffer_sizes(
        c,
        a.d(0),
        a.d(1),
        a.d(2) as u32,
        a.d(3) as u32,
    )))
}

/// The replacements of this unit: (address, adapter, name).
/// PATH_TrackUpdateAuxSendFade called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_update_aux_send_fade(
    c: &mut Cpu,
    x0: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d5cc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_update_aux_send_fade)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, 0, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, 0, 0, ssx3_ee_rt::cpu::sx(x3), 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_track_update_aux_send_fade(c, x0, ssx3_ee_rt::cpu::sx(x3));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackUpdateFade3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_update_fade3(
    c: &mut Cpu,
    x0: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d5ee8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_update_fade3)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, 0, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, 0, 0, ssx3_ee_rt::cpu::sx(x3), 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_track_update_fade3(c, x0, ssx3_ee_rt::cpu::sx(x3));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003d_5cc0,
        a_path_track_update_aux_send_fade,
        "PATH_TrackUpdateAuxSendFade",
    ),
    (
        0x003d_5ee8,
        a_path_track_update_fade3,
        "PATH_TrackUpdateFade3",
    ),
    (
        0x002b_ac38,
        a_music_player_get_song_stream_handle,
        "MusicPlayer_GetSongStreamHandle",
    ),
    (
        0x002b_ac98,
        a_music_player_apply_delay_params,
        "MusicPlayer_ApplyDelayParams",
    ),
    (0x002a_e048, a_path_plat_init, "PATH_PlatInit"),
    (0x002b_1b98, a_song_instance_create, "SongInstance_Create"),
    (0x002b_3e20, a_bank_monitor_fade_step, "func_002B3E20"),
    (
        0x002b_9338,
        a_bank_monitor_init_current_play_params,
        "BankMonitor_InitCurrentPlayParams",
    ),
    (
        0x002b_93b8,
        a_bank_monitor_reset_current_params,
        "BankMonitor_ResetCurrentParams",
    ),
    (
        0x002b_95b0,
        a_bank_monitor_push_default_params,
        "BankMonitor_PushDefaultParams",
    ),
    (0x0032_5f44, a_func_00325f44, "func_00325F44"),
    (0x003b_eca0, a_snd_enc_buffer_sizes, "func_003BECA0"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};

    const GATE: u32 = DATA + 0x22b0;
    const MAGIC: u32 = 0x5e20_001c;

    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const J: u32 = FIX + 0x400;

    // Config words used by the fakes.
    const CFG_ANS_STREAM: u32 = CFG + 0x00;
    const CFG_ANS_DELAY: u32 = CFG + 0x08;
    const CFG_ANS_CLIENT: u32 = CFG + 0x10;
    const CFG_CLOBBER_A3: u32 = CFG + 0x18;
    const CFG_ANS_SYNC: u32 = CFG + 0x20;
    const CFG_ALLOC_RET: u32 = CFG + 0x28;
    const CFG_CTOR_RET: u32 = CFG + 0x30;
    const CFG_ANS_FX: u32 = CFG + 0x38;
    const CFG_ANS_DRY: u32 = CFG + 0x40;
    const CFG_ANS_PLAY_OPTS: u32 = CFG + 0x48;
    const CFG_ANS_PREPROC: u32 = CFG + 0x50;

    // Journal words written by the fakes (t0..t3 and the stack argument).
    const J_ALLOC_T: u32 = J;
    const J_CTOR_T: u32 = J + 0x20;
    const J_CTOR_STACK: u32 = J + 0x40;
    const J_PREPROC_T: u32 = J + 0x48;
    const J_PREPROC_STACK: u32 = J + 0x68;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn rand64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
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
        fake_stream_handle s08 OVERRIDE_002B2488 f_002b2488__generated |c| {
            let v = c.bus.read64(CFG_ANS_STREAM);
            answer64(c, v)
        };
        fake_apply_delay s08 OVERRIDE_002B2850 f_002b2850__generated |c| {
            let v = c.bus.read64(CFG_ANS_DELAY);
            answer64(c, v)
        };
        fake_register_client s13 OVERRIDE_003B5910 f_003b5910__generated |c| {
            c.g[A3][0] = c.bus.read64(CFG_CLOBBER_A3);
            let v = c.bus.read64(CFG_ANS_CLIENT);
            answer64(c, v)
        };
        fake_register_sync s14 OVERRIDE_003E57F8 f_003e57f8__generated |c| {
            let v = c.bus.read64(CFG_ANS_SYNC);
            answer64(c, v)
        };
        fake_mem_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            for i in 0..4u32 {
                let v = c.g[T0 + i as usize][0];
                c.bus.write64(J_ALLOC_T + 8 * i, v);
            }
            let v = c.bus.read64(CFG_ALLOC_RET);
            answer64(c, v)
        };
        fake_song_ctor s08 OVERRIDE_002B1C50 f_002b1c50__generated |c| {
            for i in 0..4u32 {
                let v = c.g[T0 + i as usize][0];
                c.bus.write64(J_CTOR_T + 8 * i, v);
            }
            let sp = c.g[SP][0] as u32;
            let stack_arg = c.lw(sp);
            c.bus.write64(J_CTOR_STACK, stack_arg);
            let v = c.bus.read64(CFG_CTOR_RET);
            answer64(c, v)
        };
        fake_play_opts_reset s13 OVERRIDE_003BA020 f_003ba020__generated |c| {
            let v = c.bus.read64(CFG_ANS_PLAY_OPTS);
            answer64(c, v)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let at = c.g[A0][0] as u32;
            for i in 0..8u32 {
                c.bus.write8(at.wrapping_add(i), 0);
            }
            answer(c, 0)
        };
        fake_set_aux_send s08 OVERRIDE_002AF4E0 f_002af4e0__generated |c| {
            let v = c.bus.read64(CFG_ANS_FX);
            answer64(c, v)
        };
        fake_set_dry_level s08 OVERRIDE_002AF580 f_002af580__generated |c| {
            let v = c.bus.read64(CFG_ANS_DRY);
            answer64(c, v)
        };
        fake_preproc s10 OVERRIDE_00325F48 f_00325f48__generated |c| {
            for i in 0..4u32 {
                let v = c.g[T0 + i as usize][0];
                c.bus.write64(J_PREPROC_T + 8 * i, v);
            }
            let sp = c.g[SP][0] as u32;
            let top = c.lw(sp);
            c.bus.write64(J_PREPROC_STACK, top);
            let v = c.bus.read64(CFG_ANS_PREPROC);
            answer64(c, v)
        };
    }

    macro_rules! pair {
        ($new:ident, $adapter:path) => {
            fn $new(c: &mut Cpu) {
                ($adapter)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    pair!(new_aux_fade, a_path_track_update_aux_send_fade);
    pair!(new_fade3, a_path_track_update_fade3);
    pair!(new_stream_handle, a_music_player_get_song_stream_handle);
    pair!(new_apply_delay, a_music_player_apply_delay_params);
    pair!(new_plat_init, a_path_plat_init);
    pair!(new_song_create, a_song_instance_create);
    pair!(new_fade_step, a_bank_monitor_fade_step);
    pair!(new_init_play, a_bank_monitor_init_current_play_params);
    pair!(new_reset_params, a_bank_monitor_reset_current_params);
    pair!(new_push_params, a_bank_monitor_push_default_params);
    pair!(new_func325f44, a_func_00325f44);
    pair!(new_enc_sizes, a_snd_enc_buffer_sizes);

    fn run_leaf(typed: fn(&mut Cpu), fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            120,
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
        fakes::boundary(typed, seeds, &|c, seed| prepare(c, seed, entry, fix));
    }

    /// [`run_calls`], and `seeds` more machines on which one of the first `calls` calls does not
    /// come back, each in turn.
    fn run_stops(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        run_calls(typed, entry, seeds, fix);
        let setup = |c: &mut Cpu, seed: u32| prepare(c, seed, entry, fix);
        let all = |_: &mut Cpu, _: &[u64; 7]| fakes::Map::Keep;
        fakes::boundary_mapped_unwinding(typed, seeds, calls, &setup, all, &[]);
    }

    /// A scrambled machine at `entry` with the fakes armed, then `fix`.
    fn prepare(c: &mut Cpu, seed: u32, entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        c.bus.write64(RESULT, 0);
        fix(c, &mut r, seed);
    }

    // --- PATH_TrackUpdateAuxSendFade. -----------------------------------------------------------
    // Branches: finish (elapsed >= 1: target applied, fields cleared, v0 = -1); running with
    // pos true/false; modes 1, 2, 3 and invalid (0/other, curve stays -1 -> early exit with v0
    // = target < current); lowLevel from current/target; diff negative normalised; duration 0
    // and 0xffff; signed-negative tick difference (unsigned conversion); curve <= 1 failing
    // (mode 3 small elapsed) and passing; level truncation; packed a3 (incoming byte bits,
    // duration high bit, mode, pos) passed to the call. The unreachable negative-duration
    // branch is not exercised.
    fn fade_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, dry: bool) {
        let player = FIX + 0x4000;
        let track = FIX + 0x5000;
        fill(c, r, player, 0x40 / 4);
        fill(c, r, track, 0x80 / 4);
        put32(c, 0x0044_f420, player);
        let tick = r.next_u32();
        put32(c, 0x0044_f438, tick);
        let dur: u32 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 10,
            3 => 100,
            4 => 1000,
            _ => 0xffff,
        };
        let mode: u32 = match seed % 8 {
            0 => 1,
            1 => 2,
            2 => 3,
            3 => 0,
            4 => 1,
            5 => 2,
            6 => 3,
            _ => r.next_u32() & 0x7f,
        };
        let mode_word = (r.next_u32() & !0x7f) | mode;
        let dur_off = if dry { DRY_DUR } else { AUX_DUR };
        let mode_off = if dry { DRY_MODE } else { AUX_MODE };
        let cur_off = if dry { DRY_CUR } else { AUX_CUR };
        let target_off = if dry { DRY_TARGET } else { AUX_TARGET };
        let start_off = if dry { DRY_START } else { AUX_START };
        c.bus.write16(player.wrapping_add(dur_off), dur as u16);
        put32(c, player.wrapping_add(mode_off), mode_word);
        let cur_list = [-128i32, -5, -1, 0, 1, 50, 127];
        let cur_i = cur_list[(seed as usize + (r.next_u32() & 3) as usize) % cur_list.len()];
        let tgt_i = match seed % 6 {
            0 => cur_i,
            1 => cur_i.saturating_add(40).clamp(-128, 127),
            2 => cur_i.saturating_sub(40).clamp(-128, 127),
            3 => -128,
            4 => 127,
            _ => (r.next_u32() % 256) as i32 - 128,
        };
        c.bus.write8(track.wrapping_add(cur_off), cur_i as i8 as u8);
        c.bus
            .write8(track.wrapping_add(target_off), tgt_i as i8 as u8);
        let delta = match seed % 10 {
            0 => 0i32,
            1 => -(1 + (r.next_u32() % 100_000) as i32),
            2 => (dur / 2) as i32,
            3 => dur as i32,
            4 => dur as i32 - 1,
            5 => 1,
            6 => -(seed as i32 * 37 + 1),
            7 => r.next_u32() as i32,
            8 => (dur as i32).saturating_mul(2),
            _ => (r.next_u32() % 1000) as i32,
        };
        let start = tick.wrapping_sub(delta as u32);
        put32(c, track.wrapping_add(start_off), start);
        put64(c, if dry { CFG_ANS_DRY } else { CFG_ANS_FX }, rand64(r));
        let a3 = rand64(r);
        c.g[A0][0] = sx(track);
        c.g[A3][0] = a3;
    }

    #[test]
    fn path_track_update_aux_send_fade_boundary() {
        run_calls(new_aux_fade, 0x003d_5cc0, 400, &|c, r, seed| {
            fade_fixture(c, r, seed, false);
        });
    }

    // --- PATH_TrackUpdateFade3. -----------------------------------------------------------------
    // Same branches as the aux ramp, with the dry-level fields (+0x1c.., +0x18; player +0x24/
    // +0x28) and the `PATH_PlatSetDryLevel(handle, level)` argument layout (a2 keeps the
    // 0xffffffffffffff80 mask the old body leaves in a2).
    #[test]
    fn path_track_update_fade3_boundary() {
        run_calls(new_fade3, 0x003d_5ee8, 400, &|c, r, seed| {
            fade_fixture(c, r, seed, true);
        });
    }

    // --- MusicPlayer_GetSongStreamHandle. -------------------------------------------------------
    // Branches: no song instance (+0x408 zero -> v0 = -1, no call); song instance -> call
    // SongInstance_GetStreamHandle(song) with the incoming a1..a3 preserved and the full 64-bit
    // v0 passed through.
    #[test]
    fn music_player_get_song_stream_handle_boundary() {
        run_calls(new_stream_handle, 0x002b_ac38, 160, &|c, r, seed| {
            let this = FIX + 0x4000;
            fill(c, r, this, 0x420 / 4);
            let song = if seed % 4 == 0 {
                0
            } else if seed % 5 == 0 {
                r.next_u32() | 0x8000_0000
            } else {
                (FIX + 0x5000) | (r.next_u32() & 0xff)
            };
            put32(c, this + MP_SONG, song);
            put64(c, CFG_ANS_STREAM, rand64(r));
            c.g[A0][0] = sx(this);
            c.g[A1][0] = rand64(r);
            c.g[A2][0] = rand64(r);
            c.g[A3][0] = rand64(r);
        });
    }

    // --- MusicPlayer_ApplyDelayParams. ----------------------------------------------------------
    // Branches: none; forwards (song instance, full self) and preserves full a2/a3 plus the
    // full 64-bit returned v0. Noncanonical high words on self/a2/a3 are exercised.
    #[test]
    fn music_player_apply_delay_params_boundary() {
        run_calls(new_apply_delay, 0x002b_ac98, 160, &|c, r, _| {
            let this = FIX + 0x4000;
            fill(c, r, this, 0x420 / 4);
            put32(c, this + MP_SONG, r.next_u32() | 0x8000_0000);
            put64(c, CFG_ANS_DELAY, rand64(r));
            c.g[A0][0] = (rand64(r) & !0xffff_ffffu64) | (this as u64);
            c.g[A2][0] = rand64(r);
            c.g[A3][0] = rand64(r);
        });
    }

    // --- PATH_PlatInit. -------------------------------------------------------------------------
    // Branches: the fixed 24-iteration clearing loop (the due-event check is not reached in
    // the fixture); the client and sync registration calls, including the first fake
    // clobbering a3 so the second call must forward the callee-left a3; the five gp-relative
    // hook-table stores and the v0 address 0x2ae000.
    #[test]
    fn path_plat_init_boundary() {
        run_stops(new_plat_init, 0x002a_e048, 160, 2, &|c, r, _| {
            put64(c, CFG_ANS_CLIENT, rand64(r));
            put64(c, CFG_CLOBBER_A3, rand64(r));
            put64(c, CFG_ANS_SYNC, rand64(r));
            c.g[A0][0] = rand64(r);
            c.g[A1][0] = rand64(r);
        });
    }

    // --- SongInstance_Create. -------------------------------------------------------------------
    // Branches: none; exercises the sign-extended low byte of t0, all eight argument registers
    // (including noncanonical high words), the 0xa0-byte frame's ninth constructor argument
    // (low word of t3 at the constructor's caller sp), the full 64-bit allocator result
    // forwarded as the constructor's `this`, and the full 64-bit returned v0.
    #[test]
    fn song_instance_create_boundary() {
        run_stops(new_song_create, 0x002b_1b98, 160, 2, &|c, r, seed| {
            put64(c, CFG_ALLOC_RET, rand64(r));
            put64(c, CFG_CTOR_RET, rand64(r));
            for i in 0..8usize {
                let mut v = rand64(r);
                if i == 4 && seed % 3 == 0 {
                    v = (v & !0xffu64) | 0x80;
                }
                c.g[A0 + i][0] = v;
            }
        });
    }

    // --- func_002B3E20 (base-volume fade step). -------------------------------------------------
    // Leaf. Branches: step > 0 with new < target (fading, truncated current) or new >= target;
    // step <= 0 going to the second test; step < 0 with target < new (fading) or target >= new;
    // step == 0 and -0 (true path, target byte); fractional positive/negative truncation and
    // edge float patterns.
    #[test]
    fn bank_monitor_fade_step_boundary() {
        fn bits(v: f32) -> u32 {
            v.to_bits()
        }
        run_leaf(new_fade_step, &|c, r, seed| {
            c.pc = 0x002b_3e20;
            let this = FIX + 0x4000;
            let song = FIX + 0x5000;
            fill(c, r, this, 0x420 / 4);
            fill(c, r, song, 0x100 / 4);
            put32(c, this + FADE_SONG, song);
            let (cur, step, target): (u32, u32, i32) = match seed % 12 {
                0 => (bits(10.0), bits(5.0), 20),
                1 => (bits(10.0), bits(10.0), 15),
                2 => (bits(10.0), bits(10.0), 20),
                3 => (bits(10.0), bits(-5.0), 0),
                4 => (bits(10.0), bits(-10.0), 5),
                5 => (bits(10.0), bits(-10.0), 0),
                6 => (bits(10.0), 0, 20),
                7 => (bits(10.0), 0x8000_0000, 20),
                8 => (bits(10.25), bits(0.5), 11),
                9 => (bits(-10.25), bits(-0.5), -11),
                10 => (r.edge_f32(), r.edge_f32(), r.next_u32() as i32),
                _ => (r.next_u32(), r.next_u32(), r.next_u32() as i32),
            };
            put32(c, this + FADE_CUR, cur);
            put32(c, this + FADE_STEP, step);
            put32(c, this + FADE_TARGET, target as u32);
            c.g[A0][0] = sx(this);
        });
    }

    // --- BankMonitor_InitCurrentPlayParams. -----------------------------------------------------
    // Branches: none; signed 32-bit wrap of kind*24 in the entry address, and the incoming
    // a1..a3 preserved in the call.
    #[test]
    fn bank_monitor_init_current_play_params_boundary() {
        run_calls(new_init_play, 0x002b_9338, 160, &|c, r, _| {
            let this = FIX + 0x4000;
            fill(c, r, this, 0x100 / 4);
            put32(c, this + OPT_INST, r.next_u32());
            put32(c, this + OPT_CURRENT, r.next_u32());
            put64(c, CFG_ANS_PLAY_OPTS, rand64(r));
            c.g[A0][0] = sx(this);
            c.g[A1][0] = rand64(r);
            c.g[A2][0] = rand64(r);
            c.g[A3][0] = rand64(r);
        });
    }

    // Fixture shared by ResetCurrentParams and PushDefaultParams: a level index 0..3 (push
    // starts one lower), a deliberately misaligned recs pointer (0..7), all per-level array
    // pointers into the fixture range, and on some seeds the +0x68 array pointer aliasing the
    // index field so the store at +0x68 zeroes the index before the later stores re-read it.
    fn opts_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, push: bool) {
        let self_at = FIX + 0x4000 + 4 * (seed % 2);
        let recs = FIX + 0x6000 + (seed % 8);
        let arr = FIX + 0x9000;
        fill(c, r, FIX + 0x3ff0, 0x110 / 4);
        fill(c, r, FIX + 0x6000, 0x200 / 4);
        fill(c, r, arr, 0x400 / 4);
        let alias = seed % 5 == 0;
        let kind = if alias {
            if push { 2 } else { 3 }
        } else if push {
            (seed % 3) as u32
        } else {
            (seed % 4) as u32
        };
        put32(c, self_at + OPT_INST, kind);
        put32(c, self_at + OPT_CURRENT, recs);
        put32(c, self_at + OPT_POS_STATIC, arr + 0x00);
        put32(c, self_at + OPT_BASE_VOL, arr + 0x40);
        put32(c, self_at + OPT_VOL_CONTROL, arr + 0x80);
        put32(c, self_at + OPT_PTR, arr + 0x100);
        put32(c, self_at + OPT_VIEWPORT, arr + 0x140);
        put32(
            c,
            self_at + OPT_VANISH,
            if alias { self_at + 0x10 } else { arr + 0x180 },
        );
        put32(c, self_at + OPT_RADIUS, arr + 0x1c0);
        put32(c, self_at + OPT_DELAY, arr + 0x200);
        put32(c, self_at + OPT_EXTERNAL_VOL, arr + 0x280);
        put32(c, self_at + OPT_MAP_TO_MAX_VOL, arr + 0x2c0);
        put32(c, self_at + OPT_CLOSE_ON_END, arr + 0x300);
        put32(c, self_at + OPT_TWO_PLAYER_PAN, arr + 0x340);
        put32(c, self_at + OPT_TWO_PLAYER_SIDE, arr + 0x380);
        c.g[A0][0] = sx(self_at);
    }

    // --- BankMonitor_ResetCurrentParams. --------------------------------------------------------
    // Branches: none; exercises levels 0..3, misaligned 24-byte record copy destination and
    // unaligned byte read of its first byte, memset callback slot, array-pointer and index
    // re-reads (including the +0x68 store aliasing the index field), and v0 = lw(self+0x7c).
    #[test]
    fn bank_monitor_reset_current_params_boundary() {
        run_calls(new_reset_params, 0x002b_93b8, 200, &|c, r, seed| {
            opts_fixture(c, r, seed, false)
        });
    }

    // --- BankMonitor_PushDefaultParams. ---------------------------------------------------------
    // Same as the reset fixture with the level index incremented first (stays in 0..3).
    #[test]
    fn bank_monitor_push_default_params_boundary() {
        run_calls(new_push_params, 0x002b_95b0, 200, &|c, r, seed| {
            opts_fixture(c, r, seed, true)
        });
    }

    // --- func_00325F44. -------------------------------------------------------------------------
    // Branches: none; the tail call to InputPreproc_Run sees all eight register arguments and
    // f12/f13 untouched, the fake's journal of t0..t3 matches, and the full 64-bit v0 passes
    // back through.
    #[test]
    fn func_00325f44_boundary() {
        run_calls(new_func325f44, 0x0032_5f44, 80, &|c, r, _| {
            put64(c, CFG_ANS_PREPROC, rand64(r));
            for i in 0..8usize {
                c.g[A0 + i][0] = rand64(r);
            }
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- func_003BECA0 (SNDENC_BufferSizes). ----------------------------------------------------
    // Leaf. Branches: quality negative (full 64-bit, i64::MIN, high-word-only negative), each
    // range below 34 / 34..66 / 67..100 / >= 101 (including 64-bit values whose low word looks
    // in range), mode 1, 2 and failing modes (including noncanonical high words and all-ones);
    // state and work stores at varied low-pointer words with junk high words.
    #[test]
    fn snd_enc_buffer_sizes_boundary() {
        run_leaf(new_enc_sizes, &|c, r, seed| {
            c.pc = 0x003b_eca0;
            for i in 0..(0x200u32 / 4) {
                put32(c, FIX + 0x5000 + 4 * i, r.next_u32());
            }
            let mode: u64 = match seed % 9 {
                0 => 1,
                1 => 2,
                2 => 0,
                3 => 3,
                4 => u64::MAX,
                5 => 0x0000_0001_0000_0001,
                6 => 0x0000_0001_0000_0002,
                7 => rand64(r),
                _ => sx(r.next_u32()),
            };
            let quality: u64 = match seed % 16 {
                0 => (-1i64) as u64,
                1 => i64::MIN as u64,
                2 => (-0x1_0000_0000i64) as u64,
                3 => 0,
                4 => 1,
                5 => 33,
                6 => 34,
                7 => 66,
                8 => 67,
                9 => 100,
                10 => 101,
                11 => 0x0000_0001_0000_0001,
                12 => 0x8000_0000_0000_0000,
                13 => 0x0000_0001_0000_0000,
                _ => rand64(r),
            };
            let out_state = FIX + 0x5000 + 0x20 * (seed % 4);
            let out_work = FIX + 0x5100 + 0x20 * (seed % 4);
            c.g[A0][0] = mode;
            c.g[A1][0] = quality;
            c.g[A2][0] = (rand64(r) & !0xffff_ffffu64) | out_state as u64;
            c.g[A3][0] = (rand64(r) & !0xffff_ffffu64) | out_work as u64;
        });
    }
}
