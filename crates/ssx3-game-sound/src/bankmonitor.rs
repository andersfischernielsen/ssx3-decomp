//! `bankmonitor` (sound system, bank manager/monitor, audio and stream states).
//!
//! Native (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-1`): the
//! `FileParser` destructor and section-end test, the bank monitor's delete/timer/tick helpers, the
//! Pathfinder sound back end's player and bank tables (`pathxSND_*`), the audio random helper and
//! the status refresh.
//!
//! The objects stay in guest RAM where the register-level sound code still reads them, through the
//! named offsets below (`FileParser`, `cBankMonitor`/`cMonitorInstance`/`cBankMonitorInstance`,
//! `tPathPlayer`/`tPathRequest`/`tPathBank`). Every guest callee (the sound-library status and
//! volume queries, `memset`, the instance reset/fade/poll helpers, the allocator and the
//! `SNDSTRM_overhead` query) stays a call by address so the call logs match the old bodies.
//!
//! `PATH_PlatRefreshStatus` (`pathxSND_refreshAll`) gets the driver's status records by value. Its
//! elapsed milliseconds of a bank sound go through `FpuF32` in the old operation order.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, event delivery at
//! loop back edges, and stale caller-saved argument registers a callee does not read.

use crate::abi::{self, arg, set_ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::guest_call;
use crate::ps2f::FpuF32;
use crate::sound_state::BankMonitorInstance;
use crate::soundsys_7::IniParser;
use crate::streamsys::{STATE_INACTIVE, STATE_PLAYING, STATE_QUEUED};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::pathfinder::{
    PathPlayer, read_player, read_request, with_player, with_request,
};
use ssx3_game_sys::snd_util::get_sound_info_value;
use ssx3_game_sys::sndstrm::{get_request_status_value, get_status_value};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

#[cfg(test)]
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SND_TIME_REMAINING: u32 = 0x003b_8ad8;
#[cfg(test)]
const SND_GET_VOLUME: u32 = 0x003b_86c0;
#[cfg(test)]
const SNDSTRM_GET_VOLUME: u32 = 0x003b_7f18;

// --- Guest data and layouts. -------------------------------------------------------------------

/// `FileParser`: `mFileSize`, `mBasePtr`, `mPtr`.
const FP_FILE_SIZE: u32 = 0x0;
const FP_BASE_PTR: u32 = 0x4;
const FP_PTR: u32 = 0x8;

/// `cMonitorInstance` / `cMonitor` / `cBankMonitor` fields.
const MI_COUNT_RESET: u32 = 0x4;
const MI_COUNTDOWN: u32 = 0x8;
#[cfg(test)]
const MON_COUNTER: u32 = 0x88;
#[cfg(test)]
const MON_PAUSED: u32 = 0x94;
#[cfg(test)]
const BM_INSTANCES: u32 = 0x8ec;
const BMI_SIZE: u32 = 0xc0;
const BMI_COUNT: u32 = 64;
#[cfg(test)]
const BMI_MONITOR_TYPE: u32 = 0x0;
#[cfg(test)]
const BMI_BANK_ID: u32 = 0xc;
#[cfg(test)]
const BMI_OWNER: u32 = 0x80;
#[cfg(test)]
const BMI_CALLBACK: u32 = 0xa8;

/// `pathxSND_players[24]` and `pathxSND_banks[24]` (0x28-byte records).
const PATH_PLAYERS: u32 = 0x004d_3e98;
const PATH_PLAYER_COUNT: u32 = 24;
const PATH_BANKS: u32 = 0x004d_3ef8;
const PATH_BANK_COUNT: u32 = 24;
const PATH_BANK_STRIDE: u32 = 0x28;

/// `gp + 0x6a8` (`pathxSND_syncCallback`) and `gp + 0x6ac` (`pathxSND_timerClientId`).
const GP_SYNC_CALLBACK: u32 = 0x6a8;
const GP_TIMER_CLIENT: u32 = 0x6ac;
/// `pathxSND_syncTask` (the sync task unregistered on shutdown).
const PATH_SYNC_TASK: u32 = 0x002a_e020;

/// `tPathPlayer` fields.
#[cfg(test)]
const PL_HANDLE: u32 = 0x0;
#[cfg(test)]
const PL_PATCH: u32 = 0x4;
#[cfg(test)]
const PL_IS_BANK: u32 = 0x64;
#[cfg(test)]
const PL_REQUEST_COUNT: u32 = 0x66;
#[cfg(test)]
const PL_REQUESTS: u32 = 0x6c;

/// `tPathRequest` fields (stride 0xc).
#[cfg(test)]
const RQ_HANDLE: u32 = 0x4;
const RQ_STRIDE: u32 = 0xc;

/// `tPathBank` fields.
const BK_INDEX: u32 = 0x0;
const BK_HANDLE: u32 = 0x4;
const BK_PLAYER: u32 = 0x8;
const BK_MEMORY: u32 = 0x14;
const BK_USED: u32 = 0x1c;
const BK_LAST_PLAY: u32 = 0x24;

/// What the sound library answers about a bank or stream it does not know.
const SOUND_UNKNOWN: u32 = -8i32 as u32;
/// A request's handle once its voice or stream request is gone.
const NO_HANDLE: u32 = u32::MAX;
/// `SND_TimeRemaining` counts in 10 ms ticks.
const MS_PER_TICK: u32 = 10;
/// 1000.0.
const MS_PER_SECOND: u32 = 0x447a_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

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

/// `mBankMonitorInstance` of the `cBankMonitor` at `monitor`: the 64 instances' array.
fn bank_instances(c: &mut Cpu, monitor: u32) -> u32 {
    audio::read_audio_base(c, monitor, audio::BANK_MONITOR, |a| a.bank_monitor_instance)
}

/// The `mMonitorInstance` index of the `cMonitorInstance` at `this`, with the audio system's
/// address, when it is one of the singleton's (`gp + 0x410`); `None` for any other address (a
/// fixture's), which stays raw guest bytes.
fn timer_slot(c: &mut Cpu, this: u32) -> Option<(u32, usize)> {
    let audio = match gp_word(c, audio::GP_SSX_AUDIO as u32) {
        0 => c.state::<audio::Building>().0,
        set => set,
    };
    if audio == 0 {
        return None;
    }
    let rel = this.wrapping_sub(audio.wrapping_add(audio::MONITOR + 0x98));
    let index = rel / audio::SsxAudio::MONITOR_INSTANCE_SIZE;
    if rel.is_multiple_of(audio::SsxAudio::MONITOR_INSTANCE_SIZE) && index < 48 {
        Some((audio, index as usize))
    } else {
        None
    }
}

fn player_base(idx: u32) -> u32 {
    PATH_PLAYERS.wrapping_add(idx.wrapping_shl(2))
}

fn bank_slot(index: u32) -> u32 {
    PATH_BANKS.wrapping_add(index.wrapping_mul(PATH_BANK_STRIDE))
}

// --- FileParser. -------------------------------------------------------------------------------

/// `FileParser::~FileParser()` (0x2a7890): free `mBasePtr` when set, then delete `this` when bit 0
/// of `flags` is set. Returns the delete result when called, otherwise 0.
pub fn ini_parser_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    let base = rd32(c, this.wrapping_add(FP_BASE_PTR));
    free_ini_file(c, base)?;
    if flags & 1 == 0 {
        return Ok(0);
    }
    ssx3_game_mem::delete::call_builtin_delete_a(c, this)
}

/// Free the file buffer of a parser (`mBasePtr`) when there is one.
fn free_ini_file(c: &mut Cpu, base: u32) -> R<()> {
    if base != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, base)?;
    }
    Ok(())
}

impl IniParser {
    /// The destructor's free of an owned parser (`FileParser::~FileParser`, 0x2a7890, without the
    /// `delete this`): free the file buffer `IniParser::open` allocated.
    pub fn close(self, c: &mut Cpu) -> R<()> {
        free_ini_file(c, self.base)
    }
}

/// `FileParser_IsEOF` (0x2a7f90): at the end of a section: 1 when the file position is at or past
/// `mFileSize`, or when the next character after skipping whitespace is NUL or `[`.
pub fn ini_parser_at_section_end(c: &mut Cpu, this: u32) -> R<u32> {
    let size = rd32(c, this.wrapping_add(FP_FILE_SIZE)) as i32;
    let base = rd32(c, this.wrapping_add(FP_BASE_PTR));
    let ptr = rd32(c, this.wrapping_add(FP_PTR));
    let diff = ptr.wrapping_sub(base) as i32;
    if !((diff as i64) < (size as i64)) {
        return Ok(1);
    }
    crate::soundsys_20::call_ini_parser_skip_whitespace(c, this)?;
    let ptr = rd32(c, this.wrapping_add(FP_PTR));
    let ch = c.lb(ptr);
    if ch == 0 || ch == 0x5b { Ok(1) } else { Ok(0) }
}

// --- Bank monitor: instance loops. --------------------------------------------------------------

/// `cBankMonitor::BANKMONITOR_Destroy(self, i)` (0x2ad398): reset `mBankMonitorInstance[i]`.
pub fn bank_monitor_reset_instance(c: &mut Cpu, self_: u32, index: u32) -> R<()> {
    let base = bank_instances(c, self_);
    let inst = base.wrapping_add(index.wrapping_mul(BMI_SIZE));
    crate::streamsys::call_bank_monitor_instance_reset(c, inst)?;
    Ok(())
}

/// `cBankMonitor::BANKMONITOR_DestroyAll(self)` (0x2ad3c0): reset all 64 instances, lowest index
/// first.
pub fn bank_monitor_stop_all(c: &mut Cpu, self_: u32) -> R<u32> {
    for i in 0..BMI_COUNT {
        call_bank_monitor_reset_instance(c, self_, i)?;
    }
    Ok(0)
}

/// `cBankMonitor::BANKMONITOR_DestroyAll1(self, key)` (0x2ad410): reset every instance whose
/// 8-byte member-function pointer callback matches `key` (same index, and the same low-16 function
/// word unless the key index is -1, or the same full function word).
pub fn bank_monitor_stop_by_callback(c: &mut Cpu, self_: u32, key: u64) -> R<()> {
    let key_index = (((key >> 16) as u16) as i16) as i32;
    let key_fn16 = (((key >> 32) as u16) as i16) as i32;
    let key_fn32 = ((key >> 32) as u32) as i32;
    for i in 0..BMI_COUNT {
        let base = bank_instances(c, self_);
        let inst = base.wrapping_add(i.wrapping_mul(BMI_SIZE));
        let callback = c.read_object::<BankMonitorInstance, _>(inst, |i| i.callback);
        let inst_index = i32::from(callback.index);
        let inst_fn16 = callback.pfn as u16 as i16 as i32;
        let inst_fn32 = callback.pfn as i32;
        if key_index == inst_index
            && ((key_index != -1 && key_fn16 == inst_fn16) || key_fn32 == inst_fn32)
        {
            crate::streamsys::call_bank_monitor_instance_reset(c, inst)?;
        }
    }
    Ok(())
}

