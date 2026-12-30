//! Camera shake presets and requests, and the wobble angle.

use crate::abi;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, GP, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{GameCamera, GameModule};
use ssx3_game_base::replay::{is_playback, replay_state};

/// Five presets of four floats: two waveform words, amplitude, range.
const PRESETS: Addr = Addr(0x004c_53e0);
const PRESET_SIZE: u32 = 0x10;
const PRESET_AMPLITUDE: u32 = 8;
const PRESET_RANGE: u32 = 0xc;
/// One word per preset: 0 for the first, 1 for the others.
const PRESET_FLAGS: Addr = Addr(0x004c_5430);
/// Upper half of the preset addresses, which some registers keep.
const PRESET_PAGE: u64 = 0x004c_0000;
/// Twelve floats the presets are built from.
const GP_PRESET_VALUES: u32 = 0x6cb0;
const NO_RANGE: FpuF32 = FpuF32(0xbf80_0000);
const TWO: FpuF32 = FpuF32(0x4000_0000);

const GP_GAME_MODULE: u32 = 0x848;
/// `SSXApp -> GameModule`.
const APP_GAME: u32 = 0x84;

/// `CameraWobble` fields.
const GP_WOBBLE_SCALE: u32 = 0x6c1c;
const WOBBLE_BASE: u32 = 8;
const WOBBLE_CURRENT: u32 = 0x14;
const WOBBLE_AMPLITUDE: u32 = 0x1c;
const WOBBLE_TIME: u32 = 0x24;
const WOBBLE_PERIOD: u32 = 0x2c;

fn gp_off(c: &Cpu, below: u32) -> Addr {
    Addr(abi::r32(c, GP).wrapping_sub(below))
}

/// Fill the preset table. The middle three presets share a waveform and only
/// the first fades with distance.
fn init_presets(c: &mut Cpu, values: Addr) -> [FpuF32; 12] {
    let v: [FpuF32; 12] = std::array::from_fn(|i| values.off(4 * i as u32).read_fpu(c));
    let presets = [
        [v[0], v[3], v[4], v[5]],
        [v[1], v[2], v[6], NO_RANGE],
        [v[1], v[2], v[7], NO_RANGE],
        [v[1], v[2], v[8], NO_RANGE],
        [v[9], v[10], v[11], NO_RANGE],
    ];
    for (i, preset) in presets.iter().enumerate() {
        let at = PRESETS.off(PRESET_SIZE * i as u32);
        for (j, value) in preset.iter().enumerate() {
            at.off(4 * j as u32).write_fpu(c, *value);
        }
        PRESET_FLAGS
            .off(4 * i as u32)
            .write_u32(c, u32::from(i != 0));
    }
    v
}

fn a_init_presets(c: &mut Cpu) {
    let values = gp_off(c, GP_PRESET_VALUES);
    let v = init_presets(c, values);
    // The game loads the values into f1 to f12 in this order.
    let loaded = [2, 1, 0, 4, 5, 3, 6, 7, 8, 9, 10, 11].map(|i: usize| v[i].0);
    abi::set_fret(c, NO_RANGE);
    c.f[1..13].copy_from_slice(&loaded);
    abi::set_word(c, AT, NO_RANGE.0);
    abi::set_word(c, V0, PRESETS.0);
    abi::set_reg(c, V1, 1);
    abi::set_word(c, A0, PRESET_FLAGS.0);
    abi::set_reg(c, A1, PRESET_PAGE);
    abi::set_reg(c, A2, PRESET_PAGE);
    abi::ret(c);
}

/// How much of a shake is left at `distance`: all of it up to half the range,
/// none at the full range. Distances or ranges at or below zero do not fade.
/// The game leaves the upper bound in f3 when it computes a fade.
fn fade(c: &mut Cpu, distance: FpuF32, range: FpuF32) -> FpuF32 {
    if !FpuF32::ZERO.lt(distance) || !FpuF32::ZERO.lt(range) {
        return FpuF32::ONE;
    }
    let left = TWO - (distance + distance).div(range);
    abi::set_fpr(c, 3, FpuF32::ONE);
    if !left.le(FpuF32::ONE) {
        FpuF32::ONE
    } else if !FpuF32::ZERO.le(left) {
        FpuF32::ZERO
    } else {
        left
    }
}

