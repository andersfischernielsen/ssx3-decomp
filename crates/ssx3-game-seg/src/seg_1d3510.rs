//! `seg_1d3510` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1d3510-1`): the six serialization stream primitives and the visual-effects
//! static-init constructor pair.
//!
//! The serialization primitives write/read little-endian words and bytes at the pointer stored
//! in `*stream` and then advance the stream word. They reload `*stream` after their byte stores
//! and after any output store, so a buffer or output that aliases the stream word is observed
//! exactly as the old bodies observe it. `Serialize_WriteU32` takes its value in `f12` as the
//! raw 32-bit float bits; the typed core takes the [`FpuF32`] value.
//!
//! `VisualEffects_StaticInit` constructs the 56 `sColor_40C0` globals (`0x4d53f0..=0x4d5760`,
//! four words each, literal words read from the `gp` pool at their original points) and the slot
//! at `gp + 0x23d0` (`-1`: the old byte store then word store) when the whole 64-bit priority is
//! `0xffff` and the whole 64-bit initialize word is nonzero. The guard paths and full path leave
//! `0xffff` and `u64::MAX` in `v0`, respectively, as the old bodies do.
//!
//! `VisualEffects_GlobalCtors` calls `VisualEffects_StaticInit(1, 0xffff)` through `gcall` by
//! address (the old body's call table entry), preserving the call log.
//!
//! Floats: none beyond reading the raw bits of `f12`. Not reproduced on purpose: cycle charges,
//! guest stack frames and saved registers, scratch/FPU register leftovers, stale argument
//! registers for callees that ignore them, and event back-edge delivery timing. Kernel services:
//! none. No function is held out of `TYPED`.

use crate::abi::{ret, set_ret};
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Serialization stream primitives. ----------------------------------------------------------

/// Write the 32-bit word `bits` little-endian at `*stream`, then advance `*stream` by 4 (the
/// old body reloads the pointer after the byte stores). Returns 4 in `v0`.
fn write_u32_le(c: &mut Cpu, stream: u32, bits: u32) -> u32 {
    let buf = c.lw(stream) as u32;
    c.sb(buf.wrapping_add(3), (bits >> 24) as u64);
    c.sb(buf.wrapping_add(1), (bits >> 8) as u64);
    c.sb(buf.wrapping_add(2), (bits >> 16) as u64);
    c.sb(buf, bits as u64);
    let next = (c.lw(stream) as u32).wrapping_add(4);
    c.sw(stream, next as u64);
    4
}

/// Read a 32-bit little-endian word at `*stream` into `*out` (all four bytes are loaded before
/// the store), then advance `*stream` by 4 (reloaded after the output store). Returns 4 in `v0`.
fn read_u32_le(c: &mut Cpu, stream: u32, out: u32) -> u32 {
    let buf = c.lw(stream) as u32;
    let b3 = c.lbu(buf.wrapping_add(3)) as u32;
    let b2 = c.lbu(buf.wrapping_add(2)) as u32;
    let b1 = c.lbu(buf.wrapping_add(1)) as u32;
    let b0 = c.lbu(buf) as u32;
    let value = (b3 << 24) | (b2 << 16) | (b1 << 8) | b0;
    c.sw(out, value as u64);
    let next = (c.lw(stream) as u32).wrapping_add(4);
    c.sw(stream, next as u64);
    4
}

/// `void Serialize_WriteU32(void** stream, ...)` (0x2d21d0, `put_float`): write the raw bits of
/// the float `f12` word little-endian at `*stream` and advance the stream word by 4.
pub fn serialize_write_u32(c: &mut Cpu, stream: u32, value: FpuF32) -> u32 {
    write_u32_le(c, stream, value.0)
}

/// `void Serialize_WriteU32_2(void** stream, uint value)` (0x2d2210, `put_uint`): write `value`
/// little-endian at `*stream` and advance the stream word by 4.
pub fn serialize_write_u32_2(c: &mut Cpu, stream: u32, value: u32) -> u32 {
    write_u32_le(c, stream, value)
}

