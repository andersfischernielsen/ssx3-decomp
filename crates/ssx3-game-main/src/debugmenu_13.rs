//! `debugmenu_13` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-debugmenu-13`): the `cAvalancheMenu` constructor with flags (`AvalancheMenu_dtor`,
//! 0x00250ae0) and the AI visual-effects debug menu static initialiser/destructor
//! (`__sti__aivisualeffectsmenu_cpp`, `AIVisualEffectsMenus_StaticInitDestroy`, 0x00250cb0).
//!
//! The colour vectors (`sV4_0CB0`) and slot objects (`sSlot_0CB0`) keep their guest layout at
//! their original global addresses; the native init path writes the exact float bit patterns the
//! old body loads from GP-relative `.sdata` into those globals, zeroes `D_004A5060`/`D_004A5064`
//! and fills each of the 14 slot words with `n | n << 8` (the trailing `int c` of each slot is
//! left untouched, as the old constructor leaves it). The 34 menu-item constructors, the base
//! `cMenu` constructor and the two `AvalancheMenu` entry points stay register-level calls by
//! address through `call_full`, with whole 64-bit argument lanes so the call logs match.
//!
//! Floats: no arithmetic; the old body only copied the `.sdata` float bit patterns into guest
//! globals, so the table stores those exact `u32` bit patterns (no PS2 float helper needed). The
//! static initialiser leaves the last table constants in `f12`/`f13` (`0x3f4c_cccd`/`0x3ea4_b685`);
//! the typed init path sets those two dead float lanes at the same point so the recorded call
//! lanes match (the AvalancheMenu constructor does not read them). Not reproduced on purpose:
//! cycle charges, the guest stack frames and saved registers, the stale argument lanes for
//! callees that ignore them, the byte-then-word store pairs of the slot constructors, and the
//! other FPU register leftovers. Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// `DEFAULT_INIT_PRIORITY` (0xffff): the only priority the static routine acts for.
const DEFAULT_INIT_PRIORITY: u64 = 0xffff;

// --- Guest functions still called by address. --------------------------------------------------

/// `cMenuItem::cMenuItem(item, flags)` (0x2ca280).
const MENU_ITEM_CTOR: u32 = 0x002c_a280;
/// `cMenu::cMenu(self, flags)` (0x2caa80).
const MENU_CTOR: u32 = 0x002c_aa80;
/// `cAvalancheMenu_cAvalancheMenu(self)` (0x2501e8), the static menu's base constructor.
const AVALANCHE_MENU_CTOR: u32 = 0x0025_01e8;
/// `cAvalancheMenu__cAvalancheMenu(self, flags)` (0x250ae0), the flagged constructor.
const AVALANCHE_MENU_CTOR_FLAGS: u32 = 0x0025_0ae0;
/// Item/base constructor flags: destroy/construct in place, do not delete.
const FLAGS_NO_DELETE: u64 = 2;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The static `cAvalancheMenu` object (`__AvalancheMenu`).
const AVALANCHE_MENU: u32 = 0x004d_1c88;

/// Offsets (from the menu object) of the 34 `cMenuItem` members, in construction order.
const AVALANCHE_MENU_ITEM_OFFSETS: [u32; 34] = [
    0x77c, 0x748, 0x714, 0x6e0, 0x6b0, 0x67c, 0x648, 0x614, 0x5e0, 0x5ac, 0x578, 0x544, 0x514,
    0x4e0, 0x4ac, 0x478, 0x444, 0x410, 0x3dc, 0x3ac, 0x37c, 0x34c, 0x31c, 0x2e8, 0x2b8, 0x288,
    0x258, 0x228, 0x1f8, 0x1c4, 0x194, 0x164, 0x14c, 0x130,
];

