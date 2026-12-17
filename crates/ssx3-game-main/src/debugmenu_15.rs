//! `debugmenu_15` (main): the detail-system and shell-renderer debug menu constructors
//! (`DetailSystemMenu_ctor`, `ShellRendererMenu_ctor`) and the two empty variadic debug-printf
//! stubs (`VisualEffectsMenu_DebugPrintfStub`, `AIVisualEffectsMenu_DebugPrintfStub`).
//!
//! The constructors build the menu page (`cMenu_cMenu`), install the vtable at `+0x12c`,
//! construct a title label and spacer, bind their int/float items to gp variables, and append
//! every item with index `-1`. The menu objects and items stay in guest RAM at their original
//! layouts, reached through named offsets below. Every item constructor and page operation is
//! still register-level and is called by address so the call logs match the generated twins'.
//!
//! Calls use `call_full` where the generated bodies forward the whole 64-bit incoming `this`
//! (the page constructor and every `cMenu_addItem`, including noncanonical upper bits), and
//! `gcall` for the item constructors whose arguments are 32-bit sign-extended pointers and
//! immediates. The int items pass their bounds and label in `t0`/`t1`; the float items set the
//! exact IEEE bit patterns of their bounds in `f12`/`f13` (the shell renderer's first float
//! item reads its lower bound from the same `gp - 0x4fec` word as the old body, and its second
//! passes zero because the old body moves register 0 with `mtc1`). The `DebugPrintfStub`
//! entries save their variadic arguments into a stack frame the old body never uses and return
//! the whole incoming `a0`; the typed bodies do nothing else.
//!
//! Floats: no arithmetic is performed, so the constructors use plain bit constants (no PS2
//! float helper). Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, the frame-slot item spills, stale argument lanes for callees that ignore them,
//! and the other FPU register leftovers. Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PAGE_CTOR: u32 = 0x002c_aa58;
const PAGE_ADD_ITEM: u32 = 0x002c_bcc8;
const LABEL_ITEM_CTOR: u32 = 0x002c_d2a0;
const SPACER_ITEM_CTOR: u32 = 0x002c_d350;
const INT_ITEM_CTOR: u32 = 0x002c_d8f8;
const FLOAT_ITEM_CTOR: u32 = 0x002c_dce8;

// --- Guest data and constants. -----------------------------------------------------------------

/// `.lit4` offset from `gp` read by the shell renderer's depth-scale constructor bounds.
const LIT_SHELL_DEPTH_MIN: u32 = 0x4fec;

/// Spacer height (`cSpaceMenuItem` argument).
const SPACER_HEIGHT: u32 = 0x28;

/// `cMenu_addItem` index `-1` (whole 64-bit negative index appends).
const INSERT_AT_END: u64 = u64::MAX;

/// Plain IEEE-754 float bit patterns passed as constructor bounds.
const F_ZERO: u32 = 0x0000_0000;
const F_ONE: u32 = 0x3f80_0000;
const F_NEG_ONE: u32 = 0xbf80_0000;
const F_TWO: u32 = 0x4000_0000;
const F_TWENTY: u32 = 0x41a0_0000;
const F_ONE_HUNDRED: u32 = 0x42c8_0000;
const F_THREE_HUNDRED: u32 = 0x4396_0000;
const F_FIVE_HUNDRED: u32 = 0x43fa_0000;

// --- DetailSystemMenu object layout and names. -------------------------------------------------

const DETAIL_VTABLE: u32 = 0x12c;
const DETAIL_TITLE_ITEM: u32 = 0x130;
const DETAIL_SPACE_ITEM: u32 = 0x14c;
const DETAIL_ENABLE_ITEM: u32 = 0x164;
const DETAIL_SPIN_SCALE_ITEM: u32 = 0x194;
const DETAIL_PS2_COUNT_ITEM: u32 = 0x1c8;
const DETAIL_PS2_SIZE_ITEM: u32 = 0x1fc;
const DETAIL_PS2_MIN_SIZE_ITEM: u32 = 0x230;
const DETAIL_PS2_MAX_SIZE_ITEM: u32 = 0x264;
const DETAIL_XBOX_COUNT_ITEM: u32 = 0x298;
const DETAIL_XBOX_SIZE_ITEM: u32 = 0x2cc;
const DETAIL_XBOX_MIN_SIZE_ITEM: u32 = 0x300;
const DETAIL_XBOX_MAX_SIZE_ITEM: u32 = 0x334;

