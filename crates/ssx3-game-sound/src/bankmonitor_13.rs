//! `bankmonitor_13` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-13`): the PATH
//! add/close track pair, the empty music-playlist hook and MPF buffer getter, the bank monitor
//! destructors/count/FadeOut helpers, the PATH platform allocator/free wrappers, the platform
//! track position getter and the queued-handle lookup.
//!
//! The PATH globals and maps (`0x44f420` selected player, `0x44f42c` ready byte, `0x44f430`
//! busy word, the four 0x928-byte maps at `0x517610`, the platform track table at `0x4d3e98`),
//! the caller-provided track record (`+0..+0x110`), the bank monitor/nested sound-system objects
//! and the instance array stay in guest RAM at their addresses and layouts, through the named
//! offsets below because other areas are still register-level. Calls to every other function
//! stay `gcall`s by address so the call logs match the generated bodies' (same-unit calls
//! included, until the old bodies are deleted).
//!
//! `PATH_AddTrack` builds the record in the caller's `t2` memory: `sprintf` writes the track
//! name into the record's persistent `+0xdc` field (not stack scratch), the typed body
//! sanitises those bytes in place as the old body does, and the record is stored in the selected
//! map and passed on to `PATH_PlatAddTrack`. `PATH_StopTracks` reloads the selected-map pointer
//! after each `PATH_SelectMap` call and reads each map/track slot at the old points.
//!
//! The two destructors build their 0x20-byte not-in-charge vtable copy from `.rodata`
//! (`0x483b88`/`0x483bc0`) in a scratch frame of the old size (`0x70`/`0x90`) and store the
//! frame pointer into the virtual base object's `+4`; this is the accepted stack-vtable bridge.
//! `BankMonitor_FadeOutHandle` forwards all three incoming integer lanes to
//! `BankMonitor_FindInstance` and passes the incoming `f12` bits on to the fade call (the old
//! `f20` save/restore is bit-exact through `FpuF32`, no FPU arithmetic runs here).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the two vtable-copy scratch frames), the loops' event-due back-edge deliveries (native code
//! charges no cycles), stale argument registers for callees that ignore them, `v0` leftovers of
//! void functions, and the dead stack read of `PATH_AddTrack` at `sp+8` (its value is masked to
//! the constant `0xffff00ff` in the old body). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::sound_state::BankMonitorInstance;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{BANK_MONITOR, MUSIC_SYS, read_audio_base};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PATH_SELECT_MAP: u32 = 0x003d_5450;
const PATH_FIND_MAP: u32 = 0x003d_4bb0;
const PATH_COUNT_TRACKS: u32 = 0x003d_5330;
const PATH_SORT_MAPS: u32 = 0x003d_4c40;
const MEMSET: u32 = 0x0041_6210;
const STRCPY: u32 = 0x0041_66f4;
const STRLEN: u32 = 0x0041_6810;
const SPRINTF: u32 = 0x0041_7828;
const PATH_PLAT_INIT: u32 = 0x002a_e048;
const PATH_PLAT_ADD_TRACK: u32 = 0x002a_e4c0;
const PATH_PLAT_STOP_TRACK: u32 = 0x002a_e690;
const PATH_SND_SHUTDOWN: u32 = 0x002a_e100;
const PATH_PLAT_REFRESH_STATUS: u32 = 0x002a_efa8;
const BANK_MONITOR_INSTANCE_DTOR: u32 = 0x002a_ba18;
const BANK_MONITOR_BASE_DTOR: u32 = 0x002a_dac8;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const SOUND_MANAGER_REF_DTOR: u32 = 0x002a_dee8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const BANK_MONITOR_INSTANCE_POLL_FREE: u32 = 0x002a_bb80;
const BANK_MONITOR_TIMER_DTOR: u32 = 0x002a_d860;
const SND_PLAY_PARAMS_DTOR: u32 = 0x002a_97c0;
const SNDSYS_REMOVE_100_HZ_CLIENT: u32 = 0x003b_5948;
const BANK_MONITOR_FIND_INSTANCE: u32 = 0x002a_d550;
const BANK_MONITOR_INSTANCE_FADE_VOLUME: u32 = 0x002a_cb80;
const MEM_FREE: u32 = 0x0025_23a8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// PATH system state: the selected player pointer (`0x450000 - 0xbe0`), the ready byte
/// (`0x450000 - 0xbd4`), the byte read into the record at `+4` (`0x450000 - 0xbd2`), the busy /
/// selected-id word (`0x450000 - 0xbd0`), and the four 0x928-byte player/map records.
const PATH_SELECTED: u32 = 0x0044_f420;
const PATH_READY: u32 = 0x0044_f42c;
const PATH_DEBUG_BYTE: u32 = 0x0044_f42e;
const PATH_BUSY: u32 = 0x0044_f430;
const PATH_MAPS: u32 = 0x0051_7610;
const PATH_MAP_SIZE: u32 = 0x928;
const MAP_FLAGS: u32 = 0x30;
const MAP_DATA: u32 = 0x34;
const MAP_TRACKS: u32 = 0x58;
const MAP_FLUSH_WORD: u32 = 0xb8;
const TRACK_HANDLE: u32 = 0x54;

/// `PATH_AddTrack` record (`0x110` bytes) fields, built in the caller's `t2` buffer.
const REC_SLOT: u32 = 0x00;
const REC_MAP_BYTE: u32 = 0x01;
const REC_ZERO: u32 = 0x02;
const REC_FLAGS_BYTE: u32 = 0x04;
const REC_VOLUME: u32 = 0x0c;
const REC_DRY: u32 = 0x14;
const REC_SEND: u32 = 0x1c;
const REC_MASKED: u32 = 0x20;
const REC_PARAM: u32 = 0x24;
const REC_FIXED: u32 = 0x2c;
const REC_FX: u32 = 0x2e;
const REC_FLAG: u32 = 0x2f;
const REC_WORD34: u32 = 0x34;
const REC_WORD38: u32 = 0x38;
const REC_WORD3C: u32 = 0x3c;
const REC_RESULT: u32 = 0x54;
const REC_ACTIVE: u32 = 0x58;
const REC_NAME: u32 = 0x5c;
const REC_FMT: u32 = 0xdc;
const REC_NAME_END: u32 = 0xe7;
const REC_REQ_TABLE: u32 = 0xfc;
const REC_WORD100: u32 = 0x100;
const REC_SIZE: u32 = 0x110;
const TRACK_FORMAT: u32 = 0x0049_5b90;
const PATH_ALLOC_NAME: u32 = 0x0048_3288;

/// PATH platform player-slot table (`tPathPlayer*[24]`) and the player record bytes used here.
const PATH_PLAT_TRACKS: u32 = 0x004d_3e98;
const PLAT_DIRTY: u32 = 0x65;
const PLAT_REQUEST_COUNT: u32 = 0x66;
const PLAT_REQUESTS: u32 = 0x6c;
const PLAT_BUFFERED: u32 = 0x50;
const REQUEST_HANDLE: u32 = 0x04;
const REQUEST_POSITION: u32 = 0x08;

