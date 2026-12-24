//! `debugmenu_9` (main): the flags, power-up FX, snowfall and tube debug menu constructors
//! (`FlagsMenu_ctor`, `PowerUpFXTogglesMenu_ctor`, `SnowfallTogglesMenu_ctor`,
//! `TubeMenu_ctor`).
//!
//! Each constructor builds a menu page (`cMenu_cMenu`), inserts a label and a spacer, then
//! creates the menu's switches, float scales and colour entries (`cIntMenuItem`,
//! `cFloatMenuItem_ctor`, `cARGBMenuItem`), installs the menu vtable and adds every item to
//! the page. The object and its items stay in guest RAM at their original layout (named offsets
//! below); only the vtable word is written here, since every item constructor and page
//! operation is still register-level and is called by address so the call logs match the
//! generated bodies'.
//!
//! Calls use `call_full` where the generated bodies forward the whole 64-bit incoming `this`
//! (the page constructor and every `cMenu_addItem`, including noncanonical upper bits), and
//! `gcall` for the item constructors whose arguments are 32-bit sign-extended pointers and
//! immediates. The item constructors receive their `t0`/`t1` and `f12`/`f13` arguments at the
//! same points as the old bodies. The snowfall flake-size minimum the old body loads from
//! `.lit4` (`gp - 0x4fd8`) is read from the same gp-relative word.
//!
//! Floats: no arithmetic is performed; the constructor bounds are raw IEEE bit patterns moved
//! into `f12`/`f13` (including the `.lit4` word load).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and the frame-slot item
//! spills, saved registers and callee-saved float registers, stale registers a callee does not
//! read, and the FPU leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PAGE_CTOR: u32 = 0x002c_aa58;
const PAGE_ADD_ITEM: u32 = 0x002c_bcc8;
const LABEL_ITEM_CTOR: u32 = 0x002c_d2a0;
const SPACER_ITEM_CTOR: u32 = 0x002c_d350;
const INT_ITEM_CTOR: u32 = 0x002c_d8f8;
const FLOAT_ITEM_CTOR: u32 = 0x002c_dce8;
const ARGB_ITEM_CTOR: u32 = 0x002d_02b0;

// --- Guest data and constants. -----------------------------------------------------------------

/// The value of `gp` the game runs with (the menu item target variables live at `gp + var`).
const GP_BASE: u32 = 0x004a_30f0;

/// `.lit4` offset from `gp` read by the snowfall constructor (flake-size minimum).
const LIT_SNOWFLAKE_MIN: u32 = 0x4fd8;

/// Spacer height (`cSpaceMenuItem` argument).
const SPACER_HEIGHT: u32 = 0x28;

/// Float bit patterns passed as the constructor bounds.
const F_ZERO: u32 = 0x0000_0000;
const F_ONE: u32 = 0x3f80_0000;
const F_FOUR: u32 = 0x4080_0000;
const F_FIVE: u32 = 0x40a0_0000;
const F_TEN: u32 = 0x4120_0000;
const F_SIXTY: u32 = 0x4270_0000;
const F_HUNDRED: u32 = 0x42c8_0000;
const F_HUNDRED_TWENTY: u32 = 0x42f0_0000;
const F_THREE_SIXTY: u32 = 0x43b4_0000;
const F_THOUSAND: u32 = 0x447a_0000;
const F_NEG_TWO: u32 = 0xc000_0000;

// --- Flags menu object layout and string names. ------------------------------------------------

const FLAGS_VTBL: u32 = 0x12c;
const FLAGS_TITLE: u32 = 0x130;
const FLAGS_SPACE: u32 = 0x14c;
const FLAGS_ENABLE_UPDATE: u32 = 0x164;
const FLAGS_ENABLE_RENDER: u32 = 0x194;

const FLAGS_VTABLE_VALUE: u32 = 0x0047_f8c0;
const FLAGS_TITLE_TEXT: u32 = 0x0047_ebb8;

const FLAGS_VAR_ENABLE_UPDATE: u32 = 0x1150;
const FLAGS_VAR_ENABLE_RENDER: u32 = 0x1154;

