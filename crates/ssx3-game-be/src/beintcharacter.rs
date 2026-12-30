//! `beintcharacter` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintcharacter-1`): the `cBECharacterInterface` record and table getters.
//!
//! The 16 `0x88`-byte character records at `0x530970`, the field/height/nationality tables at
//! `0x5309bc`/`0x5309d4`/`0x5309e4`, the cheat flag byte at `0x535c11`, the cheat-character jump
//! table at `0x45a660` and the gp-relative scale literals stay in guest RAM at their real
//! addresses and layouts, reached through the named offsets below. Calls into code that is
//! still register-level (`BE_GetRiderCharacter`, `BE_GetRiderAltCharacter`,
//! `BELibrary_GetInstance`, `BELibrary_GetInterface` and
//! `BENewPlayerInt_IsSharingCharRecord`) stay `call_full` calls by address with whole 64-bit
//! argument lanes, so the call logs match the generated bodies'.
//!
//! Floats: `BE_GetRiderSizeScale`'s size percentage (`cvt.s.w` then `mul.s` by `0.01`) runs on
//! [`FpuF32`] in the old FPU operation order; the cheat-character scales are the exact bit
//! patterns of the gp-relative literals / immediates. The switch itself reads the target word
//! from the guest jump table (as the old body does); a word matching none of the ten cases goes
//! through `jump_out`, as in the old body.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! `mult` LO/HI side effects, the `v0`/`v1` scratch leftovers (including the float-returning
//! function's `v0`), and stale argument registers for callees that ignore them (the call
//! helper zeroes the lanes the typed body does not forward). Kernel services: none.

use crate::abi::{ret, set_fret, set_ret};
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BE_GET_RIDER_ALT_CHARACTER: u32 = 0x0014_a0b0;
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BENEW_PLAYER_INT_IS_SHARING_CHAR_RECORD: u32 = 0x0014_77e8;

const RIDER_SIZE_SCALE_ENTRY: u32 = 0x0014_efa8;
const RIDER_SIZE_SCALE_END: u32 = 0x0014_f100;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `cBECharacterInterface` record table: 16 records of `0x88` bytes.
const CHARACTER_DB: u32 = 0x0053_0970;
const CHARACTER_RECORD: u32 = 0x88;
const CHARACTER_WEIGHT: u32 = 0x40;
const CHARACTER_SIZE: u32 = 0x48;
const CHARACTER_FLAG: u32 = 0x5c;
const CHARACTER_AGE: u32 = 0x60;
const CHARACTER_VOICE_ID: u32 = 0x84;

/// The field/height/nationality tables start from `0x530000 + table` per record.
const CHARACTER_TABLE_BASE: u32 = 0x0053_0000;
const CHARACTER_FIELD_1C_TABLE: u32 = 0x9bc;
const CHARACTER_HEIGHT_TABLE: u32 = 0x9d4;
const CHARACTER_NATIONALITY_TABLE: u32 = 0x9e4;

/// `D_00535C11`: the cheat flag byte.
const CHEAT_FLAG: u32 = 0x0053_5c11;

/// The cheat-character jump table (`0x460000 - 0x59a0`) and the default target (0.9f). The
/// switch index is `(cheat - 10)` as a whole-register unsigned compare against `0x14`.
const CHEAT_JUMP_TABLE: u32 = 0x0045_a660;
const CHEAT_SWITCH_COUNT: u64 = 0x14;
const CHEAT_SWITCH_DEFAULT: u32 = 0x0014_f0a4;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The character index `BE_GetRiderCharacter(rider)` returns (its low word).
fn character_index(c: &mut Cpu, rider: u64) -> R<u32> {
    Ok(call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])? as u32)
}

/// The word at `field` of the 0x88-byte record selected by the rider's character index.
fn character_record_word(c: &mut Cpu, rider: u64, field: u32) -> R<u32> {
    let character = character_index(c, rider)?;
    let record = CHARACTER_DB.wrapping_add(character.wrapping_mul(CHARACTER_RECORD));
    Ok(c.lw(record.wrapping_add(field)) as u32)
}

/// The address `0x530000 + table + character * 0x88` (no memory read).
fn character_table_address(c: &mut Cpu, rider: u64, table: u32) -> R<u32> {
    let character = character_index(c, rider)?;
    Ok(CHARACTER_TABLE_BASE
        .wrapping_add(table)
        .wrapping_add(character.wrapping_mul(CHARACTER_RECORD)))
}

