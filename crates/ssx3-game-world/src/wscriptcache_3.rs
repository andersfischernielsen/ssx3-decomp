//! `wscriptcache_3` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-3`): the MPEG2 temporal-reference tracker, the SHP size/free/DXT
//! colour helpers and the four GS swizzle-address helpers from `src/ealib/seg_2AEDC0.cpp` and
//! `src/ealib/seg_2B4578.c`.
//!
//! The MPEG2 tracking globals (`0x44c378..0x44c3cc`, `0x509554/0x509558`, `0x50a088`,
//! `0x50a098`), the SHP allocator hook (`0x44c458`) and the SHP bits-per-pixel table (`0x44c3d0`)
//! stay in guest RAM at their real addresses, reached through the named constants below. Calls
//! into code that is still register-level (`SHP_NormalizeBpp`, `SHP_CalcImageSize`,
//! `SHP_PaletteEntriesForBpp`) stay `call_full` calls by address with whole 64-bit argument lanes
//! so the call logs match the generated bodies'. The palette scratch of
//! `SHP_DecodeDXTColorBlock` is a Rust array (the old body kept it in its own frame).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers at calls to callees that ignore them (`SHP_NormalizeBpp` and
//! `SHP_PaletteEntriesForBpp` read only `a0`), and the incidental final `v0` of the void leaf
//! bodies (`MPEG2_Update_Temporal_Reference_Tacking_Data`, `SHP_DecodeDXTColorBlock`). Kernel
//! services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SHP_NORMALIZE_BPP: u32 = 0x003b_2528;
const SHP_CALC_IMAGE_SIZE: u32 = 0x003b_2558;
const SHP_PALETTE_ENTRIES_FOR_BPP: u32 = 0x003b_2688;

// --- Guest globals and tables. -----------------------------------------------------------------

/// `D_0050A088`: pointer to the active MPEG layer.
const LD_PTR: u32 = 0x0050_a088;
/// `&mpeg2_base`, the layer address the tracker accepts.
const MPEG2_BASE: u32 = 0x0050_9648;
/// `mpeg2_picture_coding_type[0]`.
const PICTURE_CODING_TYPE: u32 = 0x0050_9558;
/// `mpeg2_temporal_reference[0]`.
const PICTURE_TEMPORAL_REFERENCE: u32 = 0x0050_9554;
/// `Temporal_Reference_Base[0]`.
const TEMPORAL_REFERENCE_BASE: u32 = 0x0044_c378;
/// `D_0044C37C`: highest tracked temporal reference.
const TEMPORAL_REFERENCE_MAX: u32 = 0x0044_c37c;
/// `Temporal_Reference_GOP_Reset[0]`.
const TEMPORAL_REFERENCE_GOP_RESET: u32 = 0x0044_c380;
/// `D_0044C3C8`: tracking flag.
const TEMPORAL_REFERENCE_FLAG: u32 = 0x0044_c3c8;
/// `D_0044C3CC`: last tracked temporal reference.
const TEMPORAL_REFERENCE_LAST: u32 = 0x0044_c3cc;
/// `D_0050A098`: current tracked output.
const TEMPORAL_TRACKING_OUTPUT: u32 = 0x0050_a098;

/// `shapetypetobpp` table read by `SHP_GetBpp`.
const SHP_BPP_TABLE: u32 = 0x0044_c3d0;
/// `SHAPE_memfree` function pointer read and called by `SHP_Free` (`0x44c458`).
const SHP_MEMFREE_PTR: u32 = 0x0044_c458;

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

// --- MPEG2_Update_Temporal_Reference_Tacking_Data (0x3b2440). ---------------------------------

/// `void MPEG2_Update_Temporal_Reference_Tacking_Data(void)`: refresh the MPEG2 temporal-
/// reference tracking globals when the active layer is `mpeg2_base`: a non-B picture whose
/// reference changed advances the base on a pending reset flag, sets the flag on a backward
/// reference inside a GOP, clears the GOP-reset flag and records the reference; the tracking
/// output adds `0x400` for a pending flag at or after the recorded reference, and the maximum
/// only grows (signed 32-bit comparison).
pub fn mpeg2_update_temporal_reference_tacking_data(c: &mut Cpu) {
    if c.lw(LD_PTR) as u32 != MPEG2_BASE {
        return;
    }
    let coding_type = c.lw(PICTURE_CODING_TYPE) as u32;
    let tr = c.lw(PICTURE_TEMPORAL_REFERENCE) as u32;
    let last = c.lw(TEMPORAL_REFERENCE_LAST) as u32;
    if coding_type != 3 && tr != last {
        if c.lw(TEMPORAL_REFERENCE_FLAG) as u32 != 0 {
            c.sw(TEMPORAL_REFERENCE_FLAG, 0);
            let base = (c.lw(TEMPORAL_REFERENCE_BASE) as u32).wrapping_add(0x400);
            c.sw(TEMPORAL_REFERENCE_BASE, base as u64);
        }
        if (tr as i32) < (last as i32) && c.lw(TEMPORAL_REFERENCE_GOP_RESET) as u32 == 0 {
            c.sw(TEMPORAL_REFERENCE_FLAG, 1);
        }
        c.sw(TEMPORAL_REFERENCE_GOP_RESET, 0);
        c.sw(TEMPORAL_REFERENCE_LAST, tr as u64);
    }
    let base = c.lw(TEMPORAL_REFERENCE_BASE) as u32;
    let tr = c.lw(PICTURE_TEMPORAL_REFERENCE) as u32;
    let mut output = base.wrapping_add(tr);
    c.sw(TEMPORAL_TRACKING_OUTPUT, output as u64);
    if c.lw(TEMPORAL_REFERENCE_FLAG) as u32 != 0
        && (c.lw(TEMPORAL_REFERENCE_LAST) as u32 as i32) >= (tr as i32)
    {
        output = output.wrapping_add(0x400);
        c.sw(TEMPORAL_TRACKING_OUTPUT, output as u64);
    }
    let previous_max = c.lw(TEMPORAL_REFERENCE_MAX) as u32;
    let new_output = c.lw(TEMPORAL_TRACKING_OUTPUT) as u32;
    let max = if (previous_max as i32) < (new_output as i32) {
        new_output
    } else {
        previous_max
    };
    c.sw(TEMPORAL_REFERENCE_MAX, max as u64);
}

