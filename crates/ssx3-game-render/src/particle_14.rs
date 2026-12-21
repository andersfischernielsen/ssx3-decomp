//! `particle_14` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-14`): the display-mode setter, the texture-shape uploader, the
//! texture-data forwarding wrapper and the filled-circle debug drawer.
//!
//! The graphics manager, its display v-table, the mode state, texture manager, shape/temporary
//! upload buffers, the static unit ring (`0x004f_fbc0` and its built flag at `gp+0x28b0`), the
//! render state and the vertex buffer stay in guest RAM at their real layouts, reached through
//! the named offsets below. Calls into code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes (the v-table methods are read from the manager's
//! v-table at their real slots), so the call logs match the generated twins'.
//!
//! Floats: `PS2GraphicsMan_v87`'s matrix-vector product and ring-point scale/add run on [`VuF32`]
//! in the old `mula`/`madda`/`madda`/`madd` and `mul`/`add` order; the colour scale/truncation and
//! the 3000/2000/750 distance comparisons use [`FpuF32`] (`mul.s`/`cvt.w.s`/`c.lt.s` order, the
//! thresholds and ring sines read from the game's `.lit4` at `gp - offset` as the old body does).
//! `Renderer_SetDisplayMode` does only integer page arithmetic (low 32-bit product) and reads
//! the real display-mode tables through the same page-row rule the generated dispatch tables
//! encode.
//!
//! Rule 4 bridge: `PS2GraphicsMan_v87` keeps the old `0x410`-byte stack frame for the 17-entry
//! vertex buffer (0x30 bytes each, colour ints at +0x10..+0x1c, position at +0x20..+0x2f) that it
//! fills and lends to the v-table draw call. `PS2GraphicsMan_v48` and `PS2GraphicsMan_v49` keep
//! their old frame sizes (`0xc0`/`0x20`) while the legacy upload callees read the outgoing stack
//! arguments at `sp+0`/`sp+8`.
//!
//! Not reproduced on purpose: cycle charges; guest saved registers and frame scratch other than
//! the vertex buffer and outgoing stack arguments; the old VU0 VF/ACC leftovers and FPU
//! scratch/condition bit; stale argument registers for callees that ignore them (for example
//! `a3` of `Gs_IsValidFramePsm` and `a1`..`a3` of the no-argument v-table state calls); the
//! kernel cache flush `FlushCache` in `Renderer_SetDisplayMode`; and event back-edge timing (native
//! code charges no cycles; the 60 Hz fixtures never make an event due). `Renderer_SetDisplayMode`
//! polls `GS_CSR.VSINT` with a scanline-bounded wait that delivers due events instead of spinning
//! forever; its old resumable entry at `0x0037c0f8` is no longer a separate entry point.

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GS_IS_VALID_FRAME_PSM: u32 = 0x0037_bd38;
const TEX_MAN_RESET_VRAM: u32 = 0x0036_7078;
const TEX_MAN_ALLOC_FRAME_BUFFER: u32 = 0x0036_73d8;
const TEX_MAN_INIT_TEMP_HEAP: u32 = 0x0036_7340;
const SCE_GS_RESET_GRAPH: u32 = 0x003f_d910;
const EA_TIMER_SET_VIDEO_MODE: u32 = 0x003e_6690;
const RENDERER_SET_DISPLAY_REGS: u32 = 0x0038_2af0;
const TEX_MAN_UPDATE_TEXTURE_DATA: u32 = 0x0036_7d20;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_MOVE: u32 = 0x003e_6188;
const EAC_UNPACK: u32 = 0x003b_47f8;
const MEM_FREE: u32 = 0x0025_23a8;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `PS2GraphicsMan` fields.
const GM_CUR_STATE: u32 = 0xe84;
const GM_DISPLAY: u32 = 0x10d8;
const GM_TEXTURES: u32 = 0x18f4;

/// Display-mode fields.
const DISP_HEIGHT: u32 = 0x5a58;
const WIDTH: u32 = 0x5a30;
const HEIGHT: u32 = 0x5a34;
const DISP_PSM: u32 = 0x5a38;
const DRAW_PSM: u32 = 0x5a3c;
const MODE: u32 = 0x5a40;
const INTERLACE: u32 = 0x5a44;
const FFMODE: u32 = 0x5a46;
const OMODE: u32 = 0x5a48;
const PROGRESSIVE: u32 = 0x5a4c;
const WIDTH_PAGES: u32 = 0x5a50;
const DISP_WIDTH: u32 = 0x5a54;
const DISP_WIDTH_PAGES: u32 = 0x5a5c;
const F5A60: u32 = 0x5a60;
const MAGH: u32 = 0x5a64;
const DISP_PAGES: u32 = 0x5a68;
const DRAW_PAGES: u32 = 0x5a6c;
const Z_PAGES: u32 = 0x5a70;
const FLIP_COUNT: u32 = 0x5a74;
const DRAW_FB: u32 = 0x5a78;
const DISP_FB: u32 = 0x5a7c;
const Z_BUF: u32 = 0x5a80;
const DISP_16BIT: u32 = 0x59d0;

const BOTH_24: u64 = (1u64 << 32) | 1;
const DTV480P: u64 = 0x50;
const GS_CSR: u32 = 0x1200_1000;
const CSR_VSINT: u64 = 0x8;
const SET_DISPLAY_MODE_VSYNC_WAIT: u32 = 0x0037_c0f8;

/// `PS2GraphicsMan_v48` upload slot and `"unpack"` name.
const UPLOAD_SLOT: u32 = 0x188;
const UNPACK_NAME: u32 = 0x004a_4390;

/// `PS2GraphicsMan_v87` ring, v-table slots, `.lit4` constants and state/vertex layout.
const V87_RING_END: u32 = 0x0050_0000;
const V87_RING: u32 = V87_RING_END - 0x440;
const V87_RING_BUILT: u32 = 0x28b0;
const V87_FAR: u32 = 0x2758;
const V87_NEAR: u32 = 0x2754;
const V87_VERTS_HEAD: u32 = 0x0038_23f0;
const V87_RING_HEAD: u32 = 0x0038_2430;
const V87_VERTS: u32 = 0x60;
const V87_VERT_SIZE: u32 = 0x30;
const V87_SLOT_MATRIX: u32 = 0x118;
const V87_SLOT_BEGIN: u32 = 0xf8;
const V87_SLOT_END: u32 = 0x128;
const V87_SLOT_DRAW: u32 = 0x248;
const V87_SLOT_PASS_END: u32 = 0x100;
const PRIM_MASK: u64 = 0xffff_ffff_ffff_ff83;
const STATE_FLAGS: u64 = 4;

/// One scanline of the NTSC frame and the wait-round bound (about a second).
const HSYNC_CYCLES: u64 = 294_912_000 * 1001 / 60_000 / 263;
const MAX_WAIT_ROUNDS: u32 = 0x4000;

// --- Helpers. ----------------------------------------------------------------------------------

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered on unwind (the old prologue/epilogue).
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

/// Advance a hardware polling round to the next event (at most one scanline) and deliver due
/// events; halt after about a second of rounds.
fn wait_round(c: &mut Cpu, round: &mut u32, head: u32, what: &str) -> bool {
    *round += 1;
    if *round > MAX_WAIT_ROUNDS {
        (c.hooks.fatal)(c, head, what);
        return false;
    }
    let step = c.next_event.saturating_sub(c.cycles).clamp(1, HSYNC_CYCLES);
    c.cycles = c.cycles.saturating_add(step);
    if c.cycles >= c.next_event {
        deliver_event_here(c, head);
    }
    true
}

fn display_magh(disp_width: u64) -> Option<u64> {
    if disp_width == 0x180 {
        return Some(6);
    }
    if disp_width < 0x181 {
        if disp_width == 0x100 {
            return Some(9);
        }
        if disp_width == 0x140 {
            return Some(7);
        }
        return None;
    }
    if disp_width == 0x200 {
        return Some(4);
    }
    if disp_width == 0x280 {
        return Some(3);
    }
    None
}

fn gs_page_rows(psm: u64) -> Option<u32> {
    match psm {
        0x00 | 0x01 | 0x30 | 0x31 => Some(32),
        0x02 | 0x0a | 0x32 | 0x3a => Some(64),
        _ => None,
    }
}

