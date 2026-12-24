//! `debugmenu_6` (main), native: the light-glow debug menu constructor (`LightGlowMenu_ctor`).
//!
//! The menu object keeps its guest layout (`cLightGlowMenu`): its v-table word at `+0x12c` and
//! the 31 item sub-objects at the named byte offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated body's. Item addresses are Rust locals
//! (the old body stashed them in stack slots); the page constructor, title, spacer, 29 item
//! constructors and 31 insert calls run in the old order.
//!
//! Floats: the old body only copies constant bit patterns into `f12`/`f13` for the float-item
//! constructors; there is no float arithmetic, so the native body sets the same plain IEEE bit
//! constants (no PS2 float helper is needed). Not reproduced on purpose: cycle charges, guest
//! stack frame, saved registers and item-address stack slots, stale argument lanes for callees
//! that ignore them, and FPU register leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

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

/// `D_0047FBD8`: the `cLightGlowMenu` v-table stored at `this + 0x12c`.
const LIGHT_GLOW_VTABLE: u32 = 0x0047_fbd8;
/// Title label (`D_0047E228`).
const LIGHT_GLOW_NAME: u32 = 0x0047_e228;

/// `cLightGlowMenu` fields.
const MENU_VTABLE: u32 = 0x12c;

/// Item sub-object offsets, in construction and insertion order.
const ITEM_TITLE: u32 = 0x130;
const ITEM_SPACER: u32 = 0x14c;
const ITEM_ENABLE: u32 = 0x164;
const ITEM_OVERRIDE_WP: u32 = 0x194;
const ITEM_PS2_CAPTURE_SIZE: u32 = 0x1c4;
const ITEM_PS2_MIN_INTENSITY: u32 = 0x1f4;
const ITEM_PS2_MOD_INTENSITY: u32 = 0x228;
const ITEM_PS2_COPY_INTENSITY: u32 = 0x25c;
const ITEM_PS2_FRAME_SRC: u32 = 0x290;
const ITEM_PS2_FRAME_DST: u32 = 0x2c4;
const ITEM_PS2_TEX0: u32 = 0x2f8;
const ITEM_PS2_TEX1: u32 = 0x32c;
const ITEM_PS2_TEX2: u32 = 0x360;
const ITEM_PS2_TEX3: u32 = 0x394;
const ITEM_PS2_JITTER_TEX: u32 = 0x3c8;
const ITEM_PS2_SHOW_TEXTURES: u32 = 0x3fc;
const ITEM_SIZE: u32 = 0x42c;
const ITEM_CUTOFF: u32 = 0x460;
const ITEM_COLOUR_POWER: u32 = 0x494;
const ITEM_COLOUR_SCALE: u32 = 0x4c8;
const ITEM_COLOUR_AMBIENT: u32 = 0x4fc;
const ITEM_SIZE_POWER: u32 = 0x530;
const ITEM_SIZE_SCALE: u32 = 0x564;
const ITEM_SIZE_AMBIENT: u32 = 0x598;
const ITEM_FADE_RATE: u32 = 0x5cc;
const ITEM_CLEAR_ALPHA: u32 = 0x600;
const ITEM_INTENSITY_R: u32 = 0x630;
const ITEM_INTENSITY_G: u32 = 0x664;
const ITEM_INTENSITY_B: u32 = 0x698;
const ITEM_INTENSITY_A: u32 = 0x6cc;
const ITEM_INTENSITY_SCALE: u32 = 0x700;

/// All 31 item offsets in insertion order.
const ITEM_ORDER: [u32; 31] = [
    ITEM_TITLE,
    ITEM_SPACER,
    ITEM_ENABLE,
    ITEM_OVERRIDE_WP,
    ITEM_PS2_CAPTURE_SIZE,
    ITEM_PS2_MIN_INTENSITY,
    ITEM_PS2_MOD_INTENSITY,
    ITEM_PS2_COPY_INTENSITY,
    ITEM_PS2_FRAME_SRC,
    ITEM_PS2_FRAME_DST,
    ITEM_PS2_TEX0,
    ITEM_PS2_TEX1,
    ITEM_PS2_TEX2,
    ITEM_PS2_TEX3,
    ITEM_PS2_JITTER_TEX,
    ITEM_PS2_SHOW_TEXTURES,
    ITEM_SIZE,
    ITEM_CUTOFF,
    ITEM_COLOUR_POWER,
    ITEM_COLOUR_SCALE,
    ITEM_COLOUR_AMBIENT,
    ITEM_SIZE_POWER,
    ITEM_SIZE_SCALE,
    ITEM_SIZE_AMBIENT,
    ITEM_FADE_RATE,
    ITEM_CLEAR_ALPHA,
    ITEM_INTENSITY_R,
    ITEM_INTENSITY_G,
    ITEM_INTENSITY_B,
    ITEM_INTENSITY_A,
    ITEM_INTENSITY_SCALE,
];

