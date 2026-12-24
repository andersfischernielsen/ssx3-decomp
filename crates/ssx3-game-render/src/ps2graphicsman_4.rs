//! `ps2graphicsman_4` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-ps2graphicsman-4`): `TexMan_EmitTex0` and `TexMan_EvictTexture`.
//!
//! The texture manager, its texture-info records, the bound-texture/bound-CLUT words and the
//! caller's GIF/DMA packet stream stay in guest RAM at their real layouts, reached through the
//! named field offsets below. `TexMan_EmitTex0` replaces the old page-size jump-table lookups
//! with the equivalent pixel-format switch and builds the packet words in typed locals.
//! `TexMan_EvictTexture` calls the still-legacy `VramHeap_FreeTextureBlocks` by address through
//! [`gcall`] with both arguments it takes.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! jump-table reads and `jump_out` on corrupt table entries (unreachable with the real tables),
//! the incidental `v0` leftovers of void paths (the evict body's `-1` return is kept), and
//! event back-edge delivery in `TexMan_EvictTexture`'s two-iteration loop at 60 Hz. Kernel
//! services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `VramHeap_FreeTextureBlocks(VramHeap* heap, int texId)` (0x366e30).
const VRAM_HEAP_FREE_TEXTURE_BLOCKS: u32 = 0x0036_6e30;

// --- Texture manager and `tTexInfo` layouts. ---------------------------------------------------

/// `cTextureMan`: `tex` record pointer array at `+0x8`, bound context textures at `+0x1f4c`
/// (two words) and the bound CLUT texture at `+0x1f54`.
const TEXMAN_TEX: u32 = 0x0008;
const TEXMAN_BOUND_TEX: u32 = 0x1f4c;
const TEXMAN_BOUND_CLUT: u32 = 0x1f54;
const TEXMAN_MAIN_HEAP: u32 = 0x1f60;
const TEXMAN_TEMP_HEAP: u32 = 0x4350;

/// `tTexInfo` fields.
const TEXINFO_FORMAT: u32 = 0x0c;
const TEXINFO_BPP: u32 = 0x18;
const TEXINFO_MIPS: u32 = 0x24;
const TEXINFO_TBP: u32 = 0x28;
const TEXINFO_CBP: u32 = 0x2c;
const TEXINFO_TEX0: u32 = 0x38;
const TEXINFO_TEX1: u32 = 0x40;
const TEXINFO_MIPTBP1: u32 = 0x48;
const TEXINFO_MIPTBP2: u32 = 0x50;

/// `tTexInfo::kNoVRAM`.
const NO_VRAM: u32 = 0xffff_ffff;
/// `GM_TEXEL_INDEX8`: 8-bit palette textures use the temp heap and 16-word units.
const FORMAT_INDEX8: u32 = 9;

/// GIF register ids for TEX0/TEX1/MIPTBP1/MIPTBP2/TEX2 in context 0 and 1.
const R_TEX0: [u64; 2] = [0x06, 0x07];
const R_TEX1: [u64; 2] = [0x14, 0x15];
const R_MIP1: [u64; 2] = [0x34, 0x35];
const R_MIP2: [u64; 2] = [0x36, 0x37];
const R_TEX2: [u64; 2] = [0x16, 0x17];

/// Loop head of `TexMan_EvictTexture`'s bound-texture clear.
const EVICT_LOOP_HEAD: u32 = 0x0036_90f8;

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
fn rd64(c: &mut Cpu, a: u32) -> u64 {
    c.ld(a)
}

/// GS page size `(width, height)` in texels for a pixel format's bits per pixel: 4 bpp
/// 128x128, 8 bpp 128x64, 15/16 bpp 64x64, everything else 64x32.
fn tex_page_dims(bpp: i32) -> (i32, i32) {
    match bpp {
        4 => (0x80, 0x80),
        8 => (0x80, 0x40),
        15 | 16 => (0x40, 0x40),
        _ => (0x40, 0x20),
    }
}

