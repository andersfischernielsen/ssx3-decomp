//! `debugmenu_5` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-debugmenu-5`): the visual-effects debug menus' static initialiser/destructor
//! (`__sti__visualeffectsmenu_cpp`, `VisualEffectsMenus_StaticInitDestroy`).
//!
//! The colour vectors (`sV4_E8D8`) and slot objects (`sSlot_E8D8`) keep their guest layout at
//! their original global addresses; the native body writes the exact float bit patterns the old
//! body loads from GP-relative `.sdata` into those globals, zeros `D_004A4FE8`/`D_004A4FEC` and
//! fills each of the 14 slot words with `n | n << 8` (the trailing `int c` of each slot is left
//! untouched, as the old constructor leaves it). The 17 menu constructors and the destructor
//! chain (including the seven inlined `cMenuItem`/`cMenu` destructor blocks) stay register-level
//! calls by address through `call_full`, with whole 64-bit argument lanes so the call logs match.
//!
//! Floats: no arithmetic; the old body only copied the `.sdata` float bit patterns into guest
//! globals, so the table stores those exact `u32` bit patterns (no PS2 float helper needed). The
//! initialiser leaves the last table constants in `f12`/`f13` (`0x3f4c_cccd`/`0x3ea4_b685`); the
//! typed init path sets those two dead float lanes at the same point so the recorded call lanes
//! match (the unary constructors do not read them). Not reproduced on purpose: cycle charges,
//! the guest stack frame and saved registers, the stale argument lanes for callees that ignore
//! them, the byte-then-word store pairs of the slot constructors, and the other FPU register
//! leftovers. Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// `DEFAULT_INIT_PRIORITY` (0xffff): the only priority the static routine acts for.
const DEFAULT_INIT_PRIORITY: u64 = 0xffff;

// --- Guest functions still called by address. --------------------------------------------------

// The 17 static menu constructors, in construction order.
const RENDER_TOGGLES_MENU_CTOR: u32 = 0x0024_7e60;
const VISUAL_EFFECTS_TEST_MENU_CTOR: u32 = 0x0024_8970;
const LIGHT_GLOW_MENU_CTOR: u32 = 0x0024_9148;
const PLANTS_MENU_CTOR: u32 = 0x0024_8dc8;
const DEPTH_FOG_MENU_CTOR: u32 = 0x0024_98a0;
const HEIGHT_FOG_MENU_CTOR: u32 = 0x0024_9b28;
const DETAIL_SYSTEM_MENU_CTOR: u32 = 0x0024_9c68;
const SCREEN_TINT_MENU_CTOR: u32 = 0x0024_a228;
const SHADOW_MENU_CTOR: u32 = 0x0024_abb8;
const SNOW_SURFACE_MENU_CTOR: u32 = 0x0024_ae90;
const BOARD_TRAIL_MENU_CTOR: u32 = 0x0024_b0e8;
const FLAGS_MENU_CTOR: u32 = 0x0024_b6d0;
const POWER_UP_FX_TOGGLES_MENU_CTOR: u32 = 0x0024_b7d0;
const SNOWFALL_TOGGLES_MENU_CTOR: u32 = 0x0024_bbe8;
const SPLASH_TOGGLES_MENU_CTOR: u32 = 0x0024_bf60;
const TUBE_MENU_CTOR: u32 = 0x0024_cca0;
const PATH_ARROW_MENU_CTOR: u32 = 0x0024_ceb0;

// The out-of-line menu destructors and the two menu item/base destructors.
const PATH_ARROW_MENU_DTOR: u32 = 0x0024_e7c8;
const SPLASH_TOGGLES_MENU_DTOR: u32 = 0x0024_e388;
const SNOWFALL_TOGGLES_MENU_DTOR: u32 = 0x0024_e200;
const POWER_UP_FX_TOGGLES_MENU_DTOR: u32 = 0x0024_e0f8;
const BOARD_TRAIL_MENU_DTOR: u32 = 0x0024_dfa0;
const SCREEN_TINT_MENU_DTOR: u32 = 0x0024_dd70;
const DEPTH_FOG_MENU_DTOR: u32 = 0x0024_dc68;
const LIGHT_GLOW_MENU_DTOR: u32 = 0x0024_dab8;
const VISUAL_EFFECTS_TEST_MENU_DTOR: u32 = 0x0024_d998;
const RENDER_TOGGLES_MENU_DTOR: u32 = 0x0024_d710;
const MENU_ITEM_DTOR: u32 = 0x002c_a280;
const MENU_BASE_DTOR: u32 = 0x002c_aa80;

// --- Guest data and offsets. -------------------------------------------------------------------

