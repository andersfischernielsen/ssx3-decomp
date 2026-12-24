//! `debugmenu_11` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-debugmenu-11`): five visual-effects debug menu destructors and seventeen
//! menu focus-forwarding wrappers from `src/main/debugmenu.cpp`.
//!
//! The menu objects stay at their guest addresses and layouts, reached through the named field
//! offsets below. Destructors destroy each embedded `cMenuItem` row with flags 2 and then the
//! base `cMenu` page with the caller's whole `this` and `flags` words. The four expanded ARGB
//! colour rows in `cSplashTogglesMenu` destroy their five channel rows, then their `ExpandMenu`
//! base (a `cMenu` destructor with flags 2), then the expand item itself. All calls into the
//! still register-level item/page destructors and the two focus methods go by address through
//! `call_full`/`call_ptr` with whole 64-bit argument lanes.
//!
//! The focus wrappers forward their incoming `self` (and, for `OnActivate`, the whole incoming
//! `menuSys` in `a1`; `MenuSysPage_OnActivate` stores it at `self + 0x124`) and pass the callee's
//! whole 64-bit `v0` through unchanged. `OnDeactivate`'s target ignores its incoming `a1`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, the guest stack frames and saved
//! registers, stale argument lanes for callees that ignore them, and register leftovers other
//! than the live `v0` (the void destructors and wrappers leave the last callee's `v0` intact).
//! Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MenuSysItem_dtor(item, flags)` (`cMenuItem::~cMenuItem`, 0x2ca280).
const MENU_SYS_ITEM_DTOR: u32 = 0x002c_a280;
/// `MenuSysPage_dtor(page, flags)` (`cMenu::~cMenu`, 0x2caa80).
const MENU_SYS_PAGE_DTOR: u32 = 0x002c_aa80;
/// `MenuSysPage_OnActivate(self, menuSys)` (0x2cbf60).
const MENU_SYS_PAGE_ON_ACTIVATE: u32 = 0x002c_bf60;
/// `MenuSysPage_OnDeactivate(self)` (0x2cbfd0).
const MENU_SYS_PAGE_ON_DEACTIVATE: u32 = 0x002c_bfd0;
/// The member destructors' flags: destroy in place, do not delete.
const ITEM_DTOR_FLAGS: u64 = 2;

// --- cScreenTintMenu field offsets. ------------------------------------------------------------

const TINT_GAMMA_FILL_B_ITEM: u32 = 0x928; // GammaFillBItem
const TINT_GAMMA_FILL_G_ITEM: u32 = 0x8f4; // GammaFillGItem
const TINT_GAMMA_FILL_R_ITEM: u32 = 0x8c0; // GammaFillRItem
const TINT_GAMMA_COLOUR_B_ITEM: u32 = 0x88c; // GammaColourBItem
const TINT_GAMMA_COLOUR_G_ITEM: u32 = 0x858; // GammaColourGItem
const TINT_GAMMA_COLOUR_R_ITEM: u32 = 0x824; // GammaColourRItem
const TINT_GAMMA_POWER_ITEM: u32 = 0x7f0; // GammaPowerItem
const TINT_GAMMA_ENABLE_ITEM: u32 = 0x7c0; // GammaEnableItem
const TINT_LIGHTNING_COLOUR_3_B_ITEM: u32 = 0x78c; // LightningColour3BItem
const TINT_LIGHTNING_COLOUR_3_G_ITEM: u32 = 0x758; // LightningColour3GItem
const TINT_LIGHTNING_COLOUR_3_R_ITEM: u32 = 0x724; // LightningColour3RItem
const TINT_LIGHTNING_COLOUR_2_B_ITEM: u32 = 0x6f0; // LightningColour2BItem
const TINT_LIGHTNING_COLOUR_2_G_ITEM: u32 = 0x6bc; // LightningColour2GItem
const TINT_LIGHTNING_COLOUR_2_R_ITEM: u32 = 0x688; // LightningColour2RItem
const TINT_LIGHTNING_COLOUR_B_ITEM: u32 = 0x654; // LightningColourBItem
const TINT_LIGHTNING_COLOUR_G_ITEM: u32 = 0x620; // LightningColourGItem
const TINT_LIGHTNING_COLOUR_R_ITEM: u32 = 0x5ec; // LightningColourRItem
const TINT_LIGHTNING_SCALE_3_ITEM: u32 = 0x5b8; // LightningScale3Item
const TINT_LIGHTNING_SCALE_2_ITEM: u32 = 0x584; // LightningScale2Item
const TINT_LIGHTNING_SCALE_ITEM: u32 = 0x550; // LightningScaleItem
const TINT_LIGHTNING_FADE_IN_3_ITEM: u32 = 0x520; // LightningFadeIn3Item
const TINT_LIGHTNING_FADE_IN_2_ITEM: u32 = 0x4f0; // LightningFadeIn2Item
const TINT_LIGHTNING_FADE_OUT_ITEM: u32 = 0x4c0; // LightningFadeOutItem
const TINT_LIGHTNING_FADE_IN_ITEM: u32 = 0x490; // LightningFadeInItem
const TINT_LIGHTNING_CHANCE_ITEM: u32 = 0x45c; // LightningChanceItem
const TINT_FRAME_ID_ITEM: u32 = 0x42c; // FrameIdItem
const TINT_LIGHTNING_ENABLE_ITEM: u32 = 0x3fc; // LightningEnableItem
const TINT_XN_LERP_ITEM: u32 = 0x3c8; // XNLerpItem
const TINT_XN_COLOUR_B_ITEM: u32 = 0x394; // XNColourBItem
const TINT_XN_COLOUR_G_ITEM: u32 = 0x360; // XNColourGItem
const TINT_XN_COLOUR_R_ITEM: u32 = 0x32c; // XNColourRItem
const TINT_FILL_B_ITEM: u32 = 0x2f8; // FillBItem
const TINT_FILL_G_ITEM: u32 = 0x2c4; // FillGItem
const TINT_FILL_R_ITEM: u32 = 0x290; // FillRItem
const TINT_COLOUR_B_ITEM: u32 = 0x25c; // ColourBItem
const TINT_COLOUR_G_ITEM: u32 = 0x228; // ColourGItem
const TINT_COLOUR_R_ITEM: u32 = 0x1f4; // ColourRItem
const TINT_DISPLAY_VALUES_ITEM: u32 = 0x1c4; // DisplayValuesItem
const TINT_OVERRIDE_WP_ITEM: u32 = 0x194; // OverrideWPItem
const TINT_ENABLE_ITEM: u32 = 0x164; // EnableItem
const TINT_SPACE_ITEM: u32 = 0x14c; // SpaceItem
const TINT_TITLE_ITEM: u32 = 0x130; // TitleItem

const TINT_DTOR_ITEMS: [u32; 42] = [
    TINT_GAMMA_FILL_B_ITEM,
    TINT_GAMMA_FILL_G_ITEM,
    TINT_GAMMA_FILL_R_ITEM,
    TINT_GAMMA_COLOUR_B_ITEM,
    TINT_GAMMA_COLOUR_G_ITEM,
    TINT_GAMMA_COLOUR_R_ITEM,
    TINT_GAMMA_POWER_ITEM,
    TINT_GAMMA_ENABLE_ITEM,
    TINT_LIGHTNING_COLOUR_3_B_ITEM,
    TINT_LIGHTNING_COLOUR_3_G_ITEM,
    TINT_LIGHTNING_COLOUR_3_R_ITEM,
    TINT_LIGHTNING_COLOUR_2_B_ITEM,
    TINT_LIGHTNING_COLOUR_2_G_ITEM,
    TINT_LIGHTNING_COLOUR_2_R_ITEM,
    TINT_LIGHTNING_COLOUR_B_ITEM,
    TINT_LIGHTNING_COLOUR_G_ITEM,
    TINT_LIGHTNING_COLOUR_R_ITEM,
    TINT_LIGHTNING_SCALE_3_ITEM,
    TINT_LIGHTNING_SCALE_2_ITEM,
    TINT_LIGHTNING_SCALE_ITEM,
    TINT_LIGHTNING_FADE_IN_3_ITEM,
    TINT_LIGHTNING_FADE_IN_2_ITEM,
    TINT_LIGHTNING_FADE_OUT_ITEM,
    TINT_LIGHTNING_FADE_IN_ITEM,
    TINT_LIGHTNING_CHANCE_ITEM,
    TINT_FRAME_ID_ITEM,
    TINT_LIGHTNING_ENABLE_ITEM,
    TINT_XN_LERP_ITEM,
    TINT_XN_COLOUR_B_ITEM,
    TINT_XN_COLOUR_G_ITEM,
    TINT_XN_COLOUR_R_ITEM,
    TINT_FILL_B_ITEM,
    TINT_FILL_G_ITEM,
    TINT_FILL_R_ITEM,
    TINT_COLOUR_B_ITEM,
    TINT_COLOUR_G_ITEM,
    TINT_COLOUR_R_ITEM,
    TINT_DISPLAY_VALUES_ITEM,
    TINT_OVERRIDE_WP_ITEM,
    TINT_ENABLE_ITEM,
    TINT_SPACE_ITEM,
    TINT_TITLE_ITEM,
];

