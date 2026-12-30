//! `beintsavefile` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintsavefile-1`): the save-interface singletons, save buffers, system/profile
//! save builders and loaders.
//!
//! The backend save globals (`gp-0x1ed4` singleton, `gp-0x1ecc` replay buffer, `gp-0x1ec8`
//! replay/buffer flag, `gp-0x1ed0` separately allocated save block), the profile table
//! (`0x4a6ca8`, stride `0x9b50`, ten `0xf88` sub-blocks), the save-name/flag tables (`0x535b20`,
//! `0x535b31`, stride `0x1c`) and the system-save header/bits/score regions stay in guest RAM at
//! their real addresses through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (including
//! same-unit calls, so the call logs match the generated bodies'). The inline aligned/unaligned
//! copy loops keep the old `ld`/`sd` and `ldl`/`ldr`/`sdl`/`sdr` semantics, including preserving
//! bytes outside an unaligned range in both touched aligned words.
//!
//! Rule 4 notes: the old `BESaveInt_BuildSystemSave` controller-bits loop reads its output
//! words from its private guest-stack scratch before writing them and keeps the stale bits 9..31
//! of those words; the old `LoadProfileSave` keeps its ten `keep` words in guest stack slots and
//! the old `LoadSystemSave` snapshots the 24 controller-bit bytes through stack slots. The typed
//! bodies keep those values in Rust locals instead. The boundary fixtures zero the stack window
//! so the stale-word read is controlled; `LoadSystemSave` consumes only bit 0 and the low byte
//! of each bits word, so the discarded stale bits do not reach game state.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them (including the old virtual call sites' stale
//! `a1 = object` lane, where the called slot 2 discard implementation takes only `this`), and
//! event back-edge delivery timing (native code charges no cycles; the 60 Hz boundary fixtures
//! never make an event due). Kernel services: none.

use crate::abi::set_ret;
use crate::call::{Unwound, VSlot};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const MEM_FREE: u32 = 0x0031_7e98;
const MEM_CRC16: u32 = 0x003e_62d0;
const MEMCPY: u32 = 0x0041_605c;
const STRNCPY: u32 = 0x0041_6ce0;

const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_SAVE_DATA_SIZE: u32 = 0x0014_e048;

const SAVE_GET_SYSTEM_SIZE: u32 = 0x0015_2948;
const SAVE_GET_PROFILE_SIZE: u32 = 0x0015_2ba8;
const SAVE_FREE_BUFFER: u32 = 0x0015_2700;

const BENEW_PLAYER_GET_INSTANCE: u32 = 0x0014_5970;
const BECHAR_GET_INSTANCE: u32 = 0x0014_7f78;
const BEBAGT_GET_INSTANCE: u32 = 0x0014_f900;
const BEOPTION_GET_INSTANCE: u32 = 0x0014_f250;
const BEMISSION_GET_INSTANCE: u32 = 0x0015_32a0;
const BESCORE_GET_INSTANCE: u32 = 0x0015_4948;
const BE_RESTORE_EQUIP_FLAGS: u32 = 0x0015_15b8;

