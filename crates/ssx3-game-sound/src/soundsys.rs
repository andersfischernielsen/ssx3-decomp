//! `soundsys` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-1`): the
//! `SSXAudioSystem` channel/fade/surface/trick/loop helpers, the `AudioTable_evaluate`
//! curve lookup, the bank-system destructor, the pushed-sound queue push and the board/
//! object loop start/stop helpers.
//!
//! The audio system, bank manager, bank monitor and their vtables stay in guest RAM at
//! their addresses and layout because register-level code still reads them; fields are
//! accessed through named offsets. Guest calls (including same-unit calls) stay `gcall`/
//! `call_full` by address so the call logs match the old bodies. The callback keys at
//! `0x4a3680..` and the vtable tables at `0x483a60`/`0x483a80` are read from the guest
//! image as the old `ldl`/`ldr` and `ld` loads did; the constructor-like destructor's
//! stack copies of the two vtable tables use the old `0x90` frame so the pointers stored
//! into the objects equal the old frame pointers.
//!
//! The g++ virtual-base words of the audio system (`cBankSys::_vb$12cBankManager` at `+0`,
//! `cMusicSys::_vb$10cStreamSys` at `+0x118`, the stream system's `_vb$12cBankManager` and
//! `cSndPlayOpts::_vb$9cSoundSys`) are read with `audio_vbase`/`vbase` (typed words once the
//! creator adopted them, else the guest words); the vptrs stay guest words.
//!
//! Not reproduced on purpose: cycle charges, stack frames and register saves (apart from
//! the destructor's vtable copies), event unwinding inside the fixed loops (the old
//! `event_due` check of `RestartAllBoardLoops` is kept as `deliver_event_here`; the one of
//! `DetachSound` is gone), stale caller-saved scratch registers, and `v0` leftovers of void
//! functions. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_fcc, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, SsxAudio, audio_of, audio_vbase, read_audio, with_audio,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

const SSX_AUDIO_SYSTEM_GET_FADE_MASK: u32 = 0x0028_4ba0;
const SSX_AUDIO_SYSTEM_SET_FADE_GAIN: u32 = 0x0028_7a10;
const SSX_AUDIO_SYSTEM_FIND_RIDER: u32 = 0x0028_5d98;
const SSX_AUDIO_SYSTEM_GET_LISTENER_COUNT: u32 = 0x0028_8ce8;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
const MONITOR_DESTROY_ALL1: u32 = 0x002a_dde0;
const SSX_AUDIO_SYSTEM_GET_RACE_MAN: u32 = 0x0028_b1d8;

// --- Guest data. -------------------------------------------------------------------------------

/// `cMusicSys::_vb$10cStreamSys` (read through `audio_vbase`; the fixtures write it).
#[cfg(test)]
const AUDIO_MUSIC_BASE: u32 = SsxAudio::MUSIC_SYS_VBASE;
/// `cBankManager`'s `cBankMonitor` (its first word `cSndPlayOpts::_vb$9cSoundSys`) and vptr.
const BANK_MONITOR_OFFSET: u32 = 0x1d8;
const BANK_MONITOR_VTABLE: u32 = 0xab0;
/// The offset and count of the `tSoundVolume` controls (an out-of-range channel reads the words
/// that follow them, as guest bytes).
const CHANNEL_VOLUME_BASE: u32 = 0x62bc;
const SOUND_VOLUMES: u32 = 11;
/// `mNeedLift`, for a negative index.
const NEED_LIFT: u32 = 0x59e8;
/// The `tAttachSoundStruct` slots.
const ATTACHED_COUNT: usize = 30;

/// The offsets the tests lay their fixtures out with.
#[cfg(test)]
const DUCK_STREAM: u32 = 0x63d4;
#[cfg(test)]
const DUCK_SCALE: u32 = 0x63d8;
#[cfg(test)]
const STREAM_IS_DUCKED: u32 = 0x63dc;
#[cfg(test)]
const DUCKED_STREAM_STARTED: u32 = 0x63e0;
#[cfg(test)]
const RAIL_TYPE: u32 = 0x598c;
#[cfg(test)]
const TURBO_HANDLE: u32 = 0x59e0;
#[cfg(test)]
const TURBO_REF: u32 = 0x59e4;
#[cfg(test)]
const ATTACHED_SOUNDS: u32 = 0x5a00;
#[cfg(test)]
const ATTACHED_STRIDE: u32 = 0x30;
#[cfg(test)]
const ATTACH_USED: u32 = 0x00;
#[cfg(test)]
const ATTACH_ID: u32 = 0x04;
#[cfg(test)]
const ATTACH_PATCH: u32 = 0x20;
#[cfg(test)]
const ATTACH_HANDLE: u32 = 0x24;
#[cfg(test)]
const OPTS_CURRENT: u32 = 0x1f4;
#[cfg(test)]
const RING_BASE: u32 = 0x20;
#[cfg(test)]
const RING_328: u32 = 0x34;
#[cfg(test)]
const RING_338: u32 = 0x38;
#[cfg(test)]
const RING_33C: u32 = 0x3c;
#[cfg(test)]
const RING_360: u32 = 0x60;
#[cfg(test)]
const RING_364: u32 = 0x64;
#[cfg(test)]
const RING_368: u32 = 0x68;
#[cfg(test)]
const RING_36C: u32 = 0x6c;
#[cfg(test)]
const RING_370: u32 = 0x70;
#[cfg(test)]
const RING_374: u32 = 0x74;
#[cfg(test)]
const RING_378: u32 = 0x78;
#[cfg(test)]
const RING_37C: u32 = 0x7c;
#[cfg(test)]
const RING_380: u32 = 0x80;
#[cfg(test)]
const RING_384: u32 = 0x84;
#[cfg(test)]
const GAIN_INDEX: u32 = 0x214;

/// The pushed-sound play options (`cSndPlayOpts` at `*(self) + 0x1d8`): `mDefault` (the
/// `SNDPLAYOPTS` the record copies) and the byte offsets of the position and callback arrays in
/// the audio system, for a slot past their four entries.
const OPTS_RECORD: u32 = 0x1dc;
const OPTS_POSITION: u32 = 0x6e94;
const OPTS_CALLBACK: u32 = 0x6eb0;

/// Callback keys (8-byte member-pointer constants in `.data`).
const KEY_END_WIND: u32 = 0x004a_3680;
const KEY_STOP_1: u32 = 0x004a_3688;
const KEY_STOP_2: u32 = 0x004a_3690;
const KEY_STOP_3: u32 = 0x004a_3698;
const KEY_STOP_4: u32 = 0x004a_36a0;
const KEY_STOP_5: u32 = 0x004a_36a8;
const KEY_STOP_6: u32 = 0x004a_36b0;
const KEY_STOP_7: u32 = 0x004a_36b8;

/// `.rodata` vtable copies for `MIDIBanks_BaseDtor`.
const VT_BANKSYS: u32 = 0x0048_3a48;
const VT_BANKSYS_SOUNDSYS: u32 = 0x0048_3a60;
const VT_BANKSYS_BANKMANAGER: u32 = 0x0048_3a80;
const VT_BANK_MONITOR: u32 = 0x0048_3b48;

/// Surface program tables.
const SURFACE_SOUND_TABLE: u32 = 0x0048_2aa0;
const SURFACE_GROUP_TABLE: u32 = 0x0048_2b50;

