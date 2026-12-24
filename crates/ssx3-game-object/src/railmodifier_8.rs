//! `railmodifier_8` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-8`): `DeferMan_EmitMaterialSetup` (0x00364cd0), which appends the
//! VIF/DMA setup for render pass `pass` of shader `type` to the packet cursor at `*ppVif`.
//!
//! The defer manager stays in guest RAM at its real layout: `curCamera` at `+0x69cc0` and the
//! `sDmCamera` records from `+0x69cd0` (stride `0x180`; world `+0`, views[0] proj/view/a/b at
//! `+0x40`/`+0x80`/`+0xc0`/`+0xd0`, views[1] at `+0xe0`/`+0x120`/`+0x160`/`+0x170`). The jump
//! table, the clip matrix and the `gp`-relative globals (`D_004A4248`, `D_004A5990`) are read at
//! their original points through named offsets; the three `.lit4` reciprocals (`gp-0x28a8`..`-0x28a0`)
//! are embedded at their real bit patterns with PS2 FPU semantics. The case-6 matrix product uses
//! the old VU0 `mula`/`madda`/`madda`/`madd` order through [`VuF32`] and publishes the VU0 registers
//! the old body left (VF1..VF15 and ACC). The camera z scaling uses FPU `mul_s` order through
//! [`FpuF32`]. The quad copies keep their original read-then-write order, and the four-quad view
//! copies keep their event back-edge heads. `*ppVif` and the old final `v0` (the final cursor)
//! are preserved.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU scratch
//! registers, VU0 MAC/status flags, stale argument registers, and event delivery on the one-quad
//! copies (their back-edge is never taken). Kernel services: none. No function is held out of
//! `TYPED`.

use crate::abi::{arg64, ret, set_ret};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, Cpu};
use ssx3_ee_rt::funcs::GuestFn;

type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest layouts and globals. ----------------------------------------------------------------

/// `sDeferMan` camera selector and camera records.
const CUR_CAMERA: u32 = 0x0006_9cc0;
const CAMERAS: u32 = 0x0006_9cd0;
const CAMERA_STRIDE: u32 = 0x180;

/// `sDmCamera` offsets.
const CAM_WORLD: u32 = 0x000;
const CAM_VIEW0_PROJ: u32 = 0x040;
const CAM_VIEW0_VIEW: u32 = 0x080;
const CAM_VIEW0_A: u32 = 0x0c0;
const CAM_VIEW0_B: u32 = 0x0d0;
const CAM_VIEW1_PROJ: u32 = 0x0e0;
const CAM_VIEW1_VIEW: u32 = 0x120;
const CAM_VIEW1_A: u32 = 0x160;
const CAM_VIEW1_B: u32 = 0x170;
const PROJ_ROW1_Y: u32 = 0x14;

/// `gp`-relative globals.
const GP_TEX_REF: u32 = 0x1158; // D_004A4248
const GP_CLIP_READY: u32 = 0x28a0; // D_004A5990

/// The clip-space matrix `D_004FFB80` written on first use.
const CLIP_MATRIX: u32 = 0x004f_fb80;

// --- DMA/VIF packet constants. -----------------------------------------------------------------

const D_0042E590: u32 = 0x0042_e590;
const D_0044B080: u32 = 0x0044_b080;
const D_00430A80: u32 = 0x0043_0a80;
const D_00435BD0: u32 = 0x0043_5bd0;
const D_0044B140: u32 = 0x0044_b140;
const D_00439A40: u32 = 0x0043_9a40;
const D_0043B3F0: u32 = 0x0043_b3f0;
const D_00434990: u32 = 0x0043_4990;

const DMA_CALL_BASE: u64 = 0x5000_0000;
const DMA_REF_BASE: u64 = 0x3000_0000;
const DMA_CNT_BASE: u64 = 0x1000_0000;

const VIF_CALL_6C06: u64 = 0x6c06_0000_0000_0000;
const VIF_CALL_6C07: u64 = 0x6c07_0000_0000_0000;
const VIF_CALL_6C0B: u64 = 0x6c0b_0000_0000_0000;
const VIF_CALL_6C03: u64 = 0x6c03_0000_0000_0000;

