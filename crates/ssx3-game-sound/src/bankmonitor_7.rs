//! `bankmonitor_7` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-7`):
//! `BankMonitor_ctor`, `BankMonitor_BaseCtor`, `BankMonitor_InstallTickCallback`,
//! `PATH_TrackSubmitQueue` and `SpeechBank_Load`.
//!
//! The `BankMonitor`/`cMonitor` objects stay in guest RAM at their addresses and layouts, through
//! the named offsets below (the vbase pointer at `+0`, `cSndPlayOpts::_vb$9cSoundSys`, a typed
//! word read and written through `vbase`/`set_vbase`; counters, the 48 0x2c-byte timed callbacks at
//! `+0x98`, the vtable word at `+0x8d8`, the 64 0xc0-byte instances pointer at `+0x8ec`, and the
//! global `gMonitor` at `gp+0x688`). Calls to every other function stay `gcall`s by address so
//! the call logs match the generated bodies.
//!
//! The two constructors build a 0x20-byte vtable copy in lent stack of the old frame size
//! (`0x70` / `0x90`) at the old offset (`frame+0..frame+0x20`) and store the frame pointer into
//! the virtual base object's `+4`; the copied slot-1 delta is adjusted by the `this` offset
//! against the virtual base. This is the accepted stack-vtable-copy bridge (the typed code reads
//! the four quadwords from `.rodata` and fills the scratch frame itself).
//!
//! `PATH_TrackSubmitQueue` takes the master track's position from [`beat_pos`] and
//! [`repeat_count`] as values, and reads and writes the track typed
//! (`ssx3_game_base::pathfinder::PathTrack`); its name stays guest bytes, which the platform queue
//! reads by pointer. `SpeechBank_Load` formats the file name in Rust and lends it on the
//! stack to the two file calls.
//!
//! Floats: none computed here. Not reproduced on purpose: cycle charges, guest stack frames and
//! saved registers (apart from the two vtable-copy scratch frames), and stale argument registers
//! for callees that ignore them. Kernel services: none.

