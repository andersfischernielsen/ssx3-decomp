//! `particle_30` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-30`): the trail-B renderer (`PS2GraphicsMan_DrawTrailB`, old
//! `PS2GraphicsMan_v86`) and the line-shape packet emitter (`DrawLineShape`, old
//! `PS2GraphicsMan_v75`).
//!
//! The graphics manager, its render-state stack (`+0xe84`), view-projection matrix (`+0x5860`),
//! packet cursor (`+0x5a00`), matrix-valid flag (`+0x6b90`), deferred-draw ring (`+0x18f0`) and
//! the trail object packet stay in guest RAM at their real layouts, reached through the named
//! offsets below. Calls into code that is still register-level (`PS2GraphicsMan_UpdateViewMatrices`,
//! `SprStream_BeginBlock`, `SprStream_EndBlockAligned`) stay by-address calls with whole 64-bit
//! argument lanes (including the full `self`/`tag` lanes and the sign-extended `lw` words of the
//! stream arguments), so the call logs match the generated twins'.
//!
//! Floats: `DrawTrailB` multiplies the two 4x4 matrices lane by lane on [`VuF32`] in the old VU0
//! `mula`/`madda`/`madda`/`madd` order and publishes the resulting VF1..VF15/ACC leftovers through
//! `ps2f::vu0_scratch` at the point the old VU sequence left them. `DrawLineShape` scales the
//! four colour floats by 128 through [`FpuF32`] in the old `mul_s` order and truncates with the
//! PS2 `cvt.w.s` conversion, preserving the 64-bit sign-extended `mfc1` shifts of the packed RGBA
//! word and the whole 64-bit tag words; its matrix copy leaves the source rows in VF1..VF4, which
//! are published too. The trail packet copy loops keep their old event back-edge checks.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a callee and passed
//! on across calls; the old register-level body stays in `ssx3-game`):
//! - `DrawLineStrip` (0x00381ad0, old `PS2GraphicsMan_v73`): the old `0x190`-byte frame's
//!   line-strip builder context at `frame+0x10..frame+0x23` is written by `LineStrip_Init`
//!   and read/written across `LineStrip_Begin`, `LineStrip_AddVertex` and `LineStrip_Finish`;
//!   the per-branch clip arrays are written in place by `PS2GraphicsMan_ClipLineSegment` and the
//!   modified vertices/points are then passed on to `LineStrip_Begin`/`LineStrip_AddVertex`:
//!   branch 1 (`code == 0 && prevCode != 0 && i != 0`) uses edge vertices
//!   `frame+0x50..frame+0xaf`, edge points `frame+0xb0..frame+0xcf` and codes
//!   `frame+0x40..frame+0x47`; branches 2/3 use edge vertices `frame+0x40..frame+0x9f`, edge
//!   points `frame+0xa0..frame+0xbf` and codes `frame+0xc0..frame+0xc7`. Frontier: those clip
//!   arrays and the shared builder context, across the `ClipLineSegment` -> `LineStrip_Begin`/
//!   `LineStrip_AddVertex` calls.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU/GPR
//! scratch leftovers, `v0` on the unwind paths beyond what the callee left, stale argument
//! registers for callees that ignore them, and event back-edge delivery timing (native code
//! charges no cycles, so the 60 Hz boundary fixtures never make an event due; the old event
//! checks stay at the same back edges). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(PS2GraphicsMan*)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `SprStream_BeginBlock(stream, buf, -1, 0)` (0x0038_f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, end, 4)` (0x0038_f668).
const SPR_STREAM_END_BLOCK: u32 = 0x0038_f668;

// --- GP-relative globals. ---------------------------------------------------------------------

/// `D_004A4474`, the sprite-stream manager.
const GP_SPR_STREAM: u32 = 0x1384;

// --- cPS2GraphicsMan / render-state / ring / packet layouts. -----------------------------------

