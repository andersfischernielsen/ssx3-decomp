//! `quadtree_2` (worldpainter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-2`): memory-card port/slot state, request and state-machine
//! helpers, the localisation string-table destructor and binary-search lookup.
//!
//! The `cPS2MemCard` object, its gp-relative status word (`gp + 0x850`), the localisation table
//! and its entry array stay in guest RAM at their real addresses and layouts, read and written
//! through the named offsets below. Reads use the guest `lw`/`lh` paths (sign-extended) and
//! stores `sw`, preserving the old body's reload points and store order. Calls into code that is
//! still register-level stay `call_full` calls by address with whole 64-bit argument lanes
//! (`a0`..`a3`, `t0`..`t3`), so the call logs match the generated bodies' (same-unit calls
//! included). The virtual calls of `cPS2MemCard_MarkSlotsWithoutSpace` read their gcc 2.9x slot
//! (`{i16 delta; i16; u32 fn}`) fresh before each call and forward the slot-adjusted `this`.
//!
//! `cPS2MemCard_GetSlotName` (0x002c63f8) is rewritten with its two private wide buffers as Rust
//! values (the owned UTF-16 formatter) and listed in the test-only `CANDIDATES`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument lanes for callees that ignore them, scratch GPR/LO/HI leftovers, and the old
//! cycle-driven event-delivery checks in the `CountSaves` and `LocStringTable_Find` loops
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, gvcall, Unwound, VSlot};
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::wprintf::{self, WArg};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEMSET: u32 = 0x003e_6448;
const STRCPY: u32 = 0x0041_66f4;
const STRLEN: u32 = 0x0041_6810;
const USTR_FROM_ASCII_2: u32 = 0x002c_2540;
const MEMCARD_SET_STATE: u32 = 0x002c_48c0;
const CPS2_MEMCARD_CLEAR_DIR_CACHE: u32 = 0x002c_5278;
const CPS2_MEMCARD_CLEAR_DIR_ENTRY: u32 = 0x002c_52d8;
const SCE_MC_SYNC: u32 = 0x0040_a360;
const SCE_MC_GET_DIR: u32 = 0x0040_a688;
const SCE_MC_OPEN: u32 = 0x0040_9d10;
const SCE_MC_CLOSE: u32 = 0x0040_9e70;
const SCE_MC_SEEK: u32 = 0x0040_9f28;
const SCE_MC_FLUSH: u32 = 0x0040_ab80;
const SCE_MC_READ: u32 = 0x0040_a090;
const SCE_MC_WRITE: u32 = 0x0040_a1a8;
const SCE_MC_MKDIR: u32 = 0x0040_9e38;
const SCE_MC_DELETE: u32 = 0x0040_aa68;
const MEM_FREE: u32 = 0x0025_23a8;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest layouts and offsets. ----------------------------------------------------------------

/// `cPS2MemCard`: current port/level index (`+0x0c`), per-port stride `0x14`, per-slot stride
/// `0x78`.
const PORT_INDEX: u32 = 0x0c;
const PORT_STRIDE: u32 = 0x14;
const SLOT_STRIDE: u32 = 0x78;

/// Per-port fields: clear-info pair (`+0x17c`/`+0x180`), error word (`+0x184`), formatted flag
/// (`+0x188`), changed flag (`+0x18c`).
const PORT_CLEAR_INFO_A: u32 = 0x17c;
const PORT_FREE_SPACE: u32 = 0x180;
const PORT_ERROR: u32 = 0x184;
const PORT_FORMATTED: u32 = 0x188;
const PORT_CHANGED: u32 = 0x18c;

/// Per-slot fields: used flag (`+0x1a4`), invalid flag (`+0x1a8`), disabled flag (`+0x1ac`),
/// slot name (`+0x1b0`).
const SLOT_USED: u32 = 0x1a4;
const SLOT_INVALID: u32 = 0x1a8;
const SLOT_DISABLED: u32 = 0x1ac;
const SLOT_NAME: u32 = 0x1b0;

/// Other `cPS2MemCard` fields touched here.
const CARD_OWNED_STRING: u32 = 0x04;
const CARD_SLOT_COUNT: u32 = 0x14;
const CARD_FD: u32 = 0x18;
const CARD_MKDIR_MODE: u32 = 0x20;
const CARD_IO_LEN: u32 = 0x24;
const CARD_IO_PTR: u32 = 0x2c;
const CARD_RESET_3C: u32 = 0x3c;
const CARD_BUSY: u32 = 0x40;
const CARD_FIELD_50: u32 = 0x50;
const CARD_FIELD_54: u32 = 0x54;
const CARD_NAME_F9: u32 = 0xf9;
const CARD_PATH_139: u32 = 0x139;
const CARD_DIR_ENTRY_480: u32 = 0x480;
const CARD_DIR_BUF_4C0: u32 = 0x4c0;
const CARD_CACHED_NAME_14C0: u32 = 0x14c0;
const CARD_OPEN_MODE_14E0: u32 = 0x14e0;
const CARD_SEEK_OFFSET_14E4: u32 = 0x14e4;
const CARD_SEEK_ORIGIN_14E8: u32 = 0x14e8;

/// The gp-relative memcard status word (`gp + 0x850`).
const GP_STATUS_OFFSET: u32 = 0x850;

/// `LocStringTable`: last index (`+0x08`), count (`+0x0c`), entry array pointer (`+0x10`);
/// entries are `{ int key; char* value; }` with stride 8 and value at `+4`.
const LOC_LAST: u32 = 0x08;
const LOC_COUNT: u32 = 0x0c;
const LOC_ENTRIES: u32 = 0x10;
const LOC_ENTRY_STRIDE: u32 = 0x08;
const LOC_ENTRY_VALUE: u32 = 0x04;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) returning to
/// `ret_addr`.
fn call_full(c: &mut Cpu, target: u32, ret_addr: u32, regs: [u64; 8]) -> R<()> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, ret_addr)?;
    Ok(())
}

