//! `src/render/particle.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::lw_at_2 as lw_at;

use crate::guest::Addr;
use crate::ps2f::FpuF32;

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
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0037_1318, dynamic_emitter_load, "DynamicEmitter_Load"),
    (
        0x0038_a6a8,
        irradiance_add_dynamic_light,
        "Irradiance_AddDynamicLight",
    ),
    (
        0x0037_e120,
        ps2_graphics_man_emit_model_header,
        "PS2GraphicsMan_EmitModelHeader",
    ),
    (
        0x0037_e238,
        ps2_graphics_man_v95,
        "PS2GraphicsMan_DrawModel",
    ),
    (0x0038_1ad0, ps2_graphics_man_v73, "DrawLineStrip"),
    (0x0038_5c10, cps2_grid_mesh_draw, "cPS2GridMesh_Draw"),
];

/// Same-shard direct callees used above.
pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const POINT_BOX_DISTANCE: Callee = Callee {
        addr: 0x003a_9e50,
        f: ee::s13::cWorldCache_PointBoxDistance,
    };

    pub const IS_HULL_RESIDENT: Callee = Callee {
        addr: 0x003a_8618,
        f: ee::s13::cWorldCache_IsHullResident,
    };

    pub const REQUEST_HULL: Callee = Callee {
        addr: 0x003a_8448,
        f: ee::s13::cWorldCache_RequestHull,
    };

    pub const STREAMER_UPDATE_VIEW_NODE: Callee = Callee {
        addr: 0x003a_a028,
        f: ee::s13::cWorldCache_StreamerUpdateViewNode,
    };

    pub const HUD_DRAW_PANEL_SEGMENT: Callee = Callee {
        addr: 0x0021_ea00,
        f: ee::s05::HUD_DrawPanelSegment,
    };

    /// HUD helpers (cross-shard, through the function table).
    pub const HUD_GET_ELEM_COLOR: u32 = 0x001e_91a8;

    pub const HUD_GET_ELEM_POS: u32 = 0x001e_91f8;

    pub const HUD_GET_ELEM_SIZE: u32 = 0x001e_9220;

    pub const HUD_ALIGN_ELEM_POS: u32 = 0x001f_10f8;

    pub const HUD_DRAW_SPRITE: u32 = 0x001f_1190;

    pub const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;

    pub const SPOT_LIGHT_VECTOR: Callee = Callee {
        addr: 0x0038_a530,
        f: ee::s12::Irradiance_SpotLightVector,
    };

    pub const POINT_LIGHT_VECTOR: Callee = Callee {
        addr: 0x0038_a618,
        f: ee::s12::Irradiance_PointLightVector,
    };

    pub const ADD_DIRECTIONAL: Callee = Callee {
        addr: 0x0038_9520,
        f: ee::s12::Irradiance_AddDirectional,
    };

    pub const SAMPLE_SURFACE_COLOURS: Callee = Callee {
        addr: 0x002e_db20,
        f: ee::s09::WorldPainter_SampleSurfaceColours,
    };

    pub const LERP_VIEW_COLOURS: Callee = Callee {
        addr: 0x002e_d338,
        f: ee::s09::WorldPainter_LerpViewColours,
    };

    pub const BLEND_VIEW_COLOURS: Callee = Callee {
        addr: 0x002e_d1d0,
        f: ee::s09::WorldPainter_BlendViewColours,
    };

    pub const GET_IRRADIANCE0: Callee = Callee {
        addr: 0x002e_e318,
        f: ee::s09::WorldPainter_GetIrradiance0,
    };

    pub const GET_IRRADIANCE1: Callee = Callee {
        addr: 0x002e_e340,
        f: ee::s09::WorldPainter_GetIrradiance1,
    };

    pub const GET_IRRADIANCE2: Callee = Callee {
        addr: 0x002e_e368,
        f: ee::s09::WorldPainter_GetIrradiance2,
    };

    pub const COMPUTE_COLOUR_FACTOR: Callee = Callee {
        addr: 0x002e_df00,
        f: ee::s09::WorldPainter_ComputeColourFactor,
    };

    pub const GET_LIGHTING28: Callee = Callee {
        addr: 0x002e_eff0,
        f: ee::s09::WorldPainter_GetLighting28,
    };

    /// Cross-shard (function table).
    pub const SECTION_GET_EVENT_WORLD_SECTION: u32 = 0x0022_e098;

    pub const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;

    pub const IRRADIANCE_SCALE: u32 = 0x0038_97a0;

    pub const IRRADIANCE_SCALE_IN_PLACE: u32 = 0x0038_9810;

    pub const IRRADIANCE_ADD: u32 = 0x0038_9730;

    // Graphics (shard 12).

    pub const CPS2_MEM_CARD_SET_STATE: Callee = Callee {
        addr: 0x002c_48c0,
        f: ee::s08::cPS2MemCard_SetState,
    };

    pub const CUT_SCENE_TRANSITION_SAVE_VIEWPORT: Callee = Callee {
        addr: 0x002e_aa28,
        f: ee::s09::cCutSceneTransitionMan_SaveViewport,
    };

    pub const BUILTIN_DELETE_4: Callee = Callee {
        addr: 0x0031_7e50,
        f: ee::s10::__builtin_delete,
    };

    pub const CPS2_CHUNK_RESOLVE_DTOR_STUB: Callee = Callee {
        addr: 0x003a_ae60,
        f: ee::s13::cPS2ChunkResolve_DtorStub,
    };

    pub const CHASE_CAMERA_ALGORITHM_CTOR: Callee = Callee {
        addr: 0x0016_2318,
        f: ee::s01::ChaseCameraAlgorithm_ctor,
    };

    pub const BXSTRING_ASSIGN_CSTR: Callee = Callee {
        addr: 0x0031_84e8,
        f: ee::s10::cBXString_assign_cstr,
    };

    pub const BXSTRING_CONCAT_IN_PLACE: Callee = Callee {
        addr: 0x0031_8830,
        f: ee::s10::cBXString_ConcatInPlace,
    };

    /// Library entry points reached through the function table.
    pub const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;

    pub const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;

    pub const BENEW_RACE_INT_IS_STATION_TRACK_BY_INDEX: u32 = 0x0014_4cc0;

    pub const SCE_MC_SEEK: u32 = 0x0040_9f28;

    pub const SCE_MC_READ: u32 = 0x0040_a090;

    pub const SCE_MC_WRITE: u32 = 0x0040_a1a8;

    pub const SCE_MC_MKDIR: u32 = 0x0040_9e38;

    pub const SCE_MC_DELETE: u32 = 0x0040_aa68;

    pub const STRLEN: u32 = 0x0041_6810;

    pub(crate) const PS2_GRAPHICS_MAN_EMIT_MODEL_MATRIX2: Callee = Callee {
        addr: 0x0037_e040,
        f: ee::s12::PS2GraphicsMan_EmitModelMatrix2,
    };

    pub(crate) const PS2_GRAPHICS_MAN_EMIT_MODEL_LIGHTING: Callee = Callee {
        addr: 0x0037_e098,
        f: ee::s12::PS2GraphicsMan_EmitModelLighting,
    };
}

// ---------------------------------------------------------------------------
// Lights.

/// Point light fields read by `WorldLightMan_LightDistance`.
pub(crate) mod light {

    pub const RADIUS: u32 = 0x1c;

    pub const DIR: u32 = 0x2c;

    pub const POS: u32 = 0x38;
}

// ---------------------------------------------------------------------------
// Dynamic emitters.

/// `DynamicEmitter` fields.
pub(crate) mod emitter {}

// ---------------------------------------------------------------------------
// Texture sampling.

/// Texture record fields (`PS2GraphicsMan` texture table, `+0x18f4`).
pub(crate) mod texture {}

/// Dynamic light fields.
pub(crate) mod dyn_light {

    pub const KIND: u32 = 0x10;

    pub const INTENSITY: u32 = 0x14;

    pub const RANGE: u32 = 0x1c;

    pub const COLOUR: u32 = 0x20;

    /// Cone/radius falloff exponent kind (`lb`): 1 linear, 2 square, 3 cube.
    pub const SHAPE: u32 = 0x64;

    /// Distance falloff exponent (`lb`).
    pub const EXPONENT: u32 = 0x65;

    pub const INNER: u32 = 0x5c;

    pub const OUTER: u32 = 0x60;
}

// ---------------------------------------------------------------------------
// Layout of the graphics manager (`PS2GraphicsMan`, the particle/view
// manager these functions belong to).

pub(crate) mod man {
    /// Pointer to the camera matrix the view matrices are built from.
    #[cfg(test)]
    pub const CAMERA: u32 = 0x13e4;

    /// The defer manager (scissor and matrix records).
    #[cfg(test)]
    pub const DEFER: u32 = 0x18f0;

    /// World matrix (projection `WORLD * CAMERA` goes to `VIEW_PROJ`).
    #[cfg(test)]
    pub const WORLD: u32 = 0x6af0;
}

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

/// `lwc1 f, a`, returning the value.
#[inline(always)]
pub(crate) fn ldf(c: &mut Cpu, f: usize, a: u32) -> FpuF32 {
    c.lwc1(f, a);
    FpuF32(c.f[f])
}

/// FPU register `f`.
#[inline(always)]
pub(crate) fn fr(c: &Cpu, f: usize) -> FpuF32 {
    FpuF32(c.f[f])
}

/// Set FPU register `f`.
#[inline(always)]
pub(crate) fn setf(c: &mut Cpu, f: usize, v: FpuF32) {
    c.f[f] = v.0;
}

/// `lui at, hi(bits); mtc1 at, f`: a float constant through `at`.
#[inline(always)]
pub(crate) fn fconst(c: &mut Cpu, f: usize, bits: u32) -> FpuF32 {
    c.g[AT][0] = bits as u64;
    c.f[f] = bits;
    FpuF32(bits)
}

/// `c.lt.s a, b` leaving the condition bit.
#[inline(always)]
pub(crate) fn lt(c: &mut Cpu, a: FpuF32, b: FpuF32) -> bool {
    let r = a.lt(b);
    abi::set_fcc(c, r);
    r
}

/// `c.le.s a, b`.
#[inline(always)]
pub(crate) fn le(c: &mut Cpu, a: FpuF32, b: FpuF32) -> bool {
    let r = a.le(b);
    abi::set_fcc(c, r);
    r
}

/// `c.eq.s a, b`.
#[inline(always)]
pub(crate) fn eq(c: &mut Cpu, a: FpuF32, b: FpuF32) -> bool {
    let r = a.eq_s(b);
    abi::set_fcc(c, r);
    r
}

/// `x + y` of two sign-extended words (`addu`).
#[inline(always)]
pub(crate) fn add32(x: u64, y: u64) -> u64 {
    sx((x as u32).wrapping_add(y as u32))
}

/// `sll x, n` (32-bit, sign-extended).
#[inline(always)]
pub(crate) fn shl32(x: u64, n: u32) -> u64 {
    sx((x as u32) << n)
}

/// `sra x, n`.
#[inline(always)]
pub(crate) fn sra32(x: u64, n: u32) -> u64 {
    sx(((x as u32) as i32 >> n) as u32)
}

/// `srl x, n`.
#[inline(always)]
pub(crate) fn srl32(x: u64, n: u32) -> u64 {
    sx((x as u32) >> n)
}

/// `lq gpr, from; sq gpr, to` (a quadword moved through a GPR).
#[inline(always)]
pub(crate) fn copy_q(c: &mut Cpu, gpr: usize, from: u32, to: u32) {
    c.lq(gpr, from);
    c.sq(gpr, to);
}

/// `lqc2 vf3, a; lqc2 vf4, b; vadd vf5, vf3, vf4; sqc2 vf5, out`.
#[inline(always)]
pub(crate) fn vadd(c: &mut Cpu, a: u32, b: u32, out: u32) {
    c.lqc2(3, a);
    c.lqc2(4, b);
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, out);
}

/// `lqc2 vf4, v; qmtc2 rt, vf3; vmulx vf5, vf4, vf3x; sqc2 vf5, out`:
/// a vector scaled by the float bits the original left in GPR `rt`.
#[inline(always)]
pub(crate) fn vscale(c: &mut Cpu, v: u32, rt: usize, out: u32) {
    c.lqc2(4, v);
    c.qmtc2(rt, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, out);
}

/// The common epilogue tail: `addiu sp, sp, size; jr ra` with `ra` as it is.
#[inline(always)]
pub(crate) fn leave(c: &mut Cpu, size: u32) {
    let ra = r32(c, RA);
    c.g[SP][0] = sx(sp(c).wrapping_add(size));
    c.pc = ra;
}

// ---------------------------------------------------------------------------
// Irradiance.

pub(crate) const IR_ENTRY: u32 = 0x0038_a6a8;

pub(crate) const IR_END: u32 = 0x0038_abf8;

/// Heads of the two integer-power loops (resume entries).
pub(crate) const IR_POW_OUTER: u32 = 0x0038_a900;

pub(crate) const IR_POW_INNER: u32 = 0x0038_aa20;

/// `switch (exponent)` jump tables (.rodata) of the two falloff branches.
pub(crate) const IR_TABLE_OUTER: u32 = 0x0049_2e30;

pub(crate) const IR_TABLE_INNER: u32 = 0x0049_2e50;

/// `void Irradiance_AddDynamicLight(Irradiance* irr, const Vec3* pos,
/// const DynLight* light)` (0x38a6a8): spot (kind 1) and point (kind 2)
/// lights as a directional contribution (`Irradiance_AddDirectional`)
/// scaled by the angular and distance falloffs (integer powers through a
/// `switch` on the exponent, or a square-and-multiply loop), clamped to
/// [0, 5]. Dispatcher-shaped in the original: re-entered at the power
/// loops' heads after an unwind.
pub fn irradiance_add_dynamic_light(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame { size: 0x60 };
        match c.pc {
            IR_ENTRY => ir_entry(c, frame),
            IR_POW_OUTER => {
                if !pow_loop(c, 1, IR_POW_OUTER) {
                    return Ok(());
                }
                ir_outer_done(c, frame)
            }
            IR_POW_INNER => {
                if !pow_loop(c, 3, IR_POW_INNER) {
                    return Ok(());
                }
                ir_inner_done(c, frame)
            }
            pc => {
                c.jump_out(pc, IR_ENTRY, IR_END);
                Ok(())
            }
        }
    })
}

pub(crate) fn ir_entry(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 10;
    Frame::open(c, 0x60);
    c.g[V0][0] = 1;
    frame.save(c, S0, 0x50);
    frame.save(c, S1, 0x40);
    c.g[S0][0] = c.g[A2][0];
    frame.save_ra(c, 0x30);
    c.g[S1][0] = c.g[A0][0];
    c.g[V1][0] = c.lw(at(c, S0, dyn_light::KIND));
    let spot = c.g[V1][0] == c.g[V0][0];
    c.g[A0][0] = c.g[A1][0];
    if spot {
        return ir_spot(c, frame);
    }
    c.cycles += 3;
    c.g[V0][0] = ((c.g[V1][0] as i64) < 2) as u64;
    if c.g[V0][0] != 0 {
        frame.restore(c, S0, 0x50);
        ir_exit(c, frame);
        return Ok(());
    }
    c.cycles += 3;
    c.g[V0][0] = 2;
    let point = c.g[V1][0] == c.g[V0][0];
    c.g[A1][0] = c.g[SP][0];
    if point {
        return ir_point(c, frame);
    }
    c.cycles += 2;
    frame.restore(c, S0, 0x50);
    ir_exit(c, frame);
    Ok(())
}

/// The epilogue (s0 restored before).
pub(crate) fn ir_exit(c: &mut Cpu, frame: Frame) {
    c.cycles += 4;
    frame.restore(c, S1, 0x40);
    frame.restore_ra(c, 0x30);
    frame.close(c);
}

/// No contribution: `lq s0` and out.
pub(crate) fn ir_abort(c: &mut Cpu, frame: Frame) {
    c.cycles += 1;
    frame.restore(c, S0, 0x50);
    ir_exit(c, frame);
}

/// The cone/range term into f2 (1 when the range is below a threshold or
/// the angle term within it, else `1 - (angle - threshold) * k`), then
/// f3 = the second vector term * 100, f1 = 1, v1 = the shape byte; true
/// when f3 < 1 (c.lt.s).
pub(crate) fn ir_cone(c: &mut Cpu, k_range: i32, k_angle: i32, k_slope: i32) -> bool {
    let light = r32(c, S0);
    let sp = sp(c);
    c.cycles += 6;
    let range = ldf(c, 1, p(light, dyn_light::RANGE));
    let min_range = ldf(c, 0, gp(c, k_range));
    let short = lt(c, range, min_range);
    let angle = ldf(c, 2, p(sp, 0x20));
    let mut excess = None;
    if !short {
        c.cycles += 5;
        let start = ldf(c, 0, gp(c, k_angle));
        if !le(c, angle, start) {
            let e = angle - start;
            setf(c, 0, e);
            excess = Some(e);
        }
    }
    match excess {
        None => {
            c.cycles += 4;
            fconst(c, 2, 0x3f80_0000);
        }
        Some(e) => {
            c.cycles += 6;
            let slope = ldf(c, 1, gp(c, k_slope));
            let one = fconst(c, 2, 0x3f80_0000);
            let d = e * slope;
            setf(c, 0, d);
            setf(c, 2, one - d);
        }
    }
    let t = ldf(c, 3, p(sp, 0x24));
    c.cycles += 9;
    let hundred = fconst(c, 0, 0x42c8_0000);
    let one = fconst(c, 1, 0x3f80_0000);
    let t = t * hundred;
    setf(c, 3, t);
    let small = lt(c, t, one);
    c.g[V1][0] = c.lb(p(light, dyn_light::SHAPE));
    small
}

/// `v1 = exponent byte; v0 = v1 < 5 (unsigned); v0 = 0x490000`: the
/// switch head. Some(target) for a table case.
pub(crate) fn ir_switch(c: &mut Cpu, table: u32) -> Option<u32> {
    c.cycles += 4;
    c.g[V1][0] = c.lb(at(c, S0, dyn_light::EXPONENT));
    c.g[V0][0] = (c.g[V1][0] < 5) as u64;
    let in_table = c.g[V0][0] != 0;
    c.g[V0][0] = 0x0049_0000;
    if !in_table {
        return None;
    }
    c.cycles += 6;
    c.g[V1][0] = shl32(c.g[V1][0], 2);
    c.g[V0][0] = sx(table);
    c.g[V1][0] = add32(c.g[V1][0], c.g[V0][0]);
    c.g[A0][0] = c.lw(r32(c, V1));
    Some(r32(c, A0))
}

/// f2 = colour.z (+0x28), a2 = sp+0x10.
#[inline(always)]
pub(crate) fn ir_colour_z(c: &mut Cpu) {
    ldf(c, 2, at(c, S0, dyn_light::COLOUR + 8));
    c.g[A2][0] = sx(p(sp(c), 0x10));
}

