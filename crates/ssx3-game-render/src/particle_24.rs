//! `particle_24` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-24`): `PS2GraphicsMan_v99` (`cPS2GraphicsMan_DrawCharModel`).
//!
//! The graphics manager, its render-state stack (`+0xe84`), draw packet cursor (`+0x5a00`),
//! world-clip/projection rows (`+0x58a0`/`+0x5920`), the bone matrices (`+0x13e8`), the live
//! DeferMan ring (`+0x18f0`, real live object at `0x0080_95f0`) and the model/chunk/sub/list
//! records stay in guest RAM at their original layouts, reached through the named offsets below.
//! Calls into code that is still register-level or already owned elsewhere stay guest calls by
//! address (`PS2GraphicsMan_UpdateViewMatrices`, `PS2GraphicsMan_SetTexFunction`) and through the
//! manager vtable slot 124, so the call logs match the generated twin's.
//!
//! The inline `Depth` VU0 routine runs natively on [`VuF32`] in the old
//! `mula`/`madda`/`madda`/`madd`/`mul`/`max`/`mini`/`ftoi` order and publishes the VF/ACC/VI1
//! leftovers through `ps2f::vu0_scratch`; the matrix copies in `UploadMtx` are plain qword
//! copies that leave the rows in VF1..4 as the old `lqc2`/`sqc2` transfers did. All packet words are built with the old sign-extending
//! `lw`/`lwu` semantics, including the `w[0] >= 0` combined scale/weight word and the
//! `n << 32` footer words.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved registers, the
//! stack copies of locals (bones row, packet cursor, matIdx, chunk index), stale argument
//! registers for callees that ignore them, event back-edge delivery timing (native code charges
//! no cycles; the 60 Hz boundary fixtures never make an event due), and the old `v0` scratch on
//! the vtable/unwind paths except where the old body returns it (the final masked `fC` word and
//! the early `gp+0x1420` word are returned by the adapter). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(self)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `PS2GraphicsMan_SetTexFunction(self, tex, fn)` (0x0037_cbc8).
const SET_TEX_FUNCTION: u32 = 0x0037_cbc8;

// --- Graphics-manager layout and constants. ----------------------------------------------------

/// `PS2GraphicsMan` fields.
const GM_TOP: u32 = 0xe84;
const GM_TEX_SLOTS: u32 = 0x10b0;
const GM_VTABLE: u32 = 0x10d8;
const GM_BONES: u32 = 0x13e8;
const GM_RING: u32 = 0x18f0;
const GM_WORLD_CLIP: u32 = 0x58a0;
const GM_PROJECTION_ROW: u32 = 0x5920;
const GM_BUF_ADDR: u32 = 0x5a00;
const GM_TEX_READY: u32 = 0x6b90;

/// Vtable slot 124 (`{ i16 delta; i16; u32 fn }` at `124 * 8`).
const VTABLE_SLOT_DRAW: u32 = 0x3e0;

/// Render-state record.
const RS_SIZE: u32 = 0x14;
const RS_F0: u32 = 0x0;
const RS_F4: u32 = 0x4;
const RS_F8: u32 = 0x8;
const RS_FC: u32 = 0xc;
const RS_TEX: u32 = 0x10;
const RS_TEX2: u32 = 0x12;

/// DeferMan ring (live singleton at `0x0080_95f0`).
const RING_COUNT: u32 = 0x0;
const RING_RECORDS: u32 = 0x80;
const RING_MAX: i64 = 2600;
const RING_SCISSOR: u32 = 0x69cc4;
const RING_KEY: u32 = 0x69cc0;

/// Model/chunk/sub/list layouts.
const MDL_CHUNK_OFS: u32 = 0x20;
const MDL_LISTS: u32 = 0x3c;
const MDL_LOD_W: u32 = 0x40;
const MDL_NUM_CHUNKS: u32 = 0x48;
const MDL_NUM_LODS: u32 = 0x50;

const CHUNK_STRIDE: u32 = 0x14;
const CHUNK_FLAGS: u32 = 0x0;
const CHUNK_TEX: u32 = 0x4;
const CHUNK_TEX_SLOT: u32 = 0x8;
const CHUNK_ALPHA: u32 = 0xa;
const CHUNK_NUM_SUBS: u32 = 0xc;
const CHUNK_SUBS: u32 = 0x10;

const SUB_STRIDE: u32 = 0x8;
const SUB_REFS: u32 = 0x0;
const SUB_COUNT: u32 = 0x4;

const LIST_STRIDE: u32 = 0x8;
const LIST_COUNT: u32 = 0x0;
const LIST_INDEX: u32 = 0x4;

const BONE_STRIDE: u32 = 0x40;
const BONE_ROW3: u32 = 0x30;

/// `gp`-relative words read by the old body.
const GP_DRAW_ACTIVE: u32 = 0x1420;
const GP_TEST_SELECT: u32 = 0x1440;
const GP_LOD_THRESHOLD0: u32 = 0x276c;
const GP_LOD_THRESHOLD1: u32 = 0x2768;
const GP_LOD_THRESHOLD2: u32 = 0x2764;

/// Packet constants from the old body.
const PACKET_TAG_SCALE: u64 = 0x1000_0000_0000_0000; // 0x8000 << 45
const PACKET_TAG_DMA_END: u64 = 0x1100_0000_0000_0000; // 0x8800 << 45
const PACKET_MTX_FOOTER_WORD: u64 = 0x1400_000e_1400_0010;
const PACKET_PROG_HEADER: u64 = 0x6401_80b4_1100_0000;
const PACKET_PROG_WORD: u64 = 0x6401_80b4_0000_0000;
const PACKET_SCALE_HI: u64 = 0x4648_0000_0000_0000;

/// Loop back-edge heads where the old body checks for events.
const HEAD_CHUNK_LOOP: u32 = 0x0037_a948;
const HEAD_WEIGHT_LOOP: u32 = 0x0037_ade8;
const HEAD_FLAG1_MTX: u32 = 0x0037_ac40;
const HEAD_FLAG1_SUB: u32 = 0x0037_abf0;
const HEAD_FOUND_MTX: u32 = 0x0037_aee8;
const HEAD_FOUND_LOD: u32 = 0x0037_b108;
const HEAD_FOUND_K: u32 = 0x0037_af88;
const HEAD_FOUND_SUB: u32 = 0x0037_ae70;
const HEAD_NOFOUND_MTX: u32 = 0x0037_b2c8;
const HEAD_NOFOUND_REF: u32 = 0x0037_b378;
const HEAD_NOFOUND_SUB: u32 = 0x0037_b278;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// Call `target` with eight whole 64-bit argument lanes (`a0..a3`, `t0..t3`).
fn call_guest(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<()> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(())
}

/// The old `SetField_A610` bit-field update on a word in guest memory.
fn set_field(c: &mut Cpu, at: u32, shift: u32, width: u32, value: u32) {
    let mask = ((1u32 << width) - 1).wrapping_shl(shift);
    let old = rd32(c, at);
    let new = (old & !mask) | (value.wrapping_shl(shift) & mask);
    wr32(c, at, new);
}

fn read_top(c: &mut Cpu, self_: u32) -> u32 {
    rd32(c, self_.wrapping_add(GM_TOP))
}

fn set_top_field(c: &mut Cpu, self_: u32, off: u32, shift: u32, width: u32, value: u32) {
    let top = read_top(c, self_);
    set_field(c, top.wrapping_add(off), shift, width, value);
}

fn set_test(c: &mut Cpu, self_: u32) {
    let gp = c.g[GP][0] as u32;
    let value = if c.lw(gp.wrapping_add(GP_TEST_SELECT)) != 0 {
        3
    } else {
        0x11
    };
    set_top_field(c, self_, RS_F4, 7, 5, value);
}

