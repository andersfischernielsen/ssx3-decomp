//! `src/render/lightman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::call::VSlot;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::render::particle::p;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_e2e8,
        render2d_draw_quad_xform,
        "Render2D_DrawQuadXform",
    ),
    (
        0x0038_e468,
        render2d_draw_quad_rot90_xform,
        "Render2D_DrawQuadRot90Xform",
    ),
    (
        0x0038_e880,
        render2d_draw_quad_uv_xform,
        "Render2D_DrawQuadUVXform",
    ),
    (
        0x0038_ea60,
        render2d_draw_quad_uv_rot90_xform,
        "Render2D_DrawQuadUVRot90Xform",
    ),
    (0x0038_f9c0, tex_man_swizzle_t4_page, "TexMan_SwizzleT4Page"),
    (0x0038_fc48, tex_man_swizzle_t8_page, "TexMan_SwizzleT8Page"),
    (0x0038_fed0, tex_man_swizzle_t4, "TexMan_SwizzleT4"),
    (0x0039_0198, tex_man_swizzle_t8, "TexMan_SwizzleT8"),
];

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct calls (the readable alias, which
// dispatches through the override slot) and as cross-shard `call_indirect`s.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const WORLD_GET_FLAG_MANAGER: Callee = Callee {
        addr: 0x002d_1cb0,
        f: ee::s09::World_GetFlagManager,
    };

    pub const WORLD_GET_AI_FRAME_COUNT: Callee = Callee {
        addr: 0x002d_1c98,
        f: ee::s09::World_GetAIFrameCount,
    };

    pub const WORLD_GET_NASH: Callee = Callee {
        addr: 0x002d_1be0,
        f: ee::s09::World_GetNash,
    };

    pub const LIGHT_CONTRIBUTION: Callee = Callee {
        addr: 0x002f_5d30,
        f: ee::s09::WorldLightMan_LightContribution,
    };

    pub const SPATIAL_HASH_UPDATE: Callee = Callee {
        addr: 0x0032_91e0,
        f: ee::s10::SpatialHash_Update,
    };

    pub const FLAG_MANAGER_GROUP_COMPUTE_VERTS: Callee = Callee {
        addr: 0x0034_bca0,
        f: ee::s11::cFlagManager_GroupComputeVerts,
    };

    pub const MULTI_SPLINE_MODIFIER_DEBUG_DRAW_PATH: Callee = Callee {
        addr: 0x0034_5430,
        f: ee::s11::MultiSplineModifier_DebugDrawPath,
    };

    /// `Render2D_TransformPoint(Vec4 *out, const Vec2 *p, const Mat3 *m)`.
    pub(crate) const RENDER2D_TRANSFORM_POINT: Callee = Callee {
        addr: 0x0038_e0a8,
        f: ee::s12::Render2D_TransformPoint,
    };
}

// ---------------------------------------------------------------------------
// VfxScreenTint_Update (0x390c60).

/// The screen-tint animation state (`gp` globals, `D_004A46xx`).
pub(crate) mod tint {}

// ---------------------------------------------------------------------------
// PS2 graphics manager (colour filter)

// ---------------------------------------------------------------------------
// Screen tint

// ---------------------------------------------------------------------------
// SprStream_Download.

// ---------------------------------------------------------------------------
// DMA.

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `a + off`, 32-bit wrap.
#[inline(always)]
pub(crate) fn off(a: u32, o: u32) -> u32 {
    a.wrapping_add(o)
}

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gp(c: &Cpu, o: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(o as u32)
}

/// Loads and stores as methods: a method's receiver borrow is two-phased, so
/// an argument may read `c.g` as the original's address arithmetic does.
pub(crate) trait Oc49Mem {
    fn ldw(&mut self, a: u32) -> u64;
    fn ldh(&mut self, a: u32) -> u64;
    fn stw(&mut self, a: u32, v: u64);
}

impl Oc49Mem for Cpu {
    #[inline(always)]
    fn ldw(&mut self, a: u32) -> u64 {
        Addr(a).lw(self)
    }
    #[inline(always)]
    fn ldh(&mut self, a: u32) -> u64 {
        Addr(a).lh(self)
    }
    #[inline(always)]
    fn stw(&mut self, a: u32, v: u64) {
        Addr(a).sw(self, v);
    }
}

/// `addu`: 32-bit add, sign-extended into the 64-bit register.
#[inline(always)]
pub(crate) fn addu(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

// ---------------------------------------------------------------------------
// DMA.

/// `gp_2 + off` (a gp_2-relative global) as a guest address.
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Texture swizzling.

// ---------------------------------------------------------------------------
// VU0 microcode upload.

// ---------------------------------------------------------------------------
// Font.

/// `Font* Font_ctor(Font* self, char* name, int flags)` (0x3915e8): set the
/// default UV transforms and colours, then load the font.
pub fn font_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 54;
        c.g[SP][0] = sx(r32(c, SP).wrapping_sub(0x40));
        c.g[AT][0] = 0x3f800000;
        c.mtc1(1, 0);
        c.sq(S0, p(r32(c, SP), 0x30));
        c.sw(r32(c, SP), 0);
        c.g[S0][0] = c.g[A0][0];
        Addr(p(r32(c, SP), 4)).sw(c, 0);
        c.sd(p(r32(c, SP), 0x20), c.g[RA][0]);
        Addr(p(r32(c, S0), 8)).sw(c, 0);
        c.ldl(2, p(r32(c, SP), 7));
        c.ldr(2, r32(c, SP));
        c.sdl(2, p(r32(c, S0), 0x2f));
        c.sdr(2, p(r32(c, S0), 0x28));
        c.swc1(0, r32(c, SP));
        c.swc1(0, p(r32(c, SP), 4));
        c.ldl(2, p(r32(c, SP), 7));
        c.ldr(2, r32(c, SP));
        c.sdl(2, p(r32(c, S0), 0x37));
        c.sdr(2, p(r32(c, S0), 0x30));
        c.swc1(0, p(r32(c, SP), 0x10));
        c.swc1(0, p(r32(c, SP), 0x14));
        c.swc1(0, p(r32(c, SP), 0x18));
        c.swc1(0, p(r32(c, SP), 0x1c));
        c.ldl(2, p(r32(c, S0), 0x37));
        c.ldr(2, p(r32(c, S0), 0x30));
        c.sdl(2, p(r32(c, S0), 0x3f));
        c.sdr(2, p(r32(c, S0), 0x38));
        c.ldl(2, p(r32(c, SP), 0x17));
        c.ldr(2, p(r32(c, SP), 0x10));
        c.ldl(3, p(r32(c, SP), 0x1f));
        c.ldr(3, p(r32(c, SP), 0x18));
        c.sdl(2, p(r32(c, S0), 0x47));
        c.sdr(2, p(r32(c, S0), 0x40));
        c.sdl(3, p(r32(c, S0), 0x4f));
        c.sdr(3, p(r32(c, S0), 0x48));
        c.swc1(0, r32(c, SP));
        Addr(p(r32(c, SP), 4)).sw(c, 0);
        Addr(p(r32(c, SP), 8)).sw(c, 0);
        Addr(p(r32(c, SP), 0xc)).sw(c, 0);
        c.ldl(2, p(r32(c, SP), 7));
        c.ldr(2, r32(c, SP));
        c.ldl(3, p(r32(c, SP), 0xf));
        c.ldr(3, p(r32(c, SP), 8));
        c.sdl(2, p(r32(c, S0), 0x57));
        c.sdr(2, p(r32(c, S0), 0x50));
        c.sdl(3, p(r32(c, S0), 0x5f));
        c.sdr(3, p(r32(c, S0), 0x58));
        Addr(p(r32(c, S0), 0x64)).sb(c, 0);
        call_ptr(c, 0x0039_1708, 0x0039_16ac)?;
        c.g[V0][0] = c.g[S0][0];
        c.g[RA][0] = c.ld(p(r32(c, SP), 0x20));
        c.lq(S0, p(r32(c, SP), 0x30));
        let ra = r32(c, RA);
        c.g[SP][0] = sx(r32(c, SP).wrapping_add(0x40));
        c.pc = ra;
        Ok(())
    })
}

pub(crate) mod plants {}

// ---------------------------------------------------------------------------
// VfxPlants_Update (0x38ee78)

pub(crate) mod oc230_renderer {}

// ---------------------------------------------------------------------------
// VfxRenderToggles_Update (0x390c20)

// ---------------------------------------------------------------------------
// VfxVisualEffectsTest_Render (0x38f800)

// ---------------------------------------------------------------------------
// 0x00391480 Vu0_CopyOutputMem

// ---------------------------------------------------------------------------
// Vu0_LoadRegsAndCall (0x391418)

// ---------------------------------------------------------------------------
// 2D rendering

pub(crate) mod light_record {}

// ---------------------------------------------------------------------------
// The light manager (render/lightman.cpp, render/font.cpp).
//
// A LightMan is 0x14 bytes: the vtable at +0, the instance table (one word
// per light id) at +0x4, then the base id (+0x8), the next index (+0xc) and
// the table's capacity (+0x10).

// ---------------------------------------------------------------------------
// 2D quads

/// The renderer pointer (`gp+0x2a90`), the renderer's vtable pointer and the
/// vtable slot of its `DrawPrims(count, verts, 0)` method.
pub(crate) const RENDER2D_RENDERER: u32 = 0x2a90;

pub(crate) const RENDER2D_RENDERER_VPTR: u32 = 0x10d8;

pub(crate) const RENDER2D_DRAW_PRIMS: u32 = 0x238;

/// A quad vertex (0x30 bytes): texture coordinates (s, t, q) at +0, four
/// colour words (r, g, b, a) at +0x10, the position quadword (x, y, z, w) at
/// +0x20.
pub(crate) const RENDER2D_VERTEX_SIZE: u32 = 0x30;

pub(crate) const RENDER2D_VERTEX_S: u32 = 0x0;

pub(crate) const RENDER2D_VERTEX_T: u32 = 0x4;

pub(crate) const RENDER2D_VERTEX_POS: u32 = 0x20;

/// Rects are four floats `{x, y, w, h}` (texture rects `{u, v, du, dv}`):
/// each axis's extent sits 8 bytes after its origin.
pub(crate) const RENDER2D_RECT_X: u32 = 0x0;

pub(crate) const RENDER2D_RECT_Y: u32 = 0x4;

pub(crate) const RENDER2D_RECT_EXTENT: u32 = 0x8;

/// `1.0f`, the w of every position (and of the constant register).
pub(crate) const RENDER2D_ONE_BITS: u64 = 0x3f80_0000;

/// A rect corner: `x` or `x + w` across, `y` or `y + h` down.
#[derive(Clone, Copy)]
pub(crate) struct Render2dCorner {
    pub(crate) right: bool,
    pub(crate) bottom: bool,
}

pub(crate) const RENDER2D_TOP_LEFT: Render2dCorner = Render2dCorner {
    right: false,
    bottom: false,
};

pub(crate) const RENDER2D_TOP_RIGHT: Render2dCorner = Render2dCorner {
    right: true,
    bottom: false,
};

pub(crate) const RENDER2D_BOTTOM_LEFT: Render2dCorner = Render2dCorner {
    right: false,
    bottom: true,
};

pub(crate) const RENDER2D_BOTTOM_RIGHT: Render2dCorner = Render2dCorner {
    right: true,
    bottom: true,
};

/// The position corners in the order every quad helper stores them.
pub(crate) const RENDER2D_POS_CORNERS: [Render2dCorner; 4] = [
    RENDER2D_TOP_LEFT,
    RENDER2D_TOP_RIGHT,
    RENDER2D_BOTTOM_LEFT,
    RENDER2D_BOTTOM_RIGHT,
];