fn gs_pages_up(v: u64, rows: u32) -> u64 {
    let shift = rows.trailing_zeros();
    sx((v as u32).wrapping_add(rows - 1) >> shift)
}

fn q_lanes(q: u128) -> [VuF32; 4] {
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn lanes_q(v: [VuF32; 4]) -> u128 {
    (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96)
}

fn v87_vtable(c: &mut Cpu, this: u32, slot: u32) -> (u64, u32) {
    let vt = c.lw(this.wrapping_add(GM_DISPLAY)) as u32;
    let delta = c.lh(vt.wrapping_add(slot));
    let method = c.lw(vt.wrapping_add(slot + 4)) as u32;
    (delta, method)
}

// --- Renderer_SetDisplayMode (0x0037bd98). -----------------------------------------------------

/// `int Renderer_SetDisplayMode(PS2GraphicsMan* self, int dispWidth, int dispHeight, int width,
/// int height, int dispPsm, int drawPsm, int zPsm, short resetMode, short interlace, short
/// ffMode, int progressive)` (0x37bd98): validate the draw/depth formats, record the mode,
/// magnification, display sizes and buffer pages, reset the VRAM heap and allocate the draw,
/// display and depth buffers, initialise the temporary heap after the right buffer, acknowledge
/// `CSR.VSINT`, wait for the next v-sync, reset the GS, set the timer's video mode and the display
/// registers; return 0 on an invalid format, otherwise 1. The kernel cache flush is omitted.
pub fn renderer_set_display_mode(
    c: &mut Cpu,
    this_full: u64,
    disp_width: u64,
    disp_height: u32,
    width: u32,
    height: u32,
    disp_psm: u32,
    draw_psm: u64,
    z_psm: u64,
    reset_mode: u64,
    interlace: u64,
    ff_mode: u64,
    progressive: u64,
) -> R<u32> {
    let valid = call_full(
        c,
        GS_IS_VALID_FRAME_PSM,
        [this_full, draw_psm, z_psm, 0, 0, 0, 0, 0],
    )?;
    if valid == 0 {
        return Ok(0);
    }
    let gm = this_full as u32;
    c.sw(gm.wrapping_add(DISP_HEIGHT), disp_height as u64);
    c.sw(gm.wrapping_add(WIDTH), width as u64);
    c.sw(gm.wrapping_add(HEIGHT), height as u64);
    c.sw(gm.wrapping_add(DRAW_PSM), draw_psm);
    let stored_disp_psm = sx(disp_psm);
    c.sw(gm.wrapping_add(MODE), z_psm);
    c.sw(gm.wrapping_add(DISP_PSM), stored_disp_psm);
    c.sh(gm.wrapping_add(INTERLACE), interlace);
    c.sh(gm.wrapping_add(FFMODE), ff_mode);
    c.sw(gm.wrapping_add(FLIP_COUNT), 0);
    c.sw(gm.wrapping_add(DISP_WIDTH), disp_width);
    c.sh(gm.wrapping_add(OMODE), 2);
    c.sw(gm.wrapping_add(F5A60), 0);
    c.sw(gm.wrapping_add(PROGRESSIVE), progressive);
    if let Some(magh) = display_magh(disp_width) {
        c.sw(gm.wrapping_add(MAGH), magh);
    }

    let width_w = c.lw(gm.wrapping_add(WIDTH));
    let disp_width_w = c.lw(gm.wrapping_add(DISP_WIDTH));
    let disp_psm_w = c.lw(gm.wrapping_add(DISP_PSM));
    let width_pages = gs_pages_up(width_w, 64);
    let disp_width_pages = gs_pages_up(disp_width_w, 64);
    c.sw(gm.wrapping_add(WIDTH_PAGES), width_pages);
    c.sw(gm.wrapping_add(DISP_WIDTH_PAGES), disp_width_pages);
    if disp_psm_w < 0x3b {
        if let Some(rows) = gs_page_rows(disp_psm_w) {
            let disp_height_w = c.lw(gm.wrapping_add(DISP_HEIGHT));
            let disp_width_pages_w = c.lw(gm.wrapping_add(DISP_WIDTH_PAGES));
            let sixteen = (rows == 64) as u64;
            c.sw(gm.wrapping_add(DISP_16BIT), sixteen);
            let hp = gs_pages_up(disp_height_w, rows);
            let pages = sx((disp_width_pages_w as u32).wrapping_mul(hp as u32));
            c.sw(gm.wrapping_add(DISP_PAGES), pages);
        }
    }

    let draw_psm_w = c.lw(gm.wrapping_add(DRAW_PSM));
    if draw_psm_w < 0x3b {
        if let Some(rows) = gs_page_rows(draw_psm_w) {
            let height_w = c.lw(gm.wrapping_add(HEIGHT));
            let width_pages_w = c.lw(gm.wrapping_add(WIDTH_PAGES));
            let hp = gs_pages_up(height_w, rows);
            let pages = sx((width_pages_w as u32).wrapping_mul(hp as u32));
            c.sw(gm.wrapping_add(DRAW_PAGES), pages);
        }
    }

    let mode_w = c.lw(gm.wrapping_add(MODE));
    let z_rows = if mode_w < 0x30 {
        None
    } else if mode_w < 0x32 {
        Some(32)
    } else if mode_w == 0x32 || mode_w == 0x3a {
        Some(64)
    } else {
        None
    };
    if let Some(rows) = z_rows {
        let height_w = c.lw(gm.wrapping_add(HEIGHT));
        let width_pages_w = c.lw(gm.wrapping_add(WIDTH_PAGES));
        let hp = gs_pages_up(height_w, rows);
        let pages = sx((width_pages_w as u32).wrapping_mul(hp as u32));
        c.sw(gm.wrapping_add(Z_PAGES), pages);
    }

    let texman = c.lw(gm.wrapping_add(GM_TEXTURES));
    let _ = call_full(c, TEX_MAN_RESET_VRAM, [texman, 0, 0, 0, 0, 0, 0, 0])?;

    let mut prev_alloc: Option<u64> = None;
    for (pages_off, prev_off) in [
        (DRAW_PAGES, None),
        (DISP_PAGES, Some(DRAW_FB)),
        (Z_PAGES, Some(DISP_FB)),
    ] {
        let pages = c.lw(gm.wrapping_add(pages_off));
        let size = sx((pages as u32) << 13);
        if let Some(prev_off) = prev_off {
            c.sw(gm.wrapping_add(prev_off), prev_alloc.unwrap_or(0));
        }
        let ret = call_full(
            c,
            TEX_MAN_ALLOC_FRAME_BUFFER,
            [texman, size, 0, 0, 0, 0, 0, 0],
        )?;
        prev_alloc = Some(ret);
    }
    let z_buf = prev_alloc.unwrap_or(0);
    let disp_draw_psm = c.ld(gm.wrapping_add(DISP_PSM));
    let both_24 = disp_draw_psm == BOTH_24;
    c.sw(gm.wrapping_add(Z_BUF), z_buf);

    if both_24 {
        let width_w = c.lw(gm.wrapping_add(WIDTH));
        let height_w = c.lw(gm.wrapping_add(HEIGHT));
        let disp_height_w = c.lw(gm.wrapping_add(DISP_HEIGHT));
        let disp_width_w = c.lw(gm.wrapping_add(DISP_WIDTH));
        let frame_px = (width_w as u32).wrapping_mul(height_w as u32);
        let draw_fb = c.lw(gm.wrapping_add(DRAW_FB));
        let disp_px = (disp_width_w as u32).wrapping_mul(disp_height_w as u32);
        let texman2 = c.lw(gm.wrapping_add(GM_TEXTURES));
        let a1 = sx((draw_fb as u32) << 11);
        let a2 = sx(disp_px.wrapping_add(frame_px << 1));
        let _ = call_full(c, TEX_MAN_INIT_TEMP_HEAP, [texman2, a1, a2, 0, 0, 0, 0, 0])?;
    } else {
        let disp_psm_w = c.lw(gm.wrapping_add(DISP_PSM));
        if disp_psm_w != 1 {
            let height_w = c.lw(gm.wrapping_add(HEIGHT));
            let a1 = sx((z_buf as u32) << 11);
            let width_w = c.lw(gm.wrapping_add(WIDTH));
            let frame_px = width_w.wrapping_mul(height_w) & 0xffff_ffff;
            let texman2 = c.lw(gm.wrapping_add(GM_TEXTURES));
            let _ = call_full(
                c,
                TEX_MAN_INIT_TEMP_HEAP,
                [texman2, a1, sx(frame_px as u32), 0, 0, 0, 0, 0],
            )?;
        } else {
            let height_w = c.lw(gm.wrapping_add(HEIGHT));
            let disp_width_w = c.lw(gm.wrapping_add(DISP_WIDTH));
            let disp_height_w = c.lw(gm.wrapping_add(DISP_HEIGHT));
            let width_w = c.lw(gm.wrapping_add(WIDTH));
            let disp_px = (disp_width_w as u32).wrapping_mul(disp_height_w as u32);
            let disp_fb = c.lw(gm.wrapping_add(DISP_FB));
            let frame_px = (width_w as u32).wrapping_mul(height_w as u32);
            let texman2 = c.lw(gm.wrapping_add(GM_TEXTURES));
            let a1 = sx((disp_fb as u32) << 11);
            let a2 = sx(disp_px.wrapping_add(frame_px));
            let _ = call_full(c, TEX_MAN_INIT_TEMP_HEAP, [texman2, a1, a2, 0, 0, 0, 0, 0])?;
        }
    }

    // Acknowledge VSINT and wait for the next v-sync.
    c.sd(GS_CSR, CSR_VSINT);
    if (c.ld(GS_CSR) & CSR_VSINT) == 0 {
        let mut rounds = 0u32;
        while (c.ld(GS_CSR) & CSR_VSINT) == 0 {
            if !wait_round(
                c,
                &mut rounds,
                SET_DISPLAY_MODE_VSYNC_WAIT,
                "Renderer_SetDisplayMode: GS CSR.VSINT never arrives",
            ) {
                return Err(Unwound);
            }
        }
    }

    let interlace_w = c.lh(gm.wrapping_add(INTERLACE));
    let _csr = c.ld(GS_CSR);
    let mode = if progressive != 0 {
        DTV480P
    } else {
        c.lh(gm.wrapping_add(OMODE))
    };
    let ff_w = c.lh(gm.wrapping_add(FFMODE));
    let _ = call_full(
        c,
        SCE_GS_RESET_GRAPH,
        [reset_mode, interlace_w, mode, ff_w, 0, 0, 0, 0],
    )?;
    let timer_mode = if progressive == 0 { 1u64 } else { 3u64 };
    let _ = call_full(
        c,
        EA_TIMER_SET_VIDEO_MODE,
        [timer_mode, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        RENDERER_SET_DISPLAY_REGS,
        [this_full, 0, 1, 0, 0, 0, 0, 0],
    )?;
    Ok(1)
}

fn a_renderer_set_display_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let reset_mode = c.lh(sp);
    let interlace = c.lh(sp.wrapping_add(8));
    let ff_mode = c.lh(sp.wrapping_add(0x10));
    let progressive = c.lw(sp.wrapping_add(0x18));
    let r = renderer_set_display_mode(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        reset_mode,
        interlace,
        ff_mode,
        progressive,
    );
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- PS2GraphicsMan_v48 (0x0037d0b0). ----------------------------------------------------------

fn v48_clut_format(
    c: &mut Cpu,
    shape: u32,
    shape_head: u32,
    psm: u64,
    psm_flagged: u64,
) -> (u64, u64, u64) {
    let header_flag = c.lw(shape.wrapping_add(0xc));
    let next = sx(((shape_head as i32) >> 8) as u32);
    let sub = if next == 0 {
        0u32
    } else {
        shape.wrapping_add(next as u32)
    };
    let flag2000 = header_flag & 0x2000;
    let clut_flag = c.lw(sub.wrapping_add(0xc)) & 0x1000;
    let psm_out = if flag2000 != 0 { psm_flagged } else { psm };
    let clut = if clut_flag != 0 {
        let off = c.lw(sub.wrapping_add(0x10));
        sx(sub.wrapping_add(off as u32))
    } else {
        sx(sub.wrapping_add(0x10))
    };
    (psm_out, 1, clut)
}

/// `void PS2GraphicsMan::v48(int a1, Shape* shape, int a3)` (0x37d0b0): upload a shape's texture.
/// The format byte picks the PSM (1: 0xb/0xc and 2: 9/0xa with a CLUT, 3: 2, 5: 0, others 0); an
/// EAC-packed payload (`0x10, 0xfb` and a 24-bit big-endian size) is unpacked into a new
/// `"unpack"` buffer and freed afterwards. Calls v-table slot +0x188 with `(a1, pixels, width,
/// height, header >> 28, psm, has_clut)` and the CLUT and `a3` on the callee stack.
pub fn ps2_graphics_man_v48(c: &mut Cpu, this: u32, a1: u32, shape_full: u64, a3: u32) -> R<()> {
    with_frame(c, 0xc0, |c, frame| -> R<()> {
        let shape = shape_full as u32;
        let format = c.lbu(shape);
        let mut psm = 0u64;
        let mut has_clut = 0u64;
        let mut clut = 0u64;
        if format == 2 {
            let head = c.lw(shape) as u32;
            let (p, h, cl) = v48_clut_format(c, shape, head, 9, 0xa);
            psm = p;
            has_clut = h;
            clut = cl;
        } else if format < 3 {
            if format == 1 {
                let head = c.lw(shape) as u32;
                let (p, h, cl) = v48_clut_format(c, shape, head, 0xb, 0xc);
                psm = p;
                has_clut = h;
                clut = cl;
            }
        } else if format == 3 {
            psm = 2;
        } else if format == 5 {
            psm = 0;
        }

        let first_byte = c.lbu(shape.wrapping_add(0x10));
        let shape_10 = sx(shape.wrapping_add(0x10));
        let mut allocated = false;
        let mut tmp_full = 0u64;
        let pixels: u64;
        let header: u64;
        if first_byte == 0x10 {
            let second = c.lbu(shape.wrapping_add(0x11));
            if second == 0xfb {
                allocated = true;
                let b2 = c.lbu(shape.wrapping_add(0x12)) as u32;
                let b3 = c.lbu(shape.wrapping_add(0x13)) as u32;
                let b4 = c.lbu(shape.wrapping_add(0x14)) as u32;
                let size = sx((b2 << 16) | (b3 << 8) | b4);
                let new_size = sx(size.wrapping_add(0x10) as u32);
                tmp_full = call_full(
                    c,
                    OPERATOR_NEW_NAMED,
                    [
                        new_size,
                        sx(UNPACK_NAME),
                        0xffff_ffff_8000_0100,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                let tmp_low = tmp_full as u32;
                let _ = call_full(c, EA_MEM_MOVE, [tmp_full, shape_full, 0x10, 0, 0, 0, 0, 0])?;
                let payload = sx(tmp_low.wrapping_add(0x10));
                let _ = call_full(c, EAC_UNPACK, [shape_10, payload, 0, 0, 0, 0, 0, 0])?;
                let first = c.lbu(tmp_low) & 0x7f;
                let flags_word = c.lw(tmp_low.wrapping_add(0xc)) & 0x1000;
                c.sb(tmp_low, first);
                if flags_word == 0 {
                    pixels = payload;
                    header = c.lw(shape.wrapping_add(0xc));
                } else {
                    let off = c.lw(tmp_low.wrapping_add(0x10));
                    header = c.lw(shape.wrapping_add(0xc));
                    pixels = sx(tmp_low.wrapping_add(off as u32));
                }
            } else {
                let h = c.lw(shape.wrapping_add(0xc));
                header = h;
                if h & 0x1000 != 0 {
                    let off = c.lw(shape.wrapping_add(0x10));
                    pixels = sx(shape.wrapping_add(off as u32));
                } else {
                    pixels = shape_10;
                }
            }
        } else {
            let h = c.lw(shape.wrapping_add(0xc));
            header = h;
            if h & 0x1000 != 0 {
                let off = c.lw(shape.wrapping_add(0x10));
                pixels = sx(shape.wrapping_add(off as u32));
            } else {
                pixels = shape_10;
            }
        }

        let vt_ptr = c.lw(this.wrapping_add(GM_DISPLAY)) as u32;
        let delta = c.lh(vt_ptr.wrapping_add(UPLOAD_SLOT));
        let method = c.lw(vt_ptr.wrapping_add(UPLOAD_SLOT + 4)) as u32;
        let receiver = sx(this.wrapping_add(delta as u32));
        c.sw(frame, clut);
        c.sw(frame.wrapping_add(8), sx(a3));
        let shape_h4 = c.lh(shape.wrapping_add(4));
        let shape_h6 = c.lh(shape.wrapping_add(6));
        let _ = call_full(
            c,
            method,
            [
                receiver,
                sx(a1),
                pixels,
                shape_h4,
                shape_h6,
                sx((header as u32) >> 28),
                psm,
                has_clut,
            ],
        )?;
        if allocated {
            let _ = call_full(c, MEM_FREE, [tmp_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    })
}

fn a_ps2_graphics_man_v48(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v48(c, arg(c, 0), arg(c, 1), arg64(c, 2), arg(c, 3));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- PS2GraphicsMan_v49 (0x0037d318). ----------------------------------------------------------

/// `void PS2GraphicsMan::v49(int a1, .., int t3, int stack0, int stack1)` (0x37d318):
/// `TexMan_UpdateTextureData` on the texture manager at `+0x18f4` with the same register
/// arguments and the two stack arguments copied down into its frame.
pub fn ps2_graphics_man_v49(
    c: &mut Cpu,
    this: u32,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    stack0: u32,
    stack1: u32,
) -> R<()> {
    with_frame(c, 0x20, |c, frame| -> R<()> {
        c.sw(frame, stack0 as u64);
        c.sw(frame.wrapping_add(8), stack1 as u64);
        let texman = c.lw(this.wrapping_add(GM_TEXTURES));
        let _ = call_full(
            c,
            TEX_MAN_UPDATE_TEXTURE_DATA,
            [texman, a1, a2, a3, t0, t1, t2, t3],
        )?;
        Ok(())
    })
}

fn a_ps2_graphics_man_v49(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let stack0 = c.lw(sp) as u32;
    let stack1 = c.lw(sp.wrapping_add(8)) as u32;
    let r = ps2_graphics_man_v49(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        stack0,
        stack1,
    );
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- PS2GraphicsMan_v87 (0x00382170). ----------------------------------------------------------

/// `void PS2GraphicsMan::v87(const Vec4* center, const float* rgba, int segments, float radius)`
/// (0x382170): draw a filled circle facing the camera. The centre goes through the view matrix
/// (v-table slot +0x118); nothing is drawn beyond 3000 units. `segments > 0` is the ring step,
/// else it follows the distance (4 beyond 2000, 2 beyond 750, else 1). Builds the 16-point unit
/// ring once (flag at `gp+0x28b0`), then sends the ring points scaled by `radius` around the
/// transformed centre (colour `rgba * 128`, ints, the ring closed by its first point again)
/// through v-table slot +0x248, between +0xf8/+0x128 and +0x100, untextured (state texture -1,
/// flag bits 0x7c = 4).
pub fn ps2_graphics_man_v87(
    c: &mut Cpu,
    this: u32,
    center: u32,
    rgba: u32,
    segments: u64,
    radius: FpuF32,
) -> R<()> {
    const RING_POINTS: [(Option<usize>, Option<usize>); 16] = [
        (None, Some(0)),
        (Some(2), Some(3)),
        (Some(1), Some(1)),
        (Some(3), Some(2)),
        (Some(0), None),
        (Some(3), Some(6)),
        (Some(1), Some(4)),
        (Some(2), Some(5)),
        (None, Some(7)),
        (Some(6), Some(5)),
        (Some(4), Some(4)),
        (Some(5), Some(6)),
        (Some(7), None),
        (Some(5), Some(2)),
        (Some(4), Some(1)),
        (Some(6), Some(3)),
    ];
    with_frame(c, 0x410, |c, frame| -> R<()> {
        let (delta, method) = v87_vtable(c, this, V87_SLOT_MATRIX);
        let receiver = sx(this.wrapping_add(delta as u32));
        let matrix_ret = call_full(c, method, [receiver, 0, 0, 0, 0, 0, 0, 0])?;
        let matrix = matrix_ret as u32;

        let mut rows = [[VuF32::ZERO; 4]; 4];
        for r in 0..4u32 {
            rows[r as usize] = q_lanes(c.bus.read128(matrix.wrapping_add(0x10 * r)));
        }
        let center_q = q_lanes(c.bus.read128(center));
        let mut center_out = [VuF32::ZERO; 4];
        for l in 0..4usize {
            let mut acc = rows[0][l] * center_q[0];
            acc = VuF32::madd(acc, rows[1][l], center_q[1]);
            acc = VuF32::madd(acc, rows[2][l], center_q[2]);
            center_out[l] = VuF32::madd(acc, rows[3][l], center_q[3]);
        }

        let gp = c.g[GP][0] as u32;
        let far = FpuF32(c.bus.read32(gp.wrapping_sub(V87_FAR)));
        let beyond = far.lt(FpuF32(center_out[2].0));
        if beyond {
            // The old body's `lq v0, center` leaves the transformed centre quad in v0.
            c.g[V0][0] = (center_out[0].0 as u64) | ((center_out[1].0 as u64) << 32);
            c.g[V0][1] = (center_out[2].0 as u64) | ((center_out[3].0 as u64) << 32);
            return Ok(());
        }

        let step: u32 = if (segments as i64) > 0 {
            segments as u32
        } else {
            let z = FpuF32(center_out[2].0);
            if FpuF32(0x44fa_0000).lt(z) {
                4
            } else {
                let near = FpuF32(c.bus.read32(gp.wrapping_sub(V87_NEAR)));
                if !near.lt(z) {
                    1
                } else {
                    2
                }
            }
        };

        // The unit ring, built on first use.
        if c.lw(gp.wrapping_add(V87_RING_BUILT)) == 0 {
            let mut fregs = [0u32; 8];
            fregs[0] = 0x3f80_0000;
            fregs[7] = 0xbf80_0000;
            fregs[2] = c.bus.read32(gp.wrapping_sub(0x2750));
            fregs[3] = c.bus.read32(gp.wrapping_sub(0x274c));
            fregs[1] = c.bus.read32(gp.wrapping_sub(0x2748));
            fregs[6] = c.bus.read32(gp.wrapping_sub(0x2744));
            fregs[4] = c.bus.read32(gp.wrapping_sub(0x2740));
            fregs[5] = c.bus.read32(gp.wrapping_sub(0x273c));
            for (i, (x, y)) in RING_POINTS.iter().copied().enumerate() {
                let point = V87_RING + 0x10 * i as u32;
                let xv = match x {
                    Some(f) => fregs[f],
                    None => 0,
                };
                let yv = match y {
                    Some(f) => fregs[f],
                    None => 0,
                };
                c.bus.write32(point, xv);
                c.bus.write32(point.wrapping_add(4), yv);
                c.bus.write32(point.wrapping_add(8), 0);
                c.bus.write32(point.wrapping_add(0xc), 0);
            }
            c.sw(gp.wrapping_add(V87_RING_BUILT), 1);
        }

        // Untextured render state.
        let state = c.lw(this.wrapping_add(GM_CUR_STATE)) as u32;
        c.sh(state.wrapping_add(0x10), u64::MAX);
        let state2 = c.lw(this.wrapping_add(GM_CUR_STATE)) as u32;
        let flags = (c.lw(state2.wrapping_add(4)) & PRIM_MASK) | STATE_FLAGS;
        c.sw(state2.wrapping_add(4), flags);

        let (delta, method) = v87_vtable(c, this, V87_SLOT_BEGIN);
        let receiver = sx(this.wrapping_add(delta as u32));
        let _ = call_full(c, method, [receiver, 0, 0, 0, 0, 0, 0, 0])?;
        let (delta, method) = v87_vtable(c, this, V87_SLOT_END);
        let receiver = sx(this.wrapping_add(delta as u32));
        let _ = call_full(c, method, [receiver, 0, 0, 0, 0, 0, 0, 0])?;

        // The 17-element vertex array's empty constructor loop.
        for _ in 0..16 {
            if event_due(c) {
                deliver_event_here(c, V87_VERTS_HEAD);
            }
        }

        let radius_v = VuF32(radius.0);
        let color128 = FpuF32(0x4300_0000);
        let mut t0: u32 = 0;
        let mut count: u32 = 0;
        let step_shift = step << 4;
        let mut ring_addr = V87_RING;
        let mut color_addr = frame.wrapping_add(V87_VERTS);
        let mut pos_addr = frame.wrapping_add(V87_VERTS + 0x20);
        loop {
            let r_raw = c.bus.read32(rgba.wrapping_add(4));
            t0 = t0.wrapping_add(step);
            let g_raw = c.bus.read32(rgba.wrapping_add(8));
            count = count.wrapping_add(1);
            let b_raw = c.bus.read32(rgba.wrapping_add(0xc));
            let a_raw = c.bus.read32(rgba);
            let less = (t0 as i32 as i64) < 16;
            let r = (FpuF32(r_raw) * color128).to_i32() as u32;
            let g = (FpuF32(g_raw) * color128).to_i32() as u32;
            let b = (FpuF32(b_raw) * color128).to_i32() as u32;
            let a = (FpuF32(a_raw) * color128).to_i32() as u32;
            c.bus.write32(color_addr.wrapping_add(0x10), r);
            c.bus.write32(color_addr.wrapping_add(0x14), g);
            c.bus.write32(color_addr.wrapping_add(0x18), b);
            c.bus.write32(color_addr.wrapping_add(0x1c), a);

            let ring_q = q_lanes(c.bus.read128(ring_addr));
            let mut pos = [VuF32::ZERO; 4];
            for l in 0..4usize {
                let scaled = ring_q[l] * radius_v;
                pos[l] = center_out[l] + scaled;
            }
            c.bus.write128(pos_addr, lanes_q(pos));
            color_addr = color_addr.wrapping_add(V87_VERT_SIZE);
            ring_addr = ring_addr.wrapping_add(step_shift);
            pos_addr = pos_addr.wrapping_add(V87_VERT_SIZE);
            if !less {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, V87_RING_HEAD);
            }
        }

        // The closing vertex (ring point 0), then draw.
        let total = count.wrapping_add(1);
        let close = frame
            .wrapping_add(V87_VERTS)
            .wrapping_add(count.wrapping_mul(V87_VERT_SIZE));
        let a_raw = c.bus.read32(rgba);
        let r_raw = c.bus.read32(rgba.wrapping_add(4));
        let g_raw = c.bus.read32(rgba.wrapping_add(8));
        let b_raw = c.bus.read32(rgba.wrapping_add(0xc));
        let a = (FpuF32(a_raw) * color128).to_i32() as u32;
        let r = (FpuF32(r_raw) * color128).to_i32() as u32;
        let g = (FpuF32(g_raw) * color128).to_i32() as u32;
        let b = (FpuF32(b_raw) * color128).to_i32() as u32;
        c.bus.write32(close.wrapping_add(0x1c), a);
        c.bus.write32(close.wrapping_add(0x10), r);
        c.bus.write32(close.wrapping_add(0x14), g);
        c.bus.write32(close.wrapping_add(0x18), b);
        let ring0 = q_lanes(c.bus.read128(V87_RING));
        let mut close_pos = [VuF32::ZERO; 4];
        for l in 0..4usize {
            let scaled = ring0[l] * radius_v;
            close_pos[l] = center_out[l] + scaled;
        }
        c.bus.write128(close.wrapping_add(0x20), lanes_q(close_pos));

        let (delta, method) = v87_vtable(c, this, V87_SLOT_DRAW);
        let receiver = sx(this.wrapping_add(delta as u32));
        let verts = frame.wrapping_add(V87_VERTS);
        let _ = call_full(c, method, [receiver, sx(total), sx(verts), 0, 0, 0, 0, 0])?;

        let state = c.lw(this.wrapping_add(GM_CUR_STATE)) as u32;
        let flags = (c.lw(state.wrapping_add(4)) & PRIM_MASK) | STATE_FLAGS;
        c.sw(state.wrapping_add(4), flags);
        let (delta, method) = v87_vtable(c, this, V87_SLOT_PASS_END);
        let receiver = sx(this.wrapping_add(delta as u32));
        let _ = call_full(c, method, [receiver, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

fn a_ps2_graphics_man_v87(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v87(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3), farg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Replacements. ----------------------------------------------------------------------------

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0037_bd98,
        a_renderer_set_display_mode,
        "Renderer_SetDisplayMode",
    ),
    (0x0037_d0b0, a_ps2_graphics_man_v48, "PS2GraphicsMan_v48"),
    (0x0037_d318, a_ps2_graphics_man_v49, "PS2GraphicsMan_v49"),
    (0x0038_2170, a_ps2_graphics_man_v87, "PS2GraphicsMan_v87"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_14`).
    const GATE: u32 = DATA + 0x3970;
    const MAGIC: u32 = 0x5e25_0028;

    /// This module's private fixture window: `DATA+0x10c_0000 .. DATA+0x110_0000`.
    const FIX: u32 = DATA + 0x10c_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_CALLS: u32 = CFG;
    const CFG_UNWIND_AT: u32 = CFG + 0x04;
    const CFG_UNWIND_PC: u32 = CFG + 0x08;
    const CFG_VALID: u32 = CFG + 0x10;
    const CFG_ALLOC_N: u32 = CFG + 0x14;
    const CFG_ALLOC0: u32 = CFG + 0x20;
    const CFG_ALLOC1: u32 = CFG + 0x28;
    const CFG_ALLOC2: u32 = CFG + 0x30;
    const CFG_RET: u32 = CFG + 0x40;
    const CFG_TMP_RET: u32 = CFG + 0x50;
    const CFG_MATRIX_RET: u32 = CFG + 0x58;

    const V48_JOURNAL: u32 = FIX + 0x1000;
    const V87_VJOURNAL: u32 = FIX + 0x1400;
    const V49_JOURNAL: u32 = FIX + 0x1800;

    // Renderer_SetDisplayMode fixture objects.
    const SET_GM: u32 = FIX + 0x4000;
    const SET_TEXMAN: u32 = FIX + 0x3_3000;

    // PS2GraphicsMan_v48 fixture objects.
    const V48_GM: u32 = FIX + 0xa000;
    const V48_VT: u32 = FIX + 0xc000;
    const V48_SHAPE: u32 = FIX + 0x1_0000;
    const V48_TMP: u32 = FIX + 0x1_8000;

    // PS2GraphicsMan_v49 fixture objects.
    const V49_GM: u32 = FIX + 0x1_9000;
    const V49_TEXMAN: u32 = FIX + 0x1_a000;

    // PS2GraphicsMan_v87 fixture objects.
    const V87_GM: u32 = FIX + 0x2_0000;
    const V87_VT: u32 = FIX + 0x2_2000;
    const V87_STATE: u32 = FIX + 0x2_3000;
    const V87_MATRIX: u32 = FIX + 0x2_4000;
    const V87_CENTER: u32 = FIX + 0x2_4100;
    const V87_RGBA: u32 = FIX + 0x2_4200;

    const UNWIND_PC: u32 = 0x00de_ad00;

    const V48_UPLOAD_TARGET: u32 = FAKE;
    const V87_MATRIX_TARGET: u32 = FAKE + 0x10;
    const V87_BEGIN_TARGET: u32 = FAKE + 0x20;
    const V87_END_TARGET: u32 = FAKE + 0x30;
    const V87_DRAW_TARGET: u32 = FAKE + 0x40;
    const V87_PASS_END_TARGET: u32 = FAKE + 0x50;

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

    fn clear_words(c: &mut Cpu, addr: u32, words: u32) {
        for i in 0..words {
            put32(c, addr.wrapping_add(4 * i), 0);
        }
    }

    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        n
    }

    fn maybe_unwind(c: &mut Cpu, n: u32) {
        if c.bus.read32(CFG_UNWIND_AT) == n {
            c.pc = c.bus.read32(CFG_UNWIND_PC);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn finish_override(c: &mut Cpu, v0: u64) {
        let n = next_call(c);
        c.g[V0][0] = v0;
        maybe_unwind(c, n);
    }

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt.wrapping_add(off), delta as u16);
        put32(c, vt.wrapping_add(off + 4), target);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        arm();
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, GATE, MAGIC);
        put32(c, CFG_CALLS, 0);
        put32(c, CFG_UNWIND_AT, u32::MAX);
        put32(c, CFG_UNWIND_PC, UNWIND_PC);
        put32(c, CFG_ALLOC_N, 0);
        put32(c, CFG_VALID, 0);
        put64(c, CFG_RET, 0);
        put64(c, CFG_TMP_RET, 0);
        put64(c, CFG_MATRIX_RET, 0);
        clear_words(c, V48_JOURNAL, 20);
        clear_words(c, V49_JOURNAL, 20);
        clear_words(c, V87_VJOURNAL, 0x380 / 4);
        r
    }

    fn clear_vsint_event(c: &mut Cpu) -> bool {
        if c.bus.read32(GATE) == MAGIC {
            let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
            m.hw.gs.vblank(0);
        }
        false
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_gs_valid(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_gs_valid),
                ssx3_ee::s12::f_0037bd38__generated,
            );
        }
        let v = if c.bus.read32(CFG_VALID) != 0 { 1 } else { 0 };
        finish_override(c, v);
    }

    fn fake_tex_reset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_reset),
                ssx3_ee::s12::f_00367078__generated,
            );
        }
        finish_override(c, 0);
    }

    fn fake_tex_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_alloc),
                ssx3_ee::s12::f_003673d8__generated,
            );
        }
        let n = c.bus.read32(CFG_ALLOC_N);
        c.bus.write32(CFG_ALLOC_N, n.wrapping_add(1));
        let idx = n.min(2);
        let v = c.bus.read64(CFG_ALLOC0 + 8 * idx);
        finish_override(c, v);
    }

    fn fake_tex_tempheap(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_tempheap),
                ssx3_ee::s12::f_00367340__generated,
            );
        }
        finish_override(c, 0);
    }

    fn fake_sce_reset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sce_reset),
                ssx3_ee::s15::f_003fd910__generated,
            );
        }
        finish_override(c, 0);
    }

    fn fake_timer_mode(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_timer_mode),
                ssx3_ee::s14::f_003e6690__generated,
            );
        }
        finish_override(c, 0);
    }

    fn fake_display_regs(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_display_regs),
                ssx3_ee::s12::f_00382af0__generated,
            );
        }
        finish_override(c, 0);
    }

    fn fake_flush_cache(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flush_cache),
                ssx3_ee::s15::f_00424020__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let v = c.bus.read64(CFG_TMP_RET);
        finish_override(c, v);
    }

    fn fake_ea_mem_move(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_mem_move),
                ssx3_ee::s14::f_003e6188__generated,
            );
        }
        finish_override(c, 0);
    }

    fn fake_eac_unpack(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_eac_unpack),
                ssx3_ee::s13::f_003b47f8__generated,
            );
        }
        finish_override(c, 0);
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s06::f_002523a8__generated,
            );
        }
        finish_override(c, 0);
    }

    fn fake_tex_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_update),
                ssx3_ee::s12::f_00367d20__generated,
            );
        }
        let sp = c.g[SP][0] as u32;
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(V49_JOURNAL + 8 * i as u32, c.g[reg][0]);
        }
        let stack0 = c.lw(sp);
        let stack1 = c.lw(sp.wrapping_add(8));
        c.bus.write64(V49_JOURNAL + 0x40, stack0);
        c.bus.write64(V49_JOURNAL + 0x48, stack1);
        let v = c.bus.read64(CFG_RET);
        finish_override(c, v);
    }

    fn virtual_miss(c: &mut Cpu, target: u32) {
        if c.bus.read32(GATE) != MAGIC {
            fakes::fake_call(c, target);
            return;
        }
        let ra = c.g[RA][0] as u32;
        let mut v0 = Some(0u64);
        if target == V48_UPLOAD_TARGET {
            for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.bus.write64(V48_JOURNAL + 8 * i as u32, c.g[reg][0]);
            }
            let sp = c.g[SP][0] as u32;
            let stack0 = c.lw(sp);
            let stack1 = c.lw(sp.wrapping_add(8));
            c.bus.write64(V48_JOURNAL + 0x40, stack0);
            c.bus.write64(V48_JOURNAL + 0x48, stack1);
            v0 = Some(0);
        } else if target == V87_MATRIX_TARGET {
            v0 = Some(c.bus.read64(CFG_MATRIX_RET));
        } else if target == V87_DRAW_TARGET {
            c.bus.write64(V87_VJOURNAL, c.g[A1][0]);
            c.bus.write64(V87_VJOURNAL + 8, c.g[A2][0]);
            c.bus.write64(V87_VJOURNAL + 0x10, c.g[A3][0]);
            let count = (c.g[A1][0] as u32).min(17);
            let ptr = c.g[A2][0] as u32;
            for i in 0..count {
                let src = ptr.wrapping_add(i.wrapping_mul(V87_VERT_SIZE));
                let dst = V87_VJOURNAL + 0x20 + i.wrapping_mul(V87_VERT_SIZE);
                for w in 0..12u32 {
                    let v = c.bus.read32(src.wrapping_add(4 * w));
                    c.bus.write32(dst.wrapping_add(4 * w), v);
                }
            }
            v0 = Some(0);
        }
        let n = next_call(c);
        fakes::fake(c, target, ra);
        if let Some(v) = v0 {
            c.g[V0][0] = v;
        }
        maybe_unwind(c, n);
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037BD38),
                fake_gs_valid,
                prev_cell(fake_gs_valid),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367078),
                fake_tex_reset,
                prev_cell(fake_tex_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003673D8),
                fake_tex_alloc,
                prev_cell(fake_tex_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367340),
                fake_tex_tempheap,
                prev_cell(fake_tex_tempheap),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD910),
                fake_sce_reset,
                prev_cell(fake_sce_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6690),
                fake_timer_mode,
                prev_cell(fake_timer_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00382AF0),
                fake_display_regs,
                prev_cell(fake_display_regs),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424020),
                fake_flush_cache,
                prev_cell(fake_flush_cache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6188),
                fake_ea_mem_move,
                prev_cell(fake_ea_mem_move),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B47F8),
                fake_eac_unpack,
                prev_cell(fake_eac_unpack),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367D20),
                fake_tex_update,
                prev_cell(fake_tex_update),
            );
        });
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

    // --- Renderer_SetDisplayMode. -------------------------------------------------------------
    // Branches reached over 192 seeds: invalid frame format (0) and valid mode; all five
    // magnifications plus unknown widths (and high halves in the full 64-bit width compare);
    // display-format 32/64/none and >=0x3b; draw-format 32/64/none and >=0x3b; depth-format
    // <0x30, 0x30/0x31, 0x32, 0x3a, other and none; both buffers 24-bit, display-only 24-bit and
    // other temp-heap placements; reset/interlace/ff/progressive stack arguments; the CSR.VSINT
    // wait with a fixture event setting VSINT; callee unwinds at every call index; and the
    // invalid-mode early exit. Not reached: the stuck-CSR fatal arm (halts after a second).

    pair!(
        old_set_display_mode,
        new_set_display_mode,
        ssx3_ee::s12::f_0037bd98__generated,
        a_renderer_set_display_mode
    );

    #[test]
    fn renderer_set_display_mode_boundary() {
        fakes::boundary_mapped(
            old_set_display_mode,
            new_set_display_mode,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_bd98);
                for i in 0..0x3bu32 {
                    let disp = match i {
                        0 | 1 | 0x30 | 0x31 => 0x0037_bef4u32,
                        2 | 0x0a | 0x32 | 0x3a => 0x0037_bf0c,
                        _ => 0x0037_bf2c,
                    };
                    let draw = match i {
                        0 | 1 | 0x30 | 0x31 => 0x0037_bf54u32,
                        2 | 0x0a | 0x32 | 0x3a => 0x0037_bf68,
                        _ => 0x0037_bf80,
                    };
                    put32(c, 0x0049_2bd0 + 4 * i, disp);
                    put32(c, 0x0049_2cc0 + 4 * i, draw);
                }
                c.hooks.event = clear_vsint_event;
                c.next_event = c.cycles + 50;
                fill(c, &mut r, SET_GM, 0x6000 / 4);
                put32(c, SET_GM.wrapping_add(GM_TEXTURES), SET_TEXMAN);
                put32(c, CFG_VALID, (seed % 16 != 0) as u32);
                put64(c, CFG_ALLOC0, high_bits(&mut r, seed) | 0x0000_1000u64);
                put64(c, CFG_ALLOC1, high_bits(&mut r, seed / 3) | 0x0000_2000u64);
                put64(c, CFG_ALLOC2, high_bits(&mut r, seed / 5) | 0x0000_3000u64);
                put32(
                    c,
                    CFG_UNWIND_AT,
                    match seed % 29 {
                        n @ 0..=9 => n,
                        _ => u32::MAX,
                    },
                );
                let sp = c.g[SP][0] as u32;
                let reset_mode = match seed % 5 {
                    0 => 0u16,
                    1 => 0xffff,
                    2 => 0x8000,
                    _ => r.next_u32() as u16,
                };
                let interlace = match seed % 4 {
                    0 => 0u16,
                    1 => 1,
                    2 => 0x8000,
                    _ => r.next_u32() as u16,
                };
                let ff_mode = match seed % 4 {
                    0 => 0u16,
                    1 => 1,
                    2 => 0xffff,
                    _ => r.next_u32() as u16,
                };
                let progressive = match seed % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put16(c, sp, reset_mode);
                put16(c, sp.wrapping_add(8), interlace);
                put16(c, sp.wrapping_add(0x10), ff_mode);
                put32(c, sp.wrapping_add(0x18), progressive);
                let disp_width_low = match seed % 8 {
                    0 => 0x100u32,
                    1 => 0x140,
                    2 => 0x180,
                    3 => 0x200,
                    4 => 0x280,
                    5 => 0x181,
                    6 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let disp_width = if seed % 11 == 10 {
                    high_bits(&mut r, seed) | disp_width_low as u64
                } else {
                    disp_width_low as u64
                };
                let psm_pick = |n: u32| -> u32 {
                    match n % 12 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        3 => 0x0a,
                        4 => 0x30,
                        5 => 0x31,
                        6 => 0x32,
                        7 => 0x3a,
                        8 => 0x3b,
                        9 => 0x3c,
                        10 => 0xff,
                        _ => 0,
                    }
                };
                let disp_psm = psm_pick(seed / 3);
                let draw_low = psm_pick(seed / 5);
                let z_low = psm_pick(seed / 7);
                let draw_psm = if seed % 13 == 12 {
                    high_bits(&mut r, seed / 2) | draw_low as u64
                } else {
                    draw_low as u64
                };
                let z_psm = if seed % 17 == 16 {
                    high_bits(&mut r, seed / 3) | z_low as u64
                } else {
                    z_low as u64
                };
                c.g[A0][0] = high_bits(&mut r, seed) | SET_GM as u64;
                c.g[A1][0] = disp_width;
                c.g[A2][0] = high_bits(&mut r, seed / 5) | r.next_u32() as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 7) | r.next_u32() as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 11) | r.next_u32() as u64;
                c.g[T1][0] = high_bits(&mut r, seed / 13) | disp_psm as u64;
                c.g[T2][0] = draw_psm;
                c.g[T3][0] = z_psm;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v48. ------------------------------------------------------------------
    // Branches reached: formats 0/1/2/3/4/5/other; shape-head next offset 0/positive/negative
    // with CLUT record flag 0x1000/0x2000 combinations; first pixel byte 0x10 with second 0xfb
    // (EAC) and other, and non-0x10; EAC buffer header flag 0x1000 on/off and shape header
    // 0x1000 on/off; upload v-table delta positive/negative; allocated free call; all full
    // register lanes (a0..a3, t0..t3), outgoing stack CLUT/a3 arguments, caller unwind at each
    // call index (0..4), and the upload/journal paths. Not reached: none in the caller.

    pair!(
        old_v48,
        new_v48,
        ssx3_ee::s12::f_0037d0b0__generated,
        a_ps2_graphics_man_v48
    );

    #[test]
    fn ps2_graphics_man_v48_boundary() {
        fakes::boundary(old_v48, new_v48, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_d0b0);
            c.hooks.miss = virtual_miss;
            fill(c, &mut r, V48_GM, 0x1100 / 4);
            put32(c, V48_GM.wrapping_add(GM_DISPLAY), V48_VT);
            fill(c, &mut r, V48_VT, 0x200 / 4);
            let delta = match seed % 5 {
                0 => 0i16,
                1 => 8,
                2 => -8,
                3 => 0x7ffc,
                _ => r.next_u32() as i16,
            };
            set_slot(c, V48_VT, 0x188, delta, V48_UPLOAD_TARGET);
            fill(c, &mut r, V48_SHAPE.wrapping_sub(0x1000), 0x3000 / 4);
            let format = match seed % 10 {
                0 => 0u8,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 5,
                6 => 0x10,
                7 => 0xff,
                _ => r.next_u32() as u8,
            };
            let next_off: i32 = match seed % 7 {
                0 => 0,
                1 => 0x40,
                2 => 0x100,
                3 => 0x1000,
                4 => -0x400,
                5 => -0x1000,
                _ => {
                    if seed % 2 == 0 {
                        0x200
                    } else {
                        -0x200
                    }
                }
            };
            let head_word = ((next_off as u32) << 8) | format as u32;
            put32(c, V48_SHAPE, head_word);
            let header_word = (r.next_u32() & 0x0fff_ffff)
                | if seed % 5 == 0 { 0x1000 } else { 0 }
                | if seed % 7 == 0 { 0x2000 } else { 0 };
            let sub = V48_SHAPE.wrapping_add(next_off as u32);
            if sub != V48_SHAPE {
                let sub_flag = (r.next_u32() & !0x1000) | if seed % 4 == 0 { 0 } else { 0x1000 };
                put32(c, sub.wrapping_add(0xc), sub_flag);
                let sub_off = if seed % 3 == 0 {
                    0
                } else {
                    (r.next_u32() & 0x7f) as u32
                };
                put32(c, sub.wrapping_add(0x10), sub_off);
            }
            put32(c, V48_SHAPE.wrapping_add(0xc), header_word);
            put16(c, V48_SHAPE.wrapping_add(4), r.next_u32() as u16);
            put16(c, V48_SHAPE.wrapping_add(6), r.next_u32() as u16);
            let first = if seed % 4 == 0 { 0x20u8 } else { 0x10u8 };
            let second = if seed % 3 == 0 { 0xfau8 } else { 0xfbu8 };
            put8(c, V48_SHAPE.wrapping_add(0x10), first);
            put8(c, V48_SHAPE.wrapping_add(0x11), second);
            put8(c, V48_SHAPE.wrapping_add(0x12), r.next_u32() as u8);
            put8(c, V48_SHAPE.wrapping_add(0x13), r.next_u32() as u8);
            put8(c, V48_SHAPE.wrapping_add(0x14), r.next_u32() as u8);
            fill(c, &mut r, V48_TMP, 0x100 / 4);
            put8(c, V48_TMP, r.next_u32() as u8);
            let tmp_flags = (r.next_u32() & !0x1000) | if seed % 2 == 0 { 0x1000 } else { 0 };
            put32(c, V48_TMP.wrapping_add(0xc), tmp_flags);
            put32(c, V48_TMP.wrapping_add(0x10), r.next_u32() & 0x3ff);
            put64(c, CFG_TMP_RET, high_bits(&mut r, seed) | V48_TMP as u64);
            put32(
                c,
                CFG_UNWIND_AT,
                match seed % 23 {
                    n @ 0..=4 => n,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | V48_GM as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | r.next_u32() as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 5) | V48_SHAPE as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 7) | r.next_u32() as u64;
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
        });
    }

    // --- PS2GraphicsMan_v49. ------------------------------------------------------------------
    // Branches reached: all eight register lanes (including noncanonical high halves) forwarded
    // unchanged, the two caller stack words copied to the callee frame and journalled, the
    // texture manager loaded from `this+0x18f4`, full 64-bit callee v0 passed through, and a
    // caller unwind at the call.

    pair!(
        old_v49,
        new_v49,
        ssx3_ee::s12::f_0037d318__generated,
        a_ps2_graphics_man_v49
    );

    #[test]
    fn ps2_graphics_man_v49_boundary() {
        fakes::boundary(old_v49, new_v49, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_d318);
            fill(c, &mut r, V49_GM, 0x400 / 4);
            put32(c, V49_GM.wrapping_add(GM_TEXTURES), V49_TEXMAN);
            let sp = c.g[SP][0] as u32;
            put32(c, sp, r.next_u32());
            put32(c, sp.wrapping_add(8), r.next_u32());
            put64(c, CFG_RET, full64(&mut r));
            put32(
                c,
                CFG_UNWIND_AT,
                match seed % 13 {
                    0 => 0,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | V49_GM as u64;
            for reg in [A1, A2, A3, T0, T1, T2, T3] {
                c.g[reg][0] = full64(&mut r);
            }
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- PS2GraphicsMan_v87. ------------------------------------------------------------------
    // Branches reached over 240 seeds: view-space centre beyond 3000 (early return), exactly
    // 3000, beyond 2000, exactly 2000, exactly 750, below 750; segments positive/zero/negative
    // (including full 64-bit high words), steps 1/2/4 and one-iteration large steps; ring built
    // flag 0 (all 16 points written) and 1 (preseeded ring); untextured state texture/flag writes;
    // all five v-table slots with varying receiver deltas; vertex colour rgba edge values and
    // truncation; all four transformed-vector VU ops and the 17-entry vertex journal; callee
    // unwinds at every v-table call index (0..4). Not reached: the VU/FPU scratch leftovers and
    // event back edges at 60 Hz.

    pair!(
        old_v87,
        new_v87,
        ssx3_ee::s12::f_00382170__generated,
        a_ps2_graphics_man_v87
    );

    #[test]
    fn ps2_graphics_man_v87_boundary() {
        fakes::boundary(old_v87, new_v87, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_2170);
            c.hooks.miss = virtual_miss;
            put32(c, GAME_GP.wrapping_sub(V87_FAR), 0x453b_8000);
            put32(c, GAME_GP.wrapping_sub(V87_NEAR), 0x443b_8000);
            put32(c, GAME_GP.wrapping_sub(0x2750), 0x3ec2_8f5c);
            put32(c, GAME_GP.wrapping_sub(0x274c), 0x3f6b_851f);
            put32(c, GAME_GP.wrapping_sub(0x2748), 0x3f35_c28f);
            put32(c, GAME_GP.wrapping_sub(0x2744), 0xbec2_8f5c);
            put32(c, GAME_GP.wrapping_sub(0x2740), 0xbf35_c28f);
            put32(c, GAME_GP.wrapping_sub(0x273c), 0xbf6b_851f);
            fill(c, &mut r, V87_GM, 0x1200 / 4);
            put32(c, V87_GM.wrapping_add(GM_DISPLAY), V87_VT);
            put32(c, V87_GM.wrapping_add(GM_CUR_STATE), V87_STATE);
            fill(c, &mut r, V87_VT, 0x300 / 4);
            let delta_pick = |r: &mut Rng, n: u32| -> i16 {
                match n % 6 {
                    0 => 0,
                    1 => 8,
                    2 => -8,
                    3 => 0x7ffc,
                    4 => i16::MIN,
                    _ => r.next_u32() as i16,
                }
            };
            set_slot(
                c,
                V87_VT,
                V87_SLOT_MATRIX,
                delta_pick(&mut r, seed),
                V87_MATRIX_TARGET,
            );
            set_slot(
                c,
                V87_VT,
                V87_SLOT_BEGIN,
                delta_pick(&mut r, seed / 3),
                V87_BEGIN_TARGET,
            );
            set_slot(
                c,
                V87_VT,
                V87_SLOT_END,
                delta_pick(&mut r, seed / 5),
                V87_END_TARGET,
            );
            set_slot(
                c,
                V87_VT,
                V87_SLOT_DRAW,
                delta_pick(&mut r, seed / 7),
                V87_DRAW_TARGET,
            );
            set_slot(
                c,
                V87_VT,
                V87_SLOT_PASS_END,
                delta_pick(&mut r, seed / 11),
                V87_PASS_END_TARGET,
            );
            fill(c, &mut r, V87_STATE, 0x20 / 4);
            fill(c, &mut r, V87_RGBA, 0x20 / 4);
            let color_case = seed % 5;
            let colors: [u32; 4] = match color_case {
                0 => [
                    1.0f32.to_bits(),
                    0.5f32.to_bits(),
                    0.25f32.to_bits(),
                    0.75f32.to_bits(),
                ],
                1 => [
                    (-1.0f32).to_bits(),
                    (-0.5f32).to_bits(),
                    (-2.0f32).to_bits(),
                    (-0.0f32).to_bits(),
                ],
                2 => [
                    1.0e20f32.to_bits(),
                    (-1.0e20f32).to_bits(),
                    0x7f80_0000,
                    0x0000_0001,
                ],
                3 => [0u32, 0x8000_0000, 0x3f80_0000, 0xbf80_0000],
                _ => [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            };
            for (i, v) in colors.into_iter().enumerate() {
                put32(c, V87_RGBA + 4 * i as u32, v);
            }
            let built = seed % 5 == 0;
            put32(c, GAME_GP.wrapping_add(V87_RING_BUILT), built as u32);
            fill(c, &mut r, V87_RING, 0x100 / 4);
            let mode = seed % 8;
            if mode < 6 {
                put32(c, V87_MATRIX, 0x3f80_0000);
                put32(c, V87_MATRIX + 4, 0);
                put32(c, V87_MATRIX + 8, 0);
                put32(c, V87_MATRIX + 0xc, 0);
                put32(c, V87_MATRIX + 0x10, 0);
                put32(c, V87_MATRIX + 0x14, 0x3f80_0000);
                put32(c, V87_MATRIX + 0x18, 0);
                put32(c, V87_MATRIX + 0x1c, 0);
                put32(c, V87_MATRIX + 0x20, 0);
                put32(c, V87_MATRIX + 0x24, 0);
                put32(c, V87_MATRIX + 0x28, 0x3f80_0000);
                put32(c, V87_MATRIX + 0x2c, 0);
                put32(c, V87_MATRIX + 0x30, 0);
                put32(c, V87_MATRIX + 0x34, 0);
                put32(c, V87_MATRIX + 0x38, 0);
                put32(c, V87_MATRIX + 0x3c, 0x3f80_0000);
            } else if mode == 6 {
                fill(c, &mut r, V87_MATRIX, 0x40 / 4);
            } else {
                let s = r.edge_f32();
                for i in 0..4u32 {
                    put32(c, V87_MATRIX + 0x10 * i, 0);
                }
                put32(c, V87_MATRIX, s);
                put32(c, V87_MATRIX + 0x14, s);
                put32(c, V87_MATRIX + 0x28, s);
                put32(c, V87_MATRIX + 0x3c, 0x3f80_0000);
            }
            let x = r.edge_f32();
            let y = r.edge_f32();
            let z = match mode {
                0 => 4000.0f32.to_bits(),
                1 => 3000.0f32.to_bits(),
                2 => 2001.0f32.to_bits(),
                3 => 2000.0f32.to_bits(),
                4 => 750.0f32.to_bits(),
                5 => 749.0f32.to_bits(),
                _ => r.edge_f32(),
            };
            put32(c, V87_CENTER, x);
            put32(c, V87_CENTER + 4, y);
            put32(c, V87_CENTER + 8, z);
            put32(c, V87_CENTER + 0xc, 1.0f32.to_bits());
            let segments: u64 = match seed % 10 {
                0 => 1,
                1 => 2,
                2 => 4,
                3 => 16,
                4 => 100,
                5 => 0,
                6 => u64::MAX,
                7 => 0xffff_ffff_0000_0001,
                8 => 0x0000_0001_0000_0001,
                _ => 0x0000_0001_0000_0003,
            };
            put64(
                c,
                CFG_MATRIX_RET,
                high_bits(&mut r, seed) | V87_MATRIX as u64,
            );
            put32(
                c,
                CFG_UNWIND_AT,
                match seed % 23 {
                    n @ 0..=4 => n,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | V87_GM as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | V87_CENTER as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 5) | V87_RGBA as u64;
            c.g[A3][0] = segments;
            c.f[12] = match seed % 4 {
                0 => 1.0f32.to_bits(),
                1 => 0.5f32.to_bits(),
                2 => r.edge_f32(),
                _ => (-2.0f32).to_bits(),
            };
        });
    }
}