const SSXAPP_INIT_LOCALE: u32 = 0x0022_8a78;
const SSXAPP_APPLY_DISPLAY: u32 = 0x0022_8c08;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp-0x1ed4`: the `BESaveInt` singleton pointer.
const SAVE_INSTANCE_GP: u32 = 0x1ed4;
/// `gp-0x1ecc`: the replay/save buffer pointer.
const SAVE_BUFFER_GP: u32 = 0x1ecc;
/// `gp-0x1ec8`: the replay/buffer flag (`bDoReplay`, also cleared as the buffer end).
const SAVE_BUFFER_END_GP: u32 = 0x1ec8;
/// `gp-0x1ed0`: the separately allocated save block (`D_004A1220`).
const SAVE_BLOCK_GP: u32 = 0x1ed0;
/// `gp-0x848`: the world/application object passed to the locale refresh.
const WORLD_GP: u32 = 0x848;

const SAVE_OBJ_ACTIVE: u32 = 0x8;
const SAVE_OBJ_VTABLE: u32 = 0xc;
const SAVE_OBJ_VTABLE_ADDR: u32 = 0x0045_ad08;
const BESAVEINT_SIZE: u64 = 0x10;
const BESAVEINT_TAG: u32 = 0x0045_a7e0;
const SAVE_BUFFER_SIZE: u64 = 0x8_0000;
const SAVE_BUFFER_TAG: u32 = 0x0045_a7f0;
const ALLOC_FLAGS: u64 = 0x100;
const SAVE_CRC_SEED: u64 = 0xfbea;

const SYSTEM_SAVE_SIZE: u32 = 0xccc;
const PROFILE_SAVE_SIZE: u32 = 0x9b61;

/// The system header at `0x535898` (written to the buffer on build, from it on load).
const SAVE_HEADER: u32 = 0x0053_5898;
const SAVE_HEADER_BYTES: u32 = 0x288;
const SAVE_HEADER_BODY_BYTES: u32 = 0x280;
/// The high-score block at `0x535c18`.
const SAVE_SCORES: u32 = 0x0053_5c18;
const SAVE_SCORES_BYTES: u32 = 0xa28;
/// The six controller-bit records at `0x535b20` (stride `0x1c`).
const SAVE_BITS_TABLE: u32 = 0x0053_5b20;
const SAVE_BITS_STRIDE: u32 = 0x1c;
const SAVE_BITS_FIELD: u32 = 0x10;
const SAVE_BITS_BYTE: u32 = 0x13;
const SAVE_BITS_COUNT: u32 = 6;
const SAVE_BITS_BYTES: u32 = 0x18;

/// The profile blocks at `0x4a6ca8` (three profiles of `0x9b50` bytes, ten `0xf88` sub-blocks,
/// the ten `keep` words at sub-block offset `0x288`).
const PROFILE_BLOCKS: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const PROFILE_BODY_BYTES: u32 = 0x9b40;
const PROFILE_SUB_STRIDE: u32 = 0xf88;
const PROFILE_SUB_KEEP: u32 = 0x288;
const PROFILE_SUB_COUNT: u32 = 10;
const PROFILE_NAME_BYTES: u32 = 0xc;
const PROFILE_FLAG_OFFSET: u32 = PROFILE_NAME_BYTES + PROFILE_STRIDE;
const PROFILE_CRC_OFFSET: u32 = PROFILE_FLAG_OFFSET + 1;
#[cfg(test)]
const SYSTEM_CRC_OFFSET: u32 = SYSTEM_SAVE_SIZE - 4;
const SYSTEM_HEADER_SCORES_OFFSET: u32 = SAVE_HEADER_BYTES + SAVE_SCORES_BYTES;

/// Save names at `0x535b20`, flag bytes at `0x535b31`, stride `0x1c`.
const PROFILE_NAME_TABLE: u32 = 0x0053_5b20;
const PROFILE_FLAG_TABLE: u32 = 0x0053_5b31;
const PROFILE_NAME_STRIDE: u32 = 0x1c;

/// Interface object vtable pointer and the slot-2 discard entry at `vt+0x10`.
const IFACE_VTABLE: u32 = 0xc;
const IFACE_DISCARD_SLOT_OFFSET: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

/// A `gp`-relative guest address.
#[inline]
fn global(c: &Cpu, offset: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(offset)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The 8 bytes at unaligned `a` (the old `ldl a+7` / `ldr a` pair).
#[inline]
fn load64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let k = (a & 7) * 8;
    let aligned = a & !7;
    let lo = c.bus.read64(aligned);
    if k == 0 {
        lo
    } else {
        let hi = c.bus.read64(aligned.wrapping_add(8));
        (lo >> k) | (hi << (64 - k))
    }
}

/// Store the 8 bytes at unaligned `a` (the old `sdl a+7` / `sdr a` pair), preserving the
/// bytes outside the range in both touched aligned words.
#[inline]
fn store64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let k = (a & 7) * 8;
    let aligned = a & !7;
    if k == 0 {
        c.bus.write64(aligned, v);
    } else {
        let lo = c.bus.read64(aligned);
        let hi = c.bus.read64(aligned.wrapping_add(8));
        let mask = (1u64 << k) - 1;
        let new_hi = (hi & !mask) | (v >> (64 - k));
        let new_lo = (lo & mask) | (v << k);
        c.bus.write64(aligned.wrapping_add(8), new_hi);
        c.bus.write64(aligned, new_lo);
    }
}

/// The 4 bytes at unaligned `a` (the old `lwl a+3` / `lwr a` pair).
#[inline]
fn load32_unaligned(c: &mut Cpu, a: u32) -> u32 {
    let k = (a & 3) * 8;
    let aligned = a & !3;
    let lo = c.bus.read32(aligned);
    if k == 0 {
        lo
    } else {
        let hi = c.bus.read32(aligned.wrapping_add(4));
        (lo >> k) | (hi << (32 - k))
    }
}

/// Store the 4 bytes at unaligned `a` (the old `swl a+3` / `swr a` pair), preserving the
/// bytes outside the range in both touched aligned words.
#[inline]
fn store32_unaligned(c: &mut Cpu, a: u32, v: u32) {
    let k = (a & 3) * 8;
    let aligned = a & !3;
    if k == 0 {
        c.bus.write32(aligned, v);
    } else {
        let lo = c.bus.read32(aligned);
        let hi = c.bus.read32(aligned.wrapping_add(4));
        let mask = (1u32 << k) - 1;
        let new_hi = (hi & !mask) | (v >> (32 - k));
        let new_lo = (lo & mask) | (v << k);
        c.bus.write32(aligned.wrapping_add(4), new_hi);
        c.bus.write32(aligned, new_lo);
    }
}

/// Copy `bytes` (a multiple of 0x20) from `src` to `dst` with 8-byte aligned `ld`/`sd` chunks.
fn copy_aligned_chunks(c: &mut Cpu, mut src: u32, mut dst: u32, bytes: u32, loop_head: u32) {
    let end = src.wrapping_add(bytes);
    loop {
        let w0 = c.bus.read64(src);
        let w1 = c.bus.read64(src.wrapping_add(0x08));
        let w2 = c.bus.read64(src.wrapping_add(0x10));
        let w3 = c.bus.read64(src.wrapping_add(0x18));
        c.bus.write64(dst, w0);
        c.bus.write64(dst.wrapping_add(0x08), w1);
        c.bus.write64(dst.wrapping_add(0x10), w2);
        c.bus.write64(dst.wrapping_add(0x18), w3);
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x20);
        if src == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, loop_head);
        }
    }
}

/// Copy `bytes` (a multiple of 0x20) from `src` to `dst` with the old `ldl`/`ldr`/`sdl`/`sdr`
/// pair semantics.
fn copy_unaligned_chunks(c: &mut Cpu, mut src: u32, mut dst: u32, bytes: u32, loop_head: u32) {
    let end = src.wrapping_add(bytes);
    loop {
        let w0 = load64_unaligned(c, src);
        let w1 = load64_unaligned(c, src.wrapping_add(0x08));
        let w2 = load64_unaligned(c, src.wrapping_add(0x10));
        let w3 = load64_unaligned(c, src.wrapping_add(0x18));
        store64_unaligned(c, dst, w0);
        store64_unaligned(c, dst.wrapping_add(0x08), w1);
        store64_unaligned(c, dst.wrapping_add(0x10), w2);
        store64_unaligned(c, dst.wrapping_add(0x18), w3);
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x20);
        if src == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, loop_head);
        }
    }
}

/// Call `getter` (no arguments), then the object's vtable slot 2 (`vt+0x10`, discard/onLoad)
/// with `this = obj + delta`.
fn discard_interface(c: &mut Cpu, getter: u32) -> R<()> {
    let obj = call_full(c, getter, [0; 8])?;
    let vt = c.lw((obj as u32).wrapping_add(IFACE_VTABLE));
    let slot = VSlot::read(c, vt, IFACE_DISCARD_SLOT_OFFSET);
    let _ = call_full(c, slot.func as u32, [slot.this(obj), 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- BESaveInt_GetInstance (0x152638). --------------------------------------------------------

/// `void* BESaveInt_GetInstance(void)` (0x152638): return the singleton at `gp-0x1ed4`,
/// allocating `0x10` bytes tagged `0x45a7e0` when it is null, storing the vtable at `+0xc`, the
/// active word 0 at `+8`, the singleton back, and clearing the buffer flag at `gp-0x1ec8`.
pub fn be_save_int_get_instance(c: &mut Cpu) -> R<u32> {
    let slot = global(c, SAVE_INSTANCE_GP);
    let inst = c.lw(slot);
    if inst == 0 {
        let block_full = call_full(
            c,
            MEM_ALLOC_NAMED,
            [BESAVEINT_SIZE, BESAVEINT_TAG as u64, 0, 0, 0, 0, 0, 0],
        )?;
        let block = block_full as u32;
        c.sw(block.wrapping_add(SAVE_OBJ_ACTIVE), 0);
        c.sw(
            block.wrapping_add(SAVE_OBJ_VTABLE),
            sx(SAVE_OBJ_VTABLE_ADDR),
        );
        c.sw(global(c, SAVE_INSTANCE_GP), block_full);
        c.sw(global(c, SAVE_BUFFER_END_GP), 0);
    }
    Ok(c.lw(global(c, SAVE_INSTANCE_GP)) as u32)
}

// --- BESaveInt_GetSaveBuffer (0x152688). ------------------------------------------------------

/// `void* BESaveInt_GetSaveBuffer(void)` (0x152688): set the buffer flag at `gp-0x1ec8` to 1,
/// allocate the `0x80000`-byte buffer (`operator_new(0x80000, 0x45a7f0, 0x100, 0)`) into
/// `gp-0x1ecc` when absent, and return the sign-extended buffer word.
pub fn be_save_int_get_save_buffer(c: &mut Cpu) -> R<u32> {
    let buf = c.lw(global(c, SAVE_BUFFER_GP));
    c.sw(global(c, SAVE_BUFFER_END_GP), 1);
    if buf == 0 {
        let new_buf = call_full(
            c,
            OPERATOR_NEW,
            [
                SAVE_BUFFER_SIZE,
                SAVE_BUFFER_TAG as u64,
                ALLOC_FLAGS,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        c.sw(global(c, SAVE_BUFFER_GP), new_buf);
    }
    Ok(c.lw(global(c, SAVE_BUFFER_GP)) as u32)
}

// --- BESaveInt_GetSaveBufferEnd (0x1526d0). ---------------------------------------------------

/// `void* BESaveInt_GetSaveBufferEnd(void)` (0x1526d0): return
/// `gp-0x1ecc + BELibrary_GetSaveDataSize(BELibrary_GetInstance())` (sign-extended 32-bit sum).
pub fn besave_int_get_save_buffer_end(c: &mut Cpu) -> R<u32> {
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let size = call_full(c, BELIBRARY_GET_SAVE_DATA_SIZE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let buffer = c.lw(global(c, SAVE_BUFFER_GP));
    Ok((buffer as u32).wrapping_add(size as u32))
}

// --- BESaveInt_FreeSaveBuffer (0x152700). -----------------------------------------------------

/// `void BESaveInt_FreeSaveBuffer(void)` (0x152700): free the block at `gp-0x1ed0` when
/// present, then clear that global.
pub fn be_save_int_free_save_buffer(c: &mut Cpu) -> R<()> {
    let buf = c.lw(global(c, SAVE_BLOCK_GP));
    if buf != 0 {
        let _ = call_full(c, MEM_FREE, [buf, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(global(c, SAVE_BLOCK_GP), 0);
    Ok(())
}

// --- BESaveInt_ReleaseSaveBuffer (0x152728). --------------------------------------------------

/// `void BESaveInt_ReleaseSaveBuffer(void)` (0x152728): free the buffer at `gp-0x1ecc` when
/// present, then clear `gp-0x1ecc` and `gp-0x1ec8`.
pub fn besave_int_release_save_buffer(c: &mut Cpu) -> R<()> {
    let buf = c.lw(global(c, SAVE_BUFFER_GP));
    if buf != 0 {
        let _ = call_full(c, MEM_FREE, [buf, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(global(c, SAVE_BUFFER_GP), 0);
    c.sw(global(c, SAVE_BUFFER_END_GP), 0);
    Ok(())
}

// --- BESaveInt_GetProfileSaveSize (0x152ba8). -------------------------------------------------

/// `int BESaveInt_GetProfileSaveSize(void)` (0x152ba8): the profile save blob is `0x9b61` bytes.
pub fn be_save_int_get_profile_save_size() -> u32 {
    PROFILE_SAVE_SIZE
}

// --- BESaveInt_Destroy (0x153050). ------------------------------------------------------------

/// `void BESaveInt_Destroy(void)` (0x153050): delete the singleton at `gp-0x1ed4` (always called),
/// read `gp-0x1ed0`, clear `gp-0x1ed4`, free the block when present and clear `gp-0x1ed0`.
pub fn be_save_int_destroy(c: &mut Cpu) -> R<()> {
    let inst = c.lw(global(c, SAVE_INSTANCE_GP));
    let _ = call_full(c, OPERATOR_DELETE, [inst, 0, 0, 0, 0, 0, 0, 0])?;
    let buf = c.lw(global(c, SAVE_BLOCK_GP));
    c.sw(global(c, SAVE_INSTANCE_GP), 0);
    if buf != 0 {
        let _ = call_full(c, MEM_FREE, [buf, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(global(c, SAVE_BLOCK_GP), 0);
    Ok(())
}

// --- BESaveInt_LoadProfileSave (0x152de0). ----------------------------------------------------

/// `int BESaveInt_LoadProfileSave(void* self, char* buf, int idx)` (0x152de0): check the CRC16
/// (seed 0xfbea) of the first `GetProfileSaveSize() - 4` bytes against the word after them;
/// on mismatch return 0. Otherwise remember the ten `keep` words of profile `idx`, copy the
/// 12-byte name, the `0x9b40`-byte profile body plus its 16-byte tail and the flag byte from the
/// buffer into the name/flag tables and profile block (aligned or unaligned by `(src|dst) & 7`),
/// call the three interfaces' slot 2, then restore each sub-block's `keep` word and call
/// `BE_RestoreCharProfileEquipFlags`. Returns 1.
pub fn be_save_int_load_profile_save(c: &mut Cpu, this: u64, buf: u64, idx: u32) -> R<u32> {
    let size_full = call_full(c, SAVE_GET_PROFILE_SIZE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let len = (size_full as u32).wrapping_sub(4);
    let crc = call_full(c, MEM_CRC16, [buf, sx(len), SAVE_CRC_SEED, 0, 0, 0, 0, 0])?;
    let buf_low = buf as u32;
    let stored = load32_unaligned(c, buf_low.wrapping_add(len));
    if crc != sx(stored) {
        return Ok(0);
    }

    let profile = PROFILE_BLOCKS.wrapping_add(idx.wrapping_mul(PROFILE_STRIDE));
    let mut keep = [0u32; PROFILE_SUB_COUNT as usize];
    let mut keep_src = profile.wrapping_add(PROFILE_SUB_KEEP);
    for i in 0..PROFILE_SUB_COUNT {
        keep[i as usize] = c.lw(keep_src) as u32;
        keep_src = keep_src.wrapping_add(PROFILE_SUB_STRIDE);
        if i + 1 < PROFILE_SUB_COUNT && event_due(c) {
            deliver_event_here(c, 0x0015_2e60);
        }
    }

    let name_entry = PROFILE_NAME_TABLE.wrapping_add(idx.wrapping_mul(PROFILE_NAME_STRIDE));
    let _ = call_full(
        c,
        STRNCPY,
        [
            sx(name_entry),
            buf,
            PROFILE_NAME_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    let src = buf_low.wrapping_add(PROFILE_NAME_BYTES);
    let dst = profile;
    if (src | dst) & 7 == 0 {
        copy_aligned_chunks(c, src, dst, PROFILE_BODY_BYTES, 0x0015_2f24);
    } else {
        copy_unaligned_chunks(c, src, dst, PROFILE_BODY_BYTES, 0x0015_2ec8);
    }
    let tail_src = src.wrapping_add(PROFILE_BODY_BYTES);
    let tail_dst = dst.wrapping_add(PROFILE_BODY_BYTES);
    let w0 = load64_unaligned(c, tail_src);
    let w1 = load64_unaligned(c, tail_src.wrapping_add(0x08));
    store64_unaligned(c, tail_dst, w0);
    store64_unaligned(c, tail_dst.wrapping_add(0x08), w1);

    let flag = c.bus.read8(buf_low.wrapping_add(PROFILE_FLAG_OFFSET));
    let flag_entry = PROFILE_FLAG_TABLE.wrapping_add(idx.wrapping_mul(PROFILE_NAME_STRIDE));
    c.bus.write8(flag_entry, flag);

    discard_interface(c, BENEW_PLAYER_GET_INSTANCE)?;
    discard_interface(c, BECHAR_GET_INSTANCE)?;
    discard_interface(c, BEBAGT_GET_INSTANCE)?;

    let mut keep_dst = profile.wrapping_add(PROFILE_SUB_KEEP);
    let mut sub = profile;
    for i in 0..PROFILE_SUB_COUNT {
        c.sw(keep_dst, keep[i as usize] as u64);
        let _ = call_full(c, BE_RESTORE_EQUIP_FLAGS, [sx(sub), 0, 0, 0, 0, 0, 0, 0])?;
        keep_dst = keep_dst.wrapping_add(PROFILE_SUB_STRIDE);
        sub = sub.wrapping_add(PROFILE_SUB_STRIDE);
        if i + 1 < PROFILE_SUB_COUNT && event_due(c) {
            deliver_event_here(c, 0x0015_3008);
        }
    }
    Ok(1)
}

// --- BESaveInt_GetSystemSaveSize (0x152948). --------------------------------------------------

/// `int BESaveInt_GetSystemSaveSize(void* self)` (0x152948): the system save blob is `0xccc`
/// bytes.
pub fn be_save_int_get_system_save_size() -> u32 {
    SYSTEM_SAVE_SIZE
}

// --- BESaveInt_BuildSystemSave (0x152758). ----------------------------------------------------

/// `void* BESaveInt_BuildSystemSave(void* self)` (0x152758): get the system save size, free the
/// old save buffer, allocate the new block (`operator_new(size, 0x45a7f0, 0x100, 0)`) into
/// `gp-0x1ed0`, copy the `0x288`-byte header and pack the six controller-bit records, call
/// `memcpy` for the `0xa28`-byte high-score block, append the CRC16 of `size-4` bytes and return
/// the sign-extended block pointer.
pub fn be_save_int_build_system_save(c: &mut Cpu, this: u64) -> R<u32> {
    let size_full = call_full(c, SAVE_GET_SYSTEM_SIZE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, SAVE_FREE_BUFFER, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let alloc_full = call_full(
        c,
        OPERATOR_NEW,
        [
            size_full,
            SAVE_BUFFER_TAG as u64,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let buffer = alloc_full as u32;
    c.sw(global(c, SAVE_BLOCK_GP), alloc_full);

    if (buffer | SAVE_HEADER) & 7 == 0 {
        copy_aligned_chunks(c, SAVE_HEADER, buffer, SAVE_HEADER_BODY_BYTES, 0x0015_2828);
    } else {
        copy_unaligned_chunks(c, SAVE_HEADER, buffer, SAVE_HEADER_BODY_BYTES, 0x0015_27c4);
    }
    let header_tail_src = SAVE_HEADER.wrapping_add(SAVE_HEADER_BODY_BYTES);
    let header_tail_dst = buffer.wrapping_add(SAVE_HEADER_BODY_BYTES);
    let tail = load64_unaligned(c, header_tail_src);
    store64_unaligned(c, header_tail_dst, tail);

    let scores_dst = buffer.wrapping_add(SAVE_HEADER_BYTES);
    let _ = call_full(
        c,
        MEMCPY,
        [
            sx(scores_dst),
            sx(SAVE_SCORES),
            SAVE_SCORES_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let bits_dst = buffer.wrapping_add(SYSTEM_HEADER_SCORES_OFFSET);

    let mut bits = [0u32; SAVE_BITS_COUNT as usize];
    for i in 0..SAVE_BITS_COUNT {
        let entry = SAVE_BITS_TABLE.wrapping_add(i.wrapping_mul(SAVE_BITS_STRIDE));
        let field = c.lw(entry.wrapping_add(SAVE_BITS_FIELD));
        let byte = c.bus.read8(entry.wrapping_add(SAVE_BITS_BYTE)) as u32;
        let bit = ((field as u32) >> 1) & 1;
        bits[i as usize] = bit | (byte << 1);
        if i + 1 < SAVE_BITS_COUNT && event_due(c) {
            deliver_event_here(c, 0x0015_2898);
        }
    }
    let b0 = bits[0] as u64 | ((bits[1] as u64) << 32);
    let b1 = bits[2] as u64 | ((bits[3] as u64) << 32);
    let b2 = bits[4] as u64 | ((bits[5] as u64) << 32);
    store64_unaligned(c, bits_dst, b0);
    store64_unaligned(c, bits_dst.wrapping_add(0x08), b1);
    store64_unaligned(c, bits_dst.wrapping_add(0x10), b2);

    let crc_buf = c.lw(global(c, SAVE_BLOCK_GP));
    let len = (size_full as u32).wrapping_sub(4);
    let crc = call_full(
        c,
        MEM_CRC16,
        [crc_buf, sx(len), SAVE_CRC_SEED, 0, 0, 0, 0, 0],
    )?;
    let crc_off = SAVE_HEADER_BYTES
        .wrapping_add(SAVE_SCORES_BYTES)
        .wrapping_add(SAVE_BITS_BYTES);
    store32_unaligned(c, buffer.wrapping_add(crc_off), crc as u32);
    let ret_word = c.lw(global(c, SAVE_BLOCK_GP)) as u32;
    Ok(ret_word)
}

// --- BESaveInt_BuildProfileSave (0x152950). ---------------------------------------------------

/// `void* BESaveInt_BuildProfileSave(void* self, int idx)` (0x152950): get the profile save
/// size, free the old block, allocate the new block into `gp-0x1ed0`, copy the profile name,
/// the `0x9b40`-byte profile body plus its 16-byte tail and the flag byte into the buffer
/// (aligned or unaligned by `(src|dst) & 7`), call the five interfaces' slot 2, append the CRC16
/// of `size-4` bytes and return the sign-extended block pointer.
pub fn be_save_int_build_profile_save(c: &mut Cpu, this: u64, idx: u32) -> R<u32> {
    let size_full = call_full(c, SAVE_GET_PROFILE_SIZE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, SAVE_FREE_BUFFER, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let alloc_full = call_full(
        c,
        OPERATOR_NEW,
        [
            size_full,
            SAVE_BUFFER_TAG as u64,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let buffer = alloc_full as u32;
    c.sw(global(c, SAVE_BLOCK_GP), alloc_full);

    let name_entry = PROFILE_NAME_TABLE.wrapping_add(idx.wrapping_mul(PROFILE_NAME_STRIDE));
    let _ = call_full(
        c,
        STRNCPY,
        [
            alloc_full,
            sx(name_entry),
            PROFILE_NAME_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    let src = PROFILE_BLOCKS.wrapping_add(idx.wrapping_mul(PROFILE_STRIDE));
    let dst = buffer.wrapping_add(PROFILE_NAME_BYTES);
    if (src | dst) & 7 == 0 {
        copy_aligned_chunks(c, src, dst, PROFILE_BODY_BYTES, 0x0015_2a58);
    } else {
        copy_unaligned_chunks(c, src, dst, PROFILE_BODY_BYTES, 0x0015_29f4);
    }
    let tail_src = src.wrapping_add(PROFILE_BODY_BYTES);
    let tail_dst = dst.wrapping_add(PROFILE_BODY_BYTES);
    let w0 = load64_unaligned(c, tail_src);
    let w1 = load64_unaligned(c, tail_src.wrapping_add(0x08));
    store64_unaligned(c, tail_dst, w0);
    store64_unaligned(c, tail_dst.wrapping_add(0x08), w1);

    let flag_entry = PROFILE_FLAG_TABLE.wrapping_add(idx.wrapping_mul(PROFILE_NAME_STRIDE));
    let flag = c.bus.read8(flag_entry);
    c.bus.write8(buffer.wrapping_add(PROFILE_FLAG_OFFSET), flag);

    discard_interface(c, BENEW_PLAYER_GET_INSTANCE)?;
    discard_interface(c, BEBAGT_GET_INSTANCE)?;
    discard_interface(c, BEMISSION_GET_INSTANCE)?;
    discard_interface(c, BESCORE_GET_INSTANCE)?;
    discard_interface(c, BECHAR_GET_INSTANCE)?;

    let crc_buf = c.lw(global(c, SAVE_BLOCK_GP));
    let len = (size_full as u32).wrapping_sub(4);
    let crc = call_full(
        c,
        MEM_CRC16,
        [crc_buf, sx(len), SAVE_CRC_SEED, 0, 0, 0, 0, 0],
    )?;
    let ret_word = c.lw(global(c, SAVE_BLOCK_GP)) as u32;
    store32_unaligned(c, buffer.wrapping_add(PROFILE_CRC_OFFSET), crc as u32);
    Ok(ret_word)
}

// --- BESaveInt_LoadSystemSave (0x152bb0). -----------------------------------------------------

/// `int BESaveInt_LoadSystemSave(void* self, char* buf)` (0x152bb0): check the CRC16 (seed
/// 0xfbea) of `GetSystemSaveSize() - 4` bytes against the word after them; on mismatch return
/// 0. Otherwise copy the `0x288`-byte header from the buffer to `0x535898` (aligned or unaligned
/// by `(src|dst) & 7`), call the option interface's slot 2, copy the `0xa28`-byte high-score
/// block with `memcpy` to `0x535c18`, call the score interface's slot 2, restore the six
/// controller-bit records at `0x535b20`, call the new-player interface's slot 2, refresh the
/// locale/display with the world pointer at `gp-0x848`, and return 1.
pub fn be_save_int_load_system_save(c: &mut Cpu, this: u64, buf: u64) -> R<u32> {
    let size_full = call_full(c, SAVE_GET_SYSTEM_SIZE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let len = (size_full as u32).wrapping_sub(4);
    let crc = call_full(c, MEM_CRC16, [buf, sx(len), SAVE_CRC_SEED, 0, 0, 0, 0, 0])?;
    let buf_low = buf as u32;
    let stored = load32_unaligned(c, buf_low.wrapping_add(len));
    if crc != sx(stored) {
        return Ok(0);
    }

    if (buf_low | SAVE_HEADER) & 7 == 0 {
        copy_aligned_chunks(c, buf_low, SAVE_HEADER, SAVE_HEADER_BODY_BYTES, 0x0015_2c8c);
    } else {
        copy_unaligned_chunks(c, buf_low, SAVE_HEADER, SAVE_HEADER_BODY_BYTES, 0x0015_2c2c);
    }
    let tail_src = buf_low.wrapping_add(SAVE_HEADER_BODY_BYTES);
    let tail_dst = SAVE_HEADER.wrapping_add(SAVE_HEADER_BODY_BYTES);
    let tail = load64_unaligned(c, tail_src);
    store64_unaligned(c, tail_dst, tail);

    discard_interface(c, BEOPTION_GET_INSTANCE)?;

    let scores_src = buf_low.wrapping_add(SAVE_HEADER_BYTES);
    let _ = call_full(
        c,
        MEMCPY,
        [
            sx(SAVE_SCORES),
            sx(scores_src),
            SAVE_SCORES_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    discard_interface(c, BESCORE_GET_INSTANCE)?;

    let bits_base = buf_low.wrapping_add(SYSTEM_HEADER_SCORES_OFFSET);
    let mut bits = [0u32; SAVE_BITS_COUNT as usize];
    for i in 0..SAVE_BITS_COUNT {
        bits[i as usize] = c.lw(bits_base.wrapping_add(4 * i)) as u32;
    }
    for i in 0..SAVE_BITS_COUNT {
        let entry = SAVE_BITS_TABLE.wrapping_add(i.wrapping_mul(SAVE_BITS_STRIDE));
        let word = bits[i as usize];
        let old_field = c.lw(entry.wrapping_add(SAVE_BITS_FIELD)) as u32;
        let field = (old_field & !2) | ((word & 1) << 1);
        c.sw(entry.wrapping_add(SAVE_BITS_FIELD), field as u64);
        c.bus.write8(
            entry.wrapping_add(SAVE_BITS_BYTE),
            ((word >> 1) & 0xff) as u8,
        );
        if i + 1 < SAVE_BITS_COUNT && event_due(c) {
            deliver_event_here(c, 0x0015_2d60);
        }
    }

    discard_interface(c, BENEW_PLAYER_GET_INSTANCE)?;

    let world0 = c.lw(global(c, WORLD_GP));
    let _ = call_full(c, SSXAPP_INIT_LOCALE, [world0, 0, 0, 0, 0, 0, 0, 0])?;
    let world1 = c.lw(global(c, WORLD_GP));
    let _ = call_full(c, SSXAPP_APPLY_DISPLAY, [world1, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32_result(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_save_int_get_instance(c: &mut Cpu) {
    adapt(c, e_be_save_int_get_instance)
}

fn e_be_save_int_get_instance(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_save_int_get_instance(c)?))
}

fn a_be_save_int_get_save_buffer(c: &mut Cpu) {
    adapt(c, e_be_save_int_get_save_buffer)
}

fn e_be_save_int_get_save_buffer(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_save_int_get_save_buffer(c)?))
}

fn a_besave_int_get_save_buffer_end(c: &mut Cpu) {
    adapt(c, e_besave_int_get_save_buffer_end)
}

fn e_besave_int_get_save_buffer_end(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(besave_int_get_save_buffer_end(c)?))
}

fn a_be_save_int_free_save_buffer(c: &mut Cpu) {
    adapt(c, e_be_save_int_free_save_buffer)
}

fn e_be_save_int_free_save_buffer(c: &mut Cpu, _: &Args) -> Done {
    be_save_int_free_save_buffer(c)?;
    Ok(Out::VOID)
}

fn a_besave_int_release_save_buffer(c: &mut Cpu) {
    adapt(c, e_besave_int_release_save_buffer)
}

fn e_besave_int_release_save_buffer(c: &mut Cpu, _: &Args) -> Done {
    besave_int_release_save_buffer(c)?;
    Ok(Out::VOID)
}

fn a_be_save_int_get_profile_save_size(c: &mut Cpu) {
    adapt(c, e_be_save_int_get_profile_save_size)
}

fn e_be_save_int_get_profile_save_size(c: &mut Cpu, _: &Args) -> Done {
    let v = be_save_int_get_profile_save_size();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_be_save_int_destroy(c: &mut Cpu) {
    adapt(c, e_be_save_int_destroy)
}

fn e_be_save_int_destroy(c: &mut Cpu, _: &Args) -> Done {
    be_save_int_destroy(c)?;
    Ok(Out::VOID)
}

fn a_be_save_int_load_profile_save(c: &mut Cpu) {
    adapt(c, e_be_save_int_load_profile_save)
}

fn e_be_save_int_load_profile_save(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let buf = a.d(1);
    let idx = a.w(2);
    Ok(Out::word(be_save_int_load_profile_save(c, this, buf, idx)?))
}

fn a_be_save_int_get_system_save_size(c: &mut Cpu) {
    adapt(c, e_be_save_int_get_system_save_size)
}

fn e_be_save_int_get_system_save_size(c: &mut Cpu, _: &Args) -> Done {
    let v = be_save_int_get_system_save_size();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_be_save_int_build_system_save(c: &mut Cpu) {
    adapt(c, e_be_save_int_build_system_save)
}

fn e_be_save_int_build_system_save(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::word(be_save_int_build_system_save(c, this)?))
}

fn a_be_save_int_build_profile_save(c: &mut Cpu) {
    adapt(c, e_be_save_int_build_profile_save)
}

fn e_be_save_int_build_profile_save(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let idx = a.w(1);
    Ok(Out::word(be_save_int_build_profile_save(c, this, idx)?))
}

fn a_be_save_int_load_system_save(c: &mut Cpu) {
    adapt(c, e_be_save_int_load_system_save)
}

fn e_be_save_int_load_system_save(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let buf = a.d(1);
    Ok(Out::word(be_save_int_load_system_save(c, this, buf)?))
}

/// The replacements of this unit: (address, adapter, name).
/// BESaveInt_BuildSystemSave called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_save_int_build_system_save(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00152758;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_save_int_build_system_save)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let r = be_save_int_build_system_save(c, this);
        done_u32_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BESaveInt_GetSaveBufferEnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_besave_int_get_save_buffer_end(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001526d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_besave_int_get_save_buffer_end)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = besave_int_get_save_buffer_end(c);
        done_u32_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BESaveInt_ReleaseSaveBuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_besave_int_release_save_buffer(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00152728;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_besave_int_release_save_buffer)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = besave_int_release_save_buffer(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BESaveInt_GetSystemSaveSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_save_int_get_system_save_size(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00152948;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_save_int_get_system_save_size)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = be_save_int_get_system_save_size();
        set_ret(c, v);
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BESaveInt_GetProfileSaveSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_save_int_get_profile_save_size(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00152ba8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_save_int_get_profile_save_size)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = be_save_int_get_profile_save_size();
        set_ret(c, v);
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_2638,
        a_be_save_int_get_instance,
        "BESaveInt_GetInstance",
    ),
    (
        0x0015_2688,
        a_be_save_int_get_save_buffer,
        "BESaveInt_GetSaveBuffer",
    ),
    (
        0x0015_26d0,
        a_besave_int_get_save_buffer_end,
        "BESaveInt_GetSaveBufferEnd",
    ),
    (
        0x0015_2700,
        a_be_save_int_free_save_buffer,
        "BESaveInt_FreeSaveBuffer",
    ),
    (
        0x0015_2728,
        a_besave_int_release_save_buffer,
        "BESaveInt_ReleaseSaveBuffer",
    ),
    (
        0x0015_2ba8,
        a_be_save_int_get_profile_save_size,
        "BESaveInt_GetProfileSaveSize",
    ),
    (0x0015_3050, a_be_save_int_destroy, "BESaveInt_Destroy"),
    (
        0x0015_2de0,
        a_be_save_int_load_profile_save,
        "BESaveInt_LoadProfileSave",
    ),
    (
        0x0015_2948,
        a_be_save_int_get_system_save_size,
        "BESaveInt_GetSystemSaveSize",
    ),
    (
        0x0015_2758,
        a_be_save_int_build_system_save,
        "BESaveInt_BuildSystemSave",
    ),
    (
        0x0015_2950,
        a_be_save_int_build_profile_save,
        "BESaveInt_BuildProfileSave",
    ),
    (
        0x0015_2bb0,
        a_be_save_int_load_system_save,
        "BESaveInt_LoadSystemSave",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv`
    /// row `beintsavefile`).
    const GATE: u32 = DATA + 0x31d0;
    const MAGIC: u32 = 0x5e23_001e;

    // Fixture range: DATA + 0xe4_0000 .. DATA + 0xe8_0000.
    const F: u32 = DATA + 0xe4_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x100;
    const BUF: u32 = F + 0x1_0000;
    const OBJ_BASE: u32 = F + 0x2_0000;
    const VT_BASE: u32 = F + 0x2_2000;
    const OBJ_STRIDE: u32 = 0x100;
    const VT_STRIDE: u32 = 0x40;

    const CFG_ALLOC: u32 = 0x00;
    const CFG_LIB: u32 = 0x08;
    const CFG_CRC: u32 = 0x10;
    const CFG_DATA_SIZE: u32 = 0x14;
    const CFG_OBJ_NEW_PLAYER: u32 = 0x18;
    const CFG_OBJ_BAGT: u32 = 0x1c;
    const CFG_OBJ_MISSION: u32 = 0x20;
    const CFG_OBJ_SCORE: u32 = 0x24;
    const CFG_OBJ_CHAR: u32 = 0x28;
    const CFG_OBJ_OPTION: u32 = 0x2c;
    const CFG_CALLS: u32 = 0x30;
    const CFG_UNWIND: u32 = 0x34;

    const NEVER: u32 = 0xffff_ffff;

    /// The real base `cBEInterface::discard` (vtable slot 2), used as every fixture's virtual
    /// slot-2 target and hooked by a gated fake.
    const BE_INTERFACE_DISCARD: u32 = 0x0015_bb08;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write32(a, v as u32);
        c.bus.write32(a + 4, (v >> 32) as u32);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32_unaligned(c: &mut Cpu, a: u32, v: u32) {
        for i in 0..4u32 {
            c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
        }
    }

    fn cfg32(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read32(CFG + off) as u64 | (c.bus.read32(CFG + off + 4) as u64) << 32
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

    fn next_call_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG + CFG_CALLS);
        c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG + CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    /// This module's gated fake callees: each answers only while the machine's gate word is
    /// this module's magic, otherwise falls back to the previous override.
    macro_rules! gated_fakes {
        ($($name:ident $c:ident $shard:ident $slot:ident $gen:ident $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*
        };
    }

    gated_fakes! {
        fake_alloc_named c s10 OVERRIDE_00317D70 f_00317d70__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = cfg64(c, CFG_ALLOC);
            c.pc = c.g[RA][0] as u32;
        }
        fake_operator_new c s10 OVERRIDE_00317E30 f_00317e30__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = cfg64(c, CFG_ALLOC);
            c.pc = c.g[RA][0] as u32;
        }
        fake_operator_delete c s10 OVERRIDE_00317E50 f_00317e50__generated {
            if next_call_unwind(c) { return; }
            c.pc = c.g[RA][0] as u32;
        }
        fake_free c s10 OVERRIDE_00317E98 f_00317e98__generated {
            if next_call_unwind(c) { return; }
            c.pc = c.g[RA][0] as u32;
        }
        fake_library_instance c s01 OVERRIDE_0014DC80 f_0014dc80__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = cfg64(c, CFG_LIB);
            c.pc = c.g[RA][0] as u32;
        }
        fake_data_size c s01 OVERRIDE_0014E048 f_0014e048__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = sx(cfg32(c, CFG_DATA_SIZE));
            c.pc = c.g[RA][0] as u32;
        }
        fake_crc16 c s14 OVERRIDE_003E62D0 f_003e62d0__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = sx(cfg32(c, CFG_CRC));
            c.pc = c.g[RA][0] as u32;
        }
        fake_memcpy c s15 OVERRIDE_0041605C f_0041605c__generated {
            if next_call_unwind(c) { return; }
            c.pc = c.g[RA][0] as u32;
        }
        fake_strncpy c s15 OVERRIDE_00416CE0 f_00416ce0__generated {
            if next_call_unwind(c) { return; }
            c.pc = c.g[RA][0] as u32;
        }
        fake_get_new_player c s01 OVERRIDE_00145970 f_00145970__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = sx(cfg32(c, CFG_OBJ_NEW_PLAYER));
            c.pc = c.g[RA][0] as u32;
        }
        fake_get_char c s01 OVERRIDE_00147F78 f_00147f78__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = sx(cfg32(c, CFG_OBJ_CHAR));
            c.pc = c.g[RA][0] as u32;
        }
        fake_get_bagt c s01 OVERRIDE_0014F900 f_0014f900__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = sx(cfg32(c, CFG_OBJ_BAGT));
            c.pc = c.g[RA][0] as u32;
        }
        fake_get_mission c s01 OVERRIDE_001532A0 f_001532a0__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = sx(cfg32(c, CFG_OBJ_MISSION));
            c.pc = c.g[RA][0] as u32;
        }
        fake_get_score c s01 OVERRIDE_00154948 f_00154948__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = sx(cfg32(c, CFG_OBJ_SCORE));
            c.pc = c.g[RA][0] as u32;
        }
        fake_get_option c s01 OVERRIDE_0014F250 f_0014f250__generated {
            if next_call_unwind(c) { return; }
            c.g[V0][0] = sx(cfg32(c, CFG_OBJ_OPTION));
            c.pc = c.g[RA][0] as u32;
        }
        fake_restore_equip c s01 OVERRIDE_001515B8 f_001515b8__generated {
            if next_call_unwind(c) { return; }
            c.pc = c.g[RA][0] as u32;
        }
        fake_discard c s01 OVERRIDE_0015BB08 f_0015bb08__generated {
            if next_call_unwind(c) { return; }
            c.pc = c.g[RA][0] as u32;
        }
        fake_init_locale c s05 OVERRIDE_00228A78 f_00228a78__generated {
            if next_call_unwind(c) { return; }
            c.pc = c.g[RA][0] as u32;
        }
        fake_apply_display c s05 OVERRIDE_00228C08 f_00228c08__generated {
            if next_call_unwind(c) { return; }
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7d70, fake_alloc_named);
            hook(0x0031_7e30, fake_operator_new);
            hook(0x0031_7e50, fake_operator_delete);
            hook(0x0031_7e98, fake_free);
            hook(0x0014_dc80, fake_library_instance);
            hook(0x0014_e048, fake_data_size);
            hook(0x003e_62d0, fake_crc16);
            hook(0x0041_605c, fake_memcpy);
            hook(0x0041_6ce0, fake_strncpy);
            hook(0x0014_5970, fake_get_new_player);
            hook(0x0014_7f78, fake_get_char);
            hook(0x0014_f900, fake_get_bagt);
            hook(0x0015_32a0, fake_get_mission);
            hook(0x0015_4948, fake_get_score);
            hook(0x0014_f250, fake_get_option);
            hook(0x0015_15b8, fake_restore_equip);
            hook(0x0015_bb08, fake_discard);
            hook(0x0022_8a78, fake_init_locale);
            hook(0x0022_8c08, fake_apply_display);
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// Zero the guest stack window the old frames use (stale words the old body reads).
    fn zero_stack(c: &mut Cpu) {
        for i in 0..0x100u32 {
            c.bus.write32(SP - 0x200 + 4 * i, 0);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, calls);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        zero_stack(c);
        for i in 0..0x60 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG + CFG_UNWIND, NEVER);
        arm(c);
        r
    }

    fn setup_interfaces(c: &mut Cpu, seed: u32, r: &mut Rng) {
        let slots = [
            CFG_OBJ_NEW_PLAYER,
            CFG_OBJ_BAGT,
            CFG_OBJ_MISSION,
            CFG_OBJ_SCORE,
            CFG_OBJ_CHAR,
            CFG_OBJ_OPTION,
        ];
        for (k, slot) in slots.into_iter().enumerate() {
            let k = k as u32;
            let obj = OBJ_BASE + OBJ_STRIDE * k;
            let vt = VT_BASE + VT_STRIDE * k;
            put32(c, CFG + slot, obj);
            put32(c, obj + 0xc, vt);
            let delta = match ((seed as usize) + (k as usize)) % 5 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                _ => (r.next_u32() as i16) & !3,
            };
            put16(c, vt + 0x10, delta as u16);
            put32(c, vt + 0x14, BE_INTERFACE_DISCARD);
        }
    }

    /// Write the return value (`v0`) into `RESULT`, or 0 when a fake unwound the call (the two
    /// sides leave different scratch `v0` on early returns).
    fn finish_result(c: &mut Cpu, ra: u64) {
        let v = if c.pc == ra as u32 { c.g[V0][0] } else { 0 };
        c.bus.write64(RESULT, v);
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                let ra = c.g[RA][0];
                $adm(c);
                finish_result(c, ra);
            }
        };
    }

    pair!(new_get_instance, a_be_save_int_get_instance);
    pair!(new_get_save_buffer, a_be_save_int_get_save_buffer);
    pair!(new_get_buffer_end, a_besave_int_get_save_buffer_end);
    pair!(new_free_save_buffer, a_be_save_int_free_save_buffer);
    pair!(new_release_save_buffer, a_besave_int_release_save_buffer);
    pair!(new_profile_size, a_be_save_int_get_profile_save_size);
    pair!(new_destroy, a_be_save_int_destroy);
    pair!(new_load_profile, a_be_save_int_load_profile_save);
    pair!(new_system_size, a_be_save_int_get_system_save_size);
    pair!(new_build_system, a_be_save_int_build_system_save);
    pair!(new_build_profile, a_be_save_int_build_profile_save);
    pair!(new_load_system, a_be_save_int_load_system_save);

    // --- BESaveInt_GetInstance. ----------------------------------------------------------------
    // Branches reached: cached slot nonzero (skip allocation, varied words including high-bit
    // sign extension), null slot (alloc call, store +8/+0xc/singleton, clear buffer flag),
    // unwind out of the alloc call. Every seed's slot word is exercised by the two halves.

    #[test]
    fn be_save_int_get_instance_boundary() {
        fakes::boundary(new_get_instance, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_2638, 0);
            let cached = if seed % 2 == 0 {
                match seed % 4 {
                    0 => 0x8000_0000 | (F + 0x3_0000),
                    2 => r.next_u32(),
                    _ => F + 0x3_0000,
                }
            } else {
                0
            };
            put32(c, GAME_GP - SAVE_INSTANCE_GP, cached);
            put32(c, GAME_GP - SAVE_BUFFER_END_GP, r.next_u32());
            let block = F + 0x3_0000 + 0x40 * (seed % 4);
            put64(c, CFG + CFG_ALLOC, high_bits(&mut r, seed) | block as u64);
            put32(c, CFG + CFG_UNWIND, if seed % 8 == 5 { 0 } else { NEVER });
        });
    }

    // --- BESaveInt_GetSaveBuffer. --------------------------------------------------------------
    // Branches reached: buffer already present (set flag, return sign-extended word with high
    // bit), buffer absent (set flag before call, operator_new, store buffer, return), unwind out
    // of the allocator (flag set, buffer slot untouched).

    #[test]
    fn be_save_int_get_save_buffer_boundary() {
        fakes::boundary(new_get_save_buffer, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_2688, 0);
            let absent = seed % 2 == 1;
            let present = match seed % 4 {
                0 => 0x8000_0000 | (F + 0x2_0000),
                2 => r.next_u32(),
                _ => F + 0x2_0000,
            };
            put32(
                c,
                GAME_GP - SAVE_BUFFER_GP,
                if absent { 0 } else { present },
            );
            put32(c, GAME_GP - SAVE_BUFFER_END_GP, r.next_u32());
            let new_buf = F + 0x3_0000 + 0x40 * (seed % 4);
            put64(
                c,
                CFG + CFG_ALLOC,
                high_bits(&mut r, seed.wrapping_add(3)) | new_buf as u64,
            );
            put32(c, CFG + CFG_UNWIND, if seed % 8 == 5 { 0 } else { NEVER });
        });
    }

    // --- BESaveInt_GetSaveBufferEnd. -----------------------------------------------------------
    // Branches reached: both library-getter calls (whole 64-bit returned pointer forwarded),
    // unwind out of either call, and the sign-extended 32-bit sum of the buffer word and the
    // save-data size over zero, normal, high-bit and random words.

    #[test]
    fn besave_int_get_save_buffer_end_boundary() {
        fakes::boundary(new_get_buffer_end, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_26d0, 0);
            let lib = high_bits(&mut r, seed) | (F + 0x200 + 0x40 * (seed % 4)) as u64;
            put64(c, CFG + CFG_LIB, lib);
            let size = match seed % 5 {
                0 => 0,
                1 => 0xbb78,
                2 => 0x1000,
                3 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_DATA_SIZE, size);
            let buf = match seed % 4 {
                0 => 0,
                1 => F + 0x1_0000,
                2 => 0x8000_0000 | (F + 0x1_0000),
                _ => r.next_u32(),
            };
            put32(c, GAME_GP - SAVE_BUFFER_GP, buf);
            put32(
                c,
                CFG + CFG_UNWIND,
                if seed % 4 == 3 { (seed / 4) % 2 } else { NEVER },
            );
        });
    }

    // --- BESaveInt_FreeSaveBuffer. -------------------------------------------------------------
    // Branches reached: null block (no call, clear), present block (free call, then clear),
    // unwind out of the free call (global left uncleared).

    #[test]
    fn be_save_int_free_save_buffer_boundary() {
        fakes::boundary(new_free_save_buffer, 24, &|c, seed| {
            let _ = prepare(c, seed, 0x0015_2700, 0);
            let has = seed % 2 == 0;
            let ptr = F + 0x1_0000 + 0x40 * (seed % 4);
            put32(c, GAME_GP - SAVE_BLOCK_GP, if has { ptr } else { 0 });
            put32(c, CFG + CFG_UNWIND, if seed % 4 == 0 { 0 } else { NEVER });
        });
    }

    // --- BESaveInt_ReleaseSaveBuffer. ----------------------------------------------------------
    // Branches reached: null buffer (no call, clear both globals), present buffer (free call,
    // then clear both), unwind out of the free call (both globals left uncleared).

    #[test]
    fn besave_int_release_save_buffer_boundary() {
        fakes::boundary(new_release_save_buffer, 24, &|c, seed| {
            let _ = prepare(c, seed, 0x0015_2728, 0);
            let has = seed % 2 == 0;
            let ptr = F + 0x1_0100 + 0x20 * (seed % 4);
            put32(c, GAME_GP - SAVE_BUFFER_GP, if has { ptr } else { 0 });
            put32(c, GAME_GP - SAVE_BUFFER_END_GP, 0x1234_5678);
            put32(c, CFG + CFG_UNWIND, if seed % 4 == 0 { 0 } else { NEVER });
        });
    }

    // --- BESaveInt_GetProfileSaveSize. ---------------------------------------------------------
    // Straight line, no branches and no guest calls: returns 0x9b61.

    #[test]
    fn be_save_int_get_profile_save_size_boundary() {
        fakes::boundary_mapped(
            new_profile_size,
            16,
            &|c, seed| {
                c.pc = 0x0015_2ba8;
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x152ba8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BESaveInt_Destroy. --------------------------------------------------------------------
    // Branches reached: delete always called (null and non-null singleton); buffer absent (clear
    // singleton and block), buffer present (clear singleton, free block, clear block); unwind out
    // of delete (nothing cleared) and out of free (singleton cleared, block left).

    #[test]
    fn be_save_int_destroy_boundary() {
        fakes::boundary(new_destroy, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_3050, 0);
            let inst = match seed % 4 {
                0 => F + 0x3_0000,
                1 => 0,
                2 => 0x8000_0000 | (F + 0x3_0000),
                _ => r.next_u32(),
            };
            let buf = F + 0x3_0200 + 0x40 * (seed % 4);
            put32(c, GAME_GP - SAVE_INSTANCE_GP, inst);
            put32(
                c,
                GAME_GP - SAVE_BLOCK_GP,
                if seed % 2 == 0 { buf } else { 0 },
            );
            let unwind = match seed % 8 {
                0 => 0,
                2 => 1,
                _ => NEVER,
            };
            put32(c, CFG + CFG_UNWIND, unwind);
        });
    }

    // --- BESaveInt_LoadProfileSave. ------------------------------------------------------------
    // Branches reached: CRC mismatch (return 0 before any table write), CRC match with aligned
    // and unaligned profile copies (all four buffer alignments/idx 0..2), keep snapshot and
    // restore loop, flag byte from buffer to table, strncpy, three getter+virtual pairs with
    // signed/zero/odd deltas, unwind out of every hooked call site (CRC, strncpy, each getter and
    // virtual, restore loop). Not reached: event back-edge delivery (the 60 Hz fixtures never
    // make an event due).

    #[test]
    fn be_save_int_load_profile_save_boundary() {
        fakes::boundary(new_load_profile, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_2de0, 0);
            setup_interfaces(c, seed, &mut r);
            fill(c, &mut r, BUF, 0x2700);
            let buf = BUF + if seed % 2 == 1 { 4 } else { 0 };
            let idx = seed % 3;
            let crc = match seed % 5 {
                0 => 0,
                1 => 0xffff,
                2 => 0x8000,
                3 => u32::MAX,
                _ => r.next_u32(),
            };
            let stored = if seed % 4 == 0 { crc ^ 1 } else { crc };
            put32_unaligned(c, buf.wrapping_add(PROFILE_CRC_OFFSET), stored);
            fill(c, &mut r, SAVE_HEADER, 0x200);
            fill(c, &mut r, PROFILE_BLOCKS + idx * PROFILE_STRIDE, 0x26d4);
            put32(c, CFG + CFG_CRC, crc);
            c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(1)) | (F + 0x200) as u64;
            c.g[A1][0] = high_bits(&mut r, seed) | buf as u64;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | idx as u64;
            let unwind = if seed % 8 == 5 {
                ((seed / 8) % 18) as u32
            } else {
                NEVER
            };
            put32(c, CFG + CFG_UNWIND, unwind);
        });
    }

    // --- BESaveInt_GetSystemSaveSize. ----------------------------------------------------------
    // Straight line, no branches and no guest calls: returns 0xccc.

    #[test]
    fn be_save_int_get_system_save_size_boundary() {
        fakes::boundary_mapped(
            new_system_size,
            16,
            &|c, seed| {
                c.pc = 0x0015_2948;
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x152948, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BESaveInt_BuildSystemSave. ------------------------------------------------------------
    // Branches reached: old block present (free then clear), aligned and unaligned header copy
    // loops, controller-bit packing for all six records, memcpy call, CRC call and unaligned
    // CRC store, return of the block word, and unwind out of every hooked call site (free inside
    // FreeSaveBuffer, operator_new, memcpy, CRC). Not reached: event back-edge delivery (the
    // 60 Hz fixtures never make an event due).

    #[test]
    fn be_save_int_build_system_save_boundary() {
        fakes::boundary(new_build_system, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_2758, 0);
            fill(c, &mut r, BUF, 0x340);
            fill(c, &mut r, SAVE_HEADER, 0x200);
            let buf = BUF + if seed % 2 == 1 { 4 } else { 0 };
            put64(c, CFG + CFG_ALLOC, high_bits(&mut r, seed) | buf as u64);
            put32(c, GAME_GP - SAVE_BLOCK_GP, F + 0x3_0000);
            let crc = match seed % 4 {
                0 => 0,
                1 => 0xffff,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_CRC, crc);
            c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(1)) | (F + 0x200) as u64;
            put32(
                c,
                CFG + CFG_UNWIND,
                if seed % 8 == 5 {
                    ((seed / 8) % 4) as u32
                } else {
                    NEVER
                },
            );
        });
    }

    // --- BESaveInt_BuildProfileSave. -----------------------------------------------------------
    // Branches reached: old block freed, operator_new, strncpy, idx 0..2, aligned and unaligned
    // profile-body copy loops plus 16-byte tail and flag byte, five getter+virtual discard pairs
    // with signed/zero/odd deltas, CRC call and unaligned store, return of the block word, and
    // unwind out of every hooked call site (free, operator_new, strncpy, each getter/virtual,
    // CRC). Not reached: event back-edge delivery (the 60 Hz fixtures never make an event due).

    #[test]
    fn be_save_int_build_profile_save_boundary() {
        fakes::boundary(new_build_profile, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_2950, 0);
            setup_interfaces(c, seed, &mut r);
            fill(c, &mut r, BUF, 0x2700);
            fill(c, &mut r, SAVE_HEADER, 0x200);
            let buf = BUF + if seed % 2 == 1 { 4 } else { 0 };
            let idx = seed % 3;
            fill(c, &mut r, PROFILE_BLOCKS + idx * PROFILE_STRIDE, 0x26d4);
            put64(c, CFG + CFG_ALLOC, high_bits(&mut r, seed) | buf as u64);
            put32(c, GAME_GP - SAVE_BLOCK_GP, F + 0x3_0000);
            put32(c, CFG + CFG_CRC, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(1)) | (F + 0x200) as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(2)) | idx as u64;
            let unwind = if seed % 8 == 5 {
                ((seed / 8) % 14) as u32
            } else {
                NEVER
            };
            put32(c, CFG + CFG_UNWIND, unwind);
        });
    }

    // --- BESaveInt_LoadSystemSave. -------------------------------------------------------------
    // Branches reached: CRC mismatch (return 0), CRC match with aligned and unaligned header
    // copies, option getter+virtual, memcpy call, score getter+virtual, six controller-bit
    // restores including old field bit preservation, new-player getter+virtual, locale and
    // display calls with the world word reloaded between them, return 1, and unwind out of every
    // hooked call site. Not reached: event back-edge delivery (the 60 Hz fixtures never make an
    // event due).

    #[test]
    fn be_save_int_load_system_save_boundary() {
        fakes::boundary(new_load_system, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_2bb0, 0);
            setup_interfaces(c, seed, &mut r);
            fill(c, &mut r, BUF, 0x340);
            let buf = BUF + if seed % 2 == 1 { 4 } else { 0 };
            let crc = match seed % 5 {
                0 => 0,
                1 => 0xffff,
                2 => 0x8000_0000,
                3 => u32::MAX,
                _ => r.next_u32(),
            };
            let stored = if seed % 4 == 0 { crc ^ 1 } else { crc };
            put32_unaligned(c, buf.wrapping_add(SYSTEM_CRC_OFFSET), stored);
            fill(c, &mut r, SAVE_HEADER, 0x200);
            put32(c, CFG + CFG_CRC, crc);
            put32(c, GAME_GP - WORLD_GP, DATA + 0x200);
            c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(1)) | (F + 0x200) as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(2)) | buf as u64;
            let unwind = if seed % 8 == 5 {
                ((seed / 8) % 10) as u32
            } else {
                NEVER
            };
            put32(c, CFG + CFG_UNWIND, unwind);
        });
    }
}
