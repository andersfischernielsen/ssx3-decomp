//! `worldview` (world state), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-worldview-1`): the world-cache streamer section/hull/tree queries, the
//! `cPS2ChunkResolve` hash lookups and relocators, the halo/light resolve helpers and the
//! resolver lifetime functions.
//!
//! Streamer, view record, section tree node, chunk descriptor, resolver and resolve-node layouts
//! stay in guest RAM at the game's offsets and are reached through the named offsets below.
//! Calls into code that is still register-level stay `call_full_ret` calls by address with whole
//! 64-bit argument lanes, so the call logs match the generated twins' (same-unit recursive calls
//! included). Virtual calls read the signed delta and function word from the v-table at
//! `self + 8` at the original point. Floats use [`FpuF32`] in the old `add.s`/`sub.s`/`div.s`/
//! `mul.s` and `c.lt.s`/`c.le.s` total order, and [`VuF32`] for the VU0 four-lane dot product.
//! The `.sdata` floats read at `gp - 0x23bc`, `gp - 0x23c0` and `gp - 0x23b8` are read from guest
//! memory where the old bodies read them.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them (the A3 lane of the resolver virtual calls,
//! the A1 lane of `World_ChunkResolveHook` beyond the object pointer it happens to carry), the
//! `v0` leftovers on the void tree walker's skip paths, and the FPU/VU0 register leftovers.
//! Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32, lanes};
use crate::worldview_2::world_cache_point_box_distance_at;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::section_cache::{
    FILE_SECTION_SIZE, MAX_SECTIONS, SectionCache, StreamView, Streamer, section_state,
    section_state_address, streamer_mut, with_section_state,
};
use ssx3_game_base::world::{Resource, current_world, world_cache, world_resource};
use ssx3_game_base::world_tables::{read_resolver, with_resolver};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const FLAG_SECTION_OBJECTS: u32 = 0x003a_8f10;
const IS_HULL_RESIDENT_FN: u32 = 0x003a_8618;
const REQUEST_HULL_FN: u32 = 0x003a_8448;
const STREAMER_UPDATE_VIEW_NODE_FN: u32 = 0x003a_a028;
const WORLD_CHUNK_RESOLVE_HOOK: u32 = 0x003a_d230;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const CPS2_CHUNK_RESOLVE_CTOR: u32 = 0x003a_a2f0;
const CPS2_CHUNK_RESOLVE_DTOR_STUB: u32 = 0x003a_ae60;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest layouts and constants. --------------------------------------------------------------

// Streamer / section table / hull array.
const LIST_COUNT: u32 = 0x08;
const FILE_HULL_COUNT: u32 = 0x10;
const HULL_STRIDE: u32 = 0x44;

// Streamer tree nodes.
const NODE_BOX_MIN: u32 = 0x00;
const NODE_BOX_MAX: u32 = 0x10;
const NODE_LEFT_PLANE: u32 = 0x20;
const NODE_RIGHT_PLANE: u32 = 0x30;
const NODE_LEFT: u32 = 0x50;
const NODE_RIGHT: u32 = 0x54;
const NODE_HULL: u32 = 0x58;
const HULL_ID: u32 = 0x02;

// GP-relative `.sdata` floats.
const GP_INSIDE_PRIORITY: u32 = 0x23c0; // gp - 0x23c0
const GP_PRIORITY_SCALE: u32 = 0x23bc; // gp - 0x23bc
const GP_CLAMP_5000: u32 = 0x23b8; // gp - 0x23b8

// Resolver / chunk descriptor layouts.
const RESOLVER_VTABLE: u32 = 0x08;
/// The bytes of a `cPS2ChunkResolve`.
const RESOLVER_BYTES: u32 = 0x14;
const CHUNK_DESC_COUNT: u32 = 0x04;
const CHUNK_DESC_ENTRIES: u32 = 0x08;
const ENTRY_STRIDE: u32 = 0x10;
const ENTRY_F4: u32 = 0x04;
const ENTRY_F8: u32 = 0x08;
const ENTRY_FC: u32 = 0x0c;
const RELOC_CHUNK_COUNT: u32 = 0x1c;
const RELOC_CHUNK_TABLE: u32 = 0x20;
const REPLACED_FC_CONST: u32 = 0x004f_f1a0;
const ALLOC_NAME: u64 = 0x0049_4f70;
const VTABLE_CHUNK_RESOLVE: u32 = 0x0049_5090;
const VTABLE_CHUNK_RESOLVE_DELETING: u32 = 0x0049_5150;

// Resolve-node fields.
const NODE_RESOLVE_F4: u32 = 0x04;
const NODE_RESOLVE_F10: u32 = 0x10;
const NODE_RESOLVE_F14: u32 = 0x14;
const NODE_RESOLVE_F20: u32 = 0x20;
const NODE_RESOLVE_HASH: u32 = 0x64;
const NODE_RESOLVE_ID: u32 = 0x80;
const NODE_RESOLVE_CLEAR_84: u32 = 0x84;
const NODE_RESOLVE_CLEAR_8C: u32 = 0x8c;
const NODE_RESOLVE_VALUE_94: u32 = 0x94;

// Object fields (halo / light).
const OBJ_FLAGS: u32 = 0x0c;
const OBJ_STATE: u32 = 0x10;
const OBJ_VALUE: u32 = 0x1c;
const OBJ_POS: u32 = 0x1c;
const OBJ_POS_Y: u32 = 0x20;
const OBJ_POS_Z: u32 = 0x24;
const OBJ_BOX_MIN: u32 = 0x28;
const OBJ_BOX_MAX: u32 = 0x34;
const OBJ_CLEAR_40: u32 = 0x40;
const OBJ_CLEAR_44: u32 = 0x44;
const OBJ_LIGHT_FLAG: u32 = 0x100;

// Init world fields.
#[cfg(test)]
const INIT_WORLD: u32 = 0x00;
#[cfg(test)]
const RESOLVER_COUNT: u32 = 0x0c;
#[cfg(test)]
const RESOLVER_SECTION_COUNT: u32 = 0x10;
const WORLD_SECTION_COUNT: u32 = 0x2a;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Where a streamer lies in its cache: the section helpers take the cache.
const STREAMER_IN_CACHE: u32 = 0x10;

/// The state of section `index` of `streamer`. An index past the states keeps the raw read.
pub(crate) fn streamer_section_state(c: &mut Cpu, streamer: u32, index: u32) -> u32 {
    let cache = streamer.wrapping_sub(STREAMER_IN_CACHE);
    if index < MAX_SECTIONS {
        section_state(c, cache, index).state
    } else {
        let at = section_state_address(cache, index);
        c.peek_span(at, 4, |c| c.bus.read32(at))
    }
}

/// Sets the state of section `index` of `streamer`. An index past the states keeps the raw write.
pub(crate) fn set_streamer_section_state(c: &mut Cpu, streamer: u32, index: u32, state: u32) {
    let cache = streamer.wrapping_sub(STREAMER_IN_CACHE);
    if index < MAX_SECTIONS {
        with_section_state(c, cache, index, |st| st.state = state);
    } else {
        let at = section_state_address(cache, index);
        c.lend_span(at, 4, |c| c.bus.write32(at, state));
    }
}

