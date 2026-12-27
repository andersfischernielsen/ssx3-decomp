//! `object_deletion`: the destructors and resource constructors of the flex-rail, flex-bridge and
//! fence objects and the graphics manager's deferred delete (`docs/plans/single-loop.md`,
//! cluster n10, list `list-n10-object-deletion`): `Fence_dtor` (0x34cb80), `FlexBridge_dtor`
//! (0x346568), `FlexRail_dtor` (0x347f90), `FlexRail_ctor_2` (0x347ea8), `PS2GraphicsMan_ctor`
//! (0x395288), `GraphicsMan_DestroyGridMesh` (0x36a190), `DeferredDelete_Push` (0x36a1c0) and
//! `RailTube_ctor` (0x372520).
//!
//! ```text
//! Fence_dtor, FlexBridge_dtor, FlexRail_dtor -> WorldObj_dtor (this, flags)
//! Fence_dtor, FlexBridge_dtor -> manager slot 77 (+0x268) -> GraphicsMan_DestroyGridMesh
//!                                                         -> DeferredDelete_Push (the list)
//! FlexRail_dtor -> tube slot 1 (+8) -> RailTube_dtor (guest, 0x372660)
//! FlexRail_ctor_2 -> WorldObj_ctor_2, stream Read, operator_new_named, cMemMan_alloc, RailTube_ctor
//! PS2GraphicsMan_ctor -> cGraphicsMan_ctor (guest, 0x3691f8)
//! GraphicsMan_DestroyGridMesh -> DeferredDelete_Push
//! ```
//!
//! Guest layouts stay where register-level code still reads them (named offsets below); the
//! bodies are typed functions over the guest words: no frame of their own (the old-box buffer
//! of `FlexBridge_dtor` is the one scratch a callee reads through a pointer), no saved registers,
//! no cycle charges. `this`, `flags` and the 64-bit results are whole registers: a pointer's
//! upper half and the flags are handed on unchanged. Every word of an object is read when it is
//! needed, after the calls and stores before it (a callee can change it, and in `FlexBridge_dtor`
//! the instance's corner words alias the object's own corner quads: the second corner reads
//! follow the first corner's store).
//!
//! The virtual calls go through the real v-tables, by address: the manager's v-table word at
//! `+0x10d8` is 0x493950 (`cGraphicsMan`) or 0x493260 (`PS2GraphicsMan`), both with slot 77 =
//! `{0, 0x36a190}` (`GraphicsMan_DestroyGridMesh`), and the rail's tube v-table 0x493068 has
//! slot 1 = `{0, 0x372660}`; the `this` adjustment is the signed halfword at the slot.
//!
//! The callees take only what the typed bodies pass. The old bodies also left stale `a1`..`a3`
//! and `t0`.. in them (the manager in `a2` of the slot-77 call, the object in `a2` of the tube
//! destructor, ...); the typed bodies pass zeros. The proof (`tools/argreads.py`, with the
//! indirect calls resolved through the v-table words dumped from `SLUS_207.72`):
//!
//! | callee | passed | `a1`..`a3`, `t0`.. not passed |
//! |---|---|---|
//! | `WorldObj_dtor` 0x34fbf0 | `(this, flags)` | `a2`, `a3` not read |
//! | slot 77 target `GraphicsMan_DestroyGridMesh` 0x36a190 | `(manager + adjustment, handle)` | `a2`, `a3` not read |
//! | `EA_MemFree` 0x317e98 | `(block)` | `a1`..`a3` not read |
//! | `World_GetNash` 0x2d1be0 | `()` | no argument read |
//! | `SpatialHash_Update` 0x3291e0 | `(nash, 0, instance, new box, old box in t0)` | all passed |
//! | `FlexBridge_SpringsDtor` 0x353db8 | `(this + 0x50, 2)` | `a2`, `a3` not read |
//! | `RailTube_dtor` 0x372660 (tube slot 1) | `(tube + adjustment, 3)` | `a2`, `a3` not read |
//! | `DeferredDelete_Push` 0x36a1c0 | `(mesh)` | `a1`..`a3` not read |
//! | `RailTube_ctor` 0x372520 | `(memory, count * 8 - 9)` | `a2`, `a3` not read |
//! | `WorldObj_ctor_2` 0x34fb90 | `(this, a1, stream)` | `a3` not read |
//! | stream `Read` 0x26ea20 (slot at +0x10) | `(stream + adjustment, this + 0x20, 0x30)` | `a3` not read |
//! | `operator_new_named` 0x317e30, `cMemMan_alloc` 0x317d70 | four arguments, `a3 = 0` | `a3` IS read: zero as the old bodies passed |
//! | `cGraphicsMan_ctor` 0x3691f8 | `(this)` | `a1`..`a3` not read |
//!
//! Not reproduced on purpose: cycle charges, the event checks in the counted loops, the stack
//! frames and saved registers, the stale argument registers above, the void functions' `v0`,
//! the empty `count - 1` loop of `FlexRail_ctor_2` (it only counts down: a count of zero or a
//! huge one would spin for about 2^32 iterations; the boundary test keeps the count at 1..5),
//! the two empty counted loops of `PS2GraphicsMan_ctor`, and the event checks of `RailTube_ctor`'s
//! 262-vertex loop. No kernel service is used.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::node_instance;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `WorldObj_dtor(this, flags)` and `WorldObj_ctor_2(this, a1, stream)`: the base class.
const WORLD_OBJ_DTOR: u32 = 0x0034_fbf0;
const WORLD_OBJ_CTOR_2: u32 = 0x0034_fb90;
/// `EA_MemFree(block)` (native, `ssx3-game-mem`): the block is the whole 64-bit register.
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `operator_new_named(size, name, heap, 0)` and `cMemMan_alloc(size, name, heap, 0)` (native,
/// `ssx3-game-mem`); both read `a3`.
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
/// `DeferredDelete_Push(node)` and `RailTube_ctor(this, count)`: this file's own leaf functions,
/// called by address (the boundary oracle counts the calls).
const DEFERRED_DELETE_PUSH: u32 = 0x0036_a1c0;
const RAIL_TUBE_CTOR: u32 = 0x0037_2520;
/// `World_GetNash()`: the spatial hash the world keeps.
const WORLD_GET_NASH: u32 = 0x002d_1be0;
/// `SpatialHash_Update(nash, 0, instance, new box, old box in t0)`.
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;
/// `FlexBridge_SpringsDtor(springs, 2)`.
const FLEX_BRIDGE_SPRINGS_DTOR: u32 = 0x0035_3db8;
/// `cGraphicsMan_ctor(this)`: the base of `PS2GraphicsMan`.
const GRAPHICS_MAN_CTOR: u32 = 0x0036_91f8;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The v-table word of every object of these classes.
const OBJ_VTABLE: u32 = 0xc;
/// The v-tables the destructors store (`Fence`, `FlexBridge`, `FlexRail`), and the delete flags
/// the tube destructor takes (destruct and free).
const FENCE_VTABLE: u32 = 0x0048_fa00;
const FLEX_BRIDGE_VTABLE: u32 = 0x0049_0270;
const FLEX_RAIL_VTABLE: u32 = 0x0049_00d0;
const DESTRUCT_AND_FREE: u64 = 3;
/// `Fence`: the mesh handle (zero when there is none).
const FENCE_MESH: u32 = 0x40;
/// `FlexBridge`: the mesh handle; the three blocks (freed from the last word to the first); the
/// springs (embedded, destructed with delete flags 2); the instance node (read afresh: its
/// corner words at `+0x60` and `+0x6c` become the object's two corner quads at `+0x90` and
/// `+0xa0`, each `{x, y, z, 1.0}`).
const BRIDGE_MESH: u32 = 0x78;
const BRIDGE_BLOCKS: [u32; 3] = [0x84, 0x80, 0x7c];
const BRIDGE_SPRINGS: u32 = 0x50;
#[cfg(test)]
const BRIDGE_INSTANCE: u32 = 0x18;
const BRIDGE_CORNERS: u32 = 0x90;
const INSTANCE_CORNERS: u32 = 0x60;
const QUAD_SIZE: u32 = 0x10;
const SPRINGS_DELETE_FLAGS: u64 = 2;
const FLOAT_ONE: u32 = 0x3f80_0000;
/// `FlexRail`: the node count (the stream's header is read to `+0x20`, 0x30 bytes), the edge
/// block of `(count - 1) * 0x40` bytes, the tube object.
const RAIL_HEADER: u32 = 0x20;
const RAIL_HEADER_SIZE: u64 = 0x30;
const RAIL_EDGES: u32 = 0x50;
const RAIL_TUBE: u32 = 0x58;
/// The stream's `Read(this, dst, size)` slot (`+0x10` the adjustment halfword, `+0x14` the
/// method) and the tube destructor's slot (`+8`, `+0xc`), as halfword offsets from the v-table.
const STREAM_READ: u32 = 0x10;
const TUBE_DTOR_SLOT: u32 = 0x8;
/// The names and the heap flag the two allocations pass.
const RAIL_EDGES_NAME: u64 = 0x0048_e7c8;
const RAIL_TUBE_NAME: u64 = 0x004a_4008;
const HEAP_FLAGS: u64 = 0x2000_0000;
const RAIL_TUBE_SIZE: u64 = 0xc;
/// The graphics manager: the v-table word at `+0x10d8`, slot 77 (`+0x268`) `DestroyGridMesh`,
/// and the `PS2GraphicsMan` v-table.
const GM_VTABLE: u32 = 0x10d8;
const GM_DESTROY_SLOT: u32 = 0x268;
const PS2_GRAPHICS_MAN_VTABLE: u32 = 0x0049_3260;
/// The game's global words: the graphics manager, the deferred-delete count, the tube's
/// "vertices built" flag and its colour words (`r`, `g`, `b`).
const GP_GRAPHICS_MAN: u32 = 0x2a90;
const GP_DEFERRED_COUNT: u32 = 0x2a98;
const GP_TUBE_BUILT: u32 = 0x113c;
const GP_TUBE_COLOR: u32 = 0x10f0;
/// The deferred-delete table: one list head per frame slot, a node's first word the next.
const DEFERRED_TABLE: u32 = 0x0053_ab40;
/// The rail tube: its v-table, the table of vertices every tube shares (0x106 of 0x30 bytes) and
/// the fields written in each.
const RAIL_TUBE_VTABLE: u32 = 0x0049_3068;
const VERTEX_V: u32 = 4;
const TUBE_TABLE: u32 = 0x0050_1440;
const TUBE_STRIDE: u32 = 0x30;
const TUBE_VERTICES: u32 = 0x106;

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Run `f` with a scratch buffer of `size` bytes below `sp` (what a register-level callee reads
/// through a pointer); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function at `f` with the whole 64-bit registers `a0`..`a3`; its whole `v0`.
fn call64(c: &mut Cpu, f: u32, args: [u64; 4]) -> R<u64> {
    for (reg, v) in [A0, A1, A2, A3].into_iter().zip(args) {
        c.g[reg][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The method at `slot` of the v-table the word at `obj + vtable_at` points to, called with
/// `this = obj + adjustment` (the signed halfword at the slot) and the rest of the arguments; its
/// whole `v0`.
fn vcall(c: &mut Cpu, obj: u32, vtable_at: u32, slot: u32, rest: [u64; 3]) -> R<u64> {
    let vtable = rd32(c, at(obj, vtable_at));
    let adjust = c.lh(at(vtable, slot)) as u32;
    let method = rd32(c, at(vtable, slot + 4));
    call64(c, method, [sx(at(obj, adjust)), rest[0], rest[1], rest[2]])
}

/// Slot 77 of the graphics manager the game keeps (read now: the manager can change under the
/// calls before it): destroy the grid mesh `handle`.
fn destroy_grid_mesh(c: &mut Cpu, handle: u32) -> R<()> {
    let globals = gp(c);
    let manager = rd32(c, at(globals, GP_GRAPHICS_MAN));
    vcall(c, manager, GM_VTABLE, GM_DESTROY_SLOT, [sx(handle), 0, 0])?;
    Ok(())
}

// --- The destructors. --------------------------------------------------------------------------

/// `Fence_dtor(this, flags)`: set the v-table; destroy the mesh if there is a handle; the
/// `WorldObj` base with the same `(this, flags)`.
pub fn fence_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this32 = this as u32;
    wr32(c, at(this32, OBJ_VTABLE), FENCE_VTABLE);
    let handle = rd32(c, at(this32, FENCE_MESH));
    if handle != 0 {
        destroy_grid_mesh(c, handle)?;
    }
    call64(c, WORLD_OBJ_DTOR, [this, flags, 0, 0])?;
    Ok(())
}

/// The three corner words at `inst + offset`, as bits (the old body copied them through the
/// float registers: no conversion).
fn corner(c: &mut Cpu, inst: u32, offset: u32) -> u128 {
    let x = rd32(c, at(inst, offset)) as u128;
    let y = rd32(c, at(inst, offset + 4)) as u128;
    let z = rd32(c, at(inst, offset + 8)) as u128;
    x | y << 32 | z << 64 | (FLOAT_ONE as u128) << 96
}

/// `FlexBridge_dtor(this, flags)`: set the v-table; free the three blocks that are set, each word
/// read after the previous free; destroy the mesh (the manager is read after the frees); copy the
/// two corner quads into a scratch (the old box); read the instance node (after the mesh
/// destruction) and replace the corner quads with its two corners, the second corner's words read
/// after the first quad's store (the instance can overlap the object's own quads); tell the
/// spatial hash the instance moved from the old box to the new one; destruct the springs; the
/// `WorldObj` base with the same `(this, flags)`.
pub fn flex_bridge_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this32 = this as u32;
    wr32(c, at(this32, OBJ_VTABLE), FLEX_BRIDGE_VTABLE);
    for offset in BRIDGE_BLOCKS {
        let block = rd32(c, at(this32, offset));
        if block != 0 {
            call64(c, EA_MEM_FREE, [sx(block), 0, 0, 0])?;
        }
    }
    let handle = rd32(c, at(this32, BRIDGE_MESH));
    destroy_grid_mesh(c, handle)?;
    let corners = at(this32, BRIDGE_CORNERS);
    framed(c, 2 * QUAD_SIZE, |c, old_box| {
        let quads = [
            c.bus.read128(at(corners, 0)),
            c.bus.read128(at(corners, QUAD_SIZE)),
        ];
        for (k, quad) in quads.into_iter().enumerate() {
            c.bus.write128(at(old_box, k as u32 * QUAD_SIZE), quad);
        }
        let inst = node_instance(c, this32);
        for k in 0..2 {
            let quad = corner(c, inst, INSTANCE_CORNERS + 12 * k);
            c.bus.write128(at(corners, k * QUAD_SIZE), quad);
        }
        let nash = call64(c, WORLD_GET_NASH, [0; 4])?;
        c.g[T0][0] = sx(old_box);
        call64(c, SPATIAL_HASH_UPDATE, [nash, 0, sx(inst), sx(corners)])?;
        Ok(())
    })?;
    call64(
        c,
        FLEX_BRIDGE_SPRINGS_DTOR,
        [sx(at(this32, BRIDGE_SPRINGS)), SPRINGS_DELETE_FLAGS, 0, 0],
    )?;
    call64(c, WORLD_OBJ_DTOR, [this, flags, 0, 0])?;
    Ok(())
}

/// `FlexRail_dtor(this, flags)`: set the v-table; free the edge block if there is one; destruct
/// and free the tube through its v-table if there is one (the word is read after the free); the
/// `WorldObj` base with the same `(this, flags)`.
pub fn flex_rail_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this32 = this as u32;
    wr32(c, at(this32, OBJ_VTABLE), FLEX_RAIL_VTABLE);
    let edges = rd32(c, at(this32, RAIL_EDGES));
    if edges != 0 {
        call64(c, EA_MEM_FREE, [sx(edges), 0, 0, 0])?;
    }
    let tube = rd32(c, at(this32, RAIL_TUBE));
    if tube != 0 {
        vcall(c, tube, 0, TUBE_DTOR_SLOT, [DESTRUCT_AND_FREE, 0, 0])?;
    }
    call64(c, WORLD_OBJ_DTOR, [this, flags, 0, 0])?;
    Ok(())
}

// --- The constructors and the deferred delete. -------------------------------------------------

/// `FlexRail_ctor_2(this, a1, stream)`: the `WorldObj` base with the same arguments; set the
/// v-table; read the 0x30-byte header (to `this + 0x20`) through the stream's v-table; allocate
/// the edge block of `(count - 1) * 0x40` bytes (the count read after the header) and store its
/// low word; allocate the tube's 12 bytes and construct it with `count * 8 - 9` (the count read
/// again after the allocation) and store the result's low word. The result is `this`.
pub fn flex_rail_node_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let this32 = this as u32;
    call64(c, WORLD_OBJ_CTOR_2, [this, a1, stream, 0])?;
    wr32(c, at(this32, OBJ_VTABLE), FLEX_RAIL_VTABLE);
    vcall(
        c,
        stream as u32,
        0,
        STREAM_READ,
        [sx(at(this32, RAIL_HEADER)), RAIL_HEADER_SIZE, 0],
    )?;
    let count = rd32(c, at(this32, RAIL_HEADER));
    let edges = call64(
        c,
        OPERATOR_NEW_NAMED,
        [
            sx(count.wrapping_sub(1).wrapping_shl(6)),
            RAIL_EDGES_NAME,
            HEAP_FLAGS,
            0,
        ],
    )?;
    wr32(c, at(this32, RAIL_EDGES), edges as u32);
    let mem = call64(
        c,
        MEM_MAN_ALLOC,
        [RAIL_TUBE_SIZE, RAIL_TUBE_NAME, HEAP_FLAGS, 0],
    )?;
    let count = rd32(c, at(this32, RAIL_HEADER));
    let tube = call64(
        c,
        RAIL_TUBE_CTOR,
        [mem, sx(count.wrapping_shl(3).wrapping_sub(9)), 0, 0],
    )?;
    wr32(c, at(this32, RAIL_TUBE), tube as u32);
    Ok(this)
}

/// `PS2GraphicsMan_ctor(this)`: the `cGraphicsMan` base, then the `PS2GraphicsMan` v-table. The
/// result is `this` (not the base's).
pub fn ps2_graphics_man_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    call64(c, GRAPHICS_MAN_CTOR, [this, 0, 0, 0])?;
    wr32(c, at(this as u32, GM_VTABLE), PS2_GRAPHICS_MAN_VTABLE);
    Ok(this)
}