/// How a quad helper fills its four vertices.
pub(crate) struct Render2dQuadLayout {
    /// The vertex (0..3) that takes each of [`RENDER2D_POS_CORNERS`].
    pub(crate) pos_vertex: [u32; 4],
    /// Textured quads: the texture-rect corner that gives that same vertex
    /// its (s, t).
    pub(crate) uv_corner: Option<[Render2dCorner; 4]>,
}

/// Vertex 0..3 = top-left, top-right, bottom-left, bottom-right.
pub(crate) const RENDER2D_LAYOUT_PLAIN: Render2dQuadLayout = Render2dQuadLayout {
    pos_vertex: [0, 1, 2, 3],
    uv_corner: None,
};

/// The positions turned a quarter: vertex 0..3 = bottom-left, top-left,
/// bottom-right, top-right.
pub(crate) const RENDER2D_LAYOUT_ROT90: Render2dQuadLayout = Render2dQuadLayout {
    pos_vertex: [1, 3, 0, 2],
    uv_corner: None,
};

/// Textured, positions as [`RENDER2D_LAYOUT_PLAIN`]: vertex 0..3 take the
/// texture rect's top-left, top-right, bottom-left, bottom-right corner.
pub(crate) const RENDER2D_LAYOUT_UV: Render2dQuadLayout = Render2dQuadLayout {
    pos_vertex: [0, 1, 2, 3],
    uv_corner: Some([
        RENDER2D_TOP_LEFT,
        RENDER2D_TOP_RIGHT,
        RENDER2D_BOTTOM_LEFT,
        RENDER2D_BOTTOM_RIGHT,
    ]),
};

/// Textured with the texture turned a quarter: vertex 0..3 take the texture
/// rect's top-right, bottom-right, top-left, bottom-left corner.
pub(crate) const RENDER2D_LAYOUT_UV_ROT90: Render2dQuadLayout = Render2dQuadLayout {
    pos_vertex: [0, 1, 2, 3],
    uv_corner: Some([
        RENDER2D_TOP_RIGHT,
        RENDER2D_BOTTOM_RIGHT,
        RENDER2D_TOP_LEFT,
        RENDER2D_BOTTOM_LEFT,
    ]),
};

/// One rect corner of `rect` along one axis: `rect[origin]`, plus the extent
/// on the far side. Returns the coordinate and the extent (0 when unread).
pub(crate) fn render2d_rect_axis(
    c: &mut Cpu,
    rect: Addr,
    origin: u32,
    far: bool,
) -> (FpuF32, FpuF32) {
    let start = rect.off(origin).read_fpu(c);
    if far {
        let extent = rect.off(origin + RENDER2D_RECT_EXTENT).read_fpu(c);
        (start + extent, extent)
    } else {
        (start, FpuF32::ZERO)
    }
}

/// `*pos = Vec4(x, y, 0, 1)`: the vector is built in the scratch quadword at
/// `0(sp)` and copied through `v0` (`lq`/`sq`).
pub(crate) fn render2d_put_position(c: &mut Cpu, pos: Addr, x: FpuF32, y: FpuF32) {
    let scratch = Addr(sp(c));
    scratch.write_fpu(c, x);
    scratch.off(0x4).write_fpu(c, y);
    scratch.off(0x8).sw(c, 0);
    scratch.off(0xc).write_fpu(c, FpuF32::ONE);
    c.lq(V0, scratch.0);
    c.sq(V0, pos.0);
}

/// Fill the positions (and, for textured layouts, the texture coordinates)
/// of the four vertices at `verts` from `rect` (and `uv_rect`).
pub(crate) fn render2d_fill_quad(
    c: &mut Cpu,
    verts: Addr,
    rect: Addr,
    uv_rect: Addr,
    layout: &Render2dQuadLayout,
) {
    // f0..f3 as the compiled code leaves them: the last vertex's y and x
    // (untextured) or its t and the dv added to it (textured, both layouts
    // end on a bottom texture corner), then the w and h of the last
    // (bottom-right) position.
    let mut f0 = FpuF32::ZERO;
    let mut f1 = FpuF32::ZERO;
    let mut width = FpuF32::ZERO;
    let mut height = FpuF32::ZERO;
    for (k, corner) in RENDER2D_POS_CORNERS.iter().enumerate() {
        let vertex = verts.off(RENDER2D_VERTEX_SIZE * layout.pos_vertex[k]);
        let (x, w) = render2d_rect_axis(c, rect, RENDER2D_RECT_X, corner.right);
        let (y, h) = render2d_rect_axis(c, rect, RENDER2D_RECT_Y, corner.bottom);
        render2d_put_position(c, vertex.off(RENDER2D_VERTEX_POS), x, y);
        (f0, f1, width, height) = (y, x, w, h);
        if let Some(uv_corner) = layout.uv_corner {
            // s is stored before t is read (the two rects may overlap).
            let (s, _) = render2d_rect_axis(c, uv_rect, RENDER2D_RECT_X, uv_corner[k].right);
            vertex.off(RENDER2D_VERTEX_S).write_fpu(c, s);
            let (t, dv) = render2d_rect_axis(c, uv_rect, RENDER2D_RECT_Y, uv_corner[k].bottom);
            vertex.off(RENDER2D_VERTEX_T).write_fpu(c, t);
            (f0, f1) = (t, dv);
        }
    }
    c.f[0] = f0.0;
    c.f[1] = f1.0;
    c.f[2] = width.0;
    c.f[3] = height.0;
    // Untextured quads keep the 1.0 they build positions with in f4
    // (textured ones in f3, overwritten by h).
    if layout.uv_corner.is_none() {
        c.f[4] = FpuF32::ONE.0;
    }
}

/// `renderer->DrawPrims(4, verts, 0)` through the renderer at `gp+0x2a90`,
/// leaving the renderer, its vtable and the method in the given registers
/// (the caller has set `a1`..`a3`).
pub(crate) fn render2d_draw_prims(
    c: &mut Cpu,
    renderer_reg: usize,
    vtable_reg: usize,
    method_reg: usize,
    ret_to: u32,
) -> Flow {
    let renderer = Addr(r32(c, GP)).off(RENDER2D_RENDERER).lw(c);
    c.g[renderer_reg][0] = renderer;
    let vtable = Addr(renderer as u32).off(RENDER2D_RENDERER_VPTR).lw(c);
    c.g[vtable_reg][0] = vtable;
    let method = VSlot::read(c, vtable, RENDER2D_DRAW_PRIMS);
    c.g[method_reg][0] = method.func;
    c.g[A0][0] = method.this(c.g[renderer_reg][0]);
    call_ptr(c, method.func as u32, ret_to)
}