const FLAGS_NAME_ENABLE_UPDATE: u32 = 0x0047_ebc8;
const FLAGS_NAME_ENABLE_RENDER: u32 = 0x0047_ebd8;

// --- Power-up FX toggles menu object layout and string names. ---------------------------------

const PU_VTBL: u32 = 0x12c;
const PU_TITLE: u32 = 0x130;
const PU_SPACE: u32 = 0x14c;
const PU_ENABLE_STREAMERS: u32 = 0x164;
const PU_ENABLE_SCREEN_BLUR: u32 = 0x194;
const PU_MAX_BLUR_PERCENT: u32 = 0x1c4;
const PU_BLUR_ON_RATE: u32 = 0x1f8;
const PU_BLUR_OFF_RATE: u32 = 0x22c;
const PU_BLUR_ACTIVE_SPEED: u32 = 0x260;
const PU_BLUR_FULL_SPEED: u32 = 0x294;
const PU_BOOST_TIME_BEFORE_BLUR: u32 = 0x2c8;
const PU_TEST_TRICK_BOOST: u32 = 0x2f8;
const PU_ENABLE_SPEED_BOOST_FX: u32 = 0x328;
const PU_UBER_STATE_TEST: u32 = 0x358;
const PU_SUPER_UBER_STATE_TEST: u32 = 0x388;
const PU_TEST_SPEED_BOOST_RIBBON: u32 = 0x3b8;
const PU_TEST_RED_RIBBON: u32 = 0x3e8;
const PU_TEST_ORANGE_RIBBON: u32 = 0x418;

const PU_VTABLE_VALUE: u32 = 0x0047_f868;
const PU_TITLE_TEXT: u32 = 0x0047_ebe8;

const PU_VAR_ENABLE_STREAMERS: u32 = 0x1610;
const PU_VAR_ENABLE_SCREEN_BLUR: u32 = 0x1614;
const PU_VAR_MAX_BLUR_PERCENT: u32 = 0x1618;
const PU_VAR_BLUR_ON_RATE: u32 = 0x161c;
const PU_VAR_BLUR_OFF_RATE: u32 = 0x1620;
const PU_VAR_BLUR_ACTIVE_SPEED: u32 = 0x1624;
const PU_VAR_BLUR_FULL_SPEED: u32 = 0x1628;
const PU_VAR_BOOST_TIME_BEFORE_BLUR: u32 = 0x162c;
const PU_VAR_TEST_TRICK_BOOST: u32 = 0x1630;
const PU_VAR_ENABLE_SPEED_BOOST_FX: u32 = 0x1634;
const PU_VAR_UBER_STATE_TEST: u32 = 0x1638;
const PU_VAR_SUPER_UBER_STATE_TEST: u32 = 0x163c;
const PU_VAR_TEST_SPEED_BOOST_RIBBON: u32 = 0x1640;
const PU_VAR_TEST_RED_RIBBON: u32 = 0x1644;
const PU_VAR_TEST_ORANGE_RIBBON: u32 = 0x1648;

const PU_NAME_ENABLE_STREAMERS: u32 = 0x0047_ec00;
const PU_NAME_ENABLE_SCREEN_BLUR: u32 = 0x0047_ec20;
const PU_NAME_MAX_BLUR_PERCENT: u32 = 0x0047_ec40;
const PU_NAME_BLUR_ON_RATE: u32 = 0x0047_ec58;
const PU_NAME_BLUR_OFF_RATE: u32 = 0x0047_ec78;
const PU_NAME_BLUR_ACTIVE_SPEED: u32 = 0x0047_ec98;
const PU_NAME_BLUR_FULL_SPEED: u32 = 0x0047_ecc0;
const PU_NAME_BOOST_TIME_BEFORE_BLUR: u32 = 0x0047_ece8;
const PU_NAME_TEST_TRICK_BOOST: u32 = 0x0047_ed08;
const PU_NAME_ENABLE_SPEED_BOOST_FX: u32 = 0x0047_ed20;
const PU_NAME_UBER_STATE_TEST: u32 = 0x0047_ed38;
const PU_NAME_SUPER_UBER_STATE_TEST: u32 = 0x0047_ed48;
const PU_NAME_TEST_SPEED_BOOST_RIBBON: u32 = 0x0047_ed60;
const PU_NAME_TEST_RED_RIBBON: u32 = 0x0047_ed78;
const PU_NAME_TEST_ORANGE_RIBBON: u32 = 0x0047_ed88;

