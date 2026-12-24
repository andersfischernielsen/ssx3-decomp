//! `renderstateman_2` (visual effects), native (`docs/plans/single-loop.md`, cluster n27,
//! list `list-n27-visualfx-renderstateman-2`): the air-streamer renderer, the world-painter
//! apply/copy, the AI/PS2 visual-effects managers' constructors/destructors/create, and the
//! four weather getters.
//!
//! The render-state/view table (`0x004f_a370`, `0xf0`-byte entries), the gp-relative globals,
//! the graphics manager's GS state stack (`gfx + 0xe84`) and the air-streamer/rider/model/
//! bone layouts stay in guest RAM at their real addresses and layouts, reached through the
//! named offsets below. Calls into code that is still register-level go through [`call_full`]
//! by address with whole 64-bit argument lanes (same-unit calls included), so the call logs
//! match the generated bodies.
//!
//! Floats: the air-streamer renderer runs its scalar operations (alpha fade, the 1/(len-1)²
//! and 1/count reciprocals, the colour byte conversions) through [`FpuF32`] and its vector
//! add/subtract and scalar multiply through [`VuF32`] in the old operation order; the vertex
//! arrays are written at the old stack layout so their bytes are identical. The weather
//! getters move raw words (the virtual callee answers a pointer and `lwc1` reads the word).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart
//! from the air-streamer's vertex arrays), stale argument registers for callees that ignore
//! them, volatile FPU/VU0 register leftovers, and event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel
//! services: none.

use crate::abi::{arg, arg64, set_fret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, MODEL_SKEL_SCALED, skel_matrix};
use ssx3_game_base::race::rider_handler::read_air_streamer_fx;
use ssx3_game_base::race::{GameModule, read_rider};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const AI_VISUAL_EFFECTS_MAN_CTOR: u32 = 0x002f_0368;
const PS2_AI_VISUAL_EFFECTS_MAN_CTOR: u32 = 0x002f_03c8;
const PS2_VISUAL_EFFECTS_MAN_CTOR: u32 = 0x002f_0548;
const VFX_AVALANCHE_INIT: u32 = 0x002d_6410;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const PS2_VFX_MAN_IS_HANDLE_NULL: u32 = 0x002f_7be0;

const WP_GET_FOG08: u32 = 0x002e_e9c0;
const WP_GET_FOG10: u32 = 0x002e_ea08;
const WP_GET_FOG18: u32 = 0x002e_ea50;
const WP_GET_FOG20: u32 = 0x002e_ea98;
const WP_GET_FOG28: u32 = 0x002e_eae0;
const WP_GET_FOG30: u32 = 0x002e_eb28;
const WP_GET_TINT_RED: u32 = 0x002e_eb70;
const WP_GET_TINT_GREEN: u32 = 0x002e_ebd0;
const WP_GET_TINT_BLUE: u32 = 0x002e_ec30;
const WP_GET_FILL_RED: u32 = 0x002e_ec90;
const WP_GET_FILL_GREEN: u32 = 0x002e_ecf0;
const WP_GET_FILL_BLUE: u32 = 0x002e_ed50;
const WP_GET_WEATHER58: u32 = 0x002e_e738;
const WP_GET_GLOW08: u32 = 0x002e_edb0;
const WP_GET_GLOW10: u32 = 0x002e_edf8;
const WP_GET_GLOW18: u32 = 0x002e_ee40;
const WP_GET_GLOW20: u32 = 0x002e_ee88;
const WP_GET_GLOW28: u32 = 0x002e_eed0;
const WP_GET_GLOW30: u32 = 0x002e_ef18;
const WP_GET_GLOW38: u32 = 0x002e_ef60;
const WP_GET_SURFACE08: u32 = 0x002e_f038;
const WP_GET_CAMERA08: u32 = 0x002e_e3b8;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `D_0048_7b88` / `D_0048_7ba0` allocation names and manager v-tables.
const AI_VFX_MAN_ALLOC_NAME: u32 = 0x0048_7b88;
const VFX_MAN_ALLOC_NAME: u32 = 0x0048_7ba0;
const AI_VFX_MAN_SIZE: u32 = 0x08;
const VFX_MAN_SIZE: u32 = 0x48;
const AI_VFX_MAN_VTABLE: u32 = 0x0048_7d78;
const PS2_AI_VFX_MAN_VTABLE: u32 = 0x0048_7d50;
const VFX_AVALANCHE_VTABLE: u32 = 0x0048_8648;
const VFX_AVALANCHE_ALLOC_NAME: u32 = 0x0048_7568;
const VFX_AVALANCHE_SIZE: u32 = 0x04;

/// `gp + 0xa90`: the AI visual-effects manager singleton.
const GP_AI_VFX_MAN: u32 = 0xa90;

/// World-painter view table (`D_004FA370`), `0xf0` bytes per view.
const WP_TABLE: u32 = 0x004f_a370;
const WP_STRIDE: u32 = 0xf0;
const WP_WEATHER_HOLDER: u32 = 0x20;
const WP_OBJ_VTABLE: u32 = 0x04;

/// World-painter getter results latched by `PS2VisualEffectsMan_ApplyWorldPainter`.
const GP_PAINTER_READY: u32 = 0x1238;
const GP_PAINTER_FOG10: u32 = 0x123c;
const GP_PAINTER_FOG18: u32 = 0x1240;
const GP_PAINTER_FLAG: u32 = 0x1244;
const GP_PAINTER_FOG08: u32 = 0x1248;
const GP_PAINTER_HAVE_TINT: u32 = 0x14ec;
const GP_PAINTER_TINT_RED: u32 = 0x14f4;
const GP_PAINTER_TINT_GREEN: u32 = 0x14f8;
const GP_PAINTER_TINT_BLUE: u32 = 0x14fc;
const GP_PAINTER_FILL_RED: u32 = 0x1500;
const GP_PAINTER_FILL_GREEN: u32 = 0x1504;
const GP_PAINTER_FILL_BLUE: u32 = 0x1508;
const GP_PAINTER_TINT_FLAG: u32 = 0x151c;
const GP_PAINTER_WEATHER58: u32 = 0x1524;
const GP_PAINTER_WEATHER_FLAG: u32 = 0x12dc;
const GP_PAINTER_GLOW08: u32 = 0x12e4;
const GP_PAINTER_GLOW10: u32 = 0x12e8;
const GP_PAINTER_GLOW18: u32 = 0x12ec;
const GP_PAINTER_GLOW20: u32 = 0x12f0;
const GP_PAINTER_GLOW28: u32 = 0x12f4;
const GP_PAINTER_GLOW30: u32 = 0x1300;
const GP_PAINTER_GLOW38: u32 = 0x1304;
const GP_PAINTER_CACHE: u32 = 0x2a90;
const GP_PAINTER_IN_NIS: u32 = 0xa6c;
const GP_WORLD: u32 = 0x848;
/// `D_00504720`: the 4-word colour record built from the first fog latch.
const PAINTER_COLOR_RECORD: u32 = 0x0050_4720;

/// `gp - 0x854`: the graphics manager pointer; `gp + 0x1630`: glow-enable switch;
/// `gp + 0xa84`: textured ribbon colour component.
const GP_GFX: u32 = 0x854;
const GP_GLOW_ENABLE: u32 = 0x1630;
const GP_GLOW_K: u32 = 0xa84;
/// `gp - 0x3938`: flat ribbon alpha default; `gp - 0x3934`: bone-row scale.
const GP_AIR_ALPHA: u32 = 0x3938;
const GP_AIR_SCALE: u32 = 0x3934;

/// Graphics manager layout and GS state stack.
const GS_TOP: u32 = 0xe84;
const GS_TEXTURED_TEX: u32 = 0x1044;
const GS_FLAT_TEX: u32 = 0x104c;
const GS_VTABLE: u32 = 0x10d8;
const GS_DRAW_SLOT: u32 = 0x238;
const GS_RECORD: u32 = 0x14;
const GS_DEFAULT: u32 = 0x0050_1420;
const GS_TEX_OFFSET: u32 = 0x10;

