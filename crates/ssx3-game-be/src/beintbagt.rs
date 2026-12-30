//! `beintbagt` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintbagt-1`): the BAGT singleton and bag-of-tricks accessors, the
//! default-trick initializer and the table reset copy.
//!
//! The live per-character trick-slot table at `0x0053_0ec0` (profile stride `0x13ec`,
//! character stride `0x1fe`, six-byte trick records `{ +0 value0, +1 value1/button,
//! +2 flags, +4 flags2 }`), the staged copy at `0x004a_788e` (profile stride `0x9b50`,
//! record stride `0xf88`), the trick table at `0x0045_aeb8` (stride `0x14`; `u16` count
//! at `+0xc`, `u32` value / animation pointer at `+0x10`), the point table at
//! `0x0053_0600` (stride 8) and the singleton pointer at `gp - 0x1ee0` stay in guest
//! RAM at their real addresses and layouts, reached through the named offsets below.
//! The `0x0045_acd8` vtable's slot 2 (`{ i16 delta; i16; u32 fn }` at `+0x10`) is read at
//! its real layout for `BEBAGTInt_GetInstance`.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes (including the incoming lanes the old bodies forward
//! unchanged). `BEBAGTInt_InitDefaultTricks` matches the nine real jump-table targets
//! directly (the table at `0x0045_a6f0` is read-only `.rodata`); the old body's final
//! `v0` bit mask is returned explicitly because its epilogue leaves it live.
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, LO/HI leftovers of the old `mult`s, stale argument registers for callees
//! that ignore them, and event back-edge timing (native code charges no cycles, so the
//! 60 Hz boundary fixtures never make an event due). The 8-aligned copy loop in
//! `BEBAGTInt_Reset` is converted but unreachable with the real table bases (the staged
//! table starts at `0x004a_788e`, 6 mod 8), so the fixtures only reach the unaligned
//! loop. Kernel services: none.

use crate::abi::{ret, set_ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CMEM_ALLOC: u32 = 0x0031_7d70;
const CMEM_DELETE: u32 = 0x0031_7e50;
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BE_GET_RIDER_ALT_CHARACTER: u32 = 0x0014_a0b0;
const GET_UBER_TRICK_SLOT_VALUE: u32 = 0x0014_fea8;
const MEM_FILL: u32 = 0x003e_6448;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `BEBAGTInt` singleton pointer: `gp - 0x1ee0`.
const GP_BAGT_INSTANCE: u32 = 0x1ee0;

/// `cBEBAGTInterface` object fields and vtable slot 2 (`{ i16 delta; i16; u32 fn }`).
const BAGT_MEMBERS: u32 = 0x0c;
const BAGT_ACTIVE: u32 = 0x08;
const BAGT_VTABLE: u32 = 0x0045_acd8;
const BAGT_VTABLE_SLOT2: u32 = 0x10;
const BAGT_ALLOC_SIZE: u32 = 0x10;
/// `str_BEBAGTInt` (`0x0046_0000 - 0x5928`).
const BAGT_ALLOC_NAME: u32 = 0x0045_a6d8;

/// `D_0045AEB8`: the BAGT trick table (`0x14`-byte entries).
const TRICK_TABLE: u32 = 0x0045_aeb8;
const TRICK_ENTRY_STRIDE: u32 = 0x14;
const TRICK_FIELD0: u32 = 0x00;
const TRICK_FIELD2: u32 = 0x02;
const TRICK_FIELD4: u32 = 0x04;
const TRICK_FIELD6: u32 = 0x06;
const TRICK_FIELD8: u32 = 0x08;
const TRICK_FIELDA: u32 = 0x0a;
const TRICK_COUNT: u32 = 0x0c;
const TRICK_VALUE: u32 = 0x10;
/// The trick table's `anims` pointer is the same word as the `value` field.
const TRICK_ANIMS: u32 = 0x10;
const TRICK_ANIM_STRIDE_LOG2: u32 = 3;
const TRICK_ANIM_FIELD: u32 = 0x00;
const TRICK_ANIM_NONE: u32 = 0x1b6;

/// `D_00530EC0`: live six-byte per-trick slot records.
const TRICK_SLOTS: u32 = 0x0053_0ec0;
const SLOT_PROFILE_STRIDE: u32 = 0x13ec;
const SLOT_CHARACTER_STRIDE: u32 = 0x1fe;
const SLOT_TRICK_STRIDE: u32 = 6;
const SLOT_VALUE0: u32 = 0;
const SLOT_VALUE1: u32 = 1;
const SLOT_FLAGS: u32 = 2;
const SLOT_FLAGS2: u32 = 4;

/// `D_00530600`: the per-trick point table (8-byte entries).
const TRICK_POINTS: u32 = 0x0053_0600;
const TRICK_POINTS_STRIDE_LOG2: u32 = 3;
const TRICK_POINTS_VALUE: u32 = 0x00;
const TRICK_POINTS_VALUE2: u32 = 0x04;

/// Live and staged bag-trick tables and their profile/record strides.
const LIVE_TRICKS: u32 = 0x0053_0ec0;
const STAGED_TRICKS: u32 = 0x004a_788e;
const LIVE_PROFILE_STRIDE: u32 = 0x13ec;
const LIVE_RECORD_STRIDE: u32 = 0x1fe;
const STAGED_PROFILE_STRIDE: u32 = 0x9b50;
const STAGED_RECORD_STRIDE: u32 = 0xf88;

/// One record: fifteen `0x20`-byte chunks and a `0x1e`-byte tail.
const RECORD_CHUNK: u32 = 0x20;
const RECORD_BODY_BYTES: u32 = 0x1e0;
const RECORD_TAIL_WORD: u32 = 0x18;
const RECORD_TAIL_HALF: u32 = 0x1c;

/// `BEBAGTInt_InitDefaultTricks` entry layout: six bytes with fields `a @ +0`,
/// `b @ +1`, `c @ +2`, `d @ +4`; modes set entries 0..4 and 9.
const INIT_ENTRY_STRIDE: u32 = 6;
const INIT_ENTRY_B: u32 = 1;
const INIT_ENTRY_C: u32 = 2;
const INIT_ENTRY_D: u32 = 4;
const INIT_ENTRY_OFFSETS: [u32; 6] = [0x00, 0x06, 0x0c, 0x12, 0x18, 0x36];
/// `0x0046_0000 - 0x5910`: the nine-entry mode jump table in `.rodata`.
#[cfg(test)]
const INIT_JUMP_TABLE: u32 = 0x0045_a6f0;
#[cfg(test)]
const INIT_JUMP_TARGETS: [u32; 9] = [
    0x0015_05a8,
    0x0015_05ec,
    0x0015_0600,
    0x0015_063c,
    0x0015_0680,
    0x0015_06a8,
    0x0015_06ec,
    0x0015_0730,
    0x0015_0764,
];
const INIT_MODE_PAIRS: [[(u8, u8); 6]; 9] = [
    [(1, 3), (0, 2), (0, 2), (1, 2), (0, 7), (1, 3)],
    [(0, 2), (0, 2), (1, 3), (0, 3), (1, 2), (0, 9)],
    [(1, 3), (1, 3), (0, 2), (0, 2), (0, 8), (1, 3)],
    [(1, 2), (0, 3), (0, 3), (1, 2), (0, 2), (1, 6)],
    [(1, 3), (1, 2), (0, 2), (1, 2), (1, 10), (1, 3)],
    [(0, 2), (0, 3), (0, 2), (0, 2), (0, 3), (1, 7)],
    [(0, 2), (0, 2), (1, 3), (0, 3), (1, 2), (0, 8)],
    [(1, 3), (1, 2), (0, 2), (1, 3), (0, 9), (0, 2)],
    [(1, 3), (1, 2), (0, 3), (1, 2), (0, 3), (0, 10)],
];
const INIT_DEFAULT_PAIRS: [(u8, u8); 6] = [(0, 2), (1, 3), (0, 3), (1, 3), (1, 6), (1, 2)];

/// Loop back-edge heads (`event` resumes at the loop head).
const INIT_OUTER_LOOP_HEAD: u32 = 0x0015_0810;
const INIT_INNER_LOOP_HEAD: u32 = 0x0015_0858;
const RESET_OUTER_LOOP_HEAD: u32 = 0x0014_fb08;
const RESET_RECORD_LOOP_HEAD: u32 = 0x0014_fb18;
const RESET_UNALIGNED_LOOP_HEAD: u32 = 0x0014_fb40;
const RESET_ALIGNED_LOOP_HEAD: u32 = 0x0014_fb98;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn bagt_instance_slot(c: &Cpu) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(GP_BAGT_INSTANCE)
}

