//! `src/render/particle.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Same-shard direct callees used above.
pub(crate) mod callee {

    // Graphics (shard 12).
}

// ---------------------------------------------------------------------------
// Lights.

/// Point light fields read by `WorldLightMan_LightDistance`.
pub(crate) mod light {}

// ---------------------------------------------------------------------------
// Dynamic emitters.

/// `DynamicEmitter` fields.
pub(crate) mod emitter {}

// ---------------------------------------------------------------------------
// Texture sampling.

/// Texture record fields (`PS2GraphicsMan` texture table, `+0x18f4`).
pub(crate) mod texture {}

/// Dynamic light fields.
pub(crate) mod dyn_light {}

// ---------------------------------------------------------------------------
// Layout of the graphics manager (`PS2GraphicsMan`, the particle/view
// manager these functions belong to).

pub(crate) mod man {}

/// One saved view (`sPtView`).
pub(crate) mod vw {}

/// The game's render-context singleton (`gp+0x2a90`, `D_004A5B80`): its
/// vtable (`+0x10d8`), the render-state stack pointer (`+0xe84`) and the
/// texture-id table (`+0xf50`).
#[allow(dead_code)]
pub(crate) mod ctx {}

/// `sAmCtx` (`D_004A289C`) used by `Rider_RenderModel`, and the world
/// pointer (`gp-0x848`) whose `+0x84 -> +0x84 -> +0x14` is the active rider.
#[allow(dead_code)]
pub(crate) mod globals {}

// ---------------------------------------------------------------------------
// Grid mesh.

/// `cPS2GridMesh` fields used when packing vertices.
pub(crate) mod grid_mesh {}

/// `Cell`/`BoaderShadow` object layout (the fields this function touches).
pub(crate) mod shadow {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Vector math.

// ---------------------------------------------------------------------------
// Bezier cache / border shadow

// ---------------------------------------------------------------------------
// Detail system

// ---------------------------------------------------------------------------
// Line strips

// ---------------------------------------------------------------------------
// Grid mesh packing

// ---------------------------------------------------------------------------
// Irradiance

// ---------------------------------------------------------------------------
// Small register helpers.

/// `a + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// The address `reg + off`.
#[inline(always)]
pub(crate) fn at(c: &Cpu, reg: usize, off: u32) -> u32 {
    r32(c, reg).wrapping_add(off)
}

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gp(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Irradiance.

// ---------------------------------------------------------------------------
// Small helpers.

// ---------------------------------------------------------------------------
// View matrices and depth.

// ---------------------------------------------------------------------------
// The view stack.

// ---------------------------------------------------------------------------
// PS2GraphicsMan_CullAgainstLights.

// ---------------------------------------------------------------------------
// mEmitter_Render (0x371688).

// ---------------------------------------------------------------------------
// Shadow quads.

// ---------------------------------------------------------------------------
// Bezier patch cache.

// ---------------------------------------------------------------------------
// Irradiance.

// ---------------------------------------------------------------------------
// cPS2GridMesh_Draw / Irradiance_GetEntryByName / cWorldCache_Reset.

// ---------------------------------------------------------------------------
// Graphics / UI.

// ---------------------------------------------------------------------------
// Graphics managers.

// ---------------------------------------------------------------------------
// Emitter teardown.

// ---------------------------------------------------------------------------
// Graphics manager.

// ---------------------------------------------------------------------------
// Emitters and graphics.

// ---------------------------------------------------------------------------
// PS2 graphics manager.

// ---------------------------------------------------------------------------
// Line strips.

// ---------------------------------------------------------------------------
// Renderer.

// ---------------------------------------------------------------------------
// Bézier patch cache tessellation.

pub(crate) mod ortho {}

// ---------------------------------------------------------------------------
// Irradiance_Rotate (0x389840, particle.cpp; assembly only in the reference).

// ---------------------------------------------------------------------------
// Irradiance_AddDirectionalScaled (0x389308, particle.cpp)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_v111 (0x386bd0, particle.cpp): blended skinning matrices

// --------------------------------------------- PS2GraphicsMan_SetPerspective

pub(crate) mod gfx {}

pub(crate) mod clip {}

// ------------------------------------------------------------ __fixunssfdi

// ------------------------------------------ PS2GraphicsMan_SetTexFunction

pub(crate) mod patch_cache {}

// ---------------------------------------------------------------------------
// DynamicEmitter_Render (0x371380)

// ---------------------------------------------------------------------------
// BezierPatchCache_TessUVs (0x374298)

// ---------------------------------------------------------------------------
// Dma_SendGifNormal (0x371940)

// ---------------------------------------------------------------------------
// DeferMan_ResetFrame (0x362cc8)

// ---------------------------------------------------------------------------
// BezierPatchCache_TessUV2 (0x374440, particle.cpp)

// ---------------------------------------------------------------------------
// VfxTube_UpdateColorTable (0x3725b0)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_OnVBlankStart (0x3825f8)

// ---------------------------------------------------------------------------
// BezierPatchCache_MarkUsed2 (particle.cpp).

// ---------------------------------------------------------------------------
// 0x386640 PS2GraphicsMan_v115

// ---------------------------------------------------------------------------
// VfxTube_Update (0x372500)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_v46 (0x37c8c0)
// ---------------------------------------------------------------------------

pub(crate) mod dyn_emitter {}

// ---------------------------------------------------------------------------
// 0x003712b8 DynamicEmitter_Save

// ---------------------------------------------------------------------------
// DynamicEmitter_AllocData (0x370c60)

// ---------------------------------------------------------------------------
// DynamicEmitter_FreeData (0x370cf8)

// ---------------------------------------------------------------------------
// DynamicEmitter_ResetParticles (0x370d60)

// ---------------------------------------------------------------------------
// cPS2GridMesh_dtor (0x385290)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_SetTextureFilter (0x37d090)

// ---------------------------------------------------------------------------
// BezierPatchCache_TessellatePatch (0x3747a0)

pub(crate) mod gs_psm {}

pub(crate) mod gs_upload_packet {}

pub(crate) mod gmesh {}

// ---------------------------------------------------------------------------
// Gs_UploadImage (0x383808)

pub(crate) mod renderer_fields {}

pub(crate) mod display_mode_entry {}

pub(crate) mod renderer_hw {}

pub(crate) mod ps2gm {}

pub(crate) mod kick {}

// ---------------------------------------------------------------------------
// Renderer_Init (0x375a40)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_Shutdown (0x376268)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_FindDisplayMode (0x3762f8)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_SelectDisplayMode (0x3764c0)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_BuildDisplayModeTable (0x37bb10)

// ---------------------------------------------------------------------------
// Renderer_SetDisplayMode (0x37bd98)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_SetDitherMatrix (0x37c198)

pub(crate) mod renderer_init_callee {}

// Fields of the cache object (`self`, in s3); +0x00 holds the three patch counts.

// [3] record arrays

// [3] pointers to them

// [3] free-list buffers

// [3]

// [3] free-list stack pointers

// [3] position caches

// [3]

// [3]

// [3] pointers to the basis tables

// [3] 4, 6, 8

// [3] normal cache sizes

// [3] normal caches

// [3]

// [3]

// [3]

// [3]

pub(crate) mod light_state {}

pub(crate) mod oc1475_callee {}

/// `PS2GraphicsMan_v80` / DrawGlyphs (0x00378808): draws a text string as glyph sprites (cFont binary search / direct table lookup, 2 packet layouts), the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn draw_glyphs(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_378878: {
            c.cycles += 26;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x130));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.g[S0][0] = c.g[A2][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.g[S1][0] = c.g[A1][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[S2][0] = c.g[A0][0];
            c.swc1(26, (c.g[SP][0] as u32).wrapping_add(0x120));
            c.g[S3][0] = c.g[A3][0];
            c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x118));
            c.mov_s(26, 13);
            c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x110));
            c.mov_s(25, 18);
            c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x108));
            c.mov_s(24, 15);
            c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x100));
            c.mov_s(23, 16);
            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xf8));
            c.mov_s(22, 17);
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
            c.mov_s(21, 12);
            c.sd((c.g[SP][0] as u32).wrapping_add(0xa0), c.g[RA][0]);
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6b90));
            let t = c.g[V0][0] != 0u64;
            c.mov_s(20, 14);
            if t {
                break 'b_378878;
            } else {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00378878);
                Callee {
                    addr: 0x0037d968,
                    f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                }
                .call(c, 0x00378878)?;
                break 'b_378878;
            }
        }
        'b_378e54: {
            'b_378b30: {
                c.cycles += 11;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10dc));
                c.g[V0][0] = 0x230;
                c.g[T7][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x5a00));
                c.g[A0][0] = 0x30000000;
                c.mult(0, 5, 3, 2);
                c.g[T4][0] = 0u64;
                c.g[T3][0] = c.g[T7][0] | c.g[A0][0];
                c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x6d40));
                let t = c.g[V0][0] == 0u64;
                c.g[T0][0] = sx((c.g[T3][0] as u32).wrapping_add(0x50));
                if t {
                    break 'b_378b30;
                } else {
                    c.cycles += 13;
                    c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x6b18));
                    c.lwc1(2, (c.g[S2][0] as u32).wrapping_add(0x6b28));
                    c.mul_s(0, 0, 25);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 1);
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.add_s(0, 0, 2);
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[T4][0] as u32) << 1);
                    if t {
                        break 'b_378e54;
                    } else {
                        c.cycles += 2;
                        c.g[T5][0] = 0xc;
                        c.g[V1][0] = c.lbu(c.g[S0][0] as u32);
                        'l_3788e0: loop {
                            'b_378970: {
                                'b_3788f8: {
                                    c.cycles += 4;
                                    c.g[T2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[T2][0] as i64)) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[T1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    if t {
                                        break 'b_3788f8;
                                    } else {
                                        c.cycles += 2;
                                        let t = true;
                                        c.g[T2][0] = 0u64;
                                        if t {
                                            break 'b_378970;
                                        } else {
                                            break 'b_3788f8;
                                        }
                                    }
                                }
                                'b_378924: {
                                    c.cycles += 4;
                                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                                    if c.g[V0][0] != 0u64 {
                                        c.g[A2][0] = c.lw(c.g[S1][0] as u32);
                                        break 'b_378924;
                                    } else {
                                        c.cycles += 7;
                                        c.mult(0, 3, 3, 13);
                                        c.mult(0, 10, 10, 13);
                                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                        c.g[T1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                        let t = true;
                                        c.g[T2][0] =
                                            sx((c.g[V0][0] as u32).wrapping_sub(c.g[T2][0] as u32));
                                        if t {
                                            break 'b_378970;
                                        } else {
                                            break 'b_378924;
                                        }
                                    }
                                }
                                c.cycles += 5;
                                c.g[T2][0] =
                                    sx((c.g[A0][0] as u32).wrapping_sub(c.g[T2][0] as u32));
                                c.g[T6][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                c.g[T1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[A3][0] = 0xc;
                                c.g[V0][0] =
                                    sx((c.g[T2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                'l_378938: loop {
                                    c.cycles += 6;
                                    c.g[A1][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                                    c.mult(0, 4, 5, 7);
                                    c.g[V0][0] =
                                        sx((c.g[A0][0] as u32).wrapping_add(c.g[T6][0] as u32));
                                    c.g[A0][0] = c.lhu(c.g[V0][0] as u32);
                                    if c.g[V1][0] == c.g[A0][0] {
                                        c.g[T2][0] = c.g[V0][0];
                                        break 'b_378970;
                                    } else {
                                        'b_378960: {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
                                            if c.g[V0][0] == 0u64 {
                                                c.g[T2][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                                break 'b_378960;
                                            } else {
                                                c.cycles += 1;
                                                c.g[A2][0] = c.g[A1][0];
                                                break 'b_378960;
                                            }
                                        }
                                        c.cycles += 3;
                                        c.g[V0][0] =
                                            ((c.g[T2][0] as i64) < (c.g[A2][0] as i64)) as u64;
                                        let t = c.g[V0][0] != 0u64;
                                        c.g[V0][0] =
                                            sx((c.g[T2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                        if t {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x00378938);
                                            }
                                            continue 'l_378938;
                                        } else {
                                            c.cycles += 1;
                                            c.g[T2][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                            break 'b_378970;
                                        }
                                    }
                                }
                            }
                            'b_378b1c: {
                                c.cycles += 2;
                                let t = c.g[T2][0] == 0u64;
                                c.g[S0][0] = c.g[T1][0];
                                if t {
                                    break 'b_378b1c;
                                } else {
                                    c.cycles += 105;
                                    c.g[V1][0] = c.lhu((c.g[T2][0] as u32).wrapping_add(0x6));
                                    c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
                                    c.g[V0][0] = c.lhu((c.g[T2][0] as u32).wrapping_add(0x4));
                                    c.mtc1(3, 1);
                                    c.cvt_s_w(1, 1);
                                    c.lwc1(3, (c.g[S2][0] as u32).wrapping_add(0x6af0));
                                    c.mtc1(2, 0);
                                    c.cvt_s_w(0, 0);
                                    c.lwc1(5, (c.g[S2][0] as u32).wrapping_add(0x6b04));
                                    c.lwc1(4, (c.g[S2][0] as u32).wrapping_add(0x6b20));
                                    c.mul_s(1, 1, 22);
                                    c.lwc1(6, (c.g[S2][0] as u32).wrapping_add(0x6b24));
                                    c.mul_s(0, 0, 23);
                                    c.mfc1(7, 1);
                                    c.mfc1(5, 0);
                                    c.g[A2][0] = c.g[A3][0];
                                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x24));
                                    c.g[V0][0] = c.g[A1][0];
                                    c.g[A2][0] = c.g[A2][0] << 32;
                                    c.g[A2][0] = c.g[V0][0] | c.g[A2][0];
                                    c.g[A1][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x3));
                                    c.g[A0][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x2));
                                    c.g[V1][0] = c.lhu((c.g[T2][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.lhu((c.g[T2][0] as u32).wrapping_add(0x6));
                                    c.g[V1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    c.g[V0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                    c.mtc1(3, 1);
                                    c.cvt_s_w(1, 1);
                                    c.mtc1(2, 0);
                                    c.cvt_s_w(0, 0);
                                    c.mul_s(1, 1, 23);
                                    c.mul_s(0, 0, 22);
                                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x30));
                                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x34));
                                    c.g[V0][0] = c.lb((c.g[T2][0] as u32).wrapping_add(0x9));
                                    c.mtc1(2, 2);
                                    c.cvt_s_w(2, 2);
                                    c.mul_s(2, 2, 20);
                                    c.add_s(2, 21, 2);
                                    c.mul_s(2, 2, 3);
                                    c.add_s(2, 2, 4);
                                    c.swc1(2, c.g[SP][0] as u32);
                                    c.g[V0][0] = c.lb((c.g[T2][0] as u32).wrapping_add(0xa));
                                    c.mtc1(2, 1);
                                    c.cvt_s_w(1, 1);
                                    c.mul_s(1, 1, 24);
                                    c.add_s(1, 26, 1);
                                    c.mul_s(1, 1, 5);
                                    c.add_s(1, 1, 6);
                                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x2));
                                    c.mtc1(2, 0);
                                    c.cvt_s_w(0, 0);
                                    c.mul_s(0, 0, 20);
                                    c.mul_s(0, 0, 3);
                                    c.add_s(2, 2, 0);
                                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                                    c.g[V0][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x3));
                                    c.mtc1(2, 0);
                                    c.cvt_s_w(0, 0);
                                    c.mul_s(0, 0, 24);
                                    c.mul_s(0, 0, 5);
                                    c.add_s(1, 1, 0);
                                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                                    c.sd(c.g[T0][0] as u32, c.g[A2][0]);
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                                    c.lwc1(1, c.g[SP][0] as u32);
                                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                                    c.cvt_w_s(3, 0);
                                    c.mfc1(2, 3);
                                    c.cvt_w_s(0, 1);
                                    c.mfc1(4, 0);
                                    c.cvt_w_s(0, 2);
                                    c.mfc1(3, 0);
                                    c.g[V0][0] = c.g[V0][0] << 16;
                                    c.g[V0][0] = c.g[A0][0] | c.g[V0][0];
                                    c.g[V1][0] = c.g[V1][0] << 32;
                                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                    c.sd((c.g[T0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x34));
                                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                                    c.g[V1][0] = c.g[V1][0] << 32;
                                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                    c.sd((c.g[T0][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                                    c.cvt_w_s(3, 0);
                                    c.mfc1(2, 3);
                                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x18));
                                    c.cvt_w_s(0, 1);
                                    c.mfc1(4, 0);
                                    c.cvt_w_s(0, 2);
                                    c.mfc1(3, 0);
                                    c.g[V0][0] = c.g[V0][0] << 16;
                                    c.g[V1][0] = c.g[V1][0] << 32;
                                    c.g[V0][0] = c.g[A0][0] | c.g[V0][0];
                                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                    c.sd((c.g[T0][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                                    c.g[V1][0] = c.lb((c.g[T2][0] as u32).wrapping_add(0x8));
                                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x20));
                                    c.mtc1(3, 0);
                                    c.cvt_s_w(0, 0);
                                    c.mul_s(0, 0, 20);
                                    c.add_s(21, 21, 0);
                                    break 'b_378b1c;
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                            if c.g[V0][0] != 0u64 {
                                c.g[V1][0] = c.lbu(c.g[S0][0] as u32);
                                if event_due(c) {
                                    deliver_event_here(c, 0x003788e0);
                                }
                                continue 'l_3788e0;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                c.g[V1][0] = sx((c.g[T4][0] as u32) << 1);
                                if t {
                                    break 'b_378e54;
                                } else {
                                    break 'b_378b30;
                                }
                            }
                        }
                    }
                }
            }
            c.cycles += 3;
            c.g[V0][0] = c.lb(c.g[S0][0] as u32);
            let t = c.g[V0][0] == 0u64;
            c.g[V1][0] = sx((c.g[T4][0] as u32) << 1);
            if t {
                break 'b_378e54;
            } else {
                c.cycles += 7;
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 7);
                c.g[T5][0] = 0xc;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 6);
                c.g[T6][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6b30));
                c.g[V1][0] = c.lbu(c.g[S0][0] as u32);
                'l_378b58: loop {
                    'b_378be8: {
                        'b_378b70: {
                            c.cycles += 4;
                            c.g[T2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[T2][0] as i64)) as u64;
                            let t = c.g[V0][0] == 0u64;
                            c.g[T1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                            if t {
                                break 'b_378b70;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                c.g[T2][0] = 0u64;
                                if t {
                                    break 'b_378be8;
                                } else {
                                    break 'b_378b70;
                                }
                            }
                        }
                        'b_378b9c: {
                            c.cycles += 4;
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                            c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                            if c.g[V0][0] != 0u64 {
                                c.g[A2][0] = c.lw(c.g[S1][0] as u32);
                                break 'b_378b9c;
                            } else {
                                c.cycles += 7;
                                c.mult(0, 3, 3, 13);
                                c.mult(0, 10, 10, 13);
                                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                c.g[T1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                let t = true;
                                c.g[T2][0] =
                                    sx((c.g[V0][0] as u32).wrapping_sub(c.g[T2][0] as u32));
                                if t {
                                    break 'b_378be8;
                                } else {
                                    break 'b_378b9c;
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[T2][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[T2][0] as u32));
                        c.g[T8][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        c.g[T1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                        c.g[A3][0] = 0xc;
                        c.g[V0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                        'l_378bb0: loop {
                            c.cycles += 6;
                            c.g[A1][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                            c.mult(0, 4, 5, 7);
                            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T8][0] as u32));
                            c.g[A0][0] = c.lhu(c.g[V0][0] as u32);
                            if c.g[V1][0] == c.g[A0][0] {
                                c.g[T2][0] = c.g[V0][0];
                                break 'b_378be8;
                            } else {
                                'b_378bd8: {
                                    c.cycles += 3;
                                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
                                    if c.g[V0][0] == 0u64 {
                                        c.g[T2][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                        break 'b_378bd8;
                                    } else {
                                        c.cycles += 1;
                                        c.g[A2][0] = c.g[A1][0];
                                        break 'b_378bd8;
                                    }
                                }
                                c.cycles += 3;
                                c.g[V0][0] = ((c.g[T2][0] as i64) < (c.g[A2][0] as i64)) as u64;
                                let t = c.g[V0][0] != 0u64;
                                c.g[V0][0] =
                                    sx((c.g[T2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x00378bb0);
                                    }
                                    continue 'l_378bb0;
                                } else {
                                    c.cycles += 1;
                                    c.g[T2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                    break 'b_378be8;
                                }
                            }
                        }
                    }
                    'b_378e44: {
                        c.cycles += 2;
                        let t = c.g[T2][0] == 0u64;
                        c.g[S0][0] = c.g[T1][0];
                        if t {
                            break 'b_378e44;
                        } else {
                            c.cycles += 149;
                            c.g[V1][0] = c.lhu((c.g[T2][0] as u32).wrapping_add(0x4));
                            c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
                            c.g[V0][0] = c.lhu((c.g[T2][0] as u32).wrapping_add(0x6));
                            c.mtc1(3, 0);
                            c.cvt_s_w(0, 0);
                            c.mtc1(2, 1);
                            c.cvt_s_w(1, 1);
                            c.mul_s(0, 0, 23);
                            c.mul_s(1, 1, 22);
                            c.swc1(0, c.g[SP][0] as u32);
                            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                            c.g[A0][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x2));
                            c.g[A1][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x3));
                            c.g[V0][0] = c.lhu((c.g[T2][0] as u32).wrapping_add(0x4));
                            c.g[V1][0] = c.lhu((c.g[T2][0] as u32).wrapping_add(0x6));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                            c.mtc1(2, 1);
                            c.cvt_s_w(1, 1);
                            c.mtc1(3, 0);
                            c.cvt_s_w(0, 0);
                            c.mul_s(1, 1, 23);
                            c.mul_s(0, 0, 22);
                            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                            c.g[V0][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x2));
                            c.g[V1][0] = c.lbu((c.g[T2][0] as u32).wrapping_add(0x3));
                            c.mtc1(2, 2);
                            c.cvt_s_w(2, 2);
                            c.mtc1(3, 3);
                            c.cvt_s_w(3, 3);
                            c.mul_s(2, 2, 20);
                            c.mul_s(3, 3, 24);
                            c.mul_s(2, 2, 7);
                            c.mul_s(3, 3, 7);
                            c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                            c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x24));
                            c.g[V0][0] = c.lb((c.g[T2][0] as u32).wrapping_add(0x9));
                            c.g[V1][0] = c.lb((c.g[T2][0] as u32).wrapping_add(0xa));
                            c.mtc1(2, 1);
                            c.cvt_s_w(1, 1);
                            c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x48));
                            c.mtc1(3, 0);
                            c.cvt_s_w(0, 0);
                            c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x4c));
                            c.mul_s(1, 1, 20);
                            c.mul_s(0, 0, 24);
                            c.add_s(1, 21, 1);
                            c.add_s(0, 26, 0);
                            c.add_s(1, 1, 2);
                            c.add_s(0, 0, 3);
                            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x40));
                            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x44));
                            c.lqc2(8, (c.g[SP][0] as u32).wrapping_add(0x40));
                            c.lqc2(4, c.g[T6][0] as u32);
                            c.lqc2(5, (c.g[T6][0] as u32).wrapping_add(0x10));
                            c.lqc2(6, (c.g[T6][0] as u32).wrapping_add(0x20));
                            c.lqc2(7, (c.g[T6][0] as u32).wrapping_add(0x30));
                            c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                            c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                            c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                            c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                            c.sqc2(12, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.lwc1(5, (c.g[S2][0] as u32).wrapping_add(0x6af0));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x20));
                            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x5c));
                            c.mul_s(5, 5, 1);
                            c.lwc1(4, (c.g[S2][0] as u32).wrapping_add(0x6b04));
                            c.div_s(0, 6, 0);
                            c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x24));
                            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x54));
                            c.mul_s(4, 4, 3);
                            c.mul_s(1, 1, 0);
                            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x5c));
                            c.mul_s(2, 2, 0);
                            c.mul_s(5, 5, 0);
                            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.mul_s(4, 4, 0);
                            c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x54));
                            c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x64));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x68), 0u64);
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x6c), 0u64);
                            c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                            c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x80));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x80));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                            c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                            c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x90));
                            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                            c.lq(4, (c.g[SP][0] as u32).wrapping_add(0x90));
                            c.mfc1(5, 0);
                            c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                            c.g[V0][0] = c.g[A1][0];
                            c.sq(4, (c.g[SP][0] as u32).wrapping_add(0x80));
                            c.g[V0][0] = c.g[V0][0] << 32;
                            c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                            c.sd(c.g[T0][0] as u32, c.g[V1][0]);
                            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x7c));
                            c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x78));
                            c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x74));
                            c.mul_s(2, 2, 0);
                            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x70));
                            c.cvt_w_s(0, 3);
                            c.mfc1(2, 0);
                            c.cvt_w_s(0, 1);
                            c.mfc1(4, 0);
                            c.cvt_w_s(0, 2);
                            c.mfc1(3, 0);
                            c.g[V0][0] = c.g[V0][0] << 16;
                            c.g[V0][0] = c.g[A0][0] | c.g[V0][0];
                            c.g[V1][0] = c.g[V1][0] << 32;
                            c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                            c.sd((c.g[T0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14));
                            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                            c.g[V1][0] = c.g[V1][0] << 32;
                            c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                            c.sd((c.g[T0][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x8c));
                            c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x88));
                            c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x84));
                            c.mul_s(2, 2, 0);
                            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x80));
                            c.cvt_w_s(0, 3);
                            c.mfc1(2, 0);
                            c.cvt_w_s(0, 1);
                            c.mfc1(4, 0);
                            c.cvt_w_s(0, 2);
                            c.mfc1(3, 0);
                            c.g[V0][0] = c.g[V0][0] << 16;
                            c.g[V0][0] = c.g[A0][0] | c.g[V0][0];
                            c.g[V1][0] = c.g[V1][0] << 32;
                            c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                            c.sd((c.g[T0][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x20));
                            c.g[V0][0] = c.lb((c.g[T2][0] as u32).wrapping_add(0x8));
                            c.mtc1(2, 0);
                            c.cvt_s_w(0, 0);
                            c.mul_s(0, 0, 20);
                            c.add_s(21, 21, 0);
                            c.g[S0][0] = c.g[T1][0];
                            break 'b_378e44;
                        }
                    }
                    c.cycles += 3;
                    c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                    if c.g[V0][0] != 0u64 {
                        c.g[V1][0] = c.lbu(c.g[S0][0] as u32);
                        if event_due(c) {
                            deliver_event_here(c, 0x00378b58);
                        }
                        continue 'l_378b58;
                    } else {
                        c.cycles += 1;
                        c.g[V1][0] = sx((c.g[T4][0] as u32) << 1);
                        break 'b_378e54;
                    }
                }
            }
        }
        'b_378fec: {
            c.cycles += 69;
            c.g[A1][0] = 0x50000000;
            c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3));
            c.g[V0][0] = 0x10000000;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
            c.g[A0][0] = c.g[A0][0] | c.g[A1][0];
            c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
            c.g[A2][0] = 0x56;
            c.g[A0][0] = c.g[A0][0] << 32;
            c.g[V0][0] = 0x24000000;
            c.g[V0][0] = c.g[V0][0] << 32;
            c.g[V0][0] = c.g[V0][0] | 0x1;
            c.g[A1][0] = 0x10;
            c.sd((c.g[T3][0] as u32).wrapping_add(0x30), c.g[A2][0]);
            c.sd(c.g[T3][0] as u32, c.g[V1][0]);
            c.g[A3][0] = 0x8800;
            c.g[A3][0] = c.g[A3][0] << 47;
            c.sd((c.g[T3][0] as u32).wrapping_add(0x18), c.g[A0][0]);
            c.g[V1][0] = c.g[T4][0] | 0x8000;
            c.sd((c.g[T3][0] as u32).wrapping_add(0x20), c.g[V0][0]);
            c.g[A3][0] = c.g[V1][0] | c.g[A3][0];
            c.sd((c.g[T3][0] as u32).wrapping_add(0x28), c.g[A1][0]);
            c.g[V0][0] = 0xfff0000;
            c.sd((c.g[T3][0] as u32).wrapping_add(0x8), 0u64);
            c.g[V1][0] = 0x5252;
            c.sd((c.g[T3][0] as u32).wrapping_add(0x10), 0u64);
            c.g[V0][0] = c.g[V0][0] | 0xffff;
            c.g[AT][0] = 0x434c0000;
            c.mtc1(1, 0);
            c.g[T1][0] = c.g[T0][0] & c.g[V0][0];
            c.lwc1(2, (c.g[S3][0] as u32).wrapping_add(0x8));
            c.g[T0][0] = sx((c.g[T1][0] as u32).wrapping_add(0x10));
            c.lwc1(3, (c.g[S3][0] as u32).wrapping_add(0xc));
            c.lwc1(1, (c.g[S3][0] as u32).wrapping_add(0x4));
            c.mul_s(2, 2, 0);
            c.lwc1(5, c.g[S3][0] as u32);
            c.mul_s(3, 3, 0);
            c.sd((c.g[T3][0] as u32).wrapping_add(0x48), c.g[V1][0]);
            c.mul_s(1, 1, 0);
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 6);
            c.cvt_w_s(0, 2);
            c.mfc1(2, 0);
            c.g[AT][0] = 0x43000000;
            c.mtc1(1, 4);
            c.cvt_w_s(0, 3);
            c.mfc1(4, 0);
            c.mfc1(3, 6);
            c.mul_s(5, 5, 4);
            c.sd((c.g[T3][0] as u32).wrapping_add(0x40), c.g[A3][0]);
            c.g[A1][0] = c.g[V1][0];
            c.cvt_w_s(0, 1);
            c.mfc1(6, 0);
            c.g[V0][0] = c.g[V0][0] << 8;
            c.cvt_w_s(0, 5);
            c.mfc1(3, 0);
            c.g[A0][0] = c.g[A0][0] << 16;
            c.g[A1][0] = c.g[A1][0] << 32;
            c.g[V0][0] = c.g[A2][0] | c.g[V0][0];
            c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
            c.g[V1][0] = c.g[V1][0] << 24;
            c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
            c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
            c.sd((c.g[T3][0] as u32).wrapping_add(0x38), c.g[V0][0]);
            c.sw((c.g[S2][0] as u32).wrapping_add(0x5a00), c.g[T0][0]);
            c.g[A3][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18f0));
            c.g[V0][0] = c.lw(c.g[A3][0] as u32);
            c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[T0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xe84));
            if t {
                break 'b_378fec;
            } else {
                c.cycles += 33;
                c.g[A1][0] = 0x60000;
                c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[A1][0] = c.g[A1][0] | 0x8000;
                c.g[V1][0] = 0xffffffffffffffe0;
                c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc4));
                c.g[A2][0] = sx((c.g[A3][0] as u32).wrapping_add(0x80));
                c.g[V1][0] = 0x30000000;
                c.g[V0][0] = c.g[V0][0] & 0x1f;
                c.g[A2][0] = c.g[A2][0] | c.g[V1][0];
                c.g[A0][0] = c.g[A0][0] | c.g[V0][0];
                c.sw((c.g[T0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                c.g[V0][0] = sx((c.g[V1][0] as u32) << 7);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                c.ldl(3, (c.g[T0][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[T0][0] as u32);
                c.ldl(5, (c.g[T0][0] as u32).wrapping_add(0xf));
                c.ldr(5, (c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[A2][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                c.sdr(3, c.g[V0][0] as u32);
                c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0xf));
                c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x8));
                c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[T7][0]);
                c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), 0u64);
                break 'b_378fec;
            }
        }
        c.cycles += 14;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lwc1(26, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lwc1(25, (c.g[SP][0] as u32).wrapping_add(0x118));
        c.lwc1(24, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x108));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0xf8));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x130));
        c.pc = t;
        return Ok(());
    });
}

