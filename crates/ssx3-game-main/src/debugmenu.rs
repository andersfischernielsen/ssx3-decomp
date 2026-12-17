//! `src/main/debugmenu.cpp`, native (cluster n24, list `list-n24-main-debugmenu-1`): the
//! option-menu destructors that destroy their embedded `MenuSysItem` members with flags 2 and
//! then the base `MenuSysPage` with the caller's `this` and flags.
//!
//! The menu objects stay in guest RAM; the member lists below are the named field offsets in
//! the order the original body destroys them. Calls into the still register-level
//! `MenuSysItem_dtor` and `MenuSysPage_dtor` go through `call_full` by address with whole 64-bit
//! argument lanes: each member address is the sign-extended 32-bit `this + offset` with the
//! member flags, while the base page receives the incoming `this` and `flags` registers
//! unchanged (both halves).
//!
//! Not reproduced on purpose: cycle charges, the 0x30..0x50 stack frames and the saved
//! registers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MenuSysItem_dtor(item, flags)` (`cMenuItem::~cMenuItem`, 0x2ca280).
const MENU_SYS_ITEM_DTOR: u32 = 0x002c_a280;
/// `MenuSysPage_dtor(page, flags)` (`cMenu::~cMenu`, 0x2caa80).
const MENU_SYS_PAGE_DTOR: u32 = 0x002c_aa80;
/// The member destructors' flags: destroy in place, do not delete.
const MEMBER_FLAGS: u64 = 2;

// --- Embedded member offsets, in destruction order. -------------------------------------------

// `cRenderTogglesMenu`: ShowSurfaceTypesItem .. TitleItem, 49 items.
const RENDER_TOGGLES_MEMBERS: [u32; 49] = [
    0xa18, 0x9e8, 0x9b8, 0x988, 0x958, 0x924, 0x8f0, 0x8bc, 0x888, 0x858, 0x828, 0x7f8, 0x7c4,
    0x794, 0x764, 0x734, 0x704, 0x6d4, 0x6a4, 0x674, 0x644, 0x614, 0x5e4, 0x5b4, 0x584, 0x554,
    0x524, 0x4f4, 0x4c4, 0x494, 0x464, 0x434, 0x404, 0x3d4, 0x3a4, 0x374, 0x344, 0x314, 0x2e4,
    0x2b4, 0x284, 0x254, 0x224, 0x1f4, 0x1c4, 0x194, 0x164, 0x14c, 0x130,
];

// `cVisualEffectsTestMenu`: LayerIdItem .. TitleItem, 19 items.
const VISUAL_EFFECTS_TEST_MEMBERS: [u32; 19] = [
    0x464, 0x434, 0x404, 0x3d4, 0x3a4, 0x374, 0x344, 0x314, 0x2e4, 0x2b4, 0x284, 0x254, 0x224,
    0x1f4, 0x1c4, 0x194, 0x164, 0x14c, 0x130,
];

/// Which base destructor an embedded member uses.
#[derive(Clone, Copy)]
enum Dtor {
    Item,
    Page,
}

// `cDepthFogMenu`: ColourItem.TitleItem/Blue/Green/Red/Alpha, the colour expand page,
// XBoxDensityScaleItem .. TitleItem (0x130); 15 items and one embedded page at +0x2dc.
const DEPTH_FOG_MEMBERS: [(u32, Dtor); 16] = [
    (0x904, Dtor::Item),
    (0x8e0, Dtor::Item),
    (0x8bc, Dtor::Item),
    (0x898, Dtor::Item),
    (0x874, Dtor::Item),
    (0x2dc, Dtor::Page),
    (0x2c4, Dtor::Item),
    (0x290, Dtor::Item),
    (0x25c, Dtor::Item),
    (0x22c, Dtor::Item),
    (0x1f8, Dtor::Item),
    (0x1c4, Dtor::Item),
    (0x194, Dtor::Item),
    (0x164, Dtor::Item),
    (0x14c, Dtor::Item),
    (0x130, Dtor::Item),
];

