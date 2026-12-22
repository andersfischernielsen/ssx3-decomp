//! `world` (world state), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-world-1`): the world constructor/destructor, game-enter reset hook, section
//! script accessors, object/sphere-tree/table getters, the resident-section table walk and the
//! duplicate object-section getter.
//!
//! World objects keep their guest layouts at the named offsets below: the world singleton is
//! published at `gp + 0x16c8`, its cache, script cache and painter pointers sit at `+0`/`+4`/`+8`
//! (with two cleared words at `+0x10`/`+0x14`), the graphics singleton at `gp + 0x2a90` holds
//! the render interface at `+0x10d8`, and the streamer section table is `world[0]->map->sections`
//! (`0x58`-byte records). `World_ResetSections` is dispatcher-shaped in the generated body: the
//! typed loop keeps the two event back edges (`back_edge_unwinds` at `0x003a6828` and
//! `0x003a6878`) with its loop state in a Rust `ResetSectionsState`, accepts both resume heads,
//! and restores the entry `ra` when the walk finishes. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! callees included), so the call logs match the generated bodies'.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, volatile `v0` leftovers
//! where the function returns nothing, and event back-edge timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services: none.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back or passed on across calls; the old register-level bodies stay in `ssx3-game`):
//!
//! - `World_Load` (0x003a6ae0): its `0x50`-byte frame holds a `cBXString` temporary at
//!   `frame+0` whose text pointer is written by legacy `cBXString_ctor_cstr` (0x003182d8) and
//!   passed on to legacy `cBXString_dtor` (0x00318260). Frontier: the 4-byte `cBXString` text
//!   pointer at `frame+0`.
//! - `World_SdbHasSections` (0x003a6948): its `0xc0`-byte frame holds three `cBXString`
//!   temporaries at `frame+0`, `frame+0x10` and `frame+0x20` written by legacy
//!   `cBXString_ctor_cstr` (0x003182d8), `cBXString_OpPlusCStrStr` (0x003186d0) and
//!   `cBXString_OpPlusStrCStr` (0x00318630); typed code reads the full-name text pointer at
//!   `frame+0` to call legacy `FILE_loadz` (0x003e1908), and each temporary is passed to legacy
//!   `cBXString_dtor` (0x00318260). Frontier: the three `cBXString` temporaries at
//!   `frame+0`/`+0x10`/`+0x20`, the text pointer read at `frame+0`, and the caller's temporary
//!   destruction chain.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use crate::events::{back_edge_unwinds, event_due};
use crate::wscriptcache::read_cache;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_ALLOC: u32 = 0x0031_7d70;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const WORLD_CACHE_CTOR: u32 = 0x003a_7dd0;
const WSCRIPT_CACHE_CTOR: u32 = 0x003a_c7c8;
const PAINTER_CTOR: u32 = 0x002b_b130;
const WORLD_PATH_INIT: u32 = 0x0032_dc10;

const WORLD_CACHE_DTOR: u32 = 0x003a_7e38;
const WSCRIPT_CACHE_DTOR: u32 = 0x003a_c8f0;
const PAINTER_DTOR: u32 = 0x002b_b140;
const FREE_SPHERE_TREE_CACHE: u32 = 0x0032_de20;

const WORLD_RESET_SECTIONS: u32 = 0x003a_6800;
const STREAMER_GET_SECTION_COUNT: u32 = 0x003a_9800;
const STREAMER_IS_SECTION_RESIDENT: u32 = 0x003a_9858;

const WSCRIPT_GET_MISSION_COUNT: u32 = 0x003a_dd40;
const WSCRIPT_GET_MISSIONS: u32 = 0x003a_dd70;
const WSCRIPT_GET_GLOBAL_COUNT: u32 = 0x003a_dc80;
const WSCRIPT_GET_GLOBALS: u32 = 0x003a_dcb0;
const WSCRIPT_GET_PROCESS_COUNT: u32 = 0x003a_dce0;
const WSCRIPT_GET_PROCESSES: u32 = 0x003a_dd10;

// --- Guest globals, object layouts and offsets. -----------------------------------------------

const GP_WORLD: u32 = 0x16c8;
const GP_GRAPHICS_MAN: u32 = 0x2a90;
const WORLD_CACHE: u32 = 0x00;
const WORLD_WSCRIPT_CACHE: u32 = 0x04;
const WORLD_PAINTER: u32 = 0x08;
const WORLD_VIEW_PAUSE_A: u32 = 0x10;
const WORLD_VIEW_PAUSE_B: u32 = 0x14;

const GRAPHICS_INTERFACE: u32 = 0x10d8;
const GRAPHICS_SLOT: u32 = 0x358;

const WORLD_SPHERE_TREES: u32 = 0x00;
const SPHERE_TREE_STRIDE: u32 = 0x140;

const OBJECT_MODEL: u32 = 0x88;
const MODEL_SECTION_INFO: u32 = 0x0c;
const SECTION_DATA: u32 = 0x08;

#[cfg(all(test, feature = "ee-reference"))]
const SCRIPT_CACHE_ENTRIES: u32 = 0x04;
#[cfg(all(test, feature = "ee-reference"))]
const SCRIPT_ENTRY_STRIDE: u32 = 0xc;

const VIEW_MAP: u32 = 0x00;
const VIEW_TABLE: u32 = 0x08;
const MAP_SECTIONS: u32 = 0x14;
const SECTION_STRIDE: u32 = 0x58;
const SECTION_SUB_COUNT: u32 = 0x26;
const SECTION_TABLE_SUBS: u32 = 0x1c;
const ENTRY_WORD8: u32 = 0x08;
const ENTRY_MARK: u64 = 0x2;
const ENTRY_UPPER_MASK: u64 = 0xffff_ffff_ffff_0000;

const RESET_ENTRY: u32 = 0x003a_6800;
const RESET_BODY_HEAD: u32 = 0x003a_6828;
const RESET_SUB_HEAD: u32 = 0x003a_6878;
const RESET_END: u32 = 0x003a_6928;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- World_ctor (0x003a6688). ------------------------------------------------------------------

