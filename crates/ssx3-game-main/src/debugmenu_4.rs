//! `debugmenu_4` (main): the camera-splash debug menu page constructor
//! (`cSplashTogglesMenu::cSplashTogglesMenu`, 0x0024bf60) from
//! `src/main/debugmenu.cpp`.
//!
//! Straight-line constructor: the menu page base (`MenuSysPage_ctor`), the
//! splash v-table at `self + 0x12c`, the null title item and the spacer item,
//! the 56 splash toggle items (int, float and colour), then all 58 items
//! inserted into the page with index -1. Returns the whole incoming `self`.
//!
//! The item addresses the generated body stashes in its guest-stack frame are
//! Rust locals here; the guest `cSplashTogglesMenu` object stays in guest RAM
//! and is reached through the named offsets below. Calls to code that is still
//! register-level go by address with whole 64-bit argument lanes: int items
//! pass their bounds and label in `t0`/`t1`, float items pass their bounds in
//! `f12`/`f13`, and `MenuSysPage_ctor`/`MenuSysPage_InsertItem` receive the
//! whole 64-bit incoming `self`.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved
//! registers, the private stack slots the old body writes item addresses into,
//! and stale argument lanes for callees that ignore them. Kernel services:
//! none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MenuSysPage_ctor(page)` (0x002caa58).
const MENU_PAGE_CTOR: u32 = 0x002c_aa58;
/// `cNullMenuItem_ctor(item, label)` (0x002cd2a0).
const NULL_MENU_ITEM_CTOR: u32 = 0x002c_d2a0;
/// `cSpaceMenuItem_ctor(item, height)` (0x002cd350).
const SPACE_MENU_ITEM_CTOR: u32 = 0x002c_d350;
/// `cIntMenuItem_ctor(item, index, &var, min, max, label)` (0x002cd8f8).
const INT_MENU_ITEM_CTOR: u32 = 0x002c_d8f8;
/// `cFloatMenuItem_ctor(item, index, &var, min, max, label)` (0x002cdce8).
const FLOAT_MENU_ITEM_CTOR: u32 = 0x002c_dce8;
/// `cARGBMenuItem_ctor(item, index, label, colour)` (0x002d02b0).
const ARGB_MENU_ITEM_CTOR: u32 = 0x002d_02b0;
/// `MenuSysPage_InsertItem(page, item, index)` (0x002cbcc8).
const MENU_PAGE_INSERT_ITEM: u32 = 0x002c_bcc8;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `cSplashTogglesMenu` v-table pointer stored at `self + 0x12c`.
const SPLASH_TOGGLES_VTABLE: u32 = 0x0047_f7b8;
const SPLASH_VTABLE_OFFSET: u32 = 0x12c;

/// The title (`cNullMenuItem`) and spacer (`cSpaceMenuItem`) items in the page.
const SPLASH_TITLE_OFFSET: u32 = 0x130;
const SPLASH_TITLE_LABEL: u64 = 0x0047_eee0;
const SPLASH_SPACE_OFFSET: u32 = 0x14c;
const SPLASH_SPACE_HEIGHT: u64 = 0x28;

/// Float bit patterns passed as `f12`/`f13` to `cFloatMenuItem_ctor`.
const F_0: u32 = 0x0000_0000;
const F_1: u32 = 0x3f80_0000;
const F_10: u32 = 0x4120_0000;
const F_40: u32 = 0x4220_0000;
const F_100: u32 = 0x42c8_0000;
const F_120: u32 = 0x42f0_0000;
const F_720: u32 = 0x4434_0000;
const F_2000: u32 = 0x44fa_0000;
const F_NEG10: u32 = 0xc120_0000;

/// One item of `cSplashTogglesMenu`, in constructor and page-insert order.
#[derive(Clone, Copy)]
enum SplashCtor {
    Int {
        index: u32,
        var: u32,
        min: u32,
        max: u32,
        label: u32,
    },
    Float {
        index: u32,
        var: u32,
        min: u32,
        max: u32,
        label: u32,
    },
    Argb {
        index: u32,
        label: u32,
        colour: u32,
    },
}

