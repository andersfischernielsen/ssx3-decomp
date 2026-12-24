//! `quadtree_7` (world painter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-7`): the GameLink mutex/thread helpers and platform
//! function table setup, the `cPS2MemCard` initializer, request wrappers and the delete-save
//! request.
//!
//! The `cPS2MemCard` object stays in guest RAM at its real layout (`+0x1c` save slot, `+0x2c`
//! buffer, `+0x20` size, `+0x3c` active, ASCII directory/file/path buffers at `+0xb9`/`+0xf9`/
//! `+0x79`/`+0x139`, slot names at `+0x1b0` with stride `0x78`, directory entry at `+0x480`,
//! directory table at `+0x4c0`, icon directory at `+0x14c0`, ports at `+0x17c` stride `0x14`)
//! and the gp-relative `sceMc` words (`gp+0x848..0x854`) are read/written through the named
//! offsets below. Calls into code that is still register-level stay `call_full` calls by
//! address with whole 64-bit argument lanes, so the call logs match the generated bodies'
//! (same-unit calls included); `GameLink_DestroyMutex` forwards the whole incoming mutex lane
//! to both calls, and `cPS2MemCard_DoDeleteSave` forwards the whole incoming `self` lane to
//! `SetState` while using its low word for addresses.
//!
//! The `cPS2MemCard_Init` port-record loop keeps the original two-iteration shape and its
//! back-edge event check at `0x002c_4128`; the native body charges no cycles, so the 60 Hz
//! boundary fixture never makes an event due. `GameLink_SetupPlatformFuncs` is a leaf that
//! fills 22 consecutive function-table words from `+4` to `+0x58`; its adapter keeps the
//! constant `v0` (`0x002c2bb8`) the old body leaves in the return register.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, `mult` LO/HI leftovers, and the other
//! compiled-code register leftovers (the stored function-table pointers in `a1`..`t8`). Kernel
//! services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GAME_LINK_FREE: u32 = 0x002c_28f8;
const MUTEX_DESTROY: u32 = 0x003e_56e0;
const MUTEX_LOCK: u32 = 0x003e_5700;
const MUTEX_UNLOCK: u32 = 0x003e_5760;
const MEM_FILL: u32 = 0x003e_6448;
const STRCPY: u32 = 0x0041_66f4;
const SPRINTF: u32 = 0x0041_7828;
const SET_STATE: u32 = 0x002c_48c0;

// --- Guest layouts, tables and constants. ------------------------------------------------------

/// `"%s/%s"`: the path format literal.
const PATH_FMT: u32 = 0x004a_3948;

/// The `GameLink_SetupPlatformFuncs` table entries, in the old body's store order
/// (relative offset, function address).
const PLATFORM_FUNCS: [(u32, u32); 22] = [
    (0x0c, 0x0041_65a8), // strcmp
    (0x08, STRCPY),
    (0x04, 0x0041_6810), // strlen
    (0x20, 0x002c_29d0), // GameLink_CreateThread
    (0x24, 0x002c_2aa8), // GameLink_DestroyThread
    (0x28, 0x002c_2b08), // GameLink_Yield
    (0x2c, 0x002c_2b28), // GameLink_CreateMutex
    (0x30, 0x002c_2b68), // GameLink_DestroyMutex
    (0x3c, 0x002c_28c0), // GameLink_Alloc
    (0x38, 0x002c_2bb8), // GameLink_UnlockMutex
    (0x40, 0x002c_2940), // GameLink_Realloc
    (0x44, GAME_LINK_FREE),
    (0x48, 0x0041_6210), // memset
    (0x50, 0x0041_610c), // memmove
    (0x54, 0x0041_5fc8), // memcmp
    (0x4c, 0x0041_605c), // memcpy
    (0x58, 0x002c_28a0), // GameLink_GetTicks
    (0x14, 0x0041_87a0), // atof
    (0x10, 0x0041_87c0), // atoi
    (0x1c, 0x0041_87e8), // bsearch
    (0x18, 0x0041_8ef8), // qsort
    (0x34, 0x002c_2b98), // GameLink_LockMutex
];

