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
//! Held out of `TYPED` under Rule 4 (the old register-level body stays in `ssx3-game`):
//!
//! - `cPS2ChunkResolve_Resolve` (0x003aae68): its `0xc0`-byte frame holds the spatial box at
//!   `frame+0..frame+0x1f` (filled by typed code and passed as `a1` to legacy
//!   `SpatialKey_FromAABB`, 0x00328f28) and the 16-byte key at `frame+0x20..frame+0x2f` written
//!   by `SpatialKey_FromAABB`, read back at `+0x24`/`+0x28`/`+0x2c` to pick one of the eight
//!   hashes and passed as `a3` to legacy `SpatialHash_Insert` (0x00328c20) for every
//!   message-1/3/5/6/7 insertion and every patch of message 8. Frontier: `frame+0..frame+0x2f`.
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

// Script cache constructor fields.
const SCRIPT_CACHE_WORLD: u32 = 0x00;
const SCRIPT_CACHE_ENTRIES: u32 = 0x04;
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
    wr32(c, this_lo.wrapping_add(SCRIPT_CACHE_WORLD), world as u32);
    wr32(c, this_lo.wrapping_add(SCRIPT_CACHE_ENTRIES), 0);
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
];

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
}
