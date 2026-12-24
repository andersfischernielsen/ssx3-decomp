//! `boardwakefx_7` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-7`): `cSpeedBoostStreamerFX_Render` and its inlined boost
//! draw / boost flame helpers from `src/visualfx/boardwakefx.cpp`.
//!
//! The rider's fields go through the typed rider (`read_rider`). The streamer object, model/bone tables, point pairs, flame ring, GS state stack and
//! graphics manager stay in guest RAM at their real layouts through the named offsets below. The
//! old `0x1090`-byte frame is a `with_stack` bridge: it holds the two 0x7e0-byte streamer vertex
//! arrays handed to the renderer's `Draw` slot (0x238) and the `0x20`-byte flame colour/position
//! scratch the old body writes at the frame base before copying into the flame packet.
//! `BeginTriStrip` (0x0037a260) and `EndTriStrip` (0x0037a430) are still register-level calls by
//! address with whole 64-bit argument lanes; the renderer's `Draw` slot is read from the vtable
//! before each call. Floats use [`FpuF32`] in the old operation order; the VU0 multiply/add/sub
//! sequences are [`VuF32`] lane operations.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), stale argument registers for callees that ignore them, and the incidental
//! `v0`/FPU/VU register leftovers of the void body. Kernel services: none.

use crate::abi::{arg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, skel_matrix};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{SpeedBoostFx, read_speed_boost_fx};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const BEGIN_TRI_STRIP: u32 = 0x0037_a260;
const END_TRI_STRIP: u32 = 0x0037_a430;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `gp - 0x854`: the graphics manager pointer.
const GP_GFX: u32 = 0x854;
/// `gp + 0x2a90`: the PS2 graphics manager used by `BeginTriStrip`/`EndTriStrip`.
const GP_GRAPHICS_MAN: u32 = 0x2a90;
/// `gp - 0x39d8`: the global minimum alpha.
const GP_MIN_ALPHA: u32 = 0x39d8;
/// `gp - 0x39d4`: the streamer width scale.
const GP_WIDTH_SCALE: u32 = 0x39d4;
/// `gp + 0x1634`: non-zero when boost streamers are shown.
const GP_BOOSTS_SHOWN: u32 = 0x1634;

/// The renderer's GS state stack top, texture table and vtable.
const GFX_GS_TOP: u32 = 0xe84;
const GFX_TEXTURE_TABLE: u32 = 0xf50;
const GFX_VTABLE: u32 = 0x10d8;
const GS_RECORD: u32 = 0x14;
const GS_DEFAULT: u32 = 0x0050_1420;
/// The renderer's virtual `Draw(gfx, count, verts, flags)` slot.
const DRAW_SLOT: u32 = 0x238;

/// `cSpeedBoostStreamerFX` fields.
const BOOST_RIDER: u32 = 0x00;
const BOOST_FLAME_RING: u32 = 0x50;

const RENDER_ENTRY: u32 = 0x002e_7a10;

/// Frame layout and streamer/flame geometry.
const FRAME: u32 = 0x1090;
const STREAMER_HALF: u32 = 0x7e0;
const VERTEX_STRIDE: u32 = 0x30;
const FLAME_RING_STRIDE: u32 = 0x1c;
const FLAME_RING_COUNT: u32 = 0x1e;
const STREAMER_LOOP_HEAD: u32 = 0x002e_7d18;
const FLAME_LOOP_HEAD: u32 = 0x002e_8040;

// --- Helpers. ----------------------------------------------------------------------------------

/// A float field of the speed-boost part.
fn sb_f(c: &mut Cpu, fx: u32, field: fn(&SpeedBoostFx) -> f32) -> FpuF32 {
    FpuF32::from_f32(read_speed_boost_fx(c, fx, field))
}

/// A signed word field of the speed-boost part.
fn sb_i(c: &mut Cpu, fx: u32, field: fn(&SpeedBoostFx) -> i32) -> i32 {
    read_speed_boost_fx(c, fx, field)
}

/// A word field of the speed-boost part.
fn sb_u(c: &mut Cpu, fx: u32, field: fn(&SpeedBoostFx) -> u32) -> u32 {
    read_speed_boost_fx(c, fx, field)
}