/// `DrawShadowVolume` (0x00386e78): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn draw_shadow_volume(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_386f4c: {
            c.cycles += 48;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x110));
            c.g[T9][0] = c.g[A0][0];
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[V0][0] = 0x500000;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
            c.g[A0][0] = 0xfffffffffffffc1f;
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
            c.g[S6][0] = c.g[A1][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.g[A3][0] = 0xfffffffffffffc3f;
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x100));
            c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
            c.g[T3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1420));
            c.ldl(8, (c.g[T3][0] as u32).wrapping_add(0x7));
            c.ldr(8, c.g[T3][0] as u32);
            c.ldl(9, (c.g[T3][0] as u32).wrapping_add(0xf));
            c.ldr(9, (c.g[T3][0] as u32).wrapping_add(0x8));
            c.g[T2][0] = c.lw((c.g[T3][0] as u32).wrapping_add(0x10));
            c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
            c.sdr(8, c.g[V1][0] as u32);
            c.sdl(9, (c.g[V1][0] as u32).wrapping_add(0xf));
            c.sdr(9, (c.g[V1][0] as u32).wrapping_add(0x8));
            c.sw((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T2][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[A2][0]);
            c.g[T0][0] = 0xffffffffc0000000;
            c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
            c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
            c.g[V0][0] = c.g[V0][0] | 0x60;
            c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            c.g[A1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
            c.g[V0][0] = c.lw(c.g[A1][0] as u32);
            c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
            c.g[V0][0] = c.g[V0][0] | 0xc0;
            c.sw(c.g[A1][0] as u32, c.g[V0][0]);
            c.g[A0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
            c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
            c.sw((c.g[A0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x6b90));
            if c.g[V1][0] != 0u64 {
                c.g[T0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
                break 'b_386f4c;
            } else {
                c.cycles += 5;
                c.g[A0][0] = c.g[T9][0];
                c.g[RA][0] = sx(0x00386f44);
                c.sq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                Callee {
                    addr: 0x0037d968,
                    f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                }
                .call(c, 0x00386f44)?;
                c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[T0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
                break 'b_386f4c;
            }
        }
        'b_387264: {
            'b_38725c: {
                c.cycles += 192;
                c.g[V1][0] = 0xffffffffffbf0000;
                c.g[V1][0] = c.g[V1][0] | 0xffff;
                c.g[A0][0] = 0x400000;
                c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                c.g[A1][0] = 0xfffffffffe7f0000;
                c.g[A1][0] = c.g[A1][0] | 0xffff;
                c.g[S0][0] = 0x1000000;
                c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                c.g[A2][0] = 0xffffffffffcf0000;
                c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                c.g[A2][0] = c.g[A2][0] | 0xffff;
                c.sw((c.g[T0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                c.g[A3][0] = 0xfffffffffff00000;
                c.g[A3][0] = c.g[A3][0] | 0xfff;
                c.g[T0][0] = 0xffffffffffffff83;
                c.g[A0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                c.g[V0][0] = c.g[V0][0] | c.g[S0][0];
                c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                c.g[A0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                c.g[A1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                c.g[V0][0] = c.g[V0][0] | 0x14;
                c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x14e4));
                c.g[A0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[V1][0] = sx((c.g[T9][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xf50));
                c.sh((c.g[A0][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x10d8));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x50));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x54));
                c.g[A0][0] = sx((c.g[T9][0] as u32).wrapping_add(c.g[A0][0] as u32));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x00387000);
                c.sq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                call_ptr(c, t, 0x00387000)?;
                c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S5][0] = c.g[V0][0];
                c.g[FP][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a94));
                c.g[A1][0] = 0u64;
                c.g[V0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a84));
                c.g[A0][0] = c.g[FP][0];
                c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a80));
                c.sw((c.g[SP][0] as u32).wrapping_add(0x40), c.g[V1][0]);
                c.g[A2][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a00));
                c.sw((c.g[SP][0] as u32).wrapping_add(0x44), c.g[A2][0]);
                c.g[RA][0] = sx(0x00387034);
                c.g[A2][0] = 0x30;
                call_ptr(c, 0x003e6448, 0x00387034)?;
                c.g[T2][0] = 0xffffffffffffffff;
                c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[V1][0] = ((c.g[T2][0] as i64) < (c.g[S5][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x3f));
                c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[S5][0];
                }
                c.g[A0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a00));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 6) as u32);
                c.g[A1][0] = 0x30000000;
                c.g[V1][0] = c.g[A3][0] << 32;
                c.g[A0][0] = c.g[A0][0] | c.g[A1][0];
                c.g[V0][0] = c.g[V0][0] << 16;
                c.g[V1][0] = c.g[V1][0] >> 32;
                c.g[A3][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x30));
                c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                c.g[A2][0] = 0x6;
                c.sw(c.g[FP][0] as u32, c.g[A1][0]);
                c.g[V0][0] = 0xffffffffffffffff;
                c.g[V0][0] = c.g[V0][0] << 40;
                c.g[V0][0] = c.g[V0][0] >> 8;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[A2][0]);
                c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0xc), c.g[A3][0]);
                c.g[T3][0] = 0x1;
                c.g[T0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
                c.g[T1][0] = 0xc;
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[T4][0] = 0x4c;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[T0][0]);
                c.g[A1][0] = 0x4e;
                c.g[S0][0] = c.g[V0][0] | c.g[S0][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x20), c.g[T1][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x4), c.g[A0][0]);
                c.g[S0][0] = c.g[S0][0] << 32;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x18), c.g[T3][0]);
                c.g[V0][0] = 0x8000;
                c.g[V0][0] = c.g[V0][0] << 17;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x1c), c.g[T3][0]);
                c.g[S0][0] = c.g[S0][0] >> 32;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x24), 0u64);
                c.g[S0][0] = c.g[S0][0] | c.g[V0][0];
                c.sd((c.g[A0][0] as u32).wrapping_add(0x30), c.g[V1][0]);
                c.g[A3][0] = 0x30000;
                c.g[T0][0] = 0x47;
                c.g[A2][0] = 0xffffffffffff0000;
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[A2][0] = c.g[A2][0] | 0xfffb;
                c.g[T1][0] = 0x8000;
                c.g[T1][0] = c.g[T1][0] << 45;
                c.g[T5][0] = 0xe;
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[T4][0]);
                c.g[T6][0] = 0x50000000;
                c.g[T7][0] = 0x4;
                c.g[T4][0] = 0x1000000;
                c.g[T4][0] = c.g[T4][0] | 0x101;
                c.g[T4][0] = c.g[T4][0] << 32;
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[S0][0]);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[A1][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[T0][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[A3][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x2c));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A3][0] as u32));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[A0][0] = c.g[A0][0] & c.g[A2][0];
                c.g[V1][0] = ((c.g[T2][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[A1][0];
                }
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[A0][0]);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
                c.sd(c.g[A3][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[T5][0]);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                c.sd(c.g[V1][0] as u32, 0u64);
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[A1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = ((c.g[T2][0] as i64) < (c.g[A0][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[A0][0];
                }
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[V0][0] = c.g[V0][0] & 0xff;
                c.g[V0][0] = c.g[V0][0] | c.g[T6][0];
                c.g[V0][0] = c.g[V0][0] << 32;
                c.sd((c.g[A1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[T3][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x24), c.g[T7][0]);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x28), 0u64);
                c.lq(2, (c.g[T9][0] as u32).wrapping_add(0x5840));
                c.sq(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.lw(c.g[FP][0] as u32);
                c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.lq(2, (c.g[T9][0] as u32).wrapping_add(0x5850));
                c.sq(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.sd(c.g[A0][0] as u32, c.g[T4][0]);
                c.g[T2][0] = ((c.g[T2][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[T2][0] != 0 {
                    c.g[V0][0] = c.g[A1][0];
                }
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x28));
                c.g[V0][0] = c.g[V0][0] & 0xff;
                c.g[A2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x24));
                c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x8));
                let t = c.g[A0][0] == 0u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 16);
                if t {
                    break 'b_38725c;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = c.g[V0][0] | 0x8000;
                    c.g[V1][0] = 0x6c000000;
                    let t = true;
                    c.g[V0][0] = c.g[A2][0] | c.g[V0][0];
                    if t {
                        break 'b_387264;
                    } else {
                        break 'b_38725c;
                    }
                }
            }
            c.cycles += 2;
            c.g[V0][0] = c.g[A2][0] | c.g[V0][0];
            c.g[V1][0] = 0x6c000000;
            break 'b_387264;
        }
        'b_3876d8: {
            'b_3876d0: {
                c.cycles += 279;
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.g[V0][0] = c.g[V0][0] << 32;
                c.sd(c.g[A1][0] as u32, c.g[V0][0]);
                c.g[S1][0] = 0xfff0000;
                c.g[S1][0] = c.g[S1][0] | 0xffff;
                c.mtc1(0, 20);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[A0][0] = c.g[T9][0];
                c.g[T2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
                c.g[A1][0] = c.g[S6][0];
                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[A3][0] = 0u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[T2][0] as u32));
                c.g[T0][0] = 0x1;
                c.g[V1][0] = sx((c.g[V0][0] as u32) >> 31);
                c.g[T1][0] = 0u64;
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 3) as u32);
                c.mov_s(12, 20);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.mov_s(13, 20);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                c.g[V1][0] = 0x10000000;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                c.g[S3][0] = 0x1;
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.g[S0][0] = 0xffffffffffffffff;
                c.sd(c.g[T2][0] as u32, c.g[V0][0]);
                c.g[S2][0] = 0xffffffffffff0000;
                c.g[S2][0] = c.g[S2][0] | 0xfffb;
                c.g[S4][0] = 0x8000;
                c.g[S4][0] = c.g[S4][0] << 45;
                c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sw(c.g[FP][0] as u32, 0u64);
                c.g[V0][0] = c.g[V0][0] & c.g[S1][0];
                c.sw((c.g[T9][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
                c.g[RA][0] = sx(0x00387300);
                c.sq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                Callee {
                    addr: 0x00386d10,
                    f: ee::s12::PS2GraphicsMan_DrawShadowMeshPass,
                }
                .call(c, 0x00387300)?;
                c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A0][0] = 0x30000000;
                c.g[A2][0] = 0xc;
                c.g[T2][0] = 0x8800;
                c.g[T2][0] = c.g[T2][0] << 45;
                c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a00));
                c.g[T3][0] = 0x6;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[T4][0] = 0x50000;
                c.g[V1][0] = c.g[V1][0] | c.g[A0][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x18), c.g[S3][0]);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.g[T5][0] = 0x1;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x1c), c.g[S3][0]);
                c.g[A0][0] = c.g[T9][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x20), c.g[A2][0]);
                c.g[A1][0] = c.g[S6][0];
                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[A3][0] = 0u64;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x24), 0u64);
                c.g[T0][0] = 0x1;
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), 0u64);
                c.g[T1][0] = 0u64;
                c.mov_s(12, 20);
                c.mov_s(13, 20);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[T2][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[T3][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[T3][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                c.g[T2][0] = sx((c.g[V1][0] as u32).wrapping_add(0x30));
                c.sw((c.g[FP][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                c.sw(c.g[FP][0] as u32, c.g[T2][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[T3][0]);
                c.g[T2][0] = 0x4a;
                c.sd((c.g[V1][0] as u32).wrapping_add(0x30), c.g[T4][0]);
                c.g[V1][0] = 0x47;
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T5][0]);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[T2][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[T4][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[T2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x2c));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[T4][0] as u32));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.g[T3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[T2][0] = c.g[T2][0] & c.g[S2][0];
                c.g[V1][0] = ((c.g[S0][0] as i64) < (c.g[T3][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[T3][0];
                }
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[T2][0]);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[T3][0] = 0xe;
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[V0][0] = c.g[V0][0] | c.g[S4][0];
                c.sd(c.g[T4][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[T3][0]);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                c.sd(c.g[V1][0] as u32, 0u64);
                c.g[T2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[T3][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = ((c.g[S0][0] as i64) < (c.g[T2][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[T2][0];
                }
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[V1][0] = 0x50000000;
                c.g[V0][0] = c.g[V0][0] & 0xff;
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.g[V0][0] = c.g[V0][0] << 32;
                c.sd((c.g[T3][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.g[T3][0] = 0x10000000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[T2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[T2][0] as u32));
                c.g[V1][0] = sx((c.g[V0][0] as u32) >> 31);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 3) as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                c.g[V0][0] = c.g[V0][0] | c.g[T3][0];
                c.sd(c.g[T2][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sw(c.g[FP][0] as u32, 0u64);
                c.g[V0][0] = c.g[V0][0] & c.g[S1][0];
                c.sw((c.g[T9][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
                c.g[RA][0] = sx(0x00387498);
                c.sq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                Callee {
                    addr: 0x00386d10,
                    f: ee::s12::PS2GraphicsMan_DrawShadowMeshPass,
                }
                .call(c, 0x00387498)?;
                c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[V0][0] = 0xc;
                c.g[A2][0] = 0x30000000;
                c.g[T3][0] = 0x8800;
                c.g[T3][0] = c.g[T3][0] << 45;
                c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a00));
                c.g[A1][0] = 0x1000000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x20), c.g[V0][0]);
                c.g[A3][0] = 0x4e;
                c.g[V1][0] = c.g[V1][0] | c.g[A2][0];
                c.g[T0][0] = 0x30000;
                c.g[T0][0] = c.g[T0][0] | 0xc000;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.g[T1][0] = 0x4;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[A1][0] = c.g[A0][0] | c.g[A1][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                c.g[A1][0] = c.g[A1][0] << 32;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x18), c.g[S3][0]);
                c.g[A1][0] = c.g[A1][0] >> 32;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x1c), c.g[S3][0]);
                c.g[T2][0] = 0x1000000;
                c.g[T2][0] = c.g[T2][0] | 0x101;
                c.g[T2][0] = c.g[T2][0] << 32;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x24), 0u64);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[T3][0]);
                c.g[V0][0] = 0x6;
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[V0][0]);
                c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x30));
                c.sw((c.g[FP][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                c.sw(c.g[FP][0] as u32, c.g[A0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[A2][0]);
                c.g[A0][0] = 0x4a;
                c.sd((c.g[V1][0] as u32).wrapping_add(0x30), c.g[A1][0]);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T0][0]);
                c.g[V1][0] = 0x47;
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[A2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x2c));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A2][0] as u32));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[A0][0] = c.g[A0][0] & c.g[S2][0];
                c.g[V1][0] = ((c.g[S0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[A1][0];
                }
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[A0][0]);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[A1][0] = 0xe;
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[S4][0] = c.g[V0][0] | c.g[S4][0];
                c.sd(c.g[A2][0] as u32, c.g[S4][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.g[A2][0] = 0x50000000;
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[A1][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd(c.g[V1][0] as u32, 0u64);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[A1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = ((c.g[S0][0] as i64) < (c.g[A0][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[A0][0];
                }
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[V0][0] = c.g[V0][0] & 0xff;
                c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
                c.g[V0][0] = c.g[V0][0] << 32;
                c.sd((c.g[A1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[S3][0]);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x24), c.g[T1][0]);
                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x28), 0u64);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x18));
                c.lwc1(0, (c.g[T9][0] as u32).wrapping_add(0x5840));
                c.lwc1(1, (c.g[T9][0] as u32).wrapping_add(0x5844));
                c.lwc1(2, (c.g[T9][0] as u32).wrapping_add(0x584c));
                c.lwc1(3, (c.g[T9][0] as u32).wrapping_add(0x5850));
                c.lwc1(4, (c.g[T9][0] as u32).wrapping_add(0x5854));
                c.lwc1(5, (c.g[T9][0] as u32).wrapping_add(0x585c));
                c.swc1(0, c.g[SP][0] as u32);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xc));
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x14));
                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x1c));
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.lq(2, c.g[SP][0] as u32);
                c.sq(2, c.g[V1][0] as u32);
                c.g[A0][0] = c.lw(c.g[FP][0] as u32);
                c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.sq(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[A1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A1][0] as u32));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.sd(c.g[A1][0] as u32, c.g[T2][0]);
                c.g[S0][0] = ((c.g[S0][0] as i64) < (c.g[A0][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[S0][0] != 0 {
                    c.g[V0][0] = c.g[A0][0];
                }
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x28));
                c.g[V0][0] = c.g[V0][0] & 0xff;
                c.g[A1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x24));
                c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(0x8));
                let t = c.g[A0][0] == 0u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 16);
                if t {
                    break 'b_3876d0;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = c.g[V0][0] | 0x8000;
                    c.g[V1][0] = 0x6c000000;
                    let t = true;
                    c.g[V0][0] = c.g[A1][0] | c.g[V0][0];
                    if t {
                        break 'b_3876d8;
                    } else {
                        break 'b_3876d0;
                    }
                }
            }
            c.cycles += 2;
            c.g[V0][0] = c.g[A1][0] | c.g[V0][0];
            c.g[V1][0] = 0x6c000000;
            break 'b_3876d8;
        }
        'b_387854: {
            c.cycles += 88;
            c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
            c.g[V0][0] = c.g[V0][0] << 32;
            c.sd(c.g[A2][0] as u32, c.g[V0][0]);
            c.g[T4][0] = 0x10000000;
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[T2][0] = 0xfff0000;
            c.g[V0][0] = c.lw(c.g[FP][0] as u32);
            c.g[T2][0] = c.g[T2][0] | 0xffff;
            c.g[T3][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
            c.g[A0][0] = c.g[T9][0];
            c.mtc1(0, 12);
            c.g[A1][0] = c.g[S6][0];
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[T3][0] as u32));
            c.g[A3][0] = 0u64;
            c.g[V1][0] = sx((c.g[V0][0] as u32) >> 31);
            c.g[T0][0] = 0x1;
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 3) as u32);
            c.g[T1][0] = 0u64;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.mov_s(13, 12);
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
            c.g[V0][0] = c.g[V0][0] | c.g[T4][0];
            c.sd(c.g[T3][0] as u32, c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
            c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
            c.g[V0][0] = c.lw(c.g[FP][0] as u32);
            c.sw(c.g[FP][0] as u32, 0u64);
            c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
            c.sw((c.g[T9][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
            c.g[RA][0] = sx(0x00387758);
            c.sq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
            Callee {
                addr: 0x00386d10,
                f: ee::s12::PS2GraphicsMan_DrawShadowMeshPass,
            }
            .call(c, 0x00387758)?;
            c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[V0][0] = 0x30000000;
            c.g[T5][0] = 0x1;
            c.g[V1][0] = 0xc;
            c.g[A0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a00));
            c.g[T4][0] = 0xffffffffffffffff;
            c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
            c.g[A2][0] = 0x8800;
            c.g[A2][0] = c.g[A2][0] << 45;
            c.g[A0][0] = c.g[A0][0] | c.g[V0][0];
            c.sw((c.g[FP][0] as u32).wrapping_add(0x20), c.g[V1][0]);
            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
            c.sw((c.g[FP][0] as u32).wrapping_add(0x4), c.g[A0][0]);
            c.sw(c.g[FP][0] as u32, c.g[V0][0]);
            c.g[V1][0] = ((c.g[T4][0] as i64) < (c.g[S5][0] as i64)) as u64;
            c.sw((c.g[FP][0] as u32).wrapping_add(0x18), c.g[T5][0]);
            c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x3f));
            c.sw((c.g[FP][0] as u32).wrapping_add(0x1c), c.g[T5][0]);
            if c.g[V1][0] != 0 {
                c.g[V0][0] = c.g[S5][0];
            }
            c.sw((c.g[FP][0] as u32).wrapping_add(0x24), 0u64);
            c.g[V1][0] = 0x6;
            c.sd((c.g[A0][0] as u32).wrapping_add(0x10), 0u64);
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 6) as u32);
            c.g[T0][0] = 0x50000;
            c.g[A0][0] = c.lw(c.g[FP][0] as u32);
            c.g[V0][0] = c.g[V0][0] << 16;
            c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[T1][0] = 0x47;
            c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[A2][0]);
            c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[V1][0]);
            c.g[A1][0] = c.g[A3][0] << 32;
            c.g[V1][0] = c.lw(c.g[FP][0] as u32);
            c.g[A1][0] = c.g[A1][0] >> 32;
            c.g[A1][0] = c.g[A1][0] | c.g[V0][0];
            c.g[A3][0] = 0x4c;
            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x30));
            c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
            c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
            c.sw(c.g[FP][0] as u32, c.g[V0][0]);
            c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[A0][0]);
            c.sw((c.g[FP][0] as u32).wrapping_add(0xc), c.g[A2][0]);
            c.sd((c.g[V1][0] as u32).wrapping_add(0x30), c.g[A1][0]);
            c.g[V0][0] = c.lw(c.g[FP][0] as u32);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[A3][0]);
            c.g[V1][0] = c.lw(c.g[FP][0] as u32);
            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
            c.sw(c.g[FP][0] as u32, c.g[V0][0]);
            c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T0][0]);
            c.g[V0][0] = c.lw(c.g[FP][0] as u32);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[T1][0]);
            c.g[A1][0] = c.lw(c.g[FP][0] as u32);
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x10));
            c.sw(c.g[FP][0] as u32, c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x14dc));
            let t = c.g[V1][0] == 0u64;
            c.g[A0][0] = 0x4a;
            if t {
                break 'b_387854;
            } else {
                c.cycles += 7;
                c.g[V0][0] = 0x1;
                c.sd((c.g[A1][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                break 'b_387854;
            }
        }
        'b_387990: {
            'b_387988: {
                c.cycles += 73;
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[A1][0] = 0xffffffffffff0000;
                c.g[A3][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.g[A1][0] = c.g[A1][0] | 0xfffb;
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x2c));
                c.g[T0][0] = 0x8000;
                c.g[T0][0] = c.g[T0][0] << 45;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[A3][0] as u32));
                c.g[T1][0] = 0xe;
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[A0][0] = c.g[A0][0] & c.g[A1][0];
                c.g[V1][0] = ((c.g[T4][0] as i64) < (c.g[A2][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[A2][0];
                }
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[A0][0]);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[A2][0] = 0x50000000;
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[T2][0] = 0x4;
                c.g[V0][0] = c.g[V0][0] | c.g[T0][0];
                c.g[T3][0] = 0x1000000;
                c.g[T3][0] = c.g[T3][0] | 0x101;
                c.g[T3][0] = c.g[T3][0] << 32;
                c.sd(c.g[A3][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[T1][0]);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                c.sd(c.g[V1][0] as u32, 0u64);
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[V1][0] = ((c.g[T4][0] as i64) < (c.g[A0][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[A0][0];
                }
                c.g[A1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[V0][0] = c.g[V0][0] & 0xff;
                c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
                c.g[V0][0] = c.g[V0][0] << 32;
                c.sd((c.g[A1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[T5][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x24), c.g[T2][0]);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x28), 0u64);
                c.lq(2, (c.g[T9][0] as u32).wrapping_add(0x5840));
                c.sq(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.lw(c.g[FP][0] as u32);
                c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.lq(2, (c.g[T9][0] as u32).wrapping_add(0x5850));
                c.sq(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.sd(c.g[A0][0] as u32, c.g[T3][0]);
                c.g[V1][0] = ((c.g[T4][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[A1][0];
                }
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x28));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.g[V0][0] & 0xff;
                c.g[A2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x24));
                c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x8));
                let t = c.g[A0][0] == 0u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 16);
                if t {
                    break 'b_387988;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = c.g[V0][0] | 0x8000;
                    c.g[V1][0] = 0x6c000000;
                    let t = true;
                    c.g[V0][0] = c.g[A2][0] | c.g[V0][0];
                    if t {
                        break 'b_387990;
                    } else {
                        break 'b_387988;
                    }
                }
            }
            c.cycles += 2;
            c.g[V0][0] = c.g[A2][0] | c.g[V0][0];
            c.g[V1][0] = 0x6c000000;
            break 'b_387990;
        }
        'b_387d84: {
            c.cycles += 65;
            c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
            c.g[V0][0] = c.g[V0][0] << 32;
            c.sd(c.g[A1][0] as u32, c.g[V0][0]);
            c.g[T3][0] = 0x10000000;
            c.g[S7][0] = 0xfff0000;
            c.g[A0][0] = c.g[T9][0];
            c.g[T2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
            c.g[S7][0] = c.g[S7][0] | 0xffff;
            c.g[V0][0] = c.lw(c.g[FP][0] as u32);
            c.g[A1][0] = c.g[S6][0];
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[A3][0] = 0x2;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[T2][0] as u32));
            c.g[T0][0] = 0u64;
            c.g[V1][0] = sx((c.g[V0][0] as u32) >> 31);
            c.g[T1][0] = 0x1;
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 3) as u32);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
            c.g[V0][0] = c.g[V0][0] | c.g[T3][0];
            c.sd(c.g[T2][0] as u32, c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
            c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
            c.g[V0][0] = c.lw(c.g[FP][0] as u32);
            c.sw(c.g[FP][0] as u32, 0u64);
            c.g[V0][0] = c.g[V0][0] & c.g[S7][0];
            c.sw((c.g[T9][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
            c.g[RA][0] = sx(0x00387a08);
            c.sq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
            Callee {
                addr: 0x00386dd0,
                f: ee::s12::PS2GraphicsMan_DrawShadowEdgePass,
            }
            .call(c, 0x00387a08)?;
            c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[A1][0] = c.g[S6][0];
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[A3][0] = 0u64;
            c.g[A0][0] = c.g[T9][0];
            c.g[T0][0] = 0x3;
            c.g[RA][0] = sx(0x00387a28);
            c.g[T1][0] = 0x1;
            Callee {
                addr: 0x00386dd0,
                f: ee::s12::PS2GraphicsMan_DrawShadowEdgePass,
            }
            .call(c, 0x00387a28)?;
            c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[A1][0] = c.g[S6][0];
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[A3][0] = 0x3;
            c.g[A0][0] = c.g[T9][0];
            c.g[T0][0] = 0x4;
            c.g[RA][0] = sx(0x00387a48);
            c.g[T1][0] = 0x1;
            Callee {
                addr: 0x00386dd0,
                f: ee::s12::PS2GraphicsMan_DrawShadowEdgePass,
            }
            .call(c, 0x00387a48)?;
            c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[A1][0] = c.g[S6][0];
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[A3][0] = 0x4;
            c.g[A0][0] = c.g[T9][0];
            c.g[T0][0] = 0x1;
            c.g[RA][0] = sx(0x00387a68);
            c.g[T1][0] = 0x1;
            Callee {
                addr: 0x00386dd0,
                f: ee::s12::PS2GraphicsMan_DrawShadowEdgePass,
            }
            .call(c, 0x00387a68)?;
            c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[A1][0] = c.g[S6][0];
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[A3][0] = 0x1;
            c.g[A0][0] = c.g[T9][0];
            c.g[T0][0] = 0x5;
            c.g[RA][0] = sx(0x00387a88);
            c.g[T1][0] = 0x1;
            Callee {
                addr: 0x00386dd0,
                f: ee::s12::PS2GraphicsMan_DrawShadowEdgePass,
            }
            .call(c, 0x00387a88)?;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x14dc));
            let t = c.g[V0][0] == 0u64;
            c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
            if t {
                break 'b_387d84;
            } else {
                c.cycles += 188;
                c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a00));
                c.g[V0][0] = 0x30000000;
                c.g[S1][0] = 0x1;
                c.g[S4][0] = 0xc;
                c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.g[A0][0] = 0x6;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x18), c.g[S1][0]);
                c.g[T4][0] = 0x50000;
                c.g[T4][0] = c.g[T4][0] | 0x4000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x1c), c.g[S1][0]);
                c.g[T5][0] = 0x4a;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x20), c.g[S4][0]);
                c.g[S0][0] = 0xffffffffffffffff;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x24), 0u64);
                c.g[S2][0] = 0xffffffffffff0000;
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), 0u64);
                c.g[S2][0] = c.g[S2][0] | 0xfffb;
                c.g[V1][0] = 0x8800;
                c.g[V1][0] = c.g[V1][0] << 45;
                c.g[S3][0] = 0x8000;
                c.g[S3][0] = c.g[S3][0] << 45;
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[A1][0] = c.g[S6][0];
                c.g[A3][0] = 0u64;
                c.g[T0][0] = 0x1;
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                c.g[T1][0] = 0x1;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[A0][0]);
                c.g[T2][0] = c.lw(c.g[FP][0] as u32);
                c.g[A0][0] = c.g[T9][0];
                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[T3][0] = sx((c.g[T2][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = sx((c.g[T2][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = sx((c.g[T2][0] as u32).wrapping_add(0x30));
                c.sw((c.g[FP][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[T3][0]);
                c.sd((c.g[T2][0] as u32).wrapping_add(0x30), c.g[T4][0]);
                c.g[T2][0] = 0x47;
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[T2][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[T5][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[T4][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[T2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x2c));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[T4][0] as u32));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.g[T3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[T2][0] = c.g[T2][0] & c.g[S2][0];
                c.g[V1][0] = ((c.g[S0][0] as i64) < (c.g[T3][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[T3][0];
                }
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[T2][0]);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[T3][0] = 0xe;
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[V0][0] = c.g[V0][0] | c.g[S3][0];
                c.sd(c.g[T4][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[T3][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd(c.g[V1][0] as u32, 0u64);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                c.g[T3][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[T2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[V1][0] = ((c.g[S0][0] as i64) < (c.g[T2][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[T2][0];
                }
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[V1][0] = 0x50000000;
                c.g[V0][0] = c.g[V0][0] & 0xff;
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.g[V0][0] = c.g[V0][0] << 32;
                c.sd((c.g[T3][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.g[T3][0] = 0x10000000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[T2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[T2][0] as u32));
                c.g[V1][0] = sx((c.g[V0][0] as u32) >> 31);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 3) as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                c.g[V0][0] = c.g[V0][0] | c.g[T3][0];
                c.sd(c.g[T2][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sw(c.g[FP][0] as u32, 0u64);
                c.g[V0][0] = c.g[V0][0] & c.g[S7][0];
                c.sw((c.g[T9][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
                c.g[RA][0] = sx(0x00387c38);
                c.sq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                Callee {
                    addr: 0x00386dd0,
                    f: ee::s12::PS2GraphicsMan_DrawShadowEdgePass,
                }
                .call(c, 0x00387c38)?;
                c.lq(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[V0][0] = 0x30000000;
                c.g[A0][0] = 0x6;
                c.g[A2][0] = 0x50000;
                c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a00));
                c.g[A3][0] = 0x50000000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[T0][0] = 0x10000000;
                c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x1c), c.g[S1][0]);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x20), c.g[S4][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x18), c.g[S1][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x24), 0u64);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), 0u64);
                c.g[V1][0] = 0x8800;
                c.g[V1][0] = c.g[V1][0] << 45;
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[A0][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x30));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0xc), c.g[A1][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x30), c.g[A2][0]);
                c.g[A1][0] = 0x47;
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[A1][0]);
                c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                c.g[A2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x2c));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A2][0] as u32));
                c.sw(c.g[FP][0] as u32, c.g[V1][0]);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[A0][0] = c.g[A0][0] & c.g[S2][0];
                c.g[V1][0] = ((c.g[S0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = c.g[A1][0];
                }
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), c.g[A0][0]);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[S3][0] = c.g[V0][0] | c.g[S3][0];
                c.sd(c.g[A2][0] as u32, c.g[S3][0]);
                c.g[A2][0] = 0xe;
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xc));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[A2][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sd(c.g[V1][0] as u32, 0u64);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x8));
                c.g[S0][0] = ((c.g[S0][0] as i64) < (c.g[A0][0] as i64)) as u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if c.g[S0][0] != 0 {
                    c.g[V0][0] = c.g[A0][0];
                }
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 4) as u32);
                c.g[V0][0] = c.g[V0][0] & 0xff;
                c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                c.g[V0][0] = c.g[V0][0] << 32;
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x2c), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                c.g[V1][0] = sx((c.g[V0][0] as u32) >> 31);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 3) as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                c.g[V0][0] = c.g[V0][0] | c.g[T0][0];
                c.sd(c.g[A0][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
                c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                c.sw(c.g[FP][0] as u32, 0u64);
                c.g[V0][0] = c.g[V0][0] & c.g[S7][0];
                c.sw((c.g[T9][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
                break 'b_387d84;
            }
        }
        'b_387e24: {
            c.cycles += 6;
            c.g[A3][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x18f0));
            c.g[T1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a00));
            c.g[V0][0] = c.lw(c.g[A3][0] as u32);
            c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[T0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
            if t {
                break 'b_387e24;
            } else {
                c.cycles += 34;
                c.g[A1][0] = 0x60000;
                c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[A1][0] = c.g[A1][0] | 0x8000;
                c.g[V1][0] = 0xffffffffffffffe0;
                c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc4));
                c.g[V1][0] = 0x30000000;
                c.g[A2][0] = sx((c.g[A3][0] as u32).wrapping_add(0x80));
                c.g[V0][0] = c.g[V0][0] & 0x1f;
                c.g[A2][0] = c.g[A2][0] | c.g[V1][0];
                c.g[A0][0] = c.g[A0][0] | c.g[V0][0];
                c.sw((c.g[T0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                c.g[V0][0] = sx((c.g[V1][0] as u32) << 7);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                c.ldl(10, (c.g[T0][0] as u32).wrapping_add(0x7));
                c.ldr(10, c.g[T0][0] as u32);
                c.ldl(11, (c.g[T0][0] as u32).wrapping_add(0xf));
                c.ldr(11, (c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                c.sdl(10, (c.g[V0][0] as u32).wrapping_add(0x7));
                c.sdr(10, c.g[V0][0] as u32);
                c.sdl(11, (c.g[V0][0] as u32).wrapping_add(0xf));
                c.sdr(11, (c.g[V0][0] as u32).wrapping_add(0x8));
                c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[A2][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), 0u64);
                break 'b_387e24;
            }
        }
        c.cycles += 39;
        c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0x5a00));
        c.g[A0][0] = 0xfffffffffffffc3f;
        c.g[A1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
        c.g[A2][0] = 0xffffffffc0000000;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
        c.g[A3][0] = 0x500000;
        c.sw((c.g[T9][0] as u32).wrapping_add(0x5a00), c.g[V1][0]);
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[V0][0] = c.lw(c.g[A1][0] as u32);
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.sw(c.g[A1][0] as u32, c.g[V0][0]);
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.g[A0][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sw((c.g[A0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[V1][0] = c.lw((c.g[T9][0] as u32).wrapping_add(0xe84));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[T3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1420));
        c.ldl(8, (c.g[T3][0] as u32).wrapping_add(0x7));
        c.ldr(8, c.g[T3][0] as u32);
        c.ldl(9, (c.g[T3][0] as u32).wrapping_add(0xf));
        c.ldr(9, (c.g[T3][0] as u32).wrapping_add(0x8));
        c.g[T2][0] = c.lw((c.g[T3][0] as u32).wrapping_add(0x10));
        c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
        c.sdr(8, c.g[V1][0] as u32);
        c.sdl(9, (c.g[V1][0] as u32).wrapping_add(0xf));
        c.sdr(9, (c.g[V1][0] as u32).wrapping_add(0x8));
        c.sw((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T2][0]);
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x100));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
        c.pc = t;
        return Ok(());
    });
}

/// `PS2GraphicsMan_RestoreRenderTarget(self)` (0x0037d450, slot `RestoreRenderTarget`):
/// write the GIF packet that sets the frame/zbuf/scissor/test registers back to the
/// saved render-target values, then queue it in the deferred-draw ring. Leaf;
/// returns 0. Converted from the generated body; every register and cycle kept.
#[allow(unused_labels, unused_assignments, unreachable_code, unused_variables)]
pub fn restore_render_target(c: &mut Cpu) {
    guest(c, |c| {
        'b_37d650: {
            c.cycles += 96;
            c.g[T6][0] = c.g[A0][0];
            c.g[T8][0] = 0x30000000;
            c.g[T7][0] = c.lw((c.g[T6][0] as u32).wrapping_add(0x5a00));
            c.g[V0][0] = 0x10000000;
            c.g[V0][0] = c.g[V0][0] | 0x6;
            c.g[V1][0] = 0x8800;
            c.g[V1][0] = c.g[V1][0] << 45;
            c.g[A0][0] = 0x50000000;
            c.g[A0][0] = c.g[A0][0] | 0x5;
            c.g[A0][0] = c.g[A0][0] << 32;
            c.g[A2][0] = c.g[T7][0] | c.g[T8][0];
            c.g[A1][0] = 0x10000000;
            c.g[A1][0] = c.g[A1][0] << 32;
            c.g[A1][0] = c.g[A1][0] | 0x8004;
            c.g[A3][0] = 0xe;
            c.sd(c.g[A2][0] as u32, c.g[V0][0]);
            c.sd((c.g[A2][0] as u32).wrapping_add(0x10), c.g[V1][0]);
            c.g[T2][0] = 0x4c;
            c.sd((c.g[A2][0] as u32).wrapping_add(0x18), c.g[A0][0]);
            c.g[T3][0] = 0x40;
            c.sd((c.g[A2][0] as u32).wrapping_add(0x20), c.g[A1][0]);
            c.g[T4][0] = 0x41;
            c.sd((c.g[A2][0] as u32).wrapping_add(0x28), c.g[A3][0]);
            c.g[T0][0] = 0x800;
            c.sd((c.g[A2][0] as u32).wrapping_add(0x8), 0u64);
            c.g[T5][0] = 0x18;
            c.g[T1][0] = 0xfff0000;
            c.g[V0][0] = c.lwu((c.g[T6][0] as u32).wrapping_add(0x5a50));
            c.g[T1][0] = c.g[T1][0] | 0xffff;
            c.g[V1][0] = c.lwu((c.g[T6][0] as u32).wrapping_add(0x5a84));
            c.g[A0][0] = c.lwu((c.g[T6][0] as u32).wrapping_add(0x5a3c));
            c.g[V0][0] = c.g[V0][0] << 16;
            c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
            c.sd((c.g[A2][0] as u32).wrapping_add(0x38), c.g[T2][0]);
            c.g[A0][0] = c.g[A0][0] << 24;
            c.g[V1][0] = c.g[V1][0] | c.g[A0][0];
            c.sd((c.g[A2][0] as u32).wrapping_add(0x30), c.g[V1][0]);
            c.g[V0][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5900));
            c.g[A1][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5904));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
            c.g[A0][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5902));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.g[A3][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5906));
            c.g[V1][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5900));
            c.g[V0][0] = c.g[V0][0] << 16;
            c.g[A1][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5902));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
            c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A3][0] as u32));
            c.g[A1][0] = c.g[A1][0] << 32;
            c.g[A0][0] = c.g[A0][0] << 48;
            c.g[V1][0] = c.g[V1][0] | c.g[A1][0];
            c.sd((c.g[A2][0] as u32).wrapping_add(0x48), c.g[T3][0]);
            c.g[V1][0] = c.g[V1][0] | c.g[A0][0];
            c.sd((c.g[A2][0] as u32).wrapping_add(0x40), c.g[V1][0]);
            c.g[V0][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5900));
            c.g[A1][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5904));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
            c.g[A0][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5902));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.g[A3][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5906));
            c.g[V1][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5900));
            c.g[V0][0] = c.g[V0][0] << 16;
            c.g[A1][0] = c.lhu((c.g[T6][0] as u32).wrapping_add(0x5902));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
            c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A3][0] as u32));
            c.g[A1][0] = c.g[A1][0] << 32;
            c.g[A0][0] = c.g[A0][0] << 48;
            c.g[V1][0] = c.g[V1][0] | c.g[A1][0];
            c.sd((c.g[A2][0] as u32).wrapping_add(0x58), c.g[T4][0]);
            c.g[V1][0] = c.g[V1][0] | c.g[A0][0];
            c.sd((c.g[A2][0] as u32).wrapping_add(0x50), c.g[V1][0]);
            c.g[V0][0] = c.lw((c.g[T6][0] as u32).wrapping_add(0x5a30));
            c.g[V1][0] = c.lw((c.g[T6][0] as u32).wrapping_add(0x5a34));
            c.g[V0][0] = sx((c.g[V0][0] as u32) >> 1);
            c.sd((c.g[A2][0] as u32).wrapping_add(0x68), c.g[T5][0]);
            c.g[V0][0] = sx((c.g[T0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
            c.g[V1][0] = sx((c.g[V1][0] as u32) >> 1);
            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
            c.g[V0][0] = c.g[V0][0] << 32;
            c.g[T0][0] = sx((c.g[T0][0] as u32) << 4);
            c.g[T0][0] = c.g[T0][0] << 32;
            c.g[V0][0] = c.g[V0][0] >> 32;
            c.g[V0][0] = c.g[V0][0] | c.g[T0][0];
            c.sd((c.g[A2][0] as u32).wrapping_add(0x60), c.g[V0][0]);
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x70));
            c.g[A3][0] = c.lw((c.g[T6][0] as u32).wrapping_add(0x18f0));
            c.g[T1][0] = c.g[A2][0] & c.g[T1][0];
            c.g[T0][0] = c.lw((c.g[T6][0] as u32).wrapping_add(0xe84));
            c.sw((c.g[T6][0] as u32).wrapping_add(0x5a00), c.g[T1][0]);
            c.g[V0][0] = c.lw(c.g[A3][0] as u32);
            c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[A1][0] = 0x60000;
            if t {
                break 'b_37d650;
            } else {
                c.cycles += 32;
                c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[A1][0] = c.g[A1][0] | 0x8000;
                c.g[V1][0] = 0xffffffffffffffe0;
                c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc4));
                c.g[A2][0] = sx((c.g[A3][0] as u32).wrapping_add(0x80));
                c.g[A2][0] = c.g[A2][0] | c.g[T8][0];
                c.g[V0][0] = c.g[V0][0] & 0x1f;
                c.g[A0][0] = c.g[A0][0] | c.g[V0][0];
                c.sw((c.g[T0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                c.g[V0][0] = sx((c.g[V1][0] as u32) << 7);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                c.ldl(3, (c.g[T0][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[T0][0] as u32);
                c.ldl(5, (c.g[T0][0] as u32).wrapping_add(0xf));
                c.ldr(5, (c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[A2][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                c.sdr(3, c.g[V0][0] as u32);
                c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0xf));
                c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x8));
                c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                c.g[V1][0] = 0x1;
                c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[T7][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), c.g[V1][0]);
                c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
                break 'b_37d650;
            }
        }
        c.cycles += 5;
        c.g[V1][0] = c.lw((c.g[T6][0] as u32).wrapping_add(0x5a00));
        c.g[V0][0] = 0u64;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.sw((c.g[T6][0] as u32).wrapping_add(0x5a00), c.g[V1][0]);
        c.pc = t;
        return Ok(());
    });
}

