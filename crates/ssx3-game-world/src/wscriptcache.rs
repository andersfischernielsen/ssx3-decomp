//! `wscriptcache` (world state), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-1`): the script cache entries, the AV player's subtitle and
//! chunk helpers, and the RCMP system/decoder constructors.
//!
//! The script cache objects, the AV player/audio/subtitle records, the RCMP structures and the
//! globals (`gp - 0x848`, `D_004A47B8`, `D_00509434`, the ctype table) stay in guest RAM at
//! their real layouts, reached through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated bodies'. `AV_Player_AV_PLAYER1` passes
//! its ninth (`noAudio`) argument on the caller's stack at `sp+0` in a scratch frame of the old
//! body's size (`0x30`), so the legacy `RCMP_AV_PLAYER_Init` reads it at the same address.
//!
//! `RCMP_AV_AUDIO_AV_AUDIO` (0x003aed40) fills its play-options descriptor with the owned
//! `ssx3_game_sys::snd_handles::init_play_params` core in a buffer that it lends to the one
//! `SNDSTRM_OpenEx` call (the old `0x70`-byte frame's descriptor area is `0x20` bytes).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (except the
//! `0x30`-byte frame carrying the ninth constructor argument), stale argument registers for
//! callees that ignore them, and event delivery inside the loops (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due). `AV_StrICmp` and
//! `AV_SkipWhitespace` read the ctype table as the old bodies do; `AV_FindSubtitleByFrame`
//! compares the loaded frame word with the whole 64-bit key exactly as the old unsigned
//! comparison did. Kernel services: none.

use crate::abi::{arg64, farg, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Bus, Cpu, GuestObject};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::world::current_world;
use ssx3_game_sys::snd_handles::init_play_params;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RCMP_DECODER_GET_CHUNK: u32 = 0x003b_06b0;
const EA_MEM_COPY: u32 = 0x003e_6574;
const RCMP_DECODER_RELEASE_CHUNK: u32 = 0x003b_06f8;
const SCE_MPEG_ADD_BS: u32 = 0x0040_29d0;
const T_WSCRIPT_CACHE_DTOR: u32 = 0x003a_ca70;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const T_WSCRIPT_CACHE_CTOR: u32 = 0x003a_ca50;
const T_WSCRIPT_CACHE_SET_DATA: u32 = 0x003a_cc50;
const T_WSCRIPT_CACHE_RELOCATE: u32 = 0x003a_ccd8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const WORLD_LIGHT_MAN_RESET_REGIONS: u32 = 0x002f_5998;
const RIDER_CLEAR_NEARBY_LIGHTS: u32 = 0x0012_2658;
const AV_PLAYER_INIT: u32 = 0x003a_dec8;
const FIXUNSSFSI: u32 = 0x0041_39f8;
const RCMP_DECODER_DECODE_FRAME: u32 = 0x003b_0600;
const RCMP_DECODER_GET_FRAME_NUMBER: u32 = 0x003b_0580;
const AV_FIND_SUBTITLE_BY_FRAME: u32 = 0x003a_f258;
const AV_AUDIO_SET_VOLUME: u32 = 0x003a_ef48;
const AV_PLAYER_RELEASE_CHUNK: u32 = 0x003a_ece0;
const STREAM_FILE_RELEASE_CHUNK: u32 = 0x003e_13e8;
const SNDSTRM_CLOSE: u32 = 0x003b_7838;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SNDSTRM_SET_PREBUFFER: u32 = 0x003b_7d80;
const SNDSTRM_SET_VOLUME: u32 = 0x003b_7e70;
const RCMP_DECODER_INIT_CALLBACKS: u32 = 0x003b_0738;
const SND_IS_INITIALIZED: u32 = 0x003b_5440;
const EA_ASSERT_NOT_BUSY: u32 = 0x003e_62b0;
const SNDSTRM_CALC_MEM_SIZE: u32 = 0x003b_7ac8;
const SNDSTRM_OPEN_EX: u32 = 0x003b_7e38;
const SNDSTRM_QUEUE_FILE: u32 = 0x003b_7de8;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `gp - 0x848`: the global game object (`SSXApp`), whose `+0x84` is the game module.
const GP_SSX_APP: u32 = 0x848;
const SSX_APP_GAME: u32 = 0x84;
/// Game module fields.
#[cfg(test)]
const GAME_OCCLUSION_MAN: u32 = 0x8c;
#[cfg(test)]
const GAME_WORLD_LIGHT_MAN: u32 = 0x90;
#[cfg(test)]
const GAME_AI: u32 = 0x0c;
/// `cAI` fields: the rider pointers and their count.
#[cfg(test)]
const AI_RIDERS: u32 = 0x28;
#[cfg(test)]
const AI_RIDER_COUNT: u32 = 0x78;

/// `RCMP_rcmp_sys.FreeMemFunc` (`D_00509434`, the `+4` field of `D_00509430`).
const RCMP_FREE_FUNC_PTR: u32 = 0x0050_9434;
/// `D_00509430`: the RCMP allocator entry, and its flags word at `+8` (`D_00509438`).
const RCMP_ALLOC_FUNC_PTR: u32 = 0x0050_9430;
const RCMP_ALLOC_FLAGS: u32 = 0x0050_9438;
/// The allocation tag string of the audio buffer.
const STR_AUDIO_BUFFER: u64 = 0x0049_5250;
/// The libc ctype table `_ctype_ + 1`.
const CTYPE_BASE: u32 = 0x0049_9c81;

/// `cWScriptCache` fields (the guest layout, only the view and the fixtures use it).
const WSCRIPT_CACHE_WORLD: u32 = 0x00;
const WSCRIPT_CACHE_BASE: u32 = 0x04;
const WSCRIPT_CACHE_COUNT: u32 = 0x08;
const WSCRIPT_CACHE_CURRENT: u32 = 0x0c;
/// `tWScriptCacheEntry::mAsyncHandle`.
const WSCRIPT_ENTRY_HANDLE: u32 = 0x04;
/// `cWScriptCache` (`world+4`, 0x10 bytes, tag "cWScriptCache") as typed state
/// (`docs/plans/typed-state.md`): the world, the section entries (a guest array of `0xc`-byte
/// entries behind a `0x10`-byte count header) and the section count, and the loading count the
/// game never sets. The block is the handle; its guest bytes are written by [`GuestObject::store`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WScriptCache {
    pub world: u32,
    pub entries: u32,
    pub count: u32,
    pub loading: u32,
}

