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
//! `World_SdbHasSections` (0x003a6948) is native: its three `cBXString` temporaries are Rust
//! text values (`ssx3_game_bx::bxstring::bx_string_*_value`, with the new
//! `bx_string_make_upper_value`); only the `FILE_loadz` file block and the section names it is
//! given stay guest memory.
//!
//! `World_Load` (0x003a6ae0) is native: its name temporary is a Rust text value
//! (`ssx3_game_bx::bxstring::bx_string_*_value`).

use crate::abi::arg64;
use crate::call::{Unwound, VSlot};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::wscriptcache::read_cache;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::section_cache::{SectionCache, streamer};
use ssx3_game_base::world::{
    Resource, World, section_resource, world_cache, world_painter_man, world_script_cache,
};
use ssx3_game_bx::bxstring as bx;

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
const WORLD_CACHE_RESET: u32 = 0x003a_7f90;
const WORLD_CACHE_LOAD: u32 = 0x003a_7fc0;
const WSCRIPT_CACHE_ALLOC: u32 = 0x003a_c800;
const PAINTER_RESIZE: u32 = 0x002b_b1d0;
const STREAMER_GET_SECTION_COUNT: u32 = 0x003a_9800;
const STREAMER_IS_SECTION_RESIDENT: u32 = 0x003a_9858;

const FILE_LOADZ: u32 = 0x003e_1908;
const STRCMP: u32 = 0x0041_65a8;
const MEM_FREE: u32 = 0x0031_7e98;

const WSCRIPT_GET_MISSION_COUNT: u32 = 0x003a_dd40;
const WSCRIPT_GET_MISSIONS: u32 = 0x003a_dd70;
const WSCRIPT_GET_GLOBAL_COUNT: u32 = 0x003a_dc80;
const WSCRIPT_GET_GLOBALS: u32 = 0x003a_dcb0;
const WSCRIPT_GET_PROCESS_COUNT: u32 = 0x003a_dce0;
const WSCRIPT_GET_PROCESSES: u32 = 0x003a_dd10;

// --- Guest globals, object layouts and offsets. -----------------------------------------------

const GP_WORLD: u32 = 0x16c8;
const GP_GRAPHICS_MAN: u32 = 0x2a90;

const GRAPHICS_INTERFACE: u32 = 0x10d8;
const GRAPHICS_SLOT: u32 = 0x358;

const WORLD_SPHERE_TREES: u32 = 0x00;
const SPHERE_TREE_STRIDE: u32 = 0x140;

const OBJECT_MODEL: u32 = 0x88;
const MODEL_SECTION_INFO: u32 = 0x0c;
const SECTION_DATA: u32 = 0x08;

#[cfg(test)]
const SCRIPT_CACHE_ENTRIES: u32 = 0x04;
#[cfg(test)]
const SCRIPT_ENTRY_STRIDE: u32 = 0xc;

const MAP_SECTIONS: u32 = 0x14;
const SECTION_STRIDE: u32 = 0x58;
const SECTION_SUB_COUNT: u32 = 0x26;
const ENTRY_WORD8: u32 = 0x08;
const ENTRY_MARK: u64 = 0x2;
const ENTRY_UPPER_MASK: u64 = 0xffff_ffff_ffff_0000;

const RESET_ENTRY: u32 = 0x003a_6800;
const RESET_BODY_HEAD: u32 = 0x003a_6828;
const RESET_SUB_HEAD: u32 = 0x003a_6878;
const RESET_END: u32 = 0x003a_6928;
const SDB_OUTER_HEAD: u32 = 0x003a_6a28;
const SDB_INNER_HEAD: u32 = 0x003a_6a50;

