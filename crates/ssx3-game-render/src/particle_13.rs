//! `particle_13` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-13`): the grid mesh's strip split and DMA packet build, and the
//! graphics manager's display-mode table build.
//!
//! The grid mesh object, its strip table, the two row tables and the DMA packets stay in guest
//! RAM at their original layouts, reached through the named offsets below; the display-mode
//! entries are the game's table at `0x0044b440` and the manager fields at `+0x59c4`/`+0x59cc`.
//! Calls into code that is still register-level stay `call_full`/`call_ptr` calls by address
//! with whole 64-bit argument lanes, so the call logs match the generated twins' calls through
//! the shard wrappers.
//!
//! Floats: `PS2GraphicsMan_BuildDisplayModeTable` reproduces the old `cvt.s.w` + `mul.s` for
//! the KiB value with [`FpuF32`] (`1/1024` at `0x3a800000`) and passes the 64-bit double result
//! of `__extendsfdf2` on to `sprintf` in `t1`. The grid functions do integer/pointer arithmetic
//! only (all sizes are 32-bit wrapping sums sign-extended for the old signed compares).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them (`__extendsfdf2` takes only `f12`; the
//! `Gs_CalcBufferSizeInPages`/`sprintf` argument lanes are kept), `At`/`f20` leftovers, the
//! `MULT` LO/HI leftovers of `BuildDmaPacket`, and event back-edge delivery timing in loops
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due; the
//! old event checks stay at the same back edges). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `EA_MemSet(void*, int, u32)` (0x003e6448).
const EA_MEM_SET: u32 = 0x003e_6448;
/// `Gs_CalcBufferSizeInPages(PS2GraphicsMan*, int, int, int, int, int)` (0x0037bc40).
const GS_CALC_BUFFER_SIZE_IN_PAGES: u32 = 0x0037_bc40;
/// `__extendsfdf2(float)` (0x00413af8): returns the double word in `v0`.
const GCC_EXTENDSFDF2: u32 = 0x0041_3af8;
/// `sprintf(char*, const char*, ...)` (0x00417828).
const SPRINTF: u32 = 0x0041_7828;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `cPS2GridMesh` layout.
const GMESH_STRIPS: u32 = 0x0c;
const GMESH_STRIP_STRIDE: u32 = 0x0c;
const GMESH_STRIP_SIZE: u32 = 0x0;
const GMESH_STRIP_ROWS: u32 = 0x4;
const GMESH_STRIP_VERTS: u32 = 0x8;
const GMESH_STRIP_COUNT: u32 = 0x18c;
const GMESH_PACKET_QWC: u32 = 0x1a8;

/// Row-table entry `{ vertices, positions, uvs, colours }`.
const ROW_STRIDE: u32 = 0x10;
const ROW_POSITIONS: u32 = 0x4;
const ROW_UVS: u32 = 0x8;
const ROW_COLORS: u32 = 0xc;

/// DMA tag `cnt` (id 1; quadwords in the low half).
const GRID_DMA_CNT: u64 = 0x1000_0000;
/// DMA tag `ret` with one quadword: the packet's tail.
const GRID_DMA_RET_1: u64 = 0x6000_0001;

/// VIF `STCYCL 1,1` / `STMOD 0` pair and `STROW` (1.0f x 4).
const GRID_VIF_STCYCL_STMOD: u64 = 0x0500_0000_0100_0101;
const GRID_VIF_STROW_HI: u64 = 0x3000_0000_0000_0000;
const GRID_VIF_ONES: u64 = 0x3f80_0000_3f80_0000;
/// VIF `ITOP 0` (high half; low half a NOP).
const GRID_VIF_ITOP_HI: u64 = 0x0400_0000_0000_0000;
/// VIF `UNPACK V4-32` of 2 quadwords (the GIF tag and its registers).
const GRID_VIF_UNPACK_V4_32_2: u64 = 0x6c02_8000;
const GRID_VIF_UNPACK_V2_8: u64 = 0x6600_0000;
const GRID_VIF_UNPACK_V2_16_MASKED: u64 = 0x7500_0000;
const GRID_VIF_UNPACK_V3_16_MASKED: u64 = 0x7900_0000;
const GRID_VIF_UNPACK_V4_5: u64 = 0x6f00_0000;
/// `UNPACK` address flag: relative to `TOPS`.
const GRID_VIF_TOPS: u64 = 0x8000;
/// VIF `STMASK` (low half) with its mask word (high half).
const GRID_VIF_STMASK_UV: u64 = 0x5050_5050_2000_0000;
const GRID_VIF_STMASK_POS: u64 = 0x4040_4040_2000_0000;
/// VIF `STCYCL 1,1` in the high half.
const GRID_VIF_STCYCL_HI: u64 = 0x0100_0101u64 << 32;
/// VIF `MSCAL` (the microprogram address goes in the low bits).
const GRID_VIF_MSCAL: u64 = 0x1400_0000;
/// The VU1 microprograms (byte addresses): the first batch's and the rest.
const GRID_VU1_FIRST: u64 = 0x2320;
const GRID_VU1_NEXT: u64 = 0x2358;
/// GIF tag: `EOP`, `PRE` + `PRIM` 0x5c, `NREG` 3; registers `ST`, `RGBAQ`, `XYZ2`.
const GRID_GIF_EOP: u64 = 0x8000;
const GRID_GIF_PRIM: u64 = 0xb900u64 << 38;
const GRID_GIF_NREG_3: u64 = 3u64 << 60;
const GRID_GIF_REGS: u64 = 0x412;

/// `PS2GraphicsMan` fields for the display-mode table.
const RF_MODE_COUNT: u32 = 0x59c4;
const RF_MODE_TABLE: u32 = 0x59cc;

