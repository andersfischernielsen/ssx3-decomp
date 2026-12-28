//! `font_5` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-font-5`): the deferred-manager constructor, the UIEngine word store, the
//! varargs font forwards, the wide line-break/draw helpers, the font free, the visual-effect base
//! destructor, the graphics-manager vtable leaves, the Bezier LOD/state leaves and the type-6
//! lighting packet emitter.
//!
//! Guest objects, tables and buffers stay in guest RAM at their original addresses and layouts,
//! reached through the named offsets below. Calls into code that is still register-level stay
//! calls by address with whole 64-bit argument lanes where the old bodies forward whole lanes;
//! `Font_DrawTextW`/`Font_MeasureTextW` and the varargs targets are called through `call_full` so
//! noncanonical high halves survive, and the remaining calls use `gcall` for their sign-extended
//! 32-bit arguments.
//!
//! Floats: the line-break pen arithmetic (`sub.s`, `mul.s`, `add.s`, `cvt.s.w`), the wide draw
//! centering (`mul.s`, `sub.s`) and the font width clamp run on [`FpuF32`] in the original order;
//! `Font_FindLineBreakW`'s leftover f3/f4/f13 values and the FPU scratch registers of the wide
//! draws are not reproduced. The varargs forwards stage the old `0x70`-byte spill area on the
//! stack with `with_frame` (a one-call lent buffer that the legacy target reads through `a2`):
//! `a2` at `frame+0x40`, `a3` at `+0x48`, `t0`..`t3` at `+0x50`..`+0x68` and `f14`/`f16`/`f18` at
//! `+0x34`/`+0x38`/`+0x3c`. `DeferMan_ctor` writes the real deferred-manager record/state/emit
//! tables at the object passed in.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the varargs spill window), event back-edge delivery in the line-break/lighting loops (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due), stale
//! argument lanes for callees that do not read them, and leftover GPR/FPR/LO/HI registers.
//! Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::lighting::with_player_lights;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEMSET: u32 = 0x0041_6210;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const FONT_DRAW_TEXT_VARARGS: u32 = 0x0039_1c48;
const FONT_MEASURE_TEXT_W: u32 = 0x0039_21f0;
const FONT_DRAW_TEXT_W: u32 = 0x0039_1e30;
const FONT_DRAW_TEXT_CENTERED_VARARGS: u32 = 0x0039_29f8;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `DeferMan`: 2600 draw records of `0x80` bytes at `+0x80`, 1024 state records of `0x18` bytes
/// at `+0x51484`, and the live emit state at `+0x69ca8`.
const DEFER_RECORDS: u32 = 0x80;
const DEFER_RECORD_STRIDE: u32 = 0x80;
const DEFER_RECORD_COUNT: u32 = 0xa28;
const DEFER_STATES: u32 = 0x5_1484;
const DEFER_STATE_STRIDE: u32 = 0x18;
const DEFER_STATE_COUNT: u32 = 0x400;
const DEFER_EMIT_STATE: u32 = 0x6_9ca8;
/// Each zero-initialized block is `0x10` bytes with `-1` halfwords at `+0x10` and `+0x12`.
const DEFER_BLOCK_CLEAR: u32 = 0x10;
const DEFER_MARK_0: u32 = 0x10;
const DEFER_MARK_1: u32 = 0x12;

/// `gp + 0x2a90`: the `sFontGfx` singleton; its v-table pointer is at `+0x10d8` and slot 50's
/// record (`{i16 delta; i16; fn}`) at `+0x190`.
const GP_FONT_GRAPHICS: u32 = 0x2a90;
const FONT_GRAPHICS_VTABLE: u32 = 0x10d8;
const FONT_GRAPHICS_SLOT: u32 = 0x190;
const FONT_GRAPHICS_SLOT_FN: u32 = 0x194;

/// `sGlyph` layout used by `Font_FindLineBreakW`.
const GLYPH_WIDTH: u32 = 0x2;
const GLYPH_ADV: u32 = 0x8;
const GLYPH_XOFF: u32 = 0x9;
const GLYPH_STRIDE: u32 = 0xc;

const FLOAT_HALF: u32 = 0x3f00_0000;

/// `cVisualEffect` base v-table (`0x490000 - 0x7980`).
const VFX_COMPONENT_VTABLE: u32 = 0x0048_8680;

/// `GraphicsMan_GetColorMask` returns `self + 0xed8`.
const GRAPHICS_COLOR_MASK: u32 = 0xed8;

/// `PS2BezierMan` fields touched by the LOD/state leaves.
const BEZIER_STATE_00: u32 = 0x0;
const BEZIER_LOD_NEAR: u32 = 0x33c;
const BEZIER_LOD_FAR: u32 = 0x340;
const BEZIER_FIELD_344: u32 = 0x344;
const BEZIER_FIELD_34C: u32 = 0x34c;
const BEZIER_FIELD_350: u32 = 0x350;
const BEZIER_FIELD_354: u32 = 0x354;

/// `PS2GraphicsMan` fields used by the type-6 lighting packet.
const GM_RENDER_STATE: u32 = 0xe84;
const GM_LIGHTING_LIST: u32 = 0x5a00;
const GM_LIGHTING_QUADS: u32 = 0x6bb0;
const GM_RS_MODE: u32 = 0x0;
const GM_RS_ADDR: u32 = 0xc;

/// Packet words: header tag, `0x8000 << 45`, the fixed mode word, the uncached alias bit and the
/// list-tail tag (`((0x1150 >> 3) | 0x14000000) << 32`).
const LIGHT_LIST_TAG: u64 = 0x0000_0000_6000_000c;
const LIGHT_LIST_PAD: u64 = 0x1000_0000_0000_0000;
const LIGHT_LIST_WORD3: u64 = 0x6c0a_0007_0100_0101;
const LIGHT_LIST_UNCACHED: u64 = 0x3000_0000;
const LIGHT_LIST_LINK_MASK: u64 = 0x3fff_ffff;
const LIGHT_LIST_LINK_KEEP: u64 = 0xffff_ffff_c000_0000;
const LIGHT_MODE_KEEP: u64 = !0x3c0;
const LIGHT_MODE_SET: u64 = 0x180;
const LIGHT_PACKET_QUADS: u32 = 0x20;
const LIGHT_QUAD_COUNT: i32 = 9;
const LIGHT_PACKET_TAIL: u32 = 0xc0;
const LIGHT_PACKET_END_TAG: u32 = 0xc8;
const LIGHT_PACKET_SIZE: u32 = 0xd0;
const LIGHT_LIST_POINTER_MASK: u32 = 0x0fff_ffff;
const LIGHT_END_TAG: u64 = (((0x1150u32 >> 3) | 0x1400_0000u32) as u64) << 32;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`).
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<()> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(())
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; the frame is released on normal
/// completion and left lowered on unwind, like the old prologue/epilogue.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- DeferMan_ctor (0x00394d50). ---------------------------------------------------------------

/// `void* DeferMan_ctor(DeferMan* self)` (0x394d50): zero each of the 2600 draw records
/// (stride `0x80`) and 1024 render-state records (stride `0x18`) plus the live emit state,
/// setting the two `-1` halfwords at `+0x10`/`+0x12` of each, and calling `memset(base, 0,
/// 0x10)` for each. Returns the whole 64-bit `self`.
pub fn defer_man_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let base = this as u32;
    for i in 0..DEFER_RECORD_COUNT {
        let rec = base
            .wrapping_add(DEFER_RECORDS)
            .wrapping_add(i.wrapping_mul(DEFER_RECORD_STRIDE));
        c.sh(rec.wrapping_add(DEFER_MARK_0), 0xffff);
        c.sh(rec.wrapping_add(DEFER_MARK_1), 0xffff);
        gcall(c, MEMSET, [rec, 0, DEFER_BLOCK_CLEAR])?;
    }
    for i in 0..DEFER_STATE_COUNT {
        let rec = base
            .wrapping_add(DEFER_STATES)
            .wrapping_add(i.wrapping_mul(DEFER_STATE_STRIDE));
        c.sh(rec.wrapping_add(DEFER_MARK_0), 0xffff);
        c.sh(rec.wrapping_add(DEFER_MARK_1), 0xffff);
        gcall(c, MEMSET, [rec, 0, DEFER_BLOCK_CLEAR])?;
    }
    let rec = base.wrapping_add(DEFER_EMIT_STATE);
    c.sh(rec.wrapping_add(DEFER_MARK_0), 0xffff);
    c.sh(rec.wrapping_add(DEFER_MARK_1), 0xffff);
    gcall(c, MEMSET, [rec, 0, DEFER_BLOCK_CLEAR])?;
    Ok(this)
}

// --- UIEngine_StoreWord (0x00397138). ---------------------------------------------------------

/// `void UIEngine_StoreWord(int* dst, int value)` (0x397138): `*dst = value`.
pub fn ui_engine_store_word(c: &mut Cpu, dst: u32, value: u32) {
    c.sw(dst, value as u64);
}

// --- Font_DrawTextVarargs_2 / Font_DrawTextCenteredVarargs_2. ----------------------------------

/// Stage the old `0x70`-byte varargs frame, spill `a2`..`t3` and `f14`/`f16`/`f18` into it, set
/// `a2 = frame+0x40` and call `target` with the whole incoming register lanes.
fn draw_varargs(
    c: &mut Cpu,
    target: u32,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    f14: FpuF32,
    f16: FpuF32,
    f18: FpuF32,
) -> R<()> {
    with_frame(c, 0x70, |c, frame| {
        c.sd(frame.wrapping_add(0x40), a2);
        c.sd(frame.wrapping_add(0x48), a3);
        c.sd(frame.wrapping_add(0x50), t0);
        c.sd(frame.wrapping_add(0x58), t1);
        c.sd(frame.wrapping_add(0x60), t2);
        c.sd(frame.wrapping_add(0x68), t3);
        c.sw(frame.wrapping_add(0x34), f14.0 as u64);
        c.sw(frame.wrapping_add(0x38), f16.0 as u64);
        c.sw(frame.wrapping_add(0x3c), f18.0 as u64);
        let ap = sx(frame.wrapping_add(0x40));
        call_full(c, target, [a0, a1, ap, a3, t0, t1, t2, t3])
    })
}

/// `void Font_DrawTextVarargs_2(...)` (0x21d160): forwards to `Font_DrawTextF` through the
/// varargs spill area.
pub fn font_draw_text_varargs_2(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    f14: FpuF32,
    f16: FpuF32,
    f18: FpuF32,
) -> R<()> {
    draw_varargs(
        c,
        FONT_DRAW_TEXT_VARARGS,
        a0,
        a1,
        a2,
        a3,
        t0,
        t1,
        t2,
        t3,
        f14,
        f16,
        f18,
    )
}

/// `void Font_DrawTextCenteredVarargs_2(...)` (0x2223e8): forwards to `Font_DrawTextCenteredF`
/// through the varargs spill area.
pub fn font_draw_text_centered_varargs_2(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    f14: FpuF32,
    f16: FpuF32,
    f18: FpuF32,
) -> R<()> {
    draw_varargs(
        c,
        FONT_DRAW_TEXT_CENTERED_VARARGS,
        a0,
        a1,
        a2,
        a3,
        t0,
        t1,
        t2,
        t3,
        f14,
        f16,
        f18,
    )
}

// --- Font_Free (0x003919e8). ------------------------------------------------------------------

