//! `beintnetwork` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintnetwork-1`): the network singleton and character-database interface
//! accessors, the network option-block commit/reset, the profile backup/restore and net-profile
//! setup helpers, the player-flag swap, the two net-name string writers and the sync-data
//! packer.
//!
//! The network/character-database singletons, the option/profile/rules globals, the BE
//! interface tables and their vtables stay in guest RAM at their real addresses and layouts,
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included, so
//! the call logs match the generated bodies'). Virtual slots are read fresh at each call and
//! called with their gcc 2.9x `this` delta.
//!
//! Floats: none (the swap helper manipulates packed flag words with the old bit operations,
//! implemented on Rust `u32`/`u64` values; every stored word is bit-exact).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, `mult`
//! LO/HI leftovers, stale argument registers for callees that ignore them and event back-edge
//! delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never make an
//! event due). The `0x14eca0` and `0x14ebf8` copy loops keep their old `ldl`/`ldr`/`sdl`/`sdr`
//! pair semantics through [`Addr::read_u64_unaligned`] / [`Addr::write_u64_unaligned`], and
//! `BENetworkInt_PackPlayerData` keeps the old unaligned 32-bit `lwl`/`lwr`/`swl`/`swr` pairs
//! for the tag and key tables. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BE_GET_RIDER_ALT_CHARACTER: u32 = 0x0014_a0b0;
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_COPY_PROFILE: u32 = 0x0014_e9c0;
const BE_OPTION_INT_SWAP_PLAYER_FLAGS: u32 = 0x0014_eb08;
const BE_COPY_PROFILE_CHARACTERS: u32 = 0x0015_6858;
const BE_RESET_PROFILE_CHARACTERS: u32 = 0x0015_67b8;
const BE_BACKUP_CHARACTER: u32 = 0x0015_6950;
const BE_RESTORE_CHARACTER: u32 = 0x0015_6988;
const STRLEN_AND_STRCPY: u32 = 0x0041_66f4;

// --- Guest data, constants and field offsets. --------------------------------------------------

const GP_NETWORK_INSTANCE: u32 = 0x1eec;
const GP_CHAR_DB_INSTANCE: u32 = 0x1ee8;
const GP_PACK_A: u32 = 0x1f38;
const GP_PACK_B: u32 = 0x1f34;

/// The two 0x10-byte BE interface singletons (`cBENetworkInterface` and
/// `cBECharacterInterface`) and their allocator type-info words.
const IFACE_ACTIVE: u32 = 0x08;
const IFACE_VTABLE: u32 = 0x0c;
const IFACE_SIZE: u32 = 0x10;
const NETWORK_INSTANCE_TAG: u32 = 0x0045_a648;
const NETWORK_INSTANCE_VTABLE: u32 = 0x0045_ad98;
const CHAR_DB_INTERFACE_TAG: u32 = 0x0045_a280;
const CHAR_DB_INTERFACE_VTABLE: u32 = 0x0045_ad38;

/// The two network option blocks copied by Commit/Reset (`0x4b0` bytes: `0x4a0` in
/// 0x20-byte chunks plus a 0x10-byte tail).
const NET_OPTIONS_LIVE: u32 = 0x0053_4b30;
const NET_OPTIONS_COMMITTED: u32 = 0x0053_5088;
const NET_OPTIONS_BODY: u32 = 0x4a0;
const NET_OPTIONS_CHUNK: u32 = 0x20;
const NET_OPTIONS_LOOP_HEAD: u32 = 0x0014_e1a4;
const NET_OPTIONS_RESET_LOOP_HEAD: u32 = 0x0014_e26c;

/// The two net-name string destinations.
const NET_STRING_534FC8: u32 = 0x0053_4fc8;
const NET_STRING_534FB8: u32 = 0x0053_4fb8;
/// The room for each of them, its NUL included. The next field starts after it.
const NET_STRING_SIZE: u32 = 0x10;

/// Profile/character database.
const PROFILE_BASE: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHARACTER_STRIDE: u32 = 0xf88;
const CHARACTER_DB: u32 = 0x0053_0970;
const CHARACTER_DB_ENTRY: u32 = 0x0053_09a0;
const CHARACTER_RECORD: u32 = 0x88;
const CHARACTER_FLAG14: u32 = 0x44;

/// `D_0043_FA38`: the 20-entry alternate-character name table.
const RIDER_ALT_NAME_BASE: u32 = 0x0043_fa38;
const RIDER_NAME_TABLE: u32 = 0x0053_0990;
const RIDER_ALT_FIRST: u32 = 0x0a;
const RIDER_ALT_SPAN: u32 = 0x14;

/// The staged/backup player-entry tables (`0x1c` bytes each, six entries).
const BE_PLAYER_ENTRIES: u32 = 0x0053_5b20;
const BE_PLAYER_BACKUP: u32 = 0x0053_4a88;
const BE_PLAYER_ENTRY_STRIDE: u32 = 0x1c;
const BE_PLAYER_COUNT: u32 = 6;
const BE_PLAYER_BACKUP_END: u32 = BE_PLAYER_BACKUP + BE_PLAYER_COUNT * BE_PLAYER_ENTRY_STRIDE;
const BE_PLAYER_CHAR_ID: u32 = 0x11;
const BE_NET_PROFILE_READY: u32 = 0x0053_4b38;
const BE_RESET_PROFILE_CHARACTERS_ARG: u32 = 0x004b_a348;

const BE_BACKUP_LOOP_HEAD: u32 = 0x0014_ec48;
const BE_RESTORE_COPY_LOOP_HEAD: u32 = 0x0014_ed30;

/// `D_0053_08B8`: the two packed `sNetSlot` rule records exchanged by the option swap.
const NET_RULES_SLOTS: u32 = 0x0053_08b8;
const NET_RULES_WORD_STRIDE: u32 = 4;

/// `BENetworkInt_PackPlayerData` sources and output layout (`0xc44` bytes).
const PACK_HEADER_SRC: u32 = 0x0053_05b0;
const PACK_HEADER_BODY: u32 = 0x40;
const PACK_NET_TABLE: u32 = 0x0053_08d0;
const PACK_BLOB_SRC: u32 = 0x004a_6f38;
const PACK_MOVES_SRC: u32 = 0x004a_7778;
const PACK_TAG_SRC: u32 = 0x004a_7887;
const PACK_KEYS_SRC: u32 = 0x004a_788e;
const PACK_BLOB_COUNT: u32 = 0x20d;
const PACK_MOVES_COUNT: u32 = 0x1a;
const PACK_KEYS_COUNT: u32 = 0x55;
const PACK_KEYS_ENTRY: u32 = 6;

const OUT_ME: u32 = 0x4c;
const OUT_CHARS: u32 = 0x68;
const OUT_CHAR_ID: u32 = 0x110;
const OUT_TAG: u32 = 0x111;
const OUT_KEYS: u32 = 0x118;
const OUT_BLOB: u32 = 0x316;
const OUT_MOVES: u32 = 0xb4c;
const OUT_T0: u32 = 0xc1c;
const OUT_T1: u32 = 0xc28;
const OUT_PAIR: u32 = 0xc34;
const OUT_GLOBAL_A: u32 = 0xc3c;
const OUT_GLOBAL_B: u32 = 0xc40;

const PACK_HEADER_UNALIGNED_HEAD: u32 = 0x0014_e310;
const PACK_HEADER_ALIGNED_HEAD: u32 = 0x0014_e374;
const PACK_CHARS_LOOP_HEAD: u32 = 0x0014_e3c8;
const PACK_BLOB_LOOP_HEAD: u32 = 0x0014_e4d0;
const PACK_MOVES_LOOP_HEAD: u32 = 0x0014_e518;
const PACK_KEYS_LOOP_HEAD: u32 = 0x0014_e590;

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

/// Store the 4 bytes at unaligned `a` (the old `swl a+3` / `swr a` pair), preserving the bytes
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