fn read_v4(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// The old row-major `mula`/`madda`/`madda`/`madd` product; ACC holds the third-term sum.
fn mat_vec(m: [V4; 4], v: V4) -> (V4, V4) {
    let mut out = [VuF32::ZERO; 4];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = m[0][l] * v[0];
        let a1 = VuF32::madd(a0, m[1][l], v[1]);
        let a2 = VuF32::madd(a1, m[2][l], v[2]);
        out[l] = VuF32::madd(a2, m[3][l], v[3]);
        acc[l] = a2;
    }
    (out, acc)
}

/// The inline `Depth_A610` VU0 routine: returns the 16-bit `VI1` result and publishes the
/// VF1..5/VF10/VF11/ACC/VI1 leftovers.
fn depth(c: &mut Cpu, self_: u32, v: V4) -> u32 {
    let m_base = self_.wrapping_add(GM_WORLD_CLIP);
    let m = [
        read_v4(c, m_base),
        read_v4(c, m_base.wrapping_add(0x10)),
        read_v4(c, m_base.wrapping_add(0x20)),
        read_v4(c, m_base.wrapping_add(0x30)),
    ];
    let vf5 = read_v4(c, self_.wrapping_add(GM_PROJECTION_ROW));
    let (out, acc) = mat_vec(m, v);
    let w_scaled = out[3] * vf5[3];
    let w_max = VuF32(ssx3_ee_rt::float::max(w_scaled.0, 0));
    let w_min = VuF32(ssx3_ee_rt::float::min(w_max.0, vf5[0].0));
    let fx = ssx3_ee_rt::float::to_fixed(out[0].0, 0);
    let fy = ssx3_ee_rt::float::to_fixed(out[1].0, 0);
    let fz = ssx3_ee_rt::float::to_fixed(out[2].0, 0);
    let fw = ssx3_ee_rt::float::to_fixed(w_min.0, 0);
    let vf11 = [VuF32(fx), VuF32(fy), VuF32(fz), VuF32(fw)];
    let vi1 = fw & 0xffff;
    for (i, row) in m.into_iter().enumerate() {
        vu0_scratch::set_vf(c, 1 + i, 0b1111, as_vec4(row));
    }
    vu0_scratch::set_vf(c, 5, 0b1111, as_vec4(vf5));
    vu0_scratch::set_vf(c, 10, 0b1111, as_vec4(v));
    vu0_scratch::set_vf(c, 11, 0b1111, as_vec4(vf11));
    vu0_scratch::set_acc(c, 0b1111, as_vec4(acc));
    vu0_scratch::set_vi(c, 1, vi1);
    vi1
}

/// The old 4x4 matrix copy: four qwords, all read before the stores (`lqc2` x4, then `sqc2` x4).
/// The old body moved the rows through VU0 VF1..VF4; they are left there (all lanes) as its
/// residue, at every copy (the caller's loop can deliver an event between copies).
fn copy_matrix_via_vu(c: &mut Cpu, src: u32, dst: u32) {
    let rows: [u128; 4] = std::array::from_fn(|i| c.bus.read128(src.wrapping_add(i as u32 * 0x10)));
    for (i, row) in rows.iter().enumerate() {
        c.bus.write128(dst.wrapping_add(i as u32 * 0x10), *row);
    }
    for (i, row) in rows.iter().enumerate() {
        vu0_scratch::set_vf(c, 1 + i, 0b1111, Vec4::from_bits(*row));
    }
}

fn mtx_header_p0(n: u64) -> u64 {
    sx(((n as u32).wrapping_shl(2)).wrapping_add(2)) | 0x1000_0000
}

fn mtx_header_p3(n: u64) -> u64 {
    ((((n as u32).wrapping_shl(18)) | 0x6c00_0011) as u64) << 32 | 0x0100_0101
}

fn mtx_footer(n: u64) -> u64 {
    ((n as u32 as u64) << 32) | 0x6001_03ff
}

/// The inlined `UploadMtx_A610` packet block: header, `count` 4x4 bone matrices and footer.
/// `found_order` is the found-LOD branch's header/footer store order.
fn upload_mtx(
    c: &mut Cpu,
    list_ptr: u32,
    bones: u32,
    cursor: u32,
    found_order: bool,
    head: u32,
) -> R<u32> {
    let n = c.lw(list_ptr.wrapping_add(LIST_COUNT));
    let p0 = cursor;
    let h0 = mtx_header_p0(n);
    let h3 = mtx_header_p3(n);
    let mut idx_ptr = rd32(c, list_ptr.wrapping_add(LIST_INDEX));
    if found_order {
        c.sd(p0, h0);
        c.sd(p0.wrapping_add(0x10), PACKET_TAG_SCALE);
        c.sd(p0.wrapping_add(0x18), h3);
        c.sd(p0.wrapping_add(0x8), 0);
    } else {
        c.sd(p0, h0);
        c.sd(p0.wrapping_add(0x18), h3);
        c.sd(p0.wrapping_add(0x8), 0);
        c.sd(p0.wrapping_add(0x10), PACKET_TAG_SCALE);
    }
    let mut dst = p0.wrapping_add(0x20);
    if (n as i64) > 0 {
        let mut left = n;
        loop {
            let idx = c.lw(idx_ptr) as u32;
            let src = bones.wrapping_add(idx.wrapping_shl(6));
            copy_matrix_via_vu(c, src, dst);
            dst = dst.wrapping_add(BONE_STRIDE);
            left = sx((left as u32).wrapping_sub(1));
            idx_ptr = idx_ptr.wrapping_add(4);
            if left != 0 {
                if event_due(c) {
                    deliver_event_here(c, head);
                }
                continue;
            }
            break;
        }
    }
    let footer = mtx_footer(n);
    if found_order {
        c.sd(dst, footer);
        c.sd(dst.wrapping_add(0x8), PACKET_MTX_FOOTER_WORD);
    } else {
        c.sd(dst.wrapping_add(0x8), PACKET_MTX_FOOTER_WORD);
        c.sd(dst, footer);
    }
    Ok(dst.wrapping_add(0x10))
}

/// Store one DeferMan draw record (with the old body's field order), then advance `bufAddr`
/// by the trailing `0x10`.
fn finish_packet(c: &mut Cpu, self_: u32, cursor: u32, buf: u32, buf_first: bool) {
    let next = cursor & 0x0fff_ffff;
    let ring = rd32(c, self_.wrapping_add(GM_RING));
    let top = read_top(c, self_);
    wr32(c, self_.wrapping_add(GM_BUF_ADDR), next);
    let count1 = c.lw(ring.wrapping_add(RING_COUNT));
    if (count1 as i64) < RING_MAX {
        let f8 = rd32(c, top.wrapping_add(RS_F8));
        let scissor = rd32(c, ring.wrapping_add(RING_SCISSOR)) & 0x1f;
        wr32(c, top.wrapping_add(RS_F8), (f8 & !0x1f) | scissor);
        let count2 = c.lw(ring);
        let key = rd32(c, ring.wrapping_add(RING_KEY));
        let entry_base = ring.wrapping_add(RING_RECORDS) | 0x3000_0000;
        let entry = entry_base.wrapping_add((count2 as u32).wrapping_shl(7));
        wr32(c, ring, (count2 as u32).wrapping_add(1));
        let q0 = rd64_unaligned(c, top);
        let q1 = rd64_unaligned(c, top.wrapping_add(8));
        let word = c.lw(top.wrapping_add(RS_TEX));
        wr64_unaligned(c, entry, q0);
        wr64_unaligned(c, entry.wrapping_add(8), q1);
        wr32(c, entry.wrapping_add(0x10), word as u32);
        if buf_first {
            wr32(c, entry.wrapping_add(0x14), buf);
            wr32(c, entry.wrapping_add(0x18), next);
        } else {
            wr32(c, entry.wrapping_add(0x18), next);
            wr32(c, entry.wrapping_add(0x14), buf);
        }
        c.sh(entry.wrapping_add(0x1c), key as u64);
        c.sh(entry.wrapping_add(0x1e), 0);
    }
    let cur = rd32(c, self_.wrapping_add(GM_BUF_ADDR));
    wr32(c, self_.wrapping_add(GM_BUF_ADDR), cur.wrapping_add(0x10));
}