// --- Snowfall toggles menu object layout and string names. -------------------------------------

const SNOWFALL_VTBL: u32 = 0x12c;
const SNOWFALL_TITLE: u32 = 0x130;
const SNOWFALL_SPACE: u32 = 0x14c;
const SNOWFALL_ENABLE_TEST_VALUES: u32 = 0x164;
const SNOWFALL_INTENSITY: u32 = 0x194;
const SNOWFALL_WIND: u32 = 0x1c8;
const SNOWFALL_FLAKE_SIZE: u32 = 0x1fc;
const SNOWFALL_WIND_ROTATION: u32 = 0x230;
const SNOWFALL_FLURRIES: u32 = 0x264;
const SNOWFALL_GRAVITY: u32 = 0x298;
const SNOWFALL_FLUFF_INTENSITY: u32 = 0x2cc;
const SNOWFALL_FLUFF_WIND: u32 = 0x300;
const SNOWFALL_FLAKE_COLOUR: u32 = 0x334;
const SNOWFALL_FLUFF_COLOUR: u32 = 0x990;
const SNOWFALL_ADDITIVE: u32 = 0xfec;

const SNOWFALL_VTABLE_VALUE: u32 = 0x0047_f810;
const SNOWFALL_TITLE_TEXT: u32 = 0x0047_eda0;

const SNOWFALL_VAR_ENABLE_TEST_VALUES: u32 = 0x164c;
const SNOWFALL_VAR_INTENSITY: u32 = 0x1650;
const SNOWFALL_VAR_WIND: u32 = 0x1654;
const SNOWFALL_VAR_FLAKE_SIZE: u32 = 0x1658;
const SNOWFALL_VAR_WIND_ROTATION: u32 = 0x165c;
const SNOWFALL_VAR_FLURRIES: u32 = 0x1660;
const SNOWFALL_VAR_GRAVITY: u32 = 0x1664;
const SNOWFALL_VAR_FLUFF_INTENSITY: u32 = 0x1668;
const SNOWFALL_VAR_FLUFF_WIND: u32 = 0x166c;
const SNOWFALL_VAR_ADDITIVE: u32 = 0x1670;

const SNOWFALL_NAME_ENABLE_TEST_VALUES: u32 = 0x0047_edb8;
const SNOWFALL_NAME_INTENSITY: u32 = 0x0047_edd0;
const SNOWFALL_NAME_WIND: u32 = 0x0047_ede8;
const SNOWFALL_NAME_FLAKE_SIZE: u32 = 0x0047_ee00;
const SNOWFALL_NAME_WIND_ROTATION: u32 = 0x0047_ee18;
const SNOWFALL_NAME_FLURRIES: u32 = 0x0047_ee30;
const SNOWFALL_NAME_GRAVITY: u32 = 0x0047_ee48;
const SNOWFALL_NAME_FLUFF_INTENSITY: u32 = 0x0047_ee60;
const SNOWFALL_NAME_FLUFF_WIND: u32 = 0x0047_ee78;
const SNOWFALL_NAME_FLAKE_COLOUR: u32 = 0x0047_ee98;
const SNOWFALL_NAME_FLUFF_COLOUR: u32 = 0x0047_eeb0;
const SNOWFALL_NAME_ADDITIVE: u32 = 0x0047_eec8;

const SNOWFALL_FLAKE_COLOUR_SWATCH: u32 = 0x0050_59b8;
const SNOWFALL_FLUFF_COLOUR_SWATCH: u32 = 0x0050_59c8;

// --- Tube menu object layout and string names. -------------------------------------------------

const TUBE_VTBL: u32 = 0x12c;
const TUBE_TITLE: u32 = 0x130;
const TUBE_SPACE: u32 = 0x14c;
const TUBE_ENABLE: u32 = 0x164;
const TUBE_SCALE_WIDTH: u32 = 0x194;
const TUBE_SCALE_HEIGHT: u32 = 0x1c8;
const TUBE_RED: u32 = 0x1fc;
const TUBE_GREEN: u32 = 0x22c;
const TUBE_BLUE: u32 = 0x25c;

