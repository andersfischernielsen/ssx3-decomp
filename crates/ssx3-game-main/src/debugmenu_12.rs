//! `debugmenu_12` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-debugmenu-12`): the screen-tint/shadow/snow-surface/board-trail/flags/
//! power-up-fx/snowfall/camera-splash/tube/path-arrow focus wrappers, the visual-effects menu
//! static constructor/destructor entries, and the avalanche menu constructor.
//!
//! The menu objects and their embedded items stay in guest RAM at their original layout
//! (named item and field offsets below) because register-level code still reads them. Calls
//! into code that is still register-level go through `call_full` or `gcall` by address with
//! whole 64-bit argument lanes (same-unit calls included, so the call logs match the generated
//! bodies'). The menu constructor spills its item addresses to frame slots; those are typed
//! Rust values here, not guest stack state. The focus wrappers forward the whole incoming
//! `this` (and, for `OnActivate`, the whole `menuSys` word that `MenuSysPage_OnActivate` stores
//! at `this + 0x124`) and pass the callee's whole 64-bit `v0` through.
//!
//! Floats: no arithmetic is performed. The avalanche constructor's float bounds are raw IEEE bit
//! patterns moved into `f12`/`f13` at the same calls as the old body; calls that are not float
//! constructors leave `f12`/`f13` as the previous call left them. Not reproduced on purpose:
//! cycle charges, guest stack frames and item-address spills, saved registers and the
//! constructor's callee-saved float constants (`f20`..`f23`), stale argument lanes for callees
//! that ignore them, and FPU leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MenuSysPage_OnActivate(this, menuSys)` (0x2cbf60).
const MENU_PAGE_ON_ACTIVATE: u32 = 0x002c_bf60;
/// `MenuSysPage_OnDeactivate(this)` (0x2cbfd0).
const MENU_PAGE_ON_DEACTIVATE: u32 = 0x002c_bfd0;
/// `VisualEffectsMenus_StaticInitDestroy(init, priority)` (0x24e8d8).
const STATIC_INIT_DESTROY: u32 = 0x0024_e8d8;

/// `MenuSysPage_ctor(this)` (0x2caa58).
const PAGE_CTOR: u32 = 0x002c_aa58;
/// `cNullMenuItem_ctor(item, text)` (0x2cd2a0).
const LABEL_ITEM_CTOR: u32 = 0x002c_d2a0;
/// `cSpaceMenuItem_ctor(item, height)` (0x2cd350).
const SPACER_ITEM_CTOR: u32 = 0x002c_d350;
/// `cIntMenuItem_ctor(item, index, &gp[var], min, max, name)` (0x2cd8f8).
const INT_ITEM_CTOR: u32 = 0x002c_d8f8;
/// `cFloatMenuItem_ctor(item, index, &gp[var], name)` with bounds in `f12`/`f13` (0x2cdce8).
const FLOAT_ITEM_CTOR: u32 = 0x002c_dce8;
/// `MenuSysPage_InsertItem(this, item, -1)` (0x2cbcc8).
const PAGE_ADD_ITEM: u32 = 0x002c_bcc8;

// --- Avalanche menu layout. --------------------------------------------------------------------

/// `cMenu` vtable pointer at `this + 0x12c` and the `cAvalancheMenu` vtable it installs.
const MENU_VTABLE: u32 = 0x12c;
const AVALANCHE_VTABLE_VALUE: u32 = 0x0048_0040;

/// Static `cAvalancheMenu` object (`D_004d1c88` is the static instance the global ctor builds;
/// this unit's constructor receives the object pointer).
const TITLE_ITEM: u32 = 0x130;
const SPACE_ITEM: u32 = 0x14c;
const ENABLE_ITEM: u32 = 0x164;
const RECALC_ITEM: u32 = 0x194;
const BRIGHTNESS_ITEM: u32 = 0x1c4;
const USE_LIGHTMAP_COLOUR_ITEM: u32 = 0x1f8;
const USE_END_COLOUR_ITEM: u32 = 0x228;
const SQUARE_LERP_ITEM: u32 = 0x258;
const SAVE_ITEM: u32 = 0x288;
const LOAD_ITEM: u32 = 0x2b8;
const MIN_IMPACT_VELOCITY_ITEM: u32 = 0x2e8;
const RENDER_EMITTERS_ITEM: u32 = 0x31c;
const RENDER_LINES_ITEM: u32 = 0x34c;
const TRIGGER_ITEM: u32 = 0x37c;
const UPDATE_ITEM: u32 = 0x3ac;
const UPDATE_TIME_STEP_ITEM: u32 = 0x3dc;
const ROTATIONAL_VELOCITY_SCALE_ITEM: u32 = 0x410;
const RANDOM_BOUNCE_CHANCE_ITEM: u32 = 0x444;
const RANDOM_BOUNCE_VELOCITY_SCALE_XY_ITEM: u32 = 0x478;
const RANDOM_BOUNCE_VELOCITY_SCALE_Z_ITEM: u32 = 0x4ac;
const RANDOM_BOUNCE_VELOCITY_SCALE_ITEM: u32 = 0x4e0;
const AVALANCHE_ID_ITEM: u32 = 0x514;
const GRAVITY_ITEM: u32 = 0x544;
const VELOCITY_DAMPING_ITEM: u32 = 0x578;
const NORMAL_VELOCITY_SCALE_ITEM: u32 = 0x5ac;
const FORWARD_VELOCITY_SCALE_ITEM: u32 = 0x5e0;
const NORMAL_TO_FORWARD_SCALE_ITEM: u32 = 0x614;
const MAX_VELOCITY_ITEM: u32 = 0x648;
const DAMPING_ITEM: u32 = 0x67c;
const NUM_PARTICLES_ITEM: u32 = 0x6b0;
const DEFAULT_SIZE_ITEM: u32 = 0x6e0;
const PATCH_COLOUR_SCALE_ITEM: u32 = 0x714;
const PATCH_COLOUR_SCALE2_ITEM: u32 = 0x748;
const SEED_ITEM: u32 = 0x77c;

