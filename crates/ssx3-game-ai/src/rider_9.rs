//! `src/ai/ai.cpp`, native (cluster n7, list `list-n7-ai-rider-9`): `Rider_UpdateBoostTimers`.
//!
//! The rider fields go through the typed `Rider` (`read_rider`/`with_rider`). The step (the
//! frame's `dt` times 1/60) and every intermediate value are Rust values.
//!
//! Floats: all FPU code (`mul.s`, `sub.s`, `add.s`, `neg.s`, the compares) goes through
//! [`FpuF32`] in the old operation order. The `.lit4` constants are read through `gp` as the old
//! body does.
//!
//! Not reproduced on purpose: cycle charges, the old frame (`s0`, `f20`, `ra` saves), FPR and FCC
//! leftovers. `f12` is set to zero before the `Rider_SetTimedEvent` call, as the old body's
//! compare leaves it. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_rider, with_rider};

type R<T> = Result<T, Unwound>;

/// `void Rider_SetTimedEvent(Rider*, int event)` (the event time in `f12`).
const SET_TIMED_EVENT: u32 = 0x0010_e028;

/// The rider base object (its vtable pointer is its first word); it stays in guest RAM.
const R_BASE: u32 = 0x6c0;
/// The slot of the base's vtable called every frame (`+0x48`).
const BASE_HOOK_SLOT: u32 = 9;

/// `.lit4` words (`gp`-relative): 1/60 (the per-frame step, the timer threshold and the
/// one-frame boost), and the scale decay rates of kind 1 (0.005) and kind 2 (0.024).
const LIT_PER_FRAME: u32 = 0x7958;
const LIT_TIMER_LIMIT: u32 = 0x7954;
const LIT_ONE_FRAME: u32 = 0x7950;
const LIT_RATE_KIND1: u32 = 0x794c;
const LIT_RATE_KIND2: u32 = 0x7948;

/// The sub-state in which the boost may be raised to one frame (12), and the one without
/// scale decay (6); main state 1 is the other "in the air" case; phase 10 restarts the boost.
const MAIN_STATE_AIR: u32 = 1;
const SUB_STATE_AIR: u32 = 12;
const SUB_STATE_NO_DECAY: u32 = 6;
const PHASE_RESTART: u32 = 10;
const PHASE_BOOSTING: u32 = 5;
/// The timed event fired when the boost runs out.
const EVENT_BOOST_END: u32 = 6;
/// 20.0: the restarted boost amount.
const RESTART_AMOUNT: u32 = 0x41a0_0000;

fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    FpuF32(c.lw(gp.wrapping_sub(off)) as u32)
}

/// `x` moved towards zero by `step` (`step < x`: `x - step`; below `-step`: `x + step`; else 0).
fn decay(x: FpuF32, step: FpuF32) -> FpuF32 {
    if step.lt(x) {
        x - step
    } else if x.lt(-step) {
        x + step
    } else {
        FpuF32::ZERO
    }
}

