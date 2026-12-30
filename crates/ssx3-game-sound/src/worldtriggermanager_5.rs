//! `worldtriggermanager_5` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-worldtriggermanager-5`):
//! `WorldTriggerInstance_Update` (0x002b4c38), the per-frame update of one active world sound
//! trigger.
//!
//! The trigger's `GetTriggerInfo` out-record (bank, sample, deferred) is a Rust value from the
//! owned-result core `trigger_to_patch_value` (`worldtriggermanager`), `WorldTrigger_IsType5` is
//! its `world_trigger_is_type5` core and the bank loader is `soundsys_23`'s
//! `load_trigger_bank_core`: no private guest-stack scratch is lent to a register-level callee
//! any more.
//!
//! The world trigger instance, the trigger manager (`gp+0x21e4`) and the audio system/queue
//! structures stay in guest RAM at their addresses and layout because other areas are still
//! register-level; fields are accessed through named offsets. The audio system's virtual-base
//! words (`+0` and `+0x118`) are typed words of `ssx3_game_base::vbase`. Every other callee
//! stays a `gcall` by address so the call log matches the twin (including the `.lit4` fade word
//! `gp-0x4548` copied into `f12` before `BankMonitor_StopHandle`). The volume scaling
//! `(int)(volume * 127)` uses `FpuF32` in the exact PS2 FPU operation order.
//!
//! Not reproduced on purpose: cycle charges, the old stack frame and saved registers, the `v0`
//! leftover of a void function, stale argument registers for callees that do not read them, and
//! FPU scratch residue (`f0`, `f1`, `f2`). Kernel services: none.

use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::sound_state::{BankMonitorInstance, WorldTriggerInstance};
use crate::soundsys_23::load_trigger_bank_core;
use crate::worldtriggermanager::{trigger_to_patch_value, world_trigger_is_type5};
use ssx3_ee_rt::Cpu;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    SND_PLAY_OPTS, SsxAudio, read_audio, read_audio_base, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const GET_NAME: u32 = 0x002b_5878;

// --- Guest layouts. ----------------------------------------------------------------------------

/// `WorldTriggerInstance` fields read/written by `WorldTriggerInstance_Update`.
#[cfg(test)]
const WTI_ID: u32 = 0x4;
#[cfg(test)]
const WTI_KEY: u32 = 0x8;
#[cfg(test)]
const WTI_INDEX: u32 = 0xc;
#[cfg(test)]
const WTI_VOLUME: u32 = 0x10;
#[cfg(test)]
const WTI_HAS_TARGET: u32 = 0x14;
const WTI_TARGET: u32 = 0x20;
#[cfg(test)]
const WTI_HANDLE: u32 = 0x30;
#[cfg(test)]
const WTI_CROWD: u32 = 0x38;
#[cfg(test)]
const WTI_OWNER: u32 = 0x3c;
const WTI_BANK_NAME: u32 = 0x40;
#[cfg(test)]
const WTI_BANK: u32 = 0x60;
#[cfg(test)]
const WTI_SAMPLE: u32 = 0x64;

/// The play options (`cSndPlayOpts`, the bank monitor) in the bank manager, and its inline
/// `mPosition[]`.
const OPTS: u32 = 0x1d8;
const OPTS_POSITION: u32 = 0x24;

const HANDLE_IDLE: i32 = -1;
const HANDLE_NONE: i32 = -9999;
const BANKED_TYPE: u32 = 3;
const EMPTY_NAME: u32 = 0x004a_35a8;
const GP_MANAGER: u32 = 0x21e4;
const GP_FADE: u32 = 0x4548;
const FADE_127: u32 = 0x42fe_0000;

/// `cMusicSys::_vb$10cStreamSys` of the audio system (its word at `+0` is
/// `_vb$12cBankManager`): virtual-base words, typed through `ssx3_game_base::vbase`.
const AUDIO_STREAMS_VBASE: u32 = SsxAudio::MUSIC_SYS_VBASE;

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
fn trigger_manager(c: &mut Cpu) -> u32 {
    let at = (c.g[GP][0] as u32).wrapping_add(GP_MANAGER);
    rd32(c, at)
}

#[inline]
fn fade_word(c: &mut Cpu) -> u32 {
    let at = (c.g[GP][0] as u32).wrapping_sub(GP_FADE);
    rd32(c, at)
}

#[inline]
fn scaled_volume(c: &mut Cpu, this: u32) -> i32 {
    let volume = c.read_object::<WorldTriggerInstance, _>(this, |i| i.volume);
    (FpuF32(volume) * FpuF32(FADE_127)).to_i32()
}

/// One member of the play options `q` (`cSndPlayOpts`: the bank monitor at the bank manager +
/// `0x1d8`), typed through the audio system.
fn opts<R>(c: &mut Cpu, q: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    read_audio_base(c, q, SND_PLAY_OPTS, f)
}

/// Change the play options `q`.
fn opts_mut(c: &mut Cpu, q: u32, f: impl FnOnce(&mut SsxAudio)) {
    with_audio_base(c, q, SND_PLAY_OPTS, f)
}

/// `mInst`, the queue's current slot, as the word the old body loaded.
fn opts_inst(c: &mut Cpu, q: u32) -> u32 {
    opts(c, q, |a| a.opts_inst as u32)
}