/// The found-LOD `0x100` packet path (one sub's multi-LOD DMA sequence).
fn build_found_packets(
    c: &mut Cpu,
    chunk: u32,
    mdl: u32,
    bones: u32,
    mat_idx: u32,
    cursor: u32,
    prog: u32,
    lod_w: u32,
    num_lods: i64,
) -> R<u32> {
    let num_subs = rd32(c, chunk.wrapping_add(CHUNK_NUM_SUBS));
    let subs = rd32(c, chunk.wrapping_add(CHUNK_SUBS));
    let lists = rd32(c, mdl.wrapping_add(MDL_LISTS));
    let end_subs = subs.wrapping_add(num_subs.wrapping_shl(3));
    let mut sub_ptr = subs;
    let mut list_ptr = lists.wrapping_add(mat_idx.wrapping_shl(3));
    let mut cursor = cursor;
    let prog_hi = ((prog | 0x1400_0000) as u64) << 32;
    let s3 = prog_hi | 0x1100_0000;
    let gp = c.g[GP][0] as u32;

    while sub_ptr != end_subs {
        cursor = upload_mtx(c, list_ptr, bones, cursor, true, HEAD_FOUND_MTX)?;
        let count = c.lw(sub_ptr.wrapping_add(SUB_COUNT));
        let refs = rd32(c, sub_ptr.wrapping_add(SUB_REFS));
        let even = ((count ^ 1) & 1) != 0;
        if (count as i64) > 0 {
            let mut a2 = refs;
            let mut k: u64 = 0;
            loop {
                // 0x37af88: first DMA reference of the pair.
                let addr1 = c.lwu(a2);
                let data1 = c.lw(a2.wrapping_add(4));
                let p = cursor;
                c.sd(p, (addr1 << 32) | 0x5000_0000);
                c.sd(p.wrapping_add(0x8), 0);
                c.sd(
                    p.wrapping_add(0x10),
                    (((data1 as u32) as u64) << 32) | 0x5000_0001,
                );
                c.sd(p.wrapping_add(0x18), 0);
                c.sd(p.wrapping_add(0x20), PACKET_PROG_WORD);
                let w0_bits = c.bus.read32(lod_w);
                if FpuF32(w0_bits).lt(FpuF32::ZERO) {
                    c.sd(p.wrapping_add(0x28), PACKET_SCALE_HI);
                } else {
                    let w0_lw = c.lw(lod_w);
                    c.sd(p.wrapping_add(0x28), w0_lw | PACKET_SCALE_HI);
                }
                cursor = cursor.wrapping_add(0x30);

                // 0x37b010/0x37b020: advance the reference pointer when the pair is even or not last.
                let adv = even || (k as i64) < (sx((count as u32).wrapping_sub(1)) as i64);
                if adv {
                    a2 = a2.wrapping_add(8);
                }
                // 0x37b038: second DMA reference of the pair.
                let addr2 = c.lwu(a2);
                let data2 = c.lw(a2.wrapping_add(4));
                let p = cursor;
                c.sd(p, (addr2 << 32) | 0x5000_0000);
                c.sd(p.wrapping_add(0x8), 0);
                c.sd(
                    p.wrapping_add(0x10),
                    (((data2 as u32) as u64) << 32) | 0x5000_0001,
                );
                c.sd(p.wrapping_add(0x18), 0);
                c.sd(p.wrapping_add(0x20), PACKET_PROG_HEADER);
                let w0_bits2 = c.bus.read32(lod_w);
                if FpuF32(w0_bits2).lt(FpuF32::ZERO) {
                    c.sd(p.wrapping_add(0x28), PACKET_SCALE_HI);
                } else {
                    let w0_lw2 = c.lw(lod_w);
                    c.sd(p.wrapping_add(0x28), w0_lw2 | PACKET_SCALE_HI);
                }
                cursor = cursor.wrapping_add(0x30);

                let next_ref = a2.wrapping_add(8);
                let next_k = sx((k as u32).wrapping_add(2));
                let mut d1 = data1 as u32;
                let mut d2 = data2 as u32;
                if 1 < num_lods {
                    let const2 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_LOD_THRESHOLD2)));
                    let mut left = sx((num_lods as u32).wrapping_sub(1));
                    let mut w_ptr = lod_w.wrapping_add(4);
                    loop {
                        let c1 = c.lhu(d1);
                        let c2 = c.lhu(d2);
                        let wj_bits = c.bus.read32(w_ptr);
                        let inc1 = sx(((c1 as u32).wrapping_add(1)).wrapping_shl(4));
                        let inc2 = sx(((c2 as u32).wrapping_add(1)).wrapping_shl(4));
                        let hit = const2.lt(FpuF32(wj_bits));
                        d1 = d1.wrapping_add(inc1 as u32);
                        d2 = d2.wrapping_add(inc2 as u32);
                        if hit {
                            let p = cursor;
                            c.sd(p, ((d1 as u64) << 32) | 0x5000_0001);
                            c.sd(p.wrapping_add(0x8), 0);
                            c.sd(p.wrapping_add(0x10), PACKET_PROG_WORD);
                            let wja = c.lw(w_ptr);
                            c.sd(p.wrapping_add(0x18), wja | PACKET_SCALE_HI);
                            c.sd(p.wrapping_add(0x20), ((d2 as u64) << 32) | 0x5000_0001);
                            c.sd(p.wrapping_add(0x28), 0);
                            c.sd(p.wrapping_add(0x30), PACKET_PROG_WORD);
                            let wjb = c.lw(w_ptr);
                            c.sd(p.wrapping_add(0x38), wjb | PACKET_SCALE_HI);
                            cursor = cursor.wrapping_add(0x40);
                        }
                        left = sx((left as u32).wrapping_sub(1));
                        w_ptr = w_ptr.wrapping_add(4);
                        if left != 0 {
                            if event_due(c) {
                                deliver_event_here(c, HEAD_FOUND_LOD);
                            }
                            continue;
                        }
                        break;
                    }
                }

                // 0x37b1ac: end-of-pair tag and next pair.
                let p = cursor;
                c.sd(p, 0x1000_0001);
                c.sd(p.wrapping_add(0x8), 0);
                c.sd(p.wrapping_add(0x10), s3);
                c.sd(p.wrapping_add(0x18), s3);
                cursor = cursor.wrapping_add(0x20);
                let more_k = (next_k as i64) < (count as i64);
                k = next_k;
                a2 = next_ref;
                if more_k {
                    if event_due(c) {
                        deliver_event_here(c, HEAD_FOUND_K);
                    }
                    continue;
                }
                break;
            }
        }
        list_ptr = list_ptr.wrapping_add(LIST_STRIDE);
        sub_ptr = sub_ptr.wrapping_add(SUB_STRIDE);
        if sub_ptr != end_subs && event_due(c) {
            deliver_event_here(c, HEAD_FOUND_SUB);
        }
    }
    Ok(cursor)
}

