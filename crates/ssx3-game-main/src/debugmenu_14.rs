//! `debugmenu_14` (main), native: the visual-effects test, plants, depth-fog and height-fog
//! debug menu constructors (`VisualEffectsTestMenu_ctor`, `PlantsMenu_ctor`, `DepthFogMenu_ctor`,
//! `HeightFogMenu_ctor`).
//!
//! Each constructor builds a menu page (`MenuSysPage_ctor`), installs the menu vtable at
//! `this + 0x12c`, constructs the title (`cNullMenuItem`) and spacer, then the menu's items
//! (`cIntMenuItem`, `cFloatMenuItem` or `cARGBMenuItem`) bound to their gp variables, and
//! appends every item to the page with index -1. The object and its items stay in guest RAM at
//! their original layout (named offsets below); the item constructors and page operations are
//! still register-level and are called by address so the call logs match the generated bodies'.
//!
//! Calls use `call_full` with whole 64-bit argument lanes. The page constructor and every
//! `cMenu_addItem` receive the whole incoming `this` (including noncanonical upper bits), which
//! is also returned whole. Item addresses are sign-extended low-word `this + offset` values;
//! gp variables and `.lit4` words are read through the current `gp` register at the points the
//! old bodies read them.
//!
//! Floats: no arithmetic is performed. Float bounds are raw IEEE bit patterns copied into
//! `f12`/`f13` (including the gp-relative `.lit4` words the plants and fog constructors load);
//! calls that are not float constructors leave `f12`/`f13` as the previous call left them, as
//! the old bodies do.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and item-address spills, saved
//! registers and callee-saved float registers, stale argument lanes for callees that ignore
//! them, and FPU register leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MenuSysPage_ctor(this)` (0x2caa58).
const PAGE_CTOR: u32 = 0x002c_aa58;
/// `cNullMenuItem_ctor(item, name)` (0x2cd2a0).
const LABEL_ITEM_CTOR: u32 = 0x002c_d2a0;
/// `cSpaceMenuItem_ctor(item, height)` (0x2cd350).
const SPACER_ITEM_CTOR: u32 = 0x002c_d350;
/// `cIntMenuItem_ctor(item, index, &var, min, max, name)` (0x2cd8f8).
const INT_ITEM_CTOR: u32 = 0x002c_d8f8;
/// `cFloatMenuItem_ctor(item, index, &var, name, min, max)` (0x2cdce8; bounds in f12/f13).
const FLOAT_ITEM_CTOR: u32 = 0x002c_dce8;
/// `cARGBMenuItem_ctor(item, index, label, colour)` (0x2d02b0).
const ARGB_ITEM_CTOR: u32 = 0x002d_02b0;
/// `cMenu_addItem(this, item, position)` (0x2cbcc8).
const PAGE_ADD_ITEM: u32 = 0x002c_bcc8;

// --- Shared guest layout and constants. --------------------------------------------------------

const MENU_VTABLE: u32 = 0x12c;
const TITLE_ITEM: u32 = 0x130;
const SPACE_ITEM: u32 = 0x14c;
const SPACER_HEIGHT: u32 = 0x28;

/// Negative integer bounds passed whole (sign-extended) in `a3` to `cIntMenuItem_ctor`.
const MINUS_640: u64 = 0xffff_ffff_ffff_fd80;
const MINUS_480: u64 = 0xffff_ffff_ffff_fe20;
const MINUS_255: u64 = 0xffff_ffff_ffff_ff01;
const MINUS_16: u64 = 0xffff_ffff_ffff_fff0;
const MINUS_1: u64 = u64::MAX;

/// Float bit patterns moved into `f12` (minimum) and `f13` (maximum).
const F32_ZERO: u32 = 0x0000_0000;
const F32_ONE: u32 = 0x3f80_0000;
const F32_TWO: u32 = 0x4000_0000;
const F32_NEG_FIVE: u32 = 0xc0a0_0000;
const F32_FIVE: u32 = 0x40a0_0000;
const F32_HUNDRED: u32 = 0x42c8_0000;
const F32_THOUSAND: u32 = 0x447a_0000;
const F32_THREE_SIXTY: u32 = 0x43b4_0000;

// --- cVisualEffectsTestMenu. -------------------------------------------------------------------

const VE_VTABLE: u32 = 0x0047_fc88;
const VE_TITLE: u32 = 0x0047_e038;