const TUBE_VTABLE_VALUE: u32 = 0x0047_f760;
const TUBE_TITLE_TEXT: u32 = 0x0047_f4a8;

const TUBE_VAR_ENABLE: u32 = 0x10e4;
const TUBE_VAR_SCALE_WIDTH: u32 = 0x10e8;
const TUBE_VAR_SCALE_HEIGHT: u32 = 0x10ec;
const TUBE_VAR_RED: u32 = 0x10f0;
const TUBE_VAR_GREEN: u32 = 0x10f4;
const TUBE_VAR_BLUE: u32 = 0x10f8;

const TUBE_NAME_ENABLE: u32 = 0x004a_2d30;
const TUBE_NAME_SCALE_WIDTH: u32 = 0x0047_f4b8;
const TUBE_NAME_SCALE_HEIGHT: u32 = 0x0047_f4c8;
const TUBE_NAME_RED: u32 = 0x004a_2da8;
const TUBE_NAME_GREEN: u32 = 0x004a_2db0;
const TUBE_NAME_BLUE: u32 = 0x004a_2db8;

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
    gcall(
        c,
        INT_ITEM_CTOR,
        [item, index, GP_BASE.wrapping_add(var), min, max, name],
    )?;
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
    gcall(
        c,
        FLOAT_ITEM_CTOR,
        [item, index, GP_BASE.wrapping_add(var), name],
    )?;
    Ok(())
}

/// `cARGBMenuItem(item, index, name, colour)`.
fn argb_item(c: &mut Cpu, item: u32, index: u32, name: u32, colour: u32) -> R<()> {
    gcall(c, ARGB_ITEM_CTOR, [item, index, name, colour])?;
    Ok(())
}

// --- FlagsMenu_ctor (0x24b6d0). -----------------------------------------------------------------

/// `cFlagsMenu_cFlagsMenu(this)` (0x24b6d0): build the flags debug menu page, its title,
/// spacer and two switches, install the vtable and add the four items in order. Returns whole
/// `this`.
pub fn flags_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let title = item_at(me, FLAGS_TITLE);
    let space = item_at(me, FLAGS_SPACE);
    let enable_update = item_at(me, FLAGS_ENABLE_UPDATE);
    let enable_render = item_at(me, FLAGS_ENABLE_RENDER);

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(FLAGS_VTBL), FLAGS_VTABLE_VALUE as u64);
    gcall(c, LABEL_ITEM_CTOR, [title, FLAGS_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [space, SPACER_HEIGHT])?;

    int_item(
        c,
        enable_update,
        0,
        FLAGS_VAR_ENABLE_UPDATE,
        0,
        1,
        FLAGS_NAME_ENABLE_UPDATE,
    )?;
    int_item(
        c,
        enable_render,
        1,
        FLAGS_VAR_ENABLE_RENDER,
        0,
        1,
        FLAGS_NAME_ENABLE_RENDER,
    )?;

    for item in [title, space, enable_update, enable_render] {
        add_item(c, this, item)?;
    }
    Ok(this)
}

// --- PowerUpFXTogglesMenu_ctor (0x24b7d0). ------------------------------------------------------