/// The not-found `0x100` packet path.
fn build_plain_packets(
    c: &mut Cpu,
    chunk: u32,
    mdl: u32,
    bones: u32,
    mat_idx: u32,
    cursor: u32,
    prog: u32,
) -> R<u32> {
    let num_subs = rd32(c, chunk.wrapping_add(CHUNK_NUM_SUBS));
    let subs = rd32(c, chunk.wrapping_add(CHUNK_SUBS));
    let lists = rd32(c, mdl.wrapping_add(MDL_LISTS));
    let end_subs = subs.wrapping_add(num_subs.wrapping_shl(3));
    let mut sub_ptr = subs;
    let mut list_ptr = lists.wrapping_add(mat_idx.wrapping_shl(3));
    let mut cursor = cursor;
    let prog_hi = ((prog | 0x1400_0000) as u64) << 32;

    while sub_ptr != end_subs {
        cursor = upload_mtx(c, list_ptr, bones, cursor, false, HEAD_NOFOUND_MTX)?;
        let refs = rd32(c, sub_ptr.wrapping_add(SUB_REFS));
        let count = c.lw(sub_ptr.wrapping_add(SUB_COUNT));
        let addr0 = c.lwu(refs);
        let end_refs = refs.wrapping_add((count as u32).wrapping_shl(3));
        let p = cursor;
        c.sd(p, (addr0 << 32) | 0x5000_0000);
        c.sd(p.wrapping_add(0x8), 0);
        cursor = cursor.wrapping_add(0x10);
        let mut rp = refs.wrapping_add(8);
        while rp != end_refs {
            let addr = c.lwu(rp);
            let p = cursor;
            rp = rp.wrapping_add(8);
            c.sd(p, (addr << 32) | 0x5000_0001);
            c.sd(p.wrapping_add(0x8), 0);
            c.sd(p.wrapping_add(0x10), PACKET_TAG_DMA_END);
            c.sd(p.wrapping_add(0x18), prog_hi);
            cursor = cursor.wrapping_add(0x20);
            if rp != end_refs && event_due(c) {
                deliver_event_here(c, HEAD_NOFOUND_REF);
            }
        }
        let p = cursor;
        c.sd(p, 0x1000_0001);
        c.sd(p.wrapping_add(0x8), 0);
        c.sd(p.wrapping_add(0x10), PACKET_TAG_DMA_END);
        c.sd(p.wrapping_add(0x18), prog_hi);
        cursor = cursor.wrapping_add(0x20);
        list_ptr = list_ptr.wrapping_add(LIST_STRIDE);
        sub_ptr = sub_ptr.wrapping_add(SUB_STRIDE);
        if sub_ptr != end_subs && event_due(c) {
            deliver_event_here(c, HEAD_NOFOUND_SUB);
        }
    }
    Ok(cursor)
}

// --- PS2GraphicsMan_v99 / DrawCharModel (0x0037a610). ----------------------------------------

