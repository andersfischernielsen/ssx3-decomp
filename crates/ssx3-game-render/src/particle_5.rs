//! `particle_5` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-5`): the line-strip packet closer and vertex writer, the grid-mesh
//! position/colour/UV packers and update/render wrappers, the graphics manager's view-matrix
//! copier and empty per-frame update, and the shadow-edge strip pass.
//!
//! The packet builder, grid mesh, graphics manager, render state and deferred-draw ring stay in
//! guest RAM at their game layouts, reached through the named offsets below. Calls into code that
//! is still register-level (`LineStrip_Close`, `operator_delete`, `cPS2GridMesh_PackPosition`,
//! `PS2GraphicsMan_EmitShadowStrips` and `GraphicsMan_EmptyHook`) stay `gcall`/`call_ptr` calls by
//! address (whole 64-bit lanes where the old body forwards one) so the call logs match the
//! generated twins'. The virtual draw in `cPS2GridMesh_v07` reads its vtable slot and calls with
//! the same whole 64-bit argument lanes.
//!
//! Floats: `LineStrip_AddVertex`, `cPS2GridMesh_PackPosition`, `cPS2GridMesh_PackColor` and
//! `cPS2GridMesh_PackUV` use [`FpuF32`] for their `mul.s`, `min.s`, total-order `c.le.s` and
//! `cvt.w.s` operations in the old order. The remaining functions copy raw float bits or do no
//! float arithmetic. The old 64-bit sign-extension effects of `(ulong)int` in the vertex/colour
//! packers are preserved bit-for-bit. `PS2GraphicsMan_AddView` copies its matrix as plain
//! qwords and leaves the rows in VU0 VF1..VF4, where the old body's `lqc2`/`sqc2` copy left them.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! incidental `v0`/FPU/VU leftovers (apart from the view-matrix VF1..VF4 copy) of these void
//! functions, event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due; the
//! event checks stay at the old back edges), and stale incoming argument registers for callees
//! that ignore them. Kernel services: none.

