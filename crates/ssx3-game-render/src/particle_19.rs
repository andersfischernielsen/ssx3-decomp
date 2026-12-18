//! `particle_19` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-19`): `LineStrip_Begin`, `BezierPatchCache_Free`,
//! `DetailSystem_Update` and `PS2GraphicsMan_DrawSprite3D`.
//!
//! The line-strip packet builder, the Bezier patch cache, the graphics manager, the draw-state
//! record and the deferred-draw ring stay in guest RAM at their real layouts, reached through
//! the named offsets below. Calls into code that is still register-level (`LineStrip_Close`,
//! `LineStrip_AddVertex`, `EA_MemFree`, `PS2GraphicsMan_UpdateViewMatrices`) stay `gcall`/
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated twins' calls through the shard wrappers.
//!
//! Floats: `DrawSprite3D` projects the sprite centre with the VU0 matrix-vector operation order
//! (`mula`/`madda`/`madda`/`madd`) on [`VuF32`], runs the reciprocal, screen scaling and
//! `lo`/`hi` corner offsets on [`FpuF32`]/[`VuF32`] in the old operation order, evaluates both
//! clip outcode tests with the total-order compares (`c.lt.s`), converts the packed packet
//! fields with `cvt.w.s` and sign-extends them as `mfc1` does. The final VU0 register/ACC
//! leftovers of the projection are published through `ps2f::vu0_scratch`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (the old
//! `DrawSprite3D` `0xc0`-byte frame and `LineStrip_Begin`/`BezierPatchCache_Free` frames are
//! stack scratch only), GPR scratch leftovers (`lq`/`sq`/`ldl`/`ldr` temporaries), the
//! incidental `v0` of void `LineStrip_Begin`/`BezierPatchCache_Free` except where callees leave
//! it, stale argument registers for callees that ignore them, and the `v0` of the
//! `UpdateViewMatrices` unwind path (left as the unwound callee left it). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

const LINE_STRIP_CLOSE: u32 = 0x0038_4dc0;
const LINE_STRIP_ADD_VERTEX: u32 = 0x0038_4fd0;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `sPartGsCtx` (line-strip packet builder) fields.
const CTX_P: u32 = 0x04;
const CTX_PACKET_START: u32 = 0x08;
const CTX_STRIP_TAGS: u32 = 0x0c;
const CTX_COUNT: u32 = 0x10;

/// `cPS2GraphicsMan` fields.
const GM_MATRICES_VALID: u32 = 0x6b90;
const GM_SCREEN_WORLD: u32 = 0x6b30;
const GM_SCREEN_SCALE_X: u32 = 0x6af0;
const GM_SCREEN_SCALE_Y: u32 = 0x6b04;
const GM_VIF_CURSOR: u32 = 0x5a00;
const GM_DEFER_MAN: u32 = 0x18f0;
const GM_DRAW_STATE: u32 = 0xe84;

/// Clip-bound words (`mClipMin.x/y/z`, `mClipMax.x/y/z`).
const CLIP_X_MIN: u32 = 0x6b70;
const CLIP_Y_MIN: u32 = 0x6b74;
const CLIP_Z_MAX: u32 = 0x6b78;
const CLIP_X_MAX: u32 = 0x6b80;
const CLIP_Y_MAX: u32 = 0x6b84;
const CLIP_Z_MIN: u32 = 0x6b88;

/// `cPS2DeferManager` ring layout (`0x69cc8` bytes).
#[cfg(all(test, feature = "ee-reference"))]
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_ENTRY_SHIFT: u32 = 7;
const RING_ACTIVE_VIEW: u32 = 0x69cc0;
const RING_ACTIVE_PORT: u32 = 0x69cc4;
const RING_CAPACITY: i64 = 2600;
const RING_UNCACHED: u32 = 0x3000_0000;

/// Deferred-draw record fields (`0x80`-byte stride).
const ENTRY_BUF: u32 = 0x14;
const ENTRY_TAIL: u32 = 0x18;
const ENTRY_VIEW: u32 = 0x1c;
const ENTRY_CONT: u32 = 0x1e;

/// Draw-state record fields (`0x14` bytes).
const RS_BITGROUPS2: u32 = 0x08;
const RS_TEX: u32 = 0x10;

