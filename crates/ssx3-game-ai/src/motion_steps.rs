//! Entering and leaving rider states: what each one resets in the rider's
//! eased parameters, and the velocity that starts a handplant.
//!
//! The states read their rider pointer (the part's `_vb$6cRider` word, through `vbase`:
//! typed once the handler adopts it) again before each group of stores, as the old bodies
//! did, so a store that reaches the pointer's guest word redirects the groups after it.

use crate::abi::{arg, ret, set_fret, set_ret};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::{
    Cpu,
    cpu::{
        reg::{A0, GP, V0},
        sx,
    },
    funcs::GuestFn,
};
use ssx3_game_base::race::rider_handler::{read_handplant_motion, with_railslide_control};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0012_fe98, exit_board_press, "RiderBoardPressSub_Exit"),
    (0x0013_1d08, enter_railslide_sub, "RiderRailslideSub_Enter"),
    (
        0x0013_6978,
        post_update_static,
        "RiderStaticState_PostUpdate",
    ),
    (0x0013_8b48, enter_handplant, "RiderHandplantState_Enter"),
    (0x0013_c5a0, exit_railslide, "RiderRailslideState_Exit"),
];

// The rider's eased parameters (its `slewed` channels): the current value, the most it may
// move per tick and the value it moves to.
const BODY_LEAN: usize = 1;
const RAIL_POSE: usize = 9;
const PRESS_AMOUNT: usize = 10;
const PRESS_PIVOT: usize = 11;

/// Let a parameter move to `target` by at most `step` per tick.
fn ease_to(c: &mut Cpu, rider: Addr, parameter: usize, step: FpuF32, target: FpuF32) {
    with_rider(c, rider.0, |r| {
        r.slewed[parameter].rate = step.to_f32();
        r.slewed[parameter].target = target.to_f32();
    });
}

/// The step of a parameter that moves two units per second. The game's
/// constant holds it for 60 ticks per second only.
fn two_per_second(c: &mut Cpu, constant: u32) -> FpuF32 {
    if tick::rate(c) == 60 {
        Addr(constant).read_fpu(c)
    } else {
        FpuF32::from_f32(tick::dt(c) * 2.0)
    }
}

/// End a board press and let its pivot and amount return to zero. Returns
/// the rider whose pivot was reset.
fn board_press_exit(c: &mut Cpu, state: u32, gp: u32) -> u32 {
    const RIDER: u32 = 0x14;
    const PIVOT_STEP_GP: u32 = 0x76d4;
    const AMOUNT_STEP_GP: u32 = 0x76d0;
    let rider_pointer = state.wrapping_add(RIDER);
    let pressing = Addr(vbase(c, rider_pointer));
    let pivot_step = Addr(gp.wrapping_sub(PIVOT_STEP_GP)).read_fpu(c);
    with_rider(c, pressing.0, |r| r.press_mode = 0);
    let amount_step = two_per_second(c, gp.wrapping_sub(AMOUNT_STEP_GP));
    let pivoting = Addr(vbase(c, rider_pointer));
    ease_to(c, pivoting, PRESS_PIVOT, pivot_step, FpuF32::ZERO);
    let last = Addr(vbase(c, rider_pointer));
    ease_to(c, last, PRESS_AMOUNT, amount_step, FpuF32::ZERO);
    pivoting.0
}

fn exit_board_press(c: &mut Cpu) {
    let rider = board_press_exit(c, arg(c, 0), c.g[GP][0] as u32);
    set_ret(c, rider);
    ret(c);
}

/// Start sliding a rail: reset the state's two words, forget the released
/// jump button and let the body lean return to zero. Returns the rider
/// whose lean was reset.
fn railslide_sub_enter(c: &mut Cpu, state: u32, gp: u32) -> u32 {
    const RIDER: u32 = 8;
    const LEAN_STEP_GP: u32 = 0x75ac;
    let state = Addr(state);
    let sliding = Addr(vbase(c, state.off(RIDER).0));
    with_railslide_control(c, state.0, |s| s.r_spin_angle = 0.0);
    with_rider(c, sliding.0, |r| r.jump_held_sec = 0.0);
    let step = Addr(gp.wrapping_sub(LEAN_STEP_GP)).read_fpu(c);
    let leaning = Addr(vbase(c, state.off(RIDER).0));
    with_railslide_control(c, state.0, |s| s.prev_grind_held = -1);
    ease_to(c, leaning, BODY_LEAN, step, FpuF32::ZERO);
    leaning.0
}

