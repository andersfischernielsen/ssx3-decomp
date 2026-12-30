//! Chase camera state at handplants, takeoff and landing.

use crate::abi;
use crate::call::{Flow, VSlot};
use crate::chase_view::{Vu0Left, gp_float, per_tick_step, returning};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, AT, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::target_rider;
use ssx3_game_base::icall::{Args, icall};
use ssx3_game_base::race::{read_chase, read_rider, with_chase};
use ssx3_game_base::tick;

/// ChaseCameraAlgorithm_UpdateHandplantFade called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_handplant_fade(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162998;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_handplant_fade)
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
        let camera = Addr(x0);
        let state = Addr(x1);
        let plant = state.off(IS_HANDPLANT).lw(c);
        abi::set_reg(c, V0, plant);
        let fade = handplant_fade(c, camera, plant != 0);
        abi::set_fpr(c, 3, fade);
        state.off(HANDPLANT_FADE).write_fpu(c, fade);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_UpdateAirTransitions called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_air_transitions(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162a20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_air_transitions)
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
        let camera = Addr(x0);
        let state = Addr(x1);
        returning(c, |c| update_air_transitions(c, camera, state));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_2998,
        a_update_handplant_fade,
        "ChaseCameraAlgorithm_UpdateHandplantFade",
    ),
    (
        0x0016_2a20,
        a_update_air_transitions,
        "ChaseCameraAlgorithm_UpdateAirTransitions",
    ),
];

// RiderCamState
const VELOCITY: u32 = 0x20;
const SPEED: u32 = 0x44;
const HANDPLANT_FADE: u32 = 0x48;
const IS_HANDPLANT: u32 = 0x5c;
const IS_AIR: u32 = 0x60;

const FRAME_COUNTER: u32 = 0x0012_98c8;
const PREVIOUS_NORMAL_SLOT: u32 = 0x48;
const ZERO: FpuF32 = FpuF32::ZERO;
const ONE: FpuF32 = FpuF32::ONE;

/// Count updates after release. Only the two limits and the linear fade
/// step change with the tick rate. Both count comparisons are signed.
fn handplant_fade(c: &mut Cpu, algorithm: Addr, planted: bool) -> FpuF32 {
    abi::set_word(c, AT, ONE.0);
    if planted {
        with_chase(c, algorithm.0, |a| a.frames_since_handplant = 0);
        return ONE;
    }
    let previous = read_chase(c, algorithm.0, |a| a.frames_since_handplant) as i64 as u64;
    let cap = tick::ticks_from_frames60(c, 820);
    if (previous as i64) < i64::from(cap) {
        with_chase(c, algorithm.0, |a| {
            a.frames_since_handplant = (previous as u32).wrapping_add(1) as i32;
        });
    }
    let elapsed = read_chase(c, algorithm.0, |a| a.frames_since_handplant) as i64 as u64;
    let hold_ticks = tick::ticks_from_frames60(c, 120);
    let holding = (elapsed as i64) < i64::from(hold_ticks);
    let fade = if holding {
        ONE
    } else {
        let hold = FpuF32::from_i32(hold_ticks as i32);
        let step = gp_float(c, 0x6af4);
        let rate = per_tick_step(c, step);
        abi::set_word(c, AT, hold.0);
        abi::set_fpr(c, 1, hold);
        abi::set_fpr(c, 2, rate);
        ONE - (FpuF32::from_i32(elapsed as i32) - hold) * rate
    };
    abi::set_reg(c, V1, previous);
    abi::set_reg(c, A0, elapsed);
    abi::set_reg(c, V0, u64::from(holding));
    abi::set_fret(c, ZERO);
    if abi::c_lt_s(c, fade, ZERO) {
        ZERO
    } else {
        fade
    }
}