/// Display-mode entry fields and the game's table.
const DME_WIDTH: u32 = 0x88;
const DME_HEIGHT: u32 = 0x8c;
const DME_DISP_PSM: u32 = 0x90;
const DME_DRAW_PSM: u32 = 0x94;
const DME_ZPSM: u32 = 0x98;
const DME_MODE_STRIDE: u32 = 0xa4;
const DME_DISPLAY_MODES: u32 = 0x0044_b440;
const DME_DISPLAY_MODE_COUNT: u64 = 8;
const DME_NAME_FORMAT: u32 = 0x0049_28e8;

/// `1 / 1024`.
const BUILD_DISPLAY_MODE_TABLE_PER_K: u32 = 0x3a80_0000;
/// The table build loop's head (event check).
const BUILD_DISPLAY_MODE_TABLE_NEXT: u32 = 0x0037_bb80;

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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The rounding step of `BuildStrips`'s size pass (`base + count`, plus one when the part does
/// not fill whole quadwords; all 32-bit wrapping).
fn grid_strip_round_up(base: u32, count: u32, whole: bool) -> u32 {
    if whole {
        base.wrapping_add(count)
    } else {
        base.wrapping_add(1).wrapping_add(count)
    }
}

/// Bytes `count` elements take in the packet, rounded up to whole quadwords (`1 << shift`
/// elements per quadword), as `BuildDmaPacket` computes them: `a0 = count / per_qw` toward
/// zero, `v0 = (a0 + (remainder != 0)) * 16`; a negative count takes the add `per_qw - 1` arm.
fn grid_dma_qw_bytes(count: u32, shift: u32) -> u32 {
    let mut qwords = count.wrapping_add((1u32 << shift) - 1);
    if (count as i32) >= 0 {
        qwords = count;
    }
    let rem = count.wrapping_shl(4 - shift) & 0xf;
    let qwords = ((qwords as i32) >> shift) as u32;
    let rounded = if rem == 0 {
        qwords
    } else {
        qwords.wrapping_add(1)
    };
    rounded.wrapping_shl(4)
}

// --- cPS2GridMesh_BuildStrips (0x385eb0). ------------------------------------------------------