// --- BE_GetRiderCharDBWeight (0x14ef30). -------------------------------------------------------

/// `int BE_GetRiderCharDBWeight(void* self, int riderIndex)` (0x14ef30): the weight word at
/// `+0x40` of the rider's character record.
pub fn be_get_rider_char_db_weight(c: &mut Cpu, rider: u64) -> R<u32> {
    character_record_word(c, rider, CHARACTER_WEIGHT)
}

// --- BE_GetRiderSizeScale (0x14efa8). ----------------------------------------------------------

/// `float BE_GetRiderSizeScale(void* self, int rider)` (0x14efa8): the rider's model scale.
/// A cheat character (the alt-character result is non-null as a whole 64-bit register, and the
/// cheat flag is set or the rider is nonzero as a whole 64-bit register) takes the scale from
/// the jump-table target: 0.98, 0.85, 2.0, 0.7, 1.5, 1.2, 1.3, 0.75, 1.0 or 0.9; a rider sharing
/// a character record gets 0.8; otherwise the record's size word at `+0x48` converted with
/// `cvt.s.w` and multiplied by 0.01 (`mul.s`).
pub fn be_get_rider_size_scale(c: &mut Cpu, rider: u64) -> R<FpuF32> {
    let character = character_index(c, rider)?;
    let cheat = call_full(c, BE_GET_RIDER_ALT_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;

    if cheat != 0 {
        let flag = c.lb(CHEAT_FLAG) != 0;
        if flag || rider != 0 {
            let rel = sx((cheat as u32).wrapping_sub(0xa)) as u64;
            let target = if rel < CHEAT_SWITCH_COUNT {
                let slot = CHEAT_JUMP_TABLE.wrapping_add((rel as u32) << 2);
                c.lw(slot) as u32
            } else {
                CHEAT_SWITCH_DEFAULT
            };
            let scale = match target {
                0x0014_f028 => FpuF32::from_f32(0.98),
                0x0014_f034 => FpuF32::from_f32(0.85),
                0x0014_f040 => FpuF32(0x4000_0000),
                0x0014_f050 => FpuF32::from_f32(0.7),
                0x0014_f05c => FpuF32(0x3fc0_0000),
                0x0014_f06c => FpuF32::from_f32(1.2),
                0x0014_f078 => FpuF32::from_f32(1.3),
                0x0014_f084 => FpuF32(0x3f40_0000),
                0x0014_f094 => FpuF32(0x3f80_0000),
                0x0014_f0a4 => FpuF32::from_f32(0.9),
                other => {
                    // The old twin loads the jump-table word into `a0` before jumping out.
                    c.g[A0][0] = sx(other);
                    c.jump_out(other, RIDER_SIZE_SCALE_ENTRY, RIDER_SIZE_SCALE_END);
                    return Err(Unwound);
                }
            };
            return Ok(scale);
        }
    }

    let sharing = call_full(
        c,
        BENEW_PLAYER_INT_IS_SHARING_CHAR_RECORD,
        [rider, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if sharing != 0 {
        return Ok(FpuF32::from_f32(0.8));
    }
    let record = CHARACTER_DB.wrapping_add(character.wrapping_mul(CHARACTER_RECORD));
    let size = c.lw(record.wrapping_add(CHARACTER_SIZE)) as u32;
    Ok(FpuF32::from_i32(size as i32) * FpuF32::from_f32(0.01))
}

// --- BE_GetRiderCharDBField1C (0x14f108). ------------------------------------------------------

/// `int BE_GetRiderCharDBField1C(int rider)` (0x14f108): the address
/// `0x5309bc + character * 0x88` of the character's table entry.
pub fn be_get_rider_char_db_field_1c(c: &mut Cpu, rider: u64) -> R<u32> {
    character_table_address(c, rider, CHARACTER_FIELD_1C_TABLE)
}

// --- BE_GetRiderCharDBFlag2C (0x14f138). -------------------------------------------------------

/// `int BE_GetRiderCharDBFlag2C(int rider)` (0x14f138): whether the word at `+0x5c` of the
/// rider's character record is nonzero (the old whole-register `0 < lw` compare is true for
/// every nonzero sign-extended word).
pub fn be_get_rider_char_db_flag_2c(c: &mut Cpu, rider: u64) -> R<u32> {
    let word = character_record_word(c, rider, CHARACTER_FLAG)?;
    Ok((word != 0) as u32)
}

// --- BE_GetRiderCharDBField30 / Field34 / Field44 / Field54. ----------------------------------

/// `int BE_GetRiderCharDBField30(int rider)` (0x14f170, `getAge`): the age word at `+0x60` of
/// the rider's character record.
pub fn be_char_get_age(c: &mut Cpu, rider: u64) -> R<u32> {
    character_record_word(c, rider, CHARACTER_AGE)
}

/// `int BE_GetRiderCharDBField34(int rider)` (0x14f1b0, `getHeight`): the address
/// `0x5309d4 + character * 0x88` of the character's height table entry.
pub fn be_char_get_height(c: &mut Cpu, rider: u64) -> R<u32> {
    character_table_address(c, rider, CHARACTER_HEIGHT_TABLE)
}

/// `int BE_GetRiderCharDBField44(int rider)` (0x14f1e0, `getNationality`): the address
/// `0x5309e4 + character * 0x88` of the character's nationality table entry.
pub fn be_char_get_nationality(c: &mut Cpu, rider: u64) -> R<u32> {
    character_table_address(c, rider, CHARACTER_NATIONALITY_TABLE)
}

/// `int BE_GetRiderCharDBField54(int rider)` (0x14f210, `getVoiceID`): the voice id word at
/// `+0x84` of the rider's character record.
pub fn be_char_get_voice_id(c: &mut Cpu, rider: u64) -> R<u32> {
    character_record_word(c, rider, CHARACTER_VOICE_ID)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_f0(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_get_rider_char_db_weight(c: &mut Cpu) {
    adapt(c, e_be_get_rider_char_db_weight)
}

fn e_be_get_rider_char_db_weight(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_get_rider_char_db_weight(c, a.d(1))?))
}

fn a_be_get_rider_size_scale(c: &mut Cpu) {
    adapt(c, e_be_get_rider_size_scale)
}

fn e_be_get_rider_size_scale(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(be_get_rider_size_scale(c, a.d(1))?))
}

fn a_be_get_rider_char_db_field_1c(c: &mut Cpu) {
    adapt(c, e_be_get_rider_char_db_field_1c)
}

fn e_be_get_rider_char_db_field_1c(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_get_rider_char_db_field_1c(c, a.d(1))?))
}