fn a_update_handplant_fade(c: &mut Cpu) {
    let camera = Addr(abi::arg(c, 0));
    let state = Addr(abi::arg(c, 1));
    let plant = state.off(IS_HANDPLANT).lw(c);
    abi::set_reg(c, V0, plant);
    let fade = handplant_fade(c, camera, plant != 0);
    abi::set_fpr(c, 3, fade);
    state.off(HANDPLANT_FADE).write_fpu(c, fade);
    abi::ret(c);
}

/// Normalize all four lanes with VU0's divide and multiply. Moving the
/// magnitude back through a scalar register retains velocity.zw in vf3.
fn vertical_direction(vu: &mut Vu0Left, velocity: Vec4) -> (FpuF32, FpuF32) {
    let magnitude = FpuF32(vu.length(velocity).0);
    let mut divisor = velocity;
    divisor.x.0 = magnitude.0;
    divisor.y.0 = (abi::mfc1(magnitude) >> 32) as u32;
    let unit = vu.over(divisor, velocity);
    (FpuF32(unit.z.0), magnitude)
}

/// Slot 9 is RiderCameraTarget_GetPreviousNormal (the rider's last ground normal, `+0x380`).
/// Return its value directly, leaving the receiver, rider and vector for the next call.
fn previous_normal(c: &mut Cpu, target: u64) -> Vec4 {
    let table = Addr(target as u32).lw(c);
    let receiver = VSlot::read(c, table, PREVIOUS_NORMAL_SLOT).this(target);
    let rider = target_rider(c, receiver as u32);
    let normal = Vec4::from_f32s(read_rider(c, rider, |r| r.last_ground_normal));
    abi::set_reg(c, A1, receiver);
    abi::set_reg(c, A2, rider as i32 as i64 as u64);
    abi::set_gpr128(c, V1, normal.to_bits());
    normal
}

/// A drop needs both a steep velocity and a shallow previous ground normal.
fn taking_drop(c: &mut Cpu, vu: &mut Vu0Left, camera: Addr, speed: FpuF32, velocity: Vec4) -> bool {
    abi::set_gpr128(c, V0, velocity.to_bits());
    abi::set_fret(c, speed);
    if !abi::c_lt_s(c, ZERO, speed) {
        return false;
    }
    let (vertical, magnitude) = vertical_direction(vu, velocity);
    let steep = gp_float(c, 0x6af0);
    abi::set_fret(c, vertical);
    abi::set_fpr(c, 1, magnitude);
    abi::set_fpr(c, 2, steep);
    // The old body points a0 at the getter's output quad on its stack; the getter is folded
    // (nothing is lent to it), but the address still reaches the frame-counter call. Nothing
    // reads it: it is the address a lent quad would have.
    let out = ssx3_game_base::scratch::lend(c, 0x10, |_, at| at);
    abi::set_word(c, A0, out);
    if !abi::c_lt_s(c, steep, vertical) {
        return false;
    }
    let target = read_chase(c, camera.0, |a| a.target) as i32 as i64 as u64;
    let normal = previous_normal(c, target);
    let normal_z = FpuF32(normal.z.0);
    let limit = gp_float(c, 0x6aec);
    abi::set_fpr(c, 1, normal_z);
    abi::set_fret(c, limit);
    abi::c_lt_s(c, normal_z, limit)
}

fn takeoff(c: &mut Cpu, camera: Addr, speed: FpuF32, velocity: Vec4) -> Flow {
    let mut vu = Vu0Left::default();
    let drop = taking_drop(c, &mut vu, camera, speed, velocity);
    vu.flush(c);
    if drop {
        with_chase(c, camera.0, |a| {
            a.half_pipe_init_wait = ZERO.0;
            a.doing_half_pipe_cam = 1;
        });
    }
    with_chase(c, camera.0, |a| a.airborne_last_frame = 1);
    abi::set_reg(c, V0, 1);
    let now = icall(c, FRAME_COUNTER, &Args::new().returning_to(0x0016_2b0c))?.word();
    let (last, curve) = read_chase(c, camera.0, |a| {
        (
            a.last_air_frame as i64 as u64,
            a.applying_air_func as i64 as u64,
        )
    });
    let grounded = now.wrapping_sub(last as u32) as i32;
    let minimum = tick::ticks_from_frames60(c, 31);
    if curve == 0 && i64::from(grounded) >= i64::from(minimum) {
        with_chase(c, camera.0, |a| a.air_cam_setup_countdown = 15);
    }
    abi::set_reg(c, V1, last);
    abi::set_reg(c, A0, curve);
    Ok(())
}