// --- cBoardTrailMenu field offsets. ------------------------------------------------------------

const TRAIL_USE_SLICE_CAPS_ITEM: u32 = 0x59c; // UseSliceCapsItem
const TRAIL_DRAW_FIXUP_LAYER_ITEM: u32 = 0x56c; // DrawFixupLayerItem
const TRAIL_NUM_FADE_SEGMENTS_ITEM: u32 = 0x53c; // NumFadeSegmentsItem
const TRAIL_BASE_NORMAL_OFFSET_ITEM: u32 = 0x508; // BaseNormalOffsetItem
const TRAIL_INNER_NORMAL_OFFSET_ITEM: u32 = 0x4d4; // InnerNormalOffsetItem
const TRAIL_OUTER_NORMAL_OFFSET_ITEM: u32 = 0x4a0; // OuterNormalOffsetItem
const TRAIL_OUTER_U_ITEM: u32 = 0x46c; // OuterUItem
const TRAIL_INNER_U_ITEM: u32 = 0x438; // InnerUItem
const TRAIL_BASE_U_ITEM: u32 = 0x404; // BaseUItem
const TRAIL_INNER_POSITION_JITTER_ITEM: u32 = 0x3d0; // InnerPositionJitterItem
const TRAIL_TOP_BIAS_CLEAR_ITEM: u32 = 0x39c; // TopBiasClearItem
const TRAIL_TOP_BIAS_BEHIND_ITEM: u32 = 0x368; // TopBiasBehindItem
const TRAIL_TOP_BIAS_FRONT_ITEM: u32 = 0x334; // TopBiasFrontItem
const TRAIL_DEEP_POWDER_DEPTH_SCALE_ITEM: u32 = 0x300; // DeepPowderDepthScaleItem
const TRAIL_POWDER_DEPTH_SCALE_ITEM: u32 = 0x2cc; // PowderDepthScaleItem
const TRAIL_LOOSE_DEPTH_SCALE_ITEM: u32 = 0x298; // LooseDepthScaleItem
const TRAIL_PACKED_DEPTH_SCALE_ITEM: u32 = 0x264; // PackedDepthScaleItem
const TRAIL_DEPTH_2_HEIGHT_SCALE_ITEM: u32 = 0x230; // Depth2HeightScaleItem
const TRAIL_HEIGHT_SCALE_ITEM: u32 = 0x1fc; // HeightScaleItem
const TRAIL_OUTER_WIDTH_SCALE_ITEM: u32 = 0x1c8; // OuterWidthScaleItem
const TRAIL_INNER_WIDTH_SCALE_ITEM: u32 = 0x194; // InnerWidthScaleItem
const TRAIL_ENABLE_ITEM: u32 = 0x164; // EnableItem
const TRAIL_SPACE_ITEM: u32 = 0x14c; // SpaceItem
const TRAIL_TITLE_ITEM: u32 = 0x130; // TitleItem

const TRAIL_DTOR_ITEMS: [u32; 24] = [
    TRAIL_USE_SLICE_CAPS_ITEM,
    TRAIL_DRAW_FIXUP_LAYER_ITEM,
    TRAIL_NUM_FADE_SEGMENTS_ITEM,
    TRAIL_BASE_NORMAL_OFFSET_ITEM,
    TRAIL_INNER_NORMAL_OFFSET_ITEM,
    TRAIL_OUTER_NORMAL_OFFSET_ITEM,
    TRAIL_OUTER_U_ITEM,
    TRAIL_INNER_U_ITEM,
    TRAIL_BASE_U_ITEM,
    TRAIL_INNER_POSITION_JITTER_ITEM,
    TRAIL_TOP_BIAS_CLEAR_ITEM,
    TRAIL_TOP_BIAS_BEHIND_ITEM,
    TRAIL_TOP_BIAS_FRONT_ITEM,
    TRAIL_DEEP_POWDER_DEPTH_SCALE_ITEM,
    TRAIL_POWDER_DEPTH_SCALE_ITEM,
    TRAIL_LOOSE_DEPTH_SCALE_ITEM,
    TRAIL_PACKED_DEPTH_SCALE_ITEM,
    TRAIL_DEPTH_2_HEIGHT_SCALE_ITEM,
    TRAIL_HEIGHT_SCALE_ITEM,
    TRAIL_OUTER_WIDTH_SCALE_ITEM,
    TRAIL_INNER_WIDTH_SCALE_ITEM,
    TRAIL_ENABLE_ITEM,
    TRAIL_SPACE_ITEM,
    TRAIL_TITLE_ITEM,
];

// --- cPowerUpFXTogglesMenu field offsets. ------------------------------------------------------

const FX_TEST_ORANGE_RIBBON_ITEM: u32 = 0x418; // TestOrangeRibbonItem
const FX_TEST_RED_RIBBON_ITEM: u32 = 0x3e8; // TestRedRibbonItem
const FX_TEST_SPEED_BOOST_RIBBON_ITEM: u32 = 0x3b8; // TestSpeedBoostRibbonItem
const FX_SUPER_UBER_STATE_TEST_ITEM: u32 = 0x388; // SuperUberStateTestItem
const FX_UBER_STATE_TEST_ITEM: u32 = 0x358; // UberStateTestItem
const FX_ENABLE_SPEED_BOOST_FX_ITEM: u32 = 0x328; // EnableSpeedBoostFXItem
const FX_TEST_TRICK_BOOST_ITEM: u32 = 0x2f8; // TestTrickBoostItem
const FX_MIN_SPEED_BOOST_TIME_BEFORE_BLUR_ITEM: u32 = 0x2c8; // MinSpeedBoostTimeBeforeBlurItem
const FX_SPEED_BOOST_MAX_SPEED_ITEM: u32 = 0x294; // SpeedBoostMaxSpeedItem
const FX_SPEED_BOOST_MIN_SPEED_ITEM: u32 = 0x260; // SpeedBoostMinSpeedItem
const FX_SPEED_BOOST_SCREEN_BLUR_DECREASE_RATE_ITEM: u32 = 0x22c; // SpeedBoostScreenBlurDecreaseRateItem
const FX_SPEED_BOOST_SCREEN_BLUR_INCREASE_RATE_ITEM: u32 = 0x1f8; // SpeedBoostScreenBlurIncreaseRateItem
const FX_SPEED_BOOST_SCREEN_BLUR_MAX_PERCENT_ITEM: u32 = 0x1c4; // SpeedBoostScreenBlurMaxPercentItem
const FX_ENABLE_SPEED_BOOST_SCREEN_BLUR_ITEM: u32 = 0x194; // EnableSpeedBoostScreenBlurItem
const FX_ENABLE_SPEED_BOOST_STREAMERS_ITEM: u32 = 0x164; // EnableSpeedBoostStreamersItem
const FX_SPACE_ITEM: u32 = 0x14c; // SpaceItem
const FX_TITLE_ITEM: u32 = 0x130; // TitleItem

const FX_DTOR_ITEMS: [u32; 17] = [
    FX_TEST_ORANGE_RIBBON_ITEM,
    FX_TEST_RED_RIBBON_ITEM,
    FX_TEST_SPEED_BOOST_RIBBON_ITEM,
    FX_SUPER_UBER_STATE_TEST_ITEM,
    FX_UBER_STATE_TEST_ITEM,
    FX_ENABLE_SPEED_BOOST_FX_ITEM,
    FX_TEST_TRICK_BOOST_ITEM,
    FX_MIN_SPEED_BOOST_TIME_BEFORE_BLUR_ITEM,
    FX_SPEED_BOOST_MAX_SPEED_ITEM,
    FX_SPEED_BOOST_MIN_SPEED_ITEM,
    FX_SPEED_BOOST_SCREEN_BLUR_DECREASE_RATE_ITEM,
    FX_SPEED_BOOST_SCREEN_BLUR_INCREASE_RATE_ITEM,
    FX_SPEED_BOOST_SCREEN_BLUR_MAX_PERCENT_ITEM,
    FX_ENABLE_SPEED_BOOST_SCREEN_BLUR_ITEM,
    FX_ENABLE_SPEED_BOOST_STREAMERS_ITEM,
    FX_SPACE_ITEM,
    FX_TITLE_ITEM,
];

// --- cSplashTogglesMenu field offsets. ---------------------------------------------------------

