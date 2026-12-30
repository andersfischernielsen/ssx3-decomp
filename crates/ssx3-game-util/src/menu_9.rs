//! `src/util/menu.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-util-menu-9`): the rest of the expanding group item (`cExpandMenuItem`: remove, reset,
//! header, input, the forward to the page's slot 3, blur), the colour swatch and colour item, the
//! vector label and vector item, the graph item (`cGraphMenuItem`: constructor, input, draw), the
//! two message pages and the world dead-node forwarder.
//!
//! State stays in guest RAM where the register-level code still reads it, through named offsets
//! (the group item: header at `+0x14`, its page from `+0x18` with the count at `+0x18`, the
//! selection at `+0x1c` and the items from `+0x24`; the graph item: the point count at `+0x18`,
//! the lock masks at `+0x1c` / `+0x20`, the selected point at `+0x24`, the points at `+0x28`, the
//! range at `+0x2c..+0x38`, the slope rule at `+0x3c`, the edit flag at `+0x40`).
//!
//! The vtables are gcc 2.9x ones: virtual calls are `gvcall`s, the other calls (the base
//! constructors, the font and string helpers, the page methods) are `gcall`s by address so the
//! call logs match the old bodies'. Arguments the old bodies leave set in the argument registers
//! for a callee are passed on (`a1`/`a3` of the group constructor, the forwarded `a1`, `a2` of the
//! page slot, ...). The float arguments of `FloatItem_ctor_2` and the text draw go in `f12`/`f13`.
//!
//! Floats: every add, multiply, divide, square root and compare goes through [`FpuF32`] in the old
//! operation order (the compares latch the FCC bit), the colour conversions through `to_i32`
//! (`cvt.w.s`).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers (the buffers the draws hand to callees are lent guest memory,
//! [`ssx3_game_base::scratch::lend`]: the swatch's four vertices, the graph's string objects,
//! rectangle, vertices and quad windows; the colours are Rust values), the scratch values left in
//! registers, and the dead count-down loop of the graph's draw (it did nothing).
//! The unwritten words of the vertices (`+0xc` of each) are left as the frame had them.

