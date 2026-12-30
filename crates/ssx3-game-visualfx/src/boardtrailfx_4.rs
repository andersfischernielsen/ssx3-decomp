//! `boardtrailfx_4` (visualfx), native (`docs/plans/single-loop.md`, cluster n27,
//! list `list-n27-visualfx-boardtrailfx-4`): the rider power-up trail renderer and the
//! transition-effect constructors / fades / wipes.
//!
//! The rider trail, the graphics manager's GS state stack and the transition effects stay in
//! guest RAM at their real layouts, reached through the named offsets below. Calls into code
//! that is still register-level (`TransitionEffect_ctor`, `TransitionEffect_DrawRect`, `BXrand`
//! and the graphics manager's draw virtual) go through `gcall` by address with the arguments
//! the original passes, so the call logs match the generated bodies'.
//!
//! Floats: `TransitionWipe_Draw` (screen quad math), the trail section `v` coordinate and the
//! constructor duration scaling go through [`FpuF32`] (the PS2 scalar float model, including
//! truncating conversions and the `c.lt.s` total order); all other values are raw words.
//!
//! Lent buffers (`scratch::lend`, written by typed code and read through pointers by one legacy
//! call each): `TransitionEffect_DrawFade` fills a `0x30`-byte colour/pos/rect buffer for
//! `TransitionEffect_DrawRect`; `TransitionWipe_Draw` fills a `0x20`-byte pos/rect buffer for
//! it; `RiderBase_RenderPowerUpTrail` fills the four 7-vertex `0x150`-byte strips, each strip
//! passed to one draw call. The trail section points, head
//! points and colour bytes are read from the rider object before being written to the scratch
//! frame.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the buffers above), VU0/FPU register leftovers, incidental `v0` leftovers of void functions,
//! the compiler's empty 4x7 vertex-constructor loops, the trail stack copies of counts/colour
//! scalars (kept in Rust values), and event delivery inside those empty loops. Event checks are
//! kept at the section and draw loop back edges. Kernel services: none.

use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::read_trick_boost_fx;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Rider power-up trail layout. --------------------------------------------------------------

#[cfg(test)]
const TRAIL_COUNT: u32 = 0x0c;
#[cfg(test)]
const TRAIL_FIRST: u32 = 0x10;
const TRAIL_SECTION_POINTS: u32 = 0x20;
const TRAIL_SECTION_STRIDE: u32 = 0x40;

/// Old stack frame of the trail render: four strips of seven `0x30`-byte vertices, then counts
/// at `+0x540` and colour scalars at `+0x550`.
/// The four lent strips (the draw slot reads each through its address).
const TRAIL_LENT: u32 = TRAIL_STRIP_COUNT as u32 * TRAIL_STRIP_SIZE;
const TRAIL_VERTEX_SIZE: u32 = 0x30;
const TRAIL_STRIP_SIZE: u32 = 0x150;
const TRAIL_STRIP_COUNT: usize = 4;
const TRAIL_VERTEX_POINT: u32 = 0x20;
const TRAIL_VERTEX_V: u32 = 0x04;
const TRAIL_VERTEX_LEVEL: u32 = 0x08;
const TRAIL_VERTEX_ONE: u32 = 0x00;
const TRAIL_VERTEX_RGBA: u32 = 0x10;

/// Colour words of the head (RGB 255, alpha 128) and of the body (RGB 127, alpha 64), after the
/// PS2 `cvt.w.s` of `1.0 * 255 / 1.0 * 128` and `0.5 * 255 / 0.5 * 128`.
const HEAD_R: u32 = 0xff;
const HEAD_G: u32 = 0xff;
const HEAD_B: u32 = 0xff;
const HEAD_A: u32 = 0x80;
const BODY_RGBA: [u32; 4] = [0x7f, 0x7f, 0x7f, 0x40];
const F32_ONE: u32 = 0x3f80_0000;
const F32_HALF: u32 = 0x3f00_0000;
const F32_640: u32 = 0x4420_0000;
const F32_480: u32 = 0x43f0_0000;
const F32_NEG_480: u32 = 0xc3f0_0000;

// --- Graphics manager / GS state stack. --------------------------------------------------------