/// VRAM blocks (`2^shift`-byte units, `shift` 6 for format 9 else 8) of mip level `level`:
/// clamp each power-of-two level dimension to its GS page minimum, multiply by the bits per
/// pixel, divide by 8 (signed truncation), round up to a 256-byte multiple and shift. All
/// intermediate products are 32-bit wrapping signed products, as the old `mult` sequence left
/// them.
fn tex_level_blocks(tw: u32, th: u32, level: u32, bpp: i32, shift: u32) -> i32 {
    let (pw, ph) = tex_page_dims(bpp);
    let w = (1i32 << tw) >> level;
    let h = (1i32 << th) >> level;
    let max_w = w.max(pw);
    let max_h = h.max(ph);
    let total = max_w.wrapping_mul(max_h).wrapping_mul(bpp);
    let q = total / 8;
    let rounded = q.wrapping_add((q.wrapping_neg() as u32 & 0xff) as i32);
    rounded >> shift
}

/// The mip-level dimensions extracted from `TEX0` (`TW` bits 26..29, `TH` bits 30..33).
#[inline]
fn tex_dims(mtex0: u64) -> (u32, u32) {
    (((mtex0 >> 26) & 0xf) as u32, ((mtex0 >> 30) & 0xf) as u32)
}

/// The three mip-level base pointers packed into `MIPTBP1`/`MIPTBP2`: each is a sign-extended
/// 32-bit word at bit 0, 20 and 40.
fn pack_miptbp(base: u64, a: i32, b: i32, c: i32) -> u64 {
    base | (a as i64 as u64) | ((b as i64 as u64) << 20) | ((c as i64 as u64) << 40)
}

// --- TexMan_EmitTex0 (0x368970). ---------------------------------------------------------------

