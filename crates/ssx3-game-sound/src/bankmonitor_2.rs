//! `bankmonitor_2` (sound system, bank manager/monitor, audio and stream states).
//!
//! Native rewrites of the platform path commands, speech bank/instance/system helpers, the
//! music player and song-instance queries. Guest state keeps its addresses and offsets; calls to
//! register-level code stay `gcall` by address so the call log and arguments match. The platform
//! track and request statuses also have value forms for typed callers.

use crate::abi;
use crate::bankmonitor_15::song_stream_status;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::guest_call;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_sys::sndstrm::{RequestStatus, get_request_status_value};

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------
// Callees (register-level addresses).

const PATH_PLAT_REFRESH_STATUS: u32 = 0x002a_efa8;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SNDSTRM_SET_FX_ENABLE: u32 = 0x003b_8010;
const SND_SET_FX_ENABLE: u32 = 0x003b_8700;
const SNDSTRM_FADE_VOLUME: u32 = 0x003b_7eb0;
const SND_FADE_VOLUME: u32 = 0x003b_8530;
const SNDSTRM_SET_PITCH: u32 = 0x003b_7fb8;
const SND_SET_PITCH: u32 = 0x003b_8790;
const SPCH_REMOVE_BANK: u32 = 0x003d_6ca0;
const MEM_FREE: u32 = 0x0025_23a8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const SPCH_SHUTDOWN: u32 = 0x003d_67f8;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const SPEECH_BANK_LOAD: u32 = 0x002a_f960;
const SPEECH_INSTANCE_CTOR: u32 = 0x002a_fa68;
const SPEECH_INSTANCE_DTOR: u32 = 0x002a_fb38;
const PATH_SET_TRACK_CONTROL_VALUE: u32 = 0x003d_0d70;
const SONG_INSTANCE_GET_STREAM_HANDLE: u32 = 0x002b_2488;
const SONG_INSTANCE_GET_POSITION_MS: u32 = 0x002b_2600;
const SONG_INSTANCE_GET_BEAT_MS: u32 = 0x002b_2690;
const SNDSTRM_GET_REQUEST_STATUS: u32 = 0x003b_7c40;
const FMODF: u32 = 0x0040_d8d0;
const STRSTR: u32 = 0x0041_ad80;
const AUDIO_RAND: u32 = 0x002a_df60;

// ---------------------------------------------------------------------------
// Guest layouts.

/// The track/platform entry table (`PATH_PlatGetStatus` and friends).
const TRACK_TABLE: u32 = 0x004d_3e98;
/// `tPathPlayer`/`sMonSlot` fields used here.
const ENTRY_HANDLE: u32 = 0x0;
const ENTRY_PENDING: u32 = 0x8;
const ENTRY_VOLUME: u32 = 0xc;
const ENTRY_AUX: u32 = 0x10;
const ENTRY_LEVEL: u32 = 0x14;
const ENTRY_PAUSE: u32 = 0x18;
const ENTRY_F3C: u32 = 0x3c;
const ENTRY_F48: u32 = 0x48;
const ENTRY_F4C: u32 = 0x4c;
const ENTRY_F5C: u32 = 0x5c;
const ENTRY_F60: u32 = 0x60;
const ENTRY_IS_SOUND: u32 = 0x64;
const ENTRY_DIRTY: u32 = 0x65;
const ENTRY_SOUND: u32 = 0x6c;

/// `SpeechBank` fields.
const SPEECH_BANK_ID: u32 = 0x0;
const SPEECH_BANK_FLAG4: u32 = 0x4;
const SPEECH_BANK_STREAM: u32 = 0x44;
const SPEECH_BANK_HAS_STREAM: u32 = 0x48;

/// `SpeechInstance` fields.
const SPEECH_INSTANCE_BANKS: u32 = 0xf0;
const SPEECH_INSTANCE_BANK_ARRAY: u32 = 0xf4;
const SPEECH_INSTANCE_STREAM_SLOT: u32 = 0x4;

/// `SpeechSystem` fields.
const SPEECH_SYS_INSTANCES: u32 = 0x4;
const SPEECH_SYS_BUFFER: u32 = 0x8;
const SPEECH_GLOBAL_BANK_COUNT: u32 = 0x6c8;
const SPEECH_RNG_GP: u32 = 0x68c;

/// `SpeechSystem`'s ten event contexts at `sys + 0x18`.
const SPEECH_CTX_SLOTS: u32 = 0x18;
const SPEECH_CTX_SLOT_SIZE: u32 = 0x20;
const SPEECH_CTX_COUNT: u32 = 10;
const SPEECH_CTX_LIFE: u32 = 0x4;
const SPEECH_CTX_KEY_A: u32 = 0x8;
const SPEECH_CTX_KEY_B: u32 = 0xc;
const SPEECH_CTX_ARG_A3: u32 = 0x10;
const SPEECH_CTX_ARG_T0: u32 = 0x14;
const SPEECH_CTX_ARG_F12: u32 = 0x18;
const SPEECH_CTX_ARG_T1: u32 = 0x1c;
/// The lifetime in 60 Hz frames (3 s).
const SPEECH_CTX_LIFETIME_FRAMES: u32 = 0xb4;

/// `cSongConfiguration` field offsets and the seeded byte-table address.
const SONG_CONFIG_40: u32 = 0x40;
const SONG_CONFIG_44: u32 = 0x44;
const SONG_CONFIG_64: u32 = 0x64;
const SONG_CONFIG_68: u32 = 0x68;
const SONG_CONFIG_6C: u32 = 0x6c;
const SONG_CONFIG_70: u32 = 0x70;
const SONG_CONFIG_74: u32 = 0x74;
const SONG_CONFIG_78: u32 = 0x78;
const SONG_CONFIG_7C: u32 = 0x7c;
const SONG_CONFIG_80: u32 = 0x80;
const SONG_CONFIG_84: u32 = 0x84;
const SONG_CONFIG_88: u32 = 0x88;
const SONG_CONFIG_8C: u32 = 0x8c;
const SONG_CONFIG_90: u32 = 0x90;
const SONG_CONFIG_94: u32 = 0x94;
const SONG_CONFIG_98: u32 = 0x98;
const SONG_CONFIG_9C: u32 = 0x9c;
const SONG_CONFIG_A0: u32 = 0xa0;
const SONG_CONFIG_A4: u32 = 0xa4;
const SONG_CONFIG_A8: u32 = 0xa8;
const SONG_CONFIG_20: u32 = 0x20;
const SONG_CONFIG_VTABLE: u32 = 0x0048_3980;
const SONG_CONFIG_SOURCE_BYTES: u32 = 0x004a_35a8;

/// `MusicPlayer` and `SongInstance` fields.
const MP_SONG: u32 = 0x408;
const MP_ACTIVE: u32 = 0x418;
const MP_CURRENT_SONG: u32 = 0x3f0;
const MP_NAME_TABLE: u32 = 0x124;
const MP_SONG_COUNT: u32 = 0x3e4;
const MP_ENABLED_COUNT: u32 = 0x3e8;
const MP_MASK: u32 = 0x3f8;
const MP_GRID: u32 = 0x420;
const MP_COUNTERS: u32 = 0x920;
const MP_NAME_STRIDE: u32 = 0xb;
const MP_GRID_STRIDE: u32 = 0x14;
const MP_GRID_WORDS: u32 = 5;
const SONG_ROW_BYTES: u32 = 0x64;
const SONG_TITLE_OFFSET: u32 = 0x934;
const SONG_ARTIST_OFFSET: u32 = 0x2234;
const SONG_ALBUM_OFFSET: u32 = 0x3b34;
const SONG_VOLUME_BYTE: u32 = 0x40;
const SONG_FIELD54: u32 = 0x54;
const SONG_FADED: u32 = 0x48;
const SONG_LOOP_COUNT: u32 = 0x40;
const SONG_OBJECT_PTR: u32 = 0x0;

// ---------------------------------------------------------------------------
// Native bodies.

/// `int PATH_PlatGetStatus(int plat, int* elapsed, int* remaining)` (0x002af2f0): the handle that
/// platform track `plat` plays, or -8 without a player, and how far it is in milliseconds.
pub fn path_plat_get_status(c: &mut Cpu, index: u32, out_a: u32, out_b: u32) -> R<u32> {
    let Some(entry) = refreshed_player(c, index)? else {
        return Ok(NO_PLAYER);
    };
    let elapsed = c.lw(entry.wrapping_add(ENTRY_F48)) as u32;
    Addr(out_a).write_u32(c, elapsed);
    let remaining = c.lw(entry.wrapping_add(ENTRY_F4C)) as u32;
    Addr(out_b).write_u32(c, remaining);
    Ok(played_handle(c, entry))
}

/// What [`plat_status`] knows about a platform track with a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlatStatus {
    /// Negative for an error.
    pub handle: i32,
    pub elapsed_ms: u32,
    pub remaining_ms: u32,
}

/// [`path_plat_get_status`] for typed callers.
pub(crate) fn plat_status(c: &mut Cpu, index: u32) -> R<Option<PlatStatus>> {
    let Some(entry) = refreshed_player(c, index)? else {
        return Ok(None);
    };
    Ok(Some(PlatStatus {
        elapsed_ms: c.lw(entry.wrapping_add(ENTRY_F48)) as u32,
        remaining_ms: c.lw(entry.wrapping_add(ENTRY_F4C)) as u32,
        handle: played_handle(c, entry) as i32,
    }))
}

pub(crate) const NO_PLAYER: u32 = -8i32 as u32;

fn refreshed_player(c: &mut Cpu, index: u32) -> R<Option<u32>> {
    let entry = Addr(TRACK_TABLE.wrapping_add(index.wrapping_mul(4))).read_u32(c);
    if entry == 0 {
        return Ok(None);
    }
    if c.lb(entry.wrapping_add(ENTRY_DIRTY)) != 0 {
        gcall(c, PATH_PLAT_REFRESH_STATUS, [0])?;
    }
    Ok(Some(entry))
}

fn played_handle(c: &mut Cpu, entry: u32) -> u32 {
    match c.lw(entry.wrapping_add(ENTRY_F60)) as u32 {
        0 => c.lw(entry.wrapping_add(ENTRY_F5C)) as u32,
        main => main,
    }
}

/// `int PATH_PlatGetTrackVolume(int idx)` (0x002af428).
pub fn path_plat_get_track_volume(c: &mut Cpu, index: u32) -> R<u32> {
    let slot = TRACK_TABLE.wrapping_add(index.wrapping_mul(4));
    let entry = Addr(slot).read_u32(c);
    if entry == 0 {
        return Ok(0xffff_fff8);
    }
    if c.lb(entry.wrapping_add(ENTRY_DIRTY)) != 0 {
        gcall(c, PATH_PLAT_REFRESH_STATUS, [0])?;
    }
    let entry_after = Addr(slot).read_u32(c);
    Ok(c.lw(entry_after.wrapping_add(ENTRY_VOLUME)) as u32)
}

/// `int PATH_PlatGetTrackAuxSend(int index)` (0x002af4b0).
pub fn path_plat_get_track_aux_send(c: &mut Cpu, index: u32) -> u32 {
    let slot = TRACK_TABLE.wrapping_add(index.wrapping_mul(4));
    let entry = Addr(slot).read_u32(c);
    if entry == 0 {
        0xffff_fff8
    } else {
        c.lw(entry.wrapping_add(ENTRY_AUX)) as u32
    }
}

/// `int PATH_PlatSetTrackLevel(int track, int level)` (0x002af580).
pub fn path_plat_set_track_level(c: &mut Cpu, index: u32, level: u32) -> R<u32> {
    let slot = TRACK_TABLE.wrapping_add(index.wrapping_mul(4));
    let entry = Addr(slot).read_u32(c);
    let mut result = 0xffff_fff8u32;
    if entry != 0 {
        gcall(c, SND_LOCK, [])?;
        let is_sound = c.lb(entry.wrapping_add(ENTRY_IS_SOUND)) != 0;
        let handle = c.lw(entry.wrapping_add(ENTRY_HANDLE)) as u32;
        result = if is_sound {
            gcall(c, SND_SET_FX_ENABLE, [handle, level])?
        } else {
            gcall(c, SNDSTRM_SET_FX_ENABLE, [handle, level])?
        };
        gcall(c, SND_UNLOCK, [])?;
        Addr(entry.wrapping_add(ENTRY_LEVEL)).write_u32(c, level);
    }
    Ok(result)
}

