//! `ps2graphicsman_3` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-ps2graphicsman-3`): the graphics-manager constructor, the two empty
//! texture-info purge countdowns, the texture-data update and the image-upload packet builder.
//!
//! The graphics manager, texture manager, texture-info records and packet buffers stay in guest
//! RAM at their real layouts, reached through the named offsets below. Calls into code that is
//! still register-level stay whole-64-bit `call_full` calls by address; `GraphicsMan_ctor` calls
//! `memset` and `EA_MemSet` through `gcall`. `TexMan_EmitImageUpload` keeps the old `0xb0`-byte
//! stack frame for the one cursor word at `frame+0` that it fills and lends to the single
//! `TexMan_EmitPath3Window` call, reading it back afterwards to store into `*dma` (accepted Rule
//! 4 bridge: one scratch word, written before and read back after the call). The old `sq(3, p)`
//! packet header is the two qwords written at `p` and `p+8` (the high lane was zeroed by `por`).
//!
//! The `TexMan_EmitImageUpload` page-size jump table is embedded as the same four page choices
//! the real table at `0x4922c0` holds (`bpp` 4, 8, 15/16, default 64x32). Its prologue width and
//! height adjustments, per-level `lw`/`lh` from the tex0 log bits, signed size/vram division and
//! the packet words follow the old 32-bit sign-extension order exactly.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent cursor word of `TexMan_EmitImageUpload`), the two empty countdown loops' event
//! back-edge delivery timing (their loop bodies have no observable effect), the `por(3, 0, 0)`
//! 128-bit clear except as the zero high lane of the packet header, stale argument registers for
//! callees that ignore them, and v0 leftovers of the empty purge functions beyond their
//! deterministic `-2` (`0xffff_fffe` sign-extended). Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `memset(dst, value, size)` (0x0041_6210).
const MEMSET: u32 = 0x0041_6210;
/// `EA_MemSet(dst, value, size)` (0x003e_6448; the dossier calls it `MEM_fill`).
const EA_MEMSET: u32 = 0x003e_6448;
/// `EA_MemCopy(dst, src, size)` (0x003e_6574).
const EA_MEMCOPY: u32 = 0x003e_6574;
/// `TexMan_EvictTexture(TexMan*, int)` (0x0036_9098).
const TEX_MAN_EVICT_TEXTURE: u32 = 0x0036_9098;
/// `TexMan_EmitPath3Window(TexMan*, void**)` (0x0036_8138).
const TEX_MAN_EMIT_PATH3_WINDOW: u32 = 0x0036_8138;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `gp + 0x2a90`: `cGraphicsMan_TheGraphicsMan`.
const GP_GRAPHICS_MAN: u32 = 0x2a90;
/// `cGraphicsMan_vtbl` stored at the manager's `+0x10d8`.
const GRAPHICS_MAN_VTABLE: u32 = 0x0049_3950;
/// `D_004A5A10`: `cGraphicsMan_noTexturePair[0]`.
const NO_TEXTURE_PAIR: u32 = 0x004a_5a10;
/// `D_004A5960`: `t2vect_Zero[0]` (the two screen-offset floats).
const ZERO_VECTOR: u32 = 0x004a_5960;
/// `D_00501420`: `sDrawState_s_defaultDrawState`.
const DEFAULT_DRAW_STATE: u32 = 0x0050_1420;

/// `cGraphicsMan` fields used by the constructor.
const GM_VTABLE: u32 = 0x10d8;
const GM_CURRENT_STATE: u32 = 0xe84;
const GM_STATE_STACK: u32 = 0xe88;
const GM_STATE_STRIDE: u32 = 0x14;
const GM_STATE_COUNT: u32 = 4;
const GM_ED8: u32 = 0xed8;
const GM_EE8: u32 = 0xee8;
const GM_EF0: u32 = 0xef0;
const GM_F00: u32 = 0xf00;
const GM_F44: u32 = 0xf44;
const GM_EFFECT_TEX_MAP: u32 = 0xf50;
const GM_EFFECT_TEX_MAP_BYTES: u32 = 0x158;
const GM_NUM_VIEWS: u32 = 0x270;
const GM_26C: u32 = 0x26c;
const GM_274: u32 = 0x274;
const GM_F48: u32 = 0xf48;
const GM_F4C: u32 = 0xf4c;
const GM_SCREEN_OFFSET: u32 = 0x0;
const GM_AI_UPDATES: u32 = 0x8;
const STATE_TEX0: u32 = 0x10;
const STATE_TEX1: u32 = 0x12;

