//! `debugmenu_8` (main): the shadow, snow-surface and board-trail debug menu constructors
//! (`ShadowMenu_ctor`, `SnowSurfaceMenu_ctor`, `BoardTrailMenu_ctor`).
//!
//! Each constructor builds a menu page (`cMenu_cMenu`), inserts a label and a spacer, then
//! creates the menu's switches and float scales (`cIntMenuItem`, `cFloatMenuItem_ctor`) bound
//! to their gp variables, installs the menu vtable and adds every item to the page. The object
//! and its items stay in guest RAM at their original layout (named offsets below); only the
//! vtable word is written here, since every item constructor and page operation is still
//! register-level and is called by address so the call logs match the generated bodies'.
//!
//! Calls use `call_full` where the generated bodies forward the whole 64-bit incoming `this`
//! (the page constructor and every `cMenu_addItem`, including noncanonical upper bits), and
//! `gcall` for the item constructors whose arguments are 32-bit sign-extended pointers and
//! immediates. The item constructors receive their `t0`/`t1` and `f12`/`f13` arguments at the
//! same points as the old bodies. The two float-bound pairs the old bodies load from `.lit4`
//! (`gp - 0x4fe8`/`gp - 0x4fe4` for the shadow length and `gp - 0x4fe0`/`gp - 0x4fdc` for the
//! board trail's top-bias clear) are read from the same gp-relative words.
//!
//! Floats: no arithmetic is performed; the constructor bounds are raw IEEE bit patterns moved
//! into `f12`/`f13` (including the two `.lit4` word loads).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and the frame-slot item
//! spills, saved registers and callee-saved float registers, stale registers a callee does not
//! read, and the FPU leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PAGE_CTOR: u32 = 0x002c_aa58;
const PAGE_ADD_ITEM: u32 = 0x002c_bcc8;
const LABEL_ITEM_CTOR: u32 = 0x002c_d2a0;
const SPACER_ITEM_CTOR: u32 = 0x002c_d350;
const INT_ITEM_CTOR: u32 = 0x002c_d8f8;
const FLOAT_ITEM_CTOR: u32 = 0x002c_dce8;

// --- Guest data and constants. -----------------------------------------------------------------

/// `.lit4` offsets from `gp` read by the constructors.
const LIT_SHADOW_LENGTH_MIN: u32 = 0x4fe8;
const LIT_SHADOW_LENGTH_MAX: u32 = 0x4fe4;
const LIT_BOARD_HALF_MIN: u32 = 0x4fe0;
const LIT_BOARD_HALF_MAX: u32 = 0x4fdc;

/// Spacer height (`cSpaceMenuItem` argument).
const SPACER_HEIGHT: u32 = 0x28;

/// Float bit patterns passed as the constructor bounds.
const F_ZERO: u32 = 0x0000_0000;
const F_ONE: u32 = 0x3f80_0000;
const F_NEG_ONE: u32 = 0xbf80_0000;
const F_NEG_TEN: u32 = 0xc120_0000;
const F_TEN: u32 = 0x4120_0000;
const F_NEG_TWENTY: u32 = 0xc1a0_0000;
const F_TWENTY: u32 = 0x41a0_0000;
const F_NEG_SIXTY_FOUR: u32 = 0xc280_0000;
const F_SIXTY_FOUR: u32 = 0x4280_0000;
const F_NEG_HUNDRED: u32 = 0xc2c8_0000;
const F_HUNDRED: u32 = 0x42c8_0000;
const F_NEG_THOUSAND: u32 = 0xc47a_0000;
const F_THOUSAND: u32 = 0x447a_0000;
const F_THREE: u32 = 0x4040_0000;
const F_THIRTY_TWO: u32 = 0x4200_0000;

// --- Shadow menu object layout and string names. -----------------------------------------------

const SHADOW_VTBL: u32 = 0x12c;
const SHADOW_TITLE: u32 = 0x130;
const SHADOW_SPACE: u32 = 0x14c;
const SHADOW_ENABLE: u32 = 0x164;
const SHADOW_SHOW_POLYS: u32 = 0x194;
const SHADOW_DIR_X: u32 = 0x1c4;
const SHADOW_DIR_Y: u32 = 0x1f8;
const SHADOW_DIR_Z: u32 = 0x22c;
const SHADOW_LENGTH: u32 = 0x260;
const SHADOW_INTENSITY: u32 = 0x294;
const SHADOW_START_UV: u32 = 0x2c8;
const SHADOW_END_UV: u32 = 0x2fc;

const SHADOW_VTABLE_VALUE: u32 = 0x0047_f9c8;
const SHADOW_TITLE_TEXT: u32 = 0x0047_e948;