/// `gfx = *(gp - 0x854)` (`D_004A289C`).
const GP_GFX: u32 = 0x854;
/// `gfx + GS_TOP`: pointer to the top GS state record.
const GS_TOP: u32 = 0xe84;
/// `gfx + 0x1048`: the trail texture word.
const GS_TEXTURE: u32 = 0x1048;
/// `gfx + 0x10d8`: the manager vtable; slot `0x238` is
/// `{i16 delta; i16; void (*fn)(this, count, verts, flags)}`.
const GFX_VTABLE: u32 = 0x10d8;
const DRAW_SLOT: u32 = 0x238;
const SLOT_FN: u32 = 4;
/// Size of one GS state record and the default record (`0x500000 + 0x1420`).
const GS_RECORD: u32 = 0x14;
const GS_DEFAULT: u32 = 0x0050_1420;

// --- Transition effect layout and screen-texture globals. --------------------------------------

const EFFECT_COLOR: u32 = 4;
const EFFECT_DX: u32 = 0x14;
const EFFECT_DY: u32 = 0x18;
/// `sx(0x490000 - 0x7f60)` / `sx(0x490000 - 0x7f80)`.
const WIPE_VTABLE: u32 = 0x0048_80a0;
const CIRCLE_VTABLE: u32 = 0x0048_8080;

/// Screen texture window globals `D_004A3B30..D_004A3B44` relative to `gp`.
const GP_UV_X: u32 = 0xa40;
const GP_UV_X1: u32 = 0xa44;
const GP_UV_W: u32 = 0xa48;
const GP_UV_Y: u32 = 0xa4c;
const GP_UV_Y1: u32 = 0xa50;
const GP_UV_H: u32 = 0xa54;
/// `.lit4` reciprocals `gp - 0x39a4 .. gp - 0x3998`.
const GP_INV_W_0: u32 = 0x39a4;
const GP_INV_W_1: u32 = 0x39a0;
const GP_INV_H_0: u32 = 0x399c;
const GP_INV_H_1: u32 = 0x3998;
/// Duration scales `gp - 0x3994` / `gp - 0x3990`.
const GP_DUR_X: u32 = 0x3994;
const GP_DUR_Y: u32 = 0x3990;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn copy_bytes(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    for i in 0..len {
        let b = c.bus.read8(src.wrapping_add(i));
        c.bus.write8(dst.wrapping_add(i), b);
    }
}

/// Read a quadword as `lq` does (16-byte aligned memory access with the low four address bits
/// ignored).
#[inline]
fn rdq(c: &mut Cpu, a: u32) -> u128 {
    c.bus.read128(a)
}

/// Store a quadword as `sq` does.
#[inline]
fn wrq(c: &mut Cpu, a: u32, q: u128) {
    c.bus.write128(a, q);
}

/// One bit-field edit of the top GS record: re-read `top = gfx->gs_top`, then
/// `top[off] = (top[off] & keep) | set`.
fn gs_field(c: &mut Cpu, gfx: u32, off: u32, keep: u32, set: u32) {
    let top = rd32(c, gfx.wrapping_add(GS_TOP));
    let v = (rd32(c, top.wrapping_add(off)) & keep) | set;
    wr32(c, top.wrapping_add(off), v);
}

/// One body vertex appended to `strip`: count `strip`, bump it, write colour, `v` coordinate,
/// level word, the section point quad, and the `one` flag word.
fn trail_body_vertex(
    c: &mut Cpu,
    frame: u32,
    counts: &mut [u32; TRAIL_STRIP_COUNT],
    strip: usize,
    point: u128,
    one: bool,
    vcoord: FpuF32,
) {
    let offset = counts[strip].wrapping_mul(TRAIL_VERTEX_SIZE);
    counts[strip] = counts[strip].wrapping_add(1);
    let v = frame
        .wrapping_add(strip as u32 * TRAIL_STRIP_SIZE)
        .wrapping_add(offset);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA), BODY_RGBA[0]);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA + 4), BODY_RGBA[1]);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA + 8), BODY_RGBA[2]);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA + 12), BODY_RGBA[3]);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_LEVEL), F32_ONE);
    let q = point;
    wr32(c, v.wrapping_add(TRAIL_VERTEX_V), vcoord.0);
    wrq(c, v.wrapping_add(TRAIL_VERTEX_POINT), q);
    wr32(
        c,
        v.wrapping_add(TRAIL_VERTEX_ONE),
        if one { F32_ONE } else { 0 },
    );
}

/// One head vertex: RGB 255, alpha 128, `v = 1.0`, level `0.5`, the head point quad and the
/// `0.5` word at `+0`.
fn trail_head_vertex(c: &mut Cpu, v: u32, point: u128) {
    wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA), HEAD_R);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA + 4), HEAD_G);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA + 8), HEAD_B);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA + 12), HEAD_A);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_V), 0);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_LEVEL), F32_ONE);
    wrq(c, v.wrapping_add(TRAIL_VERTEX_POINT), point);
    wr32(c, v.wrapping_add(TRAIL_VERTEX_ONE), F32_HALF);
}

