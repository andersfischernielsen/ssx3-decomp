//! The SND library's configuration getters and setters, output mode and sample rate
//! (`docs/plans/single-loop.md`, cluster n5, list `list-n5-snd_cfg-1`).
//!
//! Every function is a typed Rust function; the `a_*` functions are the thin register adapters of
//! [`TYPED`]. Each works on a copy of the sound options record (`SndOptions`, 0xd4 bytes): it is
//! read with `SND_GetConfig` into guest memory lent below `sp`, a field is read or changed, and the
//! record is applied again with `SND_SetConfig`. Both stay register-level (the state block at
//! `0x50a8e8` is read by the rest of the sound code) and are called by address, as is
//! `SND_IsOutputModeSupported` (called by `SND_SetOutputMode`) and `SND_Init`.
//!
//! The output mode word (`0x44e1c4`, default 8 = Dolby) and the heap words (`0x44e1c0`,
//! `0x5157b0`) keep their addresses.
//!
//! Floats go through [`FpuF32`] (PS2 rounding): the service rate period (`1000 / hz`) and the
//! percent conversions reach guest memory.
//!
//! Not reproduced on purpose: cycle charges, the stack frames' saved registers and the register
//! garbage the old bodies left (`f0`.., `at`, `v1`..). The old bodies compared argument registers
//! as 64-bit values; the typed ones take 32-bit arguments (the callers sign-extend them).

/// `SND_Init(void* heap, int size, void* this)`.
const SND_INIT: u32 = 0x003b_5158;
/// `SND_GetConfig(SndOptions* out)`.
#[cfg(test)]
const GET_CONFIG: u32 = 0x003b_4dd8;
/// `SND_SetConfig(const SndOptions* cfg)`.
#[cfg(test)]
const SET_CONFIG: u32 = 0x003b_4fc0;
use crate::abi::set_ret;
use crate::call::Unwound;
use crate::call::gcall;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ---------------------------------------------------

// --- Guest data. ---------------------------------------------------------------------------------

/// The selected output mode (`0x450000 - 0x1e3c`).
const OUTPUT_MODE: u32 = 0x0044_e1c4;
/// The sound heap pointer (`0x450000 - 0x1e40`).
const HEAP_PTR: u32 = 0x0044_e1c0;
/// The sound heap size (`0x510000 + 0x57b0`).
const HEAP_SIZE: u32 = 0x0051_57b0;

/// A `SND_GetConfig` copy (`SndOptions`, 0xd4 bytes): what is lent for it.
const OPTIONS_BYTES: u32 = 0xd4;

// `SndOptions` fields.
const O_FLAGS_24: u32 = 0x24;
/// `u16`: output sample rates (EE, IOP).
const O_EE_RATE: u32 = 0x2a;
const O_IOP_RATE: u32 = 0x2c;
/// `u8[3]`: core parameters (`0x2f` is also "voices on the IOP CPU").
const O_CORE_PARAM: u32 = 0x2e;
const O_VOICES_IOP_CPU: u32 = 0x2f;
/// `float`: the service (update) period in milliseconds, or the rate when negative.
const O_SERVICE: u32 = 0x34;
const O_BYTE_3C: u32 = 0x3c;
const O_BYTE_3F: u32 = 0x3f;
/// `u8[2]`: percent pair (hundredths).
const O_PERCENT_PAIR: u32 = 0x40;
const O_ROUTE_MAIN_FX_TO_IOP: u32 = 0x42;
const O_ROUTE_SPU_FX_TO_IOP: u32 = 0x43;
const O_SPEAKERS: u32 = 0x47;
const O_AUX_SENDS: u32 = 0x48;
const O_OUTPUT_MODE: u32 = 0x49;
const O_DTS_QUALITY: u32 = 0x4a;
/// `u8` count and `u16[]` list of render modes.
const O_MODE_COUNT: u32 = 0x4c;
const O_MODE_LIST: u32 = 0x4e;
const O_WORD_6C: u32 = 0x6c;
const O_ABORT_MSG: u32 = 0xc8;

/// `-5`: the index or mode is not supported.
const E_PARAM: u32 = 0xffff_fffb;
/// `100.0f`.
const HUNDRED: FpuF32 = FpuF32(0x42c8_0000);
/// `0.01f`.
const HUNDREDTH: FpuF32 = FpuF32(0x3c23_d70a);
/// `1000.0f`.
const THOUSAND: FpuF32 = FpuF32(0x447a_0000);

