//! Chase-camera holds and rail adjustments. The rider record can live on
//! the caller's stack. Load its values where the game consumes them, since
//! earlier writes to the camera can alias the record.

use crate::abi;
use crate::call::{VSlot, call_ptr};
use crate::chase_view::{CHECK_DISTANCE, Vu0Left, WORLD_UP, gp_float, per_tick_factor, returning};
use crate::guest::Addr;
use crate::ps2f::{FpuF32 as F, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A2, AT, V0, V1};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, icall};
use ssx3_game_base::race::{read_chase, with_chase};

/// ChaseCameraAlgorithm_ApplyLowSpeedHold called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_low_speed_hold(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
    f2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const START: u32 = 0x001643a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(START))
        .rehooked(a_apply_low_speed_hold)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        return ssx3_game_base::call::gcall(c, START, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        START,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, f2, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = START;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let camera = Addr(x0);
        let rider = Addr(x1);
        let [threshold, in_time, out_time] = [
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
            ssx3_game_base::ps2f::FpuF32(f2),
        ];
        returning(c, |c| {
            let to_kmh = gp_float(c, 0x692c);
            let kmh = rider.off(SPEED).read_fpu(c) * to_kmh;
            let want = abi::c_lt_s(c, kmh, threshold)
                && rider.off(IS_AIR).read_u32(c) == 0
                && rider.off(IS_HANDPLANT).read_u32(c) == 0;
            abi::set_reg(c, A2, want as u64);
            let mut vu = Vu0Left::default();
            match advance_hold(c, &mut vu, camera, want, in_time, out_time) {
                Hold::Inactive => {
                    abi::set_word(c, V0, OFF);
                    abi::set_word(c, V1, OFF);
                    abi::set_fret(c, kmh);
                    abi::set_fpr(c, 1, to_kmh);
                }
                Hold::Released {
                    step,
                    weight,
                    from_held,
                } => {
                    if from_held {
                        abi::set_word(c, AT, F::ONE.0);
                    }
                    abi::set_word(c, V0, OFF);
                    abi::set_word(c, V1, OFF);
                    c.f[..3].copy_from_slice(&[step.0, weight.0, F::ZERO.0]);
                }
                Hold::Active(progress) => {
                    let position = rider.off(POSITION).read_vec4(c);
                    let view = held_view(c, &mut vu, camera, position, progress);
                    abi::set_word(c, AT, HALF.0);
                    abi::set_gpr128(c, V0, view.eye.to_bits());
                    abi::set_reg(c, V1, abi::mfc1(view.weight));
                    c.f[..6].copy_from_slice(&[
                        view.correction.0,
                        view.half_length.0,
                        view.magnitude.0,
                        (F::ONE - view.weight).0,
                        view.weight.0,
                        F::ONE.0,
                    ]);
                }
            }
            vu.flush(c);
            call_ptr(c, CHECK_DISTANCE, 0x0016_4694)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_ApplyRailAlign called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_rail_align(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const START: u32 = 0x001646a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(START))
        .rehooked(a_apply_rail_align)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, START, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        START,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = START;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let algorithm = ssx3_ee_rt::cpu::sx(x0);
        let camera = Addr(algorithm as u32);
        let rider = Addr(x1);
        let [height, keep] = [
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        ];
        returning(c, |c| {
            let speed = rider.off(SPEED).read_fpu(c);
            let moving = abi::c_lt_s(c, F::ZERO, speed);
            let velocity = moving.then(|| rider.off(VELOCITY).read_vec4(c));
            let mut vu = Vu0Left::default();
            let (correction, magnitude) = rail_correction(c, &mut vu, camera, velocity, height);
            let target = if rider.off(IS_RAIL_SLIDING).read_u32(c) != 0 {
                correction
            } else {
                ZERO_VECTOR.read_vec4(c)
            };
            let (offset, applied) = rail_align(c, &mut vu, camera, target, keep);
            vu.flush(c);

            abi::set_reg(c, A2, algorithm);
            abi::set_word(c, AT, F::ONE.0);
            abi::set_gpr128(c, V0, offset.to_bits());
            if let Some(direction) = velocity {
                // The scalar transfer below overwrites only the low half.
                abi::set_gpr128(c, V1, direction.to_bits());
            }
            abi::set_reg(c, V1, abi::mfc1(applied));
            abi::set_fret(c, applied);
            abi::set_fpr(c, 1, magnitude);
            call_ptr(c, CHECK_DISTANCE, 0x0016_4858)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_3450,
        a_apply_handplant_hold,
        "ChaseCameraAlgorithm_ApplyHandplantHold",
    ),
    (
        0x0016_41c0,
        a_apply_rail_pullback,
        "ChaseCameraAlgorithm_ApplyRailPullback",
    ),
    (
        0x0016_43a8,
        a_apply_low_speed_hold,
        "ChaseCameraAlgorithm_ApplyLowSpeedHold",
    ),
    (
        0x0016_46a0,
        a_apply_rail_align,
        "ChaseCameraAlgorithm_ApplyRailAlign",
    ),
];

/// A chase-algorithm vector field as VU lanes.
fn vec(v: [u32; 4]) -> Vec4 {
    Vec4 {
        x: VuF32(v[0]),
        y: VuF32(v[1]),
        z: VuF32(v[2]),
        w: VuF32(v[3]),
    }
}

/// VU lanes as a chase-algorithm vector field.
fn field(v: Vec4) -> [u32; 4] {
    [v.x.0, v.y.0, v.z.0, v.w.0]
}

// RiderCamState
const POSITION: u32 = 0x10;
const VELOCITY: u32 = 0x20;
const SPEED: u32 = 0x44;
const IS_HANDPLANT: u32 = 0x5c;
const IS_AIR: u32 = 0x60;
const IS_RAIL_SLIDING: u32 = 0x64;

const THREE: F = F(0x4040_0000);
const HALF: F = F(0x3f00_0000);
const FIVE: F = F(0x40a0_0000);

/// The game clamps only the upper end. The comparison survives in FCC.
fn ease(c: &mut Cpu, t: F) -> F {
    let square = t * t;
    let weight = square * THREE - (square + square) * t;
    if abi::c_lt_s(c, F::ONE, weight) {
        F::ONE
    } else {
        weight
    }
}

fn blend(vu: &mut Vu0Left, a: Vec4, b: Vec4, weight: F) -> Vec4 {
    let first = vu.scale(a, F::ONE - weight);
    let second = vu.scale(b, weight);
    vu.add(first, second)
}

enum PlantPhase {
    Planted,
    Released(F),
    Blending(F),
}

/// Capture the look-to-eye displacement while planted, then release the
/// constraint over the given duration. The timer pool already tracks Hz.
fn handplant_eye(
    c: &mut Cpu,
    vu: &mut Vu0Left,
    camera: Addr,
    planted: bool,
    duration: F,
) -> PlantPhase {
    if planted {
        let (look, eye) = read_chase(c, camera.0, |x| (vec(x.target_pos), vec(x.position)));
        let offset = vu.sub(look, eye);
        with_chase(c, camera.0, |x| {
            x.seconds_since_handplant = F::ZERO.0;
            x.last_handplant_look = field(offset);
        });
        return PlantPhase::Planted;
    }

    let elapsed = F(read_chase(c, camera.0, |x| x.seconds_since_handplant));
    if !abi::c_lt_s(c, elapsed, FIVE) {
        return PlantPhase::Released(elapsed);
    }
    let next = elapsed + gp_float(c, 0x6aa4);
    let active = abi::c_lt_s(c, next, duration);
    with_chase(c, camera.0, |x| x.seconds_since_handplant = next.0);
    if !active {
        return PlantPhase::Released(next);
    }
    let weight = ease(c, next.div(duration));
    let (look, offset, eye) = read_chase(c, camera.0, |x| {
        (
            vec(x.target_pos),
            vec(x.last_handplant_look),
            vec(x.position),
        )
    });
    let held_eye = vu.sub(look, offset);
    let result = blend(vu, held_eye, eye, weight);
    with_chase(c, camera.0, |x| x.position = field(result));
    PlantPhase::Blending(weight)
}

fn handplant_lift(
    c: &mut Cpu,
    camera: Addr,
    planted: bool,
    height: F,
    keep: F,
    decay: F,
) -> (F, F) {
    let (old, z) = read_chase(c, camera.0, |x| {
        (F(x.last_handplant_rise), F(x.position[2]))
    });
    let lift = if planted {
        let k = per_tick_factor(c, keep);
        k * old + (F::ONE - k) * height
    } else {
        per_tick_factor(c, decay) * old
    };
    let raised = z + lift;
    with_chase(c, camera.0, |x| {
        x.last_handplant_rise = lift.0;
        x.position[2] = raised.0;
    });
    (raised, lift)
}

fn a_apply_handplant_hold(c: &mut Cpu) {
    let algorithm = abi::arg64(c, 0);
    let camera = Addr(algorithm as u32);
    let rider = Addr(abi::arg(c, 1));
    let [duration, height, keep, decay] = [3, 4, 5, 6].map(|i| abi::farg(c, i));
    returning(c, |c| {
        let planted = rider.off(IS_HANDPLANT).read_u32(c) != 0;
        let mut vu = Vu0Left::default();
        let phase = handplant_eye(c, &mut vu, camera, planted, duration);
        vu.flush(c);
        let position = rider.off(POSITION).read_vec4(c);
        with_chase(c, camera.0, |x| x.last_rider_pos = field(position));
        let flag = rider.off(IS_HANDPLANT).lw(c);
        let (raised, lift) = handplant_lift(c, camera, flag != 0, height, keep, decay);

        match phase {
            PlantPhase::Planted => {}
            PlantPhase::Released(time) => {
                abi::set_word(c, AT, FIVE.0);
                abi::set_fpr(c, 2, time);
            }
            PlantPhase::Blending(weight) => {
                abi::set_word(c, AT, F::ONE.0);
                c.f[2..5].copy_from_slice(&[weight.0, THREE.0, F::ONE.0]);
            }
        }
        if flag != 0 {
            abi::set_word(c, AT, F::ONE.0);
        }
        abi::set_fret(c, raised);
        abi::set_fpr(c, 1, lift);
        abi::set_gpr128(c, V0, position.to_bits());
        abi::set_reg(c, V1, flag);
        abi::set_reg(c, A2, algorithm);
        call_ptr(c, CHECK_DISTANCE, 0x0016_35b0)
    });
}

/// The displacement over its length, through VU0's reciprocal square root.
fn pullback_direction(vu: &mut Vu0Left, displacement: Vec4) -> Vec4 {
    vu.unit(displacement)
}

/// The unnormalised `up x pull` and its products with itself (the squared length in x).
fn perpendicular(vu: &mut Vu0Left, up: Vec4, pull: Vec4) -> (Vec4, Vec4) {
    let cross = vu.cross(up, pull);
    (cross, vu.dot(cross, cross))
}

struct Pullback {
    offset: Vec4,
    squares: Vec4,
    factor: F,
    divisor: F,
    weight: F,
}

/// Pull the eye away from the look-at point, lift it on z and shift it
/// sideways. A zero-length perpendicular skips the lateral normalization.
fn rail_pullback(
    c: &mut Cpu,
    vu: &mut Vu0Left,
    camera: Addr,
    target: F,
    side: F,
    back: F,
    height: F,
    keep: F,
) -> Pullback {
    let (eye, look, old) = read_chase(c, camera.0, |x| {
        (
            vec(x.position),
            vec(x.target_pos),
            F(x.view_cam_last_factor),
        )
    });
    let displacement = vu.sub(eye, look);
    let k = per_tick_factor(c, keep);
    let weight = k * old + (F::ONE - k) * target;
    with_chase(c, camera.0, |x| x.view_cam_last_factor = weight.0);

    let direction = pullback_direction(vu, displacement);
    let mut pull = vu.scale(direction, weight * back);
    let lift = weight * height;
    pull.z = VuF32((F(pull.z.0) + lift).0);
    let up = WORLD_UP.read_vec4(c);
    let (cross, squares) = perpendicular(vu, up, pull);
    let squared = F(squares.x.0);
    let (lateral, factor, divisor) = if abi::c_lt_s(c, F::ZERO, squared) {
        let magnitude = F(vu.length(cross).0);
        let gain = (weight * side).div(magnitude);
        (vu.scale(cross, gain), gain, magnitude)
    } else {
        (cross, squared, lift)
    };
    let offset = vu.add(pull, lateral);
    let moved = vu.add(eye, offset);
    with_chase(c, camera.0, |x| x.position = field(moved));
    Pullback {
        offset,
        squares,
        factor,
        divisor,
        weight,
    }
}

fn a_apply_rail_pullback(c: &mut Cpu) {
    let algorithm = abi::arg64(c, 0);
    let camera = Addr(algorithm as u32);
    let [side, back, height, keep] = [
        abi::farg(c, 0),
        abi::farg(c, 1),
        abi::farg(c, 2),
        abi::farg(c, 3),
    ];
    returning(c, |c| {
        let target = sx(read_chase(c, camera.0, |x| x.target));
        let table = Addr(target as u32).lw(c);
        let sliding = VSlot::read(c, table, 0xc0);
        abi::set_reg(c, V1, table);
        abi::set_reg(c, V0, sliding.func);
        let args = Args::whole(&[sliding.this(target), target]).returning_to(0x0016_4208);
        let on_rail = icall(c, sliding.func as u32, &args)?.v0;

        let rail = if on_rail != 0 { F::ONE } else { F::ZERO };
        let mut vu = Vu0Left::default();
        let result = rail_pullback(c, &mut vu, camera, rail, side, back, height, keep);
        vu.flush(c);
        abi::set_word(c, AT, F::ONE.0);
        abi::set_gpr128(c, V0, result.offset.to_bits());
        abi::set_gpr128(c, V1, result.squares.to_bits());
        c.f[..4].copy_from_slice(&[result.factor.0, result.divisor.0, 0, rail.0]);
        // f15 is the weight the old body leaves there, not an argument of the check.
        let args = Args::whole(&[algorithm])
            .float(3, result.weight.0)
            .returning_to(0x0016_4384);
        icall(c, CHECK_DISTANCE, &args)?;
        Ok(())
    });
}

const BLENDING_IN: u32 = 0;
const BLENDING_OUT: u32 = 1;
const HELD: u32 = 2;
const OFF: u32 = 3;

/// Reversing a blend keeps the current weight. Only a fresh hold
/// captures the displacement, and only leaving a full hold starts at one.
fn transition(c: &mut Cpu, vu: &mut Vu0Left, camera: Addr, previous: u32, want: bool) {
    match (previous, want) {
        (OFF, true) => {
            with_chase(c, camera.0, |x| {
                x.slow_cam_state = BLENDING_IN as i32;
                x.slow_cam_blend = F::ZERO.0;
            });
            let (look, eye) = read_chase(c, camera.0, |x| (vec(x.target_pos), vec(x.position)));
            let saved = vu.sub(look, eye);
            with_chase(c, camera.0, |x| x.slow_cam_enter_look = field(saved));
        }
        (HELD, false) => with_chase(c, camera.0, |x| {
            x.slow_cam_state = BLENDING_OUT as i32;
            x.slow_cam_blend = F::ONE.0;
        }),
        (BLENDING_IN, false) => set_state(c, camera, BLENDING_OUT),
        (BLENDING_OUT, true) => set_state(c, camera, BLENDING_IN),
        _ => {}
    }
}

fn set_state(c: &mut Cpu, camera: Addr, state: u32) {
    with_chase(c, camera.0, |x| x.slow_cam_state = state as i32);
}

fn get_state(c: &mut Cpu, camera: Addr) -> u32 {
    read_chase(c, camera.0, |x| x.slow_cam_state as u32)
}

fn get_blend(c: &mut Cpu, camera: Addr) -> F {
    F(read_chase(c, camera.0, |x| x.slow_cam_blend))
}

fn set_blend(c: &mut Cpu, camera: Addr, weight: F) {
    with_chase(c, camera.0, |x| x.slow_cam_blend = weight.0);
}

enum Hold {
    Inactive,
    Released { step: F, weight: F, from_held: bool },
    Active(F),
}

/// Both ramp increments are already per tick in the literal pool.
fn advance_hold(
    c: &mut Cpu,
    vu: &mut Vu0Left,
    camera: Addr,
    want: bool,
    in_time: F,
    out_time: F,
) -> Hold {
    let previous = get_state(c, camera);
    transition(c, vu, camera, previous, want);
    match get_state(c, camera) {
        BLENDING_IN => {
            let step = gp_float(c, 0x6928).div(in_time);
            let next = (get_blend(c, camera) + step).min(F::ONE);
            set_blend(c, camera, next);
            if next.eq_s(F::ONE) {
                set_state(c, camera, HELD);
            }
            Hold::Active(next)
        }
        BLENDING_OUT => {
            let step = gp_float(c, 0x6924).div(out_time);
            let next = (get_blend(c, camera) - step).max(F::ZERO);
            set_blend(c, camera, next);
            if next.eq_s(F::ZERO) {
                abi::set_fcc(c, true);
                set_state(c, camera, OFF);
                Hold::Released {
                    step,
                    weight: next,
                    from_held: previous == HELD,
                }
            } else {
                Hold::Active(next)
            }
        }
        OFF => Hold::Inactive,
        _ => Hold::Active(get_blend(c, camera)),
    }
}

struct HeldView {
    eye: Vec4,
    weight: F,
    magnitude: F,
    half_length: F,
    correction: F,
}

/// Ease both the look-at point and its displacement from the eye. The
/// new distance is the mean of the free and blended distances.
fn held_view(c: &mut Cpu, vu: &mut Vu0Left, camera: Addr, position: Vec4, progress: F) -> HeldView {
    let weight = ease(c, progress);
    let (look, eye, held) = read_chase(c, camera.0, |x| {
        (
            vec(x.target_pos),
            vec(x.position),
            vec(x.slow_cam_enter_look),
        )
    });
    let free = vu.sub(look, eye);
    let mixed = blend(vu, free, held, weight);
    let original = F(vu.length(free).0);
    let magnitude = F(vu.length(mixed).0);
    let half_length = magnitude * HALF;
    let correction = (original * HALF + half_length).div(magnitude);
    let displacement = vu.scale(mixed, correction);
    let new_look = blend(vu, look, position, weight);
    let new_eye = vu.sub(new_look, displacement);
    with_chase(c, camera.0, |x| {
        x.target_pos = field(new_look);
        x.position = field(new_eye);
    });
    HeldView {
        eye: new_eye,
        weight,
        magnitude,
        half_length,
        correction,
    }
}

fn a_apply_low_speed_hold(c: &mut Cpu) {
    let camera = Addr(abi::arg(c, 0));
    let rider = Addr(abi::arg(c, 1));
    let [threshold, in_time, out_time] = [abi::farg(c, 0), abi::farg(c, 1), abi::farg(c, 2)];
    returning(c, |c| {
        let to_kmh = gp_float(c, 0x692c);
        let kmh = rider.off(SPEED).read_fpu(c) * to_kmh;
        let want = abi::c_lt_s(c, kmh, threshold)
            && rider.off(IS_AIR).read_u32(c) == 0
            && rider.off(IS_HANDPLANT).read_u32(c) == 0;
        abi::set_reg(c, A2, want as u64);
        let mut vu = Vu0Left::default();
        match advance_hold(c, &mut vu, camera, want, in_time, out_time) {
            Hold::Inactive => {
                abi::set_word(c, V0, OFF);
                abi::set_word(c, V1, OFF);
                abi::set_fret(c, kmh);
                abi::set_fpr(c, 1, to_kmh);
            }
            Hold::Released {
                step,
                weight,
                from_held,
            } => {
                if from_held {
                    abi::set_word(c, AT, F::ONE.0);
                }
                abi::set_word(c, V0, OFF);
                abi::set_word(c, V1, OFF);
                c.f[..3].copy_from_slice(&[step.0, weight.0, F::ZERO.0]);
            }
            Hold::Active(progress) => {
                let position = rider.off(POSITION).read_vec4(c);
                let view = held_view(c, &mut vu, camera, position, progress);
                abi::set_word(c, AT, HALF.0);
                abi::set_gpr128(c, V0, view.eye.to_bits());
                abi::set_reg(c, V1, abi::mfc1(view.weight));
                c.f[..6].copy_from_slice(&[
                    view.correction.0,
                    view.half_length.0,
                    view.magnitude.0,
                    (F::ONE - view.weight).0,
                    view.weight.0,
                    F::ONE.0,
                ]);
            }
        }
        vu.flush(c);
        call_ptr(c, CHECK_DISTANCE, 0x0016_4694)
    });
}

const ZERO_VECTOR: Addr = Addr(0x004f_f120);

/// Align to the rider's velocity while preserving the look-at distance.
/// A stationary rider still executes the final subtraction on VU0.
fn rail_correction(
    c: &mut Cpu,
    vu: &mut Vu0Left,
    camera: Addr,
    velocity: Option<Vec4>,
    height: F,
) -> (Vec4, F) {
    let (eye, look) = read_chase(c, camera.0, |x| (vec(x.position), vec(x.target_pos)));
    let (desired, speed) = if let Some(direction) = velocity {
        let delta = vu.sub(look, eye);
        let distance = F(vu.length(delta).0);
        let speed = F(vu.length(direction).0);
        let along = vu.scale(direction, distance.div(speed));
        let up = WORLD_UP.read_vec4(c);
        let lift = vu.scale(up, height);
        let back = vu.sub(along, lift);
        (vu.sub(look, back), speed)
    } else {
        (eye, F::ZERO)
    };
    (vu.sub(desired, eye), speed)
}

fn rail_align(c: &mut Cpu, vu: &mut Vu0Left, camera: Addr, correction: Vec4, keep: F) -> (Vec4, F) {
    let k = per_tick_factor(c, keep);
    let (old, eye) = read_chase(c, camera.0, |x| (vec(x.last_rail_move), vec(x.position)));
    // Multiply by k directly. Recovering it as 1 - (1 - k) can round.
    let retained = vu.scale(old, k);
    let applied = vu.scale(correction, F::ONE - k);
    let offset = vu.add(retained, applied);
    let moved = vu.add(eye, offset);
    with_chase(c, camera.0, |x| {
        x.last_rail_move = field(offset);
        x.position = field(moved);
    });
    (offset, F::ONE - k)
}

fn a_apply_rail_align(c: &mut Cpu) {
    let algorithm = abi::arg64(c, 0);
    let camera = Addr(algorithm as u32);
    let rider = Addr(abi::arg(c, 1));
    let [height, keep] = [abi::farg(c, 0), abi::farg(c, 1)];
    returning(c, |c| {
        let speed = rider.off(SPEED).read_fpu(c);
        let moving = abi::c_lt_s(c, F::ZERO, speed);
        let velocity = moving.then(|| rider.off(VELOCITY).read_vec4(c));
        let mut vu = Vu0Left::default();
        let (correction, magnitude) = rail_correction(c, &mut vu, camera, velocity, height);
        let target = if rider.off(IS_RAIL_SLIDING).read_u32(c) != 0 {
            correction
        } else {
            ZERO_VECTOR.read_vec4(c)
        };
        let (offset, applied) = rail_align(c, &mut vu, camera, target, keep);
        vu.flush(c);

        abi::set_reg(c, A2, algorithm);
        abi::set_word(c, AT, F::ONE.0);
        abi::set_gpr128(c, V0, offset.to_bits());
        if let Some(direction) = velocity {
            // The scalar transfer below overwrites only the low half.
            abi::set_gpr128(c, V1, direction.to_bits());
        }
        abi::set_reg(c, V1, abi::mfc1(applied));
        abi::set_fret(c, applied);
        abi::set_fpr(c, 1, magnitude);
        call_ptr(c, CHECK_DISTANCE, 0x0016_4858)
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::chase_view::tests::{ALGO, RAIL, STATE, apply_boundary, apply_machine, target_slot};
    use crate::difftest::{GAME_GP, fresh, put_vec};
    use ssx3_ee_rt::cpu::reg::A1;
    use ssx3_game_base::tick;

    fn put(c: &mut Cpu, addr: u32, value: [f32; 4]) {
        put_vec(c, addr, value.map(f32::to_bits));
    }

    fn pose(c: &mut Cpu) {
        put(c, ALGO + 0x20, [1.0, -2.0, 3.0, 0.75]);
        put(c, ALGO + 0x40, [4.5, 3.0, -1.5, 1.0]);
        put(c, STATE + 0x10, [-5.0, 1.25, -0.75, 0.5]);
    }

    fn plant_setup(c: &mut Cpu, shape: u32) {
        pose(c);
        c.f[15..19].copy_from_slice(&[1.0f32, 3.5, 0.0625, 0.00390625].map(f32::to_bits));
        c.bus.write32(GAME_GP - 0x6aa4, 0.125f32.to_bits());
        c.bus.write32(ALGO + 0x2b8, 2f32.to_bits());
        put(c, ALGO + 0xb0, [-1.0, 2.0, -4.0, 0.25]);

        // Timer guard, end of blend and upper clamp each include equality.
        let t = match shape {
            1 => 5.125,
            2 => 5.0,
            3 => 4.875,
            4 => 0.875,
            5 => 0.75,
            6 => -0.625,
            7 => -0.75,
            _ => 0.25f32,
        };
        c.bus.write32(ALGO + 0x1e0, t.to_bits());
        let rider = match shape {
            // Saving position flips the handplant flag in both directions.
            8 | 9 => {
                put(
                    c,
                    ALGO + 0x60,
                    [-1.25, 3.5, 2.0, if shape == 8 { 0.0 } else { -2.0 }],
                );
                ALGO + 0x50
            }
            10 => ALGO + 0x30, // rider position is the eye after its blend
            _ => STATE,
        };
        if rider != STATE {
            abi::set_word(c, A1, rider);
        }
        c.bus.write32(
            rider + 0x5c,
            if shape == 11 {
                0x1_0000
            } else if matches!(shape, 0 | 8) {
                0x8000_0003
            } else {
                0
            },
        );
    }

    #[test]
    fn apply_handplant_hold() {
        apply_boundary(
            0x0016_3450,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_apply_handplant_hold,
            12,
            plant_setup,
        );
    }

    #[test]
    fn handplant_lift_and_release_follow_rate() {
        for (hz, keep, decay) in [
            (60, 0.0625f32, 0.00390625f32),
            (120, 0.25, 0.0625),
            (240, 0.5, 0.25),
        ] {
            for shape in [0, 5] {
                let mut c = fresh();
                apply_machine(&mut c, 0x0016_3450, 7);
                plant_setup(&mut c, shape);
                tick::set_for_test(&mut c, hz);
                c.bus.write32(GAME_GP - 0x6aa4, tick::step_bits(hz));
                a_apply_handplant_hold(&mut c);
                let expected = if shape == 0 {
                    keep * 2.0 + (1.0 - keep) * 3.5
                } else {
                    decay * 2.0
                };
                assert_eq!(c.bus.read32(ALGO + 0x2b8), expected.to_bits());
                let elapsed = if shape == 0 {
                    F::ZERO
                } else {
                    F::from_f32(0.75) + F(tick::step_bits(hz))
                };
                assert_eq!(c.bus.read32(ALGO + 0x1e0), elapsed.0);
            }
        }
    }

    fn pull_setup(c: &mut Cpu, shape: u32) {
        pose(c);
        // The target's rail getter (slot 0xc0), as the game has it.
        target_slot(c, 0xc0, 0x15f908);
        c.f[12..16].copy_from_slice(&[-1.5f32, 3.25, 2.5, 0.0625].map(f32::to_bits));
        c.bus
            .write32(RAIL, if shape & 1 == 0 { 0 } else { 0x8000_0042 });
        c.bus.write32(ALGO + 0x214, 2f32.to_bits());
        match shape / 2 {
            1 => put(c, ALGO + 0x40, [1.0, -2.0, 3.0, 0.75]), // zero direction
            2 => {
                put(c, ALGO + 0x40, [1.0, -2.0, -3.0, 0.75]); // parallel to up
                put(c, 0x004f_f160, [0.0, 0.0, 1.0, 0.0]);
            }
            3 => put(c, 0x004f_f160, [0.25, 0.375, -1.0, 2.0]),
            4 => c.bus.write32(ALGO + 0x214, 0),
            6 => {
                // The squared length is positive even with a zero Y product.
                put(c, ALGO + 0x40, [1.0, 3.0, 3.0, 0.75]);
                put(c, 0x004f_f160, [0.0, 0.0, 1.0, 0.0]);
            }
            5 => {
                // VF6.yzw and the products in VF4 are overwritten after
                // normalization. Widening its X-only MADDA or MADD would
                // overflow the extra lanes and leave only a sticky flag.
                put(c, ALGO + 0x40, [4.5, 3.0, 6.0, 4.75]);
                c.vu0().set_vf(6, [0x7f7f_ffff; 4]);
                c.vu0().set_acc([0; 4]);
                c.vu0().write_ctrl(16, 0);
            }
            _ => {}
        }
    }

    #[test]
    fn apply_rail_pullback() {
        // Both flags, including non-unit true, with zero and nonzero cross.
        apply_boundary(
            0x0016_41c0,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_apply_rail_pullback,
            14,
            pull_setup,
        );
    }

    #[test]
    fn rail_pullback_follows_rate() {
        for (hz, keep) in [(60, 0.0625f32), (120, 0.25), (240, 0.5)] {
            for shape in [0, 1] {
                let mut c = fresh();
                apply_machine(&mut c, 0x0016_41c0, 7);
                pull_setup(&mut c, shape);
                tick::set_for_test(&mut c, hz);
                a_apply_rail_pullback(&mut c);
                let weight = keep * 2.0 + (1.0 - keep) * shape as f32;
                assert_eq!(c.bus.read32(ALGO + 0x214), weight.to_bits());
            }
        }
    }

    fn low_setup(c: &mut Cpu, shape: u32) {
        pose(c);
        // Four phases plus an unknown value, crossed with all reasons to
        // leave a hold, including speed exactly at the threshold.
        let (phase, condition, weight) = match shape {
            0..=24 => ([0, 1, 2, 3, 7][(shape % 5) as usize], shape / 5, 0.625f32),
            25 => (0, 0, 0.75), // exact entry endpoint
            26 => (0, 0, 0.875),
            27 => (1, 1, 0.5), // exact exit endpoint
            28 => (1, 1, 0.25),
            29 => (2, 0, 1.0),   // ease == 1
            30 => (2, 0, -0.75), // ease > 1
            31 => (3, 0, 0.375), // capture into rider position
            32 => (2, 0, 1.0),   // zero blended displacement
            33 => (2, 1, 0.875), // release on the first step
            34 => (2, 0, 0.5),   // position aliases look-at
            35 => (2, 3, 0.5),
            _ => (2, 4, 0.5),
        };
        let rider = match shape {
            31 => ALGO + 0x190,
            34 => ALGO + 0x10,
            _ => STATE,
        };
        if rider != STATE {
            abi::set_word(c, A1, rider);
        }
        let speed = match condition {
            1 => 10.0f32,
            2 => 9.0,
            _ => 8.0,
        };
        c.bus.write32(rider + 0x44, speed.to_bits());
        c.bus.write32(
            rider + 0x60,
            if shape == 35 {
                0x8000_0000
            } else if condition == 3 {
                0x8000_0001
            } else {
                0
            },
        );
        c.bus.write32(
            rider + 0x5c,
            if shape == 36 {
                0x1_0000
            } else if condition == 4 {
                7
            } else {
                0
            },
        );
        c.bus.write32(ALGO + 0x300, phase);
        c.bus.write32(ALGO + 0x248, weight.to_bits());
        let offset = if shape == 32 {
            [0.0; 4]
        } else {
            [0.25, 2.5, -1.75, 1.0]
        };
        put(c, ALGO + 0x1a0, offset);
        c.bus.write32(GAME_GP - 0x692c, 0.25f32.to_bits());
        c.bus.write32(GAME_GP - 0x6928, 0.125f32.to_bits());
        c.bus.write32(GAME_GP - 0x6924, 0.0625f32.to_bits());
        let out = if shape == 33 { 0.0625 } else { 0.125 };
        c.f[12..15].copy_from_slice(&[2.25f32, 0.5, out].map(f32::to_bits));
    }

    #[test]
    fn apply_low_speed_hold() {
        apply_boundary(
            0x0016_43a8,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_apply_low_speed_hold,
            37,
            low_setup,
        );
    }

    #[test]
    fn low_speed_ramps_take_the_pool_step_once() {
        for hz in [60, 120, 240] {
            for shape in [0, 6] {
                let mut c = fresh();
                apply_machine(&mut c, 0x0016_43a8, 7);
                low_setup(&mut c, shape);
                tick::set_for_test(&mut c, hz);
                let dt = F(tick::step_bits(hz));
                c.bus.write32(GAME_GP - 0x6928, dt.0);
                c.bus.write32(GAME_GP - 0x6924, dt.0);
                a_apply_low_speed_hold(&mut c);
                let old = F::from_f32(0.625);
                let next = if shape == 0 {
                    old + dt.div(F::from_f32(0.5))
                } else {
                    old - dt.div(F::from_f32(0.125))
                };
                assert_eq!(c.bus.read32(ALGO + 0x248), next.0);
            }
        }
    }

    fn align_setup(c: &mut Cpu, shape: u32) {
        pose(c);
        let rider = if shape / 2 == 5 { ALGO + 0xa0 } else { STATE };
        if rider != STATE {
            abi::set_word(c, A1, rider);
        }
        put(c, ALGO + 0xc0, [2.0, 1.25, -1.0, -0.5]);
        if rider == STATE {
            let velocity = if shape / 2 == 3 {
                [0.0; 4]
            } else {
                [1.0, 3.0, 2.5, -0.75]
            };
            put(c, rider + 0x20, velocity);
        }
        if shape / 2 == 4 {
            put(c, 0x004f_f120, [-0.5, -2.25, 1.75, 0.125]);
            put(c, 0x004f_f160, [0.5, 2.0, 1.0, -0.125]);
        }
        let speed = match shape / 2 {
            0 => 0.0f32,
            1 => -1.5,
            7 => 0.5,
            _ => 3.0,
        };
        c.bus.write32(rider + 0x44, speed.to_bits());
        c.bus.write32(
            rider + 0x64,
            if shape == 12 {
                0x1_0000
            } else if shape & 1 == 0 {
                0
            } else {
                0x8000_0021
            },
        );
        let keep = if shape / 2 == 4 { 0.173 } else { 0.0625 };
        c.f[12..14].copy_from_slice(&[1.125f32, keep].map(f32::to_bits));
    }

    #[test]
    fn apply_rail_align() {
        // Negative, zero and positive speed on and off rail. Include a
        // zero direction and an input alias of the retained offset.
        apply_boundary(
            0x0016_46a0,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_apply_rail_align,
            16,
            align_setup,
        );
    }

    #[test]
    fn rail_alignment_follows_rate() {
        for (hz, keep) in [(60, 0.0625f32), (120, 0.25), (240, 0.5)] {
            let mut c = fresh();
            apply_machine(&mut c, 0x0016_46a0, 7);
            align_setup(&mut c, 0);
            put(&mut c, 0x004f_f120, [0.0; 4]);
            tick::set_for_test(&mut c, hz);
            a_apply_rail_align(&mut c);
            assert_eq!(c.bus.read32(ALGO + 0xc0), (2.0 * keep).to_bits());
        }
    }
}