/// `0x6c04039200000000`, `0x312e400000008000`, `0x412` (clip-space row tail).
const VIF_CLIP_ROW0: u64 = 0x6c04_0392_0000_0000;
const VIF_CLIP_ROW1: u64 = 0x312e_4000_0000_8000;
const VIF_CLIP_ROW2: u64 = 0x0000_0000_0000_0412;

/// The three `.lit4` reciprocals duplicated into quadwords.
const RECIP_3: u64 = 0x3eaa_aaab_3eaa_aaab;
const RECIP_5: u64 = 0x3e4c_cccd_3e4c_cccd;
const RECIP_7: u64 = 0x3e12_4925_3e12_4925;

/// Loop heads of the two four-quad view copies (event back-edges).
const VIEW_COPY_LOOP_0: u32 = 0x0036_53b0;
const VIEW_COPY_LOOP_1: u32 = 0x0036_5518;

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
fn wr64(c: &mut Cpu, a: u32, v: u64) {
    c.sd(a, v);
}

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> u128 {
    c.bus.read128(a)
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: u128) {
    c.bus.write128(a, v);
}

fn dma_call(addr: u32) -> u64 {
    DMA_CALL_BASE | ((addr as u64) << 32)
}

fn dma_call_word(addr: u64) -> u64 {
    DMA_CALL_BASE | (addr << 32)
}

fn dma_ref(addr: u32, qwc: u32) -> u64 {
    DMA_REF_BASE | ((addr as u64) << 32) | qwc as u64
}

fn dma_cnt(qwc: u32) -> u64 {
    DMA_CNT_BASE | qwc as u64
}

/// Copy one 16-byte quadword with `lq`/`sq` semantics (read then write, low four bits ignored).
fn copy_quad(c: &mut Cpu, src: u32, dst: u32) {
    let q = rdq(c, src);
    wrq(c, dst, q);
}