/// `cPS2GraphicsMan` fields.
const GM_STATE_TOP: u32 = 0x0e84;
const GM_RING: u32 = 0x18f0;
const GM_CURSOR: u32 = 0x5a00;
const GM_VIEW_PROJ: u32 = 0x5860;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// Render-state record (`sPtRenderState`) fields.
const RS_WORD0: u32 = 0x00;
const RS_WORD4: u32 = 0x04;
const RS_W2: u32 = 0x08;
const RS_W3: u32 = 0x0c;

/// `sPtRing` / `sPtRingEnt` layout (`0x69cc8` bytes).
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_KEY: u32 = 0x69cc0;
const RING_SCISSOR: u32 = 0x69cc4;
const RING_CAPACITY: i64 = 2600;
const RING_ENTRY_SHIFT: u32 = 7;
const RING_ENTRY_BUF: u32 = 0x14;
const RING_ENTRY_NEXT: u32 = 0x18;
const RING_ENTRY_KEY: u32 = 0x1c;
const RING_ENTRY_FLAG: u32 = 0x1e;
const UNCACHED_ACCEL: u32 = 0x3000_0000;
const PACKET_HANDLE_MASK: u32 = 0x0fff_ffff;

/// `sPtMatPacket`: five packet quadwords then the 4x4 matrix at `+0x50`.
const OBJ_MAT: u32 = 0x50;

/// The fixed packet words of both draw packets.
const TRAIL_HEADER0: u64 = 0x1000_000d;
const TRAIL_BLOCK_TAG: u64 = 0xd817_u64 << 47;
const TRAIL_ZERO_QUAD: u64 = 0;
const TRAIL_ONE_WORD: u32 = 0x3f80_0000;
const TRAIL_TRAILER0: u64 = ((0x408_u64 >> 3) | 0x1400_0000) << 32;
const TRAIL_TRAILER1: u64 = 0x8800_u64 << 45;

const SHAPE_HEADER0: u64 = 0x1000_000a;
const SHAPE_BLOCK_TAG: u64 = 0xd811_u64 << 47;
const SHAPE_STATE_WORD: u64 = (0x1001_4000_u64 << 32) | 1;
const SHAPE_TRAILER0: u64 = ((0x3bf0_u64 >> 3) | 0x1400_0000) << 32;
const SHAPE_TAG_HEADER: u64 = 0x800a_u64 << 45;
const COLOR_SCALE_128: u32 = 0x4300_0000;
const COLOR_ALPHA_HIGH: u64 = 0xfe00_u64 << 46;

/// Trail packet copy-loop back-edge heads.
const TRAIL_MATRIX_COPY_HEAD: u32 = 0x0038_18b8;
const TRAIL_OBJ_COPY_HEAD: u32 = 0x0038_1948;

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
fn rd64u(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).read_u64_unaligned(c)
}

#[inline]
fn wr64u(c: &mut Cpu, a: u32, v: u64) {
    Addr(a).write_u64_unaligned(c, v);
}