/// `int cPS2GridMesh_BuildStrips(cPS2GridMesh* self, int rows, int row_verts)`
/// (0x00385eb0): split the strip rows into VU1 batches whose estimated input size stays below
/// 219 quadwords (the first batch starts at 29, later ones at 2; a row adds `3 * row_verts +
/// 1`), then add up the DMA packet's quadwords per batch (headers plus the row, uv, position
/// and colour data rounded to quadwords; plus 2 for the packet's head and tail) into
/// `PACKET_QWC`. Returns the packet's bytes. `rows` is compared whole as a signed 64-bit lane on
/// the first pass and sign-extended from its low word after each row.
pub fn c_ps2_grid_mesh_build_strips(c: &mut Cpu, this: u32, rows_lane: u64, row_verts: u32) -> u32 {
    let strips = this.wrapping_add(GMESH_STRIPS);
    c.sw(this.wrapping_add(GMESH_STRIP_COUNT), 0);
    c.sw(strips.wrapping_add(GMESH_STRIP_ROWS), 0);
    c.sw(strips.wrapping_add(GMESH_STRIP_VERTS), 0);
    let row_add = row_verts.wrapping_mul(3).wrapping_add(1);
    let mut rows_left = rows_lane;
    let rows_base = strips.wrapping_add(GMESH_STRIP_ROWS);
    let verts_base = strips.wrapping_add(GMESH_STRIP_VERTS);

    loop {
        // Restart the current batch's size.
        let count_top = c.lw(this.wrapping_add(GMESH_STRIP_COUNT)) as u32;
        let offset_top = count_top.wrapping_mul(GMESH_STRIP_STRIDE);
        if count_top == 0 {
            c.sw(strips.wrapping_add(GMESH_STRIP_SIZE), 0x1d);
        } else {
            c.sw(strips.wrapping_add(offset_top), 2);
        }

        // size += rows + 3 * vertices; does one more row fit?
        let count_a = c.lw(this.wrapping_add(GMESH_STRIP_COUNT)) as u32;
        let offset_a = count_a.wrapping_mul(GMESH_STRIP_STRIDE);
        let rows_ptr_a = rows_base.wrapping_add(offset_a);
        let strip_ptr_a = strips.wrapping_add(offset_a);
        let strip_rows = c.lw(rows_ptr_a) as u32;
        let size_a = (c.lw(strip_ptr_a) as u32).wrapping_add(strip_rows);
        c.sw(strip_ptr_a, size_a as u64);

        let count_b = c.lw(this.wrapping_add(GMESH_STRIP_COUNT)) as u32;
        let offset_b = count_b.wrapping_mul(GMESH_STRIP_STRIDE);
        let verts_ptr_b = verts_base.wrapping_add(offset_b);
        let strip_verts = c.lw(verts_ptr_b) as u32;
        let strip_ptr_b = strips.wrapping_add(offset_b);
        let three_verts = strip_verts.wrapping_shl(1).wrapping_add(strip_verts);
        let size_b = (c.lw(strip_ptr_b) as u32).wrapping_add(three_verts);
        c.sw(strip_ptr_b, size_b as u64);

        let count_c = c.lw(this.wrapping_add(GMESH_STRIP_COUNT)) as u32;
        let offset_c = count_c.wrapping_mul(GMESH_STRIP_STRIDE);
        let strip_ptr_c = strips.wrapping_add(offset_c);
        let size_c = (c.lw(strip_ptr_c) as u32).wrapping_add(row_add);
        let fits = (size_c as i32) < 219;
        if !fits {
            // Full: open the next batch and retry the row there.
            let new_count = count_c.wrapping_add(1);
            let new_offset = new_count.wrapping_mul(GMESH_STRIP_STRIDE);
            c.sw(this.wrapping_add(GMESH_STRIP_COUNT), new_count as u64);
            c.sw(rows_base.wrapping_add(new_offset), 0);
            let count_d = c.lw(this.wrapping_add(GMESH_STRIP_COUNT)) as u32;
            let offset_d = count_d.wrapping_mul(GMESH_STRIP_STRIDE);
            c.sw(verts_base.wrapping_add(offset_d), 0);
        } else {
            // The row goes in this batch.
            c.sw(strip_ptr_c, size_c as u64);
            rows_left = sx((rows_left as u32).wrapping_sub(1));

            let count_e = c.lw(this.wrapping_add(GMESH_STRIP_COUNT)) as u32;
            let offset_e = count_e.wrapping_mul(GMESH_STRIP_STRIDE);
            let rows_ptr_e = rows_base.wrapping_add(offset_e);
            let rows_now = (c.lw(rows_ptr_e) as u32).wrapping_add(1);
            c.sw(rows_ptr_e, rows_now as u64);

            let count_f = c.lw(this.wrapping_add(GMESH_STRIP_COUNT)) as u32;
            let offset_f = count_f.wrapping_mul(GMESH_STRIP_STRIDE);
            let verts_ptr_f = verts_base.wrapping_add(offset_f);
            let verts_now = (c.lw(verts_ptr_f) as u32).wrapping_add(row_verts);
            let last = rows_left == 0;
            c.sw(verts_ptr_f, verts_now as u64);
            if last {
                // Close the last batch.
                let count_g = c.lw(this.wrapping_add(GMESH_STRIP_COUNT)) as u32;
                let closed = count_g.wrapping_add(1);
                c.sw(this.wrapping_add(GMESH_STRIP_COUNT), closed as u64);
            }
        }

        if (rows_left as i64) <= 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0038_5ef0);
        }
    }

    // Packet quadwords, batch by batch.
    let strip_count_lane = c.lw(this.wrapping_add(GMESH_STRIP_COUNT));
    let no_strips = (strip_count_lane as i64) <= 0;
    c.sw(this.wrapping_add(GMESH_PACKET_QWC), 1);
    if !no_strips {
        let mut verts_walk = verts_base;
        let mut batch_count = strip_count_lane as u32;
        let mut rows_walk = rows_base;
        loop {
            // Headers (7 or 6 + 1) and the row data: rows halfwords.
            let a0 = c.lw(rows_walk) as u32;
            let a1 = c.lw(verts_walk) as u32;
            let v0_lt = (a0 as i32) >= 0;
            let mut v1 = a0.wrapping_add(7);
            if v0_lt {
                v1 = a0;
            }
            let a2_lt = (a1 as i32) >= 0;
            v1 = ((v1 as i32) >> 3) as u32;
            let mut v0 = a1.wrapping_add(3);
            let mut a3 = v1.wrapping_add(7);
            let mut a0_shift = a0.wrapping_shl(1);
            let v1_plus_6 = v1.wrapping_add(6);
            if a2_lt {
                v0 = a1;
            }
            a0_shift &= 0xf;
            let mut a1_shift = a1.wrapping_shl(2);
            if a0_shift == 0 {
                a3 = v1_plus_6;
            }
            a1_shift &= 0xf;
            let v1_uv = ((v0 as i32) >> 2) as u32;
            let whole_uv = a1_shift == 0;
            a3 = a3.wrapping_add(1);
            // + uvs: 4 per quadword.
            let total1 = grid_strip_round_up(a3, v1_uv, whole_uv);

            // + colours: 8 per quadword.
            let verts2 = c.lw(verts_walk) as u32;
            let a3_col = total1.wrapping_add(1);
            let v1_lt = (verts2 as i32) >= 0;
            let mut a0_col = verts2.wrapping_add(7);
            if v1_lt {
                a0_col = verts2;
            }
            let v0_col = verts2.wrapping_shl(1) & 0xf;
            let whole_col = v0_col == 0;
            let v1_col = ((a0_col as i32) >> 3) as u32;
            let total2 = grid_strip_round_up(a3_col, v1_col, whole_col);

            // + positions: 6 bytes each.
            let verts3 = c.lw(verts_walk) as u32;
            let a3_pos = total2.wrapping_add(1);
            let v0_pos = verts3.wrapping_mul(6);
            let v1_lt_pos = (v0_pos as i32) >= 0;
            let mut a0_pos = v0_pos.wrapping_add(0xf);
            if v1_lt_pos {
                a0_pos = v0_pos;
            }
            let v0_pos_low = v0_pos & 0xf;
            let whole_pos = v0_pos_low == 0;
            let v1_pos = ((a0_pos as i32) >> 4) as u32;
            let total3 = grid_strip_round_up(a3_pos, v1_pos, whole_pos);

            let packet = c.lw(this.wrapping_add(GMESH_PACKET_QWC)) as u32;
            let a3_add = total3.wrapping_add(1);
            verts_walk = verts_walk.wrapping_add(GMESH_STRIP_STRIDE);
            rows_walk = rows_walk.wrapping_add(GMESH_STRIP_STRIDE);
            let updated = packet.wrapping_add(a3_add);
            batch_count = (batch_count as u32).wrapping_sub(1);
            let more = batch_count != 0;
            c.sw(this.wrapping_add(GMESH_PACKET_QWC), updated as u64);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0038_6028);
            }
        }
    }

    let qwc = (c.lw(this.wrapping_add(GMESH_PACKET_QWC)) as u32).wrapping_add(2);
    c.sw(this.wrapping_add(GMESH_PACKET_QWC), qwc as u64);
    qwc.wrapping_shl(4)
}

