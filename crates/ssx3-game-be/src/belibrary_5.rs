//! `belibrary_5` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-belibrary-5`): the available-bolt copier, the bolt category name dispatcher, the
//! rider equipped texture-name wrappers, the equipped file-name collector, the recursive child
//! collector, the save-image serializer and the equipped texture-name collector.
//!
//! The bolt database (`0x4a6750`), the profile/character records (`0x4a6ca8`, stride `0x9b50`;
//! character stride `0xf88`; key table at `+0x288`, flag entries at `+0x290` with flags at `+2`),
//! the `0x38`-byte bolt entries (variant byte `+1`, key `+4`, name `+0x28`, texture/name word
//! `+0x2c`, flags `+0x34`), the BE tables (`0x5305b0` race DB, `0x535b20` player DB, `0x5308b8`
//! rules), the second/third profile blocks (`0x4b07f8`, `0x4ba348`), the category jump table
//! (`0x45a5c0`) and the save output buffer stay in guest RAM at their real addresses and layouts,
//! reached through the named offsets below.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`), including same-unit calls so the call logs
//! match the old bodies. `Bolts_CollectChildren` is a recursive tree walk in the old body; the
//! typed body keeps explicit Rust frames on a heap `Vec` (no host-stack recursion) and makes only
//! the external `Bolts_FindFirstChild` calls, preserving preorder and re-reading each sibling after
//! a child subtree returns. The save serializer keeps the old `ldl`/`ldr`/`sdl`/`sdr` pair
//! semantics (and the 32-bit `lwl`/`lwr`/`swl`/`swr` pairs for the 12-byte header tail), grouping
//! reads and stores as the generated code does. Floats: none. Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers, `mult` LO/HI leftovers, stale argument lanes
//! for callees that ignore them, and event back-edge delivery timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due). The adapters reproduce the
//! return values the old bodies leave in `v0` (`BELibrary_SerializeSave` leaves `0x5308b8`; the
//! wrappers return their last callee's whole `v0`). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::profile_bolts::bolt_slot;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BEBOLTINT_GET_RIDER_PROFILE: u32 = 0x0014_ac50;
const BEBOLTINT_GET_RIDER_CHARACTER: u32 = 0x0014_ac30;
const BEBOLTINT_COLLECT_TEXTURES: u32 = 0x0014_b7a8;
const BEBOLTINT_GET_BOLT_TEXTURE_NAME: u32 = 0x0014_b988;
const BOLTS_GET_DB: u32 = 0x0014_bdb8;
const BE_GET_CHAR_PROFILE_DATA: u32 = 0x0014_ad28;
const BOLTS_GET_CHAR_BOLT_COUNT: u32 = 0x0014_d988;
const BOLTS_GET_CHAR_BOLTS: u32 = 0x0014_d998;
const BOLTS_FIND_FIRST_CHILD: u32 = 0x0014_d558;
const STRCMP: u32 = 0x0041_65a8;
const STRCPY: u32 = 0x0041_66f4;

// --- Guest data, constants and field offsets. -------------------------------------------------

const BOLT_DB_BASE: u32 = 0x004a_6750;
const BOLT_RECORD_STRIDE: u32 = 0x38;
const BOLT_VARIANT: u32 = 0x01;
const BOLT_SLOT: u32 = 0x04;
const BOLT_CHILD_KEY: u32 = 0x04;
const BOLT_NAME_28: u32 = 0x28;
const BOLT_NAME_2C: u32 = 0x2c;
const BOLT_FLAGS_34: u32 = 0x34;
const BOLT_FLAG_CHILDREN: u32 = 0x20;

const PROFILE_LIB: u32 = 0x004a_6ca8;
const SECOND_PROFILE_LIB: u32 = 0x004b_07f8;
const THIRD_PROFILE_BLOCK: u32 = 0x004b_a348;
const PROFILE_KEY_TABLE: u32 = 0x288;
const PROFILE_ENTRIES: u32 = 0x290;
const PROFILE_ENTRY_FLAGS: u32 = 0x02;
const PROFILE_FLAG_OWNED: u32 = 0x10;
const CHARACTER_STRIDE: u32 = 0xf88;

/// The bolt DB group table (`Bolts`): entries pointer, per-group counts/first, lookup tables.
const DB_ENTRIES: u32 = 0x04;
const GROUP_COUNT: u32 = 0x2c;
const GROUP_FIRST: u32 = 0xa4;
const LOOKUP_COUNTS: u32 = 0x11c;
#[cfg(test)]
const LOOKUP_INDEX: u32 = 0x194;

/// The 0x4c-byte race DB, 0xa8-byte player DB, 0x20-byte rules block and profile blocks.
const RACE_DB: u32 = 0x0053_05b0;
const PLAYER_DB: u32 = 0x0053_5b20;
#[cfg(test)]
const PLAYER_DB_SIZE: u32 = 0xa8;
const PLAYER_CHAR0: u32 = 0x11;
const PLAYER_CHAR1: u32 = 0x2d;
const RULES_BLOCK: u32 = 0x0053_08b8;
#[cfg(test)]
const RULES_SIZE: u32 = 0x20;

/// `BEBoltInt_DispatchCategory`: the 10-word category jump table and the base of the name strings.
const CATEGORY_TABLE: u32 = 0x0045_a5c0;
const CATEGORY_BASE: u32 = 0x0046_0000;
const CATEGORY_ENTRY: u32 = 0x0014_b700;
const CATEGORY_END: u32 = 0x0014_b7a4;

/// Loop back-edge heads for the event checks.
const AVAILABLE_LOOP_HEAD: u32 = 0x0014_b3c8;
const FILE_NAMES_STRCMP_HEAD: u32 = 0x0014_bcf8;
const FILE_NAMES_LOOP_HEAD: u32 = 0x0014_bca0;
const CHILDREN_LINEAR_HEAD: u32 = 0x0014_d6a8;
const CHILDREN_LOOKUP_HEAD: u32 = 0x0014_d758;
const TEXTURE_NAMES_STRCMP_HEAD: u32 = 0x0014_b8b0;
const TEXTURE_NAMES_LOOP_HEAD: u32 = 0x0014_b830;

const SAVE_RACE_DB_UNALIGNED_HEAD: u32 = 0x0014_a1bc;
const SAVE_RACE_DB_ALIGNED_HEAD: u32 = 0x0014_a228;
const SAVE_PLAYER_DB_UNALIGNED_HEAD: u32 = 0x0014_a294;
const SAVE_PLAYER_DB_ALIGNED_HEAD: u32 = 0x0014_a2f0;
const SAVE_PROFILE0_UNALIGNED_HEAD: u32 = 0x0014_a35c;
const SAVE_PROFILE0_ALIGNED_HEAD: u32 = 0x0014_a3b8;
const SAVE_PROFILE1_UNALIGNED_HEAD: u32 = 0x0014_a430;
const SAVE_PROFILE1_ALIGNED_HEAD: u32 = 0x0014_a48c;
const SAVE_THIRD_UNALIGNED_HEAD: u32 = 0x0014_a4e4;
const SAVE_THIRD_ALIGNED_HEAD: u32 = 0x0014_a540;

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

/// The 8 bytes at unaligned `a` (the old `ldl a+7; ldr a` pair).
#[inline]
fn load64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let hi = c.bus.read64(a.wrapping_add(7) & !7);
    let lo = c.bus.read64(a & !7);
    let s = a & 7;
    if s == 0 {
        lo
    } else {
        (lo >> (s * 8)) | (hi << ((8 - s) * 8))
    }
}

/// Store the 8 bytes at unaligned `a` (the old `sdl a+7; sdr a` pair), preserving the bytes
/// outside the range in both touched aligned words.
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

/// The 4 bytes at unaligned `a` (the old `lwl a+3; lwr a` pair).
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

/// Store the 4 bytes at unaligned `a` (the old `swl a+3; swr a` pair), preserving the bytes
/// outside the range in both touched aligned words.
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

