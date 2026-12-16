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
//! `PATH_PlatRefreshStatus` (`pathxSND_refreshAll`) lends its old frame's scratch area below `sp` to
//! the header/status calls that fill output structs the body reads back; that scratch is a bridge
//! only, no state lives there. Its bank-position elapsed milliseconds go through `FpuF32` in the
//! old operation order (including the unsigned-int conversion sequence for samples with the sign
//! bit set).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, event delivery at
//! loop back edges, and stale caller-saved argument registers a callee does not read.

use crate::abi::{self, arg, arg64, farg, set_ret};
use crate::call::{gcall, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_FREE: u32 = 0x0031_7e98;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const BX_RAND: u32 = 0x0031_77f0;
const INI_PARSER_SKIP_WHITESPACE: u32 = 0x002a_78f8;
const BANK_MONITOR_INSTANCE_RESET: u32 = 0x002a_bb38;
const BANK_MONITOR_INSTANCE_POLL_FREE: u32 = 0x002a_bb80;
const BANK_MONITOR_INSTANCE_FADE: u32 = 0x002a_cb80;
const BANK_MONITOR_RESET_INSTANCE: u32 = 0x002a_d398;
const PATH_PLAT_FIND_BANK_SLOT: u32 = 0x002a_e230;
const PATH_PLAT_REMOVE_BANK: u32 = 0x002a_e328;
const SND_REMOVE_100HZ_CLIENT: u32 = 0x003b_5948;
const SYNCTASK_DEL: u32 = 0x003e_58c8;
const MEMSET: u32 = 0x0041_6210;
const SND_BANK_REMOVE: u32 = 0x003b_6300;
const SNDSTRM_OVERHEAD: u32 = 0x003b_7b00;
const SNDSTRM_MODIFY_HOLD: u32 = 0x003b_7d80;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SNDBANK_READ_PATCH_HEADER: u32 = 0x003b_6670;
const SND_TIME_REMAINING: u32 = 0x003b_8ad8;
const SND_GET_VOLUME: u32 = 0x003b_86c0;
const SNDSTRM_STATUS: u32 = 0x003b_7b48;
const SNDSTRM_REQUEST_STATUS: u32 = 0x003b_7c40;
const SNDSTRM_GET_VOLUME: u32 = 0x003b_7f18;

// --- Guest data and layouts. -------------------------------------------------------------------

/// `FileParser`: `mFileSize`, `mBasePtr`, `mPtr`.
const FP_FILE_SIZE: u32 = 0x0;
const FP_BASE_PTR: u32 = 0x4;
const FP_PTR: u32 = 0x8;

/// `cMonitorInstance` / `cMonitor` / `cBankMonitor` fields.
const MI_COUNT_RESET: u32 = 0x4;
const MI_COUNTDOWN: u32 = 0x8;
const MON_COUNTER: u32 = 0x88;
const MON_PAUSED: u32 = 0x94;
const BM_INSTANCES: u32 = 0x8ec;
const BMI_SIZE: u32 = 0xc0;
const BMI_COUNT: u32 = 64;
const BMI_MONITOR_TYPE: u32 = 0x0;
const BMI_BANK_ID: u32 = 0xc;
const BMI_OWNER: u32 = 0x80;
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
const PL_HANDLE: u32 = 0x0;
const PL_PATCH: u32 = 0x4;
const PL_VOLUME: u32 = 0xc;
const PL_ELAPSED: u32 = 0x48;
const PL_REMAINING: u32 = 0x4c;
const PL_BUFFERED: u32 = 0x50;
const PL_POS_TOTAL: u32 = 0x54;
const PL_BUSY: u32 = 0x58;
const PL_CURRENT: u32 = 0x5c;
const PL_STATUS: u32 = 0x60;
const PL_IS_BANK: u32 = 0x64;
const PL_DIRTY: u32 = 0x65;
const PL_REQUEST_COUNT: u32 = 0x66;
const PL_PRELOAD_DATA: u32 = 0x28;
const PL_PRELOAD_SIZE: u32 = 0x2c;
const PL_REQUESTS: u32 = 0x6c;

/// `tPathRequest` fields (stride 0xc).
const RQ_LENGTH: u32 = 0x0;
const RQ_HANDLE: u32 = 0x4;
const RQ_POSITION: u32 = 0x8;
const RQ_STRIDE: u32 = 0xc;

/// `tPathBank` fields.
const BK_INDEX: u32 = 0x0;
const BK_HANDLE: u32 = 0x4;
const BK_PLAYER: u32 = 0x8;
const BK_MEMORY: u32 = 0x14;
const BK_USED: u32 = 0x1c;
const BK_LAST_PLAY: u32 = 0x24;

/// The `PATH_PlatRefreshStatus` scratch frame offsets (its old frame layout).
const RF_FRAME_SIZE: u32 = 0x170;
const RF_INFO: u32 = 0x0;
const RF_ST: u32 = 0x10;
const RF_ST_STATE: u32 = 0x0;
const RF_ST_A: u32 = 0x4;
const RF_ST_B: u32 = 0x8;
const RF_ST_C: u32 = 0xc;
const RF_HDR: u32 = 0x20;
const RF_BUF: u32 = 0x30;
const RF_POS_SAMPLES: u32 = 0xa0;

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

fn player_base(idx: u32) -> u32 {
    PATH_PLAYERS.wrapping_add(idx.wrapping_shl(2))
}

fn bank_slot(index: u32) -> u32 {
    PATH_BANKS.wrapping_add(index.wrapping_mul(PATH_BANK_STRIDE))
}

/// Runs `f` with scratch below `sp` (a register-level callee's output pointers need guest memory;
/// no state lives there) and puts `sp` back on success.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

// --- FileParser. -------------------------------------------------------------------------------

/// `FileParser::~FileParser()` (0x2a7890): free `mBasePtr` when set, then delete `this` when bit 0
/// of `flags` is set. Returns the delete result when called, otherwise 0.
pub fn ini_parser_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    let base = rd32(c, this.wrapping_add(FP_BASE_PTR));
    if base != 0 {
        gcall(c, EA_MEM_FREE, [base])?;
    }
    if flags & 1 == 0 {
        return Ok(0);
    }
    gcall(c, OPERATOR_DELETE, [this])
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
    gcall(c, INI_PARSER_SKIP_WHITESPACE, [this])?;
    let ptr = rd32(c, this.wrapping_add(FP_PTR));
    let ch = c.lb(ptr);
    if ch == 0 || ch == 0x5b {
        Ok(1)
    } else {
        Ok(0)
    }
}