// --- Helpers. -------------------------------------------------------------------------------------

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A copy of the options record in lent guest memory: `SND_GetConfig(&copy)`, then `f`.
fn with_config<T>(c: &mut Cpu, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    lend(c, OPTIONS_BYTES, |c, rec| {
        crate::snd::call_get_config(c, rec)?;
        f(c, rec)
    })
}

/// The one-field setters: read the record, `change` it, apply it with `SND_SetConfig`; returns 0.
fn modify_config(c: &mut Cpu, change: impl FnOnce(&mut Cpu, u32)) -> R<u32> {
    with_config(c, |c, rec| {
        change(c, rec);
        crate::snd::call_set_config(c, rec)?;
        Ok(0)
    })
}

/// `(int)(percent * 100)`: `mul.s` then `cvt.w.s` (truncating).
fn percent_to_int(percent: FpuF32) -> u32 {
    (percent * HUNDRED).to_i32() as u32
}

// --- One-field setters. ---------------------------------------------------------------------------

/// `void SND_SetConfig3C(u8 v)` (0x3c53a0): the byte at +0x3c.
pub fn set_config_3c(c: &mut Cpu, v: u32) -> R<u32> {
    modify_config(c, |c, rec| wr8(c, rec + O_BYTE_3C, v))
}

/// `void SND_SetConfig24(u32 v)` (0x3c53d8): the word at +0x24.
pub fn set_config_24(c: &mut Cpu, v: u32) -> R<u32> {
    modify_config(c, |c, rec| wr32(c, rec + O_FLAGS_24, v))
}

/// `int SND_SetConfig3F(u8 value)` (0x3c5ac0): the byte at +0x3f.
pub fn set_config_3f(c: &mut Cpu, v: u32) -> R<u32> {
    modify_config(c, |c, rec| wr8(c, rec + O_BYTE_3F, v))
}

/// `int SND_SetConfig6C(int value)` (0x3c5af8): the word at +0x6c.
pub fn set_config_6c(c: &mut Cpu, v: u32) -> R<u32> {
    modify_config(c, |c, rec| wr32(c, rec + O_WORD_6C, v))
}

/// `void SND_SetConfigPercent4A(float percent)` (0x3c5b30): `(int)(percent * 100)` as the byte at
/// +0x4a (`System_SetDtsQuality`).
pub fn set_config_percent_4a(c: &mut Cpu, percent: FpuF32) -> R<u32> {
    modify_config(c, |c, rec| {
        wr8(c, rec + O_DTS_QUALITY, percent_to_int(percent))
    })
}

/// `void SND_SetConfig42(int value)` (0x3c5b80): the low byte at +0x42
/// (`System_SetRouteMainFxToIop`).
pub fn set_config_42(c: &mut Cpu, v: u32) -> R<u32> {
    modify_config(c, |c, rec| wr8(c, rec + O_ROUTE_MAIN_FX_TO_IOP, v))
}

/// `int SND_SetConfig43(u8 value)` (0x3c5bb8): the byte at +0x43 (`routespufxtoiopcpu`).
pub fn set_config_43(c: &mut Cpu, v: u32) -> R<u32> {
    modify_config(c, |c, rec| wr8(c, rec + O_ROUTE_SPU_FX_TO_IOP, v))
}

/// `int SND_SetConfigC8(u32 value)` (0x3c5bf8): the word at +0xc8 (`abortmsg`).
pub fn set_config_c8(c: &mut Cpu, v: u32) -> R<u32> {
    modify_config(c, |c, rec| wr32(c, rec + O_ABORT_MSG, v))
}

// --- Service rate. --------------------------------------------------------------------------------

/// `void SND_SetServiceRate(float hz)` (0x3c5410): the service period in ms is `1000 / hz` for a
/// rate that is not negative (`0 <= hz`), else the rate itself; stored at +0x34 and applied.
pub fn set_service_rate(c: &mut Cpu, hz: FpuF32) -> R<u32> {
    modify_config(c, |c, rec| {
        let value = if FpuF32::ZERO.le(hz) {
            THOUSAND.div(hz)
        } else {
            hz
        };
        wr32(c, rec + O_SERVICE, value.0);
    })
}

/// `float SND_GetServiceRate(float* out)` (0x3c5468): `*out` gets the stored rate (+0x34), and
/// when it is not negative `1000 / rate` (the period). Returns 0.
pub fn get_service_rate(c: &mut Cpu, out: u32) -> R<u32> {
    with_config(c, |c, rec| {
        let rate = FpuF32(rd32(c, rec + O_SERVICE));
        wr32(c, out, rate.0);
        if FpuF32::ZERO.le(rate) {
            wr32(c, out, THOUSAND.div(rate).0);
        }
        Ok(0)
    })
}

// --- Output mode. ---------------------------------------------------------------------------------

