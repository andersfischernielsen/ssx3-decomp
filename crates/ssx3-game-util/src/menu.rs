//! `src/util/menu.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-util-menu-1`): the menu item base class (`cMenuItem`), the menu page (`cMenu`: its
//! focus movement, input and item list), the 2D set-up of a menu's draw (`cMenu_preRender` /
//! `cMenu_postRender`), the textured quad and the expanding group's measure.
//!
//! State stays in guest RAM where the register-level code still reads it, through named offsets:
//!
//! - A menu item (`cMenuItem`): the owning menu at `+0`, the flags at `+4` (bit 0 active /
//!   visible, bit 3 locked / disabled), two words at `+8` / `+0xc`, the vtable at `+0x10`.
//! - A menu page (`cMenu`): the item count at `+0`, the selected index at `+4`, a word at `+8`, the
//!   item pointers from `+0xc`, the menu system at `+0x124`, a word at `+0x128`, the vtable at
//!   `+0x12c`.
//! - The group item (`cExpandMenuItem`): the owning page at `+0`, the shown item at `+0x14`, its
//!   own menu from `+0x18` (count at `+0x18`, items from `+0x24`, the menu system at `+0x13c`)
//!   and one rectangle (16 bytes) per item from `+0x14c`.
//!
//! The vtables are gcc 2.9x ones (`{i16 delta; i16; u32 fn}` per slot, `this = obj + delta`): the
//! virtual calls are `gvcall`s, the direct calls (`jal`) and the functions of this file that
//! call each other are `gcall`s by address, so the call logs match the old bodies'. The
//! argument registers the old bodies leave set for a callee are passed on (`delete`'s flag, the
//! row of the colour call, the identity matrix of `SetView1`, ...).
//!
//! Floats: the group's measure adds and compares through [`FpuF32`] in the old operation order
//! (the compare also latches the FCC bit); the quad's coordinates are sums and copies of the
//! rectangle and texture floats, also through [`FpuF32`]. The 2D set-up's float arguments go to
//! the callee in `f12..f17`.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the focus loops, stack frames
//! and saved registers (a buffer a callee fills or reads is lent guest memory,
//! [`ssx3_game_base::scratch::lend`]; the rest are Rust values), the
//! scratch values the old bodies left in registers. The quad's vertices are written word by word
//! (the old body used `sq`, which also rounds an unaligned pointer down; the game's vertex
//! arrays are 16-byte aligned). `MenuSysItem_HandleInput` maps the key codes as the generated
//! body does (the old Rust sent every code below zero to 4).

use crate::abi::{arg, c_lt_s, div, farg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::input::read_input;
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

// A menu item.
const IT_OWNER: u32 = 0x0;
const IT_FLAGS: u32 = 0x4;
const IT_ID: u32 = 0x8;
const IT_ARG: u32 = 0xc;
const IT_VTABLE: u32 = 0x10;
/// `cMenuItem`'s vtable (`D_00486F28`).
const ITEM_VTABLE: u32 = 0x0048_6f28;
const FLAG_ACTIVE: u32 = 0x1;
const FLAG_LOCKED: u32 = 0x8;

// A menu page.
const PG_COUNT: u32 = 0x0;
const PG_SELECTED: u32 = 0x4;
const PG_UNK8: u32 = 0x8;
const PG_ITEMS: u32 = 0xc;
const PG_SYS: u32 = 0x124;
const PG_VTABLE: u32 = 0x12c;
/// `cMenu`'s vtable (`D_00486ED0`).
const PAGE_VTABLE: u32 = 0x0048_6ed0;

// The item vtable's slots (`slot * 8`).
const VT_INPUT: u32 = 2;
const VT_CAN_FOCUS: u32 = 3;
const VT_MEASURE: u32 = 4;
const VT_GAIN_FOCUS: u32 = 6;
const VT_LOSE_FOCUS: u32 = 7;
/// The page vtable's draw-box slot.
const VT_DRAW_BOX: u32 = 8;

// The group item.
const GR_OWNER: u32 = 0x0;
const GR_CURRENT: u32 = 0x14;
const GR_COUNT: u32 = 0x18;
const GR_ITEMS: u32 = 0x24;
const GR_SYS: u32 = 0x13c;
const GR_RECTS: u32 = 0x14c;
/// The extra width of a row that is not the shown one (20.0).
const INDENT: u32 = 0x41a0_0000;

// The graphics manager (`GrMan`, `D_004A289C`).
const GRMAN_PTR: u32 = 0x004a_289c;
/// The draw-state stack's top pointer.
const GM_TOP: u32 = 0xe84;
/// The vtable pointer (an object of delta/function slots).
const GM_VTABLE: u32 = 0x10d8;
const GM_PUSH_VIEWPORT: u32 = 21;
const GM_POP_VIEWPORT: u32 = 22;
const GM_SET_VIEWPORT_ORTHO: u32 = 26;
const GM_PUSH_VIEW: u32 = 31;
const GM_POP_VIEW: u32 = 32;
const GM_SET_VIEW1: u32 = 34;
const GM_RENDER_TRI_STRIP: u32 = 71;
/// A draw state is 0x14 bytes.
const DS_SIZE: u32 = 0x14;
/// `t4mat_Identity`.
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
/// The colour constants of the box draw (`D_004D5380`, `D_004D5390`).
const COLOR_ON: u32 = 0x004d_5380;
const COLOR_OFF: u32 = 0x004d_5390;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// The address of `items[index]` of a page (or group menu) whose item array starts at `items`.
fn slot(items: u32, index: u32) -> u32 {
    items.wrapping_add(index << 2)
}

/// The size of an `sRect` (four floats), the record the measure methods fill.
const RECT_BYTES: u32 = 0x10;

// --- The item. ---------------------------------------------------------------------------------

/// `cMenuItem::cMenuItem(this, id)` (0x2ca258, `MenuSysItem_ctor`): active, with the given id and
/// no argument, `cMenuItem`'s vtable; the owner is left for `addItem`. Returns `item`.
pub fn menu_sys_item_ctor(c: &mut Cpu, item: u32, id: u32) -> u32 {
    wr32(c, item + IT_FLAGS, FLAG_ACTIVE);
    wr32(c, item + IT_VTABLE, ITEM_VTABLE);
    wr32(c, item + IT_ID, id);
    wr32(c, item + IT_ARG, 0);
    item
}

/// The deleting destructors' shared body: republish the vtable at `off`, then `operator delete`
/// when bit 0 of `flags` is set (the callee gets the masked flag in `a1`). Returns what `v0`
/// holds then (the vtable, or the delete's result).
fn deleting_dtor(c: &mut Cpu, this: u32, flags: u32, off: u32, vtable: u32) -> R<u32> {
    let flag = flags & 1;
    wr32(c, this + off, vtable);
    if flag != 0 {
        return ssx3_game_mem::delete::call_builtin_delete_a(c, this);
    }
    Ok(vtable)
}

/// `cMenuItem::~cMenuItem` (0x2ca280, `MenuSysItem_dtor`): vtable at `+0x10`.
pub fn menu_sys_item_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    deleting_dtor(c, this, flags, IT_VTABLE, ITEM_VTABLE)
}

/// `int cMenuItem::input()` (0x2ca2b0, `MenuSysItem_HandleInput`): the base navigation of the
/// current key: Down is `MIR_NextItem` (3), Up `MIR_PrevItem` (4), Cancel (7) `MIR_ExitMenu` (2),
/// Back (8) `MIR_PopMenu` (1), anything else `MIR_Null` (0).
pub fn menu_sys_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    let code = call_item_get_input_code(c, item)?;
    Ok(match code as i32 {
        1 => 3,
        0 => 4,
        7 => 2,
        8 => 1,
        _ => 0,
    })
}

/// `int cMenuItem::canHaveFocus()` (0x2ca320, `MenuSysItem_IsSelectable`): active and not locked.
pub fn menu_sys_item_is_selectable(c: &mut Cpu, item: u32) -> R<u32> {
    if call_item_is_visible(c, item)? == 0 {
        return Ok(0);
    }
    let locked = call_item_is_disabled(c, item)?;
    Ok((locked < 1) as u32)
}

/// `int cMenuItem::isActive()` (0x2ca378, `MenuSysItem_IsVisible`): bit 0 of the flags.
pub fn menu_sys_item_is_visible(c: &mut Cpu, item: u32) -> u32 {
    rd32(c, item + IT_FLAGS) & FLAG_ACTIVE
}

/// `void cMenuItem::setActive(int on)` (0x2ca388, `MenuSysItem_SetVisible`): set or clear bit 0.
/// Returns the new flags.
pub fn menu_sys_item_set_visible(c: &mut Cpu, item: u32, visible: u32) -> u32 {
    let flags = rd32(c, item + IT_FLAGS);
    let flags = if visible == 0 {
        flags & !FLAG_ACTIVE
    } else {
        flags | FLAG_ACTIVE
    };
    wr32(c, item + IT_FLAGS, flags);
    flags
}

/// `int cMenuItem::isLocked()` (0x2ca3b0, `MenuSysItem_IsDisabled`): bit 3 of the flags.
pub fn menu_sys_item_is_disabled(c: &mut Cpu, item: u32) -> u32 {
    rd32(c, item + IT_FLAGS) & FLAG_LOCKED
}

/// `int cMenuItem::getKey()` (0x2ca3e8, `MenuSysItem_GetInputCode`): the menu system's key, the
/// menu system being the item's menu's (`(*this)->MenuSys`).
pub fn menu_sys_item_get_input_code(c: &mut Cpu, item: u32) -> R<u32> {
    let page = rd32(c, item + IT_OWNER);
    let sys = rd32(c, page + PG_SYS);
    call_sys_get_input_code(c, sys)
}

// --- The page. ---------------------------------------------------------------------------------

/// `cMenu::cMenu(this)` (0x2caa58, `MenuSysPage_ctor`): empty list, no selection, no menu system,
/// `cMenu`'s vtable. Returns `page`.
pub fn menu_sys_page_ctor(c: &mut Cpu, page: u32) -> u32 {
    wr32(c, page + PG_COUNT, 0);
    wr32(c, page + PG_VTABLE, PAGE_VTABLE);
    wr32(c, page + PG_SELECTED, 0);
    wr32(c, page + PG_UNK8, 0);
    wr32(c, page + PG_SYS, 0);
    page
}

/// `cMenu::~cMenu` (0x2caa80, `MenuSysPage_dtor`): vtable at `+0x12c`.
pub fn menu_sys_page_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    deleting_dtor(c, this, flags, PG_VTABLE, PAGE_VTABLE)
}

/// `void cMenu::checkFocus()` (0x2caab0, `MenuSysPage_ValidateSelection`): when the selected item
/// (virtual `canHaveFocus`) cannot hold the focus, move on (`nextFocus`).
pub fn menu_sys_page_validate_selection(c: &mut Cpu, page: u32) -> R<u32> {
    let sel = rd32(c, page + PG_SELECTED);
    let item = rd32(c, slot(page + PG_ITEMS, sel));
    let can = gvcall(c, item, IT_VTABLE, VT_CAN_FOCUS, &[])?;
    if can != 0 {
        return Ok(can);
    }
    call_page_select_next(c, page)
}

/// `void cMenu::nextFocus()` (0x2cab08, `MenuSysPage_SelectNext`): step the selection forward
/// modulo the count until an item accepts the focus; back at the start nothing is notified,
/// else the old item loses and the new one gains it (`gainFocus(0)`). Returns what `v0` holds.
pub fn menu_sys_page_select_next(c: &mut Cpu, page: u32) -> R<u32> {
    let start = rd32(c, page + PG_SELECTED);
    let mut cur = start;
    loop {
        let count = rd32(c, page + PG_COUNT);
        let (_, rem) = div(c, cur.wrapping_add(1), count);
        wr32(c, page + PG_SELECTED, rem);
        if rem == start {
            return Ok(rem);
        }
        let item = rd32(c, slot(page + PG_ITEMS, rem));
        if gvcall(c, item, IT_VTABLE, VT_CAN_FOCUS, &[])? == 0 {
            cur = rd32(c, page + PG_SELECTED);
            continue;
        }
        let old = rd32(c, slot(page + PG_ITEMS, start));
        gvcall(c, old, IT_VTABLE, VT_LOSE_FOCUS, &[])?;
        let sel = rd32(c, page + PG_SELECTED);
        let new = rd32(c, slot(page + PG_ITEMS, sel));
        return gvcall(c, new, IT_VTABLE, VT_GAIN_FOCUS, &[0]);
    }
}

/// `void cMenu::prevFocus()` (0x2cabe0, `MenuSysPage_SelectPrev`): as `nextFocus`, stepping back
/// (`gainFocus(1)`).
pub fn menu_sys_page_select_prev(c: &mut Cpu, page: u32) -> R<u32> {
    let start = rd32(c, page + PG_SELECTED);
    loop {
        let count = rd32(c, page + PG_COUNT);
        let cur = rd32(c, page + PG_SELECTED);
        let n = cur.wrapping_add(count).wrapping_sub(1);
        let (_, rem) = div(c, n, count);
        wr32(c, page + PG_SELECTED, rem);
        if rem == start {
            return Ok(rem);
        }
        let item = rd32(c, slot(page + PG_ITEMS, rem));
        if gvcall(c, item, IT_VTABLE, VT_CAN_FOCUS, &[])? == 0 {
            continue;
        }
        let old = rd32(c, slot(page + PG_ITEMS, start));
        gvcall(c, old, IT_VTABLE, VT_LOSE_FOCUS, &[])?;
        let sel = rd32(c, page + PG_SELECTED);
        let new = rd32(c, slot(page + PG_ITEMS, sel));
        return gvcall(c, new, IT_VTABLE, VT_GAIN_FOCUS, &[1]);
    }
}

/// `int cMenu::input()` (0x2cacc0, `MenuSysPage_HandleInput`): check the focus, run the focused
/// item's input; `MIR_NextItem` (3) and `MIR_PrevItem` (4) move the focus and give 0, anything
/// else is returned.
pub fn menu_sys_page_handle_input(c: &mut Cpu, page: u32) -> R<u32> {
    call_page_validate_selection(c, page)?;
    let sel = rd32(c, page + PG_SELECTED);
    let item = rd32(c, slot(page + PG_ITEMS, sel));
    let result = gvcall(c, item, IT_VTABLE, VT_INPUT, &[])?;
    match result {
        3 => {
            call_page_select_next(c, page)?;
            Ok(0)
        }
        4 => {
            call_page_select_prev(c, page)?;
            Ok(0)
        }
        r => Ok(r),
    }
}

/// `void cMenu_addItem(cMenu* menu, void** item, int index)` (0x2cbcc8, `MenuSysPage_InsertItem`):
/// the item's owner becomes the menu; the item goes in at `index` (negative: the end), the later
/// ones shift up; the selection moves along when the menu is open (a stack at `+0x124`) and the
/// insertion is at or before it. Returns the new count.
pub fn menu_sys_page_insert_item(c: &mut Cpu, menu: u32, item: u32, index: u32) -> u32 {
    wr32(c, item + IT_OWNER, menu);
    let mut index = index as i32;
    if index < 0 {
        index = rd32(c, menu + PG_COUNT) as i32;
    }
    let count = rd32(c, menu + PG_COUNT) as i32;
    let items = menu + PG_ITEMS;
    if index < count {
        let mut at = items.wrapping_add((count as u32) << 2);
        let mut t = count;
        loop {
            let v = rd32(c, at.wrapping_sub(4));
            t = t.wrapping_sub(1);
            wr32(c, at, v);
            at = at.wrapping_sub(4);
            if index >= t {
                break;
            }
        }
    }
    wr32(c, slot(items, index as u32), item);
    if rd32(c, menu + PG_SYS) != 0 {
        let selected = rd32(c, menu + PG_SELECTED) as i32;
        if selected >= index && rd32(c, menu + PG_COUNT) != 0 {
            wr32(c, menu + PG_SELECTED, (selected as u32).wrapping_add(1));
        }
    }
    let n = rd32(c, menu + PG_COUNT).wrapping_add(1);
    wr32(c, menu + PG_COUNT, n);
    n
}

/// `void cMenu::drawBox`'s colour call (0x2cb880, `MenuSysPage_SetRowColor`): the page's
/// draw-box slot (vtable slot 8) with the row passed on and the "on" or "off" colour constant.
pub fn menu_sys_page_set_row_color(c: &mut Cpu, page: u32, row: u32, on: u32) -> R<u32> {
    let color = if on != 0 { COLOR_ON } else { COLOR_OFF };
    gvcall(c, page, PG_VTABLE, VT_DRAW_BOX, &[row, color])
}

// --- The 2D set-up of a menu's draw. ----------------------------------------------------------

/// `cMenu_preRender` (0x2cb180, `MenuSysPage_BeginDraw`): push a copy of the current draw state
/// (20 bytes) and move to it, push the viewport and the view, set the state's bit fields (word
/// `+8` bits 5-9 = 17; word `+4` bits 23-24 = 2, 20-21 = 3, 12-19 = 20, 2-6 = 5), then the
/// 640x480 orthographic viewport (floats in `f12..f17`, ints 0, 0) and the identity view.
/// Returns the last call's result.
pub fn menu_sys_page_begin_draw(c: &mut Cpu) -> R<u32> {
    let gm = rd32(c, GRMAN_PTR);
    // Copy the state to the next slot and advance the top.
    let top = rd32(c, gm + GM_TOP);
    let words = [
        rd32(c, top),
        rd32(c, top + 4),
        rd32(c, top + 8),
        rd32(c, top + 0xc),
        rd32(c, top + 0x10),
    ];
    for (i, w) in words.into_iter().enumerate() {
        wr32(c, top + DS_SIZE + 4 * i as u32, w);
    }
    let top = rd32(c, gm + GM_TOP);
    wr32(c, gm + GM_TOP, top.wrapping_add(DS_SIZE));
    gvcall(c, gm, GM_VTABLE, GM_PUSH_VIEWPORT, &[gm])?;
    let gm = rd32(c, GRMAN_PTR);
    gvcall(c, gm, GM_VTABLE, GM_PUSH_VIEW, &[gm])?;
    // The bit fields of the new top state.
    let gm = rd32(c, GRMAN_PTR);
    let top = rd32(c, gm + GM_TOP);
    let w8 = rd32(c, top + 8);
    wr32(c, top + 8, (w8 & 0xffff_fc1f) | 0x220);
    let mut w4 = rd32(c, top + 4);
    w4 = (w4 & 0xfe7f_ffff) | 0x0100_0000;
    w4 = (w4 & 0xffcf_ffff) | 0x0030_0000;
    w4 = (w4 & 0xfff0_0fff) | 0x0001_4000;
    w4 = (w4 & 0xffff_ff83) | 0x14;
    wr32(c, top + 4, w4);
    // The orthographic viewport (0, 0, 640, 480, 0, 1) and the identity view.
    c.f[12] = 0;
    c.f[13] = 0;
    c.f[14] = 0x4420_0000;
    c.f[15] = 0x43f0_0000;
    c.f[16] = 0;
    c.f[17] = 0x3f80_0000;
    gvcall(c, gm, GM_VTABLE, GM_SET_VIEWPORT_ORTHO, &[0, 0])?;
    let gm = rd32(c, GRMAN_PTR);
    gvcall(c, gm, GM_VTABLE, GM_SET_VIEW1, &[IDENTITY_MATRIX])
}

/// `cMenu_postRender` (0x2cb2f8, `MenuSysPage_EndDraw`): pop the view and the viewport and drop
/// the pushed draw state. Returns the new top.
pub fn menu_sys_page_end_draw(c: &mut Cpu) -> R<u32> {
    let gm = rd32(c, GRMAN_PTR);
    gvcall(c, gm, GM_VTABLE, GM_POP_VIEW, &[gm])?;
    let gm = rd32(c, GRMAN_PTR);
    gvcall(c, gm, GM_VTABLE, GM_POP_VIEWPORT, &[gm])?;
    let gm = rd32(c, GRMAN_PTR);
    let top = rd32(c, gm + GM_TOP).wrapping_sub(DS_SIZE);
    wr32(c, gm + GM_TOP, top);
    Ok(top)
}

/// `drawTexturedScreenQuad(tBxVertex* v, float* r, float* t)` (0x2cb350, `MenuSys_BuildQuad`):
/// four 0x30-byte vertices (u, v at `+0`, the position at `+0x20`): the screen rectangle `r`
/// (x, y, w, h) as positions (x, y, 0, 1) and the texture window `t` (u, v, du, dv) as texture
/// coordinates, corners in the order top-left, top-right, bottom-left, bottom-right; then
/// `RenderTriStrip(4, v, 0)`. Returns its result.
pub fn menu_sys_build_quad(c: &mut Cpu, v: u32, r: u32, t: u32) -> R<u32> {
    const ONE: u32 = 0x3f80_0000;
    fn pos(c: &mut Cpu, at: u32, x: u32, y: u32) {
        wr32(c, at, x);
        wr32(c, at + 4, y);
        wr32(c, at + 8, 0);
        wr32(c, at + 0xc, ONE);
    }
    // Top-left.
    let (x, y) = (rd32(c, r), rd32(c, r + 4));
    pos(c, v + 0x20, x, y);
    let (u, w) = (rd32(c, t), rd32(c, t + 4));
    wr32(c, v, u);
    wr32(c, v + 4, w);
    // Top-right.
    let x = (rdf(c, r) + rdf(c, r + 8)).0;
    let y = rd32(c, r + 4);
    pos(c, v + 0x50, x, y);
    let u = (rdf(c, t) + rdf(c, t + 8)).0;
    wr32(c, v + 0x30, u);
    let w = rd32(c, t + 4);
    wr32(c, v + 0x34, w);
    // Bottom-left.
    let y = (rdf(c, r + 4) + rdf(c, r + 0xc)).0;
    let x = rd32(c, r);
    pos(c, v + 0x80, x, y);
    let u = rd32(c, t);
    wr32(c, v + 0x60, u);
    let w = (rdf(c, t + 4) + rdf(c, t + 0xc)).0;
    wr32(c, v + 0x64, w);
    // Bottom-right.
    let x = (rdf(c, r) + rdf(c, r + 8)).0;
    let y = (rdf(c, r + 4) + rdf(c, r + 0xc)).0;
    pos(c, v + 0xb0, x, y);
    let u = (rdf(c, t) + rdf(c, t + 8)).0;
    wr32(c, v + 0x90, u);
    let w = (rdf(c, t + 4) + rdf(c, t + 0xc)).0;
    wr32(c, v + 0x94, w);
    let gm = rd32(c, GRMAN_PTR);
    gvcall(c, gm, GM_VTABLE, GM_RENDER_TRI_STRIP, &[4, v, 0])
}

// --- The group item. --------------------------------------------------------------------------

/// `sRect* cExpandMenuItem::preRender(sRect* out)` (0x2cfb58, `MenuSysGroupItem_Measure`): the
/// group's menu takes the owner's menu system; every visible item is measured (virtual slot 4,
/// into a scratch rectangle copied to the item's own at `+0x14c + 16 * i`), a hidden one gets
/// the empty rectangle. The height sums the rows of the group when it is the owner's focus item
/// and the shown row otherwise; the width is the widest row, rows other than the shown one
/// counting 20 more. `out` is (0, 0, width, height). Returns `out`.
pub fn menu_sys_group_item_measure(c: &mut Cpu, out: u32, this: u32) -> R<u32> {
    lend(c, RECT_BYTES, |c, buf| {
        let owner = rd32(c, this + GR_OWNER);
        let sys = rd32(c, owner + PG_SYS);
        wr32(c, this + GR_SYS, sys);
        let mut width = FpuF32::ZERO;
        let mut height = FpuF32::ZERO;
        if (rd32(c, this + GR_COUNT) as i32) > 0 {
            let indent = FpuF32(INDENT);
            let mut i: u32 = 0;
            loop {
                let item = rd32(c, this + GR_ITEMS + 4 * i);
                let rect = this + GR_RECTS + 16 * i;
                if call_item_is_visible(c, item)? != 0 {
                    let item = rd32(c, this + GR_ITEMS + 4 * i);
                    let vt = rd32(c, item + IT_VTABLE);
                    let delta = c.lh(vt + 8 * VT_MEASURE) as u32;
                    let f = rd32(c, vt + 8 * VT_MEASURE + 4);
                    gcall(c, f, [buf, item.wrapping_add(delta)])?;
                    let words = [
                        rd32(c, buf),
                        rd32(c, buf + 4),
                        rd32(c, buf + 8),
                        rd32(c, buf + 0xc),
                    ];
                    for (k, w) in words.into_iter().enumerate() {
                        wr32(c, rect + 4 * k as u32, w);
                    }
                    let owner = rd32(c, this + GR_OWNER);
                    let focus = call_page_get_selected_item(c, owner)?;
                    let item = rd32(c, this + GR_ITEMS + 4 * i);
                    let shown = rd32(c, this + GR_CURRENT);
                    if this == focus || item == shown {
                        height = height + rdf(c, rect + 0xc);
                    }
                    let mut w = rdf(c, rect + 8);
                    if item != shown {
                        w = w + indent;
                    }
                    if c_lt_s(c, width, w) {
                        width = w;
                    }
                } else {
                    for k in 0..4 {
                        wr32(c, rect + 4 * k, 0);
                    }
                }
                i += 1;
                if (i as i32) >= rd32(c, this + GR_COUNT) as i32 {
                    break;
                }
            }
        }
        wr32(c, out, 0);
        wr32(c, out + 4, 0);
        wr32(c, out + 8, width.0);
        wr32(c, out + 0xc, height.0);
        Ok(out)
    })
}

// --- The page, the menu system and the item classes (list `list-n6-util-menu-2`). ------------

// The menu system (`sMenuStack`).
/// The page count.
const SY_DEPTH: u32 = 0x0;
/// The page pointers (eight).
const SY_MENUS: u32 = 0x4;
/// The command of this frame (`MenuSys_GetInputCode`).
const SY_INPUT: u32 = 0x48;
/// The keyboard key of this frame.
const SY_KEY: u32 = 0x4c;
/// The keyboard character of this frame.
const SY_CHR: u32 = 0x50;
/// The active flag (`MenuSys_SetActive`).
const SY_ACTIVE: u32 = 0x54;
/// The font object (a `cFont`).
const SY_FONT: u32 = 0x58;
/// The pad (a pointer to a pointer to a word that is zero while there is no pad).
const SY_PAD: u32 = 0x5c;
const SY_UNK64: u32 = 0x64;

// The page vtable's slots (`slot * 8`).
const PVT_INPUT: u32 = 2;
const PVT_ACTION: u32 = 4;
const PVT_RENDER: u32 = 5;
const PVT_ACTIVATE: u32 = 6;
const PVT_DEACTIVATE: u32 = 7;

// The item subclasses' fields.
const IT_F14: u32 = 0x14;
const IT_F18: u32 = 0x18;
const IT_F1C: u32 = 0x1c;
const IT_F20: u32 = 0x20;
/// The submenu item's and back item's vtables (`0x486de0`, `0x486d90`).
const SUBMENU_VTABLE: u32 = 0x0048_6de0;
const BACK_VTABLE: u32 = 0x0048_6d90;
/// The text an enum item with no matching value draws (`0x4866b8`).
const ENUM_DEFAULT_TEXT: u32 = 0x0048_66b8;

/// `MenuSysItem_DrawRow(item, ctx, a2, a3, text)`.
const ITEM_DRAW_ROW: u32 = 0x002c_a988;
/// `MenuSysItem_MeasureRow(out, item, a2, a3, t0)`.
const ITEM_MEASURE_ROW: u32 = 0x002c_a4c8;
/// `InputBinding_EvalFloat(pad, binding)`: the binding's value (the float result in `f0`).
const INPUT_EVAL_FLOAT: u32 = 0x0032_0bf0;
/// `cUsbKeyboard_GetKey(keyboard, 0, &key, &chr)`.
const KEYBOARD_GET_KEY: u32 = 0x0026_6ba8;
/// The pad binding the menu reads (`0x3d`) and the keyboard object's slot in the globals
/// (`gp + 0x300`).
const BINDING_MENU: u32 = 0x3d;
const GP_KEYBOARD: u32 = 0x300;
/// The draw-scale constant (`gp - 0x3ff4`, 0.85).
const GP_DRAW_SCALE: u32 = 0x3ff4;

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A call whose fifth argument (`t0`) is set too.
fn gcall5(c: &mut Cpu, f: u32, a: [u32; 4], t0: u32) -> R<u32> {
    c.g[T0][0] = sx(t0);
    gcall(c, f, a)
}

/// `void cMenu::clear()` (0x2cbe10, `MenuSysPage_RemoveAllItems`): no items, nothing selected.
pub fn menu_sys_page_remove_all_items(c: &mut Cpu, page: u32) {
    wr32(c, page + PG_COUNT, 0);
    wr32(c, page + PG_SELECTED, 0);
}

/// `void cMenu::setFocus(int index)` (0x2cbe68, `MenuSysPage_SetSelection`): a negative index
/// counts from the end; when it differs from the selection the old item loses the focus (`+0x38`
/// slot), the new one gains it (`gainFocus(2)`), then `checkFocus`.
pub fn menu_sys_page_set_selection(c: &mut Cpu, page: u32, index: u32) -> R<()> {
    let mut index = index;
    if (index as i32) < 0 {
        index = index.wrapping_add(rd32(c, page + PG_COUNT));
    }
    let sel = rd32(c, page + PG_SELECTED);
    if index == sel {
        return Ok(());
    }
    let old = rd32(c, slot(page + PG_ITEMS, sel));
    gvcall(c, old, IT_VTABLE, VT_LOSE_FOCUS, &[old])?;
    wr32(c, page + PG_SELECTED, index);
    let new = rd32(c, slot(page + PG_ITEMS, index));
    gvcall(c, new, IT_VTABLE, VT_GAIN_FOCUS, &[2, new])?;
    call_page_validate_selection(c, page)?;
    Ok(())
}

/// `int cMenu::getFocusIndex()` (0x2cbf08, `MenuSysPage_GetSelectedIndex`): `checkFocus`, then
/// the selection.
pub fn menu_sys_page_get_selected_index(c: &mut Cpu, page: u32) -> R<u32> {
    call_page_validate_selection(c, page)?;
    Ok(rd32(c, page + PG_SELECTED))
}

/// `cMenuItem* cMenu::getFocusItem()` (0x2cbf30, `MenuSysPage_GetSelectedItem`).
pub fn menu_sys_page_get_selected_item(c: &mut Cpu, page: u32) -> R<u32> {
    let index = call_page_get_selected_index(c, page)?;
    Ok(rd32(c, slot(page + PG_ITEMS, index)))
}

/// `void cMenu::onActivate(cMenuSys* sys)` (0x2cbf60, `MenuSysPage_OnActivate`): remember the menu
/// system, clamp the selection to the last item, the selected item gains the focus
/// (`gainFocus(2)`), `checkFocus`.
pub fn menu_sys_page_on_activate(c: &mut Cpu, page: u32, sys: u32) -> R<()> {
    wr32(c, page + PG_SYS, sys);
    let count = rd32(c, page + PG_COUNT);
    let mut sel = rd32(c, page + PG_SELECTED);
    if (sel as i32) >= (count as i32) {
        wr32(c, page + PG_SELECTED, count.wrapping_sub(1));
        sel = rd32(c, page + PG_SELECTED);
    }
    let item = rd32(c, slot(page + PG_ITEMS, sel));
    gvcall(c, item, IT_VTABLE, VT_GAIN_FOCUS, &[2, item])?;
    call_page_validate_selection(c, page)?;
    Ok(())
}

/// `void cMenu::onDeactivate()` (0x2cbfd0, `MenuSysPage_OnDeactivate`): the selected item loses
/// the focus, the menu system is forgotten.
pub fn menu_sys_page_on_deactivate(c: &mut Cpu, page: u32) -> R<()> {
    let sel = rd32(c, page + PG_SELECTED);
    let item = rd32(c, slot(page + PG_ITEMS, sel));
    gvcall(c, item, IT_VTABLE, VT_LOSE_FOCUS, &[item])?;
    wr32(c, page + PG_SYS, 0);
    Ok(())
}

