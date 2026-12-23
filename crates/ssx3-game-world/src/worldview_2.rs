//! `worldview_2` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-worldview-2`): the chunk resolver's table relocator, instance resolver,
//! instance-DMA relocator, script-cache constructor and the point-to-box distance query.
//!
//! Resolver, chunk, instance list, spatial table, script cache and box inputs stay in guest RAM
//! at the original layouts, reached through the named offsets below. Calls into code that is
//! still register-level go through `call_full` by address with whole 64-bit argument lanes
//! (same-unit callees included, so the call logs match the generated twins').
//!
//! Floats: `cWorldCache_PointBoxDistance` uses [`FpuF32`] in the old `sub.s`/`mul.s`/`add.s`/
//! `sqrt.s` order and `c.lt.s`/`c.le.s` total order; all other values are raw 32-bit words.
//!
//! `cPS2ChunkResolve_Resolve` (0x003aae68), typed in `CANDIDATES` (installed by the orchestrator
//! after the boundary test passes): the message switch with the chunk's box as Rust values. The
//! key comes from `ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value` as an owned
//! [`Key`](ssx3_game_intersect::aifwddiff::Key) (no box or key frame); the key is lent to
//! `SpatialHash_Insert` (still register-level, takes the key by pointer) in a one-call scratch
//! buffer (`with_stack`). The resolver virtuals, the world view's stream handler and the other
//! per-message callees stay calls by address / vtable slot, with the argument lanes the old body
//! left live (`a2` = resource id, `a3` = data on the first call of an arm).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, FPU/COND leftovers, and event back-edge
//! timing (native code charges no cycles; the 60 Hz boundary fixtures never make an event due).
//! Kernel services: none.

use crate::abi::{arg, arg64, ret, set_fret, set_ret};
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::GameModule;
use ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CHUNK_RESOLVE_RELOCATE_DMA: u32 = 0x003a_c358;
const CPS2_CHUNK_RESOLVE_PATCH_INSTANCE_DMA: u32 = 0x003a_c508;
const CPS2_CHUNK_RESOLVE_RELOCATE_MESH_DMA: u32 = 0x003a_bf20;
const CW_SCRIPT_CACHE_ALLOC: u32 = 0x003a_c800;

// --- Guest layouts and offsets. ----------------------------------------------------------------

// Resolver lookup chain (`self -> +0 -> +0`), section table at `+8`, section array at `+4`/`+0x14`.
const SELF_FIRST: u32 = 0x00;
const RESOLVER_VTABLE: u32 = 0x08;
const RESOLVER_SECTIONS: u32 = 0x08;
const RESOLVER_KIND_PTR: u32 = 0x04;
const SECTION_ENTRIES_04: u32 = 0x04;
const SECTION_ENTRIES_14: u32 = 0x14;
const SECTION_RESOLVED_FC: u32 = 0x0c;
const KIND_WORD: u32 = 0x04;
const KIND_MARK: u32 = 0x02;
const KIND_HIGH_MASK: u32 = 0xffff_0000;

// Chunk offsets relocated by the resolver.
const CHUNK_OFF8: u32 = 0x08;
const CHUNK_OFFC: u32 = 0x0c;
const CHUNK_RESOLVED_ID: u32 = 0x80;
const CHUNK_INSTANCE_LIST: u32 = 0x80;
const CHUNK_INSTANCE_DMA: u32 = 0x98;

// Instance list and its entries (`0x10` bytes: object pointer at `+4`).
const LIST_COUNT: u32 = 0x04;
const LIST_ENTRIES: u32 = 0x08;
const ENTRY_STRIDE: u32 = 0x10;
const ENTRY_OBJ: u32 = 0x04;
const OBJ_INSTANCE_COUNT: u32 = 0x1c;

const SCRIPT_CACHE_INITIAL_COUNT: u64 = 1;

// Resolve-node clear / value fields written by the instance resolver.
const NODE_RESOLVED_ID: u32 = 0x80;
const NODE_RESOLVED_8C: u32 = 0x8c;
const NODE_RESOLVED_94: u32 = 0x94;
const NODE_RESOLVED_F8: u32 = 0x88;
const NODE_RESOLVED_KIND: u32 = 0x08;

// Point-box query result and helper offsets.
const NEG_ONE_BITS: u32 = 0xbf80_0000;
const VEC_Y: u32 = 0x04;
const VEC_Z: u32 = 0x08;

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
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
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

// --- cPS2ChunkResolve_v05 (0x003abe40). --------------------------------------------------------

/// The two-level resolver lookup: `rid & 0xff` indexes the section table at `*(*self)+8`; the
/// section's `+4` array at `rid >> 8` holds a word whose high 24 bits are the resolved offset
/// (`(word >> 8) << 2`), or 0 on a miss.
fn lookup_v05(c: &mut Cpu, this: u32, rid: u32) -> u32 {
    let p1 = rd32(c, this.wrapping_add(SELF_FIRST));
    let p2 = rd32(c, p1);
    let sections = rd32(c, p2.wrapping_add(RESOLVER_SECTIONS));
    let section = rd32(c, sections.wrapping_add((rid & 0xff).wrapping_shl(2)));
    if section == 0 {
        return 0;
    }
    let entries = rd32(c, section.wrapping_add(SECTION_ENTRIES_04));
    let word = rd32(c, entries.wrapping_add((rid >> 8).wrapping_shl(2)));
    let inner = word >> 8;
    if inner == 0 {
        0
    } else {
        inner.wrapping_shl(2)
    }
}