/// `GraphicsMan_DestroyGridMesh(manager, mesh)`: the mesh goes on the deferred-delete list (the
/// manager is not used).
pub fn graphics_man_destroy_grid_mesh(c: &mut Cpu, _manager: u64, mesh: u64) -> R<()> {
    call64(c, DEFERRED_DELETE_PUSH, [mesh, 0, 0, 0])?;
    Ok(())
}

/// `DeferredDelete_Push(node)`: push `node` onto the list at the slot the global count picks
/// (`table + count * 4`, in 32 bits): its first word is the old head. The head is read before
/// the stores, the slot is stored last (a node that is the slot ends up as the head).
pub fn deferred_delete_push(c: &mut Cpu, node: u64) {
    let globals = gp(c);
    let count = rd32(c, at(globals, GP_DEFERRED_COUNT));
    let slot = at(DEFERRED_TABLE, count.wrapping_shl(2));
    let head = rd32(c, slot);
    wr32(c, node as u32, head);
    wr32(c, slot, node as u32);
}

/// `RailTube_ctor(this, count)`: store the count, the v-table and a zero, in that order (the
/// colour words and the built flag are read after them: `this` can overlap the globals; the flag
/// is read first); then, once for the game (the flag is set at the end), fill the shared table
/// of 0x106 vertices: the colour words from the globals at `+0x10`.., alpha 0xff at `+0x1c`,
/// `1.0` at `+8`, zero at `+0` and `+0xc`, and `+4` alternating 0 and `1.0`. The result
/// is `this`, whole.
pub fn rail_tube_ctor(c: &mut Cpu, this: u64, count: u64) -> u64 {
    let this32 = this as u32;
    let globals = gp(c);
    let built = rd32(c, at(globals, GP_TUBE_BUILT));
    wr32(c, at(this32, 4), count as u32);
    wr32(c, this32, RAIL_TUBE_VTABLE);
    wr32(c, at(this32, 8), 0);
    if built == 0 {
        let color = at(globals, GP_TUBE_COLOR);
        let rgb = [rd32(c, color), rd32(c, at(color, 4)), rd32(c, at(color, 8))];
        for i in 0..TUBE_VERTICES {
            let v = at(TUBE_TABLE, TUBE_STRIDE * i);
            wr32(c, at(v, 0x1c), 0xff);
            for (k, word) in rgb.into_iter().enumerate() {
                wr32(c, at(v, 0x10 + 4 * k as u32), word);
            }
            wr32(c, at(v, 8), FLOAT_ONE);
            wr32(c, at(v, 0xc), 0);
            wr32(c, v, 0);
            wr32(c, at(v, VERTEX_V), if i & 1 != 0 { FLOAT_ONE } else { 0 });
        }
        wr32(c, at(globals, GP_TUBE_BUILT), 1);
    }
    this
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the whole 64-bit result and the caller's return address
/// back (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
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

fn a_fence_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flex_bridge_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flex_rail_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flex_rail_node_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_node_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done64(c, ra, r);
}

