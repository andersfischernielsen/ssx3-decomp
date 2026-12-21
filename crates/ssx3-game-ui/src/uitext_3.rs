//! `uitext_3` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uitext-3`): `Render2D_DrawTiledSprite`.
//!
//! `cTextureElement::renderTiled` (0x003a23b8): the sprite's texture/UV words, the destination
//! `Rect`, the `Colour` and the draw state's texture word stay in guest RAM at their real
//! addresses and layouts through the named offsets below. The two quad drawers are still
//! register-level and are called by address with whole 64-bit argument lanes, so the call logs
//! match the generated body's. The `0x200`-byte scratch frame keeps the old layout for the vertex
//! template (`+0x20..+0xdf`), the rect (`+0xe0`) and the UVs (`+0xf0`) handed to the drawers.
//!
//! Floats: tile sizes (`div.s`), row/column clipping (`sub.s`, `mul.s`, `add.s`), the loop
//! comparisons and the four vertex colour conversions (`mul.s`, `cvt.w.s`) all use [`FpuF32`] in
//! the old operation order, because the values reach the stack buffers passed to the drawers and
//! the branch comparisons.
//!
//! Not reproduced on purpose: cycle charges, event delivery on the loop back edges, the old stack
//! frame and saved registers, stale argument registers for the drawers, and the dead four-pass
//! vertex-template loop (no guest-visible effect beyond `a0 = frame + 0xe0`). Kernel services:
//! none. No function is held out.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `Render2D_DrawQuadUV(gfx, verts, rect, uv)`.
const DRAW_QUAD_UV: u32 = 0x0038_e5e8;
/// `Render2D_DrawQuadUVRot90(gfx, verts, rect, uv)`.
const DRAW_QUAD_UV_ROT90: u32 = 0x0038_e738;

// --- Guest data and offsets. -------------------------------------------------------------------

/// GP-relative pointers: the render manager (`gp - 0x854`) and the graphics state (`gp - 0x844`).
const GP_MANAGER: u32 = 0x854;
const GP_GFX: u32 = 0x844;
const MANAGER_DRAWSTATE: u32 = 0xe84;
const DRAWSTATE_TEX: u32 = 0x10;

/// `Sprite` fields.
const SPRITE_TEX: u32 = 0x00;
const SPRITE_V0: u32 = 0x0c;
const SPRITE_U0: u32 = 0x10;
const SPRITE_U1: u32 = 0x14;
const SPRITE_V1: u32 = 0x18;

/// `Rect` fields.
const RECT_X: u32 = 0x00;
const RECT_Y: u32 = 0x04;
const RECT_W: u32 = 0x08;
const RECT_H: u32 = 0x0c;

/// `Colour` fields (vertex colour offsets follow the old body's order).
const COLOUR_A: u32 = 0x00;
const COLOUR_R: u32 = 0x04;
const COLOUR_G: u32 = 0x08;
const COLOUR_B: u32 = 0x0c;

/// Scratch frame layout (same base and offsets as the old `0x200`-byte frame).
const FRAME_SIZE: u32 = 0x200;
const VERTEX_BASE: u32 = 0x20;
const VERTEX_STRIDE: u32 = 0x30;
const VERTEX_COUNT: u32 = 4;
const VERTEX_Q: u32 = 0x08;
const VERTEX_R: u32 = 0x10;
const VERTEX_G: u32 = 0x14;
const VERTEX_B: u32 = 0x18;
const VERTEX_A: u32 = 0x1c;
const RECT_BASE: u32 = 0xe0;
const UV_BASE: u32 = 0xf0;
const UV_U0: u32 = 0x00;
const UV_V0: u32 = 0x04;
const UV_DU: u32 = 0x08;
const UV_DV: u32 = 0x0c;