/// Copy one `0x1c`-byte player entry the way the old `ldl`/`ldr`/`sdl`/`sdr` plus `lw`/`sw`
/// sequence does (three unaligned doublewords loaded before the stores, then the word).
fn copy_player_entry(c: &mut Cpu, src: u32, dst: u32) {
    let w0 = Addr(src).read_u64_unaligned(c);
    let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let w2 = Addr(src.wrapping_add(0x10)).read_u64_unaligned(c);
    let w3 = c.lw(src.wrapping_add(0x18));
    Addr(dst).write_u64_unaligned(c, w0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(dst.wrapping_add(0x10)).write_u64_unaligned(c, w2);
    c.sw(dst.wrapping_add(0x18), w3);
}

/// The fixed aligned `0x4b0`-byte option-block copy (`0x4a0` body in `0x20` chunks then the
/// 0x10-byte tail). Both option blocks are 8-aligned, so the old generic copy always took its
/// aligned `ld`/`sd` loop. Returns the old body's final `v0`: the 8-byte tail loaded into
/// register 2 (`v0`) by the tail `ldl`/`ldr` pair.
fn copy_options(c: &mut Cpu, dst: u32, src: u32, head: u32) -> u64 {
    let end = src.wrapping_add(NET_OPTIONS_BODY);
    let mut s = src;
    let mut d = dst;
    loop {
        let w0 = c.bus.read64(s);
        let w1 = c.bus.read64(s.wrapping_add(8));
        let w2 = c.bus.read64(s.wrapping_add(0x10));
        let w3 = c.bus.read64(s.wrapping_add(0x18));
        c.bus.write64(d, w0);
        c.bus.write64(d.wrapping_add(8), w1);
        c.bus.write64(d.wrapping_add(0x10), w2);
        c.bus.write64(d.wrapping_add(0x18), w3);
        s = s.wrapping_add(NET_OPTIONS_CHUNK);
        let more = s != end;
        d = d.wrapping_add(NET_OPTIONS_CHUNK);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
    let tail = Addr(s).read_u64_unaligned(c);
    let tail2 = Addr(s.wrapping_add(8)).read_u64_unaligned(c);
    Addr(d).write_u64_unaligned(c, tail);
    Addr(d.wrapping_add(8)).write_u64_unaligned(c, tail2);
    tail
}

/// Call the BE interface's vtable slot 2 (`vt+0x10` delta, `vt+0x14` function) with the adjusted
/// `this`, after reading the interface's vtable at `+0xc`.
fn call_be_interface_purge(c: &mut Cpu, iface: u32) -> R<u64> {
    let vt = c.lw(iface.wrapping_add(IFACE_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(0x10)) as u32;
    let func = c.lw(vt.wrapping_add(0x14)) as u32;
    let this = sx(iface.wrapping_add(delta));
    call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- BENetworkInt_GetInstance (0x14e0e0). ------------------------------------------------------

/// `BENetworkInt* BENetworkInt_GetInstance(void)` (0x14e0e0): lazily allocate the `0x10`-byte
/// network interface singleton (`cMemMan_alloc(0x10, "BENetInt", 0, 0)`), store its active word
/// `0` at `+8` and vtable at `+0xc`, and return the singleton (sign-extended `lw` of the slot).
pub fn be_network_int_get_instance(c: &mut Cpu) -> R<u64> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(GP_NETWORK_INSTANCE);
    let cached = c.lw(slot);
    if cached == 0 {
        let obj_full = call_full(
            c,
            MEM_MAN_ALLOC,
            [
                IFACE_SIZE as u64,
                sx(NETWORK_INSTANCE_TAG),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let obj = obj_full as u32;
        c.sw(obj.wrapping_add(IFACE_ACTIVE), 0);
        c.sw(obj.wrapping_add(IFACE_VTABLE), sx(NETWORK_INSTANCE_VTABLE));
        c.sw(slot, obj_full);
    }
    Ok(c.lw(slot))
}

// --- BENetworkInt_Commit (0x14e130). -----------------------------------------------------------

/// `void* BENetworkInt_Commit()` (0x14e130; `cBENetworkInterface_submit`): copy the live
/// network-option block (`0x534b30`) over the committed one (`0x535088`). Leaves the 8-byte
/// tail at `0x534fd0` (loaded into `v0` by the old tail `ldl`/`ldr`) in `v0`.
pub fn be_network_int_commit(c: &mut Cpu) -> u64 {
    copy_options(
        c,
        NET_OPTIONS_COMMITTED,
        NET_OPTIONS_LIVE,
        NET_OPTIONS_LOOP_HEAD,
    )
}

// --- BENetworkInt_Reset (0x14e1f8). ------------------------------------------------------------

/// `void* BENetworkInt_Reset()` (0x14e1f8; `cBENetworkInterface_discard`): copy the committed
/// network-option block (`0x535088`) back over the live one (`0x534b30`). Leaves the 8-byte
/// tail at `0x535528` (loaded into `v0` by the old tail `ldl`/`ldr`) in `v0`.
pub fn be_network_int_reset(c: &mut Cpu) -> u64 {
    copy_options(
        c,
        NET_OPTIONS_LIVE,
        NET_OPTIONS_COMMITTED,
        NET_OPTIONS_RESET_LOOP_HEAD,
    )
}

// --- BE_CopyProfile (0x14e9c0). ----------------------------------------------------------------

/// `void BE_CopyProfile(void* self, int srcIndex, int dstIndex)` (0x14e9c0;
/// `cBENetworkInterface_copyProfile`): copy one `sBEPlayerData` record from index `src` in
/// `a1` to index `dst` in `a2` (stride `0x9b50`, base `0x4a6ca8`) through
/// `BE_CopyProfileCharacters(dstRecord, srcRecord)`. Leaves the callee's whole `v0`.
pub fn be_copy_profile(c: &mut Cpu, src_index: u32, dst_index: u32) -> R<u64> {
    let src = PROFILE_BASE.wrapping_add(src_index.wrapping_mul(PROFILE_STRIDE));
    let dst = PROFILE_BASE.wrapping_add(dst_index.wrapping_mul(PROFILE_STRIDE));
    call_full(
        c,
        BE_COPY_PROFILE_CHARACTERS,
        [sx(dst), sx(src), 0, 0, 0, 0, 0, 0],
    )
}

// --- BE_PrepareNetProfiles (0x14e9f8). --------------------------------------------------------

/// `void BE_PrepareNetProfiles(void* self)` (0x14e9f8; `cBENetworkInterface_preInitBE`): reset
/// the profile characters, copy the current profile into slot 1 (and mirror player entry 0
/// into entry 1) when no net profile is present (`0x534b38 == 0`), then refresh the player
/// flags through `BEOptionInt_SwapPlayerFlags(self)`.
pub fn be_prepare_net_profiles(c: &mut Cpu, this: u64) -> R<()> {
    let _ = call_full(
        c,
        BE_RESET_PROFILE_CHARACTERS,
        [sx(BE_RESET_PROFILE_CHARACTERS_ARG), 0, 0, 0, 0, 0, 0, 0],
    )?;
    if c.lw(BE_NET_PROFILE_READY) == 0 {
        copy_player_entry(
            c,
            BE_PLAYER_ENTRIES,
            BE_PLAYER_ENTRIES.wrapping_add(BE_PLAYER_ENTRY_STRIDE),
        );
        let _ = call_full(c, BE_COPY_PROFILE, [this, 0, 1, 0, 0, 0, 0, 0])?;
    }
    let _ = call_full(
        c,
        BE_OPTION_INT_SWAP_PLAYER_FLAGS,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- BE_ResetNetInterfaces (0x14ea90). --------------------------------------------------------

/// `void BE_ResetNetInterfaces(void* self)` (0x14ea90; `cBENetworkInterface_postInitBE`): let
/// the BE interfaces 3 and 12 run vtable slot 2 (`this = iface + delta`), then refresh the
/// player flags with `BEOptionInt_SwapPlayerFlags(self)`.
pub fn be_reset_net_interfaces(c: &mut Cpu, this: u64) -> R<()> {
    let _ = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let library = c.g[V0][0];
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [library, 3, 0, 0, 0, 0, 0, 0])?;
    let iface = c.g[V0][0] as u32;
    let _ = call_be_interface_purge(c, iface)?;

    let _ = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let library = c.g[V0][0];
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [library, 0xc, 0, 0, 0, 0, 0, 0])?;
    let iface = c.g[V0][0] as u32;
    let _ = call_be_interface_purge(c, iface)?;

    let _ = call_full(
        c,
        BE_OPTION_INT_SWAP_PLAYER_FLAGS,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- BEOptionInt_SwapPlayerFlags (0x14eb08). --------------------------------------------------

/// `void BEOptionInt_SwapPlayerFlags(void)` (0x14eb08; `cBENetworkInterface_swapBraggingRecords`):
/// exchange the two packed `sNetSlot` records at `0x5308b8`: words `1 <-> 4` and `2 <-> 5`
/// swap, and words 0 and 3 swap bits 0 and 3 (`m0`/`m3` are the first and fourth words). Leaves
/// the sign-extended old word 1 in `v0`.
pub fn beoption_int_swap_player_flags(c: &mut Cpu) -> u32 {
    let m0 = c.bus.read32(NET_RULES_SLOTS);
    let m1 = c
        .bus
        .read32(NET_RULES_SLOTS.wrapping_add(NET_RULES_WORD_STRIDE));
    let m2 = c
        .bus
        .read32(NET_RULES_SLOTS.wrapping_add(2 * NET_RULES_WORD_STRIDE));
    let m3 = c
        .bus
        .read32(NET_RULES_SLOTS.wrapping_add(3 * NET_RULES_WORD_STRIDE));
    let m4 = c
        .bus
        .read32(NET_RULES_SLOTS.wrapping_add(4 * NET_RULES_WORD_STRIDE));
    let m5 = c
        .bus
        .read32(NET_RULES_SLOTS.wrapping_add(5 * NET_RULES_WORD_STRIDE));
    let new0 = (m0 & 0xffff_fff6) | (m3 & 0x9);
    let new3 = (m3 & 0xffff_fff6) | (m0 & 0x9);
    c.bus.write32(NET_RULES_SLOTS, new0);
    c.bus
        .write32(NET_RULES_SLOTS.wrapping_add(4 * NET_RULES_WORD_STRIDE), m1);
    c.bus
        .write32(NET_RULES_SLOTS.wrapping_add(2 * NET_RULES_WORD_STRIDE), m5);
    c.bus
        .write32(NET_RULES_SLOTS.wrapping_add(NET_RULES_WORD_STRIDE), m4);
    c.bus
        .write32(NET_RULES_SLOTS.wrapping_add(5 * NET_RULES_WORD_STRIDE), m2);
    c.bus.write32(
        NET_RULES_SLOTS.wrapping_add(3 * NET_RULES_WORD_STRIDE),
        new3,
    );
    // The old body's last v0 write is `lw(sp+4)`, the sign-extended word 1.
    m1
}

// --- BE_SetNetString534fc8 (0x14ebb8). --------------------------------------------------------

/// `void BE_SetNetString534fc8(const char* src)` (0x14ebb8;
/// `cBENetworkInterface_setOpponentName`): `strcpy(0x534fc8, src)`, cut to the room there.
pub fn be_set_net_string_534fc8(c: &mut Cpu, src: u64) -> R<()> {
    set_net_string(c, NET_STRING_534FC8, src)
}

/// The original copies a name of any length, and the name comes from the server.
fn set_net_string(c: &mut Cpu, dst: u32, src: u64) -> R<()> {
    let from = src as u32;
    if (0..NET_STRING_SIZE).any(|i| c.lbu(from.wrapping_add(i)) == 0) {
        let _ = call_full(c, STRLEN_AND_STRCPY, [sx(dst), src, 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    }
    let last = NET_STRING_SIZE - 1;
    for i in 0..last {
        let byte = c.lbu(from.wrapping_add(i));
        c.sb(dst + i, byte);
    }
    c.sb(dst + last, 0);
    c.g[V0][0] = sx(dst);
    Ok(())
}

// --- BE_SetNetString534fb8 (0x14ebd8). --------------------------------------------------------

/// `void BE_SetNetString534fb8(const char* src)` (0x14ebd8;
/// `cBENetworkInterface_setMyName`): `strcpy(0x534fb8, src)`, cut to the room there.
pub fn be_set_net_string_534fb8(c: &mut Cpu, src: u64) -> R<()> {
    set_net_string(c, NET_STRING_534FB8, src)
}

// --- BE_BackupPlayerSetup (0x14ebf8). ---------------------------------------------------------

/// `void BE_BackupPlayerSetup(int idx)` (0x14ebf8; `cBENetworkInterface_backupCharProfile`):
/// back up profile `idx`'s character (`BE_BackupCharacter(&D_004A6CA8[idx],
/// D_00535B20[idx].charID)`), then copy the six `0x1c`-byte player entries from `0x535b20` to
/// `0x534a88`. Returns the old body's final `v0` (0, the false loop comparison).
pub fn be_backup_player_setup(c: &mut Cpu, idx: u32) -> R<u32> {
    let entry = BE_PLAYER_ENTRIES.wrapping_add(idx.wrapping_mul(BE_PLAYER_ENTRY_STRIDE));
    let char_id = c.lb(entry.wrapping_add(BE_PLAYER_CHAR_ID));
    let rec = PROFILE_BASE.wrapping_add(idx.wrapping_mul(PROFILE_STRIDE));
    let _ = call_full(c, BE_BACKUP_CHARACTER, [sx(rec), char_id, 0, 0, 0, 0, 0, 0])?;

    let mut src = BE_PLAYER_ENTRIES;
    let mut dst = BE_PLAYER_BACKUP;
    loop {
        copy_player_entry(c, src, dst);
        let next_dst = dst.wrapping_add(BE_PLAYER_ENTRY_STRIDE);
        let more = (sx(next_dst) as i64) < (sx(BE_PLAYER_BACKUP_END) as i64);
        src = src.wrapping_add(BE_PLAYER_ENTRY_STRIDE);
        dst = next_dst;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, BE_BACKUP_LOOP_HEAD);
        }
    }
    Ok(0)
}

// --- BE_RestorePlayerSetup (0x14eca0). --------------------------------------------------------

/// `void BE_RestorePlayerSetup(int idx)` (0x14eca0; `cBENetworkInterface_restoreCharProfile`):
/// restore profile `idx`'s character (`BE_RestoreCharacter(&D_004A6CA8[idx])`), mirror player
/// entry 0 from entry 1 when no net profile exists (`0x534b38 == 0`), copy entries 1..5 from
/// `0x534a88` to `0x535b20`, then run vtable slot 2 of BE interfaces 1 and 6.
pub fn be_restore_player_setup(c: &mut Cpu, idx: u32) -> R<()> {
    let rec = PROFILE_BASE.wrapping_add(idx.wrapping_mul(PROFILE_STRIDE));
    let _ = call_full(c, BE_RESTORE_CHARACTER, [sx(rec), 0, 0, 0, 0, 0, 0, 0])?;
    if c.lw(BE_NET_PROFILE_READY) == 0 {
        copy_player_entry(
            c,
            BE_PLAYER_ENTRIES.wrapping_add(BE_PLAYER_ENTRY_STRIDE),
            BE_PLAYER_ENTRIES,
        );
    }

    let mut src = BE_PLAYER_BACKUP.wrapping_add(BE_PLAYER_ENTRY_STRIDE);
    let mut dst = BE_PLAYER_ENTRIES.wrapping_add(BE_PLAYER_ENTRY_STRIDE);
    let end = BE_PLAYER_ENTRIES.wrapping_add(BE_PLAYER_COUNT * BE_PLAYER_ENTRY_STRIDE);
    loop {
        copy_player_entry(c, src, dst);
        let next_dst = dst.wrapping_add(BE_PLAYER_ENTRY_STRIDE);
        let more = (sx(next_dst) as i64) < (sx(end) as i64);
        src = src.wrapping_add(BE_PLAYER_ENTRY_STRIDE);
        dst = next_dst;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, BE_RESTORE_COPY_LOOP_HEAD);
        }
    }

    let _ = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let library = c.g[V0][0];
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [library, 1, 0, 0, 0, 0, 0, 0])?;
    let iface = c.g[V0][0] as u32;
    let _ = call_be_interface_purge(c, iface)?;

    let _ = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let library = c.g[V0][0];
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [library, 6, 0, 0, 0, 0, 0, 0])?;
    let iface = c.g[V0][0] as u32;
    let _ = call_be_interface_purge(c, iface)?;
    Ok(())
}

// --- BE_GetCharDBInterface (0x14edd8). --------------------------------------------------------

/// `cBENetworkInterface* BE_GetCharDBInterface(void)` (0x14edd8): lazily allocate the
/// character-database network interface (`0x10` bytes, type-info `0x45a280`, vtable `0x45ad38`)
/// into `gp-0x1ee8` and return it.
pub fn be_get_char_db_interface(c: &mut Cpu) -> R<u64> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(GP_CHAR_DB_INSTANCE);
    let cached = c.lw(slot);
    if cached == 0 {
        let obj_full = call_full(
            c,
            MEM_MAN_ALLOC,
            [
                IFACE_SIZE as u64,
                sx(CHAR_DB_INTERFACE_TAG),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let obj = obj_full as u32;
        c.sw(obj.wrapping_add(IFACE_ACTIVE), 0);
        c.sw(obj.wrapping_add(IFACE_VTABLE), sx(CHAR_DB_INTERFACE_VTABLE));
        c.sw(slot, obj_full);
    }
    Ok(c.lw(slot))
}

// --- BE_GetRiderCharName (0x14ee28). ----------------------------------------------------------

/// `char* BE_GetRiderCharName(void* self, int rider)` (0x14ee28;
/// `cBECharacterInterface_getName`): the name at `0x530970 + character * 0x88`, where
/// `character = BE_GetRiderCharacter(rider)`.
pub fn be_get_rider_char_name(c: &mut Cpu, rider: u64) -> R<u32> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])? as u32;
    Ok(CHARACTER_DB.wrapping_add(character.wrapping_mul(CHARACTER_RECORD)))
}

// --- BE_GetRiderDisplayName (0x14ee58). -------------------------------------------------------

/// `const char* BE_GetRiderDisplayName(void* self, int rider)` (0x14ee58;
/// `cBECharacterInterface_getShortName`): `character = BE_GetRiderCharacter(rider)`;
/// `index = BE_GetRiderAltCharacter(rider)`; indices `10..29` use the table at `0x43fa38`
/// (`base + (index << 3)`), otherwise `0x530990 + character * 0x88`.
pub fn be_get_rider_display_name(c: &mut Cpu, rider: u64) -> R<u32> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let index = call_full(c, BE_GET_RIDER_ALT_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])? as u32;
    if index.wrapping_sub(RIDER_ALT_FIRST) < RIDER_ALT_SPAN {
        Ok(RIDER_ALT_NAME_BASE.wrapping_add(index.wrapping_mul(8)))
    } else {
        Ok(RIDER_NAME_TABLE.wrapping_add(character.wrapping_mul(CHARACTER_RECORD)))
    }
}