use crate::abi::{arg64, divu, ret, set_ret};
use crate::bankmonitor_17::{BeatPos, beat_pos, repeat_count};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::guest_call::{call_words, put_bytes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{BANK_MONITOR, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::pathfinder::{read_track, with_track};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest state and offsets. ------------------------------------------------------------------

/// The vtable blocks copied into the stack scratch frames (`.rodata`) and the object vtable
/// words written by the constructors.
const VT_MONITOR_SOUND_SYS: u32 = 0x0048_3bc0;
const VT_BANK_MONITOR: u32 = 0x0048_3b88;
const VT_MONITOR_BASE: u32 = 0x0048_3b48;
const VT_MONITOR: u32 = 0x0048_3ba8;
const STR_BANK_MONITOR_INSTANCE: u32 = 0x0048_3238;
const OPERATOR_NEW_SIZE: u32 = 0x3010;

/// `cMonitor` (`BankMonitor_BaseCtor`): the virtual base pointer (`+0`), counters (`+0x88`,
/// `+0x8c`, `+0x90`), the 48 timed callbacks (`+0x98`, 0x2c bytes each), the vtable word
/// (`+0x8d8`), and the embedded `cSoundSys` virtual base at `+0x8dc`.
const BASE_VBASE: u32 = 0x8dc;
const BASE_VTABLE: u32 = 0x8d8;
const BASE_SLOTS: u32 = 0x98;
const BASE_SLOT_SIZE: u32 = 0x2c;
const BASE_SLOT_COUNT: u32 = 48;

/// `cBankMonitor`: the virtual base pointer (`+0`), re-entry count (`+0x8dc`), Doppler and
/// positional enables (`+0x8e0`, `+0x8e4`), vtable word (`+0x8d8`), the instance array pointer
/// (`+0x8ec`), the 64-byte instance count header, and the embedded `cSoundSys` base at `+0x8f0`.
const BANK_VBASE: u32 = 0x8f0;
const BANK_INSTANCE_SIZE: u32 = 0xc0;
const BANK_INSTANCE_COUNT: u32 = 64;
const BANK_INSTANCE_COUNT_HEADER: u32 = 0x40;

/// The global `gMonitor` pointer at `gp+0x688`.
const G_MONITOR_GP: u32 = 0x688;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The not-in-charge stack vtable copy shared by both constructors: copy four quadwords from
/// `source` into the scratch `frame`, point the object's vtable at it, and fix up the copied
/// slot-1 delta (`lhu(source + 8)`) with the `this` offset from the virtual base.
fn copy_vtable_to_stack(c: &mut Cpu, this: u32, frame: u32, source: u32, vbase_offset: u32) {
    let w0 = c.ld(source);
    let w1 = c.ld(source.wrapping_add(8));
    let w2 = c.ld(source.wrapping_add(0x10));
    let w3 = c.ld(source.wrapping_add(0x18));
    let obj = vbase(c, this);
    c.sd(frame.wrapping_add(8), w1);
    c.sd(frame.wrapping_add(0x10), w2);
    c.sd(frame, w0);
    c.sd(frame.wrapping_add(0x18), w3);
    wr32(c, obj.wrapping_add(4), frame);
    let delta_slot = c.lhu(source.wrapping_add(8)) as u32;
    let obj = vbase(c, this);
    let base = obj.wrapping_sub(vbase_offset);
    let adjustment = this.wrapping_sub(base);
    let adjusted = delta_slot.wrapping_add(adjustment);
    c.sh(frame.wrapping_add(8), adjusted as u64);
}

// --- Constructors and tick callback. -----------------------------------------------------------

/// `cMonitor* cMonitor_cMonitor(cMonitor* self, int inchrg, int heap)` (0x2ad9c8): when `inchrg`
/// is nonzero, store the embedded virtual base pointer (`self + 0x8dc`) and construct the sound
/// manager reference (`SoundManagerRef_ctor`); construct the play params (`SndPlayParams_ctor`,
/// `(self, 0, heap)`); write the sound-sys vtable word into the virtual base (`+4`), or for a
/// derived (not-in-charge) construction put the adjusted stack copy there; clear the counters,
/// write the monitor vtable, initialise the 48 0x2c-byte timed callbacks and record `gMonitor`;
/// returns `self`.
pub fn bank_monitor_base_ctor(c: &mut Cpu, this: u32, inchrg: u64, heap: u32) -> R<u32> {
    // The old frame, for the vtable copy whose address the virtual base keeps.
    lend(c, 0x70, |c, frame| -> R<u32> {
        if inchrg != 0 {
            let sound_sys = this.wrapping_add(BASE_VBASE);
            set_vbase(c, this, sound_sys);
            crate::streamsys::call_sound_manager_ref_ctor(c, sound_sys, heap)?;
        }
        crate::ps2soundman::call_snd_play_params_ctor(c, this, 0, heap)?;
        let obj = vbase(c, this);
        wr32(c, obj.wrapping_add(4), VT_MONITOR_SOUND_SYS);
        if inchrg == 0 {
            copy_vtable_to_stack(c, this, frame, VT_MONITOR_SOUND_SYS, BASE_VBASE);
        }
        with_audio_base(c, this, BANK_MONITOR, |a| {
            a.monitor_counter = 0;
            a.monitor_last_counter = 0;
        });
        wr32(c, this.wrapping_add(BASE_VTABLE), VT_MONITOR);
        with_audio_base(c, this, BANK_MONITOR, |a| a.monitor_re_entry_check = 0);
        let mut slot = this.wrapping_add(BASE_SLOTS);
        for _ in 0..BASE_SLOT_COUNT {
            crate::bankmonitor::call_bank_monitor_timer_init(c, slot)?;
            slot = slot.wrapping_add(BASE_SLOT_SIZE);
        }
        let gp = c.g[GP][0] as u32;
        wr32(c, gp.wrapping_add(G_MONITOR_GP), this);
        Ok(this)
    })
}

/// `cBankMonitor* cBankMonitor_cBankMonitor(int audioMode)` actually
/// `(cBankMonitor* self, int inchrg, int heap)` (0x2acd08): when `inchrg` is nonzero, store the
/// embedded virtual base pointer (`self + 0x8f0`) and construct the sound manager reference;
/// call `BankMonitor_BaseCtor(self, 0, heap)`; write the bank-monitor vtable word into the
/// virtual base (`+4`) (or the adjusted stack copy for a derived construction); clear the
/// re-entry count, set the Doppler/positional enables and the monitor vtable; allocate the
/// 64-instance array (`operator_new_named(0x3010, "BankMonitorInstance")`), store its 0x40
/// count header, construct all 64 0xc0-byte instances and store the array pointer (`+0x10` of
/// the allocation) at `self + 0x8ec`; returns `self`.
pub fn bank_monitor_ctor(c: &mut Cpu, this: u32, inchrg: u64, heap: u32) -> R<u32> {
    // The old frame, for the vtable copy whose address the virtual base keeps.
    lend(c, 0x90, |c, frame| -> R<u32> {
        if inchrg != 0 {
            let sound_sys = this.wrapping_add(BANK_VBASE);
            set_vbase(c, this, sound_sys);
            crate::streamsys::call_sound_manager_ref_ctor(c, sound_sys, heap)?;
        }
        call_bank_monitor_base_ctor(c, this, 0, heap)?;
        let obj = vbase(c, this);
        wr32(c, obj.wrapping_add(4), VT_BANK_MONITOR);
        if inchrg == 0 {
            copy_vtable_to_stack(c, this, frame, VT_BANK_MONITOR, BANK_VBASE);
        }
        with_audio_base(c, this, BANK_MONITOR, |a| {
            a.bank_monitor_re_entry = 0;
            a.bank_monitor_positional_enable = 1;
            a.bank_monitor_doppler_enable = 1;
        });
        wr32(c, this.wrapping_add(BASE_VTABLE), VT_MONITOR_BASE);
        let alloc = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            OPERATOR_NEW_SIZE,
            STR_BANK_MONITOR_INSTANCE,
            0,
            0,
        )?;
        wr32(c, alloc, BANK_INSTANCE_COUNT_HEADER);
        let base = alloc.wrapping_add(0x10);
        let mut slot = base;
        for _ in 0..BANK_INSTANCE_COUNT {
            crate::streamsys::call_bank_monitor_instance_ctor(c, slot)?;
            slot = slot.wrapping_add(BANK_INSTANCE_SIZE);
        }
        with_audio_base(c, this, BANK_MONITOR, |a| a.bank_monitor_instance = base);
        Ok(this)
    })
}

/// `void cMonitor::MONITOR_BeginMonitoring()` (0x2adbf0): register `cMonitor_Tick100Hz`
/// (`0x2ad998`) with the sound system's 100 Hz client list (`SNDSYS_add100hzclient`).
pub fn bank_monitor_install_tick_callback(c: &mut Cpu) -> R<()> {
    let _ = ssx3_game_sys::snd::call_add_tick_callback(c, 0x002a_d998)?;
    Ok(())
}

// --- PATH_TrackSubmitQueue. --------------------------------------------------------------------

const PATH_PLAT_GET_REQUEST_POSITION: u32 = 0x002a_eaa8;
const PATH_PLAT_QUEUE: u32 = 0x002a_e7a8;
#[cfg(test)]
const PATH_PLAT_GET_TRACK_VOLUME: u32 = 0x002a_f428;
const INT_TO_DOUBLE: u32 = 0x0041_2550;
const DOUBLE_MUL: u32 = 0x0041_1fd8;
const DOUBLE_TO_INT: u32 = 0x0041_2608;
/// The double 0.01.
const PERCENT: u32 = 0x0049_5b98;

const PATH_CURRENT_MAP: u32 = 0x0044_f420;
const PATH_TICK: u32 = 0x0044_f438;
/// When a track last queued a node in step with the master track.
const PATH_LAST_SYNC: u32 = 0x0044_f79c;

const MAP_MASTER: u32 = 0;
const MAP_NODES: u32 = 0x34;
const MAP_NODE_OFFSETS: u32 = 0x38;
const MAP_PATTERNS: u32 = 0x50;
const MAP_TRACKS: u32 = 0x58;
/// In the map's node data.
const NODE_COUNT: u32 = 0x12;

/// A node: its pattern, its grid (bits 20 to 23 rows, 24 to 27 beats in one), and a word with the
/// next node (bits 20 to 31) and how that starts ([`SYNC_BEAT`] and so on).
const NODE_GRID: u32 = 4;
const NODE_NEXT: u32 = 8;
const NODE_FLAGS: u32 = 0xc;
const NODE_PLAYED_BY_BEAT: u32 = 2;
const SYNC_MASK: u32 = 0x300;
const SYNC_BEAT: u32 = 0x100;
const SYNC_REPEAT: u32 = 0x200;
const SYNC_BAR: u32 = 0x300;

/// A PATH track's fields are typed (`ssx3_game_base::pathfinder::PathTrack`); the fixtures write
/// them at these offsets. Bits 4 to 8 of the flags: how often the node still plays, signed. Bits
/// 14 to 18 and 19 to 23: the size of the history and where its next entry goes.
#[cfg(test)]
const TRACK_FLAGS: u32 = 0x20;
const TRACK_PLAYS: u32 = 0x1f0;
/// Set for a track that plays in step with the master track (`PathTrack::streamed`).
#[cfg(test)]
const TRACK_IN_STEP: u32 = 0x2f;
#[cfg(test)]
const TRACK_NEXT_NODE: u32 = 0x30;
#[cfg(test)]
const TRACK_NODE: u32 = 0x36;
#[cfg(test)]
const TRACK_LENGTH_MS: u32 = 0x40;
#[cfg(test)]
const TRACK_START_TICK: u32 = 0x4c;
/// The track's name (guest bytes, handed to the platform queue by pointer).
const TRACK_NAME: u32 = 0x5c;
#[cfg(test)]
const TRACK_HISTORY: u32 = 0xfc;
/// Not to be queued before this tick, unless 0 (`PathTrack::retry_tick`).
#[cfg(test)]
const TRACK_RETRY_TICK: u32 = 0x10c;

/// The track must be submitted again later.
const BUSY: i32 = -9999;
/// How early, in milliseconds, a track may be queued before its retry tick.
const RETRY_LEAD_MS: u32 = 5;

/// `int PATH_TrackSubmitQueue(PATHTrack* track)` (0x3d41a8): queues the node that `track` is in
/// with the platform track, in step with the map's master track if it is to be, and notes it in
/// the track's history. A track without a node stops. Returns the queued handle, negative on
/// failure and [`BUSY`] when it is too early.
pub fn path_track_submit_queue(c: &mut Cpu, track: u64) -> R<i32> {
    submit_queue(c, track)
}

/// Bits 4 to 8 of a track's flags.
fn plays_of(flags: u32) -> i32 {
    (flags << 23) as i32 >> 27
}

fn with_plays(flags: u32, plays: i32) -> u32 {
    flags & !TRACK_PLAYS | (plays as u32 & 0x1f) << 4
}

fn node_record(c: &mut Cpu, node: u32) -> u32 {
    let map = rd32(c, PATH_CURRENT_MAP);
    let offsets = rd32(c, map.wrapping_add(MAP_NODE_OFFSETS));
    let offset = c.lh(offsets.wrapping_add(node.wrapping_shl(1))) as u32;
    rd32(c, map.wrapping_add(MAP_NODES)).wrapping_add(offset.wrapping_shl(2))
}

/// The two words of pattern `pattern`, from 1: its sound and its length in milliseconds.
fn pattern_word(c: &mut Cpu, pattern: u32, word: u32) -> u32 {
    let map = rd32(c, PATH_CURRENT_MAP);
    let patterns = rd32(c, map.wrapping_add(MAP_PATTERNS));
    let at = patterns.wrapping_add(pattern.wrapping_sub(1).wrapping_shl(3));
    rd32(c, at.wrapping_add(4 * word))
}

fn submit_queue(c: &mut Cpu, track_register: u64) -> R<i32> {
    let track = track_register as u32;
    let map = rd32(c, PATH_CURRENT_MAP);
    let master = rd32(c, map.wrapping_add(MAP_MASTER));
    let master = if (master as i32) < 0 {
        0
    } else {
        let tracks = map.wrapping_add(MAP_TRACKS);
        rd32(c, tracks.wrapping_add(master.wrapping_shl(2)))
    };
    if read_track(c, track, |t| t.node) < 0 {
        with_track(c, track, |t| {
            t.header = 0;
            t.node = -1;
            t.flags = with_plays(t.flags, 0);
            t.active = u32::MAX;
        });
        return Ok(0);
    }

    let queued_ms = queued_time(c, track)?;
    let node = node_of(c, track) as u32;
    let record = node_record(c, node);
    let mut in_step = read_track(c, track, |t| t.streamed) != 0;
    let mut starts = false;
    let mut counted = None;
    if in_step {
        if plays_of(read_track(c, track, |t| t.flags)) <= 0 {
            let (plays, position) = repeat_count(c, record, master)?;
            let plays = (plays << 27) as i32 >> 27;
            with_track(c, track, |t| t.flags = with_plays(t.flags, plays.max(1)));
            counted = Some((plays, MasterBeat::new(position.as_ref())));
        }
    } else {
        if queued_ms <= 0 {
            starts = true;
            if read_track(c, track, |t| t.stop_at) == 0 {
                let tick = rd32(c, PATH_TICK);
                with_track(c, track, |t| t.stop_at = tick);
            }
        }
        with_track(c, track, |t| t.flags |= TRACK_PLAYS);
    }

    let history_plays = plays_of(read_track(c, track, |t| t.flags));
    let volume = track_volume(c, track)?;
    let next = rd32(c, record.wrapping_add(NODE_NEXT)) >> 20;
    let next = node_record(c, next);
    with_track(c, track, |t| t.header = next);
    let pattern = c.lh(record) as u32;
    let length = pattern_word(c, pattern, 1);
    with_track(c, track, |t| {
        t.play_ms = length;
        t.row_ms = length;
    });
    let node = node_of(c, track);
    let request = Request {
        starts,
        sound: node_sound(c, node),
        volume,
    };

    in_step = read_track(c, track, |t| t.streamed) != 0;
    if in_step && master != 0 && sx(master) != track_register && sync_of(c, track) != 0 {
        let row = rd32(c, record.wrapping_add(NODE_GRID)) >> 20 & 0xf;
        if row != 0 {
            with_track(c, track, |t| t.row_ms /= row);
        }
        let grid = rd32(c, record.wrapping_add(NODE_GRID));
        let (rows, beats) = (grid >> 20 & 0xf, grid >> 24 & 0xf);
        if beats != 0 {
            let length = read_track(c, track, |t| t.play_ms);
            let (beat_ms, _) = divu(c, length, rows * beats);
            with_track(c, track, |t| t.play_ms = beat_ms);
        }
        if !set_sync_tick(c, track, master, counted)? {
            return Ok(BUSY);
        }
        let since = rd32(c, PATH_TICK).wrapping_sub(rd32(c, PATH_LAST_SYNC));
        if since < read_track(c, track, |t| t.play_ms) >> 1 {
            with_track(c, track, |t| t.stop_at = 0);
        } else {
            queue(c, track, &request)?;
            let tick = rd32(c, PATH_TICK);
            wr32(c, PATH_LAST_SYNC, tick);
            with_track(c, track, |t| t.stop_at = 0);
            let flags = read_track(c, track, |t| t.flags);
            let plays = plays_of(flags);
            let grid = rd32(c, record.wrapping_add(NODE_GRID));
            let more = plays < ((grid >> 20 & 0xf) * (grid >> 24 & 0xf)) as i32
                && rd32(c, record.wrapping_add(NODE_FLAGS)) & NODE_PLAYED_BY_BEAT != 0;
            let plays = if more { plays + 1 } else { 0 };
            with_track(c, track, |t| t.flags = with_plays(flags, plays));
        }
    } else {
        if in_step {
            with_track(c, track, |t| t.deadline = 0);
        }
        queue(c, track, &request)?;
        if in_step {
            with_track(c, track, |t| t.stop_at = 0);
        }
    }

    let handle = read_track(c, track, |t| t.active);
    if handle as i32 >= 0 {
        add_to_history(c, track, handle, history_plays);
    }
    Ok(read_track(c, track, |t| t.active) as i32)
}

/// How long the platform track's requests still play, as many as the track's history holds.
fn queued_time(c: &mut Cpu, track: u32) -> R<i32> {
    let requests = |c: &mut Cpu| read_track(c, track, |t| t.flags) >> 14 & 0x1f;
    let mut total = 0i32;
    let mut request = 0;
    if requests(c) == 0 {
        return Ok(0);
    }
    loop {
        let handle = sx(read_track(c, track, |t| t.handle));
        let ms = call_words(c, PATH_PLAT_GET_REQUEST_POSITION, &[handle, request.into()])?;
        if ms as i64 >= 0 {
            total = total.wrapping_add(ms as i32);
        }
        request += 1;
        if request >= requests(c) {
            return Ok(total);
        }
        if event_due(c) {
            deliver_event_here(c, 0x003d_4228);
        }
    }
}

/// The track's level in percent of its volume, or the platform track's volume if that is negative.
fn track_volume(c: &mut Cpu, track: u32) -> R<u32> {
    let volume = read_track(c, track, |t| t.volume as i8 as i64 as u64);
    let volume = call_words(c, INT_TO_DOUBLE, &[volume])?;
    let percent = c.ld(PERCENT);
    let scale = call_words(c, DOUBLE_MUL, &[volume, percent])?;
    let level = read_track(c, track, |t| t.scale as i64 as u64);
    let level = call_words(c, INT_TO_DOUBLE, &[level])?;
    let volume = call_words(c, DOUBLE_MUL, &[scale, level])?;
    let volume = call_words(c, DOUBLE_TO_INT, &[volume])?;
    if volume as i64 >= 0 {
        return Ok(volume as u32);
    }
    let handle = read_track(c, track, |t| t.handle);
    crate::bankmonitor_2::call_path_plat_get_track_volume(c, handle)
}

fn node_of(c: &mut Cpu, track: u32) -> i32 {
    read_track(c, track, |t| t.node).into()
}

/// The sound of a node's pattern, 0 without one.
fn node_sound(c: &mut Cpu, node: i32) -> u32 {
    let map = rd32(c, PATH_CURRENT_MAP);
    let nodes = rd32(c, map.wrapping_add(MAP_NODES));
    if node < 0 || node >= c.lhu(nodes.wrapping_add(NODE_COUNT)) as i32 {
        return 0;
    }
    let record = node_record(c, node as u32);
    let pattern = c.lh(record) as i32;
    if pattern <= 0 {
        return 0;
    }
    pattern_word(c, pattern as u32, 0)
}

fn sync_of(c: &mut Cpu, track: u32) -> u32 {
    let next = read_track(c, track, |t| t.header);
    rd32(c, next.wrapping_add(NODE_NEXT)) & SYNC_MASK
}

/// What a track in step needs of the master's position.
#[derive(Clone, Copy)]
struct MasterBeat {
    beat_ms: u32,
    to_beat_ms: u32,
}

impl MasterBeat {
    /// Without a position the game takes 0 and -1 where it asks for one itself; where it goes by
    /// what the repeat count left on its stack, and that did not ask, it reads stale words. They
    /// are 0 and -1 here.
    const UNKNOWN: Self = Self {
        beat_ms: 0,
        to_beat_ms: u32::MAX,
    };

    fn new(position: Option<&BeatPos>) -> Self {
        position.map_or(Self::UNKNOWN, |position| Self {
            beat_ms: position.beat_ms,
            to_beat_ms: position.to_beat_ms,
        })
    }

    fn of(c: &mut Cpu, master: u32) -> R<Self> {
        let position = beat_pos(c, master)?;
        Ok(Self::new(
            Some(&position).filter(|position| position.beat >= 0),
        ))
    }

    /// The time to the next beat, or to the one after if less than half of `beat_ms` is left.
    fn to_beat_after(self, beat_ms: u32) -> u32 {
        if (beat_ms as i32) / 2 < self.to_beat_ms as i32 {
            self.to_beat_ms
        } else {
            self.to_beat_ms.wrapping_add(self.beat_ms)
        }
    }
}

/// Sets the tick at which the track starts in step with the master, or returns false if it must be
/// submitted again later. `counted` is the repeat count of the node, if the track has just got it,
/// and the position it is from.
fn set_sync_tick(
    c: &mut Cpu,
    track: u32,
    master: u32,
    counted: Option<(i32, MasterBeat)>,
) -> R<bool> {
    let wait_ms = if let Some((plays, beat)) = counted {
        match sync_of(c, track) {
            SYNC_BEAT | SYNC_BAR => {
                let tick = beat.to_beat_ms.wrapping_add(rd32(c, PATH_TICK));
                with_track(c, track, |t| {
                    t.deadline = 0;
                    t.retry_tick = tick - tick % 10;
                });
                return Ok(false);
            }
            SYNC_REPEAT if plays < 0 => {
                let beats_ms = beat.beat_ms.wrapping_mul(plays.unsigned_abs());
                beat.to_beat_ms.wrapping_add(beats_ms)
            }
            SYNC_REPEAT => beat.to_beat_ms,
            _ => return Ok(true),
        }
    } else {
        let retry = read_track(c, track, |t| t.retry_tick);
        if retry != 0 {
            if retry >= rd32(c, PATH_TICK).wrapping_add(RETRY_LEAD_MS) {
                return Ok(false);
            }
            with_track(c, track, |t| t.retry_tick = 0);
            let beat = MasterBeat::of(c, master)?;
            beat.to_beat_after(beat.beat_ms)
        } else {
            let beat = MasterBeat::of(c, master)?;
            let length = read_track(c, track, |t| t.play_ms);
            beat.to_beat_after(length)
        }
    };
    let tick = rd32(c, PATH_TICK);
    with_track(c, track, |t| t.deadline = tick.wrapping_add(wait_ms));
    Ok(true)
}

/// What the platform track gets besides what is in the track.
struct Request {
    starts: bool,
    sound: u32,
    volume: u32,
}

fn queue(c: &mut Cpu, track: u32, request: &Request) -> R<()> {
    let (flags, handle, play_ms) = read_track(c, track, |t| (t.flags, t.handle, t.play_ms));
    // The name stays guest bytes: the platform queue reads it by pointer.
    let args = [
        sx(handle),
        if request.starts { u64::MAX } else { 0 },
        sx(track.wrapping_add(TRACK_NAME)),
        sx(request.sound),
        sx(play_ms),
        request.volume as i8 as u64,
        plays_of(flags) as u64,
        0,
    ];
    let handle = call_words(c, PATH_PLAT_QUEUE, &args)?;
    with_track(c, track, |t| t.active = handle as u32);
    Ok(())
}

/// Notes in the track's history that `handle` plays its node.
fn add_to_history(c: &mut Cpu, track: u32, handle: u32, plays: i32) {
    let (flags, history) = read_track(c, track, |t| (t.flags, t.req_table));
    let index = flags >> 19 & 0x1f;
    let entry = history.wrapping_add(0x10 * index);
    let node = node_of(c, track) as u32;
    let record = node_record(c, node);
    let pattern = c.lh(record) as u32;
    let length = pattern_word(c, pattern, 1);
    for (at, word) in (0..).step_by(4).zip([node, length, plays as u32, handle]) {
        wr32(c, entry.wrapping_add(at), word);
    }
    with_track(c, track, |t| {
        let next = (t.flags >> 19).wrapping_add(1) & 0x1f;
        let next = if next < (t.flags >> 14 & 0x1f) {
            next
        } else {
            0
        };
        t.flags = t.flags & !(0x1f << 19) | next << 19;
    });
}

// --- SpeechBank_Load. --------------------------------------------------------------------------

const PATH_EXISTS: u32 = 0x0031_7f38;
const LOAD_FILE_EX: u32 = 0x003e_18c8;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const SPEECH_BANK_CTOR: u32 = 0x002a_f8e0;
const SPCH_ADD_BANK: u32 = 0x003d_69f0;
const STRCPY: u32 = 0x0041_66f4;
const STRRCHR: u32 = 0x0041_acc0;

/// `"%s.hdr"` and `"SpeechBank"`.
const HDR_FORMAT: u32 = 0x004a_37c0;
const STR_SPEECH_BANK: u32 = 0x0048_32b0;
/// The game's buffer for the file name; its saved registers follow.
const HDR_NAME_SIZE: usize = 0x50;

const SPEECH_BANK_SIZE: u64 = 0x4c;
const SB_NAME: u32 = 4;
/// The part of the name after its last backslash.
const SB_BASE_NAME: u32 = 0x40;
/// The bank's place for the name that [`speech_bank_load`] gets.
pub(crate) const SPEECH_BANK_NAME_SIZE: usize = (SB_BASE_NAME - SB_NAME) as usize;
const SB_DATA: u32 = 0x44;
/// Whether the bank loaded the data itself.
const SB_OWNS_DATA: u32 = 0x48;

/// `SpeechBank* SpeechBank_Load(const char* name, int, void* data)` (0x2af960): a speech bank over
/// `data`, or over the file `name` + ".hdr" if that is null. Null if the file does not exist.
pub fn speech_bank_load(c: &mut Cpu, name: u64, data: u64) -> R<u64> {
    let bytes = sprintf_guest_format(c, HDR_FORMAT, &[Arg::GuestStr(name as u32)]);
    if bytes.len() >= HDR_NAME_SIZE {
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, "SpeechBank_Load: the file name overruns its buffer");
        return Err(Unwound);
    }
    let mut contents = data;
    if data == 0 {
        // The file name, which `PATH_Exists` and `LoadFileEx` read.
        let loaded = lend(c, HDR_NAME_SIZE as u32, |c, path| -> R<Option<u64>> {
            put_bytes(c, path, &bytes);
            let path = sx(path);
            if call_words(c, PATH_EXISTS, &[path])? == 0 {
                return Ok(None);
            }
            call_words(c, LOAD_FILE_EX, &[path, 0]).map(Some)
        })?;
        match loaded {
            Some(loaded) => contents = loaded,
            None => return Ok(0),
        }
    }
    let bank = [SPEECH_BANK_SIZE, STR_SPEECH_BANK.into(), 0, 0];
    let bank = call_words(c, MEM_MAN_ALLOC, &bank)?;
    let bank = call_words(c, SPEECH_BANK_CTOR, &[bank])?;
    let at = |offset: u32| (bank as u32).wrapping_add(offset);
    wr32(c, at(SB_OWNS_DATA), (data == 0).into());
    wr32(c, at(SB_DATA), contents as u32);
    let handle = call_words(c, SPCH_ADD_BANK, &[contents])?;
    wr32(c, at(0), handle as u32);
    let own_name = at(SB_NAME);
    call_words(c, STRCPY, &[sx(own_name), name])?;
    let slash = call_words(c, STRRCHR, &[sx(own_name), b'\\'.into()])?;
    let base_name = if slash != 0 {
        (slash as u32).wrapping_add(1)
    } else {
        own_name
    };
    wr32(c, at(SB_BASE_NAME), base_name);
    Ok(bank)
}