/// Offset of the live six-byte slot record for `(profile, character, trick)`.
#[inline]
fn slot_address(profile: u32, character: u32, trick: u32) -> u32 {
    TRICK_SLOTS
        .wrapping_add(profile.wrapping_mul(SLOT_PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(SLOT_CHARACTER_STRIDE))
        .wrapping_add(trick.wrapping_mul(SLOT_TRICK_STRIDE))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return
/// its whole 64-bit `v0`.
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

/// Copy one `0x1fe`-byte bag-trick record from `src` to `dst` as the old memcpy sequence
/// does: fifteen `0x20`-byte chunks (aligned `ld`/`sd` when both addresses are 8-aligned,
/// else the `ldl`/`ldr`/`sdl`/`sdr` pair semantics), then the `0x1e`-byte tail (three
/// unaligned doublewords, one unaligned word and a halfword).
fn copy_record(
    c: &mut Cpu,
    src_start: u32,
    dst_start: u32,
    aligned_head: u32,
    unaligned_head: u32,
) {
    let aligned = ((src_start | dst_start) & 7) == 0;
    let end = src_start.wrapping_add(RECORD_BODY_BYTES);
    let mut src = src_start;
    let mut dst = dst_start;
    if aligned {
        loop {
            let w0 = c.bus.read64(src);
            let w1 = c.bus.read64(src.wrapping_add(0x08));
            let w2 = c.bus.read64(src.wrapping_add(0x10));
            let w3 = c.bus.read64(src.wrapping_add(0x18));
            c.bus.write64(dst, w0);
            c.bus.write64(dst.wrapping_add(0x08), w1);
            c.bus.write64(dst.wrapping_add(0x10), w2);
            c.bus.write64(dst.wrapping_add(0x18), w3);
            src = src.wrapping_add(RECORD_CHUNK);
            let more = src != end;
            dst = dst.wrapping_add(RECORD_CHUNK);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, aligned_head);
            }
        }
    } else {
        loop {
            let w0 = load64_unaligned(c, src);
            let w1 = load64_unaligned(c, src.wrapping_add(0x08));
            let w2 = load64_unaligned(c, src.wrapping_add(0x10));
            let w3 = load64_unaligned(c, src.wrapping_add(0x18));
            store64_unaligned(c, dst, w0);
            store64_unaligned(c, dst.wrapping_add(0x08), w1);
            store64_unaligned(c, dst.wrapping_add(0x10), w2);
            store64_unaligned(c, dst.wrapping_add(0x18), w3);
            src = src.wrapping_add(RECORD_CHUNK);
            let more = src != end;
            dst = dst.wrapping_add(RECORD_CHUNK);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, unaligned_head);
            }
        }
    }
    let ts = src_start.wrapping_add(RECORD_BODY_BYTES);
    let td = dst_start.wrapping_add(RECORD_BODY_BYTES);
    let t0 = load64_unaligned(c, ts);
    let t1 = load64_unaligned(c, ts.wrapping_add(0x08));
    let t2 = load64_unaligned(c, ts.wrapping_add(0x10));
    let t3 = load32_unaligned(c, ts.wrapping_add(RECORD_TAIL_WORD));
    store64_unaligned(c, td, t0);
    store64_unaligned(c, td.wrapping_add(0x08), t1);
    store64_unaligned(c, td.wrapping_add(0x10), t2);
    store32_unaligned(c, td.wrapping_add(RECORD_TAIL_WORD), t3);
    let h = c.bus.read16(ts.wrapping_add(RECORD_TAIL_HALF));
    c.bus.write16(td.wrapping_add(RECORD_TAIL_HALF), h);
}

// --- BEBAGTInt_GetInstance (0x14f900). ---------------------------------------------------------

/// `BEBAGTInt* BEBAGTInt_GetInstance(void)` (0x14f900): lazily allocate the `0x10`-byte
/// singleton, install its vtable and call vtable slot 2's method at `this = mem + delta`,
/// then clear the new object's active byte; return the current singleton pointer.
pub fn be_bagt_int_get_instance(c: &mut Cpu) -> R<u32> {
    let slot = bagt_instance_slot(c);
    let existing = c.lw(slot);
    if existing == 0 {
        let mem = call_full(
            c,
            CMEM_ALLOC,
            [
                BAGT_ALLOC_SIZE as u64,
                BAGT_ALLOC_NAME as u64,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        c.sw(slot, mem);
        let mem32 = mem as u32;
        let vt = BAGT_VTABLE as u64;
        let delta = c.lh(BAGT_VTABLE.wrapping_add(BAGT_VTABLE_SLOT2)) as u32;
        let fn_word = c.lw(BAGT_VTABLE.wrapping_add(BAGT_VTABLE_SLOT2 + 4));
        let target = fn_word as u32;
        let this = sx(mem32.wrapping_add(delta));
        c.sw(mem32.wrapping_add(BAGT_MEMBERS), vt);
        let _ = call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let current = c.lw(slot) as u32;
        c.sw(current.wrapping_add(BAGT_ACTIVE), 0);
    }
    Ok(c.lw(slot) as u32)
}

// --- BEBAGTInt_SetUberTrickButton (0x14fd80). --------------------------------------------------

/// `int BEBAGTInt_SetUberTrickButton(void* self, int rider, int idx, u8 value)` (0x14fd80):
/// write `value` into the second byte of trick `idx`'s six-byte record for the rider's
/// profile and character; return 1.
pub fn bebagt_int_set_uber_trick_button(c: &mut Cpu, rider: u64, idx: u64, value: u64) -> R<u32> {
    let lanes = [rider, rider, idx, value, 0, 0, 0, 0];
    let profile = call_full(c, BE_GET_RIDER_PROFILE, lanes)?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, lanes)?;
    let at = slot_address(profile as u32, character as u32, idx as u32).wrapping_add(SLOT_VALUE1);
    c.sb(at, value);
    Ok(1)
}

// --- BEBAGTInt_ClearUberTrickBit (0x14fe08). ---------------------------------------------------

/// `int BEBAGTInt_ClearUberTrickBit(void* self, int rider, int idx, int bit)` (0x14fe08):
/// clear `bit` in the `u16` flags at `+2` of the rider's trick record; return 1.
pub fn be_bagt_int_clear_uber_trick_bit(c: &mut Cpu, rider: u64, idx: u64, bit: u64) -> R<u32> {
    let lanes = [rider, rider, idx, bit, 0, 0, 0, 0];
    let profile = call_full(c, BE_GET_RIDER_PROFILE, lanes)?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, lanes)?;
    let at = slot_address(profile as u32, character as u32, idx as u32).wrapping_add(SLOT_FLAGS);
    let flags = c.lhu(at) as u32;
    let mask = !(1u32.wrapping_shl((bit as u32) & 31));
    c.sh(at, (flags & mask) as u64);
    Ok(1)
}

// --- BEBAGTInt_GetTrickTableEntry (0x14ff90). --------------------------------------------------

