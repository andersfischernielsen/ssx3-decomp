//! `beintbagt_2` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintbagt-2`): the bag-of-tricks profile copy pair and the two grab
//! variant lookups.
//!
//! The live trick table at `0x0053_0ec0` (profile stride `0x13ec`, record stride `0x1fe`)
//! and the staged table at `0x004a_788e` (profile stride `0x9b50`, record stride `0xf88`)
//! stay in guest RAM at their real addresses and layouts. `BEBAGTInt_v01` copies each
//! live record (30 records: 3 profiles × 10) to the staged table; `BEBAGTInt_ResetProfile`
//! copies one profile's 10 records back. Each record is fifteen `0x20`-byte chunks
//! (aligned `ld`/`sd` when both addresses are 8-aligned, else the `ldl`/`ldr`/`sdl`/`sdr`
//! pair semantics) and a `0x1e`-byte tail (three unaligned doublewords, one unaligned
//! word, one halfword); [`copy_record`] mirrors that order so bytes outside the copied
//! range in the shared aligned words are preserved.
//!
//! `BEBAGTInt_GetTrickAnim2` and `BEBAGTInt_GetTrickValue` look up the rider's alternate
//! character (`BE_GetRiderAltCharacter`, 0x0014a0b0), return a fixed variant for four
//! alternate-character/trick pairs, and otherwise ask `BEBAGTInt_GetUberTrickSlotValue`
//! (0x0014fea8) for the variant slot and read `u16` field `+2` (`anim2`) or `+4` (`anim3`)
//! from the trick table at `0x0045_aeb8` (entry stride `0x14`, animation-pointer word at
//! `+0x10`, 8-byte animation entries). Both guest calls stay `call_full` calls by address
//! with whole 64-bit argument lanes, so the call logs match the generated bodies'.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! LO/HI leftovers of the old `mult`s, and event back-edge delivery timing (native code
//! charges no cycles, so the 60 Hz fixtures never make an event due). The 8-aligned copy
//! loop is converted but unreachable with the real table bases: the staged table starts
//! at `0x004a_788e` (6 mod 8) and the live table at `0x0053_0ec0` (0 mod 8), so the OR of
//! the two addresses is never 8-aligned. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_RIDER_ALT_CHARACTER: u32 = 0x0014_a0b0;
const BE_GET_UBER_TRICK_SLOT_VALUE: u32 = 0x0014_fea8;

// --- Guest data, constants and field offsets. -------------------------------------------------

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

/// Loop back-edge heads (`event` resumes at the loop head).
const V01_OUTER_LOOP_HEAD: u32 = 0x0014_f998;
const V01_RECORD_LOOP_HEAD: u32 = 0x0014_f9a8;
const V01_UNALIGNED_LOOP_HEAD: u32 = 0x0014_f9d0;
const V01_ALIGNED_LOOP_HEAD: u32 = 0x0014_fa28;
const RESET_LOOP_HEAD: u32 = 0x0014_fc70;
const RESET_UNALIGNED_LOOP_HEAD: u32 = 0x0014_fc98;
const RESET_ALIGNED_LOOP_HEAD: u32 = 0x0014_fcf0;

/// `D_0045AEB8`: the bag-of-tricks table (0x14-byte entries; `anims` pointer at `+0x10`;
/// 8-byte animation entries; `anim2` at `+2`, `anim3` at `+4`).
const TRICK_TABLE: u32 = 0x0045_aeb8;
const TRICK_ENTRY_STRIDE: u32 = 0x14;
const TRICK_ANIMS: u32 = 0x10;
const TRICK_ANIM_STRIDE_LOG2: u32 = 3;
const TRICK_ANIM2: u32 = 0x02;
const TRICK_ANIM3: u32 = 0x04;
const TRICK_ANIM2_NONE: u32 = 0x1b6;
const TRICK_VALUE_NONE: u32 = 0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return
/// its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Copy one `0x1fe`-byte bag-trick record from `src` to `dst` the way the old memcpy
/// sequence does: fifteen `0x20`-byte chunks (aligned doubleword loads/stores when both
/// addresses are 8-aligned, else the `ldl`/`ldr`/`sdl`/`sdr` pair semantics), then the
/// `0x1e`-byte tail (three unaligned doublewords, one unaligned word and a halfword).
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

