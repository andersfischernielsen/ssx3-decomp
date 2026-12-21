//! `particle_12` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-12`): the GS frame-format check, the GS image uploader, the
//! `cPS2GridMesh` constructor and its three row-table update passes (`v04`, `v05`, `v06`).
//!
//! The grid mesh, its row tables and the upload's scratchpad packet buffer stay in guest RAM /
//! scratchpad at their game layouts, reached through the named offsets below. Calls into code
//! that is still register-level (`cPS2GridMesh_BuildStrips`, `cPS2GridMesh_BuildDmaPacket`,
//! `cPS2GridMesh_PackUV`/`PackColor`/`PackPosition`, `operator new` and `Dma_SendGifChain`) stay
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated twins' (including the fifth `t0` argument of `BuildDmaPacket`).
//!
//! Floats: none of these functions performs float arithmetic; the constructor copies the two
//! scale float words as raw bits. The upload's `div`/`mult` go through `crate::abi` so the old
//! LO/HI results are kept. The grid-mesh `mult`/`madd` scratch arithmetic is plain wrapping
//! 32-bit arithmetic (its low word is all that is stored or compared).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! incidental LO/HI and register leftovers of the grid-mesh bodies, event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make a loop event
//! due; the old event checks stay at the same heads), and stale argument registers for callees
//! that ignore them. The GIF-channel wait advances the clock in wait rounds, as the old polling
//! loop did, with a one-second fatal bound. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cPS2GridMesh_BuildStrips(cPS2GridMesh*, int rows, int row_verts)` (0x0038_5eb0).
const C_PS2_GRID_MESH_BUILD_STRIPS: u32 = 0x0038_5eb0;
/// `cPS2GridMesh_BuildDmaPacket(self, rows, row_verts, row_tab, packet)` (0x0038_6128).
const C_PS2_GRID_MESH_BUILD_DMA_PACKET: u32 = 0x0038_6128;
/// `cPS2GridMesh_PackUV(self, base, index, uv)` (0x0038_5ba0).
const C_PS2_GRID_MESH_PACK_UV: u32 = 0x0038_5ba0;
/// `cPS2GridMesh_PackColor(self, base, index, colour)` (0x0038_5aa0).
const C_PS2_GRID_MESH_PACK_COLOR: u32 = 0x0038_5aa0;
/// `cPS2GridMesh_PackPosition(self, base, index, pos)` (0x0038_5a38).
const C_PS2_GRID_MESH_PACK_POSITION: u32 = 0x0038_5a38;
/// `operator new(unsigned long size, const char* name, unsigned int flags, int)` (0x0031_7e30).
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `Dma_SendGifChain(void* chain, int flags)` (0x0037_1f98).
const DMA_SEND_GIF_CHAIN: u32 = 0x0037_1f98;

// --- GS format constants and upload packet layout. --------------------------------------------

const PSM_CT32: u64 = 0x00;
const PSM_CT24: u64 = 0x01;
const PSM_CT16: u64 = 0x02;
const PSM_CT16S: u64 = 0x0a;
const PSM_T8: u64 = 0x13;
const PSM_T4: u64 = 0x14;
const PSM_Z32: u64 = 0x30;
const PSM_Z24: u64 = 0x31;
const PSM_Z16: u64 = 0x32;
const PSM_Z16S: u64 = 0x3a;

/// The frame-format jump table's extent (`psm < 0x3b`).
const GS_FRAME_PSM_CASES: u64 = 0x3b;
/// Formats with a bytes-per-row table entry (`psm < 0x15`).
const GS_UPLOAD_PSM_CASES: u64 = 0x15;

/// Base of the upload's DMA chain in scratchpad (`0x7000_0000`).
const GS_UPLOAD_PACKET: u32 = 0x7000_0000;
/// At most this many pixel bytes per chunk (`0x7_fff0`).
const GS_UPLOAD_CHUNK_BYTES: u32 = 0x7_fff0;
const PACKET_SIZE: u32 = 0x90;

const PKT_DMA_TAG: u32 = 0x00;
const PKT_GIF_TAG: u32 = 0x10;
const PKT_BITBLTBUF: u32 = 0x20;
const PKT_TRXPOS: u32 = 0x30;
const PKT_TRXREG: u32 = 0x40;
const PKT_TEXFLUSH: u32 = 0x50;
const PKT_TRXDIR: u32 = 0x60;
const PKT_IMAGE_TAG: u32 = 0x70;
const PKT_PIXELS_TAG: u32 = 0x80;

const DMA_CNT_7: u64 = 0x1000_0007;
const DMA_REF: u64 = 0x3000_0000;
const GIF_AD_5: u64 = 0x1000_0000_0000_0005;
const GIF_REG_AD: u64 = 0xe;
const GIF_IMAGE: u64 = 0x0800_0000_0000_0000;
const GIF_EOP: u64 = 0x8000;
const GS_BITBLTBUF: u64 = 0x50;
const GS_TRXPOS: u64 = 0x51;
const GS_TRXREG: u64 = 0x52;
const GS_TRXDIR: u64 = 0x53;
const GS_TEXFLUSH: u64 = 0x3f;

/// GIF channel control register and its start bit.
const GIF_CHCR: u32 = 0x1000_a000;
const DMA_CHCR_STR: u32 = 0x100;
/// One NTSC scanline and the wait-round bound (about a second).
const HSYNC_CYCLES: u64 = 294_912_000 * 1001 / 60_000 / 263;
const MAX_WAIT_ROUNDS: u32 = 0x4000;

// --- cPS2GridMesh layout. ----------------------------------------------------------------------

const GM_VTABLE_PTR: u32 = 0x04;
const GM_VTABLE: u32 = 0x0049_3208;
/// `D_00492E18`, the allocation tag passed to `operator new`.
const GM_ALLOC_NAME: u64 = 0x0049_2e18;

const GM_COLUMNS: u32 = 0x190;
const GM_VERTEX_ROWS: u32 = 0x192;
const GM_SCALE: u32 = 0x194;
const GM_PACK_SCALE: u32 = 0x198;
const GM_BUFFER: u32 = 0x19c;
const GM_TAB_INDEX: u32 = 0x1a0;
const GM_PACKED: u32 = 0x1a4;
const GM_PACKETS: u32 = 0x1ac;
const GM_ROW_TABS: u32 = 0x1b4;
const GM_ROWS: u32 = 0x1bc;
const GM_ROW_VERTS: u32 = 0x1c0;
const GM_FIELD_1C4: u32 = 0x1c4;
const GM_VALID: u32 = 0x1c8;

const GM_ROW_STRIDE: u32 = 0x10;
const GM_ROW_POSITIONS: u32 = 0x04;
const GM_ROW_UVS: u32 = 0x08;
const GM_ROW_COLORS: u32 = 0x0c;