/// Copy one 0x38-byte bolt record with the generated unaligned doubleword sequence.
fn copy_bolt_record(c: &mut Cpu, src: u32, dst: u32) {
    let f0 = load64_unaligned(c, src);
    let f1 = load64_unaligned(c, src.wrapping_add(0x08));
    let f2 = load64_unaligned(c, src.wrapping_add(0x10));
    let f3 = load64_unaligned(c, src.wrapping_add(0x18));
    store64_unaligned(c, dst, f0);
    store64_unaligned(c, dst.wrapping_add(0x08), f1);
    store64_unaligned(c, dst.wrapping_add(0x10), f2);
    store64_unaligned(c, dst.wrapping_add(0x18), f3);
    let s0 = load64_unaligned(c, src.wrapping_add(0x20));
    let s1 = load64_unaligned(c, src.wrapping_add(0x28));
    let s2 = load64_unaligned(c, src.wrapping_add(0x30));
    store64_unaligned(c, dst.wrapping_add(0x20), s0);
    store64_unaligned(c, dst.wrapping_add(0x28), s1);
    store64_unaligned(c, dst.wrapping_add(0x30), s2);
}

/// The inlined `getEntry(prof, def->slot)->flags`: the key table at `prof+0x288` (the "Profile
/// Bolts Map", read through `ssx3_game_base::profile_bolts`) indexes the flag entries at
/// `prof+0x290`, whose flags are the halfword at `+2`. A negative key index reads the halfword
/// at guest address `2`, as the old body does.
fn collect_entry_flags(c: &mut Cpu, def: u32, prof: u32) -> u32 {
    let slot = c.lh(def.wrapping_add(BOLT_SLOT));
    let keytab = c.lw(prof.wrapping_add(PROFILE_KEY_TABLE)) as u32;
    let idx = bolt_slot(c, keytab, slot as u32);
    let entry_at = if idx < 0 {
        0
    } else {
        (idx as u32)
            .wrapping_shl(2)
            .wrapping_add(PROFILE_ENTRIES)
            .wrapping_add(prof)
    };
    c.lhu(entry_at.wrapping_add(PROFILE_ENTRY_FLAGS)) as u32
}

/// Copy `body` bytes (a multiple of 0x20) in 0x20-byte chunks, aligned `ld`/`sd` or unaligned
/// `ldl`/`ldr`/`sdl`/`sdr` pairs, returning the end source and destination pointers.
fn copy_body(
    c: &mut Cpu,
    mut src: u32,
    mut dst: u32,
    body: u32,
    aligned: bool,
    head: u32,
) -> (u32, u32) {
    let end = src.wrapping_add(body);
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
            src = src.wrapping_add(0x20);
            dst = dst.wrapping_add(0x20);
            if src == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, head);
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
            src = src.wrapping_add(0x20);
            dst = dst.wrapping_add(0x20);
            if src == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, head);
            }
        }
    }
    (src, dst)
}

// --- BEBoltInt_GetAvailableBolts (0x14b378). --------------------------------------------------

/// `int BEBoltInt_GetAvailableBolts(int kind, tBEBoltDef* out)` (0x14b378): copy every bolt
/// record of `kind` whose variant byte (`+1`) is zero into `out` (0x38 bytes each, unaligned
/// doubleword copy sequence) and return how many were copied.
pub fn bolt_int_get_available_bolts(c: &mut Cpu, kind_full: u64, out: u32) -> R<u32> {
    let count_full = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [BOLT_DB_BASE as u64, kind_full, 0, 0, 0, 0, 0, 0],
    )?;
    let bolts_full = call_full(
        c,
        BOLTS_GET_CHAR_BOLTS,
        [BOLT_DB_BASE as u64, kind_full, 0, 0, 0, 0, 0, 0],
    )?;
    let mut source = bolts_full as u32;
    let mut dest = out;
    let mut copied: u32 = 0;
    if (count_full as i64) > 0 {
        let mut remaining = count_full;
        loop {
            let variant = c.lb(source.wrapping_add(BOLT_VARIANT));
            remaining = sx((remaining as u32).wrapping_sub(1));
            if variant == 0 {
                copy_bolt_record(c, source, dest);
                copied = copied.wrapping_add(1);
                dest = dest.wrapping_add(BOLT_RECORD_STRIDE);
            }
            let more = remaining != 0;
            source = source.wrapping_add(BOLT_RECORD_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, AVAILABLE_LOOP_HEAD);
            }
        }
    }
    Ok(copied)
}

// --- BEBoltInt_DispatchCategory (0x14b700). ---------------------------------------------------

/// `const char* BEBoltInt_DispatchCategory(int category)` (0x14b700): categories 0..9 index the
/// jump table at `0x45a5c0`; the ten known handler words return the name pointers at
/// `0x460000 - offset`. Any other category returns 0; an unknown in-table word leaves through
/// `jump_out` with the loaded handler word in `a0`.
pub fn bolt_int_dispatch_category(c: &mut Cpu, category: u64) -> R<u32> {
    if category >= 10 {
        return Ok(0);
    }
    let slot = CATEGORY_TABLE.wrapping_add((category as u32).wrapping_shl(2));
    let handler_full = c.lw(slot);
    let handler = handler_full as u32;
    let result = match handler {
        0x0014_b724 => CATEGORY_BASE - 0x5be8,
        0x0014_b730 => CATEGORY_BASE - 0x5bc0,
        0x0014_b73c => CATEGORY_BASE - 0x5b98,
        0x0014_b748 => CATEGORY_BASE - 0x5b68,
        0x0014_b754 => CATEGORY_BASE - 0x5b40,
        0x0014_b760 => CATEGORY_BASE - 0x5b18,
        0x0014_b76c => CATEGORY_BASE - 0x5ae8,
        0x0014_b778 => CATEGORY_BASE - 0x5ac0,
        0x0014_b784 => CATEGORY_BASE - 0x5a98,
        0x0014_b790 => CATEGORY_BASE - 0x5a70,
        _ => {
            c.g[A0][0] = handler_full;
            c.g[V0][0] = sx(CATEGORY_TABLE);
            c.jump_out(handler, CATEGORY_ENTRY, CATEGORY_END);
            return Err(Unwound);
        }
    };
    Ok(result)
}

// --- BEBoltInt_CollectRiderEquippedTextureNames (0x14b920). -----------------------------------