/// `mPosition[index] = value`: the array is inline in the options (four entries); an index past
/// them writes the guest bytes after it, as the old body did.
fn set_position(c: &mut Cpu, q: u32, index: u32, value: u32) {
    if (index as usize) < 4 {
        opts_mut(c, q, |a| a.opts_position[index as usize] = value);
    } else {
        wr32(
            c,
            q.wrapping_add(OPTS_POSITION)
                .wrapping_add(index.wrapping_shl(2)),
            value,
        );
    }
}

/// `table[cur] = value` for the queue's per-slot tables: the current slot is re-read and the
/// table pointer taken from the options (`table`) on every store.
fn queue_store(
    c: &mut Cpu,
    q: u32,
    table: fn(&SsxAudio) -> u32,
    shift: u32,
    field: u32,
    value: u32,
) {
    let cur = opts_inst(c, q);
    let base = opts(c, q, table);
    let addr = cur
        .wrapping_shl(shift)
        .wrapping_add(base)
        .wrapping_add(field);
    wr32(c, addr, value);
}

/// Open a new slot on the audio system's push queue (the inlined `SFX_PushDefault`): copy the
/// 24-byte default entry, reset the slot's per-sound tables (fade 100/90/50, volume 127, flag 1)
/// and set its bank and sample, taken from the trigger info just resolved (`info`) or from the
/// instance. Returns the audio system from the block's final `SSXAudioSystem_GetInstance`.
fn queue_sound(c: &mut Cpu, this: u32, info: Option<(u32, u32)>) -> R<u32> {
    let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let bank = match info {
        Some((bank, _)) => bank,
        None => c.read_object::<WorldTriggerInstance, _>(this, |i| i.bank_ref),
    };
    let mgr = vbase(c, audio);
    let sample = match info {
        Some((_, sample)) => sample,
        None => c.read_object::<WorldTriggerInstance, _>(this, |i| i.patch_ref),
    };
    let q = mgr.wrapping_add(OPTS);
    let cur = opts_inst(c, q);
    opts_mut(c, q, |a| a.opts_inst = cur.wrapping_add(1) as i32);
    let cur = opts_inst(c, q);
    let entries_base = opts(c, q, |a| a.opts_current);
    let entry = cur.wrapping_mul(24).wrapping_add(entries_base);
    let d0 = Addr(mgr.wrapping_add(0x1dc)).read_u64_unaligned(c);
    let d1 = Addr(mgr.wrapping_add(0x1e4)).read_u64_unaligned(c);
    let d2 = Addr(mgr.wrapping_add(0x1ec)).read_u64_unaligned(c);
    Addr(entry).write_u64_unaligned(c, d0);
    Addr(entry.wrapping_add(8)).write_u64_unaligned(c, d1);
    Addr(entry.wrapping_add(0x10)).write_u64_unaligned(c, d2);
    let slot = opts_inst(c, q);
    set_position(c, q, slot, 0);
    queue_store(c, q, |a| a.opts_pos_static, 2, 0, 0);
    let values = opts(c, q, |a| a.opts_base_vol).wrapping_add(opts_inst(c, q).wrapping_shl(2));
    let entry_read = opts(c, q, |a| a.opts_current).wrapping_add(opts_inst(c, q).wrapping_mul(24));
    let entry_volume = c.lb(entry_read);
    c.sw(values, entry_volume);
    queue_store(c, q, |a| a.opts_vol_control, 2, 0, 0);
    let ptr = opts_inst(c, q)
        .wrapping_shl(3)
        .wrapping_add(q)
        .wrapping_add(0x40);
    c.lend_at(&[ptr], |c| ssx3_game_libc::mem::call_memset(c, ptr, 0, 8))?;
    let v1 = opts(c, q, |a| a.opts_ptr).wrapping_add(opts_inst(c, q).wrapping_shl(2));
    wr32(c, v1, 0);
    queue_store(c, q, |a| a.opts_viewport, 2, 0, 0);
    queue_store(c, q, |a| a.opts_vanish, 2, 0, 0);
    queue_store(c, q, |a| a.opts_radius, 2, 0, 0);
    queue_store(c, q, |a| a.opts_delay, 4, 0x4, 0);
    queue_store(c, q, |a| a.opts_delay, 4, 0x0, 0x64);
    queue_store(c, q, |a| a.opts_delay, 4, 0x8, 0x5a);
    queue_store(c, q, |a| a.opts_delay, 4, 0xc, 0x32);
    queue_store(c, q, |a| a.opts_external_vol, 2, 0, 0);
    queue_store(c, q, |a| a.opts_two_player_pan, 2, 0, 0);
    queue_store(c, q, |a| a.opts_two_player_side, 2, 0, 0);
    queue_store(c, q, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    queue_store(c, q, |a| a.opts_close_on_end, 2, 0, 1);
    let banks = read_audio(c, audio, |a| a.bank_sys_bank);
    let a0 = vbase(c, audio);
    let v0 = opts_inst(c, a0.wrapping_add(OPTS))
        .wrapping_shl(2)
        .wrapping_add(banks);
    wr32(c, v0, bank);
    let patches = read_audio(c, audio, |a| a.bank_sys_patch);
    let v1 = vbase(c, audio);
    let v0 = opts_inst(c, v1.wrapping_add(OPTS))
        .wrapping_shl(2)
        .wrapping_add(patches);
    wr32(c, v0, sample);
    crate::asyncsys::call_ssx_audio_system_get_instance(c)
}

/// The queued sound's volume: writes `values[cur] = (int)(volume * 127)` and returns
/// `(&entries[cur], clamped value 0..127)`.
fn volume_and_entry(c: &mut Cpu, audio: u32, this: u32) -> (u32, u32) {
    let p = vbase(c, audio.wrapping_add(AUDIO_STREAMS_VBASE));
    let volume = c.read_object::<WorldTriggerInstance, _>(this, |i| i.volume);
    let scaled = (FpuF32(volume) * FpuF32(FADE_127)).to_i32();
    let mgr = vbase(c, p);
    let q = mgr.wrapping_add(OPTS);
    let cur = opts_inst(c, q);
    let values = opts(c, q, |a| a.opts_base_vol);
    let slot = cur.wrapping_shl(2).wrapping_add(values);
    c.sw(slot, scaled as u32 as u64);
    let cur = opts_inst(c, q);
    let idx = opts_inst(c, q);
    let values = opts(c, q, |a| a.opts_base_vol);
    let entries_base = opts(c, q, |a| a.opts_current);
    let entry = cur.wrapping_mul(24).wrapping_add(entries_base);
    let slot = idx.wrapping_shl(2).wrapping_add(values);
    let val = rd32(c, slot) as i32;
    let clamped = if val < 0 {
        0
    } else if val < 127 {
        (val as u32) & 0xff
    } else {
        127
    };
    (entry, clamped)
}

/// The inlined voice tail after the volume: store the entry's volume byte, the channel-5 gain,
/// the target pointer and flags when tracked, and the owner; returns the last audio system.
fn voice_tail(c: &mut Cpu, this: u32, entry: u32, clamped: u32) -> R<u32> {
    c.sb(entry, clamped as u64);
    let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let p = vbase(c, audio.wrapping_add(AUDIO_STREAMS_VBASE));
    let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, audio, 5, 0)?;
    let mgr = vbase(c, p);
    let q = mgr.wrapping_add(OPTS);
    let cur = opts_inst(c, q);
    let gains = opts(c, q, |a| a.opts_vol_control);
    c.sw(cur.wrapping_shl(2).wrapping_add(gains), gain as u64);
    if c.read_object::<WorldTriggerInstance, _>(this, |i| i.positional) != 0 {
        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let p = vbase(c, audio.wrapping_add(AUDIO_STREAMS_VBASE));
        let target = this.wrapping_add(WTI_TARGET);
        let mgr = vbase(c, p);
        let q = mgr.wrapping_add(OPTS);
        let cur = opts_inst(c, q);
        set_position(c, q, cur, target);
        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let p = vbase(c, audio.wrapping_add(AUDIO_STREAMS_VBASE));
        let mgr = vbase(c, p);
        let q = mgr.wrapping_add(OPTS);
        let cur = opts_inst(c, q);
        let tracked = opts(c, q, |a| a.opts_external_vol);
        c.sw(cur.wrapping_shl(2).wrapping_add(tracked), 1);
        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let p = vbase(c, audio.wrapping_add(AUDIO_STREAMS_VBASE));
        let mgr = vbase(c, p);
        let q = mgr.wrapping_add(OPTS);
        let cur = opts_inst(c, q);
        let table = opts(c, q, |a| a.opts_close_on_end);
        c.sw(cur.wrapping_shl(2).wrapping_add(table), 0);
    }
    let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let p = vbase(c, audio.wrapping_add(AUDIO_STREAMS_VBASE));
    let owner = c.read_object::<WorldTriggerInstance, _>(this, |i| i.viewport);
    let mgr = vbase(c, p);
    let q = mgr.wrapping_add(OPTS);
    let cur = opts_inst(c, q);
    let owners = opts(c, q, |a| a.opts_viewport);
    c.sw(cur.wrapping_shl(2).wrapping_add(owners), owner as u64);
    crate::asyncsys::call_ssx_audio_system_get_instance(c)
}