/// `void Rider_UpdateBoostTimers(Rider* r)` (0x1200d0): decays the two boost timers
/// (`+0x2e8`/`+0x2ec`) toward zero by the frame's `dt`, then drives the boost chain: the rider
/// base's vtable slot `+0x48` runs first; a boost amount (`+0x2f0`) below one frame is raised to
/// one frame while in the air (main state 1 or sub-state 12) or else decayed, firing timed event 6
/// when it reaches 0; phase 10 restarts the boost at 20 once the amount ran out; otherwise the
/// effect scale (`+0x2f8`) is reset (kind 0) or decayed (kinds 1 and 2, unless sub-state 6).
pub fn rider_update_boost_timers(c: &mut Cpu, r: u32) -> R<()> {
    let per_frame = lit(c, LIT_PER_FRAME);
    let (delta, a) = read_rider(c, r, |x| {
        (
            FpuF32::from_f32(x.time_scale),
            FpuF32::from_f32(x.power_up_boost_timer),
        )
    });
    let step = delta * per_frame;

    let new_a = decay(a, step);
    let b = read_rider(c, r, |x| FpuF32::from_f32(x.power_up_trick_timer));
    let limit = lit(c, LIT_TIMER_LIMIT);
    with_rider(c, r, |x| x.power_up_boost_timer = new_a.to_f32());
    // The second timer decays, except when it is not over the limit and the rider is in the air
    // (main state 1).
    let hold_b =
        !limit.lt(b) && crate::rider_accessors::call_get_main_state(c, r)? == MAIN_STATE_AIR;
    if !hold_b {
        with_rider(c, r, |x| {
            let v = decay(FpuF32::from_f32(x.power_up_trick_timer), step);
            x.power_up_trick_timer = v.to_f32();
        });
    }

    // The base's per-frame hook: `this = base + delta`, `a1 = base`.
    let base = r.wrapping_add(R_BASE);
    gvcall(c, base, 0, BASE_HOOK_SLOT, &[base])?;

    // The boost amount: raise to one frame, or decay.
    let in_air = if crate::rider_accessors::call_get_main_state(c, r)? == MAIN_STATE_AIR {
        true
    } else {
        crate::rider_accessors::call_get_sub_state(c, r)? == SUB_STATE_AIR
    };
    let mut give_up = true;
    if in_air {
        let amount = read_rider(c, r, |x| FpuF32::from_f32(x.uber_timer));
        if FpuF32::ZERO.lt(amount) {
            let one_frame = lit(c, LIT_ONE_FRAME);
            if amount.le(one_frame) {
                with_rider(c, r, |x| x.uber_timer = one_frame.to_f32());
                give_up = false;
            }
        }
    }
    if give_up {
        let amount = read_rider(c, r, |x| FpuF32::from_f32(x.uber_timer));
        if FpuF32::ZERO.lt(amount) {
            let left = decay(amount, step);
            // The old compare leaves zero in `f12`.
            c.f[12] = 0;
            with_rider(c, r, |x| x.uber_timer = left.to_f32());
            if left.eq_s(FpuF32::ZERO) {
                gcall(c, SET_TIMED_EVENT, [r, EVENT_BOOST_END])?;
            }
        }
    }

    // Phase 10 restarts the boost, else the effect scale by kind.
    let phase = read_rider(c, r, |x| x.uber_level as u32);
    if phase == PHASE_RESTART {
        let amount = read_rider(c, r, |x| FpuF32::from_f32(x.uber_timer));
        with_rider(c, r, |x| x.boost_power_bar = FpuF32::ONE.to_f32());
        if amount.eq_s(FpuF32::ZERO) {
            with_rider(c, r, |x| {
                x.uber_level = PHASE_BOOSTING as i32;
                x.uber_timer = FpuF32(RESTART_AMOUNT).to_f32();
            });
        }
    } else {
        let kind = read_rider(c, r, |x| x.boost_mode);
        match kind {
            0 => with_rider(c, r, |x| x.boost_power_bar = FpuF32::ONE.to_f32()),
            1 | 2 if crate::rider_accessors::call_get_sub_state(c, r)? != SUB_STATE_NO_DECAY => {
                let off = if kind == 1 {
                    LIT_RATE_KIND1
                } else {
                    LIT_RATE_KIND2
                };
                let rate = lit(c, off);
                let dec = step * rate;
                with_rider(c, r, |x| {
                    let v = decay(FpuF32::from_f32(x.boost_power_bar), dec);
                    x.boost_power_bar = v.to_f32();
                });
            }
            _ => {}
        }
    }
    Ok(())
}

fn a_rider_update_boost_timers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_update_boost_timers(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_UpdateBoostTimers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_boost_timers(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001200d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_boost_timers)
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
        let ra = c.g[RA][0];
        let r = rider_update_boost_timers(c, x0);
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0012_00d0,
    a_rider_update_boost_timers,
    "Rider_UpdateBoostTimers",
)];

