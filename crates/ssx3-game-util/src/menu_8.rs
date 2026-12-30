//! `src/util/menu.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-util-menu-8`): the integer, float, angle ("range"), name-entry, colour channel and
//! expanding group items: their constructors and input handlers, the name-entry and colour channel
//! measure and draw, `MenuSys_FormatFloat` (`prettyFloat`) and the group's page thunks.
//!
//! State stays in guest RAM where the register-level code still reads it, through named offsets.
//! The slider items share the base item (owner `+0`, vtable `+0x10`), a value pointer (`+0x18`) and
//! limits; the repeat counter, the direction and the carried fraction sit at different offsets in
//! each class. The owner's page vtable slot 4 is the "changed" notification.
//!
//! Calls into code that is still register-level (`gcall` by address, same-unit calls included) pass
//! the registers the old bodies leave set for a callee that reads them; the argument registers a
//! callee ignores (`a2`/`a3` of the axis queries, of the page's slot 4, ...) are not reproduced.
//!
//! Floats go through [`FpuF32`] in the old operation order (the compares also latch the FCC bit).
//! The stick values, the repeat acceleration and the clamps follow the old bodies' operation order
//! exactly: `0.1f` dead zone, `n * n / 0x120` (integer) or `n * n * c` (float) acceleration, the
//! modifier divisors 1 / 20 / 5 / 50.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the delay loops (the cursor quad
//! of the name entry, the group constructor's countdown), stack frames, saved registers, the
//! scratch values the old bodies left in registers. Buffers a callee fills or reads (texts, string
//! objects, measured rectangles, vertex quads) are lent guest memory
//! ([`ssx3_game_base::scratch::lend`]); the colour channel's rectangle, colour and bar copies are
//! Rust values. The fourth word of a vertex header is a stale stack word in the old body and stays
//! unwritten (or copied from vertex 0, as the old body does) here.

use crate::abi::{arg, c_lt_s, div, mult, set_fcc, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `MenuSysItem_MeasureRow(out, item, a2, a3, t0)`.
const ITEM_MEASURE_ROW: u32 = 0x002c_a4c8;
/// `strcat`, `strcpy`, `strlen`.
const STRCAT: u32 = 0x0041_62d0;
/// `logf`.
const LOGF: u32 = 0x0040_da10;
/// `__extendsfdf2`: the float in `f12`, the double in `v0` (64 bits).
const EXTEND_FLOAT: u32 = 0x0041_3af8;
/// `sprintf`.
const SPRINTF: u32 = 0x0041_7828;
/// `cBXString::printf(str, fmt, double)`, the copy constructor and the destructor.
const CBX_FORMAT: u32 = 0x0031_94a8;
const CBX_COPY: u32 = 0x0031_7fe8;
const CBX_DTOR: u32 = 0x0031_8260;
/// `Font_MeasureText(font, text, 0, 0)` with the font's two floats in `f12` / `f13`: the width in
/// `f0`.
const FONT_MEASURE_TEXT: u32 = 0x0039_1fb0;
/// `Font_DrawText(font, text)` with the position in `f12` / `f13`.
const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;

// --- Guest data. -------------------------------------------------------------------------------

// A menu item and its page (the owner), the menu system, the font.
const IT_OWNER: u32 = 0x0;
const IT_VTABLE: u32 = 0x10;
const IT_F14: u32 = 0x14;
const IT_F18: u32 = 0x18;
const IT_F1C: u32 = 0x1c;
const IT_F1D: u32 = 0x1d;
const IT_F20: u32 = 0x20;
const IT_F24: u32 = 0x24;
const IT_F28: u32 = 0x28;
const IT_F2C: u32 = 0x2c;
const IT_F30: u32 = 0x30;
const PG_SYS: u32 = 0x124;
const PG_VTABLE: u32 = 0x12c;
const SY_FONT: u32 = 0x58;
/// The page vtable's slots: the "changed" notification, the row box with a colour pointer, the row
/// box with a flag.
const PVT_ACTION: u32 = 4;
const VT_DRAW_BOX: u32 = 8;
const VT_DRAW_BOX_FLAG: u32 = 9;
/// The font's integer line height, y scale, and the two floats `Font_MeasureText` takes; its shadow
/// offset (two floats) and colour (four).
#[cfg(test)]
const FONT_LINE: u32 = 0x14;
#[cfg(test)]
const FONT_SCALE: u32 = 0x34;
#[cfg(test)]
const FONT_ARG0: u32 = 0x38;
#[cfg(test)]
const FONT_ARG1: u32 = 0x3c;

// The class vtables.
const INT_VTABLE: u32 = 0x0048_6bb0;
const FLOAT_VTABLE: u32 = 0x0048_6b60;
const RANGE_VTABLE: u32 = 0x0048_6b10;
const GROUP_VTABLE: u32 = 0x0048_69b8;
const GROUP_PAGE_VTABLE: u32 = 0x0048_6a18;

// The group item: the header item (`+0x14`), the page it holds (`+0x18`), the page's own id slot
// (`+0x144`), the back pointer (`+0x148`), and the forwarded object (`+0x130`).
const GR_HEADER: u32 = 0x14;
const GR_PAGE: u32 = 0x18;
const GR_PAGE_ID: u32 = 0x144;
const GR_SELF: u32 = 0x148;
const GR_FORWARD: u32 = 0x130;

// The name entry item: the text (15 characters and a terminator from `+0x18`), the cursor.
const TE_TEXT: u32 = 0x18;
const TE_CURSOR: u32 = 0x28;
/// The text edit item's `_` (the caret) (`0x4a39d0`).
const UNDERSCORE: u32 = 0x004a_39d0;
/// The row box colours of the draw (`D_004D5380`, `D_004D5390`), the text colours (`D_004D53A0`,
/// `D_004D53B0`).
const COLOR_ON: u32 = 0x004d_5380;
const COLOR_OFF: u32 = 0x004d_5390;
const ROW_COLOR_ON: u32 = 0x004d_53a0;
const ROW_COLOR_OFF: u32 = 0x004d_53b0;
/// The colour channel's names (`0x487470`, three string pointers) and formats (`0x486700`,
/// `0x486710`).
const CHANNEL_NAMES: u32 = 0x0048_7470;
const CHANNEL_MEASURE_FORMAT: u32 = 0x0048_6700;
const CHANNEL_DRAW_FORMAT: u32 = 0x0048_6710;
/// The colour channel draw's lent text buffer; the bar's vertices follow it.
const CHANNEL_TEXT: u32 = 0x40;
/// `MenuSys_FormatFloat`'s formats (`0x4a3998` ...).
const FORMAT_BELOW_1: u32 = 0x004a_3998;
const FORMAT_1: u32 = 0x004a_39a0;
const FORMAT_10: u32 = 0x004a_39a8;
const FORMAT_100: u32 = 0x004a_39b0;
const FORMAT_1000: u32 = 0x004a_39b8;
const FORMAT_BIG: u32 = 0x004a_39c0;

// The graphics manager (`GrMan`, `gp - 0x854`).
const GP_GRMAN: u32 = 0x854;
const GM_TOP: u32 = 0xe84;
const GM_VTABLE: u32 = 0x10d8;
const GM_RENDER_TRI_STRIP: u32 = 71;
/// The empty string object word (`gp + 0xda0`).
const GP_EMPTY_STRING: u32 = 0xda0;
/// The log of a value in `MenuSys_FormatFloat` is made an integer with this bias added (`gp - 0x3fc8`).
const GP_LOG_BIAS: u32 = 0x3fc8;

// The slider items' fields (counter, direction, carried fraction), by class.
const I8_COUNT: u32 = 0x20;
const I8_DIR: u32 = 0x24;
const I8_FRAC: u32 = 0x28;
const INT_COUNT: u32 = 0x24;
const INT_DIR: u32 = 0x28;
const INT_FRAC: u32 = 0x2c;
const FLOAT_COUNT: u32 = 0x2c;
const FLOAT_DIR: u32 = 0x30;
const RANGE_COUNT: u32 = 0x24;
const RANGE_DIR: u32 = 0x28;
const CHANNEL_COUNT: u32 = 0x1c;
const CHANNEL_DIR: u32 = 0x20;

const F_ONE: FpuF32 = FpuF32(0x3f80_0000);
const F_TWO: u32 = 0x4000_0000;
const F_FOUR: FpuF32 = FpuF32(0x4080_0000);
const F_FIVE: FpuF32 = FpuF32(0x40a0_0000);
const F_SIX: FpuF32 = FpuF32(0x40c0_0000);
const F_SEVEN: FpuF32 = FpuF32(0x40e0_0000);
const F_TEN: FpuF32 = FpuF32(0x4120_0000);
const F_TWELVE: FpuF32 = FpuF32(0x4140_0000);
const F_SIXTEEN: FpuF32 = FpuF32(0x4180_0000);
const F_TWENTY: FpuF32 = FpuF32(0x41a0_0000);
const F_FIFTY: FpuF32 = FpuF32(0x4248_0000);
const F_EIGHTY: FpuF32 = FpuF32(0x42a0_0000);
const F_127: FpuF32 = FpuF32(0x42fe_0000);
const F_128: FpuF32 = FpuF32(0x4300_0000);
const F_144: FpuF32 = FpuF32(0x4310_0000);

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

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A call whose fifth argument (`t0`) is set too.
fn gcall5(c: &mut Cpu, f: u32, a: [u32; 4], t0: u32) -> R<u32> {
    c.g[T0][0] = sx(t0);
    gcall(c, f, a)
}

/// Copy 16 bytes between addresses of any alignment (the old bodies' `ldl`/`ldr`, `sdl`/`sdr`
/// pairs: both halves are loaded before the first store).
fn copy16(c: &mut Cpu, dst: u32, src: u32) {
    let w = read_words4(c, src);
    write_words4(c, dst, w);
}

/// The 16 bytes at `src` read byte by byte, as four little-endian words.
fn read_words4(c: &mut Cpu, src: u32) -> [u32; 4] {
    let mut b = [0u8; 16];
    for (i, x) in b.iter_mut().enumerate() {
        *x = c.lbu(src.wrapping_add(i as u32)) as u8;
    }
    [0, 4, 8, 12].map(|k| u32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]))
}

