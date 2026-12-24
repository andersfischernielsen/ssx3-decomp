//! `soundsys_11` (sound system: the race position-change sting, the world-object one-shot
//! sound and the grab-trick voice), native (`docs/plans/single-loop.md`, cluster n20, list
//! `list-n20-sound-soundsys-11`).
//!
//! The audio system, its bank monitor and the push queue stay in guest RAM at their addresses
//! and layouts (other areas are still register-level), through the named offsets below:
//!
//! - `SSXAudioSystem`: `+0` the bank monitor, `+4`/`+8` the push-bank/push-sample pointer
//!   arrays, `+0x118` the sound root (`*root` is the bank monitor), `+0x62a8` the object-sound
//!   suppression word (negative: object sounds enabled).
//! - `Rider`: `+0x874` "has a pending grab sound" and `+0x87c` its pending count.
//! - `BankMonitor`: its push queue starts at `+0x1d8`; the inline 24-byte play-record template
//!   is at `+0x1dc`, the queue count at `+0x1f4` (also the queue's `+0x1c`), the position
//!   pointer array at `+0x1fc`, the record base pointer at queue `+0x20`, the per-entry table
//!   pointers at queue `+0x34`/`+0x38`/`+0x3c`/`+0x60`..`+0x84`, the gain table at `+0x214`,
//!   the listener-result table at `+0x23c`, the priority table at `+0x250` and the time word
//!   at `+0x260`.
//!
//! Calls to every other function stay `gcall`s by address so the call logs match the old
//! bodies (same-unit functions included). `PlayObjectSound` keeps a scratch frame of the old
//! size (`0x90`) only for the 16-byte object-position copy the old body stores at `sp` and
//! lends to `SndPlayParams_SetRadiusVanish`/`IsCloserToSecondView`; the pointer stored in the
//! monitor's position array equals the old frame address. The template copy snapshots 24 bytes
//! from `monitor+0x1dc` before writing the record, as the old `ldl`/`ldr`+`sdl`/`sdr` pairs do.
//!
//! Floats: `PlayObjectSound` writes the raw radius/vanish bits (`300.0f`, `-1.0f`) into `f12`
//! and `f13` at the old `mtc1` point; no FPU arithmetic happens here.
//!
//! Not reproduced on purpose: cycle charges, stack frames and register saves (apart from the
//! position scratch frame), stale argument registers for callees that ignore them, and the
//! dead `s2 = 0x18` in `PlayObjectSound`. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_TRACK_INFO: u32 = 0x0014_4bc0;
const IS_RACE_TYPE4: u32 = 0x002a_4290;
const GET_GAME_MODULE: u32 = 0x0028_b1c8;
const GET_RACE_MAN: u32 = 0x0028_b1d8;
const FIND_RIDER: u32 = 0x0028_5d98;
const IS_TRACKED_PLAYING: u32 = 0x0029_5028;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const GET_CHANNEL_GAIN: u32 = 0x0028_7968;
const PLAY_PUSHED: u32 = 0x0029_06b8;
const TRACK_SOUND: u32 = 0x0029_5628;
const RIDER_SAY_207D: u32 = 0x002a_0560;
const SET_RADIUS_VANISH: u32 = 0x002a_9988;
const IS_CLOSER_SECOND_VIEW: u32 = 0x0028_8940;
const MEMSET: u32 = 0x0041_6210;

// --- Guest state offsets. ----------------------------------------------------------------------

/// `SSXAudioSystem`: bank monitor (`+0`), push-bank/sample array pointers (`+4`, `+8`), sound
/// root (`*root` is the monitor, `+0x118`) and the object-sound suppression word (`+0x62a8`).
const AUDIO_MONITOR: u32 = 0x0;
const AUDIO_PUSH_BANK: u32 = 0x4;
const AUDIO_PUSH_SAMPLE: u32 = 0x8;
const AUDIO_SND_ROOT: u32 = 0x118;
const AUDIO_POS_SUPPRESS: u32 = 0x62a8;

/// The audio settings byte that enables the race-type check.
const AUDIO_RACE_TYPE_CHECK: u32 = 0x0053_5c10;

/// `Rider`: pending grab-trick sound flag and count.
const RIDER_PENDING: u32 = 0x874;
const RIDER_PENDING_COUNT: u32 = 0x87c;

/// `GameModule.raceType` (`+0x214`, 4 is a race) and `SSXRaceMan`'s two racer counts.
#[cfg(all(test, feature = "ee-reference"))]
const MODULE_RACE_TYPE: u32 = 0x214;
#[cfg(all(test, feature = "ee-reference"))]
const RACE_MAN_COUNT_A: u32 = 0x7c;
#[cfg(all(test, feature = "ee-reference"))]
const RACE_MAN_COUNT_B: u32 = 0x80;

