//! `lightman_4` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-lightman-4`): the 2D rectangle/line/sprite draws, the GIF chain starter, the
//! font constructor and the 4-bit block swizzler.
//!
//! Guest objects, manager chains and renderer vtables stay in guest RAM at their original
//! layouts, reached through named offsets. Calls into code that is still register-level stay
//! `call_full`/`gvcall` calls by address with whole 64-bit lanes where the old body leaves them
//! live, so the call logs match the generated twins'. The renderer's 2D draws build their
//! vertices (and the sprite its rect) in lent guest memory (`scratch::lend`) for the one draw
//! call that reads them; the sprite's colour copy is a Rust value.
//!
//! Floats: the 2D colour scaling (`* 255.0f` / `* 128.0f` / `* 128.0f`) and its `cvt.w.s`
//! conversion go through [`FpuF32`] in the old operation order; the UV and position words are
//! moved as raw bits (the UV flip is a `mov.s` register move). `Font_ctor` does no float
//! arithmetic; it writes constant float words.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent vertices and rect), event back-edge delivery timing in the fixed-count loops
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due),
//! LO/HI scratch of the texture-page address arithmetic, and stale argument registers for
//! callees that ignore them. Kernel services: none.
//!
//! `TexMan_SwizzleT4Page` (0x0038f9c0) and `TexMan_SwizzleT8Page` (0x0038fc48) swizzle one page
//! of texels through the block x/y maps built from the id tables in the game image. The two
//! `0x100`-byte block buffers, the block maps and the nibble/byte swizzles are Rust values
//! (`swizzle_page`, with owned `swizzle_t4_block_value` / `swizzle_t8_block_value` cores that read
//! the swizzle tables from guest RAM); only the page's source and destination texels are guest
//! reads and writes (closures over guest memory, or over the whole-texture swizzlers' Rust
//! buffers in `lightman_5`). The old bodies' `memset` and block-swizzler calls on stack scratch
//! have no effect outside it and are not made.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr, gvcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::waits::{At, pass_scanline};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::Font;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `Font_Load(font, name, flags)` (0x0039_1708).
const FONT_LOAD: u32 = 0x0039_1708;
/// `Render2D_DrawQuad(ctx, vertices, rect)` (0x0038_e118).
const RENDER2D_DRAW_QUAD: u32 = 0x0038_e118;
/// `Render2D_DrawQuadRot90(ctx, vertices, rect)` (0x0038_e200).
const RENDER2D_DRAW_QUAD_ROT90: u32 = 0x0038_e200;

// --- Guest objects, layouts and constants. -----------------------------------------------------

/// `gp + 0x2a90`: `cGraphicsMan_TheGraphicsMan`.
const GP_GRAPHICS_MAN: u32 = 0x2a90;
/// `cPS2GraphicsMan` secondary vtable pointer.
const GFX_VTABLE: u32 = 0x10d8;
/// `cPS2GraphicsMan` vtable slots: tri strip (71, `+0x238`) and line strip (73, `+0x248`).
const SLOT_DRAW_TRI_STRIP: u32 = 71;
const SLOT_DRAW_LINE_STRIP: u32 = 73;

/// `tBxVertex` (0x30 bytes): stq, colour r/g/b/a, position xyzw.
const VERTEX_SIZE: u32 = 0x30;
const VERTEX_S: u32 = 0x00;
const VERTEX_T: u32 = 0x04;
const VERTEX_Q: u32 = 0x08;
const VERTEX_PAD: u32 = 0x0c;
const VERTEX_R: u32 = 0x10;
const VERTEX_G: u32 = 0x14;
const VERTEX_B: u32 = 0x18;
const VERTEX_A: u32 = 0x1c;
const VERTEX_POS: u32 = 0x20;
const VERTEX_POS_Y: u32 = 0x24;
const VERTEX_POS_Z: u32 = 0x28;
const VERTEX_POS_W: u32 = 0x2c;

/// `1.0f` as raw bits.
const ONE_BITS: u32 = 0x3f80_0000;

/// `Dma_SendGifChain` registers: GIF mode, channel 2 TADR/CHCR.
const GIF_MODE: u32 = 0x1000_3010;
const GIF_TADR: u32 = 0x1000_a030;
const GIF_CHCR: u32 = 0x1000_a000;
const CHCR_STR: u32 = 0x100;
/// The wait bound (about a second of scanlines).
const WAIT_LINES: u32 = 263 * 60;

/// `TexMan_SwizzleT4Block`: the 4-bit nibble table (`D_0044B9E0`).
const SWIZZLE_T4_TABLE: u32 = 0x0044_b9e0;
/// `TexMan_SwizzleT8Block`: the 128-word byte table and its geometry.
const SWIZZLE_T8_TABLE: u32 = 0x0044_bde0;
/// Texel block buffers are 16 rows of 16 bytes.
const BLOCK_BYTES: usize = 0x100;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

/// Read eight bytes without alignment requirements (the old `ldl`/`ldr` pair).
#[inline]
fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).read_u64_unaligned(c)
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

// --- Render2D_DrawFilledRect (0x0038ec40). -----------------------------------------------------