/// The section count (`lw`: sign-extended to the register).
fn trail_count(c: &mut Cpu, this: u32) -> u64 {
    read_trick_boost_fx(c, this, |x| x.num_active_blur_buffers) as i64 as u64
}

/// A quad of floats as the 128 bits `lq` reads.
fn quad_bits(q: [f32; 4]) -> u128 {
    q.iter()
        .enumerate()
        .fold(0, |acc, (i, f)| acc | (u128::from(f.to_bits()) << (32 * i)))
}

/// Point `k` of ring slot `slot`; a slot outside the three-slot buffer (a negative remainder)
/// reads the raw bytes past the part, as the old body did.
fn section_point(c: &mut Cpu, this: u32, slot: u32, k: u32) -> u128 {
    if slot < 3 {
        read_trick_boost_fx(c, this, |x| {
            quad_bits(x.position_buffer[slot as usize][k as usize])
        })
    } else {
        let section = this.wrapping_add(slot.wrapping_mul(TRAIL_SECTION_STRIDE));
        rdq(c, section.wrapping_add(TRAIL_SECTION_POINTS + k * 0x10))
    }
}

// --- RiderBase_RenderPowerUpTrail (0x002eb198). -----------------------------------------------

/// `void RiderBase_RenderPowerUpTrail(RiderBase* self)` (0x002eb198): with at least two trail
/// sections, push a GS state (texture `gfx+0x1048`, alpha-blend bits) and build four 7-vertex
/// strips of the trail cross-section (head points `+0xe0`/`+0xf0`, then each section ring slot
/// `(first + i) % 3` with `v = 1 - i/(n-1)`) into the stack frame, draw all four strips through
/// the graphics manager's slot `0x238`, and pop the state.
pub fn rider_base_render_power_up_trail(c: &mut Cpu, this: u32) -> R<()> {
    let count = trail_count(c, this);
    if (count as i64) < 2 {
        return Ok(());
    }
    lend(c, TRAIL_LENT, |c, frame| -> R<()> {
        let gp = c.g[GP][0] as u32;
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let old_top = rd32(c, gfx.wrapping_add(GS_TOP));
        // Push: copy the current record up one slot, advance GS_TOP, then load the default.
        copy_bytes(c, old_top, old_top.wrapping_add(GS_RECORD), GS_RECORD);
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let new_top = old_top.wrapping_add(GS_RECORD);
        wr32(c, gfx.wrapping_add(GS_TOP), new_top);
        let new_top = rd32(c, gfx.wrapping_add(GS_TOP));
        copy_bytes(c, GS_DEFAULT, new_top, GS_RECORD);
        // Texture word into the low halfword at +0x10, then the state bit fields.
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let top = rd32(c, gfx.wrapping_add(GS_TOP));
        let tex = rd32(c, gfx.wrapping_add(GS_TEXTURE));
        c.sh(top.wrapping_add(0x10), tex as u64);
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        gs_field(c, gfx, 0, 0xffff_ffff, 0xc);
        gs_field(c, gfx, 4, 0xfe7f_ffff, 0);
        gs_field(c, gfx, 4, 0xffcf_ffff, 0);
        gs_field(c, gfx, 4, 0xfff0_0fff, 0x1_4000);
        gs_field(c, gfx, 4, 0xffff_fffc, 2);
        gs_field(c, gfx, 8, 0xe000_03ff, 0);
        gs_field(c, gfx, 8, 0xffff_fc1f, 0xe0);
        gs_field(c, gfx, 4, 0xffff_ff83, 0x1c);
        gs_field(c, gfx, 4, 0xffbf_ffff, 0x40_0000);

        let mut counts = [0u32; TRAIL_STRIP_COUNT];
        // Head vertices: strip 1 gets HEAD_B, strip 3 gets HEAD_A.
        let (head_a, head_b) = read_trick_boost_fx(c, this, |x| {
            (
                quad_bits(x.connect_vert_left),
                quad_bits(x.connect_vert_right),
            )
        });
        let v1 = frame.wrapping_add(TRAIL_STRIP_SIZE);
        counts[1] = 1;
        trail_head_vertex(c, v1, head_b);
        let v3 = frame.wrapping_add(3 * TRAIL_STRIP_SIZE);
        counts[3] = 1;
        trail_head_vertex(c, v3, head_a);

        let mut n = count;
        let mut i: u32 = 0;
        if (n as i64) > 0 {
            loop {
                let first = read_trick_boost_fx(c, this, |x| x.current_blur_buffer) as u32;
                let slot = ((first.wrapping_add(i) as i32) % 3) as u32;
                let point = |c: &mut Cpu, k: u32| section_point(c, this, slot, k);
                let i_f = FpuF32::from_i32(i as i32);
                let denom = FpuF32::from_i32((n as u32).wrapping_sub(1) as i32);
                let vcoord = FpuF32::ONE - i_f.div(denom);

                // Strip 0's first vertex of the section, with the alpha 0x7f/colour 127.
                let offset = counts[0].wrapping_mul(TRAIL_VERTEX_SIZE);
                counts[0] = counts[0].wrapping_add(1);
                let v = frame.wrapping_add(offset);
                wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA), 0x7f);
                wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA + 4), BODY_RGBA[1]);
                wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA + 8), BODY_RGBA[2]);
                wr32(c, v.wrapping_add(TRAIL_VERTEX_RGBA + 12), BODY_RGBA[3]);
                wr32(c, v.wrapping_add(TRAIL_VERTEX_LEVEL), F32_ONE);
                wr32(c, v.wrapping_add(TRAIL_VERTEX_V), vcoord.0);
                let q0 = point(c, 0);
                wrq(c, v.wrapping_add(TRAIL_VERTEX_POINT), q0);
                wr32(c, v.wrapping_add(TRAIL_VERTEX_ONE), 0);

                let p = point(c, 1);

                trail_body_vertex(c, frame, &mut counts, 0, p, true, vcoord);
                let p = point(c, 1);
                trail_body_vertex(c, frame, &mut counts, 1, p, true, vcoord);
                let p = point(c, 2);
                trail_body_vertex(c, frame, &mut counts, 1, p, false, vcoord);
                let p = point(c, 2);
                trail_body_vertex(c, frame, &mut counts, 2, p, false, vcoord);
                let p = point(c, 3);
                trail_body_vertex(c, frame, &mut counts, 2, p, true, vcoord);
                let p = point(c, 3);
                trail_body_vertex(c, frame, &mut counts, 3, p, true, vcoord);
                let next_n = trail_count(c, this);
                let next_i = i.wrapping_add(1);
                let cont = (sx(next_i) as i64) < (next_n as i64);
                let p = point(c, 0);
                trail_body_vertex(c, frame, &mut counts, 3, p, false, vcoord);
                i = next_i;
                n = next_n;
                if !cont {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002e_b4b8);
                }
            }
        }

        // Draw the four strips through the graphics manager's draw slot.
        let mut gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        for strip in 0..TRAIL_STRIP_COUNT {
            let array = frame.wrapping_add(strip as u32 * TRAIL_STRIP_SIZE);
            let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
            let delta = c.lh(vt.wrapping_add(DRAW_SLOT)) as u32;
            let target = rd32(c, vt.wrapping_add(DRAW_SLOT + SLOT_FN));
            let this_arg = gfx.wrapping_add(delta);
            gcall(c, target, [this_arg, counts[strip], array])?;
            gfx = rd32(c, gp.wrapping_sub(GP_GFX));
            if strip + 1 < TRAIL_STRIP_COUNT && event_due(c) {
                deliver_event_here(c, 0x002e_b890);
            }
        }
        // Pop the GS state record.
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let top = rd32(c, gfx.wrapping_add(GS_TOP));
        wr32(c, gfx.wrapping_add(GS_TOP), top.wrapping_sub(GS_RECORD));
        Ok(())
    })
}

