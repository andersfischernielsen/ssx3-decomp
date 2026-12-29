//! `soundsys_21` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-21`):
//! `Audio_OnDelayedSoundPitched`, `SSXAudioSystem_v02` (the trick-power level),
//! `SSXAudioSystem_StartBoardBaseLoop`, `SSXAudioSystem_CalcSurfaceLoopRemoteGroup2`,
//! `SSXAudioSystem_CalcEdgeLoopGroup2` and `SSXAudioSystem_ClearRiderAirFlags`.
//!
//! The audio system is a typed object (`ssx3_game_base::audio::SsxAudio`): its named fields (the
//! bank and patch tables, the trick-power, carve-edging and air-flag arrays) are read and
//! written through `read_audio`/`with_audio`, and the play options' and bank manager's named
//! words the push block reaches through the manager pointer by offset
//! (`soundsys_20::mgr_word`/`opts_word`); the vptrs, the virtual-base pointers, the play
//! options' default template, the heap tables and the queue records stay guest. Guest calls
//! (same-unit calls included) stay `gcall`/`call_ptr` by address so the call logs match the old
//! bodies; the 64-bit argument/return lanes the old bodies forward are kept in full with
//! `call_words`.
//!
//! Floats: `SSXAudioSystem_v02` and `SSXAudioSystem_CalcEdgeLoopGroup2` keep the PS2 FPU
//! arithmetic order with [`FpuF32`]. `SSXAudioSystem_CalcEdgeLoopGroup2` copies the 40-byte
//! bend curve from `.rodata` (`0x482d08`) into its old `0x90`-byte scratch frame and lends it
//! to `Audio_EvalCurve5`; the frame's scratch layout matches the old one.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (apart from
//! the curve-copy scratch frame), event checks inside the fixed loops, and stale argument
//! registers left for callees that do not read them. Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::board_loops::LoopOutput;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::soundsys_20::{mgr_word, opts_word, set_mgr_dword, set_mgr_word};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::race::{read_air_predictor, read_rider};
use ssx3_game_base::scratch;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
const SSX_AUDIO_SYSTEM_FIND_RIDER: u32 = 0x0028_5d98;
const SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const SSX_AUDIO_SYSTEM_GET_RIDER_LISTENER_INDEX: u32 = 0x0028_8a20;
const SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const AUDIO_EVAL_CURVE5: u32 = 0x0029_0b58;
const SSX_AUDIO_SYSTEM_GET_BOARD_BANK: u32 = 0x0029_17b8;
const SSX_AUDIO_SYSTEM_CALC_SURFACE_LOOP_GROUP2: u32 = 0x0029_3948;
const SND_PLAY_PARAMS_SET_RADIUS_VANISH: u32 = 0x002a_9988;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The global bank-system pointer at `gp + 0x574` (its `+0` is the monitor object, `+4`
/// the push-bank array, `+8` the push-sample array).
const GP_BANK_SYS: u32 = 0x574;

/// The audio system object: the bank monitor pointer (`+0`, `cBankSys`'s virtual base), the
/// push-bank and push-sample array pointers (`+4`, `+8`), and the sound-root object pointer
/// (`+0x118`, `cMusicSys`'s virtual base); the virtual-base words are typed ([`audio_vbase`]).
#[cfg(test)]
const SYS_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const SYS_PUSH_SAMPLE: u32 = 0x8;
#[cfg(test)]
const SYS_SND_ROOT: u32 = 0x118;

/// `BankMonitor` / `cSndPlayOpts` layout (the queue starts at `monitor + 0x1d8`).
const MON_QUEUE: u32 = 0x1d8;
const MON_TEMPLATE: u32 = 0x1dc;
const MON_COUNT: u32 = 0x1f4;
const MON_RECORDS_1F8: u32 = 0x1f8;
const MON_HANDLES: u32 = 0x1fc;
const MON_GAINS: u32 = 0x214;
const MON_TABLE_238: u32 = 0x238;
const MON_TABLE_23C: u32 = 0x23c;
const MON_TABLE_254: u32 = 0x254;
const MON_TABLE_258: u32 = 0x258;
const MON_TABLE_25C: u32 = 0x25c;

/// Queue-relative table pointers (`queue = monitor + 0x1d8`).
const Q_RECORDS: u32 = 0x20;
const Q_TABLE_34: u32 = 0x34;
const Q_TABLE_38: u32 = 0x38;
const Q_TABLE_3C: u32 = 0x3c;
const Q_TABLE_60: u32 = 0x60;
const Q_TABLE_64: u32 = 0x64;
const Q_TABLE_68: u32 = 0x68;
const Q_TABLE_6C: u32 = 0x6c;
const Q_TABLE_70: u32 = 0x70;
const Q_TABLE_74: u32 = 0x74;
const Q_TABLE_78: u32 = 0x78;
const Q_TABLE_7C: u32 = 0x7c;
const Q_TABLE_80: u32 = 0x80;
const Q_TABLE_84: u32 = 0x84;
const Q_COUNT: u32 = 0x1c;

/// `Audio_OnDelayedSoundPitched` request fields (the event pointer in `a0` is unused).
const REQ_PTR: u32 = 0x18;
const REQ_BANK: u32 = 0x1c;
const REQ_SAMPLE: u32 = 0x20;
const REQ_VOLUME: u32 = 0x24;
const REQ_PITCH: u32 = 0x28;

/// `Rider` offsets left raw: the sound position (its address is stored, never read here) and the
/// `cBeing` primary vptr (`0x6c0`, not a named field).
const RIDER_SOUND_POS: u32 = 0x110;
const RIDER_CONTROLLER: u32 = 0x6c0;
const CONTROLLER_AI_INDEX_SLOT: u32 = 0x38;

/// `SSXAudioSystem` fields: trick power per listener slot, edge-loop levels and the six
/// rider air flags cleared by `ClearRiderAirFlags`.
const SYS_TRICK_POWER: u32 = 0x6074;
const EDGE_LEVELS: u32 = 0x5990;
const AIR_FLAG_COUNT: u32 = 6;

/// The audio mode byte at `0x535c11` (2: the multiplayer game path).
const AUDIO_MODE: u32 = 0x0053_5c11;

/// The 8-byte callback key in `.data` copied into the root monitor's queue.
const CALLBACK_KEY: u32 = 0x004a_3688;
/// The 40-byte bend curve (five keys, five values) at `0x482d08`.
const EDGE_CURVE: u32 = 0x0048_2d08;
/// `gp - 0x45ac` (edge-level dead zone) and `gp - 0x45a8` (speed volume threshold).
const EDGE_DEADZONE_GP: u32 = 0x45ac;
const EDGE_SPEED_GP: u32 = 0x45a8;

const F_4096: FpuF32 = FpuF32(0x4580_0000);
const F_TEN: FpuF32 = FpuF32(0x4120_0000);
const F_HALF: FpuF32 = FpuF32(0x3f00_0000);
const F_EIGHTH: FpuF32 = FpuF32(0x3e00_0000);
const F_3_0: FpuF32 = FpuF32(0x4040_0000);
const F_0_25: FpuF32 = FpuF32(0x3e80_0000);
const F_0_5: FpuF32 = FpuF32(0x3f00_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp32(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Call `target` with the eight argument registers prepared directly as 64-bit words
/// (`a0..a3`, `t0..t3`) and return its whole 64-bit `v0`; unspecified lanes are zero.
fn call_words(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
        c.g[reg][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `mCurTrickPower[index]` as float bits: the guest word at the same address past the array.
fn trick_power_bits(c: &mut Cpu, this: u32, index: u32) -> u32 {
    read_audio(c, this, |a| {
        a.cur_trick_power.get(index as usize).map(|v| v.to_bits())
    })
    .unwrap_or_else(|| {
        rd32(
            c,
            this.wrapping_add(index.wrapping_shl(2))
                .wrapping_add(SYS_TRICK_POWER),
        )
    })
}

/// `mLastCarveEdging[index]` as float bits: the guest word at the same address past the array.
fn carve_edging_bits(c: &mut Cpu, this: u32, index: u32) -> u32 {
    read_audio(c, this, |a| {
        a.last_carve_edging.get(index as usize).map(|v| v.to_bits())
    })
    .unwrap_or_else(|| {
        rd32(
            c,
            this.wrapping_add(EDGE_LEVELS)
                .wrapping_add(index.wrapping_shl(2)),
        )
    })
}

/// `mLastCarveEdging[index] = bits`: the guest word past the array.
fn set_carve_edging_bits(c: &mut Cpu, this: u32, index: u32, bits: u32) {
    let stored = with_audio(c, this, |a| {
        match a.last_carve_edging.get_mut(index as usize) {
            Some(v) => {
                *v = f32::from_bits(bits);
                true
            }
            None => false,
        }
    });
    if !stored {
        wr32(
            c,
            this.wrapping_add(EDGE_LEVELS)
                .wrapping_add(index.wrapping_shl(2)),
            bits,
        );
    }
}

/// One unaligned doubleword copy (`ldl`/`ldr` then `sdl`/`sdr`).
fn copy_dword(c: &mut Cpu, reg: usize, src: u32, dst: u32) {
    c.ldl(reg, src.wrapping_add(7));
    c.ldr(reg, src);
    c.sdl(reg, dst.wrapping_add(7));
    c.sdr(reg, dst);
}

/// `table[count] = value` with a fresh count/pointer read (and the 16-byte `0x70` table's
/// extra word offset), as each old store does.
fn queue_store(
    c: &mut Cpu,
    monitor: u32,
    queue: u32,
    table: u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = mgr_word(c, monitor, MON_COUNT);
    let ptr = opts_word(c, queue, table);
    let at = count
        .wrapping_shl(shift)
        .wrapping_add(ptr)
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The shared push-entry prologue of `Audio_OnDelayedSoundPitched` and
/// `SSXAudioSystem_StartBoardBaseLoop`: bump the monitor count, copy the 24-byte template
/// into the new record, clear its side tables, `memset` its key slot and fill the option
/// words (`0x60`..`0x7c`).
fn push_common_entry(c: &mut Cpu, monitor: u32) -> R<()> {
    let queue = monitor.wrapping_add(MON_QUEUE);
    let bumped = mgr_word(c, monitor, MON_COUNT).wrapping_add(1);
    set_mgr_word(c, monitor, MON_COUNT, bumped);
    let count = mgr_word(c, monitor, MON_COUNT);
    let records = opts_word(c, queue, Q_RECORDS);
    let dest = records.wrapping_add(count.wrapping_mul(0x18));
    // Load the whole template before storing any of it (old ldl/ldr then sdl/sdr pairs).
    let q0 = Addr(monitor.wrapping_add(MON_TEMPLATE)).read_u64_unaligned(c);
    let q1 = Addr(monitor.wrapping_add(MON_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = Addr(monitor.wrapping_add(MON_TEMPLATE + 0x10)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, q0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dest.wrapping_add(0x10)).write_u64_unaligned(c, q2);
    // Inline handle array entry = 0.
    let count = mgr_word(c, monitor, MON_COUNT);
    set_mgr_word(
        c,
        monitor,
        count.wrapping_shl(2).wrapping_add(MON_HANDLES),
        0,
    );
    // Table 0x34 entry = 0.
    let count = mgr_word(c, monitor, MON_COUNT);
    let t34 = opts_word(c, queue, Q_TABLE_34);
    wr32(c, t34.wrapping_add(count.wrapping_shl(2)), 0);
    // Table 0x38 entry = sign-extended first byte of the new record.
    let count_a = mgr_word(c, monitor, MON_COUNT);
    let count_b = mgr_word(c, monitor, MON_COUNT);
    let records_38 = opts_word(c, queue, Q_RECORDS);
    let idx4 = count_a.wrapping_shl(2);
    let rec_off = count_b.wrapping_mul(0x18);
    let t38 = opts_word(c, queue, Q_TABLE_38);
    let first = c.lb(records_38.wrapping_add(rec_off)) as u32;
    wr32(c, t38.wrapping_add(idx4), first);
    // Table 0x3c entry = 0.
    let count = mgr_word(c, monitor, MON_COUNT);
    let t3c = opts_word(c, queue, Q_TABLE_3C);
    wr32(c, t3c.wrapping_add(count.wrapping_shl(2)), 0);
    // memset(monitor + 0x218 + 8 * count, 0, 8): the slot is a play-option callback (a named
    // field), lent to the memset.
    let count = mgr_word(c, monitor, MON_COUNT);
    let slot = queue.wrapping_add(count.wrapping_shl(3)).wrapping_add(0x40);
    c.lend_at(&[slot], |c| ssx3_game_libc::mem::call_memset(c, slot, 0, 8))?;
    for off in [Q_TABLE_60, Q_TABLE_64, Q_TABLE_68, Q_TABLE_6C] {
        queue_store(c, monitor, queue, off, 2, 0, 0);
    }
    queue_store(c, monitor, queue, Q_TABLE_70, 4, 4, 0);
    queue_store(c, monitor, queue, Q_TABLE_70, 4, 0, 0x64);
    queue_store(c, monitor, queue, Q_TABLE_70, 4, 8, 0x5a);
    queue_store(c, monitor, queue, Q_TABLE_70, 4, 0xc, 0x32);
    queue_store(c, monitor, queue, Q_TABLE_74, 2, 0, 0);
    queue_store(c, monitor, queue, Q_TABLE_80, 2, 0, 0);
    queue_store(c, monitor, queue, Q_TABLE_84, 2, 0, 0);
    queue_store(c, monitor, queue, Q_TABLE_78, 2, 0, 0x7f);
    queue_store(c, monitor, queue, Q_TABLE_7C, 2, 0, 1);
    Ok(())
}

/// The clamped-volume tail (`b_290630`/`b_291adc`): reload the volume word at
/// `table38[queue_count]`; below 127 return its unsigned low byte, otherwise 127.
fn clamp_tail(c: &mut Cpu, queue: u32, table38: u32) -> u32 {
    let qc = opts_word(c, queue, Q_COUNT);
    let at = table38.wrapping_add(qc.wrapping_shl(2));
    let value = c.lw(at);
    if (value as i64) < 127 {
        let qc2 = opts_word(c, queue, Q_COUNT);
        let at2 = table38.wrapping_add(qc2.wrapping_shl(2));
        c.lbu(at2) as u32
    } else {
        0x7f
    }
}

/// The monitor's record-byte clamp: compute the new record address and the clamped
/// volume byte (negative -> 0, 0..126 -> low byte, >=127 -> 127), with the old fresh
/// count/pointer reads.
fn clamp_record(c: &mut Cpu, monitor: u32, queue: u32) -> (u32, u32) {
    let count_a = mgr_word(c, monitor, MON_COUNT);
    let qc = opts_word(c, queue, Q_COUNT);
    let table38 = opts_word(c, queue, Q_TABLE_38);
    let rec_off = count_a.wrapping_mul(0x18);
    let records = opts_word(c, queue, Q_RECORDS);
    let at = table38.wrapping_add(qc.wrapping_shl(2));
    let value = c.lw(at);
    let record = rec_off.wrapping_add(records);
    let byte = if (value as i64) < 127 {
        let qc2 = opts_word(c, queue, Q_COUNT);
        let at2 = table38.wrapping_add(qc2.wrapping_shl(2));
        let value2 = c.lw(at2);
        if (value2 as i64) < 0 {
            0
        } else {
            clamp_tail(c, queue, table38)
        }
    } else {
        clamp_tail(c, queue, table38)
    };
    (record, byte)
}

/// A word of the request at `req`: a timer record (`monitor_instance[i]`) of the audio system,
/// handed to its callback by address.
fn timer_word(c: &mut Cpu, req: u32, offset: u32) -> u32 {
    let at = req.wrapping_add(offset);
    c.peek_at(&[at], |c| rd32(c, at))
}

// --- Audio_OnDelayedSoundPitched. --------------------------------------------------------------

/// `bool Audio_OnDelayedSoundPitched(void* ev, Request* req)` (0x290358): claim the next
/// bank-monitor voice slot through the global bank system (`gp+0x574`), copy the play-option
/// template, fill the option tables from the request (bank at `+0x1c`, sample at `+0x20`,
/// gain at `+0x18`, volume at `+0x24` clamped to 0..0x7f, pitch at `+0x28`), set the root
/// monitor record byte and play the pushed sound. Returns 1.
pub fn audio_on_delayed_sound_pitched(c: &mut Cpu, req64: u64) -> R<u32> {
    let req = req64 as u32;
    let gp = gp32(c);
    let bank_sys = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let monitor = audio_vbase(c, bank_sys, SsxAudio::BANK_SYS_VBASE);
    let req_bank = timer_word(c, req, REQ_BANK);
    let req_sample = timer_word(c, req, REQ_SAMPLE);
    push_common_entry(c, monitor)?;
    // pushBank[count] and pushSample[count] through the captured bank system.
    let monitor_b = audio_vbase(c, bank_sys, SsxAudio::BANK_SYS_VBASE);
    let push_bank = read_audio(c, bank_sys, |a| a.bank_sys_bank);
    let count = mgr_word(c, monitor_b, MON_COUNT);
    wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), req_bank);
    let monitor_s = audio_vbase(c, bank_sys, SsxAudio::BANK_SYS_VBASE);
    let push_sample = read_audio(c, bank_sys, |a| a.bank_sys_patch);
    let count = mgr_word(c, monitor_s, MON_COUNT);
    wr32(
        c,
        push_sample.wrapping_add(count.wrapping_shl(2)),
        req_sample,
    );
    // gains[count] = req->+0x18 through the fresh global pointer.
    let gp = gp32(c);
    let bank_sys_gain = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let gain_value = timer_word(c, req, REQ_PTR);
    let monitor_g = audio_vbase(c, bank_sys_gain, SsxAudio::BANK_SYS_VBASE);
    let count = mgr_word(c, monitor_g, MON_COUNT);
    let gains = mgr_word(c, monitor_g, MON_GAINS);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain_value);
    // table38[count] = req->+0x24 (the raw volume word), then clamp it into the record byte.
    let gp = gp32(c);
    let bank_sys_vol = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let req_vol = timer_word(c, req, REQ_VOLUME);
    let monitor_v = audio_vbase(c, bank_sys_vol, SsxAudio::BANK_SYS_VBASE);
    let count = mgr_word(c, monitor_v, MON_COUNT);
    let queue_v = monitor_v.wrapping_add(MON_QUEUE);
    let t38 = opts_word(c, queue_v, Q_TABLE_38);
    wr32(c, t38.wrapping_add(count.wrapping_shl(2)), req_vol);
    let (record, byte) = clamp_record(c, monitor_v, queue_v);
    c.sb(record, byte as u64);
    // table 0x1f8[count] halfword at +0xc = req->+0x28 (pitch), then play.
    let gp = gp32(c);
    let bank_sys_play = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let pitch = c.peek_at(&[req.wrapping_add(REQ_PITCH)], |c| {
        c.lhu(req.wrapping_add(REQ_PITCH))
    });
    let monitor_p = audio_vbase(c, bank_sys_play, SsxAudio::BANK_SYS_VBASE);
    let count = mgr_word(c, monitor_p, MON_COUNT);
    let records_1f8 = mgr_word(c, monitor_p, MON_RECORDS_1F8);
    let pitch_at = records_1f8
        .wrapping_add(count.wrapping_mul(0x18))
        .wrapping_add(0xc);
    c.sh(pitch_at, pitch);
    crate::soundsys_15::call_audio_play_pushed_sound(c, bank_sys_play)?;
    Ok(1)
}

// --- SSXAudioSystem_v02 (trick-power level). ---------------------------------------------------

/// `int SSXAudioSystem_v02(SSXAudioSystem* self, int which)` (0x290fd0): the trick-power
/// sound level of the selected rider (0..3). The rider's main state must be 1 and the
/// air-predictor state must be 1 or 3; the remaining air time (predictor `+0x98` minus
/// `+0xa0`) must be at most 3.0 and the trick power positive; then level 0 below 0.25,
/// 1 below 0.5, else 2 (3 otherwise). Whole-register state compares are 64-bit.
pub fn ssx_audio_system_v02(c: &mut Cpu, this64: u64, index64: u64) -> R<u32> {
    let this = this64 as u32;
    let index = index64 as u32;
    // FindRider gets this and the whole 64-bit which value; its answer is a whole pointer.
    let rider64 = call_words(c, SSX_AUDIO_SYSTEM_FIND_RIDER, &[this64, index64])?;
    let state = call_words(c, RIDER_GET_MAIN_STATE, &[rider64])?;
    if state != 1 {
        return Ok(3);
    }
    let rider = rider64 as u32;
    let air = read_rider(c, rider, |x| x.air_predictor);
    let air_state = read_air_predictor(c, air, |a| sx(a.sim_state as u32));
    let power = FpuF32(trick_power_bits(c, this, index));
    let active = air_state == state || air_state == 3;
    if !active {
        return Ok(3);
    }
    let (air_time, air_height) = read_air_predictor(c, air, |a| {
        (
            FpuF32::from_f32(a.total_air_time),
            FpuF32::from_f32(a.cur_air_time),
        )
    });
    let left = air_time - air_height;
    if !left.le(F_3_0) {
        return Ok(3);
    }
    if !FpuF32::ZERO.lt(power) {
        return Ok(3);
    }
    if power.lt(F_0_25) {
        return Ok(0);
    }
    if power.lt(F_0_5) {
        return Ok(1);
    }
    Ok(2)
}

// --- SSXAudioSystem_StartBoardBaseLoop. --------------------------------------------------------

/// `void SSXAudioSystem_StartBoardBaseLoop(SSXAudioSystem* self, Rider* rider)` (0x2917d0):
/// for a human local rider, query the BE interface (and the replay mode when the mode byte
/// is 2), push the base board loop (bank from `GetBoardBank(this, 0)`, sample 0) into the
/// bank monitor's play queue, set the root monitor's record byte, attach the channel-6 gain,
/// the rider's sound position, the callback key at `0x4a3688`, the listener index, radius
/// 100 / vanish -1 and (when replaying) the replay flag and rider view, then play it.
pub fn ssx_audio_system_start_board_base_loop(c: &mut Cpu, this64: u64, rider64: u64) -> R<()> {
    let this = this64 as u32;
    let rider = rider64 as u32;
    let local_ok = read_rider(c, rider, |x| x.is_human != 0 && x.is_local != 0);
    if !local_ok {
        return Ok(());
    }
    let instance = call_words(c, BELIBRARY_GET_INSTANCE, &[this64, rider64])?;
    call_words(c, BELIBRARY_GET_INTERFACE, &[instance, 0])?;
    let mut replay_flag: u32 = 0;
    if c.lb(AUDIO_MODE) == 2 {
        let replay = call_words(c, SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING, &[this64])?;
        replay_flag = (replay < 1) as u32;
    }
    let bank = call_words(c, SSX_AUDIO_SYSTEM_GET_BOARD_BANK, &[this64, 0])? as u32;
    let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    push_common_entry(c, monitor)?;
    // pushBank[count] = bank; pushSample[count] = 0.
    let monitor_b = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let push_bank = read_audio(c, this, |a| a.bank_sys_bank);
    let count = mgr_word(c, monitor_b, MON_COUNT);
    wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), bank);
    let monitor_s = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let push_sample = read_audio(c, this, |a| a.bank_sys_patch);
    let count = mgr_word(c, monitor_s, MON_COUNT);
    wr32(c, push_sample.wrapping_add(count.wrapping_shl(2)), 0);

    // Root monitor: clear its volume table entry, then write the clamped byte into its record.
    let root_obj = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let root_mon = vbase(c, root_obj);
    let root_count = mgr_word(c, root_mon, MON_COUNT);
    let root_queue = root_mon.wrapping_add(MON_QUEUE);
    let root_t38 = opts_word(c, root_queue, Q_TABLE_38);
    wr32(c, root_t38.wrapping_add(root_count.wrapping_shl(2)), 0);
    let (record, byte) = clamp_record(c, root_mon, root_queue);
    c.sb(record, byte as u64);

    // Channel gain at channel 6, stored in the root monitor captured before the call.
    let root_before_gain = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let gain = call_words(c, SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR, &[this64, 6, 0])?;
    let mon_gain = vbase(c, root_before_gain);
    let count_gain = mgr_word(c, mon_gain, MON_COUNT);
    let gains = mgr_word(c, mon_gain, MON_GAINS);
    wr32(
        c,
        gains.wrapping_add(count_gain.wrapping_shl(2)),
        gain as u32,
    );

    // Source pointer = rider + 0x110.
    let root_src = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let mon_src = vbase(c, root_src);
    let count_src = mgr_word(c, mon_src, MON_COUNT);
    set_mgr_word(
        c,
        mon_src,
        count_src.wrapping_shl(2).wrapping_add(MON_HANDLES),
        rider.wrapping_add(RIDER_SOUND_POS),
    );

    // Callback key (8-byte unaligned copy from 0x4a3688) into root queue slot 0x40 + 8*count.
    let root_key = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let mon_key = vbase(c, root_key);
    let key = Addr(CALLBACK_KEY).read_u64_unaligned(c);
    let count_key = mgr_word(c, mon_key, MON_COUNT);
    // The key lands in the play options' callback of the new slot.
    set_mgr_dword(
        c,
        mon_key,
        MON_QUEUE
            .wrapping_add(count_key.wrapping_shl(3))
            .wrapping_add(0x40),
        key,
    );

    // Object pointer = rider.
    let root_obj2 = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let mon_obj = vbase(c, root_obj2);
    let count_obj = mgr_word(c, mon_obj, MON_COUNT);
    let table_obj = mgr_word(c, mon_obj, MON_TABLE_238);
    wr32(c, table_obj.wrapping_add(count_obj.wrapping_shl(2)), rider);

    // Listener index, stored in the root monitor captured before the call; radius 100,
    // vanish -1 are in f12/f13 for the radius call.
    let root_before_listener = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let listener = call_words(
        c,
        SSX_AUDIO_SYSTEM_GET_RIDER_LISTENER_INDEX,
        &[this64, rider64],
    )?;
    let mon_listener = vbase(c, root_before_listener);
    c.f[12] = 0x42c8_0000;
    let count_listener = mgr_word(c, mon_listener, MON_COUNT);
    let table_listener = mgr_word(c, mon_listener, MON_TABLE_23C);
    let listener_at = table_listener.wrapping_add(count_listener.wrapping_shl(2));
    c.f[13] = 0xbf80_0000;
    wr32(c, listener_at, listener as u32);

    // SndPlayParams_SetRadiusVanish(&root_monitor->queue, 100.0f, -1.0f).
    let root_radius = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let mon_radius = vbase(c, root_radius);
    let queue_radius = mon_radius.wrapping_add(MON_QUEUE);
    call_words(c, SND_PLAY_PARAMS_SET_RADIUS_VANISH, &[sx(queue_radius)])?;

    // Table 0x254[count] = 0; when replaying, table 0x258[count] = 1 and 0x25c[count] = view.
    let root_254 = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let mon_254 = vbase(c, root_254);
    let count_254 = mgr_word(c, mon_254, MON_COUNT);
    let table_254 = mgr_word(c, mon_254, MON_TABLE_254);
    wr32(c, table_254.wrapping_add(count_254.wrapping_shl(2)), 0);
    if replay_flag != 0 {
        let root_flag = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
        let mon_flag = vbase(c, root_flag);
        let count_flag = mgr_word(c, mon_flag, MON_COUNT);
        let table_flag = mgr_word(c, mon_flag, MON_TABLE_258);
        wr32(c, table_flag.wrapping_add(count_flag.wrapping_shl(2)), 1);
        let root_view = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
        let view = read_rider(c, rider, |x| x.view_index) as u32;
        let mon_view = vbase(c, root_view);
        let count_view = mgr_word(c, mon_view, MON_COUNT);
        let table_view = mgr_word(c, mon_view, MON_TABLE_25C);
        wr32(c, table_view.wrapping_add(count_view.wrapping_shl(2)), view);
    }
    call_words(c, AUDIO_PLAY_PUSHED_SOUND, &[this64])?;
    Ok(())
}

// --- SSXAudioSystem_CalcSurfaceLoopRemoteGroup2. -----------------------------------------------

/// `void SSXAudioSystem_CalcSurfaceLoopRemoteGroup2(...)` (0x293b90): a forwarding wrapper
/// around `SSXAudioSystem_CalcSurfaceLoopGroup2` (0x293948) preserving all eight argument
/// registers and the callee's answer.
pub fn ssx_audio_calc_surface_loop_remote_group2(c: &mut Cpu, regs: [u64; 8]) -> R<()> {
    let _ = call_words(c, SSX_AUDIO_SYSTEM_CALC_SURFACE_LOOP_GROUP2, &regs)?;
    Ok(())
}

// --- SSXAudioSystem_CalcEdgeLoopGroup2. --------------------------------------------------------

/// `void SSXAudioSystem_CalcEdgeLoopGroup2(SSXAudio* self, Rider* rider, int* volume,
/// int* pitch)` (0x293fc8): smooth the carve edging level of the rider's AI index (fast
/// rise at half, slow fall at an eighth, dead zone from `gp - 0x45ac`), store it, evaluate
/// `Audio_EvalCurve5` over the copied bend curve with the rider's `+0x758` value in f12,
/// store the pitch and, below the speed threshold `gp - 0x45a8`, scale the volume by
/// `speed * 10`.
pub fn ssx_audio_system_calc_edge_loop_group2(
    c: &mut Cpu,
    this64: u64,
    rider64: u64,
    volume64: u64,
    pitch64: u64,
) -> R<()> {
    let mut out = LoopOutput::Guest {
        volume: volume64,
        pitch: pitch64,
    };
    edge_loop_group2(c, this64 as u32, rider64 as u32, &mut out)
}

/// The curve lent to `Audio_EvalCurve5` (0x28 bytes).
const EDGE_CURVE_BYTES: u32 = 0x30;

/// The body of [`ssx_audio_system_calc_edge_loop_group2`] over either kind of output.
pub(crate) fn edge_loop_group2(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    out: &mut LoopOutput<'_>,
) -> R<()> {
    let base = rider.wrapping_add(RIDER_CONTROLLER);
    let (speed, f754, f750) = read_rider(c, rider, |x| {
        (
            FpuF32::from_f32(x.audio_pressure),
            FpuF32::from_f32(x.audio_edging),
            FpuF32::from_f32(x.audio_braking),
        )
    });
    let vt = rd32(c, base);
    let delta = c.lh(vt.wrapping_add(CONTROLLER_AI_INDEX_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(CONTROLLER_AI_INDEX_SLOT + 4));
    let level_sum = f754 + f750;
    let adj = base.wrapping_add(delta);
    let [volume64, pitch64] = out.pointers();
    let index64 = call_words(c, target, &[sx(adj), sx(base), volume64, pitch64])?;
    let index = index64 as u32;
    let gp = gp32(c);
    let threshold = FpuF32(c.bus.read32(gp.wrapping_sub(EDGE_DEADZONE_GP)));
    let prev = FpuF32(carve_edging_bits(c, this, index));
    let diff = prev - level_sum;
    let abs_diff = diff.abs();
    let mut level = level_sum;
    if threshold.lt(abs_diff) {
        if level.lt(prev) {
            level = prev - diff * F_HALF;
        } else if prev.lt(level) {
            level = prev + (level - prev) * F_EIGHTH;
        }
    }
    set_carve_edging_bits(c, this, index, level.0);
    c.f[12] = speed.0;
    out.set_volume(c, 0x7f);
    scratch::lend(c, EDGE_CURVE_BYTES, |c, frame| -> R<()> {
        // The old unaligned ldl/ldr then sdl/sdr copies of the 40-byte curve table.
        for i in 0..5u32 {
            let off = i.wrapping_mul(8);
            copy_dword(
                c,
                2 + (i % 3) as usize,
                EDGE_CURVE.wrapping_add(off),
                frame.wrapping_add(off),
            );
        }
        call_words(c, AUDIO_EVAL_CURVE5, &[sx(frame)])?;
        Ok(())
    })?;
    let curve = FpuF32(c.f[0]);
    let gp = gp32(c);
    let speed_threshold = FpuF32(c.bus.read32(gp.wrapping_sub(EDGE_SPEED_GP)));
    let scaled = curve * F_4096;
    out.set_pitch(c, scaled.to_i32() as u32);
    let speed_low = read_rider(c, rider, |x| FpuF32::from_f32(x.audio_speed));
    if speed_low.lt(speed_threshold) {
        let vol_bits = out.volume(c);
        let vol_f = FpuF32::from_i32(vol_bits as i32);
        let result = (vol_f * speed_low) * F_TEN;
        out.set_volume(c, result.to_i32() as u32);
    }
    Ok(())
}

// --- SSXAudioSystem_ClearRiderAirFlags. --------------------------------------------------------

/// `void SSXAudioSystem_ClearRiderAirFlags(SSXAudioSystem* self)` (0x2948a0): clear the six
/// rider air flags at `self + 0x59e8 .. +0x59fc` from the top down.
pub fn ssx_audio_clear_rider_air_flags(c: &mut Cpu, this64: u64) {
    let this = this64 as u32;
    with_audio(c, this, |a| a.need_lift = [0; AIR_FLAG_COUNT as usize]);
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

fn a_audio_on_delayed_sound_pitched(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = audio_on_delayed_sound_pitched(c, arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_ssx_audio_system_v02(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_v02(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_ssx_audio_system_start_board_base_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_start_board_base_loop(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_calc_surface_loop_remote_group2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let regs = [
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    ];
    let r = ssx_audio_calc_surface_loop_remote_group2(c, regs);
    done_void(c, ra, r);
}

fn a_ssx_audio_system_calc_edge_loop_group2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_calc_edge_loop_group2(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_void(c, ra, r);
}

fn a_ssx_audio_clear_rider_air_flags(c: &mut Cpu) {
    ssx_audio_clear_rider_air_flags(c, arg64(c, 0));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_ClearRiderAirFlags called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_clear_rider_air_flags(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002948a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_clear_rider_air_flags)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        ssx_audio_clear_rider_air_flags(c, ssx3_ee_rt::cpu::sx(x0));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StartBoardBaseLoop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_start_board_base_loop(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002917d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_start_board_base_loop)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let r = ssx_audio_system_start_board_base_loop(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_0358,
        a_audio_on_delayed_sound_pitched,
        "Audio_OnDelayedSoundPitched",
    ),
    (0x0029_0fd0, a_ssx_audio_system_v02, "SSXAudioSystem_v02"),
    (
        0x0029_17d0,
        a_ssx_audio_system_start_board_base_loop,
        "SSXAudioSystem_StartBoardBaseLoop",
    ),
    (
        0x0029_3b90,
        a_ssx_audio_calc_surface_loop_remote_group2,
        "SSXAudioSystem_CalcSurfaceLoopRemoteGroup2",
    ),
    (
        0x0029_3fc8,
        a_ssx_audio_system_calc_edge_loop_group2,
        "SSXAudioSystem_CalcEdgeLoopGroup2",
    ),
    (
        0x0029_48a0,
        a_ssx_audio_clear_rider_air_flags,
        "SSXAudioSystem_ClearRiderAirFlags",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const AIR_98: u32 = 0x98;
    const AIR_A0: u32 = 0xa0;
    const AIR_STATE: u32 = 0xac;
    use super::*;

    const RIDER_F_750: u32 = 0x750;
    const RIDER_F_754: u32 = 0x754;
    const RIDER_F_758: u32 = 0x758;
    const RIDER_F_75C: u32 = 0x75c;
    const RIDER_AIR: u32 = 0x788;
    const RIDER_VIEW: u32 = 0x870;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_21`).
    const GATE: u32 = DATA + 0x2420;
    const MAGIC: u32 = 0x5e20_0033;

    // Result, fake configuration and journal words: DATA + 0x10000 .. +0x10200.
    const RES: u32 = DATA + 0x3f000;
    const CFG: u32 = DATA + 0x10000;
    const CFG_FIND: u32 = CFG;
    const CFG_STATE: u32 = CFG + 0x08;
    const CFG_AI: u32 = CFG + 0x10;
    const CFG_EVAL: u32 = CFG + 0x18;
    const CFG_EVAL_CTR: u32 = CFG + 0x1c;
    const CFG_EVAL_COPY: u32 = CFG + 0x40;
    const CFG_IFACE: u32 = CFG + 0x80;
    const CFG_GAIN: u32 = CFG + 0x88;
    const CFG_LISTENER: u32 = CFG + 0x90;
    const CFG_REPLAY: u32 = CFG + 0x98;
    const CFG_BOARD_ALT_ROOT: u32 = CFG + 0xa0;
    const CFG_BOARD_ALT_MON: u32 = CFG + 0xa8;
    const CFG_BOARD_MUTATE: u32 = CFG + 0xb0;
    const JOURNAL: u32 = CFG + 0x100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated {
        ($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name));
                }
                $body
            }
        };
    }

    gated!(
        fake_0014dc80 s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read64(CFG_IFACE);
            answer(c, v)
        }
    );
    gated!(
        fake_0014dd58 s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            answer(c, 0)
        }
    );
    gated!(
        fake_00140b80 s01 OVERRIDE_00140B80 f_00140b80__generated |c| {
            let v = c.bus.read64(CFG_AI);
            answer(c, v)
        }
    );
    gated!(
        fake_0011fe98 s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let v = c.bus.read64(CFG_STATE);
            answer(c, v)
        }
    );
    gated!(
        fake_00285d98 s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read64(CFG_FIND);
            answer(c, v)
        }
    );
    gated!(
        fake_00287968 s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let this = c.g[A0][0] as u32;
            // The two virtual-base words may be typed (odd seeds of the board-loop test).
            let orig_root = vbase(c, this.wrapping_add(SYS_SND_ROOT));
            let mutate = c.bus.read32(CFG_BOARD_MUTATE);
            if mutate & 1 != 0 {
                let alt = c.bus.read32(CFG_BOARD_ALT_ROOT);
                crate::difftest::store32(c, this.wrapping_add(SYS_SND_ROOT), alt);
            }
            if mutate & 2 != 0 {
                let alt_mon = c.bus.read32(CFG_BOARD_ALT_MON);
                crate::difftest::store32(c, orig_root, alt_mon);
            }
            let v = c.bus.read64(CFG_GAIN);
            answer(c, v)
        }
    );
    gated!(
        fake_00288a20 s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let v = c.bus.read64(CFG_LISTENER);
            answer(c, v)
        }
    );
    gated!(
        fake_00288ae0 s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read64(CFG_REPLAY);
            answer(c, v)
        }
    );
    gated!(
        fake_002906b8 s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            answer(c, 0)
        }
    );
    gated!(
        fake_00290b58 s07 OVERRIDE_00290B58 f_00290b58__generated |c| {
            let n = c.bus.read32(CFG_EVAL_CTR);
            c.bus.write32(CFG_EVAL_CTR, n.wrapping_add(1));
            let a0 = c.g[A0][0] as u32;
            for i in 0..10u32 {
                let w = c.bus.read32(a0.wrapping_add(4 * i));
                c.bus.write32(CFG_EVAL_COPY.wrapping_add(4 * i), w);
            }
            c.f[0] = c.bus.read32(CFG_EVAL);
            answer(c, 0)
        }
    );
    gated!(
        fake_002917b8 s07 OVERRIDE_002917B8 f_002917b8__generated |c| {
            let surface = c.g[A1][0] as i64;
            let v: u64 = if 3 < surface { 1 } else { 0x10 };
            answer(c, v)
        }
    );
    gated!(
        fake_00293948 s07 OVERRIDE_00293948 f_00293948__generated |c| {
            for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.bus.write64(JOURNAL + 8 * i as u32, c.g[r][0]);
            }
            answer(c, 0x0123_4567_89ab_cdef)
        }
    );
    gated!(
        fake_002a9988 s08 OVERRIDE_002A9988 f_002a9988__generated |c| {
            answer(c, 0)
        }
    );
    gated!(
        fake_00416210 s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let ptr = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u32;
            let len = c.g[A2][0] as u32;
            for i in 0..len.min(0x40) {
                c.bus.write8(ptr.wrapping_add(i), val as u8);
            }
            answer(c, 0)
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0014_dc80, fake_0014dc80, prev_cell(fake_0014dc80));
            hook(0x0014_dd58, fake_0014dd58, prev_cell(fake_0014dd58));
            hook(0x0014_0b80, fake_00140b80, prev_cell(fake_00140b80));
            hook(0x0011_fe98, fake_0011fe98, prev_cell(fake_0011fe98));
            hook(0x0028_5d98, fake_00285d98, prev_cell(fake_00285d98));
            hook(0x0028_7968, fake_00287968, prev_cell(fake_00287968));
            hook(0x0028_8a20, fake_00288a20, prev_cell(fake_00288a20));
            hook(0x0028_8ae0, fake_00288ae0, prev_cell(fake_00288ae0));
            hook(0x0029_06b8, fake_002906b8, prev_cell(fake_002906b8));
            hook(0x0029_0b58, fake_00290b58, prev_cell(fake_00290b58));
            hook(0x0029_17b8, fake_002917b8, prev_cell(fake_002917b8));
            hook(0x0029_3948, fake_00293948, prev_cell(fake_00293948));
            hook(0x002a_9988, fake_002a9988, prev_cell(fake_002a9988));
            hook(0x0041_6210, fake_00416210, prev_cell(fake_00416210));
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, salt: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        arm(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        r
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    // --- Audio_OnDelayedSoundPitched (0x290358). ------------------------------------------------
    //
    // Branches: template copy; tables 0x34/0x38/0x3c/0x60..0x7c; memset slot; pushBank and
    // pushSample with count 0..3; gains entry; volume clamp negative (-> 0), 0..126 (-> low
    // byte), 127+ (-> 0x7f), including 0x80000000; pitch halfword at 0x1f8[count]+0xc;
    // play call. Unwinds: none (fixture returns normally).

    const D_REQ: u32 = DATA + 0x20000;
    const D_BANK_SYS: u32 = DATA + 0x20100;
    const D_MON: u32 = DATA + 0x20200;
    const D_RECORDS: u32 = DATA + 0x20800;
    const D_TABLES: u32 = DATA + 0x21000;
    const D_PUSH_BANK: u32 = DATA + 0x22000;
    const D_PUSH_SAMPLE: u32 = DATA + 0x22100;

    fn setup_delayed(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_0358, 0x0029_0358);
        fill(c, &mut r, D_REQ, 0x80 / 4);
        fill(c, &mut r, D_BANK_SYS, 0x40 / 4);
        fill(c, &mut r, D_MON, 0x400 / 4);
        fill(c, &mut r, D_RECORDS, 0x400 / 4);
        fill(c, &mut r, D_TABLES, 0x1000 / 4);
        fill(c, &mut r, D_PUSH_BANK, 0x100 / 4);
        fill(c, &mut r, D_PUSH_SAMPLE, 0x100 / 4);
        put32(c, D_BANK_SYS, D_MON);
        put32(c, D_BANK_SYS + SYS_PUSH_BANK, D_PUSH_BANK);
        put32(c, D_BANK_SYS + SYS_PUSH_SAMPLE, D_PUSH_SAMPLE);
        put32(c, GAME_GP + GP_BANK_SYS, D_BANK_SYS);
        let count = seed % 3;
        put32(c, D_MON + MON_COUNT, count);
        put32(c, D_MON + MON_QUEUE + Q_RECORDS, D_RECORDS);
        put32(c, D_MON + MON_GAINS, D_TABLES + 0x880);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_34, D_TABLES + 0x100);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_38, D_TABLES + 0x80);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_3C, D_TABLES + 0x180);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_60, D_TABLES + 0x200);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_64, D_TABLES + 0x280);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_68, D_TABLES + 0x300);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_6C, D_TABLES + 0x380);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_70, D_TABLES + 0x400);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_74, D_TABLES + 0x500);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_78, D_TABLES + 0x580);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_7C, D_TABLES + 0x600);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_80, D_TABLES + 0x680);
        put32(c, D_MON + MON_QUEUE + Q_TABLE_84, D_TABLES + 0x700);
        put32(c, D_REQ + REQ_PTR, r.next_u32());
        put32(c, D_REQ + REQ_BANK, r.next_u32());
        put32(c, D_REQ + REQ_SAMPLE, r.next_u32());
        let vol = match seed % 8 {
            0 => 0xffff_fffd,
            1 => 0,
            2 => 50,
            3 => 126,
            4 => 127,
            5 => 300,
            6 => 0x8000_0000,
            _ => r.next_u32(),
        };
        put32(c, D_REQ + REQ_VOLUME, vol);
        put32(
            c,
            D_REQ + REQ_PITCH,
            (r.next_u32() & 0xffff) | ((seed as u32 & 7) << 13),
        );
        // Odd seeds: the bank system's virtual-base word typed, its block wrong.
        if seed % 2 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, D_BANK_SYS);
        }
        c.g[A0][0] = sx(D_REQ);
        let req64 = if seed % 3 == 0 {
            (0x1u64 << 32) | D_REQ as u64
        } else {
            sx(D_REQ)
        };
        c.g[A1][0] = req64;
    }

    v0_pair!(new_delayed, a_audio_on_delayed_sound_pitched);

    #[test]
    fn audio_on_delayed_sound_pitched_boundary() {
        fakes::boundary(new_delayed, 120, &|c, seed| setup_delayed(c, seed));
    }

    // --- SSXAudioSystem_v02 (0x290fd0). ---------------------------------------------------------
    //
    // Branches: main state 0/2/3 (early 3), noncanonical high-word state 0x1_00000001 (full
    // 64-bit compare), state 1 with air state 1/3 (active) and 0/0xffffffff (inactive),
    // remaining air time <=3.0 / >3.0 / equal, trick power <=0 / <0.25 / 0.25..0.5 / >=0.5,
    // both listener slots, noncanonical 64-bit this/index/rider pointers.

    const V_THIS: u32 = DATA + 0x20000;
    const V_RIDER: u32 = DATA + 0x27000;
    const V_AIR: u32 = DATA + 0x28000;

    fn setup_v02(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_0fd0, 0x0029_0fd0);
        fill(c, &mut r, V_THIS, 0x6090 / 4);
        fill(c, &mut r, V_RIDER, 0x800 / 4);
        fill(c, &mut r, V_AIR, 0x100 / 4);
        put32(c, V_RIDER + RIDER_AIR, V_AIR);
        let index = (seed / 4) % 2;
        let power_bits = match (seed / 8) % 8 {
            0 => (-1.0f32).to_bits(),
            1 => 0.0f32.to_bits(),
            2 => 0.1f32.to_bits(),
            3 => 0.25f32.to_bits(),
            4 => 0.3f32.to_bits(),
            5 => 0.5f32.to_bits(),
            6 => 0.75f32.to_bits(),
            _ => r.edge_f32(),
        };
        put32(c, V_THIS + SYS_TRICK_POWER + 4 * index, power_bits);
        let case = seed % 8;
        let state: u64 = match case {
            0 => 2,
            1 => (1u64 << 32) | 1,
            2 => 0,
            _ => 1,
        };
        put64(c, CFG_STATE, state);
        let air_state: u32 = match case {
            3 => 0,
            4 => 3,
            _ => 1,
        };
        put32(c, V_AIR + AIR_STATE, air_state);
        let (air_time, air_h) = match case {
            4 => (5.0f32.to_bits(), 0.0f32.to_bits()),
            5 => (2.0f32.to_bits(), 0.0f32.to_bits()),
            6 => (3.0f32.to_bits(), 0.0f32.to_bits()),
            7 => (r.edge_f32(), r.edge_f32()),
            _ => (2.0f32.to_bits(), 0.0f32.to_bits()),
        };
        put32(c, V_AIR + AIR_98, air_time);
        put32(c, V_AIR + AIR_A0, air_h);
        let found64 = match seed % 5 {
            0 => (0x1u64 << 32) | V_RIDER as u64,
            1 => (0xdead_0000u64 << 32) | V_RIDER as u64,
            2 if state != 1 => 0,
            _ => sx(V_RIDER),
        };
        put64(c, CFG_FIND, found64);
        let this64 = match seed % 6 {
            0 => (0x2u64 << 32) | V_THIS as u64,
            1 => sx(V_THIS),
            2 => (0xffff_ffff_0000_0000u64) | V_THIS as u64,
            _ => sx(V_THIS),
        };
        let index64: u64 = match seed % 4 {
            0 => (0x1u64 << 32) | index as u64,
            1 => sx(index),
            2 => 0xffff_ffff_0000_0000u64 | index as u64,
            _ => index as u64,
        };
        c.g[A0][0] = this64;
        c.g[A1][0] = index64;
    }

    v0_pair!(new_v02, a_ssx_audio_system_v02);

    #[test]
    fn ssx_audio_system_v02_boundary() {
        fakes::boundary(new_v02, 320, &|c, seed| setup_v02(c, seed));
    }

    // --- SSXAudioSystem_CalcSurfaceLoopRemoteGroup2 (0x293b90). ---------------------------------
    //
    // Branch: one forwarding call with arbitrary 64-bit a0..a3/t0..t3 (journaled by the
    // gated callee) and the full 64-bit v0 answer passed through.

    fn setup_remote2(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_3b90, 0x0029_3b90);
        for i in 0..8usize {
            c.g[A0 + i][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        }
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    v0_pair!(new_remote2, a_ssx_audio_calc_surface_loop_remote_group2);

    #[test]
    fn ssx_audio_calc_surface_loop_remote_group2_boundary() {
        fakes::boundary(new_remote2, 80, &|c, seed| setup_remote2(c, seed));
    }

    // --- SSXAudioSystem_StartBoardBaseLoop (0x2917d0). ------------------------------------------
    //
    // Branches: human=0 (no calls), human=1 with local=0 (no calls), local=1/5/0xfffffff0
    // (proceeds); mode byte 1 vs 2; IsReplayPlaying 0 / 1 / high-word (full 64-bit < 1);
    // main monitor count 0..2; root monitor clamp normal and alias (negative -> 0, 0x40 ->
    // 0x40, 0x100 -> 0x7f); replay flag writes 0x258/0x25c or not; callback key copy;
    // gain/source/object/listener tables; mutations of the root pointer and root monitor
    // across the channel-gain call (captured-before-call and re-read branches); BE
    // interface value with noncanonical high words; radius 100 / vanish -1 arguments.

    const B_THIS: u32 = DATA + 0x20000;
    const B_RIDER: u32 = DATA + 0x20200;
    const B_MON: u32 = DATA + 0x21000;
    const B_PUSH_BANK: u32 = DATA + 0x21300;
    const B_PUSH_SAMPLE: u32 = DATA + 0x21380;
    const B_ROOT_PTR: u32 = DATA + 0x21400;
    const B_ALT_ROOT_PTR: u32 = DATA + 0x21440;
    const B_ROOT_MON: u32 = DATA + 0x21800;
    const B_ALT_ROOT_MON: u32 = DATA + 0x21c00;
    const B_TABLES_A: u32 = DATA + 0x22000;
    const B_TABLES_B: u32 = DATA + 0x23000;
    const B_TABLES_C: u32 = DATA + 0x24000;

    const BT_RECORD: u32 = 0x000;
    const BT_34: u32 = 0x100;
    const BT_38: u32 = 0x140;
    const BT_3C: u32 = 0x180;
    const BT_60: u32 = 0x1c0;
    const BT_64: u32 = 0x200;
    const BT_68: u32 = 0x240;
    const BT_6C: u32 = 0x280;
    const BT_70: u32 = 0x2c0;
    const BT_74: u32 = 0x340;
    const BT_78: u32 = 0x380;
    const BT_7C: u32 = 0x3c0;
    const BT_80: u32 = 0x400;
    const BT_84: u32 = 0x440;
    const BT_GAINS: u32 = 0x480;
    const BT_238: u32 = 0x4c0;
    const BT_23C: u32 = 0x500;
    const BT_254: u32 = 0x540;
    const BT_258: u32 = 0x580;
    const BT_25C: u32 = 0x5c0;

    fn setup_board_mon(c: &mut Cpu, mon: u32, base: u32, count: u32, table38: u32) {
        put32(c, mon + MON_COUNT, count);
        put32(c, mon + MON_QUEUE + Q_RECORDS, base + BT_RECORD);
        put32(c, mon + MON_QUEUE + Q_TABLE_34, base + BT_34);
        put32(c, mon + MON_QUEUE + Q_TABLE_38, table38);
        put32(c, mon + MON_QUEUE + Q_TABLE_3C, base + BT_3C);
        put32(c, mon + MON_QUEUE + Q_TABLE_60, base + BT_60);
        put32(c, mon + MON_QUEUE + Q_TABLE_64, base + BT_64);
        put32(c, mon + MON_QUEUE + Q_TABLE_68, base + BT_68);
        put32(c, mon + MON_QUEUE + Q_TABLE_6C, base + BT_6C);
        put32(c, mon + MON_QUEUE + Q_TABLE_70, base + BT_70);
        put32(c, mon + MON_QUEUE + Q_TABLE_74, base + BT_74);
        put32(c, mon + MON_QUEUE + Q_TABLE_78, base + BT_78);
        put32(c, mon + MON_QUEUE + Q_TABLE_7C, base + BT_7C);
        put32(c, mon + MON_QUEUE + Q_TABLE_80, base + BT_80);
        put32(c, mon + MON_QUEUE + Q_TABLE_84, base + BT_84);
        put32(c, mon + MON_GAINS, base + BT_GAINS);
        put32(c, mon + MON_TABLE_238, base + BT_238);
        put32(c, mon + MON_TABLE_23C, base + BT_23C);
        put32(c, mon + MON_TABLE_254, base + BT_254);
        put32(c, mon + MON_TABLE_258, base + BT_258);
        put32(c, mon + MON_TABLE_25C, base + BT_25C);
    }

    fn setup_board(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_17d0, 0x0029_17d0);
        fill(c, &mut r, B_THIS, 0x200 / 4);
        fill(c, &mut r, B_RIDER, 0xa00 / 4);
        fill(c, &mut r, B_MON, 0x400 / 4);
        fill(c, &mut r, B_ROOT_MON, 0x400 / 4);
        fill(c, &mut r, B_ALT_ROOT_MON, 0x400 / 4);
        fill(c, &mut r, B_PUSH_BANK, 0x80 / 4);
        fill(c, &mut r, B_PUSH_SAMPLE, 0x80 / 4);
        fill(c, &mut r, B_TABLES_A, 0x1000 / 4);
        fill(c, &mut r, B_TABLES_B, 0x1000 / 4);
        fill(c, &mut r, B_TABLES_C, 0x1000 / 4);
        fill(c, &mut r, CFG, 0x200 / 4);
        let human = if seed % 10 == 0 { 0 } else { 1 };
        let local = match seed % 10 {
            1 => 0,
            2 => 1,
            3 => 5,
            4 => 0xffff_fff0,
            _ => 1,
        };
        put32(c, B_RIDER + RIDER_HUMAN, human);
        put32(c, B_RIDER + RIDER_LOCAL, local);
        put32(c, B_RIDER + RIDER_VIEW, r.next_u32() % 8);
        put32(c, B_THIS, B_MON);
        put32(c, B_THIS + SYS_PUSH_BANK, B_PUSH_BANK);
        put32(c, B_THIS + SYS_PUSH_SAMPLE, B_PUSH_SAMPLE);
        put32(c, B_THIS + SYS_SND_ROOT, B_ROOT_PTR);
        put32(c, B_ROOT_PTR, B_ROOT_MON);
        put32(c, B_ALT_ROOT_PTR, B_ALT_ROOT_MON);
        put32(c, CFG_BOARD_ALT_ROOT, B_ALT_ROOT_PTR);
        put32(c, CFG_BOARD_ALT_MON, B_ALT_ROOT_MON);
        let mutate = ((seed / 4) % 4) as u32;
        put32(c, CFG_BOARD_MUTATE, mutate);
        let mode = if seed % 3 == 0 { 1u8 } else { 2u8 };
        c.bus.write8(AUDIO_MODE, mode);
        let replay = match seed % 5 {
            0 => 0u64,
            1 => 1,
            2 => 2,
            3 => 1u64 << 32,
            _ => 0xffff_ffff_ffff_ffffu64,
        };
        put64(c, CFG_REPLAY, replay);
        let iface = match seed % 4 {
            0 => (1u64 << 32) | (DATA + 0x25000) as u64,
            1 => sx(DATA + 0x25000),
            2 => 0xffff_ffff_0000_0000u64 | (DATA + 0x25000) as u64,
            _ => sx(DATA + 0x25000),
        };
        put64(c, CFG_IFACE, iface);
        put64(
            c,
            CFG_GAIN,
            (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        );
        put64(
            c,
            CFG_LISTENER,
            (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        );
        put32(c, CFG_EVAL_CTR, 0);
        put32(c, 0x004a_3688, r.next_u32());
        put32(c, 0x004a_368c, r.next_u32());
        let count_main = seed % 3;
        setup_board_mon(c, B_MON, B_TABLES_A, count_main, B_TABLES_A + BT_38);
        let alias = seed % 4 == 0;
        if alias {
            let root_count = 1 + ((seed / 4) % 2);
            let clamp_value = match (seed / 4) % 3 {
                0 => 0xffff_ff80u32,
                1 => 0x40,
                _ => 0x100,
            };
            let alias_t38 = B_ROOT_MON + MON_COUNT - root_count * 4;
            setup_board_mon(c, B_ROOT_MON, B_TABLES_B, root_count, alias_t38);
            put32(c, alias_t38, clamp_value);
        } else {
            setup_board_mon(c, B_ROOT_MON, B_TABLES_B, seed % 3, B_TABLES_B + BT_38);
        }
        setup_board_mon(c, B_ALT_ROOT_MON, B_TABLES_C, 0, B_TABLES_C + BT_38);
        let this64 = match seed % 6 {
            0 => (0x1u64 << 32) | B_THIS as u64,
            1 => sx(B_THIS),
            _ => sx(B_THIS),
        };
        let rider64 = match seed % 6 {
            0 => (0x1u64 << 32) | B_RIDER as u64,
            _ => sx(B_RIDER),
        };
        // Odd seeds: the virtual-base words typed (the gain fake's root swaps go through them).
        if seed % 2 == 1 {
            for at in [B_THIS, B_THIS + SYS_SND_ROOT, B_ROOT_PTR, B_ALT_ROOT_PTR] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
        c.g[A0][0] = this64;
        c.g[A1][0] = rider64;
    }

    #[test]
    fn ssx_audio_system_start_board_base_loop_boundary() {
        fakes::boundary(a_ssx_audio_system_start_board_base_loop, 160, &|c, seed| {
            setup_board(c, seed)
        });
    }

    // --- SSXAudioSystem_CalcEdgeLoopGroup2 (0x293fc8). ------------------------------------------
    //
    // Branches: level below/above/equal to the previous level and inside/outside the dead
    // zone (half rise, eighth fall, unchanged); both GP thresholds; curve result -> pitch
    // int with truncation/negative/edge bits; speed below/at/above the volume threshold with
    // positive and negative speeds; volume pointer aliasing pitch pointer; virtual AI-index
    // getter with nonzero delta and noncanonical answer; noncanonical pointer high words;
    // the 40-byte curve copy into the old frame checked by the gated curve callee.

    const E_THIS: u32 = DATA + 0x20000;
    const E_RIDER: u32 = DATA + 0x26000;
    const E_VT: u32 = DATA + 0x27000;
    const E_VOL: u32 = DATA + 0x27100;
    const E_PITCH: u32 = DATA + 0x27110;

    fn setup_edge(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_3fc8, 0x0029_3fc8);
        fill(c, &mut r, E_THIS, 0x5a00 / 4);
        fill(c, &mut r, E_RIDER, 0x800 / 4);
        fill(c, &mut r, E_VT, 0x80 / 4);
        let idx = (seed % 4) as u32;
        let (f754, f750, prev, deadzone): (u32, u32, u32, u32) = match seed % 12 {
            0 => (
                0.0f32.to_bits(),
                0.0f32.to_bits(),
                10.0f32.to_bits(),
                0.1f32.to_bits(),
            ),
            1 => (
                1.0f32.to_bits(),
                1.0f32.to_bits(),
                (-5.0f32).to_bits(),
                0.1f32.to_bits(),
            ),
            2 => (
                1.0f32.to_bits(),
                1.0f32.to_bits(),
                2.05f32.to_bits(),
                0.1f32.to_bits(),
            ),
            3 => (
                1.0f32.to_bits(),
                1.0f32.to_bits(),
                2.0f32.to_bits(),
                0.1f32.to_bits(),
            ),
            4 => (
                (-2.0f32).to_bits(),
                1.0f32.to_bits(),
                0.0f32.to_bits(),
                0.1f32.to_bits(),
            ),
            5 => (
                0.25f32.to_bits(),
                0.25f32.to_bits(),
                1.5f32.to_bits(),
                0.1f32.to_bits(),
            ),
            6 => (
                2.0f32.to_bits(),
                1.0f32.to_bits(),
                2.0f32.to_bits(),
                0.1f32.to_bits(),
            ),
            7 => (r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()),
            _ => (r.edge_f32(), r.edge_f32(), r.edge_f32(), 0.1f32.to_bits()),
        };
        put32(c, E_RIDER + RIDER_F_750, f750);
        put32(c, E_RIDER + RIDER_F_754, f754);
        put32(c, E_RIDER + RIDER_F_758, r.edge_f32());
        let f75c = match seed % 5 {
            0 => 0.05f32.to_bits(),
            1 => (-0.2f32).to_bits(),
            2 => 0.2f32.to_bits(),
            3 => 0.1f32.to_bits(),
            _ => r.edge_f32(),
        };
        put32(c, E_RIDER + RIDER_F_75C, f75c);
        put32(c, GAME_GP.wrapping_sub(EDGE_DEADZONE_GP), deadzone);
        put32(c, GAME_GP.wrapping_sub(EDGE_SPEED_GP), 0.1f32.to_bits());
        put32(c, E_THIS + EDGE_LEVELS + 4 * idx, prev);
        put32(c, E_RIDER + RIDER_CONTROLLER, E_VT);
        let delta: i16 = if seed % 3 == 0 { -0x6c0 } else { 0 };
        put32(c, E_VT + CONTROLLER_AI_INDEX_SLOT, (delta as u16) as u32);
        put32(c, E_VT + CONTROLLER_AI_INDEX_SLOT + 4, 0x0014_0b80);
        let slot64 = match (seed / 4) % 3 {
            0 => idx as u64,
            1 => (0x1u64 << 32) | idx as u64,
            _ => 0xffff_ffff_0000_0000u64 | idx as u64,
        };
        put64(c, CFG_AI, slot64);
        let curve_bits = match seed % 8 {
            0 => 0.0f32.to_bits(),
            1 => 1.5f32.to_bits(),
            2 => (-2.25f32).to_bits(),
            3 => 127.9f32.to_bits(),
            4 => (-0.5f32).to_bits(),
            5 => 100.25f32.to_bits(),
            6 => 4095.99f32.to_bits(),
            _ => r.edge_f32(),
        };
        put32(c, CFG_EVAL, curve_bits);
        put32(c, CFG_EVAL_CTR, 0);
        for i in 0..10u32 {
            put32(c, CFG_EVAL_COPY + 4 * i, 0);
        }
        for i in 0..10u32 {
            put32(c, EDGE_CURVE + 4 * i, r.next_u32());
        }
        let vol_addr = E_VOL + 4 * (seed % 2);
        let pitch_addr = if seed % 7 == 0 {
            vol_addr
        } else {
            E_PITCH + 4 * (seed % 2)
        };
        put32(c, vol_addr, r.next_u32());
        put32(c, pitch_addr, r.next_u32());
        let this64 = match seed % 5 {
            0 => (0x1u64 << 32) | E_THIS as u64,
            _ => sx(E_THIS),
        };
        let rider64 = match seed % 5 {
            0 => (0x1u64 << 32) | E_RIDER as u64,
            _ => sx(E_RIDER),
        };
        let volume64 = match seed % 4 {
            0 => (0x1u64 << 32) | vol_addr as u64,
            1 => sx(vol_addr),
            _ => vol_addr as u64,
        };
        let pitch64 = match seed % 4 {
            0 => (0x1u64 << 32) | pitch_addr as u64,
            1 => sx(pitch_addr),
            _ => pitch_addr as u64,
        };
        c.g[A0][0] = this64;
        c.g[A1][0] = rider64;
        c.g[A2][0] = volume64;
        c.g[A3][0] = pitch64;
    }

    #[test]
    fn ssx_audio_system_calc_edge_loop_group2_boundary() {
        fakes::boundary(a_ssx_audio_system_calc_edge_loop_group2, 120, &|c, seed| {
            setup_edge(c, seed)
        });
    }

    // --- SSXAudioSystem_ClearRiderAirFlags (0x2948a0). ------------------------------------------
    //
    // Branch: the six fixed stores from +0x59fc down to +0x59e8 (leaf, no calls). The
    // boundary uses `boundary_mapped` with the kernel map as the brief requires for leaf
    // functions.

    #[test]
    fn ssx_audio_clear_rider_air_flags_boundary() {
        fakes::boundary_mapped(
            a_ssx_audio_clear_rider_air_flags,
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_48a0, 0);
                arm(c);
                c.pc = 0x0029_48a0;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                let this = DATA + 0x20000 + 0x10 * (seed % 8);
                fill(c, &mut r, this + 0x59c0, 0x40 / 4);
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