// --- cPS2GridMesh_BuildDmaPacket (0x386128). ---------------------------------------------------

/// `void cPS2GridMesh_BuildDmaPacket(cPS2GridMesh* self, int rows, int row_verts,
/// RowEntry* row_tab, u128* packet)` (0x00386128): clear the packet and write it: a `cnt` tag,
/// then per batch the VIF set-up, the GIF tag, the row data (`row_verts` per row), the masked uv
/// / position / colour unpacks with room for the vertex data and an `MSCAL`, and a `ret` tail.
/// Each row's entry in `row_tab` gets its vertex count and where its positions, uvs and colours
/// go in the packet. The incoming `row_tab` and `packet` lanes are passed whole to `EA_MemSet`
/// and the incoming `rows` lane is ignored (the old body overwrites `a1` with 0).
pub fn c_ps2_grid_mesh_build_dma_packet(
    c: &mut Cpu,
    this: u32,
    row_verts: u32,
    row_tab_full: u64,
    packet_full: u64,
) -> R<()> {
    let row_tab = row_tab_full as u32;
    let mut cursor = packet_full as u32;
    let clear_qwc = c.lw(this.wrapping_add(GMESH_PACKET_QWC));
    call_full(
        c,
        EA_MEM_SET,
        [
            packet_full,
            0,
            sx((clear_qwc as u32).wrapping_shl(4)),
            row_tab_full,
            0,
            0,
            0,
            0,
        ],
    )?;

    // Head: cnt tag over the whole packet but the head and the tail.
    let head = cursor;
    let after_qwc = c.lw(this.wrapping_add(GMESH_PACKET_QWC));
    let cnt_tag = sx((after_qwc as u32).wrapping_sub(3)) | GRID_DMA_CNT;
    c.sd(head.wrapping_add(8), 0);
    c.sd(head, cnt_tag);
    let strip_count_lane = c.lw(this.wrapping_add(GMESH_STRIP_COUNT));
    let no_strips = (strip_count_lane as i64) <= 0;
    cursor = cursor.wrapping_add(0x10);
    if !no_strips {
        let rows_base = this.wrapping_add(GMESH_STRIPS + GMESH_STRIP_ROWS);
        let verts_base = this.wrapping_add(GMESH_STRIPS + GMESH_STRIP_VERTS);
        let mscal_next = ((GRID_VU1_NEXT >> 3) | GRID_VIF_MSCAL) << 32;
        let mscal_first = ((GRID_VU1_FIRST >> 3) | GRID_VIF_MSCAL) << 32;
        let mut batch: u32 = 0;
        let mut rows_done: u32 = 0;
        let mut unpack_base: u32 = 0x1b;
        loop {
            if batch != 0 {
                unpack_base = 0;
            }
            let batch_offset = batch.wrapping_mul(GMESH_STRIP_STRIDE);
            // VIF set-up, the GIF tag and the row-count unpack.
            let q0 = cursor;
            c.sd(q0, GRID_VIF_STCYCL_STMOD);
            c.sd(q0.wrapping_add(8), GRID_VIF_STROW_HI);
            let unpack = (GRID_VIF_UNPACK_V4_32_2 | unpack_base as u64) << 32;
            c.sd(q0.wrapping_add(0x10), GRID_VIF_ONES);
            c.sd(q0.wrapping_add(0x18), GRID_VIF_ONES);
            cursor = cursor.wrapping_add(0x20);

            let verts_field = verts_base.wrapping_add(batch_offset);
            let rows_field = rows_base.wrapping_add(batch_offset);
            let q1 = cursor;
            c.sd(q1, GRID_VIF_ITOP_HI);
            c.sd(q1.wrapping_add(8), unpack);
            let verts_tag = c.lw(verts_field);
            c.sd(q1.wrapping_add(0x18), GRID_GIF_REGS);
            let tag = verts_tag | GRID_GIF_EOP | GRID_GIF_PRIM | GRID_GIF_NREG_3;
            c.sd(q1.wrapping_add(0x10), tag);
            let rows_count = c.lw(rows_field);
            c.sd(q1.wrapping_add(0x20), rows_count);
            let verts_count = c.lw(verts_field);
            c.sd(q1.wrapping_add(0x30), 0);
            c.sd(q1.wrapping_add(0x28), verts_count);
            let rows_count2 = c.lw(rows_field) as u32;
            let row_cmd = rows_count2.wrapping_shl(16)
                | (GRID_VIF_TOPS as u32)
                | unpack_base.wrapping_add(2)
                | (GRID_VIF_UNPACK_V2_8 as u32);
            c.sd(q1.wrapping_add(0x38), (row_cmd as u64) << 32);
            cursor = cursor.wrapping_add(0x40);

            let rows_loaded = c.lw(rows_field);
            let no_rows = (rows_loaded as i64) <= 0;
            let mut t1: u32 = 0;
            if !no_rows {
                // One halfword per row: its vertex count.
                let mut row_cursor = cursor;
                let row_count_addr = rows_base.wrapping_add(batch.wrapping_mul(GMESH_STRIP_STRIDE));
                loop {
                    c.sh(row_cursor, row_verts as u64);
                    t1 = t1.wrapping_add(1);
                    let rows_now = c.lw(row_count_addr);
                    let more = (sx(t1) as i64) < (rows_now as i64);
                    row_cursor = row_cursor.wrapping_add(2);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x0038_62e0);
                    }
                }
            }

            let rows = c.lw(rows_base.wrapping_add(batch.wrapping_mul(GMESH_STRIP_STRIDE)));
            let rows_bytes = grid_dma_qw_bytes(rows as u32, 3);

            // Masked unpack of the uvs (V2-16).
            let a0_uv = cursor.wrapping_add(rows_bytes);
            let batch_offset = batch.wrapping_mul(GMESH_STRIP_STRIDE);
            cursor = a0_uv;
            let verts_field_uv = verts_base.wrapping_add(batch_offset);
            let rows_field_uv = rows_base.wrapping_add(batch_offset);
            let verts_first = c.lw(verts_field_uv);
            let rows_uv = c.lw(rows_field_uv) as u32;
            c.sd(cursor, GRID_VIF_STMASK_UV);
            let rows_uv2 = rows_uv.wrapping_add(2);
            let verts_uv = c.lw(verts_field_uv) as u32;
            let position_base = unpack_base.wrapping_add(rows_uv2);
            let v0_uv = position_base.wrapping_add(verts_first as u32);
            let t1_colour = v0_uv.wrapping_add(verts_first as u32);
            let uv_cmd = v0_uv
                | verts_uv.wrapping_shl(16)
                | (GRID_VIF_TOPS as u32)
                | (GRID_VIF_UNPACK_V2_16_MASKED as u32);
            c.sd(cursor.wrapping_add(8), (uv_cmd as u64) << 32);
            cursor = cursor.wrapping_add(0x10);
            let verts = c.lw(verts_field_uv);
            let uv_base = cursor;
            let uv_bytes = grid_dma_qw_bytes(verts as u32, 2);

            // Masked unpack of the positions (V3-16).
            let t0_pos = cursor.wrapping_add(uv_bytes);
            let batch_offset = batch.wrapping_mul(GMESH_STRIP_STRIDE);
            cursor = t0_pos;
            let verts_field_pos = verts_base.wrapping_add(batch_offset);
            c.sd(cursor, GRID_VIF_STMASK_POS);
            let verts_pos = c.lw(verts_field_pos);
            let pos_cmd = (verts_pos as u32).wrapping_shl(16)
                | (GRID_VIF_TOPS as u32)
                | position_base
                | (GRID_VIF_UNPACK_V3_16_MASKED as u32);
            c.sd(cursor.wrapping_add(8), (pos_cmd as u64) << 32);
            cursor = cursor.wrapping_add(0x10);
            let verts_pos2 = c.lw(verts_field_pos);
            let pos_base = cursor;
            let pos_product = (verts_pos2 as u32).wrapping_mul(6);
            let position_bytes = grid_dma_qw_bytes(pos_product, 4);

            // Unpack of the colours (V4-5).
            let a0_col = cursor.wrapping_add(position_bytes);
            let batch_offset = batch.wrapping_mul(GMESH_STRIP_STRIDE);
            cursor = a0_col;
            c.sd(cursor, GRID_VIF_STCYCL_HI);
            let verts_field_col = verts_base.wrapping_add(batch_offset);
            let verts_col = c.lw(verts_field_col);
            let col_cmd = (verts_col as u32).wrapping_shl(16)
                | (GRID_VIF_TOPS as u32)
                | t1_colour
                | (GRID_VIF_UNPACK_V4_5 as u32);
            c.sd(cursor.wrapping_add(8), (col_cmd as u64) << 32);
            cursor = cursor.wrapping_add(0x10);
            let verts_col2 = c.lw(verts_field_col);
            let colour_base = cursor;
            let colour_bytes = grid_dma_qw_bytes(verts_col2 as u32, 3);

            // Start the microprogram.
            let a0_mscal = cursor.wrapping_add(colour_bytes);
            let later = batch != 0;
            cursor = a0_mscal;
            c.sd(cursor, 0);
            c.sd(
                cursor.wrapping_add(8),
                if later { mscal_next } else { mscal_first },
            );

            // Row table entries: vertex count and data pointers.
            cursor = cursor.wrapping_add(0x10);
            let rows_field_tab = rows_base.wrapping_add(batch.wrapping_mul(GMESH_STRIP_STRIDE));
            let rows_tab = c.lw(rows_field_tab);
            let no_rows_tab = (rows_tab as i64) <= 0;
            let mut rows_written: u32 = 0;
            if !no_rows_tab {
                let batch_offset = batch.wrapping_mul(GMESH_STRIP_STRIDE);
                let rows_field_loop = rows_base.wrapping_add(batch_offset);
                let mut a3_colours = colour_base;
                let mut row_iter: u32 = 0;
                let mut a1_uvs = uv_base;
                let t2_col_step = row_verts.wrapping_shl(2);
                let t3_uv_step = row_verts.wrapping_shl(1);
                let mut a0_entry = rows_done.wrapping_shl(4).wrapping_add(row_tab);
                loop {
                    let fp = row_iter.wrapping_mul(6);
                    let entry = a0_entry;
                    c.sw(entry.wrapping_add(ROW_UVS), a1_uvs as u64);
                    c.sw(entry.wrapping_add(ROW_COLORS), a3_colours as u64);
                    rows_written = rows_written.wrapping_add(1);
                    c.sw(entry, row_verts as u64);
                    rows_done = rows_done.wrapping_add(1);
                    a3_colours = a3_colours.wrapping_add(t3_uv_step);
                    a1_uvs = a1_uvs.wrapping_add(t2_col_step);
                    let pos_ptr = fp.wrapping_add(pos_base);
                    row_iter = row_iter.wrapping_add(row_verts);
                    c.sw(entry.wrapping_add(ROW_POSITIONS), pos_ptr as u64);
                    let rows_now = c.lw(rows_field_loop);
                    let more = (sx(rows_written) as i64) < (rows_now as i64);
                    a0_entry = a0_entry.wrapping_add(ROW_STRIDE);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x0038_6530);
                    }
                }
            }

            let strip_count = c.lw(this.wrapping_add(GMESH_STRIP_COUNT));
            let next_batch = batch.wrapping_add(1);
            let more_batches = (sx(next_batch) as i64) < (strip_count as i64);
            batch = next_batch;
            if !more_batches {
                break;
            }
            unpack_base = 0x1b;
            if event_due(c) {
                deliver_event_here(c, 0x0038_61f8);
            }
        }
    }

    // Tail: ret tag and STCYCL.
    let tail = cursor;
    c.sd(tail.wrapping_add(0x18), GRID_VIF_STCYCL_HI);
    c.sd(tail, GRID_DMA_RET_1);
    c.sd(tail.wrapping_add(8), 0);
    c.sd(tail.wrapping_add(0x10), 0);
    Ok(())
}