// --- TransitionEffect_DrawFade (0x002ebb10). ---------------------------------------------------

/// `void TransitionEffect_DrawFade(TransitionEffect* self, float t)` (0x002ebb10): draw the
/// effect's 16-byte colour quad at `+4` with its red scaled by `t`, over the full 640x480
/// position rectangle and the screen texture window from the globals.
pub fn transition_effect_draw_fade(c: &mut Cpu, this: u32) -> R<()> {
    // `TransitionEffect_DrawRect` reads the colour (`+0`), position (`+0x10`) and rect (`+0x20`).
    lend(c, 0x30, |c, frame| -> R<()> {
        let color_x = FpuF32(c.bus.read32(this.wrapping_add(EFFECT_COLOR)));
        let scaled = color_x * FpuF32(c.f[12]);
        copy_bytes(c, this.wrapping_add(EFFECT_COLOR), frame, 16);
        wr32(c, frame, scaled.0);
        wr32(c, frame.wrapping_add(0x10), 0);
        wr32(c, frame.wrapping_add(0x14), 0);
        wr32(c, frame.wrapping_add(0x18), F32_640);
        wr32(c, frame.wrapping_add(0x1c), F32_480);
        let gp = c.g[GP][0] as u32;
        let rect = [
            c.bus.read32(gp.wrapping_add(GP_UV_X)),
            c.bus.read32(gp.wrapping_add(GP_UV_Y)),
            c.bus.read32(gp.wrapping_add(GP_UV_W)),
            c.bus.read32(gp.wrapping_add(GP_UV_H)),
        ];
        for (i, v) in rect.into_iter().enumerate() {
            wr32(c, frame.wrapping_add(0x20 + 4 * i as u32), v);
        }
        crate::boardtrailfx_5::call_transition_effect_draw_rect(
            c,
            frame.wrapping_add(0x10),
            frame.wrapping_add(0x20),
            frame,
            0,
        )?;
        Ok(())
    })
}