/// `int SND_IsOutputModeSupported(int mode, int* out)` (0x3c54c0): clears `*out`, reads the
/// options, and for a mode below 9 follows the jump table at 0x4958a0: modes 0, 4, 5 and 8 are
/// supported, mode 1 only when the options byte at +5 is 2 or more, every other mode (and 9 and
/// above) is not. `*out` is 1 when supported. Returns 0.
pub fn is_output_mode_supported(c: &mut Cpu, mode: u32, out: u32) -> R<u32> {
    wr32(c, out, 0);
    with_config(c, |c, rec| {
        let supported = match mode {
            0 | 4 | 5 | 8 => true,
            1 => rd8(c, rec + 5) >= 2,
            _ => false,
        };
        if supported {
            wr32(c, out, 1);
        }
        Ok(0)
    })
}

/// `int SND_SetOutputMode(int mode)` (0x3c5600): the mode must be supported; it is then stored at
/// 0x44e1c4. Returns 0, or -5 when it is not.
pub fn set_output_mode(c: &mut Cpu, mode: u32) -> R<u32> {
    lend(c, 4, |c, flag| {
        call_is_output_mode_supported(c, mode, flag)?;
        if rd32(c, flag) == 0 {
            return Ok(E_PARAM);
        }
        wr32(c, OUTPUT_MODE, mode);
        Ok(0)
    })
}

/// `int SND_InitWithOutputMode(void* pheap, int heapsize, int headerVersion)` (0x3c5c30,
/// `System_Init`): builds the render mode list from the output mode (Dolby, mode 8: 0x44, then
/// 0x140 and 0x48 in their places), chooses speakers, aux sends and the SPU output mode by the
/// jump table at 0x495970, keeps the IOP rate at the EE rate (except 24000 under 36000), applies
/// the record, and calls `SND_Init(heap, size, this)` with the heap words. Returns 0. Only the
/// first argument (`this`) is used.
pub fn init_with_output_mode(c: &mut Cpu, this: u32) -> R<u32> {
    lend(c, OPTIONS_BYTES, |c, rec| {
        crate::snd::call_get_config(c, rec)?;
        let mode = rd32(c, OUTPUT_MODE);
        let dolby = mode == 8;
        let mut list = [0u32; 8];
        let mut n = 0usize;
        let mut add = |m: u32| {
            list[n] = m;
            n += 1;
        };
        if dolby {
            add(0x44);
        }
        add(0x24);
        if rd8(c, rec + O_VOICES_IOP_CPU) != 0 {
            if dolby {
                add(0x140);
            }
            add(0x120);
        }
        if dolby {
            add(0x48);
        }
        add(0x28);
        for (i, m) in list[..n].iter().enumerate() {
            wr16(c, rec + O_MODE_LIST + 2 * i as u32, *m);
        }
        wr8(c, rec + O_MODE_COUNT, n as u32);
        wr8(c, rec + O_OUTPUT_MODE, 1);
        wr8(c, rec + O_AUX_SENDS, 0);
        // The jump table at 0x495970 (modes 2, 3, 6, 7 and above 8 leave both alone).
        match mode {
            0 => wr8(c, rec + O_SPEAKERS, 1),
            1 | 8 => wr8(c, rec + O_SPEAKERS, 2),
            4 | 5 => {
                wr8(c, rec + O_SPEAKERS, mode);
                wr8(c, rec + O_OUTPUT_MODE, 2);
            }
            _ => {}
        }
        let ee = rd16(c, rec + O_EE_RATE);
        let iop = rd16(c, rec + O_IOP_RATE);
        if ee != iop && (ee != 0x8ca0 || iop != 0x5dc0) {
            wr16(c, rec + O_IOP_RATE, ee);
        }
        crate::snd::call_set_config(c, rec)?;
        let heap = rd32(c, HEAP_PTR);
        let size = rd32(c, HEAP_SIZE);
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(c, SND_INIT, [heap, size, this])?;
        Ok(0)
    })
}

// --- Sample rate. ---------------------------------------------------------------------------------

/// `int SND_SetSampleRate(int mode, int rate)` (0x3c5710): the rate (capped at 0xffff when above)
/// goes to the halfword at +0x2a (mode 0) or +0x2c (mode 1) and is applied. Returns 0; other
/// modes return -5 and apply nothing.
pub fn set_sample_rate(c: &mut Cpu, mode: u32, rate: u32) -> R<u32> {
    with_config(c, |c, rec| {
        let rate = if (rate as i32) > 0xffff { 0xffff } else { rate };
        // The old body stores the low byte at +0x2a first (it stays there for mode 1).
        wr16(c, rec + O_EE_RATE, rate & 0xff);
        match mode {
            0 => wr16(c, rec + O_EE_RATE, rate),
            1 => wr16(c, rec + O_IOP_RATE, rate),
            _ => return Ok(E_PARAM),
        }
        crate::snd::call_set_config(c, rec)?;
        Ok(0)
    })
}

