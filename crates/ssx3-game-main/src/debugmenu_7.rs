//! `debugmenu_7` (main), native: the screen-tint debug menu constructor (`ScreenTintMenu_ctor`).
//!
//! The menu object keeps its guest layout (`cScreenTintMenu`): its v-table word at `+0x12c` and
//! the 42 item sub-objects at the named byte offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated body's. Item addresses are Rust locals
//! (the old body stashed them in stack slots and s-registers); the page constructor, v-table
//! store, title, spacer, 40 int/float item constructors and 42 insert calls run in the old order.
//!
//! Floats: the old body only copies constant bit patterns into `f12`/`f13` (`0.0` and `1.0`/`2.0`)
//! for the float-item constructors; there is no float arithmetic, so the native body sets the
//! same plain IEEE bit constants (no PS2 float helper is needed). The calls that are not float
//! constructors leave `f12`/`f13` as the previous call left them, as the old body does.
//! Not reproduced on purpose: cycle charges, the guest stack frame, saved registers, the
//! item-address stack slots/s-registers, stale argument lanes for callees that ignore them, and
//! FPU register leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MenuSysPage_ctor(this)` (0x2caa58).
const PAGE_CTOR: u32 = 0x002c_aa58;
/// `MenuSysLabelItem_ctor(this, name)` (0x2cd2a0, `cNullMenuItem`).
const LABEL_ITEM_CTOR: u32 = 0x002c_d2a0;
/// `MenuSysSpacerItem_ctor(this, height)` (0x2cd350).
const SPACER_ITEM_CTOR: u32 = 0x002c_d350;
/// `MenuSysIntItem_ctor(this, index, &var, min, max, label)` (0x2cd8f8).
const INT_ITEM_CTOR: u32 = 0x002c_d8f8;
/// `MenuSysFloatItem_ctor(this, index, &var, label, min, max)` (0x2cdce8).
const FLOAT_ITEM_CTOR: u32 = 0x002c_dce8;
/// `MenuSysPage_InsertItem(this, item, -1)` (0x2cbcc8).
const PAGE_INSERT_ITEM: u32 = 0x002c_bcc8;

// --- Guest data, constants and offsets. --------------------------------------------------------

/// `D_0047FA20`: the `cScreenTintMenu` v-table stored at `this + 0x12c`.
const SCREEN_TINT_VTABLE: u32 = 0x0047_fa20;
/// Title label (`D_0047E680`, "Screen Tint Menu").
const TITLE_LABEL: u32 = 0x0047_e680;
/// Spacer height passed to `MenuSysSpacerItem_ctor`.
const SPACER_HEIGHT: u32 = 0x28;

/// `cScreenTintMenu` fields.
const MENU_VTABLE: u32 = 0x12c;