/// `sTrick* BEBAGTInt_GetTrickTableEntry(void* self, int rider, int idx, int* count)`
/// (0x14ff90): return the `+0x10` word of trick-table entry `idx` (`lw`, sign-extended)
/// after storing the entry's `+0xc` halfword in `*count` (`sw`); both are read before the
/// store so an aliased output cannot change the returned value.
pub fn be_bagt_int_get_trick_table_entry(c: &mut Cpu, index: u32, out: u32) -> u32 {
    let entry = TRICK_TABLE.wrapping_add(index.wrapping_mul(TRICK_ENTRY_STRIDE));
    let count = c.lhu(entry.wrapping_add(TRICK_COUNT)) as u32;
    let value = c.lw(entry.wrapping_add(TRICK_VALUE)) as u32;
    c.sw(out, count as u64);
    value
}

// --- BEBAGTInt_TestUberTrickBitA / TestUberTrickBitB (0x14ffb8 / 0x150048). --------------------

/// Shared body of the two flag-bit tests: `(flags >> (bit & 31)) & 1` at the record's
/// `flag_offset` word (`+2` for A, `+4` for B).
fn test_uber_trick_bit(c: &mut Cpu, rider: u64, idx: u64, bit: u64, flag_offset: u32) -> R<u32> {
    let lanes = [rider, rider, idx, bit, 0, 0, 0, 0];
    let profile = call_full(c, BE_GET_RIDER_PROFILE, lanes)?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, lanes)?;
    let at = slot_address(profile as u32, character as u32, idx as u32).wrapping_add(flag_offset);
    let flags = c.lhu(at) as u32;
    Ok((((flags as i32) >> ((bit as u32) & 31)) & 1) as u32)
}

/// `int BEBAGTInt_TestUberTrickBitA(void*, int rider, int idx, int bit)` (0x14ffb8): test
/// a bit of the first flags word (`+2`).
pub fn bebagt_int_test_uber_trick_bit_a(c: &mut Cpu, rider: u64, idx: u64, bit: u64) -> R<u32> {
    test_uber_trick_bit(c, rider, idx, bit, SLOT_FLAGS)
}

/// `int BEBAGTInt_TestUberTrickBitB(void*, int rider, int idx, int bit)` (0x150048): test
/// a bit of the second flags word (`+4`).
pub fn bebagt_int_test_uber_trick_bit_b(c: &mut Cpu, rider: u64, idx: u64, bit: u64) -> R<u32> {
    test_uber_trick_bit(c, rider, idx, bit, SLOT_FLAGS2)
}

// --- BEBAGTInt_GetTrickField0..A (0x1500d8 .. 0x150178). ---------------------------------------

/// `p = &D_0045AEB8 + idx * 0x14; return *(u16 *)(p + off)`.
#[inline]
fn trick_field(c: &mut Cpu, index: u32, off: u32) -> u16 {
    let entry = TRICK_TABLE.wrapping_add(index.wrapping_mul(TRICK_ENTRY_STRIDE));
    c.lhu(entry.wrapping_add(off)) as u16
}

/// `u16 BEBAGTInt_GetTrickField0(...)` (0x1500d8): halfword +0 of a trick entry.
pub fn bebagtint_get_trick_field0(c: &mut Cpu, index: u32) -> u16 {
    trick_field(c, index, TRICK_FIELD0)
}

/// `u16 BEBAGTInt_GetTrickField2(...)` (0x1500f8): halfword +2 of a trick entry.
pub fn bebagtint_get_trick_field2(c: &mut Cpu, index: u32) -> u16 {
    trick_field(c, index, TRICK_FIELD2)
}

/// `u16 BEBAGTInt_GetTrickField4(...)` (0x150118): halfword +4 of a trick entry.
pub fn bebagtint_get_trick_field4(c: &mut Cpu, index: u32) -> u16 {
    trick_field(c, index, TRICK_FIELD4)
}

/// `u16 BEBAGTInt_GetTrickField6(...)` (0x150138): halfword +6 of a trick entry.
pub fn bebagtint_get_trick_field6(c: &mut Cpu, index: u32) -> u16 {
    trick_field(c, index, TRICK_FIELD6)
}

/// `u16 BEBAGTInt_GetTrickField8(...)` (0x150158): halfword +8 of a trick entry.
pub fn bebagtint_get_trick_field8(c: &mut Cpu, index: u32) -> u16 {
    trick_field(c, index, TRICK_FIELD8)
}

/// `u16 BEBAGTInt_GetTrickFieldA(...)` (0x150178): halfword +0xa of a trick entry.
pub fn bebagtint_get_trick_fielda(c: &mut Cpu, index: u32) -> u16 {
    trick_field(c, index, TRICK_FIELDA)
}

// --- BEBAGTInt_DestroyInstance (0x15c6e8). ------------------------------------------------------