// The 17 static menu objects (the `__*Menu` symbols of the C++ unit).
const RENDER_TOGGLES_MENU: u32 = 0x004c_98e0;
const VISUAL_EFFECTS_TEST_MENU: u32 = 0x004c_a328;
const LIGHT_GLOW_MENU: u32 = 0x004c_a7c0;
const PLANTS_MENU: u32 = 0x004c_aef8;
const DEPTH_FOG_MENU: u32 = 0x004c_b2c8;
const HEIGHT_FOG_MENU: u32 = 0x004c_bbe8;
const DETAIL_SYSTEM_MENU: u32 = 0x004c_bde8;
const SCREEN_TINT_MENU: u32 = 0x004c_c150;
const SHADOW_MENU: u32 = 0x004c_cab0;
const SNOW_SURFACE_MENU: u32 = 0x004c_cde0;
const BOARD_TRAIL_MENU: u32 = 0x004c_d0a8;
const FLAGS_MENU: u32 = 0x004c_d678;
const POWER_UP_FX_TOGGLES_MENU: u32 = 0x004c_d840;
const SNOWFALL_TOGGLES_MENU: u32 = 0x004c_dc88;
const SPLASH_TOGGLES_MENU: u32 = 0x004c_eca8;
const TUBE_MENU: u32 = 0x004d_11f0;
const PATH_ARROW_MENU: u32 = 0x004d_1480;

/// The two globals cleared ahead of the slot objects (`D_004A4FEC`, `D_004A4FE8`).
const D_004A4FEC: u32 = 0x004a_4fec;
const D_004A4FE8: u32 = 0x004a_4fe8;
/// The 14 slot objects (`D_004A4FF0`..`D_004A5058`), 8 bytes apart.
const SLOTS: [u32; 14] = [
    0x004a_4ff0,
    0x004a_4ff8,
    0x004a_5000,
    0x004a_5008,
    0x004a_5010,
    0x004a_5018,
    0x004a_5020,
    0x004a_5028,
    0x004a_5030,
    0x004a_5038,
    0x004a_5040,
    0x004a_5048,
    0x004a_5050,
    0x004a_5058,
];

// The `cTubeMenu` item offsets in `cTubeMenu_dtor` order.
const TUBE_B: u32 = 0x25c;
const TUBE_G: u32 = 0x22c;
const TUBE_R: u32 = 0x1fc;
const TUBE_SCALE_HEIGHT: u32 = 0x1c8;
const TUBE_SCALE_WIDTH: u32 = 0x194;
const TUBE_ENABLE: u32 = 0x164;
const TUBE_SPACE: u32 = 0x14c;
const TUBE_TITLE: u32 = 0x130;
const TUBE_DTOR_ITEMS: [u32; 8] = [
    TUBE_B,
    TUBE_G,
    TUBE_R,
    TUBE_SCALE_HEIGHT,
    TUBE_SCALE_WIDTH,
    TUBE_ENABLE,
    TUBE_SPACE,
    TUBE_TITLE,
];

// The `cFlagsMenu` item offsets in `cFlagsMenu_dtor` order.
const FLAGS_ENABLE_RENDER: u32 = 0x194;
const FLAGS_ENABLE_UPDATE: u32 = 0x164;
const FLAGS_SPACE: u32 = 0x14c;
const FLAGS_TITLE: u32 = 0x130;
const FLAGS_DTOR_ITEMS: [u32; 4] = [
    FLAGS_ENABLE_RENDER,
    FLAGS_ENABLE_UPDATE,
    FLAGS_SPACE,
    FLAGS_TITLE,
];

// The `cSnowSurfaceMenu` item offsets in `cSnowSurfaceMenu_dtor` order.
const SNOW_SURFACE_MAX_COLOUR_SCALE: u32 = 0x294;
const SNOW_SURFACE_MIN_COLOUR_SCALE: u32 = 0x260;
const SNOW_SURFACE_NOISE: u32 = 0x22c;
const SNOW_SURFACE_BUMP: u32 = 0x1f8;
const SNOW_SURFACE_BASE: u32 = 0x1c4;
const SNOW_SURFACE_ENABLE_PATCH_REFLECT: u32 = 0x194;
const SNOW_SURFACE_ENABLE: u32 = 0x164;
const SNOW_SURFACE_SPACE: u32 = 0x14c;
const SNOW_SURFACE_TITLE: u32 = 0x130;
const SNOW_SURFACE_DTOR_ITEMS: [u32; 9] = [
    SNOW_SURFACE_MAX_COLOUR_SCALE,
    SNOW_SURFACE_MIN_COLOUR_SCALE,
    SNOW_SURFACE_NOISE,
    SNOW_SURFACE_BUMP,
    SNOW_SURFACE_BASE,
    SNOW_SURFACE_ENABLE_PATCH_REFLECT,
    SNOW_SURFACE_ENABLE,
    SNOW_SURFACE_SPACE,
    SNOW_SURFACE_TITLE,
];

