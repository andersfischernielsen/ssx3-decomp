//! `particle_33` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-33`): `DrawShadowVolume` (0x00386e78, `cPS2GraphicsMan_v89`), the
//! multi-pass destination-alpha shadow drawer.
//!
//! The graphics manager, its current render-state record, the default draw-state template, the
//! guard-band vectors, the texture map and the packet scratch block stay in guest RAM at their
//! real layouts through the named offsets below. The function resets the current draw state from
//! the default template, patches its bit groups and texture, refreshes the view matrices when
//! `+0x6b90` is clear, reads the screen width through vtable slot 10 (0x00395330), clears the
//! 0x30-byte scratch block with `EA_MemSet`, then builds the six GIF/VIF packets (three mesh
//! passes, the textured edge pass set, and the optional fixup-layer passes) while drawing the
//! mesh and edge passes by address so the call logs match the generated twin's. Finally it
//! queues one 0x80-byte deferred-draw record when the ring count is below 2600, advances
//! `mVifCursor` by 0x10 and restores the default draw state.
//!
//! The packet scratch helpers reproduce the old inline `DmaBegin`/`Flush`/`GifBegin`/`AddReg`/
//! `GifEnd`/`DirectEnd`/`UnpackBegin`/`AddQuad`/`UnpackEnd`/`DmaEnd` sequences, including the
//! old sign-extended 64-bit GIF packing and signed-division clamps. All reads and stores are
//! kept at their original points and order (the render-state pointer and the VIF cursor are
//! reloaded after each call, `gp+0x14dc` is read before the optional FBA register and again
//! after the edge passes, and the ring count is reloaded after the render-state patch).
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved registers (the old
//! stack temporaries of the guard-vector flattening are built in Rust and written to the packet
//! at the same addresses), the f20 save/restore (the typed code only sets the caller-saved
//! `f12`/`f13` words at the mesh-pass call points where the twin moves zeros into them), the
//! `UnpackEnd` flag branch (the flag is always zero), stale argument lanes for callees that
//! ignore them, and the unreachable negative-size clamp arms. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(self)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `PS2GraphicsMan_DrawShadowMeshPass(self, strips, n, a3, t0, t1, f12, f13)` (0x0038_6d10).
const DRAW_SHADOW_MESH_PASS: u32 = 0x0038_6d10;
/// `PS2GraphicsMan_DrawShadowEdgePass(self, strips, n, a3, t0, t1, f12, f13)` (0x0038_6dd0).
const DRAW_SHADOW_EDGE_PASS: u32 = 0x0038_6dd0;
/// `EA_MemSet(ptr, value, size)` (0x003e_6448).
const EA_MEMSET: u32 = 0x003e_6448;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cPS2GraphicsMan` fields.
const GM_STATE_TOP: u32 = 0x0e84;
const GM_TEX_MAP: u32 = 0x0f50;
const GM_VTABLE: u32 = 0x10d8;
const GM_DEFER_MAN: u32 = 0x18f0;
const GM_GUARD_SCALE: u32 = 0x5840;
const GM_GUARD_OFFSET: u32 = 0x5850;
const GM_VIF_CURSOR: u32 = 0x5a00;
const GM_ZBUF_PAGE: u32 = 0x5a80;
const GM_FRAME_PAGE: u32 = 0x5a84;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// `cPS2GraphicsMan` vtable slot 10 (`GetScreenWidth`): signed `this` delta at +0x50, method at
/// +0x54.
const VT_SLOT_WIDTH: u32 = 0x50;

/// `gp`-relative globals.
const GP_TEX_INDEX: u32 = 0x14e4;
const GP_FIXUP_LAYER: u32 = 0x14dc;
const GP_PACKET_SCRATCH: u32 = 0x2a94;

/// Draw-state template (`sDrawState_s_defaultDrawState`, absolute address 0x0050_1420) and record
/// layout (0x14 bytes).
const DEFAULT_DRAW_STATE: u32 = 0x0050_1420;
const RS_WORD0: u32 = 0x00;
const RS_WORD4: u32 = 0x04;
const RS_WORD8: u32 = 0x08;
const RS_WORDC: u32 = 0x0c;
const RS_TEX: u32 = 0x10;

/// Packet scratch block (`sPkt_6E78`, 0x30 bytes).
const PKT_CUR: u32 = 0x00;
const PKT_DMA: u32 = 0x04;
const PKT_VIF: u32 = 0x08;
const PKT_GIF: u32 = 0x0c;
const PKT_CL: u32 = 0x18;
const PKT_WL: u32 = 0x1c;
const PKT_FMT: u32 = 0x20;
const PKT_ADDR: u32 = 0x24;
const PKT_FLG: u32 = 0x28;
const PKT_STATE: u32 = 0x2c;

/// Deferred-draw ring (`cPS2DeferManager`) and its 0x80-byte submit record.
#[cfg(all(test, feature = "ee-reference"))]
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_KEY: u32 = 0x69cc0;
const RING_PORT: u32 = 0x69cc4;
const RING_LIMIT: i64 = 2600;
const ENTRY_BUF: u32 = 0x14;
const ENTRY_NEXT: u32 = 0x18;
const ENTRY_KEY: u32 = 0x1c;
const ENTRY_FLAG: u32 = 0x1e;
const UNCACHED: u32 = 0x3000_0000;
const UNCACHED_ALIAS: u32 = 0x3000_0000;
const CURSOR_MASK: u32 = 0x0fff_ffff;

/// Packet constants.
const DMA_TAG: u64 = 0x1000_0000;
const VIF_FLUSH: u64 = 0x1100_0000_0000_0000; // 0x8800 << 45
const GIF_NLOOP_HI: u64 = 0x1000_0000_0000_0000; // 0x8000 << 45
const GIF_NLOOP_END: u64 = 0x0e;
const VIF_DIRECT_CODE: u64 = 0x5000_0000;
const UNPACK_HEADER: u64 = 0x0100_0101_0000_0000; // 0x01000101 << 32
const UNPACK_CMD: u64 = 0x6c00_0000;
const FRAME_FBMSK: u64 = 0x00ff_ffff_0000_0000; // 0xffffff << 32
const DIRECT_FLAG: u64 = 0x0000_0000_0000_8000;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit `a0`..`a3`, `t0`..`t3` lanes and return its whole `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Read eight bytes without alignment requirements (the old `ldl`/`ldr` pair).
fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).read_u64_unaligned(c)
}