/// Handle != -1: restart on a new crossing, else follow the playing sound's volume.
fn running(c: &mut Cpu, this: u32) -> R<()> {
    let manager = trigger_manager(c);
    let idx = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_trigger);
    let flag8 =
        crate::worldtriggermanager::call_world_trigger_manager_is_trigger_flag8(c, manager, idx)?;
    let mut crossed = false;
    if flag8 != 0 {
        let _manager = trigger_manager(c);
        let id = c.read_object::<WorldTriggerInstance, _>(this, |i| i.object_ref);
        crossed =
            crate::worldtriggermanager::call_world_trigger_manager_check_crossing(c, id, this, 0)?
                != 0;
    }
    if crossed {
        let handle = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_handle) as i32;
        if handle != HANDLE_NONE {
            let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
            let p = vbase(c, audio.wrapping_add(AUDIO_STREAMS_VBASE));
            let mgr = vbase(c, p);
            let a0 = mgr.wrapping_add(OPTS);
            let arg3 = fade_word(c);
            crate::bank_lookup::call_bank_monitor_stop_handle(c, a0, handle as u32, 1, arg3)?;
        }
        let audio = queue_sound(c, this, None)?;
        let (entry, clamped) = volume_and_entry(c, audio, this);
        let audio = voice_tail(c, this, entry, clamped)?;
        let handle = crate::soundsys_15::call_audio_play_pushed_sound(c, audio)?;
        c.object::<WorldTriggerInstance>(this).audio_handle = handle;
        return Ok(());
    }
    let crowd = c.read_object::<WorldTriggerInstance, _>(this, |i| i.crowd) != 0;
    let handle = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_handle) as i32;
    if handle == HANDLE_NONE {
        return Ok(());
    }
    if crowd {
        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let scaled = scaled_volume(c, this);
        let handle = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_handle);
        crate::soundsys_7::call_crowd_audio_set_source_param(c, audio, handle, scaled as u32)?;
    } else {
        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let p = vbase(c, audio.wrapping_add(AUDIO_STREAMS_VBASE));
        let mgr = vbase(c, p);
        let handle_word = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_handle);
        let instance = crate::bank_lookup::call_bank_monitor_find_instance(
            c,
            mgr.wrapping_add(OPTS),
            handle_word,
            1,
        )?;
        if instance != 0 {
            let scaled = scaled_volume(c, this);
            c.object::<BankMonitorInstance>(instance).volume = scaled as u32;
        }
    }
    Ok(())
}