// The `cShadowMenu` item offsets in `cShadowMenu_dtor` order.
const SHADOW_END_UV: u32 = 0x2fc;
const SHADOW_START_UV: u32 = 0x2c8;
const SHADOW_INTENSITY: u32 = 0x294;
const SHADOW_LENGTH: u32 = 0x260;
const SHADOW_DIR_Z: u32 = 0x22c;
const SHADOW_DIR_Y: u32 = 0x1f8;
const SHADOW_DIR_X: u32 = 0x1c4;
const SHADOW_SHOW_POLYS: u32 = 0x194;
const SHADOW_ENABLE: u32 = 0x164;
const SHADOW_SPACE: u32 = 0x14c;
const SHADOW_TITLE: u32 = 0x130;
const SHADOW_DTOR_ITEMS: [u32; 11] = [
    SHADOW_END_UV,
    SHADOW_START_UV,
    SHADOW_INTENSITY,
    SHADOW_LENGTH,
    SHADOW_DIR_Z,
    SHADOW_DIR_Y,
    SHADOW_DIR_X,
    SHADOW_SHOW_POLYS,
    SHADOW_ENABLE,
    SHADOW_SPACE,
    SHADOW_TITLE,
];

// The `cDetailSystemMenu` item offsets in `cDetailSystemMenu_dtor` order.
const DETAIL_SYSTEM_XBOX_MAX_SIZE: u32 = 0x334;
const DETAIL_SYSTEM_XBOX_MIN_SIZE: u32 = 0x300;
const DETAIL_SYSTEM_XBOX_SIZE: u32 = 0x2cc;
const DETAIL_SYSTEM_XBOX_NUM_SPARKLES: u32 = 0x298;
const DETAIL_SYSTEM_PS2_MAX_SPARKLE_SIZE: u32 = 0x264;
const DETAIL_SYSTEM_PS2_MIN_SPARKLE_SIZE: u32 = 0x230;
const DETAIL_SYSTEM_PS2_SPARKLE_SIZE: u32 = 0x1fc;
const DETAIL_SYSTEM_PS2_SPARKLE_COUNT: u32 = 0x1c8;
const DETAIL_SYSTEM_SPIN_SCALE: u32 = 0x194;
const DETAIL_SYSTEM_ENABLE: u32 = 0x164;
const DETAIL_SYSTEM_SPACE: u32 = 0x14c;
const DETAIL_SYSTEM_TITLE: u32 = 0x130;
const DETAIL_SYSTEM_DTOR_ITEMS: [u32; 12] = [
    DETAIL_SYSTEM_XBOX_MAX_SIZE,
    DETAIL_SYSTEM_XBOX_MIN_SIZE,
    DETAIL_SYSTEM_XBOX_SIZE,
    DETAIL_SYSTEM_XBOX_NUM_SPARKLES,
    DETAIL_SYSTEM_PS2_MAX_SPARKLE_SIZE,
    DETAIL_SYSTEM_PS2_MIN_SPARKLE_SIZE,
    DETAIL_SYSTEM_PS2_SPARKLE_SIZE,
    DETAIL_SYSTEM_PS2_SPARKLE_COUNT,
    DETAIL_SYSTEM_SPIN_SCALE,
    DETAIL_SYSTEM_ENABLE,
    DETAIL_SYSTEM_SPACE,
    DETAIL_SYSTEM_TITLE,
];

// The `cHeightFogMenu` item offsets in `cHeightFogMenu_dtor` order.
const HEIGHT_FOG_THICKNESS: u32 = 0x1c8;
const HEIGHT_FOG_START_HEIGHT: u32 = 0x194;
const HEIGHT_FOG_ENABLE: u32 = 0x164;
const HEIGHT_FOG_SPACE: u32 = 0x14c;
const HEIGHT_FOG_TITLE: u32 = 0x130;
const HEIGHT_FOG_DTOR_ITEMS: [u32; 5] = [
    HEIGHT_FOG_THICKNESS,
    HEIGHT_FOG_START_HEIGHT,
    HEIGHT_FOG_ENABLE,
    HEIGHT_FOG_SPACE,
    HEIGHT_FOG_TITLE,
];

