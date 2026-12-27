//! `particle_21` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-21`): `DrawGlyphs` / `cPS2GraphicsMan_DrawString3D`.
//!
//! The graphics manager, font table, glyph records, glyph strings, colour, packet buffer, render
//! state and deferred-draw ring stay in guest RAM at their real layouts, reached through the named
//! offsets below. The only call is `PS2GraphicsMan_UpdateViewMatrices` (0x37d968), kept as a
//! register-level call by address with the whole `a0` lane so the call log matches the generated
//! twin.
//!
//! Floats: the two glyph layouts use [`FpuF32`] in the old FPU instruction order (`mul.s`,
//! `add.s`, `div.s`, `cvt.s.w`/`cvt.w.s`), and the mode-0 matrix transform and corner subtract/add
//! use [`VuF32`] in the old VU0 `mula`/`madda`/`madda`/`madd`/`sub`/`add` order. The final VU0
//! leftovers of the last mode-0 glyph (`VF3`..`VF8`, `VF12`, `ACC`) are published through
//! `ps2f::vu0_scratch`; Q and the VI/status registers are never written. The `mfc1`/`lw` sign
//! extensions in the packet coordinate/colour word packing are kept explicitly.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; the FPU
//! scratch registers left behind by the conversions/arithmetic; stale argument registers for the
//! view-matrix callee (it reads only `a0`; `f12`/`f13` stay untouched for the boundary log);
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz fixtures never
//! make an event due, while the old event checks remain at the same loop backs). Kernel services:
//! none.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::read_font;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(self)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cPS2GraphicsMan` fields.
const SELF_TOP: u32 = 0x0e84;
const SELF_CUR_VIEW: u32 = 0x10dc;
const SELF_RING: u32 = 0x18f0;
const SELF_BUF_ADDR: u32 = 0x5a00;
const SELF_SCALE_X: u32 = 0x6af0;
const SELF_SCALE_Y: u32 = 0x6b04;
const SELF_DEPTH_SCALE: u32 = 0x6b18;
const SELF_OFFSET_X: u32 = 0x6b20;
const SELF_OFFSET_Y: u32 = 0x6b24;
const SELF_DEPTH_OFFSET: u32 = 0x6b28;
const SELF_MATRIX: u32 = 0x6b30;
const SELF_TEX_READY: u32 = 0x6b90;
const SELF_VIEWS: u32 = 0x6d20;

/// `sView`: stride and the `mode` field.
const VIEW_STRIDE: u32 = 0x230;
const VIEW_MODE: u32 = 0x20;

/// `sPtRing` / `sPtRingEnt` (a `0x69cc8`-byte layout).
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_KEY: u32 = 0x69cc0;
const RING_FLAGS: u32 = 0x69cc4;
const RING_CAPACITY: i32 = 0x0a28;
const ENTRY_RS: u32 = 0x00;
const ENTRY_BUF: u32 = 0x14;
const ENTRY_NEXT: u32 = 0x18;
const ENTRY_KEY: u32 = 0x1c;
const ENTRY_FLAG: u32 = 0x1e;
const RENDER_STATE_FLAGS: u32 = 0x08;
const RENDER_STATE_TEX: u32 = 0x10;
const UNCACHED: u32 = 0x3000_0000;

/// `sGlyph8808` layout (`0x0c` bytes).
const GLYPH_STRIDE: i32 = 0x0c;
const GLYPH_W: u32 = 0x02;
const GLYPH_H: u32 = 0x03;
const GLYPH_U: u32 = 0x04;
const GLYPH_V: u32 = 0x06;
const GLYPH_ADV: u32 = 0x08;
const GLYPH_XOFF: u32 = 0x09;
const GLYPH_YOFF: u32 = 0x0a;

/// Packet/loop constants.
const HALF_F32: u32 = 0x3f00_0000;
const SCALE_204_F32: u32 = 0x434c_0000;
const SCALE_128_F32: u32 = 0x4300_0000;
const CHAR_HEAD_MODE1: u32 = 0x0037_88e0;
const BIN_HEAD_MODE1: u32 = 0x0037_8938;
const CHAR_HEAD_MODE0: u32 = 0x0037_8b58;
const BIN_HEAD_MODE0: u32 = 0x0037_8bb0;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

