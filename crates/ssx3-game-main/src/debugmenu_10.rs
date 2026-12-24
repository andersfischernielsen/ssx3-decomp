//! `debugmenu_10` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-debugmenu-10`): the path-arrow and visual-effects main-menu constructors, the
//! visual-effects main menu's focus wrappers and the light-glow menu destructor.
//!
//! The menu objects and their embedded items stay in guest RAM at their original layout through
//! the named offsets below. Calls into code that is still register-level go through `call_full`
//! or `gcall` by address with whole 64-bit argument lanes (same-unit calls included, so the call
//! logs match the generated bodies'). The constructors install only the menu vtable word; every
//! item constructor and page operation is still register-level. The focus wrappers forward the
//! whole incoming `this` (and, for `OnActivate`, the whole `menuSys` word that `MenuSysPage_OnActivate`
//! stores at `this + 0x124`) and pass the callee's whole 64-bit result through.
//!
//! Floats: no arithmetic is performed; the constructor bounds are raw IEEE bit patterns moved
//! into `f12`/`f13`. Not reproduced on purpose: cycle charges, guest stack frames and frame-slot
//! item spills, saved registers and callee-saved float registers, stale argument lanes for
//! callees that ignore them, and FPU leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MenuSysPage_ctor(this)` (0x2caa58).
const PAGE_CTOR: u32 = 0x002c_aa58;
/// The title/null item constructor `(item, name)` (0x2cd2a0).
const TITLE_ITEM_CTOR: u32 = 0x002c_d2a0;
/// `cSpaceMenuItem_ctor(item, height)` (0x2cd350).
const SPACER_ITEM_CTOR: u32 = 0x002c_d350;
/// `cIntMenuItem_ctor(item, index, &gp[var], min, max, name)` (0x2cd8f8).
const INT_ITEM_CTOR: u32 = 0x002c_d8f8;
/// `cFloatMenuItem_ctor(item, index, &gp[var], name)` with bounds in `f12`/`f13` (0x2cdce8).
const FLOAT_ITEM_CTOR: u32 = 0x002c_dce8;
/// `cSubMenuItem_ctor(item, name, extra)` (0x2cccc8).
const SUBMENU_ITEM_CTOR: u32 = 0x002c_ccc8;
/// `MenuSysPage_InsertItem(this, item, -1)` (0x2cbcc8).
const PAGE_ADD_ITEM: u32 = 0x002c_bcc8;
/// `MenuSysItem_dtor(item, flags)` (0x2ca280).
const MENU_ITEM_DTOR: u32 = 0x002c_a280;
/// `MenuSysPage_dtor(page, flags)` (0x2caa80).
const MENU_PAGE_DTOR: u32 = 0x002c_aa80;
/// `MenuSysPage_OnActivate(this, menuSys)` (0x2cbf60).
const MENU_PAGE_ON_ACTIVATE: u32 = 0x002c_bf60;
/// `MenuSysPage_OnDeactivate(this)` (0x2cbfd0).
const MENU_PAGE_ON_DEACTIVATE: u32 = 0x002c_bfd0;

/// The member destructor flags: destroy in place, do not delete.
const MEMBER_FLAGS: u64 = 2;
/// Spacer height (`cSpaceMenuItem` argument).
const SPACER_HEIGHT: u32 = 0x28;

/// Float bit patterns passed as constructor bounds.
const F_ZERO: u32 = 0x0000_0000;
const F_FIFTY: u32 = 0x4248_0000;
const F_THOUSAND: u32 = 0x447a_0000;

// --- PathArrowMenu layout and bindings. --------------------------------------------------------

const PATH_VTBL: u32 = 0x12c;
const PATH_TITLE: u32 = 0x130;
const PATH_SPACE: u32 = 0x14c;
const PATH_ENABLE: u32 = 0x164;
const PATH_SCALE_1: u32 = 0x194;
const PATH_SCALE_2: u32 = 0x1c8;
const PATH_SCALE_3: u32 = 0x1fc;
const PATH_SCALE_4: u32 = 0x230;
const PATH_SCALE_5: u32 = 0x264;
const PATH_SCALE_6: u32 = 0x298;
const PATH_SWITCH_7: u32 = 0x2cc;
const PATH_SWITCH_8: u32 = 0x2fc;
const PATH_SWITCH_9: u32 = 0x32c;
const PATH_SWITCH_10: u32 = 0x35c;
const PATH_SCALE_11: u32 = 0x38c;
const PATH_SCALE_12: u32 = 0x3c0;
const PATH_SCALE_13: u32 = 0x3f4;
const PATH_SWITCH_14: u32 = 0x428;
const PATH_SWITCH_15: u32 = 0x458;