/// `void Serialize_WriteU8(void** stream, uchar value)` (0x2d23c8, `put_char`): write the byte
/// and advance the stream word by 1.
pub fn serialize_write_u8(c: &mut Cpu, stream: u32, value: u8) -> u32 {
    let buf = c.lw(stream) as u32;
    c.sb(buf, value as u64);
    let next = (c.lw(stream) as u32).wrapping_add(1);
    c.sw(stream, next as u64);
    1
}

/// `void Serialize_ReadU32(void** stream, uint* out)` (0x2d2510, `get_float`): read a
/// little-endian u32 into `*out` and advance the stream word by 4.
pub fn serialize_read_u32(c: &mut Cpu, stream: u32, out: u32) -> u32 {
    read_u32_le(c, stream, out)
}

/// `void Serialize_ReadU32_2(void** stream, uint* out)` (0x2d2558, `get_uint`): read a
/// little-endian u32 into `*out` and advance the stream word by 4.
pub fn serialize_read_u32_2(c: &mut Cpu, stream: u32, out: u32) -> u32 {
    read_u32_le(c, stream, out)
}

/// `void Serialize_ReadU8(void** stream, uchar* out)` (0x2d2790, `get_char`): read a byte into
/// `*out` and advance the stream word by 1 (reloaded after the output store).
pub fn serialize_read_u8(c: &mut Cpu, stream: u32, out: u32) -> u32 {
    let buf = c.lw(stream) as u32;
    let byte = c.lbu(buf) as u32;
    c.sb(out, byte as u64);
    let next = (c.lw(stream) as u32).wrapping_add(1);
    c.sw(stream, next as u64);
    1
}

// --- VisualEffects static initialization. ------------------------------------------------------

/// A value of one colour word: a `.lit4` constant read from the global pointer's pool (`gp +
/// offset`) or a literal bit pattern.
#[derive(Clone, Copy)]
enum ColorValue {
    Lit(i32),
    Bits(u32),
}