// GP-relative tuning variable offsets (`D_004a3a30` .. `D_004a3aac`).
const VAR_ENABLE: u32 = 0x940;
const VAR_RECALC: u32 = 0x944;
const VAR_BRIGHTNESS: u32 = 0x948;
const VAR_USE_LIGHTMAP_COLOUR: u32 = 0x94c;
const VAR_USE_END_COLOUR: u32 = 0x950;
const VAR_SQUARE_LERP: u32 = 0x954;
const VAR_SAVE: u32 = 0x958;
const VAR_LOAD: u32 = 0x95c;
const VAR_MIN_IMPACT_VELOCITY: u32 = 0x960;
const VAR_RENDER_EMITTERS: u32 = 0x964;
const VAR_RENDER_LINES: u32 = 0x968;
const VAR_TRIGGER: u32 = 0x96c;
const VAR_UPDATE: u32 = 0x970;
const VAR_UPDATE_TIME_STEP: u32 = 0x974;
const VAR_ROTATIONAL_VELOCITY_SCALE: u32 = 0x978;
const VAR_RANDOM_BOUNCE_CHANCE: u32 = 0x97c;
const VAR_RANDOM_BOUNCE_VELOCITY_SCALE_XY: u32 = 0x980;
const VAR_RANDOM_BOUNCE_VELOCITY_SCALE_Z: u32 = 0x984;
const VAR_RANDOM_BOUNCE_VELOCITY_SCALE: u32 = 0x988;
const VAR_AVALANCHE_ID: u32 = 0x98c;
const VAR_GRAVITY: u32 = 0x990;
const VAR_VELOCITY_DAMPING: u32 = 0x994;
const VAR_NORMAL_VELOCITY_SCALE: u32 = 0x998;
const VAR_FORWARD_VELOCITY_SCALE: u32 = 0x99c;
const VAR_NORMAL_TO_FORWARD_SCALE: u32 = 0x9a0;
const VAR_MAX_VELOCITY: u32 = 0x9a4;
const VAR_DAMPING: u32 = 0x9a8;
const VAR_NUM_PARTICLES: u32 = 0x9ac;
const VAR_DEFAULT_SIZE: u32 = 0x9b0;
const VAR_PATCH_COLOUR_SCALE: u32 = 0x9b4;
const VAR_PATCH_COLOUR_SCALE2: u32 = 0x9b8;
const VAR_SEED: u32 = 0x9bc;

// Menu item captions.
const TITLE_TEXT: u32 = 0x0047_fd80;
const NAME_ENABLE: u32 = 0x004a_2df0;
const NAME_RECALC: u32 = 0x004a_2df8;
const NAME_BRIGHTNESS: u32 = 0x0047_fd90;
const NAME_USE_LIGHTMAP_COLOUR: u32 = 0x0047_fda0;
const NAME_USE_END_COLOUR: u32 = 0x0047_fdb8;
const NAME_SQUARE_LERP: u32 = 0x0047_fdc8;
const NAME_SAVE: u32 = 0x004a_2e00;
const NAME_LOAD: u32 = 0x004a_2e08;
const NAME_MIN_IMPACT_VELOCITY: u32 = 0x0047_fde0;
const NAME_RENDER_EMITTERS: u32 = 0x0047_fdf8;
const NAME_RENDER_LINES: u32 = 0x0047_fe08;
const NAME_TRIGGER: u32 = 0x0047_fe18;
const NAME_UPDATE: u32 = 0x004a_2e10;
const NAME_UPDATE_TIME_STEP: u32 = 0x0047_fe30;
const NAME_ROTATIONAL_VELOCITY_SCALE: u32 = 0x0047_fe48;
const NAME_RANDOM_BOUNCE_CHANCE: u32 = 0x0047_fe68;
const NAME_RANDOM_BOUNCE_VELOCITY_SCALE_XY: u32 = 0x0047_fe80;
const NAME_RANDOM_BOUNCE_VELOCITY_SCALE_Z: u32 = 0x0047_fea0;
const NAME_RANDOM_BOUNCE_VELOCITY_SCALE: u32 = 0x0047_fec0;
const NAME_AVALANCHE_ID: u32 = 0x0047_fee0;
const NAME_GRAVITY: u32 = 0x004a_2e18;
const NAME_VELOCITY_DAMPING: u32 = 0x0047_fef0;
const NAME_NORMAL_VELOCITY_SCALE: u32 = 0x0047_ff08;
const NAME_FORWARD_VELOCITY_SCALE: u32 = 0x0047_ff20;
const NAME_NORMAL_TO_FORWARD_SCALE: u32 = 0x0047_ff38;
const NAME_MAX_VELOCITY: u32 = 0x0047_ff50;
const NAME_DAMPING: u32 = 0x004a_2e20;
const NAME_NUM_PARTICLES: u32 = 0x0047_ff60;
const NAME_DEFAULT_SIZE: u32 = 0x0047_ff70;
const NAME_PATCH_COLOUR_SCALE: u32 = 0x0047_ff80;
const NAME_PATCH_COLOUR_SCALE2: u32 = 0x0047_ff98;
const NAME_SEED: u32 = 0x004a_2e28;

/// Spacer height argument.
const SPACER_HEIGHT: u32 = 0x28;
/// Negative integer bound passed whole (sign-extended through `gcall`).
const MINUS_ONE: u32 = 0xffff_ffff;

// Float bounds, moved into `f12` (minimum) and `f13` (maximum) as raw IEEE bits.
const F_ZERO: u32 = 0x0000_0000;
const F_ONE: u32 = 0x3f80_0000;
const F_FOUR: u32 = 0x4080_0000;
const F_TEN: u32 = 0x4120_0000;
const F_119: u32 = 0x42ee_0000;
const F_120: u32 = 0x42f0_0000;
const F_127: u32 = 0x42fe_0000;
const F_1000: u32 = 0x447a_0000;
const F_NEG_ONE: u32 = 0xbf80_0000;

/// One menu item's constructor call, in constructor order.
#[derive(Clone, Copy)]
enum ItemKind {
    Label {
        text: u32,
    },
    Spacer {
        height: u32,
    },
    Int {
        index: u32,
        var: u32,
        min: u32,
        max: u32,
        name: u32,
    },
    Float {
        index: u32,
        var: u32,
        name: u32,
        min: u32,
        max: u32,
    },
}

#[derive(Clone, Copy)]
struct Item {
    offset: u32,
    kind: ItemKind,
}