// --- BE_GetRiderCharDBFlag14 (0x14ef70). ------------------------------------------------------

/// `bool BE_GetRiderCharDBFlag14(int rider)` (0x14ef70;
/// `cBECharacterInterface_getIsGoofyFoot`): whether the word at `+0x44` of the rider's
/// character record is nonzero (the old unsigned 64-bit compare on its sign-extended `lw`).
pub fn be_get_rider_char_db_flag14(c: &mut Cpu, rider: u64) -> R<u32> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let record = CHARACTER_DB.wrapping_add(character.wrapping_mul(CHARACTER_RECORD));
    let word = c.lw(record.wrapping_add(CHARACTER_FLAG14));
    Ok((0u64 < word) as u32)
}

// --- BENetworkInt_DestroyInstance (0x15c250). -------------------------------------------------

/// `void BENetworkInt_DestroyInstance(void)` (0x15c250;
/// `cBENetworkInterface_purgeInterface`): `__builtin_delete` the singleton at
/// `gp-0x1eec` and clear the global.
pub fn be_network_int_destroy_instance(c: &mut Cpu) -> R<()> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(GP_NETWORK_INSTANCE);
    let instance = c.lw(slot);
    let _ = call_full(c, BUILTIN_DELETE, [instance, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(slot, 0);
    Ok(())
}

// --- BENetworkInt_GetSyncDataSize (0x14e2c0). -------------------------------------------------

/// `int BENetworkInt_GetSyncDataSize(void)` (0x14e2c0): the network sync block is always
/// `0xc44` bytes.
pub fn be_network_int_get_sync_data_size() -> u32 {
    0xc44
}

// --- BE_GetRiderCharDBEntry (0x14ef00). -------------------------------------------------------

/// `char* BE_GetRiderCharDBEntry(int rider)` (0x14ef00; `cBECharacterInterface_getNickName`):
/// the record at `0x5309a0 + character * 0x88`, where `character = BE_GetRiderCharacter(rider)`.
pub fn be_get_rider_char_db_entry(c: &mut Cpu, rider: u64) -> R<u32> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])? as u32;
    Ok(CHARACTER_DB_ENTRY.wrapping_add(character.wrapping_mul(CHARACTER_RECORD)))
}