/// `void Render2D_DrawFilledRect(void *self, const float p0[2], const float p1[2],
/// const float colour[4], float z)` (0x38ec40): build the four untextured strip vertices
/// `(p0..p1, z, 1)` with colour `{a, r, g, b}` scaled by `{128, 255, 255, 255}` and UVs
/// `(0,0)..(1,1)` in lent guest memory, then submit them through the renderer's
/// `RenderTriStrip(4, verts, 0)` slot (71). Returns the callee's whole `v0`.
pub fn render2d_draw_filled_rect(c: &mut Cpu, p0: u32, p1: u32, colour: u32, z: FpuF32) -> R<u64> {
    lend(c, 4 * VERTEX_SIZE, |c, frame| {
        let byte_scale = FpuF32::from_f32(255.0);
        let alpha_scale = FpuF32::from_f32(128.0);
        let red = FpuF32(rd32(c, colour.wrapping_add(4))) * byte_scale;
        let green = FpuF32(rd32(c, colour.wrapping_add(8))) * byte_scale;
        let blue = FpuF32(rd32(c, colour.wrapping_add(0xc))) * byte_scale;
        let alpha = FpuF32(rd32(c, colour)) * alpha_scale;
        let x0 = FpuF32(rd32(c, p0));
        let y0 = FpuF32(rd32(c, p0.wrapping_add(4)));
        let r_word = red.to_i32() as u32;
        let g_word = green.to_i32() as u32;
        let b_word = blue.to_i32() as u32;
        let a_word = alpha.to_i32() as u32;
        // The old first qword of the vertex array keeps the stack's stale pad word and copies
        // it to all four vertices (the lent memory's stale word here).
        let pad = rd32(c, frame.wrapping_add(VERTEX_PAD));
        for i in 0..4u32 {
            let v = frame.wrapping_add(VERTEX_SIZE.wrapping_mul(i));
            wr32(c, v.wrapping_add(VERTEX_Q), ONE_BITS);
            wr32(c, v.wrapping_add(VERTEX_PAD), pad);
            wr32(c, v.wrapping_add(VERTEX_R), r_word);
            wr32(c, v.wrapping_add(VERTEX_G), g_word);
            wr32(c, v.wrapping_add(VERTEX_B), b_word);
            wr32(c, v.wrapping_add(VERTEX_A), a_word);
            wr32(c, v.wrapping_add(VERTEX_POS), x0.0);
            wr32(c, v.wrapping_add(VERTEX_POS_Y), y0.0);
            wr32(c, v.wrapping_add(VERTEX_POS_Z), z.0);
            wr32(c, v.wrapping_add(VERTEX_POS_W), ONE_BITS);
        }
        let x1 = FpuF32(rd32(c, p1));
        let y1 = FpuF32(rd32(c, p1.wrapping_add(4)));
        let v1 = frame.wrapping_add(VERTEX_SIZE);
        let v2 = frame.wrapping_add(VERTEX_SIZE.wrapping_mul(2));
        let v3 = frame.wrapping_add(VERTEX_SIZE.wrapping_mul(3));
        wr32(c, v1.wrapping_add(VERTEX_POS), x1.0);
        wr32(c, v3.wrapping_add(VERTEX_POS), x1.0);
        wr32(c, v3.wrapping_add(VERTEX_POS_Y), y1.0);
        wr32(c, v2.wrapping_add(VERTEX_POS_Y), y1.0);
        for i in 0..4u32 {
            let v = frame.wrapping_add(VERTEX_SIZE.wrapping_mul(i));
            let s = if i & 1 != 0 { ONE_BITS } else { 0 };
            let t = if i & 2 != 0 { ONE_BITS } else { 0 };
            wr32(c, v.wrapping_add(VERTEX_S), s);
            wr32(c, v.wrapping_add(VERTEX_T), t);
        }
        let renderer = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_GRAPHICS_MAN));
        gvcall(c, renderer, GFX_VTABLE, SLOT_DRAW_TRI_STRIP, &[4, frame, 0])?;
        Ok(c.g[V0][0])
    })
}

// --- Font_ctor (0x003915e8). -------------------------------------------------------------------

/// `Font* Font_ctor(Font* self, const char* name, int flags)` (0x3915e8): adopt the font with
/// its defaults ([`Font::reset`]), then call `Font_Load(self, name, flags)` and return `self`.
pub fn font_ctor(c: &mut Cpu, self_full: u64, name_full: u64, flags_full: u64) -> R<u64> {
    c.object::<Font>(self_full as u32).reset();
    call_full(
        c,
        FONT_LOAD,
        [self_full, name_full, flags_full, 0, 0, 0, 0, 0],
    )?;
    Ok(self_full)
}

// --- Dma_SendGifChain (0x00371f98). ------------------------------------------------------------

/// Wait for the GIF channel's start bit to clear, letting time pass for the hardware model and
/// halting after about a second of scanlines if it never does.
fn wait_gif_idle(c: &mut Cpu) -> R<()> {
    let mut lines = 0u32;
    while c.lw(GIF_CHCR) as u32 & CHCR_STR != 0 {
        if lines >= WAIT_LINES {
            let pc = c.pc;
            c.fatal(pc, "Dma_SendGifChain: the GIF channel stays busy");
            return Err(Unwound);
        }
        lines += 1;
        pass_scanline(c, At::Here);
    }
    Ok(())
}

/// `void Dma_SendGifChain(void* chain, int flags)` (0x371f98): set GIF mode, program channel 2's
/// chain address (`tadr` with the scratchpad bit when above `0x6fffffff`), start it in chain
/// mode (`0x144` when `flags & 1`, else `0x104`), waiting for idle before and/or after.
///
/// The busy spins (`while CHCR & 0x100`) are unreachable in the test harness, whose DMAC
/// completes transfers on start.
pub fn dma_send_gif_chain(c: &mut Cpu, tadr: u64, flags: u64) -> R<()> {
    if flags & 4 != 0 {
        wait_gif_idle(c)?;
    }
    c.sw(GIF_MODE, 4);
    let address = if tadr > 0x6fff_ffff {
        ((tadr as u32) & 0x3ff0) | 0x8000_0000
    } else {
        tadr as u32
    };
    c.sw(GIF_TADR, address as u64);
    let command = if flags & 1 != 0 { 0x144 } else { 0x104 };
    c.sw(GIF_CHCR, command);
    if flags & 2 != 0 {
        wait_gif_idle(c)?;
    }
    Ok(())
}

// --- Render2D_DrawLine (0x0038ed90). -----------------------------------------------------------