/// Write eight bytes without alignment requirements (the old `sdl`/`sdr` pair).
fn wr64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    Addr(a).write_u64_unaligned(c, v);
}

/// Copy a 0x14-byte render-state record, reads before writes (old `ldl`/`ldr`/`lw`,
/// `sdl`/`sdr`/`sw` order).
fn copy_state20(c: &mut Cpu, src: u32, dst: u32) {
    let q0 = rd64_unaligned(c, src);
    let q1 = rd64_unaligned(c, src.wrapping_add(8));
    let w = c.lw(src.wrapping_add(RS_TEX));
    wr64_unaligned(c, dst, q0);
    wr64_unaligned(c, dst.wrapping_add(8), q1);
    c.sw(dst.wrapping_add(RS_TEX), w);
}

fn pkt_get(c: &mut Cpu, pkt: u32, off: u32) -> u32 {
    c.lw(pkt.wrapping_add(off)) as u32
}

fn pkt_put(c: &mut Cpu, pkt: u32, off: u32, v: u32) {
    c.sw(pkt.wrapping_add(off), v as u64);
}

/// The old signed-divide-by-16 sequence (`((diff - 0x10)` clamped around the -1 sentinel,
/// shifted arithmetically and sign-extended to 64 bits).
fn div16_like(diff: u32) -> u64 {
    let a1 = sx(diff.wrapping_sub(0x10));
    let v0 = sx(diff.wrapping_sub(1));
    let chosen = if (-1i64) < (a1 as i64) { a1 } else { v0 };
    let shifted = ((chosen as u32) as i32) >> 4;
    sx(shifted as u32)
}

/// The old DMA tag computation `(diff / 16 - 1) | 0x10000000` with its sign rounding sequence.
fn dma_tag(diff: u32) -> u64 {
    let v1 = sx(diff >> 31) as u32;
    let a = sx(((diff as i32) >> 3) as u32);
    let b = sx((a as u32).wrapping_add(v1));
    let c = sx((((b as u32) as i32) >> 1) as u32);
    let d = sx((c as u32).wrapping_sub(1));
    d | DMA_TAG
}

/// The old screen-width rounding sequence (`width / 64` with the whole-lane `-1` sentinel and
/// sign-extended `sra` result).
fn width_div64(width: u64) -> u64 {
    let take = (-1i64) < (width as i64);
    let v = if take {
        width
    } else {
        sx((width as u32).wrapping_add(0x3f))
    };
    let shifted = ((v as u32) as i32) >> 6;
    sx(shifted as u32)
}

fn dma_begin(c: &mut Cpu, pkt: u32, base: u32) {
    pkt_put(c, pkt, PKT_STATE, 0);
    pkt_put(c, pkt, PKT_DMA, base);
    pkt_put(c, pkt, PKT_CUR, base.wrapping_add(0x10));
    pkt_put(c, pkt, PKT_CL, 1);
    pkt_put(c, pkt, PKT_WL, 1);
    pkt_put(c, pkt, PKT_FMT, 0x0c);
    pkt_put(c, pkt, PKT_ADDR, 0);
}