/// `cBankMonitor::BANKMONITOR_DestroyAllWithPtr(self, owner)` (0x2ad4d8): reset every instance
/// whose owner pointer (`+0x80`) equals `owner`.
pub fn bank_monitor_stop_by_owner(c: &mut Cpu, self_: u32, owner: u32) -> R<()> {
    for i in 0..BMI_COUNT {
        let base = bank_instances(c, self_);
        let inst = base.wrapping_add(i.wrapping_mul(BMI_SIZE));
        if c.read_object::<BankMonitorInstance, _>(inst, |i| i.owner) == owner {
            crate::streamsys::call_bank_monitor_instance_reset(c, inst)?;
        }
    }
    Ok(())
}

/// `cBankMonitor::BANKMONITOR_StopBank(self, id, FadeTime)` (0x2ad650): stop active bank voices
/// whose bank id matches `id` with fade (when `FadeTime != 0`) or at once.
pub fn bank_monitor_stop_by_bank(c: &mut Cpu, self_: u32, id: u32, fade_time: FpuF32) -> R<()> {
    let fade_zero = fade_time.eq_s(FpuF32::ZERO);
    for i in 0..BMI_COUNT {
        let base = bank_instances(c, self_);
        let inst = base.wrapping_add(i.wrapping_mul(BMI_SIZE));
        let free = crate::bank_instance::call_poll_free(c, inst)?;
        if free != 0 {
            continue;
        }
        let inst = bank_instances(c, self_).wrapping_add(i.wrapping_mul(BMI_SIZE));
        if c.read_object::<BankMonitorInstance, _>(inst, |i| i.kind) != 1 {
            continue;
        }
        if c.read_object::<BankMonitorInstance, _>(inst, |i| i.bank) != id {
            continue;
        }
        if fade_zero {
            crate::streamsys::call_bank_monitor_instance_reset(c, inst)?;
        } else {
            crate::streamsys_2::call_bank_monitor_instance_fade_volume(
                c,
                inst,
                0xffff_ffff,
                1,
                fade_time.0,
            )?;
        }
    }
    Ok(())
}

// --- cMonitorInstance. --------------------------------------------------------------------------

/// `cMonitorInstance::cMonitorInstance(self)` (0x2ad848): `mEnabled = 0`, `mCountReset = -1`.
pub fn bank_monitor_timer_init(c: &mut Cpu, this: u32) -> u32 {
    match timer_slot(c, this) {
        Some((audio, i)) => audio::with_audio(c, audio, |a| {
            a.monitor_instance[i].enabled = 0;
            a.monitor_instance[i].count_reset = -1;
        }),
        None => {
            wr32(c, this, 0);
            wr32(c, this.wrapping_add(MI_COUNT_RESET), 0xffff_ffff);
        }
    }
    this
}

/// `cMonitorInstance::~cMonitorInstance(self, flags)` (0x2ad860): delete `this` when bit 0 of
/// `flags` is set.
pub fn bank_monitor_timer_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `cMonitorInstance::IsFree(self)` (0x2ad930): `mCountReset == -1`.
pub fn bank_monitor_timer_is_free(c: &mut Cpu, this: u32) -> u32 {
    match timer_slot(c, this) {
        Some((audio, i)) => {
            audio::read_audio(c, audio, |a| a.monitor_instance[i].count_reset == -1) as u32
        }
        None => (rd32(c, this.wrapping_add(MI_COUNT_RESET)) == 0xffff_ffff) as u32,
    }
}

/// `cMonitorInstance::CountReset(self, period)` (0x2ad970): `mCountdown` and `mCountReset`.
pub fn bank_monitor_timer_set_period(c: &mut Cpu, this: u32, period: u32) {
    match timer_slot(c, this) {
        Some((audio, i)) => audio::with_audio(c, audio, |a| {
            a.monitor_instance[i].countdown = period as i32;
            a.monitor_instance[i].count_reset = period as i32;
        }),
        None => {
            wr32(c, this.wrapping_add(MI_COUNTDOWN), period);
            wr32(c, this.wrapping_add(MI_COUNT_RESET), period);
        }
    }
}

/// `cMonitorInstance::Enable(self)` (0x2ad980): `mEnabled = 1`.
pub fn bank_monitor_timer_enable(c: &mut Cpu, this: u32) -> u32 {
    set_timer_enabled(c, this, 1);
    1
}

/// `cMonitorInstance::Disable(self)` (0x2ad990): `mEnabled = 0`.
pub fn bank_monitor_timer_disable(c: &mut Cpu, this: u32) {
    set_timer_enabled(c, this, 0);
}

fn set_timer_enabled(c: &mut Cpu, this: u32, enabled: i32) {
    match timer_slot(c, this) {
        Some((audio, i)) => {
            audio::with_audio(c, audio, |a| a.monitor_instance[i].enabled = enabled)
        }
        None => wr32(c, this, enabled as u32),
    }
}

/// `cMonitor::MONITOR_Update(self)` (0x2adc10): advance `mCounter` unless paused.
pub fn bank_monitor_tick(c: &mut Cpu, this: u32) -> u32 {
    audio::with_audio_base(c, this, audio::MONITOR, |a| {
        if a.monitor_paused != 0 {
            return a.monitor_paused as u32;
        }
        a.monitor_counter = a.monitor_counter.wrapping_add(1);
        a.monitor_counter as u32
    })
}

// --- Audio random. -----------------------------------------------------------------------------

/// `cSoundSys::SndRand()` (0x2adf60): forward to `BXrand()` and return its result.
pub fn audio_rand(c: &mut Cpu) -> R<()> {
    let _ = ssx3_game_bx::bxrandom::call_rand_next_main(c)?;
    Ok(())
}

// --- Pathfinder player/bank tables. ------------------------------------------------------------

/// `pathxSND_getPlayer(slot)` (0x2adfb0).
pub fn path_get_track_data(c: &mut Cpu, slot: u32) -> u32 {
    rd32(c, player_base(slot))
}

/// `pathxSND_shutdown()` (0x2ae100): unregister the 100 Hz client and sync task when the sync
/// callback is installed, then clear both globals.
pub fn path_plat_shutdown(c: &mut Cpu) -> R<()> {
    if gp_word(c, GP_SYNC_CALLBACK) != 0 {
        let client = gp_word(c, GP_TIMER_CLIENT);
        ssx3_game_sys::snd::call_remove_tick_callback(c, client)?;
        ssx3_game_sys::ealib::call_adapt_timer_remove_callback(c, PATH_SYNC_TASK)?;
        set_gp_word(c, GP_SYNC_CALLBACK, 0);
        set_gp_word(c, GP_TIMER_CLIENT, 0);
    }
    Ok(())
}

/// `pathxSND_initPlayer(self)` (0x2ae138): zero the 0x70-byte player then set the -1 defaults and
/// the dirty flag.
pub fn path_plat_track_init(c: &mut Cpu, this: u32) -> R<u32> {
    c.lend_span(this, PathPlayer::SIZE, |c| {
        ssx3_game_libc::mem::call_memset(c, this, 0, 0x70)
    })?;
    with_player(c, this, |p| {
        p.dirty = 1;
        p.pending = 0xffff_ffff;
        p.handle = 0xffff_ffff;
        p.patch = 0xffff_ffff;
        p.request_count = -1;
        p.current = 0xffff_ffff;
    });
    Ok(1)
}

/// `pathxSND_forgetPlayer(player)` (0x2ae188): clear every player-table entry pointing at
/// `player`.
pub fn path_plat_remove_track_slot(c: &mut Cpu, player: u32) {
    for i in 0..PATH_PLAYER_COUNT {
        let slot = player_base(i);
        if rd32(c, slot) == player {
            wr32(c, slot, 0);
        }
    }
}

/// `pathxSND_findFreePlayer()` (0x2ae1b8): first null player slot, or -1.
pub fn path_plat_find_free_track_slot(c: &mut Cpu) -> u32 {
    for i in 0..PATH_PLAYER_COUNT {
        if rd32(c, player_base(i)) == 0 {
            return i;
        }
    }
    0xffff_ffff
}

/// `pathxSND_clearBank(self)` (0x2ae1f0): zero the 0x28-byte record and set its first three words
/// to -1.
pub fn path_plat_bank_slot_init(c: &mut Cpu, this: u32) -> R<()> {
    ssx3_game_libc::mem::call_memset(c, this, 0, 0x28)?;
    wr32(c, this, 0xffff_ffff);
    wr32(c, this.wrapping_add(0x8), 0xffff_ffff);
    wr32(c, this.wrapping_add(0x4), 0xffff_ffff);
    Ok(())
}

/// `pathxSND_findBank(bank, id)` (0x2ae230): first matching bank record, or -8. `bank < 0` finds a
/// free record.
pub fn path_plat_find_bank_slot(c: &mut Cpu, bank: i32, id: i32) -> u32 {
    for i in 0..PATH_BANK_COUNT {
        let rec = bank_slot(i);
        let player = rd32(c, rec.wrapping_add(BK_PLAYER)) as i32;
        if bank >= 0 {
            if player == bank && (id < 0 || (rd32(c, rec.wrapping_add(BK_INDEX)) as i32) == id) {
                return i;
            }
        } else if player < 0 {
            return i;
        }
    }
    0xffff_fff8
}

/// `pathxSND_addBank(slotIndex, bankName, bankIndex, bankHandle)` (0x2ae298): register a loaded
/// bank in the matching or a free record and return `bankHandle`, or -13.
pub fn path_plat_add_bank(
    c: &mut Cpu,
    slot_index: u32,
    bank_index: u32,
    bank_handle: u32,
) -> R<u32> {
    let mut idx = call_path_plat_find_bank_slot(c, slot_index, bank_index)? as i32;
    if idx < 0 {
        idx = call_path_plat_find_bank_slot(c, 0xffff_ffff, 0xffff_ffff)? as i32;
    }
    if idx < 0 {
        return Ok(0xffff_fff3);
    }
    let rec = bank_slot(idx as u32);
    wr32(c, rec.wrapping_add(BK_USED), 1);
    wr32(c, rec.wrapping_add(BK_PLAYER), slot_index);
    wr32(c, rec.wrapping_add(BK_INDEX), bank_index);
    wr32(c, rec.wrapping_add(BK_HANDLE), bank_handle);
    Ok(bank_handle)
}

/// `pathxSND_removeBank(slotIndex, bankIndex)` (0x2ae328): clear the matching record (calling
/// `SNDbankremove(-1)` when it holds a handle) and return 0, or -1 when none matches.
pub fn path_plat_remove_bank(c: &mut Cpu, slot_index: u32, bank_index: u32) -> R<u32> {
    let idx = call_path_plat_find_bank_slot(c, slot_index, bank_index)? as i32;
    if idx < 0 {
        return Ok(0xffff_ffff);
    }
    let rec = bank_slot(idx as u32);
    if (rd32(c, rec.wrapping_add(BK_HANDLE)) as i32) >= 0 {
        ssx3_game_sys::snd::call_bank_remove(c, 0xffff_ffff)?;
        wr32(c, rec.wrapping_add(BK_LAST_PLAY), 0xffff_ffff);
        wr32(c, rec.wrapping_add(BK_MEMORY), 0);
        wr32(c, rec.wrapping_add(BK_HANDLE), 0xffff_ffff);
        wr32(c, rec.wrapping_add(BK_PLAYER), 0xffff_ffff);
        wr32(c, rec.wrapping_add(BK_INDEX), 0xffff_ffff);
        wr32(c, rec.wrapping_add(BK_USED), 0);
    }
    Ok(0)
}