/// `cMenuSys::~cMenuSys` (0x2cc048, `MenuSys_dtor`): `operator delete` when bit 0 of `flags` is
/// set (the masked flag goes to the callee).
pub fn menu_sys_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let flag = flags & 1;
    if flag != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void cMenuSys::reset()` (0x2cc070, `MenuSys_Reset`): no pages, the command 11, no key or
/// character, not active, no font.
pub fn menu_sys_reset(c: &mut Cpu, sys: u32) {
    wr32(c, sys + SY_CHR, 0xffff_ffff);
    wr32(c, sys + SY_INPUT, 0xb);
    wr32(c, sys + SY_FONT, 0);
    wr32(c, sys + SY_ACTIVE, 0);
    wr32(c, sys + SY_DEPTH, 0);
    wr32(c, sys + SY_UNK64, 0);
    wr32(c, sys + SY_KEY, 0xffff_ffff);
}

/// `void cMenuSys::input()` (0x2cc0c0, `MenuSys_Update`): with a page open and a pad that is
/// there, read the menu command (`InputBinding_EvalFloat(pad, 0x3d)` truncated); with no command
/// (-1) ask the USB keyboard for a key and character (a character below 32 is dropped) and map
/// the key (Up 0, Down 1, Left 2, Right 3, Insert 9, Delete 10, Enter 6, Escape 7). The top page
/// then handles it (slot 2): 1 pops it, 2 pops every page.
pub fn menu_sys_update(c: &mut Cpu, sys: u32) -> R<()> {
    if rd32(c, sys + SY_DEPTH) == 0 {
        return Ok(());
    }
    let pad = rd32(c, sys + SY_PAD);
    let inner = read_input(c, pad, |i| i.pad);
    if inner == 0 || ssx3_game_input::pad::read(c, inner, |p| p.count == 0) {
        return Ok(());
    }
    gcall(c, INPUT_EVAL_FLOAT, [pad, BINDING_MENU])?;
    let input = FpuF32(c.f[0]).to_i32();
    wr32(c, sys + SY_KEY, 0xffff_ffff);
    wr32(c, sys + SY_CHR, 0xffff_ffff);
    wr32(c, sys + SY_INPUT, input as u32);
    if input == -1 {
        let globals = gp(c);
        let keyboard = rd32(c, globals.wrapping_add(GP_KEYBOARD));
        if keyboard != 0 {
            let got = gcall(
                c,
                KEYBOARD_GET_KEY,
                [keyboard, 0, sys + SY_KEY, sys + SY_CHR],
            )?;
            if got != 0 {
                if (rd32(c, sys + SY_CHR) as i32) < 32 {
                    wr32(c, sys + SY_CHR, input as u32);
                }
                let command = match rd32(c, sys + SY_KEY) {
                    0x26 => Some(0),
                    0x28 => Some(1),
                    0x25 => Some(2),
                    0x27 => Some(3),
                    0x2d => Some(9),
                    0x2e => Some(10),
                    0x0d => Some(6),
                    0x1b => Some(7),
                    _ => None,
                };
                if let Some(v) = command {
                    wr32(c, sys + SY_INPUT, v);
                }
            }
        }
    }
    let depth = rd32(c, sys + SY_DEPTH);
    let page = rd32(c, slot(sys + SY_MENUS, depth.wrapping_sub(1)));
    match gvcall(c, page, PG_VTABLE, PVT_INPUT, &[page])? {
        1 => {
            call_sys_pop_page(c, sys)?;
        }
        2 => {
            while rd32(c, sys + SY_DEPTH) != 0 {
                call_sys_pop_page(c, sys)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// `void cMenuSys::render()` (0x2cc350, `MenuSys_Draw`): the font's drawn size is its size times
/// 0.85, then the top page renders (slot 5).
pub fn menu_sys_draw(c: &mut Cpu, sys: u32) -> R<()> {
    let globals = gp(c);
    let scale = rdf(c, globals.wrapping_sub(GP_DRAW_SCALE));
    let font = rd32(c, sys + SY_FONT);
    with_font(c, font, |f| {
        f.scale = f.base_scale.map(|b| (FpuF32::from_f32(b) * scale).to_f32());
    });
    let depth = rd32(c, sys + SY_DEPTH);
    let page = rd32(c, slot(sys + SY_MENUS, depth.wrapping_sub(1)));
    gvcall(c, page, PG_VTABLE, PVT_RENDER, &[page])?;
    Ok(())
}

/// `void cMenuSys::pushMenu(cMenu* page)` (0x2cc3b8, `MenuSys_PushPage`): the page below
/// deactivates (slot 7), the new one goes on top and activates (slot 6, with the menu system
/// and the address of its slot), the system becomes active.
pub fn menu_sys_push_page(c: &mut Cpu, sys: u32, page: u32) -> R<()> {
    let depth = rd32(c, sys + SY_DEPTH);
    if depth != 0 {
        let top = rd32(c, slot(sys + SY_MENUS, depth.wrapping_sub(1)));
        gvcall(c, top, PG_VTABLE, PVT_DEACTIVATE, &[top])?;
    }
    let depth = rd32(c, sys + SY_DEPTH);
    wr32(c, slot(sys + SY_MENUS, depth), page);
    wr32(c, sys + SY_DEPTH, depth.wrapping_add(1));
    let at = slot(sys + SY_MENUS, depth);
    let top = rd32(c, at);
    gvcall(c, top, PG_VTABLE, PVT_ACTIVATE, &[sys, at, top])?;
    call_sys_set_active(c, sys, 1)?;
    Ok(())
}

/// `void cMenuSys::popMenu()` (0x2cc460, `MenuSys_PopPage`): the top page deactivates (slot 7);
/// the one below activates (slot 6, the callee gets the method's address in `a2`); with no page
/// left the system becomes inactive.
pub fn menu_sys_pop_page(c: &mut Cpu, sys: u32) -> R<()> {
    let depth = rd32(c, sys + SY_DEPTH).wrapping_sub(1);
    wr32(c, sys + SY_DEPTH, depth);
    let top = rd32(c, slot(sys + SY_MENUS, depth));
    gvcall(c, top, PG_VTABLE, PVT_DEACTIVATE, &[top])?;
    let depth = rd32(c, sys + SY_DEPTH);
    if depth != 0 {
        let page = rd32(c, slot(sys + SY_MENUS, depth.wrapping_sub(1)));
        let vt = rd32(c, page + PG_VTABLE);
        let at = vt.wrapping_add(8 * PVT_ACTIVATE);
        let delta = c.lh(at) as u32;
        let f = rd32(c, at.wrapping_add(4));
        gcall(c, f, [page.wrapping_add(delta), sys, f, page])?;
        if rd32(c, sys + SY_DEPTH) != 0 {
            return Ok(());
        }
    }
    call_sys_set_active(c, sys, 0)?;
    Ok(())
}

/// The bool, submenu and back items' shared input prologue: the base `input()` and `isLocked()`;
/// `Some(r)` when the item is locked or the base handled the key (`r` is the base's result),
/// `None` (the base's result is 0) to go on.
fn item_input_prologue(c: &mut Cpu, item: u32) -> R<Option<u32>> {
    let r = call_item_handle_input(c, item)?;
    let locked = call_item_is_disabled(c, item)?;
    if locked != 0 || r != 0 {
        return Ok(Some(r));
    }
    Ok(None)
}

/// `int cBoolMenuItem::input()` (0x2cc578, `MenuSysBoolItem_HandleInput`): with the base
/// handling nothing and the item unlocked, a Left or Right key (when both labels exist) or
/// Enter flips the bool at `+0x20` and tells the page (slot 4). Returns the base's result (0 when the key is acted on).
pub fn menu_sys_bool_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    if let Some(r) = item_input_prologue(c, item)? {
        return Ok(r);
    }
    let mut flip = false;
    if rd32(c, item + IT_F18) != 0 && rd32(c, item + IT_F1C) != 0 {
        let key = call_item_get_input_code(c, item)?;
        if key == 2 {
            flip = true;
        } else if call_item_get_input_code(c, item)? == 3 {
            flip = true;
        }
    }
    if !flip && call_item_get_input_code(c, item)? != 6 {
        return Ok(0);
    }
    let cell = rd32(c, item + IT_F20);
    let v = rd32(c, cell) ^ 1;
    wr32(c, cell, v);
    let owner = rd32(c, item + IT_OWNER);
    gvcall(c, owner, PG_VTABLE, PVT_ACTION, &[item])?;
    Ok(0)
}

/// `void cBoolMenuItem::render(ctx)` (0x2cc758, `MenuSysBoolItem_Draw`): the row with the "on"
/// text (`+0x18`) when the bool is set, else the "off" one (`+0x1c`); with a missing label the row
/// has the item's own text only. Returns the row's result.
pub fn menu_sys_bool_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    let on = rd32(c, item + IT_F18);
    if on != 0 {
        let mut text = rd32(c, item + IT_F1C);
        if text != 0 {
            let cell = rd32(c, item + IT_F20);
            let own = rd32(c, item + IT_F14);
            if rd32(c, cell) != 0 {
                text = on;
            }
            return gcall5(c, ITEM_DRAW_ROW, [item, ctx, own, 0], text);
        }
    }
    let own = rd32(c, item + IT_F14);
    gcall5(c, ITEM_DRAW_ROW, [item, ctx, 0, own], 0)
}

/// `void cEnumMenuItem::render(ctx)` (0x2ccc38, `MenuSysEnumItem_Draw`): the row with the text of
/// the first table entry (8 bytes: text, value) whose value is the current one (`*(+0x20)`), or
/// the default text. Returns the row's result.
pub fn menu_sys_enum_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    let mut i: u32 = 0;
    while i != rd32(c, item + IT_F18) {
        let table = rd32(c, item + IT_F1C);
        let entry = table.wrapping_add(i << 3);
        let cell = rd32(c, item + IT_F20);
        let current = rd32(c, cell);
        let value = rd32(c, entry.wrapping_add(4));
        i = i.wrapping_add(1);
        if current == value {
            let text = rd32(c, entry);
            let own = rd32(c, item + IT_F14);
            return gcall5(c, ITEM_DRAW_ROW, [item, ctx, own, 0], text);
        }
    }
    let own = rd32(c, item + IT_F14);
    gcall5(c, ITEM_DRAW_ROW, [item, ctx, own, 0], ENUM_DEFAULT_TEXT)
}

/// `cSubmenuItem::cSubmenuItem(this, cMenu* page, text)` (0x2cccc8, `MenuSysSubmenuItem_ctor`):
/// the base item with id -1, the text (`+0x14`), the page it opens (`+0x18`), the submenu vtable.
pub fn menu_sys_submenu_item_ctor(c: &mut Cpu, this: u32, page: u32, text: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_F14, text);
    wr32(c, this + IT_F18, page);
    wr32(c, this + IT_VTABLE, SUBMENU_VTABLE);
    Ok(this)
}

/// `int cSubmenuItem::input()` (0x2ccd20, `MenuSysSubmenuItem_HandleInput`): Enter pushes the
/// item's page on the menu system. Returns the base's result (0 when the key is acted on).
pub fn menu_sys_submenu_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    if let Some(r) = item_input_prologue(c, item)? {
        return Ok(r);
    }
    if call_item_get_input_code(c, item)? != 6 {
        return Ok(0);
    }
    let owner = rd32(c, item + IT_OWNER);
    let sys = rd32(c, owner + PG_SYS);
    let page = rd32(c, item + IT_F18);
    call_sys_push_page(c, sys, page)?;
    Ok(0)
}

/// `sRect* cSubmenuItem::preRender(sRect* out)` (0x2ccd90, `MenuSysSubmenuItem_Measure`): the
/// row measure of the item's text. Returns `out`.
pub fn menu_sys_submenu_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    let text = rd32(c, item + IT_F14);
    gcall5(c, ITEM_MEASURE_ROW, [out, item, 0, text], 0)?;
    Ok(out)
}

/// `cBackItem::cBackItem(this, text)` (0x2ccdf0, `MenuSysBackItem_ctor`): the base item with id
/// -1, the text (`+0x14`), the back vtable. Returns `this`.
pub fn menu_sys_back_item_ctor(c: &mut Cpu, this: u32, text: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_F14, text);
    wr32(c, this + IT_VTABLE, BACK_VTABLE);
    Ok(this)
}

/// `int cBackItem::input()` (0x2cce38, `MenuSysBackItem_HandleInput`): Enter pops the page.
/// Returns the base's result (0 when the key is acted on).
pub fn menu_sys_back_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    if let Some(r) = item_input_prologue(c, item)? {
        return Ok(r);
    }
    if call_item_get_input_code(c, item)? != 6 {
        return Ok(0);
    }
    let owner = rd32(c, item + IT_OWNER);
    let sys = rd32(c, owner + PG_SYS);
    call_sys_pop_page(c, sys)?;
    Ok(0)
}

// --- List 3: the row items' measure and draw wrappers, constructors and value resets. ---------

/// `MenuSysItem_MeasureRow` descriptor tables of the callback, integer and float items.
const TABLE_CALLBACK: u32 = 0x0048_66c8;
const TABLE_INT: u32 = 0x0048_66e0;
const TABLE_FLOAT: u32 = 0x0048_66f0;
/// The vtables of the action, integer and float items.
const ACTION_VTABLE: u32 = 0x0048_6d40;
const INT_VTABLE: u32 = 0x0048_6bb0;
const FLOAT_VTABLE: u32 = 0x0048_6b60;
/// `sprintf` and the integer items' format string (`D_004A3970`).
const SPRINTF: u32 = 0x0041_7828;
const INT_FORMAT: u32 = 0x004a_3970;
/// The action item's slot of the page vtable (`cMenu::v03`, the command).
const PVT_COMMAND: u32 = 3;
/// Words of the action, integer and float items.
const IT_F24: u32 = 0x24;
const IT_F28: u32 = 0x28;
const IT_F2C: u32 = 0x2c;
const IT_F30: u32 = 0x30;

/// The measure wrapper of the items whose row has a descriptor table: `MenuSysItem_MeasureRow(out,
/// item, item->+0x14, 0, table)`. Returns `out`.
fn measure_table(c: &mut Cpu, out: u32, item: u32, table: u32) -> R<u32> {
    let value = rd32(c, item + IT_F14);
    gcall5(c, ITEM_MEASURE_ROW, [out, item, value, 0], table)?;
    Ok(out)
}

/// The measure wrapper of the items whose row is their text only: `MenuSysItem_MeasureRow(out,
/// item, 0, item->+0x14, 0)`. Returns `out`.
fn measure_text(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    let text = rd32(c, item + IT_F14);
    gcall5(c, ITEM_MEASURE_ROW, [out, item, 0, text], 0)?;
    Ok(out)
}

/// `MenuSysBackItem_Measure` (0x2ccea8): the row measure of the item's text. Returns `out`.
pub fn menu_sys_back_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    measure_text(c, out, item)
}

/// `MenuSysActionItem_ctor` (0x2ccf08): the base item with id -1, no text, no command (`+0x18`,
/// `+0x1c`, `+0x20` zero), the action vtable. Returns `this`.
pub fn menu_sys_action_item_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_F14, 0);
    wr32(c, this + IT_VTABLE, ACTION_VTABLE);
    wr32(c, this + IT_F1C, 0);
    wr32(c, this + IT_F20, 0);
    wr32(c, this + IT_F18, 0);
    Ok(this)
}

/// `MenuSysActionItem_ctor_3` (0x2ccf98): the base item (`a1`..`a3` go on to it), the text
/// (`+0x14`) and the command argument (`+0x1c`), the action vtable. Returns `this`.
pub fn menu_sys_action_item_ctor_3(c: &mut Cpu, this: u32, a1: u32, text: u32, arg: u32) -> R<u32> {
    call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, text);
    wr32(c, this + IT_F1C, arg);
    wr32(c, this + IT_VTABLE, ACTION_VTABLE);
    wr32(c, this + IT_F20, 0);
    wr32(c, this + IT_F18, 0);
    Ok(this)
}

/// `cCommandMenuItem::input` (`MenuSysActionItem_HandleInput`, 0x2cd008): with the base handling
/// nothing and the item unlocked, Enter calls the page's command slot (3) with the item and its
/// argument (`+0x1c`); the result is that call's. Otherwise the base's result.
pub fn menusysactionitem_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    if let Some(r) = item_input_prologue(c, item)? {
        return Ok(r);
    }
    if call_item_get_input_code(c, item)? != 6 {
        return Ok(0);
    }
    let owner = rd32(c, item + IT_OWNER);
    let arg = rd32(c, item + IT_F1C);
    gvcall(c, owner, PG_VTABLE, PVT_COMMAND, &[item, arg, owner])
}

/// `MenuSysActionItem_Measure` (0x2cd090): the row measure with the icon (`+0x18`) as the layout
/// argument when there is one, else with the text (`+0x14`) only. Returns `out`.
pub fn menu_sys_action_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    let icon = rd32(c, item + IT_F18);
    if icon != 0 {
        let text = rd32(c, item + IT_F14);
        gcall5(c, ITEM_MEASURE_ROW, [out, item, text, 0], icon)?;
    } else {
        let text = rd32(c, item + IT_F14);
        gcall5(c, ITEM_MEASURE_ROW, [out, item, 0, text], 0)?;
    }
    Ok(out)
}

/// `MenuSysActionItem_Draw` (0x2cd0e8): the row with the icon (`+0x18`) as the last argument when
/// there is one, else with the text (`+0x14`) only. Returns the row's result.
pub fn menu_sys_action_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    let icon = rd32(c, item + IT_F18);
    let text = rd32(c, item + IT_F14);
    if icon != 0 {
        gcall5(c, ITEM_DRAW_ROW, [item, ctx, text, 0], icon)
    } else {
        gcall5(c, ITEM_DRAW_ROW, [item, ctx, 0, text], 0)
    }
}

/// `cCallbackMenuItem::input` (`MenuSysCallbackItem_HandleInput`, 0x2cd1d0): with the base
/// handling nothing and the item unlocked, Enter calls the function at `+0x18` (no arguments).
/// Returns the base's result.
pub fn menu_sys_callback_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    if let Some(r) = item_input_prologue(c, item)? {
        return Ok(r);
    }
    if call_item_get_input_code(c, item)? != 6 {
        return Ok(0);
    }
    let f = rd32(c, item + IT_F18);
    gcall(c, f, [0u32; 0])?;
    Ok(0)
}

/// `MenuSysCallbackItem_Measure` (0x2cd240): the row measure with the callback item's table.
/// Returns `out`.
pub fn menu_sys_callback_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    measure_table(c, out, item, TABLE_CALLBACK)
}

/// `MenuSysLabelItem_Measure` (0x2cd2f0): the row measure of the item's text. Returns `out`.
pub fn menu_sys_label_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    measure_text(c, out, item)
}

/// `MenuSysSpacerItem_Measure` (0x2cd3a0): the rectangle (0, 0, 0, height) with the height the
/// item's integer at `+0x14` as a float (`cvt.s.w`). Returns `out`.
pub fn menu_sys_spacer_item_measure(c: &mut Cpu, out: u32, item: u32) -> u32 {
    let height = FpuF32::from_i32(rd32(c, item + IT_F14) as i32);
    wr32(c, out, 0);
    wr32(c, out + 4, 0);
    wr32(c, out + 8, 0);
    wr32(c, out + 12, height.0);
    out
}

/// `cCharMenuItem::zeroValue` (`MenuSysInt8Item_ResetValue`, 0x2cd578): the byte `*(+0x18)` is
/// the minimum (`+0x1c`, a signed byte) when that is positive, else 0.
pub fn menu_sys_int8_item_reset_value(c: &mut Cpu, item: u32) {
    let v = c.lb(item + IT_F1C) as i64;
    let low = c.lbu(item + IT_F1C);
    let cell = rd32(c, item + IT_F18);
    c.sb(cell, if v > 0 { low } else { 0 });
}

/// `MenuSysInt8Item_Measure` (0x2cd7b8): the row measure with the integer table. Returns `out`.
pub fn menu_sys_int8_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    measure_table(c, out, item, TABLE_INT)
}

/// `MenuSysInt8Item_Draw` (0x2cd7f0): the row whose text is the item's byte (`*(+0x18)`, signed)
/// formatted with `sprintf` into a frame buffer. Returns the row's result.
pub fn menu_sys_int8_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    let cell = rd32(c, item + IT_F18);
    let value = c.lb(cell) as u32;
    lend(c, 0xa0, |c, buf| {
        gcall(c, SPRINTF, [buf, INT_FORMAT, value])?;
        let text = rd32(c, item + IT_F14);
        gcall5(c, ITEM_DRAW_ROW, [item, ctx, text, 0], buf)
    })
}

/// `cIntMenuItem::cIntMenuItem` (`MenuSysIntItem_ctor_3`, 0x2cd8f8): the base item (`a1`..`a3` go
/// on to it), the fields `+0x14` (`t1`), `+0x18` (`a2`), `+0x1c` (`a3`), `+0x20` (`t0`), the
/// integer vtable, and three zero words. Returns `this`.
pub fn menu_sys_int_item_ctor_3(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    t0: u32,
    t1: u32,
) -> R<u32> {
    call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, t1);
    wr32(c, this + IT_F18, a2);
    wr32(c, this + IT_F1C, a3);
    wr32(c, this + IT_F20, t0);
    wr32(c, this + IT_VTABLE, INT_VTABLE);
    wr32(c, this + IT_F28, 0);
    wr32(c, this + IT_F24, 0);
    wr32(c, this + IT_F2C, 0);
    Ok(this)
}

/// `MenuSysIntItem_ResetValue` (0x2cd9b8): the word `*(+0x18)` is the minimum (`+0x1c`) when that
/// is positive, else 0.
pub fn menu_sys_int_item_reset_value(c: &mut Cpu, item: u32) {
    let v = rd32(c, item + IT_F1C);
    let cell = rd32(c, item + IT_F18);
    wr32(c, cell, if (v as i32) > 0 { v } else { 0 });
}

/// `MenuSysIntItem_Measure` (0x2cdbf0): the row measure with the integer table. Returns `out`.
pub fn menu_sys_int_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    measure_table(c, out, item, TABLE_INT)
}

/// `MenuSysIntItem_Draw` (0x2cdc28): the row whose text is the item's word (`*(+0x18)`)
/// formatted with `sprintf` into a frame buffer. Returns the row's result.
pub fn menu_sys_int_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    let cell = rd32(c, item + IT_F18);
    let value = rd32(c, cell);
    lend(c, 0xa0, |c, buf| {
        gcall(c, SPRINTF, [buf, INT_FORMAT, value])?;
        let text = rd32(c, item + IT_F14);
        gcall5(c, ITEM_DRAW_ROW, [item, ctx, text, 0], buf)
    })
}

/// `cFloatMenuItem::cFloatMenuItem` (`MenuSysFloatItem_ctor_2`, 0x2cdce8): the base item (`a1`..`a3`
/// and the float arguments `lo`, `hi` (`f12`, `f13`) go on to it), the fields `+0x14` (`a3`),
/// `+0x18` (`a2`), `+0x1c` (`lo`), `+0x20` (`hi`), the float vtable, `+0x24` = 1.0 and three zero
/// words. Returns `this`.
pub fn menu_sys_float_item_ctor_2(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    lo: u32,
    hi: u32,
) -> R<u32> {
    c.f[12] = lo;
    c.f[13] = hi;
    call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, a3);
    wr32(c, this + IT_F18, a2);
    wr32(c, this + IT_F1C, lo);
    wr32(c, this + IT_F20, hi);
    wr32(c, this + IT_VTABLE, FLOAT_VTABLE);
    wr32(c, this + IT_F24, 0x3f80_0000);
    wr32(c, this + IT_F30, 0);
    wr32(c, this + IT_F2C, 0);
    wr32(c, this + IT_F28, 0);
    Ok(this)
}

/// `MenuSysFloatItem_ResetValue` (0x2cdf78): the float `*(+0x18)` is the minimum (`+0x1c`) when
/// that is above 0, else 0.0 (the compare leaves the FCC bit).
pub fn menu_sys_float_item_reset_value(c: &mut Cpu, item: u32) {
    let v = rdf(c, item + IT_F1C);
    let le = v.le(FpuF32(0));
    crate::abi::set_fcc(c, le);
    let cell = rd32(c, item + IT_F18);
    wr32(c, cell, if le { 0 } else { v.0 });
}

/// `MenuSysFloatItem_Measure` (0x2cdfa0): the row measure with the float table. Returns `out`.
pub fn menu_sys_float_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    measure_table(c, out, item, TABLE_FLOAT)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_item_ctor(c: &mut Cpu) {
    adapt(c, e_item_ctor)
}

fn e_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_ctor(c, a.w(0), a.w(1))))
}

fn a_item_dtor(c: &mut Cpu) {
    adapt(c, e_item_dtor)
}

fn e_item_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_dtor(c, a.w(0), a.w(1))?))
}

fn a_item_handle_input(c: &mut Cpu) {
    adapt(c, e_item_handle_input)
}

fn e_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_handle_input(c, a.w(0))?))
}

fn a_item_is_selectable(c: &mut Cpu) {
    adapt(c, e_item_is_selectable)
}

fn e_item_is_selectable(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_is_selectable(c, a.w(0))?))
}

fn a_item_is_visible(c: &mut Cpu) {
    adapt(c, e_item_is_visible)
}

fn e_item_is_visible(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_is_visible(c, a.w(0))))
}

fn a_item_set_visible(c: &mut Cpu) {
    adapt(c, e_item_set_visible)
}

fn e_item_set_visible(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_set_visible(c, a.w(0), a.w(1))))
}

fn a_item_is_disabled(c: &mut Cpu) {
    adapt(c, e_item_is_disabled)
}

fn e_item_is_disabled(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_is_disabled(c, a.w(0))))
}

fn a_item_get_input_code(c: &mut Cpu) {
    adapt(c, e_item_get_input_code)
}

fn e_item_get_input_code(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_get_input_code(c, a.w(0))?))
}

fn a_page_ctor(c: &mut Cpu) {
    adapt(c, e_page_ctor)
}

fn e_page_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_ctor(c, a.w(0))))
}

fn a_page_dtor(c: &mut Cpu) {
    adapt(c, e_page_dtor)
}

fn e_page_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_dtor(c, a.w(0), a.w(1))?))
}

fn a_page_validate_selection(c: &mut Cpu) {
    adapt(c, e_page_validate_selection)
}

fn e_page_validate_selection(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_validate_selection(c, a.w(0))?))
}

fn a_page_select_next(c: &mut Cpu) {
    adapt(c, e_page_select_next)
}

fn e_page_select_next(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_select_next(c, a.w(0))?))
}

fn a_page_select_prev(c: &mut Cpu) {
    adapt(c, e_page_select_prev)
}

fn e_page_select_prev(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_select_prev(c, a.w(0))?))
}

fn a_page_handle_input(c: &mut Cpu) {
    adapt(c, e_page_handle_input)
}

fn e_page_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_handle_input(c, a.w(0))?))
}

fn a_page_insert_item(c: &mut Cpu) {
    adapt(c, e_page_insert_item)
}

fn e_page_insert_item(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_insert_item(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_page_set_row_color(c: &mut Cpu) {
    adapt(c, e_page_set_row_color)
}

fn e_page_set_row_color(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_set_row_color(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_page_begin_draw(c: &mut Cpu) {
    adapt(c, e_page_begin_draw)
}

fn e_page_begin_draw(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(menu_sys_page_begin_draw(c)?))
}

fn a_page_end_draw(c: &mut Cpu) {
    adapt(c, e_page_end_draw)
}

fn e_page_end_draw(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(menu_sys_page_end_draw(c)?))
}

fn a_build_quad(c: &mut Cpu) {
    adapt(c, e_build_quad)
}

fn e_build_quad(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_build_quad(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_group_item_measure(c: &mut Cpu) {
    adapt(c, e_group_item_measure)
}

fn e_group_item_measure(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_measure(c, a.w(0), a.w(1))?))
}

/// Finish a function with no result that made calls.
fn done_unit(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_page_remove_all_items(c: &mut Cpu) {
    adapt(c, e_page_remove_all_items)
}

fn e_page_remove_all_items(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_remove_all_items(c, a.w(0));
    Ok(Out::VOID)
}

fn a_page_set_selection(c: &mut Cpu) {
    adapt(c, e_page_set_selection)
}

fn e_page_set_selection(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_set_selection(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_page_get_selected_index(c: &mut Cpu) {
    adapt(c, e_page_get_selected_index)
}

fn e_page_get_selected_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_get_selected_index(c, a.w(0))?))
}

fn a_page_get_selected_item(c: &mut Cpu) {
    adapt(c, e_page_get_selected_item)
}

fn e_page_get_selected_item(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_get_selected_item(c, a.w(0))?))
}

fn a_page_on_activate(c: &mut Cpu) {
    adapt(c, e_page_on_activate)
}

fn e_page_on_activate(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_on_activate(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_page_on_deactivate(c: &mut Cpu) {
    adapt(c, e_page_on_deactivate)
}

fn e_page_on_deactivate(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_on_deactivate(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_sys_dtor(c: &mut Cpu) {
    adapt(c, e_sys_dtor)
}

fn e_sys_dtor(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_sys_reset(c: &mut Cpu) {
    adapt(c, e_sys_reset)
}

fn e_sys_reset(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_reset(c, a.w(0));
    Ok(Out::VOID)
}

fn a_sys_update(c: &mut Cpu) {
    adapt(c, e_sys_update)
}

fn e_sys_update(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_sys_draw(c: &mut Cpu) {
    adapt(c, e_sys_draw)
}

fn e_sys_draw(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_draw(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_sys_push_page(c: &mut Cpu) {
    adapt(c, e_sys_push_page)
}

fn e_sys_push_page(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_push_page(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_sys_pop_page(c: &mut Cpu) {
    adapt(c, e_sys_pop_page)
}

fn e_sys_pop_page(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_pop_page(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_bool_item_handle_input(c: &mut Cpu) {
    adapt(c, e_bool_item_handle_input)
}

fn e_bool_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_bool_item_handle_input(c, a.w(0))?))
}

fn a_bool_item_draw(c: &mut Cpu) {
    adapt(c, e_bool_item_draw)
}

fn e_bool_item_draw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_bool_item_draw(c, a.w(0), a.w(1))?))
}

fn a_enum_item_draw(c: &mut Cpu) {
    adapt(c, e_enum_item_draw)
}

fn e_enum_item_draw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_enum_item_draw(c, a.w(0), a.w(1))?))
}

fn a_submenu_item_ctor(c: &mut Cpu) {
    adapt(c, e_submenu_item_ctor)
}

fn e_submenu_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_submenu_item_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_submenu_item_handle_input(c: &mut Cpu) {
    adapt(c, e_submenu_item_handle_input)
}

fn e_submenu_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_submenu_item_handle_input(c, a.w(0))?))
}

fn a_submenu_item_measure(c: &mut Cpu) {
    adapt(c, e_submenu_item_measure)
}

fn e_submenu_item_measure(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_submenu_item_measure(c, a.w(0), a.w(1))?))
}

fn a_back_item_ctor(c: &mut Cpu) {
    adapt(c, e_back_item_ctor)
}

fn e_back_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_back_item_ctor(c, a.w(0), a.w(1))?))
}

fn a_back_item_handle_input(c: &mut Cpu) {
    adapt(c, e_back_item_handle_input)
}

fn e_back_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_back_item_handle_input(c, a.w(0))?))
}

// --- List 3 adapters. ----------------------------------------------------------------------------

fn a_measure(c: &mut Cpu, f: fn(&mut Cpu, u32, u32) -> R<u32>) {
    let ra = c.g[RA][0];
    let r = f(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}
fn a_back_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_back_item_measure);
}
fn a_action_item_ctor(c: &mut Cpu) {
    adapt(c, e_action_item_ctor)
}

fn e_action_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_action_item_ctor(c, a.w(0))?))
}
fn a_action_item_ctor_3(c: &mut Cpu) {
    adapt(c, e_action_item_ctor_3)
}

fn e_action_item_ctor_3(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_action_item_ctor_3(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}
fn a_action_item_handle_input(c: &mut Cpu) {
    adapt(c, e_action_item_handle_input)
}

fn e_action_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menusysactionitem_handle_input(c, a.w(0))?))
}
fn a_action_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_action_item_measure);
}
fn a_action_item_draw(c: &mut Cpu) {
    adapt(c, e_action_item_draw)
}

fn e_action_item_draw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_action_item_draw(c, a.w(0), a.w(1))?))
}
fn a_callback_item_handle_input(c: &mut Cpu) {
    adapt(c, e_callback_item_handle_input)
}

fn e_callback_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_callback_item_handle_input(c, a.w(0))?))
}
fn a_callback_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_callback_item_measure);
}
fn a_label_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_label_item_measure);
}
fn a_spacer_item_measure(c: &mut Cpu) {
    adapt(c, e_spacer_item_measure)
}

fn e_spacer_item_measure(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_spacer_item_measure(c, a.w(0), a.w(1))))
}
fn a_int8_item_reset_value(c: &mut Cpu) {
    adapt(c, e_int8_item_reset_value)
}

fn e_int8_item_reset_value(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_int8_item_reset_value(c, a.w(0));
    Ok(Out::VOID)
}
fn a_int8_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_int8_item_measure);
}
fn a_int8_item_draw(c: &mut Cpu) {
    adapt(c, e_int8_item_draw)
}

fn e_int8_item_draw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int8_item_draw(c, a.w(0), a.w(1))?))
}
fn a_int_item_ctor_3(c: &mut Cpu) {
    adapt(c, e_int_item_ctor_3)
}

fn e_int_item_ctor_3(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int_item_ctor_3(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
    )?))
}
fn a_int_item_reset_value(c: &mut Cpu) {
    adapt(c, e_int_item_reset_value)
}

fn e_int_item_reset_value(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_int_item_reset_value(c, a.w(0));
    Ok(Out::VOID)
}
fn a_int_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_int_item_measure);
}
fn a_int_item_draw(c: &mut Cpu) {
    adapt(c, e_int_item_draw)
}

fn e_int_item_draw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int_item_draw(c, a.w(0), a.w(1))?))
}
fn a_float_item_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (lo, hi) = (farg(c, 0).0, farg(c, 1).0);
    let r = menu_sys_float_item_ctor_2(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), lo, hi);
    done(c, ra, r);
}
fn a_float_item_reset_value(c: &mut Cpu) {
    adapt(c, e_float_item_reset_value)
}

fn e_float_item_reset_value(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_float_item_reset_value(c, a.w(0));
    Ok(Out::VOID)
}
fn a_float_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_float_item_measure);
}

// --- List `list-n6-util-menu-4`: the float, text edit, colour, group, vector label and point items,
// the script manager's object hooks and the world's rider getters. -----------------------------
//
// The float items' text goes through `MenuSys_FormatFloat` (a string object in a frame buffer, `f12`
// the value) or `sprintf` with a soft double (`__extendsfdf2`: the double is a full 64-bit `v0`, and
// goes on in a full 64-bit argument register, so those calls set the registers by hand). The
// callee-saved FPU registers and the rectangle scratch of the old bodies are Rust locals; the
// rectangles the measures and the group's draw produce are copied out word by word (the old bodies
// used unaligned doubleword moves; the game's rectangles are aligned).

/// `cBXString::~cBXString(this, flags)`.
const STRING_DTOR: u32 = 0x0031_8260;
/// `__extendsfdf2`: the float in `f12`, the double in `v0` (64 bits).
const EXTEND_FLOAT: u32 = 0x0041_3af8;
/// `strncpy(dst, src, n)`.
const STRNCPY: u32 = 0x0041_6ce0;
/// `Font_MeasureText(font, text, 0, 0)` with the font's scale in `f12` / `f13`: the width in `f0`.
const FONT_MEASURE_TEXT: u32 = 0x0039_1fb0;
/// `cWScriptMan::onObjectTrigger(this, source, volume, obj)`.
const WSCRIPT_ON_OBJECT_TRIGGER: u32 = 0x0030_a060;
/// `cWScriptMan::hasObjScript3(this, obj)`.
const WSCRIPT_HAS_OBJ_SCRIPT3: u32 = 0x0030_a2e8;
/// `cWScriptMan::runObjScript3(this, obj)`.
const WSCRIPT_RUN_OBJ_SCRIPT3: u32 = 0x0030_a548;
/// `cWScriptMan::runObjScript5(this, obj)`.
const WSCRIPT_RUN_OBJ_SCRIPT5: u32 = 0x0030_a688;

// Globals (`gp + off`, `gp - off`).
/// `cWScriptMan::TheWScriptMan` (`gp + 0xce8`).
const GP_WSCRIPT_MAN: u32 = 0xce8;
/// The radians to degrees factor of the range item (`gp - 0x3fb4`).
const GP_DEGREES: u32 = 0x3fb4;
/// The world pointer (`gp - 0x848`).
const GP_WORLD: u32 = 0x848;

/// `App + 0x84`: the pointer to the game module; its `+0xc` is the AI (`Ai.riders` hold the rider slots; a rider
/// is at `slot + 0x6c0`).
const GAME_MODULE_AT: u32 = 0x84;
#[cfg(test)]
const WD_RIDERS: u32 = GAME_MODULE_AT;
/// `GameModule.ai`.
#[cfg(test)]
const WD_AI: u32 = 0xc;
#[cfg(test)]
const RD_LIST: u32 = WD_AI;
#[cfg(test)]
const LS_SLOTS: u32 = 0x28;
const RIDER_OFFSET: u32 = 0x6c0;

// The item vtable's slots the group calls (`slot * 8`): its draw and its slot 8.
const IVT_DRAW: u32 = 5;
const IVT_V08: u32 = 8;

// The group item's own menu (a `cMenu` at `+0x18`).
const GR_MENU: u32 = 0x18;