/// PS2 float bit patterns used by the vertex colour conversion.
const F_128: FpuF32 = FpuF32(0x4300_0000);
const F_255: FpuF32 = FpuF32(0x437f_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rdf(c: &mut Cpu, addr: u32) -> FpuF32 {
    FpuF32(c.bus.read32(addr))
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

/// Run `f` in a scratch frame of `bytes` below `sp`; `sp` is restored when `f` completes normally
/// and left lowered when it unwinds (the old prologue/epilogue).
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

fn write_quad(
    c: &mut Cpu,
    rect: u32,
    uv: u32,
    x: FpuF32,
    y: FpuF32,
    w: FpuF32,
    h: FpuF32,
    u: FpuF32,
    v: FpuF32,
    du: FpuF32,
    dv: FpuF32,
) {
    c.sw(rect.wrapping_add(RECT_X), x.0 as u64);
    c.sw(rect.wrapping_add(RECT_Y), y.0 as u64);
    c.sw(rect.wrapping_add(RECT_W), w.0 as u64);
    c.sw(rect.wrapping_add(RECT_H), h.0 as u64);
    c.sw(uv.wrapping_add(UV_U0), u.0 as u64);
    c.sw(uv.wrapping_add(UV_V0), v.0 as u64);
    c.sw(uv.wrapping_add(UV_DU), du.0 as u64);
    c.sw(uv.wrapping_add(UV_DV), dv.0 as u64);
}

// --- Render2D_DrawTiledSprite (0x003a23b8). ----------------------------------------------------

/// `void Render2D_DrawTiledSprite(Sprite* o, Rect* dest, Colour* col, u32 flags, float tx,
/// float ty)` (0x003a23b8, `cTextureElement::renderTiled`): store `o->tex` in the draw state,
/// build four colour vertices (`a = 128 * col.a`, `r,g,b = 255 * colour`), then draw `ny =
/// (int)ty` rows of `nx = (int)tx` tiles (`w = dest.w / tx`, `h = dest.h / ty`), a clipped column
/// per row when `tx` has a fraction, and a clipped last row when `ty` has one. `flags` bit 0
/// swaps U, bit 1 swaps V, bit 2 uses the rot90 drawer (the fractional clip then goes on V). The
/// early exits for `tx <= 0` and `ty <= 0` happen after the texture store. Returns the live `v0`:
/// the manager pointer on the early exits, zero after the row loop when `(float)(int)ty == ty`,
/// else the last drawer call's whole `v0` (old sets `v0 = flags & 4` before the last-row calls,
/// which overwrite it).
pub fn render2d_draw_tiled_sprite(
    c: &mut Cpu,
    sprite: u32,
    dest: u32,
    col: u32,
    flags: u64,
    tx: FpuF32,
    ty: FpuF32,
) -> R<u64> {
    // The old frame copies dest and col before any guest store, and the sprite fields after the
    // draw-state texture store.
    let rect = (
        rdf(c, dest.wrapping_add(RECT_X)),
        rdf(c, dest.wrapping_add(RECT_Y)),
        rdf(c, dest.wrapping_add(RECT_W)),
        rdf(c, dest.wrapping_add(RECT_H)),
    );
    let colour = (
        rdf(c, col.wrapping_add(COLOUR_A)),
        rdf(c, col.wrapping_add(COLOUR_R)),
        rdf(c, col.wrapping_add(COLOUR_G)),
        rdf(c, col.wrapping_add(COLOUR_B)),
    );
    let tex = c.lw(sprite.wrapping_add(SPRITE_TEX)) as u32;
    let gp = c.g[GP][0] as u32;
    let manager = c.lw(gp.wrapping_sub(GP_MANAGER));
    let drawstate = c.lw((manager as u32).wrapping_add(MANAGER_DRAWSTATE)) as u32;
    c.sh(drawstate.wrapping_add(DRAWSTATE_TEX), tex as u64);
    let mut v0 = rdf(c, sprite.wrapping_add(SPRITE_V0));
    let mut v1 = rdf(c, sprite.wrapping_add(SPRITE_V1));
    let mut u0 = rdf(c, sprite.wrapping_add(SPRITE_U0));
    let mut u1 = rdf(c, sprite.wrapping_add(SPRITE_U1));
    if tx.le(FpuF32::ZERO) {
        return Ok(manager);
    }
    if ty.le(FpuF32::ZERO) {
        return Ok(manager);
    }
    let (x0, y0, rect_w, rect_h) = rect;
    let tw = rect_w.div(tx);
    let th = rect_h.div(ty);
    if flags & 1 != 0 {
        u0 = u1;
        u1 = rdf(c, sprite.wrapping_add(SPRITE_U0));
    }
    if flags & 2 != 0 {
        v0 = v1;
        v1 = rdf(c, sprite.wrapping_add(SPRITE_V0));
    }
    let iw = tx.to_i32();
    let ih = ty.to_i32();
    let fiw = FpuF32::from_i32(iw);
    let fih = FpuF32::from_i32(ih);
    with_frame(c, FRAME_SIZE, |c, frame| -> R<u64> {
        let verts = frame.wrapping_add(VERTEX_BASE);
        for i in 0..VERTEX_COUNT {
            let p = verts.wrapping_add(i * VERTEX_STRIDE);
            let a = (colour.0 * F_128).to_i32() as u32;
            let r = (colour.1 * F_255).to_i32() as u32;
            let g = (colour.2 * F_255).to_i32() as u32;
            let b = (colour.3 * F_255).to_i32() as u32;
            c.sw(p.wrapping_add(VERTEX_Q), FpuF32::ONE.0 as u64);
            c.sw(p.wrapping_add(VERTEX_R), r as u64);
            c.sw(p.wrapping_add(VERTEX_G), g as u64);
            c.sw(p.wrapping_add(VERTEX_B), b as u64);
            c.sw(p.wrapping_add(VERTEX_A), a as u64);
        }
        let rect_ptr = frame.wrapping_add(RECT_BASE);
        let uv_ptr = frame.wrapping_add(UV_BASE);
        let mut y = y0;
        if ih > 0 {
            for _ in 0..ih {
                let mut x = x0;
                let y_next = y + th;
                let du = u1 - u0;
                let dv = v1 - v0;
                if flags & 4 != 0 {
                    if iw > 0 {
                        for _ in 0..iw {
                            write_quad(c, rect_ptr, uv_ptr, x, y, tw, th, u0, v0, du, dv);
                            x = x + tw;
                            let gfx = c.lw(gp.wrapping_sub(GP_GFX));
                            call_full(
                                c,
                                DRAW_QUAD_UV_ROT90,
                                [gfx, sx(verts), sx(rect_ptr), sx(uv_ptr), 0, 0, 0, 0],
                            )?;
                        }
                    }
                    if !fiw.eq_s(tx) {
                        let clipped_w = (x0 + rect_w) - x;
                        let dv_clip = (v0 + dv * (tx - fiw)) - v0;
                        write_quad(
                            c, rect_ptr, uv_ptr, x, y, clipped_w, th, u0, v0, du, dv_clip,
                        );
                        let gfx = c.lw(gp.wrapping_sub(GP_GFX));
                        call_full(
                            c,
                            DRAW_QUAD_UV_ROT90,
                            [gfx, sx(verts), sx(rect_ptr), sx(uv_ptr), 0, 0, 0, 0],
                        )?;
                    }
                } else {
                    if iw > 0 {
                        for _ in 0..iw {
                            write_quad(c, rect_ptr, uv_ptr, x, y, tw, th, u0, v0, du, dv);
                            x = x + tw;
                            let gfx = c.lw(gp.wrapping_sub(GP_GFX));
                            call_full(
                                c,
                                DRAW_QUAD_UV,
                                [gfx, sx(verts), sx(rect_ptr), sx(uv_ptr), 0, 0, 0, 0],
                            )?;
                        }
                    }
                    if !fiw.eq_s(tx) {
                        let clipped_w = (x0 + rect_w) - x;
                        let du_clip = (u0 + du * (tx - fiw)) - u0;
                        write_quad(
                            c, rect_ptr, uv_ptr, x, y, clipped_w, th, u0, v0, du_clip, dv,
                        );
                        let gfx = c.lw(gp.wrapping_sub(GP_GFX));
                        call_full(
                            c,
                            DRAW_QUAD_UV,
                            [gfx, sx(verts), sx(rect_ptr), sx(uv_ptr), 0, 0, 0, 0],
                        )?;
                    }
                }
                y = y_next;
            }
        }
        if fih.eq_s(ty) {
            return Ok(0);
        }
        // Old: V0 = flags & 4 before the last-row calls; each callee's whole v0 survives in V0
        // (no instruction writes V0 after the call), so the last call's answer is returned.
        let mut last_v0 = flags & 4;
        let mut x = x0;
        if flags & 4 != 0 {
            let du = u1 - u0;
            let du_adj = du * (FpuF32::ONE - (ty - fih));
            let new_u0 = u0 + du_adj;
            let ph = (y0 + rect_h) - y;
            if iw > 0 {
                let du_new = u1 - new_u0;
                let dv = v1 - v0;
                for _ in 0..iw {
                    write_quad(c, rect_ptr, uv_ptr, x, y, tw, ph, new_u0, v0, du_new, dv);
                    x = x + tw;
                    let gfx = c.lw(gp.wrapping_sub(GP_GFX));
                    last_v0 = call_full(
                        c,
                        DRAW_QUAD_UV_ROT90,
                        [gfx, sx(verts), sx(rect_ptr), sx(uv_ptr), 0, 0, 0, 0],
                    )?;
                }
            }
            if !fiw.eq_s(tx) {
                let clipped_w = (x0 + rect_w) - x;
                let dv = v1 - v0;
                let du_new = u1 - new_u0;
                let dv_clip = (v0 + dv * (tx - fiw)) - v0;
                write_quad(
                    c, rect_ptr, uv_ptr, x, y, clipped_w, ph, new_u0, v0, du_new, dv_clip,
                );
                let gfx = c.lw(gp.wrapping_sub(GP_GFX));
                last_v0 = call_full(
                    c,
                    DRAW_QUAD_UV_ROT90,
                    [gfx, sx(verts), sx(rect_ptr), sx(uv_ptr), 0, 0, 0, 0],
                )?;
            }
        } else {
            let dv = v1 - v0;
            let ph = (y0 + rect_h) - y;
            let new_v1 = v0 + dv * (ty - fih);
            let du = u1 - u0;
            let dv_new = new_v1 - v0;
            if iw > 0 {
                for _ in 0..iw {
                    write_quad(c, rect_ptr, uv_ptr, x, y, tw, ph, u0, v0, du, dv_new);
                    x = x + tw;
                    let gfx = c.lw(gp.wrapping_sub(GP_GFX));
                    last_v0 = call_full(
                        c,
                        DRAW_QUAD_UV,
                        [gfx, sx(verts), sx(rect_ptr), sx(uv_ptr), 0, 0, 0, 0],
                    )?;
                }
            }
            if !fiw.eq_s(tx) {
                let clipped_w = (x0 + rect_w) - x;
                let du_clip = (u0 + du * (tx - fiw)) - u0;
                write_quad(
                    c, rect_ptr, uv_ptr, x, y, clipped_w, ph, u0, v0, du_clip, dv_new,
                );
                let gfx = c.lw(gp.wrapping_sub(GP_GFX));
                last_v0 = call_full(
                    c,
                    DRAW_QUAD_UV,
                    [gfx, sx(verts), sx(rect_ptr), sx(uv_ptr), 0, 0, 0, 0],
                )?;
            }
        }
        Ok(last_v0)
    })
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_render2d_draw_tiled_sprite(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sprite = arg(c, 0);
    let dest = arg(c, 1);
    let col = arg(c, 2);
    let flags = arg64(c, 3);
    let tx = FpuF32(c.f[12]);
    let ty = FpuF32(c.f[13]);
    let r = render2d_draw_tiled_sprite(c, sprite, dest, col, flags, tx, ty);
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x003a_23b8,
    a_render2d_draw_tiled_sprite,
    "Render2D_DrawTiledSprite",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uitext_3`).
    const GATE: u32 = DATA + 0x40e0;
    const MAGIC: u32 = 0x5e28_0011;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const JOURNAL_N: u32 = FIX + 0x10;
    const UNWIND_AT: u32 = FIX + 0x14;
    const MANAGER: u32 = FIX + 0x1000;
    const DRAWSTATE: u32 = FIX + 0x2000;
    const GFX: u32 = FIX + 0x3000;
    const SPRITE: u32 = FIX + 0x4000;
    const DEST: u32 = FIX + 0x4100;
    const COL: u32 = FIX + 0x4200;
    const JOURNAL: u32 = FIX + 0x8000;

    const ENTRY: u32 = 0x003a_23b8;
    const ENTRY_WORDS: u32 = 30;

    /// `(tx, ty)` tile counts by pair: early exits, sub-one counts, whole and fractional counts.
    const TILES: [u32; 10] = [
        0xbf80_0000, // -1.0
        0x0000_0000, // 0.0
        0x8000_0000, // -0.0
        0x3e80_0000, // 0.25
        0x3f00_0000, // 0.5
        0x3f40_0000, // 0.75
        0x3f80_0000, // 1.0
        0x3fc0_0000, // 1.5
        0x4000_0000, // 2.0
        0x4020_0000, // 2.5
    ];

    /// 24 `(tx, ty)` index pairs, each run with every flag value (bit 0 U swap, bit 1 V swap,
    /// bit 2 rot90) and high garbage in the other flag bits.
    const PAIRS: [(usize, usize); 24] = [
        (0, 6), // tx < 0 early exit
        (1, 6), // tx = 0 early exit
        (2, 6), // tx = -0 early exit (zero key)
        (6, 0), // ty < 0 early exit
        (6, 1), // ty = 0 early exit
        (6, 2), // ty = -0 early exit
        (3, 6), // iw = 0, ih = 1, no last row, clipped row column
        (4, 7), // iw = 0, ih = 1, last row, last row iw = 0 clipped column
        (5, 8), // iw = 0, ih = 2, rows clipped columns, no last row
        (6, 5), // iw = 1, ih = 0, last row, no clipped column
        (6, 6), // whole 1 x 1
        (7, 6), // fractional tx, no last row
        (8, 6), // two whole columns, no clipped column
        (9, 6), // two whole columns plus clipped column
        (6, 3), // ih = 0 with sub-one ty, last row only
        (6, 7), // one row plus clipped last row
        (6, 8), // two whole rows, no last row
        (6, 9), // two whole rows plus clipped last row
        (9, 9), // max tiles and both clips
        (9, 8), // clipped columns over two whole rows
        (8, 7), // whole columns plus clipped last row
        (5, 9), // iw = 0, clipped columns over two rows and clipped last row
        (7, 8), // clipped columns over two rows, no last row
        (9, 3), // ih = 0, last row with full and clipped columns
    ];

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    /// Journal the rect, UVs and the five colour-template words of each vertex the caller built,
    /// then let the normal fake answer and log the call.
    fn fake_draw(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(JOURNAL_N);
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let a3 = c.g[A3][0] as u32;
        let p = JOURNAL.wrapping_add(n.wrapping_mul(ENTRY_WORDS * 4));
        c.bus.write32(p, target);
        c.bus.write32(p + 4, a0);
        for i in 0..4u32 {
            let rw = c.bus.read32(a2.wrapping_add(4 * i));
            let uw = c.bus.read32(a3.wrapping_add(4 * i));
            c.bus.write32(p + 8 + 4 * i, rw);
            c.bus.write32(p + 24 + 4 * i, uw);
        }
        for v in 0..VERTEX_COUNT {
            let q = a1.wrapping_add(v * VERTEX_STRIDE);
            for (j, off) in [VERTEX_Q, VERTEX_R, VERTEX_G, VERTEX_B, VERTEX_A]
                .into_iter()
                .enumerate()
            {
                let w = c.bus.read32(q.wrapping_add(off));
                c.bus.write32(p + 40 + 4 * (v * 5 + j as u32), w);
            }
        }
        c.bus.write32(JOURNAL_N, n + 1);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if c.bus.read32(UNWIND_AT) == n {
            c.pc = 0xdead_0000 | (n << 4);
        }
    }

    fn fake_draw_quad_uv(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_quad_uv),
                ssx3_ee::s12::f_0038e5e8__generated,
            );
        }
        fake_draw(c, DRAW_QUAD_UV);
    }

    fn fake_draw_quad_uv_rot90(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_quad_uv_rot90),
                ssx3_ee::s12::f_0038e738__generated,
            );
        }
        fake_draw(c, DRAW_QUAD_UV_ROT90);
    }

    fn arm() {
        fakes::hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E5E8),
            fake_draw_quad_uv,
            prev_cell(fake_draw_quad_uv),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E738),
            fake_draw_quad_uv_rot90,
            prev_cell(fake_draw_quad_uv_rot90),
        );
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        arm();
        r
    }

    fn old_body(c: &mut Cpu) {
        ssx3_ee::s13::f_003a23b8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_body(c: &mut Cpu) {
        a_render2d_draw_tiled_sprite(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches: tx <= 0 and ty <= 0 early exits (after the texture store, manager v0); U and V
    /// swap flags; rot90 vs plain drawer; iw = 0 and ih = 0 skipping loops; iw/ih 1 and 2 whole
    /// tiles; fractional tx clipped column (and its absence when `(float)iw == tx`); fractional
    /// ty last clipped row (and its absence when `(float)ih == ty`); last-row iw = 0 and its
    /// clipped column; all four vertex colour conversions including edge inputs; unwound calls at
    /// indices 0..2; v0 manager pointer, zero, and the last drawer's whole v0. Unreached: the
    /// `ih < 0` arm inside `ih != 0` (ty > 0 makes `(int)ty >= 0`).
    #[test]
    fn render2d_draw_tiled_sprite_boundary() {
        fakes::boundary(old_body, new_body, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            c.bus.write32(JOURNAL_N, 0);
            c.bus.write64(RESULT, 0);
            let pair = PAIRS[((seed / 8) % PAIRS.len() as u32) as usize];
            c.f[12] = TILES[pair.0];
            c.f[13] = TILES[pair.1];
            c.bus.write32(GAME_GP.wrapping_sub(GP_MANAGER), MANAGER);
            c.bus
                .write32(MANAGER.wrapping_add(MANAGER_DRAWSTATE), DRAWSTATE);
            c.bus.write32(GAME_GP.wrapping_sub(GP_GFX), GFX);
            c.bus
                .write32(DRAWSTATE.wrapping_add(DRAWSTATE_TEX), r.next_u32());
            c.bus.write32(SPRITE.wrapping_add(SPRITE_TEX), r.next_u32());
            for off in [SPRITE_V0, SPRITE_V1, SPRITE_U0, SPRITE_U1] {
                let v = if seed % 13 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(40.0)
                };
                c.bus.write32(SPRITE.wrapping_add(off), v);
            }
            for off in [RECT_X, RECT_Y, RECT_W, RECT_H] {
                let v = if seed % 17 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(100.0)
                };
                c.bus.write32(DEST.wrapping_add(off), v);
            }
            for off in [COLOUR_A, COLOUR_R, COLOUR_G, COLOUR_B] {
                let v = if seed % 19 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(2.0)
                };
                c.bus.write32(COL.wrapping_add(off), v);
            }
            let flags = high_bits(&mut r, seed) | (seed % 8) as u64;
            let unwind = if seed % 16 == 15 {
                (seed / 32) % 3
            } else {
                u32::MAX
            };
            c.bus.write32(UNWIND_AT, unwind);
            c.g[A0][0] = high_bits(&mut r, seed) | SPRITE as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | DEST as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | COL as u64;
            c.g[A3][0] = flags;
        });
    }
}