/// `gp + off` using the current guest `gp` register.
fn gp_addr(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Memory-card port accessors. ---------------------------------------------------------------

/// `bool cPS2MemCard_IsPortCardError(self)` (0x2c5168): whether the current level's error word is
/// one of -1, -3, -8..-10, -10001, -10002.
pub fn c_ps2_mem_card_is_port_card_error(c: &mut Cpu, this: u32) -> u32 {
    let port = c.lw(this.wrapping_add(PORT_INDEX)) as u32;
    let level = this.wrapping_add(port.wrapping_mul(PORT_STRIDE));
    let e = c.lw(level.wrapping_add(PORT_ERROR)) as i64;
    let hit = e == -1 || e == -3 || (-10..=-8).contains(&e) || e == -10001 || e == -10002;
    hit as u32
}

/// `int cPS2MemCard_GetPortError(cPS2MemCard* mc, int port)` (0x2c51d0): return the port's error
/// word when it is one of -10002, -10001, -7..0, otherwise -10.
pub fn cps2memcard_get_port_error(c: &mut Cpu, this: u32, port: u32) -> u32 {
    let level = this.wrapping_add(port.wrapping_mul(PORT_STRIDE));
    let e = c.lw(level.wrapping_add(PORT_ERROR)) as i64;
    let out = if e == -10002 || e == -10001 || (-7..=0).contains(&e) {
        e
    } else {
        -10
    };
    out as u32
}

/// `void cPS2MemCard_ClearPortInfo(cPS2MemCard* mc)` (0x2c5250): clear the two words at the
/// current port's `+0x17c`/`+0x180`, re-reading the port index before the second store; the old
/// body leaves the second port offset in `v0`.
pub fn cps2memcard_clear_port_info(c: &mut Cpu, this: u32) -> u64 {
    let port1 = c.lw(this.wrapping_add(PORT_INDEX)) as u32;
    let level1 = this.wrapping_add(port1.wrapping_mul(PORT_STRIDE));
    c.sw(level1.wrapping_add(PORT_CLEAR_INFO_A), 0u64);
    let port2 = c.lw(this.wrapping_add(PORT_INDEX)) as u32;
    let product = port2.wrapping_mul(PORT_STRIDE);
    let level2 = this.wrapping_add(product);
    c.sw(level2.wrapping_add(PORT_FREE_SPACE), 0u64);
    sx(product)
}

/// `bool cPS2MemCard_IsPortNotPS2Card(self, port)` (0x2c5300): the port's `+0x184` word equals
/// -10002.
pub fn c_ps2_mem_card_is_port_not_ps2_card(c: &mut Cpu, this: u32, port: u32) -> u32 {
    let level = this.wrapping_add(port.wrapping_mul(PORT_STRIDE));
    let e = c.lw(level.wrapping_add(PORT_ERROR));
    ((e ^ 0xffff_ffff_ffff_d8eeu64) < 1) as u32
}

/// `int cPS2MemCard_GetFreeSpaceForPort(cPS2MemCard* mc, int port)` (0x2c5320): read the port's
/// free-space word at `+0x180` (sign-extended).
pub fn cps2memcard_get_free_space_for_port(c: &mut Cpu, this: u32, port: u32) -> u64 {
    let level = this.wrapping_add(port.wrapping_mul(PORT_STRIDE));
    c.lw(level.wrapping_add(PORT_FREE_SPACE))
}

/// `bool cPS2MemCard_v52(self, port)` (0x2c5358): the level error word is -7, -10001 or in
/// {-5..0}.
pub fn c_ps2_mem_card_v52(c: &mut Cpu, this: u32, port: u32) -> u32 {
    let level = this.wrapping_add(port.wrapping_mul(PORT_STRIDE));
    let e = c.lw(level.wrapping_add(PORT_ERROR)) as i64;
    (e == -7 || e == -10001 || (-5..=0).contains(&e)) as u32
}

/// `bool cPS2MemCard_IsPortFormatted(self, port)` (0x2c53b0): whether the port's `+0x188` word is
/// non-zero (the generated unsigned 64-bit compare after `lw`).
pub fn c_ps2_mem_card_is_port_formatted(c: &mut Cpu, this: u32, port: u32) -> u32 {
    let level = this.wrapping_add(port.wrapping_mul(PORT_STRIDE));
    (c.lw(level.wrapping_add(PORT_FORMATTED)) != 0) as u32
}

/// `int cPS2MemCard_GetPortChangedFlag(cPS2MemCard* m, int port)` (0x2c53c8): whether the port's
/// `+0x18c` word is non-zero.
pub fn cps2_mem_card_get_port_changed_flag(c: &mut Cpu, this: u32, port: u32) -> u32 {
    let level = this.wrapping_add(port.wrapping_mul(PORT_STRIDE));
    (c.lw(level.wrapping_add(PORT_CHANGED)) != 0) as u32
}

// --- Memory-card slot accessors. ---------------------------------------------------------------

/// `bool cPS2MemCard_HasSlotName(self, slot)` (0x2c5528): whether `strlen` of the slot's `+0x1b0`
/// name is non-zero.
pub fn c_ps2_mem_card_has_slot_name(c: &mut Cpu, this: u32, slot: u32) -> R<u32> {
    let name = this
        .wrapping_add(slot.wrapping_mul(SLOT_STRIDE))
        .wrapping_add(SLOT_NAME);
    call_full(c, STRLEN, 0x002c_5544, [sx(name), 0, 0, 0, 0, 0, 0, 0])?;
    Ok((c.g[V0][0] != 0) as u32)
}

/// `void cPS2MemCard_MarkSlotUsed(self, slot)` (0x2c5558): set the slot's `+0x1a4` flag; the old
/// body leaves `0x78` in `v0`.
pub fn c_ps2_mem_card_mark_slot_used(c: &mut Cpu, this: u32, slot: u32) -> u64 {
    let base = this.wrapping_add(slot.wrapping_mul(SLOT_STRIDE));
    c.sw(base.wrapping_add(SLOT_USED), 1u64);
    0x78
}

/// `void cPS2MemCard_MarkSaveInvalid(cPS2MemCard* mc, int slot)` (0x2c5570): set the slot's
/// `+0x1a8` invalid flag; the old body leaves `0x78` in `v0`.
pub fn cps2memcard_mark_save_invalid(c: &mut Cpu, this: u32, slot: u32) -> u64 {
    let base = this.wrapping_add(slot.wrapping_mul(SLOT_STRIDE));
    c.sw(base.wrapping_add(SLOT_INVALID), 1u64);
    0x78
}

/// `bool cPS2MemCard_IsSlotEmpty(self, slot)` (0x2c5588): reads `+0x1a8` first, then `+0x1a4`
/// only when the first is zero; returns 0 only when both are zero (the old body's sense).
pub fn c_ps2_mem_card_is_slot_empty(c: &mut Cpu, this: u32, slot: u32) -> u32 {
    let base = this.wrapping_add(slot.wrapping_mul(SLOT_STRIDE));
    if c.lw(base.wrapping_add(SLOT_INVALID)) != 0 {
        return 1;
    }
    if c.lw(base.wrapping_add(SLOT_USED)) != 0 {
        return 1;
    }
    0
}

/// `bool cPS2MemCard_SlotHas1AC(self, slot)` (0x2c55c0): the slot's `+0x1ac` word is non-zero.
pub fn c_ps2_mem_card_slot_has_1ac(c: &mut Cpu, this: u32, slot: u32) -> u32 {
    let base = this.wrapping_add(slot.wrapping_mul(SLOT_STRIDE));
    (c.lw(base.wrapping_add(SLOT_DISABLED)) != 0) as u32
}

// --- Memory-card state-machine helpers. --------------------------------------------------------

/// `void cPS2MemCard_ClearDirCache(cPS2MemCard* self)` (0x2c5278): clear the two result words
/// and three buffers through `EA_Memset`, then call `cPS2MemCard_ClearDirEntry(self)`.
pub fn ps2_mem_card_clear_dir_cache(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(CARD_FIELD_50), 0u64);
    c.sw(this.wrapping_add(CARD_FIELD_54), 0u64);
    call_full(
        c,
        EA_MEMSET,
        0x002c_52a0,
        [
            sx(this.wrapping_add(CARD_DIR_ENTRY_480)),
            0,
            0x40,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        EA_MEMSET,
        0x002c_52b0,
        [sx(this.wrapping_add(SLOT_USED)), 0, 0x2d0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        EA_MEMSET,
        0x002c_52c0,
        [
            sx(this.wrapping_add(CARD_DIR_BUF_4C0)),
            0,
            0x1000,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        CPS2_MEMCARD_CLEAR_DIR_ENTRY,
        0x002c_52c8,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cPS2MemCard_ClearDirEntry(cPS2MemCard *this)` (0x2c52d8): zero the 0x40-byte directory
/// entry at `this + 0x480`.
pub fn c_ps2_mem_card_clear_dir_entry(c: &mut Cpu, this: u32) -> R<()> {
    call_full(
        c,
        EA_MEMSET,
        0x002c_52f0,
        [
            sx(this.wrapping_add(CARD_DIR_ENTRY_480)),
            0,
            0x40,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// `void cPS2MemCard_MarkSlotsWithoutSpace(self)` (0x2c6280): query remaining space (vtable
/// `+0xa0`) and unit size (vtable `+0xb0`), then for each slot clear its `+0x1ac` flag, query
/// `v67(i)` (vtable `+0x218`) and, when it is zero, either subtract the unit or mark the slot
/// disabled. The old body leaves the initial signed count in `v0` when there are no slots and
/// zero otherwise.
pub fn cps2memcard_mark_slots_without_space(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;

    let vt1 = c.lw(this);
    let slot20 = VSlot::read(c, vt1, 0xa0);
    let a0_1 = slot20.this(this_full);
    call_full(
        c,
        slot20.func as u32,
        0x002c_62bc,
        [a0_1, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let mut remain = c.g[V0][0];

    let vt2 = c.lw(this);
    let slot22 = VSlot::read(c, vt2, 0xb0);
    let a0_2 = slot22.this(this_full);
    let unit_word = c.lw(this.wrapping_add(CARD_IO_LEN));
    call_full(
        c,
        slot22.func as u32,
        0x002c_62d8,
        [a0_2, unit_word, 0, 0, 0, 0, 0, 0],
    )?;
    let unit = c.g[V0][0];

    let count = c.lw(this.wrapping_add(CARD_SLOT_COUNT));
    if (count as i64) <= 0 {
        return Ok(count);
    }

    let mut flag_ptr = this.wrapping_add(SLOT_DISABLED);
    let mut index: u32 = 0;
    loop {
        c.sw(flag_ptr, 0u64);
        let vt3 = c.lw(this);
        let slot67 = VSlot::read(c, vt3, 0x218);
        let a0_3 = slot67.this(this_full);
        call_full(
            c,
            slot67.func as u32,
            0x002c_630c,
            [a0_3, sx(index), 0, 0, 0, 0, 0, 0],
        )?;
        let verdict = c.g[V0][0];
        let count_now;
        if verdict != 0 {
            count_now = c.lw(this.wrapping_add(CARD_SLOT_COUNT));
        } else {
            if (remain as i64) < (unit as i64) {
                c.sw(flag_ptr, 1u64);
            } else {
                remain = sx((remain as u32).wrapping_sub(unit as u32));
            }
            count_now = c.lw(this.wrapping_add(CARD_SLOT_COUNT));
        }
        index = index.wrapping_add(1);
        let more = (sx(index) as i64) < (count_now as i64);
        flag_ptr = flag_ptr.wrapping_add(SLOT_STRIDE);
        if !more {
            break;
        }
    }
    Ok(0)
}

/// `void cPS2MemCard_Close(cPS2MemCard* self)` (0x2c6360): sync a pending request, clear the
/// slot/port fields and call `cPS2MemCard_ClearDirCache(self)`.
pub fn c_ps2_mem_card_close(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let busy = c.lw(this.wrapping_add(CARD_BUSY));
    if busy != 0 {
        c.sw(gp_addr(c, GP_STATUS_OFFSET), 0u64);
        let status_ptr = sx(gp_addr(c, GP_STATUS_OFFSET));
        call_full(
            c,
            SCE_MC_SYNC,
            0x002c_638c,
            [0, 0, status_ptr, 0, 0, 0, 0, 0],
        )?;
        let result = c.lw(gp_addr(c, GP_STATUS_OFFSET));
        if result != 0xffff_ffff_ffff_ffff {
            c.sw(this.wrapping_add(CARD_BUSY), 0u64);
        } else {
            let port = c.lw(this.wrapping_add(PORT_INDEX)) as u32;
            let level = this.wrapping_add(port.wrapping_mul(PORT_STRIDE));
            c.sw(level.wrapping_add(PORT_CHANGED), 1u64);
            c.sw(this.wrapping_add(CARD_BUSY), 0u64);
        }
    } else {
        c.sw(this.wrapping_add(CARD_BUSY), 0u64);
    }
    c.sw(this.wrapping_add(PORT_INDEX), 0u64);
    c.sw(this.wrapping_add(PORT_CLEAR_INFO_A), 0u64);
    c.sw(this.wrapping_add(PORT_FREE_SPACE), 0u64);
    c.sw(this.wrapping_add(PORT_ERROR), 0u64);
    c.sw(this.wrapping_add(PORT_FORMATTED), 0u64);
    c.sw(this.wrapping_add(CARD_RESET_3C), 0u64);
    call_full(
        c,
        CPS2_MEMCARD_CLEAR_DIR_CACHE,
        0x002c_63d8,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `bool cPS2MemCard_IsMcError(int err)` (0x2c63e8): whether `(err + 0x270f)` is in
/// `0..=0x2705`.
pub fn cps2memcard_is_mc_error(err: u32) -> u32 {
    let v = err.wrapping_add(0x270f);
    (v < 0x2706) as u32
}

/// `bool cPS2MemCard_IsPortResultM11(self)` (0x2c66d8): the current level's error word equals
/// -11.
pub fn c_ps2_mem_card_is_port_result_m11(c: &mut Cpu, this: u32) -> u32 {
    let port = c.lw(this.wrapping_add(PORT_INDEX)) as u32;
    let level = this.wrapping_add(port.wrapping_mul(PORT_STRIDE));
    let e = c.lw(level.wrapping_add(PORT_ERROR));
    ((e ^ 0xffff_ffff_ffff_fff5u64) < 1) as u32
}

/// `int cPS2MemCard_CalcSaveSizeKB(int size)` (0x2c6758): round the size into 1 KiB blocks plus
/// 77 KiB overhead, preserving the generated signed-overflow branch.
pub fn c_ps2_mem_card_calc_save_size_kb(size: u32) -> u32 {
    let v1 = size.wrapping_add(0x3ff);
    let choose_v1 = (v1 as i32) >= 0;
    let a1 = if choose_v1 {
        v1
    } else {
        size.wrapping_add(0x7fe)
    };
    let shifted = ((a1 as i32) >> 10) as u32;
    shifted.wrapping_add(0x4d)
}

// --- String accessors and request wrappers. ----------------------------------------------------

/// `UStr cPS2MemCard_v15(cPS2MemCard *this, int unused, char *ascii)` (0x2c64a8): call
/// `UStr_FromAscii_2(ascii, D_004A3968)`.
pub fn c_ps2_mem_card_v15(c: &mut Cpu, ascii_full: u64) -> R<()> {
    call_full(
        c,
        USTR_FROM_ASCII_2,
        0x002c_64c0,
        [ascii_full, 0x004a_3968, 0, 0, 0, 0, 0, 0],
    )
}

/// `UStr cPS2MemCard_v16(cPS2MemCard *this, int unused, char *ascii)` (0x2c64d0): call
/// `UStr_FromAscii_2(ascii, D_004A3968)`.
pub fn c_ps2_mem_card_v16(c: &mut Cpu, ascii_full: u64) -> R<()> {
    call_full(
        c,
        USTR_FROM_ASCII_2,
        0x002c_64e8,
        [ascii_full, 0x004a_3968, 0, 0, 0, 0, 0, 0],
    )
}

/// `void cPS2MemCard_v39(this, const char *name, int flag)` (0x002c66b8): copy `name` into the
/// cached-name buffer at `+0x14c0` when the whole flag word is zero.
pub fn c_ps2_mem_card_v39(c: &mut Cpu, this: u32, name_full: u64, flag_full: u64) -> R<()> {
    if flag_full == 0 {
        call_full(
            c,
            STRCPY,
            0x002c_66cc,
            [
                sx(this.wrapping_add(CARD_CACHED_NAME_14C0)),
                name_full,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }
    Ok(())
}

/// `void cPS2MemCard_RequestListDirAll(this, const char* name)` (0x2c6810): clear the result
/// field at `+0x54`, copy `name` to `+0x139` and enter state 0x3c.
pub fn c_ps2_mem_card_request_list_dir_all(c: &mut Cpu, this_full: u64, name_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(CARD_FIELD_54), 0u64);
    call_full(
        c,
        STRCPY,
        0x002c_682c,
        [
            sx(this.wrapping_add(CARD_PATH_139)),
            name_full,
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
        MEMCARD_SET_STATE,
        0x002c_6838,
        [this_full, 0x3c, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cPS2MemCard_DoListDirAll(cPS2MemCard* m)` (0x2c6848): clear the directory buffer,
/// issue `sceMcGetDir(fd, 0, path, 0, 0x40, buffer)`, store its result in `gp+0x850` and enter
/// state 0x3d (or 1 on failure).
pub fn c_ps2_mem_card_do_list_dir_all(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let buffer = sx(this.wrapping_add(CARD_DIR_BUF_4C0));
    call_full(
        c,
        EA_MEMSET,
        0x002c_6870,
        [buffer, 0, 0x1000, 0, 0, 0, 0, 0],
    )?;
    let fd = c.lw(this.wrapping_add(PORT_INDEX));
    let path = sx(this.wrapping_add(CARD_PATH_139));
    call_full(
        c,
        SCE_MC_GET_DIR,
        0x002c_688c,
        [fd, 0, path, 0, 0x40, buffer, 0, 0],
    )?;
    let result = c.g[V0][0];
    let failed = (result as i64) < 0;
    c.sw(gp_addr(c, GP_STATUS_OFFSET), result);
    if failed {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_68a0,
            [this_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_68b4,
            [this_full, 0x3d, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cPS2MemCard_GetDirEntryName(self, int i, char* dst)` (0x2c68c8): copy the `i`-th
/// 64-byte directory entry name (at `+0x4e0`) into `dst`.
pub fn cps2memcard_get_dir_entry_name(c: &mut Cpu, this: u32, index: u32, dst_full: u64) -> R<()> {
    let src = this.wrapping_add(index.wrapping_shl(6)).wrapping_add(0x4e0);
    call_full(
        c,
        STRCPY,
        0x002c_68e4,
        [dst_full, sx(src), 0, 0, 0, 0, 0, 0],
    )
}

/// `int cPS2MemCard_CountSaves(cPS2MemCard* self)` (0x2c68f0): count the slots whose `+0x1b0`
/// name has non-zero `strlen`; the count of slots is re-read each iteration.
pub fn cps2_mem_card_count_saves(c: &mut Cpu, this: u32) -> R<u64> {
    let total = c.lw(this.wrapping_add(CARD_SLOT_COUNT));
    if (total as i64) <= 0 {
        return Ok(0);
    }
    let mut nonempty: u64 = 0;
    let mut name_ptr = this.wrapping_add(SLOT_NAME);
    let mut iterations: u32 = 0;
    loop {
        iterations = iterations.wrapping_add(1);
        call_full(c, STRLEN, 0x002c_692c, [sx(name_ptr), 0, 0, 0, 0, 0, 0, 0])?;
        let len = c.g[V0][0];
        name_ptr = name_ptr.wrapping_add(SLOT_STRIDE);
        let total_now = c.lw(this.wrapping_add(CARD_SLOT_COUNT));
        let next_nonempty = sx((nonempty as u32).wrapping_add(1));
        if len != 0 {
            nonempty = next_nonempty;
        }
        let more = (sx(iterations) as i64) < (total_now as i64);
        if !more {
            break;
        }
    }
    Ok(nonempty)
}

/// `void cPS2MemCard_RequestOpen(this, const char* name, int mode)` (0x2c6968): store `mode` at
/// `+0x14e0`, copy the name to `+0xf9` and enter state 0x3f.
pub fn c_ps2_mem_card_request_open(
    c: &mut Cpu,
    this_full: u64,
    name_full: u64,
    mode: u32,
) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(CARD_OPEN_MODE_14E0), mode as u64);
    call_full(
        c,
        STRCPY,
        0x002c_6984,
        [
            sx(this.wrapping_add(CARD_NAME_F9)),
            name_full,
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
        MEMCARD_SET_STATE,
        0x002c_6990,
        [this_full, 0x3f, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cPS2MemCard_DoOpen(cPS2MemCard* self)` (0x2c69a0): open the memory card file and enter
/// state 1 (failure) or 0x40 (ready).
pub fn cps2_mem_card_do_open(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(CARD_FD), 0xffff_ffffu64);
    let port = c.lw(this.wrapping_add(PORT_INDEX));
    let path = sx(this.wrapping_add(CARD_NAME_F9));
    let mode = c.lw(this.wrapping_add(CARD_OPEN_MODE_14E0));
    call_full(
        c,
        SCE_MC_OPEN,
        0x002c_69cc,
        [port, 0, path, mode, 0, 0, 0, 0],
    )?;
    let result = c.g[V0][0];
    let ok = (result as i64) >= 0;
    c.sw(gp_addr(c, GP_STATUS_OFFSET), result);
    if ok {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_69f4,
            [this_full, 0x40, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_69e0,
            [this_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cPS2MemCard_DoClose(this)` (0x2c6a28): close the file descriptor at `+0x18`, keep the
/// result in `gp+0x850` and enter state 0x4a.
pub fn c_ps2_mem_card_do_close(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let fd = c.lw(this.wrapping_add(CARD_FD));
    call_full(c, SCE_MC_CLOSE, 0x002c_6a40, [fd, 0, 0, 0, 0, 0, 0, 0])?;
    let result = c.g[V0][0];
    c.sw(gp_addr(c, GP_STATUS_OFFSET), result);
    call_full(
        c,
        MEMCARD_SET_STATE,
        0x002c_6a50,
        [this_full, 0x4a, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cPS2MemCard_DoSeek(MemCard* self)` (0x2c6a88): issue `sceMcSeek(fd, offset, origin)`,
/// record the result and enter state 0x42 (or 1 on failure).
pub fn c_ps2_mem_card_do_seek(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let fd = c.lw(this.wrapping_add(CARD_FD));
    let offset = c.lw(this.wrapping_add(CARD_SEEK_OFFSET_14E4));
    let origin = c.lw(this.wrapping_add(CARD_SEEK_ORIGIN_14E8));
    call_full(
        c,
        SCE_MC_SEEK,
        0x002c_6aa8,
        [fd, offset, origin, 0, 0, 0, 0, 0],
    )?;
    let result = c.g[V0][0];
    let failed = (result as i64) < 0;
    c.sw(gp_addr(c, GP_STATUS_OFFSET), result);
    if failed {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6abc,
            [this_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6ad0,
            [this_full, 0x42, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cPS2MemCard_DoFlush(void* self)` (0x2c6b00): flush the memcard and enter state 0x48
/// (or 1 on failure).
pub fn c_ps2_mem_card_do_flush(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let fd = c.lw(this.wrapping_add(CARD_FD));
    call_full(c, SCE_MC_FLUSH, 0x002c_6b18, [fd, 0, 0, 0, 0, 0, 0, 0])?;
    let result = c.g[V0][0];
    let ok = (result as i64) >= 0;
    c.sw(gp_addr(c, GP_STATUS_OFFSET), result);
    if ok {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6b40,
            [this_full, 0x48, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6b2c,
            [this_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cPS2MemCard_DoRead(MemCard* self)` (0x2c6b78): issue `sceMcRead(fd, ptr, len)` and
/// enter state 0x44 (or 1 on failure).
pub fn c_ps2_mem_card_do_read(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let fd = c.lw(this.wrapping_add(CARD_FD));
    let ptr = c.lw(this.wrapping_add(CARD_IO_PTR));
    let len = c.lw(this.wrapping_add(CARD_IO_LEN));
    call_full(c, SCE_MC_READ, 0x002c_6b98, [fd, ptr, len, 0, 0, 0, 0, 0])?;
    let result = c.g[V0][0];
    let failed = (result as i64) < 0;
    c.sw(gp_addr(c, GP_STATUS_OFFSET), result);
    if failed {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6bac,
            [this_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6bc0,
            [this_full, 0x44, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cPS2MemCard_DoWrite(MemCard* self)` (0x2c6bf8): issue `sceMcWrite(fd, ptr, len)` and
/// enter state 0x46 (or 1 on failure).
pub fn c_ps2_mem_card_do_write(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let fd = c.lw(this.wrapping_add(CARD_FD));
    let ptr = c.lw(this.wrapping_add(CARD_IO_PTR));
    let len = c.lw(this.wrapping_add(CARD_IO_LEN));
    call_full(c, SCE_MC_WRITE, 0x002c_6c18, [fd, ptr, len, 0, 0, 0, 0, 0])?;
    let result = c.g[V0][0];
    let failed = (result as i64) < 0;
    c.sw(gp_addr(c, GP_STATUS_OFFSET), result);
    if failed {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6c2c,
            [this_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6c40,
            [this_full, 0x46, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cPS2MemCard_RequestMkdir(this, const char* name, int mode)` (0x2c6c50): store `mode`
/// at `+0x20`, copy the name to `+0xf9` and enter state 0x4b.
pub fn c_ps2_mem_card_request_mkdir(
    c: &mut Cpu,
    this_full: u64,
    name_full: u64,
    mode: u32,
) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(CARD_MKDIR_MODE), mode as u64);
    call_full(
        c,
        STRCPY,
        0x002c_6c6c,
        [
            sx(this.wrapping_add(CARD_NAME_F9)),
            name_full,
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
        MEMCARD_SET_STATE,
        0x002c_6c78,
        [this_full, 0x4b, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cPS2MemCard_DoMkdir(MemCard* self)` (0x2c6c88): issue
/// `sceMcMkdir(port, 0, name)` and enter state 0x4c (or 1 on failure).
pub fn c_ps2_mem_card_do_mkdir(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let port = c.lw(this.wrapping_add(PORT_INDEX));
    let path = sx(this.wrapping_add(CARD_NAME_F9));
    call_full(c, SCE_MC_MKDIR, 0x002c_6ca8, [port, 0, path, 0, 0, 0, 0, 0])?;
    let result = c.g[V0][0];
    let failed = (result as i64) < 0;
    c.sw(gp_addr(c, GP_STATUS_OFFSET), result);
    if failed {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6cbc,
            [this_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6cd0,
            [this_full, 0x4c, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cPS2MemCard_RequestDelete(cPS2MemCard* card, const char* name)` (0x2c6ce0): copy the
/// name to `+0xf9` and enter state 0x4d.
pub fn c_ps2_mem_card_request_delete(c: &mut Cpu, this_full: u64, name_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(
        c,
        STRCPY,
        0x002c_6cf8,
        [
            sx(this.wrapping_add(CARD_NAME_F9)),
            name_full,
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
        MEMCARD_SET_STATE,
        0x002c_6d04,
        [this_full, 0x4d, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cPS2MemCard_DoDelete(MemCard* self)` (0x2c6d18): issue
/// `sceMcDelete(port, 0, name)` and enter state 0x4e (or 1 on failure).
pub fn c_ps2_mem_card_do_delete(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let port = c.lw(this.wrapping_add(PORT_INDEX));
    let path = sx(this.wrapping_add(CARD_NAME_F9));
    call_full(
        c,
        SCE_MC_DELETE,
        0x002c_6d38,
        [port, 0, path, 0, 0, 0, 0, 0],
    )?;
    let result = c.g[V0][0];
    let failed = (result as i64) < 0;
    c.sw(gp_addr(c, GP_STATUS_OFFSET), result);
    if failed {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6d4c,
            [this_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            MEMCARD_SET_STATE,
            0x002c_6d60,
            [this_full, 0x4e, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- Localisation. ----------------------------------------------------------------------------

/// `void LocStringTable_dtor(LocStringTable* self, int flags)` (0x2c6d70): free the owned table
/// at `+4` via `MEM_FREE` when non-zero, and when bit 0 of `flags` is set call
/// `operator delete(this)`. Returns the old body's final `v0`: zero after the no-delete path
/// (even when `MEM_FREE` returned a value), otherwise the delete callee's answer.
pub fn loc_string_table_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    let owned = c.lw(this.wrapping_add(CARD_OWNED_STRING));
    if owned != 0 {
        call_full(c, MEM_FREE, 0x002c_6d98, [owned, 0, 0, 0, 0, 0, 0, 0])?;
    }
    if flags_full & 1 != 0 {
        call_full(
            c,
            OPERATOR_DELETE,
            0x002c_6dac,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(c.g[V0][0])
    } else {
        Ok(0)
    }
}

/// `char* LocStringTable_Find(LocStringTable* t, int key)` (0x2c6de0): binary search the sorted
/// (key, string) table; 0 when the key is absent or the table is empty. Comparisons use the whole
/// 64-bit key lanes (`lw`-sign-extended entry keys against the incoming full key register) and
/// the old body's 32-bit signed midpoint arithmetic.
pub fn loc_string_table_find(c: &mut Cpu, table: u32, key: u64) -> u64 {
    let count = c.lw(table.wrapping_add(LOC_COUNT));
    let last_full = c.lw(table.wrapping_add(LOC_LAST));
    if count == 0 {
        return 0;
    }
    let entries = c.lw(table.wrapping_add(LOC_ENTRIES)) as u32;
    let last = last_full as u32;
    let hi_key = c.lw(entries.wrapping_add(last.wrapping_mul(LOC_ENTRY_STRIDE)));
    if hi_key < key {
        return 0;
    }
    let first_key = c.lw(entries);
    let mut mid = ((last as i32) >> 1) as u32;
    if key < first_key {
        return 0;
    }
    let mut hi = last;
    let mut lo: u32 = 0;
    let mid_addr = entries.wrapping_add(mid.wrapping_mul(LOC_ENTRY_STRIDE));
    if c.lw(mid_addr) == key {
        return c.lw(mid_addr.wrapping_add(LOC_ENTRY_VALUE));
    }
    loop {
        let addr = entries.wrapping_add(mid.wrapping_mul(LOC_ENTRY_STRIDE));
        let mid_key = c.lw(addr);
        if key < mid_key {
            hi = mid;
        } else {
            lo = mid;
        }
        let half = (((hi.wrapping_sub(lo)) as i32) >> 1) as u32;
        let next = half.wrapping_add(lo);
        let converged = next == mid;
        mid = next;
        if converged {
            return 0;
        }
        let next_addr = entries.wrapping_add(mid.wrapping_mul(LOC_ENTRY_STRIDE));
        let next_key = c.lw(next_addr);
        if next_key == key {
            return c.lw(next_addr.wrapping_add(LOC_ENTRY_VALUE));
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_c_ps2_mem_card_is_port_card_error(c: &mut Cpu) {
    let v = c_ps2_mem_card_is_port_card_error(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_cps2memcard_get_port_error(c: &mut Cpu) {
    let v = cps2memcard_get_port_error(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_cps2memcard_clear_port_info(c: &mut Cpu) {
    let v = cps2memcard_clear_port_info(c, arg(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_ps2_mem_card_clear_dir_cache(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_mem_card_clear_dir_cache(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_clear_dir_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_clear_dir_entry(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_is_port_not_ps2_card(c: &mut Cpu) {
    let v = c_ps2_mem_card_is_port_not_ps2_card(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_cps2memcard_get_free_space_for_port(c: &mut Cpu) {
    let v = cps2memcard_get_free_space_for_port(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_c_ps2_mem_card_v52(c: &mut Cpu) {
    let v = c_ps2_mem_card_v52(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_c_ps2_mem_card_is_port_formatted(c: &mut Cpu) {
    let v = c_ps2_mem_card_is_port_formatted(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_cps2_mem_card_get_port_changed_flag(c: &mut Cpu) {
    let v = cps2_mem_card_get_port_changed_flag(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_c_ps2_mem_card_has_slot_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_has_slot_name(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_c_ps2_mem_card_mark_slot_used(c: &mut Cpu) {
    let v = c_ps2_mem_card_mark_slot_used(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_cps2memcard_mark_save_invalid(c: &mut Cpu) {
    let v = cps2memcard_mark_save_invalid(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_c_ps2_mem_card_is_slot_empty(c: &mut Cpu) {
    let v = c_ps2_mem_card_is_slot_empty(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_c_ps2_mem_card_slot_has_1ac(c: &mut Cpu) {
    let v = c_ps2_mem_card_slot_has_1ac(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_cps2memcard_mark_slots_without_space(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2memcard_mark_slots_without_space(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_close(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_close(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_cps2memcard_is_mc_error(c: &mut Cpu) {
    let v = cps2memcard_is_mc_error(arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_c_ps2_mem_card_v15(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v15(c, arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v16(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v16(c, arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v39(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v39(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_is_port_result_m11(c: &mut Cpu) {
    let v = c_ps2_mem_card_is_port_result_m11(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_c_ps2_mem_card_calc_save_size_kb(c: &mut Cpu) {
    let v = c_ps2_mem_card_calc_save_size_kb(arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_c_ps2_mem_card_request_list_dir_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_list_dir_all(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_do_list_dir_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_do_list_dir_all(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_cps2memcard_get_dir_entry_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2memcard_get_dir_entry_name(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_cps2_mem_card_count_saves(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2_mem_card_count_saves(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_request_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_open(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_cps2_mem_card_do_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2_mem_card_do_open(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_do_close(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_do_close(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_do_seek(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_do_seek(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_do_flush(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_do_flush(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_do_read(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_do_read(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_do_write(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_do_write(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_request_mkdir(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_mkdir(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_do_mkdir(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_do_mkdir(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_request_delete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_delete(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_do_delete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_do_delete(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_loc_string_table_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = loc_string_table_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_loc_string_table_find(c: &mut Cpu) {
    let v = loc_string_table_find(c, arg(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_5168,
        a_c_ps2_mem_card_is_port_card_error,
        "cPS2MemCard_IsPortCardError",
    ),
    (
        0x002c_51d0,
        a_cps2memcard_get_port_error,
        "cPS2MemCard_GetPortError",
    ),
    (
        0x002c_5250,
        a_cps2memcard_clear_port_info,
        "cPS2MemCard_ClearPortInfo",
    ),
    (
        0x002c_5278,
        a_ps2_mem_card_clear_dir_cache,
        "cPS2MemCard_ClearDirCache",
    ),
    (
        0x002c_52d8,
        a_c_ps2_mem_card_clear_dir_entry,
        "cPS2MemCard_ClearDirEntry",
    ),
    (
        0x002c_5300,
        a_c_ps2_mem_card_is_port_not_ps2_card,
        "cPS2MemCard_IsPortNotPS2Card",
    ),
    (
        0x002c_5320,
        a_cps2memcard_get_free_space_for_port,
        "cPS2MemCard_GetFreeSpaceForPort",
    ),
    (0x002c_5358, a_c_ps2_mem_card_v52, "cPS2MemCard_v52"),
    (
        0x002c_53b0,
        a_c_ps2_mem_card_is_port_formatted,
        "cPS2MemCard_IsPortFormatted",
    ),
    (
        0x002c_53c8,
        a_cps2_mem_card_get_port_changed_flag,
        "cPS2MemCard_GetPortChangedFlag",
    ),
    (
        0x002c_5528,
        a_c_ps2_mem_card_has_slot_name,
        "cPS2MemCard_HasSlotName",
    ),
    (
        0x002c_5558,
        a_c_ps2_mem_card_mark_slot_used,
        "cPS2MemCard_MarkSlotUsed",
    ),
    (
        0x002c_5570,
        a_cps2memcard_mark_save_invalid,
        "cPS2MemCard_MarkSaveInvalid",
    ),
    (
        0x002c_5588,
        a_c_ps2_mem_card_is_slot_empty,
        "cPS2MemCard_IsSlotEmpty",
    ),
    (
        0x002c_55c0,
        a_c_ps2_mem_card_slot_has_1ac,
        "cPS2MemCard_SlotHas1AC",
    ),
    (
        0x002c_6280,
        a_cps2memcard_mark_slots_without_space,
        "cPS2MemCard_MarkSlotsWithoutSpace",
    ),
    (0x002c_6360, a_c_ps2_mem_card_close, "cPS2MemCard_Close"),
    (
        0x002c_63e8,
        a_cps2memcard_is_mc_error,
        "cPS2MemCard_IsMcError",
    ),
    (0x002c_64a8, a_c_ps2_mem_card_v15, "cPS2MemCard_v15"),
    (0x002c_64d0, a_c_ps2_mem_card_v16, "cPS2MemCard_v16"),
    (0x002c_66b8, a_c_ps2_mem_card_v39, "cPS2MemCard_v39"),
    (
        0x002c_66d8,
        a_c_ps2_mem_card_is_port_result_m11,
        "cPS2MemCard_IsPortResultM11",
    ),
    (
        0x002c_6758,
        a_c_ps2_mem_card_calc_save_size_kb,
        "cPS2MemCard_CalcSaveSizeKB",
    ),
    (
        0x002c_6810,
        a_c_ps2_mem_card_request_list_dir_all,
        "cPS2MemCard_RequestListDirAll",
    ),
    (
        0x002c_6848,
        a_c_ps2_mem_card_do_list_dir_all,
        "cPS2MemCard_DoListDirAll",
    ),
    (
        0x002c_68c8,
        a_cps2memcard_get_dir_entry_name,
        "cPS2MemCard_GetDirEntryName",
    ),
    (
        0x002c_68f0,
        a_cps2_mem_card_count_saves,
        "cPS2MemCard_CountSaves",
    ),
    (
        0x002c_6968,
        a_c_ps2_mem_card_request_open,
        "cPS2MemCard_RequestOpen",
    ),
    (0x002c_69a0, a_cps2_mem_card_do_open, "cPS2MemCard_DoOpen"),
    (
        0x002c_6a28,
        a_c_ps2_mem_card_do_close,
        "cPS2MemCard_DoClose",
    ),
    (0x002c_6a88, a_c_ps2_mem_card_do_seek, "cPS2MemCard_DoSeek"),
    (
        0x002c_6b00,
        a_c_ps2_mem_card_do_flush,
        "cPS2MemCard_DoFlush",
    ),
    (0x002c_6b78, a_c_ps2_mem_card_do_read, "cPS2MemCard_DoRead"),
    (
        0x002c_6bf8,
        a_c_ps2_mem_card_do_write,
        "cPS2MemCard_DoWrite",
    ),
    (
        0x002c_6c50,
        a_c_ps2_mem_card_request_mkdir,
        "cPS2MemCard_RequestMkdir",
    ),
    (
        0x002c_6c88,
        a_c_ps2_mem_card_do_mkdir,
        "cPS2MemCard_DoMkdir",
    ),
    (
        0x002c_6ce0,
        a_c_ps2_mem_card_request_delete,
        "cPS2MemCard_RequestDelete",
    ),
    (
        0x002c_6d18,
        a_c_ps2_mem_card_do_delete,
        "cPS2MemCard_DoDelete",
    ),
    (0x002c_6d70, a_loc_string_table_dtor, "LocStringTable_dtor"),
    (0x002c_6de0, a_loc_string_table_find, "LocStringTable_Find"),
    (
        0x002c_63f8,
        a_c_ps2_mem_card_get_slot_name,
        "cPS2MemCard_GetSlotName",
    ),
];

// --- cPS2MemCard_GetSlotName (0x002c63f8). -----------------------------------------------------

/// `D_004A3970`: the ASCII number format (`"%d"`-like) the name is built from.
const SLOT_NUMBER_FORMAT: u32 = 0x004a_3970;
/// `D_004A28A8` is gp-relative (`gp - 0x848`): the application object, whose `+0x8c` field is the
/// localisation interface the name template comes from.
const GP_APP: u32 = 0x848;
const APP_LOC_INTERFACE: u32 = 0x8c;
/// The interface's vtable pointer, and its slot 4 (`{delta, fn}` at `vt + 0x20`): the string by
/// hash lookup.
const IFACE_VTABLE: u32 = 0x04;
const IFACE_GET_STRING_SLOT: u32 = 4;
/// `D_004864E8`: the name whose hash selects the localised slot-name template.
const SLOT_NAME_KEY: u32 = 0x0048_64e8;

/// The guest bytes of the NUL-terminated string at `at` (the NUL excluded).
fn guest_ascii(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut p = at;
    loop {
        let b = c.lb(p) as u8;
        if b == 0 {
            return out;
        }
        out.push(b);
        p = p.wrapping_add(1);
    }
}

/// `GetHashValue32(const char*)` (0x317670) over the bytes up to the NUL (each byte sign-extended).
fn hash_value_32(bytes: &[u8]) -> u32 {
    let mut hash = 0u32;
    for &b in bytes {
        hash = (hash << 4).wrapping_add(b as i8 as i32 as u32);
        let top = hash & 0xf000_0000;
        if top != 0 {
            hash ^= (top >> 23) ^ top;
        }
    }
    hash
}

/// `void cPS2MemCard::GetSlotName(this, int n, u16* dst)` (0x2c63f8): for a slot `0 <= n < 2`,
/// the localised template for [`SLOT_NAME_KEY`] (virtual call on the application's localisation
/// interface with the key's hash) formatted with the slot's number `n + 1` (as text) into `dst`.
/// For any other `n` nothing is written. The two private wide buffers of the old body (the
/// format and the number text) are Rust values; the old body's first `UStr_FromAscii_2` and
/// `UStr_Sprintf` also run (for nothing) when `n` is out of range, which is not observable.
pub fn c_ps2_mem_card_get_slot_name(c: &mut Cpu, n: u64, dst: u32) -> R<()> {
    let n = n as i64;
    if !(0..2).contains(&n) {
        return Ok(());
    }
    let format = guest_ascii(c, SLOT_NUMBER_FORMAT);
    let number = match wprintf::ustr_sprintf_ascii_checked(
        &format,
        &[WArg::Int((n as u32).wrapping_add(1))],
    ) {
        Ok(units) => units,
        Err(_) => {
            let pc = c.pc;
            c.fatal(pc, "cPS2MemCard_GetSlotName: bad slot number format");
            return Ok(());
        }
    };
    let app = c.lw(gp_addr(c, 0u32.wrapping_sub(GP_APP))) as u32;
    let iface = c.lw(app.wrapping_add(APP_LOC_INTERFACE)) as u32;
    let key = hash_value_32(&guest_ascii(c, SLOT_NAME_KEY));
    let template = gvcall(c, iface, IFACE_VTABLE, IFACE_GET_STRING_SLOT, &[key])?;
    let units = wprintf::ustr_sprintf_guest_format(c, template, &[WArg::Wide(Some(&number))]);
    for (k, &u) in units.iter().enumerate() {
        c.sh(dst.wrapping_add(2 * k as u32), u as u64);
    }
    c.sh(dst.wrapping_add(2 * units.len() as u32), 0);
    Ok(())
}

pub fn a_c_ps2_mem_card_get_slot_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_get_slot_name(c, arg64(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

/// The authored adapters (address, adapter, name): installed by tests only until qualified.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row
    /// `list-n26-worldpainter-quadtree-2`).
    const GATE: u32 = DATA + 0x3b40;
    const MAGIC: u32 = 0x5e26_0002;

    /// Private fixture range: `DATA+0x174_0000 .. DATA+0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CONTROL: u32 = F + 0x100;
    const CONTROL_UNWIND: u32 = F + 0x180;
    const V67_TABLE: u32 = F + 0x1c0;
    const JOURNAL: u32 = F + 0x200;
    const OBJ: u32 = F + 0x1000;
    const BUF: u32 = F + 0x3000;
    const NAME: u32 = F + 0x5000;
    const TABLE: u32 = F + 0x6000;
    const VT: u32 = F + 0x7000;
    const UNWIND_PC: u32 = 0x00de_ad00;

    const SLOT_MEMSET: u32 = 0;
    const SLOT_STRCPY: u32 = 1;
    const SLOT_STRLEN: u32 = 2;
    const SLOT_SET_STATE: u32 = 3;
    const SLOT_USTR_FROM_ASCII: u32 = 4;
    const SLOT_CLEAR_DIR_CACHE: u32 = 5;
    const SLOT_CLEAR_DIR_ENTRY: u32 = 6;
    const SLOT_MC_SYNC: u32 = 7;
    const SLOT_MC_GET_DIR: u32 = 8;
    const SLOT_MC_OPEN: u32 = 9;
    const SLOT_MC_CLOSE: u32 = 10;
    const SLOT_MC_SEEK: u32 = 11;
    const SLOT_MC_FLUSH: u32 = 12;
    const SLOT_MC_READ: u32 = 13;
    const SLOT_MC_WRITE: u32 = 14;
    const SLOT_MC_MKDIR: u32 = 15;
    const SLOT_MC_DELETE: u32 = 16;
    const SLOT_MEM_FREE: u32 = 17;
    const SLOT_DELETE: u32 = 18;
    const SLOT_V20: u32 = 19;
    const SLOT_V22: u32 = 20;
    const SLOT_V67: u32 = 21;
    const SLOT_COUNT: u32 = 22;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put16(c: &mut Cpu, at: u32, v: u16) {
        c.bus.write16(at, v);
    }

    fn put8(c: &mut Cpu, at: u32, v: u8) {
        c.bus.write8(at, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn set_ans(c: &mut Cpu, slot: u32, v: u32) {
        put32(c, CONTROL + 4 * slot, v);
    }

    fn unwind(c: &mut Cpu, mask: u32) {
        put32(c, CONTROL_UNWIND, mask);
    }

    fn finish_fake(c: &mut Cpu, slot: u32) {
        c.pc = if c.bus.read32(CONTROL_UNWIND) & (1u32 << slot) != 0 {
            UNWIND_PC
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fake {
        ($name:ident, $slot:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let ans = c.bus.read32(CONTROL + 4 * $slot);
                c.g[V0][0] = sx(ans);
                finish_fake(c, $slot);
            }
        };
    }

    gated_fake!(
        fake_memset,
        SLOT_MEMSET,
        ssx3_ee::s14::f_003e6448__generated
    );
    gated_fake!(
        fake_strcpy,
        SLOT_STRCPY,
        ssx3_ee::s15::f_004166f4__generated
    );
    gated_fake!(
        fake_set_state,
        SLOT_SET_STATE,
        ssx3_ee::s08::f_002c48c0__generated
    );
    gated_fake!(
        fake_ustr_from_ascii,
        SLOT_USTR_FROM_ASCII,
        ssx3_ee::s08::f_002c2540__generated
    );
    gated_fake!(
        fake_clear_dir_cache,
        SLOT_CLEAR_DIR_CACHE,
        ssx3_ee::s08::f_002c5278__generated
    );
    gated_fake!(
        fake_clear_dir_entry,
        SLOT_CLEAR_DIR_ENTRY,
        ssx3_ee::s08::f_002c52d8__generated
    );
    fn fake_mc_sync(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mc_sync),
                ssx3_ee::s15::f_0040a360__generated,
            );
        }
        let ans = c.bus.read32(CONTROL + 4 * SLOT_MC_SYNC);
        let out = c.g[A2][0] as u32;
        if out != 0 {
            put32(c, out, ans);
        }
        c.g[V0][0] = sx(ans);
        finish_fake(c, SLOT_MC_SYNC);
    }

    gated_fake!(
        fake_mc_open,
        SLOT_MC_OPEN,
        ssx3_ee::s15::f_00409d10__generated
    );
    gated_fake!(
        fake_mc_close,
        SLOT_MC_CLOSE,
        ssx3_ee::s15::f_00409e70__generated
    );
    gated_fake!(
        fake_mc_seek,
        SLOT_MC_SEEK,
        ssx3_ee::s15::f_00409f28__generated
    );
    gated_fake!(
        fake_mc_flush,
        SLOT_MC_FLUSH,
        ssx3_ee::s15::f_0040ab80__generated
    );
    gated_fake!(
        fake_mc_read,
        SLOT_MC_READ,
        ssx3_ee::s15::f_0040a090__generated
    );
    gated_fake!(
        fake_mc_write,
        SLOT_MC_WRITE,
        ssx3_ee::s15::f_0040a1a8__generated
    );
    gated_fake!(
        fake_mc_mkdir,
        SLOT_MC_MKDIR,
        ssx3_ee::s15::f_00409e38__generated
    );
    gated_fake!(
        fake_mc_delete,
        SLOT_MC_DELETE,
        ssx3_ee::s15::f_0040aa68__generated
    );
    gated_fake!(
        fake_mem_free,
        SLOT_MEM_FREE,
        ssx3_ee::s06::f_002523a8__generated
    );
    gated_fake!(
        fake_delete,
        SLOT_DELETE,
        ssx3_ee::s10::f_00317e50__generated
    );
    gated_fake!(fake_v20, SLOT_V20, ssx3_ee::s08::f_002c5168__generated);
    gated_fake!(fake_v22, SLOT_V22, ssx3_ee::s08::f_002c5300__generated);

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        let mut p = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 256 && c.bus.read8(p) != 0 {
            n = n.wrapping_add(1);
            p = p.wrapping_add(1);
        }
        c.g[V0][0] = sx(n);
        finish_fake(c, SLOT_STRLEN);
    }

    fn fake_mc_get_dir(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mc_get_dir),
                ssx3_ee::s15::f_0040a688__generated,
            );
        }
        put32(c, JOURNAL, c.g[T0][0] as u32);
        put32(c, JOURNAL + 4, c.g[T1][0] as u32);
        let ans = c.bus.read32(CONTROL + 4 * SLOT_MC_GET_DIR);
        c.g[V0][0] = sx(ans);
        finish_fake(c, SLOT_MC_GET_DIR);
    }

    fn fake_v67(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_v67), ssx3_ee::s08::f_002c5588__generated);
        }
        let idx = (c.g[A1][0] as u32) & 7;
        let ans = c.bus.read32(V67_TABLE + 4 * idx);
        c.g[V0][0] = sx(ans);
        finish_fake(c, SLOT_V67);
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
            fake_memset,
            prev_cell(fake_memset),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
            fake_strcpy,
            prev_cell(fake_strcpy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
            fake_strlen,
            prev_cell(fake_strlen),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C48C0),
            fake_set_state,
            prev_cell(fake_set_state),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2540),
            fake_ustr_from_ascii,
            prev_cell(fake_ustr_from_ascii),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5278),
            fake_clear_dir_cache,
            prev_cell(fake_clear_dir_cache),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C52D8),
            fake_clear_dir_entry,
            prev_cell(fake_clear_dir_entry),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040A360),
            fake_mc_sync,
            prev_cell(fake_mc_sync),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040A688),
            fake_mc_get_dir,
            prev_cell(fake_mc_get_dir),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00409D10),
            fake_mc_open,
            prev_cell(fake_mc_open),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00409E70),
            fake_mc_close,
            prev_cell(fake_mc_close),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00409F28),
            fake_mc_seek,
            prev_cell(fake_mc_seek),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040AB80),
            fake_mc_flush,
            prev_cell(fake_mc_flush),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040A090),
            fake_mc_read,
            prev_cell(fake_mc_read),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040A1A8),
            fake_mc_write,
            prev_cell(fake_mc_write),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00409E38),
            fake_mc_mkdir,
            prev_cell(fake_mc_mkdir),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040AA68),
            fake_mc_delete,
            prev_cell(fake_mc_delete),
        );
        hook(
            addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
            fake_mem_free,
            prev_cell(fake_mem_free),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5168),
            fake_v20,
            prev_cell(fake_v20),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5300),
            fake_v22,
            prev_cell(fake_v22),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5588),
            fake_v67,
            prev_cell(fake_v67),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn setup_machine(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 0);
        arm(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        put32(c, CONTROL_UNWIND, 0);
        for i in 0..SLOT_COUNT {
            put32(c, CONTROL + 4 * i, 0);
        }
        for i in 0..8u32 {
            put32(c, V67_TABLE + 4 * i, 0);
        }
        for i in 0..16u32 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        let _ = &mut r;
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $gen:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $gen;
                f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $adapter;
                f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- cPS2MemCard_IsPortCardError. ----------------------------------------------------------

    pair!(
        old_is_port_card_error,
        new_is_port_card_error,
        ssx3_ee::s08::f_002c5168__generated,
        a_c_ps2_mem_card_is_port_card_error
    );

    /// Branches: e == -1, -3, -8..-10, -10001, -10002 (true) and -2, -4..-7, -11,
    /// -10000, -10003, positive, high-bit, zero (false); port index 0..3; high pointer bits ignored.
    #[test]
    fn c_ps2_mem_card_is_port_card_error_boundary() {
        fakes::boundary_mapped(
            old_is_port_card_error,
            new_is_port_card_error,
            72,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5168);
                fill(c, &mut r, OBJ, 0x300 / 4);
                let port = seed % 4;
                let level = OBJ + port * 0x14;
                let values = [
                    0xffff_ffffu32,
                    0xffff_fffd,
                    0xffff_fff8,
                    0xffff_fff7,
                    0xffff_fff6,
                    0xffff_fffe,
                    0xffff_fffb,
                    0xffff_fffa,
                    0xffff_fff9,
                    0,
                    1,
                    5,
                    0x8000_0000,
                    0xffff_d8ef,
                    0xffff_d8ee,
                    0x0000_d8ee,
                    0xffff_d8f0,
                    0xffff_d8ed,
                ];
                put32(c, OBJ + 0x0c, port);
                put32(c, level + 0x184, values[(seed as usize) % values.len()]);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_GetPortError. -------------------------------------------------------------

    pair!(
        old_get_port_error,
        new_get_port_error,
        ssx3_ee::s08::f_002c51d0__generated,
        a_cps2memcard_get_port_error
    );

    /// Branches: e in -7..0 and -10002/-10001 return e; e positive, -8..-10, -11..-10000,
    /// below -10002 and zero return -10 (zero also hits the -7..0 return path); ports 0..3.
    #[test]
    fn cps2memcard_get_port_error_boundary() {
        fakes::boundary_mapped(
            old_get_port_error,
            new_get_port_error,
            72,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_51d0);
                fill(c, &mut r, OBJ, 0x300 / 4);
                let port = seed % 4;
                let level = OBJ + port * 0x14;
                let values = [
                    0u32,
                    0xffff_ffff,
                    0xffff_fffe,
                    0xffff_fffd,
                    0xffff_fffc,
                    0xffff_fffb,
                    0xffff_fffa,
                    0xffff_fff9,
                    0xffff_fff8,
                    0xffff_fff7,
                    0xffff_fff6,
                    1,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_d8f0,
                    0xffff_d8ef,
                    0xffff_d8ee,
                    0xffff_d8ed,
                    0xffff_d8ec,
                ];
                put32(c, OBJ + 0x0c, port);
                put32(c, level + 0x184, values[(seed as usize) % values.len()]);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | port as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_ClearPortInfo. ------------------------------------------------------------

    pair!(
        old_clear_port_info,
        new_clear_port_info,
        ssx3_ee::s08::f_002c5250__generated,
        a_cps2memcard_clear_port_info
    );

    /// Branches: ports 0..3 write at +0x17c and +0x180; the alias port
    /// 0x2666_6654 makes the first store land on `this+0x0c`, exercising the reload of the port
    /// index before the second store (and the `v0` leftover is the second port offset).
    #[test]
    fn cps2memcard_clear_port_info_boundary() {
        fakes::boundary_mapped(
            old_clear_port_info,
            new_clear_port_info,
            64,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5250);
                fill(c, &mut r, OBJ, 0x300 / 4);
                let port = if seed % 8 == 7 {
                    0x2666_6654u32
                } else {
                    seed % 4
                };
                put32(c, OBJ + 0x0c, port);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_ClearDirCache. ------------------------------------------------------------

    pair!(
        old_clear_dir_cache,
        new_clear_dir_cache,
        ssx3_ee::s08::f_002c5278__generated,
        a_ps2_mem_card_clear_dir_cache
    );

    /// Branches: three `EA_Memset` calls with `this+0x480/0x1a4/0x4c0`, sizes `0x40/0x2d0/0x1000`,
    /// then `ClearDirEntry(this)`; the two result fields are cleared first; unwind at the first
    /// memset and at ClearDirEntry; whole `this` lane with high garbage forwarded to ClearDirEntry.
    #[test]
    fn ps2_mem_card_clear_dir_cache_boundary() {
        fakes::boundary_mapped(
            old_clear_dir_cache,
            new_clear_dir_cache,
            48,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5278);
                fill(c, &mut r, OBJ, 0x300 / 4);
                set_ans(c, SLOT_MEMSET, 0x1234_5678);
                set_ans(c, SLOT_CLEAR_DIR_ENTRY, 0x8765_4321);
                match seed % 8 {
                    6 => unwind(c, 1 << SLOT_CLEAR_DIR_ENTRY),
                    7 => unwind(c, 1 << SLOT_MEMSET),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_ClearDirEntry. ------------------------------------------------------------

    pair!(
        old_clear_dir_entry,
        new_clear_dir_entry,
        ssx3_ee::s08::f_002c52d8__generated,
        a_c_ps2_mem_card_clear_dir_entry
    );

    /// Straight-line call: `EA_Memset(this+0x480, 0, 0x40)`, including an unwind at the call and
    /// high garbage in the incoming pointer register (ignored by the low-address arithmetic).
    #[test]
    fn c_ps2_mem_card_clear_dir_entry_boundary() {
        fakes::boundary_mapped(
            old_clear_dir_entry,
            new_clear_dir_entry,
            32,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_52d8);
                fill(c, &mut r, OBJ, 0x100 / 4);
                set_ans(c, SLOT_MEMSET, 0xdead_beef);
                if seed % 6 == 5 {
                    unwind(c, 1 << SLOT_MEMSET);
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_IsPortNotPS2Card. ---------------------------------------------------------

    pair!(
        old_is_port_not_ps2_card,
        new_is_port_not_ps2_card,
        ssx3_ee::s08::f_002c5300__generated,
        a_c_ps2_mem_card_is_port_not_ps2_card
    );

    /// Branches: the error word equal to -10002 (true) and its neighbours/positive/random
    /// values (false); ports 0..3; high bits of both arguments ignored.
    #[test]
    fn c_ps2_mem_card_is_port_not_ps2_card_boundary() {
        fakes::boundary_mapped(
            old_is_port_not_ps2_card,
            new_is_port_not_ps2_card,
            64,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5300);
                fill(c, &mut r, OBJ, 0x300 / 4);
                let port = seed % 4;
                let level = OBJ + port * 0x14;
                let values = [
                    0xffff_d8eeu32,
                    0x0000_d8ee,
                    0xffff_d8ed,
                    0xffff_d8ef,
                    0xffff_fffe,
                    0,
                    1,
                    0x8000_0000,
                ];
                put32(c, OBJ + 0x0c, port);
                put32(c, level + 0x184, values[(seed as usize) % values.len()]);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | port as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_GetFreeSpaceForPort. ------------------------------------------------------

    pair!(
        old_get_free_space,
        new_get_free_space,
        ssx3_ee::s08::f_002c5320__generated,
        a_cps2memcard_get_free_space_for_port
    );

    /// Straight-line load: free-space word at `+0x180` returned sign-extended, including values
    /// with the high bit set and random words; ports 0..3.
    #[test]
    fn cps2memcard_get_free_space_for_port_boundary() {
        fakes::boundary_mapped(
            old_get_free_space,
            new_get_free_space,
            48,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5320);
                fill(c, &mut r, OBJ, 0x300 / 4);
                let port = seed % 4;
                let level = OBJ + port * 0x14;
                let v = match seed % 6 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    2 => 0x8000_0000,
                    3 => 0x7fff_ffff,
                    4 => 1,
                    _ => r.next_u32(),
                };
                put32(c, OBJ + 0x0c, port);
                put32(c, level + 0x180, v);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | port as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_v52. ----------------------------------------------------------------------

    pair!(
        old_v52,
        new_v52,
        ssx3_ee::s08::f_002c5358__generated,
        a_c_ps2_mem_card_v52
    );

    /// Branches: e == -7, e == -10001, e in -5..0 (true); e == -6, e <= -8 other than -10001,
    /// positive and high-bit values (false); ports 0..3.
    #[test]
    fn c_ps2_mem_card_v52_boundary() {
        fakes::boundary_mapped(
            old_v52,
            new_v52,
            72,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5358);
                fill(c, &mut r, OBJ, 0x300 / 4);
                let port = seed % 4;
                let level = OBJ + port * 0x14;
                let values = [
                    0xffff_fff9u32,
                    0xffff_fffa,
                    0xffff_fffb,
                    0xffff_fffc,
                    0xffff_fffd,
                    0xffff_fffe,
                    0xffff_ffff,
                    0,
                    1,
                    5,
                    0xffff_fff8,
                    0xffff_fff7,
                    0xffff_fff6,
                    0xffff_d8ef,
                    0xffff_d8f0,
                    0xffff_d8ee,
                    0x8000_0000,
                    0x7fff_ffff,
                ];
                put32(c, OBJ + 0x0c, port);
                put32(c, level + 0x184, values[(seed as usize) % values.len()]);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | port as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_IsPortFormatted. ----------------------------------------------------------

    pair!(
        old_is_port_formatted,
        new_is_port_formatted,
        ssx3_ee::s08::f_002c53b0__generated,
        a_c_ps2_mem_card_is_port_formatted
    );

    /// Branches: zero word (false) and positive/high-bit negative/non-zero words (true), ports
    /// 0..3; exercises the generated unsigned 64-bit compare after sign-extending `lw`.
    #[test]
    fn c_ps2_mem_card_is_port_formatted_boundary() {
        fakes::boundary_mapped(
            old_is_port_formatted,
            new_is_port_formatted,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_53b0);
                fill(c, &mut r, OBJ, 0x300 / 4);
                let port = seed % 4;
                let level = OBJ + port * 0x14;
                let values = [
                    0u32,
                    1,
                    0xffff_ffff,
                    0x8000_0000,
                    0x7fff_ffff,
                    0x0001_0000,
                    0xffff_0000,
                ];
                put32(c, OBJ + 0x0c, port);
                put32(c, level + 0x188, values[(seed as usize) % values.len()]);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | port as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_GetPortChangedFlag. -------------------------------------------------------

    pair!(
        old_get_port_changed_flag,
        new_get_port_changed_flag,
        ssx3_ee::s08::f_002c53c8__generated,
        a_cps2_mem_card_get_port_changed_flag
    );

    /// Branches: zero changed word (false) and non-zero positive/high-bit words (true), ports
    /// 0..3.
    #[test]
    fn cps2_mem_card_get_port_changed_flag_boundary() {
        fakes::boundary_mapped(
            old_get_port_changed_flag,
            new_get_port_changed_flag,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_53c8);
                fill(c, &mut r, OBJ, 0x300 / 4);
                let port = seed % 4;
                let level = OBJ + port * 0x14;
                let values = [
                    0u32,
                    1,
                    0xffff_ffff,
                    0x8000_0000,
                    0x7fff_ffff,
                    0x0001_0000,
                    0xffff_0000,
                ];
                put32(c, level + 0x18c, values[(seed as usize) % values.len()]);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | port as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_HasSlotName. --------------------------------------------------------------

    pair!(
        old_has_slot_name,
        new_has_slot_name,
        ssx3_ee::s08::f_002c5528__generated,
        a_c_ps2_mem_card_has_slot_name
    );

    /// Branches: empty name (strlen 0 -> false) and non-empty names of lengths 1/5/12 (true);
    /// slots 0..3; unwind at the strlen call; the fake scans the real NUL-terminated fixture
    /// strings.
    #[test]
    fn c_ps2_mem_card_has_slot_name_boundary() {
        fakes::boundary_mapped(
            old_has_slot_name,
            new_has_slot_name,
            48,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5528);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let slot = seed % 4;
                let name = OBJ + slot * 0x78 + 0x1b0;
                let lens = [0usize, 1, 5, 12];
                let len = lens[(seed as usize / 4) % lens.len()];
                for i in 0..len {
                    put8(c, name + i as u32, b'A' + (seed % 26) as u8);
                }
                put8(c, name + len as u32, 0);
                if seed % 8 == 7 {
                    unwind(c, 1 << SLOT_STRLEN);
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | slot as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_MarkSlotUsed / MarkSaveInvalid. -------------------------------------------

    pair!(
        old_mark_slot_used,
        new_mark_slot_used,
        ssx3_ee::s08::f_002c5558__generated,
        a_c_ps2_mem_card_mark_slot_used
    );

    /// Straight-line store of 1 at `slot*0x78 + 0x1a4` for slots 0..3; the old body leaves `0x78`
    /// in `v0` (compared through the result store).
    #[test]
    fn c_ps2_mem_card_mark_slot_used_boundary() {
        fakes::boundary_mapped(
            old_mark_slot_used,
            new_mark_slot_used,
            32,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5558);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let slot = seed % 4;
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | slot as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_mark_save_invalid,
        new_mark_save_invalid,
        ssx3_ee::s08::f_002c5570__generated,
        a_cps2memcard_mark_save_invalid
    );

    /// Straight-line store of 1 at `slot*0x78 + 0x1a8` for slots 0..3; the old body leaves `0x78`
    /// in `v0`.
    #[test]
    fn cps2memcard_mark_save_invalid_boundary() {
        fakes::boundary_mapped(
            old_mark_save_invalid,
            new_mark_save_invalid,
            32,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5570);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let slot = seed % 4;
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | slot as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_IsSlotEmpty. --------------------------------------------------------------

    pair!(
        old_is_slot_empty,
        new_is_slot_empty,
        ssx3_ee::s08::f_002c5588__generated,
        a_c_ps2_mem_card_is_slot_empty
    );

    /// Branches: `+0x1a8` non-zero (returns 1 without reading `+0x1a4`) and zero with `+0x1a4`
    /// zero (0) or non-zero (1), including high-bit values; slots 0..3.
    #[test]
    fn c_ps2_mem_card_is_slot_empty_boundary() {
        fakes::boundary_mapped(
            old_is_slot_empty,
            new_is_slot_empty,
            64,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_5588);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let slot = seed % 4;
                let base = OBJ + slot * 0x78;
                let a = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    _ => r.next_u32() | 1,
                };
                let b = match (seed / 4) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                put32(c, base + 0x1a8, a);
                put32(c, base + 0x1a4, b);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | slot as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_SlotHas1AC. ---------------------------------------------------------------

    pair!(
        old_slot_has_1ac,
        new_slot_has_1ac,
        ssx3_ee::s08::f_002c55c0__generated,
        a_c_ps2_mem_card_slot_has_1ac
    );

    /// Branches: zero word (false) and positive/high-bit non-zero words (true), slots 0..3.
    #[test]
    fn c_ps2_mem_card_slot_has_1ac_boundary() {
        fakes::boundary_mapped(
            old_slot_has_1ac,
            new_slot_has_1ac,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_55c0);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let slot = seed % 4;
                let base = OBJ + slot * 0x78;
                let values = [0u32, 1, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 0x0001_0000];
                put32(c, base + 0x1ac, values[(seed as usize) % values.len()]);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | slot as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_MarkSlotsWithoutSpace. ----------------------------------------------------

    pair!(
        old_mark_slots_without_space,
        new_mark_slots_without_space,
        ssx3_ee::s08::f_002c6280__generated,
        a_cps2memcard_mark_slots_without_space
    );

    /// Branches: slot count 0 and negative (no loop; `v0` leftover sign-extended count), counts
    /// 1..4; virtual slot deltas with signed offsets; v67 returning non-zero (skip) and zero with
    /// `remain >= unit` (subtract, using low 32 bits) and `remain < unit` (mark flag), including
    /// negative sign-extended `remain`/`unit` values (64-bit signed compare); unwind at v22 and at
    /// v67. Fakes at the three virtual slots record the adjusted `this` and argument lanes.
    #[test]
    fn cps2memcard_mark_slots_without_space_boundary() {
        fakes::boundary_mapped(
            old_mark_slots_without_space,
            new_mark_slots_without_space,
            80,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6280);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let deltas: [(i16, i16, i16); 3] =
                    [(0, -0x10, 0x10), (-0x10, 0x20, 0), (0x20, 0, -0x18)];
                let (d20, d22, d67) = deltas[(seed as usize / 2) % deltas.len()];
                put16(c, VT + 0xa0, d20 as u16);
                put32(c, VT + 0xa4, 0x002c_5168);
                put16(c, VT + 0xb0, d22 as u16);
                put32(c, VT + 0xb4, 0x002c_5300);
                put16(c, VT + 0x218, d67 as u16);
                put32(c, VT + 0x21c, 0x002c_5588);
                put32(c, OBJ, VT);
                put32(c, OBJ + 0x24, 0x8000_0000 | (seed * 7));

                let count_case = seed % 8;
                let count = match count_case {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 2,
                    _ => 3,
                };
                put32(c, OBJ + 0x14, count);
                let remain = match (seed / 3) % 5 {
                    0 => 100u32,
                    1 => 10,
                    2 => 0xffff_fffb,
                    3 => 10,
                    _ => r.next_u32(),
                };
                let unit = match (seed / 5) % 5 {
                    0 => 30u32,
                    1 => 20,
                    2 => 10,
                    3 => 0xffff_fffb,
                    _ => r.next_u32(),
                };
                set_ans(c, SLOT_V20, remain);
                set_ans(c, SLOT_V22, unit);
                for i in 0..8u32 {
                    let v = match seed % 4 {
                        0 => 0,
                        1 => 1,
                        2 => (i + seed) % 2,
                        _ => {
                            if i % 2 == 0 {
                                0
                            } else {
                                3
                            }
                        }
                    };
                    put32(c, V67_TABLE + 4 * i, v);
                }
                for i in 0..4u32 {
                    put32(c, OBJ + 0x1ac + i * 0x78, r.next_u32() | 1);
                }
                match seed % 16 {
                    14 => unwind(c, 1 << SLOT_V22),
                    15 => unwind(c, 1 << SLOT_V67),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_Close. --------------------------------------------------------------------

    pair!(
        old_close,
        new_close,
        ssx3_ee::s08::f_002c6360__generated,
        a_c_ps2_mem_card_close
    );

    /// Branches: idle (`+0x40` zero, no sync call), busy with `gp+0x850` -1 (sets current
    /// port's `+0x18c` and clears two stores), busy with other result (including -2 and positive,
    /// clears once); port index 0..3; clears `+0x0c/+0x17c/+0x180/+0x184/+0x188/+0x3c` and calls
    /// ClearDirCache; unwind at the sync call and at ClearDirCache.
    #[test]
    fn c_ps2_mem_card_close_boundary() {
        fakes::boundary_mapped(
            old_close,
            new_close,
            72,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6360);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let busy = seed % 6 != 0;
                put32(c, OBJ + 0x40, if busy { 1 } else { 0 });
                let port = seed % 4;
                put32(c, OBJ + 0x0c, port);
                let gpv = match seed % 6 {
                    0 => r.next_u32(),
                    1 => 0xffff_ffff,
                    2 => 0,
                    3 => r.next_u32() | 1,
                    4 => 0xffff_fffe,
                    _ => 0xffff_ffff,
                };
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                set_ans(c, SLOT_MC_SYNC, gpv);
                set_ans(c, SLOT_CLEAR_DIR_CACHE, 0x8765_4321);
                match seed % 12 {
                    6 | 10 => unwind(c, 1 << SLOT_CLEAR_DIR_CACHE),
                    11 => unwind(c, 1 << SLOT_MC_SYNC),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_IsMcError. ----------------------------------------------------------------

    pair!(
        old_is_mc_error,
        new_is_mc_error,
        ssx3_ee::s08::f_002c63e8__generated,
        a_cps2memcard_is_mc_error
    );

    /// Branches: `(err + 0x270f)` unsigned low word in `0..=0x2705` (true), 6, 0x100,
    /// 0x7fff_ffff and wrapped negative values (false); high bits of the argument ignored.
    #[test]
    fn cps2memcard_is_mc_error_boundary() {
        fakes::boundary_mapped(
            old_is_mc_error,
            new_is_mc_error,
            64,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_63e8);
                let ks = [
                    0u32,
                    1,
                    5,
                    6,
                    7,
                    0x100,
                    (-1i32) as u32,
                    (-2i32) as u32,
                    0x7fff_ffff,
                    0x8000_0000,
                    0x2705,
                    0x2706,
                ];
                let k = ks[(seed as usize) % ks.len()];
                let err = k.wrapping_sub(0x270f);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | err as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_GetSlotName (0x002c63f8): see `slot_name_tests` below. ---------------------

    // --- cPS2MemCard_v15 / v16. ----------------------------------------------------------------

    pair!(
        old_v15,
        new_v15,
        ssx3_ee::s08::f_002c64a8__generated,
        a_c_ps2_mem_card_v15
    );

    /// Straight-line call `UStr_FromAscii_2(ascii, 0x004a3968)`: whole incoming `a2` pointer with
    /// high garbage forwarded as `a0`, constant source, negative answer sign-extended and left in
    /// `v0`, and unwind at the call.
    #[test]
    fn c_ps2_mem_card_v15_boundary() {
        fakes::boundary_mapped(
            old_v15,
            new_v15,
            32,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_64a8);
                set_ans(c, SLOT_USTR_FROM_ASCII, 0x89ab_cdef);
                if seed % 8 == 7 {
                    unwind(c, 1 << SLOT_USTR_FROM_ASCII);
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | NAME as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_v16,
        new_v16,
        ssx3_ee::s08::f_002c64d0__generated,
        a_c_ps2_mem_card_v16
    );

    /// Straight-line call `UStr_FromAscii_2(ascii, 0x004a3968)`: whole incoming `a2` pointer with
    /// high garbage forwarded as `a0`, constant source, negative answer sign-extended and left in
    /// `v0`, and unwind at the call.
    #[test]
    fn c_ps2_mem_card_v16_boundary() {
        fakes::boundary_mapped(
            old_v16,
            new_v16,
            32,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_64d0);
                set_ans(c, SLOT_USTR_FROM_ASCII, 0x7654_3210);
                if seed % 8 == 7 {
                    unwind(c, 1 << SLOT_USTR_FROM_ASCII);
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | NAME as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_v39. ----------------------------------------------------------------------

    pair!(
        old_v39,
        new_v39,
        ssx3_ee::s08::f_002c66b8__generated,
        a_c_ps2_mem_card_v39
    );

    /// Branches: whole flag word zero (copies name to `this+0x14c0`, with high garbage in the
    /// name lane), flag low word zero with only high bits set (skips the copy, preserving `v0`,
    /// testing the 64-bit compare), flag non-zero (skip), and unwind at the strcpy call.
    #[test]
    fn c_ps2_mem_card_v39_boundary() {
        fakes::boundary_mapped(
            old_v39,
            new_v39,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_66b8);
                fill(c, &mut r, OBJ, 0x1600 / 4);
                set_ans(c, SLOT_STRCPY, 0x1357_9bdf);
                let flag = match seed % 4 {
                    0 => 0u64,
                    1 => 0x0000_0001_0000_0000u64,
                    2 => full64(&mut r) | 1,
                    _ => 0u64,
                };
                if seed % 4 == 3 {
                    unwind(c, 1 << SLOT_STRCPY);
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | NAME as u64;
                c.g[A2][0] = flag;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_IsPortResultM11. ----------------------------------------------------------

    pair!(
        old_is_port_result_m11,
        new_is_port_result_m11,
        ssx3_ee::s08::f_002c66d8__generated,
        a_c_ps2_mem_card_is_port_result_m11
    );

    /// Branches: current-level error word equal to -11 (true) and neighbours/positive/random
    /// (false); port index 0..3.
    #[test]
    fn c_ps2_mem_card_is_port_result_m11_boundary() {
        fakes::boundary_mapped(
            old_is_port_result_m11,
            new_is_port_result_m11,
            60,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_66d8);
                fill(c, &mut r, OBJ, 0x300 / 4);
                let port = seed % 4;
                let level = OBJ + port * 0x14;
                let values = [
                    0xffff_fff5u32,
                    0xffff_fff4,
                    0xffff_fff6,
                    0xffff_fffe,
                    0,
                    1,
                    0x8000_0000,
                    0xffff_fffb,
                ];
                put32(c, OBJ + 0x0c, port);
                put32(c, level + 0x184, values[(seed as usize) % values.len()]);
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_CalcSaveSizeKB. -----------------------------------------------------------

    pair!(
        old_calc_save_size_kb,
        new_calc_save_size_kb,
        ssx3_ee::s08::f_002c6758__generated,
        a_c_ps2_mem_card_calc_save_size_kb
    );

    /// Branches: `(size + 0x3ff)` non-negative (uses `size + 0x3ff`, including 0, 1, 0x3ff,
    /// 0x400) and with the high bit set (uses `size + 0x7fe` then the signed shift, e.g.
    /// 0x7fff_fc01, 0xffff_ffff, 0x8000_0000, random high-bit values); `v0` sign-extended.
    #[test]
    fn c_ps2_mem_card_calc_save_size_kb_boundary() {
        fakes::boundary_mapped(
            old_calc_save_size_kb,
            new_calc_save_size_kb,
            64,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6758);
                let values = [
                    0u32,
                    1,
                    0x3ff,
                    0x400,
                    0x401,
                    0x7fff_fc00,
                    0x7fff_fc01,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_fc00,
                    0xffff_ffff,
                ];
                let size = if seed as usize % (values.len() + 1) == values.len() {
                    r.next_u32()
                } else {
                    values[(seed as usize) % values.len()]
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | size as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_RequestListDirAll. --------------------------------------------------------

    pair!(
        old_request_list_dir_all,
        new_request_list_dir_all,
        ssx3_ee::s08::f_002c6810__generated,
        a_c_ps2_mem_card_request_list_dir_all
    );

    /// Branches: normal call pair (zero `+0x54`, strcpy to `+0x139` with whole name lane, SetState
    /// 0x3c with whole `this` lane), unwind at strcpy and at SetState.
    #[test]
    fn c_ps2_mem_card_request_list_dir_all_boundary() {
        fakes::boundary_mapped(
            old_request_list_dir_all,
            new_request_list_dir_all,
            40,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6810);
                fill(c, &mut r, OBJ, 0x1000 / 4);
                put32(c, OBJ + 0x54, 0xdead_beef);
                set_ans(c, SLOT_STRCPY, 0x1234_5678);
                set_ans(c, SLOT_SET_STATE, 0x9abc_def0);
                match seed % 6 {
                    0 => unwind(c, 1 << SLOT_STRCPY),
                    1 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | NAME as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoListDirAll. -------------------------------------------------------------

    pair!(
        old_do_list_dir_all,
        new_do_list_dir_all,
        ssx3_ee::s08::f_002c6848__generated,
        a_c_ps2_mem_card_do_list_dir_all
    );

    /// Branches: memset of `this+0x4c0` then `sceMcGetDir(fd, 0, path, 0, 0x40, buffer)`
    /// (journaling `t0`/`t1`), result negative (SetState 1) and non-negative (SetState 0x3d),
    /// global `gp+0x850` store, unwind at memset/getdir/SetState.
    #[test]
    fn c_ps2_mem_card_do_list_dir_all_boundary() {
        fakes::boundary_mapped(
            old_do_list_dir_all,
            new_do_list_dir_all,
            64,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6848);
                fill(c, &mut r, OBJ, 0x1600 / 4);
                put32(c, OBJ + 0x0c, r.next_u32() | 0x8000_0000);
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                set_ans(c, SLOT_MEMSET, 0x1111_2222);
                let result = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                set_ans(c, SLOT_MC_GET_DIR, result);
                set_ans(c, SLOT_SET_STATE, 0x3333_4444);
                match seed % 10 {
                    7 => unwind(c, 1 << SLOT_MEMSET),
                    8 => unwind(c, 1 << SLOT_MC_GET_DIR),
                    9 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_GetDirEntryName. ----------------------------------------------------------

    pair!(
        old_get_dir_entry_name,
        new_get_dir_entry_name,
        ssx3_ee::s08::f_002c68c8__generated,
        a_cps2memcard_get_dir_entry_name
    );

    /// Straight-line call: strcpy from `this + (index << 6) + 0x4e0` to the whole `dst` lane with
    /// high garbage, indices 0..3, and unwind at the call.
    #[test]
    fn cps2memcard_get_dir_entry_name_boundary() {
        fakes::boundary_mapped(
            old_get_dir_entry_name,
            new_get_dir_entry_name,
            40,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_68c8);
                fill(c, &mut r, OBJ, 0x800 / 4);
                let index = seed % 4;
                set_ans(c, SLOT_STRCPY, 0x5678_9abc);
                if seed % 6 == 5 {
                    unwind(c, 1 << SLOT_STRCPY);
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | index as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | (BUF + 0x100) as u64;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_CountSaves. ---------------------------------------------------------------

    pair!(
        old_count_saves,
        new_count_saves,
        ssx3_ee::s08::f_002c68f0__generated,
        a_cps2_mem_card_count_saves
    );

    /// Branches: slot count 0 and negative (returns 0), counts 1..4 with empty/non-empty names
    /// (strlen 0 vs 1/5), re-reading the count each iteration; unwind at a strlen call.
    #[test]
    fn cps2_mem_card_count_saves_boundary() {
        fakes::boundary_mapped(
            old_count_saves,
            new_count_saves,
            48,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_68f0);
                fill(c, &mut r, OBJ, 0x400 / 4);
                let total = match seed % 8 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 2,
                    _ => 3,
                };
                put32(c, OBJ + 0x14, total);
                for i in 0..4u32 {
                    let name = OBJ + 0x1b0 + i * 0x78;
                    let lens = [0usize, 1, 5];
                    let len = lens[((i as usize) + (seed as usize)) % lens.len()];
                    for k in 0..len {
                        put8(c, name + k as u32, b'a' + (seed % 26) as u8);
                    }
                    put8(c, name + len as u32, 0);
                }
                if seed % 12 == 11 {
                    unwind(c, 1 << SLOT_STRLEN);
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_RequestOpen. --------------------------------------------------------------

    pair!(
        old_request_open,
        new_request_open,
        ssx3_ee::s08::f_002c6968__generated,
        a_c_ps2_mem_card_request_open
    );

    /// Branches: store the low 32 bits of the mode at `+0x14e0` (with high garbage in the mode
    /// register), strcpy the whole name lane to `+0xf9`, SetState(this, 0x3f); unwind at strcpy
    /// and SetState.
    #[test]
    fn c_ps2_mem_card_request_open_boundary() {
        fakes::boundary_mapped(
            old_request_open,
            new_request_open,
            40,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6968);
                fill(c, &mut r, OBJ, 0x1600 / 4);
                put32(c, OBJ + 0x14e0, 0xdead_beef);
                set_ans(c, SLOT_STRCPY, 0x1234_5678);
                set_ans(c, SLOT_SET_STATE, 0x9abc_def0);
                match seed % 6 {
                    0 => unwind(c, 1 << SLOT_STRCPY),
                    1 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | NAME as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | ((seed * 7 + 1) as u64);
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoOpen. -------------------------------------------------------------------

    pair!(
        old_do_open,
        new_do_open,
        ssx3_ee::s08::f_002c69a0__generated,
        a_cps2_mem_card_do_open
    );

    /// Branches: result negative (SetState 1) and non-negative (SetState 0x40); port and mode
    /// words with the high bit set (sign-extended `lw` lanes), `+0x18` set to -1 before the call,
    /// global result store, unwind at sceMcOpen and SetState.
    #[test]
    fn cps2_mem_card_do_open_boundary() {
        fakes::boundary_mapped(
            old_do_open,
            new_do_open,
            64,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_69a0);
                fill(c, &mut r, OBJ, 0x1600 / 4);
                put32(c, OBJ + 0x18, 0xdead_beef);
                put32(
                    c,
                    OBJ + 0x0c,
                    if seed % 3 == 0 {
                        r.next_u32() | 0x8000_0000
                    } else {
                        r.next_u32() & 0x7fff_ffff
                    },
                );
                put32(
                    c,
                    OBJ + 0x14e0,
                    if seed % 4 == 0 {
                        r.next_u32() | 0x8000_0000
                    } else {
                        r.next_u32() & 0x7fff_ffff
                    },
                );
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                let result = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                set_ans(c, SLOT_MC_OPEN, result);
                set_ans(c, SLOT_SET_STATE, 0x2468_ace0);
                match seed % 12 {
                    8 => unwind(c, 1 << SLOT_MC_OPEN),
                    9 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoClose. ------------------------------------------------------------------

    pair!(
        old_do_close,
        new_do_close,
        ssx3_ee::s08::f_002c6a28__generated,
        a_c_ps2_mem_card_do_close
    );

    /// Branches: close result stored into `gp+0x850` (low 32 bits), SetState(this, 0x4a); whole
    /// `this` lane with high garbage; file descriptor with high bit set (sign-extended `lw`) and
    /// unwind at sceMcClose/SetState.
    #[test]
    fn c_ps2_mem_card_do_close_boundary() {
        fakes::boundary_mapped(
            old_do_close,
            new_do_close,
            48,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6a28);
                fill(c, &mut r, OBJ, 0x100 / 4);
                let fd = if seed % 3 == 0 {
                    r.next_u32() | 0x8000_0000
                } else {
                    r.next_u32() & 0x7fff_ffff
                };
                put32(c, OBJ + 0x18, fd);
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                set_ans(c, SLOT_MC_CLOSE, 0x1357_9bdf);
                set_ans(c, SLOT_SET_STATE, 0x2468_ace0);
                match seed % 10 {
                    8 => unwind(c, 1 << SLOT_MC_CLOSE),
                    9 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoSeek. -------------------------------------------------------------------

    pair!(
        old_do_seek,
        new_do_seek,
        ssx3_ee::s08::f_002c6a88__generated,
        a_c_ps2_mem_card_do_seek
    );

    /// Branches: seek result negative (SetState 1) and non-negative (SetState 0x42), three
    /// sign-extended loaded arguments, global store, unwind at sceMcSeek/SetState.
    #[test]
    fn c_ps2_mem_card_do_seek_boundary() {
        fakes::boundary_mapped(
            old_do_seek,
            new_do_seek,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6a88);
                fill(c, &mut r, OBJ, 0x1600 / 4);
                put32(c, OBJ + 0x18, r.next_u32());
                put32(c, OBJ + 0x14e4, r.next_u32());
                put32(c, OBJ + 0x14e8, r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                let result = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                set_ans(c, SLOT_MC_SEEK, result);
                set_ans(c, SLOT_SET_STATE, 0x2468_ace0);
                match seed % 10 {
                    8 => unwind(c, 1 << SLOT_MC_SEEK),
                    9 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoFlush. ------------------------------------------------------------------

    pair!(
        old_do_flush,
        new_do_flush,
        ssx3_ee::s08::f_002c6b00__generated,
        a_c_ps2_mem_card_do_flush
    );

    /// Branches: flush result non-negative (SetState 0x48) and negative (SetState 1), global
    /// store, sign-extended fd lane, unwind at sceMcFlush/SetState.
    #[test]
    fn c_ps2_mem_card_do_flush_boundary() {
        fakes::boundary_mapped(
            old_do_flush,
            new_do_flush,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6b00);
                fill(c, &mut r, OBJ, 0x100 / 4);
                put32(c, OBJ + 0x18, r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                let result = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                set_ans(c, SLOT_MC_FLUSH, result);
                set_ans(c, SLOT_SET_STATE, 0x2468_ace0);
                match seed % 10 {
                    8 => unwind(c, 1 << SLOT_MC_FLUSH),
                    9 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoRead. -------------------------------------------------------------------

    pair!(
        old_do_read,
        new_do_read,
        ssx3_ee::s08::f_002c6b78__generated,
        a_c_ps2_mem_card_do_read
    );

    /// Branches: read result negative (SetState 1) and non-negative (SetState 0x44), three
    /// sign-extended loaded arguments, global store, unwind at sceMcRead/SetState.
    #[test]
    fn c_ps2_mem_card_do_read_boundary() {
        fakes::boundary_mapped(
            old_do_read,
            new_do_read,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6b78);
                fill(c, &mut r, OBJ, 0x1600 / 4);
                put32(c, OBJ + 0x18, r.next_u32());
                put32(c, OBJ + 0x2c, r.next_u32());
                put32(c, OBJ + 0x24, r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                let result = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                set_ans(c, SLOT_MC_READ, result);
                set_ans(c, SLOT_SET_STATE, 0x2468_ace0);
                match seed % 10 {
                    8 => unwind(c, 1 << SLOT_MC_READ),
                    9 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoWrite. ------------------------------------------------------------------

    pair!(
        old_do_write,
        new_do_write,
        ssx3_ee::s08::f_002c6bf8__generated,
        a_c_ps2_mem_card_do_write
    );

    /// Branches: write result negative (SetState 1) and non-negative (SetState 0x46), three
    /// sign-extended loaded arguments, global store, unwind at sceMcWrite/SetState.
    #[test]
    fn c_ps2_mem_card_do_write_boundary() {
        fakes::boundary_mapped(
            old_do_write,
            new_do_write,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6bf8);
                fill(c, &mut r, OBJ, 0x1600 / 4);
                put32(c, OBJ + 0x18, r.next_u32());
                put32(c, OBJ + 0x2c, r.next_u32());
                put32(c, OBJ + 0x24, r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                let result = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                set_ans(c, SLOT_MC_WRITE, result);
                set_ans(c, SLOT_SET_STATE, 0x2468_ace0);
                match seed % 10 {
                    8 => unwind(c, 1 << SLOT_MC_WRITE),
                    9 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_RequestMkdir. -------------------------------------------------------------

    pair!(
        old_request_mkdir,
        new_request_mkdir,
        ssx3_ee::s08::f_002c6c50__generated,
        a_c_ps2_mem_card_request_mkdir
    );

    /// Branches: store the low 32 bits of the mode at `+0x20`, strcpy the whole name lane to
    /// `+0xf9`, SetState(this, 0x4b), unwind at strcpy and SetState.
    #[test]
    fn c_ps2_mem_card_request_mkdir_boundary() {
        fakes::boundary_mapped(
            old_request_mkdir,
            new_request_mkdir,
            40,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6c50);
                fill(c, &mut r, OBJ, 0x1000 / 4);
                put32(c, OBJ + 0x20, 0xdead_beef);
                set_ans(c, SLOT_STRCPY, 0x1234_5678);
                set_ans(c, SLOT_SET_STATE, 0x9abc_def0);
                match seed % 6 {
                    0 => unwind(c, 1 << SLOT_STRCPY),
                    1 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | NAME as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | ((seed * 11 + 3) as u64);
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoMkdir. ------------------------------------------------------------------

    pair!(
        old_do_mkdir,
        new_do_mkdir,
        ssx3_ee::s08::f_002c6c88__generated,
        a_c_ps2_mem_card_do_mkdir
    );

    /// Branches: mkdir result negative (SetState 1) and non-negative (SetState 0x4c),
    /// `sceMcMkdir(port, 0, name)` argument lanes, global store, unwind at sceMcMkdir/SetState.
    #[test]
    fn c_ps2_mem_card_do_mkdir_boundary() {
        fakes::boundary_mapped(
            old_do_mkdir,
            new_do_mkdir,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6c88);
                fill(c, &mut r, OBJ, 0x400 / 4);
                put32(c, OBJ + 0x0c, r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                let result = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                set_ans(c, SLOT_MC_MKDIR, result);
                set_ans(c, SLOT_SET_STATE, 0x2468_ace0);
                match seed % 10 {
                    8 => unwind(c, 1 << SLOT_MC_MKDIR),
                    9 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_RequestDelete. ------------------------------------------------------------

    pair!(
        old_request_delete,
        new_request_delete,
        ssx3_ee::s08::f_002c6ce0__generated,
        a_c_ps2_mem_card_request_delete
    );

    /// Branches: strcpy the whole name lane to `+0xf9`, SetState(this, 0x4d), unwind at strcpy
    /// and SetState.
    #[test]
    fn c_ps2_mem_card_request_delete_boundary() {
        fakes::boundary_mapped(
            old_request_delete,
            new_request_delete,
            36,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6ce0);
                fill(c, &mut r, OBJ, 0x400 / 4);
                set_ans(c, SLOT_STRCPY, 0x1234_5678);
                set_ans(c, SLOT_SET_STATE, 0x9abc_def0);
                match seed % 6 {
                    0 => unwind(c, 1 << SLOT_STRCPY),
                    1 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | NAME as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_DoDelete. -----------------------------------------------------------------

    pair!(
        old_do_delete,
        new_do_delete,
        ssx3_ee::s08::f_002c6d18__generated,
        a_c_ps2_mem_card_do_delete
    );

    /// Branches: delete result negative (SetState 1) and non-negative (SetState 0x4e),
    /// `sceMcDelete(port, 0, name)` argument lanes, global store, unwind at sceMcDelete/SetState.
    #[test]
    fn c_ps2_mem_card_do_delete_boundary() {
        fakes::boundary_mapped(
            old_do_delete,
            new_do_delete,
            56,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6d18);
                fill(c, &mut r, OBJ, 0x400 / 4);
                put32(c, OBJ + 0x0c, r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x850), r.next_u32());
                let result = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                set_ans(c, SLOT_MC_DELETE, result);
                set_ans(c, SLOT_SET_STATE, 0x2468_ace0);
                match seed % 10 {
                    8 => unwind(c, 1 << SLOT_MC_DELETE),
                    9 => unwind(c, 1 << SLOT_SET_STATE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LocStringTable_dtor. ------------------------------------------------------------------

    pair!(
        old_string_table_dtor,
        new_string_table_dtor,
        ssx3_ee::s08::f_002c6d70__generated,
        a_loc_string_table_dtor
    );

    /// Branches: owned pointer zero (no free) and non-zero (free with sign-extended pointer),
    /// flags bit 0 clear (returns `v0 = 0` even after a nonzero free answer) and set (delete with
    /// the whole incoming `this` lane, returning the delete answer); unwind at free and delete.
    #[test]
    fn loc_string_table_dtor_boundary() {
        fakes::boundary_mapped(
            old_string_table_dtor,
            new_string_table_dtor,
            72,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6d70);
                fill(c, &mut r, OBJ, 0x40 / 4);
                let owned = match seed % 4 {
                    0 => 0u32,
                    1 => BUF + 0x80,
                    2 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                put32(c, OBJ + 0x04, owned);
                let flags = match seed % 6 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 0x0000_0001_0000_0000u64,
                    3 => full64(&mut r) & !1,
                    4 => full64(&mut r) | 1,
                    _ => (full64(&mut r) & !1) | ((seed as u64) & 1),
                };
                set_ans(c, SLOT_MEM_FREE, 0x1357_9bdf);
                set_ans(c, SLOT_DELETE, 0x2468_ace0);
                match seed % 12 {
                    10 => unwind(c, 1 << SLOT_MEM_FREE),
                    11 => unwind(c, 1 << SLOT_DELETE),
                    _ => {}
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = flags;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LocStringTable_Find. ------------------------------------------------------------------

    pair!(
        old_string_table_find,
        new_string_table_find,
        ssx3_ee::s08::f_002c6de0__generated,
        a_loc_string_table_find
    );

    /// Branches: empty table (count 0), one-entry hit, four-entry table hits and misses
    /// (immediate midpoint hit, search-loop hit, above/below bounds, converged miss), `last`
    /// smaller than the count (entry beyond `last` misses), duplicate keys, negative keys sorted
    /// in unsigned 64-bit order, high-word mismatched keys; negative/signed values returned
    /// sign-extended. The old cycle-driven event check at the loop back edge is not reached.
    #[test]
    fn loc_string_table_find_boundary() {
        fakes::boundary_mapped(
            old_string_table_find,
            new_string_table_find,
            80,
            &|c, seed| {
                let mut r = setup_machine(c, seed, 0x002c_6de0);
                let kind = seed % 10;
                let mut keys = [0u32; 8];
                let mut vals = [0u32; 8];
                let (count, last) = match kind {
                    0 => (0u32, 0u32),
                    1 => {
                        keys[0] = 0x10;
                        vals[0] = 0xffff_ff00;
                        (1, 0)
                    }
                    2..=5 => {
                        keys[0] = 0x10;
                        keys[1] = 0x14;
                        keys[2] = 0x18;
                        keys[3] = 0x1c;
                        vals[0] = 0x100;
                        vals[1] = 0xffff_fffe;
                        vals[2] = 0x7fff_ffff;
                        vals[3] = 0x8000_0000;
                        (4, 3)
                    }
                    6 => {
                        keys[0] = 0x10;
                        keys[1] = 0x20;
                        keys[2] = 0x30;
                        keys[3] = 0x40;
                        vals[0] = 1;
                        vals[1] = 2;
                        vals[2] = 3;
                        vals[3] = 4;
                        (4, 2)
                    }
                    7 => {
                        keys[0] = 0xffff_ff9c;
                        keys[1] = 0xffff_ffce;
                        keys[2] = 0xffff_ffff;
                        vals[0] = 0x5555_5555;
                        vals[1] = 0xaaaa_aaaa;
                        vals[2] = 0xffff_ffff;
                        (3, 2)
                    }
                    8 => {
                        keys[0] = 10;
                        keys[1] = 10;
                        vals[0] = 0x1111_1111;
                        vals[1] = 0x2222_2222;
                        (2, 1)
                    }
                    _ => {
                        keys[0] = 0x20;
                        keys[1] = 0x30;
                        keys[2] = 0x40;
                        vals[0] = 5;
                        vals[1] = 6;
                        vals[2] = 7;
                        (3, 2)
                    }
                };
                for i in 0..count {
                    let at = TABLE + i * 8;
                    put32(c, at, keys[i as usize]);
                    put32(c, at + 4, vals[i as usize]);
                }
                put32(c, OBJ + 0x08, last);
                put32(c, OBJ + 0x0c, count);
                put32(c, OBJ + 0x10, TABLE);
                let sub = (seed / 10) % 8;
                let key: u64 = if count == 0 {
                    match sub {
                        0 => 0,
                        1 => 0x1234_5678,
                        2 => 0xffff_ffff_ffff_ffff,
                        _ => full64(&mut r),
                    }
                } else {
                    let n = count as usize;
                    let l = (last as usize).min(n - 1);
                    match sub {
                        0 => sx(keys[0]),
                        1 => sx(keys[l]),
                        2 => {
                            if kind == 6 {
                                sx(0x40)
                            } else {
                                sx(keys[n / 2])
                            }
                        }
                        3 => {
                            let mid = ((last as i32) >> 1) as u32;
                            sx(keys[mid as usize])
                        }
                        4 => 0x0000_0001_0000_0000u64 | (sx(keys[0]) & 0xffff_ffff),
                        5 => sx(keys[0].wrapping_sub(1)),
                        6 => sx(keys[0].wrapping_add(1)),
                        _ => full64(&mut r),
                    }
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = key;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2MemCard_GetSlotName (0x002c63f8). ---------------------------------------------------

    /// Own gate word, magic and fixture range inside this module's `F` range.
    const SN_GATE: u32 = DATA + 0x3b48;
    const SN_MAGIC: u32 = 0x5e37_0002;
    const SN_F: u32 = F + 0x8000;
    const SN_CONTROL: u32 = SN_F; // +0: unwind flag, +4: template pointer, +8: high garbage
    const SN_APP: u32 = SN_F + 0x100;
    const SN_IFACE: u32 = SN_F + 0x200;
    const SN_VT: u32 = SN_F + 0x300;
    const SN_DST: u32 = SN_F + 0x400;
    const SN_TEMPLATES: u32 = SN_F + 0x800;
    const SN_FN: u32 = 0x002c_5168;

    fn put_ascii(c: &mut Cpu, at: u32, s: &str) {
        for (i, b) in s.bytes().chain(Some(0)).enumerate() {
            put8(c, at + i as u32, b);
        }
    }

    fn put_wide(c: &mut Cpu, at: u32, s: &str) {
        for (i, u) in s.encode_utf16().chain(Some(0)).enumerate() {
            put16(c, at + 2 * i as u32, u);
        }
    }

    fn sn_on(c: &mut Cpu) -> bool {
        c.bus.read32(SN_GATE) == SN_MAGIC
    }

    fn sn_from_ascii(c: &mut Cpu) {
        if !sn_on(c) {
            return fall_back(
                c,
                prev_cell(sn_from_ascii),
                ssx3_ee::s08::f_002c2540__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s08::f_002c2540__generated)
    }

    fn sn_sprintf(c: &mut Cpu) {
        if !sn_on(c) {
            return fall_back(
                c,
                prev_cell(sn_sprintf),
                ssx3_ee::s08::f_002c26d0__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s08::f_002c26d0__generated)
    }

    fn sn_hash(c: &mut Cpu) {
        if !sn_on(c) {
            return fall_back(c, prev_cell(sn_hash), ssx3_ee::s10::f_00317670__generated);
        }
        fakes::fold(c, ssx3_ee::s10::f_00317670__generated)
    }

    /// The interface's string lookup (vtable slot 4): answers the fixture's template pointer
    /// (with garbage in the high word), or unwinds.
    fn sn_lookup(c: &mut Cpu) {
        if !sn_on(c) {
            return fall_back(c, prev_cell(sn_lookup), ssx3_ee::s08::f_002c5168__generated);
        }
        fakes::fake_call(c, SN_FN);
        let ptr = c.bus.read32(SN_CONTROL + 4) as u64;
        let high = c.bus.read32(SN_CONTROL + 8) as u64;
        c.g[V0][0] = high << 32 | ptr;
        if c.bus.read32(SN_CONTROL) != 0 {
            c.pc = UNWIND_PC;
        }
    }

    // A void function: `v0` is not compared (no `pair!` store of it).
    fn old_get_slot_name(c: &mut Cpu) {
        ssx3_ee::s08::f_002c63f8__generated(c);
    }

    fn new_get_slot_name(c: &mut Cpu) {
        a_c_ps2_mem_card_get_slot_name(c);
    }

    /// Branches: `n` in 0 and 1 (the number text, the virtual lookup with a sign-extended or
    /// garbage-high answer, the final format over four templates incl. one without `%s`, three
    /// number formats, the NUL store), `n` = 2, 5, -1, -2^63 and values with the low word in
    /// range and the high word set (all skipped: nothing written), and the lookup unwinding.
    /// The vtable delta is non-zero (positive and negative) and the lookup's `a0`/`a1` are
    /// compared (this + delta, the key hash).
    #[test]
    fn c_ps2_mem_card_get_slot_name_boundary() {
        fakes::boundary_mapped(
            old_get_slot_name,
            new_get_slot_name,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, (SN_MAGIC as u64) << 32 ^ 0x002c_63f8, 0);
                crate::difftest::elf_image(c);
                for (slot, f) in [
                    (
                        addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2540),
                        sn_from_ascii as fn(&mut Cpu),
                    ),
                    (addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C26D0), sn_sprintf),
                    (addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670), sn_hash),
                    (addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5168), sn_lookup),
                ] {
                    hook(slot, f, prev_cell(f));
                }
                c.bus.write32(SN_GATE, SN_MAGIC);
                c.pc = 0x002c_63f8;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                let ns: [u64; 10] = [
                    0,
                    1,
                    1,
                    0,
                    2,
                    5,
                    u64::MAX,
                    (-2i64) as u64,
                    0x1_0000_0000,
                    0x8000_0000_0000_0000,
                ];
                let n = ns[(seed % 10) as usize];
                let tmpl = (seed / 10) % 4;
                let fmt = (seed / 3) % 3;
                let unwind = seed % 17 == 16;
                put_ascii(c, 0x004a_3970, ["%d", "%03d", "No.%d"][fmt as usize]);
                put_ascii(c, 0x0048_64e8, "SLOT_NAME_KEY");
                put32(c, GAME_GP.wrapping_sub(0x848), SN_APP);
                put32(c, SN_APP + 0x8c, SN_IFACE);
                put32(c, SN_IFACE + 4, SN_VT);
                let delta: i16 = [0x10, -0x8, 0x40][(seed % 3) as usize];
                put16(c, SN_VT + 0x20, delta as u16);
                put32(c, SN_VT + 0x24, SN_FN);
                let templates = ["Slot %s", "%s:", "Memory card slot %s!", "No number"];
                for (i, t) in templates.iter().enumerate() {
                    put_wide(c, SN_TEMPLATES + 0x40 * i as u32, t);
                }
                put32(c, SN_CONTROL, unwind as u32);
                put32(c, SN_CONTROL + 4, SN_TEMPLATES + 0x40 * tmpl);
                put32(
                    c,
                    SN_CONTROL + 8,
                    if seed % 2 == 0 { 0 } else { 0xffff_ffff },
                );
                for i in 0..16u32 {
                    put16(c, SN_DST + 2 * i, 0xaaaa);
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = n;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | SN_DST as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