/// `int PATH_PlatFadeVolume(int idx, int target, int time, int flags)` (0x002af608).
pub fn path_plat_fade_volume(
    c: &mut Cpu,
    index: u32,
    target: u32,
    time: u32,
    flags: u32,
) -> R<u32> {
    let slot = TRACK_TABLE.wrapping_add(index.wrapping_mul(4));
    let entry = Addr(slot).read_u32(c);
    let immediate = ((flags << 24) as i32) != 0;
    let mut result = 0u32;
    if !immediate {
        gcall(c, SND_LOCK, [])?;
        let is_sound = c.lb(entry.wrapping_add(ENTRY_IS_SOUND)) != 0;
        Addr(entry.wrapping_add(ENTRY_PENDING)).write_u32(c, target);
        result = if is_sound {
            let sound = Addr(entry.wrapping_add(ENTRY_SOUND)).read_u32(c);
            let (q, _) = abi::div(c, time, 10);
            let handle = Addr(sound.wrapping_add(4)).read_u32(c);
            gcall(c, SND_FADE_VOLUME, [handle, q, target])?
        } else {
            let handle = Addr(entry.wrapping_add(ENTRY_HANDLE)).read_u32(c);
            gcall(c, SNDSTRM_FADE_VOLUME, [handle, time, target])?
        };
        gcall(c, SND_UNLOCK, [])?;
    }
    Ok(result)
}

/// `void PATH_PlatSetPaused(int index, int pause)` (0x002af7a0).
pub fn path_plat_set_paused(c: &mut Cpu, index: u32, pause: u64) -> R<u32> {
    let slot = TRACK_TABLE.wrapping_add(index.wrapping_mul(4));
    let entry = Addr(slot).read_u32(c);
    let old_flag = if pause != 0 {
        let v = Addr(entry.wrapping_add(ENTRY_F3C)).read_u16(c) as u32;
        Addr(entry.wrapping_add(ENTRY_PAUSE)).write_u32(c, v);
        0
    } else {
        Addr(entry.wrapping_add(ENTRY_PAUSE)).read_u16(c) as u32
    };
    gcall(c, SND_LOCK, [])?;
    let is_sound = c.lb(entry.wrapping_add(ENTRY_IS_SOUND)) != 0;
    if is_sound {
        let sound = Addr(entry.wrapping_add(ENTRY_SOUND)).read_u32(c);
        let handle = Addr(sound.wrapping_add(4)).read_u32(c);
        gcall(c, SND_SET_PITCH, [handle, old_flag])?;
    } else {
        let handle = Addr(entry.wrapping_add(ENTRY_HANDLE)).read_u32(c);
        gcall(c, SNDSTRM_SET_PITCH, [handle, old_flag])?;
    }
    gcall(c, SND_UNLOCK, [])?;
    Addr(entry.wrapping_add(ENTRY_DIRTY)).write_u8(c, 1);
    Ok(0)
}

/// `SpeechBank* SpeechBank_ctor(SpeechBank* self)` (0x002af8e0): returns the whole `self`.
pub fn speech_bank_ctor(c: &mut Cpu, this: u64) -> u64 {
    let p = this as u32;
    Addr(p.wrapping_add(SPEECH_BANK_HAS_STREAM)).write_u32(c, 0);
    Addr(p.wrapping_add(SPEECH_BANK_ID)).write_u32(c, 0xffff_ffff);
    Addr(p.wrapping_add(SPEECH_BANK_STREAM)).write_u32(c, 0);
    Addr(p.wrapping_add(SPEECH_BANK_FLAG4)).write_u8(c, 0);
    this
}

/// `void SpeechBank_dtor(SpeechBank* self, int flags)` (0x002af900).
pub fn speech_bank_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    let id = c.lw(this.wrapping_add(SPEECH_BANK_ID)) as u32;
    gcall(c, SPCH_REMOVE_BANK, [id])?;
    let flags_low = flags & 1;
    if c.lw(this.wrapping_add(SPEECH_BANK_HAS_STREAM)) as u32 != 0 {
        let stream = c.lw(this.wrapping_add(SPEECH_BANK_STREAM)) as u32;
        gcall(c, MEM_FREE, [stream])?;
    }
    if flags_low != 0 {
        gcall(c, BUILTIN_DELETE, [this])
    } else {
        Ok(0)
    }
}

/// `bool SpeechBank_HasId(SpeechBank* b, int id)` (0x002afa58): whole 64-bit compare.
pub fn speech_bank_has_id(c: &mut Cpu, this: u32, id: u64) -> u32 {
    let word = c.lw(this.wrapping_add(SPEECH_BANK_ID));
    ((id ^ word) < 1) as u32
}

/// `SpeechInstance::AddBank(self, a, b, c)` (0x002b0348).
pub fn speech_instance_add_bank(c: &mut Cpu, this: u32, a1: u32, a2: u32, a3: u32) -> R<u32> {
    let bank = gcall(c, SPEECH_BANK_LOAD, [a1, a2, a3, a3])?;
    let base = this.wrapping_add(SPEECH_INSTANCE_BANK_ARRAY);
    let count = Addr(this.wrapping_add(SPEECH_INSTANCE_BANKS)).read_u32(c);
    let addr = base.wrapping_add(count.wrapping_shl(2));
    Addr(addr).write_u32(c, bank);
    let count2 = Addr(this.wrapping_add(SPEECH_INSTANCE_BANKS)).read_u32(c);
    let addr2 = base.wrapping_add(count2.wrapping_shl(2));
    let stored = Addr(addr2).read_u32(c);
    let gp = c.g[GP][0] as u32;
    let global_addr = gp.wrapping_add(SPEECH_GLOBAL_BANK_COUNT);
    let mut result = Addr(global_addr).read_u32(c);
    if stored != 0 {
        Addr(this.wrapping_add(SPEECH_INSTANCE_BANKS)).write_u32(c, count2.wrapping_add(1));
        result = result.wrapping_add(1);
        Addr(global_addr).write_u32(c, result);
    }
    Ok(result)
}

/// `void SpeechSystem_Shutdown(SpeechSystem* self)` (0x002b0da0).
pub fn speechsystem_shutdown(c: &mut Cpu, sys: u32) -> R<()> {
    let mut index: u32 = 0;
    loop {
        let array = Addr(sys.wrapping_add(SPEECH_SYS_INSTANCES)).read_u32(c);
        let off = index.wrapping_mul(4);
        let inst = Addr(array.wrapping_add(off)).read_u32(c);
        if inst != 0 {
            gcall(c, SPEECH_INSTANCE_DTOR, [inst, 3])?;
        }
        let array_after = Addr(sys.wrapping_add(SPEECH_SYS_INSTANCES)).read_u32(c);
        index = index.wrapping_add(1);
        let more = ((index as i32) as i64) < 2;
        Addr(array_after.wrapping_add(off)).write_u32(c, 0);
        if !more {
            break;
        }
    }
    gcall(c, SPCH_SHUTDOWN, [])?;
    let buffer = Addr(sys.wrapping_add(SPEECH_SYS_BUFFER)).read_u32(c);
    gcall(c, MEM_FREE, [buffer])?;
    Addr(sys.wrapping_add(SPEECH_SYS_BUFFER)).write_u32(c, 0);
    Ok(())
}

/// `SpeechInstance* SPCH_CreateInstance(owner, id, a2, a3, t0, t1, t2)` (0x002b0e60).
#[allow(clippy::too_many_arguments)]
pub fn spch_create_instance(
    c: &mut Cpu,
    owner: u32,
    id: u32,
    a2: u32,
    a3: u32,
    t0: u32,
    t1: u32,
    t2: u32,
) -> R<u32> {
    let table = Addr(owner.wrapping_add(SPEECH_SYS_INSTANCES)).read_u32(c);
    let slot = table.wrapping_add(id.wrapping_shl(2));
    let mem = gcall(c, MEM_MAN_ALLOC, [0x904, 0x0048_33b8, 0, 0])?;
    let inst = gcall(c, SPEECH_INSTANCE_CTOR, [mem, id, a2, a3, t0, t1, t2])?;
    Addr(slot).write_u32(c, inst);
    Ok(inst)
}

/// `void* SpeechSystem_GetInstanceStreamSlot(SpeechSystem* sys, int slot)` (0x002b1220).
pub fn speech_system_get_instance_stream_slot(c: &mut Cpu, sys: u32, slot: u32) -> u32 {
    let table = Addr(sys.wrapping_add(SPEECH_SYS_INSTANCES)).read_u32(c);
    let inst = Addr(table.wrapping_add(slot.wrapping_shl(2))).read_u32(c);
    if inst == 0 {
        0xffff_ffff
    } else {
        c.lw(inst.wrapping_add(SPEECH_INSTANCE_STREAM_SLOT)) as u32
    }
}

/// `bool SpeechSystem_SetEventContext(sys, keyA, keyB, a3, t0, t1, f12, refresh)` (0x002b1458).
#[allow(clippy::too_many_arguments)]
pub fn speech_system_set_event_context(
    c: &mut Cpu,
    sys: u32,
    key_a: u64,
    key_b: u64,
    ctx_a3: u32,
    ctx_t0: u32,
    ctx_t1: u32,
    f12: FpuF32,
    refresh: u64,
) -> u32 {
    let slots = sys.wrapping_add(SPEECH_CTX_SLOTS);
    let life = ssx3_game_base::tick::ticks_from_frames60(c, SPEECH_CTX_LIFETIME_FRAMES);
    let mut first_free: Option<u32> = None;
    let mut index: u32 = 0;
    loop {
        let used_addr = slots.wrapping_add(index.wrapping_mul(SPEECH_CTX_SLOT_SIZE));
        let used = c.lw(used_addr);
        if used == 0 {
            if first_free.is_none() {
                first_free = Some(index);
            }
        } else {
            let ka = c.lw(used_addr.wrapping_add(SPEECH_CTX_KEY_A));
            if ka == key_a {
                let kb = c.lw(used_addr.wrapping_add(SPEECH_CTX_KEY_B));
                if kb == key_b {
                    if refresh == 0 {
                        return 0;
                    }
                    Addr(used_addr.wrapping_add(SPEECH_CTX_LIFE)).write_u32(c, life);
                    return 1;
                }
            }
        }
        index = index.wrapping_add(1);
        if !(index < SPEECH_CTX_COUNT) {
            break;
        }
    }
    let Some(free) = first_free else {
        return 0;
    };
    let slot_base = sys.wrapping_add(free.wrapping_shl(5));
    Addr(slot_base.wrapping_add(SPEECH_CTX_SLOTS)).write_u32(c, 1);
    Addr(slot_base.wrapping_add(SPEECH_CTX_SLOTS + SPEECH_CTX_LIFE)).write_u32(c, life);
    Addr(slot_base.wrapping_add(SPEECH_CTX_SLOTS + SPEECH_CTX_KEY_A)).write_u32(c, key_a as u32);
    Addr(slot_base.wrapping_add(SPEECH_CTX_SLOTS + SPEECH_CTX_KEY_B)).write_u32(c, key_b as u32);
    Addr(slot_base.wrapping_add(SPEECH_CTX_SLOTS + SPEECH_CTX_ARG_A3)).write_u32(c, ctx_a3);
    Addr(slot_base.wrapping_add(SPEECH_CTX_SLOTS + SPEECH_CTX_ARG_T0)).write_u32(c, ctx_t0);
    Addr(slot_base.wrapping_add(SPEECH_CTX_SLOTS + SPEECH_CTX_ARG_F12)).write_u32(c, f12.0);
    Addr(slot_base.wrapping_add(SPEECH_CTX_SLOTS + SPEECH_CTX_ARG_T1)).write_u32(c, ctx_t1);
    1
}

/// `void SpeechSystem_TickEventContexts(SpeechSystem* sys)` (0x002b1720).
pub fn speech_system_tick_event_contexts(c: &mut Cpu, sys: u32) {
    let mut v1: i32 = (SPEECH_CTX_COUNT - 1) as i32;
    let mut addr = sys.wrapping_add(SPEECH_CTX_SLOTS + SPEECH_CTX_LIFE);
    loop {
        let used = c.lw(addr.wrapping_sub(SPEECH_CTX_LIFE));
        v1 = v1.wrapping_sub(1);
        if used != 0 {
            let old = c.lw(addr) as u32;
            let new = old.wrapping_sub(1);
            Addr(addr).write_u32(c, new);
            if (new as i32) <= 0 {
                Addr(addr.wrapping_sub(SPEECH_CTX_LIFE)).write_u32(c, 0);
            }
        }
        let more = v1 >= 0;
        addr = addr.wrapping_add(SPEECH_CTX_SLOT_SIZE);
        if !more {
            break;
        }
    }
}