// --- TransitionWipe_ctor (0x002ebba8). ---------------------------------------------------------

/// `TransitionWipe* TransitionWipe_ctor(self, const Vec4* color, int dx, int dy)` (0x002ebba8):
/// construct the base effect, install the wipe vtable, copy the 16-byte colour quad into `+4`
/// and store `dx`/`dy` at `+0x14`/`+0x18`; returns `self`.
pub fn transition_wipe_ctor(
    c: &mut Cpu,
    this_full: u64,
    color_ptr: u32,
    dx: u32,
    dy: u32,
) -> R<u64> {
    let this = this_full as u32;
    let mut color = [0u8; 16];
    for (i, b) in color.iter_mut().enumerate() {
        *b = c.bus.read8(color_ptr.wrapping_add(i as u32));
    }
    crate::boardwakefx_4::call_transition_effect_ctor(c, this)?;
    c.sw(this, (WIPE_VTABLE as u64) & 0xffff_ffff);
    for (i, b) in color.into_iter().enumerate() {
        c.bus.write8(this.wrapping_add(EFFECT_COLOR + i as u32), b);
    }
    wr32(c, this.wrapping_add(EFFECT_DX), dx);
    wr32(c, this.wrapping_add(EFFECT_DY), dy);
    Ok(this_full)
}

// --- TransitionWipe_Draw (0x002ebc40). ---------------------------------------------------------

/// `void TransitionWipe_Draw(TransitionWipe* self, float t)` (0x002ebc40): draw the screen-wipe
/// quad with the remaining `1 - t` covering a `dx`/`dy` pixel amount of the 640x480 screen and
/// texture coordinates derived from the screen window globals; submits through
/// `TransitionEffect_DrawRect`.
pub fn transition_wipe_draw(c: &mut Cpu, this: u32) -> R<()> {
    // `TransitionEffect_DrawRect` reads the position (`+0`) and rect (`+0x10`).
    lend(c, 0x20, |c, frame| -> R<()> {
        let gp = c.g[GP][0] as u32;
        let t = FpuF32(c.f[12]);
        let k = FpuF32::ONE - t;
        let dx_f = FpuF32::from_i32(c.bus.read32(this.wrapping_add(EFFECT_DX)) as i32);
        let dy_f = FpuF32::from_i32(c.bus.read32(this.wrapping_add(EFFECT_DY)) as i32);
        let f3 = FpuF32(F32_640);
        let f4 = FpuF32(F32_NEG_480);
        let zero = FpuF32::ZERO;
        let mut w = f3;
        let mut dx = (dx_f * k) * f3;
        let mut dy = (dy_f * k) * f4;

        let u0;
        let u1;
        if dx.lt(zero) {
            let dz = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_W)));
            w = dx + w;
            let inv = FpuF32(c.bus.read32(gp.wrapping_sub(GP_INV_W_0)));
            let base = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_X)));
            let prod = dz * inv;
            let u1v = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_X1)));
            let prod = prod * dx;
            dx = zero;
            u0 = base + prod;
            u1 = u1v;
        } else {
            let dz = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_W)));
            w = w - dx;
            let inv = FpuF32(c.bus.read32(gp.wrapping_sub(GP_INV_W_1)));
            let u0v = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_X)));
            let prod = dz * inv;
            let prod = prod * w;
            u0 = u0v;
            u1 = u0v + prod;
        }
        let dw_pre = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_H)));
        let h;
        let v0;
        let v1;
        if dy.lt(zero) {
            let inv = FpuF32(c.bus.read32(gp.wrapping_sub(GP_INV_H_0)));
            let four80 = FpuF32(F32_480);
            let prod = dw_pre * inv;
            let base = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_Y)));
            h = dy + four80;
            let v1v = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_Y1)));
            let prod = prod * dy;
            dy = zero;
            v0 = base + prod;
            v1 = v1v;
        } else {
            let inv = FpuF32(c.bus.read32(gp.wrapping_sub(GP_INV_H_1)));
            let four80 = FpuF32(F32_480);
            let dw = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_H)));
            h = four80 - dy;
            v0 = FpuF32(c.bus.read32(gp.wrapping_add(GP_UV_Y)));
            let prod = dw * inv;
            let prod = prod * h;
            v1 = v0 + prod;
        }
        let uw = u1 - u0;
        let vh = v1 - v0;
        wr32(c, frame, dx.0);
        wr32(c, frame.wrapping_add(0x04), dy.0);
        wr32(c, frame.wrapping_add(0x08), w.0);
        wr32(c, frame.wrapping_add(0x0c), h.0);
        wr32(c, frame.wrapping_add(0x10), u0.0);
        wr32(c, frame.wrapping_add(0x14), v0.0);
        wr32(c, frame.wrapping_add(0x18), uw.0);
        wr32(c, frame.wrapping_add(0x1c), vh.0);
        crate::boardtrailfx_5::call_transition_effect_draw_rect(
            c,
            frame,
            frame.wrapping_add(0x10),
            this.wrapping_add(EFFECT_COLOR),
            0,
        )?;
        Ok(())
    })
}