// The `cPlantsMenu` item offsets in `cPlantsMenu_dtor` order.
const PLANTS_BRANCH_DIRECTION: u32 = 0x398;
const PLANTS_SWAY_DIRECTION: u32 = 0x364;
const PLANTS_BRANCH_FREQUENCY2: u32 = 0x330;
const PLANTS_BRANCH_FREQUENCY: u32 = 0x2fc;
const PLANTS_ROTATION_FREQUENCY: u32 = 0x2c8;
const PLANTS_SWAY_FREQUENCY: u32 = 0x298;
const PLANTS_POSITION_SCALE: u32 = 0x264;
const PLANTS_ROTATION_AMPLITUDE: u32 = 0x230;
const PLANTS_BRANCH_AMPLITUDE: u32 = 0x1fc;
const PLANTS_SWAY_OFFSET: u32 = 0x1c8;
const PLANTS_SWAY_AMPLITUDE: u32 = 0x194;
const PLANTS_ENABLE: u32 = 0x164;
const PLANTS_SPACE: u32 = 0x14c;
const PLANTS_TITLE: u32 = 0x130;
const PLANTS_DTOR_ITEMS: [u32; 14] = [
    PLANTS_BRANCH_DIRECTION,
    PLANTS_SWAY_DIRECTION,
    PLANTS_BRANCH_FREQUENCY2,
    PLANTS_BRANCH_FREQUENCY,
    PLANTS_ROTATION_FREQUENCY,
    PLANTS_SWAY_FREQUENCY,
    PLANTS_POSITION_SCALE,
    PLANTS_ROTATION_AMPLITUDE,
    PLANTS_BRANCH_AMPLITUDE,
    PLANTS_SWAY_OFFSET,
    PLANTS_SWAY_AMPLITUDE,
    PLANTS_ENABLE,
    PLANTS_SPACE,
    PLANTS_TITLE,
];