/// `pathxSND_evictOldestBank(slotIndex)` (0x2ae3a8): walk the slot's bank records, pick the one
/// with the smallest non-negative play time and remove it; 0 when none has a play time.
pub fn path_plat_remove_oldest_bank(c: &mut Cpu, slot_index: u32) -> R<u32> {
    let mut best = 0x7fff_ffffi32;
    let mut best_idx = -1i32;
    let mut i = 0i32;
    while i < PATH_BANK_COUNT as i32 {
        let id = call_path_plat_find_bank_slot(c, slot_index, i as u32)? as i32;
        if id < 0 {
            break;
        }
        let rec = bank_slot(id as u32);
        let play_time = rd32(c, rec.wrapping_add(BK_LAST_PLAY)) as i32;
        if play_time >= 0 && play_time < best {
            best = play_time;
            best_idx = i;
        }
        i += 1;
    }
    if best_idx == -1 {
        return Ok(0);
    }
    call_path_plat_remove_bank(c, slot_index, best_idx as u32)
}

/// `pathxSND_getPlayerSize(n, maxChunks)` (0x2ae478): `0x70 + 12 * n` plus the stream overhead
/// when `maxChunks > 0`, rounded up to a multiple of 16 (always adding 1..16 bytes).
pub fn path_plat_calc_track_mem_size(c: &mut Cpu, n: u32, max_chunks: i32) -> R<u32> {
    let mut size = n.wrapping_mul(0xc).wrapping_add(0x70);
    if max_chunks > 0 {
        let overhead =
            ssx3_game_sys::sndstrm::call_adapt_calc_mem_size_ex(c, n, max_chunks as u32)?;
        size = size.wrapping_add(overhead);
    }
    Ok(size.wrapping_add(0x10).wrapping_sub(size & 0xf))
}

/// `pathxSND_setPreload(idx, preloadData, preloadSize)` (0x2ae768): store the preload fields of an
/// open stream player slot.
pub fn path_plat_set_track_file(
    c: &mut Cpu,
    idx: u32,
    preload_data: u32,
    preload_size: u32,
) -> u32 {
    if idx >= PATH_PLAYER_COUNT {
        return PATH_PLAYERS & 0xffff_0000;
    }
    let base = PATH_PLAYERS;
    let player = rd32(c, base.wrapping_add(idx.wrapping_shl(2)));
    if player == 0 {
        return base;
    }
    let is_bank = read_player(c, player, |p| p.is_bank as i8 as i32 as u32);
    if is_bank != 0 {
        return is_bank;
    }
    with_player(c, player, |p| {
        p.preload_size = preload_size;
        p.preload_data = preload_data;
    });
    0
}

/// `pathxSND_releaseHold(idx, holdTime)` (0x2ae9f8): for a stream slot, set the hold of request
/// 0's handle.
pub fn path_plat_clear_prebuffer(c: &mut Cpu, idx: u32, hold_time: u32) -> R<()> {
    let player = rd32(c, player_base(idx));
    if read_player(c, player, |p| p.is_bank) == 0 {
        let reqs = read_player(c, player, |p| p.requests);
        let handle = read_request(c, reqs, |r| r.handle);
        ssx3_game_sys::sndstrm::call_adapt_set_prebuffer(c, handle, hold_time)?;
    }
    Ok(())
}

/// `pathxSND_markDirty(idx)` (0x2aec28): mark a player slot dirty; 1, or -8 when unused.
pub fn path_plat_mark_track_dirty(c: &mut Cpu, idx: u32) -> u32 {
    let player = rd32(c, player_base(idx));
    if player == 0 {
        return 0xffff_fff8;
    }
    with_player(c, player, |p| p.dirty = 1);
    1
}

/// The `idx`th request of a player. Its address is read from the player each time: the sound
/// calls in between may replace the table.
fn request(c: &mut Cpu, player: u32, idx: u32) -> u32 {
    read_player(c, player, |p| p.requests).wrapping_add(idx.wrapping_mul(RQ_STRIDE))
}

/// What a refresh finds out about a player's sound.
struct PlayPosition {
    /// The sound library's answer about the bank or stream; `SOUND_UNKNOWN` when it was not asked.
    status: u32,
    elapsed_ms: u32,
    remaining_ms: u32,
}

impl PlayPosition {
    const UNKNOWN: Self = Self {
        status: SOUND_UNKNOWN,
        elapsed_ms: 0,
        remaining_ms: 0,
    };
}

/// `pathxSND_refreshAll(reset)` (0x2aefa8): under the sound lock, bring every open player's
/// status, volume and play position up to date, or with `reset` mark every one dirty. Returns the
/// `v0` that `SND_Unlock` leaves.
pub fn path_plat_refresh_status(c: &mut Cpu, reset: u32) -> R<u64> {
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    for idx in 0..PATH_PLAYER_COUNT {
        if idx != 0 && event_due(c) {
            deliver_event_here(c, 0x002a_eff0);
        }
        let player = rd32(c, player_base(idx));
        if player == 0 {
            continue;
        }
        if reset != 0 {
            with_player(c, player, |p| {
                p.status = 0;
                p.dirty = 1;
            });
            continue;
        }
        let handle = with_player(c, player, |p| {
            p.busy = 1;
            p.handle
        });
        let position = if (handle as i32) < 0 {
            PlayPosition::UNKNOWN
        } else if read_player(c, player, |p| p.is_bank) != 0 {
            refresh_bank_player(c, player, handle)?
        } else {
            refresh_stream_player(c, player, handle)?
        };
        with_player(c, player, |p| {
            p.elapsed = position.elapsed_ms;
            p.remaining = position.remaining_ms;
            p.status = position.status;
            p.dirty = 0;
        });
    }
    // `SND_Unlock` may leave `v0` alone; the game has the players' upper address half in it.
    c.g[V0][0] = u64::from(PATH_PLAYERS & 0xffff_0000);
    guest_call::call_words(c, SND_UNLOCK, &[])
}

/// A player of a bank's sound `patch`, which it plays as its first request.
fn refresh_bank_player(c: &mut Cpu, player: u32, bank: u32) -> R<PlayPosition> {
    let patch = read_player(c, player, |p| p.patch);
    if (patch as i32) < 0 {
        return Ok(PlayPosition::UNKNOWN);
    }
    let first = request(c, player, 0);
    if (read_request(c, first, |r| r.handle) as i32) < 0 {
        return Ok(PlayPosition::UNKNOWN);
    }
    let sound = get_sound_info_value(c, bank, patch)?;
    let mut position = PlayPosition {
        status: sound.code as u32,
        ..PlayPosition::UNKNOWN
    };
    if sound.code >= 0 {
        let first = request(c, player, 0);
        let voice = sx(read_request(c, first, |r| r.handle));
        let ticks = guest_call::call_words(c, SND_TIME_REMAINING, &[voice])?;
        if (ticks as i64) < 0 {
            let first = request(c, player, 0);
            with_request(c, first, |r| r.handle = NO_HANDLE);
            return Ok(position);
        }
        position.remaining_ms = (ticks as u32).wrapping_mul(MS_PER_TICK);
        let seconds = float_from_u32(sound.sample_count).div(FpuF32::from_i32(sound.rate.into()));
        let length_ms = (seconds * FpuF32(MS_PER_SECOND)).to_i32() as u32;
        position.elapsed_ms = length_ms.wrapping_sub(position.remaining_ms);
    }
    let first = request(c, player, 0);
    let length = with_request(c, first, |r| {
        r.position = position.remaining_ms;
        r.length
    });
    with_player(c, player, |p| p.buffered = length);
    let voice = read_request(c, first, |r| r.handle);
    let volume = ssx3_game_sys::snd::call_get_volume(c, voice)?;
    with_player(c, player, |p| p.volume = volume);
    let first = request(c, player, 0);
    let voice = read_request(c, first, |r| r.handle);
    with_player(c, player, |p| p.current = voice);
    Ok(position)
}

/// A player of a stream: its position is that of the last request that is playing.
fn refresh_stream_player(c: &mut Cpu, player: u32, stream: u32) -> R<PlayPosition> {
    let stream = get_status_value(c, stream)?;
    let mut position = PlayPosition {
        status: stream.code,
        ..PlayPosition::UNKNOWN
    };
    with_player(c, player, |p| p.buffered = 0);
    if stream.state as i32 >= request_count(c, player) {
        with_player(c, player, |p| p.busy = 0);
    }
    let mut idx = 0;
    let mut more = request_count(c, player) > 0;
    while more {
        refresh_stream_request(c, player, idx, &mut position)?;
        idx += 1;
        more = (idx as i32) < request_count(c, player);
        if more && event_due(c) {
            deliver_event_here(c, 0x002a_f160);
        }
    }
    let handle = read_player(c, player, |p| p.handle);
    let volume = ssx3_game_sys::sndstrm::call_adapt_get_volume(c, handle)?;
    with_player(c, player, |p| p.volume = volume);
    Ok(position)
}

fn request_count(c: &mut Cpu, player: u32) -> i32 {
    read_player(c, player, |p| p.request_count as i32)
}

fn refresh_stream_request(
    c: &mut Cpu,
    player: u32,
    idx: u32,
    position: &mut PlayPosition,
) -> R<()> {
    let entry = request(c, player, idx);
    let handle = with_request(c, entry, |r| {
        r.position = 0;
        r.handle
    });
    if (handle as i32) < 0 {
        return Ok(());
    }
    let status = get_request_status_value(c, handle)?;
    let entry = request(c, player, idx);
    let length = read_request(c, entry, |r| r.length);
    let left_ms = match status.state {
        STATE_QUEUED => {
            with_player(c, player, |p| p.busy = 0);
            length
        }
        STATE_INACTIVE | STATE_PLAYING => {
            // A request that has not started has no times yet.
            (position.elapsed_ms, position.remaining_ms) =
                if status.position_ms == 0 && status.remaining_ms == 0 {
                    (0, length)
                } else {
                    (status.position_ms, status.remaining_ms)
                };
            if (status.outstanding_ms as i32) < status.remaining_ms as i32 {
                with_player(c, player, |p| p.busy = 0);
            }
            position.remaining_ms
        }
        _ => {
            with_request(c, entry, |r| r.handle = NO_HANDLE);
            return Ok(());
        }
    };
    let handle = with_request(c, entry, |r| {
        r.position = left_ms;
        r.handle
    });
    with_player(c, player, |p| {
        p.pos_total = p.pos_total.wrapping_add(left_ms);
        p.buffered = p.buffered.wrapping_add(status.outstanding_ms);
        p.current = handle;
    });
    Ok(())
}