// --- Bank monitor: instance loops. --------------------------------------------------------------

/// `cBankMonitor::BANKMONITOR_Destroy(self, i)` (0x2ad398): reset `mBankMonitorInstance[i]`.
pub fn bank_monitor_reset_instance(c: &mut Cpu, self_: u32, index: u32) -> R<()> {
    let base = rd32(c, self_.wrapping_add(BM_INSTANCES));
    let inst = base.wrapping_add(index.wrapping_mul(BMI_SIZE));
    gcall(c, BANK_MONITOR_INSTANCE_RESET, [inst])?;
    Ok(())
}

/// `cBankMonitor::BANKMONITOR_DestroyAll(self)` (0x2ad3c0): reset all 64 instances, lowest index
/// first.
pub fn bank_monitor_stop_all(c: &mut Cpu, self_: u32) -> R<u32> {
    for i in 0..BMI_COUNT {
        gcall(c, BANK_MONITOR_RESET_INSTANCE, [self_, i])?;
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
        let base = rd32(c, self_.wrapping_add(BM_INSTANCES));
        let inst = base.wrapping_add(i.wrapping_mul(BMI_SIZE));
        let inst_index = c.lh(inst.wrapping_add(BMI_CALLBACK + 2)) as i32;
        let inst_fn16 = c.lh(inst.wrapping_add(BMI_CALLBACK + 4)) as i32;
        let inst_fn32 = c.lw(inst.wrapping_add(BMI_CALLBACK + 4)) as u32 as i32;
        if key_index == inst_index
            && ((key_index != -1 && key_fn16 == inst_fn16) || key_fn32 == inst_fn32)
        {
            gcall(c, BANK_MONITOR_INSTANCE_RESET, [inst])?;
        }
    }
    Ok(())
}

/// `cBankMonitor::BANKMONITOR_DestroyAllWithPtr(self, owner)` (0x2ad4d8): reset every instance
/// whose owner pointer (`+0x80`) equals `owner`.
pub fn bank_monitor_stop_by_owner(c: &mut Cpu, self_: u32, owner: u32) -> R<()> {
    for i in 0..BMI_COUNT {
        let base = rd32(c, self_.wrapping_add(BM_INSTANCES));
        let inst = base.wrapping_add(i.wrapping_mul(BMI_SIZE));
        if rd32(c, inst.wrapping_add(BMI_OWNER)) == owner {
            gcall(c, BANK_MONITOR_INSTANCE_RESET, [inst])?;
        }
    }
    Ok(())
}

/// `cBankMonitor::BANKMONITOR_StopBank(self, id, FadeTime)` (0x2ad650): stop active bank voices
/// whose bank id matches `id` with fade (when `FadeTime != 0`) or at once.
pub fn bank_monitor_stop_by_bank(c: &mut Cpu, self_: u32, id: u32, fade_time: FpuF32) -> R<()> {
    let fade_zero = fade_time.eq_s(FpuF32::ZERO);
    for i in 0..BMI_COUNT {
        let base = rd32(c, self_.wrapping_add(BM_INSTANCES));
        let inst = base.wrapping_add(i.wrapping_mul(BMI_SIZE));
        let free = gcall(c, BANK_MONITOR_INSTANCE_POLL_FREE, [inst])?;
        if free != 0 {
            continue;
        }
        let inst = rd32(c, self_.wrapping_add(BM_INSTANCES)).wrapping_add(i.wrapping_mul(BMI_SIZE));
        if rd32(c, inst.wrapping_add(BMI_MONITOR_TYPE)) != 1 {
            continue;
        }
        if rd32(c, inst.wrapping_add(BMI_BANK_ID)) != id {
            continue;
        }
        if fade_zero {
            gcall(c, BANK_MONITOR_INSTANCE_RESET, [inst])?;
        } else {
            c.f[12] = fade_time.0;
            gcall(c, BANK_MONITOR_INSTANCE_FADE, [inst, 0xffff_ffff, 1])?;
        }
    }
    Ok(())
}

// --- cMonitorInstance. --------------------------------------------------------------------------

/// `cMonitorInstance::cMonitorInstance(self)` (0x2ad848): `mEnabled = 0`, `mCountReset = -1`.
pub fn bank_monitor_timer_init(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this, 0);
    wr32(c, this.wrapping_add(MI_COUNT_RESET), 0xffff_ffff);
    this
}

/// `cMonitorInstance::~cMonitorInstance(self, flags)` (0x2ad860): delete `this` when bit 0 of
/// `flags` is set.
pub fn bank_monitor_timer_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    if flags & 1 != 0 {
        gcall(c, OPERATOR_DELETE, [this])?;
    }
    Ok(())
}

/// `cMonitorInstance::IsFree(self)` (0x2ad930): `mCountReset == -1`.
pub fn bank_monitor_timer_is_free(c: &mut Cpu, this: u32) -> u32 {
    (rd32(c, this.wrapping_add(MI_COUNT_RESET)) == 0xffff_ffff) as u32
}

/// `cMonitorInstance::CountReset(self, period)` (0x2ad970): `mCountdown` and `mCountReset`.
pub fn bank_monitor_timer_set_period(c: &mut Cpu, this: u32, period: u32) {
    wr32(c, this.wrapping_add(MI_COUNTDOWN), period);
    wr32(c, this.wrapping_add(MI_COUNT_RESET), period);
}

/// `cMonitorInstance::Enable(self)` (0x2ad980): `mEnabled = 1`.
pub fn bank_monitor_timer_enable(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this, 1);
    1
}

/// `cMonitorInstance::Disable(self)` (0x2ad990): `mEnabled = 0`.
pub fn bank_monitor_timer_disable(c: &mut Cpu, this: u32) {
    wr32(c, this, 0);
}