/// Store four words at `dst` byte by byte (little-endian).
fn write_words4(c: &mut Cpu, dst: u32, w: [u32; 4]) {
    for (k, word) in w.iter().enumerate() {
        for (i, x) in word.to_le_bytes().iter().enumerate() {
            c.sb(dst.wrapping_add((4 * k + i) as u32), *x as u64);
        }
    }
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

/// The font of the item's menu system (`owner->MenuSys->font`).
fn point_font(c: &mut Cpu, item: u32) -> u32 {
    let owner = rd32(c, item + IT_OWNER);
    let sys = rd32(c, owner + PG_SYS);
    rd32(c, sys + SY_FONT)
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

/// The width of a text in the item's menu font (the font read again for each call).
fn row_text_width(c: &mut Cpu, item: u32, text: u32) -> R<FpuF32> {
    let font = point_font(c, item);
    measure_text_width(c, font, text)
}

/// Draw one text with the item's menu font at `(x, y)` (`Font_DrawText(font, text)` with the
/// position in `f12` / `f13`).
fn row_draw_text(c: &mut Cpu, item: u32, text: u32, x: FpuF32, y: FpuF32) -> R<()> {
    c.f[12] = x.0;
    c.f[13] = y.0;
    let font = point_font(c, item);
    gcall(c, FONT_DRAW_TEXT, [font, text])?;
    Ok(())
}

/// The owner's "changed" notification (page vtable slot 4) with the item.
fn notify_changed(c: &mut Cpu, item: u32) -> R<()> {
    let owner = rd32(c, item + IT_OWNER);
    gvcall(c, owner, PG_VTABLE, PVT_ACTION, &[item])?;
    Ok(())
}

/// The slider items' stick value: the right axis minus the left one (right asked first).
fn stick(c: &mut Cpu, item: u32) -> R<FpuF32> {
    crate::menu::call_item_get_right_axis(c, item)?;
    let right = FpuF32(c.f[0]);
    crate::menu::call_item_get_left_axis(c, item)?;
    let left = FpuF32(c.f[0]);
    Ok(right - left)
}

/// The direction of a stick value outside the dead zone whose bounds sit at `gp - neg` and
/// `gp - pos` (-1, 0 or 1). The compares leave the FCC bit as the old bodies' last compare.
fn stick_dir(c: &mut Cpu, side: FpuF32, neg: u32, pos: u32) -> i32 {
    let g = gp(c);
    let lo = rdf(c, g.wrapping_sub(neg));
    let le = side.le(lo);
    set_fcc(c, le);
    if !le {
        let hi = rdf(c, g.wrapping_sub(pos));
        let le2 = hi.le(side);
        set_fcc(c, le2);
        if !le2 {
            return 0;
        }
    }
    if c_lt_s(c, side, FpuF32::ZERO) { -1 } else { 1 }
}

/// The step divisor of the modifiers the input handlers read (the queries repeat as the old
/// bodies do): both held 50, slow 20, fine 5, else 1.
fn held_divisor(c: &mut Cpu, item: u32) -> R<FpuF32> {
    if crate::menu::call_item_is_slow_mod_held(c, item)? != 0
        && crate::menu::call_item_is_fine_mod_held(c, item)? != 0
    {
        return Ok(F_FIFTY);
    }
    if crate::menu::call_item_is_slow_mod_held(c, item)? != 0 {
        return Ok(F_TWENTY);
    }
    if crate::menu::call_item_is_fine_mod_held(c, item)? != 0 {
        return Ok(F_FIVE);
    }
    Ok(F_ONE)
}

/// `n * n` (low 32 bits, signed) as the old bodies' `mult`, which also sets LO / HI.
fn square(c: &mut Cpu, n: u32) -> u32 {
    mult(c, n, n)
}

/// `floor` of a float as the old bodies' inline code: truncate, one less when the float is below
/// its truncation (the compare leaves the FCC bit).
fn floor_i32(c: &mut Cpu, x: FpuF32) -> i32 {
    let mut t = FpuF32::from_i32(x.to_i32());
    let lt = x.lt(t);
    set_fcc(c, lt);
    if lt {
        t = t - F_ONE;
    }
    t.to_i32()
}

// --- The integer items. ------------------------------------------------------------------------

/// `int cCharMenuItem::input()` (0x2cd5a0, `MenuSysInt8Item_HandleInput`): the signed-byte slider.
/// After the base `input()` and `isLocked()` (a locked item or a non-zero base result returns the
/// base result), the stick (right minus left) gives a direction outside the +-0.1 dead zone; the
/// held direction counts up (`+0x20`; a new direction resets it, keeps the direction at `+0x24` and
/// seeds the fraction `+0x28` with the direction), the step is `stick * 0.1 * (n * n / 0x120)` over
/// the modifier divisor, added to the fraction; the byte (`*(+0x18)`) becomes the floor of itself
/// plus the fraction, clamped to the bytes `+0x1c` / `+0x1d`, the fraction keeps what the clamp and
/// the floor left, and the owner is notified. Returns the base result.
pub fn menu_sys_int8_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    let r = crate::menu::call_item_handle_input(c, item)?;
    if crate::menu::call_item_is_disabled(c, item)? != 0 || r != 0 {
        return Ok(r);
    }
    let side = stick(c, item)?;
    let dir = stick_dir(c, side, 0x3ff0, 0x3fec);
    if dir as u32 == rd32(c, item + I8_DIR) {
        let n = rd32(c, item + I8_COUNT).wrapping_add(1);
        wr32(c, item + I8_COUNT, n);
    } else {
        wr32(c, item + I8_COUNT, 0);
        wr32(c, item + I8_DIR, dir as u32);
        wr32(c, item + I8_FRAC, FpuF32::from_i32(dir).0);
    }
    if dir == 0 {
        return Ok(r);
    }
    let n = rd32(c, item + I8_COUNT);
    let g = gp(c);
    let tenth = rdf(c, g.wrapping_sub(0x3fe8));
    let sq = square(c, n);
    let (q, _) = div(c, sq, 0x120);
    let side = (side * tenth) * FpuF32::from_i32(q as i32);
    let divisor = held_divisor(c, item)?;
    let side = side.div(divisor);
    let carried = rdf(c, item + I8_FRAC);
    let cell = rd32(c, item + IT_F18);
    let frac = carried + side;
    wr32(c, item + I8_FRAC, frac.0);
    let cur = c.lb(cell) as i64 as i32;
    let x = FpuF32::from_i32(cur) + frac;
    let mut v = floor_i32(c, x);
    let lo = c.lb(item + IT_F1C) as i64 as i32;
    let hi = c.lb(item + IT_F1D) as i64 as i32;
    if v < lo {
        v = lo;
    }
    if hi < v {
        v = hi;
    }
    let rest = frac + FpuF32::from_i32(cur.wrapping_sub(v));
    wr32(c, item + I8_FRAC, rest.0);
    c.sb(cell, v as u32 as u64);
    notify_changed(c, item)?;
    Ok(r)
}

/// The integer items' common field zeroing after the base constructor: the vtable and zero words.
fn int_item_fields(c: &mut Cpu, this: u32) {
    wr32(c, this + IT_F14, 0);
    wr32(c, this + IT_VTABLE, INT_VTABLE);
    wr32(c, this + IT_F18, 0);
    wr32(c, this + IT_F1C, 0);
    wr32(c, this + IT_F20, 0);
    wr32(c, this + IT_F28, 0);
    wr32(c, this + IT_F24, 0);
    wr32(c, this + IT_F2C, 0);
}

/// `cIntMenuItem::cIntMenuItem()` (`MenuSysIntItem_ctor`, 0x2cd850): the base item with id -1, the
/// integer vtable and zeroed fields. Returns `this`.
pub fn menu_sys_int_item_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::menu::call_item_ctor(c, this, 0xffff_ffff)?;
    int_item_fields(c, this);
    Ok(this)
}

/// `cIntMenuItem::cIntMenuItem(id)` (`MenuSysIntItem_ctor_2`, 0x2cd8a8): the base item with the
/// given id (`a1`), the integer vtable and zeroed fields. Returns `this`.
pub fn menu_sys_int_item_ctor_2(c: &mut Cpu, this: u32, a1: u32) -> R<u32> {
    crate::menu::call_item_ctor(c, this, a1)?;
    int_item_fields(c, this);
    Ok(this)
}

/// `int cIntMenuItem::input()` (0x2cd9d8, `MenuSysIntItem_HandleInput`): the same slider for a
/// 32-bit value (limits as words at `+0x1c` / `+0x20`, counter `+0x24`, direction `+0x28`,
/// fraction `+0x2c`). Returns the base result.
pub fn menu_sys_int_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    let r = crate::menu::call_item_handle_input(c, item)?;
    if crate::menu::call_item_is_disabled(c, item)? != 0 || r != 0 {
        return Ok(r);
    }
    let side = stick(c, item)?;
    let dir = stick_dir(c, side, 0x3fe4, 0x3fe0);
    if dir as u32 == rd32(c, item + INT_DIR) {
        let n = rd32(c, item + INT_COUNT).wrapping_add(1);
        wr32(c, item + INT_COUNT, n);
    } else {
        wr32(c, item + INT_COUNT, 0);
        wr32(c, item + INT_DIR, dir as u32);
        wr32(c, item + INT_FRAC, FpuF32::from_i32(dir).0);
    }
    if dir == 0 {
        return Ok(r);
    }
    let n = rd32(c, item + INT_COUNT);
    let g = gp(c);
    let tenth = rdf(c, g.wrapping_sub(0x3fdc));
    let sq = square(c, n);
    let (q, _) = div(c, sq, 0x120);
    let side = (side * tenth) * FpuF32::from_i32(q as i32);
    let divisor = held_divisor(c, item)?;
    let side = side.div(divisor);
    let carried = rdf(c, item + INT_FRAC);
    let cell = rd32(c, item + IT_F18);
    let frac = carried + side;
    wr32(c, item + INT_FRAC, frac.0);
    let cur = rd32(c, cell) as i32;
    let x = FpuF32::from_i32(cur) + frac;
    let mut v = floor_i32(c, x);
    let lo = rd32(c, item + IT_F1C) as i32;
    let hi = rd32(c, item + IT_F20) as i32;
    if v < lo {
        v = lo;
    }
    if hi < v {
        v = hi;
    }
    let rest = frac + FpuF32::from_i32(cur.wrapping_sub(v));
    wr32(c, item + INT_FRAC, rest.0);
    wr32(c, cell, v as u32);
    notify_changed(c, item)?;
    Ok(r)
}

// --- The float items. --------------------------------------------------------------------------

/// `cFloatMenuItem::cFloatMenuItem()` (`MenuSysFloatItem_ctor`, 0x2cdc88): the base item with id
/// -1, the float vtable, scale 1.0 at `+0x24` and zeroed fields. Returns `this`.
pub fn menu_sys_float_item_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::menu::call_item_ctor(c, this, 0xffff_ffff)?;
    wr32(c, this + IT_VTABLE, FLOAT_VTABLE);
    wr32(c, this + IT_F24, F_ONE.0);
    wr32(c, this + IT_F14, 0);
    wr32(c, this + IT_F18, 0);
    wr32(c, this + IT_F1C, 0);
    wr32(c, this + IT_F20, 0);
    wr32(c, this + IT_F30, 0);
    wr32(c, this + IT_F2C, 0);
    wr32(c, this + IT_F28, 0);
    Ok(this)
}

/// `int cFloatMenuItem::input()` (0x2cdd78, `MenuSysFloatItem_HandleInput`): the float slider. The
/// direction and the held counter (`+0x30`, `+0x2c`) as for the integer items (no fraction); the
/// step is `stick * max(1, n * n * 50 / div * 6.94e-5) * 5e-5 / div * (max - min)`, added to the
/// displayed value (`scale(+0x24) * *(+0x18) + bias(+0x28)`), clamped to `[+0x1c, +0x20]` and
/// stored back as `(value - bias) / scale`; the owner is notified. Returns the base result.
pub fn menu_sys_float_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    let r = crate::menu::call_item_handle_input(c, item)?;
    if crate::menu::call_item_is_disabled(c, item)? != 0 || r != 0 {
        return Ok(r);
    }
    let side = stick(c, item)?;
    let dir = stick_dir(c, side, 0x3fd8, 0x3fd4);
    if dir as u32 == rd32(c, item + FLOAT_DIR) {
        let n = rd32(c, item + FLOAT_COUNT).wrapping_add(1);
        wr32(c, item + FLOAT_COUNT, n);
    } else {
        wr32(c, item + FLOAT_COUNT, 0);
        wr32(c, item + FLOAT_DIR, dir as u32);
    }
    if dir == 0 {
        return Ok(r);
    }
    let divisor = held_divisor(c, item)?;
    let n = rd32(c, item + FLOAT_COUNT);
    let g = gp(c);
    let k5 = rdf(c, g.wrapping_sub(0x3fd0));
    let k1 = rdf(c, g.wrapping_sub(0x3fcc));
    let ptr = rd32(c, item + IT_F18);
    let min = rdf(c, item + IT_F1C);
    let scale = rdf(c, item + IT_F24);
    let value = rdf(c, ptr);
    let max = rdf(c, item + IT_F20);
    let bias = rdf(c, item + IT_F28);
    let sq = square(c, n);
    let k = FpuF32::from_i32(sq as i32) * F_FIFTY;
    let range = max - min;
    let k = k.div(divisor);
    let shown = (scale * value) + bias;
    let k = k * k5;
    let k = k.max(F_ONE);
    let step = k * k1;
    let step = step.div(divisor);
    let step = side * step;
    let step = step * range;
    let mut shown = shown + step;
    let lt = shown.lt(min);
    set_fcc(c, lt);
    if lt {
        shown = min;
    }
    let lt = max.lt(shown);
    set_fcc(c, lt);
    if lt {
        shown = max;
    }
    let stored = (shown - bias).div(scale);
    wr32(c, ptr, stored.0);
    notify_changed(c, item)?;
    Ok(r)
}

/// `MenuSys_FormatFloat(out, value)` (0x2cdfd8, `prettyFloat`): the value's text in a string object
/// (`out`): `floor(logf(value) / logf(10) + eps)` picks the format (`%.4f` below 1, `%.3f`, `%.2f`,
/// `%.1f` up to 1000, `%.0f` up to 10^7, else `%.3g`), printed through a string object in a frame
/// buffer (initialised from the empty string word `gp + 0xda0`), copied into `out` and destroyed
/// (flags 2). Returns `out`.
pub fn menu_sys_format_float(c: &mut Cpu, out: u32, value: FpuF32) -> R<u32> {
    lend(c, 0x20, |c, buf| {
        c.f[12] = value.0;
        gcall(c, LOGF, [0u32; 0])?;
        let log_value = FpuF32(c.f[0]);
        c.f[12] = F_TEN.0;
        gcall(c, LOGF, [0u32; 0])?;
        let log_ten = FpuF32(c.f[0]);
        let g = gp(c);
        let bias = rdf(c, g.wrapping_sub(GP_LOG_BIAS));
        let x = log_value.div(log_ten) + bias;
        let n = floor_i32(c, x);
        let fmt = if n < 0 {
            FORMAT_BELOW_1
        } else if n == 0 {
            FORMAT_1
        } else if n == 1 {
            FORMAT_10
        } else if n < 3 {
            FORMAT_100
        } else if n < 7 {
            FORMAT_1000
        } else {
            FORMAT_BIG
        };
        let g = gp(c);
        let empty = rd32(c, g.wrapping_add(GP_EMPTY_STRING));
        wr32(c, buf, empty);
        let d = extend_double(c, value.0)?;
        call64(c, CBX_FORMAT, &[sx(buf), sx(fmt), d])?;
        gcall(c, CBX_COPY, [out, buf])?;
        gcall(c, CBX_DTOR, [buf, 2])?;
        Ok(out)
    })
}