fn enter_railslide_sub(c: &mut Cpu) {
    let rider = railslide_sub_enter(c, arg(c, 0), c.g[GP][0] as u32);
    set_ret(c, rider);
    ret(c);
}

/// The static state has nothing to do after the update.
fn post_update_static(c: &mut Cpu) {
    ret(c);
}

/// How a rider moves to the spot of its handplant.
struct Glide {
    offset: Vec4,
    duration: VuF32,
    /// One over the duration.
    rate: VuF32,
    velocity: Vec4,
}

/// Give the rider the velocity that takes it to the handplant spot in the
/// state's duration. A zero duration divides to the largest VU0 number.
fn handplant_enter(c: &mut Cpu, state: u32) -> Glide {
    const RIDER: u32 = 0xa0;
    let state = Addr(state);
    let rider = Addr(vbase(c, state.off(RIDER).0));
    let spot = Vec4::from_f32s(read_handplant_motion(c, state.0, |s| s.spline_pos));
    let position = Vec4::from_f32s(read_rider(c, rider.0, |r| r.position));
    let duration = VuF32::from_f32(read_handplant_motion(c, state.0, |s| s.enter_sec));
    let offset = Vec4 {
        x: spot.x - position.x,
        y: spot.y - position.y,
        z: spot.z - position.z,
        w: spot.w - position.w,
    };
    let rate = VuF32::div(VuF32::ONE, duration);
    let velocity = Vec4 {
        x: offset.x * rate,
        y: offset.y * rate,
        z: offset.z * rate,
        w: offset.w * rate,
    };
    with_rider(c, rider.0, |r| r.velocity = velocity.to_f32s());
    Glide {
        offset,
        duration,
        rate,
        velocity,
    }
}

fn enter_handplant(c: &mut Cpu) {
    const ALL_LANES: u8 = 0b1111;
    let glide = handplant_enter(c, arg(c, 0));
    // The duration reaches VU0 through a0, whose upper half goes along.
    let divisor = sx(glide.duration.0) as u128 | ((c.g[A0][1] as u128) << 64);
    vu0_scratch::set_vf(c, 3, ALL_LANES, Vec4::from_bits(divisor));
    vu0_scratch::set_vf(c, 4, ALL_LANES, glide.velocity);
    vu0_scratch::set_vf(c, 5, ALL_LANES, glide.offset);
    vu0_scratch::set_q(c, glide.rate);
    set_fret(c, FpuF32(glide.duration.0));
    c.g[V0][0] = glide.velocity.to_bits() as u64;
    ret(c);
}

/// Leave a rail: start the rail pose at -0.25, let it move to 1 and clear
/// the take-off's rail flag. Returns the rider whose flag was cleared.
fn railslide_exit(c: &mut Cpu, state: u32, gp: u32) -> u32 {
    const RIDER: u32 = 0x50;
    const POSE_STEP_GP: u32 = 0x70f8;
    const POSE_START: FpuF32 = FpuF32(0xbe80_0000);
    let rider_pointer = state.wrapping_add(RIDER);
    let holding = Addr(vbase(c, rider_pointer));
    ease_to(c, holding, RAIL_POSE, FpuF32::ZERO, POSE_START);
    with_rider(c, holding.0, |r| {
        r.slewed[RAIL_POSE].cur = POSE_START.to_f32()
    });
    let easing = Addr(vbase(c, rider_pointer));
    let step = two_per_second(c, gp.wrapping_sub(POSE_STEP_GP));
    ease_to(c, easing, RAIL_POSE, step, FpuF32::ONE);
    let last = Addr(vbase(c, rider_pointer));
    with_rider(c, last.0, |r| r.riding_flex_rail = 0);
    last.0
}

fn exit_railslide(c: &mut Cpu) {
    let rider = railslide_exit(c, arg(c, 0), c.g[GP][0] as u32);
    set_ret(c, rider);
    ret(c);
}

