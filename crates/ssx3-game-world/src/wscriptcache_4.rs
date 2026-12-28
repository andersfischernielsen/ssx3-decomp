//! `wscriptcache_4` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-4`): the script cache entry relocator and destructor, the cache
//! update/load forwarders, the entry-state getters, the halo-radius thunk and the identity
//! helper.
//!
//! The script cache header and its `0xc`-byte entries are typed state
//! (`ssx3_game_base::wscript_state::{WScriptCache, WScriptCacheEntry}`, issue #407): every entry
//! access goes through `read_cache_entry`/`with_cache_entry`, and a function that changes an entry
//! writes it back (`Cpu::sync_object`), since plugins read an entry's state and script data from
//! guest memory (`docs/plugins.md`). The array cookie count at `array - 0x10` and the loaded world
//! script block (`d`: cookie `0x1000` at `+0`, world checksum at `+0xc`, ten relocated table
//! pointers at `+0x14`..`+0x58`, counts at `+0x20`/`+0x28`/`+0x38`/`+0x44`/`+0x4c`/`+0x54`, and the
//! record tables) stay in guest RAM at their real layouts, reached through the named offsets below.
//! Calls into code that is still register-level stay `call_full` calls by address with whole 64-bit
//! argument lanes (same-unit callees included), so the call logs match the generated bodies'.
//!
//! `tWScriptCache_PollLoad` (0x003acad0) takes the async result by value
//! (`ssx3_game_sys::ea_stream_file::async_file_get_result_value`: the data pointer and the pack
//! size stay Rust values) and `tWScriptCache_Load` (0x003acbb8) builds the file name with the owned
//! `cBXString` cores (`ssx3_game_bx::bxstring::*_value`): neither keeps a guest stack frame.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (except the
//! held scratch frames above), stale argument registers for callees that ignore them, volatile
//! `v0` leftovers of the void bodies, and event back-edge timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::wscriptcache::read_cache;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::section_cache::SectionCache;
use ssx3_game_base::world::{Resource, resource, section_resource, world_cache};
use ssx3_game_base::wscript_state::{
    CACHE_ARRAY_HEADER, CACHE_ENTRY_SIZE, read_cache_entry, with_cache_entry,
};
use ssx3_game_bx::bxstring as bx;
use ssx3_game_sys::ea_stream_file::async_file_get_result_value;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const WORLD_HALO_RADIUS: u32 = 0x002e_27e8;
const T_WSCRIPT_CACHE_DTOR: u32 = 0x003a_ca70;
const T_WSCRIPT_CACHE_POLL_LOAD: u32 = 0x003a_cad0;
const T_WSCRIPT_CACHE_LOAD: u32 = 0x003a_cbb8;

