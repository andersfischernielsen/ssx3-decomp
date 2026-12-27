//! `particle_22` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-22`): `PS2GraphicsMan_DrawGlyphsW` (vtable slot `DrawGlyphsW`), the
//! wide-string glyph layout that builds one sprite-stream block (flat screen-space quads in a
//! nonzero view-projection mode, VU0-projected quads in mode zero) and queues it in the deferred
//! draw ring.
//!
//! The graphics manager, its screen matrix/world matrix, its view stack, the font table, the
//! deferred ring, the current render state and the sprite-stream manager all stay in guest RAM
//! at their original layouts, reached through the named offsets below. Calls into code that is
//! still register-level (the matrix refresh, the stream block begin/end) stay `gcall` calls by
//! address, so the call logs match the generated bodies'.
//!
//! Floats: all glyph math runs on [`FpuF32`] in the old `mul.s`/`add.s`/`div.s`/`cvt` operation
//! order; the VU0 matrix multiply and the corner subtract/add run on [`VuF32`] in the old lane
//! order, and the final VU0 leftovers (VF3..VF8, VF12 and ACC) are published through
//! `vu0_scratch` because later VU0 users may see them. Packet packing reproduces the old 64-bit
//! sign-extending shifts of `mfc1`/`lw` results, and the draw-state snapshot copies its 0x14 bytes
//! read-before-write (matching the old `ldl`/`ldr` + `sdl`/`sdr` unaligned pairs).
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved registers, stale
//! argument registers for callees that ignore them, FPU/GPR leftovers, the incidental `v0` of
//! this void path, and event back-edge delivery timing (native code charges no cycles, so the
//! 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg, farg};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::read_font;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(self)` (0x37d968): refreshes the screen/world matrices when
/// `self->texReady == 0`.
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `SprStream_BeginBlock(stream, buf, -1, 0)` (0x38f460): opens a sprite-stream block.
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, q, 4)` (0x38f668): closes the block and returns `next`.
const SPR_STREAM_END_BLOCK_ALIGNED: u32 = 0x0038_f668;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The value of `gp` the game runs with.
const GP_BASE: u32 = 0x004a_30f0;
/// `gp + 0x1384`: the sprite-stream manager (`D_004A4474`).
const GP_SPR_STREAM: u32 = 0x1384;

/// `cPS2GraphicsMan` fields.
const GM_CUR_STATE: u32 = 0xe84; // RenderState* top
const GM_VIEW_DEPTH: u32 = 0x10dc; // curView
const GM_DEFER_MAN: u32 = 0x18f0; // ring
const GM_BUF_ADDR: u32 = 0x5a00; // bufAddr / VifBuff write cursor
const GM_F6AF0: u32 = 0x6af0; // screenMatrix element [0] (x scale)
const GM_F6B04: u32 = 0x6b04; // screenMatrix element [5] (y scale)
const GM_F6B18: u32 = 0x6b18; // screenMatrix element [10]
const GM_F6B20: u32 = 0x6b20; // screenMatrix element [12] (x offset)
const GM_F6B24: u32 = 0x6b24; // screenMatrix element [13] (y offset)
const GM_F6B28: u32 = 0x6b28; // screenMatrix element [14]
const GM_SCREEN_WORLD: u32 = 0x6b30; // m6B30, 4x4 matrix
const GM_TEX_READY: u32 = 0x6b90; // matricesValid (0 = dirty)
const GM_VIEWS: u32 = 0x6d20; // viewStack
const VIEW_STRIDE: u32 = 0x230;
const VIEW_MODE: u32 = 0x20; // projection type (0 = VU0-projected)

/// `sGlyph9028` (12-byte record): code, w/h bytes, u/v words, adv/xoff/yoff signed bytes.
const GLYPH_SIZE: u32 = 12;
const GLYPH_W: u32 = 0x02;
const GLYPH_H: u32 = 0x03;
const GLYPH_U: u32 = 0x04;
const GLYPH_V: u32 = 0x06;
const GLYPH_ADV: u32 = 0x08;
const GLYPH_XOFF: u32 = 0x09;
const GLYPH_YOFF: u32 = 0x0a;

/// `cPS2DeferManager` fields and the uncached accelerated alias.
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_CAPACITY: i64 = 2600;
const RING_MATRIX_INDEX: u32 = 0x69cc0;
const RING_SCISSOR_INDEX: u32 = 0x69cc4;
const RING_ENTRY_BUF: u32 = 0x14;
const RING_ENTRY_NEXT: u32 = 0x18;
const RING_ENTRY_KEY: u32 = 0x1c;
const RING_ENTRY_FLAG: u32 = 0x1e;
const RS_W2: u32 = 0x08;
const UNCACHED_ACCEL: u32 = 0x3000_0000;

/// Loop heads for back-edge event delivery.
const SCREEN_TEXT_HEAD: u32 = 0x0037_9110;
const SCREEN_SEARCH_HEAD: u32 = 0x0037_9168;
const PROJECTED_TEXT_HEAD: u32 = 0x0037_9388;
const PROJECTED_SEARCH_HEAD: u32 = 0x0037_93e0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rd16u(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

#[inline]
fn rd8u(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

#[inline]
fn rd8s(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as i32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wr64(c: &mut Cpu, a: u32, v: u64) {
    c.sd(a, v);
}

/// Sign-extend a 32-bit integer bit pattern into a 64-bit GPR image (the old `sx`).
#[inline]
fn sext_i32(v: i32) -> u64 {
    v as i64 as u64
}

/// Sign-extend raw 32-bit float bits as `mfc1`/`lw` leave them in a GPR.
#[inline]
fn sext_bits(v: u32) -> u64 {
    v as i32 as i64 as u64
}

/// Pack two UV words as `Bits_CF0(x) | Bits_CF0(y) << 32` with the old 64-bit sign extension.
#[inline]
fn pack_uv(x: u32, y: u32) -> u64 {
    let v1 = sext_bits(x);
    let v0 = sext_bits(y) << 32;
    v1 | v0
}

/// Pack x/y/z integer words as `(int)a.x | (int)a.y << 16 | (int)a.z << 32`.
#[inline]
fn pack_xyz(ax: i32, ay: i32, az: i32) -> u64 {
    let v0 = sext_i32(ay) << 16;
    let v0 = sext_i32(ax) | v0;
    let v1 = sext_i32(az) << 32;
    v0 | v1
}

/// `Find9028(font, code)`: direct index in [first, last], binary search above last, the default
/// glyph for a miss (0 if the font has none), and 0 below first.
fn find_glyph(c: &mut Cpu, font: u32, code: u32, search_head: u32) -> u32 {
    let (first, last, table, count, default) = read_font(c, font, |f| {
        (
            f.first_code as i64 as u64,
            f.last_linear_code as i64 as u64,
            f.glyphs,
            f.num_glyphs,
            f.missing_glyph,
        )
    });
    if (code as i64) < (first as i64) {
        return 0;
    }
    if (last as i64) < (code as i64) {
        let mut lo = ((last as u32).wrapping_sub(first as u32)) as i32;
        let mut hi = count;
        let mut sum = lo.wrapping_add(hi);
        loop {
            let mid = sum >> 1;
            let ptr = table.wrapping_add((mid as u32).wrapping_mul(GLYPH_SIZE));
            let pcode = c.lhu(ptr) as u32;
            if code == pcode {
                return ptr;
            }
            if (code as i64) < (pcode as i64) {
                hi = mid;
            } else {
                lo = mid.wrapping_add(1);
            }
            let more = lo < hi;
            sum = lo.wrapping_add(hi);
            if !more {
                return default;
            }
            if event_due(c) {
                deliver_event_here(c, search_head);
            }
        }
    } else {
        let code_bytes = code.wrapping_mul(GLYPH_SIZE);
        let first_bytes = (first as u32).wrapping_mul(GLYPH_SIZE);
        table.wrapping_add(code_bytes).wrapping_sub(first_bytes)
    }
}

/// Read one 16-byte VU0 qword load (`lqc2`) as four lanes.
fn read_vf(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// Publish the final VU0 leftovers of one VU0-projected glyph: VF3 = v, VF4 = d, VF5 = b,
/// VF6/VF7 = matrix rows 2/3, VF8 = pos, VF12 = raw matrix product and ACC after the third
/// MAC step.
fn leave_vu(
    c: &mut Cpu,
    pos: [VuF32; 4],
    v: [VuF32; 4],
    d: [VuF32; 4],
    b: [VuF32; 4],
    row2: [VuF32; 4],
    row3: [VuF32; 4],
    raw_v: [VuF32; 4],
    acc: [VuF32; 4],
) {
    fn set(c: &mut Cpu, reg: usize, v: [VuF32; 4]) {
        vu0_scratch::set_vf(
            c,
            reg,
            0b1111,
            Vec4 {
                x: v[0],
                y: v[1],
                z: v[2],
                w: v[3],
            },
        );
    }
    set(c, 3, v);
    set(c, 4, d);
    set(c, 5, b);
    set(c, 6, row2);
    set(c, 7, row3);
    set(c, 8, pos);
    set(c, 12, raw_v);
    vu0_scratch::set_acc(
        c,
        0b1111,
        Vec4 {
            x: acc[0],
            y: acc[1],
            z: acc[2],
            w: acc[3],
        },
    );
}

// --- PS2GraphicsMan_DrawGlyphsW (0x00379028). --------------------------------------------------

/// `void PS2GraphicsMan_DrawGlyphsW(self, font, wchar* text, float* color, f12 x, f13 y,
/// f14 sx, f15 sy, f16 su, f17 sv, f18 z)` (0x00379028): lay out a NUL-terminated wide string
/// with the font's glyph table into sprite-stream quads, write the GS sprite header and colour
/// word, close the stream block, then queue the draw record in the defer ring when it holds fewer
/// than 2600 entries.
pub fn ps2_graphics_man_draw_glyphs_w(
    c: &mut Cpu,
    self_: u32,
    font: u32,
    text: u32,
    color: u32,
    x: FpuF32,
    y: FpuF32,
    scale_x: FpuF32,
    scale_y: FpuF32,
    u_scale: FpuF32,
    v_scale: FpuF32,
    z: FpuF32,
) -> R<()> {
    if rd32(c, self_.wrapping_add(GM_TEX_READY)) == 0 {
        gcall(c, UPDATE_VIEW_MATRICES, [self_])?;
    }

    let buf = rd32(c, self_.wrapping_add(GM_BUF_ADDR));
    let stream = rd32(c, GP_BASE.wrapping_add(GP_SPR_STREAM));
    let block = gcall(c, SPR_STREAM_BEGIN_BLOCK, [stream, buf, 0xffff_ffff, 0])?;
    let mut q = block.wrapping_add(0x50);

    let depth = rd32(c, self_.wrapping_add(GM_VIEW_DEPTH));
    let view_mode = rd32(
        c,
        self_
            .wrapping_add(depth.wrapping_mul(VIEW_STRIDE))
            .wrapping_add(GM_VIEWS)
            .wrapping_add(VIEW_MODE),
    );
    let mut nloop: u32 = 0;

    if view_mode != 0 {
        // Flat screen-space quads: z is mapped once through the screen matrix and each glyph's
        // UVs/corners come straight from the font record.
        let f6b18 = rdf(c, self_.wrapping_add(GM_F6B18));
        let f6b28 = rdf(c, self_.wrapping_add(GM_F6B28));
        let vz = (f6b18 * z) + f6b28;
        let mut cur_x = x;
        let mut s = text;
        let mut ch = c.lhu(s) as u32;
        if ch != 0 {
            loop {
                let next_s = s.wrapping_add(2);
                let glyph = find_glyph(c, font, ch, SCREEN_SEARCH_HEAD);
                s = next_s;
                if glyph != 0 {
                    nloop = nloop.wrapping_add(1);

                    let g_v = rd16u(c, glyph.wrapping_add(GLYPH_V));
                    let g_u = rd16u(c, glyph.wrapping_add(GLYPH_U));
                    let mut f1 = FpuF32::from_i32(g_v as i32);
                    let f3 = rdf(c, self_.wrapping_add(GM_F6AF0));
                    let mut f0 = FpuF32::from_i32(g_u as i32);
                    let f5 = rdf(c, self_.wrapping_add(GM_F6B04));
                    let f4 = rdf(c, self_.wrapping_add(GM_F6B20));
                    f1 = f1 * v_scale;
                    let f6 = rdf(c, self_.wrapping_add(GM_F6B24));
                    f0 = f0 * u_scale;
                    let uv0_x = f0;
                    let uv0_y = f1;
                    let q0 = pack_uv(uv0_x.0, uv0_y.0);

                    let g_h = rd8u(c, glyph.wrapping_add(GLYPH_H));
                    let g_w = rd8u(c, glyph.wrapping_add(GLYPH_W));
                    let g_u2 = rd16u(c, glyph.wrapping_add(GLYPH_U));
                    let g_v2 = rd16u(c, glyph.wrapping_add(GLYPH_V));
                    let uw = g_u2.wrapping_add(g_w);
                    let vh = g_v2.wrapping_add(g_h);
                    let mut f1b = FpuF32::from_i32(uw as i32);
                    let mut f0b = FpuF32::from_i32(vh as i32);
                    f1b = f1b * u_scale;
                    f0b = f0b * v_scale;
                    let q2 = pack_uv(f1b.0, f0b.0);

                    let xoff = rd8s(c, glyph.wrapping_add(GLYPH_XOFF));
                    let mut f2 = FpuF32::from_i32(xoff);
                    f2 = f2 * scale_x;
                    f2 = cur_x + f2;
                    f2 = f2 * f3;
                    f2 = f2 + f4;
                    let a_x = f2;

                    let yoff = rd8s(c, glyph.wrapping_add(GLYPH_YOFF));
                    let mut f1c = FpuF32::from_i32(yoff);
                    f1c = f1c * scale_y;
                    f1c = y + f1c;
                    f1c = f1c * f5;
                    f1c = f1c + f6;
                    let a_y = f1c;

                    let g_w2 = rd8u(c, glyph.wrapping_add(GLYPH_W));
                    let mut f0c = FpuF32::from_i32(g_w2 as i32);
                    f0c = f0c * scale_x;
                    f0c = f0c * f3;
                    f2 = a_x + f0c;
                    let b_x = f2;

                    let g_h2 = rd8u(c, glyph.wrapping_add(GLYPH_H));
                    let mut f0d = FpuF32::from_i32(g_h2 as i32);
                    f0d = f0d * scale_y;
                    f0d = f0d * f5;
                    f1c = a_y + f0d;
                    let b_y = f1c;

                    wr64(c, q, q0);
                    wr64(
                        c,
                        q.wrapping_add(8),
                        pack_xyz(a_x.to_i32(), a_y.to_i32(), vz.to_i32()),
                    );
                    wr64(c, q.wrapping_add(0x10), q2);
                    wr64(
                        c,
                        q.wrapping_add(0x18),
                        pack_xyz(b_x.to_i32(), b_y.to_i32(), vz.to_i32()),
                    );
                    q = q.wrapping_add(0x20);

                    let adv = rd8s(c, glyph.wrapping_add(GLYPH_ADV));
                    let step = FpuF32::from_i32(adv) * scale_x;
                    cur_x = cur_x + step;
                }
                let next_ch = c.lhu(s) as u32;
                if next_ch == 0 {
                    break;
                }
                ch = next_ch;
                if event_due(c) {
                    deliver_event_here(c, SCREEN_TEXT_HEAD);
                }
            }
        }
    } else {
        // VU0-projected quads: glyph corners are centred in 3D and projected through m6B30.
        let half = FpuF32(0x3f00_0000);
        let mut cur_x = x;
        let mut s = text;
        let mut ch = c.lhu(s) as u32;
        if ch != 0 {
            loop {
                let next_s = s.wrapping_add(2);
                let glyph = find_glyph(c, font, ch, PROJECTED_SEARCH_HEAD);
                s = next_s;
                if glyph != 0 {
                    nloop = nloop.wrapping_add(1);

                    let g_u = rd16u(c, glyph.wrapping_add(GLYPH_U));
                    let g_v = rd16u(c, glyph.wrapping_add(GLYPH_V));
                    let mut f0 = FpuF32::from_i32(g_u as i32);
                    let mut f1 = FpuF32::from_i32(g_v as i32);
                    f0 = f0 * u_scale;
                    f1 = f1 * v_scale;
                    let uv0_x = f0;
                    let uv0_y = f1;

                    let g_w = rd8u(c, glyph.wrapping_add(GLYPH_W));
                    let g_h = rd8u(c, glyph.wrapping_add(GLYPH_H));
                    let g_u2 = rd16u(c, glyph.wrapping_add(GLYPH_U));
                    let g_v2 = rd16u(c, glyph.wrapping_add(GLYPH_V));
                    let uw = g_u2.wrapping_add(g_w);
                    let vh = g_v2.wrapping_add(g_h);
                    let mut f1b = FpuF32::from_i32(uw as i32);
                    let mut f0b = FpuF32::from_i32(vh as i32);
                    f1b = f1b * u_scale;
                    f0b = f0b * v_scale;
                    let uv1_x = f1b;
                    let uv1_y = f0b;

                    let g_w2 = rd8u(c, glyph.wrapping_add(GLYPH_W));
                    let g_h2 = rd8u(c, glyph.wrapping_add(GLYPH_H));
                    let mut f2 = FpuF32::from_i32(g_w2 as i32);
                    let mut f3 = FpuF32::from_i32(g_h2 as i32);
                    f2 = f2 * scale_x;
                    f3 = f3 * scale_y;
                    f2 = f2 * half;
                    f3 = f3 * half;
                    let size0 = f2;
                    let size1 = f3;

                    let xoff = rd8s(c, glyph.wrapping_add(GLYPH_XOFF));
                    let yoff = rd8s(c, glyph.wrapping_add(GLYPH_YOFF));
                    let mut f1c = FpuF32::from_i32(xoff);
                    let mut f0c = FpuF32::from_i32(yoff);
                    f1c = f1c * scale_x;
                    f0c = f0c * scale_y;
                    f1c = cur_x + f1c;
                    f0c = y + f0c;
                    f1c = f1c + size0;
                    f0c = f0c + size1;
                    let pos_x = f1c;
                    let pos_y = f0c;

                    let row0 = read_vf(c, self_.wrapping_add(GM_SCREEN_WORLD));
                    let row1 = read_vf(c, self_.wrapping_add(GM_SCREEN_WORLD).wrapping_add(0x10));
                    let row2 = read_vf(c, self_.wrapping_add(GM_SCREEN_WORLD).wrapping_add(0x20));
                    let row3 = read_vf(c, self_.wrapping_add(GM_SCREEN_WORLD).wrapping_add(0x30));
                    let pos_vec = [
                        VuF32(pos_x.0),
                        VuF32(pos_y.0),
                        VuF32(z.0),
                        VuF32(FpuF32::ONE.0),
                    ];
                    let acc0 = [
                        row0[0] * pos_vec[0],
                        row0[1] * pos_vec[0],
                        row0[2] * pos_vec[0],
                        row0[3] * pos_vec[0],
                    ];
                    let acc1 = [
                        VuF32::madd(acc0[0], row1[0], pos_vec[1]),
                        VuF32::madd(acc0[1], row1[1], pos_vec[1]),
                        VuF32::madd(acc0[2], row1[2], pos_vec[1]),
                        VuF32::madd(acc0[3], row1[3], pos_vec[1]),
                    ];
                    let acc2 = [
                        VuF32::madd(acc1[0], row2[0], pos_vec[2]),
                        VuF32::madd(acc1[1], row2[1], pos_vec[2]),
                        VuF32::madd(acc1[2], row2[2], pos_vec[2]),
                        VuF32::madd(acc1[3], row2[3], pos_vec[2]),
                    ];
                    let raw_v = [
                        VuF32::madd(acc2[0], row3[0], pos_vec[3]),
                        VuF32::madd(acc2[1], row3[1], pos_vec[3]),
                        VuF32::madd(acc2[2], row3[2], pos_vec[3]),
                        VuF32::madd(acc2[3], row3[3], pos_vec[3]),
                    ];

                    let scale_x_now = rdf(c, self_.wrapping_add(GM_F6AF0));
                    let inv = FpuF32::ONE.div(FpuF32(raw_v[3].0));
                    let dx = (scale_x_now * size0) * inv;
                    let scale_y_now = rdf(c, self_.wrapping_add(GM_F6B04));
                    let dy = (scale_y_now * size1) * inv;
                    let vx = FpuF32(raw_v[0].0) * inv;
                    let vy = FpuF32(raw_v[1].0) * inv;
                    let vzf = FpuF32(raw_v[2].0);
                    let v_vec = [VuF32(vx.0), VuF32(vy.0), VuF32(vzf.0), VuF32(inv.0)];
                    let d_vec = [VuF32(dx.0), VuF32(dy.0), VuF32::ZERO, VuF32::ZERO];
                    let a_vec = [
                        v_vec[0] - d_vec[0],
                        v_vec[1] - d_vec[1],
                        v_vec[2] - d_vec[2],
                        v_vec[3] - d_vec[3],
                    ];
                    let b_vec = [
                        v_vec[0] + d_vec[0],
                        v_vec[1] + d_vec[1],
                        v_vec[2] + d_vec[2],
                        v_vec[3] + d_vec[3],
                    ];

                    let q0 = pack_uv(uv0_x.0, uv0_y.0);
                    let q2 = pack_uv(uv1_x.0, uv1_y.0);
                    let ax = FpuF32(a_vec[0].0);
                    let ay = FpuF32(a_vec[1].0);
                    let az = FpuF32(a_vec[2].0);
                    let aw = FpuF32(a_vec[3].0);
                    let az_aw = az * aw;
                    let q1 = pack_xyz(ax.to_i32(), ay.to_i32(), az_aw.to_i32());
                    let bx = FpuF32(b_vec[0].0);
                    let by = FpuF32(b_vec[1].0);
                    let bz = FpuF32(b_vec[2].0);
                    let bw = FpuF32(b_vec[3].0);
                    let bz_bw = bz * bw;
                    let q3 = pack_xyz(bx.to_i32(), by.to_i32(), bz_bw.to_i32());

                    wr64(c, q, q0);
                    wr64(c, q.wrapping_add(8), q1);
                    wr64(c, q.wrapping_add(0x10), q2);
                    wr64(c, q.wrapping_add(0x18), q3);
                    q = q.wrapping_add(0x20);

                    leave_vu(c, pos_vec, v_vec, d_vec, b_vec, row2, row3, raw_v, acc2);

                    let adv = rd8s(c, glyph.wrapping_add(GLYPH_ADV));
                    let step = FpuF32::from_i32(adv) * scale_x;
                    cur_x = cur_x + step;
                }
                let next_ch = c.lhu(s) as u32;
                if next_ch == 0 {
                    break;
                }
                ch = next_ch;
                if event_due(c) {
                    deliver_event_here(c, PROJECTED_TEXT_HEAD);
                }
            }
        }
    }

    // GS sprite header at `block`: nloop quads (two dwords each) in one PRIM/TEX packet.
    let v1 = nloop.wrapping_shl(1);
    let p0 = sext_i32(v1.wrapping_add(4) as i32) | 0x1000_0000u64;
    let a0 = (sext_i32(v1.wrapping_add(3) as i32) | 0x5000_0000u64) << 32;
    wr64(c, block, p0);
    wr64(c, block.wrapping_add(0x18), a0);
    wr64(c, block.wrapping_add(0x20), 0x2400_0000_0000_0001u64);
    wr64(c, block.wrapping_add(0x28), 0x10);
    wr64(c, block.wrapping_add(0x30), 0x56);
    wr64(c, block.wrapping_add(0x08), 0);
    wr64(c, block.wrapping_add(0x10), 0);
    let p8 = (sext_i32(nloop as i32) | 0x8000u64) | (0x8800u64 << 47);

    let f204 = FpuF32(0x434c_0000);
    let f128 = FpuF32(0x4300_0000);
    // The colour may be a font's (`cFont+0x40`/`+0x50`): read it through the typed object's bytes.
    let (c2, c3, c1, c0) = c.peek_span(color, 16, |c| {
        let c2 = rdf(c, color.wrapping_add(0x08));
        let c3 = rdf(c, color.wrapping_add(0x0c));
        let c1 = rdf(c, color.wrapping_add(0x04));
        let c0 = rdf(c, color);
        (c2, c3, c1, c0)
    });
    let c2b = c2 * f204;
    let c3b = c3 * f204;
    let c1b = c1 * f204;
    wr64(c, block.wrapping_add(0x48), 0x5252);

    let one_bits = FpuF32(0x3f80_0000);
    let b_int = c2b.to_i32();
    let g_int = c1b.to_i32();
    let a_int = c3b.to_i32();
    let r_scaled = c0 * f128;
    wr64(c, block.wrapping_add(0x40), p8);
    let r_int = r_scaled.to_i32();
    let p7 = sext_i32(g_int)
        | (sext_i32(b_int) << 8)
        | (sext_i32(a_int) << 16)
        | (sext_i32(r_int) << 24)
        | (sext_bits(one_bits.0) << 32);
    wr64(c, block.wrapping_add(0x38), p7);

    let stream_end = rd32(c, GP_BASE.wrapping_add(GP_SPR_STREAM));
    let next = gcall(c, SPR_STREAM_END_BLOCK_ALIGNED, [stream_end, q, 4])?;

    let ring = rd32(c, self_.wrapping_add(GM_DEFER_MAN));
    let next_plus = next.wrapping_add(0x10);
    let rs = rd32(c, self_.wrapping_add(GM_CUR_STATE));
    wr32(c, self_.wrapping_add(GM_BUF_ADDR), next_plus);
    if (c.lw(ring.wrapping_add(RING_COUNT)) as i64) < RING_CAPACITY {
        let w2 = rd32(c, rs.wrapping_add(RS_W2));
        let scissor = rd32(c, ring.wrapping_add(RING_SCISSOR_INDEX));
        let w2_new = (w2 & !0x1f) | (scissor & 0x1f);
        wr32(c, rs.wrapping_add(RS_W2), w2_new);
        let count_raw = c.lw(ring.wrapping_add(RING_COUNT));
        let matrix_index = rd32(c, ring.wrapping_add(RING_MATRIX_INDEX));
        let count_low = count_raw as u32;
        let shifted = count_low.wrapping_shl(7);
        let next_count = count_low.wrapping_add(1);
        let submit_base = ring.wrapping_add(RING_ENTRIES) | UNCACHED_ACCEL;
        let rec = shifted.wrapping_add(submit_base);
        wr32(c, ring.wrapping_add(RING_COUNT), next_count);

        let mut state = [0u8; 0x14];
        for (i, b) in state.iter_mut().enumerate() {
            *b = c.bus.read8(rs.wrapping_add(i as u32));
        }
        for (i, b) in state.iter().enumerate() {
            c.bus.write8(rec.wrapping_add(i as u32), *b);
        }
        wr32(c, rec.wrapping_add(RING_ENTRY_BUF), buf);
        wr32(c, rec.wrapping_add(RING_ENTRY_NEXT), next);
        c.bus
            .write16(rec.wrapping_add(RING_ENTRY_KEY), matrix_index as u16);
        c.bus.write16(rec.wrapping_add(RING_ENTRY_FLAG), 0);
    }
    Ok(())
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_draw_glyphs_w(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_draw_glyphs_w(
        c,
        arg(c, 0),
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
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0037_9028, a_ps2_graphics_man_draw_glyphs_w, "DrawGlyphsW")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    /// `sFontRes9028` fields.
    const FONT_COUNT: u32 = 0x00;
    const FONT_TABLE: u32 = 0x04;
    const FONT_DEF: u32 = 0x08;
    const FONT_FIRST: u32 = 0x0c;
    const FONT_LAST: u32 = 0x10;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    const ENTRY: u32 = 0x0037_9028;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_22`).
    const GATE: u32 = DATA + 0x39f0;
    const MAGIC: u32 = 0x5e25_0030;
    const UNWIND_PC: u32 = 0xdead_ff00;

    /// Private fixture range: `DATA + 0x12c_0000 .. DATA + 0x130_0000`.
    const F: u32 = DATA + 0x12c_0000;
    const RING: u32 = F;
    const SELF: u32 = F + 0x1000;
    const FONT: u32 = F + 0x9000;
    const TABLE: u32 = F + 0x9100;
    const FALLBACK: u32 = F + 0x9200;
    const TEXT: u32 = F + 0x9300;
    const COLOR: u32 = F + 0x9400;
    const STREAM: u32 = F + 0xa000;
    const RS: u32 = F + 0xb000;
    const PKT: u32 = F + 0x10000;
    const CTRL: u32 = F + 0x3f000;

    const CTRL_UPDATE_CALLS: u32 = CTRL + 0x00;
    const CTRL_BEGIN_CALLS: u32 = CTRL + 0x04;
    const CTRL_END_CALLS: u32 = CTRL + 0x08;
    const CTRL_P: u32 = CTRL + 0x0c;
    const CTRL_NEXT: u32 = CTRL + 0x10;
    const CTRL_UNWIND_UPDATE: u32 = CTRL + 0x14;
    const CTRL_UNWIND_BEGIN: u32 = CTRL + 0x18;
    const CTRL_UNWIND_END: u32 = CTRL + 0x1c;
    const JOURNAL: u32 = CTRL + 0x100;
    const J_UPDATE: u32 = JOURNAL;
    const J_BEGIN: u32 = JOURNAL + 0x20;
    const J_END: u32 = JOURNAL + 0x40;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn fl(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        let u = (r.next_u32() % 10000) as f32 / 10000.0;
        (lo + u * (hi - lo)).to_bits()
    }

    fn high_arg(r: &mut Rng, seed: u32, addr: u32) -> u64 {
        let hi = match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        };
        hi | addr as u64
    }

    fn glyph_fields(c: &mut Cpu, r: &mut Rng, at: u32) {
        c.bus.write8(at + 2, (r.next_u32() % 16) as u8);
        c.bus.write8(at + 3, (r.next_u32() % 16) as u8);
        c.bus.write16(at + 4, (r.next_u32() % 256) as u16);
        c.bus.write16(at + 6, (r.next_u32() % 256) as u16);
        c.bus.write8(at + 8, r.next_u32() as u8);
        c.bus.write8(at + 9, r.next_u32() as u8);
        c.bus.write8(at + 0xa, r.next_u32() as u8);
    }

    // --- Gated fakes at the real callee implementations. ---------------------------------------

    fn fake_update_view(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        let n = c.bus.read32(CTRL_UPDATE_CALLS).wrapping_add(1);
        c.bus.write32(CTRL_UPDATE_CALLS, n);
        // UpdateViewMatrices consumes only a0.
        c.bus.write32(J_UPDATE, c.g[A0][0] as u32);
        c.g[V0][0] = 0;
        if c.bus.read32(CTRL_UNWIND_UPDATE) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_begin_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin_block),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let n = c.bus.read32(CTRL_BEGIN_CALLS).wrapping_add(1);
        c.bus.write32(CTRL_BEGIN_CALLS, n);
        // SprStream_BeginBlock consumes a0..a3 (a3 selects scratchpad wait bit 2).
        for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus.write32(J_BEGIN + 4 * i as u32, c.g[r][0] as u32);
        }
        c.g[V0][0] = c.bus.read32(CTRL_P) as u64;
        if c.bus.read32(CTRL_UNWIND_BEGIN) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_end_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_end_block),
                ssx3_ee::s12::f_0038f668__generated,
            );
        }
        let n = c.bus.read32(CTRL_END_CALLS).wrapping_add(1);
        c.bus.write32(CTRL_END_CALLS, n);
        // SprStream_EndBlockAligned forwards a0..a2 and ignores a3.
        for (i, r) in [A0, A1, A2].into_iter().enumerate() {
            c.bus.write32(J_END + 4 * i as u32, c.g[r][0] as u32);
        }
        c.g[V0][0] = c.bus.read32(CTRL_NEXT) as u64;
        if c.bus.read32(CTRL_UNWIND_END) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view,
                prev_cell(fake_update_view),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
                fake_begin_block,
                prev_cell(fake_begin_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F668),
                fake_end_block,
                prev_cell(fake_end_block),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for off in (0..0x80u32).step_by(4) {
            c.bus.write32(CTRL + off, 0);
            c.bus.write32(JOURNAL + off, 0);
        }
        arm(c);
        c.bus.write32(GAME_GP + GP_SPR_STREAM, STREAM);
        r
    }

    // Branches reached: texReady zero (matrix refresh call) and nonzero (skip); view mode zero
    // (VU0 path) and nonzero (flat path) at view depths 0..2; empty text in both modes and
    // nonempty text of 1..8 characters; glyph lookup below first (0x10), direct range
    // (0x20..0x27), binary search found (0x110/0x130/0x170), binary search miss returning the
    // fallback glyph and returning null (seeds with seed % 3 == 0), c < p->code and c > p->code
    // search arms, glyph skipped vs processed, loop continue/exit; ring counts 0/1/2/3 and
    // 0x80000000 (queued, signed < 2600) vs 2600/2601/0x7fffffff (skipped); 4-byte-aligned and
    // unaligned state pointers; aligned and offset packet block addresses; signed glyph offsets,
    // advances, coordinates, depth and colour channels; update/begin/end calls each also unwind
    // on selected seeds. Event back-edge delivery is not reached in these 60 Hz fixtures.
    #[test]
    fn ps2_graphics_man_draw_glyphs_w_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_00379028__generated,
            a_ps2_graphics_man_draw_glyphs_w,
            320,
            &|c, seed| {
                let mut r = prepare(c, seed);

                fill(c, &mut r, SELF, 0x7600 / 4);
                put32(c, SELF + GM_TEX_READY, if seed % 5 == 0 { 0 } else { 1 });
                let depth = [0u32, 1, 2, 0][(seed % 4) as usize];
                put32(c, SELF + GM_VIEW_DEPTH, depth);
                let mode = if seed % 2 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 3
                };
                put32(c, SELF + GM_VIEWS + depth * VIEW_STRIDE + VIEW_MODE, mode);
                for k in 0..16u32 {
                    put32(c, SELF + GM_F6AF0 + 4 * k, fl(&mut r, -2.0, 2.0));
                    put32(c, SELF + GM_SCREEN_WORLD + 4 * k, fl(&mut r, -2.0, 2.0));
                }
                put32(c, SELF + GM_F6AF0, fl(&mut r, 0.2, 2.0));
                put32(c, SELF + GM_F6B04, fl(&mut r, 0.2, 2.0));
                put32(c, SELF + GM_F6B18, fl(&mut r, 0.3, 1.5));
                put32(c, SELF + GM_F6B20, fl(&mut r, -100.0, 100.0));
                put32(c, SELF + GM_F6B24, fl(&mut r, -100.0, 100.0));
                put32(c, SELF + GM_F6B28, fl(&mut r, -50.0, 50.0));
                put32(c, SELF + GM_BUF_ADDR, F + 0x20000 + (seed % 0x100) * 16);
                put32(c, SELF + GM_DEFER_MAN, RING);
                let rs = RS + if seed % 2 == 0 { 0 } else { 4 };
                put32(c, SELF + GM_CUR_STATE, rs);

                let counts = [0u32, 1, 2, 3, 2600, 2601, 0x8000_0000, 0x7fff_ffff];
                put32(c, RING + RING_COUNT, counts[(seed % 8) as usize]);
                put32(c, RING + RING_MATRIX_INDEX, r.next_u32());
                put32(c, RING + RING_SCISSOR_INDEX, r.next_u32());
                fill(c, &mut r, RING + RING_ENTRIES, 0x300 / 4);
                fill(c, &mut r, RS, 0x40 / 4);

                put32(c, FONT + FONT_COUNT, 16);
                put32(c, FONT + FONT_TABLE, TABLE);
                put32(c, FONT + FONT_DEF, if seed % 3 == 0 { 0 } else { FALLBACK });
                put32(c, FONT + FONT_FIRST, 0x20);
                put32(c, FONT + FONT_LAST, 0x27);
                for k in 0..16u32 {
                    let code = if k < 8 {
                        0x20 + k
                    } else {
                        0x100 + 0x10 * (k - 8)
                    };
                    let at = TABLE + 12 * k;
                    c.bus.write16(at, code as u16);
                    glyph_fields(c, &mut r, at);
                }
                c.bus.write16(FALLBACK, 0x3f);
                glyph_fields(c, &mut r, FALLBACK);

                let n = if seed % 7 == 0 { 0 } else { 1 + (seed / 7) % 8 };
                for k in 0..n {
                    let ch = match (seed + k) % 8 {
                        0 => 0x10,
                        1 => 0x20 + (r.next_u32() % 8),
                        2 => 0x110,
                        3 => 0x130,
                        4 => 0x108,
                        5 => 0x1ff,
                        6 => 0x27,
                        _ => 0x170,
                    };
                    c.bus.write16(TEXT + 2 * k, ch as u16);
                }
                c.bus.write16(TEXT + 2 * n, 0);

                for k in 0..4u32 {
                    let bits = if seed % 5 == 0 {
                        fl(&mut r, -0.5, 1.5)
                    } else {
                        fl(&mut r, 0.0, 1.0)
                    };
                    put32(c, COLOR + 4 * k, bits);
                }

                fill(c, &mut r, PKT, 0x1000 / 4);
                put32(c, CTRL_P, PKT + (seed % 4) * 0x200);
                put32(c, CTRL_NEXT, F + 0x20000 + (seed % 0x100) * 8);
                put32(
                    c,
                    CTRL_UNWIND_UPDATE,
                    if seed % 11 == 0 { 1 } else { u32::MAX },
                );
                put32(
                    c,
                    CTRL_UNWIND_BEGIN,
                    if seed % 13 == 1 { 1 } else { u32::MAX },
                );
                put32(
                    c,
                    CTRL_UNWIND_END,
                    if seed % 17 == 2 { 1 } else { u32::MAX },
                );

                c.g[A0][0] = high_arg(&mut r, seed, SELF);
                c.g[A1][0] = high_arg(&mut r, seed / 2, FONT);
                c.g[A2][0] = high_arg(&mut r, seed / 3, TEXT);
                c.g[A3][0] = high_arg(&mut r, seed / 4, COLOR);
                c.f[12] = if seed % 3 == 0 {
                    fl(&mut r, -300.0, 640.0)
                } else {
                    fl(&mut r, 0.0, 640.0)
                };
                c.f[13] = if seed % 5 == 0 {
                    fl(&mut r, -200.0, 448.0)
                } else {
                    fl(&mut r, 0.0, 448.0)
                };
                c.f[14] = if seed % 7 == 0 {
                    fl(&mut r, -2.0, 2.0)
                } else {
                    fl(&mut r, 0.3, 2.0)
                };
                c.f[15] = fl(&mut r, 0.3, 2.0);
                c.f[16] = fl(&mut r, 0.001, 0.01);
                c.f[17] = fl(&mut r, 0.001, 0.01);
                c.f[18] = if seed % 4 == 0 {
                    fl(&mut r, -100.0, 100.0)
                } else {
                    fl(&mut r, 0.0, 100.0)
                };
            },
        );
    }
}