// --- BENetworkInt_PackPlayerData (0x14e2c8). --------------------------------------------------

/// `void BENetworkInt_PackPlayerData(NetPlayerData* out, int player)` (0x14e2c8;
/// `cBENetworkInterface_getSyncData`): fill the `0xc44`-byte sync packet with the two GP
/// globals, the `0x4c`-byte header from `0x5305b0`, the six player entries (`0x68`), player
/// entry `player` (`0x4c`), its signed char id (`0x110`), pair/trip records (`0xc1c`), the tag
/// (`0x111`) and key table (`0x118`), the `0x20d`-word profile blob (`0x316`), the `0x1a`
/// doubleword moves (`0xb4c`), and the two GP globals (`0xc3c`/`0xc40`). Returns the old
/// body's final `v0` (the sign-extended tag source address).
pub fn be_network_int_pack_player_data(c: &mut Cpu, player: u32, out: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    let global_a = c.lw(gp.wrapping_sub(GP_PACK_A));
    let global_b = c.lw(gp.wrapping_sub(GP_PACK_B));
    c.sw(out.wrapping_add(OUT_GLOBAL_A), global_a);
    c.sw(out.wrapping_add(OUT_GLOBAL_B), global_b);

    // Header: 0x40 bytes in two 0x20 chunks (aligned ld/sd or unaligned pair semantics),
    // then an 8-byte and a 4-byte tail.
    let aligned = ((out | PACK_HEADER_SRC) & 7) == 0;
    let header_end = PACK_HEADER_SRC.wrapping_add(PACK_HEADER_BODY);
    let mut src = PACK_HEADER_SRC;
    let mut dst = out;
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
            if src == header_end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PACK_HEADER_ALIGNED_HEAD);
            }
        }
    } else {
        loop {
            let w0 = Addr(src).read_u64_unaligned(c);
            let w1 = Addr(src.wrapping_add(0x08)).read_u64_unaligned(c);
            let w2 = Addr(src.wrapping_add(0x10)).read_u64_unaligned(c);
            let w3 = Addr(src.wrapping_add(0x18)).read_u64_unaligned(c);
            Addr(dst).write_u64_unaligned(c, w0);
            Addr(dst.wrapping_add(0x08)).write_u64_unaligned(c, w1);
            Addr(dst.wrapping_add(0x10)).write_u64_unaligned(c, w2);
            Addr(dst.wrapping_add(0x18)).write_u64_unaligned(c, w3);
            src = src.wrapping_add(0x20);
            dst = dst.wrapping_add(0x20);
            if src == header_end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PACK_HEADER_UNALIGNED_HEAD);
            }
        }
    }
    let head_tail = Addr(PACK_HEADER_SRC.wrapping_add(PACK_HEADER_BODY)).read_u64_unaligned(c);
    let head_last = c
        .bus
        .read32(PACK_HEADER_SRC.wrapping_add(PACK_HEADER_BODY + 8));
    Addr(dst).write_u64_unaligned(c, head_tail);
    c.bus.write32(dst.wrapping_add(8), head_last);

    // Six player entries at out+0x68.
    let mut src = BE_PLAYER_ENTRIES;
    let mut dst = out.wrapping_add(OUT_CHARS);
    let chars_end = BE_PLAYER_ENTRIES.wrapping_add(BE_PLAYER_COUNT * BE_PLAYER_ENTRY_STRIDE);
    loop {
        let w0 = Addr(src).read_u64_unaligned(c);
        let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
        let w2 = Addr(src.wrapping_add(0x10)).read_u64_unaligned(c);
        let w3 = c.lw(src.wrapping_add(0x18));
        Addr(dst).write_u64_unaligned(c, w0);
        Addr(dst.wrapping_add(8)).write_u64_unaligned(c, w1);
        Addr(dst.wrapping_add(0x10)).write_u64_unaligned(c, w2);
        c.sw(dst.wrapping_add(0x18), w3);
        src = src.wrapping_add(BE_PLAYER_ENTRY_STRIDE);
        let more = (sx(src) as i64) < (sx(chars_end) as i64);
        dst = dst.wrapping_add(BE_PLAYER_ENTRY_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, PACK_CHARS_LOOP_HEAD);
        }
    }

    // This player's entry at out+0x4c and signed char id at out+0x110.
    let entry = BE_PLAYER_ENTRIES.wrapping_add(player.wrapping_mul(BE_PLAYER_ENTRY_STRIDE));
    let me0 = Addr(entry).read_u64_unaligned(c);
    let me1 = Addr(entry.wrapping_add(8)).read_u64_unaligned(c);
    let me2 = Addr(entry.wrapping_add(0x10)).read_u64_unaligned(c);
    let me3 = c.lw(entry.wrapping_add(0x18));
    Addr(out.wrapping_add(OUT_ME)).write_u64_unaligned(c, me0);
    Addr(out.wrapping_add(OUT_ME + 8)).write_u64_unaligned(c, me1);
    Addr(out.wrapping_add(OUT_ME + 0x10)).write_u64_unaligned(c, me2);
    c.sw(out.wrapping_add(OUT_ME + 0x18), me3);
    let char_id = c.lb(entry.wrapping_add(BE_PLAYER_CHAR_ID)) as i8;
    c.sb(out.wrapping_add(OUT_CHAR_ID), char_id as u64);

    // Pair, t0 and t1 records (D_005308D0, -0x18 and -0xC).
    let pair = Addr(PACK_NET_TABLE).read_u64_unaligned(c);
    Addr(out.wrapping_add(OUT_PAIR)).write_u64_unaligned(c, pair);
    let t0_a = Addr(PACK_NET_TABLE.wrapping_sub(0x18)).read_u64_unaligned(c);
    let t0_b = c.lw(PACK_NET_TABLE.wrapping_sub(0x10));
    Addr(out.wrapping_add(OUT_T0)).write_u64_unaligned(c, t0_a);
    c.sw(out.wrapping_add(OUT_T0 + 8), t0_b);
    let t1_a = Addr(PACK_NET_TABLE.wrapping_sub(0xc)).read_u64_unaligned(c);
    let t1_b = c.lw(PACK_NET_TABLE.wrapping_sub(4));
    Addr(out.wrapping_add(OUT_T1)).write_u64_unaligned(c, t1_a);
    c.sw(out.wrapping_add(OUT_T1 + 8), t1_b);

    let offset = player
        .wrapping_mul(PROFILE_STRIDE)
        .wrapping_add((char_id as i32 as u32).wrapping_mul(CHARACTER_STRIDE));

    // Blob: 0x20d four-byte unaligned copies.
    let mut src = PACK_BLOB_SRC.wrapping_add(offset);
    let mut dst = out.wrapping_add(OUT_BLOB);
    let mut remaining: i32 = (PACK_BLOB_COUNT - 1) as i32;
    loop {
        let w = load32_unaligned(c, src);
        store32_unaligned(c, dst, w);
        remaining = remaining.wrapping_sub(1);
        let more = remaining >= 0;
        dst = dst.wrapping_add(4);
        src = src.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, PACK_BLOB_LOOP_HEAD);
        }
    }

    // Moves: 0x1a unaligned doubleword copies.
    let mut src = PACK_MOVES_SRC.wrapping_add(offset);
    let mut dst = out.wrapping_add(OUT_MOVES);
    let mut remaining: i32 = (PACK_MOVES_COUNT - 1) as i32;
    loop {
        let w = Addr(src).read_u64_unaligned(c);
        Addr(dst).write_u64_unaligned(c, w);
        remaining = remaining.wrapping_sub(1);
        let more = remaining >= 0;
        dst = dst.wrapping_add(8);
        src = src.wrapping_add(8);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, PACK_MOVES_LOOP_HEAD);
        }
    }

    // Tag: four-byte unaligned word plus three bytes at out+0x111.
    let tag_src = PACK_TAG_SRC.wrapping_add(offset);
    let tag_word = load32_unaligned(c, tag_src);
    let tag_b0 = c.bus.read8(tag_src.wrapping_add(4));
    let tag_b1 = c.bus.read8(tag_src.wrapping_add(5));
    let tag_b2 = c.bus.read8(tag_src.wrapping_add(6));
    store32_unaligned(c, out.wrapping_add(OUT_TAG), tag_word);
    c.bus.write8(out.wrapping_add(OUT_TAG + 4), tag_b0);
    c.bus.write8(out.wrapping_add(OUT_TAG + 5), tag_b1);
    c.bus.write8(out.wrapping_add(OUT_TAG + 6), tag_b2);

    // Keys: 0x55 entries of four bytes plus one halfword at out+0x118.
    let mut src = PACK_KEYS_SRC.wrapping_add(offset);
    let mut dst = out.wrapping_add(OUT_KEYS);
    let mut remaining: i32 = (PACK_KEYS_COUNT - 1) as i32;
    loop {
        let w = load32_unaligned(c, src);
        let h = c.bus.read16(src.wrapping_add(4));
        store32_unaligned(c, dst, w);
        c.bus.write16(dst.wrapping_add(4), h);
        remaining = remaining.wrapping_sub(1);
        let more = remaining >= 0;
        dst = dst.wrapping_add(PACK_KEYS_ENTRY);
        src = src.wrapping_add(PACK_KEYS_ENTRY);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, PACK_KEYS_LOOP_HEAD);
        }
    }
    tag_src
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_u32_result(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if let Ok(()) = r {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_network_int_get_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_network_int_get_instance(c);
    done_u64(c, ra, r);
}

fn a_be_network_int_commit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_network_int_commit(c);
    done_u64(c, ra, Ok(v));
}