/// `gp` offsets of the scale and position pack scale (`gp - 0x2738`, `gp - 0x2734`).
const GP_SCALE: u32 = 0x2738;
const GP_PACK_SCALE: u32 = 0x2734;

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

/// Let a polling round advance to the next event (at most one scanline) and deliver events due
/// at `head`; halt after about a second of rounds.
fn wait_round(c: &mut Cpu, round: &mut u32, head: u32, what: &str) -> bool {
    *round += 1;
    if *round > MAX_WAIT_ROUNDS {
        (c.hooks.fatal)(c, head, what);
        return false;
    }
    let step = c.next_event.saturating_sub(c.cycles).clamp(1, HSYNC_CYCLES);
    c.cycles += step;
    if c.cycles >= c.next_event {
        deliver_event_here(c, head);
    }
    true
}

/// Wait for the GIF channel's start bit to clear.
fn wait_gif_idle(c: &mut Cpu) -> R<()> {
    let mut rounds = 0u32;
    while (c.lw(GIF_CHCR) as u32) & DMA_CHCR_STR != 0 {
        if !wait_round(
            c,
            &mut rounds,
            0x0038_38a8,
            "Gs_UploadImage: the GIF channel stays busy",
        ) {
            return Err(Unwound);
        }
    }
    Ok(())
}

/// The back row table index: 1 when `TAB_INDEX` is 0, else 0.
#[inline]
fn grid_mesh_back_index(tab_word: u32) -> u32 {
    (tab_word == 0) as u32
}

/// `mult` low word: `sx((a.low * b.low))`.
#[inline]
fn mul_lane(a: u32, b: u32) -> u64 {
    sx(a.wrapping_mul(b)) as u64
}

// --- Gs_IsValidFramePsm (0x37bd38). ------------------------------------------------------------

/// `bool Gs_IsValidFramePsm(void* self, int psm, int zPsm)` (0x0037_bd38): whether depth format
/// `zpsm` goes with frame format `psm`. The 32/24-bit frame formats (and CT16S, Z32, Z24, Z16S)
/// take Z32, Z24 or Z16S (Z32/Z24 on the low word only, Z16S whole-register), CT16 and Z16 take
/// only Z16, other formats none.
pub fn gs_is_valid_frame_psm(psm: u64, zpsm: u64) -> u32 {
    if psm >= GS_FRAME_PSM_CASES {
        return 0;
    }
    match psm {
        PSM_CT32 | PSM_CT24 | PSM_CT16S | PSM_Z32 | PSM_Z24 | PSM_Z16S => {
            let low = zpsm as u32;
            ((low.wrapping_sub(PSM_Z32 as u32) < 2) || zpsm == PSM_Z16S) as u32
        }
        PSM_CT16 | PSM_Z16 => (zpsm == PSM_Z16) as u32,
        _ => 0,
    }
}

// --- Gs_UploadImage (0x383808). ----------------------------------------------------------------

