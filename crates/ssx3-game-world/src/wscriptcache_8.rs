//! `wscriptcache_8` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-8`): the SHP clone / palette-format / pixel-offset helpers, the
//! Sony codec destructor and opener, and the three `AV_Player` constructor thunks.
//!
//! The SHAPE headers, the codec context and the decoder globals (`0x005094d4..0x0050a088`,
//! `0x00509430..0x00509438`, `0x00509648`) stay in guest RAM at their real layouts, reached
//! through the named offsets below. Calls into code that is still register-level stay `call_full`
//! calls by address with whole 64-bit argument lanes (same-unit calls included), so the call logs
//! match the generated bodies'. The allocator/free hooks and `AV_Player_Init` take the stacked
//! argument in a scratch frame of the old body's size (`0x30`).
//!
//! `SHP_CalcPixelOffset` follows the generated body on format `0x21` with the swizzle flag set
//! (the old hand-written body fell through into the swizzle path there; the generated body and
//! the C++ return the shifted pixel directly). Not reproduced on purpose: cycle charges, guest
//! stack frames and saved registers, event delivery timing in loops (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due), and stale argument registers
//! for callees that ignore them (except the incoming `a1`..`a3` lanes `Open` leaves live into
//! `MPEG2_Initialize_Buffer`). Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SHP_CALC_TOTAL_SIZE: u32 = 0x003b_4478;
const SHP_FIND_LONG_NAME: u32 = 0x003b_3a10;
const SHP_RELOCATE: u32 = 0x003b_4540;
const SHP_GET_BPP: u32 = 0x003b_39d8;
const SHP_SWIZZLE_ADDR: u32 = 0x003b_4218;
const PS2_SONY_CODEC_FREE_FRAME: u32 = 0x003b_08e0;
const MPEG2_INITIALIZE_BUFFER: u32 = 0x003b_1228;
const MPEG2_GET_HDR: u32 = 0x003b_13d8;
const PS2_SONY_CODEC_INIT_FRAME: u32 = 0x003b_07f8;
const SCE_MPEG_INIT: u32 = 0x0040_2708;
const SCE_MPEG_CREATE: u32 = 0x0040_27b8;
const SCE_MPEG_ADD_CALLBACK: u32 = 0x0040_2c08;
const AV_PLAYER_INIT: u32 = 0x003a_dec8;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `SHAPE` header fields.
const SHP_FORMAT: u32 = 0x00;
const SHP_WIDTH: u32 = 0x04;
const SHP_HEIGHT: u32 = 0x06;
const SHP_FLAGS: u32 = 0x0c;
const SHP_FORMAT_DXT1: u32 = 0x60;
const SHP_FORMAT_CLUT16: u32 = 0x20;
const SHP_FORMAT_CLUT32: u32 = 0x21;
const SHP_FLAG_SWIZZLED: u32 = 0x2000;

/// `SHP_Clone`'s allocator hook (`SHAPE_memallocalign`).
const SHP_ALLOC_HOOK: u32 = 0x0044_c454;

/// `PS2_SONY_CODEC_INTERNAL` fields.
const CODEC_VTABLE: u32 = 0x00;
const CODEC_STATE: u32 = 0x04;
const CODEC_WIDTH: u32 = 0x08;
const CODEC_HEIGHT: u32 = 0x0c;
const CODEC_FRAME_COUNT: u32 = 0x10;
const CODEC_CHUNK_COUNT: u32 = 0x14;
const CODEC_USED_LIST: u32 = 0x18;
const CODEC_FREE_LIST: u32 = 0x20;
const CODEC_SCRIPT: u32 = 0x28;
const CODEC_WORK: u32 = 0x2c;
const CODEC_MPEG: u32 = 0x30;
const CODEC_IPU: u32 = 0x78;
const CODEC_IPU_UNCACHED: u32 = 0x7c;
const CODEC_VTABLE_VALUE: u32 = 0x0045_6850;
const CODEC_BASE_VTABLE_VALUE: u32 = 0x0045_6810;
const WSNODE_UNLINKED: u32 = 0x0b;
const WS_LIST_DONE: u32 = 7;

/// The RCMP allocator/system object (`D_00509430`) slots and vtable.
const ALLOCATOR_ALLOC: u32 = 0x0050_9430;
const ALLOCATOR_FREE: u32 = 0x0050_9434;
const ALLOCATOR_FLAGS: u32 = 0x0050_9438;

/// The MPEG decoder globals touched by `PS2_SONY_CODEC_INTERNAL_Open`.
const LD_PTR: u32 = 0x0050_a088;
const MPEG2_BASE: u32 = 0x0050_9648;
const MPEG2_MODE: u32 = 0x0050_9a68;
const SONY_DEFAULT_9584: u32 = 0x0050_9584;
const SONY_DEFAULT_958C: u32 = 0x0050_958c;
const SONY_DEFAULT_9548: u32 = 0x0050_9548;
const SONY_DEFAULT_9524: u32 = 0x0050_9524;
const SONY_DEFAULT_95A0: u32 = 0x0050_95a0;
const SONY_H_SIZE: u32 = 0x0050_94f4;
const SONY_V_SIZE: u32 = 0x0050_94f8;
const SONY_COLS: u32 = 0x0050_94fc;
const SONY_ROWS: u32 = 0x0050_9500;
const SONY_W: u32 = 0x0050_94d4;
const SONY_H: u32 = 0x0050_94d8;
const SONY_W_HALF: u32 = 0x0050_94dc;
const SONY_H_HALF: u32 = 0x0050_94e0;
const SONY_SCRIPT_COUNT: u32 = 0x10;
const SONY_FRAME_TAG: u64 = 0x0049_53e8;
const SONY_FRAME_SIZE: u64 = 0x14;
const SONY_WORK_TAG: u64 = 0x0049_53f0;
const SONY_IPU_TAG: u64 = 0x0049_5400;
const SONY_IPU_SIZE: u64 = 0x32000;
const SONY_NODATA_CALLBACK: u64 = 0x003b_0b10;
const SONY_FLAG_0X400: u64 = 0x400;
const SONY_WORK_OVERHEAD: u32 = 0x176c;
const SONY_UNCACHED_BASE: u32 = 0x3000_0000;
const SONY_UNCACHED_MASK: u32 = 0x0fff_ffff;

/// `AV_Player` streamer field cleared by the constructors.
const AV_PLAYER_STREAMER: u32 = 0x60;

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