/// `void Font_Free(Font* self)` (0x3919e8): free the pixel block when present, zero the header,
/// then call the graphics manager's `v50(handle)` slot when the handle is nonnegative. Leaves
/// the live `v0` (the v-table pointer before the teardown call, or the last callee's result).
pub fn font_free(c: &mut Cpu, this: u32) -> R<()> {
    let pix = read_font(c, this, |f| f.glyphs);
    if pix != 0 {
        gcall(c, EA_MEM_FREE, [pix])?;
    }
    let handle = read_font(c, this, |f| f.texture_id) as i64 as u64;
    with_font(c, this, |f| {
        f.glyphs = 0;
        f.num_glyphs = 0;
    });
    let negative = (handle as i64) < 0;
    let gfx = c.lw(gp(c).wrapping_add(GP_FONT_GRAPHICS));
    if !negative {
        let vt = c.lw((gfx as u32).wrapping_add(FONT_GRAPHICS_VTABLE));
        let delta = c.lh((vt as u32).wrapping_add(FONT_GRAPHICS_SLOT));
        let target = c.lw((vt as u32).wrapping_add(FONT_GRAPHICS_SLOT_FN));
        let owner = sx((gfx as u32).wrapping_add(delta as u32));
        c.g[V0][0] = vt;
        gcall(c, target as u32, [owner as u32, handle as u32])?;
    }
    Ok(())
}

// --- Font_FindLineBreakW (0x00392680). --------------------------------------------------------

/// `unsigned short* Font_FindLineBreakW(font, str, dst, max, sx, width)` (0x392680): copy into
/// `dst` as much of the wide string `str` as fits in `width` (in `f13`, after subtracting
/// `abs(font->pad_x)`), breaking at the last space; returns the next line's start (0 when the
/// whole string fit). The whole 64-bit `str` is carried for the early "nothing fit" return,
/// which returns the incoming `a1` value untouched on the first character.
pub fn font_find_line_break_w(
    c: &mut Cpu,
    font: u32,
    str_whole: u64,
    dst: u32,
    max: u32,
    scale: FpuF32,
    width: FpuF32,
) -> u64 {
    let (first, last, count, table, default, pad) = read_font(c, font, |f| {
        (
            f.first_code as i64 as u64,
            f.last_linear_code as i64 as u64,
            f.num_glyphs as i64 as u64,
            f.glyphs as i32 as i64 as u64,
            f.missing_glyph as i32 as i64 as u64,
            FpuF32::from_f32(f.shadow_offset[0]).abs(),
        )
    });
    let mut width = width - pad;
    if width.lt(FpuF32::ZERO) {
        width = FpuF32::ZERO;
    }
    let mut f3 = FpuF32::ZERO;
    let mut f4 = FpuF32::ZERO;
    let mut src = str_whole as u32;
    let mut src_full = str_whole;
    let line_src = src;
    let mut t8: u32 = 0xffff_ffff;
    let mut t5: u32 = 0;
    let mut t9: i32 = 0;

    let first_char = c.lhu(src);
    if first_char != 0 {
        let limit = max.wrapping_sub(1);
        let mut t7 = src.wrapping_sub(2);
        let mut t6 = dst;
        let mut v0 = c.lhu(src);
        loop {
            let s0 = v0;
            let is_space = (v0 ^ 0x20) == 0;

            let v1: u64 = if !is_space {
                c.lhu(src)
            } else {
                let off = t8 << 1;
                if width.le(f3) {
                    // Line is full at a space: terminate at the last break and return the first
                    // non-space after the spaces that start there.
                    let term = dst.wrapping_add(off).wrapping_add(2);
                    c.sh(term, 0);
                    let mut a0 = line_src.wrapping_add(off).wrapping_add(2);
                    loop {
                        let ch = c.lhu(a0);
                        if ch == 0x20 {
                            a0 = a0.wrapping_add(2);
                        } else {
                            return sx(a0);
                        }
                    }
                }
                let fresh = t9 <= 0;
                let candidate = (t9 as u32).wrapping_sub(1);
                if !fresh {
                    let prev = c.lhu(t7) ^ 0x20;
                    if prev != 0 {
                        t8 = candidate;
                    }
                }
                c.lhu(src)
            };

            let t2: u64;
            let t4 = t5 << 1;
            if (v1 as i64) < (first as i64) {
                t2 = 0;
            } else {
                if (last as i64) < (v1 as i64) {
                    // Above `last`: binary search the sorted tail.
                    let mut low = sx((last as u32).wrapping_sub(first as u32));
                    let mut high = count;
                    let mut v = sx((low as u32).wrapping_add(high as u32));
                    loop {
                        let mid = sx(((v as u32 as i32) >> 1) as u32);
                        let off = sx((mid as u32).wrapping_mul(GLYPH_STRIDE));
                        let addr = sx((table as u32).wrapping_add(off as u32));
                        let code = c.lhu(addr as u32) as u64;
                        if v1 == code {
                            t2 = addr;
                            break;
                        }
                        if !((v1 as i64) < (code as i64)) {
                            low = sx((mid as u32).wrapping_add(1));
                        } else {
                            high = mid;
                        }
                        let searching = (low as i64) < (high as i64);
                        v = sx((low as u32).wrapping_add(high as u32));
                        if searching {
                            continue;
                        }
                        t2 = default;
                        break;
                    }
                } else {
                    // Direct index below `last`.
                    let v1s = sx((v1 as u32).wrapping_mul(GLYPH_STRIDE));
                    let firsts = sx((first as u32).wrapping_mul(GLYPH_STRIDE));
                    let off = sx((table as u32).wrapping_add(v1s as u32));
                    t2 = sx((off as u32).wrapping_sub(firsts as u32));
                }
            }

            if t2 != 0 {
                let g = t2 as u32;
                let xoff = c.lb(g.wrapping_add(GLYPH_XOFF));
                let wd = c.lbu(g.wrapping_add(GLYPH_WIDTH));
                let adv = c.lb(g.wrapping_add(GLYPH_ADV));
                let sum = sx((xoff as u32).wrapping_add(wd as u32));
                let f0 = FpuF32::from_i32(sum as u32 as i32) * scale;
                let f1 = FpuF32::from_i32(adv as u32 as i32) * scale;
                let f2 = f4 + f0;
                f4 = f1 - f0;
                f3 = f3 + f2;
            }

            if !width.le(f3) {
                c.sh(t6, s0);
            } else if t8 == 0xffff_ffff {
                // No room and no break seen: terminate at this character and return the current
                // source pointer (whole 64-bit, as the old `move v0, t0`).
                let term = dst.wrapping_add(t4);
                c.sh(term, 0);
                return src_full;
            } else {
                c.sh(t6, s0);
            }

            t5 = t5.wrapping_add(1);
            t6 = t6.wrapping_add(2);
            t7 = t7.wrapping_add(2);
            t9 = t9.wrapping_add(1);
            let at_max = t5 == limit;
            src = src.wrapping_add(2);
            src_full = sx(src);
            if at_max {
                break;
            }
            let next = c.lhu(src);
            if next != 0 {
                v0 = c.lhu(src);
                continue;
            }
            break;
        }
    }

    let off = t8 << 1;
    if !width.le(f3) {
        // Whole string fit (or the max limit was reached with room left): terminate after the
        // processed characters and return 0.
        let term = dst.wrapping_add(t5 << 1);
        c.sh(term, 0);
        return 0;
    }
    // Line full at the end: trim at the last break, terminate, and return after the spaces.
    let term = dst.wrapping_add(off).wrapping_add(2);
    c.sh(term, 0);
    let mut a0 = line_src.wrapping_add(off).wrapping_add(2);
    loop {
        let ch = c.lhu(a0);
        if ch == 0x20 {
            a0 = a0.wrapping_add(2);
        } else {
            return sx(a0);
        }
    }
}

// --- Font_DrawTextCenteredW / Font_DrawTextRightW (0x00392980 / 0x00392ad0). ------------------

/// `void Font_DrawTextCenteredW(font, str, x, y)` (0x392980): measure `str` with the font's
/// scales and draw it at `x - width * 0.5, y`.
pub fn font_draw_text_centered_w(c: &mut Cpu, font: u64, text: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let font32 = font as u32;
    [c.f[12], c.f[13]] = read_font(c, font32, |f| f.scale.map(|v| FpuF32::from_f32(v).0));
    call_full(c, FONT_MEASURE_TEXT_W, [font, text, 0, 0, 0, 0, 0, 0])?;
    let width = FpuF32(c.f[0]);
    let half = width * FpuF32(FLOAT_HALF);
    c.f[12] = (x - half).0;
    c.f[13] = y.0;
    call_full(c, FONT_DRAW_TEXT_W, [font, text, 0, 0, 0, 0, 0, 0])
}

/// `void Font_DrawTextRightW(font, str, x, y)` (0x392ad0): measure `str` with the font's scales
/// and draw it right-aligned at `x - width, y`.
pub fn font_draw_text_right_w(c: &mut Cpu, font: u64, text: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let font32 = font as u32;
    [c.f[12], c.f[13]] = read_font(c, font32, |f| f.scale.map(|v| FpuF32::from_f32(v).0));
    call_full(c, FONT_MEASURE_TEXT_W, [font, text, 0, 0, 0, 0, 0, 0])?;
    let width = FpuF32(c.f[0]);
    c.f[12] = (x - width).0;
    c.f[13] = y.0;
    call_full(c, FONT_DRAW_TEXT_W, [font, text, 0, 0, 0, 0, 0, 0])
}

// --- FXTrail_SetFlagA4 (0x00392de8). ----------------------------------------------------------

/// `void FXTrail_SetFlagA4(FXTrail* self, u32 flag)` (0x392de8), `cPlayerLights::BoardIsAdditive`:
/// store the flag word (`board_is_additive`, `+0xa4`).
pub fn fx_trail_set_flag_a4(c: &mut Cpu, this: u32, flag: u32) {
    with_player_lights(c, this, |l| l.board_is_additive = flag as i32);
}

// --- VfxComponent_BaseDtor (0x00396160). ------------------------------------------------------