fn flush_vif(c: &mut Cpu, pkt: u32) {
    let cur = pkt_get(c, pkt, PKT_CUR);
    c.sd(cur, 0);
    c.sd(cur.wrapping_add(8), VIF_FLUSH);
    pkt_put(c, pkt, PKT_CUR, cur.wrapping_add(0x10));
}

fn gif_begin(c: &mut Cpu, pkt: u32) {
    pkt_put(c, pkt, PKT_STATE, 6);
    let cur = pkt_get(c, pkt, PKT_CUR);
    pkt_put(c, pkt, PKT_VIF, cur);
    pkt_put(c, pkt, PKT_GIF, cur.wrapping_add(0x10));
    pkt_put(c, pkt, PKT_CUR, cur.wrapping_add(0x20));
}

fn add_reg(c: &mut Cpu, pkt: u32, data: u64, reg: u64) {
    let cur = pkt_get(c, pkt, PKT_CUR);
    c.sd(cur, data);
    c.sd(cur.wrapping_add(8), reg);
    pkt_put(c, pkt, PKT_CUR, cur.wrapping_add(0x10));
}

fn gif_end(c: &mut Cpu, pkt: u32) {
    let state = pkt_get(c, pkt, PKT_STATE);
    pkt_put(c, pkt, PKT_STATE, state & !4);
    let gif = pkt_get(c, pkt, PKT_GIF);
    let cur = pkt_get(c, pkt, PKT_CUR);
    let diff = cur.wrapping_sub(gif);
    let nloop = div16_like(diff);
    c.sd(gif, nloop | DIRECT_FLAG | GIF_NLOOP_HI);
    c.sd(gif.wrapping_add(8), GIF_NLOOP_END);
}

fn direct_end(c: &mut Cpu, pkt: u32) {
    let cur = pkt_get(c, pkt, PKT_CUR);
    let vif = pkt_get(c, pkt, PKT_VIF);
    let diff = cur.wrapping_sub(vif);
    c.sd(vif, 0);
    let num = div16_like(diff) & 0xff;
    let word = (num | VIF_DIRECT_CODE) << 32;
    c.sd(vif.wrapping_add(8), word);
    pkt_put(c, pkt, PKT_STATE, 0);
}

fn unpack_begin(c: &mut Cpu, pkt: u32) {
    pkt_put(c, pkt, PKT_STATE, 1);
    pkt_put(c, pkt, PKT_ADDR, 4);
    let cur = pkt_get(c, pkt, PKT_CUR);
    pkt_put(c, pkt, PKT_VIF, cur);
    pkt_put(c, pkt, PKT_CUR, cur.wrapping_add(0x10));
    pkt_put(c, pkt, PKT_FLG, 0);
}

fn add_quad(c: &mut Cpu, pkt: u32, src: u32) {
    let cur = pkt_get(c, pkt, PKT_CUR);
    let q = c.bus.read128(src);
    c.bus.write128(cur, q);
    pkt_put(c, pkt, PKT_CUR, cur.wrapping_add(0x10));
}

fn unpack_end(c: &mut Cpu, pkt: u32) {
    let cur = pkt_get(c, pkt, PKT_CUR);
    let vif = pkt_get(c, pkt, PKT_VIF);
    let diff = cur.wrapping_sub(vif);
    c.sd(vif, UNPACK_HEADER);
    let num = (div16_like(diff) & 0xff) as u32;
    let addr = pkt_get(c, pkt, PKT_ADDR);
    let flag = pkt_get(c, pkt, PKT_FLG);
    let flag_bit = if flag != 0 { 0x8000 } else { 0 };
    let word = ((addr | (num << 16) | flag_bit | UNPACK_CMD as u32) as u64) << 32;
    c.sd(vif.wrapping_add(8), word);
    pkt_put(c, pkt, PKT_STATE, 0);
}

fn dma_end(c: &mut Cpu, pkt: u32, self_lo: u32) -> u32 {
    let cur = pkt_get(c, pkt, PKT_CUR);
    let dma = pkt_get(c, pkt, PKT_DMA);
    let diff = cur.wrapping_sub(dma);
    let tag = dma_tag(diff);
    c.sd(dma, tag);
    c.sd(dma.wrapping_add(8), 0);
    pkt_put(c, pkt, PKT_CUR, 0);
    let next = cur & CURSOR_MASK;
    c.sw(self_lo.wrapping_add(GM_VIF_CURSOR), next as u64);
    next
}