/// `cPowerUpFXTogglesMenu_cPowerUpFXTogglesMenu(this)` (0x24b7d0): build the power-up FX
/// debug menu page, its 17 items and their gp bindings, install the vtable and add the items
/// in order. Returns whole `this`.
pub fn power_up_fx_toggles_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let title = item_at(me, PU_TITLE);
    let space = item_at(me, PU_SPACE);
    let enable_streamers = item_at(me, PU_ENABLE_STREAMERS);
    let enable_screen_blur = item_at(me, PU_ENABLE_SCREEN_BLUR);
    let max_blur_percent = item_at(me, PU_MAX_BLUR_PERCENT);
    let blur_on_rate = item_at(me, PU_BLUR_ON_RATE);
    let blur_off_rate = item_at(me, PU_BLUR_OFF_RATE);
    let blur_active_speed = item_at(me, PU_BLUR_ACTIVE_SPEED);
    let blur_full_speed = item_at(me, PU_BLUR_FULL_SPEED);
    let boost_time_before_blur = item_at(me, PU_BOOST_TIME_BEFORE_BLUR);
    let test_trick_boost = item_at(me, PU_TEST_TRICK_BOOST);
    let enable_speed_boost_fx = item_at(me, PU_ENABLE_SPEED_BOOST_FX);
    let uber_state_test = item_at(me, PU_UBER_STATE_TEST);
    let super_uber_state_test = item_at(me, PU_SUPER_UBER_STATE_TEST);
    let test_speed_boost_ribbon = item_at(me, PU_TEST_SPEED_BOOST_RIBBON);
    let test_red_ribbon = item_at(me, PU_TEST_RED_RIBBON);
    let test_orange_ribbon = item_at(me, PU_TEST_ORANGE_RIBBON);

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(PU_VTBL), PU_VTABLE_VALUE as u64);
    gcall(c, LABEL_ITEM_CTOR, [title, PU_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [space, SPACER_HEIGHT])?;

    int_item(
        c,
        enable_streamers,
        0,
        PU_VAR_ENABLE_STREAMERS,
        0,
        1,
        PU_NAME_ENABLE_STREAMERS,
    )?;
    int_item(
        c,
        enable_screen_blur,
        1,
        PU_VAR_ENABLE_SCREEN_BLUR,
        0,
        1,
        PU_NAME_ENABLE_SCREEN_BLUR,
    )?;
    float_item(
        c,
        max_blur_percent,
        2,
        PU_VAR_MAX_BLUR_PERCENT,
        PU_NAME_MAX_BLUR_PERCENT,
        F_ZERO,
        F_ONE,
    )?;
    float_item(
        c,
        blur_on_rate,
        3,
        PU_VAR_BLUR_ON_RATE,
        PU_NAME_BLUR_ON_RATE,
        F_ZERO,
        F_SIXTY,
    )?;
    float_item(
        c,
        blur_off_rate,
        4,
        PU_VAR_BLUR_OFF_RATE,
        PU_NAME_BLUR_OFF_RATE,
        F_ZERO,
        F_SIXTY,
    )?;
    float_item(
        c,
        blur_active_speed,
        5,
        PU_VAR_BLUR_ACTIVE_SPEED,
        PU_NAME_BLUR_ACTIVE_SPEED,
        F_ZERO,
        F_HUNDRED_TWENTY,
    )?;
    float_item(
        c,
        blur_full_speed,
        6,
        PU_VAR_BLUR_FULL_SPEED,
        PU_NAME_BLUR_FULL_SPEED,
        F_ZERO,
        F_HUNDRED_TWENTY,
    )?;
    int_item(
        c,
        boost_time_before_blur,
        7,
        PU_VAR_BOOST_TIME_BEFORE_BLUR,
        0,
        100,
        PU_NAME_BOOST_TIME_BEFORE_BLUR,
    )?;
    int_item(
        c,
        test_trick_boost,
        8,
        PU_VAR_TEST_TRICK_BOOST,
        0,
        1,
        PU_NAME_TEST_TRICK_BOOST,
    )?;
    int_item(
        c,
        enable_speed_boost_fx,
        9,
        PU_VAR_ENABLE_SPEED_BOOST_FX,
        0,
        1,
        PU_NAME_ENABLE_SPEED_BOOST_FX,
    )?;
    int_item(
        c,
        uber_state_test,
        10,
        PU_VAR_UBER_STATE_TEST,
        0,
        1,
        PU_NAME_UBER_STATE_TEST,
    )?;
    int_item(
        c,
        super_uber_state_test,
        11,
        PU_VAR_SUPER_UBER_STATE_TEST,
        0,
        1,
        PU_NAME_SUPER_UBER_STATE_TEST,
    )?;
    int_item(
        c,
        test_speed_boost_ribbon,
        12,
        PU_VAR_TEST_SPEED_BOOST_RIBBON,
        0,
        1,
        PU_NAME_TEST_SPEED_BOOST_RIBBON,
    )?;
    int_item(
        c,
        test_red_ribbon,
        13,
        PU_VAR_TEST_RED_RIBBON,
        0,
        1,
        PU_NAME_TEST_RED_RIBBON,
    )?;
    int_item(
        c,
        test_orange_ribbon,
        14,
        PU_VAR_TEST_ORANGE_RIBBON,
        0,
        1,
        PU_NAME_TEST_ORANGE_RIBBON,
    )?;

    for item in [
        title,
        space,
        enable_streamers,
        enable_screen_blur,
        max_blur_percent,
        blur_on_rate,
        blur_off_rate,
        blur_active_speed,
        blur_full_speed,
        boost_time_before_blur,
        test_trick_boost,
        enable_speed_boost_fx,
        uber_state_test,
        super_uber_state_test,
        test_speed_boost_ribbon,
        test_red_ribbon,
        test_orange_ribbon,
    ] {
        add_item(c, this, item)?;
    }
    Ok(this)
}