/// `void Render2D_DrawLine(void *self, const float p0[4], const float p1[4],
/// const float colour[4])` (0x38ed90): build two coloured vertices from the 16-byte `p0`/`p1`
/// quads and the colour, then submit them through the renderer's `DrawLineStrip(2, verts, 0)`
/// slot (73). Returns the callee's whole `v0`.
pub fn render2d_draw_line(c: &mut Cpu, p0: u32, p1: u32, colour: u32) -> R<u64> {
    lend(c, 2 * VERTEX_SIZE, |c, frame| {
        let byte_scale = FpuF32::from_f32(255.0);
        let alpha_scale = FpuF32::from_f32(128.0);
        let red = FpuF32(rd32(c, colour.wrapping_add(4))) * byte_scale;
        let green = FpuF32(rd32(c, colour.wrapping_add(8))) * byte_scale;
        let blue = FpuF32(rd32(c, colour.wrapping_add(0xc))) * byte_scale;
        let alpha = FpuF32(rd32(c, colour)) * alpha_scale;
        let r_word = red.to_i32() as u32;
        let g_word = green.to_i32() as u32;
        let b_word = blue.to_i32() as u32;
        let a_word = alpha.to_i32() as u32;
        // The old `lq`/`sq` pair copies the two 16-byte quadwords (addresses rounded down to 16).
        let pos0 = c.bus.read128(p0 & !15);
        let pos1 = c.bus.read128(p1 & !15);
        c.bus.write128(frame.wrapping_add(VERTEX_POS), pos0);
        let v1 = frame.wrapping_add(VERTEX_SIZE);
        c.bus.write128(v1.wrapping_add(VERTEX_POS), pos1);
        for v in [frame, v1] {
            wr32(c, v.wrapping_add(VERTEX_R), r_word);
            wr32(c, v.wrapping_add(VERTEX_G), g_word);
            wr32(c, v.wrapping_add(VERTEX_B), b_word);
            wr32(c, v.wrapping_add(VERTEX_A), a_word);
        }
        let renderer = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_GRAPHICS_MAN));
        gvcall(
            c,
            renderer,
            GFX_VTABLE,
            SLOT_DRAW_LINE_STRIP,
            &[2, frame, 0],
        )?;
        Ok(c.g[V0][0])
    })
}

// --- Render2D_DrawSprite (0x003a20a0). ---------------------------------------------------------