/// Build the flattened guard-scale / guard-offset pair (z lane replaced by 0) from the two
/// source vectors and write both quads to the packet.
fn add_flat_guard_pair(c: &mut Cpu, pkt: u32, scale: u32, offset: u32) {
    let sx0 = c.bus.read32(scale);
    let sy0 = c.bus.read32(scale.wrapping_add(4));
    let sw0 = c.bus.read32(scale.wrapping_add(0x0c));
    let ox0 = c.bus.read32(offset);
    let oy0 = c.bus.read32(offset.wrapping_add(4));
    let ow0 = c.bus.read32(offset.wrapping_add(0x0c));
    let q0 = (sx0 as u128) | ((sy0 as u128) << 32) | ((sw0 as u128) << 96);
    let q1 = (ox0 as u128) | ((oy0 as u128) << 32) | ((ow0 as u128) << 96);
    let cur = pkt_get(c, pkt, PKT_CUR);
    c.bus.write128(cur, q0);
    c.bus.write128(cur.wrapping_add(0x10), q1);
    pkt_put(c, pkt, PKT_CUR, cur.wrapping_add(0x20));
}

// --- DrawShadowVolume (0x00386e78). ------------------------------------------------------------

/// The mesh and edge passes read the strips (the rider's typed `BoardTrailFx` part) through the
/// pointer: open it to raw code for the call.
fn call_over_strips(c: &mut Cpu, strips: u32, target: u32, regs: [u64; 8]) -> R<u64> {
    c.peek_at(&[strips], |c| call_full(c, target, regs))
}