const SPLASH_CRYSTAL_TINT_MAX_TITLE_ITEM: u32 = 0x252c; // CrystalTintMaxItem.TitleItem
const SPLASH_CRYSTAL_TINT_MAX_BLUE: u32 = 0x2508; // CrystalTintMaxItem.Blue
const SPLASH_CRYSTAL_TINT_MAX_GREEN: u32 = 0x24e4; // CrystalTintMaxItem.Green
const SPLASH_CRYSTAL_TINT_MAX_RED: u32 = 0x24c0; // CrystalTintMaxItem.Red
const SPLASH_CRYSTAL_TINT_MAX_ALPHA: u32 = 0x249c; // CrystalTintMaxItem.Alpha
const SPLASH_CRYSTAL_TINT_MAX: u32 = 0x1eec; // CrystalTintMaxItem
const SPLASH_CRYSTAL_TINT_MAX_EXPAND_MENU: u32 = 0x1f04; // CrystalTintMaxItem.ExpandMenu
const SPLASH_CRYSTAL_TINT_MIN_TITLE_ITEM: u32 = 0x1ed0; // CrystalTintMinItem.TitleItem
const SPLASH_CRYSTAL_TINT_MIN_BLUE: u32 = 0x1eac; // CrystalTintMinItem.Blue
const SPLASH_CRYSTAL_TINT_MIN_GREEN: u32 = 0x1e88; // CrystalTintMinItem.Green
const SPLASH_CRYSTAL_TINT_MIN_RED: u32 = 0x1e64; // CrystalTintMinItem.Red
const SPLASH_CRYSTAL_TINT_MIN_ALPHA: u32 = 0x1e40; // CrystalTintMinItem.Alpha
const SPLASH_CRYSTAL_TINT_MIN: u32 = 0x1890; // CrystalTintMinItem
const SPLASH_CRYSTAL_TINT_MIN_EXPAND_MENU: u32 = 0x18a8; // CrystalTintMinItem.ExpandMenu
const SPLASH_CRYSTAL_MAX_ROTATION_CHANGE: u32 = 0x185c; // CrystalMaxRotationChangeItem
const SPLASH_CRYSTAL_MAX_VELOCITY: u32 = 0x1828; // CrystalMaxVelocityItem
const SPLASH_CRYSTAL_MAX_PUSH_OFF_SPEED: u32 = 0x17f4; // CrystalMaxPushOffSpeedItem
const SPLASH_CRYSTAL_MIN_PUSH_OFF_SPEED: u32 = 0x17c0; // CrystalMinPushOffSpeedItem
const SPLASH_CRYSTAL_MAX_SIZE_GROWTH: u32 = 0x178c; // CrystalMaxSizeGrowthItem
const SPLASH_CRYSTAL_MIN_SIZE_GROWTH: u32 = 0x1758; // CrystalMinSizeGrowthItem
const SPLASH_CRYSTAL_MAX_JIGGLE_TIME: u32 = 0x1724; // CrystalMaxJiggleTimeItem
const SPLASH_CRYSTAL_MIN_JIGGLE_TIME: u32 = 0x16f0; // CrystalMinJiggleTimeItem
const SPLASH_CRYSTAL_MAX_VELOCITY_JIGGLE_Y: u32 = 0x16bc; // CrystalMaxVelocityJiggleYItem
const SPLASH_CRYSTAL_MIN_VELOCITY_JIGGLE_Y: u32 = 0x1688; // CrystalMinVelocityJiggleYItem
const SPLASH_CRYSTAL_MAX_VELOCITY_JIGGLE_X: u32 = 0x1654; // CrystalMaxVelocityJiggleXItem
const SPLASH_CRYSTAL_MIN_VELOCITY_JIGGLE_X: u32 = 0x1620; // CrystalMinVelocityJiggleXItem
const SPLASH_CRYSTAL_MAX_WIDTH_HEIGHT_DIFFERENCE: u32 = 0x15ec; // CrystalMaxWidthHeightDifferenceItem
const SPLASH_CRYSTAL_MAX_SIZE: u32 = 0x15b8; // CrystalMaxSizeItem
const SPLASH_CRYSTAL_MIN_SIZE: u32 = 0x1584; // CrystalMinSizeItem
const SPLASH_CRYSTAL_MAX_LIFE_SPAN: u32 = 0x1550; // CrystalMaxLifeSpanItem
const SPLASH_CRYSTAL_MIN_LIFE_SPAN: u32 = 0x151c; // CrystalMinLifeSpanItem
const SPLASH_CRYSTAL_GROUP_SPACING_Y: u32 = 0x14e8; // CrystalGroupSpacingYItem
const SPLASH_CRYSTAL_GROUP_SPACING_X: u32 = 0x14b4; // CrystalGroupSpacingXItem
const SPLASH_DROP_TINT_MAX_TITLE_ITEM: u32 = 0x1498; // DropTintMaxItem.TitleItem
const SPLASH_DROP_TINT_MAX_BLUE: u32 = 0x1474; // DropTintMaxItem.Blue
const SPLASH_DROP_TINT_MAX_GREEN: u32 = 0x1450; // DropTintMaxItem.Green
const SPLASH_DROP_TINT_MAX_RED: u32 = 0x142c; // DropTintMaxItem.Red
const SPLASH_DROP_TINT_MAX_ALPHA: u32 = 0x1408; // DropTintMaxItem.Alpha
const SPLASH_DROP_TINT_MAX: u32 = 0xe58; // DropTintMaxItem
const SPLASH_DROP_TINT_MAX_EXPAND_MENU: u32 = 0xe70; // DropTintMaxItem.ExpandMenu
const SPLASH_DROP_TINT_MIN_TITLE_ITEM: u32 = 0xe3c; // DropTintMinItem.TitleItem
const SPLASH_DROP_TINT_MIN_BLUE: u32 = 0xe18; // DropTintMinItem.Blue
const SPLASH_DROP_TINT_MIN_GREEN: u32 = 0xdf4; // DropTintMinItem.Green
const SPLASH_DROP_TINT_MIN_RED: u32 = 0xdd0; // DropTintMinItem.Red
const SPLASH_DROP_TINT_MIN_ALPHA: u32 = 0xdac; // DropTintMinItem.Alpha
const SPLASH_DROP_TINT_MIN: u32 = 0x7fc; // DropTintMinItem
const SPLASH_DROP_TINT_MIN_EXPAND_MENU: u32 = 0x814; // DropTintMinItem.ExpandMenu
const SPLASH_DROP_MAX_ROTATION_CHANGE: u32 = 0x7c8; // DropMaxRotationChangeItem
const SPLASH_DROP_MAX_VELOCITY_USAGE: u32 = 0x794; // DropMaxVelocityUsageItem
const SPLASH_DROP_MIN_VELOCITY_USAGE: u32 = 0x760; // DropMinVelocityUsageItem
const SPLASH_DROP_MAX_VELOCITY: u32 = 0x72c; // DropMaxVelocityItem
const SPLASH_DROP_MAX_PUSH_OFF_SPEED: u32 = 0x6f8; // DropMaxPushOffSpeedItem
const SPLASH_DROP_MIN_PUSH_OFF_SPEED: u32 = 0x6c4; // DropMinPushOffSpeedItem
const SPLASH_DROP_MAX_SIZE_GROWTH: u32 = 0x690; // DropMaxSizeGrowthItem
const SPLASH_DROP_MIN_SIZE_GROWTH: u32 = 0x65c; // DropMinSizeGrowthItem
const SPLASH_DROP_MAX_VELOCITY_JIGGLE_Y: u32 = 0x628; // DropMaxVelocityJiggleYItem
const SPLASH_DROP_MIN_VELOCITY_JIGGLE_Y: u32 = 0x5f4; // DropMinVelocityJiggleYItem
const SPLASH_DROP_MAX_VELOCITY_JIGGLE_X: u32 = 0x5c0; // DropMaxVelocityJiggleXItem
const SPLASH_DROP_MIN_VELOCITY_JIGGLE_X: u32 = 0x58c; // DropMinVelocityJiggleXItem
const SPLASH_DROP_MAX_WIDTH_HEIGHT_DIFFERENCE: u32 = 0x558; // DropMaxWidthHeightDifferenceItem
const SPLASH_DROP_MAX_SIZE: u32 = 0x524; // DropMaxSizeItem
const SPLASH_DROP_MIN_SIZE: u32 = 0x4f0; // DropMinSizeItem
const SPLASH_DROP_MAX_LIFE_SPAN: u32 = 0x4bc; // DropMaxLifeSpanItem
const SPLASH_DROP_MIN_LIFE_SPAN: u32 = 0x488; // DropMinLifeSpanItem
const SPLASH_MIN_VELOCITY_FOR_PUSHOFF: u32 = 0x454; // MinVelocityForPushoffItem
const SPLASH_SNOWFALL_MULTIPLIER: u32 = 0x420; // SnowfallMultiplierItem
const SPLASH_LOWEST_SNOWFALL_AMOUNT: u32 = 0x3ec; // LowestSnowfallAmountItem
const SPLASH_IMPACT_MULTIPLIER: u32 = 0x3b8; // ImpactMultiplierItem
const SPLASH_MINIMUM_SNOWFALL_FOR_IMPACTS: u32 = 0x384; // MinimumSnowfallForImpactsItem
const SPLASH_LOWEST_IMPACT_ITENSITY: u32 = 0x350; // LowestImpactItensityItem
const SPLASH_FARTHEST_IMPACT_DISTANCE: u32 = 0x31c; // FarthestImpactDistanceItem
const SPLASH_MAX_SPAWN_PER_CRYSTAL: u32 = 0x2ec; // MaxSpawnPerCrystalItem
const SPLASH_ICE_CRYSTAL_MAX_GROUPING: u32 = 0x2bc; // IceCrystalMaxGroupingItem
const SPLASH_ICE_CRYSTAL_MIN_GROUPING: u32 = 0x28c; // IceCrystalMinGroupingItem
const SPLASH_PERCENTAGE_ICE_CRYSTAL_SPAWN_CHANCE: u32 = 0x258; // PercentageIceCrystalSpawnChanceItem
const SPLASH_PERCENTAGE_ICE_CRYSTAL: u32 = 0x224; // PercentageIceCrystalItem
const SPLASH_NUM_ICE_CRYSTALS: u32 = 0x1f4; // NumIceCrystalsItem
const SPLASH_NUM_DROPS: u32 = 0x1c4; // NumDropsItem
const SPLASH_RENDER: u32 = 0x194; // RenderItem
const SPLASH_ENABLE: u32 = 0x164; // EnableItem
const SPLASH_SPACE: u32 = 0x14c; // SpaceItem
const SPLASH_TITLE: u32 = 0x130; // TitleItem

