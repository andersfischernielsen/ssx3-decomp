//! `wscriptcache_4` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-4`): the script cache entry relocator and destructor, the cache
//! update/load forwarders, the entry-state getters, the halo-radius thunk and the identity
//! helper.
//!
//! The script cache entries (`cWScriptCache` array at `+4`, count at `+8`; `0xc`-byte entries:
//! state/type halfword at `+0`, streamed/owned halfword at `+2`, async handle at `+4`, script
//! data pointer at `+8`; the array cookie count at `array - 0x10`) and the loaded world script
//! block (`d`: cookie `0x1000` at `+0`, world checksum at `+0xc`, ten relocated table pointers
//! at `+0x14`..`+0x58`, counts at `+0x20`/`+0x28`/`+0x38`/`+0x44`/`+0x4c`/`+0x54`, and the
//! record tables) stay in guest RAM at their real layouts, reached through the named offsets
//! below. Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes (same-unit callees included), so the call logs match the
//! generated bodies'. The world-cache record lookup (`wsc_resolve`: world `+8` sets table, set
//! record table at the given offset, record word `>> 8 << 2`) reads guest memory in the old
//! order.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back or passed on across calls; the old register-level bodies stay in `ssx3-game`;
//! implemented and boundary-tested here for the record):
//!
//! - `tWScriptCache_PollLoad` (0x003acad0): its `0x40`-byte frame holds two 32-bit out-words at
//!   `frame+0` (released data pointer) and `frame+4` (pack size). Legacy `AsyncFile_GetResult`
//!   (0x003df9d8, whose installed native owner in `ssx3-game-fe` still has a pointer-only out
//!   interface) writes both through the caller's pointers; the body reads them back (`null` /
//!   `<= 0` tests, allocation sizes, copy sizes) and passes `frame+0` on to legacy
//!   `EAC_GetUnpackedSize` (0x003b4818), `EAC_Unpack` (0x003b47f8), `EA_MemCopy` (0x003e6574)
//!   and `MEM_free` (0x002523a8). Exact frontier: the two-word out-pair `frame+0..frame+7` /
//!   `AsyncFile_GetResult` (0x003df9d8). The typed body sets state 2 whenever the status is 1,
//!   as the generated twin and the reference C++ do (the old hand-written body skipped the
//!   store on the non-positive-size exit).
//! - `tWScriptCache_Load` (0x003acbb8): its `0x50`-byte frame holds two `0x10`-byte `cBXString`
//!   temporaries at `frame+0` (`a`) and `frame+0x10` (`b`). Legacy `cBXString_OpPlusCStrStr`
//!   (0x003186d0) writes `b`, `cBXString_OpPlusStrCStr` (0x00318630) writes `a`; the typed body
//!   reads `a.p` at `frame+0` back for legacy `AsyncFile_Load` (0x003df690) and passes both
//!   temporaries to legacy `cBXString_dtor` (0x00318260). Exact frontier: the two `cBXString`
//!   temporary buffers `frame+0..frame+0x1f` (`0x003186d0`/`0x00318630`/`0x00318260`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (except the
//! held scratch frames above), stale argument registers for callees that ignore them, volatile
//! `v0` leftovers of the void bodies, and event back-edge timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const WORLD_HALO_RADIUS: u32 = 0x002e_27e8;
const T_WSCRIPT_CACHE_DTOR: u32 = 0x003a_ca70;
const T_WSCRIPT_CACHE_POLL_LOAD: u32 = 0x003a_cad0;
const T_WSCRIPT_CACHE_LOAD: u32 = 0x003a_cbb8;