// --- SnowfallTogglesMenu_ctor (0x24bbe8). ------------------------------------------------------

/// `cSnowfallTogglesMenu_cSnowfallTogglesMenu(this)` (0x24bbe8): build the snowfall debug
/// menu page, its 14 items and their gp bindings, install the vtable and add the items in
/// order. Returns whole `this`.
pub fn snowfall_toggles_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let title = item_at(me, SNOWFALL_TITLE);
    let space = item_at(me, SNOWFALL_SPACE);
    let enable_test_values = item_at(me, SNOWFALL_ENABLE_TEST_VALUES);
    let intensity = item_at(me, SNOWFALL_INTENSITY);
    let wind = item_at(me, SNOWFALL_WIND);
    let flake_size = item_at(me, SNOWFALL_FLAKE_SIZE);
    let wind_rotation = item_at(me, SNOWFALL_WIND_ROTATION);
    let flurries = item_at(me, SNOWFALL_FLURRIES);
    let gravity = item_at(me, SNOWFALL_GRAVITY);
    let fluff_intensity = item_at(me, SNOWFALL_FLUFF_INTENSITY);
    let fluff_wind = item_at(me, SNOWFALL_FLUFF_WIND);
    let flake_colour = item_at(me, SNOWFALL_FLAKE_COLOUR);
    let fluff_colour = item_at(me, SNOWFALL_FLUFF_COLOUR);
    let additive = item_at(me, SNOWFALL_ADDITIVE);

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(SNOWFALL_VTBL), SNOWFALL_VTABLE_VALUE as u64);
    gcall(c, LABEL_ITEM_CTOR, [title, SNOWFALL_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [space, SPACER_HEIGHT])?;

    int_item(
        c,
        enable_test_values,
        0,
        SNOWFALL_VAR_ENABLE_TEST_VALUES,
        0,
        1,
        SNOWFALL_NAME_ENABLE_TEST_VALUES,
    )?;
    float_item(
        c,
        intensity,
        1,
        SNOWFALL_VAR_INTENSITY,
        SNOWFALL_NAME_INTENSITY,
        F_ZERO,
        F_FOUR,
    )?;
    float_item(
        c,
        wind,
        2,
        SNOWFALL_VAR_WIND,
        SNOWFALL_NAME_WIND,
        F_ZERO,
        F_HUNDRED,
    )?;
    let flake_size_min = rd32(c, GP_BASE.wrapping_sub(LIT_SNOWFLAKE_MIN));
    float_item(
        c,
        flake_size,
        3,
        SNOWFALL_VAR_FLAKE_SIZE,
        SNOWFALL_NAME_FLAKE_SIZE,
        flake_size_min,
        F_TEN,
    )?;
    float_item(
        c,
        wind_rotation,
        4,
        SNOWFALL_VAR_WIND_ROTATION,
        SNOWFALL_NAME_WIND_ROTATION,
        F_ZERO,
        F_THREE_SIXTY,
    )?;
    float_item(
        c,
        flurries,
        5,
        SNOWFALL_VAR_FLURRIES,
        SNOWFALL_NAME_FLURRIES,
        F_ZERO,
        F_ONE,
    )?;
    float_item(
        c,
        gravity,
        6,
        SNOWFALL_VAR_GRAVITY,
        SNOWFALL_NAME_GRAVITY,
        F_NEG_TWO,
        F_FIVE,
    )?;
    float_item(
        c,
        fluff_intensity,
        7,
        SNOWFALL_VAR_FLUFF_INTENSITY,
        SNOWFALL_NAME_FLUFF_INTENSITY,
        F_ZERO,
        F_ONE,
    )?;
    float_item(
        c,
        fluff_wind,
        8,
        SNOWFALL_VAR_FLUFF_WIND,
        SNOWFALL_NAME_FLUFF_WIND,
        F_ZERO,
        F_HUNDRED,
    )?;
    argb_item(
        c,
        flake_colour,
        9,
        SNOWFALL_NAME_FLAKE_COLOUR,
        SNOWFALL_FLAKE_COLOUR_SWATCH,
    )?;
    argb_item(
        c,
        fluff_colour,
        10,
        SNOWFALL_NAME_FLUFF_COLOUR,
        SNOWFALL_FLUFF_COLOUR_SWATCH,
    )?;
    int_item(
        c,
        additive,
        11,
        SNOWFALL_VAR_ADDITIVE,
        0,
        1,
        SNOWFALL_NAME_ADDITIVE,
    )?;

    for item in [
        title,
        space,
        enable_test_values,
        intensity,
        wind,
        flake_size,
        wind_rotation,
        flurries,
        gravity,
        fluff_intensity,
        fluff_wind,
        flake_colour,
        fluff_colour,
        additive,
    ] {
        add_item(c, this, item)?;
    }
    Ok(this)
}