// --- The angle ("range") items. ----------------------------------------------------------------

/// `cAngleMenuItem::cAngleMenuItem(this, a1, a2, a3, lo, hi)` (`MenuSysFloatRangeItem_ctor`,
/// 0x2ce170): the base item (`a1` goes on to it; `lo` / `hi` stay in `f12` / `f13`), the fields
/// `+0x14` (`a3`), `+0x18` (`a2`), `+0x1c` (`lo`), `+0x20` (`hi`), the range vtable and the zero
/// counter and direction (`+0x24`, `+0x28`). Returns `this`.
pub fn menu_sys_float_range_item_ctor(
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
    crate::menu::call_item_ctor(c, this, a1)?;
    wr32(c, this + IT_F14, a3);
    wr32(c, this + IT_F18, a2);
    wr32(c, this + IT_F1C, lo);
    wr32(c, this + IT_F20, hi);
    wr32(c, this + IT_VTABLE, RANGE_VTABLE);
    wr32(c, this + IT_F28, 0);
    wr32(c, this + IT_F24, 0);
    Ok(this)
}

/// `int cAngleMenuItem::input()` (0x2ce1f0, `MenuSysFloatRangeItem_HandleInput`): the direction and
/// the held counter (`+0x28`, `+0x24`) as for the float item; the step is `stick * max(1, n * n /
/// 288) * 5e-5 * (max - min)`, added to the value `*(+0x18)` which is then clamped to `[+0x1c,
/// +0x20]` (no modifiers, no scale); the owner is notified. Returns the base result.
pub fn menu_sys_float_range_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    let r = crate::menu::call_item_handle_input(c, item)?;
    if crate::menu::call_item_is_disabled(c, item)? != 0 || r != 0 {
        return Ok(r);
    }
    let side = stick(c, item)?;
    let dir = stick_dir(c, side, 0x3fc4, 0x3fc0);
    if dir as u32 == rd32(c, item + RANGE_DIR) {
        let n = rd32(c, item + RANGE_COUNT).wrapping_add(1);
        wr32(c, item + RANGE_COUNT, n);
    } else {
        wr32(c, item + RANGE_COUNT, 0);
        wr32(c, item + RANGE_DIR, dir as u32);
    }
    if dir == 0 {
        return Ok(r);
    }
    let n = rd32(c, item + RANGE_COUNT);
    let g = gp(c);
    let k6 = rdf(c, g.wrapping_sub(0x3fbc));
    let k1 = rdf(c, g.wrapping_sub(0x3fb8));
    let max = rdf(c, item + IT_F20);
    let min = rdf(c, item + IT_F1C);
    let sq = square(c, n);
    let k = FpuF32::from_i32(sq as i32) * k6;
    let ptr = rd32(c, item + IT_F18);
    let range = max - min;
    let value = rdf(c, ptr);
    let k = k.max(F_ONE);
    let step = k * k1;
    let step = side * step;
    let step = step * range;
    let moved = value + step;
    wr32(c, ptr, moved.0);
    let ptr = rd32(c, item + IT_F18);
    let min = rdf(c, item + IT_F1C);
    let v = rdf(c, ptr);
    let lt = v.lt(min);
    set_fcc(c, lt);
    if lt {
        wr32(c, ptr, min.0);
    }
    let ptr = rd32(c, item + IT_F18);
    let max = rdf(c, item + IT_F20);
    let v = rdf(c, ptr);
    let lt = max.lt(v);
    set_fcc(c, lt);
    if lt {
        wr32(c, ptr, max.0);
    }
    notify_changed(c, item)?;
    Ok(r)
}

// --- The name entry item. ----------------------------------------------------------------------

/// A character the name entry takes: a letter, `_` or `!` (the byte sign-extended).
fn valid_char(ch: u32) -> bool {
    let v = (ch as u8 as i8) as i32;
    ((v - 0x61) as u32) < 0x1a || ((v - 0x41) as u32) < 0x1a || v == 0x5f || v == 0x21
}

/// Step the byte at `at` by `step` until it is a valid name character.
fn step_char(c: &mut Cpu, at: u32, step: u8) {
    loop {
        let b = (c.lbu(at) as u8).wrapping_add(step);
        c.sb(at, b as u64);
        if valid_char(b as u32) {
            break;
        }
    }
}

/// Insert room at the cursor: `text[i + 1] = text[i]` for `i` from the cursor while `i < len` (the
/// old copy runs forwards, smearing the character at the cursor).
fn smear_right(c: &mut Cpu, text: u32, cursor: i32, len: i32) {
    if cursor < len {
        let mut i = cursor;
        loop {
            let b = c.lbu(text.wrapping_add(i as u32));
            c.sb(text.wrapping_add(i as u32).wrapping_add(1), b);
            i = i.wrapping_add(1);
            if i >= len {
                break;
            }
        }
    }
}

/// Close the gap at the cursor: `text[i] = text[i + 1]` for `i` from the cursor while `i < last`.
fn shift_left(c: &mut Cpu, text: u32, cursor: i32, last: i32) {
    if cursor < last {
        let mut i = cursor;
        loop {
            let b = c.lbu(text.wrapping_add(i as u32).wrapping_add(1));
            c.sb(text.wrapping_add(i as u32), b);
            i = i.wrapping_add(1);
            if i >= last {
                break;
            }
        }
    }
}

/// `int cTextMenuItem::input()` (0x2ce488, `MenuSysTextEditItem_HandleInput`): the name entry.
/// After the base `input()` (a non-zero result returns at once) the key code (`getKey()`) edits the
/// 15 character text at `+0x18`, with `len` its length and the cursor at `+0x28`: Left / Right
/// (2 / 3) move the cursor modulo `min(len + 1, 15)`, 4 / 5 step the character under the cursor down
/// / up until it is a letter, `_` or `!`, 9 inserts `_` at the cursor (while `len < 14`), 10 deletes
/// the character at the cursor, 6 returns 3, and every other key takes the typed key (`getVKey()`,
/// `getAsciiKey()` of the page's menu system): 8 deletes at the cursor and moves it back, a valid
/// character is inserted at the cursor and the cursor advances (while `len < 14`). Returns the base
/// result, or 3 on key 6.
pub fn menu_sys_text_edit_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    let r = crate::menu::call_item_handle_input(c, item)?;
    if r != 0 {
        return Ok(r);
    }
    let text = item + TE_TEXT;
    let len = ssx3_game_lib::memory::call_strlen_a(c, text)? as i32;
    let mut modulus = len.wrapping_add(1);
    if modulus >= 16 {
        modulus = 15;
    }
    let key = crate::menu::call_item_get_input_code(c, item)?;
    match key {
        2 | 3 => {
            let cursor = rd32(c, item + TE_CURSOR);
            let v = if key == 2 {
                cursor.wrapping_add(modulus as u32).wrapping_sub(1)
            } else {
                cursor.wrapping_add(1)
            };
            let (_, rem) = div(c, v, modulus as u32);
            wr32(c, item + TE_CURSOR, rem);
            Ok(r)
        }
        4 | 5 => {
            let cursor = rd32(c, item + TE_CURSOR);
            let at = item.wrapping_add(cursor).wrapping_add(TE_TEXT);
            step_char(c, at, if key == 4 { 0xff } else { 1 });
            Ok(r)
        }
        9 => {
            if len < 14 {
                let cursor = rd32(c, item + TE_CURSOR) as i32;
                smear_right(c, text, cursor, len);
                let cursor = rd32(c, item + TE_CURSOR);
                c.sb(text.wrapping_add(cursor), 0x5f);
            }
            Ok(r)
        }
        10 => {
            if len == 0 {
                return Ok(r);
            }
            let cursor = rd32(c, item + TE_CURSOR) as i32;
            if cursor < len {
                let last = len.wrapping_sub(1);
                shift_left(c, text, cursor, last);
                c.sb(text.wrapping_add(last as u32), 0);
            }
            Ok(r)
        }
        6 => Ok(3),
        _ => {
            let menu = rd32(c, item);
            let sys = rd32(c, menu + PG_SYS);
            let code = crate::menu::call_sys_get_key_code(c, sys)?;
            let menu = rd32(c, item);
            let sys = rd32(c, menu + PG_SYS);
            let ch = crate::menu::call_sys_get_key_char(c, sys)?;
            if code == 8 {
                if len == 0 {
                    return Ok(r);
                }
                let cursor = rd32(c, item + TE_CURSOR) as i32;
                if cursor <= 0 {
                    return Ok(r);
                }
                let last = len.wrapping_sub(1);
                shift_left(c, text, cursor, last);
                c.sb(text.wrapping_add(last as u32), 0);
                let cursor = rd32(c, item + TE_CURSOR);
                wr32(c, item + TE_CURSOR, cursor.wrapping_sub(1));
                return Ok(r);
            }
            if !valid_char(ch) || len >= 14 {
                return Ok(r);
            }
            let cursor = rd32(c, item + TE_CURSOR) as i32;
            smear_right(c, text, cursor, len);
            let cursor = rd32(c, item + TE_CURSOR);
            c.sb(text.wrapping_add(cursor), ch as u64);
            wr32(c, item + TE_CURSOR, cursor.wrapping_add(1));
            Ok(r)
        }
    }
}

/// The name entry's text with the caret: the text copied into `buf`, and a `_` appended when the
/// item is its page's focus item with the cursor at the end of the text (below 15). Returns
/// whether the item is the focus item.
fn text_with_caret(c: &mut Cpu, item: u32, buf: u32) -> R<bool> {
    let text = item + TE_TEXT;
    let menu = rd32(c, item);
    let focus = crate::menu::call_page_get_selected_item(c, menu)?;
    let focused = item == focus;
    ssx3_game_libc::mem::call_strcpy(c, buf, text)?;
    let len = ssx3_game_lib::memory::call_strlen_a(c, text)? as i32;
    if focused {
        let cursor = rd32(c, item + TE_CURSOR) as i32;
        if cursor == len && cursor < 15 {
            gcall(c, STRCAT, [buf, UNDERSCORE])?;
        }
    }
    Ok(focused)
}

/// `MenuSysTextEditItem_Measure(out, item)` (0x2ce820, `cTextMenuItem::preRender`): the row measure
/// of the item's caption (`+0x14`) and its text (with the caret) in a frame buffer. Returns `out`.
pub fn menu_sys_text_edit_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    lend(c, 0x40, |c, buf| {
        text_with_caret(c, item, buf)?;
        let caption = rd32(c, item + IT_F14);
        let rect = buf + 0x30;
        gcall5(c, ITEM_MEASURE_ROW, [rect, item, caption, 0], buf)?;
        copy16(c, out, rect);
        Ok(out)
    })
}

/// One vertex of a quad in a frame buffer: the header (0, 0, 1.0 and `tail` when given), the
/// colour and the position (`x`, `y`, 0, 1).
fn put_vertex(c: &mut Cpu, at: u32, tail: Option<u32>, color: [u32; 4], x: FpuF32, y: FpuF32) {
    wr32(c, at, 0);
    wr32(c, at + 4, 0);
    wr32(c, at + 8, F_ONE.0);
    if let Some(t) = tail {
        wr32(c, at + 0xc, t);
    }
    for (k, v) in color.iter().enumerate() {
        wr32(c, at + 0x10 + 4 * k as u32, *v);
    }
    wr32(c, at + 0x20, x.0);
    wr32(c, at + 0x24, y.0);
    wr32(c, at + 0x28, 0);
    wr32(c, at + 0x2c, F_ONE.0);
}