/// Float bit patterns moved into `f12` (minimum) and `f13` (maximum).
const F32_ZERO: u32 = 0x0000_0000;
const F32_ONE: u32 = 0x3f80_0000;
const F32_TWO: u32 = 0x4000_0000;
const F32_FOUR: u32 = 0x4080_0000;
const F32_EIGHT: u32 = 0x4100_0000;
const F32_SIXTEEN: u32 = 0x4180_0000;
const F32_SIXTY_FOUR: u32 = 0x4280_0000;

/// One of the 29 configured items (item indices 0..=28), in constructor order.
enum ItemKind {
    Int { min: u64, max: u64, label: u32 },
    Float { label: u32, max_bits: u32 },
}

struct ItemDef {
    offset: u32,
    var_gp: u32,
    kind: ItemKind,
}

const ITEMS: [ItemDef; 29] = [
    // Enable (int 0..1).
    ItemDef {
        offset: ITEM_ENABLE,
        var_gp: 0x12d8,
        kind: ItemKind::Int {
            min: 0,
            max: 1,
            label: 0x004a_2d30,
        },
    },
    // Override world painter (int 0..1).
    ItemDef {
        offset: ITEM_OVERRIDE_WP,
        var_gp: 0x12dc,
        kind: ItemKind::Int {
            min: 0,
            max: 1,
            label: 0x0047_e238,
        },
    },
    // PS2 capture size (int 4..8).
    ItemDef {
        offset: ITEM_PS2_CAPTURE_SIZE,
        var_gp: 0x12e0,
        kind: ItemKind::Int {
            min: 4,
            max: 8,
            label: 0x0047_e250,
        },
    },
    // PS2 minimum intensity cutoff (float 0..2).
    ItemDef {
        offset: ITEM_PS2_MIN_INTENSITY,
        var_gp: 0x12e4,
        kind: ItemKind::Float {
            label: 0x0047_e268,
            max_bits: F32_TWO,
        },
    },
    // PS2 post-cutoff scale (float 0..2).
    ItemDef {
        offset: ITEM_PS2_MOD_INTENSITY,
        var_gp: 0x12e8,
        kind: ItemKind::Float {
            label: 0x0047_e288,
            max_bits: F32_TWO,
        },
    },
    // PS2 copy intensity (float 0..8).
    ItemDef {
        offset: ITEM_PS2_COPY_INTENSITY,
        var_gp: 0x12ec,
        kind: ItemKind::Float {
            label: 0x0047_e2a0,
            max_bits: F32_EIGHT,
        },
    },
    // PS2 frame source blend intensity (float 0..2).
    ItemDef {
        offset: ITEM_PS2_FRAME_SRC,
        var_gp: 0x12f0,
        kind: ItemKind::Float {
            label: 0x0047_e2b8,
            max_bits: F32_TWO,
        },
    },
    // PS2 frame blend intensity (float 0..2).
    ItemDef {
        offset: ITEM_PS2_FRAME_DST,
        var_gp: 0x12f4,
        kind: ItemKind::Float {
            label: 0x0047_e2d8,
            max_bits: F32_TWO,
        },
    },
    // PS2 texture 0 blend (float 0..2).
    ItemDef {
        offset: ITEM_PS2_TEX0,
        var_gp: 0x12f8,
        kind: ItemKind::Float {
            label: 0x0047_e2f8,
            max_bits: F32_TWO,
        },
    },
    // PS2 texture 1 blend (float 0..2).
    ItemDef {
        offset: ITEM_PS2_TEX1,
        var_gp: 0x12fc,
        kind: ItemKind::Float {
            label: 0x0047_e310,
            max_bits: F32_TWO,
        },
    },
    // PS2 texture 2 blend (float 0..2).
    ItemDef {
        offset: ITEM_PS2_TEX2,
        var_gp: 0x1300,
        kind: ItemKind::Float {
            label: 0x0047_e328,
            max_bits: F32_TWO,
        },
    },
    // PS2 texture 3 blend (float 0..2).
    ItemDef {
        offset: ITEM_PS2_TEX3,
        var_gp: 0x1304,
        kind: ItemKind::Float {
            label: 0x0047_e340,
            max_bits: F32_TWO,
        },
    },
    // PS2 texture jitter (float 0..8).
    ItemDef {
        offset: ITEM_PS2_JITTER_TEX,
        var_gp: 0x1308,
        kind: ItemKind::Float {
            label: 0x0047_e358,
            max_bits: F32_EIGHT,
        },
    },
    // PS2 show textures (int 0..1).
    ItemDef {
        offset: ITEM_PS2_SHOW_TEXTURES,
        var_gp: 0x130c,
        kind: ItemKind::Int {
            min: 0,
            max: 1,
            label: 0x0047_e370,
        },
    },
    // Size (float 0..64).
    ItemDef {
        offset: ITEM_SIZE,
        var_gp: 0x1310,
        kind: ItemKind::Float {
            label: 0x004a_2d38,
            max_bits: F32_SIXTY_FOUR,
        },
    },
    // Cutoff (float 0..1).
    ItemDef {
        offset: ITEM_CUTOFF,
        var_gp: 0x1314,
        kind: ItemKind::Float {
            label: 0x004a_2d40,
            max_bits: F32_ONE,
        },
    },
    // Colour power (float 0..4).
    ItemDef {
        offset: ITEM_COLOUR_POWER,
        var_gp: 0x1318,
        kind: ItemKind::Float {
            label: 0x0047_e388,
            max_bits: F32_FOUR,
        },
    },
    // Colour scale (float 0..64).
    ItemDef {
        offset: ITEM_COLOUR_SCALE,
        var_gp: 0x131c,
        kind: ItemKind::Float {
            label: 0x0047_e398,
            max_bits: F32_SIXTY_FOUR,
        },
    },
    // Colour ambient (float 0..16).
    ItemDef {
        offset: ITEM_COLOUR_AMBIENT,
        var_gp: 0x1320,
        kind: ItemKind::Float {
            label: 0x0047_e3a8,
            max_bits: F32_SIXTEEN,
        },
    },
    // Size power (float 0..4).
    ItemDef {
        offset: ITEM_SIZE_POWER,
        var_gp: 0x1324,
        kind: ItemKind::Float {
            label: 0x0047_e3b8,
            max_bits: F32_FOUR,
        },
    },
    // Size scale (float 0..64).
    ItemDef {
        offset: ITEM_SIZE_SCALE,
        var_gp: 0x1328,
        kind: ItemKind::Float {
            label: 0x0047_e3c8,
            max_bits: F32_SIXTY_FOUR,
        },
    },
    // Size ambient (float 0..64).
    ItemDef {
        offset: ITEM_SIZE_AMBIENT,
        var_gp: 0x132c,
        kind: ItemKind::Float {
            label: 0x0047_e3d8,
            max_bits: F32_SIXTY_FOUR,
        },
    },
    // Fade rate (float 0..1).
    ItemDef {
        offset: ITEM_FADE_RATE,
        var_gp: 0x1330,
        kind: ItemKind::Float {
            label: 0x0047_e3e8,
            max_bits: F32_ONE,
        },
    },
    // Clear (background) alpha (int 0..255).
    ItemDef {
        offset: ITEM_CLEAR_ALPHA,
        var_gp: 0x1334,
        kind: ItemKind::Int {
            min: 0,
            max: 0xff,
            label: 0x0047_e3f8,
        },
    },
    // Intensity red (float 0..1).
    ItemDef {
        offset: ITEM_INTENSITY_R,
        var_gp: 0x1338,
        kind: ItemKind::Float {
            label: 0x0047_e410,
            max_bits: F32_ONE,
        },
    },
    // Intensity green (float 0..1).
    ItemDef {
        offset: ITEM_INTENSITY_G,
        var_gp: 0x133c,
        kind: ItemKind::Float {
            label: 0x0047_e420,
            max_bits: F32_ONE,
        },
    },
    // Intensity blue (float 0..1).
    ItemDef {
        offset: ITEM_INTENSITY_B,
        var_gp: 0x1340,
        kind: ItemKind::Float {
            label: 0x0047_e430,
            max_bits: F32_ONE,
        },
    },
    // Intensity alpha (float 0..1).
    ItemDef {
        offset: ITEM_INTENSITY_A,
        var_gp: 0x1344,
        kind: ItemKind::Float {
            label: 0x0047_e440,
            max_bits: F32_ONE,
        },
    },
    // Intensity scale (float 0..1).
    ItemDef {
        offset: ITEM_INTENSITY_SCALE,
        var_gp: 0x1348,
        kind: ItemKind::Float {
            label: 0x0047_e450,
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

// --- LightGlowMenu_ctor (0x00249148). ----------------------------------------------------------

/// `cLightGlowMenu* cLightGlowMenu_cLightGlowMenu(cLightGlowMenu* self)` (0x00249148): construct
/// the page, install the light-glow v-table, build the title label and spacer, build the 29
/// int/float items bound to their `gp` variables, and insert all 31 items in order with index
/// -1. Returns the whole incoming `self`.
pub fn light_glow_menu_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;

    // MenuSysPage_ctor(this).
    call_full(c, PAGE_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(MENU_VTABLE), sx(LIGHT_GLOW_VTABLE));

    // Title: a null item named "Light Glow Menu".
    call_full(
        c,
        LABEL_ITEM_CTOR,
        [
            item_addr(this, ITEM_TITLE),
            sx(LIGHT_GLOW_NAME),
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
        [item_addr(this, ITEM_SPACER), 0x28, 0, 0, 0, 0, 0, 0],
    )?;

    // Int and float items, item indices 0..=28.
    for (index, def) in ITEMS.iter().enumerate() {
        let item = item_addr(this, def.offset);
        let var = gp_addr(c, def.var_gp);
        match def.kind {
            ItemKind::Int { min, max, label } => {
                call_full(
                    c,
                    INT_ITEM_CTOR,
                    [item, index as u64, var, min, max, sx(label), 0, 0],
                )?;
            }
            ItemKind::Float { label, max_bits } => {
                c.f[12] = F32_ZERO;
                c.f[13] = max_bits;
                call_full(
                    c,
                    FLOAT_ITEM_CTOR,
                    [item, index as u64, var, sx(label), 0, 0, 0, 0],
                )?;
            }
        }
    }

    // Insert all 31 items into the page with index -1.
    for offset in ITEM_ORDER {
        call_full(
            c,
            PAGE_INSERT_ITEM,
            [this_full, item_addr(this, offset), u64::MAX, 0, 0, 0, 0, 0],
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

fn a_light_glow_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = light_glow_menu_ctor(c, this);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0024_9148, a_light_glow_menu_ctor, "LightGlowMenu_ctor")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_6`).
    const GATE: u32 = DATA + 0x3360;
    const MAGIC: u32 = 0x5e24_0007;

    /// Private fixture range: DATA + 0x88_0000 .. DATA + 0x8c_0000.
    const FIX: u32 = DATA + 0x88_0000;
    const RESULT: u32 = FIX;
    const SELF: u32 = FIX + 0x2000;
    const ENTRY: u32 = 0x0024_9148;

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($fake:ident, $target:expr, $generated:path) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), $generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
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
        fake_int_item_ctor,
        INT_ITEM_CTOR,
        ssx3_ee::s09::f_002cd8f8__generated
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

    // --- LightGlowMenu_ctor (0x249148). --------------------------------------------------------
    // Straight line (no branches): page ctor, v-table store at self+0x12c, title, spacer, 3 int
    // and 10 float items, 1 int item, 9 float items, 1 int item, 5 float items (29 item
    // constructors with indices 0..=28, their gp variable pointers and f12/f13 bounds), then all
    // 31 insert calls with index -1. The whole incoming self (high half zero, dead_beef, all ones
    // and random) is forwarded to the page ctor/insert calls and returned whole.

    pair!(
        old_light_glow_menu_ctor,
        new_light_glow_menu_ctor,
        ssx3_ee::s06::f_00249148__generated,
        a_light_glow_menu_ctor
    );

    #[test]
    fn light_glow_menu_ctor_boundary() {
        fakes::boundary(
            old_light_glow_menu_ctor,
            new_light_glow_menu_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed);
                fill(c, &mut r, SELF, 0x800 / 4);
                let high = match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    2 => 0xffff_ffff_0000_0000,
                    _ => (r.next_u32() as u64) << 32,
                };
                c.g[A0][0] = (SELF as u64) | high;
            },
        );
    }
}