const DETAIL_VTABLE_VALUE: u32 = 0x0047_fad0;
const DETAIL_TITLE_TEXT: u32 = 0x0047_e4f0;

const DETAIL_VAR_ENABLE: u32 = 0x1250;
const DETAIL_VAR_SPIN_SCALE: u32 = 0x1254;
const DETAIL_VAR_PS2_COUNT: u32 = 0x1258;
const DETAIL_VAR_PS2_SIZE: u32 = 0x125c;
const DETAIL_VAR_PS2_MIN_SIZE: u32 = 0x1260;
const DETAIL_VAR_PS2_MAX_SIZE: u32 = 0x1264;
const DETAIL_VAR_XBOX_COUNT: u32 = 0x1268;
const DETAIL_VAR_XBOX_SIZE: u32 = 0x126c;
const DETAIL_VAR_XBOX_MIN_SIZE: u32 = 0x1270;
const DETAIL_VAR_XBOX_MAX_SIZE: u32 = 0x1274;

const DETAIL_NAME_ENABLE: u32 = 0x004a_2d30;
const DETAIL_NAME_SPIN_SCALE: u32 = 0x0047_e508;
const DETAIL_NAME_PS2_COUNT: u32 = 0x0047_e520;
const DETAIL_NAME_PS2_SIZE: u32 = 0x0047_e538;
const DETAIL_NAME_PS2_MIN_SIZE: u32 = 0x0047_e550;
const DETAIL_NAME_PS2_MAX_SIZE: u32 = 0x0047_e570;
const DETAIL_NAME_XBOX_COUNT: u32 = 0x0047_e590;
const DETAIL_NAME_XBOX_SIZE: u32 = 0x0047_e5a8;
const DETAIL_NAME_XBOX_MIN_SIZE: u32 = 0x0047_e5c0;
const DETAIL_NAME_XBOX_MAX_SIZE: u32 = 0x0047_e5d8;

// --- ShellRendererMenu object layout and names. -------------------------------------------------

const SHELL_VTABLE: u32 = 0x12c;
const SHELL_TITLE_ITEM: u32 = 0x130;
const SHELL_SPACE_ITEM: u32 = 0x14c;
const SHELL_ENABLE_ITEM: u32 = 0x164;
const SHELL_MODEL_TEXTURE_ITEM: u32 = 0x194;
const SHELL_SHELL_TEXTURE_ITEM: u32 = 0x1c4;
const SHELL_NEAR_PLANE_ITEM: u32 = 0x1f4;
const SHELL_FAR_PLANE_ITEM: u32 = 0x224;
const SHELL_DIST_SCALE_ITEM: u32 = 0x254;
const SHELL_DEPTH_SCALE_ITEM: u32 = 0x284;
const SHELL_DEPTH_BRIGHTNESS_ITEM: u32 = 0x2b8;
const SHELL_MAX_SHELLS_ITEM: u32 = 0x2ec;

const SHELL_VTABLE_VALUE: u32 = 0x0047_fa78;
const SHELL_TITLE_TEXT: u32 = 0x0047_e5f0;

const SHELL_VAR_ENABLE: u32 = 0x15c8;
const SHELL_VAR_MODEL_TEXTURE: u32 = 0x15cc;
const SHELL_VAR_SHELL_TEXTURE: u32 = 0x15d0;
const SHELL_VAR_NEAR_PLANE: u32 = 0x15d4;
const SHELL_VAR_FAR_PLANE: u32 = 0x15d8;
const SHELL_VAR_DIST_SCALE: u32 = 0x15dc;
const SHELL_VAR_DEPTH_SCALE: u32 = 0x15e0;
const SHELL_VAR_DEPTH_BRIGHTNESS: u32 = 0x15e4;
const SHELL_VAR_MAX_SHELLS: u32 = 0x15e8;

