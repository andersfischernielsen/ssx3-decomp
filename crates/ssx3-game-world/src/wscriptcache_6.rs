//! `wscriptcache_6` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-6`): the SHP image header layout, the DXT alpha decode/scan
//! helpers and the DXT image decoder from `src/ealib/seg_2AEDC0.cpp`.
//!
//! The SHP image headers stay in guest RAM at their real layouts, reached through the named
//! offsets below. Calls into code that is still register-level go through `call_full` by
//! address with whole 64-bit argument lanes (same-list calls included), so the call logs match
//! the generated twins'. The DXT alpha jump table (`0x0049_56c0`) is internal control flow and
//! becomes a direct palette lookup in the typed body; the fixture still loads the table through
//! `elf_image` so the old twin reaches the same stores.
//!
//! `SHP_Create` (0x003b2a68) formats its allocation name (`"SHP%dx%dx%d"`) with the owned
//! `ssx3_game_sys::printf::sprintf_guest_format` core and lends that buffer (at least `0x10`
//! bytes, the size the old frame had) to the one allocator-hook call; the extra2 slot is a plain
//! argument.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, the event back-edge checks in the loops
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due), and
//! the incidental final `v0` of the void bodies (`SHP_InitHeader`, `SHP_DecodeDXTAlphaBlock`,
//! `SHP_DecodeDXT`). No float arithmetic is involved. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SHP_CALC_IMAGE_SIZE: u32 = 0x003b_2558;
const SHP_PALETTE_ENTRIES_FOR_BPP: u32 = 0x003b_2688;
const SHP_DECODE_DXT_ALPHA_BLOCK: u32 = 0x003b_2b90;
const SHP_DECODE_DXT_COLOR_BLOCK: u32 = 0x003b_2e78;
const SHP_DXT_ALPHA_IS_OPAQUE: u32 = 0x003b_3308;
const SHP_PALETTE_FORMAT_FOR_BPP: u32 = 0x003b_38b8;
const SHP_FORMAT_FROM_BPP: u32 = 0x003b_3da8;
const EA_MEM_SET: u32 = 0x003e_6448;
const SHP_CALC_ALLOC_SIZE: u32 = 0x003b_26b8;
/// `D_0044C454`: the SHP allocator hook slot, and the `"SHP%dx%dx%d"` allocation-name format.
const SHP_ALLOC_HOOK_SLOT: u32 = 0x0044_c454;
const SHP_NAME_FORMAT: u32 = 0x0049_56b0;
/// The old frame's name buffer size, passed to the hook as the alignment word.
const SHP_NAME_BYTES: u32 = 0x10;

// --- SHP header layout and constants. ---------------------------------------------------------

/// `SHAPE::type` / block tag byte (first word: type byte, next-block offset in bits 8..31).
const SHP_TYPE: u32 = 0x00;
/// `SHAPE::width` (16-bit).
const SHP_WIDTH: u32 = 0x04;
/// `SHAPE::height` (16-bit).
const SHP_HEIGHT: u32 = 0x06;
/// `SHAPE::flags` (low 28 bits kept, mipmap levels in bits 28..31, bit 12 data-at-offset).
const SHP_FLAGS: u32 = 0x0c;
/// Offset of the palette/info data field.
const SHP_DATA_FIELD: u32 = 0x10;
/// Size of a block header.
const SHP_HEADER_SIZE: u32 = 0x10;
/// `SHAPE_FLAG_DATA_AT_OFFSET` in the flags word.
const SHP_FLAG_DATA_AT_OFFSET: u32 = 0x1000;
/// Bits of the flags word kept across the header write.
const SHP_FLAGS_KEEP_MASK: u32 = 0x0fff_ffff;
/// Shift of the mipmap level field in the flags word.
const SHP_LEVELS_SHIFT: u32 = 28;
/// Comment block tag (`'o'`).
const SHP_BLOCK_COMMENT: u8 = 0x6f;
/// Comment block size word (offset 4).
const SHP_COMMENT_SIZE: u32 = 0x04;
/// Metal-bin/info block tag (`'i'`).
const SHP_BLOCK_INFO: u8 = 0x69;
/// Metal-bin/info tag word at `+0x10` (`"SSU"`).
const SHP_INFO_TAG: u32 = 0x0045_5355;
/// Metal-bin/info height word at `+0x06`.
const SHP_INFO_HEIGHT: u16 = 0x10;
/// Default pixel depth when the format argument is zero.
const SHP_DEFAULT_BPP: u64 = 0x20;

// --- DXT decode constants. --------------------------------------------------------------------

/// Mode with explicit 4-bit alpha (DXT3).
const DXT_MODE_EXPLICIT_ALPHA: u64 = 3;
/// Mode with interpolated alpha (DXT5).
const DXT_MODE_INTERPOLATED_ALPHA: u64 = 5;
/// 16-byte DXT3/5 block.
const DXT_BLOCK_BYTES_16: u32 = 0x10;
/// 8-byte DXT1 block.
const DXT_BLOCK_BYTES_8: u32 = 0x08;
/// Colour half offset in a DXT3/5 block.
const DXT_COLOR_HALF_OFFSET: u32 = 0x08;
/// Output advance per DXT block column (4 pixels, 8 bytes each).
const DXT_BLOCK_ADVANCE: u32 = 0x20;
/// Output row-skip factor (the other three pixel rows of a block row).
const DXT_ROW_SKIP_FACTOR: u32 = 0x18;
/// DXT blocks cover 4x4 pixels.
const DXT_BLOCK_SIDE: u32 = 4;
/// Alpha byte offset in a 32-bit output pixel.
const DXT_ALPHA_BYTE_OFFSET: u32 = 3;
/// Alpha byte stride between pixels in a row (32-bit pixels).
const DXT_ALPHA_PIXEL_ADVANCE: u32 = 4;
/// Bytes in one decoded DXT alpha row (4 pixels * 4 bytes).
const DXT_ALPHA_ROW_BYTES: u32 = 0x10;
/// Bytes in one decoded explicit-alpha row (4 pixels * 8 bytes).
const DXT_EXPLICIT_ROW_BYTES: u32 = 0x20;
/// Blocks in one DXT alpha scan step (one block = 0x20 bytes in the input buffer).
const DXT_OPAQUE_BLOCK: u32 = 0x20;
/// Fully opaque explicit-alpha word (`0x00000000ffffffff`).
const DXT_OPAQUE_WORD: u64 = 0x0000_0000_ffff_ffff;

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