fn a_ps2_graphics_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_ctor(c, arg64(c, 0));
    done64(c, ra, r);
}

fn a_graphics_man_destroy_grid_mesh(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = graphics_man_destroy_grid_mesh(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_deferred_delete_push(c: &mut Cpu) {
    deferred_delete_push(c, arg64(c, 0));
    ret(c);
}

fn a_rail_tube_ctor(c: &mut Cpu) {
    let this = rail_tube_ctor(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = this;
    ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_cb80, a_fence_dtor, "Fence_dtor"),
    (0x0034_6568, a_flex_bridge_dtor, "FlexBridge_dtor"),
    (0x0034_7f90, a_flex_rail_dtor, "FlexRail_dtor"),
    (0x0034_7ea8, a_flex_rail_node_ctor_2, "FlexRail_ctor_2"),
    (0x0039_5288, a_ps2_graphics_man_ctor, "PS2GraphicsMan_ctor"),
    (
        0x0036_a190,
        a_graphics_man_destroy_grid_mesh,
        "GraphicsMan_DestroyGridMesh",
    ),
    (0x0036_a1c0, a_deferred_delete_push, "DeferredDelete_Push"),
    (0x0037_2520, a_rail_tube_ctor, "RailTube_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};

    const SEEDS: u32 = 300;
    // The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8370;
    const MAGIC: u32 = 0x5e0a_0037;
    const STACK: u32 = crate::difftest::SP;
    // The call counter, the call index the fakes unwind at (none: all ones), the mutation word
    // (nibble `k`: what the `k`-th `EA_MemFree` does to the object, nibble 3: what the slot-77
    // target does, bit 8: what the allocation does), the free counter, the script of answers (8
    // whole registers), the stream's words (16), the word the wrappers store the outcome in, and
    // the journal: one 0x80-byte slot per fake call (a tag, the whole registers the callee reads
    // at +0x08, and 16 words the effect saw at +0x40).
    const COUNTER: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const MUTATE: u32 = DATA + 0x1_0008;
    const FREE_COUNTER: u32 = DATA + 0x1_000c;
    const SCRIPT: u32 = DATA + 0x1_0040;
    const WORDS: u32 = DATA + 0x1_0100;
    const RESULT: u32 = DATA + 0x1_0200;
    const JOURNAL: u32 = DATA + 0x1_0400;

    // The fixtures (all 16-aligned). The managers (0x1100 bytes: the v-table word at +0x10d8)
    // and the custom manager v-table (slot 77 at +0x268); the object (the same address in every
    // test) with two instance nodes, two blocks, two tubes and the custom tube v-table (slot 1
    // at +8); the stream with its v-table; the tube's memory; two list nodes; the graphics
    // manager under construction.
    const MGRS: [u32; 2] = [DATA + 0x2_0000, DATA + 0x2_2000];
    const MGR_VT: u32 = DATA + 0x2_4000;
    const THIS: u32 = DATA + 0x2_5000;
    const INSTS: [u32; 2] = [DATA + 0x2_5400, DATA + 0x2_5600];
    const BLOCKS: [u32; 2] = [DATA + 0x2_5800, DATA + 0x2_5900];
    const TUBES: [u32; 2] = [DATA + 0x2_6000, DATA + 0x2_6100];
    const TUBE_VT: u32 = DATA + 0x2_6400;
    const STREAM_VT: u32 = DATA + 0x2_7000;
    const STREAM: u32 = DATA + 0x2_7100;
    const TUBE_MEM: u32 = DATA + 0x2_7400;
    const NODES: [u32; 2] = [DATA + 0x2_7800, DATA + 0x2_7900];
    const GM: u32 = DATA + 0x2_8000;
    // The real v-tables of the game: the manager's two, with slot 77 = `{0, 0x36a190}`.
    const REAL_MGR_VTS: [u32; 2] = [0x0049_3950, PS2_GRAPHICS_MAN_VTABLE];
    const GRID_MESH_DESTROYER: u32 = 0x0036_a190;
    const RAIL_TUBE_DTOR: u32 = 0x0037_2660;
    const REPLAY_READ: u32 = 0x0026_ea20;
    // The `this` adjustments the v-table slots take, as halfwords.
    const ADJUSTMENTS: [u32; 6] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000];
    // Mesh handles (zero: none), and blocks, tubes and handles the mutations swap in.
    const HANDLES: [u32; 6] = [0, 0x1234_5670, 0x8000_1234, 0xffff_fff0, 0x40, 1];
    const BLOCK_WORDS: [u32; 6] = [0, 0, BLOCKS[0], BLOCKS[1], 0x8000_1234, 0xffff_fff0];
    const NEW_HANDLE: u32 = 0x7777_0010;
    // The instance nodes: two own ones and addresses inside the object (so the instance's
    // corner words are the object's own: `THIS + 0x20 + 0x60` is `THIS + 0x80`, ...).
    const INST_WORDS: [u32; 7] = [
        INSTS[0],
        INSTS[1],
        THIS + 0x20,
        THIS + 0x28,
        THIS + 0x30,
        THIS + 0x38,
        THIS + 0x40,
    ];
    // Deferred-delete counts: none, a few, and counts whose `* 4` wraps in 32 bits.
    const COUNTS: [u32; 11] = [
        0,
        1,
        5,
        0x100,
        0x4000_0000,
        0x4000_0001,
        0x4000_0003,
        0x3fff_ffff,
        0xffff_ff00,
        0xffff_ffff,
        0x8000_0000,
    ];
    // The delete flags: bit 0 set and clear, with the other bits and the upper half set.
    const FLAGS: [u64; 8] = [
        0,
        1,
        2,
        3,
        0x1_0000_0001,
        !0,
        0xffff_ffff_8000_0000,
        0x1234_5678_9abc_def1,
    ];
    // Answers whose whole register matters.
    const WIDE: [u64; 8] = [
        0,
        1,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        !0,
        0x8000_0000,
        0xffff_ffff_8000_0000,
        0x1234_5678_9abc_def0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn get32(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    fn word64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    // An argument register for the low word `v`: sign-extended, one time in four with a random
    // upper half (the bodies use the low word of a pointer argument or hand it on whole).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // The flags: mostly one of the list, sometimes a random whole register.
    fn pick_flags(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => word64(r),
            _ => pick64(r, &FLAGS),
        }
    }

    // The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // The v-table slot `slot` of `vt`: a random `this` adjustment halfword (with a random upper
    // half) and a method.
    fn put_slot(c: &mut Cpu, r: &mut Rng, vt: u32, slot: u32, method: u32) {
        let adjustment = pick(r, &ADJUSTMENTS);
        let padding = r.next_u32() << 16;
        put32(c, vt + slot, adjustment | padding);
        put32(c, vt + slot + 4, method);
    }

    // --- The fake callees. -----------------------------------------------------------------------

    // A whole register for the journal. The bodies pass buffers of their own frames, which sit
    // at other stack addresses in the old and the typed body: a low word in the stack window is
    // logged as 1 (the upper half is kept).
    fn win(v: u64) -> u64 {
        if (STACK - 0x1000..STACK).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    // Open the journal slot of this call (the tag and the whole registers the callee reads); the
    // call number.
    fn journal(c: &mut Cpu, tag: u64, regs: &[usize]) -> u32 {
        let n = get32(c, COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x80 * (n % 16);
        put64(c, slot, tag);
        for (i, r) in regs.iter().enumerate() {
            let v = c.g[*r][0];
            put64(c, slot + 8 + 8 * i as u32, win(v));
        }
        n
    }

    // Word `i` (0..16) the effect of call `n` saw.
    fn extra(c: &mut Cpu, n: u32, i: u32, v: u32) {
        put32(c, JOURNAL + 0x80 * (n % 16) + 0x40 + 4 * i, v);
    }

    // Answer call `n` with the next scripted whole `v0`; return, or unwind when this is the call
    // the fixture picked.
    fn finish(c: &mut Cpu, n: u32) {
        c.g[V0][0] = c.bus.read64(SCRIPT + 8 * (n % 8));
        c.pc = if n == get32(c, UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    // The object's words at the time of a call: the v-table, the instance node, the fence mesh,
    // the edge block, the tube, the bridge's mesh handle and blocks, the manager the game
    // keeps, and the corner quads' first words.
    fn snap(c: &mut Cpu, n: u32) {
        let manager = get32(c, at(GAME_GP, GP_GRAPHICS_MAN));
        let words = [
            get32(c, THIS + 0xc),
            get32(c, THIS + 0x18),
            get32(c, THIS + 0x20),
            get32(c, THIS + 0x40),
            get32(c, THIS + 0x50),
            get32(c, THIS + 0x58),
            get32(c, THIS + 0x78),
            get32(c, THIS + 0x7c),
            get32(c, THIS + 0x80),
            get32(c, THIS + 0x84),
            manager,
            get32(c, THIS + 0x90),
            get32(c, THIS + 0x94),
            get32(c, THIS + 0x98),
            get32(c, THIS + 0x9c),
            get32(c, THIS + 0xa0),
        ];
        for (i, w) in words.into_iter().enumerate() {
            extra(c, n, i as u32, w);
        }
    }

    // `EA_MemFree`: the snapshot, then what the mutation word's nibble for this free does (the
    // words read after the free are changed): 1/2/9, the second block; 3/4/10, the third; 5/6/7,
    // the mesh handle; 8, the manager the game keeps; 11/12, the rail's tube.
    fn effect_mem_free(c: &mut Cpu, n: u32) {
        snap(c, n);
        let k = get32(c, FREE_COUNTER);
        put32(c, FREE_COUNTER, k + 1);
        match (get32(c, MUTATE) >> (4 * (k % 8))) & 0xf {
            1 => put32(c, THIS + 0x80, BLOCKS[1]),
            2 => put32(c, THIS + 0x80, 0),
            3 => put32(c, THIS + 0x7c, BLOCKS[1]),
            4 => put32(c, THIS + 0x7c, 0),
            5 => put32(c, THIS + 0x78, NEW_HANDLE),
            6 => put32(c, THIS + 0x78, 0),
            7 => put32(c, THIS + 0x78, 0xffff_fff0),
            8 => put32(c, at(GAME_GP, GP_GRAPHICS_MAN), MGRS[1]),
            9 => put32(c, THIS + 0x80, 0xffff_fff0),
            10 => put32(c, THIS + 0x7c, 0x8000_1234),
            11 => put32(c, THIS + 0x58, TUBES[1]),
            12 => put32(c, THIS + 0x58, 0),
            _ => {}
        }
    }

    // The slot-77 target (the real `GraphicsMan_DestroyGridMesh`'s address): the snapshot, then
    // what the mutation word's nibble 3 does: 1, junk words into the corner quads (copied into
    // the old box after the call); 2/3/4, another instance node (read after the call).
    fn effect_destroy(c: &mut Cpu, n: u32) {
        snap(c, n);
        match (get32(c, MUTATE) >> 12) & 0xf {
            1 => {
                for i in 0..8 {
                    let w = get32(c, WORDS + 0x40 + 4 * i);
                    put32(c, THIS + 0x90 + 4 * i, w);
                }
            }
            2 => put32(c, THIS + 0x18, INSTS[1]),
            3 => put32(c, THIS + 0x18, THIS + 0x30),
            4 => put32(c, THIS + 0x18, THIS + 0x28),
            _ => {}
        }
    }

    // `SpatialHash_Update`: the old box (`t0`, in the stack window) and the new box (`a3`).
    fn effect_spatial(c: &mut Cpu, n: u32) {
        let (old_box, new_box) = (c.g[T0][0] as u32, c.g[A3][0] as u32);
        if (STACK - 0x1000..STACK).contains(&old_box) && new_box < 0x0200_0000 {
            for i in 0..8 {
                let (old_word, new_word) = (get32(c, old_box + 4 * i), get32(c, new_box + 4 * i));
                extra(c, n, i, old_word);
                extra(c, n, 8 + i, new_word);
            }
        }
    }

    // `WorldObj_ctor_2`: junk where the derived constructor stores afterwards (the v-table, the
    // edge block and the tube words).
    fn effect_world_ctor(c: &mut Cpu, n: u32) {
        let this = c.g[A0][0] as u32;
        put32(c, at(this, 0xc), 0x1111_1100 | n);
        put32(c, at(this, 0x50), 0x2222_2200 | n);
        put32(c, at(this, 0x58), 0x3333_3300 | n);
    }

    // The stream's `Read(this, dst, size)`: `size / 4` words of the fixture's words (starting at
    // the call's number) at `dst`.
    fn effect_read(c: &mut Cpu, n: u32) {
        let (dst, size) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        for i in 0..size.min(0x40) / 4 {
            let w = get32(c, WORDS + 4 * ((n + i) % 16));
            put32(c, dst.wrapping_add(4 * i), w);
        }
    }

    // `cMemMan_alloc`: the snapshot; with the mutation word's bit 8 the allocation changes the
    // node count (read again after it).
    fn effect_alloc(c: &mut Cpu, n: u32) {
        snap(c, n);
        if get32(c, MUTATE) & 0x100 != 0 {
            let count = 1 + get32(c, THIS + 0x20) % 5;
            put32(c, THIS + 0x20, count);
        }
    }

    // `cGraphicsMan_ctor`: the base's v-table, over the junk the derived constructor then
    // replaces.
    fn effect_gm_ctor(c: &mut Cpu, _: u32) {
        let this = c.g[A0][0] as u32;
        put32(c, at(this, GM_VTABLE), REAL_MGR_VTS[0]);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:literal [$($reg:expr),*] $effect:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let n = journal(c, $tag, &[$($reg),*]);
                    let effect: fn(&mut Cpu, u32) = $effect;
                    effect(c, n);
                    finish(c, n);
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake journals the registers its real callee reads (the proof is in the module doc):
    // `EA_MemFree` `a0`; `World_GetNash` none; the others as the table says. The leaf functions
    // (`DeferredDelete_Push`, `RailTube_ctor`) are not faked: their generated bodies run in the
    // old side.
    gated_fakes! {
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated 1 [A0] effect_mem_free;
        fake_destroy s12 OVERRIDE_0036A190 f_0036a190__generated 2 [A0, A1] effect_destroy;
        fake_world_dtor s11 OVERRIDE_0034FBF0 f_0034fbf0__generated 3 [A0, A1] snap;
        fake_get_nash s09 OVERRIDE_002D1BE0 f_002d1be0__generated 4 [] snap;
        fake_spatial s10 OVERRIDE_003291E0 f_003291e0__generated 5 [A0, A1, A2, A3, T0] effect_spatial;
        fake_springs_dtor s11 OVERRIDE_00353DB8 f_00353db8__generated 6 [A0, A1] snap;
        fake_tube_dtor s12 OVERRIDE_00372660 f_00372660__generated 7 [A0, A1] snap;
        fake_world_ctor s11 OVERRIDE_0034FB90 f_0034fb90__generated 8 [A0, A1, A2] effect_world_ctor;
        fake_replay_read s07 OVERRIDE_0026EA20 f_0026ea20__generated 9 [A0, A1, A2] effect_read;
        fake_new_named s10 OVERRIDE_00317E30 f_00317e30__generated 10 [A0, A1, A2, A3] snap;
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated 11 [A0, A1, A2, A3] effect_alloc;
        fake_gm_ctor s12 OVERRIDE_003691F8 f_003691f8__generated 12 [A0] effect_gm_ctor;
    }

    // --- The machine. ----------------------------------------------------------------------------

    // The world the bodies run in: the counters, the mutation word (random), the scripted answers
    // (whole registers), the journal, the stream's words and the stack window zeroed; on one seed
    // in seven the call numbered `(seed / 7) % calls` unwinds (`calls`: the most calls the
    // function makes; none if zero).
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32, calls: u32) {
        put32(c, COUNTER, 0);
        put32(c, FREE_COUNTER, 0);
        let mutate = r.next_u32();
        put32(c, MUTATE, mutate);
        let unwind = if calls > 0 && seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            !0
        };
        put32(c, UNWIND_AT, unwind);
        for k in 0..8 {
            let v = pick64(r, &WIDE);
            put64(c, SCRIPT + 8 * k, v);
        }
        fill(c, r, WORDS, 0x30);
        for off in (0..0x800).step_by(4) {
            put32(c, JOURNAL + off, 0);
        }
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    // A scrambled machine at `entry`, the fakes armed, the game's image loaded (the v-tables),
    // the world set up, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                elf_image(c);
                world(c, &mut r, seed, calls);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Store the outcome the oracle compares (it compares RAM, not registers): where the function
    // went and, once it returned, the stack and return registers and (for the functions with a
    // result) the whole `v0`.
    fn outcome(c: &mut Cpu, ra: u32, whole_v0: bool) {
        let (v0, pc, sp, ra_now) = (c.g[V0][0], c.pc, c.g[SP][0], c.g[RA][0]);
        put64(c, RESULT + 8, pc as u64);
        if pc == ra {
            put64(c, RESULT + 0x10, sp);
            put64(c, RESULT + 0x18, ra_now);
            if whole_v0 {
                put64(c, RESULT, v0);
            }
        }
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr, $whole_v0:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra, $whole_v0);
            }
        };
    }

    // The manager the game keeps (one of two) with a v-table word that is one of the game's two
    // real ones or the custom one (slot 77 at a random adjustment, the real target).
    fn managers(c: &mut Cpu, r: &mut Rng) {
        put_slot(c, r, MGR_VT, GM_DESTROY_SLOT, GRID_MESH_DESTROYER);
        for m in MGRS {
            let vt = pick(r, &[REAL_MGR_VTS[0], REAL_MGR_VTS[1], MGR_VT]);
            put32(c, at(m, GM_VTABLE), vt);
        }
        let m = pick(r, &MGRS);
        put32(c, at(GAME_GP, GP_GRAPHICS_MAN), m);
    }

    // --- Fence_dtor. -----------------------------------------------------------------------------

    wrapped!(old_fence_dtor, ssx3_ee::s11::f_0034cb80__generated, false);
    wrapped!(typed_fence_dtor, a_fence_dtor, false);

    // Branches: the mesh handle zero (the manager is then not read: its word is junk on half of
    // those seeds) or not (a handle with the high bit set is passed sign-extended); the
    // manager's v-table word one of the real two or the custom one with the slot-77 adjustment
    // at the six values (the manager and the adjustment make `a0`, journaled whole); the
    // v-table word stored first (journaled by the base destructor's fake); `this` a pointer
    // with a random upper half on one seed in four (handed on whole to the base destructor with
    // the flags, random upper halves and bit 0 set or clear); one seed in seven unwinds in the
    // slot-77 call or the base destructor.
    #[test]
    fn fence_dtor_boundary() {
        run(
            old_fence_dtor,
            typed_fence_dtor,
            0x0034_cb80,
            SEEDS,
            2,
            &|c, r| {
                fill(c, r, THIS, 0x80);
                managers(c, r);
                let handle = pick(r, &HANDLES);
                put32(c, THIS + FENCE_MESH, handle);
                if handle == 0 && r.next_u32() % 2 == 0 {
                    put32(c, at(GAME_GP, GP_GRAPHICS_MAN), 0xdead_beef);
                }
                let this = junk(r, THIS);
                let flags = pick_flags(r);
                args64(c, &[this, flags]);
            },
        );
    }

    // --- FlexBridge_dtor. ------------------------------------------------------------------------

    wrapped!(
        old_flex_bridge_dtor,
        ssx3_ee::s11::f_00346568__generated,
        false
    );
    wrapped!(typed_flex_bridge_dtor, a_flex_bridge_dtor, false);

    // Branches: each of the three blocks null, a pointer or a negative word (freed with the
    // sign-extended word; the words are read in the order 0x84, 0x80, 0x7c, each after the
    // previous free: the mutation word's nibbles change the next words, the mesh handle and the
    // manager after a free); the mesh destroyed with a zero, a plain, a negative or a swapped
    // handle through the real or the custom manager v-table; the instance node an own one, or
    // one of the object's own addresses (`THIS + 0x20` .. `+ 0x40`: its corner words are the
    // object's corner quads, so the second corner's reads must follow the first quad's store,
    // and the old box must be copied before it), changed by the slot-77 call (nibble 3: junk
    // corner quads copied into the old box afterwards, another instance read afterwards); the
    // spatial hash gets the whole scripted nash, 0, the instance, the new box and the old box
    // (the words at both are journaled: the old box is the object's quads from before the
    // call); the springs get `(this + 0x50, 2)` and the base destructor `(this, flags)` whole
    // (the v-table word stored first); one seed in seven unwinds at one of the up to eight
    // calls.
    #[test]
    fn flex_bridge_dtor_boundary() {
        run(
            old_flex_bridge_dtor,
            typed_flex_bridge_dtor,
            0x0034_6568,
            2 * SEEDS,
            8,
            &|c, r| {
                fill(c, r, THIS, 0x80);
                for inst in INSTS {
                    fill(c, r, inst, 0x20);
                }
                managers(c, r);
                for offset in BRIDGE_BLOCKS {
                    let block = pick(r, &BLOCK_WORDS);
                    put32(c, THIS + offset, block);
                }
                let handle = pick(r, &HANDLES);
                put32(c, THIS + BRIDGE_MESH, handle);
                let inst = pick(r, &INST_WORDS);
                put32(c, THIS + BRIDGE_INSTANCE, inst);
                let this = junk(r, THIS);
                let flags = pick_flags(r);
                args64(c, &[this, flags]);
            },
        );
    }

    // --- FlexRail_dtor. --------------------------------------------------------------------------

    wrapped!(
        old_flex_rail_dtor,
        ssx3_ee::s11::f_00347f90__generated,
        false
    );
    wrapped!(typed_flex_rail_dtor, a_flex_rail_dtor, false);

    // Branches: the edge block null, a pointer or a negative word (freed sign-extended); the tube
    // null or one of two tubes (the word read after the free: the free changes it to the other
    // tube or to null on a third of the seeds), whose v-table word is the real one (slot 1 =
    // `{0, 0x372660}`) or the custom one with the slot-1 adjustment at the six values; the tube
    // destructor gets `(tube + adjustment, 3)`; the v-table word stored first; the base
    // destructor gets `this` and the flags whole; one seed in seven unwinds at one of the three
    // calls.
    #[test]
    fn flex_rail_dtor_boundary() {
        run(
            old_flex_rail_dtor,
            typed_flex_rail_dtor,
            0x0034_7f90,
            SEEDS,
            3,
            &|c, r| {
                fill(c, r, THIS, 0x80);
                put_slot(c, r, TUBE_VT, TUBE_DTOR_SLOT, RAIL_TUBE_DTOR);
                for tube in TUBES {
                    fill(c, r, tube, 8);
                    let vt = pick(r, &[RAIL_TUBE_VTABLE, TUBE_VT]);
                    put32(c, tube, vt);
                }
                let edges = pick(r, &BLOCK_WORDS);
                put32(c, THIS + RAIL_EDGES, edges);
                let tube = pick(r, &[0, TUBES[0], TUBES[1], TUBES[1]]);
                put32(c, THIS + RAIL_TUBE, tube);
                let mutate = pick(r, &[0, 11, 12, 11]);
                put32(c, MUTATE, mutate);
                let this = junk(r, THIS);
                let flags = pick_flags(r);
                args64(c, &[this, flags]);
            },
        );
    }

    // --- FlexRail_ctor_2. ------------------------------------------------------------------------

    wrapped!(
        old_flex_rail_ctor,
        ssx3_ee::s11::f_00347ea8__generated,
        true
    );
    wrapped!(typed_flex_rail_ctor, a_flex_rail_node_ctor_2, true);

    // Branches: the base constructor with `this`, `a1` and the stream whole (random upper
    // halves stay), its junk v-table, edge block and tube words overwritten afterwards; the
    // header read through the stream's v-table at the six adjustments (`(stream + adjustment,
    // this + 0x20, 0x30)`: the count word is the second word of the stream's words, 1 to 5:
    // the loop of the old body counts down from `count - 2` and is skipped); the edge block of
    // `(count - 1) * 0x40` bytes with the names and `a3 = 0`, its whole scripted result stored
    // as a low word; the tube memory (a whole pointer, with a random upper half) allocated with
    // `(12, name, heap, 0)` and constructed (the real `RailTube_ctor`, both sides) with `count *
    // 8 - 9` and the count read again after the allocation (the mutation word's bit 8 changes
    // it); the tube's vertex table built or already built (the global flag, with random
    // colour words); the tube pointer stored as a low word; `this` whole as the result; one
    // seed in seven unwinds at one of the four calls.
    #[test]
    fn flex_rail_node_ctor_2_boundary() {
        run(
            old_flex_rail_ctor,
            typed_flex_rail_ctor,
            0x0034_7ea8,
            SEEDS,
            4,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                fill(c, r, TUBE_MEM, 8);
                fill(c, r, STREAM, 4);
                put_slot(c, r, STREAM_VT, STREAM_READ, REPLAY_READ);
                put32(c, STREAM, STREAM_VT);
                let count = 1 + r.next_u32() % 5;
                put32(c, WORDS + 4, count);
                let mem = junk(r, TUBE_MEM);
                put64(c, SCRIPT + 8 * 3, mem);
                let built = pick(r, &[0, 0, 1, 0xffff_ffff]);
                put32(c, at(GAME_GP, GP_TUBE_BUILT), built);
                fill(c, r, at(GAME_GP, GP_TUBE_COLOR), 3);
                let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
                args64(c, &[this, a1, stream]);
            },
        );
    }

    // --- PS2GraphicsMan_ctor. --------------------------------------------------------------------

    wrapped!(old_ps2_gm_ctor, ssx3_ee::s13::f_00395288__generated, true);
    wrapped!(typed_ps2_gm_ctor, a_ps2_graphics_man_ctor, true);

    // Branches: none but the base constructor (faked: it leaves the real base v-table, a junk
    // whole `v0` and journals `this` whole); the `PS2GraphicsMan` v-table stored after it; `this`
    // whole as the result (not the callee's); one seed in seven unwinds in the base constructor.
    #[test]
    fn ps2_graphics_man_ctor_boundary() {
        run(
            old_ps2_gm_ctor,
            typed_ps2_gm_ctor,
            0x0039_5288,
            SEEDS,
            1,
            &|c, r| {
                fill(c, r, GM, 0x40);
                let junk_vt = r.next_u32();
                put32(c, GM + GM_VTABLE, junk_vt);
                let this = junk(r, GM);
                args64(c, &[this]);
            },
        );
    }

    // --- DeferredDelete_Push and GraphicsMan_DestroyGridMesh. ------------------------------------

    wrapped!(old_push, ssx3_ee::s12::f_0036a1c0__generated, false);
    wrapped!(typed_push, a_deferred_delete_push, false);
    wrapped!(old_destroy_mesh, ssx3_ee::s12::f_0036a190__generated, false);
    wrapped!(typed_destroy_mesh, a_graphics_man_destroy_grid_mesh, false);

    // The count (the list slot `table + count * 4` in 32 bits), the slot's old head and two nodes
    // with words; the node is one of the two, the slot itself (the head is read before the
    // stores and the slot stored last: the slot ends up pointing at itself) or the count's own
    // word (the first store changes the count after it was read); the node register with a random
    // upper half on one seed in four (its low word is the address and the stored link).
    fn deferred_fixture(c: &mut Cpu, r: &mut Rng) -> u64 {
        let count = pick(r, &COUNTS);
        let slot = at(DEFERRED_TABLE, count.wrapping_shl(2));
        fill(c, r, slot, 1);
        for node in NODES {
            fill(c, r, node, 4);
        }
        put32(c, at(GAME_GP, GP_DEFERRED_COUNT), count);
        let node = pick(
            r,
            &[NODES[0], NODES[1], slot, at(GAME_GP, GP_DEFERRED_COUNT)],
        );
        junk(r, node)
    }

    #[test]
    fn deferred_delete_push_boundary() {
        run(old_push, typed_push, 0x0036_a1c0, SEEDS, 0, &|c, r| {
            let node = deferred_fixture(c, r);
            args64(c, &[node]);
        });
    }

    // The same through the grid mesh destroyer: the manager (any whole register) is not used,
    // the mesh is `a1`.
    #[test]
    fn graphics_man_destroy_grid_mesh_boundary() {
        run(
            old_destroy_mesh,
            typed_destroy_mesh,
            0x0036_a190,
            SEEDS,
            0,
            &|c, r| {
                let mesh = deferred_fixture(c, r);
                let manager = word64(r);
                args64(c, &[manager, mesh]);
            },
        );
    }

    // --- RailTube_ctor. --------------------------------------------------------------------------

    wrapped!(old_tube_ctor, ssx3_ee::s12::f_00372520__generated, true);
    wrapped!(typed_tube_ctor, a_rail_tube_ctor, true);

    // Branches: the built flag set (nothing but the three stores) or clear (the 0x106 vertices,
    // the flag set after the loop), read before the stores (`this` is the flag's own word minus 4
    // on some seeds: the count store lands on it); the colour words read after the stores (`this`
    // overlapping the colour words: the three stores land on them); `this` inside the vertex
    // table (the stores of the vertices come after the three stores, and overwrite them), at the
    // last vertex; random colour words and count; `this` and the count whole (a random upper half
    // on `this`, the whole `this` as the result).
    #[test]
    fn rail_tube_ctor_boundary() {
        run(
            old_tube_ctor,
            typed_tube_ctor,
            0x0037_2520,
            SEEDS,
            0,
            &|c, r| {
                fill(c, r, TUBE_MEM, 8);
                fill(c, r, at(GAME_GP, GP_TUBE_COLOR), 3);
                let built = pick(r, &[0, 0, 0, 1, 0x8000_0000]);
                put32(c, at(GAME_GP, GP_TUBE_BUILT), built);
                let this = pick(
                    r,
                    &[
                        TUBE_MEM,
                        TUBE_MEM,
                        at(GAME_GP, GP_TUBE_COLOR - 4),
                        at(GAME_GP, GP_TUBE_BUILT - 4),
                        at(GAME_GP, GP_TUBE_COLOR + 4),
                        at(TUBE_TABLE, 0x10),
                        at(TUBE_TABLE, 0x30 * 3 + 4),
                        at(TUBE_TABLE, 0x30 * 0x105 - 4),
                    ],
                );
                let count = word64(r);
                let this = junk(r, this);
                args64(c, &[this, count]);
            },
        );
    }
}
