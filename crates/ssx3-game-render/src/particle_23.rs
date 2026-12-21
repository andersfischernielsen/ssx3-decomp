//! `particle_23` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-23`): the indexed triangle-list renderer (`PS2GraphicsMan_v72`) and
//! the tri-strip packet begin/end pair (`PS2GraphicsMan_BeginTriStrip`,
//! `PS2GraphicsMan_EndTriStrip`).
//!
//! The graphics manager, render state, sprite stream, GS packet buffer and deferred ring stay in
//! guest RAM at their real layouts and offsets (named below). Calls into code that is still
//! register-level (`PS2GraphicsMan_UpdateViewMatrices`, `SprStream_BeginBlock`,
//! `SprStream_EndBlockAligned`) stay by-address calls with whole 64-bit argument lanes and whole
//! 64-bit `v0`s, so the call logs match the generated twins'.
//!
//! Floats: the GS packet vertex projection runs the old VU0 `mula`/`madda`/`madda`/`madd`,
//! `div.xyzw`/`waitq`/`mul.xyzw` order lane by lane on [`VuF32`]; the colour and clip-coordinate
//! scaling/conversion runs through [`FpuF32`] (`mul_s`/`cvt_w_s`) in the old order. The old VU0
//! register leftovers (`VF1`..`VF15`, `ACC`, `Q`) are published through `ps2f::vu0_scratch` at the
//! end of `PS2GraphicsMan_v72`. The packet word packing keeps whole 64-bit shifts/ORs (including
//! the sign-extension high words of the old `mfc1` results) and the old unaligned `ldl`/`ldr` /
//! `sdl`/`sdr` copy pairs through [`Addr`].
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU scratch
//! registers, VU0 MAC/DIV status flags, incidental LO/HI and GPR leftovers, event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an
//! event due; the old event checks stay at the same back edges), stale argument registers for
//! callees that ignore them, and stale lanes of the ring-entry `a1`/`a3` arguments. Kernel
//! services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(PS2GraphicsMan*)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `SprStream_BeginBlock(stream, buf, -1, 0)` (0x0038_f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, pend, 4)` (0x0038_f668).
const SPR_STREAM_END_BLOCK: u32 = 0x0038_f668;

// --- cPS2GraphicsMan / render-state / ring layouts. --------------------------------------------

/// `cPS2GraphicsMan` fields.
const GM_STATE_TOP: u32 = 0x0e84;
const GM_RING: u32 = 0x18f0;
const GM_CURSOR: u32 = 0x5a00;
const GM_PEND_BUF: u32 = 0x5a28;
const GM_PEND: u32 = 0x5a2c;
const GM_VIEW_MATRIX: u32 = 0x6b30;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// `gp`-relative graphics-manager helpers and render-state/tri-strip flags.
const GP_STREAM: u32 = 0x1384;
const GP_TRANSFORM: u32 = 0x2a94;
const GP_STRIP_TEX_FLAG: u32 = 0x1290;

/// Render-state (`top`) fields.
const STATE_F8: u32 = 0x08;
const STATE_FC: u32 = 0x0c;
const STATE_TEX: u32 = 0x10;

/// `sPtRing` fields and entry layout.
const RING_ENTS: u32 = 0x80;
const RING_KEY: u32 = 0x69cc0;
const RING_KEY_FLAGS: u32 = 0x69cc4;
const RING_MAX_ENTRIES: i64 = 2600;
const RING_ENTRY_STRIDE: u32 = 0x80;
const DMA_TAG: u32 = 0x3000_0000;

/// The 4x4 matrix block copied from `D_004FF1A0` into `*gp + 0x2a94`.
const D_004FF1A0: u32 = 0x004f_f1a0;