/// `cSongConfiguration_ctor(cSongConfiguration* self)` (0x002b1a98).
pub fn csong_configuration_ctor(c: &mut Cpu, this: u64) -> u64 {
    let p = this as u32;
    Addr(p.wrapping_add(SONG_CONFIG_68)).write_u32(c, 2);
    Addr(p.wrapping_add(SONG_CONFIG_70)).write_u32(c, 8);
    Addr(p.wrapping_add(SONG_CONFIG_A8)).write_u32(c, SONG_CONFIG_VTABLE);
    Addr(p.wrapping_add(SONG_CONFIG_6C)).write_u32(c, 4);
    Addr(p.wrapping_add(SONG_CONFIG_74)).write_u32(c, 0x10);
    Addr(p.wrapping_add(SONG_CONFIG_7C)).write_u32(c, 0x5a);
    Addr(p.wrapping_add(SONG_CONFIG_84)).write_u32(c, 0x32);
    Addr(p.wrapping_add(SONG_CONFIG_8C)).write_u32(c, 0x64);
    Addr(p.wrapping_add(SONG_CONFIG_90)).write_u32(c, 0x42f0_0000);
    Addr(p.wrapping_add(SONG_CONFIG_9C)).write_u32(c, 0xffff);
    Addr(p.wrapping_add(SONG_CONFIG_A0)).write_u32(c, 0xffff_ffff);
    Addr(p.wrapping_add(SONG_CONFIG_A4)).write_u32(c, 1);
    Addr(p.wrapping_add(SONG_CONFIG_40)).write_u32(c, 0);
    Addr(p.wrapping_add(SONG_CONFIG_64)).write_u32(c, 4);
    Addr(p.wrapping_add(SONG_CONFIG_78)).write_u32(c, 0);
    Addr(p.wrapping_add(SONG_CONFIG_80)).write_u32(c, 0x64);
    Addr(p.wrapping_add(SONG_CONFIG_88)).write_u32(c, 0x64);
    Addr(p.wrapping_add(SONG_CONFIG_94)).write_u32(c, 1);
    Addr(p.wrapping_add(SONG_CONFIG_98)).write_u32(c, 0xffff_ffff);
    let b0 = Addr(SONG_CONFIG_SOURCE_BYTES).read_u8(c);
    Addr(p).write_u8(c, b0);
    let b1 = Addr(SONG_CONFIG_SOURCE_BYTES).read_u8(c);
    Addr(p.wrapping_add(SONG_CONFIG_20)).write_u8(c, b1);
    let mut a2: i32 = 0;
    let mut a1 = p.wrapping_add(SONG_CONFIG_44);
    loop {
        let b = Addr(SONG_CONFIG_SOURCE_BYTES).read_u8(c);
        a2 = a2.wrapping_sub(1);
        Addr(a1).write_u8(c, b);
        let more = a2 >= 0;
        a1 = a1.wrapping_add(0x20);
        if !more {
            break;
        }
    }
    this
}

/// `cSongConfiguration_dtor(cSongConfiguration* self, int flags)` (0x002b1b68).
pub fn c_song_configuration_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    Addr(this.wrapping_add(SONG_CONFIG_A8)).write_u32(c, SONG_CONFIG_VTABLE);
    if flags & 1 != 0 {
        gcall(c, BUILTIN_DELETE, [this])?;
    }
    Ok(())
}

/// `void SongInstance_PathCmdA(void)` (0x002b2120): PATH mask `0x11000001`, value pass-through.
pub fn song_instance_path_cmd_a(c: &mut Cpu, value: u32) -> R<u32> {
    gcall(c, PATH_SET_TRACK_CONTROL_VALUE, [0x1100_0001, value])
}

/// `void SongInstance::FadeOut(self, seconds)` (0x002b2418).
pub fn song_instance_fade_out(c: &mut Cpu, this: u32, seconds: FpuF32) -> R<u32> {
    gcall(c, SND_LOCK, [])?;
    let handle = gcall(c, SONG_INSTANCE_GET_STREAM_HANDLE, [this])?;
    if (handle as i32) >= 0 {
        let ms = (seconds * FpuF32(0x447a_0000)).to_i32();
        gcall(c, SNDSTRM_FADE_VOLUME, [handle, ms as u32, 0])?;
    }
    gcall(c, SND_UNLOCK, [])?;
    Addr(this.wrapping_add(SONG_FADED)).write_u32(c, 1);
    Ok(1)
}

/// `u32 SongInstance_PickRandomLoop(SongInstance* self)` (0x002b24c0).
pub fn song_instance_pick_random_loop(c: &mut Cpu, this: u32) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let rng = Addr(gp.wrapping_add(SPEECH_RNG_GP)).read_u32(c);
    let rnd = gcall(c, AUDIO_RAND, [rng])?;
    let song = Addr(this.wrapping_add(SONG_OBJECT_PTR)).read_u32(c);
    let count = Addr(song.wrapping_add(SONG_LOOP_COUNT)).read_u32(c);
    let (_, rem) = abi::divu(c, rnd, count);
    Ok(rem)
}

/// `int SongInstance_GetRequestStatus(SongInstance* s, sRequestStatus* out)` (0x002b25c8): what
/// the driver knows about the request the song's stream plays.
pub fn song_instance_get_request_status(c: &mut Cpu, this: u64, out: u32) -> R<u64> {
    guest_call::with_stack(c, 0x30, |c| {
        let request = playing_request(c, this)?;
        guest_call::call_words(c, SNDSTRM_GET_REQUEST_STATUS, &[sx(request), sx(out)])
    })
}

/// [`song_instance_get_request_status`] for typed callers.
pub(crate) fn song_request_status(c: &mut Cpu, this: u64) -> R<RequestStatus> {
    let request = playing_request(c, this)?;
    get_request_status_value(c, request)
}

/// A song without a stream has no request; the game then asks with what its stack holds. -1, the
/// code of the stream query, is a handle that the driver answers with zeros.
fn playing_request(c: &mut Cpu, this: u64) -> R<u32> {
    let stream = song_stream_status(c, this)?;
    Ok(stream.map_or(u32::MAX, |stream| stream.request_handle))
}

/// `float SongInstance_GetPositionMs(SongInstance* self)` (0x002b2600): how far the song's
/// request is while it plays, else 0.
pub fn song_instance_get_position_ms(c: &mut Cpu, this: u64) -> R<FpuF32> {
    guest_call::with_stack(c, 0x20, |c| {
        let request = song_request_status(c, this)?;
        Ok(if request.state == REQUEST_PLAYING {
            FpuF32::from_i32(request.position_ms as i32)
        } else {
            FpuF32::ZERO
        })
    })
}

/// [`RequestStatus::state`] of the request that plays.
pub(crate) const REQUEST_PLAYING: u32 = 2;

/// `float SongInstance_GetMsToNextBeat(SongInstance* self)` (0x002b2718).
pub fn song_instance_get_ms_to_next_beat(c: &mut Cpu, this: u32) -> R<FpuF32> {
    gcall(c, SONG_INSTANCE_GET_BEAT_MS, [this])?;
    let beat1 = FpuF32(c.f[0]);
    gcall(c, SONG_INSTANCE_GET_POSITION_MS, [this])?;
    let pos = FpuF32(c.f[0]);
    gcall(c, SONG_INSTANCE_GET_BEAT_MS, [this])?;
    let beat2 = FpuF32(c.f[0]);
    c.f[12] = pos.0;
    c.f[13] = beat2.0;
    gcall(c, FMODF, [])?;
    let rem = FpuF32(c.f[0]);
    Ok(beat1 - rem)
}

/// `void SongInstance_ApplyDelayParams(SongInstance *player, SongInstance *a, int b)` (0x002b2850).
pub fn song_instance_apply_delay_params(c: &mut Cpu, p: u32, q: u32) -> u32 {
    let q0 = Addr(q).read_u32(c);
    let p0 = Addr(p).read_u32(c);
    let q00 = Addr(q0).read_u32(c);
    let a3 = Addr(p0.wrapping_add(0x78)).read_u32(c);
    let v0 = Addr(q00.wrapping_add(0x1f4)).read_u32(c).wrapping_shl(4);
    let v1 = Addr(q00.wrapping_add(0x248)).read_u32(c);
    let addr1 = v0.wrapping_add(v1);
    Addr(addr1.wrapping_add(4)).write_u32(c, a3);

    let q0 = Addr(q).read_u32(c);
    let p0 = Addr(p).read_u32(c);
    let q00 = Addr(q0).read_u32(c);
    let t0 = Addr(p0.wrapping_add(0x7c)).read_u32(c);
    let v0 = Addr(q00.wrapping_add(0x1f4)).read_u32(c).wrapping_shl(4);
    let v1 = Addr(q00.wrapping_add(0x248)).read_u32(c);
    let addr2 = v0.wrapping_add(v1);
    Addr(addr2.wrapping_add(8)).write_u32(c, t0);

    let q0 = Addr(q).read_u32(c);
    let p0 = Addr(p).read_u32(c);
    let q00 = Addr(q0).read_u32(c);
    let a2 = Addr(p0.wrapping_add(0x80)).read_u32(c);
    let v0 = Addr(q00.wrapping_add(0x1f4)).read_u32(c).wrapping_shl(4);
    let v1 = Addr(q00.wrapping_add(0x248)).read_u32(c);
    let addr3 = v0.wrapping_add(v1);
    Addr(addr3).write_u32(c, a2);
    addr3
}

/// `void MusicPlayer_SetSongVolume(MusicPlayer* mp, s8 volume)` (0x002b3c98).
pub fn music_player_set_song_volume(c: &mut Cpu, this: u32, volume: u32) {
    if Addr(this.wrapping_add(MP_ACTIVE)).read_u32(c) != 0 {
        let song = Addr(this.wrapping_add(MP_SONG)).read_u32(c);
        if song != 0 {
            Addr(song.wrapping_add(SONG_VOLUME_BYTE)).write_u8(c, volume as u8);
        }
    }
}

/// `void MusicPlayer_SetSongField54(MusicPlayer* p, int v)` (0x002b3cc0).
pub fn music_player_set_song_field54(c: &mut Cpu, this: u32, value: u32) {
    let song = Addr(this.wrapping_add(MP_SONG)).read_u32(c);
    if song != 0 {
        Addr(song.wrapping_add(SONG_FIELD54)).write_u32(c, value);
    }
}

/// `void MusicPlayer_EnableSongByName(self, name)` (0x002b3ee8).
pub fn music_player_enable_song_by_name(c: &mut Cpu, this: u32, name: u32) -> R<()> {
    let enabled = c.lw(this.wrapping_add(MP_ENABLED_COUNT));
    if !((enabled as i64) < 64) {
        return Ok(());
    }
    let mut count = c.lw(this.wrapping_add(MP_SONG_COUNT));
    if (count as i64) <= 0 {
        return Ok(());
    }
    let mut index: u32 = 0;
    let mut name_ptr = this.wrapping_add(MP_NAME_TABLE);
    let mut grid_off: u32 = 0;
    loop {
        let r = gcall(c, STRSTR, [name_ptr, name])?;
        let mask = 1u64 << (index & 63);
        if r != 0 {
            let old_mask = c.ld(this.wrapping_add(MP_MASK));
            let cnt = c.lw(this.wrapping_add(MP_ENABLED_COUNT)) as u32;
            let new_mask = old_mask | mask;
            let new_count = cnt.wrapping_add(1);
            let row = this.wrapping_add(MP_GRID).wrapping_add(grid_off);
            Addr(this.wrapping_add(MP_MASK)).write_u64(c, new_mask);
            Addr(this.wrapping_add(MP_ENABLED_COUNT)).write_u32(c, new_count);
            let mut counter_ptr = this.wrapping_add(MP_COUNTERS);
            let mut grid_ptr = row;
            let mut v1: i32 = (MP_GRID_WORDS as i32) - 1;
            loop {
                let word = c.lw(grid_ptr) as u32;
                if word == 0 {
                    counter_ptr = counter_ptr.wrapping_add(4);
                } else {
                    let old = c.lw(counter_ptr) as u32;
                    Addr(counter_ptr).write_u32(c, old.wrapping_add(1));
                    counter_ptr = counter_ptr.wrapping_add(4);
                }
                v1 = v1.wrapping_sub(1);
                let more = v1 >= 0;
                grid_ptr = grid_ptr.wrapping_add(4);
                if !more {
                    break;
                }
            }
            return Ok(());
        }
        count = c.lw(this.wrapping_add(MP_SONG_COUNT));
        index = index.wrapping_add(1);
        name_ptr = name_ptr.wrapping_add(MP_NAME_STRIDE);
        let more = ((index as i32) as i64) < (count as i64);
        grid_off = grid_off.wrapping_add(MP_GRID_STRIDE);
        if !more {
            return Ok(());
        }
    }
}

/// `void MusicPlayer_EnableSong(self, idx)` (0x002b3fe8).
pub fn music_player_enable_song(c: &mut Cpu, this: u32, index: u32) {
    let count = c.lw(this.wrapping_add(MP_ENABLED_COUNT));
    if !((count as i64) < 64) {
        return;
    }
    let offset = MP_GRID_STRIDE.wrapping_mul(index);
    let old_mask = c.ld(this.wrapping_add(MP_MASK));
    let new_mask = old_mask | (1u64 << (index & 63));
    let new_count = (count as u32).wrapping_add(1);
    Addr(this.wrapping_add(MP_ENABLED_COUNT)).write_u32(c, new_count);
    Addr(this.wrapping_add(MP_MASK)).write_u64(c, new_mask);
    let mut counter_ptr = this.wrapping_add(MP_COUNTERS);
    let mut grid_ptr = this.wrapping_add(MP_GRID).wrapping_add(offset);
    let mut v1: i32 = (MP_GRID_WORDS as i32) - 1;
    loop {
        let word = c.lw(grid_ptr) as u32;
        if word == 0 {
            counter_ptr = counter_ptr.wrapping_add(4);
        } else {
            let old = c.lw(counter_ptr) as u32;
            Addr(counter_ptr).write_u32(c, old.wrapping_add(1));
            counter_ptr = counter_ptr.wrapping_add(4);
        }
        v1 = v1.wrapping_sub(1);
        let more = v1 >= 0;
        grid_ptr = grid_ptr.wrapping_add(4);
        if !more {
            break;
        }
    }
}

