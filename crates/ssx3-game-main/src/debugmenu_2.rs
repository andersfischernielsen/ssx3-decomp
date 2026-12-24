//! `debugmenu_2` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-debugmenu-2`): the flags/tube/AI-visual-effects menu constructors and
//! destructors, the menu focus wrappers and the AI visual-effects static ctor/dtor entries, plus
//! the memory-manager block-header initializer.
//!
//! The menu objects (`cFlagsMenu`, `cTubeMenu`, `cAIVisualEffectsMainMenu`), their embedded
//! `cMenuItem` rows, the `cMenu` vtable slot at `+0x12c`, the static `cAvalancheMenu` address and
//! the captions stay at their guest addresses and layouts, reached through the named offsets
//! below. Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes, so the call logs match the generated bodies'.
//!
//! Whole incoming lanes the old bodies leave live across a call are forwarded: the menu
//! destructors pass the whole `self` to the `MenuSysPage` base destructor and the whole `flags`
//! word; `AIVisualEffectsMainMenu_ctor` returns and passes the whole `self`; and the
//! `OnActivate`/`OnDeactivate` wrappers pass the whole incoming `self` (and `OnActivate` the whole
//! incoming `MenuSys*` in `a1`, which `MenuSysPage_OnActivate` stores at `self + 0x124`). The
//! `OnDeactivate` target ignores its incoming `a1`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and register leftovers
//! other than the live `v0` returned by the wrappers (the void destructors/global entries leave
//! the last callee's `v0` untouched, as the old bodies do). Kernel services: none. No function
//! is held out of `TYPED`.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MenuSysItem_dtor(self, flags)` (0x2ca280).
const MENU_SYS_ITEM_DTOR: u32 = 0x002c_a280;
/// `MenuSysPage_dtor(self, flags)` (0x2caa80).
const MENU_SYS_PAGE_DTOR: u32 = 0x002c_aa80;
/// `MenuSysPage_ctor(self)` (0x2caa58).
const MENU_SYS_PAGE_CTOR: u32 = 0x002c_aa58;
/// `MenuSysLabelItem_ctor(self, text)` (0x2cd2a0).
const MENU_SYS_LABEL_ITEM_CTOR: u32 = 0x002c_d2a0;
/// `MenuSysSpacerItem_ctor(self, width)` (0x2cd350).
const MENU_SYS_SPACER_ITEM_CTOR: u32 = 0x002c_d350;
/// `MenuSysSubmenuItem_ctor(self, submenu, text)` (0x2cccc8).
const MENU_SYS_SUBMENU_ITEM_CTOR: u32 = 0x002c_ccc8;
/// `MenuSysPage_InsertItem(self, item, index)` (0x2cbcc8).
const MENU_SYS_PAGE_INSERT_ITEM: u32 = 0x002c_bcc8;
/// `MenuSysPage_OnActivate(self, menuSys)` (0x2cbf60).
const MENU_SYS_PAGE_ON_ACTIVATE: u32 = 0x002c_bf60;
/// `MenuSysPage_OnDeactivate(self)` (0x2cbfd0).
const MENU_SYS_PAGE_ON_DEACTIVATE: u32 = 0x002c_bfd0;
/// `AIVisualEffectsMenus_StaticInitDestroy(construct, mask)` (0x250cb0).
const AI_VISUAL_EFFECTS_MENUS_STATIC_INIT_DESTROY: u32 = 0x0025_0cb0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cMenu` vtable pointer at `self + 0x12c`.
const MENU_VTABLE: u32 = 0x12c;

/// Embedded row offsets (`cMenuItem` destructor takes flags 2).
const ITEM_DTOR_FLAGS: u64 = 2;

/// `cFlagsMenu` rows.
const FLAGS_TITLE_ITEM: u32 = 0x130;
const FLAGS_SPACE_ITEM: u32 = 0x14c;
const FLAGS_ENABLE_UPDATE_ITEM: u32 = 0x164;
const FLAGS_ENABLE_RENDER_ITEM: u32 = 0x194;

/// `cTubeMenu` rows.
const TUBE_TITLE_ITEM: u32 = 0x130;
const TUBE_SPACE_ITEM: u32 = 0x14c;
const TUBE_ENABLE_ITEM: u32 = 0x164;
const TUBE_SCALE_WIDTH_ITEM: u32 = 0x194;
const TUBE_SCALE_HEIGHT_ITEM: u32 = 0x1c8;
const TUBE_R_ITEM: u32 = 0x1fc;
const TUBE_G_ITEM: u32 = 0x22c;
const TUBE_B_ITEM: u32 = 0x25c;

/// `cAIVisualEffectsMainMenu` rows.
const AI_TITLE_ITEM: u32 = 0x130;
const AI_SPACE_ITEM: u32 = 0x14c;
const AI_AVALANCHE_ITEM: u32 = 0x164;
const AI_SPACE_WIDTH: u64 = 0x28;
const AI_VISUAL_EFFECTS_MAIN_MENU_VTABLE: u32 = 0x0047_ffe8;
const AI_VISUAL_EFFECTS_TITLE_TEXT: u32 = 0x0047_ffb0;
const AVALANCHE_MENU: u32 = 0x004d_1c88;
const AVALANCHE_EFFECTS_TEXT: u32 = 0x0047_ffd0;

/// `MenuSysPage_InsertItem` index `-1` (whole 64-bit negative index appends).
const INSERT_AT_END: u64 = u64::MAX;

/// Heap block header (`MEMBlock`, 0x10 bytes): magic, flags, size, next, prev.
const BLOCK_MAGIC: u32 = 0x00;
const BLOCK_FLAGS: u32 = 0x02;
const BLOCK_SIZE: u32 = 0x04;
const BLOCK_NEXT: u32 = 0x08;
const BLOCK_PREV: u32 = 0x0c;
const BLOCK_HEADER_SIZE: u32 = 0x10;
/// The allocated "MB" block tag written at `+0`.
const BLOCK_TAG_MB: u16 = 0x424d;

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

// --- FlagsMenu_dtor (0x24ff28). ----------------------------------------------------------------

/// `void FlagsMenu_dtor(FlagsMenu* self, int flags)` (0x24ff28): destroy the four embedded
/// rows in reverse order as `MenuSysItem`s with flags 2, then the `MenuSysPage` base with the
/// whole 64-bit `flags` word.
pub fn flags_menu_dtor(c: &mut Cpu, self_full: u64, flags: u64) -> R<()> {
    let this = self_full as u32;
    for offset in [
        FLAGS_ENABLE_RENDER_ITEM,
        FLAGS_ENABLE_UPDATE_ITEM,
        FLAGS_SPACE_ITEM,
        FLAGS_TITLE_ITEM,
    ] {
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
        )?;
    }
    call_full(c, MENU_SYS_PAGE_DTOR, [self_full, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- TubeMenu_dtor (0x250090). ----------------------------------------------------------------

/// `void TubeMenu_dtor(TubeMenu* self, int flags)` (0x250090): destroy the eight embedded
/// rows in reverse order as `MenuSysItem`s with flags 2, then the `MenuSysPage` base with the
/// whole 64-bit `flags` word.
pub fn tube_menu_dtor(c: &mut Cpu, self_full: u64, flags: u64) -> R<()> {
    let this = self_full as u32;
    for offset in [
        TUBE_B_ITEM,
        TUBE_G_ITEM,
        TUBE_R_ITEM,
        TUBE_SCALE_HEIGHT_ITEM,
        TUBE_SCALE_WIDTH_ITEM,
        TUBE_ENABLE_ITEM,
        TUBE_SPACE_ITEM,
        TUBE_TITLE_ITEM,
    ] {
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
        )?;
    }
    call_full(c, MENU_SYS_PAGE_DTOR, [self_full, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- AIVisualEffectsMainMenu_ctor (0x2509d8). -------------------------------------------------

/// `cAIVisualEffectsMainMenu* AIVisualEffectsMainMenu_ctor(AIVisualEffectsMainMenu* self)`
/// (0x2509d8): construct the `MenuSysPage` base, install the subclass vtable at `+0x12c`,
/// construct the title, spacer and Avalanche submenu rows, insert the submenu at index `-1`,
/// and return the whole incoming `self`.
pub fn aivisual_effects_main_menu_ctor(c: &mut Cpu, self_full: u64) -> R<u64> {
    let this = self_full as u32;
    call_full(c, MENU_SYS_PAGE_CTOR, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(
        this.wrapping_add(MENU_VTABLE),
        AI_VISUAL_EFFECTS_MAIN_MENU_VTABLE as u64,
    );

    let title = sx(this.wrapping_add(AI_TITLE_ITEM));
    call_full(
        c,
        MENU_SYS_LABEL_ITEM_CTOR,
        [title, AI_VISUAL_EFFECTS_TITLE_TEXT as u64, 0, 0, 0, 0, 0, 0],
    )?;

    let space = sx(this.wrapping_add(AI_SPACE_ITEM));
    call_full(
        c,
        MENU_SYS_SPACER_ITEM_CTOR,
        [space, AI_SPACE_WIDTH, 0, 0, 0, 0, 0, 0],
    )?;

    let avalanche = sx(this.wrapping_add(AI_AVALANCHE_ITEM));
    call_full(
        c,
        MENU_SYS_SUBMENU_ITEM_CTOR,
        [
            avalanche,
            AVALANCHE_MENU as u64,
            AVALANCHE_EFFECTS_TEXT as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    call_full(
        c,
        MENU_SYS_PAGE_INSERT_ITEM,
        [self_full, avalanche, INSERT_AT_END, 0, 0, 0, 0, 0],
    )?;
    Ok(self_full)
}

// --- AIVisualEffectsMainMenu_OnActivate / OnDeactivate. ---------------------------------------

/// `void AIVisualEffectsMainMenu_OnActivate(AIVisualEffectsMainMenu* self, cMenuSys* menuSys)`
/// (0x250a60): forward `self` and the whole incoming `menuSys` word to
/// `MenuSysPage_OnActivate`; the callee's `v0` stays live.
pub fn aivisual_effects_main_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void AIVisualEffectsMainMenu_OnDeactivate(AIVisualEffectsMainMenu* self)`
/// (0x250a80): call `MenuSysPage_OnDeactivate(self)`; the callee's `v0` stays live.
pub fn aivisual_effects_main_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- AvalancheMenu_OnActivate / OnDeactivate. -------------------------------------------------