/// Sets the priority bits of section `index` of `streamer`. An index past the states keeps the raw
/// write.
pub(crate) fn set_streamer_section_priority(c: &mut Cpu, streamer: u32, index: u32, bits: u32) {
    let cache = streamer.wrapping_sub(STREAMER_IN_CACHE);
    if index < MAX_SECTIONS {
        with_section_state(c, cache, index, |st| st.priority = f32::from_bits(bits));
    } else {
        let at = section_state_address(cache, index).wrapping_add(4);
        c.lend_span(at, 4, |c| c.bus.write32(at, bits));
    }
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`, returning to `ret_addr`.
fn call_full_ret(c: &mut Cpu, target: u32, ret_addr: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, ret_addr)?;
    Ok(c.g[V0][0])
}

/// A quadword load (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// The four-lane VU0 dot product (`vmul`, `adda.x`, `madda.x`, `madd.x` with the 1.0 in vf6.x).
fn vdot(a: [VuF32; 4], b: [VuF32; 4]) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// View `view` of the streamer as it is now.
fn view_of(c: &mut Cpu, streamer: u32, view: u32) -> StreamView {
    c.read_object::<Streamer, _>(streamer, |s| s.views[view as usize])
}

// --- World-cache streamer section queries. -----------------------------------------------------

/// `Section* cWorldCache_StreamerGetSection(Streamer* self, int index)` (0x3a9820): the
/// section's record (`0x58` bytes), 0 past the file's count (`+8`). The range test compares the
/// whole incoming index register against the sign-extended count word.
pub fn c_world_cache_streamer_get_section(c: &mut Cpu, this: u64, index: u64) -> u32 {
    let this_lo = this as u32;
    let (file, sections) = c.read_object::<Streamer, _>(this_lo, |s| (s.file, s.sections));
    if file == 0 {
        return 0;
    }
    let count = c.lw(file.wrapping_add(LIST_COUNT));
    if index < count {
        sections.wrapping_add((index as u32).wrapping_mul(FILE_SECTION_SIZE))
    } else {
        0
    }
}

/// `bool cWorldCache_StreamerIsSectionResident(Streamer* self, int index)` (0x3a9858): true when
/// the section state at `self + 0x14 + index*8` is 5 or 6.
pub fn c_world_cache_streamer_is_section_resident(c: &mut Cpu, this: u32, index: u64) -> bool {
    let file = c.read_object::<Streamer, _>(this, |s| s.file);
    if file == 0 {
        return false;
    }
    if index < c.lw(file.wrapping_add(LIST_COUNT)) {
        sx(streamer_section_state(c, this, index as u32).wrapping_sub(5)) < 2
    } else {
        false
    }
}

/// `bool cWorldCache_StreamerIsSectionUnloaded(Streamer* self, int index)` (0x3a9890): true when
/// the section state word is zero.
pub fn c_world_cache_streamer_is_section_unloaded(c: &mut Cpu, this: u32, index: u64) -> bool {
    let file = c.read_object::<Streamer, _>(this, |s| s.file);
    if file == 0 {
        return false;
    }
    if index < c.lw(file.wrapping_add(LIST_COUNT)) {
        sx(streamer_section_state(c, this, index as u32)) < 1
    } else {
        false
    }
}

/// `int cWorldCache_StreamerActivateSection(cWorldCache* cache, int i)` (0x3a99d8): move section
/// `i`'s streamer state from 5 to 6 and flag its objects through `0x3a8f10`, returning 1; state
/// 6 returns 1; out of range or any other state returns 0.
pub fn c_world_cache_streamer_activate_section(c: &mut Cpu, this: u64, index: u64) -> R<u32> {
    let this_lo = this as u32;
    let file = c.read_object::<Streamer, _>(this_lo, |s| s.file);
    if file == 0 {
        return Ok(0);
    }
    if !(index < c.lw(file.wrapping_add(LIST_COUNT))) {
        return Ok(0);
    }
    let state = sx(streamer_section_state(c, this_lo, index as u32));
    if state == 5 {
        set_streamer_section_state(c, this_lo, index as u32, 6);
        let cache = sx(c.read_object::<Streamer, _>(this_lo, |s| s.cache));
        let _ = call_full_ret(
            c,
            FLAG_SECTION_OBJECTS,
            0x003a_9a28,
            [cache, index, state, this, 0, 0, 0, 0],
        )?;
        Ok(1)
    } else if state == 6 {
        Ok(1)
    } else {
        Ok(0)
    }
}

/// `Hull* cWorldCache_StreamerGetHull(Streamer* self, int index)` (0x3a9a98): the hull array
/// base at `self+0x10` plus `index * 0x44`.
pub fn c_world_cache_streamer_get_hull(c: &mut Cpu, this: u32, index: u32) -> u32 {
    let hulls = c.read_object::<Streamer, _>(this, |s| s.hulls);
    hulls.wrapping_add(index.wrapping_mul(HULL_STRIDE))
}

/// `int cWorldCache_StreamerGetHullCount(Streamer* self)` (0x3a9ab0): the hull count at `+0x10`
/// of the section file.
pub fn c_world_cache_streamer_get_hull_count(c: &mut Cpu, this: u32) -> u32 {
    let file = c.read_object::<Streamer, _>(this, |s| s.file);
    rd32(c, file.wrapping_add(FILE_HULL_COUNT))
}

// --- World-cache view-node tree walk. ----------------------------------------------------------

/// The overlap test of the view's box against the node's box (all three axes, inclusive).
fn view_box_overlap(c: &mut Cpu, view: &StreamView, nd: u32) -> bool {
    (0..3).all(|axis| {
        let node_max = rdf(c, nd.wrapping_add(NODE_BOX_MAX + 4 * axis));
        let node_min = rdf(c, nd.wrapping_add(NODE_BOX_MIN + 4 * axis));
        let axis = axis as usize;
        FpuF32::from_f32(view.box_min[axis]).le(node_max)
            && node_min.le(FpuF32::from_f32(view.box_max[axis]))
    })
}

/// The hull request/priorities of an overlapping node; returns `Ok(false)` when the node box is
/// beyond the view's radius (neither request nor children).
fn streamer_hull_block(c: &mut Cpu, this: u64, node: u64, view: u64, loaded: u64) -> R<bool> {
    let streamer = this as u32;
    let nd = node as u32;
    let index = view as u32;
    let hull0 = c.lw(nd.wrapping_add(NODE_HULL));
    if hull0 == 0 {
        return Ok(true);
    }
    let (centre, cache, radius, clearance) = c.read_object::<Streamer, _>(streamer, |s| {
        let v = &s.views[index as usize];
        let [x, y, z, _] = v.centre;
        (
            [x, y, z].map(FpuF32::from_f32),
            s.cache,
            FpuF32::from_f32(v.radius),
            v.clearance,
        )
    });
    // `cWorldCache_PointBoxDistance(self, &view.centre, &node.min, &node.max)` as a value.
    let dist = world_cache_point_box_distance_at(c, centre, nd, nd.wrapping_add(NODE_BOX_MAX));
    let mut keep = FpuF32::from_f32(clearance);

    let priority = if dist.lt(FpuF32::ZERO) {
        let hull = c.lw(nd.wrapping_add(NODE_HULL));
        let id = c.lhu((hull as u32).wrapping_add(HULL_ID));
        let gp = c.g[GP][0] as u32;
        let inside_priority = rdf(c, gp.wrapping_sub(GP_INSIDE_PRIORITY));
        let resident = call_full_ret(
            c,
            IS_HULL_RESIDENT_FN,
            0x003a_a154,
            [sx(cache), id, 0, 0, 0, 0, 0, 0],
        )?;
        if resident == 0 {
            keep = FpuF32::ZERO;
        }
        inside_priority
    } else {
        if radius.lt(dist) {
            return Ok(false);
        }
        let ratio = dist.div(radius);
        let gp = c.g[GP][0] as u32;
        let scale = rdf(c, gp.wrapping_sub(GP_PRIORITY_SCALE));
        let nearer = dist.lt(keep);
        let inv = FpuF32::ONE - ratio;
        let prio = inv * scale;
        if nearer {
            let hull = c.lw(nd.wrapping_add(NODE_HULL));
            let id = c.lhu((hull as u32).wrapping_add(HULL_ID));
            let resident = call_full_ret(
                c,
                IS_HULL_RESIDENT_FN,
                0x003a_a1a8,
                [sx(cache), id, 0, 0, 0, 0, 0, 0],
            )?;
            if resident == 0 {
                keep = dist;
            }
        }
        prio
    };
    let s = streamer_mut(c, streamer);
    let v = &mut s.views[index as usize];
    if loaded != 0 {
        v.clearance = keep.to_f32();
    }
    if keep.lt(FpuF32::from_f32(v.clearance_all)) {
        v.clearance_all = keep.to_f32();
    }
    let cache = s.cache;
    let hull = c.lw(nd.wrapping_add(NODE_HULL));
    let id = c.lhu((hull as u32).wrapping_add(HULL_ID));
    c.f[12] = priority.0;
    let _ = call_full_ret(
        c,
        REQUEST_HULL_FN,
        0x003a_a1f8,
        [sx(cache), id, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(true)
}

/// `void cWorldCache_StreamerUpdateViewNode(cWorldView* self, Node* node, int view, int
/// store_dist)` (0x3aa028): if the node's box overlaps the view's box, request its hull with a
/// priority from the centre's distance to the node box, keep the nearest distance per view, and
/// recurse into the children whose split plane faces the view. Whole incoming `self`, `node`,
/// `view` and `loaded` lanes are forwarded to the calls.
pub fn world_cache_streamer_update_view_node(
    c: &mut Cpu,
    this: u64,
    node: u64,
    view: u64,
    loaded: u64,
) -> R<()> {
    let streamer = this as u32;
    let nd = node as u32;
    let index = view as u32;
    let around = view_of(c, streamer, index);
    if !view_box_overlap(c, &around, nd) {
        return Ok(());
    }
    if !streamer_hull_block(c, this, node, view, loaded)? {
        return Ok(());
    }
    for left in [true, false] {
        let (child_off, plane_off, ret_addr) = if left {
            (NODE_LEFT, NODE_LEFT_PLANE, 0x003a_a250)
        } else {
            (NODE_RIGHT, NODE_RIGHT_PLANE, 0x003a_a2a8)
        };
        let child = c.lw(nd.wrapping_add(child_off));
        if child == 0 {
            continue;
        }
        // Read again: the left child's update may have moved the view.
        let around = view_of(c, streamer, index);
        let corner = if left { around.box_min } else { around.box_max };
        let point = lanes(corner);
        let plane = rdq(c, nd.wrapping_add(plane_off));
        let side = FpuF32(vdot(plane, point).0);
        if side.lt(FpuF32::ZERO) {
            let _ = call_full_ret(
                c,
                STREAMER_UPDATE_VIEW_NODE_FN,
                ret_addr,
                [this, child, view, loaded, 0, 0, 0, 0],
            )?;
        }
    }
    Ok(())
}

// --- cPS2ChunkResolve resolvers. ---------------------------------------------------------------

/// `int cPS2ChunkResolveBase_v05(self, chunk)` (0x3aa3f0): relocate the chunk's two internal
/// pointers to absolute addresses, hand the chunk to the resolver's v-table slot at `+0x30/+0x34`
/// and report success.
pub fn c_ps2_chunk_resolve_base_v05(c: &mut Cpu, this: u32, chunk: u64) -> R<u32> {
    let chunk_lo = chunk as u32;
    let f8 = rd32(c, chunk_lo.wrapping_add(0x08));
    let fc = rd32(c, chunk_lo.wrapping_add(0x0c));
    let abs8 = sx(f8.wrapping_add(chunk_lo));
    let absc = sx(fc.wrapping_add(chunk_lo));
    wr32(c, chunk_lo.wrapping_add(0x08), abs8 as u32);
    wr32(c, chunk_lo.wrapping_add(0x0c), absc as u32);
    let resolver = c.lw(this.wrapping_add(RESOLVER_VTABLE));
    let vt = resolver as u32;
    let delta = c.lh(vt.wrapping_add(0x30));
    let target = rd32(c, vt.wrapping_add(0x34));
    let a0 = sx(this.wrapping_add(delta as u32));
    let _ = c.lend_span(this, RESOLVER_BYTES, |c| {
        call_full_ret(c, target, 0x003a_a428, [a0, chunk, resolver, 0, 0, 0, 0, 0])
    })?;
    Ok(1)
}

/// `int cPS2ChunkResolve_v06(self, chunk)` (0x3aa438): walk the chunk descriptor entries,
/// relocate their `+4` and `+8` pointers and `+0xc` value (replacing -1 with the static
/// `0x004ff1a0`), and call the resolver's v-table slots at `+0x38/+0x3c` and `+0x58/+0x5c`.
pub fn c_ps2_chunk_resolve_v06(c: &mut Cpu, this: u32, chunk: u64) -> R<u32> {
    let chunk_lo = chunk as u32;
    let count = c.lw(chunk_lo.wrapping_add(CHUNK_DESC_COUNT)) as i64;
    let entries = c.lw(chunk_lo.wrapping_add(CHUNK_DESC_ENTRIES));
    if count > 0 {
        let mut remaining = count;
        let mut e = entries as u32;
        loop {
            let f4 = c.lw(e.wrapping_add(ENTRY_F4));
            if f4 != 0 {
                let ptr = sx((f4 as u32).wrapping_add(chunk_lo));
                wr32(c, e.wrapping_add(ENTRY_F4), ptr as u32);
                let vt = c.lw(this.wrapping_add(RESOLVER_VTABLE)) as u32;
                let delta = c.lh(vt.wrapping_add(0x38));
                let target = rd32(c, vt.wrapping_add(0x3c));
                let a0 = sx(this.wrapping_add(delta as u32));
                let _ = c.lend_span(this, RESOLVER_BYTES, |c| {
                    call_full_ret(c, target, 0x003aa4a8, [a0, ptr, chunk, 0, 0, 0, 0, 0])
                })?;
            }
            let fc = c.lw(e.wrapping_add(ENTRY_FC));
            let newc = sx((fc as u32).wrapping_add(chunk_lo));
            if fc == u64::MAX {
                wr32(c, e.wrapping_add(ENTRY_FC), REPLACED_FC_CONST);
            } else {
                wr32(c, e.wrapping_add(ENTRY_FC), newc as u32);
            }
            let f8 = c.lw(e.wrapping_add(ENTRY_F8));
            if f8 != 0 {
                let ptr = sx((f8 as u32).wrapping_add(chunk_lo));
                wr32(c, e.wrapping_add(ENTRY_F8), ptr as u32);
                let vt = c.lw(this.wrapping_add(RESOLVER_VTABLE)) as u32;
                let delta = c.lh(vt.wrapping_add(0x58));
                let target = rd32(c, vt.wrapping_add(0x5c));
                let a0 = sx(this.wrapping_add(delta as u32));
                let _ = c.lend_span(this, RESOLVER_BYTES, |c| {
                    call_full_ret(c, target, 0x003aa4e8, [a0, ptr, chunk, 0, 0, 0, 0, 0])
                })?;
            }
            remaining -= 1;
            let more = remaining != 0;
            e = e.wrapping_add(ENTRY_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003aa480);
            }
        }
    }
    Ok(1)
}

/// `int cPS2ChunkResolve_v07(self, chunk, base)` (0x3aa520) / `v11` (0x3aa830): add `base` to
/// the chunk table pointer and every entry, fixing each entry through the resolver v-table slot
/// at `slot` (`0x40` / `0x60`).
pub(crate) fn chunk_resolve(
    c: &mut Cpu,
    slot: u32,
    entry_addr: u32,
    this: u32,
    chunk: u32,
    base: u64,
) -> R<u32> {
    let base_lo = base as u32;
    let old_table = c.lw(chunk.wrapping_add(RELOC_CHUNK_TABLE));
    let count = c.lw(chunk.wrapping_add(RELOC_CHUNK_COUNT)) as i64;
    let table0 = sx((old_table as u32).wrapping_add(base_lo));
    wr32(c, chunk.wrapping_add(RELOC_CHUNK_TABLE), table0 as u32);
    if count <= 0 {
        return Ok(1);
    }
    let mut table = table0 as u32;
    let mut cur = c.lw(table);
    let mut idx: u32 = 0;
    loop {
        idx = idx.wrapping_add(1);
        let ptr = sx((cur as u32).wrapping_add(base_lo));
        wr32(c, table, ptr as u32);
        table = table.wrapping_add(4);
        let vt = c.lw(this.wrapping_add(RESOLVER_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(slot));
        let target = rd32(c, vt.wrapping_add(slot + 4));
        let a0 = sx(this.wrapping_add(delta as u32));
        let _ = c.lend_span(this, RESOLVER_BYTES, |c| {
            call_full_ret(c, target, entry_addr + 0x70, [a0, ptr, base, 0, 0, 0, 0, 0])
        })?;
        let count_now = c.lw(chunk.wrapping_add(RELOC_CHUNK_COUNT)) as i64;
        let more = (sx(idx) as i64) < count_now;
        if !more {
            break;
        }
        cur = c.lw(table);
        if event_due(c) {
            deliver_event_here(c, entry_addr + 0x48);
        }
    }
    Ok(1)
}

/// `int cPS2ChunkResolve_v07(self, chunk, base)` (0x3aa520).
pub fn cps2_chunk_resolve_v07(c: &mut Cpu, this: u32, chunk: u32, base: u64) -> R<u32> {
    chunk_resolve(c, 0x40, 0x003a_a520, this, chunk, base)
}

/// `int cPS2ChunkResolve_v14(self, chunk)` (0x3aa5c8): make the chunk's pointer at `+8` absolute
/// and call the resolver's v-table slot at `+0x78/+0x7c`.
pub fn ps2_chunk_resolve_v14(c: &mut Cpu, this: u32, chunk: u64) -> R<u32> {
    let chunk_lo = chunk as u32;
    let offset = rd32(c, chunk_lo.wrapping_add(0x08));
    let absolute = sx(offset.wrapping_add(chunk_lo));
    wr32(c, chunk_lo.wrapping_add(0x08), absolute as u32);
    let owner = c.lw(this.wrapping_add(RESOLVER_VTABLE));
    let vt = owner as u32;
    let delta = c.lh(vt.wrapping_add(0x78));
    let target = rd32(c, vt.wrapping_add(0x7c));
    let a0 = sx(this.wrapping_add(delta as u32));
    let _ = c.lend_span(this, RESOLVER_BYTES, |c| {
        call_full_ret(c, target, 0x003aa5f4, [a0, chunk, owner, 0, 0, 0, 0, 0])
    })?;
    Ok(1)
}

/// `int cPS2ChunkResolve_v15(self, chunk)` (0x3aa608): walk the chunk descriptor entries,
/// relocate `+4` and `+8` pointers and `+0xc` value (replacing -1 with `0x004ff1a0`), and call
/// the resolver's v-table slots at `+0x80/+0x84` and `+0x58/+0x5c`.
pub fn c_ps2_chunk_resolve_v15(c: &mut Cpu, this: u32, chunk: u64) -> R<u32> {
    let chunk_lo = chunk as u32;
    let count = c.lw(chunk_lo.wrapping_add(CHUNK_DESC_COUNT)) as i64;
    let entries = c.lw(chunk_lo.wrapping_add(CHUNK_DESC_ENTRIES));
    if count > 0 {
        let mut remaining = count;
        let mut e = entries as u32;
        loop {
            let f4 = c.lw(e.wrapping_add(ENTRY_F4));
            if f4 != 0 {
                let ptr = sx((f4 as u32).wrapping_add(chunk_lo));
                wr32(c, e.wrapping_add(ENTRY_F4), ptr as u32);
                let vt = c.lw(this.wrapping_add(RESOLVER_VTABLE)) as u32;
                let delta = c.lh(vt.wrapping_add(0x80));
                let target = rd32(c, vt.wrapping_add(0x84));
                let a0 = sx(this.wrapping_add(delta as u32));
                let _ = c.lend_span(this, RESOLVER_BYTES, |c| {
                    call_full_ret(c, target, 0x003aa674, [a0, ptr, 0, 0, 0, 0, 0, 0])
                })?;
            }
            let fc = c.lw(e.wrapping_add(ENTRY_FC));
            let newc = sx((fc as u32).wrapping_add(chunk_lo));
            if fc == u64::MAX {
                wr32(c, e.wrapping_add(ENTRY_FC), REPLACED_FC_CONST);
            } else {
                wr32(c, e.wrapping_add(ENTRY_FC), newc as u32);
            }
            let f8 = c.lw(e.wrapping_add(ENTRY_F8));
            if f8 != 0 {
                let ptr = sx((f8 as u32).wrapping_add(chunk_lo));
                wr32(c, e.wrapping_add(ENTRY_F8), ptr as u32);
                let vt = c.lw(this.wrapping_add(RESOLVER_VTABLE)) as u32;
                let delta = c.lh(vt.wrapping_add(0x58));
                let target = rd32(c, vt.wrapping_add(0x5c));
                let a0 = sx(this.wrapping_add(delta as u32));
                let _ = c.lend_span(this, RESOLVER_BYTES, |c| {
                    call_full_ret(c, target, 0x003aa6b4, [a0, ptr, 0, 0, 0, 0, 0, 0])
                })?;
            }
            remaining -= 1;
            let more = remaining != 0;
            e = e.wrapping_add(ENTRY_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003aa650);
            }
        }
    }
    Ok(1)
}

/// `int cPS2ChunkResolve_v16(void* self, ResolveNode* node)` (0x3aa6e8): the node's `+0x20` word
/// becomes its own address.
pub fn cps2_chunk_resolve_v16(c: &mut Cpu, node: u32) -> u32 {
    let word = rd32(c, node.wrapping_add(NODE_RESOLVE_F20));
    wr32(
        c,
        node.wrapping_add(NODE_RESOLVE_F20),
        word.wrapping_add(node),
    );
    1
}

/// `int cPS2ChunkResolve_v17(void* self, ResolveNode* node)` (0x3aa700): resolve the hash at
/// `node+0x64` through the section table at `*(*(*self)+8)` and each section's `+0x24` array,
/// store the result and clear `node+0x84`.
pub fn cps2_chunk_resolve_v17(c: &mut Cpu, this: u32, node: u32) -> u32 {
    let world = read_resolver(c, this, |r| r.world);
    let handle = rd32(c, node.wrapping_add(NODE_RESOLVE_HASH));
    let result = world_resource(c, world, Resource::Kind4, handle);
    wr32(c, node.wrapping_add(NODE_RESOLVE_HASH), result);
    wr32(c, node.wrapping_add(NODE_RESOLVE_CLEAR_84), 0);
    1
}

/// `int cPS2ChunkResolve_v09(void* self, ResolveNode* node)` (0x3aa758): point `node+0x10` at
/// `node+0x14` (or 0 when it was -1).
pub fn cps2_chunk_resolve_v09(c: &mut Cpu, node: u32) -> u32 {
    let w = c.lw(node.wrapping_add(NODE_RESOLVE_F10));
    if w == u64::MAX {
        wr32(c, node.wrapping_add(NODE_RESOLVE_F10), 0);
    } else {
        wr32(
            c,
            node.wrapping_add(NODE_RESOLVE_F10),
            node.wrapping_add(NODE_RESOLVE_F14),
        );
    }
    1
}

/// `int cPS2ChunkResolve_v10(void* self, int n, u32* data)` (0x3aa780): resolve every hash of
/// `n` counted arrays in place; `data` advances by each array's own length.
pub fn cps2_chunk_resolve_v10(c: &mut Cpu, this: u32, n: i64, data: u32) -> u32 {
    if n <= 0 {
        return 1;
    }
    let mut g: u32 = 0;
    let mut data_addr = data;
    loop {
        let count0 = c.lw(data_addr) as i64;
        let next_g = g.wrapping_add(1);
        let mut hp = data_addr.wrapping_add(4);
        let mut j: u32 = 0;
        if count0 > 0 {
            loop {
                let world = read_resolver(c, this, |r| r.world);
                let handle = rd32(c, hp);
                let result = world_resource(c, world, Resource::Material, handle);
                wr32(c, hp, result);
                j = j.wrapping_add(1);
                let cur_count = c.lw(data_addr) as i64;
                let more = (sx(j) as i64) < cur_count;
                hp = hp.wrapping_add(4);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003aa7a8);
                }
            }
        }
        let last = rd32(c, data_addr);
        let step = last.wrapping_shl(2).wrapping_add(4);
        data_addr = data_addr.wrapping_add(step);
        let more_outer = (sx(next_g) as i64) < n;
        g = next_g;
        if !more_outer {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x003aa790);
        }
    }
    1
}