/// The 56 `sV4_E8D8` colour vectors: (global address, [x, y, z, w] float bit patterns). The
/// first twelve are the `cfm_sav_Render_*` globals; the rest are `D_004C9620`..`D_004C98D0`.
const COLOUR_VECTORS: [(u32, [u32; 4]); 56] = [
    // cfm_sav_Render_Halo_SUN_kSunColour .. cfm_sav_Render_Sky_kSkyColor.
    (
        0x004c_9560,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004c_9570,
        [0x3eff_eeb3, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_9580,
        [0x3e04_a01b, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_9590,
        [0x3e65_a6c6, 0x3f70_b2fb, 0x3f0a_e1ac, 0x39d3_49bf],
    ),
    (
        0x004c_95a0,
        [0x3eee_2fbe, 0x3ea4_b685, 0x3f7e_8d54, 0x0000_0000],
    ),
    (
        0x004c_95b0,
        [0x3e36_323c, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_95c0,
        [0x3ee1_e18f, 0x3ed3_e8de, 0x3ea4_6aa1, 0x3ee1_309c],
    ),
    (
        0x004c_95d0,
        [0x3f00_4157, 0x3e7e_75bc, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_95e0,
        [0x3e8d_c24c, 0x3f23_ba56, 0x3e09_75f3, 0x0000_0000],
    ),
    (
        0x004c_95f0,
        [0x3f64_c5da, 0x3f06_bead, 0x3f01_512f, 0x3f5e_6517],
    ),
    (
        0x004c_9600,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9610,
        [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    // D_004C9620 .. D_004C98D0.
    (
        0x004c_9620,
        [0x3f80_0000, 0x3f0c_cccd, 0x3f08_f5c3, 0x3f0c_cccd],
    ),
    (
        0x004c_9630,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9640,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9650,
        [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9660,
        [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9670,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9680,
        [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004c_9690,
        [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004c_96a0,
        [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004c_96b0,
        [0x3f80_0000, 0x3f48_665e, 0x3d7c_cd10, 0x3d23_3376],
    ),
    (
        0x004c_96c0,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_7fdc, 0x0000_0000],
    ),
    (
        0x004c_96d0,
        [0x3f7d_198b, 0x3f6c_4d01, 0x3eaf_ad08, 0x0000_0000],
    ),
    (
        0x004c_96e0,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_96f0,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_3255, 0x0000_0000],
    ),
    (
        0x004c_9700,
        [0x3f80_0000, 0x3f6c_19b1, 0x3eaf_0004, 0x0000_0000],
    ),
    (
        0x004c_9710,
        [0x3f80_0000, 0x3f48_e64b, 0x3d78_0022, 0x3d26_6666],
    ),
    (
        0x004c_9720,
        [0x3f80_0000, 0x3f4c_cccd, 0x3ee6_6666, 0x3f80_0000],
    ),
    (
        0x004c_9730,
        [0x3f80_0000, 0x3ea8_0022, 0x3f80_0000, 0x3eb5_332b],
    ),
    (
        0x004c_9740,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9750,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9760,
        [0x3f80_0000, 0x3f5c_800f, 0x3ec3_32f0, 0x0000_0000],
    ),
    (
        0x004c_9770,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9780,
        [0x3f80_0000, 0x3ea6_1cbd, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_9790,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_97a0,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_97b0,
        [0x3f33_6178, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_97c0,
        [0x3f80_0000, 0x3f48_690e, 0x3d7b_84dc, 0x3d29_d51b],
    ),
    (
        0x004c_97d0,
        [0x3f80_0000, 0x3ea6_5626, 0x3f80_0000, 0x3eb4_a255],
    ),
    (
        0x004c_97e0,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_386d, 0x0000_0000],
    ),
    (
        0x004c_97f0,
        [0x3f80_0000, 0x3efc_ccab, 0x3f80_0000, 0x3efb_ccd1],
    ),
    (
        0x004c_9800,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004c_9810,
        [0x3f80_0000, 0x3f4c_cccd, 0x3f80_0000, 0x3f4c_cccd],
    ),
    (
        0x004c_9820,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9830,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9840,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004c_9850,
        [0x3f80_0000, 0x3ea7_995f, 0x3f80_0000, 0x3eb5_3309],
    ),
    (
        0x004c_9860,
        [0x3f80_0000, 0x3f80_0000, 0x3d79_db23, 0x3d1f_be77],
    ),
    (
        0x004c_9870,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_ccab, 0x0000_0000],
    ),
    (
        0x004c_9880,
        [0x3f80_0000, 0x3f75_7ffa, 0x3f1d_47f1, 0x0000_0000],
    ),
    (
        0x004c_9890,
        [0x3f80_0000, 0x3f6d_b329, 0x3eae_1262, 0x0000_0000],
    ),
    (
        0x004c_98a0,
        [0x3f80_0000, 0x3f5f_b2ff, 0x3e7f_4cf5, 0x3c8f_ffbd],
    ),
    (
        0x004c_98b0,
        [0x3f80_0000, 0x3f48_ccbc, 0x3d7b_3312, 0x3d21_9978],
    ),
    (
        0x004c_98c0,
        [0x3f80_0000, 0x0000_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004c_98d0,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
];

/// The 17 static menu constructors in construction order: (constructor, menu object).
const MENU_CTORS: [(u32, u32); 17] = [
    (RENDER_TOGGLES_MENU_CTOR, RENDER_TOGGLES_MENU),
    (VISUAL_EFFECTS_TEST_MENU_CTOR, VISUAL_EFFECTS_TEST_MENU),
    (LIGHT_GLOW_MENU_CTOR, LIGHT_GLOW_MENU),
    (PLANTS_MENU_CTOR, PLANTS_MENU),
    (DEPTH_FOG_MENU_CTOR, DEPTH_FOG_MENU),
    (HEIGHT_FOG_MENU_CTOR, HEIGHT_FOG_MENU),
    (DETAIL_SYSTEM_MENU_CTOR, DETAIL_SYSTEM_MENU),
    (SCREEN_TINT_MENU_CTOR, SCREEN_TINT_MENU),
    (SHADOW_MENU_CTOR, SHADOW_MENU),
    (SNOW_SURFACE_MENU_CTOR, SNOW_SURFACE_MENU),
    (BOARD_TRAIL_MENU_CTOR, BOARD_TRAIL_MENU),
    (FLAGS_MENU_CTOR, FLAGS_MENU),
    (POWER_UP_FX_TOGGLES_MENU_CTOR, POWER_UP_FX_TOGGLES_MENU),
    (SNOWFALL_TOGGLES_MENU_CTOR, SNOWFALL_TOGGLES_MENU),
    (SPLASH_TOGGLES_MENU_CTOR, SPLASH_TOGGLES_MENU),
    (TUBE_MENU_CTOR, TUBE_MENU),
    (PATH_ARROW_MENU_CTOR, PATH_ARROW_MENU),
];

/// The flags the destructor chain passes in `a1` (`2`: no delete).
const DTOR_FLAGS: u64 = 2;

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

/// The inlined menu destructor: call the item destructor on each item address (`base + offset`)
/// in order, then the base `cMenu` destructor on `base`, all with flags 2. Returns the last
/// callee's `v0`.
fn dtor_menu(c: &mut Cpu, base: u32, items: &[u32]) -> R<u64> {
    for &off in items {
        call_full(
            c,
            MENU_ITEM_DTOR,
            [sx(base.wrapping_add(off)), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
    }
    call_full(c, MENU_BASE_DTOR, [sx(base), DTOR_FLAGS, 0, 0, 0, 0, 0, 0])
}

/// The initialiser's straight-line data setup: the 56 colour vectors, the two zeroed globals and
/// the 14 slot words.
fn init_static_data(c: &mut Cpu) {
    for &(addr, words) in COLOUR_VECTORS.iter() {
        for (i, w) in words.iter().enumerate() {
            c.sw(addr.wrapping_add(4 * i as u32), *w as u64);
        }
    }
    c.sw(D_004A4FEC, 0);
    c.sw(D_004A4FE8, 0);
    for (n, &addr) in SLOTS.iter().enumerate() {
        let n = n as u32;
        c.sw(addr, ((n << 8) | n) as u64);
    }
}

// --- VisualEffectsMenus_StaticInitDestroy. ----------------------------------------------------

/// `void VisualEffectsMenus_StaticInitDestroy(int init, uint prio)` (0x0024e8d8): the static
/// initialiser/destructor of `visualeffectsmenu.cpp`. Does nothing unless `prio == 0xffff`
/// (whole 64-bit compare; leaves `0xffff` in `v0`). With `init != 0` (whole 64-bit compare) it
/// writes the colour/slot tables and constructs the 17 menus in order; with `init == 0` it
/// destroys them in reverse order with flags 2, inlining seven menu destructors into item/base
/// destructor calls. Returns the last callee's `v0`.
pub fn visual_effects_menus_static_init_destroy(
    c: &mut Cpu,
    init_full: u64,
    prio_full: u64,
) -> R<u64> {
    if prio_full != DEFAULT_INIT_PRIORITY {
        return Ok(DEFAULT_INIT_PRIORITY);
    }
    if init_full != 0 {
        init_static_data(c);
        c.f[12] = 0x3f4c_cccd;
        c.f[13] = 0x3ea4_b685;
        let mut v = 0;
        for &(ctor, menu) in MENU_CTORS.iter() {
            v = call_full(c, ctor, [sx(menu), 0, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(v)
    } else {
        call_full(
            c,
            PATH_ARROW_MENU_DTOR,
            [sx(PATH_ARROW_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        dtor_menu(c, TUBE_MENU, &TUBE_DTOR_ITEMS)?;
        call_full(
            c,
            SPLASH_TOGGLES_MENU_DTOR,
            [sx(SPLASH_TOGGLES_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            SNOWFALL_TOGGLES_MENU_DTOR,
            [sx(SNOWFALL_TOGGLES_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            POWER_UP_FX_TOGGLES_MENU_DTOR,
            [sx(POWER_UP_FX_TOGGLES_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        dtor_menu(c, FLAGS_MENU, &FLAGS_DTOR_ITEMS)?;
        call_full(
            c,
            BOARD_TRAIL_MENU_DTOR,
            [sx(BOARD_TRAIL_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        dtor_menu(c, SNOW_SURFACE_MENU, &SNOW_SURFACE_DTOR_ITEMS)?;
        dtor_menu(c, SHADOW_MENU, &SHADOW_DTOR_ITEMS)?;
        call_full(
            c,
            SCREEN_TINT_MENU_DTOR,
            [sx(SCREEN_TINT_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        dtor_menu(c, DETAIL_SYSTEM_MENU, &DETAIL_SYSTEM_DTOR_ITEMS)?;
        dtor_menu(c, HEIGHT_FOG_MENU, &HEIGHT_FOG_DTOR_ITEMS)?;
        call_full(
            c,
            DEPTH_FOG_MENU_DTOR,
            [sx(DEPTH_FOG_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        dtor_menu(c, PLANTS_MENU, &PLANTS_DTOR_ITEMS)?;
        call_full(
            c,
            LIGHT_GLOW_MENU_DTOR,
            [sx(LIGHT_GLOW_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            VISUAL_EFFECTS_TEST_MENU_DTOR,
            [sx(VISUAL_EFFECTS_TEST_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        let v = call_full(
            c,
            RENDER_TOGGLES_MENU_DTOR,
            [sx(RENDER_TOGGLES_MENU), DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(v)
    }
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_visual_effects_menus_static_init_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let init = arg64(c, 0);
    let prio = arg64(c, 1);
    if let Ok(v) = visual_effects_menus_static_init_destroy(c, init, prio) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0024_e8d8,
    a_visual_effects_menus_static_init_destroy,
    "VisualEffectsMenus_StaticInitDestroy",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, elf_image};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_5`).
    const GATE: u32 = DATA + 0x3350;
    const MAGIC: u32 = 0x5e24_0006;

    /// Private fixture range: DATA + 0x84_0000 .. DATA + 0x88_0000.
    const FIX: u32 = DATA + 0x84_0000;
    const CALLS: u32 = FIX;
    const UNWIND_AT: u32 = FIX + 4;
    const RESULT: u32 = FIX + 0x100;
    const ENTRY: u32 = 0x0024_e8d8;

    fn answer(c: &mut Cpu) {
        let n = c.bus.read32(CALLS).wrapping_add(1);
        c.bus.write32(CALLS, n);
        c.g[V0][0] = sx(0x1234_0000u32.wrapping_add(n));
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    macro_rules! gated_fake {
        ($fake:ident, $gen:path) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), $gen);
                }
                answer(c);
            }
        };
    }

    // The 17 constructors and the 10 out-of-line destructors (s06), and the menu item/base
    // destructors (s09).
    gated_fake!(
        fake_render_toggles_menu_ctor,
        ssx3_ee::s06::f_00247e60__generated
    );
    gated_fake!(
        fake_visual_effects_test_menu_ctor,
        ssx3_ee::s06::f_00248970__generated
    );
    gated_fake!(
        fake_light_glow_menu_ctor,
        ssx3_ee::s06::f_00249148__generated
    );
    gated_fake!(fake_plants_menu_ctor, ssx3_ee::s06::f_00248dc8__generated);
    gated_fake!(
        fake_depth_fog_menu_ctor,
        ssx3_ee::s06::f_002498a0__generated
    );
    gated_fake!(
        fake_height_fog_menu_ctor,
        ssx3_ee::s06::f_00249b28__generated
    );
    gated_fake!(
        fake_detail_system_menu_ctor,
        ssx3_ee::s06::f_00249c68__generated
    );
    gated_fake!(
        fake_screen_tint_menu_ctor,
        ssx3_ee::s06::f_0024a228__generated
    );
    gated_fake!(fake_shadow_menu_ctor, ssx3_ee::s06::f_0024abb8__generated);
    gated_fake!(
        fake_snow_surface_menu_ctor,
        ssx3_ee::s06::f_0024ae90__generated
    );
    gated_fake!(
        fake_board_trail_menu_ctor,
        ssx3_ee::s06::f_0024b0e8__generated
    );
    gated_fake!(fake_flags_menu_ctor, ssx3_ee::s06::f_0024b6d0__generated);
    gated_fake!(
        fake_power_up_fx_toggles_menu_ctor,
        ssx3_ee::s06::f_0024b7d0__generated
    );
    gated_fake!(
        fake_snowfall_toggles_menu_ctor,
        ssx3_ee::s06::f_0024bbe8__generated
    );
    gated_fake!(
        fake_splash_toggles_menu_ctor,
        ssx3_ee::s06::f_0024bf60__generated
    );
    gated_fake!(fake_tube_menu_ctor, ssx3_ee::s06::f_0024cca0__generated);
    gated_fake!(
        fake_path_arrow_menu_ctor,
        ssx3_ee::s06::f_0024ceb0__generated
    );
    gated_fake!(
        fake_path_arrow_menu_dtor,
        ssx3_ee::s06::f_0024e7c8__generated
    );
    gated_fake!(
        fake_splash_toggles_menu_dtor,
        ssx3_ee::s06::f_0024e388__generated
    );
    gated_fake!(
        fake_snowfall_toggles_menu_dtor,
        ssx3_ee::s06::f_0024e200__generated
    );
    gated_fake!(
        fake_power_up_fx_toggles_menu_dtor,
        ssx3_ee::s06::f_0024e0f8__generated
    );
    gated_fake!(
        fake_board_trail_menu_dtor,
        ssx3_ee::s06::f_0024dfa0__generated
    );
    gated_fake!(
        fake_screen_tint_menu_dtor,
        ssx3_ee::s06::f_0024dd70__generated
    );
    gated_fake!(
        fake_depth_fog_menu_dtor,
        ssx3_ee::s06::f_0024dc68__generated
    );
    gated_fake!(
        fake_light_glow_menu_dtor,
        ssx3_ee::s06::f_0024dab8__generated
    );
    gated_fake!(
        fake_visual_effects_test_menu_dtor,
        ssx3_ee::s06::f_0024d998__generated
    );
    gated_fake!(
        fake_render_toggles_menu_dtor,
        ssx3_ee::s06::f_0024d710__generated
    );
    gated_fake!(fake_menu_item_dtor, ssx3_ee::s09::f_002ca280__generated);
    gated_fake!(fake_menu_base_dtor, ssx3_ee::s09::f_002caa80__generated);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00247E60),
                fake_render_toggles_menu_ctor,
                prev_cell(fake_render_toggles_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00248970),
                fake_visual_effects_test_menu_ctor,
                prev_cell(fake_visual_effects_test_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00249148),
                fake_light_glow_menu_ctor,
                prev_cell(fake_light_glow_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00248DC8),
                fake_plants_menu_ctor,
                prev_cell(fake_plants_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002498A0),
                fake_depth_fog_menu_ctor,
                prev_cell(fake_depth_fog_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00249B28),
                fake_height_fog_menu_ctor,
                prev_cell(fake_height_fog_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00249C68),
                fake_detail_system_menu_ctor,
                prev_cell(fake_detail_system_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024A228),
                fake_screen_tint_menu_ctor,
                prev_cell(fake_screen_tint_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024ABB8),
                fake_shadow_menu_ctor,
                prev_cell(fake_shadow_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024AE90),
                fake_snow_surface_menu_ctor,
                prev_cell(fake_snow_surface_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024B0E8),
                fake_board_trail_menu_ctor,
                prev_cell(fake_board_trail_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024B6D0),
                fake_flags_menu_ctor,
                prev_cell(fake_flags_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024B7D0),
                fake_power_up_fx_toggles_menu_ctor,
                prev_cell(fake_power_up_fx_toggles_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024BBE8),
                fake_snowfall_toggles_menu_ctor,
                prev_cell(fake_snowfall_toggles_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024BF60),
                fake_splash_toggles_menu_ctor,
                prev_cell(fake_splash_toggles_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024CCA0),
                fake_tube_menu_ctor,
                prev_cell(fake_tube_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024CEB0),
                fake_path_arrow_menu_ctor,
                prev_cell(fake_path_arrow_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024E7C8),
                fake_path_arrow_menu_dtor,
                prev_cell(fake_path_arrow_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024E388),
                fake_splash_toggles_menu_dtor,
                prev_cell(fake_splash_toggles_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024E200),
                fake_snowfall_toggles_menu_dtor,
                prev_cell(fake_snowfall_toggles_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024E0F8),
                fake_power_up_fx_toggles_menu_dtor,
                prev_cell(fake_power_up_fx_toggles_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024DFA0),
                fake_board_trail_menu_dtor,
                prev_cell(fake_board_trail_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024DD70),
                fake_screen_tint_menu_dtor,
                prev_cell(fake_screen_tint_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024DC68),
                fake_depth_fog_menu_dtor,
                prev_cell(fake_depth_fog_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024DAB8),
                fake_light_glow_menu_dtor,
                prev_cell(fake_light_glow_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024D998),
                fake_visual_effects_test_menu_dtor,
                prev_cell(fake_visual_effects_test_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0024D710),
                fake_render_toggles_menu_dtor,
                prev_cell(fake_render_toggles_menu_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CA280),
                fake_menu_item_dtor,
                prev_cell(fake_menu_item_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA80),
                fake_menu_base_dtor,
                prev_cell(fake_menu_base_dtor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// The seed picks the path and the call index at which a fake callee unwinds (`0` = none):
    /// classes 0/1 return early on a wrong priority (low word 0, high word nonzero); class 2
    /// initialises with no unwind; class 3 initialises and unwinds after 9 ctor calls; class 4
    /// has only the high word of `init` set (still initialises) and unwinds after the 17th call;
    /// class 5 destroys with no unwind; class 6 destroys and unwinds inside the inlined
    /// SnowSurface item destructors (call 20); class 7 destroys and unwinds at the last call (80).
    fn setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        elf_image(c);
        crate::difftest::colour_pool(c, 0x0049_e11c, |k| COLOUR_VECTORS[k / 4].1[k % 4]);
        c.pc = ENTRY;
        c.bus.write32(CALLS, 0);
        c.bus.write32(UNWIND_AT, 0);
        c.bus.write64(RESULT, 0);
        let (init, prio) = match seed % 8 {
            0 => (1u64, 0u64),
            1 => (1u64, 0x0000_0001_0000_ffffu64),
            2 => (1u64, 0xffffu64),
            3 => {
                c.bus.write32(UNWIND_AT, 9);
                (1u64, 0xffffu64)
            }
            4 => {
                c.bus.write32(UNWIND_AT, 17);
                (0x0000_0001_0000_0000u64, 0xffffu64)
            }
            5 => (0u64, 0xffffu64),
            6 => {
                c.bus.write32(UNWIND_AT, 20);
                (0u64, 0xffffu64)
            }
            _ => {
                c.bus.write32(UNWIND_AT, 80);
                (0u64, 0xffffu64)
            }
        };
        c.g[A0][0] = init;
        c.g[A1][0] = prio;
        arm(c);
    }

    fn old_visual_effects_menus_static_init_destroy(c: &mut Cpu) {
        ssx3_ee::s06::f_0024e8d8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_visual_effects_menus_static_init_destroy(c: &mut Cpu) {
        a_visual_effects_menus_static_init_destroy(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Branches: `prio != 0xffff` early return (low word 0 and high-word-only differ, whole
    // 64-bit compare); `prio == 0xffff` with `init != 0` (including high-word-only nonzero) —
    // all 56 colour vectors, the two zeroed globals, the 14 slot words and all 17 constructor
    // calls; `prio == 0xffff` with `init == 0` — all 80 destructor calls (17 out-of-line
    // destructors plus the seven inlined item/base blocks). Unwind returns are reached after
    // the 9th initialiser call, the 17th (last) initialiser call, the 20th destructor call
    // (SnowSurface item) and the 80th (last) destructor call. The fakes journal nothing; the
    // receiver, destructor flags, RAM (including the colour/slot globals and RESULT) are
    // compared. The old body reads its float bit patterns from `.sdata` through `elf_image`.
    #[test]
    fn visual_effects_menus_static_init_destroy_boundary() {
        fakes::boundary_mapped(
            old_visual_effects_menus_static_init_destroy,
            new_visual_effects_menus_static_init_destroy,
            64,
            &setup,
            // Constructors take the receiver, destructors also take flags.
            |_, call| {
                let flags = if MENU_CTORS
                    .iter()
                    .any(|&(target, _)| target == call[0] as u32)
                {
                    0
                } else {
                    call[2]
                };
                fakes::Map::As([call[0], call[1], flags, 0, 0, 0, 0])
            },
            &[],
        );
    }
}