/// `BankMonitor` / `cMonitor` object layout and vtable tables (`.rodata`).
const MONITOR_VTABLE: u32 = 0x8d8;
/// `cBankMonitor::mBankMonitorInstance` (`SsxAudio::bank_monitor_instance`); the tests' fixtures
/// place it by offset.
#[cfg(test)]
const MONITOR_INSTANCES: u32 = 0x8ec;
const MONITOR_VBASE_OFFSET: u32 = 0x8f0;
const MONITOR_BASE_VBASE_OFFSET: u32 = 0x8dc;
const MONITOR_SLOTS_START: u32 = 0x98;
const MONITOR_SLOTS_END: u32 = 0x8d8;
const MONITOR_SLOT_SIZE: u32 = 0x2c;
const MONITOR_INSTANCE_SIZE: u32 = 0xc0;
const MONITOR_INSTANCE_HEADER: u32 = 0x10;
const MONITOR_G_MONITOR_GP: u32 = 0x688;
const TICK_CALLBACK: u32 = 0x002a_d998;
const VT_MONITOR_BASE: u32 = 0x0048_3b48;
const VT_BANK_MONITOR: u32 = 0x0048_3b88;
const VT_MONITOR: u32 = 0x0048_3ba8;
const VT_MONITOR_SOUND: u32 = 0x0048_3bc0;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// `mBankMonitorInstance` of the `cBankMonitor` at `this`: the array of its 64 instances.
fn monitor_instances(c: &mut Cpu, this: u32) -> u32 {
    read_audio_base(c, this, BANK_MONITOR, |a| a.bank_monitor_instance)
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn wr8(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restore `sp` when `f` succeeds (an
/// unwound callee leaves the frame lowered, as the old body does).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(frame);
    let result = f(c, frame);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// The not-in-charge stack vtable copy: copy four quadwords from `source` into the scratch
/// `frame`, point the virtual base object's `+4` at it, and fix the copied slot-1 delta with the
/// `this` offset from the base.
fn copy_vtable_to_stack(c: &mut Cpu, this: u32, frame: u32, source: u32, vbase_offset: u32) {
    let w0 = c.ld(source);
    let w1 = c.ld(source.wrapping_add(8));
    let w2 = c.ld(source.wrapping_add(0x10));
    let w3 = c.ld(source.wrapping_add(0x18));
    let obj = rd32(c, this);
    c.sd(frame.wrapping_add(8), w1);
    c.sd(frame.wrapping_add(0x10), w2);
    c.sd(frame, w0);
    c.sd(frame.wrapping_add(0x18), w3);
    wr32(c, obj.wrapping_add(4), frame);
    let delta_slot = c.lhu(source.wrapping_add(8)) as u32;
    let obj = rd32(c, this);
    let base = obj.wrapping_sub(vbase_offset);
    let adjustment = this.wrapping_sub(base);
    let adjusted = delta_slot.wrapping_add(adjustment);
    c.sh(frame.wrapping_add(8), adjusted as u64);
}

// --- PATH tracks. ------------------------------------------------------------------------------

/// `PATH_AddTrack` (0x003d25f0): check the path system is ready and idle, select the current
/// player, find the lowest free track bit of the id word (24 when none), build the 0x110-byte
/// track record in the caller's memory (`memset`, request table, name, upper-cased first byte
/// logic, sprintf format of the path tail with the id's top-nibble bit index, the in-place
/// alphanumeric name sanitisation), store the record in the selected map, start the platform
/// layer for the first track, hand the record to `PATH_PlatAddTrack` and clear the selection;
/// returns 0 or the negative error/slot result (-18 not ready/busy/selection, -13 slot taken).
#[allow(clippy::too_many_arguments)]
pub fn path_add_track(
    c: &mut Cpu,
    id: u32,
    name: u32,
    a2: u64,
    desc: u32,
    count: u32,
    max_chunks: u32,
    memory: u32,
    size: u32,
) -> R<i32> {
    if c.lbu(PATH_READY) == 0 {
        return Ok(-18);
    }
    if c.lw(PATH_BUSY) != 0 {
        return Ok(-18);
    }
    if gcall(c, PATH_SELECT_MAP, [0xffff_ffff])? == 0 {
        return Ok(-18);
    }

    // First zero bit of the low 24 bits of the id word (24 if every bit is set).
    let mut slot: u32 = 0;
    let mut test = ((id as i32) ^ 1) & 1;
    while test != 0 {
        slot = slot.wrapping_add(1);
        if slot >= 0x18 {
            break;
        }
        test = (((id as i32) >> (slot & 31)) ^ 1) & 1;
    }

    let s4 = id & 0xff00_0000;
    gcall(c, PATH_FIND_MAP, [s4])?;
    let map = rd32(c, PATH_SELECTED);
    let slot_off = slot.wrapping_shl(2);
    if rd32(c, map.wrapping_add(slot_off).wrapping_add(MAP_TRACKS)) != 0 {
        wr32(c, PATH_BUSY, 0);
        wr32(c, PATH_SELECTED, 0);
        return Ok(-13);
    }

    let s1 = memory;
    gcall(c, MEMSET, [s1, 0, REC_SIZE])?;
    let req_table = s1.wrapping_add(REC_SIZE);
    wr32(c, s1.wrapping_add(REC_REQ_TABLE), req_table);
    let req_bytes = count.wrapping_shl(4);
    let s3_after = req_table.wrapping_add(req_bytes);
    let a3 = s3_after.wrapping_sub(s1);
    let a3_pre = if (-1i64) < (a3 as i32 as i64) {
        a3
    } else {
        a3.wrapping_add(0x0f)
    };
    let a3_rounded = (((a3_pre as i32) >> 4) << 4) as u32;
    let a3_adj = a3.wrapping_sub(a3_rounded);
    let t0_ptr = s3_after.wrapping_add(0x10);
    let s3_final = t0_ptr.wrapping_sub(a3_adj);
    let size_adj = size.wrapping_sub(s3_final.wrapping_sub(s1));
    let table_ptr = rd32(c, s1.wrapping_add(REC_REQ_TABLE));
    gcall(c, MEMSET, [table_ptr, 0, req_bytes])?;

    let count_i = count as i32 as i64;
    if count_i > 0 {
        let mut i: u32 = 0;
        loop {
            let table = rd32(c, s1.wrapping_add(REC_REQ_TABLE));
            let at = i.wrapping_shl(4).wrapping_add(table);
            i = i.wrapping_add(1);
            wr32(c, at.wrapping_add(0xc), 0xffff_ffff);
            if !((i as i32 as i64) < count_i) {
                break;
            }
        }
    }

    let selected = rd32(c, PATH_SELECTED);
    let map_byte = c.lbu(selected.wrapping_add(0x2c)) as u8;
    let flags_byte = c.lbu(PATH_DEBUG_BYTE) as u8;
    let old20 = rd32(c, s1.wrapping_add(REC_MASKED));
    let new20 = (old20 & 0xfff8_3fff) | ((count & 0x1f) << 14);
    let t2 = (a2 & 0xffff) as u32;
    let a2_lt50 = (a2 as i64) < 50;

    wr8(c, s1.wrapping_add(REC_SLOT), slot as u8);
    wr8(c, s1.wrapping_add(REC_MAP_BYTE), map_byte);
    wr8(c, s1.wrapping_add(REC_ZERO), 0);
    wr8(c, s1.wrapping_add(REC_FLAGS_BYTE), flags_byte);
    wr32(c, s1.wrapping_add(REC_WORD34), 0xffff_00ff);
    wr8(c, s1.wrapping_add(REC_WORD34), 0x7f);
    wr32(c, s1.wrapping_add(REC_WORD38), 0xffff_00ff);
    wr32(c, s1.wrapping_add(REC_WORD3C), 0xffff_00ff);
    wr32(c, s1.wrapping_add(REC_PARAM), t2);
    wr32(c, s1.wrapping_add(REC_WORD100), 2);
    wr8(c, s1.wrapping_add(REC_VOLUME), 0xff);
    wr8(c, s1.wrapping_add(REC_VOLUME + 1), 0xff);
    wr8(c, s1.wrapping_add(REC_VOLUME + 2), 0xff);
    wr8(c, s1.wrapping_add(REC_DRY), 0xff);
    wr8(c, s1.wrapping_add(REC_DRY + 1), 0xff);
    wr8(c, s1.wrapping_add(REC_DRY + 2), 0xff);
    wr8(c, s1.wrapping_add(REC_SEND), 0xff);
    wr8(c, s1.wrapping_add(REC_SEND + 1), 0xff);
    wr16(c, s1.wrapping_add(REC_FIXED), 0xffff);
    wr8(c, s1.wrapping_add(REC_FX), 0xff);
    wr32(c, s1.wrapping_add(REC_MASKED), new20);
    if a2_lt50 {
        wr8(c, s1.wrapping_add(REC_FLAG), 1);
    } else {
        wr32(c, s1.wrapping_add(REC_MASKED), new20 | 0x1f0);
    }

    gcall(c, STRCPY, [s1.wrapping_add(REC_NAME), name])?;
    let len = gcall(c, STRLEN, [name])?;
    let s0 = name.wrapping_add(len);
    let mut cur = s0;
    if s0 >= name {
        let ch = c.lbu(s0) as u32;
        if ch != 0x5c && ch != 0x2f && ch != 0x3a {
            loop {
                cur = cur.wrapping_sub(1);
                if cur < name {
                    break;
                }
                let ch = c.lbu(cur) as u32;
                if ch == 0x5c || ch == 0x2f || ch == 0x3a {
                    break;
                }
            }
        }
    }

    let top = s4 >> 28;
    let mut fmt_index: u32 = 0;
    loop {
        let bit = (top >> fmt_index) & 1;
        if bit != 0 {
            break;
        }
        fmt_index = fmt_index.wrapping_add(1);
        if fmt_index >= 4 {
            break;
        }
    }
    let sep_arg = cur.wrapping_add(1);
    gcall(
        c,
        SPRINTF,
        [
            s1.wrapping_add(REC_FMT),
            TRACK_FORMAT,
            fmt_index.wrapping_add(1),
            sep_arg,
        ],
    )?;

    let mut p = s1.wrapping_add(REC_FMT + 1);
    let end = s1.wrapping_add(REC_REQ_TABLE);
    let limit = s1.wrapping_add(REC_FMT + 0x0c);
    let mut prev: u32 = 0x61;
    while p < end {
        let mut v0: u32 = 0;
        if prev != 0 {
            let b = c.lbu(p) as u32;
            if b != 0 {
                v0 = b | 0x20;
            }
        }
        prev = v0;
        let valid = prev.wrapping_sub(0x61) < 0x1a || prev.wrapping_sub(0x30) < 0x0a;
        if valid {
            p = p.wrapping_add(1);
        } else {
            prev = 0;
            if p < limit {
                c.sb(p, 0x20);
                p = p.wrapping_add(1);
            } else {
                c.sb(p, 0);
                break;
            }
        }
    }

    let selected_after = rd32(c, PATH_SELECTED);
    wr32(
        c,
        selected_after
            .wrapping_add(slot_off)
            .wrapping_add(MAP_TRACKS),
        s1,
    );
    let count_res = gcall(c, PATH_COUNT_TRACKS, [0x0f00_0000])?;
    if count_res == 1 {
        gcall(c, PATH_PLAT_INIT, [0x003d_54c8, 0x003d_54e8])?;
    }
    wr8(c, s1.wrapping_add(REC_NAME_END), 0);

    gcall(
        c,
        PATH_PLAT_ADD_TRACK,
        [
            s1.wrapping_add(REC_FMT),
            desc,
            count,
            max_chunks,
            s3_final,
            size_adj,
        ],
    )?;
    let raw = c.g[V0][0];
    wr32(c, s1.wrapping_add(REC_RESULT), raw as u32);
    if (raw as i64) < 0 {
        let selected_fail = rd32(c, PATH_SELECTED);
        wr32(
            c,
            selected_fail
                .wrapping_add(slot_off)
                .wrapping_add(MAP_TRACKS),
            0,
        );
        let result = rd32(c, s1.wrapping_add(REC_RESULT)) as i32;
        wr32(c, PATH_BUSY, 0);
        wr32(c, PATH_SELECTED, 0);
        Ok(result)
    } else {
        wr32(c, s1.wrapping_add(REC_ACTIVE), 0xffff_ffff);
        wr32(c, PATH_BUSY, 0);
        wr32(c, PATH_SELECTED, 0);
        Ok(0)
    }
}

/// `PATH_StopTracks` (0x003d2a68, `PATH_closeVoice`): close the first path voice selected by
/// `mask`, empty a player whose voices ran out (sorting the maps), and shut the platform layer
/// down when no group has voices left. Returns the closed voice pointer or 0.
pub fn path_stop_tracks(c: &mut Cpu, mask: u32) -> R<u32> {
    if c.lbu(PATH_READY) == 0 {
        return Ok(0);
    }
    if c.lw(PATH_BUSY) != 0 {
        return Ok(0);
    }
    if gcall(c, PATH_SELECT_MAP, [0xffff_ffff])? == 0 {
        return Ok(0);
    }

    let mut voice: u32 = 0;
    let mut map_index: u32 = 0;
    'outer: while map_index < 4 {
        let map = PATH_MAPS.wrapping_add(PATH_MAP_SIZE.wrapping_mul(map_index));
        let data = rd32(c, map.wrapping_add(MAP_DATA));
        if data != 0 {
            let flags = rd32(c, map.wrapping_add(MAP_FLAGS));
            let class_hit = ((flags & 0xf000_0000) & mask) != 0;
            let group_hit = ((flags & 0x0f00_0000) & mask) != 0;
            if class_hit && group_hit {
                let selected_ok = gcall(c, PATH_SELECT_MAP, [map_index & 0xff])? != 0;
                if selected_ok {
                    let selected = rd32(c, PATH_SELECTED);
                    let base = selected.wrapping_add(MAP_TRACKS);
                    let mut j: u32 = 0;
                    while j < 24 {
                        let slot_addr = base.wrapping_add(j.wrapping_shl(2));
                        let track = rd32(c, slot_addr);
                        // The old body's `S3` (the returned voice) is assigned the slot
                        // word on every iteration, so after a full scan without a match it
                        // still holds the last slot's value (the C++ loop-local quirk).
                        voice = track;
                        if track != 0 {
                            let bit = (mask >> (j & 31)) & 1;
                            if bit == 1 {
                                let handle = rd32(c, track.wrapping_add(TRACK_HANDLE));
                                wr32(c, slot_addr, 0);
                                gcall(c, PATH_PLAT_STOP_TRACK, [handle])?;
                                break 'outer;
                            }
                        }
                        j = j.wrapping_add(1);
                    }
                }
            }
        }
        map_index = map_index.wrapping_add(1);
    }

    let mask_after = 0x0100_0000u32.wrapping_shl(map_index & 31);
    let after = gcall(c, PATH_COUNT_TRACKS, [mask_after])?;
    if after == 0 {
        let selected = rd32(c, PATH_SELECTED);
        wr32(c, selected.wrapping_add(MAP_FLUSH_WORD), 0);
        wr32(c, selected.wrapping_add(MAP_DATA), 0);
        gcall(c, PATH_SORT_MAPS, [])?;
    }
    let st = gcall(c, PATH_COUNT_TRACKS, [0x0f00_0000])?;
    let ready = c.lbu(PATH_READY) as u32;
    if ready != 0 && st == 0 && voice != 0 {
        gcall(c, PATH_SND_SHUTDOWN, [])?;
        c.sb(PATH_READY, 0);
        wr32(c, PATH_SELECTED, 0);
    } else {
        wr32(c, PATH_SELECTED, 0);
    }
    wr32(c, PATH_BUSY, 0);
    Ok(voice)
}

// --- Music player accessors. -------------------------------------------------------------------

/// `MusicPlayer_EmptyPlaylistHook` (0x002b4060): an empty hook (`jr ra`).
pub fn music_player_empty_playlist_hook(_c: &mut Cpu) {}

/// `MusicPlayer_GetSongDataBuffer` (0x002b4ae8): `mMPFFile`, the word at `player + 0x5434`.
pub fn music_player_get_song_data_buffer(c: &mut Cpu, this: u32) -> u32 {
    read_audio_base(c, this, MUSIC_SYS, |a| a.music_mpf_file)
}

// --- Bank monitor. -----------------------------------------------------------------------------

/// `BankMonitor_dtor` (0x002ace40): rewrite the monitor/sound-sys vtables (with a stack copy for
/// `flags == 0`), destroy the instance array from the end down and free it, then run the base
/// destructor, the sound-manager destructor for flags bit 1, and the delete for bit 0.
pub fn bank_monitor_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    with_stack(c, 0x70, |c, frame| {
        wr32(c, this.wrapping_add(MONITOR_VTABLE), VT_MONITOR_BASE);
        let vbase = rd32(c, this);
        wr32(c, vbase.wrapping_add(4), VT_BANK_MONITOR);
        if flags == 0 {
            copy_vtable_to_stack(c, this, frame, VT_BANK_MONITOR, MONITOR_VBASE_OFFSET);
        }

        let bit0 = flags & 1;
        let bit1 = flags & 2;
        let arr = monitor_instances(c, this);
        if arr != 0 {
            let count = rd32(c, arr.wrapping_sub(MONITOR_INSTANCE_HEADER));
            let end = arr.wrapping_add(count.wrapping_mul(MONITOR_INSTANCE_SIZE));
            if arr != end {
                let mut slot = end.wrapping_sub(MONITOR_INSTANCE_SIZE);
                loop {
                    gcall(c, BANK_MONITOR_INSTANCE_DTOR, [slot, 0])?;
                    let ptr = monitor_instances(c, this);
                    if ptr == slot {
                        break;
                    }
                    slot = slot.wrapping_sub(MONITOR_INSTANCE_SIZE);
                }
            }
            let base = monitor_instances(c, this);
            gcall(c, EA_MEM_FREE, [base.wrapping_sub(MONITOR_INSTANCE_HEADER)])?;
        }
        gcall(c, BANK_MONITOR_BASE_DTOR, [this, 0])?;
        if bit1 != 0 {
            let vb = rd32(c, this);
            gcall(c, SOUND_MANAGER_REF_DTOR, [vb, 0])?;
        }
        if bit0 != 0 {
            gcall(c, BUILTIN_DELETE, [this])?;
        }
        Ok(())
    })
}

/// `BankMonitor_BaseDtor` (0x002adac8): rewrite the vtables (stack copy for flags 0), remove the
/// monitor's 100 Hz client, clear `gMonitor`, destruct the 48 timed-callback slots from the end
/// down, run the play-options destructor, then flags bit 1's sound-manager destructor and bit
/// 0's delete.
pub fn bank_monitor_base_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    with_stack(c, 0x90, |c, frame| {
        wr32(c, this.wrapping_add(MONITOR_VTABLE), VT_MONITOR);
        let vbase = rd32(c, this);
        wr32(c, vbase.wrapping_add(4), VT_MONITOR_SOUND);
        if flags == 0 {
            copy_vtable_to_stack(c, this, frame, VT_MONITOR_SOUND, MONITOR_BASE_VBASE_OFFSET);
        }

        let bit0 = flags & 1;
        let bit1 = flags & 2;
        let start = this.wrapping_add(MONITOR_SLOTS_START);
        let end = this.wrapping_add(MONITOR_SLOTS_END);
        gcall(c, SNDSYS_REMOVE_100_HZ_CLIENT, [TICK_CALLBACK])?;
        let gp = c.g[GP][0] as u32;
        wr32(c, gp.wrapping_add(MONITOR_G_MONITOR_GP), 0);
        if start != 0 && start != end {
            let mut slot = end.wrapping_sub(MONITOR_SLOT_SIZE);
            loop {
                gcall(c, BANK_MONITOR_TIMER_DTOR, [slot, 0])?;
                if start == slot {
                    break;
                }
                slot = slot.wrapping_sub(MONITOR_SLOT_SIZE);
            }
        }
        gcall(c, SND_PLAY_PARAMS_DTOR, [this, 0])?;
        if bit1 != 0 {
            let vb = rd32(c, this);
            gcall(c, SOUND_MANAGER_REF_DTOR, [vb, 0])?;
        }
        if bit0 != 0 {
            gcall(c, BUILTIN_DELETE, [this])?;
        }
        Ok(())
    })
}