/// `cMenuItem::getKey` (`MenuSysItem_GetInputCode`).
#[cfg(test)]
const ITEM_GET_INPUT_CODE: u32 = 0x002c_a3e8;
use crate::abi::{c_lt_s, set_fcc, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MenuSysItem_DrawRow` (the row's label draw).
const ITEM_DRAW_ROW: u32 = 0x002c_a988;
/// `WorldObjFactory_DeadNode`.
const DEAD_NODE: u32 = 0x002f_c2c0;
/// The font's text draw (`a0` the font, `a1` the text, the position in `f12`/`f13`).
const DRAW_TEXT: u32 = 0x0039_1cb0;
/// String object helpers: `a0 = a1 + a2` with a separator literal, `a0 = a1 + a2`, destroy
/// (`a0`, flags in `a1`).
const STR_CONCAT_LIT: u32 = 0x0031_8630;
const STR_CONCAT: u32 = 0x0031_85c8;
const STR_DESTROY: u32 = 0x0031_8260;

// --- Guest data. -------------------------------------------------------------------------------

// A menu item, a menu page.
const IT_VTABLE: u32 = 0x10;
const IT_F14: u32 = 0x14;
const IT_F18: u32 = 0x18;
const PG_SYS: u32 = 0x124;
const PG_VTABLE: u32 = 0x12c;
/// The page vtable's slots used here: the group's forward (3), the change notification (4), the
/// row draw (9).
const VT_PAGE_FORWARD: u32 = 3;
const VT_PAGE_CHANGED: u32 = 4;
const VT_PAGE_DRAW_ROW: u32 = 9;
/// The item vtable's input slot.
const VT_INPUT: u32 = 2;
/// The menu system's font (`sys + 0x58`).
const SYS_FONT: u32 = 0x58;
/// The font's line height (int) and y scale, in the fixture's raw font.
#[cfg(test)]
const FONT_HEIGHT: u32 = 0x14;
#[cfg(test)]
const FONT_SCALE_Y: u32 = 0x34;

// The group item.
const GI_HEADER: u32 = 0x14;
const GI_PAGE: u32 = 0x18;
const GI_PAGE_SELECTED: u32 = GI_PAGE + 4;
const GI_PAGE_ITEMS: u32 = GI_PAGE + 0xc;

// The colour item (`cARGBMenuItem`): the adjust pointer at `+0x5ac`, four channel items and the
// swatch.
const CI_ADJUST: u32 = 0x5ac;
const CI_CHANNEL: [u32; 4] = [0x5b0, 0x5d4, 0x5f8, 0x61c];
const CI_SWATCH: u32 = 0x640;
const COLOR_ITEM_VTABLE: u32 = 0x0048_6908;
// The colour swatch: the colour pointer at `+0x14`, the row text at `+0x18`.
const SW_COLOR: u32 = 0x14;
const SW_TEXT: u32 = 0x18;
// The vector label.
const VECTOR_LABEL_VTABLE: u32 = 0x0048_68b8;
// The vector item: the values pointer, three float editors, the label, the normalise flag.
const VI_VALUES: u32 = 0x5ac;
const VI_EDITOR: [u32; 3] = [0x5b8, 0x5ec, 0x620];
const VI_LABEL: u32 = 0x654;
const VI_NORMALIZE: u32 = 0x670;
const VECTOR_ITEM_VTABLE: u32 = 0x0048_6858;
/// The editors' value pointer, scale and offset (relative to the editor item).
const ED_VALUE_PTR: u32 = 0x18;
const ED_SCALE: u32 = 0x24;
const ED_OFFSET: u32 = 0x28;
/// The editors' name literals (`0x4a39d8`, `0x4a39e0`, `0x4a39e8`).
const ED_NAME: [u32; 3] = [0x004a_39d8, 0x004a_39e0, 0x004a_39e8];

// The graph item.
const P2_MENU: u32 = 0x00;
const P2_LABEL: u32 = 0x14;
const P2_COUNT: u32 = 0x18;
const P2_LOCK_X: u32 = 0x1c;
const P2_LOCK_Y: u32 = 0x20;
const P2_CUR: u32 = 0x24;
const P2_POINTS: u32 = 0x28;
const P2_MIN_X: u32 = 0x2c;
const P2_MIN_Y: u32 = 0x30;
const P2_MAX_X: u32 = 0x34;
const P2_MAX_Y: u32 = 0x38;
const P2_SLOPE: u32 = 0x3c;
const P2_EDITING: u32 = 0x40;
const GRAPH_VTABLE: u32 = 0x0048_6808;
/// The caption the graph item starts with (`str_Hello_there`).
const GRAPH_CAPTION: u32 = 0x0048_6738;
/// The graph item's step constants (`gp - 0x3fa0`, `gp - 0x3f9c`: 1 / 120).
const GP_STEP_Y: u32 = 0x3fa0;
const GP_STEP_X: u32 = 0x3f9c;
/// The line renderer's object pointer (`gp + 0x2a90`, `D_004A5B80`).
const GP_LINES: u32 = 0x2a90;
/// The message page: its vtable, its three items.
const MESSAGE_PAGE_VTABLE: u32 = 0x0048_67b0;
const MP_LABEL: u32 = 0x130;
const MP_SPACER: u32 = 0x14c;
const MP_BACK: u32 = 0x164;

// The graphics manager (`GrMan`, `D_004A289C`).
const GRMAN_PTR: u32 = 0x004a_289c;
const GM_TOP: u32 = 0xe84;
const GM_VTABLE: u32 = 0x10d8;
const GM_RENDER_TRI_STRIP: u32 = 71;
/// The line renderer's draw slot.
const LINES_DRAW: u32 = 73;
/// The graph's colours (`D_004D53A0`, `D_004D53B0`, `D_004D53C0`, `D_004D5380`, `D_004D53D0`,
/// `D_004D53E0`) and the separator literal between the two coordinates (`0x4a39f0`).
const COLOR_FOCUSED: u32 = 0x004d_53a0;
const COLOR_IDLE: u32 = 0x004d_53b0;
const COLOR_BACKGROUND: u32 = 0x004d_53c0;
const COLOR_ZERO_LINE: u32 = 0x004d_5380;
const COLOR_LINE: u32 = 0x004d_53d0;
const COLOR_CURSOR: u32 = 0x004d_53e0;
const SEPARATOR: u32 = 0x004a_39f0;

const ONE: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A call whose fifth argument (`t0`) is set too.
fn gcall5(c: &mut Cpu, f: u32, a: [u32; 4], t0: u32) -> R<u32> {
    c.g[T0][0] = sx(t0);
    gcall(c, f, a)
}

/// Eight bytes from `src` to `dst` (the old bodies' `ldl/ldr` + `sdl/sdr` pair; any alignment).
fn copy8(c: &mut Cpu, src: u32, dst: u32) {
    for i in 0..8 {
        let b = c.lbu(at(src, i));
        c.sb(at(dst, i), b);
    }
}

/// The word at `a` (a float) times 128.0, converted as `cvt.w.s`.
fn scaled(c: &mut Cpu, a: u32) -> u32 {
    let v = rdf(c, a) * FpuF32(0x4300_0000);
    v.to_i32() as u32
}

/// The four words of a colour `[c0, c1, c2, c3]` as 7-bit integers (`float * 128`).
fn color_words(c: &mut Cpu, color: u32) -> [u32; 4] {
    [
        scaled(c, color),
        scaled(c, at(color, 4)),
        scaled(c, at(color, 8)),
        scaled(c, at(color, 0xc)),
    ]
}

/// Store a colour in the first `n` vertices (0x30 bytes each) starting at `v`: `c1`, `c2`, `c3`
/// at `+0x10..+0x18` and `c0` at `+0x1c`.
fn vertex_colors(c: &mut Cpu, v: u32, n: u32, w: [u32; 4]) {
    for k in 0..n {
        let b = at(v, 0x30 * k);
        wr32(c, at(b, 0x10), w[1]);
        wr32(c, at(b, 0x14), w[2]);
        wr32(c, at(b, 0x18), w[3]);
        wr32(c, at(b, 0x1c), w[0]);
    }
}

/// A vertex position `(x, y, 0, 1)` at `+0x20` of a vertex.
fn vertex_pos(c: &mut Cpu, vertex: u32, x: FpuF32, y: FpuF32) {
    let p = at(vertex, 0x20);
    wrf(c, p, x);
    wrf(c, at(p, 4), y);
    wr32(c, at(p, 8), 0);
    wr32(c, at(p, 0xc), ONE);
}

/// The draw state's depth field (word `+8` bits 5..9) of the graphics manager's top state.
fn set_depth(c: &mut Cpu, depth: u32) {
    let gm = rd32(c, GRMAN_PTR);
    let top = rd32(c, at(gm, GM_TOP));
    let w = rd32(c, at(top, 8));
    wr32(c, at(top, 8), (w & 0xffff_fc1f) | ((depth << 5) & 0x3e0));
}

// --- The expanding group item. -----------------------------------------------------------------

/// `void cExpandMenuItem::remItem(int index)` (0x2cf928, `MenuSysGroupItem_RemoveItem`): remove
/// the item from the embedded page. Returns what `v0` holds.
pub fn menu_sys_group_item_remove_item(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    crate::menu::call_page_remove_item(c, at(this, GI_PAGE), index)
}

/// `void cExpandMenuItem::remAllItems()` (0x2cf948, `MenuSysGroupItem_Reset`): empty the page,
/// then add the header item back (`addItem(header, -1)`) when there is one.
pub fn menu_sys_group_item_reset(c: &mut Cpu, this: u32) -> R<u32> {
    let mut v0 = crate::menu::call_page_remove_all_items(c, at(this, GI_PAGE))?;
    let header = rd32(c, at(this, GI_HEADER));
    if header != 0 {
        v0 = crate::menu_8::call_group_item_add_item(c, this, header, 0xffff_ffff)?;
    }
    Ok(v0)
}

/// `void cExpandMenuItem::setTitle(cMenuItem* item)` (0x2cf988, `MenuSysGroupItem_SetHeaderItem`):
/// when the old header is in the page, take it out; make `item` the header and add it at 0.
pub fn menu_sys_group_item_set_header_item(c: &mut Cpu, this: u32, item: u32) -> R<u32> {
    let mut i: i32 = 0;
    loop {
        let count = rd32(c, at(this, GI_PAGE)) as i32;
        if i >= count {
            wr32(c, at(this, GI_HEADER), item);
            break;
        }
        let entry = rd32(c, at(this, GI_PAGE_ITEMS + 4 * i as u32));
        let header = rd32(c, at(this, GI_HEADER));
        if entry == header {
            crate::menu::call_page_remove_item(c, at(this, GI_PAGE), i as u32)?;
            wr32(c, at(this, GI_HEADER), item);
            break;
        }
        i += 1;
    }
    crate::menu_8::call_group_item_add_item(c, this, item, 0)
}

/// `int cExpandMenuItem::input()` (0x2cfa08, `MenuSysGroupItem_HandleInput`): check the focus of
/// the page, ask the focused item for a key (virtual slot 2); a locked group returns it as it
/// is; `MIR_NextItem` (3) and `MIR_PrevItem` (4) move the focus and give the key when it did not
/// move backwards (else 0, with the selection put back); anything else is returned.
pub fn menu_sys_group_item_handle_input(c: &mut Cpu, this: u32) -> R<u32> {
    let page = at(this, GI_PAGE);
    crate::menu::call_page_validate_selection(c, page)?;
    let selected = rd32(c, at(this, GI_PAGE_SELECTED));
    let item = rd32(c, at(this, GI_PAGE_ITEMS + (selected << 2)));
    let key = gvcall(c, item, IT_VTABLE, VT_INPUT, &[])?;
    let disabled = crate::menu::call_item_is_disabled(c, this)?;
    if disabled != 0 {
        return Ok(key);
    }
    if key == 3 {
        crate::menu::call_page_select_next(c, page)?;
        let now = rd32(c, at(this, GI_PAGE_SELECTED)) as i32;
        if (selected as i32) < now {
            return Ok(0);
        }
        crate::menu::call_page_set_selection(c, page, selected)?;
        return Ok(3);
    }
    if key == 4 {
        crate::menu::call_page_select_prev(c, page)?;
        let now = rd32(c, at(this, GI_PAGE_SELECTED)) as i32;
        if now < selected as i32 {
            return Ok(0);
        }
        crate::menu::call_page_set_selection(c, page, selected)?;
        return Ok(4);
    }
    Ok(key)
}

/// `MenuSysGroupItem_v09` (0x2cfaf8): the owner `*this` forwards to its page vtable's slot 3 with
/// `a1` and `a2` passed on (and `a3` still holding the owner).
pub fn menu_sys_group_item_v09(c: &mut Cpu, this: u32, a1: u32, a2: u32) -> R<u32> {
    let owner = rd32(c, this);
    gvcall(c, owner, PG_VTABLE, VT_PAGE_FORWARD, &[a1, a2, owner])
}

/// `void cExpandMenuItem::loseFocus()` (0x2cfef8, `MenuSysGroupItem_OnBlur`): blur the base item,
/// then deactivate the embedded page.
pub fn menu_sys_group_item_on_blur(c: &mut Cpu, this: u32) -> R<u32> {
    crate::menu::call_item_on_blur(c, this)?;
    crate::menu::call_page_on_deactivate(c, at(this, GI_PAGE))
}

// --- The colour swatch and the colour item. ----------------------------------------------------

/// `MenuSysColorSwatchItem_IsSelectable` (0x2cff80): never.
pub fn menu_sys_color_swatch_item_is_selectable() -> u32 {
    0
}

/// `cRGBTitleMenuItem::render(rect)` (0x2d0008, `MenuSysColorSwatchItem_Draw`): the row's label
/// (`DrawRow`), then a 20 x 17 swatch of the item's colour at the right of the rect: four
/// vertices (`u = v = 0`, `q = 1`, the colour as four 7-bit words, the position at `+0x20`), the
/// draw state's blend bits (`+4` bits 2..6: 1 when the first colour component is exactly 1.0, else
/// 5), the top state's `+0x10` set to -1 and `RenderTriStrip(4, v, 0)`. Returns its result.
///
/// The four vertices are lent to the strip draw; the old body's scratch rectangle (written, never
/// read) is gone.
pub fn menu_sys_color_swatch_item_draw(c: &mut Cpu, item: u32, rect: u32) -> R<u32> {
    let text = rd32(c, at(item, SW_TEXT));
    gcall5(c, ITEM_DRAW_ROW, [item, rect, text, 0], 0)?;
    lend(c, 4 * 0x30, |c, b| {
        let rx = rdf(c, rect);
        let ry = rdf(c, at(rect, 4));
        let rw = rdf(c, at(rect, 8));
        let sixteen = FpuF32(0x4180_0000);
        let six = FpuF32(0x40c0_0000);
        let twenty = FpuF32(0x41a0_0000);
        let two = FpuF32(0x4000_0000);
        let seventeen = FpuF32(0x4188_0000);
        let x = ((rx + rw) - sixteen) - twenty;
        let y = (ry + six) + two;
        let y2 = y + seventeen;
        let x2 = x + twenty;
        let color = rd32(c, at(item, SW_COLOR));
        let w = color_words(c, color);
        let corners = [(x, y), (x, y2), (x2, y), (x2, y2)];
        for (k, (px, py)) in corners.into_iter().enumerate() {
            let v = at(b, 0x30 * k as u32);
            wr32(c, v, 0);
            wr32(c, at(v, 4), 0);
            wr32(c, at(v, 8), ONE);
            vertex_colors(c, v, 1, w);
            vertex_pos(c, v, px, py);
        }
        let alpha = rdf(c, color);
        let opaque = alpha.eq_s(FpuF32(ONE));
        set_fcc(c, opaque);
        let gm = rd32(c, GRMAN_PTR);
        let top = rd32(c, at(gm, GM_TOP));
        let flags = rd32(c, at(top, 4)) & 0xffff_ff83;
        wr32(c, at(top, 4), flags | if opaque { 0x4 } else { 0x14 });
        let top = rd32(c, at(gm, GM_TOP));
        c.sh(at(top, 0x10), 0xffff);
        gvcall(c, gm, GM_VTABLE, GM_RENDER_TRI_STRIP, &[4, b, 0])
    })
}

/// `cARGBMenuItem::cARGBMenuItem(this, name, title, adjust)` (0x2d02b0, `MenuSysColorItem_ctor`):
/// the group base (header = the swatch at `+0x640`), the adjust pointer, the colour vtable, the
/// four channel items (channels 0..3) and the swatch (`title`, `adjust`), then the four channels
/// added to the group. Returns `this`.
pub fn menu_sys_color_item_ctor(
    c: &mut Cpu,
    this: u32,
    name: u32,
    title: u32,
    adjust: u32,
) -> R<u32> {
    let swatch = at(this, CI_SWATCH);
    crate::menu_8::call_group_item_ctor_2(c, this, name, swatch)?;
    wr32(c, at(this, CI_ADJUST), adjust);
    wr32(c, at(this, IT_VTABLE), COLOR_ITEM_VTABLE);
    for (k, off) in CI_CHANNEL.into_iter().enumerate() {
        crate::menu::call_color_channel_item_ctor(c, at(this, off), adjust, k as u32)?;
    }
    crate::menu::call_color_swatch_item_ctor(c, swatch, title, adjust)?;
    for off in CI_CHANNEL {
        crate::menu_8::call_group_item_add_item(c, this, at(this, off), 0xffff_ffff)?;
    }
    Ok(this)
}

/// `MenuSysColorItem_HandleInput` (0x2d03d0): the group's input.
pub fn menu_sys_color_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    call_group_item_handle_input(c, item)
}

// --- The vector label and the vector item. -----------------------------------------------------

/// `cVectorTitleMenuItem::cVectorTitleMenuItem(this, caption, vector)` (0x2d03f0,
/// `MenuSysVectorLabelItem_ctor`): the base item (id -1), `vector` at `+0x14`, `caption` at
/// `+0x18`, the label's vtable. Returns `this`.
pub fn menu_sys_vector_label_item_ctor(
    c: &mut Cpu,
    this: u32,
    caption: u32,
    vector: u32,
) -> R<u32> {
    crate::menu::call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, at(this, IT_F14), vector);
    wr32(c, at(this, IT_F18), caption);
    wr32(c, at(this, IT_VTABLE), VECTOR_LABEL_VTABLE);
    Ok(this)
}

/// `MenuSysVectorLabelItem_IsSelectable` (0x2d0448): never.
pub fn menu_sys_vector_label_item_is_selectable() -> u32 {
    0
}

/// `cVectorMenuItem::cVectorMenuItem(this, name, values, caption, min, max)` (0x2d05a8,
/// `MenuSysVectorItem_ctor`): the group base (header = the label at `+0x654`), the values pointer,
/// the vector vtable, three float editors (`values[0..3]`, bounds `min`/`max` in `f12`/`f13`), the
/// label (`caption`, `values`), the editors added to the group and the normalise flag cleared.
/// Returns `this`.
pub fn menu_sys_vector_item_ctor(
    c: &mut Cpu,
    this: u32,
    name: u32,
    values: u32,
    caption: u32,
    min: FpuF32,
    max: FpuF32,
) -> R<u32> {
    let label = at(this, VI_LABEL);
    crate::menu_8::call_group_item_ctor_2(c, this, name, label)?;
    wr32(c, at(this, VI_VALUES), values);
    wr32(c, at(this, IT_VTABLE), VECTOR_ITEM_VTABLE);
    for (k, off) in VI_EDITOR.into_iter().enumerate() {
        crate::menu::call_float_item_ctor_2(
            c,
            at(this, off),
            k as u32,
            at(values, 4 * k as u32),
            ED_NAME[k],
            min.0,
            max.0,
        )?;
    }
    call_vector_label_item_ctor(c, label, caption, values)?;
    for off in VI_EDITOR {
        crate::menu_8::call_group_item_add_item(c, this, at(this, off), 0xffff_ffff)?;
    }
    wr32(c, at(this, VI_NORMALIZE), 0);
    Ok(this)
}

/// `int cVectorMenuItem::input()` (0x2d06e8, `MenuSysVectorItem_HandleInput`): the group's input;
/// then, when the normalise flag is set, rebuild the vector from the three editors (`scale *
/// value + offset`), normalise it (unchanged when its length is zero) and write the components
/// back through the editors' value pointers. Returns the group's result.
pub fn menu_sys_vector_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    let result = call_group_item_handle_input(c, item)?;
    if rd32(c, at(item, VI_NORMALIZE)) == 0 {
        return Ok(result);
    }
    let [ex, ey, ez] = VI_EDITOR.map(|o| at(item, o));
    let component = |c: &mut Cpu, editor: u32| -> FpuF32 {
        let scale = rdf(c, at(editor, ED_SCALE));
        let offset = rdf(c, at(editor, ED_OFFSET));
        let ptr = rd32(c, at(editor, ED_VALUE_PTR));
        let value = rdf(c, ptr);
        (scale * value) + offset
    };
    let x = component(c, ex);
    let y = component(c, ey);
    let z = component(c, ez);
    let len = ((x * x + y * y) + z * z).sqrt();
    let zero = len.eq_s(FpuF32::ZERO);
    set_fcc(c, zero);
    let (nx, ny, nz) = if zero {
        (x, y, z)
    } else {
        let inv = FpuF32::ONE.div(len);
        (x * inv, y * inv, z * inv)
    };
    for (editor, v) in [(ex, nx), (ey, ny), (ez, nz)] {
        let ptr = rd32(c, at(editor, ED_VALUE_PTR));
        wrf(c, ptr, v);
    }
    Ok(result)
}