/// `void Render2D_DrawSprite(void* o, const float r[4], const float c[4], int flags)`
/// (0x3a20a0): copy the rect and colour, give up when the sprite texture id is negative, store the texture id at `((*gp-0x854)->+0xe84)->+0x10`, flip the two
/// UV axes by `flags` bits 0/1, build four 128-scaled-colour vertices and submit them through
/// `Render2D_DrawQuad` (0x38e118) or, when `flags & 4`, `Render2D_DrawQuadRot90` (0x38e200).
pub fn render2d_draw_sprite(c: &mut Cpu, o: u32, rect: u32, colour: u32, flags: u64) -> R<()> {
    // Rect copy (16 bytes, unaligned as the old ldl/ldr + sdl/sdr pair), lent to the draw below.
    let rect_lo = rd64_unaligned(c, rect);
    let rect_hi = rd64_unaligned(c, rect.wrapping_add(8));
    let tex = c.lw(o);
    // Colour copy (16 bytes, unaligned), taken before the texture store below.
    let colour_lo = rd64_unaligned(c, colour);
    let colour_hi = rd64_unaligned(c, colour.wrapping_add(8));
    if (tex as i64) < 0 {
        return Ok(());
    }
    let colour_words = [
        colour_lo as u32,
        (colour_lo >> 32) as u32,
        colour_hi as u32,
        (colour_hi >> 32) as u32,
    ];
    let gp = c.g[GP][0] as u32;
    let gfx = c.lw(gp.wrapping_sub(0x854)) as u32;
    let top = c.lw(gfx.wrapping_add(0xe84)) as u32;
    c.sh(top.wrapping_add(0x10), tex);

    let mut t0 = FpuF32(rd32(c, o.wrapping_add(0x0c)));
    let mut t1 = FpuF32(rd32(c, o.wrapping_add(0x18)));
    let mut s0 = FpuF32(rd32(c, o.wrapping_add(0x10)));
    let mut s1 = FpuF32(rd32(c, o.wrapping_add(0x14)));
    if flags & 1 != 0 {
        s0 = s1;
        s1 = FpuF32(rd32(c, o.wrapping_add(0x10)));
    }
    if flags & 2 != 0 {
        t0 = t1;
        t1 = FpuF32(rd32(c, o.wrapping_add(0x0c)));
    }

    let scale = FpuF32::from_f32(128.0);
    let [a, r, g, b] = colour_words.map(|w| (FpuF32(w) * scale).to_i32() as u32);
    let ctx = c.lw(gp.wrapping_sub(0x844));
    let target = if flags & 4 == 0 {
        RENDER2D_DRAW_QUAD
    } else {
        RENDER2D_DRAW_QUAD_ROT90
    };
    // The rect at `+0`, the four vertices at `+0x10`.
    lend(c, 0x10 + 4 * VERTEX_SIZE, |c, frame| -> R<()> {
        c.bus.write64(frame, rect_lo);
        c.bus.write64(frame.wrapping_add(8), rect_hi);
        let verts = frame.wrapping_add(0x10);
        for i in 0..4u32 {
            let v = verts.wrapping_add(VERTEX_SIZE.wrapping_mul(i));
            wr32(c, v.wrapping_add(VERTEX_Q), ONE_BITS);
            wr32(c, v.wrapping_add(VERTEX_R), r);
            wr32(c, v.wrapping_add(VERTEX_G), g);
            wr32(c, v.wrapping_add(VERTEX_B), b);
            wr32(c, v.wrapping_add(VERTEX_A), a);
        }
        let v0 = verts;
        let v1 = verts.wrapping_add(VERTEX_SIZE);
        let v2 = verts.wrapping_add(VERTEX_SIZE.wrapping_mul(2));
        let v3 = verts.wrapping_add(VERTEX_SIZE.wrapping_mul(3));
        wr32(c, v0.wrapping_add(VERTEX_S), s0.0);
        wr32(c, v0.wrapping_add(VERTEX_T), t0.0);
        wr32(c, v1.wrapping_add(VERTEX_S), s1.0);
        wr32(c, v1.wrapping_add(VERTEX_T), t0.0);
        wr32(c, v2.wrapping_add(VERTEX_S), s0.0);
        wr32(c, v2.wrapping_add(VERTEX_T), t1.0);
        wr32(c, v3.wrapping_add(VERTEX_S), s1.0);
        wr32(c, v3.wrapping_add(VERTEX_T), t1.0);

        let verts_ptr = sx(verts) as u64;
        let rect_ptr = sx(frame) as u64;
        call_full(c, target, [ctx, verts_ptr, rect_ptr, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- TexMan_SwizzleT4Block (0x0038f820). -------------------------------------------------------

/// `int TexMan_SwizzleT4Block(void* self, const u8* src, u8* dst)` (0x38f820): reorder one
/// 256-byte 4-bit block. Four passes over 0x40-byte source rows; each pass reads its half
/// (`i & 1`) of the 256-word nibble table `0x0044b9e0` in 8-entry groups (16 groups of 4 output
/// columns, each consuming two entries: source byte offset `entry >> 1`, nibble select
/// `(entry & 1) * 4`), packing the low nibble from the first entry and the high nibble from the
/// second. Returns 0.
pub fn tex_man_swizzle_t4_block(c: &mut Cpu, src: u32, dst: u32) -> u32 {
    let mut out_index = 0u32;
    for i in 0..4u32 {
        let row_src = src.wrapping_add(i.wrapping_mul(0x40));
        let mut table_index = (i & 1) << 7;
        for _ in 0..16u32 {
            for _ in 0..4u32 {
                let table = SWIZZLE_T4_TABLE.wrapping_add(table_index.wrapping_mul(4));
                let e1 = c.lw(table) as u32;
                table_index = table_index.wrapping_add(1);
                let table2 = SWIZZLE_T4_TABLE.wrapping_add(table_index.wrapping_mul(4));
                let e2 = c.lw(table2) as u32;
                table_index = table_index.wrapping_add(1);
                let sa = (e1 & 1) * 4;
                let sb = (e2 & 1) * 4;
                let lo = ((c.lbu(row_src.wrapping_add(e1 >> 1)) as u32) & (0xf << sa)) >> sa;
                let hi = ((c.lbu(row_src.wrapping_add(e2 >> 1)) as u32) & (0xf << sb)) >> sb;
                let out = (lo | ((hi << 4) & 0xffff_fff0)) as u8;
                c.sb(dst.wrapping_add(out_index), out as u64);
                out_index = out_index.wrapping_add(1);
            }
        }
    }
    0
}

// --- TexMan_SwizzleT4Page (0x0038f9c0) and TexMan_SwizzleT8Page (0x0038fc48). ------------------

/// The 4-bit block swizzle on a Rust block: [`tex_man_swizzle_t4_block`]'s arithmetic over the
/// nibble table `D_0044B9E0`, producing the output block.
pub(crate) fn swizzle_t4_block_value(c: &mut Cpu, src: &[u8; BLOCK_BYTES]) -> [u8; BLOCK_BYTES] {
    let mut out = [0u8; BLOCK_BYTES];
    let mut out_index = 0usize;
    for i in 0..4u32 {
        let row = (i * 0x40) as usize;
        let mut table_index = (i & 1) << 7;
        for _ in 0..16u32 {
            for _ in 0..4u32 {
                let e1 = c.lw(SWIZZLE_T4_TABLE.wrapping_add(table_index.wrapping_mul(4))) as u32;
                table_index = table_index.wrapping_add(1);
                let e2 = c.lw(SWIZZLE_T4_TABLE.wrapping_add(table_index.wrapping_mul(4))) as u32;
                table_index = table_index.wrapping_add(1);
                let (sa, sb) = ((e1 & 1) * 4, (e2 & 1) * 4);
                let lo = ((src[(row + (e1 >> 1) as usize) & 0xff] as u32) & (0xf << sa)) >> sa;
                let hi = ((src[(row + (e2 >> 1) as usize) & 0xff] as u32) & (0xf << sb)) >> sb;
                out[out_index] = (lo | ((hi << 4) & 0xffff_fff0)) as u8;
                out_index += 1;
            }
        }
    }
    out
}

/// The 8-bit block swizzle on a Rust block: `TexMan_SwizzleT8Block`'s byte table `0x0044BDE0`
/// (rows of `0x40` bytes, the table half selected by the row's parity).
pub(crate) fn swizzle_t8_block_value(c: &mut Cpu, src: &[u8; BLOCK_BYTES]) -> [u8; BLOCK_BYTES] {
    let mut out = [0u8; BLOCK_BYTES];
    let mut n = 0usize;
    for i in 0..4u32 {
        let row = (i * 0x40) as usize;
        let parity = (i & 1) << 6;
        for j in 0..16u32 {
            for column in 0..4u32 {
                let index = parity + j * 4 + column;
                let offset = c.lw(SWIZZLE_T8_TABLE.wrapping_add(index.wrapping_shl(2))) as u32;
                out[n] = src[(row + offset as usize) & 0xff];
                n += 1;
            }
        }
    }
    out
}

/// What differs between the 4-bit and the 8-bit page swizzler.
#[derive(Clone, Copy)]
pub(crate) struct PageKind {
    /// The 32-word table mapping a block's slot to its (x, y) position in the page.
    slot_table: u32,
    /// The table mapping (block row * blocks per row + block column) to a slot.
    order_table: u32,
    /// Bytes per source row of the page.
    src_pitch: u32,
    /// `log2` of the texels per block row (32 for 4-bit, 16 for 8-bit).
    block_shift: u32,
    block: fn(&mut Cpu, &[u8; BLOCK_BYTES]) -> [u8; BLOCK_BYTES],
}

pub(crate) const PAGE_T4: PageKind = PageKind {
    slot_table: 0x0044_c060,
    order_table: 0x0044_bfe0,
    src_pitch: 0x40,
    block_shift: 5,
    block: swizzle_t4_block_value,
};

pub(crate) const PAGE_T8: PageKind = PageKind {
    slot_table: 0x0044_c160,
    order_table: 0x0044_c0e0,
    src_pitch: 0x80,
    block_shift: 4,
    block: swizzle_t8_block_value,
};

/// `v / 2^shift` as the old body computes it: an arithmetic shift, with `2^shift - 1` added first
/// for a negative `v`.
fn shift_down(v: i32, shift: u32) -> i32 {
    if v >= 0 {
        v >> shift
    } else {
        v.wrapping_add((1 << shift) - 1) >> shift
    }
}

/// Swizzle one page of `w` x `h` texels: `read(c, offset)` gives the page's source byte at
/// `offset` (rows of `kind.src_pitch` bytes) and `write(c, offset, byte)` stores the swizzled
/// byte at `offset` of the destination (rows of `0x100` bytes). Returns false when a table
/// entry puts a block outside the 32 block slots (the old body would write past its frame).
pub(crate) fn swizzle_page(
    c: &mut Cpu,
    kind: PageKind,
    w: i32,
    h: i32,
    mut read: impl FnMut(&mut Cpu, u32) -> u8,
    mut write: impl FnMut(&mut Cpu, u32, u8),
) -> bool {
    let mut xmap = [0u32; 32];
    let mut ymap = [0u32; 32];
    let mut n = 0u32;
    for y in 0..4u32 {
        for x in 0..8u32 {
            let slot = c.lw(kind.slot_table.wrapping_add(4 * n)) as u32 as usize;
            n += 1;
            if slot >= 32 {
                return false;
            }
            xmap[slot] = x;
            ymap[slot] = y;
        }
    }
    let blocks_across = shift_down(w, kind.block_shift);
    let blocks_down = shift_down(h, 4);
    for i in 0..blocks_down.max(0) {
        for j in 0..blocks_across.max(0) {
            let index = i.wrapping_mul(blocks_across).wrapping_add(j) as u32;
            let id = c.lw(kind.order_table.wrapping_add(index.wrapping_shl(2))) as u32 as usize;
            if id >= 32 {
                return false;
            }
            let mut block = [0u8; BLOCK_BYTES];
            let src_base = (i as u32 * 16 * kind.src_pitch).wrapping_add(j as u32 * 16);
            for row in 0..16u32 {
                for b in 0..16u32 {
                    let at = src_base.wrapping_add(row * kind.src_pitch + b);
                    block[(row * 16 + b) as usize] = read(c, at);
                }
            }
            let out = (kind.block)(c, &block);
            let dst_base = (ymap[id] * 8 * 0x100).wrapping_add(xmap[id] * 32);
            for row in 0..8u32 {
                for b in 0..32u32 {
                    write(
                        c,
                        dst_base.wrapping_add(row * 0x100 + b),
                        out[(row * 32 + b) as usize],
                    );
                }
            }
        }
    }
    true
}

/// A page swizzle over guest memory: `src` and `dst` are the page buffers.
fn swizzle_page_guest(
    c: &mut Cpu,
    kind: PageKind,
    w: u32,
    h: u32,
    src: u32,
    dst: u32,
    entry: u32,
) -> R<u32> {
    let ok = swizzle_page(
        c,
        kind,
        w as i32,
        h as i32,
        |c, at| c.lbu(src.wrapping_add(at)) as u8,
        |c, at, v| c.sb(dst.wrapping_add(at), v as u64),
    );
    if ok {
        Ok(0)
    } else {
        (c.hooks.fatal)(
            c,
            entry,
            "TexMan_SwizzleTxPage: block id outside the 32 page slots",
        );
        Err(Unwound)
    }
}

/// `int TexMan_SwizzleT4Page(TexMan* self, int w, int h, uchar* src, uchar* dst)` (0x0038f9c0):
/// swizzle one 4-bit texture page (blocks of 32x16 texels, source rows of `0x40` bytes). Returns
/// 0.
pub fn tex_man_swizzle_t4_page(c: &mut Cpu, w: u32, h: u32, src: u32, dst: u32) -> R<u32> {
    swizzle_page_guest(c, PAGE_T4, w, h, src, dst, 0x0038_f9c0)
}

/// `int TexMan_SwizzleT8Page(TexMan* self, int w, int h, uchar* src, uchar* dst)` (0x0038fc48):
/// the 8-bit twin (blocks of 16x16 texels, source rows of `0x80` bytes). Returns 0.
pub fn tex_man_swizzle_t8_page(c: &mut Cpu, w: u32, h: u32, src: u32, dst: u32) -> R<u32> {
    swizzle_page_guest(c, PAGE_T8, w, h, src, dst, 0x0038_fc48)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: restore the caller's return address and the old body's
/// whole leftover `v0` (nothing if a callee unwound).
fn done_v0(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Finish a void call-making function: restore the caller's return address (nothing if a
/// callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_render2d_draw_filled_rect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let z = farg(c, 0);
    let r = render2d_draw_filled_rect(c, arg(c, 1), arg(c, 2), arg(c, 3), z);
    done_v0(c, ra, r);
}

fn a_font_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_v0(c, ra, r);
}

fn a_dma_send_gif_chain(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dma_send_gif_chain(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_render2d_draw_line(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_line(c, arg(c, 1), arg(c, 2), arg(c, 3));
    done_v0(c, ra, r);
}

fn a_render2d_draw_sprite(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_sprite(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_tex_man_swizzle_t4_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = tex_man_swizzle_t4_block(c, arg(c, 1), arg(c, 2));
    c.g[V0][0] = sx(v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

pub(crate) fn a_tex_man_swizzle_t4_page(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_swizzle_t4_page(c, arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_v0(c, ra, r.map(|v| v as u64));
}

pub(crate) fn a_tex_man_swizzle_t8_page(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_swizzle_t8_page(c, arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_v0(c, ra, r.map(|v| v as u64));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_ec40,
        a_render2d_draw_filled_rect,
        "Render2D_DrawFilledRect",
    ),
    (0x0039_15e8, a_font_ctor, "Font_ctor"),
    (0x0037_1f98, a_dma_send_gif_chain, "Dma_SendGifChain"),
    (0x0038_ed90, a_render2d_draw_line, "Render2D_DrawLine"),
    (0x003a_20a0, a_render2d_draw_sprite, "Render2D_DrawSprite"),
    (
        0x0038_f820,
        a_tex_man_swizzle_t4_block,
        "TexMan_SwizzleT4Block",
    ),
    (
        0x0038_f9c0,
        a_tex_man_swizzle_t4_page,
        "TexMan_SwizzleT4Page",
    ),
    (
        0x0038_fc48,
        a_tex_man_swizzle_t8_page,
        "TexMan_SwizzleT8Page",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `lightman_4`).
    const GATE: u32 = DATA + 0x3870;
    const MAGIC: u32 = 0x5e25_0018;

    /// This module's private fixture range: `DATA + 0xcc_0000 .. DATA + 0xd0_0000`.
    const F: u32 = DATA + 0xcc_0000;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32
    }

    /// The gated fake of `Font_Load`: returns to `ra` (the constructor overwrites `v0`).
    fn fake_font_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_font_load),
                ssx3_ee::s12::f_00391708__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    /// The gated fake of `Render2D_DrawQuad`: returns to `ra` (the sprite draw ignores `v0`).
    fn fake_draw_quad(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_quad),
                ssx3_ee::s12::f_0038e118__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// The gated fake of `Render2D_DrawQuadRot90`: returns to `ra`.
    fn fake_draw_quad_rot90(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_quad_rot90),
                ssx3_ee::s12::f_0038e200__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391708),
                fake_font_load,
                prev_cell(fake_font_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E118),
                fake_draw_quad,
                prev_cell(fake_draw_quad),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E200),
                fake_draw_quad_rot90,
                prev_cell(fake_draw_quad_rot90),
            );
        });
    }

    fn signed_delta(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    // --- Render2D_DrawFilledRect. -------------------------------------------------------------

    const FR_P0: u32 = F + 0x100;
    const FR_P1: u32 = F + 0x200;
    const FR_COL: u32 = F + 0x300;
    const FR_GFX: u32 = F + 0x1000;
    const FR_VT: u32 = F + 0x2000;
    const ENTRY_FILLED_RECT: u32 = 0x0038_ec40;

    /// Branches reached over the 32 seeds: the four-iteration constructor delay loop and its
    /// event back-edge (never due at 60 Hz), the vertex/corner/UV writes, and the virtual slot-71
    /// call (signed deltas 0/+4/-4/0x7ffc/`i16::MIN`/random and targets FAKE/FAKE+0x10). Float
    /// inputs cover edge bit patterns (zero, denormals, exponent 255, large/negative) and normal
    /// values for the `* 255`/`* 128` and `cvt.w.s` saturating conversions.
    #[test]
    fn render2d_draw_filled_rect_boundary() {
        install_fakes();
        fakes::boundary(
            ssx3_ee::s12::f_0038ec40__generated,
            a_render2d_draw_filled_rect,
            32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_ec40, 0);
                c.pc = ENTRY_FILLED_RECT;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);
                for base in [FR_P0, FR_P1, FR_COL] {
                    for i in 0..4u32 {
                        let v = if seed % 3 == 0 {
                            r.edge_f32()
                        } else if base == FR_COL {
                            r.f32(1.2)
                        } else {
                            r.f32(64.0)
                        };
                        c.bus.write32(base + 4 * i, v);
                    }
                }
                c.f[12] = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(64.0)
                };
                c.f[13] = r.next_u32();
                let delta = signed_delta(seed, &mut r);
                c.bus.write32(GAME_GP + GP_GRAPHICS_MAN, FR_GFX);
                c.bus.write32(FR_GFX + GFX_VTABLE, FR_VT);
                c.bus.write16(FR_VT + SLOT_DRAW_TRI_STRIP * 8, delta as u16);
                c.bus.write32(
                    FR_VT + SLOT_DRAW_TRI_STRIP * 8 + 4,
                    if seed % 5 == 0 { FAKE + 0x10 } else { FAKE },
                );
                c.g[A0][0] = high64(&mut r) | FR_GFX as u64;
                c.g[A1][0] = high64(&mut r) | FR_P0 as u64;
                c.g[A2][0] = high64(&mut r) | FR_P1 as u64;
                c.g[A3][0] = high64(&mut r) | FR_COL as u64;
            },
        );
    }

    // --- Font_ctor. ---------------------------------------------------------------------------

    const FONT_OBJ: u32 = F + 0x100;
    const FONT_NAME: u32 = F + 0x200;
    const ENTRY_FONT_CTOR: u32 = 0x0039_15e8;

    /// The defaults, then the `Font_Load` call. The font is 16-byte aligned (the typed fields are
    /// written at their offsets; the old `sw` rounded an unaligned address down). High bits on
    /// `self`, `name` and `flags` are passed through whole.
    #[test]
    fn font_ctor_boundary() {
        install_fakes();
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0039_15e8, 0);
            c.pc = ENTRY_FONT_CTOR;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.bus.write32(GATE, MAGIC);
            fill(c, &mut r, FONT_OBJ, 0x40);
            c.bus.write8(FONT_NAME, 0);
            let self_ptr = FONT_OBJ;
            c.g[A0][0] = high64(&mut r) | self_ptr as u64;
            c.g[A1][0] = high64(&mut r) | FONT_NAME as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(ssx3_ee::s12::f_003915e8__generated, a_font_ctor, 32, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            ssx3_ee::s12::f_003915e8__generated,
            a_font_ctor,
            8,
            1,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // --- Dma_SendGifChain. --------------------------------------------------------------------

    const DMA_CHAIN: u32 = F + 0x1000;
    const ENTRY_DMA_SEND_GIF_CHAIN: u32 = 0x0037_1f98;

    /// Branches reached over the 32 seeds: all 8 flag combinations (pre-wait bit 4, chain-command
    /// bit 1, post-wait bit 2), small and large addresses (including the `> 0x6fffffff`
    /// scratchpad-tag path and high-word variations in the 64-bit threshold comparison). The
    /// busy spin inside `wait_gif_idle` is not reached: the hardware model completes a DMA start
    /// immediately, so CHCR's start bit reads clear.
    #[test]
    fn dma_send_gif_chain_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00371f98__generated,
            a_dma_send_gif_chain,
            32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0037_1f98, 0);
                c.pc = ENTRY_DMA_SEND_GIF_CHAIN;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                let low =
                    [DMA_CHAIN, 0x7000_0000, 0x8000_0000, 0xffff_ffff][(seed / 8) as usize % 4];
                let high = match seed % 3 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    _ => high64(&mut r),
                };
                c.g[A0][0] = high | low as u64;
                c.g[A1][0] = (high64(&mut r) & !7) | (seed % 8) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Render2D_DrawLine. -------------------------------------------------------------------

    const LINE_P0: u32 = F + 0x100;
    const LINE_P1: u32 = F + 0x200;
    const LINE_COL: u32 = F + 0x300;
    const LINE_GFX: u32 = F + 0x1000;
    const LINE_VT: u32 = F + 0x2000;
    const ENTRY_DRAW_LINE: u32 = 0x0038_ed90;

    /// Branches reached over the 32 seeds: the two-iteration delay loop and its back edge, the
    /// aligned-down `lq` position copies (aligned and 4-byte-offset pointers), the colour/vertex
    /// writes (edge and normal floats), and the virtual slot-73 call with varying signed deltas
    /// and FAKE targets.
    #[test]
    fn render2d_draw_line_boundary() {
        install_fakes();
        fakes::boundary(
            ssx3_ee::s12::f_0038ed90__generated,
            a_render2d_draw_line,
            32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_ed90, 0);
                c.pc = ENTRY_DRAW_LINE;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, LINE_P0, 8);
                fill(c, &mut r, LINE_P1, 8);
                for i in 0..4u32 {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else if i == 0 {
                        r.f32(1.0)
                    } else {
                        r.f32(255.0)
                    };
                    c.bus.write32(LINE_COL + 4 * i, v);
                }
                for i in 0..4u32 {
                    let v = if seed % 2 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(2048.0)
                    };
                    c.bus.write32(LINE_P0 + 4 * i, v);
                    c.bus.write32(LINE_P1 + 4 * i, v);
                }
                let delta = signed_delta(seed, &mut r);
                c.bus.write32(GAME_GP + GP_GRAPHICS_MAN, LINE_GFX);
                c.bus.write32(LINE_GFX + GFX_VTABLE, LINE_VT);
                c.bus
                    .write16(LINE_VT + SLOT_DRAW_LINE_STRIP * 8, delta as u16);
                c.bus.write32(
                    LINE_VT + SLOT_DRAW_LINE_STRIP * 8 + 4,
                    if seed % 5 == 0 { FAKE + 0x10 } else { FAKE },
                );
                let p0 = LINE_P0 + 4 * (seed % 4);
                let p1 = LINE_P1 + 4 * ((seed / 2) % 4);
                c.g[A0][0] = high64(&mut r) | LINE_GFX as u64;
                c.g[A1][0] = high64(&mut r) | p0 as u64;
                c.g[A2][0] = high64(&mut r) | p1 as u64;
                c.g[A3][0] = high64(&mut r) | LINE_COL as u64;
            },
        );
    }

    // --- Render2D_DrawSprite. -----------------------------------------------------------------

    const SPR_O: u32 = F + 0x100;
    const SPR_R: u32 = F + 0x200;
    const SPR_C: u32 = F + 0x300;
    const SPR_GFX: u32 = F + 0x1000;
    const SPR_TOP: u32 = F + 0x1800;
    const SPR_CTX: u32 = F + 0x1c00;
    const ENTRY_DRAW_SPRITE: u32 = 0x003a_20a0;

    /// Branches reached over the 56 seeds: negative texture id (early return before the
    /// `top->tex` store and draw), all 8 flag combinations (UV flip bits 0/1 and the rot90 path
    /// bit 2), plain `Render2D_DrawQuad` and `Render2D_DrawQuadRot90` calls, unaligned rect and
    /// colour copies (4-byte offsets), and edge/normal colour scaling conversions.
    #[test]
    fn render2d_draw_sprite_boundary() {
        install_fakes();
        fakes::boundary(
            ssx3_ee::s13::f_003a20a0__generated,
            a_render2d_draw_sprite,
            56,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x003a_20a0, 0);
                c.pc = ENTRY_DRAW_SPRITE;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, SPR_O, 0x10);
                c.bus.write32(
                    SPR_O,
                    if seed % 7 == 0 {
                        0xffff_ffff
                    } else if seed % 13 == 0 {
                        0x8000_0000
                    } else {
                        (seed % 16) as u32
                    },
                );
                for off in [0x0cu32, 0x10, 0x14, 0x18] {
                    c.bus.write32(SPR_O + off, r.edge_f32());
                }
                let rect = SPR_R + 4 * (seed % 4);
                let col = SPR_C + 4 * ((seed / 2) % 4);
                fill(c, &mut r, SPR_R, 8);
                fill(c, &mut r, SPR_C, 8);
                for i in 0..4u32 {
                    c.bus.write32(rect + 4 * i, r.edge_f32());
                    let v = if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(1.2)
                    };
                    c.bus.write32(col + 4 * i, v);
                }
                c.bus.write32(GAME_GP.wrapping_sub(0x854), SPR_GFX);
                c.bus.write32(SPR_GFX + 0xe84, SPR_TOP);
                c.bus.write32(SPR_TOP + 0x10, 0);
                c.bus.write32(GAME_GP.wrapping_sub(0x844), SPR_CTX);
                c.g[A0][0] = high64(&mut r) | SPR_O as u64;
                c.g[A1][0] = high64(&mut r) | rect as u64;
                c.g[A2][0] = high64(&mut r) | col as u64;
                c.g[A3][0] = (high64(&mut r) & !7) | (seed % 8) as u64;
            },
        );
    }

    // --- TexMan_SwizzleT4Block. ---------------------------------------------------------------

    const T4_SRC: u32 = F + 0x1000;
    const T4_DST: u32 = F + 0x2000;
    const ENTRY_T4_BLOCK: u32 = 0x0038_f820;

    /// Branches reached over the 8 seeds: all four outer passes (both table halves for even/odd
    /// `i`), all 16 groups of four columns per pass, the two-entry nibble packing with both
    /// nibble shifts (table entries with even and odd low bit), and all 256 output bytes; the
    /// real `D_0044B9E0` table is loaded from the game image. No branches are unreached apart
    /// from the old loops' event back-edge (never due at 60 Hz).
    #[test]
    fn tex_man_swizzle_t4_block_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_0038f820__generated,
            a_tex_man_swizzle_t4_block,
            8,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_f820, 0);
                crate::difftest::elf_image(c);
                c.pc = ENTRY_T4_BLOCK;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                for i in 0..0x200u32 {
                    c.bus.write8(T4_SRC + i, r.next_u32() as u8);
                }
                fill(c, &mut r, T4_DST, 0x100);
                c.g[A0][0] = high64(&mut r) | T4_DST as u64;
                c.g[A1][0] = high64(&mut r) | T4_SRC as u64;
                c.g[A2][0] = high64(&mut r) | T4_DST as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_SwizzleT4Page / TexMan_SwizzleT8Page. -----------------------------------------
    // The old bodies' `memset` and block-swizzler calls run for real under `fakes::fold` (the
    // typed side computes the same bytes in Rust), so the call logs are empty on both sides; the
    // swizzle tables are the fixture's. Branches reached over the 32 seeds: the block
    // maps and both id tables, page sizes with 0..8 blocks across/down (including zero and
    // negative sizes, which skip the loops, and 8x8 blocks, which index past the first 32
    // order-table entries), every block slot, and sources with random bytes over a destination
    // that starts random (so untouched destination bytes show). Not reachable: block ids outside
    // 0..32 (the typed side halts there; the game's tables never produce them). The tables are
    // the fixture's own (`put_page_tables`), not the image's.

    const PG_SRC: u32 = F + 0x1_0000;
    const PG_DST: u32 = F + 0x2_0000;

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

    fn fake_t4_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_t4_block),
                ssx3_ee::s12::f_0038f820__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s12::f_0038f820__generated)
    }

    fn fake_t8_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_t8_block),
                ssx3_ee::s12::f_0038f930__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s12::f_0038f930__generated)
    }

    fn install_page_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F820),
                fake_t4_block,
                prev_cell(fake_t4_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F930),
                fake_t8_block,
                prev_cell(fake_t8_block),
            );
        });
    }

    // At most 64 blocks of 16x16 (the T8 order table has 64 defined entries; past them the old
    // body reads unrelated data as block ids and writes outside its frame).
    const PAGE_SIZES: [(i32, i32); 8] = [
        (128, 128),
        (128, 64),
        (96, 48),
        (256, 64),
        (0, 0),
        (-5, -1),
        (32, 16),
        (130, 17),
    ];

    /// A slot table: the GS block layout of a 32-bit page (8 x 4 blocks), row by row, a
    /// permutation of the 32 slots (any permutation will do; the synthetic image has hash words,
    /// slots far outside the 32, where both bodies leave their frame).
    const PAGE_SLOTS: [u32; 32] = [
        0, 1, 4, 5, 16, 17, 20, 21, 2, 3, 6, 7, 18, 19, 22, 23, 8, 9, 12, 13, 24, 25, 28, 29, 10,
        11, 14, 15, 26, 27, 30, 31,
    ];

    /// The page tables the old bodies and the typed swizzle read: each kind's slot table and
    /// order table (32 block ids each, in order). The T8 order table's entries 32..63 are the
    /// T8 slot table that follows it, as in the game's layout.
    ///
    /// Then the block swizzlers' tables, with entries inside a source row (the game's are): the
    /// T4 nibble table (two halves of 128 entries, `entry >> 1` a byte of the 0x40-byte row,
    /// both nibble selects) and the T8 byte table (two halves of 64 row offsets), each half a
    /// permutation of this fixture's own. On hash words the old block bodies read far outside the
    /// block (zeros), where the typed page swizzle keeps the offset inside its block buffer.
    fn put_page_tables(c: &mut Cpu) {
        let order: [u32; 32] = std::array::from_fn(|i| i as u32);
        for kind in [PAGE_T4, PAGE_T8] {
            crate::difftest::put_words(c, kind.order_table, &order);
            crate::difftest::put_words(c, kind.slot_table, &PAGE_SLOTS);
        }
        assert_eq!(PAGE_T8.order_table + 4 * 32, PAGE_T8.slot_table);
        let nibbles: [u32; 256] = std::array::from_fn(|i| {
            let (half, k) = ((i / 128) as u32, (i % 128) as u32);
            (k * 29 + 64 * half + 3) & 0x7f
        });
        crate::difftest::put_words(c, SWIZZLE_T4_TABLE, &nibbles);
        let bytes: [u32; 128] = std::array::from_fn(|i| {
            let (half, k) = ((i / 64) as u32, (i % 64) as u32);
            (k * 23 + 32 * half + 5) & 0x3f
        });
        crate::difftest::put_words(c, SWIZZLE_T8_TABLE, &bytes);
        assert_eq!(SWIZZLE_T4_TABLE + 4 * 256, SWIZZLE_T8_TABLE);
        assert_eq!(SWIZZLE_T8_TABLE + 4 * 128, PAGE_T4.order_table);
    }

    fn page_setup(c: &mut Cpu, seed: u32, entry: u32) {
        install_page_fakes();
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        crate::difftest::elf_image(c);
        put_page_tables(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        fill(c, &mut r, PG_SRC, 0x6000 / 4);
        fill(c, &mut r, PG_DST, 0x2400 / 4);
        let (w, h) = PAGE_SIZES[(seed % 8) as usize];
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = sx(w as u32);
        c.g[A2][0] = sx(h as u32);
        c.g[A3][0] = high64(&mut r) | PG_SRC as u64;
        c.g[T0][0] = high64(&mut r) | PG_DST as u64;
    }

    #[test]
    fn tex_man_swizzle_t4_page_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_0038f9c0__generated,
            a_tex_man_swizzle_t4_page,
            32,
            &|c, seed| page_setup(c, seed, 0x0038_f9c0),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn tex_man_swizzle_t8_page_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_0038fc48__generated,
            a_tex_man_swizzle_t8_page,
            32,
            &|c, seed| page_setup(c, seed, 0x0038_fc48),
            fakes::kernel_map,
            &[],
        );
    }

    /// The channel idles with the second event, or never: a scanline between two polls, `pc`
    /// put back after an event, the halt after sixty frames.
    #[test]
    fn wait_gif_idle_lets_a_scanline_pass() {
        use crate::waits::testing::{LINE, NEVER, watch};
        use ssx3_ps2::platform::machine_of;
        fn set_busy(c: &mut Cpu, busy: bool) {
            machine_of(&mut c.bus.plat).hw.ch[2].chcr = (busy as u32) << 8;
        }
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        set_busy(&mut c, true);
        let idle = |c: &mut Cpu, n: usize| set_busy(c, n < 2);
        let w = watch(&mut c, 40_000, idle, |c| assert!(wait_gif_idle(c).is_ok()));
        assert_eq!(w.events, [(3 * LINE, 0x1234), (6 * LINE, 0x1234)]);
        assert_eq!((w.halts.len(), w.end), (0, (6 * LINE, 0x1234)));
        set_busy(&mut c, true);
        let w = watch(&mut c, NEVER, idle, |c| assert!(wait_gif_idle(c).is_err()));
        assert_eq!(w.halts.len(), 1);
        assert_eq!((w.halts[0].0, w.halts[0].1), (263 * 60 * LINE, 0x1234));
    }
}