// --- PS2GraphicsMan_BuildDisplayModeTable (0x37bb10). -----------------------------------------

/// `void PS2GraphicsMan_BuildDisplayModeTable(PS2GraphicsMan* self)`
/// (0x0037bb10): point the manager at the game's eight display modes and name each one
/// `"<width>x<height>x<bpp> (<size>k)"`: the bpp from the draw format (PSMCT16: 16, PSMCT24:
/// 24, else 32), the size in KiB from `Gs_CalcBufferSizeInPages` (its count times 256 bytes).
/// `__extendsfdf2`'s double result is forwarded whole in `t1` to `sprintf`.
pub fn ps2_graphics_man_build_display_mode_table(c: &mut Cpu, self_full: u64) -> R<()> {
    let gm = self_full as u32;
    c.sw(gm.wrapping_add(RF_MODE_COUNT), DME_DISPLAY_MODE_COUNT);
    c.sw(gm.wrapping_add(RF_MODE_TABLE), sx(DME_DISPLAY_MODES));
    let mut done: u32 = 0;
    let mut offset: u32 = 0;
    let mut entry_name: u32 = DME_DISPLAY_MODES;
    let mut height_field: u32 = DME_DISPLAY_MODES.wrapping_add(DME_HEIGHT);
    let per_k = FpuF32(BUILD_DISPLAY_MODE_TABLE_PER_K);
    loop {
        // The bpp in the name.
        let hf = height_field;
        let draw_psm = c.lw(hf.wrapping_add(DME_DRAW_PSM - DME_HEIGHT));
        let disp_addr = offset.wrapping_add(DME_DISPLAY_MODES.wrapping_add(DME_DISP_PSM));
        done = done.wrapping_add(1);
        offset = offset.wrapping_add(DME_MODE_STRIDE);
        let mut bpp: u32 = 32;
        let psm16 = draw_psm == 2;
        let v1 = draw_psm ^ 1;
        if psm16 {
            bpp = 16;
        } else if v1 == 0 {
            bpp = 24;
        }

        // The buffers' size.
        let width = c.lw(hf.wrapping_sub(DME_HEIGHT - DME_WIDTH));
        let height = c.lw(hf);
        let draw = c.lw(hf.wrapping_add(DME_DRAW_PSM - DME_HEIGHT));
        let zpsm = c.lw(hf.wrapping_add(DME_ZPSM - DME_HEIGHT));
        let disp = c.lw(disp_addr);
        let page_qwc_v0 = call_full(
            c,
            GS_CALC_BUFFER_SIZE_IN_PAGES,
            [self_full, width, height, disp, draw, zpsm, 0, 0],
        )?;
        let page_v0 = sx((page_qwc_v0 as u32).wrapping_shl(8));
        let kib = FpuF32::from_i32((page_v0 as u32) as i32) * per_k;
        c.f[12] = kib.0;
        let double_bits = call_full(c, GCC_EXTENDSFDF2, [0, 0, 0, 0, 0, 0, 0, 0])?;

        // The name.
        let width2 = c.lw(hf.wrapping_sub(DME_HEIGHT - DME_WIDTH));
        let name = entry_name;
        let height2 = c.lw(hf);
        let bpp_arg = bpp;
        let format = sx(DME_NAME_FORMAT);
        call_full(
            c,
            SPRINTF,
            [
                name as u64,
                format,
                width2,
                height2,
                bpp_arg as u64,
                double_bits,
                0,
                0,
            ],
        )?;

        height_field = height_field.wrapping_add(DME_MODE_STRIDE);
        let count = c.lw(gm.wrapping_add(RF_MODE_COUNT));
        let more = (sx(done) as i64) < (count as i64);
        entry_name = entry_name.wrapping_add(DME_MODE_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, BUILD_DISPLAY_MODE_TABLE_NEXT);
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_c_ps2_grid_mesh_build_strips(c: &mut Cpu) {
    let v = c_ps2_grid_mesh_build_strips(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_c_ps2_grid_mesh_build_dma_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_grid_mesh_build_dma_packet(c, arg(c, 0), arg(c, 2), arg64(c, 3), arg64(c, 4));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_build_display_mode_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_build_display_mode_table(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_5eb0,
        a_c_ps2_grid_mesh_build_strips,
        "cPS2GridMesh_BuildStrips",
    ),
    (
        0x0038_6128,
        a_c_ps2_grid_mesh_build_dma_packet,
        "cPS2GridMesh_BuildDmaPacket",
    ),
    (
        0x0037_bb10,
        a_ps2_graphics_man_build_display_mode_table,
        "PS2GraphicsMan_BuildDisplayModeTable",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic.
    const GATE: u32 = DATA + 0x3960;
    const MAGIC: u32 = 0x5e25_0027;

    /// This module's private fixture block: `DATA+0x108_0000..DATA+0x10c_0000`.
    const F: u32 = DATA + 0x108_0000;
    const RESULT: u32 = F;

    // --- cPS2GridMesh_BuildStrips. --------------------------------------------------------------

    const GRID_STRIP_ROWS: [i32; 10] = [-1, 0, 1, 2, 3, 4, 5, 8, 9, 17];
    const GRID_ROW_VERTS: [i32; 12] = [1, 2, 3, 4, 6, 8, 12, 16, 20, -3, 63, 71];

    fn grid_strips_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x385e_b0, 0);
        c.pc = 0x0038_5eb0;
        let this = F + 0x1000;
        fill(c, &mut r, this, 0x200 / 4);
        c.bus.write64(RESULT, 0);
        let rows = GRID_STRIP_ROWS[(seed % GRID_STRIP_ROWS.len() as u32) as usize];
        let row_verts = GRID_ROW_VERTS
            [((seed / GRID_STRIP_ROWS.len() as u32) % GRID_ROW_VERTS.len() as u32) as usize];
        let rows_lane = match seed % 13 {
            0 => (0x0000_0001u64 << 32) | rows as u32 as u64,
            1 => 0xffff_ffff_0000_0000u64 | rows as u32 as u64,
            2 => 0x1234_5678_0000_0000u64 | rows as u32 as u64,
            _ => sx(rows as u32),
        };
        c.g[A0][0] = sx(this);
        c.g[A1][0] = rows_lane;
        c.g[A2][0] = sx(row_verts as u32);
    }

    /// `cPS2GridMesh_BuildStrips` against the generated body. Branches reached: rows negative
    /// (one body pass, `<= 0` break), zero, positive; the first batch (size 29) and later ones
    /// (size 2); rows fitting and a full batch (`size >= 219`, opening the next batch and
    /// retrying), negative `row_verts` (always fits), the last-row close (`count++`); the
    /// 64-bit rows lane with nonzero upper words; size rounding whole / rounded up for the row
    /// data, uvs, colours and positions; no-strips pass (`STRIP_COUNT <= 0`) and the per-batch
    /// qword pass including multiple batches and 12-byte strip walk. Event checks are never due
    /// at 60 Hz (native charges no cycles; the fixture keeps `next_event` at the budget).
    #[test]
    fn c_ps2_grid_mesh_build_strips_boundary() {
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00385eb0__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_c_ps2_grid_mesh_build_strips(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            240,
            &grid_strips_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_BuildDmaPacket. -----------------------------------------------------------

    const DMA_EA_MEM_SET: u32 = 0x003e_6448;
    const DMA_MESH: u32 = F + 0x1000;
    const DMA_PACKET: u32 = F + 0x20000;
    const DMA_ROWS: u32 = F + 0x30000;
    const DMA_UNWIND: u32 = F + 0x40;

    const DMA_STRIP_ROWS: [i32; 10] = [-8, -2, -1, 0, 1, 2, 3, 5, 8, 9];
    const DMA_STRIP_VERTS: [i32; 12] = [-8, -4, -3, 0, 1, 2, 3, 4, 6, 8, 12, 20];
    const DMA_ROW_VERTS: [i32; 10] = [-5, -3, 0, 1, 2, 3, 4, 6, 8, 12];

    fn fake_dma_mem_set(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dma_mem_set),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, DMA_EA_MEM_SET, ra);
        if c.bus.read32(DMA_UNWIND) != 0 {
            c.pc = 0xdead_0001;
        }
    }

    fn install_dma_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_dma_mem_set,
                prev_cell(fake_dma_mem_set),
            );
        });
    }

    fn dma_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x3861_28, 0);
        c.bus.write32(GATE, MAGIC);
        c.pc = 0x0038_6128;
        let this = DMA_MESH;
        fill(c, &mut r, this, 0x74);
        fill(c, &mut r, DMA_PACKET, 0x400);
        fill(c, &mut r, DMA_ROWS, 0x100);
        let strip_count = match seed % 16 {
            0 => 0u32,
            1 => 0xffff_ffffu32,
            _ => 2 + (seed / 16 % 2),
        };
        c.bus
            .write32(this.wrapping_add(GMESH_STRIP_COUNT), strip_count);
        let qwc = match seed % 8 {
            0 => 5u32,
            1 => 0xffff_ffffu32,
            2 => 0x8000_0005u32,
            _ => 9 + r.next_u32() % 40,
        };
        c.bus.write32(this.wrapping_add(GMESH_PACKET_QWC), qwc);
        let strips = strip_count.min(4);
        for i in 0..strips {
            let strip = this + GMESH_STRIPS + i * GMESH_STRIP_STRIDE;
            let rows = DMA_STRIP_ROWS[((seed / 3 + i * 2) % DMA_STRIP_ROWS.len() as u32) as usize];
            let verts =
                DMA_STRIP_VERTS[((seed / 5 + i * 3) % DMA_STRIP_VERTS.len() as u32) as usize];
            c.bus.write32(strip + GMESH_STRIP_ROWS, rows as u32);
            c.bus.write32(strip + GMESH_STRIP_VERTS, verts as u32);
        }
        let row_verts = DMA_ROW_VERTS[((seed / 7) % DMA_ROW_VERTS.len() as u32) as usize] as u32;
        let row_tab = DMA_ROWS;
        let packet = DMA_PACKET;
        c.g[A0][0] = sx(this);
        c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.g[A2][0] = match seed % 3 {
            0 => sx(row_verts),
            1 => (0x1234_5678u64 << 32) | row_verts as u64,
            _ => sx(row_verts),
        };
        c.g[A3][0] = match seed % 4 {
            0 => sx(row_tab),
            1 => (0xabcd_0000u64 << 32) | row_tab as u64,
            _ => sx(row_tab),
        };
        c.g[T0][0] = match seed % 5 {
            0 => sx(packet),
            1 => (0x1111_2222u64 << 32) | packet as u64,
            _ => sx(packet),
        };
        c.bus
            .write32(DMA_UNWIND, if seed % 37 == 36 { 1 } else { 0 });
    }

    /// `cPS2GridMesh_BuildDmaPacket` against the generated body (fake `EA_MemSet`, gated on the
    /// module word; the packet, row table and mesh are private-fixture objects). Branches
    /// reached: no strips (`STRIP_COUNT` 0 and negative); one and multiple batches first /
    /// later (`MSCAL` first and later, unpack base `0x1b` and 0); per batch rows negative/zero
    /// (skip row data and row entries), one row and several rows (loop `more` true/false);
    /// `grid_dma_qw_bytes` for rows, verts, position bytes and colours with nonnegative and
    /// negative counts, whole and rounded-up remainders; row-data halfwords written with
    /// `row_verts`; row entries cumulative across batches; the `cnt` tag with normal, high-bit
    /// and `-1` packet quadword counts; `EA_MemSet` unwinds on selected seeds (after its call
    /// log). Event checks are never due at 60 Hz.
    #[test]
    fn c_ps2_grid_mesh_build_dma_packet_boundary() {
        install_dma_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00386128__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_c_ps2_grid_mesh_build_dma_packet(c);
        }
        fakes::boundary(old_entry, new_entry, 344, &dma_setup);
    }

    // --- PS2GraphicsMan_BuildDisplayModeTable. -------------------------------------------------

    const DISPLAY_GS_ADDR: u32 = 0x0037_bc40;
    const DISPLAY_GCC_ADDR: u32 = 0x0041_3af8;
    const DISPLAY_SPRINTF_ADDR: u32 = 0x0041_7828;
    const DISPLAY_JOURNAL: u32 = F + 0x1000;
    const DISPLAY_COUNT: u32 = F + 0x1800;
    const DISPLAY_UNWIND: u32 = F + 0x1804;

    fn display_common(c: &mut Cpu, addr: u32, record_t: bool, high_v0: bool) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(DISPLAY_COUNT);
        fakes::fake(c, addr, ra);
        if record_t {
            c.bus.write64(DISPLAY_JOURNAL + 16 * n, c.g[T0][0]);
            c.bus.write64(DISPLAY_JOURNAL + 16 * n + 8, c.g[T1][0]);
        }
        if high_v0 {
            c.g[V0][0] |= 0x5a5a_0000_0000_0000;
        }
        c.bus.write32(DISPLAY_COUNT, n + 1);
        if n == c.bus.read32(DISPLAY_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
        }
    }

    fn fake_display_gs_calc_buffer_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_display_gs_calc_buffer_size),
                ssx3_ee::s12::f_0037bc40__generated,
            );
        }
        display_common(c, DISPLAY_GS_ADDR, true, true);
    }

    fn fake_display_extendsfdf2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_display_extendsfdf2),
                ssx3_ee::s15::f_00413af8__generated,
            );
        }
        display_common(c, DISPLAY_GCC_ADDR, false, true);
    }

    fn fake_display_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_display_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        display_common(c, DISPLAY_SPRINTF_ADDR, true, false);
    }

    fn install_display_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037BC40),
                fake_display_gs_calc_buffer_size,
                prev_cell(fake_display_gs_calc_buffer_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00413AF8),
                fake_display_extendsfdf2,
                prev_cell(fake_display_extendsfdf2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_display_sprintf,
                prev_cell(fake_display_sprintf),
            );
        });
    }

    fn display_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x37bb_10, 0);
        c.bus.write32(GATE, MAGIC);
        c.pc = 0x0037_bb10;
        for i in 0..8u32 {
            let e = DME_DISPLAY_MODES + i * DME_MODE_STRIDE;
            fill(c, &mut r, e, DME_MODE_STRIDE / 4);
            c.bus
                .write32(e + DME_WIDTH, 0x100 + 0x40 * ((i + seed / 3) % 8));
            c.bus
                .write32(e + DME_HEIGHT, 0xe0 + 0x20 * ((3 * i + seed / 24) % 8));
            c.bus.write32(
                e + DME_DISP_PSM,
                [0u32, 1, 2, 0x13][((i + seed / 3) % 4) as usize],
            );
            c.bus.write32(
                e + DME_DRAW_PSM,
                [2u32, 1, 0, 0x31][((i + seed % 3) % 4) as usize],
            );
            c.bus.write32(
                e + DME_ZPSM,
                [0x30u32, 0x31, 0x32, 0x3a, 0x02, 0x40, 0xffff_ff30]
                    [((i + seed / 24) % 7) as usize],
            );
        }
        let this = F + 0x8000;
        fill(c, &mut r, this + 0x5900, 0x100 / 4);
        fill(c, &mut r, DISPLAY_JOURNAL, 0x180 / 4);
        c.bus.write32(DISPLAY_COUNT, 0);
        c.bus.write32(DISPLAY_UNWIND, (seed / 3) % 25);
        let self_full = match seed % 7 {
            0 => ((r.next_u32() as u64) << 32) | this as u64,
            _ => sx(this),
        };
        c.g[A0][0] = self_full;
    }

    /// `PS2GraphicsMan_BuildDisplayModeTable` against the generated body with the three
    /// callees faked on the module word (their `t0`/`t1` lanes and the whole 64-bit
    /// `__extendsfdf2` result forwarded to `sprintf` are journaled in private fixture RAM;
    /// `__extendsfdf2` and the page-count fake set nonzero high `v0` words). Branches reached:
    /// all three bpp arms (PSMCT16, PSMCT24, other), the eight-entry loop and its exit, every
    /// call site unwinding in turn (seed digit `seed / 3 % 25`, 24 = none) and the complete
    /// run. Event checks are never due at 60 Hz.
    #[test]
    fn ps2_graphics_man_build_display_mode_table_boundary() {
        install_display_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0037bb10__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_build_display_mode_table(c);
        }
        fakes::boundary(old_entry, new_entry, 150, &display_setup);
    }
}