/// Item sub-object offsets, in construction and insertion order.
const ITEM_TITLE: u32 = 0x130;
const ITEM_SPACER: u32 = 0x14c;
const ITEM_ENABLE: u32 = 0x164;
const ITEM_OVERRIDE_WP: u32 = 0x194;
const ITEM_DISPLAY_VALUES: u32 = 0x1c4;
const ITEM_COLOUR_R: u32 = 0x1f4;
const ITEM_COLOUR_G: u32 = 0x228;
const ITEM_COLOUR_B: u32 = 0x25c;
const ITEM_FILL_R: u32 = 0x290;
const ITEM_FILL_G: u32 = 0x2c4;
const ITEM_FILL_B: u32 = 0x2f8;
const ITEM_XN_COLOUR_R: u32 = 0x32c;
const ITEM_XN_COLOUR_G: u32 = 0x360;
const ITEM_XN_COLOUR_B: u32 = 0x394;
const ITEM_XN_LERP: u32 = 0x3c8;
const ITEM_LIGHTNING_ENABLE: u32 = 0x3fc;
const ITEM_FRAME_ID: u32 = 0x42c;
const ITEM_LIGHTNING_CHANCE: u32 = 0x45c;
const ITEM_LIGHTNING_FADE_IN: u32 = 0x490;
const ITEM_LIGHTNING_FADE_OUT: u32 = 0x4c0;
const ITEM_LIGHTNING_FADE_IN2: u32 = 0x4f0;
const ITEM_LIGHTNING_FADE_IN3: u32 = 0x520;
const ITEM_LIGHTNING_SCALE: u32 = 0x550;
const ITEM_LIGHTNING_SCALE2: u32 = 0x584;
const ITEM_LIGHTNING_SCALE3: u32 = 0x5b8;
const ITEM_LIGHTNING_COLOUR_R: u32 = 0x5ec;
const ITEM_LIGHTNING_COLOUR_G: u32 = 0x620;
const ITEM_LIGHTNING_COLOUR_B: u32 = 0x654;
const ITEM_LIGHTNING_COLOUR2_R: u32 = 0x688;
const ITEM_LIGHTNING_COLOUR2_G: u32 = 0x6bc;
const ITEM_LIGHTNING_COLOUR2_B: u32 = 0x6f0;
const ITEM_LIGHTNING_COLOUR3_R: u32 = 0x724;
const ITEM_LIGHTNING_COLOUR3_G: u32 = 0x758;
const ITEM_LIGHTNING_COLOUR3_B: u32 = 0x78c;
const ITEM_GAMMA_ENABLE: u32 = 0x7c0;
const ITEM_GAMMA_POWER: u32 = 0x7f0;
const ITEM_GAMMA_COLOUR_R: u32 = 0x824;
const ITEM_GAMMA_COLOUR_G: u32 = 0x858;
const ITEM_GAMMA_COLOUR_B: u32 = 0x88c;
const ITEM_GAMMA_FILL_R: u32 = 0x8c0;
const ITEM_GAMMA_FILL_G: u32 = 0x8f4;
const ITEM_GAMMA_FILL_B: u32 = 0x928;

/// Float bit patterns moved into `f12` (minimum) and `f13` (maximum).
const F32_ZERO: u32 = 0x0000_0000;
const F32_ONE: u32 = 0x3f80_0000;
const F32_TWO: u32 = 0x4000_0000;

/// One of the 40 configured items (item indices 0..=39), in constructor order.
#[derive(Clone, Copy)]
enum ItemKind {
    Int { min: u64, max: u64, label: u32 },
    Float { label: u32, max_bits: u32 },
}

struct ItemDef {
    offset: u32,
    var_gp: u32,
    kind: ItemKind,
}