/// `TexMan` / `tTexInfo` layout (see `docs/investigation/structs/render.md`).
const TEX_MAN_SLOTS: u32 = 0x08;
const TEX_INFO_FORMAT: u32 = 0x0c;
const TEX_INFO_DATA_BYTES: u32 = 0x10;
const TEX_INFO_BPP: u32 = 0x18;
const TEX_INFO_PIXELS: u32 = 0x1c;
const TEX_INFO_CLUT: u32 = 0x20;
const TEX_INFO_MIPS: u32 = 0x24;
const TEX_INFO_DBP: u32 = 0x28;
const TEX_INFO_TEX0: u32 = 0x38;

/// Event back-edge head of the mip loop in `TexMan_EmitImageUpload`.
const EMIT_UPLOAD_LOOP_HEAD: u32 = 0x0036_8270;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn set_bits(word: u32, value: u32, mask: u32, shift: u32) -> u32 {
    let field = mask.wrapping_shl(shift);
    (word & !field) | (value.wrapping_shl(shift) & field)
}

#[inline]
fn sra_sx(v: u64, n: u32) -> u64 {
    sx(((v as u32) as i32 >> (n & 31)) as u32)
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on normal return
/// and left lowered on unwind (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Copy a 0x14-byte render-state record, all reads before any write (the old `ldl`/`ldr`, `lw`,
/// `sdl`/`sdr`, `sw` order).
fn copy_state20(c: &mut Cpu, src: u32, dst: u32) {
    let q0 = Addr(src).read_u64_unaligned(c);
    let q1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let w = c.lw(src.wrapping_add(STATE_TEX0));
    Addr(dst).write_u64_unaligned(c, q0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, q1);
    c.sw(dst.wrapping_add(STATE_TEX0), w);
}

/// The page (width, height) for the embedded 29-entry `bpp - 4` table at `0x4922c0`: only the
/// four targets the table holds are possible (default 64x32 covers out-of-range bpp too).
fn image_page_dims(bpp: u32) -> (u32, u32) {
    match bpp {
        4 => (0x80, 0x80),
        8 => (0x80, 0x40),
        15 | 16 => (0x40, 0x40),
        _ => (0x40, 0x20),
    }
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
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

// --- GraphicsMan_ctor (0x3691f8). --------------------------------------------------------------

/// `void* GraphicsMan::GraphicsMan(self)` (0x3691f8): initialise the vtable (`+0x10d8`), the
/// 4-entry draw-state stack (`+0xe88`, 0x14-byte records, initialised then copied from the
/// default draw state), the zeroed `+0xed8` block and `-1` short tables (`+0xee8`, `+0xef0`,
/// `+0xf00`), publish the singleton at `gp+0x2a90`, build the default draw state at `0x501420`,
/// clear the screen offset, fill the effect texture map with `-1`, and clear the view/blended
/// matrix fields. Returns the incoming `self` register whole.
pub fn graphics_man_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;

    c.sw(this.wrapping_add(GM_VTABLE), GRAPHICS_MAN_VTABLE as u64);

    // Initialise each of the four draw-state records: texture pair -1, then 16 zero bytes.
    for k in 0..GM_STATE_COUNT {
        let base = this
            .wrapping_add(GM_STATE_STACK)
            .wrapping_add(k.wrapping_mul(GM_STATE_STRIDE));
        c.sh(base.wrapping_add(STATE_TEX0), 0xffff);
        c.sh(base.wrapping_add(STATE_TEX1), 0xffff);
        let _ = gcall(c, MEMSET, [base, 0, 0x10])?;
    }

    // cGraphicsMan_noTexturePair and the extra -1 tables.
    for k in 0..2u32 {
        c.sh(this.wrapping_add(GM_EE8).wrapping_add(2 * k), 0xffff);
    }
    let _ = gcall(c, MEMSET, [this.wrapping_add(GM_ED8), 0, 0x10])?;
    for k in 0..8u32 {
        c.sh(this.wrapping_add(GM_EF0).wrapping_add(2 * k), 0xffff);
    }
    for k in 0..2u32 {
        c.sh(this.wrapping_add(GM_F00).wrapping_add(2 * k), 0xffff);
    }

    c.sw(this.wrapping_add(GM_F44), 0);
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_GRAPHICS_MAN), this as u64);
    for k in 0..2u32 {
        c.sh(NO_TEXTURE_PAIR.wrapping_add(2 * k), 0xffff);
    }

    // Build the default draw state at 0x501420.
    let _ = gcall(c, MEMSET, [DEFAULT_DRAW_STATE, 0, 0x10])?;

    let mut w1 = c.lw(DEFAULT_DRAW_STATE.wrapping_add(4)) as u32;
    let mut w2 = c.lw(DEFAULT_DRAW_STATE.wrapping_add(8)) as u32;
    let mut w0 = c.lw(DEFAULT_DRAW_STATE) as u32;
    let mut w3 = c.lw(DEFAULT_DRAW_STATE.wrapping_add(0x0c)) as u32;

    w1 = set_bits(w1, 1, 3, 23);
    w1 = set_bits(w1, 0, 1, 22);
    w1 = set_bits(w1, 3, 3, 20);
    w1 = set_bits(w1, 0, 0xff, 12);
    w1 = set_bits(w1, 0, 3, 0);
    w2 = set_bits(w2, 4, 0x1f, 5);
    w2 = set_bits(w2, 0, 0x1f, 0);
    w0 = set_bits(w0, 0, 3, 0);
    w0 = set_bits(w0, 0, 3, 10);
    w0 = set_bits(w0, 0, 0xf, 6);
    w3 &= 0xc000_0000;
    for k in 0..2u32 {
        w1 = set_bits(w1, 5, 0x1f, 2 + k * 5);
        w0 = set_bits(w0, 0, 0xff, 12 + k * 8);
    }
    for k in 0..2u32 {
        w0 = set_bits(w0, 0, 3, 2 + k * 2);
    }
    c.sw(DEFAULT_DRAW_STATE.wrapping_add(8), w2 as u64);
    c.sw(DEFAULT_DRAW_STATE.wrapping_add(4), w1 as u64);
    c.sw(DEFAULT_DRAW_STATE, w0 as u64);
    c.sw(DEFAULT_DRAW_STATE.wrapping_add(0x0c), w3 as u64);

    let tex_pair = c.lw(NO_TEXTURE_PAIR) as u32;
    c.sw(DEFAULT_DRAW_STATE.wrapping_add(STATE_TEX0), tex_pair as u64);

    for k in 0..GM_STATE_COUNT {
        let dst = this
            .wrapping_add(GM_STATE_STACK)
            .wrapping_add(k.wrapping_mul(GM_STATE_STRIDE));
        copy_state20(c, DEFAULT_DRAW_STATE, dst);
    }

    c.sw(
        this.wrapping_add(GM_CURRENT_STATE),
        sx(this.wrapping_add(GM_STATE_STACK)),
    );

    let zero_vec = Addr(ZERO_VECTOR).read_u64_unaligned(c);
    Addr(this.wrapping_add(GM_SCREEN_OFFSET)).write_u64_unaligned(c, zero_vec);
    c.sw(this.wrapping_add(GM_AI_UPDATES), 0);

    let _ = gcall(
        c,
        EA_MEMSET,
        [
            this.wrapping_add(GM_EFFECT_TEX_MAP),
            0xffff_ffff,
            GM_EFFECT_TEX_MAP_BYTES,
        ],
    )?;

    c.sw(this.wrapping_add(GM_NUM_VIEWS), 1);
    c.sw(this.wrapping_add(GM_26C), 0);
    c.sw(this.wrapping_add(GM_274), 0);
    c.sw(this.wrapping_add(GM_F48), 0);
    c.sw(this.wrapping_add(GM_F4C), 0);
    Ok(this_full)
}