/// One tear-down step of `cSplashTogglesMenu`: an item row, or an expanded ARGB row whose
/// `ExpandMenu` page is destroyed first and then the item itself.
#[derive(Clone, Copy)]
enum SplashStep {
    Item(u32),
    Expand { menu: u32, item: u32 },
}

const SPLASH_DTOR_STEPS: &[SplashStep] = &[
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MAX_TITLE_ITEM),
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MAX_BLUE),
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MAX_GREEN),
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MAX_RED),
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MAX_ALPHA),
    SplashStep::Expand {
        menu: SPLASH_CRYSTAL_TINT_MAX_EXPAND_MENU,
        item: SPLASH_CRYSTAL_TINT_MAX,
    },
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MIN_TITLE_ITEM),
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MIN_BLUE),
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MIN_GREEN),
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MIN_RED),
    SplashStep::Item(SPLASH_CRYSTAL_TINT_MIN_ALPHA),
    SplashStep::Expand {
        menu: SPLASH_CRYSTAL_TINT_MIN_EXPAND_MENU,
        item: SPLASH_CRYSTAL_TINT_MIN,
    },
    SplashStep::Item(SPLASH_CRYSTAL_MAX_ROTATION_CHANGE),
    SplashStep::Item(SPLASH_CRYSTAL_MAX_VELOCITY),
    SplashStep::Item(SPLASH_CRYSTAL_MAX_PUSH_OFF_SPEED),
    SplashStep::Item(SPLASH_CRYSTAL_MIN_PUSH_OFF_SPEED),
    SplashStep::Item(SPLASH_CRYSTAL_MAX_SIZE_GROWTH),
    SplashStep::Item(SPLASH_CRYSTAL_MIN_SIZE_GROWTH),
    SplashStep::Item(SPLASH_CRYSTAL_MAX_JIGGLE_TIME),
    SplashStep::Item(SPLASH_CRYSTAL_MIN_JIGGLE_TIME),
    SplashStep::Item(SPLASH_CRYSTAL_MAX_VELOCITY_JIGGLE_Y),
    SplashStep::Item(SPLASH_CRYSTAL_MIN_VELOCITY_JIGGLE_Y),
    SplashStep::Item(SPLASH_CRYSTAL_MAX_VELOCITY_JIGGLE_X),
    SplashStep::Item(SPLASH_CRYSTAL_MIN_VELOCITY_JIGGLE_X),
    SplashStep::Item(SPLASH_CRYSTAL_MAX_WIDTH_HEIGHT_DIFFERENCE),
    SplashStep::Item(SPLASH_CRYSTAL_MAX_SIZE),
    SplashStep::Item(SPLASH_CRYSTAL_MIN_SIZE),
    SplashStep::Item(SPLASH_CRYSTAL_MAX_LIFE_SPAN),
    SplashStep::Item(SPLASH_CRYSTAL_MIN_LIFE_SPAN),
    SplashStep::Item(SPLASH_CRYSTAL_GROUP_SPACING_Y),
    SplashStep::Item(SPLASH_CRYSTAL_GROUP_SPACING_X),
    SplashStep::Item(SPLASH_DROP_TINT_MAX_TITLE_ITEM),
    SplashStep::Item(SPLASH_DROP_TINT_MAX_BLUE),
    SplashStep::Item(SPLASH_DROP_TINT_MAX_GREEN),
    SplashStep::Item(SPLASH_DROP_TINT_MAX_RED),
    SplashStep::Item(SPLASH_DROP_TINT_MAX_ALPHA),
    SplashStep::Expand {
        menu: SPLASH_DROP_TINT_MAX_EXPAND_MENU,
        item: SPLASH_DROP_TINT_MAX,
    },
    SplashStep::Item(SPLASH_DROP_TINT_MIN_TITLE_ITEM),
    SplashStep::Item(SPLASH_DROP_TINT_MIN_BLUE),
    SplashStep::Item(SPLASH_DROP_TINT_MIN_GREEN),
    SplashStep::Item(SPLASH_DROP_TINT_MIN_RED),
    SplashStep::Item(SPLASH_DROP_TINT_MIN_ALPHA),
    SplashStep::Expand {
        menu: SPLASH_DROP_TINT_MIN_EXPAND_MENU,
        item: SPLASH_DROP_TINT_MIN,
    },
    SplashStep::Item(SPLASH_DROP_MAX_ROTATION_CHANGE),
    SplashStep::Item(SPLASH_DROP_MAX_VELOCITY_USAGE),
    SplashStep::Item(SPLASH_DROP_MIN_VELOCITY_USAGE),
    SplashStep::Item(SPLASH_DROP_MAX_VELOCITY),
    SplashStep::Item(SPLASH_DROP_MAX_PUSH_OFF_SPEED),
    SplashStep::Item(SPLASH_DROP_MIN_PUSH_OFF_SPEED),
    SplashStep::Item(SPLASH_DROP_MAX_SIZE_GROWTH),
    SplashStep::Item(SPLASH_DROP_MIN_SIZE_GROWTH),
    SplashStep::Item(SPLASH_DROP_MAX_VELOCITY_JIGGLE_Y),
    SplashStep::Item(SPLASH_DROP_MIN_VELOCITY_JIGGLE_Y),
    SplashStep::Item(SPLASH_DROP_MAX_VELOCITY_JIGGLE_X),
    SplashStep::Item(SPLASH_DROP_MIN_VELOCITY_JIGGLE_X),
    SplashStep::Item(SPLASH_DROP_MAX_WIDTH_HEIGHT_DIFFERENCE),
    SplashStep::Item(SPLASH_DROP_MAX_SIZE),
    SplashStep::Item(SPLASH_DROP_MIN_SIZE),
    SplashStep::Item(SPLASH_DROP_MAX_LIFE_SPAN),
    SplashStep::Item(SPLASH_DROP_MIN_LIFE_SPAN),
    SplashStep::Item(SPLASH_MIN_VELOCITY_FOR_PUSHOFF),
    SplashStep::Item(SPLASH_SNOWFALL_MULTIPLIER),
    SplashStep::Item(SPLASH_LOWEST_SNOWFALL_AMOUNT),
    SplashStep::Item(SPLASH_IMPACT_MULTIPLIER),
    SplashStep::Item(SPLASH_MINIMUM_SNOWFALL_FOR_IMPACTS),
    SplashStep::Item(SPLASH_LOWEST_IMPACT_ITENSITY),
    SplashStep::Item(SPLASH_FARTHEST_IMPACT_DISTANCE),
    SplashStep::Item(SPLASH_MAX_SPAWN_PER_CRYSTAL),
    SplashStep::Item(SPLASH_ICE_CRYSTAL_MAX_GROUPING),
    SplashStep::Item(SPLASH_ICE_CRYSTAL_MIN_GROUPING),
    SplashStep::Item(SPLASH_PERCENTAGE_ICE_CRYSTAL_SPAWN_CHANCE),
    SplashStep::Item(SPLASH_PERCENTAGE_ICE_CRYSTAL),
    SplashStep::Item(SPLASH_NUM_ICE_CRYSTALS),
    SplashStep::Item(SPLASH_NUM_DROPS),
    SplashStep::Item(SPLASH_RENDER),
    SplashStep::Item(SPLASH_ENABLE),
    SplashStep::Item(SPLASH_SPACE),
    SplashStep::Item(SPLASH_TITLE),
];