fn read_quad(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn write_quad(c: &mut Cpu, a: u32, v: V4) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

fn read_mat(c: &mut Cpu, at: u32) -> Mat4 {
    [
        read_quad(c, at),
        read_quad(c, at.wrapping_add(0x10)),
        read_quad(c, at.wrapping_add(0x20)),
        read_quad(c, at.wrapping_add(0x30)),
    ]
}

fn write_mat(c: &mut Cpu, at: u32, m: Mat4) {
    for (i, row) in m.into_iter().enumerate() {
        write_quad(c, at.wrapping_add(0x10 * i as u32), row);
    }
}

fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn publish_vf(c: &mut Cpu, reg: usize, v: V4) {
    vu0_scratch::set_vf(c, reg, 0b1111, as_vec4(v));
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` row combination, lane by lane: the output row and
/// the final ACC (the three-term accumulator left by the `madd`, which does not write ACC).
fn combine(rows: &Mat4, v: V4) -> (V4, V4) {
    let mut out = [VuF32::ZERO; 4];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = rows[0][l] * v[0];
        let a1 = VuF32::madd(a0, rows[1][l], v[1]);
        let a2 = VuF32::madd(a1, rows[2][l], v[2]);
        acc[l] = a2;
        out[l] = VuF32::madd(a2, rows[3][l], v[3]);
    }
    (out, acc)
}

/// The `mfc1` of a `cvt.w.s` result: the integer word sign-extended to 64 bits.
fn mfc_int(v: FpuF32) -> u64 {
    sx(v.to_i32() as u32)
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

/// Append the current draw state and the two packet pointers to the deferred draw ring, exactly
/// as the shared tail of `DrawTrailB` and `DrawLineShape` does (including the top-state word
/// update before the count re-read).
fn append_ring_entry(c: &mut Cpu, ring: u32, top: u32, pkt: u32, next: u32) {
    let w8 = rd32(c, top.wrapping_add(RS_W2));
    let key_flags = rd32(c, ring.wrapping_add(RING_SCISSOR)) & 0x1f;
    let entries = ring.wrapping_add(RING_ENTRIES) | UNCACHED_ACCEL;
    let new_w8 = (w8 & 0xffff_ffe0) | key_flags;
    wr32(c, top.wrapping_add(RS_W2), new_w8);
    let count = rd32(c, ring.wrapping_add(RING_COUNT));
    let key = rd32(c, ring.wrapping_add(RING_KEY));
    let entry = count.wrapping_shl(RING_ENTRY_SHIFT).wrapping_add(entries);
    wr32(c, ring.wrapping_add(RING_COUNT), count.wrapping_add(1));
    let q0 = rd64u(c, top);
    let q1 = rd64u(c, top.wrapping_add(8));
    let w10 = rd32(c, top.wrapping_add(0x10));
    wr64u(c, entry, q0);
    wr64u(c, entry.wrapping_add(8), q1);
    wr32(c, entry.wrapping_add(0x10), w10);
    wr32(c, entry.wrapping_add(RING_ENTRY_BUF), pkt);
    wr32(c, entry.wrapping_add(RING_ENTRY_NEXT), next);
    c.sh(entry.wrapping_add(RING_ENTRY_KEY), key as u64);
    c.sh(entry.wrapping_add(RING_ENTRY_FLAG), 0);
}

// --- PS2GraphicsMan_DrawTrailB / v86 (0x003816f0). --------------------------------------------

/// `void PS2GraphicsMan_DrawTrailB(PS2GraphicsMan* self, sPtMatPacket* obj)` (0x003816f0):
/// set the render-state bits, update the view matrices if invalid, multiply `self->m5860` by
/// `obj->mat` on VU0, write the 0xe0-byte trail packet through the sprite stream (matrix, zero
/// and one quads, the object's five quads and trailer), close the block, queue the render-state
/// snapshot in the deferred ring when fewer than 2600 entries are queued, advance the cursor and
/// clear the render-state bits. Returns the old body's whole 64-bit `v0` (the masked `fC` word).
pub fn ps2_graphics_man_v86(c: &mut Cpu, this: u64, obj: u64) -> R<u64> {
    let gfx = this as u32;
    let obj32 = obj as u32;
    let gp = c.g[GP][0] as u32;

    // 'b_381784: render-state bits, then the view matrix refresh when invalid.
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let f0 = rd32(c, top);
    wr32(c, top.wrapping_add(RS_WORD0), (f0 & 0xffff_fc3f) | 0x140);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let fc0 = rd32(c, top.wrapping_add(RS_W3));
    wr32(c, top.wrapping_add(RS_W3), fc0 & 0xc000_0000);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let f4 = rd32(c, top.wrapping_add(RS_WORD4));
    wr32(c, top.wrapping_add(RS_WORD4), (f4 & 0xffff_fffc) | 2);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let f8 = rd32(c, top.wrapping_add(RS_W2));
    wr32(c, top.wrapping_add(RS_W2), f8 & 0xe000_03ff);
    if rd32(c, gfx.wrapping_add(GM_MATRICES_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }

    // 'b_3818d4: m = self->m5860 * obj->mat on VU0, with the old lqc2/sqc2 copy sequence.
    let mat_a = read_mat(c, gfx.wrapping_add(GM_VIEW_PROJ));
    let mat_b = read_mat(c, obj32.wrapping_add(OBJ_MAT));
    let mut result: Mat4 = [[VuF32::ZERO; 4]; 4];
    let mut last_acc = [VuF32::ZERO; 4];
    for i in 0..4 {
        let (out, acc) = combine(&mat_a, mat_b[i]);
        result[i] = out;
        last_acc = acc;
    }
    // The old body stored the result to its stack, loaded VF1..4 from it and stored it again;
    // VF1..4 end as the result rows, VF5..7 keep A's rows 1..3, VF8..11 keep B's rows and
    // VF12..15 keep the result rows, with ACC from the last row's three-term sum.
    for i in 0..4 {
        publish_vf(c, 1 + i, result[i]);
    }
    publish_vf(c, 5, mat_a[1]);
    publish_vf(c, 6, mat_a[2]);
    publish_vf(c, 7, mat_a[3]);
    for i in 0..4 {
        publish_vf(c, 8 + i, mat_b[i]);
    }
    for i in 0..4 {
        publish_vf(c, 12 + i, result[i]);
    }
    vu0_scratch::set_acc(c, 0b1111, as_vec4(last_acc));

    let buf64 = c.lw(gfx.wrapping_add(GM_CURSOR));
    let buf = buf64 as u32;
    let stream = c.lw(gp.wrapping_add(GP_SPR_STREAM));
    let p64 = call_full(
        c,
        SPR_STREAM_BEGIN_BLOCK,
        [stream, buf64, u64::MAX, 0, 0, 0, 0, 0],
    )?;
    let p = p64 as u32;

    c.sd(p, TRAIL_HEADER0);
    c.sd(p.wrapping_add(0x08), TRAIL_ZERO_QUAD);
    c.sd(p.wrapping_add(0x10), TRAIL_ZERO_QUAD);
    c.sd(p.wrapping_add(0x18), TRAIL_BLOCK_TAG);

    // Matrix quads at p+0x20 (old head 0x003818b8), zero quad at p+0x60, ones at p+0x70.
    for (i, row) in result.into_iter().enumerate() {
        write_quad(c, p.wrapping_add(0x20).wrapping_add(0x10 * i as u32), row);
        if i != 3 && event_due(c) {
            deliver_event_here(c, TRAIL_MATRIX_COPY_HEAD);
        }
    }
    c.bus.write128(p.wrapping_add(0x60), 0);
    c.bus.write128(
        p.wrapping_add(0x70),
        (TRAIL_ONE_WORD as u128) | ((TRAIL_ONE_WORD as u128) << 32),
    );

    // The object's five quads at p+0x80 (old head 0x00381948).
    for i in 0..5u32 {
        let q = c.bus.read128(obj32.wrapping_add(0x10 * i));
        c.bus
            .write128(p.wrapping_add(0x80).wrapping_add(0x10 * i), q);
        if i != 4 && event_due(c) {
            deliver_event_here(c, TRAIL_OBJ_COPY_HEAD);
        }
    }

    // 'b_381a54: trailer, block end and ring entry.
    c.sd(p.wrapping_add(0xd0), TRAIL_TRAILER0);
    c.sd(p.wrapping_add(0xd8), TRAIL_TRAILER1);
    let stream = c.lw(gp.wrapping_add(GP_SPR_STREAM));
    let end = sx(p.wrapping_add(0xe0));
    let next64 = call_full(c, SPR_STREAM_END_BLOCK, [stream, end, 4, 0, 0, 0, 0, 0])?;
    let next = next64 as u32;

    let ring = rd32(c, gfx.wrapping_add(GM_RING));
    c.sw(gfx.wrapping_add(GM_CURSOR), next as u64);
    let count = c.lw(ring);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    if (count as i64) < RING_CAPACITY {
        append_ring_entry(c, ring, top, buf, next);
    }

    // Old tail: cursor, then the four render-state clears (each with a fresh top read).
    let cursor = rd32(c, gfx.wrapping_add(GM_CURSOR));
    let top4 = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let new_cursor = cursor.wrapping_add(0x10);
    c.sw(gfx.wrapping_add(GM_CURSOR), new_cursor as u64);
    let f4 = rd32(c, top4.wrapping_add(RS_WORD4)) & !3;
    wr32(c, top4.wrapping_add(RS_WORD4), f4);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let f8 = rd32(c, top.wrapping_add(RS_W2)) & 0xe000_03ff;
    wr32(c, top.wrapping_add(RS_W2), f8);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let f0 = rd32(c, top) & 0xffff_fc3f;
    wr32(c, top, f0);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let fc = rd32(c, top.wrapping_add(RS_W3)) & 0xc000_0000;
    wr32(c, top.wrapping_add(RS_W3), fc);
    Ok(sx(fc))
}

// --- DrawLineShape / v75 (0x00381f10). --------------------------------------------------------

/// `void PS2GraphicsMan_DrawLineShape(PS2GraphicsMan* self, const float* m, const float* rgba,
/// u64 tag)` (0x00381f10, the reference's `RenderSpline`): set the render-state prim bits,
/// refresh the view matrices when invalid, write the 0xb0-byte line-shape packet directly at
/// the uncached cursor alias (header, colour packed from `rgba * 128`, the 4x4 matrix at
/// `+0x50`, count/tag/trailer words), mask the cursor, queue the render-state snapshot in the
/// deferred ring when fewer than 2600 entries are queued and advance the cursor. Returns the
/// old body's whole 64-bit `v0` (the sign-extended new cursor).
pub fn ps2_graphics_man_v75(c: &mut Cpu, this: u64, m: u32, rgba: u32, tag: u64) -> R<u64> {
    let gfx = this as u32;

    // 'b_381f74: render-state prim bits, then the view matrix refresh when invalid.
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let f0 = (rd32(c, top) & 0xffff_fc3f) | 0xc0;
    wr32(c, top, f0);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let fc = rd32(c, top.wrapping_add(RS_W3)) & 0xc000_0000;
    wr32(c, top.wrapping_add(RS_W3), fc);
    if rd32(c, gfx.wrapping_add(GM_MATRICES_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }

    // 'b_382144: the packet is written at the uncached alias of the cursor word.
    let buf_lw = c.lw(gfx.wrapping_add(GM_CURSOR));
    let buf = buf_lw as u32;
    let p = buf | UNCACHED_ACCEL;

    c.sd(p, SHAPE_HEADER0);
    c.sd(p.wrapping_add(0x18), SHAPE_BLOCK_TAG);
    let v0_tag = tag | 0x8000;
    c.sd(p.wrapping_add(0x20), SHAPE_STATE_WORD);
    c.sd(p.wrapping_add(0x28), 0xe);
    let v1_header = v0_tag | SHAPE_TAG_HEADER;
    c.sd(p.wrapping_add(0x08), 0);
    c.sd(p.wrapping_add(0x10), 0);

    // Colour loads and `mul.s` in the old interleaved order; `cvt.w.s` + `mfc1` afterwards.
    let f2 = FpuF32(c.bus.read32(rgba.wrapping_add(0x08)));
    let a3 = p.wrapping_add(0x50);
    let f3 = FpuF32(c.bus.read32(rgba.wrapping_add(0x0c)));
    let f1 = FpuF32(c.bus.read32(rgba.wrapping_add(0x04)));
    let scale = FpuF32(COLOR_SCALE_128);
    let f2 = f2 * scale;
    let f4 = FpuF32(c.bus.read32(rgba));
    let f3 = f3 * scale;
    let f1 = f1 * scale;
    c.sd(p.wrapping_add(0x40), v1_header);
    let f4 = f4 * scale;
    c.sd(p.wrapping_add(0x38), 1);
    c.sd(p.wrapping_add(0x48), 4);

    let g_v0 = mfc_int(f2);
    let g_v1 = mfc_int(f3);
    let g_a2 = mfc_int(f1);
    let g_a0 = mfc_int(f4);
    let mut packed = g_v0 << 8;
    packed |= g_a2;
    packed |= g_v1 << 16;
    packed |= g_a0 << 24;
    packed |= COLOR_ALPHA_HIGH;
    c.sd(p.wrapping_add(0x30), packed);

    // CopyMat: all four rows are loaded before any is stored; VF1..4 keep the matrix rows.
    let mat = read_mat(c, m);
    write_mat(c, a3, mat);
    for i in 0..4 {
        publish_vf(c, 1 + i, mat[i]);
    }

    c.sd(p.wrapping_add(0x90), tag);
    c.sd(p.wrapping_add(0x98), 0);
    c.sd(p.wrapping_add(0xa0), 0);
    c.sd(p.wrapping_add(0xa8), SHAPE_TRAILER0);
    let new_p = p.wrapping_add(0xb0);
    let next_cursor = new_p & PACKET_HANDLE_MASK;
    let ring = rd32(c, gfx.wrapping_add(GM_RING));
    c.sw(gfx.wrapping_add(GM_CURSOR), next_cursor as u64);
    let count = c.lw(ring);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    if (count as i64) < RING_CAPACITY {
        append_ring_entry(c, ring, top, buf, next_cursor);
    }

    let cursor = rd32(c, gfx.wrapping_add(GM_CURSOR));
    let new_cursor = cursor.wrapping_add(0x10);
    c.sw(gfx.wrapping_add(GM_CURSOR), new_cursor as u64);
    Ok(sx(new_cursor))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_v86(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v86(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_v75(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v75(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_16f0,
        a_ps2_graphics_man_v86,
        "PS2GraphicsMan_DrawTrailB",
    ),
    (0x0038_1f10, a_ps2_graphics_man_v75, "DrawLineShape"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row
    /// `particle_30`).
    const GATE: u32 = DATA + 0x3a70;
    const MAGIC: u32 = 0x5e25_0038;
    const UNWIND_PC: u32 = 0x00de_ad00;
    const UNWIND_MARKER: u64 = 0xdead_beef_dead_beef;

    /// This module's private fixture range: `DATA + 0x14c_0000 .. DATA + 0x150_0000`. The
    /// deferred ring's key/flag words at `ring + 0x69cc0` extend past the nominal window because
    /// the ring layout is `0x69cc8` bytes.
    const F: u32 = DATA + 0x14c_0000;
    const RESULT: u32 = F;
    const CTRL: u32 = F + 0x100;
    const CTRL_UPDATE: u32 = CTRL + 0x00;
    const CTRL_BEGIN: u32 = CTRL + 0x04;
    const CTRL_END: u32 = CTRL + 0x08;
    const CTRL_UNWIND_UPDATE: u32 = CTRL + 0x0c;
    const CTRL_UNWIND_BEGIN: u32 = CTRL + 0x10;
    const CTRL_UNWIND_END: u32 = CTRL + 0x14;

    const TOP: u32 = F + 0x1000;
    const GFX: u32 = F + 0x4000;
    const RING: u32 = F + 0x10000;
    const OBJ: u32 = F + 0x12000;
    const MAT: u32 = F + 0x12000;
    const RGBA: u32 = F + 0x12100;
    const PKT: u32 = F + 0x14000;
    const STREAM: u32 = F + 0x3000;

    const ENTRY_V86: u32 = 0x0038_16f0;
    const ENTRY_V75: u32 = 0x0038_1f10;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32, a: u32) -> u64 {
        let hi = match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        };
        hi | a as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        for off in (0..0x30u32).step_by(4) {
            c.bus.write32(CTRL + off, 0);
        }
        c.bus.write32(CTRL_UNWIND_UPDATE, u32::MAX);
        c.bus.write32(CTRL_UNWIND_BEGIN, u32::MAX);
        c.bus.write32(CTRL_UNWIND_END, u32::MAX);
        r
    }

    /// Gated `PS2GraphicsMan_UpdateViewMatrices` fake; leaves `v0 = 0`.
    fn fake_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        let n = c.bus.read32(CTRL_UPDATE).wrapping_add(1);
        c.bus.write32(CTRL_UPDATE, n);
        c.g[V0][0] = 0;
        if c.bus.read32(CTRL_UNWIND_UPDATE) == n {
            c.g[V0][0] = UNWIND_MARKER;
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// Gated `SprStream_BeginBlock` fake; hands out a packet block in the fixture with high
    /// marker bits in `v0` (the body only keeps the low word).
    fn fake_begin(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let n = c.bus.read32(CTRL_BEGIN).wrapping_add(1);
        c.bus.write32(CTRL_BEGIN, n);
        let block = PKT + 0x20 * ((n - 1) % 4);
        c.g[V0][0] = 0xdead_beef_0000_0000 | block as u64;
        if c.bus.read32(CTRL_UNWIND_BEGIN) == n {
            c.g[V0][0] = UNWIND_MARKER;
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// Gated `SprStream_EndBlockAligned` fake; returns `end + 0x10` with high marker bits.
    fn fake_end(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_end), ssx3_ee::s12::f_0038f668__generated);
        }
        let n = c.bus.read32(CTRL_END).wrapping_add(1);
        c.bus.write32(CTRL_END, n);
        let next = c.g[A1][0] as u32;
        c.g[V0][0] = 0xffff_ffff_0000_0000 | next.wrapping_add(0x10) as u64;
        if c.bus.read32(CTRL_UNWIND_END) == n {
            c.g[V0][0] = UNWIND_MARKER;
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update,
                prev_cell(fake_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
                fake_begin,
                prev_cell(fake_begin),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F668),
                fake_end,
                prev_cell(fake_end),
            );
        });
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- PS2GraphicsMan_DrawTrailB (v86). -----------------------------------------------------
    // Branches reached over the 128 seeds: matrices-valid flag clear (calls
    // `PS2GraphicsMan_UpdateViewMatrices`) and set; ring count below 2600 (appends the snapshot,
    // key and flag fields) and at/above 2600 (skips it); unwinds in the update, begin and end
    // stream calls; the four packet copy loops (matrix 4 quads, zero 1, ones 1, object 5) with
    // their old event back-edge heads (never due at 60 Hz); high halves on `self` (forwarded
    // whole to the update call) and `obj`; edge and normal matrix/object floats; 4 packet offsets.

    pair!(
        old_v86,
        new_v86,
        ssx3_ee::s12::f_003816f0__generated,
        a_ps2_graphics_man_v86
    );

    #[test]
    fn ps2_graphics_man_v86_boundary() {
        install_fakes();
        fakes::boundary(old_v86, new_v86, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_V86);
            let un_update = seed % 32 == 5;
            let un_begin = seed % 32 == 6;
            let un_end = seed % 32 == 7;
            let valid = ((seed / 2) % 2 == 1) && !un_update;
            let full = (seed / 4) % 2 == 1;

            c.bus.write32(GAME_GP + GP_SPR_STREAM, STREAM);
            c.bus.write32(GFX + GM_STATE_TOP, TOP);
            c.bus.write32(GFX + GM_MATRICES_VALID, valid as u32);
            c.bus.write32(GFX + GM_RING, RING);
            c.bus
                .write32(GFX + GM_CURSOR, PKT + 0x10 * ((seed / 32) % 4));
            fill(c, &mut r, TOP, 0x20 / 4);
            fill(c, &mut r, OBJ, 0x50 / 4);
            for i in 0..16u32 {
                let v = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                c.bus.write32(GFX + GM_VIEW_PROJ + 4 * i, v);
            }
            for i in 0..16u32 {
                let v = if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                c.bus.write32(OBJ + OBJ_MAT + 4 * i, v);
            }
            fill(c, &mut r, PKT, 0x200 / 4);
            let count = if full {
                2600 + (seed % 5) as u32
            } else {
                (seed / 8) % 4
            };
            fill(c, &mut r, RING + RING_ENTRIES, 0x400 / 4);
            c.bus.write32(RING + RING_COUNT, count);
            c.bus.write32(RING + RING_KEY, r.next_u32());
            c.bus.write32(RING + RING_SCISSOR, r.next_u32());

            if un_update {
                c.bus.write32(CTRL_UNWIND_UPDATE, 1);
            }
            if un_begin {
                c.bus.write32(CTRL_UNWIND_BEGIN, 1);
            }
            if un_end {
                c.bus.write32(CTRL_UNWIND_END, 1);
            }

            c.g[A0][0] = high_bits(&mut r, seed, GFX);
            c.g[A1][0] = high_bits(&mut r, seed + 1, OBJ);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- DrawLineShape (v75). -----------------------------------------------------------------
    // Branches reached over the 128 seeds: matrices-valid flag clear (calls
    // `PS2GraphicsMan_UpdateViewMatrices`) and set; ring count below 2600 (appends the snapshot,
    // key and flag fields) and at/above 2600 (skips it); unwind in the update call; high halves
    // on `self` (forwarded whole to update), `m` and `rgba`, and a whole 64-bit `tag` stored in
    // the packet header and count words; edge/normal colour floats through the PS2 multiply and
    // cvt; edge/normal matrix rows through the VU0 copy; 4 packet cursor offsets.

    pair!(
        old_v75,
        new_v75,
        ssx3_ee::s12::f_00381f10__generated,
        a_ps2_graphics_man_v75
    );

    #[test]
    fn ps2_graphics_man_v75_boundary() {
        install_fakes();
        fakes::boundary(old_v75, new_v75, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_V75);
            let un_update = seed % 32 == 5;
            let valid = ((seed / 2) % 2 == 1) && !un_update;
            let full = (seed / 4) % 2 == 1;

            c.bus.write32(GFX + GM_STATE_TOP, TOP);
            c.bus.write32(GFX + GM_MATRICES_VALID, valid as u32);
            c.bus.write32(GFX + GM_RING, RING);
            c.bus
                .write32(GFX + GM_CURSOR, PKT + 0x10 * ((seed / 32) % 4));
            fill(c, &mut r, TOP, 0x20 / 4);
            for i in 0..16u32 {
                let v = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                c.bus.write32(MAT + 4 * i, v);
            }
            for i in 0..4u32 {
                let v = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(1.5)
                };
                c.bus.write32(RGBA + 4 * i, v);
            }
            fill(c, &mut r, PKT, 0x200 / 4);
            let count = if full {
                2600 + (seed % 5) as u32
            } else {
                (seed / 8) % 4
            };
            fill(c, &mut r, RING + RING_ENTRIES, 0x400 / 4);
            c.bus.write32(RING + RING_COUNT, count);
            c.bus.write32(RING + RING_KEY, r.next_u32());
            c.bus.write32(RING + RING_SCISSOR, r.next_u32());

            if un_update {
                c.bus.write32(CTRL_UNWIND_UPDATE, 1);
            }

            let tag = match seed % 4 {
                0 => (seed as u64) << 4,
                1 => 0xdead_beef_0000_0000 | (seed as u64),
                2 => 0xffff_ffff_0000_0000 | (seed as u64),
                _ => full64(&mut r),
            };
            c.g[A0][0] = high_bits(&mut r, seed, GFX);
            c.g[A1][0] = high_bits(&mut r, seed + 1, MAT);
            c.g[A2][0] = high_bits(&mut r, seed + 2, RGBA);
            c.g[A3][0] = tag;
        });
    }
}