/// `void TexMan_EmitTex0(cTextureMan* self, int idx, int slot, ulong** dma)` (0x368970): bind
/// texture `idx` to TEX slot `slot` (context 0/1) and append the GIF packet to the DMA stream.
/// When the slot already holds `idx`: if the same texture's CLUT is loaded nothing is written;
/// otherwise, when the texture has a CLUT, a two-register TEX2 CLUT load is appended. When the
/// slot holds another texture, the bound id is updated and a packet with the initial DMA/VIF
/// tags, optional MIPTBP1 (mip levels 1..3) and MIPTBP2 (4..6), TEX1 and TEX0 (with TBP/CBP) is
/// written; `boundClut` is updated when the texture has a CLUT.
pub fn texman_emit_tex0(c: &mut Cpu, this: u32, idx: u64, slot: u64, dma: u32) {
    let bound_addr = this
        .wrapping_add(TEXMAN_BOUND_TEX)
        .wrapping_add((slot as u32).wrapping_shl(2));
    let old_bound = c.lw(bound_addr);
    let mut p = c.lw(dma) as u32;

    if old_bound == idx {
        let bound_clut = c.lw(this.wrapping_add(TEXMAN_BOUND_CLUT));
        if bound_clut != old_bound {
            let rec = c.lw(this
                .wrapping_add((old_bound as u32).wrapping_shl(2))
                .wrapping_add(TEXMAN_TEX)) as u32;
            let caddr = c.lw(rec.wrapping_add(TEXINFO_CBP));
            if (caddr as i64) >= 0 {
                c.sw(this.wrapping_add(TEXMAN_BOUND_CLUT), old_bound);
                c.sd(p, 0x1000_0003);
                c.sd(p.wrapping_add(0x18), 0x5000_0002u64 << 32);
                c.sd(p.wrapping_add(0x20), 0x1000_0000_0000_8001u64);
                c.sd(p.wrapping_add(0x28), 0xe);
                c.sd(p.wrapping_add(0x08), 0);
                c.sd(p.wrapping_add(0x10), 0);
                let caddr = c.lw(rec.wrapping_add(TEXINFO_CBP));
                let tex0 = rd64(c, rec.wrapping_add(TEXINFO_TEX0));
                c.sd(p.wrapping_add(0x38), R_TEX2[(slot != 0) as usize]);
                c.sd(p.wrapping_add(0x30), tex0 | (caddr << 37));
                p = p.wrapping_add(0x40);
            }
        }
    } else {
        c.sw(bound_addr, idx);
        let rec = c.lw(this
            .wrapping_add((idx as u32).wrapping_shl(2))
            .wrapping_add(TEXMAN_TEX)) as u32;
        let format = rd32(c, rec.wrapping_add(TEXINFO_FORMAT));
        let shift: u32 = if format == FORMAT_INDEX8 { 6 } else { 8 };
        let n_sel = (slot != 0) as usize;

        let mips = c.lw(rec.wrapping_add(TEXINFO_MIPS));
        let n: u64 = if (mips as i64) >= 4 {
            4
        } else if (mips as i64) >= 1 {
            3
        } else {
            2
        };
        c.sd(p, 0x1000_0000 | (n + 2));
        c.sd(p.wrapping_add(0x18), ((n + 1) | 0x5000_0000) << 32);
        c.sd(p.wrapping_add(0x20), (n | 0x8000) | (0x8000u64 << 45));
        c.sd(p.wrapping_add(0x28), 0xe);
        c.sd(p.wrapping_add(0x08), 0);
        c.sd(p.wrapping_add(0x10), 0);
        p = p.wrapping_add(0x30);

        let mips_after = c.lw(rec.wrapping_add(TEXINFO_MIPS));
        if (mips_after as i64) > 0 {
            // Levels 0..2: TEX0 and bpp are read at the start of the mip group; level 2's
            // dimensions come from the TEX0 re-read the old level-1 block makes.
            let mtex0_a = rd64(c, rec.wrapping_add(TEXINFO_TEX0));
            let bpp_a = c.lw(rec.wrapping_add(TEXINFO_BPP)) as u32 as i32;
            let (tw_a, th_a) = tex_dims(mtex0_a);
            let tbp0 = c.lw(rec.wrapping_add(TEXINFO_TBP)) as u32 as i32;
            let tbp1 = tbp0.wrapping_add(tex_level_blocks(tw_a, th_a, 0, bpp_a, shift));
            let mtex0_b = rd64(c, rec.wrapping_add(TEXINFO_TEX0));
            let (tw_b, th_b) = tex_dims(mtex0_b);
            let tbp2 = tbp1.wrapping_add(tex_level_blocks(tw_a, th_a, 1, bpp_a, shift));
            let tbp3 = tbp2.wrapping_add(tex_level_blocks(tw_b, th_b, 2, bpp_a, shift));

            let miptbp1 = rd64(c, rec.wrapping_add(TEXINFO_MIPTBP1));
            let mip1 = pack_miptbp(miptbp1, tbp1, tbp2, tbp3);
            c.sd(p.wrapping_add(0x08), R_MIP1[n_sel]);
            c.sd(p, mip1);
            let mips3 = c.lw(rec.wrapping_add(TEXINFO_MIPS));
            p = p.wrapping_add(0x10);

            if (mips3 as i64) >= 4 {
                let mtex0_c = rd64(c, rec.wrapping_add(TEXINFO_TEX0));
                let bpp_c = c.lw(rec.wrapping_add(TEXINFO_BPP)) as u32 as i32;
                let (tw_c, th_c) = tex_dims(mtex0_c);
                let tbp4 = tbp3.wrapping_add(tex_level_blocks(tw_c, th_c, 3, bpp_c, shift));
                let mtex0_d = rd64(c, rec.wrapping_add(TEXINFO_TEX0));
                let (tw_d, th_d) = tex_dims(mtex0_d);
                let tbp5 = tbp4.wrapping_add(tex_level_blocks(tw_c, th_c, 4, bpp_c, shift));
                let tbp6 = tbp5.wrapping_add(tex_level_blocks(tw_d, th_d, 5, bpp_c, shift));

                let miptbp2 = rd64(c, rec.wrapping_add(TEXINFO_MIPTBP2));
                let mip2 = pack_miptbp(miptbp2, tbp4, tbp5, tbp6);
                c.sd(p.wrapping_add(0x08), R_MIP2[n_sel]);
                c.sd(p, mip2);
                p = p.wrapping_add(0x10);
            }
        }

        let tex1 = rd64(c, rec.wrapping_add(TEXINFO_TEX1));
        c.sd(p.wrapping_add(0x08), R_TEX1[n_sel]);
        c.sd(p, tex1);
        let caddr = c.lw(rec.wrapping_add(TEXINFO_CBP));
        let cbp = if (caddr as i64) < 0 {
            0
        } else {
            c.sw(this.wrapping_add(TEXMAN_BOUND_CLUT), idx);
            caddr
        };
        let texaddr = c.lw(rec.wrapping_add(TEXINFO_TBP));
        let tex0 = rd64(c, rec.wrapping_add(TEXINFO_TEX0));
        let combined = texaddr | (cbp << 37);
        c.sd(p.wrapping_add(0x18), R_TEX0[n_sel]);
        c.sd(p.wrapping_add(0x10), tex0 | combined);
        p = p.wrapping_add(0x20);
    }
    c.sw(dma, p as u64);
}