/// `DrawBoardWake` (0x003883b8): converted from the generated labelled-block body (every register, cycle, store and call
/// order kept; calls through `Callee` / `call_ptr`, unwinds propagate with `?`).
pub fn draw_board_wake(c: &mut Cpu) {
    guest(c, |c| {
        'b_388444: {
            c.cycles += 33;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
            c.g[T2][0] = 0xffffffffc0000000;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S0][0] = c.g[A2][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S1][0] = c.g[A0][0];
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[A0][0] = 0xfffffffffffffc3f;
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[S4][0] = c.g[T0][0];
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[S5][0] = c.g[A3][0];
            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x98));
            c.g[S6][0] = c.g[A1][0];
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[S3][0] = c.g[T1][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.mov_s(21, 12);
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
            c.g[V0][0] = c.lw(c.g[V1][0] as u32);
            c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
            c.g[V0][0] = c.g[V0][0] | 0xc0;
            c.sw(c.g[V1][0] as u32, c.g[V0][0]);
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
            c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
            c.sw((c.g[A0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6b90));
            let t = c.g[V1][0] != 0u64;
            c.mov_s(20, 13);
            if t {
                break 'b_388444;
            } else {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00388444);
                c.g[A0][0] = c.g[S1][0];
                Callee {
                    addr: 0x0037d968,
                    f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                }
                .call(c, 0x00388444)?;
                break 'b_388444;
            }
        }
        'b_3884a4: {
            c.cycles += 9;
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a94));
            c.g[A1][0] = 0u64;
            c.g[S7][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x5a00));
            c.g[RA][0] = sx(0x00388458);
            c.g[A2][0] = 0x30;
            call_ptr(c, 0x003e6448, 0x00388458)?;
            c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
            c.g[T1][0] = 0u64;
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[S2][0] = c.g[V0][0];
            if t {
                break 'b_3884a4;
            } else {
                c.cycles += 2;
                c.g[S0][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1));
                'l_388470: loop {
                    c.cycles += 13;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S6][0];
                    c.g[A2][0] = c.g[S5][0];
                    c.g[A3][0] = c.g[S4][0];
                    c.g[T0][0] = c.g[S3][0];
                    c.g[T2][0] = c.g[S0][0];
                    c.mov_s(12, 21);
                    c.g[RA][0] = sx(0x00388494);
                    c.mov_s(13, 20);
                    Callee {
                        addr: 0x003885e0,
                        f: ee::s12::PS2GraphicsMan_EmitBoardWakeStrips,
                    }
                    .call(c, 0x00388494)?;
                    c.g[T1][0] = c.g[S0][0];
                    c.g[V0][0] = ((c.g[T1][0] as i64) < (c.g[S2][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00388470);
                        }
                        continue 'l_388470;
                    } else {
                        break 'b_3884a4;
                    }
                }
            }
        }
        'b_388540: {
            c.cycles += 6;
            c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
            c.g[T1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x5a00));
            c.g[V0][0] = c.lw(c.g[A3][0] as u32);
            c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
            if t {
                break 'b_388540;
            } else {
                c.cycles += 33;
                c.g[A1][0] = 0x60000;
                c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[A1][0] = c.g[A1][0] | 0x8000;
                c.g[V1][0] = 0xffffffffffffffe0;
                c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc4));
                c.g[A2][0] = sx((c.g[A3][0] as u32).wrapping_add(0x80));
                c.g[V1][0] = 0x30000000;
                c.g[V0][0] = c.g[V0][0] & 0x1f;
                c.g[A2][0] = c.g[A2][0] | c.g[V1][0];
                c.g[A0][0] = c.g[A0][0] | c.g[V0][0];
                c.sw((c.g[T0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                c.g[V0][0] = sx((c.g[V1][0] as u32) << 7);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                c.ldl(3, (c.g[T0][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[T0][0] as u32);
                c.ldl(5, (c.g[T0][0] as u32).wrapping_add(0xf));
                c.ldr(5, (c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[A2][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                c.sdr(3, c.g[V0][0] as u32);
                c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0xf));
                c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x8));
                c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[S7][0]);
                c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), 0u64);
                break 'b_388540;
            }
        }
        c.cycles += 39;
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x5a00));
        c.g[A1][0] = 0xfffffffffffffc3f;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
        c.g[A2][0] = 0xffffffffc0000000;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.sw((c.g[S1][0] as u32).wrapping_add(0x5a00), c.g[V1][0]);
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[V0][0] = c.lw(c.g[A0][0] as u32);
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sw(c.g[A0][0] as u32, c.g[V0][0]);
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        c.sw((c.g[V1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
        c.g[V0][0] = 0x500000;
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x98));
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1420));
        c.ldl(3, (c.g[A3][0] as u32).wrapping_add(0x7));
        c.ldr(3, c.g[A3][0] as u32);
        c.ldl(5, (c.g[A3][0] as u32).wrapping_add(0xf));
        c.ldr(5, (c.g[A3][0] as u32).wrapping_add(0x8));
        c.g[A2][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10));
        c.sdl(3, (c.g[A0][0] as u32).wrapping_add(0x7));
        c.sdr(3, c.g[A0][0] as u32);
        c.sdl(5, (c.g[A0][0] as u32).wrapping_add(0xf));
        c.sdr(5, (c.g[A0][0] as u32).wrapping_add(0x8));
        c.sw((c.g[A0][0] as u32).wrapping_add(0x10), c.g[A2][0]);
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = t;
        return Ok(());
    });
}