// The float item (`value` pointer at `+0x18`, scale `+0x24`, bias `+0x28`).
// The text edit item's vtable (`0x486ac0`), the colour channel's (`0x486a70`), the colour
// swatch's (`0x486968`).
const TEXT_EDIT_VTABLE: u32 = 0x0048_6ac0;
const COLOR_CHANNEL_VTABLE: u32 = 0x0048_6a70;
const COLOR_SWATCH_VTABLE: u32 = 0x0048_6968;
/// The text edit item's copied name (`+0x18`, 15 characters and a terminator at `+0x27`).
const TE_NAME_END: u32 = 0x27;
/// The vector label's format (`0x486720`), the range item's (`0x4a39c8`), the point item's second
/// text (`0x486748`).
const VECTOR_FORMAT: u32 = 0x0048_6720;
const RANGE_FORMAT: u32 = 0x004a_39c8;
const POINT_SECOND_TEXT: u32 = 0x0048_6748;
/// The colour swatch's extra width (36.0) and its minimum height (29.0).
const SWATCH_EXTRA_W: u32 = 0x4210_0000;
const SWATCH_MIN_H: u32 = 0x41e8_0000;
/// The point item's edit state (`+0x40`, a signed word, positive while editing).
const P2_EDIT: u32 = 0x40;
/// The font's line height (an integer word, `max_char_height`).
#[cfg(test)]
const FONT_LINE: u32 = 0x14;

/// Read a word from an address of any alignment (the old bodies' `ldl`/`ldr` pairs).
fn rd32u(c: &mut Cpu, a: u32) -> u32 {
    let mut v = 0u32;
    for i in 0..4u32 {
        v |= ((c.lbu(a.wrapping_add(i)) as u32) & 0xff) << (8 * i);
    }
    v
}

/// `__extendsfdf2(f12 = bits)`: the double (all 64 bits of `v0`).
fn extend_double(c: &mut Cpu, bits: u32) -> R<u64> {
    c.f[12] = bits;
    gcall(c, EXTEND_FLOAT, [0u32; 0])?;
    Ok(c.g[V0][0])
}

/// A call whose argument registers (`a0`..`a3`, `t0`) are full 64-bit words (soft doubles).
fn call64(c: &mut Cpu, f: u32, a: &[u64]) -> R<u32> {
    assert!(a.len() <= 5);
    Ok(icall(c, f, &Args::whole_zeroed(a, 5))?.word())
}

/// `TheWScriptMan` (`gp + 0xce8`).
fn wscript_man(c: &mut Cpu) -> u32 {
    let g = gp(c);
    rd32(c, g.wrapping_add(GP_WSCRIPT_MAN))
}

/// `void MenuSysFloatItem_Draw(item, ctx)` (0x2ce100): the text of `*value * scale + bias` in a
/// string object (a frame buffer), the row drawn with it, the string destroyed (`flags` 2).
pub fn menu_sys_float_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<()> {
    lend(c, 0x40, |c, buf| {
        let cell = rd32(c, item + IT_F18);
        let scale = rdf(c, item + IT_F24);
        let value = rdf(c, cell);
        let bias = rdf(c, item + IT_F28);
        crate::menu_8::call_format_float(c, buf, ((value * scale) + bias).0)?;
        let text_ptr = rd32(c, buf);
        let text = rd32(c, item + IT_F14);
        gcall5(c, ITEM_DRAW_ROW, [item, ctx, text, 0], text_ptr)?;
        gcall(c, STRING_DTOR, [buf, 2])?;
        Ok(())
    })
}

/// `MenuSysFloatRangeItem_Measure` (0x2ce368): the row measure with the float table. Returns
/// `out`.
pub fn menu_sys_float_range_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    measure_table(c, out, item, TABLE_FLOAT)
}

/// `MenuSysFloatRangeItem_Draw` (0x2ce3a0): the item's float (`*(+0x18)`) times the degrees factor,
/// as a double through `sprintf` into a frame buffer, the row drawn with it. Returns the row's
/// result.
pub fn menu_sys_float_range_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    lend(c, 0xb0, |c, buf| {
        let g = gp(c);
        let degrees = rdf(c, g.wrapping_sub(GP_DEGREES));
        let cell = rd32(c, item + IT_F18);
        let value = rdf(c, cell);
        let d = extend_double(c, (value * degrees).0)?;
        call64(c, SPRINTF, &[sx(buf), sx(RANGE_FORMAT), d])?;
        let text = rd32(c, item + IT_F14);
        gcall5(c, ITEM_DRAW_ROW, [item, ctx, text, 0], buf)
    })
}

/// `MenuSysTextEditItem_ctor(this, a1, name)` (0x2ce418): the base item with id -1 (`name` goes on
/// to it), the field `+0x14` (`a1`), `+0x28` = 0, the vtable, the name (15 characters) copied to
/// `+0x18` and terminated at `+0x27`. Returns `this`.
pub fn menu_sys_text_edit_item_ctor(c: &mut Cpu, this: u32, a1: u32, name: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_F14, a1);
    wr32(c, this + IT_F28, 0);
    wr32(c, this + IT_VTABLE, TEXT_EDIT_VTABLE);
    gcall(c, STRNCPY, [this + IT_F18, name, 0xf])?;
    c.sb(this + TE_NAME_END, 0u64);
    Ok(this)
}

/// `MenuSysColorChannelItem_ctor(this, a1, a2)` (0x2ced20): the base item with id -1 (`a2` goes on
/// to it), the fields `+0x14` (`a1`), `+0x18` (`a2`), the vtable. Returns `this`.
pub fn menu_sys_color_channel_item_ctor(c: &mut Cpu, this: u32, a1: u32, a2: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_F14, a1);
    wr32(c, this + IT_F18, a2);
    wr32(c, this + IT_VTABLE, COLOR_CHANNEL_VTABLE);
    Ok(this)
}

/// `MenuSysColorSwatchItem_ctor(this, a1, a2)` (0x2cff28): as the channel item with the two
/// fields swapped (`+0x14` = `a2`, `+0x18` = `a1`). Returns `this`.
pub fn menu_sys_color_swatch_item_ctor(c: &mut Cpu, this: u32, a1: u32, a2: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_F14, a2);
    wr32(c, this + IT_F18, a1);
    wr32(c, this + IT_VTABLE, COLOR_SWATCH_VTABLE);
    Ok(this)
}

/// `MenuSysGroupItem_v08(this)` (0x2cf8d8): the group's own menu's focused item, its vtable slot 8
/// called on it. Returns the callee's result.
pub fn menu_sys_group_item_v08(c: &mut Cpu, this: u32) -> R<u32> {
    let item = call_page_get_selected_item(c, this + GR_MENU)?;
    gvcall(c, item, IT_VTABLE, IVT_V08, &[])
}

/// `MenuSysGroupItem_v10(this)` (0x2cfb28): the owning page's vtable slot 4 (`PVT_ACTION`) called
/// with the group. Returns the callee's result.
pub fn menu_sys_group_item_v10(c: &mut Cpu, this: u32) -> R<u32> {
    let owner = rd32(c, this + GR_OWNER);
    gvcall(c, owner, PG_VTABLE, PVT_ACTION, &[this])
}

/// `void cExpandMenuItem::render(sRect* r)` (0x2cfd28, `MenuSysGroupItem_Draw`): the rectangle `r`
/// is walked from the top; every visible item that is the shown one (or every visible item when the
/// group is the owner's focus item) gets a rectangle (`x` and `width` shifted by 20 for the rows
/// that are not the shown one, the running `y`, its own height) and its vtable slot 5 draws it; the
/// running `y` grows by the height the draw left in the rectangle.
pub fn menu_sys_group_item_draw(c: &mut Cpu, this: u32, rect: u32) -> R<()> {
    let x = FpuF32(rd32u(c, rect));
    let mut y = FpuF32(rd32u(c, rect + 4));
    let w = FpuF32(rd32u(c, rect + 8));
    if (rd32(c, this + GR_COUNT) as i32) > 0 {
        let mut i: u32 = 0;
        loop {
            let item = rd32(c, this + GR_ITEMS + 4 * i);
            if call_item_is_visible(c, item)? != 0 {
                let owner = rd32(c, this + GR_OWNER);
                let focus = call_page_get_selected_item(c, owner)?;
                let item = rd32(c, this + GR_ITEMS + 4 * i);
                let shown = rd32(c, this + GR_CURRENT);
                if this == focus || item == shown {
                    let at = this + GR_RECTS + 16 * i;
                    let indent = if item == shown {
                        FpuF32::ZERO
                    } else {
                        FpuF32::from_i32(20)
                    };
                    wr32(c, at + 4, y.0);
                    wr32(c, at + 8, (w - indent).0);
                    wr32(c, at, (x + indent).0);
                    let item = rd32(c, this + GR_ITEMS + 4 * i);
                    gvcall(c, item, IT_VTABLE, IVT_DRAW, &[at])?;
                    let height = rdf(c, at + 0xc);
                    y = y + height;
                }
            }
            i += 1;
            if (i as i32) >= rd32(c, this + GR_COUNT) as i32 {
                break;
            }
        }
    }
    Ok(())
}

/// `void cExpandMenuItem::onFocus(int mode)` (0x2cfe78, `MenuSysGroupItem_OnFocus`): the base's
/// `onFocus`, then the group's own menu selects its first item (mode 0) or its last (mode 1) and is
/// activated with the owner's menu system.
pub fn menu_sys_group_item_on_focus(c: &mut Cpu, this: u32, mode: u32) -> R<()> {
    call_item_on_focus(c, this, mode)?;
    let menu = this + GR_MENU;
    if mode == 0 {
        call_page_set_selection(c, menu, 0)?;
    } else if mode == 1 {
        call_page_set_selection(c, menu, 0xffff_ffff)?;
    }
    let owner = rd32(c, this + GR_OWNER);
    let sys = rd32(c, owner + PG_SYS);
    call_page_on_activate(c, menu, sys)?;
    Ok(())
}

/// `MenuSysColorSwatchItem_Measure(out, item)` (0x2cff88): the row measure of the item's text
/// (`+0x18`) into a frame buffer; the width grows by 36 and the height is at least 29. Returns
/// `out`.
pub fn menu_sys_color_swatch_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    lend(c, RECT_BYTES, |c, buf| {
        let text = rd32(c, item + IT_F18);
        gcall5(c, ITEM_MEASURE_ROW, [buf, item, text, 0], 0)?;
        let width = rdf(c, buf + 8) + FpuF32(SWATCH_EXTRA_W);
        let height = rdf(c, buf + 0xc).max(FpuF32(SWATCH_MIN_H));
        let (x, y) = (rd32(c, buf), rd32(c, buf + 4));
        wr32(c, out, x);
        wr32(c, out + 4, y);
        wr32(c, out + 8, width.0);
        wr32(c, out + 0xc, height.0);
        Ok(out)
    })
}

/// The three floats of a vector label's vector (`*(+0x14)`), each as a soft double (the vector is
/// read again for each).
fn vector_doubles(c: &mut Cpu, item: u32) -> R<[u64; 3]> {
    let mut d = [0u64; 3];
    for (k, slot) in d.iter_mut().enumerate() {
        let vec = rd32(c, item + IT_F14);
        let bits = rd32(c, vec + 4 * k as u32);
        *slot = extend_double(c, bits)?;
    }
    Ok(d)
}

/// `MenuSysVectorLabelItem_Measure(out, item)` (0x2d0450): the vector's three floats formatted
/// with `sprintf` into a frame buffer, the row measure of it. Returns `out`.
pub fn menu_sys_vector_label_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    lend(c, 0xe0, |c, buf| {
        let d = vector_doubles(c, item)?;
        call64(c, SPRINTF, &[sx(buf), sx(VECTOR_FORMAT), d[0], d[1], d[2]])?;
        let text = rd32(c, item + IT_F18);
        gcall5(c, ITEM_MEASURE_ROW, [out, item, text, 0], buf)?;
        Ok(out)
    })
}

/// `MenuSysVectorLabelItem_Draw(item, ctx)` (0x2d0500): as the measure, the row drawn. Returns the
/// row's result.
pub fn menu_sys_vector_label_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    lend(c, 0xe0, |c, buf| {
        let d = vector_doubles(c, item)?;
        call64(c, SPRINTF, &[sx(buf), sx(VECTOR_FORMAT), d[0], d[1], d[2]])?;
        let text = rd32(c, item + IT_F18);
        gcall5(c, ITEM_DRAW_ROW, [item, ctx, text, 0], buf)
    })
}

/// `MenuSysPoint2DItem_OnFocus(this, mode)` (0x2d08e0): the base's `onFocus`, the edit state
/// (`+0x40`) cleared.
pub fn menu_sys_point2d_item_on_focus(c: &mut Cpu, this: u32, mode: u32) -> R<()> {
    call_item_on_focus(c, this, mode)?;
    wr32(c, this + P2_EDIT, 0);
    Ok(())
}

/// The font of the item's menu system (`owner->MenuSys->font`).
fn point_font(c: &mut Cpu, item: u32) -> u32 {
    let owner = rd32(c, item + IT_OWNER);
    let sys = rd32(c, owner + PG_SYS);
    rd32(c, sys + SY_FONT)
}

/// The font's integer line height times its y base scale.
fn font_line_height(c: &mut Cpu, font: u32) -> FpuF32 {
    read_font(c, font, |f| {
        FpuF32::from_i32(f.max_char_height) * FpuF32::from_f32(f.base_scale[1])
    })
}

/// The width of a text through `Font_MeasureText(font, text, 0, 0)` with the font's two floats in
/// `f12` / `f13`: the width in `f0`.
fn measure_text_width(c: &mut Cpu, font: u32, text: u32) -> R<FpuF32> {
    let [f12, f13] = read_font(c, font, |f| f.scale.map(f32::to_bits));
    c.f[12] = f12;
    c.f[13] = f13;
    gcall(c, FONT_MEASURE_TEXT, [font, text, 0, 0])?;
    Ok(FpuF32(c.f[0]))
}

/// `MenuSysPoint2DItem_Measure(out, item)` (0x2d0d48): the rectangle (0, 0, width, height) of a
/// 2D point row. The width is 164 more than the wider of the item's text and the second text
/// (`Font_MeasureText` with the font's two floats). The height is a line (the font's integer line
/// height times its scale) plus 12, or, while this item is the page's focus item and edited
/// (`+0x40` non-zero), the larger of 80 and twice a line plus 6, plus 24. Returns `out`.
pub fn menu_sys_point2d_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    let owner = rd32(c, item + IT_OWNER);
    let focus = call_page_get_selected_item(c, owner)?;
    // `sltu 0, v0`: any non-zero word counts, a negative one too.
    let editing = item == focus && rd32(c, item + P2_EDIT) != 0;
    let label = rd32(c, item + IT_F14);
    let font = point_font(c, item);
    let line = font_line_height(c, font);
    let mut width = measure_text_width(c, font, label)?;
    let font2 = point_font(c, item);
    let second = measure_text_width(c, font2, POINT_SECOND_TEXT)?;
    if c_lt_s(c, width, second) {
        width = second;
    }
    let height = if editing {
        let one = (line + line) + FpuF32(0x40c0_0000);
        let eighty = FpuF32::from_i32(0x50);
        if c_lt_s(c, one, eighty) {
            eighty + FpuF32(0x41c0_0000)
        } else {
            one + FpuF32(0x41c0_0000)
        }
    } else {
        let font3 = point_font(c, item);
        font_line_height(c, font3) + FpuF32(0x4140_0000)
    };
    let total = (FpuF32::from_i32(100) + width) + FpuF32(0x4280_0000);
    wr32(c, out, 0);
    wr32(c, out + 4, 0);
    wr32(c, out + 8, total.0);
    wr32(c, out + 0xc, height.0);
    Ok(out)
}

/// `WScriptMan_ObjTriggerHook(source, volume, obj)` (0x2d19b8): `TheWScriptMan->onObjectTrigger(
/// source, volume, obj)`. Returns the callee's result.
pub fn wscript_man_obj_trigger_hook(c: &mut Cpu, source: u32, volume: u32, obj: u32) -> R<u32> {
    let man = wscript_man(c);
    gcall(c, WSCRIPT_ON_OBJECT_TRIGGER, [man, source, volume, obj])
}

/// `WScriptMan_TryRunObjScript3(obj)` (0x2d1a30): when the manager has a script of kind 3 for the
/// object, run it (the manager read again) and answer 1, else 0.
pub fn wscript_man_try_run_obj_script3(c: &mut Cpu, obj: u32) -> R<u32> {
    let man = wscript_man(c);
    if gcall(c, WSCRIPT_HAS_OBJ_SCRIPT3, [man, obj])? == 0 {
        return Ok(0);
    }
    let man = wscript_man(c);
    gcall(c, WSCRIPT_RUN_OBJ_SCRIPT3, [man, obj])?;
    Ok(1)
}

/// `WScriptMan_RunObjScript5Hook(obj)` (0x2d1ac8): `TheWScriptMan->runObjScript5(obj)`. Returns the
/// callee's result.
pub fn wscript_man_run_obj_script5_hook(c: &mut Cpu, obj: u32) -> R<u32> {
    let man = wscript_man(c);
    gcall(c, WSCRIPT_RUN_OBJ_SCRIPT5, [man, obj])
}

/// The game module (the pointer at `App + 0x84`, `App` at `gp - 0x848`).
fn world_holder(c: &mut Cpu) -> u32 {
    let g = gp(c);
    let world = rd32(c, g.wrapping_sub(GP_WORLD));
    rd32(c, world.wrapping_add(GAME_MODULE_AT))
}

/// The world's rider list record: the game module's AI.
fn world_rider_list(c: &mut Cpu) -> u32 {
    let holder = world_holder(c);
    c.read_object::<GameModule, _>(holder, |g| g.ai)
}

/// The AI's rider slot `index`; a slot past the table halts (`pc` names the function).
fn ai_rider_slot(c: &mut Cpu, ai: u32, index: u32, pc: u32) -> Option<u32> {
    if index >= 6 {
        c.fatal(pc, "AI rider slot past the rider table");
        return None;
    }
    Some(c.read_object::<Ai, _>(ai, |a| a.riders[index as usize]))
}

/// `int World_GetRiderCount()` (0x2d1af0): the world's rider list count.
pub fn world_get_rider_count(c: &mut Cpu) -> u32 {
    let list = world_rider_list(c);
    c.read_object::<Ai, _>(list, |a| a.riders_allocated as u32)
}

/// `Rider* World_GetRider(int index)` (0x2d1b08): the rider of a slot of the world's rider list
/// (slot content + 0x6c0), 0 when the slot is empty.
pub fn world_get_rider(c: &mut Cpu, index: u32) -> u32 {
    let list = world_rider_list(c);
    let Some(slot) = ai_rider_slot(c, list, index, 0x002d_1b08) else {
        return 0;
    };
    if slot == 0 {
        0
    } else {
        slot.wrapping_add(RIDER_OFFSET)
    }
}

// --- List `list-n6-util-menu-4` adapters. -------------------------------------------------------

fn a_float_item_draw(c: &mut Cpu) {
    adapt(c, e_float_item_draw)
}

fn e_float_item_draw(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_float_item_draw(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_float_range_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_float_range_item_measure);
}
fn a_float_range_item_draw(c: &mut Cpu) {
    adapt(c, e_float_range_item_draw)
}

fn e_float_range_item_draw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_float_range_item_draw(
        c,
        a.w(0),
        a.w(1),
    )?))
}
fn a_text_edit_item_ctor(c: &mut Cpu) {
    adapt(c, e_text_edit_item_ctor)
}

fn e_text_edit_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_text_edit_item_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}
fn a_color_channel_item_ctor(c: &mut Cpu) {
    adapt(c, e_color_channel_item_ctor)
}

fn e_color_channel_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_channel_item_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}
fn a_color_swatch_item_ctor(c: &mut Cpu) {
    adapt(c, e_color_swatch_item_ctor)
}

fn e_color_swatch_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_swatch_item_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}
fn a_group_item_v08(c: &mut Cpu) {
    adapt(c, e_group_item_v08)
}

fn e_group_item_v08(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_v08(c, a.w(0))?))
}
fn a_group_item_v10(c: &mut Cpu) {
    adapt(c, e_group_item_v10)
}

fn e_group_item_v10(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_v10(c, a.w(0))?))
}
fn a_group_item_draw(c: &mut Cpu) {
    adapt(c, e_group_item_draw)
}

fn e_group_item_draw(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_group_item_draw(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_group_item_on_focus(c: &mut Cpu) {
    adapt(c, e_group_item_on_focus)
}

fn e_group_item_on_focus(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_group_item_on_focus(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_color_swatch_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_color_swatch_item_measure);
}
fn a_vector_label_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_vector_label_item_measure);
}
fn a_vector_label_item_draw(c: &mut Cpu) {
    adapt(c, e_vector_label_item_draw)
}

fn e_vector_label_item_draw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_vector_label_item_draw(
        c,
        a.w(0),
        a.w(1),
    )?))
}
fn a_point2d_item_on_focus(c: &mut Cpu) {
    adapt(c, e_point2d_item_on_focus)
}

fn e_point2d_item_on_focus(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_point2d_item_on_focus(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_point2d_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_point2d_item_measure);
}
fn a_wscript_man_obj_trigger_hook(c: &mut Cpu) {
    adapt(c, e_wscript_man_obj_trigger_hook)
}

fn e_wscript_man_obj_trigger_hook(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_obj_trigger_hook(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}
fn a_wscript_man_try_run_obj_script3(c: &mut Cpu) {
    adapt(c, e_wscript_man_try_run_obj_script3)
}

fn e_wscript_man_try_run_obj_script3(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_try_run_obj_script3(c, a.w(0))?))
}
fn a_wscript_man_run_obj_script5_hook(c: &mut Cpu) {
    adapt(c, e_wscript_man_run_obj_script5_hook)
}

fn e_wscript_man_run_obj_script5_hook(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_run_obj_script5_hook(c, a.w(0))?))
}
fn a_world_get_rider_count(c: &mut Cpu) {
    adapt(c, e_world_get_rider_count)
}

fn e_world_get_rider_count(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(world_get_rider_count(c)))
}
fn a_world_get_rider(c: &mut Cpu) {
    adapt(c, e_world_get_rider)
}

fn e_world_get_rider(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_get_rider(c, a.w(0))))
}

// --- List `list-n6-util-menu-5`. ---------------------------------------------------------------

const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;
const ITEM_DRAW_ROW_TEXT: u32 = 0x002c_a768;
const MENU_SYS_LEFT_AXIS: u32 = 0x002c_c260;
const MENU_SYS_RIGHT_AXIS: u32 = 0x002c_c280;
const MENU_SYS_UP_AXIS: u32 = 0x002c_c2a0;
const MENU_SYS_DOWN_AXIS: u32 = 0x002c_c2c0;
const MENU_SYS_SLOW_MOD: u32 = 0x002c_c2e0;
const MENU_SYS_FINE_MOD: u32 = 0x002c_c318;
const WSCRIPT_HAS_KILL_SCRIPT: u32 = 0x0030_a598;
const WSCRIPT_RUN_KILL_SCRIPT: u32 = 0x0030_a5c0;
const WSCRIPT_RUN_OBJ_SCRIPT0: u32 = 0x0030_a610;
const FOCUS_MAN_ADD_OBJECT: u32 = 0x0010_32c0;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_NEW_RACE_GET_TRACK_PEAK: u32 = 0x0014_4c98;

#[cfg(test)]
const WD_FLAG_MANAGER: u32 = 0x70;
/// The text colour words of the focused and the other rows (after the box colours).
const ROW_COLOR_ON: u32 = 0x004d_53a0;
const ROW_COLOR_OFF: u32 = 0x004d_53b0;
/// The vtable slots: the module object's `loseFocus`-like slot 7, the rider's position slot 5.
const MOD_SLOT7: u32 = 7;
const RIDER_POSITION_SLOT: u32 = 5;

const F_ONE: FpuF32 = FpuF32(0x3f80_0000);
const F_HALF: FpuF32 = FpuF32(0x3f00_0000);
const F_TWO: u32 = 0x4000_0000;
const F_SIX: FpuF32 = FpuF32(0x40c0_0000);
const F_TWELVE: FpuF32 = FpuF32(0x4140_0000);
const F_SIXTEEN: FpuF32 = FpuF32(0x4180_0000);
const F_THIRTY_TWO: FpuF32 = FpuF32(0x4200_0000);
const F_HUNDRED: FpuF32 = FpuF32(0x42c8_0000);

/// A call with the three arguments after `t0` set too (`t0`, `t1`, `t2`).
fn gcall_t(c: &mut Cpu, f: u32, a: [u32; 4], t: [u32; 3]) -> R<u32> {
    c.g[T0][0] = sx(t[0]);
    c.g[T1][0] = sx(t[1]);
    c.g[T2][0] = sx(t[2]);
    gcall(c, f, a)
}

/// The font's colour set to the 16 bytes at `src` (any alignment).
fn set_font_color(c: &mut Cpu, font: u32, src: u32) {
    let mut w = [0f32; 4];
    for (k, x) in w.iter_mut().enumerate() {
        let b = std::array::from_fn(|i| c.lbu(src.wrapping_add(4 * k as u32 + i as u32)) as u8);
        *x = f32::from_le_bytes(b);
    }
    with_font(c, font, |f| f.color = w);
}

/// Copy 16 bytes between addresses of any alignment (the old bodies' `ldl`/`ldr`, `sdl`/`sdr`
/// pairs: both halves are loaded before the first store).
fn copy16(c: &mut Cpu, dst: u32, src: u32) {
    let b = read16(c, src);
    write16(c, dst, &b);
}

/// The 16 bytes at `src` (a rectangle), read byte by byte.
fn read16(c: &mut Cpu, src: u32) -> [u8; 16] {
    let mut b = [0u8; 16];
    for (i, x) in b.iter_mut().enumerate() {
        *x = c.lbu(src.wrapping_add(i as u32)) as u8;
    }
    b
}

/// Store 16 bytes at `dst` byte by byte.
fn write16(c: &mut Cpu, dst: u32, b: &[u8; 16]) {
    for (i, x) in b.iter().enumerate() {
        c.sb(dst.wrapping_add(i as u32), *x as u64);
    }
}

/// The width (`+8`) of a rectangle held as bytes.
fn rect_width(b: &[u8; 16]) -> FpuF32 {
    FpuF32(u32::from_le_bytes([b[8], b[9], b[10], b[11]]))
}

/// `void MenuSysItem_OnFocus(item, mode)` (0x2ca368): nothing. (`OnBlur` at 0x2ca370 is the
/// same.)
pub fn menu_sys_item_on_focus(_c: &mut Cpu, _item: u32, _mode: u32) {}

/// `void MenuSysItem_OnBlur(item)` (0x2ca370): nothing.
pub fn menu_sys_item_on_blur(_c: &mut Cpu, _item: u32) {}

/// `int MenuSysPage_OnAction(page, ...)` (0x2cad48): 0.
pub fn menu_sys_page_on_action(_c: &mut Cpu, _page: u32) -> u32 {
    0
}

/// `void ModObj_CallSlot7(obj)` (0x2d1b30): the object's vtable slot 7 (`{delta, fn}` at
/// `vtable + 0x38`) with the adjusted `this`. Returns the callee's `v0`.
pub fn mod_obj_call_slot7(c: &mut Cpu, obj: u32) -> R<u32> {
    gvcall(c, obj, 0, MOD_SLOT7, &[])
}

/// `void World_GetRiderPosition(int i)` (0x2d1b58): slot 5 of the vtable of the object
/// `slot(i) + 0x6c0` of the world's rider list (an empty slot is not checked), with the adjusted
/// `this`. Returns the callee's `v0`.
pub fn world_get_rider_position(c: &mut Cpu, index: u32) -> R<u32> {
    let list = world_rider_list(c);
    let Some(slot) = ai_rider_slot(c, list, index, 0x002d_1b58) else {
        return Ok(0);
    };
    let rider = slot.wrapping_add(RIDER_OFFSET);
    gvcall(c, rider, 0, RIDER_POSITION_SLOT, &[])
}

/// `int World_GetAIFrameCount()` (0x2d1c98): the current AI's frame counter.
pub fn world_get_ai_frame_count(c: &mut Cpu) -> u32 {
    let ai = world_rider_list(c);
    c.read_object::<Ai, _>(ai, |a| a.tick as u32)
}

/// `FlagManager* World_GetFlagManager()` (0x2d1cb0): the AI manager's flag manager.
pub fn world_get_flag_manager(c: &mut Cpu) -> u32 {
    let holder = world_holder(c);
    c.read_object::<GameModule, _>(holder, |g| g.flag_manager)
}

/// `int World_GetPeakNumber()` (0x2d1ba0): the current track's peak counted from 1: the new-race
/// interface (kind 0) of the BE library's track peak, plus 1.
pub fn world_get_peak_number(c: &mut Cpu) -> R<u32> {
    let library = gcall(c, BE_LIBRARY_GET_INSTANCE, [0u32; 0])?;
    let race = gcall(c, BE_LIBRARY_GET_INTERFACE, [library, 0])?;
    let peak = gcall(c, BE_NEW_RACE_GET_TRACK_PEAK, [race])?;
    Ok(peak.wrapping_add(1))
}

/// `int WScriptMan_TryRunKillScript(int id)` (0x2d19e8): when the script manager has a kill
/// script for `id` (the manager read again for each call), run it and answer 1, else 0.
pub fn wscript_man_try_run_kill_script(c: &mut Cpu, id: u32) -> R<u32> {
    let man = wscript_man(c);
    if gcall(c, WSCRIPT_HAS_KILL_SCRIPT, [man, id])? == 0 {
        return Ok(0);
    }
    let man = wscript_man(c);
    gcall(c, WSCRIPT_RUN_KILL_SCRIPT, [man, id])?;
    Ok(1)
}

/// `void World_AddFocusObject(obj)` (0x2d1bf0): the focus manager of the world's current AI
/// takes the object.
pub fn world_add_focus_object(c: &mut Cpu, obj: u32) -> R<u32> {
    let ai = world_rider_list(c);
    let focus = c.read_object::<Ai, _>(ai, |a| a.focus_man);
    gcall(c, FOCUS_MAN_ADD_OBJECT, [focus, obj])
}

/// `void WScriptMan_RunObjScript0Hook(inst)` (0x2d1a78): `TheWScriptMan->doOnInitScript(inst)`.
pub fn wscriptman_run_obj_script0_hook(c: &mut Cpu, inst: u32) -> R<u32> {
    let man = wscript_man(c);
    gcall(c, WSCRIPT_RUN_OBJ_SCRIPT0, [man, inst])
}

/// The item wrappers of the menu axis queries (`MenuSysItem_Get*Axis`, `Is*ModHeld`): the query
/// `f` of the item's menu system (`owner + 0x124`). Returns the callee's `v0` (`f0` stays).
fn item_sys_query(c: &mut Cpu, item: u32, f: u32) -> R<u32> {
    let owner = rd32(c, item + IT_OWNER);
    let sys = rd32(c, owner + PG_SYS);
    gcall(c, f, [sys])
}

/// `float MenuSysItem_GetLeftAxis(item)` (0x2ca408).
pub fn menu_sys_item_get_left_axis(c: &mut Cpu, item: u32) -> R<u32> {
    item_sys_query(c, item, MENU_SYS_LEFT_AXIS)
}

/// `float MenuSysItem_GetRightAxis(item)` (0x2ca428).
pub fn menu_sys_item_get_right_axis(c: &mut Cpu, item: u32) -> R<u32> {
    item_sys_query(c, item, MENU_SYS_RIGHT_AXIS)
}

/// `float MenuSysItem_GetUpAxis(item)` (0x2ca448).
pub fn menu_sys_item_get_up_axis(c: &mut Cpu, item: u32) -> R<u32> {
    item_sys_query(c, item, MENU_SYS_UP_AXIS)
}

/// `float MenuSysItem_GetDownAxis(item)` (0x2ca468).
pub fn menu_sys_item_get_down_axis(c: &mut Cpu, item: u32) -> R<u32> {
    item_sys_query(c, item, MENU_SYS_DOWN_AXIS)
}

/// `bool MenuSysItem_IsSlowModHeld(item)` (0x2ca488).
pub fn menu_sys_item_is_slow_mod_held(c: &mut Cpu, item: u32) -> R<u32> {
    item_sys_query(c, item, MENU_SYS_SLOW_MOD)
}

/// `bool MenuSysItem_IsFineModHeld(item)` (0x2ca4a8).
pub fn menu_sys_item_is_fine_mod_held(c: &mut Cpu, item: u32) -> R<u32> {
    item_sys_query(c, item, MENU_SYS_FINE_MOD)
}

/// The width of a text in the item's menu font (the font read again for each call, as the old
/// body does).
fn row_text_width(c: &mut Cpu, item: u32, text: u32) -> R<FpuF32> {
    let font = point_font(c, item);
    measure_text_width(c, font, text)
}

/// `MenuSysItem_MeasureRow(out, item, left, center, right)` (0x2ca4c8, `cMenuItem::textPreRender`):
/// the rectangle (0, 0, width, height) of a row of up to three texts. The height is the font's
/// integer line height times its base y scale times the y scale ratio, plus 12. With all three
/// texts the width is the centre text plus twice the wider of left and right (the wider one
/// measured again), plus 32; otherwise the sum of the given texts, plus 16 when at least two are
/// given. The width is then at least 100, plus 32. The x scale ratio the old body computes goes
/// nowhere and is not computed. Returns `out`.
pub fn menu_sys_item_measure_row(
    c: &mut Cpu,
    out: u32,
    item: u32,
    left: u32,
    center: u32,
    right: u32,
) -> R<u32> {
    let font = point_font(c, item);
    let (line, base_y, scale_y) = read_font(c, font, |f| {
        (
            FpuF32::from_i32(f.max_char_height),
            FpuF32::from_f32(f.base_scale[1]),
            FpuF32::from_f32(f.scale[1]),
        )
    });
    let ratio_y = scale_y.div(base_y);
    let height = (line * base_y) * ratio_y;
    let width = if left != 0 && center != 0 && right != 0 {
        let wc = row_text_width(c, item, center)?;
        let wl = row_text_width(c, item, left)?;
        let wr = row_text_width(c, item, right)?;
        let wider = if c_lt_s(c, wr, wl) { left } else { right };
        let wm = row_text_width(c, item, wider)?;
        (wc + (wm + wm)) + F_THIRTY_TWO
    } else {
        let mut w = FpuF32::ZERO;
        if left != 0 {
            w = row_text_width(c, item, left)?;
        }
        if center != 0 {
            w = w + row_text_width(c, item, center)?;
        }
        if right != 0 {
            w = w + row_text_width(c, item, right)?;
        }
        if (left != 0 && (center != 0 || right != 0)) || (center != 0 && right != 0) {
            w = w + F_SIXTEEN;
        }
        w
    };
    let height = height + F_TWELVE;
    let width = width.max(F_HUNDRED) + F_THIRTY_TWO;
    wr32(c, out, 0);
    wr32(c, out + 4, 0);
    wr32(c, out + 8, width.0);
    wr32(c, out + 0xc, height.0);
    Ok(out)
}