/// The transformed quads (`verts` in a1, the rect in a2, the texture rect of
/// a textured quad in a3, the matrix in `matrix_reg`): fill the vertices,
/// transform the four positions in place with `Render2D_TransformPoint`
/// (through the scratch quadword at `0(sp)`), then draw them. `rets`: the
/// return addresses of the four transforms and of the draw call.
pub(crate) fn render2d_draw_rect_quad_xform(
    c: &mut Cpu,
    layout: &Render2dQuadLayout,
    cycles: u64,
    matrix_reg: usize,
    rets: &[u32; 5],
) {
    guest(c, |c| {
        c.cycles += cycles;
        let frame = Frame::open(c, 0x70);
        c.g[V1][0] = c.g[A2][0];
        frame.save(c, S0, 0x60);
        frame.save(c, S1, 0x50);
        frame.save(c, S2, 0x40);
        frame.save(c, S3, 0x30);
        frame.save(c, S4, 0x20);
        frame.save_ra(c, 0x10);
        // s0 = verts, s1 = the matrix, s2..s4 = the positions of vertices 1..3.
        c.g[S0][0] = c.g[A1][0];
        c.g[S1][0] = c.g[matrix_reg][0];
        c.g[S2][0] = crate::abi::addu(c.g[S0][0], 0x50);
        c.g[S3][0] = crate::abi::addu(c.g[S0][0], 0x80);
        c.g[S4][0] = crate::abi::addu(c.g[S0][0], 0xb0);
        c.g[AT][0] = RENDER2D_ONE_BITS;
        let verts = Addr(r32(c, S0));
        let rect = Addr(r32(c, V1));
        let uv_rect = Addr(r32(c, A3));
        render2d_fill_quad(c, verts, rect, uv_rect, layout);
        for (i, &ret_to) in rets[..4].iter().enumerate() {
            let point = match i {
                0 => crate::abi::addu(c.g[S0][0], RENDER2D_VERTEX_POS as u64),
                1 => c.g[S2][0],
                2 => c.g[S3][0],
                _ => c.g[S4][0],
            };
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = point;
            c.g[A2][0] = c.g[S1][0];
            callee::RENDER2D_TRANSFORM_POINT.call(c, ret_to)?;
            c.lq(V0, sp(c));
            let pos =
                r32(c, S0).wrapping_add(RENDER2D_VERTEX_SIZE * i as u32 + RENDER2D_VERTEX_POS);
            c.sq(V0, pos);
        }
        c.g[A2][0] = c.g[S0][0];
        c.g[A1][0] = 4;
        c.g[A3][0] = 0;
        render2d_draw_prims(c, T0, V0, V1, rets[4])?;
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore(c, S4, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `void Render2D_DrawQuadXform(void *ctx, QuadVertex v[4], const float
/// rect[4], const Mat3 *m)` (0x38e2e8): [`render2d_draw_quad`] with each
/// corner position transformed by the 3x3 row-vector matrix `m` before the
/// draw.
pub fn render2d_draw_quad_xform(c: &mut Cpu) {
    render2d_draw_rect_quad_xform(
        c,
        &RENDER2D_LAYOUT_PLAIN,
        96,
        A3,
        &[
            0x0038_e3d4,
            0x0038_e3ec,
            0x0038_e404,
            0x0038_e41c,
            0x0038_e448,
        ],
    );
}

/// `void Render2D_DrawQuadRot90Xform(void *ctx, QuadVertex v[4], const float
/// rect[4], const Mat3 *m)` (0x38e468): [`render2d_draw_quad_rot90`] with
/// each position transformed by `m` before the draw.
pub fn render2d_draw_quad_rot90_xform(c: &mut Cpu) {
    render2d_draw_rect_quad_xform(
        c,
        &RENDER2D_LAYOUT_ROT90,
        96,
        A3,
        &[
            0x0038_e554,
            0x0038_e56c,
            0x0038_e584,
            0x0038_e59c,
            0x0038_e5c8,
        ],
    );
}

/// `void Render2D_DrawQuadUVXform(void *ctx, QuadVertex v[4], const float
/// rect[4], const float uv[4], const Mat3 *m)` (0x38e880):
/// [`render2d_draw_quad_uv`] with each position transformed by `m` (in t0)
/// before the draw.
pub fn render2d_draw_quad_uv_xform(c: &mut Cpu) {
    render2d_draw_rect_quad_xform(
        c,
        &RENDER2D_LAYOUT_UV,
        120,
        T0,
        &[
            0x0038_e9cc,
            0x0038_e9e4,
            0x0038_e9fc,
            0x0038_ea14,
            0x0038_ea40,
        ],
    );
}

/// `void Render2D_DrawQuadUVRot90Xform(void *ctx, QuadVertex v[4], const
/// float rect[4], const float uv[4], const Mat3 *m)` (0x38ea60):
/// [`render2d_draw_quad_uv_rot90`] with each position transformed by `m` (in
/// t0) before the draw.
pub fn render2d_draw_quad_uv_rot90_xform(c: &mut Cpu) {
    render2d_draw_rect_quad_xform(
        c,
        &RENDER2D_LAYOUT_UV_ROT90,
        119,
        T0,
        &[
            0x0038_eba8,
            0x0038_ebc0,
            0x0038_ebd8,
            0x0038_ebf0,
            0x0038_ec1c,
        ],
    );
}

/// `int TexMan_SwizzleT4Page(TexMan* self, int w, int h, uchar* src, uchar* dst)`
/// (0x0038f9c0): swizzles one 4-bit texture page: builds the block x/y maps from
/// the id table at 0x44c060, then for each 32x16 block copies the 16 source rows
/// into a block buffer, runs `TexMan_SwizzleT4Block` and copies the 8 output rows to
/// the page. Returns 0.
pub fn tex_man_swizzle_t4_page(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 28;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x3d0));
        c.g[T1][0] = 0u64;
        c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x200));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x310), c.g[V0][0]);
        c.g[T3][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1f));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x370));
        c.g[V0][0] = 0x450000;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x308), c.g[T0][0]);
        c.g[T5][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x3fa0));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x3c0));
        c.g[T0][0] = 0u64;
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x3b0));
        c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x3a0));
        c.g[T2][0] = sx((c.g[A2][0] as u32).wrapping_add(0xf));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x390));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x380));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x360));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x350));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x340));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x330), c.g[RA][0]);
        c.g[T4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x310));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x300), c.g[A0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x304), c.g[A3][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x30c), c.g[V1][0]);
        c.g[V0][0] = sx((c.g[T1][0] as u32) << 2);
        'l_38fa30: loop {
            c.cycles += 4;
            c.g[A3][0] = 0u64;
            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T5][0] as u32));
            c.g[S2][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
            'l_38fa40: loop {
                c.cycles += 11;
                c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.sw(c.g[V1][0] as u32, c.g[A3][0]);
                c.g[V0][0] = sx((c.g[T4][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                c.g[V1][0] = ((c.g[A3][0] as i64) < 8i64) as u64;
                let t = c.g[V1][0] != 0u64;
                c.sw(c.g[V0][0] as u32, c.g[T0][0]);
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x0038fa40);
                    }
                    continue 'l_38fa40;
                } else {
                    c.cycles += 4;
                    c.g[T0][0] = c.g[S2][0];
                    c.g[V0][0] = ((c.g[T0][0] as i64) < 4i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[T1][0] as u32) << 2);
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0038fa30);
                        }
                        continue 'l_38fa30;
                    } else {
                        'b_38fc10: {
                            c.cycles += 17;
                            c.g[V0][0] = 0xffffffffffffffff;
                            c.g[A0][0] = c.g[S5][0];
                            c.g[V1][0] = ((c.g[V0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                            if c.g[V1][0] != 0 {
                                c.g[T2][0] = c.g[A2][0];
                            }
                            if c.g[V0][0] != 0 {
                                c.g[T3][0] = c.g[A1][0];
                            }
                            c.g[FP][0] = sx(((c.g[T2][0] as u32) as i32 >> 4) as u32);
                            c.g[S4][0] = sx(((c.g[T3][0] as u32) as i32 >> 5) as u32);
                            c.g[A1][0] = 0u64;
                            c.g[RA][0] = sx(0x0038faa8);
                            c.g[A2][0] = 0x100;
                            call_ptr(c, 0x00416210, 0x0038faa8)?;
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30c));
                            c.g[A1][0] = 0u64;
                            c.g[RA][0] = sx(0x0038fab8);
                            c.g[A2][0] = 0x100;
                            call_ptr(c, 0x00416210, 0x0038fab8)?;
                            let t = (c.g[FP][0] as i64) <= 0;
                            c.g[T0][0] = 0u64;
                            if t {
                                break 'b_38fc10;
                            } else {
                                c.cycles += 2;
                                c.g[A3][0] = 0u64;
                                'l_38fac8: loop {
                                    'b_38fc00: {
                                        c.cycles += 2;
                                        let t = (c.g[S4][0] as i64) <= 0;
                                        c.g[S2][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                        if t {
                                            break 'b_38fc00;
                                        } else {
                                            c.cycles += 10;
                                            c.g[V1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x304));
                                            c.mult(0, 23, 8, 20);
                                            c.g[V0][0] = sx((c.g[T0][0] as u32) << 4);
                                            c.g[A0][0] = 0x450000;
                                            c.lo[0] = c.g[V1][0];
                                            c.g[S1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x30c));
                                            c.g[V1][0] = 0x40;
                                            c.g[T0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_sub(0x4020));
                                            c.madd(0, 22, 2, 3);
                                            c.g[V0][0] =
                                                sx((c.g[S7][0] as u32)
                                                    .wrapping_add(c.g[A3][0] as u32));
                                            'l_38faf8: loop {
                                                c.cycles += 8;
                                                c.g[V1][0] = sx((c.g[A3][0] as u32) << 4);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                c.g[A0][0] = sx((c.g[S6][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[T0][0] as u32));
                                                c.g[S3][0] =
                                                    sx((c.g[A3][0] as u32).wrapping_add(0x1));
                                                c.g[S0][0] = c.lw(c.g[V0][0] as u32);
                                                c.g[A2][0] = 0xf;
                                                c.g[V0][0] = c.g[S5][0];
                                                'l_38fb18: loop {
                                                    c.cycles += 12;
                                                    c.ldl(5, (c.g[A0][0] as u32).wrapping_add(0x7));
                                                    c.ldr(5, c.g[A0][0] as u32);
                                                    c.ldl(7, (c.g[A0][0] as u32).wrapping_add(0xf));
                                                    c.ldr(7, (c.g[A0][0] as u32).wrapping_add(0x8));
                                                    c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x7));
                                                    c.sdr(5, c.g[V0][0] as u32);
                                                    c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0xf));
                                                    c.g[A2][0] =
                                                        sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                                                    c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x8));
                                                    c.g[V0][0] =
                                                        sx((c.g[V0][0] as u32).wrapping_add(0x10));
                                                    let t = (c.g[A2][0] as i64) >= 0;
                                                    c.g[A0][0] =
                                                        sx((c.g[A0][0] as u32).wrapping_add(0x40));
                                                    if t {
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x0038fb18);
                                                        }
                                                        continue 'l_38fb18;
                                                    } else {
                                                        c.cycles += 22;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x300));
                                                        c.g[A1][0] = c.g[S5][0];
                                                        c.g[A2][0] = c.g[S1][0];
                                                        c.g[RA][0] = sx(0x0038fb5c);
                                                        c.sq(
                                                            8,
                                                            (c.g[SP][0] as u32).wrapping_add(0x320),
                                                        );
                                                        Callee {
                                                            addr: 0x0038f820,
                                                            f: ee::s12::TexMan_SwizzleT4Block,
                                                        }
                                                        .call(c, 0x0038fb5c)?;
                                                        c.g[A1][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x310));
                                                        c.g[V1][0] = sx((c.g[S0][0] as u32) << 2);
                                                        c.lq(
                                                            8,
                                                            (c.g[SP][0] as u32).wrapping_add(0x320),
                                                        );
                                                        c.g[A3][0] = c.g[S1][0];
                                                        c.g[A0][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_add(c.g[V1][0] as u32));
                                                        c.g[A2][0] = 0x7;
                                                        c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                                                        c.g[A1][0] = sx((c.g[SP][0] as u32)
                                                            .wrapping_add(c.g[V1][0] as u32));
                                                        c.g[A0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x308));
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                                        c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                                                        c.lo[0] = c.g[A0][0];
                                                        c.g[A0][0] = 0x100;
                                                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                                                        c.madd(0, 2, 2, 4);
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(c.g[V1][0] as u32));
                                                        'l_38fba0: loop {
                                                            c.cycles += 20;
                                                            c.ldl(
                                                                5,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.ldr(5, c.g[A3][0] as u32);
                                                            c.ldl(
                                                                9,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.ldr(
                                                                9,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.ldl(
                                                                3,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x17),
                                                            );
                                                            c.ldr(
                                                                3,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.ldl(
                                                                4,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x1f),
                                                            );
                                                            c.ldr(
                                                                4,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x18),
                                                            );
                                                            c.sdl(
                                                                5,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.sdr(5, c.g[V0][0] as u32);
                                                            c.sdl(
                                                                9,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.sdr(
                                                                9,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.sdl(
                                                                3,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x17),
                                                            );
                                                            c.sdr(
                                                                3,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.sdl(
                                                                4,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x1f),
                                                            );
                                                            c.g[A2][0] = sx((c.g[A2][0] as u32)
                                                                .wrapping_sub(0x1));
                                                            c.sdr(
                                                                4,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x18),
                                                            );
                                                            c.g[A3][0] = sx((c.g[A3][0] as u32)
                                                                .wrapping_add(0x20));
                                                            let t = (c.g[A2][0] as i64) >= 0;
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x100));
                                                            if t {
                                                                if event_due(c) {
                                                                    deliver_event_here(
                                                                        c, 0x0038fba0,
                                                                    );
                                                                }
                                                                continue 'l_38fba0;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.g[A3][0] = c.g[S3][0];
                                                                c.g[V0][0] = ((c.g[A3][0] as i64)
                                                                    < (c.g[S4][0] as i64))
                                                                    as u64;
                                                                let t = c.g[V0][0] != 0u64;
                                                                c.g[V0][0] = sx((c.g[S7][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[A3][0] as u32,
                                                                    ));
                                                                if t {
                                                                    if event_due(c) {
                                                                        deliver_event_here(
                                                                            c, 0x0038faf8,
                                                                        );
                                                                    }
                                                                    continue 'l_38faf8;
                                                                } else {
                                                                    break 'b_38fc00;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[T0][0] = c.g[S2][0];
                                    c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[FP][0] as i64)) as u64;
                                    if c.g[V0][0] != 0u64 {
                                        c.g[A3][0] = 0u64;
                                        if event_due(c) {
                                            deliver_event_here(c, 0x0038fac8);
                                        }
                                        continue 'l_38fac8;
                                    } else {
                                        break 'b_38fc10;
                                    }
                                }
                            }
                        }
                        c.cycles += 13;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x3c0));
                        c.g[V0][0] = 0u64;
                        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x3b0));
                        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x3a0));
                        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x390));
                        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x380));
                        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x370));
                        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x360));
                        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x350));
                        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x340));
                        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x330));
                        let t = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3d0));
                        c.pc = t;
                        return Ok(());
                    }
                }
            }
        }
    });
}