const PATH_VTABLE_VALUE: u32 = 0x0047_f708;
const PATH_TITLE_TEXT: u32 = 0x0047_f4d8;

const PATH_VAR_ENABLE: u32 = 0x10fc;
const PATH_VAR_SCALE_1: u32 = 0x1100;
const PATH_VAR_SCALE_2: u32 = 0x1104;
const PATH_VAR_SCALE_3: u32 = 0x1108;
const PATH_VAR_SCALE_4: u32 = 0x110c;
const PATH_VAR_SCALE_5: u32 = 0x1110;
const PATH_VAR_SCALE_6: u32 = 0x1114;
const PATH_VAR_SWITCH_7: u32 = 0x1118;
const PATH_VAR_SWITCH_8: u32 = 0x111c;
const PATH_VAR_SWITCH_9: u32 = 0x1120;
const PATH_VAR_SWITCH_10: u32 = 0x1124;
const PATH_VAR_SCALE_11: u32 = 0x1128;
const PATH_VAR_SCALE_12: u32 = 0x112c;
const PATH_VAR_SCALE_13: u32 = 0x1130;
const PATH_VAR_SWITCH_14: u32 = 0x1134;
const PATH_VAR_SWITCH_15: u32 = 0x1138;

const PATH_NAME_ENABLE: u32 = 0x004a_2d30;
const PATH_NAME_SCALE_1: u32 = 0x0047_f4e8;
const PATH_NAME_SCALE_2: u32 = 0x0047_f4f8;
const PATH_NAME_SCALE_3: u32 = 0x0047_f508;
const PATH_NAME_SCALE_4: u32 = 0x0047_f518;
const PATH_NAME_SCALE_5: u32 = 0x0047_f528;
const PATH_NAME_SCALE_6: u32 = 0x004a_2dc0;
const PATH_NAME_SWITCH_7: u32 = 0x004a_2da8;
const PATH_NAME_SWITCH_8: u32 = 0x004a_2db0;
const PATH_NAME_SWITCH_9: u32 = 0x004a_2db8;
const PATH_NAME_SWITCH_10: u32 = 0x004a_2dc8;
const PATH_NAME_SCALE_11: u32 = 0x0047_f538;
const PATH_NAME_SCALE_12: u32 = 0x0047_f548;
const PATH_NAME_SCALE_13: u32 = 0x0047_f558;
const PATH_NAME_SWITCH_14: u32 = 0x004a_2dd0;
const PATH_NAME_SWITCH_15: u32 = 0x0047_f568;

// --- VisualEffectsMainMenu layout and bindings. ------------------------------------------------

const VFX_VTBL: u32 = 0x12c;
const VFX_TITLE: u32 = 0x130;
const VFX_SPACE: u32 = 0x14c;
const VFX_VTABLE_VALUE: u32 = 0x0047_f6b0;
const VFX_TITLE_TEXT: u32 = 0x0047_f578;

/// Its 17 sub-menu items: object offset, first name word, second name word.
const VFX_SUBMENUS: [(u32, u32, u32); 17] = [
    (0x164, 0x004c_98e0, 0x0047_f598),
    (0x180, 0x004c_a328, 0x0047_f5a8),
    (0x19c, 0x004c_a7c0, 0x0047_f5c0),
    (0x1b8, 0x004c_aef8, 0x004a_2dd8),
    (0x1d4, 0x004c_b2c8, 0x0047_f5d0),
    (0x1f0, 0x004c_bbe8, 0x0047_f5e0),
    (0x20c, 0x004c_bde8, 0x0047_f5f0),
    (0x228, 0x004c_c150, 0x0047_f600),
    (0x244, 0x004c_cab0, 0x004a_2de0),
    (0x260, 0x004c_cde0, 0x0047_f610),
    (0x27c, 0x004c_d0a8, 0x0047_f620),
    (0x298, 0x004c_d678, 0x004a_2de8),
    (0x2b4, 0x004c_d840, 0x0047_f630),
    (0x2d0, 0x004c_dc88, 0x0047_f650),
    (0x2ec, 0x004c_eca8, 0x0047_f668),
    (0x308, 0x004d_11f0, 0x0047_f688),
    (0x324, 0x004d_1480, 0x0047_f698),
];