/// The tick rate has no counterpart in the generated code.
#[cfg(test)]
mod rate_tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, fresh};

    const STATE: u32 = DATA + 0x1_0000;
    const RIDER: u32 = DATA + 0x2_0000;
    /// Every constant at its offset below `gp`, each with a value of its own.
    const PIVOT: (u32, u32) = (0x76d4, 0x4123_4567);
    const AMOUNT: (u32, u32) = (0x76d0, 0x4234_5678);
    const LEAN: (u32, u32) = (0x75ac, 0x4345_6789);
    const POSE: (u32, u32) = (0x70f8, 0x4456_789a);

    fn run(typed: GuestFn, pointer: u32, hz: u32, constants: [(u32, u32); 4]) -> Box<Cpu> {
        let mut c = fresh();
        c.g[GP][0] = GAME_GP as u64;
        for (offset, value) in constants {
            c.bus.write32(GAME_GP - offset, value);
        }
        c.g[A0][0] = STATE as u64;
        c.bus.write32(STATE + pointer, RIDER);
        tick::set_for_test(&mut c, hz);
        typed(&mut c);
        c
    }

    // Two units per second at every rate, from the constant at 60 only. The
    // pivot and lean steps always come from their constants: the tick rate's
    // owner rewrites the pivot's, and the lean's stays.
    #[test]
    fn steps_at_other_tick_rates() {
        for (hz, amount, pose, pivot) in [
            (60, AMOUNT.1, POSE.1, 0x3c88_8889),
            (120, 0x3c88_8889, 0x3c88_8889, 0x3c08_8889),
            (240, 0x3c08_8889, 0x3c08_8889, 0x3b88_8889),
        ] {
            for pivot in [PIVOT.1, pivot] {
                let constants = [(PIVOT.0, pivot), AMOUNT, LEAN, POSE];
                let mut c = run(exit_board_press, 0x14, hz, constants);
                assert_eq!(c.bus.read32(RIDER + 0x26c), amount, "{hz} Hz press amount");
                assert_eq!(c.bus.read32(RIDER + 0x278), pivot, "{hz} Hz pivot");
                let mut c = run(exit_railslide, 0x50, hz, constants);
                assert_eq!(c.bus.read32(RIDER + 0x260), pose, "{hz} Hz rail pose");
                let mut c = run(enter_railslide_sub, 8, hz, constants);
                assert_eq!(c.bus.read32(RIDER + 0x200), LEAN.1, "{hz} Hz body lean");
            }
        }
    }
}

/// VU0's control registers around a body that computes on it.
///
/// The generated bodies set the MAC and status flags with every operation. The typed ones leave
/// both as they were, like the other typed VU0 bodies: only the three context savers read them.
#[cfg(test)]
pub(crate) mod vu0_controls {
    use crate::difftest::Rng;
    use ssx3_ee_rt::Cpu;

