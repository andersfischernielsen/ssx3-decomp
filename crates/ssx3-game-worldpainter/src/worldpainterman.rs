//! `worldpainterman` (world painter manager), native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-worldpainterman-1`): constructor, destructor, the paint-map debug
//! overlay, the file-array helpers and the debug-printf stub.
//!
//! `cWorldPainterMan` (`WpMan`: `m_uiNumSections`, `m_pCache`) and its sections (`WpSection`,
//! 0xc each) are typed state (`ssx3_game_base::world_painter`): the constructor adopts the
//! manager, `WPFile_ctor` each section, and every field is read and written through
//! `read_wp_man`/`with_wp_man` and `read_wp_section` (typed when live, the guest bytes
//! otherwise). The `new[]` cookie before the sections (the count word at `cache - 0x10`) is no
//! object's and stays a guest word. The debug overlay walks the current course's section
//! (`m_pCache[gp+0x770]`, never range-checked: an address-keyed view), its header (`tWPHeader`,
//! a file image that stays guest: layer count `+4`, inline layer array `+8`), the selected
//! layer's quadtree at `+0` and the tree's scale/origin/root/nodes at `+0`, `+4`, `+8`, `+0x14`,
//! `+0x20`. It pushes/pops the graphics manager's `0x14`-byte render state at `gp+0x2a90`
//! (+0xe84 top pointer, template `0x501420`). Calls into code that is still register-level stay
//! `call_full` calls by address (whole 64-bit argument lanes, whole `v0`); same-unit calls remain
//! guest calls so the boundary call logs match the generated twins.
//!
//! Floats: the debug overlay's bounds use `FpuF32` (`div.s`, `add.s`, `cvt.w.s`, `cvt.s.w`, the
//! same truncating order as the generated body). Not reproduced on purpose: cycle charges, guest
//! stack frames and saved registers, the old `ldl`/`ldr` scratch registers of the render-state
//! copy (the same 0x14 bytes are read before being written, bytewise), the debug-printf varargs
//! save area (no caller can observe it), stale argument lanes for callees that ignore them, and
//! the event back-edge hooks in the file loops (a native loop charges no cycles). The overlay's
//! scratch frame stays: it holds the five vertex records and the two corner vectors that
//! `WorldPainter_DebugDrawNode` (register level) reads through `a3`, `t0` and `t1`. Kernel
//! services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;
use ssx3_game_base::world::world_painter_man;
use ssx3_game_base::world_painter::{
    WpSection, adopt_wp_man, read_wp_man, read_wp_section, section_addr, with_wp_man,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `WPFile_dtor(entry, flags)` (a `cWorldPainterSection` destructor).
const WP_FILE_DTOR: u32 = 0x002b_b390;
/// `WPFile_ctor(entry)`.
const WP_FILE_CTOR: u32 = 0x002b_b370;
/// `operator new(size, tag, flags, d)` with a named tag.
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `operator delete(ptr)`.
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `EA_MemFree(ptr)`.
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `WPFile_PollLoad(entry)`.
const WP_FILE_POLL_LOAD: u32 = 0x002b_b3f0;
/// `WPFile_BeginLoad(entry, arg)`.
const WP_FILE_BEGIN_LOAD: u32 = 0x002b_b4d8;
/// `WPFile_SetData(entry, index, arg)`.
const WP_FILE_SET_DATA: u32 = 0x002b_b570;
/// `WorldPainter_DebugDrawNode(man, tree, node, quad, min, max)`.
const DEBUG_DRAW_NODE: u32 = 0x002b_b928;
/// `cWorldPainterMan_DebugDrawCurrent(man)`.
const DEBUG_DRAW_CURRENT: u32 = 0x002b_b6e0;

// --- Guest layouts and constants. --------------------------------------------------------------

/// The section stride (`sizeof(cWorldPainterSection)`), for the fixtures.
#[cfg(test)]
const FILE_STRIDE: u32 = 0x0c;
/// The `new[]` cookie before the first section (`0x10` bytes, the count word at its start).
const FILE_HEADER: u32 = 0x10;
/// The cookie's count word is at `cache - 0x10` (a guest word: no object owns it).
const FILE_COUNT_BACK: u32 = 0x10;
/// Named allocation tag and flags for the file array.
const FILE_ALLOC_TAG: u64 = 0x0048_3c68;
const FILE_ALLOC_FLAGS: u64 = 0x2000_0000;

/// Debug overlay globals and section/header/layer/tree fields.
const GP_OVERLAY_ENABLED: u32 = 0x13c4;
const GP_COURSE: u32 = 0x770;
const GP_LAYER_WANT: u32 = 0x13c8;
const GP_GRAPHICS_MAN: u32 = 0x2a90;

/// `cWorldPainterSection::m_pWPHeader`, for the fixtures.
#[cfg(test)]
const SECTION_HEADER: u32 = 0x08;
/// `tWPHeader` (the region file, guest): layer count and inline layer array.
const HEADER_LAYER_COUNT: u32 = 0x04;
const HEADER_LAYERS: u32 = 0x08;
const LAYER_TREE: u32 = 0x00;

const TREE_SCALE: u32 = 0x00;
const TREE_MIN_X: u32 = 0x04;
const TREE_MIN_Y: u32 = 0x08;
const TREE_ROOT: u32 = 0x14;
const TREE_NODES: u32 = 0x20;

const GFX_STATE_TOP: u32 = 0xe84;
const STATE_TEMPLATE: u32 = 0x0050_1420;
const STATE_SIZE: u32 = 0x14;

const FRAME_SIZE: u32 = 0x130;
const FRAME_MIN_CORNER: u32 = 0xf0;
const FRAME_MAX_CORNER: u32 = 0x100;
const VERTEX_SIZE: u32 = 0x30;
const VERTEX_COUNT: u32 = 5;
const VERTEX_Z_OFF: u32 = 0x08;
const VERTEX_R: u32 = 0x10;
const VERTEX_G: u32 = 0x14;
const VERTEX_B: u32 = 0x18;
const VERTEX_A: u32 = 0x1c;
const VERTEX_Z_ONE: u64 = 0x3f80_0000;
const CORNER_X: u32 = 0x00;
const CORNER_Y: u32 = 0x04;
const CORNER_Z: u32 = 0x08;
const CORNER_W: u32 = 0x0c;
const CORNER_W_ONE: u64 = 0x3f80_0000;

/// `World` chain used by `cWorldPainterMan_DebugDraw`.
const GP_WORLD: i32 = -0x848;
const WORLD_PAINTER_MAN: u32 = 0x84;
#[cfg(test)]
const MAN_CURRENT_PAINTER: u32 = 0x10;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Copy a 0x14-byte render state: read all bytes first (the old `ldl`/`ldr` pairs read both
/// doublewords and the trailing word before the `sdl`/`sdr` stores), then write them.
fn copy_render_state(c: &mut Cpu, src: u32, dst: u32) {
    let mut bytes = [0u8; STATE_SIZE as usize];
    for i in 0..STATE_SIZE {
        bytes[i as usize] = c.bus.read8(src.wrapping_add(i));
    }
    for i in 0..STATE_SIZE {
        c.bus.write8(dst.wrapping_add(i), bytes[i as usize]);
    }
}

/// The manager's `m_pCache` (typed when live, else the guest word).
fn cache_of(c: &mut Cpu, this: u32) -> u32 {
    read_wp_man(c, this, |m| m.cache)
}

/// Destroy the section array `m_pCache`: walk the sections from the last down to the first
/// through `WPFile_dtor`, reading `m_pCache` again each round (the destructor can rebind it),
/// then free the `new[]` block (the cookie `0x10` bytes below the first section). The section
/// count comes from the cookie, which stays a guest word.
fn destroy_files(c: &mut Cpu, this: u32) -> R<()> {
    let arr = cache_of(c, this);
    if arr == 0 {
        return Ok(());
    }
    let count = rd32(c, arr.wrapping_sub(FILE_COUNT_BACK));
    let end = section_addr(arr, count);
    if arr != end {
        let mut i = count.wrapping_sub(1);
        loop {
            let p = section_addr(arr, i);
            call_full(c, WP_FILE_DTOR, [sx(p) as u64, 0, 0, 0, 0, 0, 0, 0])?;
            let more = cache_of(c, this) != p;
            i = i.wrapping_sub(1);
            if !more {
                break;
            }
        }
    }
    let cur = cache_of(c, this);
    call_full(
        c,
        EA_MEM_FREE,
        [
            sx(cur.wrapping_sub(FILE_HEADER)) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- cWorldPainterMan_ctor (0x2bb130). ---------------------------------------------------------

/// `cWorldPainterMan* cWorldPainterMan_ctor(cWorldPainterMan* self)` (0x2bb130): adopt the
/// manager (its creator: the 8-byte block `cWorld::cWorld` allocates), clear `m_pCache` and
/// return the whole incoming `self` lane. `m_uiNumSections` keeps what the block held.
pub fn world_painter_man_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    adopt_wp_man(c, this);
    with_wp_man(c, this, |m| m.cache = 0);
    this_full
}

// --- cWorldPainterMan_DebugDrawCurrent (0x2bb6e0). --------------------------------------------

/// `void cWorldPainterMan_DebugDrawCurrent(cWorldPainterMan* man)` (0x2bb6e0): the paint-map
/// debug overlay. When enabled (`gp+0x13c4`), take the current course's section
/// (`this->sections[gp+0x770]`, stride 0xc), its header pointer (`+8`), clamp the wanted layer
/// (`gp+0x13c8`) to `0..count-1`, follow the layer's tree (`+0`), push the template render state
/// (`0x501420`) over the graphics manager's `+0xe84` stack, clear five `0x30`-byte vertex records,
/// compute the tree bounds (`origin`, `origin + 32768/scale`) into the frame's corner vectors,
/// draw the root node and pop the render state.
pub fn world_painter_man_debug_draw_current(c: &mut Cpu, this_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(GP_OVERLAY_ENABLED)) == 0 {
        return Ok(());
    }
    let this = this_full as u32;
    let course = rd32(c, gp.wrapping_add(GP_COURSE));
    let sets = cache_of(c, this);
    let section = section_addr(sets, course);
    if section == 0 {
        return Ok(());
    }
    let header = read_wp_section(c, section, |s| s.header);
    let layers = header.wrapping_add(HEADER_LAYERS);
    if layers == 0 {
        return Ok(());
    }
    let count_m1 = rd32(c, header.wrapping_add(HEADER_LAYER_COUNT)).wrapping_sub(1) as i32 as i64;
    let want = rd32(c, gp.wrapping_add(GP_LAYER_WANT)) as i32 as i64;
    let idx = want.max(0).min(count_m1);
    let layer = rd32(c, layers.wrapping_add((idx as u32).wrapping_mul(4)));
    if layer == 0 {
        return Ok(());
    }
    let tree_full = c.lw(layer.wrapping_add(LAYER_TREE));
    let rc = rd32(c, gp.wrapping_add(GP_GRAPHICS_MAN));
    if tree_full == 0 {
        return Ok(());
    }
    let tree = tree_full as u32;

    // Push the current render state one slot up, then install the template.
    let top = rd32(c, rc.wrapping_add(GFX_STATE_TOP));
    copy_render_state(c, top, top.wrapping_add(STATE_SIZE));
    let prev = rd32(c, rc.wrapping_add(GFX_STATE_TOP));
    let new_top = prev.wrapping_add(STATE_SIZE);
    c.sw(rc.wrapping_add(GFX_STATE_TOP), sx(new_top) as u64);
    copy_render_state(c, STATE_TEMPLATE, new_top);

    with_frame(c, FRAME_SIZE, |c, frame| {
        // Five vertex records: xyz 0 / z 1.0, colour (0, 0xff, 0, 0xff) in the old layout.
        for i in 0..VERTEX_COUNT {
            let v = frame.wrapping_add(VERTEX_SIZE.wrapping_mul(i));
            c.sw(v, 0);
            c.sw(v.wrapping_add(4), 0);
            c.sw(v.wrapping_add(VERTEX_Z_OFF), VERTEX_Z_ONE);
            c.sw(v.wrapping_add(0x0c), 0);
            c.sw(v.wrapping_add(VERTEX_R), 0);
            c.sw(v.wrapping_add(VERTEX_G), 0xff);
            c.sw(v.wrapping_add(VERTEX_B), 0);
            c.sw(v.wrapping_add(VERTEX_A), 0xff);
        }

        // Bounds in FPU order: origin and origin + 32768/scale, each truncated to int and back.
        let minx = FpuF32(rd32(c, tree.wrapping_add(TREE_MIN_X)));
        let miny = FpuF32(rd32(c, tree.wrapping_add(TREE_MIN_Y)));
        let minx_i = FpuF32::from_i32(minx.to_i32());
        let miny_i = FpuF32::from_i32(miny.to_i32());
        let scale = FpuF32(rd32(c, tree.wrapping_add(TREE_SCALE)));
        let span = FpuF32::from_f32(32768.0).div(scale);
        let maxx_i = FpuF32::from_i32((span + minx).to_i32());
        let maxy_i = FpuF32::from_i32((span + miny).to_i32());

        let min_corner = frame.wrapping_add(FRAME_MIN_CORNER);
        c.sw(min_corner.wrapping_add(CORNER_X), minx_i.0 as u64);
        c.sw(min_corner.wrapping_add(CORNER_Y), miny_i.0 as u64);
        c.sw(min_corner.wrapping_add(CORNER_Z), 0);
        c.sw(min_corner.wrapping_add(CORNER_W), CORNER_W_ONE);
        let max_corner = frame.wrapping_add(FRAME_MAX_CORNER);
        c.sw(max_corner.wrapping_add(CORNER_X), maxx_i.0 as u64);
        c.sw(max_corner.wrapping_add(CORNER_Y), maxy_i.0 as u64);
        c.sw(max_corner.wrapping_add(CORNER_Z), 0);
        c.sw(max_corner.wrapping_add(CORNER_W), CORNER_W_ONE);

        let root = c.lhu(tree.wrapping_add(TREE_ROOT)) as u32;
        let nodes = c.lw(tree.wrapping_add(TREE_NODES)) as u32;
        let node = sx(nodes.wrapping_add(root << 3)) as u64;
        let sp_full = c.g[SP][0];
        call_full(
            c,
            DEBUG_DRAW_NODE,
            [
                this_full,
                tree_full,
                node,
                sp_full,
                sx(frame.wrapping_add(FRAME_MIN_CORNER)) as u64,
                sx(frame.wrapping_add(FRAME_MAX_CORNER)) as u64,
                0,
                0,
            ],
        )?;
        Ok(())
    })?;

    let top = rd32(c, rc.wrapping_add(GFX_STATE_TOP));
    c.sw(
        rc.wrapping_add(GFX_STATE_TOP),
        sx(top.wrapping_sub(STATE_SIZE)) as u64,
    );
    Ok(())
}

// --- cWorldPainterMan_DebugDraw (0x2bb6b8). ----------------------------------------------------

/// `void cWorldPainterMan_DebugDraw(void)` (0x2bb6b8): follow
/// `*(gp-0x848) -> *(world+0x84) -> *(man+0x10)`, then call
/// `cWorldPainterMan_DebugDrawCurrent(*(painter+8), painter)`.
pub fn world_painter_man_debug_draw(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_add(GP_WORLD as u32)) as u32;
    let man = c.lw(world.wrapping_add(WORLD_PAINTER_MAN)) as u32;
    let painter_full = sx(c.read_object::<GameModule, _>(man, |g| g.world));
    let painter = painter_full as u32;
    let nodes_full = sx(world_painter_man(c, painter));
    call_full(
        c,
        DEBUG_DRAW_CURRENT,
        [nodes_full, painter_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cWorldPainterMan_dtor (0x2bb140). ---------------------------------------------------------

/// `void cWorldPainterMan::~cWorldPainterMan(int flags)` (0x2bb140): destroy and free the file
/// array at `this+4`, then delete the whole incoming `this` when `flags & 1`.
pub fn world_painter_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    destroy_files(c, this)?;
    if (flags_full & 1) != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cWorldPainterMan_AllocFiles (0x2bb1d0). ---------------------------------------------------

/// `void cWorldPainterMan_AllocFiles(cWorldPainterMan* self, int n)` (0x2bb1d0): destroy the old
/// section array, store `n` in `m_uiNumSections`, allocate `n * 0xc + 0x10` bytes with the
/// `new[]` count word in front, construct `n` sections (the loop tests the whole incoming `n` for
/// zero and walks the low word down to -1), and publish the new array in `m_pCache`.
pub fn world_painter_man_alloc_files(c: &mut Cpu, this_full: u64, n_full: u64) -> R<()> {
    let this = this_full as u32;
    destroy_files(c, this)?;
    let n = n_full as u32;
    with_wp_man(c, this, |m| m.num_sections = n);
    let size = sx(n.wrapping_mul(WpSection::SIZE).wrapping_add(FILE_HEADER));
    let alloc = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size as u64, FILE_ALLOC_TAG, FILE_ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let block = alloc as u32;
    let array = block.wrapping_add(FILE_HEADER);
    // The `new[]` cookie: a guest word before the sections.
    c.sw(block, n_full);
    if n_full != 0 {
        let mut left = n.wrapping_sub(1);
        let mut k = 0u32;
        loop {
            let entry = sx(section_addr(array, k));
            call_full(c, WP_FILE_CTOR, [entry, 0, 0, 0, 0, 0, 0, 0])?;
            let more = left != 0;
            left = left.wrapping_sub(1);
            k = k.wrapping_add(1);
            if !more {
                break;
            }
        }
    }
    with_wp_man(c, this, |m| m.cache = array);
    Ok(())
}

// --- cWorldPainterMan_Update (0x2bb2b8). -------------------------------------------------------

/// `void cWorldPainterMan_Update(cWorldPainterMan* self)` (0x2bb2b8): call
/// `WPFile_PollLoad(section)` for each section, reading `m_uiNumSections` and `m_pCache` again
/// after every call (`i` sign-extended from 32 bits and compared unsigned against the
/// sign-extended count). One manager read per round: the old body read the cache at the top of
/// the next round, with nothing in between.
pub fn world_painter_man_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let (count, mut cache) = read_wp_man(c, this, |m| (m.num_sections, m.cache));
    if count == 0 {
        return Ok(());
    }
    let mut i: u64 = 0;
    let mut k: u32 = 0;
    loop {
        i = sx((i as u32).wrapping_add(1)) as u64;
        let entry = sx(section_addr(cache, k));
        call_full(c, WP_FILE_POLL_LOAD, [entry, 0, 0, 0, 0, 0, 0, 0])?;
        let (count, next) = read_wp_man(c, this, |m| (m.num_sections, m.cache));
        let more = i < sx(count);
        k = k.wrapping_add(1);
        if !more {
            break;
        }
        cache = next;
    }
    Ok(())
}

// --- cWorldPainterMan_LoadFile (0x2bb318). -----------------------------------------------------

/// `void cWorldPainterMan_LoadFile(cWorldPainterMan* self, int index, int arg)` (0x2bb318):
/// `WPFile_BeginLoad(self->files + index * 0xc, arg)`, forwarding the whole incoming argument
/// lane (and the stale `a2` copy the generated call leaves beside `a1`).
pub fn world_painter_man_load_file(
    c: &mut Cpu,
    this_full: u64,
    index_full: u64,
    arg_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let entry = sx(section_addr(cache_of(c, this), index_full as u32));
    call_full(
        c,
        WP_FILE_BEGIN_LOAD,
        [entry as u64, arg_full, arg_full, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cWorldPainterMan_SetFileData (0x2bb348). --------------------------------------------------

/// `void cWorldPainterMan_SetFileData(cWorldPainterMan* self, int index, int arg)` (0x2bb348):
/// `WPFile_SetData(self->files + index * 0xc, index, arg)`, forwarding both whole incoming
/// argument lanes.
pub fn world_painter_man_set_file_data(
    c: &mut Cpu,
    this_full: u64,
    index_full: u64,
    arg_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let entry = sx(section_addr(cache_of(c, this), index_full as u32));
    call_full(
        c,
        WP_FILE_SET_DATA,
        [entry as u64, index_full, arg_full, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cWorldPainterMan_DebugPrintf (0x2bbbf8). --------------------------------------------------

/// `cWorldPainterMan_DebugPrintf(first, ...)` (0x2bbbf8): the old body spills the varargs to its
/// stack save area and returns the first argument; the spill is dead, so the native body is the
/// identity on the whole 64-bit first lane.
pub fn world_painter_man_debug_printf(first: u64) -> u64 {
    first
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cworld_painter_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_painter_man_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_painter_man_debug_draw_current(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_man_debug_draw_current(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_world_painter_man_debug_draw(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_man_debug_draw(c);
    done_void(c, ra, r);
}

fn a_cworld_painter_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cworld_painter_man_alloc_files(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_man_alloc_files(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cworld_painter_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_man_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_cworld_painter_man_load_file(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_man_load_file(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_cworld_painter_man_set_file_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_man_set_file_data(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_world_painter_man_debug_printf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_painter_man_debug_printf(arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_b130,
        a_cworld_painter_man_ctor,
        "cWorldPainterMan_ctor",
    ),
    (
        0x002b_b6e0,
        a_world_painter_man_debug_draw_current,
        "cWorldPainterMan_DebugDrawCurrent",
    ),
    (
        0x002b_b6b8,
        a_c_world_painter_man_debug_draw,
        "cWorldPainterMan_DebugDraw",
    ),
    (
        0x002b_b140,
        a_cworld_painter_man_dtor,
        "cWorldPainterMan_dtor",
    ),
    (
        0x002b_b1d0,
        a_cworld_painter_man_alloc_files,
        "cWorldPainterMan_AllocFiles",
    ),
    (
        0x002b_b2b8,
        a_cworld_painter_man_update,
        "cWorldPainterMan_Update",
    ),
    (
        0x002b_b318,
        a_cworld_painter_man_load_file,
        "cWorldPainterMan_LoadFile",
    ),
    (
        0x002b_b348,
        a_cworld_painter_man_set_file_data,
        "cWorldPainterMan_SetFileData",
    ),
    (
        0x002b_bbf8,
        a_c_world_painter_man_debug_printf,
        "cWorldPainterMan_DebugPrintf",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale, store32};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx as sx_test;
    use ssx3_game_base::world::World;
    use ssx3_game_base::world_painter::WpMan;

    const PAINTER_NODES: u32 = 0x08;

    /// Gate word and magic of this module (`target/gate/native/n26/gates.tsv` row `worldpainterman`).
    const GATE: u32 = DATA + 0x3bd0;
    const MAGIC: u32 = 0x5e26_000b;

    /// Private fixture area for this module: 0x01bc_0000 .. 0x01c0_0000.
    const F: u32 = 0x01bc_0000;
    const RESULT: u32 = F + 0x3_e000;
    const JOURNAL: u32 = F + 0x3_e100;
    const MAIL_NEW: u32 = F + 0x3_e300;
    const MAIL_POLL_THIS: u32 = F + 0x3_e308;
    const MAIL_POLL_COUNT: u32 = F + 0x3_e30c;
    const CFG_UNWIND: u32 = F + 0x3_e310;

    const UNWIND_WP_DTOR: u32 = 1 << 0;
    const UNWIND_WP_CTOR: u32 = 1 << 1;
    const UNWIND_NEW: u32 = 1 << 2;
    const UNWIND_DELETE: u32 = 1 << 3;
    const UNWIND_FREE: u32 = 1 << 4;
    const UNWIND_POLL: u32 = 1 << 5;
    const UNWIND_BEGIN: u32 = 1 << 6;
    const UNWIND_SET: u32 = 1 << 7;
    const UNWIND_DRAW_CURRENT: u32 = 1 << 8;
    const UNWIND_DRAW_NODE: u32 = 1 << 9;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, calls);
        c.pc = entry;
        c.g[RA][0] = sx_test(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(CFG_UNWIND, 0);
        arm(c);
        r
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $target:expr, $bit:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                let unwind = c.bus.read32(CFG_UNWIND) & $bit != 0;
                fakes::fake_call(c, $target);
                if unwind {
                    c.pc = 0xdead_0000;
                }
            }
        };
    }

    gated!(
        fake_wp_file_dtor,
        0x002b_b390,
        UNWIND_WP_DTOR,
        ssx3_ee::s08::f_002bb390__generated
    );
    gated!(
        fake_wp_file_ctor,
        0x002b_b370,
        UNWIND_WP_CTOR,
        ssx3_ee::s08::f_002bb370__generated
    );
    gated!(
        fake_operator_delete,
        0x0031_7e50,
        UNWIND_DELETE,
        ssx3_ee::s10::f_00317e50__generated
    );
    gated!(
        fake_mem_free,
        0x0031_7e98,
        UNWIND_FREE,
        ssx3_ee::s10::f_00317e98__generated
    );
    gated!(
        fake_wp_file_begin_load,
        0x002b_b4d8,
        UNWIND_BEGIN,
        ssx3_ee::s08::f_002bb4d8__generated
    );
    gated!(
        fake_wp_file_set_data,
        0x002b_b570,
        UNWIND_SET,
        ssx3_ee::s08::f_002bb570__generated
    );

    /// `operator new(size, tag, flags, d)`: answers the configured whole pointer lane.
    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let unwind = c.bus.read32(CFG_UNWIND) & UNWIND_NEW != 0;
        fakes::fake_call(c, 0x0031_7e30);
        c.g[V0][0] = c.bus.read64(MAIL_NEW);
        if unwind {
            c.pc = 0xdead_0000;
        }
    }

    /// `WPFile_PollLoad(entry)`: optionally rewrites the owning manager's count after the call
    /// (into the live manager when it is typed).
    fn fake_wp_file_poll(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_wp_file_poll),
                ssx3_ee::s08::f_002bb3f0__generated,
            );
        }
        let unwind = c.bus.read32(CFG_UNWIND) & UNWIND_POLL != 0;
        let new_count = c.bus.read32(MAIL_POLL_COUNT);
        fakes::fake_call(c, 0x002b_b3f0);
        if new_count != 0 {
            let this = c.bus.read32(MAIL_POLL_THIS);
            store32(c, this, new_count);
        }
        if unwind {
            c.pc = 0xdead_0000;
        }
    }

    /// `cWorldPainterMan_DebugDrawCurrent(man)` for the wrapper boundary test.
    fn fake_debug_draw_current(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_debug_draw_current),
                ssx3_ee::s08::f_002bb6e0__generated,
            );
        }
        let unwind = c.bus.read32(CFG_UNWIND) & UNWIND_DRAW_CURRENT != 0;
        fakes::fake_call(c, 0x002b_b6e0);
        if unwind {
            c.pc = 0xdead_0000;
        }
    }

    /// `WorldPainter_DebugDrawNode(man, tree, node, quad, min, max)`: journals every argument the
    /// callee consumes (including `a3`, `t0`, `t1` and the data they point at) so the boundary
    /// catches a lost lane the seven-word call log does not record.
    fn fake_debug_draw_node(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_debug_draw_node),
                ssx3_ee::s08::f_002bb928__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        let t0 = c.g[T0][0];
        let t1 = c.g[T1][0];
        let unwind = c.bus.read32(CFG_UNWIND) & UNWIND_DRAW_NODE != 0;
        fakes::fake_call(c, 0x002b_b928);
        c.bus.write64(JOURNAL, a0);
        c.bus.write64(JOURNAL.wrapping_add(8), a1);
        c.bus.write64(JOURNAL.wrapping_add(0x10), a2);
        let mut at = JOURNAL.wrapping_add(0x40);
        for i in 0..VERTEX_COUNT {
            let v = (a3 as u32).wrapping_add(VERTEX_SIZE.wrapping_mul(i));
            for k in 0..8u32 {
                let w = c.bus.read32(v.wrapping_add(4 * k));
                c.bus.write32(at, w);
                at = at.wrapping_add(4);
            }
        }
        for i in 0..4u32 {
            let w = c.bus.read32((t0 as u32).wrapping_add(4 * i));
            c.bus.write32(JOURNAL.wrapping_add(0x100 + 4 * i), w);
        }
        for i in 0..4u32 {
            let w = c.bus.read32((t1 as u32).wrapping_add(4 * i));
            c.bus.write32(JOURNAL.wrapping_add(0x110 + 4 * i), w);
        }
        if unwind {
            c.pc = 0xdead_0000;
        }
    }

    /// Install all hooks once and arm this machine's gate.
    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB370),
                fake_wp_file_ctor,
                prev_cell(fake_wp_file_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB390),
                fake_wp_file_dtor,
                prev_cell(fake_wp_file_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB3F0),
                fake_wp_file_poll,
                prev_cell(fake_wp_file_poll),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB4D8),
                fake_wp_file_begin_load,
                prev_cell(fake_wp_file_begin_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB570),
                fake_wp_file_set_data,
                prev_cell(fake_wp_file_set_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB6E0),
                fake_debug_draw_current,
                prev_cell(fake_debug_draw_current),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB928),
                fake_debug_draw_node,
                prev_cell(fake_debug_draw_node),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:path, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:path, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- cWorldPainterMan_ctor (0x2bb130). -----------------------------------------------------
    // Leaf straight line: the word at this+4 is cleared; high bits of the incoming pointer are
    // returned whole in v0.

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s08::f_002bb130__generated,
        a_cworld_painter_man_ctor
    );

    #[test]
    fn world_painter_man_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_b130, 0);
                let this = F + 0x1000;
                fill(c, &mut r, this, 4);
                c.g[A0][0] = ptr_hi(this, full64(&mut r));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWorldPainterMan_DebugDrawCurrent (0x2bb6e0). ----------------------------------------
    // Branches: overlay disabled; section pointer (course*0xc) wrapping to zero; null layers
    // (header+8 == 0); all layer-clamp cases (want <= 0 with count 1 vs > 1, want in range,
    // want past last, count 0); null layer pointer; null tree pointer; draw path with the render
    // state push/pop, five vertices and bounds journaled through DebugDrawNode (a3/t0/t1 data
    // included); and an unwind from DebugDrawNode (leaving the state pushed).

    pair_void!(
        old_debug_draw_current,
        new_debug_draw_current,
        ssx3_ee::s08::f_002bb6e0__generated,
        a_world_painter_man_debug_draw_current
    );

    #[test]
    fn world_painter_man_debug_draw_current_boundary() {
        fakes::boundary(
            old_debug_draw_current,
            new_debug_draw_current,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_b6e0, 2);
                let gp = |off: i32| GAME_GP.wrapping_add(off as u32);
                c.bus
                    .write32(gp(0x13c4), if seed % 8 == 0 { 0 } else { r.next_u32() | 1 });
                let course = r.next_u32() % 3;
                c.bus.write32(gp(0x770), course);
                let this = F + 0x1000;
                let sets = F + 0x1100;
                let base = if seed % 13 == 5 {
                    (course * FILE_STRIDE).wrapping_neg()
                } else {
                    sets
                };
                c.bus.write32(this + 4, base);
                let header = if seed % 17 == 3 {
                    0xffff_fff8
                } else {
                    F + 0x1200
                };
                c.bus
                    .write32(sets + course * FILE_STRIDE + SECTION_HEADER, header);
                let count = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    _ => 1 + r.next_u32() % 4,
                };
                if header != 0xffff_fff8 {
                    c.bus.write32(header + HEADER_LAYER_COUNT, count);
                }
                c.bus
                    .write32(gp(0x13c8), (r.next_u32() % 9).wrapping_sub(2));
                for i in 0..5u32 {
                    let layer = F + 0x2000 + 0x100 * i;
                    let tree = F + 0x3000 + 0x100 * i;
                    if header != 0xffff_fff8 {
                        c.bus.write32(
                            header + HEADER_LAYERS + 4 * i,
                            if r.next_u32() % 8 == 0 { 0 } else { layer },
                        );
                    }
                    c.bus
                        .write32(layer, if r.next_u32() % 8 == 0 { 0 } else { tree });
                    let scale = 0.5 + (r.next_u32() % 8) as f32 * 0.5;
                    c.bus.write32(tree + TREE_SCALE, scale.to_bits());
                    c.bus.write32(tree + TREE_MIN_X, r.f32(2000.0));
                    c.bus.write32(tree + TREE_MIN_Y, r.f32(2000.0));
                    c.bus.write16(tree + TREE_ROOT, (r.next_u32() % 4) as u16);
                    c.bus.write32(tree + TREE_NODES, F + 0x5000);
                }
                fill(c, &mut r, F + 0x5000, 0x40);
                let rc = F + 0x6000;
                let top = F + 0x7000;
                fill(c, &mut r, top, 16);
                fill(c, &mut r, STATE_TEMPLATE, 5);
                c.bus.write32(rc + GFX_STATE_TOP, top);
                c.bus.write32(gp(0x2a90), rc);
                c.bus.write32(
                    CFG_UNWIND,
                    if seed % 11 == 0 { UNWIND_DRAW_NODE } else { 0 },
                );
                c.g[A0][0] = ptr_hi(this, full64(&mut r));
                // The manager and the course's section are typed in the game.
                maybe_stale::<WpMan>(c, &mut r, this);
                if base == sets {
                    maybe_stale::<WpSection>(c, &mut r, sets + course * FILE_STRIDE);
                }
            },
        );
    }

    // --- cWorldPainterMan_DebugDraw (0x2bb6b8). -----------------------------------------------
    // One guest call chain: gp-0x848 -> world+0x84 -> man+0x10 -> painter+8; also an unwind from
    // DebugDrawCurrent.

    pair_void!(
        old_debug_draw,
        new_debug_draw,
        ssx3_ee::s08::f_002bb6b8__generated,
        a_c_world_painter_man_debug_draw
    );

    #[test]
    fn world_painter_man_debug_draw_boundary() {
        fakes::boundary(old_debug_draw, new_debug_draw, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b6b8, 1);
            let world = F + 0x1000;
            let man = F + 0x1100;
            let painter = F + 0x1200;
            let nodes = F + 0x1300;
            c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
            fill(c, &mut r, world, 0x40);
            c.bus.write32(world + WORLD_PAINTER_MAN, man);
            c.bus.write32(man + MAN_CURRENT_PAINTER, painter);
            c.bus.write32(painter + PAINTER_NODES, nodes);
            hold_live::<World>(c, painter);
            c.bus.write32(
                CFG_UNWIND,
                if seed % 7 == 0 {
                    UNWIND_DRAW_CURRENT
                } else {
                    0
                },
            );
        });
    }

    // --- cWorldPainterMan_dtor (0x2bb140). -----------------------------------------------------
    // Branches: null array; empty array (count 0); 1..3 files destroyed last-first; flags bit 0
    // clear/set with high flag bits; unwinds from the file destructor, free and delete; whole
    // incoming `this` high bits forwarded to delete.

    pair_void!(
        old_dtor,
        new_dtor,
        ssx3_ee::s08::f_002bb140__generated,
        a_cworld_painter_man_dtor
    );

    #[test]
    fn world_painter_man_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b140, 4);
            let this = F + 0x1000;
            fill(c, &mut r, this, 4);
            let arr = if seed % 5 == 0 { 0 } else { F + 0x2010 };
            c.bus.write32(this + 4, arr);
            if arr != 0 {
                c.bus.write32(arr - 0x10, seed % 4);
                fill(c, &mut r, arr - 0xc, 0x40);
            }
            c.bus.write32(this, seed);
            let flags = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_fffe,
                _ => ((r.next_u32() as u64) << 32) | 1,
            };
            c.bus.write32(
                CFG_UNWIND,
                match seed % 11 {
                    0 => UNWIND_WP_DTOR,
                    1 => UNWIND_FREE,
                    2 => UNWIND_DELETE,
                    _ => 0,
                },
            );
            c.g[A0][0] = ptr_hi(this, full64(&mut r));
            c.g[A1][0] = flags;
            maybe_stale::<WpMan>(c, &mut r, this);
        });
    }

    // --- cWorldPainterMan_AllocFiles (0x2bb1d0). ----------------------------------------------
    // Branches: null old array; empty old array; 1..3 old files destroyed last-first; new count
    // 0..3 (and noncanonical high bits with a nonzero low word); whole pointer return from new
    // with high bits; unwinds from destructor, free, new and constructor.

    pair_void!(
        old_alloc_files,
        new_alloc_files,
        ssx3_ee::s08::f_002bb1d0__generated,
        a_cworld_painter_man_alloc_files
    );

    #[test]
    fn world_painter_man_alloc_files_boundary() {
        fakes::boundary(old_alloc_files, new_alloc_files, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b1d0, 3);
            let this = F + 0x1000;
            fill(c, &mut r, this, 4);
            let arr = if seed % 4 == 0 { 0 } else { F + 0x10010 };
            c.bus.write32(this + 4, arr);
            if arr != 0 {
                c.bus.write32(arr - 0x10, seed % 4);
                fill(c, &mut r, arr - 0xc, 0x40);
            }
            c.bus.write32(this, seed);
            let low_n = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                _ => r.next_u32() % 4,
            };
            let n_full = if seed % 7 == 0 && low_n != 0 {
                ((r.next_u32() as u64) << 32) | low_n as u64
            } else {
                low_n as u64
            };
            c.bus.write64(
                MAIL_NEW,
                ((r.next_u32() as u64) << 32) | (F + 0x20000) as u64,
            );
            c.bus.write32(
                CFG_UNWIND,
                match seed % 13 {
                    0 => UNWIND_WP_DTOR,
                    1 => UNWIND_FREE,
                    2 => UNWIND_NEW,
                    3 => UNWIND_WP_CTOR,
                    _ => 0,
                },
            );
            c.g[A0][0] = ptr_hi(this, full64(&mut r));
            c.g[A1][0] = n_full;
            maybe_stale::<WpMan>(c, &mut r, this);
        });
    }

    // --- cWorldPainterMan_Update (0x2bb2b8). ---------------------------------------------------
    // Branches: count 0 (early exit) and 1..3 polls with entry offsets; poll fake rewrites the
    // count on some seeds (the reload after each call ends the loop early); poll unwind.

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s08::f_002bb2b8__generated,
        a_cworld_painter_man_update
    );

    #[test]
    fn world_painter_man_update_boundary() {
        fakes::boundary(old_update, new_update, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b2b8, 3);
            let this = F + 0x1000;
            fill(c, &mut r, this, 4);
            let count = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => r.next_u32() % 4,
            };
            c.bus.write32(this, count);
            c.bus.write32(this + 4, F + 0x2000);
            fill(c, &mut r, F + 0x2000, 0x40);
            c.bus.write32(MAIL_POLL_THIS, this);
            c.bus.write32(
                MAIL_POLL_COUNT,
                if seed % 5 == 0 && count >= 2 { 1 } else { 0 },
            );
            c.bus
                .write32(CFG_UNWIND, if seed % 9 == 0 { UNWIND_POLL } else { 0 });
            c.g[A0][0] = ptr_hi(this, full64(&mut r));
            maybe_stale::<WpMan>(c, &mut r, this);
        });
    }

    // --- cWorldPainterMan_LoadFile (0x2bb318). -------------------------------------------------
    // Branches: index 0..7 and negative low words, noncanonical high index bits, zero/full/random
    // whole argument lane forwarded as a1 (and a2, matching the generated call), begin-load unwind.

    pair_void!(
        old_load_file,
        new_load_file,
        ssx3_ee::s08::f_002bb318__generated,
        a_cworld_painter_man_load_file
    );

    #[test]
    fn world_painter_man_load_file_boundary() {
        fakes::boundary(old_load_file, new_load_file, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b318, 2);
            let this = F + 0x1000;
            fill(c, &mut r, this, 4);
            c.bus.write32(this + 4, F + 0x2100);
            fill(c, &mut r, F + 0x2000, 0x80);
            let low = ((r.next_u32() % 9) as i32 - 4) as u32;
            let index_full = ((r.next_u32() as u64) << 32) | low as u64;
            let arg_full = match seed % 4 {
                0 => 0,
                1 => u64::MAX,
                2 => full64(&mut r),
                _ => (r.next_u32() as u64) << 32,
            };
            c.bus
                .write32(CFG_UNWIND, if seed % 7 == 0 { UNWIND_BEGIN } else { 0 });
            c.g[A0][0] = ptr_hi(this, full64(&mut r));
            c.g[A1][0] = index_full;
            c.g[A2][0] = arg_full;
            c.g[A3][0] = 0;
            maybe_stale::<WpMan>(c, &mut r, this);
        });
    }

    // --- cWorldPainterMan_SetFileData (0x2bb348). ----------------------------------------------
    // Branches: index 0..7 and negative low words, noncanonical high index bits, zero/full/random
    // whole argument lane forwarded as a2 (and index as a1), set-data unwind.

    pair_void!(
        old_set_file_data,
        new_set_file_data,
        ssx3_ee::s08::f_002bb348__generated,
        a_cworld_painter_man_set_file_data
    );

    #[test]
    fn world_painter_man_set_file_data_boundary() {
        fakes::boundary(old_set_file_data, new_set_file_data, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b348, 2);
            let this = F + 0x1000;
            fill(c, &mut r, this, 4);
            c.bus.write32(this + 4, F + 0x2100);
            fill(c, &mut r, F + 0x2000, 0x80);
            let low = ((r.next_u32() % 9) as i32 - 4) as u32;
            let index_full = ((r.next_u32() as u64) << 32) | low as u64;
            let arg_full = match seed % 4 {
                0 => 0,
                1 => u64::MAX,
                2 => full64(&mut r),
                _ => ((r.next_u32() as u64) << 32) | 0x1234,
            };
            c.bus
                .write32(CFG_UNWIND, if seed % 7 == 0 { UNWIND_SET } else { 0 });
            c.g[A0][0] = ptr_hi(this, full64(&mut r));
            c.g[A1][0] = index_full;
            c.g[A2][0] = arg_full;
            c.g[A3][0] = 0;
            maybe_stale::<WpMan>(c, &mut r, this);
        });
    }

    // --- cWorldPainterMan_DebugPrintf (0x2bbbf8). ---------------------------------------------
    // Leaf: the varargs spill is confined to the old stack frame; whole first lane returned.

    pair!(
        old_debug_printf,
        new_debug_printf,
        ssx3_ee::s08::f_002bbbf8__generated,
        a_c_world_painter_man_debug_printf
    );

    #[test]
    fn world_painter_man_debug_printf_boundary() {
        fakes::boundary_mapped(
            old_debug_printf,
            new_debug_printf,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_bbf8, 0);
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => u64::MAX,
                    _ => full64(&mut r),
                };
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
                c.g[T2][0] = full64(&mut r);
                c.g[T3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[14] = r.edge_f32();
                c.f[16] = r.edge_f32();
                c.f[18] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }
}