/// f6, f4 = colour.x, colour.y.
#[inline(always)]
pub(crate) fn ir_colour_xy(c: &mut Cpu) {
    ldf(c, 6, at(c, S0, dyn_light::COLOUR));
    ldf(c, 4, at(c, S0, dyn_light::COLOUR + 4));
}

/// Square-and-multiply `f[acc] *= f0^v1` from a loop head (v1 > 0). False
/// when an event at the head asked to unwind.
pub(crate) fn pow_loop(c: &mut Cpu, acc: usize, head: u32) -> bool {
    loop {
        c.cycles += 3;
        c.g[V0][0] = c.g[V1][0] & 1;
        if c.g[V0][0] != 0 {
            setf(c, acc, fr(c, acc) * fr(c, 0));
        }
        c.cycles += 3;
        c.g[V1][0] = sra32(c.g[V1][0], 1);
        let more = c.g[V1][0] != 0;
        setf(c, 0, fr(c, 0) * fr(c, 0));
        if !more {
            return true;
        }
        if back_edge_unwinds(c, head) {
            return false;
        }
    }
}

/// Spot light: direction/attenuation vector, the cone term, the shape
/// power, then the distance falloff on one side of the inner radius.
pub(crate) fn ir_spot(c: &mut Cpu, frame: Frame) -> Flow {
    let sp = sp(c);
    c.cycles += 8;
    c.g[A1][0] = c.g[SP][0];
    c.g[A2][0] = c.g[S0][0];
    c.g[A3][0] = sx(p(sp, 0x20));
    c.g[T0][0] = sx(p(sp, 0x24));
    c.g[T1][0] = sx(p(sp, 0x28));
    callee::SPOT_LIGHT_VECTOR.call(c, 0x0038_a708)?;
    let lit = c.g[V0][0] != 0;
    let dist = ldf(c, 1, p(sp, 0x28));
    if !lit {
        ir_abort(c, frame);
        return Ok(());
    }
    c.cycles += 6;
    let light = r32(c, S0);
    let outer = ldf(c, 0, p(light, dyn_light::OUTER));
    setf(c, 7, dist);
    let inside = le(c, outer, dist);
    setf(c, 8, outer);
    if !inside {
        ir_abort(c, frame);
        return Ok(());
    }
    // Shape power of the cone term into f1 (1 by default).
    let small = ir_cone(c, -0x26e4, -0x26e0, -0x26dc);
    let mut loaded = false;
    if small {
        c.cycles += 3;
        c.g[V0][0] = 2;
        let square = c.g[V1][0] == c.g[V0][0];
        c.g[V0][0] = ((c.g[V1][0] as i64) < 3) as u64;
        if square {
            c.cycles += 2;
            setf(c, 1, fr(c, 3) * fr(c, 3));
        } else {
            c.cycles += 2;
            let high = c.g[V0][0] == 0;
            c.g[V0][0] = 1;
            if high {
                c.cycles += 3;
                c.g[V0][0] = 3;
                if c.g[V1][0] == c.g[V0][0] {
                    let sq = fr(c, 3) * fr(c, 3);
                    setf(c, 0, sq);
                    c.cycles += 2;
                    setf(c, 1, sq * fr(c, 3));
                } else {
                    c.cycles += 2;
                    c.cycles += 2;
                    fconst(c, 1, 0x3f80_0000);
                }
            } else {
                c.cycles += 2;
                if c.g[V1][0] == c.g[V0][0] {
                    c.mov_s(1, 3);
                } else {
                    c.cycles += 2;
                    ldf(c, 0, p(light, dyn_light::INTENSITY));
                    loaded = true;
                }
            }
        }
    }
    if !loaded {
        c.cycles += 1;
        ldf(c, 0, p(light, dyn_light::INTENSITY));
    }
    // f5 = shape * intensity * cone; which side of the inner radius?
    c.cycles += 6;
    let inner = ldf(c, 3, p(light, dyn_light::INNER));
    let scaled = fr(c, 1) * fr(c, 0);
    setf(c, 0, scaled);
    let beyond = le(c, inner, fr(c, 7));
    setf(c, 1, inner);
    setf(c, 5, scaled * fr(c, 2));
    if beyond {
        ir_spot_outer(c, frame)
    } else {
        ir_spot_inner(c, frame)
    }
}

/// Beyond the inner radius: f1 = dist^exponent, f5 *= f1.
pub(crate) fn ir_spot_outer(c: &mut Cpu, frame: Frame) -> Flow {
    match ir_switch(c, IR_TABLE_OUTER) {
        Some(0x0038_a834) => {
            c.cycles += 5;
            ldf(c, 2, at(c, S0, dyn_light::COLOUR + 8));
            fconst(c, 1, 0x3f80_0000);
            c.g[A2][0] = sx(p(sp(c), 0x10));
            c.cycles += 3;
            ir_colour_xy(c);
        }
        Some(t @ (0x0038_a848 | 0x0038_a850)) => {
            if t == 0x0038_a848 {
                c.cycles += 2;
                c.mov_s(1, 7);
            } else {
                c.cycles += 1;
                setf(c, 1, fr(c, 7) * fr(c, 7));
            }
            c.cycles += 5;
            ldf(c, 2, at(c, S0, dyn_light::COLOUR + 8));
            ldf(c, 6, at(c, S0, dyn_light::COLOUR));
            c.g[A2][0] = sx(p(sp(c), 0x10));
            ldf(c, 4, at(c, S0, dyn_light::COLOUR + 4));
        }
        Some(t @ (0x0038_a868 | 0x0038_a884)) => {
            c.cycles += if t == 0x0038_a868 { 7 } else { 8 };
            let d = fr(c, 7);
            let mut v = d * d;
            setf(c, 0, v);
            ldf(c, 2, at(c, S0, dyn_light::COLOUR + 8));
            ldf(c, 6, at(c, S0, dyn_light::COLOUR));
            c.g[A2][0] = sx(p(sp(c), 0x10));
            ldf(c, 4, at(c, S0, dyn_light::COLOUR + 4));
            if t == 0x0038_a884 {
                v = v * d;
                setf(c, 0, v);
            }
            setf(c, 1, v * d);
        }
        Some(t) => {
            c.jump_out(t, IR_ENTRY, IR_END);
            return Ok(());
        }
        None => {
            // General exponent: 0 when dist == 0, else dist^n (1/dist for
            // negative n) by square-and-multiply.
            c.cycles += 5;
            setf(c, 1, FpuF32::ZERO);
            let zero = eq(c, fr(c, 7), FpuF32::ZERO);
            c.mov_s(0, 7);
            if zero {
                c.cycles += 2;
                ir_colour_z(c);
                c.cycles += 3;
                ir_colour_xy(c);
            } else {
                c.cycles += 2;
                let negative = (c.g[V1][0] as i64) < 0;
                ldf(c, 2, at(c, S0, dyn_light::COLOUR + 8));
                if negative {
                    c.cycles += 4;
                    let one = fconst(c, 0, 0x3f80_0000);
                    c.g[V1][0] = sx(0u32.wrapping_sub(r32(c, V1)));
                    setf(c, 0, one.div(fr(c, 7)));
                }
                c.cycles += 6;
                c.g[A2][0] = sx(p(sp(c), 0x10));
                fconst(c, 1, 0x3f80_0000);
                ldf(c, 6, at(c, S0, dyn_light::COLOUR));
                let done = c.g[V1][0] == 0;
                ldf(c, 4, at(c, S0, dyn_light::COLOUR + 4));
                if !done {
                    c.cycles += 1;
                    if !pow_loop(c, 1, IR_POW_OUTER) {
                        return Ok(());
                    }
                }
            }
        }
    }
    ir_outer_done(c, frame)
}

/// `f5 *= f1`, then the clamp and the contribution.
pub(crate) fn ir_outer_done(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 2;
    setf(c, 5, fr(c, 5) * fr(c, 1));
    ir_contribute(c, frame)
}

/// Within the inner radius: f3 = inner^exponent, then f5 *= f3 * (dist -
/// outer) / (inner - outer).
pub(crate) fn ir_spot_inner(c: &mut Cpu, frame: Frame) -> Flow {
    match ir_switch(c, IR_TABLE_INNER) {
        Some(t @ (0x0038_a948 | 0x0038_a95c)) => {
            if t == 0x0038_a948 {
                c.cycles += 5;
                ldf(c, 2, at(c, S0, dyn_light::COLOUR + 8));
                fconst(c, 3, 0x3f80_0000);
                c.g[A2][0] = sx(p(sp(c), 0x10));
            } else {
                c.cycles += 2;
                ir_colour_z(c);
            }
            c.cycles += 3;
            ir_colour_xy(c);
        }
        Some(t @ (0x0038_a970 | 0x0038_a988 | 0x0038_a9a4)) => {
            let r = fr(c, 3);
            c.cycles += match t {
                0x0038_a970 => 6,
                0x0038_a988 => 7,
                _ => 8,
            };
            if t == 0x0038_a970 {
                setf(c, 3, r * r);
            } else {
                setf(c, 0, r * r);
            }
            ldf(c, 2, at(c, S0, dyn_light::COLOUR + 8));
            ldf(c, 6, at(c, S0, dyn_light::COLOUR));
            c.g[A2][0] = sx(p(sp(c), 0x10));
            ldf(c, 4, at(c, S0, dyn_light::COLOUR + 4));
            if t == 0x0038_a9a4 {
                setf(c, 0, fr(c, 0) * r);
            }
            if t != 0x0038_a970 {
                setf(c, 3, fr(c, 0) * r);
            }
        }
        Some(t) => {
            c.jump_out(t, IR_ENTRY, IR_END);
            return Ok(());
        }
        None => {
            c.cycles += 5;
            setf(c, 2, FpuF32::ZERO);
            let zero = eq(c, fr(c, 1), FpuF32::ZERO);
            c.mov_s(0, 1);
            if zero {
                c.cycles += 6;
                c.mov_s(0, 2);
                ldf(c, 6, at(c, S0, dyn_light::COLOUR));
                ir_colour_z(c);
                ldf(c, 4, at(c, S0, dyn_light::COLOUR + 4));
                c.cycles += 1;
                c.mov_s(3, 0);
                return ir_falloff(c, frame);
            }
            c.cycles += 2;
            let negative = (c.g[V1][0] as i64) < 0;
            ldf(c, 2, at(c, S0, dyn_light::COLOUR + 8));
            if negative {
                c.cycles += 4;
                let one = fconst(c, 0, 0x3f80_0000);
                c.g[V1][0] = sx(0u32.wrapping_sub(r32(c, V1)));
                setf(c, 0, one.div(fr(c, 1)));
            }
            c.cycles += 6;
            c.g[A2][0] = sx(p(sp(c), 0x10));
            fconst(c, 3, 0x3f80_0000);
            ldf(c, 6, at(c, S0, dyn_light::COLOUR));
            let done = c.g[V1][0] == 0;
            ldf(c, 4, at(c, S0, dyn_light::COLOUR + 4));
            if !done && !pow_loop(c, 3, IR_POW_INNER) {
                return Ok(());
            }
            return ir_inner_done(c, frame);
        }
    }
    ir_falloff(c, frame)
}

/// After the inner power loop: `f0 = f3; f3 = f0`, then the falloff.
pub(crate) fn ir_inner_done(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 1;
    c.mov_s(0, 3);
    c.cycles += 1;
    c.mov_s(3, 0);
    ir_falloff(c, frame)
}

/// `f5 *= f3 * (dist - outer) / (inner - outer)`.
pub(crate) fn ir_falloff(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 5;
    let span = fr(c, 1) - fr(c, 8);
    setf(c, 1, span);
    let d = fr(c, 7) - fr(c, 8);
    setf(c, 0, d);
    let f5 = fr(c, 5) * fr(c, 3);
    let ratio = d.div(span);
    setf(c, 0, ratio);
    setf(c, 5, f5 * ratio);
    ir_contribute(c, frame)
}

/// Clamp f5 to [0, 5] and add the colour scaled by it as a directional
/// light (direction at sp+0).
pub(crate) fn ir_contribute(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 7;
    setf(c, 0, FpuF32::ZERO);
    let five = fconst(c, 1, 0x40a0_0000);
    let k = fr(c, 5);
    if le(c, FpuF32::ZERO, k) {
        setf(c, 0, k.min(five));
    }
    c.cycles += 12;
    let k = fr(c, 0);
    setf(c, 5, k);
    c.g[A0][0] = c.g[S1][0];
    let sp = sp(c);
    setf(c, 2, fr(c, 2) * k);
    c.g[A1][0] = c.g[SP][0];
    setf(c, 1, fr(c, 6) * k);
    setf(c, 0, fr(c, 4) * k);
    c.swc1(2, p(sp, 0x18));
    c.swc1(1, p(sp, 0x10));
    c.swc1(0, p(sp, 0x14));
    callee::ADD_DIRECTIONAL.call(c, 0x0038_aa98)?;
    frame.restore(c, S0, 0x50);
    ir_exit(c, frame);
    Ok(())
}

/// Point light: vector, the cone/range term, the shape power, clamp to
/// [0, 5], contribution.
pub(crate) fn ir_point(c: &mut Cpu, frame: Frame) -> Flow {
    let sp = sp(c);
    c.cycles += 6;
    c.g[A2][0] = c.g[S0][0];
    c.g[A3][0] = sx(p(sp, 0x20));
    c.g[T0][0] = sx(p(sp, 0x24));
    callee::POINT_LIGHT_VECTOR.call(c, 0x0038_aab0)?;
    if c.g[V0][0] == 0 {
        frame.restore(c, S0, 0x50);
        ir_exit(c, frame);
        return Ok(());
    }
    let light = r32(c, S0);
    let small = ir_cone(c, -0x26d8, -0x26d4, -0x26d0);
    // Shape power into f3 (1 by default); f0 = intensity.
    let mut unit = !small;
    let mut loaded = false;
    if small {
        c.cycles += 3;
        c.g[V0][0] = 2;
        let square = c.g[V1][0] == c.g[V0][0];
        c.g[V0][0] = ((c.g[V1][0] as i64) < 3) as u64;
        if square {
            c.cycles += 2;
            setf(c, 3, fr(c, 3) * fr(c, 3));
        } else {
            c.cycles += 2;
            let high = c.g[V0][0] == 0;
            c.g[V0][0] = 1;
            if high {
                c.cycles += 3;
                c.g[V0][0] = 3;
                if c.g[V1][0] == c.g[V0][0] {
                    let sq = fr(c, 3) * fr(c, 3);
                    setf(c, 0, sq);
                    c.cycles += 2;
                    setf(c, 3, sq * fr(c, 3));
                } else {
                    c.cycles += 2;
                    unit = true;
                }
            } else {
                c.cycles += 2;
                if c.g[V1][0] == c.g[V0][0] {
                    ldf(c, 0, p(light, dyn_light::INTENSITY));
                    loaded = true;
                } else {
                    c.cycles += 2;
                    unit = true;
                }
            }
        }
    }
    if unit {
        c.cycles += 2;
        fconst(c, 3, 0x3f80_0000);
    }
    if !loaded {
        c.cycles += 1;
        ldf(c, 0, p(light, dyn_light::INTENSITY));
    }
    c.cycles += 9;
    setf(c, 1, FpuF32::ZERO);
    let scaled = fr(c, 3) * fr(c, 0);
    setf(c, 0, scaled);
    let five = fconst(c, 3, 0x40a0_0000);
    let k = scaled * fr(c, 2);
    setf(c, 5, k);
    let positive = le(c, FpuF32::ZERO, k);
    setf(c, 4, FpuF32::ZERO);
    if positive {
        c.cycles += 1;
        setf(c, 4, k.min(five));
    }
    c.cycles += 14;
    let k = fr(c, 4);
    let cz = ldf(c, 2, p(light, dyn_light::COLOUR + 8));
    setf(c, 5, k);
    let cx = ldf(c, 1, p(light, dyn_light::COLOUR));
    c.g[A0][0] = c.g[S1][0];
    let cy = ldf(c, 0, p(light, dyn_light::COLOUR + 4));
    setf(c, 2, cz * k);
    setf(c, 1, cx * k);
    c.g[A1][0] = c.g[SP][0];
    setf(c, 0, cy * k);
    c.g[A2][0] = sx(p(sp, 0x10));
    c.swc1(2, p(sp, 0x18));
    c.swc1(1, p(sp, 0x10));
    c.swc1(0, p(sp, 0x14));
    callee::ADD_DIRECTIONAL.call(c, 0x0038_abe4)?;
    ir_abort(c, frame);
    Ok(())
}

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

/// `addu reg, delta`: a vtable's adjusted `this`.
#[inline(always)]
pub(crate) fn this_with_delta(obj: u64, delta: u64) -> u64 {
    abi::addu(obj, delta)
}

// ---------------------------------------------------------------------------
// Graphics manager.

