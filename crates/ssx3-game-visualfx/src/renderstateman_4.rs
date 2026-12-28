//! `renderstateman_4` (visualfx), native (`docs/plans/single-loop.md`, cluster n27,
//! list `list-n27-visualfx-renderstateman-4`): the PS2 visual-effects manager destructor,
//! the world-painter key-table static initializer and its global constructor, and the
//! recursive world-painter debug box renderer.
//!
//! Guest state stays in guest RAM at its real address and layout, reached through the named
//! offsets below: the PS2 manager (v-table word at `+0x44`, seventeen owned-object pointers at
//! `+0x00..+0x40`), the world-painter key table (`gp + 0x21f0..0x2260`: the `sPair_AFB0`
//! header and fourteen `sKey_AFB0` records of eight bytes, each with an untouched pad word), the
//! world -> player -> rider chain, the graphics manager's v-table word at `+0x10d8`, and the
//! debug renderer's `0xe0`-byte frame whose five vectors are handed to recursive children.
//! Calls into code that is still register-level go through [`call_full`] by address with whole
//! 64-bit argument lanes and a whole 64-bit `v0` (same-unit calls included, so the call logs
//! match the generated bodies); virtual slots are read as `{ short delta; short; u32 fn }`.
//!
//! Floats: `WorldPainter_DebugDrawNode`'s inner split runs the old VU0 add, divide and multiply
//! lane by lane through [`Vec4`] / [`VuF32`] in the old order; every other float word moves raw
//! through `lwc1`/`swc1` (no arithmetic). The leaf's five output vectors are written in the old
//! load/store order so aliasing inputs still see the same sequence.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (apart from the
//! debug renderer's `0xe0`-byte scratch/child-vector frame), the static initializer's intermediate
//! byte stores and byte read-backs (only the final word values are observable), stale argument
//! registers for callees that ignore them, and VU0/FPU register leftovers (the debug renderer's
//! only installed caller, `cWorldPainterMan_DebugDrawCurrent`, reads no VU0 state after it
//! returns). Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::ps2f::{Vec4, VuF32};
use crate::vfx_state::{read_vfx_man, with_vfx_man};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `operator delete(void*)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `WorldPainter_StaticInit(int initialize, int priority)`.
const WORLD_PAINTER_STATIC_INIT: u32 = 0x002b_afb0;
/// `WorldPainter_DebugDrawNode(man, tree, node, quad, min, max)` itself.
const WORLD_PAINTER_DEBUG_DRAW_NODE: u32 = 0x002b_b928;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `PS2VisualEffectsMan`: the v-table word and its seventeen owned-object pointers at `+0`.
#[cfg(test)]
const VFX_MAN_VPTR: u32 = 0x44;
/// gcc 2.9x deleting-destructor slot `{ delta at +8; fn at +0xc }`, called with flag 3.
const VFX_MAN_OBJECT_DTOR_SLOT: u32 = 0x8;
const VFX_DELETING_DTOR_FLAG: u64 = 3;
/// `PS2VisualEffectsMan` v-table (`D_00487D28`) and its base `VisualEffectsMan` v-table
/// (`D_00487DA0`).
const PS2_VFX_MAN_VTABLE: u32 = 0x0048_7d28;
const VFX_MAN_VTABLE: u32 = 0x0048_7da0;

/// World-painter key table (`gp + 0x21f0..`): `kNullNameField_2` is an `sPair_AFB0` (two
/// zero words), then `kWPR_MusicTrigger_3` .. `D_004A5350` are fourteen eight-byte `sKey_AFB0`
/// records (`u8 id; int packed; int pad`) whose first word is `(i << 8) | i` and whose pad
/// word is never written.
const WP_NULL_NAME_FIELD_A: u32 = 0x21f0;
const WP_NULL_NAME_FIELD_B: u32 = 0x21f4;
/// `kWPR_MusicTrigger_3` (`sKey_AFB0(0)`), then `kWPR_Mix_3`, `kWPR_Ambience_3`,
/// `kWPR_Speech_3`, `kWPR_Camera_3`, `D_004A5310` .. `D_004A5350`.
const WP_KEY_BASE: u32 = 0x21f8;
const WP_KEY_COUNT: u32 = 14;
const WP_KEY_STRIDE: u32 = 8;
const WP_INIT_PRIORITY_DEFAULT: u64 = 0xffff;
/// The `v0` left after constructing the keys (`0xb0b`, the word of `D_004A5340`, the last
/// entry built through `v0`), and the `0xffff` left on the skipped branches.
const WP_KEY_LAST_WORD: u64 = 0x0b0b;

/// `WorldPainter_DebugDrawNode`: the world chain `App -> GameModule -> AI -> Player -> Rider`,
/// the rider's v-table word at `+0x6c0` (slot 5 `+0x28` = `GetPosition()`), and the graphics
/// manager (`gp + 0x2a90`, v-table at `+0x10d8`, slot `+0x248` = `DrawLineStrip(n, verts)`).
const GP_APP_SUB: u32 = 0x848;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_AI: u32 = 0x0c;
#[cfg(test)]
const AI_PLAYER0: u32 = 0x40;
const PLAYER_RIDER: u32 = 0x18;
const RIDER_VTABLE: u32 = 0x6c0;
const RIDER_GET_POSITION_SLOT: u32 = 0x28;
const GP_GFX: u32 = 0x2a90;
const GFX_VTABLE: u32 = 0x10d8;
const GFX_DRAW_LINE_STRIP_SLOT: u32 = 0x248;
const DRAW_LINE_STRIP_COUNT: u64 = 5;
/// `ctx` (the quadtree): the child-node pointer array.
const CTX_CHILDREN: u32 = 0x20;

/// The debug renderer's old `0xe0`-byte frame: the scratch/child vectors at `+0x00..+0x4f`
/// (the half-centre vector and the four split corners) and the old save area above them.
const DEBUG_FRAME: u32 = 0xe0;
const DEBUG_HALF: u32 = 0x00;
const DEBUG_CORNER_A: u32 = 0x10;
const DEBUG_CORNER_B: u32 = 0x20;
const DEBUG_CORNER_C: u32 = 0x30;
const DEBUG_CORNER_D: u32 = 0x40;
/// The leaf's five `0x30`-byte output vertex records begin at `out + 0x20`; each leaf writes
/// the 16-byte vector at the start of each stride-`0x30` record.
const OUT_VERTEX_0: u32 = 0x20;
const OUT_VERTEX_STRIDE: u32 = 0x30;
const OUT_VERTEX_1: u32 = OUT_VERTEX_0 + OUT_VERTEX_STRIDE;
const OUT_VERTEX_2: u32 = OUT_VERTEX_1 + OUT_VERTEX_STRIDE;
const OUT_VERTEX_3: u32 = OUT_VERTEX_2 + OUT_VERTEX_STRIDE;
const OUT_VERTEX_4: u32 = OUT_VERTEX_3 + OUT_VERTEX_STRIDE;

/// Float bit patterns used by the debug renderer (`1.0f`, `2.0f`).
const F32_ONE: u32 = 0x3f80_0000;
const F32_TWO: u32 = 0x4000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on a normal return
/// and left lowered on an unwind (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// `sq` of four 32-bit words (`write128` aligns the address down to 16 like the guest store).
fn wr_quad(c: &mut Cpu, a: u32, w0: u32, w1: u32, w2: u32, w3: u32) {
    let q = (w0 as u128) | ((w1 as u128) << 32) | ((w2 as u128) << 64) | ((w3 as u128) << 96);
    c.bus.write128(a, q);
}

// --- PS2VisualEffectsMan_dtor (0x002f0820). ---------------------------------------------------

/// `PS2VisualEffectsMan::~PS2VisualEffectsMan(int flags)` (0x2f0820): install the PS2 v-table,
/// delete each nonzero owned object at `this + 0x00..+0x40` through its own deleting destructor
/// in v-table slot `+8` (`this = obj + delta`, flag 3), install the base v-table, and when
/// `flags & 1` free `this` with `__builtin_delete`. Returns the delete answer, or the base
/// v-table word left in `v0` when `this` is kept.
pub fn ps2_visual_effects_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    with_vfx_man(c, this, |m| m.vptr = PS2_VFX_MAN_VTABLE);
    let effects = read_vfx_man(c, this, |m| m.effects);
    for obj in effects {
        if obj != 0 {
            let vt = rd32(c, obj);
            let slot = VSlot::read(c, vt as u64, VFX_MAN_OBJECT_DTOR_SLOT);
            let this_obj = sx(obj.wrapping_add(slot.delta as u32));
            call_full(
                c,
                slot.func as u32,
                [this_obj, VFX_DELETING_DTOR_FLAG, 0, 0, 0, 0, 0, 0],
            )?;
        }
    }
    with_vfx_man(c, this, |m| m.vptr = VFX_MAN_VTABLE);
    if flags_full & 1 != 0 {
        return call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0]);
    }
    Ok(VFX_MAN_VTABLE as u64)
}

// --- WorldPainter_StaticInit (0x002bafb0). ----------------------------------------------------

/// `void WorldPainter_StaticInit(int initialize, int priority)` (0x2bafb0): when `priority` is
/// the whole-register value `0xffff` and `initialize` is nonzero, clear the two header words of
/// `kNullNameField_2` and construct the fourteen `sKey_AFB0` entries of the world-painter key
/// table (word `(i << 8) | i` at `kWPR_MusicTrigger_3 + 8*i`, pad word untouched). Leaves
/// `0xffff` in `v0` on a skip, `0xb0b` after the table construction.
pub fn world_painter_static_init(c: &mut Cpu, initialize: u64, priority: u64) -> u64 {
    if priority != WP_INIT_PRIORITY_DEFAULT || initialize == 0 {
        return WP_INIT_PRIORITY_DEFAULT;
    }
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(WP_NULL_NAME_FIELD_A), 0);
    wr32(c, gp.wrapping_add(WP_NULL_NAME_FIELD_B), 0);
    for i in 0..WP_KEY_COUNT {
        let word = (i << 8) | i;
        wr32(
            c,
            gp.wrapping_add(WP_KEY_BASE.wrapping_add(WP_KEY_STRIDE * i)),
            word,
        );
    }
    WP_KEY_LAST_WORD
}

// --- WorldPainter_GlobalCtors (0x002bb0e0). ---------------------------------------------------

/// `void WorldPainter_GlobalCtors(void)` (0x2bb0e0): the static constructor of the world painter,
/// `WorldPainter_StaticInit(1, 0xffff)`. Returns the static initializer's whole `v0`.
pub fn world_painter_global_ctors(c: &mut Cpu) -> R<u64> {
    call_full(
        c,
        WORLD_PAINTER_STATIC_INIT,
        [1, WP_INIT_PRIORITY_DEFAULT, 0, 0, 0, 0, 0, 0],
    )
}

// --- WorldPainter_DebugDrawNode (0x002bb928). ------------------------------------------------

/// A leaf node: fetch the graphics manager and the rider's position through the world chain,
/// call the rider's `GetPosition()` virtual slot 5, load the 16-byte quad it returns (only word
/// 2, `z`, is used), write the five `out + 0x20 + 0x30*i` box vectors in the old reload order,
/// and submit them through the graphics manager's `DrawLineStrip(5, out)` slot 73. Returns the
/// submit call's whole `v0`.
fn debug_draw_leaf(c: &mut Cpu, out_full: u64, vec0_full: u64, vec1_full: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP_SUB));
    let gfx = rd32(c, gp.wrapping_add(GP_GFX));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let player = c.read_object::<Ai, _>(ai, |a| a.players[0]);
    let rider = rd32(c, player.wrapping_add(PLAYER_RIDER));
    let vt = rd32(c, rider.wrapping_add(RIDER_VTABLE));
    let slot = VSlot::read(c, vt as u64, RIDER_GET_POSITION_SLOT);
    let this = sx(rider
        .wrapping_add(RIDER_VTABLE)
        .wrapping_add(slot.delta as u32));
    let pos_ptr = call_full(c, slot.func as u32, [this, 0, 0, 0, 0, 0, 0, 0])?;

    let pos_ptr = pos_ptr as u32;
    let quad = c.peek_at(&[pos_ptr], |c| c.bus.read128(pos_ptr));
    let qz = (quad >> 64) as u32;
    let vec0 = vec0_full as u32;
    let vec1 = vec1_full as u32;
    let out = out_full as u32;

    let v0x = rd32(c, vec0);
    let v0y = rd32(c, vec0.wrapping_add(4));
    wr_quad(c, out.wrapping_add(OUT_VERTEX_0), v0x, v0y, qz, F32_ONE);

    let v1x = rd32(c, vec1);
    let v0y_b = rd32(c, vec0.wrapping_add(4));
    wr_quad(c, out.wrapping_add(OUT_VERTEX_1), v1x, v0y_b, qz, F32_ONE);

    let v1x_b = rd32(c, vec1);
    let v1y = rd32(c, vec1.wrapping_add(4));
    wr_quad(c, out.wrapping_add(OUT_VERTEX_2), v1x_b, v1y, qz, F32_ONE);

    let v1y_b = rd32(c, vec1.wrapping_add(4));
    let v0x_b = rd32(c, vec0);
    wr_quad(c, out.wrapping_add(OUT_VERTEX_3), v0x_b, v1y_b, qz, F32_ONE);

    let v0y_c = rd32(c, vec0.wrapping_add(4));
    let v0x_c = rd32(c, vec0);
    wr_quad(c, out.wrapping_add(OUT_VERTEX_4), v0x_c, v0y_c, qz, F32_ONE);

    let gfx_vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
    let draw_slot = VSlot::read(c, gfx_vt as u64, GFX_DRAW_LINE_STRIP_SLOT);
    let draw_this = sx(gfx.wrapping_add(draw_slot.delta as u32));
    call_full(
        c,
        draw_slot.func as u32,
        [draw_this, DRAW_LINE_STRIP_COUNT, out_full, 0, 0, 0, 0, 0],
    )
}

/// The child address `ctx->children + ((lhu(node + off) >> 1) << 3)`; the node halfword is read
/// before the children pointer (re-read after each recursive subtree returns).
fn debug_child(c: &mut Cpu, ctx: u32, node: u32, off: u32) -> u64 {
    let index = ((c.lhu(node.wrapping_add(off)) as u32) >> 1) << 3;
    let children = rd32(c, ctx.wrapping_add(CTX_CHILDREN));
    sx(children.wrapping_add(index))
}

/// An inner node: split the two parent vectors `vec0`/`vec1` into the half-centre `(v0 + v1) *
/// 0.5` and four corner vectors on the old frame, then recurse into the four children in the
/// old pointer pairings. Returns the fourth recursive call's whole `v0`.
fn debug_draw_inner(
    c: &mut Cpu,
    painter: u64,
    ctx_full: u64,
    node_full: u64,
    out_full: u64,
    vec0_full: u64,
    vec1_full: u64,
    frame: u32,
) -> R<u64> {
    let vec0 = vec0_full as u32;
    let vec1 = vec1_full as u32;
    let q0 = Vec4::from_bits(c.bus.read128(vec0));
    let q1 = Vec4::from_bits(c.bus.read128(vec1));
    let sum = Vec4 {
        x: q0.x + q1.x,
        y: q0.y + q1.y,
        z: q0.z + q1.z,
        w: q0.w + q1.w,
    };
    c.bus
        .write128(frame.wrapping_add(DEBUG_CORNER_B), sum.to_bits());
    let sum_read = c.bus.read128(frame.wrapping_add(DEBUG_CORNER_B));
    c.bus.write128(frame.wrapping_add(DEBUG_CORNER_A), sum_read);
    // `div Q, vf0.w, vf3.x` with `vf3.x = 2.0f`: the broadcast half factor.
    let half_q = VuF32::div(VuF32::ONE, VuF32(F32_TWO));
    let half = Vec4 {
        x: sum.x * half_q,
        y: sum.y * half_q,
        z: sum.z * half_q,
        w: sum.w * half_q,
    };
    c.bus
        .write128(frame.wrapping_add(DEBUG_CORNER_B), half.to_bits());
    let half_read = c.bus.read128(frame.wrapping_add(DEBUG_CORNER_B));
    let v0x = rd32(c, vec0);
    c.bus.write128(frame.wrapping_add(DEBUG_HALF), half_read);
    let v1x = rd32(c, vec1);
    let v0y = rd32(c, vec0.wrapping_add(4));
    let v1y = rd32(c, vec1.wrapping_add(4));
    let hcy = rd32(c, frame.wrapping_add(4));
    let hcx = rd32(c, frame);

    let a = frame.wrapping_add(DEBUG_CORNER_A);
    wr32(c, a, v0x);
    wr32(c, a.wrapping_add(4), hcy);
    wr32(c, a.wrapping_add(8), 0);
    wr32(c, a.wrapping_add(0xc), F32_ONE);
    let b = frame.wrapping_add(DEBUG_CORNER_B);
    wr32(c, b, v1x);
    wr32(c, b.wrapping_add(4), hcy);
    wr32(c, b.wrapping_add(8), 0);
    wr32(c, b.wrapping_add(0xc), F32_ONE);
    let c_off = frame.wrapping_add(DEBUG_CORNER_C);
    wr32(c, c_off, hcx);
    wr32(c, c_off.wrapping_add(4), v0y);
    wr32(c, c_off.wrapping_add(8), 0);
    wr32(c, c_off.wrapping_add(0xc), F32_ONE);
    let d_off = frame.wrapping_add(DEBUG_CORNER_D);
    wr32(c, d_off, hcx);
    wr32(c, d_off.wrapping_add(4), v1y);
    wr32(c, d_off.wrapping_add(8), 0);
    wr32(c, d_off.wrapping_add(0xc), F32_ONE);

    let ctx = ctx_full as u32;
    let node = node_full as u32;
    let frame_full = sx(frame);

    let child = debug_child(c, ctx, node, 0);
    let _ = call_full(
        c,
        WORLD_PAINTER_DEBUG_DRAW_NODE,
        [
            painter, ctx_full, child, out_full, vec0_full, frame_full, 0, 0,
        ],
    )?;

    let child = debug_child(c, ctx, node, 2);
    let _ = call_full(
        c,
        WORLD_PAINTER_DEBUG_DRAW_NODE,
        [
            painter,
            ctx_full,
            child,
            out_full,
            sx(frame.wrapping_add(DEBUG_CORNER_A)),
            sx(frame.wrapping_add(DEBUG_CORNER_D)),
            0,
            0,
        ],
    )?;

    let child = debug_child(c, ctx, node, 4);
    let _ = call_full(
        c,
        WORLD_PAINTER_DEBUG_DRAW_NODE,
        [
            painter,
            ctx_full,
            child,
            out_full,
            sx(frame.wrapping_add(DEBUG_CORNER_C)),
            sx(frame.wrapping_add(DEBUG_CORNER_B)),
            0,
            0,
        ],
    )?;

    let child = debug_child(c, ctx, node, 6);
    call_full(
        c,
        WORLD_PAINTER_DEBUG_DRAW_NODE,
        [
            painter, ctx_full, child, out_full, frame_full, vec1_full, 0, 0,
        ],
    )
}