/// `void VfxComponent::~VfxComponent(int flags)` (0x396160): install the base v-table at the
/// object, then delete it when bit 0 of `flags` is set. Leaves the old live `v0` (the v-table
/// value) when no deletion runs.
pub fn vfx_component_base_dtor(c: &mut Cpu, this_full: u64, flags: u64) -> R<()> {
    c.g[V0][0] = VFX_COMPONENT_VTABLE as u64;
    let flag = flags & 1;
    c.sw(this_full as u32, VFX_COMPONENT_VTABLE as u64);
    if flag != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, flag, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- GraphicsMan leaves (0x00393fa8 .. 0x00394688). -------------------------------------------

pub fn graphics_man_set_default_display_mode_00393fa8() {}

pub fn graphics_man_is_progressive_00393fb0() -> u32 {
    0
}

pub fn graphics_man_v16_00394008() {}

pub fn graphics_man_try_acquire_frame_00394010() -> u32 {
    1
}

pub fn graphics_man_is_idle_00394018() -> u32 {
    1
}

pub fn graphics_man_release_texture_ref_003942c0() {}

pub fn graphics_man_draw_transition_003942c8() {}

pub fn graphics_man_v62_003942d0() {}

pub fn graphics_man_get_color_mask_003942d8(this: u32) -> u32 {
    this.wrapping_add(GRAPHICS_COLOR_MASK)
}

pub fn graphics_man_v65_003942e0() {}

pub fn graphics_man_clear_lights_003945b8() {}

pub fn graphics_man_add_light_003945c0() {}

pub fn graphics_man_v74_003945c8() {}

pub fn graphics_man_v88_003945d0() {}

pub fn graphics_man_draw_shadow_volume_003945d8() {}

pub fn graphics_man_draw_board_wake_003945e0() {}

pub fn graphics_man_v98_003945e8() {}

pub fn graphics_man_draw_skinned_model_shadow_00394610() {}

pub fn graphics_man_v102_00394618() {}

pub fn graphics_man_v103_00394620() {}

pub fn graphics_man_v104_00394628() {}

pub fn graphics_man_v105_00394630() {}

pub fn graphics_man_v106_00394638() {}

pub fn graphics_man_v107_00394640() {}

pub fn graphics_man_v108_00394648() {}

pub fn graphics_man_v109_00394650() {}

pub fn graphics_man_v110_00394658() {}

pub fn graphics_man_v111_00394660() {}

pub fn graphics_man_v112_00394668() {}

pub fn graphics_man_v113_00394670() {}

pub fn graphics_man_get_flip_count_00394678() -> u32 {
    0
}

pub fn graphics_man_update_lens_effects_00394680() {}

pub fn graphics_man_add_view_00394688() {}

// --- GridMeshBase / BezierManBase / PS2BezierMan leaves. ---------------------------------------

pub fn grid_mesh_base_set_scale_00394b68() {}

pub fn bezier_man_base_v04_00394b78() {}

pub fn bezier_man_base_v05_00394b80() {}

/// `void BezierManBase_v19(self, float value)` (0x394b88): store `f12` at `self+0`.
pub fn bezier_man_base_v19_00394b88(c: &mut Cpu, this: u32, value: FpuF32) {
    c.sw(this.wrapping_add(BEZIER_STATE_00), value.0 as u64);
}

/// `float BezierManBase_v20(self)` (0x394b90): load `f0` from `self+0`.
pub fn bezier_man_base_v20_00394b90(c: &mut Cpu, this: u32) -> FpuF32 {
    FpuF32(c.lw(this.wrapping_add(BEZIER_STATE_00)) as u32)
}

/// `void PS2BezierMan_SetLodNearDist(self, float value)` (0x394bc0): store `f12` at `+0x33c`.
pub fn ps2_bezier_man_set_lod_near_dist_00394bc0(c: &mut Cpu, this: u32, value: FpuF32) {
    c.sw(this.wrapping_add(BEZIER_LOD_NEAR), value.0 as u64);
}

/// `void PS2BezierMan_SetLodFarDist(self, float value)` (0x394bc8): store `f12` at `+0x340`.
pub fn ps2_bezier_man_set_lod_far_dist_00394bc8(c: &mut Cpu, this: u32, value: FpuF32) {
    c.sw(this.wrapping_add(BEZIER_LOD_FAR), value.0 as u64);
}

/// `float PS2BezierMan_GetLodNearDist(self)` (0x394bd0): load `f0` from `+0x33c`.
pub fn ps2_bezier_man_get_lod_near_dist_00394bd0(c: &mut Cpu, this: u32) -> FpuF32 {
    FpuF32(c.lw(this.wrapping_add(BEZIER_LOD_NEAR)) as u32)
}

/// `float PS2BezierMan_GetLodFarDist(self)` (0x394bd8): load `f0` from `+0x340`.
pub fn ps2_bezier_man_get_lod_far_dist_00394bd8(c: &mut Cpu, this: u32) -> FpuF32 {
    FpuF32(c.lw(this.wrapping_add(BEZIER_LOD_FAR)) as u32)
}

/// `void PS2BezierMan_v10(self, int value)` (0x394be0): store `value` at `+0x354`.
pub fn ps2_bezier_man_v10_00394be0(c: &mut Cpu, this: u32, value: u32) {
    c.sw(this.wrapping_add(BEZIER_FIELD_354), value as u64);
}

/// `void PS2BezierMan_v11(self, int value)` (0x394be8): store `value` at `+0x344`.
pub fn ps2_bezier_man_v11_00394be8(c: &mut Cpu, this: u32, value: u32) {
    c.sw(this.wrapping_add(BEZIER_FIELD_344), value as u64);
}

/// `void PS2BezierMan_v12(self, int value)` (0x394bf0): store `value` at `+0x34c`.
pub fn ps2_bezier_man_v12_00394bf0(c: &mut Cpu, this: u32, value: u32) {
    c.sw(this.wrapping_add(BEZIER_FIELD_34C), value as u64);
}

/// `void PS2BezierMan_v13(self, int value)` (0x394bf8): store `value` at `+0x350`.
pub fn ps2_bezier_man_v13_00394bf8(c: &mut Cpu, this: u32, value: u32) {
    c.sw(this.wrapping_add(BEZIER_FIELD_350), value as u64);
}

/// `int PS2BezierMan_v14(self)` (0x394c00): load the word at `+0x344` (sign-extended in `v0`).
pub fn ps2_bezier_man_v14_00394c00(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(BEZIER_FIELD_344)) as u32
}

/// `int PS2BezierMan_v15(self)` (0x394c08): load the word at `+0x34c` (sign-extended in `v0`).
pub fn ps2_bezier_man_v15_00394c08(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(BEZIER_FIELD_34C)) as u32
}

/// `int PS2BezierMan_v16(self)` (0x394c10): load the word at `+0x350` (sign-extended in `v0`).
pub fn ps2_bezier_man_v16_00394c10(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(BEZIER_FIELD_350)) as u32
}

pub fn vfx_tube_render_003968c8() {}

pub fn path_arrow_update_00396918() {}

pub fn path_arrow_render_00396920() {}

pub fn detail_system_v05_00396958() {}

// --- PS2GraphicsMan_EmitLightingPacket (0x00396b40). -------------------------------------------

