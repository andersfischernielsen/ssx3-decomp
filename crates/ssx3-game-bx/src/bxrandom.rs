//! `bxrandom` (BX library), native (cluster n29, list `list-n29-bx-bxrandom-1`): the two random
//! generators' next/seed wrappers, the float range/spread helpers, and the save/restore/default
//! state copies.
//!
//! The two generator states stay in guest RAM at their real addresses (`RAND_MAIN` at `0x4ff018`,
//! `RAND_GAME_STATE` at `0x4ff030`) and are only touched by the register-level callees the typed
//! bodies call by address: `Rand_Next` (0x317a08), `Rand_Seed` (0x317958) and the `0x18`-byte
//! `EA_MemCopy` (0x3e6574). `Rand_NextMain`/`Rand_NextGame` pass the callee's whole 64-bit `v0`
//! through; `Rand_SaveGameState`/`Rand_RestoreGameState`/`Rand_GetDefaultState` forward the whole
//! incoming pointer register (`a0` in a0 or a1 as the old body did) and call `EA_MemCopy` with
//! `a2 = 0x18`. Float arithmetic uses [`FpuF32`] in the old operation order (`sub.s`, `mul.s`,
//! `add.s`), so the result bits match the PS2 FPU exactly.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, incidental
//! void `v0` leftovers (the callee's `v0` stays), and stale argument registers for callees that
//! ignore them. Kernel services: none.

use crate::abi::set_fret;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `unsigned Rand_Next(void* state)` (0x317a08).
const RAND_NEXT: u32 = 0x0031_7a08;
/// `void Rand_Seed(void* state, u32 seed)` (0x317958).
const RAND_SEED: u32 = 0x0031_7958;
/// `u32 Rand_NextGame(void)` (0x317810).
const RAND_NEXT_GAME: u32 = 0x0031_7810;
/// `float Rand_FloatRange(float min, float max)` (0x317830).
const RAND_FLOAT_RANGE: u32 = 0x0031_7830;
/// `void EA_MemCopy(void* dst, const void* src, int n)` (0x3e6574).
const EA_MEM_COPY: u32 = 0x003e_6574;

// --- Guest data and constants. -----------------------------------------------------------------

/// The game's main random generator state (`0x500000 - 0xfe8`).
const RAND_MAIN: u32 = 0x004f_f018;
/// The game's random generator state (`0x500000 - 0xfd0`).
const RAND_GAME_STATE: u32 = 0x004f_f030;
/// The default random state copied by `Rand_GetDefaultState` (`0x490000 - 0x2350`).
const DEFAULT_STATE: u32 = 0x0048_dcb0;
/// The random state block's size in bytes.
const RAND_STATE_BYTES: u64 = 0x18;
/// Mantissa mask of the `[1, 2)` float built by `Rand_FloatRange`.
const RAND_MANTISSA_MASK: u64 = 0x007f_ffff;
/// Exponent field 1.0f used in that float.
const RAND_UNIT_BITS: u32 = 0x3f80_0000;
/// -1.0f passed to `Rand_FloatRange` by `Rand_FloatSpread`'s old body.
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- Rand_NextMain (0x3177f0). -----------------------------------------------------------------

/// `unsigned Rand_NextMain(void)` (0x3177f0): the next number of the main random generator
/// (`Rand_Next(&main_rand)`). Returns the callee's whole 64-bit `v0`.
pub fn rand_next_main(c: &mut Cpu) -> R<u64> {
    call_full(c, RAND_NEXT, [RAND_MAIN as u64, 0, 0, 0, 0, 0, 0, 0])
}

// --- Rand_NextGame (0x317810). -----------------------------------------------------------------

/// `u32 Rand_NextGame(void)` (0x317810): the next number of the game's random generator
/// (`Rand_Next(&g_GameRand)`). Returns the callee's whole 64-bit `v0`.
pub fn rand_next_game(c: &mut Cpu) -> R<u64> {
    call_full(c, RAND_NEXT, [RAND_GAME_STATE as u64, 0, 0, 0, 0, 0, 0, 0])
}