// --- cPathArrowMenu field offsets. -------------------------------------------------------------

const ARROW_MAX_TICK_ITEM: u32 = 0x458; // MaxTickItem
const ARROW_PATH_ID_ITEM: u32 = 0x428; // PathIdItem
const ARROW_DISTANCE_ITEM: u32 = 0x3f4; // DistanceItem
const ARROW_DRAW_SPEED_ITEM: u32 = 0x3c0; // DrawSpeedItem
const ARROW_MOVE_SPEED_ITEM: u32 = 0x38c; // MoveSpeedItem
const ARROW_A_ITEM: u32 = 0x35c; // AItem
const ARROW_B_ITEM: u32 = 0x32c; // BItem
const ARROW_G_ITEM: u32 = 0x2fc; // GItem
const ARROW_R_ITEM: u32 = 0x2cc; // RItem
const ARROW_SCALE_HEIGHT_ITEM: u32 = 0x298; // ScaleHeightItem
const ARROW_SCALE_REAR_LENGTH_ITEM: u32 = 0x264; // ScaleRearLengthItem
const ARROW_SCALE_FOWARD_LENGTH_ITEM: u32 = 0x230; // ScaleFowardLengthItem
const ARROW_SCALE_REAR_WIDTH_ITEM: u32 = 0x1fc; // ScaleRearWidthItem
const ARROW_SCALE_MIDDLE_WIDTH_ITEM: u32 = 0x1c8; // ScaleMiddleWidthItem
const ARROW_SCALE_FORWARD_WIDTH_ITEM: u32 = 0x194; // ScaleForwardWidthItem
const ARROW_ENABLE_ITEM: u32 = 0x164; // EnableItem
const ARROW_SPACE_ITEM: u32 = 0x14c; // SpaceItem
const ARROW_TITLE_ITEM: u32 = 0x130; // TitleItem

