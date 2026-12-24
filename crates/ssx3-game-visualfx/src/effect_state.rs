//! HUD effect lifetimes and the per-view lists of lens flare sources.

use crate::abi;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, V1};
use ssx3_ee_rt::funcs::GuestFn;

const FINISHED: u32 = 0x34;
const UNTIMED: FpuF32 = FpuF32(0xbf80_0000);
const DURATION: u32 = 4;
const ELAPSED: u32 = 8;
const STEP_BELOW_GP: u32 = 0x7b18;

/// The step word in the literal pool already follows the app rate. Keep the
/// original state as the return value even on the tick that ends the effect.
fn update_hud(c: &mut Cpu, effect: Addr, step_word: Addr) -> (u32, Option<(FpuF32, bool)>) {
    let state = effect.read_u32(c);
    if state == FINISHED {
        return (state, None);
    }
    let duration = effect.off(DURATION).read_fpu(c);
    if duration.eq_s(UNTIMED) {
        return (state, Some((duration, true)));
    }
    let step = step_word.read_fpu(c);
    let elapsed = effect.off(ELAPSED).read_fpu(c) + step;
    let done = duration.le(elapsed);
    effect.off(ELAPSED).write_fpu(c, elapsed);
    if done {
        effect.write_u32(c, FINISHED);
    }
    (state, Some((elapsed, done)))
}

fn a_hud_update(c: &mut Cpu) {
    let effect = Addr(abi::arg(c, 0));
    let step_word = Addr(abi::r32(c, GP).wrapping_sub(STEP_BELOW_GP));
    let (state, result) = update_hud(c, effect, step_word);
    abi::set_ret(c, state);
    abi::set_word(c, V1, FINISHED);
    if let Some((value, condition)) = result {
        abi::set_fret(c, value);
        abi::set_fcc(c, condition);
    }
    abi::ret(c);
}

const COUNTS: u32 = 0x60;
const VIEW_STRIDE: u32 = 0x3000;
const SOURCE_STRIDE: u32 = 0x30;
const SOURCE: u32 = 0x88;
const STATE: u32 = 0x90;
const FLAGS: u32 = 0x94;

fn source_count(lens: Addr, view: u32) -> Addr {
    lens.off(COUNTS).off(view << 2)
}

/// Clearing a list leaves its source records intact.
fn clear_sources(c: &mut Cpu, lens: Addr, view: u32) {
    source_count(lens, view).write_u32(c, 0);
}

fn a_clear_sources(c: &mut Cpu) {
    clear_sources(c, Addr(abi::arg(c, 0)), abi::arg(c, 1));
    abi::ret(c);
}

/// Append one record. The source index product survives in LO and HI.
/// Re-read the count after the stores in case the record overlaps it.
fn add_source(c: &mut Cpu, lens: Addr, source: u32, view: u32) -> (u32, Addr) {
    let count = source_count(lens, view);
    let index = count.read_u32(c);
    let offset = abi::mult(c, index, SOURCE_STRIDE);
    let record = lens.off(view.wrapping_mul(VIEW_STRIDE)).off(offset);
    record.off(SOURCE).write_u32(c, source);
    record.off(FLAGS + 2).write_u16(c, 0);
    record.off(FLAGS).write_u16(c, 0);
    record.off(STATE).write_u32(c, 0);
    let next = count.read_u32(c).wrapping_add(1);
    count.write_u32(c, next);
    (next, record)
}