fn a_graphics_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = graphics_man_ctor(c, arg64(c, 0));
    done_ret(c, ra, r);
}

// --- TexMan_DestroyNBTexInfoArray (0x367230). --------------------------------------------------

/// `void TexMan_DestroyNBTexInfoArray(void)` (0x367230): a countdown over 500 non-bound texture
/// ids with an empty loop body; the old body only charges cycles/checks events and leaves
/// `v0 = -2` (`0xffff_fffe`, sign-extended).
pub fn tex_man_destroy_nb_tex_info_array() -> u32 {
    0xffff_fffe
}

fn a_tex_man_destroy_nb_tex_info_array(c: &mut Cpu) {
    let v = tex_man_destroy_nb_tex_info_array();
    c.g[V0][0] = sx(v);
    ret(c);
}

// --- TexMan_DestroyBTexInfoArray (0x367310). ---------------------------------------------------

/// `void TexMan_DestroyBTexInfoArray(void)` (0x367310): the 1500-slot bound purge countdown with
/// an empty loop body; the old body only charges cycles/checks events and leaves `v0 = -2`.
pub fn texman_destroy_btexinfo_array() -> u32 {
    0xffff_fffe
}

fn a_texman_destroy_btexinfo_array(c: &mut Cpu) {
    let v = texman_destroy_btexinfo_array();
    c.g[V0][0] = sx(v);
    ret(c);
}

// --- TexMan_UpdateTextureData (0x367d20). ------------------------------------------------------