// --- The graph item. ---------------------------------------------------------------------------

/// `cGraphMenuItem::cGraphMenuItem(this, numPoints, xLock, yLock, slope, points, min, max)`
/// (0x2d0808, `MenuSysPoint2DItem_ctor`): the base item (id -1), the graph vtable, the count, the
/// lock masks, the slope, the points pointer, the two 8-byte bounds copied from `min` / `max`
/// (any alignment) to `+0x2c` / `+0x34`, the caption, no selected point, not editing. Returns
/// `this`.
#[allow(clippy::too_many_arguments)]
pub fn menu_sys_point2d_item_ctor(
    c: &mut Cpu,
    this: u32,
    count: u32,
    lock_x: u32,
    lock_y: u32,
    slope: u32,
    points: u32,
    min: u32,
    max: u32,
) -> R<u32> {
    crate::menu::call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, at(this, P2_COUNT), count);
    wr32(c, at(this, IT_VTABLE), GRAPH_VTABLE);
    wr32(c, at(this, P2_POINTS), points);
    wr32(c, at(this, P2_LOCK_X), lock_x);
    wr32(c, at(this, P2_LOCK_Y), lock_y);
    wr32(c, at(this, P2_SLOPE), slope);
    copy8(c, min, at(this, P2_MIN_X));
    copy8(c, max, at(this, P2_MAX_X));
    wr32(c, at(this, P2_LABEL), GRAPH_CAPTION);
    wr32(c, at(this, P2_CUR), 0);
    wr32(c, at(this, P2_EDITING), 0);
    Ok(this)
}

/// The address of the selected point (`points + cur * 8`), both words read now.
fn selected_point(c: &mut Cpu, item: u32) -> u32 {
    let cur = rd32(c, at(item, P2_CUR));
    let points = rd32(c, at(item, P2_POINTS));
    at(points, cur << 3)
}

/// Whether the selected point is not the last (`cur < count - 1`).
fn has_next_point(c: &mut Cpu, item: u32) -> bool {
    let count = rd32(c, at(item, P2_COUNT)) as i32;
    let cur = rd32(c, at(item, P2_CUR)) as i32;
    cur < count.wrapping_sub(1)
}

/// The editing part of the graph item's input (editing, key not 7 / 8): the selected point moves
/// with the shift keys (4 left, 5 right), then the up/down axes drag its y and the right/left
/// axes its x (each `value * range * (1 / 120)`, unless that coordinate is locked for the point),
/// clamped to the range and kept in order against the neighbours (y by the slope rule, x at least
/// `step = (maxX - minX) / max(2 * count, 50)` apart). Returns whether anything changed.
fn point2d_edit(c: &mut Cpu, item: u32) -> R<bool> {
    let mut changed = false;
    if crate::menu::call_item_get_input_code(c, item)? == 4 {
        let cur = rd32(c, at(item, P2_CUR)) as i32;
        if cur > 0 {
            changed = true;
            wr32(c, at(item, P2_CUR), cur.wrapping_sub(1) as u32);
        }
    } else if crate::menu::call_item_get_input_code(c, item)? == 5 && has_next_point(c, item) {
        changed = true;
        let cur = rd32(c, at(item, P2_CUR));
        wr32(c, at(item, P2_CUR), cur.wrapping_add(1));
    }
    let count = rd32(c, at(item, P2_COUNT)) as i32;
    let min_x = rdf(c, at(item, P2_MIN_X));
    let max_x = rdf(c, at(item, P2_MAX_X));
    let doubled = count.wrapping_shl(1);
    let denom = if 0x31 < doubled { doubled } else { 0x32 };
    let step = (max_x - min_x).div(FpuF32::from_i32(denom));

    // The y drag.
    crate::menu::call_item_get_up_axis(c, item)?;
    let up = FpuF32(c.f[0]);
    crate::menu::call_item_get_down_axis(c, item)?;
    let down = FpuF32(c.f[0]);
    let dy = up - down;
    let none = dy.eq_s(FpuF32::ZERO);
    set_fcc(c, none);
    let cur = rd32(c, at(item, P2_CUR));
    let lock_y = rd32(c, at(item, P2_LOCK_Y));
    if !none && lock_y & (1u32 << (cur & 31)) == 0 {
        let min_y = rdf(c, at(item, P2_MIN_Y));
        let max_y = rdf(c, at(item, P2_MAX_Y));
        let g = gp(c);
        let k = rdf(c, g.wrapping_sub(GP_STEP_Y));
        let p = selected_point(c, item);
        let y = rdf(c, at(p, 4));
        let y = y + (dy * (max_y - min_y)) * k;
        wrf(c, at(p, 4), y);
        // The clamp to the range.
        let p = selected_point(c, item);
        let max_y = rdf(c, at(item, P2_MAX_Y));
        let y = rdf(c, at(p, 4));
        changed = true;
        if c_lt_s(c, max_y, y) {
            wrf(c, at(p, 4), max_y);
        }
        let min_y = rdf(c, at(item, P2_MIN_Y));
        let p = selected_point(c, item);
        let y = rdf(c, at(p, 4));
        if c_lt_s(c, y, min_y) {
            wrf(c, at(p, 4), min_y);
        }
        // Against the next point (rising slope: not above it, falling: not below it).
        if has_next_point(c, item) {
            let slope = rd32(c, at(item, P2_SLOPE)) as i32;
            let p = selected_point(c, item);
            let next = rdf(c, at(p, 0xc));
            let y = rdf(c, at(p, 4));
            if slope > 0 {
                if c_lt_s(c, next, y) {
                    wrf(c, at(p, 4), next);
                }
            } else if slope < 0 && c_lt_s(c, y, next) {
                wrf(c, at(p, 4), next);
            }
        }
        // Against the previous point.
        if rd32(c, at(item, P2_CUR)) as i32 > 0 {
            let slope = rd32(c, at(item, P2_SLOPE)) as i32;
            let p = selected_point(c, item);
            let prev = rdf(c, at(p, 4).wrapping_sub(8));
            let y = rdf(c, at(p, 4));
            if slope > 0 {
                if c_lt_s(c, y, prev) {
                    wrf(c, at(p, 4), prev);
                }
            } else if slope < 0 && c_lt_s(c, prev, y) {
                wrf(c, at(p, 4), prev);
            }
        }
    }

    // The x drag.
    crate::menu::call_item_get_right_axis(c, item)?;
    let right = FpuF32(c.f[0]);
    crate::menu::call_item_get_left_axis(c, item)?;
    let left = FpuF32(c.f[0]);
    let dx = right - left;
    let none = dx.eq_s(FpuF32::ZERO);
    set_fcc(c, none);
    let cur = rd32(c, at(item, P2_CUR));
    let lock_x = rd32(c, at(item, P2_LOCK_X));
    if !none && lock_x & (1u32 << (cur & 31)) == 0 {
        let min_x = rdf(c, at(item, P2_MIN_X));
        let max_x = rdf(c, at(item, P2_MAX_X));
        let g = gp(c);
        let k = rdf(c, g.wrapping_sub(GP_STEP_X));
        let p = selected_point(c, item);
        let x = rdf(c, p);
        let x = x + (dx * (max_x - min_x)) * k;
        wrf(c, p, x);
        // The clamp to the range.
        let max_x = rdf(c, at(item, P2_MAX_X));
        let p = selected_point(c, item);
        let x = rdf(c, p);
        changed = true;
        if c_lt_s(c, max_x, x) {
            wrf(c, p, max_x);
        }
        let min_x = rdf(c, at(item, P2_MIN_X));
        let p = selected_point(c, item);
        let x = rdf(c, p);
        if c_lt_s(c, x, min_x) {
            wrf(c, p, min_x);
        }
        // At least `step` below the next point.
        if has_next_point(c, item) {
            let p = selected_point(c, item);
            let next = rdf(c, at(p, 8));
            let x = rdf(c, p);
            let limit = next - step;
            if c_lt_s(c, limit, x) {
                wrf(c, p, limit);
            }
        }
        // At least `step` above the previous point.
        if rd32(c, at(item, P2_CUR)) as i32 > 0 {
            let p = selected_point(c, item);
            let prev = rdf(c, p.wrapping_sub(8));
            let x = rdf(c, p);
            let limit = prev + step;
            if c_lt_s(c, x, limit) {
                wrf(c, p, limit);
            }
        }
    }
    Ok(changed)
}