/// `int TexMan_SwizzleT8Page(TexMan* self, int w, int h, uchar* src, uchar* dst)`
/// (0x0038fc48): the 8-bit twin of `TexMan_SwizzleT4Page` (16x16 blocks, source
/// pitch 0x80, id table 0x44c160, `TexMan_SwizzleT8Block`). Returns 0.
pub fn tex_man_swizzle_t8_page(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 28;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x3d0));
        c.g[T1][0] = 0u64;
        c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x200));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x310), c.g[V0][0]);
        c.g[T2][0] = sx((c.g[A1][0] as u32).wrapping_add(0xf));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x370));
        c.g[V0][0] = 0x450000;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x308), c.g[T0][0]);
        c.g[T5][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x3ea0));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x3c0));
        c.g[T0][0] = 0u64;
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x3b0));
        c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x3a0));
        c.g[T3][0] = sx((c.g[A2][0] as u32).wrapping_add(0xf));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x390));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x380));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x360));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x350));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x340));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x330), c.g[RA][0]);
        c.g[T4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x310));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x300), c.g[A0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x304), c.g[A3][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x30c), c.g[V1][0]);
        c.g[V0][0] = sx((c.g[T1][0] as u32) << 2);
        'l_38fcb8: loop {
            c.cycles += 4;
            c.g[A3][0] = 0u64;
            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T5][0] as u32));
            c.g[S2][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
            'l_38fcc8: loop {
                c.cycles += 11;
                c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.sw(c.g[V1][0] as u32, c.g[A3][0]);
                c.g[V0][0] = sx((c.g[T4][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                c.g[V1][0] = ((c.g[A3][0] as i64) < 8i64) as u64;
                let t = c.g[V1][0] != 0u64;
                c.sw(c.g[V0][0] as u32, c.g[T0][0]);
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x0038fcc8);
                    }
                    continue 'l_38fcc8;
                } else {
                    c.cycles += 4;
                    c.g[T0][0] = c.g[S2][0];
                    c.g[V0][0] = ((c.g[T0][0] as i64) < 4i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[T1][0] as u32) << 2);
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0038fcb8);
                        }
                        continue 'l_38fcb8;
                    } else {
                        'b_38fe98: {
                            c.cycles += 17;
                            c.g[V0][0] = 0xffffffffffffffff;
                            c.g[A0][0] = c.g[S5][0];
                            c.g[V1][0] = ((c.g[V0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                            if c.g[V1][0] != 0 {
                                c.g[T3][0] = c.g[A2][0];
                            }
                            if c.g[V0][0] != 0 {
                                c.g[T2][0] = c.g[A1][0];
                            }
                            c.g[FP][0] = sx(((c.g[T3][0] as u32) as i32 >> 4) as u32);
                            c.g[S4][0] = sx(((c.g[T2][0] as u32) as i32 >> 4) as u32);
                            c.g[A1][0] = 0u64;
                            c.g[RA][0] = sx(0x0038fd30);
                            c.g[A2][0] = 0x100;
                            call_ptr(c, 0x00416210, 0x0038fd30)?;
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30c));
                            c.g[A1][0] = 0u64;
                            c.g[RA][0] = sx(0x0038fd40);
                            c.g[A2][0] = 0x100;
                            call_ptr(c, 0x00416210, 0x0038fd40)?;
                            let t = (c.g[FP][0] as i64) <= 0;
                            c.g[T0][0] = 0u64;
                            if t {
                                break 'b_38fe98;
                            } else {
                                c.cycles += 2;
                                c.g[A3][0] = 0u64;
                                'l_38fd50: loop {
                                    'b_38fe88: {
                                        c.cycles += 2;
                                        let t = (c.g[S4][0] as i64) <= 0;
                                        c.g[S2][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                        if t {
                                            break 'b_38fe88;
                                        } else {
                                            c.cycles += 10;
                                            c.g[V1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x304));
                                            c.mult(0, 23, 8, 20);
                                            c.g[V0][0] = sx((c.g[T0][0] as u32) << 4);
                                            c.g[A0][0] = 0x450000;
                                            c.lo[0] = c.g[V1][0];
                                            c.g[S1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x30c));
                                            c.g[V1][0] = 0x80;
                                            c.g[T0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_sub(0x3f20));
                                            c.madd(0, 22, 2, 3);
                                            c.g[V0][0] =
                                                sx((c.g[S7][0] as u32)
                                                    .wrapping_add(c.g[A3][0] as u32));
                                            'l_38fd80: loop {
                                                c.cycles += 8;
                                                c.g[V1][0] = sx((c.g[A3][0] as u32) << 4);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                c.g[A0][0] = sx((c.g[S6][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[T0][0] as u32));
                                                c.g[S3][0] =
                                                    sx((c.g[A3][0] as u32).wrapping_add(0x1));
                                                c.g[S0][0] = c.lw(c.g[V0][0] as u32);
                                                c.g[A2][0] = 0xf;
                                                c.g[V0][0] = c.g[S5][0];
                                                'l_38fda0: loop {
                                                    c.cycles += 12;
                                                    c.ldl(5, (c.g[A0][0] as u32).wrapping_add(0x7));
                                                    c.ldr(5, c.g[A0][0] as u32);
                                                    c.ldl(7, (c.g[A0][0] as u32).wrapping_add(0xf));
                                                    c.ldr(7, (c.g[A0][0] as u32).wrapping_add(0x8));
                                                    c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x7));
                                                    c.sdr(5, c.g[V0][0] as u32);
                                                    c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0xf));
                                                    c.g[A2][0] =
                                                        sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                                                    c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x8));
                                                    c.g[V0][0] =
                                                        sx((c.g[V0][0] as u32).wrapping_add(0x10));
                                                    let t = (c.g[A2][0] as i64) >= 0;
                                                    c.g[A0][0] =
                                                        sx((c.g[A0][0] as u32).wrapping_add(0x80));
                                                    if t {
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x0038fda0);
                                                        }
                                                        continue 'l_38fda0;
                                                    } else {
                                                        c.cycles += 22;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x300));
                                                        c.g[A1][0] = c.g[S5][0];
                                                        c.g[A2][0] = c.g[S1][0];
                                                        c.g[RA][0] = sx(0x0038fde4);
                                                        c.sq(
                                                            8,
                                                            (c.g[SP][0] as u32).wrapping_add(0x320),
                                                        );
                                                        Callee {
                                                            addr: 0x0038f930,
                                                            f: ee::s12::TexMan_SwizzleT8Block,
                                                        }
                                                        .call(c, 0x0038fde4)?;
                                                        c.g[A1][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x310));
                                                        c.g[V1][0] = sx((c.g[S0][0] as u32) << 2);
                                                        c.lq(
                                                            8,
                                                            (c.g[SP][0] as u32).wrapping_add(0x320),
                                                        );
                                                        c.g[A3][0] = c.g[S1][0];
                                                        c.g[A0][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_add(c.g[V1][0] as u32));
                                                        c.g[A2][0] = 0x7;
                                                        c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                                                        c.g[A1][0] = sx((c.g[SP][0] as u32)
                                                            .wrapping_add(c.g[V1][0] as u32));
                                                        c.g[A0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x308));
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                                        c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                                                        c.lo[0] = c.g[A0][0];
                                                        c.g[A0][0] = 0x100;
                                                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                                                        c.madd(0, 2, 2, 4);
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(c.g[V1][0] as u32));
                                                        'l_38fe28: loop {
                                                            c.cycles += 20;
                                                            c.ldl(
                                                                5,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.ldr(5, c.g[A3][0] as u32);
                                                            c.ldl(
                                                                9,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.ldr(
                                                                9,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.ldl(
                                                                3,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x17),
                                                            );
                                                            c.ldr(
                                                                3,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.ldl(
                                                                4,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x1f),
                                                            );
                                                            c.ldr(
                                                                4,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x18),
                                                            );
                                                            c.sdl(
                                                                5,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.sdr(5, c.g[V0][0] as u32);
                                                            c.sdl(
                                                                9,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.sdr(
                                                                9,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.sdl(
                                                                3,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x17),
                                                            );
                                                            c.sdr(
                                                                3,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.sdl(
                                                                4,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x1f),
                                                            );
                                                            c.g[A2][0] = sx((c.g[A2][0] as u32)
                                                                .wrapping_sub(0x1));
                                                            c.sdr(
                                                                4,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x18),
                                                            );
                                                            c.g[A3][0] = sx((c.g[A3][0] as u32)
                                                                .wrapping_add(0x20));
                                                            let t = (c.g[A2][0] as i64) >= 0;
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x100));
                                                            if t {
                                                                if event_due(c) {
                                                                    deliver_event_here(
                                                                        c, 0x0038fe28,
                                                                    );
                                                                }
                                                                continue 'l_38fe28;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.g[A3][0] = c.g[S3][0];
                                                                c.g[V0][0] = ((c.g[A3][0] as i64)
                                                                    < (c.g[S4][0] as i64))
                                                                    as u64;
                                                                let t = c.g[V0][0] != 0u64;
                                                                c.g[V0][0] = sx((c.g[S7][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[A3][0] as u32,
                                                                    ));
                                                                if t {
                                                                    if event_due(c) {
                                                                        deliver_event_here(
                                                                            c, 0x0038fd80,
                                                                        );
                                                                    }
                                                                    continue 'l_38fd80;
                                                                } else {
                                                                    break 'b_38fe88;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[T0][0] = c.g[S2][0];
                                    c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[FP][0] as i64)) as u64;
                                    if c.g[V0][0] != 0u64 {
                                        c.g[A3][0] = 0u64;
                                        if event_due(c) {
                                            deliver_event_here(c, 0x0038fd50);
                                        }
                                        continue 'l_38fd50;
                                    } else {
                                        break 'b_38fe98;
                                    }
                                }
                            }
                        }
                        c.cycles += 13;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x3c0));
                        c.g[V0][0] = 0u64;
                        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x3b0));
                        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x3a0));
                        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x390));
                        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x380));
                        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x370));
                        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x360));
                        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x350));
                        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x340));
                        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x330));
                        let t = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3d0));
                        c.pc = t;
                        return Ok(());
                    }
                }
            }
        }
    });
}

