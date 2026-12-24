//! `hudfx` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-hudfx-1`): the `cHUDFX` constructor and the number/delayed message
//! setters.
//!
//! The shared number buffer (`0x4a5e20`), its `"%d"` format (`0x4a1070`) and the `cHUDFX` fields
//! stay in guest RAM at their real addresses and layouts through the named offsets below. Calls
//! into code that is still register-level (including the same-unit `cHUDFX_SetText` and libc
//! `sprintf`) stay whole 64-bit `call_full` calls by address, so the call logs match the
//! generated bodies'.
//!
//! Floats: `cHUDFX_ShowNumber` stores the incoming decay bits unchanged, and
//! `cHUDFX_ShowDelayed` stores its `neg.s` (`FpuF32` sign flip) and `-1.0f`; both reach guest
//! memory.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, volatile FPU
//! leftovers (including `f0 = -1.0f` in `ShowDelayed`), and stale caller-saved argument registers
//! for callees that ignore them. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg64, farg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

/// `sprintf(char* dst, const char* fmt, ...)` (0x00417828).
const SPRINTF: u32 = 0x0041_7828;
/// `cHUDFX_SetText(cHUDFX* fx, const char* text)` (0x00117008).
const HUDFX_SET_TEXT: u32 = 0x0011_7008;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// The shared HUD number text buffer (`D_004A5E20`).
const NUMBER_TEXT: u32 = 0x004a_5e20;
/// The `"%d"` format string (`D_004A1070`).
const NUMBER_FORMAT: u32 = 0x004a_1070;

/// `cHUDFX` fields.
const FX_TYPE: u32 = 0x0;
const FX_TIMER: u32 = 0x4;
const FX_DELAY: u32 = 0x8;
const FX_STYLE: u32 = 0xc;
const FX_NUMBER: u32 = 0x14;

/// Constructor value in the state word (`0x34`).
const FX_CTOR_STATE: u64 = 0x34;
/// `-1.0f`, the timer `cHUDFX_ShowDelayed` stores.
const MINUS_ONE: u64 = 0xbf80_0000;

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

// --- cHUDFX_ctor (0x116fa8). -------------------------------------------------------------------

/// `cHUDFX* cHUDFX_ctor(cHUDFX* this)` (0x116fa8): store `0x34` at `this+0` and return the
/// whole incoming `this`.
pub fn chudfx_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    c.sw(this_full as u32, FX_CTOR_STATE);
    this_full
}

// --- cHUDFX_ShowNumber (0x1170a8). -------------------------------------------------------------