/// The length word of trail segment `i`: typed inside the 30-entry ring, raw past it.
fn trail_length(c: &mut Cpu, fx: u32, i: i32) -> FpuF32 {
    if (0..30).contains(&i) {
        FpuF32::from_f32(read_speed_boost_fx(c, fx, |s| {
            s.speed_boost_trail[i as usize].length
        }))
    } else {
        FpuF32(rd32(c, trail_at(fx, i)))
    }
}

/// The address of trail segment `i` (the old pointer arithmetic).
fn trail_at(fx: u32, i: i32) -> u32 {
    fx.wrapping_add(BOOST_FLAME_RING)
        .wrapping_add(i.wrapping_mul(FLAME_RING_STRIDE as i32) as u32)
}

/// The three lane words of a trail segment's `left` (or `right`) corner.
fn trail_corner(c: &mut Cpu, fx: u32, i: i32, right: bool) -> [u32; 3] {
    if (0..30).contains(&i) {
        let v = read_speed_boost_fx(c, fx, |s| {
            let seg = &s.speed_boost_trail[i as usize];
            if right { seg.right } else { seg.left }
        });
        v.map(f32::to_bits)
    } else {
        let at = trail_at(fx, i).wrapping_add(if right { 0x10 } else { 4 });
        [
            rd32(c, at),
            rd32(c, at.wrapping_add(4)),
            rd32(c, at.wrapping_add(8)),
        ]
    }
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

/// A quadword (`lq`/`sq`: the low four address bits are ignored).
#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn vadd4(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub4(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vf = vf * broadcast(scalar)` (the old `vmul_bc` VU0 FMAC).
#[inline]
fn vmul_broadcast(a: V4, scalar: u32) -> V4 {
    let s = VuF32(scalar);
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// A 64-bit unaligned load (`ldl`/`ldr` pair semantics).
fn load_u64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// A 64-bit unaligned store (`sdl`/`sdr` pair semantics).
fn store_u64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Copy a 20-byte GS state record with the old 8 + 8 + 4 grouping (all reads before stores).
fn copy_record20(c: &mut Cpu, src: u32, dst: u32) {
    let lo = load_u64_unaligned(c, src);
    let hi = load_u64_unaligned(c, src.wrapping_add(8));
    let word = rd32(c, src.wrapping_add(0x10));
    store_u64_unaligned(c, dst, lo);
    store_u64_unaligned(c, dst.wrapping_add(8), hi);
    wr32(c, dst.wrapping_add(0x10), word);
}

/// One bit-field edit of the top GS state record (`top = *(gfx + GS_TOP)`).
fn gs_edit(c: &mut Cpu, gfx: u32, off: u32, keep: u32, set: u32) {
    let top = rd32(c, gfx.wrapping_add(GFX_GS_TOP));
    let v = (rd32(c, top.wrapping_add(off)) & keep) | set;
    wr32(c, top.wrapping_add(off), v);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
#[inline]
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a frame of `bytes` bytes below `sp`; the frame stays open on unwind, as the old
/// body's frame does.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let result = f(c, base);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// Call the renderer's `Draw` slot: re-read the graphics manager, its vtable, the slot delta
/// (signed halfword) and function word, then call with `(this, count, verts, 0)`.
fn draw_call(c: &mut Cpu, gfx: u32, verts: u32, count: u32) -> R<()> {
    let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
    let delta = c.bus.read16(vt.wrapping_add(DRAW_SLOT)) as i16 as i32;
    let func = rd32(c, vt.wrapping_add(DRAW_SLOT + 4));
    let this = sx(gfx.wrapping_add(delta as u32));
    call_full(c, func, [this, sx(count), sx(verts), 0, 0, 0, 0, 0])?;
    Ok(())
}

/// Write one streamer vertex at `v`: colour 255 with alpha `clamp(alpha, ...) * 128`, `v` coord
/// in f4's slot, `1.0` at +8, the flag word (0 for the subtracted edge, 1.0 for the added one)
/// at +0, and the position quad at +0x20.
fn write_streamer_vertex(c: &mut Cpu, v: u32, pos: V4, v_coord: FpuF32, alpha: FpuF32, sub: bool) {
    let rgb = (FpuF32::ONE * FpuF32(0x437f_0000)).to_i32() as u32;
    let alpha_bits = (alpha * FpuF32(0x4300_0000)).to_i32() as u32;
    wr32(c, v.wrapping_add(0x10), rgb);
    wr32(c, v.wrapping_add(0x14), rgb);
    wr32(c, v.wrapping_add(0x18), rgb);
    wr32(c, v.wrapping_add(0x08), 0x3f80_0000);
    wr32(c, v.wrapping_add(0x1c), alpha_bits);
    wrq(c, v.wrapping_add(0x20), pos);
    wr32(c, v, if sub { 0 } else { 0x3f80_0000 });
    wr32(c, v.wrapping_add(4), v_coord.0);
}

// --- cSpeedBoostStreamerFX_Render (0x2e7a10). -------------------------------------------------

/// `void cSpeedBoostStreamerFX_Render(cSpeedBoostStreamerFX* fx)` (0x2e7a10): when the effect
/// has points, is at least 3.0 old, its alpha is above the global minimum (`gp-0x39d8`) and
/// boosts are shown (`gp+0x1634`), push and patch the GS state (texture
/// `gfx+0xf50+4*fx->texture`), build the two streamer strips (point pairs offset along the
/// rider's bone, widened along its direction, faded by `1 - (i/(count-1))²`; drawn when they
/// have at least 4 vertices) and, with at least two flame segments, one flame strip written
/// straight into the `BeginTriStrip` packet (ring entries `(head + i) % 0x1e`, alpha clamped
/// to [0, 1]); pop the state.
pub fn c_speed_boost_streamer_fx_render(c: &mut Cpu, fx: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if sb_i(c, fx, |s| s.stream_buf_len) == 0 {
        return Ok(());
    }
    let fade = sb_f(c, fx, |s| s.trail_length);
    if fade.lt(FpuF32(0x4040_0000)) {
        return Ok(());
    }
    let alpha = sb_f(c, fx, |s| s.alpha);
    let min_alpha = FpuF32(rd32(c, gp.wrapping_sub(GP_MIN_ALPHA)));
    if alpha.lt(min_alpha) {
        return Ok(());
    }
    if rd32(c, gp.wrapping_add(GP_BOOSTS_SHOWN)) == 0 {
        return Ok(());
    }
    with_stack(c, FRAME, |c, base| boost_draw(c, fx, base))
}

fn boost_draw(c: &mut Cpu, fx: u32, base: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;

    // Push the GS state: copy the top record above itself, update the top, then load the default
    // record into the new top.
    let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
    let top = rd32(c, gfx.wrapping_add(GFX_GS_TOP));
    copy_record20(c, top, top.wrapping_add(GS_RECORD));
    let top = rd32(c, gfx.wrapping_add(GFX_GS_TOP));
    let new_top = top.wrapping_add(GS_RECORD);
    wr32(c, gfx.wrapping_add(GFX_GS_TOP), new_top);
    let gfx2 = rd32(c, gp.wrapping_sub(GP_GFX));
    let top = rd32(c, gfx2.wrapping_add(GFX_GS_TOP));
    copy_record20(c, GS_DEFAULT, top);

    // Texture from the state index, then the field edits.
    let tex_index = sb_i(c, fx, |s| s.current_texture) as u32;
    let g = rd32(c, gp.wrapping_sub(GP_GFX));
    let tex_slot = g
        .wrapping_add(GFX_TEXTURE_TABLE)
        .wrapping_add(tex_index.wrapping_shl(2));
    let top = rd32(c, g.wrapping_add(GFX_GS_TOP));
    let tex = rd32(c, tex_slot);
    c.bus.write16(top.wrapping_add(0x10), tex as u16);
    let g = rd32(c, gp.wrapping_sub(GP_GFX));
    gs_edit(c, g, 0, 0xffff_fff3, 0);
    gs_edit(c, g, 4, 0xffbf_ffff, 0x0040_0000);
    gs_edit(c, g, 4, 0xfe7f_ffff, 0);
    gs_edit(c, g, 4, 0xffcf_ffff, 0);
    gs_edit(c, g, 4, 0xfff0_0fff, 0x0001_4000);
    gs_edit(c, g, 4, 0xffff_fffc, 2);
    gs_edit(c, g, 8, 0xe000_03ff, 0);
    gs_edit(c, g, 8, 0xffff_fc1f, 0xe0);
    gs_edit(c, g, 4, 0xffff_ff83, 0x1c);

    // The streamer setup: offset along the rider's bone, reciprocals, half width.
    let count = sb_i(c, fx, |s| s.stream_buf_len);
    let rider = rd32(c, fx.wrapping_add(BOOST_RIDER));
    let (model, bone_idx) = read_rider(c, rider, |r| (r.anim_model, r.bone_hips));
    let width_scale = FpuF32(rd32(c, gp.wrapping_sub(GP_WIDTH_SCALE)));
    // Row 3 (the position) of the bone's matrix.
    let bone_q = match skel_matrix(c, model, MODEL_SKEL, bone_idx as u32) {
        Some(m) => [VuF32(m[12]), VuF32(m[13]), VuF32(m[14]), VuF32(m[15])],
        None => {
            (c.hooks.fatal)(
                c,
                RENDER_ENTRY,
                "cSpeedBoostStreamerFX_Render: skeleton array missing or bone past its block",
            );
            [VuF32::ZERO; 4]
        }
    };
    let offset = vmul_broadcast(bone_q, width_scale.0);
    let cm1_sq_lo = {
        let cm1 = count.wrapping_sub(1);
        let prod = (cm1 as i64) * (cm1 as i64);
        prod as u32
    };
    let f9 = FpuF32::ONE.div(FpuF32::from_i32(cm1_sq_lo as i32));
    let f8 = FpuF32::ONE.div(FpuF32::from_i32(count));
    let mut f7 = FpuF32::ZERO;

    let width = sb_f(c, fx, |s| s.width);
    let half_width = width * FpuF32(0x3f00_0000);
    let rider2 = rd32(c, fx.wrapping_add(BOOST_RIDER));
    // The rider's side row (matrix row 0).
    let dir = lanes(read_rider(c, rider2, |r| r.matrix[0]));
    let mut f4 = sb_f(c, fx, |s| s.v_offset);
    let half_vec = vmul_broadcast(dir, half_width.0);
    let mut point_idx = sb_i(c, fx, |s| s.stream_buf_head);
    let mut segments = 0i32;
    let mut verts = 0i32;
    let mut second_ptr = base.wrapping_add(STREAMER_HALF);

    if count > 0 {
        loop {
            let f0 = (f7 * f7) * f9;
            let alpha_field = sb_f(c, fx, |s| s.alpha);
            if point_idx < 0 {
                point_idx = 0x13;
            }
            let f0 = FpuF32::ONE - f0;
            let f1 = alpha_field * f0;
            let alpha_now = if f1.lt(FpuF32::ZERO) {
                FpuF32::ZERO
            } else {
                f1
            };

            let idx = point_idx as u32;
            let p_off = idx.wrapping_shl(5);
            segments = segments.wrapping_add(1);
            verts = verts.wrapping_add(2);
            let points0 = sb_u(c, fx, |s| s.stream_buf);
            let p0 = points0.wrapping_add(p_off);
            let seg_pa = vadd4(rdq(c, p0), offset);
            f7 = f7 + FpuF32::ONE;
            let points1 = sb_u(c, fx, |s| s.stream_buf);
            let p1 = points1.wrapping_add(p_off).wrapping_add(0x10);
            let seg_pb = vadd4(rdq(c, p1), offset);
            point_idx = point_idx.wrapping_sub(1);

            let a = second_ptr;
            write_streamer_vertex(
                c,
                a.wrapping_sub(STREAMER_HALF),
                vsub4(seg_pa, half_vec),
                f4,
                alpha_now,
                true,
            );
            write_streamer_vertex(c, a, vsub4(seg_pb, half_vec), f4, alpha_now, true);
            let a2 = a.wrapping_add(VERTEX_STRIDE);
            write_streamer_vertex(
                c,
                a2.wrapping_sub(STREAMER_HALF),
                vadd4(seg_pa, half_vec),
                f4,
                alpha_now,
                false,
            );
            write_streamer_vertex(c, a2, vadd4(seg_pb, half_vec), f4, alpha_now, false);
            f4 = f4 + f8;
            second_ptr = a2.wrapping_add(VERTEX_STRIDE);

            let n = sb_i(c, fx, |s| s.stream_buf_len) as i64;
            if (segments as i64) >= n {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, STREAMER_LOOP_HEAD);
            }
        }
    }

    // The two streamer strips, when they have at least 4 vertices.
    if verts >= 4 {
        let gp_now = c.g[GP][0] as u32;
        let gfx1 = rd32(c, gp_now.wrapping_sub(GP_GFX));
        draw_call(c, gfx1, base, verts as u32)?;
        let gp_now = c.g[GP][0] as u32;
        let gfx2 = rd32(c, gp_now.wrapping_sub(GP_GFX));
        draw_call(c, gfx2, base.wrapping_add(STREAMER_HALF), verts as u32)?;
    }

    // The flame strip.
    let flames = sb_i(c, fx, |s| s.speed_boost_trail_num_segs);
    if flames >= 2 {
        let gp_now = c.g[GP][0] as u32;
        let gm = rd32(c, gp_now.wrapping_add(GP_GRAPHICS_MAN));
        let begin_arg = (flames as u32).wrapping_shl(1);
        let packet = call_full(
            c,
            BEGIN_TRI_STRIP,
            [sx(gm), sx(begin_arg), 0, 0, 0, 0, 0, 0],
        )? as u32;

        let fade = sb_f(c, fx, |s| s.trail_length);
        let clamp = sb_f(c, fx, |s| s.speed_boost_trail_current_length);
        let flames_after = sb_i(c, fx, |s| s.speed_boost_trail_num_segs);
        let f10 = fade.min(clamp);
        if flames_after > 0 {
            let f4 = FpuF32::ONE;
            let f5 = FpuF32::ZERO;
            let f6 = FpuF32(0x437f_0000);
            let f9 = FpuF32(0x4300_0000);
            let mut a0 = packet.wrapping_sub(VERTEX_STRIDE);
            let mut f0 = trail_length(c, fx, 0);
            let mut ring_acc = FpuF32::ZERO;
            let mut i = 0i32;
            loop {
                let f1 = sb_f(c, fx, |s| s.v_offset);
                ring_acc = ring_acc + f0;
                let alpha_field = sb_f(c, fx, |s| s.alpha);
                let f0_div = ring_acc.div(f10);
                let f7 = f1 + f0_div;
                let f0_rem = f4 - f0_div;
                let f2 = alpha_field * f0_rem;
                let above1 = f5.le(f2);
                let mut f3 = f5;
                if above1 {
                    f3 = f2.min(f4);
                }
                let above2 = f5.le(f3);
                let mut f0_clamped = f5;
                if above2 {
                    f0_clamped = f3.min(f4);
                }
                let head = sb_i(c, fx, |s| s.speed_boost_trail_current_seg) as u32;
                a0 = a0.wrapping_add(VERTEX_STRIDE);
                wr32(c, base, f0_clamped.0);
                let sum = head.wrapping_add(i as u32);
                wr32(c, base.wrapping_add(4), f4.0);
                let rem = (sum as i32) % (FLAME_RING_COUNT as i32);
                wr32(c, base.wrapping_add(8), f4.0);
                wr32(c, base.wrapping_add(0x0c), f4.0);
                i = i.wrapping_add(1);
                let [pax, pay, paz] = trail_corner(c, fx, rem, false);
                wr32(c, base.wrapping_add(0x10), pax);
                wr32(c, base.wrapping_add(0x14), pay);
                wr32(c, base.wrapping_add(0x18), paz);
                wr32(c, base.wrapping_add(0x1c), f4.0);

                let rgb = (FpuF32::ONE * f6).to_i32() as u32;
                let alpha_bits = (f0_clamped * f9).to_i32() as u32;
                wr32(c, a0.wrapping_add(0x10), 0xff);
                wr32(c, a0.wrapping_add(0x14), rgb);
                wr32(c, a0.wrapping_add(0x18), rgb);
                wr32(c, a0.wrapping_add(0x08), f4.0);
                wr32(c, a0.wrapping_add(0x1c), alpha_bits);
                wrq(
                    c,
                    a0.wrapping_add(0x20),
                    [VuF32(pax), VuF32(pay), VuF32(paz), VuF32(f4.0)],
                );
                wr32(c, a0, f5.0);
                wr32(c, a0.wrapping_add(4), f7.0);

                a0 = a0.wrapping_add(VERTEX_STRIDE);
                let [pbx, pby, pbz] = trail_corner(c, fx, rem, true);
                wr32(c, base.wrapping_add(0x10), pbx);
                wr32(c, base.wrapping_add(0x14), pby);
                wr32(c, base.wrapping_add(0x18), pbz);
                wr32(c, base.wrapping_add(0x1c), f4.0);

                let rgb2 = (f4 * f6).to_i32() as u32;
                wr32(c, a0.wrapping_add(0x10), rgb2);
                wr32(c, a0.wrapping_add(0x14), rgb);
                wr32(c, a0.wrapping_add(0x18), rgb);
                wr32(c, a0.wrapping_add(0x08), f4.0);
                wr32(c, a0.wrapping_add(0x1c), alpha_bits);
                wrq(
                    c,
                    a0.wrapping_add(0x20),
                    [VuF32(pbx), VuF32(pby), VuF32(pbz), VuF32(f4.0)],
                );
                wr32(c, a0, f4.0);
                wr32(c, a0.wrapping_add(4), f7.0);

                let n = sb_i(c, fx, |s| s.speed_boost_trail_num_segs) as i64;
                if (i as i64) < n {
                    f0 = trail_length(c, fx, i);
                    if event_due(c) {
                        deliver_event_here(c, FLAME_LOOP_HEAD);
                    }
                } else {
                    break;
                }
            }
        }

        call_full(c, END_TRI_STRIP, [sx(gm), 0, 0, 0, 0, 0, 0, 0])?;
    }

    // Pop the GS state record.
    let gp_now = c.g[GP][0] as u32;
    let gfx = rd32(c, gp_now.wrapping_sub(GP_GFX));
    let top = rd32(c, gfx.wrapping_add(GFX_GS_TOP));
    wr32(c, gfx.wrapping_add(GFX_GS_TOP), top.wrapping_sub(GS_RECORD));
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_c_speed_boost_streamer_fx_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_speed_boost_streamer_fx_render(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002e_7a10,
    a_c_speed_boost_streamer_fx_render,
    "cSpeedBoostStreamerFX_Render",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    const BOOST_FADE: u32 = 0x04;
    const BOOST_ALPHA: u32 = 0x08;
    const BOOST_FLAMES: u32 = 0x14;
    const BOOST_FLAME_CLAMP: u32 = 0x18;
    const BOOST_FLAME_HEAD: u32 = 0x30;
    const BOOST_TEXTURE: u32 = 0x398;
    const BOOST_FIRST: u32 = 0x39c;
    const BOOST_COUNT: u32 = 0x3a0;
    const BOOST_POINTS: u32 = 0x3ac;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardwakefx_7`).
    const GATE: u32 = DATA + 0x3df0;
    const MAGIC: u32 = 0x5e27_0017;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const CFG: u32 = F + 0x40;
    const CFG_BEGIN: u32 = CFG + 0x00;
    const CFG_END: u32 = CFG + 0x04;
    const CFG_DRAW_UNWIND: u32 = CFG + 0x08;
    const CFG_MUTATE_VT: u32 = CFG + 0x0c;
    const CFG_FX: u32 = CFG + 0x10;
    const CFG_PACKET: u32 = CFG + 0x14;
    const CFG_DRAW_COUNT: u32 = CFG + 0x18;
    const CFG_VT: u32 = CFG + 0x1c;
    const CFG_NEW_DELTA: u32 = CFG + 0x20;
    const JOURNAL: u32 = F + 0x10000;
    const FX: u32 = F + 0x1000;
    const RIDER: u32 = F + 0x2000;
    const RIDER_DIRECTION: u32 = 0x1a0;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_BONE: u32 = 0x89c;
    const POINTS: u32 = F + 0x5000;
    const GFX: u32 = F + 0x6000;
    const VT: u32 = F + 0xa000;
    const GS_STACK: u32 = F + 0xb000;
    const GM: u32 = F + 0xc000;
    const PACKET: u32 = F + 0xd000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    // --- Gated fakes at the real callee implementations. --------------------------------------

    fn fake_begin(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin),
                ssx3_ee::s12::f_0037a260__generated,
            );
        }
        let cfg = c.bus.read32(CFG_BEGIN);
        if cfg & 2 != 0 {
            let fx = c.bus.read32(CFG_FX);
            c.bus.write32(fx.wrapping_add(BOOST_FLAMES), 0);
        }
        c.bus.write32(JOURNAL + 0x2000, c.g[A0][0] as u32);
        c.bus.write32(JOURNAL + 0x2004, c.g[A1][0] as u32);
        if cfg & 1 != 0 {
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = sx(c.bus.read32(CFG_PACKET));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_end(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_end), ssx3_ee::s12::f_0037a430__generated);
        }
        c.bus.write32(JOURNAL + 0x2010, c.g[A0][0] as u32);
        if c.bus.read32(CFG_END) & 1 != 0 {
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037A260),
                fake_begin,
                prev_cell(fake_begin),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037A430),
                fake_end,
                prev_cell(fake_end),
            );
        });
        put32(c, GATE, MAGIC);
    }

    /// The miss hook for the renderer's `FAKE` `Draw` target: journal the vertex buffer to
    /// private RAM (the buffer sits in the excluded stack window otherwise), optionally mutate
    /// the vtable slot delta after the first call, then log and return (or unwind).
    fn miss(c: &mut Cpu, target: u32) {
        if target == FAKE {
            let idx = c.bus.read32(CFG_DRAW_COUNT);
            c.bus.write32(CFG_DRAW_COUNT, idx.wrapping_add(1));
            let count = c.g[A1][0] as u32;
            let verts = c.g[A2][0] as u32;
            let j = JOURNAL + (idx & 1) * 0x800;
            c.bus.write32(j, count);
            let words = count.min(42) * VERTEX_STRIDE / 4;
            for i in 0..words {
                let v = c.bus.read32(verts.wrapping_add(4 * i));
                c.bus.write32(j + 4 + 4 * i, v);
            }
            if idx == 0 && c.bus.read32(CFG_MUTATE_VT) != 0 {
                let vt = c.bus.read32(CFG_VT);
                let delta = c.bus.read32(CFG_NEW_DELTA) as u16;
                c.bus.write16(vt + DRAW_SLOT, delta);
            }
            let unwind = c.bus.read32(CFG_DRAW_UNWIND);
            fakes::fake_call(c, target);
            if unwind == idx + 1 {
                c.pc = 0xdead_0000;
            }
            return;
        }
        fakes::fake_call(c, target);
    }

    // --- cSpeedBoostStreamerFX_Render. --------------------------------------------------------
    // Branches: count zero early return; count negative (streamer loop skipped); fade < 3.0,
    // = 3.0 and larger; alpha below the global minimum, negative but above it (streamer clamp),
    // zero and positive; boosts-shown flag zero/nonzero; streamer loop count 1..21 with point
    // index wrap (first 0) and no wrap; streamer vertex count < 4 (no draws) and >= 4 (two
    // draws, first/second unwinding, vtable delta mutated between draws); flames 0/1 (skip)
    // and 2..15 (BeginTriStrip, flame loop with negative,
    // in-range and >1 alpha clamps, ring wrap, EndTriStrip); BeginTriStrip unwinding and
    // mutating flames to zero (boost_flames early return); EndTriStrip unwinding. Not reached:
    // event delivery at the streamer/flame loop back edges (no fixture makes an event due: native
    // code charges no cycles and the old body stays far below the cycle budget).

    fn old_render(c: &mut Cpu) {
        ssx3_ee::s09::f_002e7a10__generated(c);
    }

    fn new_render(c: &mut Cpu) {
        a_c_speed_boost_streamer_fx_render(c);
    }

    #[test]
    fn c_speed_boost_streamer_fx_render_boundary() {
        fakes::boundary(old_render, new_render, 256, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002e_7a10, 0);
            c.pc = 0x002e_7a10;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            arm(c);
            c.hooks.miss = miss;

            let mut begin_cfg = 0u32;
            if seed % 37 == 0 {
                begin_cfg |= 1;
            }
            if seed % 41 == 0 {
                begin_cfg |= 2;
            }
            put32(c, CFG_BEGIN, begin_cfg);
            put32(c, CFG_END, (seed % 43 == 0) as u32);
            put32(
                c,
                CFG_DRAW_UNWIND,
                if seed % 31 == 0 {
                    1 + ((seed / 31) % 2) as u32
                } else {
                    0
                },
            );
            put32(c, CFG_MUTATE_VT, (seed % 23 == 0) as u32);
            put32(c, CFG_FX, FX);
            put32(c, CFG_PACKET, PACKET);
            put32(c, CFG_DRAW_COUNT, 0);
            put32(c, CFG_VT, VT);
            put32(c, CFG_NEW_DELTA, (r.next_u32() as i16 as i32 & !3) as u32);

            // Floats everywhere in the effect (including the flame ring), then the fields.
            for i in 0..0xecu32 {
                let v = if seed % 17 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                put32(c, FX + 4 * i, v);
            }
            put32(c, FX + BOOST_RIDER, RIDER);
            let count = if seed % 12 == 0 {
                0
            } else if seed % 29 == 1 {
                -1
            } else if seed % 13 == 0 {
                3 + (r.next_u32() % 3) as i32
            } else {
                1 + (r.next_u32() % 21) as i32
            };
            put32(c, FX + BOOST_COUNT, count as u32);
            let age = if seed % 7 == 1 {
                1.0f32
            } else if seed % 7 == 2 {
                3.0f32
            } else {
                3.0 + (r.next_u32() % 8) as f32
            };
            put32(c, FX + BOOST_FADE, age.to_bits());
            put32(
                c,
                FX + BOOST_FLAME_CLAMP,
                (0.5 + (r.next_u32() % 8) as f32).to_bits(),
            );
            let alpha = match seed % 16 {
                0 => -1.0f32,
                1 => -0.25f32,
                2 => 0.5f32,
                3 => 1.5f32,
                _ => 0.75f32,
            };
            put32(c, FX + BOOST_ALPHA, alpha.to_bits());
            put32(c, GAME_GP.wrapping_sub(GP_MIN_ALPHA), (-0.5f32).to_bits());
            put32(
                c,
                GAME_GP.wrapping_add(GP_BOOSTS_SHOWN),
                (seed % 5 != 2) as u32,
            );
            put32(c, FX + BOOST_TEXTURE, r.next_u32() % 8);
            let first = if count >= 2 && seed % 13 == 0 {
                0
            } else {
                r.next_u32() % 0x14
            };
            put32(c, FX + BOOST_FIRST, first);
            put32(c, FX + BOOST_POINTS, POINTS);
            for i in 0..0xa0u32 {
                let v = if seed % 19 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                put32(c, POINTS + 4 * i, v);
            }
            let flames = if seed % 4 == 0 {
                (r.next_u32() % 2) as i32
            } else {
                2 + (r.next_u32() % 14) as i32
            };
            put32(c, FX + BOOST_FLAMES, flames as u32);
            put32(c, FX + BOOST_FLAME_HEAD, r.next_u32() % FLAME_RING_COUNT);

            // Rider + model/bone tables.
            let (model, bones) = (RIDER + 0x1000, RIDER + 0x1100);
            put32(c, RIDER + RIDER_MODEL, model);
            put32(c, RIDER + RIDER_BONE, r.next_u32() % 4);
            put32(c, RIDER + 0x8a4, r.next_u32() % 4);
            c.note_block(bones, 0x100);
            put32(c, model + MODEL_SKEL, bones);
            put32(c, model + 0x34, bones + 0x100);
            for i in 0..0x80u32 {
                let v = if seed % 23 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                put32(c, bones + 4 * i, v);
            }
            for i in 0..4u32 {
                let v = if seed % 17 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(1.0)
                };
                put32(c, RIDER + RIDER_DIRECTION + 4 * i, v);
            }
            put32(c, GAME_GP.wrapping_sub(GP_WIDTH_SCALE), r.f32(8.0));

            // Renderer state, vtable and graphics manager.
            put32(c, GAME_GP.wrapping_sub(GP_GFX), GFX);
            for i in 0..0x80u32 {
                put32(c, GFX + 0xf00 + 4 * i, r.next_u32());
            }
            let top_index = (seed / 3) % 4;
            put32(c, GFX + GFX_GS_TOP, GS_STACK + GS_RECORD * top_index);
            for i in 0..0x40u32 {
                put32(c, GS_STACK + 4 * i, r.next_u32());
            }
            for i in 0..5u32 {
                put32(c, GS_DEFAULT + 4 * i, r.next_u32());
            }
            put32(c, GFX + GFX_VTABLE, VT);
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            put16(c, VT + DRAW_SLOT, delta as u16);
            put32(c, VT + DRAW_SLOT + 4, FAKE);
            put32(c, GAME_GP.wrapping_add(GP_GRAPHICS_MAN), GM);

            let high = (r.next_u32() as u64) << 32;
            c.g[A0][0] = high | FX as u64;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }
}