const ITEMS: [ItemDef; 40] = [
    // Enable (int 0..1).
    ItemDef {
        offset: ITEM_ENABLE,
        var_gp: 0x14e8,
        kind: ItemKind::Int {
            min: 0,
            max: 1,
            label: 0x004a_2d30,
        },
    },
    // Override world painter (int 0..1).
    ItemDef {
        offset: ITEM_OVERRIDE_WP,
        var_gp: 0x14ec,
        kind: ItemKind::Int {
            min: 0,
            max: 1,
            label: 0x0047_e238,
        },
    },
    // Display values (int 0..1).
    ItemDef {
        offset: ITEM_DISPLAY_VALUES,
        var_gp: 0x14f0,
        kind: ItemKind::Int {
            min: 0,
            max: 1,
            label: 0x0047_e698,
        },
    },
    // Tint red (float 0..2).
    ItemDef {
        offset: ITEM_COLOUR_R,
        var_gp: 0x14f4,
        kind: ItemKind::Float {
            label: 0x0047_e6a8,
            max_bits: F32_TWO,
        },
    },
    // Tint green (float 0..2).
    ItemDef {
        offset: ITEM_COLOUR_G,
        var_gp: 0x14f8,
        kind: ItemKind::Float {
            label: 0x0047_e6b8,
            max_bits: F32_TWO,
        },
    },
    // Tint blue (float 0..2).
    ItemDef {
        offset: ITEM_COLOUR_B,
        var_gp: 0x14fc,
        kind: ItemKind::Float {
            label: 0x0047_e6c8,
            max_bits: F32_TWO,
        },
    },
    // Fill red (float 0..1).
    ItemDef {
        offset: ITEM_FILL_R,
        var_gp: 0x1500,
        kind: ItemKind::Float {
            label: 0x0047_e6d8,
            max_bits: F32_ONE,
        },
    },
    // Fill green (float 0..1).
    ItemDef {
        offset: ITEM_FILL_G,
        var_gp: 0x1504,
        kind: ItemKind::Float {
            label: 0x0047_e6e8,
            max_bits: F32_ONE,
        },
    },
    // Fill blue (float 0..1).
    ItemDef {
        offset: ITEM_FILL_B,
        var_gp: 0x1508,
        kind: ItemKind::Float {
            label: 0x0047_e6f8,
            max_bits: F32_ONE,
        },
    },
    // XN tint red (float 0..2).
    ItemDef {
        offset: ITEM_XN_COLOUR_R,
        var_gp: 0x150c,
        kind: ItemKind::Float {
            label: 0x0047_e708,
            max_bits: F32_TWO,
        },
    },
    // XN tint green (float 0..2).
    ItemDef {
        offset: ITEM_XN_COLOUR_G,
        var_gp: 0x1510,
        kind: ItemKind::Float {
            label: 0x0047_e718,
            max_bits: F32_TWO,
        },
    },
    // XN tint blue (float 0..2).
    ItemDef {
        offset: ITEM_XN_COLOUR_B,
        var_gp: 0x1514,
        kind: ItemKind::Float {
            label: 0x0047_e728,
            max_bits: F32_TWO,
        },
    },
    // XN lerp (float 0..2).
    ItemDef {
        offset: ITEM_XN_LERP,
        var_gp: 0x1518,
        kind: ItemKind::Float {
            label: 0x004a_2d58,
            max_bits: F32_TWO,
        },
    },
    // Enable lightning (int 0..1).
    ItemDef {
        offset: ITEM_LIGHTNING_ENABLE,
        var_gp: 0x151c,
        kind: ItemKind::Int {
            min: 0,
            max: 1,
            label: 0x0047_e738,
        },
    },
    // Frame id (int -1..1000).
    ItemDef {
        offset: ITEM_FRAME_ID,
        var_gp: 0x1520,
        kind: ItemKind::Int {
            min: u64::MAX,
            max: 1000,
            label: 0x0047_e750,
        },
    },
    // Lightning chance (float 0..1).
    ItemDef {
        offset: ITEM_LIGHTNING_CHANCE,
        var_gp: 0x1524,
        kind: ItemKind::Float {
            label: 0x0047_e760,
            max_bits: F32_ONE,
        },
    },
    // Flash fade in (int 0..600).
    ItemDef {
        offset: ITEM_LIGHTNING_FADE_IN,
        var_gp: 0x1528,
        kind: ItemKind::Int {
            min: 0,
            max: 600,
            label: 0x0047_e778,
        },
    },
    // Flash sustain (int 0..600).
    ItemDef {
        offset: ITEM_LIGHTNING_FADE_OUT,
        var_gp: 0x152c,
        kind: ItemKind::Int {
            min: 0,
            max: 600,
            label: 0x0047_e788,
        },
    },
    // Inverse duration (int 0..600).
    ItemDef {
        offset: ITEM_LIGHTNING_FADE_IN2,
        var_gp: 0x1530,
        kind: ItemKind::Int {
            min: 0,
            max: 600,
            label: 0x0047_e798,
        },
    },
    // Recover fade in (int 0..600).
    ItemDef {
        offset: ITEM_LIGHTNING_FADE_IN3,
        var_gp: 0x1534,
        kind: ItemKind::Int {
            min: 0,
            max: 600,
            label: 0x0047_e7b0,
        },
    },
    // Flash scale (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_SCALE,
        var_gp: 0x1538,
        kind: ItemKind::Float {
            label: 0x0047_e7c0,
            max_bits: F32_TWO,
        },
    },
    // Inverse scale (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_SCALE2,
        var_gp: 0x153c,
        kind: ItemKind::Float {
            label: 0x0047_e7d0,
            max_bits: F32_TWO,
        },
    },
    // Recover scale (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_SCALE3,
        var_gp: 0x1540,
        kind: ItemKind::Float {
            label: 0x0047_e7e0,
            max_bits: F32_TWO,
        },
    },
    // Flash tint red (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_COLOUR_R,
        var_gp: 0x1544,
        kind: ItemKind::Float {
            label: 0x0047_e7f0,
            max_bits: F32_TWO,
        },
    },
    // Flash tint green (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_COLOUR_G,
        var_gp: 0x1548,
        kind: ItemKind::Float {
            label: 0x0047_e800,
            max_bits: F32_TWO,
        },
    },
    // Flash tint blue (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_COLOUR_B,
        var_gp: 0x154c,
        kind: ItemKind::Float {
            label: 0x0047_e818,
            max_bits: F32_TWO,
        },
    },
    // Inverse tint red (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_COLOUR2_R,
        var_gp: 0x1550,
        kind: ItemKind::Float {
            label: 0x0047_e828,
            max_bits: F32_TWO,
        },
    },
    // Inverse tint green (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_COLOUR2_G,
        var_gp: 0x1554,
        kind: ItemKind::Float {
            label: 0x0047_e840,
            max_bits: F32_TWO,
        },
    },
    // Inverse tint blue (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_COLOUR2_B,
        var_gp: 0x1558,
        kind: ItemKind::Float {
            label: 0x0047_e858,
            max_bits: F32_TWO,
        },
    },
    // Recover tint red (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_COLOUR3_R,
        var_gp: 0x155c,
        kind: ItemKind::Float {
            label: 0x0047_e870,
            max_bits: F32_TWO,
        },
    },
    // Recover tint green (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_COLOUR3_G,
        var_gp: 0x1560,
        kind: ItemKind::Float {
            label: 0x0047_e888,
            max_bits: F32_TWO,
        },
    },
    // Recover tint blue (float 0..2).
    ItemDef {
        offset: ITEM_LIGHTNING_COLOUR3_B,
        var_gp: 0x1564,
        kind: ItemKind::Float {
            label: 0x0047_e8a0,
            max_bits: F32_TWO,
        },
    },
    // Gamma enable (int 0..1).
    ItemDef {
        offset: ITEM_GAMMA_ENABLE,
        var_gp: 0x1568,
        kind: ItemKind::Int {
            min: 0,
            max: 1,
            label: 0x0047_e8b8,
        },
    },
    // Gamma power (float 0..2).
    ItemDef {
        offset: ITEM_GAMMA_POWER,
        var_gp: 0x156c,
        kind: ItemKind::Float {
            label: 0x0047_e8c8,
            max_bits: F32_TWO,
        },
    },
    // Gamma tint red (float 0..2).
    ItemDef {
        offset: ITEM_GAMMA_COLOUR_R,
        var_gp: 0x1570,
        kind: ItemKind::Float {
            label: 0x0047_e8d8,
            max_bits: F32_TWO,
        },
    },
    // Gamma tint green (float 0..2).
    ItemDef {
        offset: ITEM_GAMMA_COLOUR_G,
        var_gp: 0x1574,
        kind: ItemKind::Float {
            label: 0x0047_e8e8,
            max_bits: F32_TWO,
        },
    },
    // Gamma tint blue (float 0..2).
    ItemDef {
        offset: ITEM_GAMMA_COLOUR_B,
        var_gp: 0x1578,
        kind: ItemKind::Float {
            label: 0x0047_e900,
            max_bits: F32_TWO,
        },
    },
    // Gamma fill red (float 0..1).
    ItemDef {
        offset: ITEM_GAMMA_FILL_R,
        var_gp: 0x157c,
        kind: ItemKind::Float {
            label: 0x0047_e910,
            max_bits: F32_ONE,
        },
    },
    // Gamma fill green (float 0..1).
    ItemDef {
        offset: ITEM_GAMMA_FILL_G,
        var_gp: 0x1580,
        kind: ItemKind::Float {
            label: 0x0047_e920,
            max_bits: F32_ONE,
        },
    },
    // Gamma fill blue (float 0..1).
    ItemDef {
        offset: ITEM_GAMMA_FILL_B,
        var_gp: 0x1584,
        kind: ItemKind::Float {
            label: 0x0047_e938,
            max_bits: F32_ONE,
        },
    },
];