/// Run `f` with a scratch frame of `size` bytes below `sp` (for stacked arguments) and restore
/// `sp` afterwards.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Signed division by 16 truncated toward zero, as the compiler emits for `x / 16`.
fn div16_trunc(v: u64) -> u64 {
    let plus15 = sx((v as u32).wrapping_add(0x0f));
    let plus30 = sx((v as u32).wrapping_add(0x1e));
    let chosen = if (plus15 as i64) > -1 { plus15 } else { plus30 };
    sx(((chosen as u32 as i32) >> 4) as u32)
}

/// `((x + 31) / 32) * 2` truncated toward zero, as the compiler emits for interlaced rows.
fn div32x2_trunc(v: u64) -> u64 {
    let plus31 = sx((v as u32).wrapping_add(0x1f));
    let plus62 = sx((v as u32).wrapping_add(0x3e));
    let chosen = if (plus31 as i64) > -1 { plus31 } else { plus62 };
    let q = sx(((chosen as u32 as i32) >> 5) as u32);
    sx((q as u32) << 1)
}

/// `w * h * 9 / 2 + 0x176c` in the old body's wrapping 32-bit arithmetic.
fn mpeg_work_size(w: u64, h: u64) -> u64 {
    let wh = sx((w as u32 as i32).wrapping_mul(h as u32 as i32) as u32);
    let mut a1 = sx((wh as u32) << 3);
    a1 = sx((a1 as u32).wrapping_add(wh as u32));
    let v1 = sx((a1 as u32) >> 31);
    a1 = sx((a1 as u32).wrapping_add(v1 as u32));
    a1 = sx(((a1 as u32 as i32) >> 1) as u32);
    sx((a1 as u32).wrapping_add(SONY_WORK_OVERHEAD))
}

// --- SHP_Clone (0x3b4690). ---------------------------------------------------------------------

/// `SHPHeader* SHP_Clone(const SHPHeader* img)` (0x3b4690): copy the whole chain into a new,
/// 16-byte aligned block named by `SHP_FindLongName` with flags `0x400`, then relocate it.
pub fn shp_clone(c: &mut Cpu, img_full: u64) -> R<u64> {
    let size_full = call_full(c, SHP_CALC_TOTAL_SIZE, [img_full, 0, 0, 0, 0, 0, 0, 0])?;
    let name_full = call_full(c, SHP_FIND_LONG_NAME, [img_full, 0, 0, 0, 0, 0, 0, 0])?;
    let alloc = c.lw(SHP_ALLOC_HOOK) as u32;
    let new_ptr = call_full(c, alloc, [name_full, size_full, 0, 0x10, 0x400, 0, 0, 0])?;
    call_full(c, SHP_RELOCATE, [new_ptr, img_full, 0, 0, 0, 0, 0, 0])?;
    Ok(new_ptr)
}

// --- SHP_IsPaletteFormat (0x3b4708). -----------------------------------------------------------

/// `bool SHP_IsPaletteFormat(int format)` (0x3b4708): the palette formats among `0x20..=0x38`.
pub fn shp_is_palette_format(format: u32) -> u32 {
    match format {
        0x20 | 0x21 | 0x22 | 0x24 | 0x29 | 0x2a | 0x2c | 0x2d | 0x2e | 0x30 | 0x31 | 0x32
        | 0x33 | 0x38 => 1,
        _ => 0,
    }
}

// --- SHP_CalcPixelOffset (0x3b3e40). -----------------------------------------------------------

/// `uint SHP_CalcPixelOffset(header, x, y, level)` (0x3b3e40): bit offset of pixel `(x, y)` at
/// mip `level` in GS swizzled order.
pub fn shp_calc_pixel_offset(
    c: &mut Cpu,
    hdr_full: u64,
    x_full: u64,
    y_full: u64,
    level_full: u64,
) -> R<u32> {
    let hdr = hdr_full as u32;
    let width0 = c.lh(hdr.wrapping_add(SHP_WIDTH));
    let height0 = c.lh(hdr.wrapping_add(SHP_HEIGHT));
    let bpp_raw = call_full(c, SHP_GET_BPP, [hdr_full, 0, 0, 0, 0, 0, 0, 0])?;
    let format = c.lbu(hdr.wrapping_add(SHP_FORMAT)) as u32;
    let mut bpp = 0x10u64;
    if bpp_raw ^ 0xf != 0 {
        bpp = bpp_raw;
    }
    if format == SHP_FORMAT_DXT1 {
        bpp = 0x40;
    }
    let mut w = width0 as i32;
    let mut h = height0 as i32;
    if format == SHP_FORMAT_DXT1 {
        w = w.wrapping_add(3) >> 2;
        h = h.wrapping_add(3) >> 2;
    }
    let flags = c.lw(hdr.wrapping_add(SHP_FLAGS));
    let mut off: u32 = 0;
    if (level_full as i64) > 0 {
        let mut remaining = level_full;
        loop {
            off = (off.wrapping_add(0x0f)) & !0x0f;
            let wh = w.wrapping_mul(h);
            let w_lt2 = (w as i64) < 2;
            let w_half = w >> 1;
            let h_lt2 = (h as i64) < 2;
            let h_half = h >> 1;
            if !w_lt2 {
                w = w_half;
            }
            let prod = wh.wrapping_mul(bpp as u32 as i32);
            if !h_lt2 {
                h = h_half;
            }
            remaining = sx((remaining as u32).wrapping_sub(1));
            let more = remaining != 0;
            off = off.wrapping_add(prod as u32);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003b_3ee0);
            }
        }
    }
    let mut px_full = x_full;
    let mut py_full = y_full;
    if format == SHP_FORMAT_DXT1 {
        let x_plus = sx((x_full as u32).wrapping_add(3));
        let y_plus = sx((y_full as u32).wrapping_add(3));
        let x_norm = if (-1i64) < (x_full as i64) {
            x_full
        } else {
            x_plus
        };
        let y_norm = if (-1i64) < (y_full as i64) {
            y_full
        } else {
            y_plus
        };
        px_full = sx(((x_norm as u32 as i32) >> 2) as u32);
        py_full = sx(((y_norm as u32 as i32) >> 2) as u32);
    }
    let is_clut = format == SHP_FORMAT_CLUT16 || format == SHP_FORMAT_CLUT32;
    let swizzled = (flags & SHP_FLAG_SWIZZLED as u64) != 0;
    if is_clut && swizzled {
        let mut px = px_full;
        let low = (px & 0x1f) as u32;
        let xor = px ^ 0x18;
        let shifted = sx(low.wrapping_sub(8));
        if !(0xfu64 < shifted) {
            px = xor;
        }
        let result = if format == SHP_FORMAT_CLUT16 {
            sx((px as u32) << 4)
        } else {
            sx((px as u32) << 5)
        };
        return Ok(result as u32);
    }
    if swizzled {
        let width = sx(w as u32);
        let height = sx(h as u32);
        let res = call_full(
            c,
            SHP_SWIZZLE_ADDR,
            [px_full, py_full, width, height, bpp, 0, 0, 0],
        )?;
        return Ok((res as u32).wrapping_add(off));
    }
    let wbpp = (w as u32).wrapping_mul(bpp as u32);
    let aligned = wbpp.wrapping_add(0x0f) & !0x0f;
    let pxbpp = (px_full as u32).wrapping_mul(bpp as u32);
    let row = (py_full as u32).wrapping_mul(aligned);
    Ok(row.wrapping_add(pxbpp).wrapping_add(off))
}