/// `void PS2GraphicsMan::DrawTransition(PS2GraphicsMan*, tex)` (0x37cc98): builds the GIF packet that copies
/// the screen into the transition texture inside an SPR stream block (`SprStream_BeginBlock` /
/// `SprStream_EndBlockAligned`), and records the packet in the frame list while fewer than 2600 are queued.
pub fn draw_transition(c: &mut Cpu) {
    guest(c, |c| {
        'b_37d040: {
            c.cycles += 200;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
            c.g[T4][0] = 0xfffffffffffffc3f;
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[T5][0] = 0xffffffffc0000000;
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[T2][0] = 0xffffffffffffffff;
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[A2][0] = 0xffffffffffffffff;
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.g[FP][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
            c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xe84));
            c.ldl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
            c.ldr(3, c.g[V0][0] as u32);
            c.ldl(4, (c.g[V0][0] as u32).wrapping_add(0xf));
            c.ldr(4, (c.g[V0][0] as u32).wrapping_add(0x8));
            c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
            c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x1b));
            c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x14));
            c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0x23));
            c.sdr(4, (c.g[V0][0] as u32).wrapping_add(0x1c));
            c.sw((c.g[V0][0] as u32).wrapping_add(0x24), c.g[A3][0]);
            c.g[A3][0] = 0u64;
            c.g[T1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xe84));
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
            c.g[V1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x14));
            c.g[T0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x18f4));
            c.sw((c.g[FP][0] as u32).wrapping_add(0xe84), c.g[V1][0]);
            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
            c.g[V1][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x14));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[V1][0] = c.g[V1][0] & c.g[T4][0];
            c.g[T3][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
            c.sw((c.g[T1][0] as u32).wrapping_add(0x14), c.g[V1][0]);
            c.g[A1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xe84));
            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xc));
            c.g[V0][0] = c.g[V0][0] & c.g[T5][0];
            c.sw((c.g[A1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x5a00));
            c.sw(c.g[SP][0] as u32, c.g[V0][0]);
            c.g[V0][0] = c.lw((c.g[T3][0] as u32).wrapping_add(0x28));
            c.g[S3][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x5a88));
            c.g[T2][0] = ((c.g[T2][0] as i64) < (c.g[V0][0] as i64)) as u64;
            c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1f));
            c.g[A1][0] = c.lw(c.g[SP][0] as u32);
            if c.g[T2][0] != 0 {
                c.g[S1][0] = c.g[V0][0];
            }
            c.g[S3][0] = sx((c.g[S3][0] as u32) << 5);
            c.g[S1][0] = sx(((c.g[S1][0] as u32) as i32 >> 5) as u32);
            c.g[S2][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x5a5c));
            c.g[RA][0] = sx(0x0037cd7c);
            c.g[S0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x5a80));
            Callee {
                addr: 0x0038f460,
                f: ee::s12::SprStream_BeginBlock,
            }
            .call(c, 0x0037cd7c)?;
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 0);
            c.g[V1][0] = 0x1000000;
            c.g[S0][0] = c.g[S0][0] | c.g[V1][0];
            c.g[A0][0] = 0x50000000;
            c.g[A0][0] = c.g[A0][0] | 0x12;
            c.g[A0][0] = c.g[A0][0] << 32;
            c.mfc1(3, 0);
            c.g[S0][0] = c.g[S0][0] << 32;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x18), c.g[A0][0]);
            c.g[S0][0] = c.g[S0][0] >> 32;
            c.g[A3][0] = c.g[V1][0];
            c.g[A0][0] = 0x8000;
            c.g[A0][0] = c.g[A0][0] << 17;
            c.por(3, 0, 0);
            c.g[V1][0] = 0x10000000;
            c.g[V1][0] = c.g[V1][0] | 0x13;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x10), 0u64);
            c.sq(3, c.g[V0][0] as u32);
            c.g[S0][0] = c.g[S0][0] | c.g[A0][0];
            c.g[S2][0] = c.g[S2][0] << 14;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x20));
            c.g[S2][0] = c.g[S3][0] | c.g[S2][0];
            c.g[A3][0] = c.g[A3][0] << 32;
            c.g[V1][0] = 0x40000;
            c.g[A1][0] = 0xaa00;
            c.g[A1][0] = c.g[A1][0] << 18;
            c.g[A2][0] = 0x8080;
            c.g[A2][0] = c.g[A2][0] << 16;
            c.g[A2][0] = c.g[A2][0] | 0x8080;
            c.g[A0][0] = 0xe;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
            c.g[S1][0] = c.g[S1][0] | c.g[V1][0];
            c.g[A3][0] = c.g[A3][0] | c.g[A2][0];
            c.g[S2][0] = c.g[S2][0] | c.g[A1][0];
            c.g[V1][0] = 0x10000000;
            c.g[V1][0] = c.g[V1][0] << 32;
            c.g[V1][0] = c.g[V1][0] | 0x8011;
            c.g[A1][0] = 0x4c;
            c.g[A2][0] = 0x4e;
            c.g[T0][0] = 0xff0000;
            c.g[T0][0] = c.g[T0][0] << 16;
            c.g[T0][0] = c.g[T0][0] | 0xff;
            c.g[T0][0] = c.g[T0][0] << 16;
            c.g[T1][0] = 0x30000;
            c.g[T2][0] = 0x47;
            c.g[T3][0] = 0x18;
            c.g[T4][0] = 0x2a;
            c.g[T5][0] = 0x42;
            c.g[T6][0] = 0x80;
            c.g[T6][0] = c.g[T6][0] << 32;
            c.g[T6][0] = c.g[T6][0] | 0x80;
            c.g[T7][0] = 0x3b;
            c.g[A0][0] = 0x40;
            c.g[S3][0] = 0x14;
            c.g[S4][0] = 0x6;
            c.g[S5][0] = 0x116;
            c.g[S6][0] = 0x1;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x10), c.g[S1][0]);
            c.g[T8][0] = 0x5;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x18), c.g[A1][0]);
            c.g[S7][0] = 0x3;
            c.sd(c.g[V0][0] as u32, c.g[V1][0]);
            c.g[T9][0] = 0x80000;
            c.g[T9][0] = c.g[T9][0] | 0x8;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x20), c.g[S0][0]);
            c.g[S1][0] = 0xffff;
            c.g[S1][0] = c.g[S1][0] << 32;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x28), c.g[A2][0]);
            c.g[A1][0] = 0xffff;
            c.g[A1][0] = c.g[A1][0] << 16;
            c.g[A1][0] = c.g[A1][0] | 0x1000;
            c.g[A1][0] = c.g[A1][0] << 16;
            c.g[A1][0] = c.g[A1][0] | 0x1000;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x30), c.g[T0][0]);
            c.g[S0][0] = 0x3f;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x40), c.g[T1][0]);
            c.g[A2][0] = 0x4;
            c.sd((c.g[V0][0] as u32).wrapping_add(0xb0), c.g[A3][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x48), c.g[T2][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x58), c.g[T3][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x60), c.g[T4][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x68), c.g[T5][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x70), c.g[T6][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x78), c.g[T7][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x88), c.g[S3][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x90), c.g[S2][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x98), c.g[S4][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0xa0), c.g[S5][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0xb8), c.g[S6][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x38), c.g[A0][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x50), 0u64);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x80), 0u64);
            c.sd((c.g[V0][0] as u32).wrapping_add(0xa8), 0u64);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xc0));
            c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x5a58));
            c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x5a54));
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 4);
            c.sd(c.g[V0][0] as u32, c.g[T9][0]);
            c.g[A0][0] = sx((c.g[A0][0] as u32) << 4);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x8));
            c.g[V1][0] = c.g[V1][0] << 16;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x8));
            c.g[A0][0] = c.g[A0][0] | c.g[V1][0];
            c.sd((c.g[V0][0] as u32).wrapping_add(0x10), c.g[S1][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[S7][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T8][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x20), c.g[A0][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x30), c.g[A1][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x28), c.g[S7][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x38), c.g[T8][0]);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x40));
            c.sd((c.g[V0][0] as u32).wrapping_add(0x8), c.g[S0][0]);
            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x20));
            c.sd(c.g[V0][0] as u32, 0u64);
            c.g[V1][0] = c.lhu((c.g[FP][0] as u32).wrapping_add(0x5900));
            c.g[T0][0] = c.lhu((c.g[FP][0] as u32).wrapping_add(0x5904));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
            c.g[A3][0] = c.lhu((c.g[FP][0] as u32).wrapping_add(0x5902));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T0][0] as u32));
            c.g[T1][0] = c.lhu((c.g[FP][0] as u32).wrapping_add(0x5906));
            c.g[A0][0] = c.lhu((c.g[FP][0] as u32).wrapping_add(0x5900));
            c.g[V1][0] = c.g[V1][0] << 16;
            c.g[T0][0] = c.lhu((c.g[FP][0] as u32).wrapping_add(0x5902));
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x1));
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[T1][0] as u32));
            c.g[A0][0] = c.g[A0][0] | c.g[V1][0];
            c.g[T0][0] = c.g[T0][0] << 32;
            c.g[A3][0] = c.g[A3][0] << 48;
            c.g[A0][0] = c.g[A0][0] | c.g[T0][0];
            c.g[A0][0] = c.g[A0][0] | c.g[A3][0];
            c.g[T0][0] = 0x40;
            c.sd((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T0][0]);
            c.sd((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A0][0]);
            c.g[RA][0] = sx(0x0037cf9c);
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
            Callee {
                addr: 0x0038f668,
                f: ee::s12::SprStream_EndBlockAligned,
            }
            .call(c, 0x0037cf9c)?;
            c.g[T1][0] = c.g[V0][0];
            c.g[A3][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x18f0));
            c.sw((c.g[FP][0] as u32).wrapping_add(0x5a00), c.g[T1][0]);
            c.g[V0][0] = c.lw(c.g[A3][0] as u32);
            c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[T0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xe84));
            if t {
                break 'b_37d040;
            } else {
                c.cycles += 34;
                c.g[A1][0] = 0x60000;
                c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[A1][0] = c.g[A1][0] | 0x8000;
                c.g[V1][0] = 0xffffffffffffffe0;
                c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc4));
                c.g[A2][0] = sx((c.g[A3][0] as u32).wrapping_add(0x80));
                c.g[V1][0] = 0x30000000;
                c.g[V0][0] = c.g[V0][0] & 0x1f;
                c.g[A2][0] = c.g[A2][0] | c.g[V1][0];
                c.g[A0][0] = c.g[A0][0] | c.g[V0][0];
                c.sw((c.g[T0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                c.g[V0][0] = sx((c.g[V1][0] as u32) << 7);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                c.ldl(3, (c.g[T0][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[T0][0] as u32);
                c.ldl(5, (c.g[T0][0] as u32).wrapping_add(0xf));
                c.ldr(5, (c.g[T0][0] as u32).wrapping_add(0x8));
                c.g[A2][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                c.sdr(3, c.g[V0][0] as u32);
                c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0xf));
                c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x8));
                c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                c.g[T0][0] = c.lw(c.g[SP][0] as u32);
                c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[T0][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), 0u64);
                break 'b_37d040;
            }
        }
        c.cycles += 20;
        c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x5a00));
        c.g[A0][0] = 0x1;
        c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0xe84));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
        c.sw((c.g[FP][0] as u32).wrapping_add(0xf44), c.g[A0][0]);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x14));
        c.sw((c.g[FP][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
        c.sw((c.g[FP][0] as u32).wrapping_add(0xe84), c.g[V1][0]);
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    #[allow(unused_imports)]
    use crate::game::seg::seg_1dcd10::tests::oc1483_hook;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::put_words;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    pub(crate) fn f(x: f32) -> u32 {
        x.to_bits()
    }

    pub(crate) fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    // PS2GraphicsMan_CullAgainstLights ------------------------------------

    // ------------------------------------------------------------------
    // Graphics / UI.

    // -----------------------------------------------------------------------
    // 0x37c7c0 PS2GraphicsMan_ResetTextureSlots.

    // -----------------------------------------------------------------------
    // 0x389118 PS2GraphicsMan_RemoveInterruptHandlers.

    // ------------------------------------------------------------- emitters

    // -------------------------------------------------- graphics manager

    // ---------------------------------------------------------------- renderer

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    // ---------------------------------------------------- patch tessellation

    // PS2GraphicsMan_SetOrtho ---------------------------------------------

    // ------------------------------------------------------------------
    // Irradiance_Rotate (0x389840).

    // -- 0x00376c58 PS2GraphicsMan_SetPerspective -----------------------------

    // ------------------------------------------------------------ __fixunssfdi

    // (fakes imported above)

    // ------------------------------------------------ bezier patch cache

    // (fakes imported above)

    // ------------------------------------------------------------- VfxTube_Update

    // -- DynamicEmitter_ResetParticles -----------------------------------

    // -- slot 3: cMemMan_free (0x317e98) -------------------------------------

    // ---------------------------------------------- PS2GraphicsMan_SetTextureFilter

    // ----------------------------------------------------- GridMeshBase_dtor

    use std::sync::atomic::AtomicUsize;

    // ------------------------------------------- BezierPatchCache_TessellatePatch

    use crate::difftest::elf_image;
    use crate::difftest::events::driven;

    use crate::difftest::run_generated;
    use std::ptr::addr_of_mut;

    // ------------------------------------------------ GS buffer helpers

    // ------------------------------------------------ Gs_UploadImage

    driven!(gen_grid_v04, ee::s12::f_00385410__generated);

    driven!(gen_grid_v05, ee::s12::f_00385530__generated);

    driven!(gen_grid_v06, ee::s12::f_003856b8__generated);

    driven!(gen_grid_build_strips, ee::s12::f_00385eb0__generated);

    driven!(gen_grid_build_dma_packet, ee::s12::f_00386128__generated);

    // -----------------------------------------------------------------------
    // Gated fakes for the callees these tests do not run for real.

    // -----------------------------------------------------------------------
    // Renderer_Init

    driven!(gen_renderer_init, ee::s12::f_00375a40__generated);

    // -----------------------------------------------------------------------
    // PS2GraphicsMan_Shutdown

    // -----------------------------------------------------------------------
    // PS2GraphicsMan_FindDisplayMode

    driven!(gen_find_display_mode, ee::s12::f_003762f8__generated);

    // -----------------------------------------------------------------------
    // PS2GraphicsMan_SelectDisplayMode

    // -----------------------------------------------------------------------
    // PS2GraphicsMan_BuildDisplayModeTable

    driven!(gen_build_display_mode_table, ee::s12::f_0037bb10__generated);

    // -----------------------------------------------------------------------
    // Renderer_SetDisplayMode

    driven!(gen_set_display_mode, ee::s12::f_0037bd98__generated);

    // -----------------------------------------------------------------------
    // PS2GraphicsMan_SetDitherMatrix

    // ------------------------------------------------- GetTextureByName

    // ---------------------------------------------- SnapshotTextureTable

    // -------------------------------------------------------------- v48

    // -------------------------------------------------------------- v49

    // ------------------------------------------------------ LockTexture

    // -------------------------------------------------------------- v87

    driven!(gen_v87, ee::s12::f_00382170__generated);

    // -------------------------------------------------- DMA kick thread

    driven!(gen_kick_thread, ee::s12::f_00382760__generated);

    // ------------------------------------------------- SetPhase2Callback

    // ------------------------------------------------------------- v109

    driven!(gen_v109, ee::s12::f_003866f0__generated);

    // ---- PS2GraphicsMan_v109 ---------------------------------------------

    #[allow(dead_code)]
    pub(crate) const V109_NAMES: u32 = 0x800;

    use crate::difftest::fakes::check_reaching;

    pub(crate) use crate::game::render::graphicsman::tests::oc1483_common;
    pub(crate) use crate::game::render::graphicsman::tests::oc1483_w;

    pub(crate) use crate::game::render::graphicsman::tests::OC1483_GM;

    /// Gate word of this module's callee fakes, in the machine's RAM.
    pub(crate) const OC1460_GATE: u32 = DATA + 0x7_f000;

    pub(crate) const OC1460_MAGIC: u32 = 0x1460_00de;

    macro_rules! oc1460_gated_fake {
        ($fake:ident, $prev:ident, $target:expr, $generated:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC1460_GATE) != OC1460_MAGIC {
                    return fakes::fall_back(c, &$prev, $generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    oc1460_gated_fake!(
        oc1460_fake_37d968,
        OC1460_PREV_37D968,
        0x0037_d968,
        ee::s12::f_0037d968__generated
    );

    oc1460_gated_fake!(
        oc1460_fake_37cbc8,
        OC1460_PREV_37CBC8,
        0x0037_cbc8,
        ee::s12::f_0037cbc8__generated
    );

    pub(crate) fn oc1460_hook() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0037D968),
            oc1460_fake_37d968,
            &OC1460_PREV_37D968,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0037CBC8),
            oc1460_fake_37cbc8,
            &OC1460_PREV_37CBC8,
        );
    }

    pub(crate) const SELF: u32 = DATA;

    pub(crate) const DRAW_STATE: u32 = DATA + 0x7000;

    pub(crate) const VOBJ: u32 = DATA + 0x7200;

    pub(crate) const RING: u32 = DATA + 0x8000;

    pub(crate) const BONES: u32 = DATA + 0x1_0000;

    pub(crate) const BASE_2: u32 = DATA + 0x2_0000;

    pub(crate) const MDL: u32 = DATA + 0x2_1000;

    pub(crate) const CHUNKS: u32 = DATA + 0x2_2000;

    pub(crate) const LISTS: u32 = DATA + 0x2_3000;

    pub(crate) const INDICES: u32 = DATA + 0x2_3800;

    pub(crate) const LOD_W: u32 = DATA + 0x2_4000;

    pub(crate) const SUBS: u32 = DATA + 0x2_5000;

    pub(crate) const LOD_DATA: u32 = DATA + 0x2_8000;

    pub(crate) const REFS: u32 = DATA + 0x2_c000;

    pub(crate) const PACKETS: u32 = 0x00a0_0000;

    /// Fixture: a character model (0..3 chunks of 1..3 sub-meshes, 1..3 LODs
    /// with weights around the 0.01 threshold, chunk flags picking each of
    /// the three draw paths), the draw-state stack, the packet ring (full for
    /// some seeds) and the gated callee fakes.
    pub(crate) fn oc1460_setup(c: &mut Cpu, seed: u32) {
        oc1460_hook();
        let mut r = fakes::machine(c, seed, 0x1460, 6);
        c.pc = 0x0037_a610;
        c.bus.write32(OC1460_GATE, OC1460_MAGIC);
        let gp = GAME_GP;
        c.bus
            .write32(gp.wrapping_add(0x1420), (seed % 13 == 0) as u32);
        c.bus.write32(gp.wrapping_add(0x1440), seed & 1);
        for off in [0x276c, 0x2768, 0x2764] {
            c.bus.write32(gp.wrapping_sub(off), 0x3c23_d70a);
        }
        // Self.
        c.bus.write32(SELF + 0xe84, DRAW_STATE);
        c.bus.write32(SELF + 0x10d8, VOBJ);
        c.bus.write16(VOBJ + 0x3e0, (r.next_u32() & 0xfc) as u16);
        c.bus.write32(VOBJ + 0x3e4, fakes::FAKE);
        c.bus.write32(SELF + 0x6b90, (seed >> 1) & 1);
        c.bus.write32(SELF + 0x13e8, BONES);
        c.bus.write32(SELF + 0x5a00, PACKETS);
        c.bus.write32(SELF + 0x18f0, RING);
        for i in 0..4 {
            c.bus.write32(SELF + 0x10b0 + 4 * i, r.next_u32());
        }
        for i in 0..0x30 {
            let v = r.edge_f32();
            c.bus.write32(SELF + 0x58a0 + 4 * i, v);
        }
        for i in 0..0x60 {
            let v = r.edge_f32();
            c.bus.write32(BONES + 4 * i, v);
        }
        for i in 0..8 {
            let v = r.next_u32();
            c.bus.write32(DRAW_STATE + 4 * i, v);
        }
        let count = match (seed >> 2) % 5 {
            0 => 2600,
            n => n - 1,
        };
        c.bus.write32(RING, count);
        c.bus.write32(RING + 0x6_8000 + 0x1cc0, r.next_u32());
        c.bus.write32(RING + 0x6_8000 + 0x1cc4, r.next_u32());
        // Model.
        let chunks = (seed / 5) % 4;
        let lods = 1 + (seed / 3) % 3;
        c.bus.write32(MDL + 0x20, CHUNKS - BASE_2);
        c.bus.write32(MDL + 0x3c, LISTS);
        c.bus.write32(MDL + 0x40, LOD_W);
        c.bus.write16(MDL + 0x48, chunks as u16);
        c.bus.write16(MDL + 0x50, lods as u16);
        let weights = [0.0f32, -1.0, 0.5, 0.005, 2.0];
        for j in 0..3 {
            let w = weights[(r.next_u32() as usize + (seed / 7) as usize * (j + 1)) % 5];
            c.bus.write32(LOD_W + 4 * j as u32, w.to_bits());
        }
        if (seed / 7) % 3 == 0 {
            c.bus.write32(LOD_W, 0.5f32.to_bits());
        }
        for k in 0..10u32 {
            c.bus.write32(LISTS + 8 * k, r.next_u32() % 4);
            c.bus.write32(LISTS + 8 * k + 4, INDICES + 16 * k);
            for i in 0..4 {
                c.bus.write32(INDICES + 16 * k + 4 * i, r.next_u32() % 4);
            }
        }
        let flag_set = [0x8001u32, 1, 0x100, 0x8100, 0, 0x8000, 0x101];
        for i in 0..4u32 {
            let ch = CHUNKS + 0x14 * i;
            let flags = flag_set[((seed / 11 + 3 * i) % 7) as usize];
            c.bus.write32(ch, flags);
            c.bus.write32(ch + 4, r.next_u32());
            c.bus.write16(ch + 8, r.next_u32() as u16 & 3);
            c.bus.write8(ch + 0xa, r.next_u32() as u8);
            let subs = 1 + (seed / 2 + i) % 3;
            c.bus.write32(ch + 0xc, subs);
            let sub_base = SUBS + 0x100 * i;
            c.bus.write32(ch + 0x10, sub_base);
            for s in 0..3u32 {
                let refs = REFS + (i * 3 + s) * 0x80;
                c.bus.write32(sub_base + 8 * s, refs);
                c.bus
                    .write32(sub_base + 8 * s + 4, 1 + (seed / 5 + i + s) % 4);
                for q in 0..8u32 {
                    c.bus.write32(refs + 8 * q, r.next_u32());
                    c.bus
                        .write32(refs + 8 * q + 4, LOD_DATA + 0x80 * (r.next_u32() % 30));
                }
            }
        }
        for q in 0..(0x2000 / 32) {
            c.bus.write16(LOD_DATA + 32 * q, 1);
        }
        if seed % 4 == 0 {
            c.next_event = (seed as u64 % 8) * 400;
        }
        // Arguments.
        scramble_args(c, &mut r, seed);
    }

    pub(crate) fn scramble_args(c: &mut Cpu, _r: &mut Rng, seed: u32) {
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = sx(MDL);
        c.g[A2][0] = sx(BASE_2);
        c.g[A3][0] = ((seed / 3) % 2) as u64;
    }

    /// The fixtures reach many distinct paths of the body.
    #[test]
    fn ps2_graphics_man_v99_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = crate::difftest::fresh();
            oc1460_setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s12::f_0037a610__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 15, "only {} distinct paths", seen.len());
    }

    /// Gate of the oc1461 fake (other tests' machines run the real callee).
    pub(crate) const OC1461_GATE: u32 = DATA + 0xe_1460;

    pub(crate) const OC1461_MAGIC: u32 = 0x1461_0808;

    pub(crate) static OC1461_PREV_UVM: AtomicUsize = AtomicUsize::new(0);

    /// `PS2GraphicsMan_UpdateViewMatrices` (0x37d968) stands in as a logged fake.
    pub(crate) fn oc1461_fake_uvm(c: &mut Cpu) {
        if c.bus.read32(OC1461_GATE) != OC1461_MAGIC {
            return fakes::fall_back(c, &OC1461_PREV_UVM, ee::s12::f_0037d968__generated);
        }
        fakes::fake_call(c, 0x0037_d968);
    }

    /// Graphics manager `self`, font, string, packet buffer and colour for
    /// `DrawGlyphs(self, font, text, color, x, y, sx, sy, su, sv, z)`.
    pub(crate) fn oc1461_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x1461_0808, 1);
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s12::OVERRIDE_0037D968),
            oc1461_fake_uvm,
            &OC1461_PREV_UVM,
        );
        c.bus.write32(OC1461_GATE, OC1461_MAGIC);
        c.pc = 0x0037_8808;
        let (gm, font, text, color) = (
            DATA + 0x1_0000,
            DATA + 0x3_0000,
            DATA + 0x3_8000,
            DATA + 0x3_9000,
        );
        let (table, dflt, packet, dma) = (
            DATA + 0x3_1000,
            DATA + 0x3_4000,
            DATA + 0x20_0000,
            DATA + 0x30_0000,
        );
        // Graphics manager: float constants, 3 matrix-state slots of 0x230 bytes.
        for w in 0..0xc0 {
            let v = if seed % 7 == 0 {
                r.edge_f32()
            } else {
                r.f32(4.0)
            };
            c.bus.write32(gm + 0x6a00 + 4 * w, v);
        }
        // `mMatricesValid`: 0 takes the UpdateViewMatrices call.
        c.bus
            .write32(gm + 0x6b90, if seed % 5 == 0 { 0 } else { 1 });
        let slot = r.next_u32() % 3;
        c.bus.write32(gm + 0x10dc, slot);
        // Selects the two glyph-packet layouts (non-zero: first, zero: second).
        c.bus.write32(
            gm + slot * 0x230 + 0x6d40,
            if seed % 2 == 0 {
                0
            } else {
                1 + r.next_u32() % 5
            },
        );
        c.bus.write32(gm + 0x5a00, packet);
        c.bus.write32(gm + 0x18f0, dma);
        c.bus.write32(gm + 0xe84, DATA + 0x2_0000);
        fill(c, &mut r, DATA + 0x2_0000, 8);
        // DMA bookkeeping: counter < 2600 copies the packet header.
        let counts = [0, 7, 2599, 2600, 4000];
        c.bus.write32(dma, counts[(r.next_u32() % 5) as usize]);
        fill(c, &mut r, dma + 0x6_8000 + 0x1cc0, 2);
        // Font: [0] end index, [4] glyph table, [8] default glyph, [0xc] first char,
        // [0x10] last char of the direct table; records of 12 bytes keyed by u16.
        let (lo, hi, extra) = (0x20u32, 0x7eu32, 8u32);
        c.bus.write32(font, (hi - lo + 1) + extra);
        c.bus.write32(font + 4, table);
        c.bus
            .write32(font + 8, if seed % 9 == 0 { 0 } else { dflt });
        c.bus.write32(font + 0xc, lo);
        c.bus.write32(font + 0x10, hi);
        fill(c, &mut r, table, 3 * (hi - lo + 1 + extra));
        fill(c, &mut r, dflt, 3);
        for i in 0..(hi - lo + 1 + extra) {
            let key = if i <= hi - lo {
                lo + i
            } else {
                0x80 + 0x10 * (i - (hi - lo + 1))
            };
            let rec = table + 12 * i;
            let hi_bytes = r.next_u32() & 0xffff_0000;
            c.bus.write32(rec, key | hi_bytes);
        }
        // Text: direct, found-by-search, not-found, below-range and empty.
        let alphabet = [
            0x41u8, 0x6a, 0x20, 0x7e, 0x05, 0x7f, 0x80, 0xa0, 0xf0, 0x85, 0xff, 0x31,
        ];
        let len = if seed % 11 == 0 {
            0
        } else {
            1 + r.next_u32() % 10
        };
        for i in 0..len {
            let b = alphabet[(r.next_u32() % 12) as usize];
            c.bus.write8(text + i, b);
        }
        c.bus.write8(text + len, 0);
        for i in 0..4 {
            c.bus.write32(color + 4 * i, r.f32(1.0));
        }
        c.g[A0][0] = sx(gm);
        c.g[A1][0] = sx(font);
        c.g[A2][0] = sx(text);
        c.g[A3][0] = sx(color);
        for f in 12..=18 {
            c.f[f] = r.f32(8.0);
        }
    }

    /// `DrawGlyphs` builds the VIF/GIF packet for a string (both glyph layouts, the
    /// direct and the searched glyph lookup) against the generated body.
    #[test]
    fn draw_glyphs_matches() {
        check_reaching(
            ee::s12::f_00378808__generated,
            draw_glyphs,
            120,
            &[0x0037_8878],
            &oc1461_setup,
        );
        // Both layouts and the search arm: many distinct cycle totals.
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..120 {
            let mut c = crate::difftest::fresh();
            oc1461_setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s12::f_00378808__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() > 30, "only {} distinct paths", seen.len());
    }

    /// World (`a0`), GS register block, output packet buffer, draw-command
    /// ring, matrix scratch, and the vertex arrays, all inside `DATA`.
    pub(crate) const OC1464_WORLD: u32 = DATA + 0x1_0000;

    pub(crate) const OC1464_REGS: u32 = DATA + 0x2_0000;

    pub(crate) const OC1464_OUT: u32 = DATA + 0x3_0000;

    pub(crate) const OC1464_RING: u32 = DATA + 0x4_0000;

    pub(crate) const OC1464_MAT: u32 = DATA + 0x5_0000;

    pub(crate) const OC1464_PROJ: u32 = DATA + 0x6_0000;

    pub(crate) const OC1464_VEC: u32 = DATA + 0x7_0000;

    pub(crate) const OC1464_POS: u32 = DATA + 0x7_1000;

    pub(crate) const OC1464_UV: u32 = DATA + 0x7_2000;

    pub(crate) const OC1464_COL: u32 = DATA + 0x7_3000;

    pub(crate) const OC1464_IDX: u32 = DATA + 0x7_4000;

    /// Fixture for `PS2GraphicsMan_v72` (draws an indexed triangle list into a
    /// GIF packet): the count (0..6), the strip/textured mode (sign of the
    /// register block halfword), the view-matrix-valid flag and the full or
    /// free command ring all vary with the seed.
    pub(crate) fn oc1464_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x1464, 0);
        let count = seed % 7;
        let neg = (seed / 7) & 1 == 1;
        let have_view = (seed / 14) & 1 == 1;
        let full = (seed / 28) & 1 == 1;
        let w = OC1464_WORLD;
        let rand = |r: &mut crate::difftest::Rng, n: u32| -> Vec<u32> {
            (0..n).map(|_| r.f32(4.0)).collect()
        };
        c.bus.write32(w + 0xe84, OC1464_REGS);
        c.bus
            .write32(w + 0x5a00, OC1464_OUT + (r.next_u32() & 0xf0));
        c.bus.write32(w + 0x18f0, OC1464_RING);
        c.bus.write32(w + 0x6b90, have_view as u32);
        c.bus.write32(w + 0x13e4, OC1464_PROJ);
        let v = rand(&mut r, 16);
        put_words(c, w + 0x6af0, &v);
        let v = rand(&mut r, 16);
        put_words(c, w + 0x6b30, &v);
        let v = rand(&mut r, 16);
        put_words(c, OC1464_PROJ, &v);
        let v = rand(&mut r, 16);
        put_words(c, 0x004f_f1a0, &v);
        c.bus.write32(GAME_GP + 0x2a94, OC1464_MAT);
        for k in 0..4 {
            let v = r.next_u32();
            c.bus.write32(OC1464_REGS + 4 * k, v);
        }
        c.bus
            .write32(OC1464_REGS + 0x10, if neg { 0x8001 } else { 0x0001 });
        let n = if full { 2700 } else { r.next_u32() % 4 };
        c.bus.write32(OC1464_RING, n);
        for k in 0..4 {
            let v = r.next_u32();
            c.bus.write32(OC1464_RING + 0x69cc0 + 4 * k, v);
        }
        let v = rand(&mut r, 3);
        put_words(c, OC1464_VEC, &v);
        let v = rand(&mut r, 8 * 3);
        put_words(c, OC1464_POS, &v);
        let v: Vec<u32> = (0..16).map(|_| r.next_u32()).collect();
        put_words(c, OC1464_UV, &v);
        let v: Vec<u32> = (0..8 * 4).map(|_| r.f32(200.0).wrapping_add(0)).collect();
        put_words(c, OC1464_COL, &v);
        for k in 0..24 {
            let b = (r.next_u32() % 8) as u8;
            c.bus.write8(OC1464_IDX + k, b);
        }
        c.g[A0][0] = w as u64;
        c.g[A1][0] = count as u64;
        c.g[A3][0] = OC1464_IDX as u64;
        c.g[T0][0] = OC1464_POS as u64;
        c.g[T1][0] = OC1464_UV as u64;
        c.g[T2][0] = OC1464_COL as u64;
        c.g[T3][0] = OC1464_VEC as u64;
        c.pc = 0x0037_9bd0;
    }

    /// The fixture reaches both packet kinds, empty and odd counts, the
    /// view-matrix update and the full-ring exit.
    #[test]
    fn ps2_graphics_man_v72_paths() {
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = crate::difftest::fresh();
            oc1464_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s12::f_00379bd0__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 16, "only {} distinct paths", totals.len());
    }

    /// Gate word of the oc1469 fakes (its own word and magic).
    pub(crate) const OC1469_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const OC1469_MAGIC: u32 = 0x1469_0386;

    pub(crate) static OC1469_PREV_MESH: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1469_PREV_EDGE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1469_PREV_VIEW: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1469_fake_mesh(c: &mut Cpu) {
        if c.bus.read32(OC1469_CTRL) != OC1469_MAGIC {
            return fakes::fall_back(c, &OC1469_PREV_MESH, ee::s12::f_00386d10__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0038_6d10, ra);
    }

    pub(crate) fn oc1469_fake_edge(c: &mut Cpu) {
        if c.bus.read32(OC1469_CTRL) != OC1469_MAGIC {
            return fakes::fall_back(c, &OC1469_PREV_EDGE, ee::s12::f_00386dd0__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0038_6dd0, ra);
    }

    pub(crate) fn oc1469_fake_view(c: &mut Cpu) {
        if c.bus.read32(OC1469_CTRL) != OC1469_MAGIC {
            return fakes::fall_back(c, &OC1469_PREV_VIEW, ee::s12::f_0037d968__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0037_d968, ra);
    }

    pub(crate) fn oc1469_hooks() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00386D10),
            oc1469_fake_mesh,
            &OC1469_PREV_MESH,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00386DD0),
            oc1469_fake_edge,
            &OC1469_PREV_EDGE,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0037D968),
            oc1469_fake_view,
            &OC1469_PREV_VIEW,
        );
    }

    /// Fixture: the graphics manager at `OBJ`, its GS-state block, the DMA
    /// state block, the packet buffer and the counter object. Seeds vary the
    /// view-matrix flag (+0x6b90), the gp flag 0x14dc and the counter (< 2600).
    pub(crate) fn oc1469_setup(c: &mut Cpu, seed: u32) {
        const OBJ: u32 = DATA + 0x1_0000;
        let mut r: Rng = fakes::machine(c, seed, 0x38_6e78, 10);
        elf_image(c);
        oc1469_hooks();
        c.bus.write32(OC1469_CTRL, OC1469_MAGIC);
        c.pc = 0x0038_6e78;
        c.g[A0][0] = sx(OBJ);
        let gs = DATA + 0x3_0000;
        let dma = DATA + 0x2_0000;
        let vt = DATA + 0x4_0000;
        let counter = DATA + 0x6_0000;
        c.bus.write32(OBJ + 0xe84, gs);
        c.bus.write32(OBJ + 0x6b90, (seed % 2) as u32);
        c.bus.write32(OBJ + 0x10d8, vt);
        c.bus.write16(vt + 0x50, 8);
        c.bus.write32(vt + 0x54, fakes::FAKE);
        c.bus.write32(OBJ + 0x5a00, DATA + 0x5_0000);
        c.bus.write32(OBJ + 0x5a80, r.next_u32());
        c.bus.write32(OBJ + 0x5a84, r.next_u32());
        for k in 0..8 {
            c.bus.write32(OBJ + 0x5840 + 4 * k, r.next_u32());
        }
        for k in 0..4 {
            c.bus.write32(OBJ + 0xf50 + 4 * k, r.next_u32());
        }
        c.bus.write32(OBJ + 0x18f0, counter);
        let count = if seed % 5 == 0 {
            2600 + seed
        } else {
            seed % 40
        };
        c.bus.write32(counter, count);
        c.bus.write32(GAME_GP + 0x14e4, seed % 4);
        c.bus.write32(GAME_GP + 0x14dc, (seed / 2 % 2) as u32);
        c.bus.write32(GAME_GP + 0x2a94, dma);
    }

    /// `PS2GraphicsMan_v89` (0x386e78, builds the shadow-volume GIF packets
    /// around the mesh and edge passes). The three pass callees are gated
    /// fakes that log their registers; the vtable call lands in the miss hook.
    #[test]
    fn draw_shadow_volume_matches() {
        fakes::covered(
            ee::s12::f_00386e78__generated,
            draw_shadow_volume,
            150,
            &|c, seed| oc1469_setup(c, seed),
        );
    }

    // ------------------------------------------------------------------
    // PS2GraphicsMan_v95 (DrawModel, 0x37e238).

    // ------------------------------------------------------------ tri strip

    // ------------------------------------------------------- skinned shadow

    // ------------------------------------------------------------ emitter

    /// The graphics manager (`a0`), the GS register block, the output packet
    /// stream, the deferred-draw ring, the projection matrix, the argument
    /// blocks and the vertex array, all inside `DATA`.
    pub(crate) const OC1481_WORLD: u32 = DATA + 0x1_0000;

    pub(crate) const OC1481_REGS: u32 = DATA + 0x2_0000;

    pub(crate) const OC1481_OUT: u32 = DATA + 0x3_0000;

    pub(crate) const OC1481_RING: u32 = DATA + 0x4_0000;

    pub(crate) const OC1481_PROJ: u32 = DATA + 0xb_0000;

    pub(crate) const OC1481_MESH: u32 = DATA + 0xc_0000;

    pub(crate) const OC1481_ARGS: u32 = DATA + 0xd_0000;

    pub(crate) const OC1481_MAT: u32 = OC1481_ARGS;

    pub(crate) const OC1481_POS: u32 = OC1481_ARGS + 0x100;

    pub(crate) const OC1481_SIZE: u32 = OC1481_ARGS + 0x110;

    pub(crate) const OC1481_COL: u32 = OC1481_ARGS + 0x120;

    pub(crate) const OC1481_UV0: u32 = OC1481_ARGS + 0x140;

    pub(crate) const OC1481_UV1: u32 = OC1481_ARGS + 0x150;

    pub(crate) const OC1481_VTX: u32 = OC1481_ARGS + 0x200;

    /// Gate word of this module's callee fakes, the stream object and the
    /// addresses the fakes return.
    pub(crate) const OC1481_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const OC1481_STREAM: u32 = DATA + 0xe_1000;

    pub(crate) const OC1481_BEGIN: u32 = DATA + 0xf_0000;

    pub(crate) const OC1481_END: u32 = DATA + 0xf_8000;

    pub(crate) const OC1481_MAGIC: u32 = 0x1481_f00d;

    pub(crate) fn oc1481_f(r: &mut Rng, range: f32) -> f32 {
        f32::from_bits(r.f32(range))
    }

    pub(crate) fn oc1481_put_f32s(c: &mut Cpu, addr: u32, v: &[f32]) {
        for (i, x) in v.iter().enumerate() {
            c.bus.write32(addr + 4 * i as u32, x.to_bits());
        }
    }

    /// A row-major 4x4 matrix close to the identity (w stays near 1, or goes
    /// negative when `behind`), so projected points land around the clip box.
    pub(crate) fn oc1481_put_matrix(c: &mut Cpu, r: &mut Rng, addr: u32, behind: bool) {
        let mut m = [0f32; 16];
        for (i, x) in m.iter_mut().enumerate() {
            *x = oc1481_f(r, 0.25) + if i % 5 == 0 { 1.0 } else { 0.0 };
        }
        if behind {
            m[15] = -1.0;
        }
        oc1481_put_f32s(c, addr, &m);
    }

    /// Fixture of the draw-path functions: the manager (view-matrices-valid
    /// flag, clip box, framebuffer rectangle, stream cursor, deferred ring that
    /// is free or full, GS register block) and the projection matrix.
    pub(crate) fn oc1481_world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let w = OC1481_WORLD;
        let have_view = seed & 1 == 1;
        let full = (seed / 2) % 5 == 0;
        for off in (0x5780..0x6c00).step_by(4) {
            let v = r.f32(4.0);
            c.bus.write32(w + off, v);
        }
        oc1481_put_matrix(c, r, w + 0x6b30, seed % 7 == 0);
        // Clip box: min x/y/z at +0x6b70.., max x/y/z at +0x6b80...
        let k = (r.next_u32() % 4) as f32 * 0.5;
        oc1481_put_f32s(c, w + 0x6b70, &[-1.0 - k, -1.0 - k, -10.0]);
        oc1481_put_f32s(c, w + 0x6b80, &[1.0 + k, 1.0 + k, 10.0]);
        // Framebuffer rectangle and render-state words.
        for (off, m) in [
            (0x5900, 0x280),
            (0x5902, 0x1c0),
            (0x5904, 0x280),
            (0x5906, 0x1c0),
        ] {
            let v = r.next_u32() % m;
            c.bus.write16(w + off, v as u16);
        }
        for off in [0x5a30, 0x5a34, 0x5a3c, 0x5a50, 0x5a84] {
            let v = r.next_u32() & 0xfff;
            c.bus.write32(w + off, v);
        }
        c.bus.write32(w + 0xe84, OC1481_REGS);
        c.bus
            .write32(w + 0x5a00, OC1481_OUT + (r.next_u32() & 0xf0));
        c.bus.write32(w + 0x18f0, OC1481_RING);
        c.bus.write32(w + 0x6b90, have_view as u32);
        c.bus.write32(w + 0x13e4, OC1481_PROJ);
        for k in 0..5 {
            let v = r.next_u32();
            c.bus.write32(OC1481_REGS + 4 * k, v);
        }
        c.bus.write16(OC1481_REGS + 0x10, r.next_u32() as u16);
        // Deferred ring: entry count, and a short matrix-record list so the
        // matrix interning in the view update stays bounded.
        let n = if full { 2700 } else { r.next_u32() % 4 };
        c.bus.write32(OC1481_RING, n);
        for k in 0..2 {
            let v = r.next_u32();
            c.bus.write32(OC1481_RING + 0x6_9cc0 + 4 * k, v);
        }
        c.bus.write32(OC1481_RING + 0x6_9cc8, r.next_u32() % 3);
        let proj: Vec<f32> = (0..16).map(|_| oc1481_f(r, 3.0)).collect();
        oc1481_put_f32s(c, OC1481_PROJ, &proj);
        c.bus.write32(GAME_GP + 0x1384, OC1481_STREAM);
    }

    /// A machine with the world, `a0` = the world and the entry `pc` set.
    pub(crate) fn oc1481_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 0);
        oc1481_world(c, &mut r, seed);
        c.g[A0][0] = OC1481_WORLD as u64;
        c.pc = entry;
        r
    }

    pub(crate) fn oc1481_paths(
        generated: fn(&mut Cpu),
        seeds: u32,
        min: usize,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= min, "only {} distinct paths", totals.len());
    }

    pub(crate) fn oc1481_line_shape_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1481_setup(c, seed, 0x1481_75, 0x0038_1f10);
        oc1481_put_matrix(c, &mut r, OC1481_MAT, false);
        let col: Vec<f32> = (0..4).map(|_| oc1481_f(&mut r, 1.5)).collect();
        oc1481_put_f32s(c, OC1481_COL, &col);
        c.g[A1][0] = OC1481_MAT as u64;
        c.g[A2][0] = OC1481_COL as u64;
        c.g[A3][0] = (r.next_u32() & 0x7fff) as u64;
    }

    /// The fixture reaches the valid/invalid view and free/full ring paths.
    #[test]
    fn ps2_graphics_man_v75_paths() {
        oc1481_paths(
            ee::s12::f_00381f10__generated,
            240,
            4,
            &oc1481_line_shape_setup,
        );
    }

    pub(crate) fn oc1481_restore_setup(c: &mut Cpu, seed: u32) {
        let _ = oc1481_setup(c, seed, 0x1481_37, 0x0037_d450);
    }

    /// `PS2GraphicsMan_RestoreRenderTarget` (restore packet and ring entry)
    /// against the generated body.
    #[test]
    fn restore_render_target_matches() {
        check(
            ee::s12::f_0037d450__generated,
            restore_render_target,
            240,
            &oc1481_restore_setup,
        );
    }

    /// The fixture reaches the free-ring and full-ring paths.
    #[test]
    fn restore_render_target_paths() {
        oc1481_paths(
            ee::s12::f_0037d450__generated,
            240,
            2,
            &oc1481_restore_setup,
        );
    }

    pub(crate) fn oc1481_sprite_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1481_setup(c, seed, 0x1481_78, 0x0037_7cf0);
        let pos = [
            oc1481_f(&mut r, 3.0),
            oc1481_f(&mut r, 3.0),
            oc1481_f(&mut r, 3.0),
            1.0,
        ];
        oc1481_put_f32s(c, OC1481_POS, &pos);
        let size = [oc1481_f(&mut r, 0.5), oc1481_f(&mut r, 0.5)];
        oc1481_put_f32s(c, OC1481_SIZE, &size);
        let col: Vec<f32> = (0..4).map(|_| oc1481_f(&mut r, 1.5)).collect();
        oc1481_put_f32s(c, OC1481_COL, &col);
        for k in 0..2 {
            let a = r.next_u32();
            let b = r.next_u32();
            c.bus.write32(OC1481_UV0 + 4 * k, a);
            c.bus.write32(OC1481_UV1 + 4 * k, b);
        }
        c.g[A1][0] = OC1481_POS as u64;
        c.g[A2][0] = OC1481_SIZE as u64;
        c.g[A3][0] = OC1481_COL as u64;
        c.g[T0][0] = OC1481_UV0 as u64;
        c.g[T1][0] = OC1481_UV1 as u64;
    }

    /// The fixture reaches the clip-reject exit as well as the packet paths.
    #[test]
    fn ps2_graphics_man_v78_paths() {
        oc1481_paths(ee::s12::f_00377cf0__generated, 300, 5, &oc1481_sprite_setup);
    }

    pub(crate) fn oc1481_strip_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1481_setup(c, seed, 0x1481_73, 0x0038_1ad0);
        let n = (seed / 4) % 6;
        for i in 0..6u32 {
            let v = OC1481_VTX + 0x30 * i;
            for k in 0..8 {
                let x = r.next_u32();
                c.bus.write32(v + 4 * k, x);
            }
            for k in 0..3 {
                let x = oc1481_f(&mut r, 3.0);
                c.bus.write32(v + 0x20 + 4 * k, x.to_bits());
            }
            c.bus.write32(v + 0x2c, 1.0f32.to_bits());
        }
        c.g[A1][0] = n as u64;
        c.g[A2][0] = OC1481_VTX as u64;
    }

    /// The fixture reaches many distinct vertex-code sequences (inside,
    /// outside, entering, leaving, crossing, behind the camera).
    #[test]
    fn ps2_graphics_man_v73_paths() {
        oc1481_paths(ee::s12::f_00381ad0__generated, 300, 12, &oc1481_strip_setup);
    }

    // Gated fakes of the sprite-stream callees of the grid mesh draw: with the
    // gate word off they run what the slot held before.
    pub(crate) static OC1481_PREV_BEGIN: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1481_PREV_HEADER: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1481_PREV_END: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1481_fake_begin(c: &mut Cpu) {
        if c.bus.read32(OC1481_CTRL) != OC1481_MAGIC {
            return fakes::fall_back(c, &OC1481_PREV_BEGIN, ee::s12::f_0038f460__generated);
        }
        fakes::fake_call(c, 0x0038_f460);
    }

    pub(crate) fn oc1481_fake_header(c: &mut Cpu) {
        if c.bus.read32(OC1481_CTRL) != OC1481_MAGIC {
            return fakes::fall_back(c, &OC1481_PREV_HEADER, ee::s12::f_0037e120__generated);
        }
        fakes::fake_call(c, 0x0037_e120);
    }

    pub(crate) fn oc1481_fake_end(c: &mut Cpu) {
        if c.bus.read32(OC1481_CTRL) != OC1481_MAGIC {
            return fakes::fall_back(c, &OC1481_PREV_END, ee::s12::f_0038f668__generated);
        }
        fakes::fake_call(c, 0x0038_f668);
    }

    pub(crate) fn oc1481_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038F460),
            oc1481_fake_begin,
            &OC1481_PREV_BEGIN,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0037E120),
            oc1481_fake_header,
            &OC1481_PREV_HEADER,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038F668),
            oc1481_fake_end,
            &OC1481_PREV_END,
        );
    }

    pub(crate) fn oc1481_grid_setup(c: &mut Cpu, seed: u32) {
        oc1481_install_fakes();
        let mut r = fakes::machine(c, seed, 0x1481_85, 3);
        oc1481_world(c, &mut r, seed);
        let m = OC1481_MESH;
        c.bus.write32(OC1481_CTRL, OC1481_MAGIC);
        // Call 0 (begin block) returns the packet cursor, call 2 (end block)
        // the aligned end address.
        c.bus.write32(fakes::LOG_RESULTS, OC1481_BEGIN);
        c.bus.write32(fakes::LOG_RESULTS + 8, OC1481_END);
        c.bus.write32(m + 0x1a4, (seed / 4) & 1);
        c.bus.write32(m + 0x1a0, r.next_u32() % 2);
        c.bus.write32(m + 0x1c4, OC1481_WORLD);
        let scale = oc1481_f(&mut r, 3.0);
        c.bus.write32(m + 0x194, scale.to_bits());
        for k in 0..2 {
            let t = r.next_u32();
            c.bus.write32(m + 0x1ac + 4 * k, t);
        }
        oc1481_put_matrix(c, &mut r, OC1481_MAT, false);
        c.g[A0][0] = m as u64;
        c.g[A1][0] = OC1481_MAT as u64;
        c.g[A2][0] = (r.next_u32() & 0xffff) as u64;
        c.g[A3][0] = ((seed / 8) & 1) as u64;
        c.pc = 0x0038_5c10;
    }

    /// The fixture reaches flip, view update, free/full ring and the flag
    /// variants.
    #[test]
    fn cps2_grid_mesh_draw_paths() {
        oc1481_paths(ee::s12::f_00385c10__generated, 240, 6, &oc1481_grid_setup);
    }

    /// Gate word of the oc1482 fakes (its own word and magic), the per-call
    /// "result is zero" mask and the per-call "result is negative" mask the
    /// virtual-call miss hook applies (bit n = the n-th logged call).
    pub(crate) const OC1482_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const OC1482_MAGIC: u32 = 0x1482_0274;

    pub(crate) const OC1482_ZERO: u32 = OC1482_CTRL + 4;

    pub(crate) const OC1482_NEG: u32 = OC1482_CTRL + 8;

    /// Fixture addresses (all outside the fakes' pointer range DATA..DATA+0x40000).
    pub(crate) const OC1482_OBJ: u32 = DATA + 0x5_0000;

    pub(crate) const OC1482_MOD1: u32 = DATA + 0x6_0000;

    pub(crate) const OC1482_MOD2: u32 = DATA + 0x6_1000;

    pub(crate) const OC1482_EXEC: u32 = DATA + 0x6_2000;

    pub(crate) const OC1482_COUNTER: u32 = DATA + 0x7_0000;

    pub(crate) const OC1482_VT: u32 = DATA + 0x8_0000;

    pub(crate) const OC1482_GS: u32 = DATA + 0x8_1000;

    pub(crate) const OC1482_DMA: u32 = DATA + 0x8_2000;

    /// Gated fakes for every callee that has an override slot: with the
    /// gate word set they log the registers (`fakes::fake`) and return; with
    /// it clear they run what the slot held before.
    macro_rules! oc1482_fakes {
        ($($fake:ident, $slot:path, $gen:path, $addr:expr;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1482_CTRL) != OC1482_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*

            fn oc1482_hooks() {
                $(
                    fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
                )*
            }
        };
    }

    oc1482_fakes! {
        oc1482_fake_synctask, ee::s14::OVERRIDE_003E5928, ee::s14::f_003e5928__generated, 0x003e_5928;
        oc1482_fake_memset, ee::s14::OVERRIDE_003E6448, ee::s14::f_003e6448__generated, 0x003e_6448;
        oc1482_fake_exec_cb, ee::s10::OVERRIDE_00317328, ee::s10::f_00317328__generated, 0x0031_7328;
        oc1482_fake_load_complete, ee::s10::OVERRIDE_00317600, ee::s10::f_00317600__generated, 0x0031_7600;
        oc1482_fake_load_update, ee::s10::OVERRIDE_003175A0, ee::s10::f_003175a0__generated, 0x0031_75a0;
        oc1482_fake_load_init, ee::s10::OVERRIDE_00317530, ee::s10::f_00317530__generated, 0x0031_7530;
        oc1482_fake_frame_check, ee::s10::OVERRIDE_00319D18, ee::s10::f_00319d18__generated, 0x0031_9d18;
        oc1482_fake_frame_begin, ee::s10::OVERRIDE_00319D10, ee::s10::f_00319d10__generated, 0x0031_9d10;
        oc1482_fake_reset_bloom, ee::s12::OVERRIDE_0036C740, ee::s12::f_0036c740__generated, 0x0036_c740;
        oc1482_fake_blur_down, ee::s12::OVERRIDE_0036B9D8, ee::s12::f_0036b9d8__generated, 0x0036_b9d8;
        oc1482_fake_blend_fill, ee::s12::OVERRIDE_0036C188, ee::s12::f_0036c188__generated, 0x0036_c188;
        oc1482_fake_bloom_comp, ee::s12::OVERRIDE_0036C398, ee::s12::f_0036c398__generated, 0x0036_c398;
        oc1482_fake_path3, ee::s12::OVERRIDE_00368138, ee::s12::f_00368138__generated, 0x0036_8138;
        oc1482_fake_render_frame, ee::s12::OVERRIDE_00363490, ee::s12::f_00363490__generated, 0x0036_3490;
        oc1482_fake_defer_reset, ee::s12::OVERRIDE_00362CC8, ee::s12::f_00362cc8__generated, 0x0036_2cc8;
        oc1482_fake_tex_end, ee::s12::OVERRIDE_003673D0, ee::s12::f_003673d0__generated, 0x0036_73d0;
        oc1482_fake_intc_end, ee::s12::OVERRIDE_00361F90, ee::s12::f_00361f90__generated, 0x0036_1f90;
        oc1482_fake_wait_sema, ee::s15::OVERRIDE_00423DE0, ee::s15::f_00423de0__generated, 0x0042_3de0;
        oc1482_fake_signal_sema, ee::s15::OVERRIDE_00423DC0, ee::s15::f_00423dc0__generated, 0x0042_3dc0;
        oc1482_fake_inval_dcache, ee::s15::OVERRIDE_004247D8, ee::s15::f_004247d8__generated, 0x0042_47d8;
        oc1482_fake_view_mats, ee::s12::OVERRIDE_0037D968, ee::s12::f_0037d968__generated, 0x0037_d968;
        oc1482_fake_sprs_begin, ee::s12::OVERRIDE_0038F460, ee::s12::f_0038f460__generated, 0x0038_f460;
        oc1482_fake_sprs_end, ee::s12::OVERRIDE_0038F668, ee::s12::f_0038f668__generated, 0x0038_f668;
        oc1482_fake_wake_strips, ee::s12::OVERRIDE_003885E0, ee::s12::f_003885e0__generated, 0x0038_85e0;
    }

    /// The miss hook for virtual calls into FAKE: the shared fake, then the
    /// per-call result mask (zero / negative v0) of this fixture.
    pub(crate) fn oc1482_miss(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake_call(c, target);
        if n < 32 {
            if (c.bus.read32(OC1482_ZERO) >> n) & 1 != 0 {
                c.g[V0][0] = 0;
            } else if (c.bus.read32(OC1482_NEG) >> n) & 1 != 0 {
                c.g[V0][0] = sx(c.g[V0][0] as u32 | 0x8000_0000);
            }
        }
    }

    /// `fakes::machine` plus the gated fakes, the gate word and the masks.
    pub(crate) fn oc1482_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = fakes::machine(c, seed, salt, calls);
        oc1482_hooks();
        c.hooks.miss = oc1482_miss;
        c.bus.write32(OC1482_CTRL, OC1482_MAGIC);
        c.bus.write32(OC1482_ZERO, r.next_u32() & r.next_u32());
        c.bus.write32(OC1482_NEG, r.next_u32());
        r
    }

    /// Random words at `addr..addr + 4 * n`.
    pub(crate) fn oc1482_words(c: &mut Cpu, r: &mut Rng, addr: u32, n: u32) {
        for k in 0..n {
            c.bus.write32(addr + 4 * k, r.next_u32());
        }
    }

    /// A vtable at `vt` whose entries `{delta: i16, fn: FAKE}` sit at the
    /// given offsets (delta at `off`, function at `off + 4`).
    pub(crate) fn oc1482_vtable(c: &mut Cpu, r: &mut Rng, vt: u32, offs: &[u32]) {
        for &off in offs {
            c.bus.write16(vt + off, (r.next_u32() & 0xf8) as u16);
            c.bus.write32(vt + off + 4, fakes::FAKE);
        }
    }

    /// The GS-state block at `OBJ+0xe84` (read and rewritten by the packet
    /// builders) and the packet counter object at `OBJ+0x18f0`: small
    /// counters take the "record the DMA tag" path, large ones skip it.
    pub(crate) fn oc1482_gs_and_counter(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(OC1482_OBJ + 0xe84, OC1482_GS);
        oc1482_words(c, r, OC1482_GS, 6);
        c.bus.write32(OC1482_OBJ + 0x6b90, (seed % 2) as u32);
        c.bus.write32(OC1482_OBJ + 0x18f0, OC1482_COUNTER);
        let count = if seed % 5 == 0 {
            2600 + seed
        } else {
            seed % 40
        };
        c.bus.write32(OC1482_COUNTER, count);
        oc1482_words(c, r, OC1482_COUNTER + 0x68000 + 0x1cc0, 2);
        c.bus.write32(GAME_GP + 0x2a94, OC1482_DMA);
        // The constant 16-byte block the functions copy into the GS state.
        oc1482_words(c, r, 0x0050_1420, 5);
    }

    // ---- DrawBoardWake (PS2GraphicsMan_v90) ------------------------------

    /// Fixture: the manager at `OBJ`; seeds vary the view-matrix flag, the
    /// strip count (0..3: no loop / one / two passes) and the packet counter.
    pub(crate) fn oc1482_wake_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1482_machine(c, seed, 0x3883b8, 5);
        c.pc = 0x0038_83b8;
        c.g[A0][0] = sx(OC1482_OBJ);
        c.g[A2][0] = (seed % 4) as u64;
        oc1482_gs_and_counter(c, &mut r, seed);
        c.bus.write32(OC1482_OBJ + 0x5a00, r.next_u32());
    }

    /// `DrawBoardWake` (0x3883b8): clears the GS-state blend bits, memsets
    /// the DMA block, emits the wake strips in a loop and records the packet
    /// when the counter is below 2600. Callees are gated fakes.
    #[test]
    fn draw_board_wake_matches() {
        fakes::covered(
            ee::s12::f_003883b8__generated,
            draw_board_wake,
            200,
            &|c, seed| oc1482_wake_setup(c, seed),
        );
    }

    // ---- DrawTrail (PS2GraphicsMan_v85) -----------------------------------

    // ---- EndFrame ---------------------------------------------------------

    // ---- App_RunModuleLoop ------------------------------------------------

    /// Fixture: the application manager at `OBJ` (module words +0/+4, execution
    /// manager +8 whose vtable pointer is at its +8, state +0x58, its own
    /// vtable +0x5c), one shared vtable of FAKE entries. State 3 ("ending")
    /// with a non-zero first result leaves the loop for real; every other
    /// seed unwinds out of the endless loop at a chosen fake call.
    pub(crate) fn oc1482_app_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1482_machine(c, seed, 0x316f00, 40);
        c.pc = 0x0031_6f00;
        c.g[A0][0] = sx(OC1482_OBJ);
        let state = [3u32, 1, 2, 0, 3, 5, 2, 0xffff_fffe][(seed % 8) as usize];
        let ends = seed % 8 == 0;
        let offs: Vec<u32> = (0..0x70).step_by(8).collect();
        oc1482_vtable(c, &mut r, OC1482_VT, &offs);
        c.bus.write32(OC1482_OBJ, OC1482_MOD1);
        c.bus
            .write32(OC1482_OBJ + 4, if seed % 3 == 0 { 0 } else { OC1482_MOD2 });
        c.bus.write32(OC1482_OBJ + 8, OC1482_EXEC);
        c.bus.write32(OC1482_OBJ + 0x58, state);
        c.bus.write32(OC1482_OBJ + 0x5c, OC1482_VT);
        c.bus.write32(OC1482_MOD1, OC1482_VT);
        c.bus.write32(OC1482_MOD2, OC1482_VT);
        c.bus.write32(OC1482_EXEC + 8, OC1482_VT);
        c.bus.write32(OC1482_OBJ + 0x1c, r.next_u32() % 100);
        c.bus.write32(OC1482_OBJ + 0x20, r.next_u32() % 4);
        c.bus.write32(OC1482_OBJ + 0x34, (seed / 8) % 2);
        c.bus.write32(OC1482_OBJ + 0x10, 60 + r.next_u32() % 5);
        for off in [0x24u32, 0x2c, 0x30] {
            let w = r.f32(2.0);
            c.bus.write32(OC1482_OBJ + off, w);
        }
        if ends {
            // The first state-3 virtual call (fake call 4) must return non-zero.
            let z = c.bus.read32(OC1482_ZERO);
            c.bus.write32(OC1482_ZERO, z & !(1 << 4));
            c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
        } else {
            c.bus.write32(fakes::LOG_UNWIND_AT, 5 + (seed / 8) % 30);
        }
    }

    /// The fixtures reach many distinct paths of the dispatcher (cycle
    /// totals of the generated run over the seeds).
    #[test]
    fn app_run_module_loop_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..300 {
            let mut c = crate::difftest::fresh();
            oc1482_app_setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s10::f_00316f00__generated);
            seen.insert(c.cycles - before);
        }
        assert!(
            seen.len() >= 12,
            "only {} distinct paths: {seen:?}",
            seen.len()
        );
    }

    pub(crate) const OC1483_MSRC: u32 = DATA + 0x7_c000;

    /// Random floats in [-range, range) over `words` words.
    pub(crate) fn oc1483_fill_f32(
        c: &mut Cpu,
        r: &mut crate::difftest::Rng,
        a: u32,
        words: u32,
        range: f32,
    ) {
        for i in 0..words {
            let v = r.f32(range);
            c.bus.write32(a + 4 * i, v);
        }
    }

    /// `PS2GraphicsMan_v86(gm, m)` (the trail variant with depth fade): sets
    /// the display-state mode bits, concatenates the view matrix with `m`
    /// (VU0), emits a 0x80-byte GIF packet of the matrices and, below 2600
    /// packets, links it into the DMA chain.
    pub(crate) fn oc1483_v86_setup(c: &mut Cpu, seed: u32) {
        oc1483_hook();
        let mut r = fakes::machine(c, seed, 0x1483_0002, 16);
        oc1483_common(c, &mut r, seed);
        oc1483_w(c, OC1483_GM + 0x6b90, r.next_u32() & 1);
        oc1483_fill_f32(c, &mut r, OC1483_GM + 0x5860, 16, 4.0);
        oc1483_fill_f32(c, &mut r, OC1483_MSRC + 0x50, 16, 4.0);
        c.g[A0][0] = OC1483_GM as u64;
        c.g[A1][0] = OC1483_MSRC as u64;
        c.pc = 0x0038_16f0;
    }

    /// Gate word of the oc1568 fakes (own word and magic).
    pub(crate) const OC1568_CTRL: u32 = DATA + 0xe_8000;

    pub(crate) const OC1568_MAGIC: u32 = 0x1568_0278;

    /// Fixture addresses, all outside the fakes' pointer range DATA..DATA+0x40000.
    pub(crate) const OC1568_OBJ: u32 = DATA + 0x5_0000;

    pub(crate) const OC1568_COUNTER: u32 = DATA + 0x7_0000;

    pub(crate) const OC1568_GS: u32 = DATA + 0x8_1000;

    pub(crate) const OC1568_TBL: u32 = DATA + 0x8_2000;

    pub(crate) const OC1568_TEX: u32 = DATA + 0x8_3000;

    pub(crate) const OC1568_ARGS: u32 = DATA + 0x8_4000;

    /// Gated fakes for the callees that have override slots: with the gate
    /// word set they log the registers (`fakes::fake`) and return; with it
    /// clear they run what the slot held before.
    macro_rules! oc1568_fakes {
        ($($fake:ident, $slot:path, $gen:path, $addr:expr;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1568_CTRL) != OC1568_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*

            fn oc1568_hooks() {
                $(
                    fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
                )*
            }
        };
    }

    oc1568_fakes! {
        oc1568_fake_mem_free, ee::s10::OVERRIDE_00317E98, ee::s10::f_00317e98__generated, 0x0031_7e98;
        oc1568_fake_sprs_begin, ee::s12::OVERRIDE_0038F460, ee::s12::f_0038f460__generated, 0x0038_f460;
        oc1568_fake_sprs_end, ee::s12::OVERRIDE_0038F668, ee::s12::f_0038f668__generated, 0x0038_f668;
    }

    /// `fakes::machine` plus the gated fakes and the gate word.
    pub(crate) fn oc1568_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, calls);
        oc1568_hooks();
        c.bus.write32(OC1568_CTRL, OC1568_MAGIC);
        r
    }

    /// `DrawTransition`: manager at `OBJ` with GS state, texture table and
    /// packet counter; the SPR stream calls are gated fakes. Seeds vary the
    /// texture size sign, the counter (below or above 2600) and the unwind.
    #[test]
    fn draw_transition_matches() {
        fakes::covered(
            ee::s12::f_0037cc98__generated,
            draw_transition,
            200,
            &|c, seed| {
                let mut r = oc1568_machine(c, seed, 0x37cc98, 2);
                c.pc = 0x0037_cc98;
                c.g[A0][0] = sx(OC1568_OBJ);
                c.g[A1][0] = sx(OC1568_ARGS);
                c.bus.write32(OC1568_ARGS + 4, seed % 3);
                c.bus.write32(OC1568_OBJ + 0xe84, OC1568_GS);
                for k in 0..0x20 {
                    c.bus.write32(OC1568_GS + 4 * k, r.next_u32());
                }
                c.bus.write32(OC1568_OBJ + 0x18f4, OC1568_TBL);
                for i in 0..3u32 {
                    c.bus.write32(OC1568_TBL + 8 + 4 * i, OC1568_TEX + 0x40 * i);
                    let size = if seed % 3 == 0 {
                        r.next_u32() | 0x8000_0000
                    } else {
                        r.next_u32() >> 8
                    };
                    c.bus.write32(OC1568_TEX + 0x40 * i + 0x28, size);
                }
                c.bus.write32(OC1568_OBJ + 0x18f0, OC1568_COUNTER);
                let count = if seed % 4 == 0 {
                    2600 + seed
                } else {
                    seed % 40
                };
                c.bus.write32(OC1568_COUNTER, count);
                for k in 0..2 {
                    c.bus
                        .write32(OC1568_COUNTER + 0x68000 + 0x1cc0 + 4 * k, r.next_u32());
                }
                for off in [
                    0x5a00u32, 0x5a54, 0x5a58, 0x5a5c, 0x5a80, 0x5a88, 0x5900, 0x5904,
                ] {
                    c.bus.write32(OC1568_OBJ + off, r.next_u32() & 0x3ff);
                }
                c.bus.write32(GAME_GP + 0x1384, r.next_u32());
            },
        );
    }
}