// --- Rand_SaveGameState (0x3178e0). ------------------------------------------------------------

/// `void Rand_SaveGameState(void* dst)` (0x3178e0): copy the game RNG's 0x18-byte state
/// (`0x4ff030`) into `dst` (the whole incoming `a0`) with `EA_MemCopy`.
pub fn rand_save_game_state(c: &mut Cpu, dst_full: u64) -> R<()> {
    call_full(
        c,
        EA_MEM_COPY,
        [
            dst_full,
            RAND_GAME_STATE as u64,
            RAND_STATE_BYTES,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- Rand_FloatRange (0x317830). ---------------------------------------------------------------

/// `float Rand_FloatRange(float min, float max)` (0x317830): a float in `[min, max)`, built from
/// the game RNG's value as `1.0 + (next & 0x7fffff) / 2^23` and mapped by
/// `min + (max - min) * unit` in the PS2 FPU operation order.
pub fn rand_float_range(c: &mut Cpu, min: FpuF32, max: FpuF32) -> R<FpuF32> {
    let next = call_full(c, RAND_NEXT_GAME, [0; 8])?;
    let unit_bits = ((next & RAND_MANTISSA_MASK) as u32) | RAND_UNIT_BITS;
    let unit = FpuF32(unit_bits) - FpuF32::ONE;
    Ok(min + (max - min) * unit)
}

// --- Rand_SeedMain (0x3177c8). -----------------------------------------------------------------

/// `void Rand_SeedMain(u32 seed)` (0x3177c8): seed the main random generator state (`0x4ff018`)
/// with `Rand_Seed(&main_rand, seed)`. The same whole 64-bit `a0` is passed on as `a1`.
pub fn rand_seed_main(c: &mut Cpu, seed_full: u64) -> R<()> {
    call_full(
        c,
        RAND_SEED,
        [RAND_MAIN as u64, seed_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Rand_FloatSpread (0x317890). --------------------------------------------------------------

/// `float Rand_FloatSpread(float base, float spread)` (0x317890): `base + spread * r`, where
/// `r = Rand_FloatRange(-1.0, 1.0)` is in `[-1, 1)`. The callee's float arguments are set in
/// `f12`/`f13`; the result is `mul.s` then `add.s` in the old order.
pub fn rand_float_spread(c: &mut Cpu, base: FpuF32, spread: FpuF32) -> R<FpuF32> {
    c.f[12] = MINUS_ONE.0;
    c.f[13] = FpuF32::ONE.0;
    call_full(c, RAND_FLOAT_RANGE, [0; 8])?;
    let r = FpuF32(c.f[0]);
    Ok(base + spread * r)
}

// --- Rand_RestoreGameState (0x317908). ---------------------------------------------------------

/// `void Rand_RestoreGameState(void* src)` (0x317908): copy the 0x18-byte game random state from
/// `src` (the whole incoming `a0`, passed on as `a1`) into `0x4ff030` with `EA_MemCopy`.
pub fn rand_restore_game_state(c: &mut Cpu, src_full: u64) -> R<()> {
    call_full(
        c,
        EA_MEM_COPY,
        [
            RAND_GAME_STATE as u64,
            src_full,
            RAND_STATE_BYTES,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- Rand_GetDefaultState (0x317930). ----------------------------------------------------------

/// `void Rand_GetDefaultState(void* dst)` (0x317930): copy the 0x18-byte default random state at
/// `0x48dcb0` to `dst` (the whole incoming `a0`) with `EA_MemCopy`.
pub fn rand_get_default_state(c: &mut Cpu, dst_full: u64) -> R<()> {
    call_full(
        c,
        EA_MEM_COPY,
        [
            dst_full,
            DEFAULT_STATE as u64,
            RAND_STATE_BYTES,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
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

fn a_rand_next_main(c: &mut Cpu) {
    adapt(c, e_rand_next_main)
}

fn e_rand_next_main(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(rand_next_main(c)?))
}

fn a_rand_next_game(c: &mut Cpu) {
    adapt(c, e_rand_next_game)
}

fn e_rand_next_game(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(rand_next_game(c)?))
}

fn a_rand_save_game_state(c: &mut Cpu) {
    adapt(c, e_rand_save_game_state)
}

fn e_rand_save_game_state(c: &mut Cpu, a: &Args) -> Done {
    rand_save_game_state(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_rand_float_range(c: &mut Cpu) {
    adapt(c, e_rand_float_range)
}

fn e_rand_float_range(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rand_float_range(c, a.f(0), a.f(1))?))
}

fn a_rand_seed_main(c: &mut Cpu) {
    adapt(c, e_rand_seed_main)
}

fn e_rand_seed_main(c: &mut Cpu, a: &Args) -> Done {
    rand_seed_main(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_rand_float_spread(c: &mut Cpu) {
    adapt(c, e_rand_float_spread)
}

fn e_rand_float_spread(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rand_float_spread(c, a.f(0), a.f(1))?))
}

fn a_rand_restore_game_state(c: &mut Cpu) {
    adapt(c, e_rand_restore_game_state)
}

fn e_rand_restore_game_state(c: &mut Cpu, a: &Args) -> Done {
    rand_restore_game_state(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_rand_get_default_state(c: &mut Cpu) {
    adapt(c, e_rand_get_default_state)
}

fn e_rand_get_default_state(c: &mut Cpu, a: &Args) -> Done {
    rand_get_default_state(c, a.d(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rand_NextMain called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rand_next_main(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003177f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rand_next_main)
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
        let r = rand_next_main(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rand_SaveGameState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rand_save_game_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003178e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rand_save_game_state)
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
        let r = rand_save_game_state(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rand_RestoreGameState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rand_restore_game_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rand_restore_game_state)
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
        let r = rand_restore_game_state(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rand_GetDefaultState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rand_get_default_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317930;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rand_get_default_state)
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
        let r = rand_get_default_state(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rand_NextGame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rand_next_game(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317810;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rand_next_game)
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
        let r = rand_next_game(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rand_FloatRange called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rand_float_range(
    c: &mut Cpu,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317830;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rand_float_range)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [0, 0, 0, 0, 0, 0, 0, 0], [f0, f1, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rand_float_range(
            c,
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_77f0, a_rand_next_main, "Rand_NextMain"),
    (0x0031_7810, a_rand_next_game, "Rand_NextGame"),
    (0x0031_78e0, a_rand_save_game_state, "Rand_SaveGameState"),
    (0x0031_7830, a_rand_float_range, "Rand_FloatRange"),
    (0x0031_77c8, a_rand_seed_main, "Rand_SeedMain"),
    (0x0031_7890, a_rand_float_spread, "Rand_FloatSpread"),
    (
        0x0031_7908,
        a_rand_restore_game_state,
        "Rand_RestoreGameState",
    ),
    (
        0x0031_7930,
        a_rand_get_default_state,
        "Rand_GetDefaultState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back_from, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `bxrandom`).
    const GATE: u32 = DATA + 0x4180;
    const MAGIC: u32 = 0x5e29_0004;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_NEXT: u32 = CFG;
    const CFG_NEXT_GAME: u32 = CFG + 8;
    const CFG_SEED_RET: u32 = CFG + 16;
    const CFG_FLOAT_RANGE: u32 = CFG + 24;
    const DST: u32 = FIX + 0x1000;
    const SRC: u32 = FIX + 0x2000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            put32(c, at.wrapping_add(4 * i), 0);
        }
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

    macro_rules! gated {
        ($c:ident, $name:ident, $gen:path) => {
            if $c.bus.read32(GATE) != MAGIC {
                return fall_back_from($c, $name);
            }
        };
    }

    #[inline]
    fn ret(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_rand_next(c: &mut Cpu) {
        gated!(
            c,
            fake_rand_next,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = c.bus.read64(CFG_NEXT);
        ret(c);
    }

    fn fake_rand_seed(c: &mut Cpu) {
        gated!(
            c,
            fake_rand_seed,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let state = c.g[A0][0] as u32;
        let seed = c.g[A1][0] as u32;
        for i in 0..6u32 {
            put32(c, state.wrapping_add(4 * i), seed.wrapping_add(i));
        }
        c.g[V0][0] = c.bus.read64(CFG_SEED_RET);
        ret(c);
    }

    fn fake_rand_next_game(c: &mut Cpu) {
        gated!(
            c,
            fake_rand_next_game,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.g[V0][0] = c.bus.read64(CFG_NEXT_GAME);
        ret(c);
    }

    fn fake_rand_float_range(c: &mut Cpu) {
        gated!(
            c,
            fake_rand_float_range,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        c.f[0] = c.bus.read32(CFG_FLOAT_RANGE);
        ret(c);
    }

    fn fake_ea_mem_copy(c: &mut Cpu) {
        gated!(
            c,
            fake_ea_mem_copy,
            ssx3_game_base::difftest::fakes::deleted_body
        );
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = u32::min(c.g[A2][0] as u32, 0x40);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = c.g[A0][0];
        ret(c);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_7a08, fake_rand_next);
        hook(0x0031_7958, fake_rand_seed);
        hook(0x0031_7810, fake_rand_next_game);
        hook(0x0031_7830, fake_rand_float_range);
        hook(0x003e_6574, fake_ea_mem_copy);
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        clear(c, RESULT, 2);
        clear(c, CFG, 8);
        arm(c);
        r
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_f {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- Rand_NextMain. ------------------------------------------------------------------------
    // No branches. Reaches Rand_Next with a0 = RAND_MAIN; the fake's whole 64-bit answer is passed
    // through in v0 (low word, sign-extended and noncanonical high words).

    pair_u64!(new_next_main, a_rand_next_main);

    #[test]
    fn rand_next_main_boundary() {
        fakes::boundary(new_next_main, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_77f0);
            fill(c, &mut r, RAND_MAIN, 6);
            let next = match seed % 4 {
                0 => r.next_u32() as u64,
                1 => 0xffff_ffff_8000_0001,
                2 => 0x1_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG_NEXT, next);
        });
    }

    // --- Rand_NextGame. ------------------------------------------------------------------------
    // No branches. Reaches Rand_Next with a0 = RAND_GAME_STATE; varied state words and whole
    // 64-bit answers.

    pair_u64!(new_next_game, a_rand_next_game);

    #[test]
    fn rand_next_game_boundary() {
        fakes::boundary(new_next_game, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_7810);
            fill(c, &mut r, RAND_GAME_STATE, 6);
            let next = match seed % 4 {
                0 => r.next_u32() as u64,
                1 => 0xffff_ffff_ffff_ffff,
                2 => full64(&mut r),
                _ => 0x0000_0000_7fff_ffff,
            };
            put64(c, CFG_NEXT, next);
        });
    }

    // --- Rand_SaveGameState. -------------------------------------------------------------------
    // No branches. Reaches EA_MemCopy with (dst, 0x4ff030, 0x18); dst is aligned and unaligned and
    // carries canonical and noncanonical high pointer words.

    pair_void!(new_save_game_state, a_rand_save_game_state);

    #[test]
    fn rand_save_game_state_boundary() {
        fakes::boundary(new_save_game_state, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_78e0);
            fill(c, &mut r, RAND_GAME_STATE, 6);
            fill(c, &mut r, DST, 0x40 / 4);
            let dst = DST + (seed % 4);
            c.g[A0][0] = high_bits(&mut r, seed) | dst as u64;
        });
    }

    // --- Rand_FloatRange. ----------------------------------------------------------------------
    // No branches. Reaches Rand_NextGame; varied whole 64-bit answers (zero, mantissa mask,
    // noncanonical high bits) and varied float ranges (normal, edge, equal, inverted).

    pair_f!(new_float_range, a_rand_float_range);

    #[test]
    fn rand_float_range_boundary() {
        fakes::boundary(new_float_range, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_7830);
            fill(c, &mut r, RAND_GAME_STATE, 6);
            let next = match seed % 8 {
                0 => 0,
                1 => 0x0000_0000_007f_ffff,
                2 => 0xffff_ffff_ff80_0000,
                3 => 0x1_0000_0000 | (seed as u64 & 0x7f_ffff),
                4 => 0x0000_0000_0040_0000,
                5 => full64(&mut r),
                _ => full64(&mut r),
            };
            put64(c, CFG_NEXT_GAME, next);
            let (lo, hi) = match seed % 5 {
                0 => (r.f32(10.0), r.f32(10.0)),
                1 => (r.edge_f32(), r.edge_f32()),
                2 => (0x3f80_0000, 0x4000_0000),
                3 => (0x4120_0000, 0x3f80_0000),
                _ => (r.f32(1e6), r.f32(1e6)),
            };
            c.f[12] = lo;
            c.f[13] = hi;
        });
    }

    // --- Rand_SeedMain. ------------------------------------------------------------------------
    // No branches. Reaches Rand_Seed with (0x4ff018, whole incoming seed); the seed has canonical,
    // high-word and all-ones/noncanonical values, and the fake writes the state words.

    pair_void!(new_seed_main, a_rand_seed_main);

    #[test]
    fn rand_seed_main_boundary() {
        fakes::boundary(new_seed_main, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_77c8);
            fill(c, &mut r, RAND_MAIN, 6);
            let seed_full = match seed % 4 {
                0 => r.next_u32() as u64,
                1 => full64(&mut r),
                2 => 0xffff_ffff_ffff_ffff,
                _ => 0x1_0000_0000 | r.next_u32() as u64,
            };
            c.g[A0][0] = seed_full;
            put64(c, CFG_SEED_RET, full64(&mut r));
        });
    }

    // --- Rand_FloatSpread. ---------------------------------------------------------------------
    // No branches. Reaches Rand_FloatRange with f12 = -1.0, f13 = 1.0; the fake answers varied
    // unit floats and base/spread cover ordinary and edge bit patterns.

    pair_f!(new_float_spread, a_rand_float_spread);

    #[test]
    fn rand_float_spread_boundary() {
        fakes::boundary(new_float_spread, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_7890);
            let (base, spread) = if seed % 3 == 0 {
                (r.edge_f32(), r.edge_f32())
            } else {
                (r.f32(100.0), r.f32(10.0))
            };
            c.f[12] = base;
            c.f[13] = spread;
            let unit = match seed % 4 {
                0 => 0,
                1 => 0x3f80_0000,
                2 => 0x3f7f_ffff,
                _ => r.edge_f32(),
            };
            put32(c, CFG_FLOAT_RANGE, unit);
        });
    }

    // --- Rand_RestoreGameState. ----------------------------------------------------------------
    // No branches. Reaches EA_MemCopy with (0x4ff030, whole incoming src, 0x18); src is aligned
    // and unaligned with canonical and noncanonical high pointer words.

    pair_void!(new_restore_game_state, a_rand_restore_game_state);

    #[test]
    fn rand_restore_game_state_boundary() {
        fakes::boundary(new_restore_game_state, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_7908);
            fill(c, &mut r, SRC, 0x40 / 4);
            let src = SRC + (seed % 4);
            c.g[A0][0] = high_bits(&mut r, seed) | src as u64;
        });
    }

    // --- Rand_GetDefaultState. -----------------------------------------------------------------
    // No branches. Reaches EA_MemCopy with (whole incoming dst, 0x48dcb0, 0x18); dst is aligned
    // and unaligned with canonical and noncanonical high pointer words.

    pair_void!(new_get_default_state, a_rand_get_default_state);

    #[test]
    fn rand_get_default_state_boundary() {
        fakes::boundary(new_get_default_state, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_7930);
            fill(c, &mut r, DEFAULT_STATE, 6);
            fill(c, &mut r, DST, 0x40 / 4);
            let dst = DST + (seed % 4);
            c.g[A0][0] = high_bits(&mut r, seed) | dst as u64;
        });
    }
}