// --- TexMan_EvictTexture (0x369098). -----------------------------------------------------------

/// `void TexMan_EvictTexture(TexMan* gm, int idx)` (0x369098): if texture `idx` has a VRAM
/// block (`TBP != -1`), free its blocks from the temp heap (`format == 9`, `gm+0x4350`) or the
/// main heap (`gm+0x1f60`), then clear both bound context textures and the bound CLUT to -1.
/// Returns the full 64-bit `-1` the old epilogue leaves in `v0`.
pub fn texman_evict_texture(c: &mut Cpu, this: u32, idx: u32) -> R<u64> {
    let rec = c.lw(this
        .wrapping_add(idx.wrapping_shl(2))
        .wrapping_add(TEXMAN_TEX)) as u32;
    let state = c.lw(rec.wrapping_add(TEXINFO_TBP));
    if state != u64::MAX {
        let format = c.lw(rec.wrapping_add(TEXINFO_FORMAT));
        let heap_off = if format == FORMAT_INDEX8 as u64 {
            TEXMAN_TEMP_HEAP
        } else {
            TEXMAN_MAIN_HEAP
        };
        gcall(
            c,
            VRAM_HEAP_FREE_TEXTURE_BLOCKS,
            [this.wrapping_add(heap_off), idx],
        )?;
    }
    wr32(c, this.wrapping_add(TEXMAN_BOUND_TEX + 4), NO_VRAM);
    if event_due(c) {
        deliver_event_here(c, EVICT_LOOP_HEAD);
    }
    wr32(c, this.wrapping_add(TEXMAN_BOUND_TEX), NO_VRAM);
    wr32(c, this.wrapping_add(TEXMAN_BOUND_CLUT), NO_VRAM);
    Ok(u64::MAX)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_texman_emit_tex0(c: &mut Cpu) {
    texman_emit_tex0(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg(c, 3));
    ret(c);
}

fn a_texman_evict_texture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = texman_evict_texture(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_8970, a_texman_emit_tex0, "TexMan_EmitTex0"),
    (0x0036_9098, a_texman_evict_texture, "TexMan_EvictTexture"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row
    /// `ps2graphicsman_4`).
    const GATE: u32 = DATA + 0x3b00;
    const MAGIC: u32 = 0x5e25_0041;

    /// This module's private fixture block: `DATA+0x1700000..DATA+0x1740000`.
    const F: u32 = DATA + 0x170_0000;
    const TXMAN: u32 = F + 0x1000;
    const DMA_PTR: u32 = F + 0x8000;
    const PACKET: u32 = F + 0x9000;
    const RECORDS: u32 = F + 0x10000;
    const RECORD_STRIDE: u32 = 0x80;

    const EMIT_TEX0: u32 = 0x0036_8970;
    const EVICT_TEXTURE: u32 = 0x0036_9098;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    /// The six page-size jump tables `TexMan_EmitTex0` reads from `.rodata` (at
    /// `0x492340 + 0x80 * level`), with the real image's case targets.
    fn write_page_tables(c: &mut Cpu) {
        let bases = [
            0x0036_8ad4u32,
            0x0036_8ba4,
            0x0036_8c74,
            0x0036_8d80,
            0x0036_8e4c,
            0x0036_8f1c,
        ];
        for (level, base) in bases.into_iter().enumerate() {
            let table = 0x0049_2340 + 0x80 * level as u32;
            for i in 0..29u32 {
                let target = match i {
                    0 => base,
                    4 => base + 0xc,
                    11 | 12 => base + 0x18,
                    _ => base + 0x24,
                };
                put32(c, table + 4 * i, target);
            }
        }
    }

    fn emit_tex0_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ EMIT_TEX0 as u64, 0);
        c.pc = EMIT_TEX0;
        c.g[RA][0] = sx(crate::difftest::RA);
        write_page_tables(c);

        let idx = (r.next_u32() % 8) as u32;
        let idx_full = if seed % 13 == 0 {
            (0xdead_beefu64 << 32) | idx as u64
        } else {
            idx as u64
        };
        let slot_low = (r.next_u32() & 1) as u32;
        let slot_full = if seed % 17 == 0 {
            ((r.next_u32() as u64) << 32) | slot_low as u64
        } else {
            slot_low as u64
        };

        for i in 0..10u32 {
            let tex = RECORDS + i * RECORD_STRIDE;
            put32(c, TXMAN + TEXMAN_TEX + 4 * i, tex);
        }
        for i in 0..10u32 {
            let tex = RECORDS + i * RECORD_STRIDE;
            fill(c, &mut r, tex, 0x58 / 4);
            let format = if seed % 3 == 0 {
                FORMAT_INDEX8
            } else {
                r.next_u32() % 0x10
            };
            put32(c, tex + TEXINFO_FORMAT, format);
            let bpp = match seed % 8 {
                0 => 4,
                1 => 8,
                2 => 15,
                3 => 16,
                4 => 32,
                5 => r.next_u32() % 40,
                6 => 3,
                _ => 0xffff_ffff,
            };
            put32(c, tex + TEXINFO_BPP, bpp);
            let mips = match (seed / 3) % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 5,
                6 => 7,
                _ => 0xffff_ffff,
            };
            put32(c, tex + TEXINFO_MIPS, mips);
            let tbp = if seed % 11 == 0 {
                0xffff_fff0
            } else {
                r.next_u32() & 0x3fff
            };
            put32(c, tex + TEXINFO_TBP, tbp);
            let cbp = if r.next_u32() & 1 == 0 {
                r.next_u32() & 0x3fff
            } else {
                0xffff_fff0
            };
            put32(c, tex + TEXINFO_CBP, cbp);
            let tw = r.next_u32() % 16;
            let th = r.next_u32() % 16;
            let tex0 = (full64(&mut r) & !((0xfu64 << 26) | (0xfu64 << 30)))
                | ((tw as u64) << 26)
                | ((th as u64) << 30);
            c.bus.write64(tex + TEXINFO_TEX0, tex0);
            c.bus.write64(tex + TEXINFO_TEX1, full64(&mut r));
            c.bus.write64(tex + TEXINFO_MIPTBP1, full64(&mut r));
            c.bus.write64(tex + TEXINFO_MIPTBP2, full64(&mut r));
        }

        // Equal-binding seeds: 0/4 have the same CLUT loaded; 1/5 differ, with seed 1's caddr
        // resident (CLUT packet) and seed 5's negative (nothing written). Others bind a new id.
        let selected = RECORDS + idx * RECORD_STRIDE;
        let cbp = match seed % 8 {
            1 | 0 | 4 => r.next_u32() & 0x3fff,
            5 => 0xffff_fff0,
            _ => {
                if r.next_u32() & 1 == 0 {
                    r.next_u32() & 0x3fff
                } else {
                    0xffff_fff0
                }
            }
        };
        put32(c, selected + TEXINFO_CBP, cbp);

        let equal = seed % 4 < 2;
        let bound = if equal { idx as u64 } else { (idx + 1) as u64 };
        put32(c, TXMAN + TEXMAN_BOUND_TEX + 4 * slot_low, bound as u32);
        put32(
            c,
            TXMAN + TEXMAN_BOUND_TEX + 4 * (slot_low ^ 1),
            r.next_u32() % 8,
        );
        let bound_clut = if seed % 8 == 0 || seed % 8 == 4 {
            idx
        } else {
            idx + 2
        };
        put32(c, TXMAN + TEXMAN_BOUND_CLUT, bound_clut);

        put32(c, DMA_PTR, PACKET);
        fill(c, &mut r, PACKET, 0x80 / 4);
        c.g[A0][0] = sx(TXMAN);
        c.g[A1][0] = idx_full;
        c.g[A2][0] = slot_full;
        c.g[A3][0] = high_bits(&mut r, seed / 3) | DMA_PTR as u64;
    }

    fn old_emit_tex0(c: &mut Cpu) {
        ssx3_ee::s12::f_00368970__generated(c);
    }

    fn new_emit_tex0(c: &mut Cpu) {
        a_texman_emit_tex0(c);
    }

    // --- TexMan_EmitTex0. ---------------------------------------------------------------------
    // Leaf (no calls). Branches reached: same context/bound id with CLUT already loaded (no
    // write), CLUT stale with a resident caddr (TEX2 packet) and negative caddr (no write);
    // new binding for slot 0/1, format 9 (shift 6) and other (shift 8), mip counts 0, 1..3
    // (MIPTBP1) and >=4 (MIPTBP1+MIPTBP2), bpp 4/8/15/16/32, out-of-range/other values and
    // high-bit values (page default), TW/TH 0..15, TBP/CBP negative and positive, noncanonical
    // idx high bits (bound equality fails) and slot high bits with low32 0/1. The old corrupt
    // jump-table `jump_out` branch is not reached because the real image table targets are
    // installed.

    #[test]
    fn texman_emit_tex0_boundary() {
        fakes::boundary_mapped(
            old_emit_tex0,
            new_emit_tex0,
            480,
            &|c, seed| emit_tex0_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_EvictTexture. -----------------------------------------------------------------
    // Branches reached: record state -1 (no free call), other state with format != 9 (main
    // heap call) and format == 9 (temp heap call), both followed by clearing +0x1f50, +0x1f4c
    // and +0x1f54; incoming idx high bits ignored by the record lookup. The loop's event check
    // is not due at 60 Hz.

    fn fake_vram_free_texture_blocks(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_vram_free_texture_blocks),
                ssx3_ee::s12::f_00366e30__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, VRAM_HEAP_FREE_TEXTURE_BLOCKS, ra);
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00366E30),
            fake_vram_free_texture_blocks,
            prev_cell(fake_vram_free_texture_blocks),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn evict_texture_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ EVICT_TEXTURE as u64, 0);
        c.pc = EVICT_TEXTURE;
        c.g[RA][0] = sx(crate::difftest::RA);
        arm(c);

        let idx = 1 + r.next_u32() % 7;
        for i in 0..9u32 {
            let rec = RECORDS + i * RECORD_STRIDE;
            put32(c, TXMAN + TEXMAN_TEX + 4 * i, rec);
            fill(c, &mut r, rec, 0x58 / 4);
            put32(
                c,
                rec + TEXINFO_TBP,
                if (seed + i) % 4 == 0 {
                    NO_VRAM
                } else {
                    (r.next_u32() & 0x7fff_ffff) | 1
                },
            );
            put32(
                c,
                rec + TEXINFO_FORMAT,
                if (seed + i) % 4 == 1 {
                    FORMAT_INDEX8
                } else {
                    r.next_u32() % 9
                },
            );
        }
        fill(c, &mut r, TXMAN + 0x1f40, 0x20 / 4);
        let rec = RECORDS + idx * RECORD_STRIDE;
        put32(
            c,
            rec + TEXINFO_TBP,
            if seed % 4 == 0 {
                NO_VRAM
            } else {
                (r.next_u32() & 0x7fff_ffff) | 1
            },
        );
        let format = match seed % 4 {
            1 | 3 => FORMAT_INDEX8,
            _ => r.next_u32() % 9,
        };
        put32(c, rec + TEXINFO_FORMAT, format);

        c.g[A0][0] = sx(TXMAN);
        c.g[A1][0] = if seed % 5 == 0 {
            high_bits(&mut r, seed / 5) | idx as u64
        } else {
            idx as u64
        };
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    fn old_evict_texture(c: &mut Cpu) {
        ssx3_ee::s12::f_00369098__generated(c);
    }

    fn new_evict_texture(c: &mut Cpu) {
        a_texman_evict_texture(c);
    }

    #[test]
    fn texman_evict_texture_boundary() {
        fakes::boundary(old_evict_texture, new_evict_texture, 96, &|c, seed| {
            evict_texture_setup(c, seed)
        });
    }
}