fn a_be_network_int_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_network_int_reset(c);
    done_u64(c, ra, Ok(v));
}

fn a_be_copy_profile(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let src_index = arg(c, 1);
    let dst_index = arg(c, 2);
    let r = be_copy_profile(c, src_index, dst_index);
    done_u64(c, ra, r);
}

fn a_be_prepare_net_profiles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = be_prepare_net_profiles(c, this);
    done_void(c, ra, r);
}

fn a_be_reset_net_interfaces(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = be_reset_net_interfaces(c, this);
    done_void(c, ra, r);
}

fn a_beoption_int_swap_player_flags(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = beoption_int_swap_player_flags(c);
    done_u32(c, ra, v);
}

fn a_be_set_net_string_534fc8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let src = arg64(c, 1);
    let r = be_set_net_string_534fc8(c, src);
    done_void(c, ra, r);
}

fn a_be_set_net_string_534fb8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let src = arg64(c, 1);
    let r = be_set_net_string_534fb8(c, src);
    done_void(c, ra, r);
}

fn a_be_backup_player_setup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let idx = arg(c, 1);
    let r = be_backup_player_setup(c, idx);
    done_u32_result(c, ra, r);
}

fn a_be_restore_player_setup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let idx = arg(c, 1);
    let r = be_restore_player_setup(c, idx);
    done_void(c, ra, r);
}

fn a_be_get_char_db_interface(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_get_char_db_interface(c);
    done_u64(c, ra, r);
}

fn a_be_get_rider_char_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let r = be_get_rider_char_name(c, rider);
    done_u32_result(c, ra, r);
}

fn a_be_get_rider_display_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let r = be_get_rider_display_name(c, rider);
    done_u32_result(c, ra, r);
}

fn a_be_get_rider_char_db_flag14(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let r = be_get_rider_char_db_flag14(c, rider);
    done_u32_result(c, ra, r);
}

fn a_be_network_int_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_network_int_destroy_instance(c);
    done_void(c, ra, r);
}

fn a_be_network_int_get_sync_data_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_network_int_get_sync_data_size();
    done_u32(c, ra, v);
}

fn a_be_get_rider_char_db_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let r = be_get_rider_char_db_entry(c, rider);
    done_u32_result(c, ra, r);
}