const VE_HUD_ENABLE_ITEM: u32 = 0x164;
const VE_SHOW_CURRENT_ELEMENT_ITEM: u32 = 0x194;
const VE_HUD_PRINT_ITEM: u32 = 0x1c4;
const VE_CURR_ELEMENT_ITEM: u32 = 0x1f4;
const VE_POSITION_X_ITEM: u32 = 0x224;
const VE_POSITION_Y_ITEM: u32 = 0x254;
const VE_SIZE_X_ITEM: u32 = 0x284;
const VE_SIZE_Y_ITEM: u32 = 0x2b4;
const VE_SCALE_X_ITEM: u32 = 0x2e4;
const VE_SCALE_Y_ITEM: u32 = 0x314;
const VE_ALPHA_ITEM: u32 = 0x344;
const VE_RED_ITEM: u32 = 0x374;
const VE_GREEN_ITEM: u32 = 0x3a4;
const VE_BLUE_ITEM: u32 = 0x3d4;
const VE_LAYER_OFFSET_ITEM: u32 = 0x404;
const VE_ENABLE_ITEM: u32 = 0x434;
const VE_LAYER_ID_ITEM: u32 = 0x464;

const VE_VAR_HUD_ENABLE: u32 = 0x1388;
const VE_VAR_SHOW_CURRENT_ELEMENT: u32 = 0x138c;
const VE_VAR_HUD_PRINT: u32 = 0x1390;
const VE_VAR_CURR_ELEMENT: u32 = 0x1394;
const VE_VAR_POSITION_X: u32 = 0x1398;
const VE_VAR_POSITION_Y: u32 = 0x139c;
const VE_VAR_SIZE_X: u32 = 0x13a0;
const VE_VAR_SIZE_Y: u32 = 0x13a4;
const VE_VAR_SCALE_X: u32 = 0x13a8;
const VE_VAR_SCALE_Y: u32 = 0x13ac;
const VE_VAR_ALPHA: u32 = 0x13b0;
const VE_VAR_RED: u32 = 0x13b4;
const VE_VAR_GREEN: u32 = 0x13b8;
const VE_VAR_BLUE: u32 = 0x13bc;
const VE_VAR_LAYER_OFFSET: u32 = 0x13c0;
const VE_VAR_ENABLE: u32 = 0x13c4;
const VE_VAR_LAYER_ID: u32 = 0x13c8;

const VE_NAME_HUD_ENABLE: u32 = 0x0047_e058;
const VE_NAME_SHOW_CURRENT_ELEMENT: u32 = 0x0047_e070;
const VE_NAME_HUD_PRINT: u32 = 0x0047_e088;
const VE_NAME_CURR_ELEMENT: u32 = 0x0047_e098;
const VE_NAME_POSITION_X: u32 = 0x0047_e0b0;
const VE_NAME_POSITION_Y: u32 = 0x0047_e0c0;
const VE_NAME_SIZE_X: u32 = 0x004a_2cf0;
const VE_NAME_SIZE_Y: u32 = 0x004a_2cf8;
const VE_NAME_SCALE_X: u32 = 0x004a_2d00;
const VE_NAME_SCALE_Y: u32 = 0x004a_2d08;
const VE_NAME_ALPHA: u32 = 0x004a_2d10;
const VE_NAME_RED: u32 = 0x004a_2d18;
const VE_NAME_GREEN: u32 = 0x004a_2d20;
const VE_NAME_BLUE: u32 = 0x004a_2d28;
const VE_NAME_LAYER_OFFSET: u32 = 0x0047_e0d0;
const VE_NAME_ENABLE: u32 = 0x0047_e0e0;
const VE_NAME_LAYER_ID: u32 = 0x0047_e100;

// --- cPlantsMenu. -------------------------------------------------------------------------------

const PLANTS_VTABLE: u32 = 0x0047_fc30;
const PLANTS_TITLE: u32 = 0x0047_e118;

const PLANTS_ENABLE_ITEM: u32 = 0x164;
const PLANTS_SWAY_AMPLITUDE_ITEM: u32 = 0x194;
const PLANTS_SWAY_OFFSET_ITEM: u32 = 0x1c8;
const PLANTS_BRANCH_AMPLITUDE_ITEM: u32 = 0x1fc;
const PLANTS_ROTATION_AMPLITUDE_ITEM: u32 = 0x230;
const PLANTS_POSITION_SCALE_ITEM: u32 = 0x264;
const PLANTS_SWAY_FREQUENCY_ITEM: u32 = 0x298;
const PLANTS_ROTATION_FREQUENCY_ITEM: u32 = 0x2c8;
const PLANTS_BRANCH_FREQUENCY_ITEM: u32 = 0x2fc;
const PLANTS_BRANCH_FREQUENCY2_ITEM: u32 = 0x330;
const PLANTS_SWAY_DIRECTION_ITEM: u32 = 0x364;
const PLANTS_BRANCH_DIRECTION_ITEM: u32 = 0x398;