/// `MusicPlayer_GetSongTitle/Artist/Album` shared address computation.
fn music_player_get_song_part(c: &mut Cpu, this: u32, song: i64, table: u32) -> u32 {
    let base = if song >= 0 {
        SONG_ROW_BYTES.wrapping_mul(song as u32)
    } else {
        let current = c.lw(this.wrapping_add(MP_CURRENT_SONG));
        if (current as i64) < 0 {
            return 0;
        }
        SONG_ROW_BYTES.wrapping_mul(current as u32)
    };
    this.wrapping_add(base.wrapping_add(table))
}

/// `char* MusicPlayer_GetSongTitle(MusicPlayer* mp, int song)` (0x002b40f0).
pub fn music_player_get_song_title(c: &mut Cpu, this: u32, song: i64) -> u32 {
    music_player_get_song_part(c, this, song, SONG_TITLE_OFFSET)
}

/// `char* MusicPlayer_GetSongArtist(MusicPlayer* mp, int song)` (0x002b4120).
pub fn music_player_get_song_artist(c: &mut Cpu, this: u32, song: i64) -> u32 {
    music_player_get_song_part(c, this, song, SONG_ARTIST_OFFSET)
}

/// `char* MusicPlayer_GetSongAlbum(MusicPlayer* mp, int song)` (0x002b4150).
pub fn music_player_get_song_album(c: &mut Cpu, this: u32, song: i64) -> u32 {
    music_player_get_song_part(c, this, song, SONG_ALBUM_OFFSET)
}

// ---------------------------------------------------------------------------
// Helpers.

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        abi::set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_f32(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        abi::set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// ---------------------------------------------------------------------------
// Register adapters (the override table).

fn a_path_plat_get_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_get_status(c, abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    done_u32(c, ra, r);
}

fn a_path_plat_get_track_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_get_track_volume(c, abi::arg(c, 0));
    done_u32(c, ra, r);
}

fn a_path_plat_get_track_aux_send(c: &mut Cpu) {
    let v = path_plat_get_track_aux_send(c, abi::arg(c, 0));
    abi::set_ret(c, v);
    abi::ret(c);
}

fn a_path_plat_set_track_level(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_set_track_level(c, abi::arg(c, 0), abi::arg(c, 1));
    done_u32(c, ra, r);
}

fn a_path_plat_fade_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_fade_volume(
        c,
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    done_u32(c, ra, r);
}

fn a_path_plat_set_paused(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_set_paused(c, abi::arg(c, 0), abi::arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_speech_bank_ctor(c: &mut Cpu) {
    let ret = speech_bank_ctor(c, abi::arg64(c, 0));
    c.g[V0][0] = ret;
    abi::ret(c);
}

fn a_speech_bank_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_bank_dtor(c, abi::arg(c, 0), abi::arg(c, 1));
    done_u32(c, ra, r);
}

fn a_speech_bank_has_id(c: &mut Cpu) {
    let v = speech_bank_has_id(c, abi::arg(c, 0), abi::arg64(c, 1));
    abi::set_ret(c, v);
    abi::ret(c);
}

fn a_speech_instance_add_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_instance_add_bank(
        c,
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    done_u32(c, ra, r);
}

fn a_speechsystem_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speechsystem_shutdown(c, abi::arg(c, 0));
    done_void(c, ra, r);
}

fn a_spch_create_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spch_create_instance(
        c,
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
        abi::arg(c, 4),
        abi::arg(c, 5),
        abi::arg(c, 6),
    );
    done_u32(c, ra, r);
}

fn a_speech_system_get_instance_stream_slot(c: &mut Cpu) {
    let v = speech_system_get_instance_stream_slot(c, abi::arg(c, 0), abi::arg(c, 1));
    abi::set_ret(c, v);
    abi::ret(c);
}

fn a_speech_system_set_event_context(c: &mut Cpu) {
    let v = speech_system_set_event_context(
        c,
        abi::arg(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        abi::arg(c, 3),
        abi::arg(c, 4),
        abi::arg(c, 5),
        abi::farg(c, 0),
        abi::arg64(c, 6),
    );
    abi::set_ret(c, v);
    abi::ret(c);
}

fn a_speech_system_tick_event_contexts(c: &mut Cpu) {
    speech_system_tick_event_contexts(c, abi::arg(c, 0));
    abi::ret(c);
}

fn a_csong_configuration_ctor(c: &mut Cpu) {
    let ret = csong_configuration_ctor(c, abi::arg64(c, 0));
    c.g[V0][0] = ret;
    abi::ret(c);
}

fn a_c_song_configuration_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_song_configuration_dtor(c, abi::arg(c, 0), abi::arg(c, 1));
    done_void(c, ra, r);
}

fn a_song_instance_path_cmd_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = song_instance_path_cmd_a(c, abi::arg(c, 1));
    done_u32(c, ra, r);
}

fn a_song_instance_fade_out(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = song_instance_fade_out(c, abi::arg(c, 0), abi::farg(c, 0));
    done_u32(c, ra, r);
}

fn a_song_instance_pick_random_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = song_instance_pick_random_loop(c, abi::arg(c, 0));
    done_u32(c, ra, r);
}

fn a_song_instance_get_request_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(code) = song_instance_get_request_status(c, abi::arg64(c, 0), abi::arg(c, 1)) {
        c.g[RA][0] = ra;
        c.g[V0][0] = code;
        abi::ret(c);
    }
}

fn a_song_instance_get_position_ms(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = song_instance_get_position_ms(c, abi::arg64(c, 0));
    done_f32(c, ra, r);
}

fn a_song_instance_get_ms_to_next_beat(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = song_instance_get_ms_to_next_beat(c, abi::arg(c, 0));
    done_f32(c, ra, r);
}

fn a_song_instance_apply_delay_params(c: &mut Cpu) {
    let v = song_instance_apply_delay_params(c, abi::arg(c, 0), abi::arg(c, 1));
    abi::set_ret(c, v);
    abi::ret(c);
}

fn a_music_player_set_song_volume(c: &mut Cpu) {
    music_player_set_song_volume(c, abi::arg(c, 0), abi::arg(c, 1));
    abi::ret(c);
}

fn a_music_player_set_song_field54(c: &mut Cpu) {
    music_player_set_song_field54(c, abi::arg(c, 0), abi::arg(c, 1));
    abi::ret(c);
}

fn a_music_player_enable_song_by_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = music_player_enable_song_by_name(c, abi::arg(c, 0), abi::arg(c, 1));
    done_void(c, ra, r);
}

fn a_music_player_enable_song(c: &mut Cpu) {
    music_player_enable_song(c, abi::arg(c, 0), abi::arg(c, 1));
    abi::ret(c);
}

fn a_music_player_get_song_title(c: &mut Cpu) {
    let v = music_player_get_song_title(c, abi::arg(c, 0), abi::arg64(c, 1) as i64);
    abi::set_ret(c, v);
    abi::ret(c);
}

fn a_music_player_get_song_artist(c: &mut Cpu) {
    let v = music_player_get_song_artist(c, abi::arg(c, 0), abi::arg64(c, 1) as i64);
    abi::set_ret(c, v);
    abi::ret(c);
}