/// `BankMonitor`: the push queue (`+0x1d8`), its inline 24-byte record template (`+0x1dc`), the
/// queue count (`+0x1f4`, queue `+0x1c`), the inline position-pointer array (`+0x1fc`), the
/// record base pointer (queue `+0x20`) and the time word (`+0x260`).
const MONITOR_PUSH_QUEUE: u32 = 0x1d8;
const MONITOR_TEMPLATE: u32 = 0x1dc;
const MONITOR_PUSH_COUNT: u32 = 0x1f4;
const MONITOR_PUSH_POSITIONS: u32 = 0x1fc;
const MONITOR_GAIN_TABLE: u32 = 0x214;
const MONITOR_LISTENER_TABLE: u32 = 0x23c;
const MONITOR_PRIORITY_TABLE: u32 = 0x250;
const MONITOR_PUSH_TIME: u32 = 0x260;
const QUEUE_COUNT_ALIAS: u32 = 0x1c;
const QUEUE_TEMPLATE_BASE: u32 = 0x20;
const QUEUE_TABLE_34: u32 = 0x34;
const QUEUE_TABLE_38: u32 = 0x38;
const QUEUE_TABLE_3C: u32 = 0x3c;
const QUEUE_TABLE_60: u32 = 0x60;
const QUEUE_TABLE_64: u32 = 0x64;
const QUEUE_TABLE_68: u32 = 0x68;
const QUEUE_TABLE_6C: u32 = 0x6c;
const QUEUE_TABLE_70: u32 = 0x70;
const QUEUE_TABLE_74: u32 = 0x74;
const QUEUE_TABLE_78: u32 = 0x78;
const QUEUE_TABLE_7C: u32 = 0x7c;
const QUEUE_TABLE_80: u32 = 0x80;
const QUEUE_TABLE_84: u32 = 0x84;

const RECORD_SIZE: u32 = 0x18;
const RADIUS_300_BITS: u32 = 0x4396_0000;
const VANISH_MINUS_ONE_BITS: u32 = 0xbf80_0000;