/// Sprite GIF packet constants.
const PACKET_MASK: u32 = 0x0fff_ffff;
const PACKET_BYTES: u32 = 0x60;
const PACKET_TAIL_ADVANCE: u32 = 0x10;
const PACKET_Q0: u128 = 0x0000_0000_1000_0005;
const PACKET_Q3: u64 = 0x5000_0004u64 << 32;
const PACKET_Q4: u64 = (0x6400_0000u64 << 32) | 0x8001;
const PACKET_Q5: u64 = 0x0052_5120;
const PACKET_Q6: u64 = 0x5e;
const GS_Q_WORD: u64 = 0x3f80_0000;
const COLOR_SCALE_128: FpuF32 = FpuF32(0x4300_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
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

fn free_if(c: &mut Cpu, p: u64) -> R<()> {
    if p != 0 {
        let _ = gcall(c, EA_MEM_FREE, [p as u32])?;
    }
    Ok(())
}

/// Read eight bytes without alignment requirements (the old `ldl`/`ldr` pair).
fn rd64u(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// Write eight bytes without alignment requirements (the old `sdl`/`sdr` pair).
fn wr64u(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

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
fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn read_mat(c: &mut Cpu, at: u32) -> Mat4 {
    [
        rdq(c, at),
        rdq(c, at.wrapping_add(0x10)),
        rdq(c, at.wrapping_add(0x20)),
        rdq(c, at.wrapping_add(0x30)),
    ]
}

/// The old `mula`/`madda`/`madda`/`madd` matrix-vector product: returns the four-lane result
/// and the accumulator after the first three terms.
fn mat_vec(m: &Mat4, v: V4) -> (V4, V4) {
    let mut out = [VuF32::ZERO; 4];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = m[0][l] * v[0];
        let a1 = VuF32::madd(a0, m[1][l], v[1]);
        let a2 = VuF32::madd(a1, m[2][l], v[2]);
        acc[l] = a2;
        out[l] = VuF32::madd(a2, m[3][l], v[3]);
    }
    (out, acc)
}

// --- LineStrip_Begin (0x3850a8). ---------------------------------------------------------------

/// `void LineStrip_Begin(sPartGsCtx* ctx, sPartGsVtx* v, sPartGsPos* pos)` (0x0038_50a8): open a
/// strip: with `ctx->packetStart` clear, take `ctx->p` as the packet start and advance `ctx->p`
/// by `0x20`; otherwise close the previous strip when `ctx->stripTags` is set. Then reset
/// `ctx->count`, tag the strip header at `ctx->p` (moving `ctx->p` past its six quadwords) and
/// add the first vertex.
pub fn line_strip_begin(c: &mut Cpu, ctx: u32, v: u32, pos: u32) -> R<()> {
    if rd32(c, ctx.wrapping_add(CTX_PACKET_START)) == 0 {
        let p = rd32(c, ctx.wrapping_add(CTX_P));
        c.sw(ctx.wrapping_add(CTX_PACKET_START), p as u64);
        c.sw(ctx.wrapping_add(CTX_P), p.wrapping_add(0x20) as u64);
    } else if rd32(c, ctx.wrapping_add(CTX_STRIP_TAGS)) != 0 {
        let _ = gcall(c, LINE_STRIP_CLOSE, [ctx])?;
    }
    let tags = rd32(c, ctx.wrapping_add(CTX_P));
    c.sw(ctx.wrapping_add(CTX_COUNT), 0);
    let next = tags.wrapping_add(0x30);
    c.sw(ctx.wrapping_add(CTX_P), next as u64);
    c.sw(ctx.wrapping_add(CTX_STRIP_TAGS), tags as u64);
    let _ = gcall(c, LINE_STRIP_ADD_VERTEX, [ctx, v, pos])?;
    Ok(())
}

// --- BezierPatchCache_Free (0x3737d0). ---------------------------------------------------------

/// `void BezierPatchCache_Free(BezierPatchCache* self)` (0x0037_37d0): release the twenty-one
/// owned buffer pointers through `EA_MemFree` and clear them, mirroring the old body's load,
/// call and clear order (including the deferred third free of each group).
pub fn bezier_patch_cache_free(c: &mut Cpu, this: u32) -> R<()> {
    let at = |off: u32| this.wrapping_add(off);
    let p0c = c.lw(at(0x0c));
    free_if(c, p0c)?;
    let p10 = c.lw(at(0x10));
    free_if(c, p10)?;
    let p14 = c.lw(at(0x14));
    free_if(c, p14)?;
    let p24 = c.lw(at(0x24));
    c.sw(at(0x0c), 0);
    c.sw(at(0x10), 0);
    let p24_none = p24 == 0;
    c.sw(at(0x14), 0);
    if !p24_none {
        free_if(c, p24)?;
    }
    let p28 = c.lw(at(0x28));
    free_if(c, p28)?;
    let p2c = c.lw(at(0x2c));
    free_if(c, p2c)?;
    let p48 = c.lw(at(0x48));
    c.sw(at(0x24), 0);
    c.sw(at(0x28), 0);
    let p48_none = p48 == 0;
    c.sw(at(0x2c), 0);
    if !p48_none {
        free_if(c, p48)?;
    }
    let p4c = c.lw(at(0x4c));
    free_if(c, p4c)?;
    let p50 = c.lw(at(0x50));
    free_if(c, p50)?;
    let p54 = c.lw(at(0x54));
    c.sw(at(0x48), 0);
    c.sw(at(0x4c), 0);
    let p54_none = p54 == 0;
    c.sw(at(0x50), 0);
    if !p54_none {
        free_if(c, p54)?;
    }
    let p58 = c.lw(at(0x58));
    free_if(c, p58)?;
    let p5c = c.lw(at(0x5c));
    free_if(c, p5c)?;
    let p60 = c.lw(at(0x60));
    c.sw(at(0x54), 0);
    c.sw(at(0x58), 0);
    let p60_none = p60 == 0;
    c.sw(at(0x5c), 0);
    if !p60_none {
        free_if(c, p60)?;
    }
    let p64 = c.lw(at(0x64));
    free_if(c, p64)?;
    let p68 = c.lw(at(0x68));
    free_if(c, p68)?;
    let p1b4 = c.lw(at(0x1b4));
    c.sw(at(0x60), 0);
    c.sw(at(0x64), 0);
    let p1b4_none = p1b4 == 0;
    c.sw(at(0x68), 0);
    if !p1b4_none {
        free_if(c, p1b4)?;
    }
    let p1b8 = c.lw(at(0x1b8));
    free_if(c, p1b8)?;
    let p1bc = c.lw(at(0x1bc));
    free_if(c, p1bc)?;
    let p1c0 = c.lw(at(0x1c0));
    c.sw(at(0x1b4), 0);
    c.sw(at(0x1b8), 0);
    let p1c0_none = p1c0 == 0;
    c.sw(at(0x1bc), 0);
    if !p1c0_none {
        free_if(c, p1c0)?;
    }
    let p1c4 = c.lw(at(0x1c4));
    free_if(c, p1c4)?;
    let p1c8 = c.lw(at(0x1c8));
    if p1c8 != 0 {
        free_if(c, p1c8)?;
    }
    c.sw(at(0x1c8), 0);
    c.sw(at(0x1c0), 0);
    c.sw(at(0x1c4), 0);
    Ok(())
}

// --- DetailSystem_Update (0x375a00). -----------------------------------------------------------

/// `void DetailSystem_Update(void*)` (0x0037_5a00): empty leaf (no-op).
pub fn detail_system_update() {}

// --- PS2GraphicsMan_DrawSprite3D (0x377cf0). ---------------------------------------------------

/// `void PS2GraphicsMan_DrawSprite3D(self, pos, size, uv0, uv1, col)` (0x0037_7cf0): refresh
/// the view matrices when stale, project the sprite centre by `mScreenWorld`, scale the half
/// extents by the screen matrix and reciprocal `w`, reject the sprite when both screen-space
/// corners share a clip code, else emit the two-corner sprite GIF packet and queue its deferred
/// ring entry while the ring has room, then advance the VIF cursor by `0x10`. Returns the old
/// body's live `v0` word.
pub fn draw_sprite3d(
    c: &mut Cpu,
    self_full: u64,
    pos: u32,
    size: u32,
    uv0: u32,
    uv1: u32,
    col: u32,
) -> R<u32> {
    let g = self_full as u32;
    if rd32(c, g.wrapping_add(GM_MATRICES_VALID)) == 0 {
        let _ = call_full(c, UPDATE_VIEW_MATRICES, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    // Project pos by mScreenWorld (lqc2/lqc2 rows then mula/madda/madda/madd).
    let pos_v = rdq(c, pos);
    let rows = read_mat(c, g.wrapping_add(GM_SCREEN_WORLD));
    let (clip, acc) = mat_vec(&rows, pos_v);

    // Reciprocal w, screen scales and the projected centre / half extents.
    let sh = rdf(c, size.wrapping_add(4));
    let w_inv = FpuF32::ONE.div(FpuF32(clip[3].0));
    let sw = rdf(c, size);
    let scale_x = rdf(c, g.wrapping_add(GM_SCREEN_SCALE_X));
    let scale_y = rdf(c, g.wrapping_add(GM_SCREEN_SCALE_Y));
    let sx_scale = scale_x * sw;
    let sy = scale_y * sh;
    let cx = FpuF32(clip[0].0) * w_inv;
    let cy = FpuF32(clip[1].0) * w_inv;
    let cz = FpuF32(clip[2].0);
    let hx = sx_scale * w_inv;
    let hy = sy * w_inv;

    let clip_v = [VuF32(cx.0), VuF32(cy.0), VuF32(cz.0), VuF32(w_inv.0)];
    let half_v = [VuF32(hx.0), VuF32(hy.0), VuF32::ZERO, VuF32::ZERO];
    let lo: V4 = std::array::from_fn(|i| clip_v[i] - half_v[i]);
    let hi: V4 = std::array::from_fn(|i| clip_v[i] + half_v[i]);

    // The VU0 leftovers of the projection/corner arithmetic.
    vu0_scratch::set_vf(c, 3, 0b1111, as_vec4(clip_v));
    vu0_scratch::set_vf(c, 4, 0b1111, as_vec4(half_v));
    vu0_scratch::set_vf(c, 5, 0b1111, as_vec4(hi));
    vu0_scratch::set_vf(c, 6, 0b1111, as_vec4(rows[2]));
    vu0_scratch::set_vf(c, 7, 0b1111, as_vec4(rows[3]));
    vu0_scratch::set_vf(c, 8, 0b1111, as_vec4(pos_v));
    vu0_scratch::set_vf(c, 12, 0b1111, as_vec4(clip));
    vu0_scratch::set_acc(c, 0b1111, as_vec4(acc));

    let lo_x = FpuF32(lo[0].0);
    let lo_y = FpuF32(lo[1].0);
    let lo_z = FpuF32(lo[2].0);
    let lo_w = FpuF32(lo[3].0);
    let mut lo_code = 0u32;
    let min_x = rdf(c, g.wrapping_add(CLIP_X_MIN));
    if lo_x.lt(min_x) {
        lo_code |= 2;
    }
    let max_x = rdf(c, g.wrapping_add(CLIP_X_MAX));
    if max_x.lt(lo_x) {
        lo_code |= 1;
    }
    let min_y = rdf(c, g.wrapping_add(CLIP_Y_MIN));
    if lo_y.lt(min_y) {
        lo_code |= 8;
    }
    let max_y = rdf(c, g.wrapping_add(CLIP_Y_MAX));
    if max_y.lt(lo_y) {
        lo_code |= 4;
    }
    if lo_w.lt(FpuF32::ZERO) {
        lo_code ^= 0x2f;
    } else {
        let z_max = rdf(c, g.wrapping_add(CLIP_Z_MAX));
        if z_max.lt(lo_z) {
            lo_code |= 0x20;
        }
        let z_min = rdf(c, g.wrapping_add(CLIP_Z_MIN));
        if lo_z.lt(z_min) {
            lo_code |= 0x10;
        }
    }

    let hi_x = FpuF32(hi[0].0);
    let hi_y = FpuF32(hi[1].0);
    let hi_z = FpuF32(hi[2].0);
    let hi_w = FpuF32(hi[3].0);
    let mut hi_code = 0u32;
    let min_x2 = rdf(c, g.wrapping_add(CLIP_X_MIN));
    if hi_x.lt(min_x2) {
        hi_code |= 2;
    }
    if max_x.lt(hi_x) {
        hi_code |= 1;
    }
    if hi_y.lt(min_y) {
        hi_code |= 8;
    }
    if max_y.lt(hi_y) {
        hi_code |= 4;
    }
    if hi_w.lt(FpuF32::ZERO) {
        hi_code ^= 0x2f;
    } else {
        let z_max2 = rdf(c, g.wrapping_add(CLIP_Z_MAX));
        if z_max2.lt(hi_z) {
            hi_code |= 0x20;
        }
        let z_min2 = rdf(c, g.wrapping_add(CLIP_Z_MIN));
        if hi_z.lt(z_min2) {
            hi_code |= 0x10;
        }
    }
    let both = lo_code & hi_code;
    if both != 0 {
        return Ok(both);
    }

    // Emit the sprite packet through the uncached alias of the VIF cursor.
    let buf = rd32(c, g.wrapping_add(GM_VIF_CURSOR));
    let packet = buf | RING_UNCACHED;
    c.sd(packet.wrapping_add(0x20), PACKET_Q4);
    c.sd(packet.wrapping_add(0x28), PACKET_Q5);
    c.sd(packet.wrapping_add(0x30), PACKET_Q6);
    c.bus.write128(packet, PACKET_Q0);
    c.sd(packet.wrapping_add(0x18), PACKET_Q3);
    c.sd(packet.wrapping_add(0x10), 0);
    let uv0_hi = c.lw(uv0.wrapping_add(4));
    let uv0_lo = c.lw(uv0);
    c.sd(packet.wrapping_add(0x38), uv0_lo | (uv0_hi << 32));

    let c2 = (rdf(c, col.wrapping_add(0x08)) * COLOR_SCALE_128).to_i32();
    let c3 = (rdf(c, col.wrapping_add(0x0c)) * COLOR_SCALE_128).to_i32();
    let c1 = (rdf(c, col.wrapping_add(0x04)) * COLOR_SCALE_128).to_i32();
    let c0 = (rdf(c, col) * COLOR_SCALE_128).to_i32();
    let packed = (sx(c2 as u32) << 8)
        | sx(c1 as u32)
        | (sx(c3 as u32) << 16)
        | (sx(c0 as u32) << 24)
        | (GS_Q_WORD << 32);
    c.sd(packet.wrapping_add(0x40), packed);

    let lo_x_i = sx(lo_x.to_i32() as u32);
    let lo_y_i = sx(lo_y.to_i32() as u32);
    let lo_z_i = sx((lo_z * lo_w).to_i32() as u32);
    c.sd(
        packet.wrapping_add(0x48),
        ((lo_y_i << 16) | lo_x_i) | (lo_z_i << 32),
    );
    let uv1_hi = c.lw(uv1.wrapping_add(4));
    let uv1_lo = c.lw(uv1);
    c.sd(packet.wrapping_add(0x50), uv1_lo | (uv1_hi << 32));
    let hi_x_i = sx(hi_x.to_i32() as u32);
    let hi_y_i = sx(hi_y.to_i32() as u32);
    let hi_z_i = sx((hi_z * hi_w).to_i32() as u32);
    c.sd(
        packet.wrapping_add(0x58),
        ((hi_y_i << 16) | hi_x_i) | (hi_z_i << 32),
    );

    let next = packet.wrapping_add(PACKET_BYTES) & PACKET_MASK;
    let ring = rd32(c, g.wrapping_add(GM_DEFER_MAN));
    c.sw(g.wrapping_add(GM_VIF_CURSOR), next as u64);
    let count_lane = c.lw(ring) as i64;
    let rs = rd32(c, g.wrapping_add(GM_DRAW_STATE));
    if count_lane < RING_CAPACITY {
        let w2 = c.lw(rs.wrapping_add(RS_BITGROUPS2));
        let port = c.lw(ring.wrapping_add(RING_ACTIVE_PORT));
        let new_w2 = (w2 & !0x1f_u64) | (port & 0x1f);
        c.sw(rs.wrapping_add(RS_BITGROUPS2), new_w2);
        let count = c.lw(ring);
        let key = c.lw(ring.wrapping_add(RING_ACTIVE_VIEW));
        let entries = ring.wrapping_add(RING_ENTRIES) | RING_UNCACHED;
        let entry = entries.wrapping_add((count as u32).wrapping_shl(RING_ENTRY_SHIFT));
        c.sw(ring, (count as u32).wrapping_add(1) as u64);
        let q0 = rd64u(c, rs);
        let q1 = rd64u(c, rs.wrapping_add(8));
        let w16 = c.lw(rs.wrapping_add(RS_TEX));
        wr64u(c, entry, q0);
        wr64u(c, entry.wrapping_add(8), q1);
        c.sw(entry.wrapping_add(RS_TEX), w16);
        c.sw(entry.wrapping_add(ENTRY_BUF), buf as u64);
        c.sw(entry.wrapping_add(ENTRY_TAIL), next as u64);
        c.sh(entry.wrapping_add(ENTRY_VIEW), key);
        c.sh(entry.wrapping_add(ENTRY_CONT), 0);
    }
    let cursor = rd32(c, g.wrapping_add(GM_VIF_CURSOR));
    let final_cursor = cursor.wrapping_add(PACKET_TAIL_ADVANCE);
    c.sw(g.wrapping_add(GM_VIF_CURSOR), final_cursor as u64);
    Ok(final_cursor)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_line_strip_begin(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = line_strip_begin(c, arg(c, 0), arg(c, 1), arg(c, 2));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bezier_patch_cache_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bezier_patch_cache_free(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_detail_system_update(c: &mut Cpu) {
    detail_system_update();
    ret(c);
}

fn a_draw_sprite3d(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = draw_sprite3d(
        c,
        arg64(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_50a8, a_line_strip_begin, "LineStrip_Begin"),
    (
        0x0037_37d0,
        a_bezier_patch_cache_free,
        "BezierPatchCache_Free",
    ),
    (0x0037_5a00, a_detail_system_update, "DetailSystem_Update"),
    (0x0037_7cf0, a_draw_sprite3d, "DrawSprite3D"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_19`).
    const GATE: u32 = DATA + 0x39c0;
    const MAGIC: u32 = 0x5e25_002d;
    const UNWIND_PC: u32 = 0x00de_ad00;

    /// This module's private fixture block: `DATA+0x120_0000..DATA+0x124_0000`.
    const F: u32 = DATA + 0x120_0000;

    const LS_CTRL: u32 = F + 0x10;
    const LS_RELOAD: u32 = F + 0x14;
    const BZ_COUNT: u32 = F + 0x20;
    const BZ_UNWIND: u32 = F + 0x24;
    const DS_CTRL: u32 = F + 0x30;

    const LS_CTX: u32 = F + 0x1000;
    const LS_VTX: u32 = F + 0x1100;
    const LS_POS: u32 = F + 0x1200;
    const BZ_OBJ: u32 = F + 0x2000;
    const DS_GM: u32 = F + 0x1_0000;
    const DS_POS: u32 = F + 0x2_0000;
    const DS_SIZE: u32 = F + 0x2_0100;
    const DS_UV0: u32 = F + 0x2_0200;
    const DS_UV1: u32 = F + 0x2_0300;
    const DS_COL: u32 = F + 0x2_0400;
    const DS_STATE: u32 = F + 0x2_1000;
    const DS_PKT: u32 = F + 0x3_0000;
    /// The live deferred-draw ring's documented allocation (its layout spans `0x69cc8` bytes).
    const DEFER_MAN: u32 = 0x0080_95f0;

    /// `BezierPatchCache` owned-buffer pointer groups (seven groups of three).
    const BPC_FIELDS: [[u32; 3]; 7] = [
        [0x0c, 0x10, 0x14],
        [0x24, 0x28, 0x2c],
        [0x48, 0x4c, 0x50],
        [0x54, 0x58, 0x5c],
        [0x60, 0x64, 0x68],
        [0x1b4, 0x1b8, 0x1bc],
        [0x1c0, 0x1c4, 0x1c8],
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_f32(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_line_close(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_line_close),
                ssx3_ee::s12::f_00384dc0__generated,
            );
        }
        let ctx = c.g[A0][0] as u32;
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LINE_STRIP_CLOSE, ra);
        let ctrl = c.bus.read32(LS_CTRL);
        if ctrl == 3 || ctrl == 4 {
            let new_p = c.bus.read32(LS_RELOAD);
            c.bus.write32(ctx.wrapping_add(CTX_P), new_p);
        }
        if ctrl == 1 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_line_add_vertex(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_line_add_vertex),
                ssx3_ee::s12::f_00384fd0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LINE_STRIP_ADD_VERTEX, ra);
        let ctrl = c.bus.read32(LS_CTRL);
        if ctrl == 2 || ctrl == 4 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(BZ_COUNT);
        c.bus.write32(BZ_COUNT, n.wrapping_add(1));
        fakes::fake(c, EA_MEM_FREE, ra);
        if c.bus.read32(BZ_UNWIND) == n.wrapping_add(1) {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_update_view_matrices(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view_matrices),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, UPDATE_VIEW_MATRICES, ra);
        if c.bus.read32(DS_CTRL) != 0 {
            c.pc = UNWIND_PC;
        }
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00384DC0),
                fake_line_close,
                prev_cell(fake_line_close),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00384FD0),
                fake_line_add_vertex,
                prev_cell(fake_line_add_vertex),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view_matrices,
                prev_cell(fake_update_view_matrices),
            );
        });
    }

    // --- LineStrip_Begin. ---------------------------------------------------------------------
    // Branches: packetStart zero (takes p and advances p +0x20) vs nonzero; stripTags zero
    // (skip close) vs nonzero (close); close modifies ctx->p to exercise the post-call reload;
    // unwinds at close and at addVertex; p near wrap edge; ctx count cleared; addVertex called.

    #[test]
    fn line_strip_begin_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            ssx3_ee::s12::f_003850a8__generated,
            a_line_strip_begin,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_50a8, 0);
                c.pc = 0x0038_50a8;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, LS_CTX, 0x20 / 4);
                fill(c, &mut r, LS_VTX, 0x40 / 4);
                fill(c, &mut r, LS_POS, 0x40 / 4);
                let cls = seed % 3;
                let packet_start = if cls == 0 { 0 } else { r.next_u32() | 1 };
                let strip_tags = if cls == 2 { r.next_u32() | 1 } else { 0 };
                let p = match seed % 4 {
                    0 => 0xffff_fff0,
                    _ => r.next_u32() | 0x10,
                };
                put32(c, LS_CTX + CTX_PACKET_START, packet_start);
                put32(c, LS_CTX + CTX_STRIP_TAGS, strip_tags);
                put32(c, LS_CTX + CTX_P, p);
                put32(c, LS_CTX + CTX_COUNT, r.next_u32());
                put32(c, LS_CTRL, (seed / 3) % 5);
                put32(c, LS_RELOAD, r.next_u32() | 0x10);
                c.g[A0][0] = high_bits(&mut r, seed) | LS_CTX as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | LS_VTX as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | LS_POS as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BezierPatchCache_Free. ---------------------------------------------------------------
    // Branches: every one of the 21 pointer fields null and non-null (mask classes, including
    // all-zero and all-set), null/non-null for each deferred third-in-group free, high-bit
    // pointer values, and unwinds at call indices 1, 2, 5, 11 and 21 (stopping before later
    // field loads/stores).

    #[test]
    fn bezier_patch_cache_free_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            ssx3_ee::s12::f_003737d0__generated,
            a_bezier_patch_cache_free,
            130,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0037_37d0, 0);
                c.pc = 0x0037_37d0;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);
                let kind = seed % 8;
                let mask: u32 = match kind {
                    0 => 0,
                    1 => 0x001f_ffff,
                    2 => 0x0005_5555,
                    3 => 0x001a_aaaa,
                    4 => 0x0000_0001,
                    5 => 0x0010_0000,
                    _ => r.next_u32() & 0x001f_ffff,
                };
                let mut idx = 0usize;
                for group in BPC_FIELDS {
                    for off in group {
                        let v = if (mask >> idx) & 1 != 0 {
                            let v = r.next_u32() | 1;
                            if (seed + idx as u32) % 3 == 0 {
                                v | 0x8000_0000
                            } else {
                                (v & 0x7fff_ffff) | 1
                            }
                        } else {
                            0
                        };
                        put32(c, BZ_OBJ + off, v);
                        idx += 1;
                    }
                }
                put32(c, BZ_COUNT, 0);
                put32(
                    c,
                    BZ_UNWIND,
                    match seed % 13 {
                        0 => 1,
                        1 => 2,
                        2 => 5,
                        3 => 11,
                        4 => 21,
                        _ => 0,
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | BZ_OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DetailSystem_Update. -----------------------------------------------------------------
    // Leaf no-op: no branches, no memory writes, no calls.

    #[test]
    fn detail_system_update_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00375a00__generated,
            a_detail_system_update,
            32,
            &|c, seed| {
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x0037_5a00, 0);
                c.pc = 0x0037_5a00;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DrawSprite3D. ------------------------------------------------------------------------
    // Branches: matrices stale (fake UpdateViewMatrices call, normal return and unwind) vs
    // valid; all lo/hi clip bits (x/y below/above, w < 0 xor with and without x bit, z above /
    // below, strict equality at bounds), shared-clip-code rejection and disjoint-code emit,
    // non-zero half extents, random matrices/edge floats, ring counts 0/1/2599/2600/2601/
    // 0xffffffff/0x80000000 (queue, skip, wrap and ring-alias), packet cursor aliasing
    // UV0/COL/UV1/draw-state, and ring/draw-state updates.

    fn write_identity(c: &mut Cpu, at: u32) {
        let mut m = [0u32; 16];
        for i in 0..4usize {
            m[i * 5] = 0x3f80_0000;
        }
        for (i, w) in m.into_iter().enumerate() {
            put32(c, at.wrapping_add(4 * i as u32), w);
        }
    }

    fn put_vec4(c: &mut Cpu, at: u32, v: [f32; 4]) {
        for (i, x) in v.into_iter().enumerate() {
            put_f32(c, at.wrapping_add(4 * i as u32), x);
        }
    }

    #[test]
    fn draw_sprite3d_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00377cf0__generated,
            a_draw_sprite3d,
            280,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0037_7cf0, 0);
                c.pc = 0x0037_7cf0;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);
                let cls = seed % 20;
                let combo = seed / 20;
                let call_unwind = combo % 5 == 4;
                let valid = if call_unwind || combo % 3 == 0 { 0 } else { 1 };
                put32(c, DS_GM + GM_MATRICES_VALID, valid);
                put32(c, DS_CTRL, call_unwind as u32);
                put32(c, DS_GM + GM_DEFER_MAN, DEFER_MAN);
                put32(c, DS_GM + GM_DRAW_STATE, DS_STATE);
                let buf = match combo % 7 {
                    1 => DS_UV0,
                    2 => DS_COL,
                    3 => DS_UV1,
                    4 => DS_STATE,
                    _ => DS_PKT,
                };
                put32(c, DS_GM + GM_VIF_CURSOR, buf);
                fill(c, &mut r, DEFER_MAN, 0x100 / 4);
                fill(c, &mut r, DEFER_MAN + RING_ENTRIES, 0x200 / 4);
                let ring_count: u32 = match combo % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 2599,
                    3 => 2600,
                    4 => 2601,
                    5 => 0xffff_ffff,
                    _ => 0x8000_0000,
                };
                put32(c, DEFER_MAN + RING_COUNT, ring_count);
                put32(c, DEFER_MAN + RING_ACTIVE_VIEW, r.next_u32());
                put32(c, DEFER_MAN + RING_ACTIVE_PORT, r.next_u32());
                fill(c, &mut r, DS_STATE, 0x20 / 4);
                fill(c, &mut r, DS_POS, 4);
                fill(c, &mut r, DS_SIZE, 4);
                fill(c, &mut r, DS_UV0, 8);
                fill(c, &mut r, DS_UV1, 8);
                fill(c, &mut r, DS_COL, 4);

                if cls >= 16 {
                    if cls != 17 {
                        for i in 0..16u32 {
                            put32(c, DS_GM + GM_SCREEN_WORLD + 4 * i, r.edge_f32());
                        }
                    } else {
                        write_identity(c, DS_GM + GM_SCREEN_WORLD);
                    }
                    for i in 0..4u32 {
                        put32(c, DS_POS + 4 * i, r.edge_f32());
                    }
                    for i in 0..2u32 {
                        put32(c, DS_SIZE + 4 * i, r.edge_f32());
                    }
                    put32(c, DS_GM + GM_SCREEN_SCALE_X, r.edge_f32());
                    put32(c, DS_GM + GM_SCREEN_SCALE_Y, r.edge_f32());
                } else {
                    write_identity(c, DS_GM + GM_SCREEN_WORLD);
                    let (pos, size): ([f32; 4], [f32; 2]) = match cls {
                        0 => ([0.0, 0.0, 0.0, 1.0], [0.0, 0.0]),
                        1 => ([0.0, 0.0, 0.0, 1.0], [10.0, 20.0]),
                        2 => ([-100.0, 0.0, 0.0, 1.0], [10.0, 0.0]),
                        3 => ([100.0, 0.0, 0.0, 1.0], [10.0, 0.0]),
                        4 => ([-110.0, 0.0, 0.0, 1.0], [0.0, 0.0]),
                        5 => ([0.0, -100.0, 0.0, 1.0], [0.0, 10.0]),
                        6 => ([0.0, 100.0, 0.0, 1.0], [0.0, -10.0]),
                        7 => ([0.0, -110.0, 0.0, 1.0], [0.0, 0.0]),
                        8 => ([0.0, 0.0, 0.0, -1.0], [0.0, 0.0]),
                        9 => ([-200.0, 0.0, 0.0, -1.0], [0.0, 0.0]),
                        10 => ([0.0, 0.0, 300.0, 1.0], [0.0, 0.0]),
                        11 => ([0.0, 0.0, -300.0, 1.0], [0.0, 0.0]),
                        12 => ([0.0, 0.0, 200.0, 1.0], [0.0, 0.0]),
                        13 => ([0.0, 0.0, -200.0, 1.0], [0.0, 0.0]),
                        14 => ([-100.0, 100.0, 0.0, 1.0], [0.0, 0.0]),
                        _ => ([0.0, 110.0, 0.0, 1.0], [0.0, 0.0]),
                    };
                    put_vec4(c, DS_POS, pos);
                    put_f32(c, DS_SIZE, size[0]);
                    put_f32(c, DS_SIZE + 4, size[1]);
                    put32(c, DS_GM + GM_SCREEN_SCALE_X, 1.0f32.to_bits());
                    put32(c, DS_GM + GM_SCREEN_SCALE_Y, 1.0f32.to_bits());
                }
                put_f32(c, DS_GM + CLIP_X_MIN, -100.0);
                put_f32(c, DS_GM + CLIP_Y_MIN, -100.0);
                put_f32(c, DS_GM + CLIP_Z_MAX, 200.0);
                put_f32(c, DS_GM + CLIP_X_MAX, 100.0);
                put_f32(c, DS_GM + CLIP_Y_MAX, 100.0);
                put_f32(c, DS_GM + CLIP_Z_MIN, -200.0);
                for i in 0..4u32 {
                    put32(c, DS_COL + 4 * i, r.edge_f32());
                }
                for i in 0..2u32 {
                    put32(c, DS_UV0 + 4 * i, r.next_u32());
                    put32(c, DS_UV1 + 4 * i, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | DS_GM as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | DS_POS as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | DS_SIZE as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 4) | DS_UV0 as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 5) | DS_UV1 as u64;
                c.g[T1][0] = high_bits(&mut r, seed / 6) | DS_COL as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