/// `int cGraphMenuItem::input()` (0x2d0908, `MenuSysPoint2DItem_HandleInput`): a locked item gives
/// 0. The select key (6) toggles the edit flag; while editing, back (8) and cancel (7) leave it
/// and any other key edits (`point2d_edit`); not editing, the base item's input decides. A change
/// tells the menu (page vtable slot 4 with the item). Returns the base's result outside editing,
/// else 0.
pub fn menu_sys_point2d_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    if crate::menu::call_item_is_disabled(c, item)? != 0 {
        return Ok(0);
    }
    let mut changed = false;
    let mut result = 0;
    if crate::menu::call_item_get_input_code(c, item)? == 6 {
        let editing = rd32(c, at(item, P2_EDITING)) ^ 1;
        wr32(c, at(item, P2_EDITING), editing);
    }
    'done: {
        if rd32(c, at(item, P2_EDITING)) != 0 {
            if crate::menu::call_item_get_input_code(c, item)? == 8 {
                wr32(c, at(item, P2_EDITING), 0);
                break 'done;
            }
            if crate::menu::call_item_get_input_code(c, item)? == 7 {
                wr32(c, at(item, P2_EDITING), 0);
                break 'done;
            }
            if rd32(c, at(item, P2_EDITING)) != 0 {
                changed = point2d_edit(c, item)?;
                break 'done;
            }
        }
        result = crate::menu::call_item_handle_input(c, item)?;
    }
    if changed {
        let menu = rd32(c, at(item, P2_MENU));
        gvcall(c, menu, PG_VTABLE, VT_PAGE_CHANGED, &[item])?;
    }
    Ok(result)
}

/// `cGraphMenuItem::render(rect)` (0x2d0ef8, `MenuSysPoint2DItem_Draw`): the menu's row background
/// (page slot 9: `rect`, focused), the label in the focus / idle colour at the top left, the
/// "x<sep>y" readout of the selected point below it while the item is focused and shows its
/// cursor, then a 100 unit wide graph box at the right of the rect: a background quad, the zero
/// line when the y range straddles zero, the polyline through the points and the cursor marker,
/// each on its own depth layer above the item's (+1, +2, +3); the depth is put back. Returns the
/// depth word written back.
///
/// One lent buffer holds what the callees get: string objects at `+0`, `+0x10`, `+0x20`, `+0x30`,
/// the four vertices at `+0x40` (0x30 each), the graph rectangle at `+0` (after the strings) and
/// the quad windows at `+0x100` / `+0x110`.
pub fn menu_sys_point2d_item_draw(c: &mut Cpu, item: u32, rect: u32) -> R<u32> {
    lend(c, P2D_LENT, |c, b| point2d_draw(c, item, rect, b))
}

/// The size of the graph draw's lent buffer.
const P2D_LENT: u32 = 0x120;

/// The font of the item's menu system.
fn item_font(c: &mut Cpu, item: u32) -> u32 {
    let menu = rd32(c, at(item, P2_MENU));
    let sys = rd32(c, at(menu, PG_SYS));
    rd32(c, at(sys, SYS_FONT))
}

fn point2d_draw(c: &mut Cpu, item: u32, rect: u32, b: u32) -> R<u32> {
    let menu = rd32(c, at(item, P2_MENU));
    let selected = crate::menu::call_page_get_selected_item(c, menu)?;
    let focused = (item == selected) as u32;
    gvcall(c, menu, PG_VTABLE, VT_PAGE_DRAW_ROW, &[rect, focused])?;
    let font = item_font(c, item);
    let (height, scale_y) = read_font(c, font, |f| {
        (
            FpuF32::from_i32(f.max_char_height),
            FpuF32::from_f32(f.base_scale[1]),
        )
    });
    let line_h = height * scale_y;
    let menu = rd32(c, at(item, P2_MENU));
    let selected = crate::menu::call_page_get_selected_item(c, menu)?;
    let color = if item == selected {
        COLOR_FOCUSED
    } else {
        COLOR_IDLE
    };
    // The label: the font's colour (1, colour) and shadow offset (2, 2), then the text.
    let r0 = rdf(c, color);
    let r1 = rdf(c, at(color, 4));
    let r2 = rdf(c, at(color, 8));
    let font = item_font(c, item);
    let color = [FpuF32(ONE), r0, r1, r2].map(FpuF32::to_f32);
    with_font(c, font, |f| f.color = color);
    let two = FpuF32(0x4000_0000);
    let font = item_font(c, item);
    with_font(c, font, |f| f.shadow_offset = [two.to_f32(); 2]);
    let rx = rdf(c, rect);
    let ry = rdf(c, at(rect, 4));
    let one = FpuF32(ONE);
    c.f[13] = ((ry + FpuF32(0x40c0_0000)) - one).0;
    c.f[12] = (rx + FpuF32(0x4180_0000)).0;
    let label = rd32(c, at(item, P2_LABEL));
    let font = item_font(c, item);
    gcall(c, DRAW_TEXT, [font, label])?;

    let show = rd32(c, at(item, P2_EDITING)) != 0;
    if show && focused != 0 {
        // The readout "x<sep>y" of the selected point.
        let (s6, s1, s2, s0) = (b, at(b, 0x10), at(b, 0x20), at(b, 0x30));
        let p = selected_point(c, item);
        let x = rdf(c, p).0;
        crate::menu_8::call_format_float(c, s2, x)?;
        gcall(c, STR_CONCAT_LIT, [s1, s2, SEPARATOR])?;
        let p = selected_point(c, item);
        let y = rdf(c, at(p, 4)).0;
        crate::menu_8::call_format_float(c, s0, y)?;
        gcall(c, STR_CONCAT, [s6, s1, s0])?;
        gcall(c, STR_DESTROY, [s0, 2])?;
        gcall(c, STR_DESTROY, [s1, 2])?;
        gcall(c, STR_DESTROY, [s2, 2])?;
        let ry = rdf(c, at(rect, 4));
        let rx = rdf(c, rect);
        c.f[13] = (((ry + FpuF32(0x4140_0000)) - one) + line_h).0;
        c.f[12] = (rx + FpuF32(0x4200_0000)).0;
        let text = rd32(c, s6);
        let font = item_font(c, item);
        gcall(c, DRAW_TEXT, [font, text])?;
        gcall(c, STR_DESTROY, [s6, 2])?;
    }
    let rh = rdf(c, at(rect, 0xc));
    let h = if show && focused != 0 {
        rh - FpuF32(0x41c0_0000)
    } else {
        rh - FpuF32(0x4140_0000)
    };

    // The graph rectangle: (x, y, 100, h) at `+0x10`.
    let rx = rdf(c, rect);
    let ry = rdf(c, at(rect, 4));
    let rw = rdf(c, at(rect, 8));
    let rh = rdf(c, at(rect, 0xc));
    let graph_w = FpuF32(0x42c8_0000);
    let gy = ry + ((rh - h) * FpuF32(0x3f00_0000));
    let gx = ((rx + rw) - FpuF32(0x4180_0000)) - graph_w;
    wrf(c, at(b, 0xc), h);
    wrf(c, at(b, 0x8), graph_w);
    wrf(c, at(b, 0x4), gy);
    wrf(c, b, gx);
    let gm = rd32(c, GRMAN_PTR);
    let top = rd32(c, at(gm, GM_TOP));
    let depth = (rd32(c, at(top, 8)) & 0x3e0) >> 5;
    let v = at(b, 0x40);
    // The background quad's vertex colours and `q`, the texture window (0, 0, 1, 1).
    let words = color_words(c, COLOR_BACKGROUND);
    for k in 0..4 {
        wr32(c, at(v, 0x30 * k + 8), ONE);
    }
    vertex_colors(c, v, 4, words);
    let gm = rd32(c, GRMAN_PTR);
    let top = rd32(c, at(gm, GM_TOP));
    c.sh(at(top, 0x10), 0xffff);
    wr32(c, at(b, 0x10c), ONE);
    wr32(c, at(b, 0x108), ONE);
    wr32(c, at(b, 0x100), 0);
    wr32(c, at(b, 0x104), 0);
    crate::menu::call_build_quad(c, v, b, at(b, 0x100))?;

    // The mapping of the range onto the box (y flipped).
    let min_y = rdf(c, at(item, P2_MIN_Y));
    let max_y = rdf(c, at(item, P2_MAX_Y));
    let min_x = rdf(c, at(item, P2_MIN_X));
    let max_x = rdf(c, at(item, P2_MAX_X));
    let gh = rdf(c, at(b, 0xc));
    let gw = rdf(c, at(b, 0x8));
    let gx = rdf(c, b);
    let gy = rdf(c, at(b, 0x4));
    let sy = gh.div(min_y - max_y);
    let sx = gw.div(max_x - min_x);
    let min_above = FpuF32::ZERO.le(min_y);
    set_fcc(c, min_above);
    let oy = gy - max_y * sy;
    let ox = gx - min_x * sx;
    let max_above = FpuF32::ZERO.lt(max_y);
    set_fcc(c, max_above);
    let g = gp(c);
    if min_above != max_above {
        // The zero line.
        set_depth(c, (depth + 1).min(31));
        let words = color_words(c, COLOR_ZERO_LINE);
        vertex_colors(c, v, 2, words);
        vertex_pos(c, v, gx, oy);
        vertex_pos(c, at(v, 0x30), gx + gw, oy);
        let lines = rd32(c, at(g, GP_LINES));
        gvcall(c, lines, GM_VTABLE, LINES_DRAW, &[2, v, 0])?;
    }
    // The polyline.
    set_depth(c, (depth + 2).min(31));
    let words = color_words(c, COLOR_LINE);
    vertex_colors(c, v, 2, words);
    let mut i: i32 = 1;
    let mut count = rd32(c, at(item, P2_COUNT)) as i32;
    while i < count {
        let points = rd32(c, at(item, P2_POINTS));
        let p = at(points, (i as u32) << 3);
        let x0 = rdf(c, p.wrapping_sub(8)) * sx + ox;
        let y0 = rdf(c, p.wrapping_sub(4)) * sy + oy;
        let x1 = rdf(c, p) * sx + ox;
        let y1 = rdf(c, at(p, 4)) * sy + oy;
        vertex_pos(c, v, x0, y0);
        vertex_pos(c, at(v, 0x30), x1, y1);
        let lines = rd32(c, at(g, GP_LINES));
        gvcall(c, lines, GM_VTABLE, LINES_DRAW, &[2, v, 0])?;
        i += 1;
        count = rd32(c, at(item, P2_COUNT)) as i32;
    }
    // The cursor marker.
    if rd32(c, at(item, P2_EDITING)) != 0 {
        set_depth(c, (depth + 3).min(31));
        let words = color_words(c, COLOR_CURSOR);
        vertex_colors(c, v, 4, words);
        let p = selected_point(c, item);
        let py = rdf(c, at(p, 4)) * sy + oy;
        let px = rdf(c, p) * sx + ox;
        let five = FpuF32(0x40a0_0000);
        wrf(c, at(b, 0x100), px - two);
        wrf(c, at(b, 0x104), py - two);
        wrf(c, at(b, 0x108), five);
        wrf(c, at(b, 0x10c), five);
        wr32(c, at(b, 0x110), 0);
        wr32(c, at(b, 0x114), 0);
        wr32(c, at(b, 0x118), ONE);
        wr32(c, at(b, 0x11c), ONE);
        crate::menu::call_build_quad(c, v, at(b, 0x100), at(b, 0x110))?;
    }
    // Put the depth back.
    let gm = rd32(c, GRMAN_PTR);
    let top = rd32(c, at(gm, GM_TOP));
    let w = (rd32(c, at(top, 8)) & 0xffff_fc1f) | (depth << 5);
    wr32(c, at(top, 8), w);
    Ok(w)
}