// `cSnowfallTogglesMenu`: TestAdditiveItem, SnowFluffColourItem members, its page at +0x9a8,
// SnowFlakeColourItem members, the embedded page at +0x34c, then the remaining items through
// TitleItem; 24 items and 2 pages.
const SNOWFALL_TOGGLES_MEMBERS: [(u32, Dtor); 26] = [
    (0xfec, Dtor::Item),
    (0xfd0, Dtor::Item),
    (0xfac, Dtor::Item),
    (0xf88, Dtor::Item),
    (0xf64, Dtor::Item),
    (0xf40, Dtor::Item),
    (0x9a8, Dtor::Page),
    (0x990, Dtor::Item),
    (0x974, Dtor::Item),
    (0x950, Dtor::Item),
    (0x92c, Dtor::Item),
    (0x908, Dtor::Item),
    (0x8e4, Dtor::Item),
    (0x34c, Dtor::Page),
    (0x334, Dtor::Item),
    (0x300, Dtor::Item),
    (0x2cc, Dtor::Item),
    (0x298, Dtor::Item),
    (0x264, Dtor::Item),
    (0x230, Dtor::Item),
    (0x1fc, Dtor::Item),
    (0x1c8, Dtor::Item),
    (0x194, Dtor::Item),
    (0x164, Dtor::Item),
    (0x14c, Dtor::Item),
    (0x130, Dtor::Item),
];

// `cVisualEffectsMainMenu`: PathArrowItem .. TitleItem, 19 items.
const VISUAL_EFFECTS_MAIN_MEMBERS: [u32; 19] = [
    0x324, 0x308, 0x2ec, 0x2d0, 0x2b4, 0x298, 0x27c, 0x260, 0x244, 0x228, 0x20c, 0x1f0, 0x1d4,
    0x1b8, 0x19c, 0x180, 0x164, 0x14c, 0x130,
];

// `cPlantsMenu`: BranchDirectionItem .. TitleItem, 14 items.
const PLANTS_MENU_MEMBERS: [u32; 14] = [
    0x398, 0x364, 0x330, 0x2fc, 0x2c8, 0x298, 0x264, 0x230, 0x1fc, 0x1c8, 0x194, 0x164, 0x14c,
    0x130,
];

// `cHeightFogMenu`: ThicknessItem, StartHeightItem, EnableItem, SpaceItem, TitleItem.
const HEIGHT_FOG_MEMBERS: [u32; 5] = [0x1c8, 0x194, 0x164, 0x14c, 0x130];

// `cDetailSystemMenu`: XBoxMaxSizeItem .. TitleItem, 12 items.
const DETAIL_SYSTEM_MEMBERS: [u32; 12] = [
    0x334, 0x300, 0x2cc, 0x298, 0x264, 0x230, 0x1fc, 0x1c8, 0x194, 0x164, 0x14c, 0x130,
];

// `cShellRendererMenu`: MaxShellsItem .. TitleItem, 11 items.
const SHELL_RENDERER_MEMBERS: [u32; 11] = [
    0x2ec, 0x2b8, 0x284, 0x254, 0x224, 0x1f4, 0x1c4, 0x194, 0x164, 0x14c, 0x130,
];

// `cShadowMenu`: EndUVItem .. TitleItem, 11 items.
const SHADOW_MEMBERS: [u32; 11] = [
    0x2fc, 0x2c8, 0x294, 0x260, 0x22c, 0x1f8, 0x1c4, 0x194, 0x164, 0x14c, 0x130,
];