/// `int TexMan_SwizzleT4(TexMan* self, int w, int h, uchar* src, uchar* dst)`
/// (0x0038fed0): swizzles a whole 4-bit texture: checks that `w` and `h` are
/// powers of two from 1024 down (else returns -1), clears two 8 KiB buffers, then for
/// every 128x128 tile copies its rows out of `src`, runs `TexMan_SwizzleT4Page` and
/// copies the result rows into `dst`. Returns 0.
pub fn tex_man_swizzle_t4(c: &mut Cpu) {
    guest(c, |c| {
        'b_38ff3c: {
            c.cycles += 19;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40d0));
            c.g[V0][0] = 0x400;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40c0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40b0));
            c.g[S0][0] = c.g[A1][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x4000), c.g[A0][0]);
            c.g[S1][0] = c.g[A2][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40a0));
            c.g[A0][0] = 0u64;
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x4090));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x4080));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x4070));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x4060));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x4050));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x4040));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x4030), c.g[RA][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x4004), c.g[A3][0]);
            let t = c.g[S0][0] == c.g[V0][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x4008), c.g[T0][0]);
            if t {
                break 'b_38ff3c;
            } else {
                c.cycles += 3;
                c.g[V1][0] = 0x400;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                'l_38ff28: loop {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 11i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] =
                        sx(((c.g[V1][0] as u32) as i32 >> ((c.g[A0][0] as u32) & 31)) as u32);
                    if t {
                        break 'b_38ff3c;
                    } else {
                        c.cycles += 2;
                        if c.g[S0][0] != c.g[V0][0] {
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                            if event_due(c) {
                                deliver_event_here(c, 0x0038ff28);
                            }
                            continue 'l_38ff28;
                        } else {
                            break 'b_38ff3c;
                        }
                    }
                }
            }
        }
        'b_390168: {
            'b_38ffa0: {
                'b_38ff98: {
                    c.cycles += 3;
                    c.g[V0][0] = 0xb;
                    let t = c.g[A0][0] == c.g[V0][0];
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        break 'b_38ff98;
                    } else {
                        'b_38ff8c: {
                            c.cycles += 10;
                            c.g[A1][0] = 0u64;
                            c.g[RA][0] = sx(0x0038ff54);
                            c.g[A2][0] = 0x2000;
                            call_ptr(c, 0x00416210, 0x0038ff54)?;
                            c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2000));
                            c.g[A1][0] = 0u64;
                            c.g[RA][0] = sx(0x0038ff64);
                            c.g[A2][0] = 0x2000;
                            call_ptr(c, 0x00416210, 0x0038ff64)?;
                            c.g[V0][0] = 0x400;
                            let t = c.g[S1][0] == c.g[V0][0];
                            c.g[A0][0] = 0u64;
                            if t {
                                break 'b_38ff8c;
                            } else {
                                c.cycles += 2;
                                c.g[V1][0] = 0x400;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                'l_38ff78: loop {
                                    c.cycles += 3;
                                    c.g[V0][0] = ((c.g[A0][0] as i64) < 11i64) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = sx(((c.g[V1][0] as u32) as i32
                                        >> ((c.g[A0][0] as u32) & 31))
                                        as u32);
                                    if t {
                                        break 'b_38ff8c;
                                    } else {
                                        c.cycles += 2;
                                        if c.g[S1][0] != c.g[V0][0] {
                                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                            if event_due(c) {
                                                deliver_event_here(c, 0x0038ff78);
                                            }
                                            continue 'l_38ff78;
                                        } else {
                                            break 'b_38ff8c;
                                        }
                                    }
                                }
                            }
                        }
                        c.cycles += 3;
                        c.g[V0][0] = 0xb;
                        let t = c.g[A0][0] != c.g[V0][0];
                        c.g[T0][0] = 0xffffffffffffffff;
                        if t {
                            break 'b_38ffa0;
                        } else {
                            break 'b_38ff98;
                        }
                    }
                }
                c.cycles += 2;
                let t = true;
                c.g[V0][0] = 0xffffffffffffffff;
                if t {
                    break 'b_390168;
                } else {
                    break 'b_38ffa0;
                }
            }
            'b_390008: {
                'b_38fffc: {
                    c.cycles += 14;
                    c.g[A2][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x7e));
                    c.g[A0][0] = ((c.g[T0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x7e));
                    c.g[A1][0] = ((c.g[T0][0] as i64) < (c.g[A3][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[A2][0];
                    }
                    if c.g[A1][0] != 0 {
                        c.g[V1][0] = c.g[A3][0];
                    }
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 7) as u32);
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 7) as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[FP][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    let t = c.g[V1][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x400c), c.g[V0][0]);
                    if t {
                        break 'b_38fffc;
                    } else {
                        c.cycles += 9;
                        c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x3));
                        c.g[V1][0] = sx((c.g[S0][0] as u32) >> 31);
                        if c.g[V0][0] != 0 {
                            c.g[A0][0] = c.g[S0][0];
                        }
                        c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.g[A0][0] = sx(((c.g[A0][0] as u32) as i32 >> 2) as u32);
                        c.g[S7][0] = sx(((c.g[V1][0] as u32) as i32 >> 1) as u32);
                        let t = true;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x4014), c.g[A0][0]);
                        if t {
                            break 'b_390008;
                        } else {
                            break 'b_38fffc;
                        }
                    }
                }
                c.cycles += 3;
                c.g[V0][0] = 0x20;
                c.g[S7][0] = 0x40;
                c.sw((c.g[SP][0] as u32).wrapping_add(0x4014), c.g[V0][0]);
                break 'b_390008;
            }
            'b_39002c: {
                'b_390024: {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x400c));
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = 0x80;
                    if t {
                        break 'b_390024;
                    } else {
                        c.cycles += 3;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x4010), c.g[S1][0]);
                        let t = true;
                        c.g[S5][0] = sx((c.g[S1][0] as u32) << 1);
                        if t {
                            break 'b_39002c;
                        } else {
                            break 'b_390024;
                        }
                    }
                }
                c.cycles += 2;
                c.g[S5][0] = 0x100;
                c.sw((c.g[SP][0] as u32).wrapping_add(0x4010), c.g[A1][0]);
                break 'b_39002c;
            }
            'b_390164: {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x400c));
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[A0][0] = 0u64;
                if t {
                    break 'b_390164;
                } else {
                    c.cycles += 8;
                    c.g[V0][0] = sx((c.g[FP][0] as u32) << 7);
                    c.g[V1][0] = sx((c.g[FP][0] as u32) << 5);
                    c.mult(0, 5, 23, 2);
                    c.mult(0, 0, 21, 3);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4018), c.g[A1][0]);
                    c.g[V0][0] = c.lo[0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4020), c.g[V0][0]);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    'l_390058: loop {
                        'b_390150: {
                            c.cycles += 3;
                            c.g[S3][0] = 0u64;
                            let t = (c.g[FP][0] as i64) <= 0;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x4028), c.g[V1][0]);
                            if t {
                                break 'b_390150;
                            } else {
                                c.cycles += 15;
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4008));
                                c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2000));
                                c.lo[0] = c.g[V0][0];
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4020));
                                c.madd(0, 0, 2, 4);
                                c.g[V0][0] = c.lo[0];
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x4024), c.g[V0][0]);
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4004));
                                c.lo[0] = c.g[V0][0];
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4018));
                                c.madd(0, 0, 2, 4);
                                c.g[V0][0] = c.lo[0];
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x401c), c.g[V0][0]);
                                c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                'l_3900a0: loop {
                                    'b_3900e8: {
                                        c.cycles += 7;
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x401c));
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x402c), c.g[V1][0]);
                                        c.g[S2][0] = c.g[SP][0];
                                        c.lo[0] = c.g[V0][0];
                                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4010));
                                        let t = (c.g[V1][0] as i64) <= 0;
                                        c.madd(0, 17, 23, 19);
                                        if t {
                                            break 'b_3900e8;
                                        } else {
                                            c.cycles += 3;
                                            c.mult(0, 20, 23, 30);
                                            c.g[S0][0] = c.g[V1][0];
                                            'l_3900c8: loop {
                                                c.cycles += 8;
                                                c.g[A0][0] = c.g[S2][0];
                                                c.g[A1][0] = c.g[S1][0];
                                                c.g[A2][0] = c.g[S7][0];
                                                c.g[RA][0] = sx(0x003900dc);
                                                c.g[S1][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[S4][0] as u32));
                                                call_ptr(c, 0x0041605c, 0x003900dc)?;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                                                let t = c.g[S0][0] != 0u64;
                                                c.g[S2][0] =
                                                    sx((c.g[S2][0] as u32).wrapping_add(0x40));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x003900c8);
                                                    }
                                                    continue 'l_3900c8;
                                                } else {
                                                    break 'b_3900e8;
                                                }
                                            }
                                        }
                                    }
                                    'b_390140: {
                                        c.cycles += 12;
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4000));
                                        c.g[A1][0] = 0x80;
                                        c.g[A2][0] = 0x80;
                                        c.g[A3][0] = c.g[SP][0];
                                        c.g[T0][0] = c.g[S6][0];
                                        c.g[RA][0] = sx(0x00390104);
                                        c.g[S2][0] = c.g[S6][0];
                                        Callee {
                                            addr: 0x0038f9c0,
                                            f: ee::s12::TexMan_SwizzleT4Page,
                                        }
                                        .call(c, 0x00390104)?;
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4024));
                                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4014));
                                        c.lo[0] = c.g[V0][0];
                                        let t = (c.g[V1][0] as i64) <= 0;
                                        c.madd(0, 17, 21, 19);
                                        if t {
                                            break 'b_390140;
                                        } else {
                                            c.cycles += 2;
                                            c.mult(0, 19, 21, 30);
                                            c.g[S0][0] = c.g[V1][0];
                                            'l_390120: loop {
                                                c.cycles += 8;
                                                c.g[A0][0] = c.g[S1][0];
                                                c.g[A1][0] = c.g[S2][0];
                                                c.g[A2][0] = c.g[S5][0];
                                                c.g[RA][0] = sx(0x00390134);
                                                c.g[S1][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[S3][0] as u32));
                                                call_ptr(c, 0x0041605c, 0x00390134)?;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                                                let t = c.g[S0][0] != 0u64;
                                                c.g[S2][0] =
                                                    sx((c.g[S2][0] as u32).wrapping_add(0x100));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x00390120);
                                                    }
                                                    continue 'l_390120;
                                                } else {
                                                    break 'b_390140;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[S3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x402c));
                                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[FP][0] as i64)) as u64;
                                    let t = c.g[V0][0] != 0u64;
                                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                    if t {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x003900a0);
                                        }
                                        continue 'l_3900a0;
                                    } else {
                                        break 'b_390150;
                                    }
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4028));
                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x400c));
                        c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                        let t = c.g[V0][0] != 0u64;
                        c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x00390058);
                            }
                            continue 'l_390058;
                        } else {
                            break 'b_390164;
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[V0][0] = 0u64;
            break 'b_390168;
        }
        c.cycles += 12;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40c0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40b0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40a0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x4090));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x4080));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x4070));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x4060));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x4050));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x4040));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x4030));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40d0));
        c.pc = t;
        return Ok(());
    });
}