// --- Small helpers. ----------------------------------------------------------------------------

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp` (old prologue size); `sp` is restored
/// only on a normal return, as the generated body leaves it decremented when unwound.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let frame = sx((stack as u32).wrapping_sub(bytes));
    c.g[SP][0] = frame;
    let result = f(c, frame as u32);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// The inlined `PushPlayParams` prefix shared by the three sounds: bump the monitor's push
/// count, copy the 24-byte template into the new record, clear the position entry, copy the
/// template's first byte to the `+0x38` table, zero the `+0x34`/`+0x3c` entries, `memset` the
/// 8-byte name slot and fill the parameter tables (`0x60`..`0x84`). Every count and table
/// pointer is re-read at the old points.
fn push_play_record(c: &mut Cpu, monitor: u32) -> R<()> {
    let queue = monitor.wrapping_add(MONITOR_PUSH_QUEUE);
    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT)).wrapping_add(1);
    wr(c, monitor.wrapping_add(MONITOR_PUSH_COUNT), count);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let base = rd(c, queue.wrapping_add(QUEUE_TEMPLATE_BASE));
    let record = base.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let mut tmp = [0u8; 24];
    let template = monitor.wrapping_add(MONITOR_TEMPLATE);
    for i in 0..24u32 {
        tmp[i as usize] = c.bus.read8(template.wrapping_add(i));
    }
    for i in 0..24u32 {
        c.bus.write8(record.wrapping_add(i), tmp[i as usize]);
    }

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let at = monitor
        .wrapping_add(MONITOR_PUSH_POSITIONS)
        .wrapping_add(count.wrapping_mul(4));
    wr(c, at, 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t34 = rd(c, queue.wrapping_add(QUEUE_TABLE_34));
    wr(c, t34.wrapping_add(count.wrapping_mul(4)), 0);

    let c1 = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let c2 = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let tbase = rd(c, queue.wrapping_add(QUEUE_TEMPLATE_BASE));
    let t38 = rd(c, queue.wrapping_add(QUEUE_TABLE_38));
    let byte = c
        .bus
        .read8(tbase.wrapping_add(c2.wrapping_mul(RECORD_SIZE))) as i8 as i32 as u32;
    let t38_entry = t38.wrapping_add(c1.wrapping_mul(4));
    wr(c, t38_entry, byte);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t3c = rd(c, queue.wrapping_add(QUEUE_TABLE_3C));
    wr(c, t3c.wrapping_add(count.wrapping_mul(4)), 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let dst = queue.wrapping_add(count.wrapping_mul(8)).wrapping_add(0x40);
    gcall(c, MEMSET, [dst, 0, 8, t38_entry])?;

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t60 = rd(c, queue.wrapping_add(QUEUE_TABLE_60));
    wr(c, t60.wrapping_add(count.wrapping_mul(4)), 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t64 = rd(c, queue.wrapping_add(QUEUE_TABLE_64));
    wr(c, t64.wrapping_add(count.wrapping_mul(4)), 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t68 = rd(c, queue.wrapping_add(QUEUE_TABLE_68));
    wr(c, t68.wrapping_add(count.wrapping_mul(4)), 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t6c = rd(c, queue.wrapping_add(QUEUE_TABLE_6C));
    wr(c, t6c.wrapping_add(count.wrapping_mul(4)), 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t70 = rd(c, queue.wrapping_add(QUEUE_TABLE_70));
    let at = t70.wrapping_add(count.wrapping_mul(16));
    wr(c, at.wrapping_add(4), 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t70 = rd(c, queue.wrapping_add(QUEUE_TABLE_70));
    let at = t70.wrapping_add(count.wrapping_mul(16));
    wr(c, at, 0x64);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t70 = rd(c, queue.wrapping_add(QUEUE_TABLE_70));
    let at = t70.wrapping_add(count.wrapping_mul(16));
    wr(c, at.wrapping_add(8), 0x5a);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t70 = rd(c, queue.wrapping_add(QUEUE_TABLE_70));
    let at = t70.wrapping_add(count.wrapping_mul(16));
    wr(c, at.wrapping_add(0xc), 0x32);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t74 = rd(c, queue.wrapping_add(QUEUE_TABLE_74));
    wr(c, t74.wrapping_add(count.wrapping_mul(4)), 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t80 = rd(c, queue.wrapping_add(QUEUE_TABLE_80));
    wr(c, t80.wrapping_add(count.wrapping_mul(4)), 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t84 = rd(c, queue.wrapping_add(QUEUE_TABLE_84));
    wr(c, t84.wrapping_add(count.wrapping_mul(4)), 0);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t78 = rd(c, queue.wrapping_add(QUEUE_TABLE_78));
    wr(c, t78.wrapping_add(count.wrapping_mul(4)), 0x7f);

    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let t7c = rd(c, queue.wrapping_add(QUEUE_TABLE_7C));
    wr(c, t7c.wrapping_add(count.wrapping_mul(4)), 1);
    Ok(())
}

/// The inlined `sys->pushBank[count] = bank; sys->pushSample[count] = sample` pair; returns
/// the push-sample array pointer the old body leaves in `a3`.
fn push_bank_sample(c: &mut Cpu, sys: u32, bank: u32, sample: u32) -> u32 {
    let monitor = rd(c, sys.wrapping_add(AUDIO_MONITOR));
    let bank_arr = rd(c, sys.wrapping_add(AUDIO_PUSH_BANK));
    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    wr(c, bank_arr.wrapping_add(count.wrapping_mul(4)), bank);
    let monitor = rd(c, sys.wrapping_add(AUDIO_MONITOR));
    let sample_arr = rd(c, sys.wrapping_add(AUDIO_PUSH_SAMPLE));
    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    wr(c, sample_arr.wrapping_add(count.wrapping_mul(4)), sample);
    sample_arr
}

/// Store the channel-gain answer in the monitor's gain table (`+0x214`) and return the monitor
/// pointer and the table pointer the old body has in `a1`/`a2` for the following call.
fn store_gain(c: &mut Cpu, snd_root: u32, gain: u32) -> (u32, u32) {
    let monitor = rd(c, snd_root);
    let count = rd(c, monitor.wrapping_add(MONITOR_PUSH_COUNT));
    let table = rd(c, monitor.wrapping_add(MONITOR_GAIN_TABLE));
    wr(c, table.wrapping_add(count.wrapping_mul(4)), gain);
    (monitor, table)
}

// --- SSXAudioSystem_OnRacePositionChange (0x00299e28). -----------------------------------------

/// `void SSXAudioSystem_OnRacePositionChange(SSXAudioSystem* sys, Rider* rider, Rider* passed,
/// Rider* passer, int limit, int position)` (0x299e28): in a race with at least two racers and
/// the human local rider (or the rider `FindRider(sys, -1)` returns), when the rider is in
/// first place (`position == 0`, no tracked sting already playing and no replay) push sample
/// `0x6d` on the monitor's queue, set radius 300 / vanish `-1`, play it and track it for
/// `time + 200`; then the passed/passer taunt each other (`RiderSay207D`).
pub fn ssx_audio_system_on_race_position_change(
    c: &mut Cpu,
    sys: u32,
    rider: u64,
    passed: u64,
    passer: u64,
    limit: u64,
    position: u64,
) -> R<()> {
    let be = gcall(c, BE_GET_INSTANCE, [])?;
    gcall(c, BE_GET_INTERFACE, [be, 0])?;

    if c.bus.read8(AUDIO_RACE_TYPE_CHECK) != 0 && gcall(c, IS_RACE_TYPE4, [sys])? == 0 {
        return Ok(());
    }
    let module = gcall(c, GET_GAME_MODULE, [])?;
    if c.read_object::<GameModule, _>(module as u32, |g| g.current_state_id) != 4 {
        return Ok(());
    }

    let rider32 = rider as u32;
    let human = rd(c, rider32.wrapping_add(RIDER_PENDING));
    let local = human != 0 && rd(c, rider32.wrapping_add(RIDER_PENDING_COUNT)) != 0;
    if !local {
        gcall(c, FIND_RIDER, [sys, 0xffff_ffff])?;
        if c.g[V0][0] != rider {
            return Ok(());
        }
    }

    let race_man = gcall(c, GET_RACE_MAN, [])?;
    let count_a = c.read_object::<Ai, _>(race_man as u32, |a| a.players_allocated) as u32;
    let race_man = gcall(c, GET_RACE_MAN, [])?;
    let count_b = c.read_object::<Ai, _>(race_man as u32, |a| a.computers_allocated) as u32;
    let total = sx(count_a.wrapping_add(count_b)) as i64;
    if total < 2 {
        return Ok(());
    }

    let ahead = (position as i64) < (limit as i64);
    if position == 0 {
        if gcall(c, IS_TRACKED_PLAYING, [sys, 1, 0])? == 0
            && gcall(c, IS_REPLAY_PLAYING, [sys])? == 0
        {
            let monitor = rd(c, sys.wrapping_add(AUDIO_MONITOR));
            push_play_record(c, monitor)?;
            let sample_arr = push_bank_sample(c, sys, 0, 0x6d);
            let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
            let gain = gcall(c, GET_CHANNEL_GAIN, [sys, 9, 0, sample_arr])?;
            let (monitor, gain_table) = store_gain(c, snd_root, gain);
            let handle = gcall(c, PLAY_PUSHED, [sys, monitor, gain_table, sample_arr])?;
            let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
            let monitor = rd(c, snd_root);
            let time = rd(c, monitor.wrapping_add(MONITOR_PUSH_TIME));
            let deadline = time.wrapping_add(0xc8);
            gcall(c, TRACK_SOUND, [sys, 1, handle, deadline, 0, 0])?;
        }
    }

    if ahead {
        if passed != 0 {
            gcall(c, RIDER_SAY_207D, [sys, rider as u32, passed as u32])?;
        }
    } else if passer != 0 {
        gcall(c, RIDER_SAY_207D, [sys, passer as u32, rider as u32])?;
    }
    Ok(())
}

// --- SSXAudioSystem_PlayObjectSound (0x002974a0). ---------------------------------------------

/// The body of `PlayObjectSound` inside its `0x90`-byte frame.
fn play_object_sound_body(c: &mut Cpu, sys: u32, obj: u32, sound: u64, frame_sp: u32) -> R<()> {
    if sound == 0 {
        return Ok(());
    }
    if sound == 0x66 {
        let be = gcall(c, BE_GET_INSTANCE, [])?;
        let iface = gcall(c, BE_GET_INTERFACE, [be, 0])?;
        let track = gcall(c, BE_GET_TRACK_INFO, [iface])?;
        if rd(c, track) == 0 {
            return Ok(());
        }
    }
    if (rd(c, sys.wrapping_add(AUDIO_POS_SUPPRESS)) as i32) >= 0 {
        return Ok(());
    }
    if gcall(c, IS_TRACKED_PLAYING, [sys, obj, 0])? != 0 {
        return Ok(());
    }

    let n = sound as i64;
    let (bank, number) = if n < 100 {
        (2u32, sound as u32)
    } else if n < 150 {
        (8u32, (sound as u32).wrapping_sub(100))
    } else if n < 200 {
        (9u32, (sound as u32).wrapping_sub(150))
    } else {
        (4u32, (sound as u32).wrapping_sub(200))
    };

    let monitor = rd(c, sys.wrapping_add(AUDIO_MONITOR));
    let object_pos = c.bus.read128(obj.wrapping_add(0x40));
    c.bus.write128(frame_sp, object_pos);
    push_play_record(c, monitor)?;
    let _ = push_bank_sample(c, sys, bank, number);

    // The object path overwrites the template-byte entry with 0x7f and clamps it to 0..=127
    // before storing it back into the record's first byte.
    let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let mon = rd(c, snd_root);
    let count = rd(c, mon.wrapping_add(MONITOR_PUSH_COUNT));
    let queue = mon.wrapping_add(MONITOR_PUSH_QUEUE);
    let t38 = rd(c, queue.wrapping_add(QUEUE_TABLE_38));
    wr(c, t38.wrapping_add(count.wrapping_mul(4)), 0x7f);

    let count_a = rd(c, mon.wrapping_add(MONITOR_PUSH_COUNT));
    let count_b = rd(c, queue.wrapping_add(QUEUE_COUNT_ALIAS));
    let t38_base = rd(c, queue.wrapping_add(QUEUE_TABLE_38));
    let template_base = rd(c, queue.wrapping_add(QUEUE_TEMPLATE_BASE));
    let record = template_base.wrapping_add(count_a.wrapping_mul(RECORD_SIZE));
    let entry = t38_base.wrapping_add(count_b.wrapping_mul(4));
    let val = rd(c, entry) as i32 as i64;
    let byte_val = if val >= 127 {
        0x7f
    } else if val < 0 {
        // The old negative path jumps straight to the store with v0 = 0.
        0
    } else {
        c.bus.read8(entry) as u32
    };
    c.bus.write8(record, byte_val as u8);

    let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let gain = gcall(c, GET_CHANNEL_GAIN, [sys, 5, 0, t38_base])?;
    let mon = rd(c, snd_root);
    c.f[12] = RADIUS_300_BITS;
    let count = rd(c, mon.wrapping_add(MONITOR_PUSH_COUNT));
    let gain_table = rd(c, mon.wrapping_add(MONITOR_GAIN_TABLE));
    c.f[13] = VANISH_MINUS_ONE_BITS;
    wr(c, gain_table.wrapping_add(count.wrapping_mul(4)), gain);

    let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let mon = rd(c, snd_root);
    let count = rd(c, mon.wrapping_add(MONITOR_PUSH_COUNT));
    let at = mon
        .wrapping_add(MONITOR_PUSH_POSITIONS)
        .wrapping_add(count.wrapping_mul(4));
    wr(c, at, frame_sp);

    let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let mon = rd(c, snd_root);
    let count = rd(c, mon.wrapping_add(MONITOR_PUSH_COUNT));
    let table = rd(c, mon.wrapping_add(0x20c));
    wr(c, table.wrapping_add(count.wrapping_mul(4)), 1);

    let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let mon = rd(c, snd_root);
    gcall(
        c,
        SET_RADIUS_VANISH,
        [
            mon.wrapping_add(MONITOR_PUSH_QUEUE),
            gain_table,
            1,
            t38_base,
        ],
    )?;

    let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let closer = gcall(c, IS_CLOSER_SECOND_VIEW, [sys, frame_sp, 1, t38_base])?;
    let mon = rd(c, snd_root);
    let count = rd(c, mon.wrapping_add(MONITOR_PUSH_COUNT));
    let listener_table = rd(c, mon.wrapping_add(MONITOR_LISTENER_TABLE));
    wr(
        c,
        listener_table.wrapping_add(count.wrapping_mul(4)),
        closer,
    );

    let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let mon = rd(c, snd_root);
    let count = rd(c, mon.wrapping_add(MONITOR_PUSH_COUNT));
    let priority_table = rd(c, mon.wrapping_add(MONITOR_PRIORITY_TABLE));
    wr(c, priority_table.wrapping_add(count.wrapping_mul(4)), 0x50);
    let handle = gcall(
        c,
        PLAY_PUSHED,
        [sys, priority_table, listener_table, t38_base],
    )?;

    let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let mon = rd(c, snd_root);
    let time = rd(c, mon.wrapping_add(MONITOR_PUSH_TIME));
    let deadline = time.wrapping_add(0x32);
    gcall(c, TRACK_SOUND, [sys, obj, handle, deadline, 0, 0])?;
    Ok(())
}

/// `void SSXAudioSystem_PlayObjectSound(SSXAudioSystem* self, WorldObject* obj, int sound)`
/// (0x2974a0): play a world object's one-shot sound at the object's position.
pub fn ssx_audio_system_play_object_sound(c: &mut Cpu, sys: u32, obj: u32, sound: u64) -> R<()> {
    with_stack(c, 0x90, |c, frame_sp| {
        play_object_sound_body(c, sys, obj, sound, frame_sp)
    })
}

// --- SSXAudioSystem_PlayGrabTrickSound (0x0029a530). ------------------------------------------

/// `void SSXAudioSystem::PlayGrabTrickSound(Rider* rider)` (0x29a530): when the rider has a
/// pending grab sound (`+0x874` non-zero and `+0x87c` non-zero), push sample `0x77` on the
/// monitor's queue, store the channel gain and play it.
pub fn ssx_audio_system_play_grab_trick_sound(c: &mut Cpu, sys: u32, rider: u32) -> R<()> {
    let pending = rd(c, rider.wrapping_add(RIDER_PENDING));
    if pending == 0 {
        return Ok(());
    }
    let count = rd(c, rider.wrapping_add(RIDER_PENDING_COUNT));
    if count == 0 {
        return Ok(());
    }
    let monitor = rd(c, sys.wrapping_add(AUDIO_MONITOR));
    push_play_record(c, monitor)?;
    let sample_arr = push_bank_sample(c, sys, 0, 0x77);
    let snd_root = rd(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let gain = gcall(c, GET_CHANNEL_GAIN, [sys, 9, 0, sample_arr])?;
    let (monitor, gain_table) = store_gain(c, snd_root, gain);
    gcall(c, PLAY_PUSHED, [sys, monitor, gain_table, sample_arr])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_on_race_position_change(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_on_race_position_change(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_object_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_object_sound(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_grab_trick_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_grab_trick_sound(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_9e28,
        a_ssx_audio_system_on_race_position_change,
        "SSXAudioSystem_OnRacePositionChange",
    ),
    (
        0x0029_74a0,
        a_ssx_audio_system_play_object_sound,
        "SSXAudioSystem_PlayObjectSound",
    ),
    (
        0x0029_a530,
        a_ssx_audio_system_play_grab_trick_sound,
        "SSXAudioSystem_PlayGrabTrickSound",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};

    const GATE: u32 = DATA + 0x2380;
    const MAGIC: u32 = 0x5e20_0029;
    const CFG: u32 = DATA + 0x10100;

    const C_RACE4: u32 = 0x00;
    const C_FIND_RIDER: u32 = 0x04;
    const C_TRACKED: u32 = 0x08;
    const C_REPLAY: u32 = 0x0c;
    const C_CLOSER: u32 = 0x10;
    const C_HANDLE: u32 = 0x14;

    const SYS: u32 = DATA + 0x14_000;
    const SND_ROOT: u32 = DATA + 0x1a_800;
    const MONITOR: u32 = DATA + 0x1b_000;
    const TBL34: u32 = DATA + 0x1c_000;
    const TBL38: u32 = DATA + 0x1c_400;
    const TBL3C: u32 = DATA + 0x1c_800;
    const TBL60: u32 = DATA + 0x1c_c00;
    const TBL64: u32 = DATA + 0x1d_000;
    const TBL68: u32 = DATA + 0x1d_400;
    const TBL6C: u32 = DATA + 0x1d_800;
    const TBL70: u32 = DATA + 0x1d_c00;
    const TBL74: u32 = DATA + 0x1e_000;
    const TBL78: u32 = DATA + 0x1e_400;
    const TBL7C: u32 = DATA + 0x1e_800;
    const TBL80: u32 = DATA + 0x1e_c00;
    const TBL84: u32 = DATA + 0x1f_000;
    const RECORDS: u32 = DATA + 0x21_000;
    const PUSH_BANK: u32 = DATA + 0x22_000;
    const PUSH_SAMPLE: u32 = DATA + 0x22_100;
    const RIDER: u32 = DATA + 0x24_000;
    const OBJ: u32 = DATA + 0x26_000;
    const PASSED: u32 = DATA + 0x27_000;
    const PASSER: u32 = DATA + 0x28_000;
    const MODULE: u32 = DATA + 0x29_000;
    const RACE_MAN: u32 = DATA + 0x2a_000;
    const OTHER_RIDER: u32 = DATA + 0x2b_000;
    const BE_LIB: u32 = DATA + 0x2c_000;
    const IFACE: u32 = DATA + 0x2c_100;
    const TRACK: u32 = DATA + 0x2c_200;
    const GAIN_PTR: u32 = DATA + 0x2d_000;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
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
        fake_bel_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| answer(c, BE_LIB);
        fake_bel_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| answer(c, IFACE);
        fake_track_info s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| answer(c, TRACK);
        fake_is_race4 s08 OVERRIDE_002A4290 f_002a4290__generated |c| {
            let v = c.bus.read32(CFG + C_RACE4);
            answer(c, v)
        };
        fake_game_module s07 OVERRIDE_0028B1C8 f_0028b1c8__generated |c| answer(c, MODULE);
        fake_race_man s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| answer(c, RACE_MAN);
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read32(CFG + C_FIND_RIDER);
            answer(c, v)
        };
        fake_tracked s08 OVERRIDE_00295028 f_00295028__generated |c| {
            let v = c.bus.read32(CFG + C_TRACKED);
            answer(c, v)
        };
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG + C_REPLAY);
            answer(c, v)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| answer(c, GAIN_PTR);
        fake_play s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG + C_HANDLE);
            answer(c, v)
        };
        fake_track_sound s08 OVERRIDE_00295628 f_00295628__generated |c| answer(c, 0);
        fake_rider_say s08 OVERRIDE_002A0560 f_002a0560__generated |c| answer(c, 0);
        fake_radius s08 OVERRIDE_002A9988 f_002a9988__generated |c| answer(c, 0);
        fake_closer s07 OVERRIDE_00288940 f_00288940__generated |c| {
            let v = c.bus.read32(CFG + C_CLOSER);
            answer(c, v)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let n = c.g[A2][0] as u32;
            for i in 0..n.min(64) {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer(c, dst)
        };
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            fix(c, &mut r, seed);
        });
    }

    /// The common audio system, bank monitor, queue table and template fixture.
    fn setup_world(c: &mut Cpu, r: &mut Rng, count: u32) {
        fill(c, r, MONITOR, 0x300 / 4);
        for (rel, table) in [
            (QUEUE_TEMPLATE_BASE, RECORDS),
            (QUEUE_TABLE_34, TBL34),
            (QUEUE_TABLE_38, TBL38),
            (QUEUE_TABLE_3C, TBL3C),
            (QUEUE_TABLE_60, TBL60),
            (QUEUE_TABLE_64, TBL64),
            (QUEUE_TABLE_68, TBL68),
            (QUEUE_TABLE_6C, TBL6C),
            (QUEUE_TABLE_70, TBL70),
            (QUEUE_TABLE_74, TBL74),
            (QUEUE_TABLE_78, TBL78),
            (QUEUE_TABLE_7C, TBL7C),
            (QUEUE_TABLE_80, TBL80),
            (QUEUE_TABLE_84, TBL84),
        ] {
            wr(c, MONITOR + MONITOR_PUSH_QUEUE + rel, table);
        }
        wr(c, MONITOR + MONITOR_PUSH_COUNT, count);
        wr(c, MONITOR + MONITOR_PUSH_TIME, r.next_u32() % 10000);
        for table in [
            TBL34, TBL38, TBL3C, TBL60, TBL64, TBL68, TBL6C, TBL70, TBL74, TBL78, TBL7C, TBL80,
            TBL84,
        ] {
            fill(c, r, table, 0x20);
        }
        fill(c, r, RECORDS, 0x40);
        fill(c, r, PUSH_BANK, 0x10);
        fill(c, r, PUSH_SAMPLE, 0x10);
        wr(c, SYS + AUDIO_MONITOR, MONITOR);
        wr(c, SYS + AUDIO_PUSH_BANK, PUSH_BANK);
        wr(c, SYS + AUDIO_PUSH_SAMPLE, PUSH_SAMPLE);
        wr(c, SYS + AUDIO_SND_ROOT, SND_ROOT);
        wr(c, SND_ROOT, MONITOR);
    }

    // --- SSXAudioSystem_OnRacePositionChange. -------------------------------------------------
    // Branches: BELibrary_GetInstance/GetInterface always; race-type byte off, on with
    // IsRaceType4 false/true; game module zero/four race type; rider human/local combinations,
    // FindRider mismatch/match; racer-count sum below/above two; position zero/non-zero and
    // full 64-bit signed `position < limit` both ways; tracked-sound playing yes/no; replay
    // yes/no; play record push, gain pointer, Audio_PlayPushedSound and TrackSound; taunt with
    // passed/passer zero and non-zero on each side.

    #[test]
    fn ssx_audio_system_on_race_position_change_boundary() {
        run(
            ssx3_ee::s08::f_00299e28__generated,
            a_ssx_audio_system_on_race_position_change,
            0x0029_9e28,
            240,
            &|c, r, seed| {
                setup_world(c, r, seed % 3);
                c.bus.write8(AUDIO_RACE_TYPE_CHECK, (seed % 3 == 0) as u8);
                wr(c, CFG + C_RACE4, if seed % 5 == 0 { 0 } else { 1 });
                wr(
                    c,
                    MODULE + MODULE_RACE_TYPE,
                    if seed % 11 == 0 { 2 } else { 4 },
                );
                let human = if seed % 4 == 1 { 0 } else { 1 };
                let local = if seed % 7 == 2 { 0 } else { 1 };
                wr(c, RIDER + RIDER_PENDING, human);
                wr(c, RIDER + RIDER_PENDING_COUNT, local);
                wr(
                    c,
                    CFG + C_FIND_RIDER,
                    if seed % 6 == 5 { OTHER_RIDER } else { RIDER },
                );
                let count_a = [1u32, 1, 0, 0xffff_ffff, 0x7fff_ffff][(seed % 5) as usize];
                let count_b = [0u32, 1, 2, 3, 1][(seed % 5) as usize];
                wr(c, RACE_MAN + RACE_MAN_COUNT_A, count_a);
                wr(c, RACE_MAN + RACE_MAN_COUNT_B, count_b);
                wr(c, CFG + C_TRACKED, (seed % 8 == 0) as u32);
                wr(c, CFG + C_REPLAY, ((seed / 6) % 4 == 1) as u32);
                wr(c, CFG + C_HANDLE, 0x4000 + (seed % 7));
                let position: u64 = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => 0x0000_0001_0000_0000,
                    4 => 0x0000_0000_ffff_ffff,
                    _ => 0xffff_ffff_0000_0001,
                };
                let limit: u64 = match (seed / 6) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => 0x0000_0001_0000_0000,
                    _ => 0x0000_0000_ffff_ffff,
                };
                let passed = if seed % 4 == 0 { 0 } else { PASSED as u64 };
                let passer = if seed % 4 == 1 { 0 } else { PASSER as u64 };
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(RIDER);
                c.g[A2][0] = passed;
                c.g[A3][0] = passer;
                c.g[T0][0] = limit;
                c.g[T1][0] = position;
            },
        );
    }

    // --- SSXAudioSystem_PlayObjectSound. ------------------------------------------------------
    // Branches: sound 0 (early return); sound 0x66 with track flag zero (early return) and set;
    // suppression word non-negative and negative; tracked sound playing yes/no; each bank range
    // (<100 bank 2, <150 bank 8, <200 bank 9, else bank 4), negative and high-word sound values;
    // push record, pushBank/pushSample, gain pointer, radius/vanish floats, position stack copy,
    // listener table, priority table, Audio_PlayPushedSound and TrackSound. The template-byte
    // clamp's negative and `<127` arms are unreachable (the entry was just written with 0x7f).

    #[test]
    fn ssx_audio_system_play_object_sound_boundary() {
        const SOUNDS: [u64; 16] = [
            0,
            0x66,
            0x63,
            0x64,
            0x95,
            0x96,
            0xc7,
            0xc8,
            0xe6,
            0xffff_ffff_ffff_fffd,
            0x0000_0001_0000_0066,
            0x0000_0000_0000_0066,
            5,
            99,
            100,
            150,
        ];
        run(
            ssx3_ee::s08::f_002974a0__generated,
            a_ssx_audio_system_play_object_sound,
            0x0029_74a0,
            240,
            &|c, r, seed| {
                setup_world(c, r, (seed / 4) % 3);
                fill(c, r, OBJ + 0x40, 4);
                wr(c, TRACK, ((seed / 16) % 2) as u32);
                let suppress = match (seed / 3) % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => 0x7fff_ffff,
                };
                wr(c, SYS + AUDIO_POS_SUPPRESS, suppress);
                wr(c, CFG + C_TRACKED, ((seed / 7) % 2 == 0) as u32);
                wr(c, CFG + C_CLOSER, ((seed / 11) % 2) as u32);
                wr(c, CFG + C_HANDLE, 0x1000 + (seed % 13));
                let sound = SOUNDS[(seed % 16) as usize];
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(OBJ);
                c.g[A2][0] = sound;
            },
        );
    }

    // --- SSXAudioSystem_PlayGrabTrickSound. ---------------------------------------------------
    // Branches: pending flag zero (early return); pending non-zero with pending count zero
    // (early return); pending count positive and negative (both play); push record, sample
    // 0x77, gain pointer and Audio_PlayPushedSound.

    #[test]
    fn ssx_audio_system_play_grab_trick_sound_boundary() {
        run(
            ssx3_ee::s08::f_0029a530__generated,
            a_ssx_audio_system_play_grab_trick_sound,
            0x0029_a530,
            240,
            &|c, r, seed| {
                setup_world(c, r, seed % 3);
                let pending = if seed % 4 == 0 { 0 } else { 1 };
                let count = match (seed / 4) % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 5,
                    _ => 0xffff_ffff,
                };
                wr(c, RIDER + RIDER_PENDING, pending);
                wr(c, RIDER + RIDER_PENDING_COUNT, count);
                wr(c, CFG + C_HANDLE, 0x2000 + (seed % 11));
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(RIDER);
            },
        );
    }
}