/// `WorldPainter_DebugDrawNode(man, tree, node, quad, min, max)` (0x2bb928,
/// `cWorldPainterMan_render1`): recursive debug draw of a bounding-box quadtree node. A node
/// whose first halfword has bit 0 set is an inner node: split `min`/`max` on the old `0xe0`
/// frame and recurse into its four children; otherwise draw the leaf box into the five output
/// vertex records and submit it through the graphics manager. Returns the last guest call's
/// whole `v0`.
pub fn world_painter_debug_draw_node(
    c: &mut Cpu,
    painter: u64,
    ctx: u64,
    node: u64,
    out: u64,
    vec0: u64,
    vec1: u64,
) -> R<u64> {
    with_frame(c, DEBUG_FRAME, |c, frame| {
        if c.lhu(node as u32) & 1 != 0 {
            debug_draw_inner(c, painter, ctx, node, out, vec0, vec1, frame)
        } else {
            debug_draw_leaf(c, out, vec0, vec1)
        }
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_visual_effects_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_visual_effects_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_painter_static_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_painter_static_init(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_painter_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_global_ctors(c);
    done_u64(c, ra, r);
}

fn a_world_painter_debug_draw_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_debug_draw_node(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_0820,
        a_ps2_visual_effects_man_dtor,
        "PS2VisualEffectsMan_dtor",
    ),
    (
        0x002b_afb0,
        a_world_painter_static_init,
        "WorldPainter_StaticInit",
    ),
    (
        0x002b_b0e0,
        a_world_painter_global_ctors,
        "WorldPainter_GlobalCtors",
    ),
    (
        0x002b_b928,
        a_world_painter_debug_draw_node,
        "WorldPainter_DebugDrawNode",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, LiveQuads, Rng, fill, hold_live};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `renderstateman_4`).
    const GATE: u32 = DATA + 0x3f20;
    const MAGIC: u32 = 0x5e27_002a;

    /// Fixture range for this module: `DATA + 0x1740000 .. 0x1780000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;

    // PS2VisualEffectsMan_dtor fixture.
    const DTOR_THIS: u32 = FIX + 0x1000;
    const DTOR_OBJS: u32 = FIX + 0x2000;
    const DTOR_VTS: u32 = FIX + 0x3000;

    // WorldPainter_DebugDrawNode fixture.
    const CTX: u32 = FIX + 0x1000;
    const NODE: u32 = FIX + 0x1100;
    const CHILDREN: u32 = FIX + 0x1200;
    const VEC0: u32 = FIX + 0x1400;
    const VEC1: u32 = FIX + 0x1410;
    const APP: u32 = FIX + 0x2000;
    const GAME: u32 = FIX + 0x2100;
    const AI: u32 = FIX + 0x2200;
    const PLAYER: u32 = FIX + 0x2300;
    const RIDER: u32 = FIX + 0x2400;
    const RIDER_VT: u32 = FIX + 0x2500;
    const GFX: u32 = FIX + 0x2600;
    const GFX_VT: u32 = FIX + 0x2700;
    const PAINTER: u32 = FIX + 0x2800;
    const OUT: u32 = FIX + 0x8000;
    const Q_PTR: u32 = FIX + 0x1_0000;

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.bus.write64(RESULT, 0);
        r
    }

    // --- Gated fake callee. --------------------------------------------------------------------

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_builtin_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_7e50, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:path, $a:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $a(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- PS2VisualEffectsMan_dtor. -------------------------------------------------------------

    fn dtor_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x2f0820);
        arm(c);
        fill(c, &mut r, DTOR_THIS, 0x50 / 4);
        let mask = match (seed / 2) % 4 {
            0 => 0,
            1 => 0x1_ffff,
            2 => 1 << (seed % 17),
            _ => r.next_u32() & 0x1_ffff,
        };
        for i in 0..17u32 {
            let member = if (mask >> i) & 1 != 0 {
                let obj = DTOR_OBJS + 0x40 * i;
                let vt = DTOR_VTS + 0x20 * i;
                c.bus.write32(obj, vt);
                c.bus.write16(vt + 8, (r.next_u32() as i16) as u16);
                c.bus.write32(vt + 0xc, FAKE + 0x10 * i);
                obj
            } else {
                0
            };
            c.bus.write32(DTOR_THIS + 4 * i, member);
        }
        c.bus.write32(DTOR_THIS + VFX_MAN_VPTR, 0x1234_5678 ^ seed);
        // Seeds 2 and 3 of four: the manager is a live typed object (after every raw write).
        if (seed / 2) % 2 == 1 {
            c.object::<ssx3_game_base::vfx_man::VfxMan>(DTOR_THIS);
        }
        let delete = seed % 2 == 1;
        let flags =
            (((r.next_u32() as u64) << 32) | ((r.next_u32() as u64) & !1u64)) | delete as u64;
        let this_full = if seed % 3 == 0 {
            DTOR_THIS as u64
        } else {
            ((r.next_u32() as u64) << 32) | DTOR_THIS as u64
        };
        c.g[A0][0] = this_full;
        c.g[A1][0] = flags;
    }

    pair_u64!(
        old_dtor,
        new_dtor,
        ssx3_ee::s09::f_002f0820__generated,
        a_ps2_visual_effects_man_dtor
    );

    /// Branches: owned-object masks none, all, one, and random subsets; `flags & 1` off/on;
    /// whole-register `this`/`flags` high words; null vs non-null object skips; the deleting
    /// destructor's v-table delta (positive and negative i16) and per-object method target; the
    /// final `__builtin_delete` answer vs the base v-table word in `v0`. Not reached: the call
    /// unwind path (fake_det never unwinds).
    #[test]
    fn ps2_visual_effects_man_dtor_boundary() {
        fakes::boundary_mapped(
            old_dtor,
            new_dtor,
            96,
            &|c, seed| {
                c.pc = 0x002f_0820;
                dtor_setup(c, seed)
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainter_StaticInit. --------------------------------------------------------------

    fn static_init_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x002b_afb0);
        fill(c, &mut r, GAME_GP.wrapping_add(0x21e0), 0x100 / 4);
        let (initialize, priority) = match seed % 6 {
            0 => (0, 0xffff),
            1 => (1, 0xfffe),
            2 => (1, 0xffff),
            3 => (((r.next_u32() as u64) << 32) | 1, 0xffff),
            4 => (0x0000_0001_0000_0000, 0xffff),
            _ => (1, ((r.next_u32() as u64) << 32) | 0xffff),
        };
        c.g[A0][0] = initialize;
        c.g[A1][0] = priority;
    }

    pair_u64!(
        old_static_init,
        new_static_init,
        ssx3_ee::s08::f_002bafb0__generated,
        a_world_painter_static_init
    );

    /// Branches: priority other than `0xffff` (skipped), default priority with zero
    /// `initialize` (skipped), default priority with `initialize` set (writes the header and
    /// all fourteen key words), a high-word-only nonzero `initialize`, and a high-word-only
    /// `priority` that keeps the low word `0xffff` but skips the whole-register compare;
    /// returns `0xffff` or `0xb0b` in `v0`. No calls; the `RESULT` word also checks `v0`.
    #[test]
    fn world_painter_static_init_boundary() {
        fakes::boundary_mapped(
            old_static_init,
            new_static_init,
            96,
            &|c, seed| {
                c.pc = 0x002b_afb0;
                static_init_setup(c, seed)
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainter_GlobalCtors. -------------------------------------------------------------

    fn global_ctors_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x002b_b0e0);
        fill(c, &mut r, GAME_GP.wrapping_add(0x21e0), 0x100 / 4);
    }

    pair_u64!(
        old_global_ctors,
        new_global_ctors,
        ssx3_ee::s08::f_002bb0e0__generated,
        a_world_painter_global_ctors
    );

    /// One path: calls `WorldPainter_StaticInit(1, 0xffff)` by address and returns its whole
    /// `v0`; no branches, no unwind path.
    #[test]
    fn world_painter_global_ctors_boundary() {
        fakes::boundary_mapped(
            old_global_ctors,
            new_global_ctors,
            64,
            &|c, seed| {
                c.pc = 0x002b_b0e0;
                global_ctors_setup(c, seed)
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainter_DebugDrawNode. -----------------------------------------------------------

    fn full_ptr(r: &mut Rng, p: u32) -> u64 {
        if r.next_u32() % 3 == 0 {
            ((r.next_u32() as u64) << 32) | p as u64
        } else {
            p as u64
        }
    }

    fn debug_map(c: &mut Cpu, rec: &[u64; 7]) -> Map {
        if rec[0] as u32 == FAKE {
            Map::AsWith(*rec, Q_PTR as u64)
        } else {
            fakes::kernel_map(c, rec)
        }
    }

    fn debug_draw_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x002b_b928);
        let inner = seed % 2 == 1;
        fill(c, &mut r, CTX, 0x40 / 4);
        fill(c, &mut r, CHILDREN, 0x80 / 4);
        fill(c, &mut r, OUT, 0x100 / 4);

        if inner {
            c.bus.write16(NODE, (((r.next_u32() % 8) << 1) | 1) as u16);
            for k in 1..4u32 {
                let idx = r.next_u32() % 8;
                let bit = r.next_u32() & 1;
                c.bus.write16(NODE + 2 * k, ((idx << 1) | bit) as u16);
            }
        } else {
            c.bus.write16(NODE, ((r.next_u32() % 8) << 1) as u16);
        }
        for k in 0..8u32 {
            c.bus
                .write16(CHILDREN + 8 * k, ((r.next_u32() % 8) << 1) as u16);
        }
        c.bus.write32(CTX + CTX_CHILDREN, CHILDREN);

        for k in 0..4u32 {
            let (a, b) = if seed % 7 == 0 {
                (r.edge_f32(), r.edge_f32())
            } else {
                (r.f32(8.0), r.f32(8.0))
            };
            c.bus.write32(VEC0 + 4 * k, a);
            c.bus.write32(VEC1 + 4 * k, b);
        }
        fill(c, &mut r, Q_PTR, 4);
        // The children of an inner node run at register level here and read the position raw.
        if !inner {
            hold_live::<LiveQuads>(c, Q_PTR);
        }

        c.bus.write32(GAME_GP.wrapping_sub(GP_APP_SUB), APP);
        c.bus.write32(APP + APP_GAME, GAME);
        c.bus.write32(GAME + GAME_AI, AI);
        c.bus.write32(AI + AI_PLAYER0, PLAYER);
        c.bus.write32(PLAYER + PLAYER_RIDER, RIDER);
        c.bus.write32(RIDER + RIDER_VTABLE, RIDER_VT);
        let r_delta = if seed % 4 == 0 {
            (-(RIDER_VTABLE as i32)) as u16
        } else {
            r.next_u32() as u16
        };
        c.bus.write16(RIDER_VT + RIDER_GET_POSITION_SLOT, r_delta);
        c.bus.write32(RIDER_VT + RIDER_GET_POSITION_SLOT + 4, FAKE);
        c.bus.write32(GAME_GP + GP_GFX, GFX);
        c.bus.write32(GFX + GFX_VTABLE, GFX_VT);
        let g_delta = if seed % 4 == 1 {
            (-0x10i32) as u16
        } else {
            r.next_u32() as u16
        };
        c.bus.write16(GFX_VT + GFX_DRAW_LINE_STRIP_SLOT, g_delta);
        c.bus
            .write32(GFX_VT + GFX_DRAW_LINE_STRIP_SLOT + 4, FAKE + 0x10);

        c.g[A0][0] = full_ptr(&mut r, PAINTER);
        c.g[A1][0] = full_ptr(&mut r, CTX);
        c.g[A2][0] = full_ptr(&mut r, NODE);
        c.g[A3][0] = full_ptr(&mut r, OUT);
        c.g[T0][0] = full_ptr(&mut r, VEC0);
        c.g[T1][0] = full_ptr(&mut r, VEC1);
    }

    pair_u64!(
        old_debug_draw,
        new_debug_draw,
        ssx3_ee::s08::f_002bb928__generated,
        a_world_painter_debug_draw_node
    );

    /// Branches: top-level leaf node (two virtual calls and five box vectors at
    /// `out+0x20+0x30*i`), and top-level inner node (VU0 add/div/mul half-centre split on the
    /// `0xe0` frame and four recursive leaf children with re-read child nodes/children pointer);
    /// edge-case vector floats on some seeds, high-word pointer lanes, random signed v-table
    /// deltas, and a fake position quad with a varied `z` word. Not reached: the recursive
    /// call unwind path (fake_det never unwinds) and trees deeper than one inner level.
    #[test]
    fn world_painter_debug_draw_node_boundary() {
        fakes::boundary_mapped(
            old_debug_draw,
            new_debug_draw,
            96,
            &|c, seed| {
                c.pc = 0x002b_b928;
                debug_draw_setup(c, seed)
            },
            debug_map,
            &[],
        );
    }
}