use ColorValue::{Bits, Lit};
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// The 56 `sColor_40C0` (r, g, b, a) globals at 0x4d53f0..=0x4d5760 (step 0x10) and the four
/// words each one is set to.
#[rustfmt::skip]
const VISUAL_EFFECTS_COLORS: [(u32, [ColorValue; 4]); 56] = [
    (0x004d53f0, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f000000)]),
    (0x004d5400, [Lit(-0x3e4c), Bits(0x3f800000), Bits(0x3f800000), Bits(0)]),
    (0x004d5410, [Lit(-0x3e48), Bits(0x3f800000), Bits(0x3f800000), Bits(0)]),
    (0x004d5420, [Lit(-0x3e44), Lit(-0x3e24), Lit(-0x3e20), Lit(-0x3e40)]),
    (0x004d5430, [Lit(-0x3e3c), Lit(-0x3e1c), Lit(-0x3e18), Bits(0)]),
    (0x004d5440, [Lit(-0x3e38), Bits(0x3f800000), Bits(0x3f800000), Bits(0)]),
    (0x004d5450, [Lit(-0x3e34), Lit(-0x3e14), Lit(-0x3e10), Lit(-0x3e30)]),
    (0x004d5460, [Lit(-0x3e2c), Lit(-0x3e0c), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d5470, [Lit(-0x3e28), Lit(-0x3e08), Lit(-0x3df8), Bits(0)]),
    (0x004d5480, [Lit(-0x3e04), Lit(-0x3df4), Lit(-0x3df0), Lit(-0x3e00)]),
    (0x004d5490, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d54a0, [Bits(0x3f800000), Bits(0), Bits(0), Bits(0)]),
    (0x004d54b0, [Bits(0x3f800000), Lit(-0x3dfc), Lit(-0x3dec), Lit(-0x3dfc)]),
    (0x004d54c0, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d54d0, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d54e0, [Bits(0x3f800000), Bits(0), Bits(0), Bits(0)]),
    (0x004d54f0, [Bits(0x3f800000), Bits(0), Bits(0), Bits(0)]),
    (0x004d5500, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d5510, [Bits(0x3f800000), Bits(0x3f000000), Bits(0x3f800000), Bits(0x3f000000)]),
    (0x004d5520, [Bits(0x3f800000), Bits(0x3f000000), Bits(0x3f800000), Bits(0x3f000000)]),
    (0x004d5530, [Bits(0x3f800000), Bits(0x3f000000), Bits(0x3f800000), Bits(0x3f000000)]),
    (0x004d5540, [Bits(0x3f800000), Lit(-0x3de0), Lit(-0x3ddc), Lit(-0x3de8)]),
    (0x004d5550, [Bits(0x3f800000), Bits(0x3f800000), Lit(-0x3dd8), Bits(0)]),
    (0x004d5560, [Lit(-0x3de4), Lit(-0x3dd4), Lit(-0x3dd0), Bits(0)]),
    (0x004d5570, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d5580, [Bits(0x3f800000), Bits(0x3f800000), Lit(-0x3dc4), Bits(0)]),
    (0x004d5590, [Bits(0x3f800000), Lit(-0x3dc0), Lit(-0x3dbc), Bits(0)]),
    (0x004d55a0, [Bits(0x3f800000), Lit(-0x3db8), Lit(-0x3db4), Lit(-0x3dcc)]),
    (0x004d55b0, [Bits(0x3f800000), Lit(-0x3da0), Lit(-0x3db0), Bits(0x3f800000)]),
    (0x004d55c0, [Bits(0x3f800000), Lit(-0x3dac), Bits(0x3f800000), Lit(-0x3dc8)]),
    (0x004d55d0, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d55e0, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d55f0, [Bits(0x3f800000), Lit(-0x3da8), Lit(-0x3da4), Bits(0)]),
    (0x004d5600, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d5610, [Bits(0x3f800000), Lit(-0x3d8c), Bits(0x3f800000), Bits(0)]),
    (0x004d5620, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d5630, [Bits(0x3f800000), Bits(0x3f800000), Bits(0), Bits(0)]),
    (0x004d5640, [Lit(-0x3d9c), Bits(0), Bits(0), Bits(0)]),
    (0x004d5650, [Bits(0x3f800000), Lit(-0x3d88), Lit(-0x3d84), Lit(-0x3d98)]),
    (0x004d5660, [Bits(0x3f800000), Lit(-0x3d80), Bits(0x3f800000), Lit(-0x3d94)]),
    (0x004d5670, [Bits(0x3f800000), Bits(0x3f800000), Lit(-0x3d7c), Bits(0)]),
    (0x004d5680, [Bits(0x3f800000), Lit(-0x3d78), Bits(0x3f800000), Lit(-0x3d90)]),
    (0x004d5690, [Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000), Bits(0x3f800000)]),
    (0x004d56a0, [Bits(0x3f800000), Lit(-0x3da0), Bits(0x3f800000), Lit(-0x3da0)]),
    (0x004d56b0, [Bits(0x3f800000), Bits(0x3f800000), Bits(0), Bits(0)]),
    (0x004d56c0, [Bits(0x3f800000), Bits(0x3f800000), Bits(0), Bits(0)]),
    (0x004d56d0, [Bits(0x3f800000), Bits(0x3f800000), Bits(0), Bits(0)]),
    (0x004d56e0, [Bits(0x3f800000), Lit(-0x3d6c), Bits(0x3f800000), Lit(-0x3d74)]),
    (0x004d56f0, [Bits(0x3f800000), Bits(0x3f800000), Lit(-0x3d68), Lit(-0x3d70)]),
    (0x004d5700, [Bits(0x3f800000), Bits(0x3f800000), Lit(-0x3d64), Bits(0)]),
    (0x004d5710, [Bits(0x3f800000), Lit(-0x3d60), Lit(-0x3d5c), Bits(0)]),
    (0x004d5720, [Bits(0x3f800000), Lit(-0x3d50), Lit(-0x3d4c), Bits(0)]),
    (0x004d5730, [Bits(0x3f800000), Lit(-0x3d48), Lit(-0x3d44), Lit(-0x3d58)]),
    (0x004d5740, [Bits(0x3f800000), Lit(-0x3d40), Lit(-0x3d3c), Lit(-0x3d54)]),
    (0x004d5750, [Bits(0x3f800000), Bits(0), Bits(0x3f800000), Bits(0)]),
    (0x004d5760, [Bits(0x3f800000), Bits(0x3f800000), Bits(0), Bits(0)]),
];

