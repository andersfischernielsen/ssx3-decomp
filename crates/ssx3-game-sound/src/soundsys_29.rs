//! `soundsys_29` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-29`):
//! `SSXAudioSystem_StartTrickMeterSound`, `SSXAudioSystem_OnTrickLanded` and
//! `SSXAudioSystem_PlayAnimEventSound51`.
//!
//! The audio system, its push monitor (`self+0`), the push-bank/push-sample tables
//! (`self+4`/`self+8`), the held sound-manager reference (`self+0x118` -> root monitor), the
//! rider flags/source pointer and the push queue's fixed tables stay in guest RAM at their
//! addresses and layouts; fields are accessed through named offsets. Every guest call stays a
//! `gcall` by address so the call logs match the generated bodies' (including the memset, gain,
//! listener, play, stop-handle and arcade-say calls).
//!
//! Floats: no FPU arithmetic happens here; `StartTrickMeterSound` reproduces the old
//! `mtc1 $zero, f12` (`0.0`) before its `BankMonitor_StopHandle` call. The other two functions
//! leave `f12`/`f13` untouched, as the old bodies did.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the `v0`/`v1`
//! leftovers of void functions, and stale argument registers left for callees that do not read
//! them. All three bodies inlined the same `sndPlayVoice` push sequence (count increment, 24-byte
//! template copy, target/table clears, delay-record memset, parameter tables, bank/sample
//! records); it is shared in [`push_voice_entry`]. `PlayAnimEventSound51` additionally writes
//! 127 to the root monitor's volume table and clamps the record's volume byte into `0..=127`
//! (with the original load points so table aliases behave the same). Kernel services: none (all
//! calls are guest calls).

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{
    reg::{RA, V0},
    sx,
};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio,
};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::vbase::vbase;