/// `void TexMan_UpdateTextureData(TexMan* gm, int idx, int a2, ..., int a8, int a9)`
/// (0x367d20): when `a9` is set, copy `a2` to the record's pixels (`+0x1c`) with its data size
/// (`+0x10`), and `a8` to its CLUT (`+0x20`) with `4 << bpp` (`+0x18`); then evict the texture.
/// `a2` is the whole incoming register; `a8`/`a9` are the sign-extended `lw` words from the
/// caller's stack (`sp+0`, `sp+8`).
pub fn texman_update_texture_data(
    c: &mut Cpu,
    gm: u32,
    idx: u32,
    a2: u64,
    a8: u64,
    a9: u64,
) -> R<()> {
    let record = c.lw(gm
        .wrapping_add(idx.wrapping_mul(4))
        .wrapping_add(TEX_MAN_SLOTS)) as u32;
    if a9 != 0 {
        if a2 != 0 {
            let pixels = c.lw(record.wrapping_add(TEX_INFO_PIXELS));
            let size = c.lw(record.wrapping_add(TEX_INFO_DATA_BYTES));
            call_full(c, EA_MEMCOPY, [pixels, a2, size, 0, 0, 0, 0, 0])?;
        }
        if a8 != 0 {
            let bpp = c.lw(record.wrapping_add(TEX_INFO_BPP)) as u32;
            let clut = c.lw(record.wrapping_add(TEX_INFO_CLUT));
            let count = sx(4u32.wrapping_shl(bpp & 31));
            call_full(c, EA_MEMCOPY, [clut, a8, count, 0, 0, 0, 0, 0])?;
        }
    }
    call_full(
        c,
        TEX_MAN_EVICT_TEXTURE,
        [sx(gm), sx(idx), 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

fn a_texman_update_texture_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let a8 = c.lw(sp);
    let a9 = c.lw(sp.wrapping_add(8));
    let r = texman_update_texture_data(c, arg(c, 0), arg(c, 1), arg64(c, 2), a8, a9);
    done_void(c, ra, r);
}

// --- TexMan_EmitImageUpload (0x368170). --------------------------------------------------------

/// `void TexMan_EmitImageUpload(TexMan* self, int idx, void** dma, void** gif)` (0x368170):
/// append one 0xb0-byte GIF image upload packet per mip level to `*gif` and advance the dma
/// cursor word `*dma` through `TexMan_EmitPath3Window`. Returns the old live `v0`
/// (`sx(gif address low word)`).
pub fn tex_man_emit_image_upload(c: &mut Cpu, this: u32, idx: u32, dma: u32, gif: u32) -> R<u64> {
    with_frame(c, 0xb0, |c, frame| -> R<u64> {
        let d_init = c.lw(dma) as u32;
        c.sw(frame, d_init as u64);

        let tex = c.lw(this
            .wrapping_add(TEX_MAN_SLOTS)
            .wrapping_add(idx.wrapping_shl(2))) as u32;

        let psm = c.lw(tex.wrapping_add(TEX_INFO_FORMAT)) as u32;
        let tex0 = c.ld(tex.wrapping_add(TEX_INFO_TEX0));
        let mut format_field: u64 = sx(((tex0 >> 20) & 0x3f) as u32);
        let tw_log = ((tex0 >> 26) & 0xf) as u32;
        let th_log = ((tex0 >> 30) & 0xf) as u32;
        let mut width = sx(1u32.wrapping_shl(tw_log));
        let mut height = sx(1u32.wrapping_shl(th_log));
        let mut shift: u32 = 8;

        if psm == 0x0a {
            format_field = 0;
            width = sra_sx(width, 1);
            height = sra_sx(height, 1);
        } else if psm == 9 {
            format_field = 0x1b;
            shift = 6;
        } else if psm == 0x0c {
            format_field = 0;
            if width != height {
                width = sra_sx(width, 2);
                height = sra_sx(height, 1);
            } else {
                width = sra_sx(height, 1);
                height = sra_sx(height, 2);
            }
        }

        let mut src = c.lw(tex.wrapping_add(TEX_INFO_PIXELS));
        let mut dbp = c.lw(tex.wrapping_add(TEX_INFO_DBP));
        let mut p = c.lw(gif);
        let mips0 = c.lw(tex.wrapping_add(TEX_INFO_MIPS));

        if (mips0 as i64) >= 0 {
            let mut i: u64 = 0;
            loop {
                let tex0_now = c.ld(tex.wrapping_add(TEX_INFO_TEX0));
                let bpp_lw = c.lw(tex.wrapping_add(TEX_INFO_BPP));
                let bpp = bpp_lw as u32;
                let base_w = sx(1u32.wrapping_shl(((tex0_now >> 26) & 0xf) as u32));
                let base_h = sx(1u32.wrapping_shl(((tex0_now >> 30) & 0xf) as u32));
                let lh = sra_sx(base_h, i as u32);
                let lw = sra_sx(base_w, i as u32);

                let bpp_m4 = sx(bpp.wrapping_sub(4));
                let in_range = bpp_m4 < 0x1d;

                let prod_lh = sx((lw as u32).wrapping_mul(lh as u32));
                let prod = sx((prod_lh as u32).wrapping_mul(bpp));
                let mut v0_div = sx((prod as u32).wrapping_add(7));
                if (prod as i64) >= 0 {
                    v0_div = prod;
                }
                let size = sx(((v0_div as u32) as i32 >> 3) as u32);

                let mut s2: u64 = 0x100;
                if 0xffi64 < (size as i64) {
                    s2 = size;
                }

                let (pw_init, ph_init) = if in_range {
                    image_page_dims(bpp)
                } else {
                    (0x40, 0x20)
                };

                let a0_max = if (lw as i64) < (pw_init as i64) {
                    pw_init as u64
                } else {
                    lw
                };
                let t1_max = if (lh as i64) < (ph_init as i64) {
                    ph_init as u64
                } else {
                    lh
                };

                let t1_prod = sx((a0_max as u32).wrapping_mul(t1_max as u32));
                let a1_nloop = sx((((s2 as u32) as i32) >> 4) as u32);
                let w_plus = sx((width as u32).wrapping_add(0x3f));
                let mut v1_chunk = sx(((w_plus as u32) as i32 >> 6) as u32);
                let v0_gt0 = (0i64 < (a1_nloop as i64)) as u64;
                let mut a2_nloop: u64 = 1;
                if v0_gt0 != 0 {
                    a2_nloop = a1_nloop;
                }
                let a0_bool = v0_gt0;
                v1_chunk <<= 48;
                let mut a3_hdr = ((dbp as u32) as u64) << 32;
                a3_hdr |= v1_chunk;
                let t1_bpp = sx((t1_prod as u32).wrapping_mul(bpp));
                a2_nloop |= 0x3000_0000;
                let mut t0_qwc: u64 = 1;
                if a0_bool != 0 {
                    t0_qwc = a1_nloop;
                }
                t0_qwc |= 0x8000u64 << 44;
                a3_hdr |= format_field << 56;

                let t3_src = a2_nloop | (((src as u32) as u64) << 32);
                let t2_wh = (((height as u32) as u64) << 32) | ((width as u32) as u64);

                let mut v1_vram = sx((t1_bpp as u32).wrapping_add(7));
                if (t1_bpp as i64) > -1 {
                    v1_vram = t1_bpp;
                }
                v1_vram = sx(((v1_vram as u32) as i32 >> 3) as u32);

                let p32 = p as u32;
                c.sd(p32, 0x1000_0006);
                c.sd(p32.wrapping_add(8), 0);

                let a0_p2 = (0x1000_0000u64 << 32) | 4;
                let a1_p5 = 0x50u64;
                let a2_p7 = 0x51u64;
                let v0_neg = sx(0u32.wrapping_sub(v1_vram as u32));
                let t4_p9 = 0x52u64;
                let t5_p11 = 0x53u64;
                let t6_p16 = 0x1000_0000u64 | 2;

                c.sd(p32.wrapping_add(0x10), a0_p2);
                let v0_mask = v0_neg & 0xff;
                c.sd(p32.wrapping_add(0x28), a1_p5);
                v1_vram = sx((v1_vram as u32).wrapping_add(v0_mask as u32));
                c.sd(p32.wrapping_add(0x38), a2_p7);
                c.sd(p32.wrapping_add(0x20), a3_hdr);
                c.sd(p32.wrapping_add(0x40), t2_wh);
                c.sd(p32.wrapping_add(0x48), t4_p9);
                let v1_shifted = sx(((v1_vram as u32) as i32 >> (shift & 31)) as u32);
                c.sd(p32.wrapping_add(0x58), t5_p11);
                src = sx((src as u32).wrapping_add(s2 as u32));
                c.sd(p32.wrapping_add(0x60), t0_qwc);
                dbp = sx((dbp as u32).wrapping_add(v1_shifted as u32));
                c.sd(p32.wrapping_add(0x70), t3_src);
                width = sra_sx(width, 1);
                c.sd(p32.wrapping_add(0x80), t6_p16);
                height = sra_sx(height, 1);
                c.sd(p32.wrapping_add(0x18), 0x0e);
                c.sd(p32.wrapping_add(0x30), 0);
                c.sd(p32.wrapping_add(0x50), 0);
                c.sd(p32.wrapping_add(0x68), 0);
                c.sd(p32.wrapping_add(0x78), 0);
                c.sd(p32.wrapping_add(0x88), 0);
                let mips_now = c.lw(tex.wrapping_add(TEX_INFO_MIPS));
                c.sd(p32.wrapping_add(0x98), 0x0e);
                let mut a0_p18 = (0x1000_0000u64 << 32) | 1;
                if i == mips_now {
                    a0_p18 = (0x1000_0000u64 << 32) | 0x8001;
                }
                c.sd(p32.wrapping_add(0xa8), 0x3f);
                c.sd(p32.wrapping_add(0xa0), 0);
                c.sd(p32.wrapping_add(0x90), a0_p18);

                i = sx((i as u32).wrapping_add(1));
                let mips_end = c.lw(tex.wrapping_add(TEX_INFO_MIPS));
                let more = !((mips_end as i64) < (i as i64));
                p = sx((p as u32).wrapping_add(0xb0));
                if more {
                    if event_due(c) {
                        deliver_event_here(c, EMIT_UPLOAD_LOOP_HEAD);
                    }
                    continue;
                } else {
                    break;
                }
            }
        }

        call_full(
            c,
            TEX_MAN_EMIT_PATH3_WINDOW,
            [sx(this), sx(frame), 0, 0, 0, 0, 0, 0],
        )?;
        let d_after = c.lw(frame) as u32;
        c.sw(dma, sx(d_after));
        c.sw(gif, p);
        Ok(sx(gif))
    })
}

fn a_tex_man_emit_image_upload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_emit_image_upload(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_ret(c, ra, r);
}

// --- Adapters / install table. -----------------------------------------------------------------

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_91f8, a_graphics_man_ctor, "GraphicsMan_ctor"),
    (
        0x0036_7230,
        a_tex_man_destroy_nb_tex_info_array,
        "TexMan_DestroyNBTexInfoArray",
    ),
    (
        0x0036_7310,
        a_texman_destroy_btexinfo_array,
        "TexMan_DestroyBTexInfoArray",
    ),
    (
        0x0036_7d20,
        a_texman_update_texture_data,
        "TexMan_UpdateTextureData",
    ),
    (
        0x0036_8170,
        a_tex_man_emit_image_upload,
        "TexMan_EmitImageUpload",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::SP as STACK_TOP;
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row
    /// `ps2graphicsman_3`).
    const GATE: u32 = DATA + 0x3af0;
    const MAGIC: u32 = 0x5e25_0040;
    /// Private fixture range: `DATA + 0x16c_0000 .. DATA + 0x170_0000`.
    const FIX: u32 = DATA + 0x16c_0000;
    const RESULT: u32 = FIX;

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, MEMSET, ra);
    }

    fn fake_ea_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_memset),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EA_MEMSET, ra);
    }

    fn fake_ea_memcopy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_memcopy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EA_MEMCOPY, ra);
    }

    fn fake_evict(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_evict),
                ssx3_ee::s12::f_00369098__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, TEX_MAN_EVICT_TEXTURE, ra);
    }

    fn fake_emit_path3(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_emit_path3),
                ssx3_ee::s12::f_00368138__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, TEX_MAN_EMIT_PATH3_WINDOW, ra);
        if c.pc != ra {
            return;
        }
        let a1 = c.g[A1][0] as u32;
        let p = c.bus.read32(a1);
        let header = (((0x0045_0000u32 - 0x4e00) as u64) << 32) | 0x3000_0022u64;
        c.bus.write64(p, header);
        c.bus.write64(p.wrapping_add(8), 0);
        let next = sx(p.wrapping_add(0x10));
        c.sw(a1, next);
        c.g[V0][0] = next;
    }

    fn install_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_memset,
            prev_cell(fake_memset),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
            fake_ea_memset,
            prev_cell(fake_ea_memset),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
            fake_ea_memcopy,
            prev_cell(fake_ea_memcopy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00369098),
            fake_evict,
            prev_cell(fake_evict),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00368138),
            fake_emit_path3,
            prev_cell(fake_emit_path3),
        );
    }

    // --- GraphicsMan_ctor. --------------------------------------------------------------------

    const CTOR_SELF: u32 = FIX + 0x1000;
    const CTOR_ZERO_VECTOR: u32 = 0x004a_5960;
    const CTOR_DEFAULT_STATE: u32 = 0x0050_1420;
    const CTOR_NO_TEXTURE_PAIR: u32 = 0x004a_5a10;

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s12::f_003691f8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_ctor(c: &mut Cpu) {
        a_graphics_man_ctor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Branches reached over 48 seeds:
    /// - the 4 state-record `memset` calls, the `+0xed8` zero and the default-state `memset`;
    /// - the `EA_MemSet` fill call with `-1` whole lane and `0x158` bytes;
    /// - 4- and 8-byte aligned manager base (the unaligned state/vector copies);
    /// - whole 64-bit `self` return with zero/noncanonical high words;
    /// - seeded `0x501420` and `0x4a5960`/`0x4a5a10` globals (the set-bits read-modify order
    ///   and the vector/no-texture copy).
    #[test]
    fn graphics_man_ctor_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x3691f8, 0x0036_91f8);
                fill(c, &mut r, CTOR_SELF, 0x1300 / 4);
                fill(c, &mut r, CTOR_DEFAULT_STATE, 4);
                fill(c, &mut r, CTOR_ZERO_VECTOR, 2);
                fill(c, &mut r, CTOR_NO_TEXTURE_PAIR, 1);
                let self_at = CTOR_SELF + if seed % 2 == 0 { 0 } else { 4 };
                c.g[A0][0] = high_bits(&mut r, seed) | self_at as u64;
                c.g[GP][0] = GAME_GP as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_DestroyNBTexInfoArray / TexMan_DestroyBTexInfoArray. --------------------------

    fn old_destroy_nb(c: &mut Cpu) {
        ssx3_ee::s12::f_00367230__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_destroy_nb(c: &mut Cpu) {
        a_tex_man_destroy_nb_tex_info_array(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn old_destroy_b(c: &mut Cpu) {
        ssx3_ee::s12::f_00367310__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_destroy_b(c: &mut Cpu) {
        a_texman_destroy_btexinfo_array(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Both purge countdowns are empty: no calls, no RAM writes, final `v0` `-2`; the fixture
    /// varies the incoming registers/RAM to prove neither side observes them.
    #[test]
    fn tex_man_destroy_nb_tex_info_array_boundary() {
        fakes::boundary_mapped(
            old_destroy_nb,
            new_destroy_nb,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x367230, 0x0036_7230);
                fill(c, &mut r, FIX + 0x1000, 0x40);
                c.bus.write64(RESULT, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn texman_destroy_btexinfo_array_boundary() {
        fakes::boundary_mapped(
            old_destroy_b,
            new_destroy_b,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x367310, 0x0036_7310);
                fill(c, &mut r, FIX + 0x1000, 0x40);
                c.bus.write64(RESULT, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_UpdateTextureData. ------------------------------------------------------------

    const UPD_MAN: u32 = FIX + 0x1000;
    const UPD_REC: u32 = FIX + 0x2000;

    fn old_update(c: &mut Cpu) {
        ssx3_ee::s12::f_00367d20__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_update(c: &mut Cpu) {
        a_texman_update_texture_data(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Branches reached over 60 seeds:
    /// - `a9` zero (only evict), `a9` nonzero with `a2` zero/nonzero and `a8` zero/nonzero;
    /// - `a2` zero, small, noncanonical high word with zero low word (whole 64-bit check) and
    ///   full 64-bit value;
    /// - `a8`/`a9` stack words zero, positive and with the `lw` sign extension;
    /// - CLUT count shifts with bpp 0, 4, 8, 31, negative, 32 and random;
    /// - evict call with a clean and noncanonical incoming `a0`/`a1` high words.
    #[test]
    fn texman_update_texture_data_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_update,
            new_update,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x367d20, 0x0036_7d20);
                fill(c, &mut r, UPD_MAN, 0x40 / 4);
                fill(c, &mut r, UPD_REC, 0x80 / 4);
                let idx = seed % 4;
                c.bus.write32(
                    UPD_MAN.wrapping_add(TEX_MAN_SLOTS).wrapping_add(idx * 4),
                    UPD_REC,
                );
                c.bus.write32(UPD_REC + TEX_INFO_DATA_BYTES, r.next_u32());
                c.bus.write32(
                    UPD_REC + TEX_INFO_BPP,
                    match seed % 8 {
                        0 => 0,
                        1 => 4,
                        2 => 31,
                        3 => 32,
                        4 => 0xffff_ffff,
                        5 => 8,
                        _ => r.next_u32(),
                    },
                );
                c.bus.write32(UPD_REC + TEX_INFO_PIXELS, r.next_u32());
                c.bus.write32(UPD_REC + TEX_INFO_CLUT, r.next_u32());
                let a2 = match seed % 4 {
                    0 => 0u64,
                    1 => r.next_u32() as u64,
                    2 => 0x0000_0001_0000_0000u64,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                let a8_word = if seed % 3 == 0 { 0 } else { r.next_u32() };
                let a9_word = if seed % 5 == 0 { 0 } else { r.next_u32() };
                c.bus.write32(STACK_TOP, a8_word);
                c.bus.write32(STACK_TOP.wrapping_add(8), a9_word);
                let a0_word = high_bits(&mut r, seed) | UPD_MAN as u64;
                let a1_word = if idx == 0 {
                    0
                } else {
                    high_bits(&mut r, seed / 2) | idx as u64
                };
                c.g[A0][0] = a0_word;
                c.g[A1][0] = a1_word;
                c.g[A2][0] = a2;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_EmitImageUpload. --------------------------------------------------------------

    const IMG_MAN: u32 = FIX + 0x1000;
    const IMG_TEX: u32 = FIX + 0x2000;
    const IMG_DMA: u32 = FIX + 0x3000;
    const IMG_GIF: u32 = FIX + 0x3008;
    const IMG_D: u32 = FIX + 0x4000;
    const IMG_PKT: u32 = FIX + 0x10000;

    fn old_upload(c: &mut Cpu) {
        ssx3_ee::s12::f_00368170__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_upload(c: &mut Cpu) {
        a_tex_man_emit_image_upload(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Branches reached over 72 seeds:
    /// - texture format `psm` 10 (both dimensions halved), 9 (`fmt=0x1b`, shift 6), 12 with
    ///   equal width/height (`w>>1, h>>2`) and unequal (`w>>2, h>>1`), and others (format field
    ///   from TEX0);
    /// - mips `-1` (loop skipped) and levels 0..3 (one to four packets, `i == levels` last-level
    ///   tag on the final packet);
    /// - every page-size table outcome: bpp 4, 8, 15/16, default in-range 5/24/32, and
    ///   out-of-range bpp 0/3/40;
    /// - noncanonical high words in the manager/pointer arguments, and the `TexMan_EmitPath3Window`
    ///   call updating the lent cursor word read back into `*dma` (plus `*gif` advanced on a
    ///   seeded packet buffer).
    #[test]
    fn tex_man_emit_image_upload_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_upload,
            new_upload,
            72,
            &|c, seed| {
                elf_image(c);
                let mut r = prepare(c, seed, 0x368170, 0x0036_8170);
                fill(c, &mut r, IMG_MAN, 0x40 / 4);
                fill(c, &mut r, IMG_TEX, 0x80 / 4);
                fill(c, &mut r, IMG_D, 0x40 / 4);
                fill(c, &mut r, IMG_PKT, 0x1000 / 4);
                let idx = seed % 3;
                c.bus.write32(
                    IMG_MAN.wrapping_add(TEX_MAN_SLOTS).wrapping_add(idx * 4),
                    IMG_TEX,
                );
                let (fmt_code, tw_log, th_log, bpp, mips) = match seed % 12 {
                    0 => (0x0a, 4, 4, 4u32, 0u32),
                    1 => (0x09, 5, 3, 8, 1),
                    2 => (0x0c, 5, 5, 15, 2),
                    3 => (0x0c, 4, 3, 16, 0),
                    4 => (0x02, 6, 4, 32, 3),
                    5 => (0x0a, 3, 5, 3, 0xffff_ffff),
                    6 => (0x08, 4, 4, 40, 1),
                    7 => (0x09, 2, 2, 5, 0),
                    8 => (0x00, 7, 1, 32, 2),
                    9 => (0x0b, 3, 7, 0, 1),
                    10 => (0x0c, 6, 6, 24, 0),
                    _ => (0x0c, 2, 4, 8, 3),
                };
                let fmt_bits = ((seed / 12) % 64) as u64;
                let mut tex0 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                tex0 &= !((0x3fu64 << 20) | (0xfu64 << 26) | (0xfu64 << 30));
                tex0 |= (fmt_bits << 20)
                    | (((tw_log & 0xf) as u64) << 26)
                    | (((th_log & 0xf) as u64) << 30);
                c.bus.write32(IMG_TEX + TEX_INFO_FORMAT, fmt_code);
                c.bus.write32(IMG_TEX + TEX_INFO_BPP, bpp);
                c.bus.write32(IMG_TEX + TEX_INFO_PIXELS, r.next_u32());
                c.bus.write32(IMG_TEX + TEX_INFO_MIPS, mips);
                c.bus.write32(IMG_TEX + TEX_INFO_DBP, r.next_u32());
                c.bus.write64(IMG_TEX + TEX_INFO_TEX0, tex0);
                c.bus.write32(IMG_DMA, IMG_D);
                c.bus.write32(IMG_GIF, IMG_PKT);
                c.g[A0][0] = high_bits(&mut r, seed) | IMG_MAN as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | IMG_DMA as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 5) | IMG_GIF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