/// `int TexMan_SwizzleT8(self, int w, int h, void* dst, void* src)` (0x390198):
/// swizzles an 8-bit texture of w x h (each a power of two from 1024 down to 1,
/// else it returns -1; sizes are checked with the same index scan the original
/// does) block by block: each 128x64 block is copied row by row into a stack
/// buffer, run through `TexMan_SwizzleT8Page` (0x38fc48) and copied row by row
/// to its destination block. Stack frame 0x40d0: self at +0x4000, dst +0x4004,
/// src +0x4008, row count +0x400c, block height +0x4010 and half height
/// +0x4014. Returns 0 on success.
pub fn tex_man_swizzle_t8(c: &mut Cpu) {
    guest(c, |c| {
        'b_390204: {
            c.cycles += 19;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40d0));
            c.g[V0][0] = 0x400;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40c0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40b0));
            c.g[S0][0] = c.g[A1][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x4000), c.g[A0][0]);
            c.g[S1][0] = c.g[A2][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40a0));
            c.g[A0][0] = 0u64;
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x4090));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x4080));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x4070));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x4060));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x4050));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x4040));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x4030), c.g[RA][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x4004), c.g[A3][0]);
            let t = c.g[S0][0] == c.g[V0][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x4008), c.g[T0][0]);
            if t {
                break 'b_390204;
            } else {
                c.cycles += 3;
                c.g[V1][0] = 0x400;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                'l_3901f0: loop {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 11i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] =
                        sx(((c.g[V1][0] as u32) as i32 >> ((c.g[A0][0] as u32) & 31)) as u32);
                    if t {
                        break 'b_390204;
                    } else {
                        c.cycles += 2;
                        if c.g[S0][0] != c.g[V0][0] {
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                            if event_due(c) {
                                deliver_event_here(c, 0x003901f0);
                            }
                            continue 'l_3901f0;
                        } else {
                            break 'b_390204;
                        }
                    }
                }
            }
        }
        'b_390428: {
            'b_390248: {
                'b_390240: {
                    c.cycles += 3;
                    c.g[V0][0] = 0xb;
                    let t = c.g[A0][0] == c.g[V0][0];
                    c.g[V0][0] = 0x400;
                    if t {
                        break 'b_390240;
                    } else {
                        'b_390234: {
                            c.cycles += 2;
                            let t = c.g[S1][0] == c.g[V0][0];
                            c.g[A0][0] = 0u64;
                            if t {
                                break 'b_390234;
                            } else {
                                c.cycles += 2;
                                c.g[V1][0] = 0x400;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                'l_390220: loop {
                                    c.cycles += 3;
                                    c.g[V0][0] = ((c.g[A0][0] as i64) < 11i64) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = sx(((c.g[V1][0] as u32) as i32
                                        >> ((c.g[A0][0] as u32) & 31))
                                        as u32);
                                    if t {
                                        break 'b_390234;
                                    } else {
                                        c.cycles += 2;
                                        if c.g[S1][0] != c.g[V0][0] {
                                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                            if event_due(c) {
                                                deliver_event_here(c, 0x00390220);
                                            }
                                            continue 'l_390220;
                                        } else {
                                            break 'b_390234;
                                        }
                                    }
                                }
                            }
                        }
                        c.cycles += 3;
                        c.g[V0][0] = 0xb;
                        let t = c.g[A0][0] != c.g[V0][0];
                        c.g[A0][0] = c.g[SP][0];
                        if t {
                            break 'b_390248;
                        } else {
                            break 'b_390240;
                        }
                    }
                }
                c.cycles += 2;
                let t = true;
                c.g[V0][0] = 0xffffffffffffffff;
                if t {
                    break 'b_390428;
                } else {
                    break 'b_390248;
                }
            }
            'b_3902b4: {
                'b_3902ac: {
                    c.cycles += 22;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x00390254);
                    c.g[A2][0] = 0x2000;
                    call_ptr(c, 0x00416210, 0x00390254)?;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2000));
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x00390264);
                    c.g[A2][0] = 0x2000;
                    call_ptr(c, 0x00416210, 0x00390264)?;
                    c.g[V1][0] = 0xffffffffffffffff;
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    c.g[A2][0] = ((c.g[V1][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x3e));
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x7e));
                    c.g[V1][0] = ((c.g[V1][0] as i64) < (c.g[A3][0] as i64)) as u64;
                    if c.g[A2][0] != 0 {
                        c.g[V0][0] = c.g[A1][0];
                    }
                    if c.g[V1][0] != 0 {
                        c.g[A0][0] = c.g[A3][0];
                    }
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 6) as u32);
                    c.g[A0][0] = sx(((c.g[A0][0] as u32) as i32 >> 7) as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[FP][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    let t = c.g[A0][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x400c), c.g[V0][0]);
                    if t {
                        break 'b_3902ac;
                    } else {
                        c.cycles += 3;
                        c.g[S6][0] = c.g[S0][0];
                        let t = true;
                        c.g[S7][0] = sx((c.g[S6][0] as u32) << 1);
                        if t {
                            break 'b_3902b4;
                        } else {
                            break 'b_3902ac;
                        }
                    }
                }
                c.cycles += 2;
                c.g[S6][0] = 0x80;
                c.g[S7][0] = 0x100;
                break 'b_3902b4;
            }
            'b_3902e0: {
                'b_3902d8: {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x400c));
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = 0x40;
                    if t {
                        break 'b_3902d8;
                    } else {
                        c.cycles += 5;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x4010), c.g[S1][0]);
                        c.g[V0][0] = sx((c.g[S1][0] as u32) >> 31);
                        c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        let t = true;
                        c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                        if t {
                            break 'b_3902e0;
                        } else {
                            break 'b_3902d8;
                        }
                    }
                }
                c.cycles += 2;
                c.g[V0][0] = 0x20;
                c.sw((c.g[SP][0] as u32).wrapping_add(0x4010), c.g[A1][0]);
                break 'b_3902e0;
            }
            'b_390424: {
                c.cycles += 4;
                c.sw((c.g[SP][0] as u32).wrapping_add(0x4014), c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x400c));
                let t = (c.g[V1][0] as i64) <= 0;
                c.g[A0][0] = 0u64;
                if t {
                    break 'b_390424;
                } else {
                    c.cycles += 10;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4014));
                    c.g[V0][0] = sx((c.g[FP][0] as u32) << 6);
                    c.mult(0, 3, 23, 5);
                    c.mult(0, 5, 22, 2);
                    c.mult(0, 0, 3, 30);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4018), c.g[A1][0]);
                    c.g[V0][0] = c.lo[0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4020), c.g[V0][0]);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    'l_390318: loop {
                        'b_390410: {
                            c.cycles += 3;
                            c.g[S3][0] = 0u64;
                            let t = (c.g[FP][0] as i64) <= 0;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x4028), c.g[V1][0]);
                            if t {
                                break 'b_390410;
                            } else {
                                c.cycles += 15;
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4008));
                                c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2000));
                                c.lo[0] = c.g[V0][0];
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4020));
                                c.madd(0, 0, 2, 4);
                                c.g[V0][0] = c.lo[0];
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x4024), c.g[V0][0]);
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4004));
                                c.lo[0] = c.g[V0][0];
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4018));
                                c.madd(0, 0, 2, 4);
                                c.g[V0][0] = c.lo[0];
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x401c), c.g[V0][0]);
                                c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                'l_390360: loop {
                                    'b_3903a8: {
                                        c.cycles += 7;
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x401c));
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x402c), c.g[V1][0]);
                                        c.g[S2][0] = c.g[SP][0];
                                        c.lo[0] = c.g[V0][0];
                                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4010));
                                        let t = (c.g[V1][0] as i64) <= 0;
                                        c.madd(0, 17, 22, 19);
                                        if t {
                                            break 'b_3903a8;
                                        } else {
                                            c.cycles += 3;
                                            c.mult(0, 20, 22, 30);
                                            c.g[S0][0] = c.g[V1][0];
                                            'l_390388: loop {
                                                c.cycles += 8;
                                                c.g[A0][0] = c.g[S2][0];
                                                c.g[A1][0] = c.g[S1][0];
                                                c.g[A2][0] = c.g[S6][0];
                                                c.g[RA][0] = sx(0x0039039c);
                                                c.g[S1][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[S4][0] as u32));
                                                call_ptr(c, 0x0041605c, 0x0039039c)?;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                                                let t = c.g[S0][0] != 0u64;
                                                c.g[S2][0] =
                                                    sx((c.g[S2][0] as u32).wrapping_add(0x80));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x00390388);
                                                    }
                                                    continue 'l_390388;
                                                } else {
                                                    break 'b_3903a8;
                                                }
                                            }
                                        }
                                    }
                                    'b_390400: {
                                        c.cycles += 12;
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4000));
                                        c.g[A1][0] = 0x80;
                                        c.g[A2][0] = 0x40;
                                        c.g[A3][0] = c.g[SP][0];
                                        c.g[T0][0] = c.g[S5][0];
                                        c.g[RA][0] = sx(0x003903c4);
                                        c.g[S2][0] = c.g[S5][0];
                                        call_ptr(c, 0x0038fc48, 0x003903c4)?; // TexMan_SwizzleT8Page
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4024));
                                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4014));
                                        c.lo[0] = c.g[V0][0];
                                        let t = (c.g[V1][0] as i64) <= 0;
                                        c.madd(0, 17, 23, 19);
                                        if t {
                                            break 'b_390400;
                                        } else {
                                            c.cycles += 2;
                                            c.mult(0, 19, 23, 30);
                                            c.g[S0][0] = c.g[V1][0];
                                            'l_3903e0: loop {
                                                c.cycles += 8;
                                                c.g[A0][0] = c.g[S1][0];
                                                c.g[A1][0] = c.g[S2][0];
                                                c.g[A2][0] = c.g[S7][0];
                                                c.g[RA][0] = sx(0x003903f4);
                                                c.g[S1][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[S3][0] as u32));
                                                call_ptr(c, 0x0041605c, 0x003903f4)?;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                                                let t = c.g[S0][0] != 0u64;
                                                c.g[S2][0] =
                                                    sx((c.g[S2][0] as u32).wrapping_add(0x100));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x003903e0);
                                                    }
                                                    continue 'l_3903e0;
                                                } else {
                                                    break 'b_390400;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[S3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x402c));
                                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[FP][0] as i64)) as u64;
                                    let t = c.g[V0][0] != 0u64;
                                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                    if t {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x00390360);
                                        }
                                        continue 'l_390360;
                                    } else {
                                        break 'b_390410;
                                    }
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4028));
                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x400c));
                        c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                        let t = c.g[V0][0] != 0u64;
                        c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x00390318);
                            }
                            continue 'l_390318;
                        } else {
                            break 'b_390424;
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[V0][0] = 0u64;
            break 'b_390428;
        }
        c.cycles += 12;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40c0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40b0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40a0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x4090));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x4080));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x4070));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x4060));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x4050));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x4040));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x4030));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40d0));
        c.pc = t;
        return Ok(());
    })
}

/// `c.lwc1 f<fd>, 0(addr)`: loads a float into FPU register `fd` and returns it.
#[inline]
pub(crate) fn load_fpr(c: &mut Cpu, fd: usize, addr: u32) -> FpuF32 {
    let v = Addr(addr).read_fpu(c);
    abi::set_fpr(c, fd, v);
    v
}