/// Draw one text of a row at `(x, y)` with the item's menu font (`Font_DrawText(font, text)` with
/// the position in `f12` / `f13`).
fn row_draw_text(c: &mut Cpu, item: u32, text: u32, x: FpuF32, y: FpuF32) -> R<()> {
    c.f[12] = x.0;
    c.f[13] = y.0;
    let font = point_font(c, item);
    gcall(c, FONT_DRAW_TEXT, [font, text])?;
    Ok(())
}

/// `MenuSysItem_DrawRowText(item, rect, left, center, right, style, color)` (0x2ca768,
/// `cMenuItem::textRender`): the row's box (the page's vtable slot 8 with the rectangle and the
/// style), the font's colour set to the four words at `color` and its shadow offset to (2, 2),
/// then the texts: left at `rect.x + 16`, centred in the rectangle, right ending 16 before its
/// right edge, all at `rect.y + 6 - 1` (widths from `Font_MeasureText`); the shadow offset back
/// to (0, 0).
#[allow(clippy::too_many_arguments)]
pub fn menu_sys_item_draw_row_text(
    c: &mut Cpu,
    item: u32,
    rect: u32,
    left: u32,
    center: u32,
    right: u32,
    style: u32,
    color: u32,
) -> R<()> {
    let owner = rd32(c, item + IT_OWNER);
    // `a3` (the centre text) goes on to the box method in the old body's register.
    gvcall(c, owner, PG_VTABLE, VT_DRAW_BOX, &[rect, style, center])?;
    let font = point_font(c, item);
    set_font_color(c, font, color);
    let font = point_font(c, item);
    with_font(c, font, |f| f.shadow_offset = [FpuF32(F_TWO).to_f32(); 2]);
    if left != 0 {
        let x = rdf(c, rect) + F_SIXTEEN;
        let y = (rdf(c, rect + 4) + F_SIX) - F_ONE;
        row_draw_text(c, item, left, x, y)?;
    }
    if center != 0 {
        let font = point_font(c, item);
        let w = measure_text_width(c, font, center)?;
        let x = rdf(c, rect) + ((rdf(c, rect + 8) - w) * F_HALF);
        let y = (rdf(c, rect + 4) + F_SIX) - F_ONE;
        row_draw_text(c, item, center, x, y)?;
    }
    if right != 0 {
        let font = point_font(c, item);
        let w = measure_text_width(c, font, right)?;
        let x = (rdf(c, rect) + (rdf(c, rect + 8) - w)) - F_SIXTEEN;
        let y = (rdf(c, rect + 4) + F_SIX) - F_ONE;
        row_draw_text(c, item, right, x, y)?;
    }
    let font = point_font(c, item);
    with_font(c, font, |f| f.shadow_offset = [0.0; 2]);
    Ok(())
}

/// `MenuSysItem_DrawRow(item, rect, left, center, right)` (0x2ca988, `cMenuItem::textRender1`):
/// `MenuSysItem_DrawRowText` in the focused colours when the item is its page's selected item,
/// else in the others: the box colour (`0x4d5380` / `0x4d5390`) and the text colour (alpha 1 and
/// the three words of `0x4d53a0` / `0x4d53b0`, built in a frame buffer).
pub fn menu_sys_item_draw_row(
    c: &mut Cpu,
    item: u32,
    rect: u32,
    left: u32,
    center: u32,
    right: u32,
) -> R<()> {
    let page = rd32(c, item + IT_OWNER);
    let selected = call_page_get_selected_item(c, page)?;
    let (style, rgb) = if item == selected {
        (COLOR_ON, ROW_COLOR_ON)
    } else {
        (COLOR_OFF, ROW_COLOR_OFF)
    };
    lend(c, 0x10, |c, color| {
        wr32(c, color, F_ONE.0);
        for k in 0..3 {
            let v = rd32(c, rgb + 4 * k);
            wr32(c, color + 4 + 4 * k, v);
        }
        gcall_t(
            c,
            ITEM_DRAW_ROW_TEXT,
            [item, rect, left, center],
            [right, style, color],
        )?;
        Ok(())
    })
}

fn a_item_on_focus(c: &mut Cpu) {
    adapt(c, e_item_on_focus)
}

fn e_item_on_focus(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_item_on_focus(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}
fn a_item_on_blur(c: &mut Cpu) {
    adapt(c, e_item_on_blur)
}

fn e_item_on_blur(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_item_on_blur(c, a.w(0));
    Ok(Out::VOID)
}
fn a_page_on_action(c: &mut Cpu) {
    adapt(c, e_page_on_action)
}

fn e_page_on_action(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_page_on_action(c, a.w(0))))
}
fn a_mod_obj_call_slot7(c: &mut Cpu) {
    adapt(c, e_mod_obj_call_slot7)
}

fn e_mod_obj_call_slot7(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mod_obj_call_slot7(c, a.w(0))?))
}
fn a_world_get_rider_position(c: &mut Cpu) {
    adapt(c, e_world_get_rider_position)
}

fn e_world_get_rider_position(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_get_rider_position(c, a.w(0))?))
}
fn a_world_get_ai_frame_count(c: &mut Cpu) {
    adapt(c, e_world_get_ai_frame_count)
}

fn e_world_get_ai_frame_count(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(world_get_ai_frame_count(c)))
}
fn a_world_get_flag_manager(c: &mut Cpu) {
    adapt(c, e_world_get_flag_manager)
}

fn e_world_get_flag_manager(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(world_get_flag_manager(c)))
}
fn a_world_get_peak_number(c: &mut Cpu) {
    adapt(c, e_world_get_peak_number)
}

fn e_world_get_peak_number(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(world_get_peak_number(c)?))
}
fn a_wscript_man_try_run_kill_script(c: &mut Cpu) {
    adapt(c, e_wscript_man_try_run_kill_script)
}

fn e_wscript_man_try_run_kill_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_try_run_kill_script(c, a.w(0))?))
}
fn a_world_add_focus_object(c: &mut Cpu) {
    adapt(c, e_world_add_focus_object)
}

fn e_world_add_focus_object(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_add_focus_object(c, a.w(0))?))
}
fn a_wscriptman_run_obj_script0_hook(c: &mut Cpu) {
    adapt(c, e_wscriptman_run_obj_script0_hook)
}

fn e_wscriptman_run_obj_script0_hook(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscriptman_run_obj_script0_hook(c, a.w(0))?))
}
fn a_item_get_left_axis(c: &mut Cpu) {
    adapt(c, e_item_get_left_axis)
}

fn e_item_get_left_axis(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_get_left_axis(c, a.w(0))?))
}
fn a_item_get_right_axis(c: &mut Cpu) {
    adapt(c, e_item_get_right_axis)
}

fn e_item_get_right_axis(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_get_right_axis(c, a.w(0))?))
}
fn a_item_get_up_axis(c: &mut Cpu) {
    adapt(c, e_item_get_up_axis)
}

fn e_item_get_up_axis(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_get_up_axis(c, a.w(0))?))
}
fn a_item_get_down_axis(c: &mut Cpu) {
    adapt(c, e_item_get_down_axis)
}

fn e_item_get_down_axis(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_get_down_axis(c, a.w(0))?))
}
fn a_item_is_slow_mod_held(c: &mut Cpu) {
    adapt(c, e_item_is_slow_mod_held)
}

fn e_item_is_slow_mod_held(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_is_slow_mod_held(c, a.w(0))?))
}
fn a_item_is_fine_mod_held(c: &mut Cpu) {
    adapt(c, e_item_is_fine_mod_held)
}

fn e_item_is_fine_mod_held(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_is_fine_mod_held(c, a.w(0))?))
}
fn a_item_measure_row(c: &mut Cpu) {
    adapt(c, e_item_measure_row)
}

fn e_item_measure_row(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_item_measure_row(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}
fn a_item_draw_row_text(c: &mut Cpu) {
    adapt(c, e_item_draw_row_text)
}

fn e_item_draw_row_text(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_item_draw_row_text(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5), a.w(6))?;
    Ok(Out::VOID)
}
fn a_item_draw_row(c: &mut Cpu) {
    adapt(c, e_item_draw_row)
}

fn e_item_draw_row(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_item_draw_row(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

// --- List `list-n6-util-menu-6`: the page's draw, its frame and arrows, item removal and sort, the
// menu system's small methods and the on/off item. -------------------------------------------

/// `qsort` and the page's comparator (it reads the sort key at `gp + 0x23cc`).
const QSORT: u32 = 0x0041_8ef8;
const SORT_COMPARE: u32 = 0x002d_4008;
const GP_SORT_KEY: u32 = 0x23cc;
/// The menu system's word at `+0x60`: the id of the draw state of a box (the font texture).
const SY_UNK60: u32 = 0x60;
/// The arrows' floats: `gp - 0x4000` (x of the upper arrow), `gp - 0x3ffc` / `gp - 0x3ff8` (x and
/// y of the lower arrow).
const GP_ARROW_ABOVE_X: u32 = 0x4000;
const GP_ARROW_BELOW_X: u32 = 0x3ffc;
const GP_ARROW_BELOW_Y: u32 = 0x3ff8;
/// `cBoolMenuItem`'s vtable.
const BOOL_VTABLE: u32 = 0x0048_6e80;
/// The inputs of the menu system's axes and modifier keys (`InputBinding_EvalFloat(binding, id)`).
const IN_LEFT: u32 = 0x3e;
const IN_RIGHT: u32 = 0x3f;
const IN_UP: u32 = 0x40;
const IN_DOWN: u32 = 0x41;
const IN_SLOW: u32 = 0x42;
const IN_FINE: u32 = 0x43;
/// The old page draw kept 69 rectangles in its frame; so does this one (at least).
const DRAW_MIN_RECTS: u32 = 0x45;
/// The screen is 640 x 480; the menu's rows may use 480 - `unk64` - 106 (the title's room) before
/// scrolling, and rows stop 53 above the bottom edge.
const SCREEN_W: u32 = 0x4420_0000;
const SCREEN_ROWS: i32 = 0x1e0;
const ROOM_TOP: u32 = 0x42d4_0000;
const ROOM_BOTTOM: u32 = 0x4254_0000;

fn rd_i32(c: &mut Cpu, a: u32) -> i32 {
    rd32(c, a) as i32
}

/// The page's menu system's word at `+0x64` (read through the page each time).
fn sys_unk64(c: &mut Cpu, page: u32) -> i32 {
    let sys = rd32(c, page + PG_SYS);
    rd_i32(c, sys + SY_UNK64)
}

/// `(480 - unk64)` as a float (`cvt.s.w`).
fn rows_room(c: &mut Cpu, page: u32) -> FpuF32 {
    let u = sys_unk64(c, page);
    FpuF32::from_i32(SCREEN_ROWS.wrapping_sub(u))
}

/// `cMenu::render` (0x2cad58, `MenuSysPage_Draw`): measure every visible item (virtual slot 4),
/// centre the column horizontally (`(640 - widest) / 2`) and place it vertically: centred when
/// the heights fit the screen, else scrolled so the selection shows (the first row `scroll`
/// moves down until the rows from it to the selection fit) at a fixed top (53). Then, between
/// `preRender` and `postRender`, draw the items from `scroll` on (slot 5) with the rectangle
/// (x, y, widest, own height) until one does not fit (the selected one is always drawn), and the
/// arrows when rows are cut off above or below.
pub fn menu_sys_page_draw(c: &mut Cpu, page: u32) -> R<()> {
    let count0 = rd_i32(c, page + PG_COUNT);
    let entries = if count0 > DRAW_MIN_RECTS as i32 {
        count0 as u32
    } else {
        DRAW_MIN_RECTS
    };
    // The measure result, then one rectangle per item.
    lend(c, 0x10 + 16 * entries, |c, buf| {
        let rect_of = |i: u32| buf.wrapping_add(0x10).wrapping_add(i << 4);
        let half = FpuF32(0x3f00_0000);
        let mut max_w = FpuF32::ZERO;
        let mut total_h = FpuF32::ZERO;
        if rd_i32(c, page + PG_COUNT) > 0 {
            let mut i: u32 = 0;
            loop {
                let item = rd32(c, slot(page + PG_ITEMS, i));
                let rect = rect_of(i);
                if call_item_is_visible(c, item)? != 0 {
                    let item = rd32(c, slot(page + PG_ITEMS, i));
                    let vt = rd32(c, item + IT_VTABLE);
                    let delta = c.lh(vt + 8 * VT_MEASURE) as u32;
                    let f = rd32(c, vt + 8 * VT_MEASURE + 4);
                    gcall(c, f, [buf, item.wrapping_add(delta), item])?;
                    copy16(c, rect, buf);
                    total_h = total_h + rdf(c, rect + 0xc);
                    let w = rdf(c, rect + 8);
                    if c_lt_s(c, max_w, w) {
                        max_w = w;
                    }
                } else {
                    wr32(c, rect + 0xc, 0);
                    wr32(c, rect + 8, 0);
                }
                i = i.wrapping_add(1);
                if !((i as i32) < rd_i32(c, page + PG_COUNT)) {
                    break;
                }
            }
        }
        // The column's position: `x0` and the running `ypos`.
        let x0 = (FpuF32(SCREEN_W) - max_w) * half;
        let mut ypos;
        let room = FpuF32::from_i32(SCREEN_ROWS) - FpuF32(ROOM_TOP);
        if !c_lt_s(c, room, total_h) {
            wr32(c, page + PG_UNK8, 0);
            ypos = (rows_room(c, page) - total_h) * half;
        } else {
            let sel = rd_i32(c, page + PG_SELECTED);
            if sel < rd_i32(c, page + PG_UNK8) {
                wr32(c, page + PG_UNK8, sel as u32);
            }
            let first = rd_i32(c, page + PG_UNK8);
            let sel = rd_i32(c, page + PG_SELECTED);
            // The heights of the rows from the first shown to the selected one.
            let mut sum = FpuF32::ZERO;
            if !(sel < first) {
                let mut k = first;
                loop {
                    sum = sum + rdf(c, rect_of(k as u32) + 0xc);
                    k = k.wrapping_add(1);
                    if sel < k {
                        break;
                    }
                }
            }
            if first < sel {
                let avail = rows_room(c, page) - FpuF32(ROOM_TOP);
                if c_lt_s(c, avail, sum) {
                    let sel = rd_i32(c, page + PG_SELECTED);
                    let mut s = rd_i32(c, page + PG_UNK8);
                    loop {
                        let h = rdf(c, rect_of(s as u32) + 0xc);
                        s = s.wrapping_add(1);
                        wr32(c, page + PG_UNK8, s as u32);
                        sum = sum - h;
                        if !(s < sel) {
                            break;
                        }
                        let avail = rows_room(c, page) - FpuF32(ROOM_TOP);
                        if !c_lt_s(c, avail, sum) {
                            break;
                        }
                        s = rd_i32(c, page + PG_UNK8);
                    }
                }
            }
            ypos = FpuF32(ROOM_BOTTOM);
        }
        call_page_begin_draw(c)?;
        let mut s3 = rd_i32(c, page + PG_UNK8);
        if s3 < rd_i32(c, page + PG_COUNT) {
            loop {
                let item = rd32(c, slot(page + PG_ITEMS, s3 as u32));
                if call_item_is_visible(c, item)? != 0 {
                    let rect = rect_of(s3 as u32);
                    if s3 != rd_i32(c, page + PG_SELECTED) {
                        let room = rows_room(c, page);
                        let h = rdf(c, rect + 0xc);
                        if c_lt_s(c, room - FpuF32(ROOM_BOTTOM), ypos + h) {
                            break;
                        }
                    }
                    wr32(c, rect, x0.0);
                    let u = sys_unk64(c, page);
                    wr32(c, rect + 4, (FpuF32::from_i32(u) + ypos).0);
                    wr32(c, rect + 8, max_w.0);
                    ypos = ypos + rdf(c, rect + 0xc);
                    let item = rd32(c, slot(page + PG_ITEMS, s3 as u32));
                    let vt = rd32(c, item + IT_VTABLE);
                    let delta = c.lh(vt + 8 * IVT_DRAW) as u32;
                    let f = rd32(c, vt + 8 * IVT_DRAW + 4);
                    gcall(c, f, [item.wrapping_add(delta), rect, item, rect + 0xc])?;
                }
                s3 = s3.wrapping_add(1);
                if !(s3 < rd_i32(c, page + PG_COUNT)) {
                    break;
                }
            }
        }
        // The arrows: rows cut off above (the first shown is not the first), below.
        let g = gp(c);
        if rd32(c, page + PG_UNK8) != 0 {
            let sys = rd32(c, page + PG_SYS);
            let first = FpuF32::from_i32(rd_i32(c, sys + SY_UNK64));
            let y = first + FpuF32(0x4200_0000);
            let x = rd32(c, g.wrapping_sub(GP_ARROW_ABOVE_X));
            wr32(c, buf, x);
            wr32(c, buf + 4, y.0);
            wr32(c, buf + 8, 0x41b0_0000);
            wr32(c, buf + 0xc, 0x4170_0000);
            call_page_draw_scroll_arrow_down(c, page, buf)?;
        }
        if s3 != rd_i32(c, page + PG_COUNT) {
            let x = rd32(c, g.wrapping_sub(GP_ARROW_BELOW_X));
            let y = rd32(c, g.wrapping_sub(GP_ARROW_BELOW_Y));
            wr32(c, buf, x);
            wr32(c, buf + 4, y);
            wr32(c, buf + 8, 0x41b0_0000);
            wr32(c, buf + 0xc, 0x4170_0000);
            call_page_draw_scroll_arrow_up(c, page, buf)?;
        }
        call_page_end_draw(c)?;
        Ok(())
    })
}

/// `cMenu::v04` (0x2cad50, `MenuSysPage_v04`): nothing.
pub fn menu_sys_page_v04(_c: &mut Cpu, _page: u32) {}

/// The colour words of a box's vertices (`color[0..4] * 128` truncated, the four ints go to a
/// vertex's `+0x1c`, `+0x10`, `+0x14`, `+0x18`) and the 1.0 at `+8`: for the `n` vertices of 0x30
/// bytes at `v`.
fn fill_color_vertices(c: &mut Cpu, v: u32, n: u32, a: i32, r: i32, g: i32, b: i32) {
    for k in 0..n {
        let at = v + 0x30 * k;
        wr32(c, at + 0x1c, a as u32);
        wr32(c, at + 0x10, r as u32);
        wr32(c, at + 0x14, g as u32);
        wr32(c, at + 0x18, b as u32);
        wr32(c, at + 8, 0x3f80_0000);
    }
}

/// `cMenu::drawBox(sRect* r, sColor* col)` (0x2cb498, `MenuSysPage_DrawFrame`): a nine-patch box:
/// the draw state's word `+8` bits 5-9 go down by two (not below zero) and back at the end, word
/// `+4` bits 2-6 become 5 and the halfword at `+0x10` the menu system's texture id; four 5x5
/// corners, four edges and the middle are drawn with `drawTexturedScreenQuad`, the texture
/// windows in quarters. The vertices keep the colour (times 128, truncated) in their words.
pub fn menu_sys_page_draw_frame(c: &mut Cpu, page: u32, rect: u32, col: u32) -> R<()> {
    lend(c, 0xe0, |c, buf| {
        let (quad_r, quad_t) = (buf + 0xc0, buf + 0xd0);
        let k128 = FpuF32(0x4300_0000);
        let comp = |c: &mut Cpu, i: u32| (rdf(c, col + 4 * i) * k128).to_i32();
        let (a, r, g, b) = (comp(c, 0), comp(c, 1), comp(c, 2), comp(c, 3));
        fill_color_vertices(c, buf, 4, a, r, g, b);
        let gm = rd32(c, GRMAN_PTR);
        let top = rd32(c, gm + GM_TOP);
        let w8 = rd32(c, top + 8);
        let old = (w8 & 0x3e0) >> 5;
        let lowered = (old as i32).wrapping_sub(2);
        let lowered = if lowered >= 0 { lowered as u32 } else { 0 };
        wr32(c, top + 8, (w8 & 0xffff_fc1f) | ((lowered << 5) & 0x3e0));
        let top = rd32(c, gm + GM_TOP);
        let w4 = rd32(c, top + 4);
        wr32(c, top + 4, (w4 & 0xffff_ff83) | 0x14);
        let sys = rd32(c, page + PG_SYS);
        let id = rd32(c, sys + SY_UNK60);
        let top = rd32(c, gm + GM_TOP);
        c.sh(top + 0x10, id as u64);
        let (x, y) = (rdf(c, rect), rdf(c, rect + 4));
        let (w, h) = (rdf(c, rect + 8), rdf(c, rect + 0xc));
        let five = FpuF32(0x40a0_0000);
        let ten = FpuF32(0x4120_0000);
        let top5 = y + five;
        let left = x + five;
        let right = (x + w) - five;
        let bot = (y + h) - five;
        let h10 = h - ten;
        let w10 = w - ten;
        let (q, q3, hf) = (0x3e80_0000u32, 0x3f40_0000u32, 0x3f00_0000u32);
        let f5 = five.0;
        // (x, y, w, h) of the screen rectangle and (u, v, du, dv) of the texture window.
        let quads: [([u32; 4], [u32; 4]); 9] = [
            ([x.0, y.0, f5, f5], [0, 0, q, q]),
            ([right.0, y.0, f5, f5], [q3, 0, q, q]),
            ([right.0, bot.0, f5, f5], [q3, q3, q, q]),
            ([x.0, bot.0, f5, f5], [0, q3, q, q]),
            ([left.0, y.0, w10.0, f5], [q, 0, hf, q]),
            ([left.0, bot.0, w10.0, f5], [q, q3, hf, q]),
            ([x.0, top5.0, f5, h10.0], [0, q, q, hf]),
            ([right.0, top5.0, f5, h10.0], [q3, q, q, hf]),
            ([left.0, top5.0, w10.0, h10.0], [q, q, hf, hf]),
        ];
        for (r4, t4) in quads {
            for k in 0..4 {
                wr32(c, quad_r + 4 * k, r4[k as usize]);
                wr32(c, quad_t + 4 * k, t4[k as usize]);
            }
            call_build_quad(c, buf, quad_r, quad_t)?;
        }
        let gm = rd32(c, GRMAN_PTR);
        let top = rd32(c, gm + GM_TOP);
        let w8 = rd32(c, top + 8);
        wr32(c, top + 8, (w8 & 0xffff_fc1f) | (old << 5));
        Ok(())
    })
}

/// The two scroll arrows (`MenuSysPage_DrawScrollArrowDown` at 0x2cb8c8, `...Up` at 0x2cbac8):
/// the page's box (slot 8) in the "on" colour over `rect`, then a triangle strip of six vertices
/// (alpha 0x80, the colour of `ROW_COLOR_ON` times 128 truncated) drawn through the graphics
/// manager (slot 71): a bar pair on one side of the box and a point on the other. The draw
/// state's halfword at `+0x10` becomes -1 and word `+4` bits 2-6 become 1.
fn scroll_arrow(c: &mut Cpu, page: u32, rect: u32, below: bool) -> R<()> {
    gvcall(c, page, PG_VTABLE, VT_DRAW_BOX, &[rect, COLOR_ON])?;
    let gm = rd32(c, GRMAN_PTR);
    let top = rd32(c, gm + GM_TOP);
    c.sh(top + 0x10, 0xffff);
    let gm = rd32(c, GRMAN_PTR);
    let top = rd32(c, gm + GM_TOP);
    let w4 = rd32(c, top + 4);
    wr32(c, top + 4, (w4 & 0xffff_ff83) | 0x4);
    // Real boundary: the six strip vertices (0x30 bytes each) lent to the tri-strip method.
    lend(c, 6 * 0x30, |c, buf| {
        let k128 = FpuF32(0x4300_0000);
        let r = (rdf(c, ROW_COLOR_ON) * k128).to_i32();
        let g = (rdf(c, ROW_COLOR_ON + 4) * k128).to_i32();
        let b = (rdf(c, ROW_COLOR_ON + 8) * k128).to_i32();
        for k in 0..6 {
            let at = buf + 0x30 * k;
            wr32(c, at + 0x1c, 0x80);
            wr32(c, at + 0x10, r as u32);
            wr32(c, at + 0x14, g as u32);
            wr32(c, at + 0x18, b as u32);
            wr32(c, at, 0);
            wr32(c, at + 4, 0);
            wr32(c, at + 8, 0x3f80_0000);
        }
        let (x, y) = (rdf(c, rect), rdf(c, rect + 4));
        let (w, h) = (rdf(c, rect + 8), rdf(c, rect + 0xc));
        let three = FpuF32(0x4040_0000);
        let four = FpuF32(0x4080_0000);
        let six = FpuF32(0x40c0_0000);
        let half = FpuF32(0x3f00_0000);
        let top = y + three;
        let bot = (y + h) - four;
        let left = x + six;
        let right = (x + w) - six;
        let mid = x + w * half;
        // The six positions (x, y); z is 0, w is 1.
        let pos: [(FpuF32, FpuF32); 6] = if below {
            [
                (left, top),
                (left, top + three),
                (mid, bot - three),
                (mid, bot),
                (right, top),
                (right, top + three),
            ]
        } else {
            [
                (left, bot),
                (left, bot - three),
                (mid, top + three),
                (mid, top),
                (right, bot),
                (right, bot - three),
            ]
        };
        for (k, (px, py)) in pos.into_iter().enumerate() {
            let at = buf + 0x30 * k as u32 + 0x20;
            wr32(c, at, px.0);
            wr32(c, at + 4, py.0);
            wr32(c, at + 8, 0);
            wr32(c, at + 0xc, 0x3f80_0000);
        }
        let gm = rd32(c, GRMAN_PTR);
        gvcall(c, gm, GM_VTABLE, GM_RENDER_TRI_STRIP, &[6, buf, 0])?;
        Ok(())
    })
}

/// `cMenu_renderUpArrow` (0x2cb8c8, `MenuSysPage_DrawScrollArrowDown`): the arrow for the rows cut
/// off above.
pub fn menu_sys_page_draw_scroll_arrow_down(c: &mut Cpu, page: u32, rect: u32) -> R<()> {
    scroll_arrow(c, page, rect, false)
}

/// `cMenu_renderDownArrow` (0x2cbac8, `MenuSysPage_DrawScrollArrowUp`): the arrow for the rows cut
/// off below.
pub fn menu_sys_page_draw_scroll_arrow_up(c: &mut Cpu, page: u32, rect: u32) -> R<()> {
    scroll_arrow(c, page, rect, true)
}

/// `cMenu::remItem(int index)` (0x2cbd50, `MenuSysPage_RemoveItem`): the items after `index` move
/// up one, the count drops, the selection follows (one less when it was after `index`; the last
/// item when past the end), `checkFocus` when `index` is the selection now, and a negative
/// selection becomes 0.
pub fn menu_sys_page_remove_item(c: &mut Cpu, page: u32, index: u32) -> R<()> {
    let last = rd32(c, page + PG_COUNT).wrapping_sub(1) as i32;
    if (index as i32) < last {
        let mut i = index;
        loop {
            let next = rd32(c, slot(page + PG_ITEMS, i) + 4);
            wr32(c, slot(page + PG_ITEMS, i), next);
            i = i.wrapping_add(1);
            let last = rd32(c, page + PG_COUNT).wrapping_sub(1) as i32;
            if !((i as i32) < last) {
                break;
            }
        }
    }
    let count = rd32(c, page + PG_COUNT).wrapping_sub(1);
    let sel = rd32(c, page + PG_SELECTED);
    wr32(c, page + PG_COUNT, count);
    if (index as i32) < (sel as i32) {
        wr32(c, page + PG_SELECTED, sel.wrapping_sub(1));
    }
    let sel = rd32(c, page + PG_SELECTED);
    let count = rd32(c, page + PG_COUNT);
    if !((sel as i32) < (count as i32)) {
        wr32(c, page + PG_SELECTED, count.wrapping_sub(1));
    }
    let sel = rd32(c, page + PG_SELECTED);
    if index == sel {
        call_page_validate_selection(c, page)?;
    }
    if (rd32(c, page + PG_SELECTED) as i32) < 0 {
        wr32(c, page + PG_SELECTED, 0);
    }
    Ok(())
}

/// `cMenu::sortItems(cmp)` (0x2cbe20, `MenuSysPage_SortItems`): the comparison key in the global
/// at `gp + 0x23cc` while `qsort` orders the items by the page's comparator, then `checkFocus`.
pub fn menu_sys_page_sort_items(c: &mut Cpu, page: u32, key: u32) -> R<()> {
    let g = gp(c);
    wr32(c, g.wrapping_add(GP_SORT_KEY), key);
    let count = rd32(c, page + PG_COUNT);
    gcall(c, QSORT, [page + PG_ITEMS, count, 4, SORT_COMPARE])?;
    wr32(c, g.wrapping_add(GP_SORT_KEY), 0);
    call_page_validate_selection(c, page)?;
    Ok(())
}

/// `cMenuSys::cMenuSys()` (0x2cc018, `MenuSys_ctor`): no page open, then `reset`. Returns `this`.
pub fn menu_sys_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    wr32(c, this + SY_DEPTH, 0);
    call_sys_reset(c, this)?;
    Ok(this)
}

/// `cMenuSys::setActive(int)` (0x2cc0b8, `MenuSys_SetActive`).
pub fn menu_sys_set_active(c: &mut Cpu, sys: u32, active: u32) {
    wr32(c, sys + SY_ACTIVE, active);
}

/// `cMenuSys::getKey` (0x2cc248, `MenuSys_GetInputCode`): the input code.
pub fn menu_sys_get_input_code(c: &mut Cpu, sys: u32) -> u32 {
    rd32(c, sys + SY_INPUT)
}

/// `MenuSys_GetKeyCode` (0x2cc250).
pub fn menu_sys_get_key_code(c: &mut Cpu, sys: u32) -> u32 {
    rd32(c, sys + SY_KEY)
}

/// `MenuSys_GetKeyChar` (0x2cc258).
pub fn menu_sys_get_key_char(c: &mut Cpu, sys: u32) -> u32 {
    rd32(c, sys + SY_CHR)
}

/// The input binding at `sys + 0x5c` evaluated for `input` (`InputBinding_EvalFloat`, the float
/// in `f0`). Returns the callee's `v0`.
fn sys_input(c: &mut Cpu, sys: u32, input: u32) -> R<u32> {
    let binding = rd32(c, sys + SY_PAD);
    gcall(c, INPUT_EVAL_FLOAT, [binding, input])
}

/// `float MenuSys_GetLeftAxis(sys)` (0x2cc260): the answer stays in `f0`.
pub fn menu_sys_get_left_axis(c: &mut Cpu, sys: u32) -> R<u32> {
    sys_input(c, sys, IN_LEFT)
}

/// `float MenuSys_GetRightAxis(sys)` (0x2cc280).
pub fn menu_sys_get_right_axis(c: &mut Cpu, sys: u32) -> R<u32> {
    sys_input(c, sys, IN_RIGHT)
}

/// `float MenuSys_GetUpAxis(sys)` (0x2cc2a0).
pub fn menu_sys_get_up_axis(c: &mut Cpu, sys: u32) -> R<u32> {
    sys_input(c, sys, IN_UP)
}

/// `float MenuSys_GetDownAxis(sys)` (0x2cc2c0).
pub fn menu_sys_get_down_axis(c: &mut Cpu, sys: u32) -> R<u32> {
    sys_input(c, sys, IN_DOWN)
}

/// A modifier key: the input is not 0.0 (`c.eq.s` against zero: a NaN counts as held).
fn sys_modifier(c: &mut Cpu, sys: u32, input: u32) -> R<u32> {
    sys_input(c, sys, input)?;
    let equal = FpuF32(c.f[0]).eq_s(FpuF32::ZERO);
    crate::abi::set_fcc(c, equal);
    Ok(!equal as u32)
}

/// `bool MenuSys_IsSlowModHeld(sys)` (0x2cc2e0).
pub fn menu_sys_is_slow_mod_held(c: &mut Cpu, sys: u32) -> R<u32> {
    sys_modifier(c, sys, IN_SLOW)
}

/// `bool MenuSys_IsFineModHeld(sys)` (0x2cc318).
pub fn menu_sys_is_fine_mod_held(c: &mut Cpu, sys: u32) -> R<u32> {
    sys_modifier(c, sys, IN_FINE)
}

/// `cBoolMenuItem::cBoolMenuItem(this, id, a2, a3, on, off)` (0x2cc500, `MenuSysBoolItem_ctor`):
/// the base item (`MenuSysItem_ctor` gets the first four arguments as they came), then the words:
/// `a3` at `+0x14`, `on` at `+0x18`, `off` at `+0x1c`, `a2` at `+0x20`, and the vtable. Returns
/// `this`.
pub fn menu_sys_bool_item_ctor(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    on: u32,
    off: u32,
) -> R<u32> {
    call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, a3);
    wr32(c, this + IT_F18, on);
    wr32(c, this + IT_F1C, off);
    wr32(c, this + IT_F20, a2);
    wr32(c, this + IT_VTABLE, BOOL_VTABLE);
    Ok(this)
}

/// `cBoolMenuItem::preRender(out)` (0x2cc648, `MenuSysBoolItem_Measure`): with both state texts
/// (`+0x18`, `+0x1c`) the row measure of the caption (`+0x14`) against each, the wider rectangle
/// (the second when it is not narrower than the first), else the row measure of the caption
/// alone. Returns `out`.
pub fn menu_sys_bool_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    let on = rd32(c, item + IT_F18);
    if on != 0 {
        let off = rd32(c, item + IT_F1C);
        if off != 0 {
            // The row measure fills the lent scratch rectangle; both answers are Rust copies.
            let (first, second) = lend(c, RECT_BYTES, |c, scratch| {
                let caption = rd32(c, item + IT_F14);
                gcall5(c, ITEM_MEASURE_ROW, [scratch, item, caption, 0], on)?;
                let first = read16(c, scratch);
                let caption = rd32(c, item + IT_F14);
                let off = rd32(c, item + IT_F1C);
                gcall5(c, ITEM_MEASURE_ROW, [scratch, item, caption, 0], off)?;
                Ok((first, read16(c, scratch)))
            })?;
            let wider = if c_lt_s(c, rect_width(&second), rect_width(&first)) {
                first
            } else {
                second
            };
            write16(c, out, &wider);
            return Ok(out);
        }
    }
    let caption = rd32(c, item + IT_F14);
    gcall5(c, ITEM_MEASURE_ROW, [out, item, 0, caption], 0)?;
    Ok(out)
}

fn a_page_draw(c: &mut Cpu) {
    adapt(c, e_page_draw)
}

fn e_page_draw(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_draw(c, a.w(0))?;
    Ok(Out::VOID)
}
fn a_page_v04(c: &mut Cpu) {
    adapt(c, e_page_v04)
}

fn e_page_v04(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_v04(c, a.w(0));
    Ok(Out::VOID)
}
fn a_page_draw_frame(c: &mut Cpu) {
    adapt(c, e_page_draw_frame)
}