// --- TransitionEffect_ctorRandom2 (0x002ebe20). -----------------------------------------------

/// `TransitionEffect* TransitionEffect_ctorRandom2(self, const Vec4* rect)` (0x002ebe20):
/// construct the base effect, install the circle vtable (`0x488080`), copy the 16-byte quad to
/// `+4` and store two random durations `BXrand() % 1000` scaled by `gp-0x3994`/`gp-0x3990` at
/// `+0x14`/`+0x18`; returns `self`.
pub fn transition_effect_ctor_random2(c: &mut Cpu, this_full: u64, vec_ptr: u32) -> R<u64> {
    let this = this_full as u32;
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(vec_ptr.wrapping_add(i as u32));
    }
    crate::boardwakefx_4::call_transition_effect_ctor(c, this)?;
    c.sw(this, (CIRCLE_VTABLE as u64) & 0xffff_ffff);
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(this.wrapping_add(EFFECT_COLOR + i as u32), b);
    }
    let gp = c.g[GP][0] as u32;
    let raw = ssx3_game_bx::bxrandom::call_rand_next_main(c)?;
    let r = raw % 1000;
    let scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_DUR_X)));
    let value = FpuF32::from_i32(r as i32) * scale;
    wr32(c, this.wrapping_add(EFFECT_DX), value.0);
    let raw = ssx3_game_bx::bxrandom::call_rand_next_main(c)?;
    let r = raw % 1000;
    let scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_DUR_Y)));
    let value = FpuF32::from_i32(r as i32) * scale;
    wr32(c, this.wrapping_add(EFFECT_DY), value.0);
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_base_render_power_up_trail(c: &mut Cpu) {
    adapt(c, e_rider_base_render_power_up_trail)
}