const ARROW_DTOR_ITEMS: [u32; 18] = [
    ARROW_MAX_TICK_ITEM,
    ARROW_PATH_ID_ITEM,
    ARROW_DISTANCE_ITEM,
    ARROW_DRAW_SPEED_ITEM,
    ARROW_MOVE_SPEED_ITEM,
    ARROW_A_ITEM,
    ARROW_B_ITEM,
    ARROW_G_ITEM,
    ARROW_R_ITEM,
    ARROW_SCALE_HEIGHT_ITEM,
    ARROW_SCALE_REAR_LENGTH_ITEM,
    ARROW_SCALE_FOWARD_LENGTH_ITEM,
    ARROW_SCALE_REAR_WIDTH_ITEM,
    ARROW_SCALE_MIDDLE_WIDTH_ITEM,
    ARROW_SCALE_FORWARD_WIDTH_ITEM,
    ARROW_ENABLE_ITEM,
    ARROW_SPACE_ITEM,
    ARROW_TITLE_ITEM,
];

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`), leaving the
/// callee's whole `v0` in place.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<()> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)
}

/// Destroy the embedded item at `this + offset`: the sign-extended 32-bit member pointer and
/// flags 2.
fn destroy_item(c: &mut Cpu, this: u32, offset: u32) -> R<()> {
    call_full(
        c,
        MENU_SYS_ITEM_DTOR,
        [
            sx(this.wrapping_add(offset)),
            ITEM_DTOR_FLAGS,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// Destroy each embedded item in the given destruction order.
fn destroy_items(c: &mut Cpu, this: u32, offsets: &[u32]) -> R<()> {
    for &offset in offsets {
        destroy_item(c, this, offset)?;
    }
    Ok(())
}

/// Destroy a base `cMenu` page: the whole 64-bit page pointer and flags.
fn destroy_page(c: &mut Cpu, page: u64, flags: u64) -> R<()> {
    call_full(c, MENU_SYS_PAGE_DTOR, [page, flags, 0, 0, 0, 0, 0, 0])
}

// --- Destructors. ------------------------------------------------------------------------------

/// `cScreenTintMenu::~cScreenTintMenu(this, flags)` (0x24dd70): destroy the 42 embedded rows in
/// reverse construction order with flags 2, then the base `cMenu` page with the whole `this` and
/// `flags`.
pub fn screen_tint_menu_dtor(c: &mut Cpu, self_full: u64, flags: u64) -> R<()> {
    destroy_items(c, self_full as u32, &TINT_DTOR_ITEMS)?;
    destroy_page(c, self_full, flags)
}

/// `cBoardTrailMenu::~cBoardTrailMenu(this, flags)` (0x24dfa0): destroy the 24 embedded rows with
/// flags 2, then the base page with the whole `this` and `flags`.
pub fn board_trail_menu_dtor(c: &mut Cpu, self_full: u64, flags: u64) -> R<()> {
    destroy_items(c, self_full as u32, &TRAIL_DTOR_ITEMS)?;
    destroy_page(c, self_full, flags)
}

/// `cPowerUpFXTogglesMenu::~cPowerUpFXTogglesMenu(this, flags)` (0x24e0f8): destroy the 17
/// embedded rows with flags 2, then the base page with the whole `this` and `flags`.
pub fn power_up_fx_toggles_menu_dtor(c: &mut Cpu, self_full: u64, flags: u64) -> R<()> {
    destroy_items(c, self_full as u32, &FX_DTOR_ITEMS)?;
    destroy_page(c, self_full, flags)
}

/// `cSplashTogglesMenu::~cSplashTogglesMenu(this, flags)` (0x24e388): destroy the embedded rows
/// in reverse construction order with flags 2, expanding each ARGB colour row into its five
/// channel rows, its `ExpandMenu` page and the row itself, then the base page with the whole
/// `this` and `flags`.
pub fn camera_splash_menu_dtor(c: &mut Cpu, self_full: u64, flags: u64) -> R<()> {
    let this = self_full as u32;
    for step in SPLASH_DTOR_STEPS {
        match *step {
            SplashStep::Item(offset) => destroy_item(c, this, offset)?,
            SplashStep::Expand { menu, item } => {
                destroy_page(c, sx(this.wrapping_add(menu)), ITEM_DTOR_FLAGS)?;
                destroy_item(c, this, item)?;
            }
        }
    }
    destroy_page(c, self_full, flags)
}

/// `cPathArrowMenu::~cPathArrowMenu(this, flags)` (0x24e7c8): destroy the 18 embedded rows with
/// flags 2, then the base page with the whole `this` and `flags`.
pub fn path_arrow_menu_dtor(c: &mut Cpu, self_full: u64, flags: u64) -> R<()> {
    destroy_items(c, self_full as u32, &ARROW_DTOR_ITEMS)?;
    destroy_page(c, self_full, flags)
}

// --- Menu focus wrappers. ----------------------------------------------------------------------

/// `RenderTogglesMenu_OnActivate(this, menuSys)` (0x24f7e0): forward the whole `this` and
/// `menuSys` to `MenuSysPage_OnActivate`.
pub fn render_toggles_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )
}

/// `RenderTogglesMenu_OnDeactivate(this, menuSys)` (0x24f800): forward `this` to
/// `MenuSysPage_OnDeactivate`.
pub fn render_toggles_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `VisualEffectsTestMenu_OnActivate(this, menuSys)` (0x24f820).
pub fn visual_effects_test_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )
}

/// `VisualEffectsTestMenu_OnDeactivate(this, menuSys)` (0x24f840).
pub fn visual_effects_test_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `PlantsMenu_OnActivate(this, menuSys)` (0x24f940).
pub fn plants_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )
}

/// `PlantsMenu_OnDeactivate(this, menuSys)` (0x24f960).
pub fn plants_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `LightGlowMenu_OnActivate(this, menuSys)` (0x24f980).
pub fn light_glow_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )
}

/// `LightGlowMenu_OnDeactivate(this, menuSys)` (0x24f9a0).
pub fn light_glow_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `DepthFogMenu_OnActivate(this, menuSys)` (0x24f9c0).
pub fn depth_fog_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )
}

/// `DepthFogMenu_OnDeactivate(this, menuSys)` (0x24f9e0).
pub fn depth_fog_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `HeightFogMenu_OnActivate(this, menuSys)` (0x24fa78).
pub fn height_fog_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )
}

/// `HeightFogMenu_OnDeactivate(this, menuSys)` (0x24fa98).
pub fn height_fog_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `DetailSystemMenu_OnActivate(this, menuSys)` (0x24fb80).
pub fn detail_system_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )
}

/// `DetailSystemMenu_OnDeactivate(this, menuSys)` (0x24fba0).
pub fn detail_system_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `ShellRendererMenu_OnActivate(this, menuSys)` (0x24fc80).
pub fn shell_renderer_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )
}

/// `ShellRendererMenu_OnDeactivate(this, menuSys)` (0x24fca0).
pub fn shell_renderer_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `ScreenTintMenu_OnActivate(this, menuSys)` (0x24fcc0).
pub fn screen_tint_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a void function that made calls: restore the caller's return address and return
/// (nothing if a callee unwound), leaving the callee's whole `v0` in place.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! dtor_adapters {
    ($(($adapter:ident, $native:ident)),* $(,)?) => {
        $(
            fn $adapter(c: &mut Cpu) {
                let ra = c.g[RA][0];
                let r = $native(c, arg64(c, 0), arg64(c, 1));
                done_void(c, ra, r);
            }
        )*
    };
}

dtor_adapters!(
    (a_screen_tint_menu_dtor, screen_tint_menu_dtor),
    (a_board_trail_menu_dtor, board_trail_menu_dtor),
    (
        a_power_up_fx_toggles_menu_dtor,
        power_up_fx_toggles_menu_dtor
    ),
    (a_camera_splash_menu_dtor, camera_splash_menu_dtor),
    (a_path_arrow_menu_dtor, path_arrow_menu_dtor),
);

macro_rules! activate_adapters {
    ($(($adapter:ident, $native:ident)),* $(,)?) => {
        $(
            fn $adapter(c: &mut Cpu) {
                let ra = c.g[RA][0];
                let r = $native(c, arg64(c, 0), arg64(c, 1));
                done_void(c, ra, r);
            }
        )*
    };
}

activate_adapters!(
    (
        a_render_toggles_menu_on_activate,
        render_toggles_menu_on_activate
    ),
    (
        a_visual_effects_test_menu_on_activate,
        visual_effects_test_menu_on_activate
    ),
    (a_plants_menu_on_activate, plants_menu_on_activate),
    (a_light_glow_menu_on_activate, light_glow_menu_on_activate),
    (a_depth_fog_menu_on_activate, depth_fog_menu_on_activate),
    (a_height_fog_menu_on_activate, height_fog_menu_on_activate),
    (
        a_detail_system_menu_on_activate,
        detail_system_menu_on_activate
    ),
    (
        a_shell_renderer_menu_on_activate,
        shell_renderer_menu_on_activate
    ),
    (a_screen_tint_menu_on_activate, screen_tint_menu_on_activate),
);

macro_rules! deactivate_adapters {
    ($(($adapter:ident, $native:ident)),* $(,)?) => {
        $(
            fn $adapter(c: &mut Cpu) {
                let ra = c.g[RA][0];
                let r = $native(c, arg64(c, 0));
                done_void(c, ra, r);
            }
        )*
    };
}

deactivate_adapters!(
    (
        a_render_toggles_menu_on_deactivate,
        render_toggles_menu_on_deactivate
    ),
    (
        a_visual_effects_test_menu_on_deactivate,
        visual_effects_test_menu_on_deactivate
    ),
    (a_plants_menu_on_deactivate, plants_menu_on_deactivate),
    (
        a_light_glow_menu_on_deactivate,
        light_glow_menu_on_deactivate
    ),
    (a_depth_fog_menu_on_deactivate, depth_fog_menu_on_deactivate),
    (
        a_height_fog_menu_on_deactivate,
        height_fog_menu_on_deactivate
    ),
    (
        a_detail_system_menu_on_deactivate,
        detail_system_menu_on_deactivate
    ),
    (
        a_shell_renderer_menu_on_deactivate,
        shell_renderer_menu_on_deactivate
    ),
);

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0024_dd70, a_screen_tint_menu_dtor, "ScreenTintMenu_dtor"),
    (0x0024_dfa0, a_board_trail_menu_dtor, "BoardTrailMenu_dtor"),
    (
        0x0024_e0f8,
        a_power_up_fx_toggles_menu_dtor,
        "PowerUpFXTogglesMenu_dtor",
    ),
    (
        0x0024_e388,
        a_camera_splash_menu_dtor,
        "CameraSplashMenu_dtor",
    ),
    (0x0024_e7c8, a_path_arrow_menu_dtor, "PathArrowMenu_dtor"),
    (
        0x0024_f7e0,
        a_render_toggles_menu_on_activate,
        "RenderTogglesMenu_OnActivate",
    ),
    (
        0x0024_f800,
        a_render_toggles_menu_on_deactivate,
        "RenderTogglesMenu_OnDeactivate",
    ),
    (
        0x0024_f820,
        a_visual_effects_test_menu_on_activate,
        "VisualEffectsTestMenu_OnActivate",
    ),
    (
        0x0024_f840,
        a_visual_effects_test_menu_on_deactivate,
        "VisualEffectsTestMenu_OnDeactivate",
    ),
    (
        0x0024_f940,
        a_plants_menu_on_activate,
        "PlantsMenu_OnActivate",
    ),
    (
        0x0024_f960,
        a_plants_menu_on_deactivate,
        "PlantsMenu_OnDeactivate",
    ),
    (
        0x0024_f980,
        a_light_glow_menu_on_activate,
        "LightGlowMenu_OnActivate",
    ),
    (
        0x0024_f9a0,
        a_light_glow_menu_on_deactivate,
        "LightGlowMenu_OnDeactivate",
    ),
    (
        0x0024_f9c0,
        a_depth_fog_menu_on_activate,
        "DepthFogMenu_OnActivate",
    ),
    (
        0x0024_f9e0,
        a_depth_fog_menu_on_deactivate,
        "DepthFogMenu_OnDeactivate",
    ),
    (
        0x0024_fa78,
        a_height_fog_menu_on_activate,
        "HeightFogMenu_OnActivate",
    ),
    (
        0x0024_fa98,
        a_height_fog_menu_on_deactivate,
        "HeightFogMenu_OnDeactivate",
    ),
    (
        0x0024_fb80,
        a_detail_system_menu_on_activate,
        "DetailSystemMenu_OnActivate",
    ),
    (
        0x0024_fba0,
        a_detail_system_menu_on_deactivate,
        "DetailSystemMenu_OnDeactivate",
    ),
    (
        0x0024_fc80,
        a_shell_renderer_menu_on_activate,
        "ShellRendererMenu_OnActivate",
    ),
    (
        0x0024_fca0,
        a_shell_renderer_menu_on_deactivate,
        "ShellRendererMenu_OnDeactivate",
    ),
    (
        0x0024_fcc0,
        a_screen_tint_menu_on_activate,
        "ScreenTintMenu_OnActivate",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_11`).
    const GATE: u32 = DATA + 0x33b0;
    const MAGIC: u32 = 0x5e24_000c;

    /// Private fixture range: DATA + 0x9c_0000 .. DATA + 0xa0_0000.
    const FIX: u32 = DATA + 0x9c_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CALL_INDEX: u32 = CFG;
    const UNWIND_AT: u32 = CFG + 4;
    const SELF: u32 = FIX + 0x2000;
    const UNWOUND: u32 = 0xdead_0000;

    /// 42 item calls plus the base page call.
    const TINT_CALLS: u32 = 43;
    /// 24 item calls plus the base page call.
    const TRAIL_CALLS: u32 = 25;
    /// 17 item calls plus the base page call.
    const FX_CALLS: u32 = 18;
    /// 82 item/page calls plus the base page call.
    const SPLASH_CALLS: u32 = 83;
    /// 18 item calls plus the base page call.
    const ARROW_CALLS: u32 = 19;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_finish(c: &mut Cpu, tag: u64) {
        let n = c.bus.read32(CALL_INDEX);
        c.bus.write32(CALL_INDEX, n.wrapping_add(1));
        // Whole 64-bit answer, distinct per call and target.
        c.g[V0][0] = 0x1111_2222_0000_0000u64 ^ (tag << 32) ^ n as u64;
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            UNWOUND | ((n & 0xff) << 4)
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fake {
        ($name:ident, $tag:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                fake_finish(c, $tag);
            }
        };
    }

    gated_fake!(
        fake_menu_sys_item_dtor,
        0x01,
        ssx3_ee::s09::f_002ca280__generated
    );
    gated_fake!(
        fake_menu_sys_page_dtor,
        0x02,
        ssx3_ee::s09::f_002caa80__generated
    );
    gated_fake!(
        fake_menu_sys_page_on_activate,
        0x03,
        ssx3_ee::s09::f_002cbf60__generated
    );
    gated_fake!(
        fake_menu_sys_page_on_deactivate,
        0x04,
        ssx3_ee::s09::f_002cbfd0__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CA280),
                fake_menu_sys_item_dtor,
                prev_cell(fake_menu_sys_item_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA80),
                fake_menu_sys_page_dtor,
                prev_cell(fake_menu_sys_page_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBF60),
                fake_menu_sys_page_on_activate,
                prev_cell(fake_menu_sys_page_on_activate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBFD0),
                fake_menu_sys_page_on_deactivate,
                prev_cell(fake_menu_sys_page_on_deactivate),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(CALL_INDEX, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        arm(c);
        r
    }

    /// Destructor fixture: whole 64-bit self in the fixture object (high garbage varied) and
    /// whole 64-bit flags (0, 2, high garbage with bit 0, random); even seeds unwind at call
    /// `seed / 2` (every call's unwind check), odd seeds run the complete path.
    fn setup_dtor(c: &mut Cpu, seed: u32, entry: u32, calls: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, SELF, 0x3000 / 4);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = match seed % 4 {
            0 => 0,
            1 => 2,
            2 => 0xdead_beef_0000_0001,
            _ => full64(&mut r),
        };
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        let unwind_at = if seed % 2 == 0 {
            (seed / 2) % calls
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, unwind_at);
    }

    /// Focus-wrapper fixture: whole 64-bit self with high garbage, whole 64-bit `menuSys` for
    /// `OnActivate` (zero `a1` for `OnDeactivate`, whose callee ignores it); even seeds unwind at
    /// call 0, odd seeds run the call to completion.
    fn setup_thunk(c: &mut Cpu, seed: u32, entry: u32, active: bool) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, SELF, 0x100 / 4);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = if active { full64(&mut r) } else { 0 };
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        put32(c, UNWIND_AT, if seed % 2 == 0 { 0 } else { u32::MAX });
    }

    macro_rules! pair_result {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- ScreenTintMenu_dtor (0x24dd70). ------------------------------------------------------
    // Branches: straight line of 42 item destructor calls (flags 2) and the base page destructor
    // (whole self and flags); every call's unwind check (even seeds unwind at call seed/2, 0..=42)
    // and the complete path (odd seeds); whole 64-bit self/flags with high garbage and flag bit 0;
    // live whole 64-bit v0 from the final callee.

    pair_result!(
        old_screen_tint_menu_dtor,
        new_screen_tint_menu_dtor,
        ssx3_ee::s06::f_0024dd70__generated,
        a_screen_tint_menu_dtor
    );

    #[test]
    fn screen_tint_menu_dtor_boundary() {
        fakes::boundary(
            old_screen_tint_menu_dtor,
            new_screen_tint_menu_dtor,
            86,
            &|c, seed| setup_dtor(c, seed, 0x0024_dd70, TINT_CALLS),
        );
    }

    // --- BoardTrailMenu_dtor (0x24dfa0). ------------------------------------------------------
    // Branches: straight line of 24 item destructor calls (flags 2) and the base page destructor
    // (whole self and flags); every call's unwind check (even seeds unwind at call seed/2, 0..=24)
    // and the complete path (odd seeds); whole 64-bit self/flags; live whole 64-bit v0.

    pair_result!(
        old_board_trail_menu_dtor,
        new_board_trail_menu_dtor,
        ssx3_ee::s06::f_0024dfa0__generated,
        a_board_trail_menu_dtor
    );

    #[test]
    fn board_trail_menu_dtor_boundary() {
        fakes::boundary(
            old_board_trail_menu_dtor,
            new_board_trail_menu_dtor,
            50,
            &|c, seed| setup_dtor(c, seed, 0x0024_dfa0, TRAIL_CALLS),
        );
    }

    // --- PowerUpFXTogglesMenu_dtor (0x24e0f8). ------------------------------------------------
    // Branches: straight line of 17 item destructor calls (flags 2) and the base page destructor
    // (whole self and flags); every call's unwind check (even seeds unwind at call seed/2, 0..=17)
    // and the complete path (odd seeds); whole 64-bit self/flags; live whole 64-bit v0.

    pair_result!(
        old_power_up_fx_toggles_menu_dtor,
        new_power_up_fx_toggles_menu_dtor,
        ssx3_ee::s06::f_0024e0f8__generated,
        a_power_up_fx_toggles_menu_dtor
    );

    #[test]
    fn power_up_fx_toggles_menu_dtor_boundary() {
        fakes::boundary(
            old_power_up_fx_toggles_menu_dtor,
            new_power_up_fx_toggles_menu_dtor,
            36,
            &|c, seed| setup_dtor(c, seed, 0x0024_e0f8, FX_CALLS),
        );
    }

    // --- CameraSplashMenu_dtor (0x24e388). ----------------------------------------------------
    // Branches: 82 calls (54 plain rows, four expanded ARGB rows each with five channel rows, its
    // ExpandMenu page and its item destructor) then the base page destructor (whole self and
    // flags); every call's unwind check (even seeds unwind at call seed/2, 0..=82) and the complete
    // path (odd seeds); whole 64-bit self/flags; live whole 64-bit v0.

    pair_result!(
        old_camera_splash_menu_dtor,
        new_camera_splash_menu_dtor,
        ssx3_ee::s06::f_0024e388__generated,
        a_camera_splash_menu_dtor
    );

    #[test]
    fn camera_splash_menu_dtor_boundary() {
        fakes::boundary(
            old_camera_splash_menu_dtor,
            new_camera_splash_menu_dtor,
            166,
            &|c, seed| setup_dtor(c, seed, 0x0024_e388, SPLASH_CALLS),
        );
    }

    // --- PathArrowMenu_dtor (0x24e7c8). -------------------------------------------------------
    // Branches: straight line of 18 item destructor calls (flags 2) and the base page destructor
    // (whole self and flags); every call's unwind check (even seeds unwind at call seed/2, 0..=18)
    // and the complete path (odd seeds); whole 64-bit self/flags; live whole 64-bit v0.

    pair_result!(
        old_path_arrow_menu_dtor,
        new_path_arrow_menu_dtor,
        ssx3_ee::s06::f_0024e7c8__generated,
        a_path_arrow_menu_dtor
    );

    #[test]
    fn path_arrow_menu_dtor_boundary() {
        fakes::boundary(
            old_path_arrow_menu_dtor,
            new_path_arrow_menu_dtor,
            38,
            &|c, seed| setup_dtor(c, seed, 0x0024_e7c8, ARROW_CALLS),
        );
    }

    // --- RenderTogglesMenu_OnActivate (0x24f7e0). ---------------------------------------------
    // Branches: one call to MenuSysPage_OnActivate(whole self, whole menuSys); unwind at call 0
    // (even seeds) and completion (odd seeds); live whole 64-bit v0 survives.

    pair_result!(
        old_render_toggles_menu_on_activate,
        new_render_toggles_menu_on_activate,
        ssx3_ee::s06::f_0024f7e0__generated,
        a_render_toggles_menu_on_activate
    );

    #[test]
    fn render_toggles_menu_on_activate_boundary() {
        fakes::boundary(
            old_render_toggles_menu_on_activate,
            new_render_toggles_menu_on_activate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f7e0, true),
        );
    }

    // --- RenderTogglesMenu_OnDeactivate (0x24f800). -------------------------------------------
    // Branches: one call to MenuSysPage_OnDeactivate(whole self); unwind at call 0 (even seeds)
    // and completion (odd seeds); live whole 64-bit v0 survives.

    pair_result!(
        old_render_toggles_menu_on_deactivate,
        new_render_toggles_menu_on_deactivate,
        ssx3_ee::s06::f_0024f800__generated,
        a_render_toggles_menu_on_deactivate
    );

    #[test]
    fn render_toggles_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_render_toggles_menu_on_deactivate,
            new_render_toggles_menu_on_deactivate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f800, false),
        );
    }

    // --- VisualEffectsTestMenu_OnActivate (0x24f820). ----------------------------------------
    // Branches: one call to MenuSysPage_OnActivate(whole self, whole menuSys); unwind at call 0
    // and completion; live whole 64-bit v0 survives.

    pair_result!(
        old_visual_effects_test_menu_on_activate,
        new_visual_effects_test_menu_on_activate,
        ssx3_ee::s06::f_0024f820__generated,
        a_visual_effects_test_menu_on_activate
    );

    #[test]
    fn visual_effects_test_menu_on_activate_boundary() {
        fakes::boundary(
            old_visual_effects_test_menu_on_activate,
            new_visual_effects_test_menu_on_activate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f820, true),
        );
    }

    // --- VisualEffectsTestMenu_OnDeactivate (0x24f840). --------------------------------------
    // Branches: one call to MenuSysPage_OnDeactivate(whole self); unwind at call 0 and completion;
    // live whole 64-bit v0 survives.

    pair_result!(
        old_visual_effects_test_menu_on_deactivate,
        new_visual_effects_test_menu_on_deactivate,
        ssx3_ee::s06::f_0024f840__generated,
        a_visual_effects_test_menu_on_deactivate
    );

    #[test]
    fn visual_effects_test_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_visual_effects_test_menu_on_deactivate,
            new_visual_effects_test_menu_on_deactivate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f840, false),
        );
    }

    // --- PlantsMenu_OnActivate (0x24f940). ----------------------------------------------------
    // Branches: one call to MenuSysPage_OnActivate(whole self, whole menuSys); unwind at call 0
    // and completion; live whole 64-bit v0 survives.

    pair_result!(
        old_plants_menu_on_activate,
        new_plants_menu_on_activate,
        ssx3_ee::s06::f_0024f940__generated,
        a_plants_menu_on_activate
    );

    #[test]
    fn plants_menu_on_activate_boundary() {
        fakes::boundary(
            old_plants_menu_on_activate,
            new_plants_menu_on_activate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f940, true),
        );
    }

    // --- PlantsMenu_OnDeactivate (0x24f960). --------------------------------------------------
    // Branches: one call to MenuSysPage_OnDeactivate(whole self); unwind at call 0 and completion;
    // live whole 64-bit v0 survives.

    pair_result!(
        old_plants_menu_on_deactivate,
        new_plants_menu_on_deactivate,
        ssx3_ee::s06::f_0024f960__generated,
        a_plants_menu_on_deactivate
    );

    #[test]
    fn plants_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_plants_menu_on_deactivate,
            new_plants_menu_on_deactivate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f960, false),
        );
    }

    // --- LightGlowMenu_OnActivate (0x24f980). -------------------------------------------------
    // Branches: one call to MenuSysPage_OnActivate(whole self, whole menuSys); unwind at call 0
    // and completion; live whole 64-bit v0 survives.

    pair_result!(
        old_light_glow_menu_on_activate,
        new_light_glow_menu_on_activate,
        ssx3_ee::s06::f_0024f980__generated,
        a_light_glow_menu_on_activate
    );

    #[test]
    fn light_glow_menu_on_activate_boundary() {
        fakes::boundary(
            old_light_glow_menu_on_activate,
            new_light_glow_menu_on_activate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f980, true),
        );
    }

    // --- LightGlowMenu_OnDeactivate (0x24f9a0). -----------------------------------------------
    // Branches: one call to MenuSysPage_OnDeactivate(whole self); unwind at call 0 and completion;
    // live whole 64-bit v0 survives.

    pair_result!(
        old_light_glow_menu_on_deactivate,
        new_light_glow_menu_on_deactivate,
        ssx3_ee::s06::f_0024f9a0__generated,
        a_light_glow_menu_on_deactivate
    );

    #[test]
    fn light_glow_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_light_glow_menu_on_deactivate,
            new_light_glow_menu_on_deactivate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f9a0, false),
        );
    }

    // --- DepthFogMenu_OnActivate (0x24f9c0). --------------------------------------------------
    // Branches: one call to MenuSysPage_OnActivate(whole self, whole menuSys); unwind at call 0
    // and completion; live whole 64-bit v0 survives.

    pair_result!(
        old_depth_fog_menu_on_activate,
        new_depth_fog_menu_on_activate,
        ssx3_ee::s06::f_0024f9c0__generated,
        a_depth_fog_menu_on_activate
    );

    #[test]
    fn depth_fog_menu_on_activate_boundary() {
        fakes::boundary(
            old_depth_fog_menu_on_activate,
            new_depth_fog_menu_on_activate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f9c0, true),
        );
    }

    // --- DepthFogMenu_OnDeactivate (0x24f9e0). ------------------------------------------------
    // Branches: one call to MenuSysPage_OnDeactivate(whole self); unwind at call 0 and completion;
    // live whole 64-bit v0 survives.

    pair_result!(
        old_depth_fog_menu_on_deactivate,
        new_depth_fog_menu_on_deactivate,
        ssx3_ee::s06::f_0024f9e0__generated,
        a_depth_fog_menu_on_deactivate
    );

    #[test]
    fn depth_fog_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_depth_fog_menu_on_deactivate,
            new_depth_fog_menu_on_deactivate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_f9e0, false),
        );
    }

    // --- HeightFogMenu_OnActivate (0x24fa78). -------------------------------------------------
    // Branches: one call to MenuSysPage_OnActivate(whole self, whole menuSys); unwind at call 0
    // and completion; live whole 64-bit v0 survives.

    pair_result!(
        old_height_fog_menu_on_activate,
        new_height_fog_menu_on_activate,
        ssx3_ee::s06::f_0024fa78__generated,
        a_height_fog_menu_on_activate
    );

    #[test]
    fn height_fog_menu_on_activate_boundary() {
        fakes::boundary(
            old_height_fog_menu_on_activate,
            new_height_fog_menu_on_activate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_fa78, true),
        );
    }

    // --- HeightFogMenu_OnDeactivate (0x24fa98). -----------------------------------------------
    // Branches: one call to MenuSysPage_OnDeactivate(whole self); unwind at call 0 and completion;
    // live whole 64-bit v0 survives.

    pair_result!(
        old_height_fog_menu_on_deactivate,
        new_height_fog_menu_on_deactivate,
        ssx3_ee::s06::f_0024fa98__generated,
        a_height_fog_menu_on_deactivate
    );

    #[test]
    fn height_fog_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_height_fog_menu_on_deactivate,
            new_height_fog_menu_on_deactivate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_fa98, false),
        );
    }

    // --- DetailSystemMenu_OnActivate (0x24fb80). ----------------------------------------------
    // Branches: one call to MenuSysPage_OnActivate(whole self, whole menuSys); unwind at call 0
    // and completion; live whole 64-bit v0 survives.

    pair_result!(
        old_detail_system_menu_on_activate,
        new_detail_system_menu_on_activate,
        ssx3_ee::s06::f_0024fb80__generated,
        a_detail_system_menu_on_activate
    );

    #[test]
    fn detail_system_menu_on_activate_boundary() {
        fakes::boundary(
            old_detail_system_menu_on_activate,
            new_detail_system_menu_on_activate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_fb80, true),
        );
    }

    // --- DetailSystemMenu_OnDeactivate (0x24fba0). --------------------------------------------
    // Branches: one call to MenuSysPage_OnDeactivate(whole self); unwind at call 0 and completion;
    // live whole 64-bit v0 survives.

    pair_result!(
        old_detail_system_menu_on_deactivate,
        new_detail_system_menu_on_deactivate,
        ssx3_ee::s06::f_0024fba0__generated,
        a_detail_system_menu_on_deactivate
    );

    #[test]
    fn detail_system_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_detail_system_menu_on_deactivate,
            new_detail_system_menu_on_deactivate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_fba0, false),
        );
    }

    // --- ShellRendererMenu_OnActivate (0x24fc80). ---------------------------------------------
    // Branches: one call to MenuSysPage_OnActivate(whole self, whole menuSys); unwind at call 0
    // and completion; live whole 64-bit v0 survives.

    pair_result!(
        old_shell_renderer_menu_on_activate,
        new_shell_renderer_menu_on_activate,
        ssx3_ee::s06::f_0024fc80__generated,
        a_shell_renderer_menu_on_activate
    );

    #[test]
    fn shell_renderer_menu_on_activate_boundary() {
        fakes::boundary(
            old_shell_renderer_menu_on_activate,
            new_shell_renderer_menu_on_activate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_fc80, true),
        );
    }

    // --- ShellRendererMenu_OnDeactivate (0x24fca0). -------------------------------------------
    // Branches: one call to MenuSysPage_OnDeactivate(whole self); unwind at call 0 and completion;
    // live whole 64-bit v0 survives.

    pair_result!(
        old_shell_renderer_menu_on_deactivate,
        new_shell_renderer_menu_on_deactivate,
        ssx3_ee::s06::f_0024fca0__generated,
        a_shell_renderer_menu_on_deactivate
    );

    #[test]
    fn shell_renderer_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_shell_renderer_menu_on_deactivate,
            new_shell_renderer_menu_on_deactivate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_fca0, false),
        );
    }

    // --- ScreenTintMenu_OnActivate (0x24fcc0). ------------------------------------------------
    // Branches: one call to MenuSysPage_OnActivate(whole self, whole menuSys); unwind at call 0
    // and completion; live whole 64-bit v0 survives.

    pair_result!(
        old_screen_tint_menu_on_activate,
        new_screen_tint_menu_on_activate,
        ssx3_ee::s06::f_0024fcc0__generated,
        a_screen_tint_menu_on_activate
    );

    #[test]
    fn screen_tint_menu_on_activate_boundary() {
        fakes::boundary(
            old_screen_tint_menu_on_activate,
            new_screen_tint_menu_on_activate,
            4,
            &|c, seed| setup_thunk(c, seed, 0x0024_fcc0, true),
        );
    }
}