fn a_add_source(c: &mut Cpu) {
    let (next, record) = add_source(c, Addr(abi::arg(c, 0)), abi::arg(c, 1), abi::arg(c, 2));
    abi::set_ret(c, next);
    abi::set_word(c, V1, record.0);
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_6fb8, a_hud_update, "cHUDFX_Update"),
    (0x002e_2f98, a_clear_sources, "LensFX_ClearSources"),
    (0x002e_2fa8, a_add_source, "LensFX_AddSource"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, Rng, fakes, fill, fresh};
    use crate::ssx3_ee::{s00, s09};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, SP, V0};
    use ssx3_game_base::tick;

    const RESULT: u32 = DATA + 0x70_1000;
    const OBJECT: u32 = RESULT + 0x100;
    const STEP: u32 = 0x0049_b5d8;

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, entry.into(), 0);
        c.pc = entry;
        c.g[RA][0] |= 0x1a23_4567_0000_0000;
        let alias = if seed & 1 == 0 { 0 } else { 0x8000_0000 };
        c.g[A0][0] = 0xaeca_1234_0000_0000 | u64::from(OBJECT | alias);
        fill(c, &mut r, OBJECT, 0x60);
        r
    }

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            let bits = abi::gpr128(c, reg);
            c.bus.write128(RESULT + i as u32 * 16, bits);
        }
        c.bus.write32(RESULT + 0x40, c.pc);
        c.bus.write32(RESULT + 0x44, c.f[0]);
        c.bus.write32(RESULT + 0x50, c.fcr31);
        c.bus.write64(RESULT + 0x58, c.lo[0]);
        c.bus.write64(RESULT + 0x60, c.hi[0]);
    }

    // Finished, untimed, and one tick before, on and after the deadline.
    // Include negative states, a relocated pool, zero steps and FPU edges.
    #[test]
    fn hud_fx_update_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s00::f_00116fb8__generated),
            |c| run(c, a_hud_update),
            64,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0011_6fb8);
                let (state, duration, elapsed, step) = match seed % 8 {
                    0 => (0x34, 0x3f80_0000, 0, tick::STEP_60),
                    1 => (0x33, 0xbf80_0000, 0x4040_0000, tick::STEP_60),
                    2 => (0x35, 0x3f80_0000, 0, tick::STEP_60),
                    3 => (0x8000_0034, tick::STEP_60, 0, tick::STEP_60),
                    4 => (7, tick::STEP_60, tick::STEP_60, tick::STEP_60),
                    5 => (u32::MAX, 0, 0x8000_0000, 0),
                    _ => (r.next_u32(), r.edge_f32(), r.edge_f32(), r.edge_f32()),
                };
                let displacement = if seed & 8 == 0 { 0 } else { 0x200 };
                c.g[GP][0] = u64::from(GAME_GP + displacement);
                c.bus.write32(STEP + displacement, step);
                c.bus.write32(OBJECT, state);
                c.bus.write32(OBJECT + 4, duration);
                c.bus.write32(OBJECT + 8, elapsed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn hud_fx_uses_app_step() {
        for hz in [120, 240] {
            let mut c = fresh();
            tick::set_for_test(&mut c, hz);
            assert_eq!(tick::rate(&mut c), hz);
            c.g[GP][0] = GAME_GP.into();
            c.g[A0][0] = OBJECT.into();
            c.bus.write32(STEP, tick::step_bits(hz));
            c.bus.write32(OBJECT, 7);
            // Two steps have an exactly representable sum at both rates.
            c.bus.write32(OBJECT + 4, tick::step_bits(hz / 2));
            for i in 1..=2 {
                a_hud_update(&mut c);
                let expected = if i == 2 { 0x34 } else { 7 };
                assert_eq!(c.bus.read32(OBJECT), expected);
                assert_eq!(c.g[V0][0], 7);
                assert_eq!(c.f[0], c.bus.read32(OBJECT + 8));
                if i == 1 {
                    assert_eq!(c.f[0], tick::step_bits(hz));
                }
            }
        }
    }

    // The clear has no branches. Seed adjacent counts and source words.
    #[test]
    fn lens_fx_clear_sources_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s09::f_002e2f98__generated),
            |c| run(c, a_clear_sources),
            16,
            &|c, seed| {
                setup(c, seed, 0x002e_2f98);
                let view = [0u32, 1, 2, 3, 4, 63, u32::MAX, 0x4000_0001][(seed / 2) as usize];
                c.g[A1][0] = 0x185a_eb11_0000_0000 | u64::from(view);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // First and last slots, signed product and count wrap, and three
    // overlaps where the count becomes the state, flags or source word.
    #[test]
    fn lens_fx_add_source_boundary() {
        let cases: [(u32, i32); 10] = [
            (0, 0),
            (1, 1),
            (2, 17),
            (3, 255),
            (2, i32::MAX),
            (1, i32::MIN),
            (1, -1),
            (0, -1),
            (1, -257),
            (10, -2560),
        ];
        fakes::boundary_mapped(
            |c| run(c, s09::f_002e2fa8__generated),
            |c| run(c, a_add_source),
            cases.len() as u32 * 2,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002e_2fa8);
                let (view, count) = cases[(seed / 2) as usize];
                let base = (OBJECT + view * 0x3000).wrapping_add((count as u32).wrapping_mul(0x30));
                fill(c, &mut r, base + 0x80, 8);
                c.bus.write32(OBJECT + 0x60 + view * 4, count as u32);
                c.g[A1][0] = 0xd9aa_0123_8765_4321;
                c.g[A2][0] = 0xfac1_0123_0000_0000 | u64::from(view);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
