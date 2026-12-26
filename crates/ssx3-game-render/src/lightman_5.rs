//! `lightman_5` (render), native (`docs/plans/single-loop.md`, cluster n47): the two
//! whole-texture swizzlers `TexMan_SwizzleT4` (0x0038fed0) and `TexMan_SwizzleT8` (0x00390198).
//!
//! A texture is cut into tiles (128 texels wide; 128 rows of the 4-bit texture, 64 rows of the
//! 8-bit one). For each tile the source rows are copied into a Rust tile buffer (the old frame's
//! `0x2000`-byte `tile`, zeroed once and never cleared between tiles, so unwritten parts keep the
//! previous tile's bytes), the tile goes through the page swizzler (`lightman_4::swizzle_page`,
//! the owned core of `TexMan_SwizzleT4Page`/`T8Page`) into a second `0x2000`-byte Rust buffer
//! (the old `out`), and its rows are copied to the destination. The old bodies' `memset`s of the
//! two buffers and their `memcpy`/page calls on stack scratch are not made; the source and
//! destination texels are the only guest reads and writes.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery. Kernel services: none.

use crate::abi::arg;
use crate::call::Unwound;
use crate::lightman_4::{PAGE_T4, PAGE_T8, PageKind, swizzle_page};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// The old body's tile and output buffers.
const BUFFER_BYTES: usize = 0x2000;

/// What differs between the 4-bit and the 8-bit texture swizzler.
#[derive(Clone, Copy)]
struct TextureKind {
    page: PageKind,
    /// The page's size in texels.
    page_w: i32,
    page_h: i32,
    /// Bytes per row of the tile buffer.
    tile_pitch: u32,
    /// `log2` of the rows per tile row (`ny` counts these).
    tile_rows_shift: u32,
    entry: u32,
    eight_bit: bool,
}

const TEXTURE_T4: TextureKind = TextureKind {
    page: PAGE_T4,
    page_w: 0x80,
    page_h: 0x80,
    tile_pitch: 0x40,
    tile_rows_shift: 7,
    entry: 0x0038_fed0,
    eight_bit: false,
};

const TEXTURE_T8: TextureKind = TextureKind {
    page: PAGE_T8,
    page_w: 0x80,
    page_h: 0x40,
    tile_pitch: 0x80,
    tile_rows_shift: 6,
    entry: 0x0039_0198,
    eight_bit: true,
};

/// Texture sides the swizzlers accept: `0x400 >> i` for `i` in `0..11`.
fn valid_side(v: i32) -> bool {
    (0..11).any(|i| 0x400 >> i == v)
}

/// `(v - 1) >> shift`, then one more: the number of tiles of `v` texels (`v - 1` is at least 0
/// for the validated sides).
fn tiles(v: i32, shift: u32) -> i32 {
    let m = v.wrapping_sub(1);
    let m = if m > -1 {
        m
    } else {
        v.wrapping_add((1 << shift) - 2)
    };
    (m >> shift).wrapping_add(1)
}

/// `v / 2` as the old body computes it (add the sign bit, shift).
fn half(v: i32) -> i32 {
    v.wrapping_add(((v as u32) >> 31) as i32) >> 1
}

/// Swizzle the `w` x `h` texture at `src` into `dst`; returns -1 for a side that is not a power
/// of two up to 0x400, else 0.
fn swizzle_texture(c: &mut Cpu, kind: TextureKind, w: i32, h: i32, src: u32, dst: u32) -> R<u64> {
    if !valid_side(w) || !valid_side(h) {
        return Ok(u64::MAX);
    }
    let nx = tiles(w, 7);
    let ny = tiles(h, kind.tile_rows_shift);
    let (srow, drow, nrows, drows) = if kind.eight_bit {
        let (srow, drow) = if nx == 1 { (w, w << 1) } else { (0x80, 0x100) };
        let (nrows, drows) = if ny == 1 { (h, half(h)) } else { (0x40, 0x20) };
        (srow, drow, nrows, drows)
    } else {
        let (srow, drows) = if nx == 1 {
            (half(w), w >> 2)
        } else {
            (0x40, 0x20)
        };
        let (nrows, drow) = if ny == 1 { (h, h << 1) } else { (0x80, 0x100) };
        (srow, drow, nrows, drows)
    };
    let (src_stride, dst_stride) = if kind.eight_bit {
        (
            srow.wrapping_mul(nx << 6),
            drow.wrapping_mul(drows).wrapping_mul(nx),
        )
    } else {
        (srow.wrapping_mul(nx << 7), drow.wrapping_mul(nx << 5))
    };
    let mut tile = vec![0u8; BUFFER_BYTES];
    let mut out = vec![0u8; BUFFER_BYTES];
    for i in 0..ny {
        let src_row = src.wrapping_add(src_stride.wrapping_mul(i) as u32);
        let dst_row = dst.wrapping_add(dst_stride.wrapping_mul(i) as u32);
        for j in 0..nx {
            let mut from = src_row.wrapping_add(srow.wrapping_mul(j) as u32);
            for k in 0..nrows.max(0) as u32 {
                for b in 0..srow.max(0) as u32 {
                    let at = (k * kind.tile_pitch + b) as usize;
                    if let Some(t) = tile.get_mut(at) {
                        *t = c.lbu(from.wrapping_add(b)) as u8;
                    }
                }
                from = from.wrapping_add(srow.wrapping_mul(nx) as u32);
            }
            let ok = swizzle_page(
                c,
                kind.page,
                kind.page_w,
                kind.page_h,
                |_, at| tile.get(at as usize).copied().unwrap_or(0),
                |_, at, v| {
                    if let Some(o) = out.get_mut(at as usize) {
                        *o = v;
                    }
                },
            );
            if !ok {
                (c.hooks.fatal)(
                    c,
                    kind.entry,
                    "TexMan_SwizzleT*: block id outside the 32 page slots",
                );
                return Err(Unwound);
            }
            let mut to = dst_row.wrapping_add(drow.wrapping_mul(j) as u32);
            for k in 0..drows.max(0) as u32 {
                for b in 0..drow.max(0) as u32 {
                    let v = out.get((k * 0x100 + b) as usize).copied().unwrap_or(0);
                    c.sb(to.wrapping_add(b), v as u64);
                }
                to = to.wrapping_add(drow.wrapping_mul(nx) as u32);
            }
        }
    }
    Ok(0)
}

