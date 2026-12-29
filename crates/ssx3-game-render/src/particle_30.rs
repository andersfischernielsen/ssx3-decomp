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
//! `DrawLineStrip` (0x00381ad0, old `PS2GraphicsMan_v73`): vertices, the previous point and the
//! clip codes are Rust values. The used part of the old `0x190`-byte frame (`0xd0` bytes) is
//! lent (`scratch::lend`) with the same offsets (builder context at `+0x10`, current point at
//! `+0x30`, per-branch clip arrays) only because the register-level callees `LineStrip_*` and
//! `ClipLineSegment` take them by pointer (the builder may keep those pointers): each array is
//! filled just before its call and the callee's result is not read back except the clip result
//! `v0`. Accepted bridge: those callees have no value cores yet (they live in `particle_4/5/18/19`,
//! which this list does not own).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU/GPR
//! scratch leftovers, `v0` on the unwind paths beyond what the callee left, stale argument
//! registers for callees that ignore them, and event back-edge delivery timing (native code
//! charges no cycles, so the 60 Hz boundary fixtures never make an event due; the old event
//! checks stay at the same back edges). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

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
pub(crate) fn append_ring_entry(c: &mut Cpu, ring: u32, top: u32, pkt: u32, next: u32) {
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

// --- DrawLineStrip / v73 (0x00381ad0). ---------------------------------------------------------

const LS_INIT: u32 = 0x0038_4d98;
const LS_ADD_VERTEX: u32 = 0x0038_4fd0;
const LS_BEGIN: u32 = 0x0038_50a8;
const LS_FINISH: u32 = 0x0038_4e50;
const LS_CLIP: u32 = 0x0038_3a10;
/// `cPS2GraphicsMan` fields: screen-world matrix, clip box minimum / maximum (x, y, z floats).
const GM_SCREEN_WORLD: u32 = 0x6b30;
const GM_CLIP_MIN: u32 = 0x6b70;
const GM_CLIP_MAX: u32 = 0x6b80;
/// Guest memory `DrawLineStrip` lends its callees: the old frame's `+0x00..+0xd0` (builder context
/// at `+0x10`, current point at `+0x30`, clip arrays at `+0x40..+0xd0`), same offsets.
const LINE_STRIP_FRAME: u32 = 0xd0;
/// Size of one line vertex (`sVtx`), its position quad at `+0x20`.
const LS_VERTEX: u32 = 0x30;
const LS_VERTEX_POS: u32 = 0x20;

/// Aligned quadword read (`lq`/`lqc2` ignore the low four address bits).
fn qr(c: &mut Cpu, a: u32) -> V4 {
    read_quad(c, a & !0xf)
}

/// Copy `n` quadwords from `src` to `dst` (the old `lq`/`sq` pairs).
fn copy_quads(c: &mut Cpu, src: u32, dst: u32, n: u32) {
    for i in 0..n {
        let q = c.bus.read128(src.wrapping_add(0x10 * i) & !0xf);
        c.bus.write128(dst.wrapping_add(0x10 * i) & !0xf, q);
    }
}

/// The 4-bit-pair clip code of a projected point: bit 1/0 outside the x range, 8/4 outside y,
/// and for a point behind the eye (`w < 0`) the old `^ 0x2f` flip instead of the z bits 0x20/0x10.
fn line_clip_code(c: &mut Cpu, gfx: u32, x: FpuF32, y: FpuF32, z: FpuF32, w: FpuF32) -> u32 {
    let fl = |c: &mut Cpu, off: u32| FpuF32(c.lw(gfx.wrapping_add(off)) as u32);
    let (minx, miny, minz) = (
        fl(c, GM_CLIP_MIN),
        fl(c, GM_CLIP_MIN + 4),
        fl(c, GM_CLIP_MIN + 8),
    );
    let (maxx, maxy, maxz) = (
        fl(c, GM_CLIP_MAX),
        fl(c, GM_CLIP_MAX + 4),
        fl(c, GM_CLIP_MAX + 8),
    );
    let mut code = 0u32;
    if x.lt(minx) {
        code = 2;
    }
    if maxx.lt(x) {
        code |= 1;
    }
    if y.lt(miny) {
        code |= 8;
    }
    if maxy.lt(y) {
        code |= 4;
    }
    if w.lt(FpuF32::ZERO) {
        code ^= 0x2f;
    } else {
        if minz.lt(z) {
            code |= 0x20;
        }
        if z.lt(maxz) {
            code |= 0x10;
        }
    }
    code
}

/// `void PS2GraphicsMan_DrawLineStrip(PS2GraphicsMan* self, int n, const sVtx* vtx)` (0x00381ad0,
/// the reference's `RenderLineStrip`): refresh the view matrices when invalid, open a line-strip
/// builder on the packet cursor, project every vertex by the screen-world matrix (perspective
/// divide, clip code against the clip box) and feed the builder: inside points extend the strip,
/// a segment that crosses the box is clipped by `ClipLineSegment` and starts, extends or is
/// dropped from the strip; finally close the strip.
pub fn ps2_graphics_man_v73(c: &mut Cpu, this: u64, n: u32, vtx: u64) -> R<()> {
    let gfx = this as u32;
    if rd32(c, gfx.wrapping_add(GM_MATRICES_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    // The builder context, the current point and the clip arrays are lent to the callees at the
    // old frame's offsets (the builder may keep pointers into them across calls).
    lend(c, LINE_STRIP_FRAME, |c, frame| -> R<()> {
        let ctx = sx(frame.wrapping_add(0x10));
        let cur_at = frame.wrapping_add(0x30);
        call_full(
            c,
            LS_INIT,
            [ctx, sx(gfx.wrapping_add(GM_CURSOR)), 0, 0, 0, 0, 0, 0],
        )?;
        let n = n as i32 as i64;
        let mut i: i64 = 0;
        let mut prev_code: u64 = u64::MAX;
        let mut prev: [u32; 4] = [0; 4];
        let mut v = vtx;
        while i < n {
            let v32 = v as u32;
            // 'b_381bb4: the VU0 `mula`/`madda`/`madda`/`madd` product with the matrix rows.
            let pos = qr(c, v32.wrapping_add(LS_VERTEX_POS));
            let mat = read_mat(c, gfx.wrapping_add(GM_SCREEN_WORLD));
            let (prod, acc) = combine(&mat, pos);
            for (k, row) in mat.into_iter().enumerate() {
                publish_vf(c, 4 + k, row);
            }
            publish_vf(c, 8, pos);
            publish_vf(c, 12, prod);
            vu0_scratch::set_acc(c, 0b1111, as_vec4(acc));
            // The old `sqc2` of the product into the lent clip-array area, kept for a builder that
            // still holds a pointer there.
            write_quad(c, frame.wrapping_add(0x40), prod);

            let w = FpuF32(prod[3].0);
            let inv_w = FpuF32::ONE.div(w);
            let x = FpuF32(prod[0].0) * inv_w;
            let y = FpuF32(prod[1].0) * inv_w;
            let z = FpuF32(prod[2].0);
            let cur = [x.0, y.0, z.0, inv_w.0];
            for (k, bits) in cur.into_iter().enumerate() {
                c.sw(cur_at.wrapping_add(4 * k as u32), bits as u64);
            }
            let code = line_clip_code(c, gfx, x, y, z, inv_w) as u64;

            // The frame arrays the segment branches hand to `ClipLineSegment` and the builder.
            let prev_vtx = v32.wrapping_sub(LS_VERTEX);
            let fill = |c: &mut Cpu, verts: u32, points: u32, codes: u32| {
                copy_quads(c, prev_vtx, verts, 3);
                copy_quads(c, v32, verts.wrapping_add(LS_VERTEX), 3);
                for (k, bits) in prev.into_iter().enumerate() {
                    c.sw(points.wrapping_add(4 * k as u32), bits as u64);
                }
                for (k, bits) in cur.into_iter().enumerate() {
                    c.sw(points.wrapping_add(0x10 + 4 * k as u32), bits as u64);
                }
                c.sw(codes, prev_code);
                c.sw(codes.wrapping_add(4), code);
            };
            let cur_ptr = sx(cur_at);
            if code == 0 {
                if prev_code == 0 {
                    call_full(c, LS_ADD_VERTEX, [ctx, v, cur_ptr, 0, 0, 0, 0, 0])?;
                } else if i != 0 {
                    let (verts, points, codes) = (
                        frame.wrapping_add(0x50),
                        frame.wrapping_add(0xb0),
                        frame.wrapping_add(0x40),
                    );
                    // Old layout: points[0] at +0xb0, points[1] at +0xc0, codes at +0x40/+0x44.
                    fill(c, verts, points, codes);
                    call_full(
                        c,
                        LS_CLIP,
                        [this, sx(verts), sx(points), sx(codes), 0, 0, 0, 0],
                    )?;
                    call_full(c, LS_BEGIN, [ctx, sx(verts), sx(points), 0, 0, 0, 0, 0])?;
                    call_full(c, LS_ADD_VERTEX, [ctx, v, cur_ptr, 0, 0, 0, 0, 0])?;
                } else {
                    call_full(c, LS_BEGIN, [ctx, v, cur_ptr, 0, 0, 0, 0, 0])?;
                }
            } else if prev_code == 0 || prev_code & code == 0 {
                let (verts, points, codes) = (
                    frame.wrapping_add(0x40),
                    frame.wrapping_add(0xa0),
                    frame.wrapping_add(0xc0),
                );
                fill(c, verts, points, codes);
                let kept = call_full(
                    c,
                    LS_CLIP,
                    [this, sx(verts), sx(points), sx(codes), 0, 0, 0, 0],
                )?;
                let second = (sx(frame.wrapping_add(0x70)), sx(frame.wrapping_add(0xb0)));
                if prev_code == 0 {
                    call_full(c, LS_ADD_VERTEX, [ctx, second.0, second.1, 0, 0, 0, 0, 0])?;
                } else if kept != 0 {
                    call_full(c, LS_BEGIN, [ctx, sx(verts), sx(points), 0, 0, 0, 0, 0])?;
                    call_full(c, LS_ADD_VERTEX, [ctx, second.0, second.1, 0, 0, 0, 0, 0])?;
                }
            }
            prev = cur;
            prev_code = code;
            v = sx(v32.wrapping_add(LS_VERTEX));
            i += 1;
        }
        call_full(c, LS_FINISH, [ctx, 2, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_v73(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v73(c, arg64(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_v75(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v75(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_1ad0,
        a_ps2_graphics_man_v73,
        "PS2GraphicsMan_DrawLineStrip",
    ),
    (
        0x0038_16f0,
        a_ps2_graphics_man_v86,
        "PS2GraphicsMan_DrawTrailB",
    ),
    (0x0038_1f10, a_ps2_graphics_man_v75, "DrawLineShape"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row
    /// `particle_30`).
    const GATE: u32 = DATA + 0x3a70;
    const MAGIC: u32 = 0x5e25_0038;
    const UNWIND_PC: u32 = 0xdead_ff00;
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

    // --- DrawLineStrip (v73). -----------------------------------------------------------------
    // The five register-level callees are gated fakes that journal the bytes behind every pointer
    // they are given (builder context words, vertex and point records, clip arrays, codes), so the
    // frame offsets and the copied records are compared, not only the pointer values. The clip fake
    // mutates the arrays in place (the builder calls must then see the mutated data) and answers
    // `v0` from a per-seed bit mask. Branches reached over the 192 seeds: matrices-valid clear/set
    // (update call); n <= 0 (open and close only), 1..5 vertices; every vertex inside (strip
    // extension), the first vertex inside (begin), inside after outside (clip + begin + add),
    // outside after inside (clip + add), outside after outside with and without a common clip bit
    // (clip, kept or dropped), the `w < 0` flip; edge floats through the divide; unwind in the
    // update call, the open call and a mid-loop builder call; a whole 64-bit `vtx` lane and `self`.

    const CTRL_LS_CLIP_BITS: u32 = CTRL + 0x20;
    const CTRL_LS_CALLS: u32 = CTRL + 0x24;
    const CTRL_LS_UNWIND_AT: u32 = CTRL + 0x28;
    const LS_JOURNAL: u32 = F + 0x2_0000;
    const LS_JOURNAL_N: u32 = LS_JOURNAL;
    const LS_ENTRY: u32 = 0xa0;
    const LS_VTXS: u32 = F + 0x16000;
    const ENTRY_V73: u32 = 0x0038_1ad0;

    fn ls_journal(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(LS_JOURNAL_N);
        let at = LS_JOURNAL + 0x10 + LS_ENTRY * n;
        c.bus.write32(LS_JOURNAL_N, n + 1);
        c.bus.write32(at, target);
        let copy = |c: &mut Cpu, src: u32, dst: u32, bytes: u32| {
            for k in (0..bytes).step_by(4) {
                let w = c.bus.read32(src.wrapping_add(k));
                c.bus.write32(dst + k, w);
            }
        };
        let (a1, a2, a3) = (c.g[A1][0] as u32, c.g[A2][0] as u32, c.g[A3][0] as u32);
        match target {
            0x0038_4d98 | 0x0038_4e50 => c.bus.write32(at + 4, a1),
            0x0038_4fd0 | 0x0038_50a8 => {
                copy(c, a1, at + 0x10, 0x30);
                copy(c, a2, at + 0x40, 0x10);
            }
            _ => {
                copy(c, a1, at + 0x10, 0x60);
                copy(c, a2, at + 0x70, 0x20);
                copy(c, a3, at + 0x90, 8);
            }
        }
    }

    fn ls_fake(c: &mut Cpu, target: u32) {
        ls_journal(c, target);
        let calls = c.bus.read32(CTRL_LS_CALLS).wrapping_add(1);
        c.bus.write32(CTRL_LS_CALLS, calls);
        c.g[V0][0] = 0;
        match target {
            0x0038_4d98 => {
                let ctx = c.g[A0][0] as u32;
                for k in 0..5u32 {
                    c.bus.write32(ctx + 4 * k, 0x0c00_0000 + k);
                }
            }
            0x0038_3a10 => {
                let (verts, points) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
                let w = c.bus.read32(verts);
                c.bus
                    .write32(verts, w ^ (0x1111_1111u32.wrapping_mul(calls)));
                let w = c.bus.read32(verts + 0x34);
                c.bus.write32(verts + 0x34, w.wrapping_add(calls));
                let w = c.bus.read32(points + 8);
                c.bus.write32(points + 8, w ^ 0x5a5a_5a5a);
                let w = c.bus.read32(points + 0x10);
                c.bus.write32(points + 0x10, w ^ 0xa5a5_a5a5);
                let bits = c.bus.read32(CTRL_LS_CLIP_BITS);
                // Clipped away is a whole zero; one in the low word alone is not.
                let at = (calls - 1) % 16;
                c.g[V0][0] = match (bits >> at & 1, bits >> (at + 16) & 1) {
                    (1, _) => 0xdead_beef_0000_0001,
                    (_, 1) => 0xdead_beef_0000_0000,
                    _ => 0,
                };
            }
            _ => {}
        }
        if c.bus.read32(CTRL_LS_UNWIND_AT) == calls {
            c.g[V0][0] = UNWIND_MARKER;
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
        fakes::may_unwind(c);
    }

    macro_rules! ls_fakes {
        ($($name:ident $slot:ident $gen:ident $target:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::s12::$gen);
                    }
                    ls_fake(c, $target);
                }
            )*
            fn install_ls_fakes() {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(addr_of_mut!(ssx3_ee::s12::$slot), $name, prev_cell($name));)*
                });
            }
        };
    }

    ls_fakes! {
        ls_init OVERRIDE_00384D98 f_00384d98__generated 0x0038_4d98;
        ls_add OVERRIDE_00384FD0 f_00384fd0__generated 0x0038_4fd0;
        ls_begin OVERRIDE_003850A8 f_003850a8__generated 0x0038_50a8;
        ls_finish OVERRIDE_00384E50 f_00384e50__generated 0x0038_4e50;
        ls_clip OVERRIDE_00383A10 f_00383a10__generated 0x0038_3a10;
    }

    pair!(
        old_v73,
        new_v73,
        ssx3_ee::s12::f_00381ad0__generated,
        a_ps2_graphics_man_v73
    );

    #[test]
    fn ps2_graphics_man_v73_boundary() {
        install_fakes();
        install_ls_fakes();
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY_V73);
            let valid = (seed / 2) % 2 == 1;
            let n: i32 = match seed % 8 {
                0 => 0,
                1 => -2,
                k => k as i32 - 1,
            };
            c.bus.write32(GFX + GM_STATE_TOP, TOP);
            c.bus.write32(GFX + GM_MATRICES_VALID, valid as u32);
            c.bus
                .write32(GFX + GM_CURSOR, PKT + 0x10 * ((seed / 32) % 4));
            fill(c, &mut r, TOP, 0x20 / 4);
            // Screen-world matrix: mostly identity-like so vertices land inside, perturbed by seed.
            for row in 0..4u32 {
                for col in 0..4u32 {
                    let base = if row == col { 1.0f32 } else { 0.0 };
                    let v = if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        (base + f32::from_bits(r.f32(0.25))).to_bits()
                    };
                    c.bus.write32(GFX + GM_SCREEN_WORLD + 16 * row + 4 * col, v);
                }
            }
            // Clip box: x/y in [-1, 1], z in [-2, 2] (min is the near bound).
            let lim = [-1.0f32, -1.0, -2.0, 1.0, 1.0, 2.0];
            for (k, f) in lim.into_iter().enumerate() {
                let off = if k < 3 {
                    GM_CLIP_MIN + 4 * k as u32
                } else {
                    GM_CLIP_MAX + 4 * (k as u32 - 3)
                };
                c.bus.write32(GFX + off, f.to_bits());
            }
            for k in 0..8u32 {
                let at = LS_VTXS + 0x30 * k;
                fill(c, &mut r, at, 0x30 / 4);
                let spread = if (seed >> (k % 4)) & 1 == 1 { 3.0 } else { 0.8 };
                for lane in 0..3u32 {
                    c.bus.write32(at + 0x20 + 4 * lane, r.f32(spread));
                }
                c.bus.write32(
                    at + 0x2c,
                    if (seed >> (k + 1)) & 7 == 5 {
                        (-1.0f32).to_bits()
                    } else {
                        1.0f32.to_bits()
                    },
                );
            }
            c.bus.write32(LS_JOURNAL_N, 0);
            c.bus.write32(CTRL_LS_CLIP_BITS, r.next_u32());
            c.bus.write32(CTRL_LS_CALLS, 0);
            c.bus.write32(CTRL_LS_UNWIND_AT, 0);
            match seed % 32 {
                5 => c.bus.write32(CTRL_UNWIND_UPDATE, 1),
                6 => c.bus.write32(CTRL_LS_UNWIND_AT, 1),
                7 => c.bus.write32(CTRL_LS_UNWIND_AT, 3),
                _ => {}
            }
            if seed % 32 == 5 {
                c.bus.write32(GFX + GM_MATRICES_VALID, 0);
            }
            c.g[A0][0] = high_bits(&mut r, seed, GFX);
            c.g[A1][0] = full64(&mut r) & 0xffff_ffff_0000_0000 | (n as u32) as u64;
            c.g[A2][0] = high_bits(&mut r, seed + 2, LS_VTXS + 0x30 * (seed % 2));
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(old_v73, new_v73, 192, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_v73,
            new_v73,
            512,
            32,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }
}