const PLANTS_VAR_ENABLE: u32 = 0x1354;
const PLANTS_VAR_SWAY_AMPLITUDE: u32 = 0x1358;
const PLANTS_VAR_SWAY_OFFSET: u32 = 0x135c;
const PLANTS_VAR_BRANCH_AMPLITUDE: u32 = 0x1360;
const PLANTS_VAR_ROTATION_AMPLITUDE: u32 = 0x1364;
const PLANTS_VAR_POSITION_SCALE: u32 = 0x1368;
const PLANTS_VAR_SWAY_FREQUENCY: u32 = 0x136c;
const PLANTS_VAR_ROTATION_FREQUENCY: u32 = 0x1370;
const PLANTS_VAR_BRANCH_FREQUENCY: u32 = 0x1374;
const PLANTS_VAR_BRANCH_FREQUENCY2: u32 = 0x1378;
const PLANTS_VAR_SWAY_DIRECTION: u32 = 0x137c;
const PLANTS_VAR_BRANCH_DIRECTION: u32 = 0x1380;

const PLANTS_NAME_SWAY_AMPLITUDE: u32 = 0x0047_e128;
const PLANTS_NAME_SWAY_OFFSET: u32 = 0x0047_e138;
const PLANTS_NAME_BRANCH_AMPLITUDE: u32 = 0x0047_e148;
const PLANTS_NAME_ROTATION_AMPLITUDE: u32 = 0x0047_e160;
const PLANTS_NAME_POSITION_SCALE: u32 = 0x0047_e178;
const PLANTS_NAME_SWAY_FREQUENCY: u32 = 0x0047_e188;
const PLANTS_NAME_ROTATION_FREQUENCY: u32 = 0x0047_e1a8;
const PLANTS_NAME_BRANCH_FREQUENCY: u32 = 0x0047_e1c0;
const PLANTS_NAME_BRANCH_FREQUENCY2: u32 = 0x0047_e1e0;
const PLANTS_NAME_SWAY_DIRECTION: u32 = 0x0047_e200;
const PLANTS_NAME_BRANCH_DIRECTION: u32 = 0x0047_e210;

/// `.lit4` word at `gp - 0x5004` (the plants direction maximum, 360.0 in the image).
const LIT_PLANTS_ANGLE_MAX: u32 = 0x5004;

// --- cDepthFogMenu. -----------------------------------------------------------------------------

const DEPTH_VTABLE: u32 = 0x0047_fb80;
const DEPTH_TITLE: u32 = 0x0047_e460;

const DEPTH_ENABLE_ITEM: u32 = 0x164;
const DEPTH_OVERRIDE_WP_ITEM: u32 = 0x194;
const DEPTH_NEAR_PLANE_ITEM: u32 = 0x1c4;
const DEPTH_FAR_PLANE_ITEM: u32 = 0x1f8;
const DEPTH_EXPONENT_ITEM: u32 = 0x22c;
const DEPTH_DENSITY_ITEM: u32 = 0x25c;
const DEPTH_XBOX_DENSITY_SCALE_ITEM: u32 = 0x290;
const DEPTH_COLOUR_ITEM: u32 = 0x2c4;

const DEPTH_VAR_ENABLE: u32 = 0x1234;
const DEPTH_VAR_OVERRIDE_WP: u32 = 0x1238;
const DEPTH_VAR_NEAR_PLANE: u32 = 0x123c;
const DEPTH_VAR_FAR_PLANE: u32 = 0x1240;
const DEPTH_VAR_EXPONENT: u32 = 0x1244;
const DEPTH_VAR_DENSITY: u32 = 0x1248;
const DEPTH_VAR_XBOX_DENSITY_SCALE: u32 = 0x124c;

const DEPTH_NAME_OVERRIDE_WP: u32 = 0x0047_e238;
const DEPTH_NAME_NEAR_PLANE: u32 = 0x0047_e470;
const DEPTH_NAME_FAR_PLANE: u32 = 0x0047_e480;
const DEPTH_NAME_EXPONENT: u32 = 0x0047_e490;
const DEPTH_NAME_DENSITY: u32 = 0x004a_2d48;
const DEPTH_NAME_XBOX_DENSITY_SCALE: u32 = 0x0047_e4a0;
const DEPTH_COLOUR_LABEL: u32 = 0x004a_2d50;
const DEPTH_COLOUR_PTR: u32 = 0x0050_4720;

/// `.lit4` word at `gp - 0x5000` (the fog plane maximum, 100000.0 in the image).
const LIT_DEPTH_FAR_MAX: u32 = 0x5000;

// --- cHeightFogMenu. ----------------------------------------------------------------------------

const HEIGHT_VTABLE: u32 = 0x0047_fb28;
const HEIGHT_TITLE: u32 = 0x0047_e4c0;

const HEIGHT_ENABLE_ITEM: u32 = 0x164;
const HEIGHT_START_HEIGHT_ITEM: u32 = 0x194;
const HEIGHT_THICKNESS_ITEM: u32 = 0x1c8;

const HEIGHT_VAR_ENABLE: u32 = 0x12c4;
const HEIGHT_VAR_START_HEIGHT: u32 = 0x12c8;
const HEIGHT_VAR_THICKNESS: u32 = 0x12cc;

