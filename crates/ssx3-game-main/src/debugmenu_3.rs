//! `debugmenu_3` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-debugmenu-3`): the render-toggles debug menu constructor.
//!
//! The menu object stays in guest RAM at its original layout and is reached through the named
//! offsets below. Everything the constructor calls (`MenuSysPage_ctor`, the null and spacer item
//! constructors, the int and float item constructors and `cMenu_addItem`) is still register-level:
//! `call_full` by address with whole 64-bit argument lanes, so the call logs match the generated
//! body's.
//!
//! The generated body spills the 49 item addresses in its stack frame and reloads them for the
//! insertion calls; the typed body keeps them as computed values. The constructor only passes raw
//! float bounds to `cFloatMenuItem_ctor` (`f12`/`f13`), with the bits the old body loads from its
//! saved `f20`/`f21` (-10.0 and 10.0 for four items, 1.0 and 2000.0 for the first).
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and its saved registers, the
//! `f20`/`f21` temporaries, dead stack slots for the item pointers, and stale argument registers
//! for callees that ignore them (the zeroed `a1`..`a3`/`t0`..`t3` lanes; `cIntMenuItem_ctor` gets its
//! `t0` max and `t1` name explicitly). Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `func_002CAA58` (0x2caa58), the `MenuSysPage` constructor.
const MENU_PAGE_CTOR: u32 = 0x002c_aa58;
/// `cNullMenuItem_cNullMenuItem(item, name)` (0x2cd2a0).
const NULL_ITEM_CTOR: u32 = 0x002c_d2a0;
/// `cSpaceMenuItem_cSpaceMenuItem(item, height)` (0x2cd350).
const SPACE_ITEM_CTOR: u32 = 0x002c_d350;
/// `cIntMenuItem_cIntMenuItem(item, index, &var, 0, max, name)` (0x2cd8f8).
const INT_ITEM_CTOR: u32 = 0x002c_d8f8;
/// `cFloatMenuItem_ctor(item, index, &var, name, min, max)` (0x2cdce8; min/max in `f12`/`f13`).
const FLOAT_ITEM_CTOR: u32 = 0x002c_dce8;
/// `cMenu_addItem(this, item, position)` (0x2cbcc8).
const MENU_ADD_ITEM: u32 = 0x002c_bcc8;

// --- Guest layout and constant data. -----------------------------------------------------------

/// The `RenderTogglesMenu` vtable field at `this + 0x12c` and its value `D_0047FCE0`.
const MENU_VTABLE: u32 = 0x12c;
const RENDER_TOGGLES_MENU_VTABLE: u32 = 0x0047_fce0;
/// The title (null) and spacer item offsets in the menu object.
const TITLE_ITEM: u32 = 0x130;
const SPACE_ITEM: u32 = 0x14c;
/// `D_0047DBF8` and the spacer height 0x28.
const TITLE_NAME: u32 = 0x0047_dbf8;
const SPACE_HEIGHT: u64 = 0x28;
/// `-10.0f` and `10.0f` bit patterns used as the default float bounds.
const MINUS_TEN: u32 = 0xc120_0000;
const TEN: u32 = 0x4120_0000;

#[derive(Clone, Copy)]
enum ToggleCtor {
    /// `cIntMenuItem_ctor`: the max in `t0` and the name in `t1`.
    Int { max: u32, name: u32 },
    /// `cFloatMenuItem_ctor`: the bounds' bit patterns for `f12`/`f13` and the name in `a3`.
    Float { min: u32, max: u32, name: u32 },
}

#[derive(Clone, Copy)]
struct Toggle {
    /// Item offset in the menu object.
    item: u32,
    /// Item index (also forwarded to `MenuSysItem_ctor` through `a1`).
    index: u32,
    /// GP-relative offset of the toggle's variable.
    var: u32,
    ctor: ToggleCtor,
}

const fn int(item: u32, index: u32, var: u32, max: u32, name: u32) -> Toggle {
    Toggle {
        item,
        index,
        var,
        ctor: ToggleCtor::Int { max, name },
    }
}

const fn float(item: u32, index: u32, var: u32, min: u32, max: u32, name: u32) -> Toggle {
    Toggle {
        item,
        index,
        var,
        ctor: ToggleCtor::Float { min, max, name },
    }
}