// --- LightGlowMenu layout, in destruction order. ----------------------------------------------

const LIGHT_GLOW_INTENSITY_SCALE: u32 = 0x700;
const LIGHT_GLOW_INTENSITY_A: u32 = 0x6cc;
const LIGHT_GLOW_INTENSITY_B: u32 = 0x698;
const LIGHT_GLOW_INTENSITY_G: u32 = 0x664;
const LIGHT_GLOW_INTENSITY_R: u32 = 0x630;
const LIGHT_GLOW_CLEAR_ALPHA: u32 = 0x600;
const LIGHT_GLOW_FADE_RATE: u32 = 0x5cc;
const LIGHT_GLOW_SIZE_AMBIENT: u32 = 0x598;
const LIGHT_GLOW_SIZE_SCALE: u32 = 0x564;
const LIGHT_GLOW_SIZE_POWER: u32 = 0x530;
const LIGHT_GLOW_COLOUR_AMBIENT: u32 = 0x4fc;
const LIGHT_GLOW_COLOUR_SCALE: u32 = 0x4c8;
const LIGHT_GLOW_COLOUR_POWER: u32 = 0x494;
const LIGHT_GLOW_CUTOFF: u32 = 0x460;
const LIGHT_GLOW_SIZE: u32 = 0x42c;
const LIGHT_GLOW_PS2_SHOW_TEXTURES: u32 = 0x3fc;
const LIGHT_GLOW_PS2_JITTER_TEX: u32 = 0x3c8;
const LIGHT_GLOW_PS2_INTENSITY_TEX3: u32 = 0x394;
const LIGHT_GLOW_PS2_INTENSITY_TEX2: u32 = 0x360;
const LIGHT_GLOW_PS2_INTENSITY_TEX1: u32 = 0x32c;
const LIGHT_GLOW_PS2_INTENSITY_TEX0: u32 = 0x2f8;
const LIGHT_GLOW_PS2_FRAME_DST_SCALE: u32 = 0x2c4;
const LIGHT_GLOW_PS2_FRAME_SRC_SCALE: u32 = 0x290;
const LIGHT_GLOW_PS2_COPY_INTENSITY: u32 = 0x25c;
const LIGHT_GLOW_PS2_MOD_INTENSITY: u32 = 0x228;
const LIGHT_GLOW_PS2_MIN_INTENSITY: u32 = 0x1f4;
const LIGHT_GLOW_PS2_CAPTURE_SIZE: u32 = 0x1c4;
const LIGHT_GLOW_OVERRIDE_WP: u32 = 0x194;
const LIGHT_GLOW_ENABLE: u32 = 0x164;
const LIGHT_GLOW_SPACE: u32 = 0x14c;
const LIGHT_GLOW_TITLE: u32 = 0x130;

const LIGHT_GLOW_MEMBERS: [u32; 31] = [
    LIGHT_GLOW_INTENSITY_SCALE,
    LIGHT_GLOW_INTENSITY_A,
    LIGHT_GLOW_INTENSITY_B,
    LIGHT_GLOW_INTENSITY_G,
    LIGHT_GLOW_INTENSITY_R,
    LIGHT_GLOW_CLEAR_ALPHA,
    LIGHT_GLOW_FADE_RATE,
    LIGHT_GLOW_SIZE_AMBIENT,
    LIGHT_GLOW_SIZE_SCALE,
    LIGHT_GLOW_SIZE_POWER,
    LIGHT_GLOW_COLOUR_AMBIENT,
    LIGHT_GLOW_COLOUR_SCALE,
    LIGHT_GLOW_COLOUR_POWER,
    LIGHT_GLOW_CUTOFF,
    LIGHT_GLOW_SIZE,
    LIGHT_GLOW_PS2_SHOW_TEXTURES,
    LIGHT_GLOW_PS2_JITTER_TEX,
    LIGHT_GLOW_PS2_INTENSITY_TEX3,
    LIGHT_GLOW_PS2_INTENSITY_TEX2,
    LIGHT_GLOW_PS2_INTENSITY_TEX1,
    LIGHT_GLOW_PS2_INTENSITY_TEX0,
    LIGHT_GLOW_PS2_FRAME_DST_SCALE,
    LIGHT_GLOW_PS2_FRAME_SRC_SCALE,
    LIGHT_GLOW_PS2_COPY_INTENSITY,
    LIGHT_GLOW_PS2_MOD_INTENSITY,
    LIGHT_GLOW_PS2_MIN_INTENSITY,
    LIGHT_GLOW_PS2_CAPTURE_SIZE,
    LIGHT_GLOW_OVERRIDE_WP,
    LIGHT_GLOW_ENABLE,
    LIGHT_GLOW_SPACE,
    LIGHT_GLOW_TITLE,
];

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