/// `operator_delete(void*)` (0x0031_7e50).
#[cfg(test)]
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `LineStrip_Close(LineStripBuilder*)` (0x0038_4dc0).
#[cfg(test)]
const LINE_STRIP_CLOSE: u32 = 0x0038_4dc0;
use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cPS2GridMesh_PackPosition(mesh, base, idx, pos)` (0x0038_5a38).
#[cfg(test)]
const PACK_POSITION: u32 = 0x0038_5a38;
/// `PS2GraphicsMan_EmitShadowStrips(...)` (0x0038_7ec0).
const EMIT_SHADOW_STRIPS: u32 = 0x0038_7ec0;
/// `GraphicsMan_EmptyHook(void*)` (0x0036_9ff0).
const GRAPHICS_MAN_EMPTY_HOOK: u32 = 0x0036_9ff0;

// --- Guest layouts and constants. --------------------------------------------------------------

// Line-strip packet builder (`sPktBuilder_4E50`).
const PB_WHERE: u32 = 0x00;
const PB_CUR: u32 = 0x04;
const PB_START: u32 = 0x08;
const PB_OPEN: u32 = 0x0c;
/// Physical packet handle mask (`& 0x0fffffff`).
const PACKET_HANDLE_MASK: u32 = 0x0fff_ffff;

// Graphics-manager singleton and particle ring (`sPtGfx_4E50` / `cPS2DeferManager`).
const GP_GRAPHICS_MAN: u32 = 0x2a90;
const PT_GFX_TOP: u32 = 0xe84;
const PT_GFX_RING: u32 = 0x18f0;
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_ENTRY_STRIDE: u32 = 0x80;
const RING_CAPACITY: i64 = 2600;
const RING_KEY: u32 = 0x69cc0;
const RING_SCISSOR: u32 = 0x69cc4;
const RING_UNCACHED: u32 = 0x3000_0000;

// Render-state record copied into a defer entry (`sPtRS_4E50`, 0x14 bytes).
const RS_W2: u32 = 0x08;
const RS_TEX: u32 = 0x10;

// Deferred entry fields (`sPtEnt_4E50`).
const ENTRY_BUF: u32 = 0x14;
const ENTRY_NEXT: u32 = 0x18;
const ENTRY_KEY: u32 = 0x1c;
const ENTRY_FLAG: u32 = 0x1e;

// Line-strip vertex packet context (`sPartGsCtx`), vertex and position.
const CTX_P: u32 = 0x04;
const CTX_COUNT: u32 = 0x10;
const VTX_S: u32 = 0x00;
const VTX_T: u32 = 0x04;
const VTX_R: u32 = 0x10;
const VTX_G: u32 = 0x14;
const VTX_B: u32 = 0x18;
const VTX_A: u32 = 0x1c;
const POS_X: u32 = 0x00;
const POS_Y: u32 = 0x04;
const POS_Z: u32 = 0x08;
const POS_Q: u32 = 0x0c;

// Grid mesh (`cPS2GridMesh`).
const GRID_WIDTH: u32 = 0x190;
const GRID_SCALE: u32 = 0x198;
const GRID_SEL: u32 = 0x1a0;
const GRID_PACKED: u32 = 0x1a4;
const GRID_ROWS: u32 = 0x1bc;
const GRID_ROW_TABS: u32 = 0x1b4;
const GRID_ROW_STRIDE: u32 = 0x10;
const GRID_ROW_UV: u32 = 0x04;
const GRID_VTABLE: u32 = 0x04;
/// `cPS2GridMesh` virtual slot 8 (`cPartVirt::v08`) at vtable `+0x40`.
const GRID_SLOT_DELTA: u32 = 0x40;
const GRID_SLOT_FN: u32 = 0x44;
/// `b + 4` holds the pointer to the pair short read by `v08`.
const GRID_PAIR_PTR: u32 = 0x04;

// Graphics manager view tables (`PS2GraphicsMan_AddView`).
const GM_VIEW_MATRICES: u32 = 0x6af0;
const GM_VIEW_ENTRIES: u32 = 0x5930;
const GM_VIEW_PAIRS: u32 = 0x59b0;
const GM_VIEW_PAIR_SRC: u32 = 0x5900;
const GM_VIEW_COUNT: u32 = 0x59c0;

// Shadow-edge strip records (`sPartStrip_6DD0`, 0x14 bytes).
const STRIP_VERTS: u32 = 0x00;
const STRIP_COLS: u32 = 0x04;
const STRIP_COUNT: u32 = 0x08;
const STRIP_F0: u32 = 0x0c;
const STRIP_F1: u32 = 0x10;
const STRIP_STRIDE: u32 = 0x14;

// Loop back-edge heads (event checks).
const V03_INNER_HEAD: u32 = 0x0038_5380;
const V03_OUTER_HEAD: u32 = 0x0038_5348;
const SHADOW_LOOP_HEAD: u32 = 0x0038_6e10;

/// 32.0f (`mul_s` factor for packed 5-bit colour channels).
const F32_32: FpuF32 = FpuF32(0x4200_0000);
/// 4096.0f (`mul_s` factor for packed 4.12 UVs).
const F32_4096: FpuF32 = FpuF32(0x4580_0000);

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
fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
}

/// The old `ldl`/`ldr` pair at `a` assembles the eight bytes at `a` (little-endian); the
/// `sdl`/`sdr` pair writes them back without touching the surrounding bytes.
fn rd64u(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

fn wr64u(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Copy the 0x14-byte render state from `src` to `dst`: the old body reads both unaligned
/// qword pairs and the trailing word before writing any of them.
fn copy_state(c: &mut Cpu, dst: u32, src: u32) {
    let q0 = rd64u(c, src);
    let q1 = rd64u(c, src.wrapping_add(8));
    let w = rd32(c, src.wrapping_add(RS_TEX));
    wr64u(c, dst, q0);
    wr64u(c, dst.wrapping_add(8), q1);
    wr32(c, dst.wrapping_add(RS_TEX), w);
}

/// Call `target` with whole 64-bit register lanes (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- LineStrip_Finish (0x0038_4e50). -----------------------------------------------------------

/// `void LineStrip_Finish(PktBuilder* self, int flags)` (0x0038_4e50): close the open strip,
/// finish the packet's DMA/VIF headers, queue its deferred entry while the ring has room, advance
/// the packet cursor and write it through `*where`; with bit 0 of `flags` set, delete the builder.
pub fn line_strip_finish(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    if rd32(c, this.wrapping_add(PB_START)) != 0 {
        if rd32(c, this.wrapping_add(PB_OPEN)) != 0 {
            crate::particle_4::call_line_strip_close(c, this)?;
        }
        let start0 = rd32(c, this.wrapping_add(PB_START));
        let cur0 = rd32(c, this.wrapping_add(PB_CUR));
        let diff = cur0.wrapping_sub(start0) as i32;
        let sign = ((diff as u32) >> 31) as i32;
        let qwc = ((diff >> 3).wrapping_add(sign)) >> 1;
        let tag0 = sx(qwc.wrapping_sub(1) as u32) | 0x1000_0000u64;
        let tag3 = (sx(qwc.wrapping_sub(2) as u32) | 0x5000_0000u64) << 32;
        c.sd(start0, tag0);
        let start1 = rd32(c, this.wrapping_add(PB_START));
        c.sd(start1.wrapping_add(0x8), 0);
        let start2 = rd32(c, this.wrapping_add(PB_START));
        c.sd(start2.wrapping_add(0x10), 0);
        let start3 = rd32(c, this.wrapping_add(PB_START));
        c.sd(start3.wrapping_add(0x18), tag3);

        let cur1 = rd32(c, this.wrapping_add(PB_CUR));
        let start4 = rd32(c, this.wrapping_add(PB_START));
        let next = cur1 & PACKET_HANDLE_MASK;
        let buf = start4 & PACKET_HANDLE_MASK;
        let gp = c.g[GP][0] as u32;
        let gman = rd32(c, gp.wrapping_add(GP_GRAPHICS_MAN));
        wr32(c, this.wrapping_add(PB_CUR), next);
        wr32(c, this.wrapping_add(PB_START), buf);
        let ring = rd32(c, gman.wrapping_add(PT_GFX_RING));
        let count = rd32(c, ring.wrapping_add(RING_COUNT));
        let top = rd32(c, gman.wrapping_add(PT_GFX_TOP));
        if (count as i32 as i64) < RING_CAPACITY {
            let w2 = rd32(c, top.wrapping_add(RS_W2)) & !0x1f;
            let port = rd32(c, ring.wrapping_add(RING_SCISSOR)) & 0x1f;
            let new_w2 = w2 | port;
            wr32(c, top.wrapping_add(RS_W2), new_w2);
            let count2 = rd32(c, ring.wrapping_add(RING_COUNT));
            let key = rd32(c, ring.wrapping_add(RING_KEY));
            let base = (ring.wrapping_add(RING_ENTRIES)) | RING_UNCACHED;
            let entry = base.wrapping_add(count2.wrapping_mul(RING_ENTRY_STRIDE));
            wr32(c, ring.wrapping_add(RING_COUNT), count2.wrapping_add(1));
            copy_state(c, entry, top);
            wr32(c, entry.wrapping_add(ENTRY_BUF), buf);
            wr32(c, entry.wrapping_add(ENTRY_NEXT), next);
            wr16(c, entry.wrapping_add(ENTRY_KEY), key as u16);
            wr16(c, entry.wrapping_add(ENTRY_FLAG), 0);
        }

        let cur2 = rd32(c, this.wrapping_add(PB_CUR));
        let where_p = rd32(c, this.wrapping_add(PB_WHERE));
        let new_cur = cur2.wrapping_add(0x10);
        wr32(c, this.wrapping_add(PB_CUR), new_cur);
        wr32(c, where_p, new_cur);
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- LineStrip_AddVertex (0x0038_4fd0). -------------------------------------------------------

/// `void LineStrip_AddVertex(sPartGsCtx* ctx, sPartGsVtx* vtx, sPartGsPos* pos)` (0x0038_4fd0):
/// append the RGBAQ, ST and XYZ2 quadword/dword pair at `ctx->p` and advance the cursor/count.
pub fn line_strip_add_vertex(c: &mut Cpu, ctx: u32, vtx: u32, pos: u32) {
    let g = c.lwu(vtx.wrapping_add(VTX_G));
    let r = c.lwu(vtx.wrapping_add(VTX_R));
    let b = c.lwu(vtx.wrapping_add(VTX_B));
    let a = c.lwu(vtx.wrapping_add(VTX_A));
    let q_lane = c.lw(pos.wrapping_add(POS_Q));
    let word0 = r | (g << 8) | (b << 16) | (a << 24) | ((q_lane as u32 as u64) << 32);
    let p0 = rd32(c, ctx.wrapping_add(CTX_P));
    c.sd(p0, word0);

    let q = FpuF32(c.bus.read32(pos.wrapping_add(POS_Q)));
    let s = FpuF32(c.bus.read32(vtx.wrapping_add(VTX_S)));
    let t = FpuF32(c.bus.read32(vtx.wrapping_add(VTX_T)));
    let scaled_s = s * q;
    let p1 = rd32(c, ctx.wrapping_add(CTX_P));
    let scaled_t = t * q;
    let word1 = sx(scaled_s.0) | ((scaled_t.0 as u64) << 32);
    c.sd(p1.wrapping_add(0x8), word1);

    let q2 = FpuF32(c.bus.read32(pos.wrapping_add(POS_Q)));
    let z = FpuF32(c.bus.read32(pos.wrapping_add(POS_Z)));
    let y = FpuF32(c.bus.read32(pos.wrapping_add(POS_Y)));
    let x = FpuF32(c.bus.read32(pos.wrapping_add(POS_X)));
    let scaled_z = z * q2;
    let yi = y.to_i32();
    let p2 = rd32(c, ctx.wrapping_add(CTX_P));
    let xi = x.to_i32();
    let zi = scaled_z.to_i32();
    let word2 = ((sx(yi as u32) << 16) | sx(xi as u32)) | (sx(zi as u32) << 32);
    c.sd(p2.wrapping_add(0x10), word2);

    let p3 = rd32(c, ctx.wrapping_add(CTX_P));
    let count = rd32(c, ctx.wrapping_add(CTX_COUNT));
    wr32(c, ctx.wrapping_add(CTX_P), p3.wrapping_add(0x18));
    wr32(c, ctx.wrapping_add(CTX_COUNT), count.wrapping_add(1));
}

// --- cPS2GridMesh_v03 (0x0038_52e8). ----------------------------------------------------------

/// `void cPS2GridMesh_v03(cPS2GridMesh* self, const Vec3* verts)` (0x0038_52e8): pack every row
/// of the selected row table's vertex grid through `cPS2GridMesh_PackPosition` (two calls per
/// column), then set the mesh's packed flag.
pub fn c_ps2_grid_mesh_v03(c: &mut Cpu, this: u32, verts: u32) -> R<()> {
    let sel = rd32(c, this.wrapping_add(GRID_SEL));
    let rows = rd32(c, this.wrapping_add(GRID_ROWS)) as i32;
    let z = if sel < 1 { 1u32 } else { 0u32 };
    if rows > 0 {
        let rows_slot = this
            .wrapping_add(GRID_ROW_TABS)
            .wrapping_add(z.wrapping_shl(2));
        let mut width = rd32(c, this.wrapping_add(GRID_WIDTH)) & 0xffff;
        let mut r: u32 = 0;
        loop {
            let r4 = r.wrapping_mul(GRID_ROW_STRIDE);
            let next_r = sx(r.wrapping_add(1));
            let row_table = rd32(c, rows_slot);
            let i0 = sx(r.wrapping_mul(width));
            let row_ptr = row_table.wrapping_add(r4);
            let i1 = sx((i0 as u32).wrapping_add(width));
            if width != 0 {
                let off1 = sx((i1 as u32).wrapping_mul(12));
                let s1 = sx(verts.wrapping_add(off1 as u32));
                let off0 = sx((i0 as u32).wrapping_mul(12));
                let s0 = sx(verts.wrapping_add(off0 as u32));
                let mut s0_u = s0 as u32;
                let mut s1_u = s1 as u32;
                let mut s5_u: u32 = 0;
                let mut s3_u: u32 = 0;
                loop {
                    let a1 = rd32(c, row_ptr.wrapping_add(GRID_ROW_UV));
                    call_cps2_grid_mesh_pack_position(c, this, a1, s5_u, s0_u)?;
                    s3_u = s3_u.wrapping_add(1);
                    let a1b = rd32(c, row_ptr.wrapping_add(GRID_ROW_UV));
                    let a2b = s5_u.wrapping_add(1);
                    call_cps2_grid_mesh_pack_position(c, this, a1b, a2b, s1_u)?;
                    s5_u = s5_u.wrapping_add(2);
                    let width_inner = (rd32(c, this.wrapping_add(GRID_WIDTH)) & 0xffff) as u64;
                    s0_u = s0_u.wrapping_add(0x0c);
                    let more = (sx(s3_u) as i64) < (width_inner as i64);
                    s1_u = s1_u.wrapping_add(0x0c);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, V03_INNER_HEAD);
                    }
                }
            }
            let rows_now = rd32(c, this.wrapping_add(GRID_ROWS)) as i32;
            let more_rows = (next_r as i64) < (rows_now as i64);
            if !more_rows {
                break;
            }
            width = rd32(c, this.wrapping_add(GRID_WIDTH)) & 0xffff;
            r = next_r as u32;
            if event_due(c) {
                deliver_event_here(c, V03_OUTER_HEAD);
            }
        }
    }
    wr32(c, this.wrapping_add(GRID_PACKED), 1);
    Ok(())
}

// --- cPS2GridMesh_PackPosition (0x0038_5a38). --------------------------------------------------

/// `void cPS2GridMesh_PackPosition(cPS2GridMesh* self, int base, int idx, const float* pos)`
/// (0x0038_5a38): scale `pos->x/y/z` by `self->scale` and store their truncated 16-bit
/// values at `base + idx*6 + {0,2,4}` (x, y, z).
pub fn cps2_grid_mesh_pack_position(c: &mut Cpu, this: u32, base: u32, idx: u32, pos: u32) {
    let scale = FpuF32(c.bus.read32(this.wrapping_add(GRID_SCALE)));
    let z = FpuF32(c.bus.read32(pos.wrapping_add(POS_Z)));
    let x = FpuF32(c.bus.read32(pos.wrapping_add(POS_X)));
    let y = FpuF32(c.bus.read32(pos.wrapping_add(POS_Y)));
    let zs = z * scale;
    let xs = x * scale;
    let ys = y * scale;
    let dst = base.wrapping_add(idx.wrapping_mul(6));
    let zi = zs.to_i32();
    let xi = xs.to_i32();
    let yi = ys.to_i32();
    c.sh(dst.wrapping_add(4), (zi as u32) as u64);
    c.sh(dst, (xi as u32) as u64);
    c.sh(dst.wrapping_add(2), (yi as u32) as u64);
}

// --- cPS2GridMesh_PackColor (0x0038_5aa0). ----------------------------------------------------

/// Clamp a colour channel to `[0, 1]` with the old body's total-order compare and `min.s`.
fn clamp01(x: FpuF32) -> FpuF32 {
    if FpuF32::ZERO.le(x) {
        x.min(FpuF32::ONE)
    } else {
        FpuF32::ZERO
    }
}

/// `void cPS2GridMesh_PackColor(void* self, u16* buf, int idx, const float* c)`
/// (0x0038_5aa0): pack clamped, 5-bit-scaled `c[1..3]` and the alpha bit from `c[0]` into the
/// 16-bit PS2 colour word at `buf + idx*2` (`a<<15 | b<<10 | g<<5 | r`).
pub fn cps2_grid_mesh_pack_color(c: &mut Cpu, _self_: u32, buf: u32, idx: u32, color: u32) {
    let c1 = FpuF32(c.bus.read32(color.wrapping_add(4)));
    let r_raw = ((clamp01(c1) * F32_32).to_i32() as u32) & 0xff;
    let c2 = FpuF32(c.bus.read32(color.wrapping_add(8)));
    let g_raw = ((clamp01(c2) * F32_32).to_i32() as u32) & 0xff;
    let c3 = FpuF32(c.bus.read32(color.wrapping_add(12)));
    let b_raw = ((clamp01(c3) * F32_32).to_i32() as u32) & 0xff;
    let c0 = FpuF32(c.bus.read32(color));
    let a_raw = ((clamp01(c0) * F32_32).to_i32() as u32) & 0xff;
    let r = if r_raw < 0x20 { r_raw } else { 0x1f };
    let g = if g_raw < 0x20 { g_raw } else { 0x1f };
    let b = if b_raw < 0x20 { b_raw } else { 0x1f };
    let a = if a_raw != 0 { 1u32 } else { 0u32 };
    let word = (a << 15) | (b << 10) | (g << 5) | r;
    let dst = buf.wrapping_add(idx.wrapping_shl(1));
    c.sh(dst, word as u64);
}

// --- cPS2GridMesh_PackUV (0x0038_5ba0). -------------------------------------------------------

/// `void cPS2GridMesh_PackUV(uint* dst, int base, int index, const float* uv)` (0x0038_5ba0):
/// scale `uv[0]` and `uv[1]` by 4096 and store their truncated 16-bit values at
/// `base + index*4 + {0,2}`.
pub fn cps2_grid_mesh_pack_uv(c: &mut Cpu, _self_: u32, base: u32, index: u32, uv: u32) {
    let dst = base.wrapping_add(index.wrapping_shl(2));
    let u = FpuF32(c.bus.read32(uv));
    let ui = (u * F32_4096).to_i32();
    c.sh(dst, (ui as u32) as u64);
    let v = FpuF32(c.bus.read32(uv.wrapping_add(4)));
    let vi = (v * F32_4096).to_i32();
    c.sh(dst.wrapping_add(2), (vi as u32) as u64);
}

// --- cPS2GridMesh_v07 (0x0038_5be0). ----------------------------------------------------------

/// `void cPS2GridMesh_v07(cPartVirt* self, int a, void* b, int c)` (0x0038_5be0):
/// `self->v08(a, **(short**)((char*)b + 4), c)`; `a` and `c` are forwarded as whole 64-bit
/// register lanes, and the vtable delta is applied to `self`.
pub fn c_ps2_grid_mesh_v07(c: &mut Cpu, this: u32, a: u64, b: u32, c_arg: u64) -> R<()> {
    let pair_ptr = rd32(c, b.wrapping_add(GRID_PAIR_PTR));
    let vt = rd32(c, this.wrapping_add(GRID_VTABLE));
    let pair = c.lh(pair_ptr);
    let delta = c.lh(vt.wrapping_add(GRID_SLOT_DELTA));
    let func = rd32(c, vt.wrapping_add(GRID_SLOT_FN));
    let a0 = sx(this.wrapping_add(delta as u32));
    call_full(c, func, [a0, a, pair, c_arg, 0, 0, 0, 0])?;
    Ok(())
}

// --- PS2GraphicsMan_AddView (0x0038_6688). ----------------------------------------------------

/// `void PS2GraphicsMan_AddView(PS2GraphicsMan* self, int idx)` (0x0038_6688): copy the screen
/// matrix at `+0x6af0` into view `idx`'s matrix at `+0x5930 + idx*0x40`, copy the 8-byte pair
/// from `+0x5900` into `+0x59b0 + idx*8`, and store `idx + 1` in the view count at `+0x59c0`.
pub fn ps2_graphics_man_add_view(c: &mut Cpu, this: u32, idx: u32) {
    let src = this.wrapping_add(GM_VIEW_MATRICES);
    let dst = idx
        .wrapping_shl(6)
        .wrapping_add(this)
        .wrapping_add(GM_VIEW_ENTRIES);
    // All four rows are read before the first store, as the old body's `lqc2` x4 / `sqc2` x4.
    let rows: [u128; 4] = std::array::from_fn(|i| c.bus.read128(src.wrapping_add(i as u32 * 0x10)));
    for (i, row) in rows.iter().enumerate() {
        c.bus.write128(dst.wrapping_add(i as u32 * 0x10), *row);
    }
    // The old body moved the rows through VU0 VF1..VF4: they stay there as its residue.
    for (i, row) in rows.iter().enumerate() {
        vu0_scratch::set_vf(c, 1 + i, 0b1111, Vec4::from_bits(*row));
    }
    let pair_src = this.wrapping_add(GM_VIEW_PAIR_SRC);
    let pair_dst = idx
        .wrapping_shl(3)
        .wrapping_add(this)
        .wrapping_add(GM_VIEW_PAIRS);
    let pair = rd64u(c, pair_src);
    wr64u(c, pair_dst, pair);
    wr32(c, this.wrapping_add(GM_VIEW_COUNT), idx.wrapping_add(1));
}

// --- PS2GraphicsMan_v118 (0x0038_6cf0). -------------------------------------------------------

/// `void PS2GraphicsMan_v118(void* self)` (0x0038_6cf0): forward to `GraphicsMan_EmptyHook`.
pub fn ps2_graphics_man_v118(c: &mut Cpu, this: u32) -> R<()> {
    gcall(c, GRAPHICS_MAN_EMPTY_HOOK, [this])?;
    Ok(())
}

// --- PS2GraphicsMan_DrawShadowEdgePass (0x0038_6dd0). -----------------------------------------

/// `void PS2GraphicsMan_DrawShadowEdgePass(self, strips, n, a3, a4, a5)` (0x0038_6dd0): for each
/// of `n` 0x14-byte strip records (while `n > 0`) with at least two vertices, emit its strip
/// through `PS2GraphicsMan_EmitShadowStrips`, forwarding `a3`/`a4`/`a5` as whole 64-bit lanes and
/// the strip's `f0`/`f1` words in `f12`/`f13`.
pub fn ps2_graphics_man_draw_shadow_edge_pass(
    c: &mut Cpu,
    this: u64,
    strips: u32,
    n: u64,
    a3: u64,
    a4: u64,
    a5: u64,
) -> R<()> {
    let mut s1 = n;
    let mut s0 = strips;
    if (s1 as i64) > 0 {
        loop {
            let count = rd32(c, s0.wrapping_add(STRIP_COUNT));
            if (count as i32 as i64) >= 2 {
                let verts = c.lw(s0.wrapping_add(STRIP_VERTS));
                let cols = c.lw(s0.wrapping_add(STRIP_COLS));
                let count_full = sx(count);
                let f0 = c.bus.read32(s0.wrapping_add(STRIP_F0));
                let f1 = c.bus.read32(s0.wrapping_add(STRIP_F1));
                c.f[12] = f0;
                c.f[13] = f1;
                let _ = call_full(
                    c,
                    EMIT_SHADOW_STRIPS,
                    [this, verts, cols, count_full, a3, a4, a5, 0],
                )?;
            }
            s1 = sx((s1 as u32).wrapping_sub(1));
            let more = (s1 as i64) > 0;
            s0 = s0.wrapping_add(STRIP_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SHADOW_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_line_strip_finish(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = line_strip_finish(c, arg(c, 0), arg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_line_strip_add_vertex(c: &mut Cpu) {
    line_strip_add_vertex(c, arg(c, 0), arg(c, 1), arg(c, 2));
    ret(c);
}

fn a_c_ps2_grid_mesh_v03(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_grid_mesh_v03(c, arg(c, 0), arg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cps2_grid_mesh_pack_position(c: &mut Cpu) {
    cps2_grid_mesh_pack_position(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_cps2_grid_mesh_pack_color(c: &mut Cpu) {
    cps2_grid_mesh_pack_color(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_cps2_grid_mesh_pack_uv(c: &mut Cpu) {
    cps2_grid_mesh_pack_uv(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_c_ps2_grid_mesh_v07(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_grid_mesh_v07(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg64(c, 3));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_add_view(c: &mut Cpu) {
    ps2_graphics_man_add_view(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_ps2_graphics_man_v118(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v118(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_draw_shadow_edge_pass(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_draw_shadow_edge_pass(
        c,
        arg64(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// cPS2GridMesh_PackPosition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cps2_grid_mesh_pack_position(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00385a38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cps2_grid_mesh_pack_position)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        cps2_grid_mesh_pack_position(c, x0, x1, x2, x3);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LineStrip_AddVertex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_line_strip_add_vertex(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00384fd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_line_strip_add_vertex)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        line_strip_add_vertex(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_4e50, a_line_strip_finish, "LineStrip_Finish"),
    (0x0038_4fd0, a_line_strip_add_vertex, "LineStrip_AddVertex"),
    (0x0038_52e8, a_c_ps2_grid_mesh_v03, "cPS2GridMesh_v03"),
    (
        0x0038_5a38,
        a_cps2_grid_mesh_pack_position,
        "cPS2GridMesh_PackPosition",
    ),
    (
        0x0038_5aa0,
        a_cps2_grid_mesh_pack_color,
        "cPS2GridMesh_PackColor",
    ),
    (0x0038_5ba0, a_cps2_grid_mesh_pack_uv, "cPS2GridMesh_PackUV"),
    (0x0038_5be0, a_c_ps2_grid_mesh_v07, "cPS2GridMesh_v07"),
    (
        0x0038_6688,
        a_ps2_graphics_man_add_view,
        "PS2GraphicsMan_AddView",
    ),
    (0x0038_6cf0, a_ps2_graphics_man_v118, "PS2GraphicsMan_v118"),
    (
        0x0038_6dd0,
        a_ps2_graphics_man_draw_shadow_edge_pass,
        "PS2GraphicsMan_DrawShadowEdgePass",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2};

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_5`).
    const GATE: u32 = DATA + 0x38e0;
    const MAGIC: u32 = 0x5e25_001f;
    const UNWIND_PC: u32 = 0xdead_ff00;

    /// Private fixture window starts at `DATA + 0xe8_0000` (layout objects are placed at fixed
    /// offsets below it). The live deferred-draw ring (`DEFER_MAN`, 0x69cc8 bytes) is seeded at
    /// its documented live allocation because its layout spans more than the private window.
    const F: u32 = DATA + 0xe8_0000;
    const CTRL: u32 = F + 0x80;
    const CTRL_COUNT: u32 = F + 0x84;
    const DEFER_MAN: u32 = 0x0080_95f0;

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_line_close(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_line_close));
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LINE_STRIP_CLOSE, ra);
        if c.bus.read32(CTRL) == 1 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_operator_delete));
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_DELETE, ra);
        if c.bus.read32(CTRL) == 2 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_pack_position(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_pack_position));
        }
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n.wrapping_add(1));
        fakes::fake(c, PACK_POSITION, ra);
        let ctrl = c.bus.read32(CTRL);
        if ctrl == 1 || (ctrl == 2 && n == 1) {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_emit_shadow_strips(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_emit_shadow_strips));
        }
        let ra = c.g[RA][0] as u32;
        // Journal the t-register arguments (not in the boundary log) whole 64-bit.
        let n = c.bus.read32(SHADOW_COUNT);
        let base = SHADOW_JOURNAL.wrapping_add(0x20u32.wrapping_mul(n));
        c.bus.write64(base, c.g[T0][0]);
        c.bus.write64(base.wrapping_add(8), c.g[T1][0]);
        c.bus.write64(base.wrapping_add(16), c.g[T2][0]);
        c.bus.write32(SHADOW_COUNT, n.wrapping_add(1));
        fakes::fake(c, EMIT_SHADOW_STRIPS, ra);
        if c.bus.read32(CTRL) == 1 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_empty_hook(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_empty_hook));
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GRAPHICS_MAN_EMPTY_HOOK, ra);
        if c.bus.read32(CTRL) == 1 {
            c.pc = UNWIND_PC;
        }
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0038_4dc0, fake_line_close, prev_cell(fake_line_close));
            hook(
                0x0031_7e50,
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                0x0038_5a38,
                fake_pack_position,
                prev_cell(fake_pack_position),
            );
            hook(
                0x0038_7ec0,
                fake_emit_shadow_strips,
                prev_cell(fake_emit_shadow_strips),
            );
            hook(0x0036_9ff0, fake_empty_hook, prev_cell(fake_empty_hook));
        });
    }

    // Shared shadow journal (also referenced by the shadow fake above).
    const SHADOW_COUNT: u32 = F + 0x90;
    const SHADOW_JOURNAL: u32 = F + 0x100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// 64-bit lane with varied high bits (to check whole-lane forwarding).
    fn wide(r: &mut Rng, low: u32) -> u64 {
        let hi = match r.next_u32() % 4 {
            0 => 0,
            1 => 0xdead_beef,
            2 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        ((hi as u64) << 32) | low as u64
    }

    // --- LineStrip_Finish fixture. -------------------------------------------------------------

    const FIN_PB: u32 = F + 0x1000;
    const FIN_WHERE: u32 = F + 0x1100;
    const FIN_PACK: u32 = F + 0x2000;
    const FIN_TOP: u32 = F + 0x3000;
    const FIN_GMAN: u32 = F + 0x1_0000;

    /// `LineStrip_Finish` boundary. 16 seed classes cover: `start == 0` with flags 0/1 (delete
    /// called/skipped), `open == 0` and `open != 0` (close called), ring counts below/at/above
    /// 2600 including signed negative values (writes deferred entry, skips entry, entry aliasing
    /// the ring for count -1), uncached packet start, flags&1 delete, and unwinds at both the
    /// close and delete calls. Event checks: none in this function.
    #[test]
    fn line_strip_finish_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_line_strip_finish,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x384e50, 0);
                c.pc = 0x0038_4e50;
                c.bus.write32(GATE, MAGIC);
                let cls = seed % 16;
                let start_zero = matches!(cls, 0 | 1);
                let open = matches!(cls, 3 | 5 | 7 | 9 | 10 | 12 | 14);
                let flags = match cls {
                    1 | 4 | 6 | 8 | 11 | 14 => 1u32,
                    _ => 0u32,
                };
                let count = match cls {
                    5 => 2600u32,
                    6 => 2601,
                    7 => 0xffff_ffff,
                    8 => 0x8000_0000,
                    9 => 0x7fff_ffff,
                    11 => 2599,
                    13 => 5,
                    15 => 0,
                    _ => 0,
                };
                let ctrl = match cls {
                    1 | 4 | 14 => 2u32,
                    3 => 1,
                    _ => 0,
                };
                c.bus.write32(CTRL, ctrl);
                c.bus.write32(CTRL_COUNT, 0);

                put32(c, GAME_GP + 0x2a90, FIN_GMAN);
                put32(c, FIN_GMAN + PT_GFX_TOP, FIN_TOP);
                put32(c, FIN_GMAN + PT_GFX_RING, DEFER_MAN);
                fill(c, &mut r, FIN_TOP, 0x14 / 4);
                fill(c, &mut r, FIN_PACK, 0x40 / 4);

                // Live deferred ring: count/key/port and a few prefilled entry records.
                fill(c, &mut r, DEFER_MAN + RING_ENTRIES, 0x200 / 4);
                put32(c, DEFER_MAN + RING_COUNT, count);
                put32(c, DEFER_MAN + RING_KEY, r.next_u32());
                put32(c, DEFER_MAN + RING_SCISSOR, r.next_u32());

                let start = if start_zero {
                    0
                } else if cls == 10 {
                    FIN_PACK | RING_UNCACHED
                } else {
                    FIN_PACK
                };
                let cur_off = 0x20 + (seed % 4) * 0x10;
                let cur = if start_zero {
                    0
                } else {
                    start.wrapping_add(cur_off)
                };
                put32(c, FIN_PB + PB_WHERE, FIN_WHERE);
                put32(c, FIN_PB + PB_CUR, cur);
                put32(c, FIN_PB + PB_START, start);
                put32(c, FIN_PB + PB_OPEN, if open { 0x1234 } else { 0 });
                put32(c, FIN_WHERE, 0xdead_0000u32.wrapping_add(seed));

                c.g[A0][0] = FIN_PB as u64;
                c.g[A1][0] = flags as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LineStrip_AddVertex fixture. ----------------------------------------------------------

    const VX_VTX: u32 = F + 0x1000;
    const VX_POS: u32 = F + 0x1100;
    const VX_CTX: u32 = F + 0x1200;
    const VX_BUF: u32 = F + 0x1300;

    /// `LineStrip_AddVertex` boundary. Classes cover normal and aliased packet cursors
    /// (`ctx->p` pointing at the vertex/position structures so the first stores alter later
    /// reads), random 32-bit colour channels (full shifted lanes), and edge float values for
    /// `s*q`, `t*q`, `z*q` and `cvt.w.s` saturation. The leaf has no branches.
    #[test]
    fn line_strip_add_vertex_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_line_strip_add_vertex,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x384fd0, 0);
                c.pc = 0x0038_4fd0;
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, VX_VTX, 0x40 / 4);
                fill(c, &mut r, VX_POS, 0x40 / 4);
                fill(c, &mut r, VX_CTX, 0x40 / 4);
                fill(c, &mut r, VX_BUF, 0x200 / 4);
                // Vertex floats and position/colour floats from the edge pool.
                put32(c, VX_VTX + VTX_S, r.edge_f32());
                put32(c, VX_VTX + VTX_T, r.edge_f32());
                put32(c, VX_POS + POS_X, r.edge_f32());
                put32(c, VX_POS + POS_Y, r.edge_f32());
                put32(c, VX_POS + POS_Z, r.edge_f32());
                put32(c, VX_POS + POS_Q, r.edge_f32());
                let cursor = match seed % 8 {
                    5 => VX_POS,
                    6 => VX_VTX,
                    _ => VX_BUF,
                };
                put32(c, VX_CTX + CTX_P, cursor);
                put32(c, VX_CTX + CTX_COUNT, r.next_u32());
                c.g[A0][0] = VX_CTX as u64;
                c.g[A1][0] = VX_VTX as u64;
                c.g[A2][0] = VX_POS as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_v03 fixture. -------------------------------------------------------------

    const V03_MESH: u32 = F + 0x4000;
    const V03_ROWTAB0: u32 = F + 0x4200;
    const V03_ROWTAB1: u32 = F + 0x4300;
    const V03_SRC: u32 = F + 0x4400;
    const V03_UV0: u32 = F + 0x5000;
    const V03_UV1: u32 = F + 0x5100;

    /// `cPS2GridMesh_v03` boundary. Classes cover: zero/negative row counts (skip and still set
    /// the packed flag); zero-width rows (empty-row skip); non-empty rows with 1/2/4 columns;
    /// `sel == 0` choosing the second row table (`z = 1`), nonzero and negative selections
    /// choosing the first; and unwinds at the first and second `PackPosition` call. The inner
    /// and outer event checks are not reached at 60 Hz (cycles stay below the next event).
    #[test]
    fn c_ps2_grid_mesh_v03_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_c_ps2_grid_mesh_v03,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3852e8, 0);
                c.pc = 0x0038_52e8;
                c.bus.write32(GATE, MAGIC);
                let cls = seed % 12;
                let rows: i32 = match cls {
                    0 => 0,
                    1 => -1,
                    2 => 1,
                    3 => 2,
                    _ => 3,
                };
                let width: u32 = match cls {
                    2 | 7 => 0,
                    3 | 8 => 1,
                    4 => 2,
                    _ => 4,
                };
                let sel = match seed % 3 {
                    0 => 0u32,
                    1 => 1,
                    _ => 0xffff_ffff,
                };
                let ctrl = match cls {
                    9 => 1u32,
                    10 => 2,
                    _ => 0,
                };
                put32(c, CTRL, ctrl);
                put32(c, CTRL_COUNT, 0);

                fill(c, &mut r, V03_MESH, 0x200 / 4);
                fill(c, &mut r, V03_ROWTAB0, 0x100 / 4);
                fill(c, &mut r, V03_ROWTAB1, 0x100 / 4);
                fill(c, &mut r, V03_SRC, 0x400 / 4);
                fill(c, &mut r, V03_UV0, 0x80 / 4);
                fill(c, &mut r, V03_UV1, 0x80 / 4);
                for i in 0..8u32 {
                    put32(
                        c,
                        V03_ROWTAB0 + i * GRID_ROW_STRIDE + GRID_ROW_UV,
                        V03_UV0.wrapping_add(i * 0x10),
                    );
                    put32(
                        c,
                        V03_ROWTAB1 + i * GRID_ROW_STRIDE + GRID_ROW_UV,
                        V03_UV1.wrapping_add(i * 0x10),
                    );
                }
                c.bus.write16(V03_MESH + GRID_WIDTH, width as u16);
                put32(c, V03_MESH + GRID_SEL, sel);
                put32(c, V03_MESH + GRID_PACKED, r.next_u32());
                put32(c, V03_MESH + GRID_ROWS, rows as u32);
                put32(c, V03_MESH + GRID_ROW_TABS, V03_ROWTAB0);
                put32(c, V03_MESH + GRID_ROW_TABS + 4, V03_ROWTAB1);
                c.g[A0][0] = V03_MESH as u64;
                c.g[A1][0] = V03_SRC as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_PackPosition fixture. ---------------------------------------------------

    const PP_MESH: u32 = F + 0x1000;
    const PP_POS: u32 = F + 0x1200;
    const PP_OUT: u32 = F + 0x1300;

    /// `cPS2GridMesh_PackPosition` boundary: edge scales and position floats (denormals,
    /// extremes, negatives) with forward/negative wrapped indices. Leaf, no branches.
    #[test]
    fn cps2_grid_mesh_pack_position_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_cps2_grid_mesh_pack_position,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x385a38, 0);
                c.pc = 0x0038_5a38;
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, PP_MESH, 0x200 / 4);
                fill(c, &mut r, PP_POS, 0x20 / 4);
                fill(c, &mut r, PP_OUT, 0x100 / 4);
                put32(c, PP_MESH + GRID_SCALE, r.edge_f32());
                put32(c, PP_POS + POS_X, r.edge_f32());
                put32(c, PP_POS + POS_Y, r.edge_f32());
                put32(c, PP_POS + POS_Z, r.edge_f32());
                let idx = [0u32, 1, 2, 5, 0xffff_ffff, 0x1000][(seed % 6) as usize];
                let base = PP_OUT + 0x40;
                c.g[A0][0] = PP_MESH as u64;
                c.g[A1][0] = base as u64;
                c.g[A2][0] = idx as u64;
                c.g[A3][0] = PP_POS as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_PackColor fixture. ------------------------------------------------------

    const PC_OUT: u32 = F + 0x1000;
    const PC_COLOR: u32 = F + 0x1100;

    /// `cPS2GridMesh_PackColor` boundary: each channel sweeps negative, zero, denormal,
    /// interior, 1.0, above 1.0 and extreme values (both clamp arms, saturation at 31 and the
    /// alpha zero/nonzero bit), plus an output/input alias class. Leaf, no branches.
    #[test]
    fn cps2_grid_mesh_pack_color_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_cps2_grid_mesh_pack_color,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x385aa0, 0);
                c.pc = 0x0038_5aa0;
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, PC_OUT, 0x80 / 4);
                fill(c, &mut r, PC_COLOR, 0x20 / 4);
                const VALS: [u32; 10] = [
                    0x0000_0000, // 0.0
                    0x3f00_0000, // 0.5
                    0x3f80_0000, // 1.0
                    0x4000_0000, // 2.0
                    0xbf00_0000, // -0.5
                    0x8000_0000, // -0.0
                    0x0000_0001, // denormal
                    0x7f7f_ffff, // huge
                    0x3e80_0000, // 0.25
                    0x3f80_0001, // 1.0+
                ];
                for i in 0..4u32 {
                    let v = if seed % 5 == 4 {
                        r.edge_f32()
                    } else {
                        VALS[((seed as usize / 2) + i as usize * 3 + seed as usize) % VALS.len()]
                    };
                    put32(c, PC_COLOR + 4 * i, v);
                }
                let alias = seed % 8 == 7;
                let buf = if alias { PC_COLOR } else { PC_OUT + 0x20 };
                let idx = if alias { 0 } else { seed % 6 };
                c.g[A0][0] = 0;
                c.g[A1][0] = buf as u64;
                c.g[A2][0] = idx as u64;
                c.g[A3][0] = PC_COLOR as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_PackUV fixture. ---------------------------------------------------------

    const PU_BASE: u32 = F + 0x1000;
    const PU_UV: u32 = F + 0x1100;

    /// `cPS2GridMesh_PackUV` boundary: edge float pairs (0, denormal, 1/4096, extreme) and
    /// normal/aliased output cursors (an alias reads v after writing u, checking store order).
    /// Leaf, no branches.
    #[test]
    fn cps2_grid_mesh_pack_uv_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_cps2_grid_mesh_pack_uv,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x385ba0, 0);
                c.pc = 0x0038_5ba0;
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, PU_BASE, 0x100 / 4);
                fill(c, &mut r, PU_UV, 0x20 / 4);
                put32(c, PU_UV, r.edge_f32());
                put32(c, PU_UV + 4, r.edge_f32());
                let alias = seed % 6 == 5;
                let base = if alias { PU_UV } else { PU_BASE + 0x20 };
                let idx = if alias { 1 } else { seed % 5 };
                c.g[A0][0] = 0;
                c.g[A1][0] = base as u64;
                c.g[A2][0] = idx as u64;
                c.g[A3][0] = PU_UV as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_v07 fixture. ------------------------------------------------------------

    const V07_SELF: u32 = F + 0x1000;
    const V07_VT: u32 = F + 0x1100;
    const V07_B: u32 = F + 0x1200;
    const V07_BSUB: u32 = F + 0x1300;

    /// `cPS2GridMesh_v07` boundary: varied signed pair halfwords and vtable deltas, random
    /// whole 64-bit `a`/`c` lanes forwarded through the virtual call (whose target is the gated
    /// `EmptyHook` slot so its unwind branch is reachable). No loops.
    #[test]
    fn c_ps2_grid_mesh_v07_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_c_ps2_grid_mesh_v07,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x385be0, 0);
                c.pc = 0x0038_5be0;
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(CTRL, if seed % 11 == 0 { 1 } else { 0 });
                put32(c, V07_SELF + GRID_VTABLE, V07_VT);
                put32(c, V07_B + GRID_PAIR_PTR, V07_BSUB);
                let short = match seed % 4 {
                    0 => 0x1234u16,
                    1 => 0,
                    2 => 0x8000,
                    _ => r.next_u32() as u16,
                };
                c.bus.write16(V07_BSUB, short);
                let delta = match seed % 4 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    _ => (r.next_u32() as i16) & !3i16,
                };
                c.bus.write16(V07_VT + GRID_SLOT_DELTA, delta as u16);
                put32(c, V07_VT + GRID_SLOT_FN, GRAPHICS_MAN_EMPTY_HOOK);
                c.g[A0][0] = V07_SELF as u64;
                let a_low = r.next_u32();
                c.g[A1][0] = wide(&mut r, a_low);
                c.g[A2][0] = V07_B as u64;
                let c_low = r.next_u32();
                c.g[A3][0] = wide(&mut r, c_low);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_AddView fixture. ------------------------------------------------------

    const AV_GM: u32 = F + 0x8000;

    /// `PS2GraphicsMan_AddView` boundary: 0..3 view indices with prefilled source/destination
    /// matrices and pair/scissor words around the copies. Leaf, no branches.
    #[test]
    fn ps2_graphics_man_add_view_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_ps2_graphics_man_add_view,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x386688, 0);
                c.pc = 0x0038_6688;
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, AV_GM + 0x58e0, 0x200 / 4);
                fill(c, &mut r, AV_GM + 0x6ae0, 0x80 / 4);
                let idx = (seed % 4) as u32;
                c.g[A0][0] = AV_GM as u64;
                c.g[A1][0] = idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v118 fixture. ---------------------------------------------------------

    const V118_OBJ: u32 = F + 0x1000;

    /// `PS2GraphicsMan_v118` boundary: forwards `self` to the gated `EmptyHook` slot, with the
    /// normal return and the callee-unwind branch both exercised.
    #[test]
    fn ps2_graphics_man_v118_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_ps2_graphics_man_v118,
            32,
            &|c, seed| {
                let _r = fakes::machine(c, seed, MAGIC as u64 ^ 0x386cf0, 0);
                c.pc = 0x0038_6cf0;
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(CTRL, if seed % 7 == 0 { 1 } else { 0 });
                c.g[A0][0] = V118_OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_DrawShadowEdgePass fixture. -------------------------------------------

    const SH_STRIPS: u32 = F + 0x5000;

    /// `PS2GraphicsMan_DrawShadowEdgePass` boundary: strip counts below/at/above 2 (including a
    /// negative count), `n` zero/negative/positive, a full 64-bit `n` with nonzero high word, and
    /// whole 64-bit `self`/`a3`/`a4`/`a5` lanes; the fake journals `t0..t2` into RAM (the boundary
    /// log omits them). Unwind at the emit call is exercised. The loop's event back edge is not
    /// reached at 60 Hz.
    #[test]
    fn ps2_graphics_man_draw_shadow_edge_pass_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_ps2_graphics_man_draw_shadow_edge_pass,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x386dd0, 0);
                c.pc = 0x0038_6dd0;
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(CTRL, if seed % 9 == 0 { 1 } else { 0 });
                c.bus.write32(SHADOW_COUNT, 0);
                fill(c, &mut r, SH_STRIPS, 0x200 / 4);
                let n: u64 = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => (-1i64) as u64,
                    _ => 0x0000_0001_0000_0002,
                };
                const COUNTS: [u32; 8] = [0, 1, 2, 3, 0xffff_ffff, 7, 2, 2];
                for i in 0..8u32 {
                    let base = SH_STRIPS + i * STRIP_STRIDE;
                    let cnt = COUNTS[((seed as usize / 6) + i as usize) % COUNTS.len()];
                    put32(c, base + STRIP_COUNT, cnt);
                    put32(c, base + STRIP_VERTS, r.next_u32());
                    put32(c, base + STRIP_COLS, r.next_u32());
                    put32(c, base + STRIP_F0, r.edge_f32());
                    put32(c, base + STRIP_F1, r.edge_f32());
                }
                c.g[A0][0] = wide(&mut r, V118_OBJ);
                c.g[A1][0] = SH_STRIPS as u64;
                c.g[A2][0] = n;
                let a3_low = r.next_u32();
                c.g[A3][0] = wide(&mut r, a3_low);
                let t0_low = r.next_u32();
                c.g[T0][0] = wide(&mut r, t0_low);
                let t1_low = r.next_u32();
                c.g[T1][0] = wide(&mut r, t1_low);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