/// The 56 `sV4_0CB0` colour vectors: (global address, [x, y, z, w] float bit patterns). The
/// first twelve are the `cfm_sav_Render_*` globals; the rest are `D_004D19C8`..`D_004D1C78`.
const COLOUR_VECTORS: [(u32, [u32; 4]); 56] = [
    // cfm_sav_Render_Halo_SUN_kSunColour_2 .. cfm_sav_Render_Sky_kSkyColor_2.
    (
        0x004d_1908,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004d_1918,
        [0x3eff_eeb3, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004d_1928,
        [0x3e04_a01b, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004d_1938,
        [0x3e65_a6c6, 0x3f70_b2fb, 0x3f0a_e1ac, 0x39d3_49bf],
    ),
    (
        0x004d_1948,
        [0x3eee_2fbe, 0x3ea4_b685, 0x3f7e_8d54, 0x0000_0000],
    ),
    (
        0x004d_1958,
        [0x3e36_323c, 0x3f80_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004d_1968,
        [0x3ee1_e18f, 0x3ed3_e8de, 0x3ea4_6aa1, 0x3ee1_309c],
    ),
    (
        0x004d_1978,
        [0x3f00_4157, 0x3e7e_75bc, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_1988,
        [0x3e8d_c24c, 0x3f23_ba56, 0x3e09_75f3, 0x0000_0000],
    ),
    (
        0x004d_1998,
        [0x3f64_c5da, 0x3f06_bead, 0x3f01_512f, 0x3f5e_6517],
    ),
    (
        0x004d_19a8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_19b8,
        [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    // D_004D19C8 .. D_004D1C78.
    (
        0x004d_19c8,
        [0x3f80_0000, 0x3f0c_cccd, 0x3f08_f5c3, 0x3f0c_cccd],
    ),
    (
        0x004d_19d8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_19e8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_19f8,
        [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004d_1a08,
        [0x3f80_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004d_1a18,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_1a28,
        [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004d_1a38,
        [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004d_1a48,
        [0x3f80_0000, 0x3f00_0000, 0x3f80_0000, 0x3f00_0000],
    ),
    (
        0x004d_1a58,
        [0x3f80_0000, 0x3f48_665e, 0x3d7c_cd10, 0x3d23_3376],
    ),
    (
        0x004d_1a68,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_7fdc, 0x0000_0000],
    ),
    (
        0x004d_1a78,
        [0x3f7d_198b, 0x3f6c_4d01, 0x3eaf_ad08, 0x0000_0000],
    ),
    (
        0x004d_1a88,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_1a98,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_3255, 0x0000_0000],
    ),
    (
        0x004d_1aa8,
        [0x3f80_0000, 0x3f6c_19b1, 0x3eaf_0004, 0x0000_0000],
    ),
    (
        0x004d_1ab8,
        [0x3f80_0000, 0x3f48_e64b, 0x3d78_0022, 0x3d26_6666],
    ),
    (
        0x004d_1ac8,
        [0x3f80_0000, 0x3f4c_cccd, 0x3ee6_6666, 0x3f80_0000],
    ),
    (
        0x004d_1ad8,
        [0x3f80_0000, 0x3ea8_0022, 0x3f80_0000, 0x3eb5_332b],
    ),
    (
        0x004d_1ae8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_1af8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_1b08,
        [0x3f80_0000, 0x3f5c_800f, 0x3ec3_32f0, 0x0000_0000],
    ),
    (
        0x004d_1b18,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_1b28,
        [0x3f80_0000, 0x3ea6_1cbd, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004d_1b38,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_1b48,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004d_1b58,
        [0x3f33_6178, 0x0000_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004d_1b68,
        [0x3f80_0000, 0x3f48_690e, 0x3d7b_84dc, 0x3d29_d51b],
    ),
    (
        0x004d_1b78,
        [0x3f80_0000, 0x3ea6_5626, 0x3f80_0000, 0x3eb4_a255],
    ),
    (
        0x004d_1b88,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_386d, 0x0000_0000],
    ),
    (
        0x004d_1b98,
        [0x3f80_0000, 0x3efc_ccab, 0x3f80_0000, 0x3efb_ccd1],
    ),
    (
        0x004d_1ba8,
        [0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
    ),
    (
        0x004d_1bb8,
        [0x3f80_0000, 0x3f4c_cccd, 0x3f80_0000, 0x3f4c_cccd],
    ),
    (
        0x004d_1bc8,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004d_1bd8,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004d_1be8,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
    (
        0x004d_1bf8,
        [0x3f80_0000, 0x3ea7_995f, 0x3f80_0000, 0x3eb5_3309],
    ),
    (
        0x004d_1c08,
        [0x3f80_0000, 0x3f80_0000, 0x3d79_db23, 0x3d1f_be77],
    ),
    (
        0x004d_1c18,
        [0x3f80_0000, 0x3f80_0000, 0x3f4c_ccab, 0x0000_0000],
    ),
    (
        0x004d_1c28,
        [0x3f80_0000, 0x3f75_7ffa, 0x3f1d_47f1, 0x0000_0000],
    ),
    (
        0x004d_1c38,
        [0x3f80_0000, 0x3f6d_b329, 0x3eae_1262, 0x0000_0000],
    ),
    (
        0x004d_1c48,
        [0x3f80_0000, 0x3f5f_b2ff, 0x3e7f_4cf5, 0x3c8f_ffbd],
    ),
    (
        0x004d_1c58,
        [0x3f80_0000, 0x3f48_ccbc, 0x3d7b_3312, 0x3d21_9978],
    ),
    (
        0x004d_1c68,
        [0x3f80_0000, 0x0000_0000, 0x3f80_0000, 0x0000_0000],
    ),
    (
        0x004d_1c78,
        [0x3f80_0000, 0x3f80_0000, 0x0000_0000, 0x0000_0000],
    ),
];

/// The two globals cleared ahead of the slot objects (`D_004A5064`, `D_004A5060`).
const D_004A5064: u32 = 0x004a_5064;
const D_004A5060: u32 = 0x004a_5060;
/// The 14 slot objects (`D_004A5068`..`D_004A50D0`), 8 bytes apart.
const SLOTS: [u32; 14] = [
    0x004a_5068,
    0x004a_5070,
    0x004a_5078,
    0x004a_5080,
    0x004a_5088,
    0x004a_5090,
    0x004a_5098,
    0x004a_50a0,
    0x004a_50a8,
    0x004a_50b0,
    0x004a_50b8,
    0x004a_50c0,
    0x004a_50c8,
    0x004a_50d0,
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

/// The static initialiser's straight-line data setup: the 56 colour vectors, the two zeroed
/// globals and the 14 slot words.
fn init_static_data(c: &mut Cpu) {
    for &(addr, words) in COLOUR_VECTORS.iter() {
        for (i, w) in words.iter().enumerate() {
            c.sw(addr.wrapping_add(4 * i as u32), *w as u64);
        }
    }
    c.sw(D_004A5064, 0);
    c.sw(D_004A5060, 0);
    for (n, &addr) in SLOTS.iter().enumerate() {
        let n = n as u32;
        c.sw(addr, ((n << 8) | n) as u64);
    }
}

// --- AvalancheMenu constructor with flags (0x250ae0). -----------------------------------------

/// `cAvalancheMenu__cAvalancheMenu(cAvalancheMenu* self, int flags)` (0x250ae0; listed as
/// `AvalancheMenu_dtor`): construct the 34 `cMenuItem` members with flags 2 at their fixed
/// offsets, then run the base `cMenu` constructor on the whole object with the caller's `this`
/// and `flags` (both whole 64-bit lanes). Returns the last callee's `v0`.
pub fn avalanche_menu_ctor_2(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    for &off in AVALANCHE_MENU_ITEM_OFFSETS.iter() {
        call_full(
            c,
            MENU_ITEM_CTOR,
            [
                sx(this.wrapping_add(off)),
                FLAGS_NO_DELETE,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }
    call_full(c, MENU_CTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])
}

// --- AIVisualEffectsMenus_StaticInitDestroy (0x250cb0). ---------------------------------------

/// `void __sti__aivisualeffectsmenu_cpp(int init, int prio)` (0x250cb0): the static
/// initialiser/destructor of `aivisualeffectsmenu.cpp`. Does nothing unless `prio == 0xffff`
/// (whole 64-bit compare; leaves `0xffff` in `v0`). With `init != 0` (whole 64-bit compare) it
/// writes the colour/slot tables and constructs the static `AvalancheMenu` at `0x4d1c88`; with
/// `init == 0` it runs that menu's flagged constructor with flags 2. Returns the callee's `v0`.
pub fn aivisual_effects_menus_static_init_destroy(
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
        call_full(
            c,
            AVALANCHE_MENU_CTOR,
            [sx(AVALANCHE_MENU), 0, 0, 0, 0, 0, 0, 0],
        )
    } else {
        call_full(
            c,
            AVALANCHE_MENU_CTOR_FLAGS,
            [sx(AVALANCHE_MENU), FLAGS_NO_DELETE, 0, 0, 0, 0, 0, 0],
        )
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_avalanche_menu_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let flags = arg64(c, 1);
    if let Ok(v) = avalanche_menu_ctor_2(c, this, flags) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_aivisual_effects_menus_static_init_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let init = arg64(c, 0);
    let prio = arg64(c, 1);
    if let Ok(v) = aivisual_effects_menus_static_init_destroy(c, init, prio) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_0ae0, a_avalanche_menu_ctor_2, "AvalancheMenu_dtor"),
    (
        0x0025_0cb0,
        a_aivisual_effects_menus_static_init_destroy,
        "AIVisualEffectsMenus_StaticInitDestroy",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_13`).
    const GATE: u32 = DATA + 0x33d0;
    const MAGIC: u32 = 0x5e24_000e;

    /// Private fixture range: DATA + 0xa4_0000 .. DATA + 0xa8_0000.
    const FIX: u32 = DATA + 0xa4_0000;
    const CALLS: u32 = FIX;
    const UNWIND_AT: u32 = FIX + 4;
    const RESULT: u32 = FIX + 0x100;
    const SELF: u32 = FIX + 0x2000;

    const ENTRY_CTOR_FLAGS: u32 = 0x0025_0ae0;
    const ENTRY_STATIC_INIT: u32 = 0x0025_0cb0;

    /// The static initialiser's globals, seeded with junk in the fixture so every byte the old
    /// and typed bodies write (or leave untouched) is compared.
    const COLOUR_BASE: u32 = 0x004d_1908;
    const SLOT_BASE: u32 = 0x004a_5060;

    /// Count the call, answer with a deterministic `v0`, and return (or unwind at the configured
    /// call index) with a deterministic `v0`.
    fn answer(c: &mut Cpu) {
        let n = c.bus.read32(CALLS).wrapping_add(1);
        c.bus.write32(CALLS, n);
        c.g[V0][0] = sx(0x1234_0000u32.wrapping_add(n.wrapping_mul(0x101)));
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

    // The menu item/base constructors (s09) and the two AvalancheMenu constructors (s06).
    gated_fake!(fake_menu_item_ctor, ssx3_ee::s09::f_002ca280__generated);
    gated_fake!(fake_menu_ctor, ssx3_ee::s09::f_002caa80__generated);
    gated_fake!(
        fake_avalanche_menu_ctor,
        ssx3_ee::s06::f_002501e8__generated
    );
    gated_fake!(
        fake_avalanche_menu_ctor_flags,
        ssx3_ee::s06::f_00250ae0__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CA280),
                fake_menu_item_ctor,
                prev_cell(fake_menu_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA80),
                fake_menu_ctor,
                prev_cell(fake_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002501E8),
                fake_avalanche_menu_ctor,
                prev_cell(fake_avalanche_menu_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00250AE0),
                fake_avalanche_menu_ctor_flags,
                prev_cell(fake_avalanche_menu_ctor_flags),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// Whole 64-bit `this`/`flags` extremes and the call index at which a fake unwinds:
    /// classes 1/2/3/4 unwind after the 1st item constructor, the 17th item constructor, the
    /// last (34th) item constructor and the base `cMenu` constructor (35th); the rest run all
    /// 35 calls.
    fn avalanche_menu_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_CTOR_FLAGS as u64, 0);
        c.pc = ENTRY_CTOR_FLAGS;
        c.bus.write32(CALLS, 0);
        let unwind_at = match seed % 8 {
            1 => 1,
            2 => 17,
            3 => 34,
            4 => 35,
            _ => 0,
        };
        c.bus.write32(UNWIND_AT, unwind_at);
        c.bus.write64(RESULT, 0);
        let low = SELF + (seed % 4) * 0x40;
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
        c.g[A0][0] = this;
        c.g[A1][0] = flags;
        arm(c);
    }

    /// Seed classes: 0/1 wrong priority (low word 0; high-word-only with low 0xffff) early
    /// return; 2 init path; 3 init high-word-only with unwind after the constructor call;
    /// 4 destroy path; 5 destroy path with unwind after the flagged constructor call; 6 init
    /// path with unwind; 7 destroy path. The real globals are junk-seeded for the RAM diff and
    /// the old body reads its float bit patterns from `.sdata` through `elf_image`.
    fn static_init_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_STATIC_INIT as u64, 0);
        elf_image(c);
        crate::difftest::colour_pool(c, 0x0049_e230, |k| COLOUR_VECTORS[k / 4].1[k % 4]);
        c.pc = ENTRY_STATIC_INIT;
        c.bus.write32(CALLS, 0);
        c.bus.write32(UNWIND_AT, 0);
        c.bus.write64(RESULT, 0);
        fill(c, &mut r, COLOUR_BASE, 56 * 4);
        fill(c, &mut r, SLOT_BASE, 30);
        let (init, prio) = match seed % 8 {
            0 => (1u64, 0u64),
            1 => (1u64, 0x0000_0001_0000_ffffu64),
            2 => (1u64, 0xffffu64),
            3 => {
                c.bus.write32(UNWIND_AT, 1);
                (0x0000_0001_0000_0000u64, 0xffffu64)
            }
            4 => (0u64, 0xffffu64),
            5 => {
                c.bus.write32(UNWIND_AT, 1);
                (0u64, 0xffffu64)
            }
            6 => {
                c.bus.write32(UNWIND_AT, 1);
                (1u64, 0xffffu64)
            }
            _ => (0u64, 0xffffu64),
        };
        c.g[A0][0] = init;
        c.g[A1][0] = prio;
        arm(c);
    }

    fn old_avalanche_menu_ctor_2(c: &mut Cpu) {
        ssx3_ee::s06::f_00250ae0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_avalanche_menu_ctor_2(c: &mut Cpu) {
        a_avalanche_menu_ctor_2(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn old_aivisual_effects_menus_static_init_destroy(c: &mut Cpu) {
        ssx3_ee::s06::f_00250cb0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_aivisual_effects_menus_static_init_destroy(c: &mut Cpu) {
        a_aivisual_effects_menus_static_init_destroy(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Branches: straight-line over all 35 calls (34 item constructors + base cMenu
    // constructor), no data-dependent branches; the unwind early return is reached after the
    // 1st item, the 17th item, the 34th item and the base constructor. Whole 64-bit this/flags
    // lanes are exercised (including high-word-only and sign-bit variants); callees get the
    // sign-extended low-word member address and flags 2.
    #[test]
    fn avalanche_menu_ctor_2_boundary() {
        fakes::boundary(
            old_avalanche_menu_ctor_2,
            new_avalanche_menu_ctor_2,
            64,
            &avalanche_menu_setup,
        );
    }

    // Branches: `prio != 0xffff` early return with a zero low word and with a high-word-only
    // nonzero priority (whole 64-bit compare); `prio == 0xffff` with `init != 0` (including a
    // high-word-only nonzero init) — all 56 colour vectors, the two zeroed globals and the 14
    // slot words, then the 0x2501e8 constructor call; `prio == 0xffff` with `init == 0` — the
    // 0x250ae0 flagged constructor call. Unwind returns are reached after both branches' single
    // call. The fakes journal nothing; receiver, destructor flags and RAM (including the
    // junk-seeded colour/slot globals) are compared, with the old body reading `.sdata` through
    // `elf_image`.
    #[test]
    fn aivisual_effects_menus_static_init_destroy_boundary() {
        fakes::boundary_mapped(
            old_aivisual_effects_menus_static_init_destroy,
            new_aivisual_effects_menus_static_init_destroy,
            64,
            &static_init_setup,
            // Constructors take the receiver, destructors also take flags.
            |_, call| {
                let flags = if call[0] as u32 == AVALANCHE_MENU_CTOR {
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
