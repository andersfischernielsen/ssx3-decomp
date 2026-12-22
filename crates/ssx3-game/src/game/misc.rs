//! `src/misc.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::addu;
use crate::abi::r32;
use crate::abi::reg;
use crate::abi::ret;
use crate::abi::set_reg;
use crate::call;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::returned;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::call::VSlot;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::splashmanager::oc230_gp;

pub(crate) use crate::game::intersect::aifwddiff::oc230_add;
pub(crate) use crate::game::intersect::aifwddiff::oc230_at;
pub(crate) use crate::game::intersect::aifwddiff::oc230_sll;

pub(crate) use crate::game::visualfx::lensfx::at;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_4db8,
        lens_fx_update_sun_position,
        "LensFX_UpdateSunPosition",
    ),
    (0x0021_d1a0, hud_draw_meter_bar, "HUD_DrawMeterBar"),
    (0x0022_00c0, hud_draw_speedometer, "HUD_DrawSpeedometer"),
    (0x003e_12e0, stream_file_get_chunk, "StreamFile_GetChunk"),
    (
        0x0010_b0e8,
        computer_actor_rider_update_spin_plan,
        "ComputerActorRider_UpdateSpinPlan",
    ),
    (
        0x0010_bb18,
        computer_actor_rider_find_speed_marker,
        "ComputerActorRider_FindSpeedMarker",
    ),
    (0x0040_d588, tanf, "tanf"),
    (
        0x0010_0f88,
        computer_actor_rider_cruise_chase_rider,
        "ComputerActorRider_CruiseChaseRider",
    ),
    (
        0x0010_bbf8,
        computer_actor_rider_find_board_press_marker,
        "ComputerActorRider_FindBoardPressMarker",
    ),
    (
        0x0030_19c8,
        wscript_fn_get_object_slot32,
        "WScriptFn_GetObjectSlot32",
    ),
    (0x0040_d758, expf, "expf"),
    (0x0010_86b8, rider_probe_rail, "Rider_ProbeRail"),
    (
        0x003e_13e8,
        stream_file_release_chunk,
        "StreamFile_ReleaseChunk",
    ),
    (
        0x0010_09e0,
        computer_actor_rider_cruise_approach_jump,
        "ComputerActorRider_CruiseApproachJump",
    ),
    (
        0x0010_b590,
        computer_actor_rider_think_natural_air,
        "ComputerActorRider_ThinkNaturalAir",
    ),
    (
        0x003e_0c88,
        stream_file_queue_range,
        "StreamFile_QueueRange",
    ),
    (
        0x003e_14c8,
        stream_file_get_channel_bytes,
        "StreamFile_GetChannelBytes",
    ),
    (0x003e_1530, stream_file_is_idle, "StreamFile_IsIdle"),
    (0x003e_6070, ea_debug_message, "EA_DebugMessage"),
    (0x003e_60e8, ea_fatal_error, "EA_FatalError"),
    (0x002d_25a0, serialize_read_vec3, "Serialize_ReadVec3"),
    (0x002d_26f8, serialize_read_quat, "Serialize_ReadQuat"),
    (0x002d_27b0, serialize_read_string, "Serialize_ReadString"),
    (0x003a_39dc, store_f1_tail_003a39e0, "f_003A39DC"),
];

// ---------------------------------------------------------------------------
// Misc newlib: allocator glue and the cache-range loops.

pub(crate) const MALLOC_R: Callee = Callee {
    addr: 0x0041_dbf8,
    f: ssx3_ee::s15::f_0041dbf8,
};

pub(crate) const MEMSET: Callee = Callee {
    addr: 0x0041_6210,
    f: ssx3_ee::s15::f_00416210,
};

/// `struct glue *_sfmoreglue(struct _reent *r, int n)` (0x41ff98): allocate
/// `n * 0x58 + 0xc` for a `FILE` glue record and zero its data area.
pub fn sfmoreglue(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = 0x58;
        frame.save(c, S1, 0x20);
        frame.save(c, S2, 0x10);
        c.g[S1][0] = c.g[A1][0];
        c.mult(0, S2, S1, V0); // s2 = n * 0x58, LO/HI
        frame.save(c, S0, 0x30);
        frame.save_ra(c, 0);
        c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xc));
        MALLOC_R.call(c, 0x0041_ffc0)?;
        c.g[S0][0] = c.g[V0][0];
        let null = c.g[S0][0] == 0;
        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
        if null {
            c.cycles += 1;
            c.g[V0][0] = 0;
        } else {
            c.cycles += 9;
            Addr(c.g[S0][0] as u32).off(0x4).sw(c, c.g[S1][0]);
            Addr(c.g[S0][0] as u32).sw(c, 0);
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = c.g[S2][0];
            Addr(c.g[S0][0] as u32).off(0x8).sw(c, c.g[V0][0]);
            c.g[A1][0] = 0;
            MEMSET.call(c, 0x0041_ffe8)?;
            c.g[V0][0] = c.g[S0][0];
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

pub(crate) mod meter_bar {

    /// `float pos[2]` (HUD_GetElemPos).
    pub const POS: u32 = 0x00;

    /// `float x, y`: the aligned screen position. `y` walks up the bar as
    /// the full bar is drawn.
    pub const X: u32 = 0x10;

    pub const Y: u32 = 0x14;

    /// `float w, h` (HUD_GetElemSize, then scaled).
    pub const W: u32 = 0x20;

    pub const H: u32 = 0x24;

    /// `float sx, sy` (HUD_GetElemScale, then scaled; `sy` also by the
    /// segment scale: one segment is `23 * sy` high, the top cap `31 * sy`).
    pub const SCALE: u32 = 0x30;

    pub const SY: u32 = 0x34;

    /// `float {1, 1}`: the scale passed to HUD_AlignElemPos.
    pub const UNIT_SCALE: u32 = 0x40;

    /// The quad: four 0x30-byte vertices.
    pub const QUAD: u32 = 0x50;

    pub const VERTEX: u32 = 0x30;

    /// Vertex fields: texture `u, v`, `z = 1`, the colour as four ints,
    /// screen `x, y`, `0`, `1`.
    pub const V_U: u32 = 0x00;

    pub const V_V: u32 = 0x04;

    pub const V_Z: u32 = 0x08;

    pub const V_COLOR: u32 = 0x10;

    pub const V_X: u32 = 0x20;

    pub const V_Y: u32 = 0x24;

    pub const V_ZERO: u32 = 0x28;

    pub const V_ONE: u32 = 0x2c;

    /// HUD sprite fields: texture id (`lw`, stored as a short into the
    /// render state), v of the top edge, u left, u right, v of the bottom.
    pub const TEX_ID: u32 = 0x00;

    pub const TEX_V0: u32 = 0x0c;

    pub const TEX_U0: u32 = 0x10;

    pub const TEX_U1: u32 = 0x14;

    pub const TEX_V1: u32 = 0x18;

    /// The sprite table of the HUD object: 12 bytes per meter style
    /// (`top cap, segment, bottom cap` pointers).
    pub const SPRITES: u32 = 0x4fc;

    /// Renderer (`gp-0x854`) fields: the current render-state record and the
    /// vptr; render-state fields: blend bits (5..9 of word 2), texture id.
    pub const RENDERER: u32 = 0x854;

    pub const STATE_TOP: u32 = 0xe84;

    pub const VPTR: u32 = 0x10d8;

    pub const STATE_FLAGS: u32 = 0x08;

    pub const STATE_TEX: u32 = 0x10;

    /// Renderer method `DrawPrims(count, verts, 0)`.
    pub const DRAW_PRIMS: u32 = 0x238;

    /// Layout element fields: horizontal / vertical alignment and the blend
    /// mode byte.
    pub const ELEM_HALIGN: u32 = 0x20;

    pub const ELEM_VALIGN: u32 = 0x21;

    pub const ELEM_BLEND: u32 = 0x22;

    /// Segment and top cap heights in layout pixels.
    pub const SEGMENT_H: u32 = 0x41b8_0000;
    // 23.0
    pub const TOP_CAP_H: u32 = 0x41f8_0000;
}

/// `f[n]` as an FPU float.
#[inline(always)]
pub(crate) fn mb_f(c: &Cpu, n: usize) -> crate::ps2f::FpuF32 {
    crate::ps2f::FpuF32(c.f[n])
}

/// `f[n] = v`.
#[inline(always)]
pub(crate) fn mb_set(c: &mut Cpu, n: usize, v: crate::ps2f::FpuF32) {
    c.f[n] = v.0;
}

/// `lwc1` from the frame.
#[inline(always)]
pub(crate) fn mb_ld(c: &mut Cpu, off: u32) -> crate::ps2f::FpuF32 {
    crate::guest::Addr(sp(c).wrapping_add(off)).read_fpu(c)
}

/// `swc1` to the frame.
#[inline(always)]
pub(crate) fn mb_st(c: &mut Cpu, off: u32, v: crate::ps2f::FpuF32) {
    crate::guest::Addr(sp(c).wrapping_add(off)).write_fpu(c, v)
}

/// `lwc1` of a sprite field.
#[inline(always)]
pub(crate) fn mb_tex(c: &mut Cpu, tex: u64, off: u32) -> crate::ps2f::FpuF32 {
    crate::guest::Addr((tex as u32).wrapping_add(off)).read_fpu(c)
}

/// The renderer (`lw gp-0x854`).
#[inline(always)]
pub(crate) fn mb_renderer(c: &mut Cpu) -> u64 {
    crate::guest::Addr(r32(c, GP).wrapping_sub(meter_bar::RENDERER)).lw(c)
}

/// The quad's texture coordinates from sprite `tex`, the top edge at
/// `v_top` (the sprite's v0, or clipped). Leaves `f0 = v1`, `f1 = u1`, as
/// the original's alternating loads do.
pub(crate) fn mb_put_uvs(c: &mut Cpu, tex: u64, v_top: crate::ps2f::FpuF32) {
    use meter_bar::*;
    let u0 = mb_tex(c, tex, TEX_U0);
    let u1 = mb_tex(c, tex, TEX_U1);
    let v1 = mb_tex(c, tex, TEX_V1);
    for (i, u, v) in [(0, u0, v_top), (1, u1, v_top), (2, u0, v1), (3, u1, v1)] {
        mb_st(c, QUAD + VERTEX * i + V_U, u);
        mb_st(c, QUAD + VERTEX * i + V_V, v);
    }
    mb_set(c, 0, v1);
    mb_set(c, 1, u1);
}

/// The quad's screen corners: `(x0, top)`, `(x1, top)`, `(x0, bottom)`,
/// `(x1, bottom)`.
pub(crate) fn mb_put_xy(
    c: &mut Cpu,
    x0: crate::ps2f::FpuF32,
    x1: crate::ps2f::FpuF32,
    top: crate::ps2f::FpuF32,
    bottom: crate::ps2f::FpuF32,
) {
    use meter_bar::*;
    for (i, x, y) in [(0, x0, top), (1, x1, top), (2, x0, bottom), (3, x1, bottom)] {
        mb_st(c, QUAD + VERTEX * i + V_X, x);
        mb_st(c, QUAD + VERTEX * i + V_Y, y);
    }
}

/// Bind sprite `tex`'s texture: `sh id, state+0x10`. The registers the
/// original uses differ per block: the caller names them (`state_reg` holds
/// the render-state record, `id_reg` the id).
pub(crate) fn mb_bind(c: &mut Cpu, renderer: u64, tex: u64, state_reg: usize, id_reg: usize) {
    use meter_bar::*;
    let id = crate::guest::Addr((tex as u32).wrapping_add(TEX_ID)).lw(c);
    c.g[id_reg][0] = id;
    let state = crate::guest::Addr((renderer as u32).wrapping_add(STATE_TOP)).lw(c);
    c.g[state_reg][0] = state;
    crate::guest::Addr((state as u32).wrapping_add(STATE_TEX)).sh(c, id);
}

/// `renderer->DrawPrims(4, quad, 0)` returning to `ret` (t0 = renderer,
/// v0 = vptr, v1 = method, a0 = adjusted this).
pub(crate) fn mb_draw_quad(c: &mut Cpu, ret_to: u32) -> crate::call::Flow {
    use meter_bar::*;
    c.g[A1][0] = 4;
    c.g[A2][0] = c.g[S3][0];
    c.g[A3][0] = 0;
    let renderer = mb_renderer(c);
    c.g[T0][0] = renderer;
    let vt = crate::guest::Addr((renderer as u32).wrapping_add(VPTR)).lw(c);
    c.g[V0][0] = vt;
    let m = crate::call::VSlot::read(c, vt, DRAW_PRIMS);
    c.g[V1][0] = m.func;
    c.g[A0][0] = m.this(renderer);
    call_ptr(c, m.func as u32, ret_to)
}

/// The partial bar's clipped cap: when the cap's top `top` (f`top_reg`)
/// reaches above the fill line (f21), its top edge moves down to the fill
/// line and its top `v` (f2) moves proportionally: `v0 + (v1 - v0) *
/// (fill - top) / height` (f3 = cap height).
pub(crate) fn mb_clip_cap(c: &mut Cpu, tex: u64, top_reg: usize) {
    use meter_bar::*;
    c.cycles += 7;
    let v1 = mb_tex(c, tex, TEX_V1);
    let fill = mb_f(c, 21);
    let cut = fill - mb_f(c, top_reg);
    mb_set(c, 1, cut);
    mb_set(c, top_reg, fill);
    let dv = ((v1 - mb_f(c, 2)) * cut).div(mb_f(c, 3));
    mb_set(c, 0, dv);
    mb_set(c, 2, mb_f(c, 2) + dv);
}

/// A partial bar's cap from sprite `tex` (in a0's block): v top in f2,
/// screen top in f`top_reg`, bottom in f4. 39 or 37 cycles are charged by
/// the caller.
pub(crate) fn mb_draw_partial_cap(
    c: &mut Cpu,
    tex: u64,
    top_reg: usize,
    ret_to: u32,
) -> crate::call::Flow {
    use meter_bar::*;
    let renderer = c.g[V1][0];
    mb_bind(c, renderer, tex, V0, A0);
    let x = mb_ld(c, X);
    let v_top = mb_f(c, 2);
    mb_put_uvs(c, tex, v_top);
    mb_set(c, 3, x);
    let x1 = x + mb_ld(c, W);
    mb_set(c, 2, x1);
    let (top, bottom) = (mb_f(c, top_reg), mb_f(c, 4));
    mb_put_xy(c, x, x1, top, bottom);
    mb_draw_quad(c, ret_to)
}

/// `void HUD_DrawMeterBar(HUDState* hud (a0), HUDElem* elems (a1), s8 elem
/// (a2), int style (a3), const MeterSeg* seg (t0: {float scale; int
/// count}), const float colour[4] (t1), int flags (t2), float rect_out[4]
/// or null (t3), float fill (f12), float sx (f13), float sy (f14))`
/// (0x21d1a0): draws a vertical meter (the boost bar) at a HUD layout
/// element. The element's position, size and scale (sy also times
/// `seg->scale`) are aligned on screen; the colour (times 128, as ints)
/// goes into the four vertices and the element's blend byte into the
/// render state. A full bar (`fill == 1`) is drawn bottom to top: the
/// bottom cap (sprite 2, 23 units high, its bottom at the element's
/// bottom), `count` segments (sprite 1, 23 units each) and the top cap
/// (sprite 0, 31 units). A partial bar fills from the bottom up to
/// `y + h * (1 - fill)`: the same pieces, the one that crosses the fill line
/// clipped (its top edge and top `v` moved down) and the drawing stopped
/// there. The drawn rectangle goes to `rect_out` when given. Frame 0x1c0
/// (s0-s7, f20-f22).
pub fn hud_draw_meter_bar(c: &mut Cpu) {
    use crate::ps2f::FpuF32;
    use meter_bar::*;
    guest(c, |c| {
        c.cycles += 82;
        let frame = Frame::open(c, 0x1c0);
        for (reg, off) in [
            (S0, 0x190),
            (S1, 0x180),
            (S2, 0x170),
            (S3, 0x160),
            (S4, 0x150),
            (S5, 0x140),
            (S6, 0x130),
            (S7, 0x120),
        ] {
            frame.save(c, reg, off);
        }
        frame.save_ra(c, 0x110);
        for (f, off) in [(22, 0x1b0), (21, 0x1a8), (20, 0x1a0)] {
            frame.save_fpr(c, f, off);
        }
        // The element (elems + elem * 0x24) and the style's sprite triple
        // (hud + 0x4fc + style * 12).
        c.g[V0][0] = 0xc;
        c.mult(0, A3, A3, V0);
        c.g[S0][0] = c.g[A2][0] as u8 as i8 as i64 as u64;
        c.g[V0][0] = 0x24;
        c.mult(0, V1, S0, V0);
        c.g[A3][0] = sx(r32(c, A3).wrapping_add(SPRITES));
        c.g[S2][0] = c.g[A0][0];
        c.g[S3][0] = c.g[T2][0];
        c.g[S0][0] = sx(r32(c, V1).wrapping_add(r32(c, A1)));
        c.g[S6][0] = c.g[T0][0];
        c.g[S7][0] = sx(r32(c, S2).wrapping_add(r32(c, A3)));
        c.g[S5][0] = c.g[T1][0];
        c.g[S4][0] = c.g[T3][0];
        c.f[22] = c.f[12];
        c.f[21] = c.f[14];
        c.f[20] = c.f[13];
        let elem = r32(c, S0);
        let sprites = r32(c, S7);
        let seg = r32(c, S6);
        let colour = r32(c, S5);
        let rect_out = c.g[S4][0];

        // HUD_GetElemPos(elem, pos); HUD_GetElemSize(elem, size, null);
        // HUD_GetElemScale(elem, scale).
        c.g[A1][0] = sx(sp(c).wrapping_add(POS));
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x001e_91f8, 0x0021_d224)?;
        c.g[S1][0] = sx(sp(c).wrapping_add(W));
        c.g[A2][0] = 0;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S1][0];
        call_ptr(c, 0x001e_9220, 0x0021_d238)?;
        c.g[A1][0] = sx(sp(c).wrapping_add(SCALE));
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x001e_9290, 0x0021_d244)?;

        // Scale by (sx, sy) and the segment scale; align with scale {1, 1}.
        let scale_x = mb_ld(c, SCALE) * mb_f(c, 20);
        let scale_y = mb_ld(c, SY) * mb_f(c, 21);
        let seg_scale = crate::guest::Addr(seg).read_fpu(c);
        let w = mb_ld(c, W) * scale_x;
        let h = mb_ld(c, H) * scale_y;
        let sy = scale_y * seg_scale;
        mb_set(c, 2, scale_x);
        mb_set(c, 0, scale_y);
        mb_set(c, 1, sy);
        mb_set(c, 3, w);
        mb_set(c, 4, h);
        c.g[AT][0] = 0x3f80_0000;
        mb_set(c, 5, FpuF32::ONE);
        mb_st(c, SCALE, scale_x);
        mb_st(c, SY, sy);
        mb_st(c, W, w);
        mb_st(c, H, h);
        mb_st(c, UNIT_SCALE, FpuF32::ONE);
        mb_st(c, UNIT_SCALE + 4, FpuF32::ONE);
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = sx(sp(c).wrapping_add(X));
        c.g[A2][0] = sx(sp(c).wrapping_add(POS));
        c.g[A3][0] = c.g[S1][0];
        c.g[T0][0] = sx(sp(c).wrapping_add(UNIT_SCALE));
        c.g[T1][0] = crate::guest::Addr(elem.wrapping_add(ELEM_HALIGN)).lb(c);
        c.g[T2][0] = crate::guest::Addr(elem.wrapping_add(ELEM_VALIGN)).lb(c);
        c.g[T3][0] = c.g[S3][0];
        call_ptr(c, 0x001f_10f8, 0x0021_d2b0)?;

        // The element's blend byte into bits 5..9 of the render state.
        let renderer = mb_renderer(c);
        c.g[V0][0] = renderer;
        c.g[A1][0] = 0xffff_ffff_ffff_fc1f;
        let blend = crate::guest::Addr(elem.wrapping_add(ELEM_BLEND)).lb(c);
        c.g[S3][0] = sx(sp(c).wrapping_add(QUAD));
        let state = crate::guest::Addr((renderer as u32).wrapping_add(STATE_TOP)).lw(c);
        c.g[A0][0] = state;
        c.g[A3][0] = u64::MAX;
        c.g[V1][0] = sx((blend as u32) << 5) & 0x3e0;
        c.g[A2][0] = 3;
        let flags_at = crate::guest::Addr((state as u32).wrapping_add(STATE_FLAGS));
        let flags = (flags_at.lw(c) & c.g[A1][0]) | c.g[V1][0];
        c.g[V0][0] = flags;
        flags_at.sw(c, flags);

        // A countdown with no effect (a2 = 3 .. -1).
        loop {
            c.cycles += 7;
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
            c.g[A0][0] = sx(sp(c).wrapping_add(QUAD + V_X));
            if c.g[A2][0] != c.g[A3][0] {
                if event_due(c) {
                    deliver_event_here(c, 0x0021_d2e8);
                }
                continue;
            }
            break;
        }

        // The colour as ints (times 128): t1, a3, a2, a1 = c[2], c[0],
        // c[1], c[3].
        c.cycles += 23;
        c.g[AT][0] = 0x4300_0000;
        let k = FpuF32(0x4300_0000);
        let col = crate::guest::Addr(colour);
        let c2 = col.off(8).read_fpu(c) * k;
        let c3 = col.off(12).read_fpu(c) * k;
        let c0 = col.read_fpu(c) * k;
        let c1 = col.off(4).read_fpu(c) * k;
        mb_set(c, 2, c1);
        mb_set(c, 3, c0);
        mb_set(c, 4, c3);
        c.g[V1][0] = c.g[S3][0];
        c.g[T0][0] = sx(r32(c, S3).wrapping_add(4 * VERTEX));
        c.g[AT][0] = 0x3f80_0000;
        mb_set(c, 5, FpuF32::ONE);
        c.g[T1][0] = sx(c2.to_i32() as u32);
        c.g[A3][0] = sx(c0.to_i32() as u32);
        c.g[A2][0] = sx(c1.to_i32() as u32);
        c.f[1] = c1.to_i32() as u32;
        c.g[A1][0] = sx(c3.to_i32() as u32);
        c.f[0] = c3.to_i32() as u32;

        // The four vertices' constant fields.
        loop {
            c.cycles += 11;
            let v = crate::guest::Addr(r32(c, V1));
            v.off(V_COLOR + 0xc).sw(c, c.g[A3][0]);
            v.off(V_COLOR).sw(c, c.g[A2][0]);
            v.off(V_COLOR + 4).sw(c, c.g[T1][0]);
            v.off(V_COLOR + 8).sw(c, c.g[A1][0]);
            v.off(V_Z).write_fpu(c, mb_f(c, 5));
            let tail = crate::guest::Addr(r32(c, A0));
            tail.off(V_ZERO - V_X).sw(c, 0);
            tail.off(V_ONE - V_X).write_fpu(c, mb_f(c, 5));
            c.g[V1][0] = sx(r32(c, V1).wrapping_add(VERTEX));
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[T0][0] as i64)) as u64;
            c.g[A0][0] = sx(r32(c, A0).wrapping_add(VERTEX));
            if c.g[V0][0] != 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x0021_d360);
                }
                continue;
            }
            break;
        }

        c.cycles += 6;
        c.g[AT][0] = 0x3f80_0000;
        mb_set(c, 0, FpuF32::ONE);
        let full = mb_f(c, 22).eq_s(FpuF32::ONE);
        crate::abi::set_fcc(c, full);
        if full {
            // ---- Full bar: bottom cap, segments, top cap, bottom to top.
            c.cycles += 2;
            let t = mb_ld(c, X);
            mb_set(c, 1, t);
            if rect_out != 0 {
                c.cycles += 7;
                let (x, y, w, h) = (mb_f(c, 1), mb_ld(c, Y), mb_ld(c, W), mb_ld(c, H));
                mb_set(c, 2, y);
                mb_set(c, 3, w);
                mb_set(c, 0, h);
                let out = crate::guest::Addr(rect_out as u32);
                out.write_fpu(c, x);
                out.off(12).write_fpu(c, h);
                out.off(4).write_fpu(c, y);
                out.off(8).write_fpu(c, w);
            }

            // Bottom cap (sprite 2): from the element's bottom up 23 * sy.
            c.cycles += 80;
            let tex = crate::guest::Addr(sprites.wrapping_add(8)).lw(c);
            let bottom = mb_ld(c, Y) + mb_ld(c, H);
            mb_st(c, Y, bottom);
            c.g[AT][0] = SEGMENT_H as u64;
            mb_set(c, 21, FpuF32(SEGMENT_H));
            c.g[S0][0] = 0;
            let renderer = mb_renderer(c);
            c.g[T0][0] = renderer;
            mb_bind(c, renderer, tex, V1, V0);
            let piece = mb_ld(c, SY) * mb_f(c, 21);
            mb_set(c, 20, piece);
            let x = mb_ld(c, X);
            let x1 = x + mb_ld(c, W);
            let top = bottom - piece;
            mb_set(c, 3, x);
            mb_set(c, 4, bottom);
            mb_set(c, 2, x1);
            mb_set(c, 5, top);
            let v_top = mb_tex(c, tex, TEX_V0);
            mb_put_uvs(c, tex, v_top);
            mb_put_xy(c, x, x1, top, bottom);
            mb_draw_quad(c, 0x0021_d498)?;

            // Segments (sprite 1), `count` of them.
            let y = mb_ld(c, Y) - mb_f(c, 20);
            mb_set(c, 0, y);
            mb_st(c, Y, y);
            let tex = crate::guest::Addr(sprites.wrapping_add(4)).lw(c);
            c.g[V1][0] = tex;
            let renderer = mb_renderer(c);
            c.g[A0][0] = renderer;
            mb_bind(c, renderer, tex, A1, V0);
            let t = mb_ld(c, SY);
            mb_set(c, 1, t);
            mb_set(c, 20, mb_f(c, 1) * mb_f(c, 21));
            c.g[V0][0] = crate::guest::Addr(seg.wrapping_add(4)).lw(c);
            let v_top = mb_tex(c, tex, TEX_V0);
            mb_put_uvs(c, tex, v_top);
            if (c.g[V0][0] as i64) > 0 {
                loop {
                    c.cycles += 29;
                    let bottom = mb_ld(c, Y);
                    let x = mb_ld(c, X);
                    let x1 = x + mb_ld(c, W);
                    let top = bottom - mb_f(c, 20);
                    mb_set(c, 2, bottom);
                    mb_set(c, 1, x);
                    mb_set(c, 0, x1);
                    mb_set(c, 3, top);
                    c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
                    mb_put_xy(c, x, x1, top, bottom);
                    mb_draw_quad(c, 0x0021_d564)?;
                    let y = mb_ld(c, Y) - mb_f(c, 20);
                    mb_set(c, 0, y);
                    let count = crate::guest::Addr(seg.wrapping_add(4)).lw(c);
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (count as i64)) as u64;
                    mb_st(c, Y, y);
                    if c.g[V0][0] != 0 {
                        if event_due(c) {
                            deliver_event_here(c, 0x0021_d508);
                        }
                        continue;
                    }
                    break;
                }
            }

            // Top cap (sprite 0): 31 * sy high.
            c.cycles += 49;
            let tex = crate::guest::Addr(sprites).lw(c);
            c.g[V1][0] = tex;
            let renderer = mb_renderer(c);
            c.g[A0][0] = renderer;
            mb_bind(c, renderer, tex, V0, T0);
            c.g[AT][0] = TOP_CAP_H as u64;
            let piece = mb_ld(c, SY) * FpuF32(TOP_CAP_H);
            let x = mb_ld(c, X);
            let bottom = mb_ld(c, Y);
            let x1 = x + mb_ld(c, W);
            let top = bottom - piece;
            mb_set(c, 4, x);
            mb_set(c, 5, bottom);
            mb_set(c, 2, top);
            mb_set(c, 3, x1);
            let v_top = mb_tex(c, tex, TEX_V0);
            mb_put_uvs(c, tex, v_top);
            mb_put_xy(c, x, x1, top, bottom);
            mb_draw_quad(c, 0x0021_d638)?;
            frame.restore(c, S0, 0x190);
        } else {
            // ---- Partial bar: up to the fill line y + h * (1 - fill) (f21).
            mb_set(c, 0, FpuF32::ONE - mb_f(c, 22));
            c.cycles += 6;
            let h = mb_ld(c, H);
            let y = mb_ld(c, Y);
            mb_set(c, 1, h);
            mb_set(c, 2, y);
            let empty = h * mb_f(c, 0);
            mb_set(c, 0, empty);
            let bottom = y + h;
            mb_set(c, 4, bottom);
            let fill = y + empty;
            mb_set(c, 21, fill);
            if rect_out != 0 {
                c.cycles += 7;
                let filled = bottom - fill;
                let (x, w) = (mb_ld(c, X), mb_ld(c, W));
                mb_set(c, 0, filled);
                mb_set(c, 1, x);
                mb_set(c, 2, w);
                let out = crate::guest::Addr(rect_out as u32);
                out.write_fpu(c, x);
                out.off(12).write_fpu(c, filled);
                out.off(8).write_fpu(c, w);
                out.off(4).write_fpu(c, fill);
            }

            // Bottom cap (sprite 2), clipped at the fill line.
            c.cycles += 11;
            let sy = mb_ld(c, SY);
            mb_set(c, 0, sy);
            c.g[S0][0] = 1;
            c.g[AT][0] = SEGMENT_H as u64;
            mb_set(c, 22, FpuF32(SEGMENT_H));
            let tex = crate::guest::Addr(sprites.wrapping_add(8)).lw(c);
            c.g[T1][0] = tex;
            let piece = sy * mb_f(c, 22);
            mb_set(c, 3, piece);
            let top = mb_f(c, 4) - piece;
            mb_set(c, 20, top);
            let clipped = top.le(mb_f(c, 21));
            crate::abi::set_fcc(c, clipped);
            let t = mb_tex(c, tex, TEX_V0);
            mb_set(c, 2, t);
            if !clipped {
                c.cycles += 1;
                c.g[S0][0] = 0;
            }
            c.cycles += 2;
            c.g[V1][0] = mb_renderer(c);
            if clipped {
                mb_clip_cap(c, tex, 20);
            }
            c.cycles += 39;
            mb_draw_partial_cap(c, tex, 20, 0x0021_d75c)?;
            c.f[4] = c.f[20];
            if !clipped {
                // Segments (sprite 1) until one crosses the fill line.
                c.cycles += 26;
                let tex = crate::guest::Addr(sprites.wrapping_add(4)).lw(c);
                c.g[S0][0] = tex;
                c.g[S2][0] = 0;
                let renderer = mb_renderer(c);
                c.g[V0][0] = renderer;
                mb_bind(c, renderer, tex, V1, A0);
                let sy = mb_ld(c, SY);
                mb_set(c, 0, sy);
                mb_set(c, 22, sy * mb_f(c, 22));
                let v_top = mb_tex(c, tex, TEX_V0);
                mb_put_uvs(c, tex, v_top);
                c.g[V0][0] = crate::guest::Addr(seg.wrapping_add(4)).lw(c);
                let mut crossed = false;
                if (c.g[V0][0] as i64) > 0 {
                    c.cycles += 1;
                    mb_set(c, 20, mb_f(c, 4) - mb_f(c, 22));
                    loop {
                        c.cycles += 4;
                        let clipped = mb_f(c, 20).le(mb_f(c, 21));
                        crate::abi::set_fcc(c, clipped);
                        c.g[S1][0] = 1;
                        if !clipped {
                            c.cycles += 1;
                            c.g[S1][0] = 0;
                        }
                        c.cycles += 2;
                        let t = mb_ld(c, X);
                        mb_set(c, 1, t);
                        if clipped {
                            c.cycles += 11;
                            let tex = c.g[S0][0];
                            let v0 = mb_tex(c, tex, TEX_V0);
                            let fill = mb_f(c, 21);
                            let cut = fill - mb_f(c, 20);
                            mb_set(c, 2, cut);
                            mb_set(c, 20, fill);
                            let dv = ((mb_tex(c, tex, TEX_V1) - v0) * cut).div(mb_f(c, 22));
                            let v_top = v0 + dv;
                            mb_set(c, 0, v_top);
                            mb_st(c, QUAD + VERTEX + V_V, v_top);
                            mb_st(c, QUAD + V_V, v_top);
                            let t = mb_ld(c, X);
                            mb_set(c, 1, t);
                        }
                        c.cycles += 21;
                        let x = mb_f(c, 1);
                        let x1 = x + mb_ld(c, W);
                        mb_set(c, 0, x1);
                        let (top, bottom) = (mb_f(c, 20), mb_f(c, 4));
                        mb_put_xy(c, x, x1, top, bottom);
                        mb_draw_quad(c, 0x0021_d864)?;
                        c.f[4] = c.f[20];
                        if c.g[S1][0] != 0 {
                            crossed = true;
                            break;
                        }
                        c.cycles += 5;
                        let count = crate::guest::Addr(seg.wrapping_add(4)).lw(c);
                        c.g[S2][0] = sx(r32(c, S2).wrapping_add(1));
                        c.g[V0][0] = ((c.g[S2][0] as i64) < (count as i64)) as u64;
                        if c.g[V0][0] != 0 {
                            mb_set(c, 20, mb_f(c, 4) - mb_f(c, 22));
                            if event_due(c) {
                                deliver_event_here(c, 0x0021_d7d0);
                            }
                            continue;
                        }
                        break;
                    }
                }
                if !crossed {
                    // Top cap (sprite 0), clipped at the fill line.
                    c.cycles += 11;
                    let sy = mb_ld(c, SY);
                    mb_set(c, 1, sy);
                    c.g[V0][0] = 1;
                    c.g[AT][0] = TOP_CAP_H as u64;
                    mb_set(c, 0, FpuF32(TOP_CAP_H));
                    let tex = crate::guest::Addr(sprites).lw(c);
                    c.g[S2][0] = tex;
                    let piece = sy * FpuF32(TOP_CAP_H);
                    mb_set(c, 3, piece);
                    let top = mb_f(c, 4) - piece;
                    mb_set(c, 5, top);
                    let clipped = top.le(mb_f(c, 21));
                    crate::abi::set_fcc(c, clipped);
                    let t = mb_tex(c, tex, TEX_V0);
                    mb_set(c, 2, t);
                    if !clipped {
                        c.cycles += 1;
                        c.g[V0][0] = 0;
                    }
                    c.cycles += 2;
                    c.g[V1][0] = mb_renderer(c);
                    if clipped {
                        mb_clip_cap(c, tex, 5);
                    }
                    c.cycles += 37;
                    mb_draw_partial_cap(c, tex, 5, 0x0021_d968)?;
                }
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x190);
        }

        c.cycles += 13;
        for (reg, off) in [
            (S1, 0x180),
            (S2, 0x170),
            (S3, 0x160),
            (S4, 0x150),
            (S5, 0x140),
            (S6, 0x130),
            (S7, 0x120),
        ] {
            frame.restore(c, reg, off);
        }
        frame.restore_ra(c, 0x110);
        for (f, off) in [(22, 0x1b0), (21, 0x1a8), (20, 0x1a0)] {
            frame.restore_fpr(c, f, off);
        }
        frame.close(c);
        Ok(())
    })
}

pub(crate) mod rail_rider {}

// ---------------------------------------------------------------------------
// Rider_FindRail (0x108a48, seg_1218.cpp).

// ---------------------------------------------------------------------------
// HUD_AlignX (0x21e750, ovstatehud.cpp).

pub(crate) mod rubber_band {}

pub(crate) mod target {}

// ---------------------------------------------------------------------------
// WPData_FindCellIndex (0x2baf90)

// -------------------------------------------------- RiderBase_RenderAttackFX

// ---------------------------------------------------------------------------
// ComputerActorRider_SelectTargetRider

pub(crate) mod rider_lights {}

pub(crate) mod renderer {}

pub(crate) mod lens_fx {}

pub(crate) mod sun_callee {}

pub(crate) mod path {}

pub(crate) mod track {}

pub(crate) mod speedo {

    /// The HUD settings block copied to the stack (0x288 bytes, 8-aligned).
    pub const SETTINGS: u32 = 0x0053_5610;

    pub const SETTINGS_SIZE: u32 = 0x280;

    /// Settings word 0: bit 19 clear = the converted units (factor and
    /// second label).
    pub const UNITS_FLAG: u64 = 0x8_0000;

    /// The rider's velocity provider (an object with a vtable).
    pub const RIDER_VELOCITY: u32 = 0x6c0;

    pub const SLOT_GET_VELOCITY: u32 = 0x10;

    /// The speedometer's HUD element (element 25 of 0x24 bytes).
    pub const ELEM: u32 = 0x384;

    pub const ELEM_ALIGN_X: u32 = 0x3a4;

    pub const ELEM_ALIGN_Y: u32 = 0x3a5;

    /// The HUD's text object.
    pub const HUD_TEXT: u32 = 0x42c;

    /// Text object fields: colour (8 bytes at 0x40), base scale, scale.
    pub const TEXT_COLOR: u32 = 0x40;

    pub const TEXT_BASE_SCALE: u32 = 0x30;

    pub const TEXT_SCALE: u32 = 0x38;

    pub const TEXT_LINE: u32 = 0x14;

    /// The two unit labels (flag set / clear) and the number format.
    pub const LABEL_A: u32 = 0x004a_2308;

    pub const LABEL_B: u32 = 0x004a_2310;

    pub const NUMBER_FORMAT: u32 = 0x004a_2138;

    /// `gp -` constants: speed scale, units conversion factor, the two digit-scale
    /// factors (fewer than three digits or not), the label offset.
    pub const GP_NEG_SPEED_SCALE: u32 = 0x5320;

    pub const GP_NEG_UNITS_FACTOR: u32 = 0x531c;

    pub const GP_NEG_SCALE_SHORT: u32 = 0x5318;

    pub const GP_NEG_SCALE_LONG: u32 = 0x5314;

    pub const GP_NEG_LABEL_OFFSET: u32 = 0x5310;

    // Callees (all called through the function table).
    pub const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;

    pub const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;

    pub const HUD_GET_ELEM_POS: u32 = 0x001e_91f8;

    pub const HUD_GET_ELEM_SCALE: u32 = 0x001e_9290;

    pub const HUD_GET_ELEM_COLOR: u32 = 0x001e_91a8;

    pub const FONT_MEASURE_TEXT: u32 = 0x0039_1fb0;

    pub const HUD_ALIGN_ELEM_POS: u32 = 0x001f_10f8;

    pub const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;

    pub const SPRINTF: u32 = 0x0041_7828;

    pub const STRLEN: u32 = 0x0041_6810;

    pub const FONT_DRAW_TEXT_CENTERED: u32 = 0x0039_2908;

    pub const COPY_HEAD: u32 = 0x0022_01e0;
}

pub(crate) mod chunk {
    use super::ee;
    use super::Callee;

    /// Stream manager (`*handle`): the ring start (`+0x30`) and its mutex
    /// (`+4`).
    pub const MAN_MUTEX: u32 = 0x4;

    pub const MAN_RING: u32 = 0x30;

    /// Stream handle: its tag (`+4`), the bytes still queued (`+8`), the
    /// next chunk (`+0xc`).
    pub const H_TAG: u32 = 0x4;

    pub const H_QUEUED: u32 = 0x8;

    pub const H_NEXT: u32 = 0xc;

    /// Chunk header: `+0` -1 = wrap to the ring start; `+4` tag (top byte)
    /// and size (low 24 bits).
    pub const CH_WRAP: u32 = 0x0;

    pub const CH_TAG_SIZE: u32 = 0x4;

    pub const SIZE_MASK: u64 = 0xff_ffff;

    pub const TAG_MASK: u64 = 0xffff_ffff_ff00_0000;

    pub const HEAD: u32 = 0x003e_13a0;

    pub const STREAM_FILE_VALIDATE: Callee = Callee {
        addr: 0x003d_fbd0,
        f: ee::s14::StreamFile_Validate,
    };

    pub const EA_MUTEX_LOCK: Callee = Callee {
        addr: 0x003e_5700,
        f: ee::s14::EAMutex_Lock,
    };

    pub const EA_MUTEX_UNLOCK: Callee = Callee {
        addr: 0x003e_5760,
        f: ee::s14::EAMutex_Unlock,
    };
}

// ---------------------------------------------------------------------------
// HUD_AlignY (0x0021e7a8)

// ---------------------------------------------------------------------------
// DIntr (0x42c078).

// ---------------------------------------------------------------------------
// Rider_SetSlew0Target (0x113e80)

/// Rider: +0x1e0 velocity, slew 0 (lean) value +0x1f0, rate +0x1f4,
/// target +0x1f8, +0x438 the main state.
pub(crate) const RIDER_VELOCITY: u32 = 0x1e0;

pub(crate) const RIDER_SLEW0: u32 = 0x1f0;

pub(crate) const RIDER_SLEW0_RATE: u32 = 0x1f4;

pub(crate) const RIDER_SLEW0_TARGET: u32 = 0x1f8;

pub(crate) const RIDER_MAIN_STATE: u32 = 0x438;

/// gp-relative constants: full-lean speed (694.54), rate per unit of
/// distance (12.0), minimum and maximum rate (0.1, 14.0), the rate factor
/// in states 2, 3 and 13 (0.756), seconds per tick (1/60).
pub(crate) const GP_SLEW0_FULL_SPEED: u32 = 0x7c40;

pub(crate) const GP_SLEW0_RATE_SCALE: u32 = 0x7c3c;

pub(crate) const GP_SLEW0_RATE_MIN: u32 = 0x7c38;

pub(crate) const GP_SLEW0_RATE_MAX: u32 = 0x7c34;

pub(crate) const GP_SLEW0_STATE_FACTOR: u32 = 0x7c30;

pub(crate) const GP_SLEW0_DT: u32 = 0x7c2c;

/// `void Rider_SetSlew0Target(Rider* rider, float target)` (0x113e80): set
/// the lean slew target, scaled down below full-lean speed, and its rate:
/// the distance to the current value times 12, clamped to [0.1, 14] (the
/// lower bound wins when above it; reduced in states 2, 3 and 13), per tick.
pub fn rider_set_slew0_target(c: &mut Cpu) {
    let rider = Addr(abi::arg(c, 0));
    let gp = c.g[GP][0] as u32;
    let lit = |o: u32| Addr(gp.wrapping_sub(o));
    c.cycles += 18;
    let full = lit(GP_SLEW0_FULL_SPEED).read_fpu(c);
    abi::set_fpr(c, 1, full);
    // |velocity| (VU0 macro mode, as the original).
    c.lqc2(3, rider.off(RIDER_VELOCITY).0);
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    c.cfc2(V0, 22);
    let speed = FpuF32(c.g[V0][0] as u32);
    c.g[AT][0] = 0x3f80_0000; // 1.0
    let one = FpuF32(0x3f80_0000);
    abi::set_fpr(c, 2, one);
    let ratio = speed.div(full);
    abi::set_fpr(c, 0, ratio);
    let slow = ratio.lt(one);
    abi::set_fcc(c, slow);
    let mut target = abi::farg(c, 0);
    if slow {
        target = target * ratio;
        abi::set_fpr(c, 12, target);
    }
    c.cycles += 11;
    let cur = rider.off(RIDER_SLEW0).read_fpu(c);
    let scale = lit(GP_SLEW0_RATE_SCALE).read_fpu(c);
    let lo = lit(GP_SLEW0_RATE_MIN).read_fpu(c);
    let hi = lit(GP_SLEW0_RATE_MAX).read_fpu(c);
    abi::set_fpr(c, 3, hi);
    abi::set_fpr(c, 1, lo);
    let d = (target - cur).abs() * scale;
    abi::set_fpr(c, 0, d);
    let above = lo.le(d);
    abi::set_fcc(c, above);
    let mut rate = lo;
    if above {
        c.cycles += 1;
        rate = d.min(hi);
    }
    abi::set_fpr(c, 2, rate);
    c.cycles += 5;
    c.g[V1][0] = rider.off(RIDER_MAIN_STATE).lw(c);
    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(2));
    c.g[V0][0] = (c.g[V0][0] < 2) as u64;
    let mut slowed = c.g[V0][0] != 0;
    if !slowed {
        c.cycles += 3;
        c.g[V0][0] = 0xd;
        slowed = c.g[V1][0] == c.g[V0][0];
    }
    if slowed {
        c.cycles += 2;
        let k = lit(GP_SLEW0_STATE_FACTOR).read_fpu(c);
        abi::set_fpr(c, 0, k);
        rate = rate * k;
    }
    abi::set_fpr(c, 1, rate);
    c.cycles += 5;
    let dt = lit(GP_SLEW0_DT).read_fpu(c);
    rider.off(RIDER_SLEW0_TARGET).write_fpu(c, target);
    let per_tick = rate * dt;
    abi::set_fpr(c, 0, per_tick);
    rider.off(RIDER_SLEW0_RATE).write_fpu(c, per_tick);
    abi::ret(c);
}

/// `void HUD_DrawSpeedometer(Hud* hud, Elem* elems, Rider* rider, int
/// arg)` (0x2200c0): the speed readout. Copies the HUD settings to the
/// stack, takes the length of the rider's velocity (VU0 `sqrt`) times the
/// speed scale (and the units factor when settings bit 19 is clear),
/// draws the unit label at the speedometer element (measured, aligned with
/// `HUD_AlignElemPos`), then the number (`sprintf("%d", speed + 0.5)`)
/// centred above it, scaled down for three or more digits.
///
/// The settings block is at a constant 8-aligned address, so only the
/// compiled code's aligned copy loop is reachable (its `ldl/ldr` twin is
/// dead code).
pub fn hud_draw_speedometer(c: &mut Cpu) {
    use speedo::*;
    guest(c, |c| {
        let p = |a: u32, o: u32| a.wrapping_add(o);
        c.cycles += 25;
        let frame = Frame::open(c, 0x3d0);
        frame.save(c, S1, 0x3a0);
        frame.save(c, S2, 0x390);
        let rider = r32(c, A2);
        set_reg(c, S1, reg(c, A2));
        frame.save(c, S4, 0x370);
        let hud = r32(c, A0);
        set_reg(c, S2, reg(c, A0));
        let sp0 = sp(c);
        Addr(sp0 + 0x310).sw(c, reg(c, A3));
        let elems = r32(c, A1);
        set_reg(c, S4, reg(c, A1));
        frame.save(c, S0, 0x3b0);
        frame.save(c, S3, 0x380);
        frame.save(c, S5, 0x360);
        frame.save(c, S6, 0x350);
        frame.save(c, S7, 0x340);
        frame.save(c, FP, 0x330);
        frame.save_ra(c, 0x320);
        frame.save_fpr(c, 20, 0x3c0);
        call_ptr(c, BE_LIBRARY_GET_INSTANCE, 0x0022_0104)?;
        set_reg(c, A0, reg(c, V0));
        set_reg(c, A1, 4);
        call_ptr(c, BE_LIBRARY_GET_INTERFACE, 0x0022_0110)?;

        // Copy the settings to sp+0 (32 bytes per step).
        set_reg(c, V1, 0x53_0000);
        set_reg(c, A3, sx(SETTINGS));
        set_reg(c, V0, 0); // SETTINGS & 7
        set_reg(c, A0, sx(sp0));
        c.cycles += 13;
        let (label_pos, label_size) = (sp0 + 0x2d0, sp0 + 0x2e0);
        set_reg(c, T2, sx(label_pos));
        set_reg(c, T3, sx(label_size));
        Addr(sp0 + 0x314).sw(c, sx(label_pos));
        let end = SETTINGS + SETTINGS_SIZE;
        set_reg(c, V0, sx(end));
        Addr(sp0 + 0x318).sw(c, sx(label_size));
        set_reg(c, A1, 0x4a_0000);
        set_reg(c, T0, 0x4a_0000);
        let velocity = p(rider, RIDER_VELOCITY);
        set_reg(c, A2, sx(velocity));
        let elem = p(elems, ELEM);
        set_reg(c, S0, sx(elem));
        let (pos, scale, color, number) = (sp0 + 0x290, sp0 + 0x2a0, sp0 + 0x2b0, sp0 + 0x2f0);
        set_reg(c, S5, sx(pos));
        set_reg(c, S6, sx(scale));
        set_reg(c, S7, sx(color));
        set_reg(c, S3, sx(number));
        let mut from = SETTINGS;
        let mut to = sp0;
        loop {
            c.cycles += 11;
            for (k, r) in [V1, T1, T2, T3].into_iter().enumerate() {
                let v = c.ld(from + 8 * k as u32);
                set_reg(c, r, v);
            }
            for (k, r) in [V1, T1, T2, T3].into_iter().enumerate() {
                c.sd(to + 8 * k as u32, reg(c, r));
            }
            from += 0x20;
            to += 0x20;
            set_reg(c, A3, sx(from));
            set_reg(c, A0, sx(to));
            if from == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, COPY_HEAD);
            }
        }
        c.cycles += 1;
        let vt = Addr(velocity).lw(c);
        set_reg(c, V1, vt);

        // The tail doubleword; then the velocity vector.
        c.cycles += 26;
        set_reg(c, FP, sx(LABEL_B));
        c.ldl(V0, from + 7);
        c.ldr(V0, from);
        c.sdl(V0, to + 7);
        set_reg(c, S1, sx(LABEL_A));
        c.sdr(V0, to);
        let slot = VSlot::read(c, vt, SLOT_GET_VELOCITY);
        set_reg(c, A0, slot.delta);
        set_reg(c, V0, slot.func);
        set_reg(c, A0, slot.this(sx(velocity)));
        call_ptr(c, slot.func as u32, 0x0022_0238)?;
        // |v| with VU0 (vf6.w = 1), into f0, times the speed scale.
        c.lqc2(3, r32(c, V0));
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.vu0().sqrt(4, 0);
        c.vu0().waitq();
        c.cfc2(V1, 22);
        c.mtc1(V1, 0);
        let gp = r32(c, GP);
        c.lwc1(1, gp.wrapping_sub(GP_NEG_SPEED_SCALE));
        let units = Addr(sp0).lw(c) & UNITS_FLAG;
        set_reg(c, V1, UNITS_FLAG);
        set_reg(c, V0, units);
        c.mul_s(20, 0, 1);
        let mut label = LABEL_A;
        if units == 0 {
            c.cycles += 3;
            c.lwc1(0, gp.wrapping_sub(GP_NEG_UNITS_FACTOR));
            set_reg(c, S1, sx(LABEL_B));
            label = LABEL_B;
            c.mul_s(20, 20, 0);
        }

        // The label: element position, scale and colour; measure; align; draw.
        c.cycles += 71;
        set_reg(c, A0, sx(elem));
        set_reg(c, A1, sx(pos));
        call_ptr(c, HUD_GET_ELEM_POS, 0x0022_0290)?;
        set_reg(c, A1, sx(scale));
        set_reg(c, A0, sx(elem));
        call_ptr(c, HUD_GET_ELEM_SCALE, 0x0022_029c)?;
        set_reg(c, A0, sx(elem));
        set_reg(c, A1, sx(color));
        call_ptr(c, HUD_GET_ELEM_COLOR, 0x0022_02a8)?;
        let text = Addr(p(hud, HUD_TEXT)).lw(c) as u32;
        set_reg(c, V1, sx(text));
        set_reg(c, A2, sx(sp0 + 0x2c0));
        set_reg(c, A1, sx(label));
        set_reg(c, A3, 0);
        c.ldl(T3, color + 7);
        c.ldr(T3, color);
        c.ldl(V0, color + 0xf);
        c.ldr(V0, color + 8);
        c.sdl(T3, p(text, TEXT_COLOR + 7));
        c.sdr(T3, p(text, TEXT_COLOR));
        c.sdl(V0, p(text, TEXT_COLOR + 0xf));
        c.sdr(V0, p(text, TEXT_COLOR + 8));
        let text = Addr(p(hud, HUD_TEXT)).lw(c) as u32;
        set_reg(c, V0, sx(text));
        c.lwc1(1, scale);
        c.lwc1(0, p(text, TEXT_BASE_SCALE));
        c.lwc1(2, p(text, TEXT_BASE_SCALE + 4));
        c.mul_s(0, 0, 1);
        c.swc1(0, p(text, TEXT_SCALE));
        c.lwc1(1, scale + 4);
        c.mul_s(2, 2, 1);
        c.swc1(2, p(text, TEXT_SCALE + 4));
        let text = Addr(p(hud, HUD_TEXT)).lw(c) as u32;
        set_reg(c, A0, sx(text));
        c.lwc1(12, p(text, TEXT_SCALE));
        c.lwc1(13, p(text, TEXT_SCALE + 4));
        call_ptr(c, FONT_MEASURE_TEXT, 0x0022_030c)?;
        c.lwc1(1, sp0 + 0x2c8);
        set_reg(c, T0, sx(number));
        c.lwc1(2, sp0 + 0x2cc);
        set_reg(c, A2, sx(pos));
        set_reg(c, AT, 0x3f80_0000);
        c.mtc1(AT, 0);
        set_reg(c, A0, sx(hud));
        let ay = Addr(p(elems, ELEM_ALIGN_Y)).lb(c);
        set_reg(c, T2, ay);
        let ax = Addr(p(elems, ELEM_ALIGN_X)).lb(c);
        set_reg(c, T1, ax);
        let v = Addr(sp0 + 0x314).lw(c);
        set_reg(c, A1, v);
        let v = Addr(sp0 + 0x310).lw(c);
        set_reg(c, T3, v);
        let v = Addr(sp0 + 0x318).lw(c);
        set_reg(c, A3, v);
        c.swc1(1, label_size);
        c.swc1(0, number + 4);
        c.swc1(0, number);
        c.swc1(2, label_size + 4);
        call_ptr(c, HUD_ALIGN_ELEM_POS, 0x0022_0350)?;
        c.lwc1(12, label_pos);
        set_reg(c, A1, sx(label));
        c.lwc1(13, label_pos + 4);
        let v = Addr(p(hud, HUD_TEXT)).lw(c);
        set_reg(c, A0, v);
        call_ptr(c, FONT_DRAW_TEXT, 0x0022_0364)?;

        // The number: sprintf("%d", (int)(speed + 0.5)).
        set_reg(c, AT, 0x3f00_0000);
        c.mtc1(AT, 0);
        set_reg(c, T1, 0x4a_0000);
        set_reg(c, A1, sx(NUMBER_FORMAT));
        c.add_s(0, 20, 0);
        c.cvt_w_s(1, 0);
        c.mfc1(A2, 1);
        set_reg(c, A0, sx(number));
        call_ptr(c, SPRINTF, 0x0022_0388)?;
        set_reg(c, A0, sx(number));
        call_ptr(c, STRLEN, 0x0022_0390)?;
        let short = reg(c, V0) < 3;
        set_reg(c, V0, short as u64);
        c.lwc1(0, gp.wrapping_sub(GP_NEG_SCALE_SHORT));
        c.lwc1(1, scale);
        if !short {
            c.cycles += 1;
            c.lwc1(0, gp.wrapping_sub(GP_NEG_SCALE_LONG));
        }
        c.cycles += 62;
        c.lwc1(2, scale + 4);
        c.mul_s(1, 1, 0);
        c.mul_s(2, 2, 0);
        c.swc1(1, scale);
        c.swc1(2, scale + 4);
        let text = Addr(p(hud, HUD_TEXT)).lw(c) as u32;
        set_reg(c, V0, sx(text));
        set_reg(c, A1, sx(number));
        c.lwc1(0, scale);
        c.lwc1(1, p(text, TEXT_BASE_SCALE));
        c.lwc1(2, p(text, TEXT_BASE_SCALE + 4));
        c.mul_s(1, 1, 0);
        set_reg(c, AT, 0x3f00_0000);
        c.mtc1(AT, 4);
        c.lwc1(5, gp.wrapping_sub(GP_NEG_LABEL_OFFSET));
        c.swc1(1, p(text, TEXT_SCALE));
        c.lwc1(0, scale + 4);
        c.mul_s(2, 2, 0);
        c.swc1(2, p(text, TEXT_SCALE + 4));
        // x = label x + width / 2; y = label y - (line * scale.y * sy / 2 + off).
        c.lwc1(0, label_size);
        c.lwc1(12, label_pos);
        c.mul_s(0, 0, 4);
        let text = Addr(p(hud, HUD_TEXT)).lw(c) as u32;
        set_reg(c, V0, sx(text));
        c.lwc1(3, scale + 4);
        c.lwc1(2, label_pos + 4);
        set_reg(c, A0, sx(text));
        c.add_s(12, 12, 0);
        c.swc1(12, label_pos);
        c.lwc1(0, p(text, TEXT_LINE));
        c.cvt_s_w(0, 0);
        c.lwc1(1, p(text, TEXT_BASE_SCALE + 4));
        c.mul_s(0, 0, 1);
        c.mul_s(0, 0, 3);
        c.mul_s(0, 0, 4);
        c.add_s(0, 0, 5);
        c.sub_s(2, 2, 0);
        c.mov_s(13, 2);
        c.swc1(2, label_pos + 4);
        call_ptr(c, FONT_DRAW_TEXT_CENTERED, 0x0022_043c)?;
        // Restore the text scale (base * 1).
        set_reg(c, AT, 0x3f80_0000);
        c.mtc1(AT, 0);
        let text = Addr(p(hud, HUD_TEXT)).lw(c) as u32;
        set_reg(c, V0, sx(text));
        let unit = sp0 + 0x300;
        c.swc1(0, unit + 4);
        c.swc1(0, unit);
        c.lwc1(2, p(text, TEXT_BASE_SCALE));
        c.lwc1(0, p(text, TEXT_BASE_SCALE + 4));
        c.swc1(2, p(text, TEXT_SCALE));
        c.lwc1(1, unit + 4);
        c.mul_s(0, 0, 1);
        frame.restore(c, S0, 0x3b0);
        frame.restore(c, S1, 0x3a0);
        frame.restore(c, S2, 0x390);
        frame.restore(c, S3, 0x380);
        frame.restore(c, S4, 0x370);
        frame.restore(c, S5, 0x360);
        frame.restore(c, S6, 0x350);
        frame.restore(c, S7, 0x340);
        frame.restore(c, FP, 0x330);
        frame.restore_ra(c, 0x320);
        frame.restore_fpr(c, 20, 0x3c0);
        c.swc1(0, p(text, TEXT_SCALE + 4));
        frame.close(c);
        Ok(())
    })
}

/// `u8* StreamFile_GetChunk(StreamFile* handle)` (0x3e12e0): takes the
/// handle's next queued chunk. Null for an invalid handle or an empty
/// queue. Otherwise clears the chunk's tag byte (keeping its size),
/// subtracts the size from the queued count under the manager's mutex and,
/// when data remains, walks the ring (chunks by size, a -1 word wraps to the
/// ring start) to the next chunk carrying this handle's tag; returns the
/// chunk taken.
pub fn stream_file_get_chunk(c: &mut Cpu) {
    use chunk::*;
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        let sp0 = sp(c);
        set_reg(c, A1, sx(sp0));
        frame.save(c, S1, 0x30);
        frame.save(c, S2, 0x20);
        frame.save_ra(c, 0x10);
        set_reg(c, A2, sx(sp0) | 4);
        STREAM_FILE_VALIDATE.call(c, 0x003e_1300)?;
        let invalid = reg(c, V0) != 0;
        set_reg(c, V0, 0);
        'out: {
            if invalid {
                break 'out;
            }
            c.cycles += 4;
            let h = Addr(sp0 + 4).lw(c) as u32;
            set_reg(c, V1, sx(h));
            let queued = Addr(h + H_QUEUED).lw(c);
            set_reg(c, V0, queued);
            if queued == 0 {
                c.cycles += 2;
                set_reg(c, V0, 0);
                break 'out;
            }
            let chunk = Addr(h + H_NEXT).lw(c) as u32;
            set_reg(c, S2, sx(chunk));
            c.cycles += 17;
            set_reg(c, V0, SIZE_MASK);
            let ts = Addr(chunk + CH_TAG_SIZE).lw(c);
            set_reg(c, V1, ts);
            let size = ts & SIZE_MASK;
            set_reg(c, S1, size);
            Addr(chunk + CH_TAG_SIZE).sw(c, size);
            let man = Addr(sp0).lw(c);
            set_reg(c, A0, addu(man, MAN_MUTEX as u64));
            EA_MUTEX_LOCK.call(c, 0x003e_1340)?;
            let h = Addr(sp0 + 4).lw(c);
            set_reg(c, V0, h);
            let h = h as u32;
            let left = sx((Addr(h + H_QUEUED).lw(c) as u32).wrapping_sub(size as u32));
            set_reg(c, S0, left);
            Addr(h + H_QUEUED).sw(c, left);
            let man = Addr(sp0).lw(c);
            set_reg(c, A0, addu(man, MAN_MUTEX as u64));
            EA_MUTEX_UNLOCK.call(c, 0x003e_135c)?;
            let mut at = sx(chunk.wrapping_add(size as u32));
            set_reg(c, A2, at);
            if (left as i64) > 0 {
                c.cycles += 8;
                let h = Addr(sp0 + 4).lw(c);
                set_reg(c, A1, h);
                let tag_word = Addr((at as u32).wrapping_add(CH_TAG_SIZE)).lw(c) & TAG_MASK;
                set_reg(c, V0, tag_word);
                set_reg(c, A0, TAG_MASK);
                let tag = sx((Addr((h as u32).wrapping_add(H_TAG)).lw(c) as u32) << 24);
                set_reg(c, V1, tag);
                set_reg(c, T1, h);
                if tag_word != tag {
                    c.cycles += 7;
                    set_reg(c, A0, 0xff_0000);
                    let man = Addr(sp0).lw(c);
                    set_reg(c, A1, man);
                    set_reg(c, T0, u64::MAX);
                    set_reg(c, A0, SIZE_MASK);
                    set_reg(c, A3, TAG_MASK);
                    let mut first = Addr(at as u32 + CH_WRAP).lw(c);
                    set_reg(c, V0, first);
                    loop {
                        c.cycles += 2;
                        if first != u64::MAX {
                            let ts = Addr((at as u32).wrapping_add(CH_TAG_SIZE)).lw(c);
                            set_reg(c, V0, ts);
                            c.cycles += 2;
                            let size = ts & SIZE_MASK;
                            set_reg(c, S1, size);
                            at = addu(at, size);
                        } else {
                            c.cycles += 2;
                            at = Addr((man as u32).wrapping_add(MAN_RING)).lw(c);
                        }
                        set_reg(c, A2, at);
                        c.cycles += 4;
                        let tag_word = Addr((at as u32).wrapping_add(CH_TAG_SIZE)).lw(c) & TAG_MASK;
                        set_reg(c, V0, tag_word);
                        if tag_word == tag {
                            break;
                        }
                        first = Addr(at as u32 + CH_WRAP).lw(c);
                        set_reg(c, V0, first);
                        if event_due(c) {
                            deliver_event_here(c, HEAD);
                        }
                    }
                }
                c.cycles += 1;
                Addr((h as u32).wrapping_add(H_NEXT)).sw(c, at);
            }
            c.cycles += 1;
            set_reg(c, V0, sx(chunk));
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

pub(crate) mod oc230_tanf {
    use crate::call::Callee;

    pub const REM_PIO2F: Callee = Callee {
        addr: 0x0040_e878,
        f: ssx3_ee::s15::__ieee754_rem_pio2f,
    };

    pub const KERNEL_TANF: Callee = Callee {
        addr: 0x0040_f5a8,
        f: ssx3_ee::s15::__kernel_tanf,
    };
}

pub(crate) mod oc230_cpu_rider {

    /// The actor's rider.
    pub const RIDER: u32 = 0x18;

    /// The rider's track query object (vtable at +0x34, query slot 8).
    pub const TRACK_QUERY: u32 = 0xab8;

    pub const QUERY_VTABLE: u32 = 0x34;

    pub const QUERY_SLOT: u32 = 0x8;

    /// The rider's track position and distance.
    pub const TRACK_POS: u32 = 0x4c0;

    pub const TRACK_DIST: u32 = 0x4c4;

    /// Marker records (0x10 bytes: type, value, distance).
    pub const SPEED_MARKER: u64 = 0x11;
}

pub(crate) mod turn_around {

    /// `+0x120` orientation quaternion.
    pub const ROT: u32 = 0x120;

    /// `+0x1c0` world matrix row z (the up axis).
    pub const WORLD_UP: u32 = 0x1c0;

    /// `+0x1e0` velocity.
    pub const VEL: u32 = 0x1e0;

    /// `+0x214` current brake slew value.
    pub const BRAKE: u32 = 0x214;

    /// `+0x3a0` ground forward direction.
    pub const GROUND_FORWARD: u32 = 0x3a0;

    /// `gp-0x7b98`: how far backward (velocity along the ground forward
    /// axis) the rider must move before turning.
    pub const GP_BACKWARD_LIMIT: u32 = 0x7b98;
}

pub(crate) mod prewind {}

/// `float tanf(float x)` (0x40d588, fdlibm): |x| <= pi/4 goes straight to
/// `__kernel_tanf(x, 0, 1)`; inf/NaN give `x - x`; otherwise x is reduced
/// by `__ieee754_rem_pio2f` (y[0], y[1] at sp+0) and the kernel gets
/// `(y0, y1, 1 - 2 * (n & 1))`.
pub fn tanf(c: &mut Cpu) {
    use oc230_tanf as callee;
    guest(c, |c| {
        c.cycles += 11;
        c.mfc1(V0, 12);
        let frame = Frame::open(c, 0x20);
        c.g[A0][0] = c.g[V0][0];
        c.g[V1][0] = 0x7fff_ffff;
        c.g[A0][0] &= c.g[V1][0]; // |x| bits
        c.g[V0][0] = (0x3f49_0fda_i64 < c.g[A0][0] as i64) as u64; // > pi/4
        frame.save_ra(c, 0x10);
        if c.g[V0][0] == 0 {
            c.cycles += 3;
            c.mtc1(0, 13);
            c.g[A0][0] = 1;
        } else {
            c.cycles += 5;
            c.g[V0][0] = (0x7f7f_ffff_i64 < c.g[A0][0] as i64) as u64; // inf/NaN
            if c.g[V0][0] != 0 {
                c.cycles += 2;
                c.sub_s(0, 12, 12);
                return oc230_tanf_exit(c, frame);
            }
            c.cycles += 8;
            c.g[A0][0] = c.g[SP][0];
            callee::REM_PIO2F.call(c, 0x0040_d5e4)?;
            let s = sp(c);
            c.g[V0][0] &= 1;
            c.g[A0][0] = 1;
            c.g[V0][0] = oc230_sll(c, V0, 1);
            c.lwc1(12, s);
            c.lwc1(13, s.wrapping_add(4));
            c.g[A0][0] = sx(r32(c, A0).wrapping_sub(r32(c, V0)));
        }
        c.cycles += 2;
        callee::KERNEL_TANF.call(c, 0x0040_d604)?;
        oc230_tanf_exit(c, frame)
    })
}

pub(crate) fn oc230_tanf_exit(c: &mut Cpu, frame: Frame) -> crate::call::Flow {
    c.cycles += 3;
    frame.restore_ra(c, 0x10);
    frame.close(c);
    Ok(())
}

/// `bool ComputerActorRider_FindSpeedMarker(ComputerActorRider* a, float*
/// speed, int* reached)` (0x10bb18): asks the rider's track query for up
/// to 12 markers between its position and 600 units ahead (into a frame
/// buffer); at the first speed marker (type 0x11) writes its speed (value
/// * gp-0x7e04, km/h to units) and whether its distance has been reached,
/// and returns true; false when there is none.
pub fn computer_actor_rider_find_speed_marker(c: &mut Cpu) {
    use oc230_cpu_rider as cr;
    guest(c, |c| {
        c.cycles += 25;
        let frame = Frame::open(c, 0x100);
        c.g[AT][0] = 0x4416_0000; // 600
        c.mtc1(AT, 0);
        frame.save(c, S0, 0xf0);
        frame.save(c, S1, 0xe0);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0xd0);
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0xc0);
        c.g[S2][0] = c.g[A2][0];
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = 0xc;
        c.g[V0][0] = c.lw(oc230_at(c, S0, cr::RIDER));
        let rider = r32(c, V0);
        c.g[A3][0] = c.lw(rider.wrapping_add(cr::TRACK_QUERY));
        c.lwc1(13, rider.wrapping_add(cr::TRACK_DIST));
        c.g[V1][0] = c.lw(oc230_at(c, A3, cr::QUERY_VTABLE));
        c.lwc1(12, rider.wrapping_add(cr::TRACK_POS));
        c.add_s(13, 13, 0);
        c.g[A0][0] = c.lh(oc230_at(c, V1, cr::QUERY_SLOT));
        c.g[V0][0] = c.lw(oc230_at(c, V1, cr::QUERY_SLOT + 4));
        let t = r32(c, V0);
        c.g[A0][0] = oc230_add(c, A3, A0);
        call_ptr(c, t, 0x0010_bb70)?;
        c.g[A1][0] = c.g[V0][0]; // count
        let none = (c.g[A1][0] as i64) <= 0;
        c.g[A0][0] = 0;
        let mut found = false;
        if !none {
            c.cycles += 3;
            c.lwc1(2, oc230_gp(c, 0u32.wrapping_sub(0x7e04)));
            c.g[A2][0] = cr::SPEED_MARKER;
            c.g[V1][0] = c.g[SP][0];
            loop {
                c.cycles += 3;
                let rec = r32(c, V1);
                c.g[V0][0] = c.lw(rec);
                if c.g[V0][0] == c.g[A2][0] {
                    // speed = value * scale; reached = distance <= rider's.
                    c.cycles += 11;
                    c.lwc1(0, rec.wrapping_add(4));
                    c.cvt_s_w(0, 0);
                    c.lwc1(1, rec.wrapping_add(8));
                    c.mul_s(0, 0, 2);
                    c.swc1(0, r32(c, S1));
                    c.g[V0][0] = c.lw(oc230_at(c, S0, cr::RIDER));
                    c.lwc1(0, r32(c, V0).wrapping_add(cr::TRACK_DIST));
                    c.c_le_s(1, 0);
                    let reached = c.fcc();
                    c.g[V1][0] = 1;
                    if !reached {
                        c.cycles += 1;
                        c.g[V1][0] = 0;
                    }
                    c.cycles += 3;
                    let v = c.g[V1][0];
                    c.sw(r32(c, S2), v);
                    c.g[V0][0] = 1;
                    found = true;
                    break;
                }
                c.g[A0][0] = sx(r32(c, A0).wrapping_add(1));
                c.cycles += 3;
                c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[V1][0] = sx(rec.wrapping_add(0x10));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0010_bb88);
                }
            }
        }
        if !found {
            c.cycles += 1;
            c.g[V0][0] = 0;
        }
        c.cycles += 6;
        frame.restore(c, S0, 0xf0);
        frame.restore(c, S1, 0xe0);
        frame.restore(c, S2, 0xd0);
        frame.restore_ra(c, 0xc0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Render-state stack helpers (2D render context, `*(gp - 0x854)`)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cPS2FogParticleMan_Render (0x2dbf98)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// PS2VisualEffectsMan_Render (0x2f0cd0)
// ---------------------------------------------------------------------------

pub(crate) const RIDER_BUILD_WORLD_MATRIX: Callee = Callee {
    addr: 0x0011_e098,
    f: ee::s00::Rider_BuildWorldMatrix,
};

pub(crate) const RIDER_TOGGLE_STANCE: Callee = Callee {
    addr: 0x0011_5168,
    f: ee::s00::Rider_ToggleStance,
};

/// `bool Rider_TurnAroundIfBackward(Rider* rider)` (0x114cc0): when the
/// rider is not braking and moves backward along the ground
/// (`vel · groundForward < -limit`), turn half way round the up axis (the
/// orientation becomes `(up, 0) ⊗ rot`, a 180° rotation), rebuild the world
/// matrix and switch stance. Returns whether it turned.
pub fn rider_turn_around_if_backward(c: &mut Cpu) {
    use turn_around::*;
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x70);
        c.mtc1(0, 2);
        frame.save(c, S0, 0x60);
        frame.save_ra(c, 0x50);
        let rider = c.g[A0][0];
        c.g[S0][0] = rider;
        let r = rider as u32;
        c.lwc1(0, r.wrapping_add(BRAKE));
        c.c_eq_s(0, 2);
        let not_braking = c.fcc();
        c.g[V0][0] = 0;
        if not_braking {
            c.cycles += 15;
            // f1 = vel · groundForward (VU0 dot product, w lane).
            let gp = c.g[GP][0] as u32;
            c.lwc1(0, gp.wrapping_sub(GP_BACKWARD_LIMIT));
            c.lqc2(3, r.wrapping_add(VEL));
            c.lqc2(5, r.wrapping_add(GROUND_FORWARD));
            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
            c.qmfc2(V0, 4);
            c.mtc1(V0, 1);
            c.neg_s(0, 0);
            c.c_lt_s(0, 1);
            if c.fcc() {
                // Not backward enough.
                c.g[V0][0] = 0;
            } else {
                c.cycles += 32;
                // The up axis as a pure quaternion (w = 0 from f2), built
                // through the stack as the original does.
                c.lq(V0, r.wrapping_add(WORLD_UP));
                c.g[A0][0] = rider;
                let s = sp(c);
                c.swc1(2, s.wrapping_add(0x1c));
                c.sq(V0, s.wrapping_add(0x30));
                c.lwc1(0, s.wrapping_add(0x30));
                c.lwc1(1, s.wrapping_add(0x34));
                c.lwc1(2, s.wrapping_add(0x38));
                for base in [0x10u32, 0x20] {
                    c.swc1(0, s.wrapping_add(base));
                    c.swc1(1, s.wrapping_add(base + 4));
                    c.swc1(2, s.wrapping_add(base + 8));
                }
                // rot = up ⊗ rot (VU0 quaternion product).
                c.lqc2(4, s.wrapping_add(0x10));
                c.lqc2(5, r.wrapping_add(ROT));
                c.vu0().mul(0b1111, 7, 4, Src::Vec(5));
                c.vu0().opmula(4, 5);
                c.vu0().opmsub(6, 5, 4);
                c.vu0().mula(0b1110, 4, Src::Bc(5, W));
                c.vu0().madda(0b1110, 5, Src::Bc(4, W));
                c.vu0().suba(0b0001, 7, Src::Bc(7, X));
                c.vu0().msuba(0b0001, 0, Src::Bc(7, Y));
                c.vu0().msub(0b0001, 8, 0, Src::Bc(7, Z));
                c.vu0().madd(0b1110, 8, 6, Src::Bc(0, W));
                c.sqc2(8, s.wrapping_add(0x40));
                c.lq(V0, s.wrapping_add(0x40));
                c.sq(V0, r.wrapping_add(ROT));
                c.sq(V0, s);
                RIDER_BUILD_WORLD_MATRIX.call(c, 0x0011_4d98)?;
                c.g[A0][0] = rider;
                RIDER_TOGGLE_STANCE.call(c, 0x0011_4da0)?;
                c.g[V0][0] = 1;
            }
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x60);
        frame.restore_ra(c, 0x50);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------- PS2VisualEffectsMan_Update

// --------------------------------------- ComputerActorRider_UpdateSpinPlan

/// `RiderSpinSub_GetFlipProgress(spin, &a, &b)` and
/// `RiderSpinSub_GetSpinProgress(spin, &c, &d)`: the heights still needed
/// to finish the current flip / spin (and with a margin).
pub(crate) const RIDER_SPIN_GET_FLIP_PROGRESS: u32 = 0x0013_5cb0;

pub(crate) const RIDER_SPIN_GET_SPIN_PROGRESS: u32 = 0x0013_5db0;

/// `void ComputerActorRider_UpdateSpinPlan(ComputerActorRider* ai, float
/// height)` (0x10b0e8): drop the AI's planned flip (`+0xe38`) and spin
/// (`+0xe3c`) when there is no longer height for them. Both go when the AI
/// must land (`+0xe20`) and is lower than 1. Otherwise, while planning
/// (`+0xe10`): the flip goes when `height + k0` is below the flip's need,
/// or below its margin while the need is under `k1`; the spin likewise
/// (with `k2`, `k3`), and dropping the spin drops the flip too.
pub fn computer_actor_rider_update_spin_plan(c: &mut Cpu) {
    /// AI fields.
    const RIDER: u32 = 0x18;
    const PLANNING: u32 = 0xe10;
    const MUST_LAND: u32 = 0xe20;
    const FLIP: u32 = 0xe38;
    const SPIN: u32 = 0xe3c;
    /// `rider+0x77c`: the rider state; its spin sub-state at +0x230.
    const RIDER_STATE: u32 = 0x77c;
    const SPIN_SUB: u32 = 0x230;
    guest(c, |c| {
        c.cycles += 21;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x20);
        c.g[A1][0] = c.g[SP][0];
        frame.save_fpr(c, 20, 0x30);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        c.g[A2][0] = c.g[SP][0] | 0x4;
        c.f[20] = c.f[12];
        let ai = r32(c, S0);
        c.g[V0][0] = c.lw(ai.wrapping_add(RIDER));
        c.g[A0][0] = c.lw(r32(c, V0).wrapping_add(RIDER_STATE));
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(SPIN_SUB));
        call_ptr(c, RIDER_SPIN_GET_FLIP_PROGRESS, 0x0010_b118)?;
        c.g[V0][0] = c.lw(ai.wrapping_add(RIDER));
        c.g[A1][0] = c.g[SP][0] | 0x8;
        c.g[A2][0] = c.g[SP][0] | 0xc;
        c.g[A0][0] = c.lw(r32(c, V0).wrapping_add(RIDER_STATE));
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(SPIN_SUB));
        call_ptr(c, RIDER_SPIN_GET_SPIN_PROGRESS, 0x0010_b130)?;
        let sp0 = sp(c);
        c.g[V0][0] = c.lw(ai.wrapping_add(MUST_LAND));
        c.g[V1][0] = 0;
        if c.g[V0][0] != 0 {
            c.cycles += 6;
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(AT, 0);
            c.c_lt_s(20, 0);
            if c.fcc() {
                c.g[V1][0] = 1;
            }
        }
        c.cycles += 2;
        if c.g[V1][0] != 0 {
            // Too low to finish anything: drop both.
            c.cycles += 3;
            c.sw(ai.wrapping_add(FLIP), 0);
            c.sw(ai.wrapping_add(SPIN), 0);
            c.cycles += 1;
        } else {
            c.g[V0][0] = c.lw(ai.wrapping_add(PLANNING));
            c.cycles += 2;
            if c.g[V0][0] != 0 && plan_checks(c, ai, sp0) {
                c.cycles += 1;
            }
        }
        frame.restore(c, S0, 0x20);
        c.cycles += 4;
        frame.restore_ra(c, 0x10);
        frame.restore_fpr(c, 20, 0x30);
        frame.close(c);
        Ok(())
    });

    /// The flip and spin checks (0x10b170..0x10b23c); true when they end
    /// through the shared exit (0x10b23c, one more cycle).
    fn plan_checks(c: &mut Cpu, ai: u32, sp0: u32) -> bool {
        let gp = r32(c, GP);
        // The flip: needs a (sp+0), b (sp+4).
        c.cycles += 6;
        c.lwc1(0, ai.wrapping_add(FLIP));
        c.mtc1(0, 3);
        c.c_eq_s(0, 3);
        if !c.fcc() {
            c.cycles += 7;
            c.lwc1(0, gp.wrapping_sub(0x7e20));
            c.lwc1(2, sp0);
            c.add_s(1, 20, 0);
            c.c_lt_s(1, 2);
            if c.fcc() {
                c.swc1(3, ai.wrapping_add(FLIP));
                c.cycles += 1;
            } else {
                c.cycles += 5;
                c.lwc1(0, sp0 + 0x4);
                c.c_lt_s(1, 0);
                if c.fcc() {
                    c.cycles += 6;
                    c.lwc1(0, gp.wrapping_sub(0x7e1c));
                    c.sub_s(0, 2, 0);
                    c.c_lt_s(0, 3);
                    if c.fcc() {
                        c.cycles += 1;
                        c.swc1(3, ai.wrapping_add(FLIP));
                        c.cycles += 1;
                    }
                }
            }
        }
        c.lwc1(0, ai.wrapping_add(SPIN));

        // The spin: needs c (sp+8), d (sp+0xc).
        c.cycles += 5;
        c.mtc1(0, 1);
        c.c_eq_s(0, 1);
        if c.fcc() {
            return false;
        }
        c.cycles += 7;
        c.lwc1(0, gp.wrapping_sub(0x7e18));
        c.lwc1(2, sp0 + 0x8);
        c.add_s(12, 20, 0);
        c.c_lt_s(12, 2);
        if !c.fcc() {
            c.cycles += 5;
            c.lwc1(0, sp0 + 0xc);
            c.c_lt_s(12, 0);
            if !c.fcc() {
                return false;
            }
            c.cycles += 6;
            c.lwc1(0, gp.wrapping_sub(0x7e14));
            c.sub_s(0, 2, 0);
            c.c_lt_s(0, 1);
            if !c.fcc() {
                return false;
            }
            c.cycles += 1;
        }
        c.swc1(1, ai.wrapping_add(FLIP));
        c.cycles += 1;
        c.swc1(1, ai.wrapping_add(SPIN));
        true
    }
}

// ---------------------------------------------------------------------------
// __ieee754_logf (0x40e550, newlib e_logf.c).

// ---------------------------------------------------------------------------
// ComputerActorRider_ThinkPrewind (0x10aa70, src/seg/seg_1218.cpp).

/// `VF4.x = |VF3|` (the compiled VU0 length: dot product, sqrt into Q).
pub(crate) fn vu0_length_vf3(c: &mut Cpu) {
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
}

// ------------------------------------------------------------ PATH_Update

// ------------------------------------------------ Rider_TryEnterBoardPress

// --------------------------------------------------------- SNDMIDI_Service

/// `sx(a + b)` on the low words (`addu`).
#[inline(always)]
pub(crate) fn add32(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

// ---------------------------------------------------------------------------
// libpad.

pub(crate) mod get_object_slot32 {

    /// `gp+0x25fc`: the default arguments are initialised.
    pub const GP_DEFAULTS_READY: u32 = 0x25fc;

    /// The default arguments (12 bytes at 0x4fbc00 = 0x500000 - 0x4400):
    /// object id -1, time -1.0, a byte at +8.
    pub const DEFAULTS_HI: u64 = 0x0050_0000;

    pub const DEFAULTS: u32 = 0x004f_bc00;

    /// `gp+0xba8`: the declared argument types (2 = float).
    pub const GP_ARG_TYPES: u32 = 0xba8;

    pub const TYPE_FLOAT: u64 = 2;

    /// `gp+0x16c8`: the script object manager (`**mgr + 8`: the per-class
    /// tables, `+0x1c` of a class: the handle table); `gp+0xce8`: the
    /// world (`+0x290`: the player object, for id -1).
    pub const GP_OBJECT_MAN: u32 = 0x16c8;

    pub const GP_WORLD: u32 = 0xce8;

    pub const WORLD_PLAYER: u32 = 0x290;

    /// `gp-0x3368`: 1/30 (frames to seconds).
    pub const GP_FRAME_TIME: u32 = 0x3368;

    /// `EA_MemCopy(dst, src, n)` and `LunoVMRegister_AsInt(reg)` (through
    /// the table).
    pub const MEM_COPY: u32 = 0x003e_6574;

    pub const REGISTER_AS_INT: u32 = 0x0022_6610;
}

pub(crate) mod libm_wrap {
    use super::*;

    /// `_LIB_VERSION` (-1 `_IEEE_`, 0 `_SVID_`, 2 `_POSIX_`), at 0x499688.
    pub const LIB_VERSION: u32 = 0x0049_9688;

    /// The name string "expf" the exception record points at.
    pub const EXPF_NAME: u32 = 0x0049_9088;

    /// `HUGE` (SVID overflow result, a double).
    pub const SVID_HUGE: u32 = 0x0049_9090;

    /// `HUGE_VAL` (a double).
    pub const HUGE_VAL: u32 = 0x0049_9680;

    /// `struct exception` on the frame: type, name, arg1, arg2, retval, err.
    pub const EXC_TYPE: u32 = 0x0;

    pub const EXC_NAME: u32 = 0x4;

    pub const EXC_ARG1: u32 = 0x8;

    pub const EXC_ARG2: u32 = 0x10;

    pub const EXC_RETVAL: u32 = 0x18;

    pub const EXC_ERR: u32 = 0x20;

    pub const IEEE754_EXPF: Callee = Callee {
        addr: 0x0040_e048,
        f: ee::s15::__ieee754_expf,
    };

    pub const FINITEF: Callee = Callee {
        addr: 0x0040_f8c0,
        f: ee::s15::finitef,
    };

    pub const EXTENDSFDF2: Callee = Callee {
        addr: 0x0041_3af8,
        f: ee::s15::__extendsfdf2,
    };

    pub const MATHERR: Callee = Callee {
        addr: 0x0040_f878,
        f: ee::s15::matherr,
    };

    pub const GETREENT: Callee = Callee {
        addr: 0x0041_5fb8,
        f: ee::s15::__getreent,
    };

    pub const TRUNCDFSF2: Callee = Callee {
        addr: 0x0041_27a8,
        f: ee::s15::__truncdfsf2,
    };
}

pub(crate) mod libpad {}

pub(crate) mod cruise {}

/// `LunoVMRegister* WScriptFn_GetObjectSlot32(LunoVMRegister* ret, int n,
/// Arg* args)` (0x3019c8): script function. The arguments (object id,
/// time) start from the defaults (-1, -1.0) and take each passed argument
/// `{idx, val, _, type}` (an int passed for a float slot is converted). The
/// object is the player for id -1, else looked up by class (low byte) and
/// handle (the rest). Answers, as an int register, the object's
/// controller's virtual `+0x100` (slot 32) called with `time / 30`, or 0
/// without a controller or object. Frame 0x70 (s0-s3; the arguments at
/// +0x10).
pub fn wscript_fn_get_object_slot32(c: &mut Cpu) {
    use get_object_slot32::*;
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x70);
        let gp = c.g[GP][0] as u32;
        let ready = c.lw(gp.wrapping_add(GP_DEFAULTS_READY));
        c.g[V0][0] = ready;
        frame.save(c, S3, 0x30);
        frame.save(c, S1, 0x50);
        let args = c.g[A2][0];
        c.g[S3][0] = args;
        frame.save(c, S2, 0x40);
        let ret = c.g[A0][0];
        c.g[S1][0] = ret;
        frame.save(c, S0, 0x60);
        let n = c.g[A1][0];
        c.g[S2][0] = n;
        frame.save_ra(c, 0x20);
        c.g[A2][0] = DEFAULTS_HI;
        if ready == 0 {
            // First use: defaults = { -1, -1.0f, (byte kept) }.
            c.cycles += 12;
            c.g[V1][0] = sx(DEFAULTS);
            c.g[V0][0] = u64::MAX;
            let b = c.lbu(DEFAULTS.wrapping_add(0x8));
            c.g[A1][0] = b;
            c.g[AT][0] = 0xffff_ffff_bf80_0000;
            c.mtc1(AT, 0);
            c.g[A0][0] = 1;
            c.sw(DEFAULTS, u64::MAX);
            c.sb(DEFAULTS.wrapping_add(0x8), b);
            c.swc1(0, DEFAULTS.wrapping_add(0x4));
            c.sw(gp.wrapping_add(GP_DEFAULTS_READY), 1);
            c.sb(sp(c), b);
        }

        // buf (sp+0x10) = defaults.
        c.cycles += 10;
        c.g[V0][0] = u64::MAX;
        let buf = sp(c).wrapping_add(0x10);
        c.g[S0][0] = sx(buf);
        c.g[A1][0] = sx(DEFAULTS);
        c.g[A2][0] = 0xc;
        c.sw(buf, u64::MAX);
        c.g[A0][0] = sx(buf);
        call_ptr(c, MEM_COPY, 0x0030_1a48)?;
        c.g[A2][0] = args;
        if (n as i64) > 0 {
            // Each passed argument into its slot.
            c.cycles += 4;
            c.g[A1][0] = n;
            c.g[T0][0] = sx(gp.wrapping_add(GP_ARG_TYPES));
            c.g[A3][0] = TYPE_FLOAT;
            loop {
                c.cycles += 8;
                let arg = c.g[A2][0] as u32;
                let idx = c.lw(arg);
                let ty = c.lw(arg.wrapping_add(0xc));
                c.g[V1][0] = ty;
                let off = (idx as u32) << 2;
                let slot = buf.wrapping_add(off);
                c.g[A0][0] = sx(slot);
                let declared = c.lw((c.g[T0][0] as u32).wrapping_add(off));
                c.g[V0][0] = declared;
                if ty != declared && declared == TYPE_FLOAT {
                    c.cycles += 6;
                    c.lwc1(0, arg.wrapping_add(0x4));
                    c.cvt_s_w(0, 0);
                    c.swc1(0, slot);
                } else {
                    if ty != declared {
                        c.cycles += 2;
                    }
                    c.cycles += 1;
                    let val = c.lw(arg.wrapping_add(0x4));
                    c.g[V0][0] = val;
                    c.sw(slot, val);
                }
                c.cycles += 3;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(1));
                c.g[A2][0] = sx(arg.wrapping_add(0x10));
                if c.g[A1][0] == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0030_1a60);
                }
            }
        }

        // The object: the player for id -1, else class table[id & 0xff],
        // handle table[id >> 8] >> 8, times 4.
        c.cycles += 4;
        let buf = c.g[S0][0] as u32;
        let id = c.lw(buf);
        c.g[A2][0] = id;
        c.g[V0][0] = !id;
        let man = c.lw(gp.wrapping_add(GP_OBJECT_MAN));
        c.g[A1][0] = man;
        let obj = if id == u64::MAX {
            c.cycles += 3;
            let world = c.lw(gp.wrapping_add(GP_WORLD));
            c.g[V0][0] = world;
            c.lw((world as u32).wrapping_add(WORLD_PLAYER))
        } else {
            c.cycles += 8;
            let class_off = ((id & 0xff) as u32) << 2;
            c.g[V0][0] = sx(class_off);
            let m = c.lw(man as u32);
            c.g[V1][0] = m;
            let tables = c.lw((m as u32).wrapping_add(0x8));
            c.g[A0][0] = tables;
            let entry = class_off.wrapping_add(tables as u32);
            c.g[V0][0] = sx(entry);
            let class = c.lw(entry);
            c.g[V1][0] = class;
            c.g[V0][0] = sx((id as u32) >> 8);
            let mut obj = 0;
            if class != 0 {
                c.cycles += 7;
                let handles = c.lw((class as u32).wrapping_add(0x1c));
                c.g[A0][0] = handles;
                let h = ((id as u32) >> 8) << 2;
                c.g[V0][0] = sx(h.wrapping_add(handles as u32));
                let word = c.lw(h.wrapping_add(handles as u32));
                c.g[V1][0] = word;
                let index = (word as u32) >> 8;
                obj = sx(index << 2);
                if index == 0 {
                    c.g[V0][0] = obj;
                }
            }
            if obj == 0 {
                c.cycles += 1;
            }
            obj
        };
        c.g[V0][0] = obj;

        c.cycles += 2;
        if obj == 0 {
            // No object: 0.
            c.g[V0][0] = 1;
            c.cycles += 4;
            c.g[A0][0] = ret;
            c.sw((ret as u32).wrapping_add(0x8), 1);
            call_ptr(c, REGISTER_AS_INT, 0x0030_1b64)?;
            c.sw(c.g[V0][0] as u32, 0);
        } else {
            c.cycles += 3;
            let ctrl = c.lw((obj as u32).wrapping_add(0xc));
            c.g[A1][0] = ctrl;
            c.lwc1(0, buf.wrapping_add(0x4));
            let value = if ctrl != 0 {
                // ctrl->vslot32(time / 30).
                c.cycles += 9;
                let vt = c.lw((ctrl as u32).wrapping_add(0xc));
                c.g[V1][0] = vt;
                c.lwc1(12, gp.wrapping_sub(GP_FRAME_TIME));
                let slot = crate::call::VSlot::read(c, vt, 0x100);
                c.g[A0][0] = slot.delta;
                c.mul_s(12, 0, 12);
                c.g[V0][0] = slot.func;
                c.g[A0][0] = slot.this(ctrl);
                call_ptr(c, slot.func as u32, 0x0030_1b34)?;
                c.g[V0][0]
            } else {
                c.cycles += 1;
                0
            };
            c.g[S0][0] = value;
            c.cycles += 6;
            c.g[V0][0] = 1;
            c.g[A0][0] = ret;
            c.sw((ret as u32).wrapping_add(0x8), 1);
            call_ptr(c, REGISTER_AS_INT, 0x0030_1b50)?;
            c.sw(c.g[V0][0] as u32, value);
        }

        c.cycles += 8;
        c.g[V0][0] = ret;
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `float expf(float x)` (0x40d758), newlib's `w_expf.c` wrapper: compute
/// `__ieee754_expf(x)`; unless `_LIB_VERSION` is `_IEEE_` or `x` is not
/// finite, report overflow (`x > 88.72284`, type 3) or underflow (`x <
/// -103.97208`, type 4) through `matherr` / `errno = ERANGE` (POSIX skips
/// `matherr`) and return the exception's (double) result as a float.
pub fn expf(c: &mut Cpu) {
    use libm_wrap::*;
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x70);
        frame.save_fpr(c, 20, 0x60);
        c.mov_s(20, 12);
        let a = frame.at(c, 0x40);
        c.sd(a, c.g[S1][0]);
        let a = frame.at(c, 0x30);
        c.sd(a, c.g[S0][0]);
        frame.save_fpr(c, 21, 0x68);
        frame.save_ra(c, 0x50);
        c.g[S1][0] = 0x004a_0000;
        IEEE754_EXPF.call(c, 0x0040_d77c)?;
        c.g[S0][0] = c.lw(LIB_VERSION);
        c.g[V0][0] = u64::MAX;
        let ieee = c.g[S0][0] == c.g[V0][0];
        c.mov_s(21, 0); // the result
        'checked: {
            if ieee {
                break 'checked;
            }
            c.cycles += 4;
            c.mov_s(12, 20);
            FINITEF.call(c, 0x0040_d794)?;
            let finite = c.g[V0][0] != 0;
            c.mov_s(0, 21);
            if !finite {
                break 'checked;
            }
            let version = c.g[S0][0];
            // The error path: the exception record is filled, then
            // matherr (unless POSIX) and errno.
            let posix;
            c.cycles += 7;
            c.g[AT][0] = 0x42b1_7180; // 88.72284
            c.mtc1(AT, 0);
            c.c_lt_s(0, 20);
            let overflow = c.fcc();
            c.g[V0][0] = 0x004a_0000;
            if overflow {
                c.cycles += 10;
                c.g[V1][0] = 3;
                c.g[V0][0] = sx(EXPF_NAME);
                let sp0 = sp(c);
                c.sw(sp0 + EXC_TYPE, c.g[V1][0]);
                c.sw(sp0 + EXC_NAME, c.g[V0][0]);
                c.mov_s(12, 20);
                c.sw(sp0 + EXC_ERR, 0);
                EXTENDSFDF2.call(c, 0x0040_d7d4)?;
                let sp0 = sp(c);
                c.sd(sp0 + EXC_ARG1, c.g[V0][0]);
                c.sd(sp0 + EXC_ARG2, c.g[V0][0]);
                if version != 0 {
                    c.cycles += 3;
                    c.g[V0][0] = 0x004a_0000;
                    c.g[V1][0] = c.ld(HUGE_VAL);
                    c.sd(sp0 + EXC_RETVAL, c.g[V1][0]);
                } else {
                    c.cycles += 4;
                    c.g[AT][0] = 0x004a_0000;
                    c.g[V0][0] = c.ld(SVID_HUGE);
                    c.sd(sp0 + EXC_RETVAL, c.g[V0][0]);
                }
                c.cycles += 4;
                c.g[V1][0] = c.lw(r32(c, S1).wrapping_sub(0x6978));
                c.g[V0][0] = 2;
                posix = c.g[V1][0] == c.g[V0][0];
                if !posix {
                    c.cycles += 2;
                }
            } else {
                c.cycles += 7;
                c.g[AT][0] = 0xffff_ffff_c2cf_f1b5; // -103.97208
                c.mtc1(AT, 0);
                c.c_lt_s(20, 0);
                let underflow = c.fcc();
                c.g[V1][0] = 4;
                if !underflow {
                    c.cycles += 1;
                    c.mov_s(0, 21);
                    break 'checked;
                }
                c.cycles += 12;
                c.g[V0][0] = sx(EXPF_NAME);
                let sp0 = sp(c);
                c.sw(sp0 + EXC_TYPE, c.g[V1][0]);
                c.sw(sp0 + EXC_NAME, c.g[V0][0]);
                c.mov_s(12, 20);
                c.sw(sp0 + EXC_ERR, 0);
                EXTENDSFDF2.call(c, 0x0040_d848)?;
                let sp0 = sp(c);
                c.g[V1][0] = 0;
                c.sd(sp0 + EXC_ARG1, c.g[V0][0]);
                c.sd(sp0 + EXC_RETVAL, c.g[V1][0]);
                c.g[V1][0] = 2;
                posix = c.g[S0][0] == c.g[V1][0];
                c.sd(sp0 + EXC_ARG2, c.g[V0][0]);
            }
            let mut set_errno = posix;
            if !posix {
                c.cycles += 4;
                c.g[A0][0] = c.g[SP][0];
                MATHERR.call(c, 0x0040_d868)?;
                let handled = c.g[V0][0] != 0;
                c.g[V0][0] = c.lw(sp(c) + EXC_ERR);
                set_errno = !handled;
            }
            if set_errno {
                // errno = ERANGE.
                c.cycles += 5;
                GETREENT.call(c, 0x0040_d878)?;
                c.g[V1][0] = 0x22;
                c.sw(r32(c, V0), c.g[V1][0]);
                c.g[V0][0] = c.lw(sp(c) + EXC_ERR);
            }
            c.cycles += 2;
            if c.g[V0][0] != 0 {
                // errno = exc.err.
                c.cycles += 4;
                GETREENT.call(c, 0x0040_d894)?;
                c.g[V1][0] = c.lw(sp(c) + EXC_ERR);
                c.sw(r32(c, V0), c.g[V1][0]);
            }
            c.cycles += 4;
            c.g[A0][0] = c.ld(sp(c) + EXC_RETVAL);
            TRUNCDFSF2.call(c, 0x0040_d8a4)?;
            frame.restore_ra(c, 0x50);
            return finish(c, frame);
        }
        c.cycles += 1;
        frame.restore_ra(c, 0x50);
        finish(c, frame)
    });

    /// The shared epilogue (ra already reloaded).
    fn finish(c: &mut Cpu, frame: Frame) -> crate::call::Flow {
        c.cycles += 6;
        let a = frame.at(c, 0x40);
        c.g[S1][0] = c.ld(a);
        let a = frame.at(c, 0x30);
        c.g[S0][0] = c.ld(a);
        frame.restore_fpr(c, 21, 0x68);
        frame.restore_fpr(c, 20, 0x60);
        frame.close(c);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// ComputerActorRider_FindBoardPressMarker (0x10bbf8)

/// Computer rider: its rider (+0x18); rider: the course query object
/// (+0xab8) and the track position (+0x4c0) and distance (+0x4c4).
pub(crate) const CAR_RIDER: u32 = 0x18;

pub(crate) const RIDER_QUERY: u32 = 0xab8;

pub(crate) const RIDER_TRACK_POS: u32 = 0x4c0;

pub(crate) const RIDER_TRACK_DIST: u32 = 0x4c4;

/// The query object's vtable pointer (+0x34) and its "markers in range"
/// slot `{delta, fn}` at +0x8.
pub(crate) const QUERY_VTABLE: u32 = 0x34;

pub(crate) const QUERY_VT_MARKERS: u32 = 0x8;

/// Marker hits on the stack: 12 of 0x10 bytes `{type, value, ..}`.
pub(crate) const MAX_HITS: u64 = 12;

pub(crate) const HIT_SIZE: u32 = 0x10;

pub(crate) const MARKER_BOARD_PRESS: u64 = 0x13;

/// `bool ComputerActorRider_FindBoardPressMarker(ComputerActorRider* self,
/// int* press)` (0x10bbf8): ask the course for up to 12 markers between the
/// rider's track position and 50 units ahead; on the first board-press
/// marker (type 0x13) store whether its value is positive and return 1,
/// else `*press = 0` and return 0. The scan keeps its state in the
/// original's registers (v1 cursor, a0 index, a1 count) across the
/// back-edge event check.
pub fn computer_actor_rider_find_board_press_marker(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 22;
        let frame = Frame::open(c, 0xe0);
        c.g[AT][0] = 0x4248_0000;
        let ahead = FpuF32(0x4248_0000);
        c.f[0] = ahead.0;
        frame.save(c, S0, 0xd0);
        c.g[A2][0] = MAX_HITS;
        frame.save_ra(c, 0xc0);
        c.g[S0][0] = c.g[A1][0];
        c.g[A1][0] = c.g[SP][0];
        c.g[V0][0] = Addr(c.g[A0][0] as u32).off(CAR_RIDER).lw(c);
        let rider = Addr(c.g[V0][0] as u32);
        c.g[A3][0] = rider.off(RIDER_QUERY).lw(c);
        let query = c.g[A3][0] as u32;
        let dist = rider.off(RIDER_TRACK_DIST).read_fpu(c);
        c.g[V1][0] = Addr(query).off(QUERY_VTABLE).lw(c);
        let vt = Addr(c.g[V1][0] as u32);
        c.f[12] = rider.off(RIDER_TRACK_POS).read_fpu(c).0;
        c.f[13] = (dist + ahead).0;
        let delta = vt.off(QUERY_VT_MARKERS).lh(c) as u32;
        c.g[V0][0] = vt.off(QUERY_VT_MARKERS + 4).lw(c);
        c.g[A0][0] = sx(query.wrapping_add(delta));
        let markers = c.g[V0][0] as u32;
        call_ptr(c, markers, 0x0010_bc40)?;
        c.g[A1][0] = c.g[V0][0];
        let press = Addr(c.g[S0][0] as u32);
        press.sw(c, 0);
        c.g[A0][0] = 0;
        let mut found = false;
        if (c.g[A1][0] as i64) > 0 {
            c.cycles += 2;
            c.g[A2][0] = MARKER_BOARD_PRESS;
            c.g[V1][0] = c.g[SP][0];
            loop {
                c.cycles += 3;
                let hit = Addr(c.g[V1][0] as u32);
                c.g[V0][0] = hit.lw(c);
                if c.g[V0][0] == c.g[A2][0] {
                    c.cycles += 5;
                    let value = hit.off(4).lw(c);
                    c.g[V0][0] = 1;
                    c.g[V1][0] = (0 < value as i64) as u64;
                    let v = c.g[V1][0];
                    press.sw(c, v);
                    found = true;
                    break;
                }
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(1));
                c.cycles += 3;
                c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[V1][0] = sx(hit.0.wrapping_add(HIT_SIZE));
                if c.g[V0][0] == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0010_bc58);
                }
            }
        }
        if !found {
            c.cycles += 1;
            c.g[V0][0] = 0;
        }
        c.cycles += 4;
        frame.restore(c, S0, 0xd0);
        frame.restore_ra(c, 0xc0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// EATimer_Rcnt1Handler (0x3e4db8)

/// EE timer 1 registers.
pub(crate) const T1_COUNT: u32 = 0x1000_0800;

pub(crate) const T1_MODE: u32 = 0x1000_0810;

pub(crate) const T1_COMP: u32 = 0x1000_0820;

/// T1_MODE: clear the compare interrupt flag (write 1).
pub(crate) const T1_MODE_EQUF: u64 = 0x400;

/// EATimer state: the 8 tick callbacks, tick counters, period (halfword)
/// and the "in callback" flag.
pub(crate) const EATIMER_CALLBACKS: u32 = 0x0045_0da8;

pub(crate) const EATIMER_TICKS: u32 = 0x0045_0dcc;

pub(crate) const EATIMER_TICKS2: u32 = 0x0045_0dd0;

pub(crate) const EATIMER_PERIOD: u32 = 0x0045_0de0;

pub(crate) const EATIMER_IN_CALLBACK: u32 = 0x0045_0de4;

// ---------------------------------------------------------------------- logf

// -------------------------------------- ComputerActorRider_CruiseChaseRider

/// `void ComputerActorRider_CruiseChaseRider(ComputerActorRider* self,
/// ControlInput* pad)` (0x100f88): the "chase a rider" cruise step. With
/// the target rider (AI rider slot `self+0xe70`) and the record of that
/// slot in the model (`model + slot*0x24`: distance +8, heading +0xc):
///
/// - heading difference to the target wrapped to [-pi, pi]; own and
///   target speeds (the target's velocity from its path interface, vtable
///   +0x10 at `+0x6c0`);
/// - behind (|angle| > pi/2): steer at the path, boost when slower than
///   the target, else cruise-crouch;
/// - otherwise the "close enough" angle `atan(150 / d)` (pi/2 at d == 0,
///   +pi when d < 0): outside it, or not faster than the target, steer and
///   crouch; else when the target is ready (vtable +0x48), re-select the AI
///   path if both follow the same one, then steer and crouch;
/// - pack the steering (`* 31`, 6 bits at bit 20) into the pad flags, then
///   resolve the jump state as the other cruise steps do.
///
/// The original's blocks are laid out in address order and entered by
/// falling out of the previous one; each `'b_…` label is one of them.
pub fn computer_actor_rider_cruise_chase_rider(c: &mut Cpu) {
    use crate::game::ai::computer::{cruise, jump_desc_copy, vu0_length_sq};
    const SELECT_AI_PATH: Callee = Callee {
        addr: 0x0011_2a50,
        f: ee::s00::Rider_SelectAIPath,
    };
    /// `float Math_Atan(float)`.
    const MATH_ATAN: u32 = 0x0031_c228;
    /// Rider fields.
    const R_MODEL: u32 = 0x18;
    const R_MARKER_DIST: u32 = 0xdf0;
    const R_TARGET: u32 = 0xe70;
    const R_JUMP_STATE: u32 = 0xf38;
    /// Rider-slot record in the model: `0x24` bytes, distance and heading.
    const REC_SIZE: u64 = 0x24;
    const REC_DIST: u32 = 0x8;
    const REC_HEADING: u32 = 0xc;
    /// Model fields: heading, velocity, followed AI path.
    const M_HEADING: u32 = 0x4cc;
    const M_VELOCITY: u32 = 0x1e0;
    const M_AI_PATH: u32 = 0xab8;
    /// The target rider entry's path interface (`{delta, fn}` slots).
    const E_IFACE: u32 = 0x6c0;
    const IFACE_GET_VELOCITY: u32 = 0x10;
    const IFACE_READY: u32 = 0x48;
    /// The jump descriptors (`0x450000 - 0x30e0`).
    const JUMP_DESCS: u32 = 0x0044_0000 - 0x30e0;
    let gp_lit = |c: &Cpu, off: u32| r32(c, GP).wrapping_sub(off);
    guest(c, |c| {
        c.cycles += 39;
        let frame = Frame::open(c, 0xc0);
        let a = gp_lit(c, 0x7fa8);
        c.lwc1(0, a); // 1 / 2pi
        frame.save(c, S0, 0x80);
        frame.save(c, S2, 0x60);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S4, 0x40);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S1, 0x70);
        c.g[S4][0] = REC_SIZE;
        frame.save(c, S3, 0x50);
        frame.save_ra(c, 0x30);
        frame.save_fpr(c, 24, 0xb0);
        frame.save_fpr(c, 23, 0xa8);
        frame.save_fpr(c, 22, 0xa0);
        frame.save_fpr(c, 21, 0x98);
        frame.save_fpr(c, 20, 0x90);
        let this = r32(c, S0);
        c.g[V0][0] = Addr(gp_lit(c, 0x848)).lw(c);
        c.g[A0][0] = Addr(this).off(R_TARGET).lw(c);
        c.g[A2][0] = Addr(this).off(R_MODEL).lw(c);
        c.mult(0, A0, A0, S4);
        c.g[AT][0] = 0x3f00_0000;
        c.mtc1(1, 3); // 0.5
        c.lwc1(2, r32(c, A2).wrapping_add(M_HEADING));
        c.g[A1][0] = Addr(r32(c, V0)).off(0x84).lw(c);
        c.g[V1][0] = Addr(this).off(R_TARGET).lw(c);
        c.g[A0][0] = abi::addu(c.g[A2][0], c.g[A0][0]);
        c.g[V0][0] = Addr(r32(c, A1)).off(0xc).lw(c);
        c.lwc1(1, r32(c, A0).wrapping_add(REC_HEADING));
        c.g[V1][0] = sx(r32(c, V1) << 2);
        c.g[V0][0] = abi::addu(c.g[V0][0], c.g[V1][0]);
        c.sub_s(1, 1, 2);
        c.g[S1][0] = Addr(r32(c, V0)).off(0x28).lw(c);
        // floor(diff / 2pi + 0.5)
        c.mul_s(0, 1, 0);
        c.add_s(0, 0, 3);
        c.cvt_w_s(2, 0);
        c.cvt_s_w(2, 2);
        c.c_lt_s(0, 2);
        if c.fcc() {
            c.cycles += 3;
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 0);
            c.sub_s(2, 2, 0);
        }

        'b_101200: {
            'b_1011a4: {
                'b_101190: {
                    'b_1010fc: {
                        c.cycles += 37;
                        let a = gp_lit(c, 0x7fa4);
                        c.lwc1(0, a); // 2pi
                        c.lqc2(3, r32(c, A2).wrapping_add(M_VELOCITY));
                        vu0_length_sq(c);
                        c.cfc2(V0, 22);
                        c.mtc1(V0, 24); // own speed
                        let entry = r32(c, S1);
                        c.g[V1][0] = Addr(entry).off(E_IFACE).lw(c);
                        c.g[A1][0] = sx(entry.wrapping_add(E_IFACE));
                        c.mul_s(0, 2, 0);
                        c.g[S3][0] = c.g[A1][0];
                        let vt = r32(c, V1);
                        c.g[A0][0] = Addr(vt).off(IFACE_GET_VELOCITY).lh(c);
                        c.g[V0][0] = Addr(vt).off(IFACE_GET_VELOCITY + 4).lw(c);
                        c.sub_s(22, 1, 0); // the wrapped angle
                        let target = r32(c, V0);
                        c.g[A0][0] = abi::addu(c.g[A1][0], c.g[A0][0]);
                        call_ptr(c, target, 0x0010_1080)?;
                        c.mtc1(0, 21); // steer = 0
                        let a = gp_lit(c, 0x7fa0);
                        c.lwc1(1, a); // pi/2
                        c.abs_s(0, 22);
                        c.lqc2(3, r32(c, V0));
                        vu0_length_sq(c);
                        c.cfc2(V1, 22);
                        c.mtc1(V1, 23); // target speed
                        c.c_lt_s(1, 0);
                        let behind = c.fcc();
                        c.g[A0][0] = c.g[SP][0];
                        if !behind {
                            break 'b_1010fc;
                        }
                        c.cycles += 9;
                        c.g[A1][0] = c.g[S0][0];
                        cruise::GET_STEER_TARGET.call(c, 0x0010_10cc)?;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[A1][0] = c.g[SP][0];
                        cruise::COMPUTE_STEER.call(c, 0x0010_10d8)?;
                        c.c_lt_s(24, 23);
                        let slower = c.fcc();
                        c.mov_s(21, 0);
                        if !slower {
                            break 'b_101190;
                        }
                        c.cycles += 5;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[A1][0] = c.g[S2][0];
                        cruise::CROUCH_AND_BOOST.call(c, 0x0010_10f4)?;
                        break 'b_101200;
                    }
                    // Ahead: the "close enough" angle from the distance.
                    'b_101178: {
                        'b_101154: {
                            'b_101128: {
                                c.cycles += 8;
                                c.g[V0][0] = Addr(this).off(R_TARGET).lw(c);
                                c.g[V1][0] = Addr(this).off(R_MODEL).lw(c);
                                c.mult(0, V0, V0, S4);
                                c.g[V1][0] = abi::addu(c.g[V1][0], c.g[V0][0]);
                                c.lwc1(20, r32(c, V1).wrapping_add(REC_DIST));
                                c.c_eq_s(20, 21);
                                if !c.fcc() {
                                    break 'b_101128;
                                }
                                c.cycles += 3;
                                let a = gp_lit(c, 0x7f9c);
                                c.lwc1(1, a); // pi/2
                                break 'b_101154;
                            }
                            c.cycles += 9;
                            c.g[AT][0] = 0x4316_0000; // 150.0
                            c.mtc1(1, 12);
                            c.div_s(12, 12, 20);
                            call_ptr(c, MATH_ATAN, 0x0010_113c)?;
                            c.c_lt_s(20, 21);
                            let negative = c.fcc();
                            c.mov_s(1, 0);
                            if negative {
                                c.cycles += 2;
                                let a = gp_lit(c, 0x7f98);
                                c.lwc1(0, a); // pi
                                c.add_s(1, 1, 0);
                            }
                        }
                        c.cycles += 5;
                        c.abs_s(0, 22);
                        c.c_lt_s(1, 0);
                        let outside = c.fcc();
                        c.g[A0][0] = c.g[SP][0];
                        if outside {
                            break 'b_101178;
                        }
                        c.cycles += 4;
                        c.c_le_s(24, 23);
                        if !c.fcc() {
                            // Faster than the target: ask whether it is ready.
                            c.g[V1][0] = Addr(r32(c, S1)).off(E_IFACE).lw(c);
                            break 'b_1011a4;
                        }
                    }
                    c.cycles += 6;
                    c.g[A1][0] = c.g[S0][0];
                    cruise::GET_STEER_TARGET.call(c, 0x0010_1180)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[SP][0];
                    cruise::COMPUTE_STEER.call(c, 0x0010_118c)?;
                    c.mov_s(21, 0);
                }
                c.cycles += 5;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S2][0];
                cruise::SET_CRUISE_CROUCH.call(c, 0x0010_119c)?;
                break 'b_101200;
            }
            c.cycles += 6;
            let vt = r32(c, V1);
            c.g[A0][0] = Addr(vt).off(IFACE_READY).lh(c);
            c.g[V0][0] = Addr(vt).off(IFACE_READY + 4).lw(c);
            let target = r32(c, V0);
            c.g[A0][0] = abi::addu(c.g[S3][0], c.g[A0][0]);
            call_ptr(c, target, 0x0010_11b4)?;
            if c.g[V0][0] == 0 {
                break 'b_101200;
            }
            c.cycles += 5;
            c.g[A0][0] = Addr(this).off(R_MODEL).lw(c);
            c.g[V1][0] = Addr(r32(c, S1)).off(M_AI_PATH).lw(c);
            c.g[V0][0] = Addr(r32(c, A0)).off(M_AI_PATH).lw(c);
            if c.g[V1][0] == c.g[V0][0] {
                // Both follow the same AI path: pick another.
                c.cycles += 3;
                c.g[A1][0] = 0;
                SELECT_AI_PATH.call(c, 0x0010_11d8)?;
            }
            c.g[A0][0] = c.g[SP][0];
            c.cycles += 9;
            c.g[A1][0] = c.g[S0][0];
            cruise::GET_STEER_TARGET.call(c, 0x0010_11e4)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[SP][0];
            cruise::COMPUTE_STEER.call(c, 0x0010_11f0)?;
            c.mov_s(21, 0);
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[S2][0];
            cruise::SET_CRUISE_CROUCH.call(c, 0x0010_1200)?;
        }

        // Pack the steering, then the jump state.
        'b_1012dc: {
            c.cycles += 24;
            c.g[AT][0] = 0x41f8_0000; // 31.0
            c.mtc1(1, 0);
            c.g[V0][0] = 0xffff_ffff_fc0f_0000;
            let pad = r32(c, S2);
            c.g[V1][0] = Addr(pad).lw(c);
            c.g[V0][0] |= 0xffff;
            c.mul_s(0, 21, 0);
            let sp0 = sp(c);
            Addr(sp0).off(0x24).sw(c, 0);
            c.g[V1][0] &= c.g[V0][0];
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = sx(this.wrapping_add(R_MARKER_DIST));
            c.g[A2][0] = sx(sp0.wrapping_add(0x10));
            c.cvt_w_s(1, 0);
            c.mfc1(V0, 1);
            c.g[T0][0] = sx(sp0.wrapping_add(0x18));
            c.g[A3][0] = sx(sp0.wrapping_add(0x14));
            c.g[T1][0] = sx(sp0.wrapping_add(0x1c));
            c.g[T2][0] = sx(sp0.wrapping_add(0x20));
            c.g[V0][0] &= 0x3f;
            c.g[V0][0] = sx(r32(c, V0) << 20);
            c.g[V1][0] |= c.g[V0][0];
            let flags = c.g[V1][0];
            Addr(pad).sw(c, flags);
            cruise::FIND_JUMP_MARKER.call(c, 0x0010_1258)?;
            let none = c.g[V0][0] == 0;
            c.g[V0][0] = u64::MAX;
            if !none {
                c.cycles += 9;
                c.g[V1][0] = 0x44_0000;
                Addr(this).off(R_TARGET).sw(c, u64::MAX);
                c.g[A2][0] = sx(JUMP_DESCS);
                jump_desc_copy(c, V0, JUMP_DESCS, 7, 0);
                Addr(this).off(R_JUMP_STATE).sh(c, 0);
                break 'b_1012dc;
            }
            'b_1012d8: {
                c.cycles += 5;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx(sp(c).wrapping_add(0x24));
                cruise::SELECT_TARGET_RIDER.call(c, 0x0010_1290)?;
                let selected = c.g[V0][0] != 0;
                c.g[V0][0] = Addr(sp(c)).off(0x24).lw(c);
                if !selected {
                    c.cycles += 8;
                    c.g[V0][0] = sx(JUMP_DESCS);
                    jump_desc_copy(c, A3, JUMP_DESCS, 0xf, 0x8);
                    c.g[V1][0] = 1;
                    break 'b_1012d8;
                }
                c.cycles += 2;
                let none = c.g[V0][0] == 0;
                c.g[V0][0] = 0x44_0000;
                if none {
                    break 'b_1012dc;
                }
                c.cycles += 6;
                c.g[V1][0] = 3;
                c.g[V0][0] = sx(JUMP_DESCS);
                jump_desc_copy(c, A3, JUMP_DESCS, 0x1f, 0x18);
            }
            c.cycles += 1;
            let state = c.g[V1][0];
            Addr(this).off(R_JUMP_STATE).sh(c, state);
        }
        c.cycles += 13;
        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore(c, S4, 0x40);
        frame.restore_ra(c, 0x30);
        frame.restore_fpr(c, 24, 0xb0);
        frame.restore_fpr(c, 23, 0xa8);
        frame.restore_fpr(c, 22, 0xa0);
        frame.restore_fpr(c, 21, 0x98);
        frame.restore_fpr(c, 20, 0x90);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// memcmp (0x415fc8)

/// `int memcmp(const void* a, const void* b, size_t n)` (0x415fc8): when
/// `n >= 16` and both pointers are 16-byte aligned, compare quadwords
/// (`lq`, `pxor`, fold the halves) while they match; the rest (or the
/// first differing quadword) byte by byte. Returns the difference of the
/// first differing bytes (unsigned), or 0.
pub fn memcmp(c: &mut Cpu) {
    const QUAD_LOOP: u32 = 0x0041_5fe0;
    const BYTE_LOOP: u32 = 0x0041_6030;
    c.cycles += 3;
    let short = c.g[A2][0] < 0x10;
    c.g[V0][0] = c.g[A0][0] | c.g[A1][0];
    'bytes: {
        if short {
            break 'bytes;
        }
        c.cycles += 3;
        c.g[V0][0] &= 0xf;
        if c.g[V0][0] != 0 {
            break 'bytes;
        }
        loop {
            c.cycles += 11;
            let a = r32(c, A0);
            let b = r32(c, A1);
            c.lq(3, a);
            c.g[A3][0] = (c.g[A2][0] < 0x20) as u64;
            c.lq(2, b);
            c.g[A0][0] = sx(a.wrapping_add(0x10));
            c.pxor(T0, V0, V1);
            c.g[V0][0] = sx(b.wrapping_add(0x10));
            c.pcpyud(T2, T0, A3);
            c.g[T1][0] = c.g[T2][0] | c.g[T0][0];
            if c.g[T1][0] != 0 {
                // A difference in this quadword: find it byte by byte.
                c.g[A0][0] = sx(r32(c, A0).wrapping_sub(0x10));
                break 'bytes;
            }
            c.g[A1][0] = c.g[V0][0];
            c.cycles += 2;
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(0x10));
            if c.g[A3][0] != 0 {
                break 'bytes;
            }
            if event_due(c) {
                deliver_event_here(c, QUAD_LOOP);
            }
        }
    }
    c.cycles += 5;
    c.g[V0][0] = u64::MAX;
    c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
    if c.g[A2][0] != u64::MAX {
        c.cycles += 2;
        c.g[A3][0] = u64::MAX;
        loop {
            c.cycles += 4;
            let a = r32(c, A0);
            let b = r32(c, A1);
            c.g[V1][0] = Addr(a).lbu(c);
            c.g[V0][0] = Addr(b).lbu(c);
            c.g[A0][0] = sx(a.wrapping_add(1));
            if c.g[V1][0] != c.g[V0][0] {
                c.cycles += 2;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                ret(c);
                return;
            }
            c.cycles += 3;
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(1));
            c.g[A1][0] = sx(b.wrapping_add(1));
            if c.g[A2][0] == c.g[A3][0] {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, BYTE_LOOP);
            }
        }
    }
    c.cycles += 2;
    c.g[V0][0] = 0;
    ret(c);
}

pub(crate) mod sfile {

    /// The header's mutex (an `EAMutex`).
    pub const MUTEX: u32 = 0x4;

    /// Start and end of the chunk buffer.
    pub const BUFFER_START: u32 = 0x30;

    pub const BUFFER_END: u32 = 0x34;

    /// Read state: 2 = stalled waiting for space (set to 1 = reading again).
    pub const READ_STATE: u32 = 0x38;

    pub const STALLED: u64 = 2;

    /// Read sizes for the next request: normal, and after a low-water hit.
    pub const READ_SIZE: u32 = 0x3c;

    pub const READ_SIZE_LOW: u32 = 0x40;

    /// Set when the buffered bytes fell under the low-water mark.
    pub const LOW_WATER_HIT: u32 = 0x48;

    /// Chunk fields: status (-2 = released) and size in bytes.
    pub const CHUNK_STATUS: u32 = 0x0;

    pub const CHUNK_BYTES: u32 = 0x4;

    pub const RELEASED: u64 = 0xffff_ffff_ffff_fffe;
}

pub(crate) mod sfile_callee {
    use super::ee;
    use super::Callee;

    pub const VALIDATE: Callee = Callee {
        addr: 0x003d_fbd0,
        f: ee::s14::f_003dfbd0,
    };

    pub const CONSUME_BYTES: Callee = Callee {
        addr: 0x003d_fc48,
        f: ee::s14::f_003dfc48,
    };

    pub const MUTEX_LOCK: Callee = Callee {
        addr: 0x003e_5700,
        f: ee::s14::f_003e5700,
    };

    pub const MUTEX_UNLOCK: Callee = Callee {
        addr: 0x003e_5760,
        f: ee::s14::f_003e5760,
    };

    pub const ISSUE_READ: Callee = Callee {
        addr: 0x003e_03d0,
        f: ee::s14::f_003e03d0,
    };
}

pub(crate) mod hud_panel {

    // 36.0
}

pub(crate) mod path_track {}

/// `void StreamFile_ReleaseChunk(StreamFile *file, Chunk *chunk)` (0x3e13e8):
/// gives a consumed chunk's bytes back to the stream's ring buffer. Valid
/// file, chunk inside the buffer and not released yet: mark it released,
/// consume its bytes, and if the reader was stalled for space set it reading
/// again (under the file's mutex) and issue the next read.
pub fn stream_file_release_chunk(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        // Out parameters: header at 0(sp), handle at 4(sp).
        c.g[A2][0] = c.g[SP][0] | 0x4;
        c.g[S0][0] = c.g[A1][0];
        frame.save(c, S1, 0x20);
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        sfile_callee::VALIDATE.call(c, 0x003e_1408)?;
        release_chunk_validated(c, frame)?;
        frame.restore(c, S0, 0x30);
        c.cycles += 4;
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// The body of `StreamFile_ReleaseChunk` after `StreamFile_Validate` (s0 =
/// chunk), up to the reload of s0.
pub(crate) fn release_chunk_validated(c: &mut Cpu, frame: Frame) -> Flow {
    use sfile::*;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    // The chunk must lie inside [start, end - 8].
    c.cycles += 5;
    let header = Addr(frame.at(c, 0)).lw(c);
    c.g[A0][0] = header;
    let start = Addr((header as u32).wrapping_add(BUFFER_START)).lw(c);
    c.g[V0][0] = (c.g[S0][0] < start) as u64;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    c.cycles += 5;
    let end = Addr((header as u32).wrapping_add(BUFFER_END)).lw(c);
    c.g[V0][0] = (sx((end as u32).wrapping_sub(8)) < c.g[S0][0]) as u64;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    c.cycles += 4;
    c.g[V0][0] = Addr(r32(c, S0).wrapping_add(CHUNK_STATUS)).lw(c);
    c.g[V1][0] = RELEASED;
    c.g[S1][0] = STALLED;
    if c.g[V0][0] == RELEASED {
        c.cycles += 1;
        return Ok(());
    }
    c.cycles += 10;
    c.g[A1][0] = Addr(r32(c, S0).wrapping_add(CHUNK_BYTES)).lw(c);
    Addr(r32(c, S0).wrapping_add(CHUNK_STATUS)).sw(c, RELEASED);
    sfile_callee::CONSUME_BYTES.call(c, 0x003e_1454)?;
    let header = Addr(frame.at(c, 0)).lw(c);
    c.g[A0][0] = sx((header as u32).wrapping_add(MUTEX));
    sfile_callee::MUTEX_LOCK.call(c, 0x003e_1460)?;
    // s0 = the read state before the change (stalled -> reading).
    let header = Addr(frame.at(c, 0)).lw(c);
    c.g[V1][0] = header;
    c.g[S0][0] = Addr((header as u32).wrapping_add(READ_STATE)).lw(c);
    if c.g[S0][0] == c.g[S1][0] {
        c.cycles += 3;
        c.g[V0][0] = 1;
        Addr((header as u32).wrapping_add(READ_STATE)).sw(c, 1);
    }
    let header = Addr(frame.at(c, 0)).lw(c);
    c.cycles += 4;
    c.g[A0][0] = sx((header as u32).wrapping_add(MUTEX));
    sfile_callee::MUTEX_UNLOCK.call(c, 0x003e_1484)?;
    let was_stalled = c.g[S0][0] == c.g[S1][0];
    // The caller's s0 comes back before the read is issued (IssueRead's
    // prologue saves that value); the caller's own reload repeats it.
    frame.restore(c, S0, 0x30);
    if !was_stalled {
        return Ok(());
    }
    // Was stalled: issue the next read.
    c.cycles += 4;
    let header = Addr(frame.at(c, 0)).lw(c);
    c.g[A0][0] = header;
    c.g[V0][0] = Addr((header as u32).wrapping_add(LOW_WATER_HIT)).lw(c);
    if c.g[V0][0] == 0 {
        c.cycles += 2;
        c.g[A1][0] = Addr((header as u32).wrapping_add(READ_SIZE)).lw(c);
        sfile_callee::ISSUE_READ.call(c, 0x003e_14b4)?;
        c.cycles += 1;
    } else {
        c.cycles += 4;
        c.g[A1][0] = Addr((header as u32).wrapping_add(READ_SIZE_LOW)).lw(c);
        sfile_callee::ISSUE_READ.call(c, 0x003e_14a4)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Rider_ProbeRail (0x1086b8)

/// Rider: the path (`+0x2c`: nodes of 0x20 bytes, position then rotation).
pub(crate) const PROBE_RAIL_PATH: u32 = 0x780;

/// Rider: the current path node index.
pub(crate) const PROBE_RAIL_NODE: u32 = 0x8a0;

/// Rider: the probe offset added to the node position (`vec4`).
pub(crate) const PROBE_RAIL_OFFSET: u32 = 0x9d0;

/// Rider: the blend between the near and far probe radii (0..1).
pub(crate) const PROBE_RAIL_BLEND: u32 = 0x25c;

/// Rider: nonzero picks the short far radius (50 instead of 100).
pub(crate) const PROBE_RAIL_SHORT: u32 = 0x330;

/// Rider: the overlap list of objects near the rider.
pub(crate) const PROBE_RAIL_OVERLAP: u32 = 0x860;

/// `gp-0x7e3c`: 0.001f, the "lines are parallel" threshold.
pub(crate) const PROBE_RAIL_PARALLEL_GP: u32 = 0x7e3c;

/// `OverlapList_FindNearestRail(list, pos, out, mask, radius)`.
pub(crate) const PROBE_RAIL_FIND_NEAREST: u32 = 0x0033_4680;

/// The VU0 dot-product idiom of this function: `vf4 = vf[a] * vf[b]`, then
/// the w lane accumulates y, z and w through `vf6.w = 2` (vf0.w + vf0.w).
pub(crate) fn probe_rail_dot(c: &mut Cpu, a: u8, b: u8) {
    let v = c.vu0();
    v.add(0b1000, 6, 0, Src::Bc(0, W));
    v.mul(0b1111, 4, a, Src::Vec(b));
    v.adda(0b1000, 4, Src::Bc(4, Y));
    v.madda(0b1000, 6, Src::Bc(4, Z));
    v.madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// `vf5 = vf3 (+|-) vf4` with vf3/vf4 loaded from `a`/`b`, through the
/// stack temporary `tmp` (`sqc2`, then `lq`/`sq` via r2) into `dst`.
pub(crate) fn probe_rail_vop(c: &mut Cpu, a: u32, b: u32, sub: bool, tmp: u32, dst: u32) {
    c.lqc2(3, a);
    c.lqc2(4, b);
    if sub {
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
    } else {
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    }
    c.sqc2(5, tmp);
    c.lq(2, tmp);
    c.sq(2, dst);
}

/// `vf5 = vf4 * vf3.x` (vf4 loaded from `v`, vf3.x = the float in f[fs]
/// moved through GPR `rt`), stored to `tmp` and copied to `dst`.
pub(crate) fn probe_rail_scale(c: &mut Cpu, fs: usize, rt: usize, v: u32, tmp: u32, dst: u32) {
    c.mfc1(rt, fs);
    c.lqc2(4, v);
    c.qmtc2(rt, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, tmp);
    c.lq(2, tmp);
    c.sq(2, dst);
}

/// `|vec at addr| <= near radius (f20)`: the dot idiom on itself, `sqrt`
/// into Q, Q read back through v1 into f0, then `c.le.s f0, f20`.
pub(crate) fn probe_rail_within_near(c: &mut Cpu, addr: u32) -> bool {
    c.lqc2(3, addr);
    probe_rail_dot(c, 3, 3);
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    c.cfc2(3, 22);
    c.mtc1(3, 0);
    c.c_le_s(0, 20);
    c.fcc()
}

/// `int Rider_ProbeRail(Rider* self, const sVec4* target, const sVec4* dir)`
/// (0x1086b8): whether a rail runs close to the rider's probe point. The
/// probe is the current path node's position plus the probe offset, looking
/// along the node rotation's forward axis; the near radius is
/// `lerp(30, 50, blend)` and the far one `lerp(100 or 50, 170, blend)`.
/// The point on the probe segment (clamped to `±(far - near)`) closest to
/// `target` within the near radius is a hit; otherwise, unless `dir` is
/// (nearly) parallel to the probe, the point closest to the line through
/// `target` along `dir` is asked for the nearest rail in the overlap list
/// (`OverlapList_FindNearestRail`, radius 300), and that rail must lie within
/// the near radius. Returns 1 or 0.
pub fn rider_probe_rail(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 50;
        let frame = Frame::open(c, 0x110);
        c.g[T0][0] = c.g[A0][0];
        let me = r32(c, T0);
        frame.save_fpr(c, 20, 0x100);
        frame.save_ra(c, 0xf0);
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 9); // 1.0
                       // node = &path->nodes[index]
        c.g[A0][0] = Addr(me).off(PROBE_RAIL_PATH).lw(c);
        c.g[V0][0] = Addr(me).off(PROBE_RAIL_NODE).lw(c);
        c.g[V1][0] = Addr(r32(c, A0)).off(0x2c).lw(c);
        c.g[V0][0] = sx(r32(c, V0) << 5);
        c.g[AT][0] = 0x4248_0000;
        c.mtc1(AT, 10); // 50.0
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
        let node = r32(c, V1);
        c.g[AT][0] = 0x41f0_0000;
        c.mtc1(AT, 8); // 30.0
                       // The forward axis of the node rotation (quaternion x,y,z,w at
                       // +0x10): (1 - 2(y^2 + z^2), 2(xy + wz), 2(xz - wy)), w = 0.
        c.lwc1(4, node + 0x14);
        c.g[A0][0] = c.g[SP][0];
        let fwd = sp(c);
        c.lwc1(5, node + 0x18);
        c.lwc1(0, node + 0x10);
        c.mul_s(1, 4, 4);
        c.lwc1(3, node + 0x1c);
        c.mul_s(7, 5, 5);
        c.mul_s(2, 0, 5);
        Addr(fwd).off(0xc).sw(c, 0);
        c.mul_s(6, 3, 4);
        c.add_s(1, 1, 7);
        c.mul_s(0, 0, 4);
        c.mul_s(3, 3, 5);
        c.sub_s(2, 2, 6);
        c.add_s(1, 1, 1);
        c.add_s(0, 0, 3);
        c.add_s(2, 2, 2);
        c.sub_s(1, 9, 1);
        c.add_s(0, 0, 0);
        c.swc1(2, fwd + 8);
        c.swc1(1, fwd);
        c.swc1(0, fwd + 4);
        // pos (sp+0x10) = node position + probe offset (through sp+0x20).
        probe_rail_vop(
            c,
            node,
            me + PROBE_RAIL_OFFSET,
            false,
            fwd + 0x20,
            fwd + 0x10,
        );
        let pos = fwd + 0x10;
        // Radii: f20 = near = 50 t + 30 (1 - t); f0 = far.
        c.lwc1(2, me + PROBE_RAIL_BLEND);
        c.sub_s(9, 9, 2);
        c.g[V1][0] = Addr(me).off(PROBE_RAIL_SHORT).lw(c);
        c.mul_s(0, 2, 10);
        c.mul_s(8, 9, 8);
        c.add_s(20, 0, 8);
        if c.g[V1][0] == 0 {
            c.cycles += 8;
            c.g[AT][0] = 0x432a_0000;
            c.mtc1(AT, 1); // 170.0
            c.g[AT][0] = 0x42c8_0000;
            c.mtc1(AT, 0); // 100.0
            c.mul_s(1, 2, 1);
            c.mul_s(0, 9, 0);
            c.add_s(0, 1, 0);
        } else {
            c.cycles += 5;
            c.g[AT][0] = 0x432a_0000;
            c.mtc1(AT, 0); // 170.0
            c.mul_s(1, 9, 10); // (1 - t) * 50
            c.mul_s(0, 2, 0);
            c.add_s(0, 0, 1);
        }

        // Clamp the target's projection on the probe to [near - far, far - near].
        c.cycles += 22;
        let target = r32(c, A1);
        probe_rail_vop(c, target, pos, true, fwd + 0x30, fwd + 0x20);
        c.sub_s(4, 20, 0); // lo
        c.sub_s(8, 0, 20); // hi
        c.mov_s(1, 4);
        c.lqc2(3, fwd);
        c.lqc2(5, fwd + 0x20);
        probe_rail_dot(c, 3, 5);
        c.qmfc2(2, 4);
        c.mtc1(2, 0);
        c.c_le_s(4, 0);
        if c.fcc() {
            c.min_s(1, 0, 8);
        }

        // The closest point on the probe: within the near radius is a hit.
        c.cycles += 33;
        probe_rail_scale(c, 1, 3, fwd, fwd + 0x50, fwd + 0x40);
        probe_rail_vop(c, pos, fwd + 0x40, false, fwd + 0x50, fwd + 0x30);
        probe_rail_vop(c, fwd + 0x30, target, true, fwd + 0x50, fwd + 0x20);
        let near = probe_rail_within_near(c, fwd + 0x20);
        c.g[V0][0] = 1;
        if !near {
            // den = 1 - (dir . fwd)^2; parallel lines miss.
            c.cycles += 18;
            let dir = r32(c, A2);
            c.lqc2(3, dir);
            c.lqc2(5, fwd);
            probe_rail_dot(c, 3, 5);
            c.qmfc2(2, 4);
            c.mtc1(2, 3); // dd
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(AT, 2);
            c.mul_s(0, 3, 3);
            c.lwc1(1, r32(c, GP).wrapping_sub(PROBE_RAIL_PARALLEL_GP));
            c.sub_s(2, 2, 0);
            c.c_lt_s(2, 1);
            let parallel = c.fcc();
            c.g[V0][0] = 0;
            if !parallel {
                // u = ((pos - target) / den) . (dir * dd - fwd), clamped.
                c.cycles += 42;
                probe_rail_vop(c, pos, target, true, fwd + 0x50, fwd + 0x40);
                c.mov_s(1, 4);
                c.mfc1(3, 2);
                c.qmtc2(3, 3);
                c.vu0().div(0, 3, 3, 0);
                c.lqc2(4, fwd + 0x40);
                c.vu0().waitq();
                c.vu0().mul(0b1111, 4, 4, Src::Q);
                c.sqc2(4, fwd + 0x50);
                c.lq(2, fwd + 0x50);
                c.sq(2, fwd + 0x30);
                probe_rail_scale(c, 3, 3, dir, fwd + 0x60, fwd + 0x50);
                probe_rail_vop(c, fwd + 0x50, fwd, true, fwd + 0x60, fwd + 0x40);
                c.lqc2(3, fwd + 0x30);
                c.lqc2(5, fwd + 0x40);
                probe_rail_dot(c, 3, 5);
                c.qmfc2(3, 4);
                c.mtc1(3, 0);
                c.c_le_s(4, 0);
                if c.fcc() {
                    c.min_s(1, 0, 8);
                }

                // p (sp+0x40) = pos + fwd * u; ask the overlap list.
                c.cycles += 22;
                c.mfc1(2, 1);
                c.lqc2(4, fwd);
                c.qmtc2(2, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, fwd + 0x60);
                c.g[AT][0] = 0x4396_0000;
                c.mtc1(AT, 12); // radius 300.0
                c.lq(2, fwd + 0x60);
                c.g[A1][0] = sx(fwd + 0x40);
                c.g[A2][0] = sx(fwd + 0x70);
                c.g[A3][0] = 1;
                c.sq(2, fwd + 0x50);
                probe_rail_vop(c, pos, fwd + 0x50, false, fwd + 0x60, fwd + 0x40);
                c.g[A0][0] = Addr(me).off(PROBE_RAIL_OVERLAP).lw(c);
                call_ptr(c, PROBE_RAIL_FIND_NEAREST, 0x0010_89d0)?;
                let found = c.g[V0][0] != 0;
                c.g[V0][0] = 0;
                if found {
                    // The rail point must lie within the near radius of p.
                    c.cycles += 22;
                    let sp_now = sp(c);
                    c.lqc2(3, sp_now + 0x40);
                    c.lqc2(4, sp_now + 0x70);
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, sp_now + 0x60);
                    c.g[A0][0] = 1;
                    c.lq(2, sp_now + 0x60);
                    c.sq(2, sp_now + 0x20);
                    c.sq(2, sp_now + 0x50);
                    if !probe_rail_within_near(c, sp_now + 0x20) {
                        c.g[A0][0] = 0;
                    }
                    c.cycles += 1;
                    c.g[V0][0] = c.g[A0][0];
                }
            }
        }
        c.cycles += 4;
        frame.restore_ra(c, 0xf0);
        frame.restore_fpr(c, 20, 0x100);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// RaceStateRace_Update (0x113db0)

// ---------------------------------------------------------------------------
// StreamFile_ConsumeBytes (0x3dfc48)

// ---------------------------------------------------------------------------
// 0x2f5148 WorldLightMan_LightInstanceCB

// ---------------------------------------------------------------------------
// StreamFile_ClassifyChunk (0x3dfe88, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// EA_ShellSortPairs (0x3e6328, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// ComputerActorRider_CruiseApproachJump (0x1009e0)

/// `ComputerActorRider_FindJumpMarker(self, &speed, &below, &o3, &o4, &o5, &o6)`.
pub(crate) const CAJ_FIND_JUMP_MARKER: Callee = Callee {
    addr: 0x0010_b980,
    f: ee::s00::ComputerActorRider_FindJumpMarker,
};

/// `ComputerActorRider_CruiseFollowPath(self, pad)`.
pub(crate) const CAJ_CRUISE_FOLLOW_PATH: Callee = Callee {
    addr: 0x0010_0680,
    f: ee::s00::ComputerActorRider_CruiseFollowPath,
};

/// `ComputerActorRider_GetSteerTarget(&v, self)`.
pub(crate) const CAJ_GET_STEER_TARGET: Callee = Callee {
    addr: 0x0010_0610,
    f: ee::s00::ComputerActorRider_GetSteerTarget,
};

/// `float ComputerActorRider_ComputeSteer(self, &v)`.
pub(crate) const CAJ_COMPUTE_STEER: Callee = Callee {
    addr: 0x0010_0348,
    f: ee::s00::ComputerActorRider_ComputeSteer,
};

/// `ComputerActorRider_PlanAirTricks(self, o5, o6, o4, o3)`.
pub(crate) const CAJ_PLAN_AIR_TRICKS: Callee = Callee {
    addr: 0x0010_bfa8,
    f: ee::s00::ComputerActorRider_PlanAirTricks,
};

/// `ComputerActorRider_CrouchAndBoost(self, pad)`.
pub(crate) const CAJ_CROUCH_AND_BOOST: Callee = Callee {
    addr: 0x0010_c140,
    f: ee::s00::ComputerActorRider_CrouchAndBoost,
};

/// ComputerActorRider: rider (+0x18), cruise speed (+0xdf0), think state
/// (+0xf38, `u16`) and think handler (+0xf44, an 8-byte member pointer).
pub(crate) const CAJ_RIDER: u32 = 0x18;

pub(crate) const CAJ_SPEED: u32 = 0xdf0;

pub(crate) const CAJ_THINK_STATE: u32 = 0xf38;

pub(crate) const CAJ_THINK_FN: u32 = 0xf44;

/// The think-handler table (0x43cf20); entry 1 (cruise) at +8.
pub(crate) const CAJ_THINK_TABLE: u32 = 0x0043_cf20;

/// Rider: velocity (+0x1e0) and height above ground (+0x4c8).
pub(crate) const CAJ_RIDER_VELOCITY: u32 = 0x1e0;

pub(crate) const CAJ_RIDER_HEIGHT: u32 = 0x4c8;

/// `gp-0x7fc4`: 10000.0 (height limit); `gp-0x7fc0`: 138.8889 (speed band).
pub(crate) const CAJ_HEIGHT_LIMIT_GP: u32 = 0x7fc4;

pub(crate) const CAJ_SPEED_BAND_GP: u32 = 0x7fc0;

/// `void ComputerActorRider_CruiseApproachJump(ComputerActorRider* self,
/// Pad* pad)` (0x1009e0): approaching a jump marker while cruising. No
/// marker ahead: go back to the cruise think state and follow the path.
/// Otherwise steer to the target (stick x, 6 bits at bit 20 of pad word 0),
/// and if the marker is below, the rider is not too high and the steer is
/// small, plan the air tricks and press both trick buttons (bits 14-15);
/// else crouch and boost when slower than the marker speed by more than
/// 138.9, or set the pad's slow-down bits (0x1f) when faster by more.
pub fn computer_actor_rider_cruise_approach_jump(c: &mut Cpu) {
    use ssx3_ee_rt::vu0::{Src, W, Y, Z};
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S0, 0x50);
        let base = sp(c);
        c.g[A2][0] = sx(base.wrapping_add(0x10));
        frame.save(c, S1, 0x40);
        c.g[S0][0] = c.g[A0][0];
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x30);
        let me = r32(c, S0);
        c.g[A1][0] = sx(me.wrapping_add(CAJ_SPEED));
        c.g[A3][0] = sx(base.wrapping_add(0x14));
        c.g[T0][0] = sx(base.wrapping_add(0x18));
        c.g[T1][0] = sx(base.wrapping_add(0x1c));
        c.g[T2][0] = sx(base.wrapping_add(0x20));
        CAJ_FIND_JUMP_MARKER.call(c, 0x0010_0a14)?;
        let found = c.g[V0][0] != 0;
        c.g[A0][0] = c.g[SP][0];
        if !found {
            // Back to cruising: think handler = table[1], state 1.
            c.cycles += 13;
            c.g[V1][0] = 1;
            c.g[V0][0] = sx(CAJ_THINK_TABLE);
            c.g[A0][0] = c.g[S0][0];
            c.ldl(A1, CAJ_THINK_TABLE + 0xf);
            c.ldr(A1, CAJ_THINK_TABLE + 0x8);
            let me = r32(c, S0);
            c.sdl(A1, me.wrapping_add(CAJ_THINK_FN + 7));
            c.sdr(A1, me.wrapping_add(CAJ_THINK_FN));
            c.g[A1][0] = c.g[S1][0];
            Addr(me.wrapping_add(CAJ_THINK_STATE)).sh(c, 1);
            CAJ_CRUISE_FOLLOW_PATH.call(c, 0x0010_0a48)?;
            frame.restore(c, S0, 0x50);
        } else {
            c.cycles += 33;
            c.g[A1][0] = c.g[S0][0];
            CAJ_GET_STEER_TARGET.call(c, 0x0010_0a58)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[SP][0];
            CAJ_COMPUTE_STEER.call(c, 0x0010_0a64)?;
            // Stick x = (int)(steer * 31), 6 bits at bit 20 of pad word 0.
            let steer = FpuF32(c.f[0]);
            c.f[2] = steer.0;
            let pad = r32(c, S1);
            let word = Addr(pad).lw(c);
            c.g[AT][0] = 0x41f8_0000;
            c.g[V0][0] = 0xffff_ffff_fc0f_ffff;
            c.g[A0][0] = Addr(sp(c).wrapping_add(0x10)).lw(c);
            let scaled = steer * FpuF32(0x41f8_0000);
            c.f[0] = scaled.0;
            c.g[V1][0] = word & c.g[V0][0];
            c.f[1] = scaled.to_i32() as u32;
            c.g[V0][0] = sx(c.f[1]) & 0x3f;
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 20);
            c.g[V1][0] |= c.g[V0][0];
            let packed = c.g[V1][0];
            Addr(pad).sw(c, packed);
            // |rider velocity| (VU0 macro mode, as the original).
            let me = r32(c, S0);
            c.g[V1][0] = Addr(me.wrapping_add(CAJ_RIDER)).lw(c);
            let rider = r32(c, V1);
            c.lqc2(3, rider.wrapping_add(CAJ_RIDER_VELOCITY));
            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
            c.vu0().sqrt(4, 0);
            c.vu0().waitq();
            c.cfc2(V0, 22);
            let len = FpuF32(c.g[V0][0] as u32);
            c.f[3] = len.0;
            // Marker below, rider low enough and a small steer: air tricks.
            let mut tricks = false;
            if c.g[A0][0] != 0 {
                c.cycles += 6;
                let height = Addr(rider.wrapping_add(CAJ_RIDER_HEIGHT)).read_fpu(c);
                c.f[1] = height.0;
                let limit = Addr(r32(c, GP).wrapping_sub(CAJ_HEIGHT_LIMIT_GP)).read_fpu(c);
                c.f[0] = limit.0;
                if abi::c_lt_s(c, height, limit) {
                    c.cycles += 7;
                    c.g[AT][0] = 0x3f80_0000;
                    c.f[1] = 0x3f80_0000;
                    let mag = steer.abs();
                    c.f[0] = mag.0;
                    let small = abi::c_lt_s(c, mag, FpuF32(0x3f80_0000));
                    c.g[A1][0] = Addr(sp(c).wrapping_add(0x1c)).lw(c);
                    if small {
                        tricks = true;
                    } else {
                        c.cycles += 1;
                    }
                }
            }
            if tricks {
                c.cycles += 9;
                c.g[A0][0] = c.g[S0][0];
                let base = sp(c);
                c.g[A2][0] = Addr(base.wrapping_add(0x20)).lw(c);
                c.g[A3][0] = Addr(base.wrapping_add(0x18)).lw(c);
                c.g[T0][0] = Addr(base.wrapping_add(0x14)).lw(c);
                CAJ_PLAN_AIR_TRICKS.call(c, 0x0010_0b1c)?;
                let pad = r32(c, S1);
                c.g[V0][0] = Addr(pad).lw(c) | 0xc000;
                let v = c.g[V0][0];
                Addr(pad).sw(c, v);
                c.cycles += 1;
                frame.restore(c, S0, 0x50);
            } else {
                let me = r32(c, S0);
                let speed = Addr(me.wrapping_add(CAJ_SPEED)).read_fpu(c);
                c.f[1] = speed.0;
                c.cycles += 6;
                let band = Addr(r32(c, GP).wrapping_sub(CAJ_SPEED_BAND_GP)).read_fpu(c);
                c.f[2] = band.0;
                let low = speed - band;
                c.f[0] = low.0;
                let slow = abi::c_lt_s(c, len, low);
                c.g[A0][0] = c.g[S0][0];
                if slow {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S1][0];
                    CAJ_CROUCH_AND_BOOST.call(c, 0x0010_0b50)?;
                    frame.restore(c, S0, 0x50);
                } else {
                    c.cycles += 5;
                    let high = speed + band;
                    c.f[0] = high.0;
                    let fast = abi::c_lt_s(c, high, len);
                    c.g[V1][0] = 0xffff_ffff_ffff_ffc0;
                    if fast {
                        c.cycles += 4;
                        let pad = r32(c, S1);
                        c.g[V0][0] = (Addr(pad.wrapping_add(4)).lw(c) & c.g[V1][0]) | 0x1f;
                        let v = c.g[V0][0];
                        Addr(pad.wrapping_add(4)).sw(c, v);
                    }
                    c.cycles += 1;
                    frame.restore(c, S0, 0x50);
                }
            }
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// ComputerActorRider_ThinkNaturalAir (0x10b590)

/// `Rand_NextGame` (the AI's random generator, called through the table).
pub(crate) const NATURAL_AIR_RAND: u32 = 0x0031_7810;

pub(crate) const NATURAL_AIR_GET_STEER_TARGET: Callee = Callee {
    addr: 0x0010_0610,
    f: ee::s00::ComputerActorRider_GetSteerTarget,
};

pub(crate) const NATURAL_AIR_COMPUTE_STEER: Callee = Callee {
    addr: 0x0010_0348,
    f: ee::s00::ComputerActorRider_ComputeSteer,
};

/// AI think state (the `ComputerActorRider`).
pub(crate) const AI_RIDER: u32 = 0x18;

pub(crate) const AI_TRICK: u32 = 0xe0c;

pub(crate) const AI_IN_TRICK: u32 = 0xe10;

pub(crate) const AI_E14: u32 = 0xe14;

pub(crate) const AI_E18: u32 = 0xe18;

pub(crate) const AI_E20: u32 = 0xe20;

pub(crate) const AI_SPIN_DIR: u32 = 0xe38;

pub(crate) const AI_FLIP_DIR: u32 = 0xe3c;

/// Rider -> air predictor; its state and the height above the landing.
pub(crate) const RIDER_AIR: u32 = 0x788;

pub(crate) const AIR_HEIGHT: u32 = 0x98;

pub(crate) const AIR_GROUND: u32 = 0xa0;

pub(crate) const AIR_STATE: u32 = 0xac;

/// `void ComputerActorRider_ThinkNaturalAir(ComputerActorRider *self, Pad *pad)`
/// (0x10b590): the AI's "natural" air (no trick planned). With the air
/// predictor in state 1 or 3 the height above the landing decides: above 1
/// unit it spins (random direction), above 3 it also flips; below 0.5 with
/// neither, it steers toward the path target (`ComputeSteer * -31` into the
/// pad's stick bits 24..29). The trick slot (`self+0xe0c`, -1) goes to pad
/// byte 2.
pub fn computer_actor_rider_think_natural_air(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x30);
        c.g[V1][0] = 1;
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        c.g[S1][0] = c.g[A1][0];
        frame.save_fpr(c, 20, 0x40);
        let ai = r32(c, S0);
        let rider = Addr(ai).off(AI_RIDER).lw(c);
        c.g[V0][0] = rider;
        let air = Addr(rider as u32).off(RIDER_AIR).lw(c);
        c.g[A0][0] = air;
        let state = Addr(air as u32).off(AIR_STATE).lw(c);
        c.g[A1][0] = state;
        // State 1 or 3: the predictor has a landing.
        let landing = if state == 1 {
            c.cycles += 1;
            true
        } else {
            c.cycles += 3;
            c.g[V0][0] = 3;
            if state == 3 {
                c.cycles += 1;
            }
            state == 3
        };
        c.g[A2][0] = landing as u64;

        c.cycles += 2;
        let height = if landing {
            c.cycles += 4;
            let ground = Addr(air as u32).off(AIR_GROUND).read_fpu(c);
            let h = Addr(air as u32).off(AIR_HEIGHT).read_fpu(c);
            c.f[1] = ground.0;
            c.f[0] = h.0;
            h - ground
        } else {
            c.cycles += 1;
            FpuF32::ZERO
        };
        c.f[20] = height.0;

        // Defaults: no trick, no spin/flip.
        c.cycles += 11;
        let ai = Addr(ai);
        c.g[AT][0] = 0x3f80_0000;
        c.f[0] = FpuF32::ONE.0;
        c.g[V1][0] = 1;
        c.g[V0][0] = u64::MAX;
        ai.off(AI_IN_TRICK).sw(c, 0);
        let spin = abi::c_lt_s(c, FpuF32::ONE, height);
        ai.off(AI_TRICK).sw(c, u64::MAX);
        ai.off(AI_E14).sw(c, 0);
        ai.off(AI_E18).sw(c, 1);
        ai.off(AI_E20).sw(c, 0);
        if spin {
            c.cycles += 6;
            ai.off(AI_IN_TRICK).sw(c, 1);
            ai.off(AI_SPIN_DIR).write_fpu(c, FpuF32::ONE);
            call_ptr(c, NATURAL_AIR_RAND, 0x0010_b628)?;
            natural_air_random_sign(c, AI_SPIN_DIR);
        } else {
            c.cycles += 1;
            Addr(r32(c, S0)).off(AI_SPIN_DIR).sw(c, 0);
        }

        c.cycles += 6;
        let three = FpuF32::from_f32(3.0);
        c.g[AT][0] = 0x4040_0000;
        c.f[0] = three.0;
        let flip = abi::c_lt_s(c, three, height);
        c.g[V0][0] = 1;
        if flip {
            c.cycles += 8;
            c.g[AT][0] = 0x3f80_0000;
            c.f[0] = FpuF32::ONE.0;
            let ai = Addr(r32(c, S0));
            ai.off(AI_IN_TRICK).sw(c, 1);
            ai.off(AI_FLIP_DIR).write_fpu(c, FpuF32::ONE);
            call_ptr(c, NATURAL_AIR_RAND, 0x0010_b674)?;
            natural_air_random_sign(c, AI_FLIP_DIR);
        } else {
            c.cycles += 1;
            Addr(r32(c, S0)).off(AI_FLIP_DIR).sw(c, 0);
        }

        // Low and not tricking: steer toward the path.
        c.cycles += 6;
        let half = FpuF32::from_f32(0.5);
        c.g[AT][0] = 0x3f00_0000;
        c.f[0] = half.0;
        if abi::c_lt_s(c, height, half) {
            c.cycles += 6;
            let flip_dir = Addr(r32(c, S0)).off(AI_FLIP_DIR).read_fpu(c);
            c.f[0] = flip_dir.0;
            c.f[1] = 0;
            let still = flip_dir.eq_s(FpuF32::ZERO);
            abi::set_fcc(c, still);
            if still {
                c.cycles += 5;
                let spin_dir = Addr(r32(c, S0)).off(AI_SPIN_DIR).read_fpu(c);
                c.f[0] = spin_dir.0;
                let still = spin_dir.eq_s(FpuF32::ZERO);
                abi::set_fcc(c, still);
                c.g[A0][0] = c.g[SP][0];
                if still {
                    c.cycles += 21;
                    c.g[A1][0] = c.g[S0][0];
                    NATURAL_AIR_GET_STEER_TARGET.call(c, 0x0010_b6e0)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[SP][0];
                    NATURAL_AIR_COMPUTE_STEER.call(c, 0x0010_b6ec)?;
                    let steer = -FpuF32(c.f[0]);
                    let k = FpuF32::from_f32(31.0);
                    c.g[AT][0] = 0x41f8_0000;
                    c.f[1] = k.0;
                    let pad = Addr(r32(c, S1));
                    let word = pad.lw(c);
                    c.g[V1][0] = 0xffff_ffff_c0ff_ffff;
                    c.g[A1][0] = u64::MAX;
                    let stick = steer * k;
                    c.f[0] = stick.0;
                    let bits = stick.to_i32() as u32;
                    c.f[1] = bits;
                    let field = sx((bits & 0x3f) << 24);
                    c.g[V0][0] = field;
                    let word = (word & 0xffff_ffff_c0ff_ffff) | field;
                    c.g[A0][0] = word;
                    pad.sw(c, word);
                    Addr(r32(c, S0)).off(AI_TRICK).sw(c, u64::MAX);
                }
                c.cycles += 1;
            }
        }
        c.g[V0][0] = Addr(r32(c, S0)).off(AI_TRICK).lbu(c);

        c.cycles += 7;
        frame.restore(c, S0, 0x30);
        let trick = c.g[V0][0];
        Addr(r32(c, S1)).off(2).sb(c, trick);
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.restore_fpr(c, 20, 0x40);
        frame.close(c);
        Ok(())
    })
}

/// After `Rand_NextGame`: an odd result negates the direction at `field`.
pub(crate) fn natural_air_random_sign(c: &mut Cpu, field: u32) {
    c.g[V0][0] &= 1;
    if c.g[V0][0] != 0 {
        c.cycles += 4;
        let dir = Addr(r32(c, S0)).off(field);
        let v = -dir.read_fpu(c);
        c.f[0] = v.0;
        dir.write_fpu(c, v);
    }
}

// ---------------------------------------------------------------------------
// RefPack_Decode (0x003b49d0)

/// `sx(a + b)` on the low words (`addu`/`addiu`).
#[inline]
pub(crate) fn refpack_addu(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// One RefPack byte copy loop: `do { *dst++ (t1) = *src++; } while (--v1
/// != end)` with `end` holding -1, an event check at `head` per byte.
#[inline]
pub(crate) fn refpack_copy(c: &mut Cpu, src: usize, end: usize, head: u32) {
    loop {
        c.cycles += 7;
        let b = Addr(r32(c, src)).lbu(c);
        c.g[V0][0] = b;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
        c.g[src][0] = refpack_addu(c.g[src][0], 1);
        Addr(r32(c, T1)).sb(c, b);
        let more = c.g[V1][0] != c.g[end][0];
        c.g[T1][0] = refpack_addu(c.g[T1][0], 1);
        if !more {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `int RefPack_Decode(u8* dst, const u8* src, int* consumed)`
/// (0x003b49d0): EA RefPack (QFS) decompression. The header gives the
/// unpacked size (3 or 4 big-endian bytes, after an optional compressed
/// size when flag 0x100 is set); then control bytes: `0xxxxxxx` (2-byte
/// form: 0-3 literals, a 3-10 byte match up to 1 KiB back), `10xxxxxx`
/// (3-byte form: 4-67 bytes up to 16 KiB back), `110xxxxx` (4-byte form:
/// 5-1028 bytes up to 128 KiB back), `111xxxxx` below 0xfc (4-112
/// literals), and 0xfc-0xff (0-3 literals, end). Returns the unpacked size
/// (0 for a null `src`) and stores the bytes read to `*consumed` if given.
/// Registers as compiled: t1 = dst, a3 = src, t0 = control byte, t7 =
/// size, t6 = -1.
pub fn refpack_decode(c: &mut Cpu) {
    c.cycles += 4;
    c.g[T1][0] = c.g[A0][0];
    c.g[A3][0] = c.g[A1][0];
    c.g[T7][0] = 0;
    if c.g[A1][0] != 0 {
        refpack_decode_stream(c);
    }
    c.cycles += 2;
    c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_sub(c.g[A1][0] as u32));
    if c.g[A2][0] != 0 {
        c.cycles += 1;
        let consumed = c.g[V0][0];
        Addr(r32(c, A2)).sw(c, consumed);
    }
    c.cycles += 2;
    c.g[V0][0] = c.g[T7][0];
    abi::ret(c);
}

/// The header and the control-byte loop of [`refpack_decode`].
pub(crate) fn refpack_decode_stream(c: &mut Cpu) {
    // Header: 16-bit flags, an optional packed size, the unpacked size.
    c.cycles += 7;
    let src = r32(c, A1);
    let h0 = Addr(src).lbu(c);
    c.g[V0][0] = Addr(src).off(1).lbu(c);
    let flags = refpack_addu(h0 << 8, c.g[V0][0]);
    c.g[V1][0] = flags;
    c.g[A0][0] = flags & 0x8000;
    c.g[A3][0] = sx(src.wrapping_add(2));
    let four = c.g[A0][0] != 0;
    c.cycles += if four { 18 } else { 13 };
    c.g[V1][0] = flags & 0x100;
    c.g[V0][0] = sx(src.wrapping_add(if four { 6 } else { 5 }));
    if c.g[V1][0] != 0 {
        c.g[A3][0] = c.g[V0][0];
    }
    // t7 = big-endian size (v1/a0 alternate as the byte registers).
    let mut p = r32(c, A3);
    let mut size = Addr(p).lbu(c);
    p = p.wrapping_add(1);
    for (i, reg) in [V1, A0, V1].into_iter().enumerate() {
        if i == 2 && !four {
            break;
        }
        let b = Addr(p).lbu(c);
        c.g[reg][0] = b;
        c.g[V0][0] = sx((size as u32) << 8);
        p = p.wrapping_add(1);
        size = refpack_addu(c.g[V0][0], b);
    }
    c.g[T7][0] = size;
    c.g[A3][0] = sx(p);

    c.cycles += 4;
    c.g[T6][0] = u64::MAX;
    c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
    'stream: loop {
        c.cycles += 1;
        c.g[T0][0] = Addr(r32(c, A3)).lbu(c);
        loop {
            // t0 = control byte at a3; t2 = a3 + 1.
            c.cycles += 3;
            let ctl = c.g[T0][0];
            c.g[V0][0] = ctl & 0x80;
            c.g[A3][0] = c.g[T2][0];
            if ctl & 0x80 == 0 {
                // 0ooccrrr oooooooo: r literals, then c+3 bytes from o+1 back.
                c.cycles += 7;
                c.g[A0][0] = Addr(r32(c, A3)).lbu(c);
                c.g[V1][0] = ctl & 0x3;
                c.g[T3][0] = ctl & 0x1c;
                c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
                c.g[T2][0] = ctl & 0x60;
                if c.g[V1][0] != c.g[T6][0] {
                    c.cycles += 3;
                    c.g[T0][0] = u64::MAX;
                    refpack_copy(c, A3, T0, 0x003b_4ac0);
                }
                c.cycles += 9;
                c.g[V0][0] = sx((c.g[T2][0] as u32) << 3);
                c.g[V1][0] = sx((c.g[T3][0] as u32) >> 2);
                c.g[V0][0] = !(c.g[A0][0] | c.g[V0][0]);
                c.g[A0][0] = refpack_addu(c.g[V0][0], c.g[T1][0]);
                c.g[V1][0] = refpack_addu(c.g[V1][0], 2);
                c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                c.g[T0][0] = u64::MAX;
                refpack_copy(c, A0, T0, 0x003b_4b00);
            } else {
                c.cycles += 3;
                c.g[V0][0] = ctl & 0x20;
                if ctl & 0x40 == 0 {
                    // 10cccccc rroooooo oooooooo: r literals, c+4 bytes.
                    c.cycles += 8;
                    c.g[A0][0] = Addr(r32(c, A3)).lbu(c);
                    c.g[T2][0] = ctl & 0x3f;
                    c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                    c.g[T3][0] = Addr(r32(c, A3)).lbu(c);
                    c.g[V1][0] = sx((c.g[A0][0] as u32) >> 6);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
                    let none = c.g[V1][0] == c.g[T6][0];
                    c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                    if !none {
                        c.cycles += 2;
                        c.g[T0][0] = u64::MAX;
                        refpack_copy(c, A3, T0, 0x003b_4b58);
                    }
                    c.cycles += 9;
                    c.g[V0][0] = c.g[A0][0] & 0x3f;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 8);
                    c.g[V1][0] = refpack_addu(c.g[T2][0], 3);
                    c.g[V0][0] = !(c.g[T3][0] | c.g[V0][0]);
                    c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                    c.g[A0][0] = refpack_addu(c.g[V0][0], c.g[T1][0]);
                    c.g[T0][0] = u64::MAX;
                    refpack_copy(c, A0, T0, 0x003b_4b98);
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = ctl & 0x1f;
                    if ctl & 0x20 == 0 {
                        // 110occrr oooooooo oooooooo cccccccc.
                        c.cycles += 11;
                        c.g[A0][0] = Addr(r32(c, A3)).lbu(c);
                        c.g[V1][0] = ctl & 0x3;
                        c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                        c.g[T5][0] = ctl & 0xc;
                        c.g[T3][0] = Addr(r32(c, A3)).lbu(c);
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
                        c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                        c.g[T2][0] = ctl & 0x10;
                        c.g[T4][0] = Addr(r32(c, A3)).lbu(c);
                        let none = c.g[V1][0] == c.g[T6][0];
                        c.g[A3][0] = refpack_addu(c.g[A3][0], 1);
                        if !none {
                            c.cycles += 2;
                            c.g[T0][0] = u64::MAX;
                            refpack_copy(c, A3, T0, 0x003b_4bf8);
                        }
                        c.cycles += 13;
                        c.g[V0][0] = (c.g[T2][0] != 0) as u64;
                        c.g[A0][0] = sx((c.g[A0][0] as u32) << 8);
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 16);
                        c.g[V1][0] = sx((c.g[T5][0] as u32) << 6);
                        c.g[V0][0] = refpack_addu(c.g[V0][0], c.g[A0][0]);
                        c.g[V1][0] = refpack_addu(c.g[V1][0], c.g[T4][0]);
                        c.g[V0][0] = !(c.g[T3][0] | c.g[V0][0]);
                        c.g[A0][0] = refpack_addu(c.g[V0][0], c.g[T1][0]);
                        c.g[V1][0] = refpack_addu(c.g[V1][0], 4);
                        c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                        c.g[T0][0] = u64::MAX;
                        refpack_copy(c, A0, T0, 0x003b_4c48);
                    } else {
                        // 111rrrrr: (r+1)*4 literals, or the end code.
                        c.cycles += 5;
                        c.g[A0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[V1][0] = refpack_addu(c.g[A0][0], 4);
                        let literals = c.g[V1][0] < 0x71;
                        c.g[V0][0] = literals as u64;
                        c.g[V1][0] = refpack_addu(c.g[A0][0], 3);
                        if !literals {
                            break 'stream;
                        }
                        c.cycles += 2;
                        let none = c.g[V1][0] == c.g[T6][0];
                        c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                        if !none {
                            c.cycles += 2;
                            c.g[A0][0] = u64::MAX;
                            refpack_copy(c, A3, A0, 0x003b_4c90);
                            c.cycles += 2;
                            c.g[T2][0] = refpack_addu(c.g[A3][0], 1);
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x003b_4a88);
                        }
                        continue 'stream;
                    }
                }
            }
            // After a match: the next control byte.
            c.cycles += 2;
            c.g[T0][0] = Addr(r32(c, A3)).lbu(c);
            if event_due(c) {
                deliver_event_here(c, 0x003b_4a8c);
            }
        }
    }
    // End code: 0-3 trailing literals.
    c.cycles += 4;
    c.g[V1][0] = c.g[T0][0] & 0x3;
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
    if c.g[V1][0] != c.g[T6][0] {
        c.cycles += 3;
        c.g[A0][0] = u64::MAX;
        refpack_copy(c, A3, A0, 0x003b_4cd0);
    }
}

// ---------------------------------------------------------------------------
// WorldObjFactory_Object (0x2fc0d0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// StreamFile_ParseChunks (0x3dfed0, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// WScriptFn_AddUVScrollModifier (0x2fe2c0, seg_1FBE38.cpp)

// ---------------------------------------------------------------------------
// StreamFile_StartNextRequest (0x3e0270, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// libpad_SendActDma (0x3ff390)

// ---------------------------------------------------------------------------
// scePadSetActDirect (0x400190)

// ---------------------------------------------------------------------------
// Rider_ResetGrindOrientation (0x115640, seg/seg_14B10.cpp)

// ---------------------------------------------------------------------------
// StreamFile_OnRead (0x3e0170, ealib/seg_2DCAE8.c)

pub(crate) mod impact {

    /// Last impact normal and the accumulated impact strength.
    #[cfg(test)]
    pub const IMPULSE: u32 = 0x3e0;

    #[cfg(test)]
    pub const IMPACT_ACCUM: u32 = 0x3f0;

    #[cfg(test)]
    pub const INFO_NORMAL: u32 = 0x20;

    // 0.8

    // 416.532

    // 833.338

    // 0.2

    // 1.4

    // 1388.88

    // 2083.23
}

pub(crate) mod bow_rider {

    /// `+0x1e0 mVelocity`.
    #[cfg(test)]
    pub const VEL: u32 = 0x1e0;

    /// `+0x3f4 mImpactAccum2`: slow wall hits accumulate here.
    #[cfg(test)]
    pub const IMPACT_ACCUM: u32 = 0x3f4;

    /// `+0x784 mRiderAnim`, `+0x788 mAirPredictor`, `+0x790 mMetrix`.
    #[cfg(test)]
    pub const ANIM: u32 = 0x784;
}

pub(crate) mod bow_iface {}

pub(crate) mod bow_hit {

    #[cfg(test)]
    pub const NORMAL_Z: u32 = 0x18;
}

pub(crate) mod bow_obj {}

pub(crate) mod bow_lit {

    /// 833.3: below this speed a hit adds to the impact accumulator.
    #[cfg(test)]
    pub const SLOW_SPEED: u32 = 0x7f24;

    /// 0.2: the floor of the normal's z in the accumulator.
    #[cfg(test)]
    pub const MIN_NORMAL_Z: u32 = 0x7f20;
}

pub(crate) mod bow_callee {}

pub(crate) mod bow_table {}

/// `reg + off` (32-bit address).
#[inline(always)]
#[cfg(test)]
pub(crate) fn impact_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

/// The compiler's inline VU0 dot product: vf4.x = vf3 . vf(other) (x, y, z
/// and w; vf6.x = 1).
#[cfg(test)]
pub(crate) fn impact_dot(c: &mut Cpu, other: u8) {
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(other));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// `impactAccum (+0x3f0) += 1 - max(info.normal . impulse, 0)` (21 cycles;
/// s1 = rider, s3 = info; leaves v1 = -1).
///
/// Tick rate: the wall-contact path calls `Rider_HandleImpact` on every tick
/// the rider pushes into a wall, and `Rider_UpdateImpacts` decays this
/// accumulator per tick (`tick::PER_TICK`, 0.956 converted as a decay) and
/// resets the rider to the path above 4.5: the reset is the "stuck against a
/// wall" detector. The gain is therefore a per-tick amount and is scaled by
/// `60 / rate` off 60 Hz (same time to the reset at every rate); at 60 the
/// original's `add.s` is kept bit for bit.
#[cfg(test)]
pub(crate) fn impact_accumulate(c: &mut Cpu) {
    use impact::*;
    c.cycles += 21;
    c.mtc1(0, 3);
    c.lqc2(3, impact_at(c, S3, INFO_NORMAL));
    c.lqc2(5, impact_at(c, S1, IMPULSE));
    impact_dot(c, 5);
    c.qmfc2(V0, 4);
    c.mtc1(V0, 1);
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 2);
    c.g[V1][0] = u64::MAX;
    c.max_s(1, 1, 3);
    c.lwc1(0, impact_at(c, S1, IMPACT_ACCUM));
    c.sub_s(2, 2, 1);
    if crate::tick::rate(c) != 60 {
        crate::game::ai::rider::per_tick_60(c, 2);
    }
    c.add_s(0, 0, 2);
    c.swc1(0, impact_at(c, S1, IMPACT_ACCUM));
}

#[inline(always)]
#[cfg(test)]
pub(crate) fn bow_f(c: &Cpu, n: usize) -> FpuF32 {
    FpuF32(c.f[n])
}

#[inline(always)]
#[cfg(test)]
pub(crate) fn bow_set_f(c: &mut Cpu, n: usize, v: FpuF32) {
    abi::set_fpr(c, n, v)
}

/// A gp-relative `.lit4` constant.
#[inline(always)]
#[cfg(test)]
pub(crate) fn bow_lit(c: &mut Cpu, neg_off: u32) -> FpuF32 {
    let gp = r32(c, GP);
    Addr(gp.wrapping_sub(neg_off)).read_fpu(c)
}

/// The original's dot macro: `vf4.x = vf[a] . vf[b]` over all four lanes
/// (`vf6.x = 1`, `ACC = x + y`, `+ z`, `+ w`).
#[cfg(test)]
pub(crate) fn bow_dot4(c: &mut Cpu, a: u8, b: u8) {
    let v = c.vu0();
    v.add(0b1000, 6, 0, Src::Bc(0, W));
    v.mul(0b1111, 4, a, Src::Vec(b));
    v.adda(0b1000, 4, Src::Bc(4, Y));
    v.madda(0b1000, 6, Src::Bc(4, Z));
    v.madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// The length of `vf3` into `v{reg}` (`sqrt` of the dot, read back as Q).
#[cfg(test)]
pub(crate) fn bow_length3(c: &mut Cpu, reg: usize) {
    bow_dot4(c, 3, 3);
    let v = c.vu0();
    v.sqrt(4, 0);
    v.waitq();
    c.cfc2(reg, 22);
}

/// Slow hits (main state 1, or 2 with the handler in mode 1) add
/// `(2.5 - facing) * max(n.z, 0.2)` to the impact accumulator when the
/// rider is slower than 833. Leaves a0 = the animation.
///
/// Tick rate: like [`impact_accumulate`], the gain is per wall-contact tick
/// (`Rider_UpdateImpacts` decays +0x3f4 per tick, 0.978 in
/// `tick::PER_TICK`, and resets the rider above 5), so off 60 Hz it is scaled
/// by `60 / rate`; at 60 it is the original sum.
#[cfg(test)]
pub(crate) fn bow_accumulate_impact(c: &mut Cpu) {
    c.cycles += 15;
    let limit = bow_lit(c, bow_lit::SLOW_SPEED);
    bow_set_f(c, 0, limit);
    let rider = r32(c, S2);
    c.lqc2(3, rider.wrapping_add(bow_rider::VEL));
    bow_length3(c, V0);
    c.mtc1(V0, 1);
    let speed = bow_f(c, 1);
    let slow = abi::c_lt_s(c, speed, limit);
    let accum = rider.wrapping_add(bow_rider::IMPACT_ACCUM);
    c.g[V0][0] = sx(accum);
    if slow {
        c.cycles += 8;
        let hit = r32(c, S1);
        let nz = Addr(hit.wrapping_add(bow_hit::NORMAL_Z)).read_fpu(c);
        bow_set_f(c, 2, nz);
        let floor = bow_lit(c, bow_lit::MIN_NORMAL_Z);
        bow_set_f(c, 3, floor);
        c.g[AT][0] = 0x4020_0000;
        let steep = floor.le(nz);
        abi::set_fcc(c, steep);
        let old = Addr(accum).read_fpu(c);
        bow_set_f(c, 1, old);
        let weight = FpuF32(0x4020_0000) - bow_f(c, 22);
        let add = if steep {
            c.cycles += 2;
            weight * nz
        } else {
            c.cycles += 1;
            weight * floor
        };
        c.cycles += 2;
        let add = if crate::tick::rate(c) != 60 {
            crate::game::ai::rider::rate_step_60(c, add)
        } else {
            add
        };
        let sum = old + add;
        bow_set_f(c, 0, sum);
        Addr(accum).write_fpu(c, sum);
    }
    c.cycles += 1;
    c.g[A0][0] = Addr(rider.wrapping_add(bow_rider::ANIM)).lw(c);
}

pub(crate) mod sample_part_xf {}

pub(crate) mod set_self_object {}

pub(crate) mod deflect_along_wall {}

pub(crate) mod sfqr {

    /// Stream file: its mutex, read state (0 idle), the "urgent" flag and
    /// the two priorities `StartNextRequest` takes.
    pub const MUTEX: u32 = 0x4;

    pub const READ_STATE: u32 = 0x38;

    pub const PRIORITY: u32 = 0x3c;

    pub const URGENT_PRIORITY: u32 = 0x40;

    pub const URGENT: u32 = 0x48;

    /// Request: kind (0: a file range), name (255 chars), offset, size.
    pub const REQ_KIND: u32 = 0x10;

    pub const REQ_NAME: u32 = 0x14;

    pub const REQ_OFFSET: u32 = 0x118;

    pub const REQ_SIZE: u32 = 0x11c;
}

pub(crate) mod capat {}

pub(crate) const SFQR_VALIDATE: Callee = Callee {
    addr: 0x003d_fbd0,
    f: ee::s14::StreamFile_Validate,
};

pub(crate) const SFQR_ALLOC_REQUEST: Callee = Callee {
    addr: 0x003d_fcd8,
    f: ee::s14::StreamFile_AllocRequest,
};

pub(crate) const SFQR_ENQUEUE_REQUEST: Callee = Callee {
    addr: 0x003d_fd58,
    f: ee::s14::StreamFile_EnqueueRequest,
};

pub(crate) const SFQR_MUTEX_LOCK: Callee = Callee {
    addr: 0x003e_5700,
    f: ee::s14::EAMutex_Lock,
};

pub(crate) const SFQR_MUTEX_UNLOCK: Callee = Callee {
    addr: 0x003e_5760,
    f: ee::s14::EAMutex_Unlock,
};

pub(crate) const SFQR_START_NEXT_REQUEST: Callee = Callee {
    addr: 0x003e_0270,
    f: ee::s14::StreamFile_StartNextRequest,
};

/// `int StreamFile_QueueRange(StreamFile* file, const char* name, int
/// offset, int size)` (0x3e0c88): queue a read of `size` bytes at `offset`
/// of file `name` on a valid ("STRM") stream file. Takes a free request
/// (0 when none or the file is invalid), fills it, appends it to the queue
/// and, if the stream was idle, marks it busy and starts the next request
/// (at the urgent priority when the urgent flag is set). Returns the
/// request's id.
pub fn stream_file_queue_range(c: &mut Cpu) {
    let frame = Frame { size: 0x60 };
    guest(c, |c| {
        c.cycles += 14;
        Frame::open(c, 0x60);
        frame.save(c, S1, 0x40);
        frame.save(c, S2, 0x30);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S3, 0x20);
        c.g[S2][0] = c.g[A2][0];
        frame.save(c, S0, 0x50);
        c.g[S3][0] = c.g[A3][0];
        frame.save_ra(c, 0x10);
        // Validate(file, &stream (sp+0), &file (sp+4)).
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = c.g[SP][0] | 4;
        SFQR_VALIDATE.call(c, 0x003e_0cb8)?;
        let invalid = c.g[V0][0] != 0;
        c.g[V0][0] = 0;
        if !invalid {
            sfqr_queue(c)?;
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// The stream (the validated header) saved at `sp+0`.
pub(crate) fn sfqr_stream(c: &mut Cpu) -> u64 {
    Addr(sp(c)).lw(c)
}

/// [`stream_file_queue_range`] after validation: the request, the queue
/// and the idle-stream start; leaves the return value in v0.
pub(crate) fn sfqr_queue(c: &mut Cpu) -> crate::call::Flow {
    use sfqr::*;
    c.cycles += 5;
    c.g[A0][0] = sfqr_stream(c);
    SFQR_ALLOC_REQUEST.call(c, 0x003e_0cc8)?;
    c.g[S0][0] = c.g[V0][0];
    if c.g[S0][0] == 0 {
        c.cycles += 2;
        c.g[V0][0] = 0;
        return Ok(());
    }
    let req = r32(c, S0);
    Addr(req).off(REQ_KIND).sw(c, 0);
    c.cycles += 16;
    c.g[A1][0] = c.g[S1][0];
    c.g[A2][0] = 0xff;
    c.g[A0][0] = sx(req.wrapping_add(REQ_NAME));
    call_ptr(c, 0x0041_6ce0, 0x003e_0cec)?; // strncpy(req->name, name, 255)
    let req = r32(c, S0);
    let offset = c.g[S2][0];
    Addr(req).off(REQ_OFFSET).sw(c, offset);
    c.g[A1][0] = c.g[S0][0];
    let size = c.g[S3][0];
    Addr(req).off(REQ_SIZE).sw(c, size);
    c.g[A0][0] = sfqr_stream(c);
    SFQR_ENQUEUE_REQUEST.call(c, 0x003e_0d00)?;
    c.g[A0][0] = sx((sfqr_stream(c) as u32).wrapping_add(MUTEX));
    SFQR_MUTEX_LOCK.call(c, 0x003e_0d0c)?;
    // Was the stream idle? Then mark it busy.
    c.g[V1][0] = sfqr_stream(c);
    let stream = r32(c, V1);
    c.g[S1][0] = Addr(stream).off(READ_STATE).lw(c);
    if c.g[S1][0] == 0 {
        c.cycles += 3;
        c.g[V0][0] = 1;
        Addr(stream).off(READ_STATE).sw(c, 1);
    }
    c.g[A0][0] = sfqr_stream(c);
    c.cycles += 4;
    c.g[A0][0] = sx(r32(c, A0).wrapping_add(MUTEX));
    SFQR_MUTEX_UNLOCK.call(c, 0x003e_0d30)?;
    if c.g[S1][0] == 0 {
        c.cycles += 4;
        c.g[A0][0] = sfqr_stream(c);
        let stream = r32(c, A0);
        c.g[V0][0] = Addr(stream).off(URGENT).lw(c);
        if c.g[V0][0] != 0 {
            c.cycles += 4;
            c.g[A1][0] = Addr(stream).off(URGENT_PRIORITY).lw(c);
            SFQR_START_NEXT_REQUEST.call(c, 0x003e_0d50)?;
        } else {
            c.cycles += 3;
            c.g[A1][0] = Addr(stream).off(PRIORITY).lw(c);
            SFQR_START_NEXT_REQUEST.call(c, 0x003e_0d60)?;
        }
    }
    c.g[V0][0] = Addr(r32(c, S0)).lw(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// WorldObjFactory_AddDynamicParticleData (0x2fee98).

// ---------------------------------------------------------------------------
// RefPack_Unpack (0x3b4740).

// ---------------------------------------------------------------------------
// log (0x40d610), newlib's `w_log.c` wrapper (soft-float doubles in a0/v0).

// ---------------------------------------------------------------------------
// WorldObjFactory_AnimObject (0x2fbcb8)

// ---------------------------------------------------------------------------
// WScriptFn_PlayObjectSound (0x2fff00)

// ---------------------------------------------------------------------------
// WScriptFn_MakeDeadNode (0x2fc420)

/// `StreamFile_Validate(file, &header, &handle)` (0x3dfbd0): 0 when the
/// stream file is valid (and the out parameters are written), else 1.
pub(crate) const SFILE_VALIDATE: Callee = Callee {
    addr: 0x003d_fbd0,
    f: ee::s14::f_003dfbd0,
};

/// The stream handle's buffered byte count for its channel.
pub(crate) const SFILE_HANDLE_CHANNEL_BYTES: u32 = 0x8;

/// `int StreamFile_GetChannelBytes(StreamFile *file)` (0x3e14c8): the bytes
/// buffered for the stream file's channel (handle +0x8), or 0 when the file
/// does not validate.
pub fn stream_file_get_channel_bytes(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x20);
        frame.save_ra(c, 0x10);
        // Out parameters: header at 0(sp), handle at 4(sp).
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = c.g[SP][0] | 0x4;
        SFILE_VALIDATE.call(c, 0x003e_14dc)?;
        let invalid = c.g[V0][0] != 0;
        c.g[V0][0] = 0;
        if !invalid {
            c.cycles += 2;
            let handle = Addr(frame.at(c, 4)).lw(c);
            c.g[V1][0] = handle;
            c.g[V0][0] = Addr((handle as u32).wrapping_add(SFILE_HANDLE_CHANNEL_BYTES)).lw(c);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// The stream header's read state (0 = idle).
pub(crate) const SFILE_HEADER_READ_STATE: u32 = 0x38;

/// `bool StreamFile_IsIdle(StreamFile *file)` (0x3e1530): whether a valid
/// stream file has no read in flight (header read state 0) and no bytes
/// buffered for its channel; false for an invalid file.
pub fn stream_file_is_idle(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x20);
        frame.save_ra(c, 0x10);
        // Out parameters: header at 0(sp), handle at 4(sp).
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = c.g[SP][0] | 0x4;
        SFILE_VALIDATE.call(c, 0x003e_1544)?;
        let invalid = c.g[V0][0] != 0;
        c.g[V0][0] = 0;
        if !invalid {
            c.cycles += 5;
            let header = Addr(frame.at(c, 0)).lw(c);
            c.g[V1][0] = header;
            c.g[A0][0] = 0;
            let state = Addr((header as u32).wrapping_add(SFILE_HEADER_READ_STATE)).lw(c);
            c.g[V0][0] = 0;
            if state == 0 {
                c.cycles += 4;
                let handle = Addr(frame.at(c, 4)).lw(c);
                let bytes = Addr((handle as u32).wrapping_add(SFILE_HANDLE_CHANNEL_BYTES)).lw(c);
                c.g[V1][0] = bytes;
                let idle = (bytes == 0) as u64;
                c.g[A0][0] = idle;
                c.g[V0][0] = idle;
            }
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// StreamFile_AllocRequest (0x3dfcd8)

// ---------------------------------------------------------------------------
// StreamFile_FreeRequest (0x3dfe18)

// ---------------------------------------------------------------------------
// ComputerActorRider_RollSkipTricks (0x10c1d0)

// ---------------------------------------------------------------------------
// WScriptFn_ParticleControl (0x302490)

// ---------------------------------------------------------------------------
// ComputerActorRider_RollFittedTrick (0x10c320)

// ComputerActorRider_RollRandomTrick (0x10c3b8)

// ---------------------------------------------------------------------------
// StreamFile_EnqueueRequest (0x3dfd58)

// ---------------------------------------------------------------------------
// WScriptFn_StartObjectLoop (0x3000a8)

// ---------------------------------------------------------------------------
// isnan (0x40f840)

/// `int isnan(double x)` (0x40f840): the libc test, `(hx & 0x7fffffff) |
/// (lx | -lx) >> 31 > 0x7ff00000`, with `hx`/`lx` the two halves of `a0`
/// (the double is passed in one 64-bit GPR).
pub fn isnan(c: &mut Cpu) {
    c.cycles += 14;
    c.g[V0][0] = c.g[A0][0] << 32;
    c.g[V0][0] = ((c.g[V0][0] as i64) >> 32) as u64; // lx
    c.g[A0][0] = ((c.g[A0][0] as i64) >> 32) as u64; // hx
    c.g[V1][0] = 0x7fff_0000;
    c.g[A1][0] = sx(0u32.wrapping_sub(c.g[V0][0] as u32));
    c.g[V1][0] |= 0xffff;
    c.g[V0][0] |= c.g[A1][0];
    c.g[A0][0] &= c.g[V1][0];
    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 31);
    c.g[V1][0] = 0x7ff0_0000;
    c.g[A0][0] |= c.g[V0][0];
    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
    c.g[V0][0] = sx((c.g[A0][0] as u32) >> 31);
    ret(c);
}

// --------------------------------------------------------------- frame_dummy

// ---------------------------------------------------------------------------
// qsort (0x418ef8)
// ---------------------------------------------------------------------------

// Frame slots of `qsort` (offsets from `sp`, frame 0xf0).

// ---------------------------------------------------------------------------
// HUFF_pack (0x002c9a48)

/// Entry and the ten loop heads of `HUFF_pack`: the resume addresses after an
/// unwind at a back edge.
mod pack {}

// ---------------------------------------------------------------------------
// HUFF_about (0x2c8348)

// ---------------------------------------------------------------------------
// HUFF_GetBigEndian (0x2c8468)

// ---------------------------------------------------------------------------
// HUFF_is (0x2c84a0)

// ---------------------------------------------------------------------------
// HUFF_size (0x2c8550)

// ---------------------------------------------------------------------------
// HUFF_decode (0x2c85a0)

// ---------------------------------------------------------------------------
// HUFF_DeltaEncode (0x2c85c0)

// ---------------------------------------------------------------------------
// HUFF_writebits (0x2c8600)

// ---------------------------------------------------------------------------
// HUFF_treechase (0x2c86f8)

// ---------------------------------------------------------------------------
// HUFF_maketree (0x2c8770)

// ---------------------------------------------------------------------------
// HUFF_minrep (0x2c8970)

// ---------------------------------------------------------------------------
// HUFF_writenum (0x2c8a78)

// ---------------------------------------------------------------------------
// HUFF_writeexp (0x2c8c30)

// ---------------------------------------------------------------------------
// HUFF_writecode (0x2c8ca8)

// ---------------------------------------------------------------------------
// HUFF_InitNumTables (0x2c8cf8)

// ---------------------------------------------------------------------------
// HUFF_EncodeBlock (0x2c9f60)

// ---------------------------------------------------------------------------
// HUFF_encode (0x2ca100)

// ---------------------------------------------------------------------------
// 0x003b49b0 RefPack_GetUnpackedSize

// ---------------------------------------------------------------------------
// 0x003b4d00 RefPack_GetSizes

/// `fseek` epilogue: restore the 0x100 frame and return.
pub(crate) fn finish_fseek(c: &mut Cpu) {
    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x80));
    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
    let ra = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
    c.pc = ra;
}

/// `fseek` validation-fail tail (generated 0x417170 + epilogue): errno `v1`
/// already in place, `v0 = -1` already set. Stores errno and finishes.
pub(crate) fn fseek_fail(c: &mut Cpu) {
    c.cycles += 2;
    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
    c.cycles += 11;
    finish_fseek(c);
}

/// `fseek` flush-and-fail tail: flush, and fail unless the flush itself
/// failed (0x4173a4); otherwise retry the seek at the target position.
pub(crate) fn fail_flushed(c: &mut Cpu) -> call::Flow {
    c.cycles += 4;
    c.g[RA][0] = sx(0x0041_73ac);
    c.g[A0][0] = c.g[S0][0];
    callee::FFLUSH.call(c, 0x0041_73ac)?;
    let flush_failed = c.g[V0][0] != 0u64;
    c.g[V0][0] = 0xffffffffffffffff;
    if flush_failed {
        c.cycles += 11;
        finish_fseek(c);
        return Ok(());
    }
    c.cycles += 7;
    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
    c.g[A1][0] = c.g[S6][0];
    let seek = c.g[S5][0] as u32;
    c.g[RA][0] = sx(0x0041_73c4);
    c.g[A2][0] = c.g[S4][0];
    call::call_ptr(c, seek, 0x0041_73c4)?;
    c.g[V1][0] = 0xffffffffffffffff;
    let seek_failed = c.g[V0][0] == c.g[V1][0];
    c.g[V0][0] = 0u64;
    if seek_failed {
        // The retry seek failed: back to the pre-seek check (fails).
        if back_edge_unwinds(c, 0x0041_7100) {
            return Ok(());
        }
        c.cycles += 2;
        c.g[V0][0] = 0xffffffffffffffff;
        c.cycles += 11;
        finish_fseek(c);
        return Ok(());
    }
    c.cycles += 6;
    c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
    c.g[V1][0] &= 0xffdf;
    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
    c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
    c.sw(c.g[S0][0] as u32, c.g[A0][0]);
    c.cycles += 11;
    finish_fseek(c);
    Ok(())
}

/// `fseek` positioned tail (0x417178 on): with the target position in
/// `S6`/`S2` and `S7` saying whether it is known, settle buffering and
/// call the seek cookie. Shared by the `SEEK_CUR` path (which computes
/// the target above) and the 0/2 paths (which jump here directly).
pub(crate) fn fseek_positioned(c: &mut Cpu) -> call::Flow {
    c.cycles += 2;
    if c.g[A2][0] == 0 {
        c.cycles += 3;
        c.g[RA][0] = sx(0x0041_7188);
        c.g[A0][0] = c.g[S0][0];
        callee::SMAKEBUF.call(c, 0x0041_7188)?;
        c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    } else {
        c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    }
    c.cycles += 3;
    c.g[V0][0] = c.g[V1][0] & 0x81a;
    c.g[V0][0] = c.g[V1][0] & 0x400;
    if c.g[V1][0] & 0x81a != 0 {
        fail_flushed(c)?;
        return Ok(());
    }
    c.cycles += 2;
    let no_opt = c.g[V0][0] == 0u64;
    // Delay slot of the check: gen sets `V0` on both paths.
    c.g[V0][0] = 0x410000;
    if no_opt {
        c.cycles += 3;
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x7a30));
        // Set on the regular-file arm below: gen `0x4171ec`
        // continues at `0x4171fc`, past the flush tail.
        let mut regular = false;
        if c.g[S5][0] == c.g[V0][0] {
            c.cycles += 3;
            c.g[A1][0] = c.lh((c.g[S0][0] as u32).wrapping_add(0xe));
            c.g[A0][0] = c.g[S1][0];
            if (c.g[A1][0] as i64) < 0 {
                c.cycles += 1;
                c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            } else {
                c.cycles += 4;
                c.g[RA][0] = sx(0x0041_71c0);
                c.g[A2][0] = c.g[SP][0];
                callee::FSTAT_R.call(c, 0x0041_71c0)?;
                if c.g[V0][0] == 0 {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = 0x8000;
                    c.g[V0][0] &= 0xf000;
                    if c.g[V0][0] != c.g[V1][0] {
                        c.cycles += 1;
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                    } else {
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                        c.cycles += 4;
                        c.g[V1][0] = 0x400;
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), c.g[V1][0]);
                        c.g[V0][0] |= 0x400;
                        c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                        regular = true;
                    }
                } else {
                    c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                }
            }
            if !regular {
                c.cycles += 3;
                c.g[V0][0] |= 0x800;
                c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                fail_flushed(c)?;
                return Ok(());
            }
        }
        if !regular {
            c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            c.cycles += 3;
            c.g[V0][0] |= 0x800;
            c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            fail_flushed(c)?;
            return Ok(());
        }
    }
    c.cycles += 2;
    if c.g[S4][0] == 0 {
        c.cycles += 2;
        c.g[S3][0] = c.g[S6][0];
    } else {
        c.cycles += 5;
        c.g[A0][0] = c.g[S1][0];
        c.g[RA][0] = sx(0x0041_7218);
        c.g[A2][0] = c.g[SP][0];
        // Gen `0x4171fc` sets the fd in the delay slot of its branch.
        c.g[A1][0] = c.lh((c.g[S0][0] as u32).wrapping_add(0xe));
        callee::FSTAT_R.call(c, 0x0041_7218)?;
        // Gen tests the call result first; the `ld` is a delay slot.
        let fstat_failed = c.g[V0][0] != 0u64;
        c.g[V0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        if fstat_failed {
            fail_flushed(c)?;
            return Ok(());
        }
        c.cycles += 1;
        c.g[S3][0] = c.g[V0][0].wrapping_add(c.g[S6][0]);
    }
    // `0x417224`: a known (`S7 != 0`) or freshly computed seek target.
    // `refill_delta` selects the `0x417284` refill-delta block below over
    // the `0x4172b4` unget-word block; gen charges `+11`/`+7` there.
    c.cycles += 2;
    let mut refill_delta = false;
    if c.g[S7][0] == 0 {
        c.cycles += 4;
        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
        c.g[V0][0] &= 0x1000;
        if c.g[V0][0] != 0 {
            c.cycles += 2;
            c.g[S2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x50));
        } else {
            c.cycles += 7;
            c.g[A1][0] = 0u64;
            let seek = c.g[S5][0] as u32;
            c.g[RA][0] = sx(0x0041_7250);
            c.g[A2][0] = 0x1;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
            call::call_ptr(c, seek, 0x0041_7250)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[V0][0] = 0xffffffffffffffff;
            if c.g[S2][0] == c.g[V0][0] {
                fail_flushed(c)?;
                return Ok(());
            }
        }
        c.cycles += 4;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
        c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
        if c.g[V1][0] == 0 {
            // No unget word: gen `0x4172b0` (+1) then `0x4172b4`.
            c.cycles += 1;
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
        } else {
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
            c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
            // `0x41727c`.
            c.cycles += 2;
            if c.g[V0][0] != 0 {
                refill_delta = true;
            } else {
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            }
        }
    } else {
        // Known target: gen rejoins at `0x41727c` with no extra edge.
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
        c.cycles += 2;
        if c.g[V0][0] == 0 {
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
        } else {
            refill_delta = true;
        }
    }
    if refill_delta {
        c.cycles += 11;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
        c.g[A2][0] = c.g[V0][0];
        c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
        c.g[V0][0] = c.g[S1][0] << 32;
        c.g[S2][0] = c.g[S2][0].wrapping_add(c.g[A1][0]);
        c.g[V0][0] >>= 32;
        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    } else {
        c.cycles += 7;
        c.g[A0][0] = c.lw(c.g[S0][0] as u32);
        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
        c.g[A2][0] = c.g[V1][0];
        c.g[S1][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
        c.g[V0][0] = c.g[S1][0] << 32;
        c.g[V0][0] >>= 32;
        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A1][0] as u32));
    }
    c.cycles += 5;
    c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
    c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    c.g[V0][0] = c.g[V1][0] & 0x2000;
    if c.g[V0][0] == 0 {
        c.cycles += 3;
        if (c.g[S3][0] as i64) >= (c.g[S2][0] as i64) {
            c.cycles += 6;
            c.g[V0][0] = c.g[S1][0] << 32;
            c.g[V0][0] >>= 32;
            c.g[V0][0] = c.g[S2][0].wrapping_add(c.g[V0][0]);
            c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
            if c.g[V0][0] != 0 {
                c.cycles += 8;
                c.g[V1][0] &= 0xffdf;
                c.g[V0][0] = c.g[S3][0].wrapping_sub(c.g[S2][0]);
                c.g[V0][0] = c.g[V0][0] << 32;
                c.g[V0][0] = ((c.g[V0][0] as i64) >> 32) as u64;
                c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[A0][0]);
                c.cycles += 1;
                c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                c.cycles += 2;
                c.g[V0][0] = 0u64;
                c.cycles += 11;
                finish_fseek(c);
                return Ok(());
            }
            // `0x417328`: only the `S3 >= S2` way down charges `+1` here.
            c.cycles += 1;
        }
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4c));
    } else {
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4c));
    }
    c.cycles += 9;
    c.g[A2][0] = 0u64;
    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
    c.g[V0][0] = sx(0u32.wrapping_sub(c.g[V0][0] as u32));
    c.g[S2][0] = c.g[V0][0] & c.g[S3][0];
    let seek = c.g[S5][0] as u32;
    c.g[RA][0] = sx(0x0041_7344);
    c.g[A1][0] = c.g[S2][0];
    call::call_ptr(c, seek, 0x0041_7344)?;
    c.g[V1][0] = 0xffffffffffffffff;
    // Gen tests the cookie result first; the `S3 - S2` is a delay slot.
    let seek_failed = c.g[V0][0] == c.g[V1][0];
    c.g[V0][0] = c.g[S3][0].wrapping_sub(c.g[S2][0]);
    if seek_failed {
        fail_flushed(c)?;
        return Ok(());
    }
    c.cycles += 7;
    c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
    c.g[S1][0] = c.g[V0][0] << 32;
    c.g[S1][0] = ((c.g[S1][0] as i64) >> 32) as u64;
    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
    c.g[V1][0] &= 0xffdf;
    c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
    if c.g[S1][0] == 0 {
        c.cycles += 2;
        c.g[V0][0] = 0u64;
        c.cycles += 11;
        finish_fseek(c);
        return Ok(());
    }
    c.cycles += 4;
    c.g[RA][0] = sx(0x0041_7374);
    c.g[A0][0] = c.g[S0][0];
    callee::SREFILL.call(c, 0x0041_7374)?;
    if c.g[V0][0] != 0 {
        fail_flushed(c)?;
        return Ok(());
    }
    c.cycles += 4;
    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
    c.g[V0][0] = (c.g[V1][0] < c.g[S1][0]) as u64;
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[S1][0] as u32));
    if c.g[V0][0] == 0 {
        c.cycles += 3;
        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
        c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V1][0]);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S1][0] as u32));
        c.cycles += 1;
        c.sw(c.g[S0][0] as u32, c.g[V0][0]);
        c.cycles += 2;
        c.g[V0][0] = 0u64;
        c.cycles += 11;
        finish_fseek(c);
        return Ok(());
    }
    fail_flushed(c)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Kernel syscall stubs: each sets its code in `v1` and traps (return address
// `ret`, trap at `ret - 4`), then a due-event check and `jr ra`.

/// Native resume of `sce_fs_rcv_intr_handler` (converted from the `entries` body): any entry
/// other than 0x00427590, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
#[cfg(test)]
mod rcv_tests {
    use super::*;

    use crate::difftest::events::driven;

    driven!(rcv_generated_driven, ee::s15::f_00427590__generated);
}

/// Native resume of `sce_mc_init` (converted from the `generated` body): any entry
/// other than 0x00409940, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// ---------------------------------------------------------------------------
// Small RPC reply callbacks and login steps.

// ---------------------------------------------------------------------------
// add_fdes

// ---------------------------------------------------------------------------
// extract_cie_info

// ---------------------------------------------------------------------------
// execute_cfa_insn

// ---------------------------------------------------------------------------
// matherr

/// `int matherr(struct exception *e)` (0x40f878): compare `e->arg1` against
/// 0 (the SVID hook, which never handles anything) and return 0.
pub fn matherr(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        c.g[A0][0] = c.ld((c.g[A0][0] as u32).wrapping_add(0x8));
        c.g[A1][0] = c.g[A0][0];
        callee::CMPDF2.call(c, 0x0040_f88c)?;
        frame.restore_ra(c, 0);
        c.g[V0][0] = 0;
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// fmodf

// ---------------------------------------------------------------------------
// fmodf_domain

/// Floor's `+11` result-combine tail (break 'b_41eefc): fold the rounded
/// halves back into `a1`/`s3`.
pub(crate) fn floor_combine(c: &mut Cpu) {
    c.cycles += 11;
    c.g[V1][0] = 0xffff_ffff_ffff_ffff;
    c.g[V1][0] >>= 32;
    c.g[A0][0] = c.g[S0][0] << 32;
    c.g[S3][0] &= c.g[V1][0];
    c.g[V0][0] = c.g[S2][0] << 32;
    c.g[S3][0] |= c.g[A0][0];
    c.g[V1][0] = 0xffff_ffff_ffff_ffff;
    c.g[V1][0] <<= 32;
    c.g[V0][0] >>= 32;
    c.g[S3][0] &= c.g[V1][0];
    c.g[A1][0] = c.g[S3][0] | c.g[V0][0];
}

/// Floor's 'b_41ef28 exit: the masked fraction is zero, return `a1`.
pub(crate) fn floor_join_28(c: &mut Cpu) {
    c.cycles += 1;
    c.g[V0][0] = c.g[A1][0];
}

/// Floor's 'b_41ef2c exit: reload the saved high half.
pub(crate) fn floor_join_2c(c: &mut Cpu, frame: Frame) {
    c.cycles += 1;
    frame.restore(c, S0, 0x50);
}

/// Floor's small-exponent mask (`0 <= s1 < 20` and `20 <= s1 < 52`
/// share this shape with different constants): when the fraction bits
/// are all clear the value is integral; otherwise nudge across the
/// boundary and re-check.
pub(crate) fn floor_mask_small(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 6;
    c.g[V0][0] |= 0xffff;
    c.g[S4][0] = sx(((c.g[V0][0] as u32) as i32 >> ((c.g[S1][0] as u32) & 31)) as u32);
    c.g[V1][0] = c.g[S0][0] & c.g[S4][0];
    c.g[V1][0] |= c.g[S2][0];
    c.g[A0][0] = c.g[A1][0];
    if c.g[V1][0] == 0 {
        floor_join_28(c);
        floor_join_2c(c, frame);
        return Ok(());
    }
    c.cycles += 8;
    c.g[V0][0] = 0x4a0000;
    c.g[A1][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x5808));
    callee::ADDDF3.call(c, 0x0041_ee24)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = 0;
    callee::CMPDF2.call(c, 0x0041_ee30)?;
    if (c.g[V0][0] as i64) <= 0 {
        floor_combine(c);
        floor_join_28(c);
        floor_join_2c(c, frame);
        return Ok(());
    }
    c.cycles += 2;
    let s0_nonneg = (c.g[S0][0] as i64) >= 0;
    c.g[V0][0] = !(0u64 | c.g[S4][0]);
    if !s0_nonneg {
        c.cycles += 4;
        c.g[V0][0] = 0x100000;
        c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> ((c.g[S1][0] as u32) & 31)) as u32);
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[V0][0] = !(0u64 | c.g[S4][0]);
    }
    c.cycles += 3;
    c.g[S2][0] = 0;
    c.g[S0][0] &= c.g[V0][0];
    floor_combine(c);
    floor_join_28(c);
    floor_join_2c(c, frame);
    Ok(())
}

/// Floor's large-exponent mask (`52 > s1 >= 20`): same shape as
/// [`floor_mask_small`] with the wider mask.
pub(crate) fn floor_mask_large(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 6;
    c.g[V0][0] = 0xffff_ffff_ffff_0000;
    c.g[V0][0] |= 0xffff;
    c.g[S4][0] = sx((c.g[V0][0] as u32) >> ((c.g[A0][0] as u32) & 31));
    c.g[V1][0] = c.g[S2][0] & c.g[S4][0];
    c.g[A0][0] = c.g[A1][0];
    if c.g[V1][0] == 0 {
        floor_join_28(c);
        floor_join_2c(c, frame);
        return Ok(());
    }
    c.cycles += 8;
    c.g[V0][0] = 0x4a0000;
    c.g[RA][0] = sx(0x0041_eea8);
    c.g[A1][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x5808));
    callee::ADDDF3.call(c, 0x0041_eea8)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = 0;
    callee::CMPDF2.call(c, 0x0041_eeb4)?;
    if (c.g[V0][0] as i64) <= 0 {
        floor_combine(c);
        floor_join_28(c);
        floor_join_2c(c, frame);
        return Ok(());
    }
    c.cycles += 2;
    let s0_nonneg = (c.g[S0][0] as i64) >= 0;
    c.g[V0][0] = !(0u64 | c.g[S4][0]);
    if !s0_nonneg {
        c.cycles += 3;
        c.g[V0][0] = 0x14;
        let s1_not_20 = c.g[S1][0] != c.g[V0][0];
        c.g[V0][0] = 0x34;
        if s1_not_20 {
            c.cycles += 7;
            c.g[V1][0] = 1;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S1][0] as u32));
            c.g[V1][0] = sx((c.g[V1][0] as u32) << ((c.g[V0][0] as u32) & 31));
            c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[V0][0] = (c.g[V1][0] < c.g[S2][0]) as u64;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[S2][0] = c.g[V1][0];
        } else {
            c.cycles += 2;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
        }
        c.cycles += 1;
        c.g[V0][0] = !(0u64 | c.g[S4][0]);
    }
    c.cycles += 1;
    c.g[S2][0] &= c.g[V0][0];
    floor_combine(c);
    floor_join_28(c);
    floor_join_2c(c, frame);
    Ok(())
}

// ---------------------------------------------------------------------------
// floor

/// `double floor(double x)` (0x41ed60): round toward negative infinity by
/// masking the fraction bits the unbiased exponent leaves, nudging across
/// the integer boundary with `__adddf3` when the masked fraction is
/// nonzero.
pub fn floor(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 17;
        let frame = Frame::open(c, 0x60);
        c.g[A1][0] = c.g[A0][0];
        frame.save(c, S0, 0x50);
        frame.save(c, S1, 0x40);
        frame.save(c, S2, 0x30);
        frame.save(c, S3, 0x20);
        frame.save(c, S4, 0x10);
        c.g[V0][0] = c.g[A1][0];
        c.g[S2][0] = c.g[V0][0] << 32;
        c.g[S2][0] = ((c.g[S2][0] as i64) >> 32) as u64;
        c.g[S0][0] = ((c.g[V0][0] as i64) >> 32) as u64;
        c.g[V1][0] = sx(((c.g[S0][0] as u32) as i32 >> 20) as u32);
        c.g[V1][0] &= 0x7ff;
        c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x3ff));
        c.g[V0][0] = ((c.g[S1][0] as i64) < 20) as u64;
        let large = c.g[V0][0] == 0;
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        if large {
            // Large exponent: integral unless the exponent is huge.
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S1][0] as i64) < 52) as u64;
            c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x413));
            if c.g[V0][0] == 0 {
                c.cycles += 3;
                c.g[V0][0] = 0x400;
                let keep = c.g[S1][0] != c.g[V0][0];
                c.g[V0][0] = c.g[A1][0];
                if keep {
                    floor_join_2c(c, frame);
                } else {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0041_ee7c);
                    c.g[A0][0] = c.g[A1][0];
                    callee::ADDDF3.call(c, 0x0041_ee7c)?;
                    frame.restore(c, S0, 0x50);
                }
            } else {
                floor_mask_large(c, frame)?;
            }
        } else {
            c.cycles += 2;
            let s1_nonneg = (c.g[S1][0] as i64) >= 0;
            c.g[V0][0] = 0xf0000;
            if s1_nonneg {
                floor_mask_small(c, frame)?;
            } else {
                c.cycles += 8;
                c.g[V0][0] = 0x4a0000;
                c.g[A1][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x5808));
                callee::ADDDF3.call(c, 0x0041_edb8)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0;
                callee::CMPDF2.call(c, 0x0041_edc4)?;
                if (c.g[V0][0] as i64) <= 0 {
                    floor_combine(c);
                    floor_join_28(c);
                    floor_join_2c(c, frame);
                } else if (c.g[S0][0] as i64) < 0 {
                    c.cycles += 2;
                    c.g[V0][0] = 0x7fff0000;
                    c.cycles += 5;
                    c.g[V0][0] |= 0xffff;
                    c.g[V0][0] = c.g[S0][0] & c.g[V0][0];
                    c.g[V0][0] |= c.g[S2][0];
                    if c.g[V0][0] == 0 {
                        floor_combine(c);
                        floor_join_28(c);
                        floor_join_2c(c, frame);
                    } else {
                        c.cycles += 3;
                        c.g[S0][0] = 0xffff_ffff_bff0_0000;
                        c.g[S2][0] = 0;
                        floor_combine(c);
                        floor_join_28(c);
                        floor_join_2c(c, frame);
                    }
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = 0x7fff0000;
                    c.cycles += 3;
                    c.g[S2][0] = 0;
                    c.g[S0][0] = 0;
                    floor_combine(c);
                    floor_join_28(c);
                    floor_join_2c(c, frame);
                }
            }
        }
        c.cycles += 7;
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore(c, S4, 0x10);
        frame.restore_ra(c, 0);
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// scalbnf

// ---------------------------------------------------------------------------
// scalbnf

/// `float scalbnf(float x, int n)` (0x40f9f8): `x * 2^n` by direct
/// exponent surgery (subnormal inputs normalized first; overflow and
/// underflow saturate through the wide-mul paths).
pub fn scalbnf(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x20);
        c.mfc1(5, 12);
        frame.save_ra(c, 0);
        c.g[A2][0] = c.g[A1][0];
        c.g[A3][0] = 0x7f80_0000;
        c.g[V0][0] = c.g[A2][0] & c.g[A3][0];
        c.g[V1][0] = sx(((c.g[V0][0] as u32) as i32 >> 23) as u32);
        let exp_nonzero = c.g[V1][0] != 0;
        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
        if !exp_nonzero {
            // Zero/subnormal exponent: scale a zero straight; otherwise
            // extract the fraction and normalize it.
            c.cycles += 5;
            c.g[V0][0] = 0x7fff_0000;
            c.g[V0][0] |= 0xffff;
            c.g[V0][0] = c.g[A2][0] & c.g[V0][0];
            c.g[RA][0] = c.ld(c.g[SP][0] as u32);
            if c.g[V0][0] == 0 {
                c.cycles += 3;
                c.mtc1(5, 0);
                c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
            } else {
                c.cycles += 13;
                c.g[AT][0] = 0x4c00_0000;
                c.mtc1(1, 0);
                c.mtc1(5, 1);
                c.mul_s(1, 1, 0);
                c.mfc1(5, 1);
                c.g[A2][0] = c.g[A1][0];
                c.g[V1][0] = c.g[A1][0] & c.g[A3][0];
                c.g[V0][0] = 0xffff_ffff_ffff_0000;
                c.g[V0][0] |= 0x3cb0;
                c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let underflow = c.g[V0][0] != 0;
                c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 23) as u32);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x19));
                if underflow {
                    // Very negative shift: multiply out directly.
                    c.cycles += 5;
                    c.g[AT][0] = 0x0da2_0000;
                    c.g[AT][0] |= 0x4260;
                    c.mtc1(1, 0);
                    c.mul_s(0, 1, 0);
                    scalbnf_join(c)?;
                } else {
                    // Shifted exponent needs the range check.
                    scalbnf_shifted(c)?;
                }
            }
        } else {
            // Normal exponent: shift it, testing inf/nan first.
            scalbnf_shifted(c)?;
        }
        c.cycles += 2;
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

/// Scale's join (break 'b_40fb48): reload the return address and the
/// saved input for the epilogue.
pub(crate) fn scalbnf_join(c: &mut Cpu) -> Flow {
    c.cycles += 2;
    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
    Ok(())
}

/// Scale's shifted-exponent dispatch (break 'b_40fa88): an inf/nan input
/// adds the shift directly; anything else goes through the range check.
pub(crate) fn scalbnf_shifted(c: &mut Cpu) -> Flow {
    c.cycles += 3;
    c.g[V0][0] = 0xff;
    let finite = c.g[V1][0] != c.g[V0][0];
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    if finite {
        scalbnf_range(c)?;
    } else {
        c.cycles += 3;
        c.mtc1(5, 2);
        c.add_s(0, 2, 2);
        scalbnf_join(c)?;
    }
    Ok(())
}

/// Scale's exponent range check: a shifted exponent of `0xff` saturates
/// through the add path; below `-24` it multiplies out; a huge shift
/// saturates through `copysignf`; otherwise the wide multiply.
pub(crate) fn scalbnf_range(c: &mut Cpu) -> Flow {
    c.cycles += 3;
    c.g[V0][0] = ((c.g[V1][0] as i64) < 255) as u64;
    if c.g[V0][0] == 0 {
        // Shifted exponent stays huge: saturate through `copysignf`.
        scalbnf_at_block(c);
        scalbnf_copysignf_path(c)?;
        return Ok(());
    } else {
        // Small shift: check for a direct build first.
        c.cycles += 2;
        let v1_nonpos = (c.g[V1][0] as i64) <= 0;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        if v1_nonpos {
            c.cycles += 3;
            c.g[V0][0] = ((c.g[V1][0] as i64) < -24) as u64;
            let in_range = c.g[V0][0] == 0;
            c.g[V0][0] = 0xc350;
            if in_range {
                // Near normal: widen and multiply.
                c.cycles += 11;
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x19));
                c.g[V0][0] = 0xffff_ffff_807f_0000;
                c.g[V0][0] |= 0xffff;
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 23);
                c.g[V0][0] = c.g[A2][0] & c.g[V0][0];
                c.g[A1][0] = c.g[V0][0] | c.g[V1][0];
                c.g[AT][0] = 0x3300_0000;
                c.mtc1(1, 0);
                c.mtc1(5, 1);
                c.mul_s(0, 1, 0);
                scalbnf_join(c)?;
                return Ok(());
            } else {
                c.cycles += 6;
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A0][0] as i64)) as u64;
                c.g[AT][0] = 0x0da2_0000;
                c.g[AT][0] |= 0x4260;
                c.mtc1(1, 20);
                if c.g[V0][0] != 0 {
                    // Overflow: force inf through `copysignf`.
                    scalbnf_at_block(c);
                }
                scalbnf_copysignf_path(c)?;
                return Ok(());
            }
        } else {
            // Small positive shift: build the scaled value directly.
            c.cycles += 8;
            c.g[V0][0] = 0xffff_ffff_807f_0000;
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 23);
            c.g[V0][0] |= 0xffff;
            c.g[V0][0] = c.g[A2][0] & c.g[V0][0];
            c.g[A1][0] = c.g[V0][0] | c.g[V1][0];
            c.mtc1(5, 0);
            c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
            return Ok(());
        }
    }
}

/// Scale's `0x7149f2ca` saturate block (break 'b_40fafc): load the inf
/// pattern for the `copysignf` multiply.
pub(crate) fn scalbnf_at_block(c: &mut Cpu) {
    c.cycles += 3;
    c.g[AT][0] = 0x7149_0000;
    c.g[AT][0] |= 0xf2ca;
    c.mtc1(1, 20);
}

/// Scale's `copysignf` tail: `copysignf(f20, f13) * f1`.
pub(crate) fn scalbnf_copysignf_path(c: &mut Cpu) -> Flow {
    c.cycles += 5;
    c.mtc1(5, 13);
    c.g[RA][0] = sx(0x0040_fb14);
    c.mov_s(12, 20);
    callee::COPYSIGNF.call(c, 0x0040_fb14)?;
    c.mul_s(0, 0, 20);
    scalbnf_join(c)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// eofread

pub(crate) mod decode {}

// ---------------------------------------------------------------------------
// HUFF_analysis (0x2c8e48)

// ---------------------------------------------------------------------------
// HUFF_DecodeStream (0x2c76c0)

// ---------------------------------------------------------------------------
// EAC_GetUnpackedSize.

// ---------------------------------------------------------------------------
// Small EA utilities.

/// `void EA_FatalError(const char* fmt, ...)` (0x3e60e8): format into a
/// stack buffer, print it on channel 2 (twice when the verbose flag at
/// `0x45100c` is set), then abort. The abort trap ends the machine: tests
/// cover everything up to it with the abort call faked to return.
pub fn ea_fatal_error(c: &mut Cpu) {
    guest(c, |c| {
        const PRINT_RET: u32 = 0x003e_6150;
        const PRINT_TAIL_RET: u32 = 0x003e_6174;
        const ABORT_RET: u32 = 0x003e_617c;
        c.cycles += 14;
        let frame = Frame::open(c, 0x290);
        frame.save_ra(c, 0x200);
        Addr(sp(c).wrapping_add(0x258)).sd(c, c.g[A1][0]);
        Addr(sp(c).wrapping_add(0x260)).sd(c, c.g[A2][0]);
        Addr(sp(c).wrapping_add(0x268)).sd(c, c.g[A3][0]);
        Addr(sp(c).wrapping_add(0x270)).sd(c, c.g[T0][0]);
        Addr(sp(c).wrapping_add(0x278)).sd(c, c.g[T1][0]);
        Addr(sp(c).wrapping_add(0x280)).sd(c, c.g[T2][0]);
        Addr(sp(c).wrapping_add(0x288)).sd(c, c.g[T3][0]);
        c.swc1(12, sp(c).wrapping_add(0x248));
        c.swc1(14, sp(c).wrapping_add(0x24c));
        c.swc1(16, sp(c).wrapping_add(0x250));
        let null_fmt = c.g[A0][0] == 0;
        c.swc1(18, sp(c).wrapping_add(0x254));
        if null_fmt {
            c.cycles += 2;
            c.sb(sp(c), 0);
            c.g[A1][0] = 0x490000;
        } else {
            c.cycles += 6;
            c.g[A1][0] = c.g[A0][0];
            c.g[A2][0] = sx(sp(c).wrapping_add(0x258));
            c.g[RA][0] = sx(0x003e_6130);
            c.g[A0][0] = sx(sp(c));
            call_ptr(c, callee::VSPRINTF, 0x003e_6130)?;
            c.g[A1][0] = 0x490000;
        }
        // Print the buffer on channel 2, then again with the verbose detail
        // when the flag at 0x45100c is set.
        c.cycles += 8;
        c.g[A2][0] = sx(sp(c));
        c.g[A0][0] = 0x2;
        c.g[RA][0] = sx(PRINT_RET);
        c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x5ef0));
        callee::DEBUG_PRINTF.call(c, PRINT_RET)?;
        c.g[V0][0] = 0x450000;
        c.g[A2][0] = Addr(r32(c, V0).wrapping_add(0x100c)).lw(c);
        let verbose = c.g[A2][0] != 0;
        c.g[V0][0] = 0x450000;
        if verbose {
            c.cycles += 5;
            c.g[A1][0] = 0x490000;
            c.g[A3][0] = Addr(r32(c, V0).wrapping_add(0x1010)).lw(c);
            c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x5f00));
            c.g[RA][0] = sx(PRINT_TAIL_RET);
            c.g[A0][0] = 0x2;
            callee::DEBUG_PRINTF.call(c, PRINT_TAIL_RET)?;
        }
        c.cycles += 5;
        callee::EA_ABORT.call(c, ABORT_RET)?;
        c.g[RA][0] = Addr(sp(c).wrapping_add(0x200)).ld(c);
        frame.close(c);
        Ok(())
    })
}

/// `void EA_DebugMessage(const char* fmt, ...)` (0x3e6070): format into a
/// stack buffer and hand it to the abort-message hook at `0x450dd8`; a null
/// `fmt` sends an empty message.
pub fn ea_debug_message(c: &mut Cpu) {
    guest(c, |c| {
        const VSPRINTF_RET: u32 = 0x003e_60b8;
        const HOOK_RET: u32 = 0x003e_60dc;
        const HOOK_TABLE: u32 = 0x0045_0dd8;
        c.cycles += 14;
        let frame = Frame::open(c, 0x290);
        frame.save_ra(c, 0x200);
        Addr(sp(c).wrapping_add(0x258)).sd(c, c.g[A1][0]);
        Addr(sp(c).wrapping_add(0x260)).sd(c, c.g[A2][0]);
        Addr(sp(c).wrapping_add(0x268)).sd(c, c.g[A3][0]);
        Addr(sp(c).wrapping_add(0x270)).sd(c, c.g[T0][0]);
        Addr(sp(c).wrapping_add(0x278)).sd(c, c.g[T1][0]);
        Addr(sp(c).wrapping_add(0x280)).sd(c, c.g[T2][0]);
        Addr(sp(c).wrapping_add(0x288)).sd(c, c.g[T3][0]);
        c.swc1(12, sp(c).wrapping_add(0x248));
        c.swc1(14, sp(c).wrapping_add(0x24c));
        c.swc1(16, sp(c).wrapping_add(0x250));
        let null_fmt = c.g[A0][0] == 0;
        c.swc1(18, sp(c).wrapping_add(0x254));
        if null_fmt {
            c.cycles += 2;
            c.sb(sp(c), 0);
            c.g[V0][0] = 0x450000;
        } else {
            c.cycles += 6;
            c.g[A1][0] = c.g[A0][0];
            c.g[A2][0] = sx(sp(c).wrapping_add(0x258));
            c.g[RA][0] = sx(VSPRINTF_RET);
            c.g[A0][0] = sx(sp(c));
            call_ptr(c, callee::VSPRINTF, VSPRINTF_RET)?;
            c.g[V0][0] = 0x450000;
        }
        c.cycles += 8;
        c.g[A0][0] = 0x490000;
        c.g[V1][0] = Addr(HOOK_TABLE).lw(c);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x5ee8));
        c.g[RA][0] = sx(HOOK_RET);
        c.g[A1][0] = sx(sp(c));
        let hook = r32(c, V1);
        c.pc = hook;
        call_indirect(c, hook);
        returned(c, HOOK_RET)?;
        c.g[RA][0] = Addr(sp(c).wrapping_add(0x200)).ld(c);
        frame.close(c);
        Ok(())
    })
}

/// `int Serialize_ReadString(void *stream, ...)` (0x2d27b0): read bytes up
/// to a terminator (at most 1000), returning the count.
pub fn serialize_read_string(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002d_27b0 => {
                    c.cycles += 14;
                    let frame = Frame::open(c, 0x60);
                    c.g[V0][0] = 0x1;
                    frame.save(c, 16, 0x50);
                    c.g[V1][0] = 0x4d0000;
                    frame.save(c, 17, 0x40);
                    c.g[S0][0] = 0u64;
                    frame.save(c, 18, 0x30);
                    c.g[S1][0] = c.g[A0][0];
                    frame.save(c, 19, 0x20);
                    c.g[S2][0] = sx((c.g[V1][0] as u32).wrapping_add(0x49b8));
                    frame.save_ra(c, 0x10);
                    c.g[S3][0] = c.g[A1][0];
                    c.sb(c.g[SP][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = c.g[S1][0];
                    pc = 0x002d_27e8;
                    continue;
                }
                0x002d_27e8 => {
                    c.cycles += 9;
                    c.g[A1][0] = c.g[SP][0];
                    SERIALIZE_READ_U8.call(c, 0x002d_27f0)?;
                    c.g[V1][0] = c.lbu(c.g[SP][0] as u32);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.sb((c.g[V0][0] as u32).wrapping_sub(0x1), c.g[V1][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 24);
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 1000i64) as u64;
                    if !t {
                        c.cycles += 2;
                        let t = c.g[V0][0] != 0u64;
                        c.g[A0][0] = c.g[S1][0];
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x002d_27e8);
                            }
                            pc = 0x002d_27e8;
                            continue;
                        }
                    }
                    c.cycles += 3;
                    c.g[V0][0] = 0x3e8;
                    if c.g[S0][0] == c.g[V0][0] {
                        c.sb((c.g[S2][0] as u32).wrapping_add(0x3e7), 0u64);
                    }
                    c.cycles += 18;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A2][0] = 0x100;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6768));
                    OPERATOR_NEW_NAMED.call(c, 0x002d_2838)?;
                    c.g[A1][0] = c.g[S2][0];
                    c.sw(c.g[S3][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0041_66f4, 0x002d_2848)?;
                    c.g[V0][0] = c.g[S0][0];
                    let frame = Frame { size: 0x60 };
                    frame.restore(c, 17, 0x40);
                    frame.restore(c, 16, 0x50);
                    frame.restore(c, 18, 0x30);
                    frame.restore(c, 19, 0x20);
                    frame.restore_ra(c, 0x10);
                    frame.close(c);
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002d_27b0, 0x002d_2868);
                    return Ok(());
                }
            }
        }
    })
}

/// `int Serialize_ReadQuat(void *stream, float *q)` (0x2d26f8): read 4
/// words into `q`, returning their sum.
pub fn serialize_read_quat(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        c.cycles += 38;
        let frame = Frame::open(c, 0x60);
        frame.save(c, 17, 0x40);
        frame.save(c, 18, 0x30);
        c.g[S1][0] = c.g[A0][0];
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, 16, 0x50);
        frame.save_ra(c, 0x20);
        c.g[A1][0] = sx(frame.at(c, 0x10));
        SERIALIZE_READ_U32.call(c, 0x002d_271c)?;
        c.g[A1][0] = sx(frame.at(c, 0x14));
        c.g[A0][0] = c.g[S1][0];
        c.g[S0][0] = c.g[V0][0];
        SERIALIZE_READ_U32.call(c, 0x002d_272c)?;
        c.g[A1][0] = sx(frame.at(c, 0x18));
        c.g[A0][0] = c.g[S1][0];
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        SERIALIZE_READ_U32.call(c, 0x002d_273c)?;
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = sx(frame.at(c, 0x1c));
        SERIALIZE_READ_U32.call(c, 0x002d_274c)?;
        c.lwc1(3, frame.at(c, 0x10));
        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.lwc1(0, frame.at(c, 0x14));
        c.lwc1(1, frame.at(c, 0x18));
        c.lwc1(2, frame.at(c, 0x1c));
        c.swc1(3, frame.at(c, 0xc));
        c.swc1(0, frame.at(c, 0));
        c.swc1(1, frame.at(c, 0x4));
        c.swc1(2, frame.at(c, 0x8));
        frame.restore(c, 16, 0x50);
        c.lq(3, frame.at(c, 0));
        frame.restore(c, 17, 0x40);
        c.sq(3, c.g[S2][0] as u32);
        frame.restore(c, 18, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `int Serialize_ReadVec3(void *stream, float *v)` (0x2d25a0): read 3
/// words into `v`, returning their sum.
pub fn serialize_read_vec3(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002d_25a0 => {
                    c.cycles += 12;
                    let frame = Frame::open(c, 0x70);
                    frame.save(c, 16, 0x60);
                    frame.save(c, 17, 0x50);
                    c.g[S0][0] = c.g[SP][0];
                    frame.save(c, 18, 0x40);
                    c.g[S1][0] = 0x2;
                    frame.save(c, 19, 0x30);
                    c.g[S2][0] = 0u64;
                    frame.save(c, 20, 0x20);
                    c.g[S3][0] = c.g[A0][0];
                    frame.save_ra(c, 0x10);
                    c.g[S4][0] = c.g[A1][0];
                    pc = 0x002d_25d0;
                    continue;
                }
                0x002d_25d0 => {
                    c.cycles += 7;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S3][0];
                    SERIALIZE_READ_U32.call(c, 0x002d_25dc)?;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[S1][0] as i64) >= 0;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x002d_25d0);
                        }
                        pc = 0x002d_25d0;
                        continue;
                    }
                    c.cycles += 15;
                    let frame = Frame { size: 0x70 };
                    c.ldl(3, frame.at(c, 0x7));
                    c.ldr(3, frame.at(c, 0));
                    c.g[A0][0] = c.lw(frame.at(c, 0x8));
                    c.sdl(3, c.g[S4][0] as u32 + 0x7);
                    c.sdr(3, c.g[S4][0] as u32);
                    c.g[V0][0] = c.g[S2][0];
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                    let frame = Frame { size: 0x70 };
                    frame.restore(c, 16, 0x60);
                    frame.restore(c, 17, 0x50);
                    frame.restore(c, 18, 0x40);
                    frame.restore(c, 19, 0x30);
                    frame.restore(c, 20, 0x20);
                    frame.restore_ra(c, 0x10);
                    frame.close(c);
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002d_25a0, 0x002d_25fc);
                    return Ok(());
                }
            }
        }
    })
}

/// The 4-byte stub at 0x3a39dc: stores `f1` at `t0 + 0x64`, then falls into
/// the code at 0x3a39e0 (a tail jump).
pub fn store_f1_tail_003a39e0(c: &mut Cpu) {
    c.cycles += 1;
    c.swc1(1, (c.g[T0][0] as u32).wrapping_add(0x64));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

/// Epilogue `return s0` of a function (0x421f08, resumable at 0x421f0c):
/// reload `ra` and `s0`, drop the 0x20-byte frame.
pub fn f_00421f08(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x0042_1f08 => {
                c.cycles += 1;
                c.g[V0][0] = c.g[S0][0];
                pc = 0x0042_1f0c;
                continue;
            }
            0x0042_1f0c => {
                c.cycles += 4;
                c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                c.pc = t;
                return;
            }
            _ => {
                c.jump_out(pc, 0x0042_1f08, 0x0042_1f1c);
                return;
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::difftest::check;

    use crate::difftest::fakes;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_COUNT;
    use crate::difftest::fill;
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    pub(crate) use crate::game::main::ssxapp::tests::f;
    pub(crate) use crate::game::visualfx::lensfx::tests::painter_sun;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    // ----------------------------------------------------------------- sun

    /// Bit n set: fake call n returns 0 (for the off-screen test).
    pub(crate) const ZERO_RESULTS: u32 = fakes::LOG + 0x34;

    pub(crate) fn fake_maybe_zero(c: &mut Cpu, target: u32) {
        fake_call(c, target);
        let n = c.bus.read32(LOG_COUNT).wrapping_sub(1);
        if n < 32 && c.bus.read32(ZERO_RESULTS) >> n & 1 != 0 {
            c.g[V0][0] = 0;
        }
    }

    /// `LensFX_UpdateSunPosition` input. Fake calls: 0 the sun texture
    /// (-1 for a quarter of the seeds), 1 the azimuth, 2 the elevation
    /// (each 0.0 for some seeds: the `.lit4` default angles), 3 the
    /// off-screen test (0 = on screen for half the seeds), 4 the
    /// projection. `Math_SinCos` runs for real.
    pub(crate) fn sun_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x4c46_5853, 5);
        c.hooks.miss = fake_maybe_zero;
        let fx = DATA + 0x1000;
        let cam = DATA + 0x2000;
        let gfx = DATA + 0x3000;
        let results = DATA + 0x100;
        // Painter views 6 and 7 share one sun object.
        for view in [6, 7] {
            painter_sun(
                c,
                &mut r,
                view,
                DATA + 0x200,
                DATA + 0x6000,
                &[0xd8, 0xe0, 0x108],
            );
        }
        // The projection interface.
        c.bus.write32(GAME_GP + 0x2a90, gfx);
        c.bus.write32(gfx + 0x10d8, DATA + 0x7000);
        for (i, off) in [0x2d8u32, 0x2e0].into_iter().enumerate() {
            let delta = (r.next_u32() as i16 as i32 % 64) & !3;
            c.bus.write16(DATA + 0x7000 + off, delta as u16);
            c.bus
                .write32(DATA + 0x7000 + off + 4, FAKE + 0x40 + 0x10 * i as u32);
        }
        // Forced fake results: pointers to the texture / azimuth /
        // elevation words.
        let texture = if seed % 4 == 0 {
            u32::MAX
        } else {
            r.next_u32() % 8
        };
        c.bus.write32(results, texture);
        let az = if seed % 3 == 0 { 0 } else { f(&mut r, 360.0) };
        let el = if seed % 5 < 2 { 0 } else { f(&mut r, 90.0) };
        c.bus.write32(results + 4, az);
        c.bus.write32(results + 8, el);
        for (n, p) in [results, results + 4, results + 8].into_iter().enumerate() {
            c.bus.write32(fakes::LOG_RESULTS + 4 * n as u32, p);
        }
        c.bus
            .write32(ZERO_RESULTS, if seed % 2 == 0 { 1 << 3 } else { 0 });
        // `.lit4`: degrees to radians, the default angles.
        c.bus
            .write32(GAME_GP - 0x38c0, (std::f32::consts::PI / 180.0).to_bits());
        c.bus.write32(GAME_GP - 0x38bc, f(&mut r, 3.0));
        c.bus.write32(GAME_GP - 0x38b8, f(&mut r, 1.5));
        // The camera: viewport, view rows, translation, distance.
        for i in 0..4 {
            c.bus.write32(cam + 4 * i, f(&mut r, 640.0));
        }
        for i in 4..0x16 {
            c.bus.write32(cam + 4 * i, f(&mut r, 2.0));
        }
        c.bus.write32(cam + 0x40, f(&mut r, 1000.0));
        c.bus.write32(cam + 0x44, f(&mut r, 1000.0));
        c.bus.write32(cam + 0x48, f(&mut r, 1000.0));
        c.bus.write32(cam + 0x58, f(&mut r, 3000.0));
        fill(c, &mut r, fx, 16);
        fill(c, &mut r, fx + 0x1f0, 8);
        c.g[A0][0] = sx(fx);
        c.g[A1][0] = sx(cam);
        c.g[A2][0] = if seed % 7 < 3 {
            0
        } else {
            r.next_u32() as u64 | 1
        };
    }

    #[test]
    fn lens_fx_update_sun_position_matches() {
        covered(
            ssx3_ee::s09::f_002f4db8__generated,
            super::lens_fx_update_sun_position,
            300,
            &|c, seed| sun_setup(c, seed),
        );
    }
    use super::*;

    /// `HUD_DrawMeterBar`: a HUD object whose sprite table (+0x4fc, style
    /// 0..3) points at three of four sprites with random UVs; layout
    /// elements -1..4 (the element byte comes with junk upper bits) with
    /// small positions, heights 8..300 (sometimes negative: no texture, so
    /// 0), scales 0.25..2 and random align/blend bytes; segment scale
    /// 0.5..1.5 and count -1..5; colour, align flags, an out rect on 3 of 4
    /// seeds; fill (f12) exactly 1 (full bar) on every third seed, else
    /// 0..1.1 (the partial bar's caps and segments clipped or not, the
    /// segment loop ending at the fill line or at the count); sx/sy (f13,
    /// f14) 0.5..2. The renderer at gp-0x854 has a render-state record and
    /// a vtable whose `DrawPrims` (+0x238) is a fake that logs every
    /// register and sometimes unwinds. The HUD layout callees run for real.
    #[test]
    fn hud_draw_meter_bar_matches() {
        use crate::difftest::fakes::{covered, machine, FAKE};
        use crate::difftest::{DATA, GAME_GP};
        const HUD: u32 = DATA;
        const ELEMS: u32 = DATA + 0x1000;
        const SEG: u32 = DATA + 0x1400;
        const COLOUR: u32 = DATA + 0x1410;
        const RECT: u32 = DATA + 0x1420;
        const SPRITE: u32 = DATA + 0x1500;
        const RENDERER: u32 = DATA + 0x2000;
        const STATE: u32 = DATA + 0x4000;
        const VT: u32 = DATA + 0x4100;
        covered(
            ee::s05::f_0021d1a0__generated,
            hud_draw_meter_bar,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x21d1a0, 8);
                let unit = |r: &mut crate::difftest::Rng, lo: f32, steps: u32, step: f32| {
                    (lo + (r.next_u32() % steps) as f32 * step).to_bits()
                };
                // Sprites: id, v0, u0, u1, v1.
                for k in 0..4 {
                    let s = SPRITE + 0x20 * k;
                    c.bus.write32(s, r.next_u32());
                    for off in [0xc, 0x10, 0x14, 0x18] {
                        c.bus.write32(s + off, r.f32(1.0));
                    }
                }
                for style in 0..4 {
                    for i in 0..3 {
                        let p = SPRITE + 0x20 * (r.next_u32() % 4);
                        c.bus
                            .write32(HUD + meter_bar::SPRITES + 0xc * style + 4 * i, p);
                    }
                }
                // Layout elements -1..4.
                for i in 0..6u32 {
                    let e = ELEMS - 0x24 + 0x24 * i;
                    c.bus.write16(e, (r.next_u32() % 640) as u16);
                    c.bus.write16(e + 2, (r.next_u32() % 448) as u16);
                    c.bus.write16(e + 4, (1 + r.next_u32() % 64) as u16);
                    let h = if r.next_u32() % 8 == 0 {
                        -((r.next_u32() % 16) as i16)
                    } else {
                        (8 + r.next_u32() % 293) as i16
                    };
                    c.bus.write16(e + 6, h as u16);
                    for off in [8, 0xc] {
                        let s = unit(&mut r, 0.25, 8, 0.25);
                        c.bus.write32(e + off, s);
                    }
                    for off in [0x10, 0x14, 0x18, 0x1c] {
                        c.bus.write32(e + off, r.f32(1.0));
                    }
                    c.bus.write8(e + 0x20, (r.next_u32() % 4) as u8);
                    c.bus.write8(e + 0x21, (r.next_u32() % 4) as u8);
                    c.bus.write8(e + 0x22, r.next_u32() as u8);
                }
                let seg_scale = unit(&mut r, 0.5, 5, 0.25);
                c.bus.write32(SEG, seg_scale);
                c.bus
                    .write32(SEG + 4, ((r.next_u32() % 7) as i32 - 1) as u32);
                for i in 0..4 {
                    c.bus.write32(COLOUR + 4 * i, r.f32(1.0));
                }
                // The renderer: render state and DrawPrims.
                c.bus.write32(GAME_GP - meter_bar::RENDERER, RENDERER);
                c.bus.write32(RENDERER + meter_bar::STATE_TOP, STATE);
                c.bus.write32(STATE + meter_bar::STATE_FLAGS, r.next_u32());
                c.bus.write32(RENDERER + meter_bar::VPTR, VT);
                c.bus
                    .write16(VT + meter_bar::DRAW_PRIMS, ((r.next_u32() % 16) * 4) as u16);
                c.bus.write32(VT + meter_bar::DRAW_PRIMS + 4, FAKE);
                // Arguments.
                let idx = (r.next_u32() % 6) as i32 - 1;
                c.g[A0][0] = HUD as u64;
                c.g[A1][0] = ELEMS as u64;
                c.g[A2][0] = (r.next_u32() & !0xff) as u64 | (idx as u8) as u64;
                c.g[A3][0] = (r.next_u32() % 4) as u64;
                c.g[T0][0] = SEG as u64;
                c.g[T1][0] = COLOUR as u64;
                c.g[T2][0] = (r.next_u32() % 4) as u64;
                c.g[T3][0] = if seed % 4 == 0 { 0 } else { RECT as u64 };
                c.f[12] = if seed % 3 == 0 {
                    0x3f80_0000
                } else {
                    ((r.next_u32() % 1101) as f32 / 1000.0).to_bits()
                };
                c.f[13] = unit(&mut r, 0.5, 7, 0.25);
                c.f[14] = unit(&mut r, 0.5, 7, 0.25);
            },
        );
    }

    use crate::difftest::fakes::LOG_UNWIND_AT;
    use crate::difftest::{elf_image, put_vec};

    // ------------------------------------------------------------------
    // ChaseCameraAlgorithm_ApplyAirSwing (0x164878).

    /// The chase-camera state, its swing info, the camera target ("rig",
    /// first word its vtable), the vtable and the rider the target points at.
    /// All above the fake results (`DATA..DATA+0x40000`), the heap arena
    /// (`DATA+0x40000..+0x80000`) and the fake log / world (`DATA+0x10_0000`).
    pub(crate) const AS_ME: u32 = DATA + 0x20_0000;

    pub(crate) const AS_INFO: u32 = DATA + 0x20_1000;

    pub(crate) const AS_RIG: u32 = DATA + 0x20_2000;

    pub(crate) const AS_VT: u32 = DATA + 0x20_2800;

    pub(crate) const AS_RIDER: u32 = DATA + 0x20_3000;

    /// Fields of the state (`ChaseCameraAlgorithm`).
    pub(crate) const AS_EYE_TARGET: u32 = 0x20;

    pub(crate) const AS_EYE: u32 = 0x40;

    pub(crate) const AS_TARGET: u32 = 0x30;

    pub(crate) const AS_SWING_CLOCK: u32 = 0x22c;

    pub(crate) const AS_DURATION: u32 = 0x230;

    pub(crate) const AS_TIME: u32 = 0x234;

    pub(crate) const AS_BLEND_OUT: u32 = 0x23c;

    pub(crate) const AS_BLEND_A: u32 = 0x240;

    pub(crate) const AS_BLEND_B: u32 = 0x244;

    pub(crate) const AS_AIRBORNE: u32 = 0x2d0;

    pub(crate) const AS_SWINGING: u32 = 0x2d8;

    pub(crate) const AS_SPLINE: u32 = 0x334;

    /// A real leaf that returns 0 (`v0 = 0; jr ra`), for the "no swing" answer
    /// of vtable slot 0x98 (the fakes never return 0).
    pub(crate) const RETURN_ZERO: u32 = 0x0014_06c0;

    /// `cCSICubicSpline_InitWithStartSlope` / `cCSICubicSpline_AddPoint`.
    pub(crate) const SPLINE_INIT: u32 = 0x0031_d738;

    pub(crate) const SPLINE_ADD: u32 = 0x0031_d7e0;

    /// Call a real guest function from the setup with `f12`/`f13` set.
    pub(crate) fn setup_call(
        c: &mut Cpu,
        addr: u32,
        f: GuestFn,
        a0: u32,
        a1: u64,
        f12: f32,
        f13: f32,
    ) {
        c.f[12] = f12.to_bits();
        c.f[13] = f13.to_bits();
        crate::game::camera::camera::tests::run(c, addr, f, &[sx(a0), a1]);
    }

    /// One air-swing frame: airborne or not, swing running or about to start
    /// (rig says yes / no), the spline initialised in the call itself or
    /// built beforehand (a live 9-point spline on the test heap), blend-out
    /// and the final minimum-distance clamp; every rig query is a logging fake
    /// (some unwind), `CheckDistanceReset` and the spline/maths are real.
    #[test]
    fn chase_camera_algorithm_apply_air_swing_matches() {
        covered(
            ee::s01::f_00164878__generated,
            crate::game::camera::camera::chase_camera_apply_air_swing,
            300,
            &|c, seed| {
                elf_image(c);
                let mut r = crate::game::camera::camera::tests::alloc_base(c, seed, 0x0016_4878);
                // Fake calls: 0x98 (n=0), 0x60 (1, 2), 0x80 (3), reset slot 8.
                let unwind = if seed % 3 == 0 {
                    r.next_u32() % 5
                } else {
                    u32::MAX
                };
                c.bus.write32(LOG_UNWIND_AT, unwind);
                for i in 0..0x360 / 4 {
                    c.bus.write32(AS_ME + 4 * i, 0);
                }
                // The rig: vtable, rider pointer (CheckDistanceReset's reset).
                c.bus.write32(AS_RIG, AS_VT);
                c.bus.write32(AS_RIG + 4, AS_RIDER);
                for (i, slot) in [0x08u32, 0x60, 0x80, 0x98].into_iter().enumerate() {
                    let delta = (r.next_u32() % 0x40) & !3;
                    c.bus.write16(AS_VT + slot, delta as u16);
                    c.bus.write32(AS_VT + slot + 4, FAKE + 0x10 * i as u32);
                }
                if seed % 5 == 0 {
                    c.bus.write32(AS_VT + 0x98 + 4, RETURN_ZERO);
                }
                put_vec(c, AS_RIDER + 0x1b0, [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0]);
                c.bus.write32(AS_ME + AS_TARGET, AS_RIG);
                // World up (D_004FF160) and random vectors where the fake
                // results point (below the pool allocator's tables at
                // DATA+0x20000; above them the fakes read allocator words).
                put_vec(c, 0x004f_f160, [0, 0, 1.0f32.to_bits(), 0]);
                for i in 0..0x2_0000 / 4 {
                    let v = if i % 4 == 3 { 0 } else { r.f32(1.0) };
                    c.bus.write32(DATA + 4 * i, v);
                }
                let big = if seed % 7 == 0 { 30.0 } else { 600.0 };
                put_vec(
                    c,
                    AS_ME + AS_EYE_TARGET,
                    [r.f32(big), r.f32(big), r.f32(big), 0],
                );
                put_vec(c, AS_ME + AS_EYE, [r.f32(big), r.f32(big), r.f32(big), 0]);
                for off in [0x110u32, 0x120, 0x130, 0x140, 0x150, 0x160, 0x170, 0x180] {
                    put_vec(
                        c,
                        AS_ME + off,
                        [r.f32(300.0), r.f32(300.0), r.f32(300.0), 0],
                    );
                }
                put_vec(
                    c,
                    AS_INFO + 0x10,
                    [r.f32(600.0), r.f32(600.0), r.f32(600.0), 0],
                );
                put_vec(c, AS_INFO + 0x20, [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0]);
                let airborne = seed % 4 != 0;
                let swinging = seed % 3 == 1;
                c.bus.write32(AS_ME + AS_AIRBORNE, airborne as u32);
                c.bus.write32(AS_ME + AS_SWINGING, swinging as u32);
                c.bus.write32(AS_ME + AS_SWING_CLOCK, r.f32(1.0));
                c.bus.write32(
                    AS_ME + AS_DURATION,
                    (2.3 + (r.next_u32() % 100) as f32 / 50.0).to_bits(),
                );
                let time = (r.next_u32() % 400) as f32 / 100.0;
                c.bus.write32(AS_ME + AS_TIME, time.to_bits());
                c.bus.write32(AS_ME + 0x238, r.f32(1.5));
                let blend = |r: &mut Rng, zero: bool| {
                    if zero {
                        0
                    } else {
                        ((r.next_u32() % 100) as f32 / 100.0).to_bits()
                    }
                };
                let z = seed % 6 == 2;
                let v = blend(&mut r, z);
                c.bus.write32(AS_ME + AS_BLEND_OUT, v);
                let v = blend(&mut r, seed % 5 == 3);
                c.bus.write32(AS_ME + AS_BLEND_A, v);
                let v = blend(&mut r, seed % 7 == 4);
                c.bus.write32(AS_ME + AS_BLEND_B, v);
                if swinging {
                    // A live spline, as the start of the swing leaves it.
                    let spl = AS_ME + AS_SPLINE;
                    setup_call(c, SPLINE_INIT, ee::s10::f_0031d738, spl, 9, 0.0, 0.0);
                    let mut y = 0.0f32;
                    for i in 0..9 {
                        y += (r.next_u32() % 100) as f32 / 800.0;
                        setup_call(
                            c,
                            SPLINE_ADD,
                            ee::s10::f_0031d7e0,
                            spl,
                            0,
                            i as f32 / 8.0,
                            y,
                        );
                    }
                }
                // Arguments: (this, info, blend-out time).
                c.g[A0][0] = sx(AS_ME);
                c.g[A1][0] = sx(AS_INFO);
                c.f[12] = ((r.next_u32() % 100) as f32 / 100.0 + 0.1).to_bits();
                c.g[RA][0] = crate::difftest::RA as u64;
                c.pc = 0x0016_4878;
            },
        );
    }

    // ------------------------------------------------------------------
    // Rider_FindRail (0x108a48).

    // ------------------------------------------------------------------
    // HUD_AlignX (0x21e750).

    use crate::difftest::fakes::{vtable, LOG_RESULTS};
    use crate::difftest::{fresh, put_words};

    // -- 0x002f1510 RiderBase_RenderAttackFX ----------------------------------

    // ------------------------------------------------------- LensFX_DrawSun

    /// Rider_SetSlew0Target: below and above full-lean speed, rate below,
    /// inside and above its bounds, states 2/3/13 and others.
    #[test]
    fn rider_set_slew0_target_matches() {
        check(
            ee::s00::f_00113e80__generated,
            rider_set_slew0_target,
            300,
            &|c, seed| {
                let mut r = Rng(0x113e_8000 ^ seed as u64);
                scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                let rider = DATA;
                c.g[A0][0] = sx(rider);
                let v = if seed % 3 == 0 { 900.0 } else { 300.0 };
                for k in 0..4 {
                    c.bus.write32(rider + RIDER_VELOCITY + 4 * k, r.f32(v));
                }
                c.f[12] = if seed % 7 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(2.0)
                };
                c.bus.write32(rider + RIDER_SLEW0, r.f32(2.0));
                put_words(
                    c,
                    GAME_GP - GP_SLEW0_FULL_SPEED,
                    &[
                        694.538_8f32.to_bits(),
                        12.002_403f32.to_bits(),
                        0.1f32.to_bits(),
                        14.001_209f32.to_bits(),
                        0.756_134f32.to_bits(),
                        (1.0f32 / 60.0).to_bits(),
                    ],
                );
                let state = [2, 3, 13, 0, 1, 4, 12, 14][(r.next_u32() % 8) as usize];
                c.bus.write32(rider + RIDER_MAIN_STATE, state);
            },
        );
    }

    // --- PATH_UpdateTracks -------------------------------------------------

    /// A float in [lo, hi) as its bit pattern.
    pub(crate) fn uf(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        (lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)).to_bits()
    }

    pub(crate) fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    /// HUD_DrawSpeedometer: the BELibrary dummy and interface (a fake
    /// method), the rider's velocity method a fake returning a random vector,
    /// random settings (units bit both ways), HUD elements and text object as
    /// in the position-panel test, speeds giving one to three digits; real
    /// HUD/font/sprintf/strlen callees.
    #[test]
    fn hud_draw_speedometer_matches() {
        use super::speedo::*;
        covered(
            ee::s05::f_002200c0__generated,
            hud_draw_speedometer,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x22_00c0, 2);
                c.pc = 0x0022_00c0;
                let gp = GAME_GP;
                let (hud, elems, rider, text) = (DATA, DATA + 0x1000, DATA + 0x1c00, DATA + 0x800);
                // BELibrary singleton and interface slot 0 with a fake method.
                c.bus.write32(gp - 0x1f04, DATA + 0x30_0000);
                c.bus.write32(gp - 0x1efc, 0);
                let lib_if = DATA + 0x3000;
                c.bus.write32(0x0053_08a8, lib_if);
                let vt = vtable(c, &mut r, &[8]);
                c.bus.write32(lib_if + 4, vt);
                let vt2 = vtable(c, &mut r, &[SLOT_GET_VELOCITY]);
                c.bus.write32(rider + RIDER_VELOCITY, vt2);
                let vel = DATA + 0x2000;
                c.bus.write32(LOG_RESULTS + 4, vel);
                for k in 0..4 {
                    let v = uf(&mut r, -70.0, 70.0);
                    c.bus.write32(vel + 4 * k, v);
                }
                // The settings block (word 0: the units flag).
                fill(c, &mut r, SETTINGS, 0x288 / 4);
                let w0 = r.next_u32() & !(UNITS_FLAG as u32);
                c.bus.write32(
                    SETTINGS,
                    w0 | if seed % 2 == 0 { UNITS_FLAG as u32 } else { 0 },
                );
                put_cstr(c, NUMBER_FORMAT, b"%d");
                put_cstr(c, LABEL_A, b"MPH");
                put_cstr(c, LABEL_B, b"KPH");
                for off in [
                    GP_NEG_SPEED_SCALE,
                    GP_NEG_UNITS_FACTOR,
                    GP_NEG_SCALE_SHORT,
                    GP_NEG_SCALE_LONG,
                    GP_NEG_LABEL_OFFSET,
                ] {
                    let v = uf(&mut r, 0.2, 3.0);
                    c.bus.write32(gp - off, v);
                }
                // The HUD, its text object and elements.
                c.bus.write32(hud + HUD_TEXT, text);
                c.bus.write32(text + TEXT_BASE_SCALE, uf(&mut r, 1.0, 20.0));
                c.bus
                    .write32(text + TEXT_BASE_SCALE + 4, uf(&mut r, 1.0, 20.0));
                c.bus.write32(text + TEXT_LINE, r.next_u32() % 32);
                for i in 0..48u32 {
                    let e = elems + 0x24 * i;
                    c.bus.write16(e, (r.next_u32() % 640) as u16);
                    c.bus.write16(e + 2, (r.next_u32() % 448) as u16);
                    c.bus.write16(e + 4, (r.next_u32() % 64) as u16);
                    c.bus.write16(e + 6, (r.next_u32() % 64) as u16);
                    for k in 0..4 {
                        let v = uf(&mut r, 0.0, 1.0);
                        c.bus.write32(e + 0x10 + 4 * k, v);
                    }
                    c.bus.write8(e + 0x20, (r.next_u32() % 3) as u8);
                    c.bus.write8(e + 0x21, (r.next_u32() % 3) as u8);
                    c.bus.write8(e + 0x22, (r.next_u32() % 8) as u8);
                }
                // Font_DrawText's globals (as in the position-panel test).
                c.bus.write32(gp - 0xf28, DATA + 0x1800);
                fill(c, &mut r, DATA + 0x1800, 4);
                c.bus.write32(gp - 0x854, DATA + 0x1900);
                c.bus.write32(DATA + 0x1900 + 0xe84, DATA + 0x1a00);
                c.bus.write32(DATA + 0x1a00 + 8, r.next_u32());
                c.g[A0][0] = sx(hud);
                c.g[A1][0] = sx(elems);
                c.g[A2][0] = sx(rider);
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    /// StreamFile_GetChunk: null / bad-magic / valid handles, empty or
    /// non-empty queues, a ring of 2-6 chunks plus a wrap marker with this
    /// handle's tag somewhere other than the chunk taken; the mutex's kernel
    /// calls are fakes (some unwind).
    #[test]
    fn stream_file_get_chunk_matches() {
        use super::chunk::*;
        covered(
            ee::s14::f_003e12e0__generated,
            stream_file_get_chunk,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3e_12e0, 4);
                c.pc = 0x003e_12e0;
                let (h, man, ring) = (DATA, DATA + 0x100, DATA + 0x1000);
                c.g[A0][0] = if seed % 13 == 0 { 0 } else { sx(h) };
                c.bus.write32(h, man);
                c.bus.write32(
                    man,
                    if seed % 11 == 0 {
                        r.next_u32()
                    } else {
                        0x4d52_5453
                    },
                );
                // The mutex at man+4: owner, depth, semaphore.
                c.bus.write32(man + 8, r.next_u32() % 4);
                c.bus.write32(man + 0xc, r.next_u32() % 3);
                c.bus.write32(man + 0x10, r.next_u32() % 64);
                c.bus.write32(man + MAN_RING, ring);
                let tag = 1 + r.next_u32() % 255;
                c.bus.write32(h + H_TAG, tag);
                let k = 2 + r.next_u32() % 5;
                let take = r.next_u32() % k;
                let mut hit = (take + 1 + r.next_u32() % (k - 1)) % k;
                if hit == take {
                    hit = (take + 1) % k;
                }
                let mut at = ring;
                let mut take_at = ring;
                let mut take_size = 0;
                for i in 0..k {
                    let size = 0x10 * (1 + r.next_u32() % 8);
                    let t = if i == hit || (i != take && r.next_u32() % 3 == 0) {
                        tag
                    } else {
                        (tag + 1 + r.next_u32() % 254) % 256
                    };
                    let w0 = r.next_u32() & 0x7fff_ffff;
                    c.bus.write32(at, w0);
                    c.bus.write32(at + CH_TAG_SIZE, t << 24 | size);
                    if i == take {
                        take_at = at;
                        take_size = size;
                    }
                    at += size;
                }
                c.bus.write32(at, u32::MAX);
                c.bus.write32(
                    at + CH_TAG_SIZE,
                    r.next_u32() & 0x00ff_ffff | 0x0100_0000 * ((tag + 7) % 256),
                );
                c.bus.write32(h + H_NEXT, take_at);
                let queued = match seed % 4 {
                    0 => 0,
                    1 => take_size,
                    2 => take_size + 0x10 * (1 + r.next_u32() % 16),
                    _ => r.next_u32() % 0x100,
                };
                c.bus.write32(h + H_QUEUED, queued);
            },
        );
    }

    use crate::difftest::require_paths;

    pub(crate) use crate::game::fe::ovstatehud::tests::obj;

    /// tanf: small (|x| <= pi/4), medium and huge arguments (reduced by
    /// the real `__ieee754_rem_pio2f`, which reads its tables from the ELF
    /// image), and inf/NaN bit patterns; the real `__kernel_tanf` runs.
    #[test]
    fn tanf_matches() {
        check(ee::s15::f_0040d588__generated, tanf, 200, &|c, seed| {
            let mut r = Rng(0x0040_d588 ^ (seed as u64) << 12);
            crate::difftest::elf_image(c);
            scramble(c, &mut r);
            c.g[GP][0] = GAME_GP as u64;
            c.pc = 0x0040_d588;
            let sign = (r.next_u32() & 1) << 31;
            c.f[12] = sign
                | match seed % 6 {
                    0 => r.f32(0.78) & 0x7fff_ffff,
                    1 => 0x3f49_0fda + r.next_u32() % 3,
                    2 => (1.0f32 + (r.next_u32() % 1000) as f32 * 0.1).to_bits(),
                    3 => (1.0e4f32 + (r.next_u32() % 100000) as f32 * 1.0e3).to_bits(),
                    4 => 0x7f80_0000 | r.next_u32() % 4 * (r.next_u32() & 0x7f_ffff),
                    _ => r.edge_f32() & 0x7fff_ffff,
                };
        });
    }

    /// ComputerActorRider_FindSpeedMarker: the track query is a fake that
    /// may unwind and returns a forced count (1..12); the marker
    /// records it "wrote" (the frame buffer at sp) are set up in the stack
    /// area beforehand, with a speed marker at a random index or none.
    #[test]
    fn computer_actor_rider_find_speed_marker_matches() {
        use crate::difftest::fakes::LOG_RESULTS;
        use crate::difftest::SP as STACK;
        covered(
            ee::s00::f_0010bb18__generated,
            computer_actor_rider_find_speed_marker,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0010_bb18, 1);
                c.pc = 0x0010_bb18;
                let (actor, rider, query, vt) = (DATA, DATA + 0x100, DATA + 0x1000, DATA + 0x1100);
                c.bus.write32(actor + oc230_cpu_rider::RIDER, rider);
                c.bus.write32(rider + oc230_cpu_rider::TRACK_QUERY, query);
                let (pos, dist) = (r.f32(1000.0), r.f32(1000.0));
                c.bus.write32(rider + oc230_cpu_rider::TRACK_POS, pos);
                c.bus.write32(rider + oc230_cpu_rider::TRACK_DIST, dist);
                c.bus.write32(query + oc230_cpu_rider::QUERY_VTABLE, vt);
                c.bus.write16(vt + 8, (r.next_u32() % 8 * 4) as u16);
                c.bus.write32(vt + 0xc, FAKE);
                c.bus.write32(GAME_GP - 0x7e04, 27.777_78f32.to_bits());
                // (A non-positive count cannot be forced: the fake returns the
                // forced word zero-extended, and 0 means "not forced".)
                let n = if seed % 6 == 0 {
                    1
                } else {
                    1 + r.next_u32() % 12
                };
                c.bus.write32(LOG_RESULTS, n);
                let buf = STACK - 0x100;
                let marker = if seed % 4 == 0 { 99 } else { r.next_u32() % 12 };
                for i in 0..12u32 {
                    let rec = buf + 0x10 * i;
                    let ty = if i == marker {
                        0x11
                    } else {
                        r.next_u32() % 0x20 & !0x11 | 1
                    };
                    c.bus.write32(rec, ty);
                    c.bus.write32(rec + 4, r.next_u32() % 200);
                    let lim = if r.next_u32() % 2 == 0 {
                        dist
                    } else {
                        r.f32(1000.0)
                    };
                    c.bus.write32(rec + 8, lim);
                }
                c.g[A0][0] = sx(actor);
                c.g[A1][0] = sx(DATA + 0x2000);
                c.g[A2][0] = sx(DATA + 0x2010);
            },
        );
    }

    /// Rider_TurnAroundIfBackward: braking (no turn), moving forward (no
    /// turn) and moving backward (turn: rebuild the world matrix and toggle
    /// the stance through the real callees).
    #[test]
    fn rider_turn_around_if_backward_matches() {
        use super::turn_around::*;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, seed, 0x4cc0, 0);
            elf_image(c);
            c.pc = 0x0011_4cc0;
            let rider = obj(&mut r);
            c.g[A0][0] = rider as u64;
            // Whole rider area the callees touch: random floats.
            for off in (0..0x800).step_by(4) {
                c.bus.write32(rider + off, r.f32(1.5));
            }
            let brake = match seed % 4 {
                0 => r.f32(1.0),
                1 => 0x8000_0000,
                _ => 0,
            };
            c.bus.write32(rider + BRAKE, brake);
            let vel_scale = if seed % 3 == 0 { 1.0 } else { -1.0 };
            for i in 0..4 {
                let v = r.f32(1.0);
                let fwd = r.f32(1.0);
                c.bus.write32(rider + GROUND_FORWARD + 4 * i, fwd);
                // Velocity roughly along (or against) the ground forward.
                let vf = f32::from_bits(fwd) * 3000.0 * vel_scale + f32::from_bits(v);
                c.bus.write32(rider + VEL + 4 * i, vf.to_bits());
                c.bus.write32(rider + 0x110 + 4 * i, r.f32(1e5));
            }
            let owner = obj(&mut r);
            c.bus.write32(rider + 0x77c, owner);
            c.bus.write32(rider + 0x784, owner);
        };
        check(
            ee::s00::f_00114cc0__generated,
            rider_turn_around_if_backward,
            300,
            &setup,
        );
        // Braking (10+4), not backward (10+15+4), turned (and more).
        require_paths(ee::s00::f_00114cc0__generated, 300, &[14, 29], &setup);
        let mut turned = 0;
        for seed in 0..300 {
            let mut c = fresh();
            setup(&mut c, seed);
            ee::s00::f_00114cc0__generated(&mut c);
            turned += (c.g[V0][0] == 1) as u32;
        }
        assert!(turned > 20, "turned {turned}");
    }

    // ---------------------------------------------- PS2VisualEffectsMan_Update

    // --------------------------------------- ComputerActorRider_UpdateSpinPlan

    /// `ComputerActorRider_UpdateSpinPlan`: the real flip/spin progress
    /// queries (their attribute factor through a fake BE interface, which
    /// may unwind), must-land on/off, planning on/off, planned flip/spin
    /// zero or not, heights and `.lit4` margins chosen to reach each drop.
    #[test]
    fn computer_actor_rider_update_spin_plan_matches() {
        use crate::difftest::fakes::{machine, FAKE};
        use crate::difftest::{check, DATA, GAME_GP};
        const AI: u32 = DATA + 0x9_0000;
        const RIDER: u32 = DATA + 0x9_1000;
        const STATE: u32 = DATA + 0x9_3000;
        const MODEL: u32 = DATA + 0x9_4000;
        const BE_LIBRARY: u32 = DATA + 0x8_6000;
        const BE_IFACE: u32 = DATA + 0x8_7000;
        const BE_VTABLE: u32 = DATA + 0x8_7100;
        check(
            ee::s00::f_0010b0e8__generated,
            computer_actor_rider_update_spin_plan,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0010_b0e8, 2);
                c.pc = 0x0010_b0e8;
                let pick =
                    |r: &mut crate::difftest::Rng, v: &[u32]| v[(r.next_u32() as usize) % v.len()];
                let f = |x: f32| x.to_bits();
                c.bus.write32(GAME_GP - 0x1f04, BE_LIBRARY);
                c.bus.write32(GAME_GP - 0x1efc, 0);
                c.bus.write32(0x0053_08a8, BE_IFACE);
                c.bus.write32(BE_IFACE + 4, BE_VTABLE);
                c.bus.write16(BE_VTABLE + 8, 0);
                c.bus.write32(BE_VTABLE + 0xc, FAKE + 0x80);
                // The progress queries' own `.lit4` constants.
                for off in [0x7330u32, 0x732c, 0x7328, 0x7324, 0x7320, 0x731c] {
                    c.bus.write32(GAME_GP - off, f(0.5));
                }
                // The plan's margins.
                for off in [0x7e14u32, 0x7e18, 0x7e1c, 0x7e20] {
                    c.bus.write32(
                        GAME_GP - off,
                        pick(&mut r, &[f(0.0), f(0.5), f(2.0), f(-1.0)]),
                    );
                }
                c.bus.write32(AI + 0x18, RIDER);
                c.bus.write32(RIDER + 0x77c, STATE);
                let x = STATE + 0x230;
                for off in [0x10u32, 0x14, 0x18, 0x1c, 0x38, 0x3c] {
                    c.bus.write32(x + off, r.f32(4.0));
                }
                c.bus.write32(x + 0x58, MODEL);
                c.bus.write32(MODEL + 0x2ec, r.f32(2.0));
                c.bus.write32(MODEL + 0x86c, r.next_u32() % 4);
                c.bus.write32(MODEL + 0xb34, 1 + r.next_u32() % 3);
                c.bus.write32(AI + 0xe20, pick(&mut r, &[0, 0, 1]));
                c.bus.write32(AI + 0xe10, pick(&mut r, &[0, 1, 1, 1]));
                c.bus
                    .write32(AI + 0xe38, pick(&mut r, &[0, f(1.0), f(1.0)]));
                c.bus
                    .write32(AI + 0xe3c, pick(&mut r, &[0, f(1.0), f(1.0)]));
                c.f[12] = pick(&mut r, &[f(0.5), f(2.0), f(-3.0), f(10.0)]);
                c.g[A0][0] = sx(AI);
            },
        );
    }

    // ------------------------------------------------------------ HUD_DrawTime

    // ------------------------------------------- ComputerActorRider_ThinkPrewind

    pub(crate) use crate::game::visualfx::boardwakefx::tests::oc238_uf;

    /// WScriptFn_GetObjectSlot32: defaults initialised or not; 0..3 passed
    /// arguments (none, or n <= 0) with matching / int-for-float / other
    /// types; ids -1 (the player, present or not) and class/handle ids with
    /// a missing class, a zero handle or an object; objects with or without
    /// a controller, whose slot-32 method is a fake (may unwind).
    #[test]
    fn wscript_fn_get_object_slot32_matches() {
        covered(
            ee::s10::f_003019c8__generated,
            wscript_fn_get_object_slot32,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x30_19c8, 1);
                c.pc = 0x0030_19c8;
                let gp = |off: i32| GAME_GP.wrapping_add(off as u32);
                let ready = seed % 4 != 0;
                c.bus.write32(gp(0x25fc), ready as u32);
                // An object id: -1 (the player) or handle << 8 | class.
                let some_id = |r: &mut Rng| -> u32 {
                    if r.next_u32() % 3 == 0 {
                        0xffff_ffff
                    } else {
                        (r.next_u32() % 16) << 8 | r.next_u32() % 8
                    }
                };
                fill(c, &mut r, 0x004f_bc00, 3);
                let default_id = some_id(&mut r);
                c.bus.write32(0x004f_bc00, default_id);
                // Declared types: id int, time float, a third slot.
                c.bus.write32(gp(0xba8), r.next_u32() % 2);
                c.bus
                    .write32(gp(0xba8 + 4), if seed % 5 == 0 { 1 } else { 2 });
                c.bus.write32(gp(0xba8 + 8), r.next_u32() % 3);
                c.bus.write32(gp(-0x3368), (1.0f32 / 30.0).to_bits());
                // Objects.
                let mgr = DATA + 0x100;
                let m = DATA + 0x200;
                let tables = DATA + 0x300;
                let class = DATA + 0x400;
                let handles = DATA + 0x800;
                let world = DATA + 0xc00;
                let obj = DATA + 0x1000;
                let ctrl = DATA + 0x1100;
                let vt = DATA + 0x1200;
                c.bus.write32(gp(0x16c8), mgr);
                c.bus.write32(mgr, m);
                c.bus.write32(m + 8, tables);
                for k in 0..8 {
                    let present = r.next_u32() % 4 != 0;
                    c.bus
                        .write32(tables + 4 * k, if present { class } else { 0 });
                }
                c.bus.write32(class + 0x1c, handles);
                for k in 0..16 {
                    let word = if r.next_u32() % 4 == 0 {
                        r.next_u32() & 0xff
                    } else {
                        ((obj >> 2) << 8) | (r.next_u32() & 0xff)
                    };
                    c.bus.write32(handles + 4 * k, word);
                }
                c.bus.write32(gp(0xce8), world);
                c.bus
                    .write32(world + 0x290, if seed % 7 == 0 { 0 } else { obj });
                c.bus
                    .write32(obj + 0xc, if seed % 5 == 1 { 0 } else { ctrl });
                c.bus.write32(ctrl + 0xc, vt);
                c.bus
                    .write16(vt + 0x100, ((r.next_u32() & 0x3f) * 4) as u16);
                c.bus.write32(vt + 0x104, FAKE);
                // Arguments {idx, val, _, type}.
                let args = DATA + 0x2000;
                let n = match seed % 6 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    _ => 1 + r.next_u32() % 3,
                };
                for k in 0..3 {
                    let a = args + 0x10 * k;
                    let idx = if k == 0 {
                        r.next_u32() % 2
                    } else {
                        r.next_u32() % 3
                    };
                    c.bus.write32(a, idx);
                    let val = if idx == 0 {
                        some_id(&mut r)
                    } else if r.next_u32() % 2 == 0 {
                        r.next_u32() % 1000
                    } else {
                        oc238_uf(&mut r, -100.0, 100.0).to_bits()
                    };
                    c.bus.write32(a + 4, val);
                    c.bus.write32(a + 8, r.next_u32());
                    c.bus.write32(a + 0xc, r.next_u32() % 3);
                }
                c.g[A0][0] = (DATA + 0x3000) as u64;
                c.g[A1][0] = sx(n);
                c.g[A2][0] = args as u64;
            },
        );
    }

    // ------------------------------------------------------------------ expf

    /// `expf`: arguments in range, overflowing, underflowing, at the
    /// thresholds and not finite, under each `_LIB_VERSION` (IEEE, SVID,
    /// XOPEN, POSIX); the real libm helpers (`matherr` returns 0).
    #[test]
    fn expf_matches() {
        use super::libm_wrap::*;
        use crate::difftest::{check, elf_image, scramble, Rng, GAME_GP};
        let f = |x: f32| x.to_bits();
        check(ee::s15::f_0040d758__generated, expf, 300, &|c, seed| {
            let mut r = Rng(0x40d7_5800 ^ (seed as u64) << 8);
            scramble(c, &mut r);
            elf_image(c);
            c.g[GP][0] = GAME_GP as u64;
            c.pc = 0x0040_d758;
            let version = [0xffff_ffffu32, 0, 1, 2][(seed % 4) as usize];
            c.bus.write32(LIB_VERSION, version);
            let x = match (seed / 4) % 9 {
                0 => f(1.5),
                1 => f(-2.25),
                2 => f(88.8),
                3 => f(500.0),
                4 => f(-104.5),
                5 => f(-2000.0),
                6 => f(88.72284),
                7 => r.edge_f32(),
                _ => r.f32(120.0),
            };
            c.f[12] = x;
        });
    }

    /// ComputerActorRider_FindBoardPressMarker: no markers (the vtable
    /// method is the real leaf at 0x1406c0 returning 0), and a fake returning
    /// 1..12 hits with or without a board-press marker (positive or not)
    /// among them.
    #[test]
    fn computer_actor_rider_find_board_press_marker_matches() {
        covered(
            ee::s00::f_0010bbf8__generated,
            computer_actor_rider_find_board_press_marker,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x10_bbf8, 1);
                c.pc = 0x0010_bbf8;
                let this = DATA;
                let rider = DATA + 0x1000;
                let query = DATA + 0x2000;
                let press = DATA + 0x3000;
                c.bus.write32(this + CAR_RIDER, rider);
                c.bus.write32(rider + RIDER_QUERY, query);
                c.bus.write32(rider + RIDER_TRACK_POS, r.edge_f32());
                c.bus.write32(rider + RIDER_TRACK_DIST, r.f32(5000.0));
                let vt = vtable(c, &mut r, &[QUERY_VT_MARKERS]);
                c.bus.write32(query + QUERY_VTABLE, vt);
                if seed % 8 == 0 {
                    c.bus.write32(vt + QUERY_VT_MARKERS + 4, 0x0014_06c0);
                }
                let n = r.next_u32() % 12 + 1;
                c.bus.write32(LOG_RESULTS, n);
                // The hit buffer the (fake) query leaves on the stack.
                let buf = crate::difftest::SP - 0xe0;
                for i in 0..12 {
                    let ty = if r.next_u32() % 5 == 0 {
                        0x13
                    } else {
                        r.next_u32() % 0x20
                    };
                    let ty = if seed % 3 == 0 && ty == 0x13 {
                        0x12
                    } else {
                        ty
                    };
                    c.bus.write32(buf + HIT_SIZE * i, ty);
                    c.bus
                        .write32(buf + HIT_SIZE * i + 4, (r.next_u32() % 4) << 30);
                }
                c.g[A0][0] = this as u64;
                c.g[A1][0] = press as u64;
            },
        );
    }

    // ---------------------------------------------------------------------- logf

    // -------------------------------------- ComputerActorRider_CruiseChaseRider

    /// `ComputerActorRider_CruiseChaseRider` on the cruise fixture of
    /// `ComputerActorRider_CruiseFollowPath` (same steering, crouch, boost,
    /// jump-marker and target-rider callees, all real): the chased rider is
    /// AI slot 1..3, whose path interface returns a random velocity (fake)
    /// and is ready or not (fake / the real zero leaf); headings behind and
    /// ahead, record distances zero / positive / negative / edge, the same
    /// or another AI path than the model (real path re-selection).
    #[test]
    fn computer_actor_rider_cruise_chase_rider_matches() {
        use crate::difftest::fakes::LOG_RESULTS;
        use crate::difftest::put_vec;
        use crate::game::ai::computer::tests::{
            cruise_setup, MODEL, PMF, RIDER_2, RIDER_ENTRY, WORLD,
        };
        check(
            ee::s00::f_00100f88__generated,
            computer_actor_rider_cruise_chase_rider,
            240,
            &|c, seed| {
                cruise_setup(c, seed);
                let mut r = Rng(0x0010_0f88 ^ (seed as u64) << 20);
                c.pc = 0x0010_0f88;
                // The chased rider: AI slot 1..3 (`ai + 0x28 + 4*slot`).
                let slot = 1 + seed % 3;
                let ai = WORLD + 0x200;
                c.bus.write32(RIDER_2 + 0xe70, slot);
                for i in 1..4u32 {
                    c.bus
                        .write32(ai + 0x28 + 4 * i, RIDER_ENTRY + 0x100 * (i - 1));
                }
                let entry = RIDER_ENTRY + 0x100 * (slot - 1);
                c.bus.write32(entry + 0x6c0, PMF);
                c.bus.write32(
                    entry + 0xab8,
                    if seed % 5 == 0 { 0 } else { r.next_u32() | 1 },
                );
                // Its path interface: velocity (first fake call; the forced
                // result points at a random vector) and "ready".
                let vel = DATA + 0x9_0000;
                c.bus.write16(PMF + 0x10, 0);
                c.bus.write32(PMF + 0x14, FAKE + 0x30);
                c.bus.write16(PMF + 0x48, 0);
                c.bus.write32(
                    PMF + 0x4c,
                    if seed % 4 == 0 {
                        0x0014_06c0
                    } else {
                        FAKE + 0x40
                    },
                );
                c.bus.write32(LOG_RESULTS, vel);
                put_vec(c, vel, [r.f32(150.0), r.f32(150.0), r.f32(150.0), 0]);
                // Headings and the slot record (distance, heading).
                c.bus.write32(MODEL + 0x4cc, r.f32(3.2));
                let rec = MODEL + 0x24 * slot;
                c.bus.write32(
                    rec + 0x8,
                    match seed % 5 {
                        0 => 0,
                        1 => r.f32(400.0) & 0x7fff_ffff,
                        2 => r.f32(400.0) | 0x8000_0000,
                        3 => r.f32(40.0),
                        _ => r.edge_f32(),
                    },
                );
                c.bus.write32(rec + 0xc, r.f32(6.4));
            },
        );
    }

    /// `memcmp`: lengths 0..80, aligned or misaligned pointers, equal
    /// buffers or one differing byte anywhere (inside or past `n`).
    #[test]
    fn memcmp_matches() {
        const A: u32 = DATA + 0x100;
        const B: u32 = DATA + 0x400;
        check(ee::s15::f_00415fc8__generated, memcmp, 300, &|c, seed| {
            let mut r = machine(c, seed, 0x415fc8, 0);
            let (oa, ob) = match seed % 4 {
                0 | 1 => (0, 0),
                2 => (r.next_u32() % 16, 0),
                _ => (0x10 * (r.next_u32() % 2), r.next_u32() % 16),
            };
            let n = match seed % 5 {
                0 => r.next_u32() % 16,
                _ => r.next_u32() % 80,
            };
            for i in 0..0x60 {
                let v = r.next_u32();
                c.bus.write32(A + 4 * i, v);
                c.bus.write32(B + 4 * i, v);
            }
            // Shift B so that A+oa and B+ob hold the same bytes.
            for i in 0..0x100u32 {
                let v = c.bus.read8(A + oa + i);
                c.bus.write8(B + ob + i, v);
            }
            if seed % 3 != 0 {
                let at = r.next_u32() % (n + 4);
                let v = c.bus.read8(B + ob + at);
                c.bus
                    .write8(B + ob + at, v ^ (1 + r.next_u32() % 255) as u8);
            }
            c.g[A0][0] = sx(A + oa);
            c.g[A1][0] = sx(B + ob);
            c.g[A2][0] = n as u64;
        });
    }

    /// Stream file fixture: handle at DATA -> header at DATA+0x1000 (starting
    /// with the magic 'MRTS'), buffer DATA+0x2000..DATA+0x3000, chunk inside or outside it.
    /// The mutex syscalls go to the fakes (some unwind). The real
    /// `StreamFile_IssueRead` takes its short path: no pending request, the
    /// ring full enough that it only marks the reader stalled again.
    #[test]
    fn stream_file_release_chunk_matches() {
        use crate::difftest::fakes::{covered, machine};
        covered(
            ee::s14::f_003e13e8__generated,
            stream_file_release_chunk,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3e13e8, 10);
                c.pc = 0x003e_13e8;
                let handle = DATA;
                let header = DATA + 0x1000;
                let start = DATA + 0x2000;
                let end = DATA + 0x3000;
                let case = seed % 9;
                c.g[A0][0] = if case == 0 { 0 } else { handle as u64 };
                c.bus.write32(handle, header);
                let magic = 0x4d52_5453;
                c.bus.write32(
                    header,
                    if case == 1 {
                        magic ^ (1 + r.next_u32() % 0xff)
                    } else {
                        magic
                    },
                );
                c.bus.write32(header + sfile::BUFFER_START, start);
                c.bus.write32(header + sfile::BUFFER_END, end);
                let chunk = match case {
                    2 => start - 4 * (1 + r.next_u32() % 4),
                    3 => end - 8 + 4 * (1 + r.next_u32() % 4),
                    4 => end - 8,
                    _ => start + 0x100,
                };
                c.g[A1][0] = chunk as u64;
                let status = if case == 5 {
                    0xffff_fffe
                } else {
                    r.next_u32() & 0xff
                };
                c.bus.write32(chunk + sfile::CHUNK_STATUS, status);
                c.bus
                    .write32(chunk + sfile::CHUNK_BYTES, r.next_u32() & 0xfff);
                // Read state: mostly stalled (2), sometimes reading (1) or idle.
                let state = match r.next_u32() % 4 {
                    0 => r.next_u32() % 2,
                    _ => 2,
                };
                c.bus.write32(header + sfile::READ_STATE, state);
                c.bus
                    .write32(header + sfile::READ_SIZE, r.next_u32() & 0xffff);
                c.bus
                    .write32(header + sfile::READ_SIZE_LOW, r.next_u32() & 0xffff);
                c.bus
                    .write32(header + sfile::LOW_WATER_HIT, r.next_u32() & 1);
                // StreamFile_ConsumeBytes: buffered count and low-water mark (kept
                // above the count in state 1, so it never reprioritises a request).
                c.bus.write32(header + 0x4c, r.next_u32() & 0xfffff);
                let low = if state == 1 {
                    0x7fff_ffff
                } else {
                    r.next_u32() & 0xfffff
                };
                c.bus.write32(header + 0x44, low);
                // Mutex: owner, depth, semaphore (owner never the fake thread id).
                c.bus
                    .write32(header + 0x8, 0x7700_0000 | r.next_u32() & 0xffff);
                c.bus.write32(header + 0xc, r.next_u32() & 3);
                c.bus.write32(header + 0x10, r.next_u32() & 0xff);
                // StreamFile_IssueRead short path.
                c.bus.write32(header + 0x50, DATA + 0x2200);
                c.bus.write32(header + 0x54, DATA + 0x2200);
                c.bus.write32(header + 0x58, DATA + 0x2100);
                c.bus.write32(header + 0x5c, DATA + 0x4000);
                c.bus.write32(DATA + 0x4000 + 0xc, 0);
                c.bus.write32(header + 0x17c, 0x1000);
            },
        );
    }

    /// The rider on a path node (identity or random rotation), the probe
    /// offset, blend and short-radius flag; a target near the probe (a hit),
    /// at mid range or far; a direction parallel to the probe (identity
    /// rotation, dir = +x) or random; the overlap list with one plain rail
    /// whose mask passes or not, or empty. The overlap query is real (the
    /// same bounded data as `rider_find_rail_matches`).
    #[test]
    fn rider_probe_rail_matches() {
        use crate::difftest::{check, elf_image, put_vec};
        check(
            ee::s00::f_001086b8__generated,
            rider_probe_rail,
            300,
            &|c, seed| {
                elf_image(c);
                let mut r = fakes::machine(c, seed, 0x1086_b8, 0);
                let me = DATA + 0x1000;
                let path = DATA + 0x3000;
                let nodes = DATA + 0x3100;
                let list = DATA + 0x4000;
                let rail = DATA + 0x5000;
                let rail_flags = DATA + 0x5200;
                let target = DATA + 0x7000;
                let dir = DATA + 0x7100;
                c.bus.write32(me + PROBE_RAIL_PATH, path);
                c.bus.write32(path + 0x2c, nodes);
                let node = r.next_u32() % 4;
                c.bus.write32(me + PROBE_RAIL_NODE, node);
                let identity = seed % 5 == 0;
                let mut node_pos = [0f32; 3];
                for i in 0..4 {
                    let p = [r.f32(100.0), r.f32(100.0), r.f32(100.0)];
                    if i == node {
                        node_pos = p.map(f32::from_bits);
                    }
                    put_vec(c, nodes + 0x20 * i, [p[0], p[1], p[2], 0]);
                    let q = if identity {
                        [0, 0, 0, 1.0f32.to_bits()]
                    } else {
                        [r.f32(0.7), r.f32(0.7), r.f32(0.7), r.f32(1.0)]
                    };
                    put_vec(c, nodes + 0x20 * i + 0x10, q);
                }
                let off = [r.f32(5.0), r.f32(5.0), r.f32(5.0)];
                put_vec(c, me + PROBE_RAIL_OFFSET, [off[0], off[1], off[2], 0]);
                c.bus.write32(
                    me + PROBE_RAIL_BLEND,
                    (f32::from_bits(r.f32(0.5)) + 0.5).to_bits(),
                );
                c.bus.write32(me + PROBE_RAIL_SHORT, r.next_u32() & 1);
                // The target: near the probe point, mid range, or far.
                let spread = [8.0f32, 60.0, 400.0][(seed / 5 % 3) as usize];
                let t: Vec<u32> = (0..3)
                    .map(|i| {
                        let d = f32::from_bits(r.f32(spread));
                        (node_pos[i] + f32::from_bits(off[i]) + d).to_bits()
                    })
                    .collect();
                put_vec(c, target, [t[0], t[1], t[2], 0]);
                let d = if identity && seed % 2 == 0 {
                    [1.0f32.to_bits(), 0, 0, 0]
                } else {
                    [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0]
                };
                put_vec(c, dir, d);
                // The overlap list: one plain rail (type 1) or none.
                c.bus.write32(me + PROBE_RAIL_OVERLAP, list);
                c.bus.write32(list + 0x210, (seed % 7 != 0) as u32);
                c.bus.write32(list + 0x214, rail);
                c.bus.write32(rail + 8, 1);
                c.bus.write32(rail + 0x68, rail_flags);
                c.bus.write32(rail_flags + 0x1c, (seed % 11 != 5) as u32);
                c.bus.write32(rail_flags + 0x28, r.next_u32());
                for off in [0x6c, 0x70, 0x74] {
                    c.bus.write32(rail + off, (-1.0e4f32).to_bits());
                }
                for off in [0x78, 0x7c, 0x80] {
                    c.bus.write32(rail + off, 1.0e4f32.to_bits());
                }
                for i in 0..4 {
                    let w = if i == 3 { 1.0f32.to_bits() } else { 0 };
                    let base = if i == 3 { node_pos } else { [0.0; 3] };
                    let v: Vec<u32> = (0..3)
                        .map(|k| (base[k] + f32::from_bits(r.f32(50.0))).to_bits())
                        .collect();
                    put_vec(c, rail + 0x10 + 0x10 * i, [v[0], v[1], v[2], w]);
                }
                c.g[A0][0] = sx(me);
                c.g[A1][0] = sx(target);
                c.g[A2][0] = sx(dir);
                c.pc = 0x0010_86b8;
            },
        );
    }

    // (fakes imported above)

    // ----------------------------------------- CruiseApproachJump fixture

    /// The test's ComputerActorRider, its rider and pad, the record of the
    /// fake callees' arguments and the fakes' answers.
    pub(crate) const CAJ_SELF: u32 = crate::difftest::DATA;

    pub(crate) const CAJ_RIDER_AT: u32 = crate::difftest::DATA + 0x2000;

    pub(crate) const CAJ_PAD: u32 = crate::difftest::DATA + 0x3000;

    pub(crate) const CAJ_REC: u32 = crate::difftest::DATA + 0x4000;

    pub(crate) const CAJ_CTRL: u32 = crate::difftest::DATA + 0x5000;

    /// Gate of the `caj_fake_*` callees (other tests' machines fall back).
    pub(crate) const CAJ_GATE: u32 = CAJ_CTRL + 0x40;

    pub(crate) const CAJ_MAGIC: u32 = 0x1009_e0fa;

    /// Log a fake call's argument registers, `ra`, `sp` and cycles at
    /// `CAJ_REC + slot * 0x80` (the RAM comparison checks them).
    pub(crate) fn caj_record(c: &mut Cpu, slot: u32) {
        let at = CAJ_REC + slot * 0x80;
        for (i, r) in [
            A0,
            A1,
            A2,
            A3,
            T0,
            T1,
            T2,
            RA,
            ssx3_ee_rt::cpu::reg::SP,
            S0,
            S1,
        ]
        .into_iter()
        .enumerate()
        {
            c.bus.write64(at + 8 * i as u32, c.g[r][0]);
        }
        c.bus.write64(at + 0x60, c.cycles);
        c.bus.write32(at + 0x68, c.f[12]);
    }

    /// `FindJumpMarker`: found = ctrl+0; writes below (ctrl+4) and four
    /// marker words through a2, a3, t0, t1, t2.
    pub(crate) fn caj_fake_find_jump_marker(c: &mut Cpu) {
        if c.bus.read32(CAJ_GATE) != CAJ_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(caj_fake_find_jump_marker),
                ssx3_ee::s00::f_0010b980__generated,
            );
        }
        caj_record(c, 0);
        let found = c.bus.read32(CAJ_CTRL);
        let below = c.bus.read32(CAJ_CTRL + 4);
        let a2 = c.g[A2][0] as u32;
        c.bus.write32(a2, below);
        for (i, r) in [A3, T0, T1, T2].into_iter().enumerate() {
            let p = c.g[r][0] as u32;
            c.bus.write32(p, 0x100 + i as u32 * 3 + found);
        }
        c.g[V0][0] = found as u64;
        c.cycles += 11;
        abi::ret(c);
    }

    /// `CruiseFollowPath`: only logged.
    pub(crate) fn caj_fake_cruise_follow_path(c: &mut Cpu) {
        if c.bus.read32(CAJ_GATE) != CAJ_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(caj_fake_cruise_follow_path),
                ssx3_ee::s00::f_00100680__generated,
            );
        }
        caj_record(c, 1);
        c.cycles += 7;
        abi::ret(c);
    }

    /// `GetSteerTarget(&v, self)`: writes a vector from ctrl+0x10.
    pub(crate) fn caj_fake_get_steer_target(c: &mut Cpu) {
        if c.bus.read32(CAJ_GATE) != CAJ_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(caj_fake_get_steer_target),
                ssx3_ee::s00::f_00100610__generated,
            );
        }
        caj_record(c, 2);
        let v = c.g[A0][0] as u32;
        for i in 0..4 {
            let w = c.bus.read32(CAJ_CTRL + 0x10 + 4 * i);
            c.bus.write32(v + 4 * i, w);
        }
        c.cycles += 5;
        abi::ret(c);
    }

    /// `ComputeSteer`: returns the steer at ctrl+8 in f0.
    pub(crate) fn caj_fake_compute_steer(c: &mut Cpu) {
        if c.bus.read32(CAJ_GATE) != CAJ_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(caj_fake_compute_steer),
                ssx3_ee::s00::f_00100348__generated,
            );
        }
        caj_record(c, 3);
        c.f[0] = c.bus.read32(CAJ_CTRL + 8);
        c.cycles += 9;
        abi::ret(c);
    }

    /// Hooks the fakes in the callees' override slots (once per process; with
    /// [`CAJ_GATE`] clear they run what the slots held before).
    pub(crate) fn caj_install_fakes() {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 4] = [
            (
                std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_0010B980),
                caj_fake_find_jump_marker,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_00100680),
                caj_fake_cruise_follow_path,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_00100610),
                caj_fake_get_steer_target,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_00100348),
                caj_fake_compute_steer,
            ),
        ];
        for (slot, fake) in slots {
            crate::difftest::fakes::hook(slot, fake, crate::difftest::fakes::prev_cell(fake));
        }
    }

    /// ComputerActorRider_CruiseApproachJump: no marker (back to cruising),
    /// or a marker with the rider below/above it, high or low, a small or
    /// large steer (the real PlanAirTricks), and slower (the real
    /// CrouchAndBoost), within or faster than the speed band. The four
    /// callees with override slots are fakes.
    #[test]
    fn computer_actor_rider_cruise_approach_jump_matches() {
        use crate::difftest::fakes::machine;
        use crate::difftest::{check, elf_image};
        caj_install_fakes();
        check(
            ee::s00::f_001009e0__generated,
            computer_actor_rider_cruise_approach_jump,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0010_09e0, 0);
                elf_image(c);
                c.pc = 0x0010_09e0;
                c.g[A0][0] = sx(CAJ_SELF);
                c.g[A1][0] = sx(CAJ_PAD);
                c.bus.write32(CAJ_SELF + CAJ_RIDER, CAJ_RIDER_AT);
                let speed = 50.0 + (r.next_u32() % 250) as f32;
                c.bus.write32(CAJ_SELF + CAJ_SPEED, speed.to_bits());
                c.bus.write32(CAJ_SELF + 0xdfc, r.f32(1.0));
                c.bus.write32(CAJ_PAD, r.next_u32());
                c.bus.write32(CAJ_PAD + 4, r.next_u32());
                // Rider velocity: |v| around the cruise speed, +-300.
                let delta = f32::from_bits(r.f32(300.0));
                let target = (speed + delta).max(0.0);
                let (x, y) = (r.f32(1.0), r.f32(1.0));
                let (x, y) = (f32::from_bits(x), f32::from_bits(y));
                let n = (x * x + y * y + 1.0).sqrt();
                for (i, v) in [x / n, y / n, 1.0 / n, 0.0].into_iter().enumerate() {
                    c.bus.write32(
                        CAJ_RIDER_AT + CAJ_RIDER_VELOCITY + 4 * i as u32,
                        (v * target).to_bits(),
                    );
                }
                let height = if seed % 3 == 0 { 20000.0f32 } else { 5.0 };
                c.bus
                    .write32(CAJ_RIDER_AT + CAJ_RIDER_HEIGHT, height.to_bits());
                // The fakes' gate and answers.
                c.bus.write32(CAJ_GATE, CAJ_MAGIC);
                c.bus.write32(CAJ_CTRL, (seed % 5 != 0) as u32);
                c.bus.write32(CAJ_CTRL + 4, (seed % 2) as u32);
                let steer = match seed % 7 {
                    0 => r.edge_f32(),
                    1 => 2.5f32.to_bits(),
                    _ => r.f32(1.0),
                };
                c.bus.write32(CAJ_CTRL + 8, steer);
                for i in 0..4 {
                    let w = r.f32(100.0);
                    c.bus.write32(CAJ_CTRL + 0x10 + 4 * i, w);
                }
            },
        );
    }

    // ------------------------------------------- ComputerActorRider_ThinkNaturalAir

    pub(crate) fn natural_air_f32s(c: &mut Cpu, a: u32, v: [f32; 4]) {
        put_words(c, a, &v.map(f32::to_bits));
    }

    /// The AI in the air with the predictor in each state and heights around
    /// the 0.5 / 1 / 3 thresholds (spin, flip, steer); the real
    /// `Rand_NextGame` and `GetSteerTarget` run, `ComputeSteer`'s two virtual
    /// calls are fakes (one may unwind).
    #[test]
    fn computer_actor_rider_think_natural_air_matches() {
        covered(
            ee::s00::f_0010b590__generated,
            computer_actor_rider_think_natural_air,
            240,
            &|c, seed| {
                elf_image(c);
                let mut r = machine(c, seed, 0x0010_b590, 2);
                c.pc = 0x0010_b590;
                let ai = DATA + 0x8_0000;
                let rider = DATA + 0x9_0000;
                let air = DATA + 0xa_0000;
                let vt = DATA + 0xb_0000;
                let axis = DATA + 0xc_0000;
                let motion = DATA + 0xc_1000;
                let pad = DATA + 0xd_0000;
                c.g[A0][0] = sx(ai);
                c.g[A1][0] = sx(pad);
                fill(c, &mut r, pad, 4);
                // The game's random generator state (both parities).
                fill(c, &mut r, 0x004f_f030, 6);
                fill(c, &mut r, ai + 0xe00, 0x10);
                c.bus.write32(ai + AI_RIDER, rider);
                c.bus.write32(rider + RIDER_AIR, air);
                c.bus
                    .write32(air + AIR_STATE, [1u32, 3, 0, 2][(seed % 4) as usize]);
                let heights = [-1.0f32, 0.0, 0.2, 0.5, 0.7, 1.0, 2.0, 3.0, 5.0];
                let h = heights[((seed / 4) as usize) % heights.len()];
                let ground = f32::from_bits(r.f32(10.0));
                c.bus.write32(air + AIR_GROUND, ground.to_bits());
                c.bus.write32(air + AIR_HEIGHT, (ground + h).to_bits());
                // GetSteerTarget's inputs.
                for off in [0x110u32, 0x490, 0x4b0] {
                    natural_air_f32s(
                        c,
                        rider + off,
                        [
                            f32::from_bits(r.f32(2.0)),
                            f32::from_bits(r.f32(2.0)),
                            0.0,
                            0.0,
                        ],
                    );
                }
                // ComputeSteer: model axis, two virtual calls (fakes).
                c.bus.write32(rider + 0x6c0, vt);
                c.bus
                    .write16(vt + 0x10, (r.next_u32() as i16 as i32 & !3) as u16);
                c.bus.write32(vt + 0x14, FAKE);
                c.bus
                    .write16(vt + 0x28, (r.next_u32() as i16 as i32 & !3) as u16);
                c.bus.write32(vt + 0x2c, FAKE + 0x10);
                c.bus.write32(fakes::LOG_RESULTS, axis);
                c.bus.write32(fakes::LOG_RESULTS + 4, motion);
                natural_air_f32s(c, motion, [0.0; 4]);
                natural_air_f32s(
                    c,
                    rider + 0x1c0,
                    [
                        f32::from_bits(r.f32(2.0)),
                        f32::from_bits(r.f32(2.0)),
                        if seed % 3 == 0 {
                            1.0
                        } else {
                            -f32::from_bits(r.f32(1.0))
                        },
                        0.0,
                    ],
                );
                natural_air_f32s(
                    c,
                    axis,
                    [
                        f32::from_bits(r.f32(2.0)),
                        f32::from_bits(r.f32(2.0)),
                        f32::from_bits(r.f32(2.0)),
                        0.0,
                    ],
                );
            },
        );
    }

    /// A random RefPack stream: header (3- or 4-byte sizes, with or without
    /// the packed-size field), then every command form with random
    /// literal counts, lengths and offsets, and an end code with 0-3
    /// trailing literals.
    pub(crate) fn refpack_stream(r: &mut Rng, seed: u32) -> Vec<u8> {
        let mut s = Vec::new();
        let four = seed % 2 == 1;
        let skip = seed % 4 >= 2;
        let flags: u16 = 0x10fb | (if four { 0x8000 } else { 0 }) | (if skip { 0x100 } else { 0 });
        s.extend_from_slice(&flags.to_be_bytes());
        let width = if four { 4 } else { 3 };
        for _ in 0..if skip { 2 } else { 1 } {
            let v = r.next_u32();
            s.extend_from_slice(&v.to_be_bytes()[4 - width..]);
        }
        let lit = |r: &mut Rng, s: &mut Vec<u8>, n: u32| {
            for _ in 0..n {
                s.push(r.next_u32() as u8);
            }
        };
        let n = r.next_u32() % 9;
        for _ in 0..n {
            let rl = r.next_u32() % 4;
            match r.next_u32() % 4 {
                0 => {
                    let len = 3 + r.next_u32() % 8;
                    let off = r.next_u32() % 1024;
                    s.push((((off >> 8) << 5) | ((len - 3) << 2) | rl) as u8);
                    s.push(off as u8);
                }
                1 => {
                    let len = 4 + r.next_u32() % 64;
                    let off = r.next_u32() % 0x4000;
                    s.push((0x80 | (len - 4)) as u8);
                    s.push(((rl << 6) | (off >> 8)) as u8);
                    s.push(off as u8);
                }
                2 => {
                    let len = 5 + r.next_u32() % 300;
                    let off = r.next_u32() % 0x2_0000;
                    s.push((0xc0 | ((off >> 16) << 4) | (((len - 5) >> 8) << 2) | rl) as u8);
                    s.push((off >> 8) as u8);
                    s.push(off as u8);
                    s.push((len - 5) as u8);
                }
                _ => {
                    let k = r.next_u32() % 28;
                    s.push((0xe0 | k) as u8);
                    lit(r, &mut s, (k + 1) * 4);
                    continue;
                }
            }
            lit(r, &mut s, rl);
        }
        let rl = r.next_u32() % 4;
        s.push((0xfc | rl) as u8);
        lit(r, &mut s, rl);
        s
    }

    /// RefPack_Decode: random streams through every command form, the
    /// header variants, a null source, and with or without `consumed`.
    #[test]
    fn refpack_decode_matches() {
        check(
            ee::s13::f_003b49d0__generated,
            refpack_decode,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3b49d0, 0);
                let src = DATA + 0x1000;
                for (i, b) in refpack_stream(&mut r, seed).into_iter().enumerate() {
                    c.bus.write8(src + i as u32, b);
                }
                c.g[A0][0] = sx(DATA + 0x4_0000);
                c.g[A1][0] = if seed % 13 == 0 { 0 } else { sx(src) };
                c.g[A2][0] = if seed % 5 == 0 { 0 } else { sx(DATA + 0x800) };
                c.pc = 0x003b_49d0;
            },
        );
    }

    use std::sync::atomic::AtomicUsize;

    /// Tick rate: the impact accumulator's gain is per contact tick. From the
    /// same rider and hit, two ticks at 120 Hz add what one tick adds at 60
    /// (and at 60 the gain is the original `1 - max(n . impulse, 0)`).
    #[test]
    fn rider_handle_impact_accumulator_follows_the_rate() {
        use crate::difftest::{put_vec, DATA};
        use impact::*;
        let run = |hz: u32, ticks: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            crate::tick::set_for_test(&mut c, hz);
            let rider = DATA + 0x20_0000;
            let info = rider + 0x1000;
            let f = |x: f32| x.to_bits();
            put_vec(&mut c, info + INFO_NORMAL, [f(0.6), f(0.0), f(0.8), 0]);
            put_vec(&mut c, rider + IMPULSE, [f(0.0), f(0.6), f(0.8), 0]);
            c.bus.write32(rider + IMPACT_ACCUM, f(1.25));
            c.g[S1][0] = sx(rider);
            c.g[S3][0] = sx(info);
            for _ in 0..ticks {
                impact_accumulate(&mut c);
            }
            f32::from_bits(c.bus.read32(rider + IMPACT_ACCUM))
        };
        let at_60 = run(60, 1);
        assert!((at_60 - (1.25 + 1.0 - 0.64)).abs() < 1e-5, "{at_60}");
        let at_120 = run(120, 2);
        assert!(
            (at_120 - at_60).abs() < 1e-5,
            "120 Hz {at_120} vs 60 Hz {at_60}"
        );
        let at_240 = run(240, 4);
        assert!(
            (at_240 - at_60).abs() < 1e-5,
            "240 Hz {at_240} vs 60 Hz {at_60}"
        );
    }

    /// Tick rate: Rider_BounceOffWall's slow-hit gain to the bounce
    /// accumulator (+0x3f4) is per contact tick: 2 calls at 120 Hz and 4 at
    /// 240 add what one adds at 60 (`(2.5 - facing) * max(n.z, 0.2)`).
    #[test]
    fn rider_bounce_off_wall_accumulator_follows_the_rate() {
        use crate::difftest::{put_vec, DATA, GAME_GP};
        let run = |hz: u32, ticks: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            crate::tick::set_for_test(&mut c, hz);
            let f = |x: f32| x.to_bits();
            c.g[GP][0] = sx(GAME_GP);
            c.bus
                .write32(GAME_GP.wrapping_sub(bow_lit::SLOW_SPEED), f(833.337_6));
            c.bus
                .write32(GAME_GP.wrapping_sub(bow_lit::MIN_NORMAL_Z), f(0.2));
            let rider = DATA + 0x20_0000;
            let hit = rider + 0x1000;
            put_vec(
                &mut c,
                rider + bow_rider::VEL,
                [f(100.0), f(0.0), f(0.0), 0],
            );
            c.bus.write32(rider + bow_rider::IMPACT_ACCUM, f(1.5));
            c.bus.write32(hit + bow_hit::NORMAL_Z, f(0.75));
            c.g[S2][0] = sx(rider);
            c.g[S1][0] = sx(hit);
            bow_set_f(&mut c, 22, FpuF32::from_f32(0.5));
            for _ in 0..ticks {
                bow_accumulate_impact(&mut c);
            }
            f32::from_bits(c.bus.read32(rider + bow_rider::IMPACT_ACCUM))
        };
        let at_60 = run(60, 1);
        assert!((at_60 - (1.5 + 2.0 * 0.75)).abs() < 1e-5, "{at_60}");
        let at_120 = run(120, 2);
        assert!(
            (at_120 - at_60).abs() < 1e-5,
            "120 Hz {at_120} vs 60 Hz {at_60}"
        );
        let at_240 = run(240, 4);
        assert!(
            (at_240 - at_60).abs() < 1e-5,
            "240 Hz {at_240} vs 60 Hz {at_60}"
        );
    }

    /// `StreamFile_QueueRange`: an invalid file (null, or no "STRM"
    /// header), no free request, then a queued request on an empty or a
    /// non-empty queue, with the stream busy or idle (then
    /// `StartNextRequest` at either priority: the request's name matches
    /// the open file and `IssueRead` stalls at once). The mutex syscalls go
    /// to the fakes (some unwind).
    #[test]
    fn stream_file_queue_range_matches() {
        const FILE: u32 = DATA;
        const HDR: u32 = DATA + 0x1000;
        const REQ: u32 = DATA + 0x2000;
        const NEXT_FREE: u32 = DATA + 0x2400;
        const TAIL: u32 = DATA + 0x2800;
        const NAME: u32 = DATA + 0x3000;
        const RING: u32 = DATA + 0x4000;
        check(
            ee::s14::f_003e0c88__generated,
            stream_file_queue_range,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3e_0c88, 8);
                c.pc = 0x003e_0c88;
                let w = |c: &mut ssx3_ee_rt::Cpu, a: u32, v: u32| c.bus.write32(a, v);
                c.g[A0][0] = if seed % 11 == 0 { 0 } else { FILE as u64 };
                w(c, FILE, HDR);
                w(
                    c,
                    HDR,
                    if seed % 13 == 1 {
                        r.next_u32()
                    } else {
                        0x4d52_5453
                    },
                );
                // Mutex: owner (never the fake thread id), depth, semaphore.
                w(c, HDR + 0x8, 0x7700_0000 | r.next_u32() & 0xffff);
                w(c, HDR + 0xc, r.next_u32() & 3);
                w(c, HDR + 0x10, r.next_u32() & 0xff);
                // Free list: one request (or none), id counter.
                w(c, HDR + 0x68, if seed % 9 == 4 { 0 } else { REQ });
                w(c, REQ + 0xc, NEXT_FREE);
                w(c, REQ, r.next_u32());
                w(
                    c,
                    0x0051_9c18,
                    if seed % 7 == 2 {
                        0xffff_ff00
                    } else {
                        r.next_u32()
                    },
                );
                // Queue: empty or one request.
                let queued = seed % 3 == 0;
                w(c, HDR + 0x64, if queued { TAIL } else { 0 });
                w(c, HDR + 0x5c, if queued { TAIL } else { 0 });
                w(c, HDR + 0x60, if queued { TAIL } else { 0 });
                w(c, TAIL + 4, 2);
                w(c, TAIL + 0xc, 0);
                // Busy or idle; the two priorities.
                w(
                    c,
                    HDR + 0x38,
                    if seed % 2 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 2
                    },
                );
                w(c, HDR + 0x48, (seed / 2) % 2);
                w(c, HDR + 0x3c, r.next_u32() % 8);
                w(c, HDR + 0x40, r.next_u32() % 8);
                // The file name, also the open file's name.
                for (i, b) in b"track01.big\0".iter().enumerate() {
                    c.bus.write8(NAME + i as u32, *b);
                    c.bus.write8(HDR + 0x6c + i as u32, *b);
                }
                c.g[A1][0] = NAME as u64;
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32() & 0xffff);
                // StreamFile_IssueRead stall path.
                w(c, HDR + 0x170, r.next_u32());
                w(c, HDR + 0x16c, 0);
                w(c, HDR + 0x30, RING);
                w(c, HDR + 0x34, DATA + 0x5000);
                w(c, HDR + 0x50, RING);
                w(c, HDR + 0x54, RING);
                w(c, HDR + 0x58, r.next_u32());
                w(c, HDR + 0x17c, 0x1000);
            },
        );
    }

    /// The stream header magic `StreamFile_Validate` checks.
    pub(crate) const SFILE_MAGIC: u32 = 0x4d52_5453;

    #[test]
    fn stream_file_get_channel_bytes_matches() {
        check(
            ee::s14::f_003e14c8__generated,
            stream_file_get_channel_bytes,
            300,
            &|c, seed| {
                let mut r = Rng(0x3e14_c800 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x003e_14c8;
                let (file, header) = (DATA + 0x100, DATA + 0x200);
                fill(c, &mut r, DATA, 0x400 / 4);
                fill(c, &mut r, crate::difftest::SP - 0x40, 0x10);
                c.bus.write32(file, header);
                // file = 0, bad magic, or valid.
                c.bus.write32(
                    header,
                    if seed % 3 == 0 {
                        r.next_u32()
                    } else {
                        SFILE_MAGIC
                    },
                );
                c.g[A0][0] = if seed % 5 == 0 { 0 } else { file as u64 };
            },
        );
    }

    #[test]
    fn stream_file_is_idle_matches() {
        check(
            ee::s14::f_003e1530__generated,
            stream_file_is_idle,
            300,
            &|c, seed| {
                let mut r = Rng(0x3e15_3000 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x003e_1530;
                let (file, header) = (DATA + 0x100, DATA + 0x200);
                fill(c, &mut r, DATA, 0x400 / 4);
                fill(c, &mut r, crate::difftest::SP - 0x40, 0x10);
                c.bus.write32(file, header);
                c.bus.write32(
                    header,
                    if seed % 7 == 0 {
                        r.next_u32()
                    } else {
                        SFILE_MAGIC
                    },
                );
                if seed % 3 != 0 {
                    c.bus.write32(header + SFILE_HEADER_READ_STATE, 0);
                }
                if seed % 2 == 0 {
                    c.bus.write32(file + SFILE_HANDLE_CHANNEL_BYTES, 0);
                }
                c.g[A0][0] = if seed % 11 == 0 { 0 } else { file as u64 };
            },
        );
    }

    /// `isnan` on zeroes, normal doubles, floats bit patterns and the
    /// NaN/signalling-NaN encodings.
    #[test]
    fn isnan_matches() {
        use crate::difftest::{check, scramble, Rng};
        check(ee::s15::f_0040f840__generated, isnan, 200, &|c, seed| {
            let mut r = Rng(0x5eed_0bad ^ seed as u64);
            scramble(c, &mut r);
            let a0 = match seed % 6 {
                0 => 0,
                1 => 0x7ff0_0000_0000_0000, // +inf
                2 => 0xfff0_0000_0000_0001, // -inf, low word set
                3 => 0x7ff8_0000_0000_0000, // NaN
                4 => 0x7ff0_0000_7ff0_0000, // inf high, junk low
                _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            };
            c.g[A0][0] = a0;
            c.pc = 0x0040_f840;
        });
    }

    use crate::difftest::check_paths;

    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;

    pub(crate) use crate::game::fe::fepopupmisc::tests::alloc;

    driven!(c_comm_system_ctor_generated, ee::s06::f_002558c0__generated);

    driven!(
        c_comm_system_create_channel_generated,
        ee::s06::f_00255bf8__generated
    );

    driven!(huff_pack_gen, ee::s09::f_002c9a48__generated);

    thread_local! {
        /// Loop heads at which the spied generated run took its events.
        static EVENT_HEADS: std::cell::RefCell<Vec<u32>> =
            const { std::cell::RefCell::new(Vec::new()) };
        /// The event hook the spy hands each delivery on to.
        static EVENT_INNER: std::cell::Cell<Option<fn(&mut Cpu) -> bool>> =
            const { std::cell::Cell::new(None) };
    }

    /// Event-hook spy: notes the loop head (`pc`) of each delivery.
    fn event_head_spy(c: &mut Cpu) -> bool {
        EVENT_HEADS.with(|h| h.borrow_mut().push(c.pc));
        let inner = EVENT_INNER.with(|i| i.get()).expect("event spy armed");
        inner(c)
    }

    /// The loop heads at which the generated body takes events over
    /// `setup(seed)`, in order.
    pub(crate) fn event_heads(
        generated: GuestFn,
        seed: u32,
        setup: &dyn Fn(&mut Cpu, u32) -> Events,
    ) -> Vec<u32> {
        let mut c = crate::difftest::fresh();
        setup(&mut c, seed);
        EVENT_INNER.with(|i| i.set(Some(c.hooks.event)));
        EVENT_HEADS.with(|h| h.borrow_mut().clear());
        c.hooks.event = event_head_spy;
        crate::difftest::run_generated(&mut c, generated);
        EVENT_HEADS.with(|h| std::mem::take(&mut *h.borrow_mut()))
    }

    /// Require that the generated body takes its first event at each of
    /// `heads` for some seed (the events land inside each loop).
    pub(crate) fn require_heads(
        generated: GuestFn,
        seeds: u32,
        heads: &[u32],
        setup: &dyn Fn(&mut Cpu, u32) -> Events,
    ) {
        let seen: std::collections::BTreeSet<u32> = (0..seeds)
            .filter_map(|s| event_heads(generated, s, setup).first().copied())
            .collect();
        for h in heads {
            assert!(seen.contains(h), "no event at head {h:#x} (seen {seen:x?})");
        }
    }

    /// Enter at `entry` on a running guest thread at cycle 1000 with an
    /// event due at `1000 + at`: an unwinding VBlank (`mode` 0), a
    /// delivered event that does not unwind (1), or none (2).
    pub(crate) fn event_at(c: &mut Cpu, entry: u32, at: u64, mode: u32) -> Events {
        let saved = (c.g[A0], c.g[A1], c.g[A2], c.g[A3], c.g[T0], c.g[RA]);
        ssx3_ps2::kernel::start_main_thread(c, entry, 0, 0);
        (c.g[A0], c.g[A1], c.g[A2], c.g[A3], c.g[T0], c.g[RA]) = saved;
        c.pc = entry;
        c.cycles = 1000;
        match mode {
            0 => {
                c.next_event = 1000 + at;
                Events::Unwind
            }
            1 => {
                ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                    .sched
                    .next_vblank = 1 << 40;
                c.next_event = 1000 + at;
                Events::Deliver
            }
            _ => Events::Off,
        }
    }

    driven!(gen_huff_about, ee::s09::f_002c8348__generated);

    driven!(gen_huff_get_big_endian, ee::s09::f_002c8468__generated);

    driven!(gen_huff_is, ee::s09::f_002c84a0__generated);

    driven!(gen_huff_size, ee::s09::f_002c8550__generated);

    driven!(gen_huff_decode, ee::s09::f_002c85a0__generated);

    driven!(gen_huff_delta_encode, ee::s09::f_002c85c0__generated);

    driven!(gen_huff_writebits, ee::s09::f_002c8600__generated);

    driven!(gen_huff_treechase, ee::s09::f_002c86f8__generated);

    driven!(gen_huff_maketree, ee::s09::f_002c8770__generated);

    driven!(gen_huff_minrep, ee::s09::f_002c8970__generated);

    driven!(gen_huff_writenum, ee::s09::f_002c8a78__generated);

    driven!(gen_huff_writeexp, ee::s09::f_002c8c30__generated);

    driven!(gen_huff_writecode, ee::s09::f_002c8ca8__generated);

    driven!(gen_huff_init_num_tables, ee::s09::f_002c8cf8__generated);

    driven!(gen_huff_encode_block, ee::s09::f_002c9f60__generated);

    driven!(gen_huff_encode, ee::s09::f_002ca100__generated);

    driven!(gen_refpack_get_sizes, ee::s13::f_003b4d00__generated);

    /// `fseek_positioned` arms the libc.rs `fseek` tests miss: `SEEK_SET`
    /// on a `__SRD|__SOPT|__SOFF` stream with a FAKE cookie and a 0x60-byte
    /// buffer at file position 0xfa0 (`_p` 0x20 past the base), without and
    /// with an unget buffer (gen `0x4172b4` vs `0x417284`). Targets: outside
    /// (seek, then `__srefill` whose read returns `_r` at, above and below
    /// the 0xc4 skip), inside before and after `_p`, the last byte, the end,
    /// the base, one below it.
    #[test]
    fn fseek_positioned_matches() {
        use crate::difftest::fakes::{fake_jump_out, fake_syscall};
        use crate::game::lib::libc::tests::file_fixture;
        const TARGETS: [u64; 7] = [0x10c4, 0xfb0, 0xfd0, 0xfff, 0x1000, 0xfa0, 0xf9f];
        check(
            ee::s15::f_00417008__generated,
            crate::game::lib::libc::fseek,
            84,
            &|c, seed| {
                let _ = file_fixture(c, seed, 0x7284, 3);
                c.pc = 0x0041_7008;
                c.hooks.miss = fake_call;
                c.hooks.jump_out = fake_jump_out;
                c.hooks.syscall = fake_syscall;
                c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                c.bus.write32(FILE + 0x1c, 3);
                c.bus.write32(FILE + 0x20, FAKE); // read
                c.bus.write32(FILE + 0x28, FAKE); // seek
                c.bus.write16(FILE + 0xc, 0x1404);
                c.bus.write32(FILE + 0x4c, 0x100); // _blksize
                c.bus.write32(FILE + 0x50, 0x1000); // _offset
                if seed % 2 == 0 {
                    c.bus.write32(FILE, OUT + 0x20); // _p
                    c.bus.write32(FILE + 0x4, 0x40); // _r
                } else {
                    // Unget buffer: `_up`/`_ur` hold the saved `_p`/`_r`.
                    c.bus.write32(FILE, FILE + 0x42);
                    c.bus.write32(FILE + 0x4, 1);
                    c.bus.write32(FILE + 0x30, FILE + 0x40);
                    c.bus.write32(FILE + 0x34, 3);
                    c.bus.write32(FILE + 0x38, OUT + 0x20);
                    c.bus.write32(FILE + 0x3c, 0x40);
                }
                // Fake call 1 is `__srefill`'s read on the plain arm.
                c.bus
                    .write32(LOG_RESULTS + 4, [0xc4, 0xd4, 0xc3][seed as usize / 14 % 3]);
                c.g[A0][0] = FILE as u64;
                c.g[A1][0] = TARGETS[seed as usize / 2 % 7];
                c.g[A2][0] = 0;
            },
        );
    }

    /// The regular-file arm (gen `0x4171ac`) with `_file` 3, 0 and -1: only
    /// a negative fd skips `_fstat_r` (gated fake: a regular file).
    #[test]
    fn fseek_positioned_regular_file_matches() {
        use crate::game::lib::libc::tests::{file_fixture, libc_arm_fakes};
        check(
            ee::s15::f_00417008__generated,
            crate::game::lib::libc::fseek,
            30,
            &|c, seed| {
                let fd = [3, 0, 0xffff][seed as usize % 3];
                let _ = file_fixture(c, seed, 0x71ac, fd);
                c.pc = 0x0041_7008;
                libc_arm_fakes(c, 3, 0x8000, 0x1000 + (seed / 3 % 2) as u64 * 0x100);
                c.bus.write32(FILE + 0x1c, 3);
                c.bus.write32(FILE + 0x28, 0x0041_7a30);
                c.bus.write16(FILE + 0xc, 0);
                c.g[A0][0] = FILE as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 2;
            },
        );
    }

    // ------------------------------------------------- `FILE` fixtures

    /// The scratch `FILE`.
    pub(crate) const FILE: u32 = DATA + 0x1000;

    /// Output buffer for the printf family.
    pub(crate) const OUT: u32 = DATA + 0x2000;

    driven!(alloc_fd_generated_driven, ee::s15::f_00427498__generated);

    driven!(patch_generated_driven, ee::s12::f_00372198__generated);

    driven!(split_generated_driven, ee::s12::f_00372348__generated);

    driven!(pad_generated_driven, ee::s15::f_003ff4a8__generated);

    driven!(mc_generated_driven, ee::s15::f_00409940__generated);

    // ------------------------------------------------------------------
    // `ProtoPing_RpcReplyCallback` (0x3e74e8). (`ProtoAries_RpcReplyCallback`
    // lives in `dirtysock/buddyapi.rs`.)

    driven!(gen_cipher_encrypt, ee::s15::f_003fb6a0__generated);

    driven!(gen_cipher_decrypt, ee::s15::f_003fb730__generated);

    /// Seeds for the unwinder fixtures.
    pub(crate) const SEEDS_UNWIND: u32 = 64;

    driven!(add_fdes_gen_driven, ee::s15::f_00413f80__generated);

    driven!(cfa_gen_driven, ee::s15::f_00414338__generated);

    /// Fixture base: scrambled machine, non-zero low bytes on pointers.
    pub(crate) fn libm_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = machine(c, seed, salt, 0);
        c.g[A0][0] = (DATA + 0x400 + (r.next_u32() % 0xf0) * 16) as u64;
        c.g[A1][0] = (r.next_u32() % 7) as u64;
        c.g[A2][0] = (r.next_u32() % 9) as u64;
        r
    }

    #[test]
    fn matherr_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            libm_machine(c, seed, 0x40f8);
            // Exception record: type, name, two double args.
            c.bus.write32(DATA + 0x400, seed);
            c.bus.write32(DATA + 0x404, 0x4a0000 - 0x9088 + seed % 8);
            c.bus
                .write64(DATA + 0x408, 0x3ff8000000000000 + seed as u64);
            c.bus
                .write64(DATA + 0x410, 0x4000000000000000 + seed as u64);
            c.g[A0][0] = (DATA + 0x400) as u64;
        };
        check_paths(
            ee::s15::f_0040f878__generated,
            matherr,
            SEEDS_UNWIND,
            &[106],
            &setup,
        );
    }

    #[test]
    fn floor_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = libm_machine(c, seed, 0x41ed);
            // The |x| < 1 arm adds the libm constant at 0x49a7f8
            // (1e300 in the game image; test RAM starts zeroed, which
            // would deaden the negative arm).
            c.bus.write64(0x49_A7F8, 0x7E37_E43C_8800_759C);
            // Double classes steering every exponent band and sign: the
            // mask_large band (20-51), its S1 == 20 edge, zero/low words
            // for the mask and combine boundaries, and S0 != 0 smalls so
            // the mask result is observable.
            let bits = match seed % 23 {
                0 => 0x0000000000000000,  // +0
                1 => 0x3fb999999999999a,  // 0.1
                2 => 0x4059c00000000000,  // 100.5
                3 => 0xc059c00000000000,  // -100.5
                4 => 0x4330000000000000,  // 2^52
                5 => 0x7ff0000000000000,  // inf (S1 == 0x400)
                6 => 0x7ff8000000000000,  // NaN (S1 == 0x400)
                7 => 0xbff0000000000000,  // -1
                8 => 0x0000000000000001,  // denormal
                9 => 0x4130000000000000,  // 2^20 (S1 == 20 edge)
                10 => 0x41d0000000000000, // 2^30 (mask_large)
                11 => 0x4270000000000000, // 2^40 (mask_large deep)
                12 => 0x41d0000000000001, // 2^30 + ulp (mask_large, S2 != 0)
                13 => 0xc1d0000000000001, // -(2^30 + ulp) (mask_large, neg)
                14 => 0xbfe0000000000000, // -0.5 (|x| < 1, S2 == 0)
                15 => 0xbf50000000000000, // -2^-10 (neg frac, S2 == 0)
                16 => 0xbfb999999999999a, // -0.1 (neg |x| < 1, S2 != 0)
                17 => 0x3fe0000000000000, // +0.5 (S0 == 0 small)
                18 => 0x400921fb54442d18, // pi (S0 != 0 small)
                19 => 0xc00921fb54442d18, // -pi (S0 != 0 small, neg)
                20 => 0x8000000000000000, // -0.0 (S0&mask == 0, S2 == 0)
                21 => 0xc130000080000000, // -1048576.5 (negative fraction, S1 == 20)
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            c.g[A0][0] = bits;
        };
        check_paths(
            ee::s15::f_0041ed60__generated,
            floor,
            SEEDS_UNWIND,
            &[31, 34, 35, 140, 143, 252, 293, 310],
            &setup,
        );
    }

    #[test]
    fn scalbnf_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = libm_machine(c, seed, 0x40f9);
            // Float classes and shifts: zero, normal, subnormal, inf,
            // NaN, max normal, largest denormal (exp 0, A2 != 0: the
            // normalize path with its underflow compare); n = 0, small,
            // large positive/negative, plus the range boundaries with a
            // 1.0 input (biased 127): n = -127 lands V1 on 0
            // (near-normal multiply), n = -151 on -24; max normal +
            // n = 1 lands V1 on 255 (saturate). The 32-bit patterns for
            // -1/-100 read large positive as i64 (deliberate extension
            // cases); genuine -1/-100 ride along. Digits cross all
            // 8 x 13 pairs over 104 seeds.
            let fbits = match seed % 8 {
                0 => 0x00000000,
                1 => 0x3f800000,
                2 => 0x00800000, // subnormal-ish
                3 => 0x7f800000, // inf
                4 => 0x7fc00000, // NaN
                5 => 0x7f000000, // max normal (biased 254)
                6 => 0x007fffff, // largest denormal (exp 0, A2 != 0)
                _ => r.next_u32(),
            };
            c.f[12] = fbits;
            c.g[A0][0] = match (seed / 8) % 13 {
                0 => 0,
                1 => 1,
                // 32-bit -1 pattern: large positive as i64 (deliberate
                // extension case, not the -1 arm).
                2 => 0xffff_ffff,
                3 => 10,
                4 => 200,
                5 => 0xffff_ffff_ffff_ff81, // -127, V1 == 0 with 1.0
                6 => 0xffff_ffff_fffe_7960, // -100000 (underflow)
                // 32-bit -100 pattern: large positive as i64 (deliberate
                // extension case, not the -100 arm).
                7 => 0xffff_ff9c,
                8 => 0xffff_ffff_ffff_ff69,  // -151, V1 == -24 with 1.0
                9 => 128,                    // V1 == 255 with max normal
                10 => 0xffff_ffff_ffff_3cb0, // -50000, A0 == underflow const
                11 => 0xffff_ffff_ffff_ffff, // genuine -1
                _ => 0xffff_ffff_ffff_ff9c,  // genuine -100
            };
        };
        check_paths(
            ee::s15::f_0040f9f8__generated,
            scalbnf,
            104,
            &[19, 27, 35, 39, 47],
            &setup,
        );
        // `SSX3_DIFF_STRICT=args` does not compare the scratch registers;
        // pin AT explicitly (a missed underflow-compare writeback hides
        // there while the float result stays equal).
        for seed in 0..104 {
            let mut a = crate::difftest::fresh();
            setup(&mut a, seed);
            crate::difftest::run_generated(&mut a, ee::s15::f_0040f9f8__generated);
            let mut b = crate::difftest::fresh();
            setup(&mut b, seed);
            crate::difftest::run_generated(&mut b, scalbnf);
            assert_eq!(
                a.g[AT], b.g[AT],
                "seed {seed}: AT differs {:x?} vs {:x?}",
                a.g[AT], b.g[AT]
            );
        }
    }

    driven!(gen_huff_decode_stream, ee::s08::f_002c76c0__generated);

    driven!(gen_huff_analysis, ee::s09::f_002c8e48__generated);

    // ------------------------------------------------- cBXString_FormatV.

    // ------------------------------------------------- EAC_GetUnpackedSize.

    // ------------------------------------------------- EA_IsValidPointer.

    // ------------------------------------------------- EA_MemMove.

    driven!(gen_mem_move, ee::s14::f_003e6188__generated);

    // ------------------------------------------------- EA_AddShutdownHandler.

    driven!(gen_add_shutdown_handler, ee::s14::f_003e4a30__generated);

    // ------------------------------------------------- EA_Crc16.

    driven!(gen_crc16, ee::s14::f_003e62d0__generated);

    // ------------------------------------------------- EA_RunFatalHandlers.

    driven!(gen_run_fatal_handlers, ee::s14::f_003e49b8__generated);

    // ------------------------------------------------- EA_FatalError.

    /// Gate word (in the machine's RAM) for this module's abort fake.
    pub(crate) const EA_ABORT_TEST_CTRL: u32 = crate::difftest::DATA + 0x3e_0000;

    pub(crate) const EA_ABORT_TEST_MAGIC: u32 = 0x0c13_3300;

    pub(crate) static EA_ABORT_TEST_PREV_ABORT: AtomicUsize = AtomicUsize::new(0);

    /// The abort call at the end of `EA_FatalError`, faked to return when
    /// this module's gate word is set (the trap itself cannot run in a
    /// differential test); otherwise whatever was installed before.
    pub(crate) fn ea_abort_fake_abort(c: &mut Cpu) {
        use crate::difftest::fakes::fall_back;
        if c.bus.read32(EA_ABORT_TEST_CTRL) == EA_ABORT_TEST_MAGIC {
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fall_back(c, &EA_ABORT_TEST_PREV_ABORT, ee::s14::f_003e4a10__generated);
    }

    pub(crate) fn ea_abort_install_fake() {
        use crate::difftest::fakes::hook;
        hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003E4A10),
            ea_abort_fake_abort,
            &EA_ABORT_TEST_PREV_ABORT,
        );
    }

    /// `EA_FatalError`: null and formatted messages (`seed % 2`), the
    /// verbose second print on `seed / 8`, argument values on higher digits.
    /// The abort call is faked to return (gate word set); everything up to
    /// the trap is compared.
    #[test]
    fn ea_fatal_error_matches() {
        use crate::difftest::fakes::machine;
        use crate::difftest::{check, elf_image, DATA};
        use crate::game::misc::tests::put_cstr;
        ea_abort_install_fake();
        check(
            ee::s14::f_003e60e8__generated,
            ea_fatal_error,
            48,
            &|c, seed| {
                elf_image(c);
                machine(c, seed, 0x3e60_e8, 0);
                c.bus.write32(EA_ABORT_TEST_CTRL, EA_ABORT_TEST_MAGIC);
                const FMT: u32 = DATA + 0x2104;
                const SARG: u32 = DATA + 0x2304;
                put_cstr(c, SARG, b"w\xe9rld");
                put_cstr(c, FMT, b"e=%s! n=%d");
                let verbose = seed / 8 % 2 == 1;
                c.bus.write32(0x0045_100c, verbose as u32);
                c.bus.write32(0x0045_1010, SARG);
                // `%s` always reads the first slot: it stays a valid string;
                // the `%d` varies through the second slot.
                for (i, t) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                    c.g[t][0] = (seed as u64 + 1) * (0x100 + 0x110 * i as u64);
                }
                c.g[A1][0] = SARG as u64;
                for (i, f) in [12, 14, 16, 18].into_iter().enumerate() {
                    c.f[f] = 0x3f80_0000 + 0x0011_0000 * i as u32 + seed;
                }
                c.pc = 0x003e_60e8;
                c.g[A0][0] = if seed % 2 == 0 { 0 } else { FMT as u64 };
            },
        );
    }

    // ------------------------------------------------- EA_DebugMessage.

    /// `EA_DebugMessage`: null and formatted messages, the hook table
    /// pointing at a tiny leaf. Both arms return, so both are tested.
    #[test]
    fn ea_debug_message_matches() {
        use crate::difftest::fakes::machine;
        use crate::difftest::{check, elf_image, DATA};
        use crate::game::misc::tests::put_cstr;
        check(
            ee::s14::f_003e6070__generated,
            ea_debug_message,
            48,
            &|c, seed| {
                elf_image(c);
                machine(c, seed, 0x3e60_70, 0);
                // The abort-message hook: a tiny leaf that returns while the
                // busy flag is clear.
                c.bus.write32(0x0045_0dd8, 0x003e_62b0);
                c.bus.write32(0x0045_0da4, 0);
                const FMT: u32 = DATA + 0x2104;
                const SARG: u32 = DATA + 0x2304;
                put_cstr(c, SARG, b"w\xe9rld");
                put_cstr(
                    c,
                    FMT,
                    [b"%d".as_slice(), b"%s", b"%d-%d", b"x"][seed as usize % 4],
                );
                for (i, t) in [A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                    c.g[t][0] = (seed as u64 + 1) * (0x100 + 0x110 * i as u64);
                }
                c.g[A1][0] = if seed % 4 == 1 {
                    SARG as u64
                } else {
                    seed as u64
                };
                for (i, f) in [12, 14, 16, 18].into_iter().enumerate() {
                    c.f[f] = 0x3f80_0000 + 0x0011_0000 * i as u32 + seed;
                }
                c.pc = 0x003e_6070;
                c.g[A0][0] = if seed % 8 < 2 { 0 } else { FMT as u64 };
            },
        );
    }

    // ------------------------------------------------- EA_AssertNotBusy.

    use crate::difftest::fakes::machine_rt;

    /// `Serialize_ReadString`: short strings and boundary lengths land in
    /// the out area on both sides. Lengths 1000 and 1001 take the 1000-byte
    /// cap arm (the sweep's mutants read on past it or skip its forcing
    /// NUL); the out area moved to make room for them.
    #[test]
    fn serialize_read_string_matches() {
        check(
            ee::s09::f_002d27b0__generated,
            serialize_read_string,
            100,
            &|c, seed| {
                let mut r = machine_rt(c, seed, 0x002d_27b0, 0);
                const STREAM: u32 = DATA + 0x100;
                const BUF: u32 = DATA + 0x200;
                // Room for 1001-byte inputs plus the terminator (BUF would
                // run into OUT at 0x400); the sweep's cap arms need a
                // 1000-byte unterminated prefix.
                const OUT: u32 = DATA + 0x800;
                c.bus.write32(STREAM, BUF);
                for i in 0..0x100u32 {
                    c.bus.write32(BUF + 4 * i, 0x5555_0000 + i);
                }
                let len = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 31,
                    3 => 32,
                    4 => 999,
                    5 => 1000,
                    6 => 1001,
                    _ => (r.next_u32() % 40) as usize,
                };
                for i in 0..len {
                    c.bus.write8(BUF + i as u32, 0x61 + (i % 26) as u8);
                }
                c.bus.write8(BUF + len as u32, 0);
                c.g[A0][0] = STREAM as u64;
                c.g[A1][0] = OUT as u64;
                c.pc = 0x002d_27b0;
            },
        );
        require_paths(
            ee::s09::f_002d27b0__generated,
            100,
            &[
                // The seed remap (len key % 6 -> % 8) resampled the random
                // lengths, so the old random-length pins 371, 472, 530,
                // 755, 782, 860, 1025, 1142 and 1171 no longer occur; 588,
                // 702, 834 and 972 are the new samples, and 21399 is the
                // 1000/1001-byte cap arm.
                290, 311, 588, 702, 732, 834, 972, 993, 1023, 1052, 1086, 21393, 21399,
            ],
            &|c, seed| {
                let mut r = machine_rt(c, seed, 0x002d_27b0, 0);
                const STREAM: u32 = DATA + 0x100;
                const BUF: u32 = DATA + 0x200;
                // Room for 1001-byte inputs plus the terminator (BUF would
                // run into OUT at 0x400); the sweep's cap arms need a
                // 1000-byte unterminated prefix.
                const OUT: u32 = DATA + 0x800;
                c.bus.write32(STREAM, BUF);
                for i in 0..0x100u32 {
                    c.bus.write32(BUF + 4 * i, 0x5555_0000 + i);
                }
                let len = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 31,
                    3 => 32,
                    4 => 999,
                    5 => 1000,
                    6 => 1001,
                    _ => (r.next_u32() % 40) as usize,
                };
                for i in 0..len {
                    c.bus.write8(BUF + i as u32, 0x61 + (i % 26) as u8);
                }
                c.bus.write8(BUF + len as u32, 0);
                c.g[A0][0] = STREAM as u64;
                c.g[A1][0] = OUT as u64;
                c.pc = 0x002d_27b0;
            },
        );
    }

    /// A stream over a prefilled byte buffer.
    pub(crate) fn stream_bytes(c: &mut Cpu, r: &mut Rng, words: u32) -> (u32, u32) {
        const STREAM: u32 = DATA + 0x100;
        const BUF: u32 = DATA + 0x200;
        c.bus.write32(STREAM, BUF);
        for i in 0..words {
            c.bus.write32(
                BUF + 4 * i,
                0x1111_0000 + i * 0x0101_0101 + r.next_u32() % 7,
            );
        }
        (STREAM, BUF)
    }

    /// The three read loops share this fixture: a stream of 16 words plus
    /// an out area.
    pub(crate) fn read_fixture(c: &mut Cpu, seed: u32, addr: u32) -> (u32, u32) {
        let mut r = machine(c, seed, addr as u64, 0);
        let (stream, _buf) = stream_bytes(c, &mut r, 16);
        const OUT: u32 = DATA + 0x400;
        for i in 0..0x10u32 {
            c.bus.write32(OUT + 4 * i, 0x2222_0000 + i);
        }
        (stream, OUT)
    }

    /// `Serialize_ReadVec3`: every word lands in the out area on both
    /// sides, with the loop's event check covered by `check_events` below.
    #[test]
    fn serialize_read_vec3_matches() {
        check(
            ee::s09::f_002d25a0__generated,
            serialize_read_vec3,
            60,
            &|c, seed| {
                let (stream, out) = read_fixture(c, seed, 0x002d_25a0);
                // A 4-aligned destination every fourth seed: the `sdl` /
                // `sdr` pair is redundant on 8-aligned dests, so a mutant
                // `sdl` address is invisible there.
                let out = if seed % 4 == 3 { out + 4 } else { out };
                c.g[A0][0] = stream as u64;
                c.g[A1][0] = out as u64;
                c.pc = 0x002d_25a0;
            },
        );
        require_paths(ee::s09::f_002d25a0__generated, 60, &[99], &|c, seed| {
            let (stream, out) = read_fixture(c, seed, 0x002d_25a0);
            // A 4-aligned destination every fourth seed (see above).
            let out = if seed % 4 == 3 { out + 4 } else { out };
            c.g[A0][0] = stream as u64;
            c.g[A1][0] = out as u64;
            c.pc = 0x002d_25a0;
        });
    }

    driven!(read3_gen, ee::s09::f_002d25a0__generated);

    driven!(read3_hand, serialize_read_vec3);

    driven!(read4_gen, ee::s09::f_002d2628__generated);

    driven!(readmat_gen, ee::s09::f_002d2690__generated);

    /// `Serialize_ReadQuat`: the four words land in the out area, V0 is
    /// their sum.
    #[test]
    fn serialize_read_quat_matches() {
        check(
            ee::s09::f_002d26f8__generated,
            serialize_read_quat,
            100,
            &|c, seed| {
                let (stream, out) = read_fixture(c, seed, 0x002d_26f8);
                c.g[A0][0] = stream as u64;
                c.g[A1][0] = out as u64;
                c.pc = 0x002d_26f8;
            },
        );
        require_paths(ee::s09::f_002d26f8__generated, 100, &[106], &|c, seed| {
            let (stream, out) = read_fixture(c, seed, 0x002d_26f8);
            c.g[A0][0] = stream as u64;
            c.g[A1][0] = out as u64;
            c.pc = 0x002d_26f8;
        });
    }

    driven!(wdb_gen, ee::s09::f_002d2478__generated);

    driven!(wstr_gen, ee::s09::f_002d23e8__generated);

    driven!(rdb_gen, ee::s09::f_002d2868__generated);

    driven!(rst_gen, ee::s09::f_002d27b0__generated);

    driven!(rst_hand, serialize_read_string);

    /// The string read loop under delivered events. The head (0x2d27e8) is
    /// structured: the port must carry on, never resume there.
    #[test]
    fn serialize_read_string_events() {
        let resumes = check_events(rst_gen, rst_hand, 100, &|c, seed| {
            let mut r = machine_rt(c, seed, 0x002d_27b0, 0);
            const STREAM: u32 = DATA + 0x100;
            const BUF: u32 = DATA + 0x200;
            const OUT: u32 = DATA + 0x400;
            c.bus.write32(STREAM, BUF);
            for i in 0..0x40u32 {
                c.bus.write32(BUF + 4 * i, 0x5555_0000 + i);
            }
            let len = 20 + (r.next_u32() % 60) as usize;
            for i in 0..len {
                c.bus.write8(BUF + i as u32, 0x61 + (i % 26) as u8);
            }
            c.bus.write8(BUF + len as u32, 0);
            c.g[A0][0] = STREAM as u64;
            c.g[A1][0] = OUT as u64;
            schedule(c, &mut r, seed, 0x002d_27b0)
        });
        assert!(
            resumes.get(&0x002d_27e8).is_none(),
            "unwound at structured head 0x2d27e8: {resumes:x?}"
        );
    }

    driven!(rdb_edge_gen, ee::s09::f_002d2868__generated);

    driven!(vec_gen, ee::s09::f_002d2248__generated);

    driven!(vec4_gen, ee::s09::f_002d22a8__generated);

    driven!(mat_gen, ee::s09::f_002d2308__generated);

    // ---------------------------------------------- libmpeg live fixtures

    /// The 4-byte stub: the store of `f1` and the dispatcher's tail (the
    /// index test fails at once, so it returns to `ra`).
    #[test]
    fn store_f1_tail_003a39e0_matches() {
        check(
            ee::s13::f_003a39dc__generated,
            store_f1_tail_003a39e0,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x003a_39dc, 0);
                c.g[T0][0] = (DATA + 0x100) as u64;
                c.f[1] = if seed % 2 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(100.0)
                };
                c.g[T2][0] = 5;
                c.g[A1][0] = 3;
            },
        );
    }

    /// 0x421f08 (`return s0` epilogue) from both entries.
    #[test]
    fn f_00421f08_matches() {
        check(
            ee::s15::f_00421f08__generated,
            f_00421f08,
            16,
            &|c, seed| {
                machine(c, seed, 0x0042_1f08, 0);
                let sp = c.g[SP][0] as u32;
                for i in 0..8 {
                    c.bus
                        .write32(sp + i * 4, seed.wrapping_mul(0x9e37_79b1) ^ i);
                }
                c.pc = if seed % 2 == 0 {
                    0x0042_1f08
                } else {
                    0x0042_1f0c
                };
            },
        );
    }
}

pub(crate) mod callee {
    use super::ee;
    use super::Callee;
    pub(crate) use crate::game::bx::cubicspline::callee::OPERATOR_NEW_NAMED;

    pub(crate) use crate::game::main::ssxapp::callee::WORLD_PAINTER_GET_SUN_AZIMUTH;
    pub(crate) use crate::game::main::ssxapp::callee::WORLD_PAINTER_GET_SUN_ELEVATION;

    pub const C_GAME_COMM_SET_TIMEOUT_TIMER: Callee = Callee {
        addr: 0x0025_8870,
        f: ee::s06::f_00258870,
    };

    pub(crate) use crate::game::main::ssxapp::callee::WORLD_PAINTER_GET_SUN_TEXTURE;

    /// `char *strcpy(char*, const char*)` (`a0`, `a1` in, `v0` out).
    pub const STRCPY: Callee = Callee {
        addr: 0x0041_66f4,
        f: ee::s15::strcpy,
    };

    /// First-use `stdio` setup.
    pub const SINIT: Callee = Callee {
        addr: 0x0042_00f0,
        f: ee::s15::__sinit,
    };

    /// `int _fstat_r(reent*, int, struct stat*)`.
    pub const FSTAT_R: Callee = Callee {
        addr: 0x0041_fbf0,
        f: ee::s15::_fstat_r,
    };

    /// Walks the `__sFILE` glue list (`_fwalk`, 0x417418).
    pub const FWALK: Callee = Callee {
        addr: 0x0041_7418,
        f: ee::s15::_fwalk,
    };

    /// Makes a `FILE` buffered (`__smakebuf`, 0x4174b0).
    pub const SMAKEBUF: Callee = Callee {
        addr: 0x0041_74b0,
        f: ee::s15::__smakebuf,
    };

    /// `int __srefill(FILE*)` (0x417648).
    pub const SREFILL: Callee = Callee {
        addr: 0x0041_7648,
        f: ee::s15::__srefill,
    };

    /// `int fflush(FILE*)` (0x41fe30).
    pub const FFLUSH: Callee = Callee {
        addr: 0x0041_fe30,
        f: ee::s15::fflush,
    };

    /// `void *_malloc_r(reent*, size_t)` (excluded big function; generated).
    pub const MALLOC_R: Callee = Callee {
        addr: 0x0041_dbf8,
        f: ee::s15::_malloc_r,
    };

    /// `int __cmpdf2(double, double)` (gcc soft-float; generated).
    pub const CMPDF2: Callee = Callee {
        addr: 0x0041_2500,
        f: ee::s15::__cmpdf2,
    };

    /// `void *memset(void*, int, size_t)` (0x416210).
    pub const MEMSET: Callee = Callee {
        addr: 0x0041_6210,
        f: ee::s15::memset,
    };

    /// `char *_dtoa_r(reent*, double, int, int, int*, int*, char**)`
    /// (generated, big).
    pub const DTOA_R: Callee = Callee {
        addr: 0x0042_2780,
        f: ee::s15::_dtoa_r,
    };

    /// `void *_realloc_r(reent*, void*, size_t)` (generated).
    pub const REALLOC_R: Callee = Callee {
        addr: 0x0042_1f20,
        f: ee::s15::_realloc_r,
    };

    /// `double __subdf3(double, double)` (generated).
    pub const SUBDF3: Callee = Callee {
        addr: 0x0041_1f70,
        f: ee::s15::__subdf3,
    };

    /// `int _mprec_log10(int)` (generated).
    pub const MPREC_LOG10: Callee = Callee {
        addr: 0x0042_14c0,
        f: ee::s15::_mprec_log10,
    };

    /// `char *print_e(double, int, int*, int*, char**, int)` (0x4216e8).
    pub const PRINT_E: Callee = Callee {
        addr: 0x0042_16e8,
        f: ee::s15::f_004216e8,
    };

    /// `double __adddf3(double, double)` (0x411f18).
    pub const ADDDF3: Callee = Callee {
        addr: 0x0041_1f18,
        f: ee::s15::__adddf3,
    };

    /// `float copysignf(float, float)` (0x40fb58): `|x|` with `y`'s sign.
    pub const COPYSIGNF: Callee = Callee {
        addr: 0x0040_fb58,
        f: ee::s15::copysignf,
    };

    pub(crate) use crate::game::fe::feasyncfile::callee::VSPRINTF;

    /// `void EA_Abort(void)` (0x3e4a10).
    pub(crate) const EA_ABORT: Callee = Callee {
        addr: 0x003e_4a10,
        f: ee::s14::EA_Abort,
    };

    /// `void Debug_Printf(int ch, const char* fmt, ...)` (0x3e5d30).
    pub(crate) const DEBUG_PRINTF: Callee = Callee {
        addr: 0x003e_5d30,
        f: ee::s14::Debug_Printf,
    };

    pub(crate) use crate::game::mem::memstd::callee::SERIALIZE_READ_U8;

    /// `Serialize_ReadU32` (`0x002d2510`).
    pub(crate) const SERIALIZE_READ_U32: Callee = Callee {
        addr: 0x002d_2510,
        f: ee::s09::Serialize_ReadU32,
    };

    /// `MD5_Init` (`0x0031d368`).
    pub(crate) const MD5_INIT: Callee = Callee {
        addr: 0x0031_d368,
        f: ee::s10::MD5_Init,
    };

    /// `MD5_Final` (`0x0031d4d0`).
    pub(crate) const MD5_FINAL: Callee = Callee {
        addr: 0x0031_d4d0,
        f: ee::s10::MD5_Final,
    };
}

pub(crate) mod table_callee {
    pub(crate) use crate::game::main::ssxapp::table_callee::MATH_SIN_COS;
}

pub(crate) mod lens {

    /// Screen rectangle of the sun sprite: x, y, w, h (floats).
    pub const RECT: u32 = 0x00;

    /// The clamped copy of the rectangle drawn (x, y, w, h).
    pub const CLAMPED: u32 = 0x10;

    /// Sprite depth / size copied from +0x1f8.
    pub const DEPTH: u32 = 0x24;

    /// Visible flags (two halfwords).
    pub const VISIBLE_A: u32 = 0x2c;

    pub const VISIBLE_B: u32 = 0x2e;

    /// The projected sun position (quad).
    pub const SCREEN: u32 = 0x1f0;

    /// Occlusion state cleared when the sun is off screen.
    pub const OCCLUSION: u32 = 0x204;
}

/// gp offset of the graphics object used for projection (`+0x10d8` its
/// camera interface vtable).
pub(crate) const LENS_GRAPHICS_GP: u32 = 0x2a90;

/// `.lit4` entries (gp-relative, negative): the painter-angle scale
/// (degrees to radians) and the default azimuth / elevation (radians).
pub(crate) const LIT_ANGLE_SCALE: u32 = 0x38c0;

pub(crate) const LIT_DEFAULT_AZIMUTH: u32 = 0x38bc;

pub(crate) const LIT_DEFAULT_ELEVATION: u32 = 0x38b8;

/// `void LensFX_UpdateSunPosition(LensFX* fx, Camera* cam, bool alt)`
/// (0x2f4db8): position the sun sprite. Painter view `alt ? 7 : 6`; a sun
/// texture of -1 hides the sun. Otherwise the sun direction comes from the
/// painter's azimuth / elevation (scaled to radians; the `.lit4` defaults
/// when both are 0) through `Math_SinCos`, is put `cam+0x58 - 500` units
/// from the camera position (camera row 3 transformed by the view rows),
/// and projected (camera interface slot 91 = off screen test; slot 92 =
/// project). On screen: both visible flags 1, the projected point at
/// +0x1f0, the 16x16 rect centred on it at +0, and its copy at +0x10 with
/// x / y clamped to `[0, viewport edge - 16]`; off screen: flags and the
/// occlusion state cleared.
pub fn lens_fx_update_sun_position(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0xd0);
        frame.save(c, S2, 0x80);
        frame.save(c, S1, 0x90);
        c.g[S2][0] = c.g[A0][0]; // fx
        frame.save(c, S3, 0x70);
        c.g[S1][0] = c.g[A1][0]; // camera
        frame.save(c, S4, 0x60);
        c.g[S3][0] = c.g[A2][0]; // alt view
        frame.save(c, S0, 0xa0);
        c.g[A0][0] = 6;
        frame.save_ra(c, 0x50);
        frame.save_fpr(c, 22, 0xc0);
        frame.save_fpr(c, 21, 0xb8);
        frame.save_fpr(c, 20, 0xb0);
        c.g[S4][0] = c.lw(r32(c, GP).wrapping_add(LENS_GRAPHICS_GP));
        callee::WORLD_PAINTER_GET_SUN_TEXTURE.call(c, 0x002f_4df8)?;
        c.g[V1][0] = u64::MAX;
        if c.g[V0][0] == c.g[V1][0] {
            // No sun.
            c.cycles += 3;
            c.sh(at(c, S2, lens::VISIBLE_B), 0);
            c.sh(at(c, S2, lens::VISIBLE_A), 0);
            sun_epilogue(c, frame);
            return Ok(());
        }
        c.lwc1(1, at(c, S1, 0x58));
        // The painter angles.
        c.cycles += 18;
        c.g[V0][0] = 6;
        c.g[AT][0] = 0x43fa_0000; // 500.0
        c.mtc1(AT, 0);
        c.g[S0][0] = if c.g[S3][0] == 0 { c.g[V0][0] } else { 7 };
        c.lwc1(20, r32(c, GP).wrapping_sub(LIT_ANGLE_SCALE));
        c.sub_s(22, 1, 0); // distance = cam+0x58 - 500
        c.g[A0][0] = c.g[S0][0];
        callee::WORLD_PAINTER_GET_SUN_AZIMUTH.call(c, 0x002f_4e34)?;
        c.mul_s(21, 0, 20); // azimuth
        c.g[A0][0] = c.g[S0][0];
        callee::WORLD_PAINTER_GET_SUN_ELEVATION.call(c, 0x002f_4e40)?;
        c.mul_s(20, 0, 20); // elevation
        c.mtc1(0, 0);
        c.c_eq_s(21, 0);
        let azimuth_set = !c.fcc();
        c.mov_s(12, 21);
        let painter_angles = azimuth_set || {
            c.cycles += 4;
            c.c_eq_s(20, 0);
            !c.fcc()
        };
        if azimuth_set {
            c.cycles += 1;
        }
        c.g[A0][0] = sx(sp(c).wrapping_add(0x40)); // &sincos(azimuth)
        if painter_angles {
            c.cycles += 7;
            c.g[A1][0] = sx(sp(c).wrapping_add(0x44));
            call_ptr(c, table_callee::MATH_SIN_COS, 0x002f_4e98)?;
            c.mov_s(12, 20);
            c.g[A0][0] = sx(sp(c).wrapping_add(0x48));
            c.g[A1][0] = sx(sp(c).wrapping_add(0x4c));
            call_ptr(c, table_callee::MATH_SIN_COS, 0x002f_4ea8)?;
        } else {
            c.cycles += 9;
            c.lwc1(12, r32(c, GP).wrapping_sub(LIT_DEFAULT_AZIMUTH));
            c.g[A1][0] = sx(sp(c).wrapping_add(0x44));
            call_ptr(c, table_callee::MATH_SIN_COS, 0x002f_4e74)?;
            c.lwc1(12, r32(c, GP).wrapping_sub(LIT_DEFAULT_ELEVATION));
            c.g[A0][0] = sx(sp(c).wrapping_add(0x48));
            c.g[A1][0] = sx(sp(c).wrapping_add(0x4c));
            call_ptr(c, table_callee::MATH_SIN_COS, 0x002f_4e84)?;
        }
        c.lq(V0, at(c, S1, 0x40));
        sun_world_position(c);
        // Off screen?
        let vt = c.lw(at(c, S4, 0x10d8));
        c.g[V1][0] = vt;
        c.g[A0][0] = c.lh((vt as u32).wrapping_add(0x2d8));
        c.g[V0][0] = c.lw((vt as u32).wrapping_add(0x2dc));
        let method = r32(c, V0);
        c.g[A0][0] = sx(r32(c, S4).wrapping_add(r32(c, A0)));
        call_ptr(c, method, 0x002f_5024)?;
        let off_screen = c.g[V0][0] != 0;
        c.g[V1][0] = 1;
        if off_screen {
            c.cycles += 4;
            c.sw(at(c, S2, lens::OCCLUSION), 0);
            c.sh(at(c, S2, lens::VISIBLE_A), 0);
            c.sh(at(c, S2, lens::VISIBLE_B), 0);
            sun_epilogue(c, frame);
            return Ok(());
        }
        // Project the sun to the screen.
        c.cycles += 41;
        c.g[A0][0] = sx(sp(c).wrapping_add(0x20));
        c.sh(at(c, S2, lens::VISIBLE_B), c.g[V1][0]);
        c.g[A2][0] = c.g[S0][0];
        c.sh(at(c, S2, lens::VISIBLE_A), c.g[V1][0]);
        let vt = c.lw(at(c, S4, 0x10d8));
        c.g[V0][0] = vt;
        c.g[A1][0] = c.lh((vt as u32).wrapping_add(0x2e0));
        c.g[V1][0] = c.lw((vt as u32).wrapping_add(0x2e4));
        let method = r32(c, V1);
        c.g[A1][0] = sx(r32(c, S4).wrapping_add(r32(c, A1)));
        call_ptr(c, method, 0x002f_5060)?;
        sun_screen_rect(c);
        sun_epilogue(c, frame);
        Ok(())
    })
}

/// The sun's world position (v0 = camera row 3 at entry): the camera
/// position `-(row 3)` through the camera rows (FPU) at sp+0, the
/// direction `(r44 r4c, r40 r4c, r48, 0)` from the two `Math_SinCos`
/// result pairs at sp+0x40..0x4c, and `sp+0x10 = position + direction *
/// distance (f22)` (VU0 macro ops). Leaves s0 = a1 = sp+0x10.
pub(crate) fn sun_world_position(c: &mut Cpu) {
    c.cycles += 96;
    let sp = sp(c);
    let cam = r32(c, S1);
    let at_sp = |o: u32| sp.wrapping_add(o);
    let at_cam = |o: u32| cam.wrapping_add(o);
    c.g[S0][0] = sx(at_sp(0x10));
    c.g[AT][0] = 0xffff_ffff_bf80_0000; // -1.0
    c.mtc1(AT, 0);
    c.g[A1][0] = c.g[S0][0];
    // Negate the camera translation row: (-1) * row 3.
    c.sq(V0, at_sp(0x20));
    c.mfc1(V1, 0);
    c.lqc2(4, at_sp(0x20));
    c.qmtc2(V1, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, at_sp(0x30));
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 14); // f14 = 1.0
    c.lq(V0, at_sp(0x30));
    // Transform it by the camera rotation rows (FPU).
    c.lwc1(6, at_cam(0x10));
    c.sq(V0, sp);
    c.lwc1(12, at_cam(0x14));
    c.lwc1(3, at_cam(0x20));
    c.lwc1(9, at_cam(0x24));
    c.lwc1(2, at_cam(0x30));
    c.lwc1(1, at_cam(0x34));
    c.lwc1(0, sp);
    c.lwc1(5, at_sp(0x4));
    c.lwc1(7, at_cam(0x40));
    c.mul_s(6, 0, 6);
    c.lwc1(8, at_cam(0x44));
    c.mul_s(12, 5, 12);
    c.mul_s(9, 5, 9);
    c.lwc1(10, at_cam(0x18));
    c.mul_s(1, 5, 1);
    c.lwc1(11, at_cam(0x28));
    c.mul_s(3, 0, 3);
    c.lwc1(4, at_sp(0x8));
    c.mul_s(2, 0, 2);
    c.lwc1(13, at_cam(0x38));
    c.mul_s(5, 5, 8);
    c.mul_s(0, 0, 7);
    c.lwc1(8, at_cam(0x48));
    c.add_s(3, 3, 9);
    c.lwc1(7, at_cam(0x2c));
    c.add_s(2, 2, 1);
    c.lwc1(9, at_cam(0x1c));
    c.add_s(0, 0, 5);
    c.lwc1(1, at_sp(0xc));
    c.mul_s(8, 4, 8);
    c.lwc1(5, at_cam(0x4c));
    c.mul_s(10, 4, 10);
    c.mul_s(11, 4, 11);
    c.add_s(6, 6, 12);
    c.mul_s(4, 4, 13);
    c.lwc1(12, at_cam(0x3c));
    c.mul_s(5, 1, 5);
    c.sq(V0, at_sp(0x10));
    c.mul_s(9, 1, 9);
    c.mul_s(7, 1, 7);
    c.mul_s(1, 1, 12);
    c.add_s(6, 6, 10);
    c.add_s(3, 3, 11);
    c.add_s(2, 2, 4);
    c.add_s(0, 0, 8);
    c.add_s(3, 3, 7);
    c.add_s(2, 2, 1);
    c.add_s(0, 0, 5);
    c.add_s(6, 6, 9);
    c.swc1(3, at_sp(0x14));
    c.swc1(2, at_sp(0x18));
    c.swc1(0, at_sp(0x1c));
    c.swc1(6, at_sp(0x10));
    c.lq(V0, at_sp(0x10));
    c.sq(V0, sp); // the camera position
                  // The direction from the Math_SinCos results.
    c.lwc1(3, at_sp(0x4c));
    c.lwc1(0, at_sp(0x44));
    c.lwc1(1, at_sp(0x40));
    c.mul_s(0, 0, 3);
    c.lwc1(2, at_sp(0x48));
    c.mul_s(1, 1, 3);
    c.swc1(14, at_sp(0xc));
    c.swc1(2, at_sp(0x18));
    c.swc1(0, at_sp(0x10));
    c.swc1(1, at_sp(0x14));
    c.sw(at_sp(0x1c), 0);
    // position = camera + direction * distance (VU0).
    c.mfc1(V0, 22);
    c.lqc2(4, at_sp(0x10));
    c.qmtc2(V0, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, at_sp(0x10));
    c.lqc2(3, at_sp(0x10));
    c.lqc2(4, sp);
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, at_sp(0x10));
}

/// After the projection (the screen point returned at sp+0x20): store it at
/// +0x1f0, centre a 16x16 rect on it at +0, copy the rect to +0x10 and
/// clamp its x to `[0, cam[0] + cam[2] - 16]` and its y to `[0, cam[0] +
/// cam[3] - 16]` (negative becomes 0; the viewport words at cam+0..0xc),
/// copy the depth from +0x1f8 to +0x24.
pub(crate) fn sun_screen_rect(c: &mut Cpu) {
    let fx = r32(c, S2);
    let cam = r32(c, S1);
    c.lq(V0, sp(c).wrapping_add(0x20));
    c.g[AT][0] = 0x4100_0000; // 8.0
    c.mtc1(AT, 2);
    c.sq(V0, fx.wrapping_add(lens::SCREEN));
    c.g[AT][0] = 0x4180_0000; // 16.0
    c.mtc1(AT, 4);
    c.lwc1(0, fx.wrapping_add(lens::SCREEN));
    c.lwc1(1, fx.wrapping_add(lens::SCREEN + 4));
    c.sub_s(0, 0, 2);
    c.swc1(4, fx.wrapping_add(lens::RECT + 8));
    c.sub_s(1, 1, 2);
    c.swc1(4, fx.wrapping_add(lens::RECT + 0xc));
    c.mtc1(0, 3); // f3 = 0
    c.swc1(0, fx.wrapping_add(lens::RECT));
    c.swc1(1, fx.wrapping_add(lens::RECT + 4));
    c.mov_s(5, 3);
    // Copy the rect (unaligned doubleword pairs).
    c.ldl(V0, fx.wrapping_add(lens::RECT + 7));
    c.ldr(V0, fx.wrapping_add(lens::RECT));
    c.ldl(V1, fx.wrapping_add(lens::RECT + 0xf));
    c.ldr(V1, fx.wrapping_add(lens::RECT + 8));
    c.sdl(V0, fx.wrapping_add(lens::CLAMPED + 7));
    c.sdr(V0, fx.wrapping_add(lens::CLAMPED));
    c.sdl(V1, fx.wrapping_add(lens::CLAMPED + 0xf));
    c.sdr(V1, fx.wrapping_add(lens::CLAMPED + 8));
    // Clamp x.
    c.lwc1(0, cam);
    c.lwc1(1, cam.wrapping_add(8));
    c.lwc1(2, fx.wrapping_add(lens::CLAMPED));
    c.add_s(0, 0, 1);
    c.c_le_s(3, 2);
    let inside = c.fcc();
    c.sub_s(0, 0, 4);
    if inside {
        c.cycles += 1;
        c.min_s(5, 2, 0);
    }
    // Clamp y.
    c.cycles += 9;
    c.swc1(5, fx.wrapping_add(lens::CLAMPED));
    c.lwc1(2, fx.wrapping_add(lens::CLAMPED + 4));
    c.mov_s(5, 3);
    c.lwc1(1, cam.wrapping_add(0xc));
    c.lwc1(0, cam);
    c.c_le_s(3, 2);
    c.add_s(0, 0, 1);
    let inside = c.fcc();
    c.sub_s(0, 0, 4);
    if inside {
        c.cycles += 1;
        c.min_s(5, 2, 0);
    }
    c.cycles += 3;
    c.lwc1(0, fx.wrapping_add(0x1f8));
    c.swc1(5, fx.wrapping_add(lens::CLAMPED + 4));
    c.swc1(0, fx.wrapping_add(lens::DEPTH));
}

/// `LensFX_UpdateSunPosition`'s shared epilogue.
pub(crate) fn sun_epilogue(c: &mut Cpu, frame: Frame) {
    c.cycles += 11;
    frame.restore(c, S0, 0xa0);
    frame.restore(c, S1, 0x90);
    frame.restore(c, S2, 0x80);
    frame.restore(c, S3, 0x70);
    frame.restore(c, S4, 0x60);
    frame.restore_ra(c, 0x50);
    frame.restore_fpr(c, 22, 0xc0);
    frame.restore_fpr(c, 21, 0xb8);
    frame.restore_fpr(c, 20, 0xb0);
    frame.close(c);
}
