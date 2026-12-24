//! `beintnetwork_2` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintnetwork-2`): `BENetworkInt_UnpackPlayerData`, the inverse of the
//! network-pack serializer.
//!
//! The packet is a `0xc44`-byte `sNetState` record; its fields are copied into the live
//! backend globals (`0x5305b0` race DB, `0x535b20` player records, `0x5308b8` rule trips,
//! `0x5308d0` pair, the `0x4a6ca8` profile library at `+0x290`/`+0xad0`/`+0xbdf`/`+0xbe6`,
//! and the two race words at `gp - 0x1f38`/`gp - 0x1f34`). The two 64-bit copies
//! (`ldl`/`ldr`/`sdl`/`sdr` pairs), the 32-bit copies (`lwl`/`lwr`/`swl`/`swr` pairs) and
//! the 6-byte key copies mirror the old body's load/store grouping and alignment.
//!
//! Calls into code that is still register-level (`cBE_getBE`, `BELibrary_GetInterface`,
//! `BE_InitCharProfile`, `BE_ResetProfileRivalries` and the interface `discard` virtual
//! slot) stay calls by address; the whole 64-bit `cBE_getBE` result is forwarded to
//! `BELibrary_GetInterface` and the virtual call reads its vtable slot from the guest
//! object (`obj + 0xc`, slot 2 at `+0x10`) each time.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, LO/HI leftovers of the old `mult`s, stale argument registers for callees
//! that ignore them, and event back-edge delivery timing (native code charges no cycles,
//! so the 60 Hz boundary fixtures never make an event due). The old body's alignment branch
//! for the race-DB header is converted explicitly; the trailing 12 bytes are always the
//! unaligned copy. Kernel services: none.