fn a_be_network_int_pack_player_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let player = arg(c, 1);
    let out = arg(c, 2);
    let v = be_network_int_pack_player_data(c, player, out);
    done_u32(c, ra, v);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_e0e0,
        a_be_network_int_get_instance,
        "BENetworkInt_GetInstance",
    ),
    (0x0014_e130, a_be_network_int_commit, "BENetworkInt_Commit"),
    (0x0014_e1f8, a_be_network_int_reset, "BENetworkInt_Reset"),
    (0x0014_e9c0, a_be_copy_profile, "BE_CopyProfile"),
    (
        0x0014_e9f8,
        a_be_prepare_net_profiles,
        "BE_PrepareNetProfiles",
    ),
    (
        0x0014_ea90,
        a_be_reset_net_interfaces,
        "BE_ResetNetInterfaces",
    ),
    (
        0x0014_eb08,
        a_beoption_int_swap_player_flags,
        "BEOptionInt_SwapPlayerFlags",
    ),
    (
        0x0014_ebb8,
        a_be_set_net_string_534fc8,
        "BE_SetNetString534fc8",
    ),
    (
        0x0014_ebd8,
        a_be_set_net_string_534fb8,
        "BE_SetNetString534fb8",
    ),
    (
        0x0014_ebf8,
        a_be_backup_player_setup,
        "BE_BackupPlayerSetup",
    ),
    (
        0x0014_eca0,
        a_be_restore_player_setup,
        "BE_RestorePlayerSetup",
    ),
    (
        0x0014_edd8,
        a_be_get_char_db_interface,
        "BE_GetCharDBInterface",
    ),
    (0x0014_ee28, a_be_get_rider_char_name, "BE_GetRiderCharName"),
    (
        0x0014_ee58,
        a_be_get_rider_display_name,
        "BE_GetRiderDisplayName",
    ),
    (
        0x0014_ef70,
        a_be_get_rider_char_db_flag14,
        "BE_GetRiderCharDBFlag14",
    ),
    (
        0x0015_c250,
        a_be_network_int_destroy_instance,
        "BENetworkInt_DestroyInstance",
    ),
    (
        0x0014_e2c0,
        a_be_network_int_get_sync_data_size,
        "BENetworkInt_GetSyncDataSize",
    ),
    (
        0x0014_ef00,
        a_be_get_rider_char_db_entry,
        "BE_GetRiderCharDBEntry",
    ),
    (
        0x0014_e2c8,
        a_be_network_int_pack_player_data,
        "BENetworkInt_PackPlayerData",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `beintnetwork`).
    const GATE: u32 = DATA + 0x30e0;
    const MAGIC: u32 = 0x5e23_000f;

    /// Private fixture range: DATA + 0xa80000 .. DATA + 0xac0000.
    const F: u32 = DATA + 0xa8_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_CALLS: u32 = CFG + 0x00;
    const CFG_UNWIND_CALL: u32 = CFG + 0x04;
    const CFG_ALLOC_RET: u32 = CFG + 0x08;
    const CFG_LIBRARY_RET: u32 = CFG + 0x10;
    const CFG_CHARACTER_RET: u32 = CFG + 0x18;
    const CFG_ALT_RET: u32 = CFG + 0x20;
    const CFG_EXTRA_RET: u32 = CFG + 0x28;
    const NEVER: u32 = u32::MAX;

    const ALLOC_OBJ: u32 = F + 0x4000;
    const LIB: u32 = F + 0x7000;
    const IFACE_TABLE: u32 = F + 0x5000;
    const IFACE1: u32 = F + 0x6000;
    const IFACE6: u32 = F + 0x6100;
    const IFACE3: u32 = F + 0x6200;
    const IFACE12: u32 = F + 0x6300;
    const VT1: u32 = F + 0x6400;
    const VT6: u32 = F + 0x6500;
    const VT3: u32 = F + 0x6600;
    const VT12: u32 = F + 0x6700;
    const OUT: u32 = F + 0x1_0000;

    /// Real implementation of BE interface vtable slot 2 (`cBENetworkInterface_purgeInterface`).
    const PURGE_INTERFACE: u32 = 0x0015_c250;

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

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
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

    /// Increment the shared fake-call counter; on the configured call index set `v0` to 0 and
    /// leave `pc` away from the caller's return address.
    fn fake_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND_CALL) {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_character),
                ssx3_ee::s01::f_0014a080__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_CHARACTER_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_alt_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_alt_character),
                ssx3_ee::s01::f_0014a0b0__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_ALT_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_be(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_be),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_LIBRARY_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        let id = c.g[A1][0] as u32;
        let ptr = if id < 16 {
            c.bus.read64(IFACE_TABLE.wrapping_add(id.wrapping_mul(8)))
        } else {
            0
        };
        c.g[V0][0] = ptr;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_copy_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_copy_profile),
                ssx3_ee::s01::f_0014e9c0__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ c.g[A1][0] ^ c.g[A2][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_swap(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_swap), ssx3_ee::s01::f_0014eb08__generated);
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reset_profile_characters(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_profile_characters),
                ssx3_ee::s01::f_001567b8__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_copy_profile_characters(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_copy_profile_characters),
                ssx3_ee::s01::f_00156858__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_EXTRA_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_backup_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_backup_character),
                ssx3_ee::s01::f_00156950__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_restore_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_restore_character),
                ssx3_ee::s01::f_00156988__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strcpy),
                ssx3_ee::s15::f_004166f4__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ c.g[A1][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_purge_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_purge_interface),
                ssx3_ee::s01::f_0015c250__generated,
            );
        }
        if fake_unwind(c) {
            return;
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A080),
                fake_get_character,
                prev_cell(fake_get_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A0B0),
                fake_get_alt_character,
                prev_cell(fake_get_alt_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_get_be,
                prev_cell(fake_get_be),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_get_interface,
                prev_cell(fake_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014E9C0),
                fake_copy_profile,
                prev_cell(fake_copy_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014EB08),
                fake_swap,
                prev_cell(fake_swap),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001567B8),
                fake_reset_profile_characters,
                prev_cell(fake_reset_profile_characters),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156858),
                fake_copy_profile_characters,
                prev_cell(fake_copy_profile_characters),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156950),
                fake_backup_character,
                prev_cell(fake_backup_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156988),
                fake_restore_character,
                prev_cell(fake_restore_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015C250),
                fake_purge_interface,
                prev_cell(fake_purge_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
        });
    }

    fn arm(c: &mut Cpu) {
        install_fakes();
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x20u32 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND_CALL, NEVER);
        arm(c);
        r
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

    fn edge_word(seed: u32, r: &mut Rng) -> u32 {
        match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x8000_0000,
            4 => 0x7fff_ffff,
            5 => 0x0000_0008,
            _ => r.next_u32(),
        }
    }

    // --- BENetworkInt_GetInstance. ------------------------------------------------------------
    // Branches: cached nonzero (no alloc call) and cached zero (alloc call, active/vtable
    // stores, global store); zero pointer returned by alloc with noncanonical high bits
    // (whole lane truncated/stored low word and returned via sign-extended lw); alloc unwind
    // (early return, no stores).

    pair!(
        old_get_instance,
        new_get_instance,
        ssx3_ee::s01::f_0014e0e0__generated,
        a_be_network_int_get_instance
    );

    #[test]
    fn be_network_int_get_instance_boundary() {
        fakes::boundary(old_get_instance, new_get_instance, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_e0e0);
            let slot = GAME_GP.wrapping_sub(GP_NETWORK_INSTANCE);
            fill(c, &mut r, ALLOC_OBJ, 0x20 / 4);
            put64(c, CFG_ALLOC_RET, high_bits(&mut r, seed) | ALLOC_OBJ as u64);
            let cached = if seed % 2 == 0 {
                0
            } else {
                match (seed / 2) % 4 {
                    0 => DATA + 0x7f_1230,
                    1 => 0x8000_1234,
                    2 => 0xffff_ffff,
                    _ => r.next_u32() | 1,
                }
            };
            put32(c, slot, cached);
            if cached == 0 && seed % 7 == 0 {
                put32(c, CFG_UNWIND_CALL, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENetworkInt_Commit. -----------------------------------------------------------------
    // Branches: straight-line aligned 0x4a0-byte body loop (37 chunks) plus 0x10-byte tail;
    // both option blocks are hardcoded 8-aligned, so the old unaligned branch is unreachable.
    // Not reached: event back-edge (60 Hz fixtures); unaligned source/dest branch.

    pair!(
        old_commit,
        new_commit,
        ssx3_ee::s01::f_0014e130__generated,
        a_be_network_int_commit
    );

    #[test]
    fn be_network_int_commit_boundary() {
        fakes::boundary_mapped(
            old_commit,
            new_commit,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_e130);
                fill(c, &mut r, 0x0053_4a00, 0x1000 / 4);
                put64(c, RESULT, r.next_u32() as u64);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BENetworkInt_Reset. ------------------------------------------------------------------
    // Branches: straight-line aligned 0x4a0-byte body loop (37 chunks) plus 0x10-byte tail;
    // both option blocks are hardcoded 8-aligned, so the old unaligned branch is unreachable.
    // Not reached: event back-edge (60 Hz fixtures); unaligned source/dest branch.

    pair!(
        old_reset,
        new_reset,
        ssx3_ee::s01::f_0014e1f8__generated,
        a_be_network_int_reset
    );

    #[test]
    fn be_network_int_reset_boundary() {
        fakes::boundary_mapped(
            old_reset,
            new_reset,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_e1f8);
                fill(c, &mut r, 0x0053_4a00, 0x1000 / 4);
                put64(c, RESULT, r.next_u32() as u64);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_CopyProfile. ----------------------------------------------------------------------
    // Branches: straight-line; source/destination indices from whole incoming a1/a2 lanes
    // (high garbage ignored by the signed 32-bit multiply), both record pointers sign-extended
    // in a0/a1, whole 64-bit callee result passed through, and an unwind out of the call.

    pair!(
        old_copy_profile,
        new_copy_profile,
        ssx3_ee::s01::f_0014e9c0__generated,
        a_be_copy_profile
    );

    #[test]
    fn be_copy_profile_boundary() {
        fakes::boundary(old_copy_profile, new_copy_profile, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_e9c0);
            put64(
                c,
                CFG_EXTRA_RET,
                match seed % 5 {
                    0 => 0,
                    1 => 0x1234_5678_9abc_def0,
                    2 => u64::MAX,
                    3 => 0xdead_beef_0000_0001,
                    _ => full64(&mut r),
                },
            );
            if seed % 6 == 5 {
                put32(c, CFG_UNWIND_CALL, 0);
            }
            let src = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => 5,
            };
            let dst = 1 + (seed % 5);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | src as u64;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | dst as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_PrepareNetProfiles. ---------------------------------------------------------------
    // Branches: reset-profile call; net profile ready zero (player-entry 0 <- 1 copy and
    // BE_CopyProfile(self, 0, 1)) and nonzero (skip); final swap call with whole self lane;
    // unwinds at each of the three call positions for both ready states.

    pair!(
        old_prepare_profiles,
        new_prepare_profiles,
        ssx3_ee::s01::f_0014e9f8__generated,
        a_be_prepare_net_profiles
    );

    #[test]
    fn be_prepare_net_profiles_boundary() {
        fakes::boundary(
            old_prepare_profiles,
            new_prepare_profiles,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_e9f8);
                fill(c, &mut r, 0x0053_5b00, 0x80 / 4);
                let have_net = (seed / 32) % 2 == 1;
                put32(
                    c,
                    0x0053_4b38,
                    if have_net {
                        if seed % 2 == 0 {
                            1
                        } else {
                            0x8000_0000
                        }
                    } else {
                        0
                    },
                );
                let unwind = match (seed / 8) % 4 {
                    0 => NEVER,
                    1 => 0,
                    2 => 1,
                    _ => 2,
                };
                put32(c, CFG_UNWIND_CALL, unwind);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BE_ResetNetInterfaces. ---------------------------------------------------------------
    // Branches: two GetInstance + GetInterface(id 3 / id 12) + vtable slot 2 virtual call
    // sequences with varied signed deltas, final swap with whole self lane, and unwinds at
    // each of the seven call positions.

    pair!(
        old_reset_net_interfaces,
        new_reset_net_interfaces,
        ssx3_ee::s01::f_0014ea90__generated,
        a_be_reset_net_interfaces
    );

    #[test]
    fn be_reset_net_interfaces_boundary() {
        fakes::boundary(
            old_reset_net_interfaces,
            new_reset_net_interfaces,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ea90);
                fill(c, &mut r, IFACE_TABLE, 0x80 / 4);
                put64(c, CFG_LIBRARY_RET, high_bits(&mut r, seed) | LIB as u64);
                put64(
                    c,
                    IFACE_TABLE + 8 * 3,
                    high_bits(&mut r, seed.wrapping_add(1)) | IFACE3 as u64,
                );
                put64(
                    c,
                    IFACE_TABLE + 8 * 12,
                    high_bits(&mut r, seed.wrapping_add(2)) | IFACE12 as u64,
                );
                for (iface, vt, salt) in [(IFACE3, VT3, 3u32), (IFACE12, VT12, 12u32)] {
                    fill(c, &mut r, iface, 0x40 / 4);
                    put32(c, iface.wrapping_add(IFACE_VTABLE), vt);
                    fill(c, &mut r, vt, 0x20 / 4);
                    let delta: u16 = match (seed / salt as u32) % 5 {
                        0 => 0,
                        1 => 8,
                        2 => (-8i16) as u16,
                        3 => 0x7ff8,
                        _ => (r.next_u32() as i16 as i32 & !3) as u16,
                    };
                    put16(c, vt.wrapping_add(0x10), delta);
                    put32(c, vt.wrapping_add(0x14), PURGE_INTERFACE);
                }
                let unwind = match (seed / 8) % 8 {
                    0 => NEVER,
                    n => n - 1,
                };
                put32(c, CFG_UNWIND_CALL, unwind);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BEOptionInt_SwapPlayerFlags. ---------------------------------------------------------
    // Branches: none (straight-line bit/word exchange); edge patterns of the six words exercise
    // the bit 0/3 exchange and the word 1<->4, 2<->5 swap; surrounding bytes stay unchanged.

    pair!(
        old_swap_player_flags,
        new_swap_player_flags,
        ssx3_ee::s01::f_0014eb08__generated,
        a_beoption_int_swap_player_flags
    );

    #[test]
    fn beoption_int_swap_player_flags_boundary() {
        fakes::boundary_mapped(
            old_swap_player_flags,
            new_swap_player_flags,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_eb08);
                fill(c, &mut r, NET_RULES_SLOTS - 0x20, 0x80 / 4);
                for i in 0..6u32 {
                    put32(
                        c,
                        NET_RULES_SLOTS.wrapping_add(i * NET_RULES_WORD_STRIDE),
                        edge_word(seed.wrapping_add(i), &mut r),
                    );
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_SetNetString534fc8 / BE_SetNetString534fb8. --------------------------------------
    // Branches: one strcpy call with the fixed destination in a0 and the whole incoming src
    // lane in a1 (including noncanonical high bits and zero), and an unwind out of the call.

    pair!(
        old_set_string_fc8,
        new_set_string_fc8,
        ssx3_ee::s01::f_0014ebb8__generated,
        a_be_set_net_string_534fc8
    );

    #[test]
    fn be_set_net_string_534fc8_boundary() {
        fakes::boundary(old_set_string_fc8, new_set_string_fc8, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_ebb8);
            put_name(c, F + 0x4000, seed % NET_STRING_SIZE);
            if seed % 6 == 5 {
                put32(c, CFG_UNWIND_CALL, 0);
            }
            let src = match seed % 5 {
                0 => 0,
                _ => high_bits(&mut r, seed) | (F + 0x4000) as u64,
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = src;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair!(
        old_set_string_fb8,
        new_set_string_fb8,
        ssx3_ee::s01::f_0014ebd8__generated,
        a_be_set_net_string_534fb8
    );

    #[test]
    fn be_set_net_string_534fb8_boundary() {
        fakes::boundary(old_set_string_fb8, new_set_string_fb8, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_ebd8);
            put_name(c, F + 0x4100, seed % NET_STRING_SIZE);
            if seed % 6 == 5 {
                put32(c, CFG_UNWIND_CALL, 0);
            }
            let src = match seed % 5 {
                0 => 0,
                _ => high_bits(&mut r, seed) | (F + 0x4100) as u64,
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = src;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// A name of `len` characters, its NUL, and other text after it.
    fn put_name(c: &mut Cpu, at: u32, len: u32) {
        for i in 0..len + 0x20 {
            put8(c, at + i, b'a' + (i % 26) as u8);
        }
        put8(c, at + len, 0);
    }

    // A name that is too long stops at the end of its field.
    #[test]
    fn be_set_net_string_stays_in_its_field() {
        for (set, dst) in [
            (
                a_be_set_net_string_534fc8 as fn(&mut Cpu),
                NET_STRING_534FC8,
            ),
            (a_be_set_net_string_534fb8, NET_STRING_534FB8),
        ] {
            // A high byte counts as well.
            for (len, first) in [(16, b'a'), (17, b'a'), (40, b'a'), (300, b'a'), (16, 0x80)] {
                let mut c = crate::difftest::fresh();
                prepare(&mut c, 0, 0);
                put_name(&mut c, F + 0x4000, len);
                for i in 0..len {
                    put8(&mut c, F + 0x4000 + i, first + (i % 26) as u8);
                }
                for i in 0..0x400 {
                    put8(&mut c, dst - 0x200 + i, 0xee);
                }
                c.g[A1][0] = sx(F + 0x4000);
                set(&mut c);
                let field: Vec<u8> = (0..0x400).map(|i| c.bus.read8(dst - 0x200 + i)).collect();
                let kept: Vec<u8> = (first..first + 15).chain([0]).collect();
                assert_eq!(field[0x200..0x210], kept);
                assert!(field[..0x200]
                    .iter()
                    .chain(&field[0x210..])
                    .all(|&b| b == 0xee));
                assert_eq!(c.g[V0][0], sx(dst));
                assert_eq!(c.bus.read32(CFG_CALLS), 0);
                assert_eq!(c.pc, c.g[RA][0] as u32);
            }
        }
    }

    // --- BE_BackupPlayerSetup. ----------------------------------------------------------------
    // Branches: BE_BackupCharacter call (signed char id from the selected entry, wrapping
    // record pointer), six-iteration 0x1c-byte copy loop from 0x535b20 to 0x534a88, and an
    // unwind out of the call.

    pair!(
        old_backup_player_setup,
        new_backup_player_setup,
        ssx3_ee::s01::f_0014ebf8__generated,
        a_be_backup_player_setup
    );

    #[test]
    fn be_backup_player_setup_boundary() {
        fakes::boundary(
            old_backup_player_setup,
            new_backup_player_setup,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ebf8);
                fill(c, &mut r, BE_PLAYER_BACKUP - 0x20, 0x100 / 4);
                fill(c, &mut r, BE_PLAYER_ENTRIES - 0x20, 0x140 / 4);
                for k in 0..7u32 {
                    let b =
                        [0u8, 1, 0x7f, 0x80, 0xff, 0x55, 0xaa][(k as usize + seed as usize) % 7];
                    put8(
                        c,
                        BE_PLAYER_ENTRIES
                            .wrapping_add(k * BE_PLAYER_ENTRY_STRIDE)
                            .wrapping_add(BE_PLAYER_CHAR_ID),
                        b,
                    );
                }
                if seed % 9 == 8 {
                    put32(c, CFG_UNWIND_CALL, 0);
                }
                let idx: u32 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 5,
                    3 => 6,
                    4 => 0xffff_ffff,
                    5 => 0x8000_0000,
                    6 => 0x4000_0000,
                    _ => 0x7fff_ffff,
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | idx as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BE_RestorePlayerSetup. ---------------------------------------------------------------
    // Branches: BE_RestoreCharacter call; net-profile-ready zero (entry 0 <- entry 1 copy) and
    // nonzero (skip); five-iteration copy loop from 0x534a88+0x1c to 0x535b20+0x1c; two
    // GetInstance/GetInterface(id 1, id 6)/virtual purge sequences with signed deltas; unwinds
    // at each of the seven call positions.

    pair!(
        old_restore_player_setup,
        new_restore_player_setup,
        ssx3_ee::s01::f_0014eca0__generated,
        a_be_restore_player_setup
    );

    #[test]
    fn be_restore_player_setup_boundary() {
        fakes::boundary(
            old_restore_player_setup,
            new_restore_player_setup,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_eca0);
                fill(c, &mut r, BE_PLAYER_BACKUP - 0x20, 0x140 / 4);
                fill(c, &mut r, BE_PLAYER_ENTRIES - 0x20, 0x160 / 4);
                let have_net = (seed / 32) % 2 == 1;
                put32(
                    c,
                    BE_NET_PROFILE_READY,
                    if have_net {
                        if seed % 2 == 0 {
                            1
                        } else {
                            0x8000_0000
                        }
                    } else {
                        0
                    },
                );
                fill(c, &mut r, IFACE_TABLE, 0x80 / 4);
                put64(c, CFG_LIBRARY_RET, high_bits(&mut r, seed) | LIB as u64);
                put64(
                    c,
                    IFACE_TABLE + 8 * 1,
                    high_bits(&mut r, seed.wrapping_add(1)) | IFACE1 as u64,
                );
                put64(
                    c,
                    IFACE_TABLE + 8 * 6,
                    high_bits(&mut r, seed.wrapping_add(2)) | IFACE6 as u64,
                );
                for (iface, vt, salt) in [(IFACE1, VT1, 1u32), (IFACE6, VT6, 6u32)] {
                    fill(c, &mut r, iface, 0x40 / 4);
                    put32(c, iface.wrapping_add(IFACE_VTABLE), vt);
                    fill(c, &mut r, vt, 0x20 / 4);
                    let delta: u16 = match (seed / salt as u32) % 5 {
                        0 => 0,
                        1 => 8,
                        2 => (-8i16) as u16,
                        3 => 0x7ff8,
                        _ => (r.next_u32() as i16 as i32 & !3) as u16,
                    };
                    put16(c, vt.wrapping_add(0x10), delta);
                    put32(c, vt.wrapping_add(0x14), PURGE_INTERFACE);
                }
                let unwind = match (seed / 8) % 8 {
                    0 => NEVER,
                    n => n - 1,
                };
                put32(c, CFG_UNWIND_CALL, unwind);
                let idx = (seed / 4) % 4;
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | idx as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BE_GetCharDBInterface. ---------------------------------------------------------------
    // Branches: cached nonzero (no alloc call) and cached zero (alloc call, active/vtable
    // stores, global store); noncanonical high bits on the alloc result; sign-extended cached
    // return; alloc unwind (early return, no stores).

    pair!(
        old_get_char_db_interface,
        new_get_char_db_interface,
        ssx3_ee::s01::f_0014edd8__generated,
        a_be_get_char_db_interface
    );

    #[test]
    fn be_get_char_db_interface_boundary() {
        fakes::boundary(
            old_get_char_db_interface,
            new_get_char_db_interface,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_edd8);
                let slot = GAME_GP.wrapping_sub(GP_CHAR_DB_INSTANCE);
                fill(c, &mut r, ALLOC_OBJ, 0x20 / 4);
                put64(c, CFG_ALLOC_RET, high_bits(&mut r, seed) | ALLOC_OBJ as u64);
                let cached = if seed % 2 == 0 {
                    0
                } else {
                    match (seed / 2) % 4 {
                        0 => DATA + 0x7f_3230,
                        1 => 0x8000_1234,
                        2 => 0xffff_ffff,
                        _ => r.next_u32() | 1,
                    }
                };
                put32(c, slot, cached);
                if cached == 0 && seed % 7 == 0 {
                    put32(c, CFG_UNWIND_CALL, 0);
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BE_GetRiderCharName. -----------------------------------------------------------------
    // Branches: BE_GetRiderCharacter call with the whole rider lane, signed/unsigned/wrapped
    // character answers (0, 1, 15, 0x7f, 0x80, 0xff, high-garbage noncanonical), the
    // 0x88-stride address sum, and an unwind out of the call.

    pair!(
        old_get_rider_char_name,
        new_get_rider_char_name,
        ssx3_ee::s01::f_0014ee28__generated,
        a_be_get_rider_char_name
    );

    #[test]
    fn be_get_rider_char_name_boundary() {
        fakes::boundary(
            old_get_rider_char_name,
            new_get_rider_char_name,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ee28);
                let ch = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 15,
                    3 => 0x7f,
                    4 => 0x80,
                    5 => 0xff,
                    _ => {
                        if seed % 2 == 0 {
                            0xdead_beef_0000_0000u64 | (r.next_u32() & 0xff) as u64
                        } else {
                            r.next_u32() as u64
                        }
                    }
                };
                put64(c, CFG_CHARACTER_RET, ch);
                if seed % 8 == 7 {
                    put32(c, CFG_UNWIND_CALL, 0);
                }
                c.g[A0][0] = full64(&mut r);
                {
                    let hi = high_bits(&mut r, seed);
                    c.g[A1][0] = hi | (r.next_u32() % 8) as u64;
                }
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BE_GetRiderDisplayName. --------------------------------------------------------------
    // Branches: both callees with the whole rider lane, in-range alternate index (10..29,
    // base 0x43fa38 + index*8) and out-of-range (9/30/-1/0x80000000/random, base
    // 0x530990 + character*0x88), and unwinds out of either call.

    pair!(
        old_get_rider_display_name,
        new_get_rider_display_name,
        ssx3_ee::s01::f_0014ee58__generated,
        a_be_get_rider_display_name
    );

    #[test]
    fn be_get_rider_display_name_boundary() {
        fakes::boundary(
            old_get_rider_display_name,
            new_get_rider_display_name,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ee58);
                let ch = match (seed / 3) % 6 {
                    0 => 0u64,
                    1 => 5,
                    2 => 15,
                    3 => 0x80,
                    4 => 0xff,
                    _ => {
                        let hi = high_bits(&mut r, seed / 2);
                        hi | r.next_u32() as u64
                    }
                };
                put64(c, CFG_CHARACTER_RET, ch);
                let alt_low: u32 = match (seed / 6) % 12 {
                    0 => 0,
                    1 => 9,
                    2 => 10,
                    3 => 15,
                    4 => 29,
                    5 => 30,
                    6 => 0xffff_ffff,
                    7 => 0x8000_0000,
                    8 => r.next_u32(),
                    _ => (10 + ((seed / 6) % 20)) as u32,
                };
                put64(c, CFG_ALT_RET, high_bits(&mut r, seed / 3) | alt_low as u64);
                let unwind = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    _ => NEVER,
                };
                put32(c, CFG_UNWIND_CALL, unwind);
                c.g[A0][0] = full64(&mut r);
                {
                    let hi = high_bits(&mut r, seed);
                    c.g[A1][0] = hi | (r.next_u32() % 8) as u64;
                }
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BE_GetRiderCharDBFlag14. -------------------------------------------------------------
    // Branches: the character call (all 16 record indices, noncanonical high bits ignored),
    // the +0x44 word zero (returns 0) versus nonzero positive/negative/extreme (returns 1),
    // and an unwind out of the call.

    pair!(
        old_get_rider_char_db_flag14,
        new_get_rider_char_db_flag14,
        ssx3_ee::s01::f_0014ef70__generated,
        a_be_get_rider_char_db_flag14
    );

    #[test]
    fn be_get_rider_char_db_flag14_boundary() {
        fakes::boundary(
            old_get_rider_char_db_flag14,
            new_get_rider_char_db_flag14,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ef70);
                fill(c, &mut r, CHARACTER_DB, 16 * CHARACTER_RECORD / 4);
                let ch = (seed / 4) % 16;
                put64(
                    c,
                    CFG_CHARACTER_RET,
                    high_bits(&mut r, seed / 3) | ch as u64,
                );
                let word = match seed % 10 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    4 => 0x7fff_ffff,
                    5 => 0x0001_0000,
                    _ => r.next_u32(),
                };
                put32(
                    c,
                    CHARACTER_DB
                        .wrapping_add(ch * CHARACTER_RECORD)
                        .wrapping_add(CHARACTER_FLAG14),
                    word,
                );
                if seed % 8 == 7 {
                    put32(c, CFG_UNWIND_CALL, 0);
                }
                c.g[A0][0] = full64(&mut r);
                {
                    let hi = high_bits(&mut r, seed);
                    c.g[A1][0] = hi | (r.next_u32() % 8) as u64;
                }
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BENetworkInt_DestroyInstance. -------------------------------------------------------
    // Branches: singleton pointer zero, fixture pointer, sign-extended negative/random low
    // word; delete call forwarded whole; global cleared after the call; unwind leaves it set.

    pair!(
        old_destroy_instance,
        new_destroy_instance,
        ssx3_ee::s01::f_0015c250__generated,
        a_be_network_int_destroy_instance
    );

    #[test]
    fn be_network_int_destroy_instance_boundary() {
        fakes::boundary(
            old_destroy_instance,
            new_destroy_instance,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_c250);
                let slot = GAME_GP.wrapping_sub(GP_NETWORK_INSTANCE);
                let value = match seed % 5 {
                    0 => 0,
                    1 => F + 0x2000,
                    2 => 0x8000_1234,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, slot, value);
                if seed % 5 == 4 {
                    put32(c, CFG_UNWIND_CALL, 0);
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BENetworkInt_GetSyncDataSize. -------------------------------------------------------
    // Straight line, no branches and no guest calls: returns 0xc44.

    pair!(
        old_get_sync_data_size,
        new_get_sync_data_size,
        ssx3_ee::s01::f_0014e2c0__generated,
        a_be_network_int_get_sync_data_size
    );

    #[test]
    fn be_network_int_get_sync_data_size_boundary() {
        fakes::boundary_mapped(
            old_get_sync_data_size,
            new_get_sync_data_size,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_e2c0);
                put64(c, RESULT, r.next_u32() as u64);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_GetRiderCharDBEntry. -------------------------------------------------------------
    // Branches: the character call with the whole rider lane, signed/unsigned/noncanonical
    // character answers, the 0x88-stride sum on base 0x5309a0, and an unwind out of the call.

    pair!(
        old_get_rider_char_db_entry,
        new_get_rider_char_db_entry,
        ssx3_ee::s01::f_0014ef00__generated,
        a_be_get_rider_char_db_entry
    );

    #[test]
    fn be_get_rider_char_db_entry_boundary() {
        fakes::boundary(
            old_get_rider_char_db_entry,
            new_get_rider_char_db_entry,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ef00);
                let ch = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 15,
                    3 => 0x7f,
                    4 => 0x80,
                    5 => 0xff,
                    _ => {
                        if seed % 2 == 0 {
                            0xdead_beef_0000_0000u64 | (r.next_u32() & 0xff) as u64
                        } else {
                            r.next_u32() as u64
                        }
                    }
                };
                put64(c, CFG_CHARACTER_RET, ch);
                if seed % 8 == 7 {
                    put32(c, CFG_UNWIND_CALL, 0);
                }
                c.g[A0][0] = full64(&mut r);
                {
                    let hi = high_bits(&mut r, seed);
                    c.g[A1][0] = hi | (r.next_u32() % 8) as u64;
                }
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BENetworkInt_PackPlayerData. --------------------------------------------------------
    // Branches: aligned (out mod 8 == 0) and unaligned header copy loops; six-entry player
    // entry loop; player entry/char-id selection for players 0..2 and varied signed bytes;
    // blob, moves, tag and key loops; all 8 alignments of the output pointer; noncanonical
    // high bits on player/out lanes ignored by the low-word arithmetic. Not reached: event
    // back-edge delivery (60 Hz fixtures).

    pair!(
        old_pack_player_data,
        new_pack_player_data,
        ssx3_ee::s01::f_0014e2c8__generated,
        a_be_network_int_pack_player_data
    );

    #[test]
    fn be_network_int_pack_player_data_boundary() {
        fakes::boundary_mapped(
            old_pack_player_data,
            new_pack_player_data,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_e2c8);
                let out = OUT + (seed % 8);
                fill(c, &mut r, OUT - 0x20, 0xcc0 / 4);
                let player = (seed / 8) % 3;
                let char_byte: u8 = match (seed / 24) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 7,
                    5 => 15,
                    6 => 0x80,
                    _ => 0xff,
                };
                let gp = GAME_GP;
                put32(c, gp.wrapping_sub(GP_PACK_A), r.next_u32());
                put32(c, gp.wrapping_sub(GP_PACK_B), r.next_u32());
                fill(c, &mut r, PACK_HEADER_SRC, 0x4c / 4);
                fill(c, &mut r, PACK_NET_TABLE.wrapping_sub(0x18), 0x20 / 4);
                fill(c, &mut r, BE_PLAYER_ENTRIES - 0x20, 0x100 / 4);
                put8(
                    c,
                    BE_PLAYER_ENTRIES
                        .wrapping_add(player * BE_PLAYER_ENTRY_STRIDE)
                        .wrapping_add(BE_PLAYER_CHAR_ID),
                    char_byte,
                );
                let offset = player
                    .wrapping_mul(PROFILE_STRIDE)
                    .wrapping_add((char_byte as i8 as i32 as u32).wrapping_mul(CHARACTER_STRIDE));
                fill(c, &mut r, PACK_BLOB_SRC.wrapping_add(offset), 0xb60 / 4);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | player as u64;
                c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(1)) | out as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