// --- Register adapters. ------------------------------------------------------------------------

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

fn a_bank_monitor_ctor(c: &mut Cpu) {
    adapt(c, e_bank_monitor_ctor)
}

fn e_bank_monitor_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_monitor_ctor(c, a.w(0), a.d(1), a.w(2))?))
}

fn a_bank_monitor_base_ctor(c: &mut Cpu) {
    adapt(c, e_bank_monitor_base_ctor)
}

fn e_bank_monitor_base_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_monitor_base_ctor(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
    )?))
}

fn a_bank_monitor_install_tick_callback(c: &mut Cpu) {
    adapt(c, e_bank_monitor_install_tick_callback)
}

fn e_bank_monitor_install_tick_callback(c: &mut Cpu, _: &Args) -> Done {
    bank_monitor_install_tick_callback(c)?;
    Ok(Out::VOID)
}

fn a_path_track_submit_queue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_submit_queue(c, arg64(c, 0)).map(|handle| handle as u32);
    done_u32(c, ra, r);
}

fn a_speech_bank_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(bank) = speech_bank_load(c, arg64(c, 0), arg64(c, 2)) {
        c.g[RA][0] = ra;
        c.g[V0][0] = bank;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
/// BankMonitor_BaseCtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_base_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad9c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_base_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
    );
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
        let r = bank_monitor_base_ctor(c, x0, ssx3_ee_rt::cpu::sx(x1), x2);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackSubmitQueue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_submit_queue(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d41a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_submit_queue)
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
        let ra = c.g[RA][0];
        let r = path_track_submit_queue(c, ssx3_ee_rt::cpu::sx(x0)).map(|handle| handle as u32);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002acd08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
    );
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
        let r = bank_monitor_ctor(c, x0, ssx3_ee_rt::cpu::sx(x1), x2);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_InstallTickCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_install_tick_callback(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002adbf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_install_tick_callback)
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
        let r = bank_monitor_install_tick_callback(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechBank_Load called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_bank_load(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002af960;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_bank_load)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            0,
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if let Ok(bank) = speech_bank_load(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x2)) {
            c.g[RA][0] = ra;
            c.g[V0][0] = bank;
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_cd08, a_bank_monitor_ctor, "BankMonitor_ctor"),
    (
        0x002a_d9c8,
        a_bank_monitor_base_ctor,
        "BankMonitor_BaseCtor",
    ),
    (
        0x002a_dbf0,
        a_bank_monitor_install_tick_callback,
        "BankMonitor_InstallTickCallback",
    ),
    (
        0x003d_41a8,
        a_path_track_submit_queue,
        "PATH_TrackSubmitQueue",
    ),
    (0x002a_f960, a_speech_bank_load, "SpeechBank_Load"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use crate::driver_fakes::{self, OBJECT, OTHER, Row, Script, pick, rand64};
    use crate::path_fakes::{self, HISTORY, MAP, NODES, OTHER_TRACK, TRACK, node_at};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `bankmonitor_7`).
    const GATE: u32 = DATA + 0x21f0;
    const MAGIC: u32 = 0x5e20_0010;

    // Fixture controls, results and objects: DATA + 0x10000 .. 0x14000.
    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_COUNT: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 4;
    const OBJ: u32 = FIX + 0x1000;
    const VBASE: u32 = FIX + 0x2000;
    const NEWBUF: u32 = FIX + 0x3000;

    // The actual `.rodata` vtable words the two not-in-charge stack copies read.
    const VT_MONITOR_SOUND_SYS_WORDS: [u32; 8] = [
        0x0000_f724,
        0,
        0x0000_f724,
        0x002a_dac8,
        0,
        0x002a_df80,
        0,
        0,
    ];
    const VT_BANK_MONITOR_WORDS: [u32; 8] = [
        0x0000_f710,
        0,
        0x0000_f710,
        0x002a_ce40,
        0,
        0x002a_df80,
        0,
        0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn fill_bytes(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            c.bus.write32(at.wrapping_add(i), r.next_u32());
        }
    }

    fn write_words(c: &mut Cpu, at: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            put32(c, at.wrapping_add(4 * i as u32), *w);
        }
    }

    fn respond(c: &mut Cpu, answer: u32) {
        c.g[V0][0] = sx(answer);
        let n = c.bus.read32(CFG_COUNT);
        c.bus.write32(CFG_COUNT, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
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
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_sound_manager_ctor s08 OVERRIDE_002ADE88 f_002ade88__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0000 ^ n)
        };
        fake_snd_play_params_ctor s08 OVERRIDE_002A9350 f_002a9350__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0100 ^ n)
        };
        fake_timer_init s08 OVERRIDE_002AD848 f_002ad848__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0200 ^ n)
        };
        fake_base_ctor s08 OVERRIDE_002AD9C8 f_002ad9c8__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0300 ^ n)
        };
        fake_instance_ctor s08 OVERRIDE_002AB9E0 f_002ab9e0__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0400 ^ n)
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| respond(c, NEWBUF);
        fake_snd_add_tick s13 OVERRIDE_003B5910 f_003b5910__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0500 ^ n)
        };
    }

    fn common_fixture(c: &mut Cpu, seed: u32, salt: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        arm(c);
        c.bus.write32(CFG_COUNT, 0);
        c.bus.write32(CFG_UNWIND, u32::MAX);
        c.bus.write64(RESULT, 0);
        write_words(c, VT_MONITOR_SOUND_SYS, &VT_MONITOR_SOUND_SYS_WORDS);
        write_words(c, VT_BANK_MONITOR, &VT_BANK_MONITOR_WORDS);
        r
    }

    // Old/typed wrappers journal the returned v0 into RESULT (the boundary compares RAM).

    fn new_base_ctor(c: &mut Cpu) {
        a_bank_monitor_base_ctor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_ctor(c: &mut Cpu) {
        a_bank_monitor_ctor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_install_tick(c: &mut Cpu) {
        a_bank_monitor_install_tick_callback(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// The three `inchrg` forms: false, true, and high-word-only (whole-register nonzero check).
    fn inchrg_of(seed: u32, r: &mut Rng) -> u64 {
        match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            3 => 0xffff_ffff,
            4 => (r.next_u32() as u64) | 1,
            _ => 0,
        }
    }

    // --- BankMonitor_BaseCtor. -----------------------------------------------------------------
    // Branches: inchrg == 0 (stack vtable copy path) / nonzero with high word only / normal;
    // SoundManagerRef_ctor called only when in charge; SndPlayParams_ctor always; vtable store
    // before the stack copy; all 48 timer initialisations; unwind in SoundManagerRef_ctor,
    // SndPlayParams_ctor, early/middle/last timer init (normal return otherwise); heap zero and
    // nonzero. The loop's event-due back edge is not reached (native body charges no cycles).
    #[test]
    fn bank_monitor_base_ctor_boundary() {
        fakes::boundary(new_base_ctor, 128, &|c, seed| {
            let mut r = common_fixture(c, seed, 0x002a_d9c8);
            fill_bytes(c, &mut r, OBJ, 0x900);
            fill_bytes(c, &mut r, VBASE, 0x40);
            put32(c, OBJ, VBASE);
            let inchrg = inchrg_of(seed, &mut r);
            let heap = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
            let in_charge = inchrg != 0;
            let last_timer = if in_charge { 49 } else { 48 };
            let unwind = match (seed / 6) % 8 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 10,
                5 => last_timer,
                6 => 3,
                _ => 47,
            };
            c.bus.write32(CFG_UNWIND, unwind);
            // About half the seeds: the vbase word is a typed object before the ctor runs.
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                ssx3_game_base::vbase::adopt_vbase(c, OBJ);
            }
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = inchrg;
            c.g[A2][0] = sx(heap);
            c.g[RA][0] = sx(0x0012_3450);
            c.pc = 0x002a_d9c8;
        });
    }

    // --- BankMonitor_ctor. ---------------------------------------------------------------------
    // Branches: inchrg == 0 (stack vtable copy path) / nonzero with high word only / normal;
    // SoundManagerRef_ctor called only when in charge; BankMonitor_BaseCtor always; vtable store
    // and stack copy; operator_new_named allocation and its 0x40 header; all 64 instance
    // constructors with 0xc0 stride; unwind in SoundManagerRef_ctor, BaseCtor, operator_new_named,
    // early/middle/last instance ctor (normal return otherwise); heap zero and nonzero. The
    // loop's event-due back edge is not reached (native body charges no cycles).
    #[test]
    fn bank_monitor_ctor_boundary() {
        fakes::boundary(new_ctor, 128, &|c, seed| {
            let mut r = common_fixture(c, seed, 0x002a_cd08);
            fill_bytes(c, &mut r, OBJ, 0x900);
            fill_bytes(c, &mut r, VBASE, 0x40);
            put32(c, OBJ, VBASE);
            let inchrg = inchrg_of(seed, &mut r);
            let heap = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
            let in_charge = inchrg != 0;
            let first_inst = if in_charge { 3 } else { 2 };
            let last_inst = if in_charge { 66 } else { 65 };
            let unwind = match (seed / 6) % 8 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => first_inst + 10,
                5 => last_inst,
                6 => first_inst,
                _ => first_inst + 32,
            };
            c.bus.write32(CFG_UNWIND, unwind);
            // About half the seeds: the vbase word is a typed object before the ctor runs.
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                ssx3_game_base::vbase::adopt_vbase(c, OBJ);
            }
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = inchrg;
            c.g[A2][0] = sx(heap);
            c.g[RA][0] = sx(0x0012_3450);
            c.pc = 0x002a_cd08;
        });
    }

    // --- BankMonitor_InstallTickCallback. ------------------------------------------------------
    // Branches: callee returns normally; callee unwinds (propagated). The argument is always the
    // tick callback 0x2ad998.
    #[test]
    fn bank_monitor_install_tick_callback_boundary() {
        fakes::boundary(new_install_tick, 48, &|c, seed| {
            common_fixture(c, seed, 0x002a_dbf0);
            c.bus
                .write32(CFG_UNWIND, if seed % 3 == 0 { 0 } else { u32::MAX });
            c.g[RA][0] = sx(0x0012_3450);
            c.pc = 0x002a_dbf0;
        });
    }

    // --- PATH_TrackSubmitQueue. ----------------------------------------------------------------

    const TICK: [u32; 4] = [0, 1000, 0x7fff_fff0, u32::MAX - 2];

    /// A track in or out of step with a master that is missing, itself or another track in any
    /// state, with every way to start the next node.
    fn submit_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        path_fakes::map(c, r);
        path_fakes::player(c, r, s, 5, seed % path_fakes::PLAYER_SHAPES);
        put32(c, path_fakes::PLAYERS.start + 4 * 6, 0);
        path_fakes::track(c, r, TRACK, 6);
        path_fakes::track(c, r, OTHER_TRACK, 5);
        c.bus.write64(PERCENT, 0.01f64.to_bits());
        let slot = pick(r, &[3, 3, 3, 3, 0, u32::MAX]);
        put32(c, MAP + MAP_MASTER, slot);
        let master = pick(
            r,
            &[OTHER_TRACK, OTHER_TRACK, OTHER_TRACK, OTHER_TRACK, TRACK, 0],
        );
        for slot in [0, 3] {
            put32(c, MAP + MAP_TRACKS + 4 * slot, master);
        }
        let next = pick(r, &[0, 1, 1, 1]);
        put32(c, OTHER_TRACK + TRACK_NEXT_NODE, next);
        let count = pick(r, &[0, 8, NODE_COUNT_ALL, u16::MAX.into()]);
        c.bus.write16(NODES + NODE_COUNT, count as u16);
        if r.next_u32() % 12 == 0 {
            c.bus.write16(TRACK + TRACK_NODE, -3i16 as u16);
        }
        let node = u32::from(c.bus.read16(TRACK + TRACK_NODE)) % NODE_COUNT_ALL;
        let record = node_at(c, node);
        if r.next_u32() % 2 == 0 {
            let sync = pick(r, &[SYNC_BEAT, SYNC_REPEAT, SYNC_BAR]);
            for node in 0..NODE_COUNT_ALL {
                let at = node_at(c, node) + NODE_NEXT;
                let word = c.bus.read32(at) & !SYNC_MASK;
                put32(c, at, word | sync);
            }
        }
        if r.next_u32() % 8 == 0 {
            c.bus.write16(record, pick(r, &[0, u16::MAX]));
        }
        c.bus
            .write8(TRACK + TRACK_IN_STEP, pick(r, &[0, 1, 1, 0x80]));
        let history = pick(r, &[0, 1, 3, 31]);
        let index = r.next_u32() % 32;
        let flags = c.bus.read32(TRACK + TRACK_FLAGS) & 0xff00_3fff;
        put32(c, TRACK + TRACK_FLAGS, flags | history << 14 | index << 19);
        put32(c, TRACK + TRACK_HISTORY, HISTORY);
        fill(c, r, HISTORY, 0x80);
        let tick = pick(r, &TICK);
        put32(c, PATH_TICK, tick);
        let lead = pick(r, &[0, 0, 0, 1, 4, 5, 6]);
        let retry = if lead == 0 {
            0
        } else {
            tick.wrapping_add(lead)
        };
        put32(c, TRACK + TRACK_RETRY_TICK, retry);
        let start = pick(r, &[0, 77]);
        put32(c, TRACK + TRACK_START_TICK, start);
        let since = pick(r, &[0, 100, 4000, 0x7fff_ffff]);
        put32(c, PATH_LAST_SYNC, tick.wrapping_sub(since));

        let times: Vec<u64> = (0..32)
            .map(|_| pick(r, &[0, 0, 3, 100, 0xffff_ff00, -1i64 as u64, 1 << 63 | 5]))
            .collect();
        s.answers(PATH_PLAT_GET_REQUEST_POSITION, &times);
        s.always(
            DOUBLE_TO_INT,
            pick(r, &[50, 3, 0, 0x80, 1 << 32 | 5, u64::MAX]),
        );
        s.always(
            PATH_PLAT_QUEUE,
            pick(r, &[7, 3, 0, 0x7fff_ffff, -5i64 as u64]),
        );
        if r.next_u32() % 4 == 0 {
            let at = pick(r, &[TRACK_FLAGS, TRACK_IN_STEP & !3, TRACK_LENGTH_MS]);
            s.store_at(r.next_u32() % 40, TRACK + at, r.next_u32() & 0xff07_ffff);
        }
        // Where the repeat count did not ask for a position, the game goes by these: the length of
        // a beat and the time to the next.
        path_fakes::stale_word(c, 0xec, 0);
        path_fakes::stale_word(c, 0xe0, u32::MAX);
        c.g[A0][0] = driver_fakes::pointer(r, TRACK);
    }

    const NODE_COUNT_ALL: u32 = path_fakes::NODE_COUNT;

    #[test]
    fn path_track_submit_queue_boundary() {
        const A: u32 = INT_TO_DOUBLE;
        const B: u32 = DOUBLE_MUL;
        const C: u32 = INT_TO_DOUBLE;
        const D: u32 = DOUBLE_MUL;
        const E: u32 = DOUBLE_TO_INT;
        driver_fakes::check(Row {
            entry: 0x003d_41a8,
            table: TYPED,
            seeds: 6000,
            unwind_seeds: 200,
            fixture: submit_fixture,
            exits: &[
                (&[], Some(0)),
                (&[A, B, C, D, E, PATH_PLAT_QUEUE], Some(7)),
                (&[A, B, C, D, E, PATH_PLAT_QUEUE], Some(-5i64 as u64)),
                (&[A, B, C, D, E], Some(BUSY as i64 as u64)),
                (
                    &[
                        PATH_PLAT_GET_REQUEST_POSITION,
                        A,
                        B,
                        C,
                        D,
                        E,
                        PATH_PLAT_QUEUE,
                    ],
                    None,
                ),
                (
                    &[A, B, C, D, E, PATH_PLAT_GET_TRACK_VOLUME, PATH_PLAT_QUEUE],
                    None,
                ),
            ],
            kept: &[],
            watch: &[
                path_fakes::PLAYERS,
                path_fakes::GLOBALS,
                PATH_LAST_SYNC..PATH_LAST_SYNC + 4,
            ],
        });
    }

    // --- SpeechBank_Load. ----------------------------------------------------------------------

    /// A name of up to `HDR_NAME_SIZE - 5` characters.
    fn speech_bank_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        crate::difftest::elf_image(c);
        crate::difftest::put_c_str(c, HDR_FORMAT, "%s.hdr");
        fill(c, r, OBJECT, 0x20);
        let length = pick(r, &[0, 1, 9, HDR_NAME_SIZE as u32 - 5]);
        for i in 0..length {
            let byte = pick(r, b"ab%\\.");
            c.bus.write8(OTHER + i, byte);
        }
        c.bus.write8(OTHER + length, 0);
        for target in [PATH_EXISTS, LOAD_FILE_EX] {
            s.effect(target, |c, _| {
                let path = c.g[A0][0] as u32;
                let bytes = (path..).map(|at| u32::from(c.bus.read8(at)));
                let name: Vec<u32> = bytes.take_while(|&byte| byte != 0).collect();
                driver_fakes::record(name);
            });
        }
        s.always(PATH_EXISTS, pick(r, &[0, 1, 1 << 32]));
        s.always(MEM_MAN_ALLOC, rand64(r));
        s.always(SPEECH_BANK_CTOR, driver_fakes::pointer(r, OBJECT));
        let slash = rand64(r);
        s.always(STRRCHR, pick(r, &[0, sx(OBJECT + 9), 1 << 32, slash]));
        c.g[A0][0] = if seed % 16 == 0 {
            0
        } else {
            driver_fakes::pointer(r, OTHER)
        };
        c.g[A1][0] = rand64(r);
        let data = rand64(r);
        c.g[A2][0] = pick(r, &[0, 0, 1 << 32, data]);
    }

    #[test]
    fn speech_bank_load_boundary() {
        const A: u32 = MEM_MAN_ALLOC;
        const B: u32 = SPEECH_BANK_CTOR;
        const C: u32 = SPCH_ADD_BANK;
        const D: u32 = STRCPY;
        const E: u32 = STRRCHR;
        driver_fakes::check(Row {
            entry: 0x002a_f960,
            table: TYPED,
            seeds: 300,
            unwind_seeds: 24,
            fixture: speech_bank_fixture,
            exits: &[
                (&[PATH_EXISTS], Some(0)),
                (&[PATH_EXISTS, LOAD_FILE_EX, A, B, C, D, E], None),
                (&[A, B, C, D, E], None),
            ],
            kept: &[],
            watch: &[],
        });
    }

    #[test]
    #[should_panic(expected = "the file name overruns its buffer")]
    fn speech_bank_load_halts_on_a_long_name() {
        driver_fakes::run_typed(0x002a_f960, a_speech_bank_load, |c, _, _| {
            crate::difftest::elf_image(c);
            crate::difftest::put_c_str(c, HDR_FORMAT, "%s.hdr");
            for i in 0..HDR_NAME_SIZE as u32 - 4 {
                c.bus.write8(OTHER + i, b'a');
            }
            c.bus.write8(OTHER + HDR_NAME_SIZE as u32 - 4, 0);
            c.g[A0][0] = sx(OTHER);
            c.g[A2][0] = 0;
        });
    }
}