use crate::abi::arg;
use crate::call::{JOB_RA, Unwound, call_ptr, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_INIT_CHAR_PROFILE: u32 = 0x0015_1600;
const BE_RESET_PROFILE_RIVALRIES: u32 = 0x0015_6810;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `gp - 0x1f38` / `gp - 0x1f34`: the two race-interface words.
const GP_RACE_A: u32 = 0x1f38;
const GP_RACE_B: u32 = 0x1f34;

/// `cBELibrary_raceDB` (`0x5305b0`), `0x4c` bytes.
const RACE_DB: u32 = 0x0053_05b0;

/// `cBELibrary_playerDB` (`0x535b20`): six `0x1c`-byte records.
const PLAYER_DB: u32 = 0x0053_5b20;
const PLAYER_RECORD: u32 = 0x1c;
/// The first other-player record copied on the client (`chars[2..6]`).
const PLAYER_CHARS_FROM: u32 = 2;
const PLAYER_CHARS_COUNT: u32 = 4;

/// `cBENetworkInterface_networkOpt` (`0x534b30`), `bIsHost` at `+8`.
const NETWORK_OPT: u32 = 0x0053_4b30;
const NETWORK_HOST: u32 = 0x08;

/// `cBERules_mRules` (`0x5308b8` trips, `0x5308d0` pair).
const RULES_TRIPS: u32 = 0x0053_08b8;
const RULES_PAIR: u32 = 0x0053_08d0;
const RULES_TRIP_STRIDE: u32 = 0x0c;

/// `cBELibrary_profileLib` (`0x4a6ca8`): profile stride `0x9b50`, character record
/// stride `0xf88`; inside one record the staged fields start at `+0x290` (blob),
/// `+0xad0` (`D_004a7778`, moves), `+0xbdf` (tag) and `+0xbe6` (keys).
const PROFILE_LIB: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const RECORD_STRIDE: u32 = 0xf88;
const BLOB_OFFSET: u32 = 0x290;
const BLOB_DWORDS: u32 = 0x20d;
const MOVES_BASE: u32 = 0x004a_7778;
const MOVES_QWORDS: u32 = 0x1a;
const TAG_BASE: u32 = 0x004a_7887;
const KEYS_BASE: u32 = 0x004a_788e;
const KEYS_COUNT: u32 = 0x55;
const KEY_BYTES: u32 = 6;

/// `sNetState` packet field offsets (`NetPlayerData`).
const IN_ME: u32 = 0x4c;
const IN_CHARS_2: u32 = 0xa0;
const IN_CHAR_ID: u32 = 0x110;
const IN_TAG: u32 = 0x111;
const IN_KEYS: u32 = 0x118;
const IN_BLOB: u32 = 0x316;
const IN_MOVES: u32 = 0xb4c;
const IN_TRIPS: u32 = 0xc1c;
const IN_PAIR: u32 = 0xc34;
const IN_RACE_A: u32 = 0xc3c;
const IN_RACE_B: u32 = 0xc40;

/// Interface object vtable pointer (`obj + 0xc`), and slot 2 (`discard`) at `vt + 0x10`.
const IFACE_VTABLE: u32 = 0x0c;
const IFACE_DISCARD_SLOT: u32 = 2;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return
/// its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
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

/// Copy one `0x1c`-byte player record: three unaligned doublewords and a word.
fn copy_record(c: &mut Cpu, src: u32, dst: u32) {
    let w0 = load64_unaligned(c, src);
    let w1 = load64_unaligned(c, src.wrapping_add(0x08));
    let w2 = load64_unaligned(c, src.wrapping_add(0x10));
    let w3 = c.bus.read32(src.wrapping_add(0x18));
    store64_unaligned(c, dst, w0);
    store64_unaligned(c, dst.wrapping_add(0x08), w1);
    store64_unaligned(c, dst.wrapping_add(0x10), w2);
    c.bus.write32(dst.wrapping_add(0x18), w3);
}

/// Copy `count` 8-byte chunks with the old `ldl`/`ldr`/`sdl`/`sdr` pair semantics.
fn copy_unaligned64(c: &mut Cpu, mut src: u32, mut dst: u32, count: u32) {
    for _ in 0..count {
        let v = load64_unaligned(c, src);
        store64_unaligned(c, dst, v);
        src = src.wrapping_add(8);
        dst = dst.wrapping_add(8);
    }
}

/// Copy `count` 4-byte chunks with the old `lwl`/`lwr`/`swl`/`swr` pair semantics.
fn copy_unaligned32(c: &mut Cpu, mut src: u32, mut dst: u32, count: u32) {
    for _ in 0..count {
        let v = load32_unaligned(c, src);
        store32_unaligned(c, dst, v);
        src = src.wrapping_add(4);
        dst = dst.wrapping_add(4);
    }
}

/// Copy `count` 6-byte keys: an unaligned word and the halfword at `+4`.
fn copy_keys(c: &mut Cpu, mut src: u32, mut dst: u32, count: u32) {
    for _ in 0..count {
        let w = load32_unaligned(c, src);
        let h = c.bus.read16(src.wrapping_add(4));
        store32_unaligned(c, dst, w);
        c.bus.write16(dst.wrapping_add(4), h);
        src = src.wrapping_add(KEY_BYTES);
        dst = dst.wrapping_add(KEY_BYTES);
    }
}

/// The `0x4c`-byte `cBELibrary_raceDB` header copy: `0x40` bytes in `0x20`-byte chunks
/// (aligned `ld`/`sd` when both ends are 8-aligned, else the unaligned pairs), then the
/// trailing 12 bytes as an unaligned doubleword and a word.
fn copy_race_db(c: &mut Cpu, data: u32) {
    let end = data.wrapping_add(0x40);
    let mut src = data;
    let mut dst = RACE_DB;
    if (data | RACE_DB) & 7 == 0 {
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
            let more = src != end;
            dst = dst.wrapping_add(0x20);
            if !more {
                break;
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
            let more = src != end;
            dst = dst.wrapping_add(0x20);
            if !more {
                break;
            }
        }
    }
    let tail = load64_unaligned(c, data.wrapping_add(0x40));
    let word = c.bus.read32(data.wrapping_add(0x48));
    store64_unaligned(c, RACE_DB.wrapping_add(0x40), tail);
    c.bus.write32(RACE_DB.wrapping_add(0x48), word);
}

/// `cBE_getInterface_Fv(cBE_getBE(), kind)->discard()`: fetch the BE singleton, fetch
/// interface `kind`, then call its virtual slot 2 (empty base `discard` in the tests).
fn discard_interface(c: &mut Cpu, kind: u32) -> R<()> {
    let be = call_full(c, BE_GET_BE, [0; 8])?;
    let iface = call_full(c, BE_GET_INTERFACE, [be, kind as u64, 0, 0, 0, 0, 0, 0])?;
    let _ = gvcall(c, iface as u32, IFACE_VTABLE, IFACE_DISCARD_SLOT, &[])?;
    Ok(())
}

// --- BENetworkInt_UnpackPlayerData (0x14e5c8). ------------------------------------------------

/// `void BENetworkInt_UnpackPlayerData(cBENetworkInterface* self, int player, void* data)`
/// (0x14e5c8): restore the race words and globals from the packet, reload the BE
/// interfaces (kinds 0, 1 and 6), copy the player records, client-only characters/pair,
/// rules trips, profile blob/moves/tag/keys, and re-initialise this player's profile.
pub fn be_network_int_unpack_player_data(c: &mut Cpu, player: u32, data: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let race_a = c.bus.read32(data.wrapping_add(IN_RACE_A));
    let race_b = c.bus.read32(data.wrapping_add(IN_RACE_B));
    c.bus.write32(gp.wrapping_sub(GP_RACE_A), race_a);
    c.bus.write32(gp.wrapping_sub(GP_RACE_B), race_b);

    copy_race_db(c, data);
    discard_interface(c, 0)?;

    if c.bus.read32(NETWORK_OPT.wrapping_add(NETWORK_HOST)) == 0 {
        let mut src = data.wrapping_add(IN_CHARS_2);
        let mut dst = PLAYER_DB.wrapping_add(PLAYER_CHARS_FROM * PLAYER_RECORD);
        for _ in 0..PLAYER_CHARS_COUNT {
            copy_record(c, src, dst);
            src = src.wrapping_add(PLAYER_RECORD);
            dst = dst.wrapping_add(PLAYER_RECORD);
        }
    }

    let me_dst = PLAYER_DB.wrapping_add(player.wrapping_mul(PLAYER_RECORD));
    copy_record(c, data.wrapping_add(IN_ME), me_dst);
    discard_interface(c, 1)?;

    let char_id = c.bus.read8(data.wrapping_add(IN_CHAR_ID)) as i8 as i32;
    if c.bus.read32(NETWORK_OPT.wrapping_add(NETWORK_HOST)) == 0 {
        let pair = load64_unaligned(c, data.wrapping_add(IN_PAIR));
        store64_unaligned(c, RULES_PAIR, pair);
    }

    let trip_offset = player.wrapping_mul(RULES_TRIP_STRIDE);
    let trip_src = data.wrapping_add(IN_TRIPS).wrapping_add(trip_offset);
    let trip_w = load64_unaligned(c, trip_src);
    let trip_tail = c.bus.read32(trip_src.wrapping_add(8));
    let trip_dst = RULES_TRIPS.wrapping_add(trip_offset);
    store64_unaligned(c, trip_dst, trip_w);
    c.bus.write32(trip_dst.wrapping_add(8), trip_tail);

    let char_stride = (char_id as u32).wrapping_mul(RECORD_STRIDE);
    let player_stride = player.wrapping_mul(PROFILE_STRIDE);
    let offset = player_stride.wrapping_add(char_stride);
    let profile = PROFILE_LIB.wrapping_add(offset);
    let _ = gcall(c, BE_INIT_CHAR_PROFILE, [profile, char_id as u32, 1])?;
    let _ = gcall(
        c,
        BE_RESET_PROFILE_RIVALRIES,
        [PROFILE_LIB.wrapping_add(player_stride)],
    )?;

    copy_unaligned32(
        c,
        data.wrapping_add(IN_BLOB),
        profile.wrapping_add(BLOB_OFFSET),
        BLOB_DWORDS,
    );
    copy_unaligned64(
        c,
        data.wrapping_add(IN_MOVES),
        MOVES_BASE.wrapping_add(offset),
        MOVES_QWORDS,
    );

    let tag_w = load32_unaligned(c, data.wrapping_add(IN_TAG));
    let tag_b4 = c.bus.read8(data.wrapping_add(IN_TAG + 4));
    let tag_b5 = c.bus.read8(data.wrapping_add(IN_TAG + 5));
    let tag_b6 = c.bus.read8(data.wrapping_add(IN_TAG + 6));
    let tag_dst = TAG_BASE.wrapping_add(offset);
    store32_unaligned(c, tag_dst, tag_w);
    c.bus.write8(tag_dst.wrapping_add(4), tag_b4);
    c.bus.write8(tag_dst.wrapping_add(5), tag_b5);
    c.bus.write8(tag_dst.wrapping_add(6), tag_b6);

    copy_keys(
        c,
        data.wrapping_add(IN_KEYS),
        KEYS_BASE.wrapping_add(offset),
        KEYS_COUNT,
    );
    discard_interface(c, 6)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_network_int_unpack_player_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_network_int_unpack_player_data(c, arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0014_e5c8,
    a_be_network_int_unpack_player_data,
    "BENetworkInt_UnpackPlayerData",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintnetwork_2`).
    const GATE: u32 = DATA + 0x30f0;
    const MAGIC: u32 = 0x5e23_0010;

    // This module's private fixture range: DATA + 0xac_0000 .. DATA + 0xb0_0000.
    const F: u32 = DATA + 0xac_0000;
    const CFG: u32 = F;
    const CFG_BE: u32 = CFG + 0x00;
    const CFG_IFACE: u32 = CFG + 0x08;
    const CFG_CALLS: u32 = CFG + 0x10;
    const CFG_UNWIND: u32 = CFG + 0x14;
    const PACKET: u32 = F + 0x1000;
    const IFACE: u32 = F + 0x4000;
    const VTABLE: u32 = F + 0x4100;
    const PACKET_BYTES: u32 = 0x1000;

    /// The real base `cBEInterface::discard` (vtable slot 2), used as the fixture's
    /// virtual method so the boundary test runs a real implementation of the slot.
    const BE_INTERFACE_DISCARD: u32 = 0x0015_bb08;
    const ENTRY: u32 = 0x0014_e5c8;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        put32(c, a, v as u32);
        put32(c, a + 4, (v >> 32) as u32);
    }

    fn cfg64(c: &mut Cpu, a: u32) -> u64 {
        c.bus.read32(a) as u64 | (c.bus.read32(a + 4) as u64) << 32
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
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    fn fake_get_be(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_be),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        if next_call_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_BE);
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
        if next_call_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_IFACE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_init_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_init_profile),
                ssx3_ee::s01::f_00151600__generated,
            );
        }
        if next_call_unwind(c) {
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reset_rivalries(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_rivalries),
                ssx3_ee::s01::f_00156810__generated,
            );
        }
        if next_call_unwind(c) {
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_discard(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_discard),
                ssx3_ee::s01::f_0015bb08__generated,
            );
        }
        if next_call_unwind(c) {
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00151600),
                fake_init_profile,
                prev_cell(fake_init_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156810),
                fake_reset_rivalries,
                prev_cell(fake_reset_rivalries),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015BB08),
                fake_discard,
                prev_cell(fake_discard),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x40 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        put32(c, GATE, MAGIC);
        arm();
        r
    }

    // --- BENetworkInt_UnpackPlayerData. ---------------------------------------------------------
    // Branches reached: race-header aligned and unaligned copy paths (`data & 7` 0 and 4),
    // host vs client (`bIsHost` 0/1) at both checks (characters and pair copies), the
    // player record copy for players 0..5 (overlapping `chars[2..6]` and the pair/trip
    // overlap for player 2), signed character ids positive/negative/random (profile and
    // blob/moves/tag/keys offsets with sign extension and wrapping), all fixed-count copy
    // loops (4 records, 0x20d blob dwords, 0x1a moves qwords, 7-byte tag, 0x55 6-byte keys),
    // all three interface discards with varying signed deltas, and unwind returns at each
    // of the 11 callee calls. Not reached: none (event back-edge delivery is not a branch in
    // the native copy loops; the 60 Hz fixture never makes an event due in the old body).
    #[test]
    fn be_network_int_unpack_player_data_boundary() {
        fakes::boundary(
            ssx3_ee::s01::f_0014e5c8__generated,
            a_be_network_int_unpack_player_data,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed);
                let h = fakes::mix(seed as u64 ^ 0x9e37_79b9_7f4a_7c15);
                let off = (h & 1) as u32 * 4;
                let host = ((h >> 1) & 1) as u32;
                let player = ((h >> 2) % 6) as u32;
                let data = PACKET + off;
                for i in 0..PACKET_BYTES / 4 {
                    put32(c, PACKET + 4 * i, r.next_u32());
                }
                let char_id = match (h >> 8) % 8 {
                    0 => 0u8,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xff,
                    5 => 0xfe,
                    6 => 0x80,
                    _ => r.next_u32() as u8,
                };
                c.bus.write8(data.wrapping_add(IN_CHAR_ID), char_id);
                put32(c, NETWORK_OPT + NETWORK_HOST, host);

                let delta = match (seed / 4) % 5 {
                    0 => 0u16,
                    1 => 4,
                    2 => (-4i32) as u16,
                    3 => 0x7ffc,
                    _ => (r.next_u32() as i16 as i32 & !3) as u16,
                };
                let discard_off = IFACE_DISCARD_SLOT * 8;
                put32(c, IFACE + IFACE_VTABLE, VTABLE);
                put16(c, VTABLE + discard_off, delta);
                put32(c, VTABLE + discard_off + 4, BE_INTERFACE_DISCARD);
                put64(c, CFG_BE, high_bits(&mut r, seed) | (F + 0x4200) as u64);
                put64(
                    c,
                    CFG_IFACE,
                    high_bits(&mut r, seed.wrapping_add(1)) | IFACE as u64,
                );
                let unwind = if seed % 4 == 3 {
                    (seed / 4) % 12
                } else {
                    u32::MAX
                };
                put32(c, CFG_UNWIND, unwind);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(2)) | player as u64;
                c.g[A2][0] = data as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