/// `DynamicEmitter_Load(emitter, data)` 0x371318: let the data object's
/// loader fill a local parameter block, then copy the position, range and
/// count fields into the emitter.
pub fn dynamic_emitter_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 26;
        let frame = Frame::open(c, 0x40);
        let data64 = abi::arg64(c, 1);
        let data = data64 as u32;
        c.g[A3][0] = data64;
        frame.save(c, S0, 0x30);
        c.g[A1][0] = sp(c) as u64;
        c.g[A2][0] = 0x14;
        frame.save_ra(c, 0x20);
        let this = abi::arg(c, 0);
        c.g[S0][0] = sx(this);
        let src = lw_at(c, data, 0) as u32;
        c.g[V1][0] = src as u64;
        c.g[A0][0] = Addr(p(src, 0x10)).lh(c);
        c.g[V0][0] = lw_at(c, src, 0x14);
        let func = r32(c, V0);
        c.g[A0][0] = sx(data.wrapping_add(r32(c, A0)));
        call_ptr(c, func, 0x0037_1348)?;
        let base = sp(c);
        c.lwc1(0, base);
        c.lwc1(1, p(base, 4));
        c.g[V1][0] = lw_at(c, base, 0xc);
        c.g[A0][0] = lw_at(c, base, 8);
        c.g[V0][0] = lw_at(c, base, 0x10);
        c.swc1(0, this);
        Addr(p(this, 0x17c)).sw(c, c.g[V0][0]);
        c.swc1(1, p(this, 0x28));
        Addr(p(this, 0x170)).sw(c, c.g[V1][0]);
        Addr(p(this, 0x174)).sw(c, c.g[A0][0]);
        frame.restore(c, S0, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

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

pub(crate) const UPDATE_VIEW_MATRICES: Callee = Callee {
    addr: 0x0037_d968,
    f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
};

// ------------------------------------------------------------ __fixunssfdi

// ------------------------------------------ PS2GraphicsMan_SetTexFunction

pub(crate) mod patch_cache {}

// ---------------------------------------------------------------------------
// DynamicEmitter_Render (0x371380)

/// The particle context (`gp+0x2a90` holds the pointer): texture-id table,
/// render-state stack top (0x14-byte entries) and the renderer's vtable.
pub(crate) const PT_CTX: u32 = 0x2a90;

pub(crate) const PT_RS_TOP: u32 = 0xe84;

pub(crate) const PT_VTABLE: u32 = 0x10d8;

pub(crate) const RS_SIZE: u32 = 0x14;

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

#[cfg(test)]
pub(crate) mod model_fixup {}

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

/// `void PS2GraphicsMan_EmitModelHeader(...)` (0x37e120): emits the model
/// packet header (matrix words, model words), then the optional matrix and
/// lighting blocks.
pub fn ps2_graphics_man_emit_model_header(c: &mut Cpu) {
    guest(c, |c| {
        'b_37e1ec: {
            c.cycles += 48;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
            c.por(2, 0, 0);
            c.g[V0][0] = 0x10000000;
            c.g[V0][0] = c.g[V0][0] | 0x6;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[A0][0] = 0x20000000;
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[A3][0] = 0x6c050000;
            c.g[A3][0] = c.g[A3][0] | 0x8000;
            c.g[A3][0] = c.g[A3][0] << 16;
            c.g[A3][0] = c.g[A3][0] | 0x100;
            c.g[A3][0] = c.g[A3][0] << 16;
            c.g[A3][0] = c.g[A3][0] | 0x101;
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S1][0] = c.g[T2][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[S0][0] = c.g[A1][0];
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[S3][0] = c.g[A2][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.g[S4][0] = c.g[T3][0];
            c.g[S2][0] = c.g[T1][0];
            c.g[V1][0] = c.lw(c.g[S4][0] as u32);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
            c.sq(2, c.g[V1][0] as u32);
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.sd((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A0][0]);
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.sd((c.g[V1][0] as u32).wrapping_add(0x18), c.g[A3][0]);
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x20));
            c.lqc2(1, c.g[S0][0] as u32);
            c.lqc2(2, (c.g[S0][0] as u32).wrapping_add(0x10));
            c.lqc2(3, (c.g[S0][0] as u32).wrapping_add(0x20));
            c.lqc2(4, (c.g[S0][0] as u32).wrapping_add(0x30));
            c.sqc2(1, c.g[V0][0] as u32);
            c.sqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
            c.sqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
            c.sqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[A1][0] = c.g[S1][0] << 32;
            c.sd((c.g[A0][0] as u32).wrapping_add(0x60), 0u64);
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.sd((c.g[V1][0] as u32).wrapping_add(0x68), c.g[A1][0]);
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x70));
            let t = c.g[T0][0] == 0u64;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V0][0]);
            if t {
                break 'b_37e1ec;
            }
            c.cycles += 3;
            c.g[A0][0] = c.g[T0][0];
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            callee::PS2_GRAPHICS_MAN_EMIT_MODEL_MATRIX2.call(c, 0x0037_e1ec)?;
            break 'b_37e1ec;
        }
        'b_37e210: {
            c.cycles += 3;
            c.g[V0][0] = c.g[S1][0] & 0x1;
            let t = c.g[V0][0] == 0u64;
            c.g[A0][0] = c.g[S2][0];
            if t {
                break 'b_37e210;
            }
            c.cycles += 6;
            c.lq(2, (c.g[S0][0] as u32).wrapping_add(0x30));
            c.g[A2][0] = c.g[S3][0];
            c.g[A1][0] = c.g[SP][0];
            c.sq(2, c.g[SP][0] as u32);
            c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            callee::PS2_GRAPHICS_MAN_EMIT_MODEL_LIGHTING.call(c, 0x0037_e210)?;
            break 'b_37e210;
        }
        c.cycles += 10;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.sw(c.g[S4][0] as u32, c.g[V0][0]);
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = t;
        Ok(())
    })
}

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