// --- TubeMenu_ctor (0x24cca0). -----------------------------------------------------------------

/// `cTubeMenu_cTubeMenu(this)` (0x24cca0): build the tube debug menu page, its eight items
/// and their gp bindings, install the vtable and add the items in order. Returns whole
/// `this`.
pub fn tube_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let title = item_at(me, TUBE_TITLE);
    let space = item_at(me, TUBE_SPACE);
    let enable = item_at(me, TUBE_ENABLE);
    let scale_width = item_at(me, TUBE_SCALE_WIDTH);
    let scale_height = item_at(me, TUBE_SCALE_HEIGHT);
    let red = item_at(me, TUBE_RED);
    let green = item_at(me, TUBE_GREEN);
    let blue = item_at(me, TUBE_BLUE);

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(TUBE_VTBL), TUBE_VTABLE_VALUE as u64);
    gcall(c, LABEL_ITEM_CTOR, [title, TUBE_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [space, SPACER_HEIGHT])?;

    int_item(c, enable, 0, TUBE_VAR_ENABLE, 0, 1, TUBE_NAME_ENABLE)?;
    float_item(
        c,
        scale_width,
        1,
        TUBE_VAR_SCALE_WIDTH,
        TUBE_NAME_SCALE_WIDTH,
        F_ZERO,
        F_THOUSAND,
    )?;
    float_item(
        c,
        scale_height,
        2,
        TUBE_VAR_SCALE_HEIGHT,
        TUBE_NAME_SCALE_HEIGHT,
        F_ZERO,
        F_THOUSAND,
    )?;
    int_item(c, red, 3, TUBE_VAR_RED, 0, 0xff, TUBE_NAME_RED)?;
    int_item(c, green, 4, TUBE_VAR_GREEN, 0, 0xff, TUBE_NAME_GREEN)?;
    int_item(c, blue, 5, TUBE_VAR_BLUE, 0, 0xff, TUBE_NAME_BLUE)?;

    for item in [
        title,
        space,
        enable,
        scale_width,
        scale_height,
        red,
        green,
        blue,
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

fn a_flags_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flags_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_power_up_fx_toggles_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = power_up_fx_toggles_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_snowfall_toggles_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snowfall_toggles_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_tube_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tube_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0024_b6d0, a_flags_menu_ctor, "FlagsMenu_ctor"),
    (
        0x0024_b7d0,
        a_power_up_fx_toggles_menu_ctor,
        "PowerUpFXTogglesMenu_ctor",
    ),
    (
        0x0024_bbe8,
        a_snowfall_toggles_menu_ctor,
        "SnowfallTogglesMenu_ctor",
    ),
    (0x0024_cca0, a_tube_menu_ctor, "TubeMenu_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::V0;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_9`).
    const GATE: u32 = DATA + 0x3390;
    const MAGIC: u32 = 0x5e24_000a;

    // Fixture range: DATA + 0x94_0000 .. DATA + 0x98_0000.
    const F: u32 = DATA + 0x94_0000;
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

    fn fake_argb_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_argb_ctor),
                ssx3_ee::s09::f_002d02b0__generated,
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
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D02B0),
                fake_argb_ctor,
                prev_cell(fake_argb_ctor),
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
                _ => full64(&mut r) & !0x3fff_ffff,
            };
            c.g[A0][0] = hi | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            fix(c, &mut r, seed);
        });
    }

    // --- FlagsMenu_ctor. ----------------------------------------------------------------------
    // Straight line: 9 calls (base, label, spacer, 2 int items, 4 add items).
    // Branches: normal return of every call and the unwind return at each of the 9 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0.

    pair!(
        old_flags_menu_ctor,
        new_flags_menu_ctor,
        ssx3_ee::s06::f_0024b6d0__generated,
        a_flags_menu_ctor
    );

    #[test]
    fn flags_menu_ctor_boundary() {
        run(
            old_flags_menu_ctor,
            new_flags_menu_ctor,
            0x0024_b6d0,
            9,
            8,
            &|_, _, _| {},
        );
    }

    // --- PowerUpFXTogglesMenu_ctor. -----------------------------------------------------------
    // Straight line: 35 calls (base, label, spacer, 10 int items, 5 float items, 17 add items).
    // Branches: normal return of every call and the unwind return at each of the 35 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0.

    pair!(
        old_power_up_fx_toggles_menu_ctor,
        new_power_up_fx_toggles_menu_ctor,
        ssx3_ee::s06::f_0024b7d0__generated,
        a_power_up_fx_toggles_menu_ctor
    );

    #[test]
    fn power_up_fx_toggles_menu_ctor_boundary() {
        run(
            old_power_up_fx_toggles_menu_ctor,
            new_power_up_fx_toggles_menu_ctor,
            0x0024_b7d0,
            35,
            8,
            &|_, _, _| {},
        );
    }

    // --- SnowfallTogglesMenu_ctor. ------------------------------------------------------------
    // Straight line: 29 calls (base, label, spacer, 2 int items, 8 float items, 2 ARGB items,
    // 1 int item, 14 add items). Branches: normal return of every call and the unwind return at
    // each of the 29 calls in turn; the vtable store sits between the base constructor and the
    // label constructor, as in the old body. Whole incoming `this` (with noncanonical upper
    // words) is forwarded to the page constructor and every addItem and returned in v0; the
    // flake-size float item's minimum comes from the seeded gp-relative `.lit4` word.

    pair!(
        old_snowfall_toggles_menu_ctor,
        new_snowfall_toggles_menu_ctor,
        ssx3_ee::s06::f_0024bbe8__generated,
        a_snowfall_toggles_menu_ctor
    );

    #[test]
    fn snowfall_toggles_menu_ctor_boundary() {
        run(
            old_snowfall_toggles_menu_ctor,
            new_snowfall_toggles_menu_ctor,
            0x0024_bbe8,
            29,
            8,
            &|c, r, _| {
                put32(c, GAME_GP.wrapping_sub(LIT_SNOWFLAKE_MIN), r.edge_f32());
            },
        );
    }

    // --- TubeMenu_ctor. -----------------------------------------------------------------------
    // Straight line: 17 calls (base, label, spacer, 4 int items, 2 float items, 8 add items).
    // Branches: normal return of every call and the unwind return at each of the 17 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0.

    pair!(
        old_tube_menu_ctor,
        new_tube_menu_ctor,
        ssx3_ee::s06::f_0024cca0__generated,
        a_tube_menu_ctor
    );

    #[test]
    fn tube_menu_ctor_boundary() {
        run(
            old_tube_menu_ctor,
            new_tube_menu_ctor,
            0x0024_cca0,
            17,
            8,
            &|_, _, _| {},
        );
    }
}