/// The compiler's unsigned conversion: a word with the top bit set is halved, rounding to odd,
/// and the float doubled.
fn float_from_u32(v: u32) -> FpuF32 {
    if (v as i32) < 0 {
        let half = FpuF32::from_i32((v >> 1 | v & 1) as i32);
        half + half
    } else {
        FpuF32::from_i32(v as i32)
    }
}

// --- Register adapters (the override table). ---------------------------------------------------

fn a_ini_parser_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, flags) = (arg(c, 0), arg(c, 1));
    if let Ok(v) = ini_parser_dtor(c, this, flags) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        abi::ret(c);
    }
}

fn a_ini_parser_at_section_end(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    if let Ok(v) = ini_parser_at_section_end(c, this) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        abi::ret(c);
    }
}

fn a_bank_monitor_reset_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, index) = (arg(c, 0), arg(c, 1));
    if bank_monitor_reset_instance(c, this, index).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_bank_monitor_stop_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    if let Ok(v) = bank_monitor_stop_all(c, this) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        abi::ret(c);
    }
}

fn a_bank_monitor_stop_by_callback(c: &mut Cpu) {
    adapt(c, e_bank_monitor_stop_by_callback)
}

fn e_bank_monitor_stop_by_callback(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    let key = a.d(1);
    bank_monitor_stop_by_callback(c, this, key)?;
    Ok(Out::VOID)
}

fn a_bank_monitor_stop_by_owner(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, owner) = (arg(c, 0), arg(c, 1));
    if bank_monitor_stop_by_owner(c, this, owner).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_bank_monitor_stop_by_bank(c: &mut Cpu) {
    adapt(c, e_bank_monitor_stop_by_bank)
}

fn e_bank_monitor_stop_by_bank(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    let id = a.w(1);
    let fade = a.f(0);
    bank_monitor_stop_by_bank(c, this, id, fade)?;
    Ok(Out::VOID)
}

fn a_bank_monitor_timer_init(c: &mut Cpu) {
    adapt(c, e_bank_monitor_timer_init)
}

fn e_bank_monitor_timer_init(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::word(bank_monitor_timer_init(c, this)))
}

fn a_bank_monitor_timer_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, flags) = (arg(c, 0), arg(c, 1));
    if bank_monitor_timer_dtor(c, this, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_bank_monitor_timer_is_free(c: &mut Cpu) {
    adapt(c, e_bank_monitor_timer_is_free)
}

fn e_bank_monitor_timer_is_free(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::word(bank_monitor_timer_is_free(c, this)))
}

fn a_bank_monitor_timer_set_period(c: &mut Cpu) {
    let (this, period) = (arg(c, 0), arg(c, 1));
    bank_monitor_timer_set_period(c, this, period);
    abi::ret(c);
}

fn a_bank_monitor_timer_enable(c: &mut Cpu) {
    adapt(c, e_bank_monitor_timer_enable)
}

fn e_bank_monitor_timer_enable(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::word(bank_monitor_timer_enable(c, this)))
}

fn a_bank_monitor_timer_disable(c: &mut Cpu) {
    adapt(c, e_bank_monitor_timer_disable)
}

fn e_bank_monitor_timer_disable(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    bank_monitor_timer_disable(c, this);
    Ok(Out::VOID)
}

fn a_bank_monitor_tick(c: &mut Cpu) {
    adapt(c, e_bank_monitor_tick)
}

fn e_bank_monitor_tick(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::word(bank_monitor_tick(c, this)))
}

fn a_audio_rand(c: &mut Cpu) {
    adapt(c, e_audio_rand)
}

fn e_audio_rand(c: &mut Cpu, _: &Args) -> Done {
    audio_rand(c)?;
    Ok(Out::VOID)
}

fn a_path_get_track_data(c: &mut Cpu) {
    adapt(c, e_path_get_track_data)
}

fn e_path_get_track_data(c: &mut Cpu, a: &Args) -> Done {
    let slot = a.w(0);
    Ok(Out::word(path_get_track_data(c, slot)))
}

fn a_path_plat_shutdown(c: &mut Cpu) {
    adapt(c, e_path_plat_shutdown)
}

fn e_path_plat_shutdown(c: &mut Cpu, _: &Args) -> Done {
    path_plat_shutdown(c)?;
    Ok(Out::VOID)
}

fn a_path_plat_track_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    if let Ok(v) = path_plat_track_init(c, this) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        abi::ret(c);
    }
}

fn a_path_plat_remove_track_slot(c: &mut Cpu) {
    adapt(c, e_path_plat_remove_track_slot)
}

fn e_path_plat_remove_track_slot(c: &mut Cpu, a: &Args) -> Done {
    let player = a.w(0);
    path_plat_remove_track_slot(c, player);
    Ok(Out::VOID)
}

fn a_path_plat_find_free_track_slot(c: &mut Cpu) {
    adapt(c, e_path_plat_find_free_track_slot)
}

fn e_path_plat_find_free_track_slot(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(path_plat_find_free_track_slot(c)))
}

fn a_path_plat_bank_slot_init(c: &mut Cpu) {
    adapt(c, e_path_plat_bank_slot_init)
}

fn e_path_plat_bank_slot_init(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    path_plat_bank_slot_init(c, this)?;
    Ok(Out::VOID)
}

fn a_path_plat_find_bank_slot(c: &mut Cpu) {
    adapt(c, e_path_plat_find_bank_slot)
}

fn e_path_plat_find_bank_slot(c: &mut Cpu, a: &Args) -> Done {
    let bank = a.w(0) as i32;
    let id = a.w(1) as i32;
    Ok(Out::word(path_plat_find_bank_slot(c, bank, id)))
}

fn a_path_plat_add_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let slot = arg(c, 0);
    let bank_index = arg(c, 2);
    let handle = arg(c, 3);
    if let Ok(v) = path_plat_add_bank(c, slot, bank_index, handle) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        abi::ret(c);
    }
}

fn a_path_plat_remove_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (slot, bank_index) = (arg(c, 0), arg(c, 1));
    if let Ok(v) = path_plat_remove_bank(c, slot, bank_index) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        abi::ret(c);
    }
}

fn a_path_plat_remove_oldest_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let slot = arg(c, 0);
    if let Ok(v) = path_plat_remove_oldest_bank(c, slot) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        abi::ret(c);
    }
}

fn a_path_plat_calc_track_mem_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let n = arg(c, 0);
    let max_chunks = arg(c, 1) as i32;
    if let Ok(v) = path_plat_calc_track_mem_size(c, n, max_chunks) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        abi::ret(c);
    }
}

fn a_path_plat_set_track_file(c: &mut Cpu) {
    adapt(c, e_path_plat_set_track_file)
}

fn e_path_plat_set_track_file(c: &mut Cpu, a: &Args) -> Done {
    let idx = a.w(0);
    let data = a.w(1);
    let size = a.w(2);
    Ok(Out::word(path_plat_set_track_file(c, idx, data, size)))
}

fn a_path_plat_clear_prebuffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (idx, hold) = (arg(c, 0), arg(c, 1));
    if path_plat_clear_prebuffer(c, idx, hold).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_path_plat_mark_track_dirty(c: &mut Cpu) {
    adapt(c, e_path_plat_mark_track_dirty)
}

fn e_path_plat_mark_track_dirty(c: &mut Cpu, a: &Args) -> Done {
    let idx = a.w(0);
    Ok(Out::word(path_plat_mark_track_dirty(c, idx)))
}

