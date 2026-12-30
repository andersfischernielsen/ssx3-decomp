//! `worldtriggermanager_4` (sound system, world triggers and world sounds): native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-worldtriggermanager-4`):
//! `cWorldSound_Update`, `WorldSound_ComputeFalloff`, `cWorldSound_GetTriggerIds` and
//! `WorldTriggerInstance_Stop`.
//!
//! `WorldTriggerManager_PlayTriggerSound` (0x002b5f60) is native since n45: the trigger info
//! it pushes on the audio system's bank-monitor queue is the owned `TriggerPatch` of
//! `worldtriggermanager::trigger_to_patch_value` (the core of `GetTriggerInfo`), so no private
//! three-word out-record is lent to a register-level callee any more. (`world_sound_trigger_ids_value`
//! is the owned-result core of `cWorldSound_GetTriggerIds`.)
//!
//! Game state stays in guest RAM at its address and layout through the named offsets below
//! (`cWorldSound` listener lists of 0x120 bytes, the falloff `.lit4` constants and jump table,
//! trigger records by type-dependent stride, the world-trigger instance, the audio system's
//! bank-monitor push queue, and the rider/trigger manager fields). Calls to every other
//! function stay `gcall`s by address, so call logs match the old bodies'.
//!
//! Floats: `WorldSound_ComputeFalloff` uses `FpuF32` for every operation, including the compare
//! against the knee and the `.lit4` slope, so operation order and bit patterns match the FPU
//! exactly. `WorldTriggerInstance_Stop` writes the -1.0f fade through `f0`/`swc1`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and register saves, event delivery in
//! the loops beyond the old back-edge checks (native code charges no cycles), stale argument
//! registers the old bodies leave for callees that do not read them, and the `v0` leftovers of
//! void functions. Kernel services: none (the sound lock calls are guest calls).

