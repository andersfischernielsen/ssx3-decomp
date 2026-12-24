//! `wscriptcache_7` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-7`): the SHP shape unpacker, size/address queries and the
//! block-chain relocator from `src/ealib/seg_2B4578.c`.
//!
//! The SHAPE headers and block chains stay in guest RAM at their real layouts, reached through
//! the named offsets below. Calls into code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes (same-unit calls included), so the call logs
//! match the generated bodies'. The SHP allocator hook (`0x44c450`) and the block-size,
//! palette, swizzle and text helpers are called through their function-table entries.
//!
//! `SHP_GetBlockSize` (0x003b_3bb0) walks a compressed image's RefPack header and opcodes with
//! the local [`refpack_sizes`] (the same loop as `RefPack_GetSizes` 0x003b_4d00, answering the
//! unpacked size and the packed size as values) instead of lending an out-word to that function.
//!
//! `SHP_Unpack` lends a typed-filled 16-byte header (inside a `0x20`-byte scratch frame, the size
//! of the old body's local area up to its saved `ra`) to `SHP_GetBlockSize`; that callee only
//! reads it (accepted Rule 4 bridge). `SHP_CalcPixelDataSize` lends a one-byte header on the
//! stack to `SHP_GetBpp` the same way. Not reproduced on purpose: cycle charges, guest stack
//! frames and saved registers, and event back-edge delivery timing in loops (native code charges
//! no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SHP_CALC_TOTAL_SIZE: u32 = 0x003b_4478;
const SHP_GET_BLOCK_SIZE: u32 = 0x003b_3bb0;
const SHP_CALC_PIXEL_DATA_SIZE: u32 = 0x003b_3a50;
const STRLEN: u32 = 0x0041_6810;
const SHP_GET_PIXEL_PTR: u32 = 0x003b_4010;
const SHP_DECODE_DXT: u32 = 0x003b_33b0;
const SHP_CLONE: u32 = 0x003b_4690;
const SHP_RELOCATE: u32 = 0x003b_4540;
const SHP_GET_BPP: u32 = 0x003b_39d8;
const SHP_SWIZZLE_ADDR: u32 = 0x003b_4218;
const SHP_SWIZZLE_ADDR_PSMT4: u32 = 0x003b_42b0;
const SHP_SWIZZLE_ADDR_PSMT8: u32 = 0x003b_4338;
const SHP_SWIZZLE_ADDR_PSMCT16: u32 = 0x003b_43c0;
const SHP_SWIZZLE_ADDR_PSMCT32: u32 = 0x003b_4448;
const SHP_IS_PALETTE_FORMAT: u32 = 0x003b_4708;
const EA_MEM_COPY: u32 = 0x003e_6574;
const EA_MEM_MOVE: u32 = 0x003e_6188;
const EAC_UNPACK: u32 = 0x003b_47f8;
const SPRINTF: u32 = 0x0041_7828;

// --- SHAPE data and field offsets. -------------------------------------------------------------

const SHP_WIDTH: u32 = 0x4;
const SHP_HEIGHT: u32 = 0x6;
const SHP_FLAGS: u32 = 0xc;
const SHP_DATA: u32 = 0x10;
const SHP_HEADER_SIZE: u32 = 0x10;
const SHP_FLAG_DATA_AT_OFFSET: u32 = 0x1000;
const SHP_FLAG_SWIZZLED: u32 = 0x2000;

const SHP_FORMAT_32: u32 = 5;
const SHP_FORMAT_PALETTE16: u32 = 0x20;
const SHP_FORMAT_PALETTE32: u32 = 0x21;
const SHP_FORMAT_DXT1: u32 = 0x60;
const SHP_FORMAT_DXT3: u32 = 0x61;
const SHP_FORMAT_DXT5: u32 = 0x62;
const SHP_FORMAT_COMPRESSED: u32 = 0x80;

const SHP_BLOCK_O: u32 = 0x6f;
const SHP_BLOCK_I: u32 = 0x69;
const SHP_BLOCK_LONG_NAME: u32 = 0x70;
const SHP_BLOCK_PIPE: u32 = 0x7c;

const SHP_UNPACK_ALLOC_HOOK: u32 = 0x0044_c450;
const SHP_UNPACK_NAME: u64 = 0x0049_56e0;
const SHP_UNDXT_NAME: u64 = 0x0049_56e8;
const SHP_INFO_TEXT_FORMAT: u32 = 0x0049_57b8;
const SHP_INFO_TEXT_MIN_SIZE: i64 = 21;

const FIND_LONG_NAME_LOOP: u32 = 0x003b_3a20;
const FIND_INFO_DATA_LOOP: u32 = 0x003b_3d68;
const PIXEL_DATA_SIZE_LEVEL: u32 = 0x003b_3b20;
const PIXEL_PTR_LEVEL: u32 = 0x003b_40d8;
const UNPACK_DXT_LEVEL: u32 = 0x003b_37c8;
const CALC_TOTAL_SIZE_LOOP: u32 = 0x003b_44c0;
const RELOCATE_LOOP: u32 = 0x003b_45a0;
/// `RefPack_GetSizes` loop back-edge head.
const REFPACK_SIZES_HEAD: u32 = 0x003b_4d50;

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

/// Run `f` with a scratch stack frame of `size` bytes below `sp` and restore `sp` afterwards.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Copy a 16-byte SHAPE header to `dst` (the old body's unaligned `ldl/ldr` + `sdl/sdr` pair
/// moves exactly these bytes).
fn copy_header16(c: &mut Cpu, src: u32, dst: u32) {
    for i in 0..SHP_HEADER_SIZE {
        let b = c.bus.read8(src.wrapping_add(i));
        c.bus.write8(dst.wrapping_add(i), b);
    }
}

// --- SHP_Unpack (0x3b3578). --------------------------------------------------------------------