/// `void cHUDFX_ShowNumber(cHUDFX* this, int type, int value, float decay, int data)`
/// (0x1170a8): format `value` into the shared number buffer with `sprintf`, set it on `this`
/// with `cHUDFX_SetText`, then store the number, type, timer (decay bits), style and zero delay.
pub fn chudfx_show_number(
    c: &mut Cpu,
    this_full: u64,
    id_full: u64,
    value_full: u64,
    decay: FpuF32,
    data_full: u64,
) -> R<()> {
    let this = this_full as u32;
    call_full(
        c,
        SPRINTF,
        [
            NUMBER_TEXT as u64,
            NUMBER_FORMAT as u64,
            value_full,
            data_full,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        HUDFX_SET_TEXT,
        [this_full, NUMBER_TEXT as u64, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(FX_NUMBER), value_full);
    c.sw(this.wrapping_add(FX_TYPE), id_full);
    c.sw(this.wrapping_add(FX_TIMER), decay.0 as u64);
    c.sw(this.wrapping_add(FX_STYLE), data_full);
    c.sw(this.wrapping_add(FX_DELAY), 0);
    Ok(())
}

// --- cHUDFX_ShowDelayed (0x117138). ------------------------------------------------------------

/// `void cHUDFX_ShowDelayed(cHUDFX* this, int id, const char* text, int data, float decay)`
/// (0x117138): set `text` on `this`, then store the id, style, negated decay, timer `-1.0f` and
/// zero number.
pub fn chudfx_show_delayed_00117138(
    c: &mut Cpu,
    this_full: u64,
    id_full: u64,
    text_full: u64,
    data_full: u64,
    decay: FpuF32,
) -> R<()> {
    let this = this_full as u32;
    call_full(
        c,
        HUDFX_SET_TEXT,
        [this_full, text_full, text_full, data_full, 0, 0, 0, 0],
    )?;
    let delay = -decay;
    c.sw(this.wrapping_add(FX_TYPE), id_full);
    c.sw(this.wrapping_add(FX_STYLE), data_full);
    c.sw(this.wrapping_add(FX_DELAY), delay.0 as u64);
    c.sw(this.wrapping_add(FX_TIMER), MINUS_ONE);
    c.sw(this.wrapping_add(FX_NUMBER), 0);
    Ok(())
}

// --- Adapters (thin register layer). -----------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_chudfx_ctor(c: &mut Cpu) {
    let v = chudfx_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_chudfx_show_number(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = chudfx_show_number(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        farg(c, 0),
        arg64(c, 3),
    );
    done_void(c, ra, r);
}

fn a_chudfx_show_delayed_00117138(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = chudfx_show_delayed_00117138(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        farg(c, 0),
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_6fa8, a_chudfx_ctor, "cHUDFX_ctor"),
    (0x0011_70a8, a_chudfx_show_number, "cHUDFX_ShowNumber"),
    (
        0x0011_7138,
        a_chudfx_show_delayed_00117138,
        "cHUDFX_ShowDelayed",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `hudfx`).
    const GATE: u32 = DATA + 0x3eb0;
    const MAGIC: u32 = 0x5e27_0023;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const OBJ: u32 = FIX + 0x1000;
    const TEXT: u32 = FIX + 0x3100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_string(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(s.len() as u32), 0);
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

    // --- Gated fake callees. -------------------------------------------------------------------

    /// `sprintf` (variadic, format `"%d"`): the fake consumes `a2`, clobbers the caller-saved
    /// argument registers like the real callee, and returns 0.
    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        c.g[V0][0] = 0;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_sprintf,
                prev_cell(fake_sprintf),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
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

    // --- cHUDFX_ctor (0x00116fa8). -------------------------------------------------------------
    // Leaf. Branches: none; 32 seeds cover the 32-bit `0x34` store at this+0, the whole 64-bit
    // `this` returned in v0 with high bits, and arbitrary words around the object.

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s00::f_00116fa8__generated,
        a_chudfx_ctor
    );

    #[test]
    fn chudfx_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_6fa8);
                fill(c, &mut r, OBJ, 0x40 / 4);
                put32(c, OBJ, r.next_u32());
                c.g[A0][0] = ptr_hi(OBJ, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cHUDFX_ShowNumber (0x001170a8). -------------------------------------------------------
    // Branches: none (straight line). Covers `sprintf` with the shared buffer, format and the whole
    // 64-bit value/data lanes (high bits varied), `cHUDFX_SetText` with the whole 64-bit object and
    // buffer pointers, the five field stores in order with whole 64-bit incoming type/value/style
    // truncated to 32-bit words, edge float decay bits stored at +4, and shared-buffer strings of
    // length 0..9 copied by the real `cHUDFX_SetText` loop.

    pair_void!(
        old_show_number,
        new_show_number,
        ssx3_ee::s00::f_001170a8__generated,
        a_chudfx_show_number
    );

    #[test]
    fn chudfx_show_number_boundary() {
        fakes::boundary(old_show_number, new_show_number, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0011_70a8);
            fill(c, &mut r, OBJ, 0x200 / 4);
            let n = (seed % 10) as usize;
            let digits: Vec<u8> = (0..n).map(|i| b'0' + (i as u8 % 10)).collect();
            put_string(c, NUMBER_TEXT, &digits);
            c.g[A0][0] = ptr_hi(OBJ, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- cHUDFX_ShowDelayed (0x00117138). ------------------------------------------------------
    // Branches: none (straight line). Covers `cHUDFX_SetText` with the whole 64-bit object and text
    // pointers (the old body leaves a2=text and a3=data set at the call), the five field stores,
    // the negated decay in f20 (edge floats including +/-0, denormals and exponent-255 patterns),
    // and the real copy loop over seeded strings of length 0..9.

    pair_void!(
        old_show_delayed,
        new_show_delayed,
        ssx3_ee::s00::f_00117138__generated,
        a_chudfx_show_delayed_00117138
    );

    #[test]
    fn chudfx_show_delayed_00117138_boundary() {
        fakes::boundary(old_show_delayed, new_show_delayed, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0011_7138);
            fill(c, &mut r, OBJ, 0x200 / 4);
            let n = (seed % 10) as usize;
            let text: Vec<u8> = (0..n).map(|i| b'a' + (i as u8 % 26)).collect();
            put_string(c, TEXT, &text);
            c.g[A0][0] = ptr_hi(OBJ, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = ptr_hi(TEXT, high_bits(&mut r, seed / 2));
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }
}