/// Address of the `sSlot_40C0` global (`gp + 0x23d0`, constructed with -1).
const VISUAL_EFFECTS_SLOT_GP_OFF: u32 = 0x23d0;

/// `void VisualEffects_StaticInit(int initialize, int priority)` (0x2d40c0): when the whole
/// 64-bit `priority` is `0xffff` and `initialize` is nonzero, set the 56 colour globals and
/// the slot word at `gp + 0x23d0` to `-1`, leaving `u64::MAX` in `v0`; otherwise leave `0xffff`
/// in `v0`.
pub fn visual_effects_static_init(c: &mut Cpu, initialize: u64, priority: u64) -> u64 {
    if priority != 0xffffu64 || initialize == 0u64 {
        return 0xffff;
    }
    let gp = c.g[GP][0] as u32;
    for (base, words) in VISUAL_EFFECTS_COLORS {
        for (i, w) in words.into_iter().enumerate() {
            let v = match w {
                Lit(off) => c.lwu(gp.wrapping_add(off as u32)) as u32,
                Bits(b) => b,
            };
            c.sw(base.wrapping_add(4 * i as u32), v as u64);
        }
    }
    let slot = gp.wrapping_add(VISUAL_EFFECTS_SLOT_GP_OFF);
    c.sb(slot, 0xff);
    c.sw(slot, 0xffff_ffff);
    u64::MAX
}