// `cSnowSurfaceMenu`: MaxColourScaleItem .. TitleItem, 9 items.
const SNOW_SURFACE_MEMBERS: [u32; 9] = [
    0x294, 0x260, 0x22c, 0x1f8, 0x1c4, 0x194, 0x164, 0x14c, 0x130,
];

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`).
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<()> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)
}

/// Destroy the embedded member at `this + off`: the address is the sign-extended low word
/// (`addiu` from the saved object), flags 2.
fn destroy_embedded(c: &mut Cpu, this: u64, off: u32, dtor: Dtor) -> R<()> {
    let target = match dtor {
        Dtor::Item => MENU_SYS_ITEM_DTOR,
        Dtor::Page => MENU_SYS_PAGE_DTOR,
    };
    let member = sx((this as u32).wrapping_add(off));
    call_full(c, target, [member, MEMBER_FLAGS, 0, 0, 0, 0, 0, 0])
}

fn destroy_members(c: &mut Cpu, this: u64, offsets: &[u32]) -> R<()> {
    for &off in offsets {
        destroy_embedded(c, this, off, Dtor::Item)?;
    }
    Ok(())
}

/// Destroy the menu itself: `MenuSysPage_dtor(this, flags)` with the whole incoming registers.
fn destroy_self(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    call_full(c, MENU_SYS_PAGE_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])
}

// --- Destructors. ------------------------------------------------------------------------------

/// `RenderTogglesMenu_dtor` (0x24d710): destroy the 49 render-toggle items and then the page.
pub fn render_toggles_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    destroy_members(c, this, &RENDER_TOGGLES_MEMBERS)?;
    destroy_self(c, this, flags)
}

/// `VisualEffectsTestMenu_dtor` (0x24d998): destroy the 19 test-menu items and then the page.
pub fn visual_effects_test_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    destroy_members(c, this, &VISUAL_EFFECTS_TEST_MEMBERS)?;
    destroy_self(c, this, flags)
}

/// `DepthFogMenu_dtor` (0x24dc68): destroy the colour items and its embedded page, the 10
/// remaining items, and then the page itself.
pub fn depth_fog_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    for &(off, dtor) in &DEPTH_FOG_MEMBERS {
        destroy_embedded(c, this, off, dtor)?;
    }
    destroy_self(c, this, flags)
}

/// `SnowfallTogglesMenu_dtor` (0x24e200): destroy the 24 items interleaved with the two
/// embedded pages at +0x9a8 and +0x34c, and then the page itself.
pub fn snowfall_toggles_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    for &(off, dtor) in &SNOWFALL_TOGGLES_MEMBERS {
        destroy_embedded(c, this, off, dtor)?;
    }
    destroy_self(c, this, flags)
}

/// `VisualEffectsMainMenu_dtor` (0x24f6c0): destroy the 19 visual-effects items and then the
/// page.
pub fn visual_effects_main_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    destroy_members(c, this, &VISUAL_EFFECTS_MAIN_MEMBERS)?;
    destroy_self(c, this, flags)
}

/// `PlantsMenu_dtor` (0x24f860): destroy the 14 plants-menu items and then the page.
pub fn plants_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    destroy_members(c, this, &PLANTS_MENU_MEMBERS)?;
    destroy_self(c, this, flags)
}

/// `HeightFogMenu_dtor` (0x24fa00): destroy the five height-fog items and then the page.
pub fn height_fog_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    destroy_members(c, this, &HEIGHT_FOG_MEMBERS)?;
    destroy_self(c, this, flags)
}

/// `DetailSystemMenu_dtor` (0x24fab8): destroy the 12 detail-system items and then the page.
pub fn detail_system_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    destroy_members(c, this, &DETAIL_SYSTEM_MEMBERS)?;
    destroy_self(c, this, flags)
}

/// `ShellRendererMenu_dtor` (0x24fbc0): destroy the 11 shell-renderer items and then the page.
pub fn shell_renderer_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    destroy_members(c, this, &SHELL_RENDERER_MEMBERS)?;
    destroy_self(c, this, flags)
}

/// `ShadowMenu_dtor` (0x24fd00): destroy the 11 shadow items and then the page.
pub fn shadow_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    destroy_members(c, this, &SHADOW_MEMBERS)?;
    destroy_self(c, this, flags)
}

/// `SnowSurfaceMenu_dtor` (0x24fe00): destroy the nine snow-surface items and then the page.
pub fn snow_surface_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    destroy_members(c, this, &SNOW_SURFACE_MEMBERS)?;
    destroy_self(c, this, flags)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a void function that made calls: restore the caller's return address and return
/// (nothing if a callee unwound).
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
    (a_render_toggles_menu_dtor, render_toggles_menu_dtor),
    (
        a_visual_effects_test_menu_dtor,
        visual_effects_test_menu_dtor
    ),
    (a_depth_fog_menu_dtor, depth_fog_menu_dtor),
    (a_snowfall_toggles_menu_dtor, snowfall_toggles_menu_dtor),
    (
        a_visual_effects_main_menu_dtor,
        visual_effects_main_menu_dtor
    ),
    (a_plants_menu_dtor, plants_menu_dtor),
    (a_height_fog_menu_dtor, height_fog_menu_dtor),
    (a_detail_system_menu_dtor, detail_system_menu_dtor),
    (a_shell_renderer_menu_dtor, shell_renderer_menu_dtor),
    (a_shadow_menu_dtor, shadow_menu_dtor),
    (a_snow_surface_menu_dtor, snow_surface_menu_dtor),
);

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0024_d710,
        a_render_toggles_menu_dtor,
        "RenderTogglesMenu_dtor",
    ),
    (
        0x0024_d998,
        a_visual_effects_test_menu_dtor,
        "VisualEffectsTestMenu_dtor",
    ),
    (0x0024_dc68, a_depth_fog_menu_dtor, "DepthFogMenu_dtor"),
    (
        0x0024_e200,
        a_snowfall_toggles_menu_dtor,
        "SnowfallTogglesMenu_dtor",
    ),
    (
        0x0024_f6c0,
        a_visual_effects_main_menu_dtor,
        "VisualEffectsMainMenu_dtor",
    ),
    (0x0024_f860, a_plants_menu_dtor, "PlantsMenu_dtor"),
    (0x0024_fa00, a_height_fog_menu_dtor, "HeightFogMenu_dtor"),
    (
        0x0024_fab8,
        a_detail_system_menu_dtor,
        "DetailSystemMenu_dtor",
    ),
    (
        0x0024_fbc0,
        a_shell_renderer_menu_dtor,
        "ShellRendererMenu_dtor",
    ),
    (0x0024_fd00, a_shadow_menu_dtor, "ShadowMenu_dtor"),
    (
        0x0024_fe00,
        a_snow_surface_menu_dtor,
        "SnowSurfaceMenu_dtor",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::DATA;
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu`).
    const GATE: u32 = DATA + 0x3310;
    const MAGIC: u32 = 0x5e24_0002;
    /// Private fixture base (`DATA + 0x74_0000 .. DATA + 0x78_0000`).
    const FIXTURE: u32 = DATA + 0x74_0000;

    /// The member/page destructors answer zero and return to `ra`; the old body's call log
    /// still records each call at the generated wrapper entry.
    fn fake_item_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_item_dtor),
                ssx3_ee::s09::f_002ca280__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_page_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_page_dtor),
                ssx3_ee::s09::f_002caa80__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CA280),
            fake_item_dtor,
            prev_cell(fake_item_dtor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA80),
            fake_page_dtor,
            prev_cell(fake_page_dtor),
        );
        c.bus.write32(GATE, MAGIC);
    }

    /// A scrambled machine at `entry`, whole 64-bit `this`/`flags` extremes in `a0`/`a1` (the low
    /// word of `this` in the fixture range, high bits varied; flags varied in both halves), and
    /// both destructor overrides armed.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x24_0000 ^ entry as u64, 0);
        c.pc = entry;
        let low = FIXTURE + (seed % 8) * 0x40;
        let this = match seed % 4 {
            0 => low as u64,
            1 => 0x0000_0001_0000_0000u64 | low as u64,
            2 => 0xffff_ffff_0000_0000u64 | low as u64,
            _ => ((r.next_u32() as u64) << 32) | low as u64,
        };
        let flags = match seed % 6 {
            0 => 0,
            1 => 2,
            2 => u64::MAX,
            3 => 0x0000_0001_0000_0002u64,
            4 => 0x8000_0000_0000_0002u64,
            _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        };
        arm(c);
        c.g[A0][0] = this;
        c.g[A1][0] = flags;
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- RenderTogglesMenu_dtor. -------------------------------------------------------------
    // Straight line (49 item calls, then the page call): every seed reaches all 50 calls.

    pair_void!(
        old_render_toggles_menu_dtor,
        new_render_toggles_menu_dtor,
        ssx3_ee::s06::f_0024d710__generated,
        a_render_toggles_menu_dtor
    );

    #[test]
    fn render_toggles_menu_dtor_boundary() {
        fakes::boundary(
            old_render_toggles_menu_dtor,
            new_render_toggles_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_d710),
        );
    }

    // --- VisualEffectsTestMenu_dtor. ---------------------------------------------------------
    // Straight line (19 item calls, then the page call): every seed reaches all 20 calls.

    pair_void!(
        old_visual_effects_test_menu_dtor,
        new_visual_effects_test_menu_dtor,
        ssx3_ee::s06::f_0024d998__generated,
        a_visual_effects_test_menu_dtor
    );

    #[test]
    fn visual_effects_test_menu_dtor_boundary() {
        fakes::boundary(
            old_visual_effects_test_menu_dtor,
            new_visual_effects_test_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_d998),
        );
    }

    // --- DepthFogMenu_dtor. ------------------------------------------------------------------
    // Straight line (15 item calls, the embedded page call at +0x2dc, then the page call): every
    // seed reaches both destructor targets and all 17 calls.

    pair_void!(
        old_depth_fog_menu_dtor,
        new_depth_fog_menu_dtor,
        ssx3_ee::s06::f_0024dc68__generated,
        a_depth_fog_menu_dtor
    );

    #[test]
    fn depth_fog_menu_dtor_boundary() {
        fakes::boundary(
            old_depth_fog_menu_dtor,
            new_depth_fog_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_dc68),
        );
    }

    // --- SnowfallTogglesMenu_dtor. -----------------------------------------------------------
    // Straight line (24 item calls interleaved with two embedded page calls, then the page
    // call): every seed reaches all 27 calls and both destructor targets.

    pair_void!(
        old_snowfall_toggles_menu_dtor,
        new_snowfall_toggles_menu_dtor,
        ssx3_ee::s06::f_0024e200__generated,
        a_snowfall_toggles_menu_dtor
    );

    #[test]
    fn snowfall_toggles_menu_dtor_boundary() {
        fakes::boundary(
            old_snowfall_toggles_menu_dtor,
            new_snowfall_toggles_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_e200),
        );
    }

    // --- VisualEffectsMainMenu_dtor. ---------------------------------------------------------
    // Straight line (19 item calls, then the page call): every seed reaches all 20 calls.

    pair_void!(
        old_visual_effects_main_menu_dtor,
        new_visual_effects_main_menu_dtor,
        ssx3_ee::s06::f_0024f6c0__generated,
        a_visual_effects_main_menu_dtor
    );

    #[test]
    fn visual_effects_main_menu_dtor_boundary() {
        fakes::boundary(
            old_visual_effects_main_menu_dtor,
            new_visual_effects_main_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_f6c0),
        );
    }

    // --- PlantsMenu_dtor. --------------------------------------------------------------------
    // Straight line (14 item calls, then the page call): every seed reaches all 15 calls.

    pair_void!(
        old_plants_menu_dtor,
        new_plants_menu_dtor,
        ssx3_ee::s06::f_0024f860__generated,
        a_plants_menu_dtor
    );

    #[test]
    fn plants_menu_dtor_boundary() {
        fakes::boundary(
            old_plants_menu_dtor,
            new_plants_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_f860),
        );
    }

    // --- HeightFogMenu_dtor. -----------------------------------------------------------------
    // Straight line (5 item calls, then the page call): every seed reaches all 6 calls.

    pair_void!(
        old_height_fog_menu_dtor,
        new_height_fog_menu_dtor,
        ssx3_ee::s06::f_0024fa00__generated,
        a_height_fog_menu_dtor
    );

    #[test]
    fn height_fog_menu_dtor_boundary() {
        fakes::boundary(
            old_height_fog_menu_dtor,
            new_height_fog_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_fa00),
        );
    }

    // --- DetailSystemMenu_dtor. --------------------------------------------------------------
    // Straight line (12 item calls, then the page call): every seed reaches all 13 calls.

    pair_void!(
        old_detail_system_menu_dtor,
        new_detail_system_menu_dtor,
        ssx3_ee::s06::f_0024fab8__generated,
        a_detail_system_menu_dtor
    );

    #[test]
    fn detail_system_menu_dtor_boundary() {
        fakes::boundary(
            old_detail_system_menu_dtor,
            new_detail_system_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_fab8),
        );
    }

    // --- ShellRendererMenu_dtor. -------------------------------------------------------------
    // Straight line (11 item calls, then the page call): every seed reaches all 12 calls.

    pair_void!(
        old_shell_renderer_menu_dtor,
        new_shell_renderer_menu_dtor,
        ssx3_ee::s06::f_0024fbc0__generated,
        a_shell_renderer_menu_dtor
    );

    #[test]
    fn shell_renderer_menu_dtor_boundary() {
        fakes::boundary(
            old_shell_renderer_menu_dtor,
            new_shell_renderer_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_fbc0),
        );
    }

    // --- ShadowMenu_dtor. --------------------------------------------------------------------
    // Straight line (11 item calls, then the page call): every seed reaches all 12 calls.

    pair_void!(
        old_shadow_menu_dtor,
        new_shadow_menu_dtor,
        ssx3_ee::s06::f_0024fd00__generated,
        a_shadow_menu_dtor
    );

    #[test]
    fn shadow_menu_dtor_boundary() {
        fakes::boundary(
            old_shadow_menu_dtor,
            new_shadow_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_fd00),
        );
    }

    // --- SnowSurfaceMenu_dtor. ---------------------------------------------------------------
    // Straight line (9 item calls, then the page call): every seed reaches all 10 calls.

    pair_void!(
        old_snow_surface_menu_dtor,
        new_snow_surface_menu_dtor,
        ssx3_ee::s06::f_0024fe00__generated,
        a_snow_surface_menu_dtor
    );

    #[test]
    fn snow_surface_menu_dtor_boundary() {
        fakes::boundary(
            old_snow_surface_menu_dtor,
            new_snow_surface_menu_dtor,
            16,
            &|c, seed| setup(c, seed, 0x0024_fe00),
        );
    }
}