fn a_music_player_get_song_album(c: &mut Cpu) {
    let v = music_player_get_song_album(c, abi::arg(c, 0), abi::arg64(c, 1) as i64);
    abi::set_ret(c, v);
    abi::ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_f2f0, a_path_plat_get_status, "PATH_PlatGetStatus"),
    (
        0x002a_f428,
        a_path_plat_get_track_volume,
        "PATH_PlatGetTrackVolume",
    ),
    (
        0x002a_f4b0,
        a_path_plat_get_track_aux_send,
        "PATH_PlatGetTrackAuxSend",
    ),
    (
        0x002a_f580,
        a_path_plat_set_track_level,
        "PATH_PlatSetTrackLevel",
    ),
    (0x002a_f608, a_path_plat_fade_volume, "PATH_PlatFadeVolume"),
    (0x002a_f7a0, a_path_plat_set_paused, "PATH_PlatSetPaused"),
    (0x002a_f8e0, a_speech_bank_ctor, "SpeechBank_ctor"),
    (0x002a_f900, a_speech_bank_dtor, "SpeechBank_dtor"),
    (0x002a_fa58, a_speech_bank_has_id, "SpeechBank_HasId"),
    (
        0x002b_0348,
        a_speech_instance_add_bank,
        "SpeechInstance_AddBank",
    ),
    (
        0x002b_0da0,
        a_speechsystem_shutdown,
        "SpeechSystem_Shutdown",
    ),
    (0x002b_0e60, a_spch_create_instance, "SPCH_CreateInstance"),
    (
        0x002b_1220,
        a_speech_system_get_instance_stream_slot,
        "SpeechSystem_GetInstanceStreamSlot",
    ),
    (
        0x002b_1458,
        a_speech_system_set_event_context,
        "SpeechSystem_SetEventContext",
    ),
    (
        0x002b_1720,
        a_speech_system_tick_event_contexts,
        "SpeechSystem_TickEventContexts",
    ),
    (
        0x002b_1a98,
        a_csong_configuration_ctor,
        "cSongConfiguration_ctor",
    ),
    (
        0x002b_1b68,
        a_c_song_configuration_dtor,
        "cSongConfiguration_dtor",
    ),
    (
        0x002b_2120,
        a_song_instance_path_cmd_a,
        "SongInstance_PathCmdA",
    ),
    (
        0x002b_2418,
        a_song_instance_fade_out,
        "SongInstance_FadeOut",
    ),
    (
        0x002b_24c0,
        a_song_instance_pick_random_loop,
        "SongInstance_PickRandomLoop",
    ),
    (
        0x002b_25c8,
        a_song_instance_get_request_status,
        "SongInstance_GetRequestStatus",
    ),
    (
        0x002b_2600,
        a_song_instance_get_position_ms,
        "SongInstance_GetPositionMs",
    ),
    (
        0x002b_2718,
        a_song_instance_get_ms_to_next_beat,
        "SongInstance_GetMsToNextBeat",
    ),
    (
        0x002b_2850,
        a_song_instance_apply_delay_params,
        "SongInstance_ApplyDelayParams",
    ),
    (
        0x002b_3c98,
        a_music_player_set_song_volume,
        "MusicPlayer_SetSongVolume",
    ),
    (
        0x002b_3cc0,
        a_music_player_set_song_field54,
        "MusicPlayer_SetSongField54",
    ),
    (
        0x002b_3ee8,
        a_music_player_enable_song_by_name,
        "MusicPlayer_EnableSongByName",
    ),
    (
        0x002b_3fe8,
        a_music_player_enable_song,
        "MusicPlayer_EnableSong",
    ),
    (
        0x002b_40f0,
        a_music_player_get_song_title,
        "MusicPlayer_GetSongTitle",
    ),
    (
        0x002b_4120,
        a_music_player_get_song_artist,
        "MusicPlayer_GetSongArtist",
    ),
    (
        0x002b_4150,
        a_music_player_get_song_album,
        "MusicPlayer_GetSongAlbum",
    ),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin through the boundary oracle.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::driver_fakes::{self, Returns, Row, Script};
    use crate::path_fakes;

    const SEEDS: u32 = 64;
    /// This module's gate word and magic.
    const GATE: u32 = DATA + 0x21a0;
    const MAGIC: u32 = 0x5e20_000b;

    const RES: u32 = DATA + 0x10000;
    const RESF: u32 = DATA + 0x10008;
    const OBJ: u32 = DATA + 0x11000;
    const PATH_ENTRY: u32 = DATA + 0x13000;
    const PATH_ENTRY2: u32 = DATA + 0x13080;
    const INST_TABLE: u32 = DATA + 0x13300;
    const INST0: u32 = DATA + 0x13400;
    const INST1: u32 = DATA + 0x13440;
    const SONG: u32 = DATA + 0x13600;
    const RNG_PTR: u32 = DATA + 0x13700;
    const NAME_PTR: u32 = DATA + 0x13800;
    const SCRATCH: u32 = DATA + 0x14000;
    const SCRIPT: u32 = DATA + 0x15000;
    const OUT: u32 = DATA + 0x16000;
    const ALLOC: u32 = DATA + 0x18000;
    const LOADBANK: u32 = DATA + 0x19000;
    const DELAY_P: u32 = DATA + 0x1a000;
    const DELAY_P_STRUCT: u32 = DATA + 0x1a100;
    const DELAY_Q: u32 = DATA + 0x1b000;
    const DELAY_Q0: u32 = DATA + 0x1b100;
    const DELAY_Q00: u32 = DATA + 0x1c000;

    // Fake-callee controls (all inside SCRATCH).
    const F_ENTRY: u32 = SCRATCH;
    const F_SLOT: u32 = SCRATCH + 4;
    const F_ENTRY2: u32 = SCRATCH + 8;
    const F_HANDLE: u32 = SCRATCH + 0x0c;
    const F_STATUS: u32 = SCRATCH + 0x10;
    const F_POS_MS: u32 = SCRATCH + 0x14;
    const F_STRM_HANDLE: u32 = SCRATCH + 0x18;
    const F_RET: u32 = SCRATCH + 0x1c;
    const F_BEAT0: u32 = SCRATCH + 0x20;
    const F_BEAT1: u32 = SCRATCH + 0x24;
    const F_POS_F: u32 = SCRATCH + 0x28;
    const F_LOAD: u32 = SCRATCH + 0x2c;
    const F_RAND: u32 = SCRATCH + 0x30;
    const F_BEAT_N: u32 = SCRATCH + 0x34;
    const F_STRSTR_N: u32 = SCRATCH + 0x38;
    const F_STRSTR_PATCH: u32 = SCRATCH + 0x3c;
    const F_STRSTR_MP: u32 = SCRATCH + 0x40;
    const F_T0: u32 = SCRATCH + 0x44;
    const F_T1: u32 = SCRATCH + 0x48;
    const F_T2: u32 = SCRATCH + 0x4c;

    fn jv0(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn jf0(c: &mut Cpu) {
        let v = c.f[0];
        c.bus.write32(RESF, v);
    }

    fn run_v0(entry: fn(&mut Cpu), c: &mut Cpu) {
        entry(c);
        jv0(c);
    }

    fn run_f0(entry: fn(&mut Cpu), c: &mut Cpu) {
        entry(c);
        jf0(c);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = entry;
        arm(c);
        r
    }

    fn mark_ctx_slot(c: &mut Cpu, sys: u32, idx: u32, ka: u32, kb: u32) {
        let b = sys + SPEECH_CTX_SLOTS + idx * SPEECH_CTX_SLOT_SIZE;
        c.bus.write32(b, 1);
        c.bus.write32(b + SPEECH_CTX_KEY_A, ka);
        c.bus.write32(b + SPEECH_CTX_KEY_B, kb);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    fn mix2(c: &mut Cpu) -> u32 {
        let a0 = crate::abi::arg(c, 0);
        let a1 = crate::abi::arg(c, 1);
        a0.rotate_left(3) ^ a1.wrapping_mul(0x0100_0193)
    }

    fn mix3(c: &mut Cpu) -> u32 {
        mix2(c) ^ crate::abi::arg(c, 2).rotate_left(11)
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
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        }
    }

    gated_fakes! {
        fake_plat_refresh s08 OVERRIDE_002AEFA8 f_002aefa8__generated |c| {
            let entry = c.bus.read32(F_ENTRY);
            if entry != 0 {
                let p48 = c.bus.read32(entry + ENTRY_F48);
                let p4c = c.bus.read32(entry + ENTRY_F4C);
                let vol = c.bus.read32(entry + ENTRY_VOLUME);
                c.bus.write32(entry + ENTRY_F48, p48.wrapping_add(0x100));
                c.bus.write32(entry + ENTRY_F4C, p4c.wrapping_add(0x200));
                c.bus.write32(entry + ENTRY_VOLUME, vol.wrapping_add(0x40));
            }
            let slot = c.bus.read32(F_SLOT);
            if slot != 0 {
                let entry2 = c.bus.read32(F_ENTRY2);
                c.bus.write32(slot, entry2);
            }
            answer(c, 0)
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| answer(c, 0);
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| answer(c, 0);
        fake_strm_setfx s13 OVERRIDE_003B8010 f_003b8010__generated |c| { let v = mix2(c); answer(c, v) };
        fake_snd_setfx s13 OVERRIDE_003B8700 f_003b8700__generated |c| { let v = mix2(c); answer(c, v) };
        fake_strm_fade s13 OVERRIDE_003B7EB0 f_003b7eb0__generated |c| { let v = mix3(c); answer(c, v) };
        fake_snd_fade s13 OVERRIDE_003B8530 f_003b8530__generated |c| { let v = mix3(c); answer(c, v) };
        fake_strm_pitch s13 OVERRIDE_003B7FB8 f_003b7fb8__generated |c| { let v = mix2(c); answer(c, v) };
        fake_snd_pitch s13 OVERRIDE_003B8790 f_003b8790__generated |c| { let v = mix2(c); answer(c, v) };
        fake_spch_remove s14 OVERRIDE_003D6CA0 f_003d6ca0__generated |c| answer(c, 0);
        fake_mem_free s06 OVERRIDE_002523A8 f_002523a8__generated |c| answer(c, 1);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_spch_shutdown s14 OVERRIDE_003D67F8 f_003d67f8__generated |c| answer(c, 0);
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| answer(c, ALLOC);
        fake_bank_load s08 OVERRIDE_002AF960 f_002af960__generated |c| {
            let v = c.bus.read32(F_LOAD);
            answer(c, v)
        };
        fake_speech_ctor s08 OVERRIDE_002AFA68 f_002afa68__generated |c| {
            let a0 = crate::abi::arg(c, 0);
            c.bus.write32(F_T0, c.g[T0][0] as u32);
            c.bus.write32(F_T1, c.g[T1][0] as u32);
            c.bus.write32(F_T2, c.g[T2][0] as u32);
            answer(c, a0)
        };
        fake_speech_dtor s08 OVERRIDE_002AFB38 f_002afb38__generated |c| answer(c, 0);
        fake_stream_handle s08 OVERRIDE_002B2488 f_002b2488__generated |c| {
            let v = c.bus.read32(F_HANDLE);
            answer(c, v)
        };
        fake_stream_status s08 OVERRIDE_002B2578 f_002b2578__generated |c| {
            let out = crate::abi::arg(c, 1);
            c.bus.write32(out, 0);
            let h = c.bus.read32(F_STRM_HANDLE);
            c.bus.write32(out + 4, h);
            c.bus.write32(out + 8, 0);
            c.bus.write32(out + 12, 0);
            answer(c, 0)
        };
        fake_sndstrm_reqstatus s13 OVERRIDE_003B7C40 f_003b7c40__generated |c| {
            let handle = crate::abi::arg(c, 0);
            let out = crate::abi::arg(c, 1);
            let ret = c.bus.read32(F_RET);
            c.bus.write32(out, ret);
            c.bus.write32(out + 4, handle);
            let s = c.bus.read32(F_STATUS);
            c.bus.write32(out + 8, s);
            c.bus.write32(out + 12, 0);
            answer(c, ret)
        };
        fake_get_request_status s08 OVERRIDE_002B25C8 f_002b25c8__generated |c| {
            let out = crate::abi::arg(c, 1);
            let status = c.bus.read32(F_STATUS);
            let pos = c.bus.read32(F_POS_MS);
            c.bus.write32(out, status);
            c.bus.write32(out + 4, pos);
            answer(c, 0)
        };
        fake_beat_ms s08 OVERRIDE_002B2690 f_002b2690__generated |c| {
            let n = c.bus.read32(F_BEAT_N);
            c.bus.write32(F_BEAT_N, n + 1);
            let bits = if n == 0 { c.bus.read32(F_BEAT0) } else { c.bus.read32(F_BEAT1) };
            answer_f(c, bits)
        };
        fake_position_ms s08 OVERRIDE_002B2600 f_002b2600__generated |c| {
            let bits = c.bus.read32(F_POS_F);
            answer_f(c, bits)
        };
        fake_fmodf s15 OVERRIDE_0040D8D0 f_0040d8d0__generated |c| {
            let r = FpuF32(c.f[12]) * FpuF32(0x3f00_0000) + FpuF32(c.f[13]);
            answer_f(c, r.0)
        };
        fake_strstr s15 OVERRIDE_0041AD80 f_0041ad80__generated |c| {
            let n = c.bus.read32(F_STRSTR_N);
            c.bus.write32(F_STRSTR_N, n + 1);
            if n == 0 {
                let patch = c.bus.read32(F_STRSTR_PATCH);
                if patch != 0 {
                    let mp = c.bus.read32(F_STRSTR_MP);
                    c.bus.write32(mp + MP_SONG_COUNT, patch);
                }
            }
            let ans = c.bus.read32(SCRIPT + 4 * (n & 15));
            answer(c, ans)
        };
        fake_path_set_volume s14 OVERRIDE_003D0D70 f_003d0d70__generated |c| {
            let a0 = crate::abi::arg(c, 0);
            let a1 = crate::abi::arg(c, 1);
            answer(c, a0.rotate_left(5) ^ a1.wrapping_mul(0x9e37_79b1))
        };
        fake_audio_rand s08 OVERRIDE_002ADF60 f_002adf60__generated |c| {
            let rng = crate::abi::arg(c, 0);
            let v = rng.rotate_left(7) ^ c.bus.read32(F_RAND) ^ 0x5e20_000b;
            answer(c, v)
        };
    }

    // --- PATH platform commands. -------------------------------------------------------------

    fn old_path_status(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002af2f0__generated, c);
    }
    fn typed_path_status(c: &mut Cpu) {
        run_v0(a_path_plat_get_status, c);
    }

    /// Null slot (-8, no call); clean (no call); dirty (refresh call, then both status fields
    /// reloaded after the fake mutates them); main status nonzero or fallback to +0x5c; aliased
    /// out pointers.
    #[test]
    fn path_plat_get_status_boundary() {
        fakes::boundary(old_path_status, typed_path_status, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002a_f2f0);
            let idx = seed % 8;
            let slot = TRACK_TABLE.wrapping_add(idx * 4);
            let null = seed % 8 == 0;
            c.bus.write32(slot, if null { 0 } else { PATH_ENTRY });
            c.bus.write32(F_SLOT, 0);
            c.bus.write32(F_ENTRY2, 0);
            c.bus.write32(F_ENTRY, if null { 0 } else { PATH_ENTRY });
            if !null {
                fill(c, &mut r, PATH_ENTRY, 0x20);
                c.bus
                    .write8(PATH_ENTRY + ENTRY_DIRTY, if seed % 2 == 1 { 1 } else { 0 });
                if seed % 4 == 0 {
                    c.bus.write32(PATH_ENTRY + ENTRY_F60, 0);
                } else {
                    c.bus.write32(PATH_ENTRY + ENTRY_F60, r.next_u32() | 1);
                }
                c.bus.write32(PATH_ENTRY + ENTRY_F5C, r.next_u32());
            }
            let alias = seed % 7 == 0;
            let out_a = OUT;
            let out_b = if alias { OUT } else { OUT + 4 };
            c.bus.write32(OUT, r.next_u32());
            c.bus.write32(OUT + 4, r.next_u32());
            c.g[A0][0] = sx(idx);
            c.g[A1][0] = sx(out_a);
            c.g[A2][0] = sx(out_b);
        });
    }

    fn old_path_volume(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002af428__generated, c);
    }
    fn typed_path_volume(c: &mut Cpu) {
        run_v0(a_path_plat_get_track_volume, c);
    }

    /// Null (-8); clean and dirty entries; the dirty fake mutates the old entry and repoints the
    /// table slot, so the reload of the slot after the call is checked; volume +0xc.
    #[test]
    fn path_plat_get_track_volume_boundary() {
        fakes::boundary(old_path_volume, typed_path_volume, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002a_f428);
            let idx = seed % 8;
            let slot = TRACK_TABLE.wrapping_add(idx * 4);
            let null = seed % 8 == 0;
            let dirty = seed % 2 == 1;
            c.bus.write32(slot, if null { 0 } else { PATH_ENTRY });
            c.bus.write32(F_ENTRY, if null { 0 } else { PATH_ENTRY });
            c.bus.write32(F_SLOT, 0);
            c.bus.write32(F_ENTRY2, 0);
            if !null {
                fill(c, &mut r, PATH_ENTRY, 0x20);
                fill(c, &mut r, PATH_ENTRY2, 0x20);
                c.bus
                    .write8(PATH_ENTRY + ENTRY_DIRTY, if dirty { 1 } else { 0 });
                if dirty {
                    c.bus.write32(F_SLOT, slot);
                    c.bus.write32(F_ENTRY2, PATH_ENTRY2);
                }
            }
            c.g[A0][0] = sx(idx);
        });
    }

    fn old_path_aux(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002af4b0__generated, c);
    }
    fn typed_path_aux(c: &mut Cpu) {
        run_v0(a_path_plat_get_track_aux_send, c);
    }

    /// Empty table slot (-8) and populated entry's +0x10 word; table index over 24 slots.
    #[test]
    fn path_plat_get_track_aux_send_boundary() {
        fakes::boundary_mapped(
            old_path_aux,
            typed_path_aux,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002a_f4b0);
                let idx = seed % 24;
                let slot = TRACK_TABLE.wrapping_add(idx * 4);
                let null = seed % 5 == 0;
                c.bus.write32(slot, if null { 0 } else { PATH_ENTRY });
                if !null {
                    fill(c, &mut r, PATH_ENTRY, 0x20);
                }
                c.g[A0][0] = sx(idx);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_path_level(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002af580__generated, c);
    }
    fn typed_path_level(c: &mut Cpu) {
        run_v0(a_path_plat_set_track_level, c);
    }

    /// Null entry (-8, no calls); in-memory sound (SetFxEnable) and stream (SetFxEnable stream)
    /// paths, lock/unlock, level written at +0x14.
    #[test]
    fn path_plat_set_track_level_boundary() {
        fakes::boundary(old_path_level, typed_path_level, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002a_f580);
            let idx = seed % 8;
            let slot = TRACK_TABLE.wrapping_add(idx * 4);
            let null = seed % 8 == 0;
            c.bus.write32(slot, if null { 0 } else { PATH_ENTRY });
            if !null {
                fill(c, &mut r, PATH_ENTRY, 0x20);
                c.bus.write8(
                    PATH_ENTRY + ENTRY_IS_SOUND,
                    if seed % 2 == 0 { 0 } else { 1 },
                );
            }
            c.g[A0][0] = sx(idx);
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    fn old_path_fade(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002af608__generated, c);
    }
    fn typed_path_fade(c: &mut Cpu) {
        run_v0(a_path_plat_fade_volume, c);
    }

    /// Immediate flag (low byte nonzero, no calls/return 0) vs fade path; stream path passes the
    /// time unchanged, sound path divides it by 10 and uses the sound object's channel handle;
    /// lock/unlock and the +8 pending-volume store.
    #[test]
    fn path_plat_fade_volume_boundary() {
        fakes::boundary(old_path_fade, typed_path_fade, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002a_f608);
            let idx = seed % 8;
            let slot = TRACK_TABLE.wrapping_add(idx * 4);
            c.bus.write32(slot, PATH_ENTRY);
            fill(c, &mut r, PATH_ENTRY, 0x20);
            fill(c, &mut r, SONG, 0x20);
            c.bus.write8(
                PATH_ENTRY + ENTRY_IS_SOUND,
                if seed % 3 == 0 { 1 } else { 0 },
            );
            c.bus.write32(PATH_ENTRY + ENTRY_SOUND, SONG);
            c.bus.write32(SONG + 4, r.next_u32());
            let skip = seed % 5 == 0;
            let flags = if skip {
                (r.next_u32() & 0xffff_ff00) | 1
            } else {
                r.next_u32() & 0xffff_ff00
            };
            c.g[A0][0] = sx(idx);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(flags);
        });
    }

    fn old_path_paused(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002af7a0__generated, c);
    }
    fn typed_path_paused(c: &mut Cpu) {
        run_v0(a_path_plat_set_paused, c);
    }

    /// Pause (lhu +0x3c stored at +0x18, pitch 0) and resume (+0x18 lhu passed as pitch); the
    /// whole 64-bit pause word is tested (high-only and low-only nonzero both pause); stream and
    /// sound pitch calls; dirty byte set and result 0.
    #[test]
    fn path_plat_set_paused_boundary() {
        fakes::boundary(old_path_paused, typed_path_paused, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002a_f7a0);
            let idx = seed % 8;
            let slot = TRACK_TABLE.wrapping_add(idx * 4);
            c.bus.write32(slot, PATH_ENTRY);
            fill(c, &mut r, PATH_ENTRY, 0x20);
            fill(c, &mut r, SONG, 0x20);
            c.bus.write8(PATH_ENTRY + ENTRY_DIRTY, 0);
            c.bus.write8(
                PATH_ENTRY + ENTRY_IS_SOUND,
                if seed % 3 == 0 { 1 } else { 0 },
            );
            c.bus.write32(PATH_ENTRY + ENTRY_SOUND, SONG);
            c.bus.write32(SONG + 4, r.next_u32());
            c.bus
                .write32(PATH_ENTRY + ENTRY_PAUSE, (r.next_u32() & 0xffff) as u32);
            c.bus
                .write32(PATH_ENTRY + ENTRY_F3C, (r.next_u32() & 0xffff) as u32);
            let pause: u64 = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                3 => 0x0000_0000_ffff_ffff,
                4 => 0x0000_0000_0001_0000,
                _ => 0x8000_0000_0000_0000,
            };
            c.g[A0][0] = sx(idx);
            c.g[A1][0] = pause;
        });
    }

    // --- Speech bank / instance / system. ----------------------------------------------------

    fn old_bank_ctor(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002af8e0__generated, c);
    }
    fn typed_bank_ctor(c: &mut Cpu) {
        run_v0(a_speech_bank_ctor, c);
    }

    /// Constructor clears +0x48/+0x44/+0/+4 (word id -1, byte +4), leaves other bytes alone and
    /// returns the whole 64-bit self pointer (high bits varied).
    #[test]
    fn speech_bank_ctor_boundary() {
        fakes::boundary_mapped(
            old_bank_ctor,
            typed_bank_ctor,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002a_f8e0);
                fill(c, &mut r, OBJ, 0x20);
                let high = if seed % 3 == 0 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                c.g[A0][0] = high | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_bank_dtor(c: &mut Cpu) {
        ssx3_ee::s08::f_002af900__generated(c);
    }
    fn typed_bank_dtor(c: &mut Cpu) {
        a_speech_bank_dtor(c);
    }

    /// Always SPCH_RemoveBank(id); stream teardown only when +0x48 is nonzero; delete only for
    /// odd flags (flags bit 0).
    #[test]
    fn speech_bank_dtor_boundary() {
        fakes::boundary(old_bank_dtor, typed_bank_dtor, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002a_f900);
            fill(c, &mut r, OBJ, 0x20);
            c.bus.write32(OBJ + SPEECH_BANK_ID, r.next_u32());
            c.bus.write32(OBJ + SPEECH_BANK_STREAM, r.next_u32());
            c.bus.write32(
                OBJ + SPEECH_BANK_HAS_STREAM,
                if seed % 2 == 0 { 0 } else { 1 },
            );
            let flags = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                _ => 0xffff_ffff,
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(flags);
        });
    }

    fn old_bank_has_id(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002afa58__generated, c);
    }
    fn typed_bank_has_id(c: &mut Cpu) {
        run_v0(a_speech_bank_has_id, c);
    }

    /// Matching id (positive and sign-extended high-bit word), zero-extended high-bit word that
    /// differs only above bit 31 (whole 64-bit compare), and a random mismatch.
    #[test]
    fn speech_bank_has_id_boundary() {
        fakes::boundary_mapped(
            old_bank_has_id,
            typed_bank_has_id,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002a_fa58);
                fill(c, &mut r, OBJ, 0x4);
                let word = match seed % 4 {
                    0 => (r.next_u32() & 0x7fff_ffff) | 1,
                    1 => r.next_u32() | 0x8000_0000,
                    2 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32(),
                };
                let id: u64 = match seed % 4 {
                    0 => sx(word) as u64,
                    1 => sx(word) as u64,
                    2 => word as u64,
                    _ => (sx(word) as u64) ^ 0x1_0000_0000,
                };
                c.bus.write32(OBJ, word);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = id;
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_add_bank(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b0348__generated, c);
    }
    fn typed_add_bank(c: &mut Cpu) {
        run_v0(a_speech_instance_add_bank, c);
    }

    /// Load returns null (slot stored 0, counts unchanged) vs a bank pointer (slot stored, count
    /// and gp+0x6c8 incremented); counts 0..5 place the store at different array offsets; all
    /// four call lanes including the duplicated a3.
    #[test]
    fn speech_instance_add_bank_boundary() {
        fakes::boundary(old_add_bank, typed_add_bank, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002b_0348);
            fill(c, &mut r, OBJ, 0x80);
            let count = seed % 6;
            c.bus.write32(OBJ + SPEECH_INSTANCE_BANKS, count);
            for i in 0..8u32 {
                c.bus
                    .write32(OBJ + SPEECH_INSTANCE_BANK_ARRAY + i * 4, r.next_u32());
            }
            c.bus
                .write32(F_LOAD, if seed % 4 == 0 { 0 } else { LOADBANK });
            let gp = c.g[GP][0] as u32;
            c.bus
                .write32(gp.wrapping_add(SPEECH_GLOBAL_BANK_COUNT), r.next_u32());
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(r.next_u32());
        });
    }

    fn old_shutdown(c: &mut Cpu) {
        ssx3_ee::s08::f_002b0da0__generated(c);
    }
    fn typed_shutdown(c: &mut Cpu) {
        a_speechsystem_shutdown(c);
    }

    /// Both instance slots null, only slot 0, only slot 1, or both set: each non-null gets
    /// SpeechInstance_dtor(inst, 3), both slots are cleared, then SPCH_Shutdown and MEM_Free on
    /// the buffer pointer, which is cleared.
    #[test]
    fn speechsystem_shutdown_boundary() {
        fakes::boundary(old_shutdown, typed_shutdown, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002b_0da0);
            fill(c, &mut r, OBJ, 0x20);
            let pattern = seed % 4;
            c.bus.write32(OBJ + SPEECH_SYS_INSTANCES, INST_TABLE);
            c.bus.write32(
                INST_TABLE,
                if pattern == 1 || pattern == 3 {
                    INST0
                } else {
                    0
                },
            );
            c.bus.write32(
                INST_TABLE + 4,
                if pattern == 2 || pattern == 3 {
                    INST1
                } else {
                    0
                },
            );
            c.bus.write32(OBJ + SPEECH_SYS_BUFFER, r.next_u32());
            c.g[A0][0] = sx(OBJ);
        });
    }

    fn old_create_instance(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b0e60__generated, c);
    }
    fn typed_create_instance(c: &mut Cpu) {
        run_v0(a_spch_create_instance, c);
    }

    /// Allocation with size/name/0/0, constructor called with mem, id, a2, a3, t0, t1, t2 (the
    /// fake journals t0-t2 for the oracle), and the returned instance stored into the owner's
    /// table slot at +4 + id*4.
    #[test]
    fn spch_create_instance_boundary() {
        fakes::boundary(
            old_create_instance,
            typed_create_instance,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_0e60);
                fill(c, &mut r, OBJ, 0x20);
                c.bus.write32(OBJ + SPEECH_SYS_INSTANCES, INST_TABLE);
                for i in 0..4u32 {
                    c.bus.write32(INST_TABLE + i * 4, r.next_u32());
                }
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(seed % 4);
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
                c.g[T0][0] = sx(r.next_u32());
                c.g[T1][0] = sx(r.next_u32());
                c.g[T2][0] = sx(r.next_u32());
            },
        );
    }

    fn old_stream_slot(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b1220__generated, c);
    }
    fn typed_stream_slot(c: &mut Cpu) {
        run_v0(a_speech_system_get_instance_stream_slot, c);
    }

    /// Empty slot (-1), populated instance whose +4 word has high bit set (sign-extended result),
    /// and random values.
    #[test]
    fn speech_system_get_instance_stream_slot_boundary() {
        fakes::boundary_mapped(
            old_stream_slot,
            typed_stream_slot,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_1220);
                fill(c, &mut r, OBJ, 0x20);
                c.bus.write32(OBJ + SPEECH_SYS_INSTANCES, INST_TABLE);
                let slot = seed % 4;
                let inst = if seed % 5 == 0 { 0 } else { INST0 };
                c.bus.write32(INST_TABLE + slot * 4, inst);
                if inst != 0 {
                    let v = if seed % 3 == 0 {
                        0x8000_0000u32
                    } else {
                        r.next_u32()
                    };
                    c.bus.write32(inst + SPEECH_INSTANCE_STREAM_SLOT, v);
                }
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(slot);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_set_ctx(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b1458__generated, c);
    }
    fn typed_set_ctx(c: &mut Cpu) {
        run_v0(a_speech_system_set_event_context, c);
    }

    /// Branches: no free slot and no match; all free (fill slot 0); first free slot 3; existing
    /// match with refresh 0; match with refresh nonzero (whole 64-bit refresh, including a
    /// high-word-only value); free slot 0 present but a later slot matches; high-bit key word
    /// with a zero-extended argument (must not match; wrongly matching would return 1 because
    /// refresh is nonzero); key_a matches while key_b differs; fill the last free slot; renew
    /// the last slot. Fill writes used=1, lifetime 180 ticks, keys, a3, t0, f12 bits, t1.
    #[test]
    fn speech_system_set_event_context_boundary() {
        fakes::boundary_mapped(
            old_set_ctx,
            typed_set_ctx,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_1458);
                let sys = OBJ;
                for i in 0..10u32 {
                    let b = sys + SPEECH_CTX_SLOTS + i * SPEECH_CTX_SLOT_SIZE;
                    c.bus.write32(b, 0);
                    c.bus.write32(b + 4, 0);
                    c.bus.write32(b + 8, 0x7777_7777);
                    c.bus.write32(b + 0xc, 0x6666_6666);
                    c.bus.write32(b + 0x10, r.next_u32());
                    c.bus.write32(b + 0x14, r.next_u32());
                    c.bus.write32(b + 0x18, r.next_u32());
                    c.bus.write32(b + 0x1c, r.next_u32());
                }
                let scenario = seed % 10;
                let special = scenario == 6;
                let ka_word = if special {
                    0x8000_0042u32
                } else {
                    (0x1111_0000 ^ seed.wrapping_mul(0x101)) | 1
                };
                let kb_word = if special {
                    0x8000_0055u32
                } else {
                    (0x2222_0000 ^ seed.wrapping_mul(0x203)) | 1
                };
                let ka_arg: u64 = if special {
                    0x0000_0000_8000_0042u64
                } else {
                    sx(ka_word) as u64
                };
                let kb_arg = sx(kb_word) as u64;
                let refresh: u64 = match scenario {
                    3 | 5 => 0,
                    4 | 6 | 8 | 9 => {
                        if seed % 2 == 0 {
                            1
                        } else {
                            0x0000_0001_0000_0000
                        }
                    }
                    _ => {
                        if seed % 2 == 0 {
                            0
                        } else {
                            1
                        }
                    }
                };
                const NKA_A: u32 = 0x7777_7777;
                const NKA_B: u32 = 0x6666_6666;
                match scenario {
                    0 => {
                        for i in 0..10 {
                            mark_ctx_slot(c, sys, i, NKA_A, NKA_B);
                        }
                    }
                    1 => {}
                    2 => {
                        for i in 0..3 {
                            mark_ctx_slot(c, sys, i, NKA_A, NKA_B);
                        }
                    }
                    3 | 4 => {
                        for i in 0..10 {
                            mark_ctx_slot(c, sys, i, NKA_A, NKA_B);
                        }
                        mark_ctx_slot(c, sys, 2, ka_word, kb_word);
                    }
                    5 => {
                        for i in 1..10 {
                            mark_ctx_slot(c, sys, i, NKA_A, NKA_B);
                        }
                        mark_ctx_slot(c, sys, 5, ka_word, kb_word);
                    }
                    6 => {
                        for i in 0..10 {
                            mark_ctx_slot(c, sys, i, ka_word, kb_word);
                        }
                    }
                    7 => {
                        for i in 0..9 {
                            mark_ctx_slot(c, sys, i, NKA_A, NKA_B);
                        }
                    }
                    8 => {
                        for i in 1..10 {
                            mark_ctx_slot(c, sys, i, NKA_A, NKA_B);
                        }
                        mark_ctx_slot(c, sys, 4, ka_word, 0x3333_3333);
                        mark_ctx_slot(c, sys, 6, ka_word, kb_word);
                    }
                    _ => {
                        for i in 0..9 {
                            mark_ctx_slot(c, sys, i, NKA_A, NKA_B);
                        }
                        mark_ctx_slot(c, sys, 9, ka_word, kb_word);
                    }
                }
                c.g[A0][0] = sx(sys);
                c.g[A1][0] = ka_arg;
                c.g[A2][0] = kb_arg;
                c.g[A3][0] = sx(r.next_u32());
                c.g[T0][0] = sx(r.next_u32());
                c.g[T1][0] = sx(r.next_u32());
                c.g[T2][0] = refresh;
                c.f[12] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_tick_ctx(c: &mut Cpu) {
        ssx3_ee::s08::f_002b1720__generated(c);
    }
    fn typed_tick_ctx(c: &mut Cpu) {
        a_speech_system_tick_event_contexts(c);
    }

    /// All ten slots visited: free slots skip, used slots with life > 0 decrement and stay used,
    /// life 1 -> 0 and life 0 -> -1 clear used, 0x80000001 -> 0x80000000 (negative: clear),
    /// 0x80000000 -> 0x7fffffff (positive: keep), and 0xffffffff -> 0xfffffffe (clear).
    #[test]
    fn speech_system_tick_event_contexts_boundary() {
        fakes::boundary_mapped(
            old_tick_ctx,
            typed_tick_ctx,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_1720);
                fill(c, &mut r, OBJ, 0x80);
                for i in 0..10u32 {
                    let b = OBJ + SPEECH_CTX_SLOTS + i * SPEECH_CTX_SLOT_SIZE;
                    let used = match (seed + i) % 4 {
                        0 | 1 => 0u32,
                        2 => 1u32,
                        _ => r.next_u32() | 1,
                    };
                    let life = match (seed + i * 3) % 10 {
                        0 => 0u32,
                        1 => 1,
                        2 => 2,
                        3 => 0x8000_0000,
                        4 => 0x8000_0001,
                        5 => 0xffff_ffff,
                        6 => 0x7fff_ffff,
                        _ => r.next_u32() | 1,
                    };
                    c.bus.write32(b, used);
                    c.bus.write32(b + SPEECH_CTX_LIFE, life);
                }
                c.g[A0][0] = sx(OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Song configuration. ----------------------------------------------------------------

    fn old_song_cfg_ctor(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b1a98__generated, c);
    }
    fn typed_song_cfg_ctor(c: &mut Cpu) {
        run_v0(a_csong_configuration_ctor, c);
    }

    /// All seeded fields, the float bits at +0x90, the three copies of the byte at 0x4a35a8 (at
    /// +0 and +0x20), and the constructor's copy loop at +0x44 (the twin's loop runs once);
    /// returns the whole 64-bit self pointer. Other object bytes stay as filled.
    #[test]
    fn csong_configuration_ctor_boundary() {
        fakes::boundary_mapped(
            old_song_cfg_ctor,
            typed_song_cfg_ctor,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_1a98);
                fill(c, &mut r, OBJ, 0x40);
                let b = (seed as u8).wrapping_mul(37).wrapping_add(1);
                c.bus.write8(SONG_CONFIG_SOURCE_BYTES, b);
                let high = if seed % 3 == 0 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                c.g[A0][0] = high | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_song_cfg_dtor(c: &mut Cpu) {
        ssx3_ee::s08::f_002b1b68__generated(c);
    }
    fn typed_song_cfg_dtor(c: &mut Cpu) {
        a_c_song_configuration_dtor(c);
    }

    /// Vtable word written at +0xa8 in every case; delete called only when bit 0 of flags is
    /// set.
    #[test]
    fn c_song_configuration_dtor_boundary() {
        fakes::boundary(old_song_cfg_dtor, typed_song_cfg_dtor, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002b_1b68);
            fill(c, &mut r, OBJ, 0x40);
            let flags = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                _ => 0xffff_ffff,
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(flags);
        });
    }

    // --- Song instance. --------------------------------------------------------------------

    fn old_path_cmd_a(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b2120__generated, c);
    }
    fn typed_path_cmd_a(c: &mut Cpu) {
        run_v0(a_song_instance_path_cmd_a, c);
    }

    /// PATH_setVolume called with mask 0x11000001 and the caller's a1 passed through; values
    /// zero, small, and high-bit; the fake answer depends on both arguments.
    #[test]
    fn song_instance_path_cmd_a_boundary() {
        fakes::boundary(old_path_cmd_a, typed_path_cmd_a, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002b_2120);
            let val = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => 0x80,
                _ => r.next_u32(),
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(val);
        });
    }

    fn old_fade_out(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b2418__generated, c);
    }
    fn typed_fade_out(c: &mut Cpu) {
        run_v0(a_song_instance_fade_out, c);
    }

    /// Negative stream handle skips the fade call; zero/positive handles fade over
    /// `(int)(seconds*1000)` ms with target 0 and handle 0 or a positive value; unlock always
    /// happens; +0x48 is set to 1 and the result is 1. Seconds include zero, negative, huge and
    /// PS2 float edge bits.
    #[test]
    fn song_instance_fade_out_boundary() {
        fakes::boundary(old_fade_out, typed_fade_out, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002b_2418);
            fill(c, &mut r, OBJ, 0x20);
            c.bus.write32(OBJ + SONG_FADED, r.next_u32() | 2);
            let handle = if seed % 3 == 0 {
                0xffff_ffffu32
            } else {
                match seed % 5 {
                    0 => 0,
                    1 => 1,
                    _ => r.next_u32() & 0x7fff_ffff,
                }
            };
            c.bus.write32(F_HANDLE, handle);
            let seconds = if seed % 5 == 0 {
                r.edge_f32()
            } else {
                const FLOATS: [u32; 7] = [
                    0x0000_0000,
                    0x3f80_0000,
                    0xbf80_0000,
                    0x3e80_0000,
                    0x447a_0000,
                    0x4b18_9680,
                    0xc47a_0000,
                ];
                FLOATS[seed as usize % FLOATS.len()]
            };
            c.f[12] = seconds;
            c.g[A0][0] = sx(OBJ);
        });
    }

    fn old_pick_loop(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b24c0__generated, c);
    }
    fn typed_pick_loop(c: &mut Cpu) {
        run_v0(a_song_instance_pick_random_loop, c);
    }

    /// Audio_Rand gets the pointer at gp+0x68c (the fake's answer depends on it and the fixture
    /// word); its result modulo the song's loop count is returned: count 0 (hardware divu
    /// remainder = dividend), 1, small, 0xffffffff, 0x80000000 and random counts.
    #[test]
    fn song_instance_pick_random_loop_boundary() {
        fakes::boundary(old_pick_loop, typed_pick_loop, SEEDS, &|c, seed| {
            let mut r = base(c, seed, 0x002b_24c0);
            fill(c, &mut r, OBJ, 0x20);
            fill(c, &mut r, SONG, 0x20);
            c.bus.write32(OBJ + SONG_OBJECT_PTR, SONG);
            let count = match seed % 7 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => r.next_u32() | 1,
                4 => 0xffff_ffff,
                5 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(SONG + SONG_LOOP_COUNT, count);
            let gp = c.g[GP][0] as u32;
            c.bus.write32(gp.wrapping_add(SPEECH_RNG_GP), RNG_PTR);
            c.bus.write32(F_RAND, r.next_u32());
            c.g[A0][0] = sx(OBJ);
        });
    }

    fn old_ms_to_beat(c: &mut Cpu) {
        run_f0(ssx3_ee::s08::f_002b2718__generated, c);
    }
    fn typed_ms_to_beat(c: &mut Cpu) {
        run_f0(a_song_instance_get_ms_to_next_beat, c);
    }

    /// GetBeatMs, GetPositionMs, GetBeatMs again (the fake answers two different beat lengths so
    /// the first value is the saved beat and the second is the fmodf divisor), then fmodf with
    /// f12 = position and f13 = the second beat; result is beat1 - fmodf result.
    #[test]
    fn song_instance_get_ms_to_next_beat_boundary() {
        fakes::boundary(old_ms_to_beat, typed_ms_to_beat, SEEDS, &|c, seed| {
            base(c, seed, 0x002b_2718);
            const FLOATS: [u32; 7] = [
                0x43fa_0000, // 500.0
                0x443b_8000, // 750.0
                0x0000_0000, // +0
                0x8000_0000, // -0
                0x3f80_0000, // 1.0
                0xc47a_0000, // -1000.0
                0x3eaa_aaab, // ~1/3
            ];
            let n = seed as usize;
            c.bus.write32(F_BEAT0, FLOATS[n % FLOATS.len()]);
            c.bus.write32(F_BEAT1, FLOATS[(n * 3 + 1) % FLOATS.len()]);
            c.bus.write32(F_POS_F, FLOATS[(n * 5 + 2) % FLOATS.len()]);
            c.bus.write32(F_BEAT_N, 0);
            c.g[A0][0] = sx(OBJ);
        });
    }

    fn old_delay(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b2850__generated, c);
    }
    fn typed_delay(c: &mut Cpu) {
        run_v0(a_song_instance_apply_delay_params, c);
    }

    /// Three delay rows into `(lw(q00+0x1f4)<<4) + lw(q00+0x248)` at +4 (p+0x78), +8 (p+0x7c)
    /// and +0 (p+0x80), with each pointer chain re-read per row and a varying destination base.
    #[test]
    fn song_instance_apply_delay_params_boundary() {
        fakes::boundary_mapped(
            old_delay,
            typed_delay,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_2850);
                let alias = seed % 4 == 3;
                if alias {
                    // Destination is p+0x78: row 1 overwrites p+0x7c and row 2 overwrites
                    // p+0x80, so rows 2 and 3 must reload p and see the earlier stores.
                    fill(c, &mut r, DELAY_P_STRUCT, 0x140);
                    c.bus.write32(DELAY_Q0, DELAY_P_STRUCT);
                    c.bus.write32(DELAY_P_STRUCT + 0x1f4, 0);
                    c.bus.write32(DELAY_P_STRUCT + 0x248, 0x78);
                } else {
                    fill(c, &mut r, DELAY_P_STRUCT, 0x40);
                    fill(c, &mut r, DELAY_Q00, 0x140);
                    c.bus.write32(DELAY_Q0, DELAY_Q00);
                    let k = seed % 4;
                    let d = 0x400 + (seed % 3) * 0x20;
                    c.bus.write32(DELAY_Q00 + 0x1f4, k);
                    c.bus.write32(DELAY_Q00 + 0x248, d);
                }
                c.bus.write32(DELAY_P, DELAY_P_STRUCT);
                c.bus.write32(DELAY_Q, DELAY_Q0);
                c.bus.write32(DELAY_P_STRUCT + 0x78, r.next_u32());
                c.bus.write32(DELAY_P_STRUCT + 0x7c, r.next_u32());
                c.bus.write32(DELAY_P_STRUCT + 0x80, r.next_u32());
                c.g[A0][0] = sx(DELAY_P);
                c.g[A1][0] = sx(DELAY_Q);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Music player. ---------------------------------------------------------------------

    fn old_set_volume(c: &mut Cpu) {
        ssx3_ee::s08::f_002b3c98__generated(c);
    }
    fn typed_set_volume(c: &mut Cpu) {
        a_music_player_set_song_volume(c);
    }

    /// Active +0x418 zero (no read/write); active nonzero with no song (+0x408 zero); active and
    /// song present: low byte of volume written at song+0x40 (volumes 0, 0x7f, 0x80, random).
    #[test]
    fn music_player_set_song_volume_boundary() {
        fakes::boundary_mapped(
            old_set_volume,
            typed_set_volume,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_3c98);
                fill(c, &mut r, OBJ, 0x120);
                fill(c, &mut r, SONG, 0x20);
                c.bus.write32(
                    OBJ + MP_ACTIVE,
                    if seed % 4 == 0 { 0 } else { r.next_u32() | 1 },
                );
                c.bus
                    .write32(OBJ + MP_SONG, if seed % 5 == 0 { 0 } else { SONG });
                let vol = match seed % 4 {
                    0 => 0u32,
                    1 => 0x7f,
                    2 => 0x80,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(vol);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_set_field54(c: &mut Cpu) {
        ssx3_ee::s08::f_002b3cc0__generated(c);
    }
    fn typed_set_field54(c: &mut Cpu) {
        a_music_player_set_song_field54(c);
    }

    /// No song (+0x408 zero: no write) vs song present (+0x54 written); +0x418 is not consulted.
    #[test]
    fn music_player_set_song_field54_boundary() {
        fakes::boundary_mapped(
            old_set_field54,
            typed_set_field54,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_3cc0);
                fill(c, &mut r, OBJ, 0x120);
                fill(c, &mut r, SONG, 0x20);
                c.bus
                    .write32(OBJ + MP_SONG, if seed % 3 == 0 { 0 } else { SONG });
                c.bus
                    .write32(OBJ + MP_ACTIVE, if seed % 2 == 0 { 0 } else { 1 });
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_enable_by_name(c: &mut Cpu) {
        ssx3_ee::s08::f_002b3ee8__generated(c);
    }
    fn typed_enable_by_name(c: &mut Cpu) {
        a_music_player_enable_song_by_name(c);
    }

    /// Branches: enabled count >= 64 (no calls); song count 0 and 0xffffffff (skip); no match
    /// over 3/5 songs; match first/second/third/fourth song (mask bit, count, 5 grid-word counter
    /// updates, early return); negative enabled count (0x80000000 < 64 signed, proceeds); the
    /// fake strstr repoints the song count after the first call (re-read after the call); grid
    /// row patterns include all-zero and mixed zero/nonzero words.
    #[test]
    fn music_player_enable_song_by_name_boundary() {
        fakes::boundary(
            old_enable_by_name,
            typed_enable_by_name,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_3ee8);
                fill(c, &mut r, OBJ, 0x260);
                let scenario = seed % 10;
                let w10 = seed / 10;
                let (enabled, song_count, match_at, patch): (u32, u32, u32, u32) = match scenario {
                    0 => (64 + w10, 3, 99, 0),
                    1 => (0, if w10 % 2 == 0 { 0 } else { 0xffff_ffff }, 99, 0),
                    2 => (seed % 63, 3, 99, 0),
                    3 => (seed % 63, 3, 0, 0),
                    4 => (seed % 63, 3, 1, 0),
                    5 => (seed % 63, 4, 2, 0),
                    6 => (0x8000_0000, 2, 0, 0),
                    7 => (seed % 63, 3, 99, 1),
                    8 => (seed % 63, 5, 3, 0),
                    _ => (seed % 63, 5, 99, 0),
                };
                c.bus.write32(OBJ + MP_SONG_COUNT, song_count);
                c.bus.write32(OBJ + MP_ENABLED_COUNT, enabled);
                let mask = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.bus.write64(OBJ + MP_MASK, mask);
                let pats: [[u32; 5]; 4] = [
                    [0, 0, 0, 0, 0],
                    [1, 0, 1, 0, 1],
                    [0, 1, 0, 1, 0],
                    [1, 1, 1, 1, 1],
                ];
                for row in 0..6u32 {
                    let pat = pats[((seed + row) % 4) as usize];
                    for k in 0..5u32 {
                        c.bus.write32(
                            OBJ + MP_GRID + row * MP_GRID_STRIDE + k * 4,
                            pat[k as usize],
                        );
                    }
                }
                for i in 0..16u32 {
                    c.bus.write32(SCRIPT + i * 4, 0);
                }
                if match_at < 16 {
                    c.bus.write32(SCRIPT + match_at * 4, 1);
                }
                c.bus.write32(F_STRSTR_N, 0);
                c.bus.write32(F_STRSTR_MP, OBJ);
                c.bus.write32(F_STRSTR_PATCH, patch);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(NAME_PTR);
            },
        );
    }

    fn old_enable_song(c: &mut Cpu) {
        ssx3_ee::s08::f_002b3fe8__generated(c);
    }
    fn typed_enable_song(c: &mut Cpu) {
        a_music_player_enable_song(c);
    }

    /// Enabled count >= 64 skips; negative count (0x80000000) proceeds; otherwise mask ORs bit
    /// `idx & 63` (idx 0, 63 high bit, random 0..62; bit already set or clear), count increments,
    /// and the five grid words at +0x420+idx*0x14 drive the per-channel counters at +0x920.
    #[test]
    fn music_player_enable_song_boundary() {
        fakes::boundary_mapped(
            old_enable_song,
            typed_enable_song,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_3fe8);
                fill(c, &mut r, OBJ, 0x260);
                let enabled: u32 = match seed % 8 {
                    0 => 64 + (seed / 8),
                    1 => 0x8000_0000,
                    _ => seed % 64,
                };
                c.bus.write32(OBJ + MP_ENABLED_COUNT, enabled);
                let idx = match seed % 10 {
                    0 => 0u32,
                    1 => 63u32,
                    _ => (seed % 63) as u32,
                };
                let mask0 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                let bit = 1u64 << (idx & 63);
                let mask = if seed % 3 == 0 {
                    mask0 | bit
                } else {
                    mask0 & !bit
                };
                c.bus.write64(OBJ + MP_MASK, mask);
                let pats: [[u32; 5]; 4] = [
                    [0, 0, 0, 0, 0],
                    [1, 0, 1, 0, 1],
                    [0, 1, 0, 1, 0],
                    [1, 1, 1, 1, 1],
                ];
                let pat = pats[(seed % 4) as usize];
                for k in 0..5u32 {
                    c.bus.write32(
                        OBJ + MP_GRID + idx * MP_GRID_STRIDE + k * 4,
                        pat[k as usize],
                    );
                }
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(idx);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn song_part_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        fill(c, &mut r, OBJ, 0x100);
        let cur = if seed % 2 == 0 {
            (seed % 17) as u32
        } else {
            match seed % 4 {
                0 => 0x8000_0000u32,
                1 => 0xffff_ffff,
                2 => 0x7fff_ffff,
                _ => 0,
            }
        };
        c.bus.write32(OBJ + MP_CURRENT_SONG, cur);
        let arg: u64 = match seed % 8 {
            0 => 0,
            1 => (seed % 100) as u64,
            2 => 0x0000_0000_ffff_ffff,
            3 => 0xffff_ffff_ffff_ffff,
            4 => 0xffff_ffff_0000_0005,
            5 => 0xffff_ffff_8000_0000,
            6 => 0xffff_ffff_ffff_ffff,
            _ => 0x0000_0000_8000_0000,
        };
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = arg;
    }

    fn old_song_title(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b40f0__generated, c);
    }
    fn typed_song_title(c: &mut Cpu) {
        run_v0(a_music_player_get_song_title, c);
    }

    fn old_song_artist(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b4120__generated, c);
    }
    fn typed_song_artist(c: &mut Cpu) {
        run_v0(a_music_player_get_song_artist, c);
    }

    fn old_song_album(c: &mut Cpu) {
        run_v0(ssx3_ee::s08::f_002b4150__generated, c);
    }
    fn typed_song_album(c: &mut Cpu) {
        run_v0(a_music_player_get_song_album, c);
    }

    /// Song arg nonnegative full 64-bit (including a positive register whose low word has bit 31
    /// set and a high-bit-only positive value), negative full 64-bit (including a low word that
    /// is positive: whole-register test) selecting +0x3f0; current song negative (lw sign
    /// extension) returns null; sizes 100 bytes per song plus each table offset.
    #[test]
    fn music_player_get_song_title_boundary() {
        fakes::boundary_mapped(
            old_song_title,
            typed_song_title,
            SEEDS,
            &|c, seed| song_part_setup(c, seed, 0x002b_40f0),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn music_player_get_song_artist_boundary() {
        fakes::boundary_mapped(
            old_song_artist,
            typed_song_artist,
            SEEDS,
            &|c, seed| song_part_setup(c, seed, 0x002b_4120),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn music_player_get_song_album_boundary() {
        fakes::boundary_mapped(
            old_song_album,
            typed_song_album,
            SEEDS,
            &|c, seed| song_part_setup(c, seed, 0x002b_4150),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Value forms, and the song queries on them. --------------------------------------------

    fn status_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
        path_fakes::status(c, r, s);
        c.g[A0][0] = driver_fakes::pointer(r, 5);
    }

    fn request_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        path_fakes::song(c, r, s, seed);
        // Without a stream the game asks with the word it left here.
        path_fakes::stale_word(c, 0x2c, u32::MAX);
        fill(c, r, STATUS_OUT, 8);
        c.g[A1][0] = driver_fakes::pointer(r, STATUS_OUT);
    }

    fn position_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        path_fakes::song(c, r, s, seed);
        path_fakes::stale_word(c, 0x4c, u32::MAX);
    }

    const STATUS_OUT: u32 = driver_fakes::OBJECT;
    const HANDLE: u32 = SONG_INSTANCE_GET_STREAM_HANDLE;

    const REQUEST: Row = Row {
        entry: 0x002b_25c8,
        old: ssx3_ee::s08::f_002b25c8__generated,
        table: TYPED,
        returns: Returns::Word,
        seeds: 1200,
        unwind_seeds: 60,
        fixture: request_fixture,
        exits: &[(&[HANDLE], None), (&[HANDLE, HANDLE], Some(0))],
        kept: &[],
        watch: &[],
    };

    #[test]
    fn plat_status_matches_pointer() {
        const OUT: u32 = driver_fakes::BASE + 0x1_0000;
        let row = Row {
            fixture: status_fixture,
            ..REQUEST
        };
        for seed in 0..row.seeds {
            let by_value = driver_fakes::run_form(row, seed, |c| {
                plat_status(c, 5)
                    .unwrap()
                    .map(|status| (status.handle, status.elapsed_ms, status.remaining_ms))
            });
            let by_pointer = driver_fakes::run_form(row, seed, |c| {
                let player = c.bus.read32(TRACK_TABLE + 4 * 5);
                let handle = path_plat_get_status(c, 5, OUT, OUT + 4).unwrap() as i32;
                let times = (c.bus.read32(OUT), c.bus.read32(OUT + 4));
                (player != 0).then_some((handle, times.0, times.1))
            });
            assert!(by_value == by_pointer, "seed {seed}");
        }
    }

    #[test]
    fn song_instance_get_request_status_boundary() {
        driver_fakes::check(REQUEST);
    }

    #[test]
    fn song_request_status_matches_pointer() {
        const OUT: u32 = driver_fakes::BASE + 0x1_0000;
        for seed in 0..REQUEST.seeds {
            let by_value = driver_fakes::run_form(REQUEST, seed, |c| {
                let song = abi::arg64(c, 0);
                let status = song_request_status(c, song).unwrap();
                [
                    status.code,
                    status.state,
                    status.position_ms,
                    status.remaining_ms,
                    status.outstanding_ms,
                ]
            });
            let by_pointer = driver_fakes::run_form(REQUEST, seed, |c| {
                let song = abi::arg64(c, 0);
                let code = song_instance_get_request_status(c, song, OUT).unwrap();
                let mut word = |at: u32| c.bus.read32(OUT + 4 * at);
                [code as u32, word(0), word(1), word(2), word(3)]
            });
            assert!(by_value == by_pointer, "seed {seed}");
        }
    }

    #[test]
    fn song_instance_get_position_ms_boundary() {
        driver_fakes::check(Row {
            entry: 0x002b_2600,
            old: ssx3_ee::s08::f_002b2600__generated,
            returns: Returns::Float,
            fixture: position_fixture,
            exits: &[(&[HANDLE], None), (&[HANDLE, HANDLE], None)],
            ..REQUEST
        });
    }
}