/// `void BEBAGTInt_DestroyInstance(void)` (0x15c6e8): delete the singleton (whole
/// sign-extended pointer in `a0`) and clear its GP-relative pointer. Leaves the delete
/// call's whole `v0` as the old epilogue does.
pub fn be_bagt_int_destroy_instance(c: &mut Cpu) -> R<()> {
    let slot = bagt_instance_slot(c);
    let instance = c.lw(slot);
    let _ = call_full(c, CMEM_DELETE, [instance, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = bagt_instance_slot(c);
    c.sw(slot, 0);
    Ok(())
}

// --- BEBAGTInt_GetUberTrickSlotValue (0x14fea8). -----------------------------------------------

/// `int BEBAGTInt_GetUberTrickSlotValue(void* self, int rider, int trick, int second)`
/// (0x14fea8): -1 when trick-table entry `trick` has no slot (`+0xc` count zero), else
/// the first (`+0`) or second (`+1`, when `second` is nonzero as a whole 64-bit word)
/// byte of the rider's slot record. The valid answer is `lbu` zero-extended (0..255); -1
/// is returned as `u32::MAX` so the adapter sign-extends it to all ones.
pub fn bebagt_int_get_uber_trick_slot_value(
    c: &mut Cpu,
    rider: u64,
    trick: u64,
    second: u64,
) -> R<u32> {
    let entry = TRICK_TABLE.wrapping_add((trick as u32).wrapping_mul(TRICK_ENTRY_STRIDE));
    if c.lhu(entry.wrapping_add(TRICK_COUNT)) == 0 {
        return Ok(u32::MAX);
    }
    let lanes = [rider, rider, trick, second, 0, 0, 0, 0];
    let profile = call_full(c, BE_GET_RIDER_PROFILE, lanes)?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, lanes)?;
    let base = slot_address(profile as u32, character as u32, trick as u32);
    let byte = if second == 0 {
        SLOT_VALUE0
    } else {
        SLOT_VALUE1
    };
    Ok(c.lbu(base.wrapping_add(byte)) as u32)
}

// --- BEBAGTInt_GetTrickAnim (0x150198). --------------------------------------------------------

/// `int BEBAGTInt_GetTrickAnim(BEBAGTInt* self, int rider, int trick, int second)`
/// (0x150198): the animation a rider plays for a trick. Alternate characters 0x14/0x18
/// (trick 4, return 0xa0/0x9f), 0x19 (trick 9, 0xa2) and 0x1c (trick 4, 0xa1) have fixed
/// answers; otherwise ask the slot lookup and return `trick_table[trick].anims[slot]`
/// (`lhu`, zero-extended), or 0x1b6 when the lookup result is negative as a whole signed
/// 64-bit word. All character/trick/slot comparisons are whole 64-bit, and the slot's
/// low word indexes the animation array.
pub fn bebagt_int_get_trick_anim(
    c: &mut Cpu,
    this: u64,
    rider: u64,
    trick: u64,
    second: u64,
) -> R<u32> {
    let ch = call_full(
        c,
        BE_GET_RIDER_ALT_CHARACTER,
        [rider, rider, trick, second, 0, 0, 0, 0],
    )?;
    let special = match ch {
        0x14 if trick == 4 => Some(0xa0),
        0x18 if trick == 4 => Some(0x9f),
        0x19 if trick == 9 => Some(0xa2),
        0x1c if trick == 4 => Some(0xa1),
        _ => None,
    };
    if let Some(v) = special {
        return Ok(v);
    }
    let slot = call_full(
        c,
        GET_UBER_TRICK_SLOT_VALUE,
        [this, rider, trick, second, 0, 0, 0, 0],
    )?;
    if (slot as i64) < 0 {
        return Ok(TRICK_ANIM_NONE);
    }
    let entry = TRICK_TABLE.wrapping_add((trick as u32).wrapping_mul(TRICK_ENTRY_STRIDE));
    let anims = c.lw(entry.wrapping_add(TRICK_ANIMS)) as u32;
    let at = anims.wrapping_add((slot as u32).wrapping_shl(TRICK_ANIM_STRIDE_LOG2));
    Ok(c.lhu(at.wrapping_add(TRICK_ANIM_FIELD)) as u32)
}

// --- BEBAGTInt_GetTrickPoints / GetTrickPoints2 (0x150528 / 0x150540). -------------------------

/// `int BEBAGTInt_GetTrickPoints(BEBAGTInt* self, int trick)` (0x150528): the trick's
/// point value at `0x530600 + trick * 8` (`lw`, sign-extended).
pub fn beb_agt_int_get_trick_points(c: &mut Cpu, trick: u32) -> u32 {
    let at = TRICK_POINTS
        .wrapping_add(trick.wrapping_shl(TRICK_POINTS_STRIDE_LOG2))
        .wrapping_add(TRICK_POINTS_VALUE);
    c.lw(at) as u32
}

/// `int BEBAGTInt_GetTrickPoints2(BEBAGTInt* self, int trick)` (0x150540): the word after
/// the trick's point value at `0x530600 + trick * 8 + 4` (`lw`, sign-extended).
pub fn beb_agt_int_get_trick_points_2(c: &mut Cpu, trick: u32) -> u32 {
    let at = TRICK_POINTS
        .wrapping_add(trick.wrapping_shl(TRICK_POINTS_STRIDE_LOG2))
        .wrapping_add(TRICK_POINTS_VALUE2);
    c.lw(at) as u32
}

// --- BEBAGTInt_InitDefaultTricks (0x150558). ---------------------------------------------------

/// `void BEBAGTInt_InitDefaultTricks(int mode, BagtEntry* entries)` (0x150558): clear the
/// 15 six-byte trick entries (`0x5a` bytes), fill entries 0..4 and 9 from the per-mode
/// table (modes 0..8 unsigned whole-64; anything else uses the default row), then walk
/// all 15 entries: set and mask `c`/`d` from trick-table entry `i`'s count (`+0xc`), and
/// clear the bit `b & 31` plus the low two bits of `c`; finally mask `d` with `0xfffc`.
/// Returns the final `v0` bit mask the old epilogue leaves live (computed for entry 14).
pub fn bebagt_int_init_default_tricks(c: &mut Cpu, mode: u64, entries: u64) -> R<u64> {
    let _ = call_full(c, MEM_FILL, [entries, 0, 0x5a, 0, 0, 0, 0, 0])?;
    let pairs = if mode < 9 {
        &INIT_MODE_PAIRS[mode as usize]
    } else {
        &INIT_DEFAULT_PAIRS
    };
    let base = entries as u32;
    for (&off, &(a, b)) in INIT_ENTRY_OFFSETS.iter().zip(pairs.iter()) {
        c.sb(base.wrapping_add(off), a as u64);
        c.sb(base.wrapping_add(off + 1), b as u64);
    }
    let mut last_mask = 0u64;
    for i in 0..15u32 {
        let table_entry = TRICK_TABLE.wrapping_add(i.wrapping_mul(TRICK_ENTRY_STRIDE));
        let e = base.wrapping_add(i.wrapping_mul(INIT_ENTRY_STRIDE));
        let count = c.lhu(table_entry.wrapping_add(TRICK_COUNT));
        c.sh(e.wrapping_add(INIT_ENTRY_D), 0);
        let count_is_zero = count == 0;
        c.sh(e.wrapping_add(INIT_ENTRY_C), 0);
        if !count_is_zero {
            let count2 = c.lhu(table_entry.wrapping_add(TRICK_COUNT));
            let mut cc = c.lhu(e.wrapping_add(INIT_ENTRY_C));
            let mut dd = c.lhu(e.wrapping_add(INIT_ENTRY_D));
            let mut j: u32 = 0;
            loop {
                let bit = sx(1u32.wrapping_shl(j & 31));
                let nc = cc | bit;
                let nd = dd | bit;
                j = j.wrapping_add(1);
                cc = nc;
                dd = nd;
                if !((j as i64) < (count2 as i64)) {
                    c.sh(e.wrapping_add(INIT_ENTRY_C), cc);
                    c.sh(e.wrapping_add(INIT_ENTRY_D), dd);
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, INIT_INNER_LOOP_HEAD);
                }
            }
        }
        let b = c.lbu(e.wrapping_add(INIT_ENTRY_B));
        let mut cv = c.lhu(e.wrapping_add(INIT_ENTRY_C));
        let mut dv = c.lhu(e.wrapping_add(INIT_ENTRY_D));
        let shifted = sx(1u32.wrapping_shl((b as u32) & 31));
        let mask = !shifted;
        cv &= 0xfffc;
        cv &= mask;
        dv &= 0xfffc;
        c.sh(e.wrapping_add(INIT_ENTRY_C), cv);
        let more = ((i as i64) + 1) < 15;
        c.sh(e.wrapping_add(INIT_ENTRY_D), dv);
        last_mask = mask;
        if more && event_due(c) {
            deliver_event_here(c, INIT_OUTER_LOOP_HEAD);
        }
    }
    Ok(last_mask)
}

// --- BEBAGTInt_Reset (0x14fad0). ---------------------------------------------------------------

/// `void BEBAGTInt_Reset(void)` (0x14fad0): copy the 3 × 10 staged records
/// (`0x004a_788e`, profile stride `0x9b50`, record stride `0xf88`) into the live slot
/// table (`0x0053_0ec0`, profile stride `0x13ec`, record stride `0x1fe`). Leaves `v0 = 0`
/// as the old trailing compare does.
pub fn beb_bagt_int_reset(c: &mut Cpu) {
    for i in 0..3u32 {
        for j in 0..10u32 {
            let src = STAGED_TRICKS
                .wrapping_add(i.wrapping_mul(STAGED_PROFILE_STRIDE))
                .wrapping_add(j.wrapping_mul(STAGED_RECORD_STRIDE));
            let dst = LIVE_TRICKS
                .wrapping_add(i.wrapping_mul(LIVE_PROFILE_STRIDE))
                .wrapping_add(j.wrapping_mul(LIVE_RECORD_STRIDE));
            copy_record(
                c,
                src,
                dst,
                RESET_ALIGNED_LOOP_HEAD,
                RESET_UNALIGNED_LOOP_HEAD,
            );
            if j + 1 < 10 && event_due(c) {
                deliver_event_here(c, RESET_RECORD_LOOP_HEAD);
            }
        }
        if i + 1 < 3 && event_due(c) {
            deliver_event_here(c, RESET_OUTER_LOOP_HEAD);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_sx32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_zext32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_bagt_int_get_instance(c: &mut Cpu) {
    adapt(c, e_be_bagt_int_get_instance)
}

fn e_be_bagt_int_get_instance(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_bagt_int_get_instance(c)?))
}

fn a_bebagt_int_set_uber_trick_button(c: &mut Cpu) {
    adapt(c, e_bebagt_int_set_uber_trick_button)
}

fn e_bebagt_int_set_uber_trick_button(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bebagt_int_set_uber_trick_button(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_bagt_int_clear_uber_trick_bit(c: &mut Cpu) {
    adapt(c, e_be_bagt_int_clear_uber_trick_bit)
}

fn e_be_bagt_int_clear_uber_trick_bit(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_bagt_int_clear_uber_trick_bit(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_bagt_int_get_trick_table_entry(c: &mut Cpu) {
    adapt(c, e_be_bagt_int_get_trick_table_entry)
}

fn e_be_bagt_int_get_trick_table_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_bagt_int_get_trick_table_entry(
        c,
        a.w(2),
        a.w(3),
    )))
}

fn a_bebagt_int_test_uber_trick_bit_a(c: &mut Cpu) {
    adapt(c, e_bebagt_int_test_uber_trick_bit_a)
}

fn e_bebagt_int_test_uber_trick_bit_a(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bebagt_int_test_uber_trick_bit_a(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_bebagt_int_test_uber_trick_bit_b(c: &mut Cpu) {
    adapt(c, e_bebagt_int_test_uber_trick_bit_b)
}

fn e_bebagt_int_test_uber_trick_bit_b(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bebagt_int_test_uber_trick_bit_b(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_bebagtint_get_trick_field0(c: &mut Cpu) {
    adapt(c, e_bebagtint_get_trick_field0)
}

fn e_bebagtint_get_trick_field0(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bebagtint_get_trick_field0(c, a.w(2)) as u64))
}

fn a_bebagtint_get_trick_field2(c: &mut Cpu) {
    adapt(c, e_bebagtint_get_trick_field2)
}

fn e_bebagtint_get_trick_field2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bebagtint_get_trick_field2(c, a.w(2)) as u64))
}

fn a_bebagtint_get_trick_field4(c: &mut Cpu) {
    adapt(c, e_bebagtint_get_trick_field4)
}

fn e_bebagtint_get_trick_field4(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bebagtint_get_trick_field4(c, a.w(2)) as u64))
}