/// `int SND_GetSampleRate(int index, int* out)` (0x3c5788): `*out` (cleared first) gets the EE
/// (index 0) or IOP (index 1) output rate. Other indices return -5; success returns 0.
pub fn get_sample_rate(c: &mut Cpu, index: u32, out: u32) -> R<u32> {
    wr32(c, out, 0);
    with_config(c, |c, rec| {
        let at = match index {
            0 => O_EE_RATE,
            1 => O_IOP_RATE,
            _ => return Ok(E_PARAM),
        };
        let v = rd16(c, rec + at);
        wr32(c, out, v);
        Ok(0)
    })
}

// --- Core bytes and parameters. -------------------------------------------------------------------

/// `int SND_GetConfigCoreByte(int index, u8* out)` (0x3c57f0): `*out` (cleared first) gets the
/// byte at +6, +7 or +8 for index 0, 1 or 2. Other indices return -5; success returns 0.
pub fn get_config_core_byte(c: &mut Cpu, index: u32, out: u32) -> R<u32> {
    wr32(c, out, 0);
    with_config(c, |c, rec| {
        if index > 2 {
            return Ok(E_PARAM);
        }
        let v = rd8(c, rec + 6 + index);
        wr32(c, out, v);
        Ok(0)
    })
}

/// `int SND_SetConfigCoreParam(int index, u8 value)` (0x3c5880): the byte at +0x2e, +0x2f or
/// +0x30 for index 0, 1 or 2, applied. Other indices return -5 without applying.
pub fn set_config_core_param(c: &mut Cpu, index: u32, value: u32) -> R<u32> {
    with_config(c, |c, rec| {
        if index > 2 {
            return Ok(E_PARAM);
        }
        wr8(c, rec + O_CORE_PARAM + index, value);
        crate::snd::call_set_config(c, rec)?;
        Ok(0)
    })
}

/// `int SND_GetConfigCoreParam(int index, u8* out)` (0x3c5908): `*out` gets the byte at +0x2e,
/// +0x2f or +0x30 for index 0, 1 or 2 (left alone otherwise). Other indices return -5.
pub fn get_config_core_param(c: &mut Cpu, index: u32, out: u32) -> R<u32> {
    with_config(c, |c, rec| {
        if index > 2 {
            return Ok(E_PARAM);
        }
        let v = rd8(c, rec + O_CORE_PARAM + index);
        wr32(c, out, v);
        Ok(0)
    })
}

// --- Percent pair. --------------------------------------------------------------------------------

/// `int SND_SetConfigPercentPair(int index, float percent)` (0x3c5998): `(int)(percent * 100)` as
/// the byte at +0x40 (index 0) or +0x41 (index 1), applied. Other indices return -5 without
/// applying.
pub fn set_config_percent_pair(c: &mut Cpu, index: u32, percent: FpuF32) -> R<u32> {
    with_config(c, |c, rec| {
        if index > 1 {
            return Ok(E_PARAM);
        }
        wr8(c, rec + O_PERCENT_PAIR + index, percent_to_int(percent));
        crate::snd::call_set_config(c, rec)?;
        Ok(0)
    })
}

/// `float SND_GetConfigPercentPair(int index, float* out)` (0x3c5a28): `*out` gets the byte at
/// +0x40 (index 0) or +0x41 (index 1) times 0.01 (left alone otherwise). Other indices return -5.
pub fn get_config_percent_pair(c: &mut Cpu, index: u32, out: u32) -> R<u32> {
    with_config(c, |c, rec| {
        if index > 1 {
            return Ok(E_PARAM);
        }
        let byte = rd8(c, rec + O_PERCENT_PAIR + index);
        let fraction = FpuF32::from_i32(byte as i32) * HUNDREDTH;
        wr32(c, out, fraction.0);
        Ok(0)
    })
}

// --- Adapters. ------------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_set_config_3c(c: &mut Cpu) {
    adapt(c, e_set_config_3c)
}

fn e_set_config_3c(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_3c(c, a.w(0))?))
}

fn a_set_config_24(c: &mut Cpu) {
    adapt(c, e_set_config_24)
}

fn e_set_config_24(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_24(c, a.w(0))?))
}

fn a_set_config_3f(c: &mut Cpu) {
    adapt(c, e_set_config_3f)
}