use crate::abi::{farg, ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::sound_state::{WorldSoundList, WorldTriggerInstance, WorldTriggerManager};
use crate::worldtriggermanager::trigger_to_patch_value;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    SND_PLAY_OPTS, SsxAudio, read_audio, read_audio_base, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cWorldSound` listener list stride: `self + index * 0x120`; the list starts with its count
/// word and then the emitter pointers.
const WS_LIST_STRIDE: u32 = 0x120;
const WS_UPDATE_LOOP_HEAD: u32 = 0x002b_78a8;

/// Falloff `.lit4` offsets from `gp` (the knee 0.7 and the slope after it).
const FALLOFF_KNEE: u32 = 0x4534;
const FALLOFF_KNEE_SLOPE: u32 = 0x4530;

/// `cWorldSound` trigger data: `+0x8c` trigger data, whose `+0x10` is the header
/// `{word offset to the records, record count}`; record strides by type.
const OC325_SOUND_TDATA: u32 = 0x8c;
const OC325_TRIGGER_HDR: u32 = 0x10;
const OC325_TRIGGER_STRIDE: [u32; 4] = [0x1c, 0x30, 0x30, 0x18];

/// `WorldTriggerManager`: trigger table pointer (`+0x33c`), 8-byte `{type, info}` entries, type
/// 3 muted; last event (`+0x328`).
#[cfg(test)]
const WTM_TRIGGERS: u32 = 0x33c;
#[cfg(test)]
const WTM_LAST_EVENT: u32 = 0x328;
const WTM_TYPE_MUTED: u32 = 3;

/// `sWorldTrigger70` (world trigger instance): sound handle, crowd-source flag, active byte,
/// sound words and fade value.
#[cfg(test)]
const WTI_HANDLE: u32 = 0x30;
#[cfg(test)]
const WTI_CROWD: u32 = 0x38;
#[cfg(test)]
const WTI_ACTIVE: u32 = 0x40;
#[cfg(test)]
const WTI_SND: u32 = 0x60;
#[cfg(test)]
const WTI_FADE: u32 = 0x68;
const WTI_NO_HANDLE: u32 = 0xffff_d8f1;

/// The byte stored into the active flag and the -1.0f fade / quarter-second fade argument.
const ACTIVE_BYTE_GLOBAL: u32 = 0x004a_35a8;
const FADE_QUARTER: u32 = 0x3e80_0000;
const MINUS_ONE_F32: u32 = 0xbf80_0000;

/// `SSXAudioSystem` / bank-monitor push queue layout (queue = monitor + 0x1d8): count, records
/// pointer, inline handles and slot bytes, template, and the per-slot pointer tables.
const BM_QUEUE: u32 = 0x1d8;
const BM_RECORD_SIZE: u32 = 0x18;
#[cfg(test)]
const Q_RECORDS: u32 = 0x20;
#[cfg(test)]
const Q_TABLE_34: u32 = 0x34;
#[cfg(test)]
const Q_TABLE_38: u32 = 0x38;
#[cfg(test)]
const Q_TABLE_3C: u32 = 0x3c;
const Q_SLOTS: u32 = 0x40;
#[cfg(test)]
const Q_TABLE_60: u32 = 0x60;
#[cfg(test)]
const Q_TABLE_64: u32 = 0x64;
#[cfg(test)]
const Q_TABLE_68: u32 = 0x68;
#[cfg(test)]
const Q_TABLE_6C: u32 = 0x6c;
#[cfg(test)]
const Q_TABLE_70: u32 = 0x70;
#[cfg(test)]
const Q_TABLE_74: u32 = 0x74;
#[cfg(test)]
const Q_TABLE_78: u32 = 0x78;
#[cfg(test)]
const Q_TABLE_7C: u32 = 0x7c;
#[cfg(test)]
const Q_TABLE_80: u32 = 0x80;
#[cfg(test)]
const Q_TABLE_84: u32 = 0x84;
/// `mPosition[]` inline in the play options.
const POSITION_OFFSET: u32 = 0x24;
/// The queue template (`+0x1dc`) and the audio system's monitor / push-bank / push-sample /
/// channel-table fields (the monitor and channel table are its virtual-base words
/// `_vb$12cBankManager` and `_vb$10cStreamSys`, typed through `ssx3_game_base::vbase`).
const BM_TEMPLATE_OFFSET: u32 = 0x1dc;
const AUDIO_MONITOR: u32 = 0x0;
#[cfg(test)]
const AUDIO_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const AUDIO_PUSH_SAMPLE: u32 = 0x8;
const AUDIO_CHANNELS: u32 = 0x118;
/// The rider's position-source field handed to the queue.
const RIDER_POS_SOURCE: u32 = 0x110;

// --- Helpers. ----------------------------------------------------------------------------------

/// One member of the play options `st` (`cSndPlayOpts`, the audio system's bank monitor base:
/// the queue is the monitor + `BM_QUEUE`).
fn opts<R>(c: &mut Cpu, st: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    read_audio_base(c, st, SND_PLAY_OPTS, f)
}

/// Change the play options `st`.
fn opts_mut(c: &mut Cpu, st: u32, f: impl FnOnce(&mut SsxAudio)) {
    with_audio_base(c, st, SND_PLAY_OPTS, f)
}

/// `mInst`: the queue's count, as the word the old body loaded.
fn opts_inst(c: &mut Cpu, st: u32) -> u32 {
    opts(c, st, |a| a.opts_inst as u32)
}

/// `mPosition[index] = value`: the array is inline in the options (four entries); an index past
/// them writes the guest bytes after it, as the old body did.
fn set_position(c: &mut Cpu, st: u32, index: u32, value: u32) {
    if (index as usize) < 4 {
        opts_mut(c, st, |a| a.opts_position[index as usize] = value);
    } else {
        wr32(
            c,
            st.wrapping_add(POSITION_OFFSET)
                .wrapping_add(index.wrapping_mul(4)),
            value,
        );
    }
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- 0x002b7848 cWorldSound_Update -------------------------------------------------------------

/// `void cWorldSound_Update(cWorldSound* self, void* listener, int index)` (0x2b7848): refresh
/// the listener's nearby-emitter list (`self + index * 0x120`), then process each of its entries
/// (the count is reloaded every round, as the old loop does). The listener argument is passed
/// through to `cWorldSound_RefreshNearbyEmitters(list, listener)`.
pub fn c_world_sound_update(c: &mut Cpu, self_ptr: u32, listener: u32, index: u32) -> R<()> {
    let list = self_ptr.wrapping_add(index.wrapping_mul(WS_LIST_STRIDE));
    crate::worldtriggermanager_3::call_world_sound_refresh_nearby_emitters(c, list, listener)?;
    let mut count = c.read_object::<WorldSoundList, _>(list, |l| l.count) as i32 as i64;
    if count > 0 {
        let mut i: u32 = 0;
        loop {
            // The count is re-read each round, as the old body did: `ProcessEmitter` callees
            // can remove emitters from the list while it walks.
            let entry = crate::sound_state::world_sound_list_entry(c, list, i);
            if entry != 0 {
                crate::worldtriggermanager_3::call_c_world_sound_process_emitter(
                    c, self_ptr, listener, index, entry,
                )?;
            }
            i = i.wrapping_add(1);
            count = c.read_object::<WorldSoundList, _>(list, |l| l.count) as i32 as i64;
            if !((sx(i) as i64) < count) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, WS_UPDATE_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- 0x002b82b8 WorldSound_ComputeFalloff ------------------------------------------------------

/// `float WorldSound_ComputeFalloff(float curve, float t)` (0x2b82b8): the volume of a world
/// sound at normalised distance `t` for falloff curve `(int)curve` (truncating conversion), all
/// operations in `FpuF32` in the original order. The result is returned and left in `f13`/`f0`.
pub fn world_sound_compute_falloff(c: &mut Cpu, curve: FpuF32, t: FpuF32) -> FpuF32 {
    let curve_i = curve.to_i32();
    let result = if !(0..6).contains(&curve_i) {
        FpuF32::ZERO
    } else {
        match curve_i {
            // 1 - t*t
            0 => FpuF32::ONE - t * t,
            // 1 - t / (1.5 - t/2)
            1 => {
                let half_t = t * FpuF32(0x3f00_0000);
                let d = FpuF32(0x3fc0_0000) - half_t;
                FpuF32::ONE - t.div(d)
            }
            // 1 - t
            2 => FpuF32::ONE - t,
            // u / (1.5 - u/2), u = 1 - t
            3 => {
                let u = FpuF32::ONE - t;
                let half_u = u * FpuF32(0x3f00_0000);
                let d = FpuF32(0x3fc0_0000) - half_u;
                u.div(d)
            }
            // (1 - t)^2
            4 => {
                let u = FpuF32::ONE - t;
                u * u
            }
            // full volume up to the knee, then a linear ramp to zero
            5 => {
                let gp = c.g[GP][0] as u32;
                let knee = FpuF32(c.bus.read32(gp.wrapping_sub(FALLOFF_KNEE)));
                if t.le(knee) {
                    FpuF32::ONE
                } else {
                    let slope = FpuF32(c.bus.read32(gp.wrapping_sub(FALLOFF_KNEE_SLOPE)));
                    (FpuF32::ONE - t) * slope
                }
            }
            _ => FpuF32::ZERO,
        }
    };
    c.f[13] = result.0;
    c.f[0] = result.0;
    result
}

// --- 0x002b5f60 WorldTriggerManager_PlayTriggerSound ---------------------------

/// `int WorldTriggerManager_PlayTriggerSound(WorldTriggerManager* m, void* event, int id,
/// Rider* rider, int volume)` (0x2b5f60): play world trigger `id`. Muted triggers (type 3) return
/// -1. A new `event` different from the last one first marks its flagged triggers as played. The
/// trigger's info (legacy `WorldTriggerManager_GetTriggerInfo`) gives the bank and sample; they
/// are pushed on the audio system's bank-monitor queue with the channel-7 gain and, for a rider,
/// the position source and listener, then `Audio_PlayPushedSound` is called. Returns the play
/// handle or -1.
///
/// The trigger info (`bank`, `sample`, the "no audio" word and the answer) is the owned
/// `TriggerPatch` of `trigger_to_patch_value` (`GetTriggerInfo`'s core): no guest-stack
/// out-record. The old body's call also cleared the "no audio" word first; that word is the
/// core's `no_audio`.
pub fn world_trigger_manager_play_trigger_sound(
    c: &mut Cpu,
    manager: u32,
    event: u32,
    id: u32,
    rider: u32,
    volume: u32,
) -> R<u32> {
    let triggers = c.read_object::<WorldTriggerManager, _>(manager, |m| m.trigger_table);
    let trigger_type = rd32(c, triggers.wrapping_add(id.wrapping_shl(3)));
    if trigger_type == WTM_TYPE_MUTED {
        return Ok(u32::MAX);
    }

    if event != 0 {
        let last_event = c.read_object::<WorldTriggerManager, _>(manager, |m| m.last_hit_object);
        if event == last_event {
            c.object::<WorldTriggerManager>(manager).last_hit_object = event;
        } else {
            let flagged =
                crate::worldtriggermanager::call_world_trigger_manager_any_trigger_flagged(
                    c, manager, event,
                )?;
            if flagged != 0 {
                crate::worldtriggermanager::call_world_trigger_manager_mark_played(
                    c, manager, event,
                )?;
            }
            c.object::<WorldTriggerManager>(manager).last_hit_object = event;
        }
    }

    // The trigger's info is the owned `TriggerPatch` of `trigger_to_patch_value` (the viewport
    // argument is 1, `check` is clear), so there is no out-record on the stack.
    let info = trigger_to_patch_value(c, manager, sx(id) as u64, 1, 0)?;
    if info.found as u32 == 0 {
        return Ok(u32::MAX);
    }
    if info.no_audio != 0 {
        return Ok(u32::MAX);
    }
    // Push a new entry on the monitor's queue.
    let sys = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    // `check` is clear, so every path of the lookup wrote both words.
    let bank = info.bank.unwrap_or(0);
    let sample = info.patch.unwrap_or(0);
    let monitor = vbase(c, sys.wrapping_add(AUDIO_MONITOR));
    let queue = monitor.wrapping_add(BM_QUEUE);

    let count_old = opts_inst(c, queue);
    opts_mut(c, queue, |a| a.opts_inst = count_old.wrapping_add(1) as i32);
    let count = opts_inst(c, queue);
    let records = opts(c, queue, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(BM_RECORD_SIZE));
    for k in 0..3u32 {
        let src = monitor
            .wrapping_add(BM_TEMPLATE_OFFSET)
            .wrapping_add(k.wrapping_mul(8));
        let q = Addr(src).read_u64_unaligned(c);
        Addr(record.wrapping_add(k.wrapping_mul(8))).write_u64_unaligned(c, q);
    }

    // Inline handles[count] = 0, table 0x34[count] = 0.
    let c_handles = opts_inst(c, queue);
    set_position(c, queue, c_handles, 0);
    let c34 = opts_inst(c, queue);
    let t34 = opts(c, queue, |a| a.opts_pos_static);
    wr32(c, t34.wrapping_add(c34.wrapping_mul(4)), 0);

    // table 0x38[count] = sign-extended first byte of the record.
    let c38 = opts_inst(c, queue);
    let rec_slot =
        opts(c, queue, |a| a.opts_current).wrapping_add(c38.wrapping_mul(BM_RECORD_SIZE));
    let first_byte = c.lb(rec_slot);
    let t38 = opts(c, queue, |a| a.opts_base_vol);
    wr32(c, t38.wrapping_add(c38.wrapping_mul(4)), first_byte as u32);

    // table 0x3c[count] = 0.
    let c3c = opts_inst(c, queue);
    let t3c = opts(c, queue, |a| a.opts_vol_control);
    wr32(c, t3c.wrapping_add(c3c.wrapping_mul(4)), 0);

    // memset(&queue.slots[count], 0, 8).
    let c_slots = opts_inst(c, queue);
    let slots_dest = queue
        .wrapping_add(c_slots.wrapping_mul(8))
        .wrapping_add(Q_SLOTS);
    c.lend_at(&[slots_dest], |c| {
        ssx3_game_libc::mem::call_memset(c, slots_dest, 0, 8)
    })?;

    // The entry's parameters (the old body sets these five registers, then stores).
    let c60 = opts_inst(c, queue);
    let t60 = opts(c, queue, |a| a.opts_ptr);
    wr32(c, t60.wrapping_add(c60.wrapping_mul(4)), 0);

    let c64 = opts_inst(c, queue);
    let t64 = opts(c, queue, |a| a.opts_viewport);
    wr32(c, t64.wrapping_add(c64.wrapping_mul(4)), 0);

    let c68 = opts_inst(c, queue);
    let t68 = opts(c, queue, |a| a.opts_vanish);
    wr32(c, t68.wrapping_add(c68.wrapping_mul(4)), 0);

    let c6c = opts_inst(c, queue);
    let t6c = opts(c, queue, |a| a.opts_radius);
    wr32(c, t6c.wrapping_add(c6c.wrapping_mul(4)), 0);

    let c70a = opts_inst(c, queue);
    let t70a = opts(c, queue, |a| a.opts_delay);
    wr32(
        c,
        t70a.wrapping_add(c70a.wrapping_mul(16)).wrapping_add(4),
        0,
    );
    let c70b = opts_inst(c, queue);
    let t70b = opts(c, queue, |a| a.opts_delay);
    wr32(c, t70b.wrapping_add(c70b.wrapping_mul(16)), 0x64);
    let c70c = opts_inst(c, queue);
    let t70c = opts(c, queue, |a| a.opts_delay);
    wr32(
        c,
        t70c.wrapping_add(c70c.wrapping_mul(16)).wrapping_add(8),
        0x5a,
    );
    let c70d = opts_inst(c, queue);
    let t70d = opts(c, queue, |a| a.opts_delay);
    wr32(
        c,
        t70d.wrapping_add(c70d.wrapping_mul(16)).wrapping_add(0xc),
        0x32,
    );

    let c74 = opts_inst(c, queue);
    let t74 = opts(c, queue, |a| a.opts_external_vol);
    wr32(c, t74.wrapping_add(c74.wrapping_mul(4)), 0);
    let c80 = opts_inst(c, queue);
    let t80 = opts(c, queue, |a| a.opts_two_player_pan);
    wr32(c, t80.wrapping_add(c80.wrapping_mul(4)), 0);
    let c84 = opts_inst(c, queue);
    let t84 = opts(c, queue, |a| a.opts_two_player_side);
    wr32(c, t84.wrapping_add(c84.wrapping_mul(4)), 0);
    let c78 = opts_inst(c, queue);
    let t78 = opts(c, queue, |a| a.opts_map_to_max_vol);
    wr32(c, t78.wrapping_add(c78.wrapping_mul(4)), 0x7f);
    let c7c = opts_inst(c, queue);
    let t7c = opts(c, queue, |a| a.opts_close_on_end);
    wr32(c, t7c.wrapping_add(c7c.wrapping_mul(4)), 0x1);

    // sys->pushBank[count] = bank; sys->pushSample[count] = sample.
    let m_bank = vbase(c, sys.wrapping_add(AUDIO_MONITOR));
    let bank_count = opts_inst(c, m_bank.wrapping_add(BM_QUEUE));
    let push_bank = read_audio(c, sys, |a| a.bank_sys_bank);
    wr32(c, push_bank.wrapping_add(bank_count.wrapping_mul(4)), bank);
    let m_sample = vbase(c, sys.wrapping_add(AUDIO_MONITOR));
    let sample_count = opts_inst(c, m_sample.wrapping_add(BM_QUEUE));
    let push_sample = read_audio(c, sys, |a| a.bank_sys_patch);
    wr32(
        c,
        push_sample.wrapping_add(sample_count.wrapping_mul(4)),
        sample,
    );

    // queue.volume[count] = volume; record.volume = clamp(volume, 0, 127).
    let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let root = vbase(c, audio.wrapping_add(AUDIO_CHANNELS));
    let monitor2 = vbase(c, root);
    let queue2 = monitor2.wrapping_add(BM_QUEUE);
    let v_count = opts_inst(c, queue2);
    let v_table = opts(c, queue2, |a| a.opts_base_vol);
    wr32(c, v_table.wrapping_add(v_count.wrapping_mul(4)), volume);

    let rec_index = opts_inst(c, queue2);
    let vol_index = opts_inst(c, queue2);
    let vol_table = opts(c, queue2, |a| a.opts_base_vol);
    let rec_base = opts(c, queue2, |a| a.opts_current);
    let vol_word = c.lw(vol_table.wrapping_add(vol_index.wrapping_mul(4))) as i64;
    let rec_ptr = rec_base.wrapping_add(rec_index.wrapping_mul(BM_RECORD_SIZE));
    let clamped: u64 = if vol_word < 127 {
        let idx = opts_inst(c, queue2);
        let table = opts(c, queue2, |a| a.opts_base_vol);
        let word = c.lw(table.wrapping_add(idx.wrapping_mul(4))) as i64;
        if word < 0 {
            0
        } else {
            let idx2 = opts_inst(c, queue2);
            let table2 = opts(c, queue2, |a| a.opts_base_vol);
            let word2 = c.lw(table2.wrapping_add(idx2.wrapping_mul(4))) as i64;
            if word2 < 127 {
                let idx3 = opts_inst(c, queue2);
                let table3 = opts(c, queue2, |a| a.opts_base_vol);
                c.lbu(table3.wrapping_add(idx3.wrapping_mul(4)))
            } else {
                0x7f
            }
        }
    } else {
        let idx = opts_inst(c, queue2);
        let table = opts(c, queue2, |a| a.opts_base_vol);
        let word = c.lw(table.wrapping_add(idx.wrapping_mul(4))) as i64;
        if word < 127 {
            let idx2 = opts_inst(c, queue2);
            let table2 = opts(c, queue2, |a| a.opts_base_vol);
            c.lbu(table2.wrapping_add(idx2.wrapping_mul(4)))
        } else {
            0x7f
        }
    };
    c.sb(rec_ptr, clamped);

    // queue.gain[count] = SSXAudioSystem_GetChannelGainPtr(sys, 7, 0).
    let audio1 = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let root1 = vbase(c, audio1.wrapping_add(AUDIO_CHANNELS));
    let audio2 = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, audio2, 7, 0)?;
    let gain_monitor = vbase(c, root1);
    let gain_count = opts_inst(c, gain_monitor.wrapping_add(BM_QUEUE));
    let gain_table = opts(c, gain_monitor.wrapping_add(BM_QUEUE), |a| {
        a.opts_vol_control
    });
    wr32(c, gain_table.wrapping_add(gain_count.wrapping_mul(4)), gain);

    if rider != 0 {
        // A rider: the position source (rider + 0x110), its listener, and the
        // "positional" flag.
        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let root = vbase(c, audio.wrapping_add(AUDIO_CHANNELS));
        let monitor = vbase(c, root);
        let count = opts_inst(c, monitor.wrapping_add(BM_QUEUE));
        let source = rider.wrapping_add(RIDER_POS_SOURCE);
        set_position(c, monitor.wrapping_add(BM_QUEUE), count, source);

        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let root = vbase(c, audio.wrapping_add(AUDIO_CHANNELS));
        let audio2 = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let listener =
            crate::ssxaudio_3::call_ssx_audio_system_get_rider_listener_index(c, audio2, rider)?;
        let monitor = vbase(c, root);
        let count = opts_inst(c, monitor.wrapping_add(BM_QUEUE));
        let listener_table = opts(c, monitor.wrapping_add(BM_QUEUE), |a| a.opts_viewport);
        wr32(
            c,
            listener_table.wrapping_add(count.wrapping_mul(4)),
            listener,
        );

        let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
        let root = vbase(c, audio.wrapping_add(AUDIO_CHANNELS));
        let monitor = vbase(c, root);
        let count = opts_inst(c, monitor.wrapping_add(BM_QUEUE));
        let flag_table = opts(c, monitor.wrapping_add(BM_QUEUE), |a| a.opts_pos_static);
        wr32(c, flag_table.wrapping_add(count.wrapping_mul(4)), 0x1);
    }

    // return Audio_PlayPushedSound(sys).
    let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    crate::soundsys_15::call_audio_play_pushed_sound(c, audio)
}

// --- 0x002b8190 cWorldSound_GetTriggerIds ------------------------------------------------------

/// `void cWorldSound_GetTriggerIds(cWorldSound* self, WorldSound* obj, int* o0, int* o1,
/// int* o2, int* o3)` (0x2b8190): walk the trigger records (`{type, id}` with a type-dependent
/// stride) and copy the id of each of the first four into the four output words (0 when there
/// are fewer). The record-pointer list the old body kept in its stack frame is a Rust `Vec`
/// here; the outputs are zeroed before any id is stored, as before.
pub fn world_sound_get_trigger_ids(c: &mut Cpu, obj: u32, o0: u32, o1: u32, o2: u32, o3: u32) {
    let records = trigger_records(c, obj);
    wr32(c, o0, 0);
    wr32(c, o1, 0);
    wr32(c, o2, 0);
    wr32(c, o3, 0);
    for (i, &rec) in records.iter().enumerate() {
        let id = rd32(c, rec.wrapping_add(4));
        match i {
            0 => wr32(c, o0, id),
            1 => wr32(c, o1, id),
            2 => wr32(c, o2, id),
            3 => wr32(c, o3, id),
            _ => {}
        }
    }
}

/// The owned-result core of `cWorldSound_GetTriggerIds`: the ids of the first four trigger
/// records of `obj` (0 when there are fewer), for typed callers whose four-id vector is a Rust
/// value (`WorldTriggerManager_AnyTriggerFlagged`). Same reads as the pointer form, without the
/// output stores.
pub fn world_sound_trigger_ids_value(c: &mut Cpu, obj: u32) -> [u32; 4] {
    let records = trigger_records(c, obj);
    let mut ids = [0u32; 4];
    for (slot, &rec) in ids.iter_mut().zip(records.iter()) {
        *slot = rd32(c, rec.wrapping_add(4));
    }
    ids
}

/// The record pointers of `obj`'s trigger list: `{type, id}` records with a type-dependent
/// stride, `count` of them (none when `count <= 0`).
fn trigger_records(c: &mut Cpu, obj: u32) -> Vec<u32> {
    let tdata = rd32(c, obj.wrapping_add(OC325_SOUND_TDATA));
    let hdr = rd32(c, tdata.wrapping_add(OC325_TRIGGER_HDR));
    let count = c.lw(hdr.wrapping_add(4)) as i64;
    let offset_words = rd32(c, hdr);
    let mut ptr = hdr
        .wrapping_add(8)
        .wrapping_add(offset_words.wrapping_shl(2));
    let mut records: Vec<u32> = Vec::new();
    if count > 0 {
        for _ in 0..count {
            let ty = rd32(c, ptr);
            records.push(ptr);
            let stride = match ty {
                0 => OC325_TRIGGER_STRIDE[0],
                1 => OC325_TRIGGER_STRIDE[1],
                2 => OC325_TRIGGER_STRIDE[2],
                3 => OC325_TRIGGER_STRIDE[3],
                _ => 0,
            };
            ptr = ptr.wrapping_add(stride);
        }
    }
    records
}

// --- 0x002b5758 WorldTriggerInstance_Stop -----------------------------------------------------

/// `void WorldTriggerInstance_Stop(sWorldTrigger70* t)` (0x2b5758): stop the trigger's
/// crowd-audio source or sound instance (fading it out over 0.25 s), then reset the handle to
/// -1, deactivate it with the global active byte, and clear the sound words/fade to -1.0f.
pub fn world_trigger_instance_stop(c: &mut Cpu, this: u32) -> R<()> {
    type Wti = WorldTriggerInstance;
    let crowd = c.read_object::<Wti, _>(this, |i| i.crowd) != 0;
    if crowd {
        let handle = c.read_object::<Wti, _>(this, |i| i.audio_handle);
        if handle != WTI_NO_HANDLE {
            let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
            let handle = c.read_object::<Wti, _>(this, |i| i.audio_handle);
            crate::soundsys_7::call_crowd_audio_remove_source(c, audio, handle, FADE_QUARTER)?;
        }
    } else {
        let handle = c.read_object::<Wti, _>(this, |i| i.audio_handle);
        if handle != WTI_NO_HANDLE {
            let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
            let root = vbase(c, audio.wrapping_add(AUDIO_CHANNELS));
            let monitor = vbase(c, root);
            let handle = c.read_object::<Wti, _>(this, |i| i.audio_handle);
            crate::bank_lookup::call_bank_monitor_stop_handle(
                c,
                monitor.wrapping_add(BM_QUEUE),
                handle,
                1,
                FADE_QUARTER,
            )?;
        }
    }
    c.f[0] = MINUS_ONE_F32;
    let active = c.lbu(ACTIVE_BYTE_GLOBAL);
    c.bus.write8(this.wrapping_add(0x40), active as u8);
    let inst = c.object::<Wti>(this);
    inst.audio_handle = u32::MAX;
    inst.last_frame = MINUS_ONE_F32;
    inst.decrease = 0;
    inst.bank_ref = 0;
    inst.patch_ref = 0;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_world_sound_update(c: &mut Cpu) {
    adapt(c, e_c_world_sound_update)
}

fn e_c_world_sound_update(c: &mut Cpu, a: &Args) -> Done {
    c_world_sound_update(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_world_sound_compute_falloff(c: &mut Cpu) {
    let curve = farg(c, 0);
    let t = farg(c, 1);
    let result = world_sound_compute_falloff(c, curve, t);
    c.f[0] = result.0;
    c.f[13] = result.0;
    ret(c);
}

fn a_world_sound_get_trigger_ids(c: &mut Cpu) {
    adapt(c, e_world_sound_get_trigger_ids)
}

fn e_world_sound_get_trigger_ids(c: &mut Cpu, a: &Args) -> Done {
    world_sound_get_trigger_ids(c, a.w(1), a.w(2), a.w(3), a.w(4), a.w(5));
    Ok(Out::VOID)
}

fn a_world_trigger_instance_stop(c: &mut Cpu) {
    adapt(c, e_world_trigger_instance_stop)
}

fn e_world_trigger_instance_stop(c: &mut Cpu, a: &Args) -> Done {
    world_trigger_instance_stop(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_world_trigger_manager_play_trigger_sound(c: &mut Cpu) {
    adapt(c, e_world_trigger_manager_play_trigger_sound)
}

fn e_world_trigger_manager_play_trigger_sound(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_trigger_manager_play_trigger_sound(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// cWorldSound_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_sound_update(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b7848;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_sound_update)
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
        let r = c_world_sound_update(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldTriggerInstance_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_trigger_instance_stop(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b5758;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_trigger_instance_stop)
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
        let r = world_trigger_instance_stop(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldSound_ComputeFalloff called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_sound_compute_falloff(
    c: &mut Cpu,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b82b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_sound_compute_falloff)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [0, 0, 0, 0, 0, 0, 0, 0], [f0, f1, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let curve = ssx3_game_base::ps2f::FpuF32(f0);
        let t = ssx3_game_base::ps2f::FpuF32(f1);
        let result = world_sound_compute_falloff(c, curve, t);
        c.f[0] = result.0;
        c.f[13] = result.0;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_7848, a_c_world_sound_update, "cWorldSound_Update"),
    (
        0x002b_82b8,
        a_world_sound_compute_falloff,
        "WorldSound_ComputeFalloff",
    ),
    (
        0x002b_8190,
        a_world_sound_get_trigger_ids,
        "cWorldSound_GetTriggerIds",
    ),
    (
        0x002b_5758,
        a_world_trigger_instance_stop,
        "WorldTriggerInstance_Stop",
    ),
    (
        0x002b_5f60,
        a_world_trigger_manager_play_trigger_sound,
        "WorldTriggerManager_PlayTriggerSound",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `worldtriggermanager_4`).
    const GATE: u32 = DATA + 0x2610;
    const MAGIC: u32 = 0x5e20_0052;
    const RESULT: u32 = DATA + 0x10100;

    const CFG: u32 = DATA + 0x10000;
    const CFG_AUDIO: u32 = 0x00;
    const CFG_FLAG: u32 = 0x14;
    const CFG_GAIN: u32 = 0x18;
    const CFG_LISTENER: u32 = 0x1c;
    const CFG_PLAY: u32 = 0x20;
    const CFG_MUTATE: u32 = 0x24;
    const CFG_AFTER: u32 = 0x28;
    const CFG_J_REFRESH_A1: u32 = 0x2c;
    const CFG_J_ENTRIES: u32 = 0x30;

    const UPDATE_ENTRY: u32 = 0x002b_7848;
    const FALLOFF_ENTRY: u32 = 0x002b_82b8;
    const PLAY_ENTRY: u32 = 0x002b_5f60;
    const IDS_ENTRY: u32 = 0x002b_8190;
    const STOP_ENTRY: u32 = 0x002b_5758;

    fn put(c: &mut Cpu, a: u32, v: u32) {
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
        fake_refresh s08 OVERRIDE_002B75D0 f_002b75d0__generated |c| {
            put(c, CFG + CFG_J_REFRESH_A1, c.g[A1][0] as u32);
            answer(c, 0)
        };
        fake_process s08 OVERRIDE_002B7908 f_002b7908__generated |c| {
            let seen = c.bus.read32(CFG + CFG_J_ENTRIES).rotate_left(5);
            let entry = c.g[A3][0] as u32;
            put(c, CFG + CFG_J_ENTRIES, seen ^ entry);
            if c.bus.read32(CFG + CFG_MUTATE) != 0 {
                let self_ = c.g[A0][0] as u32;
                let idx = c.g[A2][0] as u32;
                let list = self_.wrapping_add(idx.wrapping_mul(WS_LIST_STRIDE));
                let after = c.bus.read32(CFG + CFG_AFTER);
                c.bus.write32(list, after);
            }
            answer(c, 0)
        };
        fake_any_flagged s08 OVERRIDE_002B6740 f_002b6740__generated |c| {
            let v = c.bus.read32(CFG + CFG_FLAG);
            answer(c, v)
        };
        fake_mark_played s08 OVERRIDE_002B6868 f_002b6868__generated |c| answer(c, 0);
        fake_get_trigger_info s08 OVERRIDE_002B63D0 f_002b63d0__generated |c| {
            // The real `GetTriggerInfo`, folded: the typed side runs its core in Rust. The
            // fixtures keep to the types that call nothing (banked, unresolved, out of range).
            fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body)
        };
        fake_get_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            let v = c.bus.read32(CFG + CFG_AUDIO);
            answer(c, v)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dest = c.g[A0][0] as u32;
            let val = (c.g[A1][0] as u32) as u8;
            let n = (c.g[A2][0] as u32).min(0x100);
            for i in 0..n {
                c.bus.write8(dest.wrapping_add(i), val);
            }
            answer(c, dest)
        };
        fake_channel_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG + CFG_GAIN);
            answer(c, v)
        };
        fake_rider_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let v = c.bus.read32(CFG + CFG_LISTENER);
            answer(c, v)
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_PLAY);
            answer(c, v)
        };
        fake_crowd_remove s08 OVERRIDE_002A72D8 f_002a72d8__generated |c| answer(c, 0);
        fake_bank_stop s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| answer(c, 0);
    }

    // --- Harness and wrappers. -----------------------------------------------------------------

    fn new_update(c: &mut Cpu) {
        a_c_world_sound_update(c);
    }

    fn new_falloff(c: &mut Cpu) {
        a_world_sound_compute_falloff(c);
        let f0 = c.f[0];
        let f13 = c.f[13];
        c.bus.write32(RESULT, f0);
        c.bus.write32(RESULT + 4, f13);
    }

    fn new_play(c: &mut Cpu) {
        a_world_trigger_manager_play_trigger_sound(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ids(c: &mut Cpu) {
        a_world_sound_get_trigger_ids(c);
    }

    fn new_stop(c: &mut Cpu) {
        a_world_trigger_instance_stop(c);
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = sx(*v);
        }
    }

    /// A call-making fixture with the module's gated fakes armed.
    fn run_calls(typed: fn(&mut Cpu), entry: u32, seeds: u32, setup: fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            setup(c, &mut r, seed);
        });
    }

    /// A leaf fixture (no guest callees).
    fn run_leaf(typed: fn(&mut Cpu), entry: u32, seeds: u32, setup: fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                setup(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWorldSound_Update. -------------------------------------------------------------------
    // Branches: count 0, negative counts; count 1..4 with null and non-null entries; reloaded
    // count after ProcessEmitter changes the list; Refresh receives the listener in a1.

    fn setup_update(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put(c, CFG + CFG_MUTATE, 0);
        put(c, CFG + CFG_AFTER, 0);
        put(c, CFG + CFG_J_REFRESH_A1, 0);
        put(c, CFG + CFG_J_ENTRIES, 0);
        let self_ = DATA + 0x2_0000;
        let listener = DATA + 0x2_2000 + 0x10 * (seed % 8);
        let idx = seed % 3;
        let list = self_.wrapping_add(idx.wrapping_mul(WS_LIST_STRIDE));
        let count: u32 = match seed % 9 {
            0 => 0,
            1 => 0xffff_fffe,
            2 => 0xffff_ffff,
            _ => 1 + (seed / 9) % 4,
        };
        put(c, list, count);
        for i in 0..4u32 {
            let entry = if (seed % 5 == 0 && i == 0) || r.next_u32() % 3 != 0 {
                DATA + 0x2_4000 + 0x40 * i
            } else {
                0
            };
            put(c, list.wrapping_add(4).wrapping_add(4 * i), entry);
        }
        if seed % 5 == 0 && count > 0 && count < 0x8000_0000 {
            put(c, CFG + CFG_MUTATE, 1);
            put(c, CFG + CFG_AFTER, (seed / 5) % 3);
        }
        set_args(c, &[self_, listener, idx, r.next_u32() | 1]);
    }

    /// More entries than the list has ids: the words after them are its position and the next
    /// listener's list.
    #[test]
    fn entries_past_the_list_are_the_words_after_it() {
        use crate::sound_state::{WorldSoundList, adopt_stale};
        const LISTS: u32 = DATA + 0x2_0000;
        run_calls(new_update, UPDATE_ENTRY, 8, |c, r, seed| {
            setup_update(c, r, 0);
            for at in (0..2 * WS_LIST_STRIDE).step_by(4) {
                put(c, LISTS + at, r.next_u32());
            }
            put(c, LISTS, [68, 72][seed as usize % 2]);
            adopt_stale::<WorldSoundList>(c, LISTS);
            adopt_stale::<WorldSoundList>(c, LISTS + WS_LIST_STRIDE);
            put(c, CFG + CFG_MUTATE, 0);
            set_args(c, &[LISTS, DATA + 0x2_2000, 0]);
        });
    }

    #[test]
    fn c_world_sound_update_boundary() {
        run_calls(new_update, UPDATE_ENTRY, 60, setup_update);
    }

    // --- WorldSound_ComputeFalloff. ------------------------------------------------------------
    // Branches: curves 0..5 and out-of-range/fractional/negative; t around the 0.7 knee, below
    // and above; edge-case float curve.

    fn setup_falloff(c: &mut Cpu, r: &mut Rng, seed: u32) {
        elf_image(c);
        let curves = [
            0.0f32, 0.25, 0.999, 1.0, 1.5, 1.999, 2.0, 2.5, 3.0, 3.3, 4.0, 4.9, 5.0, 5.5, 6.0, 6.9,
            -0.0, -0.25, -1.0, -123.0,
        ];
        let ts = [
            0.0f32, 0.25, 0.5, 0.69, 0.7, 0.7001, 0.75, 1.0, 1.25, 2.0, -0.5, 5.0,
        ];
        let curve = if seed % 37 == 36 {
            r.edge_f32()
        } else {
            curves[(seed as usize) % curves.len()].to_bits()
        };
        let t = ts[((seed as usize) / curves.len()) % ts.len()].to_bits();
        c.f[12] = curve;
        c.f[13] = t;
        put(c, RESULT, 0);
        put(c, RESULT + 4, 0);
    }

    #[test]
    fn world_sound_compute_falloff_boundary() {
        run_leaf(new_falloff, FALLOFF_ENTRY, 240, setup_falloff);
    }

    // --- cWorldSound_GetTriggerIds. ------------------------------------------------------------
    // Branches: count 0 and negative (skip loops); 1..4 records; types 0..3 (strides
    // 0x1c/0x30/0x30/0x18) and unknown/negative types (stride 0); aliased output pointers.

    fn setup_ids(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let obj = DATA + 0x2_0000;
        let tdata = DATA + 0x2_0100;
        let hdr = DATA + 0x2_0200;
        let recs = DATA + 0x2_1000;
        let out = DATA + 0x2_2000;
        put(c, obj + OC325_SOUND_TDATA, tdata);
        put(c, tdata + OC325_TRIGGER_HDR, hdr);
        put(c, hdr, recs.wrapping_sub(hdr.wrapping_add(8)) >> 2);
        let n = (seed % 5) as usize;
        let count: u32 = if seed % 11 == 10 {
            0xffff_ffff
        } else {
            seed % 5
        };
        put(c, hdr + 4, count);
        let strides = OC325_TRIGGER_STRIDE;
        let mut p = recs;
        for i in 0..n {
            let ty: u32 = if i + 1 == n && (seed / 5) % 2 == 1 {
                match (seed / 7) % 4 {
                    0 => 4,
                    1 => 7,
                    2 => 0xffff_ffff,
                    _ => 0x8000_0000,
                }
            } else {
                ((seed as usize + i) % 4) as u32
            };
            put(c, p, ty);
            put(c, p.wrapping_add(4), r.next_u32());
            let stride = if ty < 4 { strides[ty as usize] } else { 0 };
            p = p.wrapping_add(stride);
        }
        let o = match seed % 5 {
            0 => (out, out + 4, out + 8, out + 0xc),
            1 => (out, out, out + 8, out + 0xc),
            2 => (out, out + 4, out + 4, out + 0xc),
            3 => (out, out + 4, out + 8, out),
            _ => (out + 0xc, out + 8, out + 4, out),
        };
        for k in 0..4u32 {
            put(c, out + 4 * k, r.next_u32());
        }
        set_args(c, &[0, obj, o.0, o.1, o.2, o.3]);
    }

    #[test]
    fn c_world_sound_get_trigger_ids_boundary() {
        run_leaf(new_ids, IDS_ENTRY, 160, setup_ids);
    }

    // --- WorldTriggerInstance_Stop. ------------------------------------------------------------
    // Branches: crowd source (RemoveSource) vs sound instance (StopHandle) vs neither; handle
    // -9999 vs other values; global active byte 0/1/0x80/random.

    fn setup_stop(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let self_ = DATA + 0x2_0000;
        let audio = DATA + 0x2_1000;
        let streams = DATA + 0x2_2000;
        let monitor = DATA + 0x2_3000;
        put(c, CFG + CFG_AUDIO, audio);
        put(c, audio + AUDIO_CHANNELS, streams);
        put(c, streams, monitor);
        put(c, monitor + BM_QUEUE, 0x1122_3344);
        let crowd = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
        let handle = if seed % 3 == 0 {
            WTI_NO_HANDLE
        } else {
            let mut h = match seed % 7 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0x7fff_ffff,
                3 => 0x8000_0000,
                _ => r.next_u32(),
            };
            if h == WTI_NO_HANDLE {
                h = 1;
            }
            h
        };
        put(c, self_ + WTI_HANDLE, handle);
        put(c, self_ + WTI_CROWD, crowd);
        put(c, self_ + WTI_ACTIVE, r.next_u32());
        put(c, self_ + WTI_SND, r.next_u32());
        put(c, self_ + WTI_SND + 4, r.next_u32());
        put(c, self_ + WTI_FADE, r.next_u32());
        put(c, self_ + WTI_SND + 0xc, r.next_u32());
        let active = match seed % 4 {
            0 => 0u8,
            1 => 1u8,
            2 => 0x80u8,
            _ => (r.next_u32() & 0xff) as u8,
        };
        c.bus.write8(ACTIVE_BYTE_GLOBAL, active);
        set_args(c, &[self_, r.next_u32(), r.next_u32(), r.next_u32()]);
        adopt_vbases_on(c, seed, &[audio + AUDIO_CHANNELS, streams]);
    }

    /// On about half the seeds (a hash of the seed): the virtual-base words at `words` are live
    /// typed words with wrong bytes behind them, after every raw write of the fixture.
    fn adopt_vbases_on(c: &mut Cpu, seed: u32, words: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for &w in words {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, w);
            }
        }
    }

    #[test]
    fn world_trigger_instance_stop_boundary() {
        run_calls(new_stop, STOP_ENTRY, 80, setup_stop);
    }

    // --- WorldTriggerManager_PlayTriggerSound. -------------------------------------------------
    // Branches: muted (type 3); event null/same/new with AnyTriggerFlagged false/true and
    // MarkPlayed; the trigger info not found (unresolved type, id past the count) and found
    // (banked: the bank and patch words of the record; the old body's `GetTriggerInfo` runs real
    // code, folded); volume negative / 0 / 0..126 / 127 / 128 / large; rider absent and present;
    // push queue count 0..2. Not reached: the random type and the PA announcement (they call the
    // audio system from inside the lookup) and so the "no audio" early return.

    fn setup_play(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mgr = DATA + 0x1_1000;
        let triggers = DATA + 0x1_2000;
        let event = DATA + 0x1_3000;
        let rider = DATA + 0x1_3200;
        let audio = DATA + 0x1_4000;
        let root = DATA + 0x1_5000;
        let monitor = DATA + 0x1_6000;
        let records = DATA + 0x1_7000;
        let t34 = DATA + 0x1_7200;
        let t38 = DATA + 0x1_7300;
        let t3c = DATA + 0x1_7400;
        let t60 = DATA + 0x1_7500;
        let t64 = DATA + 0x1_7600;
        let t68 = DATA + 0x1_7700;
        let t6c = DATA + 0x1_7800;
        let t70 = DATA + 0x1_7900;
        let t74 = DATA + 0x1_7a00;
        let t78 = DATA + 0x1_7b00;
        let t7c = DATA + 0x1_7c00;
        let t80 = DATA + 0x1_7d00;
        let t84 = DATA + 0x1_7e00;
        let push_bank = DATA + 0x1_7f00;
        let push_sample = DATA + 0x1_8000;

        put(c, audio + AUDIO_MONITOR, monitor);
        put(c, audio + AUDIO_PUSH_BANK, push_bank);
        put(c, audio + AUDIO_PUSH_SAMPLE, push_sample);
        put(c, audio + AUDIO_CHANNELS, root);
        put(c, root, monitor);

        put(c, mgr + WTM_TRIGGERS, triggers);
        // The trigger count word (`+0x340`): 8, or 4 on some seeds (ids past it are out of range).
        put(c, mgr + 0x340, if seed % 5 == 4 { 4 } else { 8 });
        for i in 0..8u32 {
            let ty = if i == 0 {
                3
            } else if i == 1 {
                0
            } else if i == 2 || i == 3 {
                1
            } else {
                match (seed as u32 + i) % 3 {
                    0 => 3,
                    1 => 0,
                    _ => 1,
                }
            };
            put(c, triggers + 8 * i, ty);
            let obj = DATA + 0x1_9000 + 0x40 * i;
            put(c, triggers + 8 * i + 4, obj);
            // The banked record's bank and first patch.
            put(c, obj + 0x10, r.next_u32());
            put(c, obj + 0x14, r.next_u32());
        }
        let id = (seed % 8) as u32;
        let ev_case = ((seed / 24) % 5) as u32;
        let (event_ptr, last_event, flag) = match ev_case {
            0 => (0u32, event + 0x100, 0u32),
            1 => (event, event, 0),
            2 => (event, event + 0x100, 0),
            3 => (event, event + 0x100, 1),
            _ => (event, event, 1),
        };
        put(c, mgr + WTM_LAST_EVENT, last_event);
        put(c, CFG + CFG_FLAG, flag);

        let gain = DATA + 0x1_a000 + 0x20 * (seed % 4);
        let listener = r.next_u32() % 4;
        let play = r.next_u32();
        put(c, CFG + CFG_AUDIO, audio);
        put(c, CFG + CFG_GAIN, gain);
        put(c, CFG + CFG_LISTENER, listener);
        put(c, CFG + CFG_PLAY, play);
        put(c, CFG + CFG_MUTATE, 0);
        put(c, CFG + CFG_AFTER, 0);
        put(c, CFG + CFG_J_REFRESH_A1, 0);

        fill(c, r, monitor, 0x100);
        for k in 0..6u32 {
            let v = if k == 0 {
                r.next_u32() | 0x100
            } else {
                r.next_u32()
            };
            put(c, monitor + BM_TEMPLATE_OFFSET + 4 * k, v);
        }
        let queue = monitor + BM_QUEUE;
        for (off, addr) in [
            (Q_RECORDS, records),
            (Q_TABLE_34, t34),
            (Q_TABLE_38, t38),
            (Q_TABLE_3C, t3c),
            (Q_TABLE_60, t60),
            (Q_TABLE_64, t64),
            (Q_TABLE_68, t68),
            (Q_TABLE_6C, t6c),
            (Q_TABLE_70, t70),
            (Q_TABLE_74, t74),
            (Q_TABLE_78, t78),
            (Q_TABLE_7C, t7c),
            (Q_TABLE_80, t80),
            (Q_TABLE_84, t84),
        ] {
            put(c, queue + off, addr);
        }
        put(c, monitor + 0x1f4, seed % 3);
        fill(c, r, records, 0x1200 / 4);

        let volume = match ((seed / 8) % 8) as u32 {
            0 => r.next_u32() | 0x8000_0000,
            1 => 0,
            2 => 127,
            3 => 128,
            4 => 0x7fff_ffff,
            5 => r.next_u32() % 127,
            _ => r.next_u32() % 0x1000,
        };
        let rider_ptr = if seed % 3 != 0 { rider } else { 0 };
        set_args(c, &[mgr, event_ptr, id, rider_ptr, volume]);
        // `root` stays a guest word: the queue's audio-system view covers it (`attached_sounds`).
        adopt_vbases_on(c, seed, &[audio + AUDIO_MONITOR, audio + AUDIO_CHANNELS]);
    }

    #[test]
    fn world_trigger_manager_play_trigger_sound_boundary() {
        run_calls(new_play, PLAY_ENTRY, 120, setup_play);
    }
}