fn a_be_get_rider_char_db_flag_2c(c: &mut Cpu) {
    adapt(c, e_be_get_rider_char_db_flag_2c)
}

fn e_be_get_rider_char_db_flag_2c(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_get_rider_char_db_flag_2c(c, a.d(1))?))
}

fn a_be_char_get_age(c: &mut Cpu) {
    adapt(c, e_be_char_get_age)
}

fn e_be_char_get_age(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_char_get_age(c, a.d(1))?))
}

fn a_be_char_get_height(c: &mut Cpu) {
    adapt(c, e_be_char_get_height)
}

fn e_be_char_get_height(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_char_get_height(c, a.d(1))?))
}

fn a_be_char_get_nationality(c: &mut Cpu) {
    adapt(c, e_be_char_get_nationality)
}

fn e_be_char_get_nationality(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_char_get_nationality(c, a.d(1))?))
}

fn a_be_char_get_voice_id(c: &mut Cpu) {
    adapt(c, e_be_char_get_voice_id)
}

fn e_be_char_get_voice_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_char_get_voice_id(c, a.d(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// BE_GetRiderCharDBWeight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_get_rider_char_db_weight(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014ef30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_get_rider_char_db_weight)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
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
        let r = be_get_rider_char_db_weight(c, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BE_GetRiderSizeScale called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_get_rider_size_scale(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014efa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_get_rider_size_scale)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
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
        let r = be_get_rider_size_scale(c, ssx3_ee_rt::cpu::sx(x1));
        done_f0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_ef30,
        a_be_get_rider_char_db_weight,
        "BE_GetRiderCharDBWeight",
    ),
    (
        0x0014_efa8,
        a_be_get_rider_size_scale,
        "BE_GetRiderSizeScale",
    ),
    (
        0x0014_f108,
        a_be_get_rider_char_db_field_1c,
        "BE_GetRiderCharDBField1C",
    ),
    (
        0x0014_f138,
        a_be_get_rider_char_db_flag_2c,
        "BE_GetRiderCharDBFlag2C",
    ),
    (0x0014_f170, a_be_char_get_age, "BE_GetRiderCharDBField30"),
    (
        0x0014_f1b0,
        a_be_char_get_height,
        "BE_GetRiderCharDBField34",
    ),
    (
        0x0014_f1e0,
        a_be_char_get_nationality,
        "BE_GetRiderCharDBField44",
    ),
    (
        0x0014_f210,
        a_be_char_get_voice_id,
        "BE_GetRiderCharDBField54",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintcharacter`).
    const GATE: u32 = DATA + 0x3080;
    const MAGIC: u32 = 0x5e23_0009;

    // Fixture range: DATA + 0x90_0000 .. DATA + 0x94_0000.
    const F: u32 = DATA + 0x90_0000;
    const RESULT: u32 = F + 0x00;
    const CFG: u32 = F + 0x20;
    const CFG_CHARACTER: u32 = CFG + 0x00;
    const CFG_CHEAT: u32 = CFG + 0x08;
    const CFG_BE: u32 = CFG + 0x10;
    const CFG_SHARING: u32 = CFG + 0x18;
    const CFG_UNWIND: u32 = CFG + 0x40;
    const CFG_CALLS: u32 = CFG + 0x44;

    /// A jump-table word that matches none of the ten switch cases (`jump_out`).
    const UNKNOWN_SCALE_TARGET: u32 = 0x0014_f0b4;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_cfg64(c: &mut Cpu, a: u32, v: u64) {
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

    /// Edge word patterns for the one-word getters: zero, one, negative, sign extremes and
    /// random.
    fn edge_word(seed: u32, r: &mut Rng) -> u32 {
        match (seed / 16) % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x7fff_ffff,
            4 => 0x8000_0000,
            _ => r.next_u32(),
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x60 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        put32(c, GATE, MAGIC);
        arm();
        r
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    /// Increment the fixture's per-run call counter; on the configured unwind call, leave the
    /// fake's `v0`/`f0` untouched and set `pc` away from the caller's return address.
    fn check_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    fn fake_get_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if check_unwind(c) {
            return;
        }
        let w = c.bus.read32(CFG_CHARACTER);
        c.g[V0][0] = sx(w);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_alt_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_CHEAT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_be(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_BE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_sharing(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_SHARING);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0014_a080, fake_get_character);
            hook(0x0014_a0b0, fake_get_alt_character);
            hook(0x0014_dc80, fake_get_be);
            hook(0x0014_dd58, fake_get_interface);
            hook(0x0014_77e8, fake_is_sharing);
        });
    }

    macro_rules! pair_u32 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_f0 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let f = c.f[0];
                c.bus.write32(RESULT, f);
            }
        };
    }

    // --- BE_GetRiderCharDBWeight. --------------------------------------------------------------
    // Branches: the one `BE_GetRiderCharacter` call with a whole 64-bit `a0` lane, its unwind
    // return, and the weight word read at the selected record's `+0x40` (zero, positive,
    // negative and random words; all 16 character indices seeded).

    pair_u32!(new_weight, a_be_get_rider_char_db_weight);

    #[test]
    fn be_get_rider_char_db_weight_boundary() {
        fakes::boundary(new_weight, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_ef30);
            let ch = r.next_u32() % 16;
            put32(c, CFG_CHARACTER, ch);
            fill(c, &mut r, CHARACTER_DB, 16 * CHARACTER_RECORD / 4);
            put32(
                c,
                CHARACTER_DB + ch * CHARACTER_RECORD + CHARACTER_WEIGHT,
                edge_word(seed, &mut r),
            );
            if seed % 16 == 15 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_GetRiderSizeScale. ----------------------------------------------------------------
    // Branches: cheat null/non-null; flag set or clear with rider zero/nonzero; in-table
    // (all 20 table entries, all ten switch targets incl. default 0.9) and out-of-table
    // (9, 30, -1 as low word, and high-only nonzero) targets; an in-table unknown target
    // (`jump_out`); sharing true (incl. high-only nonzero) and false; the record-size
    // `cvt.s.w` / `mul.s` with zero/positive/negative/extreme words; unwinds at each of the
    // five callee positions. GP-relative literals are seeded with the real values; the jump
    // table is the real 20-word table at 0x45a660.

    pair_f0!(new_size_scale, a_be_get_rider_size_scale);

    #[test]
    fn be_get_rider_size_scale_boundary() {
        fakes::boundary(new_size_scale, 320, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_efa8);
            for (k, v) in [0.98f32, 0.85, 0.7, 1.2, 1.3, 0.9, 0.01, 0.8]
                .into_iter()
                .enumerate()
            {
                put32(c, GAME_GP - 0x6e0c + 4 * k as u32, v.to_bits());
            }
            put_words(
                c,
                CHEAT_JUMP_TABLE,
                &[
                    0x14f028, 0x14f034, 0x14f0a4, 0x14f094, 0x14f034, 0x14f084, 0x14f0a4, 0x14f084,
                    0x14f094, 0x14f094, 0x14f06c, 0x14f094, 0x14f078, 0x14f078, 0x14f0a4, 0x14f0a4,
                    0x14f05c, 0x14f0a4, 0x14f050, 0x14f040,
                ],
            );

            let ch = r.next_u32() % 16;
            put32(c, CFG_CHARACTER, ch);
            fill(c, &mut r, CHARACTER_DB, 16 * CHARACTER_RECORD / 4);
            let size = match (seed / 32) % 6 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x7fff_ffff,
                4 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(
                c,
                CHARACTER_DB + ch * CHARACTER_RECORD + CHARACTER_SIZE,
                size,
            );

            let scenario = seed % 10;
            let k = seed / 10;
            let high = high_bits(&mut r, seed / 3);
            let cheat: u64;
            let mut rider = high_bits(&mut r, seed / 2) | (r.next_u32() % 4) as u64;
            let mut flag = r.next_u32() % 2 != 0;
            let mut sharing = full64(&mut r);
            let mut unwind = u32::MAX;
            match scenario {
                0 => {
                    cheat = 0;
                    sharing |= 1;
                }
                1 => {
                    cheat = high | (10 + (k % 20)) as u64;
                    flag = true;
                    rider = 0;
                }
                2 => {
                    cheat = high | (10 + (k % 20)) as u64;
                    flag = false;
                    rider = if k % 2 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        high_bits(&mut r, seed) | 1
                    };
                }
                3 => {
                    cheat = high | (10 + (k % 20)) as u64;
                    flag = false;
                    rider = 0;
                    sharing |= 1;
                }
                4 => {
                    cheat = high | (10 + (k % 20)) as u64;
                    flag = true;
                }
                5 => {
                    cheat = match k % 4 {
                        0 => 9,
                        1 => 30,
                        2 => 0xdead_beef_0000_0000,
                        _ => 0xffff_ffff,
                    };
                    flag = true;
                }
                6 => {
                    let rel = k % 20;
                    cheat = high | (10 + rel) as u64;
                    flag = true;
                    put32(c, CHEAT_JUMP_TABLE + 4 * rel, UNKNOWN_SCALE_TARGET);
                    fakes::may_not_return();
                }
                7 => {
                    cheat = 0;
                    sharing = 0xdead_beef_0000_0000;
                }
                8 => {
                    cheat = 0;
                    sharing = 0;
                }
                _ => {
                    cheat = 0;
                    sharing |= 1;
                    unwind = k % 5;
                }
            }
            put_cfg64(c, CFG_CHEAT, cheat);
            put_cfg64(c, CFG_SHARING, sharing);
            put_cfg64(
                c,
                CFG_BE,
                high_bits(&mut r, seed / 4) | (0x1000 + (r.next_u32() & 0xffff)) as u64,
            );
            put32(c, CFG_UNWIND, unwind);
            c.bus.write8(CHEAT_FLAG, flag as u8);

            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_GetRiderCharDBField1C. ------------------------------------------------------------
    // Branches: the character call (whole 64-bit `a0`, unwind return) and the address
    // arithmetic with signed-byte-derived character indices (0, 15, 0x7f, 0x80, 0xff and
    // random bytes, so negative/out-of-table character indices wrap in 32 bits).

    pair_u32!(new_field_1c, a_be_get_rider_char_db_field_1c);

    #[test]
    fn be_get_rider_char_db_field_1c_boundary() {
        fakes::boundary(new_field_1c, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f108);
            let byte = match (seed / 4) % 6 {
                0 => 0,
                1 => 15,
                2 => 0x7f,
                3 => 0x80,
                4 => 0xff,
                _ => r.next_u32() as u8,
            };
            put32(c, CFG_CHARACTER, byte as u32);
            if seed % 13 == 12 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_GetRiderCharDBFlag2C. -------------------------------------------------------------
    // Branches: the character call (whole 64-bit `a0`, unwind return), the `+0x5c` word being
    // zero (returns 0) or positive/negative/nonzero (returns 1; the old unsigned compare on
    // the sign-extended `lw` is nonzero), all 16 character indices.

    pair_u32!(new_flag_2c, a_be_get_rider_char_db_flag_2c);

    #[test]
    fn be_get_rider_char_db_flag_2c_boundary() {
        fakes::boundary(new_flag_2c, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f138);
            let ch = r.next_u32() % 16;
            put32(c, CFG_CHARACTER, ch);
            fill(c, &mut r, CHARACTER_DB, 16 * CHARACTER_RECORD / 4);
            put32(
                c,
                CHARACTER_DB + ch * CHARACTER_RECORD + CHARACTER_FLAG,
                edge_word(seed, &mut r),
            );
            if seed % 16 == 15 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_GetRiderCharDBField30 (getAge). --------------------------------------------------
    // Branches: the character call (whole 64-bit `a0`, unwind return) and the `+0x60` word
    // read/sign extension (zero, positive, negative, extreme and random words; 16 characters).

    pair_u32!(new_age, a_be_char_get_age);

    #[test]
    fn be_char_get_age_boundary() {
        fakes::boundary(new_age, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f170);
            let ch = r.next_u32() % 16;
            put32(c, CFG_CHARACTER, ch);
            fill(c, &mut r, CHARACTER_DB, 16 * CHARACTER_RECORD / 4);
            put32(
                c,
                CHARACTER_DB + ch * CHARACTER_RECORD + CHARACTER_AGE,
                edge_word(seed, &mut r),
            );
            if seed % 16 == 15 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_GetRiderCharDBField34 (getHeight). -----------------------------------------------
    // Branches: the character call (whole 64-bit `a0`, unwind return) and the height-table
    // address arithmetic with signed-byte character indices (including 0x80/0xff and random
    // bytes wrapping in 32 bits).

    pair_u32!(new_height, a_be_char_get_height);

    #[test]
    fn be_char_get_height_boundary() {
        fakes::boundary(new_height, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f1b0);
            let byte = match (seed / 4) % 6 {
                0 => 0,
                1 => 15,
                2 => 0x7f,
                3 => 0x80,
                4 => 0xff,
                _ => r.next_u32() as u8,
            };
            put32(c, CFG_CHARACTER, byte as u32);
            if seed % 13 == 12 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_GetRiderCharDBField44 (getNationality). ------------------------------------------
    // Branches: the character call (whole 64-bit `a0`, unwind return) and the
    // nationality-table address arithmetic with signed-byte character indices (including
    // 0x80/0xff and random bytes wrapping in 32 bits).

    pair_u32!(new_nationality, a_be_char_get_nationality);

    #[test]
    fn be_char_get_nationality_boundary() {
        fakes::boundary(new_nationality, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f1e0);
            let byte = match (seed / 4) % 6 {
                0 => 0,
                1 => 15,
                2 => 0x7f,
                3 => 0x80,
                4 => 0xff,
                _ => r.next_u32() as u8,
            };
            put32(c, CFG_CHARACTER, byte as u32);
            if seed % 13 == 12 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_GetRiderCharDBField54 (getVoiceID). ----------------------------------------------
    // Branches: the character call (whole 64-bit `a0`, unwind return) and the `+0x84` word
    // read/sign extension (zero, positive, negative, extreme and random words; 16 characters).

    pair_u32!(new_voice_id, a_be_char_get_voice_id);

    #[test]
    fn be_char_get_voice_id_boundary() {
        fakes::boundary(new_voice_id, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_f210);
            let ch = r.next_u32() % 16;
            put32(c, CFG_CHARACTER, ch);
            fill(c, &mut r, CHARACTER_DB, 16 * CHARACTER_RECORD / 4);
            put32(
                c,
                CHARACTER_DB + ch * CHARACTER_RECORD + CHARACTER_VOICE_ID,
                edge_word(seed, &mut r),
            );
            if seed % 16 == 15 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
