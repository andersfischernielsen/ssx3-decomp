//! `worldcache_2` (world), native (`docs/plans/single-loop.md`, cluster n30,
//! list `list-n30-world-worldcache-2`): the hull-page LRU, the view clearance getters, the
//! streamer node-hull check and the resource allocate / resolve / release paths.
//!
//! The cache, its streamer and its reader are typed ([`ssx3_game_base::section_cache`]); the hull
//! slots, section states, banks, load lists and reference byte arrays stay in guest RAM at their
//! original layouts (named offsets below). Calls into code that is still register-level go through
//! `call_full` by address with whole 64-bit argument lanes (same-unit calls included, so the call
//! logs match the generated bodies').
//!
//! Floats: the hull priority comparison and the clearance `- 0.5` / `> 0.0` test go through
//! [`FpuF32`] (PS2 scalar comparison and arithmetic); the 0.5 constant is the literal
//! `0x3f00_0000` the old body builds in `AT`/`f2`. All other values are raw 32-bit words.
//!
//! `cWorldCache_StreamerUpdate` (0x003a9258) is native: the node-hull check's in/out `ok` flag is
//! a Rust `bool` ([`world_cache_streamer_are_node_hulls_free_value`], an iterative walk of the same
//! tree making the same `cWorldCache_IsHullFree` calls; the adapter of the register entry point
//! keeps its by-address recursion).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU
//! register leftovers (`f0`, `f20`), stale argument registers a callee does not read, and
//! event delivery in loops (the 60 Hz boundary fixtures never make an event due). Kernel
//! services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4};
use crate::worldcache::{
    SlotWord, hull_page, lend_sb, lend_sh, lend_sw, peek_lbu, peek_lh, peek_lhu, peek_lw, slot_get,
    slot_set,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::section_cache::{
    FILE_SECTION_SIZE, MAX_SECTIONS, SECTION_STATE_SIZE, SECTION_STATES, SectionCache,
    StreamReader, StreamView, Streamer, stream_reader, streamer, streamer_mut,
};
#[cfg(test)]
use ssx3_game_base::section_cache::{HULL_SLOT_SIZE, HULL_SLOTS};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const ARE_NODE_HULLS_FREE: u32 = 0x003a_95c0;
const CREATE_SECTION_TABLE: u32 = 0x003a_81a8;
const REQUEST_HULL: u32 = 0x003a_8448;
const SET_HULL_PINNED: u32 = 0x003a_84f8;
const IS_HULL_RESIDENT: u32 = 0x003a_8618;
const EXPIRE_HULL: u32 = 0x003a_84c8;
const RELEASE_NODE_HULLS: u32 = 0x003a_9558;
const FREE_SECTION_TABLE: u32 = 0x003a_8230;
const RESET_LIGHTS: u32 = 0x003a_d1a8;
const STRNCMP: u32 = 0x0041_6b18;
const IS_HULL_FREE: u32 = 0x003a_8638;
const STREAMER_UPDATE_VIEW: u32 = 0x003a_9d60;
const FREE_HULL_PAGE: u32 = 0x003a_8528;
const STREAMER_GET_HULL: u32 = 0x003a_9a98;
const HULL_PAGE_CTOR: u32 = 0x003a_7bd8;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const QUEUE_READ: u32 = 0x003a_6f88;
const SECTION_ALLOCATOR_ALLOC: u32 = 0x003a_7878;
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Shared layouts. ---------------------------------------------------------------------------

/// A gcc 2.9x vtable slot has its signed `this` delta at `slot` and its function pointer at
/// `slot + 4`.
const SLOT_FN: u32 = 4;

/// Frame/clock and camera globals reached from `gp`.
const GP_FRAME_CLOCK: u32 = 0x2a74;
const GP_LENS_CAMERA: u32 = 0x2a90;
const FRAME_CLOCK_FRAME: u32 = 0x1c;
const CAM_PROJECTOR_VT: u32 = 0x10d8;
const VT_FRAME: u32 = 0x390;

// --- Node hull-check layout. -------------------------------------------------------------------

const NODE_LEFT: u32 = 0x50;
const NODE_RIGHT: u32 = 0x54;
const NODE_HULL_REF: u32 = 0x58;
const HULL_REF_ID: u32 = 2;

// --- View clearance records. -------------------------------------------------------------------

const HALF_BITS: u32 = 0x3f00_0000;

// --- World cache hull slots, in guest RAM. -----------------------------------------------------

#[cfg(test)]
const SLOT_STATE: u32 = 0x0;
#[cfg(test)]
const SLOT_LOCKED: u32 = 0x4;
#[cfg(test)]
const SLOT_PAGE: u32 = 0x8;
#[cfg(test)]
const SLOT_PRIORITY: u32 = 0xc;
#[cfg(test)]
const SLOT_TIME: u32 = 0x10;
#[cfg(test)]
const SLOT_STAMP: u32 = 0x14;

const HULL_WANTED: u64 = 1;
const HULL_LOADED: u64 = 2;
const HULL_EXPIRING: u64 = 3;
const HULL_FREEING: u64 = 4;
const HULL_FREE_FRAMES: i64 = 5;

const HULL_PAGE_SIZE: u64 = 0x10;
const HULL_PAGE_TAG: u32 = 0x0049_4e88;
const HULL_PAGE_FLAGS: u64 = 0x2000_0000;

// --- Resource cache, banks and load lists. -----------------------------------------------------

#[cfg(test)]
const CACHE_SLOT_LISTS: u32 = 0x3f8;
const SECTION_ALLOCATOR: u32 = 0x3c;
const BANK_TYPES: u32 = 0x4;
#[cfg(test)]
const LIST_COUNT: u32 = 0x8;
#[cfg(test)]
const LIST_ITEMS: u32 = 0xc;
const GLOBAL_BANK: u64 = 0xff;
const NAME_SHAREDMEM: u32 = 0x0049_4d40;
const NAME_AIPATH: u32 = 0x0049_4e98;
const ALLOC_STREAM_FLAGS: u64 = 0x4500_0000;
const ALLOC_SHARED_FLAGS: u64 = 0x2200_0000;

// --- Resolve / release. ------------------------------------------------------------------------

#[cfg(test)]
const WC_GROUPS: u32 = 0x3f8;
const WC_NO_HANDLE_GP: u32 = 0x16e0;
const LOADER_RESOLVE_SLOT: u32 = 0x18;

const OWNER_RELEASE_SLOT: u32 = 0x20;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    peek_lw(c, a) as u32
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

/// Read a gcc 2.9x vtable slot `{i16 delta; i16; u32 fn}` at `vt + off` and return the adjusted
/// `this = sx(obj + delta)` and the function pointer.
fn vtable_slot(c: &mut Cpu, vt: u32, off: u32, obj: u32) -> (u64, u32) {
    let delta = peek_lh(c, vt.wrapping_add(off)) as u32;
    let target = rd32(c, vt.wrapping_add(off + SLOT_FN));
    (sx(obj.wrapping_add(delta)), target)
}

/// The resource table of a section, or the one of the resources that belong to none.
fn section_table(c: &mut Cpu, shared: u32, tables: u32, section: u64) -> u32 {
    if section == GLOBAL_BANK {
        return shared;
    }
    rd32(c, (section as u32).wrapping_shl(2).wrapping_add(tables))
}

/// Append `{type, key & 0xff, guid}` to the hull page's entry buffer and count it
/// (`cHullPage::addEntry`, inline in the C++).
fn append_page_entry(c: &mut Cpu, page: u32, ty: u64, key: u64, guid: u64) {
    let p = hull_page(c, page);
    let at = p.next_entry_addr();
    p.current = p.current.wrapping_add(1);
    lend_sb(c, at, ty);
    lend_sb(c, at.wrapping_add(1), key);
    lend_sh(c, at.wrapping_add(2), guid);
}

/// The render frame number from the camera's `GetFrame` virtual slot (`vt + 0x390`).
fn camera_frame(c: &mut Cpu) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let cam = peek_lw(c, gp.wrapping_add(GP_LENS_CAMERA)) as u32;
    let vt = peek_lw(c, cam.wrapping_add(CAM_PROJECTOR_VT)) as u32;
    let (this, target) = vtable_slot(c, vt, VT_FRAME, cam);
    let v = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(v as u32)
}

// --- Streamer node hull check. -----------------------------------------------------------------