/// `cWorld* cWorld::cWorld(cWorld* self)` (0x3a6688): publish `self` at `gp + 0x16c8`, allocate
/// and construct the world cache (`0x1c00`, tag `0x00494d58`), the script cache (`0x10`, tag
/// `0x00494d68`, constructed with `self`) and the painter manager (`8`, tag `0x00494d78`), store
/// them at `+0`/`+4`/`+8`, clear `+0x10`/`+0x14` and call the path-network initialiser with
/// `(10, 4, 2, 5)`. Returns the whole incoming `self`.
pub fn world_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw((c.g[GP][0] as u32).wrapping_add(GP_WORLD), this_full);

    let cache = call_full(c, MEM_ALLOC, [0x1c00, 0x0049_4d58, 0, 0, 0, 0, 0, 0])?;
    let cache_obj = call_full(c, WORLD_CACHE_CTOR, [cache, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(WORLD_CACHE), cache_obj);

    let wscript = call_full(c, MEM_ALLOC, [0x10, 0x0049_4d68, 0, 0, 0, 0, 0, 0])?;
    let wscript_obj = call_full(
        c,
        WSCRIPT_CACHE_CTOR,
        [wscript, this_full, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(WORLD_WSCRIPT_CACHE), wscript_obj);

    let painter = call_full(c, MEM_ALLOC, [8, 0x0049_4d78, 0, 0, 0, 0, 0, 0])?;
    let painter_obj = call_full(c, PAINTER_CTOR, [painter, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(WORLD_VIEW_PAUSE_A), 0);
    c.sw(this.wrapping_add(WORLD_VIEW_PAUSE_B), 0);
    c.sw(this.wrapping_add(WORLD_PAINTER), painter_obj);
    call_full(c, WORLD_PATH_INIT, [0xa, 4, 2, 5, 0, 0, 0, 0])?;

    Ok(this_full)
}

// --- World_dtor (0x003a6740). ------------------------------------------------------------------

/// `void World_dtor(World* self, int flags)` (0x3a6740): call slot `0x358` of the graphics
/// singleton's interface (`*(gp + 0x2a90)->+0x10d8`), destroy the cache, script cache and painter
/// when present (flags 3), free the sphere-tree cache, clear `gp + 0x16c8`, and delete `self` when
/// bit 0 of the whole incoming `flags` is set.
pub fn world_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let mgr = c.lw((c.g[GP][0] as u32).wrapping_add(GP_GRAPHICS_MAN));
    let gfx = c.lw((mgr as u32).wrapping_add(GRAPHICS_INTERFACE));
    let slot = VSlot::read(c, gfx, GRAPHICS_SLOT);
    call_full(c, slot.func as u32, [slot.this(mgr), 0, 0, 0, 0, 0, 0, 0])?;

    let cache = c.lw(this.wrapping_add(WORLD_CACHE));
    if cache != 0 {
        call_full(c, WORLD_CACHE_DTOR, [cache, 3, 0, 0, 0, 0, 0, 0])?;
    }
    let wscript = c.lw(this.wrapping_add(WORLD_WSCRIPT_CACHE));
    if wscript != 0 {
        call_full(c, WSCRIPT_CACHE_DTOR, [wscript, 3, 0, 0, 0, 0, 0, 0])?;
    }
    let painter = c.lw(this.wrapping_add(WORLD_PAINTER));
    if painter != 0 {
        call_full(c, PAINTER_DTOR, [painter, 3, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(c, FREE_SPHERE_TREE_CACHE, [0; 8])?;
    c.sw((c.g[GP][0] as u32).wrapping_add(GP_WORLD), 0);
    if (flags_full & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- World_OnGameEnter (0x003a67e0). -----------------------------------------------------------

/// `void World_OnGameEnter(World* self)` (0x3a67e0): forward the whole incoming argument lanes
/// to `World_ResetSections`.
pub fn world_on_game_enter(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call_full(c, WORLD_RESET_SECTIONS, [this_full, a1, a2, a3, 0, 0, 0, 0])?;
    Ok(())
}

// --- World_GetObjectSectionData / World_GetObjectSectionData_2 (0x3a6cc8 / 0x3a6cd8). -------

/// `void* World_GetObjectSectionData(World* w, WorldObject* obj)` (0x3a6cc8): follow
/// `obj + 0x88 -> +0xc -> +0x8` and return the loaded word (sign-extended).
pub fn world_get_object_section_data(c: &mut Cpu, obj_full: u64) -> u64 {
    let obj = obj_full as u32;
    let model = c.lw(obj.wrapping_add(OBJECT_MODEL)) as u32;
    let info = c.lw(model.wrapping_add(MODEL_SECTION_INFO)) as u32;
    c.lw(info.wrapping_add(SECTION_DATA))
}

/// `void* World_GetObjectSectionData_2(World* w, WorldObject* obj)` (0x3a6cd8): duplicate body
/// following `obj + 0x88 -> +0xc -> +0x8`.
pub fn world_get_object_section_data_2(c: &mut Cpu, obj_full: u64) -> u64 {
    let obj = obj_full as u32;
    let model = c.lw(obj.wrapping_add(OBJECT_MODEL)) as u32;
    let info = c.lw(model.wrapping_add(MODEL_SECTION_INFO)) as u32;
    c.lw(info.wrapping_add(SECTION_DATA))
}

// --- World_GetSphereTreeAt (0x3a6ce8). ---------------------------------------------------------

/// `SphereTree* World_GetSphereTreeAt(World* w, int index)` (0x3a6ce8): the index-th sphere tree
/// (`0x140`-byte records) of the tree array `*(u32*)w`; the 32-bit product and sum are
/// sign-extended.
pub fn world_get_sphere_tree_at(c: &mut Cpu, world_full: u64, index_full: u64) -> u64 {
    let world = world_full as u32;
    let base = c.lw(world.wrapping_add(WORLD_SPHERE_TREES));
    let offset = (index_full as u32).wrapping_mul(SPHERE_TREE_STRIDE);
    sx((base as u32).wrapping_add(offset))
}

// --- World_GetTableEntry (0x3a6d00). -----------------------------------------------------------

/// `void* World_GetTableEntry(void** table, int index)` (0x3a6d00): entry `index` of the pointer
/// table (`base = *(u32*)table`, word at `base + (index << 2)`), sign-extended.
pub fn world_get_table_entry(c: &mut Cpu, table_full: u64, index_full: u64) -> u64 {
    let base = c.lw(table_full as u32);
    let offset = (index_full as u32).wrapping_shl(2);
    let at = (base as u32).wrapping_add(offset);
    c.lw(at)
}

// --- World_GetSection* wrappers (0x3a6c68 / 0x3a6c98 / 0x3a6ba8 / 0x3a6bd8 / 0x3a6c08 / 0x3a6c38). ---

/// Shared body of the six section getters: `world->+4` is the script cache, `cache+4` its
/// `0xc`-byte entry table, and the callee gets `entries + index * 0xc` (32-bit multiply,
/// sign-extended pointer).
fn section_entry_call(c: &mut Cpu, world_full: u64, index_full: u64, callee: u32) -> R<u64> {
    let world = world_full as u32;
    let cache = c.lw(world.wrapping_add(WORLD_WSCRIPT_CACHE)) as u32;
    let entry = read_cache(c, cache).entry_addr(index_full as u32);
    call_full(c, callee, [sx(entry), 0, 0, 0, 0, 0, 0, 0])
}

/// `int World_GetSectionMissionCount(World* w, int section)` (0x3a6c68).
pub fn world_get_section_mission_count(c: &mut Cpu, world_full: u64, index_full: u64) -> R<u64> {
    section_entry_call(c, world_full, index_full, WSCRIPT_GET_MISSION_COUNT)
}

/// `void* World_GetSectionMissions(World* w, int section)` (0x3a6c98).
pub fn world_get_section_missions(c: &mut Cpu, world_full: u64, index_full: u64) -> R<u64> {
    section_entry_call(c, world_full, index_full, WSCRIPT_GET_MISSIONS)
}

/// `int World_GetSectionShutdownFuncCount(World* w, int section)` (0x3a6ba8).
pub fn world_get_section_shutdown_func_count(
    c: &mut Cpu,
    world_full: u64,
    index_full: u64,
) -> R<u64> {
    section_entry_call(c, world_full, index_full, WSCRIPT_GET_GLOBAL_COUNT)
}

/// `int* World_GetSectionShutdownFuncs(World* w, int section)` (0x3a6bd8).
pub fn world_get_section_shutdown_funcs(c: &mut Cpu, world_full: u64, index_full: u64) -> R<u64> {
    section_entry_call(c, world_full, index_full, WSCRIPT_GET_GLOBALS)
}

/// `int World_GetSectionProcessCount(World* w, int section)` (0x3a6c08).
pub fn world_get_section_process_count(c: &mut Cpu, world_full: u64, index_full: u64) -> R<u64> {
    section_entry_call(c, world_full, index_full, WSCRIPT_GET_PROCESS_COUNT)
}

/// `void* World_GetSectionProcesses(World* w, int section)` (0x3a6c38).
pub fn world_get_section_processes(c: &mut Cpu, world_full: u64, index_full: u64) -> R<u64> {
    section_entry_call(c, world_full, index_full, WSCRIPT_GET_PROCESSES)
}

// --- World_ResetSections (0x003a6800). ---------------------------------------------------------

#[derive(Default, Clone, Copy)]
struct ResetSectionsState {
    ra: u64,
    world_full: u64,
    section: u64,
    next_section: u64,
    sub: u64,
    count: i64,
    view: u64,
}

#[derive(Clone, Copy)]
enum ResetStage {
    Check,
    Body,
    Sub,
}

/// Mark the `sWRMObj`-like entry: `word8 = (word8 & 0xffff0000) | (word8 >> 16 arithmetic) | 2`,
/// keeping the old 64-bit sign-extension arithmetic of the low word.
fn mark_section_entry(c: &mut Cpu, entry: u32) {
    let w = c.lw(entry.wrapping_add(ENTRY_WORD8));
    let masked = w & ENTRY_UPPER_MASK;
    let folded = ((masked as u32) as i32 >> 16) as u32;
    let v = masked | sx(folded);
    c.sw(entry.wrapping_add(ENTRY_WORD8), v | ENTRY_MARK);
}

/// `void World_ResetSections(World* self)` (0x3a6800): for each resident streamed section, walk
/// its sub-entry table and mark the matching entries. Dispatcher-shaped: resumes at the two
/// event back-edge heads `0x003a6828` and `0x003a6878`; returns the entry `ra` when complete and
/// `None` when an event asked to unwind at a loop head.
pub fn world_reset_sections(c: &mut Cpu) -> R<Option<u64>> {
    let head = c.pc;
    let mut st: ResetSectionsState;
    let mut stage: ResetStage;
    match head {
        RESET_ENTRY => {
            st = ResetSectionsState {
                ra: c.g[RA][0],
                world_full: arg64(c, 0),
                ..ResetSectionsState::default()
            };
            stage = ResetStage::Check;
        }
        RESET_BODY_HEAD => {
            st = *c.state::<ResetSectionsState>();
            stage = ResetStage::Body;
        }
        RESET_SUB_HEAD => {
            st = *c.state::<ResetSectionsState>();
            stage = ResetStage::Sub;
        }
        _ => {
            c.jump_out(head, RESET_ENTRY, RESET_END);
            return Ok(None);
        }
    }

    loop {
        match stage {
            ResetStage::Check => {
                let world = st.world_full as u32;
                let view = c.lw(world);
                let a0 = sx((view as u32).wrapping_add(0x10));
                let count_v = call_full(c, STREAMER_GET_SECTION_COUNT, [a0, 0, 0, 0, 0, 0, 0, 0])?;
                if st.section < count_v {
                    let view_reload = c.lw(world);
                    st.view = view_reload;
                    if event_due(c) {
                        *c.state::<ResetSectionsState>() = st;
                        if back_edge_unwinds(c, RESET_BODY_HEAD) {
                            return Ok(None);
                        }
                    }
                    stage = ResetStage::Body;
                    continue;
                }
                return Ok(Some(st.ra));
            }
            ResetStage::Body => {
                let world = st.world_full as u32;
                let a0 = sx((st.view as u32).wrapping_add(0x10));
                let resident = call_full(
                    c,
                    STREAMER_IS_SECTION_RESIDENT,
                    [a0, st.section, 0, 0, 0, 0, 0, 0],
                )?;
                let next_section = sx((st.section as u32).wrapping_add(1));
                if resident == 0 {
                    st.section = next_section;
                    stage = ResetStage::Check;
                    continue;
                }
                let cache = c.lw(world);
                let map = c.lw((cache as u32).wrapping_add(VIEW_MAP));
                let section_off = (st.section as u32).wrapping_mul(SECTION_STRIDE);
                let sections = c.lw((map as u32).wrapping_add(MAP_SECTIONS)) as u32;
                let sec_addr = section_off.wrapping_add(sections);
                let count = c.lh(sec_addr.wrapping_add(SECTION_SUB_COUNT)) as i64;
                if count <= 0 {
                    st.section = next_section;
                    stage = ResetStage::Check;
                    continue;
                }
                st.next_section = next_section;
                st.sub = 0;
                st.count = count;
                st.view = c.lw(world);
                stage = ResetStage::Sub;
                continue;
            }
            ResetStage::Sub => {
                let world = st.world_full as u32;
                let section_byte = (st.section as u32) & 0xff;
                let sub = st.sub;
                let s0_low = section_byte | (sub as u32).wrapping_shl(8);
                let v0_j = s0_low >> 8;
                let v1_off = sx(v0_j.wrapping_shl(2));
                let table = c.lw((st.view as u32).wrapping_add(VIEW_TABLE)) as u32;
                let a0_off = sx(section_byte.wrapping_shl(2));
                let sub_next = sx((sub as u32).wrapping_add(1));
                let a0 = sx((a0_off as u32).wrapping_add(table));
                let t0 = (sub_next as i64) < st.count;
                let entry_ptr = c.lw(a0 as u32) as u32;
                let a1_ptr = if entry_ptr == 0 {
                    0
                } else {
                    let subarr = c.lw(entry_ptr.wrapping_add(SECTION_TABLE_SUBS)) as u32;
                    let elem = (v1_off as u32).wrapping_add(subarr);
                    let word = c.lw(elem) as u32;
                    let hi = word >> 8;
                    if hi == 0 {
                        0
                    } else {
                        sx(hi.wrapping_shl(2)) as u32
                    }
                };
                if a1_ptr != 0 {
                    mark_section_entry(c, a1_ptr);
                }
                if t0 {
                    let view_reload = c.lw(world);
                    st.sub = sub_next;
                    st.view = view_reload;
                    if event_due(c) {
                        *c.state::<ResetSectionsState>() = st;
                        if back_edge_unwinds(c, RESET_SUB_HEAD) {
                            return Ok(None);
                        }
                    }
                    continue;
                }
                st.section = st.next_section;
                stage = ResetStage::Check;
            }
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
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

fn a_world_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_world_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_world_on_game_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_on_game_enter(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_world_get_object_section_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_get_object_section_data(c, arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_get_object_section_data_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_get_object_section_data_2(c, arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_get_sphere_tree_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_get_sphere_tree_at(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_get_table_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_get_table_entry(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_get_section_mission_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_get_section_mission_count(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_get_section_missions(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_get_section_missions(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_get_section_shutdown_func_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_get_section_shutdown_func_count(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_get_section_shutdown_funcs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_get_section_shutdown_funcs(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_get_section_process_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_get_section_process_count(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_get_section_processes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_get_section_processes(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_reset_sections(c: &mut Cpu) {
    if let Ok(Some(ra)) = world_reset_sections(c) {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_6688, a_world_ctor, "World_ctor"),
    (0x003a_6740, a_world_dtor, "World_dtor"),
    (0x003a_67e0, a_world_on_game_enter, "World_OnGameEnter"),
    (
        0x003a_6cc8,
        a_world_get_object_section_data,
        "World_GetObjectSectionData",
    ),
    (
        0x003a_6ce8,
        a_world_get_sphere_tree_at,
        "World_GetSphereTreeAt",
    ),
    (0x003a_6d00, a_world_get_table_entry, "World_GetTableEntry"),
    (
        0x003a_6c68,
        a_world_get_section_mission_count,
        "World_GetSectionMissionCount",
    ),
    (
        0x003a_6c98,
        a_world_get_section_missions,
        "World_GetSectionMissions",
    ),
    (0x003a_6800, a_world_reset_sections, "World_ResetSections"),
    (
        0x003a_6ba8,
        a_world_get_section_shutdown_func_count,
        "World_GetSectionShutdownFuncCount",
    ),
    (
        0x003a_6bd8,
        a_world_get_section_shutdown_funcs,
        "World_GetSectionShutdownFuncs",
    ),
    (
        0x003a_6c08,
        a_world_get_section_process_count,
        "World_GetSectionProcessCount",
    ),
    (
        0x003a_6c38,
        a_world_get_section_processes,
        "World_GetSectionProcesses",
    ),
    (
        0x003a_6cd8,
        a_world_get_object_section_data_2,
        "World_GetObjectSectionData_2",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `world`).
    const GATE: u32 = DATA + 0x42d0;
    const MAGIC: u32 = 0x5e30_0002;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_COUNT: u32 = CFG;
    const CFG_RESIDENT: u32 = CFG + 4;

    // World_ctor / World_dtor fixtures.
    const CT_THIS: u32 = F + 0x1000;
    const DT_THIS: u32 = F + 0x1000;
    const DT_MGR: u32 = F + 0x2000;
    const DT_VT: u32 = F + 0x2100;
    const DT_CACHE: u32 = F + 0x2200;
    const DT_WSC: u32 = F + 0x2300;
    const DT_PAINTER: u32 = F + 0x2400;

    // Leaf getter fixtures.
    const LF_OBJ: u32 = F + 0x1000;
    const LF_MODEL: u32 = F + 0x1100;
    const LF_INFO: u32 = F + 0x1200;
    const LF_TABLE: u32 = F + 0x1300;
    const LF_BASE: u32 = F + 0x1400;
    const LF_WORLD: u32 = F + 0x1500;

    // Section getter fixtures.
    const G_WORLD: u32 = F + 0x1000;
    const G_CACHE: u32 = F + 0x1100;
    const G_ENTRIES: u32 = F + 0x1200;
    const G_DATA: u32 = F + 0xa000;

    // World_ResetSections fixtures.
    const R_WORLD: u32 = F + 0x1000;
    const R_A: u32 = F + 0x1100;
    const R_B: u32 = F + 0x1200;
    const R_TBL: u32 = F + 0x1300;
    const R_SECS: u32 = F + 0x2000;
    const R_SECPTR: u32 = F + 0x8000;
    const R_SUBARR: u32 = F + 0x8400;
    const R_TARGET: u32 = F + 0x9000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    macro_rules! gated {
        ($c:ident, $name:ident, $gen:path) => {
            if $c.bus.read32(GATE) != MAGIC {
                return fall_back($c, prev_cell($name), $gen);
            }
        };
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_malloc(c: &mut Cpu) {
        gated!(c, fake_malloc, ssx3_ee::s10::f_00317d70__generated);
        let size = c.g[A0][0] as u32;
        let p = match size {
            0x1c00 => F + 0x3000,
            0x10 => F + 0x4000,
            8 => F + 0x4100,
            _ => F + 0x4200,
        };
        answer(c, sx(p));
    }

    fn fake_world_cache_ctor(c: &mut Cpu) {
        gated!(
            c,
            fake_world_cache_ctor,
            ssx3_ee::s13::f_003a7dd0__generated
        );
        answer(c, c.g[A0][0]);
    }

    fn fake_wscript_cache_ctor(c: &mut Cpu) {
        gated!(
            c,
            fake_wscript_cache_ctor,
            ssx3_ee::s13::f_003ac7c8__generated
        );
        answer(c, c.g[A0][0]);
    }

    fn fake_painter_ctor(c: &mut Cpu) {
        gated!(c, fake_painter_ctor, ssx3_ee::s08::f_002bb130__generated);
        answer(c, c.g[A0][0]);
    }

    fn fake_world_path_init(c: &mut Cpu) {
        gated!(c, fake_world_path_init, ssx3_ee::s11::f_0032dc10__generated);
        answer(c, 0);
    }

    fn fake_world_cache_dtor(c: &mut Cpu) {
        gated!(
            c,
            fake_world_cache_dtor,
            ssx3_ee::s13::f_003a7e38__generated
        );
        answer(c, 0);
    }

    fn fake_wscript_cache_dtor(c: &mut Cpu) {
        gated!(
            c,
            fake_wscript_cache_dtor,
            ssx3_ee::s13::f_003ac8f0__generated
        );
        answer(c, 0);
    }

    fn fake_painter_dtor(c: &mut Cpu) {
        gated!(c, fake_painter_dtor, ssx3_ee::s08::f_002bb140__generated);
        answer(c, 0);
    }

    fn fake_free_sphere_tree_cache(c: &mut Cpu) {
        gated!(
            c,
            fake_free_sphere_tree_cache,
            ssx3_ee::s11::f_0032de20__generated
        );
        answer(c, 0);
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        gated!(c, fake_builtin_delete, ssx3_ee::s10::f_00317e50__generated);
        answer(c, 0);
    }

    fn fake_world_reset_sections(c: &mut Cpu) {
        gated!(
            c,
            fake_world_reset_sections,
            ssx3_ee::s13::f_003a6800__generated
        );
        answer(c, 0);
    }

    fn fake_get_section_count(c: &mut Cpu) {
        gated!(
            c,
            fake_get_section_count,
            ssx3_ee::s13::f_003a9800__generated
        );
        let count = c.bus.read32(CFG_COUNT);
        answer(c, sx(count));
    }

    fn fake_is_section_resident(c: &mut Cpu) {
        gated!(
            c,
            fake_is_section_resident,
            ssx3_ee::s13::f_003a9858__generated
        );
        let index = c.g[A1][0] as u32;
        let mask = c.bus.read32(CFG_RESIDENT);
        answer(c, ((mask >> (index & 31)) & 1) as u64);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_malloc,
                prev_cell(fake_malloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7DD0),
                fake_world_cache_ctor,
                prev_cell(fake_world_cache_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AC7C8),
                fake_wscript_cache_ctor,
                prev_cell(fake_wscript_cache_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB130),
                fake_painter_ctor,
                prev_cell(fake_painter_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0032DC10),
                fake_world_path_init,
                prev_cell(fake_world_path_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7E38),
                fake_world_cache_dtor,
                prev_cell(fake_world_cache_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AC8F0),
                fake_wscript_cache_dtor,
                prev_cell(fake_wscript_cache_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB140),
                fake_painter_dtor,
                prev_cell(fake_painter_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0032DE20),
                fake_free_sphere_tree_cache,
                prev_cell(fake_free_sphere_tree_cache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A6800),
                fake_world_reset_sections,
                prev_cell(fake_world_reset_sections),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A9800),
                fake_get_section_count,
                prev_cell(fake_get_section_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A9858),
                fake_is_section_resident,
                prev_cell(fake_is_section_resident),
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

    // --- World_ctor. ---------------------------------------------------------------------------
    // Straight line: three allocations with distinct tags/sizes, cache/script-cache/painter
    // constructions, the script-cache constructor's whole incoming `self` in `a1`, field stores
    // (cache, script cache, painter, cleared `+0x10`/`+0x14`), path init arguments and the whole
    // 64-bit returned `self`.

    pair!(
        old_world_ctor,
        new_world_ctor,
        ssx3_ee::s13::f_003a6688__generated,
        a_world_ctor
    );

    #[test]
    fn world_ctor_boundary() {
        const ENTRY: u32 = 0x003a_6688;
        fakes::boundary(old_world_ctor, new_world_ctor, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            for i in 0..8u32 {
                put32(c, CT_THIS + 4 * i, r.next_u32());
            }
            put32(c, GAME_GP + GP_WORLD, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | CT_THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- World_dtor. ---------------------------------------------------------------------------
    // Branches: cache/script-cache/painter fields null and present (all eight combinations);
    // delete flag bit 0 clear/set with high bits set; virtual slot signed deltas 0, +, -, 0x7ffc,
    // -0x8000, 0x100, -0x100, 8; whole 64-bit `self`/`flags`.

    pair_void!(
        old_world_dtor,
        new_world_dtor,
        ssx3_ee::s13::f_003a6740__generated,
        a_world_dtor
    );

    #[test]
    fn world_dtor_boundary() {
        const ENTRY: u32 = 0x003a_6740;
        fakes::boundary(old_world_dtor, new_world_dtor, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            for i in 0..4u32 {
                put32(c, DT_THIS + 4 * i, 0);
            }
            let mask = seed % 8;
            if mask & 1 != 0 {
                put32(c, DT_THIS + WORLD_CACHE, DT_CACHE);
            }
            if mask & 2 != 0 {
                put32(c, DT_THIS + WORLD_WSCRIPT_CACHE, DT_WSC);
            }
            if mask & 4 != 0 {
                put32(c, DT_THIS + WORLD_PAINTER, DT_PAINTER);
            }
            put32(c, DT_THIS + 0xc, r.next_u32());
            put32(c, GAME_GP + GP_GRAPHICS_MAN, DT_MGR);
            put32(c, DT_MGR + GRAPHICS_INTERFACE, DT_VT);
            let deltas: [i16; 8] = [0, 4, -4, 0x7ffc, i16::MIN, 0x100, -0x100, 8];
            let delta = deltas[((seed / 8) % 8) as usize];
            put16(c, DT_VT + GRAPHICS_SLOT, delta as u16);
            put32(c, DT_VT + GRAPHICS_SLOT + 4, fakes::FAKE);
            put32(c, GAME_GP + GP_WORLD, r.next_u32());
            let flags = match (seed / 8) % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0x1_0000_0000,
                _ => 0x1_0000_0001,
            };
            c.g[A0][0] = high_bits(&mut r, seed / 3) | DT_THIS as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- World_OnGameEnter. --------------------------------------------------------------------
    // Straight line: all four whole incoming lanes reach World_ResetSections (the callee is the
    // gated fake so the call log is the wrapper's).

    pair_void!(
        old_world_on_game_enter,
        new_world_on_game_enter,
        ssx3_ee::s13::f_003a67e0__generated,
        a_world_on_game_enter
    );

    #[test]
    fn world_on_game_enter_boundary() {
        const ENTRY: u32 = 0x003a_67e0;
        fakes::boundary(
            old_world_on_game_enter,
            new_world_on_game_enter,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x1000) as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- World_GetObjectSectionData. -----------------------------------------------------------
    // Leaf: `obj+0x88 -> +0xc -> +8`; data words 0, 1, 0x7fffffff, 0x80000000, 0xffffffff and
    // random test sign extension; whole `obj` lane.

    pair!(
        old_world_get_object_section_data,
        new_world_get_object_section_data,
        ssx3_ee::s13::f_003a6cc8__generated,
        a_world_get_object_section_data
    );

    #[test]
    fn world_get_object_section_data_boundary() {
        const ENTRY: u32 = 0x003a_6cc8;
        fakes::boundary_mapped(
            old_world_get_object_section_data,
            new_world_get_object_section_data,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                put32(c, LF_OBJ + OBJECT_MODEL, LF_MODEL);
                put32(c, LF_MODEL + MODEL_SECTION_INFO, LF_INFO);
                let word = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, LF_INFO + SECTION_DATA, word);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | LF_OBJ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- World_GetObjectSectionData_2. ---------------------------------------------------------
    // Leaf: identical chain on the second entry point; same data-word coverage.

    pair!(
        old_world_get_object_section_data_2,
        new_world_get_object_section_data_2,
        ssx3_ee::s13::f_003a6cd8__generated,
        a_world_get_object_section_data_2
    );

    #[test]
    fn world_get_object_section_data_2_boundary() {
        const ENTRY: u32 = 0x003a_6cd8;
        fakes::boundary_mapped(
            old_world_get_object_section_data_2,
            new_world_get_object_section_data_2,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                put32(c, LF_OBJ + OBJECT_MODEL, LF_MODEL);
                put32(c, LF_MODEL + MODEL_SECTION_INFO, LF_INFO);
                let word = match (seed / 3) % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, LF_INFO + SECTION_DATA, word);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | LF_OBJ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- World_GetSphereTreeAt. ----------------------------------------------------------------
    // Leaf: tree base values and indices 0, 1, 2, high-junk low 3, low 0xffffffff and random,
    // exercising the 32-bit stride multiply/sum and sign extension.

    pair!(
        old_world_get_sphere_tree_at,
        new_world_get_sphere_tree_at,
        ssx3_ee::s13::f_003a6ce8__generated,
        a_world_get_sphere_tree_at
    );

    #[test]
    fn world_get_sphere_tree_at_boundary() {
        const ENTRY: u32 = 0x003a_6ce8;
        fakes::boundary_mapped(
            old_world_get_sphere_tree_at,
            new_world_get_sphere_tree_at,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let base = match seed % 6 {
                    0 => 0u32,
                    1 => 0x7fff_ffff,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    4 => LF_BASE,
                    _ => r.next_u32(),
                };
                put32(c, LF_WORLD + WORLD_SPHERE_TREES, base);
                let index = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff_0000_0003,
                    4 => 0x0000_0001_ffff_ffff,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | LF_WORLD as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- World_GetTableEntry. ------------------------------------------------------------------
    // Leaf: index 0, 1, 7, high-junk low 3, low 0x40000002 (shift wraps to byte 8), random low 3
    // bits with random high word; table words cover sign-extension.

    pair!(
        old_world_get_table_entry,
        new_world_get_table_entry,
        ssx3_ee::s13::f_003a6d00__generated,
        a_world_get_table_entry
    );

    #[test]
    fn world_get_table_entry_boundary() {
        const ENTRY: u32 = 0x003a_6d00;
        fakes::boundary_mapped(
            old_world_get_table_entry,
            new_world_get_table_entry,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                put32(c, LF_TABLE, LF_BASE);
                for i in 0..16u32 {
                    put32(c, LF_BASE + 4 * i, r.next_u32());
                }
                put32(c, LF_BASE + 4, 0x8000_0000);
                let index = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 7,
                    3 => 0xffff_ffff_0000_0003,
                    4 => 0x0000_0001_4000_0002,
                    _ => {
                        let lo = (r.next_u32() & 7) as u64;
                        ((r.next_u32() as u64) << 32) | lo
                    }
                };
                c.g[A0][0] = high_bits(&mut r, seed) | LF_TABLE as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Section getters fixture. --------------------------------------------------------------
    // World -> script cache -> 12-byte entries; entry kinds 3/1/2/3, data pointers null and
    // present, random data blocks; index low 0..3 with zero/high junk lanes. The real
    // tWScriptCache_* leaves run so both sides see the same call and returned whole lane.

    fn setup_section_getter(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        put32(c, G_WORLD + WORLD_WSCRIPT_CACHE, G_CACHE);
        put32(c, G_CACHE + SCRIPT_CACHE_ENTRIES, G_ENTRIES);
        for i in 0..4u32 {
            let e = G_ENTRIES + SCRIPT_ENTRY_STRIDE * i;
            let phase = (seed / 4 + i) % 3;
            let kind = if phase == 0 { 3u16 } else { phase as u16 };
            put16(c, e, kind);
            let ptr = if (seed / 7 + i) % 4 == 1 {
                0
            } else {
                G_DATA + 0x40 * i
            };
            put32(c, e + 8, ptr);
            for k in 0..0x10u32 {
                put32(c, G_DATA + 0x40 * i + 4 * k, r.next_u32());
            }
        }
        let low = (seed % 4) as u64;
        let a1 = match seed % 5 {
            0..=2 => low,
            3 => 0xffff_ffff_0000_0000u64 | low,
            _ => 0x0000_0001_0000_0000u64 | low,
        };
        c.g[A0][0] = high_bits(&mut r, seed / 2) | G_WORLD as u64;
        c.g[A1][0] = a1;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    // --- World_GetSectionMissionCount. ---------------------------------------------------------
    // Branches (in the real leaf): entry kind 3 vs other, data pointer null vs present; whole
    // returned lane.

    pair!(
        old_world_get_section_mission_count,
        new_world_get_section_mission_count,
        ssx3_ee::s13::f_003a6c68__generated,
        a_world_get_section_mission_count
    );

    #[test]
    fn world_get_section_mission_count_boundary() {
        const ENTRY: u32 = 0x003a_6c68;
        fakes::boundary(
            old_world_get_section_mission_count,
            new_world_get_section_mission_count,
            40,
            &|c, seed| setup_section_getter(c, seed, ENTRY),
        );
    }

    // --- World_GetSectionMissions. -------------------------------------------------------------

    pair!(
        old_world_get_section_missions,
        new_world_get_section_missions,
        ssx3_ee::s13::f_003a6c98__generated,
        a_world_get_section_missions
    );

    #[test]
    fn world_get_section_missions_boundary() {
        const ENTRY: u32 = 0x003a_6c98;
        fakes::boundary(
            old_world_get_section_missions,
            new_world_get_section_missions,
            40,
            &|c, seed| setup_section_getter(c, seed, ENTRY),
        );
    }

    // --- World_ResetSections. ------------------------------------------------------------------
    // Branches reached: section count 0 (immediate exit), 1, 2, 3 and 0x101 (multi-section loop,
    // high-byte section index with low-byte table indexing); resident false/true; section sub
    // count -1, 0, 1, 2, 3; table entry null/nonnull; sub-entry word 0, low-byte-only (high bits
    // zero), and encoded pointers with low byte 0, 1, 3 and 7; word8 marking with zero, all ones,
    // 0x80000001 and random high-bit patterns; inner loop back edge (`t0` true). Event back edges
    // are checked but never due at 60 Hz; non-entry resumes are not exercised.

    pair_void!(
        old_world_reset_sections,
        new_world_reset_sections,
        ssx3_ee::s13::f_003a6800__generated,
        a_world_reset_sections
    );

    fn target_ptr(k: u32) -> u32 {
        R_TARGET + 0x40 * k
    }

    fn set_sec(c: &mut Cpu, i: u32, count: i16) {
        put16(
            c,
            R_SECS + SECTION_STRIDE * i + SECTION_SUB_COUNT,
            count as u16,
        );
    }

    fn set_tbl(c: &mut Cpu, i: u32, ptr: u32) {
        put32(c, R_TBL + 4 * i, ptr);
    }

    fn set_secptr(c: &mut Cpu, slot: u32, subarr: u32) {
        put32(c, R_SECPTR + 0x100 * slot + SECTION_TABLE_SUBS, subarr);
    }

    fn set_sub(c: &mut Cpu, slot: u32, j: u32, word: u32) {
        put32(c, R_SUBARR + 0x40 * slot + 4 * j, word);
    }

    fn encoded(ptr: u32, low: u32) -> u32 {
        ((ptr >> 2) << 8) | low
    }

    fn setup_reset_sections(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, RESET_ENTRY);
        for i in 0..0x100u32 {
            put32(c, R_TBL + 4 * i, 0);
        }
        for k in 0..8u32 {
            let p = target_ptr(k);
            let w = match (seed / 12 + k) % 4 {
                0 => 0u32,
                1 => 0xffff_ffff,
                2 => 0x8000_0001,
                _ => r.next_u32(),
            };
            put32(c, p + ENTRY_WORD8, w);
            put32(c, p, r.next_u32());
        }
        put32(c, R_WORLD, R_A);
        put32(c, R_A + VIEW_MAP, R_B);
        put32(c, R_A + VIEW_TABLE, R_TBL);
        put32(c, R_B + MAP_SECTIONS, R_SECS);

        let scenario = seed % 12;
        let mut count: u64 = 0;
        let mut mask: u32 = 0;
        match scenario {
            0 => {}
            1 => {
                count = 1;
                set_sec(c, 0, 1);
            }
            2 => {
                count = 1;
                mask = 1;
                set_sec(c, 0, -1);
            }
            3 => {
                count = 1;
                mask = 1;
                set_sec(c, 0, 0);
            }
            4 => {
                count = 1;
                mask = 1;
                set_sec(c, 0, 1);
                set_tbl(c, 0, 0);
            }
            5 => {
                count = 1;
                mask = 1;
                set_sec(c, 0, 1);
                set_tbl(c, 0, R_SECPTR);
                set_secptr(c, 0, R_SUBARR);
                set_sub(c, 0, 0, 0);
            }
            6 => {
                count = 1;
                mask = 1;
                set_sec(c, 0, 1);
                set_tbl(c, 0, R_SECPTR);
                set_secptr(c, 0, R_SUBARR);
                set_sub(c, 0, 0, 0x55);
            }
            7 => {
                count = 1;
                mask = 1;
                set_sec(c, 0, 1);
                set_tbl(c, 0, R_SECPTR);
                set_secptr(c, 0, R_SUBARR);
                set_sub(c, 0, 0, encoded(target_ptr(0), 3));
            }
            8 => {
                count = 2;
                mask = 3;
                set_sec(c, 0, 2);
                set_sec(c, 1, 1);
                set_tbl(c, 0, R_SECPTR);
                set_tbl(c, 1, R_SECPTR + 0x100);
                set_secptr(c, 0, R_SUBARR);
                set_secptr(c, 1, R_SUBARR + 0x40);
                set_sub(c, 0, 0, encoded(target_ptr(0), 0));
                set_sub(c, 0, 1, 0);
                set_sub(c, 1, 0, encoded(target_ptr(1), 1));
            }
            9 => {
                count = 2;
                mask = 2;
                set_sec(c, 0, 3);
                set_sec(c, 1, 3);
                set_tbl(c, 1, R_SECPTR + 0x100);
                set_secptr(c, 1, R_SUBARR + 0x40);
                set_sub(c, 1, 0, encoded(target_ptr(2), 0));
                set_sub(c, 1, 1, 0);
                set_sub(c, 1, 2, encoded(target_ptr(3), 7));
            }
            10 => {
                count = 3;
                mask = 7;
                set_sec(c, 0, 0);
                set_sec(c, 1, 2);
                set_sec(c, 2, 1);
                set_tbl(c, 1, 0);
                set_tbl(c, 2, R_SECPTR + 0x200);
                set_secptr(c, 2, R_SUBARR + 0x80);
                set_sub(c, 2, 0, encoded(target_ptr(5), 0));
            }
            _ => {
                count = 0x101;
                mask = 1;
                set_sec(c, 256, 1);
                set_tbl(c, 0, R_SECPTR);
                set_secptr(c, 0, R_SUBARR);
                set_sub(c, 0, 0, encoded(target_ptr(4), 3));
            }
        }
        put32(c, CFG_COUNT, count as u32);
        put32(c, CFG_RESIDENT, mask);
        c.g[A0][0] = high_bits(&mut r, seed) | R_WORLD as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    #[test]
    fn world_reset_sections_boundary() {
        fakes::boundary(
            old_world_reset_sections,
            new_world_reset_sections,
            96,
            &|c, seed| {
                setup_reset_sections(c, seed);
            },
        );
    }

    // --- World_GetSectionShutdownFuncCount. ----------------------------------------------------

    pair!(
        old_world_get_section_shutdown_func_count,
        new_world_get_section_shutdown_func_count,
        ssx3_ee::s13::f_003a6ba8__generated,
        a_world_get_section_shutdown_func_count
    );

    #[test]
    fn world_get_section_shutdown_func_count_boundary() {
        const ENTRY: u32 = 0x003a_6ba8;
        fakes::boundary(
            old_world_get_section_shutdown_func_count,
            new_world_get_section_shutdown_func_count,
            40,
            &|c, seed| setup_section_getter(c, seed, ENTRY),
        );
    }

    // --- World_GetSectionShutdownFuncs. -------------------------------------------------------

    pair!(
        old_world_get_section_shutdown_funcs,
        new_world_get_section_shutdown_funcs,
        ssx3_ee::s13::f_003a6bd8__generated,
        a_world_get_section_shutdown_funcs
    );

    #[test]
    fn world_get_section_shutdown_funcs_boundary() {
        const ENTRY: u32 = 0x003a_6bd8;
        fakes::boundary(
            old_world_get_section_shutdown_funcs,
            new_world_get_section_shutdown_funcs,
            40,
            &|c, seed| setup_section_getter(c, seed, ENTRY),
        );
    }

    // --- World_GetSectionProcessCount. --------------------------------------------------------

    pair!(
        old_world_get_section_process_count,
        new_world_get_section_process_count,
        ssx3_ee::s13::f_003a6c08__generated,
        a_world_get_section_process_count
    );

    #[test]
    fn world_get_section_process_count_boundary() {
        const ENTRY: u32 = 0x003a_6c08;
        fakes::boundary(
            old_world_get_section_process_count,
            new_world_get_section_process_count,
            40,
            &|c, seed| setup_section_getter(c, seed, ENTRY),
        );
    }

    // --- World_GetSectionProcesses. -----------------------------------------------------------

    pair!(
        old_world_get_section_processes,
        new_world_get_section_processes,
        ssx3_ee::s13::f_003a6c38__generated,
        a_world_get_section_processes
    );

    #[test]
    fn world_get_section_processes_boundary() {
        const ENTRY: u32 = 0x003a_6c38;
        fakes::boundary(
            old_world_get_section_processes,
            new_world_get_section_processes,
            40,
            &|c, seed| setup_section_getter(c, seed, ENTRY),
        );
    }
}