fn e_set_config_3f(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_3f(c, a.w(0))?))
}

fn a_set_config_6c(c: &mut Cpu) {
    adapt(c, e_set_config_6c)
}

fn e_set_config_6c(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_6c(c, a.w(0))?))
}

fn a_set_config_42(c: &mut Cpu) {
    adapt(c, e_set_config_42)
}

fn e_set_config_42(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_42(c, a.w(0))?))
}

fn a_set_config_43(c: &mut Cpu) {
    adapt(c, e_set_config_43)
}

fn e_set_config_43(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_43(c, a.w(0))?))
}

fn a_set_config_c8(c: &mut Cpu) {
    adapt(c, e_set_config_c8)
}

fn e_set_config_c8(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_c8(c, a.w(0))?))
}

fn a_get_service_rate(c: &mut Cpu) {
    adapt(c, e_get_service_rate)
}

fn e_get_service_rate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_service_rate(c, a.w(0))?))
}

fn a_set_output_mode(c: &mut Cpu) {
    adapt(c, e_set_output_mode)
}

fn e_set_output_mode(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_output_mode(c, a.w(0))?))
}

fn a_init_with_output_mode(c: &mut Cpu) {
    adapt(c, e_init_with_output_mode)
}

fn e_init_with_output_mode(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(init_with_output_mode(c, a.w(0))?))
}

fn a_is_output_mode_supported(c: &mut Cpu) {
    adapt(c, e_is_output_mode_supported)
}

fn e_is_output_mode_supported(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(is_output_mode_supported(c, a.w(0), a.w(1))?))
}

fn a_set_sample_rate(c: &mut Cpu) {
    adapt(c, e_set_sample_rate)
}

fn e_set_sample_rate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_sample_rate(c, a.w(0), a.w(1))?))
}

fn a_get_sample_rate(c: &mut Cpu) {
    adapt(c, e_get_sample_rate)
}

fn e_get_sample_rate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_sample_rate(c, a.w(0), a.w(1))?))
}

fn a_get_config_core_byte(c: &mut Cpu) {
    adapt(c, e_get_config_core_byte)
}

fn e_get_config_core_byte(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_config_core_byte(c, a.w(0), a.w(1))?))
}

fn a_set_config_core_param(c: &mut Cpu) {
    adapt(c, e_set_config_core_param)
}

fn e_set_config_core_param(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_core_param(c, a.w(0), a.w(1))?))
}

fn a_get_config_core_param(c: &mut Cpu) {
    adapt(c, e_get_config_core_param)
}

fn e_get_config_core_param(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_config_core_param(c, a.w(0), a.w(1))?))
}

fn a_get_config_percent_pair(c: &mut Cpu) {
    adapt(c, e_get_config_percent_pair)
}

fn e_get_config_percent_pair(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_config_percent_pair(c, a.w(0), a.w(1))?))
}

fn a_set_service_rate(c: &mut Cpu) {
    adapt(c, e_set_service_rate)
}

fn e_set_service_rate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_service_rate(c, a.f(0))?))
}

fn a_set_config_percent_4a(c: &mut Cpu) {
    adapt(c, e_set_config_percent_4a)
}

fn e_set_config_percent_4a(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_percent_4a(c, a.f(0))?))
}

fn a_set_config_percent_pair(c: &mut Cpu) {
    adapt(c, e_set_config_percent_pair)
}