/// `void cWorldCache_StreamerAreNodeHullsFree(cWorldView* self, Node* node, int* ok)`
/// (0x3a95c0): while `*ok` stays set, check the node's referenced hull is free and recurse into
/// its left then right child; a busy hull clears `*ok`.
pub fn world_cache_streamer_are_node_hulls_free(
    c: &mut Cpu,
    streamer_full: u64,
    node_full: u64,
    ok_full: u64,
) -> R<()> {
    let streamer = streamer_full as u32;
    let node = node_full as u32;
    let ok = ok_full as u32;
    if rd32(c, ok) == 0 {
        return Ok(());
    }
    let hull_ref = c.lw(node.wrapping_add(NODE_HULL_REF));
    let child = if hull_ref == 0 {
        c.lw(node.wrapping_add(NODE_LEFT))
    } else {
        let hull_id = c.lhu((hull_ref as u32).wrapping_add(HULL_REF_ID));
        let cache = sx(c.read_object::<Streamer, _>(streamer, |s| s.cache));
        call_full(c, IS_HULL_FREE, [cache, hull_id, 0, 0, 0, 0, 0, 0])?;
        if c.g[V0][0] == 0 {
            c.sw(ok, 0);
            return Ok(());
        }
        c.lw(node.wrapping_add(NODE_LEFT))
    };
    if child != 0 {
        call_full(
            c,
            ARE_NODE_HULLS_FREE,
            [sx(streamer), child, ok_full, 0, 0, 0, 0, 0],
        )?;
    }
    let right = c.lw(node.wrapping_add(NODE_RIGHT));
    if right != 0 && rd32(c, ok) != 0 {
        call_full(
            c,
            ARE_NODE_HULLS_FREE,
            [sx(streamer), right, ok_full, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// [`world_cache_streamer_are_node_hulls_free`] with the `ok` flag as a value: `true` when every
/// hull referenced by the node tree below `node` is free (`cWorldCache_IsHullFree` per referenced
/// hull, preorder, the right child skipped once a busy hull is found). Iterative, with the
/// siblings re-read after the preceding subtree, as the register-level recursion does.
pub fn world_cache_streamer_are_node_hulls_free_value(
    c: &mut Cpu,
    streamer_full: u64,
    node_full: u64,
) -> R<bool> {
    let streamer = streamer_full as u32;
    let mut ok = true;
    // (node, whether its left subtree is done).
    let mut stack: Vec<(u32, bool)> = vec![(node_full as u32, false)];
    while let Some((node, left_done)) = stack.pop() {
        if !ok {
            break;
        }
        if left_done {
            let right = c.lw(node.wrapping_add(NODE_RIGHT));
            if right != 0 {
                stack.push((right as u32, false));
            }
            continue;
        }
        let hull_ref = c.lw(node.wrapping_add(NODE_HULL_REF));
        if hull_ref != 0 {
            let hull_id = c.lhu((hull_ref as u32).wrapping_add(HULL_REF_ID));
            let cache = sx(c.read_object::<Streamer, _>(streamer, |s| s.cache));
            call_full(c, IS_HULL_FREE, [cache, hull_id, 0, 0, 0, 0, 0, 0])?;
            if c.g[V0][0] == 0 {
                ok = false;
                break;
            }
        }
        let left = c.lw(node.wrapping_add(NODE_LEFT));
        stack.push((node, true));
        if left != 0 {
            stack.push((left as u32, false));
        }
    }
    Ok(ok)
}

// --- cWorldCache_StreamerUpdate (0x003a9258). --------------------------------------------------

const INFO_COUNT: u32 = 0x8;
const SECTION_ID: u32 = 0x18;
const SECTION_TREE: u32 = 0x1c;
const GP_RENDER: u32 = 0x2a90;
const RENDER_IFACE: u32 = 0x10d8;
const RENDER_SECTION_LOADED_SLOT: u32 = 0x330;
const SKY_NAMES: [u32; 5] = [
    0x004a_47e8,
    0x004a_47f0,
    0x004a_47f8,
    0x004a_4800,
    0x004a_4808,
];
const UPDATE_SECTIONS_HEAD: u32 = 0x003a_92a0;
const UPDATE_VIEWS_HEAD: u32 = 0x003a_9520;

const SECTION_UNUSED: u64 = 0;
const SECTION_NEW: u64 = 1;
const SECTION_REQUESTED: u64 = 2;
const SECTION_UNLOADING: u64 = 3;
const SECTION_WAITING_FREE: u64 = 4;
const SECTION_RESIDENT: u64 = 5;
const SECTION_ACTIVE: u64 = 6;

/// The section's record in the file, and the cache. Read again after every call.
fn section_record(c: &mut Cpu, streamer: u32, section: u32) -> (u32, u64) {
    let (sections, cache) = c.read_object::<Streamer, _>(streamer, |s| (s.sections, s.cache));
    let record = sections.wrapping_add(section.wrapping_mul(FILE_SECTION_SIZE));
    (record, sx(cache))
}

/// Whether the section is one of the five skies (`ASKY` to `ESKY`).
fn is_sky(c: &mut Cpu, streamer: u32, section: u32) -> R<bool> {
    for name in SKY_NAMES {
        let (record, _) = section_record(c, streamer, section);
        if call_full(c, STRNCMP, [sx(record), sx(name), 4, 0, 0, 0, 0, 0])? == 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The state of section `i` of the streamer at `st`. The numbers come from the section file and
/// the original doesn't check them: one past the states is read from the words after them.
fn section_state_of(c: &mut Cpu, st: u32, i: u32) -> u32 {
    if i < MAX_SECTIONS {
        return c.read_object::<Streamer, _>(st, |s| s.section_states[i as usize].state);
    }
    let at = state_address(st, i);
    c.peek_span(at, 4, |c| c.bus.read32(at))
}

/// The priority of section `i`, as its bits.
fn section_priority_bits(c: &mut Cpu, st: u32, i: u32) -> u32 {
    if i < MAX_SECTIONS {
        return c
            .read_object::<Streamer, _>(st, |s| s.section_states[i as usize].priority.to_bits());
    }
    let at = state_address(st, i).wrapping_add(4);
    c.peek_span(at, 4, |c| c.bus.read32(at))
}

/// Change the state of section `i`, as [`section_state_of`] reads it.
fn set_section_state(c: &mut Cpu, st: u32, i: u32, state: u64) {
    if i < MAX_SECTIONS {
        c.with_view::<Streamer, _>(st, |s| s.section_states[i as usize].state = state as u32);
        return;
    }
    let at = state_address(st, i);
    c.lend_span(at, 4, |c| c.sw(at, state));
}

fn state_address(st: u32, i: u32) -> u32 {
    st.wrapping_add(SECTION_STATES)
        .wrapping_add(i.wrapping_mul(SECTION_STATE_SIZE))
}

/// Take a section that is being loaded or unloaded one step on.
fn step_section(c: &mut Cpu, this_full: u64, i: u32, state: u64) -> R<()> {
    let this = this_full as u32;
    match state {
        SECTION_NEW => {
            // The skies' data comes from the first of the world's memory pools.
            let pool = if is_sky(c, this, i)? { 0 } else { 2 };
            let (_, cache) = section_record(c, this, i);
            call_full(c, CREATE_SECTION_TABLE, [cache, sx(i), pool, 0, 0, 0, 0, 0])?;
            let (record, cache) = section_record(c, this, i);
            let priority = section_priority_bits(c, this, i);
            let id = peek_lw(c, record.wrapping_add(SECTION_ID));
            c.f[12] = priority;
            call_full(c, REQUEST_HULL, [cache, id, 0, 0, 0, 0, 0, 0])?;
            let (record, cache) = section_record(c, this, i);
            let id = peek_lw(c, record.wrapping_add(SECTION_ID));
            call_full(c, SET_HULL_PINNED, [cache, id, 1, 0, 0, 0, 0, 0])?;
            set_section_state(c, this, i, SECTION_REQUESTED);
        }
        SECTION_REQUESTED => {
            let (record, cache) = section_record(c, this, i);
            let id = peek_lw(c, record.wrapping_add(SECTION_ID));
            let resident = call_full(c, IS_HULL_RESIDENT, [cache, id, 0, 0, 0, 0, 0, 0])?;
            if resident != 0 {
                set_section_state(c, this, i, SECTION_RESIDENT);
                let gp = c.g[GP][0] as u32;
                let render = peek_lw(c, gp.wrapping_add(GP_RENDER)) as u32;
                let vt = peek_lw(c, render.wrapping_add(RENDER_IFACE)) as u32;
                let (this_adj, target) = vtable_slot(c, vt, RENDER_SECTION_LOADED_SLOT, render);
                call_full(c, target, [this_adj, sx(i), 0, 0, 0, 0, 0, 0])?;
            }
        }
        SECTION_UNLOADING => {
            let (record, cache) = section_record(c, this, i);
            let id = peek_lw(c, record.wrapping_add(SECTION_ID));
            call_full(c, EXPIRE_HULL, [cache, id, 0, 0, 0, 0, 0, 0])?;
            let (record, _) = section_record(c, this, i);
            let tree = peek_lw(c, record.wrapping_add(SECTION_TREE));
            call_full(c, RELEASE_NODE_HULLS, [this_full, tree, 0, 0, 0, 0, 0, 0])?;
            set_section_state(c, this, i, SECTION_WAITING_FREE);
        }
        SECTION_WAITING_FREE => {
            let (record, cache) = section_record(c, this, i);
            let id = peek_lw(c, record.wrapping_add(SECTION_ID));
            let free = call_full(c, IS_HULL_FREE, [cache, id, 0, 0, 0, 0, 0, 0])?;
            if free != 0 {
                let (record, _) = section_record(c, this, i);
                let tree = peek_lw(c, record.wrapping_add(SECTION_TREE));
                if world_cache_streamer_are_node_hulls_free_value(c, this_full, tree)? {
                    set_section_state(c, this, i, SECTION_UNUSED);
                    let (_, cache) = section_record(c, this, i);
                    call_full(c, FREE_SECTION_TABLE, [cache, sx(i), 0, 0, 0, 0, 0, 0])?;
                    call_full(c, RESET_LIGHTS, [0; 8])?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// `void cWorldCache_StreamerUpdate(cWorldView* self)` (0x3a9258, C++ `cWorldView::update`): with
/// a section file, count the sections that are loaded and those of them that are on, and step
/// every section state (`+0x14`, 8-byte entries: state, priority): 1 creates the section
/// table (type 0 for a section named `ASKY`..`ESKY`, else 2), requests and pins the hull and
/// moves to 2; 2 waits for the hull, then tells the renderer (slot `+0x330` of
/// `gp+0x2a90 -> +0x10d8`) and moves to 5; 3 expires the hull and releases the node hulls and
/// moves to 4; 4 waits for the node hulls to be free, then clears the state, frees the section
/// table and resets the lights; 5 and 6 count. Then update both views. Answers the last callee's
/// `v0` (0 when there is no file).
pub fn world_cache_streamer_update(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let mut file = c.read_object::<Streamer, _>(this, |s| s.file);
    if file == 0 {
        return Ok(0);
    }
    let s = streamer_mut(c, this);
    s.loaded_sections = 0;
    s.active_sections = 0;
    if rd32(c, file.wrapping_add(INFO_COUNT)) != 0 {
        let mut i: u32 = 0;
        loop {
            match section_state_of(c, this, i) as i32 as i64 as u64 {
                state @ SECTION_NEW..=SECTION_WAITING_FREE => {
                    step_section(c, this_full, i, state)?;
                    file = c.read_object::<Streamer, _>(this, |s| s.file);
                }
                SECTION_RESIDENT => {
                    let s = streamer_mut(c, this);
                    s.loaded_sections = s.loaded_sections.wrapping_add(1);
                }
                SECTION_ACTIVE => {
                    let s = streamer_mut(c, this);
                    s.loaded_sections = s.loaded_sections.wrapping_add(1);
                    s.active_sections = s.active_sections.wrapping_add(1);
                }
                _ => {}
            }
            i = i.wrapping_add(1);
            if i >= rd32(c, file.wrapping_add(INFO_COUNT)) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, UPDATE_SECTIONS_HEAD);
                file = c.read_object::<Streamer, _>(this, |s| s.file);
            }
        }
    }
    let mut view: u32 = 0;
    loop {
        let result = call_full(
            c,
            STREAMER_UPDATE_VIEW,
            [this_full, view as u64, 0, 0, 0, 0, 0, 0],
        )?;
        view += 1;
        if view >= 2 {
            return Ok(result);
        }
        if event_due(c) {
            deliver_event_here(c, UPDATE_VIEWS_HEAD);
        }
    }
}

// --- View clearance getters. -------------------------------------------------------------------

fn view_clearance(
    c: &mut Cpu,
    self_full: u64,
    idx_full: u64,
    out_pos: u64,
    out_t: u64,
    clearance: impl FnOnce(&StreamView) -> f32,
) -> R<u32> {
    let this = self_full as u32;
    let index = idx_full as u32 as usize;
    if c.read_object::<Streamer, _>(this, |s| s.views[index].in_use) == 0 {
        return Ok(0);
    }
    call_full(
        c,
        STREAMER_UPDATE_VIEW,
        [self_full, idx_full, 0, 0, 0, 0, 0, 0],
    )?;
    let (centre, clearance) = c.read_object::<Streamer, _>(this, |s| {
        let view = &s.views[index];
        (view.centre, clearance(view))
    });
    Addr(out_pos as u32).write_vec4(c, Vec4::from_f32s(centre));
    let t = FpuF32::from_f32(clearance) - FpuF32(HALF_BITS);
    c.bus.write32(out_t as u32, t.0);
    Ok(FpuF32::ZERO.lt(t) as u32)
}

/// `int cWorldCache_StreamerGetViewClearanceAll(cWorldCache* cache, int i, Vec4* outPos,
/// float* outT)` (0x3a9770): for a used view, update it, copy its position and
/// `clearance_all - 0.5`; return whether that value is positive.
pub fn c_world_cache_streamer_get_view_clearance_all(
    c: &mut Cpu,
    self_full: u64,
    idx_full: u64,
    out_pos: u64,
    out_t: u64,
) -> R<u32> {
    view_clearance(c, self_full, idx_full, out_pos, out_t, |v| v.clearance_all)
}

/// `int cWorldCache_StreamerGetViewClearance(cWorldCache* cache, int i, Vec4* outPos,
/// float* outT)` (0x3a96e0): the same for `clearance`.
pub fn world_cache_streamer_get_view_clearance(
    c: &mut Cpu,
    self_full: u64,
    idx_full: u64,
    out_pos: u64,
    out_t: u64,
) -> R<u32> {
    view_clearance(c, self_full, idx_full, out_pos, out_t, |v| v.clearance)
}

// --- Hull-page LRU. ----------------------------------------------------------------------------

/// `void cWorldCache_UpdateHullLRU(cWorldCache* wc)` (0x3a8668): age the hull slots, expire
/// wanted slots, stamp expiring slots with the camera frame, release freeing slots five
/// frames later, then load the best wanted slot when the stream manager is idle.
pub fn world_cache_update_hull_lru(c: &mut Cpu, self_full: u64) -> R<()> {
    let wc = self_full as u32;
    let gp = c.g[GP][0] as u32;
    let clock = peek_lw(c, gp.wrapping_add(GP_FRAME_CLOCK)) as u32;
    let now = peek_lw(c, clock.wrapping_add(FRAME_CLOCK_FRAME));
    // Read again after everything that can change them.
    let bounds = |c: &mut Cpu| {
        c.read_object::<SectionCache, _>(wc, |s| (s.hull_count, s.hull_lifetime as i32))
    };
    let (mut count, mut lifetime) = bounds(c);
    let mut best: u64 = u64::MAX;
    let mut best_pri = FpuF32(0xbf80_0000);
    if count != 0 {
        let mut index: u64 = 0;
        loop {
            let slot = index as u32;
            let state = slot_get(c, wc, slot, SlotWord::State) as i32 as i64 as u64;
            if state != 0 {
                let mut expired = false;
                if slot_get(c, wc, slot, SlotWord::Pinned) == 0 {
                    let time = slot_get(c, wc, slot, SlotWord::LastUse);
                    let age = (now as u32).wrapping_sub(time) as i32;
                    expired = age >= lifetime;
                }
                if state == HULL_LOADED {
                    // loaded: nothing to age
                } else if (state as i64) < 3 {
                    if state == HULL_WANTED {
                        if expired {
                            slot_set(c, wc, slot, SlotWord::State, 0);
                        } else {
                            let pri = FpuF32(slot_get(c, wc, slot, SlotWord::Priority));
                            if best_pri.lt(pri) {
                                best_pri = pri;
                                best = sx(index as u32);
                            }
                        }
                    }
                } else if state == HULL_EXPIRING {
                    if expired {
                        slot_set(c, wc, slot, SlotWord::State, HULL_FREEING as u32);
                        let frame = camera_frame(c)?;
                        slot_set(c, wc, slot, SlotWord::ReleaseFrame, frame);
                        (count, lifetime) = bounds(c);
                    }
                } else {
                    let freeing = state == HULL_FREEING;
                    if freeing {
                        let frame = camera_frame(c)?;
                        let stamp = slot_get(c, wc, slot, SlotWord::ReleaseFrame);
                        let diff = sx(frame.wrapping_sub(stamp));
                        if !((diff as i64) < HULL_FREE_FRAMES) {
                            call_full(
                                c,
                                FREE_HULL_PAGE,
                                [self_full, sx(index as u32), 0, 0, 0, 0, 0, 0],
                            )?;
                            slot_set(c, wc, slot, SlotWord::State, 0);
                        }
                        (count, lifetime) = bounds(c);
                    }
                }
            }
            index = sx((index as u32).wrapping_add(1));
            if index as u32 >= count {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003a_86d0);
                (count, lifetime) = bounds(c);
            }
        }
    }
    if (best as i64) >= 0 {
        let busy = c.read_object::<StreamReader, _>(stream_reader(wc), |r| r.active);
        let best_arg = best;
        let best_low = best as u32;
        if busy == 0 {
            let streamer = sx(streamer(wc));
            let hull = call_full(c, STREAMER_GET_HULL, [streamer, best_arg, 0, 0, 0, 0, 0, 0])?;
            let page_obj = call_full(
                c,
                MEM_ALLOC_NAMED,
                [
                    HULL_PAGE_SIZE,
                    HULL_PAGE_TAG as u64,
                    HULL_PAGE_FLAGS,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let page = call_full(c, HULL_PAGE_CTOR, [page_obj, hull, 0, 0, 0, 0, 0, 0])?;
            slot_set(c, wc, best_low, SlotWord::Page, page as u32);
            let hull_low = hull as u32;
            let size = peek_lhu(c, hull_low);
            let offset = peek_lw(c, hull_low.wrapping_add(4));
            let stream_man = sx(stream_reader(wc));
            call_full(
                c,
                QUEUE_READ,
                [stream_man, best_arg, size, offset, 0, 0, 0, 0],
            )?;
            slot_set(c, wc, best_low, SlotWord::State, HULL_LOADED as u32);
        }
    }
    Ok(())
}

// --- Resource allocation. ----------------------------------------------------------------------

/// `void* cWorldCache_AllocResource(cWorldCache* cache, int slot, int type, int key, int size)`
/// (0x3a8a90): reference resource `type`/`key`; an existing reference appends `{type, key,
/// key >> 8}` to the slot's load list and returns 0; a new one allocates by type/bank, or
/// drops the reference again and returns -1.
pub fn c_world_cache_alloc_resource(
    c: &mut Cpu,
    cache_full: u64,
    slot_full: u64,
    type_full: u64,
    key_full: u64,
    size: u64,
) -> R<u64> {
    let cache = cache_full as u32;
    let bank = key_full & 0xff;
    let id = ((key_full as u32) >> 8) as u64;
    let (shared, tables, memory) = c.read_object::<SectionCache, _>(cache, |s| {
        (s.shared_table, s.section_tables, s.memory_manager)
    });
    let bank_obj = section_table(c, shared, tables, bank);
    let types = bank_obj.wrapping_add(BANK_TYPES);
    let type_off = (type_full as u32).wrapping_shl(3);
    let refs = peek_lw(c, types.wrapping_add(type_off));
    let id_off = (id as u32).wrapping_shl(2);
    let ref_addr = id_off.wrapping_add(refs as u32);
    let refcount = peek_lbu(c, ref_addr);
    let referenced = refcount != 0;
    lend_sb(c, ref_addr, refcount.wrapping_add(1));
    if referenced {
        let slot = slot_full as u32;
        let page = slot_get(c, cache, slot, SlotWord::Page);
        append_page_entry(c, page, type_full, key_full, id);
        return Ok(0);
    }
    if size == 0 {
        return Ok(0);
    }
    let ty = type_full as u32;
    let use_section = bank != GLOBAL_BANK && ty != 14;
    let flags = match ty {
        9 | 10 => ALLOC_STREAM_FLAGS,
        1 | 2 | 3 | 11 | 12 => ALLOC_SHARED_FLAGS,
        _ => 0,
    };
    let alloc = if use_section {
        let at = (bank as u32).wrapping_shl(2).wrapping_add(memory);
        let allocator = peek_lw(c, at.wrapping_add(SECTION_ALLOCATOR));
        call_full(
            c,
            SECTION_ALLOCATOR_ALLOC,
            [allocator, size, flags, 0, 0, 0, 0, 0],
        )?
    } else {
        let name = if ty == 14 {
            NAME_AIPATH
        } else {
            NAME_SHAREDMEM
        };
        call_full(c, OPERATOR_NEW, [size, sx(name), flags, 0, 0, 0, 0, 0])?
    };
    if alloc != 0 {
        return Ok(alloc);
    }
    let at = types.wrapping_add(type_off);
    let refs_now = peek_lw(c, at);
    let ref_addr = id_off.wrapping_add(refs_now as u32);
    let n = sx((peek_lbu(c, ref_addr) as u32).wrapping_sub(1));
    lend_sb(c, ref_addr, n);
    if (n & 0xff) == 0 {
        lend_sw(c, ref_addr, 0);
    }
    Ok(u64::MAX)
}

// --- Resource resolve. -------------------------------------------------------------------------

/// `void cWorldCache_ResolveResource(cWorldCache* self, int group, int id, u32 key, int handle)`
/// (0x3a8cd0): append the resource to the group's pending list, ask the loader to resolve it
/// (the no-handle sentinel maps to 0, the answer replaces the handle), then merge the
/// handle-derived bits into the resource's state word.
pub fn world_cache_resolve_resource(
    c: &mut Cpu,
    self_full: u64,
    group_full: u64,
    id_full: u64,
    key_full: u64,
    handle_full: u64,
) -> R<()> {
    let this = self_full as u32;
    let bank = key_full & 0xff;
    let key_hi = ((key_full as u32) >> 8) as u64;
    let (shared, tables, loader) =
        c.read_object::<SectionCache, _>(this, |s| (s.shared_table, s.section_tables, s.resolver));
    let table = section_table(c, shared, tables, bank);
    let gp = c.g[GP][0] as u32;
    let sentinel = sx(gp.wrapping_add(WC_NO_HANDLE_GP));
    let no_handle = handle_full == sentinel;
    let group = group_full as u32;
    let page = slot_get(c, this, group, SlotWord::Page);
    append_page_entry(c, page, id_full, key_full, key_hi);
    let vt = peek_lw(c, loader.wrapping_add(8)) as u32;
    let (this_obj, target) = vtable_slot(c, vt, LOADER_RESOLVE_SLOT, loader);
    let a3 = if no_handle { 0 } else { handle_full };
    let resolved = call_full(c, target, [this_obj, id_full, key_full, a3, 0, 0, 0, 0])?;
    let handle = if no_handle { handle_full } else { resolved };
    let id_low = id_full as u32;
    let id8 = id_low.wrapping_shl(3);
    let entry_at = table.wrapping_add(id8);
    let bits_ptr = peek_lw(c, entry_at.wrapping_add(4)) as u32;
    let hi_at = (key_hi as u32).wrapping_shl(2).wrapping_add(bits_ptr);
    let old_byte = peek_lbu(c, hi_at);
    let shifted = (((handle as u32 as i32) >> 2) as u32).wrapping_shl(8);
    let new = (old_byte | shifted as u64) & 0xffff_ffff;
    lend_sw(c, hi_at, new);
    Ok(())
}

// --- Resource release. -------------------------------------------------------------------------

/// `void cWorldCache::ReleaseResource(int cell, int kind, sHandle h)` (0x3a8e20): decrement the
/// resource's reference byte; at zero ask the owner's release virtual (+0x20) to dispose of
/// the resource (the gp+0x16e0 sentinel becomes 0) and free a shared resource.
pub fn cworld_cache_release_resource(
    c: &mut Cpu,
    cache_full: u64,
    kind_full: u64,
    handle_full: u64,
) -> R<()> {
    let cache = cache_full as u32;
    let slot = handle_full & 0xff;
    let index = (handle_full as u32) >> 8;
    let (shared, tables, owner) =
        c.read_object::<SectionCache, _>(cache, |s| (s.shared_table, s.section_tables, s.resolver));
    let table = section_table(c, shared, tables, slot);
    let entry = table.wrapping_add((kind_full as u32).wrapping_shl(3));
    let refs = peek_lw(c, entry.wrapping_add(4));
    let word_at = index.wrapping_shl(2).wrapping_add(refs as u32);
    let count = sx((peek_lbu(c, word_at) as u32).wrapping_sub(1));
    lend_sb(c, word_at, count);
    let resource = if (count & 0xff) != 0 {
        0u64
    } else {
        let word = peek_lw(c, word_at);
        let addr_bits = sx((word as u32) >> 8);
        lend_sw(c, word_at, word & 0xff);
        sx((addr_bits as u32).wrapping_shl(2))
    };
    if resource == 0 {
        return Ok(());
    }
    let gp = c.g[GP][0] as u32;
    let sentinel = sx(gp.wrapping_add(WC_NO_HANDLE_GP));
    let arg_resource = if resource != sentinel { resource } else { 0 };
    let vt = peek_lw(c, owner.wrapping_add(8)) as u32;
    let (this_obj, target) = vtable_slot(c, vt, OWNER_RELEASE_SLOT, owner);
    let freed = call_full(
        c,
        target,
        [this_obj, kind_full, handle_full, arg_resource, 0, 0, 0, 0],
    )?;
    if freed != 0 && slot == GLOBAL_BANK {
        call_full(c, EA_MEM_FREE, [freed, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_cache_streamer_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_cache_streamer_update(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_world_cache_streamer_are_node_hulls_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_cache_streamer_are_node_hulls_free(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_world_cache_streamer_get_view_clearance_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_world_cache_streamer_get_view_clearance_all(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_u32(c, ra, r);
}

fn a_world_cache_update_hull_lru(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_cache_update_hull_lru(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_world_cache_streamer_get_view_clearance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_cache_streamer_get_view_clearance(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_u32(c, ra, r);
}

fn a_c_world_cache_alloc_resource(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_world_cache_alloc_resource(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_world_cache_resolve_resource(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_cache_resolve_resource(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_void(c, ra, r);
}

fn a_cworld_cache_release_resource(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cworld_cache_release_resource(c, arg64(c, 0), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_9258,
        a_world_cache_streamer_update,
        "cWorldCache_StreamerUpdate",
    ),
    (
        0x003a_95c0,
        a_world_cache_streamer_are_node_hulls_free,
        "cWorldCache_StreamerAreNodeHullsFree",
    ),
    (
        0x003a_9770,
        a_c_world_cache_streamer_get_view_clearance_all,
        "cWorldCache_StreamerGetViewClearanceAll",
    ),
    (
        0x003a_8668,
        a_world_cache_update_hull_lru,
        "cWorldCache_UpdateHullLRU",
    ),
    (
        0x003a_96e0,
        a_world_cache_streamer_get_view_clearance,
        "cWorldCache_StreamerGetViewClearance",
    ),
    (
        0x003a_8a90,
        a_c_world_cache_alloc_resource,
        "cWorldCache_AllocResource",
    ),
    (
        0x003a_8cd0,
        a_world_cache_resolve_resource,
        "cWorldCache_ResolveResource",
    ),
    (
        0x003a_8e20,
        a_cworld_cache_release_resource,
        "cWorldCache_ReleaseResource",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::maybe_stale;

    // `cWorldCache` fields.
    const CACHE_GLOBAL_BANK: u32 = 0x4;
    const CACHE_BANKS: u32 = 0x8;
    const CACHE_SECTIONS: u32 = 0xc;
    const WC_BUSY: u32 = 0x390;
    const WC_LOADER: u32 = 0x3e8;
    const WC_SLOT_COUNT: u32 = 0x3ec;
    const WC_EXPIRY: u32 = 0x1bf0;
    // Streamer fields.
    const VIEW_SIZE: u32 = 0x50;
    const VIEW_USED: u32 = 0x240;
    const VIEW_POS: u32 = 0x250;
    const VIEW_CLEARANCE: u32 = 0x284;
    const VIEW_CLEARANCE_ALL: u32 = 0x288;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill, put_c_str, put_words};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv`, `worldcache_2`).
    const GATE: u32 = DATA + 0x42f0;
    const MAGIC: u32 = 0x5e30_0004;

    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;

    const RESULT: u32 = FIX + 0x1000;
    const CFG: u32 = FIX + 0x1100;

    const CFG_ANSWER: u32 = 0x00;
    const CFG_ALLOC_SECTION: u32 = 0x08;
    const CFG_OPERATOR_NEW: u32 = 0x10;
    const CFG_MEM_ALLOC: u32 = 0x18;
    const CFG_HULL: u32 = 0x20;
    const CFG_FREE_MASK: u32 = 0x28;
    const CFG_CLOBBER_ADDR: u32 = 0x30;
    const CFG_CLOBBER_VALUE: u32 = 0x34;
    const CFG_RESIDENT_MASK: u32 = 0x38;

    const VS_ANSWER: u32 = 0x003a_9800;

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

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt + off, delta as u16);
        put32(c, vt + off + 4, target);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x40 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn hull_free_answer(c: &mut Cpu) -> u64 {
        let id = (c.g[A1][0] as u32) & 0xff;
        let mask = c.bus.read32(CFG + CFG_FREE_MASK);
        ((mask >> id) & 1) as u64
    }

    fn clobber(c: &mut Cpu) {
        let addr = c.bus.read32(CFG + CFG_CLOBBER_ADDR);
        if addr != 0 {
            let v = c.bus.read32(CFG + CFG_CLOBBER_VALUE);
            c.bus.write8(addr, v as u8);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                    for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
                        $c.g[r][0] = 0;
                    }
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_is_hull_free s13 OVERRIDE_003A8638 f_003a8638__generated |c| {
            c.g[V0][0] = hull_free_answer(c);
        };
        fake_streamer_update_view s13 OVERRIDE_003A9D60 f_003a9d60__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_free_hull_page s13 OVERRIDE_003A8528 f_003a8528__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_streamer_get_hull s13 OVERRIDE_003A9A98 f_003a9a98__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_HULL);
        };
        fake_hull_page_ctor s13 OVERRIDE_003A7BD8 f_003a7bd8__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_queue_read s13 OVERRIDE_003A6F88 f_003a6f88__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_mem_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_MEM_ALLOC);
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_OPERATOR_NEW);
            clobber(c);
        };
        fake_section_alloc s13 OVERRIDE_003A7878 f_003a7878__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_SECTION);
            clobber(c);
        };
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_strncmp s15 OVERRIDE_00416B18 f_00416b18__generated |c| {
            let a = c.g[A0][0] as u32;
            let b = c.g[A1][0] as u32;
            let n = c.g[A2][0] as u32;
            let mut diff = 0u64;
            for i in 0..n {
                let (x, y) = (c.bus.read8(a.wrapping_add(i)), c.bus.read8(b.wrapping_add(i)));
                if x != y {
                    diff = (x as u64).wrapping_sub(y as u64);
                    break;
                }
                if x == 0 {
                    break;
                }
            }
            c.g[V0][0] = diff;
        };
        fake_create_section_table s13 OVERRIDE_003A81A8 f_003a81a8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_request_hull s13 OVERRIDE_003A8448 f_003a8448__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_set_hull_pinned s13 OVERRIDE_003A84F8 f_003a84f8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_is_hull_resident s13 OVERRIDE_003A8618 f_003a8618__generated |c| {
            let id = (c.g[A1][0] as u32) & 0xff;
            let mask = c.bus.read32(CFG + CFG_RESIDENT_MASK);
            c.g[V0][0] = ((mask >> id) & 1) as u64;
        };
        fake_expire_hull s13 OVERRIDE_003A84C8 f_003a84c8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_release_node_hulls s13 OVERRIDE_003A9558 f_003a9558__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_free_section_table s13 OVERRIDE_003A8230 f_003a8230__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_reset_lights s13 OVERRIDE_003AD1A8 f_003ad1a8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_vslot_answer s13 OVERRIDE_003A9800 f_003a9800__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ANSWER);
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

    // --- 1. cWorldCache_StreamerAreNodeHullsFree (0x3a95c0). ----------------------------------
    // Branches: *ok initially 0 (no calls); field58 == 0 with no/left/both children; field58 != 0
    // with IS_HULL_FREE returning 0 (clears *ok, returns) or 1 (then children); right child
    // skipped when left recursion cleared *ok and called otherwise; nested right inside a child;
    // hull id with bit 15 set (lhu zero-extended) and high bits in the full argument lanes.

    pair_void!(
        old_world_cache_streamer_are_node_hulls_free,
        new_world_cache_streamer_are_node_hulls_free,
        ssx3_ee::s13::f_003a95c0__generated,
        a_world_cache_streamer_are_node_hulls_free
    );

    #[test]
    fn world_cache_streamer_are_node_hulls_free_boundary() {
        const ENTRY: u32 = 0x003a_95c0;
        fakes::boundary(
            old_world_cache_streamer_are_node_hulls_free,
            new_world_cache_streamer_are_node_hulls_free,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let streamer = FIX + 0x3800;
                let cache = FIX + 0x3000;
                let ok = FIX + 0x2100;
                let n0 = FIX + 0x2200;
                let n1 = FIX + 0x2300;
                let n2 = FIX + 0x2400;
                let hull_good = FIX + 0x2500;
                let hull_bad = FIX + 0x2600;
                put32(c, streamer, cache);
                put16(c, hull_good + HULL_REF_ID as u32, 0x8001);
                put16(c, hull_bad + HULL_REF_ID as u32, 0x8002);
                let mode = (seed / 4) % 8;
                let mask = [0xffu32, 0x02, 0x00, 0x04][(seed % 4) as usize];
                put32(c, CFG + CFG_FREE_MASK, mask);
                put32(c, ok, if mode == 0 { 0 } else { 1 });
                for n in [n0, n1, n2] {
                    put32(c, n + NODE_LEFT, 0);
                    put32(c, n + NODE_RIGHT, 0);
                    put32(c, n + NODE_HULL_REF, 0);
                }
                match mode {
                    2 => put32(c, n0 + NODE_LEFT, n1),
                    3 => {
                        put32(c, n0 + NODE_LEFT, n1);
                        put32(c, n0 + NODE_RIGHT, n2);
                    }
                    4 => {
                        put32(c, n0 + NODE_LEFT, n1);
                        put32(c, n0 + NODE_RIGHT, n2);
                        put32(c, n1 + NODE_HULL_REF, hull_bad);
                    }
                    5 => {
                        put32(c, n0 + NODE_HULL_REF, hull_good);
                        put32(c, n0 + NODE_LEFT, n1);
                        put32(c, n0 + NODE_RIGHT, n2);
                    }
                    6 => put32(c, n0 + NODE_HULL_REF, hull_bad),
                    7 => {
                        put32(c, n0 + NODE_LEFT, n1);
                        put32(c, n1 + NODE_RIGHT, n2);
                    }
                    _ => {}
                }
                c.g[A0][0] = high_bits(&mut r, seed) | streamer as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | n0 as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | ok as u64;
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<Streamer>(c, &mut r, streamer);
            },
        );
    }

    // --- 2. cWorldCache_StreamerGetViewClearanceAll (0x3a9770). --------------------------------
    // Branches: view unused (return 0, no call); view used with clearance at 0x288 > 0.5 (return
    // 1), == 0.5, < 0.5, zero, negative and NaN-like bit patterns (return 0); signed vtable-free
    // update call with full 64-bit self/index lanes; quad position copied verbatim.

    pair_u64!(
        old_c_world_cache_streamer_get_view_clearance_all,
        new_c_world_cache_streamer_get_view_clearance_all,
        ssx3_ee::s13::f_003a9770__generated,
        a_c_world_cache_streamer_get_view_clearance_all
    );

    #[test]
    fn c_world_cache_streamer_get_view_clearance_all_boundary() {
        const ENTRY: u32 = 0x003a_9770;
        fakes::boundary(
            old_c_world_cache_streamer_get_view_clearance_all,
            new_c_world_cache_streamer_get_view_clearance_all,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = FIX + 0x2000;
                let idx = seed % 2;
                let view = this + VIEW_SIZE * idx;
                let out_pos = FIX + 0x3000;
                let out_t = FIX + 0x3100;
                put32(c, view + VIEW_USED, if seed % 3 == 0 { 0 } else { 1 });
                for k in 0..4u32 {
                    put32(c, view + VIEW_POS + 4 * k, r.next_u32());
                }
                let vals = [
                    0x3f80_0000u32,
                    0x3f00_0000,
                    0x3ec0_0000,
                    0x0000_0000,
                    0xbf00_0000,
                    0x7fc0_0000,
                    0x3f00_0001,
                ];
                let clearance = if (seed / 3) % 2 == 0 {
                    vals[((seed / 3) as usize) % vals.len()]
                } else {
                    r.edge_f32()
                };
                put32(c, view + VIEW_CLEARANCE_ALL, clearance);
                put32(c, CFG + CFG_ANSWER, 0);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | out_pos as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 4) | out_t as u64;
                maybe_stale::<Streamer>(c, &mut r, this);
            },
        );
    }

    // --- 3. cWorldCache_UpdateHullLRU (0x3a8668). ---------------------------------------------
    // Branches: zero slot count; per slot state 0 (skip), 1 wanted expired (dropped) / alive
    // (best priority, including ties and PS2 float ordering), 2 loaded (skip), 3 expiring
    // expired (stamped with the camera frame) / alive, 4 freeing at 4/5 frames and negative
    // delta (kept) vs 5+ (FreeHullPage and cleared), 5 and out-of-range/negative states;
    // locked/unlocked expiry against positive expiry; best slot with busy manager (no load) and
    // idle manager (StreamerGetHull, MEM_ALLOC_NAMED page, ctor, page store, QueueRead, state 2).

    pair_void!(
        old_world_cache_update_hull_lru,
        new_world_cache_update_hull_lru,
        ssx3_ee::s13::f_003a8668__generated,
        a_world_cache_update_hull_lru
    );

    #[test]
    fn world_cache_update_hull_lru_boundary() {
        const ENTRY: u32 = 0x003a_8668;
        fakes::boundary(
            old_world_cache_update_hull_lru,
            new_world_cache_update_hull_lru,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let wc = FIX + 0x4000;
                let clock = FIX + 0x5000;
                let cam = FIX + 0x5100;
                let vt = FIX + 0x5200;
                let hull = FIX + 0x5300;
                let page = FIX + 0x5400;
                put32(c, GAME_GP + GP_FRAME_CLOCK, clock);
                let now = r.next_u32();
                put32(c, clock + FRAME_CLOCK_FRAME, now);
                put32(c, GAME_GP + GP_LENS_CAMERA, cam);
                put32(c, cam + CAM_PROJECTOR_VT, vt);
                set_slot(c, vt, VT_FRAME, delta_for(seed, &mut r), VS_ANSWER);
                let frame = 1000u32 + (seed % 50);
                put64(c, CFG + CFG_ANSWER, frame as u64);
                put64(
                    c,
                    CFG + CFG_MEM_ALLOC,
                    if seed % 9 == 0 {
                        0
                    } else {
                        high_bits(&mut r, seed) | page as u64
                    },
                );
                put64(c, CFG + CFG_HULL, high_bits(&mut r, seed / 2) | hull as u64);
                put16(c, hull, [1u16, 4, 0x1234][(seed % 3) as usize]);
                put32(c, hull + 4, r.next_u32());
                let count = seed % 6;
                let expiry = [30u32, 1, 0, 0xffff_ff00][(seed / 7) as usize % 4];
                put32(c, wc + WC_SLOT_COUNT, count);
                put32(c, wc + WC_EXPIRY, expiry);
                put32(c, wc + WC_BUSY, ((seed / 11) % 3 == 0) as u32);
                const STATES: [u32; 11] = [0, 1, 1, 2, 3, 4, 3, 4, 5, 7, 0xffff_ffff];
                const PRIOS: [u32; 7] = [
                    0xbf80_0000,
                    0x0000_0000,
                    0x3f00_0000,
                    0x3f80_0000,
                    0x4040_0000,
                    0x7fc0_0000,
                    0x8000_0000,
                ];
                const STAMP_DELTAS: [u32; 6] = [0, 4, 5, 9, 1, 0xffff_fffe];
                for i in 0..count {
                    let slot = wc + HULL_SLOTS + HULL_SLOT_SIZE * i;
                    let state = STATES[((seed / 6) as usize + (i as usize) * 3) % STATES.len()];
                    put32(c, slot + SLOT_STATE, state);
                    put32(c, slot + SLOT_LOCKED, (((seed / 4) + i) % 3 == 0) as u32);
                    let age = [
                        0u32,
                        expiry,
                        expiry.wrapping_add(50),
                        expiry.wrapping_sub(1),
                    ][((seed / 9) as usize + i as usize) % 4];
                    put32(c, slot + SLOT_TIME, now.wrapping_sub(age));
                    put32(
                        c,
                        slot + SLOT_PRIORITY,
                        PRIOS[((seed / 3) as usize + i as usize) % PRIOS.len()],
                    );
                    let delta =
                        STAMP_DELTAS[((seed / 5) as usize + i as usize) % STAMP_DELTAS.len()];
                    put32(c, slot + SLOT_STAMP, frame.wrapping_sub(delta));
                    put32(c, slot + SLOT_PAGE, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | wc as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<SectionCache>(c, &mut r, wc);
                maybe_stale::<StreamReader>(c, &mut r, wc + 0x300);
            },
        );
    }

    // --- 5. cWorldCache_StreamerGetViewClearance (0x3a96e0). ----------------------------------
    // Branches: as the All getter, with clearance field 0x284.

    pair_u64!(
        old_world_cache_streamer_get_view_clearance,
        new_world_cache_streamer_get_view_clearance,
        ssx3_ee::s13::f_003a96e0__generated,
        a_world_cache_streamer_get_view_clearance
    );

    #[test]
    fn world_cache_streamer_get_view_clearance_boundary() {
        const ENTRY: u32 = 0x003a_96e0;
        fakes::boundary(
            old_world_cache_streamer_get_view_clearance,
            new_world_cache_streamer_get_view_clearance,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = FIX + 0x2000;
                let idx = seed % 2;
                let view = this + VIEW_SIZE * idx;
                let out_pos = FIX + 0x3000;
                let out_t = FIX + 0x3100;
                put32(c, view + VIEW_USED, if seed % 3 == 0 { 0 } else { 1 });
                for k in 0..4u32 {
                    put32(c, view + VIEW_POS + 4 * k, r.next_u32());
                }
                let vals = [
                    0x3f80_0000u32,
                    0x3f00_0000,
                    0x3ec0_0000,
                    0x0000_0000,
                    0xbf00_0000,
                    0x7fc0_0000,
                    0x3f00_0001,
                ];
                let clearance = if (seed / 3) % 2 == 0 {
                    vals[((seed / 3) as usize) % vals.len()]
                } else {
                    r.edge_f32()
                };
                put32(c, view + VIEW_CLEARANCE, clearance);
                put32(c, CFG + CFG_ANSWER, 0);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | out_pos as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 4) | out_t as u64;
                maybe_stale::<Streamer>(c, &mut r, this);
            },
        );
    }

    // --- 6. cWorldCache_AllocResource (0x3a8a90). ---------------------------------------------
    // Branches: referenced (ref count 1, 0x7f, 0xff wrapping to 0) appends to the slot list and
    // returns 0; unreferenced with size 0 returns 0; every type 0..15 x global/bank 0..3: stream
    // and shared flags, AIPATH operator new, default flags 0; allocation success returns the
    // whole pointer; failure drops the reference (-1), with and without the callee modifying
    // the count byte between bump and drop (both decrement-to-nonzero and clear-word paths).
    // High bits in cache/slot/type/key lanes and full 64-bit size tested.

    pair_u64!(
        old_c_world_cache_alloc_resource,
        new_c_world_cache_alloc_resource,
        ssx3_ee::s13::f_003a8a90__generated,
        a_c_world_cache_alloc_resource
    );

    #[test]
    fn c_world_cache_alloc_resource_boundary() {
        const ENTRY: u32 = 0x003a_8a90;
        const TYPE_TABLE: u32 = 0x0049_4eb0;
        const CASE_STREAM: u32 = 0x003a_8bb8;
        const CASE_SHARED: u32 = 0x003a_8bec;
        const CASE_AIPATH: u32 = 0x003a_8c2c;
        const CASE_DEFAULT: u32 = 0x003a_8c3c;
        fakes::boundary(
            old_c_world_cache_alloc_resource,
            new_c_world_cache_alloc_resource,
            320,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                put_words(
                    c,
                    TYPE_TABLE,
                    &[
                        CASE_SHARED,
                        CASE_SHARED,
                        CASE_SHARED,
                        CASE_DEFAULT,
                        CASE_DEFAULT,
                        CASE_DEFAULT,
                        CASE_DEFAULT,
                        CASE_DEFAULT,
                        CASE_STREAM,
                        CASE_STREAM,
                        CASE_SHARED,
                        CASE_SHARED,
                        CASE_DEFAULT,
                        CASE_AIPATH,
                    ],
                );
                let cache = FIX + 0x10000;
                // Past the cache's hull slots (cache + 0x3f0 .. + 0x1bf0).
                let bank_table = FIX + 0x15100;
                let banks = FIX + 0x15200;
                let sections = FIX + 0x15800;
                let allocators = FIX + 0x15900;
                let refs = FIX + 0x16000;
                let lists = FIX + 0x13000;
                let items = FIX + 0x13100;
                let alloc_ret = FIX + 0x14000;
                put32(c, cache + CACHE_GLOBAL_BANK, banks + 0x400);
                put32(c, cache + CACHE_BANKS, bank_table);
                put32(c, cache + CACHE_SECTIONS, sections);
                for k in 0..4u32 {
                    put32(c, bank_table + 4 * k, banks + 0x100 * k);
                    put32(
                        c,
                        sections + SECTION_ALLOCATOR + 4 * k,
                        allocators + 0x40 * k,
                    );
                }
                for k in 0..5u32 {
                    let bank = banks + 0x100 * k;
                    for ty in 0..16u32 {
                        let refs_at = refs + ((k * 16 + ty) * 0x40);
                        put32(c, bank + BANK_TYPES + 8 * ty, refs_at);
                    }
                }
                let bank_idx = (seed / 32) % 5;
                let bank_byte = if bank_idx == 4 { 0xff } else { bank_idx as u8 };
                let ty = (seed / 2) % 16;
                let id = (seed / 5) % 16;
                let key_low = (id << 8) | bank_byte as u32;
                let refs_at = refs + ((bank_idx * 16 + ty) * 0x40);
                let ref_addr = refs_at + 4 * id;
                let refcount = if seed % 2 == 0 {
                    0u8
                } else {
                    match seed % 6 {
                        1 => 1,
                        3 => 0xff,
                        _ => 0x7f,
                    }
                };
                put32(c, ref_addr, (r.next_u32() & 0xffff_ff00) | refcount as u32);
                fill(c, &mut r, refs, 0x1400 / 4);
                put32(c, ref_addr, (r.next_u32() & 0xffff_ff00) | refcount as u32);
                let slot = (seed / 13) % 4;
                let list = lists + 0x40 * slot;
                put32(c, cache + CACHE_SLOT_LISTS + HULL_SLOT_SIZE * slot, list);
                put32(c, list + LIST_COUNT, (seed / 17) % 4);
                put32(c, list + LIST_ITEMS, items + 0x100 * slot);
                fill(c, &mut r, items, 0x400 / 4);
                let size_low = if (seed / 3) % 4 == 0 {
                    0u32
                } else {
                    1 + ((seed * 13) % 0xff)
                };
                let hi = high_bits(&mut r, seed);
                let size = if (seed / 4) % 3 == 0 {
                    hi | size_low as u64
                } else {
                    size_low as u64
                };
                let fail = (seed / 7 + seed / 13) % 2 == 0;
                let alloc = if fail {
                    0u64
                } else {
                    high_bits(&mut r, seed / 2) | alloc_ret as u64
                };
                put64(c, CFG + CFG_ALLOC_SECTION, alloc);
                put64(c, CFG + CFG_OPERATOR_NEW, alloc);
                if fail {
                    match (seed / 11) % 3 {
                        1 => {
                            put32(c, CFG + CFG_CLOBBER_ADDR, ref_addr);
                            put32(c, CFG + CFG_CLOBBER_VALUE, 2);
                        }
                        2 => {
                            put32(c, CFG + CFG_CLOBBER_ADDR, ref_addr);
                            put32(c, CFG + CFG_CLOBBER_VALUE, 1);
                        }
                        _ => {}
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | cache as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | slot as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | ty as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 4) | key_low as u64;
                c.g[T0][0] = size;
                maybe_stale::<SectionCache>(c, &mut r, cache);
            },
        );
    }

    // --- 7. cWorldCache_ResolveResource (0x3a8cd0). --------------------------------------------
    // Branches: key low byte 0xff (default table) vs indexed table; group lists 0..3 pending
    // entry appends; no-handle sentinel (a3 = 0) vs explicit handle (including same low word
    // with high bits differing, so the 64-bit compare is required); loader vtable slot +0x18
    // with signed delta; resolved handle (zero, high bit set, random) merged into bits with the
    // arithmetic >>2 and <<8 shift; whole id/key/handle lanes forwarded.

    pair_void!(
        old_world_cache_resolve_resource,
        new_world_cache_resolve_resource,
        ssx3_ee::s13::f_003a8cd0__generated,
        a_world_cache_resolve_resource
    );

    #[test]
    fn world_cache_resolve_resource_boundary() {
        const ENTRY: u32 = 0x003a_8cd0;
        fakes::boundary(
            old_world_cache_resolve_resource,
            new_world_cache_resolve_resource,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = FIX + 0x10000;
                let tables = FIX + 0x11000;
                let table = FIX + 0x12000;
                let default_table = table + 0x800;
                let bits = FIX + 0x14000;
                let lists = FIX + 0x16000;
                let entries = FIX + 0x17000;
                let loader = FIX + 0x18000;
                let vt = FIX + 0x18100;
                put32(c, this + CACHE_GLOBAL_BANK, default_table);
                put32(c, this + CACHE_BANKS, tables);
                for k in 0..0x100u32 {
                    put32(c, tables + 4 * k, table + 0x100 * ((k + k / 0x40) % 4));
                }
                for t in 0..5u32 {
                    let tbl = if t == 4 {
                        default_table
                    } else {
                        table + 0x100 * t
                    };
                    for id in 0..32u32 {
                        put32(c, tbl + 8 * id, r.next_u32());
                        put32(c, tbl + 8 * id + 4, bits + 0x100 * ((id + t) % 8));
                    }
                }
                fill(c, &mut r, bits, 0x1000 / 4);
                let group = seed % 4;
                for g in 0..4u32 {
                    let list = lists + 0x100 * g;
                    put32(c, this + WC_GROUPS + HULL_SLOT_SIZE * g, list);
                    put32(c, list + LIST_COUNT, ((seed / 5) + g) % 4);
                    put32(c, list + LIST_ITEMS, entries + 0x200 * g);
                }
                fill(c, &mut r, entries, 0x800 / 4);
                put32(c, this + WC_LOADER, loader);
                put32(c, loader + 8, vt);
                set_slot(
                    c,
                    vt,
                    LOADER_RESOLVE_SLOT,
                    delta_for(seed, &mut r),
                    VS_ANSWER,
                );
                let resolved = match (seed / 7) % 4 {
                    0 => 0u64,
                    1 => 0x8000_0000u64,
                    2 => full64(&mut r),
                    _ => high_bits(&mut r, seed) | 0x0000_0123,
                };
                put64(c, CFG + CFG_ANSWER, resolved);
                let id_low = ((seed / 3) % 16) as u32;
                let key_hi = ((seed / 11) % 32) as u32;
                let bank_byte = if seed % 3 == 0 {
                    0xffu32
                } else {
                    (seed / 13) % 4
                };
                let key_low = (key_hi << 8) | bank_byte;
                let sentinel = GAME_GP + WC_NO_HANDLE_GP;
                let handle = if seed % 2 == 0 {
                    sentinel as u64
                } else if seed % 6 == 1 {
                    sentinel as u64 | (1u64 << 32)
                } else {
                    full64(&mut r)
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | group as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | id_low as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 4) | key_low as u64;
                c.g[T0][0] = handle;
                maybe_stale::<SectionCache>(c, &mut r, this);
            },
        );
    }

    // --- 8. cWorldCache_ReleaseResource (0x3a8e20). --------------------------------------------
    // Branches: shared table (slot 0xff) vs four slot tables; kind 0..3; reference count >1,
    // zero (underflow) and 1; released resource 0 (no owner call), the gp+0x16e0 sentinel
    // (owner gets 0) and a pointer; owner release returns 0 (no free) or a pointer (shared and
    // non-shared; only shared calls EA_MemFree); full kind/handle lanes forwarded; signed owner
    // vtable delta.

    pair_void!(
        old_cworld_cache_release_resource,
        new_cworld_cache_release_resource,
        ssx3_ee::s13::f_003a8e20__generated,
        a_cworld_cache_release_resource
    );

    #[test]
    fn cworld_cache_release_resource_boundary() {
        const ENTRY: u32 = 0x003a_8e20;
        fakes::boundary(
            old_cworld_cache_release_resource,
            new_cworld_cache_release_resource,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let cache = FIX + 0x10000;
                let slot_tables = FIX + 0x10100;
                let tables = FIX + 0x10200;
                let refs = FIX + 0x11000;
                let owner = FIX + 0x13000;
                let vt = FIX + 0x13100;
                for t in 0..5u32 {
                    let tbl = tables + 0x40 * t;
                    for k in 0..4u32 {
                        put32(c, tbl + 8 * k, r.next_u32());
                        put32(c, tbl + 8 * k + 4, refs + 0x400 * t + 0x40 * k);
                    }
                    if t < 4 {
                        put32(c, slot_tables + 4 * t, tbl);
                    }
                }
                fill(c, &mut r, refs, 0x1400 / 4);
                put32(c, cache + CACHE_GLOBAL_BANK, tables + 0x40 * 4);
                put32(c, cache + CACHE_BANKS, slot_tables);
                put32(c, cache + WC_LOADER, owner);
                put32(c, owner + 8, vt);
                set_slot(
                    c,
                    vt,
                    OWNER_RELEASE_SLOT,
                    delta_for(seed, &mut r),
                    VS_ANSWER,
                );
                let slot = if seed % 3 == 0 {
                    0xffu32
                } else {
                    (seed / 7) % 4
                };
                let t = if slot == 0xff { 4 } else { slot };
                let kind_low = (seed / 5) % 4;
                let index_low = (seed / 11) % 16;
                let handle_low = (index_low << 8) | slot;
                let handle_full = if (seed / 13) % 2 == 0 {
                    high_bits(&mut r, seed) | handle_low as u64
                } else {
                    handle_low as u64
                };
                let kind_full = high_bits(&mut r, seed / 2) | kind_low as u64;
                let count: u32 = match seed % 4 {
                    0 => 2 + (seed / 17) % 254,
                    1 => 1,
                    2 => 0,
                    _ => 1,
                };
                let resource = match (seed / 4) % 5 {
                    0 => 0u32,
                    1 => GAME_GP + WC_NO_HANDLE_GP,
                    _ => FIX + 0x20000 + ((r.next_u32() & 0x7ffc) & !3),
                };
                let word = ((resource >> 2) << 8) | count;
                put32(
                    c,
                    refs + 0x400 * t + 0x40 * (kind_low as u32) + 4 * index_low,
                    word,
                );
                let freed = match (seed / 19) % 3 {
                    0 => 0u64,
                    _ => high_bits(&mut r, seed / 3) | (FIX + 0x21000) as u64,
                };
                put64(c, CFG + CFG_ANSWER, freed);
                c.g[A0][0] = high_bits(&mut r, seed) | cache as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = kind_full;
                c.g[A3][0] = handle_full;
                maybe_stale::<SectionCache>(c, &mut r, cache);
            },
        );
    }

    // --- 9. cWorldCache_StreamerUpdate (0x3a9258). ---------------------------------------------
    // The old body runs for real (its `cWorldCache_StreamerAreNodeHullsFree` too, whose records the
    // map drops: the typed side walks the tree itself and makes the same `IsHullFree` calls).
    // Branches: no info (early exit), counts 0..4, every state 0..6 plus 7, 0x8000_0000 and -1
    // (out of range), sky names (`ASKY`..`ESKY`, matching at each position) and other names, hull
    // resident or not, hull free or not with node trees of null, hull-less and hull-bearing nodes
    // (a busy hull ends the walk), the render slot call with its `this` delta. Every third
    // seed delivers an event after each section, which adds to the counts. Not reached: callee
    // unwinds.

    const US_THIS: u32 = FIX + 0x4000;
    const US_INFO: u32 = FIX + 0x4400;
    const US_SECTIONS: u32 = FIX + 0x4500;
    const US_CACHE: u32 = FIX + 0x5000;
    const US_RENDER: u32 = FIX + 0x5100;
    const US_VT: u32 = FIX + 0x7000;
    const US_TREES: u32 = FIX + 0x8000;
    const US_HULLS: u32 = FIX + 0xa000;

    pair_u64!(
        old_streamer_update,
        new_streamer_update,
        ssx3_ee::s13::f_003a9258__generated,
        a_world_cache_streamer_update
    );

    fn update_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == ARE_NODE_HULLS_FREE {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// What an update of the streamer inside an event would do to the counts of the one around it.
    fn add_to_the_counts(c: &mut Cpu) -> bool {
        if c.pc == UPDATE_SECTIONS_HEAD {
            c.with_view::<Streamer, _>(US_THIS, |s| {
                s.loaded_sections = s.loaded_sections.wrapping_add(0x10);
                s.active_sections = s.active_sections.wrapping_add(0x20);
            });
        }
        false
    }

    #[test]
    fn world_cache_streamer_update_boundary() {
        const ENTRY: u32 = 0x003a_9258;
        fakes::boundary_mapped(
            old_streamer_update,
            new_streamer_update,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                // The old body dispatches on the state through a `.rodata` jump table.
                elf_image(c);
                for (name, text) in SKY_NAMES
                    .into_iter()
                    .zip(["ASKY", "BSKY", "CSKY", "DSKY", "ESKY"])
                {
                    put_c_str(c, name, text);
                }
                arm(c);
                let count = (seed / 3) % 5;
                put32(c, CFG + CFG_FREE_MASK, r.next_u32());
                put32(c, CFG + CFG_RESIDENT_MASK, r.next_u32());
                fill(c, &mut r, US_THIS, 0x300 / 4);
                put32(c, US_THIS, US_CACHE);
                put32(c, US_THIS + 4, if seed % 16 == 15 { 0 } else { US_INFO });
                put32(c, US_THIS + 8, US_SECTIONS);
                put32(c, US_INFO + 8, count);
                put32(c, GAME_GP + 0x2a90, US_RENDER);
                put32(c, US_RENDER + 0x10d8, US_VT);
                set_slot(c, US_VT, 0x330, delta_for(seed / 7, &mut r), VS_ANSWER);
                let states = [0u32, 1, 2, 3, 4, 5, 6, 7, 0x8000_0000, 0xffff_ffff];
                let names: [&[u8; 5]; 8] = [
                    b"ASKY\0", b"BSKY\0", b"CSKY\0", b"DSKY\0", b"ESKY\0", b"FSKY\0", b"mesa\0",
                    b"ASKX\0",
                ];
                for i in 0..4u32 {
                    let state = states[(r.next_u32() % 10) as usize];
                    put32(c, US_THIS + 0x14 + 8 * i, state);
                    put32(c, US_THIS + 0x18 + 8 * i, r.next_u32());
                    let rec = US_SECTIONS + 0x58 * i;
                    let name = names[(r.next_u32() % 8) as usize];
                    for (k, b) in name.iter().enumerate() {
                        c.bus.write8(rec + k as u32, *b);
                    }
                    put32(c, rec + 0x18, r.next_u32() & 0x1f);
                    // A small tree: root, left child (maybe with a left child of its own), right.
                    let root = US_TREES + 0x200 * i;
                    put32(c, rec + 0x1c, root);
                    for (n, node) in [root, root + 0x60, root + 0xc0, root + 0x120]
                        .into_iter()
                        .enumerate()
                    {
                        let hull = US_HULLS + 0x40 * (4 * i + n as u32);
                        put16(c, hull + 2, r.next_u32() as u16 & 0x1f);
                        put32(
                            c,
                            node + NODE_HULL_REF,
                            if r.next_u32() % 3 == 0 { 0 } else { hull },
                        );
                        put32(c, node + NODE_LEFT, 0);
                        put32(c, node + NODE_RIGHT, 0);
                    }
                    put32(
                        c,
                        root + NODE_LEFT,
                        if r.next_u32() % 4 == 0 {
                            0
                        } else {
                            root + 0x60
                        },
                    );
                    put32(
                        c,
                        root + NODE_RIGHT,
                        if r.next_u32() % 4 == 0 {
                            0
                        } else {
                            root + 0xc0
                        },
                    );
                    put32(
                        c,
                        root + 0x60 + NODE_LEFT,
                        if r.next_u32() % 2 == 0 {
                            0
                        } else {
                            root + 0x120
                        },
                    );
                }
                c.g[A0][0] = high_bits(&mut r, seed) | US_THIS as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                maybe_stale::<Streamer>(c, &mut r, US_THIS);
                if seed % 3 == 0 {
                    c.next_event = 0;
                    c.hooks.event = add_to_the_counts;
                }
            },
            update_map,
            &[],
        );
    }
}