const HEIGHT_NAME_START_HEIGHT: u32 = 0x0047_e4d0;
const HEIGHT_NAME_THICKNESS: u32 = 0x0047_e4e0;

/// `.lit4` words read by the height-fog float item constructors.
const LIT_START_HEIGHT_MIN: u32 = 0x4ffc;
const LIT_START_HEIGHT_MAX: u32 = 0x4ff8;
const LIT_THICKNESS_MIN: u32 = 0x4ff4;
const LIT_THICKNESS_MAX: u32 = 0x4ff0;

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
fn item_addr(this: u32, off: u32) -> u64 {
    sx(this.wrapping_add(off))
}

#[inline]
fn gp_addr(c: &Cpu, off: u32) -> u64 {
    sx((c.g[GP][0] as u32).wrapping_add(off))
}

/// Read the 32-bit `.lit4` word at `gp - off` (the low word of the guest load).
#[inline]
fn lit32(c: &mut Cpu, off: u32) -> u32 {
    c.lw((c.g[GP][0] as u32).wrapping_sub(off)) as u32
}

fn page_ctor(c: &mut Cpu, this_full: u64) -> R<()> {
    call_full(c, PAGE_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

fn label_item(c: &mut Cpu, item: u64, name: u32) -> R<()> {
    call_full(c, LABEL_ITEM_CTOR, [item, sx(name), 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

fn spacer_item(c: &mut Cpu, item: u64) -> R<()> {
    call_full(
        c,
        SPACER_ITEM_CTOR,
        [item, sx(SPACER_HEIGHT), 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

fn int_item(c: &mut Cpu, item: u64, index: u32, var: u32, min: u64, max: u32, name: u32) -> R<()> {
    call_full(
        c,
        INT_ITEM_CTOR,
        [
            item,
            index as u64,
            gp_addr(c, var),
            min,
            max as u64,
            sx(name),
            0,
            0,
        ],
    )?;
    Ok(())
}

fn float_item(
    c: &mut Cpu,
    item: u64,
    index: u32,
    var: u32,
    name: u32,
    min_bits: u32,
    max_bits: u32,
) -> R<()> {
    c.f[12] = min_bits;
    c.f[13] = max_bits;
    call_full(
        c,
        FLOAT_ITEM_CTOR,
        [item, index as u64, gp_addr(c, var), sx(name), 0, 0, 0, 0],
    )?;
    Ok(())
}

fn argb_item(c: &mut Cpu, item: u64, index: u32, label: u32, colour: u32) -> R<()> {
    call_full(
        c,
        ARGB_ITEM_CTOR,
        [item, index as u64, sx(label), sx(colour), 0, 0, 0, 0],
    )?;
    Ok(())
}

fn add_item(c: &mut Cpu, this_full: u64, item: u64) -> R<()> {
    call_full(c, PAGE_ADD_ITEM, [this_full, item, u64::MAX, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- VisualEffectsTestMenu_ctor (0x248970). ----------------------------------------------------

/// `cVisualEffectsTestMenu_cVisualEffectsTestMenu(this)` (0x248970): construct the visual-effects
/// test page, its title, spacer and 17 int rows bound to their gp variables, install the vtable
/// and append all 19 items in order. Returns whole `this`.
///
/// Straight-line apart from unwind returns after any of the 39 calls; no data-dependent branches.
pub fn visual_effects_test_menu_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let title = item_addr(this, TITLE_ITEM);
    let space = item_addr(this, SPACE_ITEM);
    let hud_enable = item_addr(this, VE_HUD_ENABLE_ITEM);
    let show_current_element = item_addr(this, VE_SHOW_CURRENT_ELEMENT_ITEM);
    let hud_print = item_addr(this, VE_HUD_PRINT_ITEM);
    let curr_element = item_addr(this, VE_CURR_ELEMENT_ITEM);
    let position_x = item_addr(this, VE_POSITION_X_ITEM);
    let position_y = item_addr(this, VE_POSITION_Y_ITEM);
    let size_x = item_addr(this, VE_SIZE_X_ITEM);
    let size_y = item_addr(this, VE_SIZE_Y_ITEM);
    let scale_x = item_addr(this, VE_SCALE_X_ITEM);
    let scale_y = item_addr(this, VE_SCALE_Y_ITEM);
    let alpha = item_addr(this, VE_ALPHA_ITEM);
    let red = item_addr(this, VE_RED_ITEM);
    let green = item_addr(this, VE_GREEN_ITEM);
    let blue = item_addr(this, VE_BLUE_ITEM);
    let layer_offset = item_addr(this, VE_LAYER_OFFSET_ITEM);
    let enable = item_addr(this, VE_ENABLE_ITEM);
    let layer_id = item_addr(this, VE_LAYER_ID_ITEM);

    page_ctor(c, this_full)?;
    c.sw(this.wrapping_add(MENU_VTABLE), VE_VTABLE as u64);
    label_item(c, title, VE_TITLE)?;
    spacer_item(c, space)?;

    int_item(
        c,
        hud_enable,
        0,
        VE_VAR_HUD_ENABLE,
        0,
        1,
        VE_NAME_HUD_ENABLE,
    )?;
    int_item(
        c,
        show_current_element,
        1,
        VE_VAR_SHOW_CURRENT_ELEMENT,
        0,
        1,
        VE_NAME_SHOW_CURRENT_ELEMENT,
    )?;
    int_item(c, hud_print, 2, VE_VAR_HUD_PRINT, 0, 1, VE_NAME_HUD_PRINT)?;
    int_item(
        c,
        curr_element,
        3,
        VE_VAR_CURR_ELEMENT,
        0,
        1000,
        VE_NAME_CURR_ELEMENT,
    )?;
    int_item(
        c,
        position_x,
        4,
        VE_VAR_POSITION_X,
        MINUS_640,
        640,
        VE_NAME_POSITION_X,
    )?;
    int_item(
        c,
        position_y,
        5,
        VE_VAR_POSITION_Y,
        MINUS_480,
        480,
        VE_NAME_POSITION_Y,
    )?;
    int_item(c, size_x, 6, VE_VAR_SIZE_X, MINUS_640, 640, VE_NAME_SIZE_X)?;
    int_item(c, size_y, 7, VE_VAR_SIZE_Y, MINUS_640, 640, VE_NAME_SIZE_Y)?;
    int_item(
        c,
        scale_x,
        8,
        VE_VAR_SCALE_X,
        MINUS_1,
        1000,
        VE_NAME_SCALE_X,
    )?;
    int_item(
        c,
        scale_y,
        9,
        VE_VAR_SCALE_Y,
        MINUS_1,
        1000,
        VE_NAME_SCALE_Y,
    )?;
    int_item(c, alpha, 10, VE_VAR_ALPHA, MINUS_255, 255, VE_NAME_ALPHA)?;
    int_item(c, red, 11, VE_VAR_RED, MINUS_255, 255, VE_NAME_RED)?;
    int_item(c, green, 12, VE_VAR_GREEN, MINUS_255, 255, VE_NAME_GREEN)?;
    int_item(c, blue, 13, VE_VAR_BLUE, MINUS_255, 255, VE_NAME_BLUE)?;
    int_item(
        c,
        layer_offset,
        14,
        VE_VAR_LAYER_OFFSET,
        MINUS_16,
        16,
        VE_NAME_LAYER_OFFSET,
    )?;
    int_item(c, enable, 15, VE_VAR_ENABLE, 0, 1, VE_NAME_ENABLE)?;
    int_item(c, layer_id, 16, VE_VAR_LAYER_ID, 0, 100, VE_NAME_LAYER_ID)?;

    for item in [
        title,
        space,
        hud_enable,
        show_current_element,
        hud_print,
        curr_element,
        position_x,
        position_y,
        size_x,
        size_y,
        scale_x,
        scale_y,
        alpha,
        red,
        green,
        blue,
        layer_offset,
        enable,
        layer_id,
    ] {
        add_item(c, this_full, item)?;
    }
    Ok(this_full)
}

// --- PlantsMenu_ctor (0x248dc8). ---------------------------------------------------------------

/// `cPlantsMenu_cPlantsMenu(this)` (0x248dc8): construct the plants page, its title, spacer and
/// 12 rows (int and float items bound to their gp variables), install the vtable and append all
/// 14 items in order. Returns whole `this`.
///
/// Straight-line apart from unwind returns after any of the 29 calls; no data-dependent branches.
pub fn plants_menu_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let title = item_addr(this, TITLE_ITEM);
    let space = item_addr(this, SPACE_ITEM);
    let enable = item_addr(this, PLANTS_ENABLE_ITEM);
    let sway_amplitude = item_addr(this, PLANTS_SWAY_AMPLITUDE_ITEM);
    let sway_offset = item_addr(this, PLANTS_SWAY_OFFSET_ITEM);
    let branch_amplitude = item_addr(this, PLANTS_BRANCH_AMPLITUDE_ITEM);
    let rotation_amplitude = item_addr(this, PLANTS_ROTATION_AMPLITUDE_ITEM);
    let position_scale = item_addr(this, PLANTS_POSITION_SCALE_ITEM);
    let sway_frequency = item_addr(this, PLANTS_SWAY_FREQUENCY_ITEM);
    let rotation_frequency = item_addr(this, PLANTS_ROTATION_FREQUENCY_ITEM);
    let branch_frequency = item_addr(this, PLANTS_BRANCH_FREQUENCY_ITEM);
    let branch_frequency2 = item_addr(this, PLANTS_BRANCH_FREQUENCY2_ITEM);
    let sway_direction = item_addr(this, PLANTS_SWAY_DIRECTION_ITEM);
    let branch_direction = item_addr(this, PLANTS_BRANCH_DIRECTION_ITEM);

    page_ctor(c, this_full)?;
    let angle_max = lit32(c, LIT_PLANTS_ANGLE_MAX);
    c.sw(this.wrapping_add(MENU_VTABLE), PLANTS_VTABLE as u64);
    label_item(c, title, PLANTS_TITLE)?;
    spacer_item(c, space)?;

    int_item(c, enable, 0, PLANTS_VAR_ENABLE, 0, 2, 0x004a_2d30)?;
    float_item(
        c,
        sway_amplitude,
        1,
        PLANTS_VAR_SWAY_AMPLITUDE,
        PLANTS_NAME_SWAY_AMPLITUDE,
        F32_ZERO,
        F32_TWO,
    )?;
    float_item(
        c,
        sway_offset,
        2,
        PLANTS_VAR_SWAY_OFFSET,
        PLANTS_NAME_SWAY_OFFSET,
        F32_NEG_FIVE,
        F32_FIVE,
    )?;
    float_item(
        c,
        branch_amplitude,
        3,
        PLANTS_VAR_BRANCH_AMPLITUDE,
        PLANTS_NAME_BRANCH_AMPLITUDE,
        F32_ZERO,
        F32_TWO,
    )?;
    float_item(
        c,
        rotation_amplitude,
        4,
        PLANTS_VAR_ROTATION_AMPLITUDE,
        PLANTS_NAME_ROTATION_AMPLITUDE,
        F32_ZERO,
        F32_TWO,
    )?;
    float_item(
        c,
        position_scale,
        5,
        PLANTS_VAR_POSITION_SCALE,
        PLANTS_NAME_POSITION_SCALE,
        F32_ZERO,
        F32_THOUSAND,
    )?;
    int_item(
        c,
        sway_frequency,
        6,
        PLANTS_VAR_SWAY_FREQUENCY,
        0,
        6000,
        PLANTS_NAME_SWAY_FREQUENCY,
    )?;
    float_item(
        c,
        rotation_frequency,
        7,
        PLANTS_VAR_ROTATION_FREQUENCY,
        PLANTS_NAME_ROTATION_FREQUENCY,
        F32_ZERO,
        angle_max,
    )?;
    float_item(
        c,
        branch_frequency,
        8,
        PLANTS_VAR_BRANCH_FREQUENCY,
        PLANTS_NAME_BRANCH_FREQUENCY,
        F32_ZERO,
        angle_max,
    )?;
    float_item(
        c,
        branch_frequency2,
        9,
        PLANTS_VAR_BRANCH_FREQUENCY2,
        PLANTS_NAME_BRANCH_FREQUENCY2,
        F32_ZERO,
        angle_max,
    )?;
    float_item(
        c,
        sway_direction,
        10,
        PLANTS_VAR_SWAY_DIRECTION,
        PLANTS_NAME_SWAY_DIRECTION,
        F32_ZERO,
        F32_THREE_SIXTY,
    )?;
    float_item(
        c,
        branch_direction,
        11,
        PLANTS_VAR_BRANCH_DIRECTION,
        PLANTS_NAME_BRANCH_DIRECTION,
        F32_ZERO,
        F32_THREE_SIXTY,
    )?;

    for item in [
        title,
        space,
        enable,
        sway_amplitude,
        sway_offset,
        branch_amplitude,
        rotation_amplitude,
        position_scale,
        sway_frequency,
        rotation_frequency,
        branch_frequency,
        branch_frequency2,
        sway_direction,
        branch_direction,
    ] {
        add_item(c, this_full, item)?;
    }
    Ok(this_full)
}

// --- DepthFogMenu_ctor (0x2498a0). -------------------------------------------------------------

/// `cDepthFogMenu_cDepthFogMenu(this)` (0x2498a0): construct the depth-fog page, its title,
/// spacer and eight items (int, float and colour rows bound to their globals), install the vtable
/// and append all ten items in order. Returns whole `this`.
///
/// Straight-line apart from unwind returns after any of the 21 calls; no data-dependent branches.
pub fn depth_fog_menu_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let title = item_addr(this, TITLE_ITEM);
    let space = item_addr(this, SPACE_ITEM);
    let enable = item_addr(this, DEPTH_ENABLE_ITEM);
    let override_wp = item_addr(this, DEPTH_OVERRIDE_WP_ITEM);
    let near_plane = item_addr(this, DEPTH_NEAR_PLANE_ITEM);
    let far_plane = item_addr(this, DEPTH_FAR_PLANE_ITEM);
    let exponent = item_addr(this, DEPTH_EXPONENT_ITEM);
    let density = item_addr(this, DEPTH_DENSITY_ITEM);
    let xbox_density_scale = item_addr(this, DEPTH_XBOX_DENSITY_SCALE_ITEM);
    let colour = item_addr(this, DEPTH_COLOUR_ITEM);

    page_ctor(c, this_full)?;
    let plane_max = lit32(c, LIT_DEPTH_FAR_MAX);
    c.sw(this.wrapping_add(MENU_VTABLE), DEPTH_VTABLE as u64);
    label_item(c, title, DEPTH_TITLE)?;
    spacer_item(c, space)?;

    int_item(c, enable, 0, DEPTH_VAR_ENABLE, 0, 1, 0x004a_2d30)?;
    int_item(
        c,
        override_wp,
        1,
        DEPTH_VAR_OVERRIDE_WP,
        0,
        1,
        DEPTH_NAME_OVERRIDE_WP,
    )?;
    float_item(
        c,
        near_plane,
        2,
        DEPTH_VAR_NEAR_PLANE,
        DEPTH_NAME_NEAR_PLANE,
        F32_ONE,
        plane_max,
    )?;
    float_item(
        c,
        far_plane,
        3,
        DEPTH_VAR_FAR_PLANE,
        DEPTH_NAME_FAR_PLANE,
        F32_ONE,
        plane_max,
    )?;
    int_item(
        c,
        exponent,
        4,
        DEPTH_VAR_EXPONENT,
        0,
        2,
        DEPTH_NAME_EXPONENT,
    )?;
    float_item(
        c,
        density,
        5,
        DEPTH_VAR_DENSITY,
        DEPTH_NAME_DENSITY,
        F32_ZERO,
        F32_HUNDRED,
    )?;
    float_item(
        c,
        xbox_density_scale,
        6,
        DEPTH_VAR_XBOX_DENSITY_SCALE,
        DEPTH_NAME_XBOX_DENSITY_SCALE,
        F32_ZERO,
        F32_ONE,
    )?;
    argb_item(c, colour, 7, DEPTH_COLOUR_LABEL, DEPTH_COLOUR_PTR)?;

    for item in [
        title,
        space,
        enable,
        override_wp,
        near_plane,
        far_plane,
        exponent,
        density,
        xbox_density_scale,
        colour,
    ] {
        add_item(c, this_full, item)?;
    }
    Ok(this_full)
}

// --- HeightFogMenu_ctor (0x249b28). ------------------------------------------------------------

/// `cHeightFogMenu_cHeightFogMenu(this)` (0x249b28): construct the height-fog page, its title,
/// spacer and three items (enable int, start-height and thickness floats), install the vtable and
/// append all five items in order. Returns whole `this`.
///
/// Straight-line apart from unwind returns after any of the 11 calls; no data-dependent branches.
pub fn height_fog_menu_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let title = item_addr(this, TITLE_ITEM);
    let space = item_addr(this, SPACE_ITEM);
    let enable = item_addr(this, HEIGHT_ENABLE_ITEM);
    let start_height = item_addr(this, HEIGHT_START_HEIGHT_ITEM);
    let thickness = item_addr(this, HEIGHT_THICKNESS_ITEM);

    page_ctor(c, this_full)?;
    c.sw(this.wrapping_add(MENU_VTABLE), HEIGHT_VTABLE as u64);
    label_item(c, title, HEIGHT_TITLE)?;
    spacer_item(c, space)?;

    int_item(c, enable, 0, HEIGHT_VAR_ENABLE, 0, 1, 0x004a_2d30)?;
    let start_height_min = lit32(c, LIT_START_HEIGHT_MIN);
    let start_height_max = lit32(c, LIT_START_HEIGHT_MAX);
    float_item(
        c,
        start_height,
        1,
        HEIGHT_VAR_START_HEIGHT,
        HEIGHT_NAME_START_HEIGHT,
        start_height_min,
        start_height_max,
    )?;
    let thickness_min = lit32(c, LIT_THICKNESS_MIN);
    let thickness_max = lit32(c, LIT_THICKNESS_MAX);
    float_item(
        c,
        thickness,
        2,
        HEIGHT_VAR_THICKNESS,
        HEIGHT_NAME_THICKNESS,
        thickness_min,
        thickness_max,
    )?;

    for item in [title, space, enable, start_height, thickness] {
        add_item(c, this_full, item)?;
    }
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_visual_effects_test_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = visual_effects_test_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_plants_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = plants_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_depth_fog_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = depth_fog_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_height_fog_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = height_fog_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0024_8970,
        a_visual_effects_test_menu_ctor,
        "VisualEffectsTestMenu_ctor",
    ),
    (0x0024_8dc8, a_plants_menu_ctor, "PlantsMenu_ctor"),
    (0x0024_98a0, a_depth_fog_menu_ctor, "DepthFogMenu_ctor"),
    (0x0024_9b28, a_height_fog_menu_ctor, "HeightFogMenu_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_14`).
    const GATE: u32 = DATA + 0x33e0;
    const MAGIC: u32 = 0x5e24_000f;

    /// Private fixture range: `DATA + 0xa8_0000 .. DATA + 0xac_0000`.
    const F: u32 = DATA + 0xa8_0000;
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
        if n < 48 {
            let rec = JOURNAL + 0x40 * n;
            for &(off, v) in lanes {
                c.bus.write64(rec + off, v);
            }
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------
    // Each journals only the argument lanes the real callee reads, into the per-call record in
    // RAM, so the whole 64-bit lanes and the registers the call log does not compare (t0/t1) are
    // checked by the RAM diff. The unwinding call at LOG_UNWIND_AT leaves a deterministic marker
    // in v0 and never returns to the generated return address.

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
            c.g[GP][0] = GAME_GP as u64;
            put32(c, fakes::LOG_COUNT, 0);
            put32(
                c,
                fakes::LOG_UNWIND_AT,
                if unwind_at > 0 {
                    unwind_at - 1
                } else {
                    u32::MAX
                },
            );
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

    // --- VisualEffectsTestMenu_ctor. ---------------------------------------------------------
    // Straight line: 39 calls (base, label, spacer, 17 int items, 19 add items).
    // Branches: normal return of every call and the unwind return at each of the 39 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0. No float items, so f12/f13 stay
    // as scrambled by the fixture.

    pair!(
        old_visual_effects_test_menu_ctor,
        new_visual_effects_test_menu_ctor,
        ssx3_ee::s06::f_00248970__generated,
        a_visual_effects_test_menu_ctor
    );

    #[test]
    fn visual_effects_test_menu_ctor_boundary() {
        run(
            old_visual_effects_test_menu_ctor,
            new_visual_effects_test_menu_ctor,
            0x0024_8970,
            39,
            8,
            &|_, _, _| {},
        );
    }

    // --- PlantsMenu_ctor. --------------------------------------------------------------------
    // Straight line: 29 calls (base, label, spacer, 1 int item, 5 float items, 1 int item,
    // 5 float items, 14 add items).
    // Branches: normal return of every call and the unwind return at each of the 29 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0. The direction float bounds come
    // from the seeded gp-relative `.lit4` word at gp-0x5004.

    pair!(
        old_plants_menu_ctor,
        new_plants_menu_ctor,
        ssx3_ee::s06::f_00248dc8__generated,
        a_plants_menu_ctor
    );

    #[test]
    fn plants_menu_ctor_boundary() {
        run(
            old_plants_menu_ctor,
            new_plants_menu_ctor,
            0x0024_8dc8,
            29,
            8,
            &|c, r, _| {
                put32(c, GAME_GP.wrapping_sub(LIT_PLANTS_ANGLE_MAX), r.edge_f32());
            },
        );
    }

    // --- DepthFogMenu_ctor. ------------------------------------------------------------------
    // Straight line: 21 calls (base, label, spacer, 4 int items, 3 float items, 1 colour item,
    // 10 add items).
    // Branches: normal return of every call and the unwind return at each of the 21 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0. The near/far plane maximum
    // comes from the seeded gp-relative `.lit4` word at gp-0x5000.

    pair!(
        old_depth_fog_menu_ctor,
        new_depth_fog_menu_ctor,
        ssx3_ee::s06::f_002498a0__generated,
        a_depth_fog_menu_ctor
    );

    #[test]
    fn depth_fog_menu_ctor_boundary() {
        run(
            old_depth_fog_menu_ctor,
            new_depth_fog_menu_ctor,
            0x0024_98a0,
            21,
            8,
            &|c, r, _| {
                put32(c, GAME_GP.wrapping_sub(LIT_DEPTH_FAR_MAX), r.edge_f32());
            },
        );
    }

    // --- HeightFogMenu_ctor. -----------------------------------------------------------------
    // Straight line: 11 calls (base, label, spacer, 1 int item, 2 float items, 5 add items).
    // Branches: normal return of every call and the unwind return at each of the 11 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0. The float bounds come from the
    // four seeded gp-relative `.lit4` words at gp-0x4ffc..0x4ff0.

    pair!(
        old_height_fog_menu_ctor,
        new_height_fog_menu_ctor,
        ssx3_ee::s06::f_00249b28__generated,
        a_height_fog_menu_ctor
    );

    #[test]
    fn height_fog_menu_ctor_boundary() {
        run(
            old_height_fog_menu_ctor,
            new_height_fog_menu_ctor,
            0x0024_9b28,
            11,
            8,
            &|c, r, _| {
                put32(c, GAME_GP.wrapping_sub(LIT_START_HEIGHT_MIN), r.edge_f32());
                put32(c, GAME_GP.wrapping_sub(LIT_START_HEIGHT_MAX), r.edge_f32());
                put32(c, GAME_GP.wrapping_sub(LIT_THICKNESS_MIN), r.edge_f32());
                put32(c, GAME_GP.wrapping_sub(LIT_THICKNESS_MAX), r.edge_f32());
            },
        );
    }
}