/// `SHPHeader* SHP_Unpack(const SHPHeader* img)` (0x3b3578): a copy of the image chain with its
/// first image in a plain format. A RefPack-compressed image (format bit 7) is decompressed
/// (`EAC_Unpack`) into a new block from the unpack allocator ("unShp"); a DXT image
/// (`0x60..0x62`: DXT1/3/5) is decoded level by level to 32 bits, its size rounded up to whole
/// 4x4 blocks ("undxt"); the rest of the chain is then copied after it (`SHP_Relocate`). Any
/// other image is cloned whole (`SHP_Clone`). Null for null.
pub fn shp_unpack(c: &mut Cpu, shape_full: u64) -> R<u64> {
    if shape_full == 0 {
        return Ok(0);
    }
    let old = shape_full as u32;
    let word = c.lw(old) as u32;
    let next_off = ((word as i32) >> 8) as u32;
    let next_ptr = old.wrapping_add(next_off);
    let mut tail_size: u32 = 0;
    if next_off != 0 && next_ptr != 0 {
        let r = call_full(c, SHP_CALC_TOTAL_SIZE, [sx(next_ptr), 0, 0, 0, 0, 0, 0, 0])?;
        tail_size = r as u32;
    }
    let format = c.lbu(old) as u32;
    let compressed = (format & SHP_FORMAT_COMPRESSED) != 0;
    with_frame(c, 0x20, |c, hdr| -> R<u64> {
        let new_shape_full: u64;
        let mut new_size: u32 = 0;
        let mut tail = tail_size;
        if compressed {
            copy_header16(c, old, hdr);
            let hfmt = (c.bus.read8(hdr) as u32) & 0x7f;
            c.bus.write8(hdr, hfmt as u8);
            new_size = call_full(c, SHP_GET_BLOCK_SIZE, [sx(hdr), 0, 0, 0, 0, 0, 0, 0])? as u32;
            let hook = c.lw(SHP_UNPACK_ALLOC_HOOK) as u32;
            let total = sx(new_size.wrapping_add(tail));
            new_shape_full = call_full(c, hook, [SHP_UNPACK_NAME, total, 0, 0, 0, 0, 0, 0])?;
            let new_shape = new_shape_full as u32;
            call_full(
                c,
                EA_MEM_COPY,
                [
                    new_shape_full,
                    shape_full,
                    SHP_HEADER_SIZE as u64,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            call_full(
                c,
                EAC_UNPACK,
                [
                    sx(old.wrapping_add(SHP_DATA)),
                    sx(new_shape.wrapping_add(SHP_DATA)),
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let f = (c.bus.read8(new_shape) & 0x7f) as u32;
            c.bus.write8(new_shape, f as u8);
        } else {
            let dxt_mode = match format {
                SHP_FORMAT_DXT1 => 1u32,
                SHP_FORMAT_DXT3 => 3,
                SHP_FORMAT_DXT5 => 5,
                _ => 0,
            };
            if dxt_mode == 0 {
                tail = 0;
                new_shape_full = call_full(c, SHP_CLONE, [shape_full, 0, 0, 0, 0, 0, 0, 0])?;
            } else {
                copy_header16(c, old, hdr);
                let w = c.lh(hdr.wrapping_add(SHP_WIDTH));
                let h = c.lh(hdr.wrapping_add(SHP_HEIGHT));
                let w_gt_neg1 = (w as i64) > -1;
                let h_gt_neg1 = (h as i64) > -1;
                let mut v1 = sx((w as u32).wrapping_add(3));
                let mut v0 = sx((h as u32).wrapping_add(3));
                if w_gt_neg1 {
                    v1 = w;
                }
                if h_gt_neg1 {
                    v0 = h;
                }
                v1 = sx(((v1 as u32 as i32) >> 2) as u32);
                v0 = sx(((v0 as u32 as i32) >> 2) as u32);
                v1 = sx((v1 as u32) << 2);
                v0 = sx((v0 as u32) << 2);
                v1 = sx((w as u32).wrapping_sub(v1 as u32));
                v0 = sx((h as u32).wrapping_sub(v0 as u32));
                let rem_w = sx((((v1 as u32) << 16) as i32 >> 16) as u32);
                let rem_h = sx((((v0 as u32) << 16) as i32 >> 16) as u32);
                let mut s5 = w;
                let mut s6 = h;
                if rem_w != 0 {
                    let tmp = sx((s5 as u32).wrapping_add(4));
                    s5 = sx((tmp as u32).wrapping_sub(rem_w as u32));
                }
                if rem_h != 0 {
                    let tmp = sx((s6 as u32).wrapping_add(4));
                    s6 = sx((tmp as u32).wrapping_sub(rem_h as u32));
                }
                c.sh(hdr.wrapping_add(SHP_WIDTH), s5);
                c.sh(hdr.wrapping_add(SHP_HEIGHT), s6);
                c.bus.write8(hdr, SHP_FORMAT_32 as u8);
                new_size = call_full(c, SHP_GET_BLOCK_SIZE, [sx(hdr), 0, 0, 0, 0, 0, 0, 0])? as u32;
                let hook = c.lw(SHP_UNPACK_ALLOC_HOOK) as u32;
                let total = sx(new_size.wrapping_add(tail));
                new_shape_full = call_full(c, hook, [SHP_UNDXT_NAME, total, 0, 0, 0, 0, 0, 0])?;
                let new_shape = new_shape_full as u32;
                call_full(
                    c,
                    EA_MEM_COPY,
                    [
                        new_shape_full,
                        shape_full,
                        SHP_HEADER_SIZE as u64,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                let flags0 = c.lw(new_shape.wrapping_add(SHP_FLAGS)) as u32;
                c.sb(new_shape, SHP_FORMAT_32 as u64);
                let levels0 = (flags0 >> 28).wrapping_add(1);
                c.sh(new_shape.wrapping_add(SHP_WIDTH), s5);
                c.sh(new_shape.wrapping_add(SHP_HEIGHT), s6);
                let mut s2 = 0u64;
                let mut s4 = s5;
                let mut s3 = s6;
                if (sx(levels0) as i64) > 0 {
                    loop {
                        let level_arg = s2;
                        let src_px = call_full(
                            c,
                            SHP_GET_PIXEL_PTR,
                            [shape_full, 0, 0, level_arg, 0, 0, 0, 0],
                        )?;
                        let dst_px = call_full(
                            c,
                            SHP_GET_PIXEL_PTR,
                            [new_shape_full, 0, 0, level_arg, 0, 0, 0, 0],
                        )?;
                        s2 = sx((s2 as u32).wrapping_add(1));
                        call_full(
                            c,
                            SHP_DECODE_DXT,
                            [src_px, dst_px, s4, s3, dxt_mode as u64, 0, 0, 0],
                        )?;
                        let flags = c.lw(new_shape.wrapping_add(SHP_FLAGS)) as u32;
                        let less_w = (s4 as i64) < 2;
                        let half_w = sx(((s4 as u32 as i32) >> 1) as u32);
                        let less_h = (s3 as i64) < 2;
                        let half_h = sx(((s3 as u32 as i32) >> 1) as u32);
                        let levels = sx((flags >> 28).wrapping_add(1));
                        if !less_w {
                            s4 = half_w;
                        }
                        let more = (s2 as i64) < (levels as i64);
                        if !less_h {
                            s3 = half_h;
                        }
                        if !more {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, UNPACK_DXT_LEVEL);
                        }
                    }
                }
            }
        }
        if tail != 0 {
            let new_shape = new_shape_full as u32;
            let f = c.bus.read8(new_shape) as u32;
            let word0 = f | new_size.wrapping_shl(8);
            c.sw(new_shape, word0 as u64);
            let dst = sx(new_shape.wrapping_add(new_size));
            let src_word = c.lw(old) as u32;
            let off = ((src_word as i32) >> 8) as u32;
            let src = if off == 0 {
                0
            } else {
                sx(old.wrapping_add(off))
            };
            call_full(c, SHP_RELOCATE, [dst, src, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(new_shape_full)
    })
}

// --- SHP_PaletteFormatForBpp (0x3b38b8). -------------------------------------------------------

/// `int SHP_PaletteFormatForBpp(int bpp)` (0x3b38b8): the format of a palette with `bpp`-bit
/// entries: 0x20 for 15/16, 0x21 for 32, 0 otherwise (also for 18 and 24).
pub fn shp_palette_format_for_bpp(bpp: u64) -> u32 {
    match bpp as u32 {
        15 | 16 => 0x20,
        32 => 0x21,
        _ => 0,
    }
}

// --- SHP_FindLongName (0x3b3a10). --------------------------------------------------------------

/// `const char* SHP_FindLongName(const SHPHeader* img)` (0x3b3a10): walk the block chain from
/// `img` (itself included) to the first "p" block and return its name (+4); null at the end of
/// the chain.
pub fn shp_find_long_name(c: &mut Cpu, img_full: u64) -> u32 {
    if img_full == 0 {
        return 0;
    }
    let mut cur = img_full as u32;
    let mut format = c.lbu(cur) as u32;
    loop {
        if format == SHP_BLOCK_LONG_NAME {
            return cur.wrapping_add(4);
        }
        let word = c.lw(cur) as u32;
        let off = ((word as i32) >> 8) as u32;
        let off_v = sx(off);
        let next = sx(cur.wrapping_add(off));
        let next_full = if off_v != 0 { next } else { 0 };
        if next_full == 0 {
            break;
        }
        cur = next_full as u32;
        format = c.lbu(cur) as u32;
        if event_due(c) {
            deliver_event_here(c, FIND_LONG_NAME_LOOP);
        }
    }
    0
}

// --- SHP_CalcPixelDataSize (0x3b3a50). ---------------------------------------------------------

/// `int SHP_CalcPixelDataSize(int format, int w, int h, int maxLevel, int swizzled)`
/// (0x3b3a50): the bytes of an image's pixel data plus its 16-byte header (0 when there are
/// none). A palette (formats 0x20/0x21) stored swizzled pads its entry count (16..23 extra
/// entries per 32 to 24, 8..15 by 8) and has no mip levels; other images sum levels
/// 0..=`maxLevel` (each at least 1x1, DXT levels rounded up to 4x4, each level after the first
/// 16-byte aligned) of rows rounded up to bytes.
pub fn shp_calc_pixel_data_size(
    c: &mut Cpu,
    format_full: u64,
    width_full: u64,
    height_full: u64,
    max_level: u64,
    swizzled_full: u64,
) -> R<u32> {
    let format_low = format_full as u32;
    let width_low_initial = width_full as u32;
    let height_low = height_full as u32;
    with_frame(c, 0x10, |c, hdr| -> R<u32> {
        c.sb(hdr, format_low as u64);
        let bpp_full = call_full(c, SHP_GET_BPP, [sx(hdr), 0, 0, 0, 0, 0, 0, 0])?;
        let bits = if bpp_full != 0xf { bpp_full } else { 0x10 };
        let palette = format_low.wrapping_sub(SHP_FORMAT_PALETTE16) < 2;
        if palette && swizzled_full != 0 {
            let mut width = width_low_initial;
            let v1 = width & 0x1f;
            let upper = sx(v1.wrapping_sub(0x10)) < 8;
            if upper {
                width = (width & !0x1f).wrapping_add(0x18);
            } else {
                let v0 = sx(v1.wrapping_sub(8));
                if !(7u64 < v0) {
                    width = width.wrapping_add(8);
                }
            }
            let product = (width as i32).wrapping_mul(bits as u32 as i32);
            let total = product / 8;
            if total == 0 {
                return Ok(0);
            }
            return Ok((total as u32).wrapping_add(0x10));
        }
        let dxt = format_low.wrapping_sub(SHP_FORMAT_DXT1) < 3;
        let mut total: i32 = 0;
        let mut level: u64 = 0;
        loop {
            let shift = (level as u32) & 31;
            let mut mw = sx(((width_low_initial as i32) >> shift) as u32);
            let mut mh = sx(((height_low as i32) >> shift) as u32);
            if (mw as i64) <= 0 {
                mw = 1;
            }
            if (mh as i64) <= 0 {
                mh = 1;
            }
            if dxt {
                mw = sx((mw as u32).wrapping_add(3) & !3);
                mh = sx((mh as u32).wrapping_add(3) & !3);
            }
            if total != 0 {
                total = ((total as u32).wrapping_add(0xf) & !0xf) as i32;
            }
            let product = (mw as u32 as i32).wrapping_mul(bits as u32 as i32);
            let bytes = product.wrapping_add(7) / 8;
            let area = bytes.wrapping_mul(mh as u32 as i32);
            level = sx((level as u32).wrapping_add(1));
            let done = max_level < level;
            total = total.wrapping_add(area);
            if done {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PIXEL_DATA_SIZE_LEVEL);
            }
        }
        let result = if total == 0 {
            0
        } else {
            (total as u32).wrapping_add(0x10)
        };
        Ok(result)
    })
}

// --- SHP_FindInfoData (0x3b3d40). ---------------------------------------------------------------

/// `void* SHP_FindInfoData(const SHPHeader* img)` (0x3b3d40): walk the block chain from `img`
/// (itself included) to the first "i" block; its data (+0x10) when its +6 flags have bit 4,
/// else null (also when there is no "i" block).
pub fn shp_find_info_data(c: &mut Cpu, img_full: u64) -> u32 {
    if img_full == 0 {
        return 0;
    }
    let mut a1 = img_full as u32;
    let mut a2: u32 = 0;
    let mut flags: u32 = 0;
    let mut found = false;
    let first_fmt = c.lbu(a1) as u32;
    if first_fmt == SHP_BLOCK_I {
        flags = c.lhu(a1.wrapping_add(SHP_HEIGHT)) as u32;
        a2 = a1.wrapping_add(SHP_DATA);
        found = true;
    } else {
        let mut word = c.lw(a1) as u32;
        loop {
            let off = ((word as i32) >> 8) as u32;
            let off_v = sx(off);
            let next = sx(a1.wrapping_add(off));
            let a0 = if off_v != 0 { next as u32 } else { 0 };
            a1 = a0;
            if a1 == 0 {
                break;
            }
            let fmt = c.lbu(a1) as u32;
            if fmt == SHP_BLOCK_I {
                flags = c.lhu(a1.wrapping_add(SHP_HEIGHT)) as u32;
                a2 = a1.wrapping_add(SHP_DATA);
                found = true;
                break;
            }
            word = c.lw(a1) as u32;
            if event_due(c) {
                deliver_event_here(c, FIND_INFO_DATA_LOOP);
            }
        }
    }
    if found && (flags & 0x10) == 0 {
        a2 = 0;
    }
    a2
}

// --- SHP_GetPixelPtr (0x3b4010). ---------------------------------------------------------------

/// `u8* SHP_GetPixelPtr(const SHPHeader* img, int x, int y, int level)` (0x3b4010): the
/// address of pixel (`x`, `y`) of mip `level`. Levels are skipped by their bit sizes (each
/// 16-bit aligned, halving w and h down to 1); DXT1 (0x60) images count in 4x4 blocks of
/// 64 bits. Palettes stored swizzled index their entries as the GS does (entries 8..15 and
/// 16..23 of each 32 swapped), other swizzled images go through `SHP_SwizzleAddr`; otherwise
/// rows are 16-bit aligned. Bits 15 count as 16.
pub fn shp_get_pixel_ptr(
    c: &mut Cpu,
    img_full: u64,
    x_full: u64,
    y_full: u64,
    level_full: u64,
) -> R<u32> {
    let img = img_full as u32;
    let flags_data = c.lw(img.wrapping_add(SHP_FLAGS)) as u32;
    let data: u32 = if flags_data & SHP_FLAG_DATA_AT_OFFSET != 0 {
        let off = c.lw(img.wrapping_add(SHP_DATA)) as u32;
        img.wrapping_add(off)
    } else {
        img.wrapping_add(SHP_DATA)
    };
    let mut w = c.lh(img.wrapping_add(SHP_WIDTH));
    let mut h = c.lh(img.wrapping_add(SHP_HEIGHT));
    let mut px = x_full;
    let mut py = y_full;
    let bpp_full = call_full(c, SHP_GET_BPP, [img_full, 0, 0, 0, 0, 0, 0, 0])?;
    let format = c.lbu(img) as u32;
    let mut bits = if bpp_full != 0xf { bpp_full } else { 0x10 };
    if format == SHP_FORMAT_DXT1 {
        bits = 0x40;
    }
    if format == SHP_FORMAT_DXT1 {
        let v0 = sx((w as u32).wrapping_add(3));
        let v1 = sx((h as u32).wrapping_add(3));
        w = sx(((v0 as u32 as i32) >> 2) as u32);
        h = sx(((v1 as u32 as i32) >> 2) as u32);
    }
    let mut s3 = 0u64;
    let flags_final = c.lw(img.wrapping_add(SHP_FLAGS));
    let t2 = format as u64;
    if (level_full as i64) > 0 {
        let mut level = level_full;
        loop {
            let area = sx((w as u32 as i32).wrapping_mul(h as u32 as i32) as u32);
            s3 = sx(((s3 as u32).wrapping_add(0xf)) & !0xf);
            let less_w = (w as i64) < 2;
            let half_w = sx(((w as u32 as i32) >> 1) as u32);
            let less_h = (h as i64) < 2;
            let half_h = sx(((h as u32 as i32) >> 1) as u32);
            if !less_w {
                w = half_w;
            }
            let prod = sx((area as u32 as i32).wrapping_mul(bits as u32 as i32) as u32);
            if !less_h {
                h = half_h;
            }
            level = sx((level as u32).wrapping_sub(1));
            let more = level != 0;
            s3 = sx((s3 as u32).wrapping_add(prod as u32));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PIXEL_PTR_LEVEL);
            }
        }
    }
    let format_byte = t2 & 0xff;
    if format_byte == SHP_FORMAT_DXT1 as u64 {
        let mut a0 = sx((x_full as u32).wrapping_add(3));
        let y_gt_neg1 = (-1i64) < (y_full as i64);
        let mut v1 = sx((y_full as u32).wrapping_add(3));
        let x_gt_neg1 = (-1i64) < (x_full as i64);
        if y_gt_neg1 {
            v1 = y_full;
        }
        if x_gt_neg1 {
            a0 = x_full;
        }
        py = sx(((v1 as u32 as i32) >> 2) as u32);
        px = sx(((a0 as u32 as i32) >> 2) as u32);
    }
    let v0 = sx((t2 as u32).wrapping_sub(SHP_FORMAT_PALETTE16));
    let palette = v0 < 2;
    let swizzled = (flags_final & SHP_FLAG_SWIZZLED as u64) != 0;
    let offset: u32 = if palette && swizzled {
        let mut pos = px;
        let v0_cmp = sx(((px as u32) & 0x1f).wrapping_sub(8));
        let v1_cmp = 0xfu64 < v0_cmp;
        if !v1_cmp {
            pos = px ^ 0x18;
        }
        if format_byte == SHP_FORMAT_PALETTE32 as u64 {
            pos = sx((pos as u32) << 5);
        } else {
            let v1f = format_byte ^ 0x20;
            let v0f = sx((pos as u32) << 4);
            if v1f == 0 {
                pos = v0f;
            }
        }
        pos as u32
    } else if !palette && swizzled {
        let sw = call_full(c, SHP_SWIZZLE_ADDR, [px, py, w, h, bits, 0, 0, 0])?;
        (sw as u32).wrapping_add(s3 as u32)
    } else {
        let row = (w as u32 as i32).wrapping_mul(bits as u32 as i32) as u32;
        let row_aligned = sx(row.wrapping_add(0xf) & !0xf);
        let px_bits = (px as u32 as i32).wrapping_mul(bits as u32 as i32) as u32;
        let py_bits = (py as u32 as i32).wrapping_mul(row_aligned as u32 as i32) as u32;
        let a2 = sx(py_bits.wrapping_add(px_bits));
        (a2 as u32).wrapping_add(s3 as u32)
    };
    let byte_off = ((offset as i32) >> 3) as u32;
    Ok(data.wrapping_add(byte_off))
}

// --- SHP_SwizzleAddr (0x3b4218). ---------------------------------------------------------------

/// `uint SHP_SwizzleAddr(int x, int y, int w, int h, int bpp)` (0x3b4218): the bit offset of
/// pixel (`x`, `y`) in a swizzled image of width `w`, by the GS layout for the depth (PSMT4,
/// PSMT8, PSMCT16 for 15 and 16, PSMCT32); 0 for other depths.
pub fn shp_swizzle_addr(c: &mut Cpu, x_full: u64, y_full: u64, w_full: u64, bpp: u64) -> R<u64> {
    let v1 = (bpp as u32).wrapping_sub(4);
    if !(sx(v1) < 0x1d) {
        return Ok(0);
    }
    let target = match v1 {
        0 => Some(SHP_SWIZZLE_ADDR_PSMT4),
        4 => Some(SHP_SWIZZLE_ADDR_PSMT8),
        11 | 12 => Some(SHP_SWIZZLE_ADDR_PSMCT16),
        28 => Some(SHP_SWIZZLE_ADDR_PSMCT32),
        _ => None,
    };
    match target {
        Some(t) => call_full(c, t, [x_full, y_full, w_full, x_full, bpp, 0, 0, 0]),
        None => Ok(0),
    }
}

// --- SHP_CalcTotalSize (0x3b4478). -------------------------------------------------------------

/// `int SHP_CalcTotalSize(const SHPHeader* img)` (0x3b4478): the bytes of a whole block chain
/// laid out as `SHP_Relocate` lays it out: each block after the first starts at the next
/// 16-byte boundary (relative to `img`'s own alignment).
pub fn shp_calc_total_size(c: &mut Cpu, shape_full: u64) -> R<u32> {
    let align = (((shape_full as u32).wrapping_add(0xf)) & !0xf).wrapping_sub(shape_full as u32);
    let align16 = align.wrapping_sub(0x10);
    if shape_full == 0 {
        return Ok(0);
    }
    let mut size: u32 = 0;
    let mut cur_full = shape_full;
    loop {
        let block_size = call_full(c, SHP_GET_BLOCK_SIZE, [cur_full, 0, 0, 0, 0, 0, 0, 0])?;
        let bs = block_size as u32;
        if size != 0 {
            let fmt = c.lbu(cur_full as u32) as u64;
            let pal = call_full(c, SHP_IS_PALETTE_FORMAT, [fmt, 0, 0, 0, 0, 0, 0, 0])?;
            let diff = size.wrapping_sub(align);
            if pal == 0 {
                size = (diff.wrapping_add(0xf) & !0xf).wrapping_add(align);
            } else {
                size = (diff.wrapping_add(0x1f) & !0xf).wrapping_add(align16);
            }
        }
        let word = c.lw(cur_full as u32) as u32;
        let off = ((word as i32) >> 8) as u32;
        let off_v = sx(off);
        let next = sx((cur_full as u32).wrapping_add(off));
        let next_full = if off_v != 0 { next } else { 0 };
        let more = next_full != 0;
        size = size.wrapping_add(bs);
        cur_full = next_full;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, CALC_TOTAL_SIZE_LOOP);
        }
    }
    Ok(size)
}

// --- SHP_GetBlockSize (0x3b3bb0). --------------------------------------------------------------

/// `int RefPack_GetSizes(p, &packed)` (0x3b4d00) on values: sniff the header (5-byte long form
/// when the first byte is odd, else 3-byte short form), read the 24-bit unpacked size and walk
/// the pack opcodes to the end marker. Answers the unpacked size and the packed byte count
/// (`None` only for a null `p`, which the caller never passes: the caller's out-word then stays
/// its initial 0).
fn refpack_sizes(c: &mut Cpu, p: u32) -> (u32, Option<u32>) {
    let flags = c.lbu(p) as u32;
    let mut cursor = if (flags << 8) & 0x100 != 0 {
        p.wrapping_add(5)
    } else {
        p.wrapping_add(2)
    };
    let b0 = c.lbu(cursor) as u32;
    cursor = cursor.wrapping_add(1);
    let b1 = c.lbu(cursor) as u32;
    cursor = cursor.wrapping_add(1);
    let hi = b0.wrapping_shl(8).wrapping_add(b1);
    let b2 = c.lbu(cursor) as u32;
    cursor = cursor.wrapping_add(1);
    let unpacked = hi.wrapping_shl(8).wrapping_add(b2);
    loop {
        let command = c.lbu(cursor) as u32;
        cursor = cursor.wrapping_add(1);
        if command & 0x80 == 0 {
            cursor = cursor.wrapping_add(1);
            cursor = cursor.wrapping_add(command & 0x3);
        } else if command & 0x40 == 0 {
            let next = c.lbu(cursor) as u32;
            cursor = cursor.wrapping_add(2);
            cursor = cursor.wrapping_add(next >> 6);
        } else if command & 0x20 == 0 {
            cursor = cursor.wrapping_add(3);
            cursor = cursor.wrapping_add(command & 0x3);
        } else {
            let literals = ((command & 0x1f) << 2) + 4;
            if literals >= 0x71 {
                cursor = cursor.wrapping_add(command & 0x3);
                return (unpacked, Some(cursor.wrapping_sub(p)));
            }
            cursor = cursor.wrapping_add(literals);
        }
        if event_due(c) {
            deliver_event_here(c, REFPACK_SIZES_HEAD);
        }
    }
}

/// `int SHP_GetBlockSize(const SHPHeader* block)` (0x3b3bb0): the bytes of one block of an image
/// chain. "o": its size + 8; "|": 8 per entry + 8; "p": the long name + NUL + 4; "i": 16, or 16
/// + its size (0 meaning 0xf0); images: the header and pixel data (`SHP_CalcPixelDataSize` from
/// the header's format, size, mip levels and swizzle flag bit 13), or for compressed images the
/// RefPack stream's packed size + 16 (0 when its unpacked size is 0).
pub fn shp_get_block_size(c: &mut Cpu, block_full: u64) -> R<u64> {
    let block = block_full as u32;
    let tag = c.lbu(block);
    if tag == SHP_BLOCK_O as u64 {
        let size = c.lw(block.wrapping_add(4));
        return Ok(sx((size as u32).wrapping_add(8)));
    }
    if tag < SHP_BLOCK_LONG_NAME as u64 {
        if tag == SHP_BLOCK_I as u64 {
            let flags = c.lhu(block.wrapping_add(6));
            if flags & 0x10 == 0 {
                return Ok(SHP_HEADER_SIZE as u64);
            }
            let mut size = c.lhu(block.wrapping_add(4));
            if size == 0 {
                size = 0xf0;
            }
            return Ok(sx((size as u32).wrapping_add(SHP_HEADER_SIZE)));
        }
    } else {
        if tag == SHP_BLOCK_LONG_NAME as u64 {
            let len = call_full(c, STRLEN, [sx(block.wrapping_add(4)), 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(sx((len as u32).wrapping_add(5)));
        }
        if tag == SHP_BLOCK_PIPE as u64 {
            let count = c.lw(block.wrapping_add(4));
            return Ok(sx(((count as u32) << 3).wrapping_add(8)));
        }
    }
    // An image.
    if c.lbu(block) & SHP_FORMAT_COMPRESSED as u64 != 0 {
        let at_offset = c.lw(block.wrapping_add(SHP_FLAGS)) as u32 & SHP_FLAG_DATA_AT_OFFSET != 0;
        let src = if at_offset {
            let offset = c.lw(block.wrapping_add(SHP_DATA)) as u32;
            block.wrapping_add(offset)
        } else {
            block.wrapping_add(SHP_DATA)
        };
        let (unpacked, packed) = refpack_sizes(c, src);
        if unpacked == 0 {
            return Ok(0);
        }
        return Ok(sx(packed.unwrap_or(0).wrapping_add(SHP_HEADER_SIZE)));
    }
    let flags = c.lw(block.wrapping_add(SHP_FLAGS));
    let height = c.lh(block.wrapping_add(SHP_HEIGHT));
    let mips = sx(((flags as u32 as i32) >> 13) as u32) & 1;
    let format = c.lbu(block);
    let width = c.lh(block.wrapping_add(SHP_WIDTH));
    let levels = sx((flags as u32) >> 28);
    call_full(
        c,
        SHP_CALC_PIXEL_DATA_SIZE,
        [format, width, height, levels, mips, 0, 0, 0],
    )
}

// --- SHP_Relocate (0x3b4540). ------------------------------------------------------------------

/// `void SHP_Relocate(SHPHeader* dst, const SHPHeader* src)` (0x3b4540): copy the block chain
/// at `src` to `dst`, block by block at the offsets `SHP_CalcTotalSize` counts, relinking each
/// copied block's next offset (the last one ends the chain). A copied "i" block of 21 bytes or
/// more gets `"EAGL<w>"` (its +4 half) written at +0x10.
pub fn shp_relocate(c: &mut Cpu, dst_full: u64, src_full: u64) -> R<()> {
    let dst = dst_full as u32;
    let align = (((src_full as u32).wrapping_add(0xf)) & !0xf).wrapping_sub(src_full as u32);
    let align16 = align.wrapping_sub(0x10);
    if src_full == 0 {
        return Ok(());
    }
    let mut cur_full = src_full;
    let mut offset: u32 = 0;
    let mut prev_copy: u32 = 0;
    loop {
        let size_full = call_full(c, SHP_GET_BLOCK_SIZE, [cur_full, 0, 0, 0, 0, 0, 0, 0])?;
        let size_low = size_full as u32;
        if offset != 0 {
            let fmt = c.lbu(cur_full as u32) as u64;
            let pal = call_full(c, SHP_IS_PALETTE_FORMAT, [fmt, 0, 0, 0, 0, 0, 0, 0])?;
            let diff = offset.wrapping_sub(align);
            if pal == 0 {
                offset = (diff.wrapping_add(0xf) & !0xf).wrapping_add(align);
            } else {
                offset = (diff.wrapping_add(0x1f) & !0xf).wrapping_add(align16);
            }
        }
        let prev = prev_copy;
        let copy = dst.wrapping_add(offset);
        prev_copy = copy;
        if prev != 0 {
            let pfmt = c.lbu(prev) as u32;
            let diff = copy.wrapping_sub(prev);
            let word = pfmt | diff.wrapping_shl(8);
            c.sw(prev, word as u64);
        }
        let cur_fmt = c.lbu(copy) as u32;
        c.sw(copy, cur_fmt as u64);
        let next_word: u32;
        if size_full == 0 {
            next_word = c.lw(cur_full as u32) as u32;
        } else {
            call_full(
                c,
                EA_MEM_MOVE,
                [sx(copy), cur_full, size_full, 0, 0, 0, 0, 0],
            )?;
            let copied_fmt = c.lbu(copy) as u32;
            if copied_fmt != SHP_BLOCK_I {
                next_word = c.lw(cur_full as u32) as u32;
            } else if (size_full as i64) < SHP_INFO_TEXT_MIN_SIZE {
                next_word = c.lw(cur_full as u32) as u32;
            } else {
                let width = c.lh(copy.wrapping_add(SHP_WIDTH));
                let fmt_str = sx(SHP_INFO_TEXT_FORMAT);
                call_full(
                    c,
                    SPRINTF,
                    [
                        sx(copy.wrapping_add(SHP_DATA)),
                        fmt_str,
                        width,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                next_word = c.lw(cur_full as u32) as u32;
            }
        }
        let off = ((next_word as i32) >> 8) as u32;
        let off_v = sx(off);
        let next = sx((cur_full as u32).wrapping_add(off));
        let next_full = if off_v != 0 { next } else { 0 };
        offset = offset.wrapping_add(size_low);
        cur_full = next_full;
        if cur_full == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, RELOCATE_LOOP);
        }
    }
    Ok(())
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
        set_ret(c, v);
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

fn a_shp_unpack(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_unpack(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_shp_palette_format_for_bpp(c: &mut Cpu) {
    let v = shp_palette_format_for_bpp(arg64(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_shp_find_long_name(c: &mut Cpu) {
    let v = shp_find_long_name(c, arg64(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_shp_calc_pixel_data_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_calc_pixel_data_size(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u32(c, ra, r);
}

fn a_shp_find_info_data(c: &mut Cpu) {
    let v = shp_find_info_data(c, arg64(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_shp_get_pixel_ptr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_get_pixel_ptr(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32(c, ra, r);
}

fn a_shp_swizzle_addr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_swizzle_addr(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 4));
    done_u64(c, ra, r);
}

fn a_shp_calc_total_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_calc_total_size(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_shp_get_block_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_get_block_size(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_shp_relocate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_relocate(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_3578, a_shp_unpack, "SHP_Unpack"),
    (
        0x003b_38b8,
        a_shp_palette_format_for_bpp,
        "SHP_PaletteFormatForBpp",
    ),
    (0x003b_3a10, a_shp_find_long_name, "SHP_FindLongName"),
    (
        0x003b_3a50,
        a_shp_calc_pixel_data_size,
        "SHP_CalcPixelDataSize",
    ),
    (0x003b_3d40, a_shp_find_info_data, "SHP_FindInfoData"),
    (0x003b_4010, a_shp_get_pixel_ptr, "SHP_GetPixelPtr"),
    (0x003b_4218, a_shp_swizzle_addr, "SHP_SwizzleAddr"),
    (0x003b_3bb0, a_shp_get_block_size, "SHP_GetBlockSize"),
    (0x003b_4478, a_shp_calc_total_size, "SHP_CalcTotalSize"),
    (0x003b_4540, a_shp_relocate, "SHP_Relocate"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `wscriptcache_7`).
    const GATE: u32 = DATA + 0x43c0;
    const MAGIC: u32 = 0x5e30_0011;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const REC: u32 = BASE + 0x700;
    const IMG: u32 = BASE + 0x2000;
    const DST: u32 = BASE + 0x6000;

    const CFG_GETBLOCK_CNT: u32 = 0x00;
    const CFG_GETBLOCK_TABLE: u32 = 0x10;
    const CFG_GETBPP: u32 = 0x60;
    const CFG_ALLOC_RET: u32 = 0x68;
    const CFG_CALC_TOTAL_RET: u32 = 0x70;
    const CFG_PIXPTR_CNT: u32 = 0x78;
    const CFG_CLONE_RET: u32 = 0x80;

    const REC_GETBPP_FMT: u32 = 0x00;
    const REC_SWIZZLE_ARGS: u32 = 0x20;
    const REC_DECODE_ARGS: u32 = 0x60;
    const REC_CLONE_ARG: u32 = 0xa0;
    const REC_CALC_TOTAL_ARG: u32 = 0xa8;
    const REC_RELOCATE_ARGS: u32 = 0xb0;
    const REC_GETBLOCK_HDR: u32 = 0x100;
    const REC_MEMCPY: u32 = 0x200;
    const REC_EAC: u32 = 0x220;
    const REC_SPRINTF: u32 = 0x240;
    const REC_MEMMOVE: u32 = 0x260;
    const REC_PIXEL_SIZE: u32 = 0x280;
    const REC_STRLEN: u32 = 0x2c0;
    const CFG_PIXEL_SIZE_RET: u32 = 0x90;

    const PALETTE_TABLE: [u32; 18] = [
        0x003b_38e4,
        0x003b_38e4,
        0x003b_38f8,
        0x003b_38ec,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38ec,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38f8,
        0x003b_38f4,
    ];
    const SWIZZLE_TABLE: [u32; 29] = [
        0x003b_4250,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_4260,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_4270,
        0x003b_4280,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_429c,
        0x003b429c,
        0x003b_429c,
        0x003b_429c,
        0x003b_4290,
    ];

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }
    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }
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

    // --- Gated test fakes. ---------------------------------------------------------------------

    fn fake_get_block_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_block_size),
                ssx3_ee::s13::f_003b3bb0__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_GETBLOCK_CNT);
        c.bus.write32(CFG + CFG_GETBLOCK_CNT, n.wrapping_add(1));
        let ret = c.bus.read32(CFG + CFG_GETBLOCK_TABLE + (n & 15) * 4);
        let hdr_idx = n & 7;
        let hdr = c.g[A0][0] as u32;
        for i in 0..0x10u32 {
            let b = c.bus.read8(hdr.wrapping_add(i));
            c.bus.write8(REC + REC_GETBLOCK_HDR + hdr_idx * 0x10 + i, b);
        }
        c.g[V0][0] = sx(ret);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_bpp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_bpp),
                ssx3_ee::s13::f_003b39d8__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let fmt = c.bus.read8(a0);
        c.bus.write32(REC + REC_GETBPP_FMT, fmt as u32);
        let ret = c.bus.read64(CFG + CFG_GETBPP);
        c.g[V0][0] = ret;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_palette_format(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_palette_format),
                ssx3_ee::s13::f_003b4708__generated,
            );
        }
        let fmt = c.g[A0][0] as u32;
        let ans = fmt == SHP_FORMAT_PALETTE16 || fmt == SHP_FORMAT_PALETTE32;
        c.g[V0][0] = ans as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_swizzle_addr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_swizzle_addr),
                ssx3_ee::s13::f_003b4218__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]];
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(REC + REC_SWIZZLE_ARGS + i as u32 * 8, *v);
        }
        let ans = fakes::mix(
            vals[0]
                ^ fakes::mix(vals[1])
                ^ fakes::mix(vals[2])
                ^ fakes::mix(vals[3])
                ^ fakes::mix(vals[4]),
        );
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_psmt {
        ($name:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s13::$gen);
                }
                let a0 = c.g[A0][0];
                let a1 = c.g[A1][0];
                let a2 = c.g[A2][0];
                let a3 = c.g[A3][0];
                let ans = fakes::mix(
                    a0 ^ fakes::mix(a1 ^ 0x1111_1111_1111_1111)
                        ^ fakes::mix(a2 ^ 0x2222_2222_2222_2222)
                        ^ fakes::mix(a3 ^ 0x3333_3333_3333_3333),
                ) ^ 0xdead_beef_0000_0000;
                c.g[V0][0] = ans;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }
    gated_psmt!(fake_psmt4, f_003b42b0__generated);
    gated_psmt!(fake_psmt8, f_003b4338__generated);
    gated_psmt!(fake_psmct16, f_003b43c0__generated);
    gated_psmt!(fake_psmct32, f_003b4448__generated);

    fn fake_alloc_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        put64(c, REC + REC_SPRINTF, a0);
        put64(c, REC + REC_SPRINTF + 8, a1);
        put64(c, REC + REC_SPRINTF + 16, a2);
        if a1 as u32 == SHP_INFO_TEXT_FORMAT {
            let dst = a0 as u32;
            let v = fakes::mix(a2 ^ 0x5555_5555_5555_5555);
            put64(c, dst, v);
            c.g[V0][0] = 6;
        } else {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `SHP_CalcPixelDataSize` (0x3b3a50): record the five argument lanes, answer the fixture.
    fn fake_pixel_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pixel_size),
                ssx3_ee::s13::f_003b3a50__generated,
            );
        }
        for (i, r) in [A0, A1, A2, A3, T0].into_iter().enumerate() {
            let v = c.g[r][0];
            put64(c, REC + REC_PIXEL_SIZE + 8 * i as u32, v);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_PIXEL_SIZE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    /// `strlen` (0x416810): record `a0`, answer the real length.
    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        let a0 = c.g[A0][0];
        put64(c, REC + REC_STRLEN, a0);
        let mut n = 0u32;
        while c.bus.read8((a0 as u32).wrapping_add(n)) != 0 {
            n += 1;
        }
        c.g[V0][0] = n as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_calc_total_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_calc_total_size),
                ssx3_ee::s13::f_003b4478__generated,
            );
        }
        let a0 = c.g[A0][0];
        c.bus.write64(REC + REC_CALC_TOTAL_ARG, a0);
        c.g[V0][0] = c.bus.read64(CFG + CFG_CALC_TOTAL_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_relocate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_relocate),
                ssx3_ee::s13::f_003b4540__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        put64(c, REC + REC_RELOCATE_ARGS, a0);
        put64(c, REC + REC_RELOCATE_ARGS + 8, a1);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_clone(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_clone),
                ssx3_ee::s13::f_003b4690__generated,
            );
        }
        let a0 = c.g[A0][0];
        c.bus.write64(REC + REC_CLONE_ARG, a0);
        c.g[V0][0] = c.bus.read64(CFG + CFG_CLONE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_pixel_ptr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_pixel_ptr),
                ssx3_ee::s13::f_003b4010__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_PIXPTR_CNT);
        c.bus.write32(CFG + CFG_PIXPTR_CNT, n.wrapping_add(1));
        c.g[V0][0] = sx(0x0030_0000u32.wrapping_add(n.wrapping_mul(0x80)));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_decode_dxt(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_decode_dxt),
                ssx3_ee::s13::f_003b33b0__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]];
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(REC + REC_DECODE_ARGS + i as u32 * 8, *v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        put64(c, REC + REC_MEMCPY, a0);
        put64(c, REC + REC_MEMCPY + 8, a1);
        put64(c, REC + REC_MEMCPY + 16, a2);
        let dst = a0 as u32;
        let src = a1 as u32;
        let n = (a2 as u32 as i32).clamp(0, 0x400) as u32;
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = a0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_eac_unpack(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_eac_unpack),
                ssx3_ee::s13::f_003b47f8__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        put64(c, REC + REC_EAC, a0);
        put64(c, REC + REC_EAC + 8, a1);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_move(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_move),
                ssx3_ee::s14::f_003e6188__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        put64(c, REC + REC_MEMMOVE, a0);
        put64(c, REC + REC_MEMMOVE + 8, a1);
        put64(c, REC + REC_MEMMOVE + 16, a2);
        let dst = a0 as u32;
        let src = a1 as u32;
        let n = (a2 as u32 as i32).clamp(0, 0x400) as u32;
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = a0;
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B3BB0),
                fake_get_block_size,
                prev_cell(fake_get_block_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B39D8),
                fake_get_bpp,
                prev_cell(fake_get_bpp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4708),
                fake_is_palette_format,
                prev_cell(fake_is_palette_format),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4218),
                fake_swizzle_addr,
                prev_cell(fake_swizzle_addr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B42B0),
                fake_psmt4,
                prev_cell(fake_psmt4),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4338),
                fake_psmt8,
                prev_cell(fake_psmt8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B43C0),
                fake_psmct16,
                prev_cell(fake_psmct16),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4448),
                fake_psmct32,
                prev_cell(fake_psmct32),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_alloc_sprintf,
                prev_cell(fake_alloc_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4478),
                fake_calc_total_size,
                prev_cell(fake_calc_total_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4540),
                fake_relocate,
                prev_cell(fake_relocate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4690),
                fake_clone,
                prev_cell(fake_clone),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4010),
                fake_get_pixel_ptr,
                prev_cell(fake_get_pixel_ptr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B33B0),
                fake_decode_dxt,
                prev_cell(fake_decode_dxt),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_mem_copy,
                prev_cell(fake_mem_copy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B47F8),
                fake_eac_unpack,
                prev_cell(fake_eac_unpack),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B3A50),
                fake_pixel_size,
                prev_cell(fake_pixel_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6188),
                fake_mem_move,
                prev_cell(fake_mem_move),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x100 / 4) {
            put32(c, CFG + i * 4, 0);
        }
        for i in 0..(0x400 / 4) {
            put32(c, REC + i * 4, 0);
        }
        install_fakes();
        put32(c, GATE, MAGIC);
        r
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

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    fn put_image_header(c: &mut Cpu, at: u32, format: u32, next: u32, w: u16, h: u16, flags: u32) {
        put32(c, at, format | (next << 8));
        put16(c, at + SHP_WIDTH, w);
        put16(c, at + SHP_HEIGHT, h);
        put32(c, at + SHP_FLAGS, flags);
    }

    // --- SHP_Unpack. ---------------------------------------------------------------------------
    // Branches: null; plain (clone) with/without a tail (the tail is cleared before clone); a
    // plain block whose next pointer wraps to zero; compressed (header copy + bit-7 strip, block
    // size, alloc, 16-byte header copy, EAC_Unpack) with and without a tail; DXT1/3/5 with 4x4,
    // 5x7, wrap-around -1x0 and multi-level (2x8, four levels) sizes, source flags copied, the
    // level loop's width/height halving, and a DXT tail relink/relocate; the unpack allocator is
    // called through the 0x44c450 hook.

    pair_u64!(
        old_shp_unpack,
        new_shp_unpack,
        ssx3_ee::s13::f_003b3578__generated,
        a_shp_unpack
    );

    #[test]
    fn shp_unpack_boundary() {
        fakes::boundary(old_shp_unpack, new_shp_unpack, 56, &|c, seed| {
            let mut r = prepare(c, seed, 0x003b_3578);
            let kind = seed % 14;
            let variant = seed / 14;
            let size = [0x80u32, 0x40, 0x100, 0x60][(variant % 4) as usize];
            for i in 0..16u32 {
                put32(c, CFG + CFG_GETBLOCK_TABLE + i * 4, size);
            }
            put64(
                c,
                CFG + CFG_CALC_TOTAL_RET,
                (high_bits(&mut r, seed / 3) & 0xffff_ffff_0000_0000) | 0x20,
            );
            let block_ret = high_bits(&mut r, seed / 2) | DST as u64;
            put64(c, CFG + CFG_ALLOC_RET, block_ret);
            let clone_ret = high_bits(&mut r, seed / 5) | (DST as u64 + 0x400);
            put64(c, CFG + CFG_CLONE_RET, clone_ret);
            put32(c, 0x0044_c450, 0x0041_7828);
            put32(c, 0x0044_c454, 0x0041_7828);
            fill(c, &mut r, IMG, 0x800 / 4);
            fill(c, &mut r, DST, 0x800 / 4);
            let ptr_high = high_bits(&mut r, seed / 7);
            let shape = ptr_high | IMG as u64;
            let shape_full = match kind {
                0 => 0,
                1 => {
                    put_image_header(c, IMG, 0x05, 0, 4, 4, 0);
                    shape
                }
                2 => {
                    put_image_header(c, IMG, 0x6f, 0x40, 4, 4, 0);
                    put32(c, IMG + 0x40, 0x6f);
                    shape
                }
                3 => {
                    put_image_header(c, IMG, 0x70, 0, 0, 0, 0);
                    shape
                }
                4 => {
                    put_image_header(c, IMG, 0x85, 0, 4, 4, 0);
                    shape
                }
                5 => {
                    put_image_header(c, IMG, 0x85, 0x40, 4, 4, 0);
                    put32(c, IMG + 0x40, 0x6f);
                    shape
                }
                6 => {
                    put_image_header(c, IMG, 0x82, 0, 4, 4, 0);
                    shape
                }
                7 => {
                    put_image_header(c, IMG, 0x60, 0, 4, 4, 0);
                    shape
                }
                8 => {
                    put_image_header(c, IMG, 0x61, 0, 5, 7, 0x1000_2000);
                    shape
                }
                9 => {
                    put_image_header(c, IMG, 0x62, 0, 0xffff, 0, 0);
                    shape
                }
                10 => {
                    put_image_header(c, IMG, 0x60, 0, 2, 8, 3u32 << 28);
                    shape
                }
                11 => {
                    put_image_header(c, IMG, 0x85, 0x40, 8, 8, 0x2000);
                    put32(c, IMG + 0x40, 0x6f);
                    shape
                }
                12 => {
                    put_image_header(c, IMG, 0x60, 0x40, 4, 4, 0);
                    put32(c, IMG + 0x40, 0x6f);
                    shape
                }
                _ => {
                    put_image_header(c, IMG, 0xe9, 0, 4, 4, 0);
                    shape
                }
            };
            c.g[A0][0] = shape_full;
        });
    }

    // --- SHP_GetBlockSize (0x3b3bb0). ----------------------------------------------------------
    // Branches: "o" block, "|" block, "p" long name (strlen), "i" without the size flag, "i" with
    // size 0 (0xf0) and with a size, an uncompressed image (CalcPixelDataSize with format, width,
    // height, levels, swizzle), a compressed image with inline and at-offset RefPack data (the old
    // side runs the real `RefPack_GetSizes`; unpacked size nonzero and zero, both header forms),
    // and a tag below 0x70 that is not "i". `SHP_CalcPixelDataSize` and `strlen` are the recorded
    // fixtures of both sides.

    pair_u64!(
        old_shp_get_block_size,
        new_shp_get_block_size,
        ssx3_ee::s13::f_003b3bb0__generated,
        a_shp_get_block_size
    );

    /// The old body runs the real `RefPack_GetSizes` (0x3b4d00); the typed side walks the
    /// stream itself (`refpack_sizes`), so that internal call is not compared (its result,
    /// the size, is).
    fn block_size_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x003b_4d00 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn shp_get_block_size_boundary() {
        fakes::boundary_mapped(
            old_shp_get_block_size,
            new_shp_get_block_size,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_3bb0);
                let blk = BASE + 0x1000;
                for i in 0..0x80u32 {
                    put8(c, blk + i, (r.next_u32() >> 7) as u8);
                }
                put64(c, CFG + CFG_PIXEL_SIZE_RET, full64(&mut r));
                let stream = |c: &mut Cpu, at: u32, long: bool, unpacked: u32| {
                    put8(c, at, if long { 1 } else { 0 });
                    put8(c, at + 1, 0xfb);
                    let base = if long { at + 5 } else { at + 2 };
                    put8(c, base, (unpacked >> 16) as u8);
                    put8(c, base + 1, (unpacked >> 8) as u8);
                    put8(c, base + 2, unpacked as u8);
                    let ops: [u8; 9] = [0x03, 0x80, 0x41, 0xc3, 0xe0, 0xa1, 0x13, 0xe5, 0xfd];
                    for (i, op) in ops.iter().enumerate() {
                        put8(c, base + 3 + i as u32, *op);
                    }
                };
                match seed % 16 {
                    0 => {
                        put8(c, blk, 0x6f);
                        put32(c, blk + 4, r.next_u32());
                    }
                    1 => {
                        put8(c, blk, 0x7c);
                        put32(c, blk + 4, r.next_u32());
                    }
                    2 => {
                        put8(c, blk, 0x70);
                        for (i, b) in b"name\0".iter().enumerate() {
                            put8(c, blk + 4 + i as u32, *b);
                        }
                    }
                    3 => {
                        put8(c, blk, 0x69);
                        put16(c, blk + 6, 0xffef);
                    }
                    4 => {
                        put8(c, blk, 0x69);
                        put16(c, blk + 6, 0x0010);
                        put16(c, blk + 4, 0);
                    }
                    5 => {
                        put8(c, blk, 0x69);
                        put16(c, blk + 6, 0x0010);
                        put16(c, blk + 4, 0x1234);
                    }
                    6 | 7 => {
                        put8(c, blk, 0x20 + (seed % 5) as u8);
                        put16(c, blk + 4, (r.next_u32() & 0xffff) as u16);
                        put16(c, blk + 6, (r.next_u32() & 0xffff) as u16);
                        put32(c, blk + 0xc, r.next_u32() & !0x1000);
                    }
                    8 | 9 => {
                        put8(c, blk, 0x85);
                        put32(c, blk + 0xc, r.next_u32() & !0x1000);
                        stream(
                            c,
                            blk + 0x10,
                            seed % 2 == 1,
                            if seed % 2 == 1 { 0 } else { 0x1234 },
                        );
                    }
                    10 | 11 => {
                        put8(c, blk, 0x85);
                        put32(c, blk + 0xc, r.next_u32() | 0x1000);
                        put32(c, blk + 0x10, 0x40);
                        stream(c, blk + 0x40, seed % 2 == 1, 0x0001_0000);
                    }
                    12 => {
                        put8(c, blk, 0x01);
                        put32(c, blk + 0xc, r.next_u32() & !0x1000);
                    }
                    13 => {
                        put8(c, blk, 0x85);
                        put32(c, blk + 0xc, r.next_u32() & !0x1000);
                        stream(c, blk + 0x10, false, 0);
                    }
                    14 => {
                        put8(c, blk, 0x69);
                        put16(c, blk + 6, 0xffff);
                        put16(c, blk + 4, 0xffff);
                    }
                    _ => {
                        put8(c, blk, 0x6f);
                        put32(c, blk + 4, 0xffff_fff8);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | blk as u64;
            },
            block_size_map,
            &[],
        );
    }

    // --- SHP_PaletteFormatForBpp. --------------------------------------------------------------
    // Branches: every bpp low word 0..39 (each jump-table arm), out-of-table values, and values
    // whose high word is nonzero (the low word selects the table entry).

    pair_u64!(
        old_shp_palette_format_for_bpp,
        new_shp_palette_format_for_bpp,
        ssx3_ee::s13::f_003b38b8__generated,
        a_shp_palette_format_for_bpp
    );

    #[test]
    fn shp_palette_format_for_bpp_boundary() {
        fakes::boundary_mapped(
            old_shp_palette_format_for_bpp,
            new_shp_palette_format_for_bpp,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_38b8);
                for (i, w) in PALETTE_TABLE.iter().enumerate() {
                    put32(c, 0x0049_56f0 + 4 * i as u32, *w);
                }
                let bpp = match seed {
                    0..=39 => seed as u64,
                    40 => 0x0000_0001_0000_000f,
                    41 => 0xdead_beef_0000_0010,
                    42 => 0xffff_ffff_0000_0020,
                    43 => 0x0000_0001_0000_0020,
                    44 => 0xffff_ffff_0000_0011,
                    45 => 0x0000_0001_0000_0021,
                    46 => 0xffff_ffff_0000_0000,
                    _ => {
                        let lows = [15u32, 16, 17, 18, 24, 32, 0, 0xffff_ffff];
                        let l = lows[(seed as usize) % lows.len()];
                        high_bits(&mut r, seed) | l as u64
                    }
                };
                c.g[A0][0] = bpp;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_FindLongName. ---------------------------------------------------------------------
    // Branches: null; long name in the first block; in a later block; no long-name block to the
    // chain end; a block that is not long-name and ends the chain; nonzero pointer high word.

    pair_u64!(
        old_shp_find_long_name,
        new_shp_find_long_name,
        ssx3_ee::s13::f_003b3a10__generated,
        a_shp_find_long_name
    );

    #[test]
    fn shp_find_long_name_boundary() {
        fakes::boundary_mapped(
            old_shp_find_long_name,
            new_shp_find_long_name,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_3a10);
                let mode = seed % 5;
                let variant = seed / 5;
                fill(c, &mut r, IMG, 0x400 / 4);
                let (blocks, long_at): (u32, Option<u32>) = match mode {
                    0 => (0, None),
                    1 => (1, Some(0)),
                    2 => {
                        let b = 2 + variant % 3;
                        (b, Some(b - 1))
                    }
                    3 => (1 + variant % 3, None),
                    _ => {
                        let b = 2 + variant % 3;
                        (b, Some(variant % b))
                    }
                };
                for k in 0..blocks {
                    let next = if k + 1 < blocks { 0x40 } else { 0 };
                    let fmt = if long_at == Some(k) {
                        SHP_BLOCK_LONG_NAME
                    } else {
                        match (k + variant) % 4 {
                            0 => SHP_BLOCK_I,
                            1 => 0x6f,
                            2 => 0x7c,
                            _ => 0x05,
                        }
                    };
                    put32(c, IMG + k * 0x40, fmt | (next << 8));
                    if long_at == Some(k) {
                        put32(c, IMG + k * 0x40 + 4, 0x656d_616e);
                    }
                }
                c.g[A0][0] = if mode == 0 {
                    0
                } else {
                    high_bits(&mut r, seed) | IMG as u64
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_CalcPixelDataSize. ----------------------------------------------------------------
    // Branches: swizzled palettes (formats 0x20/0x21) with widths hitting 16..23, 8..15 and
    // other low bits; bpp 15 (stored as 16), other bpp values and high-bit bpp; non-swizzled
    // palettes and non-palette formats in the mip loop with 1..4 levels, widths/heights 0 or
    // negative clamped to 1, DXT1/3/5 rounded to 4x4, signed row rounding; format high words and
    // swizzle flags with only high bits set; the one-byte header passed to SHP_GetBpp.

    pair_u64!(
        old_shp_calc_pixel_data_size,
        new_shp_calc_pixel_data_size,
        ssx3_ee::s13::f_003b3a50__generated,
        a_shp_calc_pixel_data_size
    );

    #[test]
    fn shp_calc_pixel_data_size_boundary() {
        fakes::boundary(
            old_shp_calc_pixel_data_size,
            new_shp_calc_pixel_data_size,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_3a50);
                let block = seed / 8;
                let v = (seed % 8) as usize;
                let bpps = [15u64, 16, 32, 4, 8, 0, 0xffff_ffff, 0x1_0000_000f];
                let (format, width, height, max_level, swiz, bpp): (u64, u32, u32, u64, u64, u64) =
                    match block {
                        0 => (
                            0x20,
                            0x100 + [16u32, 23, 8, 15, 0, 7, 24, 31][v],
                            4,
                            0,
                            if v == 7 { 0x1_0000_0000 } else { 1 },
                            bpps[v],
                        ),
                        1 => (
                            0x21,
                            [
                                0x7fff_ffffu32,
                                0xffff_fff8,
                                0x110,
                                0x117,
                                0x108,
                                0x10f,
                                0x1234_5670,
                                0xffff_ffff,
                            ][v],
                            4,
                            0,
                            1,
                            bpps[(v + 3) % 8],
                        ),
                        2 => (
                            0x20,
                            [4u32, 0, 0xffff_ffff, 1, 8, 16, 3, 7][v],
                            [4u32, 4, 4, 2, 0, 1, 5, 3][v],
                            (v % 4) as u64,
                            0,
                            bpps[v],
                        ),
                        3 => (
                            0x21,
                            [5u32, 9, 0, 2, 17, 33, 0x8000_0000, 1][v],
                            [5u32, 1, 3, 0, 7, 2, 4, 6][v],
                            ((v + 1) % 4) as u64,
                            0,
                            bpps[(v + 5) % 8],
                        ),
                        4 => (
                            [0x60u64, 0x61, 0x62, 0x60, 0x61, 0x62, 0x60, 0x61][v],
                            [1u32, 2, 3, 4, 5, 0, 0xffff_ffff, 8][v],
                            [1u32, 0, 5, 4, 3, 7, 2, 0xffff_ffff][v],
                            (v % 4) as u64,
                            (v % 2) as u64,
                            bpps[(v + 2) % 8],
                        ),
                        5 => (
                            [0x05u64, 0x22, 0x7d, 0x00, 0x40, 0x70, 0x69, 0x22][v],
                            [1u32, 2, 3, 4, 5, 6, 7, 8][v],
                            [8u32, 7, 6, 5, 4, 3, 2, 1][v],
                            ((v + 2) % 4) as u64,
                            (v % 2) as u64,
                            bpps[(v + 1) % 8],
                        ),
                        6 => (
                            high_bits(&mut r, seed)
                                | [0x20u64, 0x21, 0x60, 0x61, 0x62, 0x05, 0x22, 0x70][v],
                            [0x110u32, 0x10f, 4, 5, 7, 8, 0, 3][v],
                            [4u32, 3, 2, 7, 1, 5, 6, 0][v],
                            (v % 3) as u64,
                            if v % 2 == 0 { 0x1_0000_0000 } else { 0 },
                            bpps[(v + 4) % 8],
                        ),
                        _ => {
                            let fmt = high_bits(&mut r, seed / 3)
                                | [0x20u64, 0x05, 0x60, 0x22, 0x21, 0x61, 0x70, 0x62][v];
                            let w = r.next_u32() % 33;
                            let h = r.next_u32() % 17;
                            (
                                fmt,
                                w,
                                h,
                                (v % 4) as u64,
                                if v % 3 == 0 { 0 } else { 0x1_0000_0000 },
                                high_bits(&mut r, seed / 5) | bpps[v],
                            )
                        }
                    };
                put64(c, CFG + CFG_GETBPP, bpp);
                c.g[A0][0] = format;
                c.g[A1][0] = width as u64;
                c.g[A2][0] = height as u64;
                c.g[A3][0] = max_level;
                c.g[T0][0] = swiz;
            },
        );
    }

    // --- SHP_FindInfoData. ---------------------------------------------------------------------
    // Branches: null; the root itself an "i" block with data flag set/clear; an "i" block later
    // in the chain with data flag set/clear; no "i" block to the chain end; nonzero pointer high
    // word.

    pair_u64!(
        old_shp_find_info_data,
        new_shp_find_info_data,
        ssx3_ee::s13::f_003b3d40__generated,
        a_shp_find_info_data
    );

    #[test]
    fn shp_find_info_data_boundary() {
        fakes::boundary_mapped(
            old_shp_find_info_data,
            new_shp_find_info_data,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_3d40);
                let mode = seed % 5;
                let variant = seed / 5;
                fill(c, &mut r, IMG, 0x400 / 4);
                let (blocks, info_at): (u32, Option<u32>) = match mode {
                    0 => (0, None),
                    1 => (1, Some(0)),
                    2 => {
                        let b = 2 + variant % 3;
                        (b, Some(b - 1))
                    }
                    3 => (1 + variant % 3, None),
                    _ => {
                        let b = 2 + variant % 3;
                        (b, Some(variant % b))
                    }
                };
                for k in 0..blocks {
                    let next = if k + 1 < blocks { 0x40 } else { 0 };
                    let fmt = if info_at == Some(k) {
                        SHP_BLOCK_I
                    } else {
                        match (k + variant) % 4 {
                            0 => 0x05,
                            1 => 0x6f,
                            2 => 0x70,
                            _ => 0x7c,
                        }
                    };
                    put32(c, IMG + k * 0x40, fmt | (next << 8));
                    if info_at == Some(k) {
                        let data = ((variant + k) % 2) == 0;
                        let flags = (if data { 0x10u16 } else { 0 }) | 0x2;
                        put16(c, IMG + k * 0x40 + SHP_HEIGHT, flags);
                    }
                }
                c.g[A0][0] = if mode == 0 {
                    0
                } else {
                    high_bits(&mut r, seed) | IMG as u64
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_GetPixelPtr. ----------------------------------------------------------------------
    // Branches: data-at-offset flag; DXT1/plain/palette(0x20/0x21)/0x22 formats; bpp 15/16/32/4
    // and high-bit values; width/height 4,5,2,1,0,-1 and 0x8000; levels 0..3 and -1; swizzled
    // palettes (entry swap 8..23, 32/16-bit entry stepping, no level offset), swizzled
    // non-palettes (SHP_SwizzleAddr call with full x/y and bit depth), linear rows; DXT1
    // coordinate truncation for positive/negative x/y; pointer high words.

    pair_u64!(
        old_shp_get_pixel_ptr,
        new_shp_get_pixel_ptr,
        ssx3_ee::s13::f_003b4010__generated,
        a_shp_get_pixel_ptr
    );

    #[test]
    fn shp_get_pixel_ptr_boundary() {
        fakes::boundary(
            old_shp_get_pixel_ptr,
            new_shp_get_pixel_ptr,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_4010);
                let fmt = [0x60u32, 0x20, 0x21, 0x22, 0x05, 0x61, 0x62, 0x6f][(seed % 8) as usize];
                let flags = (if (seed / 8) % 2 == 1 { 0x1000u32 } else { 0 })
                    | (if (seed / 16) % 2 == 1 { 0x2000u32 } else { 0 })
                    | (if (seed / 64) % 2 == 1 {
                        0x8000_0000u32
                    } else {
                        0
                    });
                let w = [4u16, 5, 2, 1, 0, 0xffff, 8, 0x8000][((seed / 4) % 8) as usize];
                let h = [4u16, 3, 7, 0, 0xffff, 1, 8, 0x8000][((seed / 28) % 8) as usize];
                fill(c, &mut r, IMG, 0x40 / 4);
                put8(c, IMG, fmt as u8);
                put16(c, IMG + SHP_WIDTH, w);
                put16(c, IMG + SHP_HEIGHT, h);
                put32(c, IMG + SHP_FLAGS, flags);
                if flags & SHP_FLAG_DATA_AT_OFFSET != 0 {
                    put32(c, IMG + SHP_DATA, 0x20 + ((seed / 7) % 4) * 4);
                }
                let bpp = [
                    15u64,
                    16,
                    32,
                    4,
                    8,
                    0,
                    0xffff_ffff,
                    0x1_0000_000f,
                    0xdead_beef_0000_0010,
                ][((seed / 9) % 9) as usize];
                put64(c, CFG + CFG_GETBPP, bpp);
                let level = [0u64, 1, 2, 3, 0xffff_ffff_ffff_ffff][((seed / 11) % 5) as usize];
                const XS: [u32; 16] = [
                    0,
                    1,
                    7,
                    8,
                    15,
                    16,
                    23,
                    24,
                    31,
                    42,
                    64,
                    127,
                    0xffff_ffff,
                    0xffff_fff8,
                    0x8000_0000,
                    5,
                ];
                let xl = XS[((seed / 3) % 16) as usize];
                let yl = XS[((seed / 13) % 16) as usize];
                let x_full = high_bits(&mut r, seed) | xl as u64;
                let y_full = high_bits(&mut r, seed / 2) | yl as u64;
                c.g[A0][0] = high_bits(&mut r, seed / 4) | IMG as u64;
                c.g[A1][0] = x_full;
                c.g[A2][0] = y_full;
                c.g[A3][0] = level;
            },
        );
    }

    // --- SHP_SwizzleAddr. ----------------------------------------------------------------------
    // Branches: every bpp low word 0..39 (all jump-table arms and zero-return cases), out-of-table
    // depths, and high-word bpp values; the PSMT4/8/16/32 helpers called with the original
    // x/y/w lanes and x in a3; whole 64-bit callee return preserved.

    pair_u64!(
        old_shp_swizzle_addr,
        new_shp_swizzle_addr,
        ssx3_ee::s13::f_003b4218__generated,
        a_shp_swizzle_addr
    );

    #[test]
    fn shp_swizzle_addr_boundary() {
        fakes::boundary(
            old_shp_swizzle_addr,
            new_shp_swizzle_addr,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_4218);
                for (i, w) in SWIZZLE_TABLE.iter().enumerate() {
                    put32(c, 0x0049_5740 + 4 * i as u32, *w);
                }
                let bpp_low = if seed < 40 {
                    seed
                } else {
                    match (seed - 40) % 8 {
                        0 => 4,
                        1 => 8,
                        2 => 15,
                        3 => 16,
                        4 => 32,
                        5 => 3,
                        6 => 0xffff_fffe,
                        _ => 0x8000_0004,
                    }
                };
                let bpp_full = high_bits(&mut r, seed) | bpp_low as u64;
                let x_full = high_bits(&mut r, seed / 2) | r.next_u32() as u64;
                let y_full = high_bits(&mut r, seed / 3) | r.next_u32() as u64;
                let w_full = high_bits(&mut r, seed / 5) | r.next_u32() as u64;
                c.g[A0][0] = x_full;
                c.g[A1][0] = y_full;
                c.g[A2][0] = w_full;
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = bpp_full;
            },
        );
    }

    // --- SHP_CalcTotalSize. --------------------------------------------------------------------
    // Branches: null; a chain of 1..4 blocks; first and later blocks 16-byte aligned or offset;
    // sizes zero/positive/negative including a zero first size; palette and non-palette
    // alignment; high bits on the first block pointer.

    pair_u64!(
        old_shp_calc_total_size,
        new_shp_calc_total_size,
        ssx3_ee::s13::f_003b4478__generated,
        a_shp_calc_total_size
    );

    #[test]
    fn shp_calc_total_size_boundary() {
        fakes::boundary(
            old_shp_calc_total_size,
            new_shp_calc_total_size,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_4478);
                let sizes = [0u32, 0x10, 0x18, 0x20, 0x40, 0xffff_fff0, 0x8];
                for i in 0..16u32 {
                    put32(
                        c,
                        CFG + CFG_GETBLOCK_TABLE + i * 4,
                        sizes[((seed / 5 + i) % 7) as usize],
                    );
                }
                if seed % 6 == 0 {
                    c.g[A0][0] = 0;
                    return;
                }
                let off = [0u32, 4, 8, 12][((seed / 2) % 4) as usize];
                let blocks = 1 + (seed / 6) % 4;
                let base = IMG + off;
                fill(c, &mut r, IMG, 0x200 / 4);
                for k in 0..blocks {
                    let pal = ((seed >> (k + 1)) & 1) != 0;
                    let fmt = if pal {
                        if k % 2 == 0 {
                            0x20
                        } else {
                            0x21
                        }
                    } else {
                        match (seed + k) % 4 {
                            0 => 0x6f,
                            1 => 0x69,
                            2 => 0x05,
                            _ => 0x7c,
                        }
                    };
                    let next = if k + 1 < blocks { 0x40 } else { 0 };
                    put32(c, base + k * 0x40, fmt | (next << 8));
                }
                c.g[A0][0] = high_bits(&mut r, seed) | base as u64;
            },
        );
    }

    // --- SHP_Relocate. -------------------------------------------------------------------------
    // Branches: null source; chains of 1..4 blocks at aligned/unaligned source and dest pointers;
    // palette and non-palette alignment; zero, short, 20-, 21- and larger block sizes (no copy
    // vs EA_MemMove); "i" blocks below/at the 21-byte text threshold and non-"i" blocks after
    // the copy; sprintf with signed widths 1, -1, 0x7fff and 0x8000; previous-block relinking;
    // high bits on the first source and destination pointers. The 16-byte header and copy args
    // are journaled by the fakes.

    pair_void!(
        old_shp_relocate,
        new_shp_relocate,
        ssx3_ee::s13::f_003b4540__generated,
        a_shp_relocate
    );

    #[test]
    fn shp_relocate_boundary() {
        fakes::boundary(old_shp_relocate, new_shp_relocate, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x003b_4540);
            let sizes = [0x14u32, 0x15, 0x20, 0, 0x10, 0x18];
            for i in 0..16u32 {
                put32(
                    c,
                    CFG + CFG_GETBLOCK_TABLE + i * 4,
                    sizes[((seed + i * 3) % 6) as usize],
                );
            }
            fill(c, &mut r, IMG, 0x2000 / 4);
            fill(c, &mut r, DST, 0x2000 / 4);
            let dst_off = [0u32, 4, 8, 12][((seed / 3) % 4) as usize];
            let dst_full = high_bits(&mut r, seed) | (DST + dst_off) as u64;
            c.g[A0][0] = dst_full;
            if seed % 6 == 0 {
                c.g[A1][0] = 0;
                return;
            }
            let src_off = [0u32, 4, 8, 12][((seed / 2) % 4) as usize];
            let blocks = 1 + (seed / 6) % 4;
            let base = IMG + src_off;
            for k in 0..blocks {
                let fmt = match (seed + k) % 5 {
                    0 => 0x69u32,
                    1 => 0x6f,
                    2 => 0x20,
                    3 => 0x21,
                    _ => 0x05,
                };
                let next = if k + 1 < blocks { 0x40 } else { 0 };
                put32(c, base + k * 0x40, fmt | (next << 8));
                if fmt == SHP_BLOCK_I {
                    let widths = [1u16, 0x7fffu16, 0xffffu16, 0x8000u16];
                    put16(
                        c,
                        base + k * 0x40 + SHP_WIDTH,
                        widths[((seed / 4 + k) % 4) as usize],
                    );
                } else {
                    put16(c, base + k * 0x40 + SHP_WIDTH, ((seed + k) & 0xffff) as u16);
                }
            }
            c.g[A1][0] = high_bits(&mut r, seed / 2) | base as u64;
        });
    }
}