/// `PS2GraphicsMan_v95` / DrawModel (0x0037e238), `(f12 alpha, gm, inst, texTable, world,
/// nodeMatrices, matrix2, flags)`: the generated body (every register, cycle and call
/// kept) as a native `match pc`; every resume entry is an arm.
pub fn ps2_graphics_man_v95(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0037e238 => {
                    c.cycles += 23;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x290));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1400));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x260));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x250));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x220));
                    c.g[S2][0] = c.g[A1][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x210));
                    c.g[S5][0] = c.g[A2][0];
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x200));
                    c.g[S6][0] = c.g[T0][0];
                    c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x288));
                    c.g[S7][0] = c.g[A3][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x270));
                    c.mov_s(21, 12);
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x240));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x230));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x1e0), c.g[RA][0]);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x280));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x148), c.g[T1][0]);
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), c.g[T2][0]);
                    if t {
                        pc = 0x00380348;
                        continue;
                    }
                    pc = 0x0037e294;
                    continue;
                }
                0x0037e294 => {
                    c.cycles += 5;
                    c.mtc1(0, 0);
                    c.c_eq_s(21, 0);
                    let t = c.fcc();
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x270));
                    if t {
                        pc = 0x0038034c;
                        continue;
                    }
                    pc = 0x0037e2a8;
                    continue;
                }
                0x0037e2a8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6b90));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    if t {
                        pc = 0x0037e2c0;
                        continue;
                    }
                    pc = 0x0037e2b4;
                    continue;
                }
                0x0037e2b4 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0037e2bc);
                    Callee {
                        addr: 0x0037d968,
                        f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                    }
                    .call(c, 0x0037e2bc)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    pc = 0x0037e2c0;
                    continue;
                }
                0x0037e2c0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V1][0] & 0x400;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                        pc = 0x0037e3b8;
                        continue;
                    }
                    pc = 0x0037e2cc;
                    continue;
                }
                0x0037e2cc => {
                    c.cycles += 29;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10d8));
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(5, (c.g[S2][0] as u32).wrapping_add(0x60));
                    c.g[A1][0] = c.g[SP][0];
                    c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x64));
                    c.g[A2][0] = c.g[S0][0];
                    c.lwc1(1, (c.g[S2][0] as u32).wrapping_add(0x68));
                    c.g[A3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x58a0));
                    c.lwc1(2, (c.g[S2][0] as u32).wrapping_add(0x6c));
                    c.lwc1(3, (c.g[S2][0] as u32).wrapping_add(0x70));
                    c.lwc1(4, (c.g[S2][0] as u32).wrapping_add(0x74));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 20);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x2e8));
                    c.swc1(5, c.g[SP][0] as u32);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2ec));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0037e330);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0037e330)?;
                    c.g[V1][0] = c.g[V0][0];
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x00380348;
                        continue;
                    }
                    pc = 0x0037e340;
                    continue;
                }
                0x0037e340 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    if t {
                        pc = 0x0037e3a8;
                        continue;
                    }
                    pc = 0x0037e348;
                    continue;
                }
                0x0037e348 => {
                    c.cycles += 24;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10d8));
                    c.g[A2][0] = c.g[S0][0];
                    c.lwc1(5, (c.g[S2][0] as u32).wrapping_add(0x60));
                    c.g[A1][0] = c.g[SP][0];
                    c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x64));
                    c.g[A3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x5800));
                    c.lwc1(1, (c.g[S2][0] as u32).wrapping_add(0x68));
                    c.lwc1(2, (c.g[S2][0] as u32).wrapping_add(0x6c));
                    c.lwc1(3, (c.g[S2][0] as u32).wrapping_add(0x70));
                    c.lwc1(4, (c.g[S2][0] as u32).wrapping_add(0x74));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x2e8));
                    c.swc1(5, c.g[SP][0] as u32);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2ec));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0037e3a0);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0037e3a0)?;
                    c.g[V1][0] = c.g[V0][0];
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    pc = 0x0037e3a8;
                    continue;
                }
                0x0037e3a8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.g[A0][0] | 0x20;
                    if c.g[V1][0] != 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), c.g[A0][0]);
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    pc = 0x0037e3b8;
                    continue;
                }
                0x0037e3b8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x4000;
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x154), 0u64);
                    if t {
                        pc = 0x0037e3dc;
                        continue;
                    }
                    pc = 0x0037e3c4;
                    continue;
                }
                0x0037e3c4 => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = c.g[A1][0] | 0x1;
                    c.g[RA][0] = sx(0x0037e3d8);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), c.g[A1][0]);
                    call_ptr(c, 0x002f5148, 0x0037e3d8)?;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x154), c.g[V0][0]);
                    pc = 0x0037e3dc;
                    continue;
                }
                0x0037e3dc => {
                    c.cycles += 11;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a94));
                    c.g[A3][0] = c.g[A3][0] & 0x1;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x158), c.g[A2][0]);
                    c.g[T1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x40));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1b8), c.g[A3][0]);
                    c.g[S3][0] = sx((c.g[A2][0] as u32).wrapping_add(0x80));
                    c.g[T0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x80));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x15c), c.g[T1][0]);
                    let t = c.g[A3][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x160), c.g[T0][0]);
                    if t {
                        pc = 0x0037e414;
                        continue;
                    }
                    pc = 0x0037e408;
                    continue;
                }
                0x0037e408 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x24));
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x164), c.g[V0][0]);
                    if t {
                        pc = 0x0037e41c;
                        continue;
                    }
                    pc = 0x0037e414;
                    continue;
                }
                0x0037e414 => {
                    c.cycles += 2;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x98));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x164), c.g[V1][0]);
                    pc = 0x0037e41c;
                    continue;
                }
                0x0037e41c => {
                    c.cycles += 49;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[S4][0] = c.g[S3][0];
                    c.g[A2][0] = sx((c.g[S4][0] as u32).wrapping_add(0x600));
                    c.g[V1][0] = 0xfffffffffffffc3f;
                    c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                    c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x4));
                    c.g[A3][0] = sx((c.g[A2][0] as u32).wrapping_add(0x40));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x170), c.g[A2][0]);
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x168), c.g[S5][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x174), c.g[A3][0]);
                    c.g[V0][0] = c.g[V0][0] | 0xc0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x16c), c.g[S6][0]);
                    c.g[A1][0] = 0xffffffffc0000000;
                    c.sw(c.g[A0][0] as u32, c.g[V0][0]);
                    c.g[S3][0] = sx((c.g[A2][0] as u32).wrapping_add(0x80));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 20);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x84));
                    c.lwc1(2, (c.g[T0][0] as u32).wrapping_add(0x18));
                    c.lwc1(3, (c.g[T0][0] as u32).wrapping_add(0x1c));
                    c.lwc1(1, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.mul_s(2, 2, 0);
                    c.mul_s(3, 3, 0);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.mul_s(1, 1, 0);
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x15c));
                    c.swc1(2, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.lq(2, c.g[SP][0] as u32);
                    c.sq(2, c.g[T1][0] as u32);
                    c.lqc2(1, c.g[S7][0] as u32);
                    c.lqc2(2, (c.g[S7][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[S7][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[S7][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A3][0] as u32);
                    c.sqc2(2, (c.g[A3][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A3][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A3][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x92));
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x174));
                    if t {
                        pc = 0x0037e4f4;
                        continue;
                    }
                    pc = 0x0037e4e0;
                    continue;
                }
                0x0037e4e0 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10d8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x2f0));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x2f4));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0037e4f4);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0037e4f4)?;
                    pc = 0x0037e4f4;
                    continue;
                }
                0x0037e4f4 => {
                    c.cycles += 16;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x178), c.g[S3][0]);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x178));
                    c.g[S3][0] = sx((c.g[V0][0] as u32).wrapping_add(0xc0));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x174));
                    c.lqc2(1, c.g[A0][0] as u32);
                    c.lqc2(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[V1][0] as u32);
                    c.sqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x16c));

                    if c.g[A1][0] != 0u64 {
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10d8));
                        pc = 0x0037e828;
                        continue;
                    }
                    pc = 0x0037e534;
                    continue;
                }
                0x0037e534 => {
                    c.cycles += 40;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x178));
                    c.g[A3][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x15c));
                    c.lqc2(1, c.g[T0][0] as u32);
                    c.lqc2(4, c.g[T1][0] as u32);
                    c.lqc2(5, (c.g[T1][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[T1][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[T1][0] as u32).wrapping_add(0x30));
                    c.vu0().mul(0b1111, 8, 4, Src::Bc(1, X));
                    c.vu0().mul(0b1111, 9, 5, Src::Bc(1, Y));
                    c.vu0().mul(0b1111, 10, 6, Src::Bc(1, Z));
                    c.vu0().mul(0b1111, 11, 7, Src::Bc(1, W));
                    c.sqc2(8, c.g[V0][0] as u32);
                    c.sqc2(9, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sqc2(10, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.sqc2(11, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[V0][0] as u32);
                    c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[V1][0] as u32);
                    c.sqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    c.lqc2(1, c.g[V1][0] as u32);
                    c.lqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[V0][0] as u32);
                    c.sqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 2i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x500000;
                    if t {
                        pc = 0x0037e5e4;
                        continue;
                    }
                    pc = 0x0037e5d4;
                    continue;
                }
                0x0037e5d4 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xe60));
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b8));
                    if t {
                        pc = 0x0037e7f8;
                        continue;
                    }
                    pc = 0x0037e5e4;
                    continue;
                }
                0x0037e5e4 => {
                    c.cycles += 10;
                    c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x84));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x16c), c.g[S4][0]);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.swc1(0, c.g[SP][0] as u32);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S0][0] = 0u64;
                    if t {
                        pc = 0x0037e824;
                        continue;
                    }
                    pc = 0x0037e60c;
                    continue;
                }
                0x0037e60c => {
                    c.cycles += 5;
                    c.g[T3][0] = 0xffffffffffffffff;
                    c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.g[A2][0] = c.g[S4][0];
                    pc = 0x0037e620;
                    continue;
                }
                0x0037e620 => {
                    c.cycles += 3;
                    c.g[A1][0] = c.lw(c.g[A3][0] as u32);
                    let t = c.g[A1][0] == c.g[T3][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << 6);
                    if t {
                        pc = 0x0037e760;
                        continue;
                    }
                    pc = 0x0037e62c;
                    continue;
                }
                0x0037e62c => {
                    c.cycles += 77;
                    c.g[A0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xc));
                    c.lwc1(7, c.g[SP][0] as u32);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    c.lq(2, c.g[A0][0] as u32);
                    c.lwc1(6, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.lq(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.lq(3, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.sq(3, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.sq(3, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.lq(2, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0xf4));
                    c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0xf8));
                    c.mul_s(1, 1, 7);
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xfc));
                    c.mul_s(2, 2, 6);
                    c.mul_s(3, 3, 5);
                    c.mul_s(0, 0, 4);
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xe4));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xe8));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xec));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.lqc2(4, c.g[A1][0] as u32);
                    c.lqc2(5, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[T2][0] as u32);
                    c.lqc2(9, (c.g[T2][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[T2][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[T2][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[T0][0] as u32);
                    c.sqc2(13, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[T0][0] as u32);
                    c.lqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[T1][0] as u32);
                    c.sqc2(2, (c.g[T1][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[T1][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[T1][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[T1][0] as u32);
                    c.lqc2(2, (c.g[T1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[T1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[T1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A2][0] as u32);
                    c.sqc2(2, (c.g[A2][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A2][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A2][0] as u32).wrapping_add(0x30));
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    if t {
                        pc = 0x0037e7d8;
                        continue;
                    }
                    pc = 0x0037e760;
                    continue;
                }
                0x0037e760 => {
                    c.cycles += 30;
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xc));
                    c.lqc2(1, c.g[V0][0] as u32);
                    c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A2][0] as u32);
                    c.sqc2(2, (c.g[A2][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A2][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A2][0] as u32).wrapping_add(0x30));
                    c.lq(3, (c.g[A2][0] as u32).wrapping_add(0x30));
                    c.lwc1(0, c.g[SP][0] as u32);
                    c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x24));
                    c.mul_s(1, 1, 0);
                    c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x28));
                    c.mul_s(3, 3, 2);
                    c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x2c));
                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.mul_s(4, 4, 5);
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.mul_s(0, 0, 2);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sq(2, (c.g[A2][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    pc = 0x0037e7d8;
                    continue;
                }
                0x0037e7d8 => {
                    c.cycles += 6;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x10));
                    if t {
                        if back_edge_unwinds(c, 0x0037e620) {
                            return Ok(());
                        }
                        pc = 0x0037e620;
                        continue;
                    }
                    pc = 0x0037e7f0;
                    continue;
                }
                0x0037e7f0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10d8));
                    if t {
                        pc = 0x0037e828;
                        continue;
                    }
                    pc = 0x0037e7f8;
                    continue;
                }
                0x0037e7f8 => {
                    c.cycles += 2;
                    let t = c.g[A1][0] == 0u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x170));
                    if t {
                        pc = 0x0037e824;
                        continue;
                    }
                    pc = 0x0037e800;
                    continue;
                }
                0x0037e800 => {
                    c.cycles += 9;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x174));
                    c.lqc2(1, c.g[A3][0] as u32);
                    c.lqc2(2, (c.g[A3][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A3][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A3][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A2][0] as u32);
                    c.sqc2(2, (c.g[A2][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A2][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A2][0] as u32).wrapping_add(0x30));
                    pc = 0x0037e824;
                    continue;
                }
                0x0037e824 => {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10d8));
                    pc = 0x0037e828;
                    continue;
                }
                0x0037e828 => {
                    c.cycles += 23;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x17c), c.g[S3][0]);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x118));
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x11c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0037e840);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0037e840)?;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x17c));
                    c.lqc2(1, c.g[V0][0] as u32);
                    c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[T0][0] as u32);
                    c.sqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.g[T1][0] = sx((c.g[T0][0] as u32).wrapping_add(0x80));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x180), c.g[S3][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x184), c.g[T1][0]);
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.g[V0][0] & 0x2;
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), 0u64);
                    if t {
                        pc = 0x0037eca0;
                        continue;
                    }
                    pc = 0x0037e884;
                    continue;
                }
                0x0037e884 => {
                    c.cycles += 263;
                    c.lwc1(5, (c.g[S2][0] as u32).wrapping_add(0x74));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lwc1(4, (c.g[S2][0] as u32).wrapping_add(0x60));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lwc1(3, (c.g[S2][0] as u32).wrapping_add(0x64));
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.lwc1(2, (c.g[S2][0] as u32).wrapping_add(0x68));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x6c));
                    c.lwc1(1, (c.g[S2][0] as u32).wrapping_add(0x70));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 7);
                    c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x44));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x48));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x58));
                    c.sw(c.g[SP][0] as u32, 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
                    c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0x4c));
                    c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0x5c));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[AT][0] = 0x3f000000;
                    c.mtc1(1, 0);
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.mfc1(7, 0);
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.qmtc2(7, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(8, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, c.g[T0][0] as u32);
                    c.lqc2(5, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.sqc2(12, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, c.g[SP][0] as u32);
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x40), 0u64);
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4c), 0u64);
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x24));
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x28));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x44));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x48));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.vu0().rsqrt(0, 3, 4, 0);
                    c.vu0().waitq();
                    c.vu0().mul(0b1111, 5, 3, Src::Q);
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x28));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x58));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x54), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x5c), 0u64);
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.vu0().rsqrt(0, 3, 4, 0);
                    c.vu0().waitq();
                    c.vu0().mul(0b1111, 5, 3, Src::Q);
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x34));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x38));
                    c.neg_s(6, 3);
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x48));
                    c.mul_s(4, 3, 0);
                    c.neg_s(5, 0);
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.mul_s(3, 3, 1);
                    c.mul_s(0, 2, 0);
                    c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.mul_s(1, 2, 1);
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x64));
                    c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x74));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x58));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x68));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x78));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x80), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x54), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x84), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x88), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x5c), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x6c), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x7c), 0u64);
                    c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0x8c));
                    c.lqc2(4, c.g[A2][0] as u32);
                    c.lqc2(5, (c.g[A2][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[A2][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[A2][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[T0][0] as u32);
                    c.lqc2(9, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[V1][0] as u32);
                    c.sqc2(13, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[V1][0] as u32);
                    c.lqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A1][0] as u32);
                    c.sqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[A1][0] as u32);
                    c.lqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[T0][0] as u32);
                    c.sqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x178));
                    c.lqc2(4, c.g[T0][0] as u32);
                    c.lqc2(5, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[A1][0] as u32);
                    c.lqc2(9, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[A0][0] as u32);
                    c.sqc2(13, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[A0][0] as u32);
                    c.lqc2(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x180));
                    c.lqc2(1, c.g[SP][0] as u32);
                    c.lqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A2][0] as u32);
                    c.sqc2(2, (c.g[A2][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A2][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A2][0] as u32).wrapping_add(0x30));
                    c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = 0x500000;
                    c.sw(c.g[SP][0] as u32, 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4760));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
                    c.lq(2, c.g[SP][0] as u32);
                    c.sq(2, (c.g[T0][0] as u32).wrapping_add(0x70));
                    c.lqc2(4, c.g[V1][0] as u32);
                    c.lqc2(5, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[A2][0] as u32);
                    c.lqc2(9, (c.g[A2][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[A2][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[A2][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[A0][0] as u32);
                    c.sqc2(13, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[A0][0] as u32);
                    c.lqc2(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[SP][0] as u32);
                    c.lqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[T1][0] as u32);
                    c.sqc2(2, (c.g[T1][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[T1][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[T1][0] as u32).wrapping_add(0x30));
                    c.g[A3][0] = 0x100;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[A3][0]);
                    pc = 0x0037eca0;
                    continue;
                }
                0x0037eca0 => {
                    c.cycles += 5;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.g[V0][0] & 0x8;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = 0xfffffffffffffc1f;
                    if t {
                        pc = 0x0037ed1c;
                        continue;
                    }
                    pc = 0x0037ecb4;
                    continue;
                }
                0x0037ecb4 => {
                    c.cycles += 26;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A1][0] = 0xffffffffffbf0000;
                    c.g[A3][0] = 0x400000;
                    c.ldl(9, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.ldr(9, c.g[V0][0] as u32);
                    c.ldl(3, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.ldr(3, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sdl(9, (c.g[V0][0] as u32).wrapping_add(0x1b));
                    c.sdr(9, (c.g[V0][0] as u32).wrapping_add(0x14));
                    c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x23));
                    c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x1c));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x24), c.g[A0][0]);
                    c.g[A1][0] = c.g[A1][0] | 0xffff;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xe84), c.g[V1][0]);
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1c));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] | 0xe0;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    pc = 0x0037ed1c;
                    continue;
                }
                0x0037ed1c => {
                    c.cycles += 5;
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[S0][0] = 0u64;
                    c.g[V0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S2][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0038032c;
                        continue;
                    }
                    pc = 0x0037ed30;
                    continue;
                }
                0x0037ed30 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 20);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x190), c.g[V0][0]);
                    pc = 0x0037ed40;
                    continue;
                }
                0x0037ed40 => {
                    c.cycles += 7;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1bc), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x18c), c.g[V1][0]);
                    let t = c.g[V1][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1c0), c.g[A1][0]);
                    if t {
                        pc = 0x00380310;
                        continue;
                    }
                    pc = 0x0037ed5c;
                    continue;
                }
                0x0037ed5c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x16c));
                    if t {
                        pc = 0x00380310;
                        continue;
                    }
                    pc = 0x0037ed68;
                    continue;
                }
                0x0037ed68 => {
                    c.cycles += 2;
                    let t = c.g[A2][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S0][0] as u32) << 6);
                    if t {
                        pc = 0x0037f07c;
                        continue;
                    }
                    pc = 0x0037ed70;
                    continue;
                }
                0x0037ed70 => {
                    c.cycles += 53;
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x174));
                    c.lqc2(4, c.g[A3][0] as u32);
                    c.lqc2(5, (c.g[A3][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[A3][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[A3][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[V0][0] as u32);
                    c.lqc2(9, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[V1][0] as u32);
                    c.sqc2(13, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[V1][0] as u32);
                    c.lqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x178));
                    c.lqc2(1, c.g[SP][0] as u32);
                    c.lqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[T0][0] as u32);
                    c.sqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[V0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.g[V0][0] & 0x2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x17c));
                    if t {
                        pc = 0x0037efcc;
                        continue;
                    }
                    pc = 0x0037ee44;
                    continue;
                }
                0x0037ee44 => {
                    c.cycles += 98;
                    c.lqc2(4, c.g[V0][0] as u32);
                    c.lqc2(5, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[T0][0] as u32);
                    c.lqc2(9, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[V1][0] as u32);
                    c.sqc2(13, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[V1][0] as u32);
                    c.lqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x180));
                    c.lqc2(1, c.g[SP][0] as u32);
                    c.lqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A0][0] as u32);
                    c.sqc2(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.sw(c.g[SP][0] as u32, 0u64);
                    c.g[A1][0] = 0x500000;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4), 0u64);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4760));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.lq(2, c.g[SP][0] as u32);
                    c.sq(2, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.lqc2(4, c.g[A1][0] as u32);
                    c.lqc2(5, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[A0][0] as u32);
                    c.lqc2(9, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[V1][0] as u32);
                    c.sqc2(13, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[V1][0] as u32);
                    c.lqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x184));
                    c.lqc2(1, c.g[SP][0] as u32);
                    c.lqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A2][0] as u32);
                    c.sqc2(2, (c.g[A2][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A2][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A2][0] as u32).wrapping_add(0x30));
                    pc = 0x0037efcc;
                    continue;
                }
                0x0037efcc => {
                    c.cycles += 3;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b8));
                    let t = c.g[A3][0] == 0u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x170));
                    if t {
                        pc = 0x0037effc;
                        continue;
                    }
                    pc = 0x0037efd8;
                    continue;
                }
                0x0037efd8 => {
                    c.cycles += 9;
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x178));
                    c.lqc2(1, c.g[T1][0] as u32);
                    c.lqc2(2, (c.g[T1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[T1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[T1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[T0][0] as u32);
                    c.sqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                    pc = 0x0037effc;
                    continue;
                }
                0x0037effc => {
                    c.cycles += 32;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x178));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x15c));
                    c.lqc2(1, c.g[V0][0] as u32);
                    c.lqc2(4, c.g[A0][0] as u32);
                    c.lqc2(5, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.vu0().mul(0b1111, 8, 4, Src::Bc(1, X));
                    c.vu0().mul(0b1111, 9, 5, Src::Bc(1, Y));
                    c.vu0().mul(0b1111, 10, 6, Src::Bc(1, Z));
                    c.vu0().mul(0b1111, 11, 7, Src::Bc(1, W));
                    c.sqc2(8, c.g[V1][0] as u32);
                    c.sqc2(9, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sqc2(10, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.sqc2(11, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[V1][0] as u32);
                    c.lqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    c.lqc2(1, c.g[SP][0] as u32);
                    c.lqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A1][0] as u32);
                    c.sqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                    pc = 0x0037f07c;
                    continue;
                }
                0x0037f07c => {
                    c.cycles += 5;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 2i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    if t {
                        pc = 0x0037f1b8;
                        continue;
                    }
                    pc = 0x0037f090;
                    continue;
                }
                0x0037f090 => {
                    c.cycles += 5;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[V0][0] = 0x1020;
                    c.g[V1][0] = c.g[A3][0] & 0x1020;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    if t {
                        pc = 0x0037f1b8;
                        continue;
                    }
                    pc = 0x0037f0a4;
                    continue;
                }
                0x0037f0a4 => {
                    c.cycles += 69;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x58a0));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x178));
                    c.lqc2(4, c.g[V0][0] as u32);
                    c.lqc2(5, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[T1][0] as u32);
                    c.lqc2(9, (c.g[T1][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[T1][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[T1][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[T0][0] as u32);
                    c.sqc2(13, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[T0][0] as u32);
                    c.lqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    c.g[T0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10d8));
                    c.g[T1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.lwc1(0, c.g[V0][0] as u32);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x2e8));
                    c.g[A3][0] = c.g[SP][0];
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1bc), c.g[T0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1c0), c.g[T1][0]);
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x4));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x44));
                    c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4c));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x48));
                    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0xc));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x14));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x5c));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x58));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2ec));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0037f1ac);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0037f1ac)?;
                    c.g[V1][0] = 0x1;
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    if t {
                        pc = 0x00380310;
                        continue;
                    }
                    pc = 0x0037f1b8;
                    continue;
                }
                0x0037f1b8 => {
                    c.cycles += 7;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1bc), c.g[S0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1c0), c.g[S2][0]);
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x150), 0u64);
                    if t {
                        pc = 0x00380310;
                        continue;
                    }
                    pc = 0x0037f1d4;
                    continue;
                }
                0x0037f1d4 => {
                    c.cycles += 27;
                    c.g[A0][0] = 0x1fff0000;
                    c.g[A1][0] = 0xffffffffe0000000;
                    c.g[A0][0] = c.g[A0][0] | 0xfc00;
                    c.g[A2][0] = 0xfffffffffe7f0000;
                    c.g[A3][0] = 0xffffffffffcf0000;
                    c.g[T0][0] = 0x10000;
                    c.g[T1][0] = 0x60000;
                    c.g[V0][0] = 0xf0000;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x198), c.g[A0][0]);
                    c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x58a0));
                    c.g[A1][0] = c.g[A1][0] | 0x3ff;
                    c.g[A2][0] = c.g[A2][0] | 0xffff;
                    c.g[A3][0] = c.g[A3][0] | 0xffff;
                    c.g[T0][0] = c.g[T0][0] | 0x4000;
                    c.g[T1][0] = c.g[T1][0] | 0x8000;
                    c.g[V0][0] = c.g[V0][0] | 0xf000;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x144));
                    c.g[FP][0] = 0xfffffffffff00000;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x194), c.g[V1][0]);
                    c.g[FP][0] = c.g[FP][0] | 0xfff;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x19c), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[A2][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a4), c.g[A3][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a8), c.g[T0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1b0), c.g[T1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1b4), c.g[V0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1ac), c.g[A0][0]);
                    pc = 0x0037f240;
                    continue;
                }
                0x0037f240 => {
                    c.cycles += 15;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x150));
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = sx((c.g[A2][0] as u32) << 2);
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x168));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[S4][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V1][0] = c.lh(c.g[S4][0] as u32);
                    c.g[V0][0] = c.lhu((c.g[S4][0] as u32).wrapping_add(0x2));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.g[V0][0] & 0x8;
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
                    if t {
                        pc = 0x0037f284;
                        continue;
                    }
                    pc = 0x0037f27c;
                    continue;
                }
                0x0037f27c => {
                    c.cycles += 2;
                    c.g[V0][0] = 0x40000;
                    c.g[A2][0] = c.g[A2][0] | c.g[V0][0];
                    pc = 0x0037f284;
                    continue;
                }
                0x0037f284 => {
                    c.cycles += 11;
                    c.g[V1][0] = c.lh(c.g[A0][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x148));
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.g[A0][0] = c.lh((c.g[A0][0] as u32).wrapping_add(0x2));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.sh((c.g[V0][0] as u32).wrapping_add(0x12), c.g[A0][0]);
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1404));
                    let t = c.g[V1][0] == 0u64;
                    c.g[T4][0] = 0u64;
                    if t {
                        pc = 0x0037f2bc;
                        continue;
                    }
                    pc = 0x0037f2b0;
                    continue;
                }
                0x0037f2b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xffffffffff9f0000;
                    c.g[V0][0] = c.g[V0][0] | 0xffff;
                    c.g[A2][0] = c.g[A2][0] & c.g[V0][0];
                    pc = 0x0037f2bc;
                    continue;
                }
                0x0037f2bc => {
                    c.cycles += 6;
                    c.g[A0][0] = sx(((c.g[S0][0] as u32) as i32 >> 11) as u32);
                    c.g[A1][0] = 0x180000;
                    c.g[V1][0] = c.g[A2][0] & c.g[A1][0];
                    c.g[V0][0] = 0x100000;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[A0][0] = c.g[A0][0] & 0x1;
                    if t {
                        pc = 0x0037f318;
                        continue;
                    }
                    pc = 0x0037f2d4;
                    continue;
                }
                0x0037f2d4 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x80000;
                    if t {
                        pc = 0x0037f2f0;
                        continue;
                    }
                    pc = 0x0037f2e0;
                    continue;
                }
                0x0037f2e0 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    if t {
                        pc = 0x0037f300;
                        continue;
                    }
                    pc = 0x0037f2e8;
                    continue;
                }
                0x0037f2e8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A3][0] = 0xfffffffffffffff3;
                    if t {
                        pc = 0x0037f34c;
                        continue;
                    }
                    pc = 0x0037f2f0;
                    continue;
                }
                0x0037f2f0 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == c.g[A1][0];
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    if t {
                        pc = 0x0037f334;
                        continue;
                    }
                    pc = 0x0037f2f8;
                    continue;
                }
                0x0037f2f8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A3][0] = 0xfffffffffffffff3;
                    if t {
                        pc = 0x0037f34c;
                        continue;
                    }
                    pc = 0x0037f300;
                    continue;
                }
                0x0037f300 => {
                    c.cycles += 6;
                    c.g[T0][0] = 0xfffffffffffffff3;
                    c.g[A0][0] = 0u64;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] | 0x8;
                    if t {
                        pc = 0x0037f354;
                        continue;
                    }
                    pc = 0x0037f318;
                    continue;
                }
                0x0037f318 => {
                    c.cycles += 7;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = 0xfffffffffffffff3;
                    c.g[A0][0] = 0u64;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] | 0x4;
                    if t {
                        pc = 0x0037f354;
                        continue;
                    }
                    pc = 0x0037f334;
                    continue;
                }
                0x0037f334 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0xfffffffffffffff3;
                    c.g[A0][0] = 0u64;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] | 0xc;
                    if t {
                        pc = 0x0037f354;
                        continue;
                    }
                    pc = 0x0037f34c;
                    continue;
                }
                0x0037f34c => {
                    c.cycles += 2;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                    pc = 0x0037f354;
                    continue;
                }
                0x0037f354 => {
                    c.cycles += 6;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.g[V0][0] & 0x8;
                    let t = c.g[V0][0] == 0u64;
                    c.g[T1][0] = 0xffffffffffffff83;
                    if t {
                        pc = 0x0037f494;
                        continue;
                    }
                    pc = 0x0037f36c;
                    continue;
                }
                0x0037f36c => {
                    c.cycles += 16;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x1c;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = 0xfffffffffffff07f;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x180;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6b90));
                    c.lq(3, (c.g[A0][0] as u32).wrapping_add(0x30));
                    let t = c.g[V0][0] != 0u64;
                    c.sq(3, c.g[SP][0] as u32);
                    if t {
                        pc = 0x0037f3bc;
                        continue;
                    }
                    pc = 0x0037f3ac;
                    continue;
                }
                0x0037f3ac => {
                    c.cycles += 4;
                    c.sq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[RA][0] = sx(0x0037f3b8);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0037d968,
                        f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                    }
                    .call(c, 0x0037f3b8)?;
                    c.lq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    pc = 0x0037f3bc;
                    continue;
                }
                0x0037f3bc => {
                    c.cycles += 54;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.lqc2(5, (c.g[S1][0] as u32).wrapping_add(0x5920));
                    c.lqc2(10, c.g[SP][0] as u32);
                    c.lqc2(1, c.g[A1][0] as u32);
                    c.lqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 1, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 2, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 3, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 11, 4, Src::Bc(10, W));
                    c.vu0().mul(0b0001, 11, 11, Src::Bc(5, W));
                    c.vu0().max(0b0001, 11, 11, Src::Bc(0, X));
                    c.vu0().mini(0b0001, 11, 11, Src::Bc(5, X));
                    c.vu0().ftoi(0, 0b1111, 11, 11);
                    c.vu0().mtir(1, 11, 3);
                    c.cfc2(3, 1);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A3][0] = 0xfffffffffffffffc;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[V1][0] = c.g[V1][0] << 32;
                    c.g[V1][0] = ((c.g[V1][0] as i64) >> 32) as u64;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 10);
                    c.g[V1][0] = c.g[V1][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                    c.g[A2][0] = 0x300000;
                    c.g[V0][0] = c.g[V0][0] | 0x2;
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[A0][0] = 0x800000;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                    if t {
                        pc = 0x0037fd2c;
                        continue;
                    }
                    pc = 0x0037f494;
                    continue;
                }
                0x0037f494 => {
                    c.cycles += 5;
                    c.g[A1][0] = 0x660000;
                    c.g[V0][0] = 0x200000;
                    c.g[V1][0] = c.g[A2][0] & c.g[A1][0];
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    if t {
                        pc = 0x0037f7e4;
                        continue;
                    }
                    pc = 0x0037f4a8;
                    continue;
                }
                0x0037f4a8 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x600000;
                    if t {
                        pc = 0x0037f4ec;
                        continue;
                    }
                    pc = 0x0037f4b0;
                    continue;
                }
                0x0037f4b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x20000;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    if t {
                        pc = 0x0037f5ec;
                        continue;
                    }
                    pc = 0x0037f4bc;
                    continue;
                }
                0x0037f4bc => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x40000;
                    if t {
                        pc = 0x0037f4d4;
                        continue;
                    }
                    pc = 0x0037f4c4;
                    continue;
                }
                0x0037f4c4 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == 0u64;

                    if t {
                        pc = 0x0037f530;
                        continue;
                    }
                    pc = 0x0037f4cc;
                    continue;
                }
                0x0037f4cc => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    if t {
                        pc = 0x0037fbf8;
                        continue;
                    }
                    pc = 0x0037f4d4;
                    continue;
                }
                0x0037f4d4 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x60000;
                    if t {
                        pc = 0x0037f6b8;
                        continue;
                    }
                    pc = 0x0037f4dc;
                    continue;
                }
                0x0037f4dc => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    if t {
                        pc = 0x0037f6bc;
                        continue;
                    }
                    pc = 0x0037f4e4;
                    continue;
                }
                0x0037f4e4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[T1][0] = 0xffffffffffffff83;
                    if t {
                        pc = 0x0037fbfc;
                        continue;
                    }
                    pc = 0x0037f4ec;
                    continue;
                }
                0x0037f4ec => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    if t {
                        pc = 0x0037f8b8;
                        continue;
                    }
                    pc = 0x0037f4f4;
                    continue;
                }
                0x0037f4f4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x620000;
                    if t {
                        pc = 0x0037f518;
                        continue;
                    }
                    pc = 0x0037f4fc;
                    continue;
                }
                0x0037f4fc => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x220000;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x260000;
                    if t {
                        pc = 0x0037fabc;
                        continue;
                    }
                    pc = 0x0037f508;
                    continue;
                }
                0x0037f508 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    if t {
                        pc = 0x0037fac0;
                        continue;
                    }
                    pc = 0x0037f510;
                    continue;
                }
                0x0037f510 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[T1][0] = 0xffffffffffffff83;
                    if t {
                        pc = 0x0037fbfc;
                        continue;
                    }
                    pc = 0x0037f518;
                    continue;
                }
                0x0037f518 => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                        pc = 0x0037f984;
                        continue;
                    }
                    pc = 0x0037f520;
                    continue;
                }
                0x0037f520 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == c.g[A1][0];
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    if t {
                        pc = 0x0037f984;
                        continue;
                    }
                    pc = 0x0037f528;
                    continue;
                }
                0x0037f528 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[T1][0] = 0xffffffffffffff83;
                    if t {
                        pc = 0x0037fbfc;
                        continue;
                    }
                    pc = 0x0037f530;
                    continue;
                }
                0x0037f530 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] == 0u64;
                    c.g[T0][0] = 0x50000;
                    if t {
                        pc = 0x0037f548;
                        continue;
                    }
                    pc = 0x0037f538;
                    continue;
                }
                0x0037f538 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T0][0] as u32));
                    let t = true;
                    c.g[T4][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7488));
                    if t {
                        pc = 0x0037fd30;
                        continue;
                    }
                    pc = 0x0037f548;
                    continue;
                }
                0x0037f548 => {
                    c.cycles += 41;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = 0xffffffffffffff83;
                    c.g[A3][0] = 0x800000;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x4;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = 0xfffffffffffff07f;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x180;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = 0xfffffffffffffffc;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
                    let t = true;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0037fd30;
                        continue;
                    }
                    pc = 0x0037f5ec;
                    continue;
                }
                0x0037f5ec => {
                    c.cycles += 2;
                    let t = c.g[A0][0] == 0u64;
                    c.g[V1][0] = 0x50000;
                    if t {
                        pc = 0x0037f604;
                        continue;
                    }
                    pc = 0x0037f5f4;
                    continue;
                }
                0x0037f5f4 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    let t = true;
                    c.g[T4][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7490));
                    if t {
                        pc = 0x0037fd30;
                        continue;
                    }
                    pc = 0x0037f604;
                    continue;
                }
                0x0037f604 => {
                    c.cycles += 45;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A2][0] = 0xffffffffffffff83;
                    c.g[A3][0] = 0xfffffffffffff07f;
                    c.g[T0][0] = 0xfffffffffffffffc;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[A1][0] = 0x50000;
                    c.g[A1][0] = c.g[A1][0] | 0xc000;
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] | 0x14;
                    c.g[A2][0] = 0x800000;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                    c.g[V0][0] = c.g[V0][0] | 0x180;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | 0x1;
                    c.g[T0][0] = 0x300000;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[T0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
                    let t = true;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0037fd30;
                        continue;
                    }
                    pc = 0x0037f6b8;
                    continue;
                }
                0x0037f6b8 => {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    pc = 0x0037f6bc;
                    continue;
                }
                0x0037f6bc => {
                    c.cycles += 16;
                    c.g[T1][0] = 0xffffffffffffff83;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x14;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = 0xfffffffffffff07f;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x180;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6b90));
                    c.lq(3, (c.g[A0][0] as u32).wrapping_add(0x30));
                    let t = c.g[V0][0] != 0u64;
                    c.sq(3, c.g[SP][0] as u32);
                    if t {
                        pc = 0x0037f70c;
                        continue;
                    }
                    pc = 0x0037f6fc;
                    continue;
                }
                0x0037f6fc => {
                    c.cycles += 4;
                    c.sq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[RA][0] = sx(0x0037f708);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0037d968,
                        f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                    }
                    .call(c, 0x0037f708)?;
                    c.lq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    pc = 0x0037f70c;
                    continue;
                }
                0x0037f70c => {
                    c.cycles += 54;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.lqc2(5, (c.g[S1][0] as u32).wrapping_add(0x5920));
                    c.lqc2(10, c.g[SP][0] as u32);
                    c.lqc2(1, c.g[A1][0] as u32);
                    c.lqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 1, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 2, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 3, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 11, 4, Src::Bc(10, W));
                    c.vu0().mul(0b0001, 11, 11, Src::Bc(5, W));
                    c.vu0().max(0b0001, 11, 11, Src::Bc(0, X));
                    c.vu0().mini(0b0001, 11, 11, Src::Bc(5, X));
                    c.vu0().ftoi(0, 0b1111, 11, 11);
                    c.vu0().mtir(1, 11, 3);
                    c.cfc2(3, 1);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A3][0] = 0xfffffffffffffffc;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[V1][0] = c.g[V1][0] << 32;
                    c.g[V1][0] = ((c.g[V1][0] as i64) >> 32) as u64;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 10);
                    c.g[V1][0] = c.g[V1][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                    c.g[A2][0] = 0x300000;
                    c.g[V0][0] = c.g[V0][0] | 0x2;
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[A0][0] = 0x800000;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                    if t {
                        pc = 0x0037fd2c;
                        continue;
                    }
                    pc = 0x0037f7e4;
                    continue;
                }
                0x0037f7e4 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] == 0u64;
                    c.g[T0][0] = 0x50000;
                    if t {
                        pc = 0x0037f7fc;
                        continue;
                    }
                    pc = 0x0037f7ec;
                    continue;
                }
                0x0037f7ec => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T0][0] as u32));
                    let t = true;
                    c.g[T4][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x748c));
                    if t {
                        pc = 0x0037f8a4;
                        continue;
                    }
                    pc = 0x0037f7fc;
                    continue;
                }
                0x0037f7fc => {
                    c.cycles += 42;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = 0xffffffffffffff83;
                    c.g[A3][0] = 0x800000;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x4;
                    c.g[T1][0] = 0x300000;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = 0xfffffffffffff07f;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x100;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = 0xfffffffffffffffc;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    pc = 0x0037f8a4;
                    continue;
                }
                0x0037f8a4 => {
                    c.cycles += 5;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x184));
                    let t = true;
                    c.g[S0][0] = c.g[A1][0] | c.g[A2][0];
                    if t {
                        pc = 0x0037fd30;
                        continue;
                    }
                    pc = 0x0037f8b8;
                    continue;
                }
                0x0037f8b8 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] == 0u64;
                    c.g[A3][0] = 0x50000;
                    if t {
                        pc = 0x0037f8d0;
                        continue;
                    }
                    pc = 0x0037f8c0;
                    continue;
                }
                0x0037f8c0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    let t = true;
                    c.g[T4][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7488));
                    if t {
                        pc = 0x0037f970;
                        continue;
                    }
                    pc = 0x0037f8d0;
                    continue;
                }
                0x0037f8d0 => {
                    c.cycles += 40;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = 0xffffffffffffff83;
                    c.g[T1][0] = 0xfffffffffffff07f;
                    c.g[A3][0] = 0x800000;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | 0x4;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x880;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = 0xfffffffffffffffc;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    pc = 0x0037f970;
                    continue;
                }
                0x0037f970 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x184));
                    let t = true;
                    c.g[S0][0] = c.g[V0][0] | c.g[V1][0];
                    if t {
                        pc = 0x0037fd30;
                        continue;
                    }
                    pc = 0x0037f984;
                    continue;
                }
                0x0037f984 => {
                    c.cycles += 16;
                    c.g[A0][0] = 0xffffffffffffff83;
                    c.g[A1][0] = 0xfffffffffffff07f;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                    c.g[V0][0] = c.g[V0][0] | 0x14;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x880;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6b90));
                    c.lq(3, (c.g[A2][0] as u32).wrapping_add(0x30));
                    let t = c.g[V0][0] != 0u64;
                    c.sq(3, c.g[SP][0] as u32);
                    if t {
                        pc = 0x0037f9d4;
                        continue;
                    }
                    pc = 0x0037f9c4;
                    continue;
                }
                0x0037f9c4 => {
                    c.cycles += 4;
                    c.sq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[RA][0] = sx(0x0037f9d0);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0037d968,
                        f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                    }
                    .call(c, 0x0037f9d0)?;
                    c.lq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    pc = 0x0037f9d4;
                    continue;
                }
                0x0037f9d4 => {
                    c.cycles += 58;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.lqc2(5, (c.g[S1][0] as u32).wrapping_add(0x5920));
                    c.lqc2(10, c.g[SP][0] as u32);
                    c.lqc2(1, c.g[A3][0] as u32);
                    c.lqc2(2, (c.g[A3][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A3][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A3][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 1, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 2, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 3, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 11, 4, Src::Bc(10, W));
                    c.vu0().mul(0b0001, 11, 11, Src::Bc(5, W));
                    c.vu0().max(0b0001, 11, 11, Src::Bc(0, X));
                    c.vu0().mini(0b0001, 11, 11, Src::Bc(5, X));
                    c.vu0().ftoi(0, 0b1111, 11, 11);
                    c.vu0().mtir(1, 11, 3);
                    c.cfc2(3, 1);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A2][0] = 0xfffffffffffffffc;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[V1][0] = c.g[V1][0] << 32;
                    c.g[V1][0] = ((c.g[V1][0] as i64) >> 32) as u64;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 10);
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x184));
                    c.g[V0][0] = c.g[V0][0] | 0x2;
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    c.g[S0][0] = c.g[T0][0] | c.g[T1][0];
                    c.g[A1][0] = 0x300000;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = 0x800000;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
                    if t {
                        pc = 0x0037fd2c;
                        continue;
                    }
                    pc = 0x0037fabc;
                    continue;
                }
                0x0037fabc => {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    pc = 0x0037fac0;
                    continue;
                }
                0x0037fac0 => {
                    c.cycles += 16;
                    c.g[A3][0] = 0xffffffffffffff83;
                    c.g[T0][0] = 0xfffffffffffff07f;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                    c.g[V0][0] = c.g[V0][0] | 0x14;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | 0x100;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6b90));
                    c.lq(3, (c.g[T1][0] as u32).wrapping_add(0x30));
                    let t = c.g[V0][0] != 0u64;
                    c.sq(3, c.g[SP][0] as u32);
                    if t {
                        pc = 0x0037fb10;
                        continue;
                    }
                    pc = 0x0037fb00;
                    continue;
                }
                0x0037fb00 => {
                    c.cycles += 4;
                    c.sq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[RA][0] = sx(0x0037fb0c);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0037d968,
                        f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                    }
                    .call(c, 0x0037fb0c)?;
                    c.lq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    pc = 0x0037fb10;
                    continue;
                }
                0x0037fb10 => {
                    c.cycles += 58;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.lqc2(5, (c.g[S1][0] as u32).wrapping_add(0x5920));
                    c.lqc2(10, c.g[SP][0] as u32);
                    c.lqc2(1, c.g[V0][0] as u32);
                    c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 1, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 2, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 3, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 11, 4, Src::Bc(10, W));
                    c.vu0().mul(0b0001, 11, 11, Src::Bc(5, W));
                    c.vu0().max(0b0001, 11, 11, Src::Bc(0, X));
                    c.vu0().mini(0b0001, 11, 11, Src::Bc(5, X));
                    c.vu0().ftoi(0, 0b1111, 11, 11);
                    c.vu0().mtir(1, 11, 3);
                    c.cfc2(3, 1);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = 0xfffffffffffffffc;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[V1][0] = c.g[V1][0] << 32;
                    c.g[V1][0] = ((c.g[V1][0] as i64) >> 32) as u64;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 10);
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x184));
                    c.g[V0][0] = c.g[V0][0] | 0x2;
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[S0][0] = c.g[A0][0] | c.g[A2][0];
                    c.g[V1][0] = c.g[V1][0] & c.g[A3][0];
                    c.g[A1][0] = 0x800000;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A3][0] = 0x300000;
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] | c.g[T0][0];
                    if t {
                        pc = 0x0037fd2c;
                        continue;
                    }
                    pc = 0x0037fbf8;
                    continue;
                }
                0x0037fbf8 => {
                    c.cycles += 1;
                    c.g[T1][0] = 0xffffffffffffff83;
                    pc = 0x0037fbfc;
                    continue;
                }
                0x0037fbfc => {
                    c.cycles += 15;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x14;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = 0xfffffffffffff07f;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x180;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6b90));
                    c.lq(3, (c.g[A0][0] as u32).wrapping_add(0x30));
                    let t = c.g[V0][0] != 0u64;
                    c.sq(3, c.g[SP][0] as u32);
                    if t {
                        pc = 0x0037fc48;
                        continue;
                    }
                    pc = 0x0037fc38;
                    continue;
                }
                0x0037fc38 => {
                    c.cycles += 4;
                    c.sq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[RA][0] = sx(0x0037fc44);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0037d968,
                        f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                    }
                    .call(c, 0x0037fc44)?;
                    c.lq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    pc = 0x0037fc48;
                    continue;
                }
                0x0037fc48 => {
                    c.cycles += 57;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.lqc2(5, (c.g[S1][0] as u32).wrapping_add(0x5920));
                    c.lqc2(10, c.g[SP][0] as u32);
                    c.lqc2(1, c.g[A1][0] as u32);
                    c.lqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 1, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 2, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 3, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 11, 4, Src::Bc(10, W));
                    c.vu0().mul(0b0001, 11, 11, Src::Bc(5, W));
                    c.vu0().max(0b0001, 11, 11, Src::Bc(0, X));
                    c.vu0().mini(0b0001, 11, 11, Src::Bc(5, X));
                    c.vu0().ftoi(0, 0b1111, 11, 11);
                    c.vu0().mtir(1, 11, 3);
                    c.cfc2(3, 1);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = 0xfffffffffffffffc;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[V1][0] = c.g[V1][0] << 32;
                    c.g[V1][0] = ((c.g[V1][0] as i64) >> 32) as u64;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 10);
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x184));
                    c.g[V0][0] = c.g[V0][0] | 0x2;
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.g[V1][0] & c.g[T0][0];
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[S0][0] = c.g[A2][0] | c.g[A3][0];
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A3][0] = 0x800000;
                    c.g[T1][0] = 0x300000;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                    pc = 0x0037fd2c;
                    continue;
                }
                0x0037fd2c => {
                    c.cycles += 1;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    pc = 0x0037fd30;
                    continue;
                }
                0x0037fd30 => {
                    c.cycles += 33;
                    c.g[S7][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x5a00));
                    c.g[S3][0] = 0x30000000;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[V0][0] = c.g[S7][0] | c.g[S3][0];
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x15c));
                    c.g[T0][0] = c.g[S2][0];
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x154));
                    c.g[T2][0] = c.g[S0][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    c.g[T3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
                    c.g[RA][0] = sx(0x0037fd68);
                    c.sq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    Callee {
                        addr: 0x0037e120,
                        f: ee::s12::PS2GraphicsMan_EmitModelHeader,
                    }
                    .call(c, 0x0037fd68)?;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = 0x50000000;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x164));
                    c.g[A0][0] = 0xfff0000;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x140));
                    c.c_eq_s(21, 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[A0][0] = c.g[A0][0] | 0xffff;
                    c.g[V0][0] = c.g[V0][0] << 32;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sd(c.g[A1][0] as u32, c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x140));
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x140));
                    c.lq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[S6][0] = c.g[V0][0] & c.g[A0][0];
                    let t = !c.fcc();
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x0037ffdc;
                        continue;
                    }
                    pc = 0x0037fdb4;
                    continue;
                }
                0x0037fdb4 => {
                    c.cycles += 2;
                    let t = c.g[T4][0] == 0u64;
                    c.g[T1][0] = 0xffffffffffffffe0;
                    if t {
                        pc = 0x0037ff40;
                        continue;
                    }
                    pc = 0x0037fdbc;
                    continue;
                }
                0x0037fdbc => {
                    c.cycles += 53;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
                    c.g[A1][0] = c.g[T4][0];
                    c.g[V1][0] = c.lhu((c.g[A2][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1ac));
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x144), c.g[V1][0]);
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.g[V0][0] = c.lhu((c.g[A2][0] as u32).wrapping_add(0x12));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.sh((c.g[T0][0] as u32).wrapping_add(0x2), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1cc4));
                    c.g[V0][0] = c.lw((c.g[T4][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.g[V1][0] & 0x1f;
                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[T4][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[S4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x144));
                    c.g[T1][0] = c.lh((c.g[SP][0] as u32).wrapping_add(0x144));
                    c.g[V0][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[S2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2));
                    c.g[A2][0] = c.g[S4][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 16);
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[T1][0] = c.g[T1][0] | c.g[V0][0];
                    c.g[S5][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1cc0));
                    c.g[T1][0] = c.g[T4][0] ^ c.g[T1][0];
                    c.sq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[A3][0] = sx(((c.g[T1][0] as u32) as i32 >> 8) as u32);
                    c.g[T2][0] = sx(((c.g[T1][0] as u32) as i32 >> 16) as u32);
                    c.g[A3][0] = sx((c.g[A3][0] as u32) << 5);
                    c.g[T2][0] = sx((c.g[T2][0] as u32) << 5);
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[T1][0] as u32));
                    c.g[V0][0] = sx((c.g[T1][0] as u32) << 5);
                    c.g[V1][0] = sx(((c.g[T1][0] as u32) as i32 >> 24) as u32);
                    c.g[A3][0] = sx(((c.g[A3][0] as u32) as i32 >> 8) as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T1][0] as u32));
                    c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[T1][0] as u32));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                    c.g[V0][0] = c.g[V0][0] ^ c.g[A3][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T1][0] as u32));
                    c.g[T2][0] = sx(((c.g[T2][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = c.g[V0][0] ^ c.g[T2][0];
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 24) as u32);
                    c.g[V0][0] = c.g[V0][0] ^ c.g[V1][0];
                    c.g[A0][0] = c.g[S2][0];
                    c.g[S3][0] = c.g[V0][0] & 0xff;
                    c.g[T0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x0037fe84);
                    c.g[A3][0] = c.g[S3][0];
                    call_ptr(c, 0x00395000, 0x0037fe84)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] != 0u64;
                    c.lq(12, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    if t {
                        pc = 0x0037ff28;
                        continue;
                    }
                    pc = 0x0037fe90;
                    continue;
                }
                0x0037fe90 => {
                    c.cycles += 38;
                    c.g[V0][0] = 0x50000;
                    c.g[A2][0] = 0x50000;
                    c.g[A3][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A2][0] = c.g[A2][0] | 0x7498;
                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x7494));
                    c.g[A0][0] = c.g[T4][0];
                    c.g[A1][0] = c.g[S4][0];
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 5);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x7494), c.g[V1][0]);
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S0][0] = c.g[V0][0];
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x8), c.g[S5][0]);
                    c.sw(c.g[V0][0] as u32, c.g[T4][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[S4][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0xc), 0u64);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x14), 0u64);
                    c.g[RA][0] = sx(0x0037fee0);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x18), 0u64);
                    Callee {
                        addr: 0x00364240,
                        f: ee::s12::DeferMan_ComputeSortKey,
                    }
                    .call(c, 0x0037fee0)?;
                    c.g[A1][0] = 0x60000;
                    c.g[A2][0] = sx((c.g[S3][0] as u32) << 2);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x78a0));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
                    c.sw(c.g[A0][0] as u32, c.g[S0][0]);
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x7ca4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 3);
                    c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x7ca8), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x7ca4));
                    c.g[V0][0] = sx((c.g[A0][0] as u32) << 3);
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x7cac), c.g[S0][0]);
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x7ca4), c.g[A0][0]);
                    pc = 0x0037ff28;
                    continue;
                }
                0x0037ff28 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[S7][0];
                    c.g[RA][0] = sx(0x0037ff38);
                    c.g[A2][0] = c.g[S6][0];
                    Callee {
                        addr: 0x00362978,
                        f: ee::s12::DeferMan_AppendPacket,
                    }
                    .call(c, 0x0037ff38)?;
                    let t = true;
                    c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x0037ffd4;
                        continue;
                    }
                    pc = 0x0037ff40;
                    continue;
                }
                0x0037ff40 => {
                    c.cycles += 5;
                    c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
                    c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    if t {
                        pc = 0x0037ffd0;
                        continue;
                    }
                    pc = 0x0037ff54;
                    continue;
                }
                0x0037ff54 => {
                    c.cycles += 31;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.g[A2][0] = 0xffffffffffffffe0;
                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(0x80));
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.g[A0][0] | c.g[S3][0];
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V1][0] = c.g[V1][0] & 0x1f;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[T0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                    c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 7);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                    c.ldl(7, (c.g[T0][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[T0][0] as u32);
                    c.ldl(9, (c.g[T0][0] as u32).wrapping_add(0xf));
                    c.ldr(9, (c.g[T0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[V0][0] as u32);
                    c.sdl(9, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(9, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[S7][0]);
                    c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A2][0]);
                    c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), 0u64);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[S6][0]);
                    pc = 0x0037ffd0;
                    continue;
                }
                0x0037ffd0 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x10));
                    pc = 0x0037ffd4;
                    continue;
                }
                0x0037ffd4 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
                    if t {
                        pc = 0x003802f4;
                        continue;
                    }
                    pc = 0x0037ffdc;
                    continue;
                }
                0x0037ffdc => {
                    c.cycles += 19;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.ldl(5, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.ldr(5, c.g[V0][0] as u32);
                    c.ldl(6, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x1b));
                    c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x14));
                    c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0x23));
                    c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x1c));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x24), c.g[A3][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6b90));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x14));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xe84), c.g[V1][0]);
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    c.lq(2, (c.g[T1][0] as u32).wrapping_add(0x30));
                    let t = c.g[A0][0] != 0u64;
                    c.sq(2, c.g[SP][0] as u32);
                    if t {
                        pc = 0x00380030;
                        continue;
                    }
                    pc = 0x00380028;
                    continue;
                }
                0x00380028 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x00380030);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0037d968,
                        f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                    }
                    .call(c, 0x00380030)?;
                    pc = 0x00380030;
                    continue;
                }
                0x00380030 => {
                    c.cycles += 12;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.lqc2(5, (c.g[S1][0] as u32).wrapping_add(0x5920));
                    c.lqc2(10, c.g[SP][0] as u32);
                    c.lqc2(1, c.g[V0][0] as u32);
                    c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 1, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 2, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 3, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 11, 4, Src::Bc(10, W));
                    c.vu0().mul(0b0001, 11, 11, Src::Bc(5, W));
                    pc = 0x00380060;
                    continue;
                }
                0x00380060 => {
                    c.cycles += 39;
                    c.vu0().max(0b0001, 11, 11, Src::Bc(0, X));
                    c.vu0().mini(0b0001, 11, 11, Src::Bc(5, X));
                    c.vu0().ftoi(0, 0b1111, 11, 11);
                    c.vu0().mtir(1, 11, 3);
                    c.cfc2(3, 1);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A2][0] = 0xfffffffffffffffc;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[V1][0] = c.g[V1][0] << 32;
                    c.g[V1][0] = ((c.g[V1][0] as i64) >> 32) as u64;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 10);
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    c.g[T2][0] = 0xffffffffffffff83;
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[T0][0] = 0xfffffffffffff07f;
                    c.g[V0][0] = c.g[V0][0] | 0x2;
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                    c.g[V0][0] = c.g[V0][0] | 0xc;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | 0x180;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
                    c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    if t {
                        pc = 0x00380178;
                        continue;
                    }
                    pc = 0x003800fc;
                    continue;
                }
                0x003800fc => {
                    c.cycles += 31;
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.g[A2][0] = 0xffffffffffffffe0;
                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(0x80));
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[T1][0] as u32));
                    c.g[A0][0] = c.g[A0][0] | c.g[S3][0];
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V1][0] = c.g[V1][0] & 0x1f;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[T0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                    c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 7);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                    c.ldl(7, (c.g[T0][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[T0][0] as u32);
                    c.ldl(9, (c.g[T0][0] as u32).wrapping_add(0xf));
                    c.ldr(9, (c.g[T0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[V0][0] as u32);
                    c.sdl(9, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(9, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A2][0]);
                    c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), 0u64);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[S7][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[S6][0]);
                    pc = 0x00380178;
                    continue;
                }
                0x00380178 => {
                    c.cycles += 60;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x10));
                    c.g[AT][0] = 0x43000000;
                    c.mtc1(1, 0);
                    c.g[T3][0] = 0x1;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x14));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x5a00), c.g[T1][0]);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xe84), c.g[V0][0]);
                    c.mul_s(0, 21, 0);
                    c.ldl(5, (c.g[V1][0] as u32).wrapping_sub(0xd));
                    c.ldr(5, (c.g[V1][0] as u32).wrapping_sub(0x14));
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_sub(0x5));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_sub(0xc));
                    c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_sub(0x4));
                    c.sdl(5, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(5, c.g[V1][0] as u32);
                    c.sdl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.sdr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                    c.g[A3][0] = 0x800000;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.cvt_w_s(1, 0);
                    c.mfc1(5, 1);
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xe84), c.g[V0][0]);
                    c.g[A1][0] = c.g[A1][0] & 0xff;
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << 12);
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x18));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                    c.g[A1][0] = c.g[A1][0] & c.g[V1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.g[V0][0] & c.g[FP][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                    c.g[V0][0] = c.g[V0][0] | 0x2c;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18f0));
                    c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    if t {
                        pc = 0x003802e4;
                        continue;
                    }
                    pc = 0x00380268;
                    continue;
                }
                0x00380268 => {
                    c.cycles += 31;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.g[A2][0] = 0xffffffffffffffe0;
                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(0x80));
                    c.g[V1][0] = c.g[V1][0] & 0x1f;
                    c.g[A0][0] = c.g[A0][0] | c.g[S3][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[T0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                    c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 7);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                    c.ldl(7, (c.g[T0][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[T0][0] as u32);
                    c.ldl(3, (c.g[T0][0] as u32).wrapping_add(0xf));
                    c.ldr(3, (c.g[T0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[V0][0] as u32);
                    c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A0][0]);
                    c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), c.g[T3][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[S7][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[S6][0]);
                    c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A2][0]);
                    pc = 0x003802e4;
                    continue;
                }
                0x003802e4 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x5a00), c.g[T1][0]);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x14));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xe84), c.g[V0][0]);
                    pc = 0x003802f4;
                    continue;
                }
                0x003802f4 => {
                    c.cycles += 7;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x150));
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x1c));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x150), c.g[A3][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0037f240) {
                            return Ok(());
                        }
                        pc = 0x0037f240;
                        continue;
                    }
                    pc = 0x00380310;
                    continue;
                }
                0x00380310 => {
                    c.cycles += 6;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1bc));
                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1c0));
                    if t {
                        if back_edge_unwinds(c, 0x0037ed40) {
                            return Ok(());
                        }
                        pc = 0x0037ed40;
                        continue;
                    }
                    pc = 0x00380328;
                    continue;
                }
                0x00380328 => {
                    c.cycles += 1;
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    pc = 0x0038032c;
                    continue;
                }
                0x0038032c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.g[V0][0] & 0x8;
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x270));
                    if t {
                        pc = 0x0038034c;
                        continue;
                    }
                    pc = 0x0038033c;
                    continue;
                }
                0x0038033c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xe84));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x14));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xe84), c.g[V0][0]);
                    pc = 0x00380348;
                    continue;
                }
                0x00380348 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x270));
                    pc = 0x0038034c;
                    continue;
                }
                0x0038034c => {
                    c.cycles += 13;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x260));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x250));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x240));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x230));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x220));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x210));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x200));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x1e0));
                    c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x288));
                    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x280));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x290));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0037e238, 0x00380380);
                    return Ok(());
                }
            }
        }
    });
}