// --- BEBAGTInt_v01 (0x14f960). -----------------------------------------------------------------

/// `void BEBAGTInt_v01(void)` (0x14f960; `cBEBAGTInterface_submit`): copy the 3 × 10
/// live bag-trick records (`0x0053_0ec0`, profile stride `0x13ec`, record stride `0x1fe`)
/// into the staged table (`0x004a_788e`, profile stride `0x9b50`, record stride `0xf88`).
pub fn be_bagt_int_v01(c: &mut Cpu) {
    for i in 0..3u32 {
        for j in 0..10u32 {
            let src = LIVE_TRICKS
                .wrapping_add(i.wrapping_mul(LIVE_PROFILE_STRIDE))
                .wrapping_add(j.wrapping_mul(LIVE_RECORD_STRIDE));
            let dst = STAGED_TRICKS
                .wrapping_add(i.wrapping_mul(STAGED_PROFILE_STRIDE))
                .wrapping_add(j.wrapping_mul(STAGED_RECORD_STRIDE));
            copy_record(c, src, dst, V01_ALIGNED_LOOP_HEAD, V01_UNALIGNED_LOOP_HEAD);
            if j + 1 < 10 && event_due(c) {
                deliver_event_here(c, V01_RECORD_LOOP_HEAD);
            }
        }
        if i + 1 < 3 && event_due(c) {
            deliver_event_here(c, V01_OUTER_LOOP_HEAD);
        }
    }
}

// --- BEBAGTInt_ResetProfile (0x14fc40). --------------------------------------------------------

/// `void BEBAGTInt_ResetProfile(char profile)` (0x14fc40):
/// `cBEBAGTInterface_reloadProfileTricks`: copy profile `profile`'s 10 staged trick
/// records (`0x004a_788e + profile*0x9b50`, record stride `0xf88`) back into the live
/// table (`0x0053_0ec0 + profile*0x13ec`, record stride `0x1fe`).
pub fn be_bagt_int_reset_profile(c: &mut Cpu, profile: u32) {
    let live_profile = profile.wrapping_mul(LIVE_PROFILE_STRIDE);
    let staged_profile = profile.wrapping_mul(STAGED_PROFILE_STRIDE);
    for j in 0..10u32 {
        let src = STAGED_TRICKS
            .wrapping_add(staged_profile)
            .wrapping_add(j.wrapping_mul(STAGED_RECORD_STRIDE));
        let dst = LIVE_TRICKS
            .wrapping_add(live_profile)
            .wrapping_add(j.wrapping_mul(LIVE_RECORD_STRIDE));
        copy_record(
            c,
            src,
            dst,
            RESET_ALIGNED_LOOP_HEAD,
            RESET_UNALIGNED_LOOP_HEAD,
        );
        if j + 1 < 10 && event_due(c) {
            deliver_event_here(c, RESET_LOOP_HEAD);
        }
    }
}

// --- BEBAGTInt_GetTrickAnim2 / BEBAGTInt_GetTrickValue. ----------------------------------------

/// The per-function constant differences of the two grab variant lookups.
#[derive(Clone, Copy)]
struct TrickVariant {
    special_14: u32,
    special_18: u32,
    special_19: u32,
    special_1c: u32,
    none: u32,
    anim_offset: u32,
}

const ANIM2_VARIANT: TrickVariant = TrickVariant {
    special_14: 0xd2,
    special_18: 0xd1,
    special_19: 0xd4,
    special_1c: 0xd3,
    none: TRICK_ANIM2_NONE,
    anim_offset: TRICK_ANIM2,
};