/// `int cPS2ChunkResolve_v05(self, void* chunk)` (0x3abe40): relocate the chunk's two offsets
/// (at `+8`/`+0xc`), relocate every word of the count table at `*(chunk+0xc)` through the
/// resolver's two-level lookup, call the resolver v-table slot at `+0x30/+0x34` and finish the
/// mesh DMA relocation (0x3abf20). Returns 1.
pub fn cps2chunkresolve_v05(c: &mut Cpu, this: u64, chunk: u64) -> R<u32> {
    let this_lo = this as u32;
    let chunk_lo = chunk as u32;
    let f8 = rd32(c, chunk_lo.wrapping_add(CHUNK_OFF8));
    let fc = rd32(c, chunk_lo.wrapping_add(CHUNK_OFFC));
    let abs8 = sx(f8.wrapping_add(chunk_lo));
    let table = sx(fc.wrapping_add(chunk_lo));
    wr32(c, chunk_lo.wrapping_add(CHUNK_OFF8), abs8 as u32);
    wr32(c, chunk_lo.wrapping_add(CHUNK_OFFC), table as u32);
    let table_lo = table as u32;
    let count = c.lw(table_lo) as i64;
    if count > 0 {
        let mut idx: u32 = 0;
        let mut entry = table_lo.wrapping_add(4);
        loop {
            let rid = rd32(c, entry);
            let resolved = lookup_v05(c, this_lo, rid);
            wr32(c, entry, resolved);
            idx = idx.wrapping_add(1);
            let now = c.lw(table_lo) as i64;
            let more = (sx(idx) as i64) < now;
            entry = entry.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003a_be80);
            }
        }
    }
    let vt = rd32(c, this_lo.wrapping_add(RESOLVER_VTABLE));
    let slot = VSlot::read(c, vt as u64, 0x30);
    let a0 = slot.this(this);
    let _ = call_full(c, slot.func as u32, [a0, chunk, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(
        c,
        CPS2_CHUNK_RESOLVE_RELOCATE_MESH_DMA,
        [this, chunk, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(1)
}

// --- cPS2ChunkResolve_v13 (0x003ac2a8). --------------------------------------------------------

/// `int cPS2ChunkResolve_v13(self, void* node)` (0x3ac2a8): resolve `node+0x80` through the
/// section table at `*(*self)+8` and each section's `+0x14` array, store the resolved pointer
/// at `node+0x80`, seed `node+0x94` from `resolved+0xc`, clear `node+0x8c`, store `*(self+4)`
/// at `node+0x88`, mark `node+8` from `(*(*(self+4)+4) & 0xffff0000)` folded with itself, and
/// call `cPS2ChunkResolve_RelocateInstanceDma` (0x3ac358). Returns 1.
pub fn cps2_chunk_resolve_v13(c: &mut Cpu, this: u64, node: u64) -> R<u32> {
    let this_lo = this as u32;
    let node_lo = node as u32;
    let p1 = rd32(c, this_lo.wrapping_add(SELF_FIRST));
    let rid = rd32(c, node_lo.wrapping_add(CHUNK_RESOLVED_ID));
    let p2 = rd32(c, p1);
    let sections = rd32(c, p2.wrapping_add(RESOLVER_SECTIONS));
    let section = rd32(c, sections.wrapping_add((rid & 0xff).wrapping_shl(2)));
    let resolved = if section != 0 {
        let entries = rd32(c, section.wrapping_add(SECTION_ENTRIES_14));
        let word = rd32(c, entries.wrapping_add((rid >> 8).wrapping_shl(2)));
        let inner = word >> 8;
        if inner != 0 {
            inner.wrapping_shl(2)
        } else {
            0
        }
    } else {
        0
    };
    wr32(c, node_lo.wrapping_add(NODE_RESOLVED_ID), resolved);
    let value = rd32(c, resolved.wrapping_add(SECTION_RESOLVED_FC));
    wr32(c, node_lo.wrapping_add(NODE_RESOLVED_8C), 0);
    wr32(c, node_lo.wrapping_add(NODE_RESOLVED_94), value);
    let self_f4 = rd32(c, this_lo.wrapping_add(RESOLVER_KIND_PTR));
    wr32(c, node_lo.wrapping_add(NODE_RESOLVED_F8), self_f4);
    let kind_ptr = rd32(c, this_lo.wrapping_add(RESOLVER_KIND_PTR));
    let word = rd32(c, kind_ptr.wrapping_add(KIND_WORD));
    let masked = word & KIND_HIGH_MASK;
    let folded = ((masked as i32) >> 16) as u32;
    let kind = masked | folded | KIND_MARK;
    wr32(c, node_lo.wrapping_add(NODE_RESOLVED_KIND), kind);
    let _ = call_full(
        c,
        CHUNK_RESOLVE_RELOCATE_DMA,
        [this, node, 0xffff_ffff_ffff_0000, node, 0, 0, 0, 0],
    )?;
    Ok(1)
}

// --- cPS2ChunkResolve_RelocateInstanceDma (0x003ac358). ----------------------------------------

/// `int cPS2ChunkResolve_RelocateInstanceDma(self, void* chunk)` (0x3ac358): add `chunk` to
/// `chunk+0x98` to get the running DMA pointer, then for each entry of the list at
/// `chunk+0x80` (`+4` count, `+8` entries of `0x10` bytes, object pointer at `+4`) call
/// `cPS2ChunkResolve_PatchInstanceDmaChain(self, chunk, list, cur)` once per instance
/// (`obj+0x1c` count), threading the returned whole pointer as `cur`. Returns 1.
pub fn cps2chunkresolve_relocate_instance_dma(c: &mut Cpu, this: u64, chunk: u64) -> R<u32> {
    let chunk_lo = chunk as u32;
    let relocated = sx(rd32(c, chunk_lo.wrapping_add(CHUNK_INSTANCE_DMA)).wrapping_add(chunk_lo));
    wr32(
        c,
        chunk_lo.wrapping_add(CHUNK_INSTANCE_DMA),
        relocated as u32,
    );
    let list = c.lw(chunk_lo.wrapping_add(CHUNK_INSTANCE_LIST));
    let list_lo = list as u32;
    let count = c.lw(list_lo.wrapping_add(LIST_COUNT)) as i64;
    let entries = c.lw(list_lo.wrapping_add(LIST_ENTRIES)) as u32;
    let mut cur = relocated;
    if count > 0 {
        let mut idx: u32 = 0;
        let mut entry = entries;
        loop {
            let obj = rd32(c, entry.wrapping_add(ENTRY_OBJ));
            let next_idx = idx.wrapping_add(1);
            let next_entry = entry.wrapping_add(ENTRY_STRIDE);
            if obj != 0 {
                let instances = c.lw(obj.wrapping_add(OBJ_INSTANCE_COUNT)) as i64;
                if instances > 0 {
                    let mut j: u32 = 0;
                    loop {
                        j = j.wrapping_add(1);
                        cur = call_full(
                            c,
                            CPS2_CHUNK_RESOLVE_PATCH_INSTANCE_DMA,
                            [this, chunk, list, cur, 0, 0, 0, 0],
                        )?;
                        let now = c.lw(obj.wrapping_add(OBJ_INSTANCE_COUNT)) as i64;
                        let more = ((j as i32) as i64) < now;
                        if !more {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x003a_c3d0);
                        }
                    }
                }
            }
            idx = next_idx;
            let more_outer = ((idx as i32) as i64) < count;
            entry = next_entry;
            if !more_outer {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003a_c3b0);
            }
        }
    }
    Ok(1)
}

// --- cWScriptCache_ctor (0x003ac7c8). ----------------------------------------------------------

/// `cWScriptCache* cWScriptCache_ctor(cWScriptCache* self, cWorld* world)` (0x3ac7c8): store
/// the world at `self+0`, clear `self+4` and allocate the initial single script entry through
/// `cWScriptCache_Alloc(self, 1)`; returns the whole incoming `self`.
pub fn cw_script_cache_ctor(c: &mut Cpu, this: u64, world: u64) -> R<u64> {
    let this_lo = this as u32;
    let cache = crate::wscriptcache::cache(c, this_lo);
    cache.world = world as u32;
    cache.entries = 0;
    let _ = call_full(
        c,
        CW_SCRIPT_CACHE_ALLOC,
        [this, SCRIPT_CACHE_INITIAL_COUNT, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this)
}

// --- cWorldCache_PointBoxDistance (0x003a9e50). -----------------------------------------------

/// One outside axis: `pos - max`, or `min - pos` when that difference is negative; squared
/// when combining multiple outside axes.
fn point_box_axis_term(
    c: &mut Cpu,
    pos: FpuF32,
    min_at: u32,
    max_at: u32,
    squared: bool,
) -> FpuF32 {
    let max = rdf(c, max_at);
    let mut d = pos - max;
    if d.lt(FpuF32::ZERO) {
        let min = rdf(c, min_at);
        d = min - pos;
    }
    if squared {
        d = d * d;
    }
    d
}

/// `float cWorldCache_PointBoxDistance(void* self, const Vec3* pos, const Vec3* bmin,
/// const Vec3* bmax)` (0x3a9e50): distance from `pos` to the axis-aligned box, -1.0 when the
/// point lies inside on every axis (inclusive). One outside axis returns its plain distance;
/// two or three return the square root of the sum of squared axis distances.
pub fn world_cache_point_box_distance(c: &mut Cpu, pos: u32, bmin: u32, bmax: u32) -> FpuF32 {
    let px = rdf(c, pos);
    let min_x = rdf(c, bmin);
    let mut in_x = min_x.le(px);
    if in_x {
        let max_x = rdf(c, bmax);
        in_x = px.le(max_x);
    }
    let min_y = rdf(c, bmin.wrapping_add(VEC_Y));
    let py = rdf(c, pos.wrapping_add(VEC_Y));
    let mut in_y = min_y.le(py);
    if in_y {
        let max_y = rdf(c, bmax.wrapping_add(VEC_Y));
        in_y = py.le(max_y);
    }
    let min_z = rdf(c, bmin.wrapping_add(VEC_Z));
    let pz = rdf(c, pos.wrapping_add(VEC_Z));
    let mut in_z = min_z.le(pz);
    if in_z {
        let max_z = rdf(c, bmax.wrapping_add(VEC_Z));
        in_z = pz.le(max_z);
    }
    if in_x && in_y && in_z {
        return FpuF32(NEG_ONE_BITS);
    }
    let out_x = !in_x;
    let out_y = !in_y;
    let out_z = !in_z;
    let squared = (out_x as u32 + out_y as u32 + out_z as u32) > 1;
    let mut sum = FpuF32::ZERO;
    if out_x {
        let px = rdf(c, pos);
        sum = sum + point_box_axis_term(c, px, bmin, bmax, squared);
    }
    if out_y {
        sum = sum
            + point_box_axis_term(
                c,
                py,
                bmin.wrapping_add(VEC_Y),
                bmax.wrapping_add(VEC_Y),
                squared,
            );
    }
    if out_z {
        sum = sum
            + point_box_axis_term(
                c,
                pz,
                bmin.wrapping_add(VEC_Z),
                bmax.wrapping_add(VEC_Z),
                squared,
            );
    }
    if squared {
        sum = sum.sqrt();
    }
    sum
}

// --- cPS2ChunkResolve_Resolve (0x003aae68). ----------------------------------------------------

const SPATIAL_HASH_INSERT: u32 = 0x0032_8c20;
const AUDIO_GAME_MODULE: u32 = 0x0028_b1c8;
const WORLD_SOUND_ON_SECTION_LOADED: u32 = 0x002b_6b08;
const CAMERA_TRIGGER_RELOAD_IF_GLOBAL: u32 = 0x0016_cec8;
const WORLD_PAINTER_SET_FILE_DATA: u32 = 0x002b_b348;
const SCRIPT_CACHE_SET_DATA: u32 = 0x003a_ca10;
const APP_GET_GAME_MODULE: u32 = 0x003a_d188;
const GAME_MODULE_CREATE_SECTION_SCRIPT_TABLE: u32 = 0x0023_0430;
const SCRIPT_ENGINE_SET_LOCATOR_TABLE: u32 = 0x0027_8a10;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_LOAD_MEMORY_BANK: u32 = 0x0028_6ca8;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_MISSION_STUB: u32 = 0x0015_47d8;
const RACE_PROGRESS_SET_PATH_DATA: u32 = 0x0021_05d0;
const OCCLUSION_MAN_ADD_OCCLUDER: u32 = 0x0024_2540;
const GAME_MODULE_GET_OCCLUSION_MAN: u32 = 0x003a_d198;
const AI_SET_TRACK_PATHS_BUFFER: u32 = 0x0012_a340;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const AVALANCHE_SET_HISTORY_DATA: u32 = 0x002d_9fb8;

/// Messages 0..22 are handled; anything else (compared as the whole unsigned register) only
/// returns the data.
const RESOLVE_MESSAGES: u64 = 0x17;
/// Names handed to the world view's stream handler (messages 9 and 10).
const STREAM_TEX_NAME: u32 = 0x0049_4f88;
const STREAM_LPG_NAME: u32 = 0x0049_4f98;

// Resolver fields and vtable slots (`{ i16 delta; i16; u32 fn }`).
const RESOLVER_HASHES: u32 = 0x0c;
const RESOLVER_BASE_INDEX: u32 = 0x10;
const VT_REGISTER_B: u32 = 0x28;
const VT_REGISTER_A: u32 = 0x48;
const VT_INSTANCE: u32 = 0x68;
const VT_REGISTER_C: u32 = 0x70;
const VT_OCCLUDER: u32 = 0x88;
const VT_PATCH_LIST: u32 = 0x90;
const VT_GENERIC: u32 = 0x98;
const VT_VOLUME: u32 = 0xa0;
const VT_VISIBLE: u32 = 0xa8;

// Chunk fields: the spatial kind, a patch list (count, first, next link, kind and box per
// patch), the model counter and the boxes (min xyz then max xyz) per chunk type.
const CHUNK_KIND: u32 = 0x08;
const CHUNK_PATCH_COUNT: u32 = 0x20;
const CHUNK_PATCH_FIRST: u32 = 0x24;
const PATCH_NEXT: u32 = 0x64;
const PATCH_BOX: u32 = 0x6c;
const MODEL_COUNTER: u32 = 0x1a2;
const MODEL_BOX: u32 = 0x158;
const INSTANCE_BOX: u32 = 0x60;
const VISIBLE_BOX: u32 = 0x44;
const VOLUME_BOX: u32 = 0x28;
const OCCLUDER_BOX: u32 = 0x68;

// `gp`-relative globals.
const GP_WORLD_VIEW: u32 = 0x2a90;
const GP_SCRIPT_RESOURCES: u32 = 0x16c8;
const GP_LOCATOR_OWNER_NEG: u32 = 0x84c;
const GP_WORLD_NEG: u32 = 0x848;
const VIEW_VTABLE: u32 = 0x10d8;
const VIEW_STREAM_SLOT: u32 = 0x170;

/// Run `f` with a scratch frame of `bytes` below `sp` (the buffer a typed body fills and lends
/// to one register-level call); restored only on normal return, as an epilogue does.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = sx((old as u32).wrapping_sub(bytes));
    c.g[SP][0] = base;
    let r = f(c, base as u32);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// The resolver virtual at vtable offset `slot`: `(resolver + delta, data, rid, data)`; the old
/// body leaves the incoming `a2`/`a3` live there.
fn resolver_virtual(c: &mut Cpu, this: u64, data: u64, rid: u64, slot: u32) -> R<u64> {
    let vt = rd32(c, (this as u32).wrapping_add(RESOLVER_VTABLE));
    let slot = VSlot::read(c, vt as u64, slot);
    call_full(
        c,
        slot.func as u32,
        [slot.this(this), data, rid, data, 0, 0, 0, 0],
    )
}

/// Key the box `words` (min xyz, max xyz), pick the hash root by the key's signs and insert
/// `item` as `kind` (`SpatialHash_Insert(root, kind, item, key)`, the key lent in a scratch).
fn insert_box(c: &mut Cpu, hashes: u32, item: u64, words: [u32; 6], kind: u64) -> R<()> {
    let key = spatial_key_from_aabb_value(
        c,
        [words[0], words[1], words[2]],
        [words[3], words[4], words[5]],
    )?;
    let [sx_, sy_, sz_] = key.signs();
    let root = hashes
        .wrapping_add(sx_.wrapping_mul(0x50))
        .wrapping_add(sy_.wrapping_mul(0x28))
        .wrapping_add(sz_.wrapping_mul(0x14));
    with_stack(c, 0x10, |c, buf| {
        wr32(c, buf, key.level as u32);
        wr32(c, buf.wrapping_add(4), key.x as u32);
        wr32(c, buf.wrapping_add(8), key.y as u32);
        wr32(c, buf.wrapping_add(12), key.z as u32);
        call_full(
            c,
            SPATIAL_HASH_INSERT,
            [sx(root), kind, item, sx(buf), 0, 0, 0, 0],
        )
        .map(|_| ())
    })
}

/// The six box words at `at`, then the resolver's hash table, then [`insert_box`].
fn insert_chunk_box(c: &mut Cpu, this: u32, item: u64, at: u32, kind: u64) -> R<()> {
    let words: [u32; 6] = std::array::from_fn(|i| rd32(c, at.wrapping_add(4 * i as u32)));
    let hashes = rd32(c, this.wrapping_add(RESOLVER_HASHES));
    insert_box(c, hashes, item, words, kind)
}

/// `char* cPS2ChunkResolve::resolve(eBxStreamDataType type, tResourceID rid, char* data)`
/// (0x3aae68): hand a streamed chunk to whoever owns its type and return `data` (the whole
/// register, in every case).
///
/// - 1 (model): bump the model's counter (+0x1a2) by the section's base index and insert it
///   into the spatial hash (kind 1).
/// - 0, 2, 4: register through a resolver virtual (+0x48, +0x28, +0x70).
/// - 3 (instance): resolver virtual +0x68, then insert (kind 0).
/// - 5, 6, 7: resolver virtual (+0x88, +0xa8 only inserting when it returns non-zero, +0xa0),
///   set the chunk's kind to 7, 6, 8 and insert it (kind 2).
/// - 8: resolver virtual +0x90, then mark every patch in the chunk's list kind 1 and insert
///   it (kind 2); the count is re-read after every insert.
/// - 9, 10: the world view's stream handler with "strm_tex"/"strm_lpg" and the texture index
///   (`rid >> 8`, plus the base index for 10).
/// - 11-22: occluders, the generic resolver virtual, world sounds, track paths (freeing the
///   data when rejected), painter files, script tables, camera triggers, locators, mission
///   data, sound banks, race paths and avalanche history.
///
/// The box is read from the chunk after the message's virtual (which may write it) and the
/// kind word is stored before it, as the old body does.
pub fn cps2_chunk_resolve_resolve(c: &mut Cpu, this: u64, ty: u64, rid: u64, data: u64) -> R<u64> {
    if ty >= RESOLVE_MESSAGES {
        return Ok(data);
    }
    let this_lo = this as u32;
    let data_lo = data as u32;
    let gp = c.g[GP][0] as u32;
    match ty {
        0 => {
            resolver_virtual(c, this, data, rid, VT_REGISTER_A)?;
        }
        2 => {
            resolver_virtual(c, this, data, rid, VT_REGISTER_B)?;
        }
        4 => {
            resolver_virtual(c, this, data, rid, VT_REGISTER_C)?;
        }
        1 => {
            let base = c.lhu(this_lo.wrapping_add(RESOLVER_BASE_INDEX));
            let counter = data_lo.wrapping_add(MODEL_COUNTER);
            let value = c.lhu(counter);
            c.sh(counter, value.wrapping_add(base));
            insert_chunk_box(c, this_lo, data, data_lo.wrapping_add(MODEL_BOX), 1)?;
        }
        3 => {
            resolver_virtual(c, this, data, rid, VT_INSTANCE)?;
            insert_chunk_box(c, this_lo, data, data_lo.wrapping_add(INSTANCE_BOX), 0)?;
        }
        5 => {
            resolver_virtual(c, this, data, rid, VT_OCCLUDER)?;
            c.sw(data_lo.wrapping_add(CHUNK_KIND), 7);
            insert_chunk_box(c, this_lo, data, data_lo.wrapping_add(OCCLUDER_BOX), 2)?;
        }
        6 => {
            let accepted = resolver_virtual(c, this, data, rid, VT_VISIBLE)? != 0;
            if accepted {
                c.sw(data_lo.wrapping_add(CHUNK_KIND), 6);
                insert_chunk_box(c, this_lo, data, data_lo.wrapping_add(VISIBLE_BOX), 2)?;
            }
        }
        7 => {
            resolver_virtual(c, this, data, rid, VT_VOLUME)?;
            c.sw(data_lo.wrapping_add(CHUNK_KIND), 8);
            insert_chunk_box(c, this_lo, data, data_lo.wrapping_add(VOLUME_BOX), 2)?;
        }
        8 => {
            resolver_virtual(c, this, data, rid, VT_PATCH_LIST)?;
            let count = c.lw(data_lo.wrapping_add(CHUNK_PATCH_COUNT)) as i64;
            let mut patch = c.lw(data_lo.wrapping_add(CHUNK_PATCH_FIRST));
            if count > 0 {
                let mut done: i64 = 0;
                loop {
                    let at = patch as u32;
                    c.sw(at.wrapping_add(CHUNK_KIND), 1);
                    insert_chunk_box(c, this_lo, patch, at.wrapping_add(PATCH_BOX), 2)?;
                    done += 1;
                    let count = c.lw(data_lo.wrapping_add(CHUNK_PATCH_COUNT)) as i64;
                    patch = c.lw(at.wrapping_add(PATCH_NEXT));
                    if done >= count {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x003a_b158);
                    }
                }
            }
        }
        9 | 10 => {
            let view = c.lw(gp.wrapping_add(GP_WORLD_VIEW));
            let view_lo = view as u32;
            let (name, index) = if ty == 10 {
                let base = c.lw(this_lo.wrapping_add(RESOLVER_BASE_INDEX));
                let texture = sx((rid as u32) >> 8);
                (
                    STREAM_LPG_NAME,
                    sx((texture as u32).wrapping_add(base as u32)),
                )
            } else {
                (STREAM_TEX_NAME, sx((rid as u32) >> 8))
            };
            let vt = c.lw(view_lo.wrapping_add(VIEW_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(VIEW_STREAM_SLOT));
            let func = c.lw(vt.wrapping_add(VIEW_STREAM_SLOT + 4)) as u32;
            let this_view = sx(view_lo.wrapping_add(delta as u32));
            call_full(c, func, [this_view, data, sx(name), 0, 0, index, view, 0])?;
        }
        11 => {
            let man = call_full(c, GAME_MODULE_GET_OCCLUSION_MAN, [0; 8])?;
            call_full(c, OCCLUSION_MAN_ADD_OCCLUDER, [man, data, 0, 0, 0, 0, 0, 0])?;
        }
        12 => {
            let vt = rd32(c, this_lo.wrapping_add(RESOLVER_VTABLE));
            let slot = VSlot::read(c, vt as u64, VT_GENERIC);
            call_full(
                c,
                slot.func as u32,
                [slot.this(this), rid, data, data, 0, 0, 0, 0],
            )?;
        }
        13 => {
            let module = call_full(c, AUDIO_GAME_MODULE, [0; 8])?;
            let sound = sx(c.read_object::<GameModule, _>(module as u32, |g| g.world_sound));
            call_full(
                c,
                WORLD_SOUND_ON_SECTION_LOADED,
                [sound, data, rid, 0, 0, 0, 0, 0],
            )?;
        }
        14 => {
            let world = c.lw(gp.wrapping_sub(GP_WORLD_NEG)) as u32;
            let app_game = c.lw(world.wrapping_add(0x84)) as u32;
            let paths = sx(c.read_object::<GameModule, _>(app_game, |g| g.ai));
            let kept = call_full(
                c,
                AI_SET_TRACK_PATHS_BUFFER,
                [paths, rid & 0xff, sx((rid as u32) >> 8), data, 0, 0, 0, 0],
            )? != 0;
            if !kept && data != 0 {
                call_full(c, EA_MEM_FREE, [data, 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
        15 => {
            let resources = c.lw(gp.wrapping_add(GP_SCRIPT_RESOURCES)) as u32;
            if resources != 0 {
                let painter = c.lw(resources.wrapping_add(8));
                call_full(
                    c,
                    WORLD_PAINTER_SET_FILE_DATA,
                    [painter, rid & 0xff, data, data, 0, 0, 0, 0],
                )?;
            }
        }
        16 => {
            let resources = c.lw(gp.wrapping_add(GP_SCRIPT_RESOURCES)) as u32;
            let section = rid & 0xff;
            if resources != 0 {
                let cache = c.lw(resources.wrapping_add(4));
                call_full(
                    c,
                    SCRIPT_CACHE_SET_DATA,
                    [cache, section, data, data, 0, 0, 0, 0],
                )?;
                let module = call_full(c, APP_GET_GAME_MODULE, [0; 8])?;
                call_full(
                    c,
                    GAME_MODULE_CREATE_SECTION_SCRIPT_TABLE,
                    [module, section, 0, 0, 0, 0, 0, 0],
                )?;
            }
        }
        17 => {
            call_full(
                c,
                CAMERA_TRIGGER_RELOAD_IF_GLOBAL,
                [rid, data, rid, data, 0, 0, 0, 0],
            )?;
        }
        18 => {
            let owner = c.lw(gp.wrapping_sub(GP_LOCATOR_OWNER_NEG));
            call_full(
                c,
                SCRIPT_ENGINE_SET_LOCATOR_TABLE,
                [owner, rid & 0xff, data, data, 0, 0, 0, 0],
            )?;
        }
        19 => {
            let be = call_full(c, BE_GET_BE, [0; 8])?;
            let iface = call_full(c, BE_GET_INTERFACE, [be, 0xa, 0, 0, 0, 0, 0, 0])?;
            let first = c.lw(data_lo);
            call_full(
                c,
                BE_MISSION_STUB,
                [
                    iface,
                    rid & 0xff,
                    sx(data_lo.wrapping_add(4)),
                    first,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
        }
        20 => {
            let audio = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
            call_full(c, AUDIO_LOAD_MEMORY_BANK, [audio, rid, data, 0, 0, 0, 0, 0])?;
        }
        21 => {
            call_full(
                c,
                RACE_PROGRESS_SET_PATH_DATA,
                [data, ty, rid, data, 0, 0, 0, 0],
            )?;
        }
        _ => {
            // 22: the avalanche history.
            call_full(
                c,
                AVALANCHE_SET_HISTORY_DATA,
                [data, ty, rid, data, 0, 0, 0, 0],
            )?;
        }
    }
    Ok(data)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_cps2chunkresolve_v05(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2chunkresolve_v05(c, arg64(c, 0), arg64(c, 1));
    done_word(c, ra, r);
}

fn a_cps2_chunk_resolve_v13(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2_chunk_resolve_v13(c, arg64(c, 0), arg64(c, 1));
    done_word(c, ra, r);
}

fn a_cps2chunkresolve_relocate_instance_dma(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2chunkresolve_relocate_instance_dma(c, arg64(c, 0), arg64(c, 1));
    done_word(c, ra, r);
}

fn a_cw_script_cache_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cw_script_cache_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_cps2_chunk_resolve_resolve(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2_chunk_resolve_resolve(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_world_cache_point_box_distance(c: &mut Cpu) {
    let v = world_cache_point_box_distance(c, arg(c, 1), arg(c, 2), arg(c, 3));
    set_fret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_be40, a_cps2chunkresolve_v05, "cPS2ChunkResolve_v05"),
    (
        0x003a_c2a8,
        a_cps2_chunk_resolve_v13,
        "cPS2ChunkResolve_v13",
    ),
    (
        0x003a_c358,
        a_cps2chunkresolve_relocate_instance_dma,
        "cPS2ChunkResolve_RelocateInstanceDma",
    ),
    (0x003a_c7c8, a_cw_script_cache_ctor, "cWScriptCache_ctor"),
    (
        0x003a_9e50,
        a_world_cache_point_box_distance,
        "cWorldCache_PointBoxDistance",
    ),
    (
        0x003a_ae68,
        a_cps2_chunk_resolve_resolve,
        "cPS2ChunkResolve_Resolve",
    ),
];

/// Typed, boundary-tested, not installed yet: the orchestrator moves it to `TYPED`.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `worldview_2`).
    const GATE: u32 = DATA + 0x4320;
    const MAGIC: u32 = 0x5e30_0007;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    // Shared fixture objects.
    const SELF: u32 = F + 0x1000;
    const P1: u32 = F + 0x1400;
    const P2: u32 = F + 0x1800;
    const SECTIONS: u32 = F + 0x1c00;
    const SECTION: u32 = F + 0x2000;
    const INNER: u32 = F + 0x2400;
    const VT: u32 = F + 0x2800;
    const CHUNK: u32 = F + 0x3000;
    const LIST: u32 = F + 0x3400;
    const ENTRIES: u32 = F + 0x3800;
    const OBJS: u32 = F + 0x4000;
    const THIS: u32 = F + 0x5000;
    const KIND_PTR: u32 = F + 0x5400;
    const TABLE: u32 = F + 0x7000;
    const POINT: u32 = F + 0x8000;
    const BMIN: u32 = F + 0x8010;
    const BMAX: u32 = F + 0x8020;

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

    fn fake_relocate_mesh(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_relocate_mesh),
                ssx3_ee::s13::f_003abf20__generated,
            );
        }
        c.g[V0][0] = 1;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_relocate_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_relocate_instance),
                ssx3_ee::s13::f_003ac358__generated,
            );
        }
        c.g[V0][0] = 1;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_wscript_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_wscript_alloc),
                ssx3_ee::s13::f_003ac800__generated,
            );
        }
        c.g[V0][0] = 0x1234_5678;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_patch_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_patch_instance),
                ssx3_ee::s13::f_003ac508__generated,
            );
        }
        let cur = c.g[A3][0];
        c.g[V0][0] = cur.wrapping_add(0x20);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ABF20),
                fake_relocate_mesh,
                prev_cell(fake_relocate_mesh),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AC358),
                fake_relocate_instance,
                prev_cell(fake_relocate_instance),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AC800),
                fake_wscript_alloc,
                prev_cell(fake_wscript_alloc),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AC508),
                fake_patch_instance,
                prev_cell(fake_patch_instance),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..32u32 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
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

    macro_rules! pair_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    // --- 1. cPS2ChunkResolve_v05. ---------------------------------------------------------------

    pair_u64!(
        old_v05,
        new_v05,
        ssx3_ee::s13::f_003abe40__generated,
        a_cps2chunkresolve_v05
    );

    #[test]
    fn cps2chunkresolve_v05_boundary() {
        // Branches: count 0/-1/-2 (skip table loop) and 1..3 (loop); each table word takes the
        // outer-miss, inner-miss, inner-hit small and inner-hit larger lookup paths; the
        // resolver v-table delta and the following mesh relocation call.
        fakes::boundary(old_v05, new_v05, 112, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_be40);
            put32(c, SELF, P1);
            put32(c, P1, P2);
            put32(c, P2 + 8, SECTIONS);
            put32(c, SECTIONS, 0);
            put32(c, SECTIONS + 4, SECTION);
            put32(c, SECTIONS + 8, SECTION);
            put32(c, SECTION + 4, INNER);
            put32(c, INNER, 0);
            put32(c, INNER + 4, 0x0000_0100);
            put32(c, INNER + 8, 0x0001_0000);
            let delta = match (seed / 7) % 4 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                _ => (r.next_u32() as i16) & !3,
            };
            put16(c, VT + 0x30, delta as u16);
            put32(c, VT + 0x34, FAKE);
            put32(c, SELF + 8, VT);
            put32(c, CHUNK + CHUNK_OFF8, TABLE.wrapping_sub(CHUNK));
            put32(c, CHUNK + CHUNK_OFFC, TABLE.wrapping_sub(CHUNK));
            let count = match seed % 7 {
                0 => 0i32,
                1 => -1,
                2 => -2,
                3 => 1,
                4 => 2,
                5 => 3,
                _ => 2,
            };
            put32(c, TABLE, count as u32);
            let kinds = [0u32, 1, 0x101, 0x202];
            for i in 0..3u32 {
                let k = (((seed / 7) + i) % 4) as usize;
                put32(c, TABLE + 4 + 4 * i, kinds[k]);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | CHUNK as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 2. cPS2ChunkResolve_v13. ---------------------------------------------------------------

    pair_u64!(
        old_v13,
        new_v13,
        ssx3_ee::s13::f_003ac2a8__generated,
        a_cps2_chunk_resolve_v13
    );

    #[test]
    fn cps2_chunk_resolve_v13_boundary() {
        // Branches: outer section miss, inner table miss and inner hit; kind word with and
        // without the high bit (folded mask), zero and random; the relocate-instance-DMA call
        // forwards whole self/node lanes and the kind mask in a2/a3.
        fakes::boundary(old_v13, new_v13, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_c2a8);
            put32(c, SELF, P1);
            put32(c, P1, P2);
            put32(c, P2 + 8, SECTIONS);
            put32(c, SECTIONS, 0);
            put32(c, SECTIONS + 4, SECTION);
            put32(c, SECTIONS + 8, SECTION);
            put32(c, SECTION + 0x14, INNER);
            put32(c, INNER, 0);
            put32(c, INNER + 4, 0x0000_0100);
            put32(c, INNER + 8, 0x0001_0000);
            put32(c, SELF + 4, KIND_PTR);
            let kind_word = match seed % 5 {
                0 => 0x0000_0000,
                1 => 0x1234_0000,
                2 => 0xffff_0000,
                3 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, KIND_PTR + 4, kind_word);
            let rid = match seed % 5 {
                0 => 0x0000_0000,
                1 => 0x0000_0001,
                2 => 0x0000_0101,
                3 => 0x0000_0202,
                _ => r.next_u32(),
            };
            put32(c, CHUNK + CHUNK_RESOLVED_ID, rid);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | CHUNK as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 3. cPS2ChunkResolve_RelocateInstanceDma. ----------------------------------------------

    pair_u64!(
        old_relocate_instance,
        new_relocate_instance,
        ssx3_ee::s13::f_003ac358__generated,
        a_cps2chunkresolve_relocate_instance_dma
    );

    #[test]
    fn cps2chunkresolve_relocate_instance_dma_boundary() {
        // Branches: list count 0 and negative (skip), 1..3; entries with null object, object
        // with count 0/negative (skip inner) and count 1..2 (inner loop, threading cur through
        // a3); whole incoming self/chunk lanes are forwarded on every call.
        fakes::boundary(
            old_relocate_instance,
            new_relocate_instance,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_c358);
                put32(c, CHUNK + CHUNK_INSTANCE_LIST, LIST);
                put32(c, CHUNK + CHUNK_INSTANCE_DMA, 0x100);
                let n = [0i32, -1, 1, 2, 3][(seed % 5) as usize];
                put32(c, LIST + LIST_COUNT, n as u32);
                put32(c, LIST + LIST_ENTRIES, ENTRIES);
                for i in 0..3u32 {
                    let entry = ENTRIES + ENTRY_STRIDE * i;
                    let present = (((seed / 5) >> i) & 1) == 0;
                    let obj = OBJS + 0x40 * i;
                    put32(c, entry + ENTRY_OBJ, if present { obj } else { 0 });
                    let cnt = match ((seed / 40) + i) % 4 {
                        0 => 0i32,
                        1 => -1,
                        2 => 1,
                        _ => 2,
                    };
                    put32(c, obj + OBJ_INSTANCE_COUNT, cnt as u32);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | CHUNK as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 4. cWScriptCache_ctor. -----------------------------------------------------------------

    pair_u64!(
        old_wscript_cache_ctor,
        new_wscript_cache_ctor,
        ssx3_ee::s13::f_003ac7c8__generated,
        a_cw_script_cache_ctor
    );

    #[test]
    fn cw_script_cache_ctor_boundary() {
        // Straight line: world stored low at self+0, self+4 cleared, alloc called with whole
        // self and count 1, whole incoming self returned.
        fakes::boundary(
            old_wscript_cache_ctor,
            new_wscript_cache_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_c7c8);
                put64(c, THIS, full64(&mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 5. cWorldCache_PointBoxDistance. -------------------------------------------------------

    pair_f0!(
        old_point_box,
        new_point_box,
        ssx3_ee::s13::f_003a9e50__generated,
        a_world_cache_point_box_distance
    );

    #[test]
    fn world_cache_point_box_distance_boundary() {
        // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: every
        // combo of inside/outside on x/y/z (inside inclusive at min/max), each axis below min
        // (min-pos branch) and above max (pos-max branch), one-axis plain distance, two/three
        // axis squared sum and sqrt; high pointer lanes ignored.
        fakes::boundary_mapped(
            old_point_box,
            new_point_box,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_9e50);
                let pick = |rel: u32, min: f32, max: f32, mid: f32, lo: f32, hi: f32| -> f32 {
                    match rel {
                        0 => lo,
                        1 => mid,
                        2 => hi,
                        3 => min,
                        _ => max,
                    }
                };
                let rx = (seed % 5) as u32;
                let ry = ((seed / 5) % 5) as u32;
                let rz = ((seed / 25) % 5) as u32;
                let x = pick(rx, -2.0, 3.0, 0.5, -7.0, 8.0);
                let y = pick(ry, -4.0, 1.5, -1.0, -9.0, 6.0);
                let z = pick(rz, -0.5, 5.0, 2.0, -3.5, 10.0);
                put32(c, POINT, x.to_bits());
                put32(c, POINT + 4, y.to_bits());
                put32(c, POINT + 8, z.to_bits());
                put32(c, BMIN, (-2.0f32).to_bits());
                put32(c, BMIN + 4, (-4.0f32).to_bits());
                put32(c, BMIN + 8, (-0.5f32).to_bits());
                put32(c, BMAX, 3.0f32.to_bits());
                put32(c, BMAX + 4, 1.5f32.to_bits());
                put32(c, BMAX + 8, 5.0f32.to_bits());
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | POINT as u64;
                c.g[A2][0] = high_bits(&mut r, seed + 2) | BMIN as u64;
                c.g[A3][0] = high_bits(&mut r, seed + 3) | BMAX as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 6. cPS2ChunkResolve_Resolve. ----------------------------------------------------------

    use crate::difftest::GAME_GP;

    /// A second gate for this group's fakes (`DATA + 0x4340..`): the flag word that makes the
    /// two "answer 0" fakes answer 0, the callee counter and the insert log length.
    const GATE2: u32 = DATA + 0x4340;
    const MAGIC2: u32 = 0x5e43_0007;
    const ZERO_FLAG: u32 = GATE2 + 4;
    const COUNTER: u32 = GATE2 + 8;
    const LOG_LEN: u32 = GATE2 + 12;

    // Fixture range for this group: F + 0x1_0000 ..
    const R: u32 = F + 0x1_0000;
    const RS_THIS: u32 = R;
    const RS_VT: u32 = R + 0x400;
    const RS_HASH: u32 = R + 0x800;
    const RS_DATA: u32 = R + 0x1000;
    const RS_NODES: u32 = R + 0x2000;
    const RS_VIEW: u32 = R + 0x3000;
    const RS_VIEW_VT: u32 = R + 0x3400;
    const RS_SCRIPT: u32 = R + 0x3800;
    const RS_WORLD: u32 = R + 0x3a00;
    const RS_WORLD2: u32 = R + 0x3a80;
    const RS_LOG: u32 = R + 0x4000;

    /// A gated callee fake: counts the call, answers a number made of the count (or 0 when the
    /// fake may answer 0 and the flag is set) and returns. The trace of the generated entry
    /// records the call and its arguments.
    macro_rules! resolve_fake {
        ($name:ident, $m:ident, $gen:ident, $zero:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE2) != MAGIC2 {
                    return fall_back(c, prev_cell($name), ssx3_ee::$m::$gen);
                }
                let n = c.bus.read32(COUNTER) + 1;
                c.bus.write32(COUNTER, n);
                let zero = $zero && c.bus.read32(ZERO_FLAG) != 0;
                c.g[V0][0] = if zero {
                    0
                } else {
                    0x0080_0000 + 0x40 * n as u64
                };
                c.g[ssx3_ee_rt::cpu::reg::V1][0] = 0x1234_0000 + n as u64;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    resolve_fake!(rs_audio_gm, s07, f_0028b1c8__generated, false);
    resolve_fake!(rs_sound_loaded, s08, f_002b6b08__generated, false);
    resolve_fake!(rs_camera_reload, s02, f_0016cec8__generated, false);
    resolve_fake!(rs_painter_set, s08, f_002bb348__generated, false);
    resolve_fake!(rs_cache_set, s13, f_003aca10__generated, false);
    resolve_fake!(rs_app_gm, s13, f_003ad188__generated, false);
    resolve_fake!(rs_script_table, s06, f_00230430__generated, false);
    resolve_fake!(rs_locators, s07, f_00278a10__generated, false);
    resolve_fake!(rs_audio_instance, s07, f_0028b180__generated, false);
    resolve_fake!(rs_load_bank, s07, f_00286ca8__generated, false);
    resolve_fake!(rs_get_be, s01, f_0014dc80__generated, false);
    resolve_fake!(rs_be_interface, s01, f_0014dd58__generated, false);
    resolve_fake!(rs_mission_stub, s01, f_001547d8__generated, false);
    resolve_fake!(rs_race_path, s05, f_002105d0__generated, false);
    resolve_fake!(rs_add_occluder, s06, f_00242540__generated, false);
    // Also the target of the visible-message virtual: 0 rejects the chunk.
    resolve_fake!(rs_occlusion_man, s13, f_003ad198__generated, true);
    resolve_fake!(rs_track_paths, s00, f_0012a340__generated, true);
    resolve_fake!(rs_mem_free, s10, f_00317e98__generated, false);
    resolve_fake!(rs_avalanche, s09, f_002d9fb8__generated, false);

    /// `SpatialHash_Insert`: logs the root, kind, item and the key words the lent buffer holds.
    fn rs_insert(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c, prev_cell(rs_insert), ssx3_ee::s10::f_00328c20__generated);
        }
        let n = c.bus.read32(LOG_LEN);
        c.bus.write32(LOG_LEN, n + 1);
        let at = RS_LOG + 0x30 * n;
        let (a0, a1, a2) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
        c.bus.write64(at, a0);
        c.bus.write64(at + 8, a1);
        c.bus.write64(at + 16, a2);
        let key = c.g[A3][0] as u32;
        for i in 0..4 {
            let v = c.bus.read32(key.wrapping_add(4 * i));
            c.bus.write32(at + 0x18 + 4 * i, v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SpatialKey_FromAABB` on the old side: the real body, folded (its call and its box/key
    /// frame work are not compared; the typed side computes the key in Rust).
    fn rs_key(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c, prev_cell(rs_key), ssx3_ee::s10::f_00328f28__generated);
        }
        fakes::fold(c, ssx3_ee::s10::f_00328f28__generated);
    }

    macro_rules! hook_slots {
        ($(($fake:ident, $m:ident, $slot:ident)),+ $(,)?) => {
            $(hook(std::ptr::addr_of_mut!(ssx3_ee::$m::$slot), $fake, prev_cell($fake));)+
        };
    }

    fn arm_resolve(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook_slots!(
                (rs_audio_gm, s07, OVERRIDE_0028B1C8),
                (rs_sound_loaded, s08, OVERRIDE_002B6B08),
                (rs_camera_reload, s02, OVERRIDE_0016CEC8),
                (rs_painter_set, s08, OVERRIDE_002BB348),
                (rs_cache_set, s13, OVERRIDE_003ACA10),
                (rs_app_gm, s13, OVERRIDE_003AD188),
                (rs_script_table, s06, OVERRIDE_00230430),
                (rs_locators, s07, OVERRIDE_00278A10),
                (rs_audio_instance, s07, OVERRIDE_0028B180),
                (rs_load_bank, s07, OVERRIDE_00286CA8),
                (rs_get_be, s01, OVERRIDE_0014DC80),
                (rs_be_interface, s01, OVERRIDE_0014DD58),
                (rs_mission_stub, s01, OVERRIDE_001547D8),
                (rs_race_path, s05, OVERRIDE_002105D0),
                (rs_add_occluder, s06, OVERRIDE_00242540),
                (rs_occlusion_man, s13, OVERRIDE_003AD198),
                (rs_track_paths, s00, OVERRIDE_0012A340),
                (rs_mem_free, s10, OVERRIDE_00317E98),
                (rs_avalanche, s09, OVERRIDE_002D9FB8),
                (rs_insert, s10, OVERRIDE_00328C20),
                (rs_key, s10, OVERRIDE_00328F28),
            );
        });
        c.bus.write32(GATE2, MAGIC2);
        c.bus.write32(ZERO_FLAG, 0);
        c.bus.write32(COUNTER, 0);
        c.bus.write32(LOG_LEN, 0);
    }

    /// A box around a centre: min xyz then max xyz at `at`. The centre's signs follow `signs`
    /// (bit i set: negative), so every one of the eight hash roots is picked.
    fn put_resolve_box(c: &mut Cpu, r: &mut Rng, at: u32, signs: u32) {
        for i in 0..3u32 {
            let mag = 50.0 + (r.next_u32() % 3000) as f32;
            let centre = if signs >> i & 1 != 0 { -mag } else { mag };
            let half = 1.0 + (r.next_u32() % 300) as f32;
            c.bus.write32(at + 4 * i, (centre - half).to_bits());
            c.bus.write32(at + 12 + 4 * i, (centre + half).to_bits());
        }
    }

    pair_u64!(
        old_resolve,
        new_resolve,
        ssx3_ee::s13::f_003aae68__generated,
        a_cps2_chunk_resolve_resolve
    );

    #[test]
    fn cps2_chunk_resolve_resolve_boundary() {
        // Branches: every message 0..22 (26 seeds per round: 23 handled + three out of range:
        // 23, 0x40 and a high word on 3); with 6 rounds that vary the base index (its high
        // half is dropped by `lhu`), the counter, the virtual's delta, the signs of the box (all
        // eight hash roots), the patch count (0, -1, 1, 2, 3: loop entry, exit by the re-read
        // count), a rejected visible chunk (virtual answers 0), absent script resources (15, 16),
        // a rejected track-path buffer (freed; also with no data), a data/rid with high words.
        fakes::boundary(old_resolve, new_resolve, 156, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_ae68);
            arm_resolve(c);
            // The message switch's jump table is `.rodata`, zero in the test machine: without
            // it the old body "calls" pc 0.
            for (i, t) in [
                0x3ab080u32,
                0x3aaec0,
                0x3ab06c,
                0x3aafc8,
                0x3ab2bc,
                0x3ab200,
                0x3ab094,
                0x3ab0dc,
                0x3ab120,
                0x3aaf5c,
                0x3aaf88,
                0x3ab404,
                0x3ab2dc,
                0x3ab300,
                0x3ab420,
                0x3ab334,
                0x3ab354,
                0x3ab320,
                0x3ab38c,
                0x3ab3c4,
                0x3ab3a4,
                0x3ab3f4,
                0x3ab45c,
            ]
            .into_iter()
            .enumerate()
            {
                put32(c, 0x0049_4fb0 + 4 * i as u32, t);
            }
            let msg = seed % 26;
            let round = seed / 26;
            let ty: u64 = match msg {
                0..=22 => msg as u64,
                23 => 23,
                24 => 0x40,
                _ => (1 << 32) | 3,
            };
            // The two global floats of the key.
            let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(round % 4) as usize];
            let margin = [0.2f32, 0.05, 0.5][(round % 3) as usize];
            put32(c, GAME_GP.wrapping_sub(0x2df8), factor.to_bits());
            put32(c, GAME_GP.wrapping_sub(0x2df4), margin.to_bits());
            // The resolver.
            put32(c, RS_THIS + 8, RS_VT);
            put32(c, RS_THIS + 0xc, RS_HASH);
            put32(
                c,
                RS_THIS + 0x10,
                [3u32, 0x0001_0007, 0xffff][(round % 3) as usize],
            );
            let reject = msg == 6 && round % 2 == 1;
            for (i, off) in [0x28u32, 0x48, 0x68, 0x70, 0x88, 0x90, 0x98, 0xa0, 0xa8]
                .into_iter()
                .enumerate()
            {
                let delta = match (round + i as u32) % 4 {
                    0 => 0i16,
                    1 => 8,
                    2 => -16,
                    _ => (r.next_u32() as i16) & !3,
                };
                put16(c, RS_VT + off, delta as u16);
                let func = if reject && off == 0xa8 {
                    0x003a_d198
                } else {
                    FAKE + 0x10 * i as u32
                };
                put32(c, RS_VT + off + 4, func);
            }
            if reject || (msg == 14 && round % 2 == 1) {
                put32(c, ZERO_FLAG, 1);
            }
            // The chunk.
            put32(c, RS_DATA, r.next_u32());
            put32(c, RS_DATA + 4, r.next_u32());
            put16(c, RS_DATA + 0x1a2, r.next_u32() as u16);
            // Only the message's own box (the instance and occluder boxes overlap).
            let own = match msg {
                1 => Some(MODEL_BOX),
                3 => Some(INSTANCE_BOX),
                5 => Some(OCCLUDER_BOX),
                6 => Some(VISIBLE_BOX),
                7 => Some(VOLUME_BOX),
                _ => None,
            };
            if let Some(off) = own {
                put_resolve_box(c, &mut r, RS_DATA + off, (round * 3 + msg) % 8);
            }
            let count = [0i32, -1, 1, 2, 3][(round % 5) as usize];
            put32(c, RS_DATA + 0x20, count as u32);
            put32(c, RS_DATA + 0x24, RS_NODES);
            for i in 0..4u32 {
                let node = RS_NODES + 0x100 * i;
                put32(c, node + 0x64, if i < 3 { node + 0x100 } else { 0 });
                put_resolve_box(c, &mut r, node + 0x6c, (round + i * 5 + 1) % 8);
            }
            // Globals: the world view and its stream slot, the script resources, the locator
            // owner and the world chain.
            let gp = GAME_GP;
            put32(c, gp + 0x2a90, RS_VIEW);
            put32(c, RS_VIEW + 0x10d8, RS_VIEW_VT);
            put16(
                c,
                RS_VIEW_VT + 0x170,
                [0u16, 8, 0xfff0][(round % 3) as usize],
            );
            put32(c, RS_VIEW_VT + 0x174, FAKE + 0x100);
            put32(c, gp + 0x16c8, if round % 2 == 1 { 0 } else { RS_SCRIPT });
            put32(c, RS_SCRIPT + 4, r.next_u32());
            put32(c, RS_SCRIPT + 8, r.next_u32());
            put32(c, gp.wrapping_sub(0x84c), r.next_u32());
            put32(c, gp.wrapping_sub(0x848), RS_WORLD);
            put32(c, RS_WORLD + 0x84, RS_WORLD2);
            put32(c, RS_WORLD2 + 0xc, r.next_u32());
            let this = high_bits(&mut r, seed) | RS_THIS as u64;
            let data_lo = if msg == 14 && round % 4 == 3 {
                0
            } else {
                RS_DATA
            };
            let data = if data_lo == 0 {
                0
            } else {
                high_bits(&mut r, seed + 1) | data_lo as u64
            };
            c.g[A0][0] = this;
            c.g[A1][0] = ty;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = data;
        });
    }
}