// --- Helpers. ----------------------------------------------------------------------------------

/// `this + offset` as the generated code computes item addresses (wrapping 32-bit add,
/// sign-extended to the full register).
#[inline]
fn item_addr(this: u32, offset: u32) -> u64 {
    sx(this.wrapping_add(offset))
}

/// `gp + offset` as the generated code computes the variable pointers (32-bit add,
/// sign-extended).
#[inline]
fn gp_addr(c: &Cpu, offset: u32) -> u64 {
    sx((c.g[GP][0] as u32).wrapping_add(offset))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- ScreenTintMenu_ctor (0x0024a228). ---------------------------------------------------------

/// `cScreenTintMenu* cScreenTintMenu_cScreenTintMenu(cScreenTintMenu* self)` (0x0024a228):
/// construct the page, install the screen-tint v-table, build the title label and spacer, build
/// the 40 int/float items bound to their `gp` variables, and insert all 42 items in order with
/// index -1. Returns the whole incoming `self`.
pub fn screen_tint_menu_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;

    // MenuSysPage_ctor(this).
    call_full(c, PAGE_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(
        this.wrapping_add(MENU_VTABLE),
        sx(SCREEN_TINT_VTABLE) as u64,
    );

    // Title: a null item named "Screen Tint Menu".
    call_full(
        c,
        LABEL_ITEM_CTOR,
        [
            item_addr(this, ITEM_TITLE),
            sx(TITLE_LABEL) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // Spacer: height 40.
    call_full(
        c,
        SPACER_ITEM_CTOR,
        [
            item_addr(this, ITEM_SPACER),
            sx(SPACER_HEIGHT) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // Int and float items, item indices 0..=39.
    for (index, def) in ITEMS.iter().enumerate() {
        let item = item_addr(this, def.offset);
        let var = gp_addr(c, def.var_gp);
        match def.kind {
            ItemKind::Int { min, max, label } => {
                call_full(
                    c,
                    INT_ITEM_CTOR,
                    [item, index as u64, var, min, max, sx(label) as u64, 0, 0],
                )?;
            }
            ItemKind::Float { label, max_bits } => {
                c.f[12] = F32_ZERO;
                c.f[13] = max_bits;
                call_full(
                    c,
                    FLOAT_ITEM_CTOR,
                    [item, index as u64, var, sx(label) as u64, 0, 0, 0, 0],
                )?;
            }
        }
    }

    // Insert all 42 items into the page with index -1, in construction order.
    call_full(
        c,
        PAGE_INSERT_ITEM,
        [
            this_full,
            item_addr(this, ITEM_TITLE),
            u64::MAX,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        PAGE_INSERT_ITEM,
        [
            this_full,
            item_addr(this, ITEM_SPACER),
            u64::MAX,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    for def in ITEMS.iter() {
        call_full(
            c,
            PAGE_INSERT_ITEM,
            [
                this_full,
                item_addr(this, def.offset),
                u64::MAX,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }

    Ok(this_full)
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_screen_tint_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = screen_tint_menu_ctor(c, this);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0024_a228, a_screen_tint_menu_ctor, "ScreenTintMenu_ctor")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, T0, T1, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_7`).
    const GATE: u32 = DATA + 0x3370;
    const MAGIC: u32 = 0x5e24_0008;

    /// Private fixture range: DATA + 0x8c_0000 .. DATA + 0x90_0000.
    const FIX: u32 = DATA + 0x8c_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const UNWIND_AT: u32 = CFG;
    const CALL_COUNT: u32 = CFG + 4;
    const INT_COUNT: u32 = CFG + 8;
    const INT_JOURNAL: u32 = FIX + 0x200;
    const SELF: u32 = FIX + 0x2000;
    const ENTRY: u32 = 0x0024_a228;
    /// 1 page ctor + 1 label + 1 spacer + 40 item ctors + 42 insert calls.
    const TOTAL_CALLS: u32 = 85;

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.bus.write64(RESULT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(INT_COUNT, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn finish_fake(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        let n = c.bus.read32(CALL_COUNT);
        c.bus.write32(CALL_COUNT, n.wrapping_add(1));
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | (n << 4);
        }
    }

    macro_rules! gated {
        ($fake:ident, $target:expr, $generated:path) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), $generated);
                }
                finish_fake(c, $target);
            }
        };
    }

    gated!(
        fake_page_ctor,
        PAGE_CTOR,
        ssx3_ee::s09::f_002caa58__generated
    );
    gated!(
        fake_label_item_ctor,
        LABEL_ITEM_CTOR,
        ssx3_ee::s09::f_002cd2a0__generated
    );
    gated!(
        fake_spacer_item_ctor,
        SPACER_ITEM_CTOR,
        ssx3_ee::s09::f_002cd350__generated
    );
    gated!(
        fake_float_item_ctor,
        FLOAT_ITEM_CTOR,
        ssx3_ee::s09::f_002cdce8__generated
    );
    gated!(
        fake_page_insert_item,
        PAGE_INSERT_ITEM,
        ssx3_ee::s09::f_002cbcc8__generated
    );

    /// The int item constructor reads `t0` (max) and `t1` (label), which the call log does not
    /// carry: journal both words so a dropped lane shows in the RAM comparison.
    fn fake_int_item_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_int_item_ctor),
                ssx3_ee::s09::f_002cd8f8__generated,
            );
        }
        let n = c.bus.read32(INT_COUNT);
        let at = INT_JOURNAL + 16 * n;
        c.bus.write64(at, c.g[T0][0]);
        c.bus.write64(at + 8, c.g[T1][0]);
        c.bus.write32(INT_COUNT, n.wrapping_add(1));
        finish_fake(c, INT_ITEM_CTOR);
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
                fake_label_item_ctor,
                prev_cell(fake_label_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD350),
                fake_spacer_item_ctor,
                prev_cell(fake_spacer_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD8F8),
                fake_int_item_ctor,
                prev_cell(fake_int_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CDCE8),
                fake_float_item_ctor,
                prev_cell(fake_float_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBCC8),
                fake_page_insert_item,
                prev_cell(fake_page_insert_item),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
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

    // --- ScreenTintMenu_ctor (0x24a228). -------------------------------------------------------
    // Straight line (no conditional branches): page ctor, v-table store at self+0x12c, title,
    // spacer, 40 item constructors with indices 0..=39 (their offsets, gp variable pointers,
    // min/max bounds and t0/t1 journals), then all 42 insert calls with index -1. The whole
    // incoming self (high half zero, dead_beef, all ones and random) is forwarded to the page
    // ctor/insert calls and returned whole. Even seeds unwind at call index seed/2 (0..=84: every
    // call's unwind check); odd seeds run all 85 calls. Branches: every `pc != ret` early return
    // (all 85 call sites) and the complete path.

    pair!(
        old_screen_tint_menu_ctor,
        new_screen_tint_menu_ctor,
        ssx3_ee::s06::f_0024a228__generated,
        a_screen_tint_menu_ctor
    );

    #[test]
    fn screen_tint_menu_ctor_boundary() {
        fakes::boundary(
            old_screen_tint_menu_ctor,
            new_screen_tint_menu_ctor,
            170,
            &|c, seed| {
                let mut r = prepare(c, seed);
                fill(c, &mut r, SELF, 0x1000 / 4);
                let high = match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    2 => 0xffff_ffff_0000_0000,
                    _ => (r.next_u32() as u64) << 32,
                };
                c.g[A0][0] = (SELF as u64) | high;
                let unwind_at = if seed % 2 == 0 {
                    (seed / 2) % TOTAL_CALLS
                } else {
                    u32::MAX
                };
                c.bus.write32(UNWIND_AT, unwind_at);
            },
        );
    }
}