impl GuestObject for WScriptCache {
    fn load(bus: &mut Bus, addr: u32) -> Self {
        let w = |bus: &mut Bus, o: u32| bus.read32(addr.wrapping_add(o));
        WScriptCache {
            world: w(bus, WSCRIPT_CACHE_WORLD),
            entries: w(bus, WSCRIPT_CACHE_BASE),
            count: w(bus, WSCRIPT_CACHE_COUNT),
            loading: w(bus, WSCRIPT_CACHE_CURRENT),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (o, v) in [
            (WSCRIPT_CACHE_WORLD, self.world),
            (WSCRIPT_CACHE_BASE, self.entries),
            (WSCRIPT_CACHE_COUNT, self.count),
            (WSCRIPT_CACHE_CURRENT, self.loading),
        ] {
            bus.write32(addr.wrapping_add(o), v);
        }
    }
}

impl WScriptCache {
    /// The address of section entry `index` (32-bit product, wrapping).
    pub fn entry_addr(&self, index: u32) -> u32 {
        self.entries
            .wrapping_add(index.wrapping_mul(WSCRIPT_ENTRY_STRIDE))
    }
}

/// The cache at `addr`, to change (loaded from its block the first time).
pub fn cache(c: &mut Cpu, addr: u32) -> &mut WScriptCache {
    c.object::<WScriptCache>(addr)
}

/// The cache at `addr`, read (a block no typed code has written is read as it is).
pub fn read_cache(c: &mut Cpu, addr: u32) -> WScriptCache {
    c.read_object::<WScriptCache, _>(addr, |w| *w)
}

/// A `0xc`-byte cache entry.
const WSCRIPT_ENTRY_STRIDE: u32 = 0x0c;
const WSCRIPT_ENTRY_TYPE: u32 = 0x00;
const WSCRIPT_ENTRY_OWNED: u32 = 0x02;
const WSCRIPT_ENTRY_DATA: u32 = 0x08;
const WSCRIPT_ENTRY_HEADER: u32 = 0x10;
/// Allocator tag `D_00495070` and the `0x20000000` allocation flags.
const WSCRIPT_CACHE_TAG: u64 = 0x0049_5070;
const WSCRIPT_CACHE_ALLOC_FLAGS: u64 = 0x2000_0000;

/// `PS2_SONY_CODEC_INTERNAL` fields.
const CODEC_DECODER: u32 = 0x28;
const CODEC_CHUNK_BUFFER: u32 = 0x78;
const CODEC_CHUNK_BUFFER_UNCACHED: u32 = 0x7c;
const CODEC_CHUNKS_FED: u32 = 0x14;
/// `RCMP_CHUNK` fields.
const CHUNK_DATA_TO_DECODE: u32 = 0x04;
const CHUNK_DATA_TO_DECODE_SIZE: u32 = 0x08;
/// The all-zero/no-chunk ring pattern (`0xB7010000`).
const EMPTY_CHUNK_WORD: u64 = 0xb701_0000;

/// `cChunkResolve` vtable.
const CHUNK_RESOLVE_VTABLE: u32 = 0x0049_5150;

/// `RCMP_AV_PLAYER` fields.
const AV_PLAYER_AUDIO: u32 = 0x00;
const AV_PLAYER_VIDEO_STREAM: u32 = 0x30;
const AV_PLAYER_CURRENT_FRAME_NUMBER: u32 = 0x44;
const AV_PLAYER_GOAL_FRAME: u32 = 0x48;
const AV_PLAYER_STREAMER: u32 = 0x60;
const AV_PLAYER_DECODER: u32 = 0x64;
const AV_PLAYER_SUBTITLES: u32 = 0x70;
const AV_PLAYER_CURR_FRAME: u32 = 0x74;

/// `RCMP_AV_AUDIO` fields.
const AV_AUDIO_BUFFER: u32 = 0x04;
const AV_AUDIO_STREAM: u32 = 0x0c;
const AV_AUDIO_REQUEST: u32 = 0x10;

/// `RCMP_AV_SUBTITLE_ARRAY` fields and the `RCMP_AV_SUBTITLE` record.
const SUBTITLE_ARRAY_BASE: u32 = 0x00;
const SUBTITLE_ARRAY_COUNT: u32 = 0x04;
const SUBTITLE_RECORD: u32 = 0x34;
const SUB_FRAME_NUMBER: u32 = 0x14;

/// `RCMP_AV_SUBTITLE` fields written by the constructor.
const SUB_POS_X: u32 = 0x00;
const SUB_POS_Y: u32 = 0x04;
const SUB_WIDTH: u32 = 0x08;
const SUB_HEIGHT: u32 = 0x0c;
const SUB_STR_ID: u32 = 0x10;
const SUB_JUSTIFY_X: u32 = 0x18;
const SUB_JUSTIFY_Y: u32 = 0x1c;
const SUB_SHAPE_INDEX: u32 = 0x20;
const SUB_A: u32 = 0x24;
const SUB_R: u32 = 0x25;
const SUB_G: u32 = 0x26;
const SUB_B: u32 = 0x27;
const SUB_TEXTURE_PTR: u32 = 0x28;
const SUB_STRING_PTR: u32 = 0x2c;
const SUB_WRAP_STRING_PTR: u32 = 0x30;

/// `RCMP_SYSTEM` and `RCMP_DECODER` vtables.
const RCMP_SYSTEM_VTABLE: u32 = 0x0045_6890;
const RCMP_DECODER_VTABLE: u32 = 0x0045_68a8;
const RCMP_DECODER_FIRST_CHUNK: u32 = 0x00;
const RCMP_DECODER_IDATA: u32 = 0x04;
const RCMP_DECODER_CODEC: u32 = 0x14;
const RCMP_DECODER_VTABLE_OFF: u32 = 0x18;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

/// Run `f` with a scratch stack frame of `size` bytes below `sp` and restore `sp` afterwards.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// An unaligned little-endian 64-bit load (`ldl(rt, addr+7); ldr(rt, addr)`).
fn read_unaligned64(c: &mut Cpu, addr: u32) -> u64 {
    let base = addr & !7;
    let s = addr & 7;
    let m = c.bus.read64(base);
    if s == 0 {
        m
    } else {
        let n = c.bus.read64(base.wrapping_add(8));
        (m >> (s * 8)) | (n << (64 - s * 8))
    }
}

/// An unaligned little-endian 64-bit store (`sdl(rt, addr+7); sdr(rt, addr)`).
fn write_unaligned64(c: &mut Cpu, addr: u32, v: u64) {
    let base = addr & !7;
    let s = addr & 7;
    if s == 0 {
        c.bus.write64(base, v);
    } else {
        let low_mask = (1u64 << (s * 8)) - 1;
        let m = c.bus.read64(base);
        c.bus.write64(base, (m & low_mask) | (v << (s * 8)));
        let n = c.bus.read64(base.wrapping_add(8));
        c.bus
            .write64(base.wrapping_add(8), (n & !low_mask) | (v >> (64 - s * 8)));
    }
}

// --- PS2_SONY_CODEC_INTERNAL_feedChunk (0x3b0b40). ---------------------------------------------

/// `void PS2_SONY_CODEC_INTERNAL_feedChunk(self, consumer, callbackArg)` (0x3b0b40).
pub fn ps2_sony_codec_internal_feed_bitstream(
    c: &mut Cpu,
    self_full: u64,
    stream_full: u64,
) -> R<()> {
    let me = self_full as u32;
    let decoder = c.lw(me.wrapping_add(CODEC_DECODER));
    let blk = call_full(c, RCMP_DECODER_GET_CHUNK, [decoder, 0, 0, 0, 0, 0, 0, 0])?;
    let mut data = 0u64;
    if blk != 0 {
        data = c.lw((blk as u32).wrapping_add(CHUNK_DATA_TO_DECODE));
    }
    let total: u64;
    if data == 0 {
        total = 0x10;
        let mut i: u64 = 0;
        loop {
            let dest = rd32(c, me.wrapping_add(CODEC_CHUNK_BUFFER_UNCACHED)).wrapping_add(i as u32);
            i = sx((i as u32).wrapping_add(4));
            let more = (i as i64) < 16;
            c.sw(dest, EMPTY_CHUNK_WORD);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003b_0be8);
            }
        }
    } else {
        let size = c.lw((blk as u32).wrapping_add(CHUNK_DATA_TO_DECODE_SIZE));
        let buf = c.lw(me.wrapping_add(CODEC_CHUNK_BUFFER_UNCACHED));
        let size_minus8 = sx((size as u32).wrapping_sub(8));
        total = sx(((size as u32).wrapping_add(7)) & !0xf);
        let _ = call_full(c, EA_MEM_COPY, [buf, data, size_minus8, 0, 0, 0, 0, 0])?;
        let limit = sx((total as u32).wrapping_add(0x10));
        let mut i = size_minus8;
        if (i as i64) < (limit as i64) {
            loop {
                let dest =
                    rd32(c, me.wrapping_add(CODEC_CHUNK_BUFFER_UNCACHED)).wrapping_add(i as u32);
                i = sx((i as u32).wrapping_add(4));
                let more = (i as i64) < (limit as i64);
                c.sw(dest, 0);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003b_0bb8);
                }
            }
        }
    }
    if blk != 0 {
        let decoder = c.lw(me.wrapping_add(CODEC_DECODER));
        let _ = call_full(
            c,
            RCMP_DECODER_RELEASE_CHUNK,
            [decoder, blk, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let count = c.lw(me.wrapping_add(CODEC_CHUNKS_FED));
    let hdr = c.lw(me.wrapping_add(CODEC_CHUNK_BUFFER));
    let next = sx((count as u32).wrapping_add(1));
    c.sw(me.wrapping_add(CODEC_CHUNKS_FED), next);
    let _ = call_full(c, SCE_MPEG_ADD_BS, [stream_full, hdr, total, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cWScriptCache_Alloc (0x3ac800). -----------------------------------------------------------

/// `void cWScriptCache_Alloc(self, count)` (0x3ac800).
pub fn cwscriptcache_alloc(c: &mut Cpu, self_full: u64, count_full: u64) -> R<()> {
    let me = self_full as u32;
    let old = read_cache(c, me).entries;
    if old != 0 {
        let old_count = c.lw(old.wrapping_sub(WSCRIPT_ENTRY_HEADER));
        let prod = (old_count as u32).wrapping_mul(WSCRIPT_ENTRY_STRIDE);
        let mut p = old.wrapping_add(prod);
        if old != p {
            p = p.wrapping_sub(WSCRIPT_ENTRY_STRIDE);
            loop {
                let _ = call_full(c, T_WSCRIPT_CACHE_DTOR, [sx(p), 0, 0, 0, 0, 0, 0, 0])?;
                let base = read_cache(c, me).entries;
                if base != p {
                    p = p.wrapping_sub(WSCRIPT_ENTRY_STRIDE);
                    if event_due(c) {
                        deliver_event_here(c, 0x003a_c850);
                    }
                    continue;
                }
                let free_ptr = sx(base.wrapping_sub(WSCRIPT_ENTRY_HEADER));
                let _ = call_full(c, EA_MEM_FREE, [free_ptr, 0, 0, 0, 0, 0, 0, 0])?;
                break;
            }
        } else {
            let free_ptr = sx(old.wrapping_sub(WSCRIPT_ENTRY_HEADER));
            let _ = call_full(c, EA_MEM_FREE, [free_ptr, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    let count = count_full as u32;
    cache(c, me).count = count;
    let size = sx(count
        .wrapping_mul(WSCRIPT_ENTRY_STRIDE)
        .wrapping_add(WSCRIPT_ENTRY_HEADER));
    let mem = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            size,
            WSCRIPT_CACHE_TAG,
            WSCRIPT_CACHE_ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let arr = sx((mem as u32).wrapping_add(WSCRIPT_ENTRY_HEADER));
    c.sw(mem as u32, count_full);
    let mut entry = arr;
    if count_full != 0 {
        let mut remaining = sx(count.wrapping_sub(1));
        loop {
            remaining = sx((remaining as u32).wrapping_sub(1));
            let _ = call_full(c, T_WSCRIPT_CACHE_CTOR, [entry, 0, 0, 0, 0, 0, 0, 0])?;
            let more = remaining != u64::MAX;
            entry = sx((entry as u32).wrapping_add(WSCRIPT_ENTRY_STRIDE));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003a_c8b0);
            }
        }
    }
    let w = cache(c, me);
    w.entries = arr as u32;
    w.loading = 0;
    // Plugins find a section's scripts through this word (`docs/plugins.md`).
    c.sync_object(me);
    Ok(())
}

// --- cWScriptCache_SetData (0x3aca10). ---------------------------------------------------------

/// `void cWScriptCache_SetData(self, index, value)` (0x3aca10).
pub fn cwscript_cache_set_data(
    c: &mut Cpu,
    self_full: u64,
    index_full: u64,
    value_full: u64,
) -> R<()> {
    let item = sx(read_cache(c, self_full as u32).entry_addr(index_full as u32));
    let _ = call_full(
        c,
        T_WSCRIPT_CACHE_SET_DATA,
        [item, index_full, value_full, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cWScriptCache_GetData (0x3aca38). ---------------------------------------------------------

/// `int cWScriptCache_GetData(self, index)` (0x3aca38).
pub fn c_wscript_cache_get_data(c: &mut Cpu, self_full: u64, index_full: u64) -> u32 {
    let entry = read_cache(c, self_full as u32).entry_addr(index_full as u32);
    rd32(c, entry.wrapping_add(WSCRIPT_ENTRY_DATA))
}

// --- tWScriptCacheEntry_ctor (0x3aca50). -------------------------------------------------------

/// `tWScriptCacheEntry* tWScriptCache_ctor(self)` (0x3aca50).
pub fn t_wscript_cache_ctor(c: &mut Cpu, self_full: u64) -> u64 {
    let this = self_full as u32;
    c.sh(this.wrapping_add(WSCRIPT_ENTRY_TYPE), 0);
    c.sw(this.wrapping_add(WSCRIPT_ENTRY_HANDLE), 0xffff_ffff);
    c.sw(this.wrapping_add(WSCRIPT_ENTRY_DATA), 0);
    c.sh(this.wrapping_add(WSCRIPT_ENTRY_OWNED), 0);
    self_full
}

// --- tWScriptCacheEntry_dtor (0x3aca70). -------------------------------------------------------

/// `void tWScriptCache_dtor(self, flags)` (0x3aca70).
pub fn wscript_cache_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let me = self_full as u32;
    let block = c.lw(me.wrapping_add(WSCRIPT_ENTRY_DATA));
    if block != 0 {
        let owned = c.lh(me.wrapping_add(WSCRIPT_ENTRY_OWNED)) == 0;
        if owned {
            let _ = call_full(c, EA_MEM_FREE, [block, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    if (flags_full & 1) != 0 {
        let _ = call_full(c, BUILTIN_DELETE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- tWScriptCacheEntry_SetData (0x3acc50). ----------------------------------------------------

/// `void tWScriptCache_SetData(item, index, value)` (0x3acc50).
pub fn wscript_cache_set_data(
    c: &mut Cpu,
    item_full: u64,
    index_full: u64,
    value_full: u64,
) -> R<()> {
    let item = item_full as u32;
    c.sw(item.wrapping_add(WSCRIPT_ENTRY_DATA), value_full);
    let world = sx(current_world(c));
    c.sh(item.wrapping_add(WSCRIPT_ENTRY_TYPE), 2);
    c.sh(item.wrapping_add(WSCRIPT_ENTRY_OWNED), 1);
    let _ = call_full(
        c,
        T_WSCRIPT_CACHE_RELOCATE,
        [item_full, world, index_full, index_full, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- tWScriptCacheEntry_Free (0x3acc90). -------------------------------------------------------

/// `void tWScriptCache_Free(entry)` (0x3acc90).
pub fn t_w_script_cache_free(c: &mut Cpu, entry_full: u64) -> R<()> {
    let entry = entry_full as u32;
    let block = c.lw(entry.wrapping_add(WSCRIPT_ENTRY_DATA));
    if block != 0 {
        let owned = c.lh(entry.wrapping_add(WSCRIPT_ENTRY_OWNED)) == 0;
        if owned {
            let _ = call_full(c, EA_MEM_FREE, [block, 0, 0, 0, 0, 0, 0, 0])?;
        }
        c.sw(entry.wrapping_add(WSCRIPT_ENTRY_DATA), 0);
    }
    c.sh(entry.wrapping_add(WSCRIPT_ENTRY_TYPE), 0);
    Ok(())
}

// --- World/module getters and light reset. -----------------------------------------------------

/// `cGame* SSXApp_GetGameModule()` (0x3ad188).
pub fn ssx_app_get_game_module(c: &mut Cpu) -> u32 {
    let app = rd32(c, (c.g[GP][0] as u32).wrapping_sub(GP_SSX_APP));
    rd32(c, app.wrapping_add(SSX_APP_GAME))
}

/// `cOcclusionMan* GameModule_GetOcclusionMan()` (0x3ad198).
pub fn game_module_get_occlusion_man(c: &mut Cpu) -> u32 {
    let app = rd32(c, (c.g[GP][0] as u32).wrapping_sub(GP_SSX_APP));
    let game = rd32(c, app.wrapping_add(SSX_APP_GAME));
    c.read_object::<GameModule, _>(game, |g| g.occlusion_man)
}

/// `void World_ResetLights()` (0x3ad1a8).
pub fn world_reset_lights(c: &mut Cpu) -> R<()> {
    let app = rd32(c, (c.g[GP][0] as u32).wrapping_sub(GP_SSX_APP));
    let game = rd32(c, app.wrapping_add(SSX_APP_GAME));
    let lights = sx(c.read_object::<GameModule, _>(game, |g| g.world_light_man));
    let _ = call_full(
        c,
        WORLD_LIGHT_MAN_RESET_REGIONS,
        [lights, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let app = rd32(c, (c.g[GP][0] as u32).wrapping_sub(GP_SSX_APP));
    let game = rd32(c, app.wrapping_add(SSX_APP_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    if ai != 0 {
        let count = c.read_object::<Ai, _>(ai, |a| a.riders_allocated) as i64;
        if count > 0 {
            let mut rider = c.read_object::<Ai, _>(ai, |a| a.riders[0]);
            let mut i: i32 = 0;
            loop {
                i = i.wrapping_add(1);
                let _ = call_full(
                    c,
                    RIDER_CLEAR_NEARBY_LIGHTS,
                    [sx(rider), 0, 0, 0, 0, 0, 0, 0],
                )?;
                let count = c.read_object::<Ai, _>(ai, |a| a.riders_allocated) as i64;
                let more = (i as i64) < count;
                if !more {
                    break;
                }
                match c.read_object::<Ai, _>(ai, |a| a.riders.get(i as usize).copied()) {
                    Some(r) => rider = r,
                    None => {
                        (c.hooks.fatal)(c, 0x003a_d1f8, "AI rider index past the rider table");
                        return Ok(());
                    }
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003a_d1f8);
                }
            }
        }
    }
    Ok(())
}

// --- cChunkResolve base destructor (0x3adc18). ------------------------------------------------

/// `void cPS2ChunkResolve_BaseDtor(self, flags)` (0x3adc18).
pub fn c_ps2_chunk_resolve_base_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let this = self_full as u32;
    c.sw(this.wrapping_add(8), CHUNK_RESOLVE_VTABLE as u64);
    if (flags_full & 1) != 0 {
        let _ = call_full(c, BUILTIN_DELETE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- tWScriptCacheEntry field getters (0x3adce0..0x3add70). -----------------------------------

fn wscript_cache_field(c: &mut Cpu, self_full: u64, offset: u32) -> u32 {
    let me = self_full as u32;
    if c.lh(me) != 3 {
        return 0;
    }
    let data = c.lw(me.wrapping_add(WSCRIPT_ENTRY_DATA));
    if data == 0 {
        return 0;
    }
    rd32(c, (data as u32).wrapping_add(offset))
}

/// `int tWScriptCache_GetProcessCount(entry)` (0x3adce0).
pub fn t_wscript_cache_get_process_count(c: &mut Cpu, self_full: u64) -> u32 {
    wscript_cache_field(c, self_full, 0x28)
}

/// `void* tWScriptCache_GetProcesses(entry)` (0x3add10).
pub fn t_wscript_cache_get_processes(c: &mut Cpu, self_full: u64) -> u32 {
    wscript_cache_field(c, self_full, 0x2c)
}

/// `int tWScriptCache_GetMissionCount(entry)` (0x3add40).
pub fn t_wscript_cache_get_mission_count(c: &mut Cpu, self_full: u64) -> u32 {
    wscript_cache_field(c, self_full, 0x20)
}

/// `void* tWScriptCache_GetMissions(entry)` (0x3add70).
pub fn t_wscript_cache_get_missions(c: &mut Cpu, self_full: u64) -> u32 {
    wscript_cache_field(c, self_full, 0x24)
}

// --- RCMP_AV_PLAYER_AV_PLAYER1 (0x3ade08). ----------------------------------------------------

/// `RCMP_AV_PLAYER* RCMP_AV_PLAYER_AV_PLAYER1(self, videoSource, videoBufferSize, audioSource,
/// audioBufferSize, sourceType, noAudio)` (0x3ade08): clear `mStreamer.m_Streamer`, forward all
/// arguments to `RCMP_AV_PLAYER_Init` with the two data sizes zero and `noAudio` on the stack,
/// and return the whole incoming `self`.
pub fn av_player_ctor_2(
    c: &mut Cpu,
    self_full: u64,
    video_source: u64,
    video_buffer_size: u64,
    audio_source: u64,
    audio_buffer_size: u64,
    source_type: u64,
    no_audio: u64,
) -> R<u64> {
    let this = self_full as u32;
    c.sw(this.wrapping_add(AV_PLAYER_STREAMER), 0);
    with_frame(c, 0x30, |c, buf| {
        c.sw(buf, no_audio);
        let _ = call_full(
            c,
            AV_PLAYER_INIT,
            [
                self_full,
                video_source,
                0,
                video_buffer_size,
                audio_source,
                0,
                audio_buffer_size,
                source_type,
            ],
        )?;
        Ok(())
    })?;
    Ok(self_full)
}

// --- RCMP_AV_PLAYER_GetFrame (0x3ae6c8). -------------------------------------------------------

/// `RCMP_FRAME* RCMP_AV_PLAYER_GetFrame(self, float position)` (0x3ae6c8).
pub fn av_player_decode_frame(c: &mut Cpu, self_full: u64, position: FpuF32) -> R<u32> {
    let me = self_full as u32;
    c.f[0] = position.0;
    c.swc1(0, me.wrapping_add(AV_PLAYER_GOAL_FRAME));
    let frame_arg = call_full(c, FIXUNSSFSI, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let decoder = c.lw(me.wrapping_add(AV_PLAYER_DECODER));
    let frame = call_full(
        c,
        RCMP_DECODER_DECODE_FRAME,
        [decoder, frame_arg, 0, 0, 0, 0, 0, 0],
    )?;
    let decoder = c.lw(me.wrapping_add(AV_PLAYER_DECODER));
    c.sw(me.wrapping_add(AV_PLAYER_CURR_FRAME), frame);
    let frame_number = call_full(
        c,
        RCMP_DECODER_GET_FRAME_NUMBER,
        [decoder, 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(
        me.wrapping_add(AV_PLAYER_CURRENT_FRAME_NUMBER),
        frame_number,
    );
    Ok(rd32(c, me.wrapping_add(AV_PLAYER_CURR_FRAME)))
}

// --- RCMP_AV_PLAYER_GetSubtitle (0x3ae718). ----------------------------------------------------

/// `RCMP_AV_SUBTITLE* RCMP_AV_PLAYER_GetSubtitle(self)` (0x3ae718).
pub fn av_player_get_current_subtitle(c: &mut Cpu, self_full: u64) -> R<u64> {
    let me = self_full as u32;
    let list = c.lw(me.wrapping_add(AV_PLAYER_SUBTITLES));
    if list == 0 {
        return Ok(0);
    }
    let current = c.lw(me.wrapping_add(AV_PLAYER_CURR_FRAME));
    if current != 0 {
        let frame = c.lw(me.wrapping_add(AV_PLAYER_CURRENT_FRAME_NUMBER));
        let r = call_full(
            c,
            AV_FIND_SUBTITLE_BY_FRAME,
            [list, frame, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(r)
    } else {
        c.f[12] = c.bus.read32(me.wrapping_add(AV_PLAYER_GOAL_FRAME));
        let frame = call_full(c, FIXUNSSFSI, [list, 0, 0, 0, 0, 0, 0, 0])?;
        let list = c.lw(me.wrapping_add(AV_PLAYER_SUBTITLES));
        let r = call_full(
            c,
            AV_FIND_SUBTITLE_BY_FRAME,
            [list, frame, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(r)
    }
}

// --- RCMP_AV_PLAYER_SetVol (0x3ae978). ---------------------------------------------------------

/// `int RCMP_AV_PLAYER_SetVol(self, volume)` (0x3ae978).
pub fn av_player_set_volume(c: &mut Cpu, self_full: u64, volume_full: u64) -> R<u64> {
    let audio = c.lw((self_full as u32).wrapping_add(AV_PLAYER_AUDIO));
    if audio == 0 {
        return Ok(0);
    }
    let r = call_full(
        c,
        AV_AUDIO_SET_VOLUME,
        [audio, volume_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(r)
}

// --- RCMP_AV_PLAYER_releaseVideoChunk (0x3aece0). ----------------------------------------------

/// `void* RCMP_AV_PLAYER_releaseVideoChunk(self, chunk)` (0x3aece0).
pub fn av_player_release_chunk(c: &mut Cpu, self_full: u64, chunk_full: u64) -> R<u64> {
    let me = self_full as u32;
    let stream = c.lw(me.wrapping_add(AV_PLAYER_VIDEO_STREAM));
    let chunk_data = c.lw(chunk_full as u32);
    let r = call_full(
        c,
        STREAM_FILE_RELEASE_CHUNK,
        [stream, chunk_data, 0, 0, 0, 0, 0, 0],
    )?;
    if chunk_full != 0 {
        let target = c.lw(RCMP_FREE_FUNC_PTR) as u32;
        let r = call_full(c, target, [chunk_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(r)
    } else {
        Ok(r)
    }
}

// --- RCMP_avReleaseDataCallback (0x3aed20). ----------------------------------------------------

/// `void RCMP_avReleaseDataCallback(self, context, chunk)` (0x3aed20).
pub fn av_player_release_chunk_callback(c: &mut Cpu, context_full: u64, chunk_full: u64) -> R<()> {
    let player = c.lw(context_full as u32);
    let _ = call_full(
        c,
        AV_PLAYER_RELEASE_CHUNK,
        [player, chunk_full, chunk_full, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- RCMP_AV_AUDIO_AV_AUDIO (0x3aed40). --------------------------------------------------------

/// `RCMP_AV_AUDIO* RCMP_AV_AUDIO_AV_AUDIO(self, file, request)` (0x3aed40): when the sound system
/// is up, open a one-request stream of `SNDSTRM_CalcMemSize(1, 0x1e)` bytes (allocated through
/// the RCMP allocator at `D_00509430`) for `file` with default play options, queue the request
/// and start with the volume cell at `+0` set to 1.0; otherwise only call the assertion helper.
/// Answers the whole incoming `self`. Fields: `+4` buffer, `+0xc` stream, `+0x10` request.
pub fn av_audio_init(
    c: &mut Cpu,
    self_full: u64,
    file_full: u64,
    request_full: u64,
    a3_full: u64,
) -> R<u64> {
    let me = self_full as u32;
    let initialized = call_full(c, SND_IS_INITIALIZED, [0; 8])?;
    if initialized == 0 {
        call_full(
            c,
            EA_ASSERT_NOT_BUSY,
            [self_full, file_full, request_full, a3_full, 0, 0, 0, 0],
        )?;
        return Ok(self_full);
    }
    c.sw(me.wrapping_add(AV_AUDIO_BUFFER), 0);
    c.sw(me.wrapping_add(AV_AUDIO_STREAM), u64::MAX);
    c.sw(me.wrapping_add(AV_AUDIO_REQUEST), u64::MAX);
    let size = call_full(c, SNDSTRM_CALC_MEM_SIZE, [1, 0x1e, 0, 0, 0, 0, 0, 0])?;
    let alloc = c.lw(RCMP_ALLOC_FUNC_PTR) as u32;
    let flags = c.lw(RCMP_ALLOC_FLAGS);
    let buffer = call_full(c, alloc, [STR_AUDIO_BUFFER, size, 0, 0, flags, 0, 0, 0])?;
    c.sw(me.wrapping_add(AV_AUDIO_BUFFER), buffer);
    let stream = with_frame(c, 0x20, |c, options| {
        init_play_params(c, options);
        call_full(
            c,
            SNDSTRM_OPEN_EX,
            [file_full, sx(options), 1, 0x1e, buffer, size, 0, 0],
        )
    })?;
    c.sw(me.wrapping_add(AV_AUDIO_STREAM), stream);
    let request = call_full(
        c,
        SNDSTRM_QUEUE_FILE,
        [stream, u64::MAX, request_full, 0, 0, 0, 0, 0],
    )?;
    c.sw(me.wrapping_add(AV_AUDIO_REQUEST), request);
    c.sw(me, 0x3f80_0000);
    Ok(self_full)
}

// --- RCMP_AV_AUDIO__AV_AUDIO (0x3aee30). -------------------------------------------------------

/// `void RCMP_AV_AUDIO__AV_AUDIO(self, flags)` (0x3aee30).
pub fn av_audio_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let me = self_full as u32;
    let buffer = c.lw(me.wrapping_add(AV_AUDIO_BUFFER));
    if buffer != 0 {
        let stream = c.lw(me.wrapping_add(AV_AUDIO_STREAM));
        let _ = call_full(c, SNDSTRM_CLOSE, [stream, 0, 0, 0, 0, 0, 0, 0])?;
        let target = c.lw(RCMP_FREE_FUNC_PTR) as u32;
        let _ = call_full(c, target, [buffer, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(me.wrapping_add(AV_AUDIO_BUFFER), 0);
    }
    if (flags_full & 1) != 0 {
        let target = c.lw(RCMP_FREE_FUNC_PTR) as u32;
        let _ = call_full(c, target, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- RCMP_AV_AUDIO_StartSound (0x3aeef8). ------------------------------------------------------

/// `int RCMP_AV_AUDIO_StartSound(self)` (0x3aeef8).
pub fn av_audio_start(c: &mut Cpu, self_full: u64) -> R<u64> {
    let me = self_full as u32;
    let request = c.lw(me.wrapping_add(AV_AUDIO_REQUEST));
    if request == u64::MAX {
        return Ok(0);
    }
    let _ = call_full(c, SND_LOCK, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let request = c.lw(me.wrapping_add(AV_AUDIO_REQUEST));
    let r = call_full(c, SNDSTRM_SET_PREBUFFER, [request, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, SND_UNLOCK, [0, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(r)
}

// --- RCMP_AV_AUDIO_SetVol (0x3aef48). ----------------------------------------------------------

/// `int RCMP_AV_AUDIO_SetVol(self, volume)` (0x3aef48).
pub fn av_audio_set_volume(c: &mut Cpu, self_full: u64, volume_full: u64) -> R<u64> {
    let me = self_full as u32;
    let stream = c.lw(me.wrapping_add(AV_AUDIO_STREAM));
    if stream == u64::MAX {
        return Ok(0);
    }
    let _ = call_full(c, SND_LOCK, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let stream = c.lw(me.wrapping_add(AV_AUDIO_STREAM));
    let r = call_full(
        c,
        SNDSTRM_SET_VOLUME,
        [stream, volume_full, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(c, SND_UNLOCK, [0, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(r)
}

// --- RCMP_AV_SUBTITLE_ARRAY__AV_SUBTITLE_ARRAY (0x3af020). -------------------------------------

/// `void RCMP_AV_SUBTITLE_ARRAY__AV_SUBTITLE_ARRAY(self, flags)` (0x3af020).
pub fn av_free_subtitles(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let list = self_full as u32;
    let base = c.lw(list);
    if base != 0 {
        let count = c.lw((base as u32).wrapping_sub(0x10));
        let prod = (count as u32).wrapping_mul(SUBTITLE_RECORD);
        let end = sx((base as u32).wrapping_add(prod));
        let b = base;
        let mut v0 = end;
        if b != v0 {
            v0 = sx((v0 as u32).wrapping_sub(SUBTITLE_RECORD));
            loop {
                let more = b != v0;
                v0 = sx((v0 as u32).wrapping_sub(SUBTITLE_RECORD));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003a_f060);
                }
            }
        }
        let target = c.lw(RCMP_FREE_FUNC_PTR) as u32;
        let _ = call_full(
            c,
            target,
            [sx((base as u32).wrapping_sub(0x10)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(list, 0);
    }
    c.sw(list.wrapping_add(SUBTITLE_ARRAY_COUNT), 0);
    if (flags_full & 1) != 0 {
        let target = c.lw(RCMP_FREE_FUNC_PTR) as u32;
        let _ = call_full(c, target, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- RCMP_AV_SUBTITLE_ARRAY_FindSubtitle (0x3af258). -------------------------------------------

/// `RCMP_AV_SUBTITLE* RCMP_AV_SUBTITLE_ARRAY_FindSubtitle(self, key)` (0x3af258).
pub fn av_find_subtitle_by_frame(c: &mut Cpu, self_full: u64, key_full: u64) -> u64 {
    let list = self_full as u32;
    let count64 = c.lw(list.wrapping_add(SUBTITLE_ARRAY_COUNT));
    if count64 == 0 {
        return 0;
    }
    let base = c.lw(list.wrapping_add(SUBTITLE_ARRAY_BASE)) as u32;
    let count = count64 as i32;
    let t1 = count;
    let mut a0 = count;
    let mut a3: i32 = -1;
    if count.wrapping_add(1) >= 2 {
        let mut v0 = a0.wrapping_add(a3);
        loop {
            let v1 = ((v0 as u32) >> 31) as i32;
            let sum = (v0 as u32).wrapping_add(v1 as u32) as i32;
            let mid = sum >> 1;
            let prod = mid.wrapping_mul(SUBTITLE_RECORD as i32);
            let addr = base
                .wrapping_add(prod as u32)
                .wrapping_add(SUB_FRAME_NUMBER);
            let frame = c.lw(addr);
            if frame < key_full {
                a3 = mid;
            } else {
                a0 = mid;
            }
            let diff = a0.wrapping_sub(a3);
            if diff < 2 {
                break;
            }
            v0 = a0.wrapping_add(a3);
            if event_due(c) {
                deliver_event_here(c, 0x003a_f290);
            }
        }
    }
    let mut lo = a0.wrapping_sub(1);
    if !((-1i64) < lo as i64) {
        lo = 0;
    }
    let hi = t1.wrapping_sub(1);
    let index = if (lo as i64) < (hi as i64) { lo } else { hi };
    let prod = index.wrapping_mul(SUBTITLE_RECORD as i32);
    sx(base.wrapping_add(prod as u32))
}

// --- AV_SkipWhitespace (0x3af300). -------------------------------------------------------------

/// `void AV_SkipWhitespace(char** pp, unsigned int* plen)` (0x3af300).
pub fn av_skip_whitespace(c: &mut Cpu, pp_full: u64, plen_full: u64) {
    let pp = pp_full as u32;
    let plen = plen_full as u32;
    let count = c.lw(plen);
    let t0 = c.lw(pp);
    let mut a3: u64 = 0;
    if count != 0 {
        let first = c.lb(t0 as u32);
        let idx = sx((first as u32).wrapping_add(CTYPE_BASE)) as u32;
        if (c.bus.read8(idx) & 8) != 0 {
            let t1 = count;
            let mut a2 = t0;
            a3 = sx((a3 as u32).wrapping_add(1));
            loop {
                let more = a3 < t1;
                a2 = sx((a2 as u32).wrapping_add(1));
                if !more {
                    break;
                }
                let ch = c.lb(a2 as u32);
                let idx = sx((ch as u32).wrapping_add(CTYPE_BASE)) as u32;
                if (c.bus.read8(idx) & 8) == 0 {
                    break;
                }
                a3 = sx((a3 as u32).wrapping_add(1));
                if event_due(c) {
                    deliver_event_here(c, 0x003a_f338);
                }
            }
        }
    }
    let new_ptr = sx((t0 as u32).wrapping_add(a3 as u32));
    c.sw(pp, new_ptr);
    let count = c.lw(plen);
    let new_len = sx((count as u32).wrapping_sub(a3 as u32));
    c.sw(plen, new_len);
}

// --- AV_StrICmp (0x3af378). --------------------------------------------------------------------

/// `int AV_StrICmp(const char* lhs, const char* rhs)` (0x3af378).
pub fn av_str_icmp(c: &mut Cpu, a_full: u64, b_full: u64) -> u32 {
    let a_base = a_full as u32;
    let b_base = b_full as u32;
    let mut diff_acc: u32 = 0;
    let mut i: u32 = 0;
    if c.lb(a_base) != 0 && c.lb(b_base) != 0 {
        let mut a_ptr = a_base;
        let mut b_ptr = b_base;
        loop {
            let ca = c.lb(a_ptr) as i32;
            let cb = c.lb(b_ptr) as i32;
            let lower_a = if (c.bus.read8((ca as u32).wrapping_add(CTYPE_BASE)) & 1) == 0 {
                ca
            } else {
                ca.wrapping_add(0x20)
            };
            let lower_b = if (c.bus.read8((cb as u32).wrapping_add(CTYPE_BASE)) & 1) == 0 {
                cb
            } else {
                cb.wrapping_add(0x20)
            };
            let diff = lower_a.wrapping_sub(lower_b);
            diff_acc = diff_acc.wrapping_add(diff as u32);
            a_ptr = a_ptr.wrapping_add(1);
            if diff_acc != 0 {
                return diff_acc;
            }
            let a_end = c.lb(a_ptr) == 0;
            i = i.wrapping_add(1);
            if a_end {
                break;
            }
            b_ptr = b_base.wrapping_add(i);
            if c.lb(b_ptr) == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003a_f3a8);
            }
        }
    }
    let ca = c.lb(a_base.wrapping_add(i)) as i32;
    let cb = c.lb(b_base.wrapping_add(i)) as i32;
    ca.wrapping_sub(cb) as u32
}

// --- RCMP_AV_SUBTITLE_AV_SUBTITLE (0x3b0340). --------------------------------------------------

/// `RCMP_AV_SUBTITLE* RCMP_AV_SUBTITLE_AV_SUBTITLE(self)` (0x3b0340).
pub fn av_subtitle_init(c: &mut Cpu, self_full: u64) -> u64 {
    let this = self_full as u32;
    c.sw(this.wrapping_add(SUB_POS_X), 0x20);
    c.sw(this.wrapping_add(SUB_POS_Y), 0x15e);
    c.sw(this.wrapping_add(SUB_WIDTH), 0x258);
    c.sw(this.wrapping_add(SUB_HEIGHT), 0x32);
    c.sw(this.wrapping_add(SUB_FRAME_NUMBER), 0xffff_ffff);
    c.sb(this.wrapping_add(SUB_B), 0xff);
    c.sw(this.wrapping_add(SUB_JUSTIFY_Y), 2);
    c.sw(this.wrapping_add(SUB_STR_ID), 0xffff_ffff);
    c.sb(this.wrapping_add(SUB_A), 0xff);
    c.sb(this.wrapping_add(SUB_R), 0xff);
    c.sb(this.wrapping_add(SUB_G), 0xff);
    c.sw(this.wrapping_add(SUB_JUSTIFY_X), 2);
    c.sw(this.wrapping_add(SUB_SHAPE_INDEX), 0);
    c.sw(this.wrapping_add(SUB_TEXTURE_PTR), 0);
    c.sw(this.wrapping_add(SUB_STRING_PTR), 0);
    c.sw(this.wrapping_add(SUB_WRAP_STRING_PTR), 0);
    self_full
}

// --- RCMP_SYSTEM_ctor (0x3b0410). --------------------------------------------------------------

/// `RCMP_SYSTEM* RCMP_SYSTEM_ctor(self)` (0x3b0410).
pub fn rcmp_system_ctor(c: &mut Cpu, self_full: u64) -> u64 {
    let this = self_full as u32;
    c.sw(this, 0);
    c.sw(this.wrapping_add(0x0c), RCMP_SYSTEM_VTABLE as u64);
    c.sw(this.wrapping_add(0x04), 0);
    self_full
}

// --- RCMP_DECODER_ctor (0x3b0430). -------------------------------------------------------------

/// `RCMP_DECODER* RCMP_DECODER_ctor(self, const RCMP_CODEC_IDATA* key)` (0x3b0430).
pub fn rcmp_decoder_ctor(c: &mut Cpu, self_full: u64, key_full: u64) -> R<u64> {
    let this = self_full as u32;
    c.sw(
        this.wrapping_add(RCMP_DECODER_VTABLE_OFF),
        RCMP_DECODER_VTABLE as u64,
    );
    let _ = call_full(
        c,
        RCMP_DECODER_INIT_CALLBACKS,
        [
            sx(this.wrapping_add(RCMP_DECODER_IDATA)),
            key_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let key = key_full as u32;
    let first = read_unaligned64(c, key);
    let second = read_unaligned64(c, key.wrapping_add(8));
    write_unaligned64(c, this.wrapping_add(RCMP_DECODER_IDATA), first);
    write_unaligned64(c, this.wrapping_add(RCMP_DECODER_IDATA + 8), second);
    c.sw(this.wrapping_add(RCMP_DECODER_CODEC), 0);
    c.sw(this.wrapping_add(RCMP_DECODER_FIRST_CHUNK), 0);
    Ok(self_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: u32) {
    set_ret(c, r);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_u64(c: &mut Cpu, ra: u64, r: u64) {
    c.g[V0][0] = r;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_r_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        done_u64(c, ra, v);
    }
}

fn done_r_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        done_u32(c, ra, v);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_sony_codec_internal_feed_bitstream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sony_codec_internal_feed_bitstream(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cwscriptcache_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cwscriptcache_alloc(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cwscript_cache_set_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cwscript_cache_set_data(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_wscript_cache_get_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_wscript_cache_get_data(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, v);
}

fn a_t_wscript_cache_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = t_wscript_cache_ctor(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_wscript_cache_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_cache_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_cache_set_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_cache_set_data(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_t_w_script_cache_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = t_w_script_cache_free(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_app_get_game_module(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ssx_app_get_game_module(c);
    done_u32(c, ra, v);
}

fn a_game_module_get_occlusion_man(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = game_module_get_occlusion_man(c);
    done_u32(c, ra, v);
}

fn a_world_reset_lights(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_reset_lights(c);
    done_void(c, ra, r);
}

fn a_c_ps2_chunk_resolve_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_chunk_resolve_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_t_wscript_cache_get_process_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = t_wscript_cache_get_process_count(c, arg64(c, 0));
    done_u32(c, ra, v);
}

fn a_t_wscript_cache_get_processes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = t_wscript_cache_get_processes(c, arg64(c, 0));
    done_u32(c, ra, v);
}

fn a_t_wscript_cache_get_mission_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = t_wscript_cache_get_mission_count(c, arg64(c, 0));
    done_u32(c, ra, v);
}

fn a_t_wscript_cache_get_missions(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = t_wscript_cache_get_missions(c, arg64(c, 0));
    done_u32(c, ra, v);
}

fn a_av_player_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_ctor_2(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
    );
    done_r_u64(c, ra, r);
}

fn a_av_player_decode_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_decode_frame(c, arg64(c, 0), farg(c, 0));
    done_r_u32(c, ra, r);
}

fn a_av_player_get_current_subtitle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_get_current_subtitle(c, arg64(c, 0));
    done_r_u64(c, ra, r);
}

fn a_av_player_set_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_set_volume(c, arg64(c, 0), arg64(c, 1));
    done_r_u64(c, ra, r);
}

fn a_av_player_release_chunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_release_chunk(c, arg64(c, 0), arg64(c, 1));
    done_r_u64(c, ra, r);
}

fn a_av_player_release_chunk_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_release_chunk_callback(c, arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_av_audio_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_audio_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_av_audio_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_audio_init(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_r_u64(c, ra, r);
}

fn a_av_audio_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_audio_start(c, arg64(c, 0));
    done_r_u64(c, ra, r);
}

fn a_av_audio_set_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_audio_set_volume(c, arg64(c, 0), arg64(c, 1));
    done_r_u64(c, ra, r);
}

fn a_av_free_subtitles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_free_subtitles(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_av_find_subtitle_by_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = av_find_subtitle_by_frame(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, v);
}

fn a_av_skip_whitespace(c: &mut Cpu) {
    av_skip_whitespace(c, arg64(c, 0), arg64(c, 1));
    ret(c);
}

fn a_av_str_icmp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = av_str_icmp(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, v);
}

fn a_av_subtitle_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = av_subtitle_init(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_rcmp_system_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = rcmp_system_ctor(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_rcmp_decoder_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_ctor(c, arg64(c, 0), arg64(c, 1));
    done_r_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003b_0b40,
        a_ps2_sony_codec_internal_feed_bitstream,
        "PS2_SONY_CODEC_INTERNAL_FeedBitstream",
    ),
    (0x003a_c800, a_cwscriptcache_alloc, "cWScriptCache_Alloc"),
    (
        0x003a_ca10,
        a_cwscript_cache_set_data,
        "cWScriptCache_SetData",
    ),
    (
        0x003a_ca38,
        a_c_wscript_cache_get_data,
        "cWScriptCache_GetData",
    ),
    (0x003a_ca50, a_t_wscript_cache_ctor, "tWScriptCache_ctor"),
    (0x003a_ca70, a_wscript_cache_dtor, "tWScriptCache_dtor"),
    (
        0x003a_cc50,
        a_wscript_cache_set_data,
        "tWScriptCache_SetData",
    ),
    (0x003a_cc90, a_t_w_script_cache_free, "tWScriptCache_Free"),
    (
        0x003a_d188,
        a_ssx_app_get_game_module,
        "SSXApp_GetGameModule",
    ),
    (
        0x003a_d198,
        a_game_module_get_occlusion_man,
        "GameModule_GetOcclusionMan",
    ),
    (0x003a_d1a8, a_world_reset_lights, "World_ResetLights"),
    (
        0x003a_dc18,
        a_c_ps2_chunk_resolve_base_dtor,
        "cPS2ChunkResolve_BaseDtor",
    ),
    (
        0x003a_dce0,
        a_t_wscript_cache_get_process_count,
        "tWScriptCache_GetProcessCount",
    ),
    (
        0x003a_dd10,
        a_t_wscript_cache_get_processes,
        "tWScriptCache_GetProcesses",
    ),
    (
        0x003a_dd40,
        a_t_wscript_cache_get_mission_count,
        "tWScriptCache_GetMissionCount",
    ),
    (
        0x003a_dd70,
        a_t_wscript_cache_get_missions,
        "tWScriptCache_GetMissions",
    ),
    (0x003a_de08, a_av_player_ctor_2, "AV_Player_ctor_2"),
    (
        0x003a_e6c8,
        a_av_player_decode_frame,
        "AV_Player_DecodeFrame",
    ),
    (
        0x003a_e718,
        a_av_player_get_current_subtitle,
        "AV_Player_GetCurrentSubtitle",
    ),
    (0x003a_e978, a_av_player_set_volume, "AV_Player_SetVolume"),
    (
        0x003a_ece0,
        a_av_player_release_chunk,
        "AV_Player_ReleaseChunk",
    ),
    (
        0x003a_ed20,
        a_av_player_release_chunk_callback,
        "AV_Player_ReleaseChunkCallback",
    ),
    (0x003a_ed40, a_av_audio_init, "AV_Audio_Init"),
    (0x003a_ee30, a_av_audio_dtor, "AV_Audio_dtor"),
    (0x003a_eef8, a_av_audio_start, "AV_Audio_Start"),
    (0x003a_ef48, a_av_audio_set_volume, "AV_Audio_SetVolume"),
    (0x003a_f020, a_av_free_subtitles, "AV_FreeSubtitles"),
    (
        0x003a_f258,
        a_av_find_subtitle_by_frame,
        "AV_FindSubtitleByFrame",
    ),
    (0x003a_f300, a_av_skip_whitespace, "AV_SkipWhitespace"),
    (0x003a_f378, a_av_str_icmp, "AV_StrICmp"),
    (0x003b_0340, a_av_subtitle_init, "AV_SubtitleInit"),
    (0x003b_0410, a_rcmp_system_ctor, "RCMP_SYSTEM_ctor"),
    (0x003b_0430, a_rcmp_decoder_ctor, "RCMP_DECODER_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    const GP_WSCRIPT_RELOCATE_GP: u32 = 0x16c8;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `wscriptcache`).
    const GATE: u32 = DATA + 0x4360;
    const MAGIC: u32 = 0x5e30_000b;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const REC: u32 = BASE + 0x400;
    const SELF: u32 = BASE + 0x1000;
    const BUF: u32 = BASE + 0x2000;
    const OBJ: u32 = BASE + 0x4000;

    // CFG answer slots (64-bit where the fake writes V0 whole).
    const CFG_GET_CHUNK_RET: u32 = 0x00;
    const CFG_FIX_RET: u32 = 0x08;
    const CFG_DECODE_RET: u32 = 0x10;
    const CFG_FRAME_NUM_RET: u32 = 0x18;
    const CFG_NEW_PTR: u32 = 0x20;
    const CFG_RELEASE_RET: u32 = 0x28;
    const CFG_FIND_RET: u32 = 0x30;
    const CFG_SET_VOLUME_RET: u32 = 0x38;
    const CFG_SUB_VOLUME_RET: u32 = 0x40;
    const CFG_PREBUF_RET: u32 = 0x48;
    const CFG_LOCK_FIELD: u32 = 0x50;
    const CFG_LOCK_NEW: u32 = 0x58;
    const CFG_MISC: u32 = 0x60;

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

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $gen:ident, $slot:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let v = c.bus.read64(CFG + $slot);
                c.g[V0][0] = v;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(
        fake_get_chunk,
        s13,
        f_003b06b0__generated,
        CFG_GET_CHUNK_RET
    );
    gated_fake!(fake_mem_copy, s14, f_003e6574__generated, CFG_MISC);
    gated_fake!(fake_release_chunk, s13, f_003b06f8__generated, CFG_MISC);
    gated_fake!(fake_sce_mpeg_add_bs, s15, f_004029d0__generated, CFG_MISC);
    gated_fake!(fake_wscript_dtor, s13, f_003aca70__generated, CFG_MISC);
    gated_fake!(fake_ea_mem_free, s10, f_00317e98__generated, CFG_MISC);
    gated_fake!(fake_operator_new, s10, f_00317e30__generated, CFG_NEW_PTR);
    gated_fake!(fake_wscript_ctor, s13, f_003aca50__generated, CFG_MISC);
    gated_fake!(fake_wscript_set_data, s13, f_003acc50__generated, CFG_MISC);
    gated_fake!(fake_relocate, s13, f_003accd8__generated, CFG_MISC);
    gated_fake!(fake_builtin_delete, s10, f_00317e50__generated, CFG_MISC);
    gated_fake!(fake_init_callbacks, s13, f_003b0738__generated, CFG_MISC);
    gated_fake!(fake_fix, s15, f_004139f8__generated, CFG_FIX_RET);
    gated_fake!(fake_decode, s13, f_003b0600__generated, CFG_DECODE_RET);
    gated_fake!(
        fake_frame_num,
        s13,
        f_003b0580__generated,
        CFG_FRAME_NUM_RET
    );
    gated_fake!(fake_find_subtitle, s13, f_003af258__generated, CFG_FIND_RET);
    gated_fake!(
        fake_audio_set_volume,
        s13,
        f_003aef48__generated,
        CFG_SET_VOLUME_RET
    );
    gated_fake!(
        fake_release_player_chunk,
        s13,
        f_003aece0__generated,
        CFG_MISC
    );
    gated_fake!(fake_stream_close, s13, f_003b7838__generated, CFG_MISC);
    gated_fake!(fake_snd_unlock, s13, f_003b58d8__generated, CFG_MISC);
    gated_fake!(
        fake_snd_set_prebuffer,
        s13,
        f_003b7d80__generated,
        CFG_PREBUF_RET
    );
    gated_fake!(
        fake_snd_set_volume,
        s13,
        f_003b7e70__generated,
        CFG_SUB_VOLUME_RET
    );
    gated_fake!(
        fake_stream_release_chunk,
        s14,
        f_003e13e8__generated,
        CFG_RELEASE_RET
    );
    gated_fake!(fake_world_light_reset, s09, f_002f5998__generated, CFG_MISC);
    gated_fake!(
        fake_rider_clear_lights,
        s00,
        f_00122658__generated,
        CFG_MISC
    );

    /// `RCMP_AV_PLAYER_Init` (0x3adec8): record all eight register arguments and the ninth stack
    /// argument (`noAudio`) in REC, so the boundary catches dropped `t0`..`t3`/stack lanes.
    fn fake_av_player_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_av_player_init),
                ssx3_ee::s13::f_003adec8__generated,
            );
        }
        let sp = c.g[SP][0] as u32;
        let vals = [
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            c.g[T0][0],
            c.g[T1][0],
            c.g[T2][0],
            c.g[T3][0],
            c.lw(sp),
        ];
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(REC + 8 * i as u32, *v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_Lock` (0x3b58a0): optionally rewrites the audio handle field of `a0` (the old bodies
    /// reload it after the lock; a typed body that hoists the field read would see the old value).
    fn fake_snd_lock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_snd_lock),
                ssx3_ee::s13::f_003b58a0__generated,
            );
        }
        let field = c.bus.read32(CFG + CFG_LOCK_FIELD);
        let new = c.bus.read32(CFG + CFG_LOCK_NEW);
        if new != 0 {
            let me = c.g[A0][0] as u32;
            c.bus.write32(me.wrapping_add(field), new);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B06B0),
                fake_get_chunk,
                prev_cell(fake_get_chunk),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_mem_copy,
                prev_cell(fake_mem_copy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B06F8),
                fake_release_chunk,
                prev_cell(fake_release_chunk),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004029D0),
                fake_sce_mpeg_add_bs,
                prev_cell(fake_sce_mpeg_add_bs),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ACA70),
                fake_wscript_dtor,
                prev_cell(fake_wscript_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ea_mem_free,
                prev_cell(fake_ea_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ACA50),
                fake_wscript_ctor,
                prev_cell(fake_wscript_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ACC50),
                fake_wscript_set_data,
                prev_cell(fake_wscript_set_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ACCD8),
                fake_relocate,
                prev_cell(fake_relocate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0738),
                fake_init_callbacks,
                prev_cell(fake_init_callbacks),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ADEC8),
                fake_av_player_init,
                prev_cell(fake_av_player_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004139F8),
                fake_fix,
                prev_cell(fake_fix),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0600),
                fake_decode,
                prev_cell(fake_decode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0580),
                fake_frame_num,
                prev_cell(fake_frame_num),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AF258),
                fake_find_subtitle,
                prev_cell(fake_find_subtitle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AEF48),
                fake_audio_set_volume,
                prev_cell(fake_audio_set_volume),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AECE0),
                fake_release_player_chunk,
                prev_cell(fake_release_player_chunk),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B7838),
                fake_stream_close,
                prev_cell(fake_stream_close),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
                fake_snd_lock,
                prev_cell(fake_snd_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
                fake_snd_unlock,
                prev_cell(fake_snd_unlock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B7D80),
                fake_snd_set_prebuffer,
                prev_cell(fake_snd_set_prebuffer),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B7E70),
                fake_snd_set_volume,
                prev_cell(fake_snd_set_volume),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E13E8),
                fake_stream_release_chunk,
                prev_cell(fake_stream_release_chunk),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F5998),
                fake_world_light_reset,
                prev_cell(fake_world_light_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00122658),
                fake_rider_clear_lights,
                prev_cell(fake_rider_clear_lights),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x80u32 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x80u32 {
            put32(c, REC + 4 * i, 0);
        }
        arm(c);
        r
    }

    macro_rules! pair {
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

    // --- PS2_SONY_CODEC_INTERNAL_FeedBitstream (0x3b0b40). -------------------------------------
    // Branches: GetChunk null (clears 16 bytes with 0xb7010000); chunk with data == 0 (same
    // clear) with ReleaseChunk; chunk with data != 0 (EA_MemCopy(size-8) then zero-fill through
    // total+0x10) for aligned and unaligned sizes; ReleaseChunk; sceMpegAddBs with stream, hdr
    // and total; count incremented.

    pair_void!(
        old_feed_bitstream,
        new_feed_bitstream,
        ssx3_ee::s13::f_003b0b40__generated,
        a_ps2_sony_codec_internal_feed_bitstream
    );

    #[test]
    fn ps2_sony_codec_internal_feed_bitstream_boundary() {
        fakes::boundary(old_feed_bitstream, new_feed_bitstream, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x003b_0b40);
            let me = SELF;
            let block = BUF;
            let data = BUF + 0x400;
            fill(c, &mut r, me, 0x100 / 4);
            fill(c, &mut r, block, 0x10 / 4);
            fill(c, &mut r, data, 0x400 / 4);
            let buf = BUF + 0x1000;
            fill(c, &mut r, buf, 0x200 / 4);
            put32(c, me + CODEC_DECODER, OBJ);
            put32(c, me + CODEC_CHUNK_BUFFER, BUF + 0x800);
            put32(c, me + CODEC_CHUNK_BUFFER_UNCACHED, buf);
            put32(c, me + CODEC_CHUNKS_FED, r.next_u32());
            let mode = seed % 4;
            if mode == 0 {
                put64(c, CFG + CFG_GET_CHUNK_RET, 0);
            } else {
                put64(c, CFG + CFG_GET_CHUNK_RET, block as u64);
                put32(
                    c,
                    block + CHUNK_DATA_TO_DECODE,
                    if mode == 1 { 0 } else { data },
                );
                let sizes = [8u32, 9, 0x10, 0x11, 0x20, 0x28, 0x30];
                put32(
                    c,
                    block + CHUNK_DATA_TO_DECODE_SIZE,
                    sizes[(seed as usize / 4) % sizes.len()],
                );
            }
            c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- cWScriptCache_Alloc (0x3ac800). -------------------------------------------------------
    // Branches: no old array; old array count 0 (free header only); old array count 1..3
    // (backward entry destructor loop then free); new count 0 (no ctor loop) and 1..6 (ctor
    // loop); header count store, array pointer, current cleared.

    pair_void!(
        old_wscript_alloc,
        new_wscript_alloc,
        ssx3_ee::s13::f_003ac800__generated,
        a_cwscriptcache_alloc
    );

    #[test]
    fn wscript_cache_view_round_trips() {
        use ssx3_ee_rt::GuestObject;
        let mut c = Cpu::detached();
        let addr = 0x20_0000;
        for k in 0..4u32 {
            c.bus.write32(addr + 4 * k, 0x1111_0001 * (k + 1));
        }
        let w = WScriptCache::load(&mut c.bus, addr);
        assert_eq!(
            w,
            WScriptCache {
                world: 0x1111_0001,
                entries: 0x2222_0002,
                count: 0x3333_0003,
                loading: 0x4444_0004
            }
        );
        for k in 0..4u32 {
            c.bus.write32(addr + 4 * k, 0);
        }
        w.store(&mut c.bus, addr);
        for k in 0..4u32 {
            assert_eq!(c.bus.read32(addr + 4 * k), 0x1111_0001 * (k + 1));
        }
        assert_eq!(w.entry_addr(3), 0x2222_0002 + 36);
        assert_eq!(w.entry_addr(u32::MAX), 0x2222_0002u32.wrapping_sub(12));
    }

    #[test]
    fn cwscriptcache_alloc_boundary() {
        fakes::boundary(old_wscript_alloc, new_wscript_alloc, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_c800);
            let me = SELF;
            let old_mem = BUF;
            let new_mem = BUF + 0x1000;
            fill(c, &mut r, me, 0x10 / 4);
            fill(c, &mut r, old_mem, 0x200 / 4);
            put64(c, CFG + CFG_NEW_PTR, new_mem as u64);
            if seed % 3 == 0 {
                put32(c, me + WSCRIPT_CACHE_BASE, 0);
            } else {
                let n = (seed / 3) % 4;
                put32(c, old_mem, n);
                put32(c, me + WSCRIPT_CACHE_BASE, old_mem + WSCRIPT_ENTRY_HEADER);
                for k in 0..4u32 {
                    let entry = old_mem + WSCRIPT_ENTRY_HEADER + k * WSCRIPT_ENTRY_STRIDE;
                    put32(c, entry + WSCRIPT_ENTRY_DATA, BUF + 0x800 + 0x10 * k);
                    put16(c, entry + WSCRIPT_ENTRY_OWNED, (k + seed) as u16 % 2);
                }
            }
            let count = if seed % 7 == 0 { 0 } else { 1 + (seed % 6) };
            put32(c, me + WSCRIPT_CACHE_COUNT, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
            c.g[A1][0] = count as u64;
        });
    }

    /// Plugins read the word at `cache + 4`, the sections' script entries, from guest memory
    /// (`docs/plugins.md`), while the cache is a live object. The read stands in for theirs: do not
    /// replace it with a typed one.
    #[test]
    fn guest_memory_holds_the_script_entries_for_plugins() {
        fakes::in_child(
            module_path!(),
            "guest_memory_holds_the_script_entries_for_plugins",
            || {
                let mut c = Cpu::detached();
                prepare(&mut c, 0, 0x003a_c800);
                for k in 0..4 {
                    put32(&mut c, SELF + 4 * k, 0);
                }
                crate::difftest::adopt_stale::<WScriptCache>(&mut c, SELF);
                assert!(cwscriptcache_alloc(&mut c, u64::from(SELF), 3).is_ok());
                let raw = c.bus.read32(SELF + 4);
                assert_ne!(raw, 0);
                assert_eq!(raw, read_cache(&mut c, SELF).entries);
            },
        );
    }

    // --- cWScriptCache_SetData (0x3aca10). -----------------------------------------------------
    // Branches: straight-line delegation with signed/positive indices and whole index/value
    // lanes forwarded to tWScriptCache_SetData.

    pair_void!(
        old_cache_set_data,
        new_cache_set_data,
        ssx3_ee::s13::f_003aca10__generated,
        a_cwscript_cache_set_data
    );

    #[test]
    fn cwscript_cache_set_data_boundary() {
        fakes::boundary(old_cache_set_data, new_cache_set_data, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_ca10);
            let me = SELF;
            let items = BUF + 0x800;
            fill(c, &mut r, me, 0x20 / 4);
            fill(c, &mut r, items, 0x100 / 4);
            put32(c, me + WSCRIPT_CACHE_BASE, items);
            let index: i32 = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 7,
                3 => -1,
                4 => -3,
                _ => (r.next_u32() % 16) as i32,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u32 as u64;
            c.g[A2][0] = full64(&mut r);
        });
    }

    // --- cWScriptCache_GetData (0x3aca38). -----------------------------------------------------
    // Leaf: index * 0xc entry lookup at +8 for positive and negative indices.

    pair!(
        old_cache_get_data,
        new_cache_get_data,
        ssx3_ee::s13::f_003aca38__generated,
        a_c_wscript_cache_get_data
    );

    #[test]
    fn c_wscript_cache_get_data_boundary() {
        fakes::boundary_mapped(
            old_cache_get_data,
            new_cache_get_data,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_ca38);
                let me = SELF;
                let items = BUF + 0x800;
                fill(c, &mut r, me, 0x10 / 4);
                fill(c, &mut r, items - 0x40, 0x200 / 4);
                put32(c, me + WSCRIPT_CACHE_BASE, items);
                let index: i32 = if seed % 5 == 0 {
                    -1 - (seed as i32 % 3)
                } else {
                    seed as i32 % 9
                };
                c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u32 as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWScriptCache_ctor (0x3aca50). --------------------------------------------------------
    // Leaf: straight-line field initialisation, whole incoming self returned.

    pair!(
        old_wscript_ctor,
        new_wscript_ctor,
        ssx3_ee::s13::f_003aca50__generated,
        a_t_wscript_cache_ctor
    );

    #[test]
    fn t_wscript_cache_ctor_boundary() {
        fakes::boundary_mapped(
            old_wscript_ctor,
            new_wscript_ctor,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_ca50);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWScriptCache_dtor (0x3aca70). --------------------------------------------------------
    // Branches: block == 0; block != 0 and owned (free with block); block != 0 and referenced
    // (no free); flags bit 0 clear / set (operator delete with whole self).

    pair_void!(
        old_wscript_dtor,
        new_wscript_dtor,
        ssx3_ee::s13::f_003aca70__generated,
        a_wscript_cache_dtor
    );

    #[test]
    fn t_wscript_cache_dtor_boundary() {
        fakes::boundary(old_wscript_dtor, new_wscript_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_ca70);
            let me = SELF;
            fill(c, &mut r, me, 0x20 / 4);
            put32(
                c,
                me + WSCRIPT_ENTRY_DATA,
                if seed % 4 != 0 { BUF + 0x100 } else { 0 },
            );
            put16(
                c,
                me + WSCRIPT_ENTRY_OWNED,
                if (seed / 4) % 2 == 0 { 0 } else { 1 },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed / 8) % 2) as u64;
        });
    }

    // --- tWScriptCache_SetData (0x3acc50). -----------------------------------------------------
    // Branches: straight-line value store, type/owned shorts, gp relocation tags read, and
    // Relocate with whole item/index lanes and index in both a2 and a3.

    pair_void!(
        old_entry_set_data,
        new_entry_set_data,
        ssx3_ee::s13::f_003acc50__generated,
        a_wscript_cache_set_data
    );

    #[test]
    fn wscript_cache_set_data_boundary() {
        fakes::boundary(old_entry_set_data, new_entry_set_data, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_cc50);
            fill(c, &mut r, SELF, 0x40 / 4);
            let tag_slot = GAME_GP.wrapping_add(GP_WSCRIPT_RELOCATE_GP);
            put32(c, tag_slot, r.next_u32());
            let index = if seed % 4 == 0 {
                0
            } else {
                high_bits(&mut r, seed / 2) | (seed as u64 % 9)
            };
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = index;
            c.g[A2][0] = full64(&mut r);
        });
    }

    // --- tWScriptCache_Free (0x3acc90). --------------------------------------------------------
    // Branches: block == 0; block != 0 owned (free); block != 0 borrowed (clear only); type
    // short cleared in all paths.

    pair_void!(
        old_entry_free,
        new_entry_free,
        ssx3_ee::s13::f_003acc90__generated,
        a_t_w_script_cache_free
    );

    #[test]
    fn t_w_script_cache_free_boundary() {
        fakes::boundary(old_entry_free, new_entry_free, 36, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_cc90);
            let entry = SELF;
            fill(c, &mut r, entry, 0x20 / 4);
            put32(
                c,
                entry + WSCRIPT_ENTRY_DATA,
                if seed % 3 != 0 { BUF + 0x100 } else { 0 },
            );
            put16(
                c,
                entry + WSCRIPT_ENTRY_OWNED,
                if (seed / 3) % 2 == 0 { 0 } else { 1 },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | entry as u64;
        });
    }

    // --- SSXApp_GetGameModule (0x3ad188). ------------------------------------------------------
    // Leaf: gp-relative app -> game pointer.

    pair!(
        old_get_game_module,
        new_get_game_module,
        ssx3_ee::s13::f_003ad188__generated,
        a_ssx_app_get_game_module
    );

    #[test]
    fn ssx_app_get_game_module_boundary() {
        fakes::boundary_mapped(
            old_get_game_module,
            new_get_game_module,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_d188);
                let app = OBJ;
                let game = SELF;
                fill(c, &mut r, game, 0x100 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_SSX_APP), app);
                put32(c, app + SSX_APP_GAME, r.next_u32());
                c.g[GP][0] = GAME_GP as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModule_GetOcclusionMan (0x3ad198). ------------------------------------------------
    // Leaf: gp-relative app -> game -> occlusion manager pointer.

    pair!(
        old_occlusion_man,
        new_occlusion_man,
        ssx3_ee::s13::f_003ad198__generated,
        a_game_module_get_occlusion_man
    );

    #[test]
    fn game_module_get_occlusion_man_boundary() {
        fakes::boundary_mapped(
            old_occlusion_man,
            new_occlusion_man,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_d198);
                let app = OBJ;
                let game = SELF;
                fill(c, &mut r, game, 0x100 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_SSX_APP), app);
                put32(c, app + SSX_APP_GAME, game);
                put32(c, game + GAME_OCCLUSION_MAN, r.next_u32());
                c.g[GP][0] = GAME_GP as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- World_ResetLights (0x3ad1a8). ---------------------------------------------------------
    // Branches: AI == 0; AI rider count <= 0 (-1, 0); count 1..4 (Rider_ClearNearbyLights loop,
    // reloading the count and advancing the rider slot); light manager reset always called.

    pair_void!(
        old_reset_lights,
        new_reset_lights,
        ssx3_ee::s13::f_003ad1a8__generated,
        a_world_reset_lights
    );

    #[test]
    fn world_reset_lights_boundary() {
        fakes::boundary(old_reset_lights, new_reset_lights, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_d1a8);
            let app = OBJ;
            let game = BUF;
            let ai = BUF + 0x800;
            fill(c, &mut r, ai, 0x100 / 4);
            put32(c, GAME_GP.wrapping_sub(GP_SSX_APP), app);
            put32(c, app + SSX_APP_GAME, game);
            put32(c, game + GAME_WORLD_LIGHT_MAN, BUF + 0x400);
            if seed % 4 == 0 {
                put32(c, game + GAME_AI, 0);
            } else {
                put32(c, game + GAME_AI, ai);
                let count = match seed % 4 {
                    1 => 0xffff_ffffu32,
                    2 => 0,
                    3 => 1 + (seed % 4),
                    _ => 4,
                };
                put32(c, ai + AI_RIDER_COUNT, count);
                for i in 0..4u32 {
                    put32(c, ai + AI_RIDERS + 4 * i, BUF + 0x1000 + 0x40 * i);
                }
            }
            c.g[GP][0] = GAME_GP as u64;
        });
    }

    // --- cPS2ChunkResolve_BaseDtor (0x3adc18). -------------------------------------------------
    // Branches: flags bit 0 clear (vtable only) / set (vtable + operator delete with whole self).

    pair_void!(
        old_chunk_resolve_dtor,
        new_chunk_resolve_dtor,
        ssx3_ee::s13::f_003adc18__generated,
        a_c_ps2_chunk_resolve_base_dtor
    );

    #[test]
    fn c_ps2_chunk_resolve_base_dtor_boundary() {
        fakes::boundary(
            old_chunk_resolve_dtor,
            new_chunk_resolve_dtor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_dc18);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed % 2) as u64);
            },
        );
    }

    // --- tWScriptCache field getters (0x3adce0..0x3add70). ------------------------------------
    // Leaf: type != 3 returns 0; data pointer null returns 0; data pointer present returns
    // lw(data + field) for each of the four fields.

    fn wscript_field_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x003a_dce0);
        let me = SELF;
        let data = BUF + 0x100;
        fill(c, &mut r, me, 0x20 / 4);
        fill(c, &mut r, data, 0x40 / 4);
        if seed % 3 == 0 {
            put16(c, me, 3);
        } else {
            put16(c, me, r.next_u32() as u16);
        }
        put32(
            c,
            me + WSCRIPT_ENTRY_DATA,
            if seed % 4 == 0 { 0 } else { data },
        );
        for off in [0x20u32, 0x24, 0x28, 0x2c] {
            put32(c, data + off, r.next_u32());
        }
        c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
    }

    macro_rules! field_pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident, $test:ident) => {
            pair!($old, $new, $oldf, $adm);
            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $old,
                    $new,
                    36,
                    &|c, seed| wscript_field_setup(c, seed),
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    field_pair!(
        old_process_count,
        new_process_count,
        ssx3_ee::s13::f_003adce0__generated,
        a_t_wscript_cache_get_process_count,
        t_wscript_cache_get_process_count_boundary
    );
    field_pair!(
        old_processes,
        new_processes,
        ssx3_ee::s13::f_003add10__generated,
        a_t_wscript_cache_get_processes,
        t_wscript_cache_get_processes_boundary
    );
    field_pair!(
        old_mission_count,
        new_mission_count,
        ssx3_ee::s13::f_003add40__generated,
        a_t_wscript_cache_get_mission_count,
        t_wscript_cache_get_mission_count_boundary
    );
    field_pair!(
        old_missions,
        new_missions,
        ssx3_ee::s13::f_003add70__generated,
        a_t_wscript_cache_get_missions,
        t_wscript_cache_get_missions_boundary
    );

    // --- AV_Player_ctor_2 (0x3ade08). ----------------------------------------------------------
    // Straight line: mStreamer.m_Streamer cleared, all arguments forwarded to
    // RCMP_AV_PLAYER_Init (a2 = 0, a3 = incoming a2, t0 = incoming a3, t1 = 0, t2 = incoming t0,
    // t3 = incoming t1, ninth arg incoming t2 on the stack at sp+0); whole self returned.

    pair!(
        old_player_ctor,
        new_player_ctor,
        ssx3_ee::s13::f_003ade08__generated,
        a_av_player_ctor_2
    );

    #[test]
    fn av_player_ctor_2_boundary() {
        fakes::boundary(old_player_ctor, new_player_ctor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_de08);
            fill(c, &mut r, SELF, 0x80 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
        });
    }

    // --- AV_Player_DecodeFrame (0x3ae6c8). -----------------------------------------------------
    // Straight line: f0/f12 stored at +0x48, fptoui call, DecodeFrame(decoder, converted) stored
    // at +0x74, GetFrameNumber(decoder) stored at +0x44, returns +0x74.

    pair!(
        old_player_decode,
        new_player_decode,
        ssx3_ee::s13::f_003ae6c8__generated,
        a_av_player_decode_frame
    );

    #[test]
    fn av_player_decode_frame_boundary() {
        fakes::boundary(old_player_decode, new_player_decode, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_e6c8);
            fill(c, &mut r, SELF, 0x80 / 4);
            put32(c, SELF + AV_PLAYER_DECODER, OBJ);
            put64(c, CFG + CFG_FIX_RET, full64(&mut r));
            put64(c, CFG + CFG_DECODE_RET, full64(&mut r));
            put64(c, CFG + CFG_FRAME_NUM_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.f[12] = r.edge_f32();
            c.f[13] = r.next_u32();
        });
    }

    // --- AV_Player_GetCurrentSubtitle (0x3ae718). ----------------------------------------------
    // Branches: no subtitle array (0); array with current frame != 0 (direct FindSubtitle by
    // +0x44); array with current frame == 0 (fptoui of +0x48 in f12, reload list, FindSubtitle).

    pair!(
        old_player_subtitle,
        new_player_subtitle,
        ssx3_ee::s13::f_003ae718__generated,
        a_av_player_get_current_subtitle
    );

    #[test]
    fn av_player_get_current_subtitle_boundary() {
        fakes::boundary(old_player_subtitle, new_player_subtitle, 36, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_e718);
            fill(c, &mut r, SELF, 0x80 / 4);
            let list = BUF + 0x100;
            fill(c, &mut r, list, 0x20 / 4);
            match seed % 3 {
                0 => put32(c, SELF + AV_PLAYER_SUBTITLES, 0),
                1 => {
                    put32(c, SELF + AV_PLAYER_SUBTITLES, list);
                    put32(c, SELF + AV_PLAYER_CURR_FRAME, 0x100);
                }
                _ => {
                    put32(c, SELF + AV_PLAYER_SUBTITLES, list);
                    put32(c, SELF + AV_PLAYER_CURR_FRAME, 0);
                }
            }
            put32(c, SELF + AV_PLAYER_CURRENT_FRAME_NUMBER, r.next_u32());
            put32(c, SELF + AV_PLAYER_GOAL_FRAME, r.next_u32());
            put64(c, CFG + CFG_FIX_RET, full64(&mut r));
            put64(c, CFG + CFG_FIND_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- AV_Player_SetVolume (0x3ae978). -------------------------------------------------------
    // Branches: no audio object (0, no call); audio object (whole volume forwarded).

    pair!(
        old_player_volume,
        new_player_volume,
        ssx3_ee::s13::f_003ae978__generated,
        a_av_player_set_volume
    );

    #[test]
    fn av_player_set_volume_boundary() {
        fakes::boundary(old_player_volume, new_player_volume, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_e978);
            fill(c, &mut r, SELF, 0x20 / 4);
            put32(
                c,
                SELF + AV_PLAYER_AUDIO,
                if seed % 3 == 0 { 0 } else { OBJ },
            );
            put64(c, CFG + CFG_SET_VOLUME_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- AV_Player_ReleaseChunk (0x3aece0). ----------------------------------------------------
    // Branches: chunk != 0 (StreamFile_ReleaseChunk then free function pointer from the global,
    // whole chunk forwarded); chunk == 0 (reads *chunk before the null check, returns the first
    // call's result).

    pair!(
        old_player_release_chunk,
        new_player_release_chunk,
        ssx3_ee::s13::f_003aece0__generated,
        a_av_player_release_chunk
    );

    #[test]
    fn av_player_release_chunk_boundary() {
        fakes::boundary(
            old_player_release_chunk,
            new_player_release_chunk,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_ece0);
                fill(c, &mut r, SELF, 0x40 / 4);
                fill(c, &mut r, BUF, 0x20 / 4);
                put32(c, SELF + AV_PLAYER_VIDEO_STREAM, OBJ);
                put32(c, BUF, r.next_u32());
                put32(c, RCMP_FREE_FUNC_PTR, fakes::FAKE);
                put64(c, CFG + CFG_RELEASE_RET, full64(&mut r));
                let chunk = if seed % 3 == 0 {
                    0
                } else {
                    high_bits(&mut r, seed) | BUF as u64
                };
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
                c.g[A1][0] = chunk;
            },
        );
    }

    // --- AV_Player_ReleaseChunkCallback (0x3aed20). --------------------------------------------
    // Straight line: load player through the context word, forward chunk and context to
    // AV_Player_ReleaseChunk.

    pair_void!(
        old_player_release_cb,
        new_player_release_cb,
        ssx3_ee::s13::f_003aed20__generated,
        a_av_player_release_chunk_callback
    );

    #[test]
    fn av_player_release_chunk_callback_boundary() {
        fakes::boundary(
            old_player_release_cb,
            new_player_release_cb,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_ed20);
                fill(c, &mut r, SELF, 0x20 / 4);
                put32(c, SELF, OBJ);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | BUF as u64;
            },
        );
    }

    // --- AV_Audio_Init (0x3aed40). -------------------------------------------------------------
    // Branches: sound system not initialized (assertion helper called, `self` answered, nothing
    // stored) and initialized (fields cleared and set from the call results, the allocator
    // called through `D_00509430` with its flags, the stream opened with a typed-filled options
    // buffer, the request queued, 1.0 stored at `+0`); whole 64-bit lanes of `self`, `file` and
    // the request. The play-options fill is `init_play_params` on the typed side (the old side's
    // `SND_InitPlayParams` record is dropped; the buffer is in the excluded stack window), and
    // `SND_IsInitialized` is answered from the fixture on both sides.

    pair!(
        old_audio_init,
        new_audio_init,
        ssx3_ee::s13::f_003aed40__generated,
        a_av_audio_init
    );

    /// Normalise the calls whose stale argument lanes the typed side does not reproduce
    /// (`r[0]` is the target, `r[1..]` the lanes `a0..a3, t0, t1`).
    fn audio_init_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let keep = |n: usize| {
            let mut m = *r;
            for lane in m.iter_mut().skip(n) {
                *lane = 0;
            }
            m
        };
        match r[0] as u32 {
            0x003b_a020 => fakes::Map::Drop(0),
            0x003b_5440 => fakes::Map::AsWith(keep(1), c.bus.read32(CFG + CFG_MISC) as u64),
            0x003b_7ac8 => fakes::Map::As(keep(3)),
            0x003b_7de8 => fakes::Map::As(keep(4)),
            t if (fakes::FAKE..fakes::FAKE + 0x100).contains(&t) => fakes::Map::As(keep(6)),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn av_audio_init_boundary() {
        fakes::boundary_mapped(
            old_audio_init,
            new_audio_init,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_ed40);
                fill(c, &mut r, SELF, 0x20 / 4);
                put32(c, CFG + CFG_MISC, (seed % 4 != 0) as u32);
                put32(c, RCMP_ALLOC_FUNC_PTR, fakes::FAKE);
                put32(c, RCMP_ALLOC_FLAGS, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            audio_init_map,
            &[],
        );
    }

    // --- AV_Audio_dtor (0x3aee30). -------------------------------------------------------------
    // Branches: mpBuffer == 0 (skip close/free); mpBuffer != 0 (SNDSTRM_Close, free through
    // global, clear +4); flags bit 0 clear / set (free self).

    pair_void!(
        old_audio_dtor,
        new_audio_dtor,
        ssx3_ee::s13::f_003aee30__generated,
        a_av_audio_dtor
    );

    #[test]
    fn av_audio_dtor_boundary() {
        fakes::boundary(old_audio_dtor, new_audio_dtor, 36, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_ee30);
            fill(c, &mut r, SELF, 0x20 / 4);
            put32(
                c,
                SELF + AV_AUDIO_BUFFER,
                if seed % 3 == 0 { 0 } else { BUF + 0x100 },
            );
            put32(c, SELF + AV_AUDIO_STREAM, OBJ);
            put32(c, RCMP_FREE_FUNC_PTR, fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed / 3) % 2) as u64;
        });
    }

    // --- AV_Audio_Start (0x3aeef8). ------------------------------------------------------------
    // Branches: mRequest == -1 (0, no calls); otherwise lock, reload mRequest (the lock fake may
    // replace it), SetPrebuffer(request, 0), unlock, return the prebuffer result.

    pair!(
        old_audio_start,
        new_audio_start,
        ssx3_ee::s13::f_003aeef8__generated,
        a_av_audio_start
    );

    #[test]
    fn av_audio_start_boundary() {
        fakes::boundary(old_audio_start, new_audio_start, 36, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_eef8);
            fill(c, &mut r, SELF, 0x20 / 4);
            put32(
                c,
                SELF + AV_AUDIO_REQUEST,
                if seed % 4 == 0 {
                    0xffff_ffff
                } else {
                    BUF + 0x100
                },
            );
            put64(c, CFG + CFG_PREBUF_RET, full64(&mut r));
            put32(c, CFG + CFG_LOCK_FIELD, AV_AUDIO_REQUEST);
            if seed % 3 == 0 {
                put32(c, CFG + CFG_LOCK_NEW, BUF + 0x200);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- AV_Audio_SetVolume (0x3aef48). --------------------------------------------------------
    // Branches: mStream == -1 (0, no calls); otherwise lock, reload mStream (the lock fake may
    // replace it), SetVolume(stream, whole volume), unlock, return the result.

    pair!(
        old_audio_volume,
        new_audio_volume,
        ssx3_ee::s13::f_003aef48__generated,
        a_av_audio_set_volume
    );

    #[test]
    fn av_audio_set_volume_boundary() {
        fakes::boundary(old_audio_volume, new_audio_volume, 36, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_ef48);
            fill(c, &mut r, SELF, 0x20 / 4);
            put32(
                c,
                SELF + AV_AUDIO_STREAM,
                if seed % 4 == 0 { 0xffff_ffff } else { OBJ },
            );
            put64(c, CFG + CFG_SUB_VOLUME_RET, full64(&mut r));
            put32(c, CFG + CFG_LOCK_FIELD, AV_AUDIO_STREAM);
            if seed % 3 == 0 {
                put32(c, CFG + CFG_LOCK_NEW, OBJ + 0x40);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- AV_FreeSubtitles (0x3af020). ----------------------------------------------------------
    // Branches: base == 0 (skip free and base clear); base != 0 with count 0 (aligned, no
    // backward loop) and count 1..3 (backward -0x34 loop), free base-0x10 and clear base;
    // clear count always; flags bit 0 clear / set (free array through global).

    pair_void!(
        old_free_subtitles,
        new_free_subtitles,
        ssx3_ee::s13::f_003af020__generated,
        a_av_free_subtitles
    );

    #[test]
    fn av_free_subtitles_boundary() {
        fakes::boundary(old_free_subtitles, new_free_subtitles, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x003af020);
            let list = SELF;
            let mem = BUF;
            fill(c, &mut r, list, 0x20 / 4);
            fill(c, &mut r, mem, 0x200 / 4);
            put32(c, RCMP_FREE_FUNC_PTR, fakes::FAKE);
            if seed % 4 != 0 {
                let count = (seed / 4) % 4;
                put32(c, mem, count);
                put32(c, list + SUBTITLE_ARRAY_BASE, mem + 0x10);
            } else {
                put32(c, list + SUBTITLE_ARRAY_BASE, 0);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed / 16) % 2) as u64;
        });
    }

    // --- AV_FindSubtitleByFrame (0x3af258). ----------------------------------------------------
    // Leaf: count == 0 returns 0; positive counts run the binary search over sorted frames and
    // return the clamped record; a negative count takes the count < 1 early exit.

    pair!(
        old_find_subtitle,
        new_find_subtitle,
        ssx3_ee::s13::f_003af258__generated,
        a_av_find_subtitle_by_frame
    );

    #[test]
    fn av_find_subtitle_by_frame_boundary() {
        fakes::boundary_mapped(
            old_find_subtitle,
            new_find_subtitle,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_f258);
                let list = SELF;
                let records = BUF;
                fill(c, &mut r, list, 0x10 / 4);
                fill(c, &mut r, records, 0x400 / 4);
                match seed % 8 {
                    0 => {
                        put32(c, list + SUBTITLE_ARRAY_BASE, records);
                        put32(c, list + SUBTITLE_ARRAY_COUNT, 0);
                    }
                    1 => {
                        put32(c, list + SUBTITLE_ARRAY_BASE, records);
                        put32(c, list + SUBTITLE_ARRAY_COUNT, 0xffff_ffff);
                    }
                    m => {
                        let n = m + 1;
                        put32(c, list + SUBTITLE_ARRAY_BASE, records);
                        put32(c, list + SUBTITLE_ARRAY_COUNT, n);
                        for i in 0..n {
                            put32(c, records + i * SUBTITLE_RECORD + SUB_FRAME_NUMBER, i * 10);
                        }
                    }
                }
                let key = match seed % 5 {
                    0 => 0u64,
                    1 => 5,
                    2 => 10,
                    3 => 0xffff_ffff,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
                c.g[A1][0] = key;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_SkipWhitespace (0x3af300). ---------------------------------------------------------
    // Leaf: count 0; first char not whitespace; whitespace run shorter/longer than the count;
    // NUL inside the span; pp/plen alias (pp's store changes the count reloaded afterwards).

    pair_void!(
        old_skip_whitespace,
        new_skip_whitespace,
        ssx3_ee::s13::f_003af300__generated,
        a_av_skip_whitespace
    );

    #[test]
    fn av_skip_whitespace_boundary() {
        fakes::boundary_mapped(
            old_skip_whitespace,
            new_skip_whitespace,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_f300);
                for ch in [0x20u32, 0x09, 0x0a, 0x0d, 0x0b, 0x0c] {
                    c.bus.write8(CTYPE_BASE + ch, 8);
                }
                let text = BUF;
                fill(c, &mut r, text, 0x40 / 4);
                let ws = (seed % 6) as usize;
                let chars = [b' ', b'\t', b'\n', b'\r', 0x0b, 0x0c];
                for i in 0..12u32 {
                    let ch = if (i as usize) < ws {
                        chars[(seed as usize + i as usize) % chars.len()]
                    } else if (i as usize) == ws {
                        0
                    } else {
                        b'a' + (i as u8 % 26)
                    };
                    c.bus.write8(text + i, ch);
                }
                let count = match seed % 5 {
                    0 => 0u32,
                    1 => ws as u32,
                    2 => (ws as u32).saturating_add(1),
                    _ => r.next_u32() % 8,
                };
                let pp = SELF;
                let plen = SELF + 4;
                put32(c, pp, text);
                put32(c, plen, count);
                if seed % 9 == 0 {
                    // Alias: both output words are the same word, holding the string pointer.
                    put32(c, pp, text);
                    c.g[A0][0] = pp as u64;
                    c.g[A1][0] = pp as u64;
                } else {
                    c.g[A0][0] = high_bits(&mut r, seed) | pp as u64;
                    c.g[A1][0] = high_bits(&mut r, seed / 2) | plen as u64;
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AV_StrICmp (0x3af378). ----------------------------------------------------------------
    // Leaf: empty lhs/rhs, exact equal, case-insensitive equal, first/middle mismatch, one
    // string shorter, digits; ctype uppercase bit drives lowering.

    pair!(
        old_str_icmp,
        new_str_icmp,
        ssx3_ee::s13::f_003af378__generated,
        a_av_str_icmp
    );

    #[test]
    fn av_str_icmp_boundary() {
        fakes::boundary_mapped(
            old_str_icmp,
            new_str_icmp,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_f378);
                for ch in b'A'..=b'Z' {
                    c.bus.write8(CTYPE_BASE + ch as u32, 1);
                }
                let a = BUF;
                let b = BUF + 0x100;
                fill(c, &mut r, a, 0x40 / 4);
                fill(c, &mut r, b, 0x40 / 4);
                let n = (seed % 6) as usize;
                let pool: [u8; 8] = [b'a', b'A', b'b', b'B', b'1', b'0', b'C', b'c'];
                for i in 0..n {
                    put8(c, a + i as u32, pool[(r.next_u32() as usize) % pool.len()]);
                }
                put8(c, a + n as u32, 0);
                match seed % 5 {
                    0 => {
                        // Mirror with the opposite case where applicable.
                        for i in 0..n {
                            let ch = c.bus.read8(a + i as u32);
                            let m = if ch.is_ascii_lowercase() { ch - 32 } else { ch };
                            put8(c, b + i as u32, m);
                        }
                        put8(c, b + n as u32, 0);
                    }
                    1 if n > 0 => {
                        // Same prefix, shorter rhs.
                        let m = n.saturating_sub(1);
                        for i in 0..m {
                            let ch = c.bus.read8(a + i as u32);
                            put8(c, b + i as u32, ch);
                        }
                        put8(c, b + m as u32, 0);
                    }
                    2 if n > 0 => {
                        // Differ only in the last character.
                        for i in 0..n {
                            let ch = c.bus.read8(a + i as u32);
                            put8(c, b + i as u32, ch);
                        }
                        put8(c, b + (n - 1) as u32, b'?');
                        put8(c, b + n as u32, 0);
                    }
                    _ => {
                        for i in 0..n {
                            put8(c, b + i as u32, pool[(r.next_u32() as usize) % pool.len()]);
                        }
                        put8(c, b + n as u32, 0);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | a as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | b as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    // --- AV_SubtitleInit (0x3b0340). -----------------------------------------------------------
    // Leaf: straight-line constructor writes, whole self returned.

    pair!(
        old_subtitle_init,
        new_subtitle_init,
        ssx3_ee::s13::f_003b0340__generated,
        a_av_subtitle_init
    );

    #[test]
    fn av_subtitle_init_boundary() {
        fakes::boundary_mapped(
            old_subtitle_init,
            new_subtitle_init,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0340);
                fill(c, &mut r, SELF, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RCMP_SYSTEM_ctor (0x3b0410). ----------------------------------------------------------
    // Leaf: clear +0/+4, vtable at +0xc, whole self returned.

    pair!(
        old_system_ctor,
        new_system_ctor,
        ssx3_ee::s13::f_003b0410__generated,
        a_rcmp_system_ctor
    );

    #[test]
    fn rcmp_system_ctor_boundary() {
        fakes::boundary_mapped(
            old_system_ctor,
            new_system_ctor,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_0410);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RCMP_DECODER_ctor (0x3b0430). ---------------------------------------------------------
    // Straight line: vtable store, InitCallbacks(&m_IData, whole key), unaligned 16-byte copy
    // of the key into m_IData (both words read before either store, so an aliasing key works),
    // m_codec and m_FirstChunk cleared, whole self returned. Key offsets cover all alignments.

    pair!(
        old_decoder_ctor,
        new_decoder_ctor,
        ssx3_ee::s13::f_003b0430__generated,
        a_rcmp_decoder_ctor
    );

    #[test]
    fn rcmp_decoder_ctor_boundary() {
        fakes::boundary(old_decoder_ctor, new_decoder_ctor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x003b_0430);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BUF, 0x80 / 4);
            let offset = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 7,
                _ => r.next_u32() % 8,
            };
            let key = BUF + 0x20 + offset;
            if seed % 11 == 0 {
                // Key aliases the destination m_IData.
                c.g[A1][0] = high_bits(&mut r, seed / 2) | (SELF + RCMP_DECODER_IDATA) as u64;
            } else {
                c.g[A1][0] = high_bits(&mut r, seed / 2) | key as u64;
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }
}