// `cPS2MemCard` fields (named after the old unit's constants).
const MCU_STATE: u32 = 0x04;
const MCU_TITLE_BREAK: u32 = 0x08;
const MCU_PORT: u32 = 0x0c;
const MCU_PORT2: u32 = 0x10;
const MCU_COUNT: u32 = 0x14;
const MCU_RESULT: u32 = 0x18;
const MCU_SLOT: u32 = 0x1c;
const MCU_SIZE: u32 = 0x20;
const MCU_EXPECT: u32 = 0x24;
const MCU_INDEX: u32 = 0x28;
const MCU_BUFFER: u32 = 0x2c;
const MCU_ASYNC_A: u32 = 0x30;
const MCU_ASYNC_B: u32 = 0x34;
const MCU_HANDLE: u32 = 0x38;
const MCU_ACTIVE: u32 = 0x3c;
const MCU_BUSY: u32 = 0x40;
const MCU_REQ_1E: u32 = 0x44;
const MCU_REQ_18: u32 = 0x48;
const MCU_WORD_4C: u32 = 0x4c;
const MCU_DIR_COUNT: u32 = 0x50;
const MCU_LIST_RESULT: u32 = 0x54;
const MCU_PATH: u32 = 0x79;
const MCU_DIR: u32 = 0xb9;
const MCU_FILE: u32 = 0xf9;
const MCU_LIST_NAME: u32 = 0x139;
const MCU_PORTS: u32 = 0x17c;
const MCU_PORT_INFO_SIZE: u32 = 0x14;
const MCU_ENTRIES: u32 = 0x1a4;
const MCU_ENTRY_SIZE: u32 = 0x78;
const MCU_ENTRY_COUNT: u32 = 6;
const MCU_ENTRY_NAME: u32 = 0x0c;
const MCU_DIR_ENTRY: u32 = 0x480;
const MCU_DIR_TABLE: u32 = 0x4c0;
const MCU_ICON_DIR: u32 = 0x14c0;
const MCU_OPEN_MODE: u32 = 0x14e0;
const MCU_SEEK_OFFSET: u32 = 0x14e4;
const MCU_SEEK_ORIGIN: u32 = 0x14e8;

/// `gp`-relative `sceMc` result words.
const MCU_GP_TYPE: u32 = 0x848;
const MCU_GP_FREE: u32 = 0x84c;
const MCU_GP_RESULT: u32 = 0x850;
const MCU_GP_FORMAT: u32 = 0x854;

/// `cPS2MemCard_Init`'s port-record loop back-edge head.
const MC_INIT_PORTS_HEAD: u32 = 0x002c_4128;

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

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Sign-extended 32-bit add as the generated bodies leave it (`sx(lo + hi)`).
fn sx_add(lo: u32, hi: u32) -> u64 {
    sx(lo.wrapping_add(hi)) as u64
}

// --- GameLink_DestroyMutex (0x2c2b68). ---------------------------------------------------------