/// Request a shake for this frame. The strongest request wins.
fn add_shake(c: &mut Cpu, camera: Addr, preset: u32, intensity: FpuF32, distance: FpuF32) {
    let app = gp_off(c, GP_GAME_MODULE).read_u32(c);
    let module = Addr(app).off(APP_GAME).lw(c);
    let replay = c.read_object::<GameModule, _>(module as u32, |g| g.replay);
    // Presets 1 to 4 are ignored while a replay plays (its state 1..9).
    let restricted = is_playback(replay_state(c, replay));
    if restricted && (1..=4).contains(&preset) {
        abi::set_fret(c, distance);
        abi::set_reg(c, V1, module);
        abi::set_reg(c, A2, 1);
        return;
    }

    let offset = preset.wrapping_mul(PRESET_SIZE);
    let entry = PRESETS.off(offset);
    let range = entry.off(PRESET_RANGE).read_fpu(c);
    let share = fade(c, distance, range);
    let current = FpuF32(c.read_object::<GameCamera, _>(camera.0, |g| g.shake_variance));
    let amplitude = entry.off(PRESET_AMPLITUDE).read_fpu(c);
    let strength = intensity * share * amplitude;
    if abi::c_lt_s(c, current, strength) {
        let cam = c.object::<GameCamera>(camera.0);
        cam.shake_type = preset;
        cam.shake_variance = strength.0;
    }
    c.object::<GameCamera>(camera.0).shaking = 1;

    c.f[0..3].copy_from_slice(&[amplitude.0, current.0, strength.0]);
    abi::set_fpr(c, 4, FpuF32::ZERO);
    abi::set_fpr(c, 13, range);
    abi::set_word(c, AT, FpuF32::ONE.0);
    abi::set_word(c, V1, offset);
    abi::set_word(c, A2, offset);
    abi::set_reg(c, A3, PRESET_PAGE);
}

fn a_add_shake(c: &mut Cpu) {
    let camera = Addr(abi::arg(c, 0));
    let preset = abi::arg(c, 1);
    let intensity = abi::farg(c, 0);
    let distance = abi::farg(c, 1);
    add_shake(c, camera, preset, intensity, distance);
    abi::set_reg(c, V0, 1);
    abi::ret(c);
}

/// The wobble's offset from its base, scaled by its age. Zero without an
/// amplitude, and a denormal amplitude counts as zero.
fn wobble_angle(c: &mut Cpu, wobble: Addr) -> FpuF32 {
    let amplitude = wobble.off(WOBBLE_AMPLITUDE).read_fpu(c);
    let still = amplitude.eq_s(FpuF32::ZERO);
    abi::set_fcc(c, still);
    abi::set_fpr(c, 4, amplitude);
    if still {
        return FpuF32::ZERO;
    }
    let scale = gp_off(c, GP_WOBBLE_SCALE).read_fpu(c);
    let time = wobble.off(WOBBLE_TIME).read_fpu(c);
    let period = wobble.off(WOBBLE_PERIOD).read_fpu(c);
    let base = wobble.off(WOBBLE_BASE).read_fpu(c);
    let offset = wobble.off(WOBBLE_CURRENT).read_fpu(c) - base;
    c.f[1..4].copy_from_slice(&[offset.0, base.0, scale.0]);
    amplitude * (time.div(period) * scale) * offset
}

fn a_wobble_angle(c: &mut Cpu) {
    adapt(c, e_wobble_angle)
}

fn e_wobble_angle(c: &mut Cpu, a: &Args) -> Done {
    let wobble = Addr(a.w(0));
    Ok(Out::fpu(wobble_angle(c, wobble)))
}