const SHADOW_VAR_ENABLE: u32 = 0x10c0;
const SHADOW_VAR_SHOW_POLYS: u32 = 0x10c4;
const SHADOW_VAR_DIR_X: u32 = 0x10c8;
const SHADOW_VAR_DIR_Y: u32 = 0x10cc;
const SHADOW_VAR_DIR_Z: u32 = 0x10d0;
const SHADOW_VAR_LENGTH: u32 = 0x10d4;
const SHADOW_VAR_INTENSITY: u32 = 0x10d8;
const SHADOW_VAR_START_UV: u32 = 0x10dc;
const SHADOW_VAR_END_UV: u32 = 0x10e0;

const SHADOW_NAME_ENABLE: u32 = 0x004a_2d30;
const SHADOW_NAME_SHOW_POLYS: u32 = 0x0047_e958;
const SHADOW_NAME_DIR_X: u32 = 0x0047_e970;
const SHADOW_NAME_DIR_Y: u32 = 0x0047_e980;
const SHADOW_NAME_DIR_Z: u32 = 0x0047_e990;
const SHADOW_NAME_LENGTH: u32 = 0x004a_2d60;
const SHADOW_NAME_INTENSITY: u32 = 0x0047_e9a0;
const SHADOW_NAME_START_UV: u32 = 0x0047_e9b0;
const SHADOW_NAME_END_UV: u32 = 0x004a_2d68;

// --- Snow-surface menu object layout and string names. -----------------------------------------

const SNOW_VTBL: u32 = 0x12c;
const SNOW_TITLE: u32 = 0x130;
const SNOW_SPACE: u32 = 0x14c;
const SNOW_ENABLE: u32 = 0x164;
const SNOW_SHOW: u32 = 0x194;
const SNOW_VALUE_A: u32 = 0x1c4;
const SNOW_VALUE_B: u32 = 0x1f8;
const SNOW_VALUE_C: u32 = 0x22c;
const SNOW_VALUE_D: u32 = 0x260;
const SNOW_VALUE_E: u32 = 0x294;

const SNOW_VTABLE_VALUE: u32 = 0x0047_f970;
const SNOW_TITLE_TEXT: u32 = 0x0047_e9c0;

const SNOW_VAR_ENABLE: u32 = 0x15ec;
const SNOW_VAR_SHOW: u32 = 0x15f0;
const SNOW_VAR_VALUE_A: u32 = 0x15f4;
const SNOW_VAR_VALUE_B: u32 = 0x15f8;
const SNOW_VAR_VALUE_C: u32 = 0x15fc;
const SNOW_VAR_VALUE_D: u32 = 0x1600;
const SNOW_VAR_VALUE_E: u32 = 0x1604;

const SNOW_NAME_ENABLE: u32 = 0x004a_2d30;
const SNOW_NAME_SHOW: u32 = 0x0047_e9d8;
const SNOW_NAME_VALUE_A: u32 = 0x004a_2d70;
const SNOW_NAME_VALUE_B: u32 = 0x004a_2d78;
const SNOW_NAME_VALUE_C: u32 = 0x004a_2d80;
const SNOW_NAME_VALUE_D: u32 = 0x0047_e9f0;
const SNOW_NAME_VALUE_E: u32 = 0x0047_ea00;

// --- Board-trail menu object layout and string names. ------------------------------------------

const BTM_VTBL: u32 = 0x12c;
const BTM_TITLE: u32 = 0x130;
const BTM_SPACE: u32 = 0x14c;
const BTM_ENABLE: u32 = 0x164;
const BTM_INNER_WIDTH: u32 = 0x194;
const BTM_OUTER_WIDTH: u32 = 0x1c8;
const BTM_HEIGHT: u32 = 0x1fc;
const BTM_DEPTH_TO_HEIGHT: u32 = 0x230;
const BTM_PACKED_DEPTH: u32 = 0x264;
const BTM_LOOSE_DEPTH: u32 = 0x298;
const BTM_POWDER_DEPTH: u32 = 0x2cc;
const BTM_DEEP_POWDER_DEPTH: u32 = 0x300;
const BTM_TOP_BIAS_FRONT: u32 = 0x334;
const BTM_TOP_BIAS_BEHIND: u32 = 0x368;
const BTM_TOP_BIAS_CLEAR: u32 = 0x39c;
const BTM_INNER_JITTER: u32 = 0x3d0;
const BTM_BASE_U: u32 = 0x404;
const BTM_INNER_U: u32 = 0x438;
const BTM_OUTER_U: u32 = 0x46c;
const BTM_OUTER_NORMAL: u32 = 0x4a0;
const BTM_INNER_NORMAL: u32 = 0x4d4;
const BTM_BASE_NORMAL: u32 = 0x508;
const BTM_FADE_SEGMENTS: u32 = 0x53c;
const BTM_DRAW_FIXUP: u32 = 0x56c;
const BTM_SLICE_CAPS: u32 = 0x59c;