/// `VisualEffects` global constructor (0x2d48d0): `VisualEffects_StaticInit(1, 0xffff)`.
pub fn visual_effects_global_ctors(c: &mut Cpu) -> R<()> {
    call_visual_effects_static_init(c, 1, 0xffff)?;
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_serialize_write_u32(c: &mut Cpu) {
    adapt(c, e_serialize_write_u32)
}

fn e_serialize_write_u32(c: &mut Cpu, a: &Args) -> Done {
    let stream = a.w(0);
    let value = a.f(0);
    Ok(Out::word(serialize_write_u32(c, stream, value)))
}

fn a_serialize_write_u32_2(c: &mut Cpu) {
    adapt(c, e_serialize_write_u32_2)
}

fn e_serialize_write_u32_2(c: &mut Cpu, a: &Args) -> Done {
    let stream = a.w(0);
    let value = a.w(1);
    Ok(Out::word(serialize_write_u32_2(c, stream, value)))
}

fn a_serialize_write_u8(c: &mut Cpu) {
    adapt(c, e_serialize_write_u8)
}

fn e_serialize_write_u8(c: &mut Cpu, a: &Args) -> Done {
    let stream = a.w(0);
    let value = a.w(1) as u8;
    Ok(Out::word(serialize_write_u8(c, stream, value)))
}

fn a_serialize_read_u32(c: &mut Cpu) {
    adapt(c, e_serialize_read_u32)
}

fn e_serialize_read_u32(c: &mut Cpu, a: &Args) -> Done {
    let stream = a.w(0);
    let out = a.w(1);
    Ok(Out::word(serialize_read_u32(c, stream, out)))
}

fn a_serialize_read_u32_2(c: &mut Cpu) {
    adapt(c, e_serialize_read_u32_2)
}

fn e_serialize_read_u32_2(c: &mut Cpu, a: &Args) -> Done {
    let stream = a.w(0);
    let out = a.w(1);
    Ok(Out::word(serialize_read_u32_2(c, stream, out)))
}

fn a_serialize_read_u8(c: &mut Cpu) {
    adapt(c, e_serialize_read_u8)
}

fn e_serialize_read_u8(c: &mut Cpu, a: &Args) -> Done {
    let stream = a.w(0);
    let out = a.w(1);
    Ok(Out::word(serialize_read_u8(c, stream, out)))
}

fn a_visual_effects_static_init(c: &mut Cpu) {
    adapt(c, e_visual_effects_static_init)
}

fn e_visual_effects_static_init(c: &mut Cpu, a: &Args) -> Done {
    let initialize = a.d(0);
    let priority = a.d(1);
    Ok(Out::raw(visual_effects_static_init(
        c, initialize, priority,
    )))
}

fn a_visual_effects_global_ctors(c: &mut Cpu) {
    adapt(c, e_visual_effects_global_ctors)
}

fn e_visual_effects_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    visual_effects_global_ctors(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Serialize_WriteU8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_serialize_write_u8(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d23c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_serialize_write_u8)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let stream = x0;
        let value = x1 as u8;
        let v = serialize_write_u8(c, stream, value);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Serialize_ReadU32 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_serialize_read_u32(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d2510;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_serialize_read_u32)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let stream = x0;
        let out = x1;
        let v = serialize_read_u32(c, stream, out);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Serialize_ReadU8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_serialize_read_u8(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d2790;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_serialize_read_u8)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let stream = x0;
        let out = x1;
        let v = serialize_read_u8(c, stream, out);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VisualEffects_StaticInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_visual_effects_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d40c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_visual_effects_static_init)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let initialize = ssx3_ee_rt::cpu::sx(x0);
        let priority = ssx3_ee_rt::cpu::sx(x1);
        let v = visual_effects_static_init(c, initialize, priority);
        c.g[V0][0] = v;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Serialize_WriteU32 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_serialize_write_u32(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d21d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_serialize_write_u32)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let stream = x0;
        let value = ssx3_game_base::ps2f::FpuF32(f0);
        let v = serialize_write_u32(c, stream, value);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_21d0, a_serialize_write_u32, "Serialize_WriteU32"),
    (0x002d_2210, a_serialize_write_u32_2, "Serialize_WriteU32_2"),
    (0x002d_23c8, a_serialize_write_u8, "Serialize_WriteU8"),
    (0x002d_2510, a_serialize_read_u32, "Serialize_ReadU32"),
    (0x002d_2558, a_serialize_read_u32_2, "Serialize_ReadU32_2"),
    (0x002d_2790, a_serialize_read_u8, "Serialize_ReadU8"),
    (
        0x002d_40c0,
        a_visual_effects_static_init,
        "VisualEffects_StaticInit",
    ),
    (
        0x002d_48d0,
        a_visual_effects_global_ctors,
        "VisualEffects_GlobalCtors",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1d3510`).
    const GATE: u32 = DATA + 0x4450;
    const MAGIC: u32 = 0x5e31_0003;

    // Fixture words: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIXTURE;
    const RESULT_PC: u32 = FIXTURE + 8;
    const CFG_UNWIND: u32 = FIXTURE + 0x10;
    const STREAM: u32 = FIXTURE + 0x100;
    const BUF: u32 = FIXTURE + 0x400;
    const OUT: u32 = FIXTURE + 0x800;

    const ENTRY_WRITE_U32: u32 = 0x002d_21d0;
    const ENTRY_WRITE_U32_2: u32 = 0x002d_2210;
    const ENTRY_WRITE_U8: u32 = 0x002d_23c8;
    const ENTRY_READ_U32: u32 = 0x002d_2510;
    const ENTRY_READ_U32_2: u32 = 0x002d_2558;
    const ENTRY_READ_U8: u32 = 0x002d_2790;
    const ENTRY_STATIC_INIT: u32 = 0x002d_40c0;
    const ENTRY_GLOBAL_CTORS: u32 = 0x002d_48d0;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        r
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    // --- Gated fakes. ---------------------------------------------------------------------------

    fn fake_static_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, ENTRY_STATIC_INIT);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        }
    }

    fn arm(c: &mut Cpu) {
        hook(0x002d_40c0, fake_static_init);
        c.bus.write32(GATE, MAGIC);
    }

    // --- Serialization leaf tests. --------------------------------------------------------------
    // Each leaf is tested with boundary_mapped (no guest calls; kernel map, no skipped ranges).
    // Fixtures reach unaligned buffers, aligned buffers, the aliased stream cell (buffer or out
    // equal to the stream word) and byte offsets around it, high argument-register bits, all word
    // patterns (0, all ones, sign bit, 0x01020304, random) and pre-filled outputs; no branches
    // exist inside the bodies.

    pair!(new_write_u32, a_serialize_write_u32);

    #[test]
    fn serialize_write_u32_boundary() {
        fakes::boundary_mapped(
            new_write_u32,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_WRITE_U32);
                fill(c, &mut r, BUF, 0x100 / 4);
                let buf = match seed % 4 {
                    0 => BUF + (r.next_u32() % 0x40),
                    1 => STREAM,
                    2 => STREAM - 1,
                    _ => BUF + 4 * (r.next_u32() % 0x10),
                };
                c.bus.write32(STREAM, buf);
                c.f[12] = match seed % 5 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 0x0102_0304,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = if seed % 3 == 0 {
                    ((r.next_u32() as u64) << 32) | STREAM as u64
                } else {
                    STREAM as u64
                };
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(new_write_u32_2, a_serialize_write_u32_2);

    #[test]
    fn serialize_write_u32_2_boundary() {
        fakes::boundary_mapped(
            new_write_u32_2,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_WRITE_U32_2);
                fill(c, &mut r, BUF, 0x100 / 4);
                let buf = match seed % 4 {
                    0 => BUF + (r.next_u32() % 0x40),
                    1 => STREAM,
                    2 => STREAM + 1,
                    _ => BUF + 4 * (r.next_u32() % 0x10),
                };
                c.bus.write32(STREAM, buf);
                let value = match seed % 5 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 0x0102_0304,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = if seed % 3 == 0 {
                    ((r.next_u32() as u64) << 32) | STREAM as u64
                } else {
                    STREAM as u64
                };
                c.g[A1][0] = if seed % 2 == 0 {
                    ((r.next_u32() as u64) << 32) | value as u64
                } else {
                    value as u64
                };
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(new_write_u8, a_serialize_write_u8);

    #[test]
    fn serialize_write_u8_boundary() {
        fakes::boundary_mapped(
            new_write_u8,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_WRITE_U8);
                fill(c, &mut r, BUF, 0x100 / 4);
                let buf = match seed % 4 {
                    0 => BUF + (r.next_u32() % 0x40),
                    2 => STREAM,
                    3 => STREAM + 1,
                    _ => BUF + (r.next_u32() % 0x10),
                };
                c.bus.write32(STREAM, buf);
                let value = match seed % 4 {
                    0 => 0,
                    1 => 0xff,
                    2 => 0x80,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = if seed % 3 == 0 {
                    ((r.next_u32() as u64) << 32) | STREAM as u64
                } else {
                    STREAM as u64
                };
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | value as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn read_u32_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, BUF, 0x100 / 4);
        fill(c, &mut r, OUT, 0x40 / 4);
        if seed % 5 == 0 {
            for (k, b) in [0x78u8, 0x56, 0x34, 0x12].into_iter().enumerate() {
                c.bus.write8(BUF + k as u32, b);
            }
        }
        let buf = match seed % 4 {
            0 => BUF + (r.next_u32() % 0x40),
            1 => STREAM,
            2 => BUF + 4 * (r.next_u32() % 0x10),
            _ => BUF + (r.next_u32() % 0x80),
        };
        c.bus.write32(STREAM, buf);
        let out = match seed % 3 {
            0 => OUT,
            2 => BUF + 4 * (r.next_u32() % 0x10),
            _ => STREAM,
        };
        c.g[A0][0] = if seed % 3 == 0 {
            ((r.next_u32() as u64) << 32) | STREAM as u64
        } else {
            STREAM as u64
        };
        c.g[A1][0] = if seed % 2 == 0 {
            ((r.next_u32() as u64) << 32) | out as u64
        } else {
            out as u64
        };
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    pair!(new_read_u32, a_serialize_read_u32);

    #[test]
    fn serialize_read_u32_boundary() {
        fakes::boundary_mapped(
            new_read_u32,
            64,
            &|c, seed| read_u32_setup(c, seed, ENTRY_READ_U32),
            fakes::kernel_map,
            &[],
        );
    }

    pair!(new_read_u32_2, a_serialize_read_u32_2);

    #[test]
    fn serialize_read_u32_2_boundary() {
        fakes::boundary_mapped(
            new_read_u32_2,
            64,
            &|c, seed| read_u32_setup(c, seed, ENTRY_READ_U32_2),
            fakes::kernel_map,
            &[],
        );
    }

    pair!(new_read_u8, a_serialize_read_u8);

    #[test]
    fn serialize_read_u8_boundary() {
        fakes::boundary_mapped(
            new_read_u8,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_READ_U8);
                fill(c, &mut r, BUF, 0x100 / 4);
                fill(c, &mut r, OUT, 0x40 / 4);
                let buf = match seed % 4 {
                    0 => BUF + (r.next_u32() % 0x40),
                    2 => STREAM,
                    _ => BUF + (r.next_u32() % 0x10),
                };
                c.bus.write32(STREAM, buf);
                let out = match seed % 3 {
                    0 => OUT,
                    1 => STREAM,
                    _ => BUF + (r.next_u32() % 0x40),
                };
                c.g[A0][0] = if seed % 3 == 0 {
                    ((r.next_u32() as u64) << 32) | STREAM as u64
                } else {
                    STREAM as u64
                };
                c.g[A1][0] = if seed % 2 == 0 {
                    ((r.next_u32() as u64) << 32) | out as u64
                } else {
                    out as u64
                };
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VisualEffects_StaticInit. --------------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped). Branches: priority != 0xffff (whole 64-bit, including
    // low-word 0xffff with nonzero high word), priority == 0xffff with initialize == 0, and the
    // full construction path with nonzero initialize (including low zero/high nonzero). Seeds also
    // randomize the gp literal pool, the slot word and the 56 colour globals before the call, and
    // set high bits on gp; v0 is compared through RESULT (0xffff on guard paths, u64::MAX on the
    // full path) and the return pc through RESULT_PC.

    pair!(new_static_init, a_visual_effects_static_init);

    #[test]
    fn visual_effects_static_init_boundary() {
        fakes::boundary_mapped(
            new_static_init,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_STATIC_INIT);
                let gp = GAME_GP;
                let mut off = 0x3e4cu32;
                while off >= 0x3d3c {
                    c.bus.write32(gp.wrapping_sub(off), r.next_u32());
                    off -= 4;
                }
                c.bus
                    .write32(gp.wrapping_add(VISUAL_EFFECTS_SLOT_GP_OFF), r.next_u32());
                for (base, _) in VISUAL_EFFECTS_COLORS {
                    for k in 0..4u32 {
                        c.bus.write32(base + 4 * k, r.next_u32());
                    }
                }
                if seed % 3 == 0 {
                    c.g[GP][0] = 0xdead_beef_0000_0000u64 | GAME_GP as u64;
                }
                let initialize = match seed % 8 {
                    0 => 1u64,
                    1 => 0u64,
                    2 => 0x1_0000_0000u64,
                    3 => 1u64,
                    4 => 0x8000_0000u64,
                    5 => 0u64,
                    6 => 0xffff_ffff_ffff_ffffu64,
                    _ => r.next_u32() as u64,
                };
                let priority = match seed % 8 {
                    0 => 0xffffu64,
                    1 => 0xffffu64,
                    2 => 0xffffu64,
                    3 => 0x0001_0000_0000_ffffu64,
                    4 => 0u64,
                    5 => 0xffff_ffff_ffff_ffffu64,
                    6 => 0xffffu64,
                    _ => 0x0000_0000_0000_fffeu64,
                };
                c.g[A0][0] = initialize;
                c.g[A1][0] = priority;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VisualEffects_GlobalCtors. -------------------------------------------------------------
    // Calls VisualEffects_StaticInit(1, 0xffff); the gated fake at its override slot records the
    // call (target 0x2d40c0 and a0/a1) and unwinds on seed % 8 == 0. Fixture varies the incoming
    // argument registers (including high bits) and keeps a2/a3 zero because the callee ignores
    // them; v0 (the fake's deterministic answer) and the return/unwind pc are compared via
    // RESULT/RESULT_PC.

    pair!(new_global_ctors, a_visual_effects_global_ctors);

    #[test]
    fn visual_effects_global_ctors_boundary() {
        fakes::boundary(new_global_ctors, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_GLOBAL_CTORS);
            arm(c);
            c.bus.write32(CFG_UNWIND, (seed % 8 == 0) as u32);
            c.g[A0][0] = if seed % 2 == 0 {
                ((r.next_u32() as u64) << 32) | r.next_u32() as u64
            } else {
                0
            };
            c.g[A1][0] = if seed % 3 == 0 {
                ((r.next_u32() as u64) << 32) | r.next_u32() as u64
            } else {
                0
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }
}