/// `void WorldTriggerInstance_Update(WorldTriggerInstance* self)` (0x002b4c38).
///
/// The trigger info (`GetTriggerInfo`'s bank, sample and deferred words and its answer) is the
/// owned `TriggerPatch` of `trigger_to_patch_value`; the bank loader's `*rec = 3` write went to
/// the same frame word the bank already held (the loader runs only for bank 3).
pub fn world_trigger_instance_update(c: &mut Cpu, this: u32) -> R<()> {
    let handle = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_handle) as i32;
    if handle != HANDLE_IDLE {
        return running(c, this);
    }
    let idx = sx(c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_trigger));
    let crowd = world_trigger_is_type5(c, idx)? != 0;
    c.object::<WorldTriggerInstance>(this).crowd = crowd as u32;
    if !crowd {
        let manager = trigger_manager(c);
        let id = c.read_object::<WorldTriggerInstance, _>(this, |i| i.object_ref);
        let key = c.read_object::<WorldTriggerInstance, _>(this, |i| i.vol_num);
        let dup = crate::worldtriggermanager::call_world_trigger_manager_is_duplicate_active(
            c, manager, id, key, this,
        )?;
        if dup != 0 {
            crate::worldtriggermanager::call_world_trigger_instance_reset(c, this)?;
            return Ok(());
        }
    }
    let manager = trigger_manager(c);
    let idx = sx(c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_trigger));
    let viewport = sx(c.read_object::<WorldTriggerInstance, _>(this, |i| i.viewport));
    let info = trigger_to_patch_value(c, manager, idx, viewport, 0)?;
    // `check` is clear, so every path of the lookup writes both words.
    let bank = info.bank.unwrap_or(0);
    let sample = info.patch.unwrap_or(0);
    {
        let inst = c.object::<WorldTriggerInstance>(this);
        inst.bank_ref = bank;
        inst.patch_ref = sample;
    }
    if info.found == 0 {
        crate::worldtriggermanager::call_world_trigger_instance_reset(c, this)?;
        return Ok(());
    }
    if info.no_audio != 0 {
        c.object::<WorldTriggerInstance>(this).audio_handle = HANDLE_NONE as u32;
        return Ok(());
    }
    let mut load_result = 0xffff_ffffu32;
    if bank == BANKED_TYPE {
        let _audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let rider = crate::audio_update::call_find_rider(c, 0xffff_ffff)?;
        let rider_owner = read_rider(c, rider, |x| x.view_index as u32);
        let owner = c.read_object::<WorldTriggerInstance, _>(this, |i| i.viewport);
        if rider_owner != owner {
            crate::worldtriggermanager::call_world_trigger_instance_reset(c, this)?;
            return Ok(());
        }
        let manager = trigger_manager(c);
        let idx = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_trigger);
        let others = crate::worldtriggermanager::call_world_trigger_manager_count_active_others(
            c, manager, idx,
        )?;
        if (others as i32) > 0 {
            crate::worldtriggermanager::call_world_trigger_instance_reset(c, this)?;
            return Ok(());
        }
        let bank_name = this.wrapping_add(WTI_BANK_NAME);
        // `strcmp` of the swap name against the empty name, in Rust.
        let cmp = crate::sound_state::world_trigger_name_cmp(c, this, EMPTY_NAME);
        if cmp == 0 {
            let idx = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_trigger);
            // `GetTriggerName` writes the name through its address, which is the
            // instance's own lent name buffer.
            let named = gcall(c, GET_NAME, [this, idx, bank_name])?;
            if named == 0 {
                crate::worldtriggermanager::call_world_trigger_instance_reset(c, this)?;
                return Ok(());
            }
        }
        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        load_result = load_trigger_bank_core(c, audio, bank_name)?;
    }
    let manager = trigger_manager(c);
    let idx = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_trigger);
    let flag4 =
        crate::worldtriggermanager::call_world_trigger_manager_is_trigger_flag4(c, manager, idx)?;
    if flag4 != 0 {
        let manager = trigger_manager(c);
        let id = c.read_object::<WorldTriggerInstance, _>(this, |i| i.object_ref);
        let played =
            crate::worldtriggermanager::call_world_trigger_manager_was_played(c, manager, id)?;
        if played == 0 {
            crate::worldtriggermanager::call_world_trigger_instance_reset(c, this)?;
            return Ok(());
        }
    }
    if bank == BANKED_TYPE && load_result != 1 {
        return Ok(());
    }
    let manager = trigger_manager(c);
    let idx = c.read_object::<WorldTriggerInstance, _>(this, |i| i.audio_trigger);
    let flag8 =
        crate::worldtriggermanager::call_world_trigger_manager_is_trigger_flag8(c, manager, idx)?;
    if flag8 != 0 {
        let _manager = trigger_manager(c);
        let id = c.read_object::<WorldTriggerInstance, _>(this, |i| i.object_ref);
        let crossed =
            crate::worldtriggermanager::call_world_trigger_manager_check_crossing(c, id, this, 0)?;
        if crossed == 0 {
            c.object::<WorldTriggerInstance>(this).audio_handle = HANDLE_NONE as u32;
            return Ok(());
        }
    }
    if c.read_object::<WorldTriggerInstance, _>(this, |i| i.crowd) != 0 {
        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        crate::soundsys_7::call_crowd_audio_push_play_params(c, audio)?;
        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let (entry, clamped) = volume_and_entry(c, audio, this);
        let audio = voice_tail(c, this, entry, clamped)?;
        let handle = crate::soundsys_26::call_crowd_audio_add_source(c, audio, sample)?;
        c.object::<WorldTriggerInstance>(this).audio_handle = handle;
    } else {
        let audio = queue_sound(c, this, Some((bank, sample)))?;
        let (entry, clamped) = volume_and_entry(c, audio, this);
        let audio = voice_tail(c, this, entry, clamped)?;
        let handle = crate::soundsys_15::call_audio_play_pushed_sound(c, audio)?;
        c.object::<WorldTriggerInstance>(this).audio_handle = handle;
    }
    Ok(())
}