/// `cAirStreamerFX` fields and the renderer's stack layout.
const AIR_RIDER: u32 = 0x00;
#[cfg(all(test, feature = "ee-reference"))]
const AIR_POINTS: u32 = 0x04;
#[cfg(all(test, feature = "ee-reference"))]
const AIR_HEAD: u32 = 0x08;
#[cfg(all(test, feature = "ee-reference"))]
const AIR_COUNT: u32 = 0x0c;
#[cfg(all(test, feature = "ee-reference"))]
const AIR_START: u32 = 0x10;
#[cfg(all(test, feature = "ee-reference"))]
const AIR_LEN: u32 = 0x14;
const AIR_FRAME: u32 = 0x1430;
const AIR_ARRAY_STRIDE: u32 = 0x9c0;
const AIR_VERTEX_SIZE: u32 = 0x30;
const AIR_POINTS_STRIDE: u32 = 0x20;
const AIR_POINT_PAIR: u32 = 0x10;
const AIR_EDGE_LOOP_HEAD: u32 = 0x002e_fb50;
const AIR_POINT_LOOP_HEAD: u32 = 0x002e_fb78;
const AIR_SEGMENT_HEAD: u32 = 0x002e_fcc8;
const AIR_EDGE_ITERATIONS: usize = 0x33;

const RENDER_ENTRY: u32 = 0x002e_f950;
/// The rows of a bone matrix read: the hips' position (row 3) and the board's row 2.
const BONE_HIPS_ROW: usize = 3;
const BONE_BOARD_ROW: usize = 2;