/// Copy four consecutive quadwords, delivering a due event at the original loop head after
/// each iteration that loops back.
fn copy_view_quads(c: &mut Cpu, src: u32, dst: u32, head: u32) {
    let mut s = src;
    let mut d = dst;
    for i in 0..4u32 {
        copy_quad(c, s, d);
        s = s.wrapping_add(0x10);
        d = d.wrapping_add(0x10);
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// Read the six quads of `cam->views[0]` (rows 0..3, a, b) into consecutive packet words.
fn copy_view0_packet(c: &mut Cpu, cam: u32, dst: u32) {
    for i in 0..6u32 {
        copy_quad(
            c,
            cam.wrapping_add(CAM_VIEW0_VIEW).wrapping_add(0x10 * i),
            dst.wrapping_add(0x10 * i),
        );
    }
}

/// Read one quad, scale its z lane with FPU `mul_s` by `0.0625f` (`0x3d800000`), and write it.
fn scaled_quad(c: &mut Cpu, src: u32, dst: u32) {
    let q = rdq(c, src);
    let x = q as u32;
    let y = (q >> 32) as u32;
    let z = (q >> 64) as u32;
    let w = (q >> 96) as u32;
    let z = (FpuF32(z) * FpuF32(0x3d80_0000)).0;
    let out = (x as u128) | ((y as u128) << 32) | ((z as u128) << 64) | ((w as u128) << 96);
    wrq(c, dst, out);
}

/// Build the projection quad `(src_x, src_y, 0, 0)` and write it.
fn projection_quad(c: &mut Cpu, src_x: u32, src_y: u32, dst: u32) {
    let y = rd32(c, src_y);
    let x = rd32(c, src_x);
    let out = (x as u128) | ((y as u128) << 32);
    wrq(c, dst, out);
}

fn emit_view_packet(c: &mut Cpu, vif: u32, cam: u32) {
    wr64(c, vif, dma_cnt(7));
    wr64(c, vif.wrapping_add(0x08), 0);
    wr64(c, vif.wrapping_add(0x10), 0);
    wr64(c, vif.wrapping_add(0x18), VIF_CALL_6C06);
    copy_view0_packet(c, cam, vif.wrapping_add(0x20));
}

// --- Case 1 (type 1). --------------------------------------------------------------------------

fn write_case1_pass0(c: &mut Cpu, vif: u32) {
    wr64(c, vif, dma_call(D_0042E590));
    wr64(c, vif.wrapping_add(0x08), 0);
    wr64(c, vif.wrapping_add(0x10), dma_ref(D_0044B080, 12));
    wr64(c, vif.wrapping_add(0x18), 0);
}

// --- Case 2 (type 2). --------------------------------------------------------------------------

fn write_case2_pass0(c: &mut Cpu, vif: u32, cam: u32, gp: u32) {
    let p = vif;
    wr64(c, p, dma_call(D_00430A80));
    wr64(c, p.wrapping_add(0x08), 0);
    wr64(c, p.wrapping_add(0x10), dma_cnt(13));
    wr64(c, p.wrapping_add(0x18), 0);
    wr64(c, p.wrapping_add(0x20), 0);
    wr64(c, p.wrapping_add(0x28), VIF_CALL_6C0B);
    copy_view0_packet(c, cam, p.wrapping_add(0x30));
    wr64(c, p.wrapping_add(0x90), 0x0000_0080_0000_0080);
    wr64(c, p.wrapping_add(0x98), 0x0000_0080_0000_0080);
    wr64(c, p.wrapping_add(0xa0), 0x302e_4000_0000_8000);
    wr64(c, p.wrapping_add(0xa8), 0x0000_0000_0000_0412);
    wr64(c, p.wrapping_add(0xb0), 0x312e_4000_0000_8000);
    wr64(c, p.wrapping_add(0xb8), 0x0000_0000_0000_0412);
    wr64(c, p.wrapping_add(0xc0), 0x302e_c000_0000_8000);
    wr64(c, p.wrapping_add(0xc8), 0x0000_0000_0000_0412);
    wr64(c, p.wrapping_add(0xd0), 0x312e_c000_0000_8000);
    wr64(c, p.wrapping_add(0xd8), 0x0000_0000_0000_0412);
    wr64(c, p.wrapping_add(0xe0), 0);
    wr64(c, p.wrapping_add(0xe8), 0x6c2a_0200_0000_0000);
    let tex = rd32(c, gp.wrapping_add(GP_TEX_REF));
    let w1 = rd32(c, tex.wrapping_add(0x1a0));
    wr64(
        c,
        p.wrapping_add(0xf0),
        DMA_REF_BASE | ((w1 as u64) << 32) | 0x12,
    );
    wr64(c, p.wrapping_add(0xf8), 0);
    let w2 = rd32(c, tex.wrapping_add(0x320));
    wr64(
        c,
        p.wrapping_add(0x100),
        DMA_REF_BASE | ((w2 as u64) << 32) | 0x12,
    );
    wr64(c, p.wrapping_add(0x108), 0);
    wr64(c, p.wrapping_add(0x110), dma_cnt(6));
    wr64(c, p.wrapping_add(0x118), 0);
    wr64(c, p.wrapping_add(0x120), 0x0000_0212_0000_0200);
    wr64(c, p.wrapping_add(0x128), 0);
    wr64(c, p.wrapping_add(0x130), RECIP_3);
    wr64(c, p.wrapping_add(0x138), RECIP_3);
    wr64(c, p.wrapping_add(0x140), 0x0000_0216_0000_0204);
    wr64(c, p.wrapping_add(0x148), 0);
    wr64(c, p.wrapping_add(0x150), RECIP_5);
    wr64(c, p.wrapping_add(0x158), RECIP_5);
    wr64(c, p.wrapping_add(0x160), 0x0000_021c_0000_020a);
    wr64(c, p.wrapping_add(0x168), 0);
    wr64(c, p.wrapping_add(0x170), RECIP_7);
    wr64(c, p.wrapping_add(0x178), RECIP_7);
}

// --- Case 3 (type 3). --------------------------------------------------------------------------

fn write_case3_pass0(c: &mut Cpu, vif: u32, cam: u32) {
    let p = vif;
    wr64(c, p, dma_call(D_00435BD0));
    wr64(c, p.wrapping_add(0x08), 0);
    wr64(c, p.wrapping_add(0x10), dma_cnt(8));
    wr64(c, p.wrapping_add(0x18), 0);
    wr64(c, p.wrapping_add(0x20), 0);
    wr64(c, p.wrapping_add(0x28), VIF_CALL_6C07);
    copy_view0_packet(c, cam, p.wrapping_add(0x30));
    wr64(c, p.wrapping_add(0x90), 0x0000_02c2_0000_010c);
    wr64(c, p.wrapping_add(0x98), 0);
    wr64(c, p.wrapping_add(0xa0), dma_ref(D_0044B140, 7));
    wr64(c, p.wrapping_add(0xa8), 0);
}

// --- Case 4 (type 4). --------------------------------------------------------------------------

fn write_case4_pass0(c: &mut Cpu, vif: u32, cam: u32) {
    let p = vif;
    wr64(c, p, dma_call(D_00439A40));
    wr64(c, p.wrapping_add(0x08), 0);
    wr64(c, p.wrapping_add(0x10), dma_cnt(8));
    wr64(c, p.wrapping_add(0x18), 0);
    wr64(c, p.wrapping_add(0x20), 0);
    wr64(c, p.wrapping_add(0x28), VIF_CALL_6C07);
    copy_view_quads(
        c,
        cam.wrapping_add(CAM_VIEW0_VIEW),
        p.wrapping_add(0x30),
        VIEW_COPY_LOOP_0,
    );
    scaled_quad(c, cam.wrapping_add(CAM_VIEW0_A), p.wrapping_add(0x70));
    scaled_quad(c, cam.wrapping_add(CAM_VIEW0_B), p.wrapping_add(0x80));
    projection_quad(
        c,
        cam.wrapping_add(CAM_VIEW0_PROJ),
        cam.wrapping_add(CAM_VIEW0_PROJ + PROJ_ROW1_Y),
        p.wrapping_add(0x90),
    );
}

fn write_case4_pass1(c: &mut Cpu, vif: u32, cam: u32) {
    let p = vif;
    wr64(c, p, dma_cnt(8));
    wr64(c, p.wrapping_add(0x08), 0);
    wr64(c, p.wrapping_add(0x10), 0);
    wr64(c, p.wrapping_add(0x18), VIF_CALL_6C07);
    copy_view_quads(
        c,
        cam.wrapping_add(CAM_VIEW1_VIEW),
        p.wrapping_add(0x20),
        VIEW_COPY_LOOP_1,
    );
    scaled_quad(c, cam.wrapping_add(CAM_VIEW1_A), p.wrapping_add(0x60));
    scaled_quad(c, cam.wrapping_add(CAM_VIEW1_B), p.wrapping_add(0x70));
    projection_quad(
        c,
        cam.wrapping_add(CAM_VIEW1_PROJ),
        cam.wrapping_add(CAM_VIEW1_PROJ + PROJ_ROW1_Y),
        p.wrapping_add(0x80),
    );
}

// --- Case 5 (type 5). --------------------------------------------------------------------------

fn write_case5_pass0(c: &mut Cpu, vif: u32, cam: u32) {
    let p = vif;
    wr64(c, p, dma_call(D_0043B3F0));
    wr64(c, p.wrapping_add(0x08), 0);
    wr64(c, p.wrapping_add(0x10), dma_cnt(4));
    wr64(c, p.wrapping_add(0x18), 0);
    wr64(c, p.wrapping_add(0x20), 0);
    wr64(c, p.wrapping_add(0x28), VIF_CALL_6C03);
    scaled_quad(c, cam.wrapping_add(CAM_VIEW1_A), p.wrapping_add(0x30));
    scaled_quad(c, cam.wrapping_add(CAM_VIEW1_B), p.wrapping_add(0x40));
    projection_quad(
        c,
        cam.wrapping_add(CAM_VIEW1_PROJ),
        cam.wrapping_add(CAM_VIEW1_PROJ + PROJ_ROW1_Y),
        p.wrapping_add(0x50),
    );
}

fn write_case5_pass1(c: &mut Cpu, vif: u32, cam: u32) {
    let p = vif;
    wr64(c, p, dma_cnt(4));
    wr64(c, p.wrapping_add(0x08), 0);
    wr64(c, p.wrapping_add(0x10), 0);
    wr64(c, p.wrapping_add(0x18), VIF_CALL_6C03);
    scaled_quad(c, cam.wrapping_add(CAM_VIEW1_A), p.wrapping_add(0x20));
    scaled_quad(c, cam.wrapping_add(CAM_VIEW1_B), p.wrapping_add(0x30));
    projection_quad(
        c,
        cam.wrapping_add(CAM_VIEW1_PROJ),
        cam.wrapping_add(CAM_VIEW1_PROJ + PROJ_ROW1_Y),
        p.wrapping_add(0x40),
    );
}

// --- Case 6 (type 6). --------------------------------------------------------------------------

struct Product {
    rows: Mat4,
    acc: V4,
}

fn read_quad_vu(c: &mut Cpu, at: u32) -> V4 {
    let q = rdq(c, at);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn read_mat(c: &mut Cpu, at: u32) -> Mat4 {
    [
        read_quad_vu(c, at),
        read_quad_vu(c, at.wrapping_add(0x10)),
        read_quad_vu(c, at.wrapping_add(0x20)),
        read_quad_vu(c, at.wrapping_add(0x30)),
    ]
}

/// One row of the old VU0 `mula`/`madda`/`madda`/`madd` combination of `b`'s rows against
/// broadcast row `v`; returns the product row and the ACC value after the third term.
fn product_row(b: &Mat4, v: V4) -> (V4, V4) {
    let mut row = [VuF32::ZERO; 4];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        let first = b[0][l] * v[0];
        let second = VuF32::madd(first, b[1][l], v[1]);
        let third = VuF32::madd(second, b[2][l], v[2]);
        row[l] = VuF32::madd(third, b[3][l], v[3]);
        acc[l] = third;
    }
    (row, acc)
}

/// `a * b` in the old VU0 macro-mode order: row `r` is the `mula`/`madda`/`madda`/`madd`
/// combination of `b`'s rows against row `r` of `a`; ACC holds the third term of the last row.
fn mul_mat(a: Mat4, b: Mat4) -> Product {
    let mut rows = [[VuF32::ZERO; 4]; 4];
    let mut acc = [VuF32::ZERO; 4];
    for r in 0..4 {
        let (row, partial) = product_row(&b, a[r]);
        rows[r] = row;
        acc = partial;
    }
    Product { rows, acc }
}

fn vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn publish_product(c: &mut Cpu, a: Mat4, b: Mat4, product: &Product) {
    for r in 0..4 {
        let row = vec4(product.rows[r]);
        vu0_scratch::set_vf(c, 1 + r, 0b1111, row);
        vu0_scratch::set_vf(c, 12 + r, 0b1111, row);
        vu0_scratch::set_vf(c, 8 + r, 0b1111, vec4(a[r]));
    }
    for r in 1..4 {
        vu0_scratch::set_vf(c, 4 + r, 0b1111, vec4(b[r]));
    }
    vu0_scratch::set_acc(c, 0b1111, vec4(product.acc));
}

fn row_bits(row: V4) -> u128 {
    (row[0].0 as u128)
        | ((row[1].0 as u128) << 32)
        | ((row[2].0 as u128) << 64)
        | ((row[3].0 as u128) << 96)
}

fn write_product_rows(c: &mut Cpu, dst: u32, rows: &Mat4) {
    for r in 0..3u32 {
        wrq(c, dst.wrapping_add(0x10 * r), row_bits(rows[r as usize]));
    }
}

fn init_clip_matrix(c: &mut Cpu, gp: u32) {
    let m = CLIP_MATRIX;
    wr32(c, m.wrapping_add(0x3c), 0x3f80_0000);
    wr32(c, m, 0x3f00_0000);
    wr32(c, m.wrapping_add(0x14), 0xbf00_0000);
    wr32(c, m.wrapping_add(0x34), 0x3f00_0000);
    wr32(c, m.wrapping_add(0x2c), 0);
    wr32(c, gp.wrapping_add(GP_CLIP_READY), 1);
    wr32(c, m.wrapping_add(0x10), 0);
    wr32(c, m.wrapping_add(0x20), 0);
    wr32(c, m.wrapping_add(0x30), 0x3f00_0000);
    wr32(c, m.wrapping_add(0x04), 0);
    wr32(c, m.wrapping_add(0x24), 0);
    wr32(c, m.wrapping_add(0x08), 0);
    wr32(c, m.wrapping_add(0x18), 0);
    wr32(c, m.wrapping_add(0x28), 0);
    wr32(c, m.wrapping_add(0x38), 0x3f80_0000);
    wr32(c, m.wrapping_add(0x0c), 0);
    wr32(c, m.wrapping_add(0x1c), 0);
}

fn write_case6_pass0(c: &mut Cpu, vif: u32, cam: u32) {
    let p = vif;
    wr64(c, p, dma_call(D_00434990));
    wr64(c, p.wrapping_add(0x08), 0);
    wr64(c, p.wrapping_add(0x10), dma_cnt(7));
    wr64(c, p.wrapping_add(0x18), 0);
    wr64(c, p.wrapping_add(0x20), 0);
    wr64(c, p.wrapping_add(0x28), VIF_CALL_6C06);
    copy_view0_packet(c, cam, p.wrapping_add(0x30));
    wr64(c, p.wrapping_add(0x90), dma_cnt(5));
    wr64(c, p.wrapping_add(0x98), 0);
    wr64(c, p.wrapping_add(0xa0), 0);
    wr64(c, p.wrapping_add(0xa8), VIF_CLIP_ROW0);
    wr64(c, p.wrapping_add(0xb0), VIF_CLIP_ROW1);
    wr64(c, p.wrapping_add(0xb8), VIF_CLIP_ROW2);
    let a = read_mat(c, cam.wrapping_add(CAM_WORLD));
    let b = read_mat(c, CLIP_MATRIX);
    let product = mul_mat(a, b);
    publish_product(c, a, b, &product);
    write_product_rows(c, p.wrapping_add(0xc0), &product.rows);
}

fn write_case6_pass1(c: &mut Cpu, vif: u32, cam: u32) {
    let p = vif;
    wr64(c, p, dma_cnt(7));
    wr64(c, p.wrapping_add(0x08), 0);
    wr64(c, p.wrapping_add(0x10), 0);
    wr64(c, p.wrapping_add(0x18), VIF_CALL_6C06);
    copy_view0_packet(c, cam, p.wrapping_add(0x20));
    wr64(c, p.wrapping_add(0x80), dma_cnt(5));
    wr64(c, p.wrapping_add(0x88), 0);
    wr64(c, p.wrapping_add(0x90), 0);
    wr64(c, p.wrapping_add(0x98), VIF_CLIP_ROW0);
    wr64(c, p.wrapping_add(0xa0), VIF_CLIP_ROW1);
    wr64(c, p.wrapping_add(0xa8), VIF_CLIP_ROW2);
    let a = read_mat(c, cam.wrapping_add(CAM_WORLD));
    let b = read_mat(c, CLIP_MATRIX);
    let product = mul_mat(a, b);
    publish_product(c, a, b, &product);
    write_product_rows(c, p.wrapping_add(0xb0), &product.rows);
}

/// `void DeferMan_EmitMaterialSetup(sDeferMan* self, int type, int pass, u32 pInitDMA,
/// ulong** ppVif)` (0x00364cd0): append the VIF/DMA setup for the render pass to `*ppVif` and
/// return the old final `v0` (the sign-extended packet cursor).
pub fn defer_man_emit_material_setup(
    c: &mut Cpu,
    self_full: u64,
    kind: u64,
    pass: u64,
    init_dma: u64,
    pp_vif: u64,
) -> u32 {
    let gp = c.g[GP][0] as u32;
    let self_lo = self_full as u32;
    let pp_vif_lo = pp_vif as u32;
    let mut vif = rd32(c, pp_vif_lo);
    let cur = rd32(c, self_lo.wrapping_add(CUR_CAMERA));
    let cam = self_lo
        .wrapping_add(CAMERAS)
        .wrapping_add(cur.wrapping_mul(CAMERA_STRIDE));

    if kind < 9 {
        match kind as u32 {
            1 => {
                if pass == 1 {
                    emit_view_packet(c, vif, cam);
                    vif = vif.wrapping_add(0x80);
                } else if (pass as i64) < 2 && pass == 0 {
                    write_case1_pass0(c, vif);
                    let next = vif.wrapping_add(0x20);
                    emit_view_packet(c, next, cam);
                    vif = next.wrapping_add(0x80);
                }
            }
            2 => {
                if pass == 1 {
                    emit_view_packet(c, vif, cam);
                    vif = vif.wrapping_add(0x80);
                } else if (pass as i64) < 2 && pass == 0 {
                    write_case2_pass0(c, vif, cam, gp);
                    vif = vif.wrapping_add(0x180);
                }
            }
            3 => {
                if pass == 1 {
                    emit_view_packet(c, vif, cam);
                    vif = vif.wrapping_add(0x80);
                } else if (pass as i64) < 2 && pass == 0 {
                    write_case3_pass0(c, vif, cam);
                    vif = vif.wrapping_add(0xb0);
                }
            }
            4 => {
                if pass == 1 {
                    write_case4_pass1(c, vif, cam);
                    vif = vif.wrapping_add(0x90);
                } else if (pass as i64) < 2 && pass == 0 {
                    write_case4_pass0(c, vif, cam);
                    vif = vif.wrapping_add(0xa0);
                }
            }
            5 => {
                if pass == 1 {
                    write_case5_pass1(c, vif, cam);
                    vif = vif.wrapping_add(0x50);
                } else if (pass as i64) < 2 && pass == 0 {
                    write_case5_pass0(c, vif, cam);
                    vif = vif.wrapping_add(0x60);
                }
            }
            6 => {
                if rd32(c, gp.wrapping_add(GP_CLIP_READY)) == 0 {
                    init_clip_matrix(c, gp);
                }
                if pass == 1 {
                    write_case6_pass1(c, vif, cam);
                    let next = vif.wrapping_add(0xe0);
                    if init_dma != 0 {
                        wr64(c, next, dma_call_word(init_dma));
                        wr64(c, next.wrapping_add(0x08), 0);
                        vif = next.wrapping_add(0x10);
                    } else {
                        vif = next;
                    }
                } else if (pass as i64) < 2 && pass == 0 {
                    write_case6_pass0(c, vif, cam);
                    let next = vif.wrapping_add(0xf0);
                    if init_dma != 0 {
                        wr64(c, next, dma_call_word(init_dma));
                        wr64(c, next.wrapping_add(0x08), 0);
                        vif = next.wrapping_add(0x10);
                    } else {
                        vif = next;
                    }
                } else if pass == 2 && init_dma != 0 {
                    wr64(c, vif, dma_call_word(init_dma));
                    wr64(c, vif.wrapping_add(0x08), 0);
                    vif = vif.wrapping_add(0x10);
                }
            }
            7 => {
                if pass == 0 {
                    wr64(c, vif, dma_call(D_00434990));
                    wr64(c, vif.wrapping_add(0x08), 0);
                    let next = vif.wrapping_add(0x10);
                    if init_dma != 0 {
                        wr64(c, next, dma_call_word(init_dma));
                        wr64(c, next.wrapping_add(0x08), 0);
                        vif = next.wrapping_add(0x10);
                    } else {
                        vif = next;
                    }
                } else if (pass == 1 || pass == 2) && init_dma != 0 {
                    wr64(c, vif, dma_call_word(init_dma));
                    wr64(c, vif.wrapping_add(0x08), 0);
                    vif = vif.wrapping_add(0x10);
                }
            }
            _ => {}
        }
    }
    wr32(c, pp_vif_lo, vif);
    vif
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_defer_man_emit_material_setup(c: &mut Cpu) {
    let vif = defer_man_emit_material_setup(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    set_ret(c, vif);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0036_4cd0,
    a_defer_man_emit_material_setup,
    "DeferMan_EmitMaterialSetup",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, machine};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, V0};

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_8`).
    const GATE: u32 = DATA + 0x2da0;
    const MAGIC: u32 = 0x5e22_002b;

    const ENTRY: u32 = 0x0036_4cd0;
    const JUMP_TABLE: u32 = 0x0049_2040;

    // Fixture range: DATA + 0x10_0000 .. DATA + 0x1a_0008 (plus the gate word at DATA + 0x2da0).
    const SELF: u32 = DATA + 0x10_0000;
    const PP: u32 = DATA + 0x18_0000;
    const PKT: u32 = DATA + 0x18_1000;
    const TEX: u32 = DATA + 0x19_0000;
    const RESULT: u32 = DATA + 0x1a_0000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        put32(c, GATE, MAGIC);
        // The real jump table at 0x492040; the old body dispatches through it.
        let table = [
            0x0036_5e20u32,
            0x0036_4d3c,
            0x0036_4e38,
            0x0036_5190,
            0x0036_5314,
            0x0036_5624,
            0x0036_58d4,
            0x0036_5d7c,
            0x0036_5e20,
        ];
        for (i, t) in table.iter().enumerate() {
            put32(c, JUMP_TABLE + 4 * i as u32, *t);
        }
        // The three `.lit4` reciprocals read by the old body through gp-relative loads.
        put32(c, GAME_GP.wrapping_sub(0x28a8), 0x3eaa_aaab);
        put32(c, GAME_GP.wrapping_sub(0x28a4), 0x3e4c_cccd);
        put32(c, GAME_GP.wrapping_sub(0x28a0), 0x3e12_4925);
        r
    }

    fn old_setup(c: &mut Cpu) {
        ssx3_ee::s12::f_00364cd0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_setup(c: &mut Cpu) {
        a_defer_man_emit_material_setup(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: types 0..8 including the no-op 0/8; every case 1..7 with pass 0, 1, 2,
    /// negative, low-word-0/high-word-nonzero (positive and negative) and low-word-1/high-word-1
    /// (whole 64-bit pass comparisons); out-of-range types 9, 0xffffffff, and high-word nonzero
    /// with low words 1, 3 and 6 (whole 64-bit type comparison, so the old body skips the switch);
    /// clip matrix initially absent (written once together with the flag) and present; camera
    /// selectors 0..3; `pInitDMA` zero, low word nonzero and high-word-only nonzero; the case-6
    /// VU0 matrix product with random edge floats in the camera and clip matrix; the packet
    /// cursor and final `v0` at every exit. The event back-edges of the four-quad view copies
    /// are not due in the 60 Hz boundary fixtures.
    #[test]
    fn defer_man_emit_material_setup_boundary() {
        fakes::boundary_mapped(
            old_setup,
            new_setup,
            768,
            &|c, seed| {
                let mut r = prepare(c, seed);

                let kind: u64 = match seed % 16 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    6 => 6,
                    7 => 7,
                    8 => 8,
                    9 => 9,
                    10 => 1 | (1u64 << 32),
                    11 => 6 | (1u64 << 32),
                    12 => u64::MAX,
                    13 => 0xffff_ffff_0000_0003,
                    14 => 9,
                    _ => 0x8000_0000_0000_0002,
                };
                let pass: u64 = match (seed / 16) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => u64::MAX,
                    4 => 0x0000_0001_0000_0000,
                    5 => 0xffff_ffff_0000_0000,
                    6 => 3,
                    _ => 0x0000_0001_0000_0001,
                };
                let init: u64 = match (seed / 128) % 3 {
                    0 => 0,
                    1 => 0x1234_5678,
                    _ => 0xdead_beef_0000_0000,
                };
                let clip_ready = (seed / 384) % 2;
                let cur_camera = (seed / 96) % 4;

                // Clip matrix and its first-use flag.
                put32(c, GAME_GP.wrapping_add(GP_CLIP_READY), clip_ready);
                for i in 0..16u32 {
                    put32(c, CLIP_MATRIX + 4 * i, r.edge_f32());
                }

                // `D_004A4248` points at the texture-packet source object.
                put32(c, GAME_GP.wrapping_add(GP_TEX_REF), TEX);
                fill(c, &mut r, TEX, 0x400 / 4);

                // Packet buffer and its pointer slot.
                fill(c, &mut r, PKT, 0x400 / 4);
                put32(c, PP, PKT);

                // `sDeferMan` camera selector and four randomized edge-float camera records.
                let cameras = SELF + CAMERAS;
                for i in 0..(4 * CAMERA_STRIDE / 4) {
                    put32(c, cameras + 4 * i, r.edge_f32());
                }
                put32(c, SELF + CUR_CAMERA, cur_camera);

                c.g[A0][0] = ((r.next_u32() as u64) << 32) | SELF as u64;
                c.g[A1][0] = kind;
                c.g[A2][0] = pass;
                c.g[A3][0] = init;
                c.g[T0][0] = ((r.next_u32() as u64) << 32) | PP as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