// --- PS2_SONY_CODEC_INTERNAL_dtor (0x3b09a0). --------------------------------------------------

/// Unlink and release all nodes of one embedded `sWSNode2` list at `this + off`.
fn sony_codec_drain_list(c: &mut Cpu, this: u32, off: u32, event_head: u32) -> R<()> {
    let head = sx(this.wrapping_add(off));
    let mut node_full = c.lw(this.wrapping_add(off));
    if node_full == head {
        return Ok(());
    }
    let mut next_full = c.lw(node_full as u32);
    loop {
        let node = node_full as u32;
        let prev_full = c.lw(node.wrapping_add(4));
        let item_full = if node_full == 0 {
            0
        } else {
            sx(node.wrapping_sub(8))
        };
        c.sw(prev_full as u32, next_full);
        c.sw((next_full as u32).wrapping_add(4), prev_full);
        c.sw(node, WSNODE_UNLINKED as u64);
        c.sw(node.wrapping_add(4), WSNODE_UNLINKED as u64);
        if item_full != 0 {
            call_full(
                c,
                PS2_SONY_CODEC_FREE_FRAME,
                [item_full, 3, 0, 0, 0, 0, 0, 0],
            )?;
        }
        let next_node = c.lw(this.wrapping_add(off));
        if next_node == head {
            break;
        }
        next_full = c.lw(next_node as u32);
        node_full = next_node;
        if event_due(c) {
            deliver_event_here(c, event_head);
        }
    }
    Ok(())
}