/// The two `.sdb` name pieces (`D_004A47C0`, `D_004A47C8`) around a world name, the load flags
/// and the file header tag (`0x3800`) the loaded block must start with.
const SDB_PREFIX: u32 = 0x004a_47c0;
const SDB_SUFFIX: u32 = 0x004a_47c8;
const SDB_LOAD_FLAGS: u64 = 0x0300_0000;
const SDB_TAG: u64 = 0x3800;
/// File block fields: the header count (`+8`), the header array pointer (`+0x14`, set to
/// `block + 0x50`) and the `0x58`-byte header stride.
const SDB_COUNT: u32 = 0x08;
const SDB_HEADERS: u32 = 0x14;
const SDB_HEADERS_AT: u32 = 0x50;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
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
    c.object::<World>(this).cache = cache_obj as u32;

    let wscript = call_full(c, MEM_ALLOC, [0x10, 0x0049_4d68, 0, 0, 0, 0, 0, 0])?;
    let wscript_obj = call_full(
        c,
        WSCRIPT_CACHE_CTOR,
        [wscript, this_full, 0, 0, 0, 0, 0, 0],
    )?;
    c.object::<World>(this).script_cache = wscript_obj as u32;

    let painter = call_full(c, MEM_ALLOC, [8, 0x0049_4d78, 0, 0, 0, 0, 0, 0])?;
    let painter_obj = call_full(c, PAINTER_CTOR, [painter, 0, 0, 0, 0, 0, 0, 0])?;
    let world = c.object::<World>(this);
    world.cleared = [0; 2];
    world.painter_man = painter_obj as u32;
    // Plugins find a course through the world's pointers, in guest RAM, before the load's first
    // frame.
    c.sync_object(this);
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

    let cache = sx(world_cache(c, this));
    if cache != 0 {
        call_full(c, WORLD_CACHE_DTOR, [cache, 3, 0, 0, 0, 0, 0, 0])?;
    }
    let wscript = sx(world_script_cache(c, this));
    if wscript != 0 {
        call_full(c, WSCRIPT_CACHE_DTOR, [wscript, 3, 0, 0, 0, 0, 0, 0])?;
    }
    let painter = sx(world_painter_man(c, this));
    if painter != 0 {
        call_full(c, PAINTER_DTOR, [painter, 3, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(c, FREE_SPHERE_TREE_CACHE, [0; 8])?;
    c.sw((c.g[GP][0] as u32).wrapping_add(GP_WORLD), 0);
    c.release_object(this);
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
    let cache = world_script_cache(c, world);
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
/// `None` when an event asked to unwind at a loop head. `world_full` is the entry's whole `a0`
/// (used only on entry; a resume takes it from the saved state).
pub fn world_reset_sections(c: &mut Cpu, world_full: u64) -> R<Option<u64>> {
    let head = c.pc;
    let mut st: ResetSectionsState;
    let mut stage: ResetStage;
    match head {
        RESET_ENTRY => {
            st = ResetSectionsState {
                ra: c.g[RA][0],
                world_full,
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
                let view = sx(world_cache(c, world));
                let a0 = sx(streamer(view as u32));
                let count_v = call_full(c, STREAMER_GET_SECTION_COUNT, [a0, 0, 0, 0, 0, 0, 0, 0])?;
                if st.section < count_v {
                    let view_reload = sx(world_cache(c, world));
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
                let a0 = sx(streamer(st.view as u32));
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
                let cache = world_cache(c, world);
                let file = c.read_object::<SectionCache, _>(cache, |s| s.file);
                let section_off = (st.section as u32).wrapping_mul(SECTION_STRIDE);
                let sections = c.lw(file.wrapping_add(MAP_SECTIONS)) as u32;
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
                st.view = sx(cache);
                stage = ResetStage::Sub;
                continue;
            }
            ResetStage::Sub => {
                let cache = st.view as u32;
                let (section, sub) = (st.section as u32 & 0xff, st.sub as u32);
                let entry = section_resource(c, cache, Resource::Instance, section, sub);
                if entry != 0 {
                    mark_section_entry(c, entry);
                }
                st.sub = sx(sub.wrapping_add(1));
                if (st.sub as i64) < st.count {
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

// --- World_Load (0x003a6ae0). ------------------------------------------------------------------

/// `void World_Load(World* self, const char* name, int file)` (0x3a6ae0, C++ `cWorld::load`):
/// build a `cBXString` of `name` (only its allocation is observable: nothing reads the text),
/// reset the world cache (`*self`), load it with the whole `name`/`file` lanes, count the streamer
/// sections (`cache + 0x10`), size the script cache (`self+4`) and the painter (`self+8`) to that
/// count, and drop the string. The cache pointer is re-read before every call.
pub fn world_load(c: &mut Cpu, this_full: u64, name_full: u64, file_full: u64) -> R<()> {
    let this = this_full as u32;
    let text = bx::bx_string_ctor_cstr_value(c, name_full)?;
    let cache = sx(world_cache(c, this));
    call_full(c, WORLD_CACHE_RESET, [cache, 0, 0, 0, 0, 0, 0, 0])?;
    let cache = sx(world_cache(c, this));
    call_full(
        c,
        WORLD_CACHE_LOAD,
        [cache, name_full, file_full, 0, 0, 0, 0, 0],
    )?;
    let cache = world_cache(c, this);
    let count = call_full(
        c,
        STREAMER_GET_SECTION_COUNT,
        [sx(streamer(cache)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let wscript = sx(world_script_cache(c, this));
    call_full(c, WSCRIPT_CACHE_ALLOC, [wscript, count, 0, 0, 0, 0, 0, 0])?;
    let cache = world_cache(c, this);
    let count = call_full(
        c,
        STREAMER_GET_SECTION_COUNT,
        [sx(streamer(cache)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let painter = sx(world_painter_man(c, this));
    call_full(c, PAINTER_RESIZE, [painter, count, 0, 0, 0, 0, 0, 0])?;
    bx::bx_string_dtor_value(c, text)
}

// --- World_SdbHasSections (0x003a6948). --------------------------------------------------------

/// `int World_SdbHasSections(const char* name, int count, SectionName* entries)` (0x3a6948): load
/// the world's section database (`prefix + name + suffix`, through `FILE_loadz`); when its header
/// tag is `0x3800`, point its header table at `block + 0x50` and, for each of the `count` 8-byte
/// entries (name pointer at `+0`, found flag at `+4`), clear the flag, compare the upper-cased name
/// with each of the file's `0x58`-byte headers (`strcmp`) and set the flag on the first match.
/// Frees the block. Answers 1 when any entry matched, else 0.
pub fn world_sdb_has_sections(
    c: &mut Cpu,
    name_full: u64,
    count_full: u64,
    entries_full: u64,
) -> R<u64> {
    let name = bx::bx_string_ctor_cstr_value(c, name_full)?;
    let prefixed = bx::bx_string_op_plus_cstr_str_value(c, sx(SDB_PREFIX), name)?;
    let path = bx::bx_string_op_plus_str_cstr_value(c, prefixed, sx(SDB_SUFFIX))?;
    let file = call_full(c, FILE_LOADZ, [sx(path), SDB_LOAD_FLAGS, 0, 0, 0, 0, 0, 0])?;
    bx::bx_string_dtor_value(c, path)?;
    bx::bx_string_dtor_value(c, prefixed)?;
    bx::bx_string_dtor_value(c, name)?;
    let mut any = false;
    if file != 0 {
        let block = file as u32;
        if c.lhu(block) == SDB_TAG {
            c.sw(
                block.wrapping_add(SDB_HEADERS),
                sx(block.wrapping_add(SDB_HEADERS_AT)),
            );
            if (count_full as i64) > 0 {
                let mut i: u64 = 0;
                loop {
                    let entry = ((i as u32) << 3).wrapping_add(entries_full as u32);
                    let name_ptr = c.lw(entry);
                    c.sw(entry.wrapping_add(4), 0);
                    let text = bx::bx_string_ctor_cstr_value(c, name_ptr)?;
                    let text = bx::bx_string_make_upper_value(c, text)?;
                    i = sx((i as u32).wrapping_add(1));
                    let mut j: u64 = 0;
                    loop {
                        let headers = c.lw(block.wrapping_add(SDB_COUNT));
                        if !(j < headers) {
                            break;
                        }
                        let offset = (j as u32).wrapping_mul(SECTION_STRIDE);
                        let header = c.lw(block.wrapping_add(SDB_HEADERS));
                        let at = sx((header as u32).wrapping_add(offset));
                        let differs = call_full(c, STRCMP, [at, sx(text), 0, 0, 0, 0, 0, 0])?;
                        if differs == 0 {
                            c.sw(entry.wrapping_add(4), 1);
                            any = true;
                            break;
                        }
                        j = sx((j as u32).wrapping_add(1));
                        if event_due(c) {
                            deliver_event_here(c, SDB_INNER_HEAD);
                        }
                    }
                    bx::bx_string_dtor_value(c, text)?;
                    if !((i as i64) < (count_full as i64)) {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, SDB_OUTER_HEAD);
                    }
                }
            }
        }
        call_full(c, MEM_FREE, [file, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(any as u64)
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

fn a_world_sdb_has_sections(c: &mut Cpu) {
    adapt(c, e_world_sdb_has_sections)
}

fn e_world_sdb_has_sections(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_sdb_has_sections(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_world_load(c: &mut Cpu) {
    adapt(c, e_world_load)
}

fn e_world_load(c: &mut Cpu, a: &Args) -> Done {
    world_load(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_world_ctor(c: &mut Cpu) {
    adapt(c, e_world_ctor)
}

fn e_world_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_ctor(c, a.d(0))?))
}

fn a_world_dtor(c: &mut Cpu) {
    adapt(c, e_world_dtor)
}

fn e_world_dtor(c: &mut Cpu, a: &Args) -> Done {
    world_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_world_on_game_enter(c: &mut Cpu) {
    adapt(c, e_world_on_game_enter)
}

fn e_world_on_game_enter(c: &mut Cpu, a: &Args) -> Done {
    world_on_game_enter(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_world_get_object_section_data(c: &mut Cpu) {
    adapt(c, e_world_get_object_section_data)
}

fn e_world_get_object_section_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_object_section_data(c, a.d(1))))
}

fn a_world_get_object_section_data_2(c: &mut Cpu) {
    adapt(c, e_world_get_object_section_data_2)
}

fn e_world_get_object_section_data_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_object_section_data_2(c, a.d(1))))
}

fn a_world_get_sphere_tree_at(c: &mut Cpu) {
    adapt(c, e_world_get_sphere_tree_at)
}

fn e_world_get_sphere_tree_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_sphere_tree_at(c, a.d(0), a.d(1))))
}

fn a_world_get_table_entry(c: &mut Cpu) {
    adapt(c, e_world_get_table_entry)
}

fn e_world_get_table_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_table_entry(c, a.d(0), a.d(1))))
}

fn a_world_get_section_mission_count(c: &mut Cpu) {
    adapt(c, e_world_get_section_mission_count)
}

fn e_world_get_section_mission_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_section_mission_count(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_world_get_section_missions(c: &mut Cpu) {
    adapt(c, e_world_get_section_missions)
}

fn e_world_get_section_missions(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_section_missions(c, a.d(0), a.d(1))?))
}

fn a_world_get_section_shutdown_func_count(c: &mut Cpu) {
    adapt(c, e_world_get_section_shutdown_func_count)
}

fn e_world_get_section_shutdown_func_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_section_shutdown_func_count(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_world_get_section_shutdown_funcs(c: &mut Cpu) {
    adapt(c, e_world_get_section_shutdown_funcs)
}

fn e_world_get_section_shutdown_funcs(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_section_shutdown_funcs(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_world_get_section_process_count(c: &mut Cpu) {
    adapt(c, e_world_get_section_process_count)
}

fn e_world_get_section_process_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_section_process_count(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_world_get_section_processes(c: &mut Cpu) {
    adapt(c, e_world_get_section_processes)
}

fn e_world_get_section_processes(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_section_processes(c, a.d(0), a.d(1))?))
}

fn a_world_reset_sections(c: &mut Cpu) {
    if let Ok(Some(ra)) = world_reset_sections(c, arg64(c, 0)) {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// World_GetSectionProcessCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_get_section_process_count(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6c08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_get_section_process_count)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r =
            world_get_section_process_count(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_GetSectionProcesses called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_get_section_processes(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6c38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_get_section_processes)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_get_section_processes(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_GetSectionMissionCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_get_section_mission_count(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6c68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_get_section_mission_count)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r =
            world_get_section_mission_count(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_GetSectionMissions called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_get_section_missions(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6c98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_get_section_missions)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_get_section_missions(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6688;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_ctor)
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
        let r = world_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6740;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_OnGameEnter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_on_game_enter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a67e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_on_game_enter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_on_game_enter(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_Load called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_load(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6ae0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_load)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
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
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_load(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_GetSectionShutdownFuncCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_get_section_shutdown_func_count(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6ba8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_get_section_shutdown_func_count)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_get_section_shutdown_func_count(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_GetSectionShutdownFuncs called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_get_section_shutdown_funcs(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6bd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_get_section_shutdown_funcs)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r =
            world_get_section_shutdown_funcs(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// World_ResetSections called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_reset_sections(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6800;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_reset_sections)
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
        if let Ok(Some(ra)) = world_reset_sections(c, ssx3_ee_rt::cpu::sx(x0)) {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_6688, a_world_ctor, "World_ctor"),
    (
        0x003a_6948,
        a_world_sdb_has_sections,
        "World_SdbHasSections",
    ),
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
    (0x003a_6ae0, a_world_load, "World_Load"),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::events::{drive, schedule, take_resumes};
    use crate::difftest::fakes::{self, fall_back_from, hook};
    use crate::difftest::maybe_stale;
    use crate::difftest::{self, DATA, GAME_GP, Rng, hold_live};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    const WORLD_CACHE: u32 = 0x00;
    const WORLD_WSCRIPT_CACHE: u32 = 0x04;
    const WORLD_PAINTER: u32 = 0x08;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `world`).
    const GATE: u32 = DATA + 0x42d0;
    const MAGIC: u32 = 0x5e30_0002;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_COUNT: u32 = CFG;
    const CFG_RESIDENT: u32 = CFG + 4;
    /// Added to the section count (modulo 6) after each answer; 0 keeps the count.
    const CFG_COUNT_STEP: u32 = CFG + 8;
    /// The callee whose answer makes an event due: 1 the section count, 2 the resident check.
    const CFG_EVENT_AFTER: u32 = CFG + 0xc;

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
    const VIEW_TABLE: u32 = 0x08;
    const SECTION_TABLE_SUBS: u32 = 0x1c;
    const R_WORLD: u32 = F + 0x1000;
    // Outside the other fixtures: the cache owns its 0x1c00 bytes.
    const R_A: u32 = F + 0x1_0000;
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
                return fall_back_from($c, $name);
            }
        };
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_malloc(c: &mut Cpu) {
        gated!(
            c,
            fake_malloc,
            ssx3_game_base::difftest::fakes::deleted_body
        );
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
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, c.g[A0][0]);
    }

    fn fake_wscript_cache_ctor(c: &mut Cpu) {
        gated!(
            c,
            fake_wscript_cache_ctor,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, c.g[A0][0]);
    }

    fn fake_painter_ctor(c: &mut Cpu) {
        gated!(
            c,
            fake_painter_ctor,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, c.g[A0][0]);
    }

    fn fake_world_path_init(c: &mut Cpu) {
        gated!(
            c,
            fake_world_path_init,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, 0);
    }

    fn fake_world_cache_dtor(c: &mut Cpu) {
        gated!(
            c,
            fake_world_cache_dtor,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, 0);
    }

    fn fake_wscript_cache_dtor(c: &mut Cpu) {
        gated!(
            c,
            fake_wscript_cache_dtor,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, 0);
    }

    fn fake_painter_dtor(c: &mut Cpu) {
        gated!(
            c,
            fake_painter_dtor,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, 0);
    }

    fn fake_free_sphere_tree_cache(c: &mut Cpu) {
        gated!(
            c,
            fake_free_sphere_tree_cache,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, 0);
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        gated!(
            c,
            fake_builtin_delete,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, 0);
    }

    fn fake_world_reset_sections(c: &mut Cpu) {
        gated!(
            c,
            fake_world_reset_sections,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, 0);
    }

    /// The next back edge finds an event due.
    fn event_after(c: &mut Cpu, callee: u32) {
        if c.bus.read32(CFG_EVENT_AFTER) == callee {
            c.next_event = c.cycles;
        }
    }

    fn fake_get_section_count(c: &mut Cpu) {
        gated!(
            c,
            fake_get_section_count,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let count = c.bus.read32(CFG_COUNT);
        let step = c.bus.read32(CFG_COUNT_STEP);
        if step != 0 {
            put32(c, CFG_COUNT, (count + step) % 6);
        }
        event_after(c, 1);
        answer(c, sx(count));
    }

    fn fake_is_section_resident(c: &mut Cpu) {
        gated!(
            c,
            fake_is_section_resident,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let index = c.g[A1][0] as u32;
        let mask = c.bus.read32(CFG_RESIDENT);
        event_after(c, 2);
        answer(c, ((mask >> (index & 31)) & 1) as u64);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7d70, fake_malloc);
            hook(0x003a_7dd0, fake_world_cache_ctor);
            hook(0x003a_c7c8, fake_wscript_cache_ctor);
            hook(0x002b_b130, fake_painter_ctor);
            hook(0x0032_dc10, fake_world_path_init);
            hook(0x003a_7e38, fake_world_cache_dtor);
            hook(0x003a_c8f0, fake_wscript_cache_dtor);
            hook(0x002b_b140, fake_painter_dtor);
            hook(0x0032_de20, fake_free_sphere_tree_cache);
            hook(0x0031_7e50, fake_builtin_delete);
            hook(0x003a_6800, fake_world_reset_sections);
            hook(0x003a_9800, fake_get_section_count);
            hook(0x003a_9858, fake_is_section_resident);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        put32(c, CFG_COUNT_STEP, 0);
        put32(c, CFG_EVENT_AFTER, 0);
        arm(c);
        r
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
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

    /// The world is an object from here on.
    fn new_world_ctor(c: &mut Cpu) {
        a_world_ctor(c);
        assert!(c.live_object::<World>(CT_THIS).is_some());
        // Read as a plugin does (`docs/plugins.md`), before any frame: not to be made typed.
        let raw = [0, 4].map(|at| c.bus.read32(CT_THIS + at));
        let world = c.read_object::<World, _>(CT_THIS, |w| [w.cache, w.script_cache]);
        assert_eq!(raw, world);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn world_ctor_boundary() {
        const ENTRY: u32 = 0x003a_6688;
        fakes::boundary(new_world_ctor, 32, &|c, seed| {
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

    /// The block is free afterwards: no object may be left to be written over its next owner.
    fn new_world_dtor(c: &mut Cpu) {
        a_world_dtor(c);
        assert!(c.live_object::<World>(DT_THIS).is_none());
    }

    #[test]
    fn world_dtor_boundary() {
        const ENTRY: u32 = 0x003a_6740;
        fakes::boundary(new_world_dtor, 96, &|c, seed| {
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
            hold_live::<World>(c, DT_THIS);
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

    pair_void!(new_world_on_game_enter, a_world_on_game_enter);

    #[test]
    fn world_on_game_enter_boundary() {
        const ENTRY: u32 = 0x003a_67e0;
        fakes::boundary(new_world_on_game_enter, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x1000) as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- World_GetObjectSectionData. -----------------------------------------------------------
    // Leaf: `obj+0x88 -> +0xc -> +8`; data words 0, 1, 0x7fffffff, 0x80000000, 0xffffffff and
    // random test sign extension; whole `obj` lane.

    pair!(
        new_world_get_object_section_data,
        a_world_get_object_section_data
    );

    #[test]
    fn world_get_object_section_data_boundary() {
        const ENTRY: u32 = 0x003a_6cc8;
        fakes::boundary_mapped(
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
        new_world_get_object_section_data_2,
        a_world_get_object_section_data_2
    );

    #[test]
    fn world_get_object_section_data_2_boundary() {
        const ENTRY: u32 = 0x003a_6cd8;
        fakes::boundary_mapped(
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

    pair!(new_world_get_sphere_tree_at, a_world_get_sphere_tree_at);

    #[test]
    fn world_get_sphere_tree_at_boundary() {
        const ENTRY: u32 = 0x003a_6ce8;
        fakes::boundary_mapped(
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

    pair!(new_world_get_table_entry, a_world_get_table_entry);

    #[test]
    fn world_get_table_entry_boundary() {
        const ENTRY: u32 = 0x003a_6d00;
        fakes::boundary_mapped(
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
        hold_live::<World>(c, G_WORLD);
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
        new_world_get_section_mission_count,
        a_world_get_section_mission_count
    );

    #[test]
    fn world_get_section_mission_count_boundary() {
        const ENTRY: u32 = 0x003a_6c68;
        fakes::boundary(new_world_get_section_mission_count, 40, &|c, seed| {
            setup_section_getter(c, seed, ENTRY)
        });
    }

    // --- World_GetSectionMissions. -------------------------------------------------------------

    pair!(new_world_get_section_missions, a_world_get_section_missions);

    #[test]
    fn world_get_section_missions_boundary() {
        const ENTRY: u32 = 0x003a_6c98;
        fakes::boundary(new_world_get_section_missions, 40, &|c, seed| {
            setup_section_getter(c, seed, ENTRY)
        });
    }

    // --- World_ResetSections. ------------------------------------------------------------------
    // Branches reached: section count 0 (immediate exit), 1, 2, 3 and 0x101 (multi-section loop,
    // high-byte section index with low-byte table indexing); resident false/true; section sub
    // count -1, 0, 1, 2, 3; table entry null/nonnull; sub-entry word 0, low-byte-only (high bits
    // zero), and encoded pointers with low byte 0, 1, 3 and 7; word8 marking with zero, all ones,
    // 0x80000001 and random high-bit patterns; inner loop back edge (another sub-entry). An event at
    // each of the two loop heads, delivered with and without an unwind.

    pair_void!(new_world_reset_sections, a_world_reset_sections);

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
        hold_live::<World>(c, R_WORLD);
        put32(c, R_A, R_B);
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
        maybe_stale::<SectionCache>(c, &mut r, R_A);
    }

    #[test]
    fn world_reset_sections_boundary() {
        fakes::boundary(new_world_reset_sections, 96, &|c, seed| {
            setup_reset_sections(c, seed);
        });
    }

    /// Run to the end, and keep how often it was resumed at each head.
    fn drive_reset(c: &mut Cpu, f: GuestFn) {
        take_resumes();
        drive(c, f);
        let resumes = take_resumes();
        for (at, head) in [(0, RESET_BODY_HEAD), (4, RESET_SUB_HEAD)] {
            let count = resumes.get(&head).copied().unwrap_or(0);
            put32(c, RESULT + at, count);
            RESET_RESUMES.with(|r| *r.borrow_mut().entry(head).or_default() += count);
        }
    }

    thread_local! {
        static RESET_RESUMES: RefCell<BTreeMap<u32, u32>> = const { RefCell::new(BTreeMap::new()) };
    }

    /// An event at either loop head: the walk goes on where it stopped.
    #[test]
    fn world_reset_sections_resumes() {
        fakes::boundary(
            |c| drive_reset(c, a_world_reset_sections),
            192,
            &|c, seed| {
                setup_reset_sections(c, seed % 96);
                // The entry a walk of several goes on with.
                set_sub(c, 1, 1, encoded(target_ptr(6), 1));
                let mut r = Rng(0x3a_6800 ^ (seed as u64) << 20);
                let gp = c.g[GP];
                c.g[RA][0] = u64::from(difftest::RA);
                schedule(c, &mut r, seed / 12, RESET_ENTRY);
                c.g[GP] = gp;
                c.next_event = u64::MAX;
                put32(c, CFG_EVENT_AFTER, 1 + seed / 96);
            },
        );
        let resumes = RESET_RESUMES.with(|r| r.take());
        assert!(resumes.values().all(|&n| n > 0), "{resumes:x?}");
    }

    // --- World_GetSectionShutdownFuncCount. ----------------------------------------------------

    pair!(
        new_world_get_section_shutdown_func_count,
        a_world_get_section_shutdown_func_count
    );

    #[test]
    fn world_get_section_shutdown_func_count_boundary() {
        const ENTRY: u32 = 0x003a_6ba8;
        fakes::boundary(new_world_get_section_shutdown_func_count, 40, &|c, seed| {
            setup_section_getter(c, seed, ENTRY)
        });
    }

    // --- World_GetSectionShutdownFuncs. -------------------------------------------------------

    pair!(
        new_world_get_section_shutdown_funcs,
        a_world_get_section_shutdown_funcs
    );

    #[test]
    fn world_get_section_shutdown_funcs_boundary() {
        const ENTRY: u32 = 0x003a_6bd8;
        fakes::boundary(new_world_get_section_shutdown_funcs, 40, &|c, seed| {
            setup_section_getter(c, seed, ENTRY)
        });
    }

    // --- World_GetSectionProcessCount. --------------------------------------------------------

    pair!(
        new_world_get_section_process_count,
        a_world_get_section_process_count
    );

    #[test]
    fn world_get_section_process_count_boundary() {
        const ENTRY: u32 = 0x003a_6c08;
        fakes::boundary(new_world_get_section_process_count, 40, &|c, seed| {
            setup_section_getter(c, seed, ENTRY)
        });
    }

    // --- World_GetSectionProcesses. -----------------------------------------------------------

    pair!(
        new_world_get_section_processes,
        a_world_get_section_processes
    );

    #[test]
    fn world_get_section_processes_boundary() {
        const ENTRY: u32 = 0x003a_6c38;
        fakes::boundary(new_world_get_section_processes, 40, &|c, seed| {
            setup_section_getter(c, seed, ENTRY)
        });
    }

    // --- World_Load. ---------------------------------------------------------------------------
    // The old body runs for real with the generated `cBXString` family (so its string is real);
    // allocation, free, `memcpy` and `strlen` leaves and the cache/script-cache/painter callees
    // answer from here. The typed side keeps the string as a Rust value, so the map drops the
    // records of the `cBXString` entry points and what they call among themselves; what those wrote
    // stays in the whole-RAM diff, and the leaf calls are compared in order. Branches: name null,
    // empty, short, longer (with stray upper lane bits), `gp + 0xda0` as the shared empty string or
    // a static string of its own (an empty name then answers that string and `dtor` frees its
    // block), section counts 0..5 forwarded to the script cache and the painter. Not reached:
    // callee unwinds (the deterministic boundary fake never unwinds).

    const LD_WORLD: u32 = F + 0x1000;
    const LD_CACHE: u32 = F + 0x1100;
    const LD_WSC: u32 = F + 0x1200;
    const LD_PAINTER: u32 = F + 0x1300;
    const LD_NAME: u32 = F + 0x1400;
    const LD_ALT: u32 = F + 0x1500;
    const LD_NEXT: u32 = CFG + 0x10;
    const LD_HEAP: u32 = F + 0x8000;
    /// What the fakes were given: the cache's chunk, the script cache's and the painter's count.
    const LD_CHUNK: u32 = F + 0x1600;
    const LD_WSC_COUNT: u32 = F + 0x1608;
    const LD_PAINTER_COUNT: u32 = F + 0x1610;
    const EMPTY_STRING: u32 = 0x0048_dcd4;
    const GP_EMPTY_STRING: u32 = 0xda0;

    fn fake_alloc_named(c: &mut Cpu) {
        gated!(
            c,
            fake_alloc_named,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let p = c.bus.read32(LD_NEXT);
        c.bus.write32(LD_NEXT, p.wrapping_add(0x80));
        answer(c, p as u64);
    }

    fn fake_free(c: &mut Cpu) {
        gated!(c, fake_free, ssx3_game_base::difftest::fakes::deleted_body);
        answer(c, 0);
    }

    fn fake_memcpy(c: &mut Cpu) {
        gated!(
            c,
            fake_memcpy,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = u32::min(c.g[A2][0] as u32, 0x400);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        answer(c, c.g[A0][0]);
    }

    fn fake_strlen(c: &mut Cpu) {
        gated!(
            c,
            fake_strlen,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let ptr = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x400 && c.bus.read8(ptr.wrapping_add(n)) != 0 {
            n += 1;
        }
        answer(c, n as u64);
    }

    /// `FILE_loadz` (0x3e1908): answers the fixture block (`CFG + 0x20`), and records its path.
    fn fake_file_loadz(c: &mut Cpu) {
        gated!(
            c,
            fake_file_loadz,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let path = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x40 {
            let b = c.bus.read8(path.wrapping_add(n));
            c.bus.write8(CFG + 0x100 + n, b);
            if b == 0 {
                break;
            }
            n += 1;
        }
        let a1 = c.g[A1][0];
        c.bus.write64(CFG + 0x80, a1);
        let file = c.bus.read64(CFG + 0x20);
        answer(c, file);
    }

    fn fake_cache_reset(c: &mut Cpu) {
        gated!(
            c,
            fake_cache_reset,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        answer(c, 0);
    }

    /// Records its chunk argument (the boundary comparison stops at the last nonzero argument).
    fn fake_cache_load(c: &mut Cpu) {
        gated!(
            c,
            fake_cache_load,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.bus.write64(LD_CHUNK, c.g[A2][0]);
        answer(c, 0);
    }

    fn fake_wscript_alloc(c: &mut Cpu) {
        gated!(
            c,
            fake_wscript_alloc,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.bus.write64(LD_WSC_COUNT, c.g[A1][0]);
        answer(c, 0);
    }

    fn fake_painter_resize(c: &mut Cpu) {
        gated!(
            c,
            fake_painter_resize,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.bus.write64(LD_PAINTER_COUNT, c.g[A1][0]);
        answer(c, 0);
    }

    fn arm_load(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7e30, fake_alloc_named);
            hook(0x0031_7e98, fake_free);
            hook(0x0041_605c, fake_memcpy);
            hook(0x0041_6810, fake_strlen);
            hook(0x003e_1908, fake_file_loadz);
            hook(0x003a_7f90, fake_cache_reset);
            hook(0x003a_7fc0, fake_cache_load);
            hook(0x003a_9800, fake_get_section_count);
            hook(0x003a_c800, fake_wscript_alloc);
            hook(0x002b_b1d0, fake_painter_resize);
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// The functions that run real code in this test: the `cBXString` family and the leaves and
    /// callees above (everything else is a fake callee).
    fn load_table() -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<ssx3_ee_rt::funcs::FnEntry>> =
            std::sync::OnceLock::new();
        TABLE
            .get_or_init(|| {
                const REAL: [u32; 23] = [
                    0x002b_b1d0,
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
                    0x003a_7f90,
                    0x003a_7fc0,
                    0x003a_9800,
                    0x003a_c800,
                    0x0041_605c,
                    0x0041_6810,
                ];
                ssx3_game_base::ports::ranges()
                    .iter()
                    .filter(|e| REAL.contains(&e.start))
                    .copied()
                    .collect()
            })
            .as_slice()
    }

    fn load_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            // The cBXString entry points and what they call among themselves.
            0x0031_7fe8 | 0x0031_8040 | 0x0031_80b8 | 0x0031_8120 | 0x0031_8188 | 0x0031_81e8
            | 0x0031_8260 | 0x0031_82d8 | 0x0031_83d8 | 0x0031_8448 | 0x0031_84e8 | 0x0031_8540
            | 0x0031_8630 | 0x0031_86d0 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn put_text(c: &mut Cpu, a: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(a.wrapping_add(i as u32), *b);
        }
        c.bus.write8(a.wrapping_add(text.len() as u32), 0);
    }

    /// A static string: negative count, length and capacity words, the characters.
    fn put_static_string(c: &mut Cpu, text_at: u32, text: &[u8]) {
        put32(c, text_at.wrapping_sub(0xc), 0xffff_ffff);
        put32(c, text_at.wrapping_sub(8), text.len() as u32);
        put32(c, text_at.wrapping_sub(4), text.len() as u32);
        put_text(c, text_at, text);
    }

    fn setup_load(c: &mut Cpu, seed: u32) {
        ssx3_ee_rt::funcs::register_functions(load_table());
        let mut r = prepare(c, seed, 0x003a_6ae0);
        // The second count differs from the first; both are 0 in some seeds.
        put32(c, CFG_COUNT, seed % 6);
        put32(c, CFG_COUNT_STEP, 1 + seed / 6 % 5);
        put32(c, LD_NEXT, LD_HEAP);
        put_static_string(c, EMPTY_STRING, b"");
        put_static_string(c, LD_ALT, b"alt");
        let empty = if (seed >> 3) & 1 != 0 {
            LD_ALT
        } else {
            EMPTY_STRING
        };
        put32(c, GAME_GP.wrapping_add(GP_EMPTY_STRING), empty);
        put32(c, LD_WORLD, LD_CACHE);
        put32(c, LD_WORLD + 4, LD_WSC);
        put32(c, LD_WORLD + 8, LD_PAINTER);
        hold_live::<World>(c, LD_WORLD);
        let name: u64 = match (seed >> 4) % 4 {
            0 => 0,
            1 => {
                put_text(c, LD_NAME, b"");
                LD_NAME as u64
            }
            2 => {
                put_text(c, LD_NAME, b"ab");
                LD_NAME as u64
            }
            _ => {
                put_text(c, LD_NAME, b"mesablanca1_long");
                LD_NAME as u64 | high_bits(&mut r, seed)
            }
        };
        c.g[A0][0] = LD_WORLD as u64 | high_bits(&mut r, seed >> 2);
        c.g[A1][0] = name;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = 0;
    }

    pair_void!(new_world_load, a_world_load);

    #[test]
    fn world_load_boundary() {
        fakes::in_child(module_path!(), "world_load_boundary", || {
            fakes::boundary_mapped(
                new_world_load,
                48,
                &|c, seed| {
                    setup_load(c, seed);
                    arm_load(c);
                },
                load_map,
                &[],
            );
        });
    }

    // --- World_SdbHasSections (0x3a6948). ------------------------------------------------------
    // Branches: the loaded block null, with a wrong header tag, or with tag 0x3800 and header
    // counts 0..3; entry counts 0, negative (high word set) and 1..3; names that match a header
    // after upper-casing, match none, or are empty; the found flag set only on a match and the
    // answer sticky over later entries; the block freed whenever it is non-null. The `cBXString`
    // family, `strcmp` and `cBXString_MakeUpper` run real on the old side (child process); the
    // typed side runs the owned value cores, and the BX entry points are dropped from both logs.

    const SDB_FILE: u32 = F + 0xa000;
    const SDB_ENTRIES: u32 = F + 0x1600;
    const SDB_NAMES: u32 = F + 0x1700;

    fn sdb_table() -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<ssx3_ee_rt::funcs::FnEntry>> =
            std::sync::OnceLock::new();
        TABLE
            .get_or_init(|| {
                const REAL: [u32; 17] = [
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
                    0x0031_8d28,
                ];
                ssx3_game_base::ports::ranges()
                    .iter()
                    .filter(|e| {
                        REAL.contains(&e.start)
                            || e.start == 0x0041_65a8
                            || e.start == 0x0041_605c
                            || e.start == 0x0041_6810
                    })
                    .copied()
                    .collect()
            })
            .as_slice()
    }

    fn sdb_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0031_7fe8 | 0x0031_8040 | 0x0031_80b8 | 0x0031_8120 | 0x0031_8188 | 0x0031_81e8
            | 0x0031_8260 | 0x0031_82d8 | 0x0031_83d8 | 0x0031_8448 | 0x0031_84e8 | 0x0031_8540
            | 0x0031_8630 | 0x0031_86d0 | 0x0031_8d28 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn setup_sdb(c: &mut Cpu, seed: u32) {
        ssx3_ee_rt::funcs::register_functions(sdb_table());
        let mut r = prepare(c, seed, 0x003a_6948);
        put32(c, LD_NEXT, LD_HEAP);
        put_static_string(c, EMPTY_STRING, b"");
        put_static_string(c, LD_ALT, b"alt");
        let empty = if (seed >> 3) & 1 != 0 {
            LD_ALT
        } else {
            EMPTY_STRING
        };
        put32(c, GAME_GP.wrapping_add(GP_EMPTY_STRING), empty);
        for ch in b'a'..=b'z' {
            c.bus.write8(0x0049_9c81u32.wrapping_add(ch as u32), 2);
        }
        put_text(c, LD_NAME, b"mesablanca1");
        put_text(c, 0x004a_47c0, b"data/");
        put_text(c, 0x004a_47c8, b".sdb");
        let headers = (seed / 4) % 4;
        let kind = seed % 4;
        let file = if kind == 0 { 0 } else { SDB_FILE };
        c.bus.write64(CFG + 0x20, file as u64);
        c.bus
            .write16(SDB_FILE, if kind == 1 { 0x3801 } else { 0x3800 });
        put32(c, SDB_FILE + 8, headers);
        for h in 0..3u32 {
            let at = SDB_FILE + 0x50 + 0x58 * h;
            put_text(c, at, [&b"MESA"[..], b"PEAK2", b"LODGE"][h as usize]);
        }
        let names: [&[u8]; 4] = [b"mesa", b"lodge", b"nothere", b""];
        for k in 0..3u32 {
            let text = names[((seed / 16 + k) % 4) as usize];
            put_text(c, SDB_NAMES + 0x20 * k, text);
            put32(c, SDB_ENTRIES + 8 * k, SDB_NAMES + 0x20 * k);
            put32(c, SDB_ENTRIES + 8 * k + 4, 0xdead_beef);
        }
        let count: u64 =
            [0u64, 1, 2, 3, 0xffff_ffff, 0xffff_ffff_0000_0002][((seed / 64) % 6) as usize];
        c.g[A0][0] = LD_NAME as u64 | high_bits(&mut r, seed);
        c.g[A1][0] = count;
        c.g[A2][0] = SDB_ENTRIES as u64 | high_bits(&mut r, seed >> 1);
        c.g[A3][0] = 0;
    }

    pair!(new_world_sdb_has_sections, a_world_sdb_has_sections);

    #[test]
    fn world_sdb_has_sections_boundary() {
        fakes::in_child(module_path!(), "world_sdb_has_sections_boundary", || {
            fakes::boundary_mapped(
                new_world_sdb_has_sections,
                384,
                &|c, seed| {
                    setup_sdb(c, seed);
                    arm_load(c);
                },
                sdb_map,
                &[],
            );
        });
    }

    /// Each call unwinds, the ones inside the two string functions as well (which the typed
    /// function runs itself).
    #[test]
    fn world_load_unwinds() {
        fakes::in_child(module_path!(), "world_load_unwinds", || {
            fakes::boundary_mapped_unwinding(
                new_world_load,
                160,
                10,
                &|c, seed| {
                    setup_load(c, seed);
                    arm_load(c);
                },
                load_map,
                &[],
            );
        });
    }
}