/// `cMonitor::MONITOR_Update(self)` (0x2adc10): advance `mCounter` unless paused.
pub fn bank_monitor_tick(c: &mut Cpu, this: u32) -> u32 {
    let paused = rd32(c, this.wrapping_add(MON_PAUSED));
    if paused != 0 {
        return paused;
    }
    let count = rd32(c, this.wrapping_add(MON_COUNTER)).wrapping_add(1);
    wr32(c, this.wrapping_add(MON_COUNTER), count);
    count
}

// --- Audio random. -----------------------------------------------------------------------------

/// `cSoundSys::SndRand()` (0x2adf60): forward to `BXrand()` and return its result.
pub fn audio_rand(c: &mut Cpu) -> R<()> {
    let _ = gcall(c, BX_RAND, [])?;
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
        gcall(c, SND_REMOVE_100HZ_CLIENT, [client])?;
        gcall(c, SYNCTASK_DEL, [PATH_SYNC_TASK])?;
        set_gp_word(c, GP_SYNC_CALLBACK, 0);
        set_gp_word(c, GP_TIMER_CLIENT, 0);
    }
    Ok(())
}

/// `pathxSND_initPlayer(self)` (0x2ae138): zero the 0x70-byte player then set the -1 defaults and
/// the dirty flag.
pub fn path_plat_track_init(c: &mut Cpu, this: u32) -> R<u32> {
    gcall(c, MEMSET, [this, 0, 0x70])?;
    c.sb(this.wrapping_add(PL_DIRTY), 1);
    wr32(c, this.wrapping_add(0x8), 0xffff_ffff);
    wr32(c, this, 0xffff_ffff);
    wr32(c, this.wrapping_add(0x4), 0xffff_ffff);
    c.sb(this.wrapping_add(PL_REQUEST_COUNT), 0xff);
    wr32(c, this.wrapping_add(PL_CURRENT), 0xffff_ffff);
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
    gcall(c, MEMSET, [this, 0, 0x28])?;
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
            if player == bank {
                if id < 0 || (rd32(c, rec.wrapping_add(BK_INDEX)) as i32) == id {
                    return i;
                }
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
    let mut idx = gcall(c, PATH_PLAT_FIND_BANK_SLOT, [slot_index, bank_index])? as i32;
    if idx < 0 {
        idx = gcall(c, PATH_PLAT_FIND_BANK_SLOT, [0xffff_ffff, 0xffff_ffff])? as i32;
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
    let idx = gcall(c, PATH_PLAT_FIND_BANK_SLOT, [slot_index, bank_index])? as i32;
    if idx < 0 {
        return Ok(0xffff_ffff);
    }
    let rec = bank_slot(idx as u32);
    if (rd32(c, rec.wrapping_add(BK_HANDLE)) as i32) >= 0 {
        gcall(c, SND_BANK_REMOVE, [0xffff_ffff])?;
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
        let id = gcall(c, PATH_PLAT_FIND_BANK_SLOT, [slot_index, i as u32])? as i32;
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
    gcall(c, PATH_PLAT_REMOVE_BANK, [slot_index, best_idx as u32])
}

/// `pathxSND_getPlayerSize(n, maxChunks)` (0x2ae478): `0x70 + 12 * n` plus the stream overhead
/// when `maxChunks > 0`, rounded up to a multiple of 16 (always adding 1..16 bytes).
pub fn path_plat_calc_track_mem_size(c: &mut Cpu, n: u32, max_chunks: i32) -> R<u32> {
    let mut size = n.wrapping_mul(0xc).wrapping_add(0x70);
    if max_chunks > 0 {
        let overhead = gcall(c, SNDSTRM_OVERHEAD, [n, max_chunks as u32])?;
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
    let is_bank = c.lb(player.wrapping_add(PL_IS_BANK)) as u32;
    if is_bank != 0 {
        return is_bank;
    }
    wr32(c, player.wrapping_add(PL_PRELOAD_SIZE), preload_size);
    wr32(c, player.wrapping_add(PL_PRELOAD_DATA), preload_data);
    0
}

/// `pathxSND_releaseHold(idx, holdTime)` (0x2ae9f8): for a stream slot, set the hold of request
/// 0's handle.
pub fn path_plat_clear_prebuffer(c: &mut Cpu, idx: u32, hold_time: u32) -> R<()> {
    let player = rd32(c, player_base(idx));
    if c.lb(player.wrapping_add(PL_IS_BANK)) == 0 {
        let reqs = rd32(c, player.wrapping_add(PL_REQUESTS));
        let handle = rd32(c, reqs.wrapping_add(RQ_HANDLE));
        gcall(c, SNDSTRM_MODIFY_HOLD, [handle, hold_time])?;
    }
    Ok(())
}

/// `pathxSND_markDirty(idx)` (0x2aec28): mark a player slot dirty; 1, or -8 when unused.
pub fn path_plat_mark_track_dirty(c: &mut Cpu, idx: u32) -> u32 {
    let player = rd32(c, player_base(idx));
    if player == 0 {
        return 0xffff_fff8;
    }
    c.sb(player.wrapping_add(PL_DIRTY), 1);
    1
}

/// `pathxSND_refreshAll(reset)` (0x2aefa8): under the sound lock, either mark every open player
/// dirty (reset != 0) or refresh every slot's status and play position.
pub fn path_plat_refresh_status(c: &mut Cpu, reset: u32) -> R<()> {
    with_stack(c, RF_FRAME_SIZE, |c, frame| {
        gcall(c, SND_LOCK, [])?;
        for i in 0..PATH_PLAYER_COUNT {
            let slot = player_base(i);
            let m = rd32(c, slot);
            if m == 0 {
                continue;
            }
            if reset != 0 {
                wr32(c, m.wrapping_add(PL_STATUS), 0);
                c.sb(m.wrapping_add(PL_DIRTY), 1);
                continue;
            }
            let mut elapsed = 0u32;
            let mut remaining = 0u32;
            let mut status_result = -8i32;
            let handle = rd32(c, m.wrapping_add(PL_HANDLE)) as i32;
            wr32(c, m.wrapping_add(PL_BUSY), 1);
            if handle < 0 {
                // Nothing to query: done stores below.
                wr32(c, m.wrapping_add(PL_ELAPSED), elapsed);
                wr32(c, m.wrapping_add(PL_REMAINING), remaining);
                wr32(c, m.wrapping_add(PL_STATUS), status_result as u32);
                c.sb(m.wrapping_add(PL_DIRTY), 0);
                continue;
            }
            if c.lb(m.wrapping_add(PL_IS_BANK)) != 0 {
                let patch = rd32(c, m.wrapping_add(PL_PATCH)) as i32;
                if patch >= 0 {
                    let reqs = rd32(c, m.wrapping_add(PL_REQUESTS));
                    let req_handle = rd32(c, reqs.wrapping_add(RQ_HANDLE)) as i32;
                    if req_handle >= 0 {
                        let rc = gcall(
                            c,
                            SNDBANK_READ_PATCH_HEADER,
                            [
                                handle as u32,
                                patch as u32,
                                frame.wrapping_add(RF_HDR),
                                frame.wrapping_add(RF_BUF),
                                frame.wrapping_add(RF_POS_SAMPLES),
                            ],
                        )?;
                        status_result = rc as i32;
                        // Re-read the request table after each guest call, as the old body does.
                        let after_header = rd32(c, m.wrapping_add(PL_REQUESTS));
                        if status_result >= 0 {
                            let handle_word = rd32(c, after_header.wrapping_add(RQ_HANDLE));
                            let rem = gcall(c, SND_TIME_REMAINING, [handle_word])? as i32;
                            if rem < 0 {
                                remaining = 0;
                                let after_timer = rd32(c, m.wrapping_add(PL_REQUESTS));
                                wr32(c, after_timer.wrapping_add(RQ_HANDLE), 0xffff_ffff);
                            } else {
                                remaining = (rem as u32).wrapping_mul(10);
                                let samples = rd32(c, frame.wrapping_add(RF_POS_SAMPLES));
                                let samples_f = if (samples as i32) < 0 {
                                    let half = (samples >> 1) | (samples & 1);
                                    let f = FpuF32::from_i32(half as i32);
                                    f + f
                                } else {
                                    FpuF32::from_i32(samples as i32)
                                };
                                let rate = c.lhu(frame.wrapping_add(RF_HDR)) as i32;
                                let rate_f = FpuF32::from_i32(rate);
                                let ms = samples_f.div(rate_f) * FpuF32(0x447a_0000);
                                elapsed = (ms.to_i32() as u32).wrapping_sub(remaining);
                                let after_timer = rd32(c, m.wrapping_add(PL_REQUESTS));
                                wr32(c, after_timer.wrapping_add(RQ_POSITION), remaining);
                                let reqs_len = rd32(c, m.wrapping_add(PL_REQUESTS));
                                let buffered = rd32(c, reqs_len.wrapping_add(RQ_LENGTH));
                                wr32(c, m.wrapping_add(PL_BUFFERED), buffered);
                                let req_handle = rd32(c, reqs_len.wrapping_add(RQ_HANDLE));
                                let vol = gcall(c, SND_GET_VOLUME, [req_handle])?;
                                wr32(c, m.wrapping_add(PL_VOLUME), vol);
                                let after_vol = rd32(c, m.wrapping_add(PL_REQUESTS));
                                let current = rd32(c, after_vol.wrapping_add(RQ_HANDLE));
                                wr32(c, m.wrapping_add(PL_CURRENT), current);
                            }
                        } else {
                            wr32(c, after_header.wrapping_add(RQ_POSITION), 0);
                            let reqs_len = rd32(c, m.wrapping_add(PL_REQUESTS));
                            let buffered = rd32(c, reqs_len.wrapping_add(RQ_LENGTH));
                            wr32(c, m.wrapping_add(PL_BUFFERED), buffered);
                            let req_handle = rd32(c, reqs_len.wrapping_add(RQ_HANDLE));
                            let vol = gcall(c, SND_GET_VOLUME, [req_handle])?;
                            wr32(c, m.wrapping_add(PL_VOLUME), vol);
                            let after_vol = rd32(c, m.wrapping_add(PL_REQUESTS));
                            let current = rd32(c, after_vol.wrapping_add(RQ_HANDLE));
                            wr32(c, m.wrapping_add(PL_CURRENT), current);
                        }
                    }
                }
            } else {
                let info = frame.wrapping_add(RF_INFO);
                let st = frame.wrapping_add(RF_ST);
                let rc = gcall(c, SNDSTRM_STATUS, [handle as u32, info])?;
                status_result = rc as i32;
                wr32(c, m.wrapping_add(PL_BUFFERED), 0);
                let req_count = c.lb(m.wrapping_add(PL_REQUEST_COUNT)) as i32;
                let info_count = rd32(c, info) as i32;
                if !(info_count < req_count) {
                    wr32(c, m.wrapping_add(PL_BUSY), 0);
                }
                let count = c.lb(m.wrapping_add(PL_REQUEST_COUNT)) as i32;
                if count > 0 {
                    let mut done = 0i32;
                    let mut off = 0u32;
                    loop {
                        let reqs = rd32(c, m.wrapping_add(PL_REQUESTS));
                        let sub = reqs.wrapping_add(off);
                        wr32(c, sub.wrapping_add(RQ_POSITION), 0);
                        let sub_handle = rd32(c, m.wrapping_add(PL_REQUESTS)).wrapping_add(off);
                        let h = rd32(c, sub_handle.wrapping_add(RQ_HANDLE)) as i32;
                        if h >= 0 {
                            gcall(c, SNDSTRM_REQUEST_STATUS, [h as u32, st])?;
                            let state = rd32(c, st.wrapping_add(RF_ST_STATE)) as i32;
                            if state == 1 {
                                let sub = rd32(c, m.wrapping_add(PL_REQUESTS)).wrapping_add(off);
                                let len = rd32(c, sub.wrapping_add(RQ_LENGTH));
                                wr32(c, sub.wrapping_add(RQ_POSITION), len);
                                let sub2 = rd32(c, m.wrapping_add(PL_REQUESTS)).wrapping_add(off);
                                let len2 = rd32(c, sub2.wrapping_add(RQ_LENGTH));
                                let ptotal =
                                    rd32(c, m.wrapping_add(PL_POS_TOTAL)).wrapping_add(len2);
                                wr32(c, m.wrapping_add(PL_POS_TOTAL), ptotal);
                                wr32(c, m.wrapping_add(PL_BUSY), 0);
                                let st_c = rd32(c, st.wrapping_add(RF_ST_C));
                                let buffered =
                                    rd32(c, m.wrapping_add(PL_BUFFERED)).wrapping_add(st_c);
                                wr32(c, m.wrapping_add(PL_BUFFERED), buffered);
                                let chan = rd32(c, sub2.wrapping_add(RQ_HANDLE));
                                wr32(c, m.wrapping_add(PL_CURRENT), chan);
                            } else if state == 0 || state == 2 {
                                let st_a = rd32(c, st.wrapping_add(RF_ST_A));
                                let st_b = rd32(c, st.wrapping_add(RF_ST_B));
                                let sub = rd32(c, m.wrapping_add(PL_REQUESTS)).wrapping_add(off);
                                if st_a == 0 && st_b == 0 {
                                    let len = rd32(c, sub.wrapping_add(RQ_LENGTH));
                                    elapsed = st_b;
                                    remaining = len;
                                } else {
                                    elapsed = st_a;
                                    remaining = st_b;
                                }
                                wr32(c, sub.wrapping_add(RQ_POSITION), remaining);
                                let ptotal =
                                    rd32(c, m.wrapping_add(PL_POS_TOTAL)).wrapping_add(remaining);
                                wr32(c, m.wrapping_add(PL_POS_TOTAL), ptotal);
                                let st_c = rd32(c, st.wrapping_add(RF_ST_C));
                                let buffered =
                                    rd32(c, m.wrapping_add(PL_BUFFERED)).wrapping_add(st_c);
                                wr32(c, m.wrapping_add(PL_BUFFERED), buffered);
                                if (st_c as i32) < (st_b as i32) {
                                    wr32(c, m.wrapping_add(PL_BUSY), 0);
                                }
                                let sub_cur =
                                    rd32(c, m.wrapping_add(PL_REQUESTS)).wrapping_add(off);
                                let chan = rd32(c, sub_cur.wrapping_add(RQ_HANDLE));
                                wr32(c, m.wrapping_add(PL_CURRENT), chan);
                            } else {
                                let sub = rd32(c, m.wrapping_add(PL_REQUESTS)).wrapping_add(off);
                                wr32(c, sub.wrapping_add(RQ_HANDLE), 0xffff_ffff);
                            }
                        }
                        done += 1;
                        let next_count = c.lb(m.wrapping_add(PL_REQUEST_COUNT)) as i32;
                        if done < next_count {
                            off = off.wrapping_add(RQ_STRIDE);
                        } else {
                            break;
                        }
                    }
                }
                let vol = gcall(c, SNDSTRM_GET_VOLUME, [handle as u32])?;
                wr32(c, m.wrapping_add(PL_VOLUME), vol);
            }
            wr32(c, m.wrapping_add(PL_ELAPSED), elapsed);
            wr32(c, m.wrapping_add(PL_REMAINING), remaining);
            wr32(c, m.wrapping_add(PL_STATUS), status_result as u32);
            c.sb(m.wrapping_add(PL_DIRTY), 0);
        }
        gcall(c, SND_UNLOCK, [])?;
        Ok(())
    })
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
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let key = arg64(c, 1);
    if bank_monitor_stop_by_callback(c, this, key).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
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
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let id = arg(c, 1);
    let fade = farg(c, 0);
    if bank_monitor_stop_by_bank(c, this, id, fade).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_bank_monitor_timer_init(c: &mut Cpu) {
    let this = arg(c, 0);
    let v = bank_monitor_timer_init(c, this);
    set_ret(c, v);
    abi::ret(c);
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
    let this = arg(c, 0);
    let v = bank_monitor_timer_is_free(c, this);
    set_ret(c, v);
    abi::ret(c);
}

fn a_bank_monitor_timer_set_period(c: &mut Cpu) {
    let (this, period) = (arg(c, 0), arg(c, 1));
    bank_monitor_timer_set_period(c, this, period);
    abi::ret(c);
}

fn a_bank_monitor_timer_enable(c: &mut Cpu) {
    let this = arg(c, 0);
    let v = bank_monitor_timer_enable(c, this);
    set_ret(c, v);
    abi::ret(c);
}

fn a_bank_monitor_timer_disable(c: &mut Cpu) {
    let this = arg(c, 0);
    bank_monitor_timer_disable(c, this);
    abi::ret(c);
}

fn a_bank_monitor_tick(c: &mut Cpu) {
    let this = arg(c, 0);
    let v = bank_monitor_tick(c, this);
    set_ret(c, v);
    abi::ret(c);
}

fn a_audio_rand(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if audio_rand(c).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_path_get_track_data(c: &mut Cpu) {
    let slot = arg(c, 0);
    let v = path_get_track_data(c, slot);
    set_ret(c, v);
    abi::ret(c);
}

fn a_path_plat_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if path_plat_shutdown(c).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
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
    let player = arg(c, 0);
    path_plat_remove_track_slot(c, player);
    abi::ret(c);
}

fn a_path_plat_find_free_track_slot(c: &mut Cpu) {
    let v = path_plat_find_free_track_slot(c);
    set_ret(c, v);
    abi::ret(c);
}

fn a_path_plat_bank_slot_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    if path_plat_bank_slot_init(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_path_plat_find_bank_slot(c: &mut Cpu) {
    let bank = arg(c, 0) as i32;
    let id = arg(c, 1) as i32;
    let v = path_plat_find_bank_slot(c, bank, id);
    set_ret(c, v);
    abi::ret(c);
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
    let idx = arg(c, 0);
    let data = arg(c, 1);
    let size = arg(c, 2);
    let v = path_plat_set_track_file(c, idx, data, size);
    set_ret(c, v);
    abi::ret(c);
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
    let idx = arg(c, 0);
    let v = path_plat_mark_track_dirty(c, idx);
    set_ret(c, v);
    abi::ret(c);
}

#[allow(dead_code)]
fn a_path_plat_refresh_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let reset = arg(c, 0);
    if path_plat_refresh_status(c, reset).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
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
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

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
    const S_BANK_VOLUME_ANS: u32 = DATA + 0x10054;
    const S_TIMER_POS: u32 = DATA + 0x10058;
    const S_TIMER_NEG: u32 = DATA + 0x1005c;
    const S_SAMPLES_POS: u32 = DATA + 0x10060;
    const S_SAMPLES_NEG: u32 = DATA + 0x10064;
    const S_RATE_POS: u32 = DATA + 0x10068;
    const S_INFO_COUNT: u32 = DATA + 0x1006c;
    const S_STREAM_RC: u32 = DATA + 0x10070;
    const S_RFS_VOLUME: u32 = DATA + 0x10074;
    const CNT_FIND: u32 = DATA + 0x10080;
    const FIND_ANS: u32 = DATA + 0x10100;
    const REQ_TABLE: u32 = DATA + 0x11000;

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

    fn req_table_entry(c: &mut Cpu, idx: u32, state: u32, a: u32, b: u32, cc: u32) {
        let e = REQ_TABLE + 16 * idx;
        put32(c, e, state);
        put32(c, e + 4, a);
        put32(c, e + 8, b);
        put32(c, e + 12, cc);
    }

    // --- Gated fakes: deterministic answers; the generated bodies run when the gate is off. ----

    macro_rules! gated {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                        return;
                    }
                    let v = { $body };
                    answer($c, v);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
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
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |_c| 0;
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |_c| 0;
        fake_read_patch_header s13 OVERRIDE_003B6670 f_003b6670__generated |c| {
            let handle = c.g[A0][0] as u32;
            let hdr = c.g[A2][0] as u32;
            let pos = c.g[T0][0] as u32;
            let mut rc = 0u32;
            let mut samples = c.bus.read32(S_SAMPLES_POS);
            let mut rate = c.bus.read32(S_RATE_POS) as u16;
            if handle == 0x20 {
                rc = 0xffff_fffb;
            } else if handle == 0x24 {
                samples = c.bus.read32(S_SAMPLES_NEG);
            } else if handle == 0x26 {
                samples = 0;
                rate = 0;
            }
            c.bus.write16(hdr, rate);
            c.bus.write32(pos, samples);
            rc
        };
        fake_time_remaining s13 OVERRIDE_003B8AD8 f_003b8ad8__generated |c| {
            let handle = c.g[A0][0] as u32;
            if handle & 1 != 0 {
                c.bus.read32(S_TIMER_NEG)
            } else {
                c.bus.read32(S_TIMER_POS)
            }
        };
        fake_snd_get_volume s13 OVERRIDE_003B86C0 f_003b86c0__generated |c| {
            c.bus.read32(S_BANK_VOLUME_ANS)
        };
        fake_stream_status s13 OVERRIDE_003B7B48 f_003b7b48__generated |c| {
            let out = c.g[A1][0] as u32;
            let count = c.bus.read32(S_INFO_COUNT);
            c.bus.write32(out, count);
            c.bus.read32(S_STREAM_RC)
        };
        fake_request_status s13 OVERRIDE_003B7C40 f_003b7c40__generated |c| {
            let handle = c.g[A0][0] as u32;
            let out = c.g[A1][0] as u32;
            let ent = REQ_TABLE + 16 * (handle & 7);
            for k in 0..4 {
                let v = c.bus.read32(ent + 4 * k);
                c.bus.write32(out + 4 * k, v);
            }
            0
        };
        fake_stream_volume s13 OVERRIDE_003B7F18 f_003b7f18__generated |c| {
            c.bus.read32(S_RFS_VOLUME)
        };
    }

    // --- Result wrappers. -------------------------------------------------------------------

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    macro_rules! pair_v0 {
        ($old:ident, $new:ident, $oldf:expr, $newf:expr) => {
            fn $old(c: &mut Cpu) {
                store_v0(c, $oldf);
            }
            fn $new(c: &mut Cpu) {
                store_v0(c, $newf);
            }
        };
    }

    pair_v0!(
        old_ini_parser_dtor,
        new_ini_parser_dtor,
        ssx3_ee::s08::f_002a7890__generated,
        a_ini_parser_dtor
    );
    pair_v0!(
        old_ini_parser_at_section_end,
        new_ini_parser_at_section_end,
        ssx3_ee::s08::f_002a7f90__generated,
        a_ini_parser_at_section_end
    );
    pair_v0!(
        old_bank_monitor_reset_instance,
        new_bank_monitor_reset_instance,
        ssx3_ee::s08::f_002ad398__generated,
        a_bank_monitor_reset_instance
    );
    pair_v0!(
        old_bank_monitor_stop_all,
        new_bank_monitor_stop_all,
        ssx3_ee::s08::f_002ad3c0__generated,
        a_bank_monitor_stop_all
    );
    pair_v0!(
        old_bank_monitor_timer_init,
        new_bank_monitor_timer_init,
        ssx3_ee::s08::f_002ad848__generated,
        a_bank_monitor_timer_init
    );
    pair_v0!(
        old_bank_monitor_timer_is_free,
        new_bank_monitor_timer_is_free,
        ssx3_ee::s08::f_002ad930__generated,
        a_bank_monitor_timer_is_free
    );
    pair_v0!(
        old_bank_monitor_timer_enable,
        new_bank_monitor_timer_enable,
        ssx3_ee::s08::f_002ad980__generated,
        a_bank_monitor_timer_enable
    );
    pair_v0!(
        old_bank_monitor_tick,
        new_bank_monitor_tick,
        ssx3_ee::s08::f_002adc10__generated,
        a_bank_monitor_tick
    );
    pair_v0!(
        old_audio_rand,
        new_audio_rand,
        ssx3_ee::s08::f_002adf60__generated,
        a_audio_rand
    );
    pair_v0!(
        old_path_get_track_data,
        new_path_get_track_data,
        ssx3_ee::s08::f_002adfb0__generated,
        a_path_get_track_data
    );
    pair_v0!(
        old_path_plat_track_init,
        new_path_plat_track_init,
        ssx3_ee::s08::f_002ae138__generated,
        a_path_plat_track_init
    );
    pair_v0!(
        old_path_plat_find_free_track_slot,
        new_path_plat_find_free_track_slot,
        ssx3_ee::s08::f_002ae1b8__generated,
        a_path_plat_find_free_track_slot
    );
    pair_v0!(
        old_path_plat_bank_slot_init,
        new_path_plat_bank_slot_init,
        ssx3_ee::s08::f_002ae1f0__generated,
        a_path_plat_bank_slot_init
    );
    pair_v0!(
        old_path_plat_find_bank_slot,
        new_path_plat_find_bank_slot,
        ssx3_ee::s08::f_002ae230__generated,
        a_path_plat_find_bank_slot
    );
    pair_v0!(
        old_path_plat_add_bank,
        new_path_plat_add_bank,
        ssx3_ee::s08::f_002ae298__generated,
        a_path_plat_add_bank
    );
    pair_v0!(
        old_path_plat_remove_bank,
        new_path_plat_remove_bank,
        ssx3_ee::s08::f_002ae328__generated,
        a_path_plat_remove_bank
    );
    pair_v0!(
        old_path_plat_remove_oldest_bank,
        new_path_plat_remove_oldest_bank,
        ssx3_ee::s08::f_002ae3a8__generated,
        a_path_plat_remove_oldest_bank
    );
    pair_v0!(
        old_path_plat_calc_track_mem_size,
        new_path_plat_calc_track_mem_size,
        ssx3_ee::s08::f_002ae478__generated,
        a_path_plat_calc_track_mem_size
    );
    pair_v0!(
        old_path_plat_set_track_file,
        new_path_plat_set_track_file,
        ssx3_ee::s08::f_002ae768__generated,
        a_path_plat_set_track_file
    );
    pair_v0!(
        old_path_plat_mark_track_dirty,
        new_path_plat_mark_track_dirty,
        ssx3_ee::s08::f_002aec28__generated,
        a_path_plat_mark_track_dirty
    );

    /// Boundary run: a scrambled machine at `entry`, the fakes armed, the stack window zeroed and
    /// the result area cleared, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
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
        run(
            old_ini_parser_dtor,
            new_ini_parser_dtor,
            0x002a_7890,
            80,
            &|c, r, seed| {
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
            },
        );
    }

    /// Branches: at/after file end (no whitespace call), inside the file with NUL, `[`, another
    /// byte, and outside `[`/NUL; result stored from v0.
    #[test]
    fn ini_parser_at_section_end_boundary() {
        run(
            old_ini_parser_at_section_end,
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
            old_bank_monitor_reset_instance,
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
            old_bank_monitor_stop_all,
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
            ssx3_ee::s08::f_002ad410__generated,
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
            ssx3_ee::s08::f_002ad4d8__generated,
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
            ssx3_ee::s08::f_002ad650__generated,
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
            old_bank_monitor_timer_init,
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
        run(
            ssx3_ee::s08::f_002ad860__generated,
            a_bank_monitor_timer_dtor,
            0x002a_d860,
            48,
            &|c, r, seed| {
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
            },
        );
    }

    /// Branches: `mCountReset` -1 (free) or other values.
    #[test]
    fn bank_monitor_timer_is_free_boundary() {
        run(
            old_bank_monitor_timer_is_free,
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
            ssx3_ee::s08::f_002ad970__generated,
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
            old_bank_monitor_timer_enable,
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
            ssx3_ee::s08::f_002ad990__generated,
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
        run(
            old_bank_monitor_tick,
            new_bank_monitor_tick,
            0x002a_dc10,
            64,
            &|c, r, seed| {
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
            },
        );
    }

    // --- Audio_Rand. -------------------------------------------------------------------------

    /// Forwards to `BXrand` with no arguments and returns its result.
    #[test]
    fn audio_rand_boundary() {
        run(
            old_audio_rand,
            new_audio_rand,
            0x002a_df60,
            48,
            &|c, r, _seed| {
                put32(c, S_RAND_ANS, r.next_u32());
                set_args(c, &[]);
            },
        );
    }

    // --- PATH_GetTrackData. ------------------------------------------------------------------

    /// Reads `pathxSND_players[slot]` for slots in and beyond the table; result stored from v0.
    #[test]
    fn path_get_track_data_boundary() {
        run(
            old_path_get_track_data,
            new_path_get_track_data,
            0x002a_dfb0,
            48,
            &|c, r, seed| {
                fill(c, r, PATH_PLAYERS, 0x100);
                let slot = match seed % 4 {
                    0 => 0,
                    1 => 23,
                    2 => 24,
                    _ => r.next_u32() % 256,
                };
                set_args(c, &[slot]);
            },
        );
    }

    // --- PATH_PlatShutdown. ------------------------------------------------------------------

    /// Branches: sync callback absent (no calls, globals unchanged) or present (remove 100 Hz
    /// client, delete sync task, clear both globals).
    #[test]
    fn path_plat_shutdown_boundary() {
        run(
            ssx3_ee::s08::f_002ae100__generated,
            a_path_plat_shutdown,
            0x002a_e100,
            48,
            &|c, r, seed| {
                let present = seed % 3 != 0;
                put32(
                    c,
                    GAME_GP + GP_SYNC_CALLBACK,
                    if present { r.next_u32() | 1 } else { 0 },
                );
                put32(c, GAME_GP + GP_TIMER_CLIENT, r.next_u32());
                set_args(c, &[]);
            },
        );
    }

    // --- PATH_PlatTrackInit. -----------------------------------------------------------------

    /// `memset(this, 0, 0x70)` then the -1 defaults and the dirty flag; returns 1.
    #[test]
    fn path_plat_track_init_boundary() {
        run(
            old_path_plat_track_init,
            new_path_plat_track_init,
            0x002a_e138,
            48,
            &|c, r, seed| {
                let this = DATA + 0x20000 + (seed % 8) as u32 * 0x80;
                fill(c, r, this, 0x70 / 4);
                set_args(c, &[this]);
            },
        );
    }

    // --- PATH_PlatRemoveTrackSlot. -----------------------------------------------------------

    /// Clears every player-table entry equal to the pointer; other entries stay.
    #[test]
    fn path_plat_remove_track_slot_boundary() {
        run(
            ssx3_ee::s08::f_002ae188__generated,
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
            old_path_plat_find_free_track_slot,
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
            old_path_plat_bank_slot_init,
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
            old_path_plat_find_bank_slot,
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
        run(
            old_path_plat_add_bank,
            new_path_plat_add_bank,
            0x002a_e298,
            64,
            &|c, r, seed| {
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
            },
        );
    }

    // --- PATH_PlatRemoveBank. ----------------------------------------------------------------

    /// Branches: no matching record (-1), matching record with negative handle (no remove call),
    /// matching record with a handle (remove call and record cleared), returns 0.
    #[test]
    fn path_plat_remove_bank_boundary() {
        run(
            old_path_plat_remove_bank,
            new_path_plat_remove_bank,
            0x002a_e328,
            64,
            &|c, r, seed| {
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
            },
        );
    }

    // --- PATH_PlatRemoveOldestBank. ----------------------------------------------------------

    /// Branches: no banks, only negative play times, one positive bank, several banks picking the
    /// smallest, equal play times keeping the earlier index, and all 24 records found. Returns 0
    /// or the remove result.
    #[test]
    fn path_plat_remove_oldest_bank_boundary() {
        run(
            old_path_plat_remove_oldest_bank,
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
            old_path_plat_calc_track_mem_size,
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
            old_path_plat_set_track_file,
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
            ssx3_ee::s08::f_002ae9f8__generated,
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
            old_path_plat_mark_track_dirty,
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

    /// The player slot addresses and request tables for a refresh fixture: slots 0..12 exercise
    /// bank and stream paths (see the setup below); the remaining slots stay null.
    #[test]
    fn path_plat_refresh_status_boundary() {
        run(
            ssx3_ee::s08::f_002aefa8__generated,
            a_path_plat_refresh_status,
            0x002a_efa8,
            120,
            &|c, r, seed| {
                let per = 0x200u32;
                let objs = DATA + 0x20000;
                let reqs_base = DATA + 0x24000;
                // Scripts.
                put32(c, S_INFO_COUNT, 1);
                put32(c, S_STREAM_RC, seed.wrapping_mul(0x9e37_79b9));
                put32(c, S_RFS_VOLUME, r.next_u32());
                put32(c, S_BANK_VOLUME_ANS, r.next_u32());
                put32(c, S_TIMER_POS, (r.next_u32() % 5000) + 1);
                put32(c, S_TIMER_NEG, 0xffff_ff00u32.wrapping_sub(seed & 0xff));
                let samples_pos = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                put32(c, S_SAMPLES_POS, samples_pos);
                let samples_neg = match seed % 4 {
                    0 => 0x8000_0000,
                    1 => 0xffff_ffff,
                    2 => 0xc000_0000,
                    _ => r.next_u32() | 0x8000_0000,
                };
                put32(c, S_SAMPLES_NEG, samples_neg);
                put32(
                    c,
                    S_RATE_POS,
                    match seed % 4 {
                        0 => 44100,
                        1 => 48000,
                        2 => (r.next_u32() % 65535) + 1,
                        _ => 65535,
                    },
                );
                // Request status table indexed by handle & 7.
                req_table_entry(c, 0, 1, 0, 0, 9);
                req_table_entry(c, 1, 0, 3, 12, 4);
                req_table_entry(c, 2, 3, 0, 0, 0);
                req_table_entry(c, 3, 2, 0, 0, 0);
                req_table_entry(c, 4, 2, 7, (-2i32) as u32, 5);
                req_table_entry(c, 5, 0, 7, 20, 5);
                req_table_entry(c, 6, 2, 9, 8, 7);
                req_table_entry(c, 7, 0, 0, 0, 0);
                for i in 0..24u32 {
                    put32(c, PATH_PLAYERS + 4 * i, 0);
                }
                for slot in 0..13u32 {
                    let p = objs + slot * per;
                    let reqs = reqs_base + slot * 0x40;
                    put32(c, PATH_PLAYERS + 4 * slot, p);
                    fill(c, r, p, 0x70 / 4);
                    fill(c, r, reqs, 0x10);
                    put32(c, p + PL_REQUESTS, reqs);
                    let (is_bank, handle, patch, count): (u8, u32, u32, i8) = match slot {
                        0 => (1u8, 0x21u32, 0xffff_ffffu32, 0i8),
                        1 => (1, 0x22, 5, 0),
                        2 => (1, 0x20, 5, 0),
                        3 => (1, 0x21, 5, 0),
                        4 => (1, 0x22, 5, 0),
                        5 => (1, 0x24, 5, 0),
                        6 => (1, 0x26, 5, 0),
                        7 => (0, 0x30, 0, 0),
                        8 => (0, 0x31, 0, -1),
                        9 => (0, 0x32, 0, 2),
                        10 => (0, 0x33, 0, 3),
                        11 => (0, 0x34, 0, 2),
                        _ => (0, 0x35, 0, 2),
                    };
                    put8(c, p + PL_IS_BANK, is_bank);
                    put8(c, p + PL_REQUEST_COUNT, count as u8);
                    put32(c, p + PL_HANDLE, handle);
                    put32(c, p + PL_PATCH, patch);
                    let reqs_list: &[(u32, u32)] = match slot {
                        0 => &[(100, 5)],
                        1 => &[(200, 0xffff_ffff)],
                        2 => &[(300, 0x100)],
                        3 => &[(400, 0x101)],
                        4 => &[(500, 0x102)],
                        5 => &[(600, 0x104)],
                        6 => &[(700, 0x106)],
                        9 => &[(800, 0xffff_ffff), (801, 0xffff_fffe)],
                        10 => &[(111, 0), (222, 1), (333, 2)],
                        11 => &[(444, 3), (555, 4)],
                        12 => &[(666, 5), (777, 6)],
                        _ => &[],
                    };
                    for (j, &(len, h)) in reqs_list.iter().enumerate() {
                        let q = reqs + (j as u32) * RQ_STRIDE;
                        put32(c, q + RQ_LENGTH, len);
                        put32(c, q + RQ_HANDLE, h);
                    }
                }
                let reset = match seed % 8 {
                    0 => 1u32,
                    1 => 0xffff_ffff,
                    _ => 0,
                };
                set_args(c, &[reset]);
            },
        );
    }
}