/// Loop back-edge heads.
const TRI_LIST_LOOP_HEAD: u32 = 0x0037_9e60;
const TRI_LIST_FLAT_LOOP_HEAD: u32 = 0x0037_a060;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` row combination, lane by lane: returns the result
/// and the final ACC (the three-term accumulator left by the last `madd`).
#[allow(unused_assignments)]
fn combine(rows: &[V4; 4], v: V4) -> (V4, V4) {
    let mut out = [VuF32::ZERO; 4];
    let mut acc: [VuF32; 4] = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = rows[0][l] * v[0];
        let a1 = VuF32::madd(a0, rows[1][l], v[1]);
        let a2 = VuF32::madd(a1, rows[2][l], v[2]);
        acc[l] = a2;
        out[l] = VuF32::madd(a2, rows[3][l], v[3]);
    }
    (out, acc)
}

/// `mfc1` of an FPU `cvt_w_s` result: the integer word sign-extended to 64 bits.
fn mfc_int(v: FpuF32) -> u64 {
    sx(v.to_i32() as u32)
}

/// `ldl`/`ldr` unaligned doubleword read.
#[inline]
fn rd64u(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).read_u64_unaligned(c)
}

/// `sdl`/`sdr` unaligned doubleword write.
#[inline]
fn wr64u(c: &mut Cpu, a: u32, v: u64) {
    Addr(a).write_u64_unaligned(c, v);
}

// --- PS2GraphicsMan_v72 (0x00379bd0). ----------------------------------------------------------

/// `void cPS2GraphicsMan_RenderIndexedTriList(PS2GraphicsMan* self, int n, ...)`
/// (0x379bd0): draw an indexed triangle list into the GIF packet at `self->cursor` (textured
/// 24-byte vertex records when the render state's texture id is non-negative, flat 16-byte
/// records otherwise where `n * 3` indices are consumed), then append the render-state snapshot
/// to the deferred ring when fewer than 2600 entries are queued and advance the cursor.
///
/// Returns the whole 64-bit `v0` the old epilogue leaves: `sx(new cursor + 0x10)`.
#[allow(unused_assignments)]
pub fn ps2_graphics_man_v72(
    c: &mut Cpu,
    this: u64,
    n: u64,
    idx_ptr: u64,
    pos_ptr: u64,
    attr_ptr: u64,
    col_ptr: u64,
    vec_ptr: u64,
) -> R<u64> {
    let gfx = this as u32;
    let gp = c.g[GP][0] as u32;

    // 'b_379c4c: reset the two render-state masks, update the view matrices if invalid.
    let top = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    let v0 = (c.lw(top as u32) & 0xffff_ffff_ffff_fc3f) | 0xc0;
    c.sw(top as u32, v0);
    let top = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    let v0 = c.lw((top as u32).wrapping_add(STATE_FC)) & 0xffff_ffff_c000_0000;
    c.sw((top as u32).wrapping_add(STATE_FC), v0);
    if c.lw(gfx.wrapping_add(GM_MATRICES_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }

    // 'b_37a184 / 'b_379fbc: copy D_004FF1A0 into *gp + 0x2a94, then compose the view and
    // projection matrices through the old VU0 row-combination order.
    let t4 = c.lw(gp.wrapping_add(GP_TRANSFORM)) as u32;
    let mut vf = [[VuF32::ZERO; 4]; 16];
    let mut acc = [VuF32::ZERO; 4];

    for i in 0..4u32 {
        vf[(1 + i) as usize] = read_quad(c, D_004FF1A0.wrapping_add(0x10 * i));
    }
    for i in 0..4u32 {
        write_quad(c, t4.wrapping_add(0x10 * i), vf[(1 + i) as usize]);
    }

    let vec_ptr = vec_ptr as u32;
    let vertex0 = [
        VuF32(rd32(c, vec_ptr)),
        VuF32(rd32(c, vec_ptr.wrapping_add(4))),
        VuF32(rd32(c, vec_ptr.wrapping_add(8))),
        VuF32(0x3f80_0000),
    ];
    for i in 0..4u32 {
        vf[(4 + i) as usize] = read_quad(c, t4.wrapping_add(0x10 * i));
    }
    let rows_a = [vf[4], vf[5], vf[6], vf[7]];
    let (out12, acc12) = combine(&rows_a, vertex0);
    vf[8] = vertex0;
    vf[12] = out12;
    acc = acc12;
    write_quad(c, t4.wrapping_add(0x30), vf[12]);

    let view = gfx.wrapping_add(GM_VIEW_MATRIX);
    let mut m2 = [[VuF32::ZERO; 4]; 4];
    for i in 0..4u32 {
        m2[i as usize] = read_quad(c, view.wrapping_add(0x10 * i));
        vf[(4 + i) as usize] = m2[i as usize];
    }
    let mut rows_b = [[VuF32::ZERO; 4]; 4];
    for i in 0..4u32 {
        rows_b[i as usize] = read_quad(c, t4.wrapping_add(0x10 * i));
        vf[(8 + i) as usize] = rows_b[i as usize];
    }
    for k in 0..4usize {
        let (out, a) = combine(&m2, rows_b[k]);
        vf[12 + k] = out;
        acc = a;
    }
    let res = [vf[12], vf[13], vf[14], vf[15]];
    for k in 0..4usize {
        vf[1 + k] = res[k];
    }
    for k in 0..4usize {
        write_quad(c, t4.wrapping_add(0x10 * k as u32), res[k]);
    }

    let this_ptr = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    let t5 = c.lw(gfx.wrapping_add(GM_CURSOR));
    let tex = c.lh((this_ptr as u32).wrapping_add(STATE_TEX));
    let t1_base = (t5 as u32) | DMA_TAG;
    let t1_end: u64;
    let mut q_last: Option<VuF32> = None;
    let idx_ptr = idx_ptr as u32;
    let pos_ptr = pos_ptr as u32;
    let attr_ptr = attr_ptr as u32;
    let col_ptr = col_ptr as u32;
    let v0_end: u64;

    if (tex as i64) < 0 {
        // 'b_37a180: flat 16-byte triangle-list records, 3*n indices.
        let n32 = n as u32;
        let v0 = sx(n32 << 1);
        let a1 = 0x5000_0000u64;
        let t3 = sx((v0 as u32).wrapping_add(n32));
        let a2 = n | 0x8000;
        let v1 = sx((t3 as u32).wrapping_add(3));
        let v0 = 0x1000_0000u64;
        let v1 = v1 | a1;
        let a0 = sx((t3 as u32).wrapping_add(4));
        let mut a1_2 = 0xc800u64;
        a1_2 <<= 47;
        let a0 = a0 | v0;
        let a1_2 = a2 | a1_2;
        let v1 = v1 << 32;
        let v0 = 0x1000_0000u64;
        let v0 = v0 << 32;
        let v0 = v0 | 1;
        let a2_w = 0xeu64;
        let a3_w = 0x4bu64;
        let mut t0_w = 0x0051_0000u64;
        t0_w |= 0x5151;

        c.sd(t1_base as u32, a0);
        let mut t2 = 0u64;
        c.sd(t1_base.wrapping_add(0x18), v1);
        c.sd(t1_base.wrapping_add(0x20), v0);
        c.sd(t1_base.wrapping_add(0x28), a2_w);
        c.sd(t1_base.wrapping_add(0x30), a3_w);
        c.sd(t1_base.wrapping_add(0x40), a1_2);
        c.sd(t1_base.wrapping_add(0x48), t0_w);
        c.sd(t1_base.wrapping_add(0x8), 0);
        c.sd(t1_base.wrapping_add(0x10), 0);
        c.sd(t1_base.wrapping_add(0x38), 0);
        let skip = (t3 as i64) <= 0;
        let mut t1_cur = sx(t1_base.wrapping_add(0x50));
        if !skip {
            let t0_limit = t3;
            let v1_reg = 0x3f80_0000u64;
            let a3_loop = v1_reg << 32;
            loop {
                let idx_addr = sx(idx_ptr.wrapping_add(t2 as u32));
                let v1_idx = c.lbu(idx_addr as u32);
                t2 = sx((t2 as u32).wrapping_add(1));
                let a2_cond = ((t2 as i64) < (t0_limit as i64)) as u64;
                let prod = (v1_idx as i32 as i64) * 0xc_i64;
                let a0 = sx(prod as u32);
                let v1_shift = sx((v1_idx as u32) << 4);
                let v1_col = sx(col_ptr.wrapping_add(v1_shift as u32));
                let v0_pos = sx((a0 as u32).wrapping_add(pos_ptr));
                let vertex = [
                    VuF32(rd32(c, v0_pos as u32)),
                    VuF32(rd32(c, v0_pos as u32 + 4)),
                    VuF32(rd32(c, v0_pos as u32 + 8)),
                    VuF32(0x3f80_0000),
                ];
                vf[8] = vertex;
                for k in 0..4u32 {
                    vf[(4 + k) as usize] = read_quad(c, t4.wrapping_add(0x10 * k));
                }
                let rows = [vf[4], vf[5], vf[6], vf[7]];
                let (xf, a) = combine(&rows, vertex);
                acc = a;
                vf[12] = xf;
                let wbits = xf[3].0;
                let g2_1 = (xf[2].0 as u64) | ((xf[3].0 as u64) << 32);
                vf[3] = [
                    VuF32(wbits),
                    VuF32((sx(wbits) >> 32) as u32),
                    VuF32(g2_1 as u32),
                    VuF32((g2_1 >> 32) as u32),
                ];
                let q = VuF32::div(VuF32::ONE, VuF32(wbits));
                q_last = Some(q);
                vf[4] = xf;
                vf[5] = [xf[0] * q, xf[1] * q, xf[2] * q, xf[3] * q];
                let proj = vf[5];

                let f3 = FpuF32(rd32(c, v1_col as u32 + 8));
                let f1 = FpuF32(rd32(c, v1_col as u32));
                let f0 = FpuF32(rd32(c, v1_col as u32 + 0xc));
                let f6 = f3.to_i32();
                let f2 = FpuF32(rd32(c, v1_col as u32 + 4));
                let f1s = f1 * FpuF32(0x3f00_0000);
                let g_v0 = sx(f6 as u32);
                let g_v1 = sx(f0.to_i32() as u32);
                let g_a1 = sx(f2.to_i32() as u32);
                let g_a0 = sx(f1s.to_i32() as u32);
                let mut packed = g_v0 << 8;
                packed |= g_a1;
                let v1s = g_v1 << 16;
                packed |= v1s;
                let a0s = g_a0 << 24;
                packed |= a0s;
                packed |= a3_loop;
                c.sd(t1_cur as u32, packed);

                let py = mfc_int(FpuF32(proj[1].0));
                let px = mfc_int(FpuF32(proj[0].0));
                let pz = mfc_int(FpuF32(proj[2].0));
                let mut v0_proj = py << 16;
                v0_proj |= px;
                let v1_proj = pz << 32;
                v0_proj |= v1_proj;
                c.sd(t1_cur as u32 + 8, v0_proj);

                let cont = a2_cond != 0;
                t1_cur = sx((t1_cur as u32).wrapping_add(0x10));
                if cont {
                    if event_due(c) {
                        deliver_event_here(c, TRI_LIST_FLAT_LOOP_HEAD);
                    }
                } else {
                    break;
                }
            }
        }
        v0_end = 0x0fff_0000;
        t1_end = t1_cur;
    } else {
        // 'b_379fa8: textured 24-byte records, n indices.
        let n32 = n as u32;
        let v0 = sx(n32 << 3);
        let a2_parity = n & 1;
        let v0 = sx((v0 as u32).wrapping_add(n32));
        let t0_const = 0x5000_0000u64;
        let v1 = sx((v0 as u32) >> 31);
        let a3_const = 0x1000_0000u64;
        let v0 = sx((v0 as u32).wrapping_add(v1 as u32));
        let a0_hdr = n | 0x8000;
        let v0 = sx((((v0 as u32) as i32) >> 1) as u32);
        let a1_hdr = 0x9400u64 << 48;
        let v0 = sx((v0 as u32).wrapping_add(a2_parity as u32));
        let a1_hdr = a0_hdr | a1_hdr;
        let v1_q = sx((v0 as u32).wrapping_add(3));
        let a0_q = 0x1000_0000u64;
        let a0_q = a0_q << 32;
        let a0_q = a0_q | 1;
        let v0 = sx((v0 as u32).wrapping_add(4));
        let v1_q = v1_q | t0_const;
        let v0 = v0 | a3_const;
        let v1_q = v1_q << 32;
        let a2_q = 0xeu64;
        let a3_q = 0x5bu64;
        let mut t0_w = 5u64;
        t0_w = t0_w << 16;
        t0_w |= 0x1251;
        t0_w = t0_w << 16;
        t0_w |= 0x2512;

        c.sd(t1_base as u32, v0);
        c.sd(t1_base.wrapping_add(0x18), v1_q);
        c.sd(t1_base.wrapping_add(0x20), a0_q);
        c.sd(t1_base.wrapping_add(0x28), a2_q);
        c.sd(t1_base.wrapping_add(0x30), a3_q);
        c.sd(t1_base.wrapping_add(0x40), a1_hdr);
        c.sd(t1_base.wrapping_add(0x48), t0_w);
        c.sd(t1_base.wrapping_add(0x8), 0);
        c.sd(t1_base.wrapping_add(0x10), 0);
        c.sd(t1_base.wrapping_add(0x38), 0);
        let t3_odd = n & 1;
        let skip = (n as i64) <= 0;
        let mut t1_cur = sx(t1_base.wrapping_add(0x50));
        if !skip {
            let mut v1_reg = 0x3f80_0000u64;
            let a3_loop = v1_reg << 32;
            let t0_limit = 0xcu64;
            let mut t2 = 0u64;
            loop {
                let idx_addr = sx(idx_ptr.wrapping_add(t2 as u32));
                let a0_idx = c.lbu(idx_addr as u32);
                t2 = sx((t2 as u32).wrapping_add(1));
                let a2_cond = ((t2 as i64) < (n as i64)) as u64;
                let prod = (a0_idx as i32 as i64) * (t0_limit as i32 as i64);
                v1_reg = sx(prod as u32);
                let a1_off = sx((a0_idx as u32) << 3);
                let a1_ptr = sx(attr_ptr.wrapping_add(a1_off as u32));
                let a0_off = sx((a0_idx as u32) << 4);
                let a0_ptr = sx(col_ptr.wrapping_add(a0_off as u32));
                let v0_pos = sx((v1_reg as u32).wrapping_add(pos_ptr));
                let vertex = [
                    VuF32(rd32(c, v0_pos as u32)),
                    VuF32(rd32(c, v0_pos as u32 + 4)),
                    VuF32(rd32(c, v0_pos as u32 + 8)),
                    VuF32(0x3f80_0000),
                ];
                vf[8] = vertex;
                for k in 0..4u32 {
                    vf[(4 + k) as usize] = read_quad(c, t4.wrapping_add(0x10 * k));
                }
                let rows = [vf[4], vf[5], vf[6], vf[7]];
                let (xf, a) = combine(&rows, vertex);
                acc = a;
                vf[12] = xf;
                let wbits = xf[3].0;
                let v1_pair_hi = c.g[V1][1];
                vf[3] = [
                    VuF32(wbits),
                    VuF32((sx(wbits) >> 32) as u32),
                    VuF32(v1_pair_hi as u32),
                    VuF32((v1_pair_hi >> 32) as u32),
                ];
                let q = VuF32::div(VuF32::ONE, VuF32(wbits));
                q_last = Some(q);
                vf[4] = xf;
                vf[5] = [xf[0] * q, xf[1] * q, xf[2] * q, xf[3] * q];
                let proj = vf[5];

                let v0_attr = c.lw(a1_ptr as u32 + 4);
                let v1_attr = c.lw(a1_ptr as u32);
                let attr_q = v1_attr | (v0_attr << 32);
                c.sd(t1_cur as u32, attr_q);

                let half = FpuF32(0x3f00_0000);
                let c1 = FpuF32(rd32(c, a0_ptr as u32 + 8)) * half;
                let c2 = FpuF32(rd32(c, a0_ptr as u32 + 0xc)) * half;
                let c0 = FpuF32(rd32(c, a0_ptr as u32 + 4)) * half;
                let c3 = FpuF32(rd32(c, a0_ptr as u32)) * half;
                let g_v0 = mfc_int(c1);
                let g_a1 = mfc_int(c0);
                let g_v1 = mfc_int(c2);
                let g_a0 = mfc_int(c3);
                let mut packed = g_v0 << 8;
                packed |= g_a1;
                let v1s = g_v1 << 16;
                packed |= v1s;
                let a0s = g_a0 << 24;
                packed |= a0s;
                packed |= a3_loop;
                c.sd(t1_cur as u32 + 8, packed);

                let py = mfc_int(FpuF32(proj[1].0));
                let px = mfc_int(FpuF32(proj[0].0));
                let pz = mfc_int(FpuF32(proj[2].0));
                let mut v0_proj = py << 16;
                v0_proj |= px;
                let v1_proj = pz << 32;
                v0_proj |= v1_proj;
                c.sd(t1_cur as u32 + 0x10, v0_proj);

                let cont = a2_cond != 0;
                t1_cur = sx((t1_cur as u32).wrapping_add(0x18));
                if cont {
                    if event_due(c) {
                        deliver_event_here(c, TRI_LIST_LOOP_HEAD);
                    }
                } else {
                    break;
                }
            }
        }
        v0_end = 0x0fff_0000;
        if t3_odd != 0 {
            c.sd(t1_cur as u32, 0);
            t1_cur = sx((t1_cur as u32).wrapping_add(8));
        }
        t1_end = t1_cur;
    }

    // 'b_37a228: store the masked end pointer, then queue the render-state ring entry.
    let mask = v0_end | 0xffff;
    let ring = c.lw(gfx.wrapping_add(GM_RING));
    let top = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    let t1_masked = t1_end & mask;
    c.sw(gfx.wrapping_add(GM_CURSOR), t1_masked);
    let count = c.lw(ring as u32);
    if (count as i64) < RING_MAX_ENTRIES {
        let a0 = c.lw((top as u32).wrapping_add(STATE_F8));
        let a0 = a0 & 0xffff_ffff_ffff_ffe0;
        let v0 = c.lw((ring as u32).wrapping_add(RING_KEY_FLAGS));
        let a2 = sx((ring as u32).wrapping_add(RING_ENTS));
        let v0 = v0 & 0x1f;
        let a2 = a2 | DMA_TAG as u64;
        let a0 = a0 | v0;
        c.sw((top as u32).wrapping_add(STATE_F8), a0);
        let v1 = c.lw(ring as u32);
        let key = c.lw((ring as u32).wrapping_add(RING_KEY));
        let v0 = sx((v1 as u32).wrapping_mul(RING_ENTRY_STRIDE));
        let v1 = sx((v1 as u32).wrapping_add(1));
        let v0 = sx((v0 as u32).wrapping_add(a2 as u32));
        c.sw(ring as u32, v1);
        let q0 = rd64u(c, top as u32);
        let q1 = rd64u(c, (top as u32).wrapping_add(8));
        let top_w = c.lw((top as u32).wrapping_add(0x10));
        let ent = v0 as u32;
        wr64u(c, ent, q0);
        wr64u(c, ent.wrapping_add(8), q1);
        c.sw(ent.wrapping_add(0x10), top_w);
        c.sw(ent.wrapping_add(0x14), t5);
        c.sw(ent.wrapping_add(0x18), t1_masked);
        c.sh(ent.wrapping_add(0x1c), key);
        c.sh(ent.wrapping_add(0x1e), 0);
    }

    let new_cursor = sx((c.lw(gfx.wrapping_add(GM_CURSOR)) as u32).wrapping_add(0x10));
    c.sw(gfx.wrapping_add(GM_CURSOR), new_cursor);
    for reg in 1..=15usize {
        vu0_scratch::set_vf(c, reg, 0b1111, as_vec4(vf[reg]));
    }
    vu0_scratch::set_acc(c, 0b1111, as_vec4(acc));
    if let Some(q) = q_last {
        vu0_scratch::set_q(c, q);
    }
    Ok(new_cursor)
}

// --- PS2GraphicsMan_BeginTriStrip (0x0037a260). ------------------------------------------------

/// `void cPS2GraphicsMan_BeginTriStrip(PS2GraphicsMan* self, int n)` (0x37a260): clear the
/// strip flag and render-state masks, update the view matrices when invalid, write the
/// tri-strip packet header into the block opened by `SprStream_BeginBlock`, and reserve the
/// vertex area. Returns the whole 64-bit `v0` the old epilogue leaves: the vertex pointer.
pub fn ps2_graphics_man_begin_tri_strip(c: &mut Cpu, this: u64, n: u64) -> R<u64> {
    let gfx = this as u32;
    let gp = c.g[GP][0] as u32;
    let flag_zero = c.lw(gp.wrapping_add(GP_STRIP_TEX_FLAG)) == 0;
    let s3 = if flag_zero {
        0x12b8u32 >> 3
    } else {
        0x12b0u32 >> 3
    };
    // clear the strip flag and the two render-state masks
    let a1 = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    c.sw(gp.wrapping_add(GP_STRIP_TEX_FLAG), 0);
    let v0 = (c.lw(a1 as u32) & 0xffff_ffff_ffff_fc3f) | 0xc0;
    c.sw(a1 as u32, v0);
    let a0 = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    let v0 = c.lw((a0 as u32).wrapping_add(STATE_FC)) & 0xffff_ffff_c000_0000;
    c.sw((a0 as u32).wrapping_add(STATE_FC), v0);
    if c.lw(gfx.wrapping_add(GM_MATRICES_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let top = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    let tex = c.lh((top as u32).wrapping_add(STATE_TEX));
    let (s2, s4) = if (tex as i64) < 0 {
        (0x4cu64, 0x41fu64)
    } else {
        (0x5cu64, 0x412u64)
    };

    let buf = c.lw(gfx.wrapping_add(GM_CURSOR));
    c.sw(gfx.wrapping_add(GM_PEND_BUF), buf);
    let stream = c.lw(gp.wrapping_add(GP_STREAM));
    let block = call_full(
        c,
        SPR_STREAM_BEGIN_BLOCK,
        [stream, buf, u64::MAX, 0, 0, 0, 0, 0],
    )?;

    let n32 = n as u32;
    let a0 = sx(n32 << 1);
    let a0 = sx((a0 as u32).wrapping_add(n32));
    c.sw(gfx.wrapping_add(GM_PEND), block);
    let v1 = sx((a0 as u32).wrapping_add(4)) | 0x1000_0000;
    let a0_2 = sx((a0 as u32).wrapping_add(2));
    c.sd(block as u32, v1);
    let a0_sh = sx((a0_2 as u32) << 16);
    let prod = (n32 as i32 as i64) * 3;
    let t0 = prod as u64;
    let a0_or = 0x6c00_0000u64 | 0x8000;
    let a0_hdr = a0_sh | a0_or;
    let a1 = s2 << 47;
    let v1p = c.lw(gfx.wrapping_add(GM_PEND));
    c.sd(v1p as u32 + 8, 0);
    let v0_bit = 0x8000u64 << 31;
    let v1_n = n | 0x8000;
    let a1 = a1 | v0_bit;
    let a1 = v1_n | a1;
    let v0_bit2 = 0xc000u64 << 46;
    let a1 = a1 | v0_bit2;
    let v0_16 = c.lw(gfx.wrapping_add(GM_PEND));
    c.sd(v0_16 as u32 + 0x10, 0);
    let a0_hi = a0_hdr << 32;
    let v0_18 = c.lw(gfx.wrapping_add(GM_PEND));
    let a2 = sx((n32 as i32).wrapping_mul(0x30) as u32);
    let a3 = (s3 | 0x1400_0000) as u64;
    c.sd(v0_18 as u32 + 0x18, a0_hi);
    let a3 = a3 << 32;
    let v0_20 = c.lw(gfx.wrapping_add(GM_PEND));
    c.sd(v0_20 as u32 + 0x20, a1);
    let v1_28 = c.lw(gfx.wrapping_add(GM_PEND));
    c.sd(v1_28 as u32 + 0x28, s4);
    let v0_30 = c.lw(gfx.wrapping_add(GM_PEND));
    c.sd(v0_30 as u32 + 0x30, t0);
    let v1_38 = c.lw(gfx.wrapping_add(GM_PEND));
    c.sd(v1_38 as u32 + 0x38, 0);
    let v0_40 = c.lw(gfx.wrapping_add(GM_PEND));
    let verts = sx((v0_40 as u32).wrapping_add(0x40));
    let a2_new = sx((verts as u32).wrapping_add(a2 as u32));
    c.sw(gfx.wrapping_add(GM_PEND), a2_new);
    c.sd(a2_new as u32, 0);
    let a0_8 = c.lw(gfx.wrapping_add(GM_PEND));
    c.sd(a0_8 as u32 + 8, a3);
    let v1_10 = c.lw(gfx.wrapping_add(GM_PEND));
    let v1_10 = sx((v1_10 as u32).wrapping_add(0x10));
    c.sw(gfx.wrapping_add(GM_PEND), v1_10);
    Ok(verts)
}

// --- PS2GraphicsMan_EndTriStrip (0x0037a430). --------------------------------------------------

/// `void cPS2GraphicsMan_EndTriStrip(PS2GraphicsMan* self)` (0x37a430): close the tri-strip
/// block through `SprStream_EndBlockAligned`, queue the render-state snapshot in the deferred
/// ring when fewer than 2600 entries are queued, clear the render-state masks and retire the
/// cursors. Returns the whole 64-bit `v0` the old epilogue leaves (`*top & 0xc0000000`).
pub fn ps2_graphics_man_end_tri_strip(c: &mut Cpu, this: u64) -> R<u64> {
    let gfx = this as u32;
    let gp = c.g[GP][0] as u32;

    let stream = c.lw(gp.wrapping_add(GP_STREAM));
    let pend = c.lw(gfx.wrapping_add(GM_PEND));
    let next = call_full(c, SPR_STREAM_END_BLOCK, [stream, pend, 4, 0, 0, 0, 0, 0])?;

    let ring = c.lw(gfx.wrapping_add(GM_RING));
    c.sw(gfx.wrapping_add(GM_CURSOR), next);
    let pend_buf = c.lw(gfx.wrapping_add(GM_PEND_BUF));
    let count = c.lw(ring as u32);
    let top = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    if (count as i64) < RING_MAX_ENTRIES {
        let a0 = c.lw((top as u32).wrapping_add(STATE_F8));
        let a0 = a0 & 0xffff_ffff_ffff_ffe0;
        let v0 = c.lw((ring as u32).wrapping_add(RING_KEY_FLAGS));
        let a2 = sx((ring as u32).wrapping_add(RING_ENTS));
        let v0 = v0 & 0x1f;
        let a2 = a2 | DMA_TAG as u64;
        let a0 = a0 | v0;
        c.sw((top as u32).wrapping_add(STATE_F8), a0);
        let v1 = c.lw(ring as u32);
        let key = c.lw((ring as u32).wrapping_add(RING_KEY));
        let v0 = sx((v1 as u32).wrapping_mul(RING_ENTRY_STRIDE));
        let v1 = sx((v1 as u32).wrapping_add(1));
        let v0 = sx((v0 as u32).wrapping_add(a2 as u32));
        c.sw(ring as u32, v1);
        let q0 = rd64u(c, top as u32);
        let q1 = rd64u(c, (top as u32).wrapping_add(8));
        let top_w = c.lw((top as u32).wrapping_add(0x10));
        let ent = v0 as u32;
        wr64u(c, ent, q0);
        wr64u(c, ent.wrapping_add(8), q1);
        c.sw(ent.wrapping_add(0x10), top_w);
        c.sw(ent.wrapping_add(0x14), pend_buf);
        c.sw(ent.wrapping_add(0x18), next);
        c.sh(ent.wrapping_add(0x1c), key);
        c.sh(ent.wrapping_add(0x1e), 0);
    }

    let cursor = c.lw(gfx.wrapping_add(GM_CURSOR));
    let top_tail = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    let cursor = sx((cursor as u32).wrapping_add(0x10));
    c.sw(gfx.wrapping_add(GM_CURSOR), cursor);
    let v0 = c.lw(top_tail as u32) & 0xffff_ffff_ffff_fc3f;
    c.sw(top_tail as u32, v0);
    let top2 = c.lw(gfx.wrapping_add(GM_STATE_TOP));
    let v0 = c.lw((top2 as u32).wrapping_add(STATE_FC)) & 0xffff_ffff_c000_0000;
    c.sw((top2 as u32).wrapping_add(STATE_FC), v0);
    c.sw(gfx.wrapping_add(GM_PEND), 0);
    c.sw(gfx.wrapping_add(GM_PEND_BUF), 0);
    Ok(v0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_v72(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v72(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_begin_tri_strip(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_begin_tri_strip(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_end_tri_strip(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_end_tri_strip(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0037_9bd0, a_ps2_graphics_man_v72, "PS2GraphicsMan_v72"),
    (
        0x0037_a260,
        a_ps2_graphics_man_begin_tri_strip,
        "PS2GraphicsMan_BeginTriStrip",
    ),
    (
        0x0037_a430,
        a_ps2_graphics_man_end_tri_strip,
        "PS2GraphicsMan_EndTriStrip",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_23`).
    const GATE: u32 = DATA + 0x3a00;
    const MAGIC: u32 = 0x5e25_0031;

    // This module's private fixture range: `DATA + 0x130_0000 .. DATA + 0x134_0000`. The ring's
    // key/flag words at +0x69cc0 extend past the nominal 0x40000-byte window because the ring
    // layout is 0x69cc8 bytes.
    const F: u32 = DATA + 0x130_0000;
    const RESULT: u32 = F;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        r
    }

    fn fake_update_view_matrices(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view_matrices),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        fakes::fake_call(c, UPDATE_VIEW_MATRICES);
    }

    fn fake_spr_stream_begin_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_stream_begin_block),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        fakes::fake_call(c, SPR_STREAM_BEGIN_BLOCK);
    }

    fn fake_spr_stream_end_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_stream_end_block),
                ssx3_ee::s12::f_0038f668__generated,
            );
        }
        fakes::fake_call(c, SPR_STREAM_END_BLOCK);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view_matrices,
                prev_cell(fake_update_view_matrices),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
                fake_spr_stream_begin_block,
                prev_cell(fake_spr_stream_begin_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F668),
                fake_spr_stream_end_block,
                prev_cell(fake_spr_stream_end_block),
            );
        });
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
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

    // --- PS2GraphicsMan_v72. ------------------------------------------------------------------

    const V72_GFX: u32 = F + 0x1000;
    const V72_TOP: u32 = F + 0x2000;
    const V72_RING: u32 = F + 0x4000;
    const V72_T4: u32 = F + 0x10000;
    const V72_VEC: u32 = F + 0x20000;
    const V72_POS: u32 = F + 0x30000;
    const V72_ATTR: u32 = F + 0x34000;
    const V72_COL: u32 = F + 0x38000;
    const V72_IDX: u32 = F + 0x3c000;
    const V72_PKT: u32 = F + 0x8000;
    const ENTRY_V72: u32 = 0x0037_9bd0;

    /// Branches reached over the 80 seeds: textured (24-byte records) and flat (16-byte records,
    /// 3*n indices) paths, n = 0..4, odd/even n (textured 8-byte pad tail), negative and
    /// high-bit `n` (signed 64-bit loop/test decisions and full 64-bit packet header lanes),
    /// matrix-valid flag clear (calls `PS2GraphicsMan_UpdateViewMatrices`) and set, deferred ring
    /// count below (appends a ring entry, writing the snapshot and key/flag words) and at/above
    /// 2600 (skips it), high 32 bits in the `self` argument forwarded whole to the matrix call,
    /// and edge/normal float matrices and vertex data covering the VU/Fpu math. The old loop
    /// event back-edges are never due at 60 Hz.
    #[test]
    fn ps2_graphics_man_v72_boundary() {
        install_fakes();
        fakes::boundary(old_v72, new_v72, 80, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_V72);
            let n = (seed % 5) as u32;
            let tex_neg = ((seed / 5) % 2) == 1;
            let have_view = ((seed / 10) % 2) == 1;
            let ring_full = ((seed / 20) % 2) == 1;

            c.bus.write32(GAME_GP + GP_TRANSFORM, V72_T4);
            c.bus.write32(V72_GFX + GM_STATE_TOP, V72_TOP);
            let pkt_off = 0x10 * (seed % 4);
            c.bus.write32(V72_GFX + GM_CURSOR, V72_PKT + pkt_off);
            c.bus.write32(V72_GFX + GM_RING, V72_RING);
            c.bus.write32(V72_GFX + GM_MATRICES_VALID, have_view as u32);
            fill(c, &mut r, V72_TOP, 0x20 / 4);
            c.bus
                .write16(V72_TOP + STATE_TEX, if tex_neg { 0x8001 } else { 0x0001 });
            for i in 0..16u32 {
                let v = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                c.bus.write32(D_004FF1A0 + 4 * i, v);
            }
            for i in 0..16u32 {
                let v = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                c.bus.write32(V72_GFX + GM_VIEW_MATRIX + 4 * i, v);
            }
            fill(c, &mut r, V72_T4, 0x40 / 4);
            for i in 0..3u32 {
                let v = if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                c.bus.write32(V72_VEC + 4 * i, v);
            }
            fill(c, &mut r, V72_POS, 0x100 / 4);
            fill(c, &mut r, V72_ATTR, 0x100 / 4);
            fill(c, &mut r, V72_COL, 0x100 / 4);
            for i in 0..0x100u32 {
                c.bus.write8(V72_IDX + i, (r.next_u32() % 8) as u8);
            }
            let count = if ring_full {
                2600 + (seed % 100) as u32
            } else {
                r.next_u32() % 4
            };
            c.bus.write32(V72_RING, count);
            for i in 0..4u32 {
                c.bus.write32(V72_RING + RING_KEY + 4 * i, r.next_u32());
            }
            if !ring_full {
                let ent = V72_RING + RING_ENTS + count * RING_ENTRY_STRIDE;
                fill(c, &mut r, ent, 0x40 / 4);
            }

            let n_full = if tex_neg && seed % 7 == 3 {
                0x1234_5678_0000_0000u64 | n as u64
            } else if seed % 7 == 0 {
                0x8000_0000_0000_0000u64 | high_bits(&mut r, seed) | n as u64
            } else if seed % 7 == 3 {
                0xdead_beef_0000_0000u64 | n as u64
            } else {
                n as u64
            };
            let ptr_hi = |r: &mut Rng, seed: u32, a: u32| -> u64 {
                if seed % 5 == 0 {
                    high_bits(r, seed) | a as u64
                } else {
                    a as u64
                }
            };
            c.g[A0][0] = if seed % 5 == 1 {
                high_bits(&mut r, seed) | V72_GFX as u64
            } else if seed % 5 == 2 {
                0xdead_beef_0000_0000u64 | V72_GFX as u64
            } else {
                V72_GFX as u64
            };
            c.g[A1][0] = n_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = ptr_hi(&mut r, seed, V72_IDX);
            c.g[T0][0] = ptr_hi(&mut r, seed + 1, V72_POS);
            c.g[T1][0] = ptr_hi(&mut r, seed + 2, V72_ATTR);
            c.g[T2][0] = ptr_hi(&mut r, seed + 3, V72_COL);
            c.g[T3][0] = ptr_hi(&mut r, seed + 4, V72_VEC);
        });
    }

    // --- PS2GraphicsMan_BeginTriStrip. --------------------------------------------------------

    const BEGIN_GFX: u32 = F + 0x1000;
    const BEGIN_TOP: u32 = F + 0x2000;
    const BEGIN_STREAM: u32 = F + 0x30000;
    const BEGIN_PKT: u32 = F + 0x8000;
    const ENTRY_BEGIN: u32 = 0x0037_a260;

    /// Branches reached over the 40 seeds: the strip/texture flag at `gp+0x1290` zero (0x12b8
    /// header lane) and nonzero (0x12b0), the render-state texture halfword negative (0x4c/0x41f)
    /// and non-negative (0x5c/0x412), the view-matrix flag clear (calls
    /// `PS2GraphicsMan_UpdateViewMatrices`) and set, n = 0..4 with whole 64-bit high-bit
    /// variations (header lanes, signed product, reserved vertex count), and the
    /// `SprStream_BeginBlock` call with whole `a0`..`a2`. Kernel services: none.
    #[test]
    fn ps2_graphics_man_begin_tri_strip_boundary() {
        install_fakes();
        fakes::boundary(old_begin, new_begin, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_BEGIN);
            let flag_zero = seed % 2 == 0;
            let tex_neg = (seed / 2) % 2 == 1;
            let have_view = (seed / 4) % 2 == 1;
            let n = (seed / 8) % 5;
            c.bus.write32(
                GAME_GP + GP_STRIP_TEX_FLAG,
                if flag_zero { 0 } else { 0x55 },
            );
            c.bus.write32(GAME_GP + GP_STREAM, BEGIN_STREAM);
            c.bus.write32(BEGIN_GFX + GM_STATE_TOP, BEGIN_TOP);
            c.bus
                .write32(BEGIN_GFX + GM_CURSOR, BEGIN_PKT + 0x10 * (seed % 4));
            c.bus
                .write32(BEGIN_GFX + GM_MATRICES_VALID, have_view as u32);
            fill(c, &mut r, BEGIN_TOP, 0x20 / 4);
            c.bus
                .write16(BEGIN_TOP + STATE_TEX, if tex_neg { 0x8001 } else { 0x0001 });
            let n_full = if seed % 8 == 7 {
                high_bits(&mut r, seed) | n as u64
            } else if seed % 8 == 6 {
                0xdead_beef_0000_0000u64 | n as u64
            } else {
                n as u64
            };
            c.g[A0][0] = if seed % 4 == 1 {
                high_bits(&mut r, seed) | BEGIN_GFX as u64
            } else if seed % 4 == 2 {
                0xdead_beef_0000_0000u64 | BEGIN_GFX as u64
            } else {
                BEGIN_GFX as u64
            };
            c.g[A1][0] = n_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2GraphicsMan_EndTriStrip. ----------------------------------------------------------

    const END_GFX: u32 = F + 0x1000;
    const END_TOP: u32 = F + 0x2000;
    const END_RING: u32 = F + 0x4000;
    const END_STREAM: u32 = F + 0x30000;
    const END_PEND: u32 = F + 0x8000;
    const ENTRY_END: u32 = 0x0037_a430;

    /// Branches reached over the 40 seeds: ring count below 2600 (appends the snapshot, key and
    /// flag fields with the unaligned doubleword copy pair) and at/above 2600 (skips it), the
    /// `SprStream_EndBlockAligned` call with `a2 = 4`, and the final cursor/mask stores. Kernel
    /// services: none.
    #[test]
    fn ps2_graphics_man_end_tri_strip_boundary() {
        install_fakes();
        fakes::boundary(old_end, new_end, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_END);
            let ring_full = seed % 2 == 1;
            let count = if ring_full {
                2600 + (seed % 100) as u32
            } else {
                (seed / 2) % 4
            };
            c.bus.write32(GAME_GP + GP_STREAM, END_STREAM);
            c.bus.write32(END_GFX + GM_PEND, END_PEND);
            c.bus.write32(END_GFX + GM_PEND_BUF, r.next_u32());
            c.bus.write32(END_GFX + GM_RING, END_RING);
            c.bus.write32(END_GFX + GM_STATE_TOP, END_TOP);
            c.bus.write32(END_GFX + GM_CURSOR, END_PEND + 0x100);
            fill(c, &mut r, END_TOP, 0x20 / 4);
            c.bus.write32(END_RING, count);
            for i in 0..4u32 {
                c.bus.write32(END_RING + RING_KEY + 4 * i, r.next_u32());
            }
            if !ring_full {
                let ent = END_RING + RING_ENTS + count * RING_ENTRY_STRIDE;
                fill(c, &mut r, ent, 0x40 / 4);
            }
            c.g[A0][0] = if seed % 3 == 0 {
                high_bits(&mut r, seed) | END_GFX as u64
            } else {
                END_GFX as u64
            };
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair!(
        old_v72,
        new_v72,
        ssx3_ee::s12::f_00379bd0__generated,
        a_ps2_graphics_man_v72
    );
    pair!(
        old_begin,
        new_begin,
        ssx3_ee::s12::f_0037a260__generated,
        a_ps2_graphics_man_begin_tri_strip
    );
    pair!(
        old_end,
        new_end,
        ssx3_ee::s12::f_0037a430__generated,
        a_ps2_graphics_man_end_tri_strip
    );
}