/// Read eight bytes without alignment requirements (the old `ldl`/`ldr` pair).
fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut b = [0u8; 8];
    for (i, byte) in b.iter_mut().enumerate() {
        *byte = c.bus.read8(a.wrapping_add(i as u32));
    }
    u64::from_le_bytes(b)
}

/// Write eight bytes without alignment requirements (the old `sdl`/`sdr` pair).
fn wr64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let b = v.to_le_bytes();
    for (i, byte) in b.into_iter().enumerate() {
        c.bus.write8(a.wrapping_add(i as u32), byte);
    }
}

fn to_vec4(v: [VuF32; 4]) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn read_row(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// `Find8808`: direct table lookup for `first <= c <= last`, binary search above `last`, returning
/// `0` below `first` and `font->def` when the search misses. `bin_head` is the event back-edge
/// address of the copy of the loop that is running.
fn find_glyph(c: &mut Cpu, font: u32, ch: u8, bin_head: u32) -> u32 {
    let cval = ch as i32;
    let (first, last, table, count, default) = read_font(c, font, |f| {
        (
            f.first_code,
            f.last_linear_code,
            f.glyphs,
            f.num_glyphs,
            f.missing_glyph,
        )
    });
    if (cval as i64) < (first as i64) {
        return 0;
    }
    if !((last as i64) < (cval as i64)) {
        let v1 = cval.wrapping_mul(GLYPH_STRIDE) as u32;
        let t2 = first.wrapping_mul(GLYPH_STRIDE) as u32;
        let v0 = table.wrapping_add(v1);
        return v0.wrapping_sub(t2);
    }
    let mut lo = last.wrapping_sub(first);
    let mut hi = count;
    loop {
        let mid = lo.wrapping_add(hi) >> 1;
        let addr = table.wrapping_add(mid.wrapping_mul(GLYPH_STRIDE) as u32);
        let code = c.lhu(addr) as u32;
        if (cval as u32) == code {
            return addr;
        }
        if (cval as i64) < (code as i64) {
            hi = mid;
        } else {
            lo = mid.wrapping_add(1);
        }
        if lo < hi {
            if event_due(c) {
                deliver_event_here(c, bin_head);
            }
            continue;
        }
        return default;
    }
}

/// The sign-extended `mfc1`/`lw` word used in the packet word packing.
#[inline]
fn sxw(v: i32) -> u64 {
    sx(v as u32)
}

/// `Bits(uv0) | Bits(uv1) << 32` as the old `mfc1`/`lw` sign-extension produces it.
#[inline]
fn pack_uv(u: FpuF32, v: FpuF32) -> u64 {
    sx(u.0) | ((v.0 as u64) << 32)
}

/// `(int)x | ((int)y << 16) | ((int)z << 32)` with the old sign-extending word moves.
#[inline]
fn pack_xyz(x: FpuF32, y: FpuF32, z: FpuF32) -> u64 {
    sxw(x.to_i32()) | (sxw(y.to_i32()) << 16) | (sxw(z.to_i32()) << 32)
}

// --- DrawGlyphs (0x00378808). ------------------------------------------------------------------

/// `void cPS2GraphicsMan_DrawString3D(cPS2GraphicsMan* self, cFont* font, const char* text,
/// const float* color, f12 x, f13 y, f14 sx, f15 sy, f16 su, f17 sv, f18 z)` (0x00378808):
/// refresh the view matrices when stale and emit one glyph quad per found glyph in two layouts
/// (mode != 0: screen-space corners with `vz`; mode 0: projected corners), then write the VIF
/// packet header, advance `bufAddr` and queue a deferred-draw ring entry while there is room.
pub fn draw_glyphs(
    c: &mut Cpu,
    gfx_lane: u64,
    font_ptr: u32,
    text_ptr: u32,
    color_ptr: u32,
    x: FpuF32,
    y: FpuF32,
    sx_arg: FpuF32,
    sy_arg: FpuF32,
    su: FpuF32,
    sv: FpuF32,
    z: FpuF32,
) -> R<()> {
    let gfx = gfx_lane as u32;
    if c.lw(gfx.wrapping_add(SELF_TEX_READY)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [gfx_lane, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let buf = c.lw(gfx.wrapping_add(SELF_BUF_ADDR)) as u32;
    let p = buf | UNCACHED;
    let mut q = p.wrapping_add(0x50);
    let mut nloop: u32 = 0;

    let cur_view = c.lw(gfx.wrapping_add(SELF_CUR_VIEW)) as u32;
    let view = gfx
        .wrapping_add(cur_view.wrapping_mul(VIEW_STRIDE))
        .wrapping_add(SELF_VIEWS);
    let mode = c.lw(view.wrapping_add(VIEW_MODE)) as u32;
    let mut x = x;

    if mode != 0 {
        let vz = (FpuF32(rd32(c, gfx.wrapping_add(SELF_DEPTH_SCALE))) * z)
            + FpuF32(rd32(c, gfx.wrapping_add(SELF_DEPTH_OFFSET)));
        let mut s = text_ptr;
        let first_byte = c.bus.read8(s);
        if first_byte != 0 {
            let mut ch = first_byte;
            loop {
                let glyph = find_glyph(c, font_ptr, ch, BIN_HEAD_MODE1);
                s = s.wrapping_add(1);
                if glyph != 0 {
                    nloop = nloop.wrapping_add(1);
                    let g_v = c.bus.read16(glyph.wrapping_add(GLYPH_V)) as i32;
                    let g_u = c.bus.read16(glyph.wrapping_add(GLYPH_U)) as i32;
                    let f3 = FpuF32(rd32(c, gfx.wrapping_add(SELF_SCALE_X)));
                    let f5 = FpuF32(rd32(c, gfx.wrapping_add(SELF_SCALE_Y)));
                    let f4 = FpuF32(rd32(c, gfx.wrapping_add(SELF_OFFSET_X)));
                    let f6 = FpuF32(rd32(c, gfx.wrapping_add(SELF_OFFSET_Y)));
                    let uv0_0 = FpuF32::from_i32(g_u) * su;
                    let uv0_1 = FpuF32::from_i32(g_v) * sv;
                    let w = c.bus.read8(glyph.wrapping_add(GLYPH_W)) as i32;
                    let h = c.bus.read8(glyph.wrapping_add(GLYPH_H)) as i32;
                    let u2 = c.bus.read16(glyph.wrapping_add(GLYPH_U)) as i32;
                    let v2 = c.bus.read16(glyph.wrapping_add(GLYPH_V)) as i32;
                    let uv1_0 = FpuF32::from_i32(u2.wrapping_add(w)) * su;
                    let uv1_1 = FpuF32::from_i32(v2.wrapping_add(h)) * sv;

                    let xoff = c.bus.read8(glyph.wrapping_add(GLYPH_XOFF)) as i8 as i32;
                    let yoff = c.bus.read8(glyph.wrapping_add(GLYPH_YOFF)) as i8 as i32;
                    let t = FpuF32::from_i32(xoff) * sx_arg;
                    let t = x + t;
                    let t = t * f3;
                    let ax = t + f4;
                    let t = FpuF32::from_i32(yoff) * sy_arg;
                    let t = y + t;
                    let t = t * f5;
                    let ay = t + f6;
                    let bx = ax + ((FpuF32::from_i32(w) * sx_arg) * f3);
                    let by = ay + ((FpuF32::from_i32(h) * sy_arg) * f5);

                    c.sd(q, pack_uv(uv0_0, uv0_1));
                    c.sd(q.wrapping_add(0x08), pack_xyz(ax, ay, FpuF32(vz.0)));
                    c.sd(q.wrapping_add(0x10), pack_uv(uv1_0, uv1_1));
                    c.sd(q.wrapping_add(0x18), pack_xyz(bx, by, FpuF32(vz.0)));
                    q = q.wrapping_add(0x20);

                    let adv = c.bus.read8(glyph.wrapping_add(GLYPH_ADV)) as i8 as i32;
                    x = x + FpuF32::from_i32(adv) * sx_arg;
                }
                let next_byte = c.bus.read8(s);
                if next_byte == 0 {
                    break;
                }
                ch = next_byte;
                if event_due(c) {
                    deliver_event_here(c, CHAR_HEAD_MODE1);
                }
            }
        }
    } else {
        let half = FpuF32(HALF_F32);
        let matrix = gfx.wrapping_add(SELF_MATRIX);
        let mut s = text_ptr;
        let first_byte = c.bus.read8(s);
        if first_byte != 0 {
            let mut ch = first_byte;
            loop {
                let glyph = find_glyph(c, font_ptr, ch, BIN_HEAD_MODE0);
                s = s.wrapping_add(1);
                if glyph != 0 {
                    nloop = nloop.wrapping_add(1);
                    let g_u = c.bus.read16(glyph.wrapping_add(GLYPH_U)) as i32;
                    let g_v = c.bus.read16(glyph.wrapping_add(GLYPH_V)) as i32;
                    let uv0_0 = FpuF32::from_i32(g_u) * su;
                    let uv0_1 = FpuF32::from_i32(g_v) * sv;

                    let w = c.bus.read8(glyph.wrapping_add(GLYPH_W)) as i32;
                    let h = c.bus.read8(glyph.wrapping_add(GLYPH_H)) as i32;
                    let u2 = c.bus.read16(glyph.wrapping_add(GLYPH_U)) as i32;
                    let v2 = c.bus.read16(glyph.wrapping_add(GLYPH_V)) as i32;
                    let uv1_0 = FpuF32::from_i32(u2.wrapping_add(w)) * su;
                    let uv1_1 = FpuF32::from_i32(v2.wrapping_add(h)) * sv;

                    let size0 = (FpuF32::from_i32(w) * sx_arg) * half;
                    let size1 = (FpuF32::from_i32(h) * sy_arg) * half;

                    let xoff = c.bus.read8(glyph.wrapping_add(GLYPH_XOFF)) as i8 as i32;
                    let yoff = c.bus.read8(glyph.wrapping_add(GLYPH_YOFF)) as i8 as i32;
                    let t = FpuF32::from_i32(xoff) * sx_arg;
                    let t = x + t;
                    let pos_x = t + size0;
                    let t = FpuF32::from_i32(yoff) * sy_arg;
                    let t = y + t;
                    let pos_y = t + size1;

                    let rows = [
                        read_row(c, matrix),
                        read_row(c, matrix.wrapping_add(0x10)),
                        read_row(c, matrix.wrapping_add(0x20)),
                        read_row(c, matrix.wrapping_add(0x30)),
                    ];
                    let pos_v = [VuF32(pos_x.0), VuF32(pos_y.0), VuF32(z.0), VuF32::ONE];
                    let mut acc = [VuF32::ZERO; 4];
                    let mut vh = [VuF32::ZERO; 4];
                    for l in 0..4 {
                        let a0 = rows[0][l] * pos_v[0];
                        let a1 = VuF32::madd(a0, rows[1][l], pos_v[1]);
                        let a2 = VuF32::madd(a1, rows[2][l], pos_v[2]);
                        acc[l] = a2;
                        vh[l] = VuF32::madd(a2, rows[3][l], pos_v[3]);
                    }

                    let f_scale_x = FpuF32(rd32(c, gfx.wrapping_add(SELF_SCALE_X)));
                    let scale_x_size = f_scale_x * size0;
                    let f_scale_y = FpuF32(rd32(c, gfx.wrapping_add(SELF_SCALE_Y)));
                    let inv = FpuF32::ONE.div(FpuF32(vh[3].0));
                    let scale_y_size = f_scale_y * size1;
                    let vx = FpuF32(vh[0].0) * inv;
                    let vy = FpuF32(vh[1].0) * inv;
                    let dx = scale_x_size * inv;
                    let dy = scale_y_size * inv;

                    let v_scaled = [VuF32(vx.0), VuF32(vy.0), VuF32(vh[2].0), VuF32(inv.0)];
                    let d = [VuF32(dx.0), VuF32(dy.0), VuF32::ZERO, VuF32::ZERO];
                    let a = [
                        v_scaled[0] - d[0],
                        v_scaled[1] - d[1],
                        v_scaled[2] - d[2],
                        v_scaled[3] - d[3],
                    ];
                    let b = [
                        v_scaled[0] + d[0],
                        v_scaled[1] + d[1],
                        v_scaled[2] + d[2],
                        v_scaled[3] + d[3],
                    ];
                    vu0_scratch::set_vf(c, 3, 0b1111, to_vec4(v_scaled));
                    vu0_scratch::set_vf(c, 4, 0b1111, to_vec4(d));
                    vu0_scratch::set_vf(c, 5, 0b1111, to_vec4(b));
                    vu0_scratch::set_vf(c, 6, 0b1111, to_vec4(rows[2]));
                    vu0_scratch::set_vf(c, 7, 0b1111, to_vec4(rows[3]));
                    vu0_scratch::set_vf(c, 8, 0b1111, to_vec4(pos_v));
                    vu0_scratch::set_vf(c, 12, 0b1111, to_vec4(vh));
                    vu0_scratch::set_acc(c, 0b1111, to_vec4(acc));

                    let azw = FpuF32(a[2].0) * FpuF32(a[3].0);
                    let bzw = FpuF32(b[2].0) * FpuF32(b[3].0);
                    c.sd(q, pack_uv(uv0_0, uv0_1));
                    c.sd(
                        q.wrapping_add(0x08),
                        pack_xyz(FpuF32(a[0].0), FpuF32(a[1].0), azw),
                    );
                    c.sd(q.wrapping_add(0x10), pack_uv(uv1_0, uv1_1));
                    c.sd(
                        q.wrapping_add(0x18),
                        pack_xyz(FpuF32(b[0].0), FpuF32(b[1].0), bzw),
                    );
                    q = q.wrapping_add(0x20);

                    let adv = c.bus.read8(glyph.wrapping_add(GLYPH_ADV)) as i8 as i32;
                    x = x + FpuF32::from_i32(adv) * sx_arg;
                }
                let next_byte = c.bus.read8(s);
                if next_byte == 0 {
                    break;
                }
                ch = next_byte;
                if event_due(c) {
                    deliver_event_here(c, CHAR_HEAD_MODE0);
                }
            }
        }
    }

    // Packet header and colour word.
    let n2 = nloop.wrapping_shl(1);
    let p0 = sx(n2.wrapping_add(4)) | 0x1000_0000;
    let p3 = ((sx(n2.wrapping_add(3)) | 0x5000_0000) << 32) as u64;
    let p8 = sx(nloop) | 0x8000 | (0x8800u64 << 47);
    c.sd(p.wrapping_add(0x30), 0x56);
    c.sd(p, p0);
    c.sd(p.wrapping_add(0x18), p3);
    c.sd(p.wrapping_add(0x20), 0x2400_0000_0000_0001);
    c.sd(p.wrapping_add(0x28), 0x10);
    c.sd(p.wrapping_add(0x08), 0);
    c.sd(p.wrapping_add(0x10), 0);

    let next = q & 0x0fff_ffff;
    let scale204 = FpuF32(SCALE_204_F32);
    let scale128 = FpuF32(SCALE_128_F32);
    // The colour may be a font's (`cFont+0x40`/`+0x50`): read it through the typed object's bytes.
    let [w0, w1, w2, w3] = c.peek_span(color_ptr, 16, |c| {
        [
            rd32(c, color_ptr),
            rd32(c, color_ptr.wrapping_add(4)),
            rd32(c, color_ptr.wrapping_add(8)),
            rd32(c, color_ptr.wrapping_add(0x0c)),
        ]
    });
    let c2 = FpuF32(w2) * scale204;
    let c3 = FpuF32(w3) * scale204;
    let c1 = FpuF32(w1) * scale204;
    let c0 = FpuF32(w0) * scale128;
    let p7 = sxw(c1.to_i32())
        | (sxw(c2.to_i32()) << 8)
        | (sxw(c3.to_i32()) << 16)
        | (sxw(c0.to_i32()) << 24)
        | (0x3f80_0000u64 << 32);
    c.sd(p.wrapping_add(0x48), 0x5252);
    c.sd(p.wrapping_add(0x40), p8);
    c.sd(p.wrapping_add(0x38), p7);
    c.sw(
        gfx.wrapping_add(SELF_BUF_ADDR),
        next.wrapping_add(0x10) as u64,
    );

    // Queue the deferred-draw ring entry.
    let ring = c.lw(gfx.wrapping_add(SELF_RING)) as u32;
    let count0 = c.lw(ring.wrapping_add(RING_COUNT)) as i32;
    let rs = c.lw(gfx.wrapping_add(SELF_TOP)) as u32;
    if count0 < RING_CAPACITY {
        let rs_flags = rd32(c, rs.wrapping_add(RENDER_STATE_FLAGS));
        let ring_flags = rd32(c, ring.wrapping_add(RING_FLAGS));
        c.sw(
            rs.wrapping_add(RENDER_STATE_FLAGS),
            ((rs_flags & !0x1f) | (ring_flags & 0x1f)) as u64,
        );
        let count = c.lw(ring.wrapping_add(RING_COUNT)) as u32;
        let key = c.lw(ring.wrapping_add(RING_KEY)) as u32;
        let entry =
            (ring.wrapping_add(RING_ENTRIES) | UNCACHED).wrapping_add(count.wrapping_shl(7));
        c.sw(ring.wrapping_add(RING_COUNT), count.wrapping_add(1) as u64);
        let q0 = rd64_unaligned(c, rs);
        let q1 = rd64_unaligned(c, rs.wrapping_add(8));
        let last = rd32(c, rs.wrapping_add(RENDER_STATE_TEX));
        wr64_unaligned(c, entry.wrapping_add(ENTRY_RS), q0);
        wr64_unaligned(c, entry.wrapping_add(ENTRY_RS + 8), q1);
        c.sw(entry.wrapping_add(RENDER_STATE_TEX), last as u64);
        c.sw(entry.wrapping_add(ENTRY_BUF), buf as u64);
        c.sw(entry.wrapping_add(ENTRY_NEXT), next as u64);
        c.sh(entry.wrapping_add(ENTRY_KEY), key as u64);
        c.sh(entry.wrapping_add(ENTRY_FLAG), 0);
    }
    Ok(())
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_draw_glyphs(c: &mut Cpu) {
    let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
    let r = draw_glyphs(
        c,
        arg64(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        farg(c, 0),
        farg(c, 1),
        farg(c, 2),
        farg(c, 3),
        farg(c, 4),
        farg(c, 5),
        farg(c, 6),
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0037_8808, a_draw_glyphs, "DrawGlyphs")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    /// `sFontRes8808` fields.
    const FONT_COUNT: u32 = 0x00;
    const FONT_TABLE: u32 = 0x04;
    const FONT_DEF: u32 = 0x08;
    const FONT_FIRST: u32 = 0x0c;
    const FONT_LAST: u32 = 0x10;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::*;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_21`).
    const GATE: u32 = DATA + 0x39e0;
    const MAGIC: u32 = 0x5e25_002f;

    /// Private fixture window `DATA+0x128_0000..DATA+0x12c_0000`; the live deferred-draw ring
    /// (`DEFER_MAN`, `0x69cc8` bytes) is seeded at its documented allocation because its layout
    /// spans more than the private window.
    const F: u32 = DATA + 0x128_0000;
    const FONT: u32 = F + 0x100;
    const TABLE: u32 = F + 0x300;
    const DEF_GLYPH: u32 = F + 0x400;
    const TEXT: u32 = F + 0x500;
    const COLOR: u32 = F + 0x600;
    const TOP: u32 = F + 0x800;
    const SELF: u32 = F + 0x1000;
    const BUF: u32 = F + 0x1_0000;
    const DEFER_MAN: u32 = 0x0080_95f0;

    fn fake_update_view(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view,
                prev_cell(fake_update_view),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, 0x0037_8808, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn write_glyph(c: &mut Cpu, r: &mut Rng, at: u32, code: u16) {
        c.bus.write16(at, code);
        let w = match r.next_u32() % 4 {
            0 => 0u8,
            1 => 1 + (r.next_u32() % 40) as u8,
            2 => 128 + (r.next_u32() % 120) as u8,
            _ => (r.next_u32() & 0xff) as u8,
        };
        let h = match r.next_u32() % 4 {
            0 => 0u8,
            1 => 1 + (r.next_u32() % 40) as u8,
            2 => 128 + (r.next_u32() % 120) as u8,
            _ => (r.next_u32() & 0xff) as u8,
        };
        c.bus.write8(at.wrapping_add(GLYPH_W), w);
        c.bus.write8(at.wrapping_add(GLYPH_H), h);
        c.bus.write16(at.wrapping_add(GLYPH_U), r.next_u32() as u16);
        c.bus.write16(at.wrapping_add(GLYPH_V), r.next_u32() as u16);
        c.bus.write8(at.wrapping_add(GLYPH_ADV), r.next_u32() as u8);
        c.bus
            .write8(at.wrapping_add(GLYPH_XOFF), r.next_u32() as u8);
        c.bus
            .write8(at.wrapping_add(GLYPH_YOFF), r.next_u32() as u8);
        c.bus.write8(at.wrapping_add(0x0b), r.next_u32() as u8);
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed);

        // Graphics manager fields (some random matrix/scale values, live pointers).
        fill(c, &mut r, SELF, 0x7800 / 4);
        c.bus.write32(
            SELF.wrapping_add(SELF_TEX_READY),
            if seed % 3 == 0 { 0 } else { 1 },
        );
        let view_idx = seed % 3;
        c.bus.write32(SELF.wrapping_add(SELF_CUR_VIEW), view_idx);
        let view = SELF
            .wrapping_add(view_idx.wrapping_mul(VIEW_STRIDE))
            .wrapping_add(SELF_VIEWS);
        let mode = if (seed / 9) % 2 == 0 {
            0
        } else {
            1 + (seed % 4)
        };
        c.bus.write32(view.wrapping_add(VIEW_MODE), mode);
        c.bus.write32(SELF.wrapping_add(SELF_BUF_ADDR), BUF);
        c.bus.write32(SELF.wrapping_add(SELF_TOP), TOP);
        c.bus.write32(SELF.wrapping_add(SELF_RING), DEFER_MAN);
        for off in [
            SELF_SCALE_X,
            SELF_SCALE_Y,
            SELF_DEPTH_SCALE,
            SELF_OFFSET_X,
            SELF_OFFSET_Y,
            SELF_DEPTH_OFFSET,
        ] {
            c.bus.write32(SELF.wrapping_add(off), r.edge_f32());
        }
        for i in 0..16u32 {
            c.bus
                .write32(SELF.wrapping_add(SELF_MATRIX + 4 * i), r.edge_f32());
        }

        // Packet buffer initial bytes.
        fill(c, &mut r, BUF, 0x200 / 4);

        // Font and glyph table: direct [2, 3], binary [5, 7], default pointer varied.
        c.bus.write32(FONT.wrapping_add(FONT_COUNT), 4);
        c.bus.write32(FONT.wrapping_add(FONT_TABLE), TABLE);
        c.bus.write32(
            FONT.wrapping_add(FONT_DEF),
            if (seed / 2) % 5 == 0 { 0 } else { DEF_GLYPH },
        );
        c.bus.write32(FONT.wrapping_add(FONT_FIRST), 2);
        c.bus.write32(FONT.wrapping_add(FONT_LAST), 3);
        for (i, code) in [2u16, 3, 5, 7].into_iter().enumerate() {
            write_glyph(c, &mut r, TABLE.wrapping_add(0x0c * i as u32), code);
        }
        let def_code = r.next_u32() as u16;
        write_glyph(c, &mut r, DEF_GLYPH, def_code);

        // Text patterns covering empty, direct, binary found/not-found, default and high bytes.
        let patterns: &[&[u8]] = &[
            &[0],
            &[2, 0],
            &[4, 0],
            &[5, 0],
            &[7, 0],
            &[2, 3, 0],
            &[0xff, 2, 0],
            &[2, 4, 5, 0],
            &[1, 6, 9, 0],
        ];
        let pat = patterns[(seed as usize) % patterns.len()];
        fill(c, &mut r, TEXT, 0x20 / 4);
        for (i, b) in pat.iter().enumerate() {
            c.bus.write8(TEXT.wrapping_add(i as u32), *b);
        }
        c.bus.write8(TEXT.wrapping_add(pat.len() as u32), 0);

        // Colour components, including negative and saturating values.
        let colors: [[f32; 4]; 5] = [
            [0.25, 0.5, 0.75, 1.0],
            [-0.0, -0.5, -1.0, -2.5],
            [1000.0, -1000.0, 300.5, -300.5],
            [0.0, 1.0, 255.999, 0.0001],
            [2.0, 0.125, 100.0, 0.5],
        ];
        let col = colors[((seed / 4) as usize) % colors.len()];
        for i in 0..4 {
            let bits = if (seed / 7) % 5 == 4 {
                r.edge_f32()
            } else {
                col[i].to_bits()
            };
            c.bus.write32(COLOR.wrapping_add(4 * i as u32), bits);
        }

        // Render state and deferred ring (live allocation).
        fill(c, &mut r, TOP, 0x20 / 4);
        let count = match (seed / 6) % 5 {
            0 => 0u32,
            1 => 1u32,
            2 => 2599u32,
            3 => 2600u32,
            _ => 3000u32,
        };
        c.bus.write32(DEFER_MAN.wrapping_add(RING_COUNT), count);
        c.bus
            .write32(DEFER_MAN.wrapping_add(RING_KEY), r.next_u32());
        c.bus
            .write32(DEFER_MAN.wrapping_add(RING_FLAGS), r.next_u32());

        // Call arguments, whole 64-bit a0 with high bits varied, and incoming f12..f18.
        let high = match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        };
        c.g[A0][0] = high | SELF as u64;
        c.g[A1][0] = FONT as u64;
        c.g[A2][0] = TEXT as u64;
        c.g[A3][0] = COLOR as u64;
        for i in 0..7 {
            let bits = r.edge_f32();
            c.f[12 + i] = bits;
        }
    }

    // DrawGlyphs boundary.
    // Branches reached over 64 seeds:
    // - texReady zero (calls UpdateViewMatrices through the wrapper) and non-zero (no call);
    // - view mode non-zero and zero (both glyph layouts);
    // - empty text; glyph lookup below first (null), direct table index, binary search found,
    //   binary c<code / c>code steps, search miss with default glyph null and non-null, high-byte
    //   character; multiple glyphs advancing x and q;
    // - glyph fields w/h zero/high/normal, negative/positive xoff/yoff/adv;
    // - ring count 0/1/2599 (entry queued) and 2600/3000 (skipped); ring flags/key;
    // - colour positive/negative/saturating values; mode-0 division and VU transform with edge
    //   matrix/scale/float values; whole a0 high halves.
    #[test]
    fn draw_glyphs_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00378808__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_draw_glyphs(c);
        }
        let setup = |c: &mut Cpu, seed: u32| {
            c.pc = 0x0037_8808;
            setup(c, seed);
        };
        fakes::boundary(old_entry, new_entry, 64, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_entry,
            new_entry,
            16,
            1,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }
}