// --- SHP_PaletteEntriesForBpp (0x3b2688). ------------------------------------------------------

/// `int SHP_PaletteEntriesForBpp(int bpp)` (0x3b2688): 16 palette entries for 4 bpp, 256 for
/// 8 bpp, 0 otherwise; the incoming register is compared whole, as the original does.
pub fn shp_palette_entries_for_bpp(bpp: u64) -> u32 {
    if bpp == 4 {
        16
    } else if bpp == 8 {
        256
    } else {
        0
    }
}

// --- SHP_CalcAllocSize (0x3b26b8). -------------------------------------------------------------

/// `int SHP_CalcAllocSize(int w, int h, int bpp, int clut, int maxLevel, int extra1, int extra2)`
/// (0x3b26b8): raw image size plus header, optional aligned palette block and the two optional
/// header blocks, with the original 32-bit wrapping arithmetic.
pub fn shp_calc_alloc_size(
    c: &mut Cpu,
    w: u64,
    h: u64,
    bpc: u64,
    clut: u64,
    max_level: u64,
    extra1: u64,
    extra2: u64,
) -> R<u32> {
    let bpp_bits = call_full(c, SHP_NORMALIZE_BPP, [bpc, 0, 0, 0, 0, 0, 0, 0])?;
    let image = call_full(c, SHP_CALC_IMAGE_SIZE, [w, h, bpc, max_level, 0, 0, 0, 0])?;
    let mut size = (image as u32).wrapping_add(0x10);
    if (bpp_bits as i64) < 9 && clut != 0 {
        let mut clut = clut;
        if clut == 0xf {
            clut = 0x10;
        }
        if size != 0 {
            size = size.wrapping_add(0xf) & !0xf;
        }
        let colours = call_full(
            c,
            SHP_PALETTE_ENTRIES_FOR_BPP,
            [bpp_bits, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let product = (colours as u32).wrapping_mul(clut as u32);
        let rounded = if (product as i32) >= 0 {
            product
        } else {
            product.wrapping_add(7)
        };
        let palette = ((rounded as i32) >> 3) as u32;
        let palette = palette.wrapping_add(0x10);
        let aligned = size.wrapping_add(0xf) & !0xf;
        size = aligned.wrapping_add(palette);
    }
    if extra1 != 0 {
        let with_header = size.wrapping_add(8);
        size = with_header.wrapping_add(extra1 as u32);
    }
    if extra2 != 0 {
        let with_header = size.wrapping_add(0x10);
        size = with_header.wrapping_add(extra2 as u32);
    }
    Ok(size)
}

// --- SHP_Free (0x3b2b68). ----------------------------------------------------------------------

/// `void SHP_Free(char* buf)` (0x3b2b68): write a NUL byte at `buf` and call the allocator's
/// free hook stored at `D_0044C458` with `a0` still holding the incoming pointer.
pub fn shp_free(c: &mut Cpu, buf: u32) -> R<()> {
    c.sb(buf, 0);
    let target = c.lw(SHP_MEMFREE_PTR) as u32;
    call_ptr(c, target, JOB_RA)?;
    Ok(())
}

// --- SHP_DecodeDXTColorBlock (0x3b2e78). -------------------------------------------------------

/// Convert one 16-bit RGB555 palette entry to the output's RGBA1555 form (alpha bit set).
fn to_1555(v: u16) -> u64 {
    let v = v as u32;
    ((((v & 0x1f) << 10) | ((v >> 1) & 0x3e0) | (v >> 11)) | 0x8000) as u64
}

/// `void SHP_DecodeDXTColorBlock(u64* dst, int pitch, const u8* block)` (0x3b2e78): decode one
/// DXT1 colour block into four 16-byte pixels per row, four rows `pitch` bytes apart. The two
/// 565 endpoints, their order-selected palette (two translucent blends or the two 1/3 and 2/3
/// blends) and the per-row 2-bit indices reproduce the original; zero palette entries stay zero.
pub fn shp_decode_dxt_color_block(c: &mut Cpu, dst: u32, pitch: u32, block: u32) {
    let cw = c.ld(block);
    let c0 = ((cw & 0x1f) << 3) | ((cw & 0x7e0) << 5) | ((cw & 0xf800) << 8);
    let c1 = ((cw >> 13) & 0xf8) | ((cw >> 11) & 0xfc00) | ((cw & 0xf800_0000) >> 8);
    let alpha = 0x0004_0204u64;
    let mut palette = [0u64; 4];
    palette[0] = c0 | alpha;
    palette[1] = c1 | alpha;

    if c0 < c1 {
        let (r0, g0, b0) = (c0 & 0xff, c0 & 0xff00, c0 & 0xff0000);
        let (r1, g1, b1) = (c1 & 0xff, c1 & 0xff00, c1 & 0xff0000);
        let sum = (r0 + r1) | ((g0 + g1) | (b0 + b1));
        palette[3] = 0;
        palette[2] = (sum >> 1) | 0xff00_0000;
    } else {
        let (r0, g0, b0) = (c0 & 0xff, c0 & 0xff00, c0 & 0xff0000);
        let (r1, g1, b1) = (c1 & 0xff, c1 & 0xff00, c1 & 0xff0000);
        let pal2 = (((5 * r0 + 3 * r1) >> 3) & 0xff)
            | (((5 * g0 + 3 * g1) >> 3) & 0xff00)
            | (((5 * b0 + 3 * b1) >> 3) & 0xff0000);
        let pal3 = ((((3 * r0 + 5 * r1) >> 3) & 0xff)
            | (((3 * g0 + 5 * g1) >> 3) & 0xff00)
            | (((3 * b0 + 5 * b1) >> 3) & 0xff0000))
            | 0xff00_0000;
        palette[2] = pal2;
        palette[3] = pal3;
    }
    palette[0] |= 0xff00_0000;
    palette[1] |= 0xff00_0000;
    palette[2] |= 0xff00_0000;

    let mut conv = [0u64; 4];
    for i in 0..4 {
        let t = palette[i] as u16;
        if t != 0 {
            conv[i] = to_1555(t);
        }
    }

    let mut dst = dst;
    for row in 0..4u32 {
        let b = c.lbu(block.wrapping_add(4).wrapping_add(row)) as u32;
        let i0 = (b & 3) as usize;
        let i1 = (((b << 1) & 0x18) >> 3) as usize;
        let i2 = (((b >> 1) & 0x18) >> 3) as usize;
        let i3 = (b >> 6) as usize;
        c.sd(dst, conv[i0]);
        c.sd(dst.wrapping_add(8), conv[i1]);
        c.sd(dst.wrapping_add(0x10), conv[i2]);
        c.sd(dst.wrapping_add(0x18), conv[i3]);
        dst = dst.wrapping_add(pitch);
    }
}

// --- SHP_GetBpp (0x3b39d8). --------------------------------------------------------------------

/// `int SHP_GetBpp(const SHPHeader* h)` (0x3b39d8): byte at `*h & 0x7f` indexed into the
/// `shapetypetobpp` table at `0x44c3d0`.
pub fn shp_get_bpp(c: &mut Cpu, hdr: u32) -> u32 {
    let bpp = (c.lbu(hdr) as u32) & 0x7f;
    c.lbu(SHP_BPP_TABLE.wrapping_add(bpp)) as u32
}

// --- SHP_FormatFromBpp (0x3b3da8). -------------------------------------------------------------.

/// `int SHP_FormatFromBpp(int bpp)` (0x3b3da8): the SHP type for a bit depth or format code
/// (4 -> PAL4, 8 -> PAL8, 15/16/555/1555 -> RGB15, 32/8888 -> RGB32, otherwise 0); the
/// comparisons are whole-register as in the original switch.
pub fn shp_format_from_bpp(bpp: u64) -> u32 {
    match bpp {
        4 => 1,
        8 => 2,
        0xf | 0x10 | 555 | 1555 => 3,
        0x20 | 8888 => 5,
        _ => 0,
    }
}

// --- SHP_SwizzleAddrPSMT4 (0x3b42b0). ----------------------------------------------------------

/// `uint SHP_SwizzleAddrPSMT4(uint x, uint y, uint base)` (0x3b42b0): bit address of a 4-bit
/// texel in GS swizzled layout; only the low 32 bits of each argument are used.
pub fn shp_swizzle_addr_psmt4(x: u32, y: u32, base: u32) -> u32 {
    let t0 = y;
    let t1 = x;
    let mut v1 = ((t1 & 0x60) as i32 >> 2) as u32;
    let v0 = ((t0 & 0xc) as i32 >> 1) as u32;
    let a0 = t0 & 0x1;
    v1 = v1.wrapping_add(v0);
    v1 = v1.wrapping_add(a0);
    let v0 = ((t0 as i32 >> 7) as u32) << 5;
    let a0b = t0 & 0x4;
    let mut a1 = (t0 & 0x70) as i32 >> 1;
    let a3 = (t0 & 0x2) << 1;
    let t0_new = v0.wrapping_add(v1);
    let a2 = (base as i32).wrapping_mul(t0_new as i32) as u32;
    let mut v0 = (t1 & 0x7) ^ a3;
    v0 ^= a0b;
    let mut v1 = ((t1 as i32 >> 7) as u32) << 6;
    a1 = (a1 as u32).wrapping_add(v0) as i32;
    let a0c = a2 >> 31;
    let v0b = t1 & 0x18;
    let a2 = a2.wrapping_add(a0c);
    v1 = v1.wrapping_add(a1 as u32);
    let a2 = ((a2 as i32) >> 1) as u32;
    let v0c = v0b.wrapping_add(a3);
    let a2 = a2.wrapping_add(v1);
    let a2 = a2 << 5;
    a2.wrapping_add(v0c)
}

// --- SHP_SwizzleAddrPSMT8 (0x3b4338). ----------------------------------------------------------

/// `uint SHP_SwizzleAddrPSMT8(uint x, uint y, uint base)` (0x3b4338): bit address of an 8-bit
/// texel in GS swizzled layout; only the low 32 bits of each argument are used.
pub fn shp_swizzle_addr_psmt8(x: u32, y: u32, base: u32) -> u32 {
    let a3 = y;
    let t1 = x;
    let mut v1 = ((a3 & 0x3c) as i32 >> 1) as u32;
    let a0 = a3 & 0x1;
    let v0 = ((a3 as i32 >> 6) as u32) << 5;
    v1 = v1.wrapping_add(a0);
    let t0 = a3 & 0x2;
    let a1 = a3 & 0x4;
    let a3 = v0.wrapping_add(v1);
    let mut a0 = (t1 & 0x7) ^ (t0 << 1);
    a0 ^= a1;
    let mut v1 = ((t1 & 0x70) as i32 >> 1) as u32;
    let a1 = ((t1 as i32 >> 7) as u32) << 6;
    let v0 = t1 & 0x8;
    let a3 = (a3 as i32).wrapping_mul(base as i32) as u32;
    v1 = v1.wrapping_add(a0);
    let mut a2 = a3.wrapping_add(a3 >> 31);
    let t1_new = a1.wrapping_add(v1);
    a2 = ((a2 as i32) >> 1) as u32;
    a2 = a2.wrapping_add(t1_new);
    let v0 = (v0 << 1).wrapping_add(t0 << 2);
    a2 = a2 << 5;
    a2.wrapping_add(v0)
}

// --- SHP_SwizzleAddrPSMCT16 (0x3b43c0). --------------------------------------------------------

/// `uint SHP_SwizzleAddrPSMCT16(uint x, uint y, uint base)` (0x3b43c0): bit address of a 16-bit
/// texel in GS swizzled layout; the `bx < bw` test is the signed 32-bit comparison the original
/// makes and the multiply divides with truncation toward zero.
pub fn shp_swizzle_addr_psmct16(x: u32, y: u32, base: u32) -> u32 {
    let bx = ((x as i32) >> 6) as u32;
    let by = ((y as i32) >> 6) as u32;
    let bw = ((base as i32) >> 7) as u32;
    let a = ((x & 0x30) as i32 >> 1) as u32;
    let c = (y & 0x38).wrapping_add(x & 7);
    let a = a.wrapping_add(y & 7);
    let lo = (x & 8) << 1;
    let (out_x, out_y) = if (bx as i32 as i64) < (bw as i32 as i64) {
        ((bx << 6).wrapping_add(c), (by << 6).wrapping_add(a))
    } else {
        (
            (bx.wrapping_sub(bw) << 6).wrapping_add(c),
            (by << 6).wrapping_add(0x20).wrapping_add(a),
        )
    };
    let product = (out_y as i32).wrapping_mul(base as i32) as u32;
    let mut v = product.wrapping_add(product >> 31);
    v = ((v as i32) >> 1) as u32;
    v = v.wrapping_add(out_x);
    v = v << 5;
    v | lo
}

// --- SHP_SwizzleAddrPSMCT32 (0x3b4448). --------------------------------------------------------

/// `uint SHP_SwizzleAddrPSMCT32(uint x, uint y, uint base)` (0x3b4448): bit address of a 32-bit
/// texel in GS swizzled layout; only the low 32 bits of each argument are used.
pub fn shp_swizzle_addr_psmct32(x: u32, y: u32, base: u32) -> u32 {
    let v1 = (y as i32).wrapping_mul(base as i32) as u32;
    let v0 = v1.wrapping_add(x);
    v0 << 5
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_mpeg2_update_temporal_reference_tacking_data(c: &mut Cpu) {
    mpeg2_update_temporal_reference_tacking_data(c);
    ret(c);
}

fn a_shp_palette_entries_for_bpp(c: &mut Cpu) {
    let r = shp_palette_entries_for_bpp(arg64(c, 0));
    set_ret(c, r);
    ret(c);
}

fn a_shp_calc_alloc_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_calc_alloc_size(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
    );
    done_u32(c, ra, r);
}

fn a_shp_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shp_free(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_shp_decode_dxt_color_block(c: &mut Cpu) {
    shp_decode_dxt_color_block(c, arg(c, 0), arg(c, 1), arg(c, 2));
    ret(c);
}

fn a_shp_get_bpp(c: &mut Cpu) {
    let r = shp_get_bpp(c, arg(c, 0));
    set_ret(c, r);
    ret(c);
}

fn a_shp_format_from_bpp(c: &mut Cpu) {
    let r = shp_format_from_bpp(arg64(c, 0));
    set_ret(c, r);
    ret(c);
}

fn a_shp_swizzle_addr_psmt4(c: &mut Cpu) {
    let r = shp_swizzle_addr_psmt4(arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, r);
    ret(c);
}

fn a_shp_swizzle_addr_psmt8(c: &mut Cpu) {
    let r = shp_swizzle_addr_psmt8(arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, r);
    ret(c);
}

fn a_shp_swizzle_addr_psmct16(c: &mut Cpu) {
    let r = shp_swizzle_addr_psmct16(arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, r);
    ret(c);
}

fn a_shp_swizzle_addr_psmct32(c: &mut Cpu) {
    let r = shp_swizzle_addr_psmct32(arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, r);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003b_2440,
        a_mpeg2_update_temporal_reference_tacking_data,
        "MPEG2_Update_Temporal_Reference_Tacking_Data",
    ),
    (
        0x003b_2688,
        a_shp_palette_entries_for_bpp,
        "SHP_PaletteEntriesForBpp",
    ),
    (0x003b_26b8, a_shp_calc_alloc_size, "SHP_CalcAllocSize"),
    (0x003b_2b68, a_shp_free, "SHP_Free"),
    (
        0x003b_2e78,
        a_shp_decode_dxt_color_block,
        "SHP_DecodeDXTColorBlock",
    ),
    (0x003b_39d8, a_shp_get_bpp, "SHP_GetBpp"),
    (0x003b_3da8, a_shp_format_from_bpp, "SHP_FormatFromBpp"),
    (
        0x003b_42b0,
        a_shp_swizzle_addr_psmt4,
        "SHP_SwizzleAddrPSMT4",
    ),
    (
        0x003b_4338,
        a_shp_swizzle_addr_psmt8,
        "SHP_SwizzleAddrPSMT8",
    ),
    (
        0x003b_43c0,
        a_shp_swizzle_addr_psmct16,
        "SHP_SwizzleAddrPSMCT16",
    ),
    (
        0x003b_4448,
        a_shp_swizzle_addr_psmct32,
        "SHP_SwizzleAddrPSMCT32",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row
    /// `wscriptcache_3`).
    const GATE: u32 = DATA + 0x4380;
    const MAGIC: u32 = 0x5e30_000d;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const CFG_NORM_RET: u32 = 0x00;
    const CFG_IMG_RET: u32 = 0x08;
    const CFG_PAL_RET: u32 = 0x10;
    const BLOCK: u32 = BASE + 0x800;
    const DST: u32 = BASE + 0x1000;
    const SAMPLE: u32 = BASE + 0x2000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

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

    // --- MPEG2_Update_Temporal_Reference_Tacking_Data. -----------------------------------------
    // Branches: early return when LD_PTR != &mpeg2_base; B picture or unchanged reference skips
    // the update block; non-B with changed reference clears a pending flag and bumps the base,
    // sets the flag only for a backward reference with GOP_Reset == 0, clears GOP_Reset and
    // records the reference; the output adds 0x400 only when the flag is set and last >= tr;
    // the maximum keeps the old value or takes the new one by signed 32-bit comparison.

    pair_void!(
        old_mpeg2_update_temporal_reference_tacking_data,
        new_mpeg2_update_temporal_reference_tacking_data,
        ssx3_ee::s13::f_003b2440__generated,
        a_mpeg2_update_temporal_reference_tacking_data
    );

    #[test]
    fn mpeg2_update_temporal_reference_tacking_data_boundary() {
        fakes::boundary_mapped(
            old_mpeg2_update_temporal_reference_tacking_data,
            new_mpeg2_update_temporal_reference_tacking_data,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_2440);
                let m = seed;
                let bad_ld = m == 0;
                let coding = if (m & 1) != 0 {
                    3u32
                } else if (m & 2) != 0 {
                    1u32
                } else {
                    0u32
                };
                let (tr, last) = match (m >> 2) % 5 {
                    0 => (100u32, 100u32),
                    1 => (10, 20),
                    2 => (0xffff_ffecu32, 0xffff_fff6u32),
                    3 => (30, 20),
                    _ => (0x8000_0000u32, 0x7fff_ffffu32),
                };
                let flag = ((m >> 5) & 1) as u32;
                let gop = ((m >> 6) & 1) as u32;
                let mut base = r.next_u32();
                if tr == 0x8000_0000u32 {
                    base = 0;
                }
                // Expected output after the update, for choosing max cases.
                let mut base_out = base;
                let mut flag_out = flag;
                if coding != 3 && tr != last {
                    if flag != 0 {
                        base_out = base_out.wrapping_add(0x400);
                        flag_out = 0;
                    }
                    if (tr as i32) < (last as i32) && gop == 0 {
                        flag_out = 1;
                    }
                }
                let mut out = base_out.wrapping_add(tr);
                if flag_out != 0 && (tr as i32) <= (last as i32) {
                    out = out.wrapping_add(0x400);
                }
                let max = match (m >> 7) & 3 {
                    0 => out.wrapping_sub(1),
                    1 => out.wrapping_add(1),
                    2 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, LD_PTR, if bad_ld { 0x1234_5678 } else { MPEG2_BASE });
                put32(c, PICTURE_CODING_TYPE, coding);
                put32(c, PICTURE_TEMPORAL_REFERENCE, tr);
                put32(c, TEMPORAL_REFERENCE_LAST, last);
                put32(c, TEMPORAL_REFERENCE_FLAG, flag);
                put32(c, TEMPORAL_REFERENCE_BASE, base);
                put32(c, TEMPORAL_REFERENCE_GOP_RESET, gop);
                put32(c, TEMPORAL_REFERENCE_MAX, max);
                put32(c, TEMPORAL_TRACKING_OUTPUT, r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_PaletteEntriesForBpp. -------------------------------------------------------------
    // Branches: bpp == 4 -> 16, bpp == 8 -> 256, anything else -> 0, including whole-register
    // values whose low word matches 4 or 8 but whose high bits are nonzero.

    pair!(
        old_shp_palette_entries_for_bpp,
        new_shp_palette_entries_for_bpp,
        ssx3_ee::s13::f_003b2688__generated,
        a_shp_palette_entries_for_bpp
    );

    #[test]
    fn shp_palette_entries_for_bpp_boundary() {
        fakes::boundary_mapped(
            old_shp_palette_entries_for_bpp,
            new_shp_palette_entries_for_bpp,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_2688);
                let bpp = match seed % 8 {
                    0 => 4,
                    1 => 8,
                    2 => 0,
                    3 => 16,
                    4 => 0xffff_ffff,
                    5 => 0x0000_0001_0000_0004,
                    6 => 0xdead_beef_0000_0008,
                    _ => r.next_u32() as u64,
                };
                c.g[A0][0] = bpp;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Gated fake callees of SHP_CalcAllocSize. ----------------------------------------------

    fn fake_normalize_bpp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_normalize_bpp),
                ssx3_ee::s13::f_003b2528__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_NORM_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_calc_image_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_calc_image_size),
                ssx3_ee::s13::f_003b2558__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_IMG_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_palette_entries_for_bpp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_palette_entries_for_bpp),
                ssx3_ee::s13::f_003b2688__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_PAL_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2528),
                fake_normalize_bpp,
                prev_cell(fake_normalize_bpp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2558),
                fake_calc_image_size,
                prev_cell(fake_calc_image_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B2688),
                fake_palette_entries_for_bpp,
                prev_cell(fake_palette_entries_for_bpp),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- SHP_CalcAllocSize. --------------------------------------------------------------------
    // Branches: normalized bpp < 9 (signed whole 64-bit) vs >= 9; clut zero skips the palette
    // block, clut == 0xf becomes 0x10, other values pass through; size == 0 skips the first
    // alignment; palette product positive vs negative (truncating /8); extra1 and extra2 each
    // zero (whole 64-bit compare) or nonzero, including high-word-only values that add the
    // header size but zero low word. Fixture covers all 256 combinations of the eight branch bits.

    pair!(
        old_shp_calc_alloc_size,
        new_shp_calc_alloc_size,
        ssx3_ee::s13::f_003b26b8__generated,
        a_shp_calc_alloc_size
    );

    #[test]
    fn shp_calc_alloc_size_boundary() {
        fakes::boundary(
            old_shp_calc_alloc_size,
            new_shp_calc_alloc_size,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_26b8);
                arm(c);
                let m = seed;
                let norm_lt9 = (m & 1) != 0;
                let high8 = ((m >> 7) & 1) != 0;
                let norm = match (norm_lt9, high8) {
                    (true, false) => 4u64,
                    (true, true) => 0xffff_ffff_ffff_ffff,
                    (false, false) => 16,
                    (false, true) => 0x0000_0001_0000_0004,
                };
                let clut_zero = ((m >> 1) & 1) != 0;
                let clut_f = ((m >> 2) & 1) != 0;
                let neg_product = ((m >> 3) & 1) != 0;
                let clut = if clut_zero {
                    0u64
                } else if clut_f {
                    0xf
                } else if neg_product {
                    0x0080_0000
                } else {
                    0xdead_beef_0000_000f
                };
                let colours = if neg_product {
                    0x100u64
                } else if high8 {
                    0xdead_beef_0000_0010
                } else {
                    0x10
                };
                let size_zero = ((m >> 4) & 1) != 0;
                let image = if size_zero {
                    0xffff_fff0u64
                } else {
                    ((r.next_u32() as u64) << 32)
                        | (0x10u32.wrapping_add(r.next_u32() & 0x1f) as u64)
                };
                let extra1_zero = ((m >> 5) & 1) != 0;
                let extra2_zero = ((m >> 6) & 1) != 0;
                let extra1 = if extra1_zero {
                    0
                } else if high8 {
                    1u64 << 32
                } else {
                    full64(&mut r)
                };
                let extra2 = if extra2_zero {
                    0
                } else if high8 {
                    1u64 << 32
                } else {
                    full64(&mut r)
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = clut;
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = extra1;
                c.g[T2][0] = extra2;
                c.g[T3][0] = full64(&mut r);
                c.bus.write64(CFG + CFG_NORM_RET, norm);
                c.bus.write64(CFG + CFG_IMG_RET, image);
                c.bus.write64(CFG + CFG_PAL_RET, colours);
            },
        );
    }

    // --- SHP_Free. -----------------------------------------------------------------------------
    // Branches: none (byte NUL store at the low 32 bits of a0, then the indirect call through
    // D_0044C458 with a0..a3 and f12/f13 unchanged). Fixture writes a synthetic free target and
    // checks the zero byte plus the fake call journal.

    fn old_shp_free(c: &mut Cpu) {
        ssx3_ee::s13::f_003b2b68__generated(c);
    }

    fn new_shp_free(c: &mut Cpu) {
        a_shp_free(c);
    }

    #[test]
    fn shp_free_boundary() {
        fakes::boundary(old_shp_free, new_shp_free, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x003b_2b68);
            put32(c, SHP_MEMFREE_PTR, fakes::FAKE);
            fill(c, &mut r, SAMPLE, 0x20);
            let low = SAMPLE + (seed & 0x3f);
            c.g[A0][0] = pointer_high(&mut r, seed) | low as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- SHP_DecodeDXTColorBlock. --------------------------------------------------------------
    // Branches: endpoints c0 < c1 (transparent/mean entries) vs c0 >= c1 (1/3 and 2/3 blends);
    // zero palette entries stay zero; four rows of four indices. Fixture writes random dst
    // surroundings and both endpoint orders.

    pair_void!(
        old_shp_decode_dxt_color_block,
        new_shp_decode_dxt_color_block,
        ssx3_ee::s13::f_003b2e78__generated,
        a_shp_decode_dxt_color_block
    );

    #[test]
    fn shp_decode_dxt_color_block_boundary() {
        fakes::boundary_mapped(
            old_shp_decode_dxt_color_block,
            new_shp_decode_dxt_color_block,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_2e78);
                fill(c, &mut r, DST, 0x500 / 4);
                fill(c, &mut r, BLOCK, 8);
                let endpoints = match seed % 6 {
                    0 => 0x7fff_001fu32,
                    1 => 0x001f_7fffu32,
                    2 => 0,
                    3 => 0xffff_ffff,
                    4 => 0x001f_001f,
                    _ => r.next_u32(),
                };
                c.bus.write32(BLOCK, endpoints);
                c.bus.write32(BLOCK + 4, r.next_u32());
                let pitch = [0x20u32, 0x40, 0x80, 0x100][(seed as usize / 6) % 4];
                c.g[A0][0] = pointer_high(&mut r, seed) | DST as u64;
                c.g[A1][0] = pointer_high(&mut r, seed + 1) | pitch as u64;
                c.g[A2][0] = pointer_high(&mut r, seed + 2) | BLOCK as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_GetBpp. ---------------------------------------------------------------------------
    // Branches: none (header byte masked with 0x7f indexes the table at 0x44c3d0). Fixture fills
    // the table and a header with values covering 0, 0x7f, 0x80 and 0xff bytes.

    pair!(
        old_shp_get_bpp,
        new_shp_get_bpp,
        ssx3_ee::s13::f_003b39d8__generated,
        a_shp_get_bpp
    );

    #[test]
    fn shp_get_bpp_boundary() {
        fakes::boundary_mapped(
            old_shp_get_bpp,
            new_shp_get_bpp,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_39d8);
                for i in 0..0x80u32 {
                    c.bus.write8(SHP_BPP_TABLE + i, r.next_u32() as u8);
                }
                fill(c, &mut r, SAMPLE, 4);
                let b = match seed % 6 {
                    0 => 0u8,
                    1 => 0x7f,
                    2 => 0x80,
                    3 => 0xff,
                    4 => (seed * 13 + 5) as u8,
                    _ => r.next_u32() as u8,
                };
                c.bus.write8(SAMPLE, b);
                c.g[A0][0] = pointer_high(&mut r, seed) | SAMPLE as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_FormatFromBpp. --------------------------------------------------------------------
    // Branches: 4 -> 1, 8 -> 2, 15/16/555/1555 -> 3, 32/8888 -> 5, all other signed and unsigned
    // values (including boundary and high-bit values) -> 0.

    pair!(
        old_shp_format_from_bpp,
        new_shp_format_from_bpp,
        ssx3_ee::s13::f_003b3da8__generated,
        a_shp_format_from_bpp
    );

    #[test]
    fn shp_format_from_bpp_boundary() {
        const CASES: [u64; 32] = [
            0,
            1,
            3,
            4,
            7,
            8,
            9,
            14,
            15,
            16,
            17,
            31,
            32,
            33,
            554,
            555,
            556,
            557,
            1554,
            1555,
            1556,
            8887,
            8888,
            8889,
            0xffff_ffff_ffff_ffff,
            0xffff_ffff_ffff_fffc,
            0x0000_0001_0000_0004,
            0x0000_0001_0000_0008,
            0xdead_beef_0000_22b8,
            0x8000_0000_0000_0000,
            0x7fff_ffff_ffff_ffff,
            0xffff_ffff_0000_0020,
        ];
        fakes::boundary_mapped(
            old_shp_format_from_bpp,
            new_shp_format_from_bpp,
            32,
            &|c, seed| {
                prepare(c, seed, 0x003b_3da8);
                c.g[A0][0] = CASES[seed as usize % CASES.len()];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_SwizzleAddrPSMT4. -----------------------------------------------------------------
    // Branches: none (straight-line bit address; only low 32 bits of x, y, base are used).

    pair!(
        old_shp_swizzle_addr_psmt4,
        new_shp_swizzle_addr_psmt4,
        ssx3_ee::s13::f_003b42b0__generated,
        a_shp_swizzle_addr_psmt4
    );

    #[test]
    fn shp_swizzle_addr_psmt4_boundary() {
        fakes::boundary_mapped(
            old_shp_swizzle_addr_psmt4,
            new_shp_swizzle_addr_psmt4,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_42b0);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_SwizzleAddrPSMT8. -----------------------------------------------------------------
    // Branches: none (straight-line bit address; only low 32 bits of x, y, base are used).

    pair!(
        old_shp_swizzle_addr_psmt8,
        new_shp_swizzle_addr_psmt8,
        ssx3_ee::s13::f_003b4338__generated,
        a_shp_swizzle_addr_psmt8
    );

    #[test]
    fn shp_swizzle_addr_psmt8_boundary() {
        fakes::boundary_mapped(
            old_shp_swizzle_addr_psmt8,
            new_shp_swizzle_addr_psmt8,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_4338);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_SwizzleAddrPSMCT16. ---------------------------------------------------------------
    // Branches: bx < bw (signed 32-bit, including negative bx/bw values) vs bx >= bw.

    pair!(
        old_shp_swizzle_addr_psmct16,
        new_shp_swizzle_addr_psmct16,
        ssx3_ee::s13::f_003b43c0__generated,
        a_shp_swizzle_addr_psmct16
    );

    #[test]
    fn shp_swizzle_addr_psmct16_boundary() {
        const CASES: [(u32, u32, u32); 16] = [
            (0, 0, 0),
            (0, 0, 0x80),
            (0x40, 0, 0),
            (0x80, 0, 0),
            (0x8000_0000, 0, 0),
            (0x8000_0000, 0x8000_0000, 0x8000_0000),
            (0x3f, 0x7f, 0x7f),
            (0x40, 0x40, 0x40),
            (0x30, 0x38, 0x40),
            (0x8, 0x2, 0),
            (0xffff_ffff, 0xffff_ffff, 0xffff_ffff),
            (0x7fff_ffff, 0x8000_0000, 0xffff_ffff),
            (0, 0x38, 0),
            (0xffff_ffff, 0, 0x80),
            (0x1234, 0x5678, 0x9abc),
            (0x8000_0040, 0x40, 0x8000_0080),
        ];
        fakes::boundary_mapped(
            old_shp_swizzle_addr_psmct16,
            new_shp_swizzle_addr_psmct16,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_43c0);
                let (x, y, w) = if (seed as usize) < CASES.len() {
                    CASES[seed as usize]
                } else {
                    (r.next_u32(), r.next_u32(), r.next_u32())
                };
                let hi = pointer_high(&mut r, seed);
                c.g[A0][0] = hi | x as u64;
                c.g[A1][0] = pointer_high(&mut r, seed + 1) | y as u64;
                c.g[A2][0] = pointer_high(&mut r, seed + 2) | w as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SHP_SwizzleAddrPSMCT32. ---------------------------------------------------------------
    // Branches: none (straight-line `(y * w + x) << 5`; only low 32 bits are used).

    pair!(
        old_shp_swizzle_addr_psmct32,
        new_shp_swizzle_addr_psmct32,
        ssx3_ee::s13::f_003b4448__generated,
        a_shp_swizzle_addr_psmct32
    );

    #[test]
    fn shp_swizzle_addr_psmct32_boundary() {
        fakes::boundary_mapped(
            old_shp_swizzle_addr_psmct32,
            new_shp_swizzle_addr_psmct32,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_4448);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