fn a_path_plat_refresh_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let reset = arg(c, 0);
    if let Ok(v) = path_plat_refresh_status(c, reset) {
        c.g[RA][0] = ra;
        c.g[V0][0] = v;
        abi::ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
/// BankMonitor_StopAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_stop_all(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad3c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_stop_all)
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
        let this = x0;
        if let Ok(v) = bank_monitor_stop_all(c, this) {
            c.g[RA][0] = ra;
            set_ret(c, v);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_TimerInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_timer_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad848;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_timer_init)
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
        let this = x0;
        let v = bank_monitor_timer_init(c, this);
        set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatRemoveTrackSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_remove_track_slot(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae188;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_remove_track_slot)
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
        let player = x0;
        path_plat_remove_track_slot(c, player);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatFindBankSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_find_bank_slot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae230;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_find_bank_slot)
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
        let bank = x0 as i32;
        let id = x1 as i32;
        let v = path_plat_find_bank_slot(c, bank, id);
        set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatCalcTrackMemSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_calc_track_mem_size(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae478;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_calc_track_mem_size)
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
        let n = x0;
        let max_chunks = x1 as i32;
        if let Ok(v) = path_plat_calc_track_mem_size(c, n, max_chunks) {
            c.g[RA][0] = ra;
            set_ret(c, v);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// IniParser_AtSectionEnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ini_parser_at_section_end(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a7f90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ini_parser_at_section_end)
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
        let this = x0;
        if let Ok(v) = ini_parser_at_section_end(c, this) {
            c.g[RA][0] = ra;
            set_ret(c, v);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_ResetInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_reset_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad398;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_reset_instance)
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
        let (this, index) = (x0, x1);
        if bank_monitor_reset_instance(c, this, index).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_TimerDtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_timer_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad860;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_timer_dtor)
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
        let (this, flags) = (x0, x1);
        if bank_monitor_timer_dtor(c, this, flags).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_TimerIsFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_timer_is_free(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad930;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_timer_is_free)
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
        let this = x0;
        let v = bank_monitor_timer_is_free(c, this);
        set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_TimerSetPeriod called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_timer_set_period(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad970;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_timer_set_period)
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
        let (this, period) = (x0, x1);
        bank_monitor_timer_set_period(c, this, period);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_TimerEnable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_timer_enable(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad980;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_timer_enable)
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
        let this = x0;
        let v = bank_monitor_timer_enable(c, this);
        set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_TimerDisable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_timer_disable(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad990;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_timer_disable)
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
        let this = x0;
        bank_monitor_timer_disable(c, this);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatShutdown called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_shutdown(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae100;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_shutdown)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if path_plat_shutdown(c).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatRemoveBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_remove_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae328;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_remove_bank)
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
        let (slot, bank_index) = (x0, x1);
        if let Ok(v) = path_plat_remove_bank(c, slot, bank_index) {
            c.g[RA][0] = ra;
            set_ret(c, v);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatClearPrebuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_clear_prebuffer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae9f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_clear_prebuffer)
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
        let (idx, hold) = (x0, x1);
        if path_plat_clear_prebuffer(c, idx, hold).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatMarkTrackDirty called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_mark_track_dirty(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aec28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_mark_track_dirty)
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
        let idx = x0;
        let v = path_plat_mark_track_dirty(c, idx);
        set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatRefreshStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_refresh_status(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aefa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_refresh_status)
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
        let reset = x0;
        if let Ok(v) = path_plat_refresh_status(c, reset) {
            c.g[RA][0] = ra;
            c.g[V0][0] = v;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_StopByBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_stop_by_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad650;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_stop_by_bank)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = x0;
        let id = x1;
        let fade = ssx3_game_base::ps2f::FpuF32(f0);
        if bank_monitor_stop_by_bank(c, this, id, fade).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Audio_Rand called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_rand(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002adf60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_rand)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if audio_rand(c).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatTrackInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_track_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae138;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_track_init)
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
        let this = x0;
        if let Ok(v) = path_plat_track_init(c, this) {
            c.g[RA][0] = ra;
            set_ret(c, v);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatFindFreeTrackSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_find_free_track_slot(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae1b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_find_free_track_slot)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = path_plat_find_free_track_slot(c);
        set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatBankSlotInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_bank_slot_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae1f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_bank_slot_init)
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
        let this = x0;
        if path_plat_bank_slot_init(c, this).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatAddBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_add_bank(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae298;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_add_bank)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, x2, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, x2 as u64, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let slot = x0;
        let bank_index = x2;
        let handle = x3;
        if let Ok(v) = path_plat_add_bank(c, slot, bank_index, handle) {
            c.g[RA][0] = ra;
            set_ret(c, v);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatRemoveOldestBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_remove_oldest_bank(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ae3a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_remove_oldest_bank)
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
        let slot = x0;
        if let Ok(v) = path_plat_remove_oldest_bank(c, slot) {
            c.g[RA][0] = ra;
            set_ret(c, v);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_7890, a_ini_parser_dtor, "IniParser_dtor"),
    (
        0x002a_7f90,
        a_ini_parser_at_section_end,
        "IniParser_AtSectionEnd",
    ),
    (
        0x002a_d398,
        a_bank_monitor_reset_instance,
        "BankMonitor_ResetInstance",
    ),
    (0x002a_d3c0, a_bank_monitor_stop_all, "BankMonitor_StopAll"),
    (
        0x002a_d410,
        a_bank_monitor_stop_by_callback,
        "BankMonitor_StopByCallback",
    ),
    (
        0x002a_d4d8,
        a_bank_monitor_stop_by_owner,
        "BankMonitor_StopByOwner",
    ),
    (
        0x002a_d650,
        a_bank_monitor_stop_by_bank,
        "BankMonitor_StopByBank",
    ),
    (
        0x002a_d848,
        a_bank_monitor_timer_init,
        "BankMonitor_TimerInit",
    ),
    (
        0x002a_d860,
        a_bank_monitor_timer_dtor,
        "BankMonitor_TimerDtor",
    ),
    (
        0x002a_d930,
        a_bank_monitor_timer_is_free,
        "BankMonitor_TimerIsFree",
    ),
    (
        0x002a_d970,
        a_bank_monitor_timer_set_period,
        "BankMonitor_TimerSetPeriod",
    ),
    (
        0x002a_d980,
        a_bank_monitor_timer_enable,
        "BankMonitor_TimerEnable",
    ),
    (
        0x002a_d990,
        a_bank_monitor_timer_disable,
        "BankMonitor_TimerDisable",
    ),
    (0x002a_dc10, a_bank_monitor_tick, "BankMonitor_Tick"),
    (0x002a_df60, a_audio_rand, "Audio_Rand"),
    (0x002a_dfb0, a_path_get_track_data, "PATH_GetTrackData"),
    (0x002a_e100, a_path_plat_shutdown, "PATH_PlatShutdown"),
    (0x002a_e138, a_path_plat_track_init, "PATH_PlatTrackInit"),
    (
        0x002a_e188,
        a_path_plat_remove_track_slot,
        "PATH_PlatRemoveTrackSlot",
    ),
    (
        0x002a_e1b8,
        a_path_plat_find_free_track_slot,
        "PATH_PlatFindFreeTrackSlot",
    ),
    (
        0x002a_e1f0,
        a_path_plat_bank_slot_init,
        "PATH_PlatBankSlotInit",
    ),
    (
        0x002a_e230,
        a_path_plat_find_bank_slot,
        "PATH_PlatFindBankSlot",
    ),
    (0x002a_e298, a_path_plat_add_bank, "PATH_PlatAddBank"),
    (0x002a_e328, a_path_plat_remove_bank, "PATH_PlatRemoveBank"),
    (
        0x002a_e3a8,
        a_path_plat_remove_oldest_bank,
        "PATH_PlatRemoveOldestBank",
    ),
    (
        0x002a_e478,
        a_path_plat_calc_track_mem_size,
        "PATH_PlatCalcTrackMemSize",
    ),
    (
        0x002a_e768,
        a_path_plat_set_track_file,
        "PATH_PlatSetTrackFile",
    ),
    (
        0x002a_e9f8,
        a_path_plat_clear_prebuffer,
        "PATH_PlatClearPrebuffer",
    ),
    (
        0x002a_ec28,
        a_path_plat_mark_track_dirty,
        "PATH_PlatMarkTrackDirty",
    ),
    (
        0x002a_efa8,
        a_path_plat_refresh_status,
        "PATH_PlatRefreshStatus",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::driver_fakes::{self, OBJECT, OTHER, Row, Script};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, V0};
    use ssx3_ee_rt::cpu::sx;

    /// The gate word of the fakes and its magic (assignments.json: bankmonitor).
    const GATE: u32 = DATA + 0x2190;
    const MAGIC: u32 = 0x5e20_000a;
    /// Where the result wrappers store `v0` (8 bytes).
    const RES: u32 = DATA + 0x10000;

    // Script words read by the fakes.
    const S_DELETE_ANS: u32 = DATA + 0x10040;
    const S_RAND_ANS: u32 = DATA + 0x10044;
    const S_OVERHEAD_ANS: u32 = DATA + 0x10048;
    const S_REMOVE_BANK_ANS: u32 = DATA + 0x1004c;
    const CNT_FIND: u32 = DATA + 0x10080;
    const FIND_ANS: u32 = DATA + 0x10100;

    // --- Fixture helpers. -------------------------------------------------------------------

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn set_args(c: &mut Cpu, args: &[u32]) {
        for i in 0..8 {
            c.g[4 + i][0] = 0;
        }
        for (i, &v) in args.iter().enumerate() {
            c.g[4 + i][0] = sx(v);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fakes: deterministic answers; the generated bodies run when the gate is off. ----

    macro_rules! gated {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        fall_back($c);
                        return;
                    }
                    let v = { $body };
                    answer($c, v);
                }
            )*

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

    gated! {
        fake_skip_whitespace s08 OVERRIDE_002A78F8 f_002a78f8__generated |_c| 0;
        fake_instance_reset s08 OVERRIDE_002ABB38 f_002abb38__generated |_c| 0;
        fake_instance_poll_free s08 OVERRIDE_002ABB80 f_002abb80__generated |c| {
            let a0 = c.g[A0][0] as u32;
            (c.bus.read32(a0) == 0) as u32
        };
        fake_instance_fade s08 OVERRIDE_002ACB80 f_002acb80__generated |_c| 0;
        fake_reset_instance s08 OVERRIDE_002AD398 f_002ad398__generated |_c| 0;
        fake_find_bank s08 OVERRIDE_002AE230 f_002ae230__generated |c| {
            let n = c.bus.read32(CNT_FIND);
            c.bus.write32(CNT_FIND, n.wrapping_add(1));
            c.bus.read32(FIND_ANS + 4 * (n % 32))
        };
        fake_remove_bank s08 OVERRIDE_002AE328 f_002ae328__generated |c| {
            c.bus.read32(S_REMOVE_BANK_ANS)
        };
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |_c| 0;
        fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.bus.read32(S_DELETE_ANS)
        };
        fake_bx_rand s10 OVERRIDE_003177F0 f_003177f0__generated |c| {
            c.bus.read32(S_RAND_ANS)
        };
        fake_remove_100hz s13 OVERRIDE_003B5948 f_003b5948__generated |_c| 0;
        fake_synctask_del s14 OVERRIDE_003E58C8 f_003e58c8__generated |_c| 0;
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u32;
            let n = c.g[A2][0] as u32;
            for i in 0..n {
                c.bus.write8(dst.wrapping_add(i), val as u8);
            }
            dst
        };
        fake_snd_bank_remove s13 OVERRIDE_003B6300 f_003b6300__generated |_c| 0;
        fake_overhead s13 OVERRIDE_003B7B00 f_003b7b00__generated |c| {
            c.bus.read32(S_OVERHEAD_ANS)
        };
        fake_modify_hold s13 OVERRIDE_003B7D80 f_003b7d80__generated |_c| 0;
    }

    // --- Result wrappers. -------------------------------------------------------------------

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    macro_rules! pair_v0 {
        ($new:ident, $newf:expr) => {
            fn $new(c: &mut Cpu) {
                store_v0(c, $newf);
            }
        };
    }

    pair_v0!(new_ini_parser_dtor, a_ini_parser_dtor);
    pair_v0!(new_ini_parser_at_section_end, a_ini_parser_at_section_end);
    pair_v0!(
        new_bank_monitor_reset_instance,
        a_bank_monitor_reset_instance
    );
    pair_v0!(new_bank_monitor_stop_all, a_bank_monitor_stop_all);
    pair_v0!(new_bank_monitor_timer_init, a_bank_monitor_timer_init);
    pair_v0!(new_bank_monitor_timer_is_free, a_bank_monitor_timer_is_free);
    pair_v0!(new_bank_monitor_timer_enable, a_bank_monitor_timer_enable);
    pair_v0!(new_bank_monitor_tick, a_bank_monitor_tick);
    pair_v0!(new_audio_rand, a_audio_rand);
    pair_v0!(new_path_get_track_data, a_path_get_track_data);
    pair_v0!(new_path_plat_track_init, a_path_plat_track_init);
    pair_v0!(
        new_path_plat_find_free_track_slot,
        a_path_plat_find_free_track_slot
    );
    pair_v0!(new_path_plat_bank_slot_init, a_path_plat_bank_slot_init);
    pair_v0!(new_path_plat_find_bank_slot, a_path_plat_find_bank_slot);
    pair_v0!(new_path_plat_add_bank, a_path_plat_add_bank);
    pair_v0!(new_path_plat_remove_bank, a_path_plat_remove_bank);
    pair_v0!(
        new_path_plat_remove_oldest_bank,
        a_path_plat_remove_oldest_bank
    );
    pair_v0!(
        new_path_plat_calc_track_mem_size,
        a_path_plat_calc_track_mem_size
    );
    pair_v0!(new_path_plat_set_track_file, a_path_plat_set_track_file);
    pair_v0!(new_path_plat_mark_track_dirty, a_path_plat_mark_track_dirty);

    /// Boundary run: a scrambled machine at `entry`, the fakes armed, the stack window zeroed and
    /// the result area cleared, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RES, 0);
                for off in (0..0x400).step_by(4) {
                    c.bus.write32(crate::difftest::SP - 0x400 + off, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FileParser. -------------------------------------------------------------------------

    /// Branches: vector null/non-null (first free call or not) and flags bit 0 clear/set (delete
    /// call or not); result stored from v0.
    #[test]
    fn ini_parser_dtor_boundary() {
        run(new_ini_parser_dtor, 0x002a_7890, 80, &|c, r, seed| {
            let this = DATA + 0x20000;
            let base = DATA + 0x21000;
            fill(c, r, this, 4);
            let vec = if seed % 2 == 0 { 0 } else { base };
            put32(c, this + FP_BASE_PTR, vec);
            let flags = match seed % 6 {
                0 => 0,
                1 => 2,
                2 => 1,
                3 => 3,
                4 => 0xffff_fffe,
                _ => r.next_u32(),
            };
            put32(c, S_DELETE_ANS, r.next_u32());
            set_args(c, &[this, flags]);
        });
    }

    /// Branches: at/after file end (no whitespace call), inside the file with NUL, `[`, another
    /// byte, and outside `[`/NUL; result stored from v0.
    #[test]
    fn ini_parser_at_section_end_boundary() {
        run(
            new_ini_parser_at_section_end,
            0x002a_7f90,
            100,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let base = DATA + 0x21000;
                let (off, size, ch): (u32, u32, u8) = match seed % 10 {
                    0 => (0, 0, 0u8),
                    1 => (5, 0, b'A'),
                    2 => (5, 10, 0),
                    3 => (5, 10, b'['),
                    4 => (5, 10, b'B'),
                    5 => (0, 1, b'['),
                    6 => (3, 3, b'['),
                    7 => (2, 5, 0xff),
                    8 => (0, 0xffff_ffff, b'['),
                    _ => (4, 1, b'0'),
                };
                fill(c, r, base, 16);
                put8(c, base + off, ch);
                put32(c, this + FP_FILE_SIZE, size);
                put32(c, this + FP_BASE_PTR, base);
                put32(c, this + FP_PTR, base + off);
                set_args(c, &[this]);
            },
        );
    }

    // --- BankMonitor_ResetInstance / StopAll. ------------------------------------------------

    /// Incarnation, index: 0, 1, 63 and random indices; call recorded with the computed instance.
    #[test]
    fn bank_monitor_reset_instance_boundary() {
        run(
            new_bank_monitor_reset_instance,
            0x002a_d398,
            60,
            &|c, r, seed| {
                let self_ = DATA + 0x20000;
                let base = DATA + 0x21000 + (r.next_u32() & 0xffc);
                put32(c, self_ + BM_INSTANCES, base);
                let index = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 63,
                    _ => r.next_u32(),
                };
                set_args(c, &[self_, index]);
            },
        );
    }

    /// No branch: all 64 indices reset lowest first; result 0.
    #[test]
    fn bank_monitor_stop_all_boundary() {
        run(
            new_bank_monitor_stop_all,
            0x002a_d3c0,
            12,
            &|c, r, _seed| {
                let self_ = DATA + 0x20000;
                put32(
                    c,
                    self_ + BM_INSTANCES,
                    DATA + 0x21000 + (r.next_u32() & 0xffc),
                );
                set_args(c, &[self_]);
            },
        );
    }

    // --- BankMonitor_StopByCallback. ---------------------------------------------------------

    /// Branches: callback index mismatch, match with full word equal, match with low-16 equal only
    /// (not when the key index is -1), word low-16 mismatch, and key index -1 (full-word compare
    /// only). The callback's 8 bytes are the member pointer (delta, index, function word).
    #[test]
    fn bank_monitor_stop_by_callback_boundary() {
        run(
            a_bank_monitor_stop_by_callback,
            0x002a_d410,
            80,
            &|c, r, seed| {
                let self_ = DATA + 0x20000;
                let instances = DATA + 0x30000;
                put32(c, self_ + BM_INSTANCES, instances);
                let key_index: i32 = match seed % 6 {
                    0 => -1,
                    1 => 0,
                    2 => r.next_u32() as i16 as i32,
                    3 => -1,
                    4 => 5,
                    _ => r.next_u32() as i16 as i32,
                };
                let key_fn32 = r.next_u32();
                let delta = r.next_u32() as u16;
                let key = (delta as u64)
                    | (((key_index as i16 as u16) as u64) << 16)
                    | ((key_fn32 as u64) << 32);
                for i in 0..64u32 {
                    let inst = instances + i * BMI_SIZE;
                    put32(c, inst + BMI_CALLBACK, r.next_u32());
                    put32(c, inst + BMI_CALLBACK + 4, r.next_u32());
                    let (idx_word, fn32): (u32, u32) = match i % 6 {
                        0 => (
                            (key_index as i16).wrapping_add(1) as i16 as u16 as u32,
                            r.next_u32(),
                        ),
                        1 => ((key_index as i16) as u16 as u32, key_fn32),
                        2 => (
                            (key_index as i16) as u16 as u32,
                            (key_fn32 & 0xffff) | (((key_fn32 >> 16) ^ 1) << 16),
                        ),
                        3 => ((key_index as i16) as u16 as u32, key_fn32 ^ 1),
                        4 => ((key_index as i16) as u16 as u32, key_fn32),
                        _ => ((key_index as i16) as u16 as u32, key_fn32 ^ 0x0001_0000),
                    };
                    put16(c, inst + BMI_CALLBACK + 2, idx_word as u16);
                    put32(c, inst + BMI_CALLBACK + 4, fn32);
                }
                set_args(c, &[self_]);
                c.g[A1][0] = key;
            },
        );
    }

    // --- BankMonitor_StopByOwner. -------------------------------------------------------------

    /// Branches: no instance with the owner, several instances with the owner, null owner word.
    #[test]
    fn bank_monitor_stop_by_owner_boundary() {
        run(
            a_bank_monitor_stop_by_owner,
            0x002a_d4d8,
            48,
            &|c, r, seed| {
                let self_ = DATA + 0x20000;
                let instances = DATA + 0x30000;
                put32(c, self_ + BM_INSTANCES, instances);
                let none = seed % 8 == 0;
                let owner = if none {
                    0xdead_beefu32
                } else {
                    DATA + 0x4000 + ((seed % 4) * 4) as u32
                };
                for i in 0..64u32 {
                    let inst = instances + i * BMI_SIZE;
                    let v = if none {
                        owner ^ (i + 1)
                    } else if i % 7 == seed % 7 {
                        owner
                    } else {
                        r.next_u32()
                    };
                    put32(c, inst + BMI_OWNER, v);
                }
                set_args(c, &[self_, owner]);
            },
        );
    }

    // --- BankMonitor_StopByBank. --------------------------------------------------------------

    /// Branches: free instance skipped by PollFree, monitor type 1/2/3, bank id match/mismatch,
    /// FadeTime zero (reset) or nonzero (fade with `-1, 1`), including -0.0 and edge floats.
    #[test]
    fn bank_monitor_stop_by_bank_boundary() {
        run(
            a_bank_monitor_stop_by_bank,
            0x002a_d650,
            80,
            &|c, r, seed| {
                let self_ = DATA + 0x20000;
                let instances = DATA + 0x30000;
                put32(c, self_ + BM_INSTANCES, instances);
                let id = (seed % 5) as u32;
                for i in 0..64u32 {
                    let inst = instances + i * BMI_SIZE;
                    let kind = match i % 8 {
                        0 => 0,
                        1 => 1,
                        2 => 1,
                        3 => 2,
                        4 => 1,
                        5 => 3,
                        6 => 1,
                        _ => 0,
                    };
                    put32(c, inst + BMI_MONITOR_TYPE, kind);
                    let bank = if i % 8 == 2 { id.wrapping_add(1) } else { id };
                    put32(c, inst + BMI_BANK_ID, bank);
                }
                let fade_bits = match seed % 8 {
                    0 => 0u32,
                    1 => 0x8000_0000,
                    2 => 0.5f32.to_bits(),
                    3 => r.edge_f32(),
                    4 => 0x3f80_0000,
                    5 => 0x0000_0001,
                    6 => 1.0f32.to_bits(),
                    _ => r.edge_f32(),
                };
                c.f[12] = fade_bits;
                set_args(c, &[self_, id]);
            },
        );
    }

    // --- cMonitorInstance. -------------------------------------------------------------------

    /// No branch: `mEnabled = 0`, `mCountReset = -1`; returns `this`.
    #[test]
    fn bank_monitor_timer_init_boundary() {
        run(
            new_bank_monitor_timer_init,
            0x002a_d848,
            32,
            &|c, r, seed| {
                let this = DATA + 0x20000 + (seed % 16) as u32 * 8;
                fill(c, r, this, 2);
                set_args(c, &[this]);
            },
        );
    }

    /// Branches: flags low bit clear (no call) or set (delete call); other bits ignored.
    #[test]
    fn bank_monitor_timer_dtor_boundary() {
        run(a_bank_monitor_timer_dtor, 0x002a_d860, 48, &|c, r, seed| {
            let this = DATA + 0x20000;
            let flags = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            set_args(c, &[this, flags]);
        });
    }

    /// Branches: `mCountReset` -1 (free) or other values.
    #[test]
    fn bank_monitor_timer_is_free_boundary() {
        run(
            new_bank_monitor_timer_is_free,
            0x002a_d930,
            48,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let v = match seed % 8 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    2 => 1,
                    3 => 0x7fff_ffff,
                    4 => 0xffff_fffe,
                    5 => 0xffff_0000,
                    _ => r.next_u32(),
                };
                put32(c, this + MI_COUNT_RESET, v);
                set_args(c, &[this]);
            },
        );
    }

    /// Stores period at +8 then +4; varied signed/unsigned period words.
    #[test]
    fn bank_monitor_timer_set_period_boundary() {
        run(
            a_bank_monitor_timer_set_period,
            0x002a_d970,
            32,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let period = match seed % 5 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 100,
                    _ => r.next_u32(),
                };
                put32(c, this + MI_COUNTDOWN, r.next_u32());
                put32(c, this + MI_COUNT_RESET, r.next_u32());
                set_args(c, &[this, period]);
            },
        );
    }

    /// Enables: `mEnabled = 1`, returns 1.
    #[test]
    fn bank_monitor_timer_enable_boundary() {
        run(
            new_bank_monitor_timer_enable,
            0x002a_d980,
            24,
            &|c, r, _seed| {
                let this = DATA + 0x20000;
                put32(c, this, r.next_u32());
                set_args(c, &[this]);
            },
        );
    }

    /// Disables: `mEnabled = 0`.
    #[test]
    fn bank_monitor_timer_disable_boundary() {
        run(
            a_bank_monitor_timer_disable,
            0x002a_d990,
            24,
            &|c, r, _seed| {
                let this = DATA + 0x20000;
                put32(c, this, r.next_u32());
                set_args(c, &[this]);
            },
        );
    }

    /// Branches: paused nonzero (no counter change) or zero (counter incremented, wrapping).
    #[test]
    fn bank_monitor_tick_boundary() {
        run(new_bank_monitor_tick, 0x002a_dc10, 64, &|c, r, seed| {
            let this = DATA + 0x20000;
            let paused = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                _ => r.next_u32() | 1,
            };
            let counter = match seed % 4 {
                0 => 0xffff_ffff,
                1 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            put32(c, this + MON_PAUSED, paused);
            put32(c, this + MON_COUNTER, counter);
            set_args(c, &[this]);
        });
    }

    // --- Audio_Rand. -------------------------------------------------------------------------

    /// Forwards to `BXrand` with no arguments and returns its result.
    #[test]
    fn audio_rand_boundary() {
        run(new_audio_rand, 0x002a_df60, 48, &|c, r, _seed| {
            put32(c, S_RAND_ANS, r.next_u32());
            set_args(c, &[]);
        });
    }

    // --- PATH_GetTrackData. ------------------------------------------------------------------

    /// Reads `pathxSND_players[slot]` for slots in and beyond the table; result stored from v0.
    #[test]
    fn path_get_track_data_boundary() {
        run(new_path_get_track_data, 0x002a_dfb0, 48, &|c, r, seed| {
            fill(c, r, PATH_PLAYERS, 0x100);
            let slot = match seed % 4 {
                0 => 0,
                1 => 23,
                2 => 24,
                _ => r.next_u32() % 256,
            };
            set_args(c, &[slot]);
        });
    }

    // --- PATH_PlatShutdown. ------------------------------------------------------------------

    /// Branches: sync callback absent (no calls, globals unchanged) or present (remove 100 Hz
    /// client, delete sync task, clear both globals).
    #[test]
    fn path_plat_shutdown_boundary() {
        run(a_path_plat_shutdown, 0x002a_e100, 48, &|c, r, seed| {
            let present = seed % 3 != 0;
            put32(
                c,
                GAME_GP + GP_SYNC_CALLBACK,
                if present { r.next_u32() | 1 } else { 0 },
            );
            put32(c, GAME_GP + GP_TIMER_CLIENT, r.next_u32());
            set_args(c, &[]);
        });
    }

    // --- PATH_PlatTrackInit. -----------------------------------------------------------------

    /// `memset(this, 0, 0x70)` then the -1 defaults and the dirty flag; returns 1.
    #[test]
    fn path_plat_track_init_boundary() {
        run(new_path_plat_track_init, 0x002a_e138, 48, &|c, r, seed| {
            let this = DATA + 0x20000 + (seed % 8) as u32 * 0x80;
            fill(c, r, this, 0x70 / 4);
            set_args(c, &[this]);
        });
    }

    // --- PATH_PlatRemoveTrackSlot. -----------------------------------------------------------

    /// Clears every player-table entry equal to the pointer; other entries stay.
    #[test]
    fn path_plat_remove_track_slot_boundary() {
        run(
            a_path_plat_remove_track_slot,
            0x002a_e188,
            40,
            &|c, r, seed| {
                let player = DATA + 0x20800 + (seed % 4) as u32 * 0x40;
                for i in 0..24u32 {
                    let v = match (i as usize + seed as usize) % 5 {
                        0 => player,
                        1 => 0,
                        2 => r.next_u32(),
                        3 => player,
                        _ => DATA + 0x20c00 + i * 0x40,
                    };
                    put32(c, PATH_PLAYERS + 4 * i, v);
                }
                set_args(c, &[player]);
            },
        );
    }

    // --- PATH_PlatFindFreeTrackSlot. ---------------------------------------------------------

    /// Branches: all used (-1), free at 0 and 23, a later free slot, multiple free slots.
    #[test]
    fn path_plat_find_free_track_slot_boundary() {
        run(
            new_path_plat_find_free_track_slot,
            0x002a_e1b8,
            48,
            &|c, r, seed| {
                for i in 0..24u32 {
                    let v = match seed % 6 {
                        0 => 0x1000 + i,
                        1 => {
                            if i == 0 {
                                0
                            } else {
                                0x1000 + i
                            }
                        }
                        2 => {
                            if i == 23 {
                                0
                            } else {
                                0x1000 + i
                            }
                        }
                        3 => {
                            if i == 17 {
                                0
                            } else {
                                0x1000 + i
                            }
                        }
                        4 => {
                            if i == 11 || i == 19 {
                                0
                            } else {
                                0x1000 + i
                            }
                        }
                        _ => {
                            if (i as u32 + seed) % 4 == 0 {
                                0
                            } else {
                                r.next_u32() | 1
                            }
                        }
                    };
                    put32(c, PATH_PLAYERS + 4 * i, v);
                }
                set_args(c, &[]);
            },
        );
    }

    // --- PATH_PlatBankSlotInit. --------------------------------------------------------------

    /// `memset(this, 0, 0x28)` then the first three words -1; result is memset's.
    #[test]
    fn path_plat_bank_slot_init_boundary() {
        run(
            new_path_plat_bank_slot_init,
            0x002a_e1f0,
            40,
            &|c, r, seed| {
                let this = DATA + 0x20000 + (seed % 8) as u32 * 0x80;
                fill(c, r, this, 0x28 / 4);
                set_args(c, &[this]);
            },
        );
    }

    // --- PATH_PlatFindBankSlot. --------------------------------------------------------------

    /// Branches: no match (-8), free record search, `id < 0` any index, bank index match, skip
    /// free records when bank >= 0.
    #[test]
    fn path_plat_find_bank_slot_boundary() {
        run(
            new_path_plat_find_bank_slot,
            0x002a_e230,
            64,
            &|c, r, seed| {
                fill(c, r, PATH_BANKS, 240);
                for i in 0..24u32 {
                    let rec = bank_slot(i);
                    put32(c, rec + BK_PLAYER, 5);
                    put32(c, rec + BK_INDEX, 100 + i);
                }
                let scenario = seed % 8;
                let (bank, id) = match scenario {
                    0 => (0u32, 0u32),
                    1 => (0xffff_ffff, 0u32),
                    2 => (0xffff_ffff, 0u32),
                    3 => (0, 0xffff_ffff),
                    4 => (0, 7),
                    5 => (0, 4),
                    6 => (3, 0xffff_ffff),
                    _ => (0xffff_fff7, 7),
                };
                match scenario {
                    0 => {
                        for i in 0..24u32 {
                            put32(c, bank_slot(i) + BK_PLAYER, 0xffff_ffff);
                        }
                    }
                    2 => {
                        for i in 0..3u32 {
                            put32(c, bank_slot(i) + BK_PLAYER, i);
                        }
                        put32(c, bank_slot(3) + BK_PLAYER, 0xffff_ffff);
                    }
                    3 => {
                        put32(c, bank_slot(5) + BK_PLAYER, 0);
                    }
                    4 => {
                        put32(c, bank_slot(5) + BK_PLAYER, 0);
                        put32(c, bank_slot(5) + BK_INDEX, 3);
                        put32(c, bank_slot(7) + BK_PLAYER, 0);
                        put32(c, bank_slot(7) + BK_INDEX, 7);
                    }
                    5 => {
                        put32(c, bank_slot(5) + BK_PLAYER, 0);
                        put32(c, bank_slot(5) + BK_INDEX, 3);
                    }
                    6 => {
                        put32(c, bank_slot(0) + BK_PLAYER, 0xffff_ffff);
                        put32(c, bank_slot(2) + BK_PLAYER, 3);
                    }
                    7 => {
                        put32(c, bank_slot(0) + BK_PLAYER, 0xffff_ffff);
                    }
                    _ => {}
                }
                set_args(c, &[bank, id]);
            },
        );
    }

    // --- PATH_PlatAddBank. -------------------------------------------------------------------

    /// Branches: first lookup finds a record, second lookup after a negative first finds a free
    /// record, both lookups fail (-13); writes the record fields and returns the handle.
    #[test]
    fn path_plat_add_bank_boundary() {
        run(new_path_plat_add_bank, 0x002a_e298, 64, &|c, r, seed| {
            fill(c, r, PATH_BANKS, 240);
            put32(c, CNT_FIND, 0);
            for i in 0..32u32 {
                put32(c, FIND_ANS + 4 * i, 0xffff_fff8);
            }
            match seed % 4 {
                0 => put32(c, FIND_ANS, 3),
                1 => {
                    put32(c, FIND_ANS, 0xffff_fff8);
                    put32(c, FIND_ANS + 4, 5);
                }
                2 => {}
                _ => {
                    put32(c, FIND_ANS, 0xffff_ffff);
                    put32(c, FIND_ANS + 4, 0xffff_fff8);
                }
            }
            let slot = r.next_u32();
            let name = r.next_u32();
            let bank_index = r.next_u32();
            let handle = match seed % 5 {
                0 => 0,
                1 => 0xffff_fffb,
                2 => 5,
                _ => r.next_u32(),
            };
            set_args(c, &[slot, name, bank_index, handle]);
        });
    }

    // --- PATH_PlatRemoveBank. ----------------------------------------------------------------

    /// Branches: no matching record (-1), matching record with negative handle (no remove call),
    /// matching record with a handle (remove call and record cleared), returns 0.
    #[test]
    fn path_plat_remove_bank_boundary() {
        run(new_path_plat_remove_bank, 0x002a_e328, 64, &|c, r, seed| {
            fill(c, r, PATH_BANKS, 240);
            put32(c, CNT_FIND, 0);
            for i in 0..32u32 {
                put32(c, FIND_ANS + 4 * i, 0xffff_fff8);
            }
            let idx = (seed / 4 % 24) as u32;
            match seed % 4 {
                0 => put32(c, FIND_ANS, 0xffff_fff8),
                1 => put32(c, FIND_ANS, 0xffff_ffff),
                2 => {
                    put32(c, FIND_ANS, idx);
                    let h = match seed % 3 {
                        0 => 0xffff_ffff,
                        1 => 0x8000_0000,
                        _ => r.next_u32() | 0x8000_0000,
                    };
                    put32(c, bank_slot(idx) + BK_HANDLE, h);
                }
                _ => {
                    put32(c, FIND_ANS, idx);
                    let h = match seed % 3 {
                        0 => 0,
                        1 => 0x7fff_ffff,
                        _ => r.next_u32() & 0x7fff_ffff,
                    };
                    put32(c, bank_slot(idx) + BK_HANDLE, h);
                }
            }
            let slot = r.next_u32();
            let bank_index = r.next_u32();
            set_args(c, &[slot, bank_index]);
        });
    }

    // --- PATH_PlatRemoveOldestBank. ----------------------------------------------------------

    /// Branches: no banks, only negative play times, one positive bank, several banks picking the
    /// smallest, equal play times keeping the earlier index, and all 24 records found. Returns 0
    /// or the remove result.
    #[test]
    fn path_plat_remove_oldest_bank_boundary() {
        run(
            new_path_plat_remove_oldest_bank,
            0x002a_e3a8,
            96,
            &|c, r, seed| {
                let slot = r.next_u32();
                put32(c, CNT_FIND, 0);
                for i in 0..32u32 {
                    put32(c, FIND_ANS + 4 * i, 0xffff_fff8);
                }
                fill(c, r, PATH_BANKS, 240);
                put32(
                    c,
                    S_REMOVE_BANK_ANS,
                    match seed % 5 {
                        0 => 0,
                        1 => 0xffff_ffff,
                        2 => 7,
                        _ => r.next_u32(),
                    },
                );
                match seed % 6 {
                    0 => {}
                    1 => {
                        put32(c, FIND_ANS, 0);
                        put32(c, bank_slot(0) + BK_LAST_PLAY, 0xffff_ffff);
                    }
                    2 => {
                        let id = (seed / 6 % 24) as u32;
                        put32(c, FIND_ANS, id);
                        put32(c, bank_slot(id) + BK_LAST_PLAY, 0x0000_0100);
                    }
                    3 => {
                        put32(c, FIND_ANS, 3);
                        put32(c, FIND_ANS + 4, 5);
                        put32(c, FIND_ANS + 8, 2);
                        put32(c, bank_slot(3) + BK_LAST_PLAY, 100);
                        put32(c, bank_slot(5) + BK_LAST_PLAY, 50);
                        put32(c, bank_slot(2) + BK_LAST_PLAY, 0xffff_ff80);
                    }
                    4 => {
                        put32(c, FIND_ANS, 1);
                        put32(c, FIND_ANS + 4, 7);
                        put32(c, bank_slot(1) + BK_LAST_PLAY, 40);
                        put32(c, bank_slot(7) + BK_LAST_PLAY, 40);
                    }
                    _ => {
                        for i in 0..24u32 {
                            put32(c, FIND_ANS + 4 * i, i);
                            put32(c, bank_slot(i) + BK_LAST_PLAY, 1000 + (i * 37) % 101);
                        }
                    }
                }
                set_args(c, &[slot]);
            },
        );
    }

    // --- PATH_PlatCalcTrackMemSize. ----------------------------------------------------------

    /// Branches: `maxChunks <= 0` (no overhead call) and `> 0` (overhead added), signed/unsigned
    /// counts and all rounding nibbles.
    #[test]
    fn path_plat_calc_track_mem_size_boundary() {
        run(
            new_path_plat_calc_track_mem_size,
            0x002a_e478,
            64,
            &|c, r, seed| {
                let n: i32 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 17,
                    3 => -1,
                    4 => 0x7fff_ffff,
                    5 => i32::MIN,
                    _ => r.next_u32() as i32,
                };
                let max_chunks: i32 = match seed % 5 {
                    0 => 0,
                    1 => -1,
                    2 => -100,
                    3 => 1,
                    _ => (r.next_u32() & 0xffff) as i32,
                };
                put32(c, S_OVERHEAD_ANS, r.next_u32());
                set_args(c, &[n as u32, max_chunks as u32]);
            },
        );
    }

    // --- PATH_PlatSetTrackFile. --------------------------------------------------------------

    /// Branches: index >= 24, null slot, bank player, stream player (fields stored); result stored
    /// from v0 for each path.
    #[test]
    fn path_plat_set_track_file_boundary() {
        run(
            new_path_plat_set_track_file,
            0x002a_e768,
            64,
            &|c, r, seed| {
                let objs = DATA + 0x20000;
                fill(c, r, objs, 24 * 0x80 / 4);
                for i in 0..24u32 {
                    let p = if i % 4 == 0 { 0 } else { objs + i * 0x80 };
                    put32(c, PATH_PLAYERS + 4 * i, p);
                }
                let (idx, want_null, bank): (u32, bool, u8) = match seed % 6 {
                    0 => (0u32, true, 0),
                    1 => (1, false, if seed % 2 == 0 { 1 } else { 0x80 }),
                    2 => (2, false, 0),
                    3 => (23, false, 0),
                    4 => (24, false, 0),
                    _ => (0xffff_ffff, false, 0),
                };
                if want_null {
                    put32(c, PATH_PLAYERS + 4 * idx, 0);
                } else if idx < 24 {
                    let p = objs + idx * 0x80;
                    put32(c, PATH_PLAYERS + 4 * idx, p);
                    put8(c, p + PL_IS_BANK, bank);
                }
                let data = r.next_u32();
                let size = r.next_u32();
                set_args(c, &[idx, data, size]);
            },
        );
    }

    // --- PATH_PlatClearPrebuffer. ------------------------------------------------------------

    /// Branches: bank player (no call) and stream player (modifyhold with handle and hold time).
    #[test]
    fn path_plat_clear_prebuffer_boundary() {
        run(
            a_path_plat_clear_prebuffer,
            0x002a_e9f8,
            48,
            &|c, r, seed| {
                let objs = DATA + 0x20000;
                let reqs_base = DATA + 0x22000;
                fill(c, r, objs, 24 * 0x100 / 4);
                fill(c, r, reqs_base, 24 * 0x10 / 4);
                for i in 0..24u32 {
                    let p = objs + i * 0x100;
                    let reqs = reqs_base + i * 0x10;
                    put32(c, PATH_PLAYERS + 4 * i, p);
                    put32(c, p + PL_REQUESTS, reqs);
                    put8(c, p + PL_IS_BANK, if (i + seed) % 3 == 0 { 1 } else { 0 });
                }
                let idx = match seed % 4 {
                    0 => 0,
                    1 => 23,
                    3 => 12,
                    _ => r.next_u32() % 24,
                };
                let p = objs + idx * 0x100;
                let reqs = reqs_base + idx * 0x10;
                let is_bank = if seed % 3 == 0 { 1 } else { 0 };
                put8(c, p + PL_IS_BANK, is_bank);
                let handle = r.next_u32();
                put32(c, reqs + RQ_HANDLE, handle);
                let hold = match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                set_args(c, &[idx, hold]);
            },
        );
    }

    // --- PATH_PlatMarkTrackDirty. ------------------------------------------------------------

    /// Branches: unused slot (-8) and used slot (dirty byte set, returns 1).
    #[test]
    fn path_plat_mark_track_dirty_boundary() {
        run(
            new_path_plat_mark_track_dirty,
            0x002a_ec28,
            48,
            &|c, r, seed| {
                let objs = DATA + 0x20000;
                fill(c, r, objs, 24 * 0x80 / 4);
                for i in 0..24u32 {
                    let p = if (i as usize + seed as usize) % 5 == 0 {
                        0
                    } else {
                        objs + i * 0x80
                    };
                    put32(c, PATH_PLAYERS + 4 * i, p);
                }
                let idx = match seed % 4 {
                    0 => 0,
                    1 => 23,
                    _ => r.next_u32() % 24,
                };
                set_args(c, &[idx]);
            },
        );
    }

    // --- PATH_PlatRefreshStatus. -------------------------------------------------------------

    /// One to three players over a sound library whose answers are random: each is without a
    /// handle, plays a bank's sound, or plays a stream of up to three requests. One seed in two, a
    /// call moves a player to other requests, another handle or another request count.
    fn players_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        const PLAYER_SPAN: u32 = 0x100;
        const REQUESTS_SPAN: u32 = 0x40;
        const NO_REQUEST: u32 = 0x8000_0001;
        let requests_of = |player: u32| OTHER + player * REQUESTS_SPAN;
        driver_fakes::sound_library(r, s);
        driver_fakes::playing_requests(c, r, s);
        let edges = [
            0,
            1,
            0x7fff_ffff,
            0x8000_0001,
            u32::MAX,
            44_100,
            r.next_u32(),
        ];
        let samples = driver_fakes::pick(r, &edges);
        let rate = driver_fakes::pick(r, &[0, 1, 22_050, 48_000, u16::MAX]);
        driver_fakes::sound_header(s, rate, samples);
        for idx in 0..PATH_PLAYER_COUNT {
            put32(c, player_base(idx), 0);
        }
        // Past the table: a player nobody may touch.
        for idx in PATH_PLAYER_COUNT..PATH_PLAYER_COUNT + 8 {
            put32(c, player_base(idx), OBJECT);
        }
        fill(c, r, OBJECT, PLAYER_SPAN);
        fill(c, r, OTHER, 4 * REQUESTS_SPAN / 4);
        for q in (0..4 * REQUESTS_SPAN).step_by(REQUESTS_SPAN as usize) {
            for idx in 0..4 {
                let handle = driver_fakes::pick(r, &[1, 0x7fff_ff00, NO_REQUEST, 5, 0]);
                put32(c, OTHER + q + idx * RQ_STRIDE + RQ_HANDLE, handle);
            }
        }
        let players = 1 + seed / 8 % 3;
        for n in 0..players {
            let player = OBJECT + n * PLAYER_SPAN;
            let shape = if n == 0 { seed % 8 } else { r.next_u32() % 8 };
            let slot = [0, 7, 23][n as usize];
            put32(c, player_base(slot), player);
            put32(c, player + PL_REQUESTS, requests_of(n));
            let handle = [NO_REQUEST, 2, 0, 4, 0, 6, 7, 8][shape as usize];
            put32(c, player + PL_HANDLE, handle);
            let bank = (1..=3).contains(&shape);
            put8(c, player + PL_IS_BANK, if bank { 0xff } else { 0 });
            let patch = [3, u32::MAX, 0, 3][shape as usize % 4];
            put32(c, player + PL_PATCH, patch);
            if shape == 3 {
                put32(c, requests_of(n) + RQ_HANDLE, r.next_u32() % 2);
            }
            let count = [3, 0, 0xff, 1, 2][r.next_u32() as usize % 5];
            put8(c, player + PL_REQUEST_COUNT, count);
        }
        let word = [
            (PL_REQUESTS, requests_of(3)),
            (PL_HANDLE, 0x1234),
            (PL_REQUEST_COUNT, r.next_u32() & 0xffff_ff03),
        ][r.next_u32() as usize % 3];
        if r.next_u32() % 2 == 0 {
            s.store_at(
                r.next_u32() % 10,
                OBJECT + (word.0 & !3),
                if word.0 & 3 == 0 {
                    word.1
                } else {
                    c.bus.read32(OBJECT + (word.0 & !3)) & 0xff00_ffff | (word.1 & 3) << 16
                },
            );
        }
        let reset = if seed % 11 == 0 {
            driver_fakes::pick(r, &[1, 0x8000_0000])
        } else {
            0
        };
        c.g[A0][0] = driver_fakes::pointer(r, reset);
    }

    #[test]
    fn path_plat_refresh_status_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_efa8,
            table: TYPED,
            seeds: 600,
            unwind_seeds: 33,
            fixture: players_fixture,
            exits: &[
                (&[SND_LOCK, SND_UNLOCK], None),
                // A bank's sound that is unknown, one whose voice is gone, and one that plays.
                (&[SND_LOCK, SND_GET_VOLUME, SND_UNLOCK], None),
                (
                    &[
                        SND_LOCK,
                        SND_LOCK,
                        SND_UNLOCK,
                        SND_TIME_REMAINING,
                        SND_UNLOCK,
                    ],
                    None,
                ),
                (
                    &[
                        SND_LOCK,
                        SND_LOCK,
                        SND_UNLOCK,
                        SND_TIME_REMAINING,
                        SND_GET_VOLUME,
                        SND_UNLOCK,
                    ],
                    None,
                ),
                (&[SND_LOCK, SNDSTRM_GET_VOLUME, SND_UNLOCK], None),
            ],
            kept: &[],
            watch: &[PATH_PLAYERS..PATH_PLAYERS + 4 * PATH_PLAYER_COUNT],
        });
    }
}