/// `c.eq.s a, b`: the compare result, latched in the FCC bit.
#[inline]
pub(crate) fn eq_s_latched(c: &mut Cpu, a: FpuF32, b: FpuF32) -> bool {
    let eq = a.eq_s(b);
    abi::set_fcc(c, eq);
    eq
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as TEST_RA;

    use ssx3_ee as ee;

    // ------------------------------------------------------------- cameras

    /// EAFile's request and file-handle pools (counts `0x519ab0`/`0x519ab4`,
    /// tables `0x519ad8`/`0x519adc`, entries 0x30/0x110 bytes): with no free
    /// entry the allocators spin forever (`0x3de768`).
    pub(crate) fn eafile_pools(c: &mut Cpu) {
        for (count, table, at_3, size) in [
            (0x0051_9ab0, 0x0051_9ad8, 0xf_0000, 0x30),
            (0x0051_9ab4, 0x0051_9adc, 0xf_1000, 0x110),
        ] {
            let base_2 = DATA + at_3;
            c.bus.write32(count, 4);
            c.bus.write32(table, base_2);
            for i in 0..size {
                c.bus.write32(base_2 + 4 * i, 0);
            }
        }
    }

    // ------------------------------------------------------------ VU0

    // ------------------------------------------------- screen tint at a rate

    use crate::difftest::elf_image;

    use crate::difftest::check_paths;

    use std::ptr::addr_of_mut;

    // ------------------------------------------------ light manager

    use crate::difftest::fakes::LOG_UNWIND_AT;
    use crate::difftest::require_paths;

    /// Fixture addresses: the vertex buffer, the rect, the texture rect (also
    /// the colour), the matrix, the renderer and its vtable.
    pub(crate) const RENDER2D_TEST_VERTS: u32 = DATA + 0x1230;

    pub(crate) const RENDER2D_TEST_RECT: u32 = DATA + 0x2014;

    pub(crate) const RENDER2D_TEST_UV: u32 = DATA + 0x2038;

    pub(crate) const RENDER2D_TEST_MATRIX: u32 = DATA + 0x2104;

    pub(crate) const RENDER2D_TEST_RENDERER: u32 = DATA + 0x3344;

    pub(crate) const RENDER2D_TEST_VTABLE: u32 = DATA + 0x5108;

    /// A real leaf that returns 0 (`v0 = 0; jr ra`, 2 cycles).
    pub(crate) const RENDER2D_TEST_LEAF: u32 = 0x0014_06c0;

    /// The quad helpers' machine. Seed digits: `seed % 2` makes `DrawPrims`
    /// the real leaf (0, a fixed cycle total) or the logging fake (1);
    /// `seed / 2 % 3 == 0` makes the fake unwind (when `unwinds`);
    /// `seed / 6 % 2 == 0` uses edge-case floats, else screen-sized values.
    /// The vertex buffer starts as random bytes; a1 = verts, a2 = rect.
    pub(crate) fn render2d_quad_setup(c: &mut Cpu, seed: u32, entry: u32, unwinds: bool) -> Rng {
        let mut r = machine(c, seed, entry as u64, 0);
        let method = if seed % 2 == 0 {
            RENDER2D_TEST_LEAF
        } else {
            FAKE
        };
        let unwind = unwinds && seed / 2 % 3 == 0;
        c.bus
            .write32(LOG_UNWIND_AT, if unwind { 0 } else { u32::MAX });
        let edge = seed / 6 % 2 == 0;
        c.bus
            .write32(GAME_GP + RENDER2D_RENDERER, RENDER2D_TEST_RENDERER);
        c.bus.write32(
            RENDER2D_TEST_RENDERER + RENDER2D_RENDERER_VPTR,
            RENDER2D_TEST_VTABLE,
        );
        let delta = r.next_u32() as u16;
        c.bus
            .write16(RENDER2D_TEST_VTABLE + RENDER2D_DRAW_PRIMS, delta);
        c.bus
            .write32(RENDER2D_TEST_VTABLE + RENDER2D_DRAW_PRIMS + 4, method);
        // Four vertices of 0x30 bytes.
        fill(c, &mut r, RENDER2D_TEST_VERTS, 4 * RENDER2D_VERTEX_SIZE / 4);
        for (base, words) in [
            (RENDER2D_TEST_RECT, 4),
            (RENDER2D_TEST_UV, 4),
            (RENDER2D_TEST_MATRIX, 8),
        ] {
            for i in 0..words {
                let v = if edge { r.edge_f32() } else { r.f32(640.0) };
                c.bus.write32(base + 4 * i, v);
            }
        }
        c.g[A1][0] = sx(RENDER2D_TEST_VERTS);
        c.g[A2][0] = sx(RENDER2D_TEST_RECT);
        c.pc = entry;
        r
    }

    /// Gate word, unwinding call index and call counter of
    /// [`render2d_fake_transform_point`].
    pub(crate) const RENDER2D_TEST_TRANSFORM_CTRL: u32 = DATA + 0x6010;

    pub(crate) const RENDER2D_TEST_TRANSFORM_MAGIC: u32 = 0x5832_44d7;

    pub(crate) static RENDER2D_PREV_TRANSFORM_POINT: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    /// `Render2D_TransformPoint` for the transformed quads: with the gate word
    /// in this machine's RAM, the call whose index is at CTRL+4 unwinds
    /// (`pc = 0xdead_0000 | n << 4`) instead of transforming; every other call
    /// runs the body the slot held.
    pub(crate) fn render2d_fake_transform_point(c: &mut Cpu) {
        let ctrl = RENDER2D_TEST_TRANSFORM_CTRL;
        if c.bus.read32(ctrl) == RENDER2D_TEST_TRANSFORM_MAGIC {
            let n = c.bus.read32(ctrl + 8);
            c.bus.write32(ctrl + 8, n + 1);
            if n == c.bus.read32(ctrl + 4) {
                c.pc = 0xdead_0000 | n << 4;
                return;
            }
        }
        crate::difftest::fakes::fall_back(
            c,
            &RENDER2D_PREV_TRANSFORM_POINT,
            ee::s12::f_0038e0a8__generated,
        );
    }

    /// The transformed quads' machine: [`render2d_quad_setup`] plus the matrix
    /// (a3, or t0 with the texture rect in a3 when `textured`) and the gated
    /// transform fake. Seed digit `seed / 12 % 8`: the transform call (0..3)
    /// that unwinds, 4..7 none (half the seeds reach the draw call).
    pub(crate) fn render2d_xform_setup(c: &mut Cpu, seed: u32, entry: u32, textured: bool) {
        render2d_quad_setup(c, seed, entry, true);
        if textured {
            c.g[A3][0] = sx(RENDER2D_TEST_UV);
            c.g[T0][0] = sx(RENDER2D_TEST_MATRIX);
        } else {
            c.g[A3][0] = sx(RENDER2D_TEST_MATRIX);
        }
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s12::OVERRIDE_0038E0A8),
            render2d_fake_transform_point,
            &RENDER2D_PREV_TRANSFORM_POINT,
        );
        let ctrl = RENDER2D_TEST_TRANSFORM_CTRL;
        let unwind_at = seed / 12 % 8;
        c.bus.write32(ctrl, RENDER2D_TEST_TRANSFORM_MAGIC);
        c.bus
            .write32(ctrl + 4, if unwind_at < 4 { unwind_at } else { u32::MAX });
        c.bus.write32(ctrl + 8, 0);
    }

    /// Plain rect, positions through `Render2D_TransformPoint` with the
    /// matrix in a3. Paths: transform n unwinds 96 + 28 * n (n = 0..3); all
    /// return, real leaf 96 + 4 * 28 + 2.
    #[test]
    fn render2d_draw_quad_xform_matches() {
        let setup = |c: &mut Cpu, seed: u32| render2d_xform_setup(c, seed, 0x0038_e2e8, false);
        covered(
            ee::s12::f_0038e2e8__generated,
            render2d_draw_quad_xform,
            300,
            &setup,
        );
        require_paths(
            ee::s12::f_0038e2e8__generated,
            300,
            &[96, 124, 152, 180, 210],
            &setup,
        );
    }

    /// Quarter-turned corners, transformed. Paths: transform n unwinds
    /// 96 + 28 * n; all return, real leaf 96 + 4 * 28 + 2.
    #[test]
    fn render2d_draw_quad_rot90_xform_matches() {
        let setup = |c: &mut Cpu, seed: u32| render2d_xform_setup(c, seed, 0x0038_e468, false);
        covered(
            ee::s12::f_0038e468__generated,
            render2d_draw_quad_rot90_xform,
            300,
            &setup,
        );
        require_paths(
            ee::s12::f_0038e468__generated,
            300,
            &[96, 124, 152, 180, 210],
            &setup,
        );
    }

    /// Textured and transformed (texture rect in a3, matrix in t0). Paths:
    /// transform n unwinds 120 + 28 * n; all return, real leaf
    /// 120 + 4 * 28 + 2.
    #[test]
    fn render2d_draw_quad_uv_xform_matches() {
        let setup = |c: &mut Cpu, seed: u32| render2d_xform_setup(c, seed, 0x0038_e880, true);
        covered(
            ee::s12::f_0038e880__generated,
            render2d_draw_quad_uv_xform,
            300,
            &setup,
        );
        require_paths(
            ee::s12::f_0038e880__generated,
            300,
            &[120, 148, 176, 204, 234],
            &setup,
        );
    }

    /// Quarter-turned texture, transformed. Paths: transform n unwinds
    /// 119 + 28 * n; all return, real leaf 119 + 4 * 28 + 2.
    #[test]
    fn render2d_draw_quad_uv_rot90_xform_matches() {
        let setup = |c: &mut Cpu, seed: u32| render2d_xform_setup(c, seed, 0x0038_ea60, true);
        covered(
            ee::s12::f_0038ea60__generated,
            render2d_draw_quad_uv_rot90_xform,
            300,
            &setup,
        );
        require_paths(
            ee::s12::f_0038ea60__generated,
            300,
            &[119, 147, 175, 203, 233],
            &setup,
        );
    }

    /// Seeds per overlap test: every texture-rect start `seed % 48` times
    /// the setup digits `seed / 48`.
    pub(crate) const RENDER2D_OVERLAP_SEEDS: u32 = 48 * 24;

    /// Put the texture rect (a3) inside the vertex buffer: one word before
    /// the buffer up to its last word (`seed % 48`), so a texture coordinate
    /// stored for one corner is the next coordinate read.
    pub(crate) fn render2d_overlap_uv(c: &mut Cpu, seed: u32) {
        let start = RENDER2D_TEST_VERTS - 4 + 4 * (seed % 48);
        c.g[A3][0] = sx(start);
    }

    /// [`render2d_draw_quad_uv_xform_matches`] with overlapping rects.
    #[test]
    fn render2d_draw_quad_uv_xform_overlap_matches() {
        check(
            ee::s12::f_0038e880__generated,
            render2d_draw_quad_uv_xform,
            RENDER2D_OVERLAP_SEEDS,
            &|c, seed| {
                render2d_xform_setup(c, seed / 48, 0x0038_e880, true);
                render2d_overlap_uv(c, seed);
            },
        );
    }

    /// [`render2d_draw_quad_uv_rot90_xform_matches`] with overlapping rects.
    #[test]
    fn render2d_draw_quad_uv_rot90_xform_overlap_matches() {
        check(
            ee::s12::f_0038ea60__generated,
            render2d_draw_quad_uv_rot90_xform,
            RENDER2D_OVERLAP_SEEDS,
            &|c, seed| {
                render2d_xform_setup(c, seed / 48, 0x0038_ea60, true);
                render2d_overlap_uv(c, seed);
            },
        );
    }

    driven!(
        render2d_gen_draw_filled_rect,
        ee::s12::f_0038ec40__generated
    );

    use crate::difftest;

    /// Source, destination and `self` of the swizzle tests.
    pub(crate) const OC1065_SRC: u32 = DATA + 0x1000;

    pub(crate) const OC1065_DST: u32 = DATA + 0x8000;

    pub(crate) const OC1065_TEX: u32 = DATA + 0x100;

    /// Common page-swizzle fixture: random source and destination pages, the
    /// game image (id tables), width and height from the case list.
    pub(crate) fn oc1065_page_setup(c: &mut Cpu, seed: u32, salt: u64, cases: &[(i32, i32)]) {
        let mut r = fakes::machine(c, seed, salt, 2);
        difftest::elf_image(c);
        difftest::fill(c, &mut r, OC1065_SRC, 0x1400);
        difftest::fill(c, &mut r, OC1065_DST, 0x2000);
        let (w, h) = cases[seed as usize % cases.len()];
        c.g[A0][0] = sx(OC1065_TEX);
        c.g[A1][0] = sx(w as u32);
        c.g[A2][0] = sx(h as u32);
        c.g[A3][0] = sx(OC1065_SRC);
        c.g[T0][0] = sx(OC1065_DST);
    }

    /// `TexMan_SwizzleT4Page` against the generated body: full 128x128 pages,
    /// smaller and larger ones, empty and negative sizes (the clamps), the two
    /// memsets unwinding.
    #[test]
    fn tex_man_swizzle_t4_page_matches() {
        const CASES: [(i32, i32); 9] = [
            (0x80, 0x80),
            (0x80, 0x80),
            (0x40, 0x20),
            (0x20, 0x10),
            (0, 0),
            (-1, -1),
            (-20, 0x40),
            (0x100, 0x40),
            (0x80, 0x40),
        ];
        crate::difftest::check(
            ee::s12::f_0038f9c0__generated,
            tex_man_swizzle_t4_page,
            120,
            &|c, seed| oc1065_page_setup(c, seed, 0x1065_0003, &CASES),
        );
    }

    /// `TexMan_SwizzleT8Page` against the generated body (the 8-bit twin).
    #[test]
    fn tex_man_swizzle_t8_page_matches() {
        const CASES: [(i32, i32); 9] = [
            (0x80, 0x80),
            (0x80, 0x80),
            (0x40, 0x40),
            (0x20, 0x10),
            (0, 0),
            (-1, -1),
            (-20, 0x40),
            (0x80, 0x40),
            (0x40, 0x80),
        ];
        crate::difftest::check(
            ee::s12::f_0038fc48__generated,
            tex_man_swizzle_t8_page,
            120,
            &|c, seed| oc1065_page_setup(c, seed, 0x1065_0004, &CASES),
        );
    }

    /// `TexMan_SwizzleT4` against the generated body: single-tile and
    /// multi-tile textures (nx/ny 1 and more), a bad width and a bad height
    /// (return -1), the memsets, row copies and the page call unwinding.
    #[test]
    fn tex_man_swizzle_t4_matches() {
        const CASES: [(i32, i32); 14] = [
            (0x80, 0x80),
            (0x100, 0x80),
            (0x40, 0x40),
            (0x80, 0x40),
            (0x100, 0x100),
            (0x200, 0x100),
            (0x20, 0x20),
            (0x77, 0x80),
            (0x80, 0x55),
            (0x400, 0x80),
            (0x80, 0x200),
            (1, 1),
            (2, 1),
            (0x100, 0x200),
        ];
        crate::difftest::check(
            ee::s12::f_0038fed0__generated,
            tex_man_swizzle_t4,
            140,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x1065_0005, 12);
                difftest::elf_image(c);
                // The tile and output buffers live on the stack, below `sp`.
                let sp = c.g[SP][0] as u32;
                difftest::fill(c, &mut r, sp - 0x40d0, 0x1000);
                difftest::fill(c, &mut r, OC1065_DST, 0x400);
                let (w, h) = CASES[seed as usize % CASES.len()];
                c.g[A0][0] = sx(OC1065_TEX);
                c.g[A1][0] = sx(w as u32);
                c.g[A2][0] = sx(h as u32);
                c.g[A3][0] = sx(OC1065_SRC);
                c.g[T0][0] = sx(OC1065_DST);
            },
        );
    }

    /// `TexMan_SwizzleT8`: valid sizes (first index of the scan, later ones,
    /// one block or several, one block row or several) and sizes that are
    /// not a power of two (w, then h, returns -1). The real memset, row
    /// copier and `TexMan_SwizzleT8Page` run on random texture bytes.
    #[test]
    fn tex_man_swizzle_t8_matches() {
        const SIZES: [(u32, u32); 12] = [
            (128, 64),
            (256, 128),
            (64, 32),
            (1, 1),
            (1024, 16),
            (128, 1024),
            (100, 64),
            (128, 100),
            (3, 1024),
            (512, 256),
            (32, 256),
            (256, 8),
        ];
        check(
            ee::s12::f_00390198__generated,
            tex_man_swizzle_t8,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0039_0198, 0);
                elf_image(c);
                let (w, h) = SIZES[(seed % SIZES.len() as u32) as usize];
                let dst = DATA + 0x1_0000;
                let src = DATA + 0x5_0000;
                // Valid sizes copy w*h bytes; keep the fill bounded.
                fill(c, &mut r, src, (w * h / 4).min(0x8000) + 1);
                fill(c, &mut r, dst, 0x100);
                c.g[A0][0] = sx(DATA + 0x100);
                c.g[A1][0] = w as u64;
                c.g[A2][0] = h as u64;
                c.g[A3][0] = sx(dst);
                c.g[T0][0] = sx(src);
                c.pc = 0x0039_0198;
            },
        );
    }

    pub(crate) use crate::game::mem::memstd::tests::gated;
    pub(crate) use crate::game::ui::uitext::render2d_draw_sprite_xform;
    pub(crate) use crate::game::ui::uitext::render2d_draw_wipe_quad;

    /// Control block for this module's submit-path fakes: the magic
    /// word (without it they fall back to the generated bodies).
    pub(crate) const SUBMIT_FAKE_BASE: u32 = DATA + 0x6_3000;

    pub(crate) const SUBMIT_DRAWQUAD_GATE: u32 = SUBMIT_FAKE_BASE;

    pub(crate) const SUBMIT_DRAWQUADROT90_GATE: u32 = SUBMIT_FAKE_BASE + 4;

    pub(crate) const SUBMIT_DRAWQUADXFORM_GATE: u32 = SUBMIT_FAKE_BASE + 8;

    pub(crate) const SUBMIT_DRAWQUADROT90XFORM_GATE: u32 = SUBMIT_FAKE_BASE + 12;

    pub(crate) const SUBMIT_FAKE_MAGIC: u32 = 0x5eed_0004;

    /// Submit-path fakes: results ignored, fixed cost each.
    pub(crate) fn submit_drawquad_fake(c: &mut Cpu) {
        if !gated(c, SUBMIT_DRAWQUAD_GATE, SUBMIT_FAKE_MAGIC) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(submit_drawquad_fake),
                ee::s12::f_0038e118__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn submit_drawquadrot90_fake(c: &mut Cpu) {
        if !gated(c, SUBMIT_DRAWQUADROT90_GATE, SUBMIT_FAKE_MAGIC) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(submit_drawquadrot90_fake),
                ee::s12::f_0038e200__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn submit_drawquadxform_fake(c: &mut Cpu) {
        if !gated(c, SUBMIT_DRAWQUADXFORM_GATE, SUBMIT_FAKE_MAGIC) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(submit_drawquadxform_fake),
                ee::s12::f_0038e2e8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn submit_drawquadrot90xform_fake(c: &mut Cpu) {
        if !gated(c, SUBMIT_DRAWQUADROT90XFORM_GATE, SUBMIT_FAKE_MAGIC) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(submit_drawquadrot90xform_fake),
                ee::s12::f_0038e468__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn install_submit_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E118),
            submit_drawquad_fake,
            fakes::prev_cell(submit_drawquad_fake),
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E200),
            submit_drawquadrot90_fake,
            fakes::prev_cell(submit_drawquadrot90_fake),
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E2E8),
            submit_drawquadxform_fake,
            fakes::prev_cell(submit_drawquadxform_fake),
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E468),
            submit_drawquadrot90xform_fake,
            fakes::prev_cell(submit_drawquadrot90xform_fake),
        );
    }

    #[test]
    fn render2d_draw_sprite_xform_matches() {
        // flip/u-swap/v-swap x plain/rotated submit: 2 x 2 x 2 arms.
        const PATHS: &[u64] = &[191, 192, 193, 194, 195, 196];
        check_paths(
            ee::s13::f_003a2a00__generated,
            render2d_draw_sprite_xform,
            96,
            PATHS,
            &|c, seed| {
                install_submit_fakes();
                sprite_fixture(c, seed, 0x003a_2a00, (seed % 8) as u64);
                c.bus.write32(SUBMIT_DRAWQUADXFORM_GATE, SUBMIT_FAKE_MAGIC);
                c.bus
                    .write32(SUBMIT_DRAWQUADROT90XFORM_GATE, SUBMIT_FAKE_MAGIC);
            },
        );
    }

    #[test]
    fn render2d_draw_wipe_quad_matches() {
        // plain/rotated submit arms.
        const PATHS: &[u64] = &[182, 183];
        check_paths(
            ee::s13::f_003a2220__generated,
            render2d_draw_wipe_quad,
            64,
            PATHS,
            &|c, seed| {
                install_submit_fakes();
                sprite_fixture(c, seed, 0x003a_2220, [0, 4][seed as usize % 2] as u64);
                // Wipe reads the flags from `A3`, not `T0`.
                c.g[A3][0] = [0, 4][seed as usize % 2] as u64;
                c.bus.write32(SUBMIT_DRAWQUAD_GATE, SUBMIT_FAKE_MAGIC);
                c.bus.write32(SUBMIT_DRAWQUADROT90_GATE, SUBMIT_FAKE_MAGIC);
            },
        );
    }

    /// Sprite fixture words: context (tex + 4 colour floats), two
    /// rects (the second with different words, so an `A1`/`A2` swap
    /// would show), and the 4 matrix floats, all nonzero and
    /// seed-varying.
    pub(crate) fn sprite_fixture(c: &mut Cpu, seed: u32, entry: u32, flags: u64) {
        machine(c, seed, entry as u64, 0);
        elf_image(c);
        let ctx = DATA + 0x300;
        c.bus.write32(ctx, 0x0a0b_0c00 | (seed + 1));
        c.bus.write32(ctx + 0xc, 0x3f80_0001 + seed);
        c.bus.write32(ctx + 0x10, 0x4000_0001 + seed);
        c.bus.write32(ctx + 0x14, 0xbf80_0001 + seed);
        c.bus.write32(ctx + 0x18, 0x3f00_0001 + seed);
        let rect = DATA + 0x340;
        for i in 0..8u32 {
            c.bus.write32(rect + 4 * i, 0x3f80_0000 + 0x10 * i + seed);
        }
        c.bus.write32(rect + 0x20, 0x0708_0900 | (seed + 2));
        let rect2 = DATA + 0x368;
        for i in 0..8u32 {
            c.bus.write32(rect2 + 4 * i, 0x3f00_0000 + 0x10 * i + seed);
        }
        c.bus.write32(rect2 + 0x20, 0x0607_0800 | (seed + 3));
        let mat = DATA + 0x3c0;
        for i in 0..4u32 {
            c.bus.write32(mat + 4 * i, 0x3f80_0000 + 0x20 * i + seed);
        }
        c.g[A0][0] = ctx as u64;
        c.g[A1][0] = rect as u64;
        c.g[A2][0] = rect2 as u64;
        c.g[A3][0] = mat as u64;
        c.g[T0][0] = flags;
        c.g[RA][0] = TEST_RA as u64;
        c.pc = entry;
    }

    driven!(sprite_xform_generated, ee::s13::f_003a2a00__generated);

    driven!(sprite_xform_hand, render2d_draw_sprite_xform);

    driven!(sprite_wipe_generated, ee::s13::f_003a2220__generated);

    driven!(sprite_wipe_hand, render2d_draw_wipe_quad);

    /// Sprite event hook: service only the two loop heads of the
    /// sprite under test; every other check reports no event.
    pub(crate) fn sprite_rerun_event(c: &mut Cpu) -> bool {
        if c.pc != 0x003a_2af0 && c.pc != 0x003a_2b30 && c.pc != 0x003a_22d8 && c.pc != 0x003a_2318
        {
            return false;
        }
        if c.cycles >= crate::difftest::CYCLE_BUDGET {
            panic!(
                "cycle budget exceeded ({} cycles, pc {:#x}): runaway on test data",
                c.cycles, c.pc
            );
        }
        (ssx3_ps2::platform::HOOKS.event)(c)
    }

    pub(crate) fn sprite_events(
        c: &mut Cpu,
        seed: u32,
        entry: u32,
        flags: u64,
        loop2_at: u64,
        a3: u32,
    ) -> Events {
        install_submit_fakes();
        sprite_fixture(c, seed, entry, flags);
        c.g[A3][0] = a3 as u64;
        c.bus.write32(SUBMIT_DRAWQUAD_GATE, SUBMIT_FAKE_MAGIC);
        c.bus.write32(SUBMIT_DRAWQUADROT90_GATE, SUBMIT_FAKE_MAGIC);
        c.bus.write32(SUBMIT_DRAWQUADXFORM_GATE, SUBMIT_FAKE_MAGIC);
        c.bus
            .write32(SUBMIT_DRAWQUADROT90XFORM_GATE, SUBMIT_FAKE_MAGIC);
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ entry as u64);
        let mode = schedule(c, &mut r, seed, entry);
        if mode == Events::Unwind {
            // Steer the unwind into loop 1 (offset 0) or loop 2 by seed.
            c.next_event = c.cycles + [0, loop2_at][seed as usize / 3 % 2];
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .sched
                .next_vblank = c.cycles;
            c.hooks.event = sprite_rerun_event;
        }
        mode
    }

    #[test]
    fn render2d_draw_sprite_xform_events_matches() {
        // Carry-on structured loop (see the tiled test): no resumes.
        let _resumes = check_events(sprite_xform_generated, sprite_xform_hand, 48, &|c, seed| {
            sprite_events(c, seed, 0x003a_2a00, (seed % 8) as u64, 87, DATA + 0x3c0)
        });
    }

    #[test]
    fn render2d_draw_wipe_quad_events_matches() {
        // Carry-on structured loop (see the tiled test): no resumes.
        let _resumes = check_events(sprite_wipe_generated, sprite_wipe_hand, 48, &|c, seed| {
            sprite_events(c, seed, 0x003a_2220, 0, 83, 0)
        });
    }
}
