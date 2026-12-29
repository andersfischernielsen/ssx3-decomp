//! The irradiance set builders of `cIrradiance`: `Irradiance_Clear` and `Irradiance_BuildSH`
//! (the sky's ambient entry and the sun's camera-relative light into a set's spherical-harmonic
//! coefficients).
//!
//! The irradiance sets stay in guest RAM where the register-level code still reads them, through
//! named offsets; a set that lives as a typed `cIrradiance` is cleared typed.
//!
//! Calls into code that is still register-level (`Irradiance_AddScaled`,
//! `Irradiance_AddCameraRelativeLight`) stay `gcall` by address; their float argument is set
//! where the old body set it. Every callee takes one to three words (audited: none reads a
//! register the old body did not set).
//!
//! Not reproduced on purpose: cycle charges, stack frames, the saved registers and the leftovers
//! in registers.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::lighting::{Irradiance, with_irradiance};

type R<T> = Result<T, Unwound>;

/// End of plain RAM (the 32 MiB at address 0; the other windows alias it).
const RAM_END: u32 = 0x0200_0000;

const GP: u32 = 0x004a_30f0;

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// The RAM offset of `[addr, addr + len)` when all of it is plain RAM.
fn ram_span(addr: u32, len: u32) -> Option<usize> {
    (addr as u64 + len as u64 <= RAM_END as u64).then_some(addr as usize)
}

/// Mark the pages of `len` bytes written at RAM offset `at` (the snapshot and test page sets).
fn mark_span(c: &mut Cpu, at: usize, len: usize) {
    if len == 0 {
        return;
    }
    let end = at + len;
    let mut o = at;
    while o < end {
        c.bus.mark(o);
        o = (o | 0xfff) + 1;
    }
}

// --- Irradiance. --------------------------------------------------------------------------------

const IRRADIANCE_ADD_SCALED: u32 = 0x0038_9590;
const IRRADIANCE_ADD_CAMERA_RELATIVE_LIGHT: u32 = 0x0038_9cb8;
/// An irradiance set: ten quadwords of coefficients.
const IRRADIANCE_SIZE: u32 = 0xa0;
/// The sky's set of irradiance entries (`count` at `+4`) and the colour its ambient entry is
/// scaled by; the index of the entry in use is the word at `gp + 0x12d4`.
const SKY_SET: u32 = 0x0050_47f8;
const SKY_COUNT_AT: u32 = 4;
const SKY_AMBIENT_COLOUR: u32 = 0x0050_4810;
const SKY_ENTRY_INDEX: u32 = GP + 0x12d4;
const ONE: u32 = 0x3f80_0000;

/// `void Irradiance_Clear(Irradiance* irr)` (0x389260): zero the ten records (0xa0 bytes), as
/// word stores. A set that lives as a typed `cIrradiance` (the rider's at `rider + 0x7c0`, the
/// world light manager's) is cleared typed; any other address keeps the old word stores (the
/// store address is word-aligned, also through the aliases of RAM).
pub fn irradiance_clear(c: &mut Cpu, irr: u32) {
    if c.live_object::<Irradiance>(irr).is_some() {
        with_irradiance(c, irr, |s| s.vectors = [[0.0; 4]; 10]);
        return;
    }
    if let Some(at) = ram_span(irr & !3, IRRADIANCE_SIZE) {
        c.bus.ram[at..at + IRRADIANCE_SIZE as usize].fill(0);
        mark_span(c, at, IRRADIANCE_SIZE as usize);
    } else {
        for i in 0..IRRADIANCE_SIZE / 4 {
            c.bus.write32(irr.wrapping_add(4 * i), 0);
        }
    }
}

/// `void Irradiance_BuildSH(Irradiance* irr, Light* sun)` (0x389c38): clear the coefficients,
/// add the sky's ambient entry (the one the index word names, clamped to the set) scaled by 1.0,
/// then add the sun's camera-relative light when there is one.
pub fn irradiance_build_sh(c: &mut Cpu, irr: u32, sun: u32) -> R<()> {
    call_irradiance_clear(c, irr)?;
    if rd(c, SKY_SET + SKY_COUNT_AT) as i32 > 0 {
        let index = rd(c, SKY_ENTRY_INDEX);
        let entry = crate::irradiance_samples::call_get_entry(c, SKY_SET, index)?;
        c.f[12] = ONE;
        gcall(c, IRRADIANCE_ADD_SCALED, [irr, entry, SKY_AMBIENT_COLOUR])?;
    }
    if sun != 0 {
        c.f[12] = ONE;
        gcall(c, IRRADIANCE_ADD_CAMERA_RELATIVE_LIGHT, [irr, sun])?;
    }
    Ok(())
}

// --- Adapters. ----------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound) and leave the integer result.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_irradiance_clear(c: &mut Cpu) {
    irradiance_clear(c, arg(c, 0));
    ret(c);
}

fn a_irradiance_build_sh(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = irradiance_build_sh(c, arg(c, 0), arg(c, 1));
    done(c, ra, r.map(|()| 0));
}