fn a_bebagtint_get_trick_field6(c: &mut Cpu) {
    adapt(c, e_bebagtint_get_trick_field6)
}

fn e_bebagtint_get_trick_field6(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bebagtint_get_trick_field6(c, a.w(2)) as u64))
}

fn a_bebagtint_get_trick_field8(c: &mut Cpu) {
    adapt(c, e_bebagtint_get_trick_field8)
}

fn e_bebagtint_get_trick_field8(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bebagtint_get_trick_field8(c, a.w(2)) as u64))
}

fn a_bebagtint_get_trick_fielda(c: &mut Cpu) {
    adapt(c, e_bebagtint_get_trick_fielda)
}

fn e_bebagtint_get_trick_fielda(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bebagtint_get_trick_fielda(c, a.w(2)) as u64))
}

fn a_be_bagt_int_destroy_instance(c: &mut Cpu) {
    adapt(c, e_be_bagt_int_destroy_instance)
}

fn e_be_bagt_int_destroy_instance(c: &mut Cpu, _: &Args) -> Done {
    be_bagt_int_destroy_instance(c)?;
    Ok(Out::VOID)
}

fn a_bebagt_int_get_uber_trick_slot_value(c: &mut Cpu) {
    adapt(c, e_bebagt_int_get_uber_trick_slot_value)
}

fn e_bebagt_int_get_uber_trick_slot_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bebagt_int_get_uber_trick_slot_value(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_bebagt_int_get_trick_anim(c: &mut Cpu) {
    adapt(c, e_bebagt_int_get_trick_anim)
}

fn e_bebagt_int_get_trick_anim(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(
        bebagt_int_get_trick_anim(c, a.d(0), a.d(1), a.d(2), a.d(3))? as u64,
    ))
}

fn a_beb_agt_int_get_trick_points(c: &mut Cpu) {
    adapt(c, e_beb_agt_int_get_trick_points)
}

fn e_beb_agt_int_get_trick_points(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(beb_agt_int_get_trick_points(c, a.w(1))))
}

fn a_beb_agt_int_get_trick_points_2(c: &mut Cpu) {
    adapt(c, e_beb_agt_int_get_trick_points_2)
}

fn e_beb_agt_int_get_trick_points_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(beb_agt_int_get_trick_points_2(c, a.w(1))))
}

fn a_bebagt_int_init_default_tricks(c: &mut Cpu) {
    adapt(c, e_bebagt_int_init_default_tricks)
}

fn e_bebagt_int_init_default_tricks(c: &mut Cpu, a: &Args) -> Done {
    let mode = a.d(0);
    let entries = a.d(1);
    Ok(Out::raw(bebagt_int_init_default_tricks(c, mode, entries)?))
}