const GP_DYNAMIC_SOUND_MEM: u32 = 0x574;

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
fn gp_word(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call a guest function with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`)
/// and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&regs))?.v0)
}

/// Call `cBankMonitor::BANKMONITOR_DestroyAll1(callback)` through the monitor vtable slot
/// `+0x18` (`root+0xab0` table), re-reading every word at the call site like the old body.
fn bank_monitor_destroy_all1(c: &mut Cpu, this: u32, key_addr: u32) -> R<()> {
    let key = c.ld(key_addr);
    let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let root = vbase(c, sys);
    let vt = rd32(c, root.wrapping_add(BANK_MONITOR_VTABLE));
    let obj = root.wrapping_add(BANK_MONITOR_OFFSET);
    let delta = c.lh(vt.wrapping_add(0x18)) as u32;
    let target = rd32(c, vt.wrapping_add(0x1c));
    call_full(
        c,
        target,
        [sx(obj.wrapping_add(delta)) as u64, key, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Channel volume. ---------------------------------------------------------------------------

/// `float SSXAudioSystem_GetChannelVolume(SSXAudioSystem* self, int channel)` (0x287920):
/// load the volume word of channel `slot` (stride `0x10`, base `+0x62bc`).
pub fn ssx_audio_system_get_channel_volume(c: &mut Cpu, this: u32, channel: u32) -> FpuF32 {
    if channel < SOUND_VOLUMES {
        return read_audio(c, this, |a| {
            FpuF32::from_f32(a.sound_volume[channel as usize].set_volume)
        });
    }
    let off = channel.wrapping_shl(4);
    let addr = this.wrapping_add(off).wrapping_add(CHANNEL_VOLUME_BASE);
    Addr(addr).read_fpu(c)
}

fn a_ssx_audio_system_get_channel_volume(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_channel_volume)
}

fn e_ssx_audio_system_get_channel_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(ssx_audio_system_get_channel_volume(
        c,
        a.w(0),
        a.w(1),
    )))
}

// --- Fade mode. --------------------------------------------------------------------------------

/// `void SSXAudioSystem_SetFadeMode(SSXAudioSystem* self, int mode, float f12, float f13)`
/// (0x287f00): switch the ducked stream, updating the fade mask/gain through the two fade
/// helpers and storing the incoming `f13` scale word at `+0x63d8`.
pub fn ssx_audio_system_set_fade_mode(
    c: &mut Cpu,
    this: u32,
    mode: u64,
    scale: FpuF32,
    next_scale: FpuF32,
) -> R<()> {
    if mode == 3 {
        if read_audio(c, this, |a| a.stream_is_ducked) == 0 {
            return Ok(());
        }
        let stream = read_audio(c, this, |a| a.duck_stream) as u32;
        let mask = call_full(
            c,
            SSX_AUDIO_SYSTEM_GET_FADE_MASK,
            [sx(stream) as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
        c.f[12] = 0x3f80_0000;
        c.f[13] = scale.0;
        call_full(
            c,
            SSX_AUDIO_SYSTEM_SET_FADE_GAIN,
            [sx(this) as u64, mask, 0, 0, 0, 0, 0, 0],
        )?;
        with_audio(c, this, |a| {
            a.duck_scale = next_scale.to_f32();
            a.duck_stream = mode as i32;
            a.stream_is_ducked = 0;
        });
    } else {
        if read_audio(c, this, |a| a.stream_is_ducked) != 0 {
            return Ok(());
        }
        let mask = call_full(
            c,
            SSX_AUDIO_SYSTEM_GET_FADE_MASK,
            [mode, 0, 0, 0, 0, 0, 0, 0],
        )?;
        c.f[12] = next_scale.0;
        c.f[13] = scale.0;
        call_full(
            c,
            SSX_AUDIO_SYSTEM_SET_FADE_GAIN,
            [sx(this) as u64, mask, 0, 0, 0, 0, 0, 0],
        )?;
        with_audio(c, this, |a| {
            a.duck_stream = mode as i32;
            a.stream_is_ducked = 1;
            a.duck_scale = next_scale.to_f32();
            a.ducked_stream_has_started = 0;
        });
    }
    Ok(())
}

fn a_ssx_audio_system_set_fade_mode(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_set_fade_mode)
}

fn e_ssx_audio_system_set_fade_mode(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_set_fade_mode(c, a.w(0), a.d(1), a.f(0), a.f(1))?;
    Ok(Out::VOID)
}

// --- Bank system destructor. -------------------------------------------------------------------

/// `void MIDIBanks_BaseDtor(cBankSys* this, int flags)` (0x28fea0): rewrite the bank
/// system/monitor vtables (re-based stack copies when `flags == 0`), free the bank/patch
/// arrays, clear the global bank-sys pointer, destroy the bank manager and sound manager
/// reference for bit 2, and delete `this` for bit 1.
pub fn midi_banks_base_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    // The old frame, for the vtable copies whose addresses the virtual bases keep.
    lend(c, 0x90, |c, frame| {
        let owner = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        wr32(c, this.wrapping_add(0x0c), VT_BANKSYS);
        let sub = vbase(c, owner.wrapping_add(BANK_MONITOR_OFFSET));
        wr32(c, sub.wrapping_add(4), VT_BANKSYS_SOUNDSYS);
        let owner = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        wr32(c, owner.wrapping_add(BANK_MONITOR_VTABLE), VT_BANK_MONITOR);
        let owner = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        wr32(c, owner.wrapping_add(0x1d4), VT_BANKSYS_BANKMANAGER);
        if flags == 0 {
            let q0 = c.ld(VT_BANKSYS_SOUNDSYS);
            let q8 = c.ld(VT_BANKSYS_SOUNDSYS.wrapping_add(0x08));
            let q16 = c.ld(VT_BANKSYS_SOUNDSYS.wrapping_add(0x10));
            let q24 = c.ld(VT_BANKSYS_SOUNDSYS.wrapping_add(0x18));
            c.sd(frame, q0);
            c.sd(frame.wrapping_add(0x18), q24);
            c.sd(frame.wrapping_add(0x10), q16);
            c.sd(frame.wrapping_add(0x08), q8);
            let delta_a_lhu = c.lhu(VT_BANKSYS_SOUNDSYS.wrapping_add(0x08)) as u32;
            let owner = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let sub = vbase(c, owner.wrapping_add(BANK_MONITOR_OFFSET));
            let b0 = c.ld(VT_BANKSYS_BANKMANAGER);
            c.sw(sub.wrapping_add(4), frame as u64);
            let b48 = c.ld(VT_BANKSYS_BANKMANAGER.wrapping_add(0x28));
            let owner2 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let b28 = c.ld(VT_BANKSYS_BANKMANAGER.wrapping_add(0x08));
            let sub2 = vbase(c, owner2.wrapping_add(BANK_MONITOR_OFFSET));
            let b30 = c.ld(VT_BANKSYS_BANKMANAGER.wrapping_add(0x10));
            let delta_a = this.wrapping_sub(sub2.wrapping_sub(0x10));
            let b38 = c.ld(VT_BANKSYS_BANKMANAGER.wrapping_add(0x18));
            let b40 = c.ld(VT_BANKSYS_BANKMANAGER.wrapping_add(0x20));
            let b50 = c.ld(VT_BANKSYS_BANKMANAGER.wrapping_add(0x30));
            let patched_a = delta_a_lhu.wrapping_add(delta_a);
            c.sd(frame.wrapping_add(0x28), b28);
            c.sd(frame.wrapping_add(0x48), b48);
            c.sh(frame.wrapping_add(0x08), patched_a as u64);
            c.sd(frame.wrapping_add(0x20), b0);
            c.sd(frame.wrapping_add(0x30), b30);
            c.sd(frame.wrapping_add(0x38), b38);
            c.sd(frame.wrapping_add(0x40), b40);
            c.sd(frame.wrapping_add(0x50), b50);
            c.sw(owner2.wrapping_add(0x1d4), frame.wrapping_add(0x20) as u64);
            let delta_b_lhu = c.lhu(VT_BANKSYS_BANKMANAGER.wrapping_add(0x08)) as u32;
            let owner3 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let delta_b = this.wrapping_sub(owner3.wrapping_sub(0x18));
            c.sh(
                frame.wrapping_add(0x28),
                delta_b_lhu.wrapping_add(delta_b) as u64,
            );
        }
        let ptr4 = read_audio(c, this, |a| a.bank_sys_bank);
        if ptr4 != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, ptr4)?;
        }
        let ptr8 = read_audio(c, this, |a| a.bank_sys_patch);
        if ptr8 != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, ptr8)?;
        }
        wr32(c, gp_word(c, GP_DYNAMIC_SOUND_MEM), 0);
        if flags & 2 != 0 {
            let owner = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            crate::bankmanager_5::call_snd_bank_man_dtor(c, owner, 0)?;
            let owner = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let sub = vbase(c, owner.wrapping_add(BANK_MONITOR_OFFSET));
            crate::streamsys::call_sound_manager_ref_dtor(c, sub, 0)?;
        }
        if flags & 1 != 0 {
            ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
        }
        Ok(())
    })
}

fn a_midi_banks_base_dtor(c: &mut Cpu) {
    adapt(c, e_midi_banks_base_dtor)
}

fn e_midi_banks_base_dtor(c: &mut Cpu, a: &Args) -> Done {
    midi_banks_base_dtor(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

// --- AudioTable curve lookup. ------------------------------------------------------------------

/// `float AudioTable_evaluate(AudioTable* table, float x)` (0x290b58): piecewise-linear
/// lookup over the five keys at `+0` and values at `+0x14`.
pub fn audio_eval_curve5(c: &mut Cpu, table: u32, x: FpuF32) -> FpuF32 {
    let mut index: u32 = 1;
    let mut y_off: u32 = 0;
    let mut key_ptr: u32 = table.wrapping_add(4);
    loop {
        let f1 = Addr(key_ptr.wrapping_sub(4)).read_fpu(c);
        let le = f1.le(x);
        set_fcc(c, le);
        if le {
            let f3 = Addr(key_ptr).read_fpu(c);
            let lt = x.lt(f3);
            set_fcc(c, lt);
            if lt {
                let ybase = table.wrapping_add(0x14);
                let f0 = x - f1;
                let y0_addr = ybase.wrapping_add(y_off);
                let f3b = f3 - f1;
                let y1_addr = ybase.wrapping_add(index.wrapping_shl(2));
                let f2 = Addr(y0_addr).read_fpu(c);
                let f1b = Addr(y1_addr).read_fpu(c);
                let diff = f1b - f2;
                let ratio = (f0 * diff).div(f3b);
                return f2 + ratio;
            }
        }
        index = index.wrapping_add(1);
        y_off = y_off.wrapping_add(4);
        let more = (sx(index) as i64) < 5;
        key_ptr = key_ptr.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0029_0b68);
        }
    }
    let first = Addr(table).read_fpu(c);
    let x_lt_first = x.lt(first);
    set_fcc(c, x_lt_first);
    if !x_lt_first {
        let last = Addr(table.wrapping_add(0x10)).read_fpu(c);
        let last_le_x = last.le(x);
        set_fcc(c, last_le_x);
        if last_le_x {
            Addr(table.wrapping_add(0x24)).read_fpu(c)
        } else {
            FpuF32::ZERO
        }
    } else {
        Addr(table.wrapping_add(0x14)).read_fpu(c)
    }
}

fn a_audio_eval_curve5(c: &mut Cpu) {
    adapt(c, e_audio_eval_curve5)
}

fn e_audio_eval_curve5(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(audio_eval_curve5(c, a.w(0), a.f(0))))
}

// --- Pushed sound queue. -----------------------------------------------------------------------

/// `void SSXAudioSystem_PlaySound(SSXAudioSystem* self, int bank, int patch)` (0x290cc0):
/// push a play record into the sound-option ring, fill the per-slot fields, zero the
/// option arrays, resolve the channel gain pointer and play the pushed sound.
pub fn ssx_audio_system_play_sound(c: &mut Cpu, this: u32, bank_id: u32, sound_id: u32) -> R<()> {
    let s2 = this;
    let s0 = audio_vbase(c, s2, SsxAudio::BANK_SYS_VBASE);
    let a = audio_of(s0, BANK_MANAGER);
    let new_idx = opts_index(c, a).wrapping_add(1);
    with_audio(c, a, |s| s.opts_inst = new_idx as i32);
    let idx = opts_index(c, a);
    let base = read_audio(c, a, |s| s.opts_current);
    let dst = base.wrapping_add(idx.wrapping_mul(0x18));
    let q0 = Addr(s0.wrapping_add(OPTS_RECORD)).read_u64_unaligned(c);
    let q1 = Addr(s0.wrapping_add(OPTS_RECORD + 8)).read_u64_unaligned(c);
    let q2 = Addr(s0.wrapping_add(OPTS_RECORD + 0x10)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, q0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dst.wrapping_add(0x10)).write_u64_unaligned(c, q2);
    let idx = opts_index(c, a);
    set_opts_position(c, a, idx, 0);
    let idx = opts_index(c, a);
    let v1 = read_audio(c, a, |s| s.opts_pos_static).wrapping_add(idx.wrapping_shl(2));
    wr32(c, v1, 0);
    let idx = opts_index(c, a);
    let t0 = read_audio(c, a, |s| s.opts_current);
    let a0 = t0.wrapping_add(idx.wrapping_mul(0x18));
    let a3 = read_audio(c, a, |s| s.opts_base_vol).wrapping_add(idx.wrapping_shl(2));
    let byte = c.lb(a0) as u32;
    wr32(c, a3, byte);
    let idx = opts_index(c, a);
    let v0 = read_audio(c, a, |s| s.opts_vol_control).wrapping_add(idx.wrapping_shl(2));
    wr32(c, v0, 0);
    let idx = opts_index(c, a);
    // `mCallback[idx]`: the callee clears the member pointer in the audio system itself.
    let a0 = a
        .wrapping_add(OPTS_CALLBACK)
        .wrapping_add(idx.wrapping_shl(3));
    c.lend_at(&[a0], |c| ssx3_game_libc::mem::call_memset(c, a0, 0, 8))?;
    let per_level: [fn(&SsxAudio) -> u32; 4] = [
        |s: &SsxAudio| s.opts_ptr,
        |s: &SsxAudio| s.opts_viewport,
        |s: &SsxAudio| s.opts_vanish,
        |s: &SsxAudio| s.opts_radius,
    ];
    for field in per_level {
        let idx = opts_index(c, a);
        let ptr = read_audio(c, a, field);
        wr32(c, ptr.wrapping_add(idx.wrapping_shl(2)), 0);
    }
    for (off, value) in [(4, 0), (0, 0x64), (8, 0x5a), (0x0c, 0x32)] {
        let idx = opts_index(c, a);
        let ptr = read_audio(c, a, |s: &SsxAudio| s.opts_delay);
        let at = ptr.wrapping_add(idx.wrapping_shl(4));
        wr32(c, at.wrapping_add(off), value);
    }
    for field in [
        (|s: &SsxAudio| s.opts_external_vol) as fn(&SsxAudio) -> u32,
        |s: &SsxAudio| s.opts_two_player_pan,
        |s: &SsxAudio| s.opts_two_player_side,
    ] {
        let idx = opts_index(c, a);
        let ptr = read_audio(c, a, field);
        wr32(c, ptr.wrapping_add(idx.wrapping_shl(2)), 0);
    }
    let idx = opts_index(c, a);
    let ptr = read_audio(c, a, |s: &SsxAudio| s.opts_map_to_max_vol);
    wr32(c, ptr.wrapping_add(idx.wrapping_shl(2)), 0x7f);
    let idx = opts_index(c, a);
    let ptr = read_audio(c, a, |s: &SsxAudio| s.opts_close_on_end);
    wr32(c, ptr.wrapping_add(idx.wrapping_shl(2)), 1);
    let owner = audio_vbase(c, s2, SsxAudio::BANK_SYS_VBASE);
    let owner_audio = audio_of(owner, BANK_MANAGER);
    let base = read_audio(c, s2, |s| s.bank_sys_bank);
    let idx = opts_index(c, owner_audio);
    wr32(c, base.wrapping_add(idx.wrapping_shl(2)), bank_id);
    let owner = audio_vbase(c, s2, SsxAudio::BANK_SYS_VBASE);
    let owner_audio = audio_of(owner, BANK_MANAGER);
    let base = read_audio(c, s2, |s| s.bank_sys_patch);
    let idx = opts_index(c, owner_audio);
    wr32(c, base.wrapping_add(idx.wrapping_shl(2)), sound_id);
    let sys = audio_vbase(c, s2, SsxAudio::MUSIC_SYS_VBASE);
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, s2, 5, 0)?;
    let monitor = audio_of(vbase(c, sys), BANK_MANAGER);
    let idx = opts_index(c, monitor);
    let arr = read_audio(c, monitor, |s: &SsxAudio| s.opts_vol_control);
    let slot = arr.wrapping_add(idx.wrapping_shl(2));
    wr32(c, slot, gain);
    crate::soundsys_15::call_audio_play_pushed_sound(c, s2)?;
    Ok(())
}

/// `cSndPlayOpts::mInst` of the audio system at `a`: the play-option slot being filled.
fn opts_index(c: &mut Cpu, a: u32) -> u32 {
    read_audio(c, a, |s: &SsxAudio| s.opts_inst) as u32
}

/// `mPosition[idx]` of the play options: a slot past the four is guest bytes.
fn set_opts_position(c: &mut Cpu, a: u32, idx: u32, v: u32) {
    if idx < 4 {
        with_audio(c, a, |s: &mut SsxAudio| s.opts_position[idx as usize] = v);
    } else {
        wr32(
            c,
            a.wrapping_add(OPTS_POSITION)
                .wrapping_add(idx.wrapping_shl(2)),
            v,
        );
    }
}

fn a_ssx_audio_system_play_sound(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_sound)
}

fn e_ssx_audio_system_play_sound(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_play_sound(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

// --- Trick score. ------------------------------------------------------------------------------

/// `void SSXAudioSystem_SetPlayerTrickScore(self, rider, float value)` (0x290f58): store
/// the trick power of the matched rider slot (`+0x6074` for the first player, `+0x6078`
/// for the second when there are two listeners).
pub fn ssx_audio_system_set_player_trick_score(
    c: &mut Cpu,
    this: u32,
    rider: u64,
    value: FpuF32,
) -> R<()> {
    let first = call_full(
        c,
        SSX_AUDIO_SYSTEM_FIND_RIDER,
        [sx(this) as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if first == rider {
        with_audio(c, this, |a| a.cur_trick_power[0] = value.to_f32());
        return Ok(());
    }
    let count = call_full(
        c,
        SSX_AUDIO_SYSTEM_GET_LISTENER_COUNT,
        [sx(this) as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if count != 2 {
        return Ok(());
    }
    let second = call_full(
        c,
        SSX_AUDIO_SYSTEM_FIND_RIDER,
        [sx(this) as u64, 1, 0, 0, 0, 0, 0, 0],
    )?;
    if second == rider {
        with_audio(c, this, |a| a.cur_trick_power[1] = value.to_f32());
    }
    Ok(())
}

fn a_ssx_audio_system_set_player_trick_score(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_set_player_trick_score)
}

fn e_ssx_audio_system_set_player_trick_score(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_set_player_trick_score(c, a.w(0), a.d(1), a.f(0))?;
    Ok(Out::VOID)
}

// --- Ambience loop. ----------------------------------------------------------------------------

/// `void SSXAudioSystem_StopAmbienceLoop(SSXAudioSystem* self)` (0x2913d8): cancel the
/// wind callback (the 8-byte key at `0x4a3680`) through the cBankMonitor vtable's
/// `BANKMONITOR_DestroyAll1` slot and clear the wind volume/flag words.
pub fn ssx_audio_system_stop_ambience_loop(c: &mut Cpu, this: u32) -> R<()> {
    let key = c.ld(KEY_END_WIND);
    let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let root = vbase(c, sys);
    let vt = rd32(c, root.wrapping_add(BANK_MONITOR_VTABLE));
    let obj = root.wrapping_add(BANK_MONITOR_OFFSET);
    let delta = c.lh(vt.wrapping_add(0x18)) as u32;
    let target = rd32(c, vt.wrapping_add(0x1c));
    call_full(
        c,
        target,
        [sx(obj.wrapping_add(delta)) as u64, key, 0, 0, 0, 0, 0, 0],
    )?;
    with_audio(c, this, |a| {
        a.wind_playing = 0;
        a.wind_volume = 0.0;
    });
    Ok(())
}

fn a_ssx_audio_system_stop_ambience_loop(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_stop_ambience_loop)
}

fn e_ssx_audio_system_stop_ambience_loop(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_stop_ambience_loop(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Surface sound type / bank / group. --------------------------------------------------------

/// `int SSXAudioSystem_GetSurfaceSoundType(SSXAudioSystem* sys, Rider* rider)`
/// (0x291710): map the rider's surface id (or the system's rail type in main state 4)
/// through the table at `0x482aa0`; ids outside `0..0x14` give 0.
pub fn ssx_audio_get_surface_sound_type(c: &mut Cpu, sys: u32, rider: u64) -> R<u64> {
    let state = call_full(c, RIDER_GET_MAIN_STATE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let id = if state != 4 {
        read_rider(c, rider as u32, |r| r.surface_type) as u32
    } else {
        read_audio(c, sys, |a| a.rail_type) as u32
    };
    let k = id.wrapping_add(1);
    if (sx(k) as u64) < 0x15 {
        let handler = rd32(c, SURFACE_SOUND_TABLE.wrapping_add(k.wrapping_shl(2)));
        let v = match handler {
            0x0029_1768 => 1,
            0x0029_1770 => 2,
            0x0029_1778 => 3,
            0x0029_1780 => 7,
            0x0029_1788 => 5,
            0x0029_1790 => 4,
            0x0029_1798 => 8,
            0x0029_17a0 => 0,
            other => {
                c.jump_out(other, 0x0029_1710, 0x0029_17b8);
                return Ok(c.g[V0][0]);
            }
        };
        Ok(v)
    } else {
        Ok(0)
    }
}

fn a_ssx_audio_get_surface_sound_type(c: &mut Cpu) {
    if c.pc != 0x0029_1710 {
        let pc = c.pc;
        c.jump_out(pc, 0x0029_1710, 0x0029_17b8);
        return;
    }
    let ra = c.g[RA][0];
    let r = ssx_audio_get_surface_sound_type(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// `int SSXAudioSystem_GetSurfaceBank(int surface_type)` (0x2917b8): surface type > 3
/// (signed 64-bit) gives bank 1, else bank 16.
pub fn ssx_audio_system_get_surface_bank(surface_type: u64) -> u32 {
    if 3i64 < surface_type as i64 { 1 } else { 0x10 }
}

fn a_ssx_audio_system_get_surface_bank(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_surface_bank)
}

fn e_ssx_audio_system_get_surface_bank(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_get_surface_bank(a.d(1));
    set_ret(c, v);
    Ok(Out::VOID)
}

/// `int SSXAudioSystem_GetSurfaceGroup(SSXAudioSystem* sys, int group, Rider* rider)`
/// (0x2934d0): surface group id `0..8` through the table at `0x482b50`.
pub fn ssx_audio_get_surface_group(c: &mut Cpu, group: u64, rider: u64) -> R<u64> {
    if group < 9 {
        let g = group as u32;
        let handler = rd32(c, SURFACE_GROUP_TABLE.wrapping_add(g.wrapping_shl(2)));
        let v = match handler {
            0x0029_34fc => {
                let state = call_full(c, RIDER_GET_MAIN_STATE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
                if (state ^ 4) != 0 { 0 } else { 2 }
            }
            0x0029_3514 => 1,
            0x0029_351c => 2,
            0x0029_3524 => 0,
            other => {
                c.jump_out(other, 0x0029_34d0, 0x0029_3538);
                return Ok(c.g[V0][0]);
            }
        };
        Ok(v)
    } else {
        Ok(0)
    }
}

fn a_ssx_audio_get_surface_group(c: &mut Cpu) {
    if c.pc != 0x0029_34d0 {
        let pc = c.pc;
        c.jump_out(pc, 0x0029_34d0, 0x0029_3538);
        return;
    }
    let ra = c.g[RA][0];
    let r = ssx_audio_get_surface_group(c, arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

// --- Rider board loops. ------------------------------------------------------------------------

/// `void SSXAudioSystem_RestartAllBoardLoops(SSXAudioSystem* self)` (0x2929d8): stop all
/// board loops, then start each race rider's board loops.
pub fn ssx_audio_system_restart_all_board_loops(c: &mut Cpu, this: u32) -> R<()> {
    call_ssx_audio_system_stop_board_loops(c, this)?;
    let mut index: u32 = 0;
    loop {
        let race = gcall(c, SSX_AUDIO_SYSTEM_GET_RACE_MAN, NO_ARGS)? as u32;
        let count = c.read_object::<Ai, _>(race, |a| a.riders_allocated);
        if !((sx(index) as i64) < count as i64) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0029_2a00);
        }
        let race = gcall(c, SSX_AUDIO_SYSTEM_GET_RACE_MAN, NO_ARGS)? as u32;
        if index >= 6 {
            c.fatal(
                0x0029_2a00,
                "SSXAudioSystem_RestartAllBoardLoops: rider index past the AI's six riders",
            );
            return Err(Unwound);
        }
        let rider = c.read_object::<Ai, _>(race, |a| a.riders[index as usize]);
        index = index.wrapping_add(1);
        call_ssx_audio_system_start_rider_board_loops(c, this, rider)?;
    }
    with_audio(c, this, |a| a.wind_volume = 0.0);
    Ok(())
}

fn a_ssx_audio_system_restart_all_board_loops(c: &mut Cpu) {
    if c.pc != 0x0029_29d8 {
        let pc = c.pc;
        c.jump_out(pc, 0x0029_29d8, 0x0029_2a4c);
        return;
    }
    let ra = c.g[RA][0];
    let r = ssx_audio_system_restart_all_board_loops(c, arg(c, 0));
    done_void(c, ra, r);
}

/// `void SSXAudioSystem_StartRiderBoardLoops(SSXAudioSystem* self, Rider* rider)`
/// (0x292a50): record the rider's main state and surface type on the rider and start the
/// base, surface and edge loops.
pub fn ssx_audio_system_start_rider_board_loops(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    let state = ssx3_game_ai::rider_accessors::call_get_main_state(c, rider)?;
    let surface = call_ssx_audio_get_surface_sound_type(c, this, rider)?;
    with_rider(c, rider, |r| {
        r.last_motion_type = [state as i32; 2];
        r.last_snow_type = [surface as i32; 2];
    });
    crate::soundsys_21::call_ssx_audio_system_start_board_base_loop(c, this, rider)?;
    crate::soundsys_16::call_ssx_audio_system_start_board_surface_loop(c, this, rider, surface)?;
    crate::soundsys_12::call_ssx_audio_system_start_board_edge_loop(c, this, rider, surface)?;
    Ok(())
}

fn a_ssx_audio_system_start_rider_board_loops(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_start_rider_board_loops)
}

fn e_ssx_audio_system_start_rider_board_loops(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_start_rider_board_loops(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- Rider timers / board loop stop. -----------------------------------------------------------

/// `void SSXAudioSystem_StopRiderSound(SSXAudioSystem* self, void* ptr)` (0x292ae8):
/// cancel the monitor instances with pointer `ptr` through the cBankMonitor vtable slot
/// `+0x20`, then cancel the callback key at `0x4a36a8`.
pub fn ssx_audio_system_kill_rider_timers(c: &mut Cpu, this: u32, ptr: u64) -> R<()> {
    let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let root = vbase(c, sys);
    let vt = rd32(c, root.wrapping_add(BANK_MONITOR_VTABLE));
    let obj = root.wrapping_add(BANK_MONITOR_OFFSET);
    let delta = c.lh(vt.wrapping_add(0x20)) as u32;
    let target = rd32(c, vt.wrapping_add(0x24));
    call_full(
        c,
        target,
        [sx(obj.wrapping_add(delta)) as u64, ptr, 0, 0, 0, 0, 0, 0],
    )?;
    let key = c.ld(KEY_STOP_5);
    let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let root = vbase(c, sys);
    call_full(
        c,
        MONITOR_DESTROY_ALL1,
        [
            sx(root.wrapping_add(BANK_MONITOR_OFFSET)) as u64,
            key,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

fn a_ssx_audio_system_kill_rider_timers(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_kill_rider_timers)
}

fn e_ssx_audio_system_kill_rider_timers(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_kill_rider_timers(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

/// `void SSXAudioSystem_StopBoardLoops(SSXAudioSystem* self)` (0x292b48): stop the
/// ambience loop, cancel six callback keys through `BANKMONITOR_DestroyAll1` and one
/// monitor callback key, stop the turbo handle when its reference count is positive, and
/// cancel the last two callback keys.
pub fn ssx_audio_system_stop_board_loops(c: &mut Cpu, this: u32) -> R<()> {
    call_ssx_audio_system_stop_ambience_loop(c, this)?;
    for key in [KEY_STOP_1, KEY_STOP_2, KEY_STOP_3, KEY_STOP_4] {
        bank_monitor_destroy_all1(c, this, key)?;
    }
    let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let root = vbase(c, sys);
    let key = c.ld(KEY_STOP_5);
    call_full(
        c,
        MONITOR_DESTROY_ALL1,
        [
            sx(root.wrapping_add(BANK_MONITOR_OFFSET)) as u64,
            key,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let refs = read_audio(c, this, |a| a.turbo_ref) as u32;
    if (refs as i32 as i64) > 0 {
        let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
        let root = vbase(c, sys);
        let handle = read_audio(c, this, |a| a.turbo_handle) as u32;
        crate::bank_lookup::call_bank_monitor_stop_handle(
            c,
            root.wrapping_add(BANK_MONITOR_OFFSET),
            handle,
            1,
            0,
        )?;
        with_audio(c, this, |a| a.turbo_ref = 0);
    }
    for key in [KEY_STOP_6, KEY_STOP_7] {
        bank_monitor_destroy_all1(c, this, key)?;
    }
    Ok(())
}

fn a_ssx_audio_system_stop_board_loops(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_stop_board_loops)
}

fn e_ssx_audio_system_stop_board_loops(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_stop_board_loops(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider air flag / listener tick / object loop. ---------------------------------------------

/// `void SSXAudioSystem_SetNeedLift(SSXAudioSystem* self, int i, int need_lift)` (0x294880):
/// store `need_lift` at `+0x59e8 + i*4` when `i < 6` (signed 64-bit).
pub fn ssx_audio_system_set_rider_air_flag(c: &mut Cpu, this: u32, index: u64, value: u32) {
    if (index as i64) < 6 {
        if (index as i64) >= 0 {
            with_audio(c, this, |a| a.need_lift[index as usize] = value as i32);
        } else {
            // A negative index lands before the array: guest bytes.
            let off = (index as u32).wrapping_shl(2);
            let at = this.wrapping_add(off);
            c.sw(at.wrapping_add(NEED_LIFT), value as u64);
        }
    }
}

fn a_ssx_audio_system_set_rider_air_flag(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_set_rider_air_flag)
}

fn e_ssx_audio_system_set_rider_air_flag(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_set_rider_air_flag(c, a.w(0), a.d(1), a.w(2));
    Ok(Out::VOID)
}

/// `void SSXAudioSystem_TickListener(SSXAudioSystem* self)` (0x294f48): call the primary
/// vtable slot 1 (`SFX_Play2D` at `+0xc`) on `self` with `(0, 0)`.
pub fn ssx_audio_system_tick_listener(c: &mut Cpu, this: u32) -> R<()> {
    let vt = rd32(c, this.wrapping_add(0x0c));
    let delta = c.lh(vt.wrapping_add(8)) as u32;
    let func = rd32(c, vt.wrapping_add(0x0c));
    gcall(c, func, [this.wrapping_add(delta), 0, 0])?;
    Ok(())
}

fn a_ssx_audio_system_tick_listener(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_tick_listener)
}

fn e_ssx_audio_system_tick_listener(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_tick_listener(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `void SSXAudioSystem_DetachSound(self, int id, int patch)` (0x297eb8): scan the 30
/// attached-sound entries; each entry with `used == 1`, matching id and patch has its
/// handle stopped through `BANKMONITOR_StopHandle` and its `used` flag cleared.
pub fn ssx_audio_system_stop_object_loop(c: &mut Cpu, this: u32, id: u64, patch: u64) -> R<()> {
    let mut slot = 0;
    let mut active = read_audio(c, this, |a| a.attached_sounds[slot].used);
    loop {
        if active == 1 {
            let (slot_id, slot_patch, handle) = read_audio(c, this, |a| {
                let s = &a.attached_sounds[slot];
                (sx(s.inst), sx(s.patch as u32), s.handle as u32)
            });
            if slot_id == id && slot_patch == patch {
                let sys = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
                let root = vbase(c, sys);
                crate::bank_lookup::call_bank_monitor_stop_handle(
                    c,
                    root.wrapping_add(BANK_MONITOR_OFFSET),
                    handle,
                    1,
                    0,
                )?;
                with_audio(c, this, |a| a.attached_sounds[slot].used = 0);
            }
        }
        slot += 1;
        if slot >= ATTACHED_COUNT {
            break;
        }
        active = read_audio(c, this, |a| a.attached_sounds[slot].used);
    }
    Ok(())
}

fn a_ssx_audio_system_stop_object_loop(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_stop_object_loop)
}

fn e_ssx_audio_system_stop_object_loop(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_stop_object_loop(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

// --- Adapters' shared tail helpers. ------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_GetChannelVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_channel_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00287920;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_channel_volume)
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
        let v = ssx_audio_system_get_channel_volume(c, x0, x1);
        c.f[0] = v.0;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StopAmbienceLoop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_stop_ambience_loop(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002913d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_stop_ambience_loop)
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
        let r = ssx_audio_system_stop_ambience_loop(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_RestartAllBoardLoops called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_restart_all_board_loops(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002929d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_restart_all_board_loops)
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
        if c.pc != 0x0029_29d8 {
            let pc = c.pc;
            c.jump_out(pc, 0x0029_29d8, 0x0029_2a4c);
            return;
        }
        let ra = c.g[RA][0];
        let r = ssx_audio_system_restart_all_board_loops(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MIDIBanks_BaseDtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_midi_banks_base_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028fea0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_midi_banks_base_dtor)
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
        let r = midi_banks_base_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetSurfaceSoundType called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_get_surface_sound_type(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00291710;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_get_surface_sound_type)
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
        if c.pc != 0x0029_1710 {
            let pc = c.pc;
            c.jump_out(pc, 0x0029_1710, 0x0029_17b8);
            return;
        }
        let ra = c.g[RA][0];
        let r = ssx_audio_get_surface_sound_type(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StartRiderBoardLoops called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_start_rider_board_loops(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00292a50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_start_rider_board_loops)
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
        let r = ssx_audio_system_start_rider_board_loops(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_KillRiderTimers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_kill_rider_timers(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00292ae8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_kill_rider_timers)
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
        let r = ssx_audio_system_kill_rider_timers(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_TickListener called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_tick_listener(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00294f48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_tick_listener)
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
        let r = ssx_audio_system_tick_listener(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StopBoardLoops called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_stop_board_loops(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00292b48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_stop_board_loops)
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
        let r = ssx_audio_system_stop_board_loops(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetFadeMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_set_fade_mode(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00287f00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_set_fade_mode)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = ssx_audio_system_set_fade_mode(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Audio_EvalCurve5 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_eval_curve5(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00290b58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_eval_curve5)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = audio_eval_curve5(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        c.f[0] = v.0;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetSurfaceBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_surface_bank(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002917b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_surface_bank)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = ssx_audio_system_get_surface_bank(ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_7920,
        a_ssx_audio_system_get_channel_volume,
        "SSXAudioSystem_GetChannelVolume",
    ),
    (
        0x0028_7f00,
        a_ssx_audio_system_set_fade_mode,
        "SSXAudioSystem_SetFadeMode",
    ),
    (0x0028_fea0, a_midi_banks_base_dtor, "MIDIBanks_BaseDtor"),
    (0x0029_0b58, a_audio_eval_curve5, "Audio_EvalCurve5"),
    (
        0x0029_0cc0,
        a_ssx_audio_system_play_sound,
        "SSXAudioSystem_PlaySound",
    ),
    (
        0x0029_0f58,
        a_ssx_audio_system_set_player_trick_score,
        "SSXAudioSystem_SetPlayerTrickScore",
    ),
    (
        0x0029_13d8,
        a_ssx_audio_system_stop_ambience_loop,
        "SSXAudioSystem_StopAmbienceLoop",
    ),
    (
        0x0029_1710,
        a_ssx_audio_get_surface_sound_type,
        "SSXAudioSystem_GetSurfaceSoundType",
    ),
    (
        0x0029_17b8,
        a_ssx_audio_system_get_surface_bank,
        "SSXAudioSystem_GetSurfaceBank",
    ),
    (
        0x0029_29d8,
        a_ssx_audio_system_restart_all_board_loops,
        "SSXAudioSystem_RestartAllBoardLoops",
    ),
    (
        0x0029_2a50,
        a_ssx_audio_system_start_rider_board_loops,
        "SSXAudioSystem_StartRiderBoardLoops",
    ),
    (
        0x0029_2ae8,
        a_ssx_audio_system_kill_rider_timers,
        "SSXAudioSystem_KillRiderTimers",
    ),
    (
        0x0029_2b48,
        a_ssx_audio_system_stop_board_loops,
        "SSXAudioSystem_StopBoardLoops",
    ),
    (
        0x0029_34d0,
        a_ssx_audio_get_surface_group,
        "SSXAudioSystem_GetSurfaceGroup",
    ),
    (
        0x0029_4880,
        a_ssx_audio_system_set_rider_air_flag,
        "SSXAudioSystem_SetRiderAirFlag",
    ),
    (
        0x0029_4f48,
        a_ssx_audio_system_tick_listener,
        "SSXAudioSystem_TickListener",
    ),
    (
        0x0029_7eb8,
        a_ssx_audio_system_stop_object_loop,
        "SSXAudioSystem_StopObjectLoop",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill, put_words};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    const GATE: u32 = DATA + 0x22e0;
    const MAGIC: u32 = 0x5e20_001f;
    const RESULT: u32 = DATA + 0x10000;

    const JOURNAL: u32 = DATA + 0x12000;
    const J_FADE_MASK: u32 = JOURNAL + 0x000;
    const J_FADE_GAIN: u32 = JOURNAL + 0x020;
    const J_EA_FREE: u32 = JOURNAL + 0x040;
    const J_BANK_DTOR: u32 = JOURNAL + 0x060;
    const J_SM_DTOR: u32 = JOURNAL + 0x080;
    const J_DELETE: u32 = JOURNAL + 0x0a0;
    const J_MEMSET: u32 = JOURNAL + 0x0c0;
    const J_GAIN_PTR: u32 = JOURNAL + 0x0e0;
    const J_PLAY_PUSHED: u32 = JOURNAL + 0x100;
    const J_FIND_RIDER: u32 = JOURNAL + 0x120;
    const J_LISTENER: u32 = JOURNAL + 0x140;
    const J_DESTROY_ALL1: u32 = JOURNAL + 0x160;
    const J_RIDER_STATE: u32 = JOURNAL + 0x180;
    const J_STOP_BOARD_LOOPS: u32 = JOURNAL + 0x1a0;
    const J_START_RIDER: u32 = JOURNAL + 0x1e0;
    const J_SURFACE_TYPE: u32 = JOURNAL + 0x200;
    const J_BASE_LOOP: u32 = JOURNAL + 0x220;
    const J_SURFACE_LOOP: u32 = JOURNAL + 0x240;
    const J_EDGE_LOOP: u32 = JOURNAL + 0x260;
    const J_DESTROY_PTR: u32 = JOURNAL + 0x280;
    const J_MONITOR_DESTROY1: u32 = JOURNAL + 0x2a0;
    const J_STOP_AMBIENCE: u32 = JOURNAL + 0x2c0;
    const J_STOP_HANDLE: u32 = JOURNAL + 0x2e0;
    const J_SFX_PLAY2D: u32 = JOURNAL + 0x300;

    const CFG_FADE_MASK: u32 = DATA + 0x13000;
    const CFG_FINDRIDER: u32 = DATA + 0x13040;
    const CFG_LISTENER: u32 = DATA + 0x13060;
    const CFG_RIDER_STATE: u32 = DATA + 0x13080;
    const CFG_SURFACE_ANS: u32 = DATA + 0x130c0;
    const CFG_GAIN: u32 = DATA + 0x130e0;
    const CFG_RACE_MAN: u32 = DATA + 0x130e8;

    const SURFACE_SOUND_HANDLERS: [u32; 21] = [
        0x0029_17a0,
        0x0029_17a0,
        0x0029_1770,
        0x0029_1768,
        0x0029_1768,
        0x0029_1778,
        0x0029_17a0,
        0x0029_17a0,
        0x0029_1780,
        0x0029_1780,
        0x0029_1788,
        0x0029_1790,
        0x0029_1798,
        0x0029_17a0,
        0x0029_1768,
        0x0029_17a0,
        0x0029_17a0,
        0x0029_17a0,
        0x0029_17a0,
        0x0029_1780,
        0x0029_17a0,
    ];
    const SURFACE_GROUP_HANDLERS: [u32; 9] = [
        0x0029_3524,
        0x0029_3514,
        0x0029_3514,
        0x0029_34fc,
        0x0029_351c,
        0x0029_351c,
        0x0029_351c,
        0x0029_351c,
        0x0029_351c,
    ];
    const RODATA_BANKSYS_SOUNDSYS: [u32; 8] = [
        0x0000_fff0,
        0,
        0x0000_fff0,
        0x0028_fea0,
        0,
        0x002a_df80,
        0,
        0,
    ];
    const RODATA_BANKSYS_BANKMANAGER: [u32; 14] = [
        0x0000_ffe8,
        0,
        0x0000_ffe8,
        0x0028_fea0,
        0,
        0x0028_beb8,
        0,
        0x0028_bee0,
        0,
        0x0028_bf10,
        0,
        0x0028_bf38,
        0,
        0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn gate_on(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn rec(c: &mut Cpu, slot: u32, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            let a = slot + 8 * i as u32;
            let p = c.bus.read64(a);
            c.bus.write64(a, p.rotate_left(5) ^ *v);
        }
    }

    macro_rules! gated {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if !gate_on($c) {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    gated!(
        fake_get_fade_mask,
        s07,
        OVERRIDE_00284BA0,
        f_00284ba0__generated,
        |c| {
            let a0 = c.g[A0][0];
            rec(c, J_FADE_MASK, &[a0]);
            let idx = ((a0 as u32) >> 4) & 3;
            let v = c.bus.read64(CFG_FADE_MASK + 8 * idx);
            answer(c, v);
        }
    );

    gated!(
        fake_set_fade_gain,
        s07,
        OVERRIDE_00287A10,
        f_00287a10__generated,
        |c| {
            rec(
                c,
                J_FADE_GAIN,
                &[c.g[A0][0], c.g[A1][0], c.f[12] as u64, c.f[13] as u64],
            );
            answer(c, 0);
        }
    );

    gated!(
        fake_ea_mem_free,
        s10,
        OVERRIDE_00317E98,
        f_00317e98__generated,
        |c| {
            rec(c, J_EA_FREE, &[c.g[A0][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_snd_bank_man_dtor,
        s07,
        OVERRIDE_0028BB10,
        f_0028bb10__generated,
        |c| {
            rec(c, J_BANK_DTOR, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_sound_manager_ref_dtor,
        s08,
        OVERRIDE_002ADEE8,
        f_002adee8__generated,
        |c| {
            rec(c, J_SM_DTOR, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_builtin_delete,
        s10,
        OVERRIDE_00317E50,
        f_00317e50__generated,
        |c| {
            rec(c, J_DELETE, &[c.g[A0][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_memset,
        s15,
        OVERRIDE_00416210,
        f_00416210__generated,
        |c| {
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            rec(c, J_MEMSET, &[a0 as u64, a1, a2]);
            let n = (a2 as u32).min(0x100);
            for i in 0..n {
                c.bus.write8(a0.wrapping_add(i), a1 as u8);
            }
            answer(c, sx(a0) as u64);
        }
    );

    gated!(
        fake_get_channel_gain_ptr,
        s07,
        OVERRIDE_00287968,
        f_00287968__generated,
        |c| {
            rec(c, J_GAIN_PTR, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
            let v = c.bus.read64(CFG_GAIN);
            answer(c, v);
        }
    );

    gated!(
        fake_audio_play_pushed_sound,
        s07,
        OVERRIDE_002906B8,
        f_002906b8__generated,
        |c| {
            rec(c, J_PLAY_PUSHED, &[c.g[A0][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_find_rider,
        s07,
        OVERRIDE_00285D98,
        f_00285d98__generated,
        |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            rec(c, J_FIND_RIDER, &[a0, a1]);
            let idx = (a1 as u32) & 1;
            let v = c.bus.read64(CFG_FINDRIDER + 8 * idx);
            answer(c, v);
        }
    );

    gated!(
        fake_get_listener_count,
        s07,
        OVERRIDE_00288CE8,
        f_00288ce8__generated,
        |c| {
            rec(c, J_LISTENER, &[c.g[A0][0]]);
            let v = c.bus.read64(CFG_LISTENER);
            answer(c, v);
        }
    );

    gated!(
        fake_destroy_all1,
        s08,
        OVERRIDE_002AD410,
        f_002ad410__generated,
        |c| {
            rec(c, J_DESTROY_ALL1, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_rider_get_main_state,
        s00,
        OVERRIDE_0011FE98,
        f_0011fe98__generated,
        |c| {
            let a0 = c.g[A0][0];
            rec(c, J_RIDER_STATE, &[a0]);
            let idx = ((a0 as u32) >> 4) & 3;
            let v = c.bus.read64(CFG_RIDER_STATE + 8 * idx);
            answer(c, v);
        }
    );

    gated!(
        fake_stop_board_loops,
        s07,
        OVERRIDE_00292B48,
        f_00292b48__generated,
        |c| {
            rec(c, J_STOP_BOARD_LOOPS, &[c.g[A0][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_get_race_man,
        s07,
        OVERRIDE_0028B1D8,
        f_0028b1d8__generated,
        |c| {
            let p = c.bus.read32(CFG_RACE_MAN);
            answer(c, sx(p) as u64);
        }
    );

    gated!(
        fake_start_rider_board_loops,
        s07,
        OVERRIDE_00292A50,
        f_00292a50__generated,
        |c| {
            rec(c, J_START_RIDER, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_get_surface_sound_type,
        s07,
        OVERRIDE_00291710,
        f_00291710__generated,
        |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            rec(c, J_SURFACE_TYPE, &[a0, a1]);
            let idx = (((a0 as u32) >> 4) ^ ((a1 as u32) >> 5)) & 3;
            let v = c.bus.read32(CFG_SURFACE_ANS + 4 * idx);
            answer(c, sx(v) as u64);
        }
    );

    gated!(
        fake_start_board_base_loop,
        s07,
        OVERRIDE_002917D0,
        f_002917d0__generated,
        |c| {
            rec(c, J_BASE_LOOP, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_start_board_surface_loop,
        s07,
        OVERRIDE_00291C88,
        f_00291c88__generated,
        |c| {
            rec(c, J_SURFACE_LOOP, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_start_board_edge_loop,
        s07,
        OVERRIDE_00292508,
        f_00292508__generated,
        |c| {
            rec(c, J_EDGE_LOOP, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_destroy_all_with_ptr,
        s08,
        OVERRIDE_002AD4D8,
        f_002ad4d8__generated,
        |c| {
            rec(c, J_DESTROY_PTR, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_monitor_destroy_all1,
        s08,
        OVERRIDE_002ADDE0,
        f_002adde0__generated,
        |c| {
            rec(c, J_MONITOR_DESTROY1, &[c.g[A0][0], c.g[A1][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_stop_ambience_loop,
        s07,
        OVERRIDE_002913D8,
        f_002913d8__generated,
        |c| {
            rec(c, J_STOP_AMBIENCE, &[c.g[A0][0]]);
            answer(c, 0);
        }
    );

    gated!(
        fake_stop_handle,
        s08,
        OVERRIDE_002AD5F0,
        f_002ad5f0__generated,
        |c| {
            rec(
                c,
                J_STOP_HANDLE,
                &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.f[12] as u64],
            );
            answer(c, 0);
        }
    );

    gated!(
        fake_sfx_play2d,
        s08,
        OVERRIDE_002BA6B0,
        f_002ba6b0__generated,
        |c| {
            rec(c, J_SFX_PLAY2D, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
            answer(c, 0);
        }
    );

    macro_rules! hook_all {
        ($($name:ident, $shard:ident, $slot:ident;)*) => {
            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    hook_all! {
        fake_get_fade_mask, s07, OVERRIDE_00284BA0;
        fake_set_fade_gain, s07, OVERRIDE_00287A10;
        fake_ea_mem_free, s10, OVERRIDE_00317E98;
        fake_snd_bank_man_dtor, s07, OVERRIDE_0028BB10;
        fake_sound_manager_ref_dtor, s08, OVERRIDE_002ADEE8;
        fake_builtin_delete, s10, OVERRIDE_00317E50;
        fake_memset, s15, OVERRIDE_00416210;
        fake_get_channel_gain_ptr, s07, OVERRIDE_00287968;
        fake_audio_play_pushed_sound, s07, OVERRIDE_002906B8;
        fake_find_rider, s07, OVERRIDE_00285D98;
        fake_get_listener_count, s07, OVERRIDE_00288CE8;
        fake_destroy_all1, s08, OVERRIDE_002AD410;
        fake_rider_get_main_state, s00, OVERRIDE_0011FE98;
        fake_stop_board_loops, s07, OVERRIDE_00292B48;
        fake_get_race_man, s07, OVERRIDE_0028B1D8;
        fake_start_rider_board_loops, s07, OVERRIDE_00292A50;
        fake_get_surface_sound_type, s07, OVERRIDE_00291710;
        fake_start_board_base_loop, s07, OVERRIDE_002917D0;
        fake_start_board_surface_loop, s07, OVERRIDE_00291C88;
        fake_start_board_edge_loop, s07, OVERRIDE_00292508;
        fake_destroy_all_with_ptr, s08, OVERRIDE_002AD4D8;
        fake_monitor_destroy_all1, s08, OVERRIDE_002ADDE0;
        fake_stop_ambience_loop, s07, OVERRIDE_002913D8;
        fake_stop_handle, s08, OVERRIDE_002AD5F0;
        fake_sfx_play2d, s08, OVERRIDE_002BA6B0;
    }

    /// Adopt the virtual-base words at `words` (their blocks made stale) on about half the
    /// seeds, after every raw write of the fixture; the generated side gets them written back.
    fn adopt_vbases(c: &mut Cpu, seed: u32, words: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for (i, &at) in words.iter().enumerate() {
                if !words[..i].contains(&at) {
                    crate::difftest::adopt_stale::<VbPtr>(c, at);
                }
            }
        }
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.g[RA][0] = sx(0x0040_0000 + 8 * (seed & 0x1ff));
        c.pc = entry;
        arm(c);
        for i in 0..0x100u32 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        r
    }

    fn run_at(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = base(c, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! pair_f0 {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write32(RESULT, c.f[0]);
            }
        };
    }

    macro_rules! pair_v0_64 {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- SSXAudioSystem_GetChannelVolume -------------------------------------------------------
    // Leaf: reads one float from +0x62bc + channel*0x10; input high word of a1 is ignored.

    pair_f0!(
        new_get_channel_volume,
        a_ssx_audio_system_get_channel_volume
    );

    #[test]
    fn ssx_audio_system_get_channel_volume_boundary() {
        run_at(new_get_channel_volume, 0x0028_7920, 40, &|c, r, seed| {
            let this = DATA + 0x20000;
            let channel = seed % 8;
            for i in 0..8u32 {
                put32(c, this + i * 0x10 + CHANNEL_VOLUME_BASE, r.next_u32());
            }
            c.g[A0][0] = sx(this);
            let high = if seed & 1 == 0 {
                0
            } else {
                0x1234_0000_0000u64
            };
            c.g[A1][0] = high | channel as u64;
        });
    }

    // --- SSXAudioSystem_SetFadeMode ------------------------------------------------------------
    // Branches: mode == 3 with stream-ducked 0 (early return) and nonzero (GetFadeMask,
    // SetFadeGain with f12=1 and f13=old f12, store scale/mode/0); mode != 3 (including
    // high-word and 0xffffffff values) with stream-ducked nonzero (early return) and 0
    // (GetFadeMask(mode), SetFadeGain with swapped f12/f13, store scale/mode/1/0).

    #[test]
    fn ssx_audio_system_set_fade_mode_boundary() {
        run_at(
            a_ssx_audio_system_set_fade_mode,
            0x0028_7f00,
            96,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                for i in 0..4u32 {
                    let high = 0x2000_0000u64 + ((seed * 0x200 + i) as u64);
                    let low = r.next_u32() as u64;
                    put64(c, CFG_FADE_MASK + 8 * i, (high << 32) | low);
                }
                fill(c, r, this, 0x6400 / 4);
                let modes = [
                    0u64,
                    1,
                    2,
                    0x0000_0001_0000_0000,
                    0x0000_0001_0000_0003,
                    0xffff_ffff_ffff_ffff,
                ];
                let (mode, ducked) = match seed % 4 {
                    0 => (3u64, 0u32),
                    1 => (3u64, 1u32),
                    2 => (modes[((seed / 4) as usize) % modes.len()], 1u32),
                    _ => (modes[((seed / 4) as usize) % modes.len()], 0u32),
                };
                put32(c, this + DUCK_STREAM, ((seed * 3 + 1) | 0x100) as u32);
                put32(c, this + DUCK_SCALE, r.next_u32());
                put32(c, this + STREAM_IS_DUCKED, ducked);
                put32(c, this + DUCKED_STREAM_STARTED, r.next_u32());
                c.g[A0][0] = sx(this);
                c.g[A1][0] = mode;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- MIDIBanks_BaseDtor --------------------------------------------------------------------
    // Branches: flags == 0 (stack vtable copies and re-based pointers) and flags != 0
    // (including high-word-only nonzero; direct vtable stores); bank array +4 / +8 null and
    // non-null (EA_Mem_free); flags bit 2 (SndBankMan_dtor, sound-manager ref dtor) and bit
    // 1 (builtin delete); the gp+0x574 global is cleared on both bit-2 paths.

    #[test]
    fn midi_banks_base_dtor_boundary() {
        run_at(a_midi_banks_base_dtor, 0x0028_fea0, 64, &|c, r, seed| {
            put_words(c, VT_BANKSYS_SOUNDSYS, &RODATA_BANKSYS_SOUNDSYS);
            put_words(c, VT_BANKSYS_BANKMANAGER, &RODATA_BANKSYS_BANKMANAGER);
            let banks = DATA + 0x20000;
            let owner = DATA + 0x21000;
            let sub = DATA + 0x22000;
            fill(c, r, banks, 0x100 / 4);
            fill(c, r, owner, 0xac0 / 4);
            fill(c, r, sub, 0x100 / 4);
            put32(c, banks, owner);
            let ptr4 = if seed % 3 == 0 { 0 } else { DATA + 0x23000 };
            let ptr8 = if seed % 5 == 0 { 0 } else { DATA + 0x23100 };
            put32(c, banks + 4, ptr4);
            put32(c, banks + 8, ptr8);
            put32(c, owner + BANK_MONITOR_OFFSET, sub);
            put32(c, owner + BANK_MONITOR_VTABLE, DATA + 0x24000);
            put32(c, owner + 0x1d4, DATA + 0x24100);
            put32(c, sub + 4, DATA + 0x24200);
            let flags = match seed % 8 {
                0 => 0u64,
                1 => 1u64,
                2 => 2u64,
                3 => 3u64,
                4 => 0x0000_0001_0000_0000u64,
                5 => 0x0000_0001_0000_0003u64,
                6 => 0xffff_ffff_ffff_fffeu64,
                _ => 0xffff_ffff_ffff_ffffu64,
            };
            c.g[A0][0] = sx(banks);
            c.g[A1][0] = flags;
            adopt_vbases(c, seed, &[banks, owner + BANK_MONITOR_OFFSET]);
        });
    }

    // --- Audio_EvalCurve5 ----------------------------------------------------------------------
    // Branches: interpolation in each of the four segments, below the first key (y[0]),
    // at/above the last key (y[4]), and a large positive bit pattern (y[4]). The trailing
    // `0.0` arm needs an inconsistent table re-read (no fixed curve reaches it).

    pair_f0!(new_audio_eval_curve5, a_audio_eval_curve5);

    #[test]
    fn audio_eval_curve5_boundary() {
        run_at(new_audio_eval_curve5, 0x0029_0b58, 120, &|c, r, seed| {
            let table = DATA + 0x20000;
            let keys = [
                0xc000_0000u32,
                0xbf00_0000,
                0x0000_0000,
                0x3fc0_0000,
                0x4080_0000,
            ];
            for (i, k) in keys.iter().enumerate() {
                put32(c, table + 4 * i as u32, *k);
                put32(c, table + 0x14 + 4 * i as u32, r.edge_f32());
            }
            let xs = [
                0xbf80_0000u32,
                0xbe80_0000,
                0x3f00_0000,
                0x4020_0000,
                0xc040_0000,
                0x40a0_0000,
                0x3fc0_0000,
                0x7fc0_0000,
            ];
            c.g[A0][0] = sx(table);
            c.f[12] = xs[(seed as usize) % xs.len()];
        });
    }

    // --- SSXAudioSystem_PlaySound --------------------------------------------------------------
    // Straight-line push: records the new ring index, copies the unaligned 0x18-byte record,
    // zeroes the 0x1fc index table and option arrays, calls memset, resolves the gain pointer,
    // stores it in the monitor's gain array and plays the pushed sound.

    #[test]
    fn ssx_audio_system_play_sound_boundary() {
        run_at(
            a_ssx_audio_system_play_sound,
            0x0029_0cc0,
            48,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let s0 = DATA + 0x21000;
                let s1 = s0 + BANK_MONITOR_OFFSET;
                let sys = DATA + 0x26000;
                let root = DATA + 0x27000;
                fill(c, r, this, 0x200 / 4);
                fill(c, r, s0, 0x400 / 4);
                fill(c, r, sys, 0x100 / 4);
                fill(c, r, root, 0x400 / 4);
                put32(c, s0 + OPTS_CURRENT, seed % 4);
                let ptrs = [
                    (RING_328, DATA + 0x29000),
                    (RING_338, DATA + 0x29100),
                    (RING_33C, DATA + 0x29200),
                    (RING_360, DATA + 0x29300),
                    (RING_364, DATA + 0x29400),
                    (RING_368, DATA + 0x29500),
                    (RING_36C, DATA + 0x29600),
                    (RING_370, DATA + 0x29700),
                    (RING_374, DATA + 0x29800),
                    (RING_378, DATA + 0x29900),
                    (RING_37C, DATA + 0x29a00),
                    (RING_380, DATA + 0x29b00),
                    (RING_384, DATA + 0x29c00),
                ];
                for (off, ptr) in ptrs {
                    put32(c, s1 + off, ptr);
                    fill(c, r, ptr, 0x40 / 4);
                }
                let base20 = DATA + 0x2a000;
                put32(c, s1 + RING_BASE, base20);
                fill(c, r, base20, 0x100 / 4);
                put32(c, this, s0);
                put32(c, this + 4, DATA + 0x2b000);
                put32(c, this + 8, DATA + 0x2b100);
                fill(c, r, DATA + 0x2b000, 0x40 / 4);
                fill(c, r, DATA + 0x2b100, 0x40 / 4);
                put32(c, this + AUDIO_MUSIC_BASE, sys);
                put32(c, sys, root);
                put32(c, root + OPTS_CURRENT, seed % 3);
                put32(c, root + GAIN_INDEX, DATA + 0x2b200);
                fill(c, r, DATA + 0x2b200, 0x40 / 4);
                let gain = ((0x2000_0000u64 + seed as u64) << 32) | r.next_u32() as u64;
                put64(c, CFG_GAIN, gain);
                c.g[A0][0] = sx(this);
                let high1 = if seed & 1 == 0 {
                    0
                } else {
                    0x2000_0000_0000u64
                };
                let high2 = if seed & 2 == 0 {
                    0
                } else {
                    0x3000_0000_0000u64
                };
                c.g[A1][0] = high1 | (r.next_u32() as u64 & 0xffff);
                c.g[A2][0] = high2 | (r.next_u32() as u64 & 0xffff);
                adopt_vbases(c, seed, &[this, this + AUDIO_MUSIC_BASE, sys]);
            },
        );
    }

    // --- SSXAudioSystem_SetPlayerTrickScore ----------------------------------------------------
    // Branches: first FindRider equal (store +0x6074); unequal with listener count != 2
    // (including high-word-nonzero 2; no store); count == 2 with second FindRider equal
    // (store +0x6078) and unequal (no store).

    #[test]
    fn ssx_audio_system_set_player_trick_score_boundary() {
        run_at(
            a_ssx_audio_system_set_player_trick_score,
            0x0029_0f58,
            80,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                fill(c, r, this, 0x6400 / 4);
                let rider = 0x2000_0000_0000_0000u64 | r.next_u32() as u64;
                let other = rider ^ 1;
                let (a0, a1, listener) = match seed % 4 {
                    0 => (rider, other, r.next_u32() as u64),
                    1 => (other, other, 0x2000_0000_0000_0002u64),
                    2 => (other, rider, 2u64),
                    _ => (other, other, 2u64),
                };
                put64(c, CFG_FINDRIDER, a0);
                put64(c, CFG_FINDRIDER + 8, a1);
                put64(c, CFG_LISTENER, listener);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = rider;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- SSXAudioSystem_StopAmbienceLoop -------------------------------------------------------
    // One vtable call (+0x18 slot, delta signed) with the full 64-bit key from 0x4a3680,
    // then clears +0x5834 and +0x5830.

    #[test]
    fn ssx_audio_system_stop_ambience_loop_boundary() {
        run_at(
            a_ssx_audio_system_stop_ambience_loop,
            0x0029_13d8,
            32,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let sys = DATA + 0x26000;
                let root = DATA + 0x27000;
                let vt = DATA + 0x28000;
                fill(c, r, this, 0x5900 / 4);
                fill(c, r, root, 0x1000 / 4);
                fill(c, r, vt, 0x40 / 4);
                put32(c, this + AUDIO_MUSIC_BASE, sys);
                put32(c, sys, root);
                put32(c, root + BANK_MONITOR_VTABLE, vt);
                let delta = ((seed % 9) as i32 - 4) * 0x10;
                c.bus.write16(vt + 0x18, delta as u16);
                put32(c, vt + 0x1c, 0x002a_d410);
                put64(
                    c,
                    KEY_END_WIND,
                    ((0x2000_0000u64 + seed as u64 * 3) << 32) | (0x1234_0000u64 + seed as u64),
                );
                c.g[A0][0] = sx(this);
                adopt_vbases(c, seed, &[this + AUDIO_MUSIC_BASE, sys]);
            },
        );
    }

    // --- SSXAudioSystem_GetSurfaceSoundType ----------------------------------------------------
    // Branches: main state 4 (rail type from sys+0x598c) and != 4 (including low-word 4
    // with high garbage; rider surface at +0x438); all eight sound-type handler results and
    // out-of-range ids.

    pair_v0_64!(
        new_get_surface_sound_type,
        a_ssx_audio_get_surface_sound_type
    );

    #[test]
    fn ssx_audio_get_surface_sound_type_boundary() {
        run_at(
            new_get_surface_sound_type,
            0x0029_1710,
            160,
            &|c, r, seed| {
                put_words(c, SURFACE_SOUND_TABLE, &SURFACE_SOUND_HANDLERS);
                let sys = DATA + 0x20000;
                let rider = DATA + 0x21000 + 0x10 * (seed % 4);
                fill(c, r, sys, 0x100 / 4);
                fill(c, r, rider, 0x100 / 4);
                let ridx = ((rider & 0xffff) >> 4) & 3;
                for i in 0..4u32 {
                    put64(
                        c,
                        CFG_RIDER_STATE + 8 * i,
                        0x2000_0000_0000_0000u64 | r.next_u32() as u64,
                    );
                }
                let state = match (seed / 4) % 4 {
                    0 | 1 => 4u64,
                    2 => 0x2000_0000_0000_0004u64,
                    _ => 0x2000_0000_0000_0007u64,
                };
                put64(c, CFG_RIDER_STATE + 8 * ridx, state);
                let ids = [
                    0xffff_ffffu32,
                    0x0000_0002,
                    0x0000_0001,
                    0x0000_0004,
                    0x0000_000a,
                    0x0000_0009,
                    0x0000_0007,
                    0x0000_000b,
                    0x0000_0014,
                    0x7fff_ffff,
                ];
                let id = ids[((seed / 16) as usize) % ids.len()];
                if state == 4 {
                    put32(c, sys + RAIL_TYPE, id);
                    put32(c, rider + 0x438, 0x0000_000a);
                } else {
                    put32(c, rider + 0x438, id);
                    put32(c, sys + RAIL_TYPE, 0x0000_000a);
                }
                let high = if seed % 2 == 0 {
                    0u64
                } else {
                    0x1234_5678_0000_0000u64
                };
                c.g[A0][0] = sx(sys);
                c.g[A1][0] = high | rider as u64;
            },
        );
    }

    // --- SSXAudioSystem_GetSurfaceBank ---------------------------------------------------------
    // Leaf: signed 64-bit compare `3 < surface_type`; low-only, high-word and negative values.

    pair_v0_64!(new_get_surface_bank, a_ssx_audio_system_get_surface_bank);

    #[test]
    fn ssx_audio_system_get_surface_bank_boundary() {
        run_at(new_get_surface_bank, 0x0029_17b8, 40, &|c, r, seed| {
            let vals = [
                0u64,
                3,
                4,
                0xffff_ffff,
                0x0000_0001_0000_0000,
                0xffff_ffff_0000_0000,
                0xffff_ffff_ffff_ffff,
                ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            ];
            c.g[A1][0] = vals[(seed as usize) % vals.len()];
        });
    }

    // --- SSXAudioSystem_RestartAllBoardLoops ---------------------------------------------------
    // Branches: race rider count 0 (no rider loop), 1, 2, 3 (repeated GetRaceMan and
    // StartRiderBoardLoops with the race rider pointers) and -1 (signed count, no loop).

    #[test]
    fn ssx_audio_system_restart_all_board_loops_boundary() {
        run_at(
            a_ssx_audio_system_restart_all_board_loops,
            0x0029_29d8,
            48,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let race = DATA + 0x26000;
                fill(c, r, this, 0x5900 / 4);
                fill(c, r, race, 0x100 / 4);
                let count: i32 = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => -1,
                };
                put32(c, race + 0x78, count as u32);
                for i in 0..4u32 {
                    put32(c, race + 0x28 + 4 * i, 0x30000 + i + (seed & 3));
                }
                put32(c, CFG_RACE_MAN, race);
                c.g[A0][0] = sx(this);
            },
        );
    }

    // --- SSXAudioSystem_StartRiderBoardLoops ---------------------------------------------------
    // Stores main state at +0x760/+0x764 and surface type at +0x768/+0x76c, then calls the
    // base, surface and edge loop starters (the last two with the surface type in a2).

    #[test]
    fn ssx_audio_system_start_rider_board_loops_boundary() {
        run_at(
            a_ssx_audio_system_start_rider_board_loops,
            0x0029_2a50,
            64,
            &|c, r, _seed| {
                let sys = DATA + 0x20000;
                let rider = DATA + 0x21000;
                fill(c, r, sys, 0x100 / 4);
                fill(c, r, rider, 0x800 / 4);
                let ridx = ((rider & 0xffff) >> 4) & 3;
                for i in 0..4u32 {
                    put64(
                        c,
                        CFG_RIDER_STATE + 8 * i,
                        0x2000_0000_0000_0000u64 | r.next_u32() as u64,
                    );
                }
                put64(
                    c,
                    CFG_RIDER_STATE + 8 * ridx,
                    0x2000_0000_0000_0000u64 | r.next_u32() as u64,
                );
                for i in 0..4u32 {
                    put32(c, CFG_SURFACE_ANS + 4 * i, r.next_u32());
                }
                c.g[A0][0] = sx(sys);
                c.g[A1][0] = sx(rider);
            },
        );
    }

    // --- SSXAudioSystem_KillRiderTimers / StopRiderSound ---------------------------------------
    // Vtable slot +0x20 (delta signed) called with the incoming full 64-bit pointer in a1,
    // then the direct monitor callback cancel with the full 64-bit key from 0x4a36a8.

    #[test]
    fn ssx_audio_system_kill_rider_timers_boundary() {
        run_at(
            a_ssx_audio_system_kill_rider_timers,
            0x0029_2ae8,
            32,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let sys = DATA + 0x21000;
                let root = DATA + 0x22000;
                let vt = DATA + 0x23000;
                fill(c, r, this, 0x100 / 4);
                fill(c, r, root, 0xac0 / 4);
                fill(c, r, vt, 0x40 / 4);
                put32(c, this + AUDIO_MUSIC_BASE, sys);
                put32(c, sys, root);
                put32(c, root + BANK_MONITOR_VTABLE, vt);
                let delta = ((seed % 9) as i32 - 4) * 0x10;
                c.bus.write16(vt + 0x20, delta as u16);
                put32(c, vt + 0x24, 0x002a_d4d8);
                put64(
                    c,
                    KEY_STOP_5,
                    ((0x2000_0000u64 + seed as u64) << 32) | (0x5678_0000u64 + seed as u64),
                );
                let high = if seed & 1 == 0 {
                    0u64
                } else {
                    0x1800_0000_0000_0000u64
                };
                c.g[A0][0] = sx(this);
                c.g[A1][0] = high | (0x0000_8000 + seed as u64);
                adopt_vbases(c, seed, &[this + AUDIO_MUSIC_BASE, sys]);
            },
        );
    }

    // --- SSXAudioSystem_StopBoardLoops ---------------------------------------------------------
    // Branches: turbo reference count 0, -1 and 0x80000000 (signed <= 0, skip) and 1, 5
    // (positive: StopHandle with handle, type 1 and f12 = 0, then clear the ref count);
    // six vtable DestroyAll1 calls and the direct monitor callback cancel with full 64-bit
    // keys.

    #[test]
    fn ssx_audio_system_stop_board_loops_boundary() {
        run_at(
            a_ssx_audio_system_stop_board_loops,
            0x0029_2b48,
            60,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let sys = DATA + 0x26000;
                let root = DATA + 0x27000;
                let vt = DATA + 0x28000;
                fill(c, r, this, 0x5a00 / 4);
                fill(c, r, root, 0xb00 / 4);
                fill(c, r, vt, 0x40 / 4);
                put32(c, this + AUDIO_MUSIC_BASE, sys);
                put32(c, sys, root);
                put32(c, root + BANK_MONITOR_VTABLE, vt);
                let delta = ((seed % 9) as i32 - 4) * 0x10;
                c.bus.write16(vt + 0x18, delta as u16);
                put32(c, vt + 0x1c, 0x002a_d410);
                let turbo = [0u32, 0xffff_ffff, 1, 5, 0x8000_0000][(seed as usize) % 5];
                put32(c, this + TURBO_REF, turbo);
                put32(c, this + TURBO_HANDLE, r.next_u32());
                let keys = [
                    KEY_STOP_1, KEY_STOP_2, KEY_STOP_3, KEY_STOP_4, KEY_STOP_5, KEY_STOP_6,
                    KEY_STOP_7,
                ];
                for (i, key) in keys.iter().enumerate() {
                    let full = ((0x2000_0000u64 + seed as u64 * 7 + i as u64) << 32)
                        | (0x1234_0000u64 + i as u64 * 0x111 + seed as u64);
                    put64(c, *key, full);
                }
                c.g[A0][0] = sx(this);
                adopt_vbases(c, seed, &[this + AUDIO_MUSIC_BASE, sys]);
            },
        );
    }

    // --- SSXAudioSystem_GetSurfaceGroup --------------------------------------------------------
    // Branches: group 3 dispatch (main state 4 -> 2, high-word-nonzero 4 -> 0, other -> 0),
    // table handler results 0/1/2, out-of-range low ids, high-word and negative group ids.

    pair_v0_64!(new_get_surface_group, a_ssx_audio_get_surface_group);

    #[test]
    fn ssx_audio_get_surface_group_boundary() {
        run_at(new_get_surface_group, 0x0029_34d0, 144, &|c, r, seed| {
            put_words(c, SURFACE_GROUP_TABLE, &SURFACE_GROUP_HANDLERS);
            let sys = DATA + 0x20000;
            let rider = DATA + 0x21000 + 0x10 * (seed % 4);
            fill(c, r, sys, 0x100 / 4);
            fill(c, r, rider, 0x100 / 4);
            let ridx = ((rider & 0xffff) >> 4) & 3;
            for i in 0..4u32 {
                put64(
                    c,
                    CFG_RIDER_STATE + 8 * i,
                    0x2000_0000_0000_0000u64 | r.next_u32() as u64,
                );
            }
            let state = match (seed / 12) % 4 {
                0 | 1 => 4u64,
                2 => 0x2000_0000_0000_0004u64,
                _ => 0x2000_0000_0000_0009u64,
            };
            put64(c, CFG_RIDER_STATE + 8 * ridx, state);
            let group: u64 = match seed % 12 {
                0 | 1 | 2 | 3 => 3,
                4 => 0,
                5 => 1,
                6 => 2,
                7 => 4,
                8 => 9,
                9 => 0x100,
                10 => 0x0000_0001_0000_0000,
                _ => {
                    if seed % 2 == 0 {
                        0xffff_ffff_ffff_ffff
                    } else {
                        0x0000_0001_0000_0003
                    }
                }
            };
            let high = if seed & 0x20 != 0 {
                0x3000_0000_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = sx(sys);
            c.g[A1][0] = group;
            c.g[A2][0] = high | rider as u64;
        });
    }

    // --- SSXAudioSystem_SetRiderAirFlag --------------------------------------------------------
    // Leaf: signed 64-bit `index < 6` (including negative full-64 values whose low word
    // wraps the destination address); stores the low word of a2 at +0x59e8 + (index<<2).

    #[test]
    fn ssx_audio_system_set_rider_air_flag_boundary() {
        run_at(
            a_ssx_audio_system_set_rider_air_flag,
            0x0029_4880,
            120,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                fill(c, r, this, 0x5a00 / 4);
                let indices = [
                    0u64,
                    5,
                    6,
                    0xffff_ffff_ffff_ffff,
                    0x0000_0001_0000_0000,
                    0xffff_ffff_0000_0000,
                    0x0000_0001_0000_0002,
                    0xffff_ffff_ffff_fffe,
                    5,
                    0x7fff_ffff_ffff_ffff,
                ];
                c.g[A0][0] = sx(this);
                c.g[A1][0] = indices[(seed as usize) % indices.len()];
                c.g[A2][0] = 0x2000_0000_0000_0000u64 | r.next_u32() as u64;
            },
        );
    }

    // --- SSXAudioSystem_TickListener -----------------------------------------------------------
    // Vtable slot 1 (+8/+0xc) called with adjusted this and a1 = a2 = 0; signed delta.

    #[test]
    fn ssx_audio_system_tick_listener_boundary() {
        run_at(
            a_ssx_audio_system_tick_listener,
            0x0029_4f48,
            48,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let vt = DATA + 0x21000;
                fill(c, r, this, 0x100 / 4);
                fill(c, r, vt, 0x40 / 4);
                put32(c, this + 0x0c, vt);
                let delta = ((seed % 9) as i32 - 4) * 0x10;
                c.bus.write16(vt + 8, delta as u16);
                put32(c, vt + 0x0c, 0x002b_a6b0);
                c.g[A0][0] = sx(this);
            },
        );
    }

    // --- SSXAudioSystem_StopObjectLoop ---------------------------------------------------------
    // Branches: 30-slot scan (used != 1 skipped; matching id and patch stop the handle and
    // clear used; for case 0 two slots match). Case 1 has a high-word-nonzero id, case 2 a
    // high-word-nonzero patch (64-bit compares fail despite matching low words), case 3 has
    // no used == 1 slots.

    #[test]
    fn ssx_audio_system_stop_object_loop_boundary() {
        run_at(
            a_ssx_audio_system_stop_object_loop,
            0x0029_7eb8,
            80,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let sys = DATA + 0x26000;
                let root = DATA + 0x26100;
                fill(c, r, this, 0x6000 / 4);
                fill(c, r, root, 0x400 / 4);
                put32(c, this + AUDIO_MUSIC_BASE, sys);
                put32(c, sys, root);
                let case = seed % 4;
                let a1_word = ((seed / 4) % 5) as u32;
                let a2_word = ((seed / 12) % 4) as u32;
                let a1_full = match case {
                    1 => 0x2000_0000_0000_0000u64 | a1_word as u64,
                    _ => a1_word as u64,
                };
                let a2_full = match case {
                    2 => 0x2000_0000_0000_0000u64 | a2_word as u64,
                    _ => a2_word as u64,
                };
                let hit1 = seed % 30;
                let hit2 = (seed + 7) % 30;
                let id_bad = (seed + 1) % 30;
                let patch_bad = (seed + 2) % 30;
                for i in 0..30u32 {
                    let used = if case == 3 {
                        0
                    } else if i == hit1 || i == hit2 {
                        1
                    } else if i == id_bad || i == patch_bad {
                        1
                    } else if (seed + i) % 2 == 0 {
                        2
                    } else {
                        0
                    };
                    let id_word = if i == id_bad { a1_word ^ 1 } else { a1_word };
                    let patch_word = if i == patch_bad { a2_word ^ 1 } else { a2_word };
                    let addr = this + ATTACHED_SOUNDS + i * ATTACHED_STRIDE;
                    put32(c, addr + ATTACH_USED, used);
                    put32(c, addr + ATTACH_ID, id_word);
                    put32(c, addr + ATTACH_PATCH, patch_word);
                    put32(c, addr + ATTACH_HANDLE, r.next_u32());
                }
                c.g[A0][0] = sx(this);
                c.g[A1][0] = a1_full;
                c.g[A2][0] = a2_full;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                adopt_vbases(c, seed, &[this + AUDIO_MUSIC_BASE, sys]);
            },
        );
    }
}