const BTM_VTABLE_VALUE: u32 = 0x0047_f918;
const BTM_TITLE_TEXT: u32 = 0x0047_ea18;

const BTM_VAR_ENABLE: u32 = 0x148c;
const BTM_VAR_INNER_WIDTH: u32 = 0x1490;
const BTM_VAR_OUTER_WIDTH: u32 = 0x1494;
const BTM_VAR_HEIGHT: u32 = 0x1498;
const BTM_VAR_DEPTH_TO_HEIGHT: u32 = 0x149c;
const BTM_VAR_PACKED_DEPTH: u32 = 0x14a0;
const BTM_VAR_LOOSE_DEPTH: u32 = 0x14a4;
const BTM_VAR_POWDER_DEPTH: u32 = 0x14a8;
const BTM_VAR_DEEP_POWDER_DEPTH: u32 = 0x14ac;
const BTM_VAR_TOP_BIAS_FRONT: u32 = 0x14b0;
const BTM_VAR_TOP_BIAS_BEHIND: u32 = 0x14b4;
const BTM_VAR_TOP_BIAS_CLEAR: u32 = 0x14b8;
const BTM_VAR_INNER_JITTER: u32 = 0x14bc;
const BTM_VAR_BASE_U: u32 = 0x14c0;
const BTM_VAR_INNER_U: u32 = 0x14c4;
const BTM_VAR_OUTER_U: u32 = 0x14c8;
const BTM_VAR_OUTER_NORMAL: u32 = 0x14cc;
const BTM_VAR_INNER_NORMAL: u32 = 0x14d0;
const BTM_VAR_BASE_NORMAL: u32 = 0x14d4;
const BTM_VAR_FADE_SEGMENTS: u32 = 0x14d8;
const BTM_VAR_DRAW_FIXUP: u32 = 0x14dc;
const BTM_VAR_SLICE_CAPS: u32 = 0x14e0;