/// The adapter for 0x002b4c38.
fn a_world_trigger_instance_update(c: &mut Cpu) {
    adapt(c, e_world_trigger_instance_update)
}

fn e_world_trigger_instance_update(c: &mut Cpu, a: &Args) -> Done {
    world_trigger_instance_update(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// WorldTriggerInstance_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_instance_update(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4c38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_instance_update)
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
        if world_trigger_instance_update(c, x0).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002b_4c38,
    a_world_trigger_instance_update,
    "WorldTriggerInstance_Update",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, fill};
    use crate::sound_state::adopt_stale;

    const GATE: u32 = DATA + 0x2620;
    const MAGIC: u32 = 0x5e20_0053;
    const SEEDS: u32 = 160;

    const CFG: u32 = DATA + 0x10000;
    const CFG_IS_DUP: u32 = 0x04;
    const CFG_STRCMP: u32 = 0x18;
    const CFG_GETNAME: u32 = 0x1c;
    const CFG_FLAG4: u32 = 0x24;
    const CFG_WAS_PLAYED: u32 = 0x28;
    const CFG_FLAG8: u32 = 0x2c;
    const CFG_CROSSING: u32 = 0x30;
    const CFG_COUNT_OTHERS: u32 = 0x34;
    const CFG_AUDIO: u32 = 0x38;
    const CFG_RIDER: u32 = 0x3c;
    const RIDER_OWNER: u32 = 0x870;
    const CFG_GAIN: u32 = 0x40;
    const CFG_ADD_SOURCE: u32 = 0x44;
    const CFG_PLAY_PUSHED: u32 = 0x48;
    const CFG_FIND_INSTANCE: u32 = 0x4c;
    const CFG_NAME_WRITE: u32 = 0x50;
    const CFG_PASAY: u32 = 0x58;

    const SELF: u32 = DATA + 0x12000;
    const MANAGER: u32 = DATA + 0x31000;
    const RIDER: u32 = DATA + 0x12600;
    const INSTANCE: u32 = DATA + 0x13000;
    const AUDIO: u32 = DATA + 0x20000;
    const AUDIO_P: u32 = DATA + 0x20400;
    const MGR: u32 = DATA + 0x20800;
    const ENTRIES: u32 = DATA + 0x22000;
    const BANKS: u32 = DATA + 0x22100;
    const SAMPLES: u32 = DATA + 0x22200;
    const TABLES: u32 = DATA + 0x23000;
    /// The bank manager's record table (`MGR + 0xacc`, stride 0x60); the loader reads record 3.
    const BANK_TABLE: u32 = DATA + 0x21800;
    /// The world trigger manager's trigger table (8 bytes per trigger) and its data objects.
    const TRIG_TABLE: u32 = DATA + 0x30000;
    const TRIG_OBJ: u32 = DATA + 0x30400;
    const WTM_TRIGGER_TABLE: u32 = 0x33c;
    const WTM_NUM_TRIGGERS: u32 = 0x340;
    const OBJ_BANK: u32 = 0x10;
    const OBJ_PATCH0: u32 = 0x14;
    const MGR_BANK_TABLE: u32 = 0xacc;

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
        fake_is_dup s08 OVERRIDE_002B66E8 f_002b66e8__generated |c| {
            let v = c.bus.read32(CFG + CFG_IS_DUP);
            answer(c, v)
        };
        fake_reset s08 OVERRIDE_002B5898 f_002b5898__generated |c| answer(c, 0);
        fake_pasay s08 OVERRIDE_002A34D0 f_002a34d0__generated |c| {
            let v = c.bus.read32(CFG + CFG_PASAY);
            answer(c, v)
        };
        fake_unload s07 OVERRIDE_0028BCE8 f_0028bce8__generated |c| answer(c, 0);
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            let v = c.bus.read32(CFG + CFG_AUDIO);
            answer(c, v)
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read32(CFG + CFG_RIDER);
            answer(c, v)
        };
        fake_count_others s08 OVERRIDE_002B6630 f_002b6630__generated |c| {
            let v = c.bus.read32(CFG + CFG_COUNT_OTHERS);
            answer(c, v)
        };
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            let v = c.bus.read32(CFG + CFG_STRCMP);
            answer(c, v)
        };
        fake_get_name s08 OVERRIDE_002B5878 f_002b5878__generated |c| {
            let a2 = c.g[A2][0] as u32;
            let w = c.bus.read32(CFG + CFG_NAME_WRITE);
            c.bus.write32(a2, w);
            let v = c.bus.read32(CFG + CFG_GETNAME);
            answer(c, v)
        };
        fake_flag4 s08 OVERRIDE_002B67D8 f_002b67d8__generated |c| {
            let v = c.bus.read32(CFG + CFG_FLAG4);
            answer(c, v)
        };
        fake_was_played s08 OVERRIDE_002B6808 f_002b6808__generated |c| {
            let v = c.bus.read32(CFG + CFG_WAS_PLAYED);
            answer(c, v)
        };
        fake_flag8 s08 OVERRIDE_002B6988 f_002b6988__generated |c| {
            let v = c.bus.read32(CFG + CFG_FLAG8);
            answer(c, v)
        };
        fake_crossing s08 OVERRIDE_002B69B8 f_002b69b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_CROSSING);
            answer(c, v)
        };
        fake_push_params s08 OVERRIDE_002A7468 f_002a7468__generated |c| answer(c, 0);
        fake_add_source s08 OVERRIDE_002A7678 f_002a7678__generated |c| {
            let v = c.bus.read32(CFG + CFG_ADD_SOURCE);
            answer(c, v)
        };
        fake_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| answer(c, 0);
        fake_set_source_param s08 OVERRIDE_002A7340 f_002a7340__generated |c| answer(c, 0);
        fake_find_instance s08 OVERRIDE_002AD550 f_002ad550__generated |c| {
            let v = c.bus.read32(CFG + CFG_FIND_INSTANCE);
            answer(c, v)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG + CFG_GAIN);
            answer(c, v)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| answer(c, 0);
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_PLAY_PUSHED);
            answer(c, v)
        };
    }

    fn put_table(c: &mut Cpu, q: u32, off: u32, table: u32) {
        put32(c, q.wrapping_add(off), table);
    }

    /// The old body runs the legacy lookups for real (`IsType5`, `GetInfo`, the manager's
    /// `GetTriggerInfo`/special lookup and `LoadTriggerBank`): the typed body folds them into
    /// Rust, so their own entries are not compared. The leaf callees take no float argument.
    fn update_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x002b_5838 | 0x002b_5818 | 0x002b_63d0 | 0x002b_6550 | 0x0029_b818 | 0x0041_65a8 => {
                Map::Drop(0)
            }
            0x0028_b180 | 0x002a_34d0 | 0x002b_67d8 => {
                Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0])
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    // The trigger and the bank slot that `FindInstance` answers are live.

    // The trigger info comes from the real manager table: `idx` 1 is a banked trigger (bank and
    // sample from its data object), an unknown type 4 (not found, bank 0) or, for the deferred
    // case, the PA trigger 0x4d (an unknown type: noaudio set, found = the `PA_Say` answer). A
    // crowd (type 5) trigger is a banked one with bank 5, so the crowd cases never have bank 3.
    // The bank loader runs for real over a bank table whose record 3 has status 1 (loaded:
    // answer 1) or 2 (answer -1); with a nonzero `strcmp` answer it also calls the unload fake.
    // Branches: idle vs running handle; start crowd/sound; duplicate reset; GetInfo not found
    // reset, deferred store, banked rider mismatch/count-active reset, named/unnamed GetName
    // reset/success, LoadTriggerBank result 1/not-1, flag-4 WasPlayed reset, both flag-8
    // crossings, crowd and sound play paths; running restart with/without StopHandle, follow
    // crowd SetSourceParam, follow sound FindInstance zero/nonzero, silent NO_HANDLE returns;
    // volume clamp negative/in-range/large, target on/off, queue slot indices 0..3.
    #[test]
    fn world_trigger_instance_update_boundary() {
        fakes::boundary_mapped(
            a_world_trigger_instance_update,
            SEEDS,
            &|c, seed| {
                c.pc = 0x002b_4c38;
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                let case = seed % 32;
                let extra = seed / 32;
                let nonbank = [0u32, 1, 2, 4, 0xffff_ffff][extra as usize % 5];
                let mut is_type5 = 0u32;
                let mut is_dup = 0u32;
                let mut found = 1u32;
                let mut bank = nonbank;
                let mut deferred = 0u32;
                let mut rider_match = 1u32;
                let mut others = 0u32;
                let mut strcmp_ret = 1u32;
                let mut getname_ret = 1u32;
                let mut load_result = 1u32;
                let mut flag4 = 0u32;
                let mut was_played = 1u32;
                let mut flag8 = 0u32;
                let mut crossing = 1u32;
                let mut handle: i32 = -1;
                let mut running_crowd = 1u32;
                let mut find_instance = 0u32;
                let mut has_target = extra % 2 == 0;
                let mut cur = extra % 3;
                let mut vol_bits = [
                    0x3e00_0000u32,
                    0x3f00_0000,
                    0x3f80_0000,
                    0xbf00_0000,
                    0x4000_0000,
                ][extra as usize % 5];
                match case {
                    0 => {
                        is_type5 = 1;
                        is_dup = 1;
                    }
                    1 => {
                        is_dup = 1;
                    }
                    2 => {
                        found = 0;
                    }
                    3 => {
                        deferred = 1;
                    }
                    4 => {
                        flag4 = 1;
                        was_played = 0;
                    }
                    5 => {
                        flag8 = 1;
                        crossing = 0;
                    }
                    6 => {
                        has_target = false;
                        cur = 0;
                        vol_bits = 0x3e00_0000;
                    }
                    7 => {
                        flag4 = 1;
                        was_played = 1;
                        flag8 = 1;
                        crossing = 1;
                        has_target = true;
                        cur = 1;
                        vol_bits = 0xbf00_0000;
                    }
                    8 => {
                        is_type5 = 1;
                        has_target = false;
                        cur = 2;
                        vol_bits = 0x4000_0000;
                    }
                    9 => {
                        is_type5 = 1;
                        flag4 = 1;
                        was_played = 1;
                        flag8 = 1;
                        crossing = 1;
                        has_target = true;
                        cur = 0;
                        vol_bits = 0x3f00_0000;
                    }
                    10 => {
                        bank = 3;
                        rider_match = 0;
                    }
                    11 => {
                        bank = 3;
                        others = 1;
                    }
                    12 => {
                        bank = 3;
                        load_result = 0;
                        flag8 = 1;
                        crossing = 1;
                    }
                    13 => {
                        bank = 3;
                        load_result = 1;
                        flag8 = 1;
                        crossing = 0;
                    }
                    14 => {
                        bank = 3;
                        strcmp_ret = 0;
                        getname_ret = 0;
                    }
                    15 => {
                        bank = 3;
                        strcmp_ret = 0;
                        getname_ret = 1;
                        load_result = 1;
                        flag4 = 1;
                        was_played = 1;
                        has_target = true;
                        cur = 2;
                        vol_bits = 0x3e00_0000;
                    }
                    16 => {
                        handle = 0;
                        running_crowd = 1;
                    }
                    17 => {
                        handle = 5;
                        running_crowd = 0;
                        find_instance = 0;
                    }
                    18 => {
                        handle = 5;
                        running_crowd = 0;
                        find_instance = INSTANCE;
                    }
                    19 => {
                        handle = -9999;
                        running_crowd = 1;
                    }
                    20 => {
                        handle = -9999;
                        running_crowd = 0;
                    }
                    21 => {
                        handle = 5;
                        flag8 = 1;
                        crossing = 0;
                        running_crowd = 1;
                    }
                    22 => {
                        handle = 5;
                        flag8 = 1;
                        crossing = 0;
                        running_crowd = 0;
                        find_instance = INSTANCE;
                    }
                    23 => {
                        handle = -9999;
                        flag8 = 1;
                        crossing = 1;
                        has_target = false;
                        cur = 1;
                    }
                    24 => {
                        handle = 7;
                        flag8 = 1;
                        crossing = 1;
                        has_target = true;
                        cur = 2;
                        vol_bits = 0x4000_0000;
                    }
                    25 => {
                        handle = 7;
                        flag8 = 1;
                        crossing = 1;
                        has_target = false;
                        cur = 0;
                        vol_bits = 0xbf00_0000;
                    }
                    26 => {
                        handle = 0x7fff_fffe;
                        flag8 = 1;
                        crossing = 1;
                        has_target = true;
                        cur = 1;
                        vol_bits = 0x3f80_0000;
                    }
                    27 => {
                        bank = 3;
                        strcmp_ret = 0;
                        getname_ret = 1;
                        load_result = 1;
                        flag8 = 1;
                        crossing = 1;
                        has_target = false;
                        cur = 1;
                        vol_bits = 0x4000_0000;
                    }
                    28 => {
                        bank = 3;
                        load_result = 1;
                        flag4 = 1;
                        was_played = 1;
                        has_target = true;
                        cur = 2;
                        vol_bits = 0xbf00_0000;
                    }
                    29 => {
                        bank = 3;
                        others = (-3i32) as u32;
                        load_result = 1;
                        flag8 = 1;
                        crossing = 1;
                        has_target = false;
                        cur = 1;
                        vol_bits = 0x3e00_0000;
                    }
                    30 => {
                        is_type5 = 1;
                        flag4 = 1;
                        was_played = 0;
                    }
                    _ => {
                        is_type5 = 1;
                        has_target = true;
                        cur = 1;
                        vol_bits = 0x3f00_0000;
                    }
                }

                // Fixture objects and audio/queue layout (random filler, seeded tables).
                fill(c, &mut r, SELF, 0x80 / 4);
                fill(c, &mut r, RIDER, 0x880 / 4);
                fill(c, &mut r, INSTANCE, 0x80 / 4);
                fill(c, &mut r, AUDIO, 0x140 / 4);
                fill(c, &mut r, AUDIO_P, 0x20 / 4);
                fill(c, &mut r, MGR, 0x260 / 4);
                fill(c, &mut r, ENTRIES, 0x100 / 4);
                fill(c, &mut r, BANKS, 0x40 / 4);
                fill(c, &mut r, SAMPLES, 0x40 / 4);
                fill(c, &mut r, TABLES, (13 * 0x100) / 4);
                put32(c, AUDIO, MGR);
                put32(c, AUDIO + 4, BANKS);
                put32(c, AUDIO + 8, SAMPLES);
                put32(c, AUDIO + 0x118, AUDIO_P);
                put32(c, AUDIO_P, MGR);
                put32(c, MGR + 0x1f4, cur);
                put32(c, MGR + 0x1f8, ENTRIES);
                let q = MGR + 0x1d8;
                let offs = [
                    0x34u32, 0x38, 0x3c, 0x60, 0x64, 0x68, 0x6c, 0x70, 0x74, 0x78, 0x7c, 0x80, 0x84,
                ];
                for (i, off) in offs.into_iter().enumerate() {
                    put_table(c, q, off, TABLES + 0x100 * i as u32);
                }
                for i in 0..6u32 {
                    put32(c, MGR + 0x1dc + 4 * i, r.next_u32());
                }

                let owner = r.next_u32() | 1;
                put32(
                    c,
                    RIDER + RIDER_OWNER,
                    if rider_match != 0 {
                        owner
                    } else {
                        owner ^ 0x55
                    },
                );
                put32(c, SELF + WTI_ID, r.next_u32() | 1);
                put32(c, SELF + WTI_KEY, r.next_u32());
                let idx: u32 = if deferred != 0 { 0x4d } else { 1 };
                put32(c, SELF + WTI_INDEX, idx);
                put32(c, SELF + WTI_VOLUME, vol_bits);
                put32(
                    c,
                    SELF + WTI_HAS_TARGET,
                    if has_target {
                        1 + (r.next_u32() & 0xff)
                    } else {
                        0
                    },
                );
                for i in 0..3u32 {
                    put32(c, SELF + WTI_TARGET + 4 * i, r.next_u32());
                }
                put32(c, SELF + WTI_HANDLE, handle as u32);
                put32(
                    c,
                    SELF + WTI_CROWD,
                    if running_crowd != 0 {
                        1 + (r.next_u32() & 0xff)
                    } else {
                        0
                    },
                );
                put32(c, SELF + WTI_OWNER, owner);
                put32(c, SELF + WTI_BANK_NAME, r.next_u32() | 1);
                put32(c, SELF + WTI_BANK_NAME + 4, 0);
                if strcmp_ret == 0 {
                    // The empty name itself, so the Rust `strcmp` in the typed body agrees
                    // with the scripted answer.
                    for k in 0..32u32 {
                        let b = c.bus.read8(0x004a_35a8u32.wrapping_add(k));
                        c.bus.write8(SELF + WTI_BANK_NAME + k, b);
                    }
                }
                put32(c, SELF + WTI_BANK, r.next_u32());
                put32(c, SELF + WTI_SAMPLE, r.next_u32());

                put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
                put32(
                    c,
                    GAME_GP.wrapping_sub(GP_FADE),
                    if extra % 2 == 0 {
                        0x3dcc_cccd
                    } else {
                        r.next_u32()
                    },
                );

                // The real manager: its trigger table holds the entry `idx` selects.
                let sample = r.next_u32();
                fill(c, &mut r, MANAGER, 0x344 / 4);
                fill(c, &mut r, TRIG_TABLE, 0x280 / 4);
                fill(c, &mut r, TRIG_OBJ, 0x80 / 4);
                put32(c, MANAGER + WTM_TRIGGER_TABLE, TRIG_TABLE);
                put32(c, MANAGER + WTM_NUM_TRIGGERS, 0x50);
                let entry = TRIG_TABLE + 8 * idx;
                if deferred != 0 {
                    put32(c, entry, 7);
                } else if found == 0 {
                    put32(c, entry, 4);
                } else {
                    put32(c, entry, 1);
                    put32(c, entry + 4, TRIG_OBJ);
                    put32(c, TRIG_OBJ + OBJ_BANK, if is_type5 != 0 { 5 } else { bank });
                    put32(c, TRIG_OBJ + OBJ_PATCH0, sample);
                }
                put32(c, CFG + CFG_PASAY, r.next_u32() | 1);
                // The bank loader's record 3: status 1 (loaded) or 2.
                put32(c, MGR + MGR_BANK_TABLE, BANK_TABLE);
                fill(c, &mut r, BANK_TABLE, 0x400 / 4);
                put32(
                    c,
                    BANK_TABLE + 3 * 0x60,
                    if load_result == 1 { 1 } else { 2 },
                );
                // Words the old body reads but never writes (the lookups' frames).
                for a in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                put32(c, CFG + CFG_IS_DUP, is_dup);
                put32(c, CFG + CFG_STRCMP, strcmp_ret);
                put32(c, CFG + CFG_GETNAME, getname_ret);
                put32(c, CFG + CFG_FLAG4, flag4);
                put32(c, CFG + CFG_WAS_PLAYED, was_played);
                put32(c, CFG + CFG_FLAG8, flag8);
                put32(c, CFG + CFG_CROSSING, crossing);
                put32(c, CFG + CFG_COUNT_OTHERS, others);
                put32(c, CFG + CFG_AUDIO, AUDIO);
                put32(c, CFG + CFG_RIDER, RIDER);
                put32(c, CFG + CFG_GAIN, r.next_u32());
                put32(c, CFG + CFG_ADD_SOURCE, r.next_u32());
                put32(c, CFG + CFG_PLAY_PUSHED, r.next_u32());
                put32(c, CFG + CFG_FIND_INSTANCE, find_instance);
                put32(c, CFG + CFG_NAME_WRITE, r.next_u32() | 1);
                adopt_stale::<WorldTriggerInstance>(c, SELF);
                adopt_stale::<BankMonitorInstance>(c, INSTANCE);
                // About half the seeds: the stream system's bank-manager word is typed (`AUDIO`
                // and `AUDIO + 0x118` stay guest words: the queue's audio-system view covers
                // them, in `audio_mixes`).
                if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                    adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, AUDIO_P);
                }
                c.g[A0][0] = sx(SELF);
            },
            update_map,
            &[],
        );
    }
}