/// The 47 toggle items in constructor order (calls 4..=50 of the generated body).
static TOGGLES: [Toggle; 47] = [
    int(0x164, 0, 0x13d0, 0x3c, 0x0047_dc10),
    int(0x194, 1, 0x13d4, 1, 0x0047_dc30),
    int(0x1c4, 2, 0x13d8, 1, 0x0047_dc48),
    int(0x1f4, 3, 0x13dc, 1, 0x0047_dc58),
    int(0x224, 4, 0x13e0, 1, 0x0047_dc70),
    int(0x254, 5, 0x13e4, 1, 0x0047_dc88),
    int(0x284, 6, 0x13e8, 1, 0x0047_dc98),
    int(0x2b4, 7, 0x13ec, 1, 0x0047_dcb8),
    int(0x2e4, 8, 0x13f0, 1, 0x0047_dcd0),
    int(0x314, 9, 0x13f4, 1, 0x0047_dce8),
    int(0x344, 10, 0x13f8, 3, 0x0047_dd00),
    int(0x374, 11, 0x13fc, 1, 0x0047_dd18),
    int(0x3a4, 12, 0x1400, 1, 0x0047_dd38),
    int(0x3d4, 13, 0x1404, 1, 0x0047_dd48),
    int(0x404, 14, 0x1408, 1, 0x0047_dd60),
    int(0x434, 15, 0x140c, 1, 0x0047_dd78),
    int(0x464, 16, 0x1410, 1, 0x0047_dd98),
    int(0x494, 17, 0x1414, 1, 0x0047_ddb8),
    int(0x4c4, 18, 0x1418, 1, 0x0047_ddc8),
    int(0x4f4, 19, 0x141c, 1, 0x0047_dde0),
    int(0x524, 20, 0x1420, 1, 0x0047_ddf8),
    int(0x554, 21, 0x1424, 1, 0x0047_de10),
    int(0x584, 22, 0x1428, 1, 0x0047_de20),
    int(0x5b4, 23, 0x142c, 1, 0x0047_de38),
    int(0x5e4, 24, 0x1430, 1, 0x0047_de50),
    int(0x614, 25, 0x1434, 1, 0x0047_de70),
    int(0x644, 26, 0x1438, 1, 0x0047_de88),
    int(0x674, 27, 0x143c, 1, 0x0047_dea0),
    int(0x6a4, 28, 0x1440, 1, 0x0047_deb0),
    int(0x6d4, 29, 0x1444, 1, 0x0047_ded0),
    int(0x704, 30, 0x1448, 1, 0x0047_dee8),
    int(0x734, 31, 0x144c, 1, 0x0047_df00),
    int(0x764, 32, 0x1450, 1, 0x0047_df28),
    int(0x794, 33, 0x1454, 1, 0x0047_df40),
    float(0x7c4, 34, 0x1458, 0x3f80_0000, 0x44fa_0000, 0x0047_df50),
    int(0x7f8, 35, 0x145c, 1, 0x0047_df68),
    int(0x828, 36, 0x1460, 1, 0x0047_df80),
    int(0x858, 37, 0x1464, 0x14, 0x0047_dfa0),
    float(0x888, 38, 0x1468, MINUS_TEN, TEN, 0x004a_2cd0),
    float(0x8bc, 39, 0x146c, MINUS_TEN, TEN, 0x004a_2cd8),
    float(0x8f0, 40, 0x1470, MINUS_TEN, TEN, 0x004a_2ce0),
    float(0x924, 41, 0x1474, MINUS_TEN, TEN, 0x004a_2ce8),
    int(0x958, 42, 0x1478, 1, 0x0047_dfb0),
    int(0x988, 43, 0x147c, 1, 0x0047_dfc8),
    int(0x9b8, 44, 0x1480, 1, 0x0047_dfe8),
    int(0x9e8, 45, 0x1484, 1, 0x0047_e000),
    int(0xa18, 46, 0x1488, 1, 0x0047_e020),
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
fn item(this: u32, off: u32) -> u64 {
    sx(this.wrapping_add(off))
}

#[inline]
fn var(c: &Cpu, off: u32) -> u64 {
    sx((c.g[GP][0] as u32).wrapping_add(off))
}

// --- RenderTogglesMenu_ctor. -------------------------------------------------------------------

/// `RenderTogglesMenu_ctor(RenderTogglesMenu *this)` (0x247e60): build the debug render-toggles
/// menu in `this`. Constructs the page, the title (null) and spacer items, the 47 toggle items
/// (int, or float with bounds) with their variables at GP-relative offsets, and inserts all 49
/// items into the page in order. Returns `this` in `v0`.
///
/// Straight-line apart from unwind returns after any of the 99 calls; no data-dependent branches.
pub fn render_toggles_menu_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, MENU_PAGE_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(
        this.wrapping_add(MENU_VTABLE),
        RENDER_TOGGLES_MENU_VTABLE as u64,
    );
    call_full(
        c,
        NULL_ITEM_CTOR,
        [item(this, TITLE_ITEM), sx(TITLE_NAME), 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        SPACE_ITEM_CTOR,
        [item(this, SPACE_ITEM), SPACE_HEIGHT, 0, 0, 0, 0, 0, 0],
    )?;
    for t in TOGGLES.iter() {
        let item = item(this, t.item);
        match t.ctor {
            ToggleCtor::Int { max, name } => {
                let var = var(c, t.var);
                call_full(
                    c,
                    INT_ITEM_CTOR,
                    [item, t.index as u64, var, 0, max as u64, sx(name), 0, 0],
                )?;
            }
            ToggleCtor::Float { min, max, name } => {
                c.f[12] = min;
                c.f[13] = max;
                let var = var(c, t.var);
                call_full(
                    c,
                    FLOAT_ITEM_CTOR,
                    [item, t.index as u64, var, sx(name), 0, 0, 0, 0],
                )?;
            }
        }
    }
    let order = core::iter::once(TITLE_ITEM)
        .chain(core::iter::once(SPACE_ITEM))
        .chain(TOGGLES.iter().map(|t| t.item));
    for off in order {
        call_full(
            c,
            MENU_ADD_ITEM,
            [this_full, item(this, off), u64::MAX, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_render_toggles_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render_toggles_menu_ctor(c, arg64(c, 0));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0024_7e60,
    a_render_toggles_menu_ctor,
    "RenderTogglesMenu_ctor",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_3`).
    const GATE: u32 = DATA + 0x3330;
    const MAGIC: u32 = 0x5e24_0004;

    // This module's fixture range: DATA + 0x7c_0000 .. DATA + 0x80_0000.
    const F: u32 = DATA + 0x7c_0000;
    const CALLS: u32 = F;
    const UNWIND_AT: u32 = F + 4;
    const RESULT: u32 = F + 0x100;
    const SELF: u32 = F + 0x2000;
    const JOURNAL: u32 = F + 0x4000;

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

    /// Count the call, journal the int ctor's `t0`/`t1` (the oracle does not compare t0-t3), and
    /// return (or unwind at the configured call index) with a deterministic `v0`.
    fn answer(c: &mut Cpu) {
        let n = c.bus.read32(CALLS).wrapping_add(1);
        c.bus.write32(CALLS, n);
        c.g[V0][0] = sx(0x1234_5678);
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    macro_rules! gated_fake {
        ($name:ident $gen:ident |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::s09::$gen);
                }
                $body
            }
        };
    }

    gated_fake!(fake_menu_page_ctor f_002caa58__generated |c| {
        answer(c);
    });

    gated_fake!(fake_null_item_ctor f_002cd2a0__generated |c| {
        answer(c);
    });

    gated_fake!(fake_space_item_ctor f_002cd350__generated |c| {
        answer(c);
    });

    gated_fake!(fake_int_item_ctor f_002cd8f8__generated |c| {
        let index = c.g[A1][0] as u32;
        if index < 48 {
            put32(c, JOURNAL + 8 * index, c.g[T0][0] as u32);
            put32(c, JOURNAL + 8 * index + 4, c.g[T1][0] as u32);
        }
        answer(c);
    });

    gated_fake!(fake_float_item_ctor f_002cdce8__generated |c| {
        answer(c);
    });

    gated_fake!(fake_add_item f_002cbcc8__generated |c| {
        answer(c);
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA58),
                fake_menu_page_ctor,
                prev_cell(fake_menu_page_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD2A0),
                fake_null_item_ctor,
                prev_cell(fake_null_item_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD350),
                fake_space_item_ctor,
                prev_cell(fake_space_item_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD8F8),
                fake_int_item_ctor,
                prev_cell(fake_int_item_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CDCE8),
                fake_float_item_ctor,
                prev_cell(fake_float_item_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBCC8),
                fake_add_item,
                prev_cell(fake_add_item),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0024_7e60, 0);
        c.pc = 0x0024_7e60;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(CALLS, 0);
        let unwind_at = match seed % 12 {
            1 => 1,  // unwind after MenuSysPage_ctor
            2 => 2,  // unwind after cNullMenuItem_ctor
            3 => 3,  // unwind after cSpaceMenuItem_ctor
            4 => 4,  // unwind after the first cIntMenuItem_ctor
            5 => 38, // unwind after the first cFloatMenuItem_ctor
            6 => 50, // unwind after the last toggle ctor
            7 => 51, // unwind after the first cMenu_addItem
            8 => 75, // unwind after a middle cMenu_addItem
            9 => 99, // unwind after the last cMenu_addItem
            _ => 0,  // no unwind
        };
        c.bus.write32(UNWIND_AT, unwind_at);
        c.bus.write64(RESULT, 0);
        for i in 0..0x80u32 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        fill(c, &mut r, SELF, 0x300);
        arm(c);
        r
    }

    fn old_render_toggles_menu_ctor(c: &mut Cpu) {
        ssx3_ee::s06::f_00247e60__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_render_toggles_menu_ctor(c: &mut Cpu) {
        a_render_toggles_menu_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: straight-line, no data-dependent branches; the fixture reaches all 99 calls and
    // the unwind return after MenuSysPage_ctor (call 1), cNullMenuItem_ctor (2),
    // cSpaceMenuItem_ctor (3), an int toggle ctor (4), a float toggle ctor (38), the last toggle
    // ctor (50) and the first, middle and last cMenu_addItem calls (51, 75, 99). The int ctor's
    // t0/t1 lanes (max/name) are journalled into fixture RAM because the oracle does not compare
    // t0-t3; f12/f13 are compared on every call.
    #[test]
    fn render_toggles_menu_ctor_boundary() {
        fakes::boundary(
            old_render_toggles_menu_ctor,
            new_render_toggles_menu_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
        );
    }
}
