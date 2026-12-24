//! `flexbridgenode` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flexbridgenode-1`): the bridge midpoint/update/save helpers and the rail
//! update/updateSpaceNode/save helpers.
//!
//! `FlexBridge_Render` (0x00347b80) and `FlexBridge_BuildMesh` (0x003466a0) are typed here too.
//! Both lend a `with_frame` buffer (sized as the old frame) to virtual render-context slots
//! whose targets are not known statically: `Render` lends the 0x40-byte `sPair` that slot 43
//! (`vt+0x158`/`0x15c`) writes through its hidden `a0` pointer to the cull slot 93
//! (`vt+0x2e8`/`0x2ec`) in `a3`; `BuildMesh` lends the `pos[4]`/`uvs[4]`/`cols[4]` arrays that
//! `world->GetMeshQuad` (slot 97, `world+0x308`/`0x30c`) fills at `frame+0`/`0x30`/`0x50`, reads
//! them back as Rust values to interpolate the grid, and passes `pos` on to the grid mesh's
//! vertex-fill slot 6. The old-box snapshot at `frame+0x90` is typed-filled and lent to the
//! single `SpatialHash_Update` call. The per-segment loops and the busy-work of the old body
//! (pipeline-delay loops, event delivery on the back edges) are not reproduced.
//!
//! The installed bodies keep guest layouts where other register-level code reads them, compute
//! vector arithmetic with [`VuF32`] in the original VU0 operation order, and call code that is
//! still register-level by address through whole 64-bit lanes (`call_full`). `FlexRail_Save`
//! and `FlexBridge_Save` reload the stream v-table after each callee that can replace it;
//! `FlexRail_Update` reloads the node v-table between its two virtual calls.
//! `FlexRail_UpdateSpaceNode`'s old-box snapshot is a typed-filled 0x20-byte stack buffer lent to
//! the single `SpatialHash_Insert` call (accepted bridge).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (except the
//! accepted snapshot), VU0/FPR register leftovers, event delivery in the midpoint loop (the
//! 60 Hz fixtures never make an event due), and stale argument registers for callees that ignore
//! them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `FlexBridge_SpringsStep(self + 0x50)` (0x353fc0).
const FLEX_BRIDGE_SPRINGS_STEP: u32 = 0x0035_3fc0;
/// `FlexBridge_UpdateVerts(self)` (0x3475d8).
const FLEX_BRIDGE_UPDATE_VERTS: u32 = 0x0034_75d8;
/// `WorldObj_Save(self, stream)` (0x34fe90).
const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
/// `FlexBridge_SpringsSave(self + 0x50, stream)` (0x3545d8).
const FLEX_BRIDGE_SPRINGS_SAVE: u32 = 0x0035_45d8;
/// `FlexRail_UpdateSpaceNode(self)` (0x348058, same unit; called by address).
const FLEX_RAIL_UPDATE_SPACE_NODE: u32 = 0x0034_8058;
/// `World_GetNash()` (0x2d1be0).
const WORLD_GET_NASH: u32 = 0x002d_1be0;
/// `SpatialHash_Update(key, type, id, box, old)` (0x3291e0).
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;
/// `operator new(size, name, flags, 0)` (0x317e30) and `operator delete(ptr)` (0x317e98).
const OPERATOR_NEW: u32 = 0x0031_7e30;
const OPERATOR_DELETE: u32 = 0x0031_7e98;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cFlexBridgeNode`: the spring-node count at +0x50, the segment array at +0x74, the grid points
/// at +0x7c, the segment start/end vectors at +0x30/+0x20. A segment is 0x50 bytes and its `pos`
/// is the leading 16-byte vector.
const NODE_COUNT: u32 = 0x50;
const NODE_SEGS: u32 = 0x74;
const NODE_PTS: u32 = 0x7c;
const NODE_END: u32 = 0x20;
const NODE_START: u32 = 0x30;
const SEG_SIZE: u32 = 0x50;
const VEC_SIZE: u32 = 0x10;
const VEC_HALF: u32 = 0x3f00_0000;

/// Serialiser v-table slot 1: signed 16-bit `this` delta at +8, method at +0xc.
const STREAM_SLOT1: u32 = 8;

/// `cFlexRailNode`: node v-table at +0xc, box at +0x30 (min) and +0x40 (max), id at +0x54.
const RAIL_VTABLE: u32 = 0x0c;
const RAIL_BOX_MIN: u32 = 0x30;
const RAIL_BOX_MAX: u32 = 0x40;
const RAIL_ID: u32 = 0x54;
/// Virtual slots 47 (`vt+0x178`), 48 (`vt+0x180`) and 50 (`vt+0x190`).
const RAIL_SLOT_UPDATE1: u32 = 0x178;
const RAIL_SLOT_UPDATE2: u32 = 0x180;
const RAIL_SLOT_SPACE: u32 = 0x190;
const BOX_OLD_MAX: u32 = 0x10;

/// `gp + 0x16c8`: the world's resource-state table pointer; `gp + 0x2a90`: the graphics manager.
const GP_WORLD_STATE: u32 = 0x16c8;
const GP_GFX_MANAGER: u32 = 0x2a90;
/// Graphics manager: the render-context object's v-table at `+0x10d8`, the draw-state stack top
/// at `+0xe84` (records of `STATE_RECORD` bytes; the 5-bit mode field is bits 2..6 of the word
/// at `+4` of a record).
const GFX_WORLD: u32 = 0x10d8;
const GFX_STATE_TOP: u32 = 0xe84;
const STATE_RECORD: u32 = 0x14;
const STATE_MODE_WORD: u32 = 0x04;
const STATE_MODE_MASK: u32 = 0x7c;
const STATE_MODE_BRIDGE: u32 = 5 << 2;
/// Render-context v-table slots (`{ i16 delta; i16; fn }`): 43 builds the view matrix through a
/// hidden out pointer, 93 culls a box against it, 96 draws a model, 97 is `GetMeshQuad` and
/// 76 (`+0x260`) creates a grid mesh.
const WORLD_VIEW: u32 = 0x158;
const WORLD_CULL: u32 = 0x2e8;
const WORLD_DRAW_MODEL: u32 = 0x300;
const WORLD_GET_QUAD: u32 = 0x308;
const WORLD_GRID_MESH: u32 = 0x260;
/// Resource states: a model's page byte (`+0x7d`, 0xff = always loaded) indexes the 8-byte page
/// records at `table + (page << 3) + 0x24` (state 6 = ready); its slot (`+0x7e`) indexes the
/// 0x18-byte records at `table + slot * 0x18 + 0x3f0` (state 3 = ready). `+0x94` is its mesh.
const MODEL_PAGE: u32 = 0x7d;
const MODEL_SLOT: u32 = 0x7e;
const MODEL_MESH: u32 = 0x94;
const PAGE_ALWAYS_LOADED: u32 = 0xff;
const PAGE_STATE: u32 = 0x24;
const PAGE_READY: u32 = 6;
const SLOT_STRIDE: i32 = 0x18;
const SLOT_STATE: u32 = 0x3f0;
const SLOT_READY: u32 = 3;
/// `cFlexBridgeNode`: the node v-table at `+0xc` (slot 24 at `+0xc0`/`0xc4` yields the draw
/// matrix), the instance record at `+0x18`, the grid mesh/handler object at `+0x78` (its v-table
/// at `+4`, slot 7 at `+0x38`/`0x3c` draws, slot 6 at `+0x30`/`0x34` fills vertices), the point,
/// normal and index buffers at `+0x7c`/`+0x80`/`+0x84` and the bound box at `+0x90`/`+0xa0`.
const NODE_VT: u32 = 0x0c;
const NODE_DEF: u32 = 0x18;
const NODE_MESH: u32 = 0x78;
const NODE_NRM: u32 = 0x80;
const NODE_IDX: u32 = 0x84;
const NODE_BOX: u32 = 0x90;
const NODE_BOX_MAX: u32 = 0xa0;
const NODE_SLOT_MATRIX: u32 = 0xc0;
const HANDLER_VT: u32 = 0x04;
const HANDLER_DRAW: u32 = 0x38;
const MESH_FILL: u32 = 0x30;
/// Instance record: bound box corners at `+0x60` (min) and `+0x6c` (max).
const DEF_MIN: u32 = 0x60;
const DEF_MAX: u32 = 0x6c;
/// Allocation names (`0x490000 - k`) of the grid buffers.
const NAME_BASE: u32 = 0x0049_0000;
const NAME_PTS0: u32 = NAME_BASE - 0x1888;
const NAME_PTS1: u32 = NAME_BASE - 0x1878;
const NAME_IDX: u32 = NAME_BASE - 0x1868;
const NAME_UV: u32 = NAME_BASE - 0x1858;
const NAME_COL: u32 = NAME_BASE - 0x1848;
const ALLOC_PERSISTENT: u64 = 0x2000_0000;
const ALLOC_TEMP: u64 = 0x100;
/// The box is grown by this much on every side.
const BOX_MARGIN_BITS: u32 = 0x42c8_0000;
const ONE_BITS: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> Vec4 {
    Vec4::from_bits(c.bus.read128(a))
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: Vec4) {
    c.bus.write128(a, v.to_bits());
}

/// The VU0 `vsub.xyzw` operation in the old lane order.
fn vsub(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
        w: a.w - b.w,
    }
}

/// The VU0 `vadd.xyzw` operation in the old lane order.
fn vadd(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
        w: a.w + b.w,
    }
}

/// The VU0 `vmulx.xyzw` operation: every lane times the broadcast scalar.
fn vscale(v: Vec4, s: VuF32) -> Vec4 {
    Vec4 {
        x: v.x * s,
        y: v.y * s,
        z: v.z * s,
        w: v.w * s,
    }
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

// --- FlexBridge_Render (0x347b80). -------------------------------------------------------------

/// `void FlexBridge_Render(FlexBridge* self)` (0x347b80): draw the bridge's model unless its
/// resources are not streamed in or the view cull rejects its box (`self + 0x90`/`+0xa0`). The
/// cull slot gets the view matrix the view slot wrote into a 0x40-byte buffer (a `with_frame`
/// buffer sized as the old 0xb0-byte frame, lent to the two calls); a culled node returns when
/// the cull answers exactly 1. Otherwise a draw-state record (mode 5) is pushed on the
/// graphics manager's stack, the node's own handler (`self + 0x78`) draws the model with the
/// node's matrix (node slot 24), or the render context's draw-model slot does when it has none,
/// and the record is popped.
pub fn flex_bridge_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let states = rd32(c, gp.wrapping_add(GP_WORLD_STATE));
    let model = rd32(c, this.wrapping_add(NODE_DEF));
    let table = rd32(c, states);
    let page = c.lbu(model.wrapping_add(MODEL_PAGE)) as u32;
    let loaded = if page == PAGE_ALWAYS_LOADED {
        true
    } else if rd32(c, table.wrapping_add(page << 3).wrapping_add(PAGE_STATE)) != PAGE_READY {
        false
    } else {
        let slot = c.lh(model.wrapping_add(MODEL_SLOT)) as i32;
        let at = table
            .wrapping_add(slot.wrapping_mul(SLOT_STRIDE) as u32)
            .wrapping_add(SLOT_STATE);
        rd32(c, at) == SLOT_READY
    };
    let gfx = rd32(c, gp.wrapping_add(GP_GFX_MANAGER));
    if !loaded {
        return Ok(());
    }

    let world = rd32(c, gfx.wrapping_add(GFX_WORLD));
    let cull_delta = c.lh(world.wrapping_add(WORLD_CULL)) as u32;
    let view_delta = c.lh(world.wrapping_add(WORLD_VIEW)) as u32;
    let view_fn = rd32(c, world.wrapping_add(WORLD_VIEW + 4));
    let culled = with_frame(c, 0xb0, |c, view| {
        call_full(
            c,
            view_fn,
            [sx(view), sx(gfx.wrapping_add(view_delta)), 0, 0, 0, 0, 0, 0],
        )?;
        let cull_fn = rd32(c, world.wrapping_add(WORLD_CULL + 4));
        call_full(
            c,
            cull_fn,
            [
                sx(gfx.wrapping_add(cull_delta)),
                sx(this.wrapping_add(NODE_BOX)),
                sx(this.wrapping_add(NODE_BOX_MAX)),
                sx(view),
                0,
                0,
                0,
                0,
            ],
        )?;
        Ok(c.g[V0][0] == 1)
    })?;
    if culled {
        return Ok(());
    }

    let node_vt = rd32(c, this.wrapping_add(NODE_VT));
    let matrix_delta = c.lh(node_vt.wrapping_add(NODE_SLOT_MATRIX)) as u32;
    let matrix_fn = rd32(c, node_vt.wrapping_add(NODE_SLOT_MATRIX + 4));
    let matrix = call_full(
        c,
        matrix_fn,
        [sx(this.wrapping_add(matrix_delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;

    // Push a copy of the top draw-state record with the bridge mode.
    let top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
    for i in 0..STATE_RECORD {
        let b = c.lbu(top.wrapping_add(i));
        c.sb(top.wrapping_add(STATE_RECORD + i), b);
    }
    let top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
    c.sw(
        gfx.wrapping_add(GFX_STATE_TOP),
        top.wrapping_add(STATE_RECORD) as u64,
    );
    let mode_at = top.wrapping_add(STATE_MODE_WORD + STATE_RECORD);
    let word = rd32(c, mode_at);
    c.sw(
        mode_at,
        ((word & !STATE_MODE_MASK) | STATE_MODE_BRIDGE) as u64,
    );

    let handler = rd32(c, this.wrapping_add(NODE_MESH));
    if handler != 0 {
        let handler_vt = rd32(c, handler.wrapping_add(HANDLER_VT));
        let model = rd32(c, this.wrapping_add(NODE_DEF));
        let delta = c.lh(handler_vt.wrapping_add(HANDLER_DRAW)) as u32;
        let draw_fn = rd32(c, handler_vt.wrapping_add(HANDLER_DRAW + 4));
        let mesh = rd32(c, model.wrapping_add(MODEL_MESH));
        call_full(
            c,
            draw_fn,
            [
                sx(handler.wrapping_add(delta)),
                matrix,
                sx(mesh),
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    } else {
        let world = rd32(c, gfx.wrapping_add(GFX_WORLD));
        let model = rd32(c, this.wrapping_add(NODE_DEF));
        let delta = c.lh(world.wrapping_add(WORLD_DRAW_MODEL)) as u32;
        let draw_fn = rd32(c, world.wrapping_add(WORLD_DRAW_MODEL + 4));
        call_full(
            c,
            draw_fn,
            [sx(gfx.wrapping_add(delta)), sx(model), 0, 0, 0, 0, 0, 0],
        )?;
    }
    let top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
    c.sw(
        gfx.wrapping_add(GFX_STATE_TOP),
        top.wrapping_sub(STATE_RECORD) as u64,
    );
    Ok(())
}

// --- FlexBridge_BuildMesh (0x3466a0). ----------------------------------------------------------

/// `operator new(size, name, flags, 0)`: the allocation's address.
fn alloc(c: &mut Cpu, size: u32, name: u32, flags: u64) -> R<u32> {
    call_full(c, OPERATOR_NEW, [sx(size), sx(name), flags, 0, 0, 0, 0, 0])?;
    Ok(c.g[V0][0] as u32)
}

/// `a + ((b - a) * t) * inv`, the FPU interpolation of the old grid loop.
fn lerp(a: FpuF32, b: FpuF32, t: FpuF32, inv: FpuF32) -> FpuF32 {
    a + ((b - a) * t) * inv
}

fn fpu(c: &mut Cpu, at: u32) -> FpuF32 {
    FpuF32(c.bus.read32(at))
}

fn vec_of(x: FpuF32, y: FpuF32, z: FpuF32, w: u32) -> Vec4 {
    Vec4 {
        x: VuF32(x.0),
        y: VuF32(y.0),
        z: VuF32(z.0),
        w: VuF32(w),
    }
}

/// `void FlexBridge_BuildMesh(FlexBridge* self)` (0x3466a0): build the grid mesh of a bridge of
/// `n = self->count` spring nodes: `2n` vertices in two rows and `2(n - 1)` triangles. The grid
/// mesh (world slot 76) and the point, normal and index buffers are allocated; the two end
/// quads of the instance (`GetMeshQuad`, world slot 97, filling `pos[4]`, `uvs[4]` and `cols[4]`
/// in a lent 0x1b0-byte frame at `+0`/`+0x30`/`+0x50`) are interpolated with `t = i / (n - 1)`
/// into the points, uvs and colours of both rows; the mesh fills its vertices (mesh slot 6, with
/// `pos` in `a1`); the temporary uv and colour buffers are freed; the box is the instance's box
/// grown by 100 on every side, and the spatial hash is updated with the box and the unexpanded
/// copy (typed-filled at `frame+0x90`); the indices are two triangles per quad.
pub fn flex_bridge_build_mesh(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let gfx = rd32(c, gp.wrapping_add(GP_GFX_MANAGER));
    let n = rd32(c, this.wrapping_add(NODE_COUNT));
    let ntris = n.wrapping_sub(1).wrapping_shl(1);
    let nverts = n.wrapping_shl(1);
    with_frame(c, 0x1b0, |c, frame| {
        let world = rd32(c, gfx.wrapping_add(GFX_WORLD));
        let grid_delta = c.lh(world.wrapping_add(WORLD_GRID_MESH)) as u32;
        let grid_fn = rd32(c, world.wrapping_add(WORLD_GRID_MESH + 4));
        let mesh = call_full(
            c,
            grid_fn,
            [
                sx(gfx.wrapping_add(grid_delta)),
                sx(n),
                2,
                ALLOC_PERSISTENT,
                0,
                0,
                0,
                0,
            ],
        )?;
        c.sw(this.wrapping_add(NODE_MESH), mesh);
        let pts0 = alloc(c, n.wrapping_shl(5), NAME_PTS0, ALLOC_PERSISTENT)?;
        c.sw(this.wrapping_add(NODE_PTS), pts0 as u64);
        let pts1 = alloc(c, nverts.wrapping_shl(4), NAME_PTS1, ALLOC_PERSISTENT)?;
        c.sw(this.wrapping_add(NODE_NRM), pts1 as u64);
        let idx = alloc(c, ntris.wrapping_mul(3), NAME_IDX, ALLOC_PERSISTENT)?;
        c.sw(this.wrapping_add(NODE_IDX), idx as u64);
        let uv = alloc(c, nverts.wrapping_shl(3), NAME_UV, ALLOC_TEMP)?;
        let col = alloc(c, nverts.wrapping_shl(4), NAME_COL, ALLOC_TEMP)?;

        // The end quads: `pos[4]` (3 floats each) at frame+0, `uvs[4]` (2 floats) at +0x30,
        // `cols[4]` (a, r, g, b) at +0x50, filled by the render context.
        let (pos, uvs, cols) = (frame, frame.wrapping_add(0x30), frame.wrapping_add(0x50));
        let world = rd32(c, gfx.wrapping_add(GFX_WORLD));
        let def = rd32(c, this.wrapping_add(NODE_DEF));
        let quad_delta = c.lh(world.wrapping_add(WORLD_GET_QUAD)) as u32;
        let quad_fn = rd32(c, world.wrapping_add(WORLD_GET_QUAD + 4));
        call_full(
            c,
            quad_fn,
            [
                sx(gfx.wrapping_add(quad_delta)),
                sx(def),
                0,
                sx(pos),
                sx(uvs),
                sx(cols),
                0,
                0,
            ],
        )?;

        if (n as i32) > 0 {
            let inv = FpuF32::ONE.div(FpuF32::from_i32((n as i32).wrapping_sub(1)));
            let mut i: u32 = 0;
            loop {
                let t = FpuF32::from_i32(i as i32);
                let at = i.wrapping_shl(4);
                let row2 = n.wrapping_shl(4).wrapping_add(at);
                // Points: row 0 between pos[0] and pos[1], row 1 between pos[2] and pos[3].
                for (dst, a, b) in [(at, 0u32, 0xcu32), (row2, 0x18, 0x24)] {
                    let mut lane = [FpuF32::ZERO; 3];
                    for (k, l) in lane.iter_mut().enumerate() {
                        let k = 4 * k as u32;
                        let from = fpu(c, pos.wrapping_add(a + k));
                        let to = fpu(c, pos.wrapping_add(b + k));
                        *l = lerp(from, to, t, inv);
                    }
                    let v = vec_of(lane[0], lane[1], lane[2], ONE_BITS);
                    c.bus.write128(pts0.wrapping_add(dst), v.to_bits());
                }
                // Texture coordinates: row 0 between uvs[0] and uvs[1], row 1 between uvs[2]
                // and uvs[3].
                for (dst, a, b) in [
                    (i.wrapping_shl(3), 0u32, 8u32),
                    (
                        n.wrapping_shl(3).wrapping_add(i.wrapping_shl(3)),
                        0x10,
                        0x18,
                    ),
                ] {
                    for k in 0..2u32 {
                        let from = fpu(c, uvs.wrapping_add(a + 4 * k));
                        let to = fpu(c, uvs.wrapping_add(b + 4 * k));
                        let v = lerp(from, to, t, inv);
                        c.sw(uv.wrapping_add(dst).wrapping_add(4 * k), v.0 as u64);
                    }
                }
                // Colours: alpha 1.0, then r, g, b; row 0 between cols[0] and cols[1], row 1
                // between cols[2] and cols[3].
                for (dst, a, b) in [(at, 0u32, 0x10u32), (row2, 0x20, 0x30)] {
                    let to = col.wrapping_add(dst);
                    c.sw(to, ONE_BITS as u64);
                    for k in 1..4u32 {
                        let from = fpu(c, cols.wrapping_add(a + 4 * k));
                        let end = fpu(c, cols.wrapping_add(b + 4 * k));
                        let v = lerp(from, end, t, inv);
                        c.sw(to.wrapping_add(4 * k), v.0 as u64);
                    }
                }
                i = i.wrapping_add(1);
                if !((i as i32) < (n as i32)) {
                    break;
                }
            }
        }

        // The mesh fills its vertices from `pos`, `col` and `uv`; the temporaries go.
        let mesh = rd32(c, this.wrapping_add(NODE_MESH));
        let mesh_vt = rd32(c, mesh.wrapping_add(HANDLER_VT));
        let fill_delta = c.lh(mesh_vt.wrapping_add(MESH_FILL)) as u32;
        let fill_fn = rd32(c, mesh_vt.wrapping_add(MESH_FILL + 4));
        call_full(
            c,
            fill_fn,
            [
                sx(mesh.wrapping_add(fill_delta)),
                sx(pos),
                sx(col),
                sx(uv),
                0,
                0,
                0,
                0,
            ],
        )?;
        if uv != 0 {
            call_full(c, OPERATOR_DELETE, [sx(uv), 0, 0, 0, 0, 0, 0, 0])?;
        }
        if col != 0 {
            call_full(c, OPERATOR_DELETE, [sx(col), 0, 0, 0, 0, 0, 0, 0])?;
        }

        // The box: the instance's box (w = 1) grown by 100; the spatial hash gets the new box
        // and the unexpanded copy at `frame+0x90`.
        let def = rd32(c, this.wrapping_add(NODE_DEF));
        let lane = |c: &mut Cpu, at: u32, k: u32| VuF32(c.bus.read32(at.wrapping_add(4 * k)));
        let min = Vec4 {
            x: lane(c, def.wrapping_add(DEF_MIN), 0),
            y: lane(c, def.wrapping_add(DEF_MIN), 1),
            z: lane(c, def.wrapping_add(DEF_MIN), 2),
            w: VuF32(ONE_BITS),
        };
        let max = Vec4 {
            x: lane(c, def.wrapping_add(DEF_MAX), 0),
            y: lane(c, def.wrapping_add(DEF_MAX), 1),
            z: lane(c, def.wrapping_add(DEF_MAX), 2),
            w: VuF32(ONE_BITS),
        };
        let old_box = frame.wrapping_add(0x90);
        wrq(c, old_box, min);
        wrq(c, old_box.wrapping_add(VEC_SIZE), max);
        let margin = Vec4 {
            x: VuF32(BOX_MARGIN_BITS),
            y: VuF32(BOX_MARGIN_BITS),
            z: VuF32(BOX_MARGIN_BITS),
            w: VuF32::ZERO,
        };
        wrq(c, this.wrapping_add(NODE_BOX), vsub(min, margin));
        wrq(c, this.wrapping_add(NODE_BOX_MAX), vadd(max, margin));
        let def = rd32(c, this.wrapping_add(NODE_DEF));
        let nash = call_full(c, WORLD_GET_NASH, [0; 8])?;
        call_full(
            c,
            SPATIAL_HASH_UPDATE,
            [
                nash,
                0,
                sx(def),
                sx(this.wrapping_add(NODE_BOX)),
                sx(old_box),
                0,
                0,
                0,
            ],
        )?;

        // Indices: per quad of the strip, (v, v + n, v + 1) and (v + n, v + n + 1, v + 1).
        if (ntris.wrapping_sub(1) as i32) > 0 {
            let limit = ntris.wrapping_sub(1) as i32;
            let idx = rd32(c, this.wrapping_add(NODE_IDX));
            let (mut at, mut v, mut seen) = (idx, 0u32, 0i32);
            loop {
                let base = v.wrapping_add(n);
                for (k, b) in [
                    v,
                    base,
                    v.wrapping_add(1),
                    base,
                    base.wrapping_add(1),
                    v.wrapping_add(1),
                ]
                .into_iter()
                .enumerate()
                {
                    c.sb(at.wrapping_add(k as u32), b as u64);
                }
                seen = seen.wrapping_add(2);
                v = v.wrapping_add(1);
                at = at.wrapping_add(6);
                if !(seen < limit) {
                    break;
                }
            }
        }
        Ok(())
    })
}

// --- FlexBridge_InitSegmentMidpoints (0x346d38). -----------------------------------------------

/// `void FlexBridge_InitSegmentMidpoints(FlexBridge* self)` (0x346d38): place the midpoint of
/// every bridge segment (`pts[i]` to `pts[count + i]`) into `segs[i].pos`, then recompute the
/// bridge's start/end offsets from the first segment. The old body leaves the end vector's low
/// 64 bits in `v0` through its final `lq`.
pub fn flex_bridge_init_segment_midpoints(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let count = c.lw(this.wrapping_add(NODE_COUNT));
    let count_i = count as i64;
    let count32 = count as u32;
    let mut seg = c.lw(this.wrapping_add(NODE_SEGS)) as u32;
    let mut t0 = count32.wrapping_shl(4);
    if count_i > 0 {
        let mut i: i32 = 0;
        loop {
            // The old loop reloads the points pointer before the inputs and again before the
            // base vector, and reads the segment count again after storing `segs[i].pos`.
            let pts1 = c.lw(this.wrapping_add(NODE_PTS)) as u32;
            let a0 = (i as u32).wrapping_shl(4);
            let i_next = i.wrapping_add(1);
            let other = rdq(c, t0.wrapping_add(pts1));
            let base_addr = a0.wrapping_add(pts1);
            let cur = rdq(c, base_addr);
            let delta = vsub(other, cur);
            let scaled = vscale(delta, VuF32(VEC_HALF));
            t0 = t0.wrapping_add(VEC_SIZE);
            let pts2 = c.lw(this.wrapping_add(NODE_PTS)) as u32;
            let base = rdq(c, a0.wrapping_add(pts2));
            let mid = vadd(base, scaled);
            wrq(c, seg, mid);
            let count_now = c.lw(this.wrapping_add(NODE_COUNT)) as i64;
            seg = seg.wrapping_add(SEG_SIZE);
            if !((i_next as i64) < count_now) {
                break;
            }
            i = i_next;
        }
    }
    let pts1 = c.lw(this.wrapping_add(NODE_PTS)) as u32;
    let end_off = count32.wrapping_shl(4);
    let segs = c.lw(this.wrapping_add(NODE_SEGS)) as u32;
    let cur = rdq(c, pts1);
    let seg0_before = rdq(c, segs);
    let start = vsub(cur, seg0_before);
    // The old body loads the points pointer before storing `start` (which could alias a field).
    let pts2 = c.lw(this.wrapping_add(NODE_PTS)) as u32;
    wrq(c, this.wrapping_add(NODE_START), start);
    let end_pts = rdq(c, end_off.wrapping_add(pts2));
    let seg0_after = rdq(c, segs);
    let end = vsub(end_pts, seg0_after);
    wrq(c, this.wrapping_add(NODE_END), end);
    end.to_bits() as u64
}

// --- FlexBridge_Update (0x3475a8). -------------------------------------------------------------

/// `void FlexBridge_Update(FlexBridge* self)` (0x3475a8): one physics step of the bridge springs
/// (`self + 0x50`), then rebuild the rendered vertices (`self`).
pub fn flex_bridge_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let springs = sx((this_full as u32).wrapping_add(NODE_COUNT));
    call_full(c, FLEX_BRIDGE_SPRINGS_STEP, [springs, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        FLEX_BRIDGE_UPDATE_VERTS,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- FlexBridge_Save (0x347d38). ---------------------------------------------------------------

/// `void FlexBridge_Save(FlexBridge* self, Stream* stream)` (0x347d38): save the world object,
/// the bridge springs (`self + 0x50`) and the 0x30-byte block at `self + 0x20` through the
/// stream's virtual slot 1. The stream v-table is reloaded after the callees, which can replace
/// it.
pub fn flex_bridge_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    call_full(
        c,
        WORLD_OBJ_SAVE,
        [this_full, stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    let this_springs = sx((this_full as u32).wrapping_add(NODE_COUNT));
    call_full(
        c,
        FLEX_BRIDGE_SPRINGS_SAVE,
        [this_springs, stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let slot = VSlot::read(c, vt as u64, STREAM_SLOT1);
    let a0 = slot.this(stream_full);
    let a1 = sx((this_full as u32).wrapping_add(NODE_END));
    call_full(c, slot.func as u32, [a0, a1, 0x30, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- FlexRail_Update (0x348008). ---------------------------------------------------------------

/// `void FlexRail_Update(FlexRail* self)` (0x348008): run the two per-node virtual updates
/// (`vt[47]`, then a fresh v-table lookup for `vt[48]`), then re-place the space node.
pub fn flex_rail_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let vt = rd32(c, this.wrapping_add(RAIL_VTABLE));
    let first = VSlot::read(c, vt as u64, RAIL_SLOT_UPDATE1);
    call_full(
        c,
        first.func as u32,
        [first.this(this_full), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let vt = rd32(c, this.wrapping_add(RAIL_VTABLE));
    let second = VSlot::read(c, vt as u64, RAIL_SLOT_UPDATE2);
    call_full(
        c,
        second.func as u32,
        [second.this(this_full), 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        FLEX_RAIL_UPDATE_SPACE_NODE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- FlexRail_UpdateSpaceNode (0x348058). ------------------------------------------------------

/// `void FlexRail_UpdateSpaceNode(FlexRail* self)` (0x348058): snapshot the rail box into a
/// scratch frame, call the node's slot-50 box update, then insert the updated box into the
/// spatial hash with the old box (`SpatialHash_Update(world, 2, id, box, &old)`).
pub fn flex_rail_update_space_node(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    with_frame(c, 0x50, |c, frame| {
        // The old body reads the max half of the box first, then the min half.
        let max = rdq(c, this.wrapping_add(RAIL_BOX_MAX));
        let min = rdq(c, this.wrapping_add(RAIL_BOX_MIN));
        wrq(c, frame, min);
        wrq(c, frame.wrapping_add(BOX_OLD_MAX), max);
        let vt = rd32(c, this.wrapping_add(RAIL_VTABLE));
        let slot = VSlot::read(c, vt as u64, RAIL_SLOT_SPACE);
        call_full(
            c,
            slot.func as u32,
            [slot.this(this_full), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let nash = call_full(c, WORLD_GET_NASH, [0; 8])?;
        let id = c.lw(this.wrapping_add(RAIL_ID));
        let bbox = sx(this.wrapping_add(RAIL_BOX_MIN));
        call_full(
            c,
            SPATIAL_HASH_UPDATE,
            [nash, 2, id, bbox, sx(frame), 0, 0, 0],
        )?;
        Ok(())
    })
}

// --- FlexRail_Save (0x348b40). ----------------------------------------------------------------

/// `void FlexRail_Save(FlexRail* self, Stream* stream)` (0x348b40): save the world object, then
/// the 0x30-byte block at `self + 0x20` through the stream's virtual slot 1 (the v-table is read
/// after `WorldObj_Save`).
pub fn flex_rail_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    call_full(
        c,
        WORLD_OBJ_SAVE,
        [this_full, stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let slot = VSlot::read(c, vt as u64, STREAM_SLOT1);
    let a0 = slot.this(stream_full);
    let a1 = sx((this_full as u32).wrapping_add(NODE_END));
    call_full(c, slot.func as u32, [a0, a1, 0x30, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_flex_bridge_init_segment_midpoints(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = flex_bridge_init_segment_midpoints(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_flex_bridge_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_bridge_build_mesh(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_build_mesh(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_bridge_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_bridge_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flex_rail_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_rail_update_space_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_update_space_node(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_rail_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_6d38,
        a_flex_bridge_init_segment_midpoints,
        "FlexBridge_InitSegmentMidpoints",
    ),
    (
        0x0034_66a0,
        a_flex_bridge_build_mesh,
        "FlexBridge_BuildMesh",
    ),
    (0x0034_75a8, a_flex_bridge_update, "FlexBridge_Update"),
    (0x0034_7b80, a_flex_bridge_render, "FlexBridge_Render"),
    (0x0034_7d38, a_flex_bridge_save, "FlexBridge_Save"),
    (0x0034_8008, a_flex_rail_update, "FlexRail_Update"),
    (
        0x0034_8058,
        a_flex_rail_update_space_node,
        "FlexRail_UpdateSpaceNode",
    ),
    (0x0034_8b40, a_flex_rail_save, "FlexRail_Save"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, Rng, DATA, GAME_GP, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row
    /// `flexbridgenode`).
    const GATE: u32 = DATA + 0x2be0;
    const MAGIC: u32 = 0x5e22_000f;

    // Fixture range: DATA + 0x70000 .. 0x73000; synthetic virtual targets at DATA + 0x35000.
    const CFG: u32 = DATA + 0x70000;
    const JOURNAL: u32 = DATA + 0x70200;
    const RESULT: u32 = DATA + 0x70300;
    const SELF: u32 = DATA + 0x71000;
    const STREAM: u32 = DATA + 0x71100;
    const VT1: u32 = DATA + 0x71200;
    const VT2: u32 = DATA + 0x71400;
    const PTS: u32 = DATA + 0x72040;
    const SEGS: u32 = DATA + 0x72400;
    const TARGET1: u32 = DATA + 0x35000;
    const TARGET2: u32 = DATA + 0x35040;

    // CFG words.
    const CFG_WORLD_RET: u32 = 0x00;
    const CFG_WORLD_UNWIND: u32 = 0x08;
    const CFG_WORLD_MUT_ADDR: u32 = 0x0c;
    const CFG_WORLD_MUT_VAL: u32 = 0x10;
    const CFG_SPRINGS_RET: u32 = 0x18;
    const CFG_SPRINGS_UNWIND: u32 = 0x20;
    const CFG_SPRINGS_MUT_ADDR: u32 = 0x24;
    const CFG_SPRINGS_MUT_VAL: u32 = 0x28;
    const CFG_STEP_RET: u32 = 0x30;
    const CFG_STEP_UNWIND: u32 = 0x38;
    const CFG_VERTS_RET: u32 = 0x40;
    const CFG_VERTS_UNWIND: u32 = 0x48;
    const CFG_RAIL_UPDATE_RET: u32 = 0x50;
    const CFG_RAIL_UPDATE_UNWIND: u32 = 0x58;
    const CFG_NASH_RET: u32 = 0x60;
    const CFG_NASH_UNWIND: u32 = 0x68;
    const CFG_HASH_RET: u32 = 0x70;
    const CFG_HASH_UNWIND: u32 = 0x78;
    const CFG_MISS_MUT_ADDR: u32 = 0x80;
    const CFG_MISS_MUT_VAL: u32 = 0x84;
    const CFG_MISS_UNWIND_TARGET: u32 = 0x88;

    const UNWOUND: u32 = 0xdead_0000;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x100 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x80 / 4 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn clobber(c: &mut Cpu) {
        for reg in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[reg][0] = 0;
        }
    }

    fn mutate(c: &mut Cpu, addr_off: u32, val_off: u32) {
        let addr = c.bus.read32(CFG + addr_off);
        if addr != 0 {
            let val = c.bus.read32(CFG + val_off);
            c.bus.write32(addr, val);
        }
    }

    fn finish(c: &mut Cpu, ret: u64, unwind: bool) {
        clobber(c);
        c.g[V0][0] = ret;
        c.pc = if unwind { UNWOUND } else { c.g[RA][0] as u32 };
    }

    fn fake_flex_bridge_springs_step(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flex_bridge_springs_step),
                ssx3_ee::s11::f_00353fc0__generated,
            );
        }
        let ret = c.bus.read64(CFG + CFG_STEP_RET);
        let unwind = c.bus.read32(CFG + CFG_STEP_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_flex_bridge_update_verts(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flex_bridge_update_verts),
                ssx3_ee::s11::f_003475d8__generated,
            );
        }
        let ret = c.bus.read64(CFG + CFG_VERTS_RET);
        let unwind = c.bus.read32(CFG + CFG_VERTS_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_world_obj_save(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_obj_save),
                ssx3_ee::s11::f_0034fe90__generated,
            );
        }
        mutate(c, CFG_WORLD_MUT_ADDR, CFG_WORLD_MUT_VAL);
        let ret = c.bus.read64(CFG + CFG_WORLD_RET);
        let unwind = c.bus.read32(CFG + CFG_WORLD_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_flex_bridge_springs_save(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flex_bridge_springs_save),
                ssx3_ee::s11::f_003545d8__generated,
            );
        }
        mutate(c, CFG_SPRINGS_MUT_ADDR, CFG_SPRINGS_MUT_VAL);
        let ret = c.bus.read64(CFG + CFG_SPRINGS_RET);
        let unwind = c.bus.read32(CFG + CFG_SPRINGS_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_flex_rail_update_space_node(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flex_rail_update_space_node),
                ssx3_ee::s11::f_00348058__generated,
            );
        }
        let ret = c.bus.read64(CFG + CFG_RAIL_UPDATE_RET);
        let unwind = c.bus.read32(CFG + CFG_RAIL_UPDATE_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_NEW, ra);
    }

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_delete),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_DELETE, ra);
    }

    fn fake_world_get_nash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_get_nash),
                ssx3_ee::s09::f_002d1be0__generated,
            );
        }
        let ret = c.bus.read64(CFG + CFG_NASH_RET);
        let unwind = c.bus.read32(CFG + CFG_NASH_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_spatial_hash_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spatial_hash_update),
                ssx3_ee::s10::f_003291e0__generated,
            );
        }
        let bbox = c.g[A3][0] as u32;
        let old = c.g[T0][0] as u32;
        for i in 0..8u32 {
            let b = c.bus.read32(bbox.wrapping_add(4 * i));
            put32(c, JOURNAL + 4 * i, b);
            let o = c.bus.read32(old.wrapping_add(4 * i));
            put32(c, JOURNAL + 0x20 + 4 * i, o);
        }
        let ret = c.bus.read64(CFG + CFG_HASH_RET);
        let unwind = c.bus.read32(CFG + CFG_HASH_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    /// The miss hook for the synthetic virtual targets: optional idempotent mutation, the
    /// normal deterministic fake call record, and an optional unwind on one target.
    fn miss_action(c: &mut Cpu, target: u32) {
        mutate(c, CFG_MISS_MUT_ADDR, CFG_MISS_MUT_VAL);
        fakes::fake_call(c, target);
        let unw_target = c.bus.read32(CFG + CFG_MISS_UNWIND_TARGET);
        if unw_target != 0 && unw_target == target {
            c.pc = UNWOUND;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353FC0),
                fake_flex_bridge_springs_step,
                prev_cell(fake_flex_bridge_springs_step),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003475D8),
                fake_flex_bridge_update_verts,
                prev_cell(fake_flex_bridge_update_verts),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FE90),
                fake_world_obj_save,
                prev_cell(fake_world_obj_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003545D8),
                fake_flex_bridge_springs_save,
                prev_cell(fake_flex_bridge_springs_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00348058),
                fake_flex_rail_update_space_node,
                prev_cell(fake_flex_rail_update_space_node),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BE0),
                fake_world_get_nash,
                prev_cell(fake_world_get_nash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003291E0),
                fake_spatial_hash_update,
                prev_cell(fake_spatial_hash_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
        });
        c.bus.write32(GATE, MAGIC);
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

    // --- FlexBridge_InitSegmentMidpoints. -----------------------------------------------------
    // Branches: count <= 0 (-2, -1, 0: loop skipped, start/end still computed from pts[0],
    // pts[count] and segs[0].pos), count > 0 (1, 2, 3, 6: one to six segment midpoints, loop
    // back edge taken and not taken). VU0 sub/scale/add in the original operation order with
    // edge-case and random float lanes; start/end recomputation with a fresh segs pointer and
    // the count captured before the loop; whole 64-bit return (the leftover v0 = end.xy).
    // Not reached: the old cycle-driven event back edge (the fixture never makes an event due).

    pair_u64!(
        old_bridge_init_segment_midpoints,
        new_bridge_init_segment_midpoints,
        ssx3_ee::s11::f_00346d38__generated,
        a_flex_bridge_init_segment_midpoints
    );

    #[test]
    fn flex_bridge_init_segment_midpoints_boundary() {
        fakes::boundary_mapped(
            old_bridge_init_segment_midpoints,
            new_bridge_init_segment_midpoints,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_6d38);
                fill(c, &mut r, SELF, 0x80 / 4);
                for i in 0..0x160 / 4 {
                    let v = if seed % 2 == 0 {
                        r.edge_f32()
                    } else {
                        r.next_u32()
                    };
                    put32(c, PTS.wrapping_sub(0x40) + 4 * i, v);
                }
                for i in 0..0x300 / 4 {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.next_u32()
                    };
                    put32(c, SEGS + 4 * i, v);
                }
                let count: i32 = match seed % 8 {
                    0 => -2,
                    1 => -1,
                    2 => 0,
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    6 => 6,
                    _ => (seed % 7) as i32,
                };
                put32(c, SELF + NODE_COUNT, count as u32);
                put32(c, SELF + NODE_SEGS, SEGS);
                put32(c, SELF + NODE_PTS, PTS);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FlexBridge_Update. -------------------------------------------------------------------
    // Branches: straight-line two calls (`FlexBridge_SpringsStep(self + 0x50)`, then
    // `FlexBridge_UpdateVerts(self)`), incoming high bits in `self`, both calls returning (the
    // second callee's v0 survives) and either call unwinding (early return, no second call).

    pair_void!(
        old_bridge_update,
        new_bridge_update,
        ssx3_ee::s11::f_003475a8__generated,
        a_flex_bridge_update
    );

    #[test]
    fn flex_bridge_update_boundary() {
        fakes::boundary(old_bridge_update, new_bridge_update, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_75a8);
            put64(c, CFG + CFG_STEP_RET, full64(&mut r));
            put64(c, CFG + CFG_VERTS_RET, full64(&mut r));
            put32(c, CFG + CFG_STEP_UNWIND, (seed % 13 == 0) as u32);
            put32(
                c,
                CFG + CFG_VERTS_UNWIND,
                (seed % 11 == 0 && seed % 13 != 0) as u32,
            );
            fill(c, &mut r, SELF, 0x90 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- FlexBridge_Save. ---------------------------------------------------------------------
    // Branches: straight-line three calls; `WorldObj_Save(self, stream)` and
    // `FlexBridge_SpringsSave(self + 0x50, stream)`, both can replace the stream v-table before
    // the third call reloads it; slot-1 signed delta 0/positive/negative/0x7ffc/0x8000/random;
    // virtual target TARGET1 or TARGET2 (v-table switch after the first or second callee); high
    // garbage in `self`/`stream`; and unwinds after call 1, call 2 and the virtual call.

    pair_void!(
        old_bridge_save,
        new_bridge_save,
        ssx3_ee::s11::f_00347d38__generated,
        a_flex_bridge_save
    );

    #[test]
    fn flex_bridge_save_boundary() {
        fakes::boundary(old_bridge_save, new_bridge_save, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_7d38);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, STREAM, 0x20 / 4);
            fill(c, &mut r, VT1, 0x20 / 4);
            fill(c, &mut r, VT2, 0x20 / 4);
            put32(c, STREAM, VT1);
            let d1 = delta_for(seed, &mut r);
            let d2 = delta_for(seed / 3, &mut r);
            c.bus.write16(VT1 + STREAM_SLOT1, d1 as u16);
            put32(c, VT1 + STREAM_SLOT1 + 4, TARGET1);
            c.bus.write16(VT2 + STREAM_SLOT1, d2 as u16);
            put32(c, VT2 + STREAM_SLOT1 + 4, TARGET2);
            put64(c, CFG + CFG_WORLD_RET, full64(&mut r));
            put64(c, CFG + CFG_SPRINGS_RET, full64(&mut r));
            put32(c, CFG + CFG_WORLD_UNWIND, (seed % 13 == 0) as u32);
            put32(
                c,
                CFG + CFG_SPRINGS_UNWIND,
                (seed % 11 == 0 && seed % 13 != 0) as u32,
            );
            if seed % 5 == 1 || seed % 5 == 3 {
                put32(c, CFG + CFG_WORLD_MUT_ADDR, STREAM);
                put32(c, CFG + CFG_WORLD_MUT_VAL, VT2);
            }
            if seed % 5 == 2 || seed % 5 == 4 {
                put32(c, CFG + CFG_SPRINGS_MUT_ADDR, STREAM);
                put32(c, CFG + CFG_SPRINGS_MUT_VAL, VT2);
            }
            if seed % 17 == 0 {
                let target = if seed % 5 == 0 { TARGET1 } else { TARGET2 };
                put32(c, CFG + CFG_MISS_UNWIND_TARGET, target);
                c.hooks.miss = miss_action;
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- FlexRail_Update. ---------------------------------------------------------------------
    // Branches: both virtual calls (`vt+0x178`, fresh `vt+0x180` lookup), signed deltas
    // 0/positive/negative/0x7ffc/0x8000/random; the first virtual call can replace the node
    // v-table so the second call uses VT2's slot 48 target TARGET2 (and delta) instead of
    // VT1's TARGET1; then `FlexRail_UpdateSpaceNode(self)`; unwinds after each of the three calls.

    pair_void!(
        old_rail_update,
        new_rail_update,
        ssx3_ee::s11::f_00348008__generated,
        a_flex_rail_update
    );

    #[test]
    fn flex_rail_update_boundary() {
        fakes::boundary(old_rail_update, new_rail_update, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_8008);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, VT1, 0x200 / 4);
            fill(c, &mut r, VT2, 0x200 / 4);
            put32(c, SELF + RAIL_VTABLE, VT1);
            let d1 = delta_for(seed, &mut r);
            let d2 = delta_for(seed / 3, &mut r);
            let d3 = delta_for(seed / 5, &mut r);
            let d4 = delta_for(seed / 7, &mut r);
            c.bus.write16(VT1 + RAIL_SLOT_UPDATE1, d1 as u16);
            put32(c, VT1 + RAIL_SLOT_UPDATE1 + 4, fakes::FAKE);
            c.bus.write16(VT1 + RAIL_SLOT_UPDATE2, d3 as u16);
            put32(c, VT1 + RAIL_SLOT_UPDATE2 + 4, TARGET1);
            c.bus.write16(VT2 + RAIL_SLOT_UPDATE1, d2 as u16);
            put32(c, VT2 + RAIL_SLOT_UPDATE1 + 4, fakes::FAKE);
            c.bus.write16(VT2 + RAIL_SLOT_UPDATE2, d4 as u16);
            put32(c, VT2 + RAIL_SLOT_UPDATE2 + 4, TARGET2);
            put64(c, CFG + CFG_RAIL_UPDATE_RET, full64(&mut r));
            let mutate = seed % 3 == 0;
            if mutate {
                put32(c, CFG + CFG_MISS_MUT_ADDR, SELF + RAIL_VTABLE);
                put32(c, CFG + CFG_MISS_MUT_VAL, VT2);
            }
            let second_target = if mutate { TARGET2 } else { TARGET1 };
            if seed % 13 == 0 {
                put32(c, CFG + CFG_MISS_UNWIND_TARGET, fakes::FAKE);
            } else if seed % 11 == 0 {
                put32(c, CFG + CFG_MISS_UNWIND_TARGET, second_target);
            } else if seed % 7 == 0 {
                put32(c, CFG + CFG_RAIL_UPDATE_UNWIND, 1);
            }
            c.hooks.miss = miss_action;
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- FlexRail_UpdateSpaceNode. ------------------------------------------------------------
    // Branches: old box snapshot copied before the slot-50 update; slot-50 signed delta
    // 0/positive/negative/0x7ffc/0x8000/random; the virtual call can mutate `self+0x34` (the
    // spatial-hash fake journals both the updated box and the untouched stack snapshot);
    // `World_GetNash()` whole 64-bit result forwarded; `SpatialHash_Update` with type 2,
    // sign-extended id, box pointer and old pointer; unwinds after each of the three calls.

    pair_void!(
        old_rail_update_space_node,
        new_rail_update_space_node,
        ssx3_ee::s11::f_00348058__generated,
        a_flex_rail_update_space_node
    );

    #[test]
    fn flex_rail_update_space_node_boundary() {
        fakes::boundary(
            old_rail_update_space_node,
            new_rail_update_space_node,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_8058);
                fill(c, &mut r, SELF, 0x80 / 4);
                fill(c, &mut r, VT1, 0x200 / 4);
                put32(c, SELF + RAIL_VTABLE, VT1);
                put32(c, SELF + RAIL_ID, r.next_u32());
                let d = delta_for(seed, &mut r);
                c.bus.write16(VT1 + RAIL_SLOT_SPACE, d as u16);
                put32(c, VT1 + RAIL_SLOT_SPACE + 4, fakes::FAKE);
                put64(c, CFG + CFG_NASH_RET, full64(&mut r));
                put64(c, CFG + CFG_HASH_RET, full64(&mut r));
                put32(c, CFG + CFG_NASH_UNWIND, (seed % 13 == 0) as u32);
                put32(
                    c,
                    CFG + CFG_HASH_UNWIND,
                    (seed % 11 == 0 && seed % 13 != 0) as u32,
                );
                if seed % 17 == 0 {
                    put32(c, CFG + CFG_MISS_UNWIND_TARGET, fakes::FAKE);
                }
                if seed % 3 == 0 {
                    put32(c, CFG + CFG_MISS_MUT_ADDR, SELF + RAIL_BOX_MIN + 4);
                    put32(c, CFG + CFG_MISS_MUT_VAL, 0xdead_beef);
                }
                c.hooks.miss = miss_action;
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- FlexRail_Save. -----------------------------------------------------------------------
    // Branches: `WorldObj_Save(self, stream)` can replace the stream v-table before the slot-1
    // virtual call reads it; slot-1 signed delta 0/positive/negative/0x7ffc/0x8000/random;
    // target TARGET1 (no switch) or TARGET2 (switched); high garbage in `self`/`stream`; and
    // unwinds after `WorldObj_Save` and after the virtual call.

    pair_void!(
        old_rail_save,
        new_rail_save,
        ssx3_ee::s11::f_00348b40__generated,
        a_flex_rail_save
    );

    #[test]
    fn flex_rail_save_boundary() {
        fakes::boundary(old_rail_save, new_rail_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_8b40);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, STREAM, 0x20 / 4);
            fill(c, &mut r, VT1, 0x20 / 4);
            fill(c, &mut r, VT2, 0x20 / 4);
            put32(c, STREAM, VT1);
            let d1 = delta_for(seed, &mut r);
            let d2 = delta_for(seed / 3, &mut r);
            c.bus.write16(VT1 + STREAM_SLOT1, d1 as u16);
            put32(c, VT1 + STREAM_SLOT1 + 4, TARGET1);
            c.bus.write16(VT2 + STREAM_SLOT1, d2 as u16);
            put32(c, VT2 + STREAM_SLOT1 + 4, TARGET2);
            put64(c, CFG + CFG_WORLD_RET, full64(&mut r));
            put32(c, CFG + CFG_WORLD_UNWIND, (seed % 13 == 0) as u32);
            if seed % 3 != 0 {
                put32(c, CFG + CFG_WORLD_MUT_ADDR, STREAM);
                put32(c, CFG + CFG_WORLD_MUT_VAL, VT2);
            }
            if seed % 17 == 0 {
                let target = if seed % 3 != 0 { TARGET2 } else { TARGET1 };
                put32(c, CFG + CFG_MISS_UNWIND_TARGET, target);
                c.hooks.miss = miss_action;
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Render / BuildMesh fixtures. ---------------------------------------------------------

    // Fixture range: DATA + 0x73000 .. 0x78000.
    const BM_PTS0: u32 = DATA + 0x73000;
    const BM_PTS1: u32 = DATA + 0x73200;
    const BM_IDX: u32 = DATA + 0x73400;
    const BM_UV: u32 = DATA + 0x73600;
    const BM_COL: u32 = DATA + 0x73800;
    const GFX: u32 = DATA + 0x74000;
    const WVT: u32 = DATA + 0x75200;
    const MESH: u32 = DATA + 0x75600;
    const MVT: u32 = DATA + 0x75700;
    const DEF: u32 = DATA + 0x75800;
    const RING: u32 = DATA + 0x75900;
    const MODEL: u32 = DATA + 0x75a00;
    const STATES: u32 = DATA + 0x75b00;
    const WC: u32 = DATA + 0x76000;
    const HANDLER: u32 = DATA + 0x77000;
    const HVT: u32 = DATA + 0x77100;
    const NVT: u32 = DATA + 0x77200;

    const T_VIEW: u32 = fakes::FAKE + 0x100;
    const T_CULL: u32 = fakes::FAKE + 0x110;
    const T_MATRIX: u32 = fakes::FAKE + 0x120;
    const T_HDRAW: u32 = fakes::FAKE + 0x130;
    const T_MDRAW: u32 = fakes::FAKE + 0x140;
    const T_GRID: u32 = fakes::FAKE + 0x150;
    const T_QUAD: u32 = fakes::FAKE + 0x160;
    const T_FILL: u32 = fakes::FAKE + 0x170;

    /// Fixture words (in `CFG`) the maps read.
    const CFG_CULL_ANSWER: u32 = 0x90;
    const CFG_MATRIX_ANSWER: u32 = 0x98;
    const CFG_UV_NULL: u32 = 0xa0;
    const CFG_COL_NULL: u32 = 0xa4;

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        c.bus.write16(vt.wrapping_add(off), delta as u16);
        put32(c, vt.wrapping_add(off + 4), target);
    }

    /// The old and typed runs see the same forced answers: the cull's whole 64-bit result and the
    /// node matrix's whole 64-bit result.
    fn render_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            T_CULL => Map::AsWith(*r, c.bus.read64(CFG + CFG_CULL_ANSWER)),
            T_MATRIX => Map::AsWith(*r, c.bus.read64(CFG + CFG_MATRIX_ANSWER)),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// The old body leaves stale `f12`/`f13` in the loops' float registers; the callees after
    /// the loops ignore them, so they are normalised away. The grid mesh and the allocations
    /// answer fixture buffers (the null answers of the temporary uv/colour buffers by name).
    fn mesh_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let mut n = *r;
        n[5] = 0;
        n[6] = 0;
        match r[0] as u32 {
            T_GRID => Map::AsWith(n, MESH as u64),
            OPERATOR_NEW => {
                let at = match r[2] as u32 {
                    NAME_PTS0 => BM_PTS0,
                    NAME_PTS1 => BM_PTS1,
                    NAME_IDX => BM_IDX,
                    NAME_UV if c.bus.read32(CFG + CFG_UV_NULL) != 0 => 0,
                    NAME_UV => BM_UV,
                    NAME_COL if c.bus.read32(CFG + CFG_COL_NULL) != 0 => 0,
                    NAME_COL => BM_COL,
                    _ => 0x0080_0000,
                };
                Map::AsWith(n, at as u64)
            }
            _ => Map::As(n),
        }
    }

    fn unwind_target(c: &mut Cpu, seed: u32, targets: &[u32]) {
        for (i, t) in targets.iter().enumerate() {
            let period = [11, 13, 17, 19][i % 4];
            if seed % period == 0 {
                put32(c, CFG + CFG_MISS_UNWIND_TARGET, *t);
                break;
            }
        }
        c.hooks.miss = miss_action;
    }

    // --- FlexBridge_Render. -------------------------------------------------------------------
    // Branches: the model is always loaded (page byte 0xff), its page is not ready (state != 6),
    // its slot is not ready (state != 3), both ready; the cull answers exactly 1 (return) or
    // anything else (including a value whose low word is 1 but whose high word is not); the
    // node has its own handler (slot 7 draw with the matrix, the mesh and a3 = 0) or none
    // (render-context slot 96 with the model); the draw-state record is copied (byte-wise, with
    // the mode field replaced) and popped; whole 64-bit matrix passed on; signed deltas of every
    // slot; unwinds after the view, cull, matrix and draw calls. The cull's `a3` is the view
    // buffer (a stack pointer the oracle treats as equal on both sides).

    fn render_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0034_7b80);
        fill(c, &mut r, SELF, 0x100 / 4);
        fill(c, &mut r, MODEL, 0xa0 / 4);
        fill(c, &mut r, WC, 0x1000 / 4);
        fill(c, &mut r, GFX, 0x1100 / 4);
        fill(c, &mut r, WVT, 0x400 / 4);
        fill(c, &mut r, NVT, 0x100 / 4);
        fill(c, &mut r, RING, 0x100 / 4);
        fill(c, &mut r, HVT, 0x100 / 4);
        put32(c, GAME_GP + GP_WORLD_STATE, STATES);
        put32(c, STATES, WC);
        put32(c, GAME_GP + GP_GFX_MANAGER, GFX);
        put32(c, SELF + NODE_DEF, MODEL);
        put32(c, SELF + NODE_VT, NVT);
        let mode = seed % 5;
        let page: u8 = if mode == 0 { 0xff } else { 3 };
        let slot: i16 = if seed % 13 == 0 {
            -2
        } else {
            (seed % 12) as i16
        };
        c.bus.write8(MODEL + MODEL_PAGE, page);
        c.bus.write16(MODEL + MODEL_SLOT, slot as u16);
        let page_state = if mode == 1 { 5 } else { 6 };
        let slot_state = if mode == 2 { 7 } else { 3 };
        put32(c, WC + ((page as u32) << 3) + PAGE_STATE, page_state);
        put32(
            c,
            WC.wrapping_add((slot as i32 * SLOT_STRIDE) as u32) + SLOT_STATE,
            slot_state,
        );
        put32(c, GFX + GFX_WORLD, WVT);
        put32(c, GFX + GFX_STATE_TOP, RING + 0x40);
        set_slot(c, WVT, WORLD_VIEW, delta_for(seed, &mut r), T_VIEW);
        set_slot(c, WVT, WORLD_CULL, delta_for(seed / 7, &mut r), T_CULL);
        set_slot(
            c,
            WVT,
            WORLD_DRAW_MODEL,
            delta_for(seed / 5, &mut r),
            T_MDRAW,
        );
        set_slot(
            c,
            NVT,
            NODE_SLOT_MATRIX,
            delta_for(seed / 3, &mut r),
            T_MATRIX,
        );
        let handler = (seed / 3) % 2 == 0;
        put32(c, SELF + NODE_MESH, if handler { HANDLER } else { 0 });
        put32(c, HANDLER + HANDLER_VT, HVT);
        set_slot(c, HVT, HANDLER_DRAW, delta_for(seed / 11, &mut r), T_HDRAW);
        let cull = match (seed / 5) % 4 {
            0 => 1,
            1 => 0,
            2 => 0x0000_0001_0000_0001,
            _ => 2,
        };
        put64(c, CFG + CFG_CULL_ANSWER, cull);
        put64(c, CFG + CFG_MATRIX_ANSWER, full64(&mut r));
        unwind_target(
            c,
            seed,
            &[
                T_VIEW,
                T_CULL,
                T_MATRIX,
                if handler { T_HDRAW } else { T_MDRAW },
            ],
        );
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair_void!(
        old_bridge_render,
        new_bridge_render,
        ssx3_ee::s11::f_00347b80__generated,
        a_flex_bridge_render
    );

    #[test]
    fn flex_bridge_render_boundary() {
        fakes::boundary_mapped(
            old_bridge_render,
            new_bridge_render,
            160,
            &render_setup,
            render_map,
            &[],
        );
    }

    // --- FlexBridge_BuildMesh. ----------------------------------------------------------------
    // Branches: node counts -1, 0 (the quad loop, the index loop and the interpolation are
    // skipped), 1 (one point, `1 / 0` interpolation factor, no index quad), 2, 3, 6 and 7
    // (several segments, loop back edge taken and not taken); random and edge-case floats in
    // the lent `pos`/`uvs`/`cols` arrays (the render-context fake writes nothing, so the arrays
    // are the fixture's stack words, read by both sides at the same addresses); the temporary
    // uv and colour buffers null (no free) or not; the fill slot, `GetMeshQuad` and grid
    // creation with signed deltas; unwinds after the quad, fill, `GetNash` and the hash update.
    // Not reached: unwinds inside the allocations and the frees (the fakes of this module cannot
    // unwind there).

    fn mesh_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0034_66a0);
        fill(c, &mut r, SELF, 0x100 / 4);
        fill(c, &mut r, GFX, 0x1100 / 4);
        fill(c, &mut r, WVT, 0x400 / 4);
        fill(c, &mut r, MVT, 0x100 / 4);
        fill(c, &mut r, DEF, 0x80 / 4);
        put32(c, GAME_GP + GP_GFX_MANAGER, GFX);
        put32(c, GFX + GFX_WORLD, WVT);
        set_slot(c, WVT, WORLD_GRID_MESH, delta_for(seed, &mut r), T_GRID);
        set_slot(c, WVT, WORLD_GET_QUAD, delta_for(seed / 3, &mut r), T_QUAD);
        put32(c, MESH + HANDLER_VT, MVT);
        set_slot(c, MVT, MESH_FILL, delta_for(seed / 5, &mut r), T_FILL);
        put32(c, SELF + NODE_DEF, DEF);
        let n: i32 = [-1, 0, 1, 2, 3, 6, 7][(seed % 7) as usize];
        put32(c, SELF + NODE_COUNT, n as u32);
        for k in 0..3u32 {
            put32(c, DEF + DEF_MIN + 4 * k, r.f32(500.0));
            put32(c, DEF + DEF_MAX + 4 * k, r.f32(500.0));
        }
        let frame = SP - 0x1b0;
        for k in 0..(0x90 / 4) {
            let v = if seed % 3 == 0 {
                r.edge_f32()
            } else {
                r.f32(3.0)
            };
            put32(c, frame + 4 * k, v);
        }
        put32(c, CFG + CFG_UV_NULL, (seed % 4 == 1) as u32);
        put32(c, CFG + CFG_COL_NULL, (seed % 5 == 2) as u32);
        put64(c, CFG + CFG_NASH_RET, full64(&mut r));
        put32(c, CFG + CFG_NASH_UNWIND, (seed % 19 == 0) as u32);
        put32(
            c,
            CFG + CFG_HASH_UNWIND,
            (seed % 23 == 0 && seed % 19 != 0) as u32,
        );
        unwind_target(c, seed, &[T_QUAD, T_FILL, T_GRID]);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair_void!(
        old_bridge_build_mesh,
        new_bridge_build_mesh,
        ssx3_ee::s11::f_003466a0__generated,
        a_flex_bridge_build_mesh
    );

    #[test]
    fn flex_bridge_build_mesh_boundary() {
        fakes::boundary_mapped(
            old_bridge_build_mesh,
            new_bridge_build_mesh,
            210,
            &mesh_setup,
            mesh_map,
            &[],
        );
    }
}