fn e_page_draw_frame(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_draw_frame(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}
fn a_page_draw_scroll_arrow_down(c: &mut Cpu) {
    adapt(c, e_page_draw_scroll_arrow_down)
}

fn e_page_draw_scroll_arrow_down(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_draw_scroll_arrow_down(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_page_draw_scroll_arrow_up(c: &mut Cpu) {
    adapt(c, e_page_draw_scroll_arrow_up)
}

fn e_page_draw_scroll_arrow_up(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_draw_scroll_arrow_up(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_page_remove_item(c: &mut Cpu) {
    adapt(c, e_page_remove_item)
}

fn e_page_remove_item(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_remove_item(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_page_sort_items(c: &mut Cpu) {
    adapt(c, e_page_sort_items)
}

fn e_page_sort_items(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_page_sort_items(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_sys_ctor(c: &mut Cpu) {
    adapt(c, e_sys_ctor)
}

fn e_sys_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_ctor(c, a.w(0))?))
}
fn a_sys_set_active(c: &mut Cpu) {
    adapt(c, e_sys_set_active)
}

fn e_sys_set_active(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_set_active(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}
fn a_sys_get_input_code(c: &mut Cpu) {
    adapt(c, e_sys_get_input_code)
}

fn e_sys_get_input_code(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_get_input_code(c, a.w(0))))
}
fn a_sys_get_key_code(c: &mut Cpu) {
    adapt(c, e_sys_get_key_code)
}

fn e_sys_get_key_code(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_get_key_code(c, a.w(0))))
}
fn a_sys_get_key_char(c: &mut Cpu) {
    adapt(c, e_sys_get_key_char)
}

fn e_sys_get_key_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_get_key_char(c, a.w(0))))
}
fn a_sys_query(c: &mut Cpu, f: fn(&mut Cpu, u32) -> R<u32>) {
    let ra = c.g[RA][0];
    let r = f(c, arg(c, 0));
    done(c, ra, r);
}
fn a_sys_get_left_axis(c: &mut Cpu) {
    a_sys_query(c, menu_sys_get_left_axis);
}
fn a_sys_get_right_axis(c: &mut Cpu) {
    a_sys_query(c, menu_sys_get_right_axis);
}
fn a_sys_get_up_axis(c: &mut Cpu) {
    a_sys_query(c, menu_sys_get_up_axis);
}
fn a_sys_get_down_axis(c: &mut Cpu) {
    a_sys_query(c, menu_sys_get_down_axis);
}
fn a_sys_is_slow_mod_held(c: &mut Cpu) {
    a_sys_query(c, menu_sys_is_slow_mod_held);
}
fn a_sys_is_fine_mod_held(c: &mut Cpu) {
    a_sys_query(c, menu_sys_is_fine_mod_held);
}
fn a_bool_item_ctor(c: &mut Cpu) {
    adapt(c, e_bool_item_ctor)
}

fn e_bool_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_bool_item_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
    )?))
}
fn a_bool_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_bool_item_measure);
}

// The replacements of this unit: (address, adapter, name).
// --- List 7: the enum, callback, label, spacer and int8 items' constructors, draws and input. ---

/// Vtables of the enum, callback, label, spacer and int8 items.
const ENUM_ITEM_VT: u32 = 0x0048_6e30;
const CALLBACK_ITEM_VT: u32 = 0x0048_6cf0;
const LABEL_ITEM_VT: u32 = 0x0048_6ca0;
const SPACER_ITEM_VT: u32 = 0x0048_6c50;
const INT8_ITEM_VT: u32 = 0x0048_6c00;

/// `cEnumMenuItem::cEnumMenuItem()` (`MenuSysEnumItem_ctor`, 0x2cc7b0): the base item with id -1,
/// the value word (`+0x14`), the entry count (`+0x18`) and the value cell (`+0x20`) zero, the enum
/// vtable. Returns `this`.
pub fn menu_sys_enum_item_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_F14, 0);
    wr32(c, this + IT_VTABLE, ENUM_ITEM_VT);
    wr32(c, this + IT_F20, 0);
    wr32(c, this + IT_F18, 0);
    Ok(this)
}

/// `MenuSysEnumItem_ctor_2` (0x2cc7f8): as the first constructor, but the base item gets the
/// caller's `a1` as its id. Returns `this`.
pub fn menu_sys_enum_item_ctor_2(c: &mut Cpu, this: u32, a1: u32) -> R<u32> {
    call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, 0);
    wr32(c, this + IT_VTABLE, ENUM_ITEM_VT);
    wr32(c, this + IT_F20, 0);
    wr32(c, this + IT_F18, 0);
    Ok(this)
}

/// `MenuSysEnumItem_ctor_3` (0x2cc838): the base item (`a1`..`a3` go on to it), then `+0x14` =
/// `a3`, `+0x20` = `a2`, `+0x18` = `t0`, `+0x1c` = `t1` and the enum vtable. Returns `this`.
pub fn menu_sys_enum_item_ctor_3(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    t0: u32,
    t1: u32,
) -> R<u32> {
    call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, a3);
    wr32(c, this + IT_F20, a2);
    wr32(c, this + IT_F18, t0);
    wr32(c, this + IT_F1C, t1);
    wr32(c, this + IT_VTABLE, ENUM_ITEM_VT);
    Ok(this)
}

/// Whether the menu system's key is `first`, or (asked again, as the old body does) `second`.
fn enum_key_is(c: &mut Cpu, item: u32, first: u32, second: u32) -> R<bool> {
    if call_item_get_input_code(c, item)? == first {
        return Ok(true);
    }
    Ok(call_item_get_input_code(c, item)? == second)
}

/// `int cEnumMenuItem::input()` (`MenuSysEnumItem_HandleInput`, 0x2cc8f0): with the base handling
/// nothing and the item unlocked, Enter calls the page's command slot (3) with the item and the
/// result is that call's. Left (key 2 or 0) and Right (3 or 1) move the value `*(+0x20)` through
/// the entry table (`+0x1c`: `{text, value}` pairs, count at `+0x18`): to the entry before or
/// after the one holding the current value, wrapping around (a value in no entry goes to the
/// first or the last one), and tell the page (slot 4). Returns the base's result (0 when the key
/// is acted on).
pub fn menu_sys_enum_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    if let Some(r) = item_input_prologue(c, item)? {
        return Ok(r);
    }
    if call_item_get_input_code(c, item)? == 6 {
        let page = rd32(c, item + IT_OWNER);
        return gvcall(c, page, PG_VTABLE, PVT_COMMAND, &[item, 0, page]);
    }
    let count = rd32(c, item + IT_F18);
    let mut i: u32 = 0;
    let a3 = loop {
        if i == count {
            // The value is in no entry.
            if enum_key_is(c, item, 2, 0)? {
                let entries = rd32(c, item + IT_F1C);
                let cell = rd32(c, item + IT_F20);
                let v = rd32(c, entries.wrapping_add(4));
                wr32(c, cell, v);
                // The old body leaves `a3` stale here.
                break 0;
            }
            if enum_key_is(c, item, 3, 1)? {
                let entries = rd32(c, item + IT_F1C);
                let n = rd32(c, item + IT_F18);
                let cell = rd32(c, item + IT_F20);
                let v = rd32(c, entries.wrapping_add(n << 3).wrapping_sub(4));
                wr32(c, cell, v);
                break cell;
            }
            return Ok(0);
        }
        let entries = rd32(c, item + IT_F1C);
        let cell = rd32(c, item + IT_F20);
        let current = rd32(c, cell);
        let value = rd32(c, entries.wrapping_add(i << 3).wrapping_add(4));
        if current != value {
            i = i.wrapping_add(1);
            continue;
        }
        if enum_key_is(c, item, 2, 0)? {
            let n = rd32(c, item + IT_F18);
            let cell = rd32(c, item + IT_F20);
            let (_, rem) = div(c, i.wrapping_add(n).wrapping_sub(1), n);
            let entries = rd32(c, item + IT_F1C);
            let v = rd32(c, entries.wrapping_add(rem << 3).wrapping_add(4));
            wr32(c, cell, v);
            break cell;
        }
        if enum_key_is(c, item, 3, 1)? {
            let n = rd32(c, item + IT_F18);
            let cell = rd32(c, item + IT_F20);
            let (_, rem) = div(c, i.wrapping_add(1), n);
            let entries = rd32(c, item + IT_F1C);
            let v = rd32(c, entries.wrapping_add(rem << 3).wrapping_add(4));
            wr32(c, cell, v);
            break cell;
        }
        return Ok(0);
    };
    let page = rd32(c, item + IT_OWNER);
    gvcall(c, page, PG_VTABLE, PVT_ACTION, &[item, page, a3])?;
    Ok(0)
}

/// `cEnumMenuItem::preRender(out)` (`MenuSysEnumItem_Measure`, 0x2ccb18): the row measure of the
/// caption (`+0x14`) with the default text, then of the caption with each entry's text (the table
/// at `+0x1c`, count at `+0x18`); the result is the rectangle of the widest (a later one replaces
/// the best only when strictly wider). Returns `out`.
pub fn menu_sys_enum_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    // The row measure fills the lent scratch rectangle; the widest so far is a Rust copy.
    let best = lend(c, RECT_BYTES, |c, scratch| {
        let caption = rd32(c, item + IT_F14);
        gcall5(
            c,
            ITEM_MEASURE_ROW,
            [scratch, item, caption, 0],
            ENUM_DEFAULT_TEXT,
        )?;
        let mut count = rd32(c, item + IT_F18) as i32;
        let mut best = read16(c, scratch);
        let mut i: i32 = 0;
        if count > 0 {
            loop {
                let table = rd32(c, item + IT_F1C);
                let label = rd32(c, table.wrapping_add((i as u32) << 3));
                let caption = rd32(c, item + IT_F14);
                gcall5(c, ITEM_MEASURE_ROW, [scratch, item, caption, 0], label)?;
                let wider = rdf(c, scratch + 8);
                if c_lt_s(c, rect_width(&best), wider) {
                    best = read16(c, scratch);
                }
                count = rd32(c, item + IT_F18) as i32;
                i = i.wrapping_add(1);
                if i >= count {
                    break;
                }
            }
        }
        Ok(best)
    })?;
    write16(c, out, &best);
    Ok(out)
}

/// The row draw of the items that show their caption only: `MenuSysItem_DrawRow(item, ctx, 0,
/// item->+0x14, 0)`. Returns the row's result.
fn draw_caption_row(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    let caption = rd32(c, item + IT_F14);
    gcall5(c, ITEM_DRAW_ROW, [item, ctx, 0, caption], 0)
}

/// `cSubMenuItem::render(ctx)` (`MenuSysSubmenuItem_Draw`, 0x2ccdc8): the row of the item's
/// caption. Returns the row's result.
pub fn menu_sys_submenu_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    draw_caption_row(c, item, ctx)
}

/// `cPopMenuItem::render(ctx)` (`MenuSysBackItem_Draw`, 0x2ccee0): the row of the item's caption.
/// Returns the row's result.
pub fn menu_sys_back_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    draw_caption_row(c, item, ctx)
}

/// `MenuSysActionItem_ctor_2` (0x2ccf50): the base item (`a1` as the id), no text, no icon, no
/// command argument (`+0x14`, `+0x18`, `+0x1c`, `+0x20` zero), the action vtable. Returns `this`.
pub fn menu_sys_action_item_ctor_2(c: &mut Cpu, this: u32, a1: u32) -> R<u32> {
    call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, 0);
    wr32(c, this + IT_VTABLE, ACTION_VTABLE);
    wr32(c, this + IT_F1C, 0);
    wr32(c, this + IT_F20, 0);
    wr32(c, this + IT_F18, 0);
    Ok(this)
}

/// `cCallbackMenuItem::cCallbackMenuItem()` (`MenuSysCallbackItem_ctor`, 0x2cd128): the base item
/// with id -1, no text (`+0x14`) and no function (`+0x18`), the callback vtable. Returns `this`.
pub fn menu_sys_callback_item_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_F14, 0);
    wr32(c, this + IT_VTABLE, CALLBACK_ITEM_VT);
    wr32(c, this + IT_F18, 0);
    Ok(this)
}

/// `MenuSysCallbackItem_ctor_2` (0x2cd168): the base item (`a1`..`a3` go on to it), the text
/// (`+0x14` = `a2`), the function (`+0x18` = `a3`), the callback vtable. Returns `this`.
pub fn menu_sys_callback_item_ctor_2(c: &mut Cpu, this: u32, a1: u32, a2: u32, a3: u32) -> R<u32> {
    call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, a2);
    wr32(c, this + IT_F18, a3);
    wr32(c, this + IT_VTABLE, CALLBACK_ITEM_VT);
    Ok(this)
}

/// `cCallbackMenuItem::render(ctx)` (`MenuSysCallbackItem_Draw`, 0x2cd278): the row whose middle
/// text is the item's caption, with the callback item's table. Returns the row's result.
pub fn menu_sys_callback_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    let caption = rd32(c, item + IT_F14);
    gcall5(c, ITEM_DRAW_ROW, [item, ctx, caption, 0], TABLE_CALLBACK)
}

/// The label and spacer items' constructor: the base item with id -1, the data word `data` at
/// `+0x14`, the class vtable. Returns `this`.
fn data_item_ctor(c: &mut Cpu, this: u32, data: u32, vtable: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_F14, data);
    wr32(c, this + IT_VTABLE, vtable);
    Ok(this)
}

/// `MenuSysLabelItem_ctor` (0x2cd2a0). Returns `this`.
pub fn menu_sys_label_item_ctor(c: &mut Cpu, this: u32, data: u32) -> R<u32> {
    data_item_ctor(c, this, data, LABEL_ITEM_VT)
}

/// `cNullMenuItem::canHaveFocus()` (`MenuSysLabelItem_IsSelectable`, 0x2cd2e8): never.
pub fn menu_sys_label_item_can_focus(_c: &mut Cpu, _item: u32) -> u32 {
    0
}

/// `cNullMenuItem::render(ctx)` (`MenuSysLabelItem_Draw`, 0x2cd328): the row of the item's
/// caption. Returns the row's result.
pub fn menu_sys_label_item_draw(c: &mut Cpu, item: u32, ctx: u32) -> R<u32> {
    draw_caption_row(c, item, ctx)
}

/// `MenuSysSpacerItem_ctor` (0x2cd350). Returns `this`.
pub fn menu_sys_spacer_item_ctor(c: &mut Cpu, this: u32, data: u32) -> R<u32> {
    data_item_ctor(c, this, data, SPACER_ITEM_VT)
}

/// `cSpaceMenuItem::canHaveFocus()` (`MenuSysSpacerItem_IsSelectable`, 0x2cd398): never.
pub fn menu_sys_spacer_item_can_focus(_c: &mut Cpu, _item: u32) -> u32 {
    0
}

/// `cSpaceMenuItem::render()` (`MenuSysSpacerItem_Draw`, 0x2cd3f0): nothing.
pub fn menu_sys_spacer_item_draw(_c: &mut Cpu, _item: u32) {}

/// The int8 item's fields after the base constructor: `+0x14`, `+0x18` zero, the two bytes at
/// `+0x1c` / `+0x1d` zero, `+0x20`, `+0x24`, `+0x28` zero, the int8 vtable.
fn int8_item_zero(c: &mut Cpu, this: u32) {
    wr32(c, this + IT_F14, 0);
    wr32(c, this + IT_VTABLE, INT8_ITEM_VT);
    wr32(c, this + IT_F18, 0);
    c.sb(this + IT_F1C, 0);
    c.sb(this + IT_F1C + 1, 0);
    wr32(c, this + IT_F24, 0);
    wr32(c, this + IT_F20, 0);
    wr32(c, this + IT_F28, 0);
}

/// `cCharMenuItem::cCharMenuItem()` (`MenuSysInt8Item_ctor`, 0x2cd3f8): the base item with id -1
/// and the zeroed int8 fields. Returns `this`.
pub fn menu_sys_int8_item_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_item_ctor(c, this, 0xffff_ffff)?;
    int8_item_zero(c, this);
    Ok(this)
}

/// `MenuSysInt8Item_ctor_2` (0x2cd450): as the first constructor, but the base item gets the
/// caller's `a1` as its id. Returns `this`.
pub fn menu_sys_int8_item_ctor_2(c: &mut Cpu, this: u32, a1: u32) -> R<u32> {
    call_item_ctor(c, this, a1)?;
    int8_item_zero(c, this);
    Ok(this)
}

/// `MenuSysInt8Item_ctor_3` (0x2cd4a0): the base item (`a1`..`a3` go on to it), the data word
/// `t1` (`+0x14`), the value cell `a2` (`+0x18`), the bytes `a3` and `t0` (their low bytes: the
/// minimum and maximum, `+0x1c` / `+0x1d`), `+0x20`, `+0x24`, `+0x28` zero, the int8 vtable.
/// Returns `this`.
pub fn menu_sys_int8_item_ctor_3(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    t0: u32,
    t1: u32,
) -> R<u32> {
    call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, t1);
    wr32(c, this + IT_F18, a2);
    c.sb(this + IT_F1C, (a3 & 0xff) as u64);
    c.sb(this + IT_F1C + 1, (t0 & 0xff) as u64);
    wr32(c, this + IT_VTABLE, INT8_ITEM_VT);
    wr32(c, this + IT_F24, 0);
    wr32(c, this + IT_F20, 0);
    wr32(c, this + IT_F28, 0);
    Ok(this)
}

// --- List 7 adapters. ----------------------------------------------------------------------------

fn a_enum_item_ctor(c: &mut Cpu) {
    adapt(c, e_enum_item_ctor)
}

fn e_enum_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_enum_item_ctor(c, a.w(0))?))
}
fn a_enum_item_ctor_2(c: &mut Cpu) {
    adapt(c, e_enum_item_ctor_2)
}

fn e_enum_item_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_enum_item_ctor_2(c, a.w(0), a.w(1))?))
}
fn a_enum_item_ctor_3(c: &mut Cpu) {
    adapt(c, e_enum_item_ctor_3)
}

fn e_enum_item_ctor_3(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_enum_item_ctor_3(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
    )?))
}
fn a_enum_item_handle_input(c: &mut Cpu) {
    adapt(c, e_enum_item_handle_input)
}

fn e_enum_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_enum_item_handle_input(c, a.w(0))?))
}
fn a_enum_item_measure(c: &mut Cpu) {
    a_measure(c, menu_sys_enum_item_measure);
}
/// An item draw adapter: `f(item, ctx)`, the row's result in `v0`.
fn a_draw7(c: &mut Cpu, f: fn(&mut Cpu, u32, u32) -> R<u32>) {
    let ra = c.g[RA][0];
    let r = f(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}
fn a_submenu_item_draw(c: &mut Cpu) {
    a_draw7(c, menu_sys_submenu_item_draw);
}
fn a_back_item_draw(c: &mut Cpu) {
    a_draw7(c, menu_sys_back_item_draw);
}
fn a_action_item_ctor_2(c: &mut Cpu) {
    adapt(c, e_action_item_ctor_2)
}

fn e_action_item_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_action_item_ctor_2(c, a.w(0), a.w(1))?))
}
fn a_callback_item_ctor(c: &mut Cpu) {
    adapt(c, e_callback_item_ctor)
}

fn e_callback_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_callback_item_ctor(c, a.w(0))?))
}
fn a_callback_item_ctor_2(c: &mut Cpu) {
    adapt(c, e_callback_item_ctor_2)
}

fn e_callback_item_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_callback_item_ctor_2(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}
fn a_callback_item_draw(c: &mut Cpu) {
    a_draw7(c, menu_sys_callback_item_draw);
}
fn a_label_item_ctor(c: &mut Cpu) {
    adapt(c, e_label_item_ctor)
}

fn e_label_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_label_item_ctor(c, a.w(0), a.w(1))?))
}
fn a_label_item_can_focus(c: &mut Cpu) {
    adapt(c, e_label_item_can_focus)
}

fn e_label_item_can_focus(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_label_item_can_focus(c, a.w(0))))
}
fn a_label_item_draw(c: &mut Cpu) {
    a_draw7(c, menu_sys_label_item_draw);
}
fn a_spacer_item_ctor(c: &mut Cpu) {
    adapt(c, e_spacer_item_ctor)
}

fn e_spacer_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_spacer_item_ctor(c, a.w(0), a.w(1))?))
}
fn a_spacer_item_can_focus(c: &mut Cpu) {
    adapt(c, e_spacer_item_can_focus)
}

fn e_spacer_item_can_focus(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_spacer_item_can_focus(c, a.w(0))))
}
fn a_spacer_item_draw(c: &mut Cpu) {
    adapt(c, e_spacer_item_draw)
}

fn e_spacer_item_draw(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_spacer_item_draw(c, a.w(0));
    Ok(Out::VOID)
}
fn a_int8_item_ctor(c: &mut Cpu) {
    adapt(c, e_int8_item_ctor)
}

fn e_int8_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int8_item_ctor(c, a.w(0))?))
}
fn a_int8_item_ctor_2(c: &mut Cpu) {
    adapt(c, e_int8_item_ctor_2)
}

fn e_int8_item_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int8_item_ctor_2(c, a.w(0), a.w(1))?))
}
fn a_int8_item_ctor_3(c: &mut Cpu) {
    adapt(c, e_int8_item_ctor_3)
}

fn e_int8_item_ctor_3(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int8_item_ctor_3(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
    )?))
}