const VALUE_VARIANT: TrickVariant = TrickVariant {
    special_14: 0x52,
    special_18: 0x51,
    special_19: 0x54,
    special_1c: 0x53,
    none: TRICK_VALUE_NONE,
    anim_offset: TRICK_ANIM3,
};

/// The shared body of `BEBAGTInt_GetTrickAnim2` and `BEBAGTInt_GetTrickValue`: ask the
/// rider's alternate character, answer the fixed variant for characters `0x14`/`0x18`
/// (trick 4), `0x19` (trick 9) and `0x1c` (trick 4), else ask the uber-trick slot value
/// and read the chosen `u16` field of `trick_table[idx].anims[slot]`. Whole 64-bit
/// `ch`/`idx` comparisons and whole 64-bit call lanes match the old bodies.
fn trick_variant(
    c: &mut Cpu,
    this: u64,
    rider: u64,
    idx: u64,
    second: u64,
    spec: TrickVariant,
) -> R<u32> {
    let ch = call_full(
        c,
        BE_GET_RIDER_ALT_CHARACTER,
        [rider, rider, idx, second, 0, 0, 0, 0],
    )?;
    let special = match ch {
        0x14 if idx == 4 => Some(spec.special_14),
        0x18 if idx == 4 => Some(spec.special_18),
        0x19 if idx == 9 => Some(spec.special_19),
        0x1c if idx == 4 => Some(spec.special_1c),
        _ => None,
    };
    if let Some(v) = special {
        return Ok(v);
    }
    let slot = call_full(
        c,
        BE_GET_UBER_TRICK_SLOT_VALUE,
        [this, rider, idx, second, 0, 0, 0, 0],
    )?;
    if (slot as i64) < 0 {
        return Ok(spec.none);
    }
    let entry = TRICK_TABLE.wrapping_add((idx as u32).wrapping_mul(TRICK_ENTRY_STRIDE));
    let anims = rd32(c, entry.wrapping_add(TRICK_ANIMS));
    let anim = anims.wrapping_add((slot as u32).wrapping_shl(TRICK_ANIM_STRIDE_LOG2));
    Ok(c.lhu(anim.wrapping_add(spec.anim_offset)) as u32)
}

/// `int BEBAGTInt_GetTrickAnim2(BEBAGTInt* self, int rider, int idx, int second)`
/// (0x1502c8; `cBEBAGTInterface_getUberCycleAnim`): the second animation id of grab
/// trick `idx` (`kGrabDB[idx].anims[slot].anim2`, 0x1b6 when there is no variant;
/// fixed ids 0xd2/0xd1/0xd4/0xd3 for characters 0x14/0x18/0x19/0x1c on tricks 4/4/9/4).
pub fn be_bagt_int_get_trick_anim2(
    c: &mut Cpu,
    this: u64,
    rider: u64,
    idx: u64,
    second: u64,
) -> R<u32> {
    trick_variant(c, this, rider, idx, second, ANIM2_VARIANT)
}

/// `int BEBAGTInt_GetTrickValue(BEBAGTInt* self, int rider, int idx, int second)`
/// (0x1503f8; `cBEBAGTInterface_getUberName`): the trick value of grab trick `idx`
/// (`kGrabDB[idx].anims[slot].anim3`, 0 when there is no variant; fixed ids
/// 0x52/0x51/0x54/0x53 for characters 0x14/0x18/0x19/0x1c on tricks 4/4/9/4).
pub fn be_bagt_int_get_trick_value(
    c: &mut Cpu,
    this: u64,
    rider: u64,
    idx: u64,
    second: u64,
) -> R<u32> {
    trick_variant(c, this, rider, idx, second, VALUE_VARIANT)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_bagt_int_v01(c: &mut Cpu) {
    be_bagt_int_v01(c);
    ret(c);
}

fn a_be_bagt_int_reset_profile(c: &mut Cpu) {
    let profile = arg(c, 0);
    be_bagt_int_reset_profile(c, profile);
    ret(c);
}

fn a_be_bagt_int_get_trick_anim2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let rider = arg64(c, 1);
    let idx = arg64(c, 2);
    let second = arg64(c, 3);
    let r = be_bagt_int_get_trick_anim2(c, this, rider, idx, second);
    done_u32(c, ra, r);
}