/// `int cPS2ChunkResolve_v11(self, chunk, base)` (0x3aa830).
pub fn cps2_chunk_resolve_v11(c: &mut Cpu, this: u32, chunk: u32, base: u64) -> R<u32> {
    chunk_resolve(c, 0x60, 0x003a_a830, this, chunk, base)
}

/// `int cPS2ChunkResolve_v12(void* self, ResolveNode* node, int v)` (0x3aa8d8):
/// `node->base += v`.
pub fn cps2_chunk_resolve_v12(c: &mut Cpu, node: u32, v: u32) -> u32 {
    let word = rd32(c, node.wrapping_add(NODE_RESOLVE_F4));
    wr32(c, node.wrapping_add(NODE_RESOLVE_F4), word.wrapping_add(v));
    1
}

/// `int cPS2ChunkResolveBase_v13(void* self, ResolveNode* node)` (0x3aa8f0): resolve
/// `node+0x80` through the section table and each section's `+0x14` array, then seed
/// `node+0x8c`/`+0x94` from the resolved structure at `+0xc` (reading address `0xc` when the
/// section is missing).
pub fn cps2_chunk_resolve_base_v13(c: &mut Cpu, this: u32, node: u32) -> u32 {
    let world = read_resolver(c, this, |r| r.world);
    let handle = rd32(c, node.wrapping_add(NODE_RESOLVE_ID));
    let resolved = world_resource(c, world, Resource::Model, handle);
    wr32(c, node.wrapping_add(NODE_RESOLVE_ID), resolved);
    let value = rd32(c, resolved.wrapping_add(0x0c));
    wr32(c, node.wrapping_add(NODE_RESOLVE_CLEAR_8C), 0);
    wr32(c, node.wrapping_add(NODE_RESOLVE_VALUE_94), value);
    1
}