/// `int BEBoltInt_CollectRiderEquippedTextureNames(self, rider, out)` (0x14b920): look up the
/// rider's profile and character and tail into `BEBoltInt_CollectEquippedTextureNames` with all
/// four whole lanes. Returns the callee's whole `v0`.
pub fn bolt_int_collect_rider_equipped_texture_names(
    c: &mut Cpu,
    self_full: u64,
    rider_full: u64,
    out_full: u64,
) -> R<u64> {
    let profile = call_full(
        c,
        BEBOLTINT_GET_RIDER_PROFILE,
        [rider_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let character = call_full(
        c,
        BEBOLTINT_GET_RIDER_CHARACTER,
        [rider_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        BEBOLTINT_COLLECT_TEXTURES,
        [self_full, profile, character, out_full, 0, 0, 0, 0],
    )
}

// --- BEBoltInt_GetRiderBoltTextureName (0x14bba0). ---------------------------------------------

/// `int BEBoltInt_GetRiderBoltTextureName(self, rider, entry, out)` (0x14bba0): look up the
/// rider's profile and character and call `BEBoltInt_GetBoltTextureName` with the whole lanes
/// `(self, profile, character, entry)` and `out` in `t0`. Returns the callee's whole `v0`.
pub fn bolt_int_get_rider_bolt_texture_name(
    c: &mut Cpu,
    self_full: u64,
    rider_full: u64,
    entry_full: u64,
    out_full: u64,
) -> R<u64> {
    let profile = call_full(
        c,
        BEBOLTINT_GET_RIDER_PROFILE,
        [rider_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let character = call_full(
        c,
        BEBOLTINT_GET_RIDER_CHARACTER,
        [rider_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        BEBOLTINT_GET_BOLT_TEXTURE_NAME,
        [self_full, profile, character, entry_full, out_full, 0, 0, 0],
    )
}

// --- BEBoltInt_CollectEquippedFileNames (0x14bc18). --------------------------------------------

/// `int BEBoltInt_CollectEquippedFileNames(self, profile, ch, out)` (0x14bc18): for each bolt of
/// character `ch` whose name (`+0x28`) is nonzero and whose profile entry has the `0x10` flag,
/// copy the name into the next 256-byte slot of `out` unless an earlier slot already holds it
/// (`strcmp`). Returns the number of slots used.
pub fn bolt_int_collect_equipped_file_names(
    c: &mut Cpu,
    self_full: u64,
    profile_full: u64,
    ch_full: u64,
    out_full: u64,
) -> R<u32> {
    let db_full = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let prof_full = call_full(
        c,
        BE_GET_CHAR_PROFILE_DATA,
        [self_full, profile_full, ch_full, 0, 0, 0, 0, 0],
    )?;
    let prof = prof_full as u32;
    let count_full = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [db_full, ch_full, 0, 0, 0, 0, 0, 0],
    )?;
    let bolts_full = call_full(
        c,
        BOLTS_GET_CHAR_BOLTS,
        [db_full, ch_full, 0, 0, 0, 0, 0, 0],
    )?;
    let mut entry = bolts_full as u32;
    let out_low = out_full as u32;
    let mut slot_dest: u64 = out_full;
    let mut used: u32 = 0;
    if (count_full as i64) > 0 {
        let mut index: u32 = 0;
        loop {
            let name_full = c.lw(entry.wrapping_add(BOLT_NAME_28));
            let next_index = index.wrapping_add(1);
            let next_entry = entry.wrapping_add(BOLT_RECORD_STRIDE);
            if name_full != 0 {
                let flags = collect_entry_flags(c, entry, prof);
                if flags & PROFILE_FLAG_OWNED != 0 {
                    let mut k = used.wrapping_sub(1);
                    let mut found = false;
                    loop {
                        if (k as i32) < 0 {
                            break;
                        }
                        let other = out_low.wrapping_add(k.wrapping_shl(8));
                        let cmp = call_full(c, STRCMP, [name_full, sx(other), 0, 0, 0, 0, 0, 0])?;
                        k = k.wrapping_sub(1);
                        if cmp != 0 {
                            if event_due(c) {
                                deliver_event_here(c, FILE_NAMES_STRCMP_HEAD);
                            }
                            continue;
                        }
                        found = true;
                        break;
                    }
                    if !found {
                        let _ = call_full(c, STRCPY, [slot_dest, name_full, 0, 0, 0, 0, 0, 0])?;
                        slot_dest = sx((slot_dest as u32).wrapping_add(0x100));
                        used = used.wrapping_add(1);
                    }
                }
            }
            index = next_index;
            let more = (sx(index) as i64) < (count_full as i64);
            entry = next_entry;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FILE_NAMES_LOOP_HEAD);
            }
        }
    }
    Ok(used)
}

// --- Bolts_CollectChildren (0x14d608). ---------------------------------------------------------

enum CollectState {
    Linear { index: i64, end: i64, entry: u32 },
    Lookup { remaining: i64, entry: u32 },
}

struct CollectFrame {
    key: u64,
    depth: u64,
    all: u64,
    event_head: u32,
    pending_event: bool,
    state: CollectState,
}

/// Start one traversal frame: decide linear vs lookup from the key and the group's counts
/// table pointer, call `Bolts_FindFirstChild` for the lookup branch, and return `None` when the
/// frame has no entries.
fn enter_collect_frame(
    c: &mut Cpu,
    self_full: u64,
    group_full: u64,
    key: u64,
    depth: u64,
    all: u64,
) -> R<Option<CollectFrame>> {
    let self_lo = self_full as u32;
    let group_lo = group_full as u32;
    let group_at = self_lo.wrapping_add(group_lo.wrapping_shl(2));
    let counts_slot = group_at.wrapping_add(LOOKUP_COUNTS);
    let lookup = key != u64::MAX && c.lw(counts_slot) != 0;
    if lookup {
        let entry_full = call_full(
            c,
            BOLTS_FIND_FIRST_CHILD,
            [self_full, group_full, key, 0, 0, 0, 0, 0],
        )?;
        let counts_ptr = c.lw(counts_slot) as u32;
        let key_off = (key as u32).wrapping_shl(1);
        let n = c.lh(counts_ptr.wrapping_add(key_off)) as i64;
        if n <= 0 {
            return Ok(None);
        }
        Ok(Some(CollectFrame {
            key,
            depth,
            all,
            event_head: CHILDREN_LOOKUP_HEAD,
            pending_event: false,
            state: CollectState::Lookup {
                remaining: n,
                entry: entry_full as u32,
            },
        }))
    } else {
        let record = group_at;
        let first_word = c.lw(record.wrapping_add(GROUP_FIRST)) as u32;
        let count_word = c.lw(record.wrapping_add(GROUP_COUNT)) as u32;
        let start = (first_word as i32) as i64;
        let end = (first_word.wrapping_add(count_word) as i32) as i64;
        let entries = c.lw(self_lo.wrapping_add(DB_ENTRIES)) as u32;
        let entry = entries.wrapping_add(first_word.wrapping_mul(BOLT_RECORD_STRIDE));
        if !(start < end) {
            return Ok(None);
        }
        Ok(Some(CollectFrame {
            key,
            depth,
            all,
            event_head: CHILDREN_LINEAR_HEAD,
            pending_event: false,
            state: CollectState::Linear {
                index: start,
                end,
                entry,
            },
        }))
    }
}

/// `int Bolts_CollectChildren(self, group, key, out, depth, all)` (0x14d608): write the pointers
/// of the bolts of `group` under `key` into `out` (one word each), recursing into each matched
/// bolt with children (flag `0x20` clear, or `all`) at `depth - 1`. Runs iteratively with an
/// explicit frame stack; only the external `Bolts_FindFirstChild` calls go to guest code.
pub fn bolts_collect_children(
    c: &mut Cpu,
    self_full: u64,
    group_full: u64,
    key: u64,
    out: u32,
    depth: u64,
    all: u64,
) -> R<u32> {
    let mut out_ptr = out;
    collect_children_walk(c, self_full, group_full, key, depth, all, |c, entry| {
        c.sw(out_ptr, entry as u64);
        out_ptr = out_ptr.wrapping_add(4);
    })
}

/// Owned result of `Bolts_CollectChildren`: the bolt pointers it writes, in order, for typed
/// callers that need no out-array (the count is the list's length, as a 32-bit wrap).
pub fn bolts_collect_children_value(
    c: &mut Cpu,
    self_full: u64,
    group_full: u64,
    key: u64,
    depth: u64,
    all: u64,
) -> R<Vec<u32>> {
    let mut list = Vec::new();
    collect_children_walk(c, self_full, group_full, key, depth, all, |_, entry| {
        list.push(entry)
    })?;
    Ok(list)
}

fn collect_children_walk(
    c: &mut Cpu,
    self_full: u64,
    group_full: u64,
    key: u64,
    depth: u64,
    all: u64,
    mut emit: impl FnMut(&mut Cpu, u32),
) -> R<u32> {
    let mut total: u32 = 0;
    let mut stack: Vec<CollectFrame> = Vec::new();
    if let Some(frame) = enter_collect_frame(c, self_full, group_full, key, depth, all)? {
        stack.push(frame);
    }
    while !stack.is_empty() {
        {
            let frame = stack.last_mut().unwrap();
            if frame.pending_event {
                frame.pending_event = false;
                if event_due(c) {
                    deliver_event_here(c, frame.event_head);
                }
            }
        }
        let mut child: Option<(u64, u64)> = None;
        let mut pop = false;
        let mut set_pending = false;
        {
            let frame = stack.last_mut().unwrap();
            let key = frame.key;
            let depth = frame.depth;
            let all = frame.all;
            let event_head = frame.event_head;
            match &mut frame.state {
                CollectState::Linear { index, end, entry } => {
                    let ent = *entry;
                    let entry_key = c.lh(ent.wrapping_add(0x06));
                    if entry_key != key {
                        if (key as i64) < (entry_key as i64) {
                            pop = true;
                        } else {
                            let next = sx((*index as u32).wrapping_add(1)) as i64;
                            *index = next;
                            *entry = ent.wrapping_add(BOLT_RECORD_STRIDE);
                            if next < *end {
                                if event_due(c) {
                                    deliver_event_here(c, event_head);
                                }
                            } else {
                                pop = true;
                            }
                        }
                    } else {
                        emit(c, ent);
                        total = total.wrapping_add(1);
                        let mut recurse = false;
                        let mut child_key = 0u64;
                        if depth != 0 {
                            let flags =
                                c.lw(ent.wrapping_add(BOLT_FLAGS_34)) & BOLT_FLAG_CHILDREN as u64;
                            if flags == 0 || all != 0 {
                                child_key = c.lh(ent.wrapping_add(BOLT_CHILD_KEY));
                                recurse = true;
                            }
                        }
                        let next = sx((*index as u32).wrapping_add(1)) as i64;
                        *index = next;
                        *entry = ent.wrapping_add(BOLT_RECORD_STRIDE);
                        let more = next < *end;
                        if recurse {
                            let child_depth = sx((depth as u32).wrapping_sub(1));
                            child = Some((child_key, child_depth));
                            if more {
                                set_pending = true;
                            } else {
                                pop = true;
                            }
                        } else if more {
                            if event_due(c) {
                                deliver_event_here(c, event_head);
                            }
                        } else {
                            pop = true;
                        }
                    }
                }
                CollectState::Lookup { remaining, entry } => {
                    let ent = *entry;
                    emit(c, ent);
                    total = total.wrapping_add(1);
                    let mut recurse = false;
                    let mut child_key = 0u64;
                    if depth != 0 {
                        let flags =
                            c.lw(ent.wrapping_add(BOLT_FLAGS_34)) & BOLT_FLAG_CHILDREN as u64;
                        if flags == 0 || all != 0 {
                            child_key = c.lh(ent.wrapping_add(BOLT_CHILD_KEY));
                            recurse = true;
                        }
                    }
                    let next_remaining = sx((*remaining as u32).wrapping_sub(1)) as i64;
                    let next_entry = ent.wrapping_add(BOLT_RECORD_STRIDE);
                    *remaining = next_remaining;
                    *entry = next_entry;
                    let more = next_remaining != 0;
                    if recurse {
                        let child_depth = sx((depth as u32).wrapping_sub(1));
                        child = Some((child_key, child_depth));
                        if more {
                            set_pending = true;
                        } else {
                            pop = true;
                        }
                    } else if more {
                        if event_due(c) {
                            deliver_event_here(c, event_head);
                        }
                    } else {
                        pop = true;
                    }
                }
            }
            frame.pending_event = set_pending;
        }
        if let Some((child_key, child_depth)) = child {
            if pop {
                stack.pop();
            }
            if let Some(frame) =
                enter_collect_frame(c, self_full, group_full, child_key, child_depth, all)?
            {
                stack.push(frame);
            }
        } else if pop {
            stack.pop();
        }
    }
    Ok(total)
}

// --- BELibrary_SerializeSave (0x14a188). -------------------------------------------------------

/// `void BELibrary_SerializeSave(void* data)` (0x14a188): copy the 0x4c-byte race DB header, the
/// 0xa8-byte player DB, the two `0xf88`-byte character records selected by the signed player
/// character ids (`0x535b31` and `0x535b4d`, the second only when nonnegative), the `0x9b50`-byte
/// third profile block and the `0x20`-byte rules block into `data`, each with its aligned or
/// unaligned copy path. Returns the old epilogue's `v0` (`0x5308b8`, the rules address).
pub fn be_library_serialize_save(c: &mut Cpu, data: u32) -> u64 {
    let data0 = data;
    // 1. Race DB header: 0x40 bytes in 0x20-byte chunks, then a 12-byte tail.
    let aligned = ((data0 | RACE_DB) & 7) == 0;
    let head = if aligned {
        SAVE_RACE_DB_ALIGNED_HEAD
    } else {
        SAVE_RACE_DB_UNALIGNED_HEAD
    };
    let _ = copy_body(c, RACE_DB, data0, 0x40, aligned, head);
    let a3_after_header = data0.wrapping_add(0x40);
    let tail = load64_unaligned(c, RACE_DB.wrapping_add(0x40));
    let word = load32_unaligned(c, RACE_DB.wrapping_add(0x48));
    store64_unaligned(c, a3_after_header, tail);
    store32_unaligned(c, a3_after_header.wrapping_add(8), word);
    let a1_after_header = data0.wrapping_add(0x4c);

    // 2. Player DB: 0xa0 bytes in 0x20-byte chunks, then an 8-byte tail (0xa8 total).
    let aligned = ((a1_after_header | PLAYER_DB) & 7) == 0;
    let head = if aligned {
        SAVE_PLAYER_DB_ALIGNED_HEAD
    } else {
        SAVE_PLAYER_DB_UNALIGNED_HEAD
    };
    let _ = copy_body(c, PLAYER_DB, a1_after_header, 0xa0, aligned, head);
    let player_tail = load64_unaligned(c, PLAYER_DB.wrapping_add(0xa0));
    store64_unaligned(c, a1_after_header.wrapping_add(0xa0), player_tail);
    let dest_after_player = a1_after_header.wrapping_add(0xa8);

    // 3. Character record 0: profileLib[playerDB[0].characterId] (signed byte at +0x11).
    let char0 = c.lb(PLAYER_DB.wrapping_add(PLAYER_CHAR0)) as u32;
    let off0 = char0.wrapping_mul(CHARACTER_STRIDE);
    let src0 = PROFILE_LIB.wrapping_add(off0);
    let aligned = ((src0 | dest_after_player) & 7) == 0;
    let head = if aligned {
        SAVE_PROFILE0_ALIGNED_HEAD
    } else {
        SAVE_PROFILE0_UNALIGNED_HEAD
    };
    let _ = copy_body(c, src0, dest_after_player, 0xf80, aligned, head);
    let tail0 = load64_unaligned(c, src0.wrapping_add(0xf80));
    store64_unaligned(c, dest_after_player.wrapping_add(0xf80), tail0);
    let dest_after_profile0 = dest_after_player.wrapping_add(CHARACTER_STRIDE);

    // 4. Character record 1: D_004B07F8[playerDB[1].characterId] when nonnegative.
    let char1 = c.lb(PLAYER_DB.wrapping_add(PLAYER_CHAR1)) as i8;
    let dest_after_profile1 = if char1 < 0 {
        dest_after_profile0
    } else {
        let off1 = (char1 as i32 as u32).wrapping_mul(CHARACTER_STRIDE);
        let src1 = SECOND_PROFILE_LIB.wrapping_add(off1);
        let aligned = ((src1 | dest_after_profile0) & 7) == 0;
        let head = if aligned {
            SAVE_PROFILE1_ALIGNED_HEAD
        } else {
            SAVE_PROFILE1_UNALIGNED_HEAD
        };
        let _ = copy_body(c, src1, dest_after_profile0, 0xf80, aligned, head);
        let tail1 = load64_unaligned(c, src1.wrapping_add(0xf80));
        store64_unaligned(c, dest_after_profile0.wrapping_add(0xf80), tail1);
        dest_after_profile0.wrapping_add(CHARACTER_STRIDE)
    };

    // 5. Third profile block: 0x9b40 bytes, then a 0x10-byte tail (0x9b50 total).
    let aligned = ((THIRD_PROFILE_BLOCK | dest_after_profile1) & 7) == 0;
    let head = if aligned {
        SAVE_THIRD_ALIGNED_HEAD
    } else {
        SAVE_THIRD_UNALIGNED_HEAD
    };
    let _ = copy_body(
        c,
        THIRD_PROFILE_BLOCK,
        dest_after_profile1,
        0x9b40,
        aligned,
        head,
    );
    let third_tail0 = load64_unaligned(c, THIRD_PROFILE_BLOCK.wrapping_add(0x9b40));
    let third_tail1 = load64_unaligned(c, THIRD_PROFILE_BLOCK.wrapping_add(0x9b48));
    store64_unaligned(c, dest_after_profile1.wrapping_add(0x9b40), third_tail0);
    store64_unaligned(c, dest_after_profile1.wrapping_add(0x9b48), third_tail1);
    let dest_after_third = dest_after_profile1.wrapping_add(0x9b50);

    // 6. Rules block: 0x20 bytes (three qwords read/stored, then the fourth).
    let q0 = load64_unaligned(c, RULES_BLOCK);
    let q1 = load64_unaligned(c, RULES_BLOCK.wrapping_add(0x08));
    let q2 = load64_unaligned(c, RULES_BLOCK.wrapping_add(0x10));
    store64_unaligned(c, dest_after_third, q0);
    store64_unaligned(c, dest_after_third.wrapping_add(0x08), q1);
    store64_unaligned(c, dest_after_third.wrapping_add(0x10), q2);
    let q3 = load64_unaligned(c, RULES_BLOCK.wrapping_add(0x18));
    store64_unaligned(c, dest_after_third.wrapping_add(0x18), q3);
    RULES_BLOCK as u64
}

// --- BEBoltInt_CollectEquippedTextureNames (0x14b7a8). -----------------------------------------

/// `int BEBoltInt_CollectEquippedTextureNames(self, profile, ch, out)` (0x14b7a8): for each bolt
/// of character `ch` whose `+0x2c` word is nonzero and whose profile entry has the `0x10` flag,
/// build the texture name into the next 256-byte slot of `out` through
/// `BEBoltInt_GetBoltTextureName`; if that returns true, keep the slot unless a previous slot
/// already holds the same string (`strcmp`), otherwise discard it. Returns the number of slots
/// used. `self`/`profile` arrive sign-extended from the old stack spills.
pub fn bolt_int_collect_equipped_texture_names_2(
    c: &mut Cpu,
    self_lo: u32,
    profile_lo: u32,
    ch_full: u64,
    out: u32,
) -> R<u32> {
    let db_full = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let prof_full = call_full(
        c,
        BE_GET_CHAR_PROFILE_DATA,
        [sx(self_lo), sx(profile_lo), ch_full, 0, 0, 0, 0, 0],
    )?;
    let bolts_full = call_full(
        c,
        BOLTS_GET_CHAR_BOLTS,
        [db_full, ch_full, 0, 0, 0, 0, 0, 0],
    )?;
    let count_full = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [db_full, ch_full, 0, 0, 0, 0, 0, 0],
    )?;
    let prof = prof_full as u32;
    let mut count: u32 = 0;
    if (count_full as i64) > 0 {
        let count_bound = sx(count_full as u32) as i64;
        let mut entry_full = bolts_full;
        let mut current_index: u32 = 0;
        loop {
            let entry = entry_full as u32;
            let next_entry_full = sx(entry_full.wrapping_add(BOLT_RECORD_STRIDE as u64) as u32);
            let next_index = current_index.wrapping_add(1);
            if c.lw(entry.wrapping_add(BOLT_NAME_2C)) != 0 {
                let flags = collect_entry_flags(c, entry, prof);
                if flags & PROFILE_FLAG_OWNED != 0 {
                    let slot = out.wrapping_add(count.wrapping_shl(8));
                    let built = call_full(
                        c,
                        BEBOLTINT_GET_BOLT_TEXTURE_NAME,
                        [
                            sx(self_lo),
                            sx(profile_lo),
                            ch_full,
                            entry_full,
                            sx(slot),
                            0,
                            0,
                            0,
                        ],
                    )?;
                    if built != 0 {
                        let mut k = count.wrapping_sub(1);
                        let mut duplicate = false;
                        loop {
                            if (k as i32) < 0 {
                                break;
                            }
                            let other = out.wrapping_add(k.wrapping_shl(8));
                            let cmp =
                                call_full(c, STRCMP, [sx(slot), sx(other), 0, 0, 0, 0, 0, 0])?;
                            if cmp != 0 {
                                k = k.wrapping_sub(1);
                                if event_due(c) {
                                    deliver_event_here(c, TEXTURE_NAMES_STRCMP_HEAD);
                                }
                                continue;
                            }
                            duplicate = true;
                            break;
                        }
                        if !duplicate {
                            count = count.wrapping_add(1);
                        }
                    }
                }
            }
            entry_full = next_entry_full;
            current_index = next_index;
            let more = (sx(current_index) as i64) < count_bound;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, TEXTURE_NAMES_LOOP_HEAD);
            }
        }
    }
    Ok(count)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u32_result(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        done_u32(c, ra, v);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u64_result(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        done_u64(c, ra, v);
    }
}

fn a_bolt_int_get_available_bolts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bolt_int_get_available_bolts(c, arg64(c, 1), arg(c, 2));
    done_u32_result(c, ra, r);
}