/// `void PS2_SONY_CODEC_INTERNAL_dtor(self, flags)` (0x3b09a0): free the work and IPU buffers
/// through the allocator hook, unlink and release both frame lists, mark both lists done,
/// install the base vtable and free `self` when `flags & 1`. Returns the live `v0` (7 on the
/// keep path, the free hook's result on the delete path).
pub fn ps2_sony_codec_internal_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<u64> {
    let this = self_full as u32;
    c.sw(this.wrapping_add(CODEC_VTABLE), CODEC_VTABLE_VALUE as u64);
    let work = c.lw(this.wrapping_add(CODEC_WORK));
    if work != 0 {
        let free = c.lw(ALLOCATOR_FREE) as u32;
        call_full(c, free, [work, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(CODEC_WORK), 0);
    }
    let ipu = c.lw(this.wrapping_add(CODEC_IPU));
    if ipu != 0 {
        let free = c.lw(ALLOCATOR_FREE) as u32;
        call_full(c, free, [ipu, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(CODEC_IPU), 0);
    }
    let delete_self = (flags_full & 1) != 0;
    sony_codec_drain_list(c, this, CODEC_USED_LIST, 0x003b_0a30)?;
    sony_codec_drain_list(c, this, CODEC_FREE_LIST, 0x003b_0a80)?;
    c.sw(this.wrapping_add(CODEC_FREE_LIST), WS_LIST_DONE as u64);
    c.sw(this.wrapping_add(CODEC_FREE_LIST + 4), WS_LIST_DONE as u64);
    c.sw(this.wrapping_add(CODEC_USED_LIST), WS_LIST_DONE as u64);
    c.sw(this.wrapping_add(CODEC_USED_LIST + 4), WS_LIST_DONE as u64);
    c.sw(
        this.wrapping_add(CODEC_VTABLE),
        CODEC_BASE_VTABLE_VALUE as u64,
    );
    if delete_self {
        let free = c.lw(ALLOCATOR_FREE) as u32;
        call_full(c, free, [self_full, 0, 0, 0, 0, 0, 0, 0])
    } else {
        Ok(7)
    }
}

// --- PS2_SONY_CODEC_INTERNAL_Open (0x3b0c58). --------------------------------------------------

/// `int PS2_SONY_CODEC_INTERNAL_Open(ctx, script, stream, a3)` (0x3b0c58): (re)open the MPEG
/// decoder, parse the sequence header, size the macroblocks, allocate and link the frames and
/// work/IPU buffers, and create the libmpeg decoder. Returns 2. The incoming `a1`..`a3` lanes are
/// forwarded to `MPEG2_Initialize_Buffer` as the old body leaves them live.
pub fn ps2_sony_codec_internal_open(
    c: &mut Cpu,
    self_full: u64,
    script_full: u64,
    stream_full: u64,
    a3_full: u64,
) -> R<u32> {
    let this = self_full as u32;
    c.sw(this.wrapping_add(CODEC_SCRIPT), script_full);
    let work = c.lw(this.wrapping_add(CODEC_WORK));
    c.sw(this.wrapping_add(CODEC_FRAME_COUNT), 0);
    let no_work = work == 0;
    c.sw(this.wrapping_add(CODEC_CHUNK_COUNT), 0);
    if !no_work {
        let free = c.lw(ALLOCATOR_FREE) as u32;
        call_full(c, free, [work, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(CODEC_WORK), 0);
    }
    let ipu = c.lw(this.wrapping_add(CODEC_IPU));
    if ipu != 0 {
        let free = c.lw(ALLOCATOR_FREE) as u32;
        call_full(c, free, [ipu, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(CODEC_IPU), 0);
    }
    c.sw(this.wrapping_add(CODEC_STATE), 1);
    let data = c.lw((stream_full as u32).wrapping_add(4));
    c.sw(LD_PTR, MPEG2_BASE as u64);
    call_full(
        c,
        MPEG2_INITIALIZE_BUFFER,
        [data, script_full, stream_full, a3_full, 0, 0, 0, 0],
    )?;
    call_full(c, MPEG2_GET_HDR, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let mode = c.lw(MPEG2_MODE);
    if mode == 0 {
        c.sw(SONY_DEFAULT_9584, 3);
        c.sw(SONY_DEFAULT_958C, 1);
        c.sw(SONY_DEFAULT_9548, 5);
        c.sw(SONY_DEFAULT_9524, 1);
        c.sw(SONY_DEFAULT_95A0, 1);
    }
    let cols = div16_trunc(c.lw(SONY_H_SIZE));
    c.sw(SONY_COLS, cols);
    let rows = if mode == 0 {
        div16_trunc(c.lw(SONY_V_SIZE))
    } else if c.lw(SONY_DEFAULT_9524) != 0 {
        div16_trunc(c.lw(SONY_V_SIZE))
    } else {
        div32x2_trunc(c.lw(SONY_V_SIZE))
    };
    c.sw(SONY_ROWS, rows);
    let cols_back = c.lw(SONY_COLS);
    let script_ptr = c.lw(this.wrapping_add(CODEC_SCRIPT));
    let rows_back = c.lw(SONY_ROWS);
    let width = sx((cols_back as u32) << 4);
    c.sw(SONY_W, width);
    c.sw(this.wrapping_add(CODEC_WIDTH), width);
    let height = sx((rows_back as u32) << 4);
    c.sw(SONY_H, height);
    let width_half = sx(((width as u32 as i32) >> 1) as u32);
    c.sw(this.wrapping_add(CODEC_HEIGHT), height);
    let height_half = sx(((height as u32 as i32) >> 1) as u32);
    c.sw(SONY_W_HALF, width_half);
    let count = c.lw((script_ptr as u32).wrapping_add(SONY_SCRIPT_COUNT));
    let mpeg_ptr = sx(this.wrapping_add(CODEC_MPEG));
    c.sw(SONY_H_HALF, height_half);
    if (count as i64) > 0 {
        let mut remaining = count;
        loop {
            let flags = c.lw(ALLOCATOR_FLAGS);
            let tag = sx(SONY_FRAME_TAG as u32);
            let alloc = c.lw(ALLOCATOR_ALLOC) as u32;
            let size = SONY_FRAME_SIZE;
            let frame_w = c.lw(this.wrapping_add(CODEC_WIDTH));
            let frame_h = c.lw(this.wrapping_add(CODEC_HEIGHT));
            let frame = call_full(c, alloc, [tag, size, 0, 0, flags, 0, 0, 0])?;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let init_ret = call_full(
                c,
                PS2_SONY_CODEC_INIT_FRAME,
                [frame, frame_w, frame_h, 0, 0, 0, 0, 0],
            )?;
            let node = if init_ret == 0 {
                0
            } else {
                sx((init_ret as u32).wrapping_add(8))
            };
            let old_next = c.lw(this.wrapping_add(CODEC_FREE_LIST));
            c.sw(this.wrapping_add(CODEC_FREE_LIST), node);
            c.sw((old_next as u32).wrapping_add(4), node);
            c.sw(node as u32, old_next);
            let more = remaining != 0;
            c.sw(
                (node as u32).wrapping_add(4),
                sx(this.wrapping_add(CODEC_FREE_LIST)),
            );
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003b_0e38);
            }
        }
    }
    let height_w = c.lw(this.wrapping_add(CODEC_HEIGHT));
    let width_w = c.lw(this.wrapping_add(CODEC_WIDTH));
    let flags = c.lw(ALLOCATOR_FLAGS);
    let tag = sx(SONY_WORK_TAG as u32);
    let alloc = c.lw(ALLOCATOR_ALLOC) as u32;
    let size = mpeg_work_size(width_w, height_w);
    let work_ret = call_full(
        c,
        alloc,
        [tag, size, 0, 0, flags | SONY_FLAG_0X400, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(CODEC_WORK), work_ret);
    let flags = c.lw(ALLOCATOR_FLAGS);
    let tag = sx(SONY_IPU_TAG as u32);
    let alloc = c.lw(ALLOCATOR_ALLOC) as u32;
    let size = SONY_IPU_SIZE;
    let ipu_ret = call_full(
        c,
        alloc,
        [tag, size, 0, 0, flags | SONY_FLAG_0X400, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(CODEC_IPU), ipu_ret);
    let uncached = sx(((ipu_ret as u32) & SONY_UNCACHED_MASK) | SONY_UNCACHED_BASE);
    c.sw(this.wrapping_add(CODEC_IPU_UNCACHED), uncached);
    call_full(c, SCE_MPEG_INIT, [0x3000_0000, 0x32000, 0, 0, 0, 0, 0, 0])?;
    let height_c = c.lw(this.wrapping_add(CODEC_HEIGHT));
    let width_c = c.lw(this.wrapping_add(CODEC_WIDTH));
    let work_ptr = c.lw(this.wrapping_add(CODEC_WORK));
    let size = mpeg_work_size(width_c, height_c);
    call_full(
        c,
        SCE_MPEG_CREATE,
        [mpeg_ptr, work_ptr, size, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        SCE_MPEG_ADD_CALLBACK,
        [mpeg_ptr, 1, SONY_NODATA_CALLBACK, self_full, 0, 0, 0, 0],
    )?;
    Ok(2)
}

// --- AV_Player constructors. -------------------------------------------------------------------

/// `void* AV_Player_ctor(self, a1, a2, a3, a4)` (0x3addc0): clear the streamer word and call
/// `AV_Player_Init(self, a1, 0, a2, 0, 0, 0, a3, a4)` (a4 on the stack). Returns the whole
/// incoming `self`.
pub fn av_player_ctor(c: &mut Cpu, self_full: u64, a1: u64, a2: u64, a3: u64, a4: u64) -> R<u64> {
    let this = self_full as u32;
    with_frame(c, 0x30, |c, buf| {
        c.sw(buf, a4);
        c.sw(this.wrapping_add(AV_PLAYER_STREAMER), 0);
        call_full(c, AV_PLAYER_INIT, [self_full, a1, 0, a2, 0, 0, 0, a3])?;
        Ok(())
    })?;
    Ok(self_full)
}

/// `void* AV_Player_ctor_3(self, ...)` (0x3ade58): clear the streamer word, forward all eight
/// register arguments and the stacked ninth argument to `AV_Player_Init`. Returns `self`.
pub fn av_player_ctor_3(
    c: &mut Cpu,
    self_full: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    stacked: u64,
) -> R<u64> {
    let this = self_full as u32;
    with_frame(c, 0x30, |c, buf| {
        c.sw(this.wrapping_add(AV_PLAYER_STREAMER), 0);
        c.sw(buf, stacked);
        call_full(c, AV_PLAYER_INIT, [self_full, a1, a2, a3, t0, t1, t2, t3])?;
        Ok(())
    })?;
    Ok(self_full)
}

/// `void* AV_Player_ctor_4(self, ...)` (0x3ade90): clear the streamer word, forward the stacked
/// incoming `t3` as the ninth argument and pass the constant 2 in `t3`. Returns `self`.
pub fn av_player_ctor_4(
    c: &mut Cpu,
    self_full: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<u64> {
    let this = self_full as u32;
    with_frame(c, 0x30, |c, buf| {
        c.sw(buf, t3);
        c.sw(this.wrapping_add(AV_PLAYER_STREAMER), 0);
        call_full(c, AV_PLAYER_INIT, [self_full, a1, a2, a3, t0, t1, t2, 2])?;
        Ok(())
    })?;
    Ok(self_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_r_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        done_u32(c, ra, v);
    }
}

fn done_r_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_shp_clone(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_clone(c, arg64(c, 0));
    done_r_u64(c, ra, r);
}

fn a_shp_is_palette_format(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = shp_is_palette_format(arg(c, 0));
    done_u32(c, ra, v);
}

fn a_shp_calc_pixel_offset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_calc_pixel_offset(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_r_u32(c, ra, r);
}

fn a_ps2_sony_codec_internal_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sony_codec_internal_dtor(c, arg64(c, 0), arg64(c, 1));
    done_r_u64(c, ra, r);
}

fn a_ps2_sony_codec_internal_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sony_codec_internal_open(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_r_u32(c, ra, r);
}

fn a_av_player_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_ctor(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_r_u64(c, ra, r);
}

fn a_av_player_ctor_3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stacked = c.lw(c.g[SP][0] as u32);
    let r = av_player_ctor_3(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        stacked,
    );
    done_r_u64(c, ra, r);
}

fn a_av_player_ctor_4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_ctor_4(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    done_r_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_4690, a_shp_clone, "SHP_Clone"),
    (0x003b_4708, a_shp_is_palette_format, "SHP_IsPaletteFormat"),
    (0x003b_3e40, a_shp_calc_pixel_offset, "SHP_CalcPixelOffset"),
    (
        0x003b_09a0,
        a_ps2_sony_codec_internal_dtor,
        "PS2_SONY_CODEC_INTERNAL_dtor",
    ),
    (
        0x003b_0c58,
        a_ps2_sony_codec_internal_open,
        "PS2_SONY_CODEC_INTERNAL_Open",
    ),
    (0x003a_ddc0, a_av_player_ctor, "AV_Player_ctor"),
    (0x003a_de58, a_av_player_ctor_3, "AV_Player_ctor_3"),
    (0x003a_de90, a_av_player_ctor_4, "AV_Player_ctor_4"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row
    /// `wscriptcache_8`).
    const GATE: u32 = DATA + 0x43d0;
    const MAGIC: u32 = 0x5e30_0012;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const CFG_CALC_RET: u32 = 0x00;
    const CFG_FIND_RET: u32 = 0x08;
    const CFG_ALLOC_BASE: u32 = 0x10;
    const CFG_GETBPP: u32 = 0x18;
    const CFG_SWIZZLE_RET: u32 = 0x20;
    const CFG_INIT_BASE: u32 = 0x28;
    const CFG_NULL_FRAME: u32 = 0x30;
    const CFG_FREE_RET: u32 = 0x38;
    const REC: u32 = BASE + 0x800;
    const REC_ALLOC_COUNT: u32 = 0x00;
    const REC_FREE_COUNT: u32 = 0x08;
    const REC_INIT_COUNT: u32 = 0x10;
    const REC_ALLOC_ARGS: u32 = 0x40;
    const REC_FREE_ARGS: u32 = 0x240;
    const REC_INIT_ARGS: u32 = 0x280;
    const REC_SWIZZLE: u32 = 0x300;
    const REC_INITBUF: u32 = 0x340;
    const REC_SCE: u32 = 0x360;
    const REC_AV: u32 = 0x380;
    const REC_CALC_ARG: u32 = 0x3d0;
    const REC_FIND_ARG: u32 = 0x3e0;
    const REC_BPP_ARG: u32 = 0x3e8;
    const REC_RELOC_ARGS: u32 = 0x3f0;
    const OBJ: u32 = BASE + 0x4000;
    const BUF: u32 = BASE + 0x8000;
    const ALLOC_BASE: u32 = BASE + 0x10000;
    const INIT_BASE: u32 = BASE + 0x12000;

    const PALETTE_TABLE: [u32; 0x19] = [
        0x3b4734, 0x3b4734, 0x3b4734, 0x3b4738, 0x3b4734, 0x3b4738, 0x3b4738, 0x3b4738, 0x3b4738,
        0x3b4734, 0x3b4734, 0x3b4738, 0x3b4734, 0x3b4734, 0x3b4734, 0x3b4738, 0x3b4734, 0x3b4734,
        0x3b4734, 0x3b4734, 0x3b4738, 0x3b4738, 0x3b4738, 0x3b4738, 0x3b4734,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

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

    fn gate_on(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn prep(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        install_fakes();
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put32(c, GATE, MAGIC);
        put64(c, RESULT, 0);
        for off in (0..0x100u32).step_by(4) {
            put32(c, CFG + off, 0);
        }
        for off in (0..0x400u32).step_by(4) {
            put32(c, REC + off, 0);
        }
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_calc_total(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_calc_total),
                ssx3_ee::s13::f_003b4478__generated,
            );
        }
        put64(c, REC + REC_CALC_ARG, c.g[A0][0]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_CALC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find_long(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_find_long),
                ssx3_ee::s13::f_003b3a10__generated,
            );
        }
        put64(c, REC + REC_FIND_ARG, c.g[A0][0]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_FIND_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_relocate(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_relocate),
                ssx3_ee::s13::f_003b4540__generated,
            );
        }
        put64(c, REC + REC_RELOC_ARGS, c.g[A0][0]);
        put64(c, REC + REC_RELOC_ARGS + 8, c.g[A1][0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_bpp(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_get_bpp),
                ssx3_ee::s13::f_003b39d8__generated,
            );
        }
        put64(c, REC + REC_BPP_ARG, c.g[A0][0]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_GETBPP);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_swizzle(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_swizzle),
                ssx3_ee::s13::f_003b4218__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]];
        for (i, v) in vals.iter().enumerate() {
            put64(c, REC + REC_SWIZZLE + 8 * i as u32, *v);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SWIZZLE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    /// Allocator hook (`0x00417828` slot): journal all five argument lanes, toggle the flags
    /// global (so a body that hoists it shows), and answer `base + call_index * 0x40`.
    fn fake_alloc(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        let idx = c.bus.read32(REC + REC_ALLOC_COUNT);
        let base = REC + REC_ALLOC_ARGS + idx * 0x40;
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]];
        for (i, v) in vals.iter().enumerate() {
            put64(c, base + 8 * i as u32, *v);
        }
        put32(c, REC + REC_ALLOC_COUNT, idx + 1);
        let flags = c.bus.read32(ALLOCATOR_FLAGS);
        put32(c, ALLOCATOR_FLAGS, flags ^ 0x8000);
        let abase = c.bus.read64(CFG + CFG_ALLOC_BASE);
        c.g[V0][0] = abase.wrapping_add((idx as u64).wrapping_mul(0x40));
        c.pc = c.g[RA][0] as u32;
    }

    /// Free hook (`0x003b0720` slot): journal the whole pointer and answer the configured word.
    fn fake_free(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s13::f_003b0720__generated);
        }
        let idx = c.bus.read32(REC + REC_FREE_COUNT);
        put64(c, REC + REC_FREE_ARGS + 8 * idx, c.g[A0][0]);
        put32(c, REC + REC_FREE_COUNT, idx + 1);
        c.g[V0][0] = c.bus.read64(CFG + CFG_FREE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_free_frame(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_free_frame),
                ssx3_ee::s13::f_003b08e0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_init_buffer(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_init_buffer),
                ssx3_ee::s13::f_003b1228__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        for (i, v) in vals.iter().enumerate() {
            put64(c, REC + REC_INITBUF + 8 * i as u32, *v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_hdr(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_get_hdr),
                ssx3_ee::s13::f_003b13d8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_init_frame(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_init_frame),
                ssx3_ee::s13::f_003b07f8__generated,
            );
        }
        let idx = c.bus.read32(REC + REC_INIT_COUNT);
        let base = REC + REC_INIT_ARGS + idx * 0x20;
        put64(c, base, c.g[A0][0]);
        put64(c, base + 8, c.g[A1][0]);
        put64(c, base + 16, c.g[A2][0]);
        put32(c, REC + REC_INIT_COUNT, idx + 1);
        if c.bus.read32(CFG + CFG_NULL_FRAME) != 0 {
            c.g[V0][0] = 0;
        } else {
            let ibase = c.bus.read64(CFG + CFG_INIT_BASE);
            c.g[V0][0] = ibase.wrapping_add((idx as u64).wrapping_mul(0x40));
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sce_init(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_sce_init),
                ssx3_ee::s15::f_00402708__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sce_create(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_sce_create),
                ssx3_ee::s15::f_004027b8__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        for (i, v) in vals.iter().enumerate() {
            put64(c, REC + REC_SCE + 8 * i as u32, *v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sce_callback(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_sce_callback),
                ssx3_ee::s15::f_00402c08__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        for (i, v) in vals.iter().enumerate() {
            put64(c, REC + REC_SCE + 0x20 + 8 * i as u32, *v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `AV_Player_Init` (0x003adec8): journal the eight register lanes and the stacked ninth
    /// argument (read at the caller's current `sp+0`).
    fn fake_av_player_init(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(
                c,
                prev_cell(fake_av_player_init),
                ssx3_ee::s13::f_003adec8__generated,
            );
        }
        let sp = c.g[SP][0] as u32;
        let vals = [
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            c.g[T0][0],
            c.g[T1][0],
            c.g[T2][0],
            c.g[T3][0],
            c.lw(sp),
        ];
        for (i, v) in vals.iter().enumerate() {
            put64(c, REC + REC_AV + 8 * i as u32, *v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4478),
                fake_calc_total,
                prev_cell(fake_calc_total),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B3A10),
                fake_find_long,
                prev_cell(fake_find_long),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4540),
                fake_relocate,
                prev_cell(fake_relocate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B39D8),
                fake_get_bpp,
                prev_cell(fake_get_bpp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4218),
                fake_swizzle,
                prev_cell(fake_swizzle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0720),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B08E0),
                fake_free_frame,
                prev_cell(fake_free_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B1228),
                fake_init_buffer,
                prev_cell(fake_init_buffer),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B13D8),
                fake_get_hdr,
                prev_cell(fake_get_hdr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B07F8),
                fake_init_frame,
                prev_cell(fake_init_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402708),
                fake_sce_init,
                prev_cell(fake_sce_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004027B8),
                fake_sce_create,
                prev_cell(fake_sce_create),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C08),
                fake_sce_callback,
                prev_cell(fake_sce_callback),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ADEC8),
                fake_av_player_init,
                prev_cell(fake_av_player_init),
            );
        });
    }

    macro_rules! pair_u64 {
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

    // --- SHP_Clone (0x3b4690). -----------------------------------------------------------------
    // Straight line: CalcTotalSize -> FindLongName -> allocator hook -> Relocate; whole 64-bit
    // return and argument lanes (noncanonical high halves) are journaled by the fakes.

    pair_u64!(
        old_shp_clone,
        new_shp_clone,
        ssx3_ee::s13::f_003b4690__generated,
        a_shp_clone
    );

    #[test]
    fn shp_clone_boundary() {
        fakes::boundary(old_shp_clone, new_shp_clone, 32, &|c, seed| {
            let mut r = prep(c, seed, 0x003b_4690);
            put32(c, SHP_ALLOC_HOOK, 0x0041_7828);
            put32(c, ALLOCATOR_FLAGS, r.next_u32());
            put64(c, CFG + CFG_CALC_RET, high_bits(&mut r, seed) | 0x1234_5678);
            put64(
                c,
                CFG + CFG_FIND_RET,
                high_bits(&mut r, seed / 2) | (BUF as u64 + 0x40),
            );
            put64(
                c,
                CFG + CFG_ALLOC_BASE,
                high_bits(&mut r, seed / 3) | ALLOC_BASE as u64,
            );
            c.g[A0][0] = high_bits(&mut r, seed / 4) | BUF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
        });
    }

    // --- SHP_IsPaletteFormat (0x3b4708). --------------------------------------------------------
    // Leaf: every format 0x18..0x3f (every jump-table index plus out-of-range), then random
    // values; the real table words are written into 0x004957c0.

    pair_u64!(
        old_shp_palette,
        new_shp_palette,
        ssx3_ee::s13::f_003b4708__generated,
        a_shp_is_palette_format
    );

    #[test]
    fn shp_is_palette_format_boundary() {
        fakes::boundary_mapped(
            old_shp_palette,
            new_shp_palette,
            160,
            &|c, seed| {
                let mut r = prep(c, seed, 0x003b_4708);
                for (i, w) in PALETTE_TABLE.iter().enumerate() {
                    put32(c, 0x0049_57c0 + 4 * i as u32, *w);
                }
                let fmt = if seed < 120 {
                    0x18 + (seed % 40)
                } else {
                    r.next_u32()
                };
                c.g[A0][0] = high_bits(&mut r, seed) | fmt as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_CalcPixelOffset (0x3b3e40). --------------------------------------------------------
    // Branches: CLUT16/CLUT32 with and without the 0x2000 swizzle flag: the swizzled branch's
    // (px & 0x1f) - 8 comparison and both shifts; plain CLUT; plain non-CLUT; swizzled non-CLUT
    // (SHP_SwizzleAddr arguments journaled); DXT1 width/height rounding, x/y /4 rounding for
    // full-64 values above/below -1 and noncanonical halves; level 0 (skipped), levels 1..3 with
    // w/h >= 2 and < 2 arms. Events are not due at 60 Hz in the boundary fixture.

    pair_u64!(
        old_shp_calc,
        new_shp_calc,
        ssx3_ee::s13::f_003b3e40__generated,
        a_shp_calc_pixel_offset
    );

    const CALC_XS: [u64; 12] = [
        0,
        5,
        10,
        20,
        25,
        42,
        23,
        u64::MAX,
        0xffff_ffff_ffff_fff0,
        0xdead_beef_0000_0005,
        0x0000_0001_0000_000a,
        7,
    ];
    const CALC_YS: [u64; 12] = [
        0,
        13,
        17,
        26,
        31,
        2,
        19,
        u64::MAX,
        0xffff_ffff_ffff_ffef,
        0xdead_beef_0000_0003,
        0x0000_0002_0000_0004,
        9,
    ];

    #[test]
    fn shp_calc_pixel_offset_boundary() {
        fakes::boundary(old_shp_calc, new_shp_calc, 96, &|c, seed| {
            let mut r = prep(c, seed, 0x003b_3e40);
            let kind = seed % 8;
            let i = seed / 8;
            let (fmt, flags) = match kind {
                0 => (0x20u32, 0x2000u32),
                1 => (0x21, 0x2000),
                2 => (0x20, 0),
                3 => (0x21, 0),
                4 => (0x40, 0),
                5 => (0x40, 0x2000),
                6 => (0x60, if i % 2 == 0 { 0 } else { 0x2000 }),
                _ => (
                    [0x22u32, 0x10, 0x38, 0x01, 0x80][(i % 5) as usize],
                    if (seed / 40) % 2 == 0 { 0 } else { 0x2000 },
                ),
            };
            let hdr = BUF;
            c.bus.write8(hdr, fmt as u8);
            c.bus
                .write16(hdr + SHP_WIDTH, [64u16, 4, 2, 1][(seed / 4 % 4) as usize]);
            c.bus
                .write16(hdr + SHP_HEIGHT, [64u16, 2, 4, 1][(seed / 16 % 4) as usize]);
            c.bus.write32(hdr + SHP_FLAGS, flags);
            put32(c, hdr + 8, r.next_u32());
            let mut bpp = match kind {
                0 | 2 => {
                    if i % 2 == 0 {
                        15u64
                    } else {
                        16
                    }
                }
                _ => [16u64, 32, 8, 4][(seed / 8 % 4) as usize],
            };
            if seed % 32 == 7 {
                bpp |= 0xdead_beef_0000_0000;
            }
            put64(c, CFG + CFG_GETBPP, bpp);
            put64(
                c,
                CFG + CFG_SWIZZLE_RET,
                high_bits(&mut r, seed / 5) | 0x2468_ace0,
            );
            let x = CALC_XS[(i % 12) as usize];
            let y = CALC_YS[(i % 12) as usize];
            let level = match seed / 2 % 4 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                _ => 3,
            };
            let level = if seed == 31 || seed == 95 {
                u64::MAX
            } else {
                level
            };
            c.g[A0][0] = high_bits(&mut r, seed / 6) | hdr as u64;
            c.g[A1][0] = x;
            c.g[A2][0] = y;
            c.g[A3][0] = level;
            c.g[T0][0] = full64(&mut r);
        });
    }

    // --- PS2_SONY_CODEC_INTERNAL_dtor (0x3b09a0). -----------------------------------------------
    // Branches: work buffer present/absent, IPU buffer present/absent, self-free flag set/clear,
    // both lists empty/1/2 nodes (all 72 combinations); the null-item skip inside the lists needs
    // a node pointer at address 8 (outside the private fixture range) and is not reached. Events
    // are not due at 60 Hz in the boundary fixture.

    pair_u64!(
        old_sony_dtor,
        new_sony_dtor,
        ssx3_ee::s13::f_003b09a0__generated,
        a_ps2_sony_codec_internal_dtor
    );

    fn make_list(c: &mut Cpu, head: u32, first: u32, n: u32) {
        let mut ring = vec![head];
        for i in 0..n {
            ring.push(first + 0x40 * i);
        }
        for (i, &x) in ring.iter().enumerate() {
            let next = if i + 1 < ring.len() {
                ring[i + 1]
            } else {
                head
            };
            let prev = if i == 0 {
                *ring.last().unwrap()
            } else {
                ring[i - 1]
            };
            put32(c, x, next);
            put32(c, x + 4, prev);
        }
        for &x in &ring[1..] {
            put32(c, x - 4, 0);
        }
    }

    #[test]
    fn ps2_sony_codec_internal_dtor_boundary() {
        fakes::boundary(old_sony_dtor, new_sony_dtor, 72, &|c, seed| {
            let mut r = prep(c, seed, 0x003b_09a0);
            let this = OBJ;
            fill(c, &mut r, OBJ, 0x100 / 4);
            put32(
                c,
                this + CODEC_WORK,
                if seed % 2 != 0 { ALLOC_BASE + 0x300 } else { 0 },
            );
            put32(
                c,
                this + CODEC_IPU,
                if (seed / 2) % 2 != 0 {
                    ALLOC_BASE + 0x340
                } else {
                    0
                },
            );
            make_list(c, this + CODEC_USED_LIST, BASE + 0x10000, (seed / 8) % 3);
            make_list(c, this + CODEC_FREE_LIST, BASE + 0x18000, (seed / 24) % 3);
            put32(c, ALLOCATOR_FREE, 0x003b_0720);
            put64(
                c,
                CFG + CFG_FREE_RET,
                high_bits(&mut r, seed / 3) | 0x0f0f_0f0f,
            );
            let flag = if (seed / 4) % 2 != 0 { 1u64 } else { 0 };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = (high_bits(&mut r, seed / 2) & !1) | flag;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2_SONY_CODEC_INTERNAL_Open (0x3b0c58). -----------------------------------------------
    // Branches: MPEG-1 (defaults arm), MPEG-2 progressive and MPEG-2 interlaced; work/IPU free
    // present/absent; 0..3 frames with InitFrame returning a pointer or null; negative h/v and
    // the -16/-32 gap arms of the signed division rounding; both columns and rows; allocator
    // flags reloaded (the fake toggles 0x00509438 after each allocation); SCE init/create/callback
    // calls with noncanonical high halves journaled. Events are not due at 60 Hz.

    pair_u64!(
        old_sony_open,
        new_sony_open,
        ssx3_ee::s13::f_003b0c58__generated,
        a_ps2_sony_codec_internal_open
    );

    const OPEN_OUT_GLOBALS: [u32; 12] = [
        0x0050_94d4,
        0x0050_94d8,
        0x0050_94dc,
        0x0050_94e0,
        0x0050_94fc,
        0x0050_9500,
        0x0050_9524,
        0x0050_9548,
        0x0050_9584,
        0x0050_958c,
        0x0050_95a0,
        0x0050_a088,
    ];

    #[test]
    fn ps2_sony_codec_internal_open_boundary() {
        fakes::boundary(old_sony_open, new_sony_open, 96, &|c, seed| {
            let mut r = prep(c, seed, 0x003b_0c58);
            let mode = seed % 3;
            let frees = (seed / 3) % 4;
            let frames = (seed / 12) % 4;
            let negative = (seed / 48) % 2 == 1;
            let this = OBJ;
            fill(c, &mut r, OBJ, 0x100 / 4);
            put32(
                c,
                this + CODEC_WORK,
                if frees & 1 != 0 {
                    ALLOC_BASE + 0x300
                } else {
                    0
                },
            );
            put32(
                c,
                this + CODEC_IPU,
                if frees & 2 != 0 {
                    ALLOC_BASE + 0x340
                } else {
                    0
                },
            );
            put32(c, this + CODEC_FREE_LIST, this + CODEC_FREE_LIST);
            put32(c, this + CODEC_FREE_LIST + 4, this + CODEC_FREE_LIST);
            let script = BUF;
            let stream = BUF + 0x100;
            fill(c, &mut r, script, 0x40 / 4);
            put32(c, script + SONY_SCRIPT_COUNT, frames);
            fill(c, &mut r, stream, 0x40 / 4);
            put32(c, stream + 4, r.next_u32());
            for (i, &a) in OPEN_OUT_GLOBALS.iter().enumerate() {
                put32(c, a, 0x7a7a_0000 + i as u32);
            }
            put32(c, MPEG2_MODE, if mode == 0 { 0 } else { 1 + seed });
            put32(
                c,
                SONY_DEFAULT_9524,
                if mode == 2 { 0 } else { 0x10 + seed },
            );
            let (mut h, mut v) = if negative {
                (
                    (-(0x21 + (seed % 7) as i32)) as u32,
                    (-(0x13 + (seed % 5) as i32)) as u32,
                )
            } else {
                (0x140 + seed, 0xe0 + seed)
            };
            if seed % 24 == 23 {
                h = 0xffff_fff0;
            }
            if seed % 32 == 31 && mode != 2 {
                v = 0xffff_fff0;
            } else if seed % 32 == 15 && mode == 2 {
                v = 0xffff_ffe0;
            }
            put32(c, SONY_H_SIZE, h);
            put32(c, SONY_V_SIZE, v);
            put32(c, ALLOCATOR_ALLOC, 0x0041_7828);
            put32(c, ALLOCATOR_FREE, 0x003b_0720);
            let flags = (if seed % 32 == 17 {
                0x0bad_0400
            } else {
                0x0bad_0000
            }) | seed;
            put32(c, ALLOCATOR_FLAGS, flags);
            put64(
                c,
                CFG + CFG_ALLOC_BASE,
                high_bits(&mut r, seed / 3) | ALLOC_BASE as u64,
            );
            put64(
                c,
                CFG + CFG_FREE_RET,
                high_bits(&mut r, seed / 4) | 0x0f0f_0f0f,
            );
            put64(
                c,
                CFG + CFG_INIT_BASE,
                high_bits(&mut r, seed / 5) | INIT_BASE as u64,
            );
            put32(c, CFG + CFG_NULL_FRAME, (seed % 5 == 4) as u32);
            c.g[A0][0] = high_bits(&mut r, seed / 5) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 6) | script as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 7) | stream as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AV_Player_ctor (0x3addc0). -------------------------------------------------------------
    // Straight line: streamer word cleared, AV_Player_Init called with
    // (self, a1, 0, a2, 0, 0, 0, a3) and a4 on the stack; returns whole self.

    pair_u64!(
        old_av_ctor,
        new_av_ctor,
        ssx3_ee::s13::f_003addc0__generated,
        a_av_player_ctor
    );

    #[test]
    fn av_player_ctor_boundary() {
        fakes::boundary(old_av_ctor, new_av_ctor, 32, &|c, seed| {
            let mut r = prep(c, seed, 0x003a_ddc0);
            fill(c, &mut r, OBJ, 0x80 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
        });
    }

    // --- AV_Player_ctor_3 (0x3ade58). -----------------------------------------------------------
    // Straight line: forwards all eight register lanes and the caller's stacked 9th argument
    // (read at the old caller's sp+0, sign-extended) to AV_Player_Init; returns whole self.

    pair_u64!(
        old_av_ctor3,
        new_av_ctor3,
        ssx3_ee::s13::f_003ade58__generated,
        a_av_player_ctor_3
    );

    #[test]
    fn av_player_ctor_3_boundary() {
        fakes::boundary(old_av_ctor3, new_av_ctor3, 32, &|c, seed| {
            let mut r = prep(c, seed, 0x003a_de58);
            fill(c, &mut r, OBJ, 0x80 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            let sp = c.g[SP][0] as u32;
            put32(c, sp, r.next_u32());
        });
    }

    // --- AV_Player_ctor_4 (0x3ade90). -----------------------------------------------------------
    // Straight line: forwards incoming t3 as the stacked 9th argument and passes constant 2 in
    // t3; returns whole self.

    pair_u64!(
        old_av_ctor4,
        new_av_ctor4,
        ssx3_ee::s13::f_003ade90__generated,
        a_av_player_ctor_4
    );

    #[test]
    fn av_player_ctor_4_boundary() {
        fakes::boundary(old_av_ctor4, new_av_ctor4, 32, &|c, seed| {
            let mut r = prep(c, seed, 0x003a_de90);
            fill(c, &mut r, OBJ, 0x80 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
        });
    }
}