/// `int cPS2ChunkResolve_v18(void* self, List* list)` (0x3aa960): rebuild the ring indices
/// (`prev`/`next` at `+0x60/+0x64`, owner at `+0x68`) of every node of the list at `+0x30`.
pub fn cps2_chunk_resolve_v18(c: &mut Cpu, list: u32) -> u32 {
    let count0 = c.lw(list.wrapping_add(0x20)) as i64;
    let nodes = list.wrapping_add(0x30);
    wr32(c, list.wrapping_add(0x24), nodes);
    if count0 <= 0 {
        return 1;
    }
    let mut next: i32 = 1;
    let mut prev: i32 = (count0 as i32).wrapping_sub(1);
    let mut i: i32 = 0;
    loop {
        let node_i = nodes.wrapping_add((i as u32).wrapping_mul(0x90));
        let prev_raw = c.lw(node_i.wrapping_add(0x60));
        if prev_raw == u64::MAX {
            wr32(c, node_i.wrapping_add(0x60), 0);
        } else {
            let ptr = nodes.wrapping_add((prev as u32).wrapping_mul(0x90));
            wr32(c, node_i.wrapping_add(0x60), ptr);
        }
        let next_raw = c.lw(node_i.wrapping_add(0x64));
        if next_raw == u64::MAX {
            wr32(c, node_i.wrapping_add(0x64), 0);
        } else {
            let ptr = nodes.wrapping_add((next as u32).wrapping_mul(0x90));
            wr32(c, node_i.wrapping_add(0x64), ptr);
        }
        wr32(c, node_i.wrapping_add(0x68), list);
        let count_now = c.lw(list.wrapping_add(0x20)) as i64;
        let next_inc = next.wrapping_add(1);
        let prev_inc = prev.wrapping_add(1);
        let next_ok = (sx(next_inc as u32) as i64) < count_now;
        let prev_ok = (sx(prev_inc as u32) as i64) < count_now;
        next = if next_ok { next_inc } else { 0 };
        prev = if prev_ok { prev_inc } else { 0 };
        let i_inc = i.wrapping_add(1);
        let more = (sx(i_inc as u32) as i64) < count_now;
        i = i_inc;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x003aa988);
        }
    }
    1
}

/// `func_003AABD8` (0x3aabd8): run the chunk resolve hook on the object's flags word
/// (`(obj->+0xc) & 0x70`), then fill the bounding box at `+0x28..+0x3c` from the centre at
/// `+0x1c..+0x24` plus/minus the half-extent in `f0`, clearing `+0x40/+0x44`; leaves `v0` 1.
pub fn cps2_chunk_resolve_v20(c: &mut Cpu, node: u64) -> R<u32> {
    let nd = node as u32;
    let flags = (rd32(c, nd.wrapping_add(OBJ_FLAGS)) & 0x70) as u64;
    let _ = call_full_ret(
        c,
        WORLD_CHUNK_RESOLVE_HOOK,
        0x003a_abf4,
        [flags, node, 0, 0, 0, 0, 0, 0],
    )?;
    let extent = FpuF32(c.f[0]);
    let x = rdf(c, nd.wrapping_add(OBJ_POS));
    let y = rdf(c, nd.wrapping_add(OBJ_POS_Y));
    let z = rdf(c, nd.wrapping_add(OBJ_POS_Z));
    let min_x = x - extent;
    let min_y = y - extent;
    let min_z = z - extent;
    let max_x = x + extent;
    let max_y = y + extent;
    let max_z = z + extent;
    wr32(c, nd.wrapping_add(OBJ_CLEAR_44), 0);
    wr32(c, nd.wrapping_add(OBJ_CLEAR_40), 0);
    wrf(c, nd.wrapping_add(OBJ_BOX_MIN), min_x);
    wrf(c, nd.wrapping_add(OBJ_BOX_MIN + 4), min_y);
    wrf(c, nd.wrapping_add(OBJ_BOX_MIN + 8), min_z);
    wrf(c, nd.wrapping_add(OBJ_BOX_MAX), max_x);
    wrf(c, nd.wrapping_add(OBJ_BOX_MAX + 4), max_y);
    wrf(c, nd.wrapping_add(OBJ_BOX_MAX + 8), max_z);
    Ok(1)
}

/// `int cPS2ChunkResolve_v21(void* self, ResolveNode* node)` (0x3aac50): clamp the object's
/// value at `+0x1c` to the `.sdata` limit at `gp-0x23b8` while it is still initialising
/// (`0 < state < 3`) and not flagged (`0x100`).
pub fn cps2_chunk_resolve_v21(c: &mut Cpu, node: u32) -> u32 {
    if rd32(c, node.wrapping_add(OBJ_FLAGS)) & OBJ_LIGHT_FLAG != 0 {
        return 0;
    }
    let state = c.lw(node.wrapping_add(OBJ_STATE)) as i64;
    if !(state < 3) || state <= 0 {
        return 0;
    }
    let value = rdf(c, node.wrapping_add(OBJ_VALUE));
    let gp = c.g[GP][0] as u32;
    let limit = rdf(c, gp.wrapping_sub(GP_CLAMP_5000));
    if limit.lt(value) {
        wrf(c, node.wrapping_add(OBJ_VALUE), limit);
    }
    1
}

/// `int cPS2ChunkResolve_v22(void* self, ResolveNode* node)` (0x3aaca8): true while the object
/// is initialising (state 1 or 2) and not flagged (`0x100`).
pub fn cps2_chunk_resolve_v22(c: &mut Cpu, node: u32) -> u32 {
    if rd32(c, node.wrapping_add(OBJ_FLAGS)) & OBJ_LIGHT_FLAG != 0 {
        return 0;
    }
    let state = c.lw(node.wrapping_add(OBJ_STATE)) as i64;
    if state < 3 && state > 0 { 1 } else { 0 }
}