/// CameraWobble_GetAngle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wobble_angle(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001603f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wobble_angle)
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
        let wobble = Addr(x0);
        let angle = wobble_angle(c, wobble);
        abi::set_fret(c, angle);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameCamera_AddShake called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_shake(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015e360;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_shake)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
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
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let camera = Addr(x0);
        let preset = x1;
        let intensity = ssx3_game_base::ps2f::FpuF32(f0);
        let distance = ssx3_game_base::ps2f::FpuF32(f1);
        add_shake(c, camera, preset, intensity, distance);
        abi::set_reg(c, V0, 1);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_e2a8, a_init_presets, "GameCamera_InitShakePresets"),
    (0x0015_e360, a_add_shake, "GameCamera_AddShake"),
    (0x0016_03f0, a_wobble_angle, "CameraWobble_GetAngle"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_dispatch::tests::{run, setup};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fakes, fill, put_words};
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::tick;

    const MODULE: u32 = DATA + 0x5000;
    const MANAGER: u32 = DATA + 0x5100;
    /// The replay: its 0x688 bytes lie clear of the camera and the wobble.
    const STATE: u32 = DATA + 0x6000;
    const CAMERA: u32 = DATA + 0x5400;
    const WOBBLE: u32 = DATA + 0x5a00;

    /// The presets are amplitudes and distances, not steps, so they are the same
    /// at every rate.
    fn rate(c: &mut Cpu, seed: u32) {
        tick::set_for_test(c, [60, 120, 240][(seed % 3) as usize]);
    }

    // The game's own values, then twelve arbitrary words.
    #[test]
    fn game_camera_init_shake_presets_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_init_presets),
            6,
            &|c, seed| {
                let mut r = setup(c, 0x0015_e2a8, seed);
                if seed < 3 {
                    elf_image(c);
                    // The twelve preset values as the game has them (`gp - 0x6cb0`), over
                    // the synthetic image: periods, amplitudes, the first preset's range
                    // (20000) and the last one's amplitude.
                    put_words(
                        c,
                        GAME_GP - 0x6cb0,
                        &[
                            0x3d4c_cccd,
                            0x3ca3_d70a,
                            0x3c5f_ce31,
                            0x3c23_d70a,
                            0x3ecc_cccd,
                            0x469c_4000,
                            0x3d8f_5c29,
                            0x3da3_d70a,
                            0x3db8_51ec,
                            0x3dcc_cccd,
                            0x3cf5_c28f,
                            0x3fb3_3333,
                        ],
                    );
                } else {
                    fill(c, &mut r, GAME_GP - 0x6cb0, 12);
                }
                fill(c, &mut r, PRESETS.0, 25);
                rate(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// A camera with an earlier request of `current` strength, and seven presets
    /// of amplitude 0.5, 1.5 and so on, the first one below the table.
    fn shake(c: &mut Cpu, r: &mut Rng, state: u32, current: f32, range: f32) {
        c.bus.write32(GAME_GP - 0x848, MODULE);
        c.bus.write32(MODULE + 0x84, MANAGER);
        c.bus.write32(MANAGER + 0x28, STATE);
        c.bus.write32(STATE, state);
        fill(c, r, CAMERA + 0x440, 8);
        c.bus.write32(CAMERA + 0x450, 0x55);
        c.bus.write32(CAMERA + 0x454, current.to_bits());
        for i in 0..7 {
            let amplitude = 0.5 + i as f32;
            let words = [r.next_u32(), r.next_u32(), amplitude.to_bits()];
            put_words(c, PRESETS.0 - 0x10 + 0x10 * i, &words);
            c.bus.write32(PRESETS.0 - 4 + 0x10 * i, range.to_bits());
        }
    }

    // Cross the game state with the preset and every way the fade can clamp.
    // Intensity and current strength take turns against those three. The current
    // strength is below, equal to and above the request when nothing fades.
    #[test]
    fn game_camera_add_shake_boundary() {
        const STATES: [u32; 8] = [0, 1, 9, 10, 11, u32::MAX, 0x8000_0000, 5];
        const PRESET: [u32; 9] = [0, 1, 2, 3, 4, 5, u32::MAX, 0x1000_0002, 0x8000_0001];
        // Distance and range: no fade, both ends, the clamps and between them.
        const FADES: [(f32, f32); 16] = [
            (0.0, 8.0),
            (-1.0, 8.0),
            (-0.0, 8.0),
            (3.0, 0.0),
            (3.0, -1.0),
            (3.0, -0.0),
            (1.0, 8.0),
            (4.0, 8.0),
            (4.5, 8.0),
            (6.0, 8.0),
            (7.5, 8.0),
            (8.0, 8.0),
            (9.0, 8.0),
            (1.0e-40, 8.0),
            (0.3, 0.5),
            (0.6, 1.0),
        ];
        const N: u32 = 8 * 9 * 16;
        fakes::boundary_mapped(
            |c| run(c, a_add_shake),
            N,
            &|c, seed| {
                let mut r = setup(c, 0x0015_e360, seed);
                let state = STATES[(seed % 8) as usize];
                let preset = PRESET[(seed / 8 % 9) as usize];
                let (distance, range) = FADES[(seed / 72) as usize];
                let turn = seed + seed / 72;
                let intensity = [2.0f32, 0.75, -1.0][(turn % 3) as usize];
                // Without a fade the request is exactly this product. The offset
                // wraps, so preset -1 is the entry below the table.
                let index = (preset << 4) as i32 / 16;
                let product = intensity * (1.5 + index as f32);
                let current = match turn / 3 % 4 {
                    0 => 0.0f32,
                    1 => product,
                    2 => product - 0.25,
                    _ => 100.0,
                };
                shake(c, &mut r, state, current, range);
                rate(c, seed);
                c.f[12] = intensity.to_bits();
                c.f[13] = distance.to_bits();
                c.g[A0][0] = u64::from(r.next_u32()) << 32 | u64::from(CAMERA);
                c.g[A1][0] = u64::from(r.next_u32()) << 32 | u64::from(preset);
                // Half the seeds adopt the replay after its last raw write.
                if seed % 2 == 1 {
                    adopt_replay(c, STATE);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // At three quarters of the range half of the shake is left: 2 * 0.5 * 1.5.
    // An equal strength keeps the earlier request, a smaller one is replaced.
    #[test]
    fn game_camera_add_shake_tie_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_add_shake),
            9,
            &|c, seed| {
                let mut r = setup(c, 0x0015_e360, seed);
                let current = [1.5f32, 1.4999999, 1.5000001][(seed / 3) as usize];
                shake(c, &mut r, 0, current, 8.0);
                rate(c, seed);
                c.f[12] = 2.0f32.to_bits();
                c.f[13] = 6.0f32.to_bits();
                c.g[A0][0] = u64::from(CAMERA);
                c.g[A1][0] = 0;
                // Half the seeds adopt the replay after its last raw write.
                if seed % 2 == 1 {
                    adopt_replay(c, STATE);
                }
            },
            fakes::kernel_map,
            &[],
        );
        let mut c = crate::difftest::fresh();
        for (current, preset) in [(1.5f32, 0x55), (1.4999999, 0)] {
            let mut r = setup(&mut c, 0x0015_e360, 0);
            shake(&mut c, &mut r, 0, current, 8.0);
            c.f[12] = 2.0f32.to_bits();
            c.f[13] = 6.0f32.to_bits();
            c.g[A0][0] = u64::from(CAMERA);
            c.g[A1][0] = 0;
            a_add_shake(&mut c);
            // Write the typed camera back, then drop it so the next round reloads its fixture.
            c.release_object(CAMERA);
            assert_eq!(c.bus.read32(CAMERA + 0x450), preset);
            assert_eq!(c.bus.read32(CAMERA + 0x454), 0x3fc0_0000);
        }
    }

    // No amplitude in every form the FPU compares equal to zero, a zero period,
    // and arbitrary and extreme values.
    #[test]
    fn camera_wobble_get_angle_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_wobble_angle),
            60,
            &|c, seed| {
                let mut r = setup(c, 0x0016_03f0, seed);
                fill(c, &mut r, WOBBLE, 16);
                for field in [8, 0x14, 0x1c, 0x24, 0x2c] {
                    let bits = if seed < 40 { r.f32(9.0) } else { r.edge_f32() };
                    c.bus.write32(WOBBLE + field, bits);
                }
                match seed % 8 {
                    0 => c.bus.write32(WOBBLE + 0x1c, 0),
                    1 => c.bus.write32(WOBBLE + 0x1c, 0x8000_0000),
                    2 => c.bus.write32(WOBBLE + 0x1c, 0x007f_ffff),
                    3 => c.bus.write32(WOBBLE + 0x2c, 0),
                    _ => {}
                }
                c.bus.write32(GAME_GP - 0x6c1c, 0x3c00_adfd);
                rate(c, seed);
                c.g[A0][0] = u64::from(r.next_u32()) << 32 | u64::from(WOBBLE);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