const ASYNC_FILE_GET_STATUS: u32 = 0x003d_f980;
const EAC_GET_UNPACKED_SIZE: u32 = 0x003b_4818;
const EAC_UNPACK: u32 = 0x003b_47f8;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_COPY: u32 = 0x003e_6574;
const MEM_FREE: u32 = 0x0025_23a8;
const ASYNC_FILE_LOAD: u32 = 0x003d_f690;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cWScriptCache` is `crate::wscriptcache::WScriptCache` (typed state); its guest layout is
/// only written by the fixtures.
#[cfg(test)]
const WSC_CACHE_ENTRIES: u32 = 0x04;
#[cfg(test)]
const WSC_CACHE_COUNT: u32 = 0x08;
/// The entry stride and the array's count cookie before the first entry.
const WSC_ENTRY_STRIDE: u32 = CACHE_ENTRY_SIZE;
const WSC_ARRAY_COOKIE: u32 = CACHE_ARRAY_HEADER;
/// `gp + 0x1720` (`D_004A4810`), cleared by the cache destructor.
const GP_WSCRIPT_CACHE_GLOBAL: u32 = 0x1720;

/// The checksum of the loaded world: the section cache's first word points to what holds it.
const FILE_CHECKSUM: u32 = 0x04;

/// Loaded script block (`d`).
const WSD_COOKIE_VALUE: u64 = 0x1000;
const WSD_CHECKSUM: u32 = 0x0c;
const WSD_PTR_14: u32 = 0x14;
const WSD_PTR_1C: u32 = 0x1c;
const WSD_PTR_24: u32 = 0x24;
const WSD_PTR_2C: u32 = 0x2c;
const WSD_PTR_34: u32 = 0x34;
const WSD_PTR_3C: u32 = 0x3c;
const WSD_PTR_40: u32 = 0x40;
const WSD_PTR_48: u32 = 0x48;
const WSD_PTR_50: u32 = 0x50;
const WSD_PTR_58: u32 = 0x58;
const WSD_COUNT_20: u32 = 0x20;
const WSD_COUNT_28: u32 = 0x28;
const WSD_COUNT_38: u32 = 0x38;
const WSD_COUNT_44: u32 = 0x44;
const WSD_COUNT_4C: u32 = 0x4c;
const WSD_COUNT_54: u32 = 0x54;

/// Loop back-edge heads of the relocator and cache walks.
const RELOCATE_T38_HEAD: u32 = 0x003a_ce00;
const RELOCATE_T50_HEAD: u32 = 0x003a_ce38;
const RELOCATE_TRACK_HEAD: u32 = 0x003a_ce90;
const RELOCATE_TYPE_HEAD: u32 = 0x003a_cf58;
const RELOCATE_SPLINE_HEAD: u32 = 0x003a_cff0;
const RELOCATE_REC40_HEAD: u32 = 0x003a_d0b0;
const RELOCATE_REC54_HEAD: u32 = 0x003a_d0e0;
const WSCRIPT_CACHE_DTOR_HEAD: u32 = 0x003a_c930;
const WSCRIPT_CACHE_UPDATE_HEAD: u32 = 0x003a_c9a8;

// Strings and flags of the script file load.
const STR_WSCRIPT_FILE: u64 = 0x0049_5080;
const ALLOC_FLAGS: u64 = 0x2000_0000;
const STR_WSCRIPT_PATH: u64 = 0x004a_47c0;
const STR_WSCRIPT_EXT: u64 = 0x004a_4818;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A little-endian 32-bit load as the old `lwl`/`lwr` pair reads it.
fn read_unaligned32(c: &mut Cpu, addr: u32) -> u32 {
    let b0 = c.bus.read8(addr) as u32;
    let b1 = c.bus.read8(addr.wrapping_add(1)) as u32;
    let b2 = c.bus.read8(addr.wrapping_add(2)) as u32;
    let b3 = c.bus.read8(addr.wrapping_add(3)) as u32;
    b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
}

// --- tWScriptCache_Relocate (0x3accd8). -------------------------------------------------------

/// `void tWScriptCache_Relocate(Entry* e, World** wp, int index)` (0x3accd8): validate and
/// relocate a loaded world script block (`e + 8`): wrong-cookie or wrong-checksum blocks are
/// dropped (freed when the entry's streamed flag at `+2` is clear); a valid block has its ten
/// table pointers rebased, its `+0x3c` and `+0x50` tables relocated, its world-cache records
/// linked (tracks, type 1/3 records, splines) and its `+0x2c` (`0x40`-byte) and `+0x24`
/// (`0x54`-byte) records rebased. Always leaves the entry state at 3.
pub fn t_wscript_cache_relocate(
    c: &mut Cpu,
    entry_full: u64,
    world_full: u64,
    index_full: u64,
) -> R<()> {
    let entry = entry_full as u32;
    let world = world_full as u32;
    let index = index_full as u32;
    // One read of the entry: nothing below changes it before the closing writes (the record
    // loops reread `+8` in the old body; it still holds `d` there).
    let (d, streamed) = read_cache_entry(c, entry, |e| (e.script_header, e.streamed));
    if d != 0 {
        let cache = world_cache(c, world);
        let keep = if c.lhu(d) == WSD_COOKIE_VALUE {
            let file = c.read_object::<SectionCache, _>(cache, |s| s.file);
            let id = rd32(c, d.wrapping_add(WSD_CHECKSUM));
            let expected = rd32(c, file.wrapping_add(FILE_CHECKSUM));
            id == expected
        } else {
            false
        };
        if !keep {
            if streamed == 0 {
                call_full(c, EA_MEM_FREE, [sx(d), 0, 0, 0, 0, 0, 0, 0])?;
            }
            with_cache_entry(c, entry, |e| e.script_header = 0);
        } else {
            for off in [
                WSD_PTR_14, WSD_PTR_1C, WSD_PTR_24, WSD_PTR_2C, WSD_PTR_34, WSD_PTR_3C, WSD_PTR_40,
                WSD_PTR_48, WSD_PTR_50, WSD_PTR_58,
            ] {
                let v = rd32(c, d.wrapping_add(off));
                wr32(c, d.wrapping_add(off), d.wrapping_add(v));
            }

            // The `+0x3c` table entries (`+0x38` count) add the block base.
            let count = c.lw(d.wrapping_add(WSD_COUNT_38)) as i64;
            if count > 0 {
                let mut t = rd32(c, d.wrapping_add(WSD_PTR_3C));
                let mut i: i64 = 0;
                loop {
                    let v = rd32(c, t);
                    i = (i as u32).wrapping_add(1) as i32 as i64;
                    wr32(c, t, d.wrapping_add(v));
                    let count = c.lw(d.wrapping_add(WSD_COUNT_38)) as i64;
                    let more = i < count;
                    t = t.wrapping_add(4);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, RELOCATE_T38_HEAD);
                    }
                }
            }

            // The `+0x50` table entries (`+0x4c` count) add the `+0x40` base pointer.
            let count = c.lw(d.wrapping_add(WSD_COUNT_4C)) as i64;
            if count > 0 {
                let mut i: i64 = 0;
                loop {
                    let base = rd32(c, d.wrapping_add(WSD_PTR_40));
                    let table = rd32(c, d.wrapping_add(WSD_PTR_50));
                    let slot = table.wrapping_add((i as u32).wrapping_shl(2));
                    let v = rd32(c, slot);
                    wr32(c, slot, base.wrapping_add(v));
                    i = (i as u32).wrapping_add(1) as i32 as i64;
                    let count = c.lw(d.wrapping_add(WSD_COUNT_4C)) as i64;
                    if !(i < count) {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, RELOCATE_T50_HEAD);
                    }
                }
            }

            // Track entries (`+0x44` count): link each resolved record to its table entry.
            let count = c.lw(d.wrapping_add(WSD_COUNT_44)) as i64;
            if count > 0 {
                let slot = index & 0xff;
                let mut i: i64 = 0;
                loop {
                    let o = section_resource(c, cache, Resource::Instance, slot, i as u32);
                    let p48 = rd32(c, d.wrapping_add(WSD_PTR_48));
                    let idx = c.lhu(p48.wrapping_add((i as u32).wrapping_shl(1))) as u32;
                    let p50 = rd32(c, d.wrapping_add(WSD_PTR_50));
                    let x = rd32(c, p50.wrapping_add(idx.wrapping_mul(4)));
                    c.sw(o.wrapping_add(0x88), x as u64);
                    let word = c.lw(x.wrapping_add(4));
                    let masked = word & 0xffff_ffff_ffff_0000;
                    let hi = sx((((masked as u32) as i32) >> 16) as u32);
                    c.sw(o.wrapping_add(8), masked | hi | 2);
                    i = (i as u32).wrapping_add(1) as i32 as i64;
                    let count = c.lw(d.wrapping_add(WSD_COUNT_44)) as i64;
                    if !(i < count) {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, RELOCATE_TRACK_HEAD);
                    }
                }
            }

            // Type 1/3 table entries (`+0x4c` count) resolve `+0xc`; other types clear it.
            let count = c.lw(d.wrapping_add(WSD_COUNT_4C)) as i64;
            if count > 0 {
                let mut i: i64 = 0;
                loop {
                    let table = rd32(c, d.wrapping_add(WSD_PTR_50));
                    let r = rd32(c, table.wrapping_add((i as u32).wrapping_shl(2)));
                    let ty = c.lw(r);
                    if ty == 1 || ty == 3 {
                        let reference = rd32(c, r.wrapping_add(0x0c));
                        let resolved = resource(c, cache, Resource::Kind12, reference);
                        c.sw(r.wrapping_add(0x0c), resolved as u64);
                    } else {
                        c.sw(r.wrapping_add(0x0c), 0);
                    }
                    i = (i as u32).wrapping_add(1) as i32 as i64;
                    let count = c.lw(d.wrapping_add(WSD_COUNT_4C)) as i64;
                    if !(i < count) {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, RELOCATE_TYPE_HEAD);
                    }
                }
            }

            // Spline pairs (`+0x54` count, table at `+0x58`): two halfwords per record.
            let count = c.lw(d.wrapping_add(WSD_COUNT_54)) as i64;
            if count > 0 {
                let mut i: i64 = 0;
                loop {
                    let o = section_resource(c, cache, Resource::Spline, index & 0xff, i as u32);
                    let p58 = rd32(c, d.wrapping_add(WSD_PTR_58));
                    let addr = p58.wrapping_add((i as u32).wrapping_shl(2));
                    let word = read_unaligned32(c, addr);
                    i = (i as u32).wrapping_add(1) as i32 as i64;
                    let more = i < count;
                    let hi = (word >> 16) as u16 as i16 as i64;
                    c.sw(o.wrapping_add(0x28), hi as u64);
                    let a = word & 0xffff;
                    c.sw(o.wrapping_add(0x1c), (a.wrapping_shl(16) | a) as u64);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, RELOCATE_SPLINE_HEAD);
                    }
                }
            }

            // `+0x2c` records (`0x40` bytes each, field `+8`, count `+0x28`).
            let count = c.lw(d.wrapping_add(WSD_COUNT_28)) as i64;
            if count > 0 {
                let mut r = rd32(c, d.wrapping_add(WSD_PTR_2C));
                let mut remaining = count;
                loop {
                    let offset = rd32(c, r.wrapping_add(8));
                    remaining -= 1;
                    c.sw(r.wrapping_add(8), sx(d.wrapping_add(offset)));
                    let more = remaining != 0;
                    r = r.wrapping_add(0x40);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, RELOCATE_REC40_HEAD);
                    }
                }
            }

            // `+0x24` records (`0x54` bytes each, field `+8`, count `+0x20`).
            let count = c.lw(d.wrapping_add(WSD_COUNT_20)) as i64;
            if count > 0 {
                let mut r = rd32(c, d.wrapping_add(WSD_PTR_24));
                let mut remaining = count;
                loop {
                    let offset = rd32(c, r.wrapping_add(8));
                    remaining -= 1;
                    c.sw(r.wrapping_add(8), sx(d.wrapping_add(offset)));
                    let more = remaining != 0;
                    r = r.wrapping_add(0x54);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, RELOCATE_REC54_HEAD);
                    }
                }
            }
        }
    }
    with_cache_entry(c, entry, |e| e.state = 3);
    c.sync_object(entry);
    Ok(())
}

// --- World_ChunkResolveHook (0x3ad230). --------------------------------------------------------

/// `float World_ChunkResolveHook(int type)` (0x3ad230): forwarding thunk to
/// `cLensFxMan_getHaloRadius` (0x2e27e8); all four incoming argument lanes are forwarded and
/// the callee's whole `v0` is returned.
pub fn world_chunk_resolve_hook(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call_full(c, WORLD_HALO_RADIUS, [a0, a1, a2, a3, 0, 0, 0, 0])
}

// --- tWScriptCache_GetGlobalCount / tWScriptCache_GetGlobals (0x3adc80 / 0x3adcb0). -----------

/// `int tWScriptCache_GetGlobalCount(Entry* self)` (0x3adc80): when the entry state at `+0` is 3
/// and its script data at `+8` is non-null, the word at data `+0x10`; else 0.
pub fn t_w_script_cache_get_global_count(c: &mut Cpu, self_full: u64) -> u32 {
    loaded_data_word(c, self_full as u32, 0x10)
}

/// `int* tWScriptCache_GetGlobals(Entry* self)` (0x3adcb0): when the entry state at `+0` is 3
/// and its script data at `+8` is non-null, the word at data `+0x14`; else 0.
pub fn w_script_cache_get_globals(c: &mut Cpu, self_full: u64) -> u32 {
    loaded_data_word(c, self_full as u32, 0x14)
}

/// The word at `offset` of the entry's script data when the entry is loaded (state 3) and has
/// data; else 0.
fn loaded_data_word(c: &mut Cpu, entry: u32, offset: u32) -> u32 {
    let (state, data) = read_cache_entry(c, entry, |e| (e.state, e.script_header));
    if state != 3 || data == 0 {
        return 0;
    }
    rd32(c, data.wrapping_add(offset))
}

// --- cWScriptCache_dtor (0x3ac8f0). ------------------------------------------------------------

/// `void cWScriptCache_dtor(cWScriptCache* self, int flags)` (0x3ac8f0): destroy the entries
/// from the last to the first (`tWScriptCache_dtor` at 0x3aca70, following the array pointer
/// reloaded at `self+4` after each call), free the array header (`array - 0x10` through
/// `EA_MemFree` 0x317e98), clear `gp + 0x1720`, and delete the whole incoming `self` when
/// `flags & 1`.
pub fn cwscript_cache_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let this = self_full as u32;
    let array = read_cache(c, this).entries;
    if array != 0 {
        let count = c.lw(array.wrapping_sub(WSC_ARRAY_COOKIE));
        let prod = (count as u32).wrapping_mul(WSC_ENTRY_STRIDE);
        let end = array.wrapping_add(prod);
        if array != end {
            let mut p = end.wrapping_sub(WSC_ENTRY_STRIDE);
            loop {
                let _ = call_full(c, T_WSCRIPT_CACHE_DTOR, [sx(p), 0, 0, 0, 0, 0, 0, 0])?;
                let cur = read_cache(c, this).entries;
                let more = cur != p;
                p = p.wrapping_sub(WSC_ENTRY_STRIDE);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, WSCRIPT_CACHE_DTOR_HEAD);
                }
            }
        }
        let array_now = read_cache(c, this).entries;
        let block = sx(array_now.wrapping_sub(WSC_ARRAY_COOKIE));
        let _ = call_full(c, EA_MEM_FREE, [block, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw((c.g[GP][0] as u32).wrapping_add(GP_WSCRIPT_CACHE_GLOBAL), 0);
    if (flags_full & 1) != 0 {
        let _ = call_full(c, BUILTIN_DELETE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cWScriptCache_Update (0x3ac980). ----------------------------------------------------------

/// `void cWScriptCache_Update(cWScriptCache* self)` (0x3ac980): poll each of the `count` entries
/// (`tWScriptCache_PollLoad` at 0x3acad0), reloading the array pointer and count at their old
/// points (`self+4`, `self+8`) around each call, entry stride `0xc`.
pub fn cwscript_cache_update(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    if read_cache(c, this).count == 0 {
        return Ok(());
    }
    let mut i: u64 = 0;
    let mut offset: u32 = 0;
    loop {
        let base = read_cache(c, this).entries;
        i = sx((i as u32).wrapping_add(1));
        let entry = sx(base.wrapping_add(offset));
        let _ = call_full(c, T_WSCRIPT_CACHE_POLL_LOAD, [entry, 0, 0, 0, 0, 0, 0, 0])?;
        let count = sx(read_cache(c, this).count);
        let more = i < count;
        offset = offset.wrapping_add(WSC_ENTRY_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, WSCRIPT_CACHE_UPDATE_HEAD);
        }
    }
    Ok(())
}

// --- cWScriptCache_Load (0x3ac9e0). ------------------------------------------------------------

/// `void cWScriptCache_Load(cWScriptCache* self, int index, int fileNum)` (0x3ac9e0): forward
/// entry `index` (`array + index * 0xc` at `self+4`) and the whole `fileNum` lane to
/// `tWScriptCache_Load` (0x3acbb8).
pub fn cwscript_cache_load(c: &mut Cpu, self_full: u64, index_full: u64, file_full: u64) -> R<()> {
    let this = self_full as u32;
    let entry = sx(read_cache(c, this).entry_addr(index_full as u32));
    let _ = call_full(
        c,
        T_WSCRIPT_CACHE_LOAD,
        [entry, file_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- tWScriptCache_PollLoad (0x3acad0). --------------------------------------------------------

/// `void tWScriptCache_PollLoad(Entry* self)` (0x3acad0): when the entry state at `+0` is 1 and
/// `AsyncFile_GetStatus(handle)` (0x3df980) answers 1, take the async result (by value: the data
/// pointer and the pack size; a handle the file layer does not know leaves both 0), allocate and
/// unpack or copy the script data into the entry at `+8` (`EAC_GetUnpackedSize` 0x3b4818,
/// `operator new` 0x317e30, `EAC_Unpack` 0x3b47f8, `EA_MemCopy` 0x3e6574), free the pack buffer
/// with `MEM_free` (0x2523a8), and set the state to 2.
pub fn twscript_cache_poll_load(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let (state, handle) = read_cache_entry(c, this, |e| (e.state, e.async_handle));
    if state != 1 {
        return Ok(());
    }
    // `AsyncFile_GetStatus` does not change the entry: the handle the old body reloads after it
    // is this one.
    let handle = handle as i64 as u64;
    let status = call_full(c, ASYNC_FILE_GET_STATUS, [handle, 0, 0, 0, 0, 0, 0, 0])?;
    if status != 1 {
        return Ok(());
    }
    let read = async_file_get_result_value(c, handle)?
        .read
        .unwrap_or_default();
    let data = sx(read.data);
    let size = sx(read.bytes);
    if data != 0 && (size as i64) > 0 {
        let unpacked = call_full(c, EAC_GET_UNPACKED_SIZE, [data, 0, 0, 0, 0, 0, 0, 0])?;
        if (unpacked as i64) > 0 {
            let buffer = call_full(
                c,
                OPERATOR_NEW_NAMED,
                [unpacked, STR_WSCRIPT_FILE, ALLOC_FLAGS, 0, 0, 0, 0, 0],
            )?;
            with_cache_entry(c, this, |e| e.script_header = buffer as u32);
            call_full(c, EAC_UNPACK, [data, buffer, 0, 0, 0, 0, 0, 0])?;
        } else {
            let buffer = call_full(
                c,
                OPERATOR_NEW_NAMED,
                [size, STR_WSCRIPT_FILE, ALLOC_FLAGS, 0, 0, 0, 0, 0],
            )?;
            with_cache_entry(c, this, |e| e.script_header = buffer as u32);
            call_full(c, EA_MEM_COPY, [buffer, data, size, 0, 0, 0, 0, 0])?;
        }
        call_full(c, MEM_FREE, [data, 0, 0, 0, 0, 0, 0, 0])?;
    }
    with_cache_entry(c, this, |e| e.state = 2);
    c.sync_object(this);
    Ok(())
}

// --- tWScriptCache_Load (0x3acbb8). ------------------------------------------------------------

/// `void tWScriptCache_Load(Entry* self, int fileNum)` (0x3acbb8): clear the streamed flag at
/// `+2`, build the file name (`str_bar_e` 0x4a47c0 + the `cBXString` at `file`, then + `str_ssf`
/// 0x4a4818) as owned `cBXString` values, start `AsyncFile_Load(name, 0x100)` (0x3df690), store
/// the handle at `+4`, destroy both strings, and set the state at `+0` to 1 for a positive
/// signed handle else 2.
pub fn twscript_cache_load(c: &mut Cpu, self_full: u64, file_full: u64) -> R<()> {
    let this = self_full as u32;
    with_cache_entry(c, this, |e| e.streamed = 0);
    let file_text = c.lw(file_full as u32) as u32;
    let b = bx::bx_string_op_plus_cstr_str_value(c, STR_WSCRIPT_PATH, file_text)?;
    let a = bx::bx_string_op_plus_str_cstr_value(c, b, STR_WSCRIPT_EXT)?;
    // The entry keeps the handle's low word; the state follows its sign.
    let handle = call_full(c, ASYNC_FILE_LOAD, [sx(a), 0x100, 0, 0, 0, 0, 0, 0])? as u32 as i32;
    with_cache_entry(c, this, |e| e.async_handle = handle);
    bx::bx_string_dtor_value(c, a)?;
    bx::bx_string_dtor_value(c, b)?;
    with_cache_entry(c, this, |e| e.state = if handle > 0 { 1 } else { 2 });
    c.sync_object(this);
    Ok(())
}

// --- World_ReturnSelf (0x3ad250). --------------------------------------------------------------

/// `void* World_ReturnSelf(void* self, ...)` (0x3ad250): the identity of its whole first
/// argument lane; the vararg spill frame of the old body is private stack scratch.
pub fn world_return_self(self_full: u64) -> u64 {
    self_full
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn done_r_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_t_wscript_cache_relocate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = t_wscript_cache_relocate(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_world_chunk_resolve_hook(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_chunk_resolve_hook(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_r_u64(c, ra, r);
}

fn a_t_w_script_cache_get_global_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = t_w_script_cache_get_global_count(c, arg64(c, 0));
    done_u32(c, ra, v);
}

fn a_w_script_cache_get_globals(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = w_script_cache_get_globals(c, arg64(c, 0));
    done_u32(c, ra, v);
}

fn a_cwscript_cache_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cwscript_cache_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cwscript_cache_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cwscript_cache_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_cwscript_cache_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cwscript_cache_load(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_twscript_cache_poll_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twscript_cache_poll_load(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_twscript_cache_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twscript_cache_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_world_return_self(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_return_self(arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_ccd8,
        a_t_wscript_cache_relocate,
        "tWScriptCache_Relocate",
    ),
    (
        0x003a_d230,
        a_world_chunk_resolve_hook,
        "World_ChunkResolveHook",
    ),
    (
        0x003a_dc80,
        a_t_w_script_cache_get_global_count,
        "tWScriptCache_GetGlobalCount",
    ),
    (
        0x003a_dcb0,
        a_w_script_cache_get_globals,
        "tWScriptCache_GetGlobals",
    ),
    (0x003a_c8f0, a_cwscript_cache_dtor, "cWScriptCache_dtor"),
    (0x003a_c980, a_cwscript_cache_update, "cWScriptCache_Update"),
    (0x003a_c9e0, a_cwscript_cache_load, "cWScriptCache_Load"),
    (
        0x003a_cad0,
        a_twscript_cache_poll_load,
        "tWScriptCache_PollLoad",
    ),
    (0x003a_cbb8, a_twscript_cache_load, "tWScriptCache_Load"),
    (0x003a_d250, a_world_return_self, "World_ReturnSelf"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::difftest::{hold_live, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptCacheEntry;

    /// `cWScriptCacheEntry` fields (the guest layout the fixtures write).
    const WSC_ENTRY_STATE: u32 = 0x00;
    const WSC_ENTRY_STREAMED: u32 = 0x02;
    const WSC_ENTRY_HANDLE: u32 = 0x04;
    const WSC_ENTRY_DATA: u32 = 0x08;

    /// The cache's sections, and a section's tables of instances, splines and kind 12.
    const WORLD_SETS: u32 = 0x08;
    const SET_TRACK_TABLE: u32 = 0x1c;
    const SET_SPLINE_TABLE: u32 = 0x44;
    const SET_TYPE_TABLE: u32 = 0x64;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `wscriptcache_4`).
    const GATE: u32 = DATA + 0x4390;
    const MAGIC: u32 = 0x5e30_000e;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const CFG_STATUS: u32 = CFG + 0x00;
    const CFG_UNPACKED: u32 = CFG + 0x08;
    const CFG_NEW: u32 = CFG + 0x10;
    const CFG_LOAD_HANDLE: u32 = CFG + 0x18;
    const CFG_DATA: u32 = CFG + 0x20;
    const CFG_SIZE: u32 = CFG + 0x24;
    const CFG_SELF: u32 = CFG + 0x28;
    const CFG_MUTATE: u32 = CFG + 0x2c;
    const CFG_NEW_COUNT: u32 = CFG + 0x30;
    const CFG_NEW_ARRAY: u32 = CFG + 0x34;
    const CFG_DTOR_MUTATE: u32 = CFG + 0x38;
    const CFG_HEAP_NEXT: u32 = CFG + 0x40;
    const CFG_SLOT: u32 = CFG + 0x48;

    const ENTRY: u32 = BASE + 0x1000;
    const WORLD_CELL: u32 = BASE + 0x1100;
    // The cache (`*WORLD_CELL`) owns its 0x1c00 bytes: nothing else may lie inside.
    const WORLD: u32 = BASE + 0x3_0000;
    const APP: u32 = BASE + 0x1300;
    const SETS: u32 = BASE + 0x1400;
    const SET: u32 = BASE + 0x1500;
    const TRACK_TABLE: u32 = BASE + 0x1600;
    const SPLINE_TABLE: u32 = BASE + 0x1640;
    const TYPE_TABLE: u32 = BASE + 0x1680;
    const D: u32 = BASE + 0x4000;

    // Script-block fixture offsets (relative to D).
    const D_T3C: u32 = 0x300;
    const D_T48: u32 = 0x320;
    const D_T50: u32 = 0x340;
    const D_PAIRS: u32 = 0x400;
    const D_REC54: u32 = 0x500;
    const D_REC40: u32 = 0x700;
    const D_BASE40: u32 = 0x900;
    const D_RECS: u32 = 0xa00;
    const D_TRACK_RECS: u32 = 0x1000;
    const D_SPLINE_RECS: u32 = 0x1500;

    const SELF: u32 = BASE + 0x10000;
    const ARRAY: u32 = BASE + 0x20000;
    const SECOND_ARRAY: u32 = BASE + 0x21000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn table_word(addr: u32) -> u32 {
        (addr >> 2).wrapping_shl(8)
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_ret {
        ($name:ident, $shard:ident, $gen:ident, $slot:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                c.g[V0][0] = c.bus.read64($slot);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    macro_rules! gated_void {
        ($name:ident, $shard:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    gated_void!(fake_ea_mem_free, s10, f_00317e98__generated);
    gated_void!(fake_builtin_delete, s10, f_00317e50__generated);
    gated_void!(fake_entry_load, s13, f_003acbb8__generated);
    gated_ret!(fake_async_status, s14, f_003df980__generated, CFG_STATUS);
    gated_ret!(fake_unpacked_size, s13, f_003b4818__generated, CFG_UNPACKED);
    gated_ret!(fake_async_load, s14, f_003df690__generated, CFG_LOAD_HANDLE);
    gated_void!(fake_eac_unpack, s13, f_003b47f8__generated);
    gated_void!(fake_mem_copy, s14, f_003e6574__generated);
    gated_void!(fake_mem_free, s06, f_002523a8__generated);
    gated_void!(fake_mutex_lock, s14, f_003e5700__generated);
    gated_void!(fake_mutex_unlock, s14, f_003e5760__generated);
    gated_void!(fake_file_free, s14, f_003defc0__generated);
    gated_ret!(fake_from_handle, s14, f_003def70__generated, CFG_SLOT);

    /// `operator new`: the one answer in `CFG_NEW`, or (the `cBXString` fixture) a bump
    /// allocator over `CFG_HEAP_NEXT`.
    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let next = c.bus.read32(CFG_HEAP_NEXT);
        c.g[V0][0] = if next != 0 {
            c.bus.write32(CFG_HEAP_NEXT, next.wrapping_add(0x80));
            next as u64
        } else {
            c.bus.read64(CFG_NEW)
        };
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = u32::min(c.g[A2][0] as u32, 0x400);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        let ptr = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x400 && c.bus.read8(ptr.wrapping_add(n)) != 0 {
            n += 1;
        }
        c.g[V0][0] = n as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_wscript_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_wscript_dtor),
                ssx3_ee::s13::f_003aca70__generated,
            );
        }
        if c.bus.read32(CFG_DTOR_MUTATE) != 0 {
            let self_addr = c.bus.read32(CFG_SELF);
            let p = c.g[A0][0] as u32;
            c.bus.write32(self_addr.wrapping_add(WSC_CACHE_ENTRIES), p);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_poll_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_poll_load),
                ssx3_ee::s13::f_003acad0__generated,
            );
        }
        if c.bus.read32(CFG_MUTATE) != 0 {
            let self_addr = c.bus.read32(CFG_SELF);
            let count = c.bus.read32(CFG_NEW_COUNT);
            let array = c.bus.read32(CFG_NEW_ARRAY);
            c.bus
                .write32(self_addr.wrapping_add(WSC_CACHE_COUNT), count);
            c.bus
                .write32(self_addr.wrapping_add(WSC_CACHE_ENTRIES), array);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_async_result(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_async_result),
                ssx3_ee::s14::f_003df9d8__generated,
            );
        }
        let data = c.bus.read32(CFG_DATA);
        let size = c.bus.read32(CFG_SIZE);
        let data_ptr = c.g[A1][0] as u32;
        let size_ptr = c.g[A2][0] as u32;
        c.bus.write32(data_ptr, data);
        c.bus.write32(size_ptr, size);
        // The real call also marks a found, uncancelled request as waited for (`+0xc`), which the
        // typed side's owned core does too.
        let slot = c.bus.read64(CFG_SLOT) as u32;
        if slot != 0 {
            c.bus.write32(slot.wrapping_add(0xc), 1);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ea_mem_free,
                prev_cell(fake_ea_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ACA70),
                fake_wscript_dtor,
                prev_cell(fake_wscript_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ACAD0),
                fake_poll_load,
                prev_cell(fake_poll_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ACBB8),
                fake_entry_load,
                prev_cell(fake_entry_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF980),
                fake_async_status,
                prev_cell(fake_async_status),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF9D8),
                fake_async_result,
                prev_cell(fake_async_result),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4818),
                fake_unpacked_size,
                prev_cell(fake_unpacked_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B47F8),
                fake_eac_unpack,
                prev_cell(fake_eac_unpack),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_mem_copy,
                prev_cell(fake_mem_copy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF690),
                fake_async_load,
                prev_cell(fake_async_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5700),
                fake_mutex_lock,
                prev_cell(fake_mutex_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5760),
                fake_mutex_unlock,
                prev_cell(fake_mutex_unlock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DEFC0),
                fake_file_free,
                prev_cell(fake_file_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DEF70),
                fake_from_handle,
                prev_cell(fake_from_handle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- tWScriptCache_Relocate (0x003accd8). --------------------------------------------------
    // Branches: null data; wrong cookie with streamed 0 (free) and non-zero (no free); matching
    // cookie with checksum mismatch (free/no free); valid block with every count zero, positive
    // (1..3) and negative; resolve paths with present set, absent set, found and not-found table
    // words; type records 0, 1, 2, 3, 5 and -1; the track entry word mask with zero, high-bit
    // and arbitrary words; spline pairs with high and low halfwords; both record tables; the
    // loop event checks are not due at 60 Hz. Counts are bounded to 3.

    pair_void!(
        old_relocate,
        new_relocate,
        ssx3_ee::s13::f_003accd8__generated,
        a_t_wscript_cache_relocate
    );

    #[test]
    fn t_wscript_cache_relocate_boundary() {
        fakes::boundary_mapped(
            old_relocate,
            new_relocate,
            200,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_ccd8);
                let kind = seed % 10;
                let sub = seed / 10;
                fill(c, &mut r, ENTRY, 0x10 / 4);
                fill(c, &mut r, WORLD, 0x10 / 4);
                fill(c, &mut r, APP, 0x10 / 4);
                fill(c, &mut r, SETS, 0x10 / 4);
                fill(c, &mut r, SET, 0x80 / 4);
                fill(c, &mut r, D, 0x1800 / 4);

                put32(c, WORLD_CELL, WORLD);
                hold_live::<World>(c, WORLD_CELL);
                put32(c, WORLD, APP);
                put32(c, WORLD.wrapping_add(WORLD_SETS), SETS);
                let id = r.next_u32();
                put32(c, D.wrapping_add(WSD_CHECKSUM), id);
                let mismatch = kind == 3 || kind == 4;
                put32(
                    c,
                    APP.wrapping_add(FILE_CHECKSUM),
                    if mismatch { id ^ 0x8000_0000 } else { id },
                );

                put16(c, ENTRY.wrapping_add(WSC_ENTRY_STATE), r.next_u32() as u16);
                let streamed = match kind {
                    1 | 3 => 0u16,
                    2 | 4 => match sub % 3 {
                        0 => 1,
                        1 => 0xffff,
                        _ => 0x8000,
                    },
                    _ => r.next_u32() as u16,
                };
                put16(c, ENTRY.wrapping_add(WSC_ENTRY_STREAMED), streamed);
                put32(c, ENTRY.wrapping_add(WSC_ENTRY_HANDLE), r.next_u32());
                put32(
                    c,
                    ENTRY.wrapping_add(WSC_ENTRY_DATA),
                    if kind == 0 { 0 } else { D },
                );
                put16(
                    c,
                    D,
                    if kind == 1 || kind == 2 {
                        0x1001
                    } else {
                        0x1000
                    },
                );

                let count_for = |shift: u32| -> u32 {
                    match kind {
                        5 => 0,
                        6 => 1 + ((sub + shift) % 3),
                        7 => {
                            if (sub + shift) % 2 == 0 {
                                0xffff_ffff
                            } else {
                                1 + ((sub + shift) % 2)
                            }
                        }
                        8 => 1 + ((sub + shift) % 2),
                        _ => 1 + ((sub + shift) % 3),
                    }
                };
                put32(c, D.wrapping_add(WSD_COUNT_38), count_for(0));
                put32(c, D.wrapping_add(WSD_COUNT_4C), count_for(1));
                put32(c, D.wrapping_add(WSD_COUNT_44), count_for(2));
                put32(c, D.wrapping_add(WSD_COUNT_54), count_for(3));
                put32(c, D.wrapping_add(WSD_COUNT_28), count_for(4));
                put32(c, D.wrapping_add(WSD_COUNT_20), count_for(5));

                put32(c, D.wrapping_add(WSD_PTR_14), 0x100);
                put32(c, D.wrapping_add(WSD_PTR_1C), 0x104);
                put32(c, D.wrapping_add(WSD_PTR_24), D_REC54);
                put32(c, D.wrapping_add(WSD_PTR_2C), D_REC40);
                put32(c, D.wrapping_add(WSD_PTR_34), 0x108);
                put32(c, D.wrapping_add(WSD_PTR_3C), D_T3C);
                put32(c, D.wrapping_add(WSD_PTR_40), D_BASE40);
                put32(c, D.wrapping_add(WSD_PTR_48), D_T48);
                put32(c, D.wrapping_add(WSD_PTR_50), D_T50);
                put32(c, D.wrapping_add(WSD_PTR_58), D_PAIRS);

                for i in 0..4u32 {
                    put32(c, D + D_T3C + i * 4, 0x200 + i * 0x10);
                    put16(c, D + D_T48 + i * 2, ((i + sub) % 4) as u16);
                    put32(c, D + D_T50 + i * 4, D_RECS - D_BASE40 + i * 0x100);
                    put32(c, D + D_PAIRS + i * 4, r.next_u32());
                    put32(c, D + D_REC54 + i * 0x54 + 8, r.next_u32());
                    put32(c, D + D_REC40 + i * 0x40 + 8, r.next_u32());
                    let rec = D + D_RECS + i * 0x100;
                    let ty = match ((sub + i) % 6) as u32 {
                        0 => 0u32,
                        1 => 1,
                        2 => 2,
                        3 => 3,
                        4 => 5,
                        _ => 0xffff_ffff,
                    };
                    put32(c, rec, ty);
                    let word = match ((seed + i) % 4) as u32 {
                        0 => 0u32,
                        1 => 0x8000_0000,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    put32(c, rec + 4, word);
                    let ref_slot = if kind == 8 { 1 } else { ((sub + i) % 2) * 2 };
                    let ref_index = (sub + i) % 3;
                    put32(c, rec + 0x0c, (ref_index << 8) | ref_slot);
                }

                let index_slot = if kind == 8 { 1 } else { (sub % 2) * 2 };
                for s in 0..4u32 {
                    put32(c, SETS + s * 4, if kind == 8 && s == 1 { 0 } else { SET });
                }
                put32(c, SET.wrapping_add(SET_TRACK_TABLE), TRACK_TABLE);
                put32(c, SET.wrapping_add(SET_SPLINE_TABLE), SPLINE_TABLE);
                put32(c, SET.wrapping_add(SET_TYPE_TABLE), TYPE_TABLE);

                for i in 0..4u32 {
                    let track_word = if kind == 8 || (kind == 9 && (sub + i) % 2 == 0) {
                        0
                    } else {
                        table_word(D + D_TRACK_RECS + i * 0x100)
                    };
                    put32(c, TRACK_TABLE + i * 4, track_word);
                    let spline_word = if kind == 8 || (kind == 9 && (sub + i) % 3 == 0) {
                        0
                    } else {
                        table_word(D + D_SPLINE_RECS + i * 0x40)
                    };
                    put32(c, SPLINE_TABLE + i * 4, spline_word);
                    let type_word = if kind == 8 || (kind == 9 && (sub + i) % 2 == 0) {
                        0
                    } else {
                        table_word(D + D_SPLINE_RECS + i * 0x40)
                    };
                    put32(c, TYPE_TABLE + i * 4, type_word);
                }

                c.g[A0][0] = high_bits(&mut r, seed) | ENTRY as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | WORLD_CELL as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | index_slot as u64;
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<SectionCache>(c, &mut r, WORLD);
                maybe_stale::<WScriptCacheEntry>(c, &mut r, ENTRY);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- World_ChunkResolveHook (0x003ad230). --------------------------------------------------
    // Branches of the real callee cLensFxMan_getHaloRadius (0x2e27e8): a0 == 0x20, a0 == 0,
    // a0 == 0x10, a0 < 33 and a0 >= 33, with canonical and non-canonical whole lanes. All four
    // argument lanes are forwarded.

    pair_u64!(
        old_chunk_hook,
        new_chunk_hook,
        ssx3_ee::s13::f_003ad230__generated,
        a_world_chunk_resolve_hook
    );

    #[test]
    fn world_chunk_resolve_hook_boundary() {
        fakes::boundary_mapped(
            old_chunk_hook,
            new_chunk_hook,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_d230);
                let a0 = match seed % 8 {
                    0 => 0x20u64,
                    1 => 0x10,
                    2 => 0,
                    3 => 0x21,
                    4 => 0x8000_0020,
                    5 => 0xffff_ffff,
                    6 => 0xdead_beef_0000_0020,
                    _ => r.next_u32() as u64,
                };
                c.g[A0][0] = a0;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWScriptCache_GetGlobalCount (0x003adc80). --------------------------------------------
    // Leaf: state 3 with null data, state 3 with data (word `+0x10`, high-bit values) and states
    // other than 3 (0, 1, 2, -1).

    pair_u64!(
        old_global_count,
        new_global_count,
        ssx3_ee::s13::f_003adc80__generated,
        a_t_w_script_cache_get_global_count
    );

    #[test]
    fn t_w_script_cache_get_global_count_boundary() {
        fakes::boundary_mapped(
            old_global_count,
            new_global_count,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_dc80);
                fill(c, &mut r, SELF, 0x100 / 4);
                let state = match seed % 4 {
                    0 => 3u16,
                    1 => 0,
                    2 => 1,
                    _ => match (seed / 4) % 3 {
                        0 => 2,
                        1 => 0xffff,
                        _ => r.next_u32() as u16,
                    },
                };
                put16(c, SELF.wrapping_add(WSC_ENTRY_STATE), state);
                let data = match ((seed / 4) % 4) as u32 {
                    0 => 0,
                    1 => SELF + 0x40,
                    2 => SELF + 0x40,
                    _ => SELF + 0x80,
                };
                put32(c, SELF.wrapping_add(WSC_ENTRY_DATA), data);
                let word = match ((seed / 16) % 4) as u32 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, SELF + 0x40 + 0x10, word);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<WScriptCacheEntry>(c, &mut r, SELF);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWScriptCache_GetGlobals (0x003adcb0). -----------------------------------------------
    // Leaf: same branches as GetGlobalCount at data `+0x14`.

    pair_u64!(
        old_globals,
        new_globals,
        ssx3_ee::s13::f_003adcb0__generated,
        a_w_script_cache_get_globals
    );

    #[test]
    fn w_script_cache_get_globals_boundary() {
        fakes::boundary_mapped(
            old_globals,
            new_globals,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_dcb0);
                fill(c, &mut r, SELF, 0x100 / 4);
                let state = match seed % 4 {
                    0 => 3u16,
                    1 => 0,
                    2 => 1,
                    _ => match (seed / 4) % 3 {
                        0 => 2,
                        1 => 0xffff,
                        _ => r.next_u32() as u16,
                    },
                };
                put16(c, SELF.wrapping_add(WSC_ENTRY_STATE), state);
                let data = match ((seed / 4) % 4) as u32 {
                    0 => 0,
                    1 => SELF + 0x40,
                    2 => SELF + 0x40,
                    _ => SELF + 0x80,
                };
                put32(c, SELF.wrapping_add(WSC_ENTRY_DATA), data);
                let word = match ((seed / 16) % 4) as u32 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, SELF + 0x40 + 0x14, word);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<WScriptCacheEntry>(c, &mut r, SELF);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWScriptCache_dtor (0x003ac8f0). ------------------------------------------------------
    // Branches: null array; zero-entry array (free only); 1..3 entries (destructor calls from
    // last to first, then header free); destructor mutating `self+4` so the reload is checked;
    // flags bit 0 clear/set with high bits (delete gets the whole incoming self).

    pair_void!(
        old_dtor,
        new_dtor,
        ssx3_ee::s13::f_003ac8f0__generated,
        a_cwscript_cache_dtor
    );

    #[test]
    fn cwscript_cache_dtor_boundary() {
        fakes::boundary_mapped(
            old_dtor,
            new_dtor,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_c8f0);
                fill(c, &mut r, SELF, 0x20 / 4);
                fill(c, &mut r, ARRAY - 0x10, 0x100 / 4);
                let mode = seed % 6;
                let array = if mode == 0 { 0 } else { ARRAY };
                let count = match mode {
                    0 | 1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => (seed / 6) % 4,
                };
                put32(c, ARRAY - 0x10, count);
                put32(c, SELF.wrapping_add(WSC_CACHE_ENTRIES), array);
                let gp = c.g[GP][0] as u32;
                put32(c, gp.wrapping_add(GP_WSCRIPT_CACHE_GLOBAL), 0xdead_beef);
                let flags = match (seed / 7) % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0xffff_ffff_ffff_fffe,
                    3 => high_bits(&mut r, seed) | 1,
                    _ => full64(&mut r) & !1,
                };
                put32(c, CFG_DTOR_MUTATE, if (seed / 13) % 4 == 0 { 1 } else { 0 });
                put32(c, CFG_SELF, SELF);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = flags;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWScriptCache_Update (0x003ac980). ----------------------------------------------------
    // Branches: zero count; 1..3 entries; the poll fake mutating the count and array pointer to
    // check the reloads; the loop event check is not due at 60 Hz.

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s13::f_003ac980__generated,
        a_cwscript_cache_update
    );

    #[test]
    fn cwscript_cache_update_boundary() {
        fakes::boundary_mapped(
            old_update,
            new_update,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_c980);
                fill(c, &mut r, SELF, 0x20 / 4);
                fill(c, &mut r, ARRAY, 0x100 / 4);
                fill(c, &mut r, SECOND_ARRAY, 0x100 / 4);
                let count = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => (seed / 5) % 4,
                };
                put32(c, SELF.wrapping_add(WSC_CACHE_COUNT), count);
                put32(c, SELF.wrapping_add(WSC_CACHE_ENTRIES), ARRAY);
                put32(c, CFG_SELF, SELF);
                put32(c, CFG_MUTATE, if (seed / 7) % 5 == 0 { 1 } else { 0 });
                put32(
                    c,
                    CFG_NEW_COUNT,
                    match (seed / 11) % 3 {
                        0 => 1,
                        1 => 2,
                        _ => 3,
                    },
                );
                put32(c, CFG_NEW_ARRAY, SECOND_ARRAY);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWScriptCache_Load (0x003ac9e0). ------------------------------------------------------
    // Straight line: entry `array + index * 0xc` with null/valid array and zero/high/random
    // index lanes, whole file lane forwarded; one call per seed.

    pair_void!(
        old_cache_load,
        new_cache_load,
        ssx3_ee::s13::f_003ac9e0__generated,
        a_cwscript_cache_load
    );

    #[test]
    fn cwscript_cache_load_boundary() {
        fakes::boundary_mapped(
            old_cache_load,
            new_cache_load,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_c9e0);
                fill(c, &mut r, SELF, 0x20 / 4);
                let array = if seed % 4 == 0 { 0 } else { ARRAY };
                put32(c, SELF.wrapping_add(WSC_CACHE_ENTRIES), array);
                let index = match (seed / 4) % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 3,
                    3 => full64(&mut r),
                    _ => high_bits(&mut r, seed) | r.next_u32() as u64,
                };
                let file = match (seed / 9) % 4 {
                    0 => 0u64,
                    1 => 0x100,
                    2 => full64(&mut r),
                    _ => high_bits(&mut r, seed / 2) | 0x1234,
                };
                c.g[A0][0] = high_bits(&mut r, seed / 3) | SELF as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = file;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWScriptCache_PollLoad (0x003acad0), ------------------------------
    // Branches: state other than 1 (0, 2, 3, -1); status other than 1 (0, non-canonical
    // not-1, -1); null data; non-positive size (0, -1); positive size with unpacked size <= 0
    // (0, -1) raw copy path and > 0 unpack path; non-canonical whole lanes; state 2 on every
    // completed path. The typed side runs the real `async_file_get_result_value` over a request
    // slot at `SELF + 0x800` (`CFG_SLOT`, answered by the `FromHandle` fake; none for the unknown
    // handle of the null-data case) whose cursor and byte count carry `CFG_DATA`/`CFG_SIZE`; the
    // old side's `AsyncFile_GetResult` fake writes the same words through its pointers. The map
    // drops the result call and the core's mutex, lookup and free calls.

    /// The result call and what the typed side's core calls under it (mutex lock and unlock,
    /// request lookup, request free) are not compared.
    fn poll_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003d_f9d8 | 0x003e_5700 | 0x003e_5760 | 0x003d_ef70 | 0x003d_efc0 => {
                fakes::Map::Drop(0)
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    pair_void!(
        old_poll_load,
        new_poll_load,
        ssx3_ee::s13::f_003acad0__generated,
        a_twscript_cache_poll_load
    );

    #[test]
    fn twscript_cache_poll_load_boundary() {
        fakes::boundary_mapped(
            old_poll_load,
            new_poll_load,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_cad0);
                fill(c, &mut r, SELF, 0x20 / 4);
                let kind = seed % 10;
                let state = match kind {
                    0 => [0u16, 2, 3, 0xffff][((seed / 80) % 4) as usize],
                    _ => 1,
                };
                put16(c, SELF.wrapping_add(WSC_ENTRY_STATE), state);
                let handle = match (seed / 37) % 4 {
                    0 => 0u32,
                    1 => SELF + 0x200,
                    2 => 0x8000_0000,
                    _ => 0xffff_ffff,
                };
                put32(c, SELF.wrapping_add(WSC_ENTRY_HANDLE), handle);
                let mut data = SELF + 0x400;
                let mut size = 0x40u32;
                let mut unpacked = 0x40u64;
                let mut newptr = (SELF + 0x600) as u64;
                let status = match kind {
                    1 => [0u64, 0x0000_0001_0000_0001, u64::MAX][((seed / 70) % 3) as usize],
                    8 => 0x0000_0001_0000_0001,
                    _ => 1,
                };
                match kind {
                    2 => data = 0,
                    3 => {
                        data = SELF + 0x400;
                        size = if (seed / 3) % 2 == 0 { 0 } else { 0xffff_ffff };
                    }
                    4 => {
                        data = SELF + 0x400;
                        size = 0x40;
                        unpacked = if (seed / 3) % 2 == 0 { 0 } else { u64::MAX };
                    }
                    5 => {
                        data = SELF + 0x400;
                        size = 0x100;
                        unpacked = 0x40;
                    }
                    6 => {
                        data = SELF + 0x400;
                        size = 0x7fff_ffff;
                        unpacked = 0;
                        newptr = 0xdead_beef_0000_6000;
                    }
                    7 => {
                        data = SELF + 0x500;
                        size = 0x100;
                        unpacked = 0x0000_0002_0000_0040;
                        newptr = ((r.next_u32() as u64) << 32) | (SELF + 0x600) as u64;
                    }
                    8 => {
                        data = SELF + 0x500;
                        size = 0x40;
                    }
                    9 => {
                        data = SELF + 0x400;
                        size = 0xffff_ffff;
                        unpacked = 0;
                    }
                    _ => {}
                }
                put64(c, CFG_STATUS, status);
                put32(c, CFG_DATA, data);
                put32(c, CFG_SIZE, size);
                put64(c, CFG_UNPACKED, unpacked);
                put64(c, CFG_NEW, newptr);
                let slot = SELF + 0x800;
                put32(c, slot + 0x08, size);
                put32(c, slot + 0x0c, 0);
                put32(c, slot + 0x10, 0);
                put32(c, slot + 0x1c, 0);
                put32(c, slot + 0x2c, data.wrapping_add(size));
                let known = !(kind == 2 && (seed / 3) % 2 == 0);
                put64(c, CFG_SLOT, if known { slot as u64 } else { 0 });
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                maybe_stale::<WScriptCacheEntry>(c, &mut r, SELF);
            },
            poll_map,
            &[],
        );
    }

    // --- tWScriptCache_Load (0x003acbb8). -------------------------------------------------------
    // The old body runs for real together with the generated `cBXString` family (registered in
    // a child process, as `GameModule_LoadWorld`'s test does), over a bump allocator and the
    // `strlen`/`memcpy` fakes; the typed side keeps both strings as values, so the map drops the
    // records of the `cBXString` entry points and of what they call among themselves (what they
    // wrote stays in the RAM diff) and the leaf calls are compared in order.
    // Branches: async handle positive, zero, negative (-1) and stored-low-word sign cases; state
    // 1 vs 2; file strings empty (the shared empty string), short and long, static (negative
    // count) and heap-shaped; the file lane's high bits are ignored (the cell is read through
    // its low word). Not reached: callee unwinds (the deterministic fake never unwinds).

    const FILE_CELL: u32 = SELF + 0x400;
    const FILE_TEXT: u32 = SELF + 0x500;
    const LOAD_HEAP: u32 = BASE + 0x30000;
    const EMPTY_STRING: u32 = 0x0048_dcd4;

    fn put_text(c: &mut Cpu, a: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(a.wrapping_add(i as u32), *b);
        }
        c.bus.write8(a.wrapping_add(text.len() as u32), 0);
    }

    /// A string buffer: count, length and capacity words below the characters.
    fn put_string(c: &mut Cpu, text_at: u32, count: u32, text: &[u8]) {
        put32(c, text_at.wrapping_sub(0xc), count);
        put32(c, text_at.wrapping_sub(8), text.len() as u32);
        put32(c, text_at.wrapping_sub(4), text.len() as u32);
        put_text(c, text_at, text);
    }

    fn load_table() -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<ssx3_ee_rt::funcs::FnEntry>> =
            std::sync::OnceLock::new();
        TABLE
            .get_or_init(|| {
                const REAL: [u32; 16] = [
                    0x0031_7e30,
                    0x0031_7e98,
                    0x0031_7fe8,
                    0x0031_8040,
                    0x0031_80b8,
                    0x0031_8120,
                    0x0031_8188,
                    0x0031_81e8,
                    0x0031_8260,
                    0x0031_82d8,
                    0x0031_83d8,
                    0x0031_8448,
                    0x0031_84e8,
                    0x0031_8540,
                    0x0031_8630,
                    0x0031_86d0,
                ];
                ssx3_ee::FUNCTIONS
                    .iter()
                    .filter(|e| {
                        REAL.contains(&e.start) || [0x0041_605c, 0x0041_6810].contains(&e.start)
                    })
                    .copied()
                    .collect()
            })
            .as_slice()
    }

    /// The `cBXString` entry points (ctor_cstr, OpPlus x2, assign, dtor) and what they call
    /// among themselves (ctor_copy, AllocBuffer, Release, AllocBeforeWrite, AllocCopy,
    /// AssignCopy, AssignCStr, ConcatCopy, CopyBeforeWrite).
    fn load_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0031_7fe8 | 0x0031_8040 | 0x0031_80b8 | 0x0031_8120 | 0x0031_8188 | 0x0031_81e8
            | 0x0031_8260 | 0x0031_82d8 | 0x0031_83d8 | 0x0031_8448 | 0x0031_84e8 | 0x0031_8540
            | 0x0031_8630 | 0x0031_86d0 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn setup_load(c: &mut Cpu, seed: u32) {
        ssx3_ee_rt::funcs::register_functions(load_table());
        let mut r = prepare(c, seed, 0x003a_cbb8);
        fill(c, &mut r, SELF, 0x20 / 4);
        let handle = match seed % 5 {
            0 => 1u64,
            1 => 0,
            2 => u64::MAX,
            3 => 0x0000_0002_0000_0005,
            _ => 0x0000_0000_8000_0000,
        };
        put64(c, CFG_LOAD_HANDLE, handle);
        put32(c, CFG_HEAP_NEXT, LOAD_HEAP);
        // The shared empty string, the literals the name is built from, and the file's string.
        put_string(c, EMPTY_STRING, 0xffff_ffff, b"");
        put32(
            c,
            crate::difftest::GAME_GP.wrapping_add(0xda0),
            EMPTY_STRING,
        );
        put_text(c, STR_WSCRIPT_PATH as u32, b"data/ws/");
        put_text(c, STR_WSCRIPT_EXT as u32, b".ssf");
        let text = match (seed / 5) % 5 {
            0 => EMPTY_STRING,
            1 => {
                put_string(c, FILE_TEXT, 1, b"ab");
                FILE_TEXT
            }
            2 => {
                put_string(c, FILE_TEXT, 0xffff_ffff, b"levelfile12");
                FILE_TEXT
            }
            3 => {
                put_string(
                    c,
                    FILE_TEXT,
                    2,
                    b"a_rather_long_file_name_for_the_cache_0123456789",
                );
                FILE_TEXT
            }
            _ => {
                put_string(c, FILE_TEXT, 1, b"x");
                FILE_TEXT
            }
        };
        put32(c, FILE_CELL, text);
        let file = match (seed / 25) % 3 {
            0 => FILE_CELL as u64,
            1 => 0xdead_beef_0000_0000 | FILE_CELL as u64,
            _ => high_bits(&mut r, seed) | FILE_CELL as u64,
        };
        c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
        c.g[A1][0] = file;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        maybe_stale::<WScriptCacheEntry>(c, &mut r, SELF);
    }

    pair_void!(
        old_entry_load,
        new_entry_load,
        ssx3_ee::s13::f_003acbb8__generated,
        a_twscript_cache_load
    );

    fn in_child(test: &str, env: &str) {
        let name = format!(
            "{}::{}",
            module_path!().split_once("::").map_or("", |p| p.1),
            test
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(env, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    #[test]
    fn twscript_cache_load_boundary() {
        const CHILD_ENV: &str = "SSX3_WORLD_WSCRIPTCACHE_4_LOAD_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary_mapped(
                old_entry_load,
                new_entry_load,
                150,
                &|c, seed| setup_load(c, seed),
                load_map,
                &[],
            );
            return;
        }
        in_child("twscript_cache_load_boundary", CHILD_ENV);
    }

    // --- World_ReturnSelf (0x3ad250). ----------------------------------------------------------
    // Leaf: whole first lane returned for zero, non-canonical and arbitrary values; the old
    // vararg spill writes only the excluded stack window.

    pair_u64!(
        old_return_self,
        new_return_self,
        ssx3_ee::s13::f_003ad250__generated,
        a_world_return_self
    );

    #[test]
    fn world_return_self_boundary() {
        fakes::boundary_mapped(
            old_return_self,
            new_return_self,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_d250);
                let this = match seed % 6 {
                    0 => 0u64,
                    1 => SELF as u64,
                    2 => 0xdead_beef_0000_0000 | SELF as u64,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => 0x0000_0001_8000_1234,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = this;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
                c.g[T2][0] = full64(&mut r);
                c.g[T3][0] = full64(&mut r);
                c.f[12] = r.next_u32();
                c.f[14] = r.next_u32();
                c.f[16] = r.next_u32();
                c.f[18] = r.next_u32();
            },
            fakes::kernel_map,
            &[],
        );
    }
}