/// `void cPS2GraphicsMan::DrawCharModel(self, mdl, base, shadow)` (0x0037a610): push the draw
/// state, emit the lighting-packet vtable slot, compute the depth from the bone row, set the
/// per-chunk render-state fields (or the shadow state), and for each chunk emit its `flag & 1`
/// skinning or `flag & 0x100` multi-LOD DMA packets into the DeferMan ring. Returns the old
/// body's leftover `v0` (the final masked `fC` word, or the early `gp+0x1420` word).
pub fn ps2_graphics_man_v99(
    c: &mut Cpu,
    this_full: u64,
    mdl: u32,
    base: u32,
    shadow: u32,
) -> R<u64> {
    let self_ = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let active = c.lw(gp.wrapping_add(GP_DRAW_ACTIVE));
    if active != 0 {
        return Ok(active);
    }

    // Push a copy of the current render state: top[1] = top[0]; top++.
    let top0 = read_top(c, self_);
    let q0 = rd64_unaligned(c, top0);
    let q1 = rd64_unaligned(c, top0.wrapping_add(8));
    let word = c.lw(top0.wrapping_add(RS_TEX));
    let dst = top0.wrapping_add(RS_SIZE);
    wr64_unaligned(c, dst, q0);
    wr64_unaligned(c, dst.wrapping_add(8), q1);
    wr32(c, dst.wrapping_add(RS_TEX), word as u32);
    let top1 = read_top(c, self_);
    let vt = rd32(c, self_.wrapping_add(GM_VTABLE));
    wr32(c, self_.wrapping_add(GM_TOP), top1.wrapping_add(RS_SIZE));
    let delta = c.lh(vt.wrapping_add(VTABLE_SLOT_DRAW)) as u32;
    let func = rd32(c, vt.wrapping_add(VTABLE_SLOT_DRAW + 4));
    c.f[12] = 0x3f80_0000;
    call_guest(
        c,
        func,
        [sx(self_.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;

    // Outer texReady check.
    if c.lw(self_.wrapping_add(GM_TEX_READY)) == 0 {
        call_guest(c, UPDATE_VIEW_MATRICES, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    // 0x37a6c0: first chunk, SetTex2, f0 bits 4..5 = 3.
    let chunk_ofs = c.lw(mdl.wrapping_add(MDL_CHUNK_OFS));
    let mut chunk = base.wrapping_add(chunk_ofs as u32);
    let mut mat_idx: u32 = 0;
    let bones = rd32(c, self_.wrapping_add(GM_BONES));
    let top = read_top(c, self_);
    let tex_slot = c.lh(chunk.wrapping_add(CHUNK_TEX_SLOT)) as u32;
    let tex_at = self_.wrapping_add(tex_slot.wrapping_shl(2));
    let tex2 = c.lw(tex_at.wrapping_add(GM_TEX_SLOTS));
    c.sh(top.wrapping_add(RS_TEX2), tex2);
    let top_b = read_top(c, self_);
    let f0 = rd32(c, top_b) | 0x30;
    wr32(c, top_b, f0);
    let v_a = read_v4(c, bones.wrapping_add(BONE_ROW3));
    if c.lw(self_.wrapping_add(GM_TEX_READY)) == 0 {
        call_guest(c, UPDATE_VIEW_MATRICES, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    // Depth, with the old inner texReady check and recomputation only when the first result
    // does not clamp to 0x400.
    let d1 = depth(c, self_, v_a);

    let z: u32 = if ((d1 as i64) + 0x10) < 1025 {
        let v_b = read_v4(c, bones.wrapping_add(BONE_ROW3));
        if c.lw(self_.wrapping_add(GM_TEX_READY)) == 0 {
            call_guest(c, UPDATE_VIEW_MATRICES, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let d2 = depth(c, self_, v_b);
        d2.wrapping_add(0x10)
    } else {
        0x400
    };

    if shadow != 0 {
        set_top_field(c, self_, RS_F0, 20, 8, 0);
        set_top_field(c, self_, RS_F4, 2, 5, 7);
        set_test(c, self_);
        set_top_field(c, self_, RS_F4, 0, 2, 2);
        set_top_field(c, self_, RS_F8, 10, 19, z);
        set_top_field(c, self_, RS_F4, 23, 2, 1);
        set_top_field(c, self_, RS_F4, 20, 2, 0);
        set_top_field(c, self_, RS_F4, 12, 8, 0x14);
    }

    let num_chunks = c.lh(mdl.wrapping_add(MDL_NUM_CHUNKS)) as i64;
    if num_chunks > 0 {
        let mut chunk_index: i64 = 0;
        loop {
            // 0x37a948: SetTexFunction(self, chunk->tex, 3), then SetTex(top->tex).
            let tex_arg = c.lw(chunk.wrapping_add(CHUNK_TEX));
            call_guest(c, SET_TEX_FUNCTION, [this_full, tex_arg, 3, 0, 0, 0, 0, 0])?;
            let tex_after = c.lw(chunk.wrapping_add(CHUNK_TEX));
            let top_after = read_top(c, self_);
            c.sh(top_after.wrapping_add(RS_TEX), tex_after);

            let flags_full = if shadow == 0 {
                let f = c.lw(chunk.wrapping_add(CHUNK_FLAGS));
                if (f & 0x8000) != 0 {
                    set_top_field(c, self_, RS_F4, 2, 5, 5);
                    let alpha = c.lbu(chunk.wrapping_add(CHUNK_ALPHA)) as u32;
                    set_top_field(c, self_, RS_F0, 20, 8, alpha);
                    set_top_field(c, self_, RS_F4, 7, 5, 0x0c);
                    set_top_field(c, self_, RS_F4, 0, 2, 2);
                    set_top_field(c, self_, RS_F8, 10, 19, z);
                    set_top_field(c, self_, RS_F4, 23, 2, 1);
                    set_top_field(c, self_, RS_F4, 20, 2, 3);
                    set_top_field(c, self_, RS_F4, 12, 8, 0x5c);
                } else {
                    set_top_field(c, self_, RS_F4, 2, 5, 1);
                    set_top_field(c, self_, RS_F0, 20, 8, 0);
                    set_test(c, self_);
                    set_top_field(c, self_, RS_F4, 0, 2, 0);
                    set_top_field(c, self_, RS_F8, 10, 19, 0);
                    set_top_field(c, self_, RS_F4, 23, 2, 1);
                    set_top_field(c, self_, RS_F4, 20, 2, 0);
                    set_top_field(c, self_, RS_F4, 12, 8, 0x14);
                }
                c.lw(chunk.wrapping_add(CHUNK_FLAGS))
            } else {
                c.lw(chunk.wrapping_add(CHUNK_FLAGS))
            };

            let flags = flags_full as u32;
            if flags & 1 != 0 {
                let buf = rd32(c, self_.wrapping_add(GM_BUF_ADDR));
                let mut cursor = buf | 0x3000_0000;
                let num_subs = rd32(c, chunk.wrapping_add(CHUNK_NUM_SUBS));
                let subs = rd32(c, chunk.wrapping_add(CHUNK_SUBS));
                let lists = rd32(c, mdl.wrapping_add(MDL_LISTS));
                let end_subs = subs.wrapping_add(num_subs.wrapping_shl(3));
                let mut sub_ptr = subs;
                let mut list_ptr = lists.wrapping_add(mat_idx.wrapping_shl(3));
                while sub_ptr != end_subs {
                    cursor = upload_mtx(c, list_ptr, bones, cursor, false, HEAD_FLAG1_MTX)?;
                    let refs = rd32(c, sub_ptr.wrapping_add(SUB_REFS));
                    let addr0 = c.lwu(refs);
                    let p = cursor;
                    c.sd(p, (addr0 << 32) | 0x5000_0000);
                    c.sd(p.wrapping_add(0x8), 0);
                    cursor = cursor.wrapping_add(0x10);
                    list_ptr = list_ptr.wrapping_add(LIST_STRIDE);
                    sub_ptr = sub_ptr.wrapping_add(SUB_STRIDE);
                    if sub_ptr != end_subs && event_due(c) {
                        deliver_event_here(c, HEAD_FLAG1_SUB);
                    }
                }
                finish_packet(c, self_, cursor, buf, true);
            } else if flags & 0x100 != 0 {
                let buf = rd32(c, self_.wrapping_add(GM_BUF_ADDR));
                let prog = 0x398u32 >> 3;
                let num_lods_full = c.lh(mdl.wrapping_add(MDL_NUM_LODS));
                let num_lods = num_lods_full as i64;
                let lod_w = rd32(c, mdl.wrapping_add(MDL_LOD_W));
                let cursor0 = buf | 0x3000_0000;
                let mut found = false;
                if num_lods > 0 {
                    let w0 = c.bus.read32(lod_w);
                    let const0 = c.bus.read32(gp.wrapping_sub(GP_LOD_THRESHOLD0));
                    if FpuF32(const0).lt(FpuF32(w0)) {
                        found = true;
                    } else {
                        let mut j: i64 = 1;
                        // The miss arm of the first comparison reaches 0x37ae08, which
                        // increments the index and checks the back-edge event.
                        if event_due(c) {
                            deliver_event_here(c, HEAD_WEIGHT_LOOP);
                        }
                        loop {
                            if !(j < num_lods) {
                                break;
                            }
                            let wj_ptr = lod_w.wrapping_add((j as u32).wrapping_shl(2));
                            let wj = c.bus.read32(wj_ptr);
                            let const1 = c.bus.read32(gp.wrapping_sub(GP_LOD_THRESHOLD1));
                            let hit = FpuF32(const1).lt(FpuF32(wj));
                            j = sx((j as u32).wrapping_add(1)) as i64;
                            if hit {
                                found = true;
                                break;
                            }
                            if event_due(c) {
                                deliver_event_here(c, HEAD_WEIGHT_LOOP);
                            }
                        }
                    }
                }
                let cursor = if found {
                    build_found_packets(
                        c, chunk, mdl, bones, mat_idx, cursor0, prog, lod_w, num_lods,
                    )?
                } else {
                    build_plain_packets(c, chunk, mdl, bones, mat_idx, cursor0, prog)?
                };
                finish_packet(c, self_, cursor, buf, false);
            }

            // Chunk loop tail: matIdx += chunk->numSubs; chunk++; check fresh mdl->numChunks.
            let subs_cur = c.lw(chunk.wrapping_add(CHUNK_NUM_SUBS));
            mat_idx = mat_idx.wrapping_add(subs_cur as u32);
            chunk = chunk.wrapping_add(CHUNK_STRIDE);
            chunk_index = sx((chunk_index as u32).wrapping_add(1)) as i64;
            let total = c.lh(mdl.wrapping_add(MDL_NUM_CHUNKS)) as i64;
            if !(chunk_index < total) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, HEAD_CHUNK_LOOP);
            }
        }
    }

    // Pop the draw state and clear the material/depth fields.
    let old_top = read_top(c, self_);
    let new_top = old_top.wrapping_sub(RS_SIZE);
    wr32(c, self_.wrapping_add(GM_TOP), new_top);
    let f0 = rd32(c, new_top) & !0x3c0;
    wr32(c, new_top, f0);
    let top_now = read_top(c, self_);
    let fc = rd32(c, top_now.wrapping_add(RS_FC)) & 0xc000_0000;
    wr32(c, top_now.wrapping_add(RS_FC), fc);
    Ok(sx(fc))
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_ps2_graphics_man_v99(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v99(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0037_a610, a_ps2_graphics_man_v99, "PS2GraphicsMan_v99")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_24`).
    const GATE: u32 = DATA + 0x3a10;
    const MAGIC: u32 = 0x5e25_0032;

    /// Private fixture range: `DATA+0x134_0000..DATA+0x138_0000`.
    const F: u32 = DATA + 0x134_0000;
    const ENTRY: u32 = 0x0037_a610;
    const RESULT: u32 = F + 0x3_f800;
    const SELF: u32 = F + 0x1000;
    const VOBJ: u32 = F + 0x8000;
    const TOP: u32 = F + 0x8800;
    const BONES: u32 = F + 0x9000;
    const MDL: u32 = F + 0xa000;
    const CHUNKS: u32 = F + 0xa200;
    const SUBS: u32 = F + 0xa400;
    const LISTS: u32 = F + 0xa900;
    const INDICES: u32 = F + 0xac00;
    const LOD_W: u32 = F + 0xb200;
    const REFS: u32 = F + 0xb400;
    const LOD_DATA: u32 = F + 0xe000;
    const PACKETS: u32 = F + 0x18000;
    const CTRL: u32 = F + 0x35000;

    const CTRL_UPD_CALLS: u32 = CTRL;
    const CTRL_UPD_UNWIND: u32 = CTRL + 4;
    const CTRL_UPD_CFG: u32 = CTRL + 8;
    const CTRL_SET_CALLS: u32 = CTRL + 0x0c;
    const CTRL_SET_UNWIND: u32 = CTRL + 0x10;
    const CTRL_SET_CFG: u32 = CTRL + 0x14;
    const CTRL_CHUNK: u32 = CTRL + 0x18;
    const CTRL_TEX: u32 = CTRL + 0x1c;
    const CTRL_BONES: u32 = CTRL + 0x20;
    const CTRL_MAT: u32 = CTRL + 0x30;
    const CTRL_Q: u32 = CTRL + 0x70;
    const CTRL_BONE_ROW: u32 = CTRL + 0x80;

    /// The live DeferMan singleton (`gm+0x18f0`), whose layout spans more than our private range.
    const LIVE_RING: u32 = 0x0080_95f0;

    fn fake_update_view_matrices(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view_matrices),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        let n = c.bus.read32(CTRL_UPD_CALLS);
        c.bus.write32(CTRL_UPD_CALLS, n.wrapping_add(1));
        let self_ = c.g[A0][0] as u32;
        let cfg = c.bus.read32(CTRL_UPD_CFG);
        if cfg & 1 != 0 {
            c.bus.write32(self_.wrapping_add(GM_TEX_READY), 1);
        }
        if cfg & 2 != 0 {
            for i in 0..16u32 {
                let v = c.bus.read32(CTRL_MAT + 4 * i);
                c.bus.write32(self_.wrapping_add(GM_WORLD_CLIP) + 4 * i, v);
            }
            for i in 0..4u32 {
                let v = c.bus.read32(CTRL_Q + 4 * i);
                c.bus
                    .write32(self_.wrapping_add(GM_PROJECTION_ROW) + 4 * i, v);
            }
        }
        if cfg & 4 != 0 {
            let bones = c.bus.read32(CTRL_BONES);
            for i in 0..4u32 {
                let v = c.bus.read32(CTRL_BONE_ROW + 4 * i);
                c.bus.write32(bones.wrapping_add(BONE_ROW3) + 4 * i, v);
            }
        }
        c.g[V0][0] = 0;
        if c.bus.read32(CTRL_UPD_UNWIND) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
        fakes::may_unwind(c);
    }

    fn fake_set_tex_function(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_tex_function),
                ssx3_ee::s12::f_0037cbc8__generated,
            );
        }
        let n = c.bus.read32(CTRL_SET_CALLS);
        c.bus.write32(CTRL_SET_CALLS, n.wrapping_add(1));
        if c.bus.read32(CTRL_SET_CFG) & 1 != 0 {
            let chunk = c.bus.read32(CTRL_CHUNK);
            let tex = c.bus.read32(CTRL_TEX);
            c.bus.write32(chunk.wrapping_add(CHUNK_TEX), tex);
        }
        c.g[V0][0] = 0;
        if c.bus.read32(CTRL_SET_UNWIND) == n {
            c.pc = 0xdead_0000 | ((0x100 + n) << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
        fakes::may_unwind(c);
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
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037CBC8),
                fake_set_tex_function,
                prev_cell(fake_set_tex_function),
            );
        });
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, (MAGIC as u64) ^ (ENTRY as u64), 0);
        c.pc = ENTRY;
        c.next_event = 1u64 << 60;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(
            GAME_GP.wrapping_add(GP_DRAW_ACTIVE),
            if seed % 23 == 0 { 1 } else { 0 },
        );
        c.bus.write32(
            GAME_GP.wrapping_add(GP_TEST_SELECT),
            if (seed / 4) % 2 == 0 { 0 } else { 0xdead_beef },
        );
        for off in [GP_LOD_THRESHOLD0, GP_LOD_THRESHOLD1, GP_LOD_THRESHOLD2] {
            c.bus.write32(GAME_GP.wrapping_sub(off), 0x3c23_d70a);
        }

        // Random baseline for every synthetic fixture object.
        fill(c, &mut r, SELF - 0x100, (0x6c00 + 0x200) / 4);
        fill(c, &mut r, VOBJ, 0x400 / 4);
        fill(c, &mut r, TOP, 0x200 / 4);
        fill(c, &mut r, BONES, 0x1000 / 4);
        fill(c, &mut r, MDL, 0x100 / 4);
        fill(c, &mut r, CHUNKS, 0x100 / 4);
        fill(c, &mut r, SUBS, 0x400 / 4);
        fill(c, &mut r, LISTS, 0x200 / 4);
        fill(c, &mut r, INDICES, 0x400 / 4);
        fill(c, &mut r, LOD_W, 0x40 / 4);
        fill(c, &mut r, REFS, 0x2000 / 4);

        // Graphics-manager object.
        c.bus.write32(SELF + GM_TOP, TOP);
        c.bus.write32(SELF + GM_VTABLE, VOBJ);
        c.bus.write32(SELF + GM_BONES, BONES);
        c.bus.write32(SELF + GM_RING, LIVE_RING);
        c.bus.write32(SELF + GM_BUF_ADDR, PACKETS);
        let tex_ready = if (seed / 3) % 4 == 0 { 1 } else { 0 };
        c.bus.write32(SELF + GM_TEX_READY, tex_ready);
        let deltas = [0i16, 4, 0x14, -4, -0x14];
        c.bus.write16(
            VOBJ + VTABLE_SLOT_DRAW,
            deltas[((seed / 2) % 5) as usize] as u16,
        );
        c.bus.write32(VOBJ + VTABLE_SLOT_DRAW + 4, fakes::FAKE);

        // Depth inputs and the post-call alias mutation pattern.
        let one = 1.0f32.to_bits();
        let mut mat = [0u32; 16];
        mat[0] = one;
        mat[5] = one;
        mat[10] = one;
        mat[15] = one;
        let mut q = [0u32; 4];
        q[0] = 1023.0f32.to_bits();
        q[3] = one;
        let mut brow = [0u32; 4];
        match (seed / 13) % 8 {
            0 => brow[3] = 100.0f32.to_bits(),
            1 => brow[3] = 1009.0f32.to_bits(),
            2 => brow[3] = 1008.0f32.to_bits(),
            3 => {
                q[3] = 0.5f32.to_bits();
                brow[3] = 100.0f32.to_bits();
            }
            4 => {
                q[3] = (-1.0f32).to_bits();
                brow[3] = 100.0f32.to_bits();
            }
            5 => {
                q[0] = 500.0f32.to_bits();
                q[3] = 2.0f32.to_bits();
                brow[3] = 5000.0f32.to_bits();
            }
            6 => {
                q[0] = 2000.0f32.to_bits();
                q[3] = one;
                brow[3] = 5000.0f32.to_bits();
            }
            _ => {
                for i in 0..16 {
                    mat[i] = r.edge_f32();
                }
                for i in 0..4 {
                    q[i] = r.edge_f32();
                    brow[i] = r.edge_f32();
                }
            }
        }
        for i in 0..16u32 {
            c.bus.write32(SELF + GM_WORLD_CLIP + 4 * i, mat[i as usize]);
            c.bus.write32(CTRL_MAT + 4 * i, mat[i as usize]);
        }
        for i in 0..4u32 {
            c.bus
                .write32(SELF + GM_PROJECTION_ROW + 4 * i, q[i as usize]);
            c.bus.write32(CTRL_Q + 4 * i, q[i as usize]);
            c.bus.write32(BONES + BONE_ROW3 + 4 * i, brow[i as usize]);
        }
        let mut post_mat = [0u32; 16];
        post_mat[0] = one;
        post_mat[5] = one;
        post_mat[10] = one;
        post_mat[15] = one;
        for i in 0..16u32 {
            c.bus.write32(CTRL_MAT + 4 * i, post_mat[i as usize]);
        }
        c.bus.write32(CTRL_Q, 2000.0f32.to_bits());
        c.bus.write32(CTRL_Q + 4, 0);
        c.bus.write32(CTRL_Q + 8, 0);
        c.bus.write32(CTRL_Q + 0xc, one);
        c.bus.write32(CTRL_BONE_ROW, 0);
        c.bus.write32(CTRL_BONE_ROW + 4, 0);
        c.bus.write32(CTRL_BONE_ROW + 8, 0);
        c.bus.write32(CTRL_BONE_ROW + 0xc, 5000.0f32.to_bits());

        // Fake controls and counters.
        c.bus.write32(CTRL_UPD_CALLS, 0);
        c.bus.write32(CTRL_SET_CALLS, 0);
        c.bus.write32(CTRL_UPD_CFG, ((seed / 29) % 8) as u32);
        c.bus
            .write32(CTRL_SET_CFG, if (seed / 31) % 3 == 0 { 1 } else { 0 });
        c.bus.write32(CTRL_CHUNK, CHUNKS);
        c.bus.write32(CTRL_TEX, r.next_u32());
        c.bus.write32(CTRL_BONES, BONES);
        c.bus.write32(
            CTRL_UPD_UNWIND,
            match (seed / 37) % 12 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => u32::MAX,
            },
        );
        c.bus.write32(
            CTRL_SET_UNWIND,
            match (seed / 41) % 14 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => u32::MAX,
            },
        );

        // Model, LOD weights, chunks, sub-meshes, lists and DMA refs.
        let base = F + 0x200;
        let num_chunks: i16 = match (seed / 5) % 5 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            _ => 4,
        };
        let num_lods: i16 = match (seed / 11) % 9 {
            0 => 0,
            1 => -1,
            2 => 1,
            3 => 2,
            4 => 3,
            5 => 1,
            6 => 2,
            7 => 3,
            _ => 2,
        };
        c.bus
            .write32(MDL + MDL_CHUNK_OFS, CHUNKS.wrapping_sub(base));
        c.bus.write32(MDL + MDL_LISTS, LISTS);
        c.bus.write32(MDL + MDL_LOD_W, LOD_W);
        c.bus.write16(MDL + MDL_NUM_CHUNKS, num_chunks as u16);
        c.bus.write16(MDL + MDL_NUM_LODS, num_lods as u16);

        let tbits = 0x3c23_d70au32;
        let patterns: [[u32; 3]; 12] = [
            [0, 0, 0],
            [0.5f32.to_bits(), 0, 0],
            [0.005f32.to_bits(), 0.5f32.to_bits(), 0],
            [0.005f32.to_bits(), 0.005f32.to_bits(), 2.0f32.to_bits()],
            [(-1.0f32).to_bits(), 0.5f32.to_bits(), 0],
            [(-0.0f32).to_bits(), 0.2f32.to_bits(), 0],
            [2.0f32.to_bits(), 0, 0],
            [tbits, 0.5f32.to_bits(), 0],
            [0x0000_0001, 0.5f32.to_bits(), 0],
            [(-0.0f32).to_bits(), tbits, 1.0f32.to_bits()],
            [(-1.0f32).to_bits(), 0.1f32.to_bits(), 10.0f32.to_bits()],
            [0, 0, 0.5f32.to_bits()],
        ];
        let wbits = patterns[((seed / 13) % 12) as usize];
        for i in 0..3u32 {
            c.bus.write32(LOD_W + 4 * i, wbits[i as usize]);
        }
        let found = if num_lods > 0 {
            let n = num_lods as usize;
            let c0 = FpuF32(tbits);
            c0.lt(FpuF32(wbits[0])) || (1..n).any(|j| c0.lt(FpuF32(wbits[j])))
        } else {
            false
        };

        let mut chunk_subs = [0u32; 4];
        for i in 0..4u32 {
            chunk_subs[i as usize] = (seed / 3 + i) % 4;
        }
        let flag_set = [0x8001u32, 0x1, 0x100, 0x8100, 0, 0x8000, 0x101];
        let slots = [0i16, 1, 2, 3, -1, 4];
        for i in 0..4u32 {
            let ch = CHUNKS.wrapping_add(CHUNK_STRIDE * i);
            let flags = flag_set[((seed / 11 + 3 * i) % 7) as usize];
            c.bus.write32(ch.wrapping_add(CHUNK_FLAGS), flags);
            c.bus.write32(ch.wrapping_add(CHUNK_TEX), r.next_u32());
            let slot = slots[((seed / 7 + i) % 6) as usize];
            c.bus.write16(ch.wrapping_add(CHUNK_TEX_SLOT), slot as u16);
            c.bus
                .write8(ch.wrapping_add(CHUNK_ALPHA), (r.next_u32() & 0xff) as u8);
            let subs = chunk_subs[i as usize];
            c.bus.write32(ch.wrapping_add(CHUNK_NUM_SUBS), subs);
            let sub_base = SUBS.wrapping_add(0x40 * i);
            c.bus.write32(ch.wrapping_add(CHUNK_SUBS), sub_base);
            for s in 0..3u32 {
                let sub = sub_base.wrapping_add(SUB_STRIDE * s);
                let sub_global = i * 3 + s;
                let refs_ptr = REFS.wrapping_add(0x80 * sub_global);
                c.bus.write32(sub.wrapping_add(SUB_REFS), refs_ptr);
                let cnt: i32 = if found {
                    match (seed.wrapping_add(sub_global * 3)) % 8 {
                        0 => 0,
                        1 => -1,
                        2 => 1,
                        3 => 2,
                        4 => 3,
                        5 => 4,
                        6 => 1,
                        _ => 2,
                    }
                } else {
                    1 + ((seed.wrapping_add(sub_global * 3)) % 4) as i32
                };
                c.bus.write32(sub.wrapping_add(SUB_COUNT), cnt as u32);
                for q in 0..16u32 {
                    let addr = r.next_u32();
                    let block = sub_global * 4 + (q % 4);
                    let data = LOD_DATA.wrapping_add(0x100 * block);
                    c.bus.write32(refs_ptr + 8 * q, addr);
                    c.bus.write32(refs_ptr + 8 * q + 4, data);
                }
            }
        }
        for k in 0..12u32 {
            let list = LISTS.wrapping_add(LIST_STRIDE * k);
            let counts = [0i32, 1, 2, 3, 4, -1];
            let n = counts[((seed / 5 + k) % 6) as usize];
            c.bus.write32(list.wrapping_add(LIST_COUNT), n as u32);
            let idx_ptr = INDICES.wrapping_add(16 * k);
            c.bus.write32(list.wrapping_add(LIST_INDEX), idx_ptr);
            for j in 0..4u32 {
                c.bus.write32(idx_ptr + 4 * j, r.next_u32() & 3);
            }
        }
        for block in 0..48u32 {
            let data = LOD_DATA.wrapping_add(0x100 * block);
            for off in 0..16u32 {
                let v = ((seed + block + off) % 3) as u16;
                c.bus.write16(data.wrapping_add(16 * off), v);
            }
        }

        // Live DeferMan ring fields (count and matrix/scissor indices).
        let ring_counts = [0i32, 7, 2599, 2600, 4000];
        let rc = ring_counts[((seed / 17) % 5) as usize];
        c.bus.write32(LIVE_RING + RING_COUNT, rc as u32);
        c.bus.write32(LIVE_RING + RING_KEY, r.next_u32());
        c.bus.write32(LIVE_RING + RING_SCISSOR, r.next_u32());
        c.bus.write32(RESULT, 0);

        // Arguments (with noncanonical high halves where the old body drops or forwards them).
        let shadow: u32 = if seed % 5 == 0 {
            2
        } else if seed % 2 == 0 {
            0
        } else {
            1
        };
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | SELF as u64;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | MDL as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | base as u64;
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | shadow as u64;
    }

    fn old_entry(c: &mut Cpu) {
        ssx3_ee::s12::f_0037a610__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_entry(c: &mut Cpu) {
        a_ps2_graphics_man_v99(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `PS2GraphicsMan_v99` (`DrawCharModel`). Branches over 240 seeds:
    /// - early `gp+0x1420` active return;
    /// - render-state push, vtable slot 124 (positive/zero/negative delta), outer texReady
    ///   update-or-skip, inner depth texReady update/recompute, shadow flag and the
    ///   shadow-state SetField/SetTest sequence (gp+0x1440 both values);
    /// - depth condition false (`z = 0x400`) and true (with clamp-to-max, w<0 max-to-zero,
    ///   exact 1008/1009 boundary, random edge matrix/vector), plus fake mutation of the
    ///   matrix/q/bone row to exercise the original read points and pre-call bone capture;
    /// - numChunks 0..4 (initial skip and loop tail), chunk flags: `& 1`, `& 0x100`, both
    ///   precedence, `& 0x8000` on/off, and neither (plain tail), shadow 0/1 skipping state
    ///   updates, tex slot positive/negative and SetTexFunction chunk-tex mutation re-read;
    /// - `flag & 1` path: 0..3 sub-meshes, UploadMtx list count -1/0/1..4 (matrix copies and
    ///   empty/negative), event loop, ring full (`count >= 2600`) and record path with
    ///   counts 0/7/2599/2600/4000;
    /// - `flag & 0x100` path: numLods -1/0/1..3, weight-search first-hit/miss-loop/all-miss and
    ///   edge weights, found path with 0..4 sub-meshes, list count -1/0/1..4, sub `count`
    ///   -1/0/1..4 (first/second ref pair, even/odd pointer advance, LOD inner loop 0/1/2
    ///   iterations with hit and miss, end tags, ring record), not-found path with list count
    ///   -1/0/1..4, ref counts 1..4 (skip/one/many refs, end tags, ring record);
    /// - gated callee unwinds at UpdateViewMatrices/SetTexFunction call indices 0/1/2.
    /// Not reached by fixture: due events (native code charges no cycles and the fixture keeps
    /// `next_event` far away); vtable slot 124 unwinds (synthetic miss target never unwinds);
    /// not-found `flag & 0x100` sub ref count <= 0 (the original loops forever on those).
    #[test]
    fn ps2_graphics_man_v99_boundary() {
        install_fakes();
        fakes::boundary(old_entry, new_entry, 960, &setup);
    }
    /// A second set of models: up to three chunks and three levels of detail with weights on both
    /// sides of the thresholds, matrices of edge values, everything not set here zero.
    fn chunks_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x1460, 0);
        c.pc = ENTRY;
        c.bus.write32(GATE, MAGIC);
        for at in [CTRL_UPD_UNWIND, CTRL_SET_UNWIND] {
            c.bus.write32(at, u32::MAX);
        }
        let gp = GAME_GP;
        c.bus.write32(gp + GP_DRAW_ACTIVE, (seed % 13 == 0) as u32);
        c.bus.write32(gp + GP_TEST_SELECT, seed & 1);
        for off in [GP_LOD_THRESHOLD0, GP_LOD_THRESHOLD1, GP_LOD_THRESHOLD2] {
            c.bus.write32(gp - off, 0x3c23_d70a);
        }
        c.bus.write32(SELF + GM_TOP, TOP);
        c.bus.write32(SELF + GM_VTABLE, VOBJ);
        c.bus
            .write16(VOBJ + VTABLE_SLOT_DRAW, (r.next_u32() & 0xfc) as u16);
        c.bus.write32(VOBJ + VTABLE_SLOT_DRAW + 4, fakes::FAKE);
        c.bus.write32(SELF + GM_TEX_READY, (seed >> 1) & 1);
        c.bus.write32(SELF + GM_BONES, BONES);
        c.bus.write32(SELF + GM_BUF_ADDR, PACKETS);
        c.bus.write32(SELF + GM_RING, LIVE_RING);
        fill(c, &mut r, SELF + 0x10b0, 4);
        for i in 0..0x30 {
            let v = r.edge_f32();
            c.bus.write32(SELF + 0x58a0 + 4 * i, v);
        }
        for i in 0..0x60 {
            let v = r.edge_f32();
            c.bus.write32(BONES + 4 * i, v);
        }
        fill(c, &mut r, TOP, 8);
        let count = [2600, 0, 1, 2, 3][((seed >> 2) % 5) as usize];
        c.bus.write32(LIVE_RING + RING_COUNT, count);
        c.bus.write32(LIVE_RING + RING_KEY, r.next_u32());
        c.bus.write32(LIVE_RING + RING_SCISSOR, r.next_u32());

        let base = F + 0x200;
        let (chunks, lods) = ((seed / 5) % 4, 1 + (seed / 3) % 3);
        c.bus.write32(MDL + MDL_CHUNK_OFS, CHUNKS - base);
        c.bus.write32(MDL + MDL_LISTS, LISTS);
        c.bus.write32(MDL + MDL_LOD_W, LOD_W);
        c.bus.write16(MDL + MDL_NUM_CHUNKS, chunks as u16);
        c.bus.write16(MDL + MDL_NUM_LODS, lods as u16);
        let weights = [0.0f32, -1.0, 0.5, 0.005, 2.0];
        for j in 0..3 {
            let w = weights[(r.next_u32() as usize + (seed / 7) as usize * (j + 1)) % 5];
            c.bus.write32(LOD_W + 4 * j as u32, w.to_bits());
        }
        if (seed / 7) % 3 == 0 {
            c.bus.write32(LOD_W, 0.5f32.to_bits());
        }
        for k in 0..10u32 {
            let list = LISTS + LIST_STRIDE * k;
            c.bus.write32(list + LIST_COUNT, r.next_u32() % 4);
            c.bus.write32(list + LIST_INDEX, INDICES + 16 * k);
            for i in 0..4 {
                c.bus.write32(INDICES + 16 * k + 4 * i, r.next_u32() % 4);
            }
        }
        let flags = [0x8001u32, 1, 0x100, 0x8100, 0, 0x8000, 0x101];
        for i in 0..4u32 {
            let ch = CHUNKS + CHUNK_STRIDE * i;
            c.bus
                .write32(ch + CHUNK_FLAGS, flags[((seed / 11 + 3 * i) % 7) as usize]);
            c.bus.write32(ch + CHUNK_TEX, r.next_u32());
            c.bus.write16(ch + CHUNK_TEX_SLOT, r.next_u32() as u16 & 3);
            c.bus.write8(ch + CHUNK_ALPHA, r.next_u32() as u8);
            c.bus.write32(ch + CHUNK_NUM_SUBS, 1 + (seed / 2 + i) % 3);
            let subs = SUBS + 0x40 * i;
            c.bus.write32(ch + CHUNK_SUBS, subs);
            for s in 0..3u32 {
                let refs = REFS + (i * 3 + s) * 0x80;
                c.bus.write32(subs + SUB_STRIDE * s + SUB_REFS, refs);
                c.bus.write32(
                    subs + SUB_STRIDE * s + SUB_COUNT,
                    1 + (seed / 5 + i + s) % 4,
                );
                for q in 0..8u32 {
                    c.bus.write32(refs + 8 * q, r.next_u32());
                    c.bus
                        .write32(refs + 8 * q + 4, LOD_DATA + 0x80 * (r.next_u32() % 30));
                }
            }
        }
        for q in 0..(0x2000 / 32) {
            c.bus.write16(LOD_DATA + 32 * q, 1);
        }
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = sx(MDL);
        c.g[A2][0] = sx(base);
        c.g[A3][0] = ((seed / 3) % 2) as u64;
    }

    /// The second set of models, each call of them in turn not coming back, and events due in the
    /// loops, delivered there or coming back at the loop's head (the typed function has no event
    /// checks).
    #[test]
    fn ps2_graphics_man_v99_chunks() {
        use crate::difftest::events::{drive, schedule};
        fn driven(c: &mut Cpu) {
            drive(c, ssx3_ee::s12::f_0037a610__generated);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        install_fakes();
        fakes::boundary(old_entry, new_entry, 240, &chunks_setup);
        fakes::boundary_mapped_unwinding(
            old_entry,
            new_entry,
            2400,
            12,
            &chunks_setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
        fakes::boundary(driven, new_entry, 480, &|c, seed| {
            chunks_setup(c, seed);
            let mut r = Rng(0x37_a610 ^ (seed as u64) << 20);
            let args = [c.g[A2], c.g[A3]];
            schedule(c, &mut r, seed, ENTRY);
            [c.g[A2], c.g[A3]] = args;
            c.g[GP][0] = sx(GAME_GP);
            if seed % 3 != 0 {
                c.next_event = c.cycles + r.next_u32() as u64 % 3000;
            }
        });
    }
}