const BTM_NAME_ENABLE: u32 = 0x004a_2d30;
const BTM_NAME_INNER_WIDTH: u32 = 0x0047_ea30;
const BTM_NAME_OUTER_WIDTH: u32 = 0x0047_ea48;
const BTM_NAME_HEIGHT: u32 = 0x0047_ea60;
const BTM_NAME_DEPTH_TO_HEIGHT: u32 = 0x0047_ea70;
const BTM_NAME_PACKED_DEPTH: u32 = 0x0047_ea88;
const BTM_NAME_LOOSE_DEPTH: u32 = 0x0047_eaa0;
const BTM_NAME_POWDER_DEPTH: u32 = 0x0047_eab8;
const BTM_NAME_DEEP_POWDER_DEPTH: u32 = 0x0047_ead0;
const BTM_NAME_TOP_BIAS_FRONT: u32 = 0x0047_eae8;
const BTM_NAME_TOP_BIAS_BEHIND: u32 = 0x0047_eaf8;
const BTM_NAME_TOP_BIAS_CLEAR: u32 = 0x0047_eb08;
const BTM_NAME_INNER_JITTER: u32 = 0x0047_eb18;
const BTM_NAME_BASE_U: u32 = 0x004a_2d88;
const BTM_NAME_INNER_U: u32 = 0x004a_2d90;
const BTM_NAME_OUTER_U: u32 = 0x004a_2d98;
const BTM_NAME_OUTER_NORMAL: u32 = 0x0047_eb30;
const BTM_NAME_INNER_NORMAL: u32 = 0x0047_eb48;
const BTM_NAME_BASE_NORMAL: u32 = 0x0047_eb60;
const BTM_NAME_FADE_SEGMENTS: u32 = 0x0047_eb78;
const BTM_NAME_DRAW_FIXUP: u32 = 0x0047_eb90;
const BTM_NAME_SLICE_CAPS: u32 = 0x0047_eba8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[inline]
fn item_at(me: u32, off: u32) -> u32 {
    me.wrapping_add(off)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// `cMenu_addItem(this, item, -1)` with the whole incoming `this` and sign-extended item.
fn add_item(c: &mut Cpu, this: u64, item: u32) -> R<()> {
    call_full(c, PAGE_ADD_ITEM, [this, sx(item), u64::MAX, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `cIntMenuItem(item, index, &gp[var], min, max, name)`.
fn int_item(c: &mut Cpu, item: u32, index: u32, var: u32, min: u32, max: u32, name: u32) -> R<()> {
    let var = (c.g[GP][0] as u32).wrapping_add(var);
    gcall(c, INT_ITEM_CTOR, [item, index, var, min, max, name])?;
    Ok(())
}

/// `cFloatMenuItem_ctor(item, index, &gp[var], name)` with the bounds in `f12`/`f13`.
fn float_item(
    c: &mut Cpu,
    item: u32,
    index: u32,
    var: u32,
    name: u32,
    min: u32,
    max: u32,
) -> R<()> {
    c.f[12] = min;
    c.f[13] = max;
    let var = (c.g[GP][0] as u32).wrapping_add(var);
    gcall(c, FLOAT_ITEM_CTOR, [item, index, var, name])?;
    Ok(())
}

// --- ShadowMenu_ctor (0x24abb8). ---------------------------------------------------------------

/// `cShadowMenu_cShadowMenu(this)` (0x24abb8): build the shadow debug menu page, its 11 items
/// and their gp bindings, install the vtable and add the items in order. Returns whole `this`.
pub fn shadow_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let title = item_at(me, SHADOW_TITLE);
    let space = item_at(me, SHADOW_SPACE);
    let enable = item_at(me, SHADOW_ENABLE);
    let show_polys = item_at(me, SHADOW_SHOW_POLYS);
    let dir_x = item_at(me, SHADOW_DIR_X);
    let dir_y = item_at(me, SHADOW_DIR_Y);
    let dir_z = item_at(me, SHADOW_DIR_Z);
    let length = item_at(me, SHADOW_LENGTH);
    let intensity = item_at(me, SHADOW_INTENSITY);
    let start_uv = item_at(me, SHADOW_START_UV);
    let end_uv = item_at(me, SHADOW_END_UV);

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(SHADOW_VTBL), SHADOW_VTABLE_VALUE as u64);
    gcall(c, LABEL_ITEM_CTOR, [title, SHADOW_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [space, SPACER_HEIGHT])?;

    int_item(c, enable, 0, SHADOW_VAR_ENABLE, 0, 1, SHADOW_NAME_ENABLE)?;
    int_item(
        c,
        show_polys,
        1,
        SHADOW_VAR_SHOW_POLYS,
        0,
        1,
        SHADOW_NAME_SHOW_POLYS,
    )?;
    float_item(
        c,
        dir_x,
        2,
        SHADOW_VAR_DIR_X,
        SHADOW_NAME_DIR_X,
        F_NEG_ONE,
        F_ONE,
    )?;
    float_item(
        c,
        dir_y,
        3,
        SHADOW_VAR_DIR_Y,
        SHADOW_NAME_DIR_Y,
        F_NEG_ONE,
        F_ONE,
    )?;
    float_item(
        c,
        dir_z,
        4,
        SHADOW_VAR_DIR_Z,
        SHADOW_NAME_DIR_Z,
        F_NEG_ONE,
        F_ONE,
    )?;
    let gp = c.g[GP][0] as u32;
    let length_min = rd32(c, gp.wrapping_sub(LIT_SHADOW_LENGTH_MIN));
    let length_max = rd32(c, gp.wrapping_sub(LIT_SHADOW_LENGTH_MAX));
    float_item(
        c,
        length,
        5,
        SHADOW_VAR_LENGTH,
        SHADOW_NAME_LENGTH,
        length_min,
        length_max,
    )?;
    float_item(
        c,
        intensity,
        6,
        SHADOW_VAR_INTENSITY,
        SHADOW_NAME_INTENSITY,
        F_ZERO,
        F_ONE,
    )?;
    float_item(
        c,
        start_uv,
        7,
        SHADOW_VAR_START_UV,
        SHADOW_NAME_START_UV,
        F_NEG_SIXTY_FOUR,
        F_SIXTY_FOUR,
    )?;
    float_item(
        c,
        end_uv,
        8,
        SHADOW_VAR_END_UV,
        SHADOW_NAME_END_UV,
        F_NEG_SIXTY_FOUR,
        F_SIXTY_FOUR,
    )?;

    for item in [
        title, space, enable, show_polys, dir_x, dir_y, dir_z, length, intensity, start_uv, end_uv,
    ] {
        add_item(c, this, item)?;
    }
    Ok(this)
}

// --- SnowSurfaceMenu_ctor (0x24ae90). ----------------------------------------------------------

/// `cSnowSurfaceMenu_cSnowSurfaceMenu(this)` (0x24ae90): build the snow-surface debug menu
/// page, its nine items and their gp bindings, install the vtable and add the items in order.
/// Returns whole `this`.
pub fn snow_surface_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let title = item_at(me, SNOW_TITLE);
    let space = item_at(me, SNOW_SPACE);
    let enable = item_at(me, SNOW_ENABLE);
    let show = item_at(me, SNOW_SHOW);
    let value_a = item_at(me, SNOW_VALUE_A);
    let value_b = item_at(me, SNOW_VALUE_B);
    let value_c = item_at(me, SNOW_VALUE_C);
    let value_d = item_at(me, SNOW_VALUE_D);
    let value_e = item_at(me, SNOW_VALUE_E);

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(SNOW_VTBL), SNOW_VTABLE_VALUE as u64);
    gcall(c, LABEL_ITEM_CTOR, [title, SNOW_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [space, SPACER_HEIGHT])?;

    int_item(c, enable, 0, SNOW_VAR_ENABLE, 0, 1, SNOW_NAME_ENABLE)?;
    int_item(c, show, 1, SNOW_VAR_SHOW, 0, 1, SNOW_NAME_SHOW)?;
    float_item(
        c,
        value_a,
        2,
        SNOW_VAR_VALUE_A,
        SNOW_NAME_VALUE_A,
        F_ZERO,
        F_THIRTY_TWO,
    )?;
    float_item(
        c,
        value_b,
        3,
        SNOW_VAR_VALUE_B,
        SNOW_NAME_VALUE_B,
        F_ZERO,
        F_THIRTY_TWO,
    )?;
    float_item(
        c,
        value_c,
        4,
        SNOW_VAR_VALUE_C,
        SNOW_NAME_VALUE_C,
        F_ZERO,
        F_THIRTY_TWO,
    )?;
    float_item(
        c,
        value_d,
        5,
        SNOW_VAR_VALUE_D,
        SNOW_NAME_VALUE_D,
        F_ZERO,
        F_THREE,
    )?;
    float_item(
        c,
        value_e,
        6,
        SNOW_VAR_VALUE_E,
        SNOW_NAME_VALUE_E,
        F_ZERO,
        F_THREE,
    )?;

    for item in [
        title, space, enable, show, value_a, value_b, value_c, value_d, value_e,
    ] {
        add_item(c, this, item)?;
    }
    Ok(this)
}

// --- BoardTrailMenu_ctor (0x24b0e8). ------------------------------------------------------------

/// `cBoardTrailMenu_cBoardTrailMenu(this)` (0x24b0e8): build the board-trail debug menu page,
/// its 24 items and their gp bindings, install the vtable and add the items in order. Returns
/// whole `this`.
pub fn board_trail_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let title = item_at(me, BTM_TITLE);
    let space = item_at(me, BTM_SPACE);
    let enable = item_at(me, BTM_ENABLE);
    let inner_width = item_at(me, BTM_INNER_WIDTH);
    let outer_width = item_at(me, BTM_OUTER_WIDTH);
    let height = item_at(me, BTM_HEIGHT);
    let depth_to_height = item_at(me, BTM_DEPTH_TO_HEIGHT);
    let packed_depth = item_at(me, BTM_PACKED_DEPTH);
    let loose_depth = item_at(me, BTM_LOOSE_DEPTH);
    let powder_depth = item_at(me, BTM_POWDER_DEPTH);
    let deep_powder_depth = item_at(me, BTM_DEEP_POWDER_DEPTH);
    let top_bias_front = item_at(me, BTM_TOP_BIAS_FRONT);
    let top_bias_behind = item_at(me, BTM_TOP_BIAS_BEHIND);
    let top_bias_clear = item_at(me, BTM_TOP_BIAS_CLEAR);
    let inner_jitter = item_at(me, BTM_INNER_JITTER);
    let base_u = item_at(me, BTM_BASE_U);
    let inner_u = item_at(me, BTM_INNER_U);
    let outer_u = item_at(me, BTM_OUTER_U);
    let outer_normal = item_at(me, BTM_OUTER_NORMAL);
    let inner_normal = item_at(me, BTM_INNER_NORMAL);
    let base_normal = item_at(me, BTM_BASE_NORMAL);
    let fade_segments = item_at(me, BTM_FADE_SEGMENTS);
    let draw_fixup = item_at(me, BTM_DRAW_FIXUP);
    let slice_caps = item_at(me, BTM_SLICE_CAPS);

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(BTM_VTBL), BTM_VTABLE_VALUE as u64);
    gcall(c, LABEL_ITEM_CTOR, [title, BTM_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [space, SPACER_HEIGHT])?;

    int_item(c, enable, 0, BTM_VAR_ENABLE, 0, 1, BTM_NAME_ENABLE)?;
    float_item(
        c,
        inner_width,
        1,
        BTM_VAR_INNER_WIDTH,
        BTM_NAME_INNER_WIDTH,
        F_NEG_HUNDRED,
        F_HUNDRED,
    )?;
    float_item(
        c,
        outer_width,
        2,
        BTM_VAR_OUTER_WIDTH,
        BTM_NAME_OUTER_WIDTH,
        F_NEG_THOUSAND,
        F_THOUSAND,
    )?;
    float_item(
        c,
        height,
        3,
        BTM_VAR_HEIGHT,
        BTM_NAME_HEIGHT,
        F_NEG_TWENTY,
        F_TWENTY,
    )?;
    float_item(
        c,
        depth_to_height,
        4,
        BTM_VAR_DEPTH_TO_HEIGHT,
        BTM_NAME_DEPTH_TO_HEIGHT,
        F_ZERO,
        F_ONE,
    )?;
    float_item(
        c,
        packed_depth,
        5,
        BTM_VAR_PACKED_DEPTH,
        BTM_NAME_PACKED_DEPTH,
        F_NEG_HUNDRED,
        F_HUNDRED,
    )?;
    float_item(
        c,
        loose_depth,
        6,
        BTM_VAR_LOOSE_DEPTH,
        BTM_NAME_LOOSE_DEPTH,
        F_NEG_HUNDRED,
        F_HUNDRED,
    )?;
    float_item(
        c,
        powder_depth,
        7,
        BTM_VAR_POWDER_DEPTH,
        BTM_NAME_POWDER_DEPTH,
        F_NEG_THOUSAND,
        F_THOUSAND,
    )?;
    float_item(
        c,
        deep_powder_depth,
        8,
        BTM_VAR_DEEP_POWDER_DEPTH,
        BTM_NAME_DEEP_POWDER_DEPTH,
        F_NEG_THOUSAND,
        F_THOUSAND,
    )?;
    float_item(
        c,
        top_bias_front,
        9,
        BTM_VAR_TOP_BIAS_FRONT,
        BTM_NAME_TOP_BIAS_FRONT,
        F_NEG_THOUSAND,
        F_THOUSAND,
    )?;
    float_item(
        c,
        top_bias_behind,
        10,
        BTM_VAR_TOP_BIAS_BEHIND,
        BTM_NAME_TOP_BIAS_BEHIND,
        F_NEG_THOUSAND,
        F_THOUSAND,
    )?;
    let gp = c.g[GP][0] as u32;
    let half_min = rd32(c, gp.wrapping_sub(LIT_BOARD_HALF_MIN));
    let half_max = rd32(c, gp.wrapping_sub(LIT_BOARD_HALF_MAX));
    float_item(
        c,
        top_bias_clear,
        11,
        BTM_VAR_TOP_BIAS_CLEAR,
        BTM_NAME_TOP_BIAS_CLEAR,
        half_min,
        half_max,
    )?;
    float_item(
        c,
        inner_jitter,
        12,
        BTM_VAR_INNER_JITTER,
        BTM_NAME_INNER_JITTER,
        F_NEG_TEN,
        F_TEN,
    )?;
    float_item(
        c,
        base_u,
        13,
        BTM_VAR_BASE_U,
        BTM_NAME_BASE_U,
        F_ZERO,
        F_ONE,
    )?;
    float_item(
        c,
        inner_u,
        14,
        BTM_VAR_INNER_U,
        BTM_NAME_INNER_U,
        F_ZERO,
        F_ONE,
    )?;
    float_item(
        c,
        outer_u,
        15,
        BTM_VAR_OUTER_U,
        BTM_NAME_OUTER_U,
        F_ZERO,
        F_ONE,
    )?;
    float_item(
        c,
        outer_normal,
        16,
        BTM_VAR_OUTER_NORMAL,
        BTM_NAME_OUTER_NORMAL,
        F_NEG_TEN,
        F_TEN,
    )?;
    float_item(
        c,
        inner_normal,
        17,
        BTM_VAR_INNER_NORMAL,
        BTM_NAME_INNER_NORMAL,
        F_NEG_TEN,
        F_TEN,
    )?;
    float_item(
        c,
        base_normal,
        18,
        BTM_VAR_BASE_NORMAL,
        BTM_NAME_BASE_NORMAL,
        F_NEG_TEN,
        F_TEN,
    )?;
    int_item(
        c,
        fade_segments,
        19,
        BTM_VAR_FADE_SEGMENTS,
        0,
        0x40,
        BTM_NAME_FADE_SEGMENTS,
    )?;
    int_item(
        c,
        draw_fixup,
        20,
        BTM_VAR_DRAW_FIXUP,
        0,
        1,
        BTM_NAME_DRAW_FIXUP,
    )?;
    int_item(
        c,
        slice_caps,
        21,
        BTM_VAR_SLICE_CAPS,
        0,
        1,
        BTM_NAME_SLICE_CAPS,
    )?;

    for item in [
        title,
        space,
        enable,
        inner_width,
        outer_width,
        height,
        depth_to_height,
        packed_depth,
        loose_depth,
        powder_depth,
        deep_powder_depth,
        top_bias_front,
        top_bias_behind,
        top_bias_clear,
        inner_jitter,
        base_u,
        inner_u,
        outer_u,
        outer_normal,
        inner_normal,
        base_normal,
        fade_segments,
        draw_fixup,
        slice_caps,
    ] {
        add_item(c, this, item)?;
    }
    Ok(this)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_shadow_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shadow_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_snow_surface_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snow_surface_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_board_trail_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = board_trail_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0024_abb8, a_shadow_menu_ctor, "ShadowMenu_ctor"),
    (
        0x0024_ae90,
        a_snow_surface_menu_ctor,
        "SnowSurfaceMenu_ctor",
    ),
    (0x0024_b0e8, a_board_trail_menu_ctor, "BoardTrailMenu_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::V0;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_8`).
    const GATE: u32 = DATA + 0x3380;
    const MAGIC: u32 = 0x5e24_0009;

    // Fixture range: DATA + 0x90_0000 .. DATA + 0x94_0000.
    const F: u32 = DATA + 0x90_0000;
    const RESULT: u32 = F;
    const JOURNAL: u32 = F + 0x100;
    const OBJ: u32 = F + 0x2000;
    const OBJ_WORDS: u32 = 0x800 / 4;

    // Journal record layout (one 0x40-byte record per call, indexed by the global call index).
    const REC_A0: u32 = 0x00;
    const REC_A1: u32 = 0x08;
    const REC_A2: u32 = 0x10;
    const REC_A3: u32 = 0x18;
    const REC_T0: u32 = 0x20;
    const REC_T1: u32 = 0x28;
    const REC_F12: u32 = 0x30;
    const REC_F13: u32 = 0x38;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    /// A call counter (in the harness's `LOG_COUNT` word); returns its index. The call at the
    /// index stored in `LOG_UNWIND_AT` unwinds instead of returning.
    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(fakes::LOG_COUNT);
        c.bus.write32(fakes::LOG_COUNT, n + 1);
        n
    }

    fn unwind_due(c: &mut Cpu, n: u32) -> bool {
        if n == c.bus.read32(fakes::LOG_UNWIND_AT) {
            let marker = 0xdead_0000u64 | ((n as u64) << 4);
            c.g[V0][0] = marker;
            c.pc = marker as u32;
            true
        } else {
            false
        }
    }

    fn answer(c: &mut Cpu) {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn record(c: &mut Cpu, n: u32, lanes: &[(u32, u64)]) {
        if n < 64 {
            let rec = JOURNAL + 0x40 * n;
            for &(off, v) in lanes {
                c.bus.write64(rec + off, v);
            }
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------
    // Each journals only the argument lanes the real callee reads, into the per-call record in
    // RAM, so the whole 64-bit lanes and the registers the call log does not compare (t0/t1,
    // f12/f13) are checked by the RAM diff. The unwinding call at LOG_UNWIND_AT leaves a
    // deterministic marker in v0 and never returns to the generated return address.

    fn fake_page_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_page_ctor),
                ssx3_ee::s09::f_002caa58__generated,
            );
        }
        let n = next_call(c);
        record(c, n, &[(REC_A0, c.g[A0][0])]);
        if unwind_due(c, n) {
            return;
        }
        answer(c);
    }

    fn fake_label_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_label_ctor),
                ssx3_ee::s09::f_002cd2a0__generated,
            );
        }
        let n = next_call(c);
        record(c, n, &[(REC_A0, c.g[A0][0]), (REC_A1, c.g[A1][0])]);
        if unwind_due(c, n) {
            return;
        }
        answer(c);
    }

    fn fake_spacer_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spacer_ctor),
                ssx3_ee::s09::f_002cd350__generated,
            );
        }
        let n = next_call(c);
        record(c, n, &[(REC_A0, c.g[A0][0]), (REC_A1, c.g[A1][0])]);
        if unwind_due(c, n) {
            return;
        }
        answer(c);
    }

    fn fake_int_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_int_ctor),
                ssx3_ee::s09::f_002cd8f8__generated,
            );
        }
        let n = next_call(c);
        record(
            c,
            n,
            &[
                (REC_A0, c.g[A0][0]),
                (REC_A1, c.g[A1][0]),
                (REC_A2, c.g[A2][0]),
                (REC_A3, c.g[A3][0]),
                (REC_T0, c.g[T0][0]),
                (REC_T1, c.g[T1][0]),
            ],
        );
        if unwind_due(c, n) {
            return;
        }
        answer(c);
    }

    fn fake_float_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_float_ctor),
                ssx3_ee::s09::f_002cdce8__generated,
            );
        }
        let n = next_call(c);
        record(
            c,
            n,
            &[
                (REC_A0, c.g[A0][0]),
                (REC_A1, c.g[A1][0]),
                (REC_A2, c.g[A2][0]),
                (REC_A3, c.g[A3][0]),
                (REC_F12, c.f[12] as u64),
                (REC_F13, c.f[13] as u64),
            ],
        );
        if unwind_due(c, n) {
            return;
        }
        answer(c);
    }

    fn fake_add_item(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_item),
                ssx3_ee::s09::f_002cbcc8__generated,
            );
        }
        let n = next_call(c);
        record(
            c,
            n,
            &[
                (REC_A0, c.g[A0][0]),
                (REC_A1, c.g[A1][0]),
                (REC_A2, c.g[A2][0]),
            ],
        );
        if unwind_due(c, n) {
            return;
        }
        answer(c);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA58),
                fake_page_ctor,
                prev_cell(fake_page_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD2A0),
                fake_label_ctor,
                prev_cell(fake_label_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD350),
                fake_spacer_ctor,
                prev_cell(fake_spacer_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD8F8),
                fake_int_ctor,
                prev_cell(fake_int_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CDCE8),
                fake_float_ctor,
                prev_cell(fake_float_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBCC8),
                fake_add_item,
                prev_cell(fake_add_item),
            );
        });
        c.bus.write32(GATE, MAGIC);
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

    /// Run the boundary over `seeds` base fixtures, each once for the normal path and once
    /// unwinding at every one of the `calls` call sites in turn.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        calls: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        let total = seeds * (calls + 1);
        fakes::boundary(old, typed, total, &|c, n| {
            let (seed, unwind_at) = (n / (calls + 1), n % (calls + 1));
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            if unwind_at > 0 {
                put32(c, fakes::LOG_UNWIND_AT, unwind_at - 1);
            }
            arm(c);
            fill(c, &mut r, OBJ, OBJ_WORDS);
            let hi = match seed % 4 {
                0 => 0,
                1 => 0x0000_0001_0000_0000,
                2 => 0xdead_beef_0000_0000,
                _ => full64(&mut r) & 0xffff_ffff_0000_0000,
            };
            c.g[A0][0] = hi | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            fix(c, &mut r, seed);
        });
    }

    // --- ShadowMenu_ctor. ---------------------------------------------------------------------
    // Straight line: 23 calls (base, label, spacer, 2 int items, 7 float items, 11 add items).
    // Branches: normal return of every call and the unwind return at each of the 23 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0; the length float item's
    // bounds come from the seeded gp-relative `.lit4` pair.

    pair!(
        old_shadow_menu_ctor,
        new_shadow_menu_ctor,
        ssx3_ee::s06::f_0024abb8__generated,
        a_shadow_menu_ctor
    );

    #[test]
    fn shadow_menu_ctor_boundary() {
        run(
            old_shadow_menu_ctor,
            new_shadow_menu_ctor,
            0x0024_abb8,
            23,
            8,
            &|c, r, _| {
                put32(c, GAME_GP.wrapping_sub(LIT_SHADOW_LENGTH_MIN), r.edge_f32());
                put32(c, GAME_GP.wrapping_sub(LIT_SHADOW_LENGTH_MAX), r.edge_f32());
            },
        );
    }

    // --- SnowSurfaceMenu_ctor. ----------------------------------------------------------------
    // Straight line: 19 calls (base, label, spacer, 2 int items, 5 float items, 9 add items).
    // Branches: normal return of every call and the unwind return at each of the 19 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0.

    pair!(
        old_snow_surface_menu_ctor,
        new_snow_surface_menu_ctor,
        ssx3_ee::s06::f_0024ae90__generated,
        a_snow_surface_menu_ctor
    );

    #[test]
    fn snow_surface_menu_ctor_boundary() {
        run(
            old_snow_surface_menu_ctor,
            new_snow_surface_menu_ctor,
            0x0024_ae90,
            19,
            8,
            &|_, _, _| {},
        );
    }

    // --- BoardTrailMenu_ctor. -----------------------------------------------------------------
    // Straight line: 49 calls (base, label, spacer, 4 int items, 18 float items, 24 add items).
    // Branches: normal return of every call and the unwind return at each of the 49 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0; the top-bias-clear float
    // item's bounds come from the seeded gp-relative `.lit4` pair.

    pair!(
        old_board_trail_menu_ctor,
        new_board_trail_menu_ctor,
        ssx3_ee::s06::f_0024b0e8__generated,
        a_board_trail_menu_ctor
    );

    #[test]
    fn board_trail_menu_ctor_boundary() {
        run(
            old_board_trail_menu_ctor,
            new_board_trail_menu_ctor,
            0x0024_b0e8,
            49,
            8,
            &|c, r, _| {
                put32(c, GAME_GP.wrapping_sub(LIT_BOARD_HALF_MIN), r.edge_f32());
                put32(c, GAME_GP.wrapping_sub(LIT_BOARD_HALF_MAX), r.edge_f32());
            },
        );
    }
}