/// Float bit patterns used by the air-streamer renderer.
const F32_ONE: u32 = 0x3f80_0000;
const F32_HALF: u32 = 0x3f00_0000;
const F32_255: u32 = 0x437f_0000;
const F32_128: u32 = 0x4300_0000;
const F32_15: u32 = 0x4170_0000;
const F32_37_5: u32 = 0x4216_0000;
const AIR_HEAD_WRAP: i32 = 24;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wr_f(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

fn copy_bytes(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    for i in 0..len {
        let b = c.bus.read8(src.wrapping_add(i));
        c.bus.write8(dst.wrapping_add(i), b);
    }
}

/// Row `row` (0..4) of bone `bone`'s matrix in the array the model keeps at `field`, as raw words.
fn bone_matrix_row(c: &mut Cpu, model: u32, field: u32, bone: u32, row: usize) -> [u32; 4] {
    match skel_matrix(c, model, field, bone) {
        Some(m) => [m[4 * row], m[4 * row + 1], m[4 * row + 2], m[4 * row + 3]],
        None => {
            (c.hooks.fatal)(
                c,
                RENDER_ENTRY,
                "cAirStreamerFX_Render: skeleton array missing or bone past its block",
            );
            [0; 4]
        }
    }
}

fn read_quad(c: &mut Cpu, a: u32) -> [u32; 4] {
    let q = c.bus.read128(a);
    [
        q as u32,
        (q >> 32) as u32,
        (q >> 64) as u32,
        (q >> 96) as u32,
    ]
}

fn write_quad(c: &mut Cpu, a: u32, v: [u32; 4]) {
    let q = v[0] as u128 | (v[1] as u128) << 32 | (v[2] as u128) << 64 | (v[3] as u128) << 96;
    c.bus.write128(a, q);
}

fn vu_add(a: [u32; 4], b: [u32; 4], sub: bool) -> [u32; 4] {
    let mut out = [0u32; 4];
    for i in 0..4 {
        let x = VuF32(a[i]);
        let y = VuF32(b[i]);
        out[i] = if sub { (x - y).0 } else { (x + y).0 };
    }
    out
}

fn vu_mul_bc(a: [u32; 4], scalar: FpuF32) -> [u32; 4] {
    let mut out = [0u32; 4];
    for i in 0..4 {
        out[i] = (VuF32(a[i]) * VuF32(scalar.0)).0;
    }
    out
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

/// Call a world-painter getter with the whole 64-bit index and return its `f0`.
fn call_painter_getter(c: &mut Cpu, target: u32, index: u64) -> R<FpuF32> {
    let _ = call_full(c, target, [index, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(FpuF32(c.f[0]))
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally.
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

/// `float` getter helper: entry -> holder (+0x20) -> object -> vtable -> slot; call
/// `object + delta`, then load the float at the pointer the callee answers.
fn weather_float(c: &mut Cpu, view: u32, slot: u32) -> R<FpuF32> {
    let entry = WP_TABLE.wrapping_add(view.wrapping_mul(WP_STRIDE));
    let holder = rd32(c, entry.wrapping_add(WP_WEATHER_HOLDER));
    let obj = rd32(c, holder);
    let vt = rd32(c, obj.wrapping_add(WP_OBJ_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot));
    let target = rd32(c, vt.wrapping_add(slot).wrapping_add(4));
    let this = sx(obj.wrapping_add(delta as u32));
    let ptr = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])? as u32;
    Ok(FpuF32(rd32(c, ptr)))
}

// --- cAirStreamerFX_Render (0x002ef950). -------------------------------------------------------

/// One ribbon vertex at `dst`: colour bytes (`+0x10..+0x1c` from the RGBA colour quad scaled
/// by 255/128), `+8 = 1.0`, `+0 = first`, `+4 = v`, and the 16-byte position quad at `+0x20`.
/// `+0x0c` is left untouched, as the original vertex writer does.
fn air_write_vertex(
    c: &mut Cpu,
    dst: u32,
    first: FpuF32,
    vcoord: FpuF32,
    color: [u32; 4],
    pos: [u32; 4],
) {
    let f255 = FpuF32(F32_255);
    let f128 = FpuF32(F32_128);
    wr32(
        c,
        dst.wrapping_add(0x10),
        (FpuF32(color[1]) * f255).to_i32() as u32,
    );
    wr32(
        c,
        dst.wrapping_add(0x14),
        (FpuF32(color[2]) * f255).to_i32() as u32,
    );
    wr32(
        c,
        dst.wrapping_add(0x18),
        (FpuF32(color[3]) * f255).to_i32() as u32,
    );
    wr32(
        c,
        dst.wrapping_add(0x1c),
        (FpuF32(color[0]) * f128).to_i32() as u32,
    );
    wr32(c, dst.wrapping_add(0x08), F32_ONE);
    wr32(c, dst, first.0);
    wr32(c, dst.wrapping_add(0x04), vcoord.0);
    write_quad(c, dst.wrapping_add(0x20), pos);
}

/// One draw-strip virtual call: `gfx = *(gp-0x854)`, `vt = gfx->vt`, slot `0x238` at
/// `{i16 delta; void (*fn)(this, count, verts, flags)}`.
fn air_draw_strip(c: &mut Cpu, nverts: u32, verts: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
    let vt = rd32(c, gfx.wrapping_add(GS_VTABLE));
    let delta = c.lh(vt.wrapping_add(GS_DRAW_SLOT));
    let target = rd32(c, vt.wrapping_add(GS_DRAW_SLOT).wrapping_add(4));
    let this = sx(gfx.wrapping_add(delta as u32));
    let _ = call_full(c, target, [this, sx(nverts), sx(verts), 0, 0, 0, 0, 0])?;
    Ok(())
}

/// The segment count as `lw` loads it (sign-extended into the register).
fn air_count(c: &mut Cpu, this: u32) -> u64 {
    read_air_streamer_fx(c, this, |x| x.stream_buf_len) as i64 as u64
}

/// `void cAirStreamerFX_Render(cAirStreamerFX* fx)` (0x2ef950): with at least two segments,
/// push a GS state (textured with `gfx+0x1044` when `gp+0x1630` is set or the rider is
/// moving, else flat with `gfx+0x104c`), build the two triangle strips (each point pair
/// offset along the rider's hip bone, widened along its board-child bone and faded by
/// `1 - (i/len)²`) into the old `0x1430`-byte frame, draw them through the graphics manager's
/// slot 0x238, and pop the state.
pub fn c_air_streamer_fx_render(c: &mut Cpu, this: u32) -> R<()> {
    let count_word = air_count(c, this);
    if (count_word as i64) < 2 {
        return Ok(());
    }
    with_frame(c, AIR_FRAME, |c, frame| -> R<()> {
        let gp = c.g[GP][0] as u32;
        let mut alpha_scale = FpuF32(rd32(c, gp.wrapping_sub(GP_AIR_ALPHA)));
        let mut start = FpuF32::ZERO;

        // Push the GS state record: shift the current record up by 0x14 and copy the default.
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let old_top = rd32(c, gfx.wrapping_add(GS_TOP));
        copy_bytes(c, old_top, old_top.wrapping_add(GS_RECORD), GS_RECORD);
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let new_top = sx(rd32(c, gfx.wrapping_add(GS_TOP)).wrapping_add(GS_RECORD));
        wr32(c, gfx.wrapping_add(GS_TOP), new_top as u32);
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let top = rd32(c, gfx.wrapping_add(GS_TOP));
        copy_bytes(c, GS_DEFAULT, top, GS_RECORD);

        let glow_flag = rd32(c, gp.wrapping_add(GP_GLOW_ENABLE)) != 0;
        let textured = if glow_flag {
            true
        } else {
            let rider = rd32(c, this.wrapping_add(AIR_RIDER));
            let speed = FpuF32(read_rider(c, rider, |r| r.power_up_trick_timer.to_bits()));
            FpuF32::ZERO.lt(speed)
        };
        let mut textured_state = 0u32;
        if textured {
            let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
            let top = rd32(c, gfx.wrapping_add(GS_TOP));
            let tex = rd32(c, gfx.wrapping_add(GS_TEXTURED_TEX));
            c.sh(top.wrapping_add(GS_TEX_OFFSET), tex as u64);
            let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
            let top = rd32(c, gfx.wrapping_add(GS_TOP));
            let v = rd32(c, top) & 0xffff_fff3;
            wr32(c, top, v);
            textured_state = 1;
            alpha_scale = FpuF32::ONE;
            start = FpuF32::from_f32(read_air_streamer_fx(c, this, |x| x.v_offset));
        } else {
            let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
            let top = rd32(c, gfx.wrapping_add(GS_TOP));
            let v = rd32(c, top) | 0x0c;
            wr32(c, top, v);
            let top = rd32(c, gfx.wrapping_add(GS_TOP));
            let tex = rd32(c, gfx.wrapping_add(GS_FLAT_TEX));
            c.sh(top.wrapping_add(GS_TEX_OFFSET), tex as u64);
        }

        // GS register bit-field edits, each re-reading the top record.
        let gs_edit = |c: &mut Cpu, off: u32, keep: u32, set: u32| {
            let gp = c.g[GP][0] as u32;
            let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
            let top = rd32(c, gfx.wrapping_add(GS_TOP));
            let v = (rd32(c, top.wrapping_add(off)) & keep) | set;
            wr32(c, top.wrapping_add(off), v);
        };
        gs_edit(c, 4, 0xffbf_ffff, 0x40_0000);
        gs_edit(c, 4, 0xfe7f_ffff, 0);
        gs_edit(c, 4, 0xffcf_ffff, 0);
        gs_edit(c, 4, 0xfff0_0fff, 0x1_4000);
        gs_edit(c, 4, 0xffff_fffc, 0);
        gs_edit(c, 8, 0xe000_03ff, 0);
        gs_edit(c, 8, 0xffff_fc1f, 0x100);
        gs_edit(c, 4, 0xffff_ff83, 0x1c);

        // The compiler's empty vertex-constructor loops: keep their event back edges.
        for _ in 0..AIR_EDGE_ITERATIONS {
            if event_due(c) {
                deliver_event_here(c, AIR_EDGE_LOOP_HEAD);
            }
        }
        for _ in 0..AIR_EDGE_ITERATIONS {
            if event_due(c) {
                deliver_event_here(c, AIR_POINT_LOOP_HEAD);
            }
        }
        let mut uvy = start;

        let gp = c.g[GP][0] as u32;
        let rider = rd32(c, this.wrapping_add(AIR_RIDER));
        let len = read_air_streamer_fx(c, this, |x| x.max_streamer_segments) as u32;
        let (model, hips) = read_rider(c, rider, |r| (r.anim_model, r.bone_hips as u32));
        let bone_row = bone_matrix_row(c, model, MODEL_SKEL, hips, BONE_HIPS_ROW);
        let scale = FpuF32(rd32(c, gp.wrapping_sub(GP_AIR_SCALE)));
        let offset = vu_mul_bc(bone_row, scale);
        let len_m1 = (len as i32).wrapping_sub(1);
        let len_sq = len_m1.wrapping_mul(len_m1);
        let inv_sq = FpuF32::ONE.div(FpuF32::from_i32(len_sq));
        let count_f = FpuF32::from_i32(read_air_streamer_fx(c, this, |x| x.stream_buf_len));
        let dv = FpuF32::ONE.div(count_f);

        let mut color = [F32_ONE; 4];
        let rider2 = rd32(c, this.wrapping_add(AIR_RIDER));
        let mut size = FpuF32(F32_15);
        let (model2, board) = read_rider(c, rider2, |r| (r.anim_model, r.bone_board_child as u32));
        let col = bone_matrix_row(c, model2, MODEL_SKEL_SCALED, board, BONE_BOARD_ROW);
        if textured_state != 0 {
            let k = rd32(c, gp.wrapping_add(GP_GLOW_K));
            color = [F32_ONE, k, k, k];
            size = FpuF32(F32_37_5);
        }
        let half_scalar = size * FpuF32(F32_HALF);
        let half = vu_mul_bc(col, half_scalar);

        let none = (air_count(c, this) as i64) <= 0;
        let mut j = read_air_streamer_fx(c, this, |x| x.stream_buf_head);
        let mut nverts: u32 = 0;
        let mut a = frame.wrapping_add(AIR_ARRAY_STRIDE);
        if !none {
            let mut t = FpuF32::ZERO;
            let mut segments: i64 = 0;
            loop {
                let t_sq = t * t;
                if j < 0 {
                    j = AIR_HEAD_WRAP;
                }
                let f = t_sq * inv_sq;
                let f = FpuF32::ONE - f;
                let f = alpha_scale * f;
                let alpha = if f.lt(FpuF32::ZERO) { FpuF32::ZERO } else { f };
                color[0] = alpha.0;

                let j_used = j;
                let points = read_air_streamer_fx(c, this, |x| x.stream_buf);
                let p0 = points.wrapping_add((j_used as u32).wrapping_mul(AIR_POINTS_STRIDE));
                j = j.wrapping_sub(1);
                let pa = vu_add(read_quad(c, p0), offset, false);
                let points2 = read_air_streamer_fx(c, this, |x| x.stream_buf);
                let p1 = points2
                    .wrapping_add((j_used as u32).wrapping_mul(AIR_POINTS_STRIDE))
                    .wrapping_add(AIR_POINT_PAIR);
                let pb = vu_add(read_quad(c, p1), offset, false);

                let a0 = a;
                air_write_vertex(
                    c,
                    a0.wrapping_sub(AIR_ARRAY_STRIDE),
                    FpuF32::ZERO,
                    uvy,
                    color,
                    vu_add(pa, half, true),
                );
                air_write_vertex(c, a0, FpuF32::ZERO, uvy, color, vu_add(pb, half, true));
                let a1 = a0.wrapping_add(AIR_VERTEX_SIZE);
                air_write_vertex(
                    c,
                    a1.wrapping_sub(AIR_ARRAY_STRIDE),
                    FpuF32::ONE,
                    uvy,
                    color,
                    vu_add(pa, half, false),
                );
                air_write_vertex(c, a1, FpuF32::ONE, uvy, color, vu_add(pb, half, false));
                a = a1.wrapping_add(AIR_VERTEX_SIZE);
                nverts = nverts.wrapping_add(2);
                segments = segments.wrapping_add(1);
                let count_now = air_count(c, this) as i64;
                let more = segments < count_now;
                t = t + FpuF32::ONE;
                uvy = uvy + dv;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, AIR_SEGMENT_HEAD);
                }
            }
        }

        air_draw_strip(c, nverts, frame)?;
        air_draw_strip(c, nverts, frame.wrapping_add(AIR_ARRAY_STRIDE))?;
        let gp = c.g[GP][0] as u32;
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let top = rd32(c, gfx.wrapping_add(GS_TOP));
        wr32(c, gfx.wrapping_add(GS_TOP), top.wrapping_sub(GS_RECORD));
        Ok(())
    })
}

// --- PS2VisualEffectsMan_ApplyWorldPainter (0x002f00a0). --------------------------------------

/// `void PS2VisualEffectsMan_ApplyWorldPainter(cache, int index)` (0x2f00a0): on the first use
/// (`gp+0x1238 == 0`) latch the fog values, flag and 4-float colour record; on the first tint
/// use (`gp+0x14ec == 0`) latch the tint/fill/weather values and the NIS/handle flag; on the
/// first glow use (`gp+0x12dc == 0`) latch the light-glow values; then copy the per-index
/// record (surface, camera, fog, tint, fill) into `cache + index*4` at `+0x8c..+0x24c`.
pub fn ps2_visual_effects_man_apply_world_painter(c: &mut Cpu, index: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let applied = rd32(c, gp.wrapping_add(GP_PAINTER_READY)) != 0;
    let cache = rd32(c, gp.wrapping_add(GP_PAINTER_CACHE));

    if !applied {
        let f0 = call_painter_getter(c, WP_GET_FOG08, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_FLAG), 1);
        wr32(c, gp.wrapping_add(GP_PAINTER_FOG08), f0.0);
        let f1 = call_painter_getter(c, WP_GET_FOG10, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_FOG10), f1.0);
        let f2 = call_painter_getter(c, WP_GET_FOG18, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_FOG18), f2.0);
        let f3 = call_painter_getter(c, WP_GET_FOG20, index)?;
        let f4 = call_painter_getter(c, WP_GET_FOG28, index)?;
        let f5 = call_painter_getter(c, WP_GET_FOG30, index)?;
        wr32(c, PAINTER_COLOR_RECORD, F32_ONE);
        wr32(c, PAINTER_COLOR_RECORD + 4, f3.0);
        wr32(c, PAINTER_COLOR_RECORD + 8, f4.0);
        wr32(c, PAINTER_COLOR_RECORD + 0xc, f5.0);
    }

    if rd32(c, gp.wrapping_add(GP_PAINTER_HAVE_TINT)) == 0 {
        let v = call_painter_getter(c, WP_GET_TINT_RED, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_TINT_RED), v.0);
        let v = call_painter_getter(c, WP_GET_TINT_GREEN, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_TINT_GREEN), v.0);
        let v = call_painter_getter(c, WP_GET_TINT_BLUE, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_TINT_BLUE), v.0);
        let v = call_painter_getter(c, WP_GET_FILL_RED, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_FILL_RED), v.0);
        let v = call_painter_getter(c, WP_GET_FILL_GREEN, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_FILL_GREEN), v.0);
        let v = call_painter_getter(c, WP_GET_FILL_BLUE, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_FILL_BLUE), v.0);
        let v = call_painter_getter(c, WP_GET_WEATHER58, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_WEATHER58), v.0);

        let world = rd32(c, gp.wrapping_sub(GP_WORLD));
        let game = rd32(c, world.wrapping_add(0x84));
        let st = c.read_object::<GameModule, _>(game, |g| g.replay);
        let on = if rd32(c, st) == 1 {
            1u32
        } else {
            let ret = call_full(c, PS2_VFX_MAN_IS_HANDLE_NULL, [sx(st), 0, 0, 0, 0, 0, 0, 0])?;
            (ret != 0) as u32
        };
        wr32(c, gp.wrapping_add(GP_PAINTER_TINT_FLAG), on);
    }

    if rd32(c, gp.wrapping_add(GP_PAINTER_WEATHER_FLAG)) == 0 {
        let v = call_painter_getter(c, WP_GET_GLOW08, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_GLOW08), v.0);
        let v = call_painter_getter(c, WP_GET_GLOW10, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_GLOW10), v.0);
        let v = call_painter_getter(c, WP_GET_GLOW18, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_GLOW18), v.0);
        let v = call_painter_getter(c, WP_GET_GLOW20, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_GLOW20), v.0);
        let v = call_painter_getter(c, WP_GET_GLOW28, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_GLOW28), v.0);
        let v = call_painter_getter(c, WP_GET_GLOW30, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_GLOW30), v.0);
        let v = call_painter_getter(c, WP_GET_GLOW38, index)?;
        wr32(c, gp.wrapping_add(GP_PAINTER_GLOW38), v.0);
    }

    let slot = (index as u32).wrapping_shl(2);
    let base = cache.wrapping_add(slot);
    let in_nis = rd32(c, gp.wrapping_add(GP_PAINTER_IN_NIS));
    wr32(c, base.wrapping_add(0x8c), in_nis);
    let f = call_painter_getter(c, WP_GET_SURFACE08, index)?;
    wr32(c, base.wrapping_add(0xac), f.0);
    let f = call_painter_getter(c, WP_GET_CAMERA08, index)?;
    wr32(c, base.wrapping_add(0xcc), f.0);
    let f = call_painter_getter(c, WP_GET_FOG08, index)?;
    wr32(c, base.wrapping_add(0xec), f.0);
    let f = call_painter_getter(c, WP_GET_FOG20, index)?;
    wr32(c, base.wrapping_add(0x10c), f.0);
    let f = call_painter_getter(c, WP_GET_FOG28, index)?;
    wr32(c, base.wrapping_add(0x12c), f.0);
    let f = call_painter_getter(c, WP_GET_FOG30, index)?;
    wr32(c, base.wrapping_add(0x14c), f.0);
    let f = call_painter_getter(c, WP_GET_FOG10, index)?;
    wr32(c, base.wrapping_add(0x16c), f.0);
    let f = call_painter_getter(c, WP_GET_FOG18, index)?;
    wr32(c, base.wrapping_add(0x18c), f.0);
    let f = call_painter_getter(c, WP_GET_TINT_RED, index)?;
    wr32(c, base.wrapping_add(0x1ac), f.0);
    let f = call_painter_getter(c, WP_GET_TINT_GREEN, index)?;
    wr32(c, base.wrapping_add(0x1cc), f.0);
    let f = call_painter_getter(c, WP_GET_TINT_BLUE, index)?;
    wr32(c, base.wrapping_add(0x1ec), f.0);
    let f = call_painter_getter(c, WP_GET_FILL_RED, index)?;
    wr32(c, base.wrapping_add(0x20c), f.0);
    let f = call_painter_getter(c, WP_GET_FILL_GREEN, index)?;
    wr32(c, base.wrapping_add(0x22c), f.0);
    let f = call_painter_getter(c, WP_GET_FILL_BLUE, index)?;
    wr_f(c, base.wrapping_add(0x24c), f);
    Ok(())
}

