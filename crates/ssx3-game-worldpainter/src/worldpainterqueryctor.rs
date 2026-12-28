//! `worldpainterqueryctor` (world painter), native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-worldpainterqueryctor-1`; typed state: lists sm WP-b and rd D4-8):
//! the world-painter query's position update, its cell lookup, its constructor and its
//! destructor.
//!
//! The query (`cWorldPainterQuery`, 0x18) is typed state ([`WorldPainterQuery`]: `m_data`, `m_x`,
//! `m_y`, `m_regionType` (low byte flags, upper 24 bits kind), `m_next`): its constructor adopts
//! it, before its first store, and every other access goes through `read_query`/`with_query`/
//! `query_data` (typed when live, the guest bytes otherwise). Its vptr at `+4` stays a guest word
//! (the virtual calls read it). The manager (`WpMan`, its `m_pCache`) and the current section
//! (`WpSection`, its `m_iState` and `m_pWPHeader`) are read through `read_wp_man` and
//! `read_wp_section`. What stays guest, through the named offsets below: the painter header chain
//! (`gp-0x848` -> `+0x84` -> the `World`'s painter manager), the region file (`tWPHeader`: `+4`
//! layer count, `+8` inline list array), cell items (`+0` id, `+4` value pointer), the data
//! object's vtable (`+4`; its travel word goes through `with_travel`), the query-list head
//! (`gp+0x790`), the gp-relative fresh/none literals at `gp-0x4284` and `gp-0x4280` and the
//! section index `m_iCurrSection` at `gp+0x770`.
//!
//! Calls into code that is still register-level (the cell lookup, the 14 data-object
//! constructors, `EA_MemAllocNamed`, `operator delete`, the painter virtual slots `+0x210`
//! blend, `+0x220` is-equal and `+0x228` set-defaults) stay `call_full` calls through the
//! function table by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies' (same-unit and same-file calls included). The virtual painter calls read
//! the vtable at `obj+4` and the `{ i16 delta; i16; u32 fn }` slot and call `obj+delta`.
//!
//! Floats: the distance calculation and the level/accumulator comparisons use [`FpuF32`] in the
//! old PS2 operation order (`sub.s`, `mul.s`, `add.s`, `sqrt.s`, `c.le.s`, `c.eq.s`), and the
//! raw step/negated-level/one values written into `f12` for the blend calls are the exact bit
//! patterns the old bodies put there. Not reproduced on purpose: cycle charges, guest stack frames
//! and register saves (`UpdateAtPos`'s old `0x50`-byte frame and its back-edge resume entry at
//! `0x2c0810` are gone with the event checks), stale argument registers for callees that ignore
//! them (the `+0x228` set-defaults and ctor/dealloc stale lanes), and the event back-edge checks
//! of `UpdateAtPos` and of the destructor's list walk (native loops charge no cycles; the walk is
//! over guest state only the game changes). Kernel services: none. No function is held out of
//! `TYPED`.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;
use ssx3_game_base::world::world_painter_man;
use ssx3_game_base::world_painter::{
    adopt_query, query_data, read_query, read_wp_man, read_wp_section, section_addr, with_query,
    with_travel,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `WorldPainterQuery_LookupCell(query, list)`.
const WORLD_PAINTER_QUERY_LOOKUP_CELL: u32 = 0x002c_0a10;
/// `WPData_FindCellIndex(list)`.
const WP_DATA_FIND_CELL_INDEX: u32 = 0x002b_af90;
/// `EA_MemAllocNamed(size, tag, flags, 0)`.
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `operator delete(ptr)`.
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest data, layouts and constants. --------------------------------------------------------

// gp-relative globals.
const GP_WORLD_DATA: u32 = 0x848; // gp - 0x848 (D_004A28A8)
const GP_FRESH_VALUE: u32 = 0x4284; // gp - 0x4284
const GP_CTOR_DIST: u32 = 0x4288; // gp - 0x4288 (ctor default distance)
const GP_NONE_VALUE: u32 = 0x4280; // gp - 0x4280
const GP_LAYER: u32 = 0x770; // gp + 0x770 (`cWorldPainterMan::m_iCurrSection`)
const GP_QUERY_LIST_HEAD: u32 = 0x790; // gp + 0x790 (`m_queryListStart`)

// The header chain `*(*(*(gp-0x848)+0x84)+0x10)+8` (the `World`'s painter manager).
const WORLD_PAINT_MAN: u32 = 0x84;
#[cfg(test)]
const WORLD_HEADER_OWNER: u32 = 0x10;
/// `cWorldPainterMan::m_pCache`, for the fixtures.
#[cfg(test)]
const HEADER_SECTIONS: u32 = 0x04;
/// `cWorldPainterSection::m_iState`, `m_pWPHeader` and its size, for the fixtures.
#[cfg(test)]
const SECTION_TYPE: u32 = 0x00;
#[cfg(test)]
const SECTION_DATA: u32 = 0x08;
#[cfg(test)]
const SECTION_STRIDE: u32 = 0x0c;
/// `tWPHeader` (the region file, guest): the list count and the inline list array.
const DATA_COUNT: u32 = 0x04;
const DATA_LISTS: u32 = 0x08;

/// `cWorldPainterQuery`'s vptr (a guest word).
const QUERY_VTABLE: u32 = 0x04;
/// The query's typed fields, for the fixtures.
#[cfg(test)]
const QUERY_OBJ: u32 = 0x00;
#[cfg(test)]
const QUERY_X: u32 = 0x08;
#[cfg(test)]
const QUERY_Y: u32 = 0x0c;
#[cfg(test)]
const QUERY_TYPE: u32 = 0x10;
#[cfg(test)]
const QUERY_NEXT: u32 = 0x14;

// The data object (impl) fields.
const OBJ_VTABLE: u32 = 0x04;

// Cell item and list fields.
const CELL_ID: u32 = 0x00;
const CELL_VALUE: u32 = 0x04;
const LIST_ITEMS: u32 = 0x08;

// Painter vtable slots (gcc 2.9x: signed delta halfword, then function word).
const SLOT_BLEND: u32 = 0x210;
const SLOT_ENTER: u32 = 0x220;
const SLOT_RELEASE: u32 = 0x228;

// Query vtables.
const QUERY_CTOR_VTABLE: u32 = 0x0048_3e00;
const QUERY_BASE_VTABLE: u32 = 0x0048_5d30;

/// `UpdateAtPos`'s entry, for the fixtures.
#[cfg(test)]
const WP_ENTRY: u32 = 0x002c_0778;

/// The 14 query kinds: `(allocation size, allocation tag, constructor address)`.
const QUERY_KINDS: [(u64, u64, u32); 14] = [
    (0x18, 0x0048_3cb8, 0x002b_c6f8), // MusicTrigger
    (0x10, 0x0048_3cd0, 0x002b_c728), // Mix
    (0x10, 0x0048_3ce0, 0x002b_c750), // Ambience
    (0x10, 0x0048_3cf0, 0x002b_c778), // Speech
    (0x10, 0x0048_3d00, 0x002b_c7a0), // Camera
    (0x38, 0x0048_3d10, 0x002b_c7c8), // Fog
    (0x40, 0x0048_3d20, 0x002b_c830), // LightGlow
    (0x38, 0x0048_3d38, 0x002b_c890), // ScreenTint
    (0x10, 0x0048_3d50, 0x002b_c8e8), // SkyBox
    (0x50, 0x0048_3d60, 0x002b_c910), // Sun
    (0x10, 0x0048_3d70, 0x002b_c980), // Surface
    (0x58, 0x0048_3d80, 0x002b_c9b0), // Lighting
    (0xa0, 0x0048_3d90, 0x002b_caf8), // Weather
    (0x18, 0x0048_3da0, 0x002b_cbd0), // Danger
];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

#[inline]
fn gp_plus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// The query's `m_data`, sign-extended as the old `lw` left it (the function's result).
#[inline]
fn data_of(c: &mut Cpu, query: u32) -> u64 {
    sx(query_data(c, query))
}

/// The query's `m_next`, sign-extended as the old `lw` left it.
#[inline]
fn next_of(c: &mut Cpu, query: u32) -> u64 {
    sx(read_query(c, query, |q| q.next))
}

/// Call `target` with whole 64-bit argument lanes `a0`..`a3`, `t0`..`t3` and return the whole
/// 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call the painter virtual method in byte slot `slot` of the vtable at `obj+4`: read the
/// signed `this` delta and function pointer, set `a0 = sx(obj + delta)` and the supplied whole
/// argument lanes, and return the whole 64-bit `v0`.
fn call_painter(c: &mut Cpu, obj: u32, slot: u32, args: &[u64]) -> R<u64> {
    let vt = c.lw(obj.wrapping_add(OBJ_VTABLE)) as u32;
    let at = vt.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let func = c.lw(at.wrapping_add(4)) as u32;
    let mut regs = [0u64; 8];
    regs[0] = sx(obj.wrapping_add(delta));
    for (i, &a) in args.iter().enumerate() {
        regs[1 + i] = a;
    }
    call_full(c, func, regs)
}

// --- WorldPainterQuery_UpdateAtPos (0x2c0778). ------------------------------------------------

/// What `UpdateAtPos` hands its probe: the query (whole lane and address), its data object as
/// read before the probe, its region word, its new position, the step and the region file.
struct Probe {
    query_full: u64,
    query: u32,
    obj: u32,
    region: u32,
    x: FpuF32,
    y: FpuF32,
    fresh: bool,
    step: FpuF32,
    header: u32,
}

/// Probe the current section's region file after the walk found it populated: look up the
/// cell, feed the painter and return the query's data-object pointer. `m_data` is read again
/// after every painter call (a painter can change it); the cell's value pointer is read again
/// from the region file at each use, as the old body does.
fn update_probe(c: &mut Cpu, p: Probe) -> R<u64> {
    let flags = p.region & 0xff;
    let list_at = p
        .header
        .wrapping_add(flags.wrapping_mul(4))
        .wrapping_add(DATA_LISTS);
    let list = c.lw(list_at);
    if list == 0 {
        call_painter(c, p.obj, SLOT_RELEASE, &[])?;
        if p.fresh {
            let obj = query_data(c, p.query);
            call_painter(c, obj, SLOT_RELEASE, &[])?;
        }
        return Ok(data_of(c, p.query));
    }

    // `LookupCell` takes the position in f12/f13 (the query's `m_x`/`m_y`, just stored).
    c.f[12] = p.x.0;
    c.f[13] = p.y.0;
    let cell_full = call_full(
        c,
        WORLD_PAINTER_QUERY_LOOKUP_CELL,
        [p.query_full, list, 0, 0, 0, 0, 0, 0],
    )?;
    if cell_full == 0 {
        call_painter(c, p.obj, SLOT_RELEASE, &[])?;
        return Ok(data_of(c, p.query));
    }
    let cell = cell_full as u32;
    let kind = (p.region >> 8) as u64;
    if c.lw(cell.wrapping_add(CELL_ID)) != kind {
        return Ok(sx(p.obj));
    }

    // EnterCell(this, cell->value): a nonzero answer clears the accumulated distance.
    let value = c.lw(cell.wrapping_add(CELL_VALUE));
    let entered = call_painter(c, p.obj, SLOT_ENTER, &[value])?;
    let obj = query_data(c, p.query);
    if entered != 0 {
        with_travel(c, obj, |t| *t = FpuF32(0));
    }

    if p.fresh {
        c.f[12] = 0xbf80_0000; // -1.0f
        let value = c.lw(cell.wrapping_add(CELL_VALUE));
        call_painter(c, obj, SLOT_BLEND, &[value])?;
        let obj = query_data(c, p.query);
        with_travel(c, obj, |t| *t = FpuF32(0));
        return Ok(sx(obj));
    }

    let none = FpuF32(rd32(c, gp_minus(c, GP_NONE_VALUE)));
    if !p.step.eq_s(none) {
        // Apply the supplied step value.
        c.f[12] = p.step.0;
        let value = c.lw(cell.wrapping_add(CELL_VALUE));
        call_painter(c, obj, SLOT_BLEND, &[value])?;
        return Ok(data_of(c, p.query));
    }

    // Step == -99999.0f: blend the target value against the accumulated distance.
    let value = c.lw(cell.wrapping_add(CELL_VALUE));
    let level = FpuF32(rd32(c, value as u32));
    if FpuF32::ZERO.le(level) {
        let acc = with_travel(c, obj, |t| *t);
        if level.le(acc) {
            c.f[12] = 0x3f80_0000; // +1.0f
            call_painter(c, obj, SLOT_BLEND, &[value])?;
            let obj = query_data(c, p.query);
            with_travel(c, obj, |t| *t = FpuF32(0));
            return Ok(sx(obj));
        }
    }
    // Apply -level.
    c.f[12] = (-level).0;
    call_painter(c, obj, SLOT_BLEND, &[value])?;
    Ok(data_of(c, p.query))
}

/// `sImpl* WorldPainterQuery_UpdateAtPos(WorldPainterQuery* q, float x, float y, float step)`
/// (0x2c0778): move the query to `(x, y)`, add the travelled distance to the data object's
/// accumulator unless it holds the fresh literal, then probe the current section's populated
/// region file and feed the painter through its virtual slots. Returns the data-object pointer.
///
/// One query access before the probe reads `m_data`, the old position and `m_regionType` and
/// stores the new position (the old body stored it after the accumulator update and the
/// `m_iCurrSection` read; the query is its own allocation, so neither can alias it).
pub fn world_painter_query_update_at_pos(
    c: &mut Cpu,
    query_full: u64,
    x: FpuF32,
    y: FpuF32,
    step: FpuF32,
) -> R<u64> {
    let query = query_full as u32;
    let (obj, qx, qy, region) = with_query(c, query, |q| {
        let was = (q.data, q.x.to_bits(), q.y.to_bits(), q.region_type);
        q.x = f32::from_bits(x.0);
        q.y = f32::from_bits(y.0);
        was
    });

    // The header chain and the data object's accumulator.
    let p1 = rd32(c, gp_minus(c, GP_WORLD_DATA));
    let fresh_value = FpuF32(rd32(c, gp_minus(c, GP_FRESH_VALUE)));
    let p2 = rd32(c, p1.wrapping_add(WORLD_PAINT_MAN));
    let acc = with_travel(c, obj, |t| *t);
    let world = c.read_object::<GameModule, _>(p2, |g| g.world);
    let fresh = acc.eq_s(fresh_value);
    let man = world_painter_man(c, world);
    let mut layer = rd32(c, gp_plus(c, GP_LAYER));
    if !fresh {
        // painter->acc += |query->pos - (x, y)|
        let dx = FpuF32(qx) - x;
        let dy = FpuF32(qy) - y;
        let dx2 = dx * dx;
        let dy2 = dy * dy;
        let dist = (dx2 + dy2).sqrt();
        let total = acc + dist;
        with_travel(c, obj, |t| *t = total);
        layer = rd32(c, gp_plus(c, GP_LAYER));
    }

    // The section `m_pCache[m_iCurrSection]` (never range-checked: an address-keyed view past
    // the array), probed when it is resolved (state 3) with a populated region file.
    let cache = read_wp_man(c, man, |m| m.cache);
    let section = section_addr(cache, layer);
    let (state, header) = read_wp_section(c, section, |s| (s.state, s.header));
    let hit = state == 3 && header != 0 && (c.lw(header.wrapping_add(DATA_COUNT)) as i64) > 0;
    if hit {
        return update_probe(
            c,
            Probe {
                query_full,
                query,
                obj,
                region,
                x,
                y,
                fresh,
                step,
                header,
            },
        );
    }
    call_painter(c, obj, SLOT_RELEASE, &[])?;
    Ok(data_of(c, query))
}

// --- WorldPainterQuery_LookupCell (0x2c0a10). -------------------------------------------------

/// `sItem* WorldPainterQuery_LookupCell(sQuery* self, sList* list)` (0x002c0a10): query the
/// list's quad tree through `WPData_FindCellIndex` and return the cell record at
/// `list->items[index]` (sign-extended), or null when the search returns whole `-1`.
pub fn world_painter_query_lookup_cell(c: &mut Cpu, list_full: u64) -> R<u64> {
    let index = call_full(c, WP_DATA_FIND_CELL_INDEX, [list_full, 0, 0, 0, 0, 0, 0, 0])?;
    if index == u64::MAX {
        return Ok(0);
    }
    let off = sx((index as u32) << 3);
    let items = c.lw((list_full as u32).wrapping_add(LIST_ITEMS));
    Ok(sx((items as u32).wrapping_add(off as u32)))
}

// --- WorldPainterQuery_ctor (0x2c0408). -------------------------------------------------------

/// `void* WorldPainterQuery_ctor(void* self, u32 kind)` (0x2c0408): adopt the query (its
/// creator: `cWorldPainterMan::getQuery`'s pool block), install the query vtable (a guest word)
/// and the gp-relative default distance in `m_x`/`m_y`, store `m_regionType` (the old body's
/// byte store and reload give the incoming word's low 32 bits: `flags | kind << 8`), and for
/// kinds 0..13 allocate and construct the matching data object into `m_data`; finally link the
/// query into the list at `gp+0x790`. Returns the whole incoming `self`.
pub fn world_painter_query_ctor(c: &mut Cpu, self_full: u64, type_full: u64) -> R<u64> {
    let this = self_full as u32;
    adopt_query(c, this);
    let dist = f32::from_bits(rd32(c, gp_minus(c, GP_CTOR_DIST)));
    let region = type_full as u32;
    c.sw(this.wrapping_add(QUERY_VTABLE), QUERY_CTOR_VTABLE as u64);
    with_query(c, this, |q| {
        q.y = dist;
        q.region_type = region;
        q.x = dist;
    });
    let kind = region >> 8;
    let data = if kind < 14 {
        let (size, tag, ctor) = QUERY_KINDS[kind as usize];
        let alloc = call_full(c, EA_MEM_ALLOC_NAMED, [size, tag, 0, 0, 0, 0, 0, 0])?;
        let obj = call_full(c, ctor, [alloc, tag, 0, 0, 0, 0, 0, 0])?;
        Some(obj as u32)
    } else {
        None
    };
    let head_at = gp_plus(c, GP_QUERY_LIST_HEAD);
    let head = rd32(c, head_at);
    with_query(c, this, |q| {
        if let Some(d) = data {
            q.data = d;
        }
        q.next = head;
    });
    c.sw(head_at, self_full);
    Ok(self_full)
}

// --- WorldPainterQuery_dtor (0x2c06c0). -------------------------------------------------------

/// `void WorldPainterQuery_dtor(WorldPainterQuery* self, int flags)` (0x2c06c0): store the
/// query vtable (a guest word), free `m_data`, unlink the query from the list at `gp+0x790`
/// (moving the head or the predecessor's `m_next`), store the base vtable, and free the object
/// when `flags & 1` is set (`MEM_FreeInternal` writes the typed query back and drops it). The
/// list compares are whole 64-bit, on the sign-extended links.
pub fn world_painter_query_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let this = self_full as u32;
    c.sw(this.wrapping_add(QUERY_VTABLE), QUERY_CTOR_VTABLE as u64);
    let buf = data_of(c, this);
    call_full(c, OPERATOR_DELETE, [buf, flags_full, 0, 0, 0, 0, 0, 0])?;

    let head_at = gp_plus(c, GP_QUERY_LIST_HEAD);
    let head = c.lw(head_at);
    if head == self_full {
        let successor = read_query(c, this, |q| q.next);
        c.sw(head_at, successor as u64);
    } else {
        let mut p = head;
        if next_of(c, head as u32) != self_full {
            p = next_of(c, head as u32);
            while next_of(c, p as u32) != self_full {
                p = next_of(c, p as u32);
            }
        }
        if p != 0 {
            let successor = read_query(c, this, |q| q.next);
            with_query(c, p as u32, |q| q.next = successor);
        }
    }

    c.sw(this.wrapping_add(QUERY_VTABLE), QUERY_BASE_VTABLE as u64);
    let deleting = flags_full & 1;
    if deleting != 0 {
        call_full(c, OPERATOR_DELETE, [self_full, deleting, 0, 0, 0, 0, 0, 0])?;
    } else {
        c.g[V0][0] = QUERY_BASE_VTABLE as u64;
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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_painter_query_update_at_pos(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let query = arg64(c, 0);
    let (x, y, step) = (farg(c, 0), farg(c, 1), farg(c, 2));
    let r = world_painter_query_update_at_pos(c, query, x, y, step);
    done_u64(c, ra, r);
}

fn a_world_painter_query_lookup_cell(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_query_lookup_cell(c, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_painter_query_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_query_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_painter_query_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_query_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_0778,
        a_world_painter_query_update_at_pos,
        "WorldPainterQuery_UpdateAtPos",
    ),
    (
        0x002c_0a10,
        a_world_painter_query_lookup_cell,
        "WorldPainterQuery_LookupCell",
    ),
    (
        0x002c_0408,
        a_world_painter_query_ctor,
        "WorldPainterQuery_ctor",
    ),
    (
        0x002c_06c0,
        a_world_painter_query_dtor,
        "WorldPainterQuery_dtor",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;
    use ssx3_game_base::world_painter::{WorldPainterQuery, WpMan, WpMix, WpSection};
    use std::ptr::addr_of_mut;

    /// The data object's travel word.
    const OBJ_DIST: u32 = 0x00;
    const WORLD_HEADER: u32 = 0x08;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row
    /// `worldpainterqueryctor`).
    const GATE: u32 = DATA + 0x3c40;
    const MAGIC: u32 = 0x5e26_0012;

    /// Private fixture range: `0x01c0_0000 .. 0x01c4_0000` (within RAM, below the stack).
    const F: u32 = 0x01c0_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_LOOKUP: u32 = CFG;
    const CFG_ISEQUAL: u32 = CFG + 8;
    const CFG_FIND_INDEX: u32 = CFG + 0x10;

    // UpdateAtPos / painter fixture objects.
    const QUERY: u32 = F + 0x1000;
    const OBJ: u32 = F + 0x1100;
    const VT: u32 = F + 0x1200;
    const CELL: u32 = F + 0x1400;
    const VALUE: u32 = F + 0x1500;
    const P1: u32 = F + 0x2000;
    const P2: u32 = F + 0x2100;
    const P3: u32 = F + 0x2200;
    const HDR: u32 = F + 0x2300;
    const SECTIONS: u32 = F + 0x2400;
    const DATA_OBJ: u32 = F + 0x2600;
    const LISTS: u32 = F + 0x2700;

    // ctor / dtor / lookup fixture objects.
    const SELF: u32 = F + 0x3000;
    const LIST_BASE: u32 = F + 0x5000;
    const DTOR_SELF: u32 = F + 0x7000;
    const LOOKUP_LIST: u32 = F + 0x8000;
    const ITEMS: u32 = F + 0x9000;

    // Fake method targets used by the UpdateAtPos fixture (actual tWPIGD_Mix methods).
    const BLEND_ADDR: u32 = 0x002b_ccc8;
    const ISEQUAL_ADDR: u32 = 0x002b_dac8;
    const SETDEFAULTS_ADDR: u32 = 0x002b_e0c8;

    const OLD_TARGETS: [u32; 14] = [
        0x002c_0470,
        0x002c_0498,
        0x002c_04c0,
        0x002c_04e8,
        0x002c_0510,
        0x002c_0538,
        0x002c_0560,
        0x002c_0588,
        0x002c_05b0,
        0x002c_05d8,
        0x002c_0600,
        0x002c_0628,
        0x002c_0650,
        0x002c_0678,
    ];

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident $shard:ident $gen:ident |$c:ident| $body:expr;) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    gated! { fake_update_lookup s08 f_002c0a10__generated |c| {
        let v = c.bus.read32(CFG_LOOKUP);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }; }
    gated! { fake_blend s08 f_002bccc8__generated |c| {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }; }
    gated! { fake_isequal s08 f_002bdac8__generated |c| {
        c.g[V0][0] = c.bus.read64(CFG_ISEQUAL);
        c.pc = c.g[RA][0] as u32;
    }; }
    gated! { fake_setdefaults s08 f_002be0c8__generated |c| {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }; }
    gated! { fake_wp_find s08 f_002baf90__generated |c| {
        c.g[V0][0] = c.bus.read64(CFG_FIND_INDEX);
        c.pc = c.g[RA][0] as u32;
    }; }
    gated! { fake_delete s10 f_00317e50__generated |c| {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }; }
    gated! { fake_alloc s10 f_00317d70__generated |c| {
        let h = fakes::mix(
            c.g[A0][0].rotate_left(17)
                ^ c.g[A1][0]
                ^ c.g[A2][0]
                ^ c.g[A3][0],
        );
        let ptr = F + 0x1_0000 + (h as u32 & 0xff0);
        c.g[V0][0] = 0xdead_beef_0000_0000u64 | ptr as u64;
        c.pc = c.g[RA][0] as u32;
    }; }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C0A10),
            fake_update_lookup,
            prev_cell(fake_update_lookup),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BCCC8),
            fake_blend,
            prev_cell(fake_blend),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BDAC8),
            fake_isequal,
            prev_cell(fake_isequal),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BE0C8),
            fake_setdefaults,
            prev_cell(fake_setdefaults),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BAF90),
            fake_wp_find,
            prev_cell(fake_wp_find),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
            fake_alloc,
            prev_cell(fake_alloc),
        );
        c.bus.write32(GATE, MAGIC);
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

    fn fbits(x: f32) -> u32 {
        x.to_bits()
    }

    fn uf(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, ((MAGIC as u64) << 32) ^ entry as u64, 0);
        arm(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        r
    }

    // --- WorldPainterQuery_UpdateAtPos. --------------------------------------------------------

    fn old_update(c: &mut Cpu) {
        c.release_object(OBJ);
        ssx3_ee::s08::f_002c0778__generated(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    fn new_update(c: &mut Cpu) {
        a_world_painter_query_update_at_pos(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    /// Branches by `seed % 24`: walk not hit (type != 3, null data, zero/negative count) with
    /// fresh/non-fresh accumulators and the travelled-distance update; hit with a null list
    /// (non-fresh one release, fresh two releases), a null lookup, an id mismatch (including a
    /// negative cell id), EnterCell returning zero / nonzero / a high-word-only nonzero value,
    /// the fresh `-1.0` blend, the non-fresh supplied-step blend, and the `-99999` step path
    /// with a positive level reaching the accumulator (`+1`), a positive level above it
    /// (`-level`), a zero level, negative levels and a negative accumulator. Query high words
    /// vary to check whole-lane forwarding to `LookupCell`; `f12`/`f13` are checked at every
    /// virtual call. Half of the seeds hold the data object live (`WpMix`) with a stale block;
    /// on about half of the seeds each the query, the manager and the layer's section are live
    /// typed objects with stale blocks (`maybe_stale`).
    #[test]
    fn world_painter_query_update_at_pos_boundary() {
        fakes::boundary(old_update, new_update, 96, &|c, seed| {
            let mut r = prepare(c, seed, WP_ENTRY);
            let case = seed % 24;
            for (a, words) in [
                (QUERY, 0x20 / 4),
                (OBJ, 0x10 / 4),
                (VT, 0x40 / 4),
                (CELL, 0x10 / 4),
                (VALUE, 0x10 / 4),
                (P1, 0x10 / 4),
                (P2, 0x10 / 4),
                (P3, 0x10 / 4),
                (HDR, 0x10 / 4),
                (SECTIONS, 0x40 / 4),
                (DATA_OBJ, 0x20 / 4),
                (LISTS, 0x10 / 4),
            ] {
                fill(c, &mut r, a, words);
            }
            put32(c, GAME_GP.wrapping_sub(GP_WORLD_DATA), P1);
            put32(c, P1 + WORLD_PAINT_MAN, P2);
            put32(c, P2 + WORLD_HEADER_OWNER, P3);
            put32(c, P3 + WORLD_HEADER, HDR);
            hold_live::<World>(c, P3);
            put32(c, HDR + HEADER_SECTIONS, SECTIONS);
            let layer = (seed / 24 + r.next_u32() % 3) % 3;
            put32(c, GAME_GP.wrapping_add(GP_LAYER), layer);
            let section = SECTIONS + SECTION_STRIDE * layer;

            let fresh_word = 0xbf80_0000u32; // -1.0f
            let none_word = 0xc7c3_5000u32; // -99999.0f-ish sentinel, same on both sides
            put32(c, GAME_GP.wrapping_sub(GP_FRESH_VALUE), fresh_word);
            put32(c, GAME_GP.wrapping_sub(GP_NONE_VALUE), none_word);

            for (off, fn_addr) in [
                (SLOT_BLEND, BLEND_ADDR),
                (SLOT_ENTER, ISEQUAL_ADDR),
                (SLOT_RELEASE, SETDEFAULTS_ADDR),
            ] {
                let delta: i16 = match (seed + off) % 5 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    3 => 8,
                    _ => -8,
                };
                c.bus.write16(VT + off, delta as u16);
                put32(c, VT + off + 4, fn_addr);
            }
            put32(c, OBJ + OBJ_VTABLE, VT);
            put32(c, QUERY + QUERY_OBJ, OBJ);

            let flags = (r.next_u32() & 3) as u32;
            let kind = r.next_u32() & 0x00ff_ffff;
            put32(c, QUERY + QUERY_TYPE, (kind << 8) | flags);
            put32(c, CELL + CELL_ID, kind);
            put32(c, CELL + CELL_VALUE, VALUE);

            let mut sec_type = 3i16;
            let mut data_ptr = DATA_OBJ;
            let mut count: i32 = 1 + (r.next_u32() % 3) as i32;
            let obj_dist: u32;
            let mut list_val = LISTS;
            let mut lookup_cell = CELL;
            let mut cell_id = kind;
            let mut iseq: u64 = 0;
            let mut step_bits = fbits(1.5);
            let mut level_bits = fbits(0.5);
            let mut same_pos = false;

            match case {
                0 => {
                    sec_type = 2;
                    obj_dist = fbits(2.0);
                }
                1 => {
                    data_ptr = 0;
                    obj_dist = fresh_word;
                }
                2 => {
                    count = 0;
                    obj_dist = fbits(2.0);
                }
                3 => {
                    count = -5;
                    obj_dist = fresh_word;
                }
                4 => {
                    list_val = 0;
                    obj_dist = fbits(2.0);
                }
                5 => {
                    list_val = 0;
                    obj_dist = fresh_word;
                }
                6 => {
                    lookup_cell = 0;
                    obj_dist = fbits(2.0);
                }
                7 => {
                    lookup_cell = 0;
                    obj_dist = fresh_word;
                }
                8 => {
                    cell_id = kind.wrapping_add(1);
                    obj_dist = fbits(2.0);
                }
                9 => {
                    cell_id = kind.wrapping_add(1);
                    obj_dist = fresh_word;
                }
                10 => {
                    iseq = 1;
                    obj_dist = fresh_word;
                }
                11 => {
                    iseq = 0;
                    obj_dist = fresh_word;
                }
                12 => {
                    iseq = 0x0000_0001_0000_0000;
                    obj_dist = fresh_word;
                }
                13 => {
                    iseq = 1;
                    step_bits = fbits(2.5);
                    obj_dist = fbits(2.0);
                }
                14 => {
                    iseq = 0;
                    step_bits = fbits(2.5);
                    obj_dist = fbits(2.0);
                }
                15 => {
                    same_pos = true;
                    step_bits = none_word;
                    level_bits = fbits(1.0);
                    obj_dist = fbits(1.0);
                }
                16 => {
                    same_pos = true;
                    iseq = 1;
                    step_bits = none_word;
                    level_bits = fbits(0.5);
                    obj_dist = fbits(1.0);
                }
                17 => {
                    same_pos = true;
                    step_bits = none_word;
                    level_bits = fbits(2.0);
                    obj_dist = fbits(1.0);
                }
                18 => {
                    same_pos = true;
                    step_bits = none_word;
                    level_bits = fbits(0.0);
                    obj_dist = fbits(0.0);
                }
                19 => {
                    same_pos = true;
                    step_bits = none_word;
                    level_bits = fbits(-1.0);
                    obj_dist = fbits(1.0);
                }
                20 => {
                    same_pos = true;
                    step_bits = none_word;
                    level_bits = fbits(-0.5);
                    obj_dist = fbits(-0.5);
                }
                21 => {
                    same_pos = true;
                    step_bits = none_word;
                    level_bits = fbits(1.0);
                    obj_dist = fbits(-0.5);
                }
                22 => {
                    obj_dist = fresh_word;
                    iseq = 0xdead_beef_0000_0000;
                }
                _ => {
                    cell_id = 0xffff_ffff;
                    obj_dist = fbits(2.0);
                }
            }

            c.bus.write16(section + SECTION_TYPE, sec_type as u16);
            put32(c, section + SECTION_DATA, data_ptr);
            put32(c, DATA_OBJ + DATA_COUNT, count as u32);
            for f in 0..4u32 {
                put32(c, DATA_OBJ + DATA_LISTS + 4 * f, list_val);
            }
            put32(
                c,
                CFG_LOOKUP,
                if lookup_cell == 0 { 0 } else { lookup_cell },
            );
            put64(c, CFG_ISEQUAL, iseq);
            put32(c, CELL + CELL_ID, cell_id);
            put32(c, VALUE, level_bits);
            put32(c, OBJ + OBJ_DIST, obj_dist);
            c.f[14] = step_bits;

            let query_full = high_bits(&mut r, seed) | QUERY as u64;
            c.g[A0][0] = query_full;
            let (xb, yb) = if same_pos {
                let x = fbits(uf(&mut r, -5.0, 5.0));
                let y = fbits(uf(&mut r, -5.0, 5.0));
                put32(c, QUERY + QUERY_X, x);
                put32(c, QUERY + QUERY_Y, y);
                (x, y)
            } else {
                let x = fbits(uf(&mut r, -5.0, 5.0));
                let y = fbits(uf(&mut r, -5.0, 5.0));
                put32(c, QUERY + QUERY_X, r.next_u32());
                put32(c, QUERY + QUERY_Y, r.next_u32());
                (x, y)
            };
            c.f[12] = xb;
            c.f[13] = yb;
            // Half of the seeds: the data object is live and its block holds another word.
            if seed / 24 % 2 == 1 {
                c.object::<WpMix>(OBJ);
                put32(c, OBJ + OBJ_DIST, r.next_u32());
            }
            // The query, the manager and the current section are typed in the game.
            maybe_stale::<WorldPainterQuery>(c, &mut r, QUERY);
            maybe_stale::<WpMan>(c, &mut r, HDR);
            maybe_stale::<WpSection>(c, &mut r, section);
        });
    }

    // --- WorldPainterQuery_LookupCell. ---------------------------------------------------------

    fn old_lookup(c: &mut Cpu) {
        ssx3_ee::s08::f_002c0a10__generated(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    fn new_lookup(c: &mut Cpu) {
        a_world_painter_query_lookup_cell(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    /// Branches by `seed % 8`: tree search result whole `-1` (null return), low-word `-1` with a
    /// zero high word (not null; sign-extended index offset), `-2`, zero, one and random 64-bit
    /// indices with high garbage; list pointer high lanes and items-pointer sign extension vary,
    /// and `f12`/`f13` pass through unchanged to the callee.
    #[test]
    fn world_painter_query_lookup_cell_boundary() {
        fakes::boundary(old_lookup, new_lookup, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_0a10);
            let list_full = high_bits(&mut r, seed) | LOOKUP_LIST as u64;
            let items = if seed % 3 == 0 {
                ITEMS | 0x8000_0000
            } else {
                ITEMS + 0x40 * (1 + (r.next_u32() % 4))
            };
            put32(c, LOOKUP_LIST + LIST_ITEMS, items);
            let index: u64 = match seed % 8 {
                0 => u64::MAX,
                1 => 0x0000_0000_ffff_ffff,
                2 => 0xffff_ffff_ffff_fffe,
                3 => 0,
                4 => 1,
                5 => 0xdead_beef_0000_0001,
                6 => 0x0000_0000_ffff_fffc,
                _ => full64(&mut r),
            };
            put64(c, CFG_FIND_INDEX, index);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = list_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- WorldPainterQuery_ctor. ---------------------------------------------------------------

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s08::f_002c0408__generated(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    fn new_ctor(c: &mut Cpu) {
        a_world_painter_query_ctor(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    /// Branches: every kind selector 0..15 (14 data-object allocations with their sizes/tags/
    /// constructors, and the two kinds >= 14 without an allocation); flags byte, high 32-bit
    /// garbage in the type word, high bits in the incoming `self` (returned whole), random list
    /// head; the allocator is a gated fake returning a whole 64-bit value with high bits set and
    /// the constructors run real (leaf) on the allocated scratch area in the private range,
    /// writing the same bytes on both sides. The old jump table at `0x0048_3db0` is seeded. The
    /// typed side adopts the query (the harness writes it back before comparing).
    #[test]
    fn world_painter_query_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_0408);
            for (i, &t) in OLD_TARGETS.iter().enumerate() {
                put32(c, 0x0048_3db0 + 4 * i as u32, t);
            }
            let sel = seed % 16;
            let flags = r.next_u32() & 0xff;
            let type_full = high_bits(&mut r, seed / 3) | ((sel << 8) | flags) as u64;
            let self_full = high_bits(&mut r, seed) | SELF as u64;
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(c, GAME_GP.wrapping_sub(GP_CTOR_DIST), r.next_u32());
            put32(c, GAME_GP.wrapping_add(GP_QUERY_LIST_HEAD), r.next_u32());
            c.g[A0][0] = self_full;
            c.g[A1][0] = type_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- WorldPainterQuery_dtor. ---------------------------------------------------------------

    fn old_dtor(c: &mut Cpu) {
        ssx3_ee::s08::f_002c06c0__generated(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    fn new_dtor(c: &mut Cpu) {
        a_world_painter_query_dtor(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    /// Branches by `seed % 8`: object is the list head; one-link list (`head->next == self`);
    /// two- and three-link lists (loop iterations and predecessor unlink); malformed empty head
    /// with the word at `0x14 == self` (not-found branch skips the unlink); KSEG0 sign-extended
    /// list pointers; deleting flag bit 0 clear/set with random high bits; buffer word with the
    /// sign bit set. The two `operator delete` calls are a gated fake (first receives the buf in
    /// `a0` and the incoming full flags in `a1`; the second receives the whole `self` and
    /// `flags & 1`). Outside the KSEG0 case, the query and the list's queries are live typed
    /// objects with stale blocks on about half of the seeds each.
    #[test]
    fn world_painter_query_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_06c0);
            let case = seed % 8;
            let self_lo = if case == 7 {
                DTOR_SELF | 0x8000_0000
            } else {
                DTOR_SELF
            };
            let self_full = sx(self_lo);
            fill(c, &mut r, DTOR_SELF, 0x40 / 4);
            fill(c, &mut r, LIST_BASE, 0x400 / 4);
            let buf = if seed % 3 == 0 {
                r.next_u32() | 0x8000_0000
            } else {
                r.next_u32()
            };
            put32(c, DTOR_SELF, buf);
            let deleting = (case & 1) == 1;
            let flags_full = (full64(&mut r) & !1) | deleting as u64;
            let successor = F + 0x6000 + 0x10 * (r.next_u32() % 4);
            put32(c, DTOR_SELF + QUERY_NEXT, successor);
            let mut head: u32 = 0;
            match case {
                0 | 1 => {
                    head = self_lo;
                }
                2 => {
                    head = LIST_BASE;
                    put32(c, LIST_BASE + QUERY_NEXT, self_lo);
                }
                3 | 4 | 5 => {
                    head = LIST_BASE;
                    let count = (case - 1) as u32;
                    let mut p = head;
                    for i in 1..count {
                        let n = LIST_BASE + 0x40 * i;
                        put32(c, p + QUERY_NEXT, n);
                        p = n;
                    }
                    put32(c, p + QUERY_NEXT, self_lo);
                }
                6 => {
                    put32(c, 0x14, self_lo);
                }
                _ => {
                    head = LIST_BASE | 0x8000_0000;
                    let mid = (LIST_BASE + 0x40) | 0x8000_0000;
                    put32(c, LIST_BASE + QUERY_NEXT, mid);
                    put32(c, LIST_BASE + 0x40 + QUERY_NEXT, self_lo);
                }
            }
            put32(c, GAME_GP.wrapping_add(GP_QUERY_LIST_HEAD), head);
            c.g[A0][0] = self_full;
            c.g[A1][0] = flags_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            // The queries are typed in the game (the KSEG0 aliases are views).
            if case != 7 {
                maybe_stale::<WorldPainterQuery>(c, &mut r, DTOR_SELF);
                let links = match case {
                    2 => 1,
                    3..=5 => case - 1,
                    _ => 0,
                };
                for i in 0..links {
                    maybe_stale::<WorldPainterQuery>(c, &mut r, LIST_BASE + 0x40 * i);
                }
            }
        });
    }
}