    const STATUS: u32 = 16;
    const MAC: u32 = 17;
    const CLIP: u32 = 18;
    const Q: u32 = 22;
    /// The integer registers, the clip flags and Q.
    const KEPT: [u32; 17] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, CLIP, Q];

    /// Noise in all of them, the MAC flags from an addition of `vf1` and `vf2` into `vf0`.
    pub fn seed(c: &mut Cpu, r: &mut Rng) {
        const VADD_VF0_VF1_VF2: u32 = 0x4be2_0828;
        c.vu0_macro(VADD_VF0_VF1_VF2);
        for i in KEPT.into_iter().chain([STATUS]) {
            c.vu0().write_ctrl(i, r.next_u32());
        }
    }

    /// Leave all but the arithmetic flags in RAM at `at`.
    pub fn journal(c: &mut Cpu, at: u32) {
        for (i, register) in KEPT.into_iter().enumerate() {
            let word = c.vu0().read_ctrl(register);
            c.bus.write32(at + 4 * i as u32, word);
        }
    }

    /// The MAC and the status flags.
    pub fn flags(c: &mut Cpu) -> [u32; 2] {
        [MAC, STATUS].map(|i| c.vu0().read_ctrl(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fakes, fill, fresh, put_vec};
    use ssx3_ee_rt::cpu::reg::SP;
    use ssx3_game_base::vbase::VbPtr;

    const STATE: u32 = DATA + 0x1_0000;
    const RIDER: u32 = DATA + 0x2_0000;
    const OTHER: u32 = DATA + 0x3_0000;
    const RESULT: u32 = DATA + 0x30_0000;
    const RIDER_WORDS: u32 = 0x180;
    const STEP: u32 = 0x3d08_8889;
    const ONE: u32 = 0x3f80_0000;

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, 0x57e9_5000, 0);
        c.pc = entry;
        r
    }

    fn journal(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
        c.bus.write32(RESULT + 16, c.pc);
    }

    macro_rules! boundary {
        ($shard:ident::$twin:ident, $typed:ident, $journal:ident, $seeds:expr, $setup:expr) => {
            fakes::boundary_mapped(
                |c| {
                    ssx3_ee::$shard::$twin(c);
                    $journal(c)
                },
                |c| {
                    $typed(c);
                    $journal(c)
                },
                $seeds,
                $setup,
                fakes::kernel_map,
                &[],
            )
        };
    }

    /// The machine as the generated body leaves it.
    fn after(twin: GuestFn, setup: &dyn Fn(&mut Cpu, u32), seed: u32) -> Box<Cpu> {
        let mut c = fresh();
        setup(&mut c, seed);
        twin(&mut c);
        c
    }

    /// Where a case puts the state, the rider and the constants.
    #[derive(Clone, Copy)]
    struct Case {
        state: u32,
        rider: u32,
        /// `gp` offsets below it, with their values.
        constants: &'static [(u32, u32)],
    }

    /// Noise in the state and both riders, then the constants, then the
    /// rider pointer, which may lie in any of them.
    fn place(c: &mut Cpu, seed: u32, entry: u32, case: Case, pointer: u32) {
        let mut r = start(c, seed, entry);
        for (at, words) in [
            (RIDER, RIDER_WORDS),
            (OTHER, RIDER_WORDS),
            (case.rider, RIDER_WORDS),
            (case.state, 0x40),
        ] {
            fill(c, &mut r, at, words);
        }
        for &(offset, value) in case.constants {
            c.bus.write32(GAME_GP - offset, value);
        }
        c.g[A0][0] = (c.g[A0][0] & !0xffff_ffff) | case.state as u64;
        c.bus.write32(case.state + pointer, case.rider);
        tick::set_for_test(c, 60);
    }

    /// The seeds of a case table: one per case, then the first two cases again (the rider apart
    /// from the state, the constants plain and changed) with the pointer a live typed
    /// `_vb$6cRider` word with wrong bytes behind it, so a raw read of it fails the test. (The
    /// cases that put a rider's fields over the pointer's guest word stay views.)
    fn place_cases(c: &mut Cpu, seed: u32, entry: u32, cases: &[Case], pointer: u32) {
        let n = cases.len() as u32;
        if seed < n {
            return place(c, seed, entry, cases[seed as usize], pointer);
        }
        let case = cases[(seed - n) as usize];
        place(c, seed, entry, case, pointer);
        adopt_stale::<VbPtr>(c, case.state + pointer);
    }

    #[test]
    fn board_press_exit_boundary() {
        const POINTER: u32 = 0x14;
        const PIVOT: u32 = 0x3c88_8889;
        const CONSTANTS: &[(u32, u32)] = &[(0x76d4, PIVOT), (0x76d0, STEP)];
        let plain = Case {
            state: STATE,
            rider: RIDER,
            constants: CONSTANTS,
        };
        let on_pointer = |field: u32| Case {
            rider: STATE + POINTER - field,
            ..plain
        };
        let on_constant = |offset: u32, field: u32| Case {
            rider: GAME_GP - offset - field,
            ..plain
        };
        let cases = [
            plain,
            // Values an arithmetic operation would change.
            Case {
                constants: &[(0x76d4, 0x7fc0_0001), (0x76d0, 0x8000_0001)],
                ..plain
            },
            // The press kind on the pointer: both later groups go to rider 0.
            on_pointer(0x330),
            // The pivot step on it: only the last group goes to the other rider.
            Case {
                constants: &[(0x76d4, OTHER), (0x76d0, STEP)],
                ..on_pointer(0x278)
            },
            // The pivot target on it.
            on_pointer(0x27c),
            // The pivot step is read before the press kind is cleared, the
            // amount step after that and before the pivot is written.
            on_constant(0x76d4, 0x330),
            on_constant(0x76d0, 0x330),
            on_constant(0x76d0, 0x278),
        ];
        let setup = |c: &mut Cpu, seed: u32| place_cases(c, seed, 0x12_fe98, &cases, POINTER);
        boundary!(
            s00::f_0012fe98__generated,
            exit_board_press,
            journal,
            cases.len() as u32 + 2,
            &setup
        );
        // The old body's own results: only the oracle has it (a replay checks the digests).
        if crate::difftest::vectors::replay() {
            return;
        }
        let after = |seed| after(ssx3_ee::s00::f_0012fe98__generated, &setup, seed);
        let mut c = after(2);
        assert_eq!(c.g[V0][0], 0);
        assert_eq!(c.bus.read32(0x278), PIVOT);
        assert_eq!(c.bus.read32(0x26c), STEP);
        let mut c = after(3);
        assert_eq!(c.g[V0][0], (STATE + POINTER - 0x278) as u64);
        assert_eq!(c.bus.read32(OTHER + 0x26c), STEP);
        let mut c = after(4);
        assert_eq!(c.g[V0][0], (STATE + POINTER - 0x27c) as u64);
        assert_eq!(c.bus.read32(0x26c), STEP);
        for (seed, field, value) in [(5, 0x278, PIVOT), (6, 0x26c, 0), (7, 0x26c, STEP)] {
            let rider = cases[seed as usize].rider;
            assert_eq!(after(seed).bus.read32(rider + field), value, "case {seed}");
        }
    }

    #[test]
    fn railslide_sub_enter_boundary() {
        const POINTER: u32 = 8;
        const CONSTANT: u32 = GAME_GP - 0x75ac;
        let plain = Case {
            state: STATE,
            rider: RIDER,
            constants: &[(0x75ac, STEP)],
        };
        let rider_at = |rider: u32| Case { rider, ..plain };
        let state_at = |state: u32| Case { state, ..plain };
        let cases = [
            plain,
            Case {
                constants: &[(0x75ac, 0x7fc0_0001)],
                ..plain
            },
            // The jump flag on the pointer: the lean of rider 0 is reset.
            rider_at(STATE + POINTER - 0x360),
            // The jump flag, then the state's first word, on the constant
            // before it is read. The second word reaches it too late.
            rider_at(CONSTANT - 0x360),
            state_at(CONSTANT),
            state_at(CONSTANT - 4),
            // The state's second word is written after the jump flag and
            // before the lean.
            rider_at(STATE + 4 - 0x360),
            rider_at(STATE + 4 - 0x200),
            rider_at(STATE + 4 - 0x204),
            // The lean step on the pointer, after its last read.
            rider_at(STATE + POINTER - 0x200),
        ];
        let setup = |c: &mut Cpu, seed: u32| place_cases(c, seed, 0x13_1d08, &cases, POINTER);
        boundary!(
            s00::f_00131d08__generated,
            enter_railslide_sub,
            journal,
            cases.len() as u32 + 2,
            &setup
        );
        // The old body's own results: only the oracle has it (a replay checks the digests).
        if crate::difftest::vectors::replay() {
            return;
        }
        let after = |seed| after(ssx3_ee::s00::f_00131d08__generated, &setup, seed);
        let mut c = after(2);
        assert_eq!(c.g[V0][0], 0);
        assert_eq!(c.bus.read32(0x200), STEP);
        for (seed, at, value) in [
            (3, CONSTANT - 0x360 + 0x200, 0),
            (4, RIDER + 0x200, 0),
            (5, RIDER + 0x200, STEP),
            (6, STATE + 4, u32::MAX),
            (7, STATE + 4, STEP),
            (8, STATE + 4, 0),
            (9, STATE + POINTER, STEP),
        ] {
            assert_eq!(after(seed).bus.read32(at), value, "case {seed}");
        }
    }

    #[test]
    fn post_update_static_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            start(c, seed, 0x13_6978);
        };
        boundary!(
            s01::f_00136978__generated,
            post_update_static,
            journal,
            8,
            &setup
        );
        // The old body's own results: only the oracle has it (a replay checks the digests).
        if crate::difftest::vectors::replay() {
            return;
        }
        let c = after(ssx3_ee::s01::f_00136978__generated, &setup, 0);
        assert_eq!(c.pc, crate::difftest::RA);
    }

    /// The common journal, `f0` and everything VU0 keeps except its arithmetic flags.
    fn journal_vu0(c: &mut Cpu) {
        const VF: u32 = RESULT + 0x100;
        journal(c);
        c.bus.write32(RESULT + 20, c.f[0]);
        for i in 0..32 {
            let lanes = c.vu0().vf(i);
            put_vec(c, VF + 16 * i as u32, lanes);
        }
        let acc = c.vu0().acc();
        put_vec(c, VF + 0x200, acc);
        vu0_controls::journal(c, VF + 0x210);
    }

    const DURATIONS: [u32; 14] = [
        0,
        0x8000_0000,
        1,
        0x8000_0001,
        0x0080_0000,
        0x3f80_0000,
        0xbf00_0000,
        0x3eb3_3333,
        0x3a83_126f,
        0x7f7f_ffff,
        0x7f80_0000,
        0xff80_0000,
        0x7fff_ffff,
        0xffc0_0001,
    ];

    // Every duration with the rider apart from the state, with its velocity
    // or position over the state's own fields, with an unaligned state and
    // with edge-case vectors.
    #[test]
    fn handplant_enter_boundary() {
        const SHAPES: u32 = 7;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x13_8b48);
            let shape = seed % SHAPES;
            // The state is the handplant part at `handler + 0x110` of a 16-byte aligned block:
            // a typed field has no `lq` rounding to reproduce on an unaligned one.
            let state = STATE;
            let rider = match shape {
                1 => STATE + 0x80 - 0x1e0,
                2 => STATE + 0x30 - 0x1e0,
                3 => STATE + 0xa0 - 0x1e0,
                4 => STATE + 0x30 - 0x110,
                _ => RIDER,
            };
            fill(c, &mut r, rider, RIDER_WORDS);
            fill(c, &mut r, STATE, 0x40);
            for at in [rider + 0x110, state + 0x30] {
                let lanes =
                    std::array::from_fn(|_| if shape == 6 { r.edge_f32() } else { r.f32(1e4) });
                put_vec(c, at, lanes);
            }
            c.bus
                .write32(state + 0x84, DURATIONS[(seed / SHAPES) as usize]);
            c.bus.write32(state + 0xa0, rider);
            c.g[A0][0] = (c.g[A0][0] & !0xffff_ffff) | state as u64;
            vu0_controls::seed(c, &mut r);
            // Shape 5 (the rider apart): the pointer is a live typed `_vb$6cRider` word with
            // wrong bytes behind it, so a raw read of it fails the test.
            if shape == 5 {
                adopt_stale::<VbPtr>(c, state + 0xa0);
            }
        };
        fn enter_without_flags(c: &mut Cpu) {
            let flags = vu0_controls::flags(c);
            enter_handplant(c);
            assert_eq!(vu0_controls::flags(c), flags);
        }
        boundary!(
            s01::f_00138b48__generated,
            enter_without_flags,
            journal_vu0,
            SHAPES * DURATIONS.len() as u32,
            &setup
        );
        // The old body's own results: only the oracle has it (a replay checks the digests).
        if crate::difftest::vectors::replay() {
            return;
        }
        // Q after a division by each zero and by one.
        for (duration, q) in [(0, 0x7f7f_ffff), (1, 0xff7f_ffff), (5, ONE)] {
            let twin = ssx3_ee::s01::f_00138b48__generated;
            let mut c = after(twin, &setup, SHAPES * duration);
            assert_eq!(c.vu0().read_ctrl(22), q, "duration {duration}");
        }
    }

    #[test]
    fn railslide_exit_boundary() {
        const POINTER: u32 = 0x50;
        const POSE_START: u32 = 0xbe80_0000;
        let plain = Case {
            state: STATE,
            rider: RIDER,
            constants: &[(0x70f8, STEP)],
        };
        let on_constant = |field: u32| Case {
            rider: GAME_GP - 0x70f8 - field,
            ..plain
        };
        let cases = [
            plain,
            Case {
                constants: &[(0x70f8, 0x7fc0_0001)],
                ..plain
            },
            // The first step on the pointer: the later groups go to rider 0.
            Case {
                rider: STATE + POINTER - 0x260,
                ..plain
            },
            // The second step on it: rider 0's own step holds the pointer, so
            // only the flag of the other rider is cleared.
            Case {
                state: 0x260 - POINTER,
                rider: 0,
                constants: &[(0x70f8, OTHER)],
            },
            // The step is read between the two groups.
            on_constant(0x260),
            on_constant(0x264),
            on_constant(0x25c),
        ];
        let setup = |c: &mut Cpu, seed: u32| place_cases(c, seed, 0x13_c5a0, &cases, POINTER);
        boundary!(
            s01::f_0013c5a0__generated,
            exit_railslide,
            journal,
            cases.len() as u32 + 2,
            &setup
        );
        // The old body's own results: only the oracle has it (a replay checks the digests).
        if crate::difftest::vectors::replay() {
            return;
        }
        let after = |seed| after(ssx3_ee::s01::f_0013c5a0__generated, &setup, seed);
        let mut c = after(2);
        assert_eq!(c.g[V0][0], 0);
        assert_eq!(c.bus.read32(0x260), STEP);
        assert_eq!(c.bus.read32(0x264), ONE);
        let mut c = after(3);
        assert_eq!(c.g[V0][0], OTHER as u64);
        assert_eq!(c.bus.read32(OTHER + 0x5ac), 0);
        for (seed, step) in [(4, 0), (5, POSE_START), (6, POSE_START)] {
            let rider = cases[seed as usize].rider;
            assert_eq!(after(seed).bus.read32(rider + 0x260), step, "case {seed}");
        }
    }
}