/// `void PS2GraphicsMan_v89(PS2GraphicsMan* self, BoardTrailInfoT* strips, int n)` (0x00386e78,
/// slot `DrawShadowVolume`): reset and patch the draw state, refresh the view matrices when
/// needed, read the screen width through vtable slot 10, clear the packet scratch, emit the
/// three mesh shadow passes and five edge passes (plus the optional fixup passes when
/// `gp+0x14dc` is set), queue the deferred-draw record when the ring count is below 2600,
/// advance `mVifCursor` by 0x10 and restore the default draw state. Returns the final masked
/// `mBitGroups[3]` word the twin leaves in `v0`.
pub fn draw_shadow_volume(c: &mut Cpu, self_full: u64, strips_full: u64, n_full: u64) -> R<u64> {
    let self_lo = self_full as u32;
    let n_lane = sx(n_full as u32);
    let gp = c.g[GP][0] as u32;

    // Reset the current draw state from the default template and patch its words.
    let default = DEFAULT_DRAW_STATE;
    let rs0 = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    copy_state20(c, default, rs0);

    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let v = (c.lw(rs.wrapping_add(RS_WORD8)) & 0xffff_ffff_ffff_fc1f) | 0x60;
    c.sw(rs.wrapping_add(RS_WORD8), v);

    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let v = (c.lw(rs.wrapping_add(RS_WORD0)) & 0xffff_ffff_ffff_fc3f) | 0xc0;
    c.sw(rs.wrapping_add(RS_WORD0), v);

    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let v = c.lw(rs.wrapping_add(RS_WORDC)) & 0xffff_ffff_c000_0000;
    c.sw(rs.wrapping_add(RS_WORDC), v);

    if c.lw(self_lo.wrapping_add(GM_MATRICES_VALID)) == 0 {
        let _ = call_full(c, UPDATE_VIEW_MATRICES, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    // Patch the blend/test bits and texture index.
    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let v = (c.lw(rs.wrapping_add(RS_WORD4)) & 0xffff_ffff_ffbf_ffff) | 0x0040_0000;
    c.sw(rs.wrapping_add(RS_WORD4), v);

    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let v = (c.lw(rs.wrapping_add(RS_WORD4)) & 0xffff_ffff_fe7f_ffff) | 0x0100_0000;
    c.sw(rs.wrapping_add(RS_WORD4), v);

    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let v = c.lw(rs.wrapping_add(RS_WORD4)) & 0xffff_ffff_ffcf_ffff;
    c.sw(rs.wrapping_add(RS_WORD4), v);

    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let v = c.lw(rs.wrapping_add(RS_WORD4)) & 0xffff_ffff_fff0_0fff;
    c.sw(rs.wrapping_add(RS_WORD4), v);

    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let v = (c.lw(rs.wrapping_add(RS_WORD4)) & 0xffff_ffff_ffff_ff83) | 0x14;
    c.sw(rs.wrapping_add(RS_WORD4), v);

    let tex_index = c.lw(gp.wrapping_add(GP_TEX_INDEX));
    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let idx = sx((tex_index as u32).wrapping_shl(2));
    let tex_base = sx(self_lo.wrapping_add(idx as u32)) as u32;
    let tex = c.lw(tex_base.wrapping_add(GM_TEX_MAP));
    c.sh(rs.wrapping_add(RS_TEX), tex);

    // Read the screen width through vtable slot 10 (GetScreenWidth).
    let vt = c.lw(self_lo.wrapping_add(GM_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_SLOT_WIDTH));
    let func = c.lw(vt.wrapping_add(VT_SLOT_WIDTH + 4)) as u32;
    let this_full = sx(self_lo.wrapping_add(delta as u32));
    c.g[A0][0] = this_full;
    c.g[A1][0] = 0;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, func, JOB_RA)?;
    let width = c.g[V0][0];

    let pkt_lane = c.lw(gp.wrapping_add(GP_PACKET_SCRATCH));
    let pkt = pkt_lane as u32;
    let fbp = c.lw(self_lo.wrapping_add(GM_FRAME_PAGE)) as u32;
    let zbp = c.lw(self_lo.wrapping_add(GM_ZBUF_PAGE)) as u32;
    let start_buf = c.lw(self_lo.wrapping_add(GM_VIF_CURSOR)) as u32;

    let _ = call_full(c, EA_MEMSET, [pkt_lane, 0, 0x30, 0, 0, 0, 0, 0])?;

    // --- Pass 1: alpha-only FRAME, masked ZBUF, TEST always; guard band. ------------------------
    {
        let cursor = c.lw(self_lo.wrapping_add(GM_VIF_CURSOR)) as u32;
        let base = cursor | UNCACHED;
        dma_begin(c, pkt, base);
        gif_begin(c, pkt);
        let w = width_div64(width).wrapping_shl(16);
        let data = (fbp as u64) | w | FRAME_FBMSK;
        add_reg(c, pkt, data, 0x4c);
        let data = ((zbp | 0x0100_0000) as u64) | (1u64 << 32);
        add_reg(c, pkt, data, 0x4e);
        add_reg(c, pkt, 0x30000, 0x47);
        gif_end(c, pkt);
        direct_end(c, pkt);
        unpack_begin(c, pkt);
        add_quad(c, pkt, self_lo.wrapping_add(GM_GUARD_SCALE));
        add_quad(c, pkt, self_lo.wrapping_add(GM_GUARD_OFFSET));
        unpack_end(c, pkt);
        let _ = dma_end(c, pkt, self_lo);

        c.f[12] = 0;
        c.f[13] = 0;
        let _ = call_over_strips(
            c,
            strips_full as u32,
            DRAW_SHADOW_MESH_PASS,
            [self_full, strips_full, n_lane, 0, 1, 0, 0, 0],
        )?;
    }

    // --- Pass 2: TEST gequal, FBA on; flush first. ----------------------------------------------
    {
        let cursor = c.lw(self_lo.wrapping_add(GM_VIF_CURSOR)) as u32;
        let base = cursor | UNCACHED;
        dma_begin(c, pkt, base);
        flush_vif(c, pkt);
        gif_begin(c, pkt);
        add_reg(c, pkt, 0x50000, 0x47);
        add_reg(c, pkt, 0x1, 0x4a);
        gif_end(c, pkt);
        direct_end(c, pkt);
        let _ = dma_end(c, pkt, self_lo);

        c.f[12] = 0;
        c.f[13] = 0;
        let _ = call_over_strips(
            c,
            strips_full as u32,
            DRAW_SHADOW_MESH_PASS,
            [self_full, strips_full, n_lane, 0, 1, 0, 0, 0],
        )?;
    }

    // --- Pass 3: ZBUF unmasked, dest-alpha test, FBA off; flat guard band. ----------------------
    {
        let cursor = c.lw(self_lo.wrapping_add(GM_VIF_CURSOR)) as u32;
        let base = cursor | UNCACHED;
        dma_begin(c, pkt, base);
        flush_vif(c, pkt);
        gif_begin(c, pkt);
        let data = (zbp | 0x0100_0000) as u64;
        add_reg(c, pkt, data, 0x4e);
        add_reg(c, pkt, 0x3c000, 0x47);
        add_reg(c, pkt, 0x0, 0x4a);
        gif_end(c, pkt);
        direct_end(c, pkt);
        unpack_begin(c, pkt);
        add_flat_guard_pair(
            c,
            pkt,
            self_lo.wrapping_add(GM_GUARD_SCALE),
            self_lo.wrapping_add(GM_GUARD_OFFSET),
        );
        unpack_end(c, pkt);
        let _ = dma_end(c, pkt, self_lo);

        c.f[12] = 0;
        c.f[13] = 0;
        let _ = call_over_strips(
            c,
            strips_full as u32,
            DRAW_SHADOW_MESH_PASS,
            [self_full, strips_full, n_lane, 0, 1, 0, 0, 0],
        )?;
    }

    // --- Pass 4: full FRAME, TEST gequal, optional FBA; full guard band; edge passes. -----------
    {
        let cursor = c.lw(self_lo.wrapping_add(GM_VIF_CURSOR)) as u32;
        let base = cursor | UNCACHED;
        dma_begin(c, pkt, base);
        flush_vif(c, pkt);
        gif_begin(c, pkt);
        let data = (fbp as u64) | width_div64(width).wrapping_shl(16);
        add_reg(c, pkt, data, 0x4c);
        add_reg(c, pkt, 0x50000, 0x47);
        if c.lw(gp.wrapping_add(GP_FIXUP_LAYER)) != 0 {
            add_reg(c, pkt, 0x1, 0x4a);
        }
        gif_end(c, pkt);
        direct_end(c, pkt);
        unpack_begin(c, pkt);
        add_quad(c, pkt, self_lo.wrapping_add(GM_GUARD_SCALE));
        add_quad(c, pkt, self_lo.wrapping_add(GM_GUARD_OFFSET));
        unpack_end(c, pkt);
        let _ = dma_end(c, pkt, self_lo);
    }

    let _ = call_over_strips(
        c,
        strips_full as u32,
        DRAW_SHADOW_EDGE_PASS,
        [self_full, strips_full, n_lane, 2, 0, 1, 0, 0],
    )?;
    let _ = call_over_strips(
        c,
        strips_full as u32,
        DRAW_SHADOW_EDGE_PASS,
        [self_full, strips_full, n_lane, 0, 3, 1, 0, 0],
    )?;
    let _ = call_over_strips(
        c,
        strips_full as u32,
        DRAW_SHADOW_EDGE_PASS,
        [self_full, strips_full, n_lane, 3, 4, 1, 0, 0],
    )?;
    let _ = call_over_strips(
        c,
        strips_full as u32,
        DRAW_SHADOW_EDGE_PASS,
        [self_full, strips_full, n_lane, 4, 1, 1, 0, 0],
    )?;
    let _ = call_over_strips(
        c,
        strips_full as u32,
        DRAW_SHADOW_EDGE_PASS,
        [self_full, strips_full, n_lane, 1, 5, 1, 0, 0],
    )?;

    if c.lw(gp.wrapping_add(GP_FIXUP_LAYER)) != 0 {
        // Fixup pass A: TEST 0x54000, FBA off; draw the textured edge pass once.
        {
            let cursor = c.lw(self_lo.wrapping_add(GM_VIF_CURSOR)) as u32;
            let base = cursor | UNCACHED;
            dma_begin(c, pkt, base);
            flush_vif(c, pkt);
            gif_begin(c, pkt);
            add_reg(c, pkt, 0x54000, 0x47);
            add_reg(c, pkt, 0x0, 0x4a);
            gif_end(c, pkt);
            direct_end(c, pkt);
            let _ = dma_end(c, pkt, self_lo);
        }
        let _ = call_over_strips(
            c,
            strips_full as u32,
            DRAW_SHADOW_EDGE_PASS,
            [self_full, strips_full, n_lane, 0, 1, 1, 0, 0],
        )?;

        // Fixup pass B: TEST 0x50000 only.
        {
            let cursor = c.lw(self_lo.wrapping_add(GM_VIF_CURSOR)) as u32;
            let base = cursor | UNCACHED;
            dma_begin(c, pkt, base);
            flush_vif(c, pkt);
            gif_begin(c, pkt);
            add_reg(c, pkt, 0x50000, 0x47);
            gif_end(c, pkt);
            direct_end(c, pkt);
            let _ = dma_end(c, pkt, self_lo);
        }
    }

    // --- Deferred-draw record. ------------------------------------------------------------------
    let ring = c.lw(self_lo.wrapping_add(GM_DEFER_MAN)) as u32;
    let next_buf = c.lw(self_lo.wrapping_add(GM_VIF_CURSOR)) as u32;
    let count_full = c.lw(ring);
    if (count_full as i64) < RING_LIMIT {
        let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
        let rs8_old = c.lw(rs.wrapping_add(RS_WORD8));
        let port = c.lw(ring.wrapping_add(RING_PORT));
        let rs8 = (rs8_old & 0xffff_ffff_ffff_ffe0) | (port & 0x1f);
        c.sw(rs.wrapping_add(RS_WORD8), rs8);
        let count = c.lw(ring) as u32;
        let key = c.lw(ring.wrapping_add(RING_KEY)) as u32;
        let entry_base = ring.wrapping_add(RING_ENTRIES) | UNCACHED_ALIAS;
        let entry = sx(count.wrapping_shl(7).wrapping_add(entry_base)) as u32;
        c.sw(ring, sx(count.wrapping_add(1)));
        let q0 = rd64_unaligned(c, rs);
        let q1 = rd64_unaligned(c, rs.wrapping_add(8));
        let word = c.lw(rs.wrapping_add(RS_TEX));
        wr64_unaligned(c, entry, q0);
        wr64_unaligned(c, entry.wrapping_add(8), q1);
        c.sw(entry.wrapping_add(RS_TEX), word);
        c.sw(entry.wrapping_add(ENTRY_NEXT), next_buf as u64);
        c.sw(entry.wrapping_add(ENTRY_BUF), start_buf as u64);
        c.sh(entry.wrapping_add(ENTRY_KEY), key as u64);
        c.sh(entry.wrapping_add(ENTRY_FLAG), 0);
    }

    // --- Epilogue: advance cursor, patch and restore the default draw state. --------------------
    let cursor = c.lw(self_lo.wrapping_add(GM_VIF_CURSOR)) as u32;
    let rs0 = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let next = sx(cursor.wrapping_add(0x10));
    c.sw(self_lo.wrapping_add(GM_VIF_CURSOR), next);

    let v = c.lw(rs0.wrapping_add(RS_WORD0)) & 0xffff_ffff_ffff_fc3f;
    c.sw(rs0.wrapping_add(RS_WORD0), v);

    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    let v = c.lw(rs.wrapping_add(RS_WORDC)) & 0xffff_ffff_c000_0000;
    c.sw(rs.wrapping_add(RS_WORDC), v);

    let rs = c.lw(self_lo.wrapping_add(GM_STATE_TOP)) as u32;
    copy_state20(c, default, rs);

    Ok(v)
}

fn a_draw_shadow_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = draw_shadow_volume(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0038_6e78, a_draw_shadow_volume, "PS2GraphicsMan_v89")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3aa0;
    const MAGIC: u32 = 0x5e25_003b;

    /// Private fixture range: `DATA + 0x158_0000 .. DATA + 0x15c_0000`.
    const F: u32 = DATA + 0x158_0000;
    const WIDTH: u32 = F + 0x100;
    const RESULT: u32 = F + 0x200;
    const OBJ: u32 = F + 0x1000;
    const RS: u32 = F + 0x8000;
    const VT: u32 = F + 0x8200;
    const PKT: u32 = F + 0x8400;
    const BUF: u32 = F + 0x1_0000;

    /// The live deferred-draw ring's documented allocation (its layout is 0x69cc8 bytes, larger
    /// than the private window).
    const DEFER_MAN: u32 = 0x0080_95f0;

    fn gated(c: &mut Cpu, prev: &std::sync::atomic::AtomicUsize, generated: fn(&mut Cpu)) -> bool {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(c, prev, generated);
            return true;
        }
        false
    }

    fn fake_update(c: &mut Cpu) {
        if gated(
            c,
            prev_cell(fake_update),
            ssx3_ee::s12::f_0037d968__generated,
        ) {
            return;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0037_d968, ra);
    }

    fn fake_width(c: &mut Cpu) {
        if gated(
            c,
            prev_cell(fake_width),
            ssx3_ee::s13::f_00395330__generated,
        ) {
            return;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0039_5330, ra);
        c.g[V0][0] = c.bus.read64(WIDTH);
    }

    fn fake_mesh(c: &mut Cpu) {
        if gated(c, prev_cell(fake_mesh), ssx3_ee::s12::f_00386d10__generated) {
            return;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0038_6d10, ra);
    }

    fn fake_edge(c: &mut Cpu) {
        if gated(c, prev_cell(fake_edge), ssx3_ee::s12::f_00386dd0__generated) {
            return;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0038_6dd0, ra);
    }

    fn fake_memset(c: &mut Cpu) {
        if gated(
            c,
            prev_cell(fake_memset),
            ssx3_ee::s14::f_003e6448__generated,
        ) {
            return;
        }
        let ptr = c.g[A0][0] as u32;
        let value = c.g[A1][0] as u8;
        let size = c.g[A2][0] as u32;
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x003e_6448, ra);
        for i in 0..size {
            c.bus.write8(ptr.wrapping_add(i), value);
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
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395330),
                fake_width,
                prev_cell(fake_width),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00386D10),
                fake_mesh,
                prev_cell(fake_mesh),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00386DD0),
                fake_edge,
                prev_cell(fake_edge),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_memset,
                prev_cell(fake_memset),
            );
        });
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    const WIDTHS: [u64; 10] = [
        0x0000_0000_0000_0200,
        0x0000_0000_0000_0240,
        0x0000_0000_0000_0000,
        0x0000_0000_0000_0041,
        0xffff_ffff_ffff_ffff,
        0xffff_ffff_ffff_ffc0,
        0xdead_beef_0000_01ff,
        0x0000_0001_0000_0040,
        0x0000_0000_8000_0000,
        0xffff_ffff_8000_0000,
    ];

    const NS: [u64; 6] = [
        0,
        1,
        2,
        0x0000_0000_ffff_ffff,
        0xdead_beef_0000_0003,
        0xffff_ffff_0000_0002,
    ];

    const COUNTS: [u32; 7] = [0, 1, 2, 2599, 2600, 2601, 0x7fff_ffff];

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_6e78, 0);
        elf_image(c);
        c.bus.write32(GATE, MAGIC);
        c.pc = 0x0038_6e78;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(WIDTH, WIDTHS[((seed / 4) % 10) as usize]);

        fill(c, &mut r, OBJ, 0x6c00 / 4);
        fill(c, &mut r, RS, 0x20 / 4);
        fill(c, &mut r, VT, 0x100 / 4);
        fill(c, &mut r, PKT, 0x30 / 4);
        fill(c, &mut r, BUF, 0x2000 / 4);

        let delta = match (seed / 11) % 4 {
            0 => 0i16,
            1 => 8,
            2 => -8i16,
            _ => 0x7ffci16,
        };
        c.bus.write32(OBJ + GM_STATE_TOP, RS);
        c.bus.write32(OBJ + GM_MATRICES_VALID, seed % 2);
        c.bus.write32(OBJ + GM_VTABLE, VT);
        c.bus.write16(VT + VT_SLOT_WIDTH, delta as u16);
        c.bus.write32(VT + VT_SLOT_WIDTH + 4, 0x0039_5330);
        c.bus.write32(OBJ + GM_VIF_CURSOR, BUF);
        c.bus.write32(OBJ + GM_ZBUF_PAGE, r.next_u32());
        c.bus.write32(OBJ + GM_FRAME_PAGE, r.next_u32());
        for k in 0..8 {
            c.bus.write32(OBJ + GM_GUARD_SCALE + 4 * k, r.next_u32());
        }
        for k in 0..4 {
            c.bus.write32(OBJ + GM_TEX_MAP + 4 * k, r.next_u32());
        }
        c.bus.write32(OBJ + GM_DEFER_MAN, DEFER_MAN);

        let count = COUNTS[((seed / 7) % 7) as usize];
        c.bus.write32(DEFER_MAN + RING_COUNT, count);
        c.bus.write32(DEFER_MAN + RING_KEY, r.next_u32());
        c.bus.write32(DEFER_MAN + RING_PORT, r.next_u32());
        if (count as i64) < 2600 {
            let entry = DEFER_MAN
                .wrapping_add(RING_ENTRIES)
                .wrapping_add(count.wrapping_shl(7));
            fill(c, &mut r, entry, 0x20 / 4);
        }

        c.bus.write32(GAME_GP + GP_TEX_INDEX, seed % 4);
        c.bus.write32(GAME_GP + GP_FIXUP_LAYER, (seed / 2) % 2);
        c.bus.write32(GAME_GP + GP_PACKET_SCRATCH, PKT);

        c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | (F + 0x2_0000) as u64;
        c.g[A2][0] = NS[((seed / 5) % 6) as usize];
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
    }

    // --- DrawShadowVolume. ---------------------------------------------------------------------
    // Branches reached: matrices-valid flag set/clear (UpdateViewMatrices call and skip); width
    // whole-lane compare true/false including negative and noncanonical high words; pass-4 FBA
    // register present/absent and fixup passes run/skipped (gp+0x14dc read twice); ring count
    // below 2600 (0..2599, record written) and at/above 2600 (2600, 2601, 0x7fffffff skipped);
    // both guard-vector paths (full and flattened with z=0); both mesh and edge pass argument
    // sets including the optional sixth edge call. Unreached: `UnpackEnd`'s flag-nonzero arm
    // (the flag is set to 0 in every UnpackBegin and never changed) and the negative-size arms
    // of the signed-division clamps (all packet lengths are positive).
    #[test]
    fn draw_shadow_volume_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00386e78__generated(c);
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
        fn new_entry(c: &mut Cpu) {
            a_draw_shadow_volume(c);
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
        fakes::boundary(old_entry, new_entry, 120, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_entry,
            new_entry,
            976,
            61,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }
}