/// Irradiance_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_irradiance_clear(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00389260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_irradiance_clear)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        irradiance_clear(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// The replacements of this unit: (address, adapter, name).
/// Irradiance_BuildSH called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_irradiance_build_sh(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00389c38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_irradiance_build_sh)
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
        let r = irradiance_build_sh(c, x0, x1);
        done(c, ra, r.map(|()| 0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_9260, a_irradiance_clear, "Irradiance_Clear"),
    (0x0038_9c38, a_irradiance_build_sh, "Irradiance_BuildSH"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// The controller's sequencer block pointer (`fake_collect` switches it).
    const AC_LAYERS: u32 = 0x50;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x6d0;
    const MAGIC: u32 = 0x4e38_4504;
    /// The controller `fake_collect` writes to.
    const SELF: u32 = DATA + 0x8_8000;
    /// The irradiance set, its sun and the sky's entries.
    const IRR: u32 = DATA + 0x8_a000;
    const SUN: u32 = DATA + 0x8_a200;
    const ENTRIES: u32 = DATA + 0x8_a400;
    /// The fakes' records.
    const REC: u32 = DATA + 0x8_b000;
    const ANS: u32 = DATA + 0x8_b100;
    /// The room of the pose tracks (`AnimController_EvaluatePose`).
    const MAX_TRACKS: u32 = 0x40;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// The same RAM seen through the other windows (the bus path), one time in six.
    fn alias(r: &mut Rng) -> u32 {
        pick(r, &[0, 0, 0, 0, 0x2000_0000, 0x8000_0000, 0xa000_0000])
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `Irradiance_Clear`: the set at every word alignment, through the alias of RAM, over
    /// random words around it.
    #[test]
    fn irradiance_clear_boundary() {
        fakes::boundary_mapped(
            a_irradiance_clear,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ 0x9260, 0);
                c.pc = 0x0038_9260;
                fill(c, &mut r, IRR - 0x40, 0x80);
                let at = IRR + pick(&mut r, &[0, 0, 0, 4, 1, 3, 16]);
                let at = at.wrapping_add(alias(&mut r));
                // About half the seeds: the set at `IRR` is a typed `cIrradiance` (the typed
                // clear); the others keep the old word stores at every alignment and alias.
                if seed % 2 == 0 {
                    c.object::<Irradiance>(IRR);
                    args(c, &[IRR]);
                } else {
                    args(c, &[at]);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_4418, fake_collect, prev_cell(fake_collect));
        hook(0x0030_f2b0, fake_blend, prev_cell(fake_blend));
        hook(0x0038_9cb8, fake_light, prev_cell(fake_light));
        c.bus.write32(GATE, MAGIC);
        put32(c, REC, 0);
    }

    /// `AnimSeqList_CollectTracks` answers the wanted count of its list (the room it was given
    /// at most), and on its second call switches the controller to another lists pointer
    /// (`REC + 4`, when set): the lists pointer is read again for each layer.
    fn fake_collect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_collect));
        }
        let list = c.g[A0][0] as u32;
        let room = c.g[A2][0] as u32;
        let want = c.bus.read32(ANS + 4 * ((list >> 3) & 15));
        let v = if room <= MAX_TRACKS {
            want % (room + 1)
        } else {
            want % 8
        };
        let calls = c.bus.read32(REC);
        c.bus.write32(REC, calls + 1);
        let switch = c.bus.read32(REC + 4);
        if calls == 1 && switch != 0 {
            c.bus.write32(SELF + AC_LAYERS, switch);
        }
        answer(c, v);
    }

    fn fake_blend(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_blend));
        }
        answer(c, 0);
    }

    /// `Irradiance_AddCameraRelativeLight` records its arguments and the scale.
    fn fake_light(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_light));
        }
        let n = c.bus.read32(REC);
        let at = REC + 0x10 + 0x10 * n;
        let (a0, a1, f12) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.f[12]);
        c.bus.write32(at, a0);
        c.bus.write32(at + 4, a1);
        c.bus.write32(at + 8, f12);
        c.bus.write32(REC, n + 1);
        answer(c, 0);
    }

    /// `Irradiance_BuildSH`: the real `Irradiance_Clear`, `Irradiance_GetEntry` and
    /// `Irradiance_AddScaled` over a sky with 0 (nothing added), negative and 1 to 4 entries,
    /// the index inside, past the end and negative; a sun or none (the camera-relative light is
    /// a fake that records its arguments and the scale).
    #[test]
    fn irradiance_build_sh_boundary() {
        fakes::boundary_mapped(
            a_irradiance_build_sh,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ 0x9c38, 0);
                c.pc = 0x0038_9c38;
                arm(c);
                for i in 0..0x80 {
                    let v = r.f32(100.0);
                    put32(c, IRR - 0x40 + 4 * i, v);
                }
                for i in 0..0x90 {
                    let v = r.f32(100.0);
                    put32(c, ENTRIES - 0xa0 + 4 * i, v);
                }
                for i in 0..0x10 {
                    let v = r.f32(10.0);
                    put32(c, SKY_SET + 4 * i, v);
                }
                let count = pick(&mut r, &[u32::MAX, 0, 1, 2, 3, 4, 4]);
                put32(c, SKY_SET + SKY_COUNT_AT, count);
                put32(c, SKY_SET + 8, ENTRIES);
                let index = pick(&mut r, &[0, 1, 2, 3, 7, u32::MAX]);
                put32(c, GAME_GP + 0x12d4, index);
                let sun = pick(&mut r, &[0, 0, SUN]);
                args(c, &[IRR, sun]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
