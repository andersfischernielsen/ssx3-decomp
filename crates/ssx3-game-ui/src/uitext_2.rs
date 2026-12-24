//! `uitext_2` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uitext-2`): the scroll widget's load, refresh, reset-string and remove-line
//! routines.
//!
//! `cUITextScroll_Render` (0x003a1588): the measured rectangle of each line and the aligned
//! draw position are Rust values (the owned `Font_MeasureTextW` core and the pure
//! `UIObject_ApplyAlignment` of `uitext`), not stack words a callee fills; `Font_DrawTextW`,
//! `cUITextScroll_GetFont`, the v-table refresh and `cUIScroll_SetRange` stay calls by address.
//!
//! Floats: `cUITextScroll_Load` scales the four colour bytes by the GP-relative constant at
//! `gp-0x24f4` on [`FpuF32`] in the old `mul.s` order, one product per component; the colour
//! words are stored at `+0x78..+0x87` in r, g, b, a order. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated bodies'. Not reproduced on purpose:
//! cycle charges, guest stack frames and saved registers, stale argument lanes for callees that
//! ignore them, and the conditional live `v0` of `cUITextScroll_RefreshText` (preserved in the
//! adapter from the path's own value). Kernel services: none.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

use crate::uitext::{
    R_COLOR, R_FONT_COLOR, R_FONT_CUR, R_FONT_SCALE_X, R_FONT_SHADOW_OFS, R_SCALE_X, R_SCALE_Y,
    R_X, R_Y, align_value, bit, call_refresh_slot, copy16, draw_text, font_measure_value,
    set_draw_layer, set_font_shadow,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_OBJECT_LOAD: u32 = 0x0039_fe00;
const UI_TEXT_SCROLL_CLEAR_LINES: u32 = 0x003a_18c0;
const UI_TEXT_SCROLL_SET_TEXT_ID: u32 = 0x003a_1f18;
const UI_TEXT_SCROLL_REPLACE_WIDE_STRING: u32 = 0x003a_1cf0;
const UI_TEXT_SCROLL_SET_STRING: u32 = 0x003a_19f8;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEMCPY: u32 = 0x0041_605c;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const UI_TEXT_SCROLL_GET_FONT: u32 = 0x003a_12d0;
const UI_SCROLL_SET_RANGE: u32 = 0x0039_da20;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cUITextScroll` fields.
const SCROLL_VTABLE: u32 = 0x08;
const SCROLL_ENGINE: u32 = 0x5c;
const SCROLL_FLAGS: u32 = 0x74;
const SCROLL_COLOR: u32 = 0x78;
const SCROLL_LINES: u32 = 0xbc;
const SCROLL_TEXT_ID: u32 = 0xc0;
const SCROLL_COUNT: u32 = 0xc8;

/// `tUITextScroll` data record fields.
const DATA_MODE: u32 = 0x20;
const DATA_VIS: u32 = 0x21;
const DATA_TEXT_ID: u32 = 0x24;
const DATA_R: u32 = 0x28;
const DATA_G: u32 = 0x29;
const DATA_B: u32 = 0x2a;
const DATA_A: u32 = 0x2b;

/// Vtable slots: load hook slot 23, scroll widget v05 and v24, and the text object's v04
/// (vtable pointer at `text + 4`).
const SCROLL_VT_SLOT_23: u32 = 0xb8;
const SCROLL_VT_SLOT_V05: u32 = 0x28;
const SCROLL_VT_SLOT_V24: u32 = 0xc0;
const TEXT_OBJECT_VTABLE: u32 = 0x04;
const TEXT_SLOT_V04: u32 = 0x20;

/// Owner chain: engine table (`+0xd0`), its owner (`+0x10`), the owner's text object (`+0x10`).
const ENGINE_TABLE: u32 = 0xd0;
const TABLE_OWNER: u32 = 0x10;
const OWNER_TEXT: u32 = 0x10;

/// Colour scale constant: `gp - 0x24f4`.
const GP_COLOR_SCALE: u32 = 0x24f4;

/// Line-array allocator tag `D_004940A8` and flags `0x100`.
const LINE_ALLOC_TAG: u64 = 0x0049_40a8;
const ALLOC_FLAGS: u64 = 0x100;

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

// --- cUITextScroll_Load (0x3a11b8). ------------------------------------------------------------

/// `void cUITextScroll_Load(cUITextScroll* self, tUITextScroll* data)` (0x3a11b8): load the base
/// object with both whole incoming pointers, replace the font/shadow bits 1..2 of the state
/// word at `+0x74` from `data->mode & 3`, call vtable slot 23 with `(self + delta,
/// data->vis & 1)`, clear and set the text id when `data->textId` is non-zero, and when bit 3
/// of the reloaded state word is set copy the four scaled colour bytes `r,g,b,a` to
/// `self+0x78..+0x87`. Returns the live `v0`: the shadow-bit test result (0) when the copy is
/// skipped, or the packed scaled `g`/`r` words the old colour copy leaves in `v0`.
pub fn c_ui_text_scroll_load(c: &mut Cpu, this_full: u64, data_full: u64) -> R<u64> {
    let this = this_full as u32;
    let data = data_full as u32;
    call_full(c, UI_OBJECT_LOAD, [this_full, data_full, 0, 0, 0, 0, 0, 0])?;
    let mode = c.lbu(data.wrapping_add(DATA_MODE)) as u32;
    let old_flags = rd32(c, this.wrapping_add(SCROLL_FLAGS));
    let vt = rd32(c, this.wrapping_add(SCROLL_VTABLE));
    let flags = (old_flags & !0x6) | ((mode & 3) << 1);
    c.sw(this.wrapping_add(SCROLL_FLAGS), flags as u64);
    let delta = c.lh(vt.wrapping_add(SCROLL_VT_SLOT_23)) as u32;
    let hook = rd32(c, vt.wrapping_add(SCROLL_VT_SLOT_23 + 4));
    let vis = c.lbu(data.wrapping_add(DATA_VIS)) & 1;
    let adjusted = sx(this.wrapping_add(delta));
    call_full(c, hook, [adjusted, vis, 0, 0, 0, 0, 0, 0])?;
    let mut v0 = c.lw(data.wrapping_add(DATA_TEXT_ID));
    if v0 == 0 {
        v0 = c.lw(this.wrapping_add(SCROLL_FLAGS));
    } else {
        call_full(
            c,
            UI_TEXT_SCROLL_CLEAR_LINES,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let id = c.lw(data.wrapping_add(DATA_TEXT_ID));
        call_full(
            c,
            UI_TEXT_SCROLL_SET_TEXT_ID,
            [this_full, id, 0, 0, 0, 0, 0, 0],
        )?;
        v0 = c.lw(this.wrapping_add(SCROLL_FLAGS));
    }
    if ((v0 as u32) >> 3) & 1 != 0 {
        let r = FpuF32::from_i32(c.lbu(data.wrapping_add(DATA_R)) as i32);
        let g = FpuF32::from_i32(c.lbu(data.wrapping_add(DATA_G)) as i32);
        let b = FpuF32::from_i32(c.lbu(data.wrapping_add(DATA_B)) as i32);
        let a = FpuF32::from_i32(c.lbu(data.wrapping_add(DATA_A)) as i32);
        let gp = c.g[GP][0] as u32;
        let scale = FpuF32(rd32(c, gp.wrapping_sub(GP_COLOR_SCALE)));
        let color = [r * scale, g * scale, b * scale, a * scale];
        for (i, v) in color.iter().enumerate() {
            c.sw(this.wrapping_add(SCROLL_COLOR + 4 * i as u32), v.0 as u64);
        }
        // The old body copies the first colour pair through `ldl/ldr` into register 2,
        // leaving the packed `g` (high) and `r` (low) words in `v0`.
        return Ok(((color[1].0 as u64) << 32) | color[0].0 as u64);
    }
    Ok(0)
}

// --- cUITextScroll_RefreshText (0x3a1360). -----------------------------------------------------

/// `void cUITextScroll_RefreshText(cUITextScroll* self)` (0x3a1360): when the text id at
/// `+0xc0` is non-zero, resolve `self+0x5c -> +0xd0 -> +0x10 -> +0x10` to the text object, call
/// its v04 (`vt+0x20`/`0x24`, `this+delta`, id), replace the wide string when the result is
/// non-zero (whole 64-bit value), then reload `self+8` and call v05 (`vt+0x28`/`0x2c`,
/// `this+delta`, 1). Returns `None` on the id-zero early exit (the old body leaves the incoming
/// `v0`), or the path's live `v0` (the engine pointer, or the relayout result).
pub fn ui_text_scroll_refresh_text(c: &mut Cpu, this_full: u64) -> R<Option<u64>> {
    let this = this_full as u32;
    let id = c.lw(this.wrapping_add(SCROLL_TEXT_ID));
    if id == 0 {
        return Ok(None);
    }
    let engine = c.lw(this.wrapping_add(SCROLL_ENGINE));
    let table = c.lw((engine as u32).wrapping_add(ENGINE_TABLE));
    let owner = c.lw((table as u32).wrapping_add(TABLE_OWNER));
    let text_obj = c.lw((owner as u32).wrapping_add(OWNER_TEXT));
    if text_obj == 0 {
        return Ok(Some(engine));
    }
    let text = text_obj as u32;
    let text_vt = c.lw(text.wrapping_add(TEXT_OBJECT_VTABLE)) as u32;
    let delta = c.lh(text_vt.wrapping_add(TEXT_SLOT_V04)) as u32;
    let target = rd32(c, text_vt.wrapping_add(TEXT_SLOT_V04 + 4));
    let adjusted = sx(text.wrapping_add(delta));
    let wide = call_full(c, target, [adjusted, id, 0, 0, 0, 0, 0, 0])?;
    if wide != 0 {
        call_full(
            c,
            UI_TEXT_SCROLL_REPLACE_WIDE_STRING,
            [this_full, wide, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let self_vt = c.lw(this.wrapping_add(SCROLL_VTABLE)) as u32;
    let delta2 = c.lh(self_vt.wrapping_add(SCROLL_VT_SLOT_V05)) as u32;
    let target2 = rd32(c, self_vt.wrapping_add(SCROLL_VT_SLOT_V05 + 4));
    let adjusted2 = sx(this.wrapping_add(delta2));
    let relayout = call_full(c, target2, [adjusted2, 1, 0, 0, 0, 0, 0, 0])?;
    Ok(Some(relayout))
}

// --- cUITextScroll_Render (0x003a1588). --------------------------------------------------------

/// `cUITextScroll` fields read by the renderer.
const SCROLL_FLAGS14: u32 = 0x14;
const SCROLL_BAR: u32 = 0xb8;
const SCROLL_CURSOR: u32 = 0xc4;
const SCROLL_TOP: u32 = 0xc6;
const SCROLL_HEIGHT: u32 = 0x64;
const SCROLL_SELECTED_COLOR: u32 = 0xa8;
const SCROLL_LINE_OFFSET_Y: u32 = 0xcc;
/// `sFont` fields.
const FONT_HEIGHT: u32 = 0x14;
const FONT_SCALE_Y: u32 = 0x34;

/// Loop head of the line loop (event resume point).
const RENDER_LINE_HEAD: u32 = 0x003a_1748;

/// `void cUITextScroll_Render(cUITextScroll* self, float x, float y)` (0x003a1588): rebuild the
/// text when it is not built (v-table slot `vt+0x80`), look up the font (`cUITextScroll_GetFont`;
/// none ends the call), set its scale, shadow (the shadow colour with the text colour's red and
/// a `(2, 2)` offset when bit 3 of the flags is set, else none) and the draw layer, then draw
/// the visible lines from `top`: `rows = (box height / (scale_y * font height * font scale_y +
/// 3))` truncated to a signed byte, each line in the normal colour or, for the cursor line with
/// bit 0 of the flags, the selection colour, measured, aligned at the pen and printed, with the
/// pen moving down by one row. Finally the attached scroll bar gets `SetRange(top, rows, count)`.
pub fn c_ui_text_scroll_render(c: &mut Cpu, this_full: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let this = this_full as u32;
    if !bit(rd32(c, this.wrapping_add(SCROLL_FLAGS14)), 2) {
        call_refresh_slot(c, this)?;
    }
    let font_full = call_full(c, UI_TEXT_SCROLL_GET_FONT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if font_full == 0 {
        return Ok(());
    }
    let font = font_full as u32;

    // Font scale.
    let scale_x = Addr(this.wrapping_add(R_SCALE_X)).read_fpu(c);
    let scale_y = Addr(this.wrapping_add(R_SCALE_Y)).read_fpu(c);
    let font_scale_x = Addr(font.wrapping_add(R_FONT_SCALE_X)).read_fpu(c);
    let font_scale_y = Addr(font.wrapping_add(R_FONT_SCALE_X + 4)).read_fpu(c);
    Addr(font.wrapping_add(R_FONT_CUR)).write_fpu(c, font_scale_x * scale_x);
    Addr(font.wrapping_add(R_FONT_CUR + 4)).write_fpu(c, font_scale_y * scale_y);

    // Shadow: the shadow colour with the text's red and a (2, 2) offset, or none.
    if !bit(rd32(c, this.wrapping_add(SCROLL_FLAGS)), 3) {
        Addr(font.wrapping_add(R_FONT_SHADOW_OFS)).write_u64_unaligned(c, 0);
    } else {
        set_font_shadow(c, this, font, 0x4000_0000_4000_0000);
    }

    // The draw layer, the start position and the number of rows.
    set_draw_layer(c, this);
    let mut pen = [
        Addr(this.wrapping_add(R_X)).read_fpu(c) + x,
        Addr(this.wrapping_add(R_Y)).read_fpu(c) + y,
    ];
    let box_scale = Addr(this.wrapping_add(R_SCALE_Y)).read_fpu(c);
    let box_height = Addr(this.wrapping_add(SCROLL_HEIGHT)).read_fpu(c);
    let height = FpuF32::from_i32(rd32(c, font.wrapping_add(FONT_HEIGHT)) as i32);
    let font_line = Addr(font.wrapping_add(FONT_SCALE_Y)).read_fpu(c);
    let row = box_scale * (height * font_line) + FpuF32(0x4040_0000);
    let rows = box_height.div(row).to_i32() as u8 as i8 as i64;

    let mut drawn: i64 = 0;
    if rows > 0 {
        loop {
            let top = c.lhu(this.wrapping_add(SCROLL_TOP)) as u32;
            let count = c.lhu(this.wrapping_add(SCROLL_COUNT));
            let index = top.wrapping_add(drawn as u32);
            if ((index & 0xffff) as u64) >= count {
                break;
            }
            let font_color = font.wrapping_add(R_FONT_COLOR);
            let cursor = c.lhu(this.wrapping_add(SCROLL_CURSOR));
            if bit(rd32(c, this.wrapping_add(SCROLL_FLAGS)), 0) && (index & 0xffff) as u64 == cursor
            {
                copy16(c, this.wrapping_add(SCROLL_SELECTED_COLOR), font_color);
            } else {
                copy16(c, this.wrapping_add(R_COLOR), font_color);
            }
            let top = c.lhu(this.wrapping_add(SCROLL_TOP)) as u32;
            let lines = rd32(c, this.wrapping_add(SCROLL_LINES));
            let line = rd32(
                c,
                lines.wrapping_add(top.wrapping_add(drawn as u32).wrapping_shl(2)),
            );
            drawn += 1;

            let scale_x = Addr(this.wrapping_add(R_SCALE_X)).read_fpu(c);
            let scale_y = Addr(this.wrapping_add(R_SCALE_Y)).read_fpu(c);
            let rect = font_measure_value(c, font, line, false, scale_x, scale_y);
            let height = FpuF32::from_i32(rd32(c, font.wrapping_add(FONT_HEIGHT)) as i32);
            let font_line = Addr(font.wrapping_add(FONT_SCALE_Y)).read_fpu(c);
            let box_scale = Addr(this.wrapping_add(R_SCALE_Y)).read_fpu(c);
            let size = [rect.x1, box_scale * (height * font_line)];
            let at = align_value(rd32(c, this.wrapping_add(SCROLL_FLAGS14)), pen, size);
            let offset = Addr(this.wrapping_add(SCROLL_LINE_OFFSET_Y)).read_fpu(c);
            pen[1] = pen[1] + row;
            draw_text(c, font_full, sx(line), [at[0], at[1] + offset])?;
            if !(drawn < rows) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, RENDER_LINE_HEAD);
            }
        }
    }

    // The attached scroll bar.
    let bar = c.lw(this.wrapping_add(SCROLL_BAR));
    if bar != 0 {
        let top = c.lhu(this.wrapping_add(SCROLL_TOP));
        let count = c.lhu(this.wrapping_add(SCROLL_COUNT));
        call_full(
            c,
            UI_SCROLL_SET_RANGE,
            [bar, top, rows as u64, count, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- cUITextScroll_ResetString (0x3a1c80). -----------------------------------------------------

/// `void cUITextScroll_ResetString(cUITextScroll* self, char* str)` (0x3a1c80): clear the
/// lines, read the vtable at `+8`, zero the text id at `+0xc0`, call v05 (`vt+0x28`/`0x2c`,
/// `this+delta`, 1), reload the vtable and call v24 (`vt+0xc0`/`0xc4`, `this+delta`, 0), then
/// set the string with both whole incoming pointers. Returns the last callee's whole `v0`.
pub fn ui_text_scroll_set_ascii_string(c: &mut Cpu, this_full: u64, str_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        UI_TEXT_SCROLL_CLEAR_LINES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let vt = rd32(c, this.wrapping_add(SCROLL_VTABLE));
    c.sw(this.wrapping_add(SCROLL_TEXT_ID), 0);
    let delta = c.lh(vt.wrapping_add(SCROLL_VT_SLOT_V05)) as u32;
    let target = rd32(c, vt.wrapping_add(SCROLL_VT_SLOT_V05 + 4));
    let adjusted = sx(this.wrapping_add(delta));
    call_full(c, target, [adjusted, 1, 0, 0, 0, 0, 0, 0])?;
    let vt2 = rd32(c, this.wrapping_add(SCROLL_VTABLE));
    let delta2 = c.lh(vt2.wrapping_add(SCROLL_VT_SLOT_V24)) as u32;
    let target2 = rd32(c, vt2.wrapping_add(SCROLL_VT_SLOT_V24 + 4));
    let adjusted2 = sx(this.wrapping_add(delta2));
    call_full(c, target2, [adjusted2, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        UI_TEXT_SCROLL_SET_STRING,
        [this_full, str_full, 0, 0, 0, 0, 0, 0],
    )
}

// --- cUITextScroll_RemoveLine (0x3a1f90). ------------------------------------------------------

/// `void cUITextScroll_RemoveLine(cUITextScroll* self, int idx)` (0x3a1f90): when the line
/// array at `+0xbc` is set and the whole 64-bit signed `idx` is below the 16-bit count at
/// `+0xc8`, allocate `(count-1)*4` bytes through `operator_new_named`, copy the prefix
/// `idx*4` bytes when `idx > 0`, copy the tail `(count-idx-1)*4` bytes from `lines + idx*4 + 4`
/// to `arr + idx*4` when `idx < count-1` (reloading the count), free the old array when still
/// non-null, store the new array, decrement the count and return the sign-extended new count.
/// The early exits return zero; the live `v0` of the proceeding path is the new count.
pub fn ui_text_scroll_remove_line(c: &mut Cpu, this: u32, index: u64) -> R<u64> {
    let lines = rd32(c, this.wrapping_add(SCROLL_LINES));
    if lines == 0 {
        return Ok(0);
    }
    let count = c.lhu(this.wrapping_add(SCROLL_COUNT));
    let idx = index as i64;
    if idx >= count as i64 {
        return Ok(0);
    }
    let size = sx((count as u32).wrapping_sub(1).wrapping_shl(2));
    let arr = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, LINE_ALLOC_TAG, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    if idx > 0 {
        let old_lines = c.lw(this.wrapping_add(SCROLL_LINES));
        let len = sx((index as u32).wrapping_shl(2));
        call_full(c, MEMCPY, [arr, old_lines, len, 0, 0, 0, 0, 0])?;
    }
    let count2 = c.lhu(this.wrapping_add(SCROLL_COUNT));
    let tail_bound = sx((count2 as u32).wrapping_sub(1)) as i64;
    if idx < tail_bound {
        let offset = (index as u32).wrapping_shl(2);
        let old_lines = c.lw(this.wrapping_add(SCROLL_LINES));
        let delta = (count2 as u32).wrapping_sub(index as u32).wrapping_sub(1);
        let dst = sx(offset.wrapping_add(arr as u32));
        let src = sx(offset.wrapping_add(old_lines as u32).wrapping_add(4));
        let len = sx(delta.wrapping_shl(2));
        call_full(c, MEMCPY, [dst, src, len, 0, 0, 0, 0, 0])?;
    }
    let old_lines_now = c.lw(this.wrapping_add(SCROLL_LINES));
    let count_now = if old_lines_now == 0 {
        c.lhu(this.wrapping_add(SCROLL_COUNT))
    } else {
        call_full(c, EA_MEM_FREE, [old_lines_now, 0, 0, 0, 0, 0, 0, 0])?;
        c.lhu(this.wrapping_add(SCROLL_COUNT))
    };
    c.sw(this.wrapping_add(SCROLL_LINES), arr);
    let new_count = sx((count_now as u32).wrapping_sub(1));
    c.sh(this.wrapping_add(SCROLL_COUNT), new_count);
    Ok(new_count)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_ui_text_scroll_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_text_scroll_render(c, arg64(c, 0), farg(c, 0), farg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_ui_text_scroll_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_text_scroll_load(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_text_scroll_refresh_text(c: &mut Cpu) {
    let ra = c.g[RA][0];
    match ui_text_scroll_refresh_text(c, arg64(c, 0)) {
        Ok(Some(v)) => {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        Ok(None) => {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        Err(_) => {}
    }
}

fn a_ui_text_scroll_set_ascii_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_scroll_set_ascii_string(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_text_scroll_remove_line(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_scroll_remove_line(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_11b8, a_c_ui_text_scroll_load, "cUITextScroll_Load"),
    (
        0x003a_1360,
        a_ui_text_scroll_refresh_text,
        "cUITextScroll_RefreshText",
    ),
    (
        0x003a_1588,
        a_c_ui_text_scroll_render,
        "cUITextScroll_Render",
    ),
    (
        0x003a_1c80,
        a_ui_text_scroll_set_ascii_string,
        "cUITextScroll_ResetString",
    ),
    (
        0x003a_1f90,
        a_ui_text_scroll_remove_line,
        "cUITextScroll_RemoveLine",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uitext_2`).
    const GATE: u32 = DATA + 0x40d0;
    const MAGIC: u32 = 0x5e28_0010;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const THIS: u32 = FIX + 0x1000;
    const DATA_OBJ: u32 = FIX + 0x2000;
    const AUX_VT: u32 = FIX + 0x3000;
    const ENGINE: u32 = FIX + 0x4000;
    const TABLE: u32 = FIX + 0x4100;
    const OWNER: u32 = FIX + 0x4200;
    const TEXT_OBJ: u32 = FIX + 0x4300;
    const TEXT_VT: u32 = FIX + 0x4400;
    const SELF_VT: u32 = FIX + 0x4500;
    const STRING: u32 = FIX + 0x5000;
    const LINES_ARR: u32 = FIX + 0x6000;

    // `CFG` words for the gated fake callees.
    const CFG_GETSTRING_RET: u32 = 0x00;
    const CFG_RELAYOUT_RET: u32 = 0x08;
    const CFG_SETSTRING_RET: u32 = 0x10;
    const CFG_ALLOC_RET: u32 = 0x18;
    const CFG_MEMCPY_RET: u32 = 0x20;
    const CFG_FREE_RET: u32 = 0x28;
    const CFG_ALLOC_MUT_ADDR: u32 = 0x30;
    const CFG_ALLOC_MUT_VAL: u32 = 0x34;
    const CFG_MEMCPY_MUT_ADDR: u32 = 0x38;
    const CFG_MEMCPY_MUT_VAL: u32 = 0x3c;

    const FAKE_SLOT_A: u32 = fakes::FAKE;
    const FAKE_SLOT_B: u32 = fakes::FAKE + 0x10;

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

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        c.bus.write16(vt.wrapping_add(off), delta as u16);
        c.bus.write32(vt.wrapping_add(off + 4), target);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_ui_object_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_load),
                ssx3_ee::s13::f_0039fe00__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_clear_lines(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_clear_lines),
                ssx3_ee::s13::f_003a18c0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_text_id(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_text_id),
                ssx3_ee::s13::f_003a1f18__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_replace_wide(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_replace_wide),
                ssx3_ee::s13::f_003a1cf0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_string),
                ssx3_ee::s13::f_003a19f8__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SETSTRING_RET);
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
        let at = c.bus.read32(CFG + CFG_ALLOC_MUT_ADDR);
        if at != 0 {
            let v = c.bus.read32(CFG + CFG_ALLOC_MUT_VAL);
            c.bus.write32(at, v);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        let at = c.bus.read32(CFG + CFG_MEMCPY_MUT_ADDR);
        if at != 0 {
            let v = c.bus.read32(CFG + CFG_MEMCPY_MUT_VAL);
            c.bus.write32(at, v);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_MEMCPY_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s10::f_00317e98__generated);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_FREE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FE00),
            fake_ui_object_load,
            prev_cell(fake_ui_object_load),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A18C0),
            fake_clear_lines,
            prev_cell(fake_clear_lines),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A1F18),
            fake_set_text_id,
            prev_cell(fake_set_text_id),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A1CF0),
            fake_replace_wide,
            prev_cell(fake_replace_wide),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A19F8),
            fake_set_string,
            prev_cell(fake_set_string),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_operator_new,
            prev_cell(fake_operator_new),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
            fake_memcpy,
            prev_cell(fake_memcpy),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
            fake_free,
            prev_cell(fake_free),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x200 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..(0x40 / 8) {
            put64(c, RESULT + 8 * i, 0);
        }
        arm(c);
        r
    }

    /// Custom miss hook for the refresh fixture: the text object's v04 slot answers the
    /// configured whole 64-bit string pointer (zero or non-zero, including high-word-only
    /// values), and the self relayout slot answers the configured whole 64-bit result.
    fn refresh_miss(c: &mut Cpu, target: u32) {
        if target == FAKE_SLOT_A {
            let ra = c.g[RA][0] as u32;
            fakes::fake(c, target, ra);
            c.g[V0][0] = c.bus.read64(CFG + CFG_GETSTRING_RET);
        } else if target == FAKE_SLOT_B {
            let ra = c.g[RA][0] as u32;
            fakes::fake(c, target, ra);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RELAYOUT_RET);
        } else {
            fakes::fake_call(c, target);
        }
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

    // --- cUITextScroll_Load. -------------------------------------------------------------------
    // Branches: data->mode & 3 all four values with high bits ignored; state flags mask clearing
    // bits 1..2 while keeping bit 3 and others; vis & 1 zero/one (high bits ignored); textId zero
    // (one early path) and non-zero including negative sign bit (ClearLines + SetTextId, id
    // forwarding); shadow bit clear (state word returned) and set (four scaled colour bytes
    // stored from bytes 0/255/128/1 and random values); signed vtable slot deltas including 0,
    // +/-4, 0x7ffc, i16::MIN; whole incoming self/data lanes forwarded. Unreached: none.

    #[test]
    fn c_ui_text_scroll_load_boundary() {
        const ENTRY: u32 = 0x003a_11b8;
        pair!(
            old_load,
            new_load,
            ssx3_ee::s13::f_003a11b8__generated,
            a_c_ui_text_scroll_load
        );
        fakes::boundary(old_load, new_load, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, THIS, 0x100 / 4);
            fill(c, &mut r, DATA_OBJ, 0x40 / 4);
            fill(c, &mut r, AUX_VT, 0x100 / 4);
            let flags0 = if seed % 5 < 2 {
                r.next_u32() & !(1 << 3)
            } else {
                r.next_u32() | (1 << 3)
            };
            put32(c, THIS + SCROLL_FLAGS, flags0);
            put32(c, THIS + SCROLL_VTABLE, AUX_VT);
            let delta = delta_for(seed / 3 + 1, &mut r);
            set_slot(c, AUX_VT, SCROLL_VT_SLOT_23, delta, FAKE_SLOT_A);
            let mode_byte = match seed % 4 {
                0 => (r.next_u32() & 0xfc) as u8,
                1 => ((r.next_u32() & 0xfc) | 1) as u8,
                2 => ((r.next_u32() & 0xfc) | 2) as u8,
                _ => ((r.next_u32() & 0xfc) | 3) as u8,
            };
            c.bus.write8(DATA_OBJ + DATA_MODE, mode_byte);
            let vis_byte = match seed % 4 {
                0 => 0u8,
                1 => 1,
                2 => (r.next_u32() as u8) & !1,
                _ => (r.next_u32() as u8) | 1,
            };
            c.bus.write8(DATA_OBJ + DATA_VIS, vis_byte);
            let text_id = match seed % 5 {
                0 => 0,
                1 => 0x8000_0000u32 | 1,
                2 => 1,
                3 => r.next_u32() | 1,
                _ => r.next_u32() | 0x8000_0000,
            };
            put32(c, DATA_OBJ + DATA_TEXT_ID, text_id);
            for off in [DATA_R, DATA_G, DATA_B, DATA_A] {
                c.bus.write8(DATA_OBJ + off, r.next_u32() as u8);
            }
            if seed % 7 == 0 {
                for (off, v) in [(DATA_R, 0u8), (DATA_G, 255), (DATA_B, 128), (DATA_A, 1)] {
                    c.bus.write8(DATA_OBJ + off, v);
                }
            }
            put32(
                c,
                GAME_GP.wrapping_sub(GP_COLOR_SCALE),
                if seed % 2 == 0 {
                    0x3b80_8081
                } else {
                    0x3f80_0000
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | DATA_OBJ as u64;
        });
    }

    // --- cUITextScroll_RefreshText. ------------------------------------------------------------
    // Branches: text id zero (early exit leaving incoming v0) and non-zero including a negative
    // sign bit; owner chain with text object null (engine pointer returned) and present; v04
    // result zero (replace skipped) and non-zero including high-word-only values (ReplaceWide
    // String called with the whole result); relayout slot delta signed variants and whole 64-bit
    // result returned; whole incoming self lane forwarded to ReplaceWideString. Unreached: none.

    #[test]
    fn c_ui_text_scroll_refresh_text_boundary() {
        const ENTRY: u32 = 0x003a_1360;
        pair!(
            old_refresh,
            new_refresh,
            ssx3_ee::s13::f_003a1360__generated,
            a_ui_text_scroll_refresh_text
        );
        fakes::boundary(old_refresh, new_refresh, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            c.hooks.miss = refresh_miss;
            fill(c, &mut r, THIS, 0x100 / 4);
            fill(c, &mut r, ENGINE, 0x40 / 4);
            fill(c, &mut r, TABLE, 0x40 / 4);
            fill(c, &mut r, OWNER, 0x40 / 4);
            fill(c, &mut r, TEXT_OBJ, 0x40 / 4);
            fill(c, &mut r, TEXT_VT, 0x40 / 4);
            fill(c, &mut r, SELF_VT, 0x40 / 4);
            let id = if seed % 5 == 0 {
                0
            } else if seed % 5 == 1 {
                0x8000_0000u32 | (r.next_u32() | 1)
            } else {
                r.next_u32() | 1
            };
            put32(c, THIS + SCROLL_TEXT_ID, id);
            put32(c, THIS + SCROLL_ENGINE, ENGINE);
            put32(c, THIS + SCROLL_VTABLE, SELF_VT);
            put32(c, ENGINE + ENGINE_TABLE, TABLE);
            put32(c, TABLE + TABLE_OWNER, OWNER);
            let has_text = seed % 7 != 0;
            put32(c, OWNER + OWNER_TEXT, if has_text { TEXT_OBJ } else { 0 });
            put32(c, TEXT_OBJ + TEXT_OBJECT_VTABLE, TEXT_VT);
            let d1 = delta_for(seed / 2 + 1, &mut r);
            set_slot(c, TEXT_VT, TEXT_SLOT_V04, d1, FAKE_SLOT_A);
            let get_ret = match seed % 8 {
                0 => 0u64,
                1 => 0x0000_0001_0000_0000,
                2 => 0xffff_ffff_0000_0000 | 0x1000,
                3 => 0xdead_beef_0000_0000,
                _ => high_bits(&mut r, seed) | (FIX + 0x7000) as u64,
            };
            put64(c, CFG + CFG_GETSTRING_RET, get_ret);
            let d2 = delta_for(seed / 3 + 2, &mut r);
            set_slot(c, SELF_VT, SCROLL_VT_SLOT_V05, d2, FAKE_SLOT_B);
            put64(c, CFG + CFG_RELAYOUT_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
        });
    }

    // --- cUITextScroll_ResetString. ------------------------------------------------------------
    // Branches: straight line, v05 called with enable 1 and v24 with enable 0 after the vtable is
    // reloaded; signed deltas for both slots; both whole incoming self and string lanes forwarded
    // to ClearLines/SetString; the last callee's whole 64-bit v0 returned. Unreached: none.

    #[test]
    fn ui_text_scroll_set_ascii_string_boundary() {
        const ENTRY: u32 = 0x003a_1c80;
        pair!(
            old_reset,
            new_reset,
            ssx3_ee::s13::f_003a1c80__generated,
            a_ui_text_scroll_set_ascii_string
        );
        fakes::boundary(old_reset, new_reset, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, THIS, 0x100 / 4);
            fill(c, &mut r, AUX_VT, 0x100 / 4);
            fill(c, &mut r, STRING, 0x40 / 4);
            put32(c, THIS + SCROLL_VTABLE, AUX_VT);
            put32(c, THIS + SCROLL_TEXT_ID, r.next_u32() | 1);
            let d1 = delta_for(seed / 2 + 1, &mut r);
            set_slot(c, AUX_VT, SCROLL_VT_SLOT_V05, d1, FAKE_SLOT_A);
            let d2 = delta_for(seed / 3 + 2, &mut r);
            set_slot(c, AUX_VT, SCROLL_VT_SLOT_V24, d2, FAKE_SLOT_B);
            put64(c, CFG + CFG_SETSTRING_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STRING as u64;
        });
    }

    // --- cUITextScroll_RemoveLine. -------------------------------------------------------------
    // Branches: line array null (early exit); non-null with index at/above count (early exit);
    // negative 64-bit indices (including high-word-only negatives and -1), non-canonical positive
    // high word, zero/one/in-range indices; counts 0, 1, 2, 5 and 0xffff (size edge); prefix copy
    // skipped when idx <= 0 vs run when idx > 0; tail copy skipped vs run; old array freed vs
    // reloaded as null after a memcpy mutation; count mutated by the allocator or first memcpy
    // before the tail check; whole allocator result passed to the first memcpy and low-address
    // sign-extended lanes to the second; whole sign-extended old pointer passed to free;
    // sign-extended new count returned. Unreached: none.

    #[test]
    fn ui_text_scroll_remove_line_boundary() {
        const ENTRY: u32 = 0x003a_1f90;
        pair!(
            old_remove,
            new_remove,
            ssx3_ee::s13::f_003a1f90__generated,
            a_ui_text_scroll_remove_line
        );
        fakes::boundary(old_remove, new_remove, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, THIS, 0x100 / 4);
            fill(c, &mut r, LINES_ARR, 0x40 / 4);
            let count = match seed % 8 {
                0 => 0u16,
                1 => 1,
                2 => (seed / 8 % 5) as u16,
                3 => 0xffff,
                4 => 5,
                5 => 2,
                6 => 0,
                _ => ((seed / 4) % 7) as u16,
            };
            put16(c, THIS + SCROLL_COUNT, count);
            let lines = if seed % 9 == 0 {
                0
            } else if seed % 11 == 0 {
                0x8000_0000u32 | LINES_ARR
            } else {
                LINES_ARR
            };
            put32(c, THIS + SCROLL_LINES, lines);
            let index = match seed % 10 {
                0 => 0u64,
                1 => count as u64,
                2 => count as u64 + 1,
                3 => u64::MAX,
                4 => 0x8000_0000_0000_0000,
                5 => 0x0000_0001_0000_0000,
                6 => 1,
                7 => {
                    if count != 0 {
                        (r.next_u32() % count as u32) as u64
                    } else {
                        0
                    }
                }
                8 => 0xffff_ffff_0000_0001,
                _ => (r.next_u32() % 6) as u64,
            };
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_MEMCPY_RET, full64(&mut r));
            put64(c, CFG + CFG_FREE_RET, full64(&mut r));
            match seed % 13 {
                1 => {
                    put32(c, CFG + CFG_MEMCPY_MUT_ADDR, THIS + SCROLL_COUNT);
                    put32(
                        c,
                        CFG + CFG_MEMCPY_MUT_VAL,
                        (count.wrapping_add(3) as u32) & 0xffff,
                    );
                }
                2 => {
                    put32(c, CFG + CFG_MEMCPY_MUT_ADDR, THIS + SCROLL_LINES);
                    put32(c, CFG + CFG_MEMCPY_MUT_VAL, 0);
                }
                3 => {
                    put32(c, CFG + CFG_ALLOC_MUT_ADDR, THIS + SCROLL_COUNT);
                    put32(
                        c,
                        CFG + CFG_ALLOC_MUT_VAL,
                        (count.wrapping_add(1) as u32) & 0xffff,
                    );
                }
                _ => {}
            }
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = index;
        });
    }

    // --- cUITextScroll_Render. -----------------------------------------------------------------
    // `Font_MeasureTextW` (0x3921f0) and `UIObject_ApplyAlignment` (0x39feb8) run as the real
    // generated bodies on the old side and are folded (the typed side computes both in Rust);
    // the font lookup, the draw call, `cUIScroll_SetRange` and the v-table refresh are fakes
    // compared by their arguments (`f12`/`f13` only for the draw call: the other callees take
    // no floats, so their float residue is normalised).
    // Branches: built and unbuilt text (refresh call); a null font (early return, no SetRange);
    // the shadow with and without flags bit 3; the cursor line in the selection colour (flags
    // bit 0, cursor equal and unequal) and the normal colour; row counts from the box height
    // (zero, negative, small, large and wrapped through the signed byte); top and count giving
    // lines before the end, none, and an index past 0xffff (masked for the bound, unmasked for
    // the line pointer); a null and a non-null scroll bar (SetRange with the row count
    // sign-extended); all 64 alignment words. Not reproduced: the stack frame and saved
    // registers.

    const GATE_R: u32 = DATA + 0x40d8;
    const MAGIC_R: u32 = 0x5e47_0002;
    const CFG_FONT_RET: u32 = 0x80;

    const SV_VT: u32 = FIX + 0x7000;
    const SV_GRMAN: u32 = FIX + 0x7100;
    const SV_STATE: u32 = FIX + 0x7200;
    const SV_BAR: u32 = FIX + 0x7300;
    const SV_FONT: u32 = FIX + 0x8000;
    const SV_GLYPHS: u32 = FIX + 0x8100;
    const SV_TEXTS: u32 = FIX + 0x9000;

    fn pick<T: Copy>(list: &[T], n: u32) -> T {
        list[n as usize % list.len()]
    }

    fn fake_scroll_get_font(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fall_back(
                c,
                prev_cell(fake_scroll_get_font),
                ssx3_ee::s13::f_003a12d0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_FONT_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_range(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fall_back(
                c,
                prev_cell(fake_set_range),
                ssx3_ee::s13::f_0039da20__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw_text(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fall_back(
                c,
                prev_cell(fake_draw_text),
                ssx3_ee::s12::f_00391e30__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fold_measure(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fall_back(
                c,
                prev_cell(fold_measure),
                ssx3_ee::s12::f_003921f0__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s12::f_003921f0__generated);
    }

    fn fold_align(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fall_back(
                c,
                prev_cell(fold_align),
                ssx3_ee::s13::f_0039feb8__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s13::f_0039feb8__generated);
    }

    fn arm_render(c: &mut Cpu) {
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A12D0),
            fake_scroll_get_font,
            prev_cell(fake_scroll_get_font),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039DA20),
            fake_set_range,
            prev_cell(fake_set_range),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391E30),
            fake_draw_text,
            prev_cell(fake_draw_text),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003921F0),
            fold_measure,
            prev_cell(fold_measure),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FEB8),
            fold_align,
            prev_cell(fold_align),
        );
        c.bus.write32(GATE_R, MAGIC_R);
    }

    /// The `f12`/`f13` residue of callees that take no floats is not compared.
    fn render_map(_c: &mut Cpu, args: &[u64; 7]) -> fakes::Map {
        if args[0] as u32 != crate::uitext::FONT_DRAW_TEXT_W && (args[5] != 0 || args[6] != 0) {
            let mut a = *args;
            a[5] = 0;
            a[6] = 0;
            fakes::Map::As(a)
        } else {
            fakes::Map::Keep
        }
    }

    #[test]
    fn c_ui_text_scroll_render_boundary() {
        const ENTRY: u32 = 0x003a_1588;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003a1588__generated,
            a_c_ui_text_scroll_render,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                arm_render(c);
                let this = THIS;
                fill(c, &mut r, this, 0xe0 / 4);

                // A font with a six-glyph table (direct glyphs 0x40..0x42, searched 0x70/0x90/0xb0).
                for i in 0..0x40u32 {
                    put32(c, SV_FONT + 4 * i, r.next_u32());
                }
                for offset in 0..0x100 {
                    c.bus.write8(SV_GLYPHS + offset, 0);
                }
                put32(c, SV_FONT, 6);
                put32(c, SV_FONT + 4, SV_GLYPHS);
                put32(
                    c,
                    SV_FONT + 8,
                    if seed / 3 % 2 == 0 {
                        0
                    } else {
                        SV_GLYPHS + 5 * 12
                    },
                );
                put32(c, SV_FONT + 0x0c, 0x40);
                put32(c, SV_FONT + 0x10, 0x42);
                put32(c, SV_FONT + 0x14, 6 + seed / 2 % 12);
                let scales = [
                    0x3f80_0000u32,
                    0x3f00_0001,
                    0x4000_0000,
                    0x3fc0_0000,
                    0xbf80_0000,
                ];
                put32(c, SV_FONT + 0x30, pick(&scales, seed / 5));
                put32(c, SV_FONT + 0x34, pick(&scales, seed / 7 + 1));
                for (i, code) in [0x40u16, 0x41, 0x42, 0x70, 0x90, 0xb0]
                    .into_iter()
                    .enumerate()
                {
                    let g = SV_GLYPHS + 12 * i as u32;
                    put16(c, g, code);
                    c.bus.write8(g + 2, 6 + i as u8);
                    c.bus.write8(g + 3, 10 + i as u8);
                    c.bus.write8(g + 8, 5 + i as u8);
                    c.bus.write8(g + 9, (-3i8) as u8);
                    c.bus.write8(g + 10, (-5i8) as u8);
                }
                put32(c, GAME_GP - 0x854, SV_GRMAN);
                put32(c, SV_GRMAN + 0xe84, SV_STATE);
                put32(c, SV_STATE + 8, r.next_u32());

                // The line strings.
                let chars = [0x41u16, 0x40, 0x20, 0x42, 0x70, 0x90, 0xb0, 0x80, 0xff];
                for i in 0..8u32 {
                    let at = SV_TEXTS + 0x100 * i;
                    let length = (seed + 3 * i) % 6;
                    for k in 0..length {
                        put16(c, at + 2 * k, pick(&chars, seed / 3 + k * 5 + i));
                    }
                    put16(c, at + 2 * length, 0);
                    put32(c, LINES_ARR + 4 * i, at);
                }

                // The widget.
                put32(c, this + 0x08, SV_VT);
                let delta = delta_for(seed / 3 + 1, &mut r);
                put16(c, SV_VT + 0x80, delta as u16);
                put32(c, SV_VT + 0x84, FAKE_SLOT_A);
                let built = if seed % 2 == 0 { 1u32 << 2 } else { 0 };
                let align = seed.wrapping_mul(5) & 0x3f;
                let flags14 = (r.next_u32() & !((1 << 2) | (0x3f << 13))) | built | (align << 13);
                put32(c, this + 0x14, flags14);
                let flags =
                    (r.next_u32() & !((1 << 0) | (1 << 3))) | (seed / 4 % 2) | (seed / 8 % 2) << 3;
                put32(c, this + 0x74, flags);
                put32(
                    c,
                    this + 0x50,
                    pick(
                        &[0x3f80_0000u32, 0x3f40_0000, 0x4000_0000, 0x3f00_0000],
                        seed / 5,
                    ),
                );
                put32(
                    c,
                    this + 0x54,
                    pick(
                        &[0x3f80_0000u32, 0x3f40_0000, 0x4000_0000, 0x3fc0_0000],
                        seed / 7 + 1,
                    ),
                );
                let heights = [
                    0u32,
                    0x41f0_0000,
                    0x42c8_0000,
                    0x447a_0000,
                    0x4c3e_bc20,
                    0xc120_0000,
                    0x4220_0000,
                ];
                put32(c, this + 0x64, pick(&heights, seed / 9));
                put32(c, this + 0x44, r.f32(400.0));
                put32(c, this + 0x48, r.f32(400.0));
                put32(c, this + 0xcc, r.f32(20.0));
                put32(
                    c,
                    this + 0xb8,
                    match seed % 5 {
                        0 => 0,
                        3 => 0x8000_0000 | SV_BAR,
                        _ => SV_BAR,
                    },
                );
                put32(c, this + 0xbc, LINES_ARR);
                put16(c, this + 0xc4, pick(&[0u16, 1, 2, 3, 0xffff, 4], seed / 11));
                put16(
                    c,
                    this + 0xc6,
                    pick(&[0u16, 1, 2, 3, 0xfffe, 0xffff], seed / 13),
                );
                put16(c, this + 0xc8, pick(&[2u16, 1, 3, 5, 6, 0, 4], seed / 17));

                put64(
                    c,
                    CFG + CFG_FONT_RET,
                    match seed % 11 {
                        0 => 0,
                        4 => 0xdead_beef_0000_0000 | SV_FONT as u64,
                        _ => SV_FONT as u64,
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.f[12] = r.f32(300.0);
                c.f[13] = r.f32(300.0);
            },
            render_map,
            &[],
        );
    }
}