/// `void AvalancheMenu_OnActivate(AvalancheMenu* self, cMenuSys* menuSys)` (0x2515f0):
/// forward `self` and the whole incoming `menuSys` word to `MenuSysPage_OnActivate`.
pub fn avalanche_menu_on_activate(c: &mut Cpu, self_full: u64, menu_sys: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_ACTIVATE,
        [self_full, menu_sys, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void AvalancheMenu_OnDeactivate(AvalancheMenu* self)` (0x251610): call
/// `MenuSysPage_OnDeactivate(self)`.
pub fn avalanche_menu_on_deactivate(c: &mut Cpu, self_full: u64) -> R<()> {
    call_full(
        c,
        MENU_SYS_PAGE_ON_DEACTIVATE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- AIVisualEffectsMainMenu_dtor (0x251630). -------------------------------------------------

/// `void AIVisualEffectsMainMenu_dtor(AIVisualEffectsMainMenu* self, int flags)`
/// (0x251630): destroy the Avalanche submenu, spacer and title rows as `MenuSysItem`s with
/// flags 2, then the `MenuSysPage` base with the whole 64-bit `flags` word.
pub fn aivisual_effects_main_menu_dtor(c: &mut Cpu, self_full: u64, flags: u64) -> R<()> {
    let this = self_full as u32;
    for offset in [AI_AVALANCHE_ITEM, AI_SPACE_ITEM, AI_TITLE_ITEM] {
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
        )?;
    }
    call_full(c, MENU_SYS_PAGE_DTOR, [self_full, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- AIVisualEffectsMenus_GlobalCtors / GlobalDtors. ------------------------------------------

/// `void AIVisualEffectsMenus_GlobalCtors(void)` (0x251690): run the unit's static
/// constructors with `(construct = 1, mask = 0xffff)`.
pub fn aivisual_effects_menus_global_ctors(c: &mut Cpu) -> R<()> {
    call_full(
        c,
        AI_VISUAL_EFFECTS_MENUS_STATIC_INIT_DESTROY,
        [1, 0xffff, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void AIVisualEffectsMenus_GlobalDtors(void)` (0x2516b0): run the unit's static
/// destructors with `(construct = 0, mask = 0xffff)`.
pub fn aivisual_effects_menus_global_dtors(c: &mut Cpu) -> R<()> {
    call_full(
        c,
        AI_VISUAL_EFFECTS_MENUS_STATIC_INIT_DESTROY,
        [0, 0xffff, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- MEM_InitBlockHeader (0x2516d0). ----------------------------------------------------------

/// `void* MEM_InitBlockHeader(MEMBlock* block, const char* name, uint32 size, int info_size,
/// uint16 flags, uint32 prev, uint32 next)` (0x2516d0): write the "MB" tag, flags, size, next
/// and prev fields of the heap block header and return `size + 0x10` sign-extended. `name` and
/// `info_size` are not stored.
pub fn mem_init_block_header(
    c: &mut Cpu,
    block: u32,
    size: u32,
    flags: u16,
    prev: u32,
    next: u32,
) -> u32 {
    c.sw(block.wrapping_add(BLOCK_PREV), prev as u64);
    c.sh(block.wrapping_add(BLOCK_MAGIC), BLOCK_TAG_MB as u64);
    let total = size.wrapping_add(BLOCK_HEADER_SIZE);
    c.sh(block.wrapping_add(BLOCK_FLAGS), flags as u64);
    c.sw(block.wrapping_add(BLOCK_NEXT), next as u64);
    c.sw(block.wrapping_add(BLOCK_SIZE), size as u64);
    total
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, value: u32) {
    set_ret(c, value);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_flags_menu_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flags_menu_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_tube_menu_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tube_menu_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_aivisual_effects_main_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = aivisual_effects_main_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_aivisual_effects_main_menu_on_activate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = aivisual_effects_main_menu_on_activate(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_aivisual_effects_main_menu_on_deactivate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = aivisual_effects_main_menu_on_deactivate(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_avalanche_menu_on_activate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_menu_on_activate(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_avalanche_menu_on_deactivate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_menu_on_deactivate(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_aivisual_effects_main_menu_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = aivisual_effects_main_menu_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_aivisual_effects_menus_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = aivisual_effects_menus_global_ctors(c);
    done_void(c, ra, r);
}

fn a_aivisual_effects_menus_global_dtors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = aivisual_effects_menus_global_dtors(c);
    done_void(c, ra, r);
}

fn a_mem_init_block_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mem_init_block_header(
        c,
        arg(c, 0),
        arg(c, 2),
        arg(c, 4) as u16,
        arg(c, 5),
        arg(c, 6),
    );
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0024_ff28, a_flags_menu_dtor, "FlagsMenu_dtor"),
    (0x0025_0090, a_tube_menu_dtor, "TubeMenu_dtor"),
    (
        0x0025_09d8,
        a_aivisual_effects_main_menu_ctor,
        "AIVisualEffectsMainMenu_ctor",
    ),
    (
        0x0025_0a60,
        a_aivisual_effects_main_menu_on_activate,
        "AIVisualEffectsMainMenu_OnActivate",
    ),
    (
        0x0025_0a80,
        a_aivisual_effects_main_menu_on_deactivate,
        "AIVisualEffectsMainMenu_OnDeactivate",
    ),
    (
        0x0025_15f0,
        a_avalanche_menu_on_activate,
        "AvalancheMenu_OnActivate",
    ),
    (
        0x0025_1610,
        a_avalanche_menu_on_deactivate,
        "AvalancheMenu_OnDeactivate",
    ),
    (
        0x0025_1630,
        a_aivisual_effects_main_menu_dtor,
        "AIVisualEffectsMainMenu_dtor",
    ),
    (
        0x0025_1690,
        a_aivisual_effects_menus_global_ctors,
        "AIVisualEffectsMenus_GlobalCtors",
    ),
    (
        0x0025_16b0,
        a_aivisual_effects_menus_global_dtors,
        "AIVisualEffectsMenus_GlobalDtors",
    ),
    (0x0025_16d0, a_mem_init_block_header, "MEM_InitBlockHeader"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `debugmenu_2`).
    const GATE: u32 = DATA + 0x3320;
    const MAGIC: u32 = 0x5e24_0003;

    // This module's fixture range: DATA + 0x780000 .. DATA + 0x7c0000.
    const FIX: u32 = DATA + 0x78_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x0100;
    const SELF: u32 = FIX + 0x2000;
    const BLOCK: u32 = FIX + 0x3000;

    const CFG_FAKE_RET: u32 = 0x00;
    const CFG_UNWIND_AT: u32 = 0x08;
    const CFG_CALL_INDEX: u32 = 0x0c;
    const UNWOUND: u32 = 0xdead_0000;

    const ENTRY_FLAGS_DTOR: u32 = 0x0024_ff28;
    const ENTRY_TUBE_DTOR: u32 = 0x0025_0090;
    const ENTRY_AI_CTOR: u32 = 0x0025_09d8;
    const ENTRY_AI_ACTIVATE: u32 = 0x0025_0a60;
    const ENTRY_AI_DEACTIVATE: u32 = 0x0025_0a80;
    const ENTRY_AVALANCHE_ACTIVATE: u32 = 0x0025_15f0;
    const ENTRY_AVALANCHE_DEACTIVATE: u32 = 0x0025_1610;
    const ENTRY_AI_DTOR: u32 = 0x0025_1630;
    const ENTRY_GLOBAL_CTORS: u32 = 0x0025_1690;
    const ENTRY_GLOBAL_DTORS: u32 = 0x0025_16b0;
    const ENTRY_INIT_BLOCK: u32 = 0x0025_16d0;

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

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_finish(c: &mut Cpu) {
        let index = c.bus.read32(CFG + CFG_CALL_INDEX);
        c.bus.write32(CFG + CFG_CALL_INDEX, index.wrapping_add(1));
        c.g[V0][0] = c.bus.read64(CFG + CFG_FAKE_RET);
        let unwind_at = c.bus.read32(CFG + CFG_UNWIND_AT);
        c.pc = if index == unwind_at {
            UNWOUND
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                fake_finish(c);
            }
        };
    }

    gated_fake!(fake_menu_sys_item_dtor, s09, f_002ca280__generated);
    gated_fake!(fake_menu_sys_page_dtor, s09, f_002caa80__generated);
    gated_fake!(fake_menu_sys_page_ctor, s09, f_002caa58__generated);
    gated_fake!(fake_menu_sys_label_item_ctor, s09, f_002cd2a0__generated);
    gated_fake!(fake_menu_sys_spacer_item_ctor, s09, f_002cd350__generated);
    gated_fake!(fake_menu_sys_submenu_item_ctor, s09, f_002cccc8__generated);
    gated_fake!(fake_menu_sys_page_insert_item, s09, f_002cbcc8__generated);
    gated_fake!(fake_menu_sys_page_on_activate, s09, f_002cbf60__generated);
    gated_fake!(fake_menu_sys_page_on_deactivate, s09, f_002cbfd0__generated);
    gated_fake!(
        fake_ai_visual_effects_menus_static_init_destroy,
        s06,
        f_00250cb0__generated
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
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA58),
                fake_menu_sys_page_ctor,
                prev_cell(fake_menu_sys_page_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD2A0),
                fake_menu_sys_label_item_ctor,
                prev_cell(fake_menu_sys_label_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CD350),
                fake_menu_sys_spacer_item_ctor,
                prev_cell(fake_menu_sys_spacer_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CCCC8),
                fake_menu_sys_submenu_item_ctor,
                prev_cell(fake_menu_sys_submenu_item_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CBCC8),
                fake_menu_sys_page_insert_item,
                prev_cell(fake_menu_sys_page_insert_item),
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
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00250CB0),
                fake_ai_visual_effects_menus_static_init_destroy,
                prev_cell(fake_ai_visual_effects_menus_static_init_destroy),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(CFG + CFG_CALL_INDEX, 0);
        c.bus.write32(CFG + CFG_UNWIND_AT, u32::MAX);
        c.bus.write64(CFG + CFG_FAKE_RET, 0);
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

    // --- FlagsMenu_dtor. ----------------------------------------------------------------------
    // Branches: straight-line five calls (four row destructors at +0x194/+0x164/+0x14c/+0x130
    // with flags 2, then the base destructor with the whole self and flags); whole 64-bit self
    // and flags with high garbage and flag bit 0; unwinds at call 0..4 and none; live v0 from
    // the final callee.

    pair_result!(
        old_flags_menu_dtor,
        new_flags_menu_dtor,
        ssx3_ee::s06::f_0024ff28__generated,
        a_flags_menu_dtor
    );

    #[test]
    fn flags_menu_dtor_boundary() {
        fakes::boundary(old_flags_menu_dtor, new_flags_menu_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FLAGS_DTOR);
            fill(c, &mut r, SELF, 0x200 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 2,
                2 => 0xdead_beef_0000_0001,
                _ => full64(&mut r),
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
            let m = seed % 8;
            put32(c, CFG + CFG_UNWIND_AT, if m <= 4 { m } else { u32::MAX });
        });
    }

    // --- TubeMenu_dtor. -----------------------------------------------------------------------
    // Branches: straight-line nine calls (eight row destructors at
    // +0x25c/+0x22c/+0x1fc/+0x1c8/+0x194/+0x164/+0x14c/+0x130 with flags 2, then the base
    // destructor with the whole self and flags); whole 64-bit self and flags with high garbage
    // and flag bit 0; unwinds at call 0..8 and none; live v0 from the final callee.

    pair_result!(
        old_tube_menu_dtor,
        new_tube_menu_dtor,
        ssx3_ee::s06::f_00250090__generated,
        a_tube_menu_dtor
    );

    #[test]
    fn tube_menu_dtor_boundary() {
        fakes::boundary(old_tube_menu_dtor, new_tube_menu_dtor, 44, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_TUBE_DTOR);
            fill(c, &mut r, SELF, 0x300 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 2,
                2 => 0xdead_beef_0000_0001,
                _ => full64(&mut r),
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
            let m = seed % 11;
            put32(c, CFG + CFG_UNWIND_AT, if m <= 8 { m } else { u32::MAX });
        });
    }

    // --- AIVisualEffectsMainMenu_ctor. --------------------------------------------------------
    // Branches: straight-line five calls (MenuSysPage_ctor with the whole self, the +0x12c
    // vtable store, label ctor at +0x130 with 0x47ffb0, spacer ctor at +0x14c with 0x28, submenu
    // ctor at +0x164 with 0x4d1c88/0x47ffd0, InsertItem with whole self, submenu pointer and
    // whole 64-bit index -1); the whole self return with high garbage; unwinds at call 0..4 and
    // none.

    pair_result!(
        old_aivisual_effects_main_menu_ctor,
        new_aivisual_effects_main_menu_ctor,
        ssx3_ee::s06::f_002509d8__generated,
        a_aivisual_effects_main_menu_ctor
    );

    #[test]
    fn aivisual_effects_main_menu_ctor_boundary() {
        fakes::boundary(
            old_aivisual_effects_main_menu_ctor,
            new_aivisual_effects_main_menu_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_AI_CTOR);
                fill(c, &mut r, SELF, 0x200 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
                let m = seed % 8;
                put32(c, CFG + CFG_UNWIND_AT, if m <= 4 { m } else { u32::MAX });
            },
        );
    }

    // --- AIVisualEffectsMainMenu_OnActivate. --------------------------------------------------
    // Branches: one forwarding call (`MenuSysPage_OnActivate(self, menuSys)`) with whole 64-bit
    // self and menuSys and high garbage in both; unwind at call 0 and none; live whole v0 from
    // the callee survives the wrapper.

    pair_result!(
        old_aivisual_effects_main_menu_on_activate,
        new_aivisual_effects_main_menu_on_activate,
        ssx3_ee::s06::f_00250a60__generated,
        a_aivisual_effects_main_menu_on_activate
    );

    #[test]
    fn aivisual_effects_main_menu_on_activate_boundary() {
        fakes::boundary(
            old_aivisual_effects_main_menu_on_activate,
            new_aivisual_effects_main_menu_on_activate,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_AI_ACTIVATE);
                fill(c, &mut r, SELF, 0x200 / 4);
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
            },
        );
    }

    // --- AIVisualEffectsMainMenu_OnDeactivate. ------------------------------------------------
    // Branches: one forwarding call (`MenuSysPage_OnDeactivate(self)`) with whole 64-bit self
    // and high garbage; unwind at call 0 and none; live whole v0 from the callee survives.

    pair_result!(
        old_aivisual_effects_main_menu_on_deactivate,
        new_aivisual_effects_main_menu_on_deactivate,
        ssx3_ee::s06::f_00250a80__generated,
        a_aivisual_effects_main_menu_on_deactivate
    );

    #[test]
    fn aivisual_effects_main_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_aivisual_effects_main_menu_on_deactivate,
            new_aivisual_effects_main_menu_on_deactivate,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_AI_DEACTIVATE);
                fill(c, &mut r, SELF, 0x200 / 4);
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
            },
        );
    }

    // --- AvalancheMenu_OnActivate. ------------------------------------------------------------
    // Branches: one forwarding call (`MenuSysPage_OnActivate(self, menuSys)`) with whole 64-bit
    // self and menuSys and high garbage in both; unwind at call 0 and none; live whole v0 from
    // the callee survives the wrapper.

    pair_result!(
        old_avalanche_menu_on_activate,
        new_avalanche_menu_on_activate,
        ssx3_ee::s06::f_002515f0__generated,
        a_avalanche_menu_on_activate
    );

    #[test]
    fn avalanche_menu_on_activate_boundary() {
        fakes::boundary(
            old_avalanche_menu_on_activate,
            new_avalanche_menu_on_activate,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_AVALANCHE_ACTIVATE);
                fill(c, &mut r, SELF, 0x200 / 4);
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
            },
        );
    }

    // --- AvalancheMenu_OnDeactivate. ----------------------------------------------------------
    // Branches: one forwarding call (`MenuSysPage_OnDeactivate(self)`) with whole 64-bit self
    // and high garbage; unwind at call 0 and none; live whole v0 from the callee survives.

    pair_result!(
        old_avalanche_menu_on_deactivate,
        new_avalanche_menu_on_deactivate,
        ssx3_ee::s06::f_00251610__generated,
        a_avalanche_menu_on_deactivate
    );

    #[test]
    fn avalanche_menu_on_deactivate_boundary() {
        fakes::boundary(
            old_avalanche_menu_on_deactivate,
            new_avalanche_menu_on_deactivate,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_AVALANCHE_DEACTIVATE);
                fill(c, &mut r, SELF, 0x200 / 4);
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
            },
        );
    }

    // --- AIVisualEffectsMainMenu_dtor. --------------------------------------------------------
    // Branches: straight-line four calls (row destructors at +0x164/+0x14c/+0x130 with flags 2,
    // then the base destructor with the whole self and flags); whole 64-bit self and flags with
    // high garbage and flag bit 0; unwinds at call 0..3 and none; live v0 from the final callee.

    pair_result!(
        old_aivisual_effects_main_menu_dtor,
        new_aivisual_effects_main_menu_dtor,
        ssx3_ee::s06::f_00251630__generated,
        a_aivisual_effects_main_menu_dtor
    );

    #[test]
    fn aivisual_effects_main_menu_dtor_boundary() {
        fakes::boundary(
            old_aivisual_effects_main_menu_dtor,
            new_aivisual_effects_main_menu_dtor,
            36,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_AI_DTOR);
                fill(c, &mut r, SELF, 0x200 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = match seed % 4 {
                    0 => 0,
                    1 => 2,
                    2 => 0xdead_beef_0000_0001,
                    _ => full64(&mut r),
                };
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
                let m = seed % 6;
                put32(c, CFG + CFG_UNWIND_AT, if m <= 3 { m } else { u32::MAX });
            },
        );
    }

    // --- AIVisualEffectsMenus_GlobalCtors. ----------------------------------------------------
    // Branches: one call with `(construct = 1, mask = 0xffff)`; unwind at call 0 and none; live
    // whole v0 from the callee survives.

    pair_result!(
        old_aivisual_effects_menus_global_ctors,
        new_aivisual_effects_menus_global_ctors,
        ssx3_ee::s06::f_00251690__generated,
        a_aivisual_effects_menus_global_ctors
    );

    #[test]
    fn aivisual_effects_menus_global_ctors_boundary() {
        fakes::boundary(
            old_aivisual_effects_menus_global_ctors,
            new_aivisual_effects_menus_global_ctors,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GLOBAL_CTORS);
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
                put32(
                    c,
                    CFG + CFG_UNWIND_AT,
                    if seed % 4 == 0 { 0 } else { u32::MAX },
                );
            },
        );
    }

    // --- AIVisualEffectsMenus_GlobalDtors. ----------------------------------------------------
    // Branches: one call with `(construct = 0, mask = 0xffff)`; unwind at call 0 and none; live
    // whole v0 from the callee survives.

    pair_result!(
        old_aivisual_effects_menus_global_dtors,
        new_aivisual_effects_menus_global_dtors,
        ssx3_ee::s06::f_002516b0__generated,
        a_aivisual_effects_menus_global_dtors
    );

    #[test]
    fn aivisual_effects_menus_global_dtors_boundary() {
        fakes::boundary(
            old_aivisual_effects_menus_global_dtors,
            new_aivisual_effects_menus_global_dtors,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GLOBAL_DTORS);
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                put64(c, CFG + CFG_FAKE_RET, full64(&mut r));
                put32(
                    c,
                    CFG + CFG_UNWIND_AT,
                    if seed % 4 == 0 { 0 } else { u32::MAX },
                );
            },
        );
    }

    // --- MEM_InitBlockHeader. -----------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // none; low-word size/flags/prev/next with random high halves, the "MB" tag, the 16-byte
    // return size sign-extended, and aligned block addresses.

    pair_result!(
        old_mem_init_block_header,
        new_mem_init_block_header,
        ssx3_ee::s06::f_002516d0__generated,
        a_mem_init_block_header
    );

    #[test]
    fn mem_init_block_header_boundary() {
        fakes::boundary_mapped(
            old_mem_init_block_header,
            new_mem_init_block_header,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_INIT_BLOCK);
                let block = BLOCK + (seed % 4) * 0x40;
                fill(c, &mut r, block, 0x20 / 4);
                let size = match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ff00,
                    2 => (r.next_u32() & 0x00ff_fff0) | 1,
                    _ => r.next_u32(),
                };
                let flags = match seed % 4 {
                    0 => 0,
                    1 => 0x8000,
                    2 => 0x424d,
                    _ => r.next_u32() as u16,
                };
                let prev = r.next_u32();
                let next = r.next_u32();
                c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | size as u64;
                c.g[T0][0] = ((r.next_u32() as u64) << 32) | flags as u64;
                c.g[T1][0] = ((r.next_u32() as u64) << 32) | prev as u64;
                c.g[T2][0] = ((r.next_u32() as u64) << 32) | next as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