fn a_bolt_int_dispatch_category(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bolt_int_dispatch_category(c, arg64(c, 1));
    done_u32_result(c, ra, r);
}

fn a_bolt_int_collect_rider_equipped_texture_names(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bolt_int_collect_rider_equipped_texture_names(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64_result(c, ra, r);
}

fn a_bolt_int_get_rider_bolt_texture_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        bolt_int_get_rider_bolt_texture_name(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64_result(c, ra, r);
}

fn a_bolt_int_collect_equipped_file_names(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        bolt_int_collect_equipped_file_names(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32_result(c, ra, r);
}

fn a_bolts_collect_children(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bolts_collect_children(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_u32_result(c, ra, r);
}

fn a_be_library_serialize_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_library_serialize_save(c, arg(c, 0));
    done_u64(c, ra, v);
}

fn a_bolt_int_collect_equipped_texture_names_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        bolt_int_collect_equipped_texture_names_2(c, arg(c, 0), arg(c, 1), arg64(c, 2), arg(c, 3));
    done_u32_result(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_b378,
        a_bolt_int_get_available_bolts,
        "BEBoltInt_GetAvailableBolts",
    ),
    (
        0x0014_b700,
        a_bolt_int_dispatch_category,
        "BEBoltInt_DispatchCategory",
    ),
    (
        0x0014_b920,
        a_bolt_int_collect_rider_equipped_texture_names,
        "BEBoltInt_CollectRiderEquippedTextureNames",
    ),
    (
        0x0014_bba0,
        a_bolt_int_get_rider_bolt_texture_name,
        "BEBoltInt_GetRiderBoltTextureName",
    ),
    (
        0x0014_bc18,
        a_bolt_int_collect_equipped_file_names,
        "BEBoltInt_CollectEquippedFileNames",
    ),
    (
        0x0014_d608,
        a_bolts_collect_children,
        "Bolts_CollectChildren",
    ),
    (
        0x0014_a188,
        a_be_library_serialize_save,
        "BELibrary_SerializeSave",
    ),
    (
        0x0014_b7a8,
        a_bolt_int_collect_equipped_texture_names_2,
        "BEBoltInt_CollectEquippedTextureNames",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `belibrary_5`).
    const GATE: u32 = DATA + 0x3250;
    const MAGIC: u32 = 0x5e23_0026;

    // Private fixture range: DATA + 0x104_0000 .. DATA + 0x108_0000.
    const F: u32 = DATA + 0x104_0000;
    const CFG: u32 = F;
    const CFG_DB: u32 = CFG + 0x00;
    const CFG_PROFILE: u32 = CFG + 0x08;
    const CFG_CHARACTER: u32 = CFG + 0x10;
    const CFG_COUNT: u32 = CFG + 0x18;
    const CFG_BOLTS: u32 = CFG + 0x20;
    const CFG_MODE: u32 = CFG + 0x28;
    const CFG_CALLS: u32 = CFG + 0x2c;
    const CFG_JOURNAL: u32 = CFG + 0x400;
    const RESULT: u32 = F + 0x3000;

    const BOLT_LIST: u32 = F + 0x4000;
    const BOLT_OUT: u32 = F + 0x5000;
    const COLLECT_LIST: u32 = F + 0x6000;
    const PROF: u32 = F + 0x7000;
    const KEYTAB: u32 = F + 0x7400;
    const STRINGS: u32 = F + 0x7600;
    const COLLECT_OUT: u32 = F + 0x8000;
    const CHILD_DB: u32 = F + 0x9000;
    const CHILD_ENTRIES: u32 = F + 0xa000;
    const CHILD_COUNTS: u32 = F + 0xb000;
    const CHILD_INDEX: u32 = F + 0xb200;
    const CHILDREN_OUT: u32 = F + 0xb800;
    const SAVE_DST: u32 = F + 0x10000;

    const JOURNAL_SLOTS: u32 = 128;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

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
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn full_lane(r: &mut Rng, seed: u32, ptr: u32) -> u64 {
        ptr_hi(ptr, high_bits(r, seed))
    }

    fn record(c: &mut Cpu, target: u32, lanes: &[u64]) {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        let slot = n % JOURNAL_SLOTS;
        let base = CFG_JOURNAL + slot * 0x30;
        c.bus.write32(base, target);
        for (i, v) in lanes.iter().enumerate() {
            c.bus.write64(base.wrapping_add(8 + 8 * i as u32), *v);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(CFG_CALLS, 0);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($fake:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $fake($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($fake), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    gated_fake!(
        fake_rider_profile,
        s01,
        OVERRIDE_0014AC50,
        f_0014ac50__generated,
        |c| {
            let a0 = c.g[A0][0];
            record(c, 0x0014_ac50, &[a0]);
            let v = c.bus.read64(CFG_PROFILE);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_rider_character,
        s01,
        OVERRIDE_0014AC30,
        f_0014ac30__generated,
        |c| {
            let a0 = c.g[A0][0];
            record(c, 0x0014_ac30, &[a0]);
            let v = c.bus.read64(CFG_CHARACTER);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_collect_textures,
        s01,
        OVERRIDE_0014B7A8,
        f_0014b7a8__generated,
        |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            record(c, 0x0014_b7a8, &[a0, a1, a2, a3]);
            let mut h = 0x1234_5678_9abc_def0u64;
            for v in [a0, a1, a2, a3] {
                h = fakes::mix(h ^ v);
            }
            c.g[V0][0] = h;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_texture_name,
        s01,
        OVERRIDE_0014B988,
        f_0014b988__generated,
        |c| {
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            let t0 = c.g[T0][0];
            record(c, 0x0014_b988, &[a1, a2, a3, t0]);
            if c.bus.read32(CFG_MODE) == 0 {
                let mut h = 0x0fed_cba9_8765_4321u64;
                for v in [a1, a2, a3, t0] {
                    h = fakes::mix(h ^ v);
                }
                c.g[V0][0] = h;
            } else {
                let entry = a3 as u32;
                let slot = t0 as u32;
                let id = c.bus.read32(entry.wrapping_add(BOLT_NAME_2C));
                if id & 0x80 != 0 {
                    c.g[V0][0] = 0;
                } else {
                    let d = b'0' + (id % 3) as u8;
                    c.bus.write8(slot, b'a' + (id % 3) as u8);
                    c.bus.write8(slot.wrapping_add(1), d);
                    c.bus.write8(slot.wrapping_add(2), 0);
                    c.g[V0][0] = 1;
                }
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_db,
        s01,
        OVERRIDE_0014BDB8,
        f_0014bdb8__generated,
        |c| {
            let v = c.bus.read64(CFG_DB);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_profile,
        s01,
        OVERRIDE_0014AD28,
        f_0014ad28__generated,
        |c| {
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            record(c, 0x0014_ad28, &[a1, a2]);
            let v = c.bus.read64(CFG_PROFILE);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_count,
        s01,
        OVERRIDE_0014D988,
        f_0014d988__generated,
        |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, 0x0014_d988, &[a0, a1]);
            let w = c.bus.read32(CFG_COUNT);
            c.g[V0][0] = sx(w);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_bolts,
        s01,
        OVERRIDE_0014D998,
        f_0014d998__generated,
        |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, 0x0014_d998, &[a0, a1]);
            let v = c.bus.read64(CFG_BOLTS);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_find_first_child,
        s01,
        OVERRIDE_0014D558,
        f_0014d558__generated,
        |c| {
            let self_full = c.g[A0][0];
            let group_full = c.g[A1][0];
            let key = c.g[A2][0];
            record(c, 0x0014_d558, &[self_full, group_full, key]);
            let self_lo = self_full as u32;
            let group = group_full as u32;
            let table = self_lo.wrapping_add(group.wrapping_mul(4));
            let lookup = c.lw(table.wrapping_add(LOOKUP_INDEX)) as u32;
            let entry = if key != u64::MAX && lookup != 0 {
                let counts = c.lw(table.wrapping_add(LOOKUP_COUNTS)) as u32;
                let key_off = (key as u32).wrapping_mul(2);
                if (c.lh(counts.wrapping_add(key_off)) as i64) <= 0 {
                    0
                } else {
                    let idx = c.lh(lookup.wrapping_add(key_off)) as u32;
                    let entries = c.lw(self_lo.wrapping_add(DB_ENTRIES)) as u32;
                    entries.wrapping_add(idx.wrapping_mul(BOLT_RECORD_STRIDE))
                }
            } else {
                let first = c.lw(table.wrapping_add(GROUP_FIRST)) as i32;
                let count = c.lw(table.wrapping_add(GROUP_COUNT)) as i32;
                let end = first.wrapping_add(count);
                let entries = c.lw(self_lo.wrapping_add(DB_ENTRIES)) as u32;
                let mut i = first;
                let mut e = entries.wrapping_add((first as u32).wrapping_mul(BOLT_RECORD_STRIDE));
                let mut found = 0u32;
                while (i as i64) < (end as i64) {
                    if c.lh(e.wrapping_add(0x06)) == key {
                        found = e;
                        break;
                    }
                    i = i.wrapping_add(1);
                    e = e.wrapping_add(BOLT_RECORD_STRIDE);
                }
                found
            };
            c.g[V0][0] = sx(entry);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_strcmp,
        s15,
        OVERRIDE_004165A8,
        f_004165a8__generated,
        |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, 0x0041_65a8, &[a0, a1]);
            let a = a0 as u32;
            let b = a1 as u32;
            let mut i = 0u32;
            let mut res = 0i32;
            while i < 0x1000 {
                let x = c.bus.read8(a.wrapping_add(i));
                let y = c.bus.read8(b.wrapping_add(i));
                if x != y {
                    res = (x as i32) - (y as i32);
                    break;
                }
                if x == 0 {
                    break;
                }
                i = i.wrapping_add(1);
            }
            c.g[V0][0] = sx(res as u32);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_strcpy,
        s15,
        OVERRIDE_004166F4,
        f_004166f4__generated,
        |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, 0x0041_66f4, &[a0, a1]);
            let dst = a0 as u32;
            let src = a1 as u32;
            let mut i = 0u32;
            while i < 0x1000 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                i = i.wrapping_add(1);
                if b == 0 {
                    break;
                }
            }
            c.g[V0][0] = sx(dst);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014AC50),
                fake_rider_profile,
                prev_cell(fake_rider_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014AC30),
                fake_rider_character,
                prev_cell(fake_rider_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014B7A8),
                fake_collect_textures,
                prev_cell(fake_collect_textures),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014B988),
                fake_texture_name,
                prev_cell(fake_texture_name),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014BDB8),
                fake_db,
                prev_cell(fake_db),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014AD28),
                fake_profile,
                prev_cell(fake_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D988),
                fake_count,
                prev_cell(fake_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D998),
                fake_bolts,
                prev_cell(fake_bolts),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D558),
                fake_find_first_child,
                prev_cell(fake_find_first_child),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004165A8),
                fake_strcmp,
                prev_cell(fake_strcmp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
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

    // --- BEBoltInt_GetAvailableBolts (0x14b378). -----------------------------------------------
    // Branches: count <= 0 (zero, negative) skipped; positive counts 1..5 with variant zero /
    // nonzero, unaligned source base 0..7 and unaligned output base 0..7; full 64-bit kind lane
    // forwarded to both callees. Not reached: event back-edge delivery (60 Hz fixtures never make
    // an event due).

    pair!(
        old_available_bolts,
        new_available_bolts,
        ssx3_ee::s01::f_0014b378__generated,
        a_bolt_int_get_available_bolts
    );

    #[test]
    fn bolt_int_get_available_bolts_boundary() {
        fakes::boundary(old_available_bolts, new_available_bolts, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_b378);
            let src_off = r.next_u32() % 8;
            let out_off = r.next_u32() % 8;
            let count_word =
                [0u32, 1, 2, 3, 5, 0xffff_ffff, 0x8000_0000][(r.next_u32() % 7) as usize];
            put32(c, CFG_COUNT, count_word);
            let src_base = BOLT_LIST.wrapping_add(src_off);
            put64(c, CFG_BOLTS, sx(src_base));
            fill(c, &mut r, BOLT_LIST, 0x400 / 4);
            for i in 0..6u32 {
                let e = src_base.wrapping_add(i.wrapping_mul(BOLT_RECORD_STRIDE));
                let variant = match (seed + i) % 3 {
                    0 => 0u8,
                    1 => 1u8,
                    _ => 0xffu8,
                };
                put8(c, e.wrapping_add(BOLT_VARIANT), variant);
            }
            fill(c, &mut r, BOLT_OUT.wrapping_sub(0x20), 0x200 / 4);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r) | 1;
            c.g[A2][0] = full_lane(&mut r, seed, BOLT_OUT.wrapping_add(out_off));
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
        });
    }

    // --- BEBoltInt_DispatchCategory (0x14b700). -----------------------------------------------
    // Branches: out-of-range categories (10, 11, 0x11, u64::MAX, 1<<32, high-word values) return
    // 0; all ten real jump-table handlers return their name pointers; in-table unknown words
    // (0x14b7a4, a negative sign-extended word, 0) leave through jump_out with the loaded word in
    // a0. Not reached: none.

    pair!(
        old_dispatch_category,
        new_dispatch_category,
        ssx3_ee::s01::f_0014b700__generated,
        a_bolt_int_dispatch_category
    );

    #[test]
    fn bolt_int_dispatch_category_boundary() {
        const HANDLERS: [u32; 10] = [
            0x0014_b724,
            0x0014_b730,
            0x0014_b73c,
            0x0014_b748,
            0x0014_b754,
            0x0014_b760,
            0x0014_b76c,
            0x0014_b778,
            0x0014_b784,
            0x0014_b790,
        ];
        fakes::boundary(
            old_dispatch_category,
            new_dispatch_category,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_b700);
                c.pc = 0x0014_b700;
                for (i, h) in HANDLERS.iter().enumerate() {
                    put32(c, CATEGORY_TABLE + 4 * i as u32, *h);
                }
                let handler_idx = (seed % 10) as u32;
                if seed % 3 == 0 {
                    let unknown =
                        [0x0014_b7a4u32, 0x8f00_0001, 0x0000_0000][((seed / 3) % 3) as usize];
                    put32(c, CATEGORY_TABLE + 4 * handler_idx, unknown);
                }
                let category = if seed % 11 == 0 {
                    let out = [
                        10u64,
                        11,
                        0x11,
                        u64::MAX,
                        0x1_0000_0000,
                        0xffff_ffff_ffff_ffff,
                        0xdead_beef_0000_0005,
                        0x0000_0002_0000_0001,
                    ];
                    out[((seed / 11) as usize) % out.len()]
                } else if seed % 3 == 0 {
                    handler_idx as u64
                } else {
                    (seed % 10) as u64
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = category;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BEBoltInt_CollectRiderEquippedTextureNames (0x14b920). -------------------------------
    // Branches: none (straight-line wrapper). Exercises whole 64-bit lanes through the profile,
    // character and texture-collector fake (which records all four lanes and returns a hash of
    // them), high halves in the ignored a3 lane, and the whole returned v0.

    pair!(
        old_rider_texture_names,
        new_rider_texture_names,
        ssx3_ee::s01::f_0014b920__generated,
        a_bolt_int_collect_rider_equipped_texture_names
    );

    #[test]
    fn bolt_int_collect_rider_equipped_texture_names_boundary() {
        fakes::boundary(
            old_rider_texture_names,
            new_rider_texture_names,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_b920);
                put32(c, CFG_MODE, 0);
                put64(c, CFG_PROFILE, full_lane(&mut r, seed, 0x1234));
                put64(c, CFG_CHARACTER, full_lane(&mut r, seed / 2, 0x5678));
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BEBoltInt_GetRiderBoltTextureName (0x14bba0). ----------------------------------------
    // Branches: none (straight-line wrapper). Exercises the whole 64-bit lanes a0..a3 plus the
    // t0 output argument (the fake hashes all five lanes into v0, which the wrapper returns
    // whole).

    pair!(
        old_rider_texture_name,
        new_rider_texture_name,
        ssx3_ee::s01::f_0014bba0__generated,
        a_bolt_int_get_rider_bolt_texture_name
    );

    #[test]
    fn bolt_int_get_rider_bolt_texture_name_boundary() {
        fakes::boundary(
            old_rider_texture_name,
            new_rider_texture_name,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_bba0);
                put32(c, CFG_MODE, 0);
                put64(c, CFG_PROFILE, full_lane(&mut r, seed, 0x1111));
                put64(c, CFG_CHARACTER, full_lane(&mut r, seed / 2, 0x2222));
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
            },
        );
    }

    fn collector_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        for k in 0..3u32 {
            let s = STRINGS + 0x10 * k;
            put8(c, s, b'b');
            put8(c, s + 1, b'0' + k as u8);
            put8(c, s + 2, 0);
        }
        let idx = [0u16, 1, 2, 3, 0xffff, 0, 0xffff, 1];
        for k in 0..8u32 {
            put16(c, KEYTAB + 2 * k, idx[((k + seed) % 8) as usize]);
        }
        fill(c, r, PROF, 0x400 / 4);
        put32(c, PROF + PROFILE_KEY_TABLE, KEYTAB);
        for k in 0..4u32 {
            put16(
                c,
                PROF + PROFILE_ENTRIES + 4 * k + PROFILE_ENTRY_FLAGS,
                (r.next_u32() & 0x17) as u16,
            );
        }
        fill(c, r, COLLECT_LIST, 0x400 / 4);
        for i in 0..6u32 {
            let e = COLLECT_LIST + i * BOLT_RECORD_STRIDE;
            let slot = [0u16, 1, 2, 3, 0xffff, 1, 2][((seed + i) % 7) as usize];
            put16(c, e + BOLT_SLOT, slot);
            let name = if (seed + i) % 5 == 0 {
                0
            } else {
                STRINGS + 0x10 * ((seed + i) % 3)
            };
            put32(c, e + BOLT_NAME_28, name);
            let id = match (seed + i) % 6 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x81,
                _ => 4,
            };
            put32(c, e + BOLT_NAME_2C, id);
        }
        fill(c, r, COLLECT_OUT, 0x1000 / 4);
        // Seeds 42..83 (every count) read the key table from a live typed "Profile Bolts Map",
        // adopted after its last raw write; a slot of -1 reads below it, raw.
        if (seed / 42) % 2 == 1 {
            c.note_block(KEYTAB, 0x10);
            adopt_profile_bolts_map(c, KEYTAB);
        }
    }

    fn collector_count(seed: u32) -> u32 {
        [0u32, 1, 2, 3, 4, 0xffff_ffff][((seed / 7) % 6) as usize]
    }

    // --- BEBoltInt_CollectEquippedFileNames (0x14bc18). --------------------------------------
    // Branches: count <= 0 (zero, negative) skipped; positive counts 1..4; name pointer zero /
    // nonzero; profile slot index negative (reads address 2), owned flag clear/set; duplicate
    // scan starting at cnt-1 (zero prior slots, match found, all differ), strcpy into a new slot;
    // loop-tail continue and break. Not reached: event back-edge delivery (60 Hz fixtures).

    pair!(
        old_file_names,
        new_file_names,
        ssx3_ee::s01::f_0014bc18__generated,
        a_bolt_int_collect_equipped_file_names
    );

    #[test]
    fn bolt_int_collect_equipped_file_names_boundary() {
        fakes::boundary(old_file_names, new_file_names, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_bc18);
            collector_fixture(c, &mut r, seed);
            put32(c, CFG_MODE, 1);
            put64(c, CFG_DB, full64(&mut r) | 1);
            put64(c, CFG_PROFILE, sx(PROF));
            put32(c, CFG_COUNT, collector_count(seed));
            put64(c, CFG_BOLTS, sx(COLLECT_LIST));
            c.g[A0][0] = full64(&mut r) | 1;
            c.g[A1][0] = full64(&mut r) | 1;
            c.g[A2][0] = full64(&mut r) | 1;
            c.g[A3][0] = full_lane(&mut r, seed, COLLECT_OUT);
        });
    }

    // --- Bolts_CollectChildren (0x14d608). ---------------------------------------------------
    // Branches: key == -1 forces linear; lookup counts pointer zero forces linear; lookup branch
    // with key != -1: FindFirstChild call, counts <= 0 (empty), counts 1..3, entry list walk;
    // linear branch: empty range, entry key equal / key < entry key (early return) / key > entry
    // key (skip); depth 0 and 1..2; children flag 0x20 clear and set with all zero/one/high-only
    // nonzero; recursive child frames of both linear and lookup shape; entry written at each
    // match; loop back-edge continue/break. The old body's self-call trace records are mapped out
    // (`drop_self_calls`), leaving the real external FindFirstChild sequence compared. Not
    // reached: event back-edge delivery (60 Hz fixtures).

    fn drop_self_calls(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == 0x0014_d608 {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    pair!(
        old_collect_children,
        new_collect_children,
        ssx3_ee::s01::f_0014d608__generated,
        a_bolts_collect_children
    );

    #[test]
    fn bolts_collect_children_boundary() {
        fakes::boundary_mapped(
            old_collect_children,
            new_collect_children,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_d608);
                let group = seed % 3;
                let lookup_mode = seed % 3 != 0;
                for i in 0..0x400 / 4 {
                    put32(c, CHILD_DB + 4 * i, 0);
                }
                put32(c, CHILD_DB + DB_ENTRIES, CHILD_ENTRIES);
                fill(c, &mut r, CHILD_ENTRIES, 0x400 / 4);
                fill(c, &mut r, CHILD_COUNTS, 0x200 / 4);
                fill(c, &mut r, CHILD_INDEX, 0x200 / 4);
                let g = group;
                let counts_ptr = if lookup_mode {
                    CHILD_COUNTS + g * 0x80
                } else {
                    0
                };
                let index_ptr = if lookup_mode {
                    CHILD_INDEX + g * 0x80
                } else {
                    0
                };
                put32(c, CHILD_DB + g * 4 + LOOKUP_COUNTS, counts_ptr);
                put32(c, CHILD_DB + g * 4 + LOOKUP_INDEX, index_ptr);
                put32(c, CHILD_DB + g * 4 + GROUP_FIRST, g * 3);
                put32(c, CHILD_DB + g * 4 + GROUP_COUNT, 3);
                if group == 0 && seed % 9 == 3 {
                    put32(c, CHILD_DB + g * 4 + GROUP_COUNT, 0);
                }
                if lookup_mode {
                    let counts = [2u16, 3, 1, 0];
                    for k in 0..4u32 {
                        put16(c, counts_ptr + 2 * k, counts[k as usize]);
                        put16(c, index_ptr + 2 * k, (g * 3 + (k % 3)) as u16);
                    }
                }
                let variant = (seed / 3) % 3;
                for idx in 0..12u32 {
                    let e = CHILD_ENTRIES + idx * BOLT_RECORD_STRIDE;
                    let pos = (idx % 3) as usize;
                    let key: i16 = match variant {
                        0 => [3i16, 7, 0x41][pos],
                        1 => [-1i16, 7, 0x41][pos],
                        _ => [0i16, 1, 2][pos],
                    };
                    put16(c, e.wrapping_add(0x06), key as u16);
                    let child_key: i16 = [0i16, 1, 2, 3, -1][((idx + seed) % 5) as usize];
                    put16(c, e.wrapping_add(BOLT_CHILD_KEY), child_key as u16);
                    let mut flags = r.next_u32();
                    if (idx + seed) % 3 == 0 {
                        flags |= BOLT_FLAG_CHILDREN;
                    } else {
                        flags &= !BOLT_FLAG_CHILDREN;
                    }
                    put32(c, e.wrapping_add(BOLT_FLAGS_34), flags);
                }
                fill(c, &mut r, CHILDREN_OUT, 0x400 / 4);
                let key = if lookup_mode {
                    match (seed / 3) % 6 {
                        0 => u64::MAX,
                        1 => 0,
                        2 => 1,
                        3 => 2,
                        4 => 3,
                        _ => 0x0000_0001_0000_0002,
                    }
                } else {
                    match (seed / 3) % 6 {
                        0 => u64::MAX,
                        1 => 7,
                        2 => 0x41,
                        3 => 0,
                        4 => 1,
                        _ => 2,
                    }
                };
                let depth = ((seed / 8) % 3) as u64;
                let all = if seed % 5 == 0 {
                    0u64
                } else if seed % 7 == 0 {
                    0xdead_beef_0000_0001u64
                } else {
                    1u64
                };
                c.g[A0][0] = ptr_hi(CHILD_DB, high_bits(&mut r, seed / 5));
                c.g[A1][0] = ptr_hi(group, high_bits(&mut r, seed / 3));
                c.g[A2][0] = key;
                c.g[A3][0] = full_lane(&mut r, seed, CHILDREN_OUT);
                c.g[T0][0] = depth;
                c.g[T1][0] = all;
            },
            drop_self_calls,
            &[],
        );
    }

    // --- BELibrary_SerializeSave (0x14a188). -------------------------------------------------
    // Branches: each block's aligned and unaligned copy path (destination offsets mod 8 = 0, 4,
    // and the other residues), destination offsets 0/1/2/4/8/16; player character id 0 signed
    // negative / 0..3; second character id negative (skip) and 0..3 (copy); all blocks' loop
    // tails. Not reached: event back-edge delivery (60 Hz fixtures).

    pair!(
        old_serialize_save,
        new_serialize_save,
        ssx3_ee::s01::f_0014a188__generated,
        a_be_library_serialize_save
    );

    #[test]
    fn be_library_serialize_save_boundary() {
        fakes::boundary_mapped(
            old_serialize_save,
            new_serialize_save,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_a188);
                fill(c, &mut r, RACE_DB, 0x4c / 4);
                fill(c, &mut r, PLAYER_DB, PLAYER_DB_SIZE / 4);
                let char0 = [-1i8, 0, 1, 2, 3][((seed / 6) % 5) as usize];
                let char1 = [-1i8, -2, 0, 1, 2, 3][((seed / 16) % 6) as usize];
                put8(c, PLAYER_DB + PLAYER_CHAR0, char0 as u8);
                put8(c, PLAYER_DB + PLAYER_CHAR1, char1 as u8);
                fill(c, &mut r, RULES_BLOCK, RULES_SIZE / 4);
                fill(c, &mut r, PROFILE_LIB, 0xf88);
                fill(c, &mut r, SECOND_PROFILE_LIB, 0xf88);
                fill(c, &mut r, THIRD_PROFILE_BLOCK, 0x9b50 / 4);
                let region = SAVE_DST.wrapping_sub(0x40);
                fill(c, &mut r, region, 0xc040 / 4);
                let off = [0u32, 4, 8, 1, 2, 16][((seed / 2) % 6) as usize];
                c.g[A0][0] = full_lane(&mut r, seed, SAVE_DST.wrapping_add(off));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBoltInt_CollectEquippedTextureNames (0x14b7a8). ----------------------------------
    // Branches: count <= 0 (zero, negative) skipped; positive counts 1..4; entry +0x2c zero /
    // nonzero; profile slot index negative, owned flag clear/set; builder fake returning 0 or 1
    // and writing the slot string; duplicate scan over no prior slots / differing prior slots /
    // matching prior slot; duplicate keeps the count, new string increments it; loop-tail
    // continue/break. Not reached: event back-edge delivery (60 Hz fixtures).

    pair!(
        old_texture_names,
        new_texture_names,
        ssx3_ee::s01::f_0014b7a8__generated,
        a_bolt_int_collect_equipped_texture_names_2
    );

    #[test]
    fn bolt_int_collect_equipped_texture_names_2_boundary() {
        fakes::boundary(old_texture_names, new_texture_names, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_b7a8);
            collector_fixture(c, &mut r, seed);
            put32(c, CFG_MODE, 1);
            put64(c, CFG_DB, full64(&mut r) | 1);
            put64(c, CFG_PROFILE, sx(PROF));
            put32(c, CFG_COUNT, collector_count(seed));
            put64(c, CFG_BOLTS, sx(COLLECT_LIST));
            c.g[A0][0] = full64(&mut r) | 1;
            c.g[A1][0] = full64(&mut r) | 1;
            c.g[A2][0] = full64(&mut r) | 1;
            c.g[A3][0] = full_lane(&mut r, seed, COLLECT_OUT);
        });
    }
}