/// Set the bits 2..6 of the top draw state's word `+4` to `bits`, clear its texture (`-1` at
/// `+0x10`) and draw `count` vertices at `verts` as a triangle strip through `GrMan`'s vtable
/// slot 71.
fn draw_strip(c: &mut Cpu, bits: u32, count: u32, verts: u32) -> R<()> {
    let g = gp(c);
    let gm = rd32(c, g.wrapping_sub(GP_GRMAN));
    let top = rd32(c, gm + GM_TOP);
    let state = rd32(c, top + 4);
    wr32(c, top + 4, (state & !0x7c) | bits);
    let g = gp(c);
    let gm = rd32(c, g.wrapping_sub(GP_GRMAN));
    let top = rd32(c, gm + GM_TOP);
    c.sh(top + 0x10, 0xffff);
    draw_tri_strip(c, count, verts)
}

/// The triangle strip draw alone (`GrMan` read again).
fn draw_tri_strip(c: &mut Cpu, count: u32, verts: u32) -> R<()> {
    let g = gp(c);
    let gm = rd32(c, g.wrapping_sub(GP_GRMAN));
    gvcall(c, gm, GM_VTABLE, GM_RENDER_TRI_STRIP, &[count, verts, 0])?;
    Ok(())
}

/// `MenuSysTextEditItem_Draw(item, rect)` (0x2ce910, `cTextMenuItem::render`): the text with the
/// caret in a frame buffer; the row box through the owner's vtable slot 8 (box colour of the focus
/// state); the font's colour (alpha 1, the three words of the text colour of the focus state) and
/// shadow offset (2, 2); the caption at `rect.x + 16` and the text ending 16 before the right edge,
/// both at `rect.y + 6 - 1`; when the item is the focus item an untextured quad (draw state bits
/// 2..6 = 1, texture -1) under the character at the cursor, from the right-aligned x of the text
/// from the cursor on to that of the text from the cursor + 1 on, 3 units high, 4 to 1 above `rect.y
/// + rect.h - 6`, in the text colour times 127 (alpha 127); the shadow offset back to (0, 0).
pub fn menu_sys_text_edit_item_draw(c: &mut Cpu, item: u32, rect: u32) -> R<()> {
    lend(c, 0x110, |c, buf| {
        let focused = text_with_caret(c, item, buf)?;
        let owner = rd32(c, item + IT_OWNER);
        let style = if focused { COLOR_ON } else { COLOR_OFF };
        gvcall(c, owner, PG_VTABLE, VT_DRAW_BOX, &[rect, style])?;
        let menu = rd32(c, item);
        let focus = crate::menu::call_page_get_selected_item(c, menu)?;
        let rgb = if item == focus {
            ROW_COLOR_ON
        } else {
            ROW_COLOR_OFF
        };
        let (cr, cg, cb) = (rd32(c, rgb), rd32(c, rgb + 4), rd32(c, rgb + 8));
        let font = point_font(c, item);
        with_font(c, font, |f| {
            f.color = [
                F_ONE.to_f32(),
                f32::from_bits(cr),
                f32::from_bits(cg),
                f32::from_bits(cb),
            ];
        });
        let font = point_font(c, item);
        with_font(c, font, |f| f.shadow_offset = [FpuF32(F_TWO).to_f32(); 2]);
        let caption = rd32(c, item + IT_F14);
        if caption != 0 {
            let x = rdf(c, rect) + F_SIXTEEN;
            let y = (rdf(c, rect + 4) + F_SIX) - F_ONE;
            row_draw_text(c, item, caption, x, y)?;
        }
        let font = point_font(c, item);
        let w = measure_text_width(c, font, buf)?;
        let x = (rdf(c, rect) + (rdf(c, rect + 8) - w)) - F_SIXTEEN;
        let y = (rdf(c, rect + 4) + F_SIX) - F_ONE;
        row_draw_text(c, item, buf, x, y)?;
        if focused {
            let cursor = rd32(c, item + TE_CURSOR);
            let font = point_font(c, item);
            let w1 = measure_text_width(c, font, buf.wrapping_add(cursor))?;
            let cursor = rd32(c, item + TE_CURSOR);
            let font = point_font(c, item);
            let w2 = measure_text_width(c, font, buf.wrapping_add(1).wrapping_add(cursor))?;
            let rw = rdf(c, rect + 8);
            let rx = rdf(c, rect);
            let bottom = (rdf(c, rect + 4) + rdf(c, rect + 0xc)) - F_SIX;
            let x2 = (rx + (rw - w2)) - F_SIXTEEN;
            let x1 = (rx + (rw - w1)) - F_SIXTEEN;
            let y2 = bottom - F_ONE;
            let y1 = bottom - F_FOUR;
            let color = [
                (FpuF32(cr) * F_127).to_i32() as u32,
                (FpuF32(cg) * F_127).to_i32() as u32,
                (FpuF32(cb) * F_127).to_i32() as u32,
                0x7f,
            ];
            let verts = buf + 0x40;
            // The fourth header word of vertex 0 stays what the frame held; the others copy it.
            let tail = rd32(c, verts + 0xc);
            put_vertex(c, verts, None, color, x1, y1);
            put_vertex(c, verts + 0x30, Some(tail), color, x1, y2);
            put_vertex(c, verts + 0x60, Some(tail), color, x2, y1);
            put_vertex(c, verts + 0x90, Some(tail), color, x2, y2);
            // The old body's last float work leaves the quad's x in `f12` (`f13` is still the
            // font's second float from the last measure).
            c.f[12] = x1.0;
            draw_strip(c, 4, 4, verts)?;
        }
        let font = point_font(c, item);
        with_font(c, font, |f| f.shadow_offset = [0.0; 2]);
        Ok(())
    })
}

// --- The colour channel item. ------------------------------------------------------------------

/// `int cColorChannelMenuItem::input()` (0x2ced78, `MenuSysColorChannelItem_HandleInput`): the
/// direction and the held counter (`+0x20`, `+0x1c`) as for the float item; the step is `stick *
/// max(1, n * n / 0x120) as a float * 0.00039`, added to the float `arr[index]` (`+0x14` the array,
/// `+0x18` the index) which is clamped to `[0, 1]`; the owner is notified. Returns the base result.
pub fn menu_sys_color_channel_item_handle_input(c: &mut Cpu, item: u32) -> R<u32> {
    let r = crate::menu::call_item_handle_input(c, item)?;
    if crate::menu::call_item_is_disabled(c, item)? != 0 || r != 0 {
        return Ok(r);
    }
    let side = stick(c, item)?;
    let dir = stick_dir(c, side, 0x3fb0, 0x3fac);
    if dir as u32 == rd32(c, item + CHANNEL_DIR) {
        let n = rd32(c, item + CHANNEL_COUNT).wrapping_add(1);
        wr32(c, item + CHANNEL_COUNT, n);
    } else {
        wr32(c, item + CHANNEL_COUNT, 0);
        wr32(c, item + CHANNEL_DIR, dir as u32);
    }
    if dir == 0 {
        return Ok(r);
    }
    let n = rd32(c, item + CHANNEL_COUNT);
    let sq = square(c, n);
    let g = gp(c);
    let k1 = rdf(c, g.wrapping_sub(0x3fa8));
    let index = rd32(c, item + IT_F18);
    let arr = rd32(c, item + IT_F14);
    let (q, _) = div(c, sq, 0x120);
    let at = arr.wrapping_add(index << 2);
    let value = rdf(c, at);
    let held = if (q as i32) > 0 { q } else { 1 };
    let step = FpuF32::from_i32(held as i32) * k1;
    let step = side * step;
    let mut value = value + step;
    let lt = value.lt(FpuF32::ZERO);
    set_fcc(c, lt);
    if lt {
        value = FpuF32::ZERO;
    }
    let lt = F_ONE.lt(value);
    set_fcc(c, lt);
    if lt {
        value = F_ONE;
    }
    wr32(c, at, value.0);
    notify_changed(c, item)?;
    Ok(r)
}

/// `MenuSysColorChannelItem_Measure(out, item)` (0x2ceee8, `cColorMenuItem::preRender`): the
/// channel's value as text (`sprintf` of the float widened to a double, into a frame buffer), the
/// widest of the three channel names measured with the menu font, and the rectangle (0, 0, name
/// width + text width + 144, line height * scale + 12). Returns `out`.
pub fn menu_sys_color_channel_item_measure(c: &mut Cpu, out: u32, item: u32) -> R<u32> {
    // Real boundary: the value's text is lent to `sprintf` and the width measure. The rectangle
    // is a Rust value, copied to `out` at the end.
    lend(c, 0x40, |c, text| {
        let index = rd32(c, item + IT_F18);
        let arr = rd32(c, item + IT_F14);
        let bits = rd32(c, arr.wrapping_add(index << 2));
        let d = extend_double(c, bits)?;
        call64(c, SPRINTF, &[sx(text), sx(CHANNEL_MEASURE_FORMAT), d])?;
        let font = point_font(c, item);
        let (line, scale) = read_font(c, font, |f| {
            (
                FpuF32::from_i32(f.max_char_height),
                FpuF32::from_f32(f.base_scale[1]),
            )
        });
        let height = (line * scale) + F_TWELVE;
        let n2 = rd32(c, CHANNEL_NAMES + 8);
        let w2 = row_text_width(c, item, n2)?;
        let n0 = rd32(c, CHANNEL_NAMES);
        let w0 = row_text_width(c, item, n0)?;
        let n1 = rd32(c, CHANNEL_NAMES + 4);
        let w1 = row_text_width(c, item, n1)?;
        // 0: the third name, 1: the wider of the first two.
        let third_wins = if !c_lt_s(c, w1, w0) {
            let n1 = rd32(c, CHANNEL_NAMES + 4);
            let w1 = row_text_width(c, item, n1)?;
            !c_lt_s(c, w2, w1)
        } else {
            let n0 = rd32(c, CHANNEL_NAMES);
            let w0 = row_text_width(c, item, n0)?;
            !c_lt_s(c, w2, w0)
        };
        let name_width = if third_wins {
            let n2 = rd32(c, CHANNEL_NAMES + 8);
            row_text_width(c, item, n2)?
        } else {
            let n0 = rd32(c, CHANNEL_NAMES);
            let w0 = row_text_width(c, item, n0)?;
            let n1 = rd32(c, CHANNEL_NAMES + 4);
            let w1 = row_text_width(c, item, n1)?;
            let pick = if c_lt_s(c, w1, w0) {
                rd32(c, CHANNEL_NAMES)
            } else {
                rd32(c, CHANNEL_NAMES + 4)
            };
            row_text_width(c, item, pick)?
        };
        let text_width = row_text_width(c, item, text)?;
        let total = (name_width + text_width) + F_144;
        write_words4(c, out, [0, 0, total.0, height.0]);
        Ok(out)
    })
}

