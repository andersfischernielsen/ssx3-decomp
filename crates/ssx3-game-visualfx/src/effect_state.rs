//! HUD effect lifetimes and the per-view lists of lens flare sources.

use crate::abi;
use crate::guest::Addr;
use crate::lensfx_state::{FlareElement, LensFx, element_addr, list_count};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{read_hud_fx, with_hud_fx};

const FINISHED: u32 = 0x34;
const UNTIMED: FpuF32 = FpuF32(0xbf80_0000);
const STEP_BELOW_GP: u32 = 0x7b18;

/// The step word in the literal pool already follows the app rate. Keep the
/// original state as the return value even on the tick that ends the effect.
fn update_hud(c: &mut Cpu, effect: Addr, step_word: Addr) -> (u32, Option<(FpuF32, bool)>) {
    let (state, duration) = read_hud_fx(c, effect.0, |x| {
        (x.id as u32, FpuF32::from_f32(x.max_decay))
    });
    if state == FINISHED {
        return (state, None);
    }
    if duration.eq_s(UNTIMED) {
        return (state, Some((duration, true)));
    }
    let step = step_word.read_fpu(c);
    let elapsed = FpuF32::from_f32(read_hud_fx(c, effect.0, |x| x.cur_decay)) + step;
    let done = duration.le(elapsed);
    with_hud_fx(c, effect.0, |x| {
        x.cur_decay = elapsed.to_f32();
        if done {
            x.id = FINISHED as i32;
        }
    });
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

/// In an element, its source and the words cleared with it.
const SOURCE: u32 = 0x20;
const STATE: u32 = 0x28;
const FLAGS: u32 = 0x2c;

/// Clearing a list leaves its source records intact.
fn clear_sources(c: &mut Cpu, lens: Addr, view: u32) {
    if view < LensFx::LISTS {
        c.object::<LensFx>(lens.0).counts[view as usize] = 0;
    } else {
        // Not a list: the word is inside the first elements.
        let count = LensFx::count_addr(lens.0, view);
        c.lend_span(count, 4, |c| c.bus.write32(count, 0));
    }
}

fn a_clear_sources(c: &mut Cpu) {
    adapt(c, e_clear_sources)
}

fn e_clear_sources(c: &mut Cpu, a: &Args) -> Done {
    clear_sources(c, Addr(a.w(0)), a.w(1));
    Ok(Out::VOID)
}

/// Append one record. The source index product survives in LO and HI.
fn add_source(c: &mut Cpu, lens: Addr, source: u32, view: u32) -> (u32, Addr) {
    let index = list_count(c, lens.0, view) as u32;
    let offset = abi::mult(c, index, FlareElement::SIZE);
    let record = lens.off(view.wrapping_mul(LensFx::LIST_SIZE)).off(offset);
    let element = Addr(element_addr(c, lens.0, view, index));
    let next = if view < LensFx::LISTS && index < LensFx::LIST_LEN {
        let e = c.object::<FlareElement>(element.0);
        e.source = source;
        e.flags = [0; 2];
        e.x_offset = 0;
        let next = index + 1;
        c.object::<LensFx>(lens.0).counts[view as usize] = next as i32;
        next
    } else {
        add_past_lists(c, LensFx::count_addr(lens.0, view), element, source)
    };
    (next, record)
}

/// Append a record outside its list, where it may lie over other elements or its own count:
/// the count is read again after the stores.
fn add_past_lists(c: &mut Cpu, count: u32, element: Addr, source: u32) -> u32 {
    c.lend_span(count, 4, |c| {
        c.lend_span(element.off(SOURCE).0, FlareElement::SIZE - SOURCE, |c| {
            element.off(SOURCE).write_u32(c, source);
            element.off(FLAGS + 2).write_u16(c, 0);
            element.off(FLAGS).write_u16(c, 0);
            element.off(STATE).write_u32(c, 0);
            let next = c.bus.read32(count).wrapping_add(1);
            c.bus.write32(count, next);
            next
        })
    })
}

fn a_add_source(c: &mut Cpu) {
    let (next, record) = add_source(c, Addr(abi::arg(c, 0)), abi::arg(c, 1), abi::arg(c, 2));
    abi::set_ret(c, next);
    abi::set_word(c, V1, record.0);
    abi::ret(c);
}

/// cHUDFX_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_hud_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00116fb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_hud_update)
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
        let effect = Addr(x0);
        let step_word = Addr(abi::r32(c, GP).wrapping_sub(STEP_BELOW_GP));
        let (state, result) = update_hud(c, effect, step_word);
        abi::set_ret(c, state);
        abi::set_word(c, V1, FINISHED);
        if let Some((value, condition)) = result {
            abi::set_fret(c, value);
            abi::set_fcc(c, condition);
        }
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_6fb8, a_hud_update, "cHUDFX_Update"),
    (0x002e_2f98, a_clear_sources, "LensFX_ClearSources"),
    (0x002e_2fa8, a_add_source, "LensFX_AddSource"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fakes, fill, fresh};
    use crate::lensfx_state::{FlareSet, halt_message, live_lens};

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

    /// The body on live objects: the manager, both sets and the first and last elements.
    fn run_live(c: &mut Cpu, entry: GuestFn) {
        let lens = abi::arg(c, 0);
        live_lens(c, lens, 2);
        adopt_stale::<FlareElement>(c, LensFx::element_at(lens, 0, LensFx::LIST_LEN - 1));
        run(c, entry);
    }

    // The clear has no branches. Seed adjacent counts and source words.
    #[test]
    fn lens_fx_clear_sources_boundary() {
        clear_sources_boundary(|c| run(c, a_clear_sources));
    }

    // On live objects the counts of views 0 and 1 are typed and those past them element words.
    #[test]
    fn lens_fx_clear_sources_live() {
        clear_sources_boundary(|c| run_live(c, a_clear_sources));
    }

    fn clear_sources_boundary(typed: GuestFn) {
        fakes::boundary_mapped(
            typed,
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
        add_source_boundary(
            |c| run(c, a_add_source),
            &[&ADDS[..], &ADDS_OVER_SETS].concat(),
        );
    }

    // The same on live objects; the full first list appends over the other list's first element.
    #[test]
    fn lens_fx_add_source_live() {
        add_source_boundary(|c| run_live(c, a_add_source), &ADDS);
    }

    /// The words an append could change in the two typed flare sets.
    fn sets(c: &mut Cpu) -> [([[u32; 4]; 3], [[u32; 7]; 16], u32, [u16; 2], i32, u32); 2] {
        [0, 1].map(|v| {
            c.read_object::<FlareSet, _>(LensFx::set_at(OBJECT, v), |s| {
                (
                    [s.rect, s.clamped, s.sun],
                    s.entries,
                    s.depth,
                    s.flags,
                    s.count,
                    s.intensity,
                )
            })
        })
    }

    // On live objects an append over a flare set halts and changes neither the set nor the count.
    #[test]
    fn lens_fx_add_source_over_a_live_set() {
        for (view, count) in ADDS_OVER_SETS {
            let mut c = fresh();
            let count_at = LensFx::count_addr(OBJECT, view);
            c.bus.write32(count_at, count as u32);
            live_lens(&mut c, OBJECT, 1);
            let before = sets(&mut c);
            for (reg, v) in [(A0, OBJECT), (A1, 0x1234), (A2, view)] {
                c.g[reg][0] = v.into();
            }
            let halt = halt_message(|| a_add_source(&mut c));
            assert_eq!(
                halt,
                format!("LensFX: element {count} of view {view} lies over a flare set")
            );
            assert_eq!(sets(&mut c), before);
            c.flush_objects();
            assert_eq!(c.bus.read32(count_at), count as u32);
        }
    }

    /// View and count before the append.
    const ADDS: [(u32, i32); 10] = [
        (0, 0),
        (1, 1),
        (3, 255),
        (0, 256),
        (2, i32::MAX),
        (1, i32::MIN),
        (1, -1),
        (0, -1),
        (1, -257),
        (10, -2560),
    ];
    const ADDS_OVER_SETS: [(u32, i32); 2] = [(1, 256), (2, 17)];

    fn add_source_boundary(typed: GuestFn, cases: &[(u32, i32)]) {
        fakes::boundary_mapped(
            typed,
            cases.len() as u32 * 2,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002e_2fa8);
                let (view, count) = cases[(seed / 2) as usize];
                let element = LensFx::element_at(OBJECT, view, count as u32);
                fill(c, &mut r, element + 0x18, 8);
                c.bus
                    .write32(LensFx::count_addr(OBJECT, view), count as u32);
                c.g[A1][0] = 0xd9aa_0123_8765_4321;
                c.g[A2][0] = 0xfac1_0123_0000_0000 | u64::from(view);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