fn a_beb_bagt_int_reset(c: &mut Cpu) {
    beb_bagt_int_reset(c);
    c.g[V0][0] = 0;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// BEBAGTInt_GetTrickAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bebagt_int_get_trick_anim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00150198;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bebagt_int_get_trick_anim)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bebagt_int_get_trick_anim(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_zext32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBAGTInt_GetUberTrickSlotValue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bebagt_int_get_uber_trick_slot_value(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014fea8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bebagt_int_get_uber_trick_slot_value)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bebagt_int_get_uber_trick_slot_value(
            c,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_sx32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBAGTInt_GetTrickTableEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_bagt_int_get_trick_table_entry(
    c: &mut Cpu,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014ff90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_bagt_int_get_trick_table_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, 0, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, x2 as u64, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = be_bagt_int_get_trick_table_entry(c, x2, x3);
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBAGTInt_TestUberTrickBitA called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bebagt_int_test_uber_trick_bit_a(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014ffb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bebagt_int_test_uber_trick_bit_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bebagt_int_test_uber_trick_bit_a(
            c,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_sx32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBAGTInt_TestUberTrickBitB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bebagt_int_test_uber_trick_bit_b(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00150048;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bebagt_int_test_uber_trick_bit_b)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bebagt_int_test_uber_trick_bit_b(
            c,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_sx32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBAGTInt_GetTrickField0 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bebagtint_get_trick_field0(
    c: &mut Cpu,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001500d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bebagtint_get_trick_field0)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, 0, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = bebagtint_get_trick_field0(c, x2);
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBAGTInt_GetTrickField6 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bebagtint_get_trick_field6(
    c: &mut Cpu,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00150138;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bebagtint_get_trick_field6)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, 0, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = bebagtint_get_trick_field6(c, x2);
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBAGTInt_GetTrickPoints called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_beb_agt_int_get_trick_points(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00150528;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_beb_agt_int_get_trick_points)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = beb_agt_int_get_trick_points(c, x1);
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBAGTInt_GetTrickPoints2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_beb_agt_int_get_trick_points_2(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00150540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_beb_agt_int_get_trick_points_2)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = beb_agt_int_get_trick_points_2(c, x1);
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_f900,
        a_be_bagt_int_get_instance,
        "BEBAGTInt_GetInstance",
    ),
    (
        0x0014_fd80,
        a_bebagt_int_set_uber_trick_button,
        "BEBAGTInt_SetUberTrickButton",
    ),
    (
        0x0014_fe08,
        a_be_bagt_int_clear_uber_trick_bit,
        "BEBAGTInt_ClearUberTrickBit",
    ),
    (
        0x0014_ff90,
        a_be_bagt_int_get_trick_table_entry,
        "BEBAGTInt_GetTrickTableEntry",
    ),
    (
        0x0014_ffb8,
        a_bebagt_int_test_uber_trick_bit_a,
        "BEBAGTInt_TestUberTrickBitA",
    ),
    (
        0x0015_0048,
        a_bebagt_int_test_uber_trick_bit_b,
        "BEBAGTInt_TestUberTrickBitB",
    ),
    (
        0x0015_00d8,
        a_bebagtint_get_trick_field0,
        "BEBAGTInt_GetTrickField0",
    ),
    (
        0x0015_00f8,
        a_bebagtint_get_trick_field2,
        "BEBAGTInt_GetTrickField2",
    ),
    (
        0x0015_0118,
        a_bebagtint_get_trick_field4,
        "BEBAGTInt_GetTrickField4",
    ),
    (
        0x0015_0138,
        a_bebagtint_get_trick_field6,
        "BEBAGTInt_GetTrickField6",
    ),
    (
        0x0015_0158,
        a_bebagtint_get_trick_field8,
        "BEBAGTInt_GetTrickField8",
    ),
    (
        0x0015_0178,
        a_bebagtint_get_trick_fielda,
        "BEBAGTInt_GetTrickFieldA",
    ),
    (
        0x0015_c6e8,
        a_be_bagt_int_destroy_instance,
        "BEBAGTInt_DestroyInstance",
    ),
    (
        0x0014_fea8,
        a_bebagt_int_get_uber_trick_slot_value,
        "BEBAGTInt_GetUberTrickSlotValue",
    ),
    (
        0x0015_0198,
        a_bebagt_int_get_trick_anim,
        "BEBAGTInt_GetTrickAnim",
    ),
    (
        0x0015_0528,
        a_beb_agt_int_get_trick_points,
        "BEBAGTInt_GetTrickPoints",
    ),
    (
        0x0015_0540,
        a_beb_agt_int_get_trick_points_2,
        "BEBAGTInt_GetTrickPoints2",
    ),
    (
        0x0015_0558,
        a_bebagt_int_init_default_tricks,
        "BEBAGTInt_InitDefaultTricks",
    ),
    (0x0014_fad0, a_beb_bagt_int_reset, "BEBAGTInt_Reset"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintbagt`).
    const GATE: u32 = DATA + 0x3060;
    const MAGIC: u32 = 0x5e23_0007;

    /// Private fixture range: DATA + 0x88_0000 .. DATA + 0x8c_0000.
    const FIX: u32 = DATA + 0x88_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_PROFILE: u32 = CFG + 0x00;
    const CFG_CHARACTER: u32 = CFG + 0x08;
    const CFG_ALT: u32 = CFG + 0x10;
    const CFG_SLOT: u32 = CFG + 0x18;
    const CFG_ALLOC: u32 = CFG + 0x20;
    const ALLOC_MEM: u32 = FIX + 0x2000;
    const ANIMS: u32 = FIX + 0x1000;
    const ENTRIES: u32 = FIX + 0x4000;

    const ENTRY_GET_INSTANCE: u32 = 0x0014_f900;
    const ENTRY_SET_BUTTON: u32 = 0x0014_fd80;
    const ENTRY_CLEAR_BIT: u32 = 0x0014_fe08;
    const ENTRY_TRICK_TABLE_ENTRY: u32 = 0x0014_ff90;
    const ENTRY_TEST_BIT_A: u32 = 0x0014_ffb8;
    const ENTRY_TEST_BIT_B: u32 = 0x0015_0048;
    const ENTRY_FIELD0: u32 = 0x0015_00d8;
    const ENTRY_FIELD2: u32 = 0x0015_00f8;
    const ENTRY_FIELD4: u32 = 0x0015_0118;
    const ENTRY_FIELD6: u32 = 0x0015_0138;
    const ENTRY_FIELD8: u32 = 0x0015_0158;
    const ENTRY_FIELDA: u32 = 0x0015_0178;
    const ENTRY_DESTROY: u32 = 0x0015_c6e8;
    const ENTRY_SLOT_VALUE: u32 = 0x0014_fea8;
    const ENTRY_TRICK_ANIM: u32 = 0x0015_0198;
    const ENTRY_POINTS: u32 = 0x0015_0528;
    const ENTRY_POINTS2: u32 = 0x0015_0540;
    const ENTRY_INIT_TRICKS: u32 = 0x0015_0558;
    const ENTRY_RESET: u32 = 0x0014_fad0;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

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
            _ => (r.next_u32() as u64) << 32,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_cmem_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_cmem_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        c.g[V0][0] = fakes::mix(a0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_PROFILE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_CHARACTER);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alt_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_ALT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_slot_value(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_SLOT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_fill(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let at = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let size = c.g[A2][0] as u32;
        for i in 0..size {
            c.bus.write8(at.wrapping_add(i), val);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7d70, fake_cmem_alloc);
            hook(0x0031_7e50, fake_cmem_delete);
            hook(0x0014_a0e0, fake_get_profile);
            hook(0x0014_a080, fake_get_character);
            hook(0x0014_a0b0, fake_alt_character);
            hook(0x0014_fea8, fake_slot_value);
            hook(0x003e_6448, fake_mem_fill);
        });
        put32(c, GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        r
    }

    fn prepare_with_fakes(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = prepare(c, seed, entry);
        arm(c);
        r
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn seed_live_slots(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, TRICK_SLOTS, 0x1000);
    }

    // --- BEBAGTInt_GetInstance. -----------------------------------------------------------------
    // Branches: singleton pointer zero (allocate: CMEM_ALLOC call with a0=0x10,
    // a1=str_BEBAGTInt, a2=a3=0; vtable pointer store; vtable slot 2 call with signed delta
    // applied to the allocated pointer; active byte cleared; final singleton reloaded) and
    // nonzero (no calls, no writes; includes sign-extended negative low words). Signed slot
    // deltas 0, +4, -4, 0x7ffc and -0x8000.

    pair!(new_get_instance, a_be_bagt_int_get_instance);

    #[test]
    fn be_bagt_int_get_instance_boundary() {
        fakes::boundary(new_get_instance, 24, &|c, seed| {
            let mut r = prepare_with_fakes(c, seed, ENTRY_GET_INSTANCE);
            let slot = GAME_GP.wrapping_sub(GP_BAGT_INSTANCE);
            if seed % 2 == 1 {
                let existing = match seed % 8 {
                    1 => DATA + 0x88_1000,
                    3 => 0x8000_1234,
                    5 => u32::MAX,
                    _ => r.next_u32() | 1,
                };
                put32(c, slot, existing);
            } else {
                put32(c, slot, 0);
                put64(c, CFG_ALLOC, ALLOC_MEM as u64);
                fill(c, &mut r, ALLOC_MEM, 0x40 / 4);
                let deltas: [i16; 6] = [0, 4, -4, 0x7ffc, i16::MIN, 12];
                let delta = deltas[(seed / 2) as usize % deltas.len()];
                put16(c, BAGT_VTABLE + BAGT_VTABLE_SLOT2, delta as u16);
                put32(
                    c,
                    BAGT_VTABLE + BAGT_VTABLE_SLOT2 + 4,
                    if seed % 4 == 0 {
                        fakes::FAKE
                    } else {
                        fakes::FAKE + 0x10
                    },
                );
            }
        });
    }

    // --- BEBAGTInt_SetUberTrickButton. ----------------------------------------------------------
    // Branches: both rider-lookup calls with all four incoming whole 64-bit lanes forwarded;
    // profile 0..2 / character 0..15 from the fake lookups; trick 0..19; value low byte
    // written at slot +1; returns 1. High words carried in every incoming argument.

    pair!(new_set_button, a_bebagt_int_set_uber_trick_button);

    #[test]
    fn bebagt_int_set_uber_trick_button_boundary() {
        fakes::boundary(new_set_button, 40, &|c, seed| {
            let mut r = prepare_with_fakes(c, seed, ENTRY_SET_BUTTON);
            seed_live_slots(c, &mut r);
            let profile = (seed % 3) as u64 | high_bits(&mut r, seed);
            let character = (seed % 10) as u64 | high_bits(&mut r, seed / 2);
            put64(c, CFG_PROFILE, profile);
            put64(c, CFG_CHARACTER, character);
            let trick = (seed % 20) as u64 | high_bits(&mut r, seed + 1);
            let value = ((seed * 7) % 256) as u64 | (high_bits(&mut r, seed + 2) & !0xff);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = (seed % 4) as u64 | high_bits(&mut r, seed + 3);
            c.g[A2][0] = trick;
            c.g[A3][0] = value;
        });
    }

    // --- BEBAGTInt_ClearUberTrickBit. -----------------------------------------------------------
    // Branches: both lookups with forwarded lanes; clear bit at flags +2; bits 0, 1, 7, 15,
    // 16, 31 and values with high-word garbage (shift uses low 5 bits); clearing the only
    // set bit, clearing an already-clear bit and leaving other bits intact; returns 1.

    pair!(new_clear_bit, a_be_bagt_int_clear_uber_trick_bit);

    #[test]
    fn be_bagt_int_clear_uber_trick_bit_boundary() {
        fakes::boundary(new_clear_bit, 40, &|c, seed| {
            let mut r = prepare_with_fakes(c, seed, ENTRY_CLEAR_BIT);
            seed_live_slots(c, &mut r);
            let profile = (seed % 3) as u64 | high_bits(&mut r, seed);
            let character = (seed % 10) as u64 | high_bits(&mut r, seed / 2);
            put64(c, CFG_PROFILE, profile);
            put64(c, CFG_CHARACTER, character);
            let bits = [0u64, 1, 7, 15, 16, 31, 32, 33];
            let bit =
                bits[(seed / 3) as usize % bits.len()] | (high_bits(&mut r, seed + 1) & !0x1f);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = (seed % 8) as u64 | high_bits(&mut r, seed + 2);
            c.g[A2][0] = (seed % 20) as u64 | high_bits(&mut r, seed + 3);
            c.g[A3][0] = bit;
        });
    }

    // --- BEBAGTInt_GetTrickTableEntry. ----------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skipped ranges).
    // Branches: none. Exercises entries 0..15, the u16 count stored into *count, the `lw`
    // sign-extended return, and output pointers aliasing the entry's value (+0x10) or
    // count (+0xc) word to check that both fields are read before the store.

    pair!(new_table_entry, a_be_bagt_int_get_trick_table_entry);

    #[test]
    fn be_bagt_int_get_trick_table_entry_boundary() {
        fakes::boundary_mapped(
            new_table_entry,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_TRICK_TABLE_ENTRY);
                fill(c, &mut r, TRICK_TABLE, (16 * TRICK_ENTRY_STRIDE) / 4);
                let index = seed % 16;
                let entry = TRICK_TABLE + index * TRICK_ENTRY_STRIDE;
                put16(c, entry + TRICK_COUNT, (r.next_u32() & 0xffff) as u16);
                put32(c, entry + TRICK_VALUE, r.next_u32());
                let out = match seed % 5 {
                    0 => entry + TRICK_VALUE,
                    1 => entry + TRICK_COUNT,
                    _ => FIX + 0x100 + 4 * (seed % 24),
                };
                put32(c, FIX + 0x100 + 4 * (seed % 24), 0xdead_beef);
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | index as u64;
                c.g[A3][0] = out as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBAGTInt_TestUberTrickBitA / TestUberTrickBitB. ---------------------------------------
    // Branches: both lookups with forwarded lanes; flags words seeded at +2 (A) and +4 (B);
    // bit 0..31 including 16..31 and values with high-word garbage; both 0 and 1 results
    // for set and clear bits; signed shift of a positive u16.

    pair!(new_test_bit_a, a_bebagt_int_test_uber_trick_bit_a);

    pair!(new_test_bit_b, a_bebagt_int_test_uber_trick_bit_b);

    fn seed_bit_fixture(c: &mut Cpu, seed: u32, r: &mut Rng) {
        let profile = (seed % 3) as u64 | high_bits(r, seed);
        let character = (seed % 10) as u64 | high_bits(r, seed / 2);
        put64(c, CFG_PROFILE, profile);
        put64(c, CFG_CHARACTER, character);
        let trick = (seed % 20) as u64 | high_bits(r, seed + 1);
        let base = slot_address(profile as u32, character as u32, trick as u32);
        let bit = [0u32, 1, 2, 7, 8, 15, 16, 17, 31][(seed / 3) as usize % 9];
        let flags = match seed % 3 {
            0 => 0u16,
            1 => 0xffffu16,
            _ => (1u32 << (bit & 15)) as u16,
        };
        put16(
            c,
            base + SLOT_FLAGS,
            if seed % 2 == 0 { flags } else { flags ^ 0xffff },
        );
        put16(c, base + SLOT_FLAGS2, flags);
        c.g[A0][0] = full64(r);
        c.g[A1][0] = (seed % 8) as u64 | high_bits(r, seed + 2);
        c.g[A2][0] = trick;
        c.g[A3][0] = (bit as u64) | (high_bits(r, seed + 3) & !0x1f);
    }

    #[test]
    fn bebagt_int_test_uber_trick_bit_a_boundary() {
        fakes::boundary(new_test_bit_a, 72, &|c, seed| {
            let mut r = prepare_with_fakes(c, seed, ENTRY_TEST_BIT_A);
            seed_bit_fixture(c, seed, &mut r);
        });
    }

    #[test]
    fn bebagt_int_test_uber_trick_bit_b_boundary() {
        fakes::boundary(new_test_bit_b, 72, &|c, seed| {
            let mut r = prepare_with_fakes(c, seed, ENTRY_TEST_BIT_B);
            seed_bit_fixture(c, seed, &mut r);
        });
    }

    // --- BEBAGTInt_GetTrickField0/2/4/6/8/A. ----------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skipped ranges).
    // Branches: none. Entries -8..39, both low (sign-extended negative) and positive
    // indices, and random halfwords including bit 15 (the return is `lhu` zero-extended).

    macro_rules! field_test {
        ($test:ident, $new:ident, $adm:ident, $entry:expr) => {
            pair!($new, $adm);

            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $new,
                    48,
                    &|c, seed| {
                        let mut r = prepare(c, seed, $entry);
                        fill(c, &mut r, TRICK_TABLE - 0x100, 0x120);
                        let idx = (seed as i32 % 48) - 8;
                        c.g[A2][0] = sx(idx as u32);
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    field_test!(
        bebagtint_get_trick_field0_boundary,
        new_field0,
        a_bebagtint_get_trick_field0,
        ENTRY_FIELD0
    );
    field_test!(
        bebagtint_get_trick_field2_boundary,
        new_field2,
        a_bebagtint_get_trick_field2,
        ENTRY_FIELD2
    );
    field_test!(
        bebagtint_get_trick_field4_boundary,
        new_field4,
        a_bebagtint_get_trick_field4,
        ENTRY_FIELD4
    );
    field_test!(
        bebagtint_get_trick_field6_boundary,
        new_field6,
        a_bebagtint_get_trick_field6,
        ENTRY_FIELD6
    );
    field_test!(
        bebagtint_get_trick_field8_boundary,
        new_field8,
        a_bebagtint_get_trick_field8,
        ENTRY_FIELD8
    );
    field_test!(
        bebagtint_get_trick_fielda_boundary,
        new_fielda,
        a_bebagtint_get_trick_fielda,
        ENTRY_FIELDA
    );

    // --- BEBAGTInt_DestroyInstance. -------------------------------------------------------------
    // Branches: none; the singleton word is 0, a fixture pointer, a sign-extended negative
    // low word, -1 and random, forwarded whole to CMEM_DELETE; the delete's whole v0 is the
    // function's v0; the singleton pointer is cleared after the call.

    pair!(new_destroy_instance, a_be_bagt_int_destroy_instance);

    #[test]
    fn be_bagt_int_destroy_instance_boundary() {
        fakes::boundary(new_destroy_instance, 40, &|c, seed| {
            let mut r = prepare_with_fakes(c, seed, ENTRY_DESTROY);
            let slot = GAME_GP.wrapping_sub(GP_BAGT_INSTANCE);
            let word = match seed % 5 {
                0 => 0,
                1 => FIX + 0x1234,
                2 => 0x8000_1234,
                3 => u32::MAX,
                _ => r.next_u32(),
            };
            put32(c, slot, word);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- BEBAGTInt_GetUberTrickSlotValue. -------------------------------------------------------
    // Branches: trick-table +0xc zero (return -1, no calls) and nonzero; second == 0 (byte
    // +0) and second != 0 as a whole 64-bit word including high-word-only values (byte +1);
    // lookup lanes forwarded whole; first and second bytes random; returns `lbu` zero-extended.

    pair!(new_slot_value, a_bebagt_int_get_uber_trick_slot_value);

    #[test]
    fn bebagt_int_get_uber_trick_slot_value_boundary() {
        fakes::boundary(new_slot_value, 100, &|c, seed| {
            let mut r = prepare_with_fakes(c, seed, ENTRY_SLOT_VALUE);
            let profile = (seed % 3) as u64 | high_bits(&mut r, seed);
            let character = (seed % 10) as u64 | high_bits(&mut r, seed / 2);
            put64(c, CFG_PROFILE, profile);
            put64(c, CFG_CHARACTER, character);
            let trick = (r.next_u32() % 24) as u64;
            let enabled = if seed % 5 == 0 {
                0
            } else {
                1 + r.next_u32() % 0xffff
            };
            put16(
                c,
                TRICK_TABLE + (trick as u32) * TRICK_ENTRY_STRIDE + TRICK_COUNT,
                enabled as u16,
            );
            let base = slot_address(profile as u32, character as u32, trick as u32);
            c.bus.write8(base, r.next_u32() as u8);
            c.bus.write8(base.wrapping_add(1), r.next_u32() as u8);
            let second = match seed % 4 {
                0 => 0u64,
                1 => 1u64 << 32,
                2 => 0xffff_ffff_0000_0000,
                _ => full64(&mut r),
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = (seed % 4) as u64 | high_bits(&mut r, seed + 1);
            c.g[A2][0] = trick;
            c.g[A3][0] = second;
        });
    }

    // --- BEBAGTInt_GetTrickAnim. ----------------------------------------------------------------
    // Branches: all alternate characters 0, 0x14, 0x18, 0x19, 0x1c, other, -1 and a high-word
    // variant of 0x14; each special character with the matching trick (fixed answer, no slot
    // call) and mismatching trick (generic); ch == 0; slot lookup negative as whole signed
    // 64-bit (-1, 0x8000_0000_0000_0000) and nonnegative with high-word-only garbage and low
    // slots 0..3; anims halfword with bit 15 set (zero-extended return); this/rider/trick/
    // second and slot forwarded whole.

    pair!(new_trick_anim, a_bebagt_int_get_trick_anim);

    #[test]
    fn bebagt_int_get_trick_anim_boundary() {
        const CHS: [u64; 8] = [
            0,
            0x14,
            0x18,
            0x19,
            0x1c,
            5,
            u64::MAX,
            0x0000_0001_0000_0014,
        ];
        const TRICKS: [u64; 4] = [4, 9, 3, 0x0000_0001_0000_0004];
        const SLOTS: [u64; 6] = [0, 1, 2, 3, u64::MAX, 0x0000_0001_0000_0001];
        fakes::boundary(new_trick_anim, 192, &|c, seed| {
            let mut r = prepare_with_fakes(c, seed, ENTRY_TRICK_ANIM);
            let ch = CHS[(seed % 8) as usize];
            let trick = TRICKS[((seed / 8) % 4) as usize];
            let slot = match seed % 7 {
                0 => SLOTS[4],
                1 => 0x8000_0000_0000_0000,
                _ => SLOTS[((seed / 32) % 6) as usize],
            };
            put64(c, CFG_ALT, ch);
            put64(c, CFG_SLOT, slot);
            fill(c, &mut r, TRICK_TABLE, (16 * TRICK_ENTRY_STRIDE) / 4);
            for i in 0..16u32 {
                put32(
                    c,
                    TRICK_TABLE + i * TRICK_ENTRY_STRIDE + TRICK_ANIMS,
                    ANIMS + i * 0x100,
                );
            }
            fill(c, &mut r, ANIMS, 0x1000 / 4);
            let second = if seed % 3 == 0 {
                0
            } else {
                high_bits(&mut r, seed + 4) | 1
            };
            c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x200) as u64;
            c.g[A1][0] = (seed % 4) as u64 | high_bits(&mut r, seed + 1);
            c.g[A2][0] = trick;
            c.g[A3][0] = second;
        });
    }

    // --- BEBAGTInt_GetTrickPoints / GetTrickPoints2. --------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skipped ranges).
    // Branches: none. Points table entries 0..63 with random words including bit 31 (the
    // `lw` return is sign-extended); trick high words ignored by the `<< 3` address.

    pair!(new_points, a_beb_agt_int_get_trick_points);

    #[test]
    fn beb_agt_int_get_trick_points_boundary() {
        fakes::boundary_mapped(
            new_points,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_POINTS);
                fill(c, &mut r, TRICK_POINTS - 0x100, 0x180);
                let trick = (seed % 0x40) as u64 | (high_bits(&mut r, seed) & !0x3f);
                c.g[A1][0] = trick;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(new_points2, a_beb_agt_int_get_trick_points_2);

    #[test]
    fn beb_agt_int_get_trick_points_2_boundary() {
        fakes::boundary_mapped(
            new_points2,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_POINTS2);
                fill(c, &mut r, TRICK_POINTS - 0x100, 0x180);
                let trick = (seed % 0x40) as u64 | (high_bits(&mut r, seed) & !0x3f);
                c.g[A1][0] = trick;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBAGTInt_InitDefaultTricks. -----------------------------------------------------------
    // Branches: modes 0..8 (each jump-table row), 9, 10, -1, high-word-only values whose low
    // word is 0..8 (whole unsigned comparison selects default), and 0xffff_ffff_0000_0009;
    // MEM_fill clearing 0x5a bytes; per-entry count zero (skip variant loop) and nonzero with
    // counts 1..8, 16, 31, 33 (inner bit loop bound and event check); mask derivation for
    // every entry and the final v0 mask from entry 14; whole entries pointer forwarded to
    // MEM_fill but low word written.

    pair!(new_init_tricks, a_bebagt_int_init_default_tricks);

    #[test]
    fn bebagt_int_init_default_tricks_boundary() {
        const COUNTS: [u16; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 16, 31, 33];
        fakes::boundary(new_init_tricks, 96, &|c, seed| {
            let mut r = prepare_with_fakes(c, seed, ENTRY_INIT_TRICKS);
            c.pc = ENTRY_INIT_TRICKS;
            let mode = match seed % 16 {
                0..=8 => (seed % 16) as u64,
                9 => 9,
                10 => 10,
                11 => u64::MAX,
                12 => 0x0000_0001_0000_0000,
                13 => 0x0000_0001_0000_0004,
                14 => 0xffff_ffff_0000_0009,
                _ => full64(&mut r),
            };
            for (i, target) in INIT_JUMP_TARGETS.iter().enumerate() {
                put32(c, INIT_JUMP_TABLE + 4 * i as u32, *target);
            }
            for i in 0..16u32 {
                put16(
                    c,
                    TRICK_TABLE + i * TRICK_ENTRY_STRIDE + TRICK_COUNT,
                    COUNTS[(i as usize + seed as usize) % COUNTS.len()],
                );
            }
            fill(c, &mut r, ENTRIES, 0x100 / 4);
            let entries = match seed % 4 {
                0 => 0xdead_beef_0000_0000u64 | ENTRIES as u64,
                1 => 0xffff_ffff_0000_0000u64 | ENTRIES as u64,
                _ => ENTRIES as u64,
            };
            c.g[A0][0] = mode;
            c.g[A1][0] = entries;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = 0;
        });
    }

    // --- BEBAGTInt_Reset. -----------------------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skipped ranges).
    // Branches: the 3 x 10 record walk; only the unaligned copy loop runs with the real table
    // bases (staged base 0x004a_788e is 6 mod 8), so the 8-aligned loop and event checks are
    // not reached at 60 Hz. Destination and surrounding bytes stay random; final v0 = 0.

    pair!(new_reset, a_beb_bagt_int_reset);

    #[test]
    fn beb_bagt_int_reset_boundary() {
        fakes::boundary_mapped(
            new_reset,
            4,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RESET);
                fill(c, &mut r, STAGED_TRICKS & !3, 0x7800);
                fill(c, &mut r, LIVE_TRICKS, 0x1000);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