/// `MenuSysColorChannelItem_Draw(item, rect)` (0x2cf1c8, `cColorMenuItem::render`): one colour
/// channel row. The owner's vtable slot 9 draws the row box (flag: the item is the focus item); the
/// font's colour (alpha 1 and the text colour of the focus state) and shadow offset (2, 2); the
/// channel's name at `rect.x + 16`; the channel's value (`sprintf` of the float as a double and of
/// `value * 255.99` as an integer) right-aligned at `bar x - 16`; a four vertex gradient bar (80
/// wide, 10 high, its right edge 16 before the row's) from the colour with the channel at 0 to the
/// colour with the channel at 1 (vertex colours `* 128`, alpha 128; draw state bits 2..6 = 1 when
/// the colour's first float is exactly 1.0 else 5, texture -1); and a three vertex marker triangle
/// (10 wide) at the channel's value, in the text colour. Both are triangle strips through `GrMan`'s
/// vtable slot 71 from one lent buffer of four 0x30-byte vertices, after the value's text.
pub fn menu_sys_color_channel_item_draw(c: &mut Cpu, item: u32, rect: u32) -> R<()> {
    // Real boundary: the value's text (`sprintf`, the measure, `Font_DrawText`) and the vertices
    // (the strip draws). The colour, the two bar colours and the bar's rectangle are Rust values.
    lend(c, CHANNEL_TEXT + 4 * 0x30, |c, buf| {
        let menu = rd32(c, item);
        let vt = rd32(c, menu + PG_VTABLE);
        let delta = c.lh(vt + (VT_DRAW_BOX_FLAG * 8)) as u32;
        let this = menu.wrapping_add(delta);
        let focus = crate::menu::call_page_get_selected_item(c, menu)?;
        let f = rd32(c, vt + (VT_DRAW_BOX_FLAG * 8) + 4);
        gcall(c, f, [this, rect, (item == focus) as u32])?;
        // The bar's x (80 wide, 16 from the right edge) and the text's right edge.
        let bar_x = ((rdf(c, rect) + rdf(c, rect + 8)) - F_SIXTEEN) - F_EIGHTY;
        let text_right = bar_x - F_SIXTEEN;
        let menu = rd32(c, item);
        let focus = crate::menu::call_page_get_selected_item(c, menu)?;
        let rgb = if item != focus {
            ROW_COLOR_OFF
        } else {
            ROW_COLOR_ON
        };
        // The text colour (alpha 1 and three words) goes into the font, the shadow offset (2, 2).
        let (cr, cg, cb) = (rd32(c, rgb), rd32(c, rgb + 4), rd32(c, rgb + 8));
        let font = point_font(c, item);
        let words = [F_ONE.0, cr, cg, cb].map(f32::from_bits);
        with_font(c, font, |f| f.color = words);
        let font = point_font(c, item);
        with_font(c, font, |f| f.shadow_offset = [FpuF32(F_TWO).to_f32(); 2]);
        // The channel's name.
        let index = rd32(c, item + IT_F18);
        let name = rd32(c, CHANNEL_NAMES.wrapping_add(index << 2));
        let x = rdf(c, rect) + F_SIXTEEN;
        let y = (rdf(c, rect + 4) + F_SIX) - F_ONE;
        row_draw_text(c, item, name, x, y)?;
        // The value as text.
        let text = buf;
        let index = rd32(c, item + IT_F18);
        let arr = rd32(c, item + IT_F14);
        let bits = rd32(c, arr.wrapping_add(index << 2));
        let d = extend_double(c, bits)?;
        let index = rd32(c, item + IT_F18);
        let arr = rd32(c, item + IT_F14);
        let g = gp(c);
        let k255 = rdf(c, g.wrapping_sub(0x3fa4));
        let value = rdf(c, arr.wrapping_add(index << 2));
        let int = (value * k255).to_i32() as u32;
        call64(c, SPRINTF, &[sx(text), sx(CHANNEL_DRAW_FORMAT), d, sx(int)])?;
        let font = point_font(c, item);
        let w = measure_text_width(c, font, text)?;
        c.f[12] = (text_right - w).0;
        c.f[13] = ((rdf(c, rect + 4) + F_SIX) - F_ONE).0;
        gcall(c, FONT_DRAW_TEXT, [font, text])?;
        // The gradient bar: the colour twice (channel at 0 / at 1) and the bar's rectangle.
        let row_bottom = rdf(c, rect + 4) + rdf(c, rect + 0xc);
        let arr = rd32(c, item + IT_F14);
        let index = rd32(c, item + IT_F18);
        // The two colour copies back to back (the old frame's `+0x30` and `+0x40`): the channel
        // set to 0 in the first and to 1 in the second. An index past the four channels reaches
        // into the next copy, as in the old frame (past both copies it is not reproduced).
        let colour = read_words4(c, arr);
        let mut copies = [0u32; 8];
        copies[..4].copy_from_slice(&colour);
        copies[4..].copy_from_slice(&colour);
        let top = (row_bottom - F_SIX) - F_TEN;
        if let Some(w) = copies.get_mut(index as usize) {
            *w = 0;
        }
        if let Some(w) = copies.get_mut(index.wrapping_add(4) as usize) {
            *w = F_ONE.0;
        }
        let scaled = |w: u32| (FpuF32(w) * F_128).to_i32() as u32;
        let ca = [
            scaled(copies[1]),
            scaled(copies[2]),
            scaled(copies[3]),
            0x80,
        ];
        let cb2 = [
            scaled(copies[5]),
            scaled(copies[6]),
            scaled(copies[7]),
            0x80,
        ];
        let (bx, by) = (bar_x, top);
        let bottom = by + F_TEN;
        let right = bx + F_EIGHTY;
        let verts = buf + CHANNEL_TEXT;
        put_vertex(c, verts, None, ca, bx, by);
        put_vertex(c, verts + 0x30, None, ca, bx, bottom);
        put_vertex(c, verts + 0x60, None, cb2, right, by);
        put_vertex(c, verts + 0x90, None, cb2, right, bottom);
        let first_at = rd32(c, item + IT_F14);
        let first = rdf(c, first_at);
        let eq = first.eq_s(F_ONE);
        set_fcc(c, eq);
        draw_strip(c, if eq { 0x4 } else { 0x14 }, 4, verts)?;
        // The marker triangle at the channel's value.
        let index = rd32(c, item + IT_F18);
        let arr = rd32(c, item + IT_F14);
        let value = rdf(c, arr.wrapping_add(index << 2));
        let bar_y = by;
        let mark = bx + (F_EIGHTY * value);
        let y_up = bar_y - F_SEVEN;
        let y_low = bar_y - FpuF32(F_TWO);
        let x_left = mark - F_FIVE;
        let x_right = mark + F_FIVE;
        let (tr, tg, tb) = (FpuF32(cr), FpuF32(cg), FpuF32(cb));
        let ri = (tr * F_128).to_i32() as u32;
        let bi = (tb * F_128).to_i32() as u32;
        let gi = (tg * F_128).to_i32() as u32;
        // The marker keeps the bar's alpha words and headers; the old body rewrote the colour and
        // position words only.
        for base in [verts, verts + 0x30, verts + 0x60] {
            wr32(c, base + 0x10, ri);
            wr32(c, base + 0x14, gi);
            wr32(c, base + 0x18, bi);
        }
        for (base, x, y) in [
            (verts, x_left, y_up),
            (verts + 0x30, mark, y_low),
            (verts + 0x60, x_right, y_up),
        ] {
            wr32(c, base + 0x20, x.0);
            wr32(c, base + 0x24, y.0);
            wr32(c, base + 0x28, 0);
            wr32(c, base + 0x2c, F_ONE.0);
        }
        draw_tri_strip(c, 3, verts)?;
        Ok(())
    })
}

// --- The expanding group item. -----------------------------------------------------------------

/// `MenuSysGroupItem_PageForwardV03(this, a1, a2, a3)` (0x2cf788): the object at `+0x130`'s vtable
/// slot 9 (`{delta, fn}` at `vtable + 0x48`) with the adjusted `this`; `a1` and `a2` go on, and
/// `a3` is the object itself (the old body loads it into `a3`; the caller's `a3` is unused).
/// Returns the callee's `v0`.
pub fn menu_sys_group_item_page_forward_v03(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    _a3: u32,
) -> R<u32> {
    let target = rd32(c, this + GR_FORWARD);
    gvcall(c, target, IT_VTABLE, 9, &[a1, a2, target])
}

/// `MenuSysGroupItem_PageForwardV04(this, a1, a2, a3)` (0x2cf7b8): the same through slot 10
/// (`vtable + 0x50`), with `a1` and `a3` going on and `a2` the object itself (the old body loads it
/// into `a2`; the caller's `a2` is unused). Returns the callee's `v0`.
pub fn menu_sys_group_item_page_forward_v04(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    _a2: u32,
    a3: u32,
) -> R<u32> {
    let target = rd32(c, this + GR_FORWARD);
    gvcall(c, target, IT_VTABLE, 10, &[a1, target, a3])
}

/// The group constructors' common part after the base item: the header item, the group vtable, the
/// group's own page (`+0x18`), the page's id slot and the back pointer.
fn group_item_fields(c: &mut Cpu, this: u32, header: u32) -> R<()> {
    wr32(c, this + GR_HEADER, header);
    wr32(c, this + IT_VTABLE, GROUP_VTABLE);
    crate::menu::call_page_ctor(c, this + GR_PAGE)?;
    wr32(c, this + GR_PAGE_ID, GROUP_PAGE_VTABLE);
    Ok(())
}

/// `cExpandMenuItem::cExpandMenuItem()` (`MenuSysGroupItem_ctor`, 0x2cf7e8): the base item with id
/// -1, no header item, the group vtable, its own page constructed at `+0x18`, the page's id slot
/// `+0x144` and the back pointer `+0x148`. (The old body's countdown loop only burns cycles.)
/// Returns `this`.
pub fn menu_sys_group_item_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::menu::call_item_ctor(c, this, 0xffff_ffff)?;
    group_item_fields(c, this, 0)?;
    wr32(c, this + GR_SELF, this);
    Ok(this)
}

/// `cExpandMenuItem::cExpandMenuItem(a1, header)` (`MenuSysGroupItem_ctor_2`, 0x2cf860): as the
/// first constructor with the base item's id from `a1` and the header item `a2`; a non-zero header
/// is added to the group's page (`addItem(header, -1)`). Returns `this`.
pub fn menu_sys_group_item_ctor_2(c: &mut Cpu, this: u32, a1: u32, a2: u32) -> R<u32> {
    crate::menu::call_item_ctor(c, this, a1)?;
    group_item_fields(c, this, a2)?;
    let header = rd32(c, this + GR_HEADER);
    wr32(c, this + GR_SELF, this);
    if header != 0 {
        call_group_item_add_item(c, this, header, 0xffff_ffff)?;
    }
    Ok(this)
}

/// `cExpandMenuItem::addItem(item, index)` (`MenuSysGroupItem_AddItem`, 0x2cf908): the item goes
/// into the group's page (`insertItem`). Returns the callee's `v0`.
pub fn menu_sys_group_item_add_item(c: &mut Cpu, this: u32, item: u32, index: u32) -> R<u32> {
    crate::menu::call_page_insert_item(c, this + GR_PAGE, item, index)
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

fn a_int8_item_handle_input(c: &mut Cpu) {
    adapt(c, e_int8_item_handle_input)
}

fn e_int8_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int8_item_handle_input(c, a.w(0))?))
}
fn a_int_item_ctor(c: &mut Cpu) {
    adapt(c, e_int_item_ctor)
}

fn e_int_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int_item_ctor(c, a.w(0))?))
}
fn a_int_item_ctor_2(c: &mut Cpu) {
    adapt(c, e_int_item_ctor_2)
}

fn e_int_item_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int_item_ctor_2(c, a.w(0), a.w(1))?))
}
fn a_int_item_handle_input(c: &mut Cpu) {
    adapt(c, e_int_item_handle_input)
}

fn e_int_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int_item_handle_input(c, a.w(0))?))
}
fn a_float_item_ctor(c: &mut Cpu) {
    adapt(c, e_float_item_ctor)
}

fn e_float_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_float_item_ctor(c, a.w(0))?))
}
fn a_float_item_handle_input(c: &mut Cpu) {
    adapt(c, e_float_item_handle_input)
}

fn e_float_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_float_item_handle_input(c, a.w(0))?))
}
fn a_format_float(c: &mut Cpu) {
    adapt(c, e_format_float)
}

fn e_format_float(c: &mut Cpu, a: &Args) -> Done {
    let value = a.f(0);
    Ok(Out::word(menu_sys_format_float(c, a.w(0), value)?))
}
fn a_float_range_item_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (lo, hi) = (c.f[12], c.f[13]);
    let r = menu_sys_float_range_item_ctor(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), lo, hi);
    done(c, ra, r);
}
fn a_float_range_item_handle_input(c: &mut Cpu) {
    adapt(c, e_float_range_item_handle_input)
}

fn e_float_range_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_float_range_item_handle_input(
        c,
        a.w(0),
    )?))
}
fn a_text_edit_item_handle_input(c: &mut Cpu) {
    adapt(c, e_text_edit_item_handle_input)
}

fn e_text_edit_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_text_edit_item_handle_input(c, a.w(0))?))
}
fn a_text_edit_item_measure(c: &mut Cpu) {
    adapt(c, e_text_edit_item_measure)
}

fn e_text_edit_item_measure(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_text_edit_item_measure(
        c,
        a.w(0),
        a.w(1),
    )?))
}
fn a_text_edit_item_draw(c: &mut Cpu) {
    adapt(c, e_text_edit_item_draw)
}

fn e_text_edit_item_draw(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_text_edit_item_draw(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_color_channel_item_handle_input(c: &mut Cpu) {
    adapt(c, e_color_channel_item_handle_input)
}

fn e_color_channel_item_handle_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_channel_item_handle_input(
        c,
        a.w(0),
    )?))
}
fn a_color_channel_item_measure(c: &mut Cpu) {
    adapt(c, e_color_channel_item_measure)
}

fn e_color_channel_item_measure(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_channel_item_measure(
        c,
        a.w(0),
        a.w(1),
    )?))
}
fn a_color_channel_item_draw(c: &mut Cpu) {
    adapt(c, e_color_channel_item_draw)
}

fn e_color_channel_item_draw(c: &mut Cpu, a: &Args) -> Done {
    menu_sys_color_channel_item_draw(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}
fn a_group_item_page_forward_v03(c: &mut Cpu) {
    adapt(c, e_group_item_page_forward_v03)
}

fn e_group_item_page_forward_v03(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_page_forward_v03(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}
fn a_group_item_page_forward_v04(c: &mut Cpu) {
    adapt(c, e_group_item_page_forward_v04)
}

fn e_group_item_page_forward_v04(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_page_forward_v04(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}
fn a_group_item_ctor(c: &mut Cpu) {
    adapt(c, e_group_item_ctor)
}

fn e_group_item_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_ctor(c, a.w(0))?))
}
fn a_group_item_ctor_2(c: &mut Cpu) {
    adapt(c, e_group_item_ctor_2)
}