// Held-only callees (see the module header).
#[cfg(all(test, feature = "ee-reference"))]
const ASYNC_FILE_GET_STATUS: u32 = 0x003d_f980;
#[cfg(all(test, feature = "ee-reference"))]
const ASYNC_FILE_GET_RESULT: u32 = 0x003d_f9d8;
#[cfg(all(test, feature = "ee-reference"))]
const EAC_GET_UNPACKED_SIZE: u32 = 0x003b_4818;
#[cfg(all(test, feature = "ee-reference"))]
const EAC_UNPACK: u32 = 0x003b_47f8;
#[cfg(all(test, feature = "ee-reference"))]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
#[cfg(all(test, feature = "ee-reference"))]
const EA_MEM_COPY: u32 = 0x003e_6574;
#[cfg(all(test, feature = "ee-reference"))]
const MEM_FREE: u32 = 0x0025_23a8;
#[cfg(all(test, feature = "ee-reference"))]
const C_BXSTRING_OP_PLUS_CSTR: u32 = 0x0031_86d0;
#[cfg(all(test, feature = "ee-reference"))]
const C_BXSTRING_OP_PLUS_STR_CSTR: u32 = 0x0031_8630;
#[cfg(all(test, feature = "ee-reference"))]
const C_BXSTRING_DTOR: u32 = 0x0031_8260;
#[cfg(all(test, feature = "ee-reference"))]
const ASYNC_FILE_LOAD: u32 = 0x003d_f690;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cWScriptCache` fields.
const WSC_CACHE_ENTRIES: u32 = 0x04;
const WSC_CACHE_COUNT: u32 = 0x08;
/// `tWScriptCacheEntry` fields and array cookie.
const WSC_ENTRY_STATE: u32 = 0x00;
const WSC_ENTRY_STREAMED: u32 = 0x02;
#[cfg(all(test, feature = "ee-reference"))]
const WSC_ENTRY_HANDLE: u32 = 0x04;
const WSC_ENTRY_DATA: u32 = 0x08;
const WSC_ENTRY_STRIDE: u32 = 0x0c;
const WSC_ARRAY_COOKIE: u32 = 0x10;
/// `gp + 0x1720` (`D_004A4810`), cleared by the cache destructor.
const GP_WSCRIPT_CACHE_GLOBAL: u32 = 0x1720;

/// World checksum chain and sets table (`*wp` -> world, world +8 -> sets).
const WORLD_APP: u32 = 0x00;
const APP_WORLD_CHECKSUM: u32 = 0x04;
const WORLD_SETS: u32 = 0x08;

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
/// Record-table offsets in a world-cache set object.
const SET_TRACK_TABLE: u32 = 0x1c;
const SET_SPLINE_TABLE: u32 = 0x44;
const SET_TYPE_TABLE: u32 = 0x64;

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

// Held-only frames, tags and strings.
#[cfg(all(test, feature = "ee-reference"))]
const POLL_FRAME: u32 = 0x40;
#[cfg(all(test, feature = "ee-reference"))]
const LOAD_FRAME: u32 = 0x50;
#[cfg(all(test, feature = "ee-reference"))]
const STR_WSCRIPT_FILE: u64 = 0x0049_5080;
#[cfg(all(test, feature = "ee-reference"))]
const ALLOC_FLAGS: u64 = 0x2000_0000;
#[cfg(all(test, feature = "ee-reference"))]
const STR_WSCRIPT_PATH: u64 = 0x004a_47c0;
#[cfg(all(test, feature = "ee-reference"))]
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

/// Resolve one world-cache record reference: `sets[slot]` (at `world + 8`), then the set's
/// table at `table_off`, then `(word >> 8) << 2` (or 0 when the set or word is absent).
fn wsc_resolve(c: &mut Cpu, world: u32, slot: u32, index: u32, table_off: u32) -> u32 {
    let sets = rd32(c, world.wrapping_add(WORLD_SETS));
    let set = rd32(c, sets.wrapping_add((slot & 0xff).wrapping_mul(4)));
    if set == 0 {
        return 0;
    }
    let table = rd32(c, set.wrapping_add(table_off));
    let word = rd32(c, table.wrapping_add(index.wrapping_mul(4)));
    let v = word >> 8;
    if v == 0 {
        0
    } else {
        v.wrapping_shl(2)
    }
}

/// Run `f` with a scratch frame of `bytes` bytes below `sp` (the held functions' old frames);
/// `sp` is restored on success and left lowered on an unwind.
#[cfg(all(test, feature = "ee-reference"))]
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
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
    let wp = world_full as u32;
    let index = index_full as u32;
    let d = c.lw(entry.wrapping_add(WSC_ENTRY_DATA)) as u32;
    if d != 0 {
        let keep = if c.lhu(d) == WSD_COOKIE_VALUE {
            let world = rd32(c, wp);
            let app = rd32(c, world.wrapping_add(WORLD_APP));
            let id = rd32(c, d.wrapping_add(WSD_CHECKSUM));
            let expected = rd32(c, app.wrapping_add(APP_WORLD_CHECKSUM));
            id == expected
        } else {
            false
        };
        if !keep {
            let streamed = c.lh(entry.wrapping_add(WSC_ENTRY_STREAMED));
            if streamed == 0 {
                call_full(c, EA_MEM_FREE, [sx(d), 0, 0, 0, 0, 0, 0, 0])?;
            }
            c.sw(entry.wrapping_add(WSC_ENTRY_DATA), 0);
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
                    let world = rd32(c, wp);
                    let o = wsc_resolve(c, world, slot, i as u32, SET_TRACK_TABLE);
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
                        let world = rd32(c, wp);
                        let resolved =
                            wsc_resolve(c, world, reference & 0xff, reference >> 8, SET_TYPE_TABLE);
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
                    let world = rd32(c, wp);
                    let o = wsc_resolve(c, world, index & 0xff, i as u32, SET_SPLINE_TABLE);
                    let p58 = rd32(c, d.wrapping_add(WSD_PTR_58));
                    let addr = p58.wrapping_add((i as u32).wrapping_shl(2));
                    let word = read_unaligned32(c, addr);
                    i = (i as u32).wrapping_add(1) as i32 as i64;
                    let more = i < count;
                    let hi = (word >> 16) as u16 as i16 as i64;
                    c.sw(o.wrapping_add(0x28), hi as u64);
                    let a = (word & 0xffff) as u32;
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
                    let base = c.lw(entry.wrapping_add(WSC_ENTRY_DATA));
                    let newv = sx((base as u32).wrapping_add(offset));
                    c.sw(r.wrapping_add(8), newv);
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
                    let base = c.lw(entry.wrapping_add(WSC_ENTRY_DATA));
                    let newv = sx((base as u32).wrapping_add(offset));
                    c.sw(r.wrapping_add(8), newv);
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
    c.sh(entry, 3);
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
    let this = self_full as u32;
    if c.lh(this.wrapping_add(WSC_ENTRY_STATE)) != 3 {
        return 0;
    }
    let data = c.lw(this.wrapping_add(WSC_ENTRY_DATA));
    if data == 0 {
        return 0;
    }
    rd32(c, (data as u32).wrapping_add(0x10))
}

/// `int* tWScriptCache_GetGlobals(Entry* self)` (0x3adcb0): when the entry state at `+0` is 3
/// and its script data at `+8` is non-null, the word at data `+0x14`; else 0.
pub fn w_script_cache_get_globals(c: &mut Cpu, self_full: u64) -> u32 {
    let this = self_full as u32;
    if c.lh(this.wrapping_add(WSC_ENTRY_STATE)) != 3 {
        return 0;
    }
    let data = c.lw(this.wrapping_add(WSC_ENTRY_DATA));
    if data == 0 {
        return 0;
    }
    rd32(c, (data as u32).wrapping_add(0x14))
}

// --- cWScriptCache_dtor (0x3ac8f0). ------------------------------------------------------------

/// `void cWScriptCache_dtor(cWScriptCache* self, int flags)` (0x3ac8f0): destroy the entries
/// from the last to the first (`tWScriptCache_dtor` at 0x3aca70, following the array pointer
/// reloaded at `self+4` after each call), free the array header (`array - 0x10` through
/// `EA_MemFree` 0x317e98), clear `gp + 0x1720`, and delete the whole incoming `self` when
/// `flags & 1`.
pub fn cwscript_cache_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let this = self_full as u32;
    let array = c.lw(this.wrapping_add(WSC_CACHE_ENTRIES));
    if array != 0 {
        let count = c.lw((array as u32).wrapping_sub(WSC_ARRAY_COOKIE));
        let prod = (count as u32).wrapping_mul(WSC_ENTRY_STRIDE);
        let end = (array as u32).wrapping_add(prod);
        if array as u32 != end {
            let mut p = end.wrapping_sub(WSC_ENTRY_STRIDE);
            loop {
                let _ = call_full(c, T_WSCRIPT_CACHE_DTOR, [sx(p), 0, 0, 0, 0, 0, 0, 0])?;
                let cur = c.lw(this.wrapping_add(WSC_CACHE_ENTRIES));
                let more = cur != sx(p);
                p = p.wrapping_sub(WSC_ENTRY_STRIDE);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, WSCRIPT_CACHE_DTOR_HEAD);
                }
            }
        }
        let array_now = c.lw(this.wrapping_add(WSC_CACHE_ENTRIES));
        let block = sx((array_now as u32).wrapping_sub(WSC_ARRAY_COOKIE));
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
    if c.lw(this.wrapping_add(WSC_CACHE_COUNT)) == 0 {
        return Ok(());
    }
    let mut i: u64 = 0;
    let mut offset: u32 = 0;
    loop {
        let base = rd32(c, this.wrapping_add(WSC_CACHE_ENTRIES));
        i = sx((i as u32).wrapping_add(1));
        let entry = sx(base.wrapping_add(offset));
        let _ = call_full(c, T_WSCRIPT_CACHE_POLL_LOAD, [entry, 0, 0, 0, 0, 0, 0, 0])?;
        let count = c.lw(this.wrapping_add(WSC_CACHE_COUNT));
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
    let offset = (index_full as u32).wrapping_mul(WSC_ENTRY_STRIDE);
    let array = c.lw(this.wrapping_add(WSC_CACHE_ENTRIES));
    let entry = sx((array as u32).wrapping_add(offset));
    let _ = call_full(
        c,
        T_WSCRIPT_CACHE_LOAD,
        [entry, file_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- tWScriptCache_PollLoad (0x3acad0), held under Rule 4. -------------------------------------

/// `void tWScriptCache_PollLoad(Entry* self)` (0x3acad0): when the entry state at `+0` is 1 and
/// `AsyncFile_GetStatus(handle)` (0x3df980) answers 1, take the async result through
/// `AsyncFile_GetResult`'s two out-words (0x3df9d8), allocate and unpack or copy the script
/// data into the entry at `+8` (`EAC_GetUnpackedSize` 0x3b4818, `operator new` 0x317e30,
/// `EAC_Unpack` 0x3b47f8, `EA_MemCopy` 0x3e6574), free the pack buffer with `MEM_free`
/// (0x2523a8), and set the state to 2. Held out of `TYPED` under Rule 4 (the two-word legacy
/// out-pair in the private frame); see the module header.
#[cfg(all(test, feature = "ee-reference"))]
pub fn twscript_cache_poll_load(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    if c.lh(this.wrapping_add(WSC_ENTRY_STATE)) != 1 {
        return Ok(());
    }
    let handle = c.lw(this.wrapping_add(WSC_ENTRY_HANDLE));
    let status = call_full(c, ASYNC_FILE_GET_STATUS, [handle, 0, 0, 0, 0, 0, 0, 0])?;
    if status != 1 {
        return Ok(());
    }
    with_frame(c, POLL_FRAME, |c, frame| {
        c.sw(frame, 0);
        c.sw(frame.wrapping_add(4), 0);
        let handle = c.lw(this.wrapping_add(WSC_ENTRY_HANDLE));
        let out_a = c.g[SP][0];
        let out_b = c.g[SP][0] | 4;
        call_full(
            c,
            ASYNC_FILE_GET_RESULT,
            [handle, out_a, out_b, 0, 0, 0, 0, 0],
        )?;
        let data = c.lw(frame);
        let size = c.lw(frame.wrapping_add(4));
        if data != 0 && (size as i64) > 0 {
            let unpacked = call_full(c, EAC_GET_UNPACKED_SIZE, [data, 0, 0, 0, 0, 0, 0, 0])?;
            if (unpacked as i64) > 0 {
                let buffer = call_full(
                    c,
                    OPERATOR_NEW_NAMED,
                    [unpacked, STR_WSCRIPT_FILE, ALLOC_FLAGS, 0, 0, 0, 0, 0],
                )?;
                let src = c.lw(frame);
                c.sw(this.wrapping_add(WSC_ENTRY_DATA), buffer);
                call_full(c, EAC_UNPACK, [src, buffer, 0, 0, 0, 0, 0, 0])?;
            } else {
                let size = c.lw(frame.wrapping_add(4));
                let buffer = call_full(
                    c,
                    OPERATOR_NEW_NAMED,
                    [size, STR_WSCRIPT_FILE, ALLOC_FLAGS, 0, 0, 0, 0, 0],
                )?;
                let copy_size = c.lw(frame.wrapping_add(4));
                let src = c.lw(frame);
                c.sw(this.wrapping_add(WSC_ENTRY_DATA), buffer);
                call_full(c, EA_MEM_COPY, [buffer, src, copy_size, 0, 0, 0, 0, 0])?;
            }
            let src = c.lw(frame);
            call_full(c, MEM_FREE, [src, 0, 0, 0, 0, 0, 0, 0])?;
        }
        c.sh(this.wrapping_add(WSC_ENTRY_STATE), 2);
        Ok(())
    })
}

// --- tWScriptCache_Load (0x3acbb8), held under Rule 4. -----------------------------------------

/// `void tWScriptCache_Load(Entry* self, int fileNum)` (0x3acbb8): clear the streamed flag at
/// `+2`, build the file name in the two `cBXString` temporaries (`b` at `frame+0x10` through
/// `cBXString_OpPlusCStrStr` 0x3186d0 with `str_bar_e` 0x4a47c0 and `fileNum`; `a` at `frame+0`
/// through `cBXString_OpPlusStrCStr` 0x318630 with `str_ssf` 0x4a4818), start
/// `AsyncFile_Load(a.p, 0x100)` (0x3df690), store the handle at `+4`, destroy both temporaries
/// (flag 2, 0x318260), and set the state at `+0` to 1 for a positive signed handle else 2.
/// Held out of `TYPED` under Rule 4 (the legacy-written `cBXString` temporaries); see the
/// module header.
#[cfg(all(test, feature = "ee-reference"))]
pub fn twscript_cache_load(c: &mut Cpu, self_full: u64, file_full: u64) -> R<()> {
    let this = self_full as u32;
    with_frame(c, LOAD_FRAME, |c, frame| {
        let a = frame;
        let b = frame.wrapping_add(0x10);
        let b_full = sx(b);
        c.sh(this.wrapping_add(WSC_ENTRY_STREAMED), 0);
        call_full(
            c,
            C_BXSTRING_OP_PLUS_CSTR,
            [b_full, STR_WSCRIPT_PATH, file_full, 0, 0, 0, 0, 0],
        )?;
        let sp_full = c.g[SP][0];
        call_full(
            c,
            C_BXSTRING_OP_PLUS_STR_CSTR,
            [sp_full, b_full, STR_WSCRIPT_EXT, 0, 0, 0, 0, 0],
        )?;
        let name = c.lw(a);
        let handle = call_full(c, ASYNC_FILE_LOAD, [name, 0x100, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(WSC_ENTRY_HANDLE), handle);
        let sp_full = c.g[SP][0];
        call_full(c, C_BXSTRING_DTOR, [sp_full, 2, 0, 0, 0, 0, 0, 0])?;
        call_full(c, C_BXSTRING_DTOR, [b_full, 2, 0, 0, 0, 0, 0, 0])?;
        let handle = c.lw(this.wrapping_add(WSC_ENTRY_HANDLE));
        let state = if (handle as i64) > 0 { 1 } else { 2 };
        c.sh(this.wrapping_add(WSC_ENTRY_STATE), state);
        Ok(())
    })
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

/// Adapter of the held `tWScriptCache_PollLoad` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_twscript_cache_poll_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twscript_cache_poll_load(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// Adapter of the held `tWScriptCache_Load` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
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
///
/// `tWScriptCache_PollLoad` (0x003acad0) and `tWScriptCache_Load` (0x003acbb8) are held out
/// under Rule 4 (legacy scratch written and read back across calls; see the module header);
/// their old bodies stay installed.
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
    (0x003a_d250, a_world_return_self, "World_ReturnSelf"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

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
    const CFG_A_NAME: u32 = CFG + 0x3c;

    const ENTRY: u32 = BASE + 0x1000;
    const WORLD_CELL: u32 = BASE + 0x1100;
    const WORLD: u32 = BASE + 0x1200;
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
    gated_ret!(fake_operator_new, s10, f_00317e30__generated, CFG_NEW);
    gated_ret!(fake_async_load, s14, f_003df690__generated, CFG_LOAD_HANDLE);
    gated_void!(fake_eac_unpack, s13, f_003b47f8__generated);
    gated_void!(fake_mem_copy, s14, f_003e6574__generated);
    gated_void!(fake_mem_free, s06, f_002523a8__generated);
    gated_void!(fake_bxstring_op_cstr, s10, f_003186d0__generated);
    gated_void!(fake_bxstring_dtor, s10, f_00318260__generated);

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
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bxstring_op_str_cstr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bxstring_op_str_cstr),
                ssx3_ee::s10::f_00318630__generated,
            );
        }
        let name = c.bus.read32(CFG_A_NAME);
        let dst = c.g[A0][0] as u32;
        c.bus.write32(dst, name);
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
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003186D0),
                fake_bxstring_op_cstr,
                prev_cell(fake_bxstring_op_cstr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318630),
                fake_bxstring_op_str_cstr,
                prev_cell(fake_bxstring_op_str_cstr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318260),
                fake_bxstring_dtor,
                prev_cell(fake_bxstring_dtor),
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
                put32(c, WORLD.wrapping_add(WORLD_APP), APP);
                put32(c, WORLD.wrapping_add(WORLD_SETS), SETS);
                let id = r.next_u32();
                put32(c, D.wrapping_add(WSD_CHECKSUM), id);
                let mismatch = kind == 3 || kind == 4;
                put32(
                    c,
                    APP.wrapping_add(APP_WORLD_CHECKSUM),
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

    // --- tWScriptCache_PollLoad (0x003acad0), held under Rule 4. ------------------------------
    // Branches: state other than 1 (0, 2, 3, -1); status other than 1 (0, non-canonical
    // not-1, -1); null data; non-positive size (0, -1); positive size with unpacked size <= 0
    // (0, -1) raw copy path and > 0 unpack path; non-canonical whole lanes; state 2 on every
    // completed path.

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
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWScriptCache_Load (0x003acbb8), held under Rule 4. ----------------------------------
    // Branches: async handle positive, zero, negative (-1) and stored-low-word sign cases; state
    // 1 vs 2; whole high bits of the file lane forwarded to the first string call; name pointer
    // written into the temporary by the second string call (positive, negative, zero).

    pair_void!(
        old_entry_load,
        new_entry_load,
        ssx3_ee::s13::f_003acbb8__generated,
        a_twscript_cache_load
    );

    #[test]
    fn twscript_cache_load_boundary() {
        fakes::boundary_mapped(
            old_entry_load,
            new_entry_load,
            120,
            &|c, seed| {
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
                let name = match (seed / 30) % 4 {
                    0 => SELF + 0x200,
                    1 => 0x8000_2000,
                    2 => 0,
                    _ => SELF + 0x300,
                };
                put32(c, CFG_A_NAME, name);
                let file = match (seed / 3) % 4 {
                    0 => 0u64,
                    1 => full64(&mut r),
                    2 => 0xdead_beef_0000_0000 | (SELF + 0x400) as u64,
                    _ => high_bits(&mut r, seed) | (SELF + 0x400) as u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = file;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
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