// --- The message pages and the dead-node forwarder. --------------------------------------------

/// The message page's construction: the page, its vtable, the label (`text`), the spacer (`gap`)
/// and the back item (`back`), the three inserted at the end. Returns `page`.
fn message_page(c: &mut Cpu, page: u32, text: u32, gap: u32, back: u32) -> R<u32> {
    let label = at(page, MP_LABEL);
    let spacer = at(page, MP_SPACER);
    let back_item = at(page, MP_BACK);
    crate::menu::call_page_ctor(c, page)?;
    wr32(c, at(page, PG_VTABLE), MESSAGE_PAGE_VTABLE);
    crate::menu::call_label_item_ctor(c, label, text)?;
    crate::menu::call_spacer_item_ctor(c, spacer, gap)?;
    crate::menu::call_back_item_ctor(c, back_item, back)?;
    for item in [label, spacer, back_item] {
        crate::menu::call_page_insert_item(c, page, item, 0xffff_ffff)?;
    }
    Ok(page)
}

/// `cErrorMenu::cErrorMenu(page)` (0x2d1740, `MenuSysMessagePage_ctor`): no label text, a gap of
/// 10, a back item without text. Returns `page`.
pub fn menu_sys_message_page_ctor(c: &mut Cpu, page: u32) -> R<u32> {
    message_page(c, page, 0, 0xa, 0)
}

/// `cErrorMenu::cErrorMenu(page, name, flag)` (0x2d17f0, `MenuSysMessagePage_ctor_2`): the label
/// text `name`, a gap of 30, the back item taking `flag`. Returns `page`.
pub fn menu_sys_message_page_ctor_2(c: &mut Cpu, page: u32, name: u32, flag: u32) -> R<u32> {
    message_page(c, page, name, 0x1e, flag)
}

/// `World_CreateDeadNode` (0x2d1cc0): forwards its arguments unchanged to
/// `WorldObjFactory_DeadNode`. Returns its result.
pub fn world_create_dead_node(c: &mut Cpu, a0: u32, a1: u32, a2: u32, a3: u32) -> R<u32> {
    gcall(c, DEAD_NODE, [a0, a1, a2, a3])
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

fn a_group_item_remove_item(c: &mut Cpu) {
    adapt(c, e_group_item_remove_item)
}

fn e_group_item_remove_item(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_remove_item(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_group_item_reset(c: &mut Cpu) {
    adapt(c, e_group_item_reset)
}

fn e_group_item_reset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_reset(c, a.w(0))?))
}

fn a_group_item_set_header_item(c: &mut Cpu) {
    adapt(c, e_group_item_set_header_item)
}

fn e_group_item_set_header_item(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_set_header_item(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_group_item_handle_input(c: &mut Cpu) {
    adapt(c, e_group_item_handle_input)
}

fn e_group_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_handle_input(c, a.w(0))?))
}

fn a_group_item_v09(c: &mut Cpu) {
    adapt(c, e_group_item_v09)
}

fn e_group_item_v09(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_v09(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_group_item_on_blur(c: &mut Cpu) {
    adapt(c, e_group_item_on_blur)
}

fn e_group_item_on_blur(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_on_blur(c, a.w(0))?))
}

fn a_color_swatch_item_is_selectable(c: &mut Cpu) {
    adapt(c, e_color_swatch_item_is_selectable)
}

fn e_color_swatch_item_is_selectable(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, menu_sys_color_swatch_item_is_selectable());
    Ok(Out::VOID)
}

fn a_color_swatch_item_draw(c: &mut Cpu) {
    adapt(c, e_color_swatch_item_draw)
}

fn e_color_swatch_item_draw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_swatch_item_draw(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_color_item_ctor(c: &mut Cpu) {
    adapt(c, e_color_item_ctor)
}

fn e_color_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_item_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_color_item_handle_input(c: &mut Cpu) {
    adapt(c, e_color_item_handle_input)
}

fn e_color_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_item_handle_input(c, a.w(0))?))
}

fn a_vector_label_item_ctor(c: &mut Cpu) {
    adapt(c, e_vector_label_item_ctor)
}

fn e_vector_label_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_vector_label_item_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_vector_label_item_is_selectable(c: &mut Cpu) {
    adapt(c, e_vector_label_item_is_selectable)
}

fn e_vector_label_item_is_selectable(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, menu_sys_vector_label_item_is_selectable());
    Ok(Out::VOID)
}

fn a_vector_item_ctor(c: &mut Cpu) {
    adapt(c, e_vector_item_ctor)
}

fn e_vector_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_vector_item_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.f(0),
        a.f(1),
    )?))
}

fn a_vector_item_handle_input(c: &mut Cpu) {
    adapt(c, e_vector_item_handle_input)
}

fn e_vector_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_vector_item_handle_input(c, a.w(0))?))
}

fn a_point2d_item_ctor(c: &mut Cpu) {
    adapt(c, e_point2d_item_ctor)
}

fn e_point2d_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_point2d_item_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        a.w(6),
        a.w(7),
    )?))
}

fn a_point2d_item_handle_input(c: &mut Cpu) {
    adapt(c, e_point2d_item_handle_input)
}

fn e_point2d_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_point2d_item_handle_input(c, a.w(0))?))
}

fn a_point2d_item_draw(c: &mut Cpu) {
    adapt(c, e_point2d_item_draw)
}

fn e_point2d_item_draw(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_point2d_item_draw(c, a.w(0), a.w(1))?))
}

fn a_message_page_ctor(c: &mut Cpu) {
    adapt(c, e_message_page_ctor)
}

fn e_message_page_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_message_page_ctor(c, a.w(0))?))
}

fn a_message_page_ctor_2(c: &mut Cpu) {
    adapt(c, e_message_page_ctor_2)
}

