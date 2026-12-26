//! `lightman_3` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-lightman-3`): the untextured and textured 2D quad draw helpers.
//!
//! The renderer pointer (`gp + 0x2a90`), its v-table (`renderer + 0x10d8`) and the `DrawPrims`
//! slot (`vt + 0x238`) stay in guest RAM, read fresh before every draw call. The four vertex
//! records (`0x30` bytes each: (s, t, q) at +0, colour at +0x10, position quadword at +0x20)
//! are written in the old body's corner order, reading the rect/texture rect at the same points
//! (so overlapping vertex and parameter buffers alias as in the register-level body). Calls to
//! the still register-level renderer method go through `call_guest` by address with whole
//! 64-bit argument lanes (`a2` keeps the full incoming vertex pointer lane as the generated body
//! does).
//!
//! Floats: `x + w`, `y + h`, `u + du` and `v + dv` run on [`FpuF32`] (`add_s`) in the old order.
//!
//! The four transformed variants (`Render2D_DrawQuadXform`, `...Rot90Xform`, `...UVXform`,
//! `...UVRot90Xform`) fill the vertices like their plain twins, then move each of the four
//! positions through the 3x3 matrix in place. The old bodies called the (now typed, leaf)
//! `Render2D_TransformPoint` 0x0038e0a8 with a 16-byte stack out-value and copied it back to the
//! vertex; here the same arithmetic runs as an owned value (`transform_position`, the value core
//! of `lightman_2::render2d_transform_point`, whose arithmetic it repeats) written to the
//! position at the same point. The matrix is `a3` for the rect quads and `t0` for the textured
//! ones.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; the FPU
//! and GPR leftovers of the old bodies; stale argument registers for the draw method that it
//! does not read. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp + 0x2a90`: the renderer object.
const GP_RENDERER: u32 = 0x2a90;
/// The renderer's v-table pointer.
const RENDERER_VTABLE: u32 = 0x10d8;
/// The v-table slot of `DrawPrims(count, verts, 0)` (`{ i16 delta; i16; u32 fn }`).
const DRAW_PRIMS_SLOT: u32 = 0x238;
/// The vertex count passed to `DrawPrims`.
const DRAW_PRIMS_COUNT: u32 = 4;

/// A quad vertex record.
const VERTEX_SIZE: u32 = 0x30;
const VERTEX_S: u32 = 0x00;
const VERTEX_T: u32 = 0x04;
const VERTEX_POS: u32 = 0x20;

/// Rect fields `{x, y, w, h}` (texture rects `{u, v, du, dv}`): each extent sits 8 bytes after its
/// origin.
const RECT_X: u32 = 0x00;
const RECT_Y: u32 = 0x04;
const RECT_EXTENT: u32 = 0x08;

/// `1.0f`, the `w` of every vertex position.
const ONE_BITS: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn read_f32(c: &mut Cpu, addr: u32) -> FpuF32 {
    FpuF32(c.bus.read32(addr))
}

fn write_f32(c: &mut Cpu, addr: u32, value: FpuF32) {
    c.bus.write32(addr, value.0);
}