/// Run `f` with a scratch stack buffer of `size` bytes below `sp` and restore `sp` afterwards.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Link the block at `block` to the next block `offset` bytes later: its first word keeps the
/// low tag byte and gets the offset in bits 8..31 (32-bit store).
fn link_block(c: &mut Cpu, block: u32, offset: u64) {
    let link = c.lbu(block) | sx((offset as u32) << 8);
    c.sw(block, link);
}

/// Signed `/ 8` of a 32-bit product with truncation toward zero, as the original's
/// `sx((biased as i32) >> 3)` computes it.
fn div_by_8_trunc(value: u32) -> u64 {
    let value_sx = sx(value);
    let biased = if (-1i64) < (value_sx as i64) {
        value_sx
    } else {
        sx(value.wrapping_add(7))
    };
    sx(((biased as u32 as i32) >> 3) as u32)
}

// --- SHP_InitHeader (0x3b27c8, SHAPE_createat). ------------------------------------------------

/// `void SHP_InitHeader(SHPHeader* shp, int w, int h, int bpp, int clutBpp, int maxLevel,
/// int extra1, int extra2)` (0x3b27c8): lay out the image header, the aligned palette block
/// (either `0xff`-filled bytes for clut < 32 or a grey ramp), and the optional comment (`'o'`)
/// and metal-bin (`'i'`) blocks in the caller's buffer, linking each block to the next.
/// `extra2` is read back sign-extended from its 32-bit slot as the original does.
pub fn shp_init_header(
    c: &mut Cpu,
    hdr: u64,
    width: u64,
    height: u64,
    fmt: u64,
    clut_bpp: u64,
    max_level: u64,
    extra1: u64,
    extra2: u64,
) -> R<()> {
    let hdr32 = hdr as u32;
    let bpp = if fmt != 0 { fmt } else { SHP_DEFAULT_BPP };
    let shape_type = call_full(c, SHP_FORMAT_FROM_BPP, [bpp, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        EA_MEM_SET,
        [hdr, 0, SHP_HEADER_SIZE as u64, 0, 0, 0, 0, 0],
    )?;
    let mut flags = rd32(c, hdr32.wrapping_add(SHP_FLAGS)) & SHP_FLAGS_KEEP_MASK;
    flags |= (max_level as u32) << SHP_LEVELS_SHIFT;
    c.sb(hdr32.wrapping_add(SHP_TYPE), shape_type);
    c.sh(hdr32.wrapping_add(SHP_WIDTH), width);
    c.sh(hdr32.wrapping_add(SHP_HEIGHT), height);
    c.sw(hdr32.wrapping_add(SHP_FLAGS), flags as u64);

    let image_size = call_full(
        c,
        SHP_CALC_IMAGE_SIZE,
        [width, height, bpp, max_level, 0, 0, 0, 0],
    )?;
    let image_end = sx((image_size as u32).wrapping_add(SHP_HEADER_SIZE));
    let mut cursor = sx((hdr as u32).wrapping_add(image_end as u32));
    let mut last = hdr;

    if (bpp as i64) < 9 && clut_bpp != 0 {
        let entries = call_full(c, SHP_PALETTE_ENTRIES_FOR_BPP, [bpp, 0, 0, 0, 0, 0, 0, 0])?;
        let palette_format = call_full(
            c,
            SHP_PALETTE_FORMAT_FOR_BPP,
            [clut_bpp, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let bits = if (clut_bpp ^ 0xf) != 0 {
            clut_bpp
        } else {
            0x10
        };
        let diff = (cursor as u32).wrapping_sub(last as u32);
        let aligned = sx(diff.wrapping_add(0xf)) & !0xf;
        let palette_base = sx((last as u32).wrapping_add(aligned as u32));
        let link = c.lbu(last as u32) | sx((aligned as u32) << 8);
        c.sw(last as u32, link);
        cursor = palette_base;
        call_full(
            c,
            EA_MEM_SET,
            [cursor, 0, SHP_HEADER_SIZE as u64, 0, 0, 0, 0, 0],
        )?;
        c.sb(cursor as u32, palette_format);
        c.sh(cursor as u32 + SHP_HEIGHT, 1);
        c.sh(cursor as u32 + SHP_WIDTH, entries);

        let pal_flags = rd32(c, cursor as u32 + SHP_FLAGS) & SHP_FLAG_DATA_AT_OFFSET;
        let data = if pal_flags == 0 {
            sx((cursor as u32).wrapping_add(SHP_DATA_FIELD))
        } else {
            let off = rd32(c, cursor as u32 + SHP_DATA_FIELD);
            sx((cursor as u32).wrapping_add(off))
        };
        let product = (entries as u32).wrapping_mul(bits as u32);

        if (clut_bpp as i64) < 32 {
            let size = div_by_8_trunc(product);
            call_full(c, EA_MEM_SET, [data, u64::MAX, size, 0, 0, 0, 0, 0])?;
        } else if (entries as i64) > 0 {
            let mut data = data as u32;
            let mut count: u64 = 0;
            loop {
                c.sb(data.wrapping_add(2), count);
                c.sb(data.wrapping_add(1), count);
                c.sb(data, count);
                c.sb(data.wrapping_add(3), 0xff);
                count = sx((count as u32).wrapping_add(1));
                let more = (count as i64) < (entries as i64);
                data = data.wrapping_add(4);
                if !more {
                    break;
                }
            }
        }

        last = cursor;
        let bytes = div_by_8_trunc(product);
        let advance = sx((bytes as u32).wrapping_add(SHP_HEADER_SIZE));
        cursor = sx((cursor as u32).wrapping_add(advance as u32));
    }

    let offset = sx((cursor as u32).wrapping_sub(last as u32));
    if extra1 != 0 {
        link_block(c, last as u32, offset);
        let size = sx((extra1 as u32).wrapping_add(8));
        call_full(c, EA_MEM_SET, [cursor, 0, size, 0, 0, 0, 0, 0])?;
        last = cursor;
        c.sw(cursor as u32 + SHP_COMMENT_SIZE, extra1);
        c.sb(cursor as u32 + SHP_TYPE, SHP_BLOCK_COMMENT as u64);
        cursor = sx((cursor as u32).wrapping_add(size as u32));
    }

    let extra2_value = sx(extra2 as u32);
    if extra2_value != 0 {
        let offset2 = sx((cursor as u32).wrapping_sub(last as u32));
        let size = sx((extra2_value as u32).wrapping_add(SHP_HEADER_SIZE));
        link_block(c, last as u32, offset2);
        call_full(c, EA_MEM_SET, [cursor, 0, size, 0, 0, 0, 0, 0])?;
        c.sw(cursor as u32 + SHP_DATA_FIELD, SHP_INFO_TAG as u64);
        c.sb(cursor as u32 + SHP_TYPE, SHP_BLOCK_INFO as u64);
        c.sh(cursor as u32 + SHP_HEIGHT, SHP_INFO_HEIGHT as u64);
    }
    Ok(())
}

// --- SHP_Create (0x3b2a68). -------------------------------------------------------------------

/// `SHAPE* SHP_Create(width, height, fmt, clut_bpp, max_level, alloc_flags, extra1, extra2)`
/// (0x3b2a68): size the image (`SHP_CalcAllocSize`), allocate that many bytes through the hook at
/// `D_0044C454` under the name `"SHP<width>x<height>x<fmt>"` (alignment 0x10, the incoming `t1`
/// as flags) and initialise the header (`SHP_InitHeader`). Null when the size is 0 or the
/// allocation fails; else the whole 64-bit allocation result.
pub fn shp_create(
    c: &mut Cpu,
    width: u64,
    height: u64,
    fmt: u64,
    clut_bpp: u64,
    max_level: u64,
    alloc_flags: u64,
    extra1: u64,
    extra2: u64,
) -> R<u64> {
    let size = call_full(
        c,
        SHP_CALC_ALLOC_SIZE,
        [width, height, fmt, clut_bpp, max_level, extra1, extra2, 0],
    )?;
    if size == 0 {
        return Ok(0);
    }
    let name = sprintf_guest_format(
        c,
        SHP_NAME_FORMAT,
        &[Arg::Int(width), Arg::Int(height), Arg::Int(fmt)],
    );
    let bytes = ((name.len() as u32 + 1).max(SHP_NAME_BYTES) + 7) & !7;
    let hook = c.lw(SHP_ALLOC_HOOK_SLOT) as u32;
    let block = with_frame(c, bytes, |c, buf| {
        for (i, b) in name.iter().enumerate() {
            c.sb(buf.wrapping_add(i as u32), *b as u64);
        }
        c.sb(buf.wrapping_add(name.len() as u32), 0);
        call_full(
            c,
            hook,
            [
                sx(buf),
                size,
                0,
                SHP_NAME_BYTES as u64,
                alloc_flags,
                0,
                0,
                0,
            ],
        )
    })?;
    if block == 0 {
        return Ok(0);
    }
    shp_init_header(
        c, block, width, height, fmt, clut_bpp, max_level, extra1, extra2,
    )?;
    Ok(block)
}

// --- SHP_DecodeDXTAlphaBlock (0x3b2b90). ------------------------------------------------------

/// `void SHP_DecodeDXTAlphaBlock(u64* dst, int pitch, const u8* src, int mode)` (0x3b2b90):
/// decode one 4x4 DXT block's alpha into the top byte of its destination pixels. Mode 3
/// (DXT3) widens two 4-bit alphas per source byte into 64-bit pixels 8 bytes apart (rewriting
/// the low 24 colour bits through the word, with the alpha byte sign-extended into the upper
/// 32 bits as the original `sd` does); other modes (DXT5) build the 8-entry palette from the
/// two endpoint bytes (sevenths when alpha0 > alpha1, else fifths plus 0/0xff) and write one
/// alpha byte per 32-bit pixel through the index bits of the two 24-bit halves.
pub fn shp_decode_dxt_alpha_block(c: &mut Cpu, dst: u32, pitch: u32, src: u32, mode: u64) {
    if mode == DXT_MODE_EXPLICIT_ALPHA {
        let mut dst = dst;
        let mut src = src;
        for _row in 0..DXT_BLOCK_SIDE {
            for _pair in 0..2 {
                let alphas = c.lbu(src) as u32;
                src = src.wrapping_add(1);
                let lo = alphas & 0x0f;
                let lo_byte = lo | (lo << 4);
                let word = sx(lo_byte << 24);
                let kept = c.ld(dst) & 0x00ff_ffff;
                c.sd(dst, kept | word);
                dst = dst.wrapping_add(8);

                let hi = alphas & 0xf0;
                let hi_byte = hi | (hi >> 4);
                let word = sx(hi_byte << 24);
                let kept = c.ld(dst) & 0x00ff_ffff;
                c.sd(dst, kept | word);
                dst = dst.wrapping_add(8);
            }
            dst = dst.wrapping_add(pitch).wrapping_sub(DXT_EXPLICIT_ROW_BYTES);
        }
        return;
    }

    let mut src = src;
    let alpha0 = c.lbu(src) as u32;
    src = src.wrapping_add(1);
    let alpha1 = c.lbu(src) as u32;
    src = src.wrapping_add(1);
    let mut palette = [0u8; 8];
    palette[0] = alpha0 as u8;
    palette[1] = alpha1 as u8;
    if alpha0 > alpha1 {
        palette[2] = ((6 * alpha0 + alpha1 + 3) / 7) as u8;
        palette[3] = ((5 * alpha0 + 2 * alpha1 + 3) / 7) as u8;
        palette[4] = ((4 * alpha0 + 3 * alpha1 + 3) / 7) as u8;
        palette[5] = ((3 * alpha0 + 4 * alpha1 + 3) / 7) as u8;
        palette[6] = ((2 * alpha0 + 5 * alpha1 + 3) / 7) as u8;
        palette[7] = ((alpha0 + 6 * alpha1 + 3) / 7) as u8;
    } else {
        palette[2] = ((4 * alpha0 + alpha1 + 2) / 5) as u8;
        palette[3] = ((3 * alpha0 + 2 * alpha1 + 2) / 5) as u8;
        palette[4] = ((2 * alpha0 + 3 * alpha1 + 2) / 5) as u8;
        palette[5] = ((alpha0 + 4 * alpha1 + 2) / 5) as u8;
        palette[6] = 0;
        palette[7] = 0xff;
    }

    let row_step = pitch.wrapping_sub(DXT_ALPHA_ROW_BYTES);
    let mut alpha_dst = dst.wrapping_add(DXT_ALPHA_BYTE_OFFSET);
    let mut idx_ptr = src;
    let mut bits = c.ld(idx_ptr);
    for half in 0..2u32 {
        idx_ptr = idx_ptr.wrapping_add(3);
        for _row in 0..2 {
            for _col in 0..DXT_BLOCK_SIDE {
                let idx = (bits & 7) as usize;
                bits >>= 3;
                c.sb(alpha_dst, palette[idx] as u64);
                alpha_dst = alpha_dst.wrapping_add(DXT_ALPHA_PIXEL_ADVANCE);
            }
            alpha_dst = alpha_dst.wrapping_add(row_step);
        }
        if half == 0 {
            bits = c.ld(idx_ptr);
        }
    }
}

// --- SHP_DXTAlphaIsOpaque (0x3b3308). ---------------------------------------------------------

/// `int SHP_DXTAlphaIsOpaque(const void* blocks, int size, int mode)` (0x3b3308): returns 1
/// when some of the `size / 16` blocks (32 bytes apart) is not fully opaque. Mode 3 (DXT3)
/// blocks are opaque only when both first doublewords are `0x00000000ffffffff`; any other
/// mode checks the first halfword against `0xffff`. Sizes and the mode are compared whole as
/// 64-bit registers; `size / 16` truncates the signed 32-bit word as the original does.
pub fn shp_dxt_alpha_is_opaque(c: &mut Cpu, blocks: u32, size: u64, mode: u64) -> u32 {
    let biased = if (-1i64) < (size as i64) {
        size
    } else {
        sx((size as u32).wrapping_add(0xf))
    };
    let n = ((biased as u32 as i32) >> 4) as i64;
    if n <= 0 {
        return 0;
    }
    let mut blocks = blocks;
    if mode == DXT_MODE_EXPLICIT_ALPHA {
        let mut count = 0u32;
        loop {
            let first = c.ld(blocks);
            blocks = blocks.wrapping_add(8);
            if first != DXT_OPAQUE_WORD {
                return 1;
            }
            let second = c.ld(blocks);
            blocks = blocks.wrapping_add(DXT_OPAQUE_BLOCK - 8);
            count = count.wrapping_add(1);
            if second != first {
                return 1;
            }
            if !((sx(count) as i64) < n) {
                return 0;
            }
        }
    } else {
        let mut count = 0u32;
        loop {
            let word = c.lhu(blocks);
            count = count.wrapping_add(1);
            if word != 0xffff {
                return 1;
            }
            let more = (sx(count) as i64) < n;
            blocks = blocks.wrapping_add(DXT_OPAQUE_BLOCK);
            if !more {
                return 0;
            }
        }
    }
}

// --- SHP_DecodeDXT (0x3b33b0). ----------------------------------------------------------------

/// `void SHP_DecodeDXT(const u8* blocks, u64* out, int w, int h, int mode)` (0x3b33b0): decode
/// a DXT image block by block. Modes 3 and 5 use 16-byte blocks (alpha, then colour); when
/// `SHP_DXTAlphaIsOpaque` says every block is opaque only the colour halves are decoded. Other
/// modes are DXT1 with 8-byte blocks. Width and height are whole 64-bit registers for the
/// loop bounds; the pixel product passed to the opaque scan is the sign-extended low 32-bit
/// signed product.
pub fn shp_decode_dxt(
    c: &mut Cpu,
    blocks: u64,
    out: u64,
    width: u64,
    height: u64,
    mode: u64,
) -> R<()> {
    let total = sx((width as u32 as i32).wrapping_mul(height as u32 as i32) as u32);
    let paired = mode == DXT_MODE_EXPLICIT_ALPHA || mode == DXT_MODE_INTERPOLATED_ALPHA;
    let rows_alpha = if paired {
        call_full(
            c,
            SHP_DXT_ALPHA_IS_OPAQUE,
            [blocks, total, mode, 0, 0, 0, 0, 0],
        )? != 0
    } else {
        false
    };
    let block_bytes = if paired {
        DXT_BLOCK_BYTES_16
    } else {
        DXT_BLOCK_BYTES_8
    };
    if (height as i64) > 0 {
        shp_decode_dxt_rows(
            c,
            blocks,
            out,
            width,
            height,
            mode,
            paired,
            rows_alpha,
            block_bytes,
        )?;
    }
    Ok(())
}

/// `SHP_DecodeDXT`'s block-row loop: rows of 4 pixels step by 4 down the image, blocks in a
/// row step by 4 across it; each block writes colour (then alpha for alpha rows) and the
/// output advances 0x20 bytes per block and `w * 0x18` more at the end of each block row.
fn shp_decode_dxt_rows(
    c: &mut Cpu,
    blocks_in: u64,
    out_in: u64,
    width: u64,
    height: u64,
    mode: u64,
    paired: bool,
    alpha_rows: bool,
    block_bytes: u32,
) -> R<()> {
    let skip = sx((width as u32).wrapping_mul(DXT_ROW_SKIP_FACTOR));
    let mut blocks_cur = blocks_in;
    let mut out_cur = out_in;
    let mut row: u64 = 0;
    loop {
        let next_row = sx((row as u32).wrapping_add(DXT_BLOCK_SIDE));
        let empty = (width as i64) <= 0;
        let mut col: u64 = 0;
        if !empty {
            let pitch = if paired {
                sx((width as u32) << 3)
            } else {
                sx((width as u32) << 2)
            };
            loop {
                col = sx((col as u32).wrapping_add(DXT_BLOCK_SIDE));
                if alpha_rows {
                    let color_arg = sx((blocks_cur as u32).wrapping_add(DXT_COLOR_HALF_OFFSET));
                    call_full(
                        c,
                        SHP_DECODE_DXT_COLOR_BLOCK,
                        [out_cur, pitch, color_arg, 0, 0, 0, 0, 0],
                    )?;
                    call_full(
                        c,
                        SHP_DECODE_DXT_ALPHA_BLOCK,
                        [out_cur, pitch, blocks_cur, mode, 0, 0, 0, 0],
                    )?;
                } else {
                    let color_arg = if paired {
                        sx((blocks_cur as u32).wrapping_add(DXT_COLOR_HALF_OFFSET))
                    } else {
                        blocks_cur
                    };
                    call_full(
                        c,
                        SHP_DECODE_DXT_COLOR_BLOCK,
                        [out_cur, pitch, color_arg, 0, 0, 0, 0, 0],
                    )?;
                }
                out_cur = sx((out_cur as u32).wrapping_add(DXT_BLOCK_ADVANCE));
                let more = (col as i64) < (width as i64);
                blocks_cur = sx((blocks_cur as u32).wrapping_add(block_bytes));
                if !more {
                    break;
                }
            }
        }
        row = next_row;
        let more_rows = (row as i64) < (height as i64);
        out_cur = sx((out_cur as u32).wrapping_add(skip as u32));
        if !more_rows {
            return Ok(());
        }
    }
}

// --- Adapters. --------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_shp_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_create(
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
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_shp_init_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_init_header(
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
    done_void(c, ra, r);
}

fn a_shp_decode_dxt_alpha_block(c: &mut Cpu) {
    shp_decode_dxt_alpha_block(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    ret(c);
}

fn a_shp_dxt_alpha_is_opaque(c: &mut Cpu) {
    let r = shp_dxt_alpha_is_opaque(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    set_ret(c, r);
    ret(c);
}

fn a_shp_decode_dxt(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_decode_dxt(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_27c8, a_shp_init_header, "SHP_InitHeader"),
    (0x003b_2a68, a_shp_create, "SHP_Create"),
    (
        0x003b_2b90,
        a_shp_decode_dxt_alpha_block,
        "SHP_DecodeDXTAlphaBlock",
    ),
    (
        0x003b_3308,
        a_shp_dxt_alpha_is_opaque,
        "SHP_DXTAlphaIsOpaque",
    ),
    (0x003b_33b0, a_shp_decode_dxt, "SHP_DecodeDXT"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, hook};
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row
    /// `wscriptcache_6`).
    const GATE: u32 = DATA + 0x43b0;
    const MAGIC: u32 = 0x5e30_0010;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_PAL_OFF: u32 = 0x00;
    const IMAGE: u32 = F + 0x2000;
    const DXT_SRC: u32 = F + 0x2000;
    const DXT_DST: u32 = F + 0x4000;
    const DXT_BLOCKS: u32 = F + 0x2000;
    const DXT_OUT: u32 = F + 0x4000;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pointer_high(r: &mut Rng, seed: u32) -> u64 {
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
        r
    }

    macro_rules! pair_u32 {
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

    // --- SHP_Create. ---------------------------------------------------------------------------
    // Branches: the allocator hook answering null (nothing initialised, null answered) and a block
    // (header initialised, block answered), over several widths, heights and formats; the hook
    // is a fixture reached through `D_0044C454`, which records its argument lanes and the
    // allocation-name text it was lent (the typed side formats it with the owned printf core, the
    // old side through the real `sprintf`). `SHP_CalcAllocSize`/`SHP_InitHeader` run real on both
    // sides (the typed side through its own adapters).

    const GATE_CREATE: u32 = GATE + 4;
    const CREATE_REC: u32 = F + 0x700;
    static PREV_CREATE_HOOK: AtomicUsize = AtomicUsize::new(0);

    fn fake_create_hook(c: &mut Cpu) {
        if c.bus.read32(GATE_CREATE) != MAGIC {
            return fakes::fall_back(c, &PREV_CREATE_HOOK, ssx3_ee::s13::f_003b2b68__generated);
        }
        for (i, r) in [A0, A1, A2, A3, T0].into_iter().enumerate() {
            // a0 is the name buffer's stack address, which differs between the two frames.
            let v = if r == A0 { 0 } else { c.g[r][0] };
            c.bus.write64(CREATE_REC + 0x20 + 8 * i as u32, v);
        }
        // The name text up to its NUL; the bytes after it are stale stack.
        let name = c.g[A0][0] as u32;
        let mut live = true;
        for i in 0..0x10u32 {
            let b = if live {
                c.bus.read8(name.wrapping_add(i))
            } else {
                0
            };
            live = live && b != 0;
            c.bus.write8(CREATE_REC + i, b);
        }
        c.g[V0][0] = if c.bus.read32(CFG + 8) != 0 {
            IMAGE as u64
        } else {
            0
        };
        c.pc = c.g[RA][0] as u32;
    }

    pair_u32!(
        old_shp_create,
        new_shp_create,
        ssx3_ee::s13::f_003b2a68__generated,
        a_shp_create
    );

    /// The old body formats the allocation name through the real `sprintf` chain
    /// (0x417828 and what it calls, all in 0x410000..0x430000); the typed side uses the owned
    /// printf core, so those calls are not compared (the name text the hook is lent is).
    fn create_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        // `SHP_InitHeader` (0x3b27c8) is a direct Rust call of the typed side; its own callees stay.
        if (0x0041_0000..0x0043_0000).contains(&(r[0] as u32)) || r[0] as u32 == 0x003b_27c8 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn shp_create_boundary() {
        fakes::boundary_mapped(
            old_shp_create,
            new_shp_create,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_2a68);
                elf_image(c);
                crate::difftest::put_c_str(c, 0x0049_56b0, "SHP%dx%dx%d");
                hook(
                    addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2B68),
                    fake_create_hook,
                    &PREV_CREATE_HOOK,
                );
                c.bus.write32(GATE, 0);
                c.bus.write32(GATE_CREATE, MAGIC);
                c.bus.write32(SHP_ALLOC_HOOK_SLOT, 0x003b_2b68);
                c.bus.write32(CFG + 8, (seed % 5 != 0) as u32);
                for i in 0..0x80u32 {
                    c.bus.write32(CREATE_REC + 4 * i, 0);
                }
                fill(c, &mut r, IMAGE, 0x2000);
                let widths = [16u32, 32, 64, 8, 100, 1024];
                let heights = [16u32, 32, 8, 64, 3, 2];
                let fmts = [0x20u64, 0x21, 0, 5, 0x20, 0x21, 0x60, 0x80];
                let i = (seed / 2) as usize;
                c.g[A0][0] = pointer_high(&mut r, seed) | widths[i % 6] as u64;
                c.g[A1][0] = pointer_high(&mut r, seed / 3) | heights[(i / 2) % 6] as u64;
                c.g[A2][0] = fmts[i % 8];
                c.g[A3][0] = [0u64, 16, 256, 32][(seed % 4) as usize];
                c.g[T0][0] = (seed % 3) as u64;
                c.g[T1][0] = full64(&mut r);
                c.g[T2][0] = if seed % 7 == 0 { 0 } else { 16 };
                c.g[T3][0] = if seed % 11 == 0 { 0 } else { 32 };
            },
            create_map,
            &[],
        );
    }

    // --- SHP_InitHeader. -----------------------------------------------------------------------
    // Branches: bpp zero (default 0x20) vs explicit; indexed bpp < 9 (signed 64-bit) with
    // palette entries 16/256/0 vs no palette; clut zero skipping the palette, clut 0xf (bits
    // 0x10), clut 16/24/negative (< 32, 0xff fill) vs 32/64/high (> 32, grey ramp), high-word
    // clut variants; palette data at the offset field vs at `+0x10`; alignment of the palette
    // header; extra1 zero/nonzero (comment block and link), extra2 zero/nonzero (metal-bin block
    // and link) including high-word-only values; image size/flags from SHP_CalcImageSize.
    // Fake: EA_MemSet's 16-byte palette clear can leave flags bit 12 and a data offset
    // (`seed % 5 == 2`) so the data-at-offset arm is reached.

    static PREV_MEM_SET: AtomicUsize = AtomicUsize::new(0);

    fn fake_mem_set(c: &mut Cpu) {
        if c.bus.read32(GATE) == MAGIC
            && c.g[A2][0] == SHP_HEADER_SIZE as u64
            && (c.g[A0][0] as u32) != IMAGE
        {
            let block = c.g[A0][0] as u32;
            let off = c.bus.read32(CFG + CFG_PAL_OFF);
            c.sw(block, 0);
            c.sw(block.wrapping_add(4), 0);
            c.sw(block.wrapping_add(8), 0);
            c.sw(block.wrapping_add(12), SHP_FLAG_DATA_AT_OFFSET as u64);
            c.sw(block.wrapping_add(16), off as u64);
            c.pc = c.g[RA][0] as u32;
            return;
        }
        fakes::fall_back(c, &PREV_MEM_SET, ssx3_ee::s14::f_003e6448__generated);
    }

    pair_void!(
        old_shp_init_header,
        new_shp_init_header,
        ssx3_ee::s13::f_003b27c8__generated,
        a_shp_init_header
    );

    #[test]
    fn shp_init_header_boundary() {
        fakes::boundary_mapped(
            old_shp_init_header,
            new_shp_init_header,
            132,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_27c8);
                elf_image(c);
                hook(
                    addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                    fake_mem_set,
                    &PREV_MEM_SET,
                );
                let keep = seed % 5 == 2;
                c.bus.write32(GATE, if keep { MAGIC } else { 0 });
                c.bus
                    .write32(CFG + CFG_PAL_OFF, 0x40 + ((seed / 5) % 4) * 0x10);
                fill(c, &mut r, IMAGE, 0x2000);

                let bpp: u64 = match seed % 12 {
                    0 => 0,
                    1 => 4,
                    2 => 8,
                    3 => 2,
                    4 => 15,
                    5 => 16,
                    6 => 32,
                    7 => 9,
                    8 => sx(0xffff_fffc),
                    9 => 0xdead_beef_0000_0004,
                    10 => 0x0000_0001_0000_0004,
                    _ => 1,
                };
                let clut: u64 = match (seed / 12) % 11 {
                    0 => 0,
                    1 => 0xf,
                    2 => 16,
                    3 => 24,
                    4 => 32,
                    5 => 64,
                    6 => sx(0xffff_fff8),
                    7 => 0x0000_0001_0000_000f,
                    8 => 0x0000_0001_0000_0010,
                    9 => 0x0000_0001_0000_0000,
                    _ => 0x0000_0000_0000_001f,
                };
                let w = [1u32, 2, 4, 8, 16, 3, 5, 7][(seed % 8) as usize];
                let h = [1u32, 2, 4, 8, 16, 3, 5, 7][((seed / 8) % 8) as usize];
                let max_level: u64 = match (seed / 64) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => sx(0xffff_ffff),
                };
                let extra1 = [0u64, 0x18, 0x20, 0x10, 0x0000_0001_0000_0000, 0x1]
                    [(seed as usize * 5 + 1) % 6];
                let extra2 = [0u64, 0x20, 0x10, 0x40, 0x0000_0001_0000_0000, 0x8]
                    [(seed as usize * 3 + 4) % 6];

                c.g[A0][0] = pointer_high(&mut r, seed) | IMAGE as u64;
                c.g[A1][0] = sx(w);
                c.g[A2][0] = sx(h);
                c.g[A3][0] = bpp;
                c.g[T0][0] = clut;
                c.g[T1][0] = max_level;
                c.g[T2][0] = extra1;
                c.g[T3][0] = extra2;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_DecodeDXTAlphaBlock. --------------------------------------------------------------
    // Branches: mode 3 explicit alpha vs mode 5/other interpolated; DXT5 alpha0 > alpha1
    // (sevenths) vs alpha0 == alpha1 and alpha0 < alpha1 (fifths); index patterns all 0, all 7,
    // every case 0..7 and random; both 3-byte index halves (read at src+2 and src+5, rounded
    // down to 8 bytes by the bus as the old twin's `ld` does); odd/5-mod-8 source address,
    // several pitches, destination surrounded by random words.

    pair_void!(
        old_shp_decode_dxt_alpha_block,
        new_shp_decode_dxt_alpha_block,
        ssx3_ee::s13::f_003b2b90__generated,
        a_shp_decode_dxt_alpha_block
    );

    #[test]
    fn shp_decode_dxt_alpha_block_boundary() {
        fakes::boundary_mapped(
            old_shp_decode_dxt_alpha_block,
            new_shp_decode_dxt_alpha_block,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_2b90);
                elf_image(c);
                fill(c, &mut r, DXT_SRC - 0x10, 0x80);
                fill(c, &mut r, DXT_DST, 0x200);

                let src = DXT_SRC + 5;
                let dst = DXT_DST + 8;
                let all_cases: u32 = (0u32..8).map(|i| i << (3 * i)).sum();
                let pattern = match (seed / 6) % 4 {
                    0 => 0,
                    1 => 0x00ff_ffff,
                    2 => all_cases,
                    _ => seed.wrapping_mul(0x9e37_79b9),
                };
                let pat2 = pattern.rotate_left(5) & 0x00ff_ffff;
                let half0 = src.wrapping_add(2) & !7;
                let half1 = src.wrapping_add(5) & !7;
                for (half, pat) in [(half0, pattern), (half1, pat2)] {
                    for i in 0..3 {
                        c.bus.write8(half.wrapping_add(i), (pat >> (8 * i)) as u8);
                    }
                }
                let hi = 0x80 + r.next_u32() % 0x80;
                let lo = r.next_u32() % 0x80;
                let (a0v, a1v) = match (seed / 3) % 2 {
                    0 => (hi, lo),
                    _ if (seed / 18) % 3 == 0 => (lo, lo),
                    _ => (lo, hi),
                };
                c.bus.write8(src, a0v as u8);
                c.bus.write8(src.wrapping_add(1), a1v as u8);

                let mode = match seed % 3 {
                    0 => DXT_MODE_EXPLICIT_ALPHA,
                    1 => DXT_MODE_INTERPOLATED_ALPHA,
                    _ => [0u64, 1, 2, 4, 6][((seed / 3) % 5) as usize],
                };
                let pitch = 0x20 + ((seed / 5) % 8) * 8;

                c.g[A0][0] = sx(dst);
                c.g[A1][0] = sx(pitch);
                c.g[A2][0] = sx(src);
                c.g[A3][0] = mode;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_DXTAlphaIsOpaque. -----------------------------------------------------------------
    // Branches: mode 3 vs any other mode (whole 64-bit compare); size / 16 signed truncation
    // yielding zero/negative blocks, 1..4 blocks and high-word sign/positive values; mode 3
    // first word != 0x00000000ffffffff, second word != first, and all opaque; other mode first
    // halfword != 0xffff and all opaque. Fixture writes 0x20-byte-stride blocks, mutating one
    // word or halfword per seed.

    pair_u32!(
        old_shp_dxt_alpha_is_opaque,
        new_shp_dxt_alpha_is_opaque,
        ssx3_ee::s13::f_003b3308__generated,
        a_shp_dxt_alpha_is_opaque
    );

    #[test]
    fn shp_dxt_alpha_is_opaque_boundary() {
        fakes::boundary_mapped(
            old_shp_dxt_alpha_is_opaque,
            new_shp_dxt_alpha_is_opaque,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_3308);
                let explicit = seed % 2 == 0;
                let blocks_n = ((seed / 2) % 5) as u32;
                let (size, n) = match (seed / 10) % 8 {
                    0 => (0u64, 0),
                    1 => (7u64, 0),
                    2 => (15u64, 0),
                    3 => (sx(0xffff_fffb), 0),
                    4 => (sx(0xffff_ff9c), 0),
                    5 => (sx(0xffff_ffff), 0),
                    6 => ((blocks_n * 16 + (seed * 13) % 16) as u64, blocks_n),
                    7 => {
                        let high = if (seed / 3) % 2 == 0 {
                            0x0000_0001_0000_0010u64
                        } else {
                            0xffff_ffff_0000_0010u64
                        };
                        (high, 1)
                    }
                    _ => unreachable!(),
                };
                fill(c, &mut r, DXT_SRC, 0x200);
                for i in 0..n {
                    let block = DXT_SRC + i * 0x20;
                    if explicit {
                        c.bus.write64(block, DXT_OPAQUE_WORD);
                        c.bus.write64(block + 8, DXT_OPAQUE_WORD);
                    } else {
                        c.bus.write16(block, 0xffff);
                    }
                }
                if n > 0 {
                    let block = DXT_SRC + ((seed / 2) % n) * 0x20;
                    let bit = 1u64 << (r.next_u32() % 64);
                    match (seed / 8) % 3 {
                        0 => {}
                        1 if explicit => {
                            c.bus.write64(block, DXT_OPAQUE_WORD ^ bit);
                        }
                        1 => {
                            c.bus
                                .write16(block, 0xffff ^ (1 << (r.next_u32() % 16)) as u16);
                        }
                        _ if explicit => {
                            c.bus.write64(block + 8, DXT_OPAQUE_WORD ^ bit);
                        }
                        _ => {
                            c.bus
                                .write16(block, 0xffff ^ (1 << (r.next_u32() % 16)) as u16);
                        }
                    }
                }
                let mode = if explicit {
                    DXT_MODE_EXPLICIT_ALPHA
                } else {
                    [0u64, 1, 2, 4, 5, 0x0000_0001_0000_0003][(r.next_u32() % 6) as usize]
                };
                c.g[A0][0] = sx(DXT_SRC);
                c.g[A1][0] = size;
                c.g[A2][0] = mode;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_DecodeDXT. ------------------------------------------------------------------------
    // Branches: mode 3, mode 5 and DXT1/other; paired opaque (SHP_DXTAlphaIsOpaque returns 0,
    // colour-only path), paired transparent (alpha path: colour then alpha blocks), height <= 0
    // (no row walk), width <= 0 (empty rows advancing the output), positive sizes with several
    // block rows/columns, negative product-wrap sizes (-4 x -4, 0x80000001 x 16), wide pointer
    // high halves on blocks/out. Callees are the real generated bodies (ELF table loaded).

    pair_void!(
        old_shp_decode_dxt,
        new_shp_decode_dxt,
        ssx3_ee::s13::f_003b33b0__generated,
        a_shp_decode_dxt
    );

    #[test]
    fn shp_decode_dxt_boundary() {
        fakes::boundary_mapped(
            old_shp_decode_dxt,
            new_shp_decode_dxt,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_33b0);
                elf_image(c);
                fill(c, &mut r, DXT_BLOCKS, 0x200);
                fill(c, &mut r, DXT_OUT, 0x400);

                let mode = match seed % 3 {
                    0 => DXT_MODE_EXPLICIT_ALPHA,
                    1 => DXT_MODE_INTERPOLATED_ALPHA,
                    _ => [0u64, 1, 2, 4, 6][((seed / 3) % 5) as usize],
                };
                let (w, h): (u32, u32) = match (seed / 6) % 8 {
                    0 => (4, 4),
                    1 => (4, if seed / 2 % 2 == 0 { 0 } else { 0xffff_fffc }),
                    2 => (0, 4),
                    3 => (1 + r.next_u32() % 8, 1 + r.next_u32() % 8),
                    4 => (0xffff_fffc, 0xffff_fffc),
                    5 => (0x8000_0001, 16),
                    6 => (8, 8),
                    _ => (5, 9),
                };
                let opaque = (seed / 48) % 2 == 0;
                for i in 0..16u32 {
                    let block = DXT_BLOCKS + i * 0x20;
                    match (mode, opaque) {
                        (3, true) => {
                            c.bus.write64(block, DXT_OPAQUE_WORD);
                            c.bus.write64(block + 8, DXT_OPAQUE_WORD);
                        }
                        (3, false) if i == 0 => {
                            c.bus.write64(block, 0x1234_5678_9abc_def0);
                        }
                        (5, true) => {
                            c.bus.write16(block, 0xffff);
                        }
                        (5, false) if i == 0 => {
                            c.bus.write64(block, 0x40c0);
                        }
                        _ => {}
                    }
                }
                c.g[A0][0] = pointer_high(&mut r, seed) | DXT_BLOCKS as u64;
                c.g[A1][0] = pointer_high(&mut r, seed + 1) | DXT_OUT as u64;
                c.g[A2][0] = sx(w);
                c.g[A3][0] = sx(h);
                c.g[T0][0] = mode;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