use crate::soundsys_10::{bm, bm_mut, set_position};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SSX_AUDIO_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const MEMSET: u32 = 0x0041_6210;
const SSX_AUDIO_GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const SSX_AUDIO_GET_RIDER_LISTENER_INDEX: u32 = 0x0028_8a20;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const SSX_AUDIO_ARCADE_SAY_2133: u32 = 0x002a_3de0;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem`: the push monitor (the bank manager's virtual-base word
/// `cBankSys::_vb$12cBankManager`, `+0`), the push-bank/push-sample tables, the held
/// sound-manager reference (the stream system's virtual-base word `cMusicSys::_vb$10cStreamSys`,
/// `+0x118`, whose own first word names the bank manager) and the last trick-meter sound handle.
/// The virtual-base words are read with `audio_vbase`/`vbase`.
#[cfg(test)]
const SELF_MGR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const SELF_BANK_TABLE: u32 = 0x0004;
#[cfg(test)]
const SELF_SAMPLE_TABLE: u32 = 0x0008;
#[cfg(test)]
const SELF_HOLDER: u32 = SsxAudio::MUSIC_SYS_VBASE;
#[cfg(test)]
const SELF_TRICK_METER_HANDLE: u32 = 0x5fdc;

/// A monitor (root or push): the inline push params/queue at `+0x1d8`, the current slot at
/// `+0x1f4`, the 24-byte template at `+0x1dc`, the inline target/source array at `+0x1fc`, the
/// gain table pointer at `+0x214`, the listener table pointer at `+0x23c`, and the queue table
/// pointers / record array. These are the same offsets `soundsys_23` names.
const MGR_SUB: u32 = 0x1d8;
#[cfg(test)]
const MGR_CUR: u32 = 0x1f4;
const MGR_TEMPLATE: u32 = 0x1dc;
#[cfg(test)]
const MGR_GAIN: u32 = 0x214;
#[cfg(test)]
const MGR_LISTENER: u32 = 0x23c;
#[cfg(test)]
const SUB_RECORDS: u32 = 0x20;
#[cfg(test)]
const SUB_34: u32 = 0x34;
#[cfg(test)]
const SUB_38: u32 = 0x38;
#[cfg(test)]
const SUB_3C: u32 = 0x3c;
#[cfg(test)]
const SUB_60: u32 = 0x60;
#[cfg(test)]
const SUB_64: u32 = 0x64;
#[cfg(test)]
const SUB_68: u32 = 0x68;
#[cfg(test)]
const SUB_6C: u32 = 0x6c;
#[cfg(test)]
const SUB_70: u32 = 0x70;
#[cfg(test)]
const SUB_74: u32 = 0x74;
#[cfg(test)]
const SUB_78: u32 = 0x78;
#[cfg(test)]
const SUB_7C: u32 = 0x7c;
#[cfg(test)]
const SUB_80: u32 = 0x80;
#[cfg(test)]
const SUB_84: u32 = 0x84;
const SUB_SLOTS: u32 = 0x40;

/// `Rider`: the source holder address referenced by index `0x110`.
const RIDER_SOURCE: u32 = 0x110;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A word of the audio system around the sub-queue at `queue` (`mgr + 0x1d8`).
fn qd<T>(c: &mut Cpu, queue: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, queue, BANK_MONITOR, f)
}

/// `table[cur] = value` for the queue's per-slot tables: the current slot is re-read from
/// `mgr+0x1f4` and the table base (`field`) on every store.
fn queue_store(
    c: &mut Cpu,
    mgr: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let cur = bm(c, mgr, |a| a.opts_inst as u32);
    let base = bm(c, mgr, field);
    let at = base
        .wrapping_add(cur.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The pushed-voice entry shared by all three functions: increment the push count, copy the
/// 24-byte template into the ring record, zero the target/table entries, memset the 8-byte
/// delay slot, fill the entry parameters (100, 90, 50, 127, 1) and record bank 0 / `sample` in the
/// system's push arrays. Each table store re-reads the current count and table pointer at its
/// original point.
fn push_voice_entry(c: &mut Cpu, self_: u32, sample: u32) -> R<()> {
    let mgr = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let queue = mgr.wrapping_add(MGR_SUB);

    let cur_old = bm(c, mgr, |a| a.opts_inst as u32);
    bm_mut(c, mgr, |a| a.opts_inst = cur_old.wrapping_add(1) as i32);

    // Template copy: read all three unaligned qwords, then store them into the ring record.
    let cur = bm(c, mgr, |a| a.opts_inst as u32);
    let records = bm(c, mgr, |a| a.opts_current);
    let record = records.wrapping_add(cur.wrapping_mul(0x18));
    let w0 = Addr(mgr.wrapping_add(MGR_TEMPLATE)).read_u64_unaligned(c);
    let w1 = Addr(mgr.wrapping_add(MGR_TEMPLATE + 8)).read_u64_unaligned(c);
    let w2 = Addr(mgr.wrapping_add(MGR_TEMPLATE + 16)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, w0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(record.wrapping_add(16)).write_u64_unaligned(c, w2);

    // The inline target array at mgr+0x1fc.
    let cur = bm(c, mgr, |a| a.opts_inst as u32);
    set_position(c, mgr, cur, 0);

    queue_store(c, mgr, |a| a.opts_pos_static, 2, 0, 0);

    // table38[cur] = the signed first byte of the copied record.
    let cur = bm(c, mgr, |a| a.opts_inst as u32);
    let records2 = bm(c, mgr, |a| a.opts_current);
    let table38 = bm(c, mgr, |a| a.opts_base_vol);
    let record2 = records2.wrapping_add(cur.wrapping_mul(0x18));
    let first_byte = c.lb(record2) as u32;
    wr32(c, table38.wrapping_add(cur.wrapping_shl(2)), first_byte);

    queue_store(c, mgr, |a| a.opts_vol_control, 2, 0, 0);

    // memset(&queue->slots[count], 0, 8): the callback slot of the new entry.
    let cur = bm(c, mgr, |a| a.opts_inst as u32);
    let slot = queue
        .wrapping_add(cur.wrapping_shl(3))
        .wrapping_add(SUB_SLOTS);
    let _ = c.lend_at(&[slot], |c| gcall(c, MEMSET, [slot, 0, 8]))?;

    queue_store(c, mgr, |a| a.opts_ptr, 2, 0, 0);
    queue_store(c, mgr, |a| a.opts_viewport, 2, 0, 0);
    queue_store(c, mgr, |a| a.opts_vanish, 2, 0, 0);
    queue_store(c, mgr, |a| a.opts_radius, 2, 0, 0);
    queue_store(c, mgr, |a| a.opts_delay, 4, 4, 0);
    queue_store(c, mgr, |a| a.opts_delay, 4, 0, 0x64);
    queue_store(c, mgr, |a| a.opts_delay, 4, 8, 0x5a);
    queue_store(c, mgr, |a| a.opts_delay, 4, 0xc, 0x32);
    queue_store(c, mgr, |a| a.opts_external_vol, 2, 0, 0);
    queue_store(c, mgr, |a| a.opts_two_player_pan, 2, 0, 0);
    queue_store(c, mgr, |a| a.opts_two_player_side, 2, 0, 0);
    queue_store(c, mgr, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    queue_store(c, mgr, |a| a.opts_close_on_end, 2, 0, 1);

    // pushBank[count] = 0; pushSample[count] = sample (the monitor is re-read from self).
    let mgr_b = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let bank_table = read_audio(c, self_, |a| a.bank_sys_bank);
    let cur = bm(c, mgr_b, |a| a.opts_inst as u32);
    wr32(c, bank_table.wrapping_add(cur.wrapping_shl(2)), 0);
    let mgr_s = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let sample_table = read_audio(c, self_, |a| a.bank_sys_patch);
    let cur = bm(c, mgr_s, |a| a.opts_inst as u32);
    wr32(c, sample_table.wrapping_add(cur.wrapping_shl(2)), sample);
    Ok(())
}

// --- SSXAudioSystem_StartTrickMeterSound. ------------------------------------------------------

/// `void SSXAudioSystem_StartTrickMeterSound(SSXAudioSystem* self, Rider* rider)`
/// (0x29b0e0): outside replays, for a human local rider, stops the previous trick-meter voice
/// (`self+0x5fdc`, unless -1) through `BankMonitor_StopHandle(root+0x1d8, handle, 1, 0.0)`,
/// pushes sound 0x66 (kind 9) onto the push queue with its channel-9 gain and plays it
/// (`Audio_PlayPushedSound`), keeping the returned handle at `self+0x5fdc`.
pub fn ssx_audio_system_start_trick_meter_sound(c: &mut Cpu, self_: u32, rider: u32) -> R<()> {
    let _ = gcall(c, SSX_AUDIO_IS_REPLAY_PLAYING, [self_])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let human = read_rider(c, rider, |x| x.is_human) as u32;
    let mut local = false;
    if human != 0 {
        local = read_rider(c, rider, |x| x.is_local) != 0;
    }
    if !local {
        return Ok(());
    }

    let previous = read_audio(c, self_, |a| a.uber_spin_handle) as u32;
    if previous != 0xffff_ffff {
        let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
        let root = vbase(c, holder);
        let queue = root.wrapping_add(MGR_SUB);
        c.f[12] = 0;
        let _ = gcall(c, BANK_MONITOR_STOP_HANDLE, [queue, previous, 1])?;
    }

    push_voice_entry(c, self_, 0x66)?;

    let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let gain = gcall(c, SSX_AUDIO_GET_CHANNEL_GAIN_PTR, [self_, 9, 0])?;
    let root = vbase(c, holder);
    let cur = bm(c, root, |a| a.opts_inst as u32);
    let gain_table = bm(c, root, |a| a.opts_vol_control);
    wr32(c, gain_table.wrapping_add(cur.wrapping_shl(2)), gain);

    let handle = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [self_])?;
    with_audio(c, self_, |a| a.uber_spin_handle = handle as i32);
    Ok(())
}

// --- SSXAudioSystem_OnTrickLanded. -------------------------------------------------------------

/// `void SSXAudioSystem_OnTrickLanded(SSXAudioSystem* self, Rider* rider, int runUbers, int ubers)`
/// (0x29b430; the generated body's `a3` `ubers` is compared as a full 64-bit value): outside
/// replays, for a human local rider, pushes sample 0x67 onto the push queue with its channel-9
/// gain and plays it; then, when `ubers < 4` and the sign-extended 32-bit `ubers + runUbers`
/// reaches 4 but not 9, calls `SSXAudioSystem_ArcadeSay2133(self, rider, 1)`.
pub fn ssx_audio_system_on_trick_landed(
    c: &mut Cpu,
    self_: u32,
    rider: u32,
    run_ubers: u32,
    ubers: u64,
) -> R<()> {
    let _ = gcall(c, SSX_AUDIO_IS_REPLAY_PLAYING, [self_])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let human = read_rider(c, rider, |x| x.is_human) as u32;
    let mut local = false;
    if human != 0 {
        local = read_rider(c, rider, |x| x.is_local) != 0;
    }
    if !local {
        return Ok(());
    }

    push_voice_entry(c, self_, 0x67)?;

    let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let gain = gcall(c, SSX_AUDIO_GET_CHANNEL_GAIN_PTR, [self_, 9, 0])?;
    let root = vbase(c, holder);
    let cur = bm(c, root, |a| a.opts_inst as u32);
    let gain_table = bm(c, root, |a| a.opts_vol_control);
    wr32(c, gain_table.wrapping_add(cur.wrapping_shl(2)), gain);

    let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [self_])?;

    let sum = sx((ubers as u32).wrapping_add(run_ubers));
    if (ubers as i64) < 4 && (sum as i64) >= 4 && (sum as i64) < 9 {
        let _ = gcall(c, SSX_AUDIO_ARCADE_SAY_2133, [self_, rider, 1])?;
    }
    Ok(())
}

// --- SSXAudioSystem_PlayAnimEventSound51. ------------------------------------------------------

/// `void SSXAudioSystem_PlayAnimEventSound51(SSXAudioSystem* self, Rider* rider)`
/// (0x29b968): for a human local rider, pushes the rider voice sample 0x50 with its channel-5
/// gain, clears the source pointer/listener on the root monitor, writes 127 to the root monitor's
/// volume table and clamps the record's volume byte, sets the rider's source (`rider+0x110`) and
/// listener index, and plays it (`Audio_PlayPushedSound`).
pub fn ssx_audio_system_play_anim_event_sound51(c: &mut Cpu, self_: u32, rider: u32) -> R<()> {
    let human = read_rider(c, rider, |x| x.is_human) as u32;
    let mut local = false;
    if human != 0 {
        local = read_rider(c, rider, |x| x.is_local) != 0;
    }
    if !local {
        return Ok(());
    }

    push_voice_entry(c, self_, 0x50)?;

    // Root monitor: volume[count] = 127, then clamp the record's volume byte.
    let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let root = vbase(c, holder);
    let params = root.wrapping_add(MGR_SUB);
    let cur0 = bm(c, root, |a| a.opts_inst as u32);
    let table38 = bm(c, root, |a| a.opts_base_vol);
    wr32(c, table38.wrapping_add(cur0.wrapping_shl(2)), 0x7f);

    let a0 = bm(c, root, |a| a.opts_inst as u32);
    let v1_cur = qd(c, params, |a| a.opts_inst as u32);
    let table38b = qd(c, params, |a| a.opts_base_vol);
    let records = qd(c, params, |a| a.opts_current);
    let off = a0.wrapping_mul(0x18);
    let at = v1_cur.wrapping_shl(2).wrapping_add(table38b);
    let vol0 = c.lw(at) as i64;
    let record = off.wrapping_add(records);
    let vol = if vol0 < 127 {
        let cur3 = qd(c, params, |a| a.opts_inst as u32);
        let at3 = cur3.wrapping_shl(2).wrapping_add(table38b);
        if (c.lw(at3) as i64) < 0 {
            0
        } else {
            let cur4 = qd(c, params, |a| a.opts_inst as u32);
            let at4 = cur4.wrapping_shl(2).wrapping_add(table38b);
            if (c.lw(at4) as i64) < 127 {
                c.lbu(at4) as u32
            } else {
                0x7f
            }
        }
    } else {
        let cur4 = qd(c, params, |a| a.opts_inst as u32);
        let at4 = cur4.wrapping_shl(2).wrapping_add(table38b);
        if (c.lw(at4) as i64) < 127 {
            c.lbu(at4) as u32
        } else {
            0x7f
        }
    };
    c.sb(record, vol as u64);

    // Gain pointer in the root's gain table (holder captured before the call).
    let holder_gain = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let gain = gcall(c, SSX_AUDIO_GET_CHANNEL_GAIN_PTR, [self_, 5, 0])?;
    let root_gain = vbase(c, holder_gain);
    let cur_gain = bm(c, root_gain, |a| a.opts_inst as u32);
    let gain_table = bm(c, root_gain, |a| a.opts_vol_control);
    wr32(c, gain_table.wrapping_add(cur_gain.wrapping_shl(2)), gain);

    // Source pointer `rider+0x110` in the root's inline target array.
    let source = rider.wrapping_add(RIDER_SOURCE);
    let holder_src = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let root_src = vbase(c, holder_src);
    let cur_src = bm(c, root_src, |a| a.opts_inst as u32);
    set_position(c, root_src, cur_src, source);

    // Listener index in the root's listener table.
    let holder_lst = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let listener = gcall(c, SSX_AUDIO_GET_RIDER_LISTENER_INDEX, [self_, rider])?;
    let root_lst = vbase(c, holder_lst);
    let cur_lst = bm(c, root_lst, |a| a.opts_inst as u32);
    let listener_table = bm(c, root_lst, |a| a.opts_viewport);
    wr32(
        c,
        listener_table.wrapping_add(cur_lst.wrapping_shl(2)),
        listener,
    );

    let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [self_])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_start_trick_meter_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_start_trick_meter_sound(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_on_trick_landed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_on_trick_landed(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_anim_event_sound51(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_anim_event_sound51(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_b0e0,
        a_ssx_audio_system_start_trick_meter_sound,
        "SSXAudioSystem_StartTrickMeterSound",
    ),
    (
        0x0029_b430,
        a_ssx_audio_system_on_trick_landed,
        "SSXAudioSystem_OnTrickLanded",
    ),
    (
        0x0029_b968,
        a_ssx_audio_system_play_anim_event_sound51,
        "SSXAudioSystem_PlayAnimEventSound51",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const RIDER_HUMAN: u32 = 0x874;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::vbase::VbPtr;

    /// Adopt the three virtual-base words (`SELF+0`, `SELF+0x118`, `HOLDER`; their blocks made
    /// stale) on about half the seeds, after every raw write of the fixture.
    fn adopt_vbases(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in [SELF + SELF_MGR, SELF + SELF_HOLDER, HOLDER] {
                crate::difftest::adopt_stale::<VbPtr>(c, at);
            }
        }
    }

    // The offsets of typed fields, to fill the block.
    const RIDER_LOCAL: u32 = 0x87c;

    const GATE: u32 = DATA + 0x24a0;
    const MAGIC: u32 = 0x5e20_003b;

    const CFG: u32 = DATA + 0x10000;
    const CFG_REPLAY: u32 = 0x00;
    const CFG_GAIN: u32 = 0x10;
    const CFG_LISTENER: u32 = 0x14;
    const CFG_HANDLE: u32 = 0x18;

    const SELF: u32 = DATA + 0x20000;
    const MGR: u32 = DATA + 0x26000;
    const ROOT: u32 = DATA + 0x27000;
    const HOLDER: u32 = DATA + 0x28000;
    const RIDER: u32 = DATA + 0x29000;
    const TBL: u32 = DATA + 0x30000;
    const RECORDS: u32 = TBL;
    const TBASE: u32 = TBL + 0x1400;
    const T34: u32 = TBASE;
    const T38: u32 = TBASE + 0x100;
    const T3C: u32 = TBASE + 0x200;
    const T60: u32 = TBASE + 0x300;
    const T64: u32 = TBASE + 0x400;
    const T68: u32 = TBASE + 0x500;
    const T6C: u32 = TBASE + 0x600;
    const T70: u32 = TBASE + 0x700;
    const T74: u32 = TBASE + 0x800;
    const T78: u32 = TBASE + 0x900;
    const T7C: u32 = TBASE + 0xa00;
    const T80: u32 = TBASE + 0xb00;
    const T84: u32 = TBASE + 0xc00;
    const BANK_TABLE: u32 = TBL + 0x2200;
    const SAMPLE_TABLE: u32 = TBL + 0x2300;
    const GAIN_TBL: u32 = TBL + 0x2400;
    const LISTENER_TBL: u32 = TBL + 0x2800;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name,
                        prev_cell($name),
                    );)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read64(CFG + CFG_REPLAY);
            answer64(c, v)
        };
        fake_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| answer(c, 0);
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG + CFG_GAIN);
            answer(c, v)
        };
        fake_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let v = c.bus.read32(CFG + CFG_LISTENER);
            answer(c, v)
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_HANDLE);
            answer(c, v)
        };
        fake_arcade_say s08 OVERRIDE_002A3DE0 f_002a3de0__generated |c| answer(c, 0);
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

    /// Push-queue table pointers and current slot for the push monitor.
    fn push_tables(c: &mut Cpu, mgr: u32, cur: u32) {
        put32(c, mgr + MGR_CUR, cur);
        let q = mgr + MGR_SUB;
        put32(c, q + SUB_RECORDS, RECORDS);
        put32(c, q + SUB_34, T34);
        put32(c, q + SUB_38, T38);
        put32(c, q + SUB_3C, T3C);
        put32(c, q + SUB_60, T60);
        put32(c, q + SUB_64, T64);
        put32(c, q + SUB_68, T68);
        put32(c, q + SUB_6C, T6C);
        put32(c, q + SUB_70, T70);
        put32(c, q + SUB_74, T74);
        put32(c, q + SUB_78, T78);
        put32(c, q + SUB_7C, T7C);
        put32(c, q + SUB_80, T80);
        put32(c, q + SUB_84, T84);
    }

    /// Root-monitor fields used for the gain/source/listener tables and the volume clamp.
    fn root_tables(c: &mut Cpu, root: u32, cur: u32) {
        put32(c, root + MGR_CUR, cur);
        let q = root + MGR_SUB;
        put32(c, q + SUB_RECORDS, RECORDS);
        put32(c, q + SUB_38, T38);
        put32(c, root + MGR_GAIN, GAIN_TBL);
        put32(c, root + MGR_LISTENER, LISTENER_TBL);
    }

    /// Shared sound-system state: a distinct push monitor (`SELF+0` -> `MGR`) and root monitor
    /// (`SELF+0x118` -> `HOLDER` -> `ROOT`), filled tables and random configurable fake answers.
    fn base_state(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        arm(c);
        fill(c, &mut r, SELF, 0x6000 / 4);
        fill(c, &mut r, MGR, 0x420 / 4);
        fill(c, &mut r, ROOT, 0x420 / 4);
        fill(c, &mut r, HOLDER, 0x40 / 4);
        fill(c, &mut r, RIDER, 0x880 / 4);
        fill(c, &mut r, TBL, 0x2c00 / 4);

        put32(c, SELF + SELF_MGR, MGR);
        put32(c, SELF + SELF_BANK_TABLE, BANK_TABLE);
        put32(c, SELF + SELF_SAMPLE_TABLE, SAMPLE_TABLE);
        put32(c, SELF + SELF_HOLDER, HOLDER);
        put32(c, HOLDER, ROOT);
        push_tables(c, MGR, seed % 4);
        root_tables(c, ROOT, (seed / 4) % 4);

        put32(c, CFG + CFG_GAIN, r.next_u32());
        put32(c, CFG + CFG_LISTENER, r.next_u32());
        put32(c, CFG + CFG_HANDLE, r.next_u32());
        r
    }

    // --- SSXAudioSystem_StartTrickMeterSound. -------------------------------------------------

    // Branches: IsReplayPlaying nonzero, high-word-only nonzero and zero (full 64-bit check);
    // human 0 (return), human nonzero with local 0 (return), local 1 and 0x80000000 (push);
    // previous trick-meter handle -1 (no StopHandle, f12 left untouched) and non--1 (StopHandle
    // with queue = root+0x1d8, handle, a2 = 1 and f12 = 0); push entry with current slots 0..3
    // (count increments), template copy, table38 signed byte, memset slot, all parameter tables,
    // push bank/sample; channel-9 gain lookup/store, play handle and stored at self+0x5fdc.
    #[test]
    fn ssx_audio_system_start_trick_meter_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029b0e0__generated,
            a_ssx_audio_system_start_trick_meter_sound,
            32,
            &|c, seed| {
                c.pc = 0x0029_b0e0;
                let _ = base_state(c, seed, 0x0029_b0e0);
                let m = seed % 8;
                let (human, local, replay, previous): (u32, u32, u64, u32) = match m {
                    0 => (1, 1, 1, 0x1234_0000),
                    1 => (1, 1, 1u64 << 32, 0x1234_0000),
                    2 => (0, 1, 0, 0x1234_0000),
                    3 => (1, 0, 0, 0x1234_0000),
                    4 => (1, 1, 0, 0xffff_ffff),
                    5 => (2, 0x8000_0000, 0, 0x7fff_0000 ^ seed),
                    6 => (3, 1, 0, 0xffff_ffff),
                    _ => (1, 0x8000_0000, 0, 0x1234_0000 + seed),
                };
                put32(c, RIDER + RIDER_HUMAN, human);
                put32(c, RIDER + RIDER_LOCAL, local);
                put64(c, CFG + CFG_REPLAY, replay);
                put32(c, SELF + SELF_TRICK_METER_HANDLE, previous);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(RIDER);
                adopt_vbases(c, seed);
                hold_live::<Rider>(c, RIDER);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    // --- SSXAudioSystem_OnTrickLanded. --------------------------------------------------------

    // Branches: IsReplayPlaying nonzero, high-word-only nonzero and zero; human 0, local 0 and
    // push (human 1/2, local 1/0x80000000); channel-9 gain/store and play; ubers full-64-bit
    // compare cases: ubers -1, 0, 1, 3, 4, 8, high-word-only >= 4, (1<<32)|3 (narrowing would
    // call), 0xffff_ffff_ffff_fffd (-3, low 32 wraps into 4..8), and sum < 4, 4..8 (call
    // ArcadeSay2133 with a2 = 1), 9+, and negative (0x80000000 run).
    #[test]
    fn ssx_audio_system_on_trick_landed_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029b430__generated,
            a_ssx_audio_system_on_trick_landed,
            48,
            &|c, seed| {
                c.pc = 0x0029_b430;
                let _ = base_state(c, seed, 0x0029_b430);
                let m = seed % 6;
                let replay: u64 = match m {
                    0 => 1,
                    1 => 1u64 << 32,
                    _ => 0,
                };
                let (human, local) = match m {
                    0 | 1 | 2 => (if m == 2 { 0 } else { 1 }, 1),
                    3 => (1, 0),
                    _ => {
                        let q = seed / 6;
                        (
                            if q % 2 == 0 { 1 } else { 2 },
                            if q % 3 == 0 { 0x8000_0000 } else { 1 },
                        )
                    }
                };
                let (ubers, run): (u64, u32) = if m >= 4 {
                    let combo = ((seed / 6) * 2 + (m - 4)) % 12;
                    match combo {
                        0 => (u64::MAX, 0),
                        1 => (0, 3),
                        2 => (3, 1),
                        3 => (1, 5),
                        4 => (3, 5),
                        5 => (3, 6),
                        6 => (4, 1),
                        7 => (8, 1),
                        8 => (1u64 << 32, 1),
                        9 => (0, 0x8000_0000),
                        10 => (0xffff_ffff_ffff_fffd, 7),
                        _ => ((1u64 << 32) | 3, 1),
                    }
                } else {
                    (0, 0)
                };
                put32(c, RIDER + RIDER_HUMAN, human);
                put32(c, RIDER + RIDER_LOCAL, local);
                put64(c, CFG + CFG_REPLAY, replay);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(RIDER);
                adopt_vbases(c, seed);
                hold_live::<Rider>(c, RIDER);
                c.g[A2][0] = sx(run);
                c.g[A3][0] = ubers;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    // --- SSXAudioSystem_PlayAnimEventSound51. -------------------------------------------------

    // Branches: human 0 (return), human nonzero local 0 (return), and the push path with human
    // 1/2 and local 1/0x80000000: template/table writes, memset, bank/sample, root volume entry
    // (127), volume clamp in the non-alias case (value 127) and aliased volume table cases whose
    // stored 127 turns the current index to 127 and reads a chosen word: negative (-> 0), <127
    // (-> byte), >=127 (-> 127); channel-5 gain store, rider source pointer, listener index and
    // Audio_PlayPushedSound.
    #[test]
    fn ssx_audio_system_play_anim_event_sound51_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029b968__generated,
            a_ssx_audio_system_play_anim_event_sound51,
            64,
            &|c, seed| {
                c.pc = 0x0029_b968;
                let _ = base_state(c, seed, 0x0029_b968);
                let m = seed % 8;
                let (human, local) = match m {
                    0 => (0, 1),
                    1 => (1, 0),
                    _ => {
                        let q = seed / 8;
                        (
                            if q % 2 == 0 { 1 } else { 2 },
                            if q % 3 == 0 { 0x8000_0000 } else { 1 },
                        )
                    }
                };
                if m >= 4 {
                    // Alias the root's volume table so the 127 store rewrites the current slot
                    // to 127; the clamp then reads the word at volume[127].
                    let cursor = seed % 4;
                    let volume = ROOT.wrapping_add(MGR_CUR).wrapping_sub(4 * cursor);
                    put32(c, ROOT + MGR_CUR, cursor);
                    put32(c, ROOT + MGR_SUB + SUB_38, volume);
                    let chosen = match m {
                        4 => 0x8000_0000 | (seed.wrapping_mul(0x101)),
                        5 => (seed.wrapping_mul(17)) % 127,
                        6 => 127,
                        _ => 128 + (seed % 500),
                    };
                    put32(c, volume.wrapping_add(127 * 4), chosen);
                }
                put32(c, RIDER + RIDER_HUMAN, human);
                put32(c, RIDER + RIDER_LOCAL, local);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(RIDER);
                adopt_vbases(c, seed);
                hold_live::<Rider>(c, RIDER);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }
}