const AVALANCHE_ITEMS: [Item; 34] = [
    Item {
        offset: TITLE_ITEM,
        kind: ItemKind::Label { text: TITLE_TEXT },
    },
    Item {
        offset: SPACE_ITEM,
        kind: ItemKind::Spacer {
            height: SPACER_HEIGHT,
        },
    },
    Item {
        offset: ENABLE_ITEM,
        kind: ItemKind::Int {
            index: 0,
            var: VAR_ENABLE,
            min: 0,
            max: 1,
            name: NAME_ENABLE,
        },
    },
    Item {
        offset: RECALC_ITEM,
        kind: ItemKind::Int {
            index: 1,
            var: VAR_RECALC,
            min: MINUS_ONE,
            max: 1,
            name: NAME_RECALC,
        },
    },
    Item {
        offset: BRIGHTNESS_ITEM,
        kind: ItemKind::Float {
            index: 2,
            var: VAR_BRIGHTNESS,
            name: NAME_BRIGHTNESS,
            min: F_ZERO,
            max: F_FOUR,
        },
    },
    Item {
        offset: USE_LIGHTMAP_COLOUR_ITEM,
        kind: ItemKind::Int {
            index: 3,
            var: VAR_USE_LIGHTMAP_COLOUR,
            min: 0,
            max: 1,
            name: NAME_USE_LIGHTMAP_COLOUR,
        },
    },
    Item {
        offset: USE_END_COLOUR_ITEM,
        kind: ItemKind::Int {
            index: 4,
            var: VAR_USE_END_COLOUR,
            min: 0,
            max: 1,
            name: NAME_USE_END_COLOUR,
        },
    },
    Item {
        offset: SQUARE_LERP_ITEM,
        kind: ItemKind::Int {
            index: 5,
            var: VAR_SQUARE_LERP,
            min: 0,
            max: 1,
            name: NAME_SQUARE_LERP,
        },
    },
    Item {
        offset: SAVE_ITEM,
        kind: ItemKind::Int {
            index: 6,
            var: VAR_SAVE,
            min: 0,
            max: 1,
            name: NAME_SAVE,
        },
    },
    Item {
        offset: LOAD_ITEM,
        kind: ItemKind::Int {
            index: 7,
            var: VAR_LOAD,
            min: 0,
            max: 1,
            name: NAME_LOAD,
        },
    },
    Item {
        offset: MIN_IMPACT_VELOCITY_ITEM,
        kind: ItemKind::Float {
            index: 8,
            var: VAR_MIN_IMPACT_VELOCITY,
            name: NAME_MIN_IMPACT_VELOCITY,
            min: F_ZERO,
            max: F_120,
        },
    },
    Item {
        offset: RENDER_EMITTERS_ITEM,
        kind: ItemKind::Int {
            index: 9,
            var: VAR_RENDER_EMITTERS,
            min: 0,
            max: 1,
            name: NAME_RENDER_EMITTERS,
        },
    },
    Item {
        offset: RENDER_LINES_ITEM,
        kind: ItemKind::Int {
            index: 10,
            var: VAR_RENDER_LINES,
            min: 0,
            max: 0x3f,
            name: NAME_RENDER_LINES,
        },
    },
    Item {
        offset: TRIGGER_ITEM,
        kind: ItemKind::Int {
            index: 11,
            var: VAR_TRIGGER,
            min: MINUS_ONE,
            max: 1,
            name: NAME_TRIGGER,
        },
    },
    Item {
        offset: UPDATE_ITEM,
        kind: ItemKind::Int {
            index: 12,
            var: VAR_UPDATE,
            min: MINUS_ONE,
            max: 1,
            name: NAME_UPDATE,
        },
    },
    Item {
        offset: UPDATE_TIME_STEP_ITEM,
        kind: ItemKind::Float {
            index: 13,
            var: VAR_UPDATE_TIME_STEP,
            name: NAME_UPDATE_TIME_STEP,
            min: F_ZERO,
            max: F_ONE,
        },
    },
    Item {
        offset: ROTATIONAL_VELOCITY_SCALE_ITEM,
        kind: ItemKind::Float {
            index: 14,
            var: VAR_ROTATIONAL_VELOCITY_SCALE,
            name: NAME_ROTATIONAL_VELOCITY_SCALE,
            min: F_ZERO,
            max: F_1000,
        },
    },
    Item {
        offset: RANDOM_BOUNCE_CHANCE_ITEM,
        kind: ItemKind::Float {
            index: 15,
            var: VAR_RANDOM_BOUNCE_CHANCE,
            name: NAME_RANDOM_BOUNCE_CHANCE,
            min: F_ZERO,
            max: F_ONE,
        },
    },
    Item {
        offset: RANDOM_BOUNCE_VELOCITY_SCALE_XY_ITEM,
        kind: ItemKind::Float {
            index: 16,
            var: VAR_RANDOM_BOUNCE_VELOCITY_SCALE_XY,
            name: NAME_RANDOM_BOUNCE_VELOCITY_SCALE_XY,
            min: F_ZERO,
            max: F_1000,
        },
    },
    Item {
        offset: RANDOM_BOUNCE_VELOCITY_SCALE_Z_ITEM,
        kind: ItemKind::Float {
            index: 17,
            var: VAR_RANDOM_BOUNCE_VELOCITY_SCALE_Z,
            name: NAME_RANDOM_BOUNCE_VELOCITY_SCALE_Z,
            min: F_ZERO,
            max: F_1000,
        },
    },
    Item {
        offset: RANDOM_BOUNCE_VELOCITY_SCALE_ITEM,
        kind: ItemKind::Float {
            index: 18,
            var: VAR_RANDOM_BOUNCE_VELOCITY_SCALE,
            name: NAME_RANDOM_BOUNCE_VELOCITY_SCALE,
            min: F_ONE,
            max: F_1000,
        },
    },
    Item {
        offset: AVALANCHE_ID_ITEM,
        kind: ItemKind::Int {
            index: 19,
            var: VAR_AVALANCHE_ID,
            min: 0,
            max: 0x3e8,
            name: NAME_AVALANCHE_ID,
        },
    },
    Item {
        offset: GRAVITY_ITEM,
        kind: ItemKind::Float {
            index: 20,
            var: VAR_GRAVITY,
            name: NAME_GRAVITY,
            min: F_ZERO,
            max: F_127,
        },
    },
    Item {
        offset: VELOCITY_DAMPING_ITEM,
        kind: ItemKind::Float {
            index: 21,
            var: VAR_VELOCITY_DAMPING,
            name: NAME_VELOCITY_DAMPING,
            min: F_ZERO,
            max: F_ONE,
        },
    },
    Item {
        offset: NORMAL_VELOCITY_SCALE_ITEM,
        kind: ItemKind::Float {
            index: 22,
            var: VAR_NORMAL_VELOCITY_SCALE,
            name: NAME_NORMAL_VELOCITY_SCALE,
            min: F_ZERO,
            max: F_ONE,
        },
    },
    Item {
        offset: FORWARD_VELOCITY_SCALE_ITEM,
        kind: ItemKind::Float {
            index: 23,
            var: VAR_FORWARD_VELOCITY_SCALE,
            name: NAME_FORWARD_VELOCITY_SCALE,
            min: F_ZERO,
            max: F_ONE,
        },
    },
    Item {
        offset: NORMAL_TO_FORWARD_SCALE_ITEM,
        kind: ItemKind::Float {
            index: 24,
            var: VAR_NORMAL_TO_FORWARD_SCALE,
            name: NAME_NORMAL_TO_FORWARD_SCALE,
            min: F_ZERO,
            max: F_ONE,
        },
    },
    Item {
        offset: MAX_VELOCITY_ITEM,
        kind: ItemKind::Float {
            index: 25,
            var: VAR_MAX_VELOCITY,
            name: NAME_MAX_VELOCITY,
            min: F_ONE,
            max: F_119,
        },
    },
    Item {
        offset: DAMPING_ITEM,
        kind: ItemKind::Float {
            index: 26,
            var: VAR_DAMPING,
            name: NAME_DAMPING,
            min: F_ZERO,
            max: F_ONE,
        },
    },
    Item {
        offset: NUM_PARTICLES_ITEM,
        kind: ItemKind::Int {
            index: 27,
            var: VAR_NUM_PARTICLES,
            min: 1,
            max: 0x400,
            name: NAME_NUM_PARTICLES,
        },
    },
    Item {
        offset: DEFAULT_SIZE_ITEM,
        kind: ItemKind::Float {
            index: 28,
            var: VAR_DEFAULT_SIZE,
            name: NAME_DEFAULT_SIZE,
            min: F_ONE,
            max: F_1000,
        },
    },
    Item {
        offset: PATCH_COLOUR_SCALE_ITEM,
        kind: ItemKind::Float {
            index: 29,
            var: VAR_PATCH_COLOUR_SCALE,
            name: NAME_PATCH_COLOUR_SCALE,
            min: F_ZERO,
            max: F_TEN,
        },
    },
    Item {
        offset: PATCH_COLOUR_SCALE2_ITEM,
        kind: ItemKind::Float {
            index: 30,
            var: VAR_PATCH_COLOUR_SCALE2,
            name: NAME_PATCH_COLOUR_SCALE2,
            min: F_ZERO,
            max: F_TEN,
        },
    },
    Item {
        offset: SEED_ITEM,
        kind: ItemKind::Float {
            index: 31,
            var: VAR_SEED,
            name: NAME_SEED,
            min: F_NEG_ONE,
            max: F_1000,
        },
    },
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

/// `item = sign_extend_32(this + offset)`.
fn item_at(this: u32, offset: u32) -> u32 {
    this.wrapping_add(offset)
}

fn label_item(c: &mut Cpu, item: u32, text: u32) -> R<()> {
    gcall(c, LABEL_ITEM_CTOR, [item, text])?;
    Ok(())
}

fn spacer_item(c: &mut Cpu, item: u32, height: u32) -> R<()> {
    gcall(c, SPACER_ITEM_CTOR, [item, height])?;
    Ok(())
}

fn int_item(c: &mut Cpu, item: u32, index: u32, var: u32, min: u32, max: u32, name: u32) -> R<()> {
    let var = (c.g[GP][0] as u32).wrapping_add(var);
    gcall(c, INT_ITEM_CTOR, [item, index, var, min, max, name])?;
    Ok(())
}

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

fn add_item(c: &mut Cpu, this: u64, item: u32) -> R<()> {
    call_full(c, PAGE_ADD_ITEM, [this, sx(item), u64::MAX, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Focus wrappers. --------------------------------------------------------------------------

/// `void ScreenTintMenu_OnDeactivate(void)` (0x24fce0): `MenuSysPage_OnDeactivate(this)`; the
/// callee's whole `v0` stays live.
pub fn screen_tint_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void ShadowMenu_OnActivate(void)` (0x24fdc0): `MenuSysPage_OnActivate(this, menuSys)`.
pub fn shadow_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

/// `void ShadowMenu_OnDeactivate(void)` (0x24fde0): `MenuSysPage_OnDeactivate(this)`.
pub fn shadow_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void SnowSurfaceMenu_OnActivate(void)` (0x24fea8): `MenuSysPage_OnActivate(this, menuSys)`.
pub fn snow_surface_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

/// `void SnowSurfaceMenu_OnDeactivate(void)` (0x24fec8): `MenuSysPage_OnDeactivate(this)`.
pub fn snow_surface_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void BoardTrailMenu_OnActivate(void)` (0x24fee8): `MenuSysPage_OnActivate(this, menuSys)`.
pub fn board_trail_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

/// `void BoardTrailMenu_OnDeactivate(void)` (0x24ff08): `MenuSysPage_OnDeactivate(this)`.
pub fn board_trail_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void FlagsMenu_OnActivate(void)` (0x24ff90): `MenuSysPage_OnActivate(this, menuSys)`.
pub fn flags_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

/// `void FlagsMenu_OnDeactivate(void)` (0x24ffb0): `MenuSysPage_OnDeactivate(this)`.
pub fn flags_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void PowerUpFXTogglesMenu_OnActivate(void)` (0x24ffd0): `MenuSysPage_OnActivate(this,
/// menuSys)`.
pub fn power_up_fx_toggles_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

/// `void PowerUpFXTogglesMenu_OnDeactivate(void)` (0x24fff0): `MenuSysPage_OnDeactivate(this)`.
pub fn power_up_fx_toggles_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void SnowfallTogglesMenu_OnActivate(void)` (0x250010): `MenuSysPage_OnActivate(this,
/// menuSys)`.
pub fn snowfall_toggles_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

/// `void SnowfallTogglesMenu_OnDeactivate(void)` (0x250030): `MenuSysPage_OnDeactivate(this)`.
pub fn snowfall_toggles_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void CameraSplashMenu_OnActivate(void)` (0x250050): `MenuSysPage_OnActivate(this,
/// menuSys)`.
pub fn camera_splash_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

/// `void CameraSplashMenu_OnDeactivate(void)` (0x250070): `MenuSysPage_OnDeactivate(this)`.
pub fn camera_splash_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void TubeMenu_OnActivate(void)` (0x250128): `MenuSysPage_OnActivate(this, menuSys)`.
pub fn tube_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

/// `void TubeMenu_OnDeactivate(void)` (0x250148): `MenuSysPage_OnDeactivate(this)`.
pub fn tube_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void PathArrowMenu_OnActivate(void)` (0x250168): `MenuSysPage_OnActivate(this, menuSys)`.
pub fn path_arrow_menu_on_activate(c: &mut Cpu, this: u64, menu_sys: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_ACTIVATE, [this, menu_sys, 0, 0, 0, 0, 0, 0])
}

/// `void PathArrowMenu_OnDeactivate(void)` (0x250188): `MenuSysPage_OnDeactivate(this)`.
pub fn path_arrow_menu_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, MENU_PAGE_ON_DEACTIVATE, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- VisualEffectsMenus_GlobalCtors / GlobalDtors. ---------------------------------------------

/// `void VisualEffectsMenus_GlobalCtors(void)` (0x2501a8): run the static menu constructors
/// with `(init = 1, priority = 0xffff)`; the callee's whole `v0` stays live.
pub fn visual_effects_menus_global_ctors(c: &mut Cpu) -> R<u64> {
    call_full(c, STATIC_INIT_DESTROY, [1, 0xffff, 0, 0, 0, 0, 0, 0])
}

/// `void VisualEffectsMenus_GlobalDtors(void)` (0x2501c8): run the static menu destructors
/// with `(init = 0, priority = 0xffff)`; the callee's whole `v0` stays live.
pub fn visual_effects_menus_global_dtors(c: &mut Cpu) -> R<u64> {
    call_full(c, STATIC_INIT_DESTROY, [0, 0xffff, 0, 0, 0, 0, 0, 0])
}

// --- AvalancheMenu_ctor (0x2501e8). ------------------------------------------------------------

/// `cAvalancheMenu::cAvalancheMenu(this)` (0x2501e8): construct the menu page, install the
/// avalanche vtable, build the title, spacer and 32 tuning items (bounds in `f12`/`f13`) in
/// order, add all 34 items to the page in the same order, and return the whole `this`.
pub fn avalanche_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(MENU_VTABLE), AVALANCHE_VTABLE_VALUE as u64);

    for item in &AVALANCHE_ITEMS {
        let address = item_at(me, item.offset);
        match item.kind {
            ItemKind::Label { text } => label_item(c, address, text)?,
            ItemKind::Spacer { height } => spacer_item(c, address, height)?,
            ItemKind::Int {
                index,
                var,
                min,
                max,
                name,
            } => int_item(c, address, index, var, min, max, name)?,
            ItemKind::Float {
                index,
                var,
                name,
                min,
                max,
            } => float_item(c, address, index, var, name, min, max)?,
        }
    }
    for item in &AVALANCHE_ITEMS {
        add_item(c, this, item_at(me, item.offset))?;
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

macro_rules! activate_adapters {
    ($(($adapter:ident, $native:ident)),* $(,)?) => {
        $(
            fn $adapter(c: &mut Cpu) {
                let ra = c.g[RA][0];
                let r = $native(c, arg64(c, 0), arg64(c, 1));
                done_u64(c, ra, r);
            }
        )*
    };
}

macro_rules! deactivate_adapters {
    ($(($adapter:ident, $native:ident)),* $(,)?) => {
        $(
            fn $adapter(c: &mut Cpu) {
                let ra = c.g[RA][0];
                let r = $native(c, arg64(c, 0));
                done_u64(c, ra, r);
            }
        )*
    };
}

activate_adapters!(
    (a_shadow_menu_on_activate, shadow_menu_on_activate),
    (
        a_snow_surface_menu_on_activate,
        snow_surface_menu_on_activate
    ),
    (a_board_trail_menu_on_activate, board_trail_menu_on_activate),
    (a_flags_menu_on_activate, flags_menu_on_activate),
    (
        a_power_up_fx_toggles_menu_on_activate,
        power_up_fx_toggles_menu_on_activate
    ),
    (
        a_snowfall_toggles_menu_on_activate,
        snowfall_toggles_menu_on_activate
    ),
    (
        a_camera_splash_menu_on_activate,
        camera_splash_menu_on_activate
    ),
    (a_tube_menu_on_activate, tube_menu_on_activate),
    (a_path_arrow_menu_on_activate, path_arrow_menu_on_activate),
);

deactivate_adapters!(
    (
        a_screen_tint_menu_on_deactivate,
        screen_tint_menu_on_deactivate
    ),
    (a_shadow_menu_on_deactivate, shadow_menu_on_deactivate),
    (
        a_snow_surface_menu_on_deactivate,
        snow_surface_menu_on_deactivate
    ),
    (
        a_board_trail_menu_on_deactivate,
        board_trail_menu_on_deactivate
    ),
    (a_flags_menu_on_deactivate, flags_menu_on_deactivate),
    (
        a_power_up_fx_toggles_menu_on_deactivate,
        power_up_fx_toggles_menu_on_deactivate
    ),
    (
        a_snowfall_toggles_menu_on_deactivate,
        snowfall_toggles_menu_on_deactivate
    ),
    (
        a_camera_splash_menu_on_deactivate,
        camera_splash_menu_on_deactivate
    ),
    (a_tube_menu_on_deactivate, tube_menu_on_deactivate),
    (
        a_path_arrow_menu_on_deactivate,
        path_arrow_menu_on_deactivate
    ),
);

fn a_visual_effects_menus_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = visual_effects_menus_global_ctors(c);
    done_u64(c, ra, r);
}

fn a_visual_effects_menus_global_dtors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = visual_effects_menus_global_dtors(c);
    done_u64(c, ra, r);
}

fn a_avalanche_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0024_fce0,
        a_screen_tint_menu_on_deactivate,
        "ScreenTintMenu_OnDeactivate",
    ),
    (
        0x0024_fdc0,
        a_shadow_menu_on_activate,
        "ShadowMenu_OnActivate",
    ),
    (
        0x0024_fde0,
        a_shadow_menu_on_deactivate,
        "ShadowMenu_OnDeactivate",
    ),
    (
        0x0024_fea8,
        a_snow_surface_menu_on_activate,
        "SnowSurfaceMenu_OnActivate",
    ),
    (
        0x0024_fec8,
        a_snow_surface_menu_on_deactivate,
        "SnowSurfaceMenu_OnDeactivate",
    ),
    (
        0x0024_fee8,
        a_board_trail_menu_on_activate,
        "BoardTrailMenu_OnActivate",
    ),
    (
        0x0024_ff08,
        a_board_trail_menu_on_deactivate,
        "BoardTrailMenu_OnDeactivate",
    ),
    (
        0x0024_ff90,
        a_flags_menu_on_activate,
        "FlagsMenu_OnActivate",
    ),
    (
        0x0024_ffb0,
        a_flags_menu_on_deactivate,
        "FlagsMenu_OnDeactivate",
    ),
    (
        0x0024_ffd0,
        a_power_up_fx_toggles_menu_on_activate,
        "PowerUpFXTogglesMenu_OnActivate",
    ),
    (
        0x0024_fff0,
        a_power_up_fx_toggles_menu_on_deactivate,
        "PowerUpFXTogglesMenu_OnDeactivate",
    ),
    (
        0x0025_0010,
        a_snowfall_toggles_menu_on_activate,
        "SnowfallTogglesMenu_OnActivate",
    ),
    (
        0x0025_0030,
        a_snowfall_toggles_menu_on_deactivate,
        "SnowfallTogglesMenu_OnDeactivate",
    ),
    (
        0x0025_0050,
        a_camera_splash_menu_on_activate,
        "CameraSplashMenu_OnActivate",
    ),
    (
        0x0025_0070,
        a_camera_splash_menu_on_deactivate,
        "CameraSplashMenu_OnDeactivate",
    ),
    (0x0025_0128, a_tube_menu_on_activate, "TubeMenu_OnActivate"),
    (
        0x0025_0148,
        a_tube_menu_on_deactivate,
        "TubeMenu_OnDeactivate",
    ),
    (
        0x0025_0168,
        a_path_arrow_menu_on_activate,
        "PathArrowMenu_OnActivate",
    ),
    (
        0x0025_0188,
        a_path_arrow_menu_on_deactivate,
        "PathArrowMenu_OnDeactivate",
    ),
    (
        0x0025_01a8,
        a_visual_effects_menus_global_ctors,
        "VisualEffectsMenus_GlobalCtors",
    ),
    (
        0x0025_01c8,
        a_visual_effects_menus_global_dtors,
        "VisualEffectsMenus_GlobalDtors",
    ),
    (0x0025_01e8, a_avalanche_menu_ctor, "AvalancheMenu_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_12`).
    const GATE: u32 = DATA + 0x33c0;
    const MAGIC: u32 = 0x5e24_000d;

    // Private fixture range: DATA + 0xa0_0000 .. DATA + 0xa4_0000.
    const F: u32 = DATA + 0xa0_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x1000;
    const SELF: u32 = F + 0x8000;
    const SELF_WORDS: u32 = 0x900 / 4;

    // CFG words.
    const CFG_CALL_INDEX: u32 = 0x00;
    const CFG_UNWIND_AT: u32 = 0x04;
    const CFG_FAKE_RET: u32 = 0x08;

    // Journal record layout (one 0x40-byte record per call, indexed by the call index).
    const REC_A0: u32 = 0x00;
    const REC_A1: u32 = 0x08;
    const REC_A2: u32 = 0x10;
    const REC_A3: u32 = 0x18;
    const REC_T0: u32 = 0x20;
    const REC_T1: u32 = 0x28;
    const REC_F12: u32 = 0x30;
    const REC_F13: u32 = 0x38;

    const ENTRY_SCREEN_TINT_DEACTIVATE: u32 = 0x0024_fce0;
    const ENTRY_SHADOW_ACTIVATE: u32 = 0x0024_fdc0;
    const ENTRY_SHADOW_DEACTIVATE: u32 = 0x0024_fde0;
    const ENTRY_SNOW_SURFACE_ACTIVATE: u32 = 0x0024_fea8;
    const ENTRY_SNOW_SURFACE_DEACTIVATE: u32 = 0x0024_fec8;
    const ENTRY_BOARD_TRAIL_ACTIVATE: u32 = 0x0024_fee8;
    const ENTRY_BOARD_TRAIL_DEACTIVATE: u32 = 0x0024_ff08;
    const ENTRY_FLAGS_ACTIVATE: u32 = 0x0024_ff90;
    const ENTRY_FLAGS_DEACTIVATE: u32 = 0x0024_ffb0;
    const ENTRY_POWER_UP_FX_ACTIVATE: u32 = 0x0024_ffd0;
    const ENTRY_POWER_UP_FX_DEACTIVATE: u32 = 0x0024_fff0;
    const ENTRY_SNOWFALL_ACTIVATE: u32 = 0x0025_0010;
    const ENTRY_SNOWFALL_DEACTIVATE: u32 = 0x0025_0030;
    const ENTRY_CAMERA_SPLASH_ACTIVATE: u32 = 0x0025_0050;
    const ENTRY_CAMERA_SPLASH_DEACTIVATE: u32 = 0x0025_0070;
    const ENTRY_TUBE_ACTIVATE: u32 = 0x0025_0128;
    const ENTRY_TUBE_DEACTIVATE: u32 = 0x0025_0148;
    const ENTRY_PATH_ARROW_ACTIVATE: u32 = 0x0025_0168;
    const ENTRY_PATH_ARROW_DEACTIVATE: u32 = 0x0025_0188;
    const ENTRY_GLOBAL_CTORS: u32 = 0x0025_01a8;
    const ENTRY_GLOBAL_DTORS: u32 = 0x0025_01c8;
    const ENTRY_AVALANCHE_CTOR: u32 = 0x0025_01e8;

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

    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG + CFG_CALL_INDEX);
        c.bus.write32(CFG + CFG_CALL_INDEX, n + 1);
        n
    }

    fn unwind_due(c: &mut Cpu, n: u32) -> bool {
        if n == c.bus.read32(CFG + CFG_UNWIND_AT) {
            let marker = 0xdead_0000u64 | ((n as u64) << 4);
            c.g[V0][0] = marker;
            c.pc = marker as u32;
            true
        } else {
            false
        }
    }

    fn answer(c: &mut Cpu) {
        c.g[V0][0] = c.bus.read64(CFG + CFG_FAKE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn record(c: &mut Cpu, n: u32, lanes: &[(u32, u64)]) {
        if n < 69 {
            let rec = JOURNAL + 0x40 * n;
            for &(off, v) in lanes {
                c.bus.write64(rec + off, v);
            }
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------
    // Each journals only the argument lanes the real callee reads, into the per-call record in
    // RAM, so the whole 64-bit lanes and the lanes the call log does not compare (t0/t1,
    // f12/f13) are checked by the RAM diff. The call at CFG_UNWIND_AT leaves a deterministic
    // marker in v0 and never returns to the generated return address.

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
        answer(c);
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
        answer(c);
    }

    fn fake_static_init_destroy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_static_init_destroy),
                ssx3_ee::s06::f_0024e8d8__generated,
            );
        }
        let n = next_call(c);
        record(c, n, &[(REC_A0, c.g[A0][0]), (REC_A1, c.g[A1][0])]);
        if unwind_due(c, n) {
            return;
        }
        answer(c);
    }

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
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBF60),
                fake_on_activate,
                prev_cell(fake_on_activate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBFD0),
                fake_on_deactivate,
                prev_cell(fake_on_deactivate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024E8D8),
                fake_static_init_destroy,
                prev_cell(fake_static_init_destroy),
            );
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, CFG + CFG_CALL_INDEX, 0);
        put32(c, CFG + CFG_UNWIND_AT, u32::MAX);
        put64(c, CFG + CFG_FAKE_RET, 0);
        arm(c);
        r
    }

    macro_rules! pair_result {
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

    fn run_activate(old: fn(&mut Cpu), new: fn(&mut Cpu), entry: u32) {
        fakes::boundary(old, new, 32, &|c, seed| {
            let mut r = prepare(c, seed, entry);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 4 == 0 { 0 } else { u32::MAX },
            );
        });
    }

    fn run_deactivate(old: fn(&mut Cpu), new: fn(&mut Cpu), entry: u32) {
        fakes::boundary(old, new, 32, &|c, seed| {
            let mut r = prepare(c, seed, entry);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 4 == 0 { 0 } else { u32::MAX },
            );
        });
    }

    fn run_global(old: fn(&mut Cpu), new: fn(&mut Cpu), entry: u32) {
        fakes::boundary(old, new, 24, &|c, seed| {
            let mut r = prepare(c, seed, entry);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 3 == 0 { 0 } else { u32::MAX },
            );
        });
    }

    // --- Focus wrappers. ---------------------------------------------------------------------
    // Branches: one forwarding call (whole 64-bit self and, for OnActivate, whole 64-bit
    // menuSys; the callee ignores trailing lanes) and its unwind at call 0 / normal return;
    // live whole v0 from the callee is written to RESULT and compared.

    pair_result!(
        old_screen_tint_menu_on_deactivate,
        new_screen_tint_menu_on_deactivate,
        ssx3_ee::s06::f_0024fce0__generated,
        a_screen_tint_menu_on_deactivate
    );
    #[test]
    fn screen_tint_menu_on_deactivate_boundary() {
        run_deactivate(
            old_screen_tint_menu_on_deactivate,
            new_screen_tint_menu_on_deactivate,
            ENTRY_SCREEN_TINT_DEACTIVATE,
        );
    }

    pair_result!(
        old_shadow_menu_on_activate,
        new_shadow_menu_on_activate,
        ssx3_ee::s06::f_0024fdc0__generated,
        a_shadow_menu_on_activate
    );
    #[test]
    fn shadow_menu_on_activate_boundary() {
        run_activate(
            old_shadow_menu_on_activate,
            new_shadow_menu_on_activate,
            ENTRY_SHADOW_ACTIVATE,
        );
    }

    pair_result!(
        old_shadow_menu_on_deactivate,
        new_shadow_menu_on_deactivate,
        ssx3_ee::s06::f_0024fde0__generated,
        a_shadow_menu_on_deactivate
    );
    #[test]
    fn shadow_menu_on_deactivate_boundary() {
        run_deactivate(
            old_shadow_menu_on_deactivate,
            new_shadow_menu_on_deactivate,
            ENTRY_SHADOW_DEACTIVATE,
        );
    }

    pair_result!(
        old_snow_surface_menu_on_activate,
        new_snow_surface_menu_on_activate,
        ssx3_ee::s06::f_0024fea8__generated,
        a_snow_surface_menu_on_activate
    );
    #[test]
    fn snow_surface_menu_on_activate_boundary() {
        run_activate(
            old_snow_surface_menu_on_activate,
            new_snow_surface_menu_on_activate,
            ENTRY_SNOW_SURFACE_ACTIVATE,
        );
    }

    pair_result!(
        old_snow_surface_menu_on_deactivate,
        new_snow_surface_menu_on_deactivate,
        ssx3_ee::s06::f_0024fec8__generated,
        a_snow_surface_menu_on_deactivate
    );
    #[test]
    fn snow_surface_menu_on_deactivate_boundary() {
        run_deactivate(
            old_snow_surface_menu_on_deactivate,
            new_snow_surface_menu_on_deactivate,
            ENTRY_SNOW_SURFACE_DEACTIVATE,
        );
    }

    pair_result!(
        old_board_trail_menu_on_activate,
        new_board_trail_menu_on_activate,
        ssx3_ee::s06::f_0024fee8__generated,
        a_board_trail_menu_on_activate
    );
    #[test]
    fn board_trail_menu_on_activate_boundary() {
        run_activate(
            old_board_trail_menu_on_activate,
            new_board_trail_menu_on_activate,
            ENTRY_BOARD_TRAIL_ACTIVATE,
        );
    }

    pair_result!(
        old_board_trail_menu_on_deactivate,
        new_board_trail_menu_on_deactivate,
        ssx3_ee::s06::f_0024ff08__generated,
        a_board_trail_menu_on_deactivate
    );
    #[test]
    fn board_trail_menu_on_deactivate_boundary() {
        run_deactivate(
            old_board_trail_menu_on_deactivate,
            new_board_trail_menu_on_deactivate,
            ENTRY_BOARD_TRAIL_DEACTIVATE,
        );
    }

    pair_result!(
        old_flags_menu_on_activate,
        new_flags_menu_on_activate,
        ssx3_ee::s06::f_0024ff90__generated,
        a_flags_menu_on_activate
    );
    #[test]
    fn flags_menu_on_activate_boundary() {
        run_activate(
            old_flags_menu_on_activate,
            new_flags_menu_on_activate,
            ENTRY_FLAGS_ACTIVATE,
        );
    }

    pair_result!(
        old_flags_menu_on_deactivate,
        new_flags_menu_on_deactivate,
        ssx3_ee::s06::f_0024ffb0__generated,
        a_flags_menu_on_deactivate
    );
    #[test]
    fn flags_menu_on_deactivate_boundary() {
        run_deactivate(
            old_flags_menu_on_deactivate,
            new_flags_menu_on_deactivate,
            ENTRY_FLAGS_DEACTIVATE,
        );
    }

    pair_result!(
        old_power_up_fx_toggles_menu_on_activate,
        new_power_up_fx_toggles_menu_on_activate,
        ssx3_ee::s06::f_0024ffd0__generated,
        a_power_up_fx_toggles_menu_on_activate
    );
    #[test]
    fn power_up_fx_toggles_menu_on_activate_boundary() {
        run_activate(
            old_power_up_fx_toggles_menu_on_activate,
            new_power_up_fx_toggles_menu_on_activate,
            ENTRY_POWER_UP_FX_ACTIVATE,
        );
    }

    pair_result!(
        old_power_up_fx_toggles_menu_on_deactivate,
        new_power_up_fx_toggles_menu_on_deactivate,
        ssx3_ee::s06::f_0024fff0__generated,
        a_power_up_fx_toggles_menu_on_deactivate
    );
    #[test]
    fn power_up_fx_toggles_menu_on_deactivate_boundary() {
        run_deactivate(
            old_power_up_fx_toggles_menu_on_deactivate,
            new_power_up_fx_toggles_menu_on_deactivate,
            ENTRY_POWER_UP_FX_DEACTIVATE,
        );
    }

    pair_result!(
        old_snowfall_toggles_menu_on_activate,
        new_snowfall_toggles_menu_on_activate,
        ssx3_ee::s06::f_00250010__generated,
        a_snowfall_toggles_menu_on_activate
    );
    #[test]
    fn snowfall_toggles_menu_on_activate_boundary() {
        run_activate(
            old_snowfall_toggles_menu_on_activate,
            new_snowfall_toggles_menu_on_activate,
            ENTRY_SNOWFALL_ACTIVATE,
        );
    }

    pair_result!(
        old_snowfall_toggles_menu_on_deactivate,
        new_snowfall_toggles_menu_on_deactivate,
        ssx3_ee::s06::f_00250030__generated,
        a_snowfall_toggles_menu_on_deactivate
    );
    #[test]
    fn snowfall_toggles_menu_on_deactivate_boundary() {
        run_deactivate(
            old_snowfall_toggles_menu_on_deactivate,
            new_snowfall_toggles_menu_on_deactivate,
            ENTRY_SNOWFALL_DEACTIVATE,
        );
    }

    pair_result!(
        old_camera_splash_menu_on_activate,
        new_camera_splash_menu_on_activate,
        ssx3_ee::s06::f_00250050__generated,
        a_camera_splash_menu_on_activate
    );
    #[test]
    fn camera_splash_menu_on_activate_boundary() {
        run_activate(
            old_camera_splash_menu_on_activate,
            new_camera_splash_menu_on_activate,
            ENTRY_CAMERA_SPLASH_ACTIVATE,
        );
    }

    pair_result!(
        old_camera_splash_menu_on_deactivate,
        new_camera_splash_menu_on_deactivate,
        ssx3_ee::s06::f_00250070__generated,
        a_camera_splash_menu_on_deactivate
    );
    #[test]
    fn camera_splash_menu_on_deactivate_boundary() {
        run_deactivate(
            old_camera_splash_menu_on_deactivate,
            new_camera_splash_menu_on_deactivate,
            ENTRY_CAMERA_SPLASH_DEACTIVATE,
        );
    }

    pair_result!(
        old_tube_menu_on_activate,
        new_tube_menu_on_activate,
        ssx3_ee::s06::f_00250128__generated,
        a_tube_menu_on_activate
    );
    #[test]
    fn tube_menu_on_activate_boundary() {
        run_activate(
            old_tube_menu_on_activate,
            new_tube_menu_on_activate,
            ENTRY_TUBE_ACTIVATE,
        );
    }

    pair_result!(
        old_tube_menu_on_deactivate,
        new_tube_menu_on_deactivate,
        ssx3_ee::s06::f_00250148__generated,
        a_tube_menu_on_deactivate
    );
    #[test]
    fn tube_menu_on_deactivate_boundary() {
        run_deactivate(
            old_tube_menu_on_deactivate,
            new_tube_menu_on_deactivate,
            ENTRY_TUBE_DEACTIVATE,
        );
    }

    pair_result!(
        old_path_arrow_menu_on_activate,
        new_path_arrow_menu_on_activate,
        ssx3_ee::s06::f_00250168__generated,
        a_path_arrow_menu_on_activate
    );
    #[test]
    fn path_arrow_menu_on_activate_boundary() {
        run_activate(
            old_path_arrow_menu_on_activate,
            new_path_arrow_menu_on_activate,
            ENTRY_PATH_ARROW_ACTIVATE,
        );
    }

    pair_result!(
        old_path_arrow_menu_on_deactivate,
        new_path_arrow_menu_on_deactivate,
        ssx3_ee::s06::f_00250188__generated,
        a_path_arrow_menu_on_deactivate
    );
    #[test]
    fn path_arrow_menu_on_deactivate_boundary() {
        run_deactivate(
            old_path_arrow_menu_on_deactivate,
            new_path_arrow_menu_on_deactivate,
            ENTRY_PATH_ARROW_DEACTIVATE,
        );
    }

    // --- VisualEffectsMenus_GlobalCtors / GlobalDtors. ----------------------------------------
    // Branches: the single static init/destroy call with constants (1/0, 0xffff) and its unwind
    // at call 0 / normal return; the callee's whole v0 is written to RESULT and compared.

    pair_result!(
        old_visual_effects_menus_global_ctors,
        new_visual_effects_menus_global_ctors,
        ssx3_ee::s06::f_002501a8__generated,
        a_visual_effects_menus_global_ctors
    );
    #[test]
    fn visual_effects_menus_global_ctors_boundary() {
        run_global(
            old_visual_effects_menus_global_ctors,
            new_visual_effects_menus_global_ctors,
            ENTRY_GLOBAL_CTORS,
        );
    }

    pair_result!(
        old_visual_effects_menus_global_dtors,
        new_visual_effects_menus_global_dtors,
        ssx3_ee::s06::f_002501c8__generated,
        a_visual_effects_menus_global_dtors
    );
    #[test]
    fn visual_effects_menus_global_dtors_boundary() {
        run_global(
            old_visual_effects_menus_global_dtors,
            new_visual_effects_menus_global_dtors,
            ENTRY_GLOBAL_DTORS,
        );
    }

    // --- AvalancheMenu_ctor. ------------------------------------------------------------------
    // Branches: straight line of 69 calls (page ctor with whole this, vtable store, 34 item
    // constructors in order with their gp-relative variables/names/bounds, 34 addItem calls in
    // order) with an early return at each call's unwind check (all 69 call indices reached by
    // seeds 0..68), plus the full normal path (seed 69) returning whole this; high bits of this
    // vary, and the item argument journals compare a0..a3/t0/t1/f12/f13 across the RAM diff.

    pair_result!(
        old_avalanche_menu_ctor,
        new_avalanche_menu_ctor,
        ssx3_ee::s06::f_002501e8__generated,
        a_avalanche_menu_ctor
    );
    #[test]
    fn avalanche_menu_ctor_boundary() {
        fakes::boundary(
            old_avalanche_menu_ctor,
            new_avalanche_menu_ctor,
            70,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_AVALANCHE_CTOR as u64, 0);
                c.pc = ENTRY_AVALANCHE_CTOR;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                put64(c, RESULT, 0);
                put32(c, CFG + CFG_CALL_INDEX, 0);
                put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
                let unwind = match seed % 72 {
                    0..=68 => seed % 72,
                    69 => u32::MAX,
                    70 => 0,
                    _ => 68,
                };
                put32(c, CFG + CFG_UNWIND_AT, unwind);
                fill(c, &mut r, SELF, SELF_WORDS);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.g[T0][0] = 0;
                c.g[T1][0] = 0;
                c.g[T2][0] = 0;
                c.g[T3][0] = 0;
                arm(c);
            },
        );
    }
}