/// `BankMonitor_FadeOutHandle` (0x002ad358): find the instance playing the handle and fade it
/// out with the incoming `f12` seconds when one is found.
pub fn bank_monitor_fade_out_handle(
    c: &mut Cpu,
    this: u32,
    idx: u32,
    kind: u32,
    secs: FpuF32,
) -> R<()> {
    gcall(c, BANK_MONITOR_FIND_INSTANCE, [this, idx, kind])?;
    let voice = c.g[V0][0];
    if voice != 0 {
        c.f[12] = secs.0;
        gcall(
            c,
            BANK_MONITOR_INSTANCE_FADE_VOLUME,
            [voice as u32, 0xffff_ffff, 0],
        )?;
    }
    Ok(())
}

/// `BankMonitor_CountPlaying` (0x002ad730): the number of the 64 instances whose `PollFree` is
/// free and whose `playing` word (`+8`) is nonzero.
pub fn bank_monitor_count_playing(c: &mut Cpu, this: u32) -> R<u32> {
    let mut offset: u32 = 0;
    let mut count: u32 = 0;
    let mut left: u32 = 0x3f;
    loop {
        let base = monitor_instances(c, this);
        let busy = gcall(
            c,
            BANK_MONITOR_INSTANCE_POLL_FREE,
            [base.wrapping_add(offset)],
        )?;
        left = left.wrapping_sub(1);
        if busy == 0 {
            let base2 = monitor_instances(c, this);
            // `PollFree` may have changed the live value: read the typed `playing` word.
            let playing =
                c.read_object::<BankMonitorInstance, _>(base2.wrapping_add(offset), |i| i.playing);
            if playing != 0 {
                count = count.wrapping_add(1);
            }
        }
        let more = (left as i32) >= 0;
        offset = offset.wrapping_add(MONITOR_INSTANCE_SIZE);
        if !more {
            break;
        }
    }
    Ok(count)
}

