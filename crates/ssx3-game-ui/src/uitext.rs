//! `uitext` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uitext-1`): the UI text string helpers, the scroll-line helpers, the UI text
//! count/cache queries and the UI vector destructor.
//!
//! `cUIText` fields (`+0x74` flags, `+0xa8` line count/cached size, `+0xac` line array, `+0xb4`
//! wide string), `cUITextScroll` fields (`+0x5c` owner engine, `+0x74` state flags, `+0x88`/`+0x89`
//! navigation keys, `+0xbc` line array, `+0xc4` cursor, `+0xc6` top, `+0xc8` count), the font
//! lookup chain and the `cUIVector` fields stay in guest RAM at their real addresses and layouts,
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included), so
//! the call logs match the generated bodies'.
//!
//! Floats: `cUITextScroll_HandleInput` divides the box height by the scaled font height plus three
//! on [`FpuF32`] in the old FPU operation order and truncates the row count to a signed byte.
//!
//! `UIText_Render` (0x003a05e8): the measured rectangle of each line and the aligned draw
//! position are Rust values, not stack words a callee fills. `Font_MeasureTextW` (0x003921f0)
//! is called through its owned core [`font_measure_value`] (a copy of the typed
//! `ssx3_game_fe::text_layout` algorithm: this crate cannot depend on that one), and
//! `UIObject_ApplyAlignment` (0x0039feb8) through the pure [`align_value`]; the draw call
//! (`Font_DrawTextW`, 0x00391e30) and everything else stay calls by address. The shared helpers
//! (`font_measure_value`, `align_value`, [`copy16`], [`call_refresh_slot`]) are also used by
//! `cUITextScroll_Render` in `uitext_2`.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; stale
//! argument registers for callees that ignore them; the `c_ui_text_scroll_set_nav_buttons` and
//! `c_ui_text_scroll_add_line` live `v0` values are returned explicitly where callers may see
//! them. Kernel services: none.

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_FREE: u32 = 0x0031_7e98;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEMCPY: u32 = 0x0041_605c;
const USTR_LEN: u32 = 0x003d_bca0;
const USTR_CPY: u32 = 0x003d_be20;
const UI_TEXT_SCROLL_GET_FONT: u32 = 0x003a_12d0;
const UI_TEXT_SCROLL_GROW_LINES: u32 = 0x003a_1958;
const UI_TEXT_SCROLL_CLEAR_LINES: u32 = 0x003a_18c0;
const UI_TEXT_SCROLL_SET_WIDE_STRING: u32 = 0x003a_1d30;
const UI_OBJECT_DTOR: u32 = 0x0039_fc48;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cUIText` fields.
const TEXT_FLAGS14: u32 = 0x14;
const TEXT_VTABLE: u32 = 0x08;
const TEXT_FLAGS: u32 = 0x74;
const TEXT_LINE_COUNT: u32 = 0xa8;
const TEXT_LINES: u32 = 0xac;
const TEXT_WIDE_STRING: u32 = 0xb4;

/// `cUITextScroll` fields.
const SCROLL_ENGINE: u32 = 0x5c;
const SCROLL_SCALE: u32 = 0x54;
const SCROLL_HEIGHT: u32 = 0x64;
const SCROLL_FLAGS: u32 = 0x74;
const SCROLL_KEY_UP: u32 = 0x88;
const SCROLL_KEY_DOWN: u32 = 0x89;
const SCROLL_LINES: u32 = 0xbc;
const SCROLL_CURSOR: u32 = 0xc4;
const SCROLL_TOP: u32 = 0xc6;
const SCROLL_COUNT: u32 = 0xc8;

/// Font lookup chain (`engine + 0xd0` table, `+0x10` owner, `+0x8` entries).
const ENGINE_TABLE: u32 = 0xd0;
const TABLE_OWNER: u32 = 0x10;
const OWNER_ENTRIES: u32 = 0x08;
const FONT_ENTRY_STRIDE: u32 = 12;
const FONT_ENTRY_OFFSET: u32 = 0x0c;

/// `sFont` fields used by the input handler.
const FONT_HEIGHT: u32 = 0x14;
const FONT_SCALE: u32 = 0x34;

/// Input object virtual dispatch (`input + 8` v-table, slot `{i16 delta; i16; u32 fn}`).
const INPUT_VTABLE: u32 = 0x08;
const INPUT_SLOT_DELTA: u32 = 0x10;
const INPUT_SLOT_FUNC: u32 = 0x14;

/// Allocator tags and flags.
const SCROLL_LINES_TAG: u32 = 0x0049_40a8;
const ADD_LINE_TAG: u32 = 0x0049_40b8;
const ALLOC_FLAGS: u64 = 0x100;

/// `cUIVector` fields: v-table pointer and the five freed buffers.
const VECTOR_VTABLE: u32 = 0x08;
const VECTOR_VTABLE_VALUE: u32 = 0x0049_41b8;
const VECTOR_FIELDS: [u32; 5] = [0x7c, 0x80, 0x84, 0x88, 0x8c];

/// Line-break character global: `D_004A47A8` = `gp + 0x16b8`.
const GP_LINE_BREAK: u32 = 0x16b8;

/// V-table slot of `UIText` refresh (`vt+0x80` delta, `vt+0x84` method).
const TEXT_REFRESH_SLOT: u32 = 0x80;

/// Loop back-edge of `UIText_CountLines` (event resume point).
const COUNT_LINES_BACK_EDGE: u32 = 0x003a_0bb8;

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

// --- UIText_FreeStrings (0x3a0b38). ------------------------------------------------------------

/// `void UIText_FreeStrings(UIText* self)` (0x3a0b38): clear the line count at `+0xa8`, then
/// free and clear each non-null buffer at `+0xac` and `+0xb4` through `EA_MemFree`.
pub fn ui_text_free_strings(c: &mut Cpu, this: u32) -> R<()> {
    c.sw(this.wrapping_add(TEXT_LINE_COUNT), 0);
    let lines = c.lw(this.wrapping_add(TEXT_LINES));
    if lines != 0 {
        call_full(c, EA_MEM_FREE, [lines, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(TEXT_LINES), 0);
    }
    let wide = c.lw(this.wrapping_add(TEXT_WIDE_STRING));
    if wide != 0 {
        call_full(c, EA_MEM_FREE, [wide, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(TEXT_WIDE_STRING), 0);
    }
    Ok(())
}

// --- UIText_GetOwnedString (0x3a0c00). ---------------------------------------------------------

/// `UStr UIText_GetOwnedString(UIText* this)` (0x3a0c00): the string at `+0xb4` when bit 3 of
/// the flags at `+0x74` is clear, else null.
pub fn ui_text_get_owned_string(c: &mut Cpu, this: u32) -> u32 {
    let flags = rd32(c, this.wrapping_add(TEXT_FLAGS));
    if (flags >> 3) & 1 != 0 {
        0
    } else {
        rd32(c, this.wrapping_add(TEXT_WIDE_STRING))
    }
}

// --- UIText_GetIdString (0x3a0c28). ------------------------------------------------------------

/// `UStr UIText_GetIdString(UIText* this)` (0x3a0c28): the string at `+0xb4` when bit 3 of the
/// flags at `+0x74` is set, else null.
pub fn ui_text_get_id_string(c: &mut Cpu, this: u32) -> u32 {
    let flags = rd32(c, this.wrapping_add(TEXT_FLAGS));
    if (flags >> 3) & 1 != 0 {
        rd32(c, this.wrapping_add(TEXT_WIDE_STRING))
    } else {
        0
    }
}

// --- cUITextScroll_GetFont (0x3a12d0). ---------------------------------------------------------

/// `void* cUITextScroll_GetFont(cUITextScroll* self)` (0x3a12d0): walk `self+0x5c` to the engine
/// table (`+0xd0`), its owner (`+0x10`) and the owner's font entries (`+0x8`), and return entry
/// `((flags >> 1) & 3)`'s word at `+0xc`, or null when the owner is absent.
pub fn c_ui_text_scroll_get_font(c: &mut Cpu, this: u32) -> u32 {
    let engine = rd32(c, this.wrapping_add(SCROLL_ENGINE));
    let table = rd32(c, engine.wrapping_add(ENGINE_TABLE));
    let owner = rd32(c, table.wrapping_add(TABLE_OWNER));
    if owner == 0 {
        return 0;
    }
    let entries = rd32(c, owner.wrapping_add(OWNER_ENTRIES));
    let flags = rd32(c, this.wrapping_add(SCROLL_FLAGS));
    let index = (flags >> 1) & 3;
    let at = entries
        .wrapping_add(index.wrapping_mul(FONT_ENTRY_STRIDE))
        .wrapping_add(FONT_ENTRY_OFFSET);
    rd32(c, at)
}

// --- cUITextScroll_SetNavButtons (0x3a1310). ---------------------------------------------------

/// `void cUITextScroll_SetNavButtons(cUITextScroll* self, int enabled)` (0x3a1310): store the
/// four navigation-button indices at `+0x88..+0x8b` (`4..7` when enabled, `0..3` otherwise).
/// Returns the old body's live scratch `v0` (`7` or `1`).
pub fn c_ui_text_scroll_set_nav_buttons(c: &mut Cpu, this: u32, enabled: bool) -> u32 {
    if enabled {
        c.sb(this.wrapping_add(SCROLL_KEY_UP), 4);
        c.sb(this.wrapping_add(SCROLL_KEY_DOWN), 5);
        c.sb(this.wrapping_add(SCROLL_KEY_UP + 2), 6);
        c.sb(this.wrapping_add(SCROLL_KEY_UP + 3), 7);
        7
    } else {
        c.sb(this.wrapping_add(SCROLL_KEY_UP), 0);
        c.sb(this.wrapping_add(SCROLL_KEY_DOWN), 1);
        c.sb(this.wrapping_add(SCROLL_KEY_UP + 2), 2);
        c.sb(this.wrapping_add(SCROLL_KEY_UP + 3), 3);
        1
    }
}

// --- cUITextScroll_HandleInput (0x3a13e0). -----------------------------------------------------

/// `int cUITextScroll_HandleInput(cUITextScroll* self, void* input)` (0x3a13e0): one key check
/// through the input object's v-table slot for the up (`+0x88`) or down (`+0x89`) key. With bit
/// 0 of `+0x74` set the cursor (`+0xc4`) moves and the top (`+0xc6`) follows it; otherwise the
/// top scrolls within `count - rows`. Returns 1 when a key was consumed, else 0. `this_full` is
/// forwarded whole to `cUITextScroll_GetFont`.
pub fn cuit_ext_scroll_handle_input(c: &mut Cpu, this_full: u64, input_full: u64) -> R<u32> {
    let this = this_full as u32;
    let input = input_full as u32;
    let font_full = call_full(c, UI_TEXT_SCROLL_GET_FONT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if font_full == 0 {
        return Ok(0);
    }
    let font = font_full as u32;

    let font_height = FpuF32::from_i32(c.lw(font.wrapping_add(FONT_HEIGHT)) as i32);
    let font_scale = FpuF32(rd32(c, font.wrapping_add(FONT_SCALE)));
    let self_scale = FpuF32(rd32(c, this.wrapping_add(SCROLL_SCALE)));
    let three = FpuF32(0x4040_0000);
    let scaled_height = font_height * font_scale;
    let extent = self_scale * scaled_height;
    let extent = extent + three;
    let height = FpuF32(rd32(c, this.wrapping_add(SCROLL_HEIGHT)));
    let rows_word = height.div(extent).to_i32();
    let rows = (rows_word as u8 as i8) as i32;
    let flags = rd32(c, this.wrapping_add(SCROLL_FLAGS));

    if flags & 1 != 0 {
        // Cursor mode: move `cur` (`+0xc4`), then keep the cursor visible.
        let key_up = c.lb(this.wrapping_add(SCROLL_KEY_UP));
        if pressed(c, input, key_up)? != 0 {
            let cur = c.lhu(this.wrapping_add(SCROLL_CURSOR)) as u32;
            if cur != 0 {
                c.sh(
                    this.wrapping_add(SCROLL_CURSOR),
                    sx(cur.wrapping_sub(1)) as u64,
                );
            }
            return Ok(1);
        }
        let key_down = c.lb(this.wrapping_add(SCROLL_KEY_DOWN));
        if pressed(c, input, key_down)? != 0 {
            let count = c.lhu(this.wrapping_add(SCROLL_COUNT)) as u32;
            let cur = c.lhu(this.wrapping_add(SCROLL_CURSOR)) as u32;
            let last_cur = sx(count.wrapping_sub(1)) as i64;
            let last = !((cur as i64) < last_cur);
            let next = sx(cur.wrapping_add(1));
            if !last {
                c.sh(this.wrapping_add(SCROLL_CURSOR), next);
            }
            return Ok(1);
        }
        let cur = c.lhu(this.wrapping_add(SCROLL_CURSOR)) as u32;
        let top = c.lhu(this.wrapping_add(SCROLL_TOP)) as u32;
        let delta = (cur.wrapping_sub(top) as u16 as i16) as i32;
        if delta < 0 {
            c.sh(this.wrapping_add(SCROLL_TOP), cur as u64);
            return Ok(0);
        }
        if (delta as i64) < (rows as i64) {
            return Ok(0);
        }
        let new_top = sx(cur.wrapping_sub(rows as u32).wrapping_add(1));
        c.sh(this.wrapping_add(SCROLL_TOP), new_top);
        Ok(0)
    } else {
        // Scroll mode: move `top` (`+0xc6`) within `count - rows`.
        let key_up = c.lb(this.wrapping_add(SCROLL_KEY_UP));
        if pressed(c, input, key_up)? != 0 {
            let top = c.lhu(this.wrapping_add(SCROLL_TOP)) as u32;
            if top != 0 {
                c.sh(
                    this.wrapping_add(SCROLL_TOP),
                    sx(top.wrapping_sub(1)) as u64,
                );
            }
            return Ok(1);
        }
        let key_down = c.lb(this.wrapping_add(SCROLL_KEY_DOWN));
        if pressed(c, input, key_down)? == 0 {
            return Ok(0);
        }
        let count = c.lhu(this.wrapping_add(SCROLL_COUNT)) as i64;
        let top = c.lhu(this.wrapping_add(SCROLL_TOP)) as i64;
        let limit = sx((count as u32).wrapping_sub(rows as u32)) as i64;
        let full = !(top < limit);
        let next = sx((top as u32).wrapping_add(1));
        if !full {
            c.sh(this.wrapping_add(SCROLL_TOP), next);
        }
        Ok(1)
    }
}

/// The input object's key query: read the v-table at `input+8`, its `{delta, fn}` slot at
/// `+0x10`/`+0x14`, and call `fn(this + delta, key)`.
fn pressed(c: &mut Cpu, input: u32, key: u64) -> R<u64> {
    let vt = rd32(c, input.wrapping_add(INPUT_VTABLE));
    let delta = c.lh(vt.wrapping_add(INPUT_SLOT_DELTA)) as u32;
    let target = rd32(c, vt.wrapping_add(INPUT_SLOT_FUNC));
    let a0 = sx(input.wrapping_add(delta)) as u64;
    call_full(c, target, [a0, key, 0, 0, 0, 0, 0, 0])
}

// --- cUITextScroll_GrowLines (0x3a1958). -------------------------------------------------------

/// `unsigned short cUITextScroll_GrowLines(cUITextScroll* self)` (0x3a1958): increment the line
/// count at `+0xc8`, allocate `(count & 0xffff) * 4` bytes through `operator_new_named`, copy the
/// old array (`+0xbc`) when present, zero the new slot and free the old array, then store the new
/// array and return the old count.
pub fn c_ui_text_scroll_grow_lines(c: &mut Cpu, this: u32) -> R<u32> {
    let old_count = c.lhu(this.wrapping_add(SCROLL_COUNT)) as u32;
    let next = old_count.wrapping_add(1);
    c.sh(this.wrapping_add(SCROLL_COUNT), sx(next) as u64);
    let size = sx((next & 0xffff).wrapping_shl(2)) as u64;
    let new_full = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            size,
            sx(SCROLL_LINES_TAG) as u64,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let old_arr = c.lw(this.wrapping_add(SCROLL_LINES));
    if old_arr != 0 {
        let old_bytes = sx(old_count.wrapping_shl(2)) as u64;
        call_full(c, MEMCPY, [new_full, old_arr, old_bytes, 0, 0, 0, 0, 0])?;
        let prev = c.lw(this.wrapping_add(SCROLL_LINES));
        let slot = sx((old_bytes as u32).wrapping_add(new_full as u32));
        c.sw(slot as u32, 0);
        if prev != 0 {
            call_full(c, EA_MEM_FREE, [prev, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    c.sw(this.wrapping_add(SCROLL_LINES), new_full);
    Ok(old_count)
}

// --- cUITextScroll_AddLine (0x3a1bf8). ---------------------------------------------------------

/// `void cUITextScroll_AddLine(cUITextScroll* self, char16* line)` (0x3a1bf8): grow the line
/// array, duplicate `line` into a fresh `USTR_length + 1` wide allocation and append the copy at
/// `array[index]`. Returns the old body's live `v0`, the re-read array pointer.
pub fn c_ui_text_scroll_add_line(c: &mut Cpu, this_full: u64, str_full: u64) -> R<u64> {
    let index_full = call_full(
        c,
        UI_TEXT_SCROLL_GROW_LINES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let len_full = call_full(c, USTR_LEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?;
    let size = sx((len_full as u32).wrapping_add(1).wrapping_shl(1)) as u64;
    let new_full = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, sx(ADD_LINE_TAG) as u64, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    call_full(c, USTR_CPY, [new_full, str_full, 0, 0, 0, 0, 0, 0])?;
    let this = this_full as u32;
    let arr = c.lw(this.wrapping_add(SCROLL_LINES));
    let offset = sx((index_full as u32).wrapping_shl(2)) as u32;
    let slot = sx(offset.wrapping_add(arr as u32)) as u32;
    c.sw(slot, new_full);
    Ok(arr)
}

// --- cUITextScroll_ReplaceWideString (0x3a1cf0). -----------------------------------------------

/// `void cUITextScroll_ReplaceWideString(cUITextScroll* self, const unsigned short* str)`
/// (0x3a1cf0): drop the current lines (`cUITextScroll_ClearLines`) and set the new wide string
/// (`cUITextScroll_SetWideString`), forwarding both pointers whole.
pub fn ui_text_scroll_replace_wide_string(c: &mut Cpu, this_full: u64, str_full: u64) -> R<()> {
    call_full(
        c,
        UI_TEXT_SCROLL_CLEAR_LINES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        UI_TEXT_SCROLL_SET_WIDE_STRING,
        [this_full, str_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cUITextScroll_GetLine (0x3a2068). ---------------------------------------------------------

/// `void* cUITextScroll_GetLine(cUITextScroll* self, int index)` (0x3a2068): the line pointer at
/// `lines[index]` when the array (`+0xbc`) is present, the whole 64-bit index is non-negative and
/// below the 16-bit count at `+0xc8`; else null.
pub fn c_ui_text_scroll_get_line(c: &mut Cpu, this: u32, index: u64) -> u64 {
    let lines = c.lw(this.wrapping_add(SCROLL_LINES));
    if lines == 0 {
        return 0;
    }
    if (index as i64) < 0 {
        return 0;
    }
    let count = c.lhu(this.wrapping_add(SCROLL_COUNT)) as i64;
    if !((index as i64) < count) {
        return 0;
    }
    let offset = sx((index as u32).wrapping_shl(2)) as u32;
    let at = sx(offset.wrapping_add(lines as u32)) as u32;
    c.lw(at)
}

// --- UIVector_dtor (0x3a32f0). -----------------------------------------------------------------

/// `void UIVector_dtor(UIVector* self, int flags)` (0x3a32f0): install the vector v-table at
/// `+0x8`, free each non-null buffer at `+0x7c..+0x8c` through `EA_MemFree`, then destroy the
/// base UI object with both whole incoming registers.
pub fn ui_vector_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(VECTOR_VTABLE), VECTOR_VTABLE_VALUE as u64);
    for off in VECTOR_FIELDS {
        let ptr = c.lw(this.wrapping_add(off));
        if ptr != 0 {
            call_full(c, EA_MEM_FREE, [ptr, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    call_full(c, UI_OBJECT_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Shared helpers of the text renderers. -----------------------------------------------------

/// `cUIText` / `cUITextScroll` fields read by the renderers.
pub(crate) const R_COLOR: u32 = 0x1c;
pub(crate) const R_X: u32 = 0x44;
pub(crate) const R_Y: u32 = 0x48;
pub(crate) const R_SCALE_X: u32 = 0x50;
pub(crate) const R_SCALE_Y: u32 = 0x54;
pub(crate) const R_OWNER: u32 = 0x5c;
pub(crate) const R_WIDTH: u32 = 0x60;
pub(crate) const R_SHADOW_COLOR: u32 = 0x78;
pub(crate) const R_HI_COLOR: u32 = 0x88;
pub(crate) const R_OFF_COLOR: u32 = 0x98;
/// The owner's text-direction object (`owner -> +0xd0 -> +0x10 -> +0x10`): bit 27 of its first
/// word replaces every line with a row of `W`s.
pub(crate) const R_LOC_FIELD: u32 = 0x10;

/// `sFont` fields written and read by the renderers.
pub(crate) const R_FONT_SHADOW_OFS: u32 = 0x28;
pub(crate) const R_FONT_SCALE_X: u32 = 0x30;
pub(crate) const R_FONT_CUR: u32 = 0x38;
pub(crate) const R_FONT_COLOR: u32 = 0x40;
pub(crate) const R_FONT_SHADOW_COLOR: u32 = 0x50;

/// `D_00508750`: the 0x400-char wide string of `W`s measuring a box.
const R_W_BUF: u32 = 0x0050_8750;
/// `gp - 0x854`: the graphics manager; its `+0xe84` is the render state whose word `+8` holds
/// the draw layer in bits 5..9.
pub(crate) const R_GP_GRMAN: u32 = 0x854;
pub(crate) const R_GRMAN_STATE: u32 = 0xe84;
/// `gp + 0x2970` (`D_004A5A60`): the default shadow offset.
const R_GP_SHADOW_OFS: u32 = 0x2970;
/// `D_00494078` allocator tag and `D_004A47B0` format of the formatted-lines path.
const R_FORMAT_TAG: u64 = 0x0049_4078;
const R_FORMAT_FMT: u64 = 0x004a_47b0;

const UI_TEXT_GET_FONT: u32 = 0x003a_04f0;
const FONT_GET_CHAR_WIDTH: u32 = 0x0039_2ba8;
pub(crate) const FONT_DRAW_TEXT_W: u32 = 0x0039_1e30;
const USTR_SPRINTF_ASCII_FMT: u32 = 0x002c_2718;

/// Loop back-edges of `UIText_Render` (event resume points).
const RENDER_FILL_BACK_EDGE: u32 = 0x003a_06d0;
const RENDER_LINE_BACK_EDGE: u32 = 0x003a_08f8;

#[inline]
pub(crate) fn bit(w: u32, n: u32) -> bool {
    (w >> n) & 1 != 0
}

/// Copy 16 bytes through two unaligned doublewords (both loads, then both stores).
pub(crate) fn copy16(c: &mut Cpu, src: u32, dst: u32) {
    let lo = Addr(src).read_u64_unaligned(c);
    let hi = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, lo);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, hi);
}

/// The rebuild call both renderers make when the text is not built: v-table slot `vt+0x80`
/// with `this + delta`.
pub(crate) fn call_refresh_slot(c: &mut Cpu, this: u32) -> R<()> {
    let vt = rd32(c, this.wrapping_add(TEXT_VTABLE));
    let at = vt.wrapping_add(TEXT_REFRESH_SLOT);
    let delta = c.lh(at) as u32;
    let target = rd32(c, at.wrapping_add(4));
    let a0 = sx(this.wrapping_add(delta));
    call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// Set the font's shadow: its colour becomes the object's shadow colour (`+0x78`, 16 bytes)
/// with the first word replaced by the text colour's red (`+0x1c`), and its offset (`font+0x28`,
/// eight bytes) becomes `offset`.
pub(crate) fn set_font_shadow(c: &mut Cpu, this: u32, font: u32, offset: u64) {
    let red = Addr(this.wrapping_add(R_COLOR)).read_u32(c) as u64;
    let lo = Addr(this.wrapping_add(R_SHADOW_COLOR)).read_u64_unaligned(c);
    let hi = Addr(this.wrapping_add(R_SHADOW_COLOR + 8)).read_u64_unaligned(c);
    let lo = (lo & 0xffff_ffff_0000_0000) | red;
    Addr(font.wrapping_add(R_FONT_SHADOW_COLOR)).write_u64_unaligned(c, lo);
    Addr(font.wrapping_add(R_FONT_SHADOW_COLOR + 8)).write_u64_unaligned(c, hi);
    Addr(font.wrapping_add(R_FONT_SHADOW_OFS)).write_u64_unaligned(c, offset);
}

/// Set the draw layer of the render state: bits 5..9 of the state word become
/// `((layer + 9) << 5) & 0x3e0` with `layer` the low five bits of the byte at `this+0x15`.
pub(crate) fn set_draw_layer(c: &mut Cpu, this: u32) {
    let gp = c.g[GP][0] as u32;
    let grman = rd32(c, gp.wrapping_sub(R_GP_GRMAN));
    let layer = c.lbu(this.wrapping_add(TEXT_FLAGS14 + 1)) as u32 & 0x1f;
    let state_ptr = rd32(c, grman.wrapping_add(R_GRMAN_STATE));
    let state = rd32(c, state_ptr.wrapping_add(8));
    let word = (state & 0xffff_fc1f) | (((layer + 9) << 5) & 0x3e0);
    c.sw(state_ptr.wrapping_add(8), word as u64);
}

/// The `Font_MeasureTextW` bounds (x0, y0, x1, y1), shadow included.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TextRect {
    pub x0: FpuF32,
    pub y0: FpuF32,
    pub x1: FpuF32,
    pub y1: FpuF32,
}

/// `sFont` fields and glyph record fields read by the measurement.
const M_GLYPH_COUNT: u32 = 0;
const M_GLYPHS: u32 = 4;
const M_FALLBACK_GLYPH: u32 = 8;
const M_FIRST_DIRECT: u32 = 0x0c;
const M_LAST_DIRECT: u32 = 0x10;
const M_SHADOW_X: u32 = 0x28;
const M_SHADOW_Y: u32 = 0x2c;
const GLYPH_SIZE: u32 = 12;
const GLYPH_CHARACTER: u32 = 0;
const GLYPH_WIDTH: u32 = 2;
const GLYPH_HEIGHT: u32 = 3;
const GLYPH_ADVANCE: u32 = 8;
const GLYPH_X_OFFSET: u32 = 9;
const GLYPH_Y_OFFSET: u32 = 10;

/// `Font_MeasureTextW(font, text, &rect, monospaced, scale_x, scale_y)` (0x003921f0) as an
/// owned core: the bounds of the UTF-16 string at `text`, returned instead of stored. Same
/// operation order and float helpers as the old body (and as the typed
/// `ssx3_game_fe::text_layout::font_measure_text_w`, which this mirrors).
pub(crate) fn font_measure_value(
    c: &mut Cpu,
    font: u32,
    mut text: u32,
    monospaced: bool,
    scale_x: FpuF32,
    scale_y: FpuF32,
) -> TextRect {
    let mut r = TextRect::default();
    let mut x = FpuF32::ZERO;
    let y = x;
    while c.lhu(text) != 0 {
        let character = c.lhu(text);
        let first = c.lw(font.wrapping_add(M_FIRST_DIRECT));
        let next = text.wrapping_add(2);
        let found = if (character as i64) < (first as i64) {
            0
        } else {
            let last = c.lw(font.wrapping_add(M_LAST_DIRECT));
            if (last as i64) >= (character as i64) {
                let table = c.lw(font.wrapping_add(M_GLYPHS)) as u32;
                table
                    .wrapping_add((character as u32).wrapping_mul(GLYPH_SIZE))
                    .wrapping_sub((first as u32).wrapping_mul(GLYPH_SIZE))
            } else {
                let mut lower = (last as u32).wrapping_sub(first as u32) as i32;
                let mut upper = c.lw(font.wrapping_add(M_GLYPH_COUNT)) as i64;
                let table = c.lw(font.wrapping_add(M_GLYPHS)) as u32;
                loop {
                    let middle = (lower as u32).wrapping_add(upper as u32) as i32 >> 1;
                    let candidate = table.wrapping_add((middle as u32).wrapping_mul(GLYPH_SIZE));
                    let code = c.lhu(candidate.wrapping_add(GLYPH_CHARACTER));
                    if character == code {
                        break candidate;
                    }
                    if (character as i64) < (code as i64) {
                        upper = middle as i64;
                    } else {
                        lower = middle.wrapping_add(1);
                    }
                    if lower as i64 >= upper {
                        break c.lw(font.wrapping_add(M_FALLBACK_GLYPH)) as u32;
                    }
                }
            }
        };
        if found != 0 {
            let x_offset = FpuF32::from_i32(c.lb(found.wrapping_add(GLYPH_X_OFFSET)) as i32);
            let x0 = r.x0;
            let advance = FpuF32::from_i32(c.lb(found.wrapping_add(GLYPH_ADVANCE)) as i32);
            let y0 = r.y0;
            let y1 = r.y1;
            let left = x_offset * scale_x;
            let advance = advance * scale_x;
            r.x0 = (x + left).min(x0);

            let y_offset = FpuF32::from_i32(c.lb(found.wrapping_add(GLYPH_Y_OFFSET)) as i32);
            r.y0 = (y + y_offset * scale_y).min(y0);

            let y_offset = c.lb(found.wrapping_add(GLYPH_Y_OFFSET)) as u32;
            let height = c.lbu(found.wrapping_add(GLYPH_HEIGHT)) as u32;
            let bottom = FpuF32::from_i32(y_offset.wrapping_add(height) as i32);
            r.y1 = (y + bottom * scale_y).max(y1);

            let (right, x1, next_x) = if monospaced {
                let next_x = x + advance;
                (next_x, r.x1, next_x)
            } else {
                let width = c.lbu(found.wrapping_add(GLYPH_WIDTH)) as u32;
                let next_x = x + advance;
                let x_offset = c.lb(found.wrapping_add(GLYPH_X_OFFSET)) as u32;
                let right = FpuF32::from_i32(x_offset.wrapping_add(width) as i32);
                (x + right * scale_x, r.x1, next_x)
            };
            r.x1 = right.max(x1);
            x = next_x;
        }
        text = next;
    }

    let (x1, y1, x0, y0) = (r.x1, r.y1, r.x0, r.y0);
    let width = x1 + x0;
    let height = y1 + y0;
    r.x1 = width;
    r.y1 = height;
    let shadow_x = FpuF32(c.lw(font.wrapping_add(M_SHADOW_X)) as u32);
    let width = if shadow_x.lt(FpuF32::ZERO) {
        r.x0 = x0 - shadow_x;
        let shadow_x = FpuF32(c.lw(font.wrapping_add(M_SHADOW_X)) as u32);
        width - shadow_x
    } else {
        width + shadow_x
    };
    r.x1 = width;
    let shadow_y = FpuF32(c.lw(font.wrapping_add(M_SHADOW_Y)) as u32);
    if shadow_y.lt(FpuF32::ZERO) {
        let y0 = r.y0;
        let height = r.y1;
        r.y0 = y0 - shadow_y;
        let shadow_y = FpuF32(c.lw(font.wrapping_add(M_SHADOW_Y)) as u32);
        r.y1 = height - shadow_y;
    } else {
        r.y1 = r.y1 + shadow_y;
    }
    r
}

/// `UIObject_ApplyAlignment(obj, &pos, &size)` (0x0039feb8) as a pure function: `align_word` is
/// the object's flags word at `+0x14`; bits 13..18 are the alignment. Bit 0 skips the vertical
/// adjustment, bit 2 subtracts the full height (otherwise half), bit 3 skips the horizontal
/// adjustment and bit 5 subtracts the full width (otherwise half). Returns the new position.
pub(crate) fn align_value(align_word: u32, pos: [FpuF32; 2], size: [FpuF32; 2]) -> [FpuF32; 2] {
    let align = (align_word >> 13) & 0x3f;
    let half = FpuF32(0x3f00_0000);
    let mut p = pos;
    if align & 1 == 0 {
        p[1] = if align & 4 == 0 {
            pos[1] - size[1] * half
        } else {
            pos[1] - size[1]
        };
    }
    if align & 8 == 0 {
        p[0] = if align & 0x20 == 0 {
            pos[0] - size[0] * half
        } else {
            pos[0] - size[0]
        };
    }
    p
}

// --- UIText_Render (0x003a05e8). ---------------------------------------------------------------

/// The owner's override flag: bit 27 of the word at `loc` (when `loc` is non-null).
fn render_override_on(c: &mut Cpu, loc: u32) -> bool {
    loc != 0 && bit(rd32(c, loc), 27)
}

/// `void UIText_Render(UIText* self, float x, float y)` (0x003a05e8): draw the text at its
/// position plus `(x, y)`. Rebuild the string first (v-table slot `vt+0x80`) unless it is
/// there and built; when the owner's override flag (bit 27 of the text-direction word) is set,
/// fill the `W` buffer with as many `W`s as fit the box width and draw that instead of every
/// line. Set the font scale, the colour (highlighted, off or normal), the shadow and the draw
/// layer, then draw each line: measure it, align the box `(width, scale_y * line height)` at
/// the pen position by the object's alignment bits and print it; the pen moves down by the
/// font height times both scales plus 3. With bit 6 of the flags and two or more lines, the
/// first line is formatted into a temporary buffer, drawn once and the buffer freed.
pub fn ui_text_render(c: &mut Cpu, this_full: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let this = this_full as u32;

    // Rebuild the string unless it is there and built.
    let text = rd32(c, this.wrapping_add(TEXT_WIDE_STRING));
    let built = text != 0 && bit(rd32(c, this.wrapping_add(TEXT_FLAGS14)), 2);
    if !built {
        call_refresh_slot(c, this)?;
    }

    // The owner's override: fill the 'W' buffer to the box width.
    let owner = rd32(c, this.wrapping_add(R_OWNER));
    let table = rd32(c, owner.wrapping_add(ENGINE_TABLE));
    let holder = rd32(c, table.wrapping_add(TABLE_OWNER));
    let loc = rd32(c, holder.wrapping_add(R_LOC_FIELD));
    if render_override_on(c, loc) {
        let font_full = call_full(c, UI_TEXT_GET_FONT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        if font_full == 0 {
            return Ok(());
        }
        call_full(c, FONT_GET_CHAR_WIDTH, [font_full, 0x57, 0, 0, 0, 0, 0, 0])?;
        let scale_x = Addr(this.wrapping_add(R_SCALE_X)).read_fpu(c);
        let width = Addr(this.wrapping_add(R_WIDTH)).read_fpu(c);
        let char_width = FpuF32(c.f[0]) * scale_x;
        let n = width.div(char_width).to_i32();
        let mut end = 0u32;
        if n < 1024 && n > 0 {
            for j in 0..n as u32 {
                Addr(R_W_BUF.wrapping_add(2 * j)).sh(c, 0x57);
                if j + 1 < n as u32 && event_due(c) {
                    deliver_event_here(c, RENDER_FILL_BACK_EDGE);
                }
            }
            end = n as u32;
        }
        Addr(R_W_BUF.wrapping_add(2 * end)).sh(c, 0);
    }

    if rd32(c, this.wrapping_add(TEXT_WIDE_STRING)) == 0 {
        return Ok(());
    }
    let font_full = call_full(c, UI_TEXT_GET_FONT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if font_full == 0 {
        return Ok(());
    }
    let font = font_full as u32;

    // Font scale: s = (scale_x, scale_y), kept for the whole draw.
    let s = [
        Addr(this.wrapping_add(R_SCALE_X)).read_fpu(c),
        Addr(this.wrapping_add(R_SCALE_Y)).read_fpu(c),
    ];
    let font_scale_x = Addr(font.wrapping_add(R_FONT_SCALE_X)).read_fpu(c);
    let font_scale_y = Addr(font.wrapping_add(R_FONT_SCALE_X + 4)).read_fpu(c);
    Addr(font.wrapping_add(R_FONT_CUR)).write_fpu(c, font_scale_x * s[0]);
    Addr(font.wrapping_add(R_FONT_CUR + 4)).write_fpu(c, font_scale_y * s[1]);

    // Colour: highlighted, off or normal.
    let font_color = font.wrapping_add(R_FONT_COLOR);
    let flags14 = rd32(c, this.wrapping_add(TEXT_FLAGS14));
    let highlighted = bit(flags14, 5) && bit(rd32(c, this.wrapping_add(TEXT_FLAGS)), 4);
    if highlighted {
        copy16(c, this.wrapping_add(R_HI_COLOR), font_color);
    } else {
        let flags14 = rd32(c, this.wrapping_add(TEXT_FLAGS14));
        if !bit(flags14, 3) && bit(rd32(c, this.wrapping_add(TEXT_FLAGS)), 5) {
            copy16(c, this.wrapping_add(R_OFF_COLOR), font_color);
        } else {
            copy16(c, this.wrapping_add(R_COLOR), font_color);
        }
    }

    // Shadow: the shadow colour with the text's red and the default offset, or none.
    let gp = c.g[GP][0] as u32;
    if !bit(rd32(c, this.wrapping_add(TEXT_FLAGS)), 2) {
        Addr(font.wrapping_add(R_FONT_SHADOW_OFS)).write_u64_unaligned(c, 0);
    } else {
        let offset = Addr(gp.wrapping_add(R_GP_SHADOW_OFS)).read_u64_unaligned(c);
        set_font_shadow(c, this, font, offset);
    }

    // The draw layer and the start position.
    set_draw_layer(c, this);
    let mut pen = [
        Addr(this.wrapping_add(R_X)).read_fpu(c) + x,
        Addr(this.wrapping_add(R_Y)).read_fpu(c) + y,
    ];
    let count = rd32(c, this.wrapping_add(TEXT_LINE_COUNT));
    if (count as i32) <= 0 {
        return Ok(());
    }
    let gap = FpuF32(0x4040_0000);

    let mut i: u32 = 0;
    loop {
        // The line: the string for line 0, else lines[i]; the `W`s under the override.
        let mut line = if i == 0 {
            rd32(c, this.wrapping_add(TEXT_WIDE_STRING))
        } else {
            let lines = rd32(c, this.wrapping_add(TEXT_LINES));
            rd32(c, lines.wrapping_add(i << 2))
        };
        if render_override_on(c, loc) {
            line = R_W_BUF;
        }
        let line_full = sx(line);
        let flags = rd32(c, this.wrapping_add(TEXT_FLAGS));
        let formatted = bit(flags, 6) && (rd32(c, this.wrapping_add(TEXT_LINE_COUNT)) as i32) >= 2;

        if formatted {
            // Format the line into a temporary buffer, draw it, done.
            let length = call_full(c, USTR_LEN, [line_full, 0, 0, 0, 0, 0, 0, 0])?;
            let length = sx((length as u32).wrapping_add(5));
            let size = sx((length as u32) << 1);
            let buf_full = call_full(
                c,
                OPERATOR_NEW_NAMED,
                [size, R_FORMAT_TAG, 0x100, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                USTR_SPRINTF_ASCII_FMT,
                [buf_full, R_FORMAT_FMT, line_full, 0, 0, 0, 0, 0],
            )?;
            let rect = font_measure_value(c, font, buf_full as u32, false, s[0], s[1]);
            let at = render_aligned(c, this, font, rect, pen);
            render_advance(c, font, s[1], pen[1], gap);
            draw_text(c, font_full, buf_full, at)?;
            if buf_full != 0 {
                call_full(c, EA_MEM_FREE, [buf_full, 0, 0, 0, 0, 0, 0, 0])?;
            }
            return Ok(());
        }

        let rect = font_measure_value(c, font, line, false, s[0], s[1]);
        i = i.wrapping_add(1);
        let at = render_aligned(c, this, font, rect, pen);
        pen[1] = render_advance(c, font, s[1], pen[1], gap);
        draw_text(c, font_full, line_full, at)?;
        let count = rd32(c, this.wrapping_add(TEXT_LINE_COUNT));
        if !((i as i32 as i64) < (count as i32 as i64)) {
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, RENDER_LINE_BACK_EDGE);
        }
    }
}

/// The aligned draw position of a measured line: the box `(rect.x1, scale_y * line height)`
/// aligned at the pen position by the object's alignment bits.
fn render_aligned(
    c: &mut Cpu,
    this: u32,
    font: u32,
    rect: TextRect,
    pen: [FpuF32; 2],
) -> [FpuF32; 2] {
    let height = FpuF32::from_i32(rd32(c, font.wrapping_add(FONT_HEIGHT)) as i32);
    let font_scale_y = Addr(font.wrapping_add(FONT_SCALE)).read_fpu(c);
    let scale_y = Addr(this.wrapping_add(R_SCALE_Y)).read_fpu(c);
    let line_height = height * font_scale_y;
    let size = [rect.x1, scale_y * line_height];
    let word = rd32(c, this.wrapping_add(TEXT_FLAGS14));
    align_value(word, pen, size)
}

/// The pen's next `y`: `pen_y + (height * font scale y * s_y + gap)`.
fn render_advance(c: &mut Cpu, font: u32, scale_y: FpuF32, pen_y: FpuF32, gap: FpuF32) -> FpuF32 {
    let height = FpuF32::from_i32(rd32(c, font.wrapping_add(FONT_HEIGHT)) as i32);
    let font_scale_y = Addr(font.wrapping_add(FONT_SCALE)).read_fpu(c);
    let step = height * font_scale_y;
    pen_y + (step * scale_y + gap)
}

/// `Font_DrawTextW(font, x, y, text)`: the position goes in `f12`/`f13`.
pub(crate) fn draw_text(c: &mut Cpu, font_full: u64, text_full: u64, at: [FpuF32; 2]) -> R<()> {
    c.f[12] = at[0].0;
    c.f[13] = at[1].0;
    call_full(
        c,
        FONT_DRAW_TEXT_W,
        [font_full, text_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- UIText_CountLines (0x3a0b90). -------------------------------------------------------------

/// `int UIText_CountLines(UIText* self)` (0x3a0b90): count the lines of the 16-bit string at
/// `+0xb4`, starting at one: a doubled line-break character (`gp+0x16b8`) skips both characters
/// and adds one, a carriage return (13) adds one, and the result is returned sign-extended from
/// its low byte.
pub fn ui_text_count_lines(c: &mut Cpu, this: u32) -> u32 {
    let text = c.lw(this.wrapping_add(TEXT_WIDE_STRING));
    if text == 0 {
        return 0;
    }
    let mut p = text as u32;
    let mut count: u32 = 1;
    if c.lhu(p) != 0 {
        let gp = c.g[GP][0] as u32;
        let line_break = c.lhu(gp.wrapping_add(GP_LINE_BREAK)) as u16;
        loop {
            let ch = c.lhu(p) as u16;
            let next = c.lhu(p.wrapping_add(2)) as u16;
            if ch == line_break && next == ch {
                p = p.wrapping_add(4);
                count = count.wrapping_add(1);
            } else {
                p = p.wrapping_add(2);
                if ch == 0x0d {
                    count = count.wrapping_add(1);
                }
            }
            if c.lhu(p) == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, COUNT_LINES_BACK_EDGE);
            }
        }
    }
    let signed = (count as u8 as i8) as i32;
    signed as u32
}

// --- UIText_GetCachedSize (0x3a10f0). ----------------------------------------------------------

/// `int UIText_GetCachedSize(UIText* self)` (0x3a10f0): return the cached size at `+0xa8`,
/// refreshing first through v-table slot `vt+0x80` when the wide string at `+0xb4` is null or bit
/// 2 of `+0x14` is clear.
pub fn ui_text_get_cached_size(c: &mut Cpu, this: u32) -> R<u32> {
    let text = c.lw(this.wrapping_add(TEXT_WIDE_STRING));
    let refresh = if text == 0 {
        true
    } else {
        let flags = rd32(c, this.wrapping_add(TEXT_FLAGS14));
        (flags >> 2) & 1 == 0
    };
    if refresh {
        let vt = rd32(c, this.wrapping_add(TEXT_VTABLE));
        let at = vt.wrapping_add(TEXT_REFRESH_SLOT);
        let delta = c.lh(at) as u32;
        let target = rd32(c, at.wrapping_add(4));
        let a0 = sx(this.wrapping_add(delta)) as u64;
        call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(rd32(c, this.wrapping_add(TEXT_LINE_COUNT)))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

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

fn a_ui_text_free_strings(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_free_strings(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ui_text_get_owned_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_text_get_owned_string(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ui_text_get_id_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_text_get_id_string(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_c_ui_text_scroll_get_font(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ui_text_scroll_get_font(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_c_ui_text_scroll_set_nav_buttons(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let enabled = (arg(c, 1) & 0xff) != 0;
    let v = c_ui_text_scroll_set_nav_buttons(c, arg(c, 0), enabled);
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_cuit_ext_scroll_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cuit_ext_scroll_handle_input(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_c_ui_text_scroll_grow_lines(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_text_scroll_grow_lines(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_c_ui_text_scroll_add_line(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_text_scroll_add_line(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_text_scroll_replace_wide_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_scroll_replace_wide_string(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ui_text_scroll_get_line(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ui_text_scroll_get_line(c, arg(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ui_vector_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_vector_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_text_count_lines(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_text_count_lines(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ui_text_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_render(c, arg64(c, 0), farg(c, 0), farg(c, 1));
    done_void(c, ra, r);
}

fn a_ui_text_get_cached_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_get_cached_size(c, arg(c, 0));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_0b38, a_ui_text_free_strings, "UIText_FreeStrings"),
    (
        0x003a_0c00,
        a_ui_text_get_owned_string,
        "UIText_GetOwnedString",
    ),
    (0x003a_0c28, a_ui_text_get_id_string, "UIText_GetIdString"),
    (
        0x003a_12d0,
        a_c_ui_text_scroll_get_font,
        "cUITextScroll_GetFont",
    ),
    (
        0x003a_1310,
        a_c_ui_text_scroll_set_nav_buttons,
        "cUITextScroll_SetNavButtons",
    ),
    (
        0x003a_13e0,
        a_cuit_ext_scroll_handle_input,
        "cUITextScroll_HandleInput",
    ),
    (
        0x003a_1958,
        a_c_ui_text_scroll_grow_lines,
        "cUITextScroll_GrowLines",
    ),
    (
        0x003a_1bf8,
        a_c_ui_text_scroll_add_line,
        "cUITextScroll_AddLine",
    ),
    (
        0x003a_1cf0,
        a_ui_text_scroll_replace_wide_string,
        "cUITextScroll_ReplaceWideString",
    ),
    (
        0x003a_2068,
        a_c_ui_text_scroll_get_line,
        "cUITextScroll_GetLine",
    ),
    (0x003a_32f0, a_ui_vector_dtor, "UIVector_dtor"),
    (0x003a_05e8, a_ui_text_render, "UIText_Render"),
    (0x003a_0b90, a_ui_text_count_lines, "UIText_CountLines"),
    (
        0x003a_10f0,
        a_ui_text_get_cached_size,
        "UIText_GetCachedSize",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uitext`).
    const GATE: u32 = DATA + 0x40c0;
    const MAGIC: u32 = 0x5e28_000f;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX + 0x000;
    const CFG: u32 = FIX + 0x100;

    // `CFG` words for the gated fake callees.
    const CFG_ALLOC_RET: u32 = 0x00;
    const CFG_MEMCPY_RET: u32 = 0x08;
    const CFG_FREE_RET: u32 = 0x10;
    const CFG_LEN_RET: u32 = 0x18;
    const CFG_CPY_RET: u32 = 0x20;
    const CFG_GROW_RET: u32 = 0x28;
    const CFG_CLEAR_RET: u32 = 0x30;
    const CFG_SETWIDE_RET: u32 = 0x38;
    const CFG_GETFONT_RET: u32 = 0x40;
    const CFG_DTOR_RET: u32 = 0x48;
    const CFG_PRESS_UP: u32 = 0x50;
    const CFG_PRESS_DOWN: u32 = 0x58;
    const CFG_KEY_UP: u32 = 0x60;
    const CFG_KEY_DOWN: u32 = 0x64;
    const CFG_MEMCPY_MUT_ADDR: u32 = 0x68;
    const CFG_MEMCPY_MUT_VAL: u32 = 0x6c;
    const CFG_CPY_MUT_ADDR: u32 = 0x70;
    const CFG_CPY_MUT_VAL: u32 = 0x74;

    const FAKE_KEY: u32 = fakes::FAKE + 0x100;
    const FAKE_REFRESH: u32 = fakes::FAKE + 0x200;

    const THIS: u32 = FIX + 0x1000;
    const LINES_ARR: u32 = FIX + 0x2000;
    const STRING: u32 = FIX + 0x3000;
    const AUX_VT: u32 = FIX + 0x4000;
    const AUX_OBJ: u32 = FIX + 0x5000;
    const AUX_OBJ2: u32 = FIX + 0x6000;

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

    /// Custom miss hook: the input key query at [`FAKE_KEY`] answers the fixture's configured
    /// whole `v0` for the key byte in `a1`; every other miss is the ordinary boundary fake.
    fn miss_hook(c: &mut Cpu, target: u32) {
        if target == FAKE_KEY {
            let key = c.g[A1][0] as u8;
            let ra = c.g[RA][0] as u32;
            fakes::fake(c, target, ra);
            let up_key = c.bus.read32(CFG + CFG_KEY_UP) as u8;
            let v = if key == up_key {
                c.bus.read64(CFG + CFG_PRESS_UP)
            } else {
                c.bus.read64(CFG + CFG_PRESS_DOWN)
            };
            c.g[V0][0] = v;
        } else {
            fakes::fake_call(c, target);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, prev_cell(fake_free), ssx3_ee::s10::f_00317e98__generated);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_FREE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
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

    fn fake_ustr_len(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                prev_cell(fake_ustr_len),
                ssx3_ee::s14::f_003dbca0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_LEN_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ustr_cpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                prev_cell(fake_ustr_cpy),
                ssx3_ee::s14::f_003dbe20__generated,
            );
        }
        let at = c.bus.read32(CFG + CFG_CPY_MUT_ADDR);
        if at != 0 {
            let v = c.bus.read32(CFG + CFG_CPY_MUT_VAL);
            c.bus.write32(at, v);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_CPY_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_grow_lines(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                prev_cell(fake_grow_lines),
                ssx3_ee::s13::f_003a1958__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_GROW_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_clear_lines(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                prev_cell(fake_clear_lines),
                ssx3_ee::s13::f_003a18c0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_CLEAR_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_wide(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                prev_cell(fake_set_wide),
                ssx3_ee::s13::f_003a1d30__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SETWIDE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_font_input(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                prev_cell(fake_get_font_input),
                ssx3_ee::s13::f_003a12d0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_GETFONT_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_uiobject_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                prev_cell(fake_uiobject_dtor),
                ssx3_ee::s13::f_0039fc48__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_DTOR_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_alloc,
            prev_cell(fake_alloc),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
            fake_free,
            prev_cell(fake_free),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
            fake_memcpy,
            prev_cell(fake_memcpy),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DBCA0),
            fake_ustr_len,
            prev_cell(fake_ustr_len),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DBE20),
            fake_ustr_cpy,
            prev_cell(fake_ustr_cpy),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A1958),
            fake_grow_lines,
            prev_cell(fake_grow_lines),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A18C0),
            fake_clear_lines,
            prev_cell(fake_clear_lines),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A1D30),
            fake_set_wide,
            prev_cell(fake_set_wide),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A12D0),
            fake_get_font_input,
            prev_cell(fake_get_font_input),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FC48),
            fake_uiobject_dtor,
            prev_cell(fake_uiobject_dtor),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x100 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..(0x20 / 8) {
            put64(c, RESULT + 8 * i, 0);
        }
        arm(c);
        c.hooks.miss = miss_hook;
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

    // --- UIText_FreeStrings. -------------------------------------------------------------------
    // Branches: both buffers null (no calls), either buffer non-null (one free), both non-null
    // (two frees); the line count at +0xa8 clears and each freed field clears after its call.

    pair!(
        old_free_strings,
        new_free_strings,
        ssx3_ee::s13::f_003a0b38__generated,
        a_ui_text_free_strings
    );

    #[test]
    fn ui_text_free_strings_boundary() {
        const ENTRY: u32 = 0x003a_0b38;
        fakes::boundary(old_free_strings, new_free_strings, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = THIS;
            fill(c, &mut r, this, 0x100 / 4);
            let lines = match seed % 4 {
                1 | 3 => FIX + 0x8000,
                2 => 0x8000_0000 | (FIX + 0x8000),
                _ => 0,
            };
            let wide = match seed % 4 {
                2 | 3 => FIX + 0x8100,
                1 => 0x8000_0000 | (FIX + 0x8100),
                _ => 0,
            };
            put32(c, this + TEXT_LINES, lines);
            put32(c, this + TEXT_WIDE_STRING, wide);
            put64(c, CFG + CFG_FREE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        });
    }

    // --- UIText_GetOwnedString. ----------------------------------------------------------------
    // Branches: flags bit 3 set (null) and clear (the word at +0xb4, including a negative sign
    // bit, sign-extended by the adapter).

    pair!(
        old_get_owned,
        new_get_owned,
        ssx3_ee::s13::f_003a0c00__generated,
        a_ui_text_get_owned_string
    );

    #[test]
    fn ui_text_get_owned_string_boundary() {
        const ENTRY: u32 = 0x003a_0c00;
        fakes::boundary_mapped(
            old_get_owned,
            new_get_owned,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = THIS;
                fill(c, &mut r, this, 0x100 / 4);
                let flags = if seed % 2 == 0 {
                    r.next_u32() & !(1 << 3)
                } else {
                    r.next_u32() | (1 << 3)
                };
                put32(c, this + TEXT_FLAGS, flags);
                let word = match seed % 4 {
                    0 => r.next_u32(),
                    1 => 0x8000_0000 | r.next_u32(),
                    _ => r.next_u32(),
                };
                put32(c, this + TEXT_WIDE_STRING, word);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIText_GetIdString. -------------------------------------------------------------------
    // Branches: flags bit 3 clear (null) and set (the word at +0xb4).

    pair!(
        old_get_id,
        new_get_id,
        ssx3_ee::s13::f_003a0c28__generated,
        a_ui_text_get_id_string
    );

    #[test]
    fn ui_text_get_id_string_boundary() {
        const ENTRY: u32 = 0x003a_0c28;
        fakes::boundary_mapped(
            old_get_id,
            new_get_id,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = THIS;
                fill(c, &mut r, this, 0x100 / 4);
                let flags = if seed % 2 == 0 {
                    r.next_u32() & !(1 << 3)
                } else {
                    r.next_u32() | (1 << 3)
                };
                put32(c, this + TEXT_FLAGS, flags);
                put32(c, this + TEXT_WIDE_STRING, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cUITextScroll_GetFont. -----------------------------------------------------------------
    // Branches: missing owner (`p == 0`) returns null, present owner returns the entry at
    // `base + ((flags >> 1) & 3) * 12 + 0xc` for all four indices.

    pair!(
        old_get_font,
        new_get_font,
        ssx3_ee::s13::f_003a12d0__generated,
        a_c_ui_text_scroll_get_font
    );

    #[test]
    fn c_ui_text_scroll_get_font_boundary() {
        const ENTRY: u32 = 0x003a_12d0;
        fakes::boundary_mapped(
            old_get_font,
            new_get_font,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = THIS;
                let engine = AUX_OBJ;
                let table = AUX_OBJ + 0x100;
                let owner = AUX_OBJ + 0x200;
                let entries = AUX_OBJ + 0x300;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, AUX_OBJ, 0x400 / 4);
                put32(c, this + SCROLL_ENGINE, engine);
                put32(c, engine + ENGINE_TABLE, table);
                put32(
                    c,
                    table + TABLE_OWNER,
                    if seed % 4 == 0 { 0 } else { owner },
                );
                put32(c, owner + OWNER_ENTRIES, entries);
                for k in 0..4u32 {
                    put32(c, entries + k * 12 + 0xc, r.next_u32());
                }
                let flags = (r.next_u32() & !0x6) | ((seed as u32 % 4) << 1);
                put32(c, this + SCROLL_FLAGS, flags);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cUITextScroll_SetNavButtons. ----------------------------------------------------------
    // Branches: low byte of `a1` zero (even with nonzero high bits) writes `0..3`, nonzero writes
    // `4..7`; the live `v0` (1 or 7) is compared.

    pair!(
        old_set_nav,
        new_set_nav,
        ssx3_ee::s13::f_003a1310__generated,
        a_c_ui_text_scroll_set_nav_buttons
    );

    #[test]
    fn c_ui_text_scroll_set_nav_buttons_boundary() {
        const ENTRY: u32 = 0x003a_1310;
        fakes::boundary_mapped(
            old_set_nav,
            new_set_nav,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = THIS;
                fill(c, &mut r, this, 0x100 / 4);
                let low = match seed % 4 {
                    0 | 1 => 0u32,
                    2 => 1 + (seed as u32 % 7),
                    _ => 0x80 + (seed as u32 % 0x40),
                };
                let high = if seed % 4 == 0 {
                    full64(&mut r) & 0xffff_ffff_0000_0000
                } else if seed % 4 == 1 {
                    0
                } else {
                    full64(&mut r)
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high | low as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cUITextScroll_HandleInput. ------------------------------------------------------------
    // Branches: GetFont null; flags bit 0 set (cursor) vs clear (scroll); up/down/neither key
    // results; cursor up cur == 0 vs nonzero; cursor down at/above count - 1 vs below (and count
    // 0); cursor visibility delta < 0, 0 <= delta < rows, delta >= rows, and negative rows;
    // scroll up top == 0 vs nonzero; scroll down unpressed (return 0); scroll down clamped vs
    // stored; whole-register v0 checks via high-word-only key results; sign-extended key bytes.

    pair!(
        old_handle_input,
        new_handle_input,
        ssx3_ee::s13::f_003a13e0__generated,
        a_cuit_ext_scroll_handle_input
    );

    #[test]
    fn cuit_ext_scroll_handle_input_boundary() {
        const ENTRY: u32 = 0x003a_13e0;
        fakes::boundary(old_handle_input, new_handle_input, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = THIS;
            let input = AUX_OBJ;
            let vt = AUX_VT;
            let font = AUX_OBJ2;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, input, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            fill(c, &mut r, font, 0x80 / 4);

            let case = seed % 16;
            let signed_keys = (seed / 16) % 2 == 1;
            let (key_up, key_down) = if signed_keys {
                (0x80u8, 0x81u8)
            } else {
                (1u8, 2u8)
            };
            put32(c, CFG + CFG_KEY_UP, key_up as u32);
            put32(c, CFG + CFG_KEY_DOWN, key_down as u32);

            let (mode, cur, top, count, up, down) = match case {
                0 => (1u32, 0u32, 0u32, 9u32, false, false),
                1 => (1, 0, 0, 9, true, false),
                2 => (1, 5, 0, 9, true, false),
                3 => (1, 9, 0, 10, false, true),
                4 => (1, 3, 0, 10, false, true),
                5 => (1, 0, 0, 0, false, true),
                6 => (1, 1, 3, 9, false, false),
                7 => (1, 5, 3, 9, false, false),
                8 => (1, 10, 1, 12, false, false),
                9 => (0, 0, 0, 9, true, false),
                10 => (0, 0, 4, 9, true, false),
                11 => (0, 0, 4, 9, false, false),
                12 => (0, 0, 2, 9, false, true),
                13 => (0, 0, 4, 9, false, true),
                14 => (0, 0, 0, 0, false, true),
                _ => (1, 0, 0, 9, false, false),
            };
            let font_missing = case == 0;
            if font_missing {
                put64(c, CFG + CFG_GETFONT_RET, 0);
            } else {
                let high = if case % 3 == 0 {
                    high_bits(&mut r, seed)
                } else {
                    0
                };
                put64(c, CFG + CFG_GETFONT_RET, high | font as u64);
            }
            let up_val = if up {
                match (seed / 3) % 3 {
                    0 => 1u64,
                    1 => 0x1_0000_0000u64,
                    _ => 0xdead_beef_0000_0001u64,
                }
            } else {
                0
            };
            let down_val = if down {
                match (seed / 5) % 3 {
                    0 => 1u64,
                    1 => 0x1_0000_0000u64,
                    _ => 0xdead_beef_0000_0001u64,
                }
            } else {
                0
            };
            put64(c, CFG + CFG_PRESS_UP, up_val);
            put64(c, CFG + CFG_PRESS_DOWN, down_val);

            let flags = (r.next_u32() & !1) | mode;
            put32(c, this + SCROLL_FLAGS, flags);
            c.bus.write8(this + SCROLL_KEY_UP, key_up);
            c.bus.write8(this + SCROLL_KEY_DOWN, key_down);
            put16(c, this + SCROLL_CURSOR, cur as u16);
            put16(c, this + SCROLL_TOP, top as u16);
            put16(c, this + SCROLL_COUNT, count as u16);

            // Rows: font height is an integer word converted by cvt.s.w; scale and box height
            // are raw floats. Default rows 5, case 15 rows -5.
            let (height_word, self_scale, box_height) = if case == 15 {
                (0u32, 1.0f32.to_bits(), (-15.0f32).to_bits())
            } else {
                (0u32, 1.0f32.to_bits(), 15.0f32.to_bits())
            };
            put32(c, font + FONT_HEIGHT, height_word);
            put32(c, font + FONT_SCALE, 1.0f32.to_bits());
            put32(c, this + SCROLL_SCALE, self_scale);
            put32(c, this + SCROLL_HEIGHT, box_height);

            let vt_delta = delta_for(seed / 7 + 1, &mut r);
            put16(c, vt + INPUT_SLOT_DELTA, vt_delta as u16);
            put32(c, vt + INPUT_SLOT_FUNC, FAKE_KEY);
            put32(c, input + INPUT_VTABLE, vt);

            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | input as u64;
        });
    }

    // --- cUITextScroll_GrowLines. --------------------------------------------------------------
    // Branches: old array null (allocator only) vs non-null (memcpy, zero new slot, free); old
    // count 0, small and 0xffff (size wraps to 0, memcpy length 0x3fffc); the reload of +0xbc
    // after memcpy sees the fake's zeroing mutation on some seeds (free skipped).

    pair!(
        old_grow_lines,
        new_grow_lines,
        ssx3_ee::s13::f_003a1958__generated,
        a_c_ui_text_scroll_grow_lines
    );

    #[test]
    fn c_ui_text_scroll_grow_lines_boundary() {
        const ENTRY: u32 = 0x003a_1958;
        fakes::boundary(old_grow_lines, new_grow_lines, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = THIS;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, LINES_ARR, 0x100 / 4);
            let old_count = match seed % 4 {
                0 => 0u32,
                1 => (seed / 4 % 5) as u32,
                2 => 0xffff,
                _ => (seed / 4 % 6) as u32,
            };
            let old_arr = if seed % 2 == 0 {
                0
            } else if seed % 8 == 7 {
                0x8000_0000 | LINES_ARR
            } else {
                LINES_ARR
            };
            put16(c, this + SCROLL_COUNT, old_count as u16);
            put32(c, this + SCROLL_LINES, old_arr);
            let new_low = if old_count == 0xffff {
                FIX
            } else {
                FIX + 0x30000
            };
            put64(
                c,
                CFG + CFG_ALLOC_RET,
                high_bits(&mut r, seed) | new_low as u64,
            );
            put64(c, CFG + CFG_MEMCPY_RET, full64(&mut r));
            put64(c, CFG + CFG_FREE_RET, full64(&mut r));
            if seed % 4 == 3 {
                put32(c, CFG + CFG_MEMCPY_MUT_ADDR, this + SCROLL_LINES);
                put32(c, CFG + CFG_MEMCPY_MUT_VAL, 0);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        });
    }

    // --- cUITextScroll_AddLine. ----------------------------------------------------------------
    // Straight line (no branches): GrowLines index (whole v0, high bits ignored), UStr_Len (whole
    // v0, low word for size), operator_new_named size/tag/flags, UStr_Copy whole arguments, then
    // the re-read array pointer after UStr_Copy (the fake repoints +0xbc on some seeds) and the
    // live `v0` (the loaded array pointer) are compared.

    pair!(
        old_add_line,
        new_add_line,
        ssx3_ee::s13::f_003a1bf8__generated,
        a_c_ui_text_scroll_add_line
    );

    #[test]
    fn c_ui_text_scroll_add_line_boundary() {
        const ENTRY: u32 = 0x003a_1bf8;
        fakes::boundary(old_add_line, new_add_line, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = THIS;
            let strp = STRING;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, LINES_ARR, 0x100 / 4);
            fill(c, &mut r, strp, 0x100 / 4);
            put32(c, this + SCROLL_LINES, LINES_ARR);
            let index = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => 3,
                _ => (seed / 4 % 5) as u32,
            };
            put64(
                c,
                CFG + CFG_GROW_RET,
                high_bits(&mut r, seed) | index as u64,
            );
            let len = (seed / 3 % 8) as u32;
            put64(
                c,
                CFG + CFG_LEN_RET,
                high_bits(&mut r, seed / 2) | len as u64,
            );
            put64(
                c,
                CFG + CFG_ALLOC_RET,
                full64(&mut r) | (FIX + 0x10000) as u64,
            );
            put64(c, CFG + CFG_CPY_RET, full64(&mut r));
            if seed % 3 == 0 {
                put32(c, CFG + CFG_CPY_MUT_ADDR, this + SCROLL_LINES);
                put32(c, CFG + CFG_CPY_MUT_VAL, LINES_ARR.wrapping_add(0x40));
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | strp as u64;
        });
    }

    // --- cUITextScroll_ReplaceWideString. ------------------------------------------------------
    // Straight line: ClearLines with the whole self, SetWideString with whole self/string, and
    // the live `v0` from SetWideString.

    pair!(
        old_replace_wide,
        new_replace_wide,
        ssx3_ee::s13::f_003a1cf0__generated,
        a_ui_text_scroll_replace_wide_string
    );

    #[test]
    fn ui_text_scroll_replace_wide_string_boundary() {
        const ENTRY: u32 = 0x003a_1cf0;
        fakes::boundary(old_replace_wide, new_replace_wide, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = THIS;
            let strp = STRING;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, strp, 0x100 / 4);
            put64(c, CFG + CFG_CLEAR_RET, full64(&mut r));
            put64(c, CFG + CFG_SETWIDE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | strp as u64;
        });
    }

    // --- cUITextScroll_GetLine. -----------------------------------------------------------------
    // Branches: array null; negative 64-bit index (including high-word-only negative); index at
    // or above the 16-bit count (including non-canonical positive high words); valid indices.

    pair!(
        old_get_line,
        new_get_line,
        ssx3_ee::s13::f_003a2068__generated,
        a_c_ui_text_scroll_get_line
    );

    #[test]
    fn c_ui_text_scroll_get_line_boundary() {
        const ENTRY: u32 = 0x003a_2068;
        fakes::boundary_mapped(
            old_get_line,
            new_get_line,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = THIS;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, LINES_ARR, 0x40 / 4);
                put32(
                    c,
                    this + SCROLL_LINES,
                    if seed % 8 == 0 { 0 } else { LINES_ARR },
                );
                let count = (seed / 8 % 5) as u16;
                put16(c, this + SCROLL_COUNT, count);
                let index = match seed % 8 {
                    0 => 0u64,
                    1 => 0x8000_0000_0000_0000u64,
                    2 => u64::MAX,
                    3 => 0x0000_0001_0000_0000u64 | 0,
                    4 => count as u64 + 1,
                    5 => count as u64,
                    6 => 0,
                    _ => (seed / 8 % 4) as u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = index;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIVector_dtor. ------------------------------------------------------------------------
    // Branches: each of the five buffer fields (`+0x7c..+0x8c`) null vs non-null (all 32 masks
    // across seeds); vtable stored at +8; base destructor gets both whole incoming registers.

    pair!(
        old_vector_dtor,
        new_vector_dtor,
        ssx3_ee::s13::f_003a32f0__generated,
        a_ui_vector_dtor
    );

    #[test]
    fn ui_vector_dtor_boundary() {
        const ENTRY: u32 = 0x003a_32f0;
        fakes::boundary(old_vector_dtor, new_vector_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = THIS;
            fill(c, &mut r, this, 0x100 / 4);
            let mask = seed & 0x1f;
            for (i, off) in VECTOR_FIELDS.iter().enumerate() {
                let ptr = if mask & (1 << i) != 0 {
                    FIX + 0x8000 + (i as u32) * 0x100
                } else {
                    0
                };
                put32(c, this + *off, ptr);
            }
            put64(c, CFG + CFG_FREE_RET, full64(&mut r));
            put64(c, CFG + CFG_DTOR_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- UIText_CountLines. --------------------------------------------------------------------
    // Branches: null text; empty text (one line); plain characters; doubled line-break pairs;
    // lone line-break followed by a non-zero / by NUL (carriage branch when line-break is 13);
    // carriage returns; mixed runs; 130 doubled pairs (count 131 wraps its low byte to -125 by
    // the sign-extended byte return).

    pair!(
        old_count_lines,
        new_count_lines,
        ssx3_ee::s13::f_003a0b90__generated,
        a_ui_text_count_lines
    );

    #[test]
    fn ui_text_count_lines_boundary() {
        const ENTRY: u32 = 0x003a_0b90;
        fakes::boundary_mapped(
            old_count_lines,
            new_count_lines,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = THIS;
                let text = STRING;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, text, 0x400 / 4);
                let pattern = seed % 12;
                let lb = [0x0a_u16, 0x0d, 0x61, 0x80][((seed / 12) % 4) as usize];
                put16(c, GAME_GP.wrapping_add(GP_LINE_BREAK), lb);
                let mut words: Vec<u16> = Vec::new();
                match pattern {
                    0 => {
                        // null text pointer
                    }
                    1 => {}
                    2 => words.extend_from_slice(&[0x61, 0x62, 0x63]),
                    3 => words.extend_from_slice(&[lb, lb]),
                    4 => words.extend_from_slice(&[lb, 0x62]),
                    5 => words.push(0x0d),
                    6 => words.extend_from_slice(&[0x0d, 0x0d]),
                    7 => words.extend_from_slice(&[lb, lb, 0x0d, 0x61]),
                    8 => words.extend_from_slice(&[0x61, 0x0d, 0x62]),
                    9 => words.push(lb),
                    10 => {
                        for _ in 0..130 {
                            words.push(lb);
                            words.push(lb);
                        }
                    }
                    _ => {
                        for _ in 0..10 {
                            words.push(lb);
                            words.push(0x62);
                        }
                    }
                }
                let ptr = if pattern == 0 { 0 } else { text };
                put32(c, this + TEXT_WIDE_STRING, ptr);
                if pattern != 0 {
                    for (i, ch) in words.iter().enumerate() {
                        put16(c, text + 2 * i as u32, *ch);
                    }
                    put16(c, text + 2 * words.len() as u32, 0);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIText_GetCachedSize. -----------------------------------------------------------------
    // Branches: wide string null (refresh); wide string present with bit 2 of +0x14 clear
    // (refresh); present with bit 2 set (no refresh); signed slot delta and whole cached value.

    pair!(
        old_get_cached_size,
        new_get_cached_size,
        ssx3_ee::s13::f_003a10f0__generated,
        a_ui_text_get_cached_size
    );

    #[test]
    fn ui_text_get_cached_size_boundary() {
        const ENTRY: u32 = 0x003a_10f0;
        fakes::boundary(old_get_cached_size, new_get_cached_size, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = THIS;
            let vt = AUX_VT;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, vt, 0x100 / 4);
            put32(c, this + TEXT_VTABLE, vt);
            let mode = seed % 3;
            put32(
                c,
                this + TEXT_WIDE_STRING,
                if mode == 0 { 0 } else { FIX + 0x8000 },
            );
            let flags = if mode == 1 {
                r.next_u32() & !(1 << 2)
            } else {
                r.next_u32() | (1 << 2)
            };
            put32(c, this + TEXT_FLAGS14, flags);
            put32(c, this + TEXT_LINE_COUNT, r.next_u32());
            let delta = delta_for(seed / 3 + 1, &mut r);
            put16(c, vt + TEXT_REFRESH_SLOT, delta as u16);
            put32(c, vt + TEXT_REFRESH_SLOT + 4, FAKE_REFRESH);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        });
    }

    // --- UIText_Render. ------------------------------------------------------------------------
    // `Font_MeasureTextW` (0x3921f0) and `UIObject_ApplyAlignment` (0x39feb8) run as the real
    // generated bodies on the old side and are folded (the typed side computes both in Rust);
    // `UIText_GetFont`, `Font_GetCharWidth`, the sprintf, the draw call, the allocator calls and
    // the v-table refresh are fakes compared by their arguments (`f12`/`f13` only for the draw
    // call: the other callees take no floats, so their float residue is normalised).
    // Branches: built and unbuilt text (refresh call, null text); owner chain with the override
    // word absent, clear and set (the `W` buffer: widths giving zero, small, over-limit and
    // negative counts; a null font from the override probe and from the draw probe); the
    // highlight, off and normal colours (flags14 bits 3/5, flags bits 4/5); the shadow with and
    // without bit 2; all 64 alignment words; zero, negative and one to four lines; the formatted
    // path (flags bit 6 with two or more lines: null and non-null allocation, whole-register
    // pointers); lines through the override. Not reproduced: the stack frame and saved registers.

    const GATE_R: u32 = DATA + 0x40c8;
    const MAGIC_R: u32 = 0x5e47_0001;
    const CFG_FONT_RET: u32 = 0x80;
    const CFG_CHARW: u32 = 0x88;

    const RV_VT: u32 = FIX + 0x7000;
    const RV_OWNER: u32 = FIX + 0x7100;
    const RV_TABLE: u32 = FIX + 0x7200;
    const RV_HOLDER: u32 = FIX + 0x7300;
    const RV_LOC: u32 = FIX + 0x7400;
    const RV_GRMAN: u32 = FIX + 0x7500;
    const RV_STATE: u32 = FIX + 0x7600;
    const RV_FONT: u32 = FIX + 0x8000;
    const RV_GLYPHS: u32 = FIX + 0x8100;
    const RV_TEXTS: u32 = FIX + 0x9000;
    const RV_BUF: u32 = FIX + 0xa000;

    fn pick<T: Copy>(list: &[T], n: u32) -> T {
        list[n as usize % list.len()]
    }

    fn fake_ui_get_font(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fakes::fall_back(
                c,
                prev_cell(fake_ui_get_font),
                ssx3_ee::s13::f_003a04f0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_FONT_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_char_width(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fakes::fall_back(
                c,
                prev_cell(fake_char_width),
                ssx3_ee::s13::f_00392ba8__generated,
            );
        }
        c.f[0] = c.bus.read32(CFG + CFG_CHARW);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fakes::fall_back(
                c,
                prev_cell(fake_sprintf),
                ssx3_ee::s08::f_002c2718__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw_text(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fakes::fall_back(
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
            return fakes::fall_back(
                c,
                prev_cell(fold_measure),
                ssx3_ee::s12::f_003921f0__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s12::f_003921f0__generated);
    }

    fn fold_align(c: &mut Cpu) {
        if c.bus.read32(GATE_R) != MAGIC_R {
            return fakes::fall_back(
                c,
                prev_cell(fold_align),
                ssx3_ee::s13::f_0039feb8__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s13::f_0039feb8__generated);
    }

    fn arm_render(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A04F0),
            fake_ui_get_font,
            prev_cell(fake_ui_get_font),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_00392BA8),
            fake_char_width,
            prev_cell(fake_char_width),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2718),
            fake_sprintf,
            prev_cell(fake_sprintf),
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
        if args[0] as u32 != FONT_DRAW_TEXT_W && (args[5] != 0 || args[6] != 0) {
            let mut a = *args;
            a[5] = 0;
            a[6] = 0;
            fakes::Map::As(a)
        } else {
            fakes::Map::Keep
        }
    }

    /// A font with a six-glyph table (direct glyphs 0x40..0x42, searched 0x70/0x90/0xb0).
    fn render_font(c: &mut Cpu, r: &mut Rng, seed: u32) {
        for i in 0..0x40u32 {
            put32(c, RV_FONT + 4 * i, r.next_u32());
        }
        for offset in 0..0x100 {
            c.bus.write8(RV_GLYPHS + offset, 0);
        }
        put32(c, RV_FONT, 6);
        put32(c, RV_FONT + 4, RV_GLYPHS);
        put32(
            c,
            RV_FONT + 8,
            if seed / 3 % 2 == 0 {
                0
            } else {
                RV_GLYPHS + 5 * 12
            },
        );
        put32(c, RV_FONT + 0x0c, 0x40);
        put32(c, RV_FONT + 0x10, 0x42);
        put32(c, RV_FONT + 0x14, 6 + seed / 2 % 12);
        let scales = [
            0x3f80_0000u32,
            0x3f00_0001,
            0x4000_0000,
            0x3fc0_0000,
            0,
            0xbf80_0000,
        ];
        put32(c, RV_FONT + 0x30, pick(&scales, seed / 5));
        put32(c, RV_FONT + 0x34, pick(&scales, seed / 7 + 1));
        for (i, code) in [0x40u16, 0x41, 0x42, 0x70, 0x90, 0xb0]
            .into_iter()
            .enumerate()
        {
            let g = RV_GLYPHS + 12 * i as u32;
            put16(c, g, code);
            c.bus.write8(g + 2, 6 + i as u8);
            c.bus.write8(g + 3, 10 + i as u8);
            c.bus.write8(g + 8, 5 + i as u8);
            c.bus.write8(g + 9, (-3i8) as u8);
            c.bus.write8(g + 10, (-5i8) as u8);
        }
    }

    /// Wide string `slot`: a few characters of the font, NUL-terminated.
    fn render_string(c: &mut Cpu, at: u32, seed: u32) {
        let chars = [0x41u16, 0x40, 0x20, 0x42, 0x70, 0x90, 0xb0, 0x80, 0xff];
        let length = seed % 6;
        for k in 0..length {
            put16(c, at + 2 * k, pick(&chars, seed / 3 + k * 5));
        }
        put16(c, at + 2 * length, 0);
    }

    #[test]
    fn ui_text_render_boundary() {
        const ENTRY: u32 = 0x003a_05e8;
        fakes::boundary_mapped(
            ssx3_ee::s13::f_003a05e8__generated,
            a_ui_text_render,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                arm_render(c);
                let this = THIS;
                fill(c, &mut r, this, 0x100 / 4);
                render_font(c, &mut r, seed);
                // The fonts' shadow offsets are measured after the render sets them; the
                // default offset (`gp + 0x2970`) takes both signs.
                let gp = GAME_GP;
                put32(
                    c,
                    gp + 0x2970,
                    pick(&[0x3f80_0000u32, 0xbf80_0000, 0, 0x4000_0000], seed / 11),
                );
                put32(
                    c,
                    gp + 0x2974,
                    pick(&[0xbf80_0000u32, 0x3f00_0000, 0, 0x4040_0000], seed / 13),
                );
                put32(c, gp - 0x854, RV_GRMAN);
                put32(c, RV_GRMAN + 0xe84, RV_STATE);
                put32(c, RV_STATE + 8, r.next_u32());

                // The string rows and their pointers.
                for i in 0..4u32 {
                    render_string(c, RV_TEXTS + 0x100 * i, seed + 7 * i);
                    put32(c, LINES_ARR + 4 * i, RV_TEXTS + 0x100 * i);
                }
                render_string(c, RV_BUF, seed / 2 + 3);
                put32(
                    c,
                    this + TEXT_WIDE_STRING,
                    if seed % 13 == 0 { 0 } else { RV_TEXTS },
                );
                put32(c, this + TEXT_LINES, LINES_ARR);
                let counts = [1i32, 2, 3, 2, 1, 0, -1, 4, 2, 3];
                put32(c, this + TEXT_LINE_COUNT, pick(&counts, seed / 3) as u32);

                // The v-table refresh slot and the owner chain.
                put32(c, this + TEXT_VTABLE, RV_VT);
                let delta = delta_for(seed / 3 + 1, &mut r);
                put16(c, RV_VT + TEXT_REFRESH_SLOT, delta as u16);
                put32(c, RV_VT + TEXT_REFRESH_SLOT + 4, FAKE_REFRESH);
                put32(c, this + R_OWNER, RV_OWNER);
                put32(c, RV_OWNER + ENGINE_TABLE, RV_TABLE);
                put32(c, RV_TABLE + TABLE_OWNER, RV_HOLDER);
                let loc_mode = seed % 3;
                put32(
                    c,
                    RV_HOLDER + R_LOC_FIELD,
                    if loc_mode == 0 { 0 } else { RV_LOC },
                );
                put32(
                    c,
                    RV_LOC,
                    if loc_mode == 2 {
                        r.next_u32() | (1 << 27)
                    } else {
                        r.next_u32() & !(1 << 27)
                    },
                );

                // Flags: built, colours, alignment (all 64 words), shadow, formatted lines.
                let built = if seed % 2 == 0 { 1u32 << 2 } else { 0 };
                let bits14 = (seed / 4 % 2) << 3 | (seed / 8 % 2) << 5;
                let align = seed.wrapping_mul(5) & 0x3f;
                let flags14 = (r.next_u32() & !((1 << 2) | (1 << 3) | (1 << 5) | (0x3f << 13)))
                    | built
                    | bits14
                    | (align << 13);
                put32(c, this + TEXT_FLAGS14, flags14);
                let flags = (r.next_u32() & !((1 << 2) | (1 << 4) | (1 << 5) | (1 << 6)))
                    | (seed / 16 % 2) << 2
                    | (seed / 32 % 2) << 4
                    | (seed / 64 % 2) << 5
                    | (seed / 3 % 2) << 6;
                put32(c, this + TEXT_FLAGS, flags);

                // Scales, position, box width.
                let scales = [
                    0x3f80_0000u32,
                    0x3f40_0000,
                    0x4000_0000,
                    0x3f00_0000,
                    0,
                    0x3fc0_0000,
                ];
                put32(c, this + R_SCALE_X, pick(&scales, seed / 5));
                put32(c, this + R_SCALE_Y, pick(&scales, seed / 7 + 2));
                let widths = [
                    0x42c8_0000u32,
                    0,
                    0x453b_8000,
                    0x418c_0000,
                    0xc0a0_0000,
                    0x4cbe_bc20,
                ];
                put32(c, this + R_WIDTH, pick(&widths, seed / 9));
                put32(c, this + R_X, r.f32(400.0));
                put32(c, this + R_Y, r.f32(400.0));

                // The fakes' answers.
                let font_ret = match seed % 11 {
                    0 => 0,
                    4 => 0xdead_beef_0000_0000 | RV_FONT as u64,
                    _ => RV_FONT as u64,
                };
                put64(c, CFG + CFG_FONT_RET, font_ret);
                let charws = [0x40c0_0000u32, 0x4120_0000, 0, 0x3f80_0000, 0xc000_0000];
                put32(c, CFG + CFG_CHARW, pick(&charws, seed / 17));
                put64(c, CFG + CFG_LEN_RET, (seed % 9) as u64);
                let alloc = match seed % 7 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000 | RV_BUF as u64,
                    _ => RV_BUF as u64,
                };
                put64(c, CFG + CFG_ALLOC_RET, alloc);
                put64(c, CFG + CFG_FREE_RET, full64(&mut r));

                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.f[12] = r.f32(300.0);
                c.f[13] = r.f32(300.0);
            },
            render_map,
            &[],
        );
    }
}