/// `void PS2GraphicsMan_EmitLightingPacket(PS2GraphicsMan* gm)` (0x396b40): write the mode word
/// at the render-state record, splice the uncached lighting list pointer into the record at
/// `+0xc`, append the type-6 packet header (tag `0x6000000c`, `0x8000 << 45`, word
/// `0x6c0a000701000101`, zero), copy the ten 16-byte lighting quads from `gm+0x6bb0` and append the
/// zero word and list-end tag, then store the masked next-list pointer back at `gm+0x5a00`.
/// Returns the list-end tag word the old body leaves in `v0`.
pub fn ps2_graphics_man_emit_lighting_packet(c: &mut Cpu, gm: u32) -> u64 {
    let rs = c.lw(gm.wrapping_add(GM_RENDER_STATE)) as u32;
    let mode = (c.lw(rs.wrapping_add(GM_RS_MODE)) & LIGHT_MODE_KEEP) | LIGHT_MODE_SET;
    c.sw(rs.wrapping_add(GM_RS_MODE), mode);
    let rs = c.lw(gm.wrapping_add(GM_RENDER_STATE)) as u32;
    let list = c.lw(gm.wrapping_add(GM_LIGHTING_LIST));
    let old_link = c.lw(rs.wrapping_add(GM_RS_ADDR));
    let link = (old_link & LIGHT_LIST_LINK_KEEP) | (list & LIGHT_LIST_LINK_MASK);
    c.sw(rs.wrapping_add(GM_RS_ADDR), link);

    let list = c.lw(gm.wrapping_add(GM_LIGHTING_LIST));
    let packet = list | LIGHT_LIST_UNCACHED;
    let p = packet as u32;
    c.sd(p, LIGHT_LIST_TAG);
    c.sd(p.wrapping_add(0x10), LIGHT_LIST_PAD);
    c.sd(p.wrapping_add(0x18), LIGHT_LIST_WORD3);
    c.sd(p.wrapping_add(0x8), 0);

    let mut dst = p.wrapping_add(LIGHT_PACKET_QUADS);
    let mut src = gm.wrapping_add(GM_LIGHTING_QUADS);
    let mut count = LIGHT_QUAD_COUNT;
    loop {
        let quad = c.bus.read128(src);
        count = count.wrapping_sub(1);
        src = src.wrapping_add(0x10);
        c.bus.write128(dst, quad);
        let more = count >= 0;
        dst = dst.wrapping_add(0x10);
        if more {
            continue;
        }
        break;
    }

    let tail = p.wrapping_add(LIGHT_PACKET_TAIL);
    c.sd(tail, 0);
    c.sd(p.wrapping_add(LIGHT_PACKET_END_TAG), LIGHT_END_TAG);
    let next = (p.wrapping_add(LIGHT_PACKET_SIZE)) & LIGHT_LIST_POINTER_MASK;
    c.sw(gm.wrapping_add(GM_LIGHTING_LIST), next as u64);
    LIGHT_END_TAG
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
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

fn a_defer_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = defer_man_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_engine_store_word(c: &mut Cpu) {
    ui_engine_store_word(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_font_draw_text_varargs_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_draw_text_varargs_2(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        FpuF32(c.f[14]),
        FpuF32(c.f[16]),
        FpuF32(c.f[18]),
    );
    done_void(c, ra, r);
}

fn a_font_draw_text_centered_varargs_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_draw_text_centered_varargs_2(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        FpuF32(c.f[14]),
        FpuF32(c.f[16]),
        FpuF32(c.f[18]),
    );
    done_void(c, ra, r);
}

fn a_font_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_free(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_font_find_line_break_w(c: &mut Cpu) {
    let v = font_find_line_break_w(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg(c, 2),
        arg(c, 3),
        FpuF32(c.f[12]),
        FpuF32(c.f[13]),
    );
    c.g[V0][0] = v;
    ret(c);
}

fn a_font_draw_text_centered_w(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_draw_text_centered_w(
        c,
        arg64(c, 0),
        arg64(c, 1),
        FpuF32(c.f[12]),
        FpuF32(c.f[13]),
    );
    done_void(c, ra, r);
}

fn a_font_draw_text_right_w(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_draw_text_right_w(
        c,
        arg64(c, 0),
        arg64(c, 1),
        FpuF32(c.f[12]),
        FpuF32(c.f[13]),
    );
    done_void(c, ra, r);
}

fn a_fx_trail_set_flag_a4(c: &mut Cpu) {
    fx_trail_set_flag_a4(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_vfx_component_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_component_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_graphics_man_set_default_display_mode_00393fa8(c: &mut Cpu) {
    graphics_man_set_default_display_mode_00393fa8();
    ret(c);
}

fn a_graphics_man_is_progressive_00393fb0(c: &mut Cpu) {
    set_ret(c, graphics_man_is_progressive_00393fb0());
    ret(c);
}

fn a_graphics_man_v16_00394008(c: &mut Cpu) {
    graphics_man_v16_00394008();
    ret(c);
}

fn a_graphics_man_try_acquire_frame_00394010(c: &mut Cpu) {
    set_ret(c, graphics_man_try_acquire_frame_00394010());
    ret(c);
}

fn a_graphics_man_is_idle_00394018(c: &mut Cpu) {
    set_ret(c, graphics_man_is_idle_00394018());
    ret(c);
}

fn a_graphics_man_release_texture_ref_003942c0(c: &mut Cpu) {
    graphics_man_release_texture_ref_003942c0();
    ret(c);
}

fn a_graphics_man_draw_transition_003942c8(c: &mut Cpu) {
    graphics_man_draw_transition_003942c8();
    ret(c);
}

fn a_graphics_man_v62_003942d0(c: &mut Cpu) {
    graphics_man_v62_003942d0();
    ret(c);
}

fn a_graphics_man_get_color_mask_003942d8(c: &mut Cpu) {
    set_ret(c, graphics_man_get_color_mask_003942d8(arg(c, 0)));
    ret(c);
}

fn a_graphics_man_v65_003942e0(c: &mut Cpu) {
    graphics_man_v65_003942e0();
    ret(c);
}

fn a_graphics_man_clear_lights_003945b8(c: &mut Cpu) {
    graphics_man_clear_lights_003945b8();
    ret(c);
}

fn a_graphics_man_add_light_003945c0(c: &mut Cpu) {
    graphics_man_add_light_003945c0();
    ret(c);
}

fn a_graphics_man_v74_003945c8(c: &mut Cpu) {
    graphics_man_v74_003945c8();
    ret(c);
}

fn a_graphics_man_v88_003945d0(c: &mut Cpu) {
    graphics_man_v88_003945d0();
    ret(c);
}

fn a_graphics_man_draw_shadow_volume_003945d8(c: &mut Cpu) {
    graphics_man_draw_shadow_volume_003945d8();
    ret(c);
}

fn a_graphics_man_draw_board_wake_003945e0(c: &mut Cpu) {
    graphics_man_draw_board_wake_003945e0();
    ret(c);
}

fn a_graphics_man_v98_003945e8(c: &mut Cpu) {
    graphics_man_v98_003945e8();
    ret(c);
}

fn a_graphics_man_draw_skinned_model_shadow_00394610(c: &mut Cpu) {
    graphics_man_draw_skinned_model_shadow_00394610();
    ret(c);
}

fn a_graphics_man_v102_00394618(c: &mut Cpu) {
    graphics_man_v102_00394618();
    ret(c);
}

fn a_graphics_man_v103_00394620(c: &mut Cpu) {
    graphics_man_v103_00394620();
    ret(c);
}

fn a_graphics_man_v104_00394628(c: &mut Cpu) {
    graphics_man_v104_00394628();
    ret(c);
}

fn a_graphics_man_v105_00394630(c: &mut Cpu) {
    graphics_man_v105_00394630();
    ret(c);
}

fn a_graphics_man_v106_00394638(c: &mut Cpu) {
    graphics_man_v106_00394638();
    ret(c);
}

fn a_graphics_man_v107_00394640(c: &mut Cpu) {
    graphics_man_v107_00394640();
    ret(c);
}

fn a_graphics_man_v108_00394648(c: &mut Cpu) {
    graphics_man_v108_00394648();
    ret(c);
}

fn a_graphics_man_v109_00394650(c: &mut Cpu) {
    graphics_man_v109_00394650();
    ret(c);
}

fn a_graphics_man_v110_00394658(c: &mut Cpu) {
    graphics_man_v110_00394658();
    ret(c);
}

fn a_graphics_man_v111_00394660(c: &mut Cpu) {
    graphics_man_v111_00394660();
    ret(c);
}

fn a_graphics_man_v112_00394668(c: &mut Cpu) {
    graphics_man_v112_00394668();
    ret(c);
}

fn a_graphics_man_v113_00394670(c: &mut Cpu) {
    graphics_man_v113_00394670();
    ret(c);
}

fn a_graphics_man_get_flip_count_00394678(c: &mut Cpu) {
    set_ret(c, graphics_man_get_flip_count_00394678());
    ret(c);
}

fn a_graphics_man_update_lens_effects_00394680(c: &mut Cpu) {
    graphics_man_update_lens_effects_00394680();
    ret(c);
}

fn a_graphics_man_add_view_00394688(c: &mut Cpu) {
    graphics_man_add_view_00394688();
    ret(c);
}

fn a_grid_mesh_base_set_scale_00394b68(c: &mut Cpu) {
    grid_mesh_base_set_scale_00394b68();
    ret(c);
}

fn a_bezier_man_base_v04_00394b78(c: &mut Cpu) {
    bezier_man_base_v04_00394b78();
    ret(c);
}

fn a_bezier_man_base_v05_00394b80(c: &mut Cpu) {
    bezier_man_base_v05_00394b80();
    ret(c);
}

fn a_bezier_man_base_v19_00394b88(c: &mut Cpu) {
    bezier_man_base_v19_00394b88(c, arg(c, 0), FpuF32(c.f[12]));
    ret(c);
}

fn a_bezier_man_base_v20_00394b90(c: &mut Cpu) {
    c.f[0] = bezier_man_base_v20_00394b90(c, arg(c, 0)).0;
    ret(c);
}

fn a_ps2_bezier_man_set_lod_near_dist_00394bc0(c: &mut Cpu) {
    ps2_bezier_man_set_lod_near_dist_00394bc0(c, arg(c, 0), FpuF32(c.f[12]));
    ret(c);
}

fn a_ps2_bezier_man_set_lod_far_dist_00394bc8(c: &mut Cpu) {
    ps2_bezier_man_set_lod_far_dist_00394bc8(c, arg(c, 0), FpuF32(c.f[12]));
    ret(c);
}

fn a_ps2_bezier_man_get_lod_near_dist_00394bd0(c: &mut Cpu) {
    c.f[0] = ps2_bezier_man_get_lod_near_dist_00394bd0(c, arg(c, 0)).0;
    ret(c);
}

fn a_ps2_bezier_man_get_lod_far_dist_00394bd8(c: &mut Cpu) {
    c.f[0] = ps2_bezier_man_get_lod_far_dist_00394bd8(c, arg(c, 0)).0;
    ret(c);
}

fn a_ps2_bezier_man_v10_00394be0(c: &mut Cpu) {
    ps2_bezier_man_v10_00394be0(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_ps2_bezier_man_v11_00394be8(c: &mut Cpu) {
    ps2_bezier_man_v11_00394be8(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_ps2_bezier_man_v12_00394bf0(c: &mut Cpu) {
    ps2_bezier_man_v12_00394bf0(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_ps2_bezier_man_v13_00394bf8(c: &mut Cpu) {
    ps2_bezier_man_v13_00394bf8(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_ps2_bezier_man_v14_00394c00(c: &mut Cpu) {
    let a0 = arg(c, 0);
    let r = ps2_bezier_man_v14_00394c00(c, a0);
    set_ret(c, r);
    ret(c);
}

fn a_ps2_bezier_man_v15_00394c08(c: &mut Cpu) {
    let a0 = arg(c, 0);
    let r = ps2_bezier_man_v15_00394c08(c, a0);
    set_ret(c, r);
    ret(c);
}

fn a_ps2_bezier_man_v16_00394c10(c: &mut Cpu) {
    let a0 = arg(c, 0);
    let r = ps2_bezier_man_v16_00394c10(c, a0);
    set_ret(c, r);
    ret(c);
}

fn a_vfx_tube_render_003968c8(c: &mut Cpu) {
    vfx_tube_render_003968c8();
    ret(c);
}

fn a_path_arrow_update_00396918(c: &mut Cpu) {
    path_arrow_update_00396918();
    ret(c);
}

fn a_path_arrow_render_00396920(c: &mut Cpu) {
    path_arrow_render_00396920();
    ret(c);
}

fn a_detail_system_v05_00396958(c: &mut Cpu) {
    detail_system_v05_00396958();
    ret(c);
}

fn a_ps2_graphics_man_emit_lighting_packet(c: &mut Cpu) {
    c.g[V0][0] = ps2_graphics_man_emit_lighting_packet(c, arg(c, 0));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_4d50, a_defer_man_ctor, "DeferMan_ctor"),
    (0x0039_7138, a_ui_engine_store_word, "UIEngine_StoreWord"),
    (
        0x0021_d160,
        a_font_draw_text_varargs_2,
        "Font_DrawTextVarargs_2",
    ),
    (
        0x0022_23e8,
        a_font_draw_text_centered_varargs_2,
        "Font_DrawTextCenteredVarargs_2",
    ),
    (0x0039_19e8, a_font_free, "Font_Free"),
    (0x0039_2680, a_font_find_line_break_w, "Font_FindLineBreakW"),
    (
        0x0039_2980,
        a_font_draw_text_centered_w,
        "Font_DrawTextCenteredW",
    ),
    (0x0039_2ad0, a_font_draw_text_right_w, "Font_DrawTextRightW"),
    (0x0039_2de8, a_fx_trail_set_flag_a4, "FXTrail_SetFlagA4"),
    (
        0x0039_6160,
        a_vfx_component_base_dtor,
        "VfxComponent_BaseDtor",
    ),
    (
        0x0039_3fa8,
        a_graphics_man_set_default_display_mode_00393fa8,
        "GraphicsMan_SetDefaultDisplayMode",
    ),
    (
        0x0039_3fb0,
        a_graphics_man_is_progressive_00393fb0,
        "GraphicsMan_IsProgressive",
    ),
    (0x0039_4008, a_graphics_man_v16_00394008, "GraphicsMan_v16"),
    (
        0x0039_4010,
        a_graphics_man_try_acquire_frame_00394010,
        "GraphicsMan_TryAcquireFrame",
    ),
    (
        0x0039_4018,
        a_graphics_man_is_idle_00394018,
        "GraphicsMan_IsIdle",
    ),
    (
        0x0039_42c0,
        a_graphics_man_release_texture_ref_003942c0,
        "GraphicsMan_ReleaseTextureRef",
    ),
    (
        0x0039_42c8,
        a_graphics_man_draw_transition_003942c8,
        "GraphicsMan_DrawTransition",
    ),
    (0x0039_42d0, a_graphics_man_v62_003942d0, "GraphicsMan_v62"),
    (
        0x0039_42d8,
        a_graphics_man_get_color_mask_003942d8,
        "GraphicsMan_GetColorMask",
    ),
    (0x0039_42e0, a_graphics_man_v65_003942e0, "GraphicsMan_v65"),
    (
        0x0039_45b8,
        a_graphics_man_clear_lights_003945b8,
        "GraphicsMan_ClearLights",
    ),
    (
        0x0039_45c0,
        a_graphics_man_add_light_003945c0,
        "GraphicsMan_AddLight",
    ),
    (0x0039_45c8, a_graphics_man_v74_003945c8, "GraphicsMan_v74"),
    (0x0039_45d0, a_graphics_man_v88_003945d0, "GraphicsMan_v88"),
    (
        0x0039_45d8,
        a_graphics_man_draw_shadow_volume_003945d8,
        "GraphicsMan_DrawShadowVolume",
    ),
    (
        0x0039_45e0,
        a_graphics_man_draw_board_wake_003945e0,
        "GraphicsMan_DrawBoardWake",
    ),
    (0x0039_45e8, a_graphics_man_v98_003945e8, "GraphicsMan_v98"),
    (
        0x0039_4610,
        a_graphics_man_draw_skinned_model_shadow_00394610,
        "GraphicsMan_DrawSkinnedModelShadow",
    ),
    (
        0x0039_4618,
        a_graphics_man_v102_00394618,
        "GraphicsMan_v102",
    ),
    (
        0x0039_4620,
        a_graphics_man_v103_00394620,
        "GraphicsMan_v103",
    ),
    (
        0x0039_4628,
        a_graphics_man_v104_00394628,
        "GraphicsMan_v104",
    ),
    (
        0x0039_4630,
        a_graphics_man_v105_00394630,
        "GraphicsMan_v105",
    ),
    (
        0x0039_4638,
        a_graphics_man_v106_00394638,
        "GraphicsMan_v106",
    ),
    (
        0x0039_4640,
        a_graphics_man_v107_00394640,
        "GraphicsMan_v107",
    ),
    (
        0x0039_4648,
        a_graphics_man_v108_00394648,
        "GraphicsMan_v108",
    ),
    (
        0x0039_4650,
        a_graphics_man_v109_00394650,
        "GraphicsMan_v109",
    ),
    (
        0x0039_4658,
        a_graphics_man_v110_00394658,
        "GraphicsMan_v110",
    ),
    (
        0x0039_4660,
        a_graphics_man_v111_00394660,
        "GraphicsMan_v111",
    ),
    (
        0x0039_4668,
        a_graphics_man_v112_00394668,
        "GraphicsMan_v112",
    ),
    (
        0x0039_4670,
        a_graphics_man_v113_00394670,
        "GraphicsMan_v113",
    ),
    (
        0x0039_4678,
        a_graphics_man_get_flip_count_00394678,
        "GraphicsMan_GetFlipCount",
    ),
    (
        0x0039_4680,
        a_graphics_man_update_lens_effects_00394680,
        "GraphicsMan_UpdateLensEffects",
    ),
    (
        0x0039_4688,
        a_graphics_man_add_view_00394688,
        "GraphicsMan_AddView",
    ),
    (
        0x0039_4b68,
        a_grid_mesh_base_set_scale_00394b68,
        "GridMeshBase_SetScale",
    ),
    (
        0x0039_4b78,
        a_bezier_man_base_v04_00394b78,
        "BezierManBase_v04",
    ),
    (
        0x0039_4b80,
        a_bezier_man_base_v05_00394b80,
        "BezierManBase_v05",
    ),
    (
        0x0039_4b88,
        a_bezier_man_base_v19_00394b88,
        "BezierManBase_v19",
    ),
    (
        0x0039_4b90,
        a_bezier_man_base_v20_00394b90,
        "BezierManBase_v20",
    ),
    (
        0x0039_4bc0,
        a_ps2_bezier_man_set_lod_near_dist_00394bc0,
        "PS2BezierMan_SetLodNearDist",
    ),
    (
        0x0039_4bc8,
        a_ps2_bezier_man_set_lod_far_dist_00394bc8,
        "PS2BezierMan_SetLodFarDist",
    ),
    (
        0x0039_4bd0,
        a_ps2_bezier_man_get_lod_near_dist_00394bd0,
        "PS2BezierMan_GetLodNearDist",
    ),
    (
        0x0039_4bd8,
        a_ps2_bezier_man_get_lod_far_dist_00394bd8,
        "PS2BezierMan_GetLodFarDist",
    ),
    (
        0x0039_4be0,
        a_ps2_bezier_man_v10_00394be0,
        "PS2BezierMan_v10",
    ),
    (
        0x0039_4be8,
        a_ps2_bezier_man_v11_00394be8,
        "PS2BezierMan_v11",
    ),
    (
        0x0039_4bf0,
        a_ps2_bezier_man_v12_00394bf0,
        "PS2BezierMan_v12",
    ),
    (
        0x0039_4bf8,
        a_ps2_bezier_man_v13_00394bf8,
        "PS2BezierMan_v13",
    ),
    (
        0x0039_4c00,
        a_ps2_bezier_man_v14_00394c00,
        "PS2BezierMan_v14",
    ),
    (
        0x0039_4c08,
        a_ps2_bezier_man_v15_00394c08,
        "PS2BezierMan_v15",
    ),
    (
        0x0039_4c10,
        a_ps2_bezier_man_v16_00394c10,
        "PS2BezierMan_v16",
    ),
    (0x0039_68c8, a_vfx_tube_render_003968c8, "VfxTube_Render"),
    (
        0x0039_6918,
        a_path_arrow_update_00396918,
        "PathArrow_Update",
    ),
    (
        0x0039_6920,
        a_path_arrow_render_00396920,
        "PathArrow_Render",
    ),
    (
        0x0039_6958,
        a_detail_system_v05_00396958,
        "DetailSystem_v05",
    ),
    (
        0x0039_6b40,
        a_ps2_graphics_man_emit_lighting_packet,
        "PS2GraphicsMan_EmitLightingPacket",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const FONT_PIX: u32 = 0x4;
    const FONT_SCALE_X: u32 = 0x38;
    const FONT_SCALE_Y: u32 = 0x3c;
    const FONT_HANDLE: u32 = 0x60;
    const FONT_GLYPH_COUNT: u32 = 0x0;
    const FONT_GLYPH_TABLE: u32 = 0x4;
    const FONT_GLYPH_DEFAULT: u32 = 0x8;
    const FONT_GLYPH_FIRST: u32 = 0xc;
    const FONT_GLYPH_LAST: u32 = 0x10;
    const FONT_PAD_X: u32 = 0x28;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::lighting::PlayerLights;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `font_5`).
    const GATE: u32 = DATA + 0x3790;
    const MAGIC: u32 = 0x5e25_000a;

    // This module's private fixture range: DATA + 0x940000 .. DATA + 0x980000.
    const FIX: u32 = DATA + 0x94_0000;
    const RESULT: u32 = FIX;
    const SPILL_LOG: u32 = FIX + 0x40;
    const OBJ: u32 = FIX + 0x1000;

    /// The real live DeferMan allocation (`EA_MemAllocNamed(0x6b100, "DEFER MAN")`,
    /// `docs/investigation/structs/render.md`): the constructor's record/state/emit tables
    /// span `0x69cc0` bytes and are not private fixture scratch.
    const DEFER_MAN: u32 = 0x0080_95f0;

    #[derive(Clone, Copy)]
    enum Out {
        V0,
        V0F0,
    }

    fn finish(c: &mut Cpu, out: Out) {
        c.bus.write64(RESULT, c.g[V0][0]);
        if matches!(out, Out::V0F0) {
            c.bus.write64(RESULT + 8, c.f[0] as u64);
        }
        c.bus.write64(RESULT + 0x10, c.pc as u64);
        c.bus.write64(RESULT + 0x18, c.g[SP][0]);
        c.bus.write64(RESULT + 0x20, c.g[RA][0]);
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        for i in 0..6u32 {
            c.bus.write64(RESULT + 8 * i as u32, 0);
        }
        r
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

    fn ptr_full(r: &mut Rng, seed: u32, addr: u32) -> u64 {
        high_bits(r, seed) | addr as u64
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident, $out:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                finish(c, $out);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                finish(c, $out);
            }
        };
    }

    macro_rules! leaf_boundary {
        ($old:ident, $new:ident, $test:ident, $oldf:expr, $adm:ident, $entry:expr) => {
            pair!($old, $new, $oldf, $adm, Out::V0);
            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $old,
                    $new,
                    8,
                    &|c, seed| {
                        c.pc = $entry;
                        let _r = prepare(c, seed, ($entry) as u64);
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let dest = c.g[A0][0] as u32;
        let value = c.g[A1][0] as u8;
        let len = (c.g[A2][0] as u32).min(0x40);
        for i in 0..len {
            c.bus.write8(dest.wrapping_add(i), value);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ea_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_mem_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_measure_text_w(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_measure_text_w),
                ssx3_ee::s12::f_003921f0__generated,
            );
        }
        let h = fakes::mix(
            c.g[A0][0] ^ c.g[A1][0].rotate_left(17) ^ ((c.f[12] as u64) << 32) ^ c.f[13] as u64,
        );
        c.f[0] = 0x3f80_0000u32.wrapping_add((h as u32) & 0x007f_ffff);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw_text_w(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_text_w),
                ssx3_ee::s12::f_00391e30__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn copy_spill(c: &mut Cpu) {
        let ap = c.g[A2][0] as u32;
        for i in 0..15u32 {
            let v = c.bus.read32(ap.wrapping_sub(0xc).wrapping_add(4 * i));
            c.bus.write32(SPILL_LOG + 4 * i, v);
        }
    }

    fn fake_draw_text_f(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_text_f),
                ssx3_ee::s12::f_00391c48__generated,
            );
        }
        copy_spill(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw_text_centered_f(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_text_centered_f),
                ssx3_ee::s13::f_003929f8__generated,
            );
        }
        copy_spill(c);
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_memset,
            prev_cell(fake_memset),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
            fake_ea_mem_free,
            prev_cell(fake_ea_mem_free),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003921F0),
            fake_measure_text_w,
            prev_cell(fake_measure_text_w),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391E30),
            fake_draw_text_w,
            prev_cell(fake_draw_text_w),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391C48),
            fake_draw_text_f,
            prev_cell(fake_draw_text_f),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003929F8),
            fake_draw_text_centered_f,
            prev_cell(fake_draw_text_centered_f),
        );
    }

    // --- DeferMan_ctor. ------------------------------------------------------------------------
    // Branches: the constructor is straight-line (record loop 2600, state loop 1024, one emit
    // state, each with two -1 halfwords and one memset call); unwinds are not taken by
    // boundary's deterministic fakes. Noncanonical high halves of `self` returned whole.

    pair!(
        old_defer_man_ctor,
        new_defer_man_ctor,
        ssx3_ee::s13::f_00394d50__generated,
        a_defer_man_ctor,
        Out::V0
    );

    #[test]
    fn defer_man_ctor_boundary() {
        install_fakes();
        fakes::boundary(old_defer_man_ctor, new_defer_man_ctor, 4, &|c, seed| {
            c.pc = 0x0039_4d50;
            let mut r = prepare(c, seed, 0x0039_4d50);
            fill(c, &mut r, DEFER_MAN, 0x69cc0 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | DEFER_MAN as u64;
        });
    }

    // --- UIEngine_StoreWord. -------------------------------------------------------------------
    // Branches: none; word store overwritten in prefilled destination, aligned addresses,
    // noncanonical high halves on both pointers, live v0 untouched.

    pair!(
        old_ui_engine_store_word,
        new_ui_engine_store_word,
        ssx3_ee::s13::f_00397138__generated,
        a_ui_engine_store_word,
        Out::V0
    );

    #[test]
    fn ui_engine_store_word_boundary() {
        fakes::boundary_mapped(
            old_ui_engine_store_word,
            new_ui_engine_store_word,
            16,
            &|c, seed| {
                c.pc = 0x0039_7138;
                let mut r = prepare(c, seed, 0x0039_7138);
                let dst = OBJ + 0x100 + 4 * (seed & 7);
                fill(c, &mut r, dst, 4);
                c.g[A0][0] = ptr_full(&mut r, seed, dst);
                c.g[A1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Font_DrawTextVarargs_2 / Font_DrawTextCenteredVarargs_2. ------------------------------
    // Branches: straight-line spill and forward; the fake copies the 0x3c-byte spill window
    // (f14/f16/f18 and a2..t3) to RAM, so both layouts are compared. Whole 64-bit lanes vary.

    fn varargs_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry as u64);
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.g[T0][0] = full64(&mut r);
        c.g[T1][0] = full64(&mut r);
        c.g[T2][0] = full64(&mut r);
        c.g[T3][0] = full64(&mut r);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.f[14] = r.next_u32();
        c.f[16] = r.next_u32();
        c.f[18] = r.next_u32();
        for i in 0..15u32 {
            c.bus.write32(SPILL_LOG + 4 * i, 0);
        }
    }

    pair!(
        old_font_draw_text_varargs_2,
        new_font_draw_text_varargs_2,
        ssx3_ee::s05::f_0021d160__generated,
        a_font_draw_text_varargs_2,
        Out::V0
    );

    #[test]
    fn font_draw_text_varargs_2_boundary() {
        install_fakes();
        fakes::boundary(
            old_font_draw_text_varargs_2,
            new_font_draw_text_varargs_2,
            8,
            &|c, seed| {
                c.pc = 0x0021_d160;
                varargs_setup(c, seed, 0x0021_d160)
            },
        );
    }

    pair!(
        old_font_draw_text_centered_varargs_2,
        new_font_draw_text_centered_varargs_2,
        ssx3_ee::s05::f_002223e8__generated,
        a_font_draw_text_centered_varargs_2,
        Out::V0
    );

    #[test]
    fn font_draw_text_centered_varargs_2_boundary() {
        install_fakes();
        fakes::boundary(
            old_font_draw_text_centered_varargs_2,
            new_font_draw_text_centered_varargs_2,
            8,
            &|c, seed| {
                c.pc = 0x0022_23e8;
                varargs_setup(c, seed, 0x0022_23e8)
            },
        );
    }

    // --- Font_Free. ----------------------------------------------------------------------------
    // Branches: pix zero/nonzero (skip/free); handle negative/nonnegative (skip/call v50);
    // teardown slot target either EA_MemFree or operator_delete (both gated fakes); signed
    // slot deltas; noncanonical high halves; live v0 checked through RESULT.

    fn font_free_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_19e8);
        fill(c, &mut r, OBJ, 0x80 / 4);
        let pix = if seed % 2 == 0 {
            0u32
        } else {
            0x8000_0000 | (seed << 4) | 0x10
        };
        c.bus.write32(OBJ + FONT_PIX, pix);
        let handle = if seed / 2 % 2 == 0 {
            0x20 + (seed & 0x1f)
        } else {
            0x8000_0000 | (seed & 0xff)
        };
        c.bus.write32(OBJ + FONT_HANDLE, handle);
        let gfx = OBJ + 0x200;
        let table = OBJ + 0x400;
        c.bus.write32(GAME_GP + GP_FONT_GRAPHICS, gfx);
        c.bus.write32(gfx + FONT_GRAPHICS_VTABLE, table);
        let delta = if seed % 4 == 0 {
            -4i16
        } else {
            ((seed as i16) << 2) & !3
        };
        c.bus.write16(table + FONT_GRAPHICS_SLOT, delta as u16);
        let target = if seed % 3 == 0 {
            BUILTIN_DELETE
        } else {
            EA_MEM_FREE
        };
        c.bus.write32(table + FONT_GRAPHICS_SLOT_FN, target);
        c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
    }

    pair!(
        old_font_free,
        new_font_free,
        ssx3_ee::s12::f_003919e8__generated,
        a_font_free,
        Out::V0
    );

    #[test]
    fn font_free_boundary() {
        install_fakes();
        fakes::boundary(old_font_free, new_font_free, 32, &|c, seed| {
            c.pc = 0x0039_19e8;
            font_free_setup(c, seed)
        });
    }

    // --- Font_FindLineBreakW. ------------------------------------------------------------------
    // Branches: empty string (room/full), leading/all spaces, early full-space break, trailing
    // trim with space skip to non-space and to NUL, max limit, below-first/no glyph, direct
    // glyphs, sorted-tail binary-search hit (all four tail codes) and miss (default), unseen
    // no-room early return (including whole high halves of a1), room/full string-end, and the
    // `^ 0x20` previous-char bookkeeping with spaced and consecutive-space strings. Every
    // kind (0..9), width (0,10,15,20,30,500) and scale (1,0.5,2) combination is reached by
    // seeds 0..89; negative pad_x on seeds divisible by 7. Event delivery is not scheduled.

    const LB_FONT: u32 = OBJ;
    const LB_STR: u32 = OBJ + 0x100;
    const LB_DST: u32 = OBJ + 0x200;
    const LB_GLYPHS: u32 = OBJ + 0x400;

    fn find_line_break_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_2680);
        fill(c, &mut r, LB_FONT, 0x40 / 4);
        fill(c, &mut r, LB_GLYPHS, 0x500 / 4);
        fill(c, &mut r, LB_DST, 0x40 / 4);
        c.bus.write32(LB_FONT + FONT_GLYPH_COUNT, 0x44);
        c.bus.write32(LB_FONT + FONT_GLYPH_TABLE, LB_GLYPHS);
        c.bus
            .write32(LB_FONT + FONT_GLYPH_DEFAULT, LB_GLYPHS + 0x400);
        c.bus.write32(LB_FONT + FONT_GLYPH_FIRST, 0x20);
        c.bus.write32(LB_FONT + FONT_GLYPH_LAST, 0x5f);
        let pad = if seed % 7 == 0 {
            f32::to_bits(-2.0)
        } else {
            f32::to_bits(2.0)
        };
        c.bus.write32(LB_FONT + FONT_PAD_X, pad);
        for i in 0..0x40u32 {
            let g = LB_GLYPHS + GLYPH_STRIDE * i;
            c.bus.write16(g, (0x20 + i) as u16);
            c.bus.write8(g + GLYPH_WIDTH, 8);
            c.bus.write8(g + GLYPH_ADV, 9);
            c.bus.write8(g + GLYPH_XOFF, 1);
        }
        for i in 0..4u32 {
            let g = LB_GLYPHS + GLYPH_STRIDE * (0x40 + i);
            c.bus.write16(g, (0x70 + 2 * i) as u16);
            c.bus.write8(g + GLYPH_WIDTH, 8);
            c.bus.write8(g + GLYPH_ADV, 9);
            c.bus.write8(g + GLYPH_XOFF, 1);
        }
        let def = LB_GLYPHS + 0x400;
        c.bus.write16(def, 0x7f);
        c.bus.write8(def + GLYPH_WIDTH, 3);
        c.bus.write8(def + GLYPH_ADV, 4);
        c.bus.write8(def + GLYPH_XOFF, 0xfb);

        const KINDS: [[u16; 12]; 10] = [
            [0x41, 0x42, 0x20, 0x43, 0x44, 0x20, 0x45, 0x46, 0, 0, 0, 0],
            [0x41, 0x41, 0x41, 0x41, 0x41, 0x41, 0x41, 0x41, 0, 0, 0, 0],
            [
                0x70, 0x72, 0x20, 0x74, 0x76, 0x20, 0x41, 0x20, 0x42, 0, 0, 0,
            ],
            [0x20, 0x20, 0x41, 0x42, 0x20, 0, 0, 0, 0, 0, 0, 0],
            [0x7f, 0x41, 0x20, 0x42, 0, 0, 0, 0, 0, 0, 0, 0],
            [0x41, 0x01, 0x42, 0x20, 0x43, 0x01, 0x44, 0, 0, 0, 0, 0],
            [0x5f, 0x41, 0x60, 0x20, 0x42, 0, 0, 0, 0, 0, 0, 0],
            [0x41, 0x20, 0x20, 0x20, 0x20, 0x20, 0, 0, 0, 0, 0, 0],
            [0; 12],
            [0x20, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ];
        let kind = (seed % 10) as usize;
        for (i, &code) in KINDS[kind].iter().enumerate() {
            c.bus.write16(LB_STR + 2 * i as u32, code);
        }

        c.g[A0][0] = ptr_full(&mut r, seed, LB_FONT);
        c.g[A1][0] = ptr_full(&mut r, seed / 2, LB_STR);
        c.g[A2][0] = ptr_full(&mut r, seed / 3, LB_DST);
        let max = if seed % 11 == 0 {
            3u32
        } else if seed % 13 == 0 {
            5u32
        } else {
            12u32
        };
        c.g[A3][0] = ptr_full(&mut r, seed / 4, max);
        let widths = [0.0f32, 10.0, 15.0, 20.0, 30.0, 500.0];
        let scales = [1.0f32, 0.5, 2.0];
        c.f[12] = scales[(seed % 3) as usize].to_bits();
        c.f[13] = widths[seed as usize / 10 % 6].to_bits();
    }

    pair!(
        old_font_find_line_break_w,
        new_font_find_line_break_w,
        ssx3_ee::s12::f_00392680__generated,
        a_font_find_line_break_w,
        Out::V0
    );

    #[test]
    fn font_find_line_break_w_boundary() {
        fakes::boundary_mapped(
            old_font_find_line_break_w,
            new_font_find_line_break_w,
            90,
            &|c, seed| {
                c.pc = 0x0039_2680;
                find_line_break_setup(c, seed)
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Font_DrawTextCenteredW / Font_DrawTextRightW. -----------------------------------------
    // Branches: straight-line measure -> draw wrappers; both calls reached every seed, with
    // whole 64-bit font/str lanes, edge floats for scales/x/y and a measure fake whose f0
    // depends on its arguments. Unwinds are not taken.

    const WIDE_STR: u32 = OBJ + 0x100;

    fn wide_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry as u64);
        fill(c, &mut r, OBJ, 0x40 / 4);
        c.bus.write32(OBJ + FONT_SCALE_X, r.edge_f32());
        c.bus.write32(OBJ + FONT_SCALE_Y, r.edge_f32());
        c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
        c.g[A1][0] = ptr_full(&mut r, seed / 2, WIDE_STR);
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
    }

    pair!(
        old_font_draw_text_centered_w,
        new_font_draw_text_centered_w,
        ssx3_ee::s13::f_00392980__generated,
        a_font_draw_text_centered_w,
        Out::V0
    );

    #[test]
    fn font_draw_text_centered_w_boundary() {
        install_fakes();
        fakes::boundary(
            old_font_draw_text_centered_w,
            new_font_draw_text_centered_w,
            32,
            &|c, seed| {
                c.pc = 0x0039_2980;
                wide_setup(c, seed, 0x0039_2980)
            },
        );
    }

    pair!(
        old_font_draw_text_right_w,
        new_font_draw_text_right_w,
        ssx3_ee::s13::f_00392ad0__generated,
        a_font_draw_text_right_w,
        Out::V0
    );

    #[test]
    fn font_draw_text_right_w_boundary() {
        install_fakes();
        fakes::boundary(
            old_font_draw_text_right_w,
            new_font_draw_text_right_w,
            32,
            &|c, seed| {
                c.pc = 0x0039_2ad0;
                wide_setup(c, seed, 0x0039_2ad0)
            },
        );
    }

    // --- FXTrail_SetFlagA4. --------------------------------------------------------------------
    // Branches: none; aligned flag word store at `+0xa4`, whole incoming a1 low word,
    // noncanonical pointer high halves, live v0 untouched.

    pair!(
        old_fx_trail_set_flag_a4,
        new_fx_trail_set_flag_a4,
        ssx3_ee::s13::f_00392de8__generated,
        a_fx_trail_set_flag_a4,
        Out::V0
    );

    #[test]
    fn fx_trail_set_flag_a4_boundary() {
        fakes::boundary_mapped(
            old_fx_trail_set_flag_a4,
            new_fx_trail_set_flag_a4,
            16,
            &|c, seed| {
                c.pc = 0x0039_2de8;
                let mut r = prepare(c, seed, 0x0039_2de8);
                fill(c, &mut r, OBJ + 0xa0, 4);
                // The player lights are a live typed object on half the seeds.
                if seed / 2 % 2 == 1 {
                    c.object::<PlayerLights>(OBJ);
                }
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.g[A1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VfxComponent_BaseDtor. ----------------------------------------------------------------
    // Branches: flags bit 0 clear (no delete) and set (gated operator_delete); the v-table
    // store is compared in RAM, whole a0/a1 lanes at the call, and the live v0 (base v-table)
    // is compared through RESULT.

    pair!(
        old_vfx_component_base_dtor,
        new_vfx_component_base_dtor,
        ssx3_ee::s13::f_00396160__generated,
        a_vfx_component_base_dtor,
        Out::V0
    );

    #[test]
    fn vfx_component_base_dtor_boundary() {
        install_fakes();
        fakes::boundary(
            old_vfx_component_base_dtor,
            new_vfx_component_base_dtor,
            32,
            &|c, seed| {
                c.pc = 0x0039_6160;
                let mut r = prepare(c, seed, 0x0039_6160);
                fill(c, &mut r, OBJ, 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                let flags = full64(&mut r) & !1 | (seed & 1) as u64;
                c.g[A1][0] = flags;
            },
        );
    }

    // --- GraphicsMan leaves. -------------------------------------------------------------------
    // Branches: none (no-op, constant returns or `self + 0xed8`); random registers and pointer
    // high halves, live v0/SP/RA/pc compared through RESULT.

    leaf_boundary!(
        old_graphics_man_set_default_display_mode_00393fa8,
        new_graphics_man_set_default_display_mode_00393fa8,
        graphics_man_set_default_display_mode_00393fa8_boundary,
        ssx3_ee::s13::f_00393fa8__generated,
        a_graphics_man_set_default_display_mode_00393fa8,
        0x0039_3fa8
    );

    leaf_boundary!(
        old_graphics_man_is_progressive_00393fb0,
        new_graphics_man_is_progressive_00393fb0,
        graphics_man_is_progressive_00393fb0_boundary,
        ssx3_ee::s13::f_00393fb0__generated,
        a_graphics_man_is_progressive_00393fb0,
        0x0039_3fb0
    );

    leaf_boundary!(
        old_graphics_man_v16_00394008,
        new_graphics_man_v16_00394008,
        graphics_man_v16_00394008_boundary,
        ssx3_ee::s13::f_00394008__generated,
        a_graphics_man_v16_00394008,
        0x0039_4008
    );

    leaf_boundary!(
        old_graphics_man_try_acquire_frame_00394010,
        new_graphics_man_try_acquire_frame_00394010,
        graphics_man_try_acquire_frame_00394010_boundary,
        ssx3_ee::s13::f_00394010__generated,
        a_graphics_man_try_acquire_frame_00394010,
        0x0039_4010
    );

    leaf_boundary!(
        old_graphics_man_is_idle_00394018,
        new_graphics_man_is_idle_00394018,
        graphics_man_is_idle_00394018_boundary,
        ssx3_ee::s13::f_00394018__generated,
        a_graphics_man_is_idle_00394018,
        0x0039_4018
    );

    leaf_boundary!(
        old_graphics_man_release_texture_ref_003942c0,
        new_graphics_man_release_texture_ref_003942c0,
        graphics_man_release_texture_ref_003942c0_boundary,
        ssx3_ee::s13::f_003942c0__generated,
        a_graphics_man_release_texture_ref_003942c0,
        0x0039_42c0
    );

    leaf_boundary!(
        old_graphics_man_draw_transition_003942c8,
        new_graphics_man_draw_transition_003942c8,
        graphics_man_draw_transition_003942c8_boundary,
        ssx3_ee::s13::f_003942c8__generated,
        a_graphics_man_draw_transition_003942c8,
        0x0039_42c8
    );

    leaf_boundary!(
        old_graphics_man_v62_003942d0,
        new_graphics_man_v62_003942d0,
        graphics_man_v62_003942d0_boundary,
        ssx3_ee::s13::f_003942d0__generated,
        a_graphics_man_v62_003942d0,
        0x0039_42d0
    );

    leaf_boundary!(
        old_graphics_man_get_color_mask_003942d8,
        new_graphics_man_get_color_mask_003942d8,
        graphics_man_get_color_mask_003942d8_boundary,
        ssx3_ee::s13::f_003942d8__generated,
        a_graphics_man_get_color_mask_003942d8,
        0x0039_42d8
    );

    leaf_boundary!(
        old_graphics_man_v65_003942e0,
        new_graphics_man_v65_003942e0,
        graphics_man_v65_003942e0_boundary,
        ssx3_ee::s13::f_003942e0__generated,
        a_graphics_man_v65_003942e0,
        0x0039_42e0
    );

    leaf_boundary!(
        old_graphics_man_clear_lights_003945b8,
        new_graphics_man_clear_lights_003945b8,
        graphics_man_clear_lights_003945b8_boundary,
        ssx3_ee::s13::f_003945b8__generated,
        a_graphics_man_clear_lights_003945b8,
        0x0039_45b8
    );

    leaf_boundary!(
        old_graphics_man_add_light_003945c0,
        new_graphics_man_add_light_003945c0,
        graphics_man_add_light_003945c0_boundary,
        ssx3_ee::s13::f_003945c0__generated,
        a_graphics_man_add_light_003945c0,
        0x0039_45c0
    );

    leaf_boundary!(
        old_graphics_man_v74_003945c8,
        new_graphics_man_v74_003945c8,
        graphics_man_v74_003945c8_boundary,
        ssx3_ee::s13::f_003945c8__generated,
        a_graphics_man_v74_003945c8,
        0x0039_45c8
    );

    leaf_boundary!(
        old_graphics_man_v88_003945d0,
        new_graphics_man_v88_003945d0,
        graphics_man_v88_003945d0_boundary,
        ssx3_ee::s13::f_003945d0__generated,
        a_graphics_man_v88_003945d0,
        0x0039_45d0
    );

    leaf_boundary!(
        old_graphics_man_draw_shadow_volume_003945d8,
        new_graphics_man_draw_shadow_volume_003945d8,
        graphics_man_draw_shadow_volume_003945d8_boundary,
        ssx3_ee::s13::f_003945d8__generated,
        a_graphics_man_draw_shadow_volume_003945d8,
        0x0039_45d8
    );

    leaf_boundary!(
        old_graphics_man_draw_board_wake_003945e0,
        new_graphics_man_draw_board_wake_003945e0,
        graphics_man_draw_board_wake_003945e0_boundary,
        ssx3_ee::s13::f_003945e0__generated,
        a_graphics_man_draw_board_wake_003945e0,
        0x0039_45e0
    );

    leaf_boundary!(
        old_graphics_man_v98_003945e8,
        new_graphics_man_v98_003945e8,
        graphics_man_v98_003945e8_boundary,
        ssx3_ee::s13::f_003945e8__generated,
        a_graphics_man_v98_003945e8,
        0x0039_45e8
    );

    leaf_boundary!(
        old_graphics_man_draw_skinned_model_shadow_00394610,
        new_graphics_man_draw_skinned_model_shadow_00394610,
        graphics_man_draw_skinned_model_shadow_00394610_boundary,
        ssx3_ee::s13::f_00394610__generated,
        a_graphics_man_draw_skinned_model_shadow_00394610,
        0x0039_4610
    );

    leaf_boundary!(
        old_graphics_man_v102_00394618,
        new_graphics_man_v102_00394618,
        graphics_man_v102_00394618_boundary,
        ssx3_ee::s13::f_00394618__generated,
        a_graphics_man_v102_00394618,
        0x0039_4618
    );

    leaf_boundary!(
        old_graphics_man_v103_00394620,
        new_graphics_man_v103_00394620,
        graphics_man_v103_00394620_boundary,
        ssx3_ee::s13::f_00394620__generated,
        a_graphics_man_v103_00394620,
        0x0039_4620
    );

    leaf_boundary!(
        old_graphics_man_v104_00394628,
        new_graphics_man_v104_00394628,
        graphics_man_v104_00394628_boundary,
        ssx3_ee::s13::f_00394628__generated,
        a_graphics_man_v104_00394628,
        0x0039_4628
    );

    leaf_boundary!(
        old_graphics_man_v105_00394630,
        new_graphics_man_v105_00394630,
        graphics_man_v105_00394630_boundary,
        ssx3_ee::s13::f_00394630__generated,
        a_graphics_man_v105_00394630,
        0x0039_4630
    );

    leaf_boundary!(
        old_graphics_man_v106_00394638,
        new_graphics_man_v106_00394638,
        graphics_man_v106_00394638_boundary,
        ssx3_ee::s13::f_00394638__generated,
        a_graphics_man_v106_00394638,
        0x0039_4638
    );

    leaf_boundary!(
        old_graphics_man_v107_00394640,
        new_graphics_man_v107_00394640,
        graphics_man_v107_00394640_boundary,
        ssx3_ee::s13::f_00394640__generated,
        a_graphics_man_v107_00394640,
        0x0039_4640
    );

    leaf_boundary!(
        old_graphics_man_v108_00394648,
        new_graphics_man_v108_00394648,
        graphics_man_v108_00394648_boundary,
        ssx3_ee::s13::f_00394648__generated,
        a_graphics_man_v108_00394648,
        0x0039_4648
    );

    leaf_boundary!(
        old_graphics_man_v109_00394650,
        new_graphics_man_v109_00394650,
        graphics_man_v109_00394650_boundary,
        ssx3_ee::s13::f_00394650__generated,
        a_graphics_man_v109_00394650,
        0x0039_4650
    );

    leaf_boundary!(
        old_graphics_man_v110_00394658,
        new_graphics_man_v110_00394658,
        graphics_man_v110_00394658_boundary,
        ssx3_ee::s13::f_00394658__generated,
        a_graphics_man_v110_00394658,
        0x0039_4658
    );

    leaf_boundary!(
        old_graphics_man_v111_00394660,
        new_graphics_man_v111_00394660,
        graphics_man_v111_00394660_boundary,
        ssx3_ee::s13::f_00394660__generated,
        a_graphics_man_v111_00394660,
        0x0039_4660
    );

    leaf_boundary!(
        old_graphics_man_v112_00394668,
        new_graphics_man_v112_00394668,
        graphics_man_v112_00394668_boundary,
        ssx3_ee::s13::f_00394668__generated,
        a_graphics_man_v112_00394668,
        0x0039_4668
    );

    leaf_boundary!(
        old_graphics_man_v113_00394670,
        new_graphics_man_v113_00394670,
        graphics_man_v113_00394670_boundary,
        ssx3_ee::s13::f_00394670__generated,
        a_graphics_man_v113_00394670,
        0x0039_4670
    );

    leaf_boundary!(
        old_graphics_man_get_flip_count_00394678,
        new_graphics_man_get_flip_count_00394678,
        graphics_man_get_flip_count_00394678_boundary,
        ssx3_ee::s13::f_00394678__generated,
        a_graphics_man_get_flip_count_00394678,
        0x0039_4678
    );

    leaf_boundary!(
        old_graphics_man_update_lens_effects_00394680,
        new_graphics_man_update_lens_effects_00394680,
        graphics_man_update_lens_effects_00394680_boundary,
        ssx3_ee::s13::f_00394680__generated,
        a_graphics_man_update_lens_effects_00394680,
        0x0039_4680
    );

    leaf_boundary!(
        old_graphics_man_add_view_00394688,
        new_graphics_man_add_view_00394688,
        graphics_man_add_view_00394688_boundary,
        ssx3_ee::s13::f_00394688__generated,
        a_graphics_man_add_view_00394688,
        0x0039_4688
    );

    leaf_boundary!(
        old_grid_mesh_base_set_scale_00394b68,
        new_grid_mesh_base_set_scale_00394b68,
        grid_mesh_base_set_scale_00394b68_boundary,
        ssx3_ee::s13::f_00394b68__generated,
        a_grid_mesh_base_set_scale_00394b68,
        0x0039_4b68
    );

    leaf_boundary!(
        old_bezier_man_base_v04_00394b78,
        new_bezier_man_base_v04_00394b78,
        bezier_man_base_v04_00394b78_boundary,
        ssx3_ee::s13::f_00394b78__generated,
        a_bezier_man_base_v04_00394b78,
        0x0039_4b78
    );

    leaf_boundary!(
        old_bezier_man_base_v05_00394b80,
        new_bezier_man_base_v05_00394b80,
        bezier_man_base_v05_00394b80_boundary,
        ssx3_ee::s13::f_00394b80__generated,
        a_bezier_man_base_v05_00394b80,
        0x0039_4b80
    );

    // --- Bezier state leaves. ------------------------------------------------------------------
    // Branches: none; each store overwrites a prefilled word (aligned) at its named offset,
    // each getter returns the prefilled word (f0 raw bits or sign-extended v0), with whole
    // pointer high halves and live v0 compared.

    pair!(
        old_bezier_man_base_v19_00394b88,
        new_bezier_man_base_v19_00394b88,
        ssx3_ee::s13::f_00394b88__generated,
        a_bezier_man_base_v19_00394b88,
        Out::V0
    );

    #[test]
    fn bezier_man_base_v19_00394b88_boundary() {
        fakes::boundary_mapped(
            old_bezier_man_base_v19_00394b88,
            new_bezier_man_base_v19_00394b88,
            16,
            &|c, seed| {
                c.pc = 0x0039_4b88;
                let mut r = prepare(c, seed, 0x0039_4b88);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.f[12] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_bezier_man_base_v20_00394b90,
        new_bezier_man_base_v20_00394b90,
        ssx3_ee::s13::f_00394b90__generated,
        a_bezier_man_base_v20_00394b90,
        Out::V0F0
    );

    #[test]
    fn bezier_man_base_v20_00394b90_boundary() {
        fakes::boundary_mapped(
            old_bezier_man_base_v20_00394b90,
            new_bezier_man_base_v20_00394b90,
            16,
            &|c, seed| {
                c.pc = 0x0039_4b90;
                let mut r = prepare(c, seed, 0x0039_4b90);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_set_lod_near_dist_00394bc0,
        new_ps2_bezier_man_set_lod_near_dist_00394bc0,
        ssx3_ee::s13::f_00394bc0__generated,
        a_ps2_bezier_man_set_lod_near_dist_00394bc0,
        Out::V0
    );

    #[test]
    fn ps2_bezier_man_set_lod_near_dist_00394bc0_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_set_lod_near_dist_00394bc0,
            new_ps2_bezier_man_set_lod_near_dist_00394bc0,
            16,
            &|c, seed| {
                c.pc = 0x0039_4bc0;
                let mut r = prepare(c, seed, 0x0039_4bc0);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.f[12] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_set_lod_far_dist_00394bc8,
        new_ps2_bezier_man_set_lod_far_dist_00394bc8,
        ssx3_ee::s13::f_00394bc8__generated,
        a_ps2_bezier_man_set_lod_far_dist_00394bc8,
        Out::V0
    );

    #[test]
    fn ps2_bezier_man_set_lod_far_dist_00394bc8_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_set_lod_far_dist_00394bc8,
            new_ps2_bezier_man_set_lod_far_dist_00394bc8,
            16,
            &|c, seed| {
                c.pc = 0x0039_4bc8;
                let mut r = prepare(c, seed, 0x0039_4bc8);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.f[12] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_get_lod_near_dist_00394bd0,
        new_ps2_bezier_man_get_lod_near_dist_00394bd0,
        ssx3_ee::s13::f_00394bd0__generated,
        a_ps2_bezier_man_get_lod_near_dist_00394bd0,
        Out::V0F0
    );

    #[test]
    fn ps2_bezier_man_get_lod_near_dist_00394bd0_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_get_lod_near_dist_00394bd0,
            new_ps2_bezier_man_get_lod_near_dist_00394bd0,
            16,
            &|c, seed| {
                c.pc = 0x0039_4bd0;
                let mut r = prepare(c, seed, 0x0039_4bd0);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_get_lod_far_dist_00394bd8,
        new_ps2_bezier_man_get_lod_far_dist_00394bd8,
        ssx3_ee::s13::f_00394bd8__generated,
        a_ps2_bezier_man_get_lod_far_dist_00394bd8,
        Out::V0F0
    );

    #[test]
    fn ps2_bezier_man_get_lod_far_dist_00394bd8_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_get_lod_far_dist_00394bd8,
            new_ps2_bezier_man_get_lod_far_dist_00394bd8,
            16,
            &|c, seed| {
                c.pc = 0x0039_4bd8;
                let mut r = prepare(c, seed, 0x0039_4bd8);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_v10_00394be0,
        new_ps2_bezier_man_v10_00394be0,
        ssx3_ee::s13::f_00394be0__generated,
        a_ps2_bezier_man_v10_00394be0,
        Out::V0
    );

    #[test]
    fn ps2_bezier_man_v10_00394be0_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_v10_00394be0,
            new_ps2_bezier_man_v10_00394be0,
            16,
            &|c, seed| {
                c.pc = 0x0039_4be0;
                let mut r = prepare(c, seed, 0x0039_4be0);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.g[A1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_v11_00394be8,
        new_ps2_bezier_man_v11_00394be8,
        ssx3_ee::s13::f_00394be8__generated,
        a_ps2_bezier_man_v11_00394be8,
        Out::V0
    );

    #[test]
    fn ps2_bezier_man_v11_00394be8_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_v11_00394be8,
            new_ps2_bezier_man_v11_00394be8,
            16,
            &|c, seed| {
                c.pc = 0x0039_4be8;
                let mut r = prepare(c, seed, 0x0039_4be8);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.g[A1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_v12_00394bf0,
        new_ps2_bezier_man_v12_00394bf0,
        ssx3_ee::s13::f_00394bf0__generated,
        a_ps2_bezier_man_v12_00394bf0,
        Out::V0
    );

    #[test]
    fn ps2_bezier_man_v12_00394bf0_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_v12_00394bf0,
            new_ps2_bezier_man_v12_00394bf0,
            16,
            &|c, seed| {
                c.pc = 0x0039_4bf0;
                let mut r = prepare(c, seed, 0x0039_4bf0);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.g[A1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_v13_00394bf8,
        new_ps2_bezier_man_v13_00394bf8,
        ssx3_ee::s13::f_00394bf8__generated,
        a_ps2_bezier_man_v13_00394bf8,
        Out::V0
    );

    #[test]
    fn ps2_bezier_man_v13_00394bf8_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_v13_00394bf8,
            new_ps2_bezier_man_v13_00394bf8,
            16,
            &|c, seed| {
                c.pc = 0x0039_4bf8;
                let mut r = prepare(c, seed, 0x0039_4bf8);
                fill(c, &mut r, OBJ, 0x400 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.g[A1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_v14_00394c00,
        new_ps2_bezier_man_v14_00394c00,
        ssx3_ee::s13::f_00394c00__generated,
        a_ps2_bezier_man_v14_00394c00,
        Out::V0
    );

    #[test]
    fn ps2_bezier_man_v14_00394c00_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_v14_00394c00,
            new_ps2_bezier_man_v14_00394c00,
            16,
            &|c, seed| {
                c.pc = 0x0039_4c00;
                let mut r = prepare(c, seed, 0x0039_4c00);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let at = OBJ + BEZIER_FIELD_344;
                let v = if seed % 2 == 0 {
                    r.next_u32() | 0x8000_0000
                } else {
                    r.next_u32()
                };
                c.bus.write32(at, v);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_v15_00394c08,
        new_ps2_bezier_man_v15_00394c08,
        ssx3_ee::s13::f_00394c08__generated,
        a_ps2_bezier_man_v15_00394c08,
        Out::V0
    );

    #[test]
    fn ps2_bezier_man_v15_00394c08_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_v15_00394c08,
            new_ps2_bezier_man_v15_00394c08,
            16,
            &|c, seed| {
                c.pc = 0x0039_4c08;
                let mut r = prepare(c, seed, 0x0039_4c08);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let at = OBJ + BEZIER_FIELD_34C;
                let v = if seed % 2 == 0 {
                    r.next_u32() | 0x8000_0000
                } else {
                    r.next_u32()
                };
                c.bus.write32(at, v);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_bezier_man_v16_00394c10,
        new_ps2_bezier_man_v16_00394c10,
        ssx3_ee::s13::f_00394c10__generated,
        a_ps2_bezier_man_v16_00394c10,
        Out::V0
    );

    #[test]
    fn ps2_bezier_man_v16_00394c10_boundary() {
        fakes::boundary_mapped(
            old_ps2_bezier_man_v16_00394c10,
            new_ps2_bezier_man_v16_00394c10,
            16,
            &|c, seed| {
                c.pc = 0x0039_4c10;
                let mut r = prepare(c, seed, 0x0039_4c10);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let at = OBJ + BEZIER_FIELD_350;
                let v = if seed % 2 == 0 {
                    r.next_u32() | 0x8000_0000
                } else {
                    r.next_u32()
                };
                c.bus.write32(at, v);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VfxTube_Render / PathArrow_* / DetailSystem_v05. --------------------------------------

    leaf_boundary!(
        old_vfx_tube_render_003968c8,
        new_vfx_tube_render_003968c8,
        vfx_tube_render_003968c8_boundary,
        ssx3_ee::s13::f_003968c8__generated,
        a_vfx_tube_render_003968c8,
        0x0039_68c8
    );

    leaf_boundary!(
        old_path_arrow_update_00396918,
        new_path_arrow_update_00396918,
        path_arrow_update_00396918_boundary,
        ssx3_ee::s13::f_00396918__generated,
        a_path_arrow_update_00396918,
        0x0039_6918
    );

    leaf_boundary!(
        old_path_arrow_render_00396920,
        new_path_arrow_render_00396920,
        path_arrow_render_00396920_boundary,
        ssx3_ee::s13::f_00396920__generated,
        a_path_arrow_render_00396920,
        0x0039_6920
    );

    leaf_boundary!(
        old_detail_system_v05_00396958,
        new_detail_system_v05_00396958,
        detail_system_v05_00396958_boundary,
        ssx3_ee::s13::f_00396958__generated,
        a_detail_system_v05_00396958,
        0x0039_6958
    );

    // --- PS2GraphicsMan_EmitLightingPacket. ----------------------------------------------------
    // Branches: straight-line packet build; the render-state mode word and `+0xc` list link are
    // prefilled random, the ten source quads at gm+0x6bb0 and destination/header/tail at the
    // uncached list pointer are all compared, and the live v0 end tag is checked through
    // RESULT. Event delivery at loop back edges is not scheduled.

    const EMIT_GM: u32 = OBJ;
    const EMIT_RS: u32 = OBJ + 0x7000;
    const EMIT_LIST: u32 = FIX + 0x20000;

    pair!(
        old_ps2_graphics_man_emit_lighting_packet,
        new_ps2_graphics_man_emit_lighting_packet,
        ssx3_ee::s13::f_00396b40__generated,
        a_ps2_graphics_man_emit_lighting_packet,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_emit_lighting_packet_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_emit_lighting_packet,
            new_ps2_graphics_man_emit_lighting_packet,
            16,
            &|c, seed| {
                c.pc = 0x0039_6b40;
                let mut r = prepare(c, seed, 0x0039_6b40);
                fill(c, &mut r, EMIT_GM, 0x6cc0 / 4);
                fill(c, &mut r, EMIT_RS, 0x20 / 4);
                fill(c, &mut r, EMIT_LIST, 0x100 / 4);
                c.bus.write32(EMIT_GM + GM_RENDER_STATE, EMIT_RS);
                c.bus.write32(EMIT_GM + GM_LIGHTING_LIST, EMIT_LIST);
                c.g[A0][0] = ptr_full(&mut r, seed, EMIT_GM);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