const SHELL_NAME_ENABLE: u32 = 0x004a_2d30;
const SHELL_NAME_MODEL_TEXTURE: u32 = 0x0047_e608;
const SHELL_NAME_SHELL_TEXTURE: u32 = 0x0047_e620;
const SHELL_NAME_NEAR_PLANE: u32 = 0x0047_e470;
const SHELL_NAME_FAR_PLANE: u32 = 0x0047_e480;
const SHELL_NAME_DIST_SCALE: u32 = 0x0047_e638;
const SHELL_NAME_DEPTH_SCALE: u32 = 0x0047_e648;
const SHELL_NAME_DEPTH_BRIGHTNESS: u32 = 0x0047_e658;
const SHELL_NAME_MAX_SHELLS: u32 = 0x0047_e670;

/// Shell renderer int item bounds (`ModelTextureId`/`ShellTextureId` 0..200, planes 1..10000,
/// `DistScale` 1..100000, `MaxShells` 1..64).
const SHELL_TEXTURE_ID_MAX: u32 = 0xc8;
const SHELL_PLANE_MAX: u32 = 0x2710;
const SHELL_DIST_SCALE_MAX: u32 = 0x186a0;
const SHELL_MAX_SHELLS_MAX: u32 = 0x40;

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

/// `cMenu_addItem(this, item, -1)` with the whole incoming `this` and sign-extended item.
fn add_item(c: &mut Cpu, this: u64, item: u32) -> R<()> {
    call_full(
        c,
        PAGE_ADD_ITEM,
        [this, sx(item), INSERT_AT_END, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- DetailSystemMenu_ctor (0x249c68). ---------------------------------------------------------

/// `cDetailSystemMenu_cDetailSystemMenu(DetailSystemMenu* this)` (0x249c68): build the
/// detail-system debug menu page, its int enable toggle, nine float sparkle items and their gp
/// bindings, install the vtable and add the twelve items in order. Returns whole `this`.
pub fn detail_system_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let title = item_at(me, DETAIL_TITLE_ITEM);
    let space = item_at(me, DETAIL_SPACE_ITEM);
    let enable = item_at(me, DETAIL_ENABLE_ITEM);
    let spin_scale = item_at(me, DETAIL_SPIN_SCALE_ITEM);
    let ps2_count = item_at(me, DETAIL_PS2_COUNT_ITEM);
    let ps2_size = item_at(me, DETAIL_PS2_SIZE_ITEM);
    let ps2_min_size = item_at(me, DETAIL_PS2_MIN_SIZE_ITEM);
    let ps2_max_size = item_at(me, DETAIL_PS2_MAX_SIZE_ITEM);
    let xbox_count = item_at(me, DETAIL_XBOX_COUNT_ITEM);
    let xbox_size = item_at(me, DETAIL_XBOX_SIZE_ITEM);
    let xbox_min_size = item_at(me, DETAIL_XBOX_MIN_SIZE_ITEM);
    let xbox_max_size = item_at(me, DETAIL_XBOX_MAX_SIZE_ITEM);

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(DETAIL_VTABLE), DETAIL_VTABLE_VALUE as u64);
    gcall(c, LABEL_ITEM_CTOR, [title, DETAIL_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [space, SPACER_HEIGHT])?;

    int_item(c, enable, 0, DETAIL_VAR_ENABLE, 0, 1, DETAIL_NAME_ENABLE)?;
    float_item(
        c,
        spin_scale,
        1,
        DETAIL_VAR_SPIN_SCALE,
        DETAIL_NAME_SPIN_SCALE,
        F_NEG_ONE,
        F_ONE,
    )?;
    float_item(
        c,
        ps2_count,
        2,
        DETAIL_VAR_PS2_COUNT,
        DETAIL_NAME_PS2_COUNT,
        F_ZERO,
        F_TWENTY,
    )?;
    float_item(
        c,
        ps2_size,
        3,
        DETAIL_VAR_PS2_SIZE,
        DETAIL_NAME_PS2_SIZE,
        F_ZERO,
        F_FIVE_HUNDRED,
    )?;
    float_item(
        c,
        ps2_min_size,
        4,
        DETAIL_VAR_PS2_MIN_SIZE,
        DETAIL_NAME_PS2_MIN_SIZE,
        F_ZERO,
        F_ONE_HUNDRED,
    )?;
    float_item(
        c,
        ps2_max_size,
        5,
        DETAIL_VAR_PS2_MAX_SIZE,
        DETAIL_NAME_PS2_MAX_SIZE,
        F_ZERO,
        F_ONE_HUNDRED,
    )?;
    float_item(
        c,
        xbox_count,
        6,
        DETAIL_VAR_XBOX_COUNT,
        DETAIL_NAME_XBOX_COUNT,
        F_ONE,
        F_THREE_HUNDRED,
    )?;
    float_item(
        c,
        xbox_size,
        7,
        DETAIL_VAR_XBOX_SIZE,
        DETAIL_NAME_XBOX_SIZE,
        F_ZERO,
        F_FIVE_HUNDRED,
    )?;
    float_item(
        c,
        xbox_min_size,
        8,
        DETAIL_VAR_XBOX_MIN_SIZE,
        DETAIL_NAME_XBOX_MIN_SIZE,
        F_ZERO,
        F_ONE_HUNDRED,
    )?;
    float_item(
        c,
        xbox_max_size,
        9,
        DETAIL_VAR_XBOX_MAX_SIZE,
        DETAIL_NAME_XBOX_MAX_SIZE,
        F_ZERO,
        F_ONE_HUNDRED,
    )?;

    for item in [
        title,
        space,
        enable,
        spin_scale,
        ps2_count,
        ps2_size,
        ps2_min_size,
        ps2_max_size,
        xbox_count,
        xbox_size,
        xbox_min_size,
        xbox_max_size,
    ] {
        add_item(c, this, item)?;
    }
    Ok(this)
}

// --- ShellRendererMenu_ctor (0x249f80). --------------------------------------------------------

/// `cShellRendererMenu_cShellRendererMenu(ShellRendererMenu* self)` (0x249f80): build the
/// shell-renderer debug menu page, its seven int items (enable, textures, planes, dist scale,
/// max shells), two float depth items and their gp bindings, install the vtable and add the
/// eleven items in order. Returns whole `this`.
pub fn shell_renderer_menu_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let title = item_at(me, SHELL_TITLE_ITEM);
    let space = item_at(me, SHELL_SPACE_ITEM);
    let enable = item_at(me, SHELL_ENABLE_ITEM);
    let model_texture = item_at(me, SHELL_MODEL_TEXTURE_ITEM);
    let shell_texture = item_at(me, SHELL_SHELL_TEXTURE_ITEM);
    let near_plane = item_at(me, SHELL_NEAR_PLANE_ITEM);
    let far_plane = item_at(me, SHELL_FAR_PLANE_ITEM);
    let dist_scale = item_at(me, SHELL_DIST_SCALE_ITEM);
    let depth_scale = item_at(me, SHELL_DEPTH_SCALE_ITEM);
    let depth_brightness = item_at(me, SHELL_DEPTH_BRIGHTNESS_ITEM);
    let max_shells = item_at(me, SHELL_MAX_SHELLS_ITEM);

    call_full(c, PAGE_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(SHELL_VTABLE), SHELL_VTABLE_VALUE as u64);
    gcall(c, LABEL_ITEM_CTOR, [title, SHELL_TITLE_TEXT])?;
    gcall(c, SPACER_ITEM_CTOR, [space, SPACER_HEIGHT])?;

    int_item(c, enable, 0, SHELL_VAR_ENABLE, 0, 1, SHELL_NAME_ENABLE)?;
    int_item(
        c,
        model_texture,
        1,
        SHELL_VAR_MODEL_TEXTURE,
        0,
        SHELL_TEXTURE_ID_MAX,
        SHELL_NAME_MODEL_TEXTURE,
    )?;
    int_item(
        c,
        shell_texture,
        2,
        SHELL_VAR_SHELL_TEXTURE,
        0,
        SHELL_TEXTURE_ID_MAX,
        SHELL_NAME_SHELL_TEXTURE,
    )?;
    int_item(
        c,
        near_plane,
        3,
        SHELL_VAR_NEAR_PLANE,
        1,
        SHELL_PLANE_MAX,
        SHELL_NAME_NEAR_PLANE,
    )?;
    int_item(
        c,
        far_plane,
        4,
        SHELL_VAR_FAR_PLANE,
        1,
        SHELL_PLANE_MAX,
        SHELL_NAME_FAR_PLANE,
    )?;
    int_item(
        c,
        dist_scale,
        5,
        SHELL_VAR_DIST_SCALE,
        1,
        SHELL_DIST_SCALE_MAX,
        SHELL_NAME_DIST_SCALE,
    )?;
    let depth_min = c
        .bus
        .read32((c.g[GP][0] as u32).wrapping_sub(LIT_SHELL_DEPTH_MIN));
    float_item(
        c,
        depth_scale,
        6,
        SHELL_VAR_DEPTH_SCALE,
        SHELL_NAME_DEPTH_SCALE,
        depth_min,
        F_TWO,
    )?;
    float_item(
        c,
        depth_brightness,
        7,
        SHELL_VAR_DEPTH_BRIGHTNESS,
        SHELL_NAME_DEPTH_BRIGHTNESS,
        F_ZERO,
        F_ONE,
    )?;
    int_item(
        c,
        max_shells,
        8,
        SHELL_VAR_MAX_SHELLS,
        1,
        SHELL_MAX_SHELLS_MAX,
        SHELL_NAME_MAX_SHELLS,
    )?;

    for item in [
        title,
        space,
        enable,
        model_texture,
        shell_texture,
        near_plane,
        far_plane,
        dist_scale,
        depth_scale,
        depth_brightness,
        max_shells,
    ] {
        add_item(c, this, item)?;
    }
    Ok(this)
}

// --- Debug printf stubs (0x24d6d0, 0x250aa0). --------------------------------------------------

/// `void* VisualEffectsMenu_DebugPrintfStub(void* this, ...)` (0x24d6d0): the old body only
/// saves its variadic register arguments into a stack frame and returns its whole `a0`.
pub fn visual_effects_menu_debug_printf_stub(this: u64) -> u64 {
    this
}

/// `void* AIVisualEffectsMenu_DebugPrintfStub(void* this, ...)` (0x250aa0): the old body only
/// saves its variadic register arguments into a stack frame and returns its whole `a0`.
pub fn ai_visual_effects_menu_debug_printf_stub(this: u64) -> u64 {
    this
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_detail_system_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = detail_system_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_shell_renderer_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shell_renderer_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_visual_effects_menu_debug_printf_stub(c: &mut Cpu) {
    c.g[V0][0] = visual_effects_menu_debug_printf_stub(arg64(c, 0));
    ret(c);
}

fn a_ai_visual_effects_menu_debug_printf_stub(c: &mut Cpu) {
    c.g[V0][0] = ai_visual_effects_menu_debug_printf_stub(arg64(c, 0));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0024_9c68,
        a_detail_system_menu_ctor,
        "DetailSystemMenu_ctor",
    ),
    (
        0x0024_9f80,
        a_shell_renderer_menu_ctor,
        "ShellRendererMenu_ctor",
    ),
    (
        0x0024_d6d0,
        a_visual_effects_menu_debug_printf_stub,
        "VisualEffectsMenu_DebugPrintfStub",
    ),
    (
        0x0025_0aa0,
        a_ai_visual_effects_menu_debug_printf_stub,
        "AIVisualEffectsMenu_DebugPrintfStub",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_15`).
    const GATE: u32 = DATA + 0x33f0;
    const MAGIC: u32 = 0x5e24_0010;

    // Fixture range: DATA + 0xac_0000 .. DATA + 0xb0_0000.
    const F: u32 = DATA + 0xac_0000;
    const RESULT: u32 = F;
    const JOURNAL: u32 = F + 0x100;
    const OBJ: u32 = F + 0x2000;
    const OBJ_WORDS: u32 = 0x800 / 4;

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
                _ => full64(&mut r) & 0xffff_ffff_0000_0000,
            };
            c.g[A0][0] = hi | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            fix(c, &mut r, seed);
        });
    }

    // --- DetailSystemMenu_ctor. ---------------------------------------------------------------
    // Straight line: 25 calls (base, label, spacer, 1 int item, 9 float items, 12 add items).
    // Branches: normal return of every call and the unwind return at each of the 25 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0; item constructors receive
    // sign-extended item addresses, gp-relative variable pointers, bounds/labels in
    // a3/t0/t1 and raw f12/f13 bound bits.

    pair!(
        old_detail_system_menu_ctor,
        new_detail_system_menu_ctor,
        ssx3_ee::s06::f_00249c68__generated,
        a_detail_system_menu_ctor
    );

    #[test]
    fn detail_system_menu_ctor_boundary() {
        run(
            old_detail_system_menu_ctor,
            new_detail_system_menu_ctor,
            0x0024_9c68,
            25,
            4,
            &|_, _, _| {},
        );
    }

    // --- ShellRendererMenu_ctor. --------------------------------------------------------------
    // Straight line: 23 calls (base, label, spacer, 7 int items, 2 float items, 11 add items).
    // Branches: normal return of every call and the unwind return at each of the 23 calls in
    // turn; the vtable store sits between the base constructor and the label constructor, as
    // in the old body. Whole incoming `this` (with noncanonical upper words) is forwarded to
    // the page constructor and every addItem and returned in v0; the depth-scale float item's
    // lower bound is read from the seeded gp-relative `.lit4` word and the depth-brightness
    // item passes zero (the old `mtc1` of register 0).

    pair!(
        old_shell_renderer_menu_ctor,
        new_shell_renderer_menu_ctor,
        ssx3_ee::s06::f_00249f80__generated,
        a_shell_renderer_menu_ctor
    );

    #[test]
    fn shell_renderer_menu_ctor_boundary() {
        run(
            old_shell_renderer_menu_ctor,
            new_shell_renderer_menu_ctor,
            0x0024_9f80,
            23,
            4,
            &|c, r, _| {
                put32(c, GAME_GP.wrapping_sub(LIT_SHELL_DEPTH_MIN), r.edge_f32());
            },
        );
    }

    // --- VisualEffectsMenu_DebugPrintfStub. ---------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // none; returns the whole incoming a0 with arbitrary high words. The old body's variadic
    // register-save stores land only in the excluded stack window below sp.

    pair!(
        old_visual_effects_menu_debug_printf_stub,
        new_visual_effects_menu_debug_printf_stub,
        ssx3_ee::s06::f_0024d6d0__generated,
        a_visual_effects_menu_debug_printf_stub
    );

    #[test]
    fn visual_effects_menu_debug_printf_stub_boundary() {
        fakes::boundary_mapped(
            old_visual_effects_menu_debug_printf_stub,
            new_visual_effects_menu_debug_printf_stub,
            32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0024_d6d0u64, 0);
                c.pc = 0x0024_d6d0;
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AIVisualEffectsMenu_DebugPrintfStub. -------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // none; returns the whole incoming a0 with arbitrary high words. The old body's variadic
    // register-save stores land only in the excluded stack window below sp.

    pair!(
        old_ai_visual_effects_menu_debug_printf_stub,
        new_ai_visual_effects_menu_debug_printf_stub,
        ssx3_ee::s06::f_00250aa0__generated,
        a_ai_visual_effects_menu_debug_printf_stub
    );

    #[test]
    fn ai_visual_effects_menu_debug_printf_stub_boundary() {
        fakes::boundary_mapped(
            old_ai_visual_effects_menu_debug_printf_stub,
            new_ai_visual_effects_menu_debug_printf_stub,
            32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0025_0aa0u64, 0);
                c.pc = 0x0025_0aa0;
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