#[cfg(test)]
mod tests {
    use super::*;
    const R_BOOST_A: u32 = 0x2e8;
    const R_BOOST_B: u32 = 0x2ec;
    const R_BOOST: u32 = 0x2f0;
    const R_BOOST_PHASE: u32 = 0x2f4;
    const R_BOOST_SCALE: u32 = 0x2f8;
    const R_DELTA_TIME: u32 = 0x300;
    const R_BOOST_KIND: u32 = 0x304;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image};
    use ssx3_ee_rt::cpu::sx;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x65a0;
    const MAGIC: u32 = 0x5e07_005a;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x30000;
    const VT: u32 = DATA + 0x31000;
    /// Answers of `Rider_GetMainState` (first, second) and `Rider_GetSubState` (first, second),
    /// and their call counters.
    const FX: u32 = DATA + 0x32000;
    const FX_MAIN: u32 = FX;
    const FX_MAIN_N: u32 = FX + 0x10;
    const FX_SUB: u32 = FX + 0x20;
    const FX_SUB_N: u32 = FX + 0x30;
    /// What the fakes write what they were handed to.
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;

    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let a0 = reg32(c, A0);
            let n = c.bus.read32(FX_MAIN_N);
            c.bus.write32(FX_MAIN_N, n + 1);
            rec_words(c, &[1, a0]);
            c.bus.read32(FX_MAIN + 4 * n.min(1))
        }
        fake_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let a0 = reg32(c, A0);
            let n = c.bus.read32(FX_SUB_N);
            c.bus.write32(FX_SUB_N, n + 1);
            rec_words(c, &[2, a0]);
            c.bus.read32(FX_SUB + 4 * n.min(1))
        }
        fake_timed_event s00 OVERRIDE_0010E028 f_0010e028__generated |c| {
            let (a0, a1, f12, f13) = (reg32(c, A0), reg32(c, A1), c.f[12], c.f[13]);
            rec_words(c, &[3, a0, a1, f12, f13]);
            0
        }
        // The target of the base's vtable slot (stands in for a guest method).
        fake_hook s00 OVERRIDE_00106828 f_00106828__generated |c| {
            // The method takes `this` and the base only: a2/a3 are stale in the old body.
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[4, a0, a1]);
            0
        }
    }

    fn new(c: &mut Cpu) {
        a_rider_update_boost_timers(c);
    }

    /// A float of a few magnitudes around `step`, either sign, sometimes an edge value.
    fn timer(r: &mut Rng, step: f32) -> u32 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => r.edge_f32(),
            2 => f32::to_bits(step),
            3 => f32::to_bits(-step),
            4 => r.f32(step * 0.5),
            5 => r.f32(step * 4.0),
            6 => r.f32(1.0),
            _ => r.f32(30.0),
        }
    }

    /// `Rider_UpdateBoostTimers`. By seed: `dt` 1.0 or 0.05 or an edge float or zero (the step is
    /// 1/60, smaller, or odd); both timers around plus and minus the step (the decay's three
    /// outcomes each), above and below the limit (so the main-state query runs or not); the
    /// main-state answers 1 or not, first and second; the sub-state answers 12 / 6 / other; the
    /// boost amount zero, in `(0, 1/60]`, exactly the step or 1/60, above, negative, large (the
    /// clamp, the decay, the decay to zero firing the event, both compares both ways); the phase
    /// 10 (amount zero or not) or another; the kind -1..4 (every scale branch, the decay both
    /// ways, sub-state 6 skipping the decay); the vtable delta signed. Not reachable: none
    /// (a callee unwinding is covered by the machine's unwind index).
    #[test]
    fn rider_update_boost_timers_boundary() {
        fakes::boundary_mapped(
            new,
            1600,
            &|c, seed| {
                c.pc = 0x0012_00d0;
                let mut r = fakes::machine(c, seed, 0x5e07_005a_0000 ^ 0x1200d0, 4);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                let dt_bits = match r.next_u32() % 6 {
                    0 | 1 | 2 => 1.0f32.to_bits(),
                    3 => 0.05f32.to_bits(),
                    4 => r.edge_f32(),
                    _ => 0,
                };
                let dt = FpuF32(dt_bits);
                let step = (dt * FpuF32::from_f32(1.0 / 60.0)).to_f32();
                let step = if step.is_finite() && step.abs() > 1e-6 && step.abs() < 100.0 {
                    step.abs()
                } else {
                    1.0 / 60.0
                };
                for off in (0..0x700).step_by(4) {
                    let w = r.next_u32();
                    c.bus.write32(RIDER + off, w);
                }
                c.bus.write32(RIDER + R_DELTA_TIME, dt_bits);
                let ta = timer(&mut r, step);
                let tb = timer(&mut r, step);
                c.bus.write32(RIDER + R_BOOST_A, ta);
                c.bus.write32(RIDER + R_BOOST_B, tb);
                let amount = match r.next_u32() % 9 {
                    0 => 0,
                    1 => r.f32(1.0 / 60.0) & 0x7fff_ffff,
                    2 => f32::to_bits(step),
                    3 => f32::to_bits(1.0 / 60.0),
                    4 => f32::to_bits(1.0 / 60.0 + 0.001),
                    5 => r.f32(1.0) | 0x8000_0000,
                    6 => r.f32(30.0),
                    7 => r.edge_f32(),
                    _ => r.f32(step * 0.9) & 0x7fff_ffff,
                };
                c.bus.write32(RIDER + R_BOOST, amount);
                let phase = if r.next_u32() % 3 == 0 {
                    10
                } else {
                    r.next_u32() % 4
                };
                c.bus.write32(RIDER + R_BOOST_PHASE, phase);
                let scale = timer(&mut r, 0.3);
                c.bus.write32(RIDER + R_BOOST_SCALE, scale);
                let kind = (r.next_u32() % 7) as i32 - 1;
                c.bus.write32(RIDER + R_BOOST_KIND, kind as u32);
                c.bus.write32(RIDER + R_BASE, VT);
                let delta = (r.next_u32() % 0x400) as i16 - 0x200;
                c.bus.write32(
                    VT + 0x48,
                    (delta as u16 as u32) | (r.next_u32() & 0xffff_0000),
                );
                c.bus.write32(VT + 0x4c, 0x0010_6828);
                let main = |r: &mut Rng| {
                    if r.next_u32() % 3 == 0 {
                        1
                    } else {
                        r.next_u32() % 3
                    }
                };
                let m0 = main(&mut r);
                let m1 = main(&mut r);
                c.bus.write32(FX_MAIN, m0);
                c.bus.write32(FX_MAIN + 4, m1);
                c.bus.write32(FX_MAIN_N, 0);
                let sub = |r: &mut Rng| match r.next_u32() % 4 {
                    0 => 12,
                    1 => 6,
                    _ => r.next_u32() % 12,
                };
                let s0 = sub(&mut r);
                let s1 = sub(&mut r);
                c.bus.write32(FX_SUB, s0);
                c.bus.write32(FX_SUB + 4, s1);
                c.bus.write32(FX_SUB_N, 0);
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