/// MenuSysItem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_ctor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca258;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = menu_sys_item_ctor(c, x0, x1);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_dtor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca280;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_item_dtor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_HandleInput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_handle_input(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca2b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_handle_input)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_item_handle_input(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_IsVisible called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_is_visible(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_is_visible)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = menu_sys_item_is_visible(c, x0);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_IsDisabled called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_is_disabled(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca3b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_is_disabled)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = menu_sys_item_is_disabled(c, x0);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_GetInputCode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_get_input_code(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca3e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_get_input_code)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_item_get_input_code(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_dtor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002caa80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_dtor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_ValidateSelection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_validate_selection(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002caab0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_validate_selection)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_validate_selection(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_SelectNext called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_select_next(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cab08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_select_next)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_select_next(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_SelectPrev called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_select_prev(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cabe0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_select_prev)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_select_prev(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_GetSelectedIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_get_selected_index(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cbf08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_get_selected_index)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_get_selected_index(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_GetSelectedItem called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_get_selected_item(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cbf30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_get_selected_item)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_get_selected_item(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_SetActive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_set_active(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc0b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_set_active)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        menu_sys_set_active(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_PushPage called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_push_page(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc3b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_push_page)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_push_page(c, x0, x1);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_PopPage called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_pop_page(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc460;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_pop_page)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_pop_page(c, x0);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_OnFocus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_on_focus(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca368;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_on_focus)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        menu_sys_item_on_focus(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_OnBlur called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_on_blur(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca370;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_on_blur)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        menu_sys_item_on_blur(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002caa58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = menu_sys_page_ctor(c, x0);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_BuildQuad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_build_quad(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cb350;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_build_quad)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_build_quad(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_DrawScrollArrowDown called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_draw_scroll_arrow_down(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cb8c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_draw_scroll_arrow_down)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_draw_scroll_arrow_down(c, x0, x1);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_DrawScrollArrowUp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_draw_scroll_arrow_up(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cbac8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_draw_scroll_arrow_up)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_draw_scroll_arrow_up(c, x0, x1);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_InsertItem called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_insert_item(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cbcc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_insert_item)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = menu_sys_page_insert_item(c, x0, x1, x2);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_RemoveItem called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_remove_item(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cbd50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_remove_item)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_remove_item(c, x0, x1);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_RemoveAllItems called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_remove_all_items(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cbe10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_remove_all_items)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        menu_sys_page_remove_all_items(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_SetSelection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_set_selection(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cbe68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_set_selection)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_set_selection(c, x0, x1);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_OnActivate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_on_activate(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cbf60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_on_activate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_on_activate(c, x0, x1);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_OnDeactivate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_on_deactivate(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cbfd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_on_deactivate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_on_deactivate(c, x0);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc018;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_dtor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc048;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_dtor(c, x0, x1);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc070;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_reset)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        menu_sys_reset(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc0c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_update)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_update(c, x0);
        done_unit(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysSubmenuItem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_submenu_item_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cccc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_submenu_item_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_submenu_item_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysBackItem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_back_item_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ccdf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_back_item_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_back_item_ctor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysLabelItem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_label_item_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cd2a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_label_item_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_label_item_ctor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysSpacerItem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spacer_item_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cd350;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spacer_item_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_spacer_item_ctor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysIntItem_ctor_3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_int_item_ctor_3(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cd8f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_int_item_ctor_3)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_int_item_ctor_3(c, x0, x1, x2, x3, x4, x5);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysColorChannelItem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_color_channel_item_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ced20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_color_channel_item_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_color_channel_item_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysColorSwatchItem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_color_swatch_item_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cff28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_color_swatch_item_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_color_swatch_item_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_BeginDraw called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_begin_draw(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cb180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_begin_draw)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_begin_draw(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysPage_EndDraw called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_page_end_draw(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cb2f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_page_end_draw)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_page_end_draw(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_GetLeftAxis called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_get_left_axis(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca408;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_get_left_axis)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_item_get_left_axis(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_GetRightAxis called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_get_right_axis(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca428;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_get_right_axis)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_item_get_right_axis(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_GetUpAxis called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_get_up_axis(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_get_up_axis)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_item_get_up_axis(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_GetDownAxis called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_get_down_axis(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca468;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_get_down_axis)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_item_get_down_axis(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_IsSlowModHeld called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_is_slow_mod_held(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_is_slow_mod_held)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_item_is_slow_mod_held(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysItem_IsFineModHeld called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_item_is_fine_mod_held(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ca4a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_item_is_fine_mod_held)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_item_is_fine_mod_held(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_GetInputCode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_get_input_code(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc248;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_get_input_code)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = menu_sys_get_input_code(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_GetKeyCode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_get_key_code(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc250;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_get_key_code)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = menu_sys_get_key_code(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_GetKeyChar called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_get_key_char(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc258;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_get_key_char)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = menu_sys_get_key_char(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysFloatItem_ctor_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_float_item_ctor_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cdce8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_float_item_ctor_2)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (lo, hi) = (
            ssx3_game_base::ps2f::FpuF32(f0).0,
            ssx3_game_base::ps2f::FpuF32(f1).0,
        );
        let r = menu_sys_float_item_ctor_2(c, x0, x1, x2, x3, lo, hi);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_fb58,
        a_group_item_measure,
        "MenuSysGroupItem_Measure",
    ),
    (0x002c_a258, a_item_ctor, "MenuSysItem_ctor"),
    (0x002c_a280, a_item_dtor, "MenuSysItem_dtor"),
    (0x002c_a2b0, a_item_handle_input, "MenuSysItem_HandleInput"),
    (
        0x002c_a320,
        a_item_is_selectable,
        "MenuSysItem_IsSelectable",
    ),
    (0x002c_a378, a_item_is_visible, "MenuSysItem_IsVisible"),
    (0x002c_a388, a_item_set_visible, "MenuSysItem_SetVisible"),
    (0x002c_a3b0, a_item_is_disabled, "MenuSysItem_IsDisabled"),
    (
        0x002c_a3e8,
        a_item_get_input_code,
        "MenuSysItem_GetInputCode",
    ),
    (0x002c_aa58, a_page_ctor, "MenuSysPage_ctor"),
    (0x002c_aa80, a_page_dtor, "MenuSysPage_dtor"),
    (
        0x002c_aab0,
        a_page_validate_selection,
        "MenuSysPage_ValidateSelection",
    ),
    (0x002c_ab08, a_page_select_next, "MenuSysPage_SelectNext"),
    (0x002c_abe0, a_page_select_prev, "MenuSysPage_SelectPrev"),
    (0x002c_acc0, a_page_handle_input, "MenuSysPage_HandleInput"),
    (0x002c_b180, a_page_begin_draw, "MenuSysPage_BeginDraw"),
    (0x002c_b2f8, a_page_end_draw, "MenuSysPage_EndDraw"),
    (0x002c_b350, a_build_quad, "MenuSys_BuildQuad"),
    (0x002c_b880, a_page_set_row_color, "MenuSysPage_SetRowColor"),
    (0x002c_bcc8, a_page_insert_item, "MenuSysPage_InsertItem"),
    (
        0x002c_be10,
        a_page_remove_all_items,
        "MenuSysPage_RemoveAllItems",
    ),
    (
        0x002c_be68,
        a_page_set_selection,
        "MenuSysPage_SetSelection",
    ),
    (
        0x002c_bf08,
        a_page_get_selected_index,
        "MenuSysPage_GetSelectedIndex",
    ),
    (
        0x002c_bf30,
        a_page_get_selected_item,
        "MenuSysPage_GetSelectedItem",
    ),
    (0x002c_bf60, a_page_on_activate, "MenuSysPage_OnActivate"),
    (
        0x002c_bfd0,
        a_page_on_deactivate,
        "MenuSysPage_OnDeactivate",
    ),
    (0x002c_c048, a_sys_dtor, "MenuSys_dtor"),
    (0x002c_c070, a_sys_reset, "MenuSys_Reset"),
    (0x002c_c0c0, a_sys_update, "MenuSys_Update"),
    (0x002c_c350, a_sys_draw, "MenuSys_Draw"),
    (0x002c_c3b8, a_sys_push_page, "MenuSys_PushPage"),
    (0x002c_c460, a_sys_pop_page, "MenuSys_PopPage"),
    (
        0x002c_c578,
        a_bool_item_handle_input,
        "MenuSysBoolItem_HandleInput",
    ),
    (0x002c_c758, a_bool_item_draw, "MenuSysBoolItem_Draw"),
    (0x002c_cc38, a_enum_item_draw, "MenuSysEnumItem_Draw"),
    (0x002c_ccc8, a_submenu_item_ctor, "MenuSysSubmenuItem_ctor"),
    (
        0x002c_cd20,
        a_submenu_item_handle_input,
        "MenuSysSubmenuItem_HandleInput",
    ),
    (
        0x002c_cd90,
        a_submenu_item_measure,
        "MenuSysSubmenuItem_Measure",
    ),
    (0x002c_cdf0, a_back_item_ctor, "MenuSysBackItem_ctor"),
    (
        0x002c_ce38,
        a_back_item_handle_input,
        "MenuSysBackItem_HandleInput",
    ),
    (0x002c_cea8, a_back_item_measure, "MenuSysBackItem_Measure"),
    (0x002c_cf08, a_action_item_ctor, "MenuSysActionItem_ctor"),
    (
        0x002c_cf98,
        a_action_item_ctor_3,
        "MenuSysActionItem_ctor_3",
    ),
    (
        0x002c_d008,
        a_action_item_handle_input,
        "MenuSysActionItem_HandleInput",
    ),
    (
        0x002c_d090,
        a_action_item_measure,
        "MenuSysActionItem_Measure",
    ),
    (0x002c_d0e8, a_action_item_draw, "MenuSysActionItem_Draw"),
    (
        0x002c_d1d0,
        a_callback_item_handle_input,
        "MenuSysCallbackItem_HandleInput",
    ),
    (
        0x002c_d240,
        a_callback_item_measure,
        "MenuSysCallbackItem_Measure",
    ),
    (
        0x002c_d2f0,
        a_label_item_measure,
        "MenuSysLabelItem_Measure",
    ),
    (
        0x002c_d3a0,
        a_spacer_item_measure,
        "MenuSysSpacerItem_Measure",
    ),
    (
        0x002c_d578,
        a_int8_item_reset_value,
        "MenuSysInt8Item_ResetValue",
    ),
    (0x002c_d7b8, a_int8_item_measure, "MenuSysInt8Item_Measure"),
    (0x002c_d7f0, a_int8_item_draw, "MenuSysInt8Item_Draw"),
    (0x002c_d8f8, a_int_item_ctor_3, "MenuSysIntItem_ctor_3"),
    (
        0x002c_d9b8,
        a_int_item_reset_value,
        "MenuSysIntItem_ResetValue",
    ),
    (0x002c_dbf0, a_int_item_measure, "MenuSysIntItem_Measure"),
    (0x002c_dc28, a_int_item_draw, "MenuSysIntItem_Draw"),
    (0x002c_dce8, a_float_item_ctor_2, "MenuSysFloatItem_ctor_2"),
    (
        0x002c_df78,
        a_float_item_reset_value,
        "MenuSysFloatItem_ResetValue",
    ),
    (
        0x002c_dfa0,
        a_float_item_measure,
        "MenuSysFloatItem_Measure",
    ),
    (0x002c_e100, a_float_item_draw, "MenuSysFloatItem_Draw"),
    (
        0x002c_e368,
        a_float_range_item_measure,
        "MenuSysFloatRangeItem_Measure",
    ),
    (
        0x002c_e3a0,
        a_float_range_item_draw,
        "MenuSysFloatRangeItem_Draw",
    ),
    (
        0x002c_e418,
        a_text_edit_item_ctor,
        "MenuSysTextEditItem_ctor",
    ),
    (
        0x002c_ed20,
        a_color_channel_item_ctor,
        "MenuSysColorChannelItem_ctor",
    ),
    (0x002c_f8d8, a_group_item_v08, "MenuSysGroupItem_v08"),
    (0x002c_fb28, a_group_item_v10, "MenuSysGroupItem_v10"),
    (0x002c_fd28, a_group_item_draw, "MenuSysGroupItem_Draw"),
    (
        0x002c_fe78,
        a_group_item_on_focus,
        "MenuSysGroupItem_OnFocus",
    ),
    (
        0x002c_ff28,
        a_color_swatch_item_ctor,
        "MenuSysColorSwatchItem_ctor",
    ),
    (
        0x002c_ff88,
        a_color_swatch_item_measure,
        "MenuSysColorSwatchItem_Measure",
    ),
    (
        0x002d_0450,
        a_vector_label_item_measure,
        "MenuSysVectorLabelItem_Measure",
    ),
    (
        0x002d_0500,
        a_vector_label_item_draw,
        "MenuSysVectorLabelItem_Draw",
    ),
    (
        0x002d_08e0,
        a_point2d_item_on_focus,
        "MenuSysPoint2DItem_OnFocus",
    ),
    (
        0x002d_0d48,
        a_point2d_item_measure,
        "MenuSysPoint2DItem_Measure",
    ),
    (
        0x002d_19b8,
        a_wscript_man_obj_trigger_hook,
        "WScriptMan_ObjTriggerHook",
    ),
    (
        0x002d_1a30,
        a_wscript_man_try_run_obj_script3,
        "WScriptMan_TryRunObjScript3",
    ),
    (
        0x002d_1ac8,
        a_wscript_man_run_obj_script5_hook,
        "WScriptMan_RunObjScript5Hook",
    ),
    (0x002d_1af0, a_world_get_rider_count, "World_GetRiderCount"),
    (0x002d_1b08, a_world_get_rider, "World_GetRider"),
    (0x002d_1b30, a_mod_obj_call_slot7, "ModObj_CallSlot7"),
    (
        0x002d_1b58,
        a_world_get_rider_position,
        "World_GetRiderPosition",
    ),
    (
        0x002d_1c98,
        a_world_get_ai_frame_count,
        "World_GetAIFrameCount",
    ),
    (
        0x002d_1cb0,
        a_world_get_flag_manager,
        "World_GetFlagManager",
    ),
    (0x002d_1ba0, a_world_get_peak_number, "World_GetPeakNumber"),
    (
        0x002d_19e8,
        a_wscript_man_try_run_kill_script,
        "WScriptMan_TryRunKillScript",
    ),
    (
        0x002d_1bf0,
        a_world_add_focus_object,
        "World_AddFocusObject",
    ),
    (
        0x002d_1a78,
        a_wscriptman_run_obj_script0_hook,
        "WScriptMan_RunObjScript0Hook",
    ),
    (0x002c_a368, a_item_on_focus, "MenuSysItem_OnFocus"),
    (0x002c_a370, a_item_on_blur, "MenuSysItem_OnBlur"),
    (0x002c_a408, a_item_get_left_axis, "MenuSysItem_GetLeftAxis"),
    (
        0x002c_a428,
        a_item_get_right_axis,
        "MenuSysItem_GetRightAxis",
    ),
    (0x002c_a448, a_item_get_up_axis, "MenuSysItem_GetUpAxis"),
    (0x002c_a468, a_item_get_down_axis, "MenuSysItem_GetDownAxis"),
    (
        0x002c_a488,
        a_item_is_slow_mod_held,
        "MenuSysItem_IsSlowModHeld",
    ),
    (
        0x002c_a4a8,
        a_item_is_fine_mod_held,
        "MenuSysItem_IsFineModHeld",
    ),
    (0x002c_a4c8, a_item_measure_row, "MenuSysItem_MeasureRow"),
    (0x002c_a768, a_item_draw_row_text, "MenuSysItem_DrawRowText"),
    (0x002c_a988, a_item_draw_row, "MenuSysItem_DrawRow"),
    (0x002c_ad48, a_page_on_action, "MenuSysPage_OnAction"),
    (0x002c_ad50, a_page_v04, "MenuSysPage_v04"),
    (0x002c_ad58, a_page_draw, "MenuSysPage_Draw"),
    (0x002c_b498, a_page_draw_frame, "MenuSysPage_DrawFrame"),
    (
        0x002c_b8c8,
        a_page_draw_scroll_arrow_down,
        "MenuSysPage_DrawScrollArrowDown",
    ),
    (
        0x002c_bac8,
        a_page_draw_scroll_arrow_up,
        "MenuSysPage_DrawScrollArrowUp",
    ),
    (0x002c_bd50, a_page_remove_item, "MenuSysPage_RemoveItem"),
    (0x002c_be20, a_page_sort_items, "MenuSysPage_SortItems"),
    (0x002c_c018, a_sys_ctor, "MenuSys_ctor"),
    (0x002c_c0b8, a_sys_set_active, "MenuSys_SetActive"),
    (0x002c_c248, a_sys_get_input_code, "MenuSys_GetInputCode"),
    (0x002c_c250, a_sys_get_key_code, "MenuSys_GetKeyCode"),
    (0x002c_c258, a_sys_get_key_char, "MenuSys_GetKeyChar"),
    (0x002c_c260, a_sys_get_left_axis, "MenuSys_GetLeftAxis"),
    (0x002c_c280, a_sys_get_right_axis, "MenuSys_GetRightAxis"),
    (0x002c_c2a0, a_sys_get_up_axis, "MenuSys_GetUpAxis"),
    (0x002c_c2c0, a_sys_get_down_axis, "MenuSys_GetDownAxis"),
    (0x002c_c2e0, a_sys_is_slow_mod_held, "MenuSys_IsSlowModHeld"),
    (0x002c_c318, a_sys_is_fine_mod_held, "MenuSys_IsFineModHeld"),
    (0x002c_c500, a_bool_item_ctor, "MenuSysBoolItem_ctor"),
    (0x002c_c648, a_bool_item_measure, "MenuSysBoolItem_Measure"),
    (0x002c_c7b0, a_enum_item_ctor, "MenuSysEnumItem_ctor"),
    (0x002c_c7f8, a_enum_item_ctor_2, "MenuSysEnumItem_ctor_2"),
    (0x002c_c838, a_enum_item_ctor_3, "MenuSysEnumItem_ctor_3"),
    (
        0x002c_c8f0,
        a_enum_item_handle_input,
        "MenuSysEnumItem_HandleInput",
    ),
    (0x002c_cb18, a_enum_item_measure, "MenuSysEnumItem_Measure"),
    (0x002c_cdc8, a_submenu_item_draw, "MenuSysSubmenuItem_Draw"),
    (0x002c_cee0, a_back_item_draw, "MenuSysBackItem_Draw"),
    (
        0x002c_cf50,
        a_action_item_ctor_2,
        "MenuSysActionItem_ctor_2",
    ),
    (
        0x002c_d128,
        a_callback_item_ctor,
        "MenuSysCallbackItem_ctor",
    ),
    (
        0x002c_d168,
        a_callback_item_ctor_2,
        "MenuSysCallbackItem_ctor_2",
    ),
    (
        0x002c_d278,
        a_callback_item_draw,
        "MenuSysCallbackItem_Draw",
    ),
    (0x002c_d2a0, a_label_item_ctor, "MenuSysLabelItem_ctor"),
    (
        0x002c_d2e8,
        a_label_item_can_focus,
        "MenuSysLabelItem_IsSelectable",
    ),
    (0x002c_d328, a_label_item_draw, "MenuSysLabelItem_Draw"),
    (0x002c_d350, a_spacer_item_ctor, "MenuSysSpacerItem_ctor"),
    (
        0x002c_d398,
        a_spacer_item_can_focus,
        "MenuSysSpacerItem_IsSelectable",
    ),
    (0x002c_d3f0, a_spacer_item_draw, "MenuSysSpacerItem_Draw"),
    (0x002c_d3f8, a_int8_item_ctor, "MenuSysInt8Item_ctor"),
    (0x002c_d450, a_int8_item_ctor_2, "MenuSysInt8Item_ctor_2"),
    (0x002c_d4a0, a_int8_item_ctor_3, "MenuSysInt8Item_ctor_3"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, Rng, SP as TEST_SP};

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of this file's fakes and their state.
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0x6d65_6e75;
    /// The measure fake: call counter and the script of the rectangles it writes.
    const MSR_N: u32 = DATA + 0x5008;
    const MSR_SCRIPT: u32 = DATA + 0x5100;
    /// A function this file does not test, hooked as the items' "measure" method.
    const MEASURE_FN: u32 = 0x002c_a988;
    /// A word of the page this file only fills.
    const PG_UNK128: u32 = 0x128;

    /// The page, the items, the item and page vtables, the menu system.
    const PAGE: u32 = DATA + 0x100;
    const ITEM: u32 = DATA + 0x400;
    const ITEM_SIZE: u32 = 0x40;
    const IVT: u32 = DATA + 0x1000;
    const PVT: u32 = DATA + 0x1100;
    const SYS: u32 = DATA + 0x1200;
    /// The group item, its output rectangle.
    const GROUP: u32 = DATA + 0x8000;
    const OUT: u32 = DATA + 0x9000;
    /// The graphics manager, its vtable object, the draw-state stack, the quad's vertices, the
    /// rectangle and the texture window.
    const GM: u32 = DATA + 0x10000;
    const GVT: u32 = DATA + 0x12000;
    const TOP: u32 = DATA + 0x12800;
    const QUAD: u32 = DATA + 0x13000;
    const RECT: u32 = DATA + 0x13200;
    const TEX: u32 = DATA + 0x13240;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn rd(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 10] = [
            0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 0.001, 100.0, -77.25, 127.0,
        ];
        if r.next_u32() % 7 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 10) as usize].to_bits()
        }
    }

    /// Random words in a region both sides must leave alone or overwrite alike.
    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for i in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * i, v);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`) with a
    /// zeroed stack window (both frames read the same), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6d00_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (TEST_SP - 0x800..TEST_SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `operator delete`: answers a constant.
    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0x1234);
    }

    /// The items' measure method: writes the next rectangle of the script at `a0`.
    fn fake_measure(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(MSR_N);
        c.bus.write32(MSR_N, n + 1);
        let out = c.g[A0][0] as u32;
        for k in 0..4 {
            let v = c.bus.read32(MSR_SCRIPT + 16 * (n % 8) + 4 * k);
            c.bus.write32(out + 4 * k, v);
        }
        answer(c, out);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 2] =
            [(0x0031_7e50, fake_delete), (0x002c_a988, fake_measure)];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// A vtable slot `{delta, fn}` at `vt + 8 * slot`.
    fn put_slot(c: &mut Cpu, vt: u32, slot: u32, delta: u16, f: u32) {
        c.bus.write16(vt + 8 * slot, delta);
        c.bus.write32(vt + 8 * slot + 4, f);
    }

    /// The menu world: eight items (flags mixed, owner the page), their vtable (the real
    /// `input` and `canHaveFocus`, the hooked measure, fake focus methods), a page of 1..5 of
    /// them with a valid selection, its vtable and the menu system with a key code.
    fn world(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        let code = pick(r, &[0, 1, 7, 8, 2, 5, 0xffff_ffff, 3, 4]);
        put32(c, SYS + 0x48, code);
        put_slot(c, IVT, VT_INPUT, 0, 0x002c_a2b0);
        put_slot(c, IVT, VT_CAN_FOCUS, 0, 0x002c_a320);
        put_slot(c, IVT, VT_MEASURE, 0, MEASURE_FN);
        put_slot(c, IVT, VT_GAIN_FOCUS, 8, FAKE + 0x10);
        put_slot(c, IVT, VT_LOSE_FOCUS, 0xfffc, FAKE + 0x20);
        put_slot(c, PVT, VT_DRAW_BOX, 0x10, FAKE + 0x40);
        for i in 0..8 {
            let it = ITEM + i * ITEM_SIZE;
            let mut flags = r.next_u32() & 0xf;
            if r.next_u32() % 3 != 0 {
                flags |= FLAG_ACTIVE;
            }
            let (id, a) = (r.next_u32(), r.next_u32());
            put32(c, it + IT_OWNER, PAGE);
            put32(c, it + IT_FLAGS, flags);
            put32(c, it + IT_ID, id);
            put32(c, it + IT_ARG, a);
            put32(c, it + IT_VTABLE, IVT);
        }
        let n = 1 + r.next_u32() % 5;
        let sel = r.next_u32() % n;
        let (u8_, u128_) = (r.next_u32(), r.next_u32());
        put32(c, PAGE + PG_COUNT, n);
        put32(c, PAGE + PG_SELECTED, sel);
        put32(c, PAGE + PG_UNK8, u8_);
        for i in 0..n {
            put32(c, PAGE + PG_ITEMS + 4 * i, ITEM + i * ITEM_SIZE);
        }
        put32(c, PAGE + PG_SYS, SYS);
        put32(c, PAGE + PG_UNK128, u128_);
        put32(c, PAGE + PG_VTABLE, PVT);
    }

    fn item_of(r: &mut Rng) -> u32 {
        ITEM + (r.next_u32() % 8) * ITEM_SIZE
    }

    // --- Item. -----------------------------------------------------------------------------------

    /// Random words around the item: the constructor sets flags, vtable, id and argument and
    /// leaves the owner alone.
    #[test]
    fn item_ctor_boundary() {
        store_v0!(t, a_item_ctor);
        run(t, 0x002c_a258, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 8);
            let id = r.next_u32();
            args(c, &[ITEM, id]);
        });
    }

    /// Flags without bit 0 (no delete), with it, and with only higher bits; the faked delete
    /// answers a constant (`a1` is the masked flag).
    #[test]
    fn item_dtor_boundary() {
        store_v0!(t, a_item_dtor);
        run(t, 0x002c_a280, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, ITEM, 8);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x100]);
            args(c, &[ITEM, flags]);
        });
    }

    /// Every key code of the table (down, up, cancel, back, others, negative).
    #[test]
    fn item_handle_input_boundary() {
        store_v0!(t, a_item_handle_input);
        run(t, 0x002c_a2b0, SEEDS, &|c, r, _| {
            world(c, r);
            let it = item_of(r);
            args(c, &[it]);
        });
    }

    /// Visible or not, locked or not (flags random).
    #[test]
    fn item_is_selectable_boundary() {
        store_v0!(t, a_item_is_selectable);
        run(t, 0x002c_a320, SEEDS, &|c, r, _| {
            world(c, r);
            let it = item_of(r);
            args(c, &[it]);
        });
    }

    #[test]
    fn item_is_visible_boundary() {
        store_v0!(t, a_item_is_visible);
        run(t, 0x002c_a378, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 8);
            args(c, &[ITEM]);
        });
    }

    /// Clear (0) and set (1, and other non-zero) over random flags.
    #[test]
    fn item_set_visible_boundary() {
        store_v0!(t, a_item_set_visible);
        run(t, 0x002c_a388, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 8);
            let on = pick(r, &[0, 1, 0, 0x100]);
            args(c, &[ITEM, on]);
        });
    }

    #[test]
    fn item_is_disabled_boundary() {
        store_v0!(t, a_item_is_disabled);
        run(t, 0x002c_a3b0, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 8);
            args(c, &[ITEM]);
        });
    }

    #[test]
    fn item_get_input_code_boundary() {
        store_v0!(t, a_item_get_input_code);
        run(t, 0x002c_a3e8, SEEDS, &|c, r, _| {
            world(c, r);
            let it = item_of(r);
            args(c, &[it]);
        });
    }

    // --- Page. -----------------------------------------------------------------------------------

    #[test]
    fn page_ctor_boundary() {
        store_v0!(t, a_page_ctor);
        run(t, 0x002c_aa58, SEEDS, &|c, r, _| {
            fill(c, r, PAGE, 0x4c);
            args(c, &[PAGE]);
        });
    }

    #[test]
    fn page_dtor_boundary() {
        store_v0!(t, a_page_dtor);
        run(t, 0x002c_aa80, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, PAGE, 0x4c);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[PAGE, flags]);
        });
    }

    /// The selected item can hold the focus (nothing else happens) or cannot (`nextFocus` runs:
    /// wraps to a focusable item, or comes back to the start).
    #[test]
    fn page_validate_selection_boundary() {
        store_v0!(t, a_page_validate_selection);
        run(t, 0x002c_aab0, SEEDS, &|c, r, _| {
            world(c, r);
            args(c, &[PAGE]);
        });
    }

    /// One to five items with random focusability: a focusable next item (lose and gain
    /// focus), none (wraps back to the start), a single item (back at once).
    #[test]
    fn page_select_next_boundary() {
        store_v0!(t, a_page_select_next);
        run(t, 0x002c_ab08, SEEDS, &|c, r, _| {
            world(c, r);
            args(c, &[PAGE]);
        });
    }

    #[test]
    fn page_select_prev_boundary() {
        store_v0!(t, a_page_select_prev);
        run(t, 0x002c_abe0, SEEDS, &|c, r, _| {
            world(c, r);
            args(c, &[PAGE]);
        });
    }

    /// Every key code: down and up move the focus (result 0), cancel and back and the others are
    /// returned.
    #[test]
    fn page_handle_input_boundary() {
        store_v0!(t, a_page_handle_input);
        run(t, 0x002c_acc0, SEEDS, &|c, r, _| {
            world(c, r);
            args(c, &[PAGE]);
        });
    }

    /// Counts 0..5, insertion at the start, the middle, the end, past the end and negative (the
    /// end); an open menu (stack set) with the selection before, at and after the index, and an
    /// empty menu; a closed menu.
    #[test]
    fn page_insert_item_boundary() {
        store_v0!(t, a_page_insert_item);
        run(t, 0x002c_bcc8, SEEDS, &|c, r, _| {
            fill(c, r, PAGE, 0x4c);
            fill(c, r, ITEM, 8);
            let n = pick(r, &[0, 1, 2, 3, 5, 4]);
            put32(c, PAGE + PG_COUNT, n);
            let sel = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            put32(c, PAGE + PG_SELECTED, sel);
            let stack = pick(r, &[0, SYS, SYS]);
            put32(c, PAGE + PG_SYS, stack);
            let index = pick(r, &[0, 1, 2, 3, 5, 7, 0xffff_ffff, 0x8000_0000, 4]);
            args(c, &[PAGE, ITEM, index]);
        });
    }

    /// "On" and "off" (and another non-zero) colours; the row word passes through.
    #[test]
    fn page_set_row_color_boundary() {
        store_v0!(t, a_page_set_row_color);
        run(t, 0x002c_b880, SEEDS, &|c, r, _| {
            world(c, r);
            let row = r.next_u32();
            let on = pick(r, &[0, 1, 0, 0x40]);
            args(c, &[PAGE, row, on]);
        });
    }

    // --- Draw set-up. ----------------------------------------------------------------------------

    /// The graphics manager: the pointer global, the draw-state stack (random words around the
    /// top), the vtable object with slot deltas (including a negative one) and fake methods.
    fn graphics(c: &mut Cpu, r: &mut Rng) {
        put32(c, GRMAN_PTR, GM);
        put32(c, GM + GM_TOP, TOP);
        put32(c, GM + GM_VTABLE, GVT);
        fill(c, r, TOP, 0x20);
        let slots = [
            GM_PUSH_VIEWPORT,
            GM_POP_VIEWPORT,
            GM_SET_VIEWPORT_ORTHO,
            GM_PUSH_VIEW,
            GM_POP_VIEW,
            GM_SET_VIEW1,
            GM_RENDER_TRI_STRIP,
        ];
        for (k, s) in slots.into_iter().enumerate() {
            let delta = pick(r, &[0, 4, 0xfff8, 0x20]) as u16;
            put_slot(c, GVT, s, delta, FAKE + 0x10 * k as u32);
        }
    }

    /// Random draw states (all bit patterns of the fields), the copy and the bit fields.
    #[test]
    fn page_begin_draw_boundary() {
        store_v0!(t, a_page_begin_draw);
        run(t, 0x002c_b180, SEEDS, &|c, r, _| {
            graphics(c, r);
        });
    }

    #[test]
    fn page_end_draw_boundary() {
        store_v0!(t, a_page_end_draw);
        run(t, 0x002c_b2f8, SEEDS, &|c, r, _| {
            graphics(c, r);
        });
    }

    /// Ordinary and arbitrary float rectangles and texture windows (sums of every kind),
    /// random vertex memory around the written words.
    #[test]
    fn build_quad_boundary() {
        store_v0!(t, a_build_quad);
        run(t, 0x002c_b350, SEEDS, &|c, r, _| {
            graphics(c, r);
            fill(c, r, QUAD, 0x40);
            for k in 0..4 {
                let v = rf(r);
                put32(c, RECT + 4 * k, v);
                let v = rf(r);
                put32(c, TEX + 4 * k, v);
            }
            args(c, &[QUAD, RECT, TEX]);
        });
    }

    // --- Group item. -----------------------------------------------------------------------------

    /// A group of 0..4 items from the world (visible or hidden by the flags), measured by the
    /// scripted rectangles; the group is the page's focus item (heights of every row count) or
    /// not; the shown item is one of the rows, or none.
    #[test]
    fn group_item_measure_boundary() {
        store_v0!(t, a_group_item_measure);
        run(t, 0x002c_fb58, SEEDS, &|c, r, _| {
            world(c, r);
            fill(c, r, GROUP, 0x180);
            fill(c, r, OUT, 4);
            for k in 0..32 {
                let v = rf(r);
                put32(c, MSR_SCRIPT + 4 * k, v);
            }
            let sel = rd(c, PAGE + PG_SELECTED);
            if r.next_u32() % 3 == 0 {
                put32(c, PAGE + PG_ITEMS + 4 * sel, GROUP);
                put32(c, GROUP + IT_FLAGS, FLAG_ACTIVE);
                put32(c, GROUP + IT_VTABLE, IVT);
            }
            put32(c, GROUP + GR_OWNER, PAGE);
            let shown = match r.next_u32() % 3 {
                0 => 0,
                _ => item_of(r),
            };
            put32(c, GROUP + GR_CURRENT, shown);
            let n = pick(r, &[0, 1, 2, 3, 4, 3]);
            put32(c, GROUP + GR_COUNT, n);
            for i in 0..n {
                let it = item_of(r);
                put32(c, GROUP + GR_ITEMS + 4 * i, it);
            }
            args(c, &[OUT, GROUP]);
        });
    }

    // --- List `list-n6-util-menu-2`: the page, the menu system and the item classes. -----------

    use crate::difftest::GAME_GP;

    /// The pad's float result, the keyboard's key, character and answer, the page-input answer.
    const EVAL_RES: u32 = DATA + 0x5300;
    const KB_KEY: u32 = DATA + 0x5304;
    const KB_CHR: u32 = DATA + 0x5308;
    const KB_OK: u32 = DATA + 0x530c;
    const IN_RES: u32 = DATA + 0x5310;
    /// The font object, the pad (a cell holding a pointer to a cell holding the word), the keyboard
    /// object.
    const FONT: u32 = DATA + 0x5400;
    const PADP: u32 = DATA + 0x5440;
    const INNER: u32 = DATA + 0x5450;
    const KBOBJ: u32 = DATA + 0x5470;
    /// The word the bool and enum items point to, the enum item's table.
    const BOOLP: u32 = DATA + 0x5500;
    const ETAB: u32 = DATA + 0x5600;
    /// Eight pages for the menu system's stack (only their vtable matters).
    const PGS: u32 = DATA + 0x2000;
    /// Functions this list's tests fake: the page's input slot, the item row measure.
    const PAGE_INPUT_FN: u32 = 0x002c_ad50;

    /// `InputBinding_EvalFloat`: answers the float in `EVAL_RES` in `f0`.
    fn fake_eval(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.bus.read32(EVAL_RES);
        answer(c, 0x77);
    }

    /// `cUsbKeyboard_GetKey`: writes the scripted key and character through `a2` / `a3`.
    fn fake_key(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (key, chr) = (c.g[A2][0] as u32, c.g[A3][0] as u32);
        let (k, h) = (c.bus.read32(KB_KEY), c.bus.read32(KB_CHR));
        c.bus.write32(key, k);
        c.bus.write32(chr, h);
        let ok = c.bus.read32(KB_OK);
        answer(c, ok);
    }

    /// The page's input slot (a real function of this unit's neighbourhood): the scripted answer.
    fn fake_page_input(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(IN_RES);
        answer(c, v);
    }

    /// `MenuSysItem_MeasureRow`: answers its first argument.
    fn fake_measure_row(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let out = c.g[A0][0] as u32;
        answer(c, out);
    }

    /// [`arm`] and the fakes of this list.
    fn arm2(c: &mut Cpu) {
        arm(c);
        let slots: [(u32, fn(&mut Cpu)); 4] = [
            (0x0032_0bf0, fake_eval),
            (0x0026_6ba8, fake_key),
            (0x002c_ad50, fake_page_input),
            (0x002c_a4c8, fake_measure_row),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// The jump table of `MenuSys_Update`'s key map (`0x486630`, keys 13..46).
    fn key_table(c: &mut Cpu) {
        for i in 0..0x22u32 {
            let v: u32 = match i + 0xd {
                0xd => 0x2cc1b4,
                0x1b => 0x2cc1bc,
                0x25 => 0x2cc194,
                0x26 => 0x2cc184,
                0x27 => 0x2cc19c,
                0x28 => 0x2cc18c,
                0x2d => 0x2cc1a4,
                0x2e => 0x2cc1ac,
                _ => 0x2cc1c4,
            };
            put32(c, 0x0048_6630 + 4 * i, v);
        }
    }

    /// [`world`], the page vtable's other slots (input, action, render, activate, deactivate), the
    /// menu system (`SYS`) with eight pages stacked, `depth` of them open, the font, and the
    /// draw-scale constant.
    fn world2(c: &mut Cpu, r: &mut Rng, depth: u32) {
        world(c, r);
        arm2(c);
        put_slot(c, PVT, PVT_INPUT, 8, PAGE_INPUT_FN);
        put_slot(c, PVT, PVT_ACTION, 4, FAKE + 0x60);
        put_slot(c, PVT, PVT_RENDER, 0xfff8, FAKE + 0x70);
        put_slot(c, PVT, PVT_ACTIVATE, 0x10, FAKE + 0x80);
        put_slot(c, PVT, PVT_DEACTIVATE, 0xfff0, FAKE + 0x90);
        for i in 0..8 {
            let p = PGS + i * 0x200;
            put32(c, p + PG_VTABLE, PVT);
            put32(c, SYS + SY_MENUS + 4 * i, p);
        }
        put32(c, SYS + SY_DEPTH, depth);
        put32(c, SYS + SY_FONT, FONT);
        for k in 0..16 {
            let v = rf(r);
            put32(c, FONT + 4 * k, v);
        }
        let v = rf(r);
        put32(c, GAME_GP - GP_DRAW_SCALE, v);
    }

    /// A key code the items' input maps to every branch of the bool, submenu and back items
    /// (Enter 6, Left 2, Right 3, the base's own navigation, others).
    fn key_code(c: &mut Cpu, r: &mut Rng) {
        let code = pick(r, &[0, 1, 2, 3, 6, 6, 6, 7, 8, 5, 4]);
        put32(c, SYS + 0x48, code);
    }

    /// The bool or enum item's own fields: text, two labels (or none), the word they follow.
    fn bool_fields(c: &mut Cpu, r: &mut Rng, it: u32) {
        let own = r.next_u32();
        put32(c, it + IT_F14, own);
        for off in [IT_F18, IT_F1C] {
            let (x, y) = (r.next_u32() | 1, r.next_u32() | 1);
            let v = pick(r, &[0, x, y]);
            put32(c, it + off, v);
        }
        put32(c, it + IT_F20, BOOLP);
        let w = pick(r, &[0, 1, 0xff]);
        put32(c, BOOLP, w);
    }

    /// No effect but two words.
    #[test]
    fn page_remove_all_items_boundary() {
        run(a_page_remove_all_items, 0x002c_be10, SEEDS, &|c, r, _| {
            fill(c, r, PAGE, 0x4c);
            args(c, &[PAGE]);
        });
    }

    /// Positive and negative (from the end) indices, the current selection (nothing happens) and
    /// a change (lose focus, gain focus with 2, `checkFocus`). Not reached: an index outside the
    /// item array (the old body then calls through whatever the array holds there).
    #[test]
    fn page_set_selection_boundary() {
        run(a_page_set_selection, 0x002c_be68, SEEDS, &|c, r, _| {
            world2(c, r, 1);
            let n = rd(c, PAGE + PG_COUNT);
            let target = r.next_u32() % n;
            let index = if r.next_u32() % 2 == 0 {
                target
            } else {
                target.wrapping_sub(n)
            };
            args(c, &[PAGE, index]);
        });
    }

    /// `checkFocus` (the selected item can or cannot hold the focus), then the selection.
    #[test]
    fn page_get_selected_index_boundary() {
        store_v0!(t, a_page_get_selected_index);
        run(t, 0x002c_bf08, SEEDS, &|c, r, _| {
            world2(c, r, 1);
            args(c, &[PAGE]);
        });
    }

    #[test]
    fn page_get_selected_item_boundary() {
        store_v0!(t, a_page_get_selected_item);
        run(t, 0x002c_bf30, SEEDS, &|c, r, _| {
            world2(c, r, 1);
            args(c, &[PAGE]);
        });
    }

    /// The selection in range, at the count and beyond it (clamped to the last item).
    #[test]
    fn page_on_activate_boundary() {
        run(a_page_on_activate, 0x002c_bf60, SEEDS, &|c, r, _| {
            world2(c, r, 1);
            let n = rd(c, PAGE + PG_COUNT);
            let sel = rd(c, PAGE + PG_SELECTED);
            let sel = pick(r, &[sel, n - 1, n, n + 3]);
            put32(c, PAGE + PG_SELECTED, sel);
            args(c, &[PAGE, SYS]);
        });
    }

    #[test]
    fn page_on_deactivate_boundary() {
        run(a_page_on_deactivate, 0x002c_bfd0, SEEDS, &|c, r, _| {
            world2(c, r, 1);
            args(c, &[PAGE]);
        });
    }

    /// Flags with and without bit 0 (the faked delete answers a constant).
    #[test]
    fn sys_dtor_boundary() {
        run(a_sys_dtor, 0x002c_c048, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, SYS, 0x1c);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x100]);
            args(c, &[SYS, flags]);
        });
    }

    #[test]
    fn sys_reset_boundary() {
        run(a_sys_reset, 0x002c_c070, SEEDS, &|c, r, _| {
            fill(c, r, SYS, 0x1c);
            args(c, &[SYS]);
        });
    }

    /// The typed pad has buttons (its block still says none): the menu command is read.
    #[test]
    fn sys_update_asks_the_typed_pad() {
        const PAD: u32 = DATA + 0xc000;
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 0, 0x6d00_0000, 0);
        world2(&mut c, &mut r, 1);
        put32(&mut c, SYS + SY_PAD, PADP);
        put32(&mut c, PADP, PAD);
        put32(&mut c, PAD, 0);
        ssx3_game_input::pad::pad(&mut c, PAD).count = 24;
        put32(&mut c, EVAL_RES, 2.0f32.to_bits());
        put32(&mut c, SYS + SY_INPUT, 9);
        put32(&mut c, IN_RES, 0);
        c.g[A0][0] = sx(SYS);
        a_sys_update(&mut c);
        assert_eq!(c.bus.read32(SYS + SY_INPUT), 2);
    }

    /// No page open; no pad (null pad, null inner pointer, a zero word); a command from the pad
    /// (the float -1.0 and -1.5 give -1, others a command) or none and the keyboard (none, no
    /// key, a key with a character below and above 32, every key of the table and others); the
    /// top page's answer 0, 1 (pop), 2 (pop all) and others. The jump table is written from the
    /// image.
    #[test]
    fn sys_update_boundary() {
        run(a_sys_update, 0x002c_c0c0, SEEDS * 3, &|c, r, _| {
            let depth = pick(r, &[0, 1, 1, 2, 5, 8]);
            world2(c, r, depth);
            key_table(c);
            fill(c, r, SYS + SY_INPUT, 4);
            put32(c, SYS + SY_FONT, FONT);
            match r.next_u32() % 7 {
                0 => put32(c, SYS + SY_PAD, 0),
                1 => {
                    put32(c, SYS + SY_PAD, PADP);
                    put32(c, PADP, 0);
                }
                2 => {
                    put32(c, SYS + SY_PAD, PADP);
                    put32(c, PADP, INNER);
                    put32(c, INNER, 0);
                }
                _ => {
                    put32(c, SYS + SY_PAD, PADP);
                    put32(c, PADP, INNER);
                    let x = r.next_u32() | 1;
                    let w = pick(r, &[1, 0xffff_ffff, x]);
                    put32(c, INNER, w);
                }
            }
            let arbitrary = rf(r);
            let res = pick(
                r,
                &[
                    (-1.0f32).to_bits(),
                    (-1.0f32).to_bits(),
                    (-1.5f32).to_bits(),
                    (-1.0f32).to_bits(),
                    0,
                    2.0f32.to_bits(),
                    arbitrary,
                ],
            );
            put32(c, EVAL_RES, res);
            let kb = pick(r, &[0, KBOBJ, KBOBJ, KBOBJ]);
            put32(c, GAME_GP + GP_KEYBOARD, kb);
            let ok = pick(r, &[0, 1, 1, 0x55]);
            put32(c, KB_OK, ok);
            let key = pick(
                r,
                &[
                    0x26,
                    0x28,
                    0x25,
                    0x27,
                    0x2d,
                    0x2e,
                    0xd,
                    0x1b,
                    0x10,
                    0x100,
                    0,
                    0xffff_ffff,
                    0x0c,
                    0x2f,
                ],
            );
            put32(c, KB_KEY, key);
            let chr = pick(r, &[0, 5, 31, 32, 100, 0xffff_ffff, 0x8000_0000]);
            put32(c, KB_CHR, chr);
            let ans = pick(r, &[0, 1, 2, 2, 3, 0xffff_ffff]);
            put32(c, IN_RES, ans);
            if r.next_u32() % 2 == 1 && c.bus.read32(SYS + SY_PAD) == PADP {
                // A live typed input holds the pad; the guest words are stale.
                c.object::<ssx3_game_base::input::Input>(PADP);
                put32(c, PADP, 0x1357_9bdf);
                put32(c, PADP + 4, 0x2468_ace0);
            }
            args(c, &[SYS]);
        });
    }

    /// The font scaled (ordinary and arbitrary floats), one to eight pages.
    #[test]
    fn sys_draw_boundary() {
        run(a_sys_draw, 0x002c_c350, SEEDS, &|c, r, _| {
            let depth = pick(r, &[1, 2, 5, 8]);
            world2(c, r, depth);
            args(c, &[SYS]);
        });
    }

    /// An empty stack (nothing deactivates) and one to seven pages.
    #[test]
    fn sys_push_page_boundary() {
        run(a_sys_push_page, 0x002c_c3b8, SEEDS, &|c, r, _| {
            let depth = r.next_u32() % 8;
            world2(c, r, depth);
            let page = PGS + 0x200 * (r.next_u32() % 8);
            args(c, &[SYS, page]);
        });
    }

    /// One page (the system goes inactive) and two to eight (the one below activates).
    #[test]
    fn sys_pop_page_boundary() {
        run(a_sys_pop_page, 0x002c_c460, SEEDS, &|c, r, _| {
            let depth = 1 + r.next_u32() % 8;
            world2(c, r, depth);
            args(c, &[SYS]);
        });
    }

    /// Every key code (Left, Right, Enter, the base's navigation, others), locked and unlocked
    /// items, both labels or one missing.
    #[test]
    fn bool_item_handle_input_boundary() {
        store_v0!(t, a_bool_item_handle_input);
        run(t, 0x002c_c578, SEEDS * 2, &|c, r, _| {
            world2(c, r, 1);
            key_code(c, r);
            let it = item_of(r);
            bool_fields(c, r, it);
            args(c, &[it]);
        });
    }

    /// No "on" label, no "off" label, both with the word set and clear.
    #[test]
    fn bool_item_draw_boundary() {
        store_v0!(t, a_bool_item_draw);
        run(t, 0x002c_c758, SEEDS, &|c, r, _| {
            world2(c, r, 1);
            let it = item_of(r);
            bool_fields(c, r, it);
            let ctx = r.next_u32();
            args(c, &[it, ctx]);
        });
    }

    /// A table of 0..4 entries, the current value matching the first, a later or no entry.
    #[test]
    fn enum_item_draw_boundary() {
        store_v0!(t, a_enum_item_draw);
        run(t, 0x002c_cc38, SEEDS, &|c, r, _| enum_item(c, r));
    }

    /// The same with an event due at the loop over the table, delivered there.
    #[test]
    fn enum_item_draw_events() {
        use crate::difftest::events::schedule;
        store_v0!(t, a_enum_item_draw);
        run(t, 0x002c_cc38, SEEDS, &|c, r, seed| {
            enum_item(c, r);
            let gp = c.g[GP];
            schedule(c, r, seed, 0x002c_cc38);
            c.g[GP] = gp;
        });
    }

    /// The menu world with an item over a table of 0..4 entries.
    fn enum_item(c: &mut Cpu, r: &mut Rng) {
        world2(c, r, 1);
        let it = item_of(r);
        let own = r.next_u32();
        put32(c, it + IT_F14, own);
        let n = pick(r, &[0, 1, 2, 3, 4, 3]);
        put32(c, it + IT_F18, n);
        put32(c, it + IT_F1C, ETAB);
        put32(c, it + IT_F20, BOOLP);
        for i in 0..4 {
            let text = r.next_u32();
            put32(c, ETAB + 8 * i, text);
            let key = pick(r, &[0, 1, 2, 3]);
            put32(c, ETAB + 8 * i + 4, key);
        }
        let cur = pick(r, &[0, 1, 2, 3, 7]);
        put32(c, BOOLP, cur);
        let ctx = r.next_u32();
        args(c, &[it, ctx]);
    }

    #[test]
    fn submenu_item_ctor_boundary() {
        store_v0!(t, a_submenu_item_ctor);
        run(t, 0x002c_ccc8, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, ITEM, 12);
            let (page, text) = (r.next_u32(), r.next_u32());
            args(c, &[ITEM, page, text]);
        });
    }

    /// Enter pushes the item's page (an empty or a stacked menu system); locked items and the
    /// other keys do not.
    #[test]
    fn submenu_item_handle_input_boundary() {
        store_v0!(t, a_submenu_item_handle_input);
        run(t, 0x002c_cd20, SEEDS * 2, &|c, r, _| {
            let depth = r.next_u32() % 8;
            world2(c, r, depth);
            key_code(c, r);
            let it = item_of(r);
            let page = PGS + 0x200 * (r.next_u32() % 8);
            put32(c, it + IT_F18, page);
            args(c, &[it]);
        });
    }

    #[test]
    fn submenu_item_measure_boundary() {
        store_v0!(t, a_submenu_item_measure);
        run(t, 0x002c_cd90, SEEDS, &|c, r, _| {
            world2(c, r, 1);
            let it = item_of(r);
            let text = r.next_u32();
            put32(c, it + IT_F14, text);
            fill(c, r, OUT, 4);
            args(c, &[OUT, it]);
        });
    }

    #[test]
    fn back_item_ctor_boundary() {
        store_v0!(t, a_back_item_ctor);
        run(t, 0x002c_cdf0, SEEDS, &|c, r, _| {
            arm2(c);
            fill(c, r, ITEM, 12);
            let text = r.next_u32();
            args(c, &[ITEM, text]);
        });
    }

    /// Enter pops the page (one to eight pages open); locked items and the other keys do not.
    #[test]
    fn back_item_handle_input_boundary() {
        store_v0!(t, a_back_item_handle_input);
        run(t, 0x002c_ce38, SEEDS * 2, &|c, r, _| {
            let depth = 1 + r.next_u32() % 8;
            world2(c, r, depth);
            key_code(c, r);
            let it = item_of(r);
            args(c, &[it]);
        });
    }

    // --- List 3: the row items' measure and draw wrappers, constructors and value resets. ---------

    /// The gate of list 3's fakes (the row, measure-row and `sprintf` recorders), the call counter
    /// and the call log (a tag, then the argument registers; the tag is 1 for a row draw, 2 for a
    /// row measure, 3 for `sprintf`).
    const GATE3: u32 = DATA + 0x5004;
    const ROW_N: u32 = DATA + 0x5700;
    const ROW_LOG: u32 = DATA + 0x5710;
    /// Fake callees the callback item and the action item's page slot call.
    const CB_FN: u32 = FAKE + 0xa0;
    const CMD_FN: u32 = FAKE + 0xb0;

    /// Record one call in RAM; returns its index.
    fn log3(c: &mut Cpu, tag: u32, regs: [u32; 5]) -> u32 {
        let n = c.bus.read32(ROW_N);
        let at = ROW_LOG + 0x20 * (n % 16);
        c.bus.write32(at, tag);
        for (i, v) in regs.iter().enumerate() {
            c.bus.write32(at + 4 + 4 * i as u32, *v);
        }
        c.bus.write32(ROW_N, n + 1);
        n
    }

    /// A logged register: an address inside the stack window is one token (the two sides lend
    /// their buffers at different addresses).
    fn logged(v: u64) -> u32 {
        crate::difftest::vectors::value_or_stack(v, &(TEST_SP - 0x4000..TEST_SP)) as u32
    }

    fn regs5(c: &Cpu) -> [u32; 5] {
        [A0, A1, A2, A3, T0].map(|r| logged(c.g[r][0]))
    }

    /// `MenuSysItem_DrawRow`: records its five arguments, answers a number of its call index.
    fn fake_row3(c: &mut Cpu) {
        if c.bus.read32(GATE3) != MAGIC {
            return fall_back(c);
        }
        let r = regs5(c);
        let n = log3(c, 1, r);
        answer(c, 0xd000 + n);
    }

    /// `MenuSysItem_MeasureRow`: records its five arguments, answers a number of its call index.
    fn fake_mrow3(c: &mut Cpu) {
        if c.bus.read32(GATE3) != MAGIC {
            return fall_back(c);
        }
        let r = regs5(c);
        let n = log3(c, 2, r);
        answer(c, 0xe000 + n);
    }

    /// `sprintf`: records the format and the value (not the buffer: a stack address), writes the
    /// value into the buffer.
    fn fake_spf3(c: &mut Cpu) {
        if c.bus.read32(GATE3) != MAGIC {
            return fall_back(c);
        }
        let (buf, f, v) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        // `a3` is a stale register in the old body (`sprintf` takes two arguments here).
        log3(c, 3, [f, v, 0, 0, 0]);
        c.bus.write32(buf, v);
        answer(c, 0x11);
    }

    /// [`arm2`] and the recorders of this list (hooked after it, so they run first).
    fn arm3(c: &mut Cpu) {
        arm2(c);
        let slots: [(u32, fn(&mut Cpu)); 3] = [
            (0x002c_a988, fake_row3),
            (0x002c_a4c8, fake_mrow3),
            (0x0041_7828, fake_spf3),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE3, MAGIC);
        c.bus.write32(ROW_N, 0);
    }

    /// An item at `ITEM` with random words, the output rectangle with random words, [`arm3`].
    fn row_world(c: &mut Cpu, r: &mut Rng) {
        arm3(c);
        fill(c, r, ITEM, 16);
        fill(c, r, OUT, 4);
    }

    /// A word that is zero now and then.
    fn maybe0(r: &mut Rng) -> u32 {
        let x = r.next_u32();
        pick(r, &[0, x, x])
    }

    /// The measure wrappers: the item's word at `+0x14` (zero or not) goes into the row measure's
    /// argument (and the table or the zero), the result is `out`.
    macro_rules! measure_case {
        ($gen:expr, $adapter:expr, $entry:expr) => {{
            store_v0!(typed, $adapter);
            run(typed, $entry, SEEDS, &|c, r, _| {
                row_world(c, r);
                let w = maybe0(r);
                put32(c, ITEM + IT_F14, w);
                args(c, &[OUT, ITEM]);
            });
        }};
    }

    #[test]
    fn back_item_measure_boundary() {
        measure_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_back_item_measure,
            0x002c_cea8
        );
    }

    #[test]
    fn label_item_measure_boundary() {
        measure_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_label_item_measure,
            0x002c_d2f0
        );
    }

    #[test]
    fn callback_item_measure_boundary() {
        measure_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_callback_item_measure,
            0x002c_d240
        );
    }

    #[test]
    fn int8_item_measure_boundary() {
        measure_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_int8_item_measure,
            0x002c_d7b8
        );
    }

    #[test]
    fn int_item_measure_boundary() {
        measure_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_int_item_measure,
            0x002c_dbf0
        );
    }

    #[test]
    fn float_item_measure_boundary() {
        measure_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_float_item_measure,
            0x002c_dfa0
        );
    }

    /// An icon (`+0x18`) set and clear, the text zero and not.
    #[test]
    fn action_item_measure_boundary() {
        store_v0!(t, a_action_item_measure);
        run(t, 0x002c_d090, SEEDS, &|c, r, _| {
            row_world(c, r);
            let (text, icon) = (maybe0(r), maybe0(r));
            put32(c, ITEM + IT_F14, text);
            put32(c, ITEM + IT_F18, icon);
            args(c, &[OUT, ITEM]);
        });
    }

    /// An icon set and clear: the row's last argument is the icon or zero.
    #[test]
    fn action_item_draw_boundary() {
        store_v0!(t, a_action_item_draw);
        run(t, 0x002c_d0e8, SEEDS, &|c, r, _| {
            row_world(c, r);
            let (text, icon, ctx) = (maybe0(r), maybe0(r), r.next_u32());
            put32(c, ITEM + IT_F14, text);
            put32(c, ITEM + IT_F18, icon);
            args(c, &[ITEM, ctx]);
        });
    }

    /// The text is the byte `*(+0x18)` (positive, negative, zero, with the other bytes of the
    /// word random).
    #[test]
    fn int8_item_draw_boundary() {
        store_v0!(t, a_int8_item_draw);
        run(t, 0x002c_d7f0, SEEDS, &|c, r, _| {
            row_world(c, r);
            let w = r.next_u32();
            put32(c, BOOLP, w);
            put32(c, ITEM + IT_F18, BOOLP + r.next_u32() % 4);
            let ctx = r.next_u32();
            args(c, &[ITEM, ctx]);
        });
    }

    #[test]
    fn int_item_draw_boundary() {
        store_v0!(t, a_int_item_draw);
        run(t, 0x002c_dc28, SEEDS, &|c, r, _| {
            row_world(c, r);
            let w = pick(r, &[0, 1, 0xffff_ffff, 0x8000_0000, 12345]);
            let w = if r.next_u32() % 2 == 0 {
                w
            } else {
                r.next_u32()
            };
            put32(c, BOOLP, w);
            put32(c, ITEM + IT_F18, BOOLP);
            let ctx = r.next_u32();
            args(c, &[ITEM, ctx]);
        });
    }

    /// The rectangle (0, 0, 0, height) for integers of both signs, zero and large ones that round.
    #[test]
    fn spacer_item_measure_boundary() {
        store_v0!(t, a_spacer_item_measure);
        run(t, 0x002c_d3a0, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 16);
            fill(c, r, OUT, 4);
            let v = pick(
                r,
                &[
                    0,
                    1,
                    7,
                    0xffff_ffff,
                    0x7fff_ffff,
                    0x8000_0000,
                    0x0123_4567,
                    0xfedc_ba98,
                ],
            );
            let v = if r.next_u32() % 3 == 0 {
                r.next_u32()
            } else {
                v
            };
            put32(c, ITEM + IT_F14, v);
            args(c, &[OUT, ITEM]);
        });
    }

    /// The constructors: the base item's constructor runs for real (same call, same arguments),
    /// the fields and the vtable.
    #[test]
    fn action_item_ctor_boundary() {
        store_v0!(t, a_action_item_ctor);
        run(t, 0x002c_cf08, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, ITEM, 16);
            args(c, &[ITEM]);
        });
    }

    #[test]
    fn action_item_ctor_3_boundary() {
        store_v0!(t, a_action_item_ctor_3);
        run(t, 0x002c_cf98, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, ITEM, 16);
            let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[ITEM, a1, a2, a3]);
        });
    }

    #[test]
    fn int_item_ctor_3_boundary() {
        store_v0!(t, a_int_item_ctor_3);
        run(t, 0x002c_d8f8, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, ITEM, 16);
            let (a1, a2, a3, t0, t1) = (
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
            );
            args(c, &[ITEM, a1, a2, a3, t0, t1]);
        });
    }

    /// The float arguments (`f12`, `f13`) go on to the base constructor and into the item.
    #[test]
    fn float_item_ctor_2_boundary() {
        store_v0!(t, a_float_item_ctor_2);
        run(t, 0x002c_dce8, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, ITEM, 16);
            let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[ITEM, a1, a2, a3]);
            c.f[12] = rf(r);
            c.f[13] = rf(r);
        });
    }

    /// The reset values: the cell `*(+0x18)` (a word of `BOOLP`, the other bytes random) gets the
    /// minimum when it is positive, else zero.
    fn reset_case(t: fn(&mut Cpu), entry: u32, mins: &'static [u32], float: bool) {
        run(t, entry, SEEDS * 2, &|c, r, _| {
            fill(c, r, ITEM, 16);
            let w = r.next_u32();
            put32(c, BOOLP, w);
            let min = if float {
                rf(r)
            } else if r.next_u32() % 4 == 0 {
                r.next_u32()
            } else {
                pick(r, mins)
            };
            put32(c, ITEM + IT_F1C, min);
            put32(c, ITEM + IT_F18, BOOLP);
            args(c, &[ITEM]);
        });
    }

    /// Positive, zero and negative bytes (the low byte of the word; bit 7 set is negative).
    #[test]
    fn int8_item_reset_value_boundary() {
        reset_case(
            a_int8_item_reset_value,
            0x002c_d578,
            &[0, 1, 5, 0x7f, 0x80, 0xff, 0x100, 0xffff_ff00],
            false,
        );
    }

    #[test]
    fn int_item_reset_value_boundary() {
        reset_case(
            a_int_item_reset_value,
            0x002c_d9b8,
            &[0, 1, 5, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff],
            false,
        );
    }

    /// Floats above zero, zero, negative, denormal and arbitrary bits.
    #[test]
    fn float_item_reset_value_boundary() {
        reset_case(a_float_item_reset_value, 0x002c_df78, &[], true);
    }

    /// The command item: Enter (the base handled nothing, the item unlocked) calls the page's
    /// slot 3 with the item, its argument and the owner (result passed on); the other keys and
    /// locked items return the base's result.
    #[test]
    fn action_item_handle_input_boundary() {
        store_v0!(t, a_action_item_handle_input);
        run(t, 0x002c_d008, SEEDS * 2, &|c, r, _| {
            world2(c, r, 1);
            key_code(c, r);
            let it = item_of(r);
            let a = r.next_u32();
            put32(c, it + IT_F1C, a);
            let d = pick(r, &[0, 4, 8, 0xfff8]) as u16;
            put_slot(c, PVT, PVT_COMMAND, d, CMD_FN);
            args(c, &[it]);
        });
    }

    /// The callback item: Enter calls the function at `+0x18` (a fake), the result is the base's.
    #[test]
    fn callback_item_handle_input_boundary() {
        store_v0!(t, a_callback_item_handle_input);
        run(t, 0x002c_d1d0, SEEDS * 2, &|c, r, _| {
            world2(c, r, 1);
            key_code(c, r);
            let it = item_of(r);
            put32(c, it + IT_F18, CB_FN);
            args(c, &[it]);
        });
    }

    // --- List `list-n6-util-menu-4`. -----------------------------------------------------------

    /// The gate of this list's fakes, the call counter, the `sprintf` mode (0: one double, else
    /// three), the answer of `hasObjScript3`, and the call log: per call a tag, `a0`..`a3`, `t0`
    /// (the registers the callee really takes, the rest zero), `f12`, `f13` (8 bytes each).
    const GATE4: u32 = DATA + 0x500c;
    const LOG4_N: u32 = DATA + 0x5a00;
    const SPF_MODE: u32 = DATA + 0x5a04;
    const HAS_ANS: u32 = DATA + 0x5a08;
    const LOG4: u32 = DATA + 0x5a10;
    /// The world, its rider record and list; a name; a vector; a point item.
    const WORLD: u32 = DATA + 0x6200;
    const WORLD2: u32 = DATA + 0x6240;
    const ARR: u32 = DATA + 0x6400;
    const NAMEP: u32 = DATA + 0x6600;
    const VEC: u32 = DATA + 0x6700;
    const P2: u32 = DATA + 0x6800;
    /// Item and page slot targets (no code there: the oracle logs the call).
    const DRAW_FN: u32 = FAKE + 0xd0;
    const ACTION_FN: u32 = FAKE + 0xe0;
    const V08_FN: u32 = FAKE + 0xf0;

    /// Record one call; returns its index.
    fn log4(c: &mut Cpu, tag: u32, v: [u64; 8]) -> u32 {
        let n = c.bus.read32(LOG4_N);
        let at = LOG4 + 0x50 * (n % 16);
        c.bus.write64(at, tag as u64);
        for (i, x) in v.iter().enumerate() {
            c.bus.write64(at + 8 + 8 * i as u32, *x);
        }
        c.bus.write32(LOG4_N, n + 1);
        n
    }

    /// Record a call with the first `nargs` of `a0`..`a3`, `t0` (low words) and `f12`, `f13`.
    fn log_regs(c: &mut Cpu, tag: u32, nargs: usize) -> u32 {
        let regs = [A0, A1, A2, A3, T0];
        let mut v = [0u64; 8];
        for (i, r) in regs.iter().enumerate().take(nargs) {
            v[i] = logged(c.g[*r][0]) as u64;
        }
        v[5] = c.f[12] as u64;
        v[6] = c.f[13] as u64;
        log4(c, tag, v)
    }

    /// An ordinary float from a hash.
    fn fl(h: u64) -> u32 {
        const F: [f32; 8] = [0.0, 1.0, 12.5, 40.0, 100.0, -3.0, 0.001, 250.0];
        F[((h >> 40) % 8) as usize].to_bits()
    }

    macro_rules! gated4 {
        ($name:ident, $gen:path, $c:ident => $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE4) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    // `MenuSys_FormatFloat`: records `f12`, writes a text pointer (of the call index and `f12`)
    // into the string object, answers it.
    gated4!(fake_fmt4, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let buf = c.g[A0][0] as u32;
        let f12 = c.f[12] as u64;
        let n = log_regs(c, 1, 0);
        let h = fakes::mix((n as u64) << 32 ^ f12) as u32;
        c.bus.write32(buf, 0x0090_0000 + (h & 0xfff0));
        answer(c, buf);
    });

    // `MenuSysItem_DrawRow`: records its five arguments, answers a number of its call index.
    gated4!(fake_row4, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 2, 5);
        answer(c, 0xd000 + n);
    });

    // `MenuSysItem_MeasureRow`: records its five arguments, writes a rectangle (of the call
    // index) at `a0`, answers `a0`.
    gated4!(fake_mrow4, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let out = c.g[A0][0] as u32;
        let n = log_regs(c, 3, 5);
        let h = fakes::mix((n as u64) << 32 ^ 0x4d52);
        for k in 0..4u32 {
            let hk = fakes::mix(h ^ k as u64);
            let v = if hk % 9 == 0 { (hk >> 8) as u32 } else { fl(hk) };
            c.bus.write32(out + 4 * k, v);
        }
        answer(c, out);
    });

    // `sprintf`: records the format and the 64-bit values (not the buffer: a stack address),
    // writes the first value into the buffer.
    gated4!(fake_spf4, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let nd = if c.bus.read32(SPF_MODE) == 0 { 2 } else { 4 };
        let buf = c.g[A0][0] as u32;
        let regs = [A1, A2, A3, T0];
        let mut v = [0u64; 8];
        for i in 0..nd {
            v[i] = c.g[regs[i]][0];
        }
        v[5] = c.f[12] as u64;
        v[6] = c.f[13] as u64;
        log4(c, 4, v);
        let w = c.g[A2][0] as u32;
        c.bus.write32(buf, w);
        answer(c, 0x11);
    });

    // `__extendsfdf2`: records `f12`, answers a 64-bit "double" of the call index and `f12`.
    gated4!(fake_ext4, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let f12 = c.f[12] as u64;
        let n = log_regs(c, 5, 0);
        let v = fakes::mix((n as u64) << 32 ^ f12 ^ 0xe7e7) | 0x4000_0000_0000_0000;
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });

    // `cBXString::~cBXString`: records its two arguments.
    gated4!(fake_dtor4, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 6, 2);
        answer(c, 0x2200 + n);
    });

    // `Font_MeasureText`: records its arguments (`f12`, `f13` too), answers a width in `f0` (of the
    // call index and the arguments).
    gated4!(fake_font4, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let (a1, f12, f13) = (c.g[A1][0], c.f[12] as u64, c.f[13] as u64);
        let n = log_regs(c, 7, 4);
        c.f[0] = fl(fakes::mix((n as u64) << 32 ^ a1 ^ f12.rotate_left(7) ^ f13.rotate_left(19)));
        answer(c, 0x55);
    });

    // `WScriptMan_OnObjectTrigger`.
    gated4!(fake_w060, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 8, 4);
        answer(c, 0x4000 + (fakes::mix(n as u64) as u32 & 0xff0));
    });

    // `WScriptMan_HasObjScript3`: answers the scripted word, and moves the manager (so a second
    // read of the global shows).
    gated4!(fake_w2e8, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let man = c.g[A0][0] as u32;
        log_regs(c, 9, 2);
        c.bus.write32(GAME_GP + GP_WSCRIPT_MAN, man ^ 0x40);
        let v = c.bus.read32(HAS_ANS);
        answer(c, v);
    });

    // `WScriptMan_RunObjScript3`.
    gated4!(fake_w548, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 10, 2);
        answer(c, 0x5000 + n);
    });

    // `WScriptMan_RunObjScript5`.
    gated4!(fake_w688, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 11, 2);
        answer(c, 0x6000 + n);
    });

    /// [`arm3`] and the fakes of this list (hooked after it, so they run first).
    fn arm4(c: &mut Cpu) {
        arm3(c);
        let slots: [(u32, fn(&mut Cpu)); 11] = [
            (0x002c_dfd8, fake_fmt4),
            (0x002c_a988, fake_row4),
            (0x002c_a4c8, fake_mrow4),
            (0x0041_7828, fake_spf4),
            (0x0041_3af8, fake_ext4),
            (0x0031_8260, fake_dtor4),
            (0x0039_1fb0, fake_font4),
            (0x0030_a060, fake_w060),
            (0x0030_a2e8, fake_w2e8),
            (0x0030_a548, fake_w548),
            (0x0030_a688, fake_w688),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE4, MAGIC);
        c.bus.write32(LOG4_N, 0);
    }

    /// The float item: a random float behind `+0x18` (ordinary, zero, negative, arbitrary bits),
    /// random scale and bias, text zero or not. Reaches the one path of the function.
    #[test]
    fn float_item_draw_boundary() {
        run(a_float_item_draw, 0x002c_e100, SEEDS, &|c, r, _| {
            arm4(c);
            fill(c, r, ITEM, 16);
            let (v, s, b) = (rf(r), rf(r), rf(r));
            put32(c, BOOLP, v);
            put32(c, ITEM + IT_F18, BOOLP);
            put32(c, ITEM + IT_F24, s);
            put32(c, ITEM + IT_F28, b);
            let (text, ctx) = (maybe0(r), r.next_u32());
            put32(c, ITEM + IT_F14, text);
            args(c, &[ITEM, ctx]);
        });
    }

    #[test]
    fn float_range_item_measure_boundary() {
        measure_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_float_range_item_measure,
            0x002c_e368
        );
    }

    /// The degrees factor and the value of every kind; the double (64 bits) goes to `sprintf`.
    #[test]
    fn float_range_item_draw_boundary() {
        store_v0!(t, a_float_range_item_draw);
        run(t, 0x002c_e3a0, SEEDS, &|c, r, _| {
            arm4(c);
            put32(c, SPF_MODE, 0);
            fill(c, r, ITEM, 16);
            let (v, s) = (rf(r), rf(r));
            put32(c, BOOLP, v);
            put32(c, GAME_GP - GP_DEGREES, s);
            put32(c, ITEM + IT_F18, BOOLP);
            let (text, ctx) = (maybe0(r), r.next_u32());
            put32(c, ITEM + IT_F14, text);
            args(c, &[ITEM, ctx]);
        });
    }

    /// The base constructor and `strncpy` run for real: names of every length (the terminator
    /// of the copy at `+0x27` is written whatever the name).
    #[test]
    fn text_edit_item_ctor_boundary() {
        store_v0!(t, a_text_edit_item_ctor);
        run(t, 0x002c_e418, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, ITEM, 16);
            for k in 0..4 {
                let w = pick(r, &[0x6162_6364, 0x0000_0065, 0, 0x6600_6768, 0x4142_4300]);
                put32(c, NAMEP + 4 * k, w);
            }
            let a1 = r.next_u32();
            args(c, &[ITEM, a1, NAMEP]);
        });
    }

    #[test]
    fn color_channel_item_ctor_boundary() {
        store_v0!(t, a_color_channel_item_ctor);
        run(t, 0x002c_ed20, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, ITEM, 16);
            let (a1, a2) = (r.next_u32(), r.next_u32());
            args(c, &[ITEM, a1, a2]);
        });
    }

    #[test]
    fn color_swatch_item_ctor_boundary() {
        store_v0!(t, a_color_swatch_item_ctor);
        run(t, 0x002c_ff28, SEEDS, &|c, r, _| {
            arm3(c);
            fill(c, r, ITEM, 16);
            let (a1, a2) = (r.next_u32(), r.next_u32());
            args(c, &[ITEM, a1, a2]);
        });
    }

    /// The group's own menu (1..4 of the world's items, any selection, the real focus checks run):
    /// its focused item's slot 8 (delta zero, positive and negative) is called, its result returned.
    #[test]
    fn group_item_v08_boundary() {
        store_v0!(t, a_group_item_v08);
        run(t, 0x002c_f8d8, SEEDS, &|c, r, _| {
            world(c, r);
            arm4(c);
            fill(c, r, GROUP, 0x180);
            let n = 1 + r.next_u32() % 4;
            let sel = r.next_u32() % n;
            put32(c, GROUP + GR_MENU + PG_COUNT, n);
            put32(c, GROUP + GR_MENU + PG_SELECTED, sel);
            for i in 0..n {
                let it = item_of(r);
                put32(c, GROUP + GR_ITEMS + 4 * i, it);
            }
            let d = pick(r, &[0, 4, 0xfff8]) as u16;
            put_slot(c, IVT, IVT_V08, d, V08_FN);
            args(c, &[GROUP]);
        });
    }

    /// The owning page's slot 4 (delta zero, positive, negative) called with the group.
    #[test]
    fn group_item_v10_boundary() {
        store_v0!(t, a_group_item_v10);
        run(t, 0x002c_fb28, SEEDS, &|c, r, _| {
            world(c, r);
            arm4(c);
            fill(c, r, GROUP, 0x180);
            put32(c, GROUP + GR_OWNER, PAGE);
            let d = pick(r, &[0, 4, 0xfff8]) as u16;
            put_slot(c, PVT, PVT_ACTION, d, ACTION_FN);
            args(c, &[GROUP]);
        });
    }

    /// A group of 0..4 items (and a negative count) of the world, visible or hidden; the group
    /// is the page's focus item or not; the shown item is one of the rows or none; random
    /// rectangles (the heights the draw leaves are read back) and random float rectangle to draw
    /// in. Every branch of the function.
    #[test]
    fn group_item_draw_boundary() {
        run(a_group_item_draw, 0x002c_fd28, SEEDS * 2, &|c, r, _| {
            world(c, r);
            arm4(c);
            fill(c, r, GROUP, 0x180);
            for k in 0..16 {
                let v = rf(r);
                put32(c, GROUP + GR_RECTS + 4 * k, v);
            }
            for k in 0..4 {
                let v = rf(r);
                put32(c, OUT + 4 * k, v);
            }
            let d = pick(r, &[0, 4, 0xfff8]) as u16;
            put_slot(c, IVT, IVT_DRAW, d, DRAW_FN);
            let sel = rd(c, PAGE + PG_SELECTED);
            if r.next_u32() % 2 == 0 {
                put32(c, PAGE + PG_ITEMS + 4 * sel, GROUP);
                put32(c, GROUP + IT_FLAGS, FLAG_ACTIVE);
                put32(c, GROUP + IT_VTABLE, IVT);
            }
            put32(c, GROUP + GR_OWNER, PAGE);
            let n = pick(r, &[0, 1, 2, 3, 4, 3, 0xffff_ffff]);
            put32(c, GROUP + GR_COUNT, n);
            let mut its = Vec::new();
            for i in 0..n.min(4) {
                let it = item_of(r);
                put32(c, GROUP + GR_ITEMS + 4 * i, it);
                its.push(it);
            }
            its.push(0);
            let shown = its[r.next_u32() as usize % its.len()];
            put32(c, GROUP + GR_CURRENT, shown);
            args(c, &[GROUP, OUT]);
        });
    }

    /// Mode 0 (first), 1 (last) and others (no selection); the group's own menu of 1..4 items.
    #[test]
    fn group_item_on_focus_boundary() {
        run(a_group_item_on_focus, 0x002c_fe78, SEEDS, &|c, r, _| {
            world(c, r);
            arm4(c);
            fill(c, r, GROUP, 0x180);
            put32(c, GROUP + GR_OWNER, PAGE);
            let n = 1 + r.next_u32() % 4;
            let sel = r.next_u32() % n;
            put32(c, GROUP + GR_MENU + PG_COUNT, n);
            put32(c, GROUP + GR_MENU + PG_SELECTED, sel);
            for i in 0..n {
                let it = item_of(r);
                put32(c, GROUP + GR_ITEMS + 4 * i, it);
            }
            let mode = pick(r, &[0, 1, 2, 5, 0xffff_ffff]);
            args(c, &[GROUP, mode]);
        });
    }

    /// The row measure's rectangle (random floats) with the width grown and the height raised.
    #[test]
    fn color_swatch_item_measure_boundary() {
        store_v0!(t, a_color_swatch_item_measure);
        run(t, 0x002c_ff88, SEEDS, &|c, r, _| {
            arm4(c);
            fill(c, r, ITEM, 16);
            fill(c, r, OUT, 4);
            let icon = maybe0(r);
            put32(c, ITEM + IT_F18, icon);
            args(c, &[OUT, ITEM]);
        });
    }

    /// A vector of random floats: three soft doubles (64 bits) go to `sprintf`.
    fn vector_label_fix(c: &mut Cpu, r: &mut Rng) {
        arm4(c);
        put32(c, SPF_MODE, 1);
        fill(c, r, ITEM, 16);
        fill(c, r, OUT, 4);
        for k in 0..3 {
            let v = rf(r);
            put32(c, VEC + 4 * k, v);
        }
        put32(c, ITEM + IT_F14, VEC);
        let text = maybe0(r);
        put32(c, ITEM + IT_F18, text);
    }

    #[test]
    fn vector_label_item_measure_boundary() {
        store_v0!(t, a_vector_label_item_measure);
        run(t, 0x002d_0450, SEEDS, &|c, r, _| {
            vector_label_fix(c, r);
            args(c, &[OUT, ITEM]);
        });
    }

    #[test]
    fn vector_label_item_draw_boundary() {
        store_v0!(t, a_vector_label_item_draw);
        run(t, 0x002d_0500, SEEDS, &|c, r, _| {
            vector_label_fix(c, r);
            let ctx = r.next_u32();
            args(c, &[ITEM, ctx]);
        });
    }

    /// The base `onFocus` call and the edit state cleared.
    #[test]
    fn point2d_item_on_focus_boundary() {
        run(a_point2d_item_on_focus, 0x002d_08e0, SEEDS, &|c, r, _| {
            arm4(c);
            fill(c, r, ITEM, 17);
            let mode = r.next_u32();
            args(c, &[ITEM, mode]);
        });
    }

    /// The point item (the page's focus item or not, edit state positive, zero, negative), the
    /// font's integer line height and scale (both height branches: twice a line plus 6 below and
    /// above 80), the widths the fake font answers (both orders).
    #[test]
    fn point2d_item_measure_boundary() {
        store_v0!(t, a_point2d_item_measure);
        run(t, 0x002d_0d48, SEEDS * 2, &|c, r, _| {
            world(c, r);
            arm4(c);
            put32(c, SYS + SY_FONT, FONT);
            for k in 0..16 {
                let v = rf(r);
                put32(c, FONT + 4 * k, v);
            }
            let line = pick(r, &[0, 10, 20, 30, 50, 100, 0xffff_fffd]);
            put32(c, FONT + FONT_LINE, line);
            fill(c, r, P2, 0x20);
            fill(c, r, OUT, 4);
            put32(c, P2 + IT_OWNER, PAGE);
            let edit = pick(r, &[0, 1, 3, 0xffff_ffff, 0x8000_0000]);
            put32(c, P2 + P2_EDIT, edit);
            put32(c, P2 + IT_FLAGS, FLAG_ACTIVE);
            put32(c, P2 + IT_VTABLE, IVT);
            if r.next_u32() % 2 == 0 {
                let sel = rd(c, PAGE + PG_SELECTED);
                put32(c, PAGE + PG_ITEMS + 4 * sel, P2);
            }
            args(c, &[OUT, P2]);
        });
    }

    /// The manager global (random) and the three words go on.
    #[test]
    fn wscript_man_obj_trigger_hook_boundary() {
        store_v0!(t, a_wscript_man_obj_trigger_hook);
        run(t, 0x002d_19b8, SEEDS, &|c, r, _| {
            arm4(c);
            let man = r.next_u32();
            put32(c, GAME_GP + GP_WSCRIPT_MAN, man);
            let (a, b, d) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[a, b, d]);
        });
    }

    /// No script (0), a script (1 and another non-zero answer): the second call sees the manager
    /// the first call left in the global.
    #[test]
    fn wscript_man_try_run_obj_script3_boundary() {
        store_v0!(t, a_wscript_man_try_run_obj_script3);
        run(t, 0x002d_1a30, SEEDS, &|c, r, _| {
            arm4(c);
            let man = r.next_u32();
            put32(c, GAME_GP + GP_WSCRIPT_MAN, man);
            let ans = pick(r, &[0, 1, 5]);
            put32(c, HAS_ANS, ans);
            let obj = r.next_u32();
            args(c, &[obj]);
        });
    }

    #[test]
    fn wscript_man_run_obj_script5_hook_boundary() {
        store_v0!(t, a_wscript_man_run_obj_script5_hook);
        run(t, 0x002d_1ac8, SEEDS, &|c, r, _| {
            arm4(c);
            let man = r.next_u32();
            put32(c, GAME_GP + GP_WSCRIPT_MAN, man);
            let obj = r.next_u32();
            args(c, &[obj]);
        });
    }

    /// The world, its rider record, the list (random words, some empty slots).
    fn world_fix(c: &mut Cpu, r: &mut Rng) {
        put32(c, GAME_GP - GP_WORLD, WORLD);
        put32(c, WORLD + WD_RIDERS, WORLD2);
        put32(c, WORLD2 + RD_LIST, ARR);
        fill(c, r, ARR, 0x40);
        for k in 0..20 {
            if r.next_u32() % 3 == 0 {
                put32(c, ARR + LS_SLOTS + 4 * k, 0);
            }
        }
    }

    #[test]
    fn world_get_rider_count_boundary() {
        store_v0!(t, a_world_get_rider_count);
        run(t, 0x002d_1af0, SEEDS, &|c, r, _| {
            world_fix(c, r);
        });
    }

    /// Slots 0..5 (the AI's rider table), full and empty.
    #[test]
    fn world_get_rider_boundary() {
        store_v0!(t, a_world_get_rider);
        run(t, 0x002d_1b08, SEEDS * 2, &|c, r, _| {
            world_fix(c, r);
            let index = r.next_u32() % 6;
            args(c, &[index]);
        });
    }

    // --- List `list-n6-util-menu-5`. -----------------------------------------------------------

    /// The gate of this list's fakes; the scripted answers (the kill script, the track peak, the
    /// page's selected item).
    const GATE5: u32 = DATA + 0x5010;
    const ANS5: u32 = DATA + 0x5014;
    const PEAK5: u32 = DATA + 0x5018;
    const SEL5: u32 = DATA + 0x501c;
    /// The menu font, the colour words, a module object and its vtable(s), the riders.
    const FONT5: u32 = DATA + 0x7000;
    const COLOR5: u32 = DATA + 0x7100;
    const OBJ5: u32 = DATA + 0x7200;
    const VT5: u32 = DATA + 0x7300;
    const RIDERS5: u32 = DATA + 0x18000;

    macro_rules! gated5 {
        ($name:ident, $gen:path, $c:ident => $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE5) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    /// The menu-system queries the item wrappers forward to: record `a0`, answer `v0` and `f0`
    /// from the call index and `a0`.
    macro_rules! axis_fake {
        ($name:ident, $tag:expr, $gen:path) => {
            gated5!($name, $gen, c => {
                let a0 = c.g[A0][0];
                let n = log_regs(c, $tag, 1);
                c.f[0] = fl(fakes::mix((n as u64) << 32 ^ a0 ^ $tag as u64));
                answer(c, 0x3000 + $tag * 0x10 + n);
            });
        };
    }

    gated5!(fake_inst5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 20, 0);
        answer(c, 0x00a0_1000 + 0x10 * (n & 0xff));
    });
    gated5!(fake_iface5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 21, 2);
        answer(c, 0x00a0_2000 + 0x10 * (n & 0xff));
    });
    gated5!(fake_peak5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log_regs(c, 22, 1);
        let v = c.bus.read32(PEAK5);
        answer(c, v);
    });
    // `WScriptMan_HasKillScript`: answers the scripted word and moves the manager (so a second
    // read of the global shows).
    gated5!(fake_has_kill5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let man = c.g[A0][0] as u32;
        log_regs(c, 23, 2);
        c.bus.write32(GAME_GP + GP_WSCRIPT_MAN, man ^ 0x40);
        let v = c.bus.read32(ANS5);
        answer(c, v);
    });
    gated5!(fake_run_kill5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 24, 2);
        answer(c, 0x7000 + n);
    });
    gated5!(fake_init5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 25, 2);
        answer(c, 0x7100 + n);
    });
    gated5!(fake_focus5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 26, 2);
        answer(c, 0x7200 + n);
    });
    axis_fake!(
        fake_left5,
        27,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    axis_fake!(
        fake_right5,
        28,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    axis_fake!(fake_up5, 29, ssx3_game_base::difftest::fakes::deleted_body);
    axis_fake!(
        fake_down5,
        30,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    axis_fake!(
        fake_slow5,
        31,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    axis_fake!(
        fake_fine5,
        32,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    // `Font_DrawText`: records the font, the text and the position.
    gated5!(fake_text5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log_regs(c, 33, 2);
        answer(c, 0x4400 + n);
    });
    // `MenuSysItem_DrawRowText`: records its five register arguments, then the style (`t1`) and
    // the four colour words `t2` points at.
    gated5!(fake_drt5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let (t1, t2) = (c.g[T1][0] as u32, c.g[T2][0] as u32);
        let mut v = [0u64; 8];
        v[0] = t1 as u64;
        for k in 0..4u32 {
            v[1 + k as usize] = c.bus.read32(t2 + 4 * k) as u64;
        }
        log_regs(c, 34, 5);
        log4(c, 35, v);
        answer(c, 0x66);
    });
    // `MenuSysPage_GetSelectedItem`: the scripted word.
    gated5!(fake_sel5, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log_regs(c, 36, 1);
        let v = c.bus.read32(SEL5);
        answer(c, v);
    });

    /// [`arm4`] and the fakes of this list (hooked after it, so they run first).
    fn arm5(c: &mut Cpu) {
        arm4(c);
        let slots: [(u32, fn(&mut Cpu)); 16] = [
            (0x0014_dc80, fake_inst5),
            (0x0014_dd58, fake_iface5),
            (0x0014_4c98, fake_peak5),
            (0x0030_a598, fake_has_kill5),
            (0x0030_a5c0, fake_run_kill5),
            (0x0030_a610, fake_init5),
            (0x0010_32c0, fake_focus5),
            (0x002c_c260, fake_left5),
            (0x002c_c280, fake_right5),
            (0x002c_c2a0, fake_up5),
            (0x002c_c2c0, fake_down5),
            (0x002c_c2e0, fake_slow5),
            (0x002c_c318, fake_fine5),
            (0x0039_1cb0, fake_text5),
            (0x002c_a768, fake_drt5),
            (0x002c_bf30, fake_sel5),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE5, MAGIC);
    }

    /// Like [`store_v0`], and `f0` too (the axis queries answer in it).
    macro_rules! store_v0f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
                let f = c.f[0];
                c.bus.write32(RES + 4, f);
            }
        };
    }

    /// The menu world, the list's fakes, and the menu font at `FONT5` (random floats, some zero:
    /// the scale division by zero too; the integer line height among a few values).
    fn font_world(c: &mut Cpu, r: &mut Rng) {
        world(c, r);
        arm5(c);
        put32(c, SYS + SY_FONT, FONT5);
        for k in 0..20 {
            let v = rf(r);
            put32(c, FONT5 + 4 * k, v);
        }
        let line = pick(r, &[0, 10, 16, 30, 0xffff_fff0]);
        put32(c, FONT5 + FONT_LINE, line);
    }

    /// `OnFocus` and `OnBlur` do nothing, `OnAction` answers 0.
    #[test]
    fn item_on_focus_boundary() {
        store_v0!(t, a_item_on_focus);
        run(t, 0x002c_a368, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 8);
            let mode = r.next_u32();
            args(c, &[ITEM, mode]);
        });
    }

    #[test]
    fn item_on_blur_boundary() {
        store_v0!(t, a_item_on_blur);
        run(t, 0x002c_a370, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 8);
            args(c, &[ITEM]);
        });
    }

    #[test]
    fn page_on_action_boundary() {
        store_v0!(t, a_page_on_action);
        run(t, 0x002c_ad48, SEEDS, &|c, r, _| {
            fill(c, r, PAGE, 8);
            let a = r.next_u32();
            args(c, &[PAGE, a]);
        });
    }

    /// The object's slot 7 with a zero, positive and negative `this` adjustment.
    #[test]
    fn mod_obj_call_slot7_boundary() {
        store_v0!(t, a_mod_obj_call_slot7);
        run(t, 0x002d_1b30, SEEDS, &|c, r, _| {
            put32(c, OBJ5, VT5);
            let delta = pick(r, &[0, 8, 0xfffc, 0x40, 0x7ffc, 0x8000]);
            put_slot(c, VT5, 7, delta as u16, FAKE + 0x110);
            args(c, &[OBJ5]);
        });
    }

    /// Four riders (their objects and vtables), any of the four slots, a zero, positive and
    /// negative adjustment. (An empty slot, which the old body does not check either, calls
    /// through the words at address `0x6c0`: not tested.)
    #[test]
    fn world_get_rider_position_boundary() {
        store_v0!(t, a_world_get_rider_position);
        run(t, 0x002d_1b58, SEEDS, &|c, r, _| {
            world_fix(c, r);
            for k in 0..4u32 {
                let rider = RIDERS5 + k * 0x800;
                put32(c, ARR + LS_SLOTS + 4 * k, rider);
                put32(c, rider + RIDER_OFFSET, VT5 + k * 0x100);
                let delta = pick(r, &[0, 8, 0xfffc, 0x40]);
                put_slot(c, VT5 + k * 0x100, 5, delta as u16, FAKE + 0x120 + k * 0x10);
            }
            let index = r.next_u32() % 4;
            args(c, &[index]);
        });
    }

    #[test]
    fn world_get_ai_frame_count_boundary() {
        store_v0!(t, a_world_get_ai_frame_count);
        run(t, 0x002d_1c98, SEEDS, &|c, r, _| {
            world_fix(c, r);
        });
    }

    #[test]
    fn world_get_flag_manager_boundary() {
        store_v0!(t, a_world_get_flag_manager);
        run(t, 0x002d_1cb0, SEEDS, &|c, r, _| {
            world_fix(c, r);
            let m = r.next_u32();
            put32(c, WORLD2 + WD_FLAG_MANAGER, m);
        });
    }

    /// The peak from the fake interface: ordinary, zero, `-1` (the sum wraps to 0), the largest
    /// positive, random.
    #[test]
    fn world_get_peak_number_boundary() {
        store_v0!(t, a_world_get_peak_number);
        run(t, 0x002d_1ba0, SEEDS, &|c, r, _| {
            arm5(c);
            let x = r.next_u32();
            let peak = pick(r, &[0, 1, 4, 0xffff_ffff, 0x7fff_ffff, x]);
            put32(c, PEAK5, peak);
        });
    }

    /// No kill script (0), a script (1 and another non-zero answer): the second call sees the
    /// manager the first call left in the global.
    #[test]
    fn wscript_man_try_run_kill_script_boundary() {
        store_v0!(t, a_wscript_man_try_run_kill_script);
        run(t, 0x002d_19e8, SEEDS, &|c, r, _| {
            arm5(c);
            let man = r.next_u32();
            put32(c, GAME_GP + GP_WSCRIPT_MAN, man);
            let ans = pick(r, &[0, 1, 5]);
            put32(c, ANS5, ans);
            let id = r.next_u32();
            args(c, &[id]);
        });
    }

    #[test]
    fn world_add_focus_object_boundary() {
        store_v0!(t, a_world_add_focus_object);
        run(t, 0x002d_1bf0, SEEDS, &|c, r, _| {
            arm5(c);
            world_fix(c, r);
            let obj = r.next_u32();
            args(c, &[obj]);
        });
    }

    #[test]
    fn wscriptman_run_obj_script0_hook_boundary() {
        store_v0!(t, a_wscriptman_run_obj_script0_hook);
        run(t, 0x002d_1a78, SEEDS, &|c, r, _| {
            arm5(c);
            let man = r.next_u32();
            put32(c, GAME_GP + GP_WSCRIPT_MAN, man);
            let inst = r.next_u32();
            args(c, &[inst]);
        });
    }

    /// The six menu-system queries behind the item wrappers (any item of the page).
    macro_rules! axis_case {
        ($gen:path, $adapter:expr, $entry:expr) => {{
            store_v0f0!(t, $adapter);
            run(t, $entry, SEEDS, &|c, r, _| {
                world(c, r);
                arm5(c);
                let it = item_of(r);
                args(c, &[it]);
            });
        }};
    }

    #[test]
    fn item_get_left_axis_boundary() {
        axis_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_item_get_left_axis,
            0x002c_a408
        );
    }

    #[test]
    fn item_get_right_axis_boundary() {
        axis_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_item_get_right_axis,
            0x002c_a428
        );
    }

    #[test]
    fn item_get_up_axis_boundary() {
        axis_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_item_get_up_axis,
            0x002c_a448
        );
    }

    #[test]
    fn item_get_down_axis_boundary() {
        axis_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_item_get_down_axis,
            0x002c_a468
        );
    }

    #[test]
    fn item_is_slow_mod_held_boundary() {
        axis_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_item_is_slow_mod_held,
            0x002c_a488
        );
    }

    #[test]
    fn item_is_fine_mod_held_boundary() {
        axis_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_item_is_fine_mod_held,
            0x002c_a4a8
        );
    }

    /// Texts present or not (all eight combinations, the three-text one with either side wider:
    /// the fake font's widths come from a few values), a random font (line height, scales: the
    /// zero division included), the result rectangle at `OUT`.
    #[test]
    fn item_measure_row_boundary() {
        store_v0!(t, a_item_measure_row);
        run(t, 0x002c_a4c8, SEEDS * 4, &|c, r, _| {
            font_world(c, r);
            fill(c, r, OUT, 4);
            let it = item_of(r);
            let (l, m, rt) = (maybe0(r), maybe0(r), maybe0(r));
            args(c, &[OUT, it, l, m, rt]);
        });
    }

    /// The row's rectangle and colour words random (the colour pointer unaligned now and then),
    /// the three texts present or not, a random style; the box method at the page's slot 8.
    #[test]
    fn item_draw_row_text_boundary() {
        run(a_item_draw_row_text, 0x002c_a768, SEEDS * 4, &|c, r, _| {
            font_world(c, r);
            for k in 0..4 {
                let v = rf(r);
                put32(c, RECT + 4 * k, v);
            }
            fill(c, r, COLOR5, 8);
            let off = pick(r, &[0, 0, 0, 1, 2, 3]);
            let it = item_of(r);
            let (l, m, rt) = (maybe0(r), maybe0(r), maybe0(r));
            let style = r.next_u32();
            args(c, &[it, RECT, l, m, rt, style, COLOR5 + off]);
        });
    }

    /// The item the page's selected item (the focused colours) or not; the colour words random.
    #[test]
    fn item_draw_row_boundary() {
        run(a_item_draw_row, 0x002c_a988, SEEDS * 2, &|c, r, _| {
            world(c, r);
            arm5(c);
            fill(c, r, ROW_COLOR_ON, 8);
            let it = item_of(r);
            let sel = pick(r, &[it, it ^ 0x40]);
            put32(c, SEL5, sel);
            let (l, m, rt) = (maybe0(r), maybe0(r), maybe0(r));
            args(c, &[it, RECT, l, m, rt]);
        });
    }

    // --- List `list-n6-util-menu-6`. -----------------------------------------------------------

    /// The gate of this list's fakes, and where the tri-strip fake copies the vertices' words.
    const GATE6: u32 = DATA + 0x5020;
    const VLOG6: u32 = DATA + 0x6c00;
    /// Real functions whose slots carry this list's gated fakes: the items' draw target and the
    /// graphics manager's tri-strip method.
    const ITEM_DRAW6: u32 = 0x002c_a370;
    const STRIP6: u32 = 0x002c_a368;
    /// The vertex words the strip fake copies (per vertex).
    const STRIP_WORDS: [u32; 11] = [0, 4, 8, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x28, 0x2c];

    macro_rules! gated6 {
        ($name:ident, $gen:path, $c:ident => $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE6) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    // The items' draw method: records `this`, the item (`a2`), the distance of `a3` from the
    // rectangle pointer `a1` (they point into the draw's frame) and the rectangle's four words.
    gated6!(fake_item_draw6, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let (a0, a1, a2, a3) = (
            c.g[A0][0] as u32,
            c.g[A1][0] as u32,
            c.g[A2][0] as u32,
            c.g[A3][0] as u32,
        );
        let mut v = [0u64; 8];
        v[0] = a0 as u64;
        v[1] = a2 as u64;
        v[2] = a3.wrapping_sub(a1) as u64;
        for k in 0..4u32 {
            v[3 + k as usize] = c.bus.read32(a1 + 4 * k) as u64;
        }
        let n = log4(c, 40, v);
        answer(c, 0x6100 + n);
    });

    /// The two arrows: record the page and the rectangle's four words.
    macro_rules! arrow_fake6 {
        ($name:ident, $tag:expr, $gen:path) => {
            gated6!($name, $gen, c => {
                let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
                let mut v = [0u64; 8];
                v[0] = a0 as u64;
                for k in 0..4u32 {
                    v[1 + k as usize] = c.bus.read32(a1 + 4 * k) as u64;
                }
                let n = log4(c, $tag, v);
                answer(c, 0x6200 + n);
            });
        };
    }
    arrow_fake6!(
        fake_above6,
        41,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    arrow_fake6!(
        fake_below6,
        42,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    // `MenuSys_BuildQuad`: records the rectangle and the texture window, then the words the box
    // draw puts in the vertices (vertex 0's `+8`, `+0x10`, `+0x14`, `+0x18`, `+0x1c`, vertex 3's
    // `+0x1c`, `+0x10`, `+8`).
    gated6!(fake_quad6, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let (v0, r, t) = (
            c.g[A0][0] as u32,
            c.g[A1][0] as u32,
            c.g[A2][0] as u32,
        );
        let mut v = [0u64; 8];
        for k in 0..4u32 {
            v[k as usize] = c.bus.read32(r + 4 * k) as u64;
            v[4 + k as usize] = c.bus.read32(t + 4 * k) as u64;
        }
        let n = log4(c, 43, v);
        let at: [u32; 8] = [8, 0x10, 0x14, 0x18, 0x1c, 0x90 + 0x1c, 0x90 + 0x10, 0x90 + 8];
        let mut w = [0u64; 8];
        for (i, off) in at.iter().enumerate() {
            w[i] = c.bus.read32(v0 + off) as u64;
        }
        log4(c, 44, w);
        answer(c, 0x6300 + n);
    });

    // The graphics manager's tri-strip method: records the count and copies the vertices' words
    // to `VLOG6` (the words the callers set; `+0xc` is not set by anyone).
    gated6!(fake_strip6, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let (cnt, v) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let mut w = [0u64; 8];
        w[0] = cnt as u64;
        w[1] = c.g[A3][0] as u32 as u64;
        log4(c, 45, w);
        for k in 0..6u32 {
            for (j, off) in STRIP_WORDS.iter().enumerate() {
                let x = c.bus.read32(v + 0x30 * k + off);
                c.bus.write32(VLOG6 + 4 * (11 * k + j as u32), x);
            }
        }
        answer(c, 0x6400);
    });

    // `qsort`: records its four arguments and the sort key global.
    gated6!(fake_qsort6, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let mut v = [0u64; 8];
        for (i, reg) in [A0, A1, A2, A3].iter().enumerate() {
            v[i] = c.g[*reg][0] as u32 as u64;
        }
        v[4] = c.bus.read32(GAME_GP + GP_SORT_KEY) as u64;
        let n = log4(c, 46, v);
        answer(c, 0x6500 + n);
    });

    /// The fakes of this list, hooked in (once per process) and gated on for this machine.
    fn arm6(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 6] = [
            (0x002c_a370, fake_item_draw6),
            (0x002c_b8c8, fake_above6),
            (0x002c_bac8, fake_below6),
            (0x002c_b350, fake_quad6),
            (0x002c_a368, fake_strip6),
            (0x0041_8ef8, fake_qsort6),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE6, MAGIC);
        c.bus.write32(LOG4_N, 0);
    }

    /// A float of a few values for the scripted measures.
    fn pick_f(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// The menu world with one to eight items (visible or not by their flags) measured by the
    /// scripted rectangles (widths and heights of a few sizes: the column fits the screen or does
    /// not), a valid selection, the first shown item at, before or after it, a menu system whose
    /// `+0x64` takes a few values, the graphics manager, the arrow floats, and the items' draw
    /// slot (a real function, faked) with a zero, positive or negative `this` adjustment.
    fn draw_world(c: &mut Cpu, r: &mut Rng) {
        world(c, r);
        graphics(c, r);
        arm6(c);
        let n = 1 + r.next_u32() % 8;
        let sel = r.next_u32() % n;
        put32(c, PAGE + PG_COUNT, n);
        put32(c, PAGE + PG_SELECTED, sel);
        for i in 0..n {
            put32(c, PAGE + PG_ITEMS + 4 * i, ITEM + i * ITEM_SIZE);
        }
        let scroll = pick(r, &[0, 0, sel, sel / 2, n - 1, n, n + 1]);
        put32(c, PAGE + PG_UNK8, scroll);
        let x = r.next_u32() % 300;
        let u = pick(r, &[0, 20, 56, 100, 0xffff_ffd0, 200, x]);
        put32(c, SYS + SY_UNK64, u);
        for k in 0..8u32 {
            let (px, py) = (rf(r), rf(r));
            let w = pick_f(r, &[0.0, 50.0, 120.0, 300.0, 400.0, 620.0, 700.0]);
            let h = pick_f(r, &[0.0, 20.0, 40.0, 60.0, 90.0, 130.0, 200.0, 300.0]);
            for (i, v) in [px, py, w, h].into_iter().enumerate() {
                put32(c, MSR_SCRIPT + 16 * k + 4 * i as u32, v);
            }
        }
        let delta = pick(r, &[0, 8, 0xfffc]);
        put_slot(c, IVT, IVT_DRAW, delta as u16, ITEM_DRAW6);
        for off in [GP_ARROW_ABOVE_X, GP_ARROW_BELOW_X, GP_ARROW_BELOW_Y] {
            let v = rf(r);
            put32(c, GAME_GP - off, v);
        }
    }

    /// The whole draw: a column that fits (centred, the first shown item reset to 0) or does not
    /// (the first shown item moves down until the rows to the selection fit, one step or several,
    /// or stays), rows cut off at the bottom (the cut-off check, the selected row always drawn)
    /// or all drawn, the arrows above (first shown item not 0) and below. Not reached: a first
    /// shown item at or after the count (the old body resets or clamps it first), negative
    /// indices (they read the old frame's garbage), more than 69 items.
    #[test]
    fn page_draw_boundary() {
        run(a_page_draw, 0x002c_ad58, SEEDS * 4, &|c, r, _| {
            draw_world(c, r);
            args(c, &[PAGE]);
        });
    }

    #[test]
    fn page_v04_boundary() {
        store_v0!(t, a_page_v04);
        run(t, 0x002c_ad50, SEEDS, &|c, r, _| {
            fill(c, r, PAGE, 8);
            args(c, &[PAGE]);
        });
    }

    /// Random draw states (the bit field of the word at `+8` at every value: below and above 2),
    /// random rectangle and colour floats (zeros, negatives, huge and arbitrary bits: the
    /// conversion saturates), the nine quads and the vertex words through the quad fake.
    #[test]
    fn page_draw_frame_boundary() {
        run(a_page_draw_frame, 0x002c_b498, SEEDS * 2, &|c, r, _| {
            world(c, r);
            graphics(c, r);
            arm6(c);
            let id = r.next_u32();
            put32(c, SYS + SY_UNK60, id);
            for k in 0..4 {
                let (a, b) = (rf(r), rf(r));
                put32(c, RECT + 4 * k, a);
                put32(c, TEX + 4 * k, b);
            }
            args(c, &[PAGE, RECT, TEX]);
        });
    }

    /// The arrows: the page's box slot, the draw state, the six vertices through the tri-strip
    /// fake (the colour constants and the rectangle random floats).
    fn arrow_world(c: &mut Cpu, r: &mut Rng) {
        world(c, r);
        graphics(c, r);
        arm6(c);
        let delta = pick(r, &[0, 4, 0xfff8, 0x20]);
        put_slot(c, GVT, GM_RENDER_TRI_STRIP, delta as u16, STRIP6);
        for k in 0..3 {
            let v = rf(r);
            put32(c, ROW_COLOR_ON + 4 * k, v);
        }
        for k in 0..4 {
            let v = rf(r);
            put32(c, RECT + 4 * k, v);
        }
    }

    #[test]
    fn page_draw_scroll_arrow_down_boundary() {
        run(
            a_page_draw_scroll_arrow_down,
            0x002c_b8c8,
            SEEDS * 2,
            &|c, r, _| {
                arrow_world(c, r);
                args(c, &[PAGE, RECT]);
            },
        );
    }

    #[test]
    fn page_draw_scroll_arrow_up_boundary() {
        run(
            a_page_draw_scroll_arrow_up,
            0x002c_bac8,
            SEEDS * 2,
            &|c, r, _| {
                arrow_world(c, r);
                args(c, &[PAGE, RECT]);
            },
        );
    }

    /// One to eight items, any index from the first to two past the end: the items move up (or
    /// not, at the end), the selection stays, follows or clamps, `checkFocus` runs when the index
    /// is the selection afterwards, a negative selection becomes 0.
    #[test]
    fn page_remove_item_boundary() {
        run(a_page_remove_item, 0x002c_bd50, SEEDS * 4, &|c, r, _| {
            world(c, r);
            let n = rd(c, PAGE + PG_COUNT);
            let index = r.next_u32() % (n + 2);
            args(c, &[PAGE, index]);
        });
    }

    /// `qsort` through its fake (arguments, the key in the global), the key random.
    #[test]
    fn page_sort_items_boundary() {
        run(a_page_sort_items, 0x002c_be20, SEEDS, &|c, r, _| {
            world(c, r);
            arm6(c);
            let junk = r.next_u32();
            put32(c, GAME_GP + GP_SORT_KEY, junk);
            let key = r.next_u32();
            args(c, &[PAGE, key]);
        });
    }

    #[test]
    fn sys_ctor_boundary() {
        store_v0!(t, a_sys_ctor);
        run(t, 0x002c_c018, SEEDS, &|c, r, _| {
            fill(c, r, SYS, 0x1c);
            args(c, &[SYS]);
        });
    }

    #[test]
    fn sys_set_active_boundary() {
        store_v0!(t, a_sys_set_active);
        run(t, 0x002c_c0b8, SEEDS, &|c, r, _| {
            fill(c, r, SYS, 0x1c);
            let v = r.next_u32();
            args(c, &[SYS, v]);
        });
    }

    macro_rules! sys_get_case {
        ($gen:path, $adapter:expr, $entry:expr) => {{
            store_v0!(t, $adapter);
            run(t, $entry, SEEDS, &|c, r, _| {
                fill(c, r, SYS, 0x1c);
                args(c, &[SYS]);
            });
        }};
    }

    #[test]
    fn sys_get_input_code_boundary() {
        sys_get_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_sys_get_input_code,
            0x002c_c248
        );
    }

    #[test]
    fn sys_get_key_code_boundary() {
        sys_get_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_sys_get_key_code,
            0x002c_c250
        );
    }

    #[test]
    fn sys_get_key_char_boundary() {
        sys_get_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_sys_get_key_char,
            0x002c_c258
        );
    }

    /// The menu system's input queries (the binding at `+0x5c`, the input id, the float in `f0`;
    /// for the modifier keys also zero, negative zero, a denormal, one, a NaN and others).
    macro_rules! sys_query_case {
        ($gen:path, $adapter:expr, $entry:expr) => {{
            store_v0f0!(t, $adapter);
            run(t, $entry, SEEDS, &|c, r, _| {
                arm2(c);
                fill(c, r, SYS, 0x1c);
                let x = rf(r);
                let v = pick(
                    r,
                    &[0, 0x8000_0000, 0x3f80_0000, 0x7fc0_0000, 1, 0xbf80_0000, x],
                );
                put32(c, EVAL_RES, v);
                args(c, &[SYS]);
            });
        }};
    }

    #[test]
    fn sys_get_left_axis_boundary() {
        sys_query_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_sys_get_left_axis,
            0x002c_c260
        );
    }

    #[test]
    fn sys_get_right_axis_boundary() {
        sys_query_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_sys_get_right_axis,
            0x002c_c280
        );
    }

    #[test]
    fn sys_get_up_axis_boundary() {
        sys_query_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_sys_get_up_axis,
            0x002c_c2a0
        );
    }

    #[test]
    fn sys_get_down_axis_boundary() {
        sys_query_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_sys_get_down_axis,
            0x002c_c2c0
        );
    }

    #[test]
    fn sys_is_slow_mod_held_boundary() {
        sys_query_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_sys_is_slow_mod_held,
            0x002c_c2e0
        );
    }

    #[test]
    fn sys_is_fine_mod_held_boundary() {
        sys_query_case!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_sys_is_fine_mod_held,
            0x002c_c318
        );
    }

    /// The base constructor's four arguments as they came, the words, the vtable.
    #[test]
    fn bool_item_ctor_boundary() {
        store_v0!(t, a_bool_item_ctor);
        run(t, 0x002c_c500, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 16);
            let (a1, a2, a3, t0, t1) = (
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
            );
            args(c, &[ITEM, a1, a2, a3, t0, t1]);
        });
    }

    /// Both state texts present (the second rectangle wider, equal or narrower; the fake row
    /// measure answers rectangles of a few widths) or one of them missing (the caption alone).
    #[test]
    fn bool_item_measure_boundary() {
        store_v0!(t, a_bool_item_measure);
        run(t, 0x002c_c648, SEEDS * 4, &|c, r, _| {
            arm4(c);
            fill(c, r, ITEM, 16);
            fill(c, r, OUT, 4);
            let (cap, on, off) = (r.next_u32(), maybe0(r), maybe0(r));
            put32(c, ITEM + IT_F14, cap);
            put32(c, ITEM + IT_F18, on);
            put32(c, ITEM + IT_F1C, off);
            args(c, &[OUT, ITEM]);
        });
    }

    // --- List `list-n6-util-menu-7`. -----------------------------------------------------------

    /// A constructor: the base item's constructor runs for real (same call, same arguments),
    /// then the fields and the vtable. `$n` arguments (the item and random words).
    macro_rules! ctor7 {
        ($gen:expr, $adapter:expr, $entry:expr, $n:expr) => {{
            store_v0!(typed, $adapter);
            run(typed, $entry, SEEDS, &|c, r, _| {
                arm3(c);
                fill(c, r, ITEM, 16);
                let mut a = [ITEM, 0, 0, 0, 0, 0];
                for x in a.iter_mut().take($n).skip(1) {
                    *x = r.next_u32();
                }
                args(c, &a);
            });
        }};
    }

    #[test]
    fn enum_item_ctor_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_enum_item_ctor,
            0x002c_c7b0,
            1
        );
    }

    #[test]
    fn enum_item_ctor_2_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_enum_item_ctor_2,
            0x002c_c7f8,
            2
        );
    }

    #[test]
    fn enum_item_ctor_3_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_enum_item_ctor_3,
            0x002c_c838,
            6
        );
    }

    #[test]
    fn action_item_ctor_2_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_action_item_ctor_2,
            0x002c_cf50,
            2
        );
    }

    #[test]
    fn callback_item_ctor_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_callback_item_ctor,
            0x002c_d128,
            1
        );
    }

    #[test]
    fn callback_item_ctor_2_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_callback_item_ctor_2,
            0x002c_d168,
            4
        );
    }

    #[test]
    fn label_item_ctor_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_label_item_ctor,
            0x002c_d2a0,
            2
        );
    }

    #[test]
    fn spacer_item_ctor_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_spacer_item_ctor,
            0x002c_d350,
            2
        );
    }

    #[test]
    fn int8_item_ctor_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_int8_item_ctor,
            0x002c_d3f8,
            1
        );
    }

    #[test]
    fn int8_item_ctor_2_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_int8_item_ctor_2,
            0x002c_d450,
            2
        );
    }

    /// The bytes `a3` and `t0` keep their low byte only (random words, so every high part).
    #[test]
    fn int8_item_ctor_3_boundary() {
        ctor7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_int8_item_ctor_3,
            0x002c_d4a0,
            6
        );
    }

    /// A row draw wrapper: the caption (`+0x14`, zero or not) and the context go to the row draw
    /// (a recorder), whose answer is the result.
    macro_rules! draw7 {
        ($gen:expr, $adapter:expr, $entry:expr) => {{
            store_v0!(typed, $adapter);
            run(typed, $entry, SEEDS, &|c, r, _| {
                row_world(c, r);
                let w = maybe0(r);
                put32(c, ITEM + IT_F14, w);
                let ctx = r.next_u32();
                args(c, &[ITEM, ctx]);
            });
        }};
    }

    #[test]
    fn submenu_item_draw_boundary() {
        draw7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_submenu_item_draw,
            0x002c_cdc8
        );
    }

    #[test]
    fn back_item_draw_boundary() {
        draw7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_back_item_draw,
            0x002c_cee0
        );
    }

    #[test]
    fn callback_item_draw_boundary() {
        draw7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_callback_item_draw,
            0x002c_d278
        );
    }

    #[test]
    fn label_item_draw_boundary() {
        draw7!(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_label_item_draw,
            0x002c_d328
        );
    }

    /// The items that can never take focus answer 0; the spacer's draw does nothing.
    #[test]
    fn label_item_is_selectable_boundary() {
        store_v0!(t, a_label_item_can_focus);
        run(t, 0x002c_d2e8, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 16);
            args(c, &[ITEM]);
        });
    }

    #[test]
    fn spacer_item_is_selectable_boundary() {
        store_v0!(t, a_spacer_item_can_focus);
        run(t, 0x002c_d398, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 16);
            args(c, &[ITEM]);
        });
    }

    #[test]
    fn spacer_item_draw_boundary() {
        store_v0!(t, a_spacer_item_draw);
        run(t, 0x002c_d3f0, SEEDS, &|c, r, _| {
            fill(c, r, ITEM, 16);
            args(c, &[ITEM]);
        });
    }

    /// The enum item's entries: a table of 0..4 `{text, value}` pairs at `ETAB`, the value cell
    /// (`BOOLP`) holding the value of an entry (the first, a middle one, the last), a duplicate or
    /// a value in no entry.
    fn enum_fields(c: &mut Cpu, r: &mut Rng, it: u32) {
        let own = r.next_u32();
        put32(c, it + IT_F14, own);
        let n = pick(r, &[0, 1, 2, 3, 4, 3, 4, 2]);
        put32(c, it + IT_F18, n);
        put32(c, it + IT_F1C, ETAB);
        put32(c, it + IT_F20, BOOLP);
        for i in 0..4 {
            let text = r.next_u32();
            put32(c, ETAB + 8 * i, text);
            let v = pick(r, &[0, 1, 2, 3, i, i, i]);
            put32(c, ETAB + 8 * i + 4, v);
        }
        let cur = pick(r, &[0, 1, 2, 3, 7, 1, 2, 3]);
        put32(c, BOOLP, cur);
    }

    /// Every key (Left 2 / 0, Right 3 / 1, Enter 6, others), locked and unlocked items, the
    /// current value found at the first, a later or no entry, an empty table; the page's slot
    /// 3 / slot 4 calls with every `this` adjustment.
    #[test]
    fn enum_item_handle_input_boundary() {
        store_v0!(t, a_enum_item_handle_input);
        run(t, 0x002c_c8f0, SEEDS * 6, &|c, r, _| {
            world2(c, r, 1);
            key_code(c, r);
            let it = item_of(r);
            enum_fields(c, r, it);
            let d = pick(r, &[0, 4, 8, 0xfff8]) as u16;
            put_slot(c, PVT, PVT_COMMAND, d, CMD_FN);
            args(c, &[it]);
        });
    }

    /// The caption alone with the default text, then each entry (0..4; a negative count skips the
    /// loop): the row measure's rectangles come from the recorder, the wider one wins (equal and
    /// narrower ones do not replace it).
    #[test]
    fn enum_item_measure_boundary() {
        store_v0!(t, a_enum_item_measure);
        run(t, 0x002c_cb18, SEEDS * 4, &|c, r, _| {
            arm4(c);
            fill(c, r, ITEM, 16);
            fill(c, r, OUT, 4);
            enum_fields(c, r, ITEM);
            if r.next_u32() % 8 == 0 {
                put32(c, ITEM + IT_F18, 0xffff_ffff);
            }
            args(c, &[OUT, ITEM]);
        });
    }
}