/// `sq`: the 16-byte position quadword `(x, y, 0, 1)` (the low four address bits are ignored,
/// as with the hardware store).
fn write_position(c: &mut Cpu, addr: u32, x: FpuF32, y: FpuF32) {
    let q = (x.0 as u128) | (y.0 as u128) << 32 | (ONE_BITS as u128) << 96;
    c.bus.write128(addr, q);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_guest(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A rect corner: `x` or `x + w` across, `y` or `y + h` down.
#[derive(Clone, Copy)]
struct Corner {
    right: bool,
    bottom: bool,
}

const TOP_LEFT: Corner = Corner {
    right: false,
    bottom: false,
};
const TOP_RIGHT: Corner = Corner {
    right: true,
    bottom: false,
};
const BOTTOM_LEFT: Corner = Corner {
    right: false,
    bottom: true,
};
const BOTTOM_RIGHT: Corner = Corner {
    right: true,
    bottom: true,
};

/// The position corners in the order every quad helper stores them.
const POS_CORNERS: [Corner; 4] = [TOP_LEFT, TOP_RIGHT, BOTTOM_LEFT, BOTTOM_RIGHT];

/// How a quad helper fills its four vertices.
struct QuadLayout {
    /// The vertex (0..3) that takes each of [`POS_CORNERS`].
    pos_vertex: [u32; 4],
    /// Textured quads: the texture-rect corner that gives that same vertex its (s, t).
    uv_corner: Option<[Corner; 4]>,
}

/// Vertex 0..3 = top-left, top-right, bottom-left, bottom-right.
const LAYOUT_PLAIN: QuadLayout = QuadLayout {
    pos_vertex: [0, 1, 2, 3],
    uv_corner: None,
};

/// The positions turned a quarter: vertex 0..3 = bottom-left, top-left, bottom-right, top-right.
const LAYOUT_ROT90: QuadLayout = QuadLayout {
    pos_vertex: [1, 3, 0, 2],
    uv_corner: None,
};

/// Textured, positions as [`LAYOUT_PLAIN`]: vertex 0..3 take the texture rect's top-left,
/// top-right, bottom-left, bottom-right corner.
const LAYOUT_UV: QuadLayout = QuadLayout {
    pos_vertex: [0, 1, 2, 3],
    uv_corner: Some([TOP_LEFT, TOP_RIGHT, BOTTOM_LEFT, BOTTOM_RIGHT]),
};

/// Textured with the texture turned a quarter: vertex 0..3 take the texture rect's top-right,
/// bottom-right, top-left, bottom-left corner.
const LAYOUT_UV_ROT90: QuadLayout = QuadLayout {
    pos_vertex: [0, 1, 2, 3],
    uv_corner: Some([TOP_RIGHT, BOTTOM_RIGHT, TOP_LEFT, BOTTOM_LEFT]),
};

/// One rect corner of `rect` along one axis: `rect[origin]`, plus the extent on the far side
/// (the extent is not read when `far` is false).
fn rect_axis(c: &mut Cpu, rect: u32, origin: u32, far: bool) -> FpuF32 {
    let start = read_f32(c, rect.wrapping_add(origin));
    if far {
        let extent = read_f32(c, rect.wrapping_add(origin + RECT_EXTENT));
        start + extent
    } else {
        start
    }
}

/// Fill the positions (and, for textured layouts, the texture coordinates) of the four vertices
/// at `verts` from `rect` (and `uv_rect`), keeping the old per-vertex load/store order.
fn fill_quad(c: &mut Cpu, verts: u32, rect: u32, uv_rect: u32, layout: &QuadLayout) {
    for (k, corner) in POS_CORNERS.iter().enumerate() {
        let vertex = verts.wrapping_add(VERTEX_SIZE.wrapping_mul(layout.pos_vertex[k]));
        let x = rect_axis(c, rect, RECT_X, corner.right);
        let y = rect_axis(c, rect, RECT_Y, corner.bottom);
        write_position(c, vertex.wrapping_add(VERTEX_POS), x, y);
        if let Some(uv_corner) = layout.uv_corner {
            let s = rect_axis(c, uv_rect, RECT_X, uv_corner[k].right);
            write_f32(c, vertex.wrapping_add(VERTEX_S), s);
            let t = rect_axis(c, uv_rect, RECT_Y, uv_corner[k].bottom);
            write_f32(c, vertex.wrapping_add(VERTEX_T), t);
        }
    }
}

/// `renderer->DrawPrims(4, verts, 0)` through the renderer at `gp + 0x2a90`.
fn draw_prims(c: &mut Cpu, verts_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let renderer = c.lw(gp.wrapping_add(GP_RENDERER)) as u32;
    let vtable = c.lw(renderer.wrapping_add(RENDERER_VTABLE)) as u32;
    let delta = c.lh(vtable.wrapping_add(DRAW_PRIMS_SLOT)) as u32;
    let func = c.lw(vtable.wrapping_add(DRAW_PRIMS_SLOT + 4)) as u32;
    let this = renderer.wrapping_add(delta);
    call_guest(
        c,
        func,
        [sx(this), DRAW_PRIMS_COUNT as u64, verts_full, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Render2D_DrawQuad (0x0038e118). -----------------------------------------------------------

/// `void Render2D_DrawQuad(void *ctx, QuadVertex v[4], const float rect[4])` (0x0038e118):
/// positions of `v[0..3]` = top-left, top-right, bottom-left, bottom-right of `rect`
/// `{x, y, w, h}`, then `DrawPrims(4, v, 0)`.
pub fn render2d_draw_quad(c: &mut Cpu, verts_full: u64, rect_full: u64) -> R<()> {
    fill_quad(c, verts_full as u32, rect_full as u32, 0, &LAYOUT_PLAIN);
    draw_prims(c, verts_full)
}

// --- Render2D_DrawQuadRot90 (0x0038e200). ------------------------------------------------------

/// `void Render2D_DrawQuadRot90(void *ctx, QuadVertex v[4], const float rect[4])` (0x0038e200):
/// [`render2d_draw_quad`] with the corners turned a quarter: `v[0..3]` = bottom-left, top-left,
/// bottom-right, top-right.
pub fn render2d_draw_quad_rot90(c: &mut Cpu, verts_full: u64, rect_full: u64) -> R<()> {
    fill_quad(c, verts_full as u32, rect_full as u32, 0, &LAYOUT_ROT90);
    draw_prims(c, verts_full)
}

// --- Render2D_TransformPoint as an owned value, and the transformed quads. ---------------------

/// The `Render2D_TransformPoint(out, pos, m)` arithmetic (`(m0*x + m3*y + m6, m1*x + m4*y + m7,
/// 0, 1)`, in the old load and operation order) applied in place to the position quadword at
/// `pos`, as the old bodies' `TransformPoint` call plus copy-back did.
fn transform_position(c: &mut Cpu, pos: u32, mat: u32) {
    let (out_x, out_y) = crate::lightman_2::render2d_transform_point_value(c, pos, mat);
    write_position(c, pos, out_x, out_y);
}

/// Fill the quad, transform the four positions by `mat`, then `DrawPrims(4, verts, 0)`.
fn draw_quad_xform(
    c: &mut Cpu,
    verts_full: u64,
    rect_full: u64,
    uv_full: u64,
    mat_full: u64,
    layout: &QuadLayout,
) -> R<()> {
    let verts = verts_full as u32;
    fill_quad(c, verts, rect_full as u32, uv_full as u32, layout);
    for i in 0..4u32 {
        let pos = verts.wrapping_add(VERTEX_SIZE.wrapping_mul(i) + VERTEX_POS);
        transform_position(c, pos, mat_full as u32);
    }
    draw_prims(c, verts_full)
}

/// `void Render2D_DrawQuadXform(void *ctx, QuadVertex v[4], const float rect[4], const Mat3 *m)`
/// (0x0038e2e8): [`render2d_draw_quad`] with each position transformed by `m`.
pub fn render2d_draw_quad_xform(c: &mut Cpu, verts: u64, rect: u64, mat: u64) -> R<()> {
    draw_quad_xform(c, verts, rect, 0, mat, &LAYOUT_PLAIN)
}

/// `void Render2D_DrawQuadRot90Xform(void *ctx, QuadVertex v[4], const float rect[4], const Mat3
/// *m)` (0x0038e468): [`render2d_draw_quad_rot90`] with each position transformed by `m`.
pub fn render2d_draw_quad_rot90_xform(c: &mut Cpu, verts: u64, rect: u64, mat: u64) -> R<()> {
    draw_quad_xform(c, verts, rect, 0, mat, &LAYOUT_ROT90)
}

// --- Render2D_DrawQuadUV (0x0038e5e8). ---------------------------------------------------------

/// `void Render2D_DrawQuadUV(void *ctx, QuadVertex v[4], const float rect[4], const float
/// uv[4])` (0x0038e5e8): [`render2d_draw_quad`] that also sets each vertex's (s, t) to the
/// matching corner of the texture rect `uv` `{u, v, du, dv}`.
pub fn render2d_draw_quad_uv(c: &mut Cpu, verts_full: u64, rect_full: u64, uv_full: u64) -> R<()> {
    fill_quad(
        c,
        verts_full as u32,
        rect_full as u32,
        uv_full as u32,
        &LAYOUT_UV,
    );
    draw_prims(c, verts_full)
}

// --- Render2D_DrawQuadUVRot90 (0x0038e738). ----------------------------------------------------

/// `void Render2D_DrawQuadUVRot90(void *ctx, QuadVertex v[4], const float rect[4], const float
/// uv[4])` (0x0038e738): [`render2d_draw_quad_uv`] with the texture turned a quarter: `v[0..3]`
/// take the texture's top-right, bottom-right, top-left and bottom-left corners.
pub fn render2d_draw_quad_uv_rot90(
    c: &mut Cpu,
    verts_full: u64,
    rect_full: u64,
    uv_full: u64,
) -> R<()> {
    fill_quad(
        c,
        verts_full as u32,
        rect_full as u32,
        uv_full as u32,
        &LAYOUT_UV_ROT90,
    );
    draw_prims(c, verts_full)
}

// --- Render2D_DrawQuadUVXform (0x0038e880) and Render2D_DrawQuadUVRot90Xform (0x0038ea60). ------

/// `void Render2D_DrawQuadUVXform(void *ctx, QuadVertex v[4], const float rect[4], const float
/// uv[4], const Mat3 *m)` (0x0038e880): [`render2d_draw_quad_uv`] with each position transformed
/// by `m`.
pub fn render2d_draw_quad_uv_xform(c: &mut Cpu, verts: u64, rect: u64, uv: u64, mat: u64) -> R<()> {
    draw_quad_xform(c, verts, rect, uv, mat, &LAYOUT_UV)
}

/// `void Render2D_DrawQuadUVRot90Xform(void *ctx, QuadVertex v[4], const float rect[4], const
/// float uv[4], const Mat3 *m)` (0x0038ea60): [`render2d_draw_quad_uv_rot90`] with each position
/// transformed by `m`.
pub fn render2d_draw_quad_uv_rot90_xform(
    c: &mut Cpu,
    verts: u64,
    rect: u64,
    uv: u64,
    mat: u64,
) -> R<()> {
    draw_quad_xform(c, verts, rect, uv, mat, &LAYOUT_UV_ROT90)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_render2d_draw_quad(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_quad(c, arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_render2d_draw_quad_rot90(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_quad_rot90(c, arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_render2d_draw_quad_uv(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_quad_uv(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_render2d_draw_quad_uv_rot90(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_quad_uv_rot90(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_render2d_draw_quad_xform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_quad_xform(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_render2d_draw_quad_rot90_xform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_quad_rot90_xform(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_render2d_draw_quad_uv_xform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_quad_uv_xform(c, arg64(c, 1), arg64(c, 2), arg64(c, 3), arg64(c, 4));
    done_void(c, ra, r);
}

fn a_render2d_draw_quad_uv_rot90_xform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        render2d_draw_quad_uv_rot90_xform(c, arg64(c, 1), arg64(c, 2), arg64(c, 3), arg64(c, 4));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_e118, a_render2d_draw_quad, "Render2D_DrawQuad"),
    (
        0x0038_e200,
        a_render2d_draw_quad_rot90,
        "Render2D_DrawQuadRot90",
    ),
    (
        0x0038_e2e8,
        a_render2d_draw_quad_xform,
        "Render2D_DrawQuadXform",
    ),
    (
        0x0038_e468,
        a_render2d_draw_quad_rot90_xform,
        "Render2D_DrawQuadRot90Xform",
    ),
    (0x0038_e5e8, a_render2d_draw_quad_uv, "Render2D_DrawQuadUV"),
    (
        0x0038_e880,
        a_render2d_draw_quad_uv_xform,
        "Render2D_DrawQuadUVXform",
    ),
    (
        0x0038_ea60,
        a_render2d_draw_quad_uv_rot90_xform,
        "Render2D_DrawQuadUVRot90Xform",
    ),
    (
        0x0038_e738,
        a_render2d_draw_quad_uv_rot90,
        "Render2D_DrawQuadUVRot90",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv`, row `lightman_3`).
    const GATE: u32 = DATA + 0x3860;
    const MAGIC: u32 = 0x5e25_0017;

    /// Private fixture range `DATA + 0xc8_0000 .. DATA + 0xcc_0000`.
    const F: u32 = DATA + 0xc8_0000;
    const RESULT: u32 = F;
    const CTRL: u32 = F + 0x20;
    const VERTS: u32 = F + 0x1000;
    const RECT: u32 = F + 0x2000;
    const UV: u32 = F + 0x2100;
    const RENDERER: u32 = F + 0x4000;
    const VTABLE: u32 = F + 0x8000;

    /// A real generated leaf with an override slot (`RiderIface_HasVisited`, returns 0).
    const PRIMS_TARGET: u32 = 0x0014_06c0;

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

    /// Fake `DrawPrims`: returns a value derived from the four argument lanes, and (when the
    /// fixture's control word is nonzero) returns to that non-return address so the old body's
    /// post-call unwind check is exercised.
    fn fake_draw_prims(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_prims),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let a3 = c.g[A3][0] as u32;
        let v = a0 ^ a1.rotate_left(5) ^ a2.rotate_left(11) ^ a3.rotate_left(17);
        c.g[V0][0] = sx(v);
        let unwind = c.bus.read32(CTRL);
        c.pc = if unwind != 0 {
            unwind
        } else {
            c.g[RA][0] as u32
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
            fake_draw_prims,
            prev_cell(fake_draw_prims),
        );
        c.bus.write32(GATE, MAGIC);
        r
    }

    /// The quad helpers' machine: vertex array (random), renderer and v-table (`DrawPrims` slot
    /// points at the faked leaf with a random slot delta), rect/uv buffers (sometimes aliased
    /// into the vertex array or each other), and the unwind control word (every fourth seed
    /// unwinds).
    fn fixture(c: &mut Cpu, seed: u32, salt: u64) -> (Rng, u32, u32) {
        let mut r = prepare(c, seed, salt);
        let unwind = if seed % 4 == 0 {
            0xdead_0000 | (seed & 0xff)
        } else {
            0
        };
        put32(c, CTRL, unwind);
        put32(c, GAME_GP + GP_RENDERER, RENDERER);
        fill(c, &mut r, RENDERER + RENDERER_VTABLE - 0x10, 0x30 / 4);
        put32(c, RENDERER + RENDERER_VTABLE, VTABLE);
        fill(c, &mut r, VTABLE, 0x300 / 4);
        let delta = r.next_u32() as u16;
        c.bus.write16(VTABLE + DRAW_PRIMS_SLOT, delta);
        put32(c, VTABLE + DRAW_PRIMS_SLOT + 4, PRIMS_TARGET);
        fill(c, &mut r, VERTS, 0xe0 / 4);

        let (rect, uv) = match (seed / 4) % 6 {
            0 => (RECT, UV),
            1 => (UV, UV),
            2 => (RECT, RECT),
            3 => (VERTS + 4 * (seed % 48), UV),
            4 => (RECT, VERTS + 4 * ((seed / 7) % 48)),
            _ => (
                VERTS + 4 * ((seed / 11) % 48),
                VERTS + 4 * ((seed / 13) % 48),
            ),
        };
        let edge = (seed / 4) % 2 == 0;
        for base in [rect, uv] {
            for i in 0..4u32 {
                let v = if edge { r.edge_f32() } else { r.next_u32() };
                put32(c, base + 4 * i, v);
            }
        }
        (r, rect, uv)
    }

    /// Record the returning `v0` (full 64 bits) and final `pc` for the boundary RAM diff.
    fn finish(c: &mut Cpu) {
        let v0 = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v0);
        c.bus.write32(RESULT + 8, pc);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                finish(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                finish(c);
            }
        };
    }

    // --- Render2D_DrawQuad. ---------------------------------------------------------------------
    // Branches: straight-line quad fill then one DrawPrims call; the post-call unwind return is
    // taken by seeds `seed % 4 == 0` (fake returns to `CTRL`), otherwise the normal return.
    // Overlapping/aliased vertex, rect and uv buffers exercise the per-corner load/store order;
    // nonzero high argument halves exercise the low-word address lanes.

    pair!(
        old_draw_quad,
        new_draw_quad,
        ssx3_ee::s12::f_0038e118__generated,
        a_render2d_draw_quad
    );

    #[test]
    fn render2d_draw_quad_boundary() {
        fakes::boundary(old_draw_quad, new_draw_quad, 96, &|c, seed| {
            c.pc = 0x0038_e118;
            let (mut r, rect, _) = fixture(c, seed, 0x0038_e118);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | VERTS as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | rect as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Render2D_DrawQuadRot90. ---------------------------------------------------------------
    // Branches: as `render2d_draw_quad` (straight-line fill at the rotated vertex order then one
    // DrawPrims call; unwind on `seed % 4 == 0`, normal return otherwise).

    pair!(
        old_draw_quad_rot90,
        new_draw_quad_rot90,
        ssx3_ee::s12::f_0038e200__generated,
        a_render2d_draw_quad_rot90
    );

    #[test]
    fn render2d_draw_quad_rot90_boundary() {
        fakes::boundary(old_draw_quad_rot90, new_draw_quad_rot90, 96, &|c, seed| {
            c.pc = 0x0038_e200;
            let (mut r, rect, _) = fixture(c, seed, 0x0038_e200);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | VERTS as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | rect as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Render2D_DrawQuadUV. -------------------------------------------------------------------
    // Branches: straight-line textured quad fill then one DrawPrims call; unwind on
    // `seed % 4 == 0`, normal return otherwise. Aliased rect/uv/vertex buffers and edge floats
    // exercise the textured load/store order and s/t additions.

    pair!(
        old_draw_quad_uv,
        new_draw_quad_uv,
        ssx3_ee::s12::f_0038e5e8__generated,
        a_render2d_draw_quad_uv
    );

    #[test]
    fn render2d_draw_quad_uv_boundary() {
        fakes::boundary(old_draw_quad_uv, new_draw_quad_uv, 96, &|c, seed| {
            c.pc = 0x0038_e5e8;
            let (mut r, rect, uv) = fixture(c, seed, 0x0038_e5e8);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | VERTS as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | rect as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 3) | uv as u64;
        });
    }

    // --- Render2D_DrawQuadUVRot90. --------------------------------------------------------------
    // Branches: as `render2d_draw_quad_uv` with the texture corners turned a quarter; unwind on
    // `seed % 4 == 0`, normal return otherwise.

    pair!(
        old_draw_quad_uv_rot90,
        new_draw_quad_uv_rot90,
        ssx3_ee::s12::f_0038e738__generated,
        a_render2d_draw_quad_uv_rot90
    );

    #[test]
    fn render2d_draw_quad_uv_rot90_boundary() {
        fakes::boundary(
            old_draw_quad_uv_rot90,
            new_draw_quad_uv_rot90,
            96,
            &|c, seed| {
                c.pc = 0x0038_e738;
                let (mut r, rect, uv) = fixture(c, seed, 0x0038_e738);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | VERTS as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | rect as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 3) | uv as u64;
            },
        );
    }

    // --- The transformed quads. -----------------------------------------------------------------
    // Branches: straight-line fill, four position transforms, one DrawPrims call; unwind on
    // `seed % 4 == 0`. The old body's `Render2D_TransformPoint` calls run for real under
    // `fakes::fold` (the typed side computes the same value in Rust). The matrix is its own
    // buffer, a vertex-array alias or the rect buffer (so the in-place transforms feed later
    // reads), with edge or random floats.

    const MAT: u32 = F + 0x3000;

    fn fake_transform_point(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_transform_point),
                ssx3_ee::s12::f_0038e0a8__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s12::f_0038e0a8__generated)
    }

    fn xform_fixture(c: &mut Cpu, seed: u32, salt: u64) -> (Rng, u32, u32, u32) {
        let (mut r, rect, uv) = fixture(c, seed, salt);
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E0A8),
            fake_transform_point,
            prev_cell(fake_transform_point),
        );
        let mat = match (seed / 5) % 5 {
            0..=2 => MAT,
            3 => VERTS + 4 * (seed % 40),
            _ => rect,
        };
        if mat == MAT {
            let edge = (seed / 3) % 2 == 0;
            for i in 0..12u32 {
                let v = if edge { r.edge_f32() } else { r.next_u32() };
                put32(c, MAT + 4 * i, v);
            }
        }
        (r, rect, uv, mat)
    }

    pair!(
        old_draw_quad_xform,
        new_draw_quad_xform,
        ssx3_ee::s12::f_0038e2e8__generated,
        a_render2d_draw_quad_xform
    );

    #[test]
    fn render2d_draw_quad_xform_boundary() {
        fakes::boundary(old_draw_quad_xform, new_draw_quad_xform, 120, &|c, seed| {
            c.pc = 0x0038_e2e8;
            let (mut r, rect, _, mat) = xform_fixture(c, seed, 0x0038_e2e8);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | VERTS as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | rect as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 3) | mat as u64;
        });
    }

    pair!(
        old_draw_quad_rot90_xform,
        new_draw_quad_rot90_xform,
        ssx3_ee::s12::f_0038e468__generated,
        a_render2d_draw_quad_rot90_xform
    );

    #[test]
    fn render2d_draw_quad_rot90_xform_boundary() {
        fakes::boundary(
            old_draw_quad_rot90_xform,
            new_draw_quad_rot90_xform,
            120,
            &|c, seed| {
                c.pc = 0x0038_e468;
                let (mut r, rect, _, mat) = xform_fixture(c, seed, 0x0038_e468);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | VERTS as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | rect as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 3) | mat as u64;
            },
        );
    }

    pair!(
        old_draw_quad_uv_xform,
        new_draw_quad_uv_xform,
        ssx3_ee::s12::f_0038e880__generated,
        a_render2d_draw_quad_uv_xform
    );

    #[test]
    fn render2d_draw_quad_uv_xform_boundary() {
        fakes::boundary(
            old_draw_quad_uv_xform,
            new_draw_quad_uv_xform,
            120,
            &|c, seed| {
                c.pc = 0x0038_e880;
                let (mut r, rect, uv, mat) = xform_fixture(c, seed, 0x0038_e880);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | VERTS as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | rect as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 3) | uv as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 5) | mat as u64;
            },
        );
    }

    pair!(
        old_draw_quad_uv_rot90_xform,
        new_draw_quad_uv_rot90_xform,
        ssx3_ee::s12::f_0038ea60__generated,
        a_render2d_draw_quad_uv_rot90_xform
    );

    #[test]
    fn render2d_draw_quad_uv_rot90_xform_boundary() {
        fakes::boundary(
            old_draw_quad_uv_rot90_xform,
            new_draw_quad_uv_rot90_xform,
            120,
            &|c, seed| {
                c.pc = 0x0038_ea60;
                let (mut r, rect, uv, mat) = xform_fixture(c, seed, 0x0038_ea60);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | VERTS as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | rect as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 3) | uv as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 5) | mat as u64;
            },
        );
    }
}