/// `void GameLink_DestroyMutex(void* mutex)` (0x2c2b68): destroy the mutex, then free its
/// block; both calls receive the whole incoming mutex lane.
pub fn game_link_destroy_mutex(c: &mut Cpu, mutex: u64) -> R<()> {
    call_full(c, MUTEX_DESTROY, [mutex, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, GAME_LINK_FREE, [mutex, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameLink_LockMutex (0x2c2b98). ------------------------------------------------------------

/// `void GameLink_LockMutex(void* mutex)` (0x2c2b98): `MUTEX_lock(mutex)`.
pub fn game_link_lock_mutex(c: &mut Cpu, mutex: u64) -> R<()> {
    call_full(c, MUTEX_LOCK, [mutex, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameLink_UnlockMutex (0x2c2bb8). ----------------------------------------------------------

/// `void GameLink_UnlockMutex(void* mutex)` (0x2c2bb8): `MUTEX_unlock(mutex)`.
pub fn game_link_unlock_mutex(c: &mut Cpu, mutex: u64) -> R<()> {
    call_full(c, MUTEX_UNLOCK, [mutex, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameLink_SetupPlatformFuncs (0x2c2bd8). ---------------------------------------------------

/// `void GameLink_SetupPlatformFuncs(GameLinkFuncs* t)` (0x2c2bd8): fill the platform function
/// table at `t` (`+4`..`+0x58`). Leaf: no calls.
pub fn game_link_setup_platform_funcs(c: &mut Cpu, t: u32) {
    for (off, func) in PLATFORM_FUNCS {
        wr32(c, t.wrapping_add(off), func);
    }
}

// --- cPS2MemCard_Init (0x2c4050). --------------------------------------------------------------

/// `void cPS2MemCard_Init(cPS2MemCard* self)` (0x2c4050): reset the card object's state,
/// ports, request words and the `sceMc` result globals, clear the name/path/directory buffers
/// and both port records (with the original loop back-edge event check), and clear the
/// directory entry, save-slot table, directory table and icon directory.
pub fn c_ps2_mem_card_init(c: &mut Cpu, card: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    wr32(c, card.wrapping_add(MCU_TITLE_BREAK), 0x1c);
    wr32(c, card.wrapping_add(MCU_STATE), 0);
    wr32(c, card.wrapping_add(MCU_PORT), 0);
    wr32(c, card.wrapping_add(MCU_PORT2), 0);
    wr32(c, card.wrapping_add(MCU_BUSY), 0);
    wr32(c, card.wrapping_add(MCU_WORD_4C), 0);
    wr32(c, gp.wrapping_add(MCU_GP_TYPE), 0);
    wr32(c, gp.wrapping_add(MCU_GP_FREE), 0);
    wr32(c, gp.wrapping_add(MCU_GP_RESULT), 0);
    wr32(c, card.wrapping_add(MCU_HANDLE), 0xffff_ffff);
    wr32(c, card.wrapping_add(MCU_COUNT), MCU_ENTRY_COUNT);
    wr32(c, card.wrapping_add(MCU_RESULT), 0xffff_ffff);
    wr32(c, card.wrapping_add(MCU_SLOT), 0xffff_ffff);
    for field in [
        MCU_DIR_COUNT,
        MCU_LIST_RESULT,
        MCU_SIZE,
        MCU_EXPECT,
        MCU_BUFFER,
        MCU_ASYNC_A,
        MCU_ASYNC_B,
        MCU_REQ_1E,
        MCU_REQ_18,
    ] {
        wr32(c, card.wrapping_add(field), 0);
    }
    wr32(c, gp.wrapping_add(MCU_GP_FORMAT), 0);
    wr32(c, card.wrapping_add(MCU_INDEX), 0);
    wr32(c, card.wrapping_add(MCU_OPEN_MODE), 0);
    wr32(c, card.wrapping_add(MCU_SEEK_ORIGIN), 0);
    wr32(c, card.wrapping_add(MCU_SEEK_OFFSET), 0);
    wr32(c, card.wrapping_add(MCU_ACTIVE), 0);

    for field in [MCU_DIR, MCU_FILE, MCU_PATH, MCU_LIST_NAME] {
        call_full(c, MEM_FILL, [sx_add(card, field), 0, 0x40, 0, 0, 0, 0, 0])?;
    }

    // Both port records (five words each); v0 walks past the last word and only the first
    // back edge exists.
    let mut v0 = card.wrapping_add(MCU_PORTS).wrapping_add(0x10);
    let mut v1: i64 = 1;
    loop {
        let record = v0.wrapping_sub(0x10);
        for word in 0..5 {
            wr32(c, record.wrapping_add(4 * word), 0);
        }
        v1 -= 1;
        let more = v1 >= 0;
        v0 = v0.wrapping_add(MCU_PORT_INFO_SIZE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, MC_INIT_PORTS_HEAD);
        }
    }

    for (field, len) in [
        (MCU_DIR_ENTRY, 0x40u64),
        (MCU_ENTRIES, (MCU_ENTRY_SIZE * MCU_ENTRY_COUNT) as u64),
        (MCU_DIR_TABLE, 0x1000),
        (MCU_ICON_DIR, 0x20),
    ] {
        call_full(c, MEM_FILL, [sx_add(card, field), 0, len, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cPS2MemCard_v76 (0x2c4290). ---------------------------------------------------------------

/// `void cPS2MemCard_v76(cPS2MemCard* this, int slot)` (0x2c4290): store `slot` at `+0x1c`
/// and request its directory entry (state 0x22).
pub fn c_ps2_mem_card_v76(c: &mut Cpu, this_full: u64, slot_full: u64) -> R<()> {
    wr32(
        c,
        (this_full as u32).wrapping_add(MCU_SLOT),
        slot_full as u32,
    );
    call_full(c, SET_STATE, [this_full, 0x22, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_RequestFormat (0x2c4368). -----------------------------------------------------

/// `void cPS2MemCard_RequestFormat(cPS2MemCard* this)` (0x2c4368): request formatting the
/// card (state 0x11).
pub fn c_ps2_mem_card_request_format(c: &mut Cpu, this_full: u64) -> R<()> {
    call_full(c, SET_STATE, [this_full, 0x11, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_v10 (0x2c43e0). ---------------------------------------------------------------

/// `void cPS2MemCard_v10(cPS2MemCard* this, int slot)` (0x2c43e0): store `slot` at `+0x1c`
/// and request deleting that save (state 0x13).
pub fn c_ps2_mem_card_v10(c: &mut Cpu, this_full: u64, slot_full: u64) -> R<()> {
    wr32(
        c,
        (this_full as u32).wrapping_add(MCU_SLOT),
        slot_full as u32,
    );
    call_full(c, SET_STATE, [this_full, 0x13, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_DoDeleteSave (0x2c4410). ------------------------------------------------------

/// `void cPS2MemCard_DoDeleteSave(cPS2MemCard* self)` (0x2c4410): clear the active word, copy
/// the slot's directory name to `+0xb9`, format `/name/name` at `+0xf9` and enter state
/// 0x36; `SetState` receives the whole incoming `self` lane.
pub fn c_ps2_mem_card_do_delete_save(c: &mut Cpu, self_full: u64) -> R<()> {
    let card = self_full as u32;
    wr32(c, card.wrapping_add(MCU_ACTIVE), 0);
    let dir = sx_add(card, MCU_DIR);
    let slot = c.lw(card.wrapping_add(MCU_SLOT)) as u32;
    let slot_offset = slot.wrapping_mul(MCU_ENTRY_SIZE);
    let slot_name = sx_add(card.wrapping_add(slot_offset), MCU_ENTRIES + MCU_ENTRY_NAME);
    call_full(c, STRCPY, [dir, slot_name, 0, 0, 0, 0, 0, 0])?;
    let path = sx_add(card, MCU_FILE);
    let fmt = sx(PATH_FMT) as u64;
    call_full(c, SPRINTF, [path, fmt, dir, dir, 0, 0, 0, 0])?;
    call_full(c, SET_STATE, [self_full, 0x36, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_v41 (0x2c4720). ---------------------------------------------------------------

/// `void cPS2MemCard_v41(cPS2MemCard* this, void* buffer, int size)` (0x2c4720): store the
/// buffer (`+0x2c`) and size (`+0x20`) and request writing them to the open save file
/// (state 0x17).
pub fn c_ps2_mem_card_v41(c: &mut Cpu, this_full: u64, buffer_full: u64, size_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(MCU_BUFFER), buffer_full as u32);
    wr32(c, this.wrapping_add(MCU_SIZE), size_full as u32);
    call_full(c, SET_STATE, [this_full, 0x17, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_v43 (0x2c4768). ---------------------------------------------------------------

/// `void cPS2MemCard_v43(cPS2MemCard* this)` (0x2c4768): finish a save-file write (state
/// 0x18).
pub fn c_ps2_mem_card_v43(c: &mut Cpu, this_full: u64) -> R<()> {
    call_full(c, SET_STATE, [this_full, 0x18, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_v30 (0x2c4858). ---------------------------------------------------------------

/// `void cPS2MemCard_v30(cPS2MemCard* this, void* buffer, int size)` (0x2c4858): store the
/// buffer (`+0x2c`) and size (`+0x20`) and read the open save file into it (state 0x1d).
pub fn c_ps2_mem_card_v30(c: &mut Cpu, this_full: u64, buffer_full: u64, size_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(MCU_BUFFER), buffer_full as u32);
    wr32(c, this.wrapping_add(MCU_SIZE), size_full as u32);
    call_full(c, SET_STATE, [this_full, 0x1d, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_v32 (0x2c48a0). ---------------------------------------------------------------

/// `void cPS2MemCard_v32(cPS2MemCard* this)` (0x2c48a0): finish a save-file read (state
/// 0x1e).
pub fn c_ps2_mem_card_v32(c: &mut Cpu, this_full: u64) -> R<()> {
    call_full(c, SET_STATE, [this_full, 0x1e, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_game_link_destroy_mutex(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_link_destroy_mutex(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_link_lock_mutex(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_link_lock_mutex(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_link_unlock_mutex(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_link_unlock_mutex(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_link_setup_platform_funcs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    game_link_setup_platform_funcs(c, arg(c, 0));
    // The old body leaves the last table pointer it loaded (`0x002c2bb8`) in v0.
    set_ret(c, 0x002c_2bb8);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_c_ps2_mem_card_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_init(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v76(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v76(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_request_format(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_format(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v10(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_do_delete_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_do_delete_save(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v41(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v41(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v43(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v43(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v30(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v30(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v32(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v32(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_2b68,
        a_game_link_destroy_mutex,
        "GameLink_DestroyMutex",
    ),
    (0x002c_2b98, a_game_link_lock_mutex, "GameLink_LockMutex"),
    (
        0x002c_2bb8,
        a_game_link_unlock_mutex,
        "GameLink_UnlockMutex",
    ),
    (
        0x002c_2bd8,
        a_game_link_setup_platform_funcs,
        "GameLink_SetupPlatformFuncs",
    ),
    (0x002c_4050, a_c_ps2_mem_card_init, "cPS2MemCard_Init"),
    (0x002c_4290, a_c_ps2_mem_card_v76, "cPS2MemCard_v76"),
    (
        0x002c_4368,
        a_c_ps2_mem_card_request_format,
        "cPS2MemCard_RequestFormat",
    ),
    (0x002c_43e0, a_c_ps2_mem_card_v10, "cPS2MemCard_v10"),
    (
        0x002c_4410,
        a_c_ps2_mem_card_do_delete_save,
        "cPS2MemCard_DoDeleteSave",
    ),
    (0x002c_4720, a_c_ps2_mem_card_v41, "cPS2MemCard_v41"),
    (0x002c_4768, a_c_ps2_mem_card_v43, "cPS2MemCard_v43"),
    (0x002c_4858, a_c_ps2_mem_card_v30, "cPS2MemCard_v30"),
    (0x002c_48a0, a_c_ps2_mem_card_v32, "cPS2MemCard_v32"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA};
    use ssx3_ee_rt::cpu::sx as sx_test;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_7`).
    const GATE: u32 = DATA + 0x3b90;
    const MAGIC: u32 = 0x5e26_0007;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const CFG: u32 = F + 0x3_f000;
    const CFG_MEMSET_UNWIND_AT: u32 = CFG + 4;
    const MEMSET_COUNT: u32 = CFG + 8;
    const CARD: u32 = F + 0x1000;
    const TABLE: u32 = F + 0x8000;

    const UNWIND_MUTEX_DESTROY: u32 = 1 << 0;
    const UNWIND_FREE: u32 = 1 << 1;
    const UNWIND_LOCK: u32 = 1 << 2;
    const UNWIND_UNLOCK: u32 = 1 << 3;
    const UNWIND_STRCPY: u32 = 1 << 4;
    const UNWIND_SPRINTF: u32 = 1 << 5;
    const UNWIND_SET_STATE: u32 = 1 << 6;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, calls);
        c.pc = entry;
        c.g[RA][0] = sx_test(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(CFG, 0);
        c.bus.write32(CFG_MEMSET_UNWIND_AT, u32::MAX);
        c.bus.write32(MEMSET_COUNT, 0);
        arm(c);
        r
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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $target:expr, $bit:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                let unwind = c.bus.read32(CFG) & $bit != 0;
                fakes::fake_call(c, $target);
                if unwind {
                    c.pc = 0xdead_0000;
                }
            }
        };
    }

    gated!(
        fake_mutex_destroy,
        MUTEX_DESTROY,
        UNWIND_MUTEX_DESTROY,
        ssx3_ee::s14::f_003e56e0__generated
    );
    gated!(
        fake_game_link_free,
        GAME_LINK_FREE,
        UNWIND_FREE,
        ssx3_ee::s08::f_002c28f8__generated
    );
    gated!(
        fake_mutex_lock,
        MUTEX_LOCK,
        UNWIND_LOCK,
        ssx3_ee::s14::f_003e5700__generated
    );
    gated!(
        fake_mutex_unlock,
        MUTEX_UNLOCK,
        UNWIND_UNLOCK,
        ssx3_ee::s14::f_003e5760__generated
    );
    gated!(
        fake_strcpy,
        STRCPY,
        UNWIND_STRCPY,
        ssx3_ee::s15::f_004166f4__generated
    );
    gated!(
        fake_sprintf,
        SPRINTF,
        UNWIND_SPRINTF,
        ssx3_ee::s15::f_00417828__generated
    );
    gated!(
        fake_set_state,
        SET_STATE,
        UNWIND_SET_STATE,
        ssx3_ee::s08::f_002c48c0__generated
    );

    /// `EA_MemSet`: logs the call and unwinds at the configured call index (0..7; `u32::MAX`
    /// never), counting calls in fixture RAM so every `cPS2MemCard_Init` call site can unwind.
    fn fake_mem_set(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_set),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let n = c.bus.read32(MEMSET_COUNT);
        c.bus.write32(MEMSET_COUNT, n + 1);
        let unwind = c.bus.read32(CFG_MEMSET_UNWIND_AT) == n;
        fakes::fake_call(c, MEM_FILL);
        if unwind {
            c.pc = 0xdead_0000;
        }
    }

    /// Install all hooks once and arm this machine's gate.
    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E56E0),
                fake_mutex_destroy,
                prev_cell(fake_mutex_destroy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C28F8),
                fake_game_link_free,
                prev_cell(fake_game_link_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5700),
                fake_mutex_lock,
                prev_cell(fake_mutex_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5760),
                fake_mutex_unlock,
                prev_cell(fake_mutex_unlock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_mem_set,
                prev_cell(fake_mem_set),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_sprintf,
                prev_cell(fake_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C48C0),
                fake_set_state,
                prev_cell(fake_set_state),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- GameLink_DestroyMutex. ----------------------------------------------------------------
    // Branches: mutex-destroy returns and unwinds; free returns and unwinds; whole mutex lane
    // forwarded to both calls with nonzero high halves.

    #[test]
    fn game_link_destroy_mutex_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c2b68__generated,
            a_game_link_destroy_mutex,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2b68, 2);
                c.bus.write32(
                    CFG,
                    match seed % 5 {
                        0 => UNWIND_MUTEX_DESTROY,
                        1 => UNWIND_FREE,
                        _ => 0,
                    },
                );
                let ptr = F + 0x1000 + 4 * (seed % 8);
                c.g[A0][0] = ptr_hi(ptr, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- GameLink_LockMutex. -------------------------------------------------------------------
    // Branches: MUTEX_lock returns and unwinds; whole mutex lane forwarded.

    #[test]
    fn game_link_lock_mutex_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c2b98__generated,
            a_game_link_lock_mutex,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2b98, 1);
                if seed % 4 == 0 {
                    c.bus.write32(CFG, UNWIND_LOCK);
                }
                let ptr = F + 0x1000 + 4 * (seed % 8);
                c.g[A0][0] = ptr_hi(ptr, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- GameLink_UnlockMutex. -----------------------------------------------------------------
    // Branches: MUTEX_unlock returns and unwinds; whole mutex lane forwarded.

    #[test]
    fn game_link_unlock_mutex_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c2bb8__generated,
            a_game_link_unlock_mutex,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2bb8, 1);
                if seed % 4 == 0 {
                    c.bus.write32(CFG, UNWIND_UNLOCK);
                }
                let ptr = F + 0x1000 + 4 * (seed % 8);
                c.g[A0][0] = ptr_hi(ptr, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- GameLink_SetupPlatformFuncs. ----------------------------------------------------------
    // Leaf (no calls, kernel map, no skipped ranges). Branches: none; the table is filled with
    // junk before the call, at 4-aligned offsets inside the fixture range, with junk high bits
    // in a0 on some seeds.

    #[test]
    fn game_link_setup_platform_funcs_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002c2bd8__generated,
            a_game_link_setup_platform_funcs,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2bd8, 0);
                let t = TABLE + 4 * (seed % 8);
                fill(c, &mut r, t - 0x20, 0x100 / 4);
                c.g[A0][0] = ptr_hi(t, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_Init. ---------------------------------------------------------------------
    // Branches: all field/global stores, the two port-record loop passes, all eight MemSet
    // calls in order, every call site's unwind arm (unwind index 0..7) and the no-unwind arm.
    // Not reached at 60 Hz: the event-due path of the port-record loop back edge.

    #[test]
    fn c_ps2_mem_card_init_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c4050__generated,
            a_c_ps2_mem_card_init,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4050, 8);
                fill(c, &mut r, CARD, 0x1520 / 4);
                fill(c, &mut r, GAME_GP + MCU_GP_TYPE, 4);
                c.bus.write32(
                    CFG_MEMSET_UNWIND_AT,
                    match seed % 10 {
                        0..=7 => seed % 8,
                        _ => u32::MAX,
                    },
                );
                c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
                c.g[GP][0] = high_bits(&mut r, seed / 2) | GAME_GP as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_v76. ----------------------------------------------------------------------
    // Branches: SetState returns and unwinds; low word of slot stored at +0x1c; whole `this`
    // lane forwarded to SetState with nonzero high halves.

    #[test]
    fn c_ps2_mem_card_v76_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c4290__generated,
            a_c_ps2_mem_card_v76,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4290, 1);
                fill(c, &mut r, CARD, 0x100 / 4);
                if seed % 5 == 0 {
                    c.bus.write32(CFG, UNWIND_SET_STATE);
                }
                c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
                c.g[A1][0] = match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ffff_0000_0005,
                    2 => 0xdead_beef_0000_0002,
                    _ => full64(&mut r),
                };
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_RequestFormat. ------------------------------------------------------------
    // Branches: SetState returns and unwinds; whole `this` lane forwarded with nonzero high
    // halves.

    #[test]
    fn c_ps2_mem_card_request_format_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c4368__generated,
            a_c_ps2_mem_card_request_format,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4368, 1);
                if seed % 4 == 0 {
                    c.bus.write32(CFG, UNWIND_SET_STATE);
                }
                let ptr = F + 0x1000 + 0x40 * (seed % 5);
                c.g[A0][0] = ptr_hi(ptr, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_v10. ----------------------------------------------------------------------
    // Branches: SetState returns and unwinds; low word of slot stored at +0x1c; whole `this`
    // lane forwarded with nonzero high halves.

    #[test]
    fn c_ps2_mem_card_v10_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c43e0__generated,
            a_c_ps2_mem_card_v10,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_43e0, 1);
                fill(c, &mut r, CARD, 0x100 / 4);
                if seed % 5 == 0 {
                    c.bus.write32(CFG, UNWIND_SET_STATE);
                }
                c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
                c.g[A1][0] = match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ffff_0000_0005,
                    2 => 0xdead_beef_0000_0002,
                    _ => full64(&mut r),
                };
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_DoDeleteSave. -------------------------------------------------------------
    // Branches: strcpy, sprintf and SetState each unwind or return; slot values small,
    // negative, high and random (wrapping 0x78-byte slot arithmetic); active word cleared
    // before the calls; whole `self` lane forwarded to SetState.

    #[test]
    fn c_ps2_mem_card_do_delete_save_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c4410__generated,
            a_c_ps2_mem_card_do_delete_save,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4410, 3);
                fill(c, &mut r, CARD, 0x400 / 4);
                let slot = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 5,
                    4 => 0xffff_ffff,
                    5 => 0x7fff_ffff,
                    6 => r.next_u32(),
                    _ => r.next_u32(),
                };
                c.bus.write32(CARD + MCU_SLOT, slot);
                c.bus.write32(
                    CFG,
                    match seed % 7 {
                        0 => UNWIND_STRCPY,
                        1 => UNWIND_SPRINTF,
                        2 => UNWIND_SET_STATE,
                        _ => 0,
                    },
                );
                c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_v41. ----------------------------------------------------------------------
    // Branches: SetState returns and unwinds; low words of buffer and size stored at +0x2c and
    // +0x20; whole `this` lane forwarded with nonzero high halves.

    #[test]
    fn c_ps2_mem_card_v41_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c4720__generated,
            a_c_ps2_mem_card_v41,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4720, 1);
                fill(c, &mut r, CARD, 0x100 / 4);
                if seed % 5 == 0 {
                    c.bus.write32(CFG, UNWIND_SET_STATE);
                }
                c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
                c.g[A1][0] = match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ffff_0000_1234,
                    2 => 0xdead_beef_0000_0000,
                    _ => full64(&mut r),
                };
                c.g[A2][0] = match seed % 3 {
                    0 => 0,
                    1 => 0x1234_5678_0000_0040,
                    _ => full64(&mut r),
                };
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_v43. ----------------------------------------------------------------------
    // Branches: SetState returns and unwinds; whole `this` lane forwarded with nonzero high
    // halves.

    #[test]
    fn c_ps2_mem_card_v43_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c4768__generated,
            a_c_ps2_mem_card_v43,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4768, 1);
                if seed % 4 == 0 {
                    c.bus.write32(CFG, UNWIND_SET_STATE);
                }
                let ptr = F + 0x1000 + 0x40 * (seed % 5);
                c.g[A0][0] = ptr_hi(ptr, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_v30. ----------------------------------------------------------------------
    // Branches: SetState returns and unwinds; low words of buffer and size stored at +0x2c and
    // +0x20; whole `this` lane forwarded with nonzero high halves.

    #[test]
    fn c_ps2_mem_card_v30_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c4858__generated,
            a_c_ps2_mem_card_v30,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_4858, 1);
                fill(c, &mut r, CARD, 0x100 / 4);
                if seed % 5 == 0 {
                    c.bus.write32(CFG, UNWIND_SET_STATE);
                }
                c.g[A0][0] = ptr_hi(CARD, high_bits(&mut r, seed));
                c.g[A1][0] = match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ffff_0000_1234,
                    2 => 0xdead_beef_0000_0000,
                    _ => full64(&mut r),
                };
                c.g[A2][0] = match seed % 3 {
                    0 => 0,
                    1 => 0x1234_5678_0000_0040,
                    _ => full64(&mut r),
                };
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cPS2MemCard_v32. ----------------------------------------------------------------------
    // Branches: SetState returns and unwinds; whole `this` lane forwarded with nonzero high
    // halves.

    #[test]
    fn c_ps2_mem_card_v32_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002c48a0__generated,
            a_c_ps2_mem_card_v32,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_48a0, 1);
                if seed % 4 == 0 {
                    c.bus.write32(CFG, UNWIND_SET_STATE);
                }
                let ptr = F + 0x1000 + 0x40 * (seed % 5);
                c.g[A0][0] = ptr_hi(ptr, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