/// `cSubMenuItem_ctor(item, name, extra)`.
fn submenu_item(c: &mut Cpu, item: u32, name: u32, extra: u32) -> R<()> {
    gcall(c, SUBMENU_ITEM_CTOR, [item, name, extra])?;
    Ok(())
}

/// `cMenu_addItem(this, item, -1)` with the whole incoming `this` and sign-extended item.
fn add_item(c: &mut Cpu, this: u64, item: u32) -> R<()> {
    call_full(c, PAGE_ADD_ITEM, [this, sx(item), u64::MAX, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- PathArrowMenu_ctor (0x24ceb0). ------------------------------------------------------------

/// `cPathArrowMenu_cPathArrowMenu(this)` (0x24ceb0): build the path-arrow debug menu page, its
/// title, spacer and 16 switches/scales with their gp bindings, install the vtable and add the 18
/// items in order. Returns whole `this`.
pub fn path_arrow_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(PATH_VTBL), PATH_VTABLE_VALUE as u64);
    gcall(
        c,
        TITLE_ITEM_CTOR,
        [item_at(me, PATH_TITLE), PATH_TITLE_TEXT],
    )?;
    gcall(
        c,
        SPACER_ITEM_CTOR,
        [item_at(me, PATH_SPACE), SPACER_HEIGHT],
    )?;

    int_item(
        c,
        item_at(me, PATH_ENABLE),
        0,
        PATH_VAR_ENABLE,
        0,
        1,
        PATH_NAME_ENABLE,
    )?;
    float_item(
        c,
        item_at(me, PATH_SCALE_1),
        1,
        PATH_VAR_SCALE_1,
        PATH_NAME_SCALE_1,
        F_ZERO,
        F_THOUSAND,
    )?;
    float_item(
        c,
        item_at(me, PATH_SCALE_2),
        2,
        PATH_VAR_SCALE_2,
        PATH_NAME_SCALE_2,
        F_ZERO,
        F_THOUSAND,
    )?;
    float_item(
        c,
        item_at(me, PATH_SCALE_3),
        3,
        PATH_VAR_SCALE_3,
        PATH_NAME_SCALE_3,
        F_ZERO,
        F_THOUSAND,
    )?;
    float_item(
        c,
        item_at(me, PATH_SCALE_4),
        4,
        PATH_VAR_SCALE_4,
        PATH_NAME_SCALE_4,
        F_ZERO,
        F_THOUSAND,
    )?;
    float_item(
        c,
        item_at(me, PATH_SCALE_5),
        5,
        PATH_VAR_SCALE_5,
        PATH_NAME_SCALE_5,
        F_ZERO,
        F_THOUSAND,
    )?;
    float_item(
        c,
        item_at(me, PATH_SCALE_6),
        6,
        PATH_VAR_SCALE_6,
        PATH_NAME_SCALE_6,
        F_ZERO,
        F_THOUSAND,
    )?;
    int_item(
        c,
        item_at(me, PATH_SWITCH_7),
        7,
        PATH_VAR_SWITCH_7,
        0,
        0xff,
        PATH_NAME_SWITCH_7,
    )?;
    int_item(
        c,
        item_at(me, PATH_SWITCH_8),
        8,
        PATH_VAR_SWITCH_8,
        0,
        0xff,
        PATH_NAME_SWITCH_8,
    )?;
    int_item(
        c,
        item_at(me, PATH_SWITCH_9),
        9,
        PATH_VAR_SWITCH_9,
        0,
        0xff,
        PATH_NAME_SWITCH_9,
    )?;
    int_item(
        c,
        item_at(me, PATH_SWITCH_10),
        10,
        PATH_VAR_SWITCH_10,
        0,
        0xff,
        PATH_NAME_SWITCH_10,
    )?;
    float_item(
        c,
        item_at(me, PATH_SCALE_11),
        11,
        PATH_VAR_SCALE_11,
        PATH_NAME_SCALE_11,
        F_ZERO,
        F_THOUSAND,
    )?;
    float_item(
        c,
        item_at(me, PATH_SCALE_12),
        12,
        PATH_VAR_SCALE_12,
        PATH_NAME_SCALE_12,
        F_ZERO,
        F_THOUSAND,
    )?;
    float_item(
        c,
        item_at(me, PATH_SCALE_13),
        13,
        PATH_VAR_SCALE_13,
        PATH_NAME_SCALE_13,
        F_FIFTY,
        F_THOUSAND,
    )?;
    int_item(
        c,
        item_at(me, PATH_SWITCH_14),
        14,
        PATH_VAR_SWITCH_14,
        0,
        0x3e8,
        PATH_NAME_SWITCH_14,
    )?;
    int_item(
        c,
        item_at(me, PATH_SWITCH_15),
        15,
        PATH_VAR_SWITCH_15,
        1,
        0x4650,
        PATH_NAME_SWITCH_15,
    )?;

    for off in [
        PATH_TITLE,
        PATH_SPACE,
        PATH_ENABLE,
        PATH_SCALE_1,
        PATH_SCALE_2,
        PATH_SCALE_3,
        PATH_SCALE_4,
        PATH_SCALE_5,
        PATH_SCALE_6,
        PATH_SWITCH_7,
        PATH_SWITCH_8,
        PATH_SWITCH_9,
        PATH_SWITCH_10,
        PATH_SCALE_11,
        PATH_SCALE_12,
        PATH_SCALE_13,
        PATH_SWITCH_14,
        PATH_SWITCH_15,
    ] {
        add_item(c, this, item_at(me, off))?;
    }
    Ok(this)
}

// --- VisualEffectsMainMenu_ctor (0x24d2f0). ----------------------------------------------------

/// `cVisualEffectsMainMenu_cVisualEffectsMainMenu(this)` (0x24d2f0): build the visual-effects
/// main-menu page, its title, spacer and 17 sub-menu entries, install the vtable and add the 17
/// sub-menus in order. Returns whole `this`.
pub fn visual_effects_main_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(VFX_VTBL), VFX_VTABLE_VALUE as u64);
    gcall(c, TITLE_ITEM_CTOR, [item_at(me, VFX_TITLE), VFX_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [item_at(me, VFX_SPACE), SPACER_HEIGHT])?;

    for &(off, name, extra) in &VFX_SUBMENUS {
        submenu_item(c, item_at(me, off), name, extra)?;
    }
    for &(off, _, _) in &VFX_SUBMENUS {
        add_item(c, this, item_at(me, off))?;
    }
    Ok(this)
}