/// `int TexMan_SwizzleT4(TexMan* self, int w, int h, uchar* src, uchar* dst)` (0x0038fed0):
/// swizzle a whole 4-bit texture tile by tile. Returns -1 for an unsupported size, else 0.
pub fn tex_man_swizzle_t4(c: &mut Cpu, w: u32, h: u32, src: u32, dst: u32) -> R<u64> {
    swizzle_texture(c, TEXTURE_T4, w as i32, h as i32, src, dst)
}

/// `int TexMan_SwizzleT8(TexMan* self, int w, int h, uchar* src, uchar* dst)` (0x00390198):
/// the 8-bit twin (tiles of 128x64 texels). Returns -1 for an unsupported size, else 0.
pub fn tex_man_swizzle_t8(c: &mut Cpu, w: u32, h: u32, src: u32, dst: u32) -> R<u64> {
    swizzle_texture(c, TEXTURE_T8, w as i32, h as i32, src, dst)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn finish(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_tex_man_swizzle_t4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_swizzle_t4(c, arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    finish(c, ra, r);
}

fn a_tex_man_swizzle_t8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_swizzle_t8(c, arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    finish(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_fed0, a_tex_man_swizzle_t4, "TexMan_SwizzleT4"),
    (0x0039_0198, a_tex_man_swizzle_t8, "TexMan_SwizzleT8"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, SP, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3880;
    const MAGIC: u32 = 0x5e47_0001;
    /// Private fixture range `DATA + 0xd0_0000 .. DATA + 0xd4_0000`.
    const F: u32 = DATA + 0xd0_0000;
    const SRC: u32 = F;
    const DST: u32 = F + 0x2_0000;

    fn high64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_00416210__generated)
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_0041605c__generated)
    }

    /// The page swizzlers are boundary-tested against their generated bodies in `lightman_4`;
    /// here the old whole-texture body runs them as the typed pages.
    fn fake_page_t4(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_page_t4),
                ssx3_ee::s12::f_0038f9c0__generated,
            );
        }
        fakes::fold(c, crate::lightman_4::a_tex_man_swizzle_t4_page)
    }

    fn fake_page_t8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_page_t8),
                ssx3_ee::s12::f_0038fc48__generated,
            );
        }
        fakes::fold(c, crate::lightman_4::a_tex_man_swizzle_t8_page)
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F9C0),
                fake_page_t4,
                prev_cell(fake_page_t4),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038FC48),
                fake_page_t8,
                prev_cell(fake_page_t8),
            );
        });
    }

    /// Texture sizes: one tile and several, widths/heights below and above 128, a size that is
    /// not a power of two (the -1 return, on the width and on the height), and zero.
    const SIZES: [(i32, i32); 12] = [
        (128, 128),
        (256, 128),
        (128, 256),
        (256, 256),
        (64, 32),
        (32, 64),
        (16, 16),
        (1, 1),
        (512, 128),
        (96, 64),
        (64, 96),
        (0, 64),
    ];

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        install_fakes();
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        crate::difftest::elf_image(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        // `PAGE_T4`'s and `PAGE_T8`'s tables of 32 block numbers: permutations, as in the game (any
        // other number halts).
        for (table, step) in [
            (0x0044_bfe0, 5),
            (0x0044_c060, 13),
            (0x0044_c0e0, 21),
            (0x0044_c160, 29),
        ] {
            for i in 0..32 {
                c.bus.write32(table + 4 * i, (i * step + seed) % 32);
            }
        }
        fill(c, &mut r, SRC, 0x2_0000 / 4);
        fill(c, &mut r, DST, 0x1_8000 / 4);
        let (w, h) = SIZES[(seed % 12) as usize];
        c.g[A0][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.g[A1][0] = sx(w as u32);
        c.g[A2][0] = sx(h as u32);
        c.g[A3][0] = high64(&mut r) | SRC as u64;
        c.g[T0][0] = high64(&mut r) | DST as u64;
    }

    /// Branches reached over the 48 seeds: one and several tiles across and down, the single-
    /// column and single-row geometry (`srow`/`drows`/`nrows`/`drow` from the sizes) and the
    /// multi-tile constants, the stale tile rows between tiles, the -1 return for a width and
    /// for a height that is not a power of two, and a zero width. The page calls run as the
    /// typed pages under `fakes::fold`.
    #[test]
    fn tex_man_swizzle_t4_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_0038fed0__generated,
            a_tex_man_swizzle_t4,
            48,
            &|c, seed| setup(c, seed, 0x0038_fed0),
            fakes::kernel_map,
            // The old frame is 0x40d0 bytes: the tile and output buffers lie below the
            // boundary oracle's own stack window.
            &[SP - 0x5000..SP],
        );
    }

    #[test]
    fn tex_man_swizzle_t8_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00390198__generated,
            a_tex_man_swizzle_t8,
            48,
            &|c, seed| setup(c, seed, 0x0039_0198),
            fakes::kernel_map,
            &[SP - 0x5000..SP],
        );
    }
}