/// `BankMonitor_CountActive` (0x002ad7a8): the number of the 64 instances whose `PollFree` is
/// free.
pub fn bank_monitor_count_active(c: &mut Cpu, this: u32) -> R<u32> {
    let mut count: u32 = 0;
    let mut left: u32 = 0x3f;
    let mut offset: u32 = 0;
    loop {
        let base = monitor_instances(c, this);
        left = left.wrapping_sub(1);
        let free = gcall(
            c,
            BANK_MONITOR_INSTANCE_POLL_FREE,
            [base.wrapping_add(offset)],
        )?;
        offset = offset.wrapping_add(MONITOR_INSTANCE_SIZE);
        let more = (left as i32) >= 0;
        if free == 0 {
            count = count.wrapping_add(1);
        }
        if !more {
            break;
        }
    }
    Ok(count)
}

// --- PATH platform helpers. --------------------------------------------------------------------

/// `PATH_PlatAlloc` (0x002adfc8): allocate `size` bytes through the hook at `gp+0x69c` with the
/// name `str_pathxSND`, or return 0 when no hook is installed.
pub fn path_plat_alloc(c: &mut Cpu, size: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let target = rd32(c, gp.wrapping_add(0x69c));
    if target == 0 {
        return Ok(0);
    }
    gcall(c, target, [PATH_ALLOC_NAME, size, 0])?;
    Ok(c.g[V0][0])
}

/// `PATH_PlatFree` (0x002ae000): `MEM_Free(block)`, the block passed through in `a0`.
pub fn path_plat_free(c: &mut Cpu, block: u32) -> R<()> {
    gcall(c, MEM_FREE, [block])?;
    Ok(())
}

/// `PATH_PlatGetTrackPosition` (0x002aea38): a platform player's buffered amount (`+0x50`),
/// refreshing every slot first when the selected slot is dirty.
pub fn path_plat_get_track_position(c: &mut Cpu, idx: u32) -> R<u32> {
    let slot = rd32(c, PATH_PLAT_TRACKS.wrapping_add(idx.wrapping_shl(2)));
    if slot != 0 && c.lb(slot.wrapping_add(PLAT_DIRTY)) != 0 {
        gcall(c, PATH_PLAT_REFRESH_STATUS, [0])?;
    }
    let slot2 = rd32(c, PATH_PLAT_TRACKS.wrapping_add(idx.wrapping_shl(2)));
    Ok(c.lw(slot2.wrapping_add(PLAT_BUFFERED)) as u32)
}