/// `void* cPS2ChunkResolve_Create(void)` (0x3aad98): allocate and construct a chunk resolver,
/// install its v-table at `+8` and return the whole allocation pointer.
pub fn c_ps2_chunk_resolve_create(c: &mut Cpu) -> R<u64> {
    let alloc = call_full_ret(
        c,
        EA_MEM_ALLOC_NAMED,
        0x003a_adbc,
        [0x14, ALLOC_NAME, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full_ret(
        c,
        CPS2_CHUNK_RESOLVE_CTOR,
        0x003a_adc8,
        [alloc, 0, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(
        c,
        (alloc as u32).wrapping_add(RESOLVER_VTABLE),
        VTABLE_CHUNK_RESOLVE,
    );
    Ok(alloc)
}

/// `void cPS2ChunkResolve_dtor(cPS2ChunkResolve* self, int flags)` (0x3aade8): two-stage
/// teardown with an optional free. Leaves the final `v0` (the deleting v-table constant or the
/// delete callee's result) as the return value.
pub fn c_ps2_chunk_resolve_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let this_lo = this as u32;
    wr32(
        c,
        this_lo.wrapping_add(RESOLVER_VTABLE),
        VTABLE_CHUNK_RESOLVE,
    );
    let _ = call_full_ret(
        c,
        CPS2_CHUNK_RESOLVE_DTOR_STUB,
        0x003a_ae10,
        [this, flags, 0, 0, 0, 0, 0, 0],
    )?;
    let freed = flags & 1 != 0;
    wr32(
        c,
        this_lo.wrapping_add(RESOLVER_VTABLE),
        VTABLE_CHUNK_RESOLVE_DELETING,
    );
    c.g[V0][0] = sx(VTABLE_CHUNK_RESOLVE_DELETING);
    if freed {
        let _ = call_full_ret(
            c,
            BUILTIN_DELETE,
            0x003a_ae2c,
            [this, flags, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(c.g[V0][0])
    } else {
        Ok(sx(VTABLE_CHUNK_RESOLVE_DELETING))
    }
}

/// `int cPS2ChunkResolve_Init(cPS2ChunkResolve* self, int n)` (0x3aae40): remember the world from
/// `gp+0x16c8`, the chunk count and the world's section count. Leaves `*(world)` in `v0`.
pub fn cps2_chunk_resolve_init(c: &mut Cpu, this: u32, n: u32) -> u32 {
    let world = current_world(c);
    with_resolver(c, this, |r| {
        r.count = n;
        r.world = world;
    });
    let v0 = world_cache(c, world);
    let file = c.read_object::<SectionCache, _>(v0, |s| s.file);
    let section_count = c.lh(file.wrapping_add(WORLD_SECTION_COUNT)) as u32;
    with_resolver(c, this, |r| r.section_count = section_count);
    v0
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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_c_world_cache_streamer_get_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let v = c_world_cache_streamer_get_section(c, a0, a1);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_c_world_cache_streamer_is_section_resident(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let v = c_world_cache_streamer_is_section_resident(c, a0, a1);
    set_ret(c, v as u32);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_c_world_cache_streamer_is_section_unloaded(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let v = c_world_cache_streamer_is_section_unloaded(c, a0, a1);
    set_ret(c, v as u32);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_c_world_cache_streamer_activate_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = c_world_cache_streamer_activate_section(c, a0, a1);
    done_word(c, ra, r);
}

fn a_c_world_cache_streamer_get_hull(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg(c, 1);
    let v = c_world_cache_streamer_get_hull(c, a0, a1);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_c_world_cache_streamer_get_hull_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let v = c_world_cache_streamer_get_hull_count(c, a0);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_world_cache_streamer_update_view_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let r = world_cache_streamer_update_view_node(c, a0, a1, a2, a3);
    done_void(c, ra, r);
}

fn a_c_ps2_chunk_resolve_base_v05(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let r = c_ps2_chunk_resolve_base_v05(c, a0, a1);
    done_word(c, ra, r);
}

fn a_c_ps2_chunk_resolve_v06(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let r = c_ps2_chunk_resolve_v06(c, a0, a1);
    done_word(c, ra, r);
}

fn a_cps2_chunk_resolve_v07(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg(c, 1);
    let a2 = arg64(c, 2);
    let r = cps2_chunk_resolve_v07(c, a0, a1, a2);
    done_word(c, ra, r);
}

fn a_ps2_chunk_resolve_v14(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let r = ps2_chunk_resolve_v14(c, a0, a1);
    done_word(c, ra, r);
}

fn a_c_ps2_chunk_resolve_v15(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let r = c_ps2_chunk_resolve_v15(c, a0, a1);
    done_word(c, ra, r);
}

fn a_cps2_chunk_resolve_v16(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 1);
    let v = cps2_chunk_resolve_v16(c, a0);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_cps2_chunk_resolve_v17(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg(c, 1);
    let v = cps2_chunk_resolve_v17(c, a0, a1);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_cps2_chunk_resolve_v09(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 1);
    let v = cps2_chunk_resolve_v09(c, a0);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_cps2_chunk_resolve_v10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1) as i64;
    let a2 = arg(c, 2);
    let v = cps2_chunk_resolve_v10(c, a0, a1, a2);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_cps2_chunk_resolve_v11(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg(c, 1);
    let a2 = arg64(c, 2);
    let r = cps2_chunk_resolve_v11(c, a0, a1, a2);
    done_word(c, ra, r);
}

fn a_cps2_chunk_resolve_v12(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 1);
    let a1 = arg(c, 2);
    let v = cps2_chunk_resolve_v12(c, a0, a1);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_cps2_chunk_resolve_base_v13(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg(c, 1);
    let v = cps2_chunk_resolve_base_v13(c, a0, a1);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_cps2_chunk_resolve_v18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 1);
    let v = cps2_chunk_resolve_v18(c, a0);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_cps2_chunk_resolve_v20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 1);
    let r = cps2_chunk_resolve_v20(c, a0);
    done_word(c, ra, r);
}

fn a_cps2_chunk_resolve_v21(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 1);
    let v = cps2_chunk_resolve_v21(c, a0);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_cps2_chunk_resolve_v22(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 1);
    let v = cps2_chunk_resolve_v22(c, a0);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_c_ps2_chunk_resolve_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_chunk_resolve_create(c);
    done_u64(c, ra, r);
}

fn a_c_ps2_chunk_resolve_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = c_ps2_chunk_resolve_dtor(c, a0, a1);
    done_u64(c, ra, r);
}

fn a_cps2_chunk_resolve_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg(c, 1);
    let v = cps2_chunk_resolve_init(c, a0, a1);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_9820,
        a_c_world_cache_streamer_get_section,
        "cWorldCache_StreamerGetSection",
    ),
    (
        0x003a_9858,
        a_c_world_cache_streamer_is_section_resident,
        "cWorldCache_StreamerIsSectionResident",
    ),
    (
        0x003a_9890,
        a_c_world_cache_streamer_is_section_unloaded,
        "cWorldCache_StreamerIsSectionUnloaded",
    ),
    (
        0x003a_99d8,
        a_c_world_cache_streamer_activate_section,
        "cWorldCache_StreamerActivateSection",
    ),
    (
        0x003a_9a98,
        a_c_world_cache_streamer_get_hull,
        "cWorldCache_StreamerGetHull",
    ),
    (
        0x003a_9ab0,
        a_c_world_cache_streamer_get_hull_count,
        "cWorldCache_StreamerGetHullCount",
    ),
    (
        0x003a_a028,
        a_world_cache_streamer_update_view_node,
        "cWorldCache_StreamerUpdateViewNode",
    ),
    (
        0x003a_a3f0,
        a_c_ps2_chunk_resolve_base_v05,
        "cPS2ChunkResolveBase_v05",
    ),
    (
        0x003a_a438,
        a_c_ps2_chunk_resolve_v06,
        "cPS2ChunkResolve_v06",
    ),
    (
        0x003a_a520,
        a_cps2_chunk_resolve_v07,
        "cPS2ChunkResolve_v07",
    ),
    (0x003a_a5c8, a_ps2_chunk_resolve_v14, "cPS2ChunkResolve_v14"),
    (
        0x003a_a608,
        a_c_ps2_chunk_resolve_v15,
        "cPS2ChunkResolve_v15",
    ),
    (
        0x003a_a6e8,
        a_cps2_chunk_resolve_v16,
        "cPS2ChunkResolve_v16",
    ),
    (
        0x003a_a700,
        a_cps2_chunk_resolve_v17,
        "cPS2ChunkResolve_v17",
    ),
    (
        0x003a_a758,
        a_cps2_chunk_resolve_v09,
        "cPS2ChunkResolve_v09",
    ),
    (
        0x003a_a780,
        a_cps2_chunk_resolve_v10,
        "cPS2ChunkResolve_v10",
    ),
    (
        0x003a_a830,
        a_cps2_chunk_resolve_v11,
        "cPS2ChunkResolve_v11",
    ),
    (
        0x003a_a8d8,
        a_cps2_chunk_resolve_v12,
        "cPS2ChunkResolve_v12",
    ),
    (
        0x003a_a8f0,
        a_cps2_chunk_resolve_base_v13,
        "cPS2ChunkResolveBase_v13",
    ),
    (
        0x003a_a960,
        a_cps2_chunk_resolve_v18,
        "cPS2ChunkResolve_v18",
    ),
    (
        0x003a_abd8,
        a_cps2_chunk_resolve_v20,
        "cPS2ChunkResolve_v20",
    ),
    (
        0x003a_ac50,
        a_cps2_chunk_resolve_v21,
        "cPS2ChunkResolve_v21",
    ),
    (
        0x003a_aca8,
        a_cps2_chunk_resolve_v22,
        "cPS2ChunkResolve_v22",
    ),
    (
        0x003a_ad98,
        a_c_ps2_chunk_resolve_create,
        "cPS2ChunkResolve_Create",
    ),
    (
        0x003a_ade8,
        a_c_ps2_chunk_resolve_dtor,
        "cPS2ChunkResolve_dtor",
    ),
    (
        0x003a_ae40,
        a_cps2_chunk_resolve_init,
        "cPS2ChunkResolve_Init",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::maybe_stale;
    use ssx3_game_base::section_cache::SECTION_STATES;

    // Streamer fields.
    const STREAMER_LIST: u32 = 0x04;
    const STREAMER_BASE: u32 = 0x08;
    const HULL_BASE: u32 = 0x10;
    const VIEW_STRIDE: u32 = 0x50;
    const VIEW_CENTRE: u32 = 0x250;
    const VIEW_BOX: u32 = 0x260;
    const VIEW_HULL_RANGE: u32 = 0x280;
    const VIEW_HULL_DIST: u32 = 0x284;
    const VIEW_NEAREST: u32 = 0x288;

    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;

    const GP_WORLD: u32 = 0x16c8;

    /// A section's tables of materials, models and kind 4.
    const SECTION_HASH_04: u32 = 0x04;
    const SECTION_HASH_14: u32 = 0x14;
    const SECTION_HASH_24: u32 = 0x24;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `worldview`).
    const GATE: u32 = DATA + 0x4310;
    const MAGIC: u32 = 0x5e30_0006;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_ALLOC_RET: u32 = 0x00;
    const CFG_HOOK_F0: u32 = 0x08;
    const CFG_RESIDENT: u32 = 0x0c;
    const CFG_UNWIND: u32 = 0x10;
    /// The view that a hull request moves to the other side, from 1; 0 for none.
    const CFG_MOVED_VIEW: u32 = 0x14;

    // Fixture objects.
    const OBJ: u32 = F + 0x2000;
    const AUX: u32 = F + 0x3000;
    const VT: u32 = F + 0x4000;
    const CHUNK: u32 = F + 0x5000;
    const LIST: u32 = F + 0x6000;

    // update_view_node fixture layout.
    const WC: u32 = F + 0x8000;
    const NODES: u32 = F + 0x10000;
    const NODE_STRIDE: u32 = 0x100;
    const HULLS: u32 = F + 0x11000;
    const CACHE: u32 = F + 0x12000;

    // Resolver v-table slots.
    const SLOT_07: u32 = 0x40;
    const SLOT_11: u32 = 0x60;

    // Synthetic miss targets (not game functions; fixture data range).
    const T_VIRT: u32 = FAKE;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt + off, delta as u16);
        put32(c, vt + off + 4, target);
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

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn zero_caller(c: &mut Cpu) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
    }

    fn zero_caller_v0(c: &mut Cpu) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V0, V1] {
            c.g[r][0] = 0;
        }
    }

    fn fake_flag_section(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flag_section),
                ssx3_ee::s13::f_003a8f10__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND) != 0 {
            c.g[V0][0] = 0x1234_5678;
            c.pc = 0xdead_0000;
            return;
        }
        zero_caller_v0(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_hull_resident(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_hull_resident),
                ssx3_ee::s13::f_003a8618__generated,
            );
        }
        let id = c.g[A1][0] as u32;
        let mask = c.bus.read32(CFG + CFG_RESIDENT);
        c.g[V0][0] = ((mask >> (id & 31)) & 1) as u64;
        zero_caller(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_request_hull(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_request_hull),
                ssx3_ee::s13::f_003a8448__generated,
            );
        }
        let moved = c.bus.read32(CFG + CFG_MOVED_VIEW);
        if moved != 0 {
            c.with_view::<Streamer, _>(WC, |s| {
                let view = &mut s.views[moved as usize - 1];
                view.box_min[0] = -view.box_min[0];
                view.box_max[0] = -view.box_max[0];
            });
        }
        zero_caller_v0(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_hook(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_hook),
                ssx3_ee::s13::f_003ad230__generated,
            );
        }
        c.f[0] = c.bus.read32(CFG + CFG_HOOK_F0);
        zero_caller_v0(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
        zero_caller(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_ctor), ssx3_ee::s13::f_003aa2f0__generated);
        }
        zero_caller_v0(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        zero_caller_v0(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8F10),
                fake_flag_section,
                prev_cell(fake_flag_section),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8618),
                fake_is_hull_resident,
                prev_cell(fake_is_hull_resident),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8448),
                fake_request_hull,
                prev_cell(fake_request_hull),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AD230),
                fake_world_hook,
                prev_cell(fake_world_hook),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AA2F0),
                fake_ctor,
                prev_cell(fake_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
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

    // --- World streamer queries. -------------------------------------------------------------

    pair_u64!(
        old_get_section,
        new_get_section,
        ssx3_ee::s13::f_003a9820__generated,
        a_c_world_cache_streamer_get_section
    );

    #[test]
    fn c_world_cache_streamer_get_section_boundary() {
        // Branches: null list; in-range small/huge counts with whole-64-bit index compare; base
        // pointer plus wrapping index*0x58.
        fakes::boundary_mapped(
            old_get_section,
            new_get_section,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_9820);
                put32(c, OBJ + STREAMER_LIST, if seed % 7 == 0 { 0 } else { LIST });
                let count = match (seed / 7) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 5,
                    4 => 0xffff_ffff,
                    _ => 0x8000_0000,
                };
                put32(c, LIST + LIST_COUNT, count);
                put32(c, OBJ + STREAMER_BASE, AUX);
                let index = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 5,
                    3 => 0xffff_ffff_ffff_ffff,
                    _ => (r.next_u32() as u64) << 32 | (r.next_u32() as u64 & 0xffff),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<Streamer>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_is_resident,
        new_is_resident,
        ssx3_ee::s13::f_003a9858__generated,
        a_c_world_cache_streamer_is_section_resident
    );

    #[test]
    fn c_world_cache_streamer_is_section_resident_boundary() {
        // Branches: null list; count 0/small/sign-extended huge; index with high bits; states
        // 0,1,4,5,6,7 and 0xffffffff (true only for 5 and 6).
        fakes::boundary_mapped(
            old_is_resident,
            new_is_resident,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_9858);
                put32(c, OBJ + STREAMER_LIST, if seed % 9 == 0 { 0 } else { LIST });
                let count = match (seed / 9) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    3 => 0xffff_ffff,
                    _ => 0x8000_0000,
                };
                put32(c, LIST + LIST_COUNT, count);
                let low = ((seed / 45) % 4) as u32;
                let index = match seed % 4 {
                    0 => low as u64,
                    1 => 0xdead_beef_0000_0000 | low as u64,
                    2 => 0xffff_ffff_0000_0000 | low as u64,
                    _ => (r.next_u32() as u64) << 32 | low as u64,
                };
                let state = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 4,
                    3 => 5,
                    4 => 6,
                    5 => 7,
                    _ => 0xffff_ffff,
                };
                let entry = OBJ.wrapping_add(SECTION_STATES).wrapping_add(low << 3);
                put32(c, entry, state);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<Streamer>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_is_unloaded,
        new_is_unloaded,
        ssx3_ee::s13::f_003a9890__generated,
        a_c_world_cache_streamer_is_section_unloaded
    );

    #[test]
    fn c_world_cache_streamer_is_section_unloaded_boundary() {
        // Branches: null list; count 0/small/sign-extended; index with high bits; states 0,1,4,
        // 5,6,7 and 0xffffffff (true only for zero).
        fakes::boundary_mapped(
            old_is_unloaded,
            new_is_unloaded,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_9890);
                put32(c, OBJ + STREAMER_LIST, if seed % 9 == 0 { 0 } else { LIST });
                let count = match (seed / 9) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    3 => 0xffff_ffff,
                    _ => 0x8000_0000,
                };
                put32(c, LIST + LIST_COUNT, count);
                let low = ((seed / 45) % 4) as u32;
                let index = match seed % 4 {
                    0 => low as u64,
                    1 => 0xdead_beef_0000_0000 | low as u64,
                    2 => 0xffff_ffff_0000_0000 | low as u64,
                    _ => (r.next_u32() as u64) << 32 | low as u64,
                };
                let state = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 4,
                    3 => 5,
                    4 => 6,
                    5 => 7,
                    _ => 0xffff_ffff,
                };
                let entry = OBJ.wrapping_add(SECTION_STATES).wrapping_add(low << 3);
                put32(c, entry, state);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<Streamer>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_activate_section,
        new_activate_section,
        ssx3_ee::s13::f_003a99d8__generated,
        a_c_world_cache_streamer_activate_section
    );

    #[test]
    fn c_world_cache_streamer_activate_section_boundary() {
        // Branches: null list; out of range; states 5 (flag call, including unwinding fake),
        // 6, and other states returning 0. Whole index/self lanes reach the flag call.
        fakes::boundary(
            old_activate_section,
            new_activate_section,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_99d8);
                put32(
                    c,
                    OBJ + STREAMER_LIST,
                    if seed % 16 == 15 { 0 } else { LIST },
                );
                let count = match seed % 16 {
                    13 => 0,
                    14 => 1,
                    15 => 0,
                    _ => {
                        if seed % 4 >= 2 {
                            0xffff_ffff
                        } else {
                            3
                        }
                    }
                };
                put32(c, LIST + LIST_COUNT, count);
                let low = if count == 1 {
                    0
                } else {
                    ((seed / 4) % 3) as u32
                };
                let index = high_bits(&mut r, seed / 2) | low as u64;
                let state = match seed % 8 {
                    0..=3 => 5,
                    4 => 6,
                    5 => 3,
                    6 => 0,
                    _ => 4,
                };
                put32(c, OBJ, AUX);
                let entry = OBJ.wrapping_add(SECTION_STATES).wrapping_add(low << 3);
                put32(c, entry, state);
                put32(c, CFG + CFG_UNWIND, (seed % 13 == 0) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<Streamer>(c, &mut r, OBJ);
            },
        );
    }

    pair_u64!(
        old_get_hull,
        new_get_hull,
        ssx3_ee::s13::f_003a9a98__generated,
        a_c_world_cache_streamer_get_hull
    );

    #[test]
    fn c_world_cache_streamer_get_hull_boundary() {
        // Straight line: hull base at +0x10 plus wrapping index*0x44.
        fakes::boundary_mapped(
            old_get_hull,
            new_get_hull,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_9a98);
                put32(c, OBJ + HULL_BASE, AUX);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                } as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<Streamer>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_get_hull_count,
        new_get_hull_count,
        ssx3_ee::s13::f_003a9ab0__generated,
        a_c_world_cache_streamer_get_hull_count
    );

    #[test]
    fn c_world_cache_streamer_get_hull_count_boundary() {
        // Straight line: list pointer at +4, sign-extended count word at list+0x10.
        fakes::boundary_mapped(
            old_get_hull_count,
            new_get_hull_count,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_9ab0);
                put32(c, OBJ + STREAMER_LIST, AUX);
                let count = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, AUX + HULL_BASE, count);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<Streamer>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWorldCache_StreamerUpdateViewNode. -------------------------------------------------

    pair_void!(
        old_update_view_node,
        new_update_view_node,
        ssx3_ee::s13::f_003aa028__generated,
        a_world_cache_streamer_update_view_node
    );

    fn setup_view_node(c: &mut Cpu, seed: u32, r: &mut Rng) {
        // Fill 12 scenario families: overlap fail; no hull; inside resident/non-resident;
        // outside beyond; outside nearer true resident/non-resident; outside nearer false;
        // loaded/store and children recursion combinations.
        let s = seed % 12;
        let cam = (seed / 12) % 2;
        let rec = WC + cam * VIEW_STRIDE;
        for i in 0..3u32 {
            put32(c, rec + VIEW_BOX + 4 * i, (-2.0f32).to_bits());
            put32(c, rec + VIEW_BOX + 0x10 + 4 * i, 2.0f32.to_bits());
        }
        put32(c, rec + VIEW_BOX + 0x0c, 0);
        put32(c, rec + VIEW_BOX + 0x1c, 0);
        let range = if s == 4 {
            1.0f32.to_bits()
        } else {
            10.0f32.to_bits()
        };
        // The view centre against the root box [-1, 1]^3 (`cWorldCache_PointBoxDistance` runs
        // for real on both sides): inside (-1.0), on the inclusive boundary (-1.0), 5.0 beyond
        // the range 1.0, and about 2.0 over one, two or three outside axes.
        let centre: [f32; 3] = match s {
            2 => [0.0, 0.0, 0.0],
            3 => [1.0, -1.0, 0.5],
            4 => [6.0, 0.0, 0.0],
            _ => match (seed / 12) % 3 {
                0 => [3.0, 0.0, 0.0],
                1 => [0.0, -2.2, 2.6],
                _ => [2.0, 2.0, 2.0],
            },
        };
        for (i, v) in centre.iter().enumerate() {
            put32(c, rec + VIEW_CENTRE + 4 * i as u32, v.to_bits());
        }
        let hull_dist = if (seed / 48) % 2 == 0 {
            0.5f32.to_bits()
        } else {
            3.0f32.to_bits()
        };
        let nearest = if (seed / 96) % 2 == 0 {
            100.0f32.to_bits()
        } else {
            1.0f32.to_bits()
        };
        put32(c, rec + VIEW_HULL_RANGE, range);
        put32(c, rec + VIEW_HULL_DIST, hull_dist);
        put32(c, rec + VIEW_NEAREST, nearest);
        let scale = if seed % 5 == 0 {
            r.edge_f32()
        } else {
            0.8f32.to_bits()
        };
        let inside_priority = if seed % 7 == 0 {
            r.edge_f32()
        } else {
            0.8f32.to_bits()
        };
        put32(c, GAME_GP.wrapping_sub(GP_PRIORITY_SCALE), scale);
        put32(c, GAME_GP.wrapping_sub(GP_INSIDE_PRIORITY), inside_priority);
        let cache = CACHE + ((seed / 12) % 4) * 0x10;
        put32(c, WC, cache);

        // Root node box.
        let axis = ((seed / 12) % 3) as u32;
        let mut min = [-1.0f32, -1.0, -1.0];
        let mut max = [1.0f32, 1.0, 1.0];
        if s == 0 {
            if (seed / 12) % 2 == 0 {
                min[axis as usize] = 4.0;
                max[axis as usize] = 5.0;
            } else {
                min[axis as usize] = -6.0;
                max[axis as usize] = -5.0;
            }
        }
        for i in 0..3u32 {
            put32(c, NODES + NODE_BOX_MIN + 4 * i, min[i as usize].to_bits());
            put32(c, NODES + NODE_BOX_MAX + 4 * i, max[i as usize].to_bits());
        }
        // Child planes: x coefficient dominates, small nonzero other lanes.
        let small = 0x3a83_126f; // 0.001f
        let left_x = if (seed >> 2) & 1 == 0 {
            1.0f32.to_bits()
        } else {
            (-1.0f32).to_bits()
        };
        let right_x = if (seed >> 3) & 1 == 0 {
            (-1.0f32).to_bits()
        } else {
            1.0f32.to_bits()
        };
        for (i, bits) in [left_x, small, small, small].iter().enumerate() {
            put32(c, NODES + NODE_LEFT_PLANE + 4 * i as u32, *bits);
        }
        for (i, bits) in [right_x, small, small, small].iter().enumerate() {
            put32(c, NODES + NODE_RIGHT_PLANE + 4 * i as u32, *bits);
        }
        let left_present = (seed & 4) != 0;
        let right_present = (seed & 8) != 0;
        put32(
            c,
            NODES + NODE_LEFT,
            if left_present { NODES + NODE_STRIDE } else { 0 },
        );
        put32(
            c,
            NODES + NODE_RIGHT,
            if right_present {
                NODES + 2 * NODE_STRIDE
            } else {
                0
            },
        );
        let hidx = ((seed / 12) % 8) as u32;
        let has_hull = s != 0 && s != 1;
        if has_hull {
            let hull = HULLS + 0x20 * hidx;
            put16(c, hull + HULL_ID, hidx as u16);
            put32(c, NODES + NODE_HULL, hull);
        } else {
            put32(c, NODES + NODE_HULL, 0);
        }
        let resident = match s {
            2 => false,
            3 => true,
            5 => false,
            6 => true,
            8 => false,
            _ => ((seed / 12) & 1) != 0,
        };
        put32(
            c,
            CFG + CFG_RESIDENT,
            if resident { 1u32 << hidx } else { 0 },
        );
        // Leaf children: overlapping boxes, no hull, no children.
        for n in 1..3u32 {
            let base = NODES + n * NODE_STRIDE;
            for i in 0..3u32 {
                put32(c, base + NODE_BOX_MIN + 4 * i, (-1.0f32).to_bits());
                put32(c, base + NODE_BOX_MAX + 4 * i, 1.0f32.to_bits());
            }
            put32(c, base + NODE_LEFT, 0);
            put32(c, base + NODE_RIGHT, 0);
            put32(c, base + NODE_HULL, 0);
        }
        // The left one asks for the hull again, and the request can move the view.
        if has_hull && seed % 3 != 0 {
            put32(c, NODES + NODE_STRIDE + NODE_HULL, HULLS + 0x20 * hidx);
        }
        put32(
            c,
            CFG + CFG_MOVED_VIEW,
            if seed % 5 < 2 { cam + 1 } else { 0 },
        );
        let loaded = match (seed / 12) % 4 {
            0 => 0u64,
            1 => 1,
            2 => 0xdead_beef_0000_0000,
            _ => 0x1_0000_0000,
        };
        c.g[A0][0] = high_bits(r, seed) | WC as u64;
        c.g[A1][0] = high_bits(r, seed / 2) | NODES as u64;
        c.g[A2][0] = high_bits(r, seed / 3) | cam as u64;
        c.g[A3][0] = loaded;
    }

    /// The typed side computes the point-box distance with the value core: the old body's call
    /// of `cWorldCache_PointBoxDistance` (the real port on both sides) is dropped from its log.
    fn view_node_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x003a_9e50 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn world_cache_streamer_update_view_node_boundary() {
        // Branches: overlap false (early on x/y/z either side); no hull; hull inside/outside;
        // resident/non-resident for both; outside nearer false; beyond range early return;
        // loaded zero/nonzero (including nonzero high word only); nearest compare both ways;
        // left/right child absent, present skipped, present recursed; recursive calls hit leaves;
        // a hull request, the node's own or its left child's, moves the view; one, two and three
        // outside axes of the real distance.
        fakes::boundary_mapped(
            old_update_view_node,
            new_update_view_node,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_a028);
                setup_view_node(c, seed, &mut r);
                maybe_stale::<Streamer>(c, &mut r, WC);
                // The fakes are read from CFG in arm()'s gate; hook arm wrote the gate.
            },
            view_node_map,
            &[],
        );
    }

    // --- Chunk resolver virtual-call entries. ------------------------------------------------

    pair_u64!(
        old_base_v05,
        new_base_v05,
        ssx3_ee::s13::f_003aa3f0__generated,
        a_c_ps2_chunk_resolve_base_v05
    );

    #[test]
    fn c_ps2_chunk_resolve_base_v05_boundary() {
        // Straight line: two chunk pointers made absolute (sign-extended); resolver v-table
        // slot +0x30/+0x34 call with whole chunk lane and signed delta.
        fakes::boundary(old_base_v05, new_base_v05, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_a3f0);
            put32(c, OBJ + RESOLVER_VTABLE, VT);
            put_slot(c, VT, 0x30, delta_for(seed, &mut r), T_VIRT);
            put32(c, CHUNK + 0x08, r.next_u32());
            put32(c, CHUNK + 0x0c, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | CHUNK as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = 0;
        });
    }

    pair_u64!(
        old_v14,
        new_v14,
        ssx3_ee::s13::f_003aa5c8__generated,
        a_ps2_chunk_resolve_v14
    );

    #[test]
    fn ps2_chunk_resolve_v14_boundary() {
        // Straight line: chunk+8 made absolute; v-table slot +0x78/+0x7c call with whole chunk
        // lane, sign-extended v-table pointer in a2 and signed delta.
        fakes::boundary(old_v14, new_v14, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_a5c8);
            put32(c, OBJ + RESOLVER_VTABLE, VT);
            put_slot(c, VT, 0x78, delta_for(seed, &mut r), T_VIRT);
            put32(c, CHUNK + 0x08, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | CHUNK as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = 0;
        });
    }

    fn setup_chunk_desc(c: &mut Cpu, seed: u32, r: &mut Rng, slots: (u32, u32)) {
        put32(c, OBJ + RESOLVER_VTABLE, VT);
        put_slot(c, VT, slots.0, delta_for(seed, r), T_VIRT);
        put_slot(c, VT, slots.1, delta_for(seed + 3, r), T_VIRT);
        let entries = F + 0x7000;
        let count = match (seed / 4) % 5 {
            0 => 0xffff_ffffu32,
            1 => 0,
            2 => 1,
            3 => 2,
            _ => 3,
        };
        put32(c, CHUNK + CHUNK_DESC_COUNT, count);
        put32(c, CHUNK + CHUNK_DESC_ENTRIES, entries);
        for i in 0..4u32 {
            let e = entries + ENTRY_STRIDE * i;
            let f4 = match (seed as u32 + i) % 4 {
                0 => 0,
                1 => r.next_u32(),
                2 => 4,
                _ => 0xffff_ffff,
            };
            let f8 = match (seed as u32 + 2 * i) % 4 {
                0 => 0,
                1 => r.next_u32(),
                2 => 8,
                _ => 0xffff_ffff,
            };
            let fc = match (seed as u32 + 3 * i) % 4 {
                0 => 0xffff_ffff,
                1 => 0,
                2 => 0x10,
                _ => r.next_u32(),
            };
            put32(c, e + ENTRY_F4, f4);
            put32(c, e + ENTRY_F8, f8);
            put32(c, e + ENTRY_FC, fc);
        }
        c.g[A0][0] = high_bits(r, seed) | OBJ as u64;
        c.g[A1][0] = high_bits(r, seed / 2) | CHUNK as u64;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    pair_u64!(
        old_v06,
        new_v06,
        ssx3_ee::s13::f_003aa438__generated,
        a_c_ps2_chunk_resolve_v06
    );

    #[test]
    fn c_ps2_chunk_resolve_v06_boundary() {
        // Branches: count <= 0 (0, -1) and 1..3; per entry f4 zero/nonzero, fc -1/normal,
        // f8 zero/nonzero; virtual calls at +0x38/+0x3c and +0x58/+0x5c.
        fakes::boundary(old_v06, new_v06, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_a438);
            setup_chunk_desc(c, seed, &mut r, (0x38, 0x58));
        });
    }

    pair_u64!(
        old_v15,
        new_v15,
        ssx3_ee::s13::f_003aa608__generated,
        a_c_ps2_chunk_resolve_v15
    );

    #[test]
    fn c_ps2_chunk_resolve_v15_boundary() {
        // Branches: count <= 0 (0, -1) and 1..3; per entry f4 zero/nonzero, fc -1/normal,
        // f8 zero/nonzero; virtual calls at +0x80/+0x84 (a2 zero) and +0x58/+0x5c.
        fakes::boundary(old_v15, new_v15, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_a608);
            setup_chunk_desc(c, seed, &mut r, (0x80, 0x58));
        });
    }

    fn setup_chunk_reloc(c: &mut Cpu, seed: u32, r: &mut Rng, slot: u32) {
        put32(c, OBJ + RESOLVER_VTABLE, VT);
        put_slot(c, VT, slot, delta_for(seed, r), T_VIRT);
        let old_tbl = F + 0x4200;
        let base_low = match seed % 4 {
            0 => 0u32,
            1 => 0x10,
            2 => 0xffff_fff0,
            _ => 0x20,
        };
        let base = (full64(r) & 0xffff_ffff_0000_0000) | base_low as u64;
        let new_tbl = old_tbl.wrapping_add(base_low);
        let count = match (seed / 4) % 6 {
            0 => 0xffff_ffffu32,
            1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            _ => 4,
        };
        put32(c, CHUNK + RELOC_CHUNK_COUNT, count);
        put32(c, CHUNK + RELOC_CHUNK_TABLE, old_tbl);
        for i in 0..4u32 {
            put32(c, new_tbl.wrapping_add(4 * i), r.next_u32());
        }
        c.g[A0][0] = high_bits(r, seed) | OBJ as u64;
        c.g[A1][0] = high_bits(r, seed / 2) | CHUNK as u64;
        c.g[A2][0] = base;
        c.g[A3][0] = 0;
    }

    pair_u64!(
        old_v07,
        new_v07,
        ssx3_ee::s13::f_003aa520__generated,
        a_cps2_chunk_resolve_v07
    );

    #[test]
    fn cps2_chunk_resolve_v07_boundary() {
        // Branches: count <= 0 (0, -1) and 1..4; base low 0/+0x10/-0x10/+0x20 with high word;
        // slot 0x40 call per table entry; chunk+0x20 always rewritten.
        fakes::boundary(old_v07, new_v07, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_a520);
            setup_chunk_reloc(c, seed, &mut r, SLOT_07);
        });
    }

    pair_u64!(
        old_v11,
        new_v11,
        ssx3_ee::s13::f_003aa830__generated,
        a_cps2_chunk_resolve_v11
    );

    #[test]
    fn cps2_chunk_resolve_v11_boundary() {
        // Branches: count <= 0 (0, -1) and 1..4; base low 0/+0x10/-0x10/+0x20 with high word;
        // slot 0x60 call per table entry; chunk+0x20 always rewritten.
        fakes::boundary(old_v11, new_v11, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_a830);
            setup_chunk_reloc(c, seed, &mut r, SLOT_11);
        });
    }

    // --- cPS2ChunkResolve hash lookups and leaf helpers. ------------------------------------

    pair_u64!(
        old_v16,
        new_v16,
        ssx3_ee::s13::f_003aa6e8__generated,
        a_cps2_chunk_resolve_v16
    );

    #[test]
    fn cps2_chunk_resolve_v16_boundary() {
        // Straight line: node+0x20 becomes its own address (wrapping 32-bit add).
        fakes::boundary_mapped(
            old_v16,
            new_v16,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_a6e8);
                put32(c, OBJ + NODE_RESOLVE_F20, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn build_lookup(c: &mut Cpu, this: u32, section_off: u32, h: u32, word: u32) {
        let p1 = AUX;
        let p2 = AUX + 0x20;
        let table = AUX + 0x40;
        let section = AUX + 0x80;
        let target = AUX + 0x200;
        put32(c, this, p1);
        put32(c, p1, p2);
        hold_live::<World>(c, p1);
        put32(c, p2 + RESOLVER_VTABLE, table);
        let low = h & 0xff;
        let idx = h >> 8;
        let offset = idx.wrapping_shl(2);
        let array_ptr = target.wrapping_sub(offset);
        put32(c, table.wrapping_add(low.wrapping_mul(4)), section);
        put32(c, section.wrapping_add(section_off), array_ptr);
        put32(c, target, word);
    }

    pair_u64!(
        old_v17,
        new_v17,
        ssx3_ee::s13::f_003aa700__generated,
        a_cps2_chunk_resolve_v17
    );

    #[test]
    fn cps2_chunk_resolve_v17_boundary() {
        // Branches: missing section; section with word index zero/normal/high-bit; result
        // zero or shifted index; clears node+0x84.
        fakes::boundary_mapped(
            old_v17,
            new_v17,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_a700);
                let low = (seed % 8) as u32;
                let idx = match (seed / 8) % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x800000,
                    _ => 0x12345,
                };
                let h = (idx << 8) | low;
                let word = match seed % 6 {
                    0 => 0,
                    1 => 0x0000_0100,
                    2 => 0x0000_01ff,
                    3 => 0xff00_0000,
                    4 => 0x8000_0123,
                    _ => r.next_u32(),
                };
                if seed % 9 == 0 {
                    // Missing section entry.
                    build_lookup(c, OBJ, SECTION_HASH_24, h, word);
                    put32(c, AUX + 0x40 + low * 4, 0);
                } else {
                    build_lookup(c, OBJ, SECTION_HASH_24, h, word);
                }
                put32(c, OBJ + NODE_RESOLVE_HASH, h);
                put32(c, OBJ + NODE_RESOLVE_CLEAR_84, r.next_u32() | 1);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | OBJ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_v09,
        new_v09,
        ssx3_ee::s13::f_003aa758__generated,
        a_cps2_chunk_resolve_v09
    );

    #[test]
    fn cps2_chunk_resolve_v09_boundary() {
        // Branches: node+0x10 == -1 whole (lw sign-extended) stores 0; otherwise node+0x14.
        fakes::boundary_mapped(
            old_v09,
            new_v09,
            56,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_a758);
                let value = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 0x8000_0000,
                    3 => 0xffff_fffe,
                    4 => 0x10,
                    _ => r.next_u32(),
                };
                put32(c, OBJ + NODE_RESOLVE_F10, value);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_v10,
        new_v10,
        ssx3_ee::s13::f_003aa780__generated,
        a_cps2_chunk_resolve_v10
    );

    #[test]
    fn cps2_chunk_resolve_v10_boundary() {
        // Branches: n negative (including non-canonical high word), zero and 1..3; per array
        // count negative/zero/positive; per hash missing section / result zero / normal /
        // high-bit index; data advances by its own count*4+4.
        fakes::boundary_mapped(
            old_v10,
            new_v10,
            144,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_a780);
                let arrays = F + 0x9000;
                let table = AUX + 0x40;
                let p1 = AUX;
                let p2 = AUX + 0x20;
                put32(c, OBJ, p1);
                put32(c, p1, p2);
                hold_live::<World>(c, p1);
                put32(c, p2 + RESOLVER_VTABLE, table);
                let n_sel = (seed / 16) % 7;
                let n: i64 = match n_sel {
                    0 => -1,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 1,
                    _ => -0x1_0000_0001i64,
                };
                let mut data_addr = arrays;
                let outer_count = if n > 0 { n } else { 0 };
                for g in 0..outer_count {
                    let count: i32 = if outer_count == 1 {
                        match (seed + 3) % 5 {
                            0 => -1,
                            1 => -2,
                            2 => 0,
                            3 => 1,
                            _ => 2,
                        }
                    } else {
                        match (seed as i64 + 7 * g) % 4 {
                            0 => 0,
                            1 => 1,
                            2 => 2,
                            _ => 3,
                        }
                    };
                    put32(c, data_addr, count as u32);
                    if count > 0 {
                        for j in 0..count as u32 {
                            let low = (seed as u32 + g as u32 + j) % 16;
                            let special = (seed as u32 + g as u32 + j) % 5 == 0;
                            let idx = if special {
                                0x800000u32
                            } else {
                                1 + ((seed / 5 + j) % 3)
                            };
                            let h = (idx << 8) | low;
                            let section = AUX + 0x100 + 0x20 * low;
                            let target = F + 0xa000 + 4 * low;
                            let offset = idx.wrapping_shl(2);
                            let array_ptr = target.wrapping_sub(offset);
                            let word = match (seed as u32 + g as u32 * 3 + j) % 7 {
                                0 => 0,
                                1 => 0x0000_0100,
                                2 => 0xff00_0000,
                                3 => 0x8000_0123,
                                4 => 0x0000_00ff,
                                5 => 0x0001_0000,
                                _ => r.next_u32(),
                            };
                            if (seed as u32 + g as u32 + 2 * j) % 11 != 0 {
                                put32(c, table.wrapping_add(low * 4), section);
                                put32(c, section.wrapping_add(SECTION_HASH_04), array_ptr);
                                put32(c, target, word);
                            } else {
                                put32(c, table.wrapping_add(low * 4), 0);
                            }
                            put32(c, data_addr + 4 + 4 * j, h);
                        }
                    }
                    let step = (count as u32).wrapping_shl(2).wrapping_add(4);
                    data_addr = data_addr.wrapping_add(step);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = n as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | arrays as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_v12,
        new_v12,
        ssx3_ee::s13::f_003aa8d8__generated,
        a_cps2_chunk_resolve_v12
    );

    #[test]
    fn cps2_chunk_resolve_v12_boundary() {
        // Straight line: node+4 += v (32-bit wrapping).
        fakes::boundary_mapped(
            old_v12,
            new_v12,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_a8d8);
                put32(c, OBJ + NODE_RESOLVE_F4, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A2][0] = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                } as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_base_v13,
        new_base_v13,
        ssx3_ee::s13::f_003aa8f0__generated,
        a_cps2_chunk_resolve_base_v13
    );

    #[test]
    fn cps2_chunk_resolve_base_v13_boundary() {
        // Branches: missing section; word index zero/normal/high-bit; resolved structure read
        // at resolved+0xc (including address 0xc when the lookup is empty); clears node+0x8c.
        fakes::boundary_mapped(
            old_base_v13,
            new_base_v13,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_a8f0);
                let low = (seed % 8) as u32;
                let idx = match (seed / 8) % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x800000,
                    _ => 0x12345,
                };
                let h = (idx << 8) | low;
                let out_addr = F + 0xb000;
                let out_word = r.next_u32();
                put32(c, out_addr, out_word);
                put32(c, 0x0c, r.next_u32());
                let zero_resolved = (seed / 32) % 2 == 0;
                let word = if zero_resolved {
                    r.next_u32() & 0xff
                } else {
                    let idx2 = (out_addr.wrapping_sub(0x0c)) >> 2;
                    (idx2 << 8) | (r.next_u32() & 0xff)
                };
                build_lookup(c, OBJ, SECTION_HASH_14, h, word);
                if seed % 11 == 0 {
                    put32(c, AUX + 0x40 + low * 4, 0);
                }
                put32(c, OBJ + NODE_RESOLVE_ID, h);
                put32(c, OBJ + NODE_RESOLVE_CLEAR_8C, r.next_u32() | 1);
                put32(c, OBJ + NODE_RESOLVE_VALUE_94, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | OBJ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_v18,
        new_v18,
        ssx3_ee::s13::f_003aa960__generated,
        a_cps2_chunk_resolve_v18
    );

    #[test]
    fn cps2_chunk_resolve_v18_boundary() {
        // Branches: count -1/0 (only list+0x24 written) and 1,2,3,5; per node prev/next -1 and
        // present indices including wrap; owner pointer written.
        fakes::boundary_mapped(
            old_v18,
            new_v18,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_a960);
                let list = LIST;
                let count = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => 5,
                };
                put32(c, list + 0x20, count);
                put32(c, list + 0x24, r.next_u32());
                let n = if count as i32 > 0 { count as i32 } else { 0 };
                for i in 0..n as u32 {
                    let node = list + 0x30 + 0x90 * i;
                    let prev = match (seed as u32 + i) % 4 {
                        0 => 0xffff_ffff,
                        1 => 0,
                        2 => i + 1,
                        _ => r.next_u32(),
                    };
                    let next = match (seed as u32 + 2 * i) % 4 {
                        0 => 0xffff_ffff,
                        1 => i,
                        2 => 0x7fff_ffff,
                        _ => r.next_u32(),
                    };
                    put32(c, node + 0x60, prev);
                    put32(c, node + 0x64, next);
                    put32(c, node + 0x68, r.next_u32() | 1);
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | list as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Halo / light helpers and resolver lifetime. ----------------------------------------

    pair_u64!(
        old_v20,
        new_v20,
        ssx3_ee::s13::f_003aabd8__generated,
        a_cps2_chunk_resolve_v20
    );

    #[test]
    fn cps2_chunk_resolve_v20_boundary() {
        // Branches: flags & 0x70 values 0..0x70; edge float extent/centre values; PS2 add.s and
        // sub.s bounds; clears +0x40/+0x44.
        fakes::boundary(old_v20, new_v20, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_abd8);
            let flags = (((seed % 8) as u32) << 4) | (r.next_u32() & !0x70);
            put32(c, OBJ + OBJ_FLAGS, flags);
            for off in [OBJ_POS, OBJ_POS_Y, OBJ_POS_Z] {
                let bits = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(10.0)
                };
                put32(c, OBJ + off, bits);
            }
            put32(c, OBJ + OBJ_CLEAR_40, r.next_u32() | 1);
            put32(c, OBJ + OBJ_CLEAR_44, r.next_u32() | 1);
            let extent = if seed % 5 == 0 {
                r.edge_f32()
            } else {
                r.f32(4.0)
            };
            put32(c, CFG + CFG_HOOK_F0, extent);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    pair_u64!(
        old_v21,
        new_v21,
        ssx3_ee::s13::f_003aac50__generated,
        a_cps2_chunk_resolve_v21
    );

    #[test]
    fn cps2_chunk_resolve_v21_boundary() {
        // Branches: flagged 0x100; state <= 0, 1, 2, >= 3; clamp compare false/true/NaN order;
        // loads the 5000.0f limit from gp-0x23b8.
        fakes::boundary_mapped(
            old_v21,
            new_v21,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_ac50);
                let flags = if seed % 6 == 0 { 0x100 } else { 0 };
                put32(c, OBJ + OBJ_FLAGS, flags | (r.next_u32() & !0x100));
                let state = match (seed / 6) % 7 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 0x8000_0000,
                    _ => 4,
                };
                put32(c, OBJ + OBJ_STATE, state);
                let value = match seed % 7 {
                    0 => 0x459c_3fffu32,
                    1 => 0x459c_4000,
                    2 => 0x459c_4001,
                    3 => 0x7fc0_0000,
                    4 => 0x0000_0000,
                    5 => 0x8000_0000,
                    _ => r.edge_f32(),
                };
                put32(c, OBJ + OBJ_VALUE, value);
                put32(c, GAME_GP.wrapping_sub(GP_CLAMP_5000), 0x459c_4000);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_v22,
        new_v22,
        ssx3_ee::s13::f_003aaca8__generated,
        a_cps2_chunk_resolve_v22
    );

    #[test]
    fn cps2_chunk_resolve_v22_boundary() {
        // Branches: flagged 0x100; state signed < 3 and > 0 (1/2 true, 0/negative/3+ false).
        fakes::boundary_mapped(
            old_v22,
            new_v22,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_aca8);
                let flags = if seed % 6 == 0 { 0x100 } else { 0 };
                put32(c, OBJ + OBJ_FLAGS, flags | (r.next_u32() & !0x100));
                let state = match (seed / 6) % 8 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 0x8000_0000,
                    6 => 4,
                    _ => r.next_u32(),
                };
                put32(c, OBJ + OBJ_STATE, state);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_create,
        new_create,
        ssx3_ee::s13::f_003aad98__generated,
        a_c_ps2_chunk_resolve_create
    );

    #[test]
    fn c_ps2_chunk_resolve_create_boundary() {
        // Alloc answer with non-canonical high words; ctor no-op; v-table store at alloc+8 and
        // whole allocation pointer returned.
        fakes::boundary(old_create, new_create, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_ad98);
            let alloc = high_bits(&mut r, seed) | (F + 0xc000) as u64;
            put64(c, CFG + CFG_ALLOC_RET, alloc);
            put32(c, (alloc as u32) + 0x08, r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair_u64!(
        old_dtor,
        new_dtor,
        ssx3_ee::s13::f_003aade8__generated,
        a_c_ps2_chunk_resolve_dtor
    );

    #[test]
    fn c_ps2_chunk_resolve_dtor_boundary() {
        // Branches: flags bit0 clear (v-table 0x495150, no free) and set (free call, final v0
        // from the delete callee); non-canonical self lane; two v-table stores at self+8.
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_ade8);
            let this = high_bits(&mut r, seed) | OBJ as u64;
            let flags = match seed % 5 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 0xdead_beef_0000_0001,
                _ => 0x1_0000_0000,
            };
            put32(c, OBJ + 0x08, r.next_u32());
            c.g[A0][0] = this;
            c.g[A1][0] = flags;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    pair_u64!(
        old_init,
        new_init,
        ssx3_ee::s13::f_003aae40__generated,
        a_cps2_chunk_resolve_init
    );

    #[test]
    fn cps2_chunk_resolve_init_boundary() {
        // Straight line: world from gp+0x16c8; count store; section count sign-extended
        // halfword; v0 is the sign-extended world word.
        fakes::boundary_mapped(
            old_init,
            new_init,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_ae40);
                let world = F + 0x7000;
                let p = F + 0x7100;
                let v = F + 0x7200;
                put32(c, GAME_GP.wrapping_add(GP_WORLD), world);
                put32(c, world, p);
                hold_live::<World>(c, world);
                put32(c, p, v);
                let short = match seed % 6 {
                    0 => 0u16,
                    1 => 1,
                    2 => 0x1234,
                    3 => 0x8000,
                    4 => 0xffff,
                    _ => r.next_u32() as u16,
                };
                put16(c, v + WORLD_SECTION_COUNT, short);
                put32(c, OBJ + INIT_WORLD, r.next_u32());
                put32(c, OBJ + RESOLVER_COUNT, r.next_u32());
                put32(c, OBJ + RESOLVER_SECTION_COUNT, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = (full64(&mut r) & 0xffff_ffff_0000_0000) | r.next_u32() as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<SectionCache>(c, &mut r, p);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