// --- AIVisualEffectsMan_ctor (0x002f0368). ----------------------------------------------------

/// `void* AIVisualEffectsMan_ctor(AIVisualEffectsMan* this)` (0x2f0368): install vtable
/// `0x487d78` at `+4`, clear `+0`, publish `this` at `gp+0xa90` (low word) and return the
/// whole 64-bit incoming `this`.
pub fn ai_visual_effects_man_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    wr32(c, this, 0);
    wr32(c, this.wrapping_add(4), AI_VFX_MAN_VTABLE);
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_AI_VFX_MAN), this_full);
    this_full
}

// --- PS2AIVisualEffectsMan_Create (0x002f0390). -----------------------------------------------

/// `void* PS2AIVisualEffectsMan_Create()` (0x2f0390): allocate `8` bytes with the named
/// allocator (`0x487b88`) and construct the AI visual-effects manager.
pub fn ps2_ai_visual_effects_man_create(c: &mut Cpu) -> R<u64> {
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [
            AI_VFX_MAN_SIZE as u64,
            AI_VFX_MAN_ALLOC_NAME as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        PS2_AI_VISUAL_EFFECTS_MAN_CTOR,
        [alloc, 0, 0, 0, 0, 0, 0, 0],
    )
}

// --- PS2AIVisualEffectsMan_ctor (0x002f03c8). ------------------------------------------------