fn a_be_bagt_int_get_trick_value(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let rider = arg64(c, 1);
    let idx = arg64(c, 2);
    let second = arg64(c, 3);
    let r = be_bagt_int_get_trick_value(c, this, rider, idx, second);
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_f960, a_be_bagt_int_v01, "BEBAGTInt_v01"),
    (
        0x0014_fc40,
        a_be_bagt_int_reset_profile,
        "BEBAGTInt_ResetProfile",
    ),
    (
        0x0015_02c8,
        a_be_bagt_int_get_trick_anim2,
        "BEBAGTInt_GetTrickAnim2",
    ),
    (
        0x0015_03f8,
        a_be_bagt_int_get_trick_value,
        "BEBAGTInt_GetTrickValue",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintbagt_2`).
    const GATE: u32 = DATA + 0x3070;
    const MAGIC: u32 = 0x5e23_0008;

    // Fixture range: DATA + 0x8c_0000 .. DATA + 0x90_0000.
    const RESULT: u32 = DATA + 0x8c_0000;
    const CFG: u32 = DATA + 0x8c_0100;
    const CFG_ALT: u32 = 0x00;
    const CFG_SLOT: u32 = 0x08;
    const ANIMS: u32 = DATA + 0x8c_1000;

    const V01_ENTRY: u32 = 0x0014_f960;
    const RESET_ENTRY: u32 = 0x0014_fc40;
    const ANIM2_ENTRY: u32 = 0x0015_02c8;
    const VALUE_ENTRY: u32 = 0x0015_03f8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn clobber(c: &mut Cpu) {
        for r in [A0, A1, A2, A3, V0] {
            c.g[r][0] = 0;
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_alt_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alt_character),
                ssx3_ee::s01::f_0014a0b0__generated,
            );
        }
        let answer = c.bus.read64(CFG + CFG_ALT);
        clobber(c);
        c.g[V0][0] = answer;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_slot_value(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_slot_value),
                ssx3_ee::s01::f_0014fea8__generated,
            );
        }
        let answer = c.bus.read64(CFG + CFG_SLOT);
        clobber(c);
        c.g[V0][0] = answer;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A0B0),
                fake_alt_character,
                prev_cell(fake_alt_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014FEA8),
                fake_slot_value,
                prev_cell(fake_slot_value),
            );
        });
        put32(c, GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        arm(c);
        r
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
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

    // --- BEBAGTInt_v01. ------------------------------------------------------------------------
    // Leaf (no guest calls). Branches: the 3 × 10 record walk; both copy loops are converted,
    // but only the unaligned loop runs with the real table bases (staged base 6 mod 8), so the
    // 8-aligned loop and the event checks are not reached at 60 Hz. Destination gaps and the
    // bytes before the staged table stay random through the unaligned read-modify-write stores.

    pair_void!(
        old_v01,
        new_v01,
        ssx3_ee::s01::f_0014f960__generated,
        a_be_bagt_int_v01
    );

    fn fill_copy_tables(c: &mut Cpu, r: &mut Rng) {
        // Live table: 3 profiles × 10 records (profile stride 0x13ec).
        fill(c, r, LIVE_TRICKS, 0x4000 / 4);
        // Staged table starts at 2 mod 4; fill from the aligned word below it so every byte
        // of the table and its record-gap padding is random.
        fill(c, r, STAGED_TRICKS & !3, 0x1e000 / 4);
    }

    #[test]
    fn be_bagt_int_v01_boundary() {
        fakes::boundary_mapped(
            old_v01,
            new_v01,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, V01_ENTRY);
                fill_copy_tables(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBAGTInt_ResetProfile. ---------------------------------------------------------------
    // Leaf (no guest calls). Branches: profiles 0, 1 and 2; the 10-record walk; only the
    // unaligned loop runs with the real table bases (staged source 6 mod 8), so the 8-aligned
    // loop and the event checks are not reached at 60 Hz.

    pair_void!(
        old_reset,
        new_reset,
        ssx3_ee::s01::f_0014fc40__generated,
        a_be_bagt_int_reset_profile
    );

    #[test]
    fn be_bagt_int_reset_profile_boundary() {
        fakes::boundary_mapped(
            old_reset,
            new_reset,
            6,
            &|c, seed| {
                let mut r = prepare(c, seed, RESET_ENTRY);
                let profile = seed % 3;
                fill_copy_tables(c, &mut r);
                c.g[A0][0] = profile as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBAGTInt_GetTrickAnim2 / BEBAGTInt_GetTrickValue. ------------------------------------
    // Branches reached by the 18 case seeds, for both lookups: alternate characters 0, 0x14,
    // 0x18, 0x19, 0x1c, 24, 25 and -1; each special character with the matching trick (return
    // fixed id) and with a different trick (generic path); ch with nonzero high bits and idx
    // with nonzero high bits (whole 64-bit compares); generic path with k < 0 (whole 64-bit
    // signed, including 0x8000_0000_0000_0000) and with k = 0, 1, 2, 3 (including k with high
    // bits set, using its low word); this/rider/second with nonzero high words forwarded whole
    // in all four argument lanes. The trick table's animation pointer word and animation data
    // are seeded; the fake slot value decides the variant slot.

    pair!(
        old_anim2,
        new_anim2,
        ssx3_ee::s01::f_001502c8__generated,
        a_be_bagt_int_get_trick_anim2
    );

    pair!(
        old_value,
        new_value,
        ssx3_ee::s01::f_001503f8__generated,
        a_be_bagt_int_get_trick_value
    );

    fn trick_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, ANIMS, 0x100 / 4);
        fill(c, &mut r, TRICK_TABLE, (16 * TRICK_ENTRY_STRIDE) / 4);
        for i in 0..16u32 {
            put32(c, TRICK_TABLE + i * TRICK_ENTRY_STRIDE + TRICK_ANIMS, ANIMS);
        }
        let (ch, idx, slot) = match seed % 18 {
            0 => (0x14, 4, 0),
            1 => (0x14, 9, 1),
            2 => (0x18, 4, 2),
            3 => (0x18, 3, 0),
            4 => (0x19, 9, 1),
            5 => (0x19, 4, 2),
            6 => (0x1c, 4, 3),
            7 => (0x1c, 9, 0),
            8 => (0, 4, 2),
            9 => (0, 9, u64::MAX),
            10 => (24, 4, 1),
            11 => (25, 9, 3),
            12 => (0x0000_0001_0000_0014, 4, 1),
            13 => (0x14, 0x0000_0001_0000_0004, 2),
            14 => (u64::MAX, 3, 0),
            15 => (0, 0, 0x8000_0000_0000_0000),
            16 => (0, 1, 0x0000_0001_0000_0001),
            _ => (0x18, 0x0000_0000_0000_0009, 0),
        };
        put64(c, CFG + CFG_ALT, ch);
        put64(c, CFG + CFG_SLOT, slot);
        c.g[A0][0] = high_bits(&mut r, seed) | (DATA + 0x8c_0200) as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | 5u64;
        c.g[A2][0] = idx;
        c.g[A3][0] = high_bits(&mut r, seed + 1) | ((seed % 4) as u64);
    }

    #[test]
    fn be_bagt_int_get_trick_anim2_boundary() {
        fakes::boundary(old_anim2, new_anim2, 72, &|c, seed| {
            trick_setup(c, seed, ANIM2_ENTRY);
        });
    }

    #[test]
    fn be_bagt_int_get_trick_value_boundary() {
        fakes::boundary(old_value, new_value, 72, &|c, seed| {
            trick_setup(c, seed, VALUE_ENTRY);
        });
    }
}