fn e_message_page_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_message_page_ctor_2(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_world_create_dead_node(c: &mut Cpu) {
    adapt(c, e_world_create_dead_node)
}

fn e_world_create_dead_node(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_create_dead_node(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// MenuSysGroupItem_HandleInput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_group_item_handle_input(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cfa08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_group_item_handle_input)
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
        let r = menu_sys_group_item_handle_input(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysColorItem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_color_item_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d02b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_color_item_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = menu_sys_color_item_ctor(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysVectorLabelItem_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vector_label_item_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d03f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vector_label_item_ctor)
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
        let r = menu_sys_vector_label_item_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_f928,
        a_group_item_remove_item,
        "MenuSysGroupItem_RemoveItem",
    ),
    (0x002c_f948, a_group_item_reset, "MenuSysGroupItem_Reset"),
    (
        0x002c_f988,
        a_group_item_set_header_item,
        "MenuSysGroupItem_SetHeaderItem",
    ),
    (
        0x002c_fa08,
        a_group_item_handle_input,
        "MenuSysGroupItem_HandleInput",
    ),
    (0x002c_faf8, a_group_item_v09, "MenuSysGroupItem_v09"),
    (0x002c_fef8, a_group_item_on_blur, "MenuSysGroupItem_OnBlur"),
    (
        0x002c_ff80,
        a_color_swatch_item_is_selectable,
        "MenuSysColorSwatchItem_IsSelectable",
    ),
    (
        0x002d_0008,
        a_color_swatch_item_draw,
        "MenuSysColorSwatchItem_Draw",
    ),
    (0x002d_02b0, a_color_item_ctor, "MenuSysColorItem_ctor"),
    (
        0x002d_03d0,
        a_color_item_handle_input,
        "MenuSysColorItem_HandleInput",
    ),
    (
        0x002d_03f0,
        a_vector_label_item_ctor,
        "MenuSysVectorLabelItem_ctor",
    ),
    (
        0x002d_0448,
        a_vector_label_item_is_selectable,
        "MenuSysVectorLabelItem_IsSelectable",
    ),
    (0x002d_05a8, a_vector_item_ctor, "MenuSysVectorItem_ctor"),
    (
        0x002d_06e8,
        a_vector_item_handle_input,
        "MenuSysVectorItem_HandleInput",
    ),
    (0x002d_0808, a_point2d_item_ctor, "MenuSysPoint2DItem_ctor"),
    (
        0x002d_0908,
        a_point2d_item_handle_input,
        "MenuSysPoint2DItem_HandleInput",
    ),
    (0x002d_0ef8, a_point2d_item_draw, "MenuSysPoint2DItem_Draw"),
    (0x002d_1740, a_message_page_ctor, "MenuSysMessagePage_ctor"),
    (
        0x002d_17f0,
        a_message_page_ctor_2,
        "MenuSysMessagePage_ctor_2",
    ),
    (
        0x002d_1cc0,
        a_world_create_dead_node,
        "World_CreateDeadNode",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as TEST_SP};

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6100;
    /// The gate of this file's fakes and their counters.
    const GATE: u32 = DATA + 0x5f00;
    const MAGIC: u32 = 0x6d39_6d39;
    /// Plain fakes' call counter; scripted fakes' counters.
    const CNT: u32 = DATA + 0x5f04;
    const CODE_N: u32 = DATA + 0x5f08;
    const DIS_N: u32 = DATA + 0x5f0c;
    const SEL_N: u32 = DATA + 0x5f10;
    const AX_N: u32 = DATA + 0x5f14;
    /// The snapshot log's fill pointer (0: empty) and its start.
    const SNAP_P: u32 = DATA + 0x5f18;
    const SNAP: u32 = DATA + 0x20_0000;
    /// The selection `nextFocus` / `prevFocus` leave in the page.
    const SEL_AFTER: u32 = DATA + 0x5f40;
    /// The scripts: key codes, the lock flag, the focused item, the axis floats (16 words each).
    const CODE_SCR: u32 = DATA + 0x5e00;
    const DIS_SCR: u32 = DATA + 0x5e40;
    const SEL_SCR: u32 = DATA + 0x5e80;
    const AX_SCR: u32 = DATA + 0x5ec0;

    /// The group / graph / colour / vector item (big enough for the colour and vector items),
    /// the page (`menu`), its vtable, the item vtable, the other items, the menu system, the
    /// font, the points, the rectangle and a colour.
    const ITEM: u32 = DATA + 0x8000;
    const PAGE: u32 = DATA + 0x9000;
    const PVT: u32 = DATA + 0x9400;
    const IVT: u32 = DATA + 0x9500;
    const OTHER: u32 = DATA + 0x9800;
    const SYS: u32 = DATA + 0xa000;
    const FONT: u32 = DATA + 0xa200;
    const POINTS: u32 = DATA + 0xa800;
    const RECT: u32 = DATA + 0xaa00;
    const COLOR: u32 = DATA + 0xab00;
    /// The graphics manager, its vtable object, the draw-state stack top, the line renderer and
    /// its vtable.
    const GM: u32 = DATA + 0x10000;
    const GVT: u32 = DATA + 0x12000;
    const TOP: u32 = DATA + 0x12800;
    const LINES: u32 = DATA + 0x13000;
    const LVT: u32 = DATA + 0x15000;
    /// The stand-ins for `RenderTriStrip` and the line draw (functions this file hooks).
    const TRI_FN: u32 = 0x002d_39f8;
    const LINE_FN: u32 = 0x002c_d3f0;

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
        if r.next_u32() % 9 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 10) as usize].to_bits()
        }
    }

    /// An ordinary float in -300..300.
    fn nf(r: &mut Rng) -> u32 {
        let v = (r.next_u32() % 6001) as f32 / 10.0 - 300.0;
        v.to_bits()
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for i in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * i, v);
        }
    }

    /// Boundary run: a scrambled machine at `entry` with a zeroed stack window, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6d39_0000 ^ entry as u64, 0);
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

    fn next(c: &mut Cpu, counter: u32) -> u32 {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n + 1);
        n
    }

    /// Plain callees: answer a value that depends on the call index only.
    macro_rules! plain_fakes {
        ($(($name:ident, $m:ident, $gen:ident)),* $(,)?) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let n = next(c, CNT);
                answer(c, 0x0080_0000 + (fakes::mix(n as u64 + 77) & 0x3fff0) as u32);
            })*
        };
    }

    plain_fakes!(
        (f_item_ctor, s09, f_002ca258__generated),
        (f_item_handle_input, s09, f_002ca2b0__generated),
        (f_item_on_blur, s09, f_002ca370__generated),
        (f_item_draw_row, s09, f_002ca988__generated),
        (f_page_ctor, s09, f_002caa58__generated),
        (f_page_validate, s09, f_002caab0__generated),
        (f_page_insert_item, s09, f_002cbcc8__generated),
        (f_page_remove_item, s09, f_002cbd50__generated),
        (f_page_remove_all, s09, f_002cbe10__generated),
        (f_page_set_selection, s09, f_002cbe68__generated),
        (f_page_on_deactivate, s09, f_002cbfd0__generated),
        (f_back_item_ctor, s09, f_002ccdf0__generated),
        (f_label_item_ctor, s09, f_002cd2a0__generated),
        (f_spacer_item_ctor, s09, f_002cd350__generated),
        (f_float_item_ctor_2, s09, f_002cdce8__generated),
        (f_format_value, s09, f_002cdfd8__generated),
        (f_channel_item_ctor, s09, f_002ced20__generated),
        (f_group_ctor_2, s09, f_002cf860__generated),
        (f_group_add_item, s09, f_002cf908__generated),
        (f_group_handle_input, s09, f_002cfa08__generated),
        (f_swatch_ctor, s09, f_002cff28__generated),
        (f_vector_label_ctor, s09, f_002d03f0__generated),
        (f_dead_node, s10, f_002fc2c0__generated),
        (f_draw_text, s12, f_00391cb0__generated),
        (f_str_concat_lit, s10, f_00318630__generated),
        (f_str_concat, s10, f_003185c8__generated),
        (f_str_destroy, s10, f_00318260__generated),
    );

    /// Scripted callees: the n-th call answers word `n % 16` of the callee's script.
    macro_rules! scripted_fakes {
        ($(($name:ident, $gen:ident, $n:ident, $scr:ident)),* $(,)?) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let n = next(c, $n);
                let v = c.bus.read32($scr + 4 * (n % 16));
                answer(c, v);
            })*
        };
    }

    scripted_fakes!(
        (f_item_is_disabled, f_002ca3b0__generated, DIS_N, DIS_SCR),
        (
            f_item_get_input_code,
            f_002ca3e8__generated,
            CODE_N,
            CODE_SCR
        ),
        (
            f_page_get_selected_item,
            f_002cbf30__generated,
            SEL_N,
            SEL_SCR
        ),
    );

    /// `nextFocus` / `prevFocus`: leave the selection the fixture chose in the page (`a0`, its
    /// selection at `+4`).
    macro_rules! select_fakes {
        ($(($name:ident, $gen:ident)),* $(,)?) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let page = c.g[A0][0] as u32;
                let v = c.bus.read32(SEL_AFTER);
                c.bus.write32(page + 4, v);
                answer(c, 0x2222);
            })*
        };
    }

    select_fakes!(
        (f_page_select_next, f_002cab08__generated),
        (f_page_select_prev, f_002cabe0__generated),
    );

    /// The axis getters: the n-th call (of the four together) leaves word `n % 16` of the axis
    /// script in `f0`.
    macro_rules! axis_fakes {
        ($(($name:ident, $gen:ident)),* $(,)?) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let n = next(c, AX_N);
                c.f[0] = c.bus.read32(AX_SCR + 4 * (n % 16));
                answer(c, 0);
            })*
        };
    }

    axis_fakes!(
        (f_axis_left, f_002ca408__generated),
        (f_axis_right, f_002ca428__generated),
        (f_axis_up, f_002ca448__generated),
        (f_axis_down, f_002ca468__generated),
    );

    /// Append `offsets` (words from `base`) to the snapshot log, after a tag.
    fn snapshot(c: &mut Cpu, tag: u32, base: u32, offsets: &[u32]) {
        let mut p = c.bus.read32(SNAP_P);
        if p == 0 {
            p = SNAP;
        }
        c.bus.write32(p, tag);
        p += 4;
        for &o in offsets {
            let v = c.bus.read32(base.wrapping_add(o));
            c.bus.write32(p, v);
            p += 4;
        }
        c.bus.write32(SNAP_P, p);
    }

    /// The vertex words the draws write (`+0` / `+4` only for the swatch), `n` vertices.
    fn vertex_words(n: u32, with_uv: bool) -> Vec<u32> {
        let mut o = vec![];
        for k in 0..n {
            let b = 0x30 * k;
            if with_uv {
                o.extend([b, b + 4]);
            }
            o.extend([b + 8, b + 0x10, b + 0x14, b + 0x18, b + 0x1c]);
            o.extend([b + 0x20, b + 0x24, b + 0x28, b + 0x2c]);
        }
        o
    }

    /// `RenderTriStrip` stand-in: logs the four vertices (`a2`).
    fn f_tri(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.g[A2][0] as u32;
        let words = vertex_words(4, true);
        snapshot(c, 0x7472_6931, v, &words);
        answer(c, 0x5151);
    }

    /// The line draw stand-in: logs the two vertices (`a2`).
    fn f_line(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.g[A2][0] as u32;
        let words = vertex_words(2, false);
        snapshot(c, 0x6c69_6e31, v, &words);
        answer(c, 0x5252);
    }

    /// `drawTexturedScreenQuad`: logs the rectangle, the window and the vertex colours the caller
    /// set (it does not write the rest).
    fn f_quad(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (v, r, t) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        snapshot(c, 0x7175_6431, r, &[0, 4, 8, 0xc]);
        snapshot(c, 0x7175_6432, t, &[0, 4, 8, 0xc]);
        let mut o = vec![];
        for k in 0..4 {
            let b = 0x30 * k;
            o.extend([b + 8, b + 0x10, b + 0x14, b + 0x18, b + 0x1c]);
        }
        snapshot(c, 0x7175_6433, v, &o);
        answer(c, 0x5353);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    macro_rules! slots {
        ($(($m:ident, $slot:ident, $f:ident)),* $(,)?) => {
            fn arm(c: &mut Cpu) {
                let slots: Vec<(u32, fn(&mut Cpu))> = vec![
                    $((ssx3_game_base::ports::named(stringify!(ssx3_ee::$m::$slot)), $f as fn(&mut Cpu))),*
                ];
                for (slot, f) in slots {
                    hook(slot, f);
                }
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    slots!(
        (s09, OVERRIDE_002CA258, f_item_ctor),
        (s09, OVERRIDE_002CA2B0, f_item_handle_input),
        (s09, OVERRIDE_002CA370, f_item_on_blur),
        (s09, OVERRIDE_002CA988, f_item_draw_row),
        (s09, OVERRIDE_002CAA58, f_page_ctor),
        (s09, OVERRIDE_002CAAB0, f_page_validate),
        (s09, OVERRIDE_002CAB08, f_page_select_next),
        (s09, OVERRIDE_002CABE0, f_page_select_prev),
        (s09, OVERRIDE_002CBCC8, f_page_insert_item),
        (s09, OVERRIDE_002CBD50, f_page_remove_item),
        (s09, OVERRIDE_002CBE10, f_page_remove_all),
        (s09, OVERRIDE_002CBE68, f_page_set_selection),
        (s09, OVERRIDE_002CBFD0, f_page_on_deactivate),
        (s09, OVERRIDE_002CCDF0, f_back_item_ctor),
        (s09, OVERRIDE_002CD2A0, f_label_item_ctor),
        (s09, OVERRIDE_002CD350, f_spacer_item_ctor),
        (s09, OVERRIDE_002CDCE8, f_float_item_ctor_2),
        (s09, OVERRIDE_002CDFD8, f_format_value),
        (s09, OVERRIDE_002CED20, f_channel_item_ctor),
        (s09, OVERRIDE_002CF860, f_group_ctor_2),
        (s09, OVERRIDE_002CF908, f_group_add_item),
        (s09, OVERRIDE_002CFA08, f_group_handle_input),
        (s09, OVERRIDE_002CFF28, f_swatch_ctor),
        (s09, OVERRIDE_002D03F0, f_vector_label_ctor),
        (s10, OVERRIDE_002FC2C0, f_dead_node),
        (s12, OVERRIDE_00391CB0, f_draw_text),
        (s10, OVERRIDE_00318630, f_str_concat_lit),
        (s10, OVERRIDE_003185C8, f_str_concat),
        (s10, OVERRIDE_00318260, f_str_destroy),
        (s09, OVERRIDE_002CA3B0, f_item_is_disabled),
        (s09, OVERRIDE_002CA3E8, f_item_get_input_code),
        (s09, OVERRIDE_002CBF30, f_page_get_selected_item),
        (s09, OVERRIDE_002CA408, f_axis_left),
        (s09, OVERRIDE_002CA428, f_axis_right),
        (s09, OVERRIDE_002CA448, f_axis_up),
        (s09, OVERRIDE_002CA468, f_axis_down),
        (s09, OVERRIDE_002D39F8, f_tri),
        (s09, OVERRIDE_002CD3F0, f_line),
        (s09, OVERRIDE_002CB350, f_quad),
    );

    /// A vtable slot `{delta, fn}` at `vt + 8 * slot`.
    fn put_slot(c: &mut Cpu, vt: u32, slot: u32, delta: u16, f: u32) {
        c.bus.write16(vt + 8 * slot, delta);
        c.bus.write32(vt + 8 * slot + 4, f);
    }

    /// The script words 0..16 of a callee, drawn from `of`.
    fn script(c: &mut Cpu, r: &mut Rng, at: u32, of: &[u32]) {
        for i in 0..16 {
            let v = pick(r, of);
            put32(c, at + 4 * i, v);
        }
    }

    /// The menu world: a page (menu system with a font, a vtable with fake slots 3, 4 and 9),
    /// the item vtable (input = the scripted key getter), the graphics manager with its vtable
    /// (the stand-ins in slot 71 and in the line renderer's slot 73), the colours and constants
    /// of the draws and the globals.
    fn world(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put_slot(c, PVT, VT_PAGE_FORWARD, 0x10, FAKE + 0x10);
        put_slot(c, PVT, VT_PAGE_CHANGED, 0x20, FAKE + 0x20);
        put_slot(c, PVT, VT_PAGE_DRAW_ROW, 8, FAKE + 0x30);
        put_slot(c, IVT, VT_INPUT, 0x8, ITEM_GET_INPUT_CODE);
        put32(c, PAGE + PG_VTABLE, PVT);
        put32(c, PAGE + PG_SYS, SYS);
        put32(c, SYS + SYS_FONT, FONT);
        let h = pick(r, &[8, 12, 16, 0x7fff_ffff]);
        put32(c, FONT + FONT_HEIGHT, h);
        let s = nf(r);
        put32(c, FONT + FONT_SCALE_Y, s);
        fill(c, r, FONT + 0x20, 4);
        // The graphics manager.
        put32(c, GRMAN_PTR, GM);
        put32(c, GM + GM_TOP, TOP);
        put32(c, GM + GM_VTABLE, GVT);
        put_slot(c, GVT, GM_RENDER_TRI_STRIP, 0x20, TRI_FN);
        put32(c, TOP + 4, r.next_u32());
        put32(c, TOP + 8, r.next_u32());
        put32(c, TOP + 0x10, r.next_u32());
        put32(c, GAME_GP + GP_LINES, LINES);
        put32(c, LINES + GM_VTABLE, LVT);
        put_slot(c, LVT, LINES_DRAW, 0x30, LINE_FN);
        // The constants.
        let step = 0.008333334f32.to_bits();
        put32(c, GAME_GP - GP_STEP_Y, step);
        put32(c, GAME_GP - GP_STEP_X, step);
        for a in [
            COLOR_FOCUSED,
            COLOR_IDLE,
            COLOR_BACKGROUND,
            COLOR_ZERO_LINE,
            COLOR_LINE,
            COLOR_CURSOR,
        ] {
            for k in 0..4 {
                let v = pick(r, &[0, 0x3f80_0000, 0x3f00_0000, 0x3e80_0000, 0x3f40_0000]);
                put32(c, a + 4 * k, v);
            }
        }
    }

    // --- The group item. -------------------------------------------------------------------------

    /// A group whose page embedded at `+0x18` has `n` items (the rest random).
    fn group(c: &mut Cpu, r: &mut Rng, n: u32) {
        world(c, r);
        fill(c, r, ITEM + 4, 0x20);
        put32(c, ITEM + GI_PAGE, n);
        for i in 0..8 {
            put32(c, ITEM + GI_PAGE_ITEMS + 4 * i, OTHER + 0x40 * i);
            put32(c, OTHER + 0x40 * i + IT_VTABLE, IVT);
        }
        let sel = if n == 0 { 0 } else { r.next_u32() % n };
        put32(c, ITEM + GI_PAGE_SELECTED, sel);
    }

    #[test]
    fn group_item_remove_item_boundary() {
        store_v0!(t, a_group_item_remove_item);
        run(t, 0x002c_f928, SEEDS, &|c, r, _| {
            group(c, r, 3);
            let i = r.next_u32();
            args(c, &[ITEM, i]);
        });
    }

    /// With and without a header (zero or not).
    #[test]
    fn group_item_reset_boundary() {
        store_v0!(t, a_group_item_reset);
        run(t, 0x002c_f948, SEEDS, &|c, r, _| {
            group(c, r, 3);
            let h = pick(r, &[0, OTHER, 0x1234]);
            put32(c, ITEM + GI_HEADER, h);
            args(c, &[ITEM]);
        });
    }

    /// The old header at each position of the page, absent, header zero, and an empty page.
    #[test]
    fn group_item_set_header_item_boundary() {
        store_v0!(t, a_group_item_set_header_item);
        run(t, 0x002c_f988, SEEDS, &|c, r, _| {
            let n = r.next_u32() % 5;
            group(c, r, n);
            let h = match r.next_u32() % 4 {
                0 => 0,
                1 => 0x7777,
                _ if n > 0 => OTHER + 0x40 * (r.next_u32() % n),
                _ => OTHER,
            };
            put32(c, ITEM + GI_HEADER, h);
            let new = r.next_u32();
            args(c, &[ITEM, new]);
        });
    }

    /// Keys 3 and 4 (the focused item's input slot answers the scripted key) with both outcomes
    /// of the move (the selection `nextFocus` / `prevFocus` leave is random: forward, back or
    /// equal), a locked group or not, other keys.
    #[test]
    fn group_item_handle_input_boundary() {
        store_v0!(t, a_group_item_handle_input);
        run(t, 0x002c_fa08, SEEDS * 3, &|c, r, _| {
            let n = 1 + r.next_u32() % 6;
            group(c, r, n);
            script(c, r, DIS_SCR, &[0, 0, 1]);
            script(c, r, CODE_SCR, &[3, 4, 3, 4, 0, 1, 7, 9]);
            let after = r.next_u32() % n;
            put32(c, SEL_AFTER, after);
            args(c, &[ITEM]);
        });
    }

    #[test]
    fn group_item_v09_boundary() {
        store_v0!(t, a_group_item_v09);
        run(t, 0x002c_faf8, SEEDS, &|c, r, _| {
            world(c, r);
            // `*this` is the owner (the page).
            put32(c, ITEM, PAGE);
            let (a1, a2) = (r.next_u32(), r.next_u32());
            args(c, &[ITEM, a1, a2]);
        });
    }

    #[test]
    fn group_item_on_blur_boundary() {
        store_v0!(t, a_group_item_on_blur);
        run(t, 0x002c_fef8, SEEDS, &|c, r, _| {
            group(c, r, 2);
            args(c, &[ITEM]);
        });
    }

    // --- The colour swatch and colour item. ------------------------------------------------------

    #[test]
    fn color_swatch_item_is_selectable_boundary() {
        store_v0!(t, a_color_swatch_item_is_selectable);
        run(t, 0x002c_ff80, SEEDS / 5, &|c, r, _| {
            fill(c, r, ITEM, 4);
            args(c, &[ITEM]);
        });
    }

    /// Opaque (alpha exactly 1.0) and translucent colours, rectangles of ordinary floats; the
    /// vertices handed to `RenderTriStrip` are logged.
    #[test]
    fn color_swatch_item_draw_boundary() {
        store_v0!(t, a_color_swatch_item_draw);
        run(t, 0x002d_0008, SEEDS, &|c, r, _| {
            world(c, r);
            put32(c, ITEM + SW_COLOR, COLOR);
            put32(c, ITEM + SW_TEXT, 0x4444);
            for k in 0..4 {
                let v = if k == 0 && r.next_u32() % 2 == 0 {
                    ONE
                } else {
                    pick(
                        r,
                        &[
                            0,
                            0x3f00_0000,
                            0x3f80_0000,
                            0x3e80_0000,
                            0xbf80_0000,
                            0x4000_0000,
                        ],
                    )
                };
                put32(c, COLOR + 4 * k, v);
            }
            for k in 0..4 {
                let v = nf(r);
                put32(c, RECT + 4 * k, v);
            }
            args(c, &[ITEM, RECT]);
        });
    }

    /// The four channel items and the swatch are built and added in order; `name`, `title`
    /// and the adjust pointer are random.
    #[test]
    fn color_item_ctor_boundary() {
        store_v0!(t, a_color_item_ctor);
        run(t, 0x002d_02b0, SEEDS, &|c, r, _| {
            world(c, r);
            fill(c, r, ITEM, 8);
            let (name, title, adjust) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[ITEM, name, title, adjust]);
        });
    }

    #[test]
    fn color_item_handle_input_boundary() {
        store_v0!(t, a_color_item_handle_input);
        run(t, 0x002d_03d0, SEEDS / 3, &|c, r, _| {
            world(c, r);
            args(c, &[ITEM]);
        });
    }

    // --- The vector label and vector item. -------------------------------------------------------

    #[test]
    fn vector_label_item_ctor_boundary() {
        store_v0!(t, a_vector_label_item_ctor);
        run(t, 0x002d_03f0, SEEDS, &|c, r, _| {
            world(c, r);
            fill(c, r, ITEM, 8);
            let (caption, vector) = (r.next_u32(), r.next_u32());
            args(c, &[ITEM, caption, vector]);
        });
    }

    #[test]
    fn vector_label_item_is_selectable_boundary() {
        store_v0!(t, a_vector_label_item_is_selectable);
        run(t, 0x002d_0448, SEEDS / 5, &|c, r, _| {
            fill(c, r, ITEM, 4);
            args(c, &[ITEM]);
        });
    }

    /// The bounds come in `f12` / `f13` (random floats); the three editors get them each time.
    #[test]
    fn vector_item_ctor_boundary() {
        store_v0!(t, a_vector_item_ctor);
        run(t, 0x002d_05a8, SEEDS, &|c, r, _| {
            world(c, r);
            fill(c, r, ITEM + 0x5a0, 0x40);
            let (name, values, caption) = (r.next_u32(), r.next_u32() & !3, r.next_u32());
            c.f[12] = rf(r);
            c.f[13] = rf(r);
            args(c, &[ITEM, name, values, caption]);
        });
    }

    /// The editors' value pointers, scales and offsets; the normalise flag off and on; vectors of
    /// length zero (all values zero with zero offsets) and of ordinary floats.
    #[test]
    fn vector_item_handle_input_boundary() {
        store_v0!(t, a_vector_item_handle_input);
        run(t, 0x002d_06e8, SEEDS * 2, &|c, r, _| {
            world(c, r);
            let flag = pick(r, &[0, 1, 1, 1, 5]);
            put32(c, ITEM + VI_NORMALIZE, flag);
            let zero = r.next_u32() % 4 == 0;
            for (k, off) in VI_EDITOR.into_iter().enumerate() {
                let value = POINTS + 0x10 * k as u32;
                put32(c, ITEM + off + ED_VALUE_PTR, value);
                let (scale, offset, v) = if zero {
                    (nf(r), 0, 0)
                } else {
                    (nf(r), nf(r), nf(r))
                };
                put32(c, ITEM + off + ED_SCALE, scale);
                put32(c, ITEM + off + ED_OFFSET, offset);
                put32(c, value, v);
            }
            args(c, &[ITEM]);
        });
    }

    // --- The graph item. -------------------------------------------------------------------------

    /// Bounds at aligned and unaligned pointers (the old body copies with `ldl/ldr`); the other
    /// arguments random.
    #[test]
    fn point2d_item_ctor_boundary() {
        store_v0!(t, a_point2d_item_ctor);
        run(t, 0x002d_0808, SEEDS, &|c, r, _| {
            world(c, r);
            fill(c, r, ITEM, 0x20);
            fill(c, r, POINTS, 8);
            let min = POINTS + pick(r, &[0, 4, 1, 3, 6]);
            let max = POINTS + 0x10 + pick(r, &[0, 4, 2, 5, 7]);
            let a: Vec<u32> = (0..5).map(|_| r.next_u32()).collect();
            args(c, &[ITEM, a[0], a[1], a[2], a[3], a[4], min, max]);
        });
    }

    /// A graph with `n` points in a range, the selected point and the edit state random.
    fn graph(c: &mut Cpu, r: &mut Rng, n: u32) {
        world(c, r);
        put32(c, ITEM + P2_MENU, PAGE);
        put32(c, ITEM + P2_COUNT, n);
        put32(c, ITEM + P2_CUR, r.next_u32() % n);
        put32(c, ITEM + P2_POINTS, POINTS);
        let locks = [0, 0, 0, 0xffff_ffff, 1, 2, 4];
        put32(c, ITEM + P2_LOCK_X, pick(r, &locks));
        put32(c, ITEM + P2_LOCK_Y, pick(r, &locks));
        put32(
            c,
            ITEM + P2_SLOPE,
            pick(r, &[0, 1, 0xffff_ffff, 5, 0xffff_fff0]),
        );
        put32(c, ITEM + P2_EDITING, pick(r, &[0, 1, 1, 1, 1]));
        put32(c, ITEM + P2_LABEL, 0x5555);
        for off in [P2_MIN_X, P2_MAX_X, P2_MIN_Y, P2_MAX_Y] {
            let v = nf(r);
            put32(c, ITEM + off, v);
        }
        for i in 0..n {
            let (x, y) = (nf(r), nf(r));
            put32(c, POINTS + 8 * i, x);
            put32(c, POINTS + 8 * i + 4, y);
        }
    }

    /// Locked item; the select key toggling; back and cancel; left and right moves at both ends
    /// of the points; the base's input outside editing; axes zero and not, locks, slope rules
    /// (the key codes, the lock answers and the axes are scripted per call).
    #[test]
    fn point2d_item_handle_input_boundary() {
        store_v0!(t, a_point2d_item_handle_input);
        run(t, 0x002d_0908, SEEDS * 3, &|c, r, _| {
            let n = 1 + r.next_u32() % 5;
            graph(c, r, n);
            script(c, r, DIS_SCR, &[0, 0, 0, 0, 0, 1]);
            script(c, r, CODE_SCR, &[6, 8, 7, 4, 5, 4, 5, 0, 1, 5, 4]);
            let axes = [
                0,
                0,
                ONE,
                0x4000_0000,
                0xbf80_0000,
                0x3f00_0000,
                0x4120_0000,
            ];
            script(c, r, AX_SCR, &axes);
            args(c, &[ITEM]);
        });
    }

    /// Focused or not (the selected-item script), editing or not, one point to several, the
    /// zero line (the y range straddling zero or not), the cursor; the vertices, quads and
    /// windows handed to the callees go to the snapshot log.
    #[test]
    fn point2d_item_draw_boundary() {
        store_v0!(t, a_point2d_item_draw);
        run(t, 0x002d_0ef8, SEEDS * 3, &|c, r, _| {
            let n = 1 + r.next_u32() % 5;
            graph(c, r, n);
            script(c, r, SEL_SCR, &[ITEM, ITEM, 0x1111]);
            // Ranges that straddle zero, are positive or negative, and start at zero.
            let (min_y, max_y) = match r.next_u32() % 4 {
                0 => (0.0f32, 4.0f32),
                1 => (-3.0, 5.0),
                2 => (-6.0, -2.0),
                _ => (2.0, 9.0),
            };
            put32(c, ITEM + P2_MIN_Y, min_y.to_bits());
            put32(c, ITEM + P2_MAX_Y, max_y.to_bits());
            put32(c, ITEM + P2_MIN_X, (-5.0f32).to_bits());
            put32(c, ITEM + P2_MAX_X, 7.0f32.to_bits());
            for k in 0..4 {
                let v = nf(r);
                put32(c, RECT + 4 * k, v);
            }
            put32(
                c,
                RECT + 0xc,
                (50.0 + (r.next_u32() % 100) as f32).to_bits(),
            );
            args(c, &[ITEM, RECT]);
        });
    }

    // --- The message pages and the dead-node forwarder. ------------------------------------------

    #[test]
    fn message_page_ctor_boundary() {
        store_v0!(t, a_message_page_ctor);
        run(t, 0x002d_1740, SEEDS, &|c, r, _| {
            world(c, r);
            fill(c, r, ITEM, 8);
            args(c, &[ITEM]);
        });
    }

    #[test]
    fn message_page_ctor_2_boundary() {
        store_v0!(t, a_message_page_ctor_2);
        run(t, 0x002d_17f0, SEEDS, &|c, r, _| {
            world(c, r);
            fill(c, r, ITEM, 8);
            let (name, flag) = (r.next_u32(), r.next_u32());
            args(c, &[ITEM, name, flag]);
        });
    }

    #[test]
    fn world_create_dead_node_boundary() {
        store_v0!(t, a_world_create_dead_node);
        run(t, 0x002d_1cc0, SEEDS / 3, &|c, r, _| {
            world(c, r);
            let a: Vec<u32> = (0..4).map(|_| r.next_u32()).collect();
            args(c, &[a[0], a[1], a[2], a[3]]);
        });
    }
}