#[derive(Clone, Copy)]
struct SplashItem {
    offset: u32,
    ctor: SplashCtor,
}

const fn int_item(offset: u32, index: u32, var: u32, min: u32, max: u32, label: u32) -> SplashItem {
    SplashItem {
        offset,
        ctor: SplashCtor::Int {
            index,
            var,
            min,
            max,
            label,
        },
    }
}

const fn float_item(
    offset: u32,
    index: u32,
    var: u32,
    min: u32,
    max: u32,
    label: u32,
) -> SplashItem {
    SplashItem {
        offset,
        ctor: SplashCtor::Float {
            index,
            var,
            min,
            max,
            label,
        },
    }
}

const fn argb_item(offset: u32, index: u32, label: u32, colour: u32) -> SplashItem {
    SplashItem {
        offset,
        ctor: SplashCtor::Argb {
            index,
            label,
            colour,
        },
    }
}

/// The 56 splash toggle items (items 0..=55 of the constructor calls), in order.
static SPLASH_ITEMS: [SplashItem; 56] = [
    // Enable
    int_item(0x164, 0, 0x115c, 0, 1, 0x004a_2d30),
    // Render
    int_item(0x194, 1, 0x1160, 0, 1, 0x004a_2da0),
    // NumDrops
    int_item(0x1c4, 2, 0x1164, 1, 30, 0x0047_eef8),
    // NumIceCrystals
    int_item(0x1f4, 3, 0x1168, 1, 30, 0x0047_ef08),
    // PercentageIceCrystal
    float_item(0x224, 4, 0x116c, F_0, F_1, 0x0047_ef18),
    // PercentageIceCrystalSpawnChance
    float_item(0x258, 5, 0x1170, F_0, F_1, 0x0047_ef30),
    // IceCrystalMinGrouping
    int_item(0x28c, 6, 0x1174, 1, 10, 0x0047_ef50),
    // IceCrystalMaxGrouping
    int_item(0x2bc, 7, 0x1178, 1, 10, 0x0047_ef70),
    // MaxSpawnPerCrystal
    int_item(0x2ec, 8, 0x117c, 1, 10, 0x0047_ef90),
    // FarthestImpactDistance
    float_item(0x31c, 9, 0x1180, F_0, F_2000, 0x0047_efa8),
    // LowestImpactIntensity
    float_item(0x350, 10, 0x1184, F_0, F_120, 0x0047_efc8),
    // MinimumSnowfallForImpacts
    float_item(0x384, 11, 0x1188, F_0, F_10, 0x0047_efe0),
    // ImpactMultiplier
    float_item(0x3b8, 12, 0x118c, F_0, F_10, 0x0047_f000),
    // LowestSnowfallAmount
    float_item(0x3ec, 13, 0x1190, F_0, F_10, 0x0047_f018),
    // SnowfallMultiplier
    float_item(0x420, 14, 0x1194, F_0, F_10, 0x0047_f030),
    // MinVelocityForPushoff
    float_item(0x454, 15, 0x1198, F_0, F_10, 0x0047_f048),
    // DropMinLifeSpan
    float_item(0x488, 16, 0x119c, F_0, F_100, 0x0047_f068),
    // DropMaxLifeSpan
    float_item(0x4bc, 17, 0x11a0, F_0, F_100, 0x0047_f080),
    // DropMinSize
    float_item(0x4f0, 18, 0x11a4, F_0, F_40, 0x0047_f098),
    // DropMaxSize
    float_item(0x524, 19, 0x11a8, F_0, F_40, 0x0047_f0a8),
    // DropMaxWidthHeightDifference
    float_item(0x558, 20, 0x11ac, F_0, F_10, 0x0047_f0b8),
    // DropMinVelocityJiggleX
    float_item(0x58c, 21, 0x11b0, F_NEG10, F_10, 0x0047_f0e0),
    // DropMaxVelocityJiggleX
    float_item(0x5c0, 22, 0x11b4, F_NEG10, F_10, 0x0047_f100),
    // DropMinVelocityJiggleY
    float_item(0x5f4, 23, 0x11b8, F_NEG10, F_10, 0x0047_f120),
    // DropMaxVelocityJiggleY
    float_item(0x628, 24, 0x11bc, F_NEG10, F_10, 0x0047_f140),
    // DropMinSizeGrowth
    float_item(0x65c, 25, 0x11c0, F_NEG10, F_10, 0x0047_f160),
    // DropMaxSizeGrowth
    float_item(0x690, 26, 0x11c4, F_NEG10, F_10, 0x0047_f178),
    // DropMinPushOffSpeed
    float_item(0x6c4, 27, 0x11c8, F_0, F_10, 0x0047_f190),
    // DropMaxPushOffSpeed
    float_item(0x6f8, 28, 0x11cc, F_0, F_10, 0x0047_f1a8),
    // DropMaxVelocity
    float_item(0x72c, 29, 0x11d0, F_0, F_100, 0x0047_f1c0),
    // DropMinVelocityUsage
    float_item(0x760, 30, 0x11d4, F_0, F_10, 0x0047_f1d8),
    // DropMaxVelocityUsage
    float_item(0x794, 31, 0x11d8, F_0, F_10, 0x0047_f1f0),
    // DropMaxRotationChange
    float_item(0x7c8, 32, 0x11dc, F_0, F_720, 0x0047_f208),
    // DropTintMin
    argb_item(0x7fc, 33, 0x0047_f230, 0x0050_46e0),
    // DropTintMax
    argb_item(0xe58, 34, 0x0047_f240, 0x0050_46f0),
    // CrystalGroupSpacingX
    float_item(0x14b4, 35, 0x11e0, F_0, F_100, 0x0047_f250),
    // CrystalGroupSpacingY
    float_item(0x14e8, 36, 0x11e4, F_0, F_100, 0x0047_f268),
    // CrystalMinLifeSpan
    float_item(0x151c, 37, 0x11e8, F_0, F_100, 0x0047_f280),
    // CrystalMaxLifeSpan
    float_item(0x1550, 38, 0x11ec, F_0, F_100, 0x0047_f298),
    // CrystalMinSize
    float_item(0x1584, 39, 0x11f0, F_0, F_40, 0x0047_f2b0),
    // CrystalMaxSize
    float_item(0x15b8, 40, 0x11f4, F_0, F_40, 0x0047_f2c8),
    // CrystalMaxWidthHeightDifference
    float_item(0x15ec, 41, 0x11f8, F_0, F_10, 0x0047_f2e0),
    // CrystalMinVelocityJiggleX
    float_item(0x1620, 42, 0x11fc, F_NEG10, F_10, 0x0047_f308),
    // CrystalMaxVelocityJiggleX
    float_item(0x1654, 43, 0x1200, F_NEG10, F_10, 0x0047_f328),
    // CrystalMinVelocityJiggleY
    float_item(0x1688, 44, 0x1204, F_NEG10, F_10, 0x0047_f348),
    // CrystalMaxVelocityJiggleY
    float_item(0x16bc, 45, 0x1208, F_NEG10, F_10, 0x0047_f368),
    // CrystalMinJiggleTime
    float_item(0x16f0, 46, 0x120c, F_0, F_10, 0x0047_f388),
    // CrystalMaxJiggleTime
    float_item(0x1724, 47, 0x1210, F_0, F_10, 0x0047_f3b8),
    // CrystalMinSizeGrowth
    float_item(0x1758, 48, 0x1214, F_NEG10, F_10, 0x0047_f3e8),
    // CrystalMaxSizeGrowth
    float_item(0x178c, 49, 0x1218, F_NEG10, F_10, 0x0047_f400),
    // CrystalMinPushOffSpeed
    float_item(0x17c0, 50, 0x121c, F_0, F_10, 0x0047_f418),
    // CrystalMaxPushOffSpeed
    float_item(0x17f4, 51, 0x1220, F_0, F_10, 0x0047_f438),
    // CrystalMaxVelocity
    float_item(0x1828, 52, 0x1224, F_0, F_100, 0x0047_f458),
    // CrystalMaxRotationChange
    float_item(0x185c, 53, 0x1228, F_0, F_720, 0x0047_f208),
    // CrystalTintMin
    argb_item(0x1890, 54, 0x0047_f478, 0x0050_4700),
    // CrystalTintMax
    argb_item(0x1eec, 55, 0x0047_f490, 0x0050_4710),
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

/// `self + off` as the sign-extended 32-bit item pointer the old body passes.
fn item_addr(this: u32, offset: u32) -> u64 {
    sx(this.wrapping_add(offset))
}

/// `gp + off` as the sign-extended 32-bit variable pointer the old body passes.
fn gp_addr(c: &Cpu, offset: u32) -> u64 {
    sx((c.g[GP][0] as u32).wrapping_add(offset))
}

// --- CameraSplashMenu_ctor (0x0024bf60). -------------------------------------------------------

/// `cSplashTogglesMenu* cSplashTogglesMenu::cSplashTogglesMenu(this)` (0x0024bf60): construct
/// the debug menu page in `this`, install the splash v-table, build the title, spacer and 56
/// toggle items, insert all 58 into the page with index -1 and return the whole incoming
/// `this`.
pub fn splash_toggles_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let base = this as u32;
    call_full(c, MENU_PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(
        base.wrapping_add(SPLASH_VTABLE_OFFSET),
        sx(SPLASH_TOGGLES_VTABLE),
    );
    call_full(
        c,
        NULL_MENU_ITEM_CTOR,
        [
            item_addr(base, SPLASH_TITLE_OFFSET),
            SPLASH_TITLE_LABEL,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        SPACE_MENU_ITEM_CTOR,
        [
            item_addr(base, SPLASH_SPACE_OFFSET),
            SPLASH_SPACE_HEIGHT,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    for item in SPLASH_ITEMS.iter() {
        let a0 = item_addr(base, item.offset);
        match item.ctor {
            SplashCtor::Int {
                index,
                var,
                min,
                max,
                label,
            } => {
                call_full(
                    c,
                    INT_MENU_ITEM_CTOR,
                    [
                        a0,
                        index as u64,
                        gp_addr(c, var),
                        min as u64,
                        max as u64,
                        label as u64,
                        0,
                        0,
                    ],
                )?;
            }
            SplashCtor::Float {
                index,
                var,
                min,
                max,
                label,
            } => {
                c.f[12] = min;
                c.f[13] = max;
                call_full(
                    c,
                    FLOAT_MENU_ITEM_CTOR,
                    [a0, index as u64, gp_addr(c, var), label as u64, 0, 0, 0, 0],
                )?;
            }
            SplashCtor::Argb {
                index,
                label,
                colour,
            } => {
                call_full(
                    c,
                    ARGB_MENU_ITEM_CTOR,
                    [a0, index as u64, label as u64, colour as u64, 0, 0, 0, 0],
                )?;
            }
        }
    }
    for offset in [SPLASH_TITLE_OFFSET, SPLASH_SPACE_OFFSET]
        .into_iter()
        .chain(SPLASH_ITEMS.iter().map(|item| item.offset))
    {
        call_full(
            c,
            MENU_PAGE_INSERT_ITEM,
            [this, item_addr(base, offset), u64::MAX, 0, 0, 0, 0, 0],
        )?;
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

fn a_splash_toggles_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = splash_toggles_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0024_bf60,
    a_splash_toggles_menu_ctor,
    "CameraSplashMenu_ctor",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_4`).
    const GATE: u32 = DATA + 0x3340;
    const MAGIC: u32 = 0x5e24_0005;

    /// Fixture range for this module: `DATA + 0x800000 .. 0x840000`.
    const FIXTURE: u32 = DATA + 0x80_0000;
    const RESULT: u32 = FIXTURE;
    const SELF: u32 = FIXTURE + 0x1000;
    /// Per-call `(t0, t1)` journal of `cIntMenuItem_ctor`, written by its fake.
    const JOURNAL: u32 = FIXTURE + 0x2000;
    const JOURNAL_COUNT: u32 = FIXTURE + 0x3000;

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

    fn clobber(c: &mut Cpu) {
        for r in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
        c.f[12] = 0xdead_f00d;
        c.f[13] = 0xdead_f00e;
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! fake {
        ($name:ident, $generated:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::s09::$generated);
                }
                $body
                clobber($c);
                $c.g[V0][0] = 0;
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    fake!(fake_menu_page_ctor, f_002caa58__generated, |_c| {});
    fake!(fake_null_menu_item_ctor, f_002cd2a0__generated, |_c| {});
    fake!(fake_space_menu_item_ctor, f_002cd350__generated, |_c| {});
    fake!(fake_float_menu_item_ctor, f_002cdce8__generated, |_c| {});
    fake!(fake_argb_menu_item_ctor, f_002d02b0__generated, |_c| {});
    fake!(fake_menu_page_insert_item, f_002cbcc8__generated, |_c| {});
    fake!(fake_int_menu_item_ctor, f_002cd8f8__generated, |c| {
        let n = c.bus.read32(JOURNAL_COUNT);
        assert!(n < 64, "int menu item journal overflow");
        let at = JOURNAL + 16 * n;
        c.bus.write64(at, c.g[T0][0]);
        c.bus.write64(at + 8, c.g[T1][0]);
        c.bus.write32(JOURNAL_COUNT, n + 1);
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA58),
                fake_menu_page_ctor,
                prev_cell(fake_menu_page_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD2A0),
                fake_null_menu_item_ctor,
                prev_cell(fake_null_menu_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD350),
                fake_space_menu_item_ctor,
                prev_cell(fake_space_menu_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD8F8),
                fake_int_menu_item_ctor,
                prev_cell(fake_int_menu_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CDCE8),
                fake_float_menu_item_ctor,
                prev_cell(fake_float_menu_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D02B0),
                fake_argb_menu_item_ctor,
                prev_cell(fake_argb_menu_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBCC8),
                fake_menu_page_insert_item,
                prev_cell(fake_menu_page_insert_item),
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

    // --- CameraSplashMenu_ctor (0x24bf60). -----------------------------------------------------
    // Straight line (no branches): page base constructor with the whole incoming self; splash
    // v-table store; null title and spacer; 56 item constructors (int bounds/label in t0/t1
    // journaled to RAM, float bounds in f12/f13, colour labels); 58 page inserts with index -1;
    // whole incoming self returned. The fixture varies self's high 32 bits, the incoming junk
    // lanes and the gp-relative variable targets.

    pair!(
        old_splash_toggles_menu_ctor,
        new_splash_toggles_menu_ctor,
        ssx3_ee::s06::f_0024bf60__generated,
        a_splash_toggles_menu_ctor
    );

    #[test]
    fn splash_toggles_menu_ctor_boundary() {
        fakes::boundary(
            old_splash_toggles_menu_ctor,
            new_splash_toggles_menu_ctor,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0024_bf60, 0);
                c.pc = 0x0024_bf60;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                put64(c, RESULT, 0);
                put32(c, JOURNAL_COUNT, 0);
                fill(c, &mut r, SELF, 0x200 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                arm(c);
            },
        );
    }
}