fn e_rider_base_render_power_up_trail(c: &mut Cpu, a: &Args) -> Done {
    rider_base_render_power_up_trail(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_transition_effect_draw_fade(c: &mut Cpu) {
    adapt(c, e_transition_effect_draw_fade)
}

fn e_transition_effect_draw_fade(c: &mut Cpu, a: &Args) -> Done {
    transition_effect_draw_fade(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_transition_wipe_ctor(c: &mut Cpu) {
    adapt(c, e_transition_wipe_ctor)
}

fn e_transition_wipe_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(transition_wipe_ctor(
        c,
        a.d(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_transition_wipe_draw(c: &mut Cpu) {
    adapt(c, e_transition_wipe_draw)
}

fn e_transition_wipe_draw(c: &mut Cpu, a: &Args) -> Done {
    transition_wipe_draw(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_transition_effect_ctor_random2(c: &mut Cpu) {
    adapt(c, e_transition_effect_ctor_random2)
}

fn e_transition_effect_ctor_random2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(transition_effect_ctor_random2(c, a.d(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// TransitionWipe_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_transition_wipe_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ebba8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_transition_wipe_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            x1 as u64,
            x2 as u64,
            x3 as u64,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = transition_wipe_ctor(c, ssx3_ee_rt::cpu::sx(x0), x1, x2, x3);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// TransitionEffect_ctorRandom2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_transition_effect_ctor_random2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ebe20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_transition_effect_ctor_random2)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = transition_effect_ctor_random2(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_b198,
        a_rider_base_render_power_up_trail,
        "RiderBase_RenderPowerUpTrail",
    ),
    (
        0x002e_bb10,
        a_transition_effect_draw_fade,
        "TransitionEffect_DrawFade",
    ),
    (0x002e_bba8, a_transition_wipe_ctor, "TransitionWipe_ctor"),
    (0x002e_bc40, a_transition_wipe_draw, "TransitionWipe_Draw"),
    (
        0x002e_be20,
        a_transition_effect_ctor_random2,
        "TransitionEffect_ctorRandom2",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardtrailfx_4`).
    const GATE: u32 = DATA + 0x3d60;
    const MAGIC: u32 = 0x5e27_000e;

    /// Private fixture range `DATA+0x174_0000..DATA+0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const FIX_SELF: u32 = FIX + 0x800;
    const FIX_VEC: u32 = FIX + 0x1000;
    const FIX_VT: u32 = FIX + 0x1400;
    const FIX_GFX: u32 = FIX + 0x2000;
    const FIX_REC: u32 = FIX + 0x4000;
    const FIX_CFG: u32 = FIX + 0x4200;
    const FIX_RESULT: u32 = FIX + 0x4400;

    const CFG_BX_N: u32 = 0x00;
    const CFG_BX_ANS: u32 = 0x10;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt + off, delta as u16);
        put32(c, vt + off + 4, target);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, FIX_RESULT, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                    for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
                        $c.g[r][0] = 0;
                    }
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_ctor s09 OVERRIDE_002E4D70 f_002e4d70__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_draw_rect s09 OVERRIDE_002EB938 f_002eb938__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_bxrand s10 OVERRIDE_003177F0 f_003177f0__generated |c| {
            let n = c.bus.read32(FIX_CFG + CFG_BX_N);
            let ans = c.bus.read32(FIX_CFG + CFG_BX_ANS + 4 * n);
            c.bus.write32(FIX_CFG + CFG_BX_N, n + 1);
            c.g[V0][0] = sx(ans);
        };
    }

    // --- RiderBase_RenderPowerUpTrail. ---------------------------------------------------------
    // Branches: count < 2 (0, 1, -3) returns without drawing; count 2 and 3 build head + 2/3
    // sections (both section-loop continuation and exit), every ring slot, signed first modulo
    // 3 values, all four strips with counts 2n / 1+2n, signed delta extremes and the GS state
    // push/pop. The `n <= 0` guard inside the drawing path is unreachable after the count < 2
    // early return. Event delivery is never due in the 60 Hz boundary fixture.

    fn new_rider_base_render_power_up_trail(c: &mut Cpu) {
        a_rider_base_render_power_up_trail(c);
    }

    #[test]
    fn rider_base_render_power_up_trail_boundary() {
        const ENTRY: u32 = 0x002e_b198;
        fakes::boundary(new_rider_base_render_power_up_trail, 30, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let gfx = FIX_GFX;
            let vt = FIX_VT;
            let this = FIX_SELF;
            fill(c, &mut r, GS_DEFAULT, GS_RECORD / 4);
            fill(c, &mut r, gfx, 0x1200 / 4);
            put32(c, gfx.wrapping_add(GS_TOP), FIX_REC);
            put32(c, gfx.wrapping_add(GS_TEXTURE), r.next_u32());
            put32(c, gfx.wrapping_add(GFX_VTABLE), vt);
            put32(c, GAME_GP.wrapping_sub(GP_GFX), gfx);
            fill(c, &mut r, vt, 0x240 / 4);
            set_slot(c, vt, DRAW_SLOT, delta_for(seed, &mut r), fakes::FAKE);
            fill(c, &mut r, FIX_REC, GS_RECORD / 4);
            fill(c, &mut r, this, 0x100 / 4);
            let n = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_fffd,
                3 => 2,
                _ => 3,
            };
            put32(c, this.wrapping_add(TRAIL_COUNT), n);
            put32(c, this.wrapping_add(TRAIL_FIRST), (seed / 5) % 16);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- TransitionEffect_DrawFade. ------------------------------------------------------------
    // Straight line: colour quad copy + red scaled by f12, fixed pos 640x480, rect from the four
    // globals, one DrawRect call (three pointers, f12 = 0). Edge floats exercise the PS2 multiply.

    fn new_transition_effect_draw_fade(c: &mut Cpu) {
        a_transition_effect_draw_fade(c);
    }

    #[test]
    fn transition_effect_draw_fade_boundary() {
        const ENTRY: u32 = 0x002e_bb10;
        fakes::boundary(new_transition_effect_draw_fade, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = FIX_SELF;
            fill(c, &mut r, this, 0x40 / 4);
            for off in [GP_UV_X, GP_UV_X1, GP_UV_W, GP_UV_Y, GP_UV_Y1, GP_UV_H] {
                put32(c, GAME_GP.wrapping_add(off), r.edge_f32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- TransitionWipe_ctor. ------------------------------------------------------------------
    // Straight line: 16-byte colour copy from a1 read before the base constructor, vtable store,
    // colour store after, dx/dy low-word stores and whole 64-bit self return. High bits in a0/a1
    // are exercised; the constructor sees the low word.

    fn new_transition_wipe_ctor(c: &mut Cpu) {
        a_transition_wipe_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(FIX_RESULT, v);
    }

    #[test]
    fn transition_wipe_ctor_boundary() {
        const ENTRY: u32 = 0x002e_bba8;
        fakes::boundary(new_transition_wipe_ctor, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = FIX_SELF;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, FIX_VEC, 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | FIX_VEC as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- TransitionWipe_Draw. ------------------------------------------------------------------
    // Branches: dx < 0 / dx >= 0, dy < 0 / dy >= 0 (all four combinations), k = 0, negative k and
    // zero inputs; edge floats in the texture window globals and the four reciprocal literals.
    // One DrawRect call per seed (pos, rect, self+4 colour, f12 = 0).

    fn new_transition_wipe_draw(c: &mut Cpu) {
        a_transition_wipe_draw(c);
    }

    #[test]
    fn transition_wipe_draw_boundary() {
        const ENTRY: u32 = 0x002e_bc40;
        fakes::boundary(new_transition_wipe_draw, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = FIX_SELF;
            fill(c, &mut r, this, 0x40 / 4);
            let (t, dx, dy) = match seed % 8 {
                0 => (0.25f32, -2i32, 1i32),
                1 => (0.25, 2, 1),
                2 => (0.25, -2, -1),
                3 => (0.25, 2, -1),
                4 => (1.0, 5, 5),
                5 => (1.5, -2, 1),
                6 => (0.0, 0, 0),
                _ => (0.5, -1, 1),
            };
            put32(c, this.wrapping_add(EFFECT_DX), dx as u32);
            put32(c, this.wrapping_add(EFFECT_DY), dy as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = t.to_bits();
            c.f[13] = r.next_u32();
            for off in [GP_UV_X, GP_UV_X1, GP_UV_W, GP_UV_Y, GP_UV_Y1, GP_UV_H] {
                put32(c, GAME_GP.wrapping_add(off), r.edge_f32());
            }
            for off in [GP_INV_W_1, GP_INV_W_0, GP_INV_H_1, GP_INV_H_0] {
                put32(c, GAME_GP.wrapping_sub(off), r.edge_f32());
            }
        });
    }

    // --- TransitionEffect_ctorRandom2. ---------------------------------------------------------
    // Straight line with two BXrand calls: 16-byte colour copy before the base constructor,
    // circle vtable, unsigned `% 1000` of high-bit-inclusive answers (divu remainder), PS2
    // float conversion and scaling by the two duration literals, whole 64-bit self return.

    fn new_transition_effect_ctor_random2(c: &mut Cpu) {
        a_transition_effect_ctor_random2(c);
        let v = c.g[V0][0];
        c.bus.write64(FIX_RESULT, v);
    }

    #[test]
    fn transition_effect_ctor_random2_boundary() {
        const ENTRY: u32 = 0x002e_be20;
        fakes::boundary(new_transition_effect_ctor_random2, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = FIX_SELF;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, FIX_VEC, 4);
            put32(c, FIX_CFG + CFG_BX_N, 0);
            let a1 = match seed % 4 {
                0 => r.next_u32(),
                1 => 0x8000_0000 | r.next_u32(),
                2 => 0xffff_ffff,
                _ => r.next_u32() % 1000,
            };
            let a2 = match seed % 3 {
                0 => r.next_u32(),
                1 => 0x8000_0000 | r.next_u32(),
                _ => r.next_u32() % 1000,
            };
            put32(c, FIX_CFG + CFG_BX_ANS, a1);
            put32(c, FIX_CFG + CFG_BX_ANS + 4, a2);
            put32(c, GAME_GP.wrapping_sub(GP_DUR_X), r.edge_f32());
            put32(c, GAME_GP.wrapping_sub(GP_DUR_Y), r.edge_f32());
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | FIX_VEC as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }
}