/// `cPS2GridMesh_Draw(self, mat4x4* m, u16 tex, int flag)` (0x00385c10): flip the
/// double buffer when requested, update the view matrices when invalid, scale the
/// matrix by the mesh range, begin a sprite-stream block, emit the model header,
/// close the block with this buffer's DMA tag and queue the draw in the
/// deferred-draw ring. Converted from the generated body; every register, cycle and
/// call kept.
#[allow(unused_labels, unused_assignments, unreachable_code, unused_variables)]
pub fn cps2_grid_mesh_draw(c: &mut Cpu) {
    guest(c, |c| {
        'b_385c58: {
            c.cycles += 13;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x140));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
            c.g[S0][0] = c.g[A2][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
            c.g[S2][0] = c.g[A0][0];
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
            c.g[S3][0] = c.g[A1][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
            c.sd((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[RA][0]);
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1a4));
            let t = c.g[V0][0] == 0u64;
            c.g[S4][0] = c.g[A3][0];
            if t {
                break 'b_385c58;
            } else {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1a0));
                c.sw((c.g[S2][0] as u32).wrapping_add(0x1a4), 0u64);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = c.g[V0][0] & 0x1;
                c.sw((c.g[S2][0] as u32).wrapping_add(0x1a0), c.g[V0][0]);
                break 'b_385c58;
            }
        }
        'b_385c74: {
            c.cycles += 4;
            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c4));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x6b90));
            if c.g[V0][0] != 0u64 {
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c4));
                break 'b_385c74;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x00385c70);
                Callee {
                    addr: 0x0037d968,
                    f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                }
                .call(c, 0x00385c70)?;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c4));
                break 'b_385c74;
            }
        }
        'b_385e88: {
            c.cycles += 99;
            c.g[A1][0] = 0xfffffffffffffc3f;
            c.g[A2][0] = 0xffffffffc0000000;
            c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xe84));
            c.g[V0][0] = c.lw(c.g[A0][0] as u32);
            c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
            c.g[V0][0] = c.g[V0][0] | 0xc0;
            c.sw(c.g[A0][0] as u32, c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c4));
            c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xe84));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
            c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
            c.sw((c.g[A0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c4));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xe84));
            c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[S0][0]);
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c4));
            c.g[T1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5a00));
            c.lqc2(1, c.g[S3][0] as u32);
            c.lqc2(2, (c.g[S3][0] as u32).wrapping_add(0x10));
            c.lqc2(3, (c.g[S3][0] as u32).wrapping_add(0x20));
            c.lqc2(4, (c.g[S3][0] as u32).wrapping_add(0x30));
            c.sqc2(1, c.g[SP][0] as u32);
            c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x194));
            c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 1);
            c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x48));
            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4c));
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x44));
            c.lqc2(1, c.g[S0][0] as u32);
            c.lqc2(4, c.g[S3][0] as u32);
            c.lqc2(5, (c.g[S3][0] as u32).wrapping_add(0x10));
            c.lqc2(6, (c.g[S3][0] as u32).wrapping_add(0x20));
            c.lqc2(7, (c.g[S3][0] as u32).wrapping_add(0x30));
            c.vu0().mul(0b1111, 8, 4, Src::Bc(1, X));
            c.vu0().mul(0b1111, 9, 5, Src::Bc(1, Y));
            c.vu0().mul(0b1111, 10, 6, Src::Bc(1, Z));
            c.vu0().mul(0b1111, 11, 7, Src::Bc(1, W));
            c.sqc2(8, c.g[V0][0] as u32);
            c.sqc2(9, (c.g[V0][0] as u32).wrapping_add(0x10));
            c.sqc2(10, (c.g[V0][0] as u32).wrapping_add(0x20));
            c.sqc2(11, (c.g[V0][0] as u32).wrapping_add(0x30));
            c.lqc2(1, c.g[V0][0] as u32);
            c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
            c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
            c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
            c.sqc2(1, c.g[S1][0] as u32);
            c.sqc2(2, (c.g[S1][0] as u32).wrapping_add(0x10));
            c.sqc2(3, (c.g[S1][0] as u32).wrapping_add(0x20));
            c.sqc2(4, (c.g[S1][0] as u32).wrapping_add(0x30));
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
            c.g[A1][0] = c.g[T1][0];
            c.g[A2][0] = 0xffffffffffffffff;
            c.g[RA][0] = sx(0x00385d68);
            c.g[A3][0] = 0u64;
            Callee {
                addr: 0x0038f460,
                f: ee::s12::SprStream_BeginBlock,
            }
            .call(c, 0x00385d68)?;
            c.g[T0][0] = c.g[S4][0];
            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c4));
            c.g[V1][0] = 0x20;
            c.g[T2][0] = 0x22;
            if c.g[T0][0] == 0 {
                c.g[T2][0] = c.g[V1][0];
            }
            c.g[T1][0] = 0u64;
            c.sw((c.g[SP][0] as u32).wrapping_add(0xd0), c.g[V0][0]);
            c.g[A1][0] = c.g[S1][0];
            c.g[A3][0] = c.g[S0][0];
            c.g[A2][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x00385d98);
            c.g[T3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
            Callee {
                addr: 0x0037e120,
                f: ee::s12::PS2GraphicsMan_EmitModelHeader,
            }
            .call(c, 0x00385d98)?;
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1a0));
            c.g[A0][0] = 0x50000000;
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xd0));
            c.g[A2][0] = 0x4;
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
            c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[V0][0] = c.lwu((c.g[V1][0] as u32).wrapping_add(0x1ac));
            c.g[V0][0] = c.g[V0][0] << 32;
            c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
            c.sd(c.g[A1][0] as u32, c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xd0));
            c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xd0));
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
            c.g[A1][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x00385de0);
            c.sw((c.g[SP][0] as u32).wrapping_add(0xd0), c.g[V0][0]);
            Callee {
                addr: 0x0038f668,
                f: ee::s12::SprStream_EndBlockAligned,
            }
            .call(c, 0x00385de0)?;
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c4));
            c.g[T1][0] = c.g[V0][0];
            c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18f0));
            c.g[T2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5a00));
            c.g[V0][0] = c.lw(c.g[A3][0] as u32);
            c.g[V0][0] = ((c.g[V0][0] as i64) < 2600i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[T0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xe84));
            if t {
                break 'b_385e88;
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
                c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[T2][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x1e), 0u64);
                c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c4));
                break 'b_385e88;
            }
        }
        c.cycles += 10;
        c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(0x10));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xe0));
        c.sw((c.g[V1][0] as u32).wrapping_add(0x5a00), c.g[V0][0]);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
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