/// `void Gs_UploadImage(void* self, void* pixels, int dbp, int width, int height, int dbw,
/// int psm, int x, int y)` (0x0038_3808): upload a `width` x `height` image of format `psm` to
/// GS memory at block `dbp` (buffer width `dbw` pixels), position (`x`, `y`). Waits for the GIF
/// channel, then builds in scratchpad one DMA packet per chunk of at most `0x7fff0` bytes and
/// sends the chain with `Dma_SendGifChain(0x70000000, 6)`.
pub fn gs_upload_image(
    c: &mut Cpu,
    pixels: u32,
    dbp: u32,
    width_full: u64,
    height_full: u64,
    dbw: u32,
    psm: u64,
    x: u32,
    y: u32,
) -> R<()> {
    let width = width_full as u32;
    let mut bpr: u32 = 0;
    if psm < GS_UPLOAD_PSM_CASES {
        bpr = match psm {
            PSM_CT32 => width.wrapping_shl(2),
            PSM_CT24 => width.wrapping_mul(3),
            PSM_CT16 | PSM_CT16S => width.wrapping_shl(1),
            PSM_T8 => width,
            PSM_T4 => ((width as i32) >> 1) as u32,
            _ => 0,
        };
    }

    wait_gif_idle(c)?;

    let bitbltbuf = ((dbp as u64) << 32)
        | ((((dbw as i32) >> 6) as u32 as u64) << 48)
        | (((psm as u32) as u64) << 56);
    let mut height = height_full;
    let mut src = pixels;
    let mut y = y;
    let mut packet = GS_UPLOAD_PACKET;
    loop {
        // `div` leaves LO = signed quotient sign-extended, as the old body reloads it.
        let (q, _r) = crate::abi::div(c, GS_UPLOAD_CHUNK_BYTES, bpr);
        let limit_rows = sx(q) as u64;
        let rows_lane = if (height as i64) < (limit_rows as i64) {
            height
        } else {
            limit_rows
        };
        let rows = rows_lane as u32;
        let rows_shift = rows_lane.wrapping_shl(32);
        let trxpos = ((x as u64) << 32) | ((y as u64) << 48);
        wr64(c, packet.wrapping_add(PKT_TRXPOS), trxpos);
        wr64(c, packet.wrapping_add(PKT_DMA_TAG), DMA_CNT_7);
        let t6 = (src as u64) << 32;
        wr64(c, packet.wrapping_add(PKT_DMA_TAG + 8), 0);
        wr64(c, packet.wrapping_add(PKT_GIF_TAG), GIF_AD_5);
        wr64(c, packet.wrapping_add(PKT_GIF_TAG + 8), GIF_REG_AD);
        wr64(c, packet.wrapping_add(PKT_BITBLTBUF), bitbltbuf);
        wr64(c, packet.wrapping_add(PKT_BITBLTBUF + 8), GS_BITBLTBUF);
        wr64(c, packet.wrapping_add(PKT_TRXPOS + 8), GS_TRXPOS);
        wr64(c, packet.wrapping_add(PKT_TRXREG + 8), GS_TRXREG);
        wr64(c, packet.wrapping_add(PKT_TEXFLUSH), 0);
        wr64(c, packet.wrapping_add(PKT_TEXFLUSH + 8), GS_TEXFLUSH);
        wr64(c, packet.wrapping_add(PKT_TRXDIR), 0);
        wr64(c, packet.wrapping_add(PKT_TRXDIR + 8), GS_TRXDIR);
        wr64(c, packet.wrapping_add(PKT_IMAGE_TAG + 8), 0);

        let trxreg = width_full | rows_shift;
        let prod = crate::abi::mult(c, bpr, rows);
        let byte_count = sx(prod) as u64;
        height = sx(height.wrapping_sub(rows_lane) as u32) as u64;
        wr64(c, packet.wrapping_add(PKT_TRXREG), trxreg);
        let qwc_lane = sx(((byte_count as u32 as i32) >> 4) as u32) as u64;
        let image_tag = (qwc_lane | GIF_EOP) | GIF_IMAGE;
        let last = height == 0;
        wr64(c, packet.wrapping_add(PKT_IMAGE_TAG), image_tag);
        let tag = if last {
            qwc_lane | t6
        } else {
            (t6 | DMA_REF) | qwc_lane
        };
        wr64(c, packet.wrapping_add(PKT_PIXELS_TAG), tag);
        y = y.wrapping_add(rows);
        let prod2 = crate::abi::mult(c, bpr, rows);
        wr64(c, packet.wrapping_add(PKT_PIXELS_TAG + 8), 0);
        packet = packet.wrapping_add(PACKET_SIZE);
        src = src.wrapping_add(prod2);
        if height == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0038_3918);
        }
    }

    call_full(
        c,
        DMA_SEND_GIF_CHAIN,
        [GS_UPLOAD_PACKET as u64, 6, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cPS2GridMesh_ctor (0x385138). -------------------------------------------------------------

/// `cPS2GridMesh* cPS2GridMesh_ctor(cPS2GridMesh* self, int columns, int vertex_rows, int a3,
/// int alloc_flags)` (0x0038_5138): set up the grid (vtable, sizes, scale from
/// `gp-0x2738`/`gp-0x2734`), split it into VU1 batches, allocate one block for the two DMA
/// packets and the two row tables, and build both packets. `VALID` says whether the allocation
/// succeeded. Returns the whole 64-bit `self`.
pub fn c_ps2_grid_mesh_ctor(
    c: &mut Cpu,
    this_full: u64,
    columns: u32,
    vertex_rows: u32,
    field_1c4: u32,
    flags_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let scale = rd32(c, gp.wrapping_sub(GP_SCALE));
    let pack_scale = rd32(c, gp.wrapping_sub(GP_PACK_SCALE));
    let row_verts = columns.wrapping_shl(1);
    let row_verts_lane = sx(row_verts) as u64;
    let rows = vertex_rows.wrapping_sub(1);
    let rows_lane = sx(rows) as u64;

    wr32(c, this.wrapping_add(GM_ROW_VERTS), row_verts);
    wr32(c, this.wrapping_add(GM_FIELD_1C4), field_1c4);
    wr32(c, this.wrapping_add(GM_SCALE), scale);
    wr32(c, this.wrapping_add(GM_PACK_SCALE), pack_scale);
    c.sh(this.wrapping_add(GM_COLUMNS), columns as u64);
    c.sh(this.wrapping_add(GM_VERTEX_ROWS), vertex_rows as u64);
    wr32(c, this.wrapping_add(GM_ROWS), rows);
    wr32(c, this.wrapping_add(GM_VTABLE_PTR), GM_VTABLE);

    let sz_full = call_full(
        c,
        C_PS2_GRID_MESH_BUILD_STRIPS,
        [this_full, rows_lane, row_verts_lane, 0, 0, 0, 0, 0],
    )?;
    let rows_for_size = rd32(c, this.wrapping_add(GM_ROWS));
    let sz = sz_full as u32;
    let alloc_size = sx(sz
        .wrapping_shl(1)
        .wrapping_add(rows_for_size.wrapping_shl(5))) as u64;
    let buffer_full = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [alloc_size, GM_ALLOC_NAME, flags_full, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(GM_BUFFER), buffer_full as u32);
    if buffer_full == 0 {
        wr32(c, this.wrapping_add(GM_VALID), 0);
        return Ok(this_full);
    }

    let buffer = buffer_full as u32;
    let rows_now = rd32(c, this.wrapping_add(GM_ROWS));
    let packet1 = buffer.wrapping_add(sz);
    wr32(c, this.wrapping_add(GM_PACKETS + 4), packet1);
    let row_tabs0 = packet1.wrapping_add(sz);
    wr32(c, this.wrapping_add(GM_ROW_TABS), row_tabs0);
    let row_tabs1 = row_tabs0.wrapping_add(rows_now.wrapping_shl(4));
    let row_verts_now = rd32(c, this.wrapping_add(GM_ROW_VERTS));
    wr32(c, this.wrapping_add(GM_VALID), 1);
    wr32(c, this.wrapping_add(GM_ROW_TABS + 4), row_tabs1);
    wr32(c, this.wrapping_add(GM_PACKETS), buffer);
    call_full(
        c,
        C_PS2_GRID_MESH_BUILD_DMA_PACKET,
        [
            this_full,
            sx(rows_now) as u64,
            sx(row_verts_now) as u64,
            sx(row_tabs0) as u64,
            buffer_full,
            0,
            0,
            0,
        ],
    )?;

    let rows2 = rd32(c, this.wrapping_add(GM_ROWS));
    let row_verts2 = rd32(c, this.wrapping_add(GM_ROW_VERTS));
    let row_tabs1_now = rd32(c, this.wrapping_add(GM_ROW_TABS + 4));
    let packet1_now = rd32(c, this.wrapping_add(GM_PACKETS + 4));
    call_full(
        c,
        C_PS2_GRID_MESH_BUILD_DMA_PACKET,
        [
            this_full,
            sx(rows2) as u64,
            sx(row_verts2) as u64,
            sx(row_tabs1_now) as u64,
            sx(packet1_now) as u64,
            0,
            0,
            0,
        ],
    )?;

    wr32(c, this.wrapping_add(GM_PACKED), 0);
    wr32(c, this.wrapping_add(GM_TAB_INDEX), u32::MAX);
    Ok(this_full)
}

// --- cPS2GridMesh_v04 (0x385410). --------------------------------------------------------------

/// `void cPS2GridMesh_v04(cPS2GridMesh* self, const float (*uvs)[2])` (0x0038_5410): pack the
/// texture coordinates of every vertex pair (this row's vertex, the next row's) into the back
/// row table, then mark the mesh packed. Leaves `v0 = 1`.
pub fn c_ps2_grid_mesh_v04(c: &mut Cpu, this_full: u64, uvs: u32) -> R<u32> {
    let this = this_full as u32;
    let tab_word = rd32(c, this.wrapping_add(GM_TAB_INDEX));
    let rows_word = rd32(c, this.wrapping_add(GM_ROWS));
    let back = grid_mesh_back_index(tab_word);
    if (rows_word as i32) <= 0 {
        wr32(c, this.wrapping_add(GM_PACKED), 1);
        return Ok(1);
    }

    let row_tabs_slot = this
        .wrapping_add(GM_ROW_TABS)
        .wrapping_add(back.wrapping_shl(2));
    let mut row: u32 = 0;
    loop {
        let columns = c.lhu(this.wrapping_add(GM_COLUMNS)) as u32;
        let row_table = rd32(c, row_tabs_slot);
        let strip = row_table.wrapping_add(row.wrapping_mul(GM_ROW_STRIDE));
        let i0 = mul_lane(row, columns) as u32;
        let i1 = i0.wrapping_add(columns);
        let mut idx: u32 = 0;
        let mut col: u32 = 0;
        if columns != 0 {
            let mut uv_this = uvs.wrapping_add(i0.wrapping_shl(3));
            let mut uv_next = uvs.wrapping_add(i1.wrapping_shl(3));
            loop {
                let row_uvs = c.lw(strip.wrapping_add(GM_ROW_UVS));
                call_full(
                    c,
                    C_PS2_GRID_MESH_PACK_UV,
                    [
                        this_full,
                        row_uvs,
                        sx(idx) as u64,
                        sx(uv_this) as u64,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                col = col.wrapping_add(1);
                let row_uvs = c.lw(strip.wrapping_add(GM_ROW_UVS));
                call_full(
                    c,
                    C_PS2_GRID_MESH_PACK_UV,
                    [
                        this_full,
                        row_uvs,
                        sx(idx.wrapping_add(1)) as u64,
                        sx(uv_next) as u64,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                idx = idx.wrapping_add(2);
                let columns_now = c.lhu(this.wrapping_add(GM_COLUMNS)) as u32;
                uv_this = uv_this.wrapping_add(8);
                let more = (sx(col) as i64) < (columns_now as i64);
                uv_next = uv_next.wrapping_add(8);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0038_54a0);
                }
            }
        }
        let rows_now = rd32(c, this.wrapping_add(GM_ROWS));
        let next_row = row.wrapping_add(1);
        let more = (sx(next_row) as i64) < (rows_now as i32 as i64);
        if !more {
            break;
        }
        row = next_row;
        if event_due(c) {
            deliver_event_here(c, 0x0038_5468);
        }
    }
    wr32(c, this.wrapping_add(GM_PACKED), 1);
    Ok(1)
}

// --- cPS2GridMesh_v05 (0x385530). --------------------------------------------------------------

/// `void cPS2GridMesh_v05(cPS2GridMesh* self, const Vec3* positions,
/// const float (*colours)[4])` (0x0038_5530): pack the colour and position of every vertex pair
/// (this row's vertex, the next row's) into the back row table, then mark the mesh packed.
/// Leaves `v0 = 1`.
pub fn c_ps2_grid_mesh_v05(c: &mut Cpu, this_full: u64, positions: u32, colours: u32) -> R<u32> {
    let this = this_full as u32;
    let tab_word = rd32(c, this.wrapping_add(GM_TAB_INDEX));
    let back = grid_mesh_back_index(tab_word);
    let rows_word = rd32(c, this.wrapping_add(GM_ROWS));
    if (rows_word as i32) <= 0 {
        wr32(c, this.wrapping_add(GM_PACKED), 1);
        return Ok(1);
    }

    let row_tabs_slot = this
        .wrapping_add(GM_ROW_TABS)
        .wrapping_add(back.wrapping_shl(2));
    let mut row: u32 = 0;
    loop {
        let columns = c.lhu(this.wrapping_add(GM_COLUMNS)) as u32;
        let next_row = row.wrapping_add(1);
        let row_table = rd32(c, row_tabs_slot);
        let strip = row_table.wrapping_add(row.wrapping_mul(GM_ROW_STRIDE));
        let i0 = mul_lane(row, columns) as u32;
        let i1 = i0.wrapping_add(columns);
        if columns != 0 {
            let mut pos_this = positions.wrapping_add(i0.wrapping_mul(12));
            let mut pos_next = positions.wrapping_add(i1.wrapping_mul(12));
            let mut col_this = colours.wrapping_add(i0.wrapping_shl(4));
            let mut col_next = colours.wrapping_add(i1.wrapping_shl(4));
            let mut idx: u32 = 0;
            let mut col: u32 = 0;
            loop {
                let row_colors = c.lw(strip.wrapping_add(GM_ROW_COLORS));
                call_full(
                    c,
                    C_PS2_GRID_MESH_PACK_COLOR,
                    [
                        this_full,
                        row_colors,
                        sx(idx) as u64,
                        sx(col_this) as u64,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                let idx_plus_one = idx.wrapping_add(1);
                let row_positions = c.lw(strip.wrapping_add(GM_ROW_POSITIONS));
                call_full(
                    c,
                    C_PS2_GRID_MESH_PACK_POSITION,
                    [
                        this_full,
                        row_positions,
                        sx(idx) as u64,
                        sx(pos_this) as u64,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                col = col.wrapping_add(1);
                let row_colors = c.lw(strip.wrapping_add(GM_ROW_COLORS));
                call_full(
                    c,
                    C_PS2_GRID_MESH_PACK_COLOR,
                    [
                        this_full,
                        row_colors,
                        sx(idx_plus_one) as u64,
                        sx(col_next) as u64,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                idx = idx.wrapping_add(2);
                let row_positions = c.lw(strip.wrapping_add(GM_ROW_POSITIONS));
                call_full(
                    c,
                    C_PS2_GRID_MESH_PACK_POSITION,
                    [
                        this_full,
                        row_positions,
                        sx(idx_plus_one) as u64,
                        sx(pos_next) as u64,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                pos_this = pos_this.wrapping_add(0x0c);
                let columns_now = c.lhu(this.wrapping_add(GM_COLUMNS)) as u32;
                col_this = col_this.wrapping_add(0x10);
                pos_next = pos_next.wrapping_add(0x0c);
                let more = (sx(col) as i64) < (columns_now as i64);
                col_next = col_next.wrapping_add(0x10);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0038_55f0);
                }
            }
        }
        let rows_now = rd32(c, this.wrapping_add(GM_ROWS));
        let more = (sx(next_row) as i64) < (rows_now as i32 as i64);
        if !more {
            break;
        }
        row = next_row;
        if event_due(c) {
            deliver_event_here(c, 0x0038_5590);
        }
    }
    wr32(c, this.wrapping_add(GM_PACKED), 1);
    Ok(1)
}

// --- cPS2GridMesh_v06 (0x3856b8). --------------------------------------------------------------

/// One row of a `cPS2GridMesh_v06` pass (`row`, `row_tabs_slot` the address of the selected
/// row-table slot): pack uv, colour and position of each vertex pair.
fn grid_mesh_v06_row(
    c: &mut Cpu,
    this_full: u64,
    this: u32,
    row: u32,
    row_tabs_slot: u32,
    positions: u32,
    colours: u32,
    uvs: u32,
    column_head: u32,
) -> R<()> {
    let columns = c.lhu(this.wrapping_add(GM_COLUMNS)) as u32;
    let row_table = rd32(c, row_tabs_slot);
    let strip = row_table.wrapping_add(row.wrapping_mul(GM_ROW_STRIDE));
    let i0 = mul_lane(row, columns) as u32;
    let i1 = i0.wrapping_add(columns);
    if columns == 0 {
        return Ok(());
    }

    let mut idx: u32 = 0;
    let mut count: u32 = 0;
    let mut pos_this = positions.wrapping_add(i0.wrapping_mul(12));
    let mut pos_next = positions.wrapping_add(i1.wrapping_mul(12));
    let mut uv_this = uvs.wrapping_add(i0.wrapping_shl(3));
    let mut uv_next = uvs.wrapping_add(i1.wrapping_shl(3));
    let mut col_this = colours.wrapping_add(i0.wrapping_shl(4));
    let mut col_next = colours.wrapping_add(i1.wrapping_shl(4));
    loop {
        let idx_old = idx;
        let row_uvs = c.lw(strip.wrapping_add(GM_ROW_UVS));
        call_full(
            c,
            C_PS2_GRID_MESH_PACK_UV,
            [
                this_full,
                row_uvs,
                sx(idx_old) as u64,
                sx(uv_this) as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        let idx_plus_one = idx_old.wrapping_add(1);
        let row_colors = c.lw(strip.wrapping_add(GM_ROW_COLORS));
        call_full(
            c,
            C_PS2_GRID_MESH_PACK_COLOR,
            [
                this_full,
                row_colors,
                sx(idx_old) as u64,
                sx(col_this) as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        col_this = col_this.wrapping_add(0x10);
        count = count.wrapping_add(1);
        let row_positions = c.lw(strip.wrapping_add(GM_ROW_POSITIONS));
        call_full(
            c,
            C_PS2_GRID_MESH_PACK_POSITION,
            [
                this_full,
                row_positions,
                sx(idx_old) as u64,
                sx(pos_this) as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        idx = idx_old.wrapping_add(2);
        pos_this = pos_this.wrapping_add(0x0c);
        uv_this = uv_this.wrapping_add(8);
        let row_uvs = c.lw(strip.wrapping_add(GM_ROW_UVS));
        call_full(
            c,
            C_PS2_GRID_MESH_PACK_UV,
            [
                this_full,
                row_uvs,
                sx(idx_plus_one) as u64,
                sx(uv_next) as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        uv_next = uv_next.wrapping_add(8);
        let row_colors = c.lw(strip.wrapping_add(GM_ROW_COLORS));
        call_full(
            c,
            C_PS2_GRID_MESH_PACK_COLOR,
            [
                this_full,
                row_colors,
                sx(idx_plus_one) as u64,
                sx(col_next) as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        col_next = col_next.wrapping_add(0x10);
        let row_positions = c.lw(strip.wrapping_add(GM_ROW_POSITIONS));
        call_full(
            c,
            C_PS2_GRID_MESH_PACK_POSITION,
            [
                this_full,
                row_positions,
                sx(idx_plus_one) as u64,
                sx(pos_next) as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        pos_next = pos_next.wrapping_add(0x0c);
        let columns_now = c.lhu(this.wrapping_add(GM_COLUMNS)) as u32;
        let more = (sx(count) as i64) < (columns_now as i64);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, column_head);
        }
    }
    Ok(())
}

/// `void cPS2GridMesh_v06(cPS2GridMesh* self, const Vec3* positions,
/// const float (*colours)[4], const float (*uvs)[2])` (0x0038_56b8): pack uv, colour and
/// position of every vertex pair into the back row table; after a reset (`TAB_INDEX` negative,
/// as the constructor leaves it) select table 0 and fill the front table too. Marks the mesh
/// packed. Leaves `v0 = 1`.
pub fn c_ps2_grid_mesh_v06(
    c: &mut Cpu,
    this_full: u64,
    positions: u32,
    colours: u32,
    uvs: u32,
) -> R<u32> {
    let this = this_full as u32;
    let tab_word = rd32(c, this.wrapping_add(GM_TAB_INDEX));
    let mut first = false;
    if (tab_word as i32) < 0 {
        wr32(c, this.wrapping_add(GM_TAB_INDEX), 0);
        first = true;
    }

    let tab_after = rd32(c, this.wrapping_add(GM_TAB_INDEX));
    let back = grid_mesh_back_index(tab_after);
    let rows_initial = rd32(c, this.wrapping_add(GM_ROWS));
    if (rows_initial as i32) > 0 {
        let row_tabs_slot = this
            .wrapping_add(GM_ROW_TABS)
            .wrapping_add(back.wrapping_shl(2));
        let mut row: u32 = 0;
        loop {
            grid_mesh_v06_row(
                c,
                this_full,
                this,
                row,
                row_tabs_slot,
                positions,
                colours,
                uvs,
                0x0038_57b8,
            )?;
            let rows_now = rd32(c, this.wrapping_add(GM_ROWS));
            let next_row = row.wrapping_add(1);
            let more = (sx(next_row) as i64) < (rows_now as i32 as i64);
            if !more {
                break;
            }
            row = next_row;
            if event_due(c) {
                deliver_event_here(c, 0x0038_5738);
            }
        }
    }

    let rows_after_back = rd32(c, this.wrapping_add(GM_ROWS));
    if first && (rows_after_back as i32) > 0 {
        let row_tabs_slot = this.wrapping_add(GM_ROW_TABS);
        let mut row: u32 = 0;
        loop {
            grid_mesh_v06_row(
                c,
                this_full,
                this,
                row,
                row_tabs_slot,
                positions,
                colours,
                uvs,
                0x0038_5930,
            )?;
            let rows_now = rd32(c, this.wrapping_add(GM_ROWS));
            let next_row = row.wrapping_add(1);
            let more = (sx(next_row) as i64) < (rows_now as i32 as i64);
            if !more {
                break;
            }
            row = next_row;
            if event_due(c) {
                deliver_event_here(c, 0x0038_58b0);
            }
        }
    }

    wr32(c, this.wrapping_add(GM_PACKED), 1);
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_gs_is_valid_frame_psm(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = gs_is_valid_frame_psm(arg64(c, 1), arg64(c, 2));
    c.g[V0][0] = sx(v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_gs_upload_image(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let y = c.lw(crate::call::sp(c)) as u32;
    let r = gs_upload_image(
        c,
        arg(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg(c, 5),
        arg64(c, 6),
        arg(c, 7),
        y,
    );
    done_void(c, ra, r);
}

fn a_c_ps2_grid_mesh_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_grid_mesh_ctor(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg64(c, 4));
    done_u64(c, ra, r);
}

fn a_c_ps2_grid_mesh_v04(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_grid_mesh_v04(c, arg64(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_c_ps2_grid_mesh_v05(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_grid_mesh_v05(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_c_ps2_grid_mesh_v06(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_grid_mesh_v06(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0037_bd38, a_gs_is_valid_frame_psm, "Gs_IsValidFramePsm"),
    (0x0038_3808, a_gs_upload_image, "Gs_UploadImage"),
    (0x0038_5138, a_c_ps2_grid_mesh_ctor, "cPS2GridMesh_ctor"),
    (0x0038_5410, a_c_ps2_grid_mesh_v04, "cPS2GridMesh_v04"),
    (0x0038_5530, a_c_ps2_grid_mesh_v05, "cPS2GridMesh_v05"),
    (0x0038_56b8, a_c_ps2_grid_mesh_v06, "cPS2GridMesh_v06"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_12`).
    const GATE: u32 = DATA + 0x3950;
    const MAGIC: u32 = 0x5e25_0026;
    const UNWIND_PC: u32 = 0x00de_ad00;

    /// Private fixture window `DATA+0x104_0000 .. DATA+0x108_0000`.
    const F: u32 = DATA + 0x104_0000;
    const RESULT: u32 = F;
    const CTRL_COUNT: u32 = F + 0x10;
    const CTRL_UNWIND_AT: u32 = F + 0x14;
    const CTRL_NEW_RESULT: u32 = F + 0x18;
    const CTRL_SZ: u32 = F + 0x20;
    const CTRL_DMA_COUNT: u32 = F + 0x28;
    const CTRL_JOURNAL: u32 = F + 0x40;
    const SPR_JOURNAL: u32 = F + 0x1_0000;

    const UP_PIXELS: u32 = F + 0x1000;
    const CTOR_MESH: u32 = F + 0x2000;
    const CTOR_BUFFER: u32 = F + 0x3000;
    const MESH: u32 = F + 0x4000;
    const ROWTAB0: u32 = F + 0x5000;
    const ROWTAB1: u32 = F + 0x6000;
    const PACKDATA: u32 = F + 0x8000;
    const POSITIONS: u32 = F + 0xa000;
    const COLORS: u32 = F + 0xb000;
    const UVS: u32 = F + 0xc000;

    fn wide(r: &mut Rng, low: u32) -> u64 {
        let hi = match r.next_u32() % 4 {
            0 => 0,
            1 => 0xdead_beef,
            2 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        ((hi as u64) << 32) | low as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write32(CTRL_COUNT, 0);
        c.bus.write32(CTRL_UNWIND_AT, u32::MAX);
        c.bus.write32(CTRL_DMA_COUNT, 0);
        for i in 0..8u32 {
            c.bus.write64(CTRL_JOURNAL + 8 * i, 0);
        }
        r
    }

    /// One fake call: count it, record it through the oracle's fake, and unwind at the selected
    /// call index.
    fn fake_call(c: &mut Cpu, target: u32) -> bool {
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n.wrapping_add(1));
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if n == c.bus.read32(CTRL_UNWIND_AT) {
            c.pc = UNWIND_PC;
            true
        } else {
            false
        }
    }

    fn fake_dma_send(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dma_send),
                ssx3_ee::s12::f_00371f98__generated,
            );
        }
        if fake_call(c, DMA_SEND_GIF_CHAIN) {
            return;
        }
        for i in 0..0x300u32 {
            let b = c.bus.read8(GS_UPLOAD_PACKET + i);
            c.bus.write8(SPR_JOURNAL + i, b);
        }
    }

    fn fake_build_strips(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_build_strips),
                ssx3_ee::s12::f_00385eb0__generated,
            );
        }
        if fake_call(c, C_PS2_GRID_MESH_BUILD_STRIPS) {
            return;
        }
        let sz = c.bus.read64(CTRL_SZ);
        c.g[V0][0] = sz;
    }

    fn fake_new_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_new_named),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        if fake_call(c, OPERATOR_NEW_NAMED) {
            return;
        }
        let v = c.bus.read64(CTRL_NEW_RESULT);
        c.g[V0][0] = v;
    }

    fn fake_build_dma_packet(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_build_dma_packet),
                ssx3_ee::s12::f_00386128__generated,
            );
        }
        let n = c.bus.read32(CTRL_DMA_COUNT);
        let t0 = c.g[T0][0];
        if fake_call(c, C_PS2_GRID_MESH_BUILD_DMA_PACKET) {
            return;
        }
        c.bus.write32(CTRL_DMA_COUNT, n.wrapping_add(1));
        if n < 4 {
            c.bus.write64(CTRL_JOURNAL + 8 * n, t0);
        }
    }

    fn fake_pack_uv(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pack_uv),
                ssx3_ee::s12::f_00385ba0__generated,
            );
        }
        fake_call(c, C_PS2_GRID_MESH_PACK_UV);
    }

    fn fake_pack_color(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pack_color),
                ssx3_ee::s12::f_00385aa0__generated,
            );
        }
        fake_call(c, C_PS2_GRID_MESH_PACK_COLOR);
    }

    fn fake_pack_position(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pack_position),
                ssx3_ee::s12::f_00385a38__generated,
            );
        }
        fake_call(c, C_PS2_GRID_MESH_PACK_POSITION);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00371F98),
                fake_dma_send,
                prev_cell(fake_dma_send),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00385EB0),
                fake_build_strips,
                prev_cell(fake_build_strips),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_new_named,
                prev_cell(fake_new_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00386128),
                fake_build_dma_packet,
                prev_cell(fake_build_dma_packet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00385BA0),
                fake_pack_uv,
                prev_cell(fake_pack_uv),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00385AA0),
                fake_pack_color,
                prev_cell(fake_pack_color),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00385A38),
                fake_pack_position,
                prev_cell(fake_pack_position),
            );
        });
    }

    // --- Gs_IsValidFramePsm. -----------------------------------------------------------------
    // Leaf. Branches: psm >= 0x3b (low/negative/high-word), the six-format group with zpsm Z32,
    // Z24 (low word only, including junk in the upper word), Z16S (whole register), another
    // format and Z16S with junk in the upper word; CT16/Z16 with zpsm Z16 and every other value
    // (including Z16 with junk in the upper word); other table formats. The game image supplies
    // the jump table.

    fn old_frame_psm(c: &mut Cpu) {
        ssx3_ee::s12::f_0037bd38__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_frame_psm(c: &mut Cpu) {
        a_gs_is_valid_frame_psm(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn gs_is_valid_frame_psm_boundary() {
        const PSM: [u64; 11] = [
            0x00,
            0x01,
            0x0a,
            0x30,
            0x31,
            0x3a,
            0x02,
            0x32,
            0x13,
            0x3b,
            0x1_0000_0000,
        ];
        const ZPSM: [u64; 10] = [
            0x30,
            0x31,
            0x3a,
            0x32,
            0x02,
            0x1_0000_0030,
            0x1_0000_003a,
            0x1_0000_0032,
            0x2f,
            0xffff_ffff_ffff_ffff,
        ];
        fakes::boundary_mapped(
            old_frame_psm,
            new_frame_psm,
            220,
            &|c, seed| {
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x0037_bd38, 0);
                elf_image(c);
                c.pc = 0x0037_bd38;
                c.g[A1][0] = PSM[(seed % 11) as usize];
                c.g[A2][0] = ZPSM[(seed / 11 % 10) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Gs_UploadImage. ---------------------------------------------------------------------
    // Branches: every bytes-per-row case (CT32/CT24/CT16/CT16S/T8/T4), an unsupported format,
    // past the table (0x15) and a set upper word; heights of a few rows, zero, one full chunk
    // plus a remainder (two tags: ref and refe), and negative heights (negative quadword count
    // and sign extension in the tags); GIF channel idle and busy (the wait loop runs until the
    // fixture's event clears CHCR); an unwind at the final Dma_SendGifChain call. The scratchpad
    // packet bytes are copied to the fixture RAM by the Dma fake so the RAM diff checks them.

    const UPLOAD_PSMS: [u64; 9] = [
        PSM_CT32,
        PSM_CT24,
        PSM_CT16,
        PSM_CT16S,
        PSM_T8,
        PSM_T4,
        0x07,
        0x15,
        0xffff_ffff_0000_0000,
    ];

    fn upload_row_bytes(psm: u64, width: u32) -> u32 {
        if psm >= GS_UPLOAD_PSM_CASES {
            return 0;
        }
        match psm {
            PSM_CT32 => width.wrapping_shl(2),
            PSM_CT24 => width.wrapping_mul(3),
            PSM_CT16 | PSM_CT16S => width.wrapping_shl(1),
            PSM_T8 => width,
            PSM_T4 => ((width as i32) >> 1) as u32,
            _ => 0,
        }
    }

    fn clear_gif_event(c: &mut Cpu) -> bool {
        if c.bus.read32(GATE) == MAGIC {
            let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
            m.hw.ch[ssx3_ps2::hw::ch::GIF].chcr = 0;
        }
        false
    }

    fn upload_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, MAGIC as u64 ^ 0x0038_3808);
        elf_image(c);
        c.pc = 0x0038_3808;
        for i in 0..0x100u32 {
            let w = r.next_u32();
            c.bus.spr[4 * i as usize..4 * i as usize + 4].copy_from_slice(&w.to_le_bytes());
        }
        fill(c, &mut r, UP_PIXELS, 0x100);
        let (psm, kind, busy) = if seed >= 72 {
            c.bus.write32(CTRL_UNWIND_AT, 0);
            (PSM_CT32, 0u32, false)
        } else {
            (
                UPLOAD_PSMS[(seed % 9) as usize],
                (seed / 9) % 4,
                (seed / 36) % 2 == 1,
            )
        };
        let width = 16 + (r.next_u32() % 32) * 2;
        let row_bytes = upload_row_bytes(psm, width);
        let height: i32 = if row_bytes == 0 {
            [(-1i32), -7, -1, -1][kind as usize]
        } else {
            let chunk_rows = GS_UPLOAD_CHUNK_BYTES / row_bytes;
            [
                (1 + r.next_u32() % 12) as i32,
                0,
                (chunk_rows as i32).wrapping_add(1 + (r.next_u32() % 5) as i32),
                -1,
            ][kind as usize]
        };
        c.g[A1][0] = sx(UP_PIXELS);
        c.g[A2][0] = (r.next_u32() as u64) << 32 | (r.next_u32() & 0x3fff) as u64;
        c.g[A3][0] = (r.next_u32() as u64) << 32 | width as u64;
        c.g[T0][0] = sx(height as u32);
        c.g[T1][0] = sx(r.next_u32() % 0x800);
        c.g[T2][0] = psm;
        c.g[T3][0] = (r.next_u32() as u64) << 32 | (r.next_u32() % 0x800) as u64;
        let stack = c.g[SP][0] as u32;
        let y = (r.next_u32() & 0xffff_0000) | r.next_u32() % 0x800;
        c.bus.write32(stack, y);
        if busy {
            let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
            m.hw.ch[ssx3_ps2::hw::ch::GIF].chcr = 0x101;
            c.next_event = c.cycles + 64;
            c.hooks.event = clear_gif_event;
        }
    }

    fn old_upload(c: &mut Cpu) {
        ssx3_ee::s12::f_00383808__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_upload(c: &mut Cpu) {
        a_gs_upload_image(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn gs_upload_image_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_upload,
            new_upload,
            74,
            &|c, seed| upload_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_ctor. ------------------------------------------------------------------
    // Branches: allocation fails (VALID=0, no packet calls) and succeeds (both packets built);
    // wide self/result/argument lanes; columns zero/odd/high-word and vertex rows zero/one/many
    // (rows -1..4); unwinds at BuildStrips, operator new, the first and the second
    // BuildDmaPacket call. `t0` (the fifth BuildDmaPacket argument) is journalled to fixture RAM
    // to check whole-lane forwarding of the buffer pointer.

    fn ctor_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, MAGIC as u64 ^ 0x0038_5138);
        c.pc = 0x0038_5138;
        fill(c, &mut r, CTOR_MESH, 0x200 / 4);
        c.bus.write32(GAME_GP - GP_SCALE, r.edge_f32());
        c.bus.write32(GAME_GP - GP_PACK_SCALE, r.edge_f32());
        let columns = match seed % 6 {
            0 => 0u32,
            1 => 1,
            2 => 3,
            3 => 8,
            4 => 0x1_0003,
            _ => r.next_u32(),
        };
        let vertex_rows = match (seed / 6) % 6 {
            0 => 0u32,
            1 => 1,
            2 => 2,
            3 => 5,
            4 => 0x1_0002,
            _ => r.next_u32(),
        };
        let outcome = (seed / 36) % 7;
        c.bus.write32(
            CTRL_UNWIND_AT,
            match outcome {
                3 => 0,
                4 => 1,
                5 => 2,
                6 => 3,
                _ => u32::MAX,
            },
        );
        let sz = match outcome {
            2 => 0xdead_beef_0000_0040u64,
            _ => 0x40u64,
        };
        c.bus.write64(CTRL_SZ, sz);
        let new_result = match outcome {
            0 => 0u64,
            2 => 0xdead_beef_0000_0000u64 | CTOR_BUFFER as u64,
            _ => CTOR_BUFFER as u64,
        };
        c.bus.write64(CTRL_NEW_RESULT, new_result);
        let self_full = wide(&mut r, CTOR_MESH);
        let columns_lane = wide(&mut r, columns);
        let vertex_rows_lane = wide(&mut r, vertex_rows);
        let flags_low = r.next_u32();
        let flags_full = wide(&mut r, flags_low);
        c.g[A0][0] = self_full;
        c.g[A1][0] = columns_lane;
        c.g[A2][0] = vertex_rows_lane;
        c.g[A3][0] = r.next_u32() as u64;
        c.g[T0][0] = flags_full;
    }

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s12::f_00385138__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_ctor(c: &mut Cpu) {
        a_c_ps2_grid_mesh_ctor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn c_ps2_grid_mesh_ctor_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            252,
            &|c, seed| ctor_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Grid-mesh row-table update fixtures. ------------------------------------------------

    fn grid_packer_setup(c: &mut Cpu, r: &mut Rng, columns: u32, rows: i32, tab_index: u32) {
        fill(c, r, MESH, 0x200 / 4);
        c.bus.write16(MESH + GM_COLUMNS, columns as u16);
        wr32(c, MESH + GM_ROWS, rows as u32);
        wr32(c, MESH + GM_TAB_INDEX, tab_index);
        wr32(c, MESH + GM_PACK_SCALE, r.next_u32());
        fill(c, r, PACKDATA, 0x800 / 4);
        for tab in 0..2u32 {
            let table = if tab == 0 { ROWTAB0 } else { ROWTAB1 };
            wr32(c, MESH + GM_ROW_TABS + 4 * tab, table);
            fill(c, r, table, 0x80 / 4);
            for row in 0..8u32 {
                let entry = table + row * GM_ROW_STRIDE;
                let data = PACKDATA + tab * 0x400 + row * 0x40;
                wr32(c, entry + GM_ROW_POSITIONS, data + 4);
                wr32(c, entry + GM_ROW_UVS, data + 8);
                wr32(c, entry + GM_ROW_COLORS, data + 0xc);
            }
        }
        fill(c, r, POSITIONS, 0x100 / 4);
        fill(c, r, COLORS, 0x100 / 4);
        fill(c, r, UVS, 0x100 / 4);
    }

    // --- cPS2GridMesh_v04. -------------------------------------------------------------------
    // Branches: rows <= 0 (skip loop, mark packed); empty rows (columns 0); non-empty rows with
    // 1..3 columns; TAB_INDEX 0 (back table 1), 1 and negative (back table 0); unwinds at the
    // first and the second PackUV call. Inner and outer event back-edge checks are kept at their
    // old heads; at 60 Hz their cycles stay below next_event, so those arms are not reached.

    fn v04_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, MAGIC as u64 ^ 0x0038_5410);
        c.pc = 0x0038_5410;
        if seed >= 120 {
            grid_packer_setup(c, &mut r, 1, 1, 0);
            c.bus.write32(CTRL_UNWIND_AT, seed % 2);
        } else {
            let tab = [0u32, 1, 0x8000_0000][(seed / 20 % 3) as usize];
            grid_packer_setup(c, &mut r, seed % 4, (seed / 4 % 5) as i32 - 1, tab);
        }
        c.g[A0][0] = wide(&mut r, MESH);
        c.g[A1][0] = (r.next_u32() as u64) << 32 | UVS as u64;
    }

    fn old_v04(c: &mut Cpu) {
        ssx3_ee::s12::f_00385410__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_v04(c: &mut Cpu) {
        a_c_ps2_grid_mesh_v04(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn c_ps2_grid_mesh_v04_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_v04,
            new_v04,
            124,
            &|c, seed| v04_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_v05. -------------------------------------------------------------------
    // Branches: rows <= 0; empty rows (columns 0); non-empty rows with 1..3 columns; TAB_INDEX
    // 0/1/negative; unwinds at each of the four PackColor/PackPosition calls. Inner and outer
    // event back-edge checks are kept at their old heads and not reached at 60 Hz.

    fn v05_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, MAGIC as u64 ^ 0x0038_5530);
        c.pc = 0x0038_5530;
        if seed >= 240 {
            grid_packer_setup(c, &mut r, 1, 1, 0);
            c.bus.write32(CTRL_UNWIND_AT, seed % 4);
        } else {
            let tab = [0u32, 1, 0x8000_0000][(seed / 20 % 3) as usize];
            grid_packer_setup(c, &mut r, seed % 4, (seed / 4 % 5) as i32 - 1, tab);
        }
        c.g[A0][0] = wide(&mut r, MESH);
        c.g[A1][0] = (r.next_u32() as u64) << 32 | POSITIONS as u64;
        c.g[A2][0] = (r.next_u32() as u64) << 32 | COLORS as u64;
    }

    fn old_v05(c: &mut Cpu) {
        ssx3_ee::s12::f_00385530__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_v05(c: &mut Cpu) {
        a_c_ps2_grid_mesh_v05(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn c_ps2_grid_mesh_v05_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_v05,
            new_v05,
            244,
            &|c, seed| v05_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_v06. -------------------------------------------------------------------
    // Branches: rows <= 0 with and without a reset; empty rows (columns 0) with and without a
    // reset; non-empty rows with 1..3 columns; TAB_INDEX 0/1/negative (reset selects table 0 and
    // fills the front table too); unwinds at each of the twelve pack calls (six in the back
    // pass, six in the front pass). Inner and outer event back-edge checks are kept at their old
    // heads and not reached at 60 Hz.

    fn v06_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, MAGIC as u64 ^ 0x0038_56b8);
        c.pc = 0x0038_56b8;
        if seed >= 240 {
            grid_packer_setup(c, &mut r, 1, 1, u32::MAX);
            c.bus.write32(CTRL_UNWIND_AT, seed % 12);
        } else {
            let tab = [0u32, 1, u32::MAX][(seed / 20 % 3) as usize];
            grid_packer_setup(c, &mut r, seed % 4, (seed / 4 % 5) as i32 - 1, tab);
        }
        c.g[A0][0] = wide(&mut r, MESH);
        c.g[A1][0] = (r.next_u32() as u64) << 32 | POSITIONS as u64;
        c.g[A2][0] = (r.next_u32() as u64) << 32 | COLORS as u64;
        c.g[A3][0] = (r.next_u32() as u64) << 32 | UVS as u64;
    }

    fn old_v06(c: &mut Cpu) {
        ssx3_ee::s12::f_003856b8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_v06(c: &mut Cpu) {
        a_c_ps2_grid_mesh_v06(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn c_ps2_grid_mesh_v06_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_v06,
            new_v06,
            252,
            &|c, seed| v06_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }
}