/// `PS2AIVisualEffectsMan* PS2AIVisualEffectsMan_ctor(PS2AIVisualEffectsMan* this)`
/// (0x2f03c8): run the base AI constructor, install vtable `0x487d50` at `+4`, allocate the
/// 4-byte avalanche object with the named allocator (`0x487568`), install vtable `0x488648`,
/// run `VfxAvalanche_Init` on it, store it at `+0` and return the whole incoming `this`.
pub fn ps2_ai_visual_effects_man_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        AI_VISUAL_EFFECTS_MAN_CTOR,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(4), PS2_AI_VFX_MAN_VTABLE);
    let obj = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [
            VFX_AVALANCHE_SIZE as u64,
            VFX_AVALANCHE_ALLOC_NAME as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    wr32(c, obj as u32, VFX_AVALANCHE_VTABLE);
    call_full(c, VFX_AVALANCHE_INIT, [obj, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this, obj);
    Ok(this_full)
}

// --- PS2AIVisualEffectsMan_dtor (0x002f0438). -------------------------------------------------

/// `void PS2AIVisualEffectsMan_dtor(this, flags)` (0x2f0438): install vtable `0x487d50`,
/// destroy the owned object at `+0` through its vtable slot at `+8`/`+0xc` with flag 3 when
/// non-null, install the base vtable `0x487d78`, and delete `this` through `0x317e50` when
/// `flags & 1` is set.
pub fn ps2ai_visual_effects_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(4), PS2_AI_VFX_MAN_VTABLE);
    let obj = c.lw(this);
    if obj != 0 {
        let vt = c.lw(obj as u32);
        let delta = c.lh((vt as u32).wrapping_add(8));
        let target = rd32(c, (vt as u32).wrapping_add(0xc));
        let this_arg = sx((obj as u32).wrapping_add(delta as u32));
        let _ = call_full(c, target, [this_arg, 3, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, this.wrapping_add(4), AI_VFX_MAN_VTABLE);
    if (flags_full & 1) != 0 {
        let _ = call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- PS2VisualEffectsMan_Create (0x002f0510). -------------------------------------------------

/// `void* PS2VisualEffectsMan_Create()` (0x2f0510): allocate `0x48` bytes with the named
/// allocator (`0x487ba0`) and construct the PS2 visual-effects manager.
pub fn ps2_visual_effects_man_create(c: &mut Cpu) -> R<u64> {
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [
            VFX_MAN_SIZE as u64,
            VFX_MAN_ALLOC_NAME as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, PS2_VISUAL_EFFECTS_MAN_CTOR, [alloc, 0, 0, 0, 0, 0, 0, 0])
}

// --- WorldPainter weather getters (0x2ee8a0/0x2ee8e8/0x2ee930/0x2ee978). ----------------------

/// `float WorldPainter_GetWeather80(int view)` (0x2ee8a0): weather slot `+0x1d0`.
pub fn world_painter_get_weather80(c: &mut Cpu, view: u32) -> R<FpuF32> {
    weather_float(c, view, 0x1d0)
}

/// `float WorldPainter_GetWeather88(int view)` (0x2ee8e8): weather slot `+0x1d8`.
pub fn world_painter_get_weather88(c: &mut Cpu, view: u32) -> R<FpuF32> {
    weather_float(c, view, 0x1d8)
}

/// `float WorldPainter_GetWeather90(int index)` (0x2ee930): weather slot `+0x1e0`.
pub fn world_painter_get_weather90(c: &mut Cpu, view: u32) -> R<FpuF32> {
    weather_float(c, view, 0x1e0)
}

/// `float WorldPainter_GetWeather98(int index)` (0x2ee978): weather slot `+0x1e8`.
pub fn world_painter_get_weather98(c: &mut Cpu, view: u32) -> R<FpuF32> {
    weather_float(c, view, 0x1e8)
}

// --- Adapters (thin register layer). -----------------------------------------------------------

fn done_f0(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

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

fn a_c_air_streamer_fx_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_air_streamer_fx_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ps2_visual_effects_man_apply_world_painter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_visual_effects_man_apply_world_painter(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ai_visual_effects_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ai_visual_effects_man_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ps2_ai_visual_effects_man_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_ai_visual_effects_man_create(c);
    done_u64(c, ra, r);
}

fn a_ps2_ai_visual_effects_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_ai_visual_effects_man_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ps2ai_visual_effects_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2ai_visual_effects_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ps2_visual_effects_man_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_visual_effects_man_create(c);
    done_u64(c, ra, r);
}

fn a_world_painter_get_weather80(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather80(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather88(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather88(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather90(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather90(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather98(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather98(c, arg(c, 0));
    done_f0(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_f950,
        a_c_air_streamer_fx_render,
        "cAirStreamerFX_Render",
    ),
    (
        0x002f_00a0,
        a_ps2_visual_effects_man_apply_world_painter,
        "PS2VisualEffectsMan_ApplyWorldPainter",
    ),
    (
        0x002f_0368,
        a_ai_visual_effects_man_ctor,
        "AIVisualEffectsMan_ctor",
    ),
    (
        0x002f_0390,
        a_ps2_ai_visual_effects_man_create,
        "PS2AIVisualEffectsMan_Create",
    ),
    (
        0x002f_03c8,
        a_ps2_ai_visual_effects_man_ctor,
        "PS2AIVisualEffectsMan_ctor",
    ),
    (
        0x002f_0438,
        a_ps2ai_visual_effects_man_dtor,
        "PS2AIVisualEffectsMan_dtor",
    ),
    (
        0x002f_0510,
        a_ps2_visual_effects_man_create,
        "PS2VisualEffectsMan_Create",
    ),
    (
        0x002e_e8a0,
        a_world_painter_get_weather80,
        "WorldPainter_GetWeather80",
    ),
    (
        0x002e_e8e8,
        a_world_painter_get_weather88,
        "WorldPainter_GetWeather88",
    ),
    (
        0x002e_e930,
        a_world_painter_get_weather90,
        "WorldPainter_GetWeather90",
    ),
    (
        0x002e_e978,
        a_world_painter_get_weather98,
        "WorldPainter_GetWeather98",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `renderstateman_2`).
    const GATE: u32 = DATA + 0x3f00;
    const MAGIC: u32 = 0x5e27_0028;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_COUNTER: u32 = CFG;
    const CFG_ISNULL: u32 = CFG + 0x08;
    const CFG_ALLOC: u32 = CFG + 0x10;
    const CFG_WEATHER_PTR: u32 = CFG + 0x18;
    const SELF: u32 = FIX + 0x1000;
    const RIDER: u32 = FIX + 0x2000;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_BONE_HIPS: u32 = 0x89c;
    const RIDER_BONE_BOARD: u32 = 0x8a4;
    const RIDER_SPEED: u32 = 0x2ec;
    const MODEL: u32 = FIX + 0x4000;
    const BONES_A: u32 = FIX + 0x5000;
    const BONES_B: u32 = FIX + 0x6000;
    const POINTS: u32 = FIX + 0x8000;
    const GFX: u32 = FIX + 0x1_0000;
    const VT: u32 = FIX + 0x1_2000;
    const GS_REC: u32 = FIX + 0x1_4000;
    const CACHE: u32 = FIX + 0x2_0000;
    const WORLD: u32 = FIX + 0x2_1000;
    const GAME: u32 = FIX + 0x2_1100;
    const ST: u32 = FIX + 0x2_1200;
    const HOLDER: u32 = FIX + 0x2_2000;
    const OBJ: u32 = FIX + 0x2_2100;
    const WVT: u32 = FIX + 0x2_2200;
    const VALUE: u32 = FIX + 0x2_3000;
    const ALLOC: u32 = FIX + 0x2_8000;
    const OBJECT: u32 = FIX + 0x3_0000;

    const WEATHER_TARGET: u32 = 0x002e_f0e8;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm();
        c.bus.write32(GATE, MAGIC);
        r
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

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_weather_target(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_weather_target),
                ssx3_ee::s09::f_002ef0e8__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_WEATHER_PTR);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! float_getter_fake {
        ($name:ident, $addr:literal, $gen:ident $(,)?) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s09::$gen);
                }
                let n = c.bus.read32(CFG + CFG_COUNTER);
                c.bus.write32(CFG + CFG_COUNTER, n.wrapping_add(1));
                let h = fakes::mix(($addr as u64) ^ ((n as u64) << 32) ^ MAGIC as u64);
                c.f[0] = (h as u32) ^ 0x3f80_0000;
                c.g[V0][0] = h;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    float_getter_fake!(fake_get_fog08, 0x002e_e9c0, f_002ee9c0__generated);
    float_getter_fake!(fake_get_fog10, 0x002e_ea08, f_002eea08__generated);
    float_getter_fake!(fake_get_fog18, 0x002e_ea50, f_002eea50__generated);
    float_getter_fake!(fake_get_fog20, 0x002e_ea98, f_002eea98__generated);
    float_getter_fake!(fake_get_fog28, 0x002e_eae0, f_002eeae0__generated);
    float_getter_fake!(fake_get_fog30, 0x002e_eb28, f_002eeb28__generated);
    float_getter_fake!(fake_get_tint_red, 0x002e_eb70, f_002eeb70__generated);
    float_getter_fake!(fake_get_tint_green, 0x002e_ebd0, f_002eebd0__generated);
    float_getter_fake!(fake_get_tint_blue, 0x002e_ec30, f_002eec30__generated);
    float_getter_fake!(fake_get_fill_red, 0x002e_ec90, f_002eec90__generated);
    float_getter_fake!(fake_get_fill_green, 0x002e_ecf0, f_002eecf0__generated);
    float_getter_fake!(fake_get_fill_blue, 0x002e_ed50, f_002eed50__generated);
    float_getter_fake!(fake_get_weather58, 0x002e_e738, f_002ee738__generated);
    float_getter_fake!(fake_get_glow08, 0x002e_edb0, f_002eedb0__generated);
    float_getter_fake!(fake_get_glow10, 0x002e_edf8, f_002eedf8__generated);
    float_getter_fake!(fake_get_glow18, 0x002e_ee40, f_002eee40__generated);
    float_getter_fake!(fake_get_glow20, 0x002e_ee88, f_002eee88__generated);
    float_getter_fake!(fake_get_glow28, 0x002e_eed0, f_002eeed0__generated);
    float_getter_fake!(fake_get_glow30, 0x002e_ef18, f_002eef18__generated);
    float_getter_fake!(fake_get_glow38, 0x002e_ef60, f_002eef60__generated);
    float_getter_fake!(fake_get_surface08, 0x002e_f038, f_002ef038__generated);
    float_getter_fake!(fake_get_camera08, 0x002e_e3b8, f_002ee3b8__generated);

    fn fake_is_handle_null(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_handle_null),
                ssx3_ee::s09::f_002f7be0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_ISNULL);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_named),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ai_base_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ai_base_ctor),
                ssx3_ee::s09::f_002f0368__generated,
            );
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ai_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ai_ctor),
                ssx3_ee::s09::f_002f03c8__generated,
            );
        }
        c.g[V0][0] = c.g[A0][0] ^ 0xa5a5_5a5a_0000_0000;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_vfx_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_vfx_ctor),
                ssx3_ee::s09::f_002f0548__generated,
            );
        }
        c.g[V0][0] = c.g[A0][0] ^ 0x5a5a_a5a5_0000_0000;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_avalanche_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_avalanche_init),
                ssx3_ee::s09::f_002d6410__generated,
            );
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_builtin_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = c.g[A0][0] ^ 0x1111_0000_0000_0000;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! hook_slot {
        ($fake:ident, $shard:ident, $slot:ident) => {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                $fake,
                prev_cell($fake),
            );
        };
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook_slot!(fake_weather_target, s09, OVERRIDE_002EF0E8);
            hook_slot!(fake_get_fog08, s09, OVERRIDE_002EE9C0);
            hook_slot!(fake_get_fog10, s09, OVERRIDE_002EEA08);
            hook_slot!(fake_get_fog18, s09, OVERRIDE_002EEA50);
            hook_slot!(fake_get_fog20, s09, OVERRIDE_002EEA98);
            hook_slot!(fake_get_fog28, s09, OVERRIDE_002EEAE0);
            hook_slot!(fake_get_fog30, s09, OVERRIDE_002EEB28);
            hook_slot!(fake_get_tint_red, s09, OVERRIDE_002EEB70);
            hook_slot!(fake_get_tint_green, s09, OVERRIDE_002EEBD0);
            hook_slot!(fake_get_tint_blue, s09, OVERRIDE_002EEC30);
            hook_slot!(fake_get_fill_red, s09, OVERRIDE_002EEC90);
            hook_slot!(fake_get_fill_green, s09, OVERRIDE_002EECF0);
            hook_slot!(fake_get_fill_blue, s09, OVERRIDE_002EED50);
            hook_slot!(fake_get_weather58, s09, OVERRIDE_002EE738);
            hook_slot!(fake_get_glow08, s09, OVERRIDE_002EEDB0);
            hook_slot!(fake_get_glow10, s09, OVERRIDE_002EEDF8);
            hook_slot!(fake_get_glow18, s09, OVERRIDE_002EEE40);
            hook_slot!(fake_get_glow20, s09, OVERRIDE_002EEE88);
            hook_slot!(fake_get_glow28, s09, OVERRIDE_002EEED0);
            hook_slot!(fake_get_glow30, s09, OVERRIDE_002EEF18);
            hook_slot!(fake_get_glow38, s09, OVERRIDE_002EEF60);
            hook_slot!(fake_get_surface08, s09, OVERRIDE_002EF038);
            hook_slot!(fake_get_camera08, s09, OVERRIDE_002EE3B8);
            hook_slot!(fake_is_handle_null, s09, OVERRIDE_002F7BE0);
            hook_slot!(fake_alloc_named, s10, OVERRIDE_00317D70);
            hook_slot!(fake_ai_base_ctor, s09, OVERRIDE_002F0368);
            hook_slot!(fake_ai_ctor, s09, OVERRIDE_002F03C8);
            hook_slot!(fake_vfx_ctor, s09, OVERRIDE_002F0548);
            hook_slot!(fake_avalanche_init, s09, OVERRIDE_002D6410);
            hook_slot!(fake_builtin_delete, s10, OVERRIDE_00317E50);
        });
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident $(,)?) => {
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

    // --- cAirStreamerFX_Render. ---------------------------------------------------------------
    // Branches: count < 2 (0, 1, -1, INT_MIN) early return; count 2/3/6/10; head 0, 1, 3, 24,
    // -1 and random 0..29; glow flag 0 and 1; rider speed <= 0, > 0 and edge bit patterns;
    // textured/flat GS state (bit edit and texture halves); len 0, 1, 2, 5, 30, -1 (zero and
    // nonzero reciprocal denominators); colour alpha clamp (negative and nonnegative); signed
    // head wrap; both draw-strip calls. The vertex arrays below the skipped stack window compare
    // exact bytes; the compiler's empty loops deliver no events at 60 Hz.

    fn render_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x002e_f950);
        fill(c, &mut r, SELF, 0x40 / 4);
        fill(c, &mut r, RIDER, 0x900 / 4);
        fill(c, &mut r, MODEL, 0x40 / 4);
        fill(c, &mut r, BONES_A, 0x200 / 4);
        fill(c, &mut r, BONES_B, 0x200 / 4);
        fill(c, &mut r, POINTS, 0x800 / 4);
        fill(c, &mut r, GFX, 0x1200 / 4);
        fill(c, &mut r, VT, 0x280 / 4);
        fill(c, &mut r, GS_REC, 0x40 / 4);
        fill(c, &mut r, GS_DEFAULT, GS_RECORD / 4);
        let top = GS_REC.wrapping_add(GS_RECORD * (seed % 3));
        wr32(c, GFX.wrapping_add(GS_TOP), top);
        wr32(c, GFX.wrapping_add(GS_TEXTURED_TEX), r.next_u32());
        wr32(c, GFX.wrapping_add(GS_FLAT_TEX), r.next_u32());
        wr32(c, GFX.wrapping_add(GS_VTABLE), VT);
        let delta = match seed % 6 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        };
        c.bus.write16(VT.wrapping_add(GS_DRAW_SLOT), delta as u16);
        wr32(
            c,
            VT.wrapping_add(GS_DRAW_SLOT).wrapping_add(4),
            fakes::FAKE,
        );
        wr32(c, GAME_GP.wrapping_sub(GP_GFX), GFX);
        let alpha = match seed % 4 {
            0 => 0x3e99_999au32,
            1 => r.edge_f32(),
            2 => 0,
            _ => r.next_u32(),
        };
        wr32(c, GAME_GP.wrapping_sub(GP_AIR_ALPHA), alpha);
        let scale = match seed % 4 {
            0 => 0x3f33_3333u32,
            1 => r.edge_f32(),
            2 => 0x3f80_0000,
            _ => r.next_u32(),
        };
        wr32(c, GAME_GP.wrapping_sub(GP_AIR_SCALE), scale);

        wr32(c, SELF.wrapping_add(AIR_RIDER), RIDER);
        wr32(c, SELF.wrapping_add(AIR_POINTS), POINTS);
        let head = match seed % 6 {
            0 => 0u32,
            1 => 1,
            2 => 3,
            3 => 24,
            4 => 0xffff_ffff,
            _ => r.next_u32() % 30,
        };
        wr32(c, SELF.wrapping_add(AIR_HEAD), head);
        let count = [0u32, 1, 2, 3, 6, 10, 0xffff_ffff, 0x8000_0000][((seed / 2) % 8) as usize];
        wr32(c, SELF.wrapping_add(AIR_COUNT), count);
        let start = match seed % 4 {
            0 => 0u32,
            1 => 0.25f32.to_bits(),
            2 => 1.5f32.to_bits(),
            _ => r.edge_f32(),
        };
        wr32(c, SELF.wrapping_add(AIR_START), start);
        let len = [0u32, 1, 2, 5, 30, 0xffff_ffff][((seed / 3) % 6) as usize];
        wr32(c, SELF.wrapping_add(AIR_LEN), len);

        wr32(c, RIDER.wrapping_add(RIDER_MODEL), MODEL);
        wr32(c, RIDER.wrapping_add(RIDER_BONE_HIPS), r.next_u32() % 4);
        wr32(c, RIDER.wrapping_add(RIDER_BONE_BOARD), r.next_u32() % 4);
        let speed = match seed % 5 {
            0 => 0u32,
            1 => 1.0f32.to_bits(),
            2 => (-1.0f32).to_bits(),
            3 => r.edge_f32(),
            _ => 0x7fff_ffff,
        };
        wr32(c, RIDER.wrapping_add(RIDER_SPEED), speed);
        wr32(c, MODEL.wrapping_add(MODEL_SKEL), BONES_A);
        wr32(c, MODEL.wrapping_add(MODEL_SKEL_SCALED), BONES_B);
        c.note_block(BONES_A, 0x200);
        c.note_block(BONES_B, 0x200);
        wr32(
            c,
            GAME_GP.wrapping_add(GP_GLOW_ENABLE),
            ((seed / 2) % 3 == 0) as u32,
        );
        let k = match seed % 3 {
            0 => 0.5f32.to_bits(),
            1 => (-0.25f32).to_bits(),
            _ => r.edge_f32(),
        };
        wr32(c, GAME_GP.wrapping_add(GP_GLOW_K), k);
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | SELF as u64;
    }

    pair_void!(
        old_air_render,
        new_air_render,
        ssx3_ee::s09::f_002ef950__generated,
        a_c_air_streamer_fx_render
    );

    #[test]
    fn c_air_streamer_fx_render_boundary() {
        fakes::boundary(old_air_render, new_air_render, 96, &|c, seed| {
            render_setup(c, seed);
        });
    }

    // --- PS2VisualEffectsMan_ApplyWorldPainter. ------------------------------------------------
    // Branches: ready flag 0/nonzero (latches fog and the colour record or skips); tint flag
    // 0/nonzero (latches six tint/fill values, weather58, and the handle flag or skips); weather
    // flag 0/nonzero (latches seven light-glow values or skips); handle path *st == 1, *st != 1
    // with IsHandleNull returning 0, low-only nonzero and high-only nonzero; full 64-bit index
    // high bits and low index 0..3 and 0xffff_ffff; every painter getter result is distinct per
    // call index. No unreached branches.

    fn apply_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x002f00a0);
        let gp = GAME_GP;
        fill(c, &mut r, CACHE, 0x400 / 4);
        wr32(
            c,
            gp.wrapping_add(GP_PAINTER_READY),
            ((seed & 1) as u32) * 0x8000_0000,
        );
        wr32(c, gp.wrapping_add(GP_PAINTER_CACHE), CACHE);
        let have_tint = (seed >> 1) & 1;
        wr32(
            c,
            gp.wrapping_add(GP_PAINTER_HAVE_TINT),
            if have_tint == 0 { 0 } else { 0x8000_0000 },
        );
        wr32(c, gp.wrapping_add(GP_PAINTER_WEATHER_FLAG), (seed >> 2) & 1);
        wr32(c, gp.wrapping_add(GP_PAINTER_IN_NIS), r.next_u32());
        fill(c, &mut r, PAINTER_COLOR_RECORD, 4);
        for off in [
            0x1244u32, 0x1248, 0x123c, 0x1240, 0x14f4, 0x14f8, 0x14fc, 0x1500, 0x1504, 0x1508,
            0x151c, 0x1524, 0x12e4, 0x12e8, 0x12ec, 0x12f0, 0x12f4, 0x1300, 0x1304,
        ] {
            wr32(c, gp.wrapping_add(off), r.next_u32());
        }
        wr32(c, gp.wrapping_sub(GP_WORLD), WORLD);
        wr32(c, WORLD.wrapping_add(0x84), GAME);
        wr32(c, GAME.wrapping_add(0x28), ST);
        match (seed >> 3) % 4 {
            0 => wr32(c, ST, 1),
            1 => {
                wr32(c, ST, 0);
                c.bus.write64(CFG + CFG_ISNULL, 0);
            }
            2 => {
                wr32(c, ST, 0);
                c.bus.write64(CFG + CFG_ISNULL, 1);
            }
            _ => {
                wr32(c, ST, r.next_u32() | 2);
                c.bus.write64(CFG + CFG_ISNULL, 0x1_0000_0000u64);
            }
        }
        wr32(c, CFG + CFG_COUNTER, r.next_u32());
        let idx_low = [0u32, 1, 2, 3, 0xffff_ffff][((seed / 16) % 5) as usize];
        let high = match seed % 4 {
            0 => 0u64,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(&mut r) & 0xffff_ffff_0000_0000,
        };
        c.g[A1][0] = high | idx_low as u64;
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | CACHE as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    pair_void!(
        old_apply_painter,
        new_apply_painter,
        ssx3_ee::s09::f_002f00a0__generated,
        a_ps2_visual_effects_man_apply_world_painter
    );

    #[test]
    fn ps2_visual_effects_man_apply_world_painter_boundary() {
        fakes::boundary(old_apply_painter, new_apply_painter, 128, &|c, seed| {
            apply_setup(c, seed);
        });
    }

    // --- AIVisualEffectsMan_ctor. --------------------------------------------------------------
    // Leaf (`boundary_mapped` with `kernel_map` and no skipped ranges). Branches: none; the low
    // word of `this` addresses the two stores and `gp+0xa90`, while the whole 64-bit incoming
    // value is returned.

    pair_u64!(
        old_ai_ctor,
        new_ai_ctor,
        ssx3_ee::s09::f_002f0368__generated,
        a_ai_visual_effects_man_ctor
    );

    #[test]
    fn ai_visual_effects_man_ctor_boundary() {
        fakes::boundary_mapped(
            old_ai_ctor,
            new_ai_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f0368);
                fill(c, &mut r, SELF, 0x10 / 4);
                wr32(c, GAME_GP.wrapping_add(GP_AI_VFX_MAN), r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2AIVisualEffectsMan_Create. ---------------------------------------------------------
    // Straight line: `EA_MemAllocNamed(8, 0x487b88, 0, 0)` then the AI constructor with the
    // whole 64-bit allocation answer; the constructor's whole answer is returned. High bits in
    // the allocation pointer exercise whole-lane forwarding and return.

    pair_u64!(
        old_ai_create,
        new_ai_create,
        ssx3_ee::s09::f_002f0390__generated,
        a_ps2_ai_visual_effects_man_create
    );

    #[test]
    fn ps2_ai_visual_effects_man_create_boundary() {
        fakes::boundary(old_ai_create, new_ai_create, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f0390);
            let alloc = high_bits(&mut r, seed) | ALLOC as u64;
            c.bus.write64(CFG + CFG_ALLOC, alloc);
            fill(c, &mut r, ALLOC, 0x100 / 4);
        });
    }

    // --- PS2AIVisualEffectsMan_ctor. -----------------------------------------------------------
    // Straight line: base AI constructor with whole `this`, vtable store, named allocation of 4
    // bytes with name 0x487568, avalanche vtable store, init call with the whole allocation
    // pointer, owned pointer store at +0 and whole-`this` return. High bits in `this` and the
    // allocation pointer exercise the address low-word/whole-lane rules.

    pair_u64!(
        old_ai_ctor_ps2,
        new_ai_ctor_ps2,
        ssx3_ee::s09::f_002f03c8__generated,
        a_ps2_ai_visual_effects_man_ctor
    );

    #[test]
    fn ps2_ai_visual_effects_man_ctor_boundary() {
        fakes::boundary(old_ai_ctor_ps2, new_ai_ctor_ps2, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f03c8);
            fill(c, &mut r, SELF, 0x10 / 4);
            fill(c, &mut r, OBJECT, 0x20 / 4);
            let alloc = high_bits(&mut r, seed / 2) | OBJECT as u64;
            c.bus.write64(CFG + CFG_ALLOC, alloc);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- PS2AIVisualEffectsMan_dtor. -----------------------------------------------------------
    // Branches: owned pointer at +0 zero and nonzero; virtual this-delta values (0, +/-, extreme);
    // delete flag bit 0 clear and set (including high-only bits); full 64-bit `this` and flags.

    pair_void!(
        old_ai_dtor,
        new_ai_dtor,
        ssx3_ee::s09::f_002f0438__generated,
        a_ps2ai_visual_effects_man_dtor
    );

    #[test]
    fn ps2ai_visual_effects_man_dtor_boundary() {
        fakes::boundary(old_ai_dtor, new_ai_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f0438);
            fill(c, &mut r, SELF, 0x10 / 4);
            fill(c, &mut r, OBJECT, 0x10 / 4);
            fill(c, &mut r, WVT, 0x20 / 4);
            wr32(c, OBJECT, WVT);
            let delta = match seed % 6 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            c.bus.write16(WVT.wrapping_add(8), delta as u16);
            wr32(c, WVT.wrapping_add(0xc), fakes::FAKE);
            if seed % 3 == 0 {
                wr32(c, SELF, 0);
            } else {
                wr32(c, SELF, OBJECT);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = match seed % 6 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 1u64 << 32,
                _ => (1u64 << 40) | 1,
            };
        });
    }

    // --- PS2VisualEffectsMan_Create. -----------------------------------------------------------
    // Straight line: `EA_MemAllocNamed(0x48, 0x487ba0, 0, 0)` then the PS2 manager constructor
    // with the whole allocation answer; the constructor's whole answer is returned.

    pair_u64!(
        old_vfx_create,
        new_vfx_create,
        ssx3_ee::s09::f_002f0510__generated,
        a_ps2_visual_effects_man_create
    );

    #[test]
    fn ps2_visual_effects_man_create_boundary() {
        fakes::boundary(old_vfx_create, new_vfx_create, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f0510);
            let alloc = high_bits(&mut r, seed) | ALLOC as u64;
            c.bus.write64(CFG + CFG_ALLOC, alloc);
            fill(c, &mut r, ALLOC, 0x100 / 4);
        });
    }

    // --- WorldPainter weather getters. ---------------------------------------------------------
    // Branches: none; views 0..3 and -1 (wrapped table index), signed slot deltas (0, +/-
    // extremes/random), the pointer loaded from the returned pointer (0, +-1, edge/random),
    // and the whole 64-bit returned pointer truncated to its low word for `lwc1`. No unreached
    // branches.

    fn weather_setup(c: &mut Cpu, seed: u32, entry: u32, slot: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, HOLDER, 0x10 / 4);
        fill(c, &mut r, OBJ, 0x10 / 4);
        fill(c, &mut r, WVT, 0x240 / 4);
        fill(c, &mut r, VALUE, 0x10 / 4);
        let index = [0u32, 1, 2, 3, 0xffff_ffff][(seed % 5) as usize];
        c.g[A0][0] = high_bits(&mut r, seed) | index as u64;
        let e = WP_TABLE.wrapping_add(index.wrapping_mul(WP_STRIDE));
        wr32(c, e.wrapping_add(WP_WEATHER_HOLDER), HOLDER);
        wr32(c, HOLDER, OBJ);
        wr32(c, OBJ.wrapping_add(WP_OBJ_VTABLE), WVT);
        let delta = match seed % 6 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        };
        c.bus.write16(WVT.wrapping_add(slot), delta as u16);
        wr32(c, WVT.wrapping_add(slot).wrapping_add(4), WEATHER_TARGET);
        let word = match seed % 5 {
            0 => 0,
            1 => 0x3f80_0000,
            2 => 0xbf80_0000,
            3 => r.edge_f32(),
            _ => r.next_u32(),
        };
        wr32(c, VALUE, word);
        c.bus.write64(
            CFG + CFG_WEATHER_PTR,
            high_bits(&mut r, seed / 2) | VALUE as u64,
        );
    }

    pair_f0!(
        old_weather80,
        new_weather80,
        ssx3_ee::s09::f_002ee8a0__generated,
        a_world_painter_get_weather80
    );

    #[test]
    fn world_painter_get_weather80_boundary() {
        fakes::boundary(old_weather80, new_weather80, 32, &|c, seed| {
            weather_setup(c, seed, 0x002e_e8a0, 0x1d0);
        });
    }

    pair_f0!(
        old_weather88,
        new_weather88,
        ssx3_ee::s09::f_002ee8e8__generated,
        a_world_painter_get_weather88
    );

    #[test]
    fn world_painter_get_weather88_boundary() {
        fakes::boundary(old_weather88, new_weather88, 32, &|c, seed| {
            weather_setup(c, seed, 0x002e_e8e8, 0x1d8);
        });
    }

    pair_f0!(
        old_weather90,
        new_weather90,
        ssx3_ee::s09::f_002ee930__generated,
        a_world_painter_get_weather90
    );

    #[test]
    fn world_painter_get_weather90_boundary() {
        fakes::boundary(old_weather90, new_weather90, 32, &|c, seed| {
            weather_setup(c, seed, 0x002e_e930, 0x1e0);
        });
    }

    pair_f0!(
        old_weather98,
        new_weather98,
        ssx3_ee::s09::f_002ee978__generated,
        a_world_painter_get_weather98
    );

    #[test]
    fn world_painter_get_weather98_boundary() {
        fakes::boundary(old_weather98, new_weather98, 32, &|c, seed| {
            weather_setup(c, seed, 0x002e_e978, 0x1e8);
        });
    }
}