/// `PS2GraphicsMan_DrawLineStrip(self, int n, vtx* v)` (0x00381ad0, slot
/// `DrawLineStrip`, the reference's `RenderLineStrip`): project each vertex, compute
/// its clip code, and feed the strip builder (`LineStrip_Init/Begin/AddVertex/
/// Finish`), clipping segments that cross the viewport with `ClipLineSegment`.
/// Converted from the generated body; every register, cycle and call kept.
#[allow(unused_labels, unused_assignments, unreachable_code, unused_variables)]
pub fn ps2_graphics_man_v73(c: &mut Cpu) {
    guest(c, |c| {
        'b_381b18: {
            c.cycles += 16;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x190));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
            c.g[S4][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x100));
            c.sd((c.g[SP][0] as u32).wrapping_add(0xf0), c.g[RA][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0xd0), c.g[A1][0]);
            c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x6b90));
            let t = c.g[V0][0] != 0u64;
            c.g[S0][0] = c.g[A2][0];
            if t {
                break 'b_381b18;
            } else {
                c.cycles += 2;
                c.g[RA][0] = sx(0x00381b18);
                Callee {
                    addr: 0x0037d968,
                    f: ee::s12::PS2GraphicsMan_UpdateViewMatrices,
                }
                .call(c, 0x00381b18)?;
                break 'b_381b18;
            }
        }
        'b_381ed0: {
            c.cycles += 7;
            c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = sx(0x00381b24);
            c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_add(0x5a00));
            Callee {
                addr: 0x00384d98,
                f: ee::s12::LineStrip_Init,
            }
            .call(c, 0x00381b24)?;
            c.g[S1][0] = 0u64;
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xd0));
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[T1][0] = 0xffffffffffffffff;
            if t {
                break 'b_381ed0;
            } else {
                c.cycles += 3;
                c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(0x6b30));
                c.sw((c.g[SP][0] as u32).wrapping_add(0xd4), c.g[V1][0]);
                'l_381b40: loop {
                    'b_381bb4: {
                        c.cycles += 28;
                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xd4));
                        c.g[S3][0] = 0u64;
                        c.lqc2(8, (c.g[S0][0] as u32).wrapping_add(0x20));
                        c.lqc2(4, c.g[V0][0] as u32);
                        c.lqc2(5, (c.g[V0][0] as u32).wrapping_add(0x10));
                        c.lqc2(6, (c.g[V0][0] as u32).wrapping_add(0x20));
                        c.lqc2(7, (c.g[V0][0] as u32).wrapping_add(0x30));
                        c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                        c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                        c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                        c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                        c.sqc2(12, (c.g[SP][0] as u32).wrapping_add(0x40));
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 3);
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x40));
                        c.lwc1(4, (c.g[S4][0] as u32).wrapping_add(0x6b70));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x3c));
                        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.div_s(3, 3, 0);
                        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x34));
                        c.mul_s(1, 1, 3);
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x3c));
                        c.mul_s(2, 2, 3);
                        c.c_lt_s(1, 4);
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x30));
                        let t = !c.fcc();
                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x34));
                        if t {
                            break 'b_381bb4;
                        } else {
                            c.cycles += 1;
                            c.g[S3][0] = 0x2;
                            break 'b_381bb4;
                        }
                    }
                    'b_381bc8: {
                        c.cycles += 5;
                        c.lwc1(0, (c.g[S4][0] as u32).wrapping_add(0x6b80));
                        c.c_lt_s(0, 1);
                        if c.fcc() {
                            c.g[S3][0] = c.g[S3][0] | 0x1;
                            break 'b_381bc8;
                        } else {
                            break 'b_381bc8;
                        }
                    }
                    'b_381bdc: {
                        c.cycles += 5;
                        c.lwc1(0, (c.g[S4][0] as u32).wrapping_add(0x6b74));
                        c.c_lt_s(2, 0);
                        if c.fcc() {
                            c.g[S3][0] = c.g[S3][0] | 0x8;
                            break 'b_381bdc;
                        } else {
                            break 'b_381bdc;
                        }
                    }
                    'b_381bf0: {
                        c.cycles += 5;
                        c.lwc1(0, (c.g[S4][0] as u32).wrapping_add(0x6b84));
                        c.c_lt_s(0, 2);
                        if c.fcc() {
                            c.g[S3][0] = c.g[S3][0] | 0x4;
                            break 'b_381bf0;
                        } else {
                            break 'b_381bf0;
                        }
                    }
                    'b_381c34: {
                        'b_381c0c: {
                            c.cycles += 5;
                            c.mtc1(0, 0);
                            c.c_lt_s(3, 0);
                            let t = !c.fcc();
                            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x38));
                            if t {
                                break 'b_381c0c;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                c.g[S3][0] = c.g[S3][0] ^ 0x2f;
                                if t {
                                    break 'b_381c34;
                                } else {
                                    break 'b_381c0c;
                                }
                            }
                        }
                        'b_381c20: {
                            c.cycles += 5;
                            c.lwc1(0, (c.g[S4][0] as u32).wrapping_add(0x6b78));
                            c.c_lt_s(0, 1);
                            if c.fcc() {
                                c.g[S3][0] = c.g[S3][0] | 0x20;
                                break 'b_381c20;
                            } else {
                                break 'b_381c20;
                            }
                        }
                        c.cycles += 5;
                        c.lwc1(0, (c.g[S4][0] as u32).wrapping_add(0x6b88));
                        c.c_lt_s(1, 0);
                        if c.fcc() {
                            c.g[S3][0] = c.g[S3][0] | 0x10;
                            break 'b_381c34;
                        } else {
                            break 'b_381c34;
                        }
                    }
                    'b_381eb4: {
                        'b_381eb0: {
                            'b_381df4: {
                                'b_381de4: {
                                    'b_381d38: {
                                        c.cycles += 2;
                                        let t = c.g[S3][0] != 0u64;

                                        if t {
                                            break 'b_381d38;
                                        } else {
                                            'b_381c5c: {
                                                c.cycles += 2;
                                                let t = c.g[T1][0] != 0u64;
                                                c.g[A0][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0x10));
                                                if t {
                                                    break 'b_381c5c;
                                                } else {
                                                    c.cycles += 6;
                                                    c.g[A1][0] = c.g[S0][0];
                                                    c.g[A2][0] =
                                                        sx((c.g[SP][0] as u32).wrapping_add(0x30));
                                                    c.g[RA][0] = sx(0x00381c54);
                                                    c.g[S7][0] =
                                                        sx((c.g[S1][0] as u32).wrapping_add(0x1));
                                                    Callee {
                                                        addr: 0x00384fd0,
                                                        f: ee::s12::LineStrip_AddVertex,
                                                    }
                                                    .call(c, 0x00381c54)?;
                                                    let t = true;
                                                    c.g[S6][0] =
                                                        sx((c.g[S0][0] as u32).wrapping_add(0x30));
                                                    if t {
                                                        break 'b_381eb0;
                                                    } else {
                                                        break 'b_381c5c;
                                                    }
                                                }
                                            }
                                            'b_381d1c: {
                                                c.cycles += 2;
                                                let t = c.g[S1][0] == 0u64;
                                                c.g[S7][0] =
                                                    sx((c.g[S1][0] as u32).wrapping_add(0x1));
                                                if t {
                                                    break 'b_381d1c;
                                                } else {
                                                    c.cycles += 11;
                                                    c.lq(3, c.g[SP][0] as u32);
                                                    c.g[V0][0] = 0x1;
                                                    c.g[FP][0] =
                                                        sx((c.g[SP][0] as u32).wrapping_add(0x30));
                                                    c.g[S2][0] =
                                                        sx((c.g[SP][0] as u32).wrapping_add(0x50));
                                                    c.g[S5][0] =
                                                        sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                                                    c.g[S1][0] =
                                                        sx((c.g[SP][0] as u32).wrapping_add(0x40));
                                                    c.g[S6][0] =
                                                        sx((c.g[S0][0] as u32).wrapping_add(0x30));
                                                    c.g[A0][0] = 0xffffffffffffffff;
                                                    c.g[V0][0] = 0x1;
                                                    c.g[A0][0] = 0xffffffffffffffff;
                                                    'l_381c90: loop {
                                                        c.cycles += 7;
                                                        c.g[V0][0] =
                                                            sx((c.g[V0][0] as u32)
                                                                .wrapping_sub(0x1));
                                                        let t = c.g[V0][0] != c.g[A0][0];
                                                        c.g[A3][0] = c.g[S1][0];
                                                        if t {
                                                            if event_due(c) {
                                                                deliver_event_here(c, 0x00381c90);
                                                            }
                                                            continue 'l_381c90;
                                                        } else {
                                                            c.cycles += 28;
                                                            c.sq(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xb0),
                                                            );
                                                            c.lq(
                                                                8,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x30),
                                                            );
                                                            c.g[A0][0] = c.g[S4][0];
                                                            c.lq(
                                                                3,
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_sub(0x30),
                                                            );
                                                            c.g[A1][0] = c.g[S2][0];
                                                            c.g[A2][0] = c.g[S5][0];
                                                            c.sq(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x50),
                                                            );
                                                            c.lq(
                                                                2,
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_sub(0x20),
                                                            );
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x60),
                                                            );
                                                            c.lq(
                                                                3,
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_sub(0x10),
                                                            );
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x40),
                                                                c.g[T1][0],
                                                            );
                                                            c.sq(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x70),
                                                            );
                                                            c.sq(
                                                                8,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc0),
                                                            );
                                                            c.lq(2, c.g[S0][0] as u32);
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x80),
                                                            );
                                                            c.lq(
                                                                3,
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.sq(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x90),
                                                            );
                                                            c.lq(
                                                                2,
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_add(0x20),
                                                            );
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x44),
                                                                c.g[S3][0],
                                                            );
                                                            c.g[RA][0] = sx(0x00381d00);
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xa0),
                                                            );
                                                            Callee { addr: 0x00383a10, f: ee::s12::PS2GraphicsMan_ClipLineSegment }.call(c, 0x00381d00)?;
                                                            c.g[A1][0] = c.g[S2][0];
                                                            c.g[A2][0] = c.g[S5][0];
                                                            c.g[RA][0] = sx(0x00381d10);
                                                            c.g[A0][0] = sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0x10));
                                                            Callee {
                                                                addr: 0x003850a8,
                                                                f: ee::s12::LineStrip_Begin,
                                                            }
                                                            .call(c, 0x00381d10)?;
                                                            c.g[A1][0] = c.g[S0][0];
                                                            let t = true;
                                                            c.g[A2][0] = c.g[FP][0];
                                                            if t {
                                                                break 'b_381de4;
                                                            } else {
                                                                break 'b_381d1c;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 7;
                                            c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                                            c.g[A1][0] = c.g[S0][0];
                                            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                                            c.g[RA][0] = sx(0x00381d30);
                                            c.g[S6][0] = sx((c.g[S0][0] as u32).wrapping_add(0x30));
                                            Callee {
                                                addr: 0x003850a8,
                                                f: ee::s12::LineStrip_Begin,
                                            }
                                            .call(c, 0x00381d30)?;
                                            let t = true;
                                            c.g[S7][0] = 0x1;
                                            if t {
                                                break 'b_381eb0;
                                            } else {
                                                break 'b_381d38;
                                            }
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = c.g[T1][0] != 0u64;
                                    c.g[S7][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                                    if t {
                                        break 'b_381df4;
                                    } else {
                                        c.cycles += 12;
                                        c.lq(3, c.g[SP][0] as u32);
                                        c.g[V0][0] = 0x1;
                                        c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                                        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                                        c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                                        c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                                        c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                                        c.g[S6][0] = sx((c.g[S0][0] as u32).wrapping_add(0x30));
                                        c.g[A0][0] = 0xffffffffffffffff;
                                        c.g[V0][0] = 0x1;
                                        c.g[A0][0] = 0xffffffffffffffff;
                                        'l_381d70: loop {
                                            c.cycles += 7;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                            let t = c.g[V0][0] != c.g[A0][0];
                                            c.g[A1][0] = c.g[S1][0];
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x00381d70);
                                                }
                                                continue 'l_381d70;
                                            } else {
                                                c.cycles += 22;
                                                c.sq(3, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                                c.lq(8, (c.g[SP][0] as u32).wrapping_add(0x30));
                                                c.g[A2][0] = c.g[S2][0];
                                                c.lq(3, (c.g[S0][0] as u32).wrapping_sub(0x30));
                                                c.g[A0][0] = c.g[S4][0];
                                                c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x40));
                                                c.lq(2, (c.g[S0][0] as u32).wrapping_sub(0x20));
                                                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                                                c.lq(3, (c.g[S0][0] as u32).wrapping_sub(0x10));
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0xc0),
                                                    c.g[T1][0],
                                                );
                                                c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x60));
                                                c.sq(8, (c.g[SP][0] as u32).wrapping_add(0xb0));
                                                c.lq(2, c.g[S0][0] as u32);
                                                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                                                c.lq(3, (c.g[S0][0] as u32).wrapping_add(0x10));
                                                c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x80));
                                                c.lq(2, (c.g[S0][0] as u32).wrapping_add(0x20));
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0xc4),
                                                    c.g[S3][0],
                                                );
                                                c.g[RA][0] = sx(0x00381ddc);
                                                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x90));
                                                Callee {
                                                    addr: 0x00383a10,
                                                    f: ee::s12::PS2GraphicsMan_ClipLineSegment,
                                                }
                                                .call(c, 0x00381ddc)?;
                                                c.g[A1][0] = c.g[FP][0];
                                                c.g[A2][0] = c.g[S5][0];
                                                break 'b_381de4;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 4;
                                c.g[RA][0] = sx(0x00381dec);
                                c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                                Callee {
                                    addr: 0x00384fd0,
                                    f: ee::s12::LineStrip_AddVertex,
                                }
                                .call(c, 0x00381dec)?;
                                let t = true;
                                c.lq(3, (c.g[SP][0] as u32).wrapping_add(0x30));
                                if t {
                                    break 'b_381eb4;
                                } else {
                                    break 'b_381df4;
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = c.g[T1][0] & c.g[S3][0];
                            let t = c.g[V0][0] != 0u64;
                            c.g[S6][0] = sx((c.g[S0][0] as u32).wrapping_add(0x30));
                            if t {
                                break 'b_381eb0;
                            } else {
                                c.cycles += 8;
                                c.lq(3, c.g[SP][0] as u32);
                                c.g[V0][0] = 0x1;
                                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                                c.g[A0][0] = 0xffffffffffffffff;
                                c.g[V0][0] = 0x1;
                                c.g[A0][0] = 0xffffffffffffffff;
                                'l_381e20: loop {
                                    c.cycles += 7;
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                    let t = c.g[V0][0] != c.g[A0][0];
                                    c.g[A1][0] = c.g[S1][0];
                                    if t {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x00381e20);
                                        }
                                        continue 'l_381e20;
                                    } else {
                                        c.cycles += 22;
                                        c.sq(3, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                        c.g[A0][0] = c.g[S4][0];
                                        c.lq(8, (c.g[SP][0] as u32).wrapping_add(0x30));
                                        c.lq(3, (c.g[S0][0] as u32).wrapping_sub(0x30));
                                        c.g[A2][0] = c.g[S2][0];
                                        c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x40));
                                        c.lq(2, (c.g[S0][0] as u32).wrapping_sub(0x20));
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                                        c.lq(3, (c.g[S0][0] as u32).wrapping_sub(0x10));
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[T1][0]);
                                        c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x60));
                                        c.sq(8, (c.g[SP][0] as u32).wrapping_add(0xb0));
                                        c.lq(2, c.g[S0][0] as u32);
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                                        c.lq(3, (c.g[S0][0] as u32).wrapping_add(0x10));
                                        c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x80));
                                        c.lq(2, (c.g[S0][0] as u32).wrapping_add(0x20));
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0xc4), c.g[S3][0]);
                                        c.g[RA][0] = sx(0x00381e8c);
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x90));
                                        Callee {
                                            addr: 0x00383a10,
                                            f: ee::s12::PS2GraphicsMan_ClipLineSegment,
                                        }
                                        .call(c, 0x00381e8c)?;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[A1][0] = c.g[S1][0];
                                        if t {
                                            break 'b_381eb0;
                                        } else {
                                            c.cycles += 7;
                                            c.g[A2][0] = c.g[S2][0];
                                            c.g[RA][0] = sx(0x00381ea0);
                                            c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                                            Callee {
                                                addr: 0x003850a8,
                                                f: ee::s12::LineStrip_Begin,
                                            }
                                            .call(c, 0x00381ea0)?;
                                            c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                                            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                                            c.g[RA][0] = sx(0x00381eb0);
                                            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                                            Callee {
                                                addr: 0x00384fd0,
                                                f: ee::s12::LineStrip_AddVertex,
                                            }
                                            .call(c, 0x00381eb0)?;
                                            break 'b_381eb0;
                                        }
                                    }
                                }
                            }
                        }
                        c.cycles += 1;
                        c.lq(3, (c.g[SP][0] as u32).wrapping_add(0x30));
                        break 'b_381eb4;
                    }
                    c.cycles += 7;
                    c.g[S1][0] = c.g[S7][0];
                    c.g[T1][0] = c.g[S3][0];
                    c.sq(3, c.g[SP][0] as u32);
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = c.g[S6][0];
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00381b40);
                        }
                        continue 'l_381b40;
                    } else {
                        break 'b_381ed0;
                    }
                }
            }
        }
        c.cycles += 15;
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = sx(0x00381edc);
        c.g[A1][0] = 0x2;
        Callee {
            addr: 0x00384e50,
            f: ee::s12::LineStrip_Finish,
        }
        .call(c, 0x00381edc)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xf0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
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
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::feasyncfile::tests::globals_4 as globals;

    pub(crate) use crate::game::fe::feasyncfile::tests::slot_2;

    pub(crate) use crate::game::fe::feasyncfile::tests::w_3 as w_2;

    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ2;

    pub(crate) use crate::game::fe::feasyncfile::tests::VT;

    pub(crate) use crate::game::wscript::wscriptman::tests::clear_3 as clear;

    use ssx3_ee as ee;

    pub(crate) const SEEDS: u32 = 250;

    pub(crate) fn f(x: f32) -> u32 {
        x.to_bits()
    }

    /// A float in [lo, hi).
    pub(crate) fn uf(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)
    }

    /// Scrambled registers and the game's gp.
    pub(crate) fn base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    pub(crate) fn put_vec3(c: &mut Cpu, r: &mut Rng, at: u32, lo: f32, hi: f32) {
        for k in 0..3 {
            c.bus.write32(at + 4 * k, f(uf(r, lo, hi)));
        }
    }

    pub(crate) fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    #[test]
    fn irradiance_add_dynamic_light_matches() {
        check(
            ee::s12::f_0038a6a8__generated,
            irradiance_add_dynamic_light,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x38a6, 0);
                put_words(
                    c,
                    IR_TABLE_OUTER,
                    &[
                        0x0038_a834,
                        0x0038_a848,
                        0x0038_a850,
                        0x0038_a868,
                        0x0038_a884,
                    ],
                );
                put_words(
                    c,
                    IR_TABLE_INNER,
                    &[
                        0x0038_a948,
                        0x0038_a95c,
                        0x0038_a970,
                        0x0038_a988,
                        0x0038_a9a4,
                    ],
                );
                let (irr, pos, light) = (DATA, DATA + 0x400, DATA + 0x500);
                let kind = [1u32, 2, 0, 3, 1, 2][(seed % 6) as usize];
                c.bus.write32(light + 0x10, kind);
                put_vec3(c, &mut r, pos, -20.0, 20.0);
                put_vec3(c, &mut r, light, -20.0, 20.0);
                c.bus.write32(light + 0xc, f(1.0));
                fill(c, &mut r, irr, 0x40);
                c.bus.write32(light + 0x14, f(uf(&mut r, 0.0, 3.0)));
                c.bus.write32(light + 0x18, f(uf(&mut r, -1.0, 1.0)));
                c.bus.write32(light + 0x1c, f(uf(&mut r, 0.0, 2.0)));
                put_vec3(c, &mut r, light + 0x20, 0.0, 1.0);
                put_vec3(c, &mut r, light + 0x2c, -1.0, 1.0);
                fill(c, &mut r, light + 0x38, 8);
                for k in 0..8 {
                    c.bus
                        .write32(light + 0x40 + 4 * k, f(uf(&mut r, -30.0, 30.0)));
                }
                let outer = uf(&mut r, 0.0, 10.0);
                c.bus.write32(light + 0x60, f(outer));
                c.bus
                    .write32(light + 0x5c, f(outer + uf(&mut r, 0.0, 30.0)));
                c.bus.write8(light + 0x64, (r.next_u32() % 5) as u8);
                let exponent = match seed % 5 {
                    0 => (r.next_u32() % 5) as u8,
                    1 => (r.next_u32() % 4) as u8,
                    2 => 5 + (r.next_u32() % 6) as u8,
                    3 => (0u8).wrapping_sub(1 + (r.next_u32() % 4) as u8),
                    _ => (r.next_u32() % 3) as u8,
                };
                c.bus.write8(light + 0x65, exponent);
                for off in [0x26e4, 0x26e0, 0x26dc, 0x26d8, 0x26d4, 0x26d0] {
                    c.bus.write32(gp_at(-off), f(uf(&mut r, 0.0, 1.0)));
                }
                c.g[A0][0] = sx(irr);
                c.g[A1][0] = sx(pos);
                c.g[A2][0] = sx(light);
            },
        );
    }

    // PS2GraphicsMan_CullAgainstLights ------------------------------------

    // ------------------------------------------------------------------
    // Graphics / UI.

    // -----------------------------------------------------------------------
    // 0x37c7c0 PS2GraphicsMan_ResetTextureSlots.

    // -----------------------------------------------------------------------
    // 0x389118 PS2GraphicsMan_RemoveInterruptHandlers.

    // ------------------------------------------------------------- emitters

    pub(crate) const SEEDS_7: u32 = 100;

    /// Scrambled state, fake hooks, a zeroed BELibrary dummy at `gp-0x1f04`.
    pub(crate) fn common(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        clear(c, DATA + 0xb000, 0x100);
        c.bus.write32(gp_at(-0x1f04), DATA + 0xb000);
        r
    }

    /// A vtable_2 whose chosen slots are `{delta, FAKE+k}` entries.
    pub(crate) fn vtable_2(c: &mut Cpu, at: u32, slots: &[(u32, i16, u32)]) {
        for &(off, delta, target) in slots {
            c.bus.write16(at + off, delta as u16);
            c.bus.write32(at + off + 4, target);
        }
    }

    // -------------------------------------------------- graphics manager

    #[test]
    fn dynamic_emitter_load_matches() {
        check(
            ee::s12::f_00371318__generated,
            dynamic_emitter_load,
            30,
            &|c, seed| {
                fakes::machine(c, seed, 0x371318, 0);
                globals(c);
                c.g[A0][0] = OBJ as u64;
                c.g[A1][0] = OBJ2 as u64;
                w_2(c, OBJ2, VT);
                slot_2(c, VT, 0x10, 0, fakes::FAKE);
                w_2(c, OBJ2 + 0x100, seed);
            },
        );
    }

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

    /// Gate for the [`ps2_graphics_man_draw_shadow_mesh_pass`] fixture: the
    /// real `EmitShadowStrips` builds packets, so the test fakes it (it has
    /// an override slot) and checks the walker's register setup and loop.
    pub(crate) const SHADOW_CTRL: u32 = DATA + 0x30_0000;

    pub(crate) const SHADOW_MAGIC: u32 = 0x0c13_7001;

    pub(crate) static SHADOW_PREV: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn fake_emit_shadow_strips(c: &mut Cpu) {
        if c.bus.read32(SHADOW_CTRL) != SHADOW_MAGIC {
            return fakes::fall_back(c, &SHADOW_PREV, ee::s12::f_00387ec0__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn shadow_hook() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00387EC0),
            fake_emit_shadow_strips,
            &SHADOW_PREV,
        );
    }

    /// Gates for the [`ps2_graphics_man_emit_model_header`] fixture: both
    /// callees build packets, so both are faked (each has an override slot).
    pub(crate) const MODEL_CTRL: u32 = DATA + 0x31_0000;

    pub(crate) const MODEL_MAGIC: u32 = 0x0c13_7002;

    pub(crate) static MODEL_PREV_MATRIX: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static MODEL_PREV_LIGHTING: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn fake_emit_model_matrix2(c: &mut Cpu) {
        if c.bus.read32(MODEL_CTRL) != MODEL_MAGIC {
            return fakes::fall_back(c, &MODEL_PREV_MATRIX, ee::s12::f_0037e040__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn fake_emit_model_lighting(c: &mut Cpu) {
        if c.bus.read32(MODEL_CTRL) != MODEL_MAGIC {
            return fakes::fall_back(c, &MODEL_PREV_LIGHTING, ee::s12::f_0037e098__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn model_hook() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0037E040),
            fake_emit_model_matrix2,
            &MODEL_PREV_MATRIX,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0037E098),
            fake_emit_model_lighting,
            &MODEL_PREV_LIGHTING,
        );
    }

    /// Model header at `MODEL_OUT`: `T0` from `seed % 2` (skip vs call the
    /// matrix block), `T2` low bit from `seed / 2 % 2` (skip vs call the
    /// lighting block); matrices and packet words non-zero. The header's
    /// output pointer aims at `MODEL_SCRATCH` (mapped, prefilled
    /// non-zero) so the packet words are checked; the old unmapped
    /// pointer dropped every packet write into the IO void.
    pub(crate) const MODEL_OUT: u32 = DATA + 0x1234;

    pub(crate) const MODEL_MAT: u32 = DATA + 0x20_0000;

    pub(crate) const MODEL_SCRATCH: u32 = DATA + 0x23_0000;

    pub(crate) fn model_header_setup(c: &mut Cpu, seed: u32) {
        use crate::difftest::scramble;
        let mut r = machine(c, seed, 0x37_e120, 0);
        scramble(c, &mut r);
        c.bus.write32(MODEL_CTRL, MODEL_MAGIC);
        c.pc = 0x0037_e120;
        for i in 0..16u32 {
            c.bus.write32(
                MODEL_MAT + 4 * i,
                0x01020304u32.wrapping_add(i).wrapping_add(seed),
            );
        }
        for i in 0..8u32 {
            c.bus
                .write32(MODEL_OUT + 4 * i, 0x11121314u32.wrapping_add(i));
        }
        // The packet's output pointer: mapped scratch, prefilled non-zero
        // so each header word written (`| 0x6`, the `A3` chain,
        // `S1 << 32`) is observed in RAM.
        c.bus.write32(MODEL_OUT, MODEL_SCRATCH);
        for i in 0..0x20u32 {
            c.bus
                .write32(MODEL_SCRATCH + 4 * i, 0x1a2b_3c4du32.wrapping_add(i));
        }
        fill(c, &mut r, MODEL_OUT + 0x20, 0x20);
        c.g[A1][0] = sx(MODEL_MAT);
        c.g[A2][0] = (seed as u64).wrapping_mul(0x9e37) | 0x1000;
        c.g[T0][0] = if seed % 2 == 0 { 0 } else { sx(MODEL_MAT) };
        c.g[T1][0] = (seed as u64).wrapping_mul(0x51f3) | 0x2000;
        c.g[T2][0] = if seed / 2 % 2 == 0 { 0 } else { 1 };
        c.g[T3][0] = sx(MODEL_OUT);
        c.g[A0][0] = sx(DATA + 0x21_0000);
        fill(c, &mut r, DATA + 0x21_0000, 0x10);
    }

    /// Matrix block taken when `seed % 2 == 1`, lighting when
    /// `seed / 2 % 2 == 1`.
    #[test]
    fn ps2_graphics_man_emit_model_header_matches() {
        model_hook();
        shadow_hook();
        check(
            ee::s12::f_0037e120__generated,
            ps2_graphics_man_emit_model_header,
            120,
            &|c, seed| {
                model_header_setup(c, seed);
            },
        );
    }

    use crate::difftest::fakes::check_reaching;

    pub(crate) use crate::game::render::graphicsman::tests::oc1483_common;
    pub(crate) use crate::game::render::graphicsman::tests::oc1483_w;

    pub(crate) use crate::game::render::graphicsman::tests::OC1483_GM;

    pub(crate) use crate::game::ui::uivector::tests::oc1477_paths;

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

    pub(crate) const OC1477_CTRL: u32 = DATA + 0xb_0000;

    pub(crate) const OC1477_MAGIC: u32 = 0x1477_0037;

    pub(crate) const GM: u32 = DATA + 0x1_0000;

    pub(crate) const VT_2: u32 = DATA + 0x1_7000;

    pub(crate) const ST: u32 = DATA + 0x1_8000;

    pub(crate) const WORK: u32 = DATA + 0x1_9000;

    pub(crate) const INST: u32 = DATA + 0x1_a000;

    pub(crate) const MODEL: u32 = DATA + 0x1_b000;

    pub(crate) const BOXES: u32 = DATA + 0x1_c000;

    pub(crate) const SUBS_2: u32 = DATA + 0x1_d000;

    pub(crate) const MESH_ARR: u32 = DATA + 0x1_e000;

    pub(crate) const MESHES: u32 = DATA + 0x1_f000;

    pub(crate) const TEX_2: u32 = DATA + 0x2_0000;

    pub(crate) const MATS: u32 = DATA + 0x2_1000;

    pub(crate) const WORLD: u32 = DATA + 0x2_2000;

    pub(crate) const NODEM: u32 = DATA + 0x2_3000;

    pub(crate) const MATRIX2: u32 = DATA + 0x2_4000;

    pub(crate) const BOXM: u32 = DATA + 0x2_5000;

    pub(crate) const BUCKET: u32 = DATA + 0x2_6000;

    pub(crate) const PK: u32 = DATA + 0x3_0000;

    pub(crate) const DEFER: u32 = DATA + 0x4_0000;

    /// A gated fake of a real callee in an override slot: with the gate
    /// word in the machine's RAM set it logs the call like `fakes::fake`.
    macro_rules! oc1477_fake {
        ($name:ident, $prev:ident, $generated:path, $addr:expr, $post:expr) => {
            static $prev: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC1477_CTRL) != OC1477_MAGIC {
                    return fakes::fall_back(c, &$prev, $generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
                if c.pc == ra {
                    let post: fn(&mut Cpu) = $post;
                    post(c);
                }
            }
        };
    }

    pub(crate) fn oc1477_keep(_c: &mut Cpu) {}

    pub(crate) fn oc1477_bucket(c: &mut Cpu) {
        c.g[V0][0] = c.bus.read32(OC1477_CTRL + 8) as u64;
    }

    oc1477_fake!(
        oc1477_fake_update,
        OC1477_PREV_UPDATE,
        ee::s12::f_0037d968__generated,
        0x0037_d968,
        oc1477_keep
    );

    oc1477_fake!(
        oc1477_fake_emit,
        OC1477_PREV_EMIT,
        ee::s12::f_0037e120__generated,
        0x0037_e120,
        oc1477_keep
    );

    oc1477_fake!(
        oc1477_fake_sort_key,
        OC1477_PREV_SORT_KEY,
        ee::s12::f_00364240__generated,
        0x0036_4240,
        oc1477_keep
    );

    oc1477_fake!(
        oc1477_fake_append,
        OC1477_PREV_APPEND,
        ee::s12::f_00362978__generated,
        0x0036_2978,
        oc1477_keep
    );

    oc1477_fake!(
        oc1477_fake_find_bucket,
        OC1477_PREV_FIND_BUCKET,
        ee::s13::f_00395000__generated,
        0x0039_5000,
        oc1477_bucket
    );

    oc1477_fake!(
        oc1477_fake_light_cb,
        OC1477_PREV_LIGHT_CB,
        ee::s09::f_002f5148__generated,
        0x002f_5148,
        oc1477_keep
    );

    pub(crate) fn oc1477_install() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0037D968),
            oc1477_fake_update,
            &OC1477_PREV_UPDATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0037E120),
            oc1477_fake_emit,
            &OC1477_PREV_EMIT,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00364240),
            oc1477_fake_sort_key,
            &OC1477_PREV_SORT_KEY,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00362978),
            oc1477_fake_append,
            &OC1477_PREV_APPEND,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_00395000),
            oc1477_fake_find_bucket,
            &OC1477_PREV_FIND_BUCKET,
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002F5148),
            oc1477_fake_light_cb,
            &OC1477_PREV_LIGHT_CB,
        );
    }

    pub(crate) fn oc1477_floats(c: &mut Cpu, r: &mut crate::difftest::Rng, addr: u32, words: u32) {
        for i in 0..words {
            let v = r.f32(2.0);
            c.bus.write32(addr + 4 * i, v);
        }
    }

    /// One model drawn: the manager (`gm`), the model instance with its box
    /// tree, sub objects, strips and materials, and the draw state; the
    /// callees are fakes (vtable methods and gated slot fakes).
    pub(crate) fn oc1477_draw_setup(c: &mut Cpu, seed: u32) {
        oc1477_install();
        let mut r = fakes::machine(c, seed, 0x37e238, 36);
        let gp = GAME_GP;
        c.bus.write32(OC1477_CTRL, OC1477_MAGIC);
        c.bus
            .write32(OC1477_CTRL + 8, if seed % 3 == 0 { 0 } else { BUCKET });
        c.bus.write32(gp + 0x1400, 0);
        c.bus.write32(gp + 0x1404, (seed / 3) % 2);
        c.bus.write32(gp + 0x2a94, WORK);
        // Fake results: a clip test of 0 (hash pointer), 1, 2 or other.
        for i in 0..8u32 {
            let v = [0, 1, 2, 0, 0x100][(r.next_u32() % 5) as usize];
            c.bus.write32(fakes::LOG_RESULTS + 4 * i, v);
        }
        // gm: the view-matrices flag, the vtable, the draw state, the defer state.
        fill(c, &mut r, GM, 0x1b00);
        c.bus
            .write32(GM + 0x6b90, if seed % 5 == 0 { 0 } else { 1 });
        c.bus.write32(GM + 0x10d8, VT_2);
        c.bus.write32(GM + 0xe84, ST);
        c.bus.write32(GM + 0x18f0, DEFER);
        c.bus.write32(GM + 0x5a00, PK);
        for off in [0x2e8u32, 0x2f0, 0x118] {
            c.bus.write16(VT_2 + off, (r.next_u32() % 8 * 4) as u16);
        }
        for off in [0x2ecu32, 0x2f4, 0x11c] {
            c.bus.write32(VT_2 + off, fakes::FAKE);
        }
        fill(c, &mut r, ST, 0x40);
        fill(c, &mut r, WORK, 0x1d0);
        // The defer state: packet count, bucket pointers (or none), counters.
        c.bus.write32(
            DEFER,
            if seed % 4 == 0 {
                0xa28
            } else {
                r.next_u32() % 0x100
            },
        );
        for off in [0x57488u32, 0x5748c, 0x57490] {
            c.bus
                .write32(DEFER + off, if r.next_u32() % 4 == 0 { 0 } else { BUCKET });
        }
        c.bus.write32(DEFER + 0x57494, r.next_u32() % 4);
        c.bus.write32(DEFER + 0x67ca4, r.next_u32() % 4);
        c.bus.write32(DEFER + 0x69cc0, r.next_u32());
        c.bus.write32(DEFER + 0x69cc4, r.next_u32());
        fill(c, &mut r, BUCKET, 16);
        // The instance and its model.
        fill(c, &mut r, INST, 0x40);
        oc1477_floats(c, &mut r, INST + 0x60, 6);
        oc1477_floats(c, &mut r, INST + 0x84, 1);
        let flags = [0u32, 0x4000, 0, 0x8][(seed / 7 % 4) as usize];
        c.bus.write32(INST + 8, flags);
        c.bus.write32(INST + 0x80, MODEL);
        c.bus.write32(INST + 0x98, r.next_u32());
        c.bus.write16(INST + 0x92, (r.next_u32() & 1) as u16);
        let boxes = [0u32, 1, 2, 3, 1, 2][(r.next_u32() % 6) as usize];
        c.bus.write32(MODEL + 4, boxes);
        c.bus.write32(MODEL + 8, BOXES);
        let mflags = [0u32, 2, 8, 10][(seed / 11 % 4) as usize];
        c.bus.write32(MODEL + 0x10, mflags);
        c.bus.write32(MODEL + 0x24, r.next_u32());
        oc1477_floats(c, &mut r, MODEL + 0x18, 3);
        let fast = boxes == 1 && seed % 9 == 0;
        for i in 0..4u32 {
            let b = BOXES + 0x10 * i;
            let parent = if i == 0 || r.next_u32() % 2 == 0 {
                u32::MAX
            } else {
                r.next_u32() % i
            };
            c.bus.write32(b, parent);
            let sub = if r.next_u32() % 5 == 0 {
                0
            } else {
                SUBS_2 + 0x40 * i
            };
            c.bus.write32(b + 4, sub);
            c.bus.write32(b + 8, r.next_u32());
            let m = if fast && i == 0 {
                0x004f_f1a0
            } else {
                BOXM + 0x40 * i
            };
            c.bus.write32(b + 0xc, m);
            oc1477_floats(c, &mut r, BOXM + 0x40 * i, 16);
            // The sub object: two vectors, the strip count and strips.
            let s = SUBS_2 + 0x40 * i;
            oc1477_floats(c, &mut r, s, 6);
            c.bus.write32(s + 0x18, r.next_u32());
            c.bus.write32(s + 0x1c, r.next_u32() % 3);
            c.bus.write32(s + 0x20, MESH_ARR + 0x10 * i);
            for k in 0..3u32 {
                let mesh = MESHES + 0x40 * i + 0x10 * k;
                c.bus.write32(MESH_ARR + 0x10 * i + 4 * k, mesh);
                c.bus.write16(mesh, (r.next_u32() % 4) as u16);
                c.bus.write16(mesh + 2, (r.next_u32() & 0xc) as u16);
                c.bus.write32(mesh + 4, r.next_u32() % 0x100);
            }
        }
        // Texture table and materials.
        let blend = [0u32, 0x80000, 0x100000, 0x180000];
        let kind = [
            0u32, 0x20000, 0x40000, 0x60000, 0x200000, 0x220000, 0x260000, 0x600000, 0x620000,
            0x660000, 0x240000,
        ];
        for k in 0..4u32 {
            c.bus.write32(TEX_2 + 4 + 4 * k, MATS + 0x20 * k);
            fill(c, &mut r, MATS + 0x20 * k, 8);
            let f = kind[(r.next_u32() % 11) as usize]
                | blend[(r.next_u32() % 4) as usize]
                | (r.next_u32() & 0x1_ffff & !0x1_8000);
            c.bus.write32(MATS + 0x20 * k + 0xc, f);
        }
        oc1477_floats(c, &mut r, WORLD, 16);
        oc1477_floats(c, &mut r, NODEM, 64);
        let alpha = [
            1.0f32.to_bits(),
            1.0f32.to_bits(),
            0.5f32.to_bits(),
            0.0f32.to_bits(),
        ][(seed / 2 % 4) as usize];
        c.f[12] = alpha;
        let t2 = [0u32, 0x400, 0x800, 0x1020, 1, 0x1400, 0x20, 0x1c00][(r.next_u32() % 8) as usize];
        c.g[A0][0] = GM as u64;
        c.g[A1][0] = INST as u64;
        c.g[A2][0] = TEX_2 as u64;
        c.g[A3][0] = WORLD as u64;
        c.g[T0][0] = if seed % 2 == 0 { 0 } else { NODEM as u64 };
        c.g[T1][0] = MATRIX2 as u64;
        c.g[T2][0] = t2 as u64;
        c.pc = 0x0037_e238;
    }

    /// `PS2GraphicsMan_v95`: one to three boxes of strips, blend and material
    /// kinds, node matrices or not, light flag, the early outs, the 1.0 alpha
    /// defer path (found or new bucket) and the alpha-blended packets; calls
    /// unwinding at chosen indices.
    #[test]
    fn ps2_graphics_man_v95_matches() {
        check(
            ee::s12::f_0037e238__generated,
            ps2_graphics_man_v95,
            240,
            &oc1477_draw_setup,
        );
        assert!(
            oc1477_paths(ee::s12::f_0037e238__generated, 240, &oc1477_draw_setup) >= 20,
            "fixture reaches too few paths"
        );
    }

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

    /// `PS2GraphicsMan_DrawLineStrip` (project and clip-code each vertex, feed
    /// the real strip builder, clip crossing segments) against the generated body.
    #[test]
    fn ps2_graphics_man_v73_matches() {
        check(
            ee::s12::f_00381ad0__generated,
            ps2_graphics_man_v73,
            300,
            &oc1481_strip_setup,
        );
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

    /// `cPS2GridMesh_Draw` (buffer flip, view update, scaled matrix, stream
    /// block with its header and DMA tag, ring entry) against the generated
    /// body, with the three sprite-stream callees faked (call logs compare all
    /// registers; some seeds unwind inside a call).
    #[test]
    fn cps2_grid_mesh_draw_matches() {
        fakes::covered(
            ee::s12::f_00385c10__generated,
            cps2_grid_mesh_draw,
            240,
            &oc1481_grid_setup,
        );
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