/// `PATH_PlatFindQueuedById` (0x002aeb40): the position (`+8` of a 12-byte request record) whose
/// handle (`+4`) equals `key`, refreshing the platform slots first when this slot is dirty;
/// -8 when the request count is not positive or no request matches.
pub fn path_plat_find_queued_by_id(c: &mut Cpu, idx: u32, key: u64) -> R<i32> {
    let player = rd32(c, PATH_PLAT_TRACKS.wrapping_add(idx.wrapping_shl(2)));
    if player != 0 && c.lb(player.wrapping_add(PLAT_DIRTY)) != 0 {
        gcall(c, PATH_PLAT_REFRESH_STATUS, [0])?;
    }
    let count = c.lb(player.wrapping_add(PLAT_REQUEST_COUNT)) as i8 as i64;
    if count <= 0 {
        return Ok(-8);
    }
    let requests = rd32(c, player.wrapping_add(PLAT_REQUESTS));
    let mut at = requests;
    let mut i: u32 = 0;
    loop {
        let handle = c.lw(at.wrapping_add(REQUEST_HANDLE));
        if handle == key {
            return Ok(c.lw(at.wrapping_add(REQUEST_POSITION)) as i32);
        }
        i = i.wrapping_add(1);
        if !((i as i64) < count) {
            return Ok(-8);
        }
        at = at.wrapping_add(0x0c);
    }
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_i32(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v as u32);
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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_path_add_track(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_add_track(
        c,
        arg(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
        arg(c, 7),
    );
    done_i32(c, ra, r);
}

fn a_path_stop_tracks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_stop_tracks(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_music_player_empty_playlist_hook(c: &mut Cpu) {
    music_player_empty_playlist_hook(c);
    ret(c);
}

fn a_music_player_get_song_data_buffer(c: &mut Cpu) {
    let v = music_player_get_song_data_buffer(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_bank_monitor_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_dtor(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_bank_monitor_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_base_dtor(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_bank_monitor_fade_out_handle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_fade_out_handle(c, arg(c, 0), arg(c, 1), arg(c, 2), FpuF32(c.f[12]));
    done_void(c, ra, r);
}

fn a_bank_monitor_count_playing(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_count_playing(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_bank_monitor_count_active(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_count_active(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_path_plat_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_alloc(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_path_plat_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_free(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_path_plat_get_track_position(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_get_track_position(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_path_plat_find_queued_by_id(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_find_queued_by_id(c, arg(c, 0), arg64(c, 1));
    done_i32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_25f0, a_path_add_track, "PATH_AddTrack"),
    (0x003d_2a68, a_path_stop_tracks, "PATH_StopTracks"),
    (
        0x002b_4060,
        a_music_player_empty_playlist_hook,
        "MusicPlayer_EmptyPlaylistHook",
    ),
    (
        0x002b_4ae8,
        a_music_player_get_song_data_buffer,
        "MusicPlayer_GetSongDataBuffer",
    ),
    (0x002a_ce40, a_bank_monitor_dtor, "BankMonitor_dtor"),
    (
        0x002a_d358,
        a_bank_monitor_fade_out_handle,
        "BankMonitor_FadeOutHandle",
    ),
    (
        0x002a_d730,
        a_bank_monitor_count_playing,
        "BankMonitor_CountPlaying",
    ),
    (
        0x002a_d7a8,
        a_bank_monitor_count_active,
        "BankMonitor_CountActive",
    ),
    (
        0x002a_dac8,
        a_bank_monitor_base_dtor,
        "BankMonitor_BaseDtor",
    ),
    (0x002a_dfc8, a_path_plat_alloc, "PATH_PlatAlloc"),
    (0x002a_e000, a_path_plat_free, "PATH_PlatFree"),
    (
        0x002a_ea38,
        a_path_plat_get_track_position,
        "PATH_PlatGetTrackPosition",
    ),
    (
        0x002a_eb40,
        a_path_plat_find_queued_by_id,
        "PATH_PlatFindQueuedById",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::sound_state::adopt_stale;
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `bankmonitor_13`).
    const GATE: u32 = DATA + 0x2250;
    const MAGIC: u32 = 0x5e20_0016;

    // Fixture controls and journals: DATA + 0x10000 .. 0x11100.
    const FIX: u32 = DATA + 0x10000;
    const RESULT: u32 = FIX;
    const CFG_CALLS: u32 = FIX + 0x08;
    const CFG_UNWIND: u32 = FIX + 0x0c;
    const TEMPLATE: u32 = FIX + 0x100;
    const SELECT_SCRIPT: u32 = FIX + 0x200;
    const SELECT_N: u32 = FIX + 0x240;
    const COUNT_SCRIPT: u32 = FIX + 0x244;
    const COUNT_N: u32 = FIX + 0x264;
    const POLL_LO: u32 = FIX + 0x268;
    const POLL_HI: u32 = FIX + 0x26c;
    const POLL_N: u32 = FIX + 0x270;
    /// The instance whose `PollFree` also starts it playing.
    const POLL_STARTS: u32 = FIX + 0x274;
    const FORCE_OPEN: u32 = FIX + 0x274;
    const JOURNAL_T0: u32 = FIX + 0x278;
    const JOURNAL_T1: u32 = FIX + 0x280;
    const MUTATE_SELECTED: u32 = FIX + 0x288;
    const FORCE_FIND: u32 = FIX + 0x28c;
    const REFRESH_MUTATE: u32 = FIX + 0x290;
    const REFRESH_AT1: u32 = FIX + 0x294;
    const REFRESH_VAL1: u32 = FIX + 0x298;
    const REFRESH_AT2: u32 = FIX + 0x29c;
    const REFRESH_VAL2: u32 = FIX + 0x2a0;
    const FORCE_ALLOC: u32 = FIX + 0x2a4;

    const NAME_BUF: u32 = DATA + 0x11000;
    const TRACK_REC: u32 = DATA + 0x12000;
    const TRACKS: u32 = DATA + 0x14000;
    const SONG_OBJ: u32 = DATA + 0x20000;
    const MON_OBJ: u32 = DATA + 0x30000;
    const MON_VBASE: u32 = DATA + 0x31000;
    const INSTANCES: u32 = DATA + 0x32000;
    const PLAT_PLAYER: u32 = DATA + 0x12000;
    const PLAT_PLAYER2: u32 = DATA + 0x12200;
    const PLAT_REQUESTS_AT: u32 = DATA + 0x12400;
    const ALLOC_TARGET: u32 = 0x002a_d998;

    const TRACK_NAMES: &[u8] = b"abXZ09_.-\\/: ~";

    // Real `.rodata` vtable words the destructors copy when flags == 0.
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
    const VT_MONITOR_SOUND_WORDS: [u32; 8] = [
        0x0000_f724,
        0,
        0x0000_f724,
        0x002a_dac8,
        0,
        0x002a_df80,
        0,
        0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn write_words(c: &mut Cpu, base: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            put32(c, base.wrapping_add(4 * i as u32), *w);
        }
    }

    fn finish(c: &mut Cpu, v: u32) {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        c.g[V0][0] = sx(v);
        if n == c.bus.read32(CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn next_script(c: &mut Cpu, counter: u32, base: u32, mask: u32) -> u32 {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n.wrapping_add(1));
        c.bus.read32(base.wrapping_add(4 * (n & mask)))
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[(r.next_u32() as usize) % of.len()]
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
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_poll_free s08 OVERRIDE_002ABB80 f_002abb80__generated |c| {
            let n = c.bus.read32(POLL_N);
            c.bus.write32(POLL_N, n.wrapping_add(1));
            let bit = if n < 32 {
                (c.bus.read32(POLL_LO) >> n) & 1
            } else if n < 64 {
                (c.bus.read32(POLL_HI) >> (n - 32)) & 1
            } else {
                0
            };
            let inst = c.g[A0][0] as u32;
            if inst == c.bus.read32(POLL_STARTS) {
                match c.live_object::<BankMonitorInstance>(inst) {
                    Some(obj) => obj.playing = 1,
                    None => put32(c, inst + 8, 1),
                }
            }
            finish(c, bit)
        };
        fake_refresh s08 OVERRIDE_002AEFA8 f_002aefa8__generated |c| {
            let flag = c.bus.read32(REFRESH_MUTATE);
            if flag & 1 != 0 {
                let at1 = c.bus.read32(REFRESH_AT1);
                let v1 = c.bus.read32(REFRESH_VAL1);
                c.bus.write32(at1, v1);
            }
            if flag & 2 != 0 {
                let at2 = c.bus.read32(REFRESH_AT2);
                let v2 = c.bus.read32(REFRESH_VAL2);
                c.bus.write32(at2, v2);
            }
            finish(c, 0)
        };
        fake_find_instance s08 OVERRIDE_002AD550 f_002ad550__generated |c| {
            let v = c.bus.read32(FORCE_FIND);
            finish(c, v)
        };
        fake_fade_volume s08 OVERRIDE_002ACB80 f_002acb80__generated |c| finish(c, 0);
        fake_timer_dtor s08 OVERRIDE_002AD860 f_002ad860__generated |c| finish(c, 0);
        fake_snd_play_params_dtor s08 OVERRIDE_002A97C0 f_002a97c0__generated |c| finish(c, 0);
        fake_sound_manager_dtor s08 OVERRIDE_002ADEE8 f_002adee8__generated |c| finish(c, 0);
        fake_remove_100hz s13 OVERRIDE_003B5948 f_003b5948__generated |c| finish(c, 0);
        fake_base_dtor s08 OVERRIDE_002ADAC8 f_002adac8__generated |c| finish(c, 0);
        fake_instance_dtor s08 OVERRIDE_002ABA18 f_002aba18__generated |c| finish(c, 0);
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| finish(c, 0);
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| finish(c, 0);
        fake_path_plat_init s08 OVERRIDE_002AE048 f_002ae048__generated |c| finish(c, 0);
        fake_path_snd_shutdown s08 OVERRIDE_002AE100 f_002ae100__generated |c| finish(c, 0);
        fake_path_plat_open_player s08 OVERRIDE_002AE4C0 f_002ae4c0__generated |c| {
            let t0 = c.g[T0][0];
            let t1 = c.g[T1][0];
            c.bus.write64(JOURNAL_T0, t0);
            c.bus.write64(JOURNAL_T1, t1);
            let m = c.bus.read32(MUTATE_SELECTED);
            if m != 0 {
                c.bus.write32(PATH_SELECTED, m);
            }
            let v = c.bus.read32(FORCE_OPEN);
            finish(c, v)
        };
        fake_path_plat_stop_track s08 OVERRIDE_002AE690 f_002ae690__generated |c| finish(c, 0);
        fake_path_select_map s14 OVERRIDE_003D5450 f_003d5450__generated |c| {
            let v = next_script(c, SELECT_N, SELECT_SCRIPT, 0xf);
            finish(c, v)
        };
        fake_path_find_map s14 OVERRIDE_003D4BB0 f_003d4bb0__generated |c| finish(c, 0);
        fake_path_count_tracks s14 OVERRIDE_003D5330 f_003d5330__generated |c| {
            let v = next_script(c, COUNT_N, COUNT_SCRIPT, 0x7);
            finish(c, v)
        };
        fake_path_sort_maps s14 OVERRIDE_003D4C40 f_003d4c40__generated |c| finish(c, 0);
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let count = c.g[A2][0] as u32;
            for i in 0..count {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            finish(c, dst)
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i: u32 = 0;
            loop {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 || i >= 0x400 {
                    break;
                }
                i = i.wrapping_add(1);
            }
            finish(c, dst)
        };
        fake_strlen s15 OVERRIDE_00416810 f_00416810__generated |c| {
            let src = c.g[A0][0] as u32;
            let mut i: u32 = 0;
            while i < 0x400 && c.bus.read8(src.wrapping_add(i)) != 0 {
                i = i.wrapping_add(1);
            }
            finish(c, i)
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            let dst = c.g[A0][0] as u32;
            for i in 0..0x20u32 {
                let b = c.bus.read8(TEMPLATE.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
            finish(c, 0)
        };
        fake_alloc_target s08 OVERRIDE_002AD998 f_002ad998__generated |c| {
            let v = c.bus.read32(FORCE_ALLOC);
            finish(c, v)
        };
        fake_mem_free s06 OVERRIDE_002523A8 f_002523a8__generated |c| finish(c, 0);
    }

    fn reset_controls(c: &mut Cpu) {
        c.bus.write32(CFG_CALLS, 0);
        c.bus.write32(CFG_UNWIND, u32::MAX);
        c.bus.write32(SELECT_N, 0);
        c.bus.write32(COUNT_N, 0);
        c.bus.write32(POLL_N, 0);
        c.bus.write32(POLL_STARTS, 0);
        c.bus.write32(POLL_LO, 0);
        c.bus.write32(POLL_HI, 0);
        c.bus.write32(FORCE_OPEN, 0);
        c.bus.write32(MUTATE_SELECTED, 0);
        c.bus.write32(FORCE_FIND, 0);
        c.bus.write32(REFRESH_MUTATE, 0);
        c.bus.write32(REFRESH_AT1, 0);
        c.bus.write32(REFRESH_VAL1, 0);
        c.bus.write32(REFRESH_AT2, 0);
        c.bus.write32(REFRESH_VAL2, 0);
        c.bus.write32(FORCE_ALLOC, 0);
        c.bus.write64(JOURNAL_T0, 0);
        c.bus.write64(JOURNAL_T1, 0);
        c.bus.write64(RESULT, 0);
        for i in 0..16u32 {
            c.bus.write32(SELECT_SCRIPT + 4 * i, 0);
        }
        for i in 0..8u32 {
            c.bus.write32(COUNT_SCRIPT + 4 * i, 0);
        }
        for i in 0..0x20u32 {
            c.bus.write8(TEMPLATE + i, 0);
        }
    }

    fn run_calls(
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
            reset_controls(c);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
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
                c.pc = entry;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- PATH_AddTrack. ------------------------------------------------------------------------
    // Branches: not ready / busy / SelectMap(0) early -18; id bit scan (slot 0, 1, 7, 23, 24 and
    // top-nibble values); FindMap; existing map slot -13 with cleared selection; memset(0x110) and
    // request table memset + handle initialisation (count 0, 1, 2, 3, 6); record fields
    // (a2 < 50 sets +0x2f, a2 >= 50 sets 0x1f0; whole 64-bit a2 compare cases); strcpy/strlen and
    // the backwards separator scan (none, '\\', '/', ':'); sprintf format bit index 0..4; the name
    // sanitisation loop (alnum kept, uppercase, NUL early -> space padding, invalid below/at the
    // 12-byte limit, all-alnum run to the end); map slot store; CountTracks == 1 -> PlatInit and
    // != 1; openPlayer nonnegative (0/0x1234/0x7fffffff) -> +0x54 result, +0x58 = -1 and 0,
    // negative -> map slot cleared (including a selection mutated during the call) and the
    // negative result returned; unwinds at every callee. Not reached by bounded fixtures: the
    // wrapped-strlen `s0 < name` edge and the negative signed-alignment edge (count near
    // 0x08000000 would make the legacy memset length huge); the typed arithmetic mirrors both.
    v0_pair!(
        old_add_track,
        new_add_track,
        ssx3_ee::s14::f_003d25f0__generated,
        a_path_add_track
    );

    fn init_path_maps(c: &mut Cpu, r: &mut Rng) {
        for m in 0..4u32 {
            let map = PATH_MAPS + PATH_MAP_SIZE * m;
            fill(c, r, map, PATH_MAP_SIZE / 4);
            put32(
                c,
                map + MAP_FLAGS,
                (r.next_u32() & 0xff00_0000) | 0x1100_0000,
            );
            put32(c, map + MAP_DATA, 0x0060_0000);
            put32(c, map + MAP_TRACKS, 0);
        }
        for j in 0..24u32 {
            fill(c, r, TRACKS + 0x200 * j, 0x80);
        }
    }

    #[test]
    fn path_add_track_boundary() {
        run_calls(
            old_add_track,
            new_add_track,
            0x003d_25f0,
            192,
            &|c, r, seed| {
                init_path_maps(c, r);
                put32(c, PATH_SELECTED, PATH_MAPS + PATH_MAP_SIZE * (seed % 4));
                put8(c, PATH_READY, if seed % 13 == 0 { 0 } else { 1 });
                put8(c, PATH_DEBUG_BYTE, r.next_u32() as u8);
                put32(c, PATH_BUSY, if seed % 13 == 5 { 1 } else { 0 });
                put32(c, SELECT_SCRIPT, if seed % 17 == 0 { 0 } else { 1 });

                let id = match seed % 8 {
                    0 => 0x1100_0001,
                    1 => 0x1100_0000,
                    2 => 0x1100_0002,
                    3 => 0x1100_0080,
                    4 => (r.next_u32() & 0x7f00_0000) | (1 << 23),
                    5 => ((r.next_u32() & 0xff) << 24) | (1 << (r.next_u32() % 24)),
                    6 => ((r.next_u32() & 0xff) << 24) | (r.next_u32() & 0x00ff_ffff),
                    _ => ((r.next_u32() & 0xff) << 24) | 1,
                };
                let selected = PATH_MAPS + PATH_MAP_SIZE * (seed % 4);
                let slot = id.trailing_zeros().min(24);
                let track_here = TRACKS + 0x200 * (slot % 24);
                put32(
                    c,
                    selected + MAP_TRACKS + 4 * slot,
                    if seed % 11 == 4 { track_here } else { 0 },
                );

                put32(
                    c,
                    FORCE_OPEN,
                    match seed % 6 {
                        0 => 0xffff_fffb,
                        1 => 0xffff_fff3,
                        2 => 0,
                        3 => 0x1234,
                        4 => 0x7fff_ffff,
                        _ => 0x100,
                    },
                );
                if seed % 7 == 4 {
                    let target_map = PATH_MAPS + PATH_MAP_SIZE * ((seed + 1) % 4);
                    put32(
                        c,
                        target_map + MAP_TRACKS + 4 * slot,
                        TRACKS + 0x200 * (slot % 24),
                    );
                    put32(c, MUTATE_SELECTED, target_map);
                }
                put32(
                    c,
                    COUNT_SCRIPT,
                    match seed % 4 {
                        0 => 1,
                        1 => 0,
                        2 => 2,
                        _ => 1,
                    },
                );

                let len = r.next_u32() % 24;
                let name = NAME_BUF;
                for i in 0..len {
                    let ch = TRACK_NAMES[(r.next_u32() as usize) % TRACK_NAMES.len()];
                    put8(c, name + i, ch);
                }
                if len > 0 && seed % 5 == 0 {
                    let sep = match seed % 3 {
                        0 => b'\\',
                        1 => b'/',
                        _ => b':',
                    };
                    put8(c, name + len - 1, sep);
                } else if len > 3 && seed % 5 == 1 {
                    put8(c, name + len / 2, b'\\');
                }
                put8(c, name + len, 0);

                let alnum: &[u8] = b"aZ9bX0cD8eF7gH6iJ5kL4mN3oP2qR1sT0uV9wX8yZ7";
                match seed % 8 {
                    0 => {
                        for i in 0..0x20u32 {
                            put8(c, TEMPLATE + i, alnum[(i as usize) % alnum.len()]);
                        }
                    }
                    1 => {
                        for i in 0..0x20u32 {
                            put8(c, TEMPLATE + i, alnum[(i as usize) % alnum.len()]);
                        }
                        put8(c, TEMPLATE + 5, 0);
                    }
                    2 => {
                        for i in 0..0x20u32 {
                            put8(c, TEMPLATE + i, alnum[(i as usize) % alnum.len()]);
                        }
                        put8(c, TEMPLATE + 4, b'.');
                    }
                    3 => {
                        for i in 0..0x20u32 {
                            put8(c, TEMPLATE + i, alnum[(i as usize) % alnum.len()]);
                        }
                        put8(c, TEMPLATE + 12, 0);
                    }
                    4 => {
                        for i in 0..0x20u32 {
                            put8(c, TEMPLATE + i, alnum[(i as usize) % alnum.len()]);
                        }
                        put8(c, TEMPLATE + 12, b'-');
                    }
                    5 => {
                        for i in 0..0x20u32 {
                            put8(c, TEMPLATE + i, b"aB3"[i as usize % 3]);
                        }
                        put8(c, TEMPLATE + 8, 0);
                    }
                    6 => {
                        for i in 0..0x20u32 {
                            put8(c, TEMPLATE + i, alnum[(i as usize) % alnum.len()]);
                        }
                        put8(c, TEMPLATE + 1, 0);
                    }
                    _ => {
                        let alpha = b"aB3.- xZ9_";
                        for i in 0..0x20u32 {
                            put8(
                                c,
                                TEMPLATE + i,
                                alpha[(r.next_u32() as usize) % alpha.len()],
                            );
                        }
                    }
                }

                let count = pick(r, &[0, 1, 2, 3, 6]);
                let a2: u64 = match seed % 6 {
                    0 => 500,
                    1 => 10,
                    2 => 49,
                    3 => 50,
                    4 => 0x0000_0001_0000_0000,
                    _ => 0xffff_ffff_0000_0005,
                };
                fill(c, r, TRACK_REC, 0x400 / 4);
                c.g[A0][0] = sx(id);
                c.g[A1][0] = sx(name);
                c.g[A2][0] = a2;
                c.g[A3][0] = sx(DATA + 0x13000);
                c.g[T0][0] = sx(count);
                c.g[T1][0] = sx(pick(r, &[0, 1, 2, 6, 150]));
                c.g[T2][0] = sx(TRACK_REC);
                c.g[T3][0] = sx(pick(r, &[0x100, 0x200, 0x400, 0x37000]));

                let unwind = match seed % 16 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 5,
                    7 => 6,
                    8 => 7,
                    9 => 8,
                    10 => 8,
                    11 => 9,
                    12 => 9,
                    13 => 7,
                    14 => 6,
                    _ => u32::MAX,
                };
                put32(c, CFG_UNWIND, unwind);
            },
        );
    }

    // --- PATH_StopTracks. ----------------------------------------------------------------------
    // Branches: not ready / busy / SelectMap(0) early 0; map data zero, class/group mask misses,
    // SelectMap(i) == 0, null track slot, voice bit clear, voice found on each map index (slot
    // cleared and closePlayer called, remaining slots skipped), no match (map index 4); the
    // post-voice CountTracks == 0 clears/sorts the selected map and != 0 skips it; ready and
    // CountTracks(0x0f000000) combinations for shutdown (clear ready) vs no shutdown; unwinds in
    // the platform calls.
    v0_pair!(
        old_stop_tracks,
        new_stop_tracks,
        ssx3_ee::s14::f_003d2a68__generated,
        a_path_stop_tracks
    );

    #[test]
    fn path_stop_tracks_boundary() {
        run_calls(
            old_stop_tracks,
            new_stop_tracks,
            0x003d_2a68,
            160,
            &|c, r, seed| {
                init_path_maps(c, r);
                let mode = seed % 9;
                let selected = PATH_MAPS + PATH_MAP_SIZE * (seed % 4);
                if mode == 8 {
                    put32(
                        c,
                        PATH_SELECTED,
                        PATH_MAPS + PATH_MAP_SIZE * ((seed + 2) % 4),
                    );
                } else {
                    put32(c, PATH_SELECTED, selected);
                }
                put8(c, PATH_READY, if seed % 13 == 0 { 0 } else { 1 });
                put32(c, PATH_BUSY, if seed % 13 == 5 { 1 } else { 0 });
                put32(c, SELECT_SCRIPT, if seed % 17 == 0 { 0 } else { 1 });
                for i in 1..8u32 {
                    put32(
                        c,
                        SELECT_SCRIPT + 4 * i,
                        if (seed + i as u32) % 4 == 0 { 0 } else { 1 },
                    );
                }
                put32(c, COUNT_SCRIPT, seed % 3);
                put32(c, COUNT_SCRIPT + 4, if seed % 5 == 0 { 0 } else { 1 });
                put32(c, COUNT_SCRIPT + 8, if seed % 3 == 0 { 0 } else { 2 });

                let top = [
                    0xff00_0000u32,
                    0x1100_0000,
                    0x3300_0000,
                    0x0f00_0000,
                    0xf000_0000,
                ][seed as usize % 5];
                let mask = match seed % 6 {
                    0 => 0xffff_ffff,
                    1 => top | 0x0100_0001,
                    2 => 0x1100_0001,
                    3 => r.next_u32() | 0x0100_0000,
                    4 => 0,
                    _ => top | (r.next_u32() & 0x00ff_ffff),
                };
                for m in 0..4u32 {
                    let map = PATH_MAPS + PATH_MAP_SIZE * m;
                    let map_flags = match m {
                        0 => top,
                        1 => 0x1100_0000,
                        2 => r.next_u32() & 0xff00_0000,
                        _ => 0x3300_0000,
                    };
                    put32(c, map + MAP_FLAGS, map_flags | (r.next_u32() & 0x00ff_ffff));
                    put32(
                        c,
                        map + MAP_DATA,
                        if (seed + m as u32) % 5 == 0 {
                            0
                        } else {
                            0x0060_0000
                        },
                    );
                    for j in 0..24u32 {
                        let present = (r.next_u32() % 4 == 0) || (m == seed % 4 && j == 0);
                        let track = if present { TRACKS + 0x200 * j } else { 0 };
                        put32(c, map + MAP_TRACKS + 4 * j, track);
                        put32(c, TRACKS + 0x200 * j + TRACK_HANDLE, r.next_u32() % 8);
                    }
                }
                c.g[A0][0] = sx(mask);
                let unwind = match seed % 16 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 5,
                    7 => 6,
                    8 => 7,
                    _ => u32::MAX,
                };
                put32(c, CFG_UNWIND, unwind);
            },
        );
    }

    // --- MusicPlayer_EmptyPlaylistHook / GetSongDataBuffer. ------------------------------------

    fn old_empty_hook(c: &mut Cpu) {
        ssx3_ee::s08::f_002b4060__generated(c);
        let pc = c.pc as u64;
        c.bus.write64(RESULT, pc);
    }

    fn new_empty_hook(c: &mut Cpu) {
        a_music_player_empty_playlist_hook(c);
        let pc = c.pc as u64;
        c.bus.write64(RESULT, pc);
    }

    // Branches: none (empty `jr ra`); the wrapper journals the return address in `pc`.
    #[test]
    fn music_player_empty_playlist_hook_boundary() {
        run_leaf(
            old_empty_hook,
            new_empty_hook,
            0x002b_4060,
            8,
            &|_c, _r, _seed| {},
        );
    }

    v0_pair!(
        old_song_data_buffer,
        new_song_data_buffer,
        ssx3_ee::s08::f_002b4ae8__generated,
        a_music_player_get_song_data_buffer
    );

    // Branches: none; the loaded word is positive, negative and all-ones (sign extension).
    #[test]
    fn music_player_get_song_data_buffer_boundary() {
        run_leaf(
            old_song_data_buffer,
            new_song_data_buffer,
            0x002b_4ae8,
            24,
            &|c, r, seed| {
                c.pc = 0x002b_4ae8;
                let w = match seed % 5 {
                    0 => 0,
                    1 => 0x7fff_ffff,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, SONG_OBJ + 0x5434, w);
                c.g[A0][0] = sx(SONG_OBJ);
            },
        );
    }

    // --- BankMonitor_dtor. ---------------------------------------------------------------------
    // Branches: flags == 0 (stack vtable copy with recomputed delta) and nonzero patterns
    // (bit 0/bit 1, high-word-only nonzero); null instance array, zero and 1..4 instance counts
    // (descending destructor calls and array-0x10 free); BaseDtor always; SoundManagerRef_dtor for
    // bit 1 and delete for bit 0; unwinds in every callee.
    fn old_monitor_dtor(c: &mut Cpu) {
        ssx3_ee::s08::f_002ace40__generated(c);
    }
    fn new_monitor_dtor(c: &mut Cpu) {
        a_bank_monitor_dtor(c);
    }

    #[test]
    fn bank_monitor_dtor_boundary() {
        run_calls(
            old_monitor_dtor,
            new_monitor_dtor,
            0x002a_ce40,
            128,
            &|c, r, seed| {
                write_words(c, VT_BANK_MONITOR, &VT_BANK_MONITOR_WORDS);
                fill(c, r, MON_OBJ, 0x900 / 4);
                fill(c, r, MON_VBASE, 0x40 / 4);
                put32(c, MON_OBJ, MON_VBASE);
                let count = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 1 + (seed % 4),
                };
                if seed % 5 == 0 {
                    put32(c, MON_OBJ + MONITOR_INSTANCES, 0);
                } else {
                    put32(c, MON_OBJ + MONITOR_INSTANCES, INSTANCES);
                    put32(c, INSTANCES - 0x10, count);
                    fill(c, r, INSTANCES, 4 * 0xc0 / 4);
                }
                let flags: u64 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff,
                    5 => 0x0000_0001_0000_0000,
                    6 => 0xffff_ffff_0000_0000,
                    _ => r.next_u32() as u64,
                };
                let unwind = match seed % 20 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => count as u32,
                    4 => count as u32 + 1,
                    _ => u32::MAX,
                };
                put32(c, CFG_UNWIND, unwind);
                c.g[A0][0] = sx(MON_OBJ);
                c.g[A1][0] = flags;
            },
        );
    }

    // --- BankMonitor_BaseDtor. -----------------------------------------------------------------
    // Branches: flags == 0 (stack vtable copy) / nonzero with bit patterns and high-word-only;
    // remove100hzclient, gMonitor clear, all 48 timer destructor calls (descending), play params
    // destructor, SoundManagerRef_dtor for bit 1, delete for bit 0; unwinds in the remove call,
    // the timer loop, and the final destructors. The `this + 0x98 == 0` and `start == end`
    // pointer-overflow checks cannot occur for a valid object pointer (not reached).
    fn old_base_dtor(c: &mut Cpu) {
        ssx3_ee::s08::f_002adac8__generated(c);
    }
    fn new_base_dtor(c: &mut Cpu) {
        a_bank_monitor_base_dtor(c);
    }

    #[test]
    fn bank_monitor_base_dtor_boundary() {
        run_calls(
            old_base_dtor,
            new_base_dtor,
            0x002a_dac8,
            128,
            &|c, r, seed| {
                write_words(c, VT_MONITOR_SOUND, &VT_MONITOR_SOUND_WORDS);
                fill(c, r, MON_OBJ, 0x900 / 4);
                fill(c, r, MON_VBASE, 0x40 / 4);
                put32(c, MON_OBJ, MON_VBASE);
                let flags: u64 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff,
                    5 => 0x0000_0001_0000_0000,
                    6 => 0xffff_ffff_0000_0000,
                    _ => r.next_u32() as u64,
                };
                let unwind = match seed % 16 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 1,
                    3 => 10,
                    4 => 24,
                    5 => 48,
                    6 => 49,
                    7 => 50,
                    8 => u32::MAX,
                    9 => u32::MAX,
                    10 => 0,
                    11 => 51,
                    12 => 50,
                    13 => 49,
                    14 => 48,
                    _ => 1,
                };
                put32(c, CFG_UNWIND, unwind);
                c.g[A0][0] = sx(MON_OBJ);
                c.g[A1][0] = flags;
            },
        );
    }

    // --- BankMonitor_FadeOutHandle. ------------------------------------------------------------
    // Branches: FindInstance returns 0 (no fade call) or an instance (fade call with -1, 0 and the
    // incoming f12 bits); three forwarded GetHandle arguments; unwinds in both calls.
    fn old_fade_out(c: &mut Cpu) {
        ssx3_ee::s08::f_002ad358__generated(c);
    }
    fn new_fade_out(c: &mut Cpu) {
        a_bank_monitor_fade_out_handle(c);
    }

    #[test]
    fn bank_monitor_fade_out_handle_boundary() {
        run_calls(
            old_fade_out,
            new_fade_out,
            0x002a_d358,
            64,
            &|c, r, seed| {
                put32(
                    c,
                    FORCE_FIND,
                    if seed % 4 == 0 { 0 } else { DATA + 0x12000 },
                );
                let unwind = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    _ => u32::MAX,
                };
                put32(c, CFG_UNWIND, unwind);
                c.g[A0][0] = sx(DATA + 0x11000);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(1 + (r.next_u32() & 7));
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- BankMonitor_CountPlaying / CountActive. -----------------------------------------------
    // Branches: all 64 instances polled; PollFree nonzero/free patterns (all busy, all free,
    // alternating and random); free instances with handle zero/nonzero in CountPlaying; result
    // journaled; unwinds in the loop.
    // The instances are live while RAM disagrees, and one that does not play starts to in its
    // `PollFree`; the generated side releases them before it runs.
    fn old_count_playing(c: &mut Cpu) {
        for i in 0..64u32 {
            c.release_object(INSTANCES + 0xc0 * i);
        }
        ssx3_ee::s08::f_002ad730__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_count_playing(c: &mut Cpu) {
        a_bank_monitor_count_playing(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn setup_instances(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, INSTANCES, 64 * 0xc0 / 4);
        for i in 0..64u32 {
            if (seed + i) % 7 == 0 {
                put32(c, INSTANCES + 0xc0 * i + 8, 0);
            } else if (seed + i) % 5 == 0 {
                put32(c, INSTANCES + 0xc0 * i + 8, 1 + r.next_u32());
            }
        }
        put32(c, MON_OBJ + MONITOR_INSTANCES, INSTANCES);
    }

    fn setup_poll(c: &mut Cpu, r: &mut Rng, seed: u32) {
        match seed % 6 {
            0 => {
                put32(c, POLL_LO, 0);
                put32(c, POLL_HI, 0);
            }
            1 => {
                put32(c, POLL_LO, 0xffff_ffff);
                put32(c, POLL_HI, 0xffff_ffff);
            }
            2 => {
                put32(c, POLL_LO, 0x5555_5555);
                put32(c, POLL_HI, 0xaaaa_aaaa);
            }
            3 => {
                put32(c, POLL_LO, 0);
                put32(c, POLL_HI, r.next_u32());
            }
            4 => {
                put32(c, POLL_LO, r.next_u32());
                put32(c, POLL_HI, 0);
            }
            _ => {
                put32(c, POLL_LO, r.next_u32());
                put32(c, POLL_HI, r.next_u32());
            }
        }
    }

    #[test]
    fn bank_monitor_count_playing_boundary() {
        run_calls(
            old_count_playing,
            new_count_playing,
            0x002a_d730,
            64,
            &|c, r, seed| {
                setup_instances(c, r, seed);
                let starts = INSTANCES + 0xc0 * (seed % 64);
                put32(c, starts + 8, 0);
                put32(c, POLL_STARTS, starts);
                for i in 0..64u32 {
                    adopt_stale::<BankMonitorInstance>(c, INSTANCES + 0xc0 * i);
                }
                setup_poll(c, r, seed);
                let unwind = match seed % 16 {
                    0 => 0,
                    1 => 31,
                    2 => 63,
                    _ => u32::MAX,
                };
                put32(c, CFG_UNWIND, unwind);
                c.g[A0][0] = sx(MON_OBJ);
            },
        );
    }

    v0_pair!(
        old_count_active,
        new_count_active,
        ssx3_ee::s08::f_002ad7a8__generated,
        a_bank_monitor_count_active
    );

    #[test]
    fn bank_monitor_count_active_boundary() {
        run_calls(
            old_count_active,
            new_count_active,
            0x002a_d7a8,
            64,
            &|c, r, seed| {
                setup_instances(c, r, seed);
                setup_poll(c, r, seed);
                let unwind = match seed % 16 {
                    0 => 0,
                    1 => 31,
                    2 => 63,
                    _ => u32::MAX,
                };
                put32(c, CFG_UNWIND, unwind);
                c.g[A0][0] = sx(MON_OBJ);
            },
        );
    }

    // --- PATH_PlatAlloc / PATH_PlatFree. -------------------------------------------------------
    // PATH_PlatAlloc branches: hook null (returns 0), hook installed (calls it with the name,
    // size and 0; journals the whole v0, normal and unwinding).
    v0_pair!(
        old_plat_alloc,
        new_plat_alloc,
        ssx3_ee::s08::f_002adfc8__generated,
        a_path_plat_alloc
    );

    #[test]
    fn path_plat_alloc_boundary() {
        run_calls(
            old_plat_alloc,
            new_plat_alloc,
            0x002a_dfc8,
            64,
            &|c, r, seed| {
                let gp = c.g[GP][0] as u32;
                put32(
                    c,
                    gp.wrapping_add(0x69c),
                    if seed % 4 == 0 { 0 } else { ALLOC_TARGET },
                );
                put32(c, FORCE_ALLOC, r.next_u32());
                // The hooked target is called at CFG_CALLS 0; unwind there on some seeds.
                if seed % 5 == 0 {
                    put32(c, CFG_UNWIND, 0);
                }
                c.g[A0][0] = sx(r.next_u32());
            },
        );
    }

    // PATH_PlatFree branch: the single MEM_Free call with the block forwarded, normal and
    // unwinding (void; RAM call log and stack spill journaling are compared).
    fn old_plat_free(c: &mut Cpu) {
        ssx3_ee::s08::f_002ae000__generated(c);
    }
    fn new_plat_free(c: &mut Cpu) {
        a_path_plat_free(c);
    }

    #[test]
    fn path_plat_free_boundary() {
        run_calls(
            old_plat_free,
            new_plat_free,
            0x002a_e000,
            32,
            &|c, r, seed| {
                if seed % 4 == 0 {
                    put32(c, CFG_UNWIND, 0);
                }
                c.g[A0][0] = sx(DATA + 0x12000 + 4 * (r.next_u32() & 0x3f));
            },
        );
    }

    // --- PATH_PlatGetTrackPosition. ------------------------------------------------------------
    // Branches: null slot (reads through 0x50), clean player, dirty player (refresh called), and a
    // refresh that repoints the slot table / changes the buffered word, so the reloaded slot
    // pointer and +0x50 are observed; unwinds in the refresh call; negative word sign extension.
    v0_pair!(
        old_get_track_position,
        new_get_track_position,
        ssx3_ee::s08::f_002aea38__generated,
        a_path_plat_get_track_position
    );

    #[test]
    fn path_plat_get_track_position_boundary() {
        run_calls(
            old_get_track_position,
            new_get_track_position,
            0x002a_ea38,
            96,
            &|c, r, seed| {
                let idx = seed % 8;
                for i in 0..8u32 {
                    put32(c, PATH_PLAT_TRACKS + 4 * i, 0);
                }
                fill(c, r, PLAT_PLAYER, 0x80 / 4);
                fill(c, r, PLAT_PLAYER2, 0x80 / 4);
                put32(c, PLAT_PLAYER + PLAT_BUFFERED, r.next_u32());
                put32(c, PLAT_PLAYER2 + PLAT_BUFFERED, r.next_u32());
                let slot = if seed % 5 == 0 {
                    0
                } else {
                    put32(c, PATH_PLAT_TRACKS + 4 * idx, PLAT_PLAYER);
                    PLAT_PLAYER
                };
                let dirty = (seed / 5) % 2 == 0;
                if slot != 0 {
                    put8(c, slot + PLAT_DIRTY, if dirty { 1 } else { 0 });
                }
                if dirty && slot != 0 {
                    let mode = (seed / 10) % 4;
                    let mut mut_flags: u32 = 0;
                    if mode == 1 || mode == 3 {
                        mut_flags |= 1;
                        put32(c, REFRESH_AT1, PATH_PLAT_TRACKS + 4 * idx);
                        put32(c, REFRESH_VAL1, PLAT_PLAYER2);
                    }
                    if mode == 2 || mode == 3 {
                        mut_flags |= 2;
                        put32(c, REFRESH_AT2, PLAT_PLAYER + PLAT_BUFFERED);
                        put32(c, REFRESH_VAL2, r.next_u32());
                    }
                    put32(c, REFRESH_MUTATE, mut_flags);
                    if mut_flags & 1 != 0 && seed % 11 == 0 {
                        put32(c, REFRESH_VAL1, 0);
                    }
                    if seed % 13 == 0 {
                        put32(c, CFG_UNWIND, 0);
                    }
                }
                c.g[A0][0] = sx(idx);
            },
        );
    }

    // --- PATH_PlatFindQueuedById. --------------------------------------------------------------
    // Branches: null/clean/dirty slot, refresh call and its mutations of the platform table slot
    // (ignored: the saved player pointer is used) and of a request handle; signed request count
    // negative/zero/positive; match at first/middle/last entry, no match, and a key whose low
    // word matches but whose high word differs (whole 64-bit key compare); sign-extended
    // position; unwinds in the refresh call.
    v0_pair!(
        old_find_queued,
        new_find_queued,
        ssx3_ee::s08::f_002aeb40__generated,
        a_path_plat_find_queued_by_id
    );

    #[test]
    fn path_plat_find_queued_by_id_boundary() {
        run_calls(
            old_find_queued,
            new_find_queued,
            0x002a_eb40,
            112,
            &|c, r, seed| {
                let idx = seed % 8;
                for i in 0..8u32 {
                    put32(c, PATH_PLAT_TRACKS + 4 * i, 0);
                }
                fill(c, r, PLAT_PLAYER, 0x80 / 4);
                fill(c, r, PLAT_PLAYER2, 0x80 / 4);
                fill(c, r, PLAT_REQUESTS_AT, 8 * 3);
                let count: i8 = match seed % 7 {
                    0 => -2,
                    1 => -1,
                    2 => 0,
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    _ => 4,
                };
                put8(c, PLAT_PLAYER + PLAT_REQUEST_COUNT, count as u8);
                put8(c, PLAT_PLAYER2 + PLAT_REQUEST_COUNT, 1);
                put32(c, PLAT_PLAYER + PLAT_REQUESTS, PLAT_REQUESTS_AT);
                put32(c, PLAT_PLAYER2 + PLAT_REQUESTS, PLAT_REQUESTS_AT + 0x60);
                for k in 0..6u32 {
                    let at = PLAT_REQUESTS_AT + 12 * k;
                    let h = 0x100 + 7 * k;
                    put32(c, at + REQUEST_HANDLE, h);
                    put32(c, at + REQUEST_POSITION, r.next_u32());
                    if k == 1 {
                        put32(c, at + REQUEST_HANDLE, 0x1111);
                    }
                }
                let npos = count.max(0) as u32;
                let mut key: u64 = match seed % 5 {
                    0 if npos > 0 => 0x100,
                    1 if npos > 0 => 0x100 + 7 * (npos - 1),
                    2 if npos > 1 => 0x100 + 7 * 1,
                    3 => 0x999,
                    _ if npos > 0 => 0x100,
                    _ => 0x123,
                } as u64;
                if seed % 11 == 3 {
                    key = 0x0000_0001_0000_1111;
                }
                let slot_null = seed % 8 == 7;
                if !slot_null {
                    put32(c, PATH_PLAT_TRACKS + 4 * idx, PLAT_PLAYER);
                }
                if (seed / 8) % 3 == 0 && !slot_null {
                    put8(c, PLAT_PLAYER + PLAT_DIRTY, 1);
                    if seed % 4 == 0 {
                        put32(c, REFRESH_MUTATE, 1);
                        put32(c, REFRESH_AT1, PATH_PLAT_TRACKS + 4 * idx);
                        put32(c, REFRESH_VAL1, PLAT_PLAYER2);
                    } else if seed % 4 == 1 {
                        put32(c, REFRESH_MUTATE, 1);
                        put32(c, REFRESH_AT1, PLAT_REQUESTS_AT + 12 + REQUEST_HANDLE);
                        put32(c, REFRESH_VAL1, 0x100);
                    }
                    if seed % 9 == 0 {
                        put32(c, CFG_UNWIND, 0);
                    }
                } else if !slot_null {
                    put8(c, PLAT_PLAYER + PLAT_DIRTY, 0);
                }
                c.g[A0][0] = sx(idx);
                c.g[A1][0] = key;
            },
        );
    }
}