fn update_air_transitions(c: &mut Cpu, camera: Addr, state: Addr) -> Flow {
    let air = state.off(IS_AIR);
    let airborne = air.read_u32(c) != 0;
    let previous = read_chase(c, camera.0, |a| a.airborne_last_frame) as i64 as u64;
    let stamp = if airborne && previous != 0 {
        previous
    } else {
        if airborne {
            let speed = state.off(SPEED).read_fpu(c);
            let velocity = state.off(VELOCITY).read_vec4(c);
            takeoff(c, camera, speed, velocity)?;
        } else if previous != 0 {
            with_chase(c, camera.0, |a| {
                a.airborne_last_frame = 0;
                a.doing_half_pipe_cam = 0;
                a.half_pipe_cam_initialized = 0;
            });
        }
        // The first counter call can change the rider state.
        air.lw(c)
    };
    abi::set_reg(c, V0, stamp);
    if stamp != 0 {
        let frame = icall(c, FRAME_COUNTER, &Args::new().returning_to(0x0016_2b60))?.word();
        with_chase(c, camera.0, |a| a.last_air_frame = frame as i32);
    }
    Ok(())
}

fn a_update_air_transitions(c: &mut Cpu) {
    let camera = Addr(abi::arg(c, 0));
    let state = Addr(abi::arg(c, 1));
    returning(c, |c| update_air_transitions(c, camera, state));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chase_view::tests::stack_token;
    use crate::difftest::{
        DATA, GAME_GP, RA as CALLER, adopt_stale, elf_image, fakes, fill, fresh, put_vec,
    };
    use ssx3_ee_rt::cpu::reg::RA;
    use ssx3_game_base::camera_target::RiderCameraTarget;

    const GATE: u32 = DATA + 0x74_0000;
    const MAGIC: u32 = 0x162a_2060;
    const COUNT: u32 = GATE + 4;
    const EXPECTED: u32 = GATE + 8;
    const STOP: u32 = GATE + 12;
    const EARLY: u32 = GATE + 16;
    const PRESERVE: u32 = GATE + 20;
    const CHANGE: u32 = GATE + 24;
    const FRAME: u32 = GATE + 28;
    const LOG: u32 = GATE + 0x100;
    const CAMERA: u32 = GATE + 0x2000;
    const STATE: u32 = GATE + 0x3000;
    const OBJECT: u32 = GATE + 0x4000;
    const RIDER: u32 = GATE + 0x5000;
    const TABLE: u32 = 0x0045_b7a8;

    fn setup(c: &mut Cpu, entry: u32, seed: u32) {
        let mut rng = fakes::machine(c, seed, u64::from(entry), 0);
        c.pc = entry;
        c.g[RA][0] |= 0xadf0_10ba_0000_0000;
        c.g[A0][0] = 0xbb12_5337_0000_0000 | u64::from(CAMERA);
        c.g[A1][0] = 0xaacc_45ba_0000_0000 | u64::from(STATE);
        for vi in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(vi, rng.next_u32());
        }
        fill(c, &mut rng, CAMERA, 0xc0);
        fill(c, &mut rng, STATE, 0x20);
        c.bus.write32(GATE, MAGIC);
        tick::set_for_test(c, 60);
    }

    // Include full quads, flags and the actual VU0 state at return and
    // at both frame-counter calls. The unwinder owns the saved registers.
    fn journal(c: &mut Cpu, index: u32, saved: bool) {
        let at = LOG + 0x600 * index;
        for i in 1..32 {
            if saved || !(16..24).contains(&i) {
                let value = stack_token(abi::gpr128(c, i));
                c.bus.write128(at + 16 * i as u32, value);
            }
            let vf = c.vu0().vf(i);
            put_vec(c, at + 0x300 + 16 * i as u32, vf);
        }
        for i in 0..32 {
            if saved || !(20..24).contains(&i) {
                c.bus.write32(at + 0x200 + 4 * i as u32, c.f[i]);
            }
        }
        c.bus.write32(at + 0x280, c.pc);
        c.bus.write32(at + 0x284, c.fcr31);
        let acc = c.vu0().acc();
        put_vec(c, at + 0x500, acc);
        // The status, MAC and clip flags (16 to 18) are not reproduced: the harness compares
        // them softly.
        for vi in (1..=15).chain([19, 20, 21, 22, 23, 27]) {
            let bits = c.vu0().read_ctrl(vi);
            c.bus.write32(at + 0x510 + vi * 4, bits);
        }
    }

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        let stop = c.bus.read32(STOP);
        if stop != 0 {
            assert_eq!(c.pc, 0xdead_0000 + stop * 16);
            assert_eq!(c.bus.read32(COUNT), stop);
        } else {
            assert_eq!(c.pc, CALLER);
            assert_eq!(c.bus.read32(COUNT), c.bus.read32(EXPECTED));
        }
        journal(c, 0, stop == 0);
    }

    fn fade_setup(c: &mut Cpu, seed: u32) {
        setup(c, 0x0016_2998, seed);
        let shape = seed % 14;
        let state = if shape == 13 { CAMERA + 0x278 } else { STATE };
        if state != STATE {
            abi::set_word(c, A1, state);
        }
        let count = [
            5,
            -3,
            -1,
            118,
            119,
            120,
            126,
            127,
            128,
            819,
            820,
            821,
            i32::MAX,
            123,
        ][shape as usize];
        c.bus.write32(CAMERA + 0x2c0, count as u32);
        c.bus
            .write32(state + 0x5c, if shape == 0 { 0x8000_0081 } else { 0 });
        let rate = if seed / 14 == 0 {
            0.125f32
        } else {
            1.0 / 700.0
        };
        c.bus.write32(GAME_GP - 0x6af4, rate.to_bits());
    }

    #[test]
    fn update_handplant_fade() {
        // Reset, signed counts, hold and cap boundaries, exact zero and
        // negative fade. The last case aliases the fade output and count.
        fakes::boundary_mapped(
            |c| run(c, a_update_handplant_fade),
            28,
            &fade_setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    #[test]
    fn handplant_fade_follows_rate() {
        for (hz, scale) in [(60, 1u32), (120, 2), (240, 4)] {
            let hold = 120 * scale;
            let cap = 820 * scale;
            let mut c = fresh();
            setup(&mut c, 0x0016_2998, hz);
            tick::set_for_test(&mut c, hz);
            c.bus.write32(GAME_GP - 0x6af4, (1.0f32 / 1024.0).to_bits());
            c.bus.write32(STATE + 0x5c, 0);
            for before in [
                hold - 2,
                hold - 1,
                hold,
                hold + 31 * scale,
                cap - 1,
                cap,
                cap + 1,
            ] {
                abi::set_word(&mut c, A0, CAMERA);
                c.bus.write32(CAMERA + 0x2c0, before);
                a_update_handplant_fade(&mut c);
                let elapsed = before + u32::from(before < cap);
                let fade = 1.0 - elapsed.saturating_sub(hold) as f32 / (1024 * scale) as f32;
                assert_eq!(c.bus.read32(CAMERA + 0x2c0), elapsed);
                assert_eq!(c.bus.read32(STATE + 0x48), fade.to_bits());
                assert_eq!(abi::reg(&c, V0), u64::from(elapsed < hold));
            }
        }
    }

    fn frame_counter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        assert_eq!(c.pc, 0x0012_98c8);
        let call = c.bus.read32(COUNT) + 1;
        assert!(call <= 2);
        c.bus.write32(COUNT, call);
        journal(c, call, false);
        let stop = c.bus.read32(STOP) == call;
        if !stop || c.bus.read32(EARLY) == 0 {
            if call == 1 {
                match c.bus.read32(CHANGE) {
                    1 => c.bus.write32(STATE + 0x60, 0),
                    2 => {
                        c.bus.write32(CAMERA + 0x2cc, 950);
                        c.bus.write32(CAMERA + 0x2e0, 0);
                    }
                    _ => {}
                }
            }
            if c.bus.read32(PRESERVE) == 0 {
                let answer = c.bus.read32(FRAME).wrapping_add(call - 1);
                c.g[V0] = [
                    0xeaff_1357_0000_0000 | u64::from(answer),
                    0x1273_4589_cdef_a12b,
                ];
                c.g[V1] = [0xdeed_1234_8877_0123, 0x4567_890a_bcde_f123];
            }
            for i in 4..12 {
                c.g[i] = [
                    0x8790_0123_8877_0000 + i as u64,
                    0x1234_5678_4321_0000 + i as u64,
                ];
            }
            for i in 0..20 {
                c.f[i] = 0x4078_1234 + i as u32 + 0x100 * call;
            }
        }
        if stop {
            c.pc = 0xdead_0000 + 16 * call;
        } else {
            abi::ret(c);
        }
    }

    fn install() {
        fakes::hook(0x0012_98c8, frame_counter);
    }

    fn air_setup(c: &mut Cpu, seed: u32) {
        setup(c, 0x0016_2a20, seed);
        elf_image(c);
        tick::set_for_test(c, 60);
        // Preserve the original getter's scratch lanes in the journal.
        fn normal(c: &mut Cpu) {
            let body = ssx3_game_base::difftest::fakes::deleted_body;
            if c.bus.read32(GATE) == MAGIC {
                body(c)
            } else {
                fakes::fall_back(c)
            }
        }
        fakes::hook(0x0015_f668, normal);
        c.bus.write16(TABLE + 0x48, 0);
        c.bus.write32(TABLE + 0x4c, 0x0015_f668);
        c.bus.write32(CAMERA + 0x30, OBJECT);
        c.bus.write32(OBJECT, TABLE);
        c.bus.write32(OBJECT + 4, RIDER);
        let shape = seed / 8 % 18;
        if shape == 17 {
            // Also pass through an adjusted receiver. Use the original
            // getter at the original slot, with a separate test table.
            let table = OBJECT + 0x100;
            c.bus.write32(OBJECT, table);
            c.bus.write32(OBJECT + 0x14, RIDER);
            c.bus.write16(table + 0x48, 16);
            c.bus.write32(table + 0x4c, 0x0015_f668);
        }
        let normal_z = match shape {
            8 => 0.125f32,
            9 => 0.25,
            _ => -0.125,
        };
        put_vec(c, RIDER + 0x370, [2.0f32, 2.5, 3.0, 3.5].map(f32::to_bits));
        put_vec(
            c,
            RIDER + 0x380,
            [0.5f32, -0.75, normal_z, 1.25].map(f32::to_bits),
        );

        let state = if shape == 15 { CAMERA + 0x270 } else { STATE };
        if state != STATE {
            // A drop changes the airborne word before the second stamp.
            abi::set_word(c, A1, state);
        }
        let speed = match shape {
            3 => -1.0f32,
            4 => 0.0,
            _ => 3.25,
        };
        let velocity = match shape {
            5 => [2.0f32, -3.0, 0.5, 1.25],
            10 => [0.0; 4],
            11 => [0.125, 0.25, 5.0, 4.0],
            _ => [0.0, 0.0, 2.0, 0.0],
        };
        let steep = if shape == 6 { 1.0f32 } else { 0.85 };
        c.bus.write32(GAME_GP - 0x6af0, steep.to_bits());
        c.bus.write32(GAME_GP - 0x6aec, 0.125f32.to_bits());
        c.bus.write32(state + 0x44, speed.to_bits());
        put_vec(c, state + 0x20, velocity.map(f32::to_bits));
        c.bus.write32(
            state + 0x60,
            if shape < 2 {
                0
            } else if shape == 16 {
                0x1_0000
            } else {
                0x8000_0007
            },
        );
        c.bus.write32(
            CAMERA + 0x2d4,
            if matches!(shape, 1 | 2) {
                0xffff_1234
            } else {
                0
            },
        );
        c.bus.write32(
            CAMERA + 0x2e0,
            if matches!(shape, 9 | 14) {
                0x8000_0099
            } else {
                0
            },
        );
        let frame: u32 = match shape {
            12 => 7,
            16 => 0x1_0000,
            _ => 1000,
        };
        let elapsed = match shape {
            3 | 14 => 30,
            4 | 12 => 31,
            5 => u32::MAX,
            _ => 32,
        };
        c.bus.write32(FRAME, frame);
        c.bus.write32(CAMERA + 0x2cc, frame.wrapping_sub(elapsed));
        c.bus.write32(
            CHANGE,
            match shape {
                13 => 1,
                14 => 2,
                _ => 0,
            },
        );

        // Return with and without an answer. At each call, unwind before
        // or after its work, including the preserve-result variant.
        let calls = match shape {
            0 | 1 => 0,
            2 | 13 => 1,
            _ => 2,
        };
        c.bus.write32(EXPECTED, calls);
        let variant = (seed % 8) % (2 + 3 * calls);
        if variant >= 2 {
            c.bus.write32(STOP, 1 + (variant - 2) / 3);
            c.bus.write32(EARLY, u32::from(variant % 3 == 2));
        }
        c.bus.write32(PRESERVE, u32::from(variant % 3 == 1));
        // Half the seeds: the target (and the adjusted receiver) are live typed objects with
        // wrong bytes behind their rider words.
        if (shape + seed % 8) % 2 == 1 {
            adopt_stale::<RiderCameraTarget>(c, OBJECT);
            if shape == 17 {
                adopt_stale::<RiderCameraTarget>(c, OBJECT + 0x10);
            }
        }
    }

    #[test]
    fn update_air_transitions() {
        // Ground, landing, continuing flight, takeoff. Equalities include
        // zero speed, vertical and normal thresholds, and 31 ground ticks.
        install();
        fakes::boundary_mapped(
            |c| run(c, a_update_air_transitions),
            18 * 8,
            &air_setup,
            |_, r| {
                if r[0] == 0x0015_f668 {
                    fakes::Map::Drop(0)
                } else {
                    fakes::Map::Keep
                }
            },
            &[],
        );
    }

    #[test]
    fn takeoff_threshold_follows_rate() {
        install();
        for (hz, minimum) in [(60, 31u32), (120, 62), (240, 124)] {
            for elapsed in [minimum - 1, minimum, minimum + 1] {
                let mut c = fresh();
                air_setup(&mut c, 5 * 8);
                tick::set_for_test(&mut c, hz);
                c.bus.write32(CAMERA + 0x2cc, 1000 - elapsed);
                c.bus.write32(CAMERA + 0x2c4, 0);
                a_update_air_transitions(&mut c);
                assert_eq!(
                    c.bus.read32(CAMERA + 0x2c4),
                    if elapsed < minimum { 0 } else { 15 }
                );
                assert_eq!(c.bus.read32(CAMERA + 0x2cc), 1001);
            }
        }
    }
}