fn e_set_config_percent_pair(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config_percent_pair(c, a.w(0), a.f(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// SND_IsOutputModeSupported called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_output_mode_supported(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c54c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_output_mode_supported)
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
        let ra = c.g[RA][0];
        let r = is_output_mode_supported(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003c_53a0, a_set_config_3c, "SND_SetConfig3C"),
    (0x003c_53d8, a_set_config_24, "SND_SetConfig24"),
    (0x003c_5410, a_set_service_rate, "SND_SetServiceRate"),
    (0x003c_5468, a_get_service_rate, "SND_GetServiceRate"),
    (
        0x003c_54c0,
        a_is_output_mode_supported,
        "SND_IsOutputModeSupported",
    ),
    (0x003c_5600, a_set_output_mode, "SND_SetOutputMode"),
    (0x003c_5710, a_set_sample_rate, "SND_SetSampleRate"),
    (0x003c_5788, a_get_sample_rate, "SND_GetSampleRate"),
    (0x003c_57f0, a_get_config_core_byte, "SND_GetConfigCoreByte"),
    (
        0x003c_5880,
        a_set_config_core_param,
        "SND_SetConfigCoreParam",
    ),
    (
        0x003c_5908,
        a_get_config_core_param,
        "SND_GetConfigCoreParam",
    ),
    (
        0x003c_5998,
        a_set_config_percent_pair,
        "SND_SetConfigPercentPair",
    ),
    (
        0x003c_5a28,
        a_get_config_percent_pair,
        "SND_GetConfigPercentPair",
    ),
    (0x003c_5ac0, a_set_config_3f, "SND_SetConfig3F"),
    (0x003c_5af8, a_set_config_6c, "SND_SetConfig6C"),
    (
        0x003c_5b30,
        a_set_config_percent_4a,
        "SND_SetConfigPercent4A",
    ),
    (0x003c_5b80, a_set_config_42, "SND_SetConfig42"),
    (0x003c_5bb8, a_set_config_43, "SND_SetConfig43"),
    (0x003c_5bf8, a_set_config_c8, "SND_SetConfigC8"),
    (
        0x003c_5c30,
        a_init_with_output_mode,
        "SND_InitWithOutputMode",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// The options record's size.
    const OPTIONS_SIZE: u32 = 0xd4;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x3000;
    /// This file's gate word (other files use other gates).
    const GATE: u32 = DATA + 0x9800;
    const MAGIC: u32 = 0x5d09_0001;
    /// The call log: a count, then `{ target, a0, a1, a2 }` entries (stack pointers normalised).
    const LOG_N: u32 = DATA + 0x9804;
    const LOG: u32 = DATA + 0x9810;
    /// The options record `SND_GetConfig` is faked to deliver, and the copy `SND_SetConfig`
    /// receives (so the record the function applied is compared).
    const SRC: u32 = DATA + 0x9a00;
    const SINK: u32 = DATA + 0x9b00;
    /// A caller-supplied output cell (aligned).
    const OUT: u32 = DATA + 0x9c00;

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn fill32(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// One of `of`, or (one time in `of.len() + 1`) a random value.
    fn pick_rnd(r: &mut Rng, of: &[u32]) -> u32 {
        let random = r.next_u32();
        let i = r.next_u32() as usize % (of.len() + 1);
        of.get(i).copied().unwrap_or(random)
    }

    /// A float's bits: ordinary values, zeros (both signs), negatives, a denormal, now and then
    /// arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        let f: [u32; 12] = [
            0.0f32.to_bits(),
            0x8000_0000,
            0x0000_0001,
            0.5f32.to_bits(),
            1.0f32.to_bits(),
            (-1.0f32).to_bits(),
            3.5f32.to_bits(),
            0.001f32.to_bits(),
            100.0f32.to_bits(),
            (-77.25f32).to_bits(),
            2.55f32.to_bits(),
            1000.0f32.to_bits(),
        ];
        if r.next_u32() % 5 == 0 {
            r.next_u32()
        } else {
            f[(r.next_u32() % 12) as usize]
        }
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// An address in the test stack's window counts as the same address on both sides.
    fn norm(a: u32) -> u32 {
        let sp = crate::difftest::SP;
        if (sp - 0x4000..sp + 0x100).contains(&a) {
            0x5ac0_0000
        } else {
            a
        }
    }

    fn log(c: &mut Cpu, target: u32, a: [u32; 3]) {
        let n = c.bus.read32(LOG_N);
        c.bus.write32(LOG_N, n + 1);
        let p = LOG + 16 * (n % 16);
        c.bus.write32(p, target);
        for (i, v) in a.into_iter().enumerate() {
            c.bus.write32(p + 4 + 4 * i as u32, v);
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ----------------------

    /// `SND_GetConfig(out)`: delivers the record at `SRC`.
    fn fake_get_config(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let out = c.g[A0][0] as u32;
        log(c, GET_CONFIG, [norm(out), 0, 0]);
        for i in 0..OPTIONS_SIZE / 4 {
            let w = c.bus.read32(SRC + 4 * i);
            c.bus.write32(out + 4 * i, w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_SetConfig(cfg)`: keeps a copy of the record at `SINK`.
    fn fake_set_config(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let cfg = c.g[A0][0] as u32;
        log(c, SET_CONFIG, [norm(cfg), 0, 0]);
        for i in 0..OPTIONS_SIZE / 4 {
            let w = c.bus.read32(cfg + 4 * i);
            c.bus.write32(SINK + 4 * i, w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_Init(heap, size, this)`: logs its arguments.
    fn fake_snd_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a = [c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32];
        log(c, SND_INIT, a);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fakes into their override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 3] = [
            (0x003b_4dd8, fake_get_config),
            (0x003b_4fc0, fake_set_config),
            (0x003b_5158, fake_snd_init),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(LOG_N, 0);
        // The .rodata jump tables the old bodies read (zero in test RAM otherwise).
        let supported: [u32; 9] = [
            0x3c5518, 0x3c5508, 0x3c5520, 0x3c5520, 0x3c5518, 0x3c5518, 0x3c5520, 0x3c5520,
            0x3c5518,
        ];
        let init: [u32; 9] = [
            0x3c5d68, 0x3c5d8c, 0x3c5d94, 0x3c5d94, 0x3c5d70, 0x3c5d78, 0x3c5d94, 0x3c5d94,
            0x3c5d8c,
        ];
        for i in 0..9 {
            c.bus.write32(0x0049_58a0 + 4 * i as u32, supported[i]);
            c.bus.write32(0x0049_5970 + 4 * i as u32, init[i]);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// armed and a random options record, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d09_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fill32(c, &mut r, SRC, OPTIONS_SIZE / 4);
                fill32(c, &mut r, OUT, 4);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- One-field setters. -----------------------------------------------------------------------

    /// A random value (a byte setter stores the low byte only) over a random record.
    fn setter(typed: fn(&mut Cpu), entry: u32) {
        run(typed, entry, SEEDS, &|c, r| {
            let v = pick_rnd(r, &[0, 1, 0xff, 0x100, 0x7fff_ffff, 0xffff_ffff]);
            args(c, &[v]);
        });
    }

    #[test]
    fn set_config_3c_boundary() {
        store_v0!(t, a_set_config_3c);
        setter(t, 0x003c_53a0);
    }

    #[test]
    fn set_config_24_boundary() {
        store_v0!(t, a_set_config_24);
        setter(t, 0x003c_53d8);
    }

    #[test]
    fn set_config_3f_boundary() {
        store_v0!(t, a_set_config_3f);
        setter(t, 0x003c_5ac0);
    }

    #[test]
    fn set_config_6c_boundary() {
        store_v0!(t, a_set_config_6c);
        setter(t, 0x003c_5af8);
    }

    #[test]
    fn set_config_42_boundary() {
        store_v0!(t, a_set_config_42);
        setter(t, 0x003c_5b80);
    }

    #[test]
    fn set_config_43_boundary() {
        store_v0!(t, a_set_config_43);
        setter(t, 0x003c_5bb8);
    }

    #[test]
    fn set_config_c8_boundary() {
        store_v0!(t, a_set_config_c8);
        setter(t, 0x003c_5bf8);
    }

    /// Percentages: ordinary, negative, huge (the conversion saturates), zero, the 0.01 steps;
    /// only the low byte of the converted value is stored.
    #[test]
    fn set_config_percent_4a_boundary() {
        store_v0!(t, a_set_config_percent_4a);
        run(t, 0x003c_5b30, SEEDS, &|c, r| {
            c.f[12] = rf(r);
        });
    }

    // --- Service rate. ------------------------------------------------------------------------------

    /// Rates at both signs of zero, positive (the period), negative (stored as is), a denormal
    /// (the division saturates) and arbitrary bits.
    #[test]
    fn set_service_rate_boundary() {
        store_v0!(t, a_set_service_rate);
        run(t, 0x003c_5410, 500, &|c, r| {
            c.f[12] = rf(r);
        });
    }

    /// The stored rate positive, negative, zero and arbitrary; `*out` first the rate, then the
    /// period.
    #[test]
    fn get_service_rate_boundary() {
        store_v0!(t, a_get_service_rate);
        run(t, 0x003c_5468, 500, &|c, r| {
            let v = rf(r);
            put32(c, SRC + O_SERVICE, v);
            args(c, &[OUT]);
        });
    }

    // --- Output mode. ---------------------------------------------------------------------------------

    /// Modes 0 to 10, above and below zero; mode 1 with the byte at +5 below and above 2.
    #[test]
    fn is_output_mode_supported_boundary() {
        store_v0!(t, a_is_output_mode_supported);
        run(t, 0x003c_54c0, 500, &|c, r| {
            put8(c, SRC + 5, pick(r, &[0, 1, 2, 3, 0xff]));
            let mode = pick_rnd(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 0xffff_ffff]);
            args(c, &[mode, OUT]);
        });
    }

    /// The real `SND_IsOutputModeSupported` runs: supported and unsupported modes (the mode word
    /// is stored or not), mode 1 on both sides of the byte at +5.
    #[test]
    fn set_output_mode_boundary() {
        store_v0!(t, a_set_output_mode);
        run(t, 0x003c_5600, 500, &|c, r| {
            put8(c, SRC + 5, pick(r, &[0, 1, 2, 3, 0xff]));
            put32(c, OUTPUT_MODE, r.next_u32());
            let mode = pick_rnd(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 0xffff_ffff]);
            args(c, &[mode]);
        });
    }

    /// Output modes 0 to 9 (Dolby 8, the speaker and SPU mode jump table), the IOP voice flag
    /// zero or not, EE and IOP rates equal, different, and the 36000/24000 pair; the heap words
    /// random (the arguments of `SND_Init`); a random first argument.
    #[test]
    fn init_with_output_mode_boundary() {
        store_v0!(t, a_init_with_output_mode);
        run(t, 0x003c_5c30, 900, &|c, r| {
            let mode = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 8, 8, 9, 0x8000_0000]);
            put32(c, OUTPUT_MODE, mode);
            put8(c, SRC + O_VOICES_IOP_CPU, pick(r, &[0, 0, 1, 7]));
            let ee = pick_rnd(r, &[0x8ca0, 0x5dc0, 0xbb80, 0]);
            let iop = pick_rnd(r, &[0x8ca0, 0x5dc0, 0xbb80, ee]);
            put16(c, SRC + O_EE_RATE, ee);
            put16(c, SRC + O_IOP_RATE, iop);
            put32(c, HEAP_PTR, r.next_u32());
            put32(c, HEAP_SIZE, r.next_u32());
            let a0 = r.next_u32();
            args(c, &[a0, r.next_u32(), r.next_u32()]);
        });
    }

    // --- Sample rate. -----------------------------------------------------------------------------------

    /// Modes 0 and 1 (stored at +0x2a, +0x2c) and others (-5, nothing applied); rates below,
    /// at and above the 0xffff cap, negative.
    #[test]
    fn set_sample_rate_boundary() {
        store_v0!(t, a_set_sample_rate);
        run(t, 0x003c_5710, 500, &|c, r| {
            let mode = pick_rnd(r, &[0, 0, 1, 1, 2, 0xffff_ffff]);
            let rate = pick_rnd(
                r,
                &[
                    0,
                    100,
                    0xbb80,
                    0xffff,
                    0x1_0000,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_ffff,
                ],
            );
            args(c, &[mode, rate]);
        });
    }

    /// Indices 0, 1 and others; `*out` is cleared first.
    #[test]
    fn get_sample_rate_boundary() {
        store_v0!(t, a_get_sample_rate);
        run(t, 0x003c_5788, 400, &|c, r| {
            let index = pick_rnd(r, &[0, 0, 1, 1, 2, 0xffff_ffff]);
            args(c, &[index, OUT]);
        });
    }

    // --- Core bytes and parameters. ---------------------------------------------------------------------

    /// Indices 0 to 3, negative and large; `*out` is cleared first.
    #[test]
    fn get_config_core_byte_boundary() {
        store_v0!(t, a_get_config_core_byte);
        run(t, 0x003c_57f0, 500, &|c, r| {
            let index = pick_rnd(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            args(c, &[index, OUT]);
        });
    }

    /// Indices 0 to 3, negative and large (-5 without applying), random values (a byte).
    #[test]
    fn set_config_core_param_boundary() {
        store_v0!(t, a_set_config_core_param);
        run(t, 0x003c_5880, 500, &|c, r| {
            let index = pick_rnd(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            let value = pick_rnd(r, &[0, 1, 0xff, 0x100]);
            args(c, &[index, value]);
        });
    }

    /// Indices 0 to 3, negative and large; `*out` is left alone on the error path.
    #[test]
    fn get_config_core_param_boundary() {
        store_v0!(t, a_get_config_core_param);
        run(t, 0x003c_5908, 500, &|c, r| {
            let index = pick_rnd(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            args(c, &[index, OUT]);
        });
    }

    // --- Percent pair. ----------------------------------------------------------------------------------

    /// Indices 0, 1 and others; percentages as for the percent setter.
    #[test]
    fn set_config_percent_pair_boundary() {
        store_v0!(t, a_set_config_percent_pair);
        run(t, 0x003c_5998, 500, &|c, r| {
            let index = pick_rnd(r, &[0, 0, 1, 1, 2, 0xffff_ffff]);
            c.f[12] = rf(r);
            args(c, &[index]);
        });
    }

    /// Indices 0, 1 and others; the byte takes every value (0 to 255 through random words).
    #[test]
    fn get_config_percent_pair_boundary() {
        store_v0!(t, a_get_config_percent_pair);
        run(t, 0x003c_5a28, 500, &|c, r| {
            let index = pick_rnd(r, &[0, 0, 1, 1, 2, 0xffff_ffff]);
            args(c, &[index, OUT]);
        });
    }
}