fn e_group_item_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_ctor_2(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}
fn a_group_item_add_item(c: &mut Cpu) {
    adapt(c, e_group_item_add_item)
}

fn e_group_item_add_item(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_add_item(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// MenuSysGroupItem_AddItem called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_group_item_add_item(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cf908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_group_item_add_item)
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
        let r = menu_sys_group_item_add_item(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSysGroupItem_ctor_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_group_item_ctor_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cf860;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_group_item_ctor_2)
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
        let r = menu_sys_group_item_ctor_2(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MenuSys_FormatFloat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_format_float(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cdfd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_format_float)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let value = ssx3_game_base::ps2f::FpuF32(f0);
        let r = menu_sys_format_float(c, x0, value);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_d5a0,
        a_int8_item_handle_input,
        "MenuSysInt8Item_HandleInput",
    ),
    (0x002c_d850, a_int_item_ctor, "MenuSysIntItem_ctor"),
    (0x002c_d8a8, a_int_item_ctor_2, "MenuSysIntItem_ctor_2"),
    (
        0x002c_d9d8,
        a_int_item_handle_input,
        "MenuSysIntItem_HandleInput",
    ),
    (0x002c_dc88, a_float_item_ctor, "MenuSysFloatItem_ctor"),
    (
        0x002c_dd78,
        a_float_item_handle_input,
        "MenuSysFloatItem_HandleInput",
    ),
    (0x002c_dfd8, a_format_float, "MenuSys_FormatFloat"),
    (
        0x002c_e170,
        a_float_range_item_ctor,
        "MenuSysFloatRangeItem_ctor",
    ),
    (
        0x002c_e1f0,
        a_float_range_item_handle_input,
        "MenuSysFloatRangeItem_HandleInput",
    ),
    (
        0x002c_e488,
        a_text_edit_item_handle_input,
        "MenuSysTextEditItem_HandleInput",
    ),
    (
        0x002c_e820,
        a_text_edit_item_measure,
        "MenuSysTextEditItem_Measure",
    ),
    (
        0x002c_e910,
        a_text_edit_item_draw,
        "MenuSysTextEditItem_Draw",
    ),
    (
        0x002c_ed78,
        a_color_channel_item_handle_input,
        "MenuSysColorChannelItem_HandleInput",
    ),
    (
        0x002c_eee8,
        a_color_channel_item_measure,
        "MenuSysColorChannelItem_Measure",
    ),
    (
        0x002c_f1c8,
        a_color_channel_item_draw,
        "MenuSysColorChannelItem_Draw",
    ),
    (
        0x002c_f788,
        a_group_item_page_forward_v03,
        "MenuSysGroupItem_PageForwardV03",
    ),
    (
        0x002c_f7b8,
        a_group_item_page_forward_v04,
        "MenuSysGroupItem_PageForwardV04",
    ),
    (0x002c_f7e8, a_group_item_ctor, "MenuSysGroupItem_ctor"),
    (0x002c_f860, a_group_item_ctor_2, "MenuSysGroupItem_ctor_2"),
    (
        0x002c_f908,
        a_group_item_add_item,
        "MenuSysGroupItem_AddItem",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as TEST_SP};

    const SEEDS: u32 = 300;
    /// The gate of this file's fakes, their seed, the call counter and the scripted answers.
    const GATE: u32 = DATA + 0x7f00;
    const MAGIC: u32 = 0x6d38_a001;
    const SEEDW: u32 = DATA + 0x7f04;
    const LOG_N: u32 = DATA + 0x7f08;
    const ANS_IN: u32 = DATA + 0x7f0c;
    const ANS_DIS: u32 = DATA + 0x7f10;
    const ANS_KEY: u32 = DATA + 0x7f14;
    const ANS_KC: u32 = DATA + 0x7f18;
    const ANS_KCH: u32 = DATA + 0x7f1c;
    const ANS_GSI: u32 = DATA + 0x7f20;
    /// How many argument registers the `sprintf` fake records (3 or 4).
    const SPF_N: u32 = DATA + 0x7f24;
    const RES: u32 = DATA + 0x7f30;
    /// The call log (32 entries of 8 words) and the vertex dumps (4 of 0xc0 bytes).
    const LOG: u32 = DATA + 0x7000;
    const VLOG: u32 = DATA + 0x7800;

    /// The item, its page (the owner) and the page's vtable, the menu system, the font.
    const ITEM: u32 = DATA + 0x400;
    const PAGE: u32 = DATA + 0x100;
    const PVT: u32 = DATA + 0x1100;
    const SYS: u32 = DATA + 0x1200;
    const FONT: u32 = DATA + 0x5400;
    /// The value cell the sliders edit, the colour array, a forwarded object and its vtable.
    const CELL: u32 = DATA + 0x5500;
    const ARR: u32 = DATA + 0x5600;
    const FWD: u32 = DATA + 0x5700;
    const FVT: u32 = DATA + 0x5780;
    const NAMES: u32 = DATA + 0x5800;
    /// An output rectangle, the row rectangle.
    const OUT: u32 = DATA + 0x9000;
    const RECT: u32 = DATA + 0x13200;
    /// The graphics manager, its vtable object and the draw-state stack.
    const GM: u32 = DATA + 0x10000;
    const GVT: u32 = DATA + 0x12000;
    const TOP: u32 = DATA + 0x12800;
    /// `MenuSysPage_OnAction` (a no-op): the fake that takes the triangle strips.
    const STRIP_FN: u32 = 0x002c_ad48;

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
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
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

    /// A positive, ordinary float.
    fn rpos(r: &mut Rng) -> u32 {
        const F: [f32; 8] = [0.5, 1.0, 2.0, 12.5, 40.0, 100.0, 250.0, 0.01];
        F[(r.next_u32() % 8) as usize].to_bits()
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
                let mut r = fakes::machine(c, seed, 0x6d38_0000 ^ entry as u64, 0);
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

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ----------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A pointer into the test stack stands for a buffer the two bodies lay out differently: the
    /// log keeps a hash of the string there instead.
    fn stk(c: &mut Cpu, v: u32) -> u32 {
        if (TEST_SP.wrapping_sub(0x4000)..TEST_SP).contains(&v) {
            let mut h = 0x811c_9dc5u32;
            for i in 0..0x30u32 {
                let b = c.bus.read8(v + i);
                if b == 0 {
                    break;
                }
                h = (h ^ b as u32).wrapping_mul(0x0100_0193);
            }
            0x5740_0000 ^ h
        } else {
            v
        }
    }

    /// Record one call: the tag, the first `nargs` of `a0`..`a3` (`a2` whole), `f12`, `f13`.
    /// Returns its index.
    fn log(c: &mut Cpu, tag: u32, nargs: usize) -> u32 {
        let n = c.bus.read32(LOG_N);
        let at = LOG + 0x20 * (n % 32);
        let a: [u64; 4] = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let mut w = [0u32; 8];
        w[0] = tag;
        if nargs > 0 {
            w[1] = stk(c, a[0] as u32);
        }
        if nargs > 1 {
            w[2] = stk(c, a[1] as u32);
        }
        if nargs > 2 {
            w[3] = a[2] as u32;
            w[4] = (a[2] >> 32) as u32;
        }
        if nargs > 3 {
            w[5] = a[3] as u32;
        }
        w[6] = c.f[12];
        w[7] = c.f[13];
        for (i, v) in w.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, *v);
        }
        c.bus.write32(LOG_N, n + 1);
        n
    }

    /// A float answer from a list, of the call index and the seed word.
    fn pickf(c: &mut Cpu, tag: u32, n: u32, list: &[f32]) -> u32 {
        let s = c.bus.read32(SEEDW);
        let h = fakes::mix((s as u64) << 32 ^ (tag as u64) << 8 ^ n as u64);
        list[(h >> 24) as usize % list.len()].to_bits()
    }

    fn hash_bit(c: &mut Cpu, tag: u32, n: u32) -> u32 {
        let s = c.bus.read32(SEEDW);
        (fakes::mix((s as u64) << 32 ^ (tag as u64) << 8 ^ n as u64) >> 11) as u32 & 1
    }

    macro_rules! gated {
        ($name:ident, $gen:path, $c:ident => $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    /// Stick values: inside, at and outside the dead zone, both signs.
    const AXIS: [f32; 13] = [
        0.0, 0.5, -0.5, 1.0, -1.0, 0.05, -0.05, 0.1, -0.1, 0.0999, 0.3, 0.9, 0.0,
    ];
    /// Text widths, with ties.
    const WIDTHS: [f32; 7] = [0.0, 10.0, 10.0, 20.0, 5.0, 30.5, 10.0];

    gated!(f_in, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 1, 1);
        let v = c.bus.read32(ANS_IN);
        answer(c, v);
    });
    gated!(f_dis, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 2, 1);
        let v = c.bus.read32(ANS_DIS);
        answer(c, v);
    });
    gated!(f_key, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 3, 1);
        let v = c.bus.read32(ANS_KEY);
        answer(c, v);
    });
    gated!(f_rax, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log(c, 4, 1);
        c.f[0] = pickf(c, 4, n, &AXIS);
        answer(c, 0x77);
    });
    gated!(f_lax, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log(c, 5, 1);
        c.f[0] = pickf(c, 5, n, &AXIS);
        answer(c, 0x78);
    });
    gated!(f_slow, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log(c, 6, 1);
        let v = hash_bit(c, 6, n);
        answer(c, v);
    });
    gated!(f_fine, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log(c, 7, 1);
        let v = hash_bit(c, 7, n);
        answer(c, v);
    });
    gated!(f_kc, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 8, 1);
        let v = c.bus.read32(ANS_KC);
        answer(c, v);
    });
    gated!(f_kch, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 9, 1);
        let v = c.bus.read32(ANS_KCH);
        answer(c, v);
    });
    gated!(f_gsi, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 10, 1);
        let v = c.bus.read32(ANS_GSI);
        answer(c, v);
    });
    // `MenuSysItem_MeasureRow`: writes a rectangle (of the call index) at `a0`, answers `a0`.
    gated!(f_mrow, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let out = c.g[A0][0] as u32;
        let n = log(c, 11, 3);
        for k in 0..4u32 {
            let v = pickf(c, 11, n * 4 + k, &[0.0, 12.5, 100.0, 24.0, -3.0, 130.0]);
            c.bus.write32(out + 4 * k, v);
        }
        answer(c, out);
    });
    gated!(f_strlen, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let s = c.g[A0][0] as u32;
        log(c, 12, 1);
        let mut n = 0u32;
        while n < 0x40 && c.bus.read8(s + n) != 0 {
            n += 1;
        }
        answer(c, n);
    });
    gated!(f_strcpy, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let (d, s) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let mut i = 0u32;
        loop {
            let b = c.bus.read8(s + i);
            c.bus.write8(d + i, b);
            i += 1;
            if b == 0 || i >= 0x40 {
                break;
            }
        }
        log(c, 13, 2);
        answer(c, d);
    });
    gated!(f_strcat, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let (d, s) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let mut e = 0u32;
        while e < 0x40 && c.bus.read8(d + e) != 0 {
            e += 1;
        }
        let mut i = 0u32;
        loop {
            let b = c.bus.read8(s + i);
            c.bus.write8(d + e + i, b);
            i += 1;
            if b == 0 || i >= 0x20 {
                break;
            }
        }
        log(c, 14, 2);
        answer(c, d);
    });
    // `logf`: 2.3026 for 10.0, else a log from a list (every format class).
    gated!(f_logf, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let f12 = c.f[12];
        let n = log(c, 15, 0);
        c.f[0] = if f12 == F_TEN.0 {
            2.302_585_1f32.to_bits()
        } else {
            pickf(c, 15, n, &[-8.0, -2.3, 0.0, 0.5, 2.31, 4.7, 7.0, 16.2, 30.0])
        };
        answer(c, 0x11);
    });
    // `__extendsfdf2`: a 64-bit "double" of the call index and `f12`.
    gated!(f_ext, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let f12 = c.f[12] as u64;
        let n = log(c, 16, 0);
        let v = fakes::mix((n as u64) << 32 ^ f12 ^ 0xe7e7) | 0x4000_0000_0000_0000;
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });
    gated!(f_spf, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = c.bus.read32(SPF_N) as usize;
        log(c, 17, n);
        answer(c, 0x11);
    });
    gated!(f_cbxfmt, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 18, 3);
        answer(c, 0x12);
    });
    gated!(f_cbxcopy, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 19, 2);
        answer(c, 0x13);
    });
    gated!(f_cbxdtor, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 20, 2);
        answer(c, 0x14);
    });
    // `Font_MeasureText`: a width in `f0`.
    gated!(f_fmeas, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let n = log(c, 21, 2);
        c.f[0] = pickf(c, 21, n, &WIDTHS);
        answer(c, 0x55);
    });
    gated!(f_fdraw, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 22, 2);
        answer(c, 0x56);
    });
    gated!(f_pctor, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 23, 1);
        answer(c, 0x57);
    });
    gated!(f_pins, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 24, 3);
        answer(c, 0x58);
    });
    gated!(f_gadd, ssx3_game_base::difftest::fakes::deleted_body, c => {
        log(c, 25, 3);
        answer(c, 0x59);
    });
    // The triangle strip: the count and every word of the vertices (0x30 bytes each) are kept,
    // but the fourth header word, a stack word nobody writes (the two sides lend their buffers at
    // different addresses), is logged as 0.
    gated!(f_strip, ssx3_game_base::difftest::fakes::deleted_body, c => {
        let (count, verts) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let n = log(c, 26, 2);
        let at = VLOG + 0xc0 * (n % 4);
        for i in 0..count.min(4) * 12 {
            let w = if i % 12 == 3 { 0 } else { c.bus.read32(verts + 4 * i) };
            c.bus.write32(at + 4 * i, w);
        }
        answer(c, 0x5a);
    });

    /// Hook the fakes into the override slots (once per process).
    fn hook_all() {
        macro_rules! slot {
            ($shard:ident, $name:ident, $f:ident) => {
                hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$name)),
                    $f,
                );
            };
        }
        slot!(s09, OVERRIDE_002CA2B0, f_in);
        slot!(s09, OVERRIDE_002CA3B0, f_dis);
        slot!(s09, OVERRIDE_002CA3E8, f_key);
        slot!(s09, OVERRIDE_002CA428, f_rax);
        slot!(s09, OVERRIDE_002CA408, f_lax);
        slot!(s09, OVERRIDE_002CA488, f_slow);
        slot!(s09, OVERRIDE_002CA4A8, f_fine);
        slot!(s09, OVERRIDE_002CC250, f_kc);
        slot!(s09, OVERRIDE_002CC258, f_kch);
        slot!(s09, OVERRIDE_002CBF30, f_gsi);
        slot!(s09, OVERRIDE_002CA4C8, f_mrow);
        slot!(s15, OVERRIDE_00416810, f_strlen);
        slot!(s15, OVERRIDE_004166F4, f_strcpy);
        slot!(s15, OVERRIDE_004162D0, f_strcat);
        slot!(s15, OVERRIDE_0040DA10, f_logf);
        slot!(s15, OVERRIDE_00413AF8, f_ext);
        slot!(s15, OVERRIDE_00417828, f_spf);
        slot!(s10, OVERRIDE_003194A8, f_cbxfmt);
        slot!(s10, OVERRIDE_00317FE8, f_cbxcopy);
        slot!(s10, OVERRIDE_00318260, f_cbxdtor);
        slot!(s12, OVERRIDE_00391FB0, f_fmeas);
        slot!(s12, OVERRIDE_00391CB0, f_fdraw);
        slot!(s09, OVERRIDE_002CAA58, f_pctor);
        slot!(s09, OVERRIDE_002CBCC8, f_pins);
        slot!(s09, OVERRIDE_002CF908, f_gadd);
        slot!(s09, OVERRIDE_002CAD48, f_strip);
    }

    /// The gp-relative constants the handlers read (the test machine's rodata is zero).
    fn gp_constants(c: &mut Cpu) {
        let k: [(u32, u32); 20] = [
            (0x3ff0, 0xbdcc_cccd),
            (0x3fec, 0x3dcc_cccd),
            (0x3fe8, 0x3dcc_cccd),
            (0x3fe4, 0xbdcc_cccd),
            (0x3fe0, 0x3dcc_cccd),
            (0x3fdc, 0x3dcc_cccd),
            (0x3fd8, 0xbdcc_cccd),
            (0x3fd4, 0x3dcc_cccd),
            (0x3fd0, 0x3891_a2b4),
            (0x3fcc, 0x3851_b717),
            (0x3fc8, 0x3836_2a59),
            (0x3fc4, 0xbdcc_cccd),
            (0x3fc0, 0x3dcc_cccd),
            (0x3fbc, 0x3b63_8e39),
            (0x3fb8, 0x3851_b717),
            (0x3fb0, 0xbdcc_cccd),
            (0x3fac, 0x3dcc_cccd),
            (0x3fa8, 0x39cc_cccd),
            (0x3fa4, 0x437f_fd71),
            (0x0, 0),
        ];
        for (off, v) in k {
            if off != 0 {
                c.bus.write32(GAME_GP - off, v);
            }
        }
    }

    /// Gate the fakes on for this machine, with a random script seed.
    fn arm(c: &mut Cpu, r: &mut Rng) {
        hook_all();
        c.bus.write32(GATE, MAGIC);
        let s = r.next_u32();
        c.bus.write32(SEEDW, s);
        c.bus.write32(LOG_N, 0);
        c.bus.write32(SPF_N, 3);
        gp_constants(c);
    }

    /// A vtable slot `{delta, fn}` at `vt + 8 * slot`.
    fn put_slot(c: &mut Cpu, vt: u32, slot: u32, delta: u16, f: u32) {
        c.bus.write16(vt + 8 * slot, delta);
        c.bus.write32(vt + 8 * slot + 4, f);
    }

    /// The menu world: an item (owner the page) with random words, the page with its menu system,
    /// font and vtable (the "changed" slot 4, the box slots 8 and 9: fake targets with deltas),
    /// the graphics manager with a draw state and a vtable whose slot 71 is the strip fake, the
    /// base-input answers.
    fn world(c: &mut Cpu, r: &mut Rng) {
        arm(c, r);
        fill(c, r, ITEM, 24);
        fill(c, r, FONT, 0x20);
        fill(c, r, PAGE, 8);
        put32(c, ITEM + IT_OWNER, PAGE);
        put32(c, PAGE + PG_SYS, SYS);
        put32(c, PAGE + PG_VTABLE, PVT);
        put32(c, SYS + SY_FONT, FONT);
        let line = r.next_u32() % 40;
        put32(c, FONT + FONT_LINE, line);
        let (scale, a0, a1) = (rpos(r), rpos(r), rpos(r));
        put32(c, FONT + FONT_SCALE, scale);
        put32(c, FONT + FONT_ARG0, a0);
        put32(c, FONT + FONT_ARG1, a1);
        for slot in [PVT_ACTION, VT_DRAW_BOX, VT_DRAW_BOX_FLAG] {
            let d = pick(r, &[0, 8, 0xfff8]) as u16;
            put_slot(c, PVT, slot, d, FAKE + 0x40 + 8 * slot);
        }
        put32(c, GAME_GP - GP_GRMAN, GM);
        put32(c, GM + GM_TOP, TOP);
        let state = r.next_u32();
        put32(c, TOP + 4, state);
        let d = pick(r, &[0, 0x10]) as u16;
        put32(c, GM + GM_VTABLE, GVT);
        put_slot(c, GVT, GM_RENDER_TRI_STRIP, d, STRIP_FN);
        put32(c, GAME_GP + GP_EMPTY_STRING, 0x1234_5678);
        let a = if r.next_u32() % 4 == 0 {
            1 + r.next_u32() % 4
        } else {
            0
        };
        put32(c, ANS_IN, a);
        let d = u32::from(r.next_u32() % 5 == 0);
        put32(c, ANS_DIS, d);
        let (cr, cg, cb) = (rpos(r), rpos(r), rpos(r));
        for (at, v) in [(ROW_COLOR_ON, [cr, cg, cb]), (ROW_COLOR_OFF, [cb, cr, cg])] {
            for (k, w) in v.iter().enumerate() {
                put32(c, at + 4 * k as u32, *w);
            }
        }
        for k in 0..3u32 {
            put32(c, CHANNEL_NAMES + 4 * k, NAMES + 0x10 * k);
        }
        put32(c, UNDERSCORE, 0x5f);
    }

    /// The row rectangle at `RECT`.
    fn rect(c: &mut Cpu, r: &mut Rng) {
        for k in 0..4u32 {
            let v = if r.next_u32() % 8 == 0 {
                rf(r)
            } else {
                rpos(r)
            };
            put32(c, RECT + 4 * k, v);
        }
    }

    /// The slider state: counter, direction (equal to the new one now and then), fraction.
    fn count_dir(r: &mut Rng) -> (u32, u32) {
        let count = pick(r, &[0, 1, 5, 17, 40, 100, 300, 0x7fff_ffff, 0xffff_fff0]);
        let dir = pick(r, &[0, 1, 0xffff_ffff, 1, 0xffff_ffff, 7]);
        (count, dir)
    }

    // --- The integer items. --------------------------------------------------------------------

    /// The byte slider: the base result (non-zero, zero), locked, no stick, the direction held
    /// (counter up) and changed (counter reset), the modifier divisors (the stick and modifier
    /// answers come from the script seed), the floor below the truncation (a negative fraction),
    /// the clamps below and above, the notification through the page's slot 4.
    #[test]
    fn int8_item_handle_input_boundary() {
        store_v0!(t, a_int8_item_handle_input);
        run(t, 0x002c_d5a0, SEEDS * 3, &|c, r, _| {
            world(c, r);
            let lo = (r.next_u32() % 26) as i32 - 20;
            let hi = lo + (r.next_u32() % 31) as i32;
            let cur = lo - 3 + (r.next_u32() % (hi - lo + 7) as u32) as i32;
            fill(c, r, CELL, 1);
            c.bus.write8(CELL, cur as u8);
            put32(c, ITEM + IT_F18, CELL);
            c.bus.write8(ITEM + IT_F1C, lo as u8);
            c.bus.write8(ITEM + IT_F1D, hi as u8);
            let (count, dir) = count_dir(r);
            let frac = pick(
                r,
                &[
                    0,
                    0x3f00_0000,
                    0xbf00_0000,
                    0x3f7f_ffff,
                    0xbf7f_ffff,
                    0x4000_0000,
                ],
            );
            put32(c, ITEM + I8_COUNT, count);
            put32(c, ITEM + I8_DIR, dir);
            put32(c, ITEM + I8_FRAC, frac);
            args(c, &[ITEM]);
        });
    }

    #[test]
    fn int_item_ctor_boundary() {
        store_v0!(t, a_int_item_ctor);
        run(t, 0x002c_d850, SEEDS, &|c, r, _| {
            arm(c, r);
            fill(c, r, ITEM, 16);
            args(c, &[ITEM]);
        });
    }

    #[test]
    fn int_item_ctor_2_boundary() {
        store_v0!(t, a_int_item_ctor_2);
        run(t, 0x002c_d8a8, SEEDS, &|c, r, _| {
            arm(c, r);
            fill(c, r, ITEM, 16);
            let id = r.next_u32();
            args(c, &[ITEM, id]);
        });
    }

    /// The word slider: as the byte one with word limits and value.
    #[test]
    fn int_item_handle_input_boundary() {
        store_v0!(t, a_int_item_handle_input);
        run(t, 0x002c_d9d8, SEEDS * 3, &|c, r, _| {
            world(c, r);
            let lo = (r.next_u32() % 2001) as i32 - 1000;
            let hi = lo + (r.next_u32() % 41) as i32;
            let cur = lo - 3 + (r.next_u32() % (hi - lo + 7) as u32) as i32;
            put32(c, CELL, cur as u32);
            put32(c, ITEM + IT_F18, CELL);
            put32(c, ITEM + IT_F1C, lo as u32);
            put32(c, ITEM + IT_F20, hi as u32);
            let (count, dir) = count_dir(r);
            let frac = pick(
                r,
                &[
                    0,
                    0x3f00_0000,
                    0xbf00_0000,
                    0x3f7f_ffff,
                    0xbf7f_ffff,
                    0x4000_0000,
                ],
            );
            put32(c, ITEM + INT_COUNT, count);
            put32(c, ITEM + INT_DIR, dir);
            put32(c, ITEM + INT_FRAC, frac);
            args(c, &[ITEM]);
        });
    }

    // --- The float items. ----------------------------------------------------------------------

    /// The base constructor runs for real; random words around the item.
    #[test]
    fn float_item_ctor_boundary() {
        store_v0!(t, a_float_item_ctor);
        run(t, 0x002c_dc88, SEEDS, &|c, r, _| {
            arm(c, r);
            fill(c, r, ITEM, 16);
            let (f12, f13) = (rf(r), rf(r));
            c.f[12] = f12;
            c.f[13] = f13;
            args(c, &[ITEM]);
        });
    }

    /// The float slider: the base result, locked, no stick, direction held and changed, the four
    /// modifier cases, the step with a displayed value (scale, bias) clamped below and above.
    #[test]
    fn float_item_handle_input_boundary() {
        store_v0!(t, a_float_item_handle_input);
        run(t, 0x002c_dd78, SEEDS * 3, &|c, r, _| {
            world(c, r);
            let min = pick(r, &[0xc120_0000, 0, 0x3f00_0000, 0xbf80_0000]);
            let width = pick(r, &[0x3f80_0000, 0x40a0_0000, 0x42c8_0000, 0x3a83_126f]);
            let max = (FpuF32(min) + FpuF32(width)).0;
            let any = rf(r);
            let value = pick(r, &[min, max, 0, 0x3f00_0000, 0xbf00_0000, any]);
            put32(c, CELL, value);
            put32(c, ITEM + IT_F18, CELL);
            put32(c, ITEM + IT_F1C, min);
            put32(c, ITEM + IT_F20, max);
            let scale = pick(
                r,
                &[
                    0x3f80_0000,
                    0x4000_0000,
                    0xbf80_0000,
                    0x3f00_0000,
                    0x42c8_0000,
                ],
            );
            let bias = pick(r, &[0, 0x3f80_0000, 0xc000_0000, 0x40a0_0000]);
            put32(c, ITEM + IT_F24, scale);
            put32(c, ITEM + IT_F28, bias);
            let (count, dir) = count_dir(r);
            put32(c, ITEM + FLOAT_COUNT, count);
            put32(c, ITEM + FLOAT_DIR, dir);
            args(c, &[ITEM]);
        });
    }

    /// Every format class (the log answers cover below 1, 1, 10, 100, 1000, 10^7 and over); the
    /// string object is built in a frame buffer, copied into `out` and destroyed.
    #[test]
    fn format_float_boundary() {
        store_v0!(t, a_format_float);
        run(t, 0x002c_dfd8, SEEDS * 2, &|c, r, _| {
            arm(c, r);
            fill(c, r, OUT, 4);
            let e = r.next_u32();
            put32(c, GAME_GP + GP_EMPTY_STRING, e);
            c.f[12] = rf(r);
            c.f[13] = rf(r);
            args(c, &[OUT]);
        });
    }

    // --- The angle items. ----------------------------------------------------------------------

    #[test]
    fn float_range_item_ctor_boundary() {
        store_v0!(t, a_float_range_item_ctor);
        run(t, 0x002c_e170, SEEDS, &|c, r, _| {
            arm(c, r);
            fill(c, r, ITEM, 16);
            let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
            c.f[12] = rf(r);
            c.f[13] = rf(r);
            args(c, &[ITEM, a1, a2, a3]);
        });
    }

    /// The angle slider: as the float one without scale or modifiers; the value clamped to the
    /// limits (below, above, inside).
    #[test]
    fn float_range_item_handle_input_boundary() {
        store_v0!(t, a_float_range_item_handle_input);
        run(t, 0x002c_e1f0, SEEDS * 3, &|c, r, _| {
            world(c, r);
            let min = pick(r, &[0xc0c9_0fdb, 0, 0xbf80_0000]);
            let width = pick(r, &[0x40c9_0fdb, 0x3f80_0000, 0x3a83_126f, 0x4120_0000]);
            let max = (FpuF32(min) + FpuF32(width)).0;
            let any = rf(r);
            let value = pick(r, &[min, max, 0, 0x3f00_0000, any]);
            put32(c, CELL, value);
            put32(c, ITEM + IT_F18, CELL);
            put32(c, ITEM + IT_F1C, min);
            put32(c, ITEM + IT_F20, max);
            let (count, dir) = count_dir(r);
            put32(c, ITEM + RANGE_COUNT, count);
            put32(c, ITEM + RANGE_DIR, dir);
            args(c, &[ITEM]);
        });
    }

    // --- The name entry item. ------------------------------------------------------------------

    /// A name of `len` characters at `ITEM + 0x18` (letters, `_`, `!` and now and then something
    /// else), the terminator and random bytes after it, the cursor in and beyond the text.
    fn name_text(c: &mut Cpu, r: &mut Rng, len: u32) {
        const CH: &[u8] = b"abcxyzABCXYZ_!5-";
        for i in 0..15u32 {
            let b = if i < len {
                CH[(r.next_u32() as usize) % CH.len()]
            } else if i == len {
                0
            } else {
                (r.next_u32() & 0xff) as u8
            };
            c.bus.write8(ITEM + TE_TEXT + i, b);
        }
        c.bus.write8(ITEM + TE_TEXT + 15, 0);
        let cursor = pick(r, &[0, 1, len, len, len + 1, 14, 15, 3, 0xffff_ffff]);
        put32(c, ITEM + TE_CURSOR, cursor);
    }

    /// The name entry: the base result (non-zero), then every key: Left / Right (the modulus
    /// below and at 15), the character steps (down and up over invalid bytes, wrapping), insert
    /// and delete (short and full texts, cursor at and beyond the end), select (3), and the typed
    /// key: backspace (empty, cursor 0, in the text), a valid character inserted (full text
    /// refused), an invalid character, another code.
    #[test]
    fn text_edit_item_handle_input_boundary() {
        store_v0!(t, a_text_edit_item_handle_input);
        run(t, 0x002c_e488, SEEDS * 6, &|c, r, _| {
            world(c, r);
            let len = pick(r, &[0, 1, 5, 13, 14, 15, 7, 2]);
            name_text(c, r, len);
            let key = pick(r, &[2, 3, 4, 5, 9, 10, 6, 1, 0, 7, 2, 3, 9, 10, 8, 4, 5]);
            put32(c, ANS_KEY, key);
            let code = pick(r, &[8, 0, 5, 8]);
            put32(c, ANS_KC, code);
            let ch = pick(
                r,
                &[
                    0x61, 0x5a, 0x5f, 0x21, 0x31, 0x80, 0x1c1, 0, 0x7a, 0x40, 0x5b,
                ],
            );
            put32(c, ANS_KCH, ch);
            args(c, &[ITEM]);
        });
    }

    /// The row measure of the caption and the text with the caret (focused with the cursor at
    /// the end below 15, focused elsewhere, not focused).
    #[test]
    fn text_edit_item_measure_boundary() {
        store_v0!(t, a_text_edit_item_measure);
        run(t, 0x002c_e820, SEEDS * 2, &|c, r, _| {
            world(c, r);
            fill(c, r, OUT, 4);
            let len = pick(r, &[0, 1, 5, 14, 15, 7]);
            name_text(c, r, len);
            let focus = pick(r, &[ITEM, ITEM, 0, ITEM + 0x40]);
            put32(c, ANS_GSI, focus);
            let caption = pick(r, &[0, 0x8888_0000]);
            put32(c, ITEM + IT_F14, caption);
            args(c, &[OUT, ITEM]);
        });
    }

    /// The row draw: focused (the caret, the cursor quad: every vertex word is compared through
    /// the strip fake) and not, with and without a caption, both text colours.
    #[test]
    fn text_edit_item_draw_boundary() {
        run(a_text_edit_item_draw, 0x002c_e910, SEEDS * 2, &|c, r, _| {
            world(c, r);
            rect(c, r);
            let len = pick(r, &[0, 1, 5, 14, 15, 7]);
            name_text(c, r, len);
            let focus = pick(r, &[ITEM, ITEM, 0, ITEM + 0x40]);
            put32(c, ANS_GSI, focus);
            let caption = pick(r, &[0, 0x8888_0000]);
            put32(c, ITEM + IT_F14, caption);
            args(c, &[ITEM, RECT]);
        });
    }

    // --- The colour channel item. --------------------------------------------------------------

    /// The colour array (alpha, red, green, blue) near the clamps, the channel index.
    fn color_array(c: &mut Cpu, r: &mut Rng) -> u32 {
        const F: [f32; 7] = [0.0, 0.5, 1.0, 0.9999, 0.0001, -0.5, 1.5];
        for k in 0..4u32 {
            let v = F[(r.next_u32() % 7) as usize].to_bits();
            put32(c, ARR + 4 * k, v);
        }
        let idx = pick(r, &[1, 2, 3, 1, 2, 3, 0]);
        put32(c, ITEM + IT_F14, ARR);
        put32(c, ITEM + IT_F18, idx);
        idx
    }

    /// The channel slider: the base result, locked, no stick, held / changed direction, the step
    /// from `max(1, n * n / 0x120)`, the clamps at 0 and 1.
    #[test]
    fn color_channel_item_handle_input_boundary() {
        store_v0!(t, a_color_channel_item_handle_input);
        run(t, 0x002c_ed78, SEEDS * 3, &|c, r, _| {
            world(c, r);
            color_array(c, r);
            let (count, dir) = count_dir(r);
            put32(c, ITEM + CHANNEL_COUNT, count);
            put32(c, ITEM + CHANNEL_DIR, dir);
            args(c, &[ITEM]);
        });
    }

    /// The text widths of the three names (the script gives ties and every order: the third
    /// name, the wider of the first two), the rectangle, the `sprintf` of the value.
    #[test]
    fn color_channel_item_measure_boundary() {
        store_v0!(t, a_color_channel_item_measure);
        run(t, 0x002c_eee8, SEEDS * 4, &|c, r, _| {
            world(c, r);
            fill(c, r, OUT, 4);
            color_array(c, r);
            put32(c, SPF_N, 3);
            args(c, &[OUT, ITEM]);
        });
    }

    /// The row draw: the box flag, the text colour, the name, the value text (two `sprintf`
    /// arguments more), the bar (state bits 4 / 0x14 by the colour's first float; every vertex
    /// word compared through the strip fake) and the marker triangle.
    #[test]
    fn color_channel_item_draw_boundary() {
        run(
            a_color_channel_item_draw,
            0x002c_f1c8,
            SEEDS * 2,
            &|c, r, _| {
                world(c, r);
                rect(c, r);
                color_array(c, r);
                put32(c, SPF_N, 4);
                let focus = pick(r, &[ITEM, 0, ITEM + 0x40]);
                put32(c, ANS_GSI, focus);
                args(c, &[ITEM, RECT]);
            },
        );
    }

    // --- The expanding group item. -------------------------------------------------------------

    /// A forwarded object with a vtable whose slots 9 and 10 are fake targets (deltas).
    fn forward_world(c: &mut Cpu, r: &mut Rng) {
        arm(c, r);
        fill(c, r, ITEM, 16);
        put32(c, ITEM + GR_FORWARD, FWD);
        put32(c, FWD + IT_VTABLE, FVT);
        for slot in [9u32, 10] {
            let d = pick(r, &[0, 8, 0xfff8]) as u16;
            put_slot(c, FVT, slot, d, FAKE + 0x100 + 8 * slot);
        }
    }

    #[test]
    fn group_item_page_forward_v03_boundary() {
        store_v0!(t, a_group_item_page_forward_v03);
        run(t, 0x002c_f788, SEEDS, &|c, r, _| {
            forward_world(c, r);
            let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[ITEM, a1, a2, a3]);
        });
    }

    #[test]
    fn group_item_page_forward_v04_boundary() {
        store_v0!(t, a_group_item_page_forward_v04);
        run(t, 0x002c_f7b8, SEEDS, &|c, r, _| {
            forward_world(c, r);
            let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[ITEM, a1, a2, a3]);
        });
    }

    /// The base constructor runs for real; the group's page constructor is a recorder.
    #[test]
    fn group_item_ctor_boundary() {
        store_v0!(t, a_group_item_ctor);
        run(t, 0x002c_f7e8, SEEDS, &|c, r, _| {
            arm(c, r);
            fill(c, r, ITEM, 80);
            args(c, &[ITEM]);
        });
    }

    /// With a header item (the add is recorded) and without (zero).
    #[test]
    fn group_item_ctor_2_boundary() {
        store_v0!(t, a_group_item_ctor_2);
        run(t, 0x002c_f860, SEEDS * 2, &|c, r, _| {
            arm(c, r);
            fill(c, r, ITEM, 80);
            let a1 = r.next_u32();
            let header = pick(r, &[0, 0x9000_0000, 0x8123_4560]);
            args(c, &[ITEM, a1, header]);
        });
    }

    #[test]
    fn group_item_add_item_boundary() {
        store_v0!(t, a_group_item_add_item);
        run(t, 0x002c_f908, SEEDS, &|c, r, _| {
            arm(c, r);
            let (item, index) = (r.next_u32(), r.next_u32());
            args(c, &[ITEM, item, index]);
        });
    }
}