// --- VisualEffectsMainMenu_OnActivate (0x24d690). ---------------------------------------------

/// `cVisualEffectsMainMenu::onGainFocus(menuSys)` (0x24d690): forward `this` and the whole
/// `menuSys` word to `MenuSysPage_OnActivate` and pass its whole 64-bit result through.
pub fn visual_effects_main_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

// --- VisualEffectsMainMenu_OnDeactivate (0x24d6b0). -------------------------------------------

/// `cVisualEffectsMainMenu::onLoseFocus()` (0x24d6b0): forward `this` to
/// `MenuSysPage_OnDeactivate` and pass its whole 64-bit result through.
pub fn visual_effects_main_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- LightGlowMenu_dtor (0x24dab8). ------------------------------------------------------------

/// `cLightGlowMenu_dtor(this, flags)` (0x24dab8): destroy the 31 items of the page in reverse
/// build order (flags 2), then the page itself with the whole incoming `this` and `flags`.
pub fn light_glow_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let me = this as u32;
    for &off in &LIGHT_GLOW_MEMBERS {
        call_full(
            c,
            MENU_ITEM_DTOR,
            [sx(item_at(me, off)), MEMBER_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
    }
    call_full(c, MENU_PAGE_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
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

fn a_path_arrow_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_arrow_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_visual_effects_main_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = visual_effects_main_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_visual_effects_main_menu_on_activate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = visual_effects_main_menu_on_activate(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_visual_effects_main_menu_on_deactivate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = visual_effects_main_menu_on_deactivate(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_light_glow_menu_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = light_glow_menu_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0024_ceb0, a_path_arrow_menu_ctor, "PathArrowMenu_ctor"),
    (
        0x0024_d2f0,
        a_visual_effects_main_menu_ctor,
        "VisualEffectsMainMenu_ctor",
    ),
    (
        0x0024_d690,
        a_visual_effects_main_menu_on_activate,
        "VisualEffectsMainMenu_OnActivate",
    ),
    (
        0x0024_d6b0,
        a_visual_effects_main_menu_on_deactivate,
        "VisualEffectsMainMenu_OnDeactivate",
    ),
    (0x0024_dab8, a_light_glow_menu_dtor, "LightGlowMenu_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::V0;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_10`).
    const GATE: u32 = DATA + 0x33a0;
    const MAGIC: u32 = 0x5e24_000b;

    // Fixture range: DATA + 0x98_0000 .. DATA + 0x9c_0000.
    const F: u32 = DATA + 0x98_0000;
    const RESULT: u32 = F;
    const JOURNAL: u32 = F + 0x100;
    const OBJ: u32 = F + 0x2000;
    const OBJ_WORDS: u32 = 0x1000 / 4;

    /// Whole 64-bit result the focus wrappers return unchanged.
    const FOCUS_RESULT: u64 = 0xdead_beef_1234_5678;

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

    fn answer_full(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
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

    fn fake_title_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_title_ctor),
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

    fn fake_submenu_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_submenu_ctor),
                ssx3_ee::s09::f_002cccc8__generated,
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

    fn fake_item_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_item_dtor),
                ssx3_ee::s09::f_002ca280__generated,
            );
        }
        let n = next_call(c);
        record(c, n, &[(REC_A0, c.g[A0][0]), (REC_A1, c.g[A1][0])]);
        if unwind_due(c, n) {
            return;
        }
        answer(c);
    }

    fn fake_page_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_page_dtor),
                ssx3_ee::s09::f_002caa80__generated,
            );
        }
        let n = next_call(c);
        record(c, n, &[(REC_A0, c.g[A0][0]), (REC_A1, c.g[A1][0])]);
        if unwind_due(c, n) {
            return;
        }
        answer(c);
    }

    fn fake_on_activate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_on_activate),
                ssx3_ee::s09::f_002cbf60__generated,
            );
        }
        let n = next_call(c);
        record(c, n, &[(REC_A0, c.g[A0][0]), (REC_A1, c.g[A1][0])]);
        if unwind_due(c, n) {
            return;
        }
        answer_full(c, FOCUS_RESULT);
    }

    fn fake_on_deactivate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_on_deactivate),
                ssx3_ee::s09::f_002cbfd0__generated,
            );
        }
        let n = next_call(c);
        record(c, n, &[(REC_A0, c.g[A0][0])]);
        if unwind_due(c, n) {
            return;
        }
        answer_full(c, FOCUS_RESULT);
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
                fake_title_ctor,
                prev_cell(fake_title_ctor),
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
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CCCC8),
                fake_submenu_ctor,
                prev_cell(fake_submenu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBCC8),
                fake_add_item,
                prev_cell(fake_add_item),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CA280),
                fake_item_dtor,
                prev_cell(fake_item_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA80),
                fake_page_dtor,
                prev_cell(fake_page_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBF60),
                fake_on_activate,
                prev_cell(fake_on_activate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBFD0),
                fake_on_deactivate,
                prev_cell(fake_on_deactivate),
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
                _ => full64(&mut r) & !0xffff_ffffu64,
            };
            c.g[A0][0] = hi | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            fix(c, &mut r, seed);
        });
    }

    // --- PathArrowMenu_ctor. ------------------------------------------------------------------
    // Straight line: 37 calls (page ctor, title ctor, spacer ctor, 7 int item ctors, 9 float
    // item ctors, 18 addItem calls). Branches: normal return of every call and the unwind return
    // at each of the 37 calls in turn. The vtable store sits between the page ctor and the title
    // ctor; whole incoming `this` (with noncanonical upper words) is forwarded to the page ctor
    // and every addItem and returned in v0; the gp-relative item bindings and float bounds are
    // journaled.

    pair!(
        old_path_arrow_menu_ctor,
        new_path_arrow_menu_ctor,
        ssx3_ee::s06::f_0024ceb0__generated,
        a_path_arrow_menu_ctor
    );

    #[test]
    fn path_arrow_menu_ctor_boundary() {
        run(
            old_path_arrow_menu_ctor,
            new_path_arrow_menu_ctor,
            0x0024_ceb0,
            37,
            8,
            &|_, _, _| {},
        );
    }

    // --- VisualEffectsMainMenu_ctor. ----------------------------------------------------------
    // Straight line: 37 calls (page ctor, title ctor, spacer ctor, 17 sub-menu ctors, 17
    // addItem calls). Branches: normal return of every call and the unwind return at each of the
    // 37 calls in turn. The vtable store sits between the page ctor and the title ctor; whole
    // incoming `this` (with noncanonical upper words) is forwarded to the page ctor and every
    // addItem and returned in v0; every sub-menu name pair is journaled.

    pair!(
        old_visual_effects_main_menu_ctor,
        new_visual_effects_main_menu_ctor,
        ssx3_ee::s06::f_0024d2f0__generated,
        a_visual_effects_main_menu_ctor
    );

    #[test]
    fn visual_effects_main_menu_ctor_boundary() {
        run(
            old_visual_effects_main_menu_ctor,
            new_visual_effects_main_menu_ctor,
            0x0024_d2f0,
            37,
            8,
            &|_, _, _| {},
        );
    }

    // --- VisualEffectsMainMenu_OnActivate. ----------------------------------------------------
    // One call (MenuSysPage_OnActivate). Branches: normal return and the unwind return. Whole
    // incoming `this` and `menuSys` words are forwarded and the callee's whole 64-bit result is
    // passed through to v0/RESULT.

    pair!(
        old_visual_effects_main_menu_on_activate,
        new_visual_effects_main_menu_on_activate,
        ssx3_ee::s06::f_0024d690__generated,
        a_visual_effects_main_menu_on_activate
    );

    #[test]
    fn visual_effects_main_menu_on_activate_boundary() {
        run(
            old_visual_effects_main_menu_on_activate,
            new_visual_effects_main_menu_on_activate,
            0x0024_d690,
            1,
            8,
            &|c, _, seed| {
                c.g[A1][0] = match seed % 4 {
                    0 => 0,
                    1 => 0x1234_5678,
                    2 => u64::MAX,
                    _ => 0x0000_0001_0000_0000,
                };
            },
        );
    }

    // --- VisualEffectsMainMenu_OnDeactivate. -------------------------------------------------
    // One call (MenuSysPage_OnDeactivate). Branches: normal return and the unwind return. Whole
    // incoming `this` is forwarded, the ignored incoming `a1`.. lanes are not passed, and the
    // callee's whole 64-bit result is passed through to v0/RESULT.

    pair!(
        old_visual_effects_main_menu_on_deactivate,
        new_visual_effects_main_menu_on_deactivate,
        ssx3_ee::s06::f_0024d6b0__generated,
        a_visual_effects_main_menu_on_deactivate
    );

    #[test]
    fn visual_effects_main_menu_on_deactivate_boundary() {
        run(
            old_visual_effects_main_menu_on_deactivate,
            new_visual_effects_main_menu_on_deactivate,
            0x0024_d6b0,
            1,
            8,
            &|_, _, _| {},
        );
    }

    // --- LightGlowMenu_dtor. ------------------------------------------------------------------
    // Straight line: 32 calls (31 item destructors with flags 2 in reverse build order, then the
    // page destructor with the incoming `this` and `flags`). Branches: normal return of every
    // call and the unwind return at each of the 32 calls in turn. Whole incoming `this` and
    // `flags` (canonical and noncanonical upper words) reach the page destructor.

    pair!(
        old_light_glow_menu_dtor,
        new_light_glow_menu_dtor,
        ssx3_ee::s06::f_0024dab8__generated,
        a_light_glow_menu_dtor
    );

    #[test]
    fn light_glow_menu_dtor_boundary() {
        run(
            old_light_glow_menu_dtor,
            new_light_glow_menu_dtor,
            0x0024_dab8,
            32,
            8,
            &|c, _, seed| {
                c.g[A1][0] = match seed % 4 {
                    0 => 2,
                    1 => 0,
                    2 => u64::MAX,
                    _ => 0x0000_0001_0000_0002,
                };
            },
        );
    }
}
