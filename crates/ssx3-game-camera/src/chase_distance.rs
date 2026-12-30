//! Chase camera placement and field of view. Each step hands its updated
//! algorithm to CheckDistanceReset, including when a side shift is impossible.

use crate::abi;
use crate::call::call_ptr;
use crate::chase_view::{
    CHECK_DISTANCE, Vu0Left, WORLD_UP, gp_float, per_tick_factor, per_tick_step, returning,
};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A2, AT, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_chase, with_chase};

const ZERO: FpuF32 = FpuF32::ZERO;
const ONE: FpuF32 = FpuF32::ONE;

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

/// Which point `offset_point` moves.
#[derive(Clone, Copy)]
enum Point {
    LookAt,
    Eye,
}

// Rider camera state, often in the caller's frame
const DIRECTION: u32 = 0x30;
const MAIN_STATE: u32 = 0x40;
const SPEED: u32 = 0x44;
const BOOST: u32 = 0x4c;
const SLOPE: u32 = 0x54;
const AIR: u32 = 0x60;

/// Return the smoothed value and the contribution of this tick. The latter
/// survives in an FPU register at the distance check.
fn blend(old: FpuF32, sample: FpuF32, keep: FpuF32) -> (FpuF32, FpuF32) {
    let added = (ONE - keep) * sample;
    (keep * old + added, added)
}

/// Move the look-at point up or the eye down. The scaled up vector remains
/// in v0, including its upper two lanes, and the height in v1.
fn offset_point(c: &mut Cpu, algo: Addr, point: Point, amount: FpuF32, down: bool) {
    let mut vu = Vu0Left::default();
    let up = WORLD_UP.read_vec4(c);
    let offset = vu.scale(up, amount);
    let old = read_chase(c, algo.0, |x| match point {
        Point::LookAt => vec(x.target_pos),
        Point::Eye => vec(x.position),
    });
    let new = if down {
        vu.sub(old, offset)
    } else {
        vu.add(old, offset)
    };
    vu.flush(c);
    with_chase(c, algo.0, |x| match point {
        Point::LookAt => x.target_pos = field(new),
        Point::Eye => x.position = field(new),
    });
    abi::set_reg(c, AT, u64::from(ONE.0));
    abi::set_gpr128(c, V0, offset.to_bits());
    abi::set_reg(c, V1, abi::mfc1(amount));
}

fn target_height(
    c: &mut Cpu,
    old: FpuF32,
    ramp: FpuF32,
    slope: FpuF32,
    boost: FpuF32,
    [base, speed_gain, slope_gain, boost_gain, smoothing]: [FpuF32; 5],
) -> FpuF32 {
    let slope_lift = slope_gain * slope;
    let boost_lift = boost * boost_gain;
    let lift = base + ramp * speed_gain + boost_lift + slope_lift;
    let (height, added) = blend(old, lift, per_tick_factor(c, smoothing));
    c.f[..5].copy_from_slice(&[height.0, lift.0, boost_lift.0, added.0, slope_lift.0]);
    height
}

fn a_apply_target_height(c: &mut Cpu) {
    let algorithm = abi::arg64(c, 0);
    let algo = Addr(algorithm as u32);
    let state = Addr(abi::arg(c, 1));
    let tuning = std::array::from_fn(|i| abi::farg(c, i));
    returning(c, |c| {
        let excess = state.off(SPEED).read_fpu(c) - gp_float(c, 0x6ae8);
        let positive = ZERO.le(excess);
        abi::set_fcc(c, positive);
        let over = if positive { excess } else { ZERO };
        let ramp = (over * gp_float(c, 0x6ae4)).min(ONE);
        let slope = if state.off(AIR).lw(c) == 0 {
            state.off(SLOPE).read_fpu(c)
        } else {
            FpuF32(read_chase(c, algo.0, |x| x.last_target_crouch_factor))
        };
        // Both height steps publish their slope before sampling boost.
        with_chase(c, algo.0, |x| x.last_target_crouch_factor = slope.0);
        let boost = state.off(BOOST).read_fpu(c);
        let old = FpuF32(read_chase(c, algo.0, |x| x.last_height));
        let height = target_height(c, old, ramp, slope, boost, tuning);
        with_chase(c, algo.0, |x| x.last_height = height.0);
        offset_point(c, algo, Point::LookAt, height, false);
        abi::set_reg(c, A2, algorithm);
        call_ptr(c, CHECK_DISTANCE, 0x0016_2c68)
    });
}

/// Speed contributes up to four extra base lengths. The boost bonus is
/// applied after this clamp.
fn speed_distance(
    speed: FpuF32,
    base: FpuF32,
    gain: FpuF32,
    offset: FpuF32,
    scale: FpuF32,
) -> FpuF32 {
    let excess = speed - offset;
    let excess = if excess.lt(ZERO) { ZERO } else { excess };
    let term = gain * (excess * scale) * excess.sqrt();
    let max_distance = base * FpuF32(0x40a0_0000);
    max_distance.min((base + term).max(base))
}

/// The two weights were selected through pointers to stack slots. Only
/// the chosen weight is converted to the app rate.
fn follow_distance(
    c: &mut Cpu,
    vu: &mut Vu0Left,
    dir: Vec4,
    old: FpuF32,
    distance: FpuF32,
    grow: FpuF32,
    shrink: FpuF32,
) -> (FpuF32, Vec4) {
    let shrinking = abi::c_lt_s(c, distance, old);
    let keep = per_tick_factor(c, if shrinking { shrink } else { grow });
    let len = FpuF32(vu.length(dir).0);
    let (follow, added) = blend(old, distance, keep);
    let k = follow.div(len);
    let back = vu.scale(dir, k);
    c.f[..5].copy_from_slice(&[added.0, follow.0, k.0, keep.0, old.0]);
    abi::set_fpr(c, 12, distance);
    (follow, back)
}

fn a_apply_follow_distance(c: &mut Cpu) {
    let algorithm = abi::arg64(c, 0);
    let algo = Addr(algorithm as u32);
    let state = Addr(abi::arg(c, 1));
    let [base, gain, offset, boost_gain, decay, grow, shrink] =
        std::array::from_fn(|i| abi::farg(c, i));
    returning(c, |c| {
        let speed = state.off(SPEED).read_fpu(c);
        let dir = state.off(DIRECTION).read_vec4(c);
        let distance = speed_distance(speed, base, gain, offset, gp_float(c, 0x6ac4));
        let boost = state.off(BOOST).read_fpu(c);
        if FpuF32(read_chase(c, algo.0, |x| x.last_boost_warp)).lt(boost) {
            let warp = (boost_gain * boost.sqrt()).0;
            with_chase(c, algo.0, |x| x.extra_boost_dist = warp);
        }
        let stored = FpuF32(read_chase(c, algo.0, |x| x.extra_boost_dist));
        let bonus = (stored - per_tick_step(c, decay)).max(ZERO);
        let old = FpuF32(read_chase(c, algo.0, |x| x.last_dist));
        // The second boost read sees the new bonus if the two fields overlap.
        let current = state.off(BOOST).read_fpu(c);
        with_chase(c, algo.0, |x| {
            x.last_boost_warp = current.0;
            x.extra_boost_dist = bonus.0;
        });
        let mut vu = Vu0Left::default();
        let (follow, back) = follow_distance(c, &mut vu, dir, old, distance + bonus, grow, shrink);
        let look = with_chase(c, algo.0, |x| {
            x.last_dist = follow.0;
            vec(x.target_pos)
        });
        let eye = vu.sub(look, back);
        vu.flush(c);
        with_chase(c, algo.0, |x| x.position = field(eye));
        abi::set_reg(c, AT, u64::from(ONE.0));
        abi::set_reg(c, V1, algorithm);
        abi::set_gpr128(c, V0, eye.to_bits());
        abi::set_fpr(c, 5, boost);
        abi::set_fpr(c, 6, ZERO);
        call_ptr(c, CHECK_DISTANCE, 0x0016_314c)
    });
}

/// The cross product is unnormalised. Its w is explicitly cleared by a
/// masked VU subtraction.
fn side_offset(
    c: &mut Cpu,
    vu: &mut Vu0Left,
    look: Vec4,
    eye: Vec4,
    up: Vec4,
    side: FpuF32,
    look_factor: FpuF32,
) -> Option<(Vec4, Vec4)> {
    let dir = vu.sub(look, eye);
    let cross = vu.cross(up, dir);
    let side_len = FpuF32(vu.length(cross).0);
    abi::set_fpr(c, 1, side);
    abi::set_fpr(c, 12, side_len);
    if !abi::c_lt_s(c, ZERO, side_len) {
        abi::set_fret(c, ZERO);
        abi::set_gpr128(c, V0, cross.to_bits());
        abi::set_reg(c, V1, abi::mfc1(side_len));
        return None;
    }

    let distance = FpuF32(vu.length(dir).0);
    let k = (side * distance).div(side_len);
    let offset = vu.scale(cross, k);
    let eye = vu.add(eye, offset);
    let shift = vu.scale(offset, look_factor);
    let look = vu.add(look, shift);
    abi::set_fret(c, k);
    abi::set_gpr128(c, V0, shift.to_bits());
    abi::set_reg(c, V1, abi::mfc1(look_factor));
    Some((eye, look))
}

fn a_apply_side_offset(c: &mut Cpu) {
    let algo = Addr(abi::arg(c, 0));
    let side = abi::farg(c, 0);
    let look_factor = abi::farg(c, 1);
    returning(c, |c| {
        let (look, eye) = read_chase(c, algo.0, |x| (vec(x.target_pos), vec(x.position)));
        let up = WORLD_UP.read_vec4(c);
        let mut vu = Vu0Left::default();
        let moved = side_offset(c, &mut vu, look, eye, up, side, look_factor);
        vu.flush(c);
        if let Some((eye, look)) = moved {
            with_chase(c, algo.0, |x| {
                x.position = field(eye);
                x.target_pos = field(look);
            });
        }
        call_ptr(c, CHECK_DISTANCE, 0x0016_3264)
    });
}

/// Ramp between 30 and 60 km/h. The last test actually executed leaves FCC.
fn slope_ramp(c: &mut Cpu, speed: FpuF32) -> FpuF32 {
    let low = gp_float(c, 0x6abc);
    let fast = low.le(speed);
    abi::set_fcc(c, fast);
    if !fast {
        return ZERO;
    }
    let below = speed.le(gp_float(c, 0x6ab8));
    abi::set_fcc(c, below);
    if below { (speed - low).div(low) } else { ONE }
}

fn camera_height(
    c: &mut Cpu,
    old: FpuF32,
    scaled: FpuF32,
    over: FpuF32,
    slope_bonus: FpuF32,
    boost: FpuF32,
    [gain, offset, boost_gain, smoothing]: [FpuF32; 4],
) -> FpuF32 {
    let root = over.sqrt();
    let bonus = slope_bonus.max(boost_gain * boost.sqrt());
    let drop = gain * scaled * root - offset + bonus;
    let (height, added) = blend(old, drop, per_tick_factor(c, smoothing));
    c.f[..6].copy_from_slice(&[bonus.0, height.0, drop.0, added.0, root.0, over.0]);
    abi::set_fpr(c, 15, slope_bonus);
    height
}

fn a_apply_camera_height(c: &mut Cpu) {
    let algorithm = abi::arg64(c, 0);
    let algo = Addr(algorithm as u32);
    let state = Addr(abi::arg(c, 1));
    let [gain, offset, boost_gain, slope_gain, smoothing] =
        std::array::from_fn(|i| abi::farg(c, i));
    returning(c, |c| {
        let speed = state.off(SPEED).read_fpu(c);
        let excess = speed - gp_float(c, 0x6ac0);
        let over = if ZERO.le(excess) { excess } else { ZERO };
        let ramp = slope_ramp(c, speed);
        let slope = if state.off(AIR).lw(c) == 0 {
            let term = state.off(SLOPE).read_fpu(c);
            ramp * ramp * slope_gain * (term - FpuF32(0x3f00_0000))
        } else {
            FpuF32(read_chase(c, algo.0, |x| x.last_crouch_factor))
        };
        let scaled = over * gp_float(c, 0x6ab4);
        with_chase(c, algo.0, |x| x.last_crouch_factor = slope.0);
        let boost = state.off(BOOST).read_fpu(c);
        let old = FpuF32(read_chase(c, algo.0, |x| x.last_drop));
        let drop = camera_height(
            c,
            old,
            scaled,
            over,
            slope,
            boost,
            [gain, offset, boost_gain, smoothing],
        );
        with_chase(c, algo.0, |x| x.last_drop = drop.0);
        offset_point(c, algo, Point::Eye, drop, true);
        abi::set_reg(c, A2, algorithm);
        call_ptr(c, CHECK_DISTANCE, 0x0016_33a0)
    });
}

/// Ground uses the requested lag, air holds the previous scale, and the
/// remaining states take their lag from the constant pool.
fn fov(
    c: &mut Cpu,
    state: u64,
    speed: FpuF32,
    boost: FpuF32,
    old: FpuF32,
    [gain, base, widen, smoothing]: [FpuF32; 4],
) -> (FpuF32, FpuF32) {
    let scaled = speed * gp_float(c, 0x6ab0);
    let widen = (widen - ONE) * boost;
    let target = gain * scaled * speed + ONE + widen;
    let keep = match state {
        0 => per_tick_factor(c, smoothing),
        1 => ONE,
        _ => {
            let lag = gp_float(c, 0x6aac);
            per_tick_factor(c, lag)
        }
    };
    let (scale, added) = blend(old, target, keep);
    let angle = base * gp_float(c, 0x6aa8) * scale;
    c.f[..4].copy_from_slice(&[added.0, scale.0, angle.0, ONE.0]);
    abi::set_fpr(c, 12, target);
    abi::set_fpr(c, 14, widen);
    if state != 0 {
        abi::set_fpr(c, 15, keep);
    }
    (scale, angle)
}

fn a_apply_fov(c: &mut Cpu) {
    let algorithm = abi::arg64(c, 0);
    let algo = Addr(algorithm as u32);
    let rider = Addr(abi::arg(c, 1));
    let tuning = [
        abi::farg(c, 0),
        abi::farg(c, 1),
        abi::farg(c, 2),
        abi::farg(c, 3),
    ];
    returning(c, |c| {
        let speed = rider.off(SPEED).read_fpu(c);
        let boost = rider.off(BOOST).read_fpu(c);
        let state = rider.off(MAIN_STATE).lw(c);
        let old = FpuF32(read_chase(c, algo.0, |x| x.last_view_scalar));
        let (scale, angle) = fov(c, state, speed, boost, old, tuning);
        with_chase(c, algo.0, |x| {
            x.last_view_scalar = scale.0;
            x.fov = angle.0;
        });
        abi::set_reg(c, A2, state);
        abi::set_reg(c, AT, u64::from(ONE.0));
        abi::set_reg(c, V0, 1);
        abi::set_reg(c, V1, algorithm);
        call_ptr(c, CHECK_DISTANCE, 0x0016_3444)
    });
}

/// ChaseCameraAlgorithm_ApplySideOffset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_side_offset(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00163158;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_apply_side_offset)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, 0, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let algo = Addr(x0);
        let side = ssx3_game_base::ps2f::FpuF32(f0);
        let look_factor = ssx3_game_base::ps2f::FpuF32(f1);
        returning(c, |c| {
            let (look, eye) = read_chase(c, algo.0, |x| (vec(x.target_pos), vec(x.position)));
            let up = WORLD_UP.read_vec4(c);
            let mut vu = Vu0Left::default();
            let moved = side_offset(c, &mut vu, look, eye, up, side, look_factor);
            vu.flush(c);
            if let Some((eye, look)) = moved {
                with_chase(c, algo.0, |x| {
                    x.position = field(eye);
                    x.target_pos = field(look);
                });
            }
            call_ptr(c, CHECK_DISTANCE, 0x0016_3264)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_ApplyFov called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_fov(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
    f2: u32,
    f3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const START: u32 = 0x001633b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(START))
        .rehooked(a_apply_fov)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        c.f[15] = f3;
        return ssx3_game_base::call::gcall(c, START, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        START,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, f2, f3],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.f[15] = f3;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = START;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let algorithm = ssx3_ee_rt::cpu::sx(x0);
        let algo = Addr(algorithm as u32);
        let rider = Addr(x1);
        let tuning = [
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
            ssx3_game_base::ps2f::FpuF32(f2),
            ssx3_game_base::ps2f::FpuF32(f3),
        ];
        returning(c, |c| {
            let speed = rider.off(SPEED).read_fpu(c);
            let boost = rider.off(BOOST).read_fpu(c);
            let state = rider.off(MAIN_STATE).lw(c);
            let old = FpuF32(read_chase(c, algo.0, |x| x.last_view_scalar));
            let (scale, angle) = fov(c, state, speed, boost, old, tuning);
            with_chase(c, algo.0, |x| {
                x.last_view_scalar = scale.0;
                x.fov = angle.0;
            });
            abi::set_reg(c, A2, state);
            abi::set_reg(c, AT, u64::from(ONE.0));
            abi::set_reg(c, V0, 1);
            abi::set_reg(c, V1, algorithm);
            call_ptr(c, CHECK_DISTANCE, 0x0016_3444)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_2b90,
        a_apply_target_height,
        "ChaseCameraAlgorithm_ApplyTargetHeight",
    ),
    (
        0x0016_3010,
        a_apply_follow_distance,
        "ChaseCameraAlgorithm_ApplyFollowDistance",
    ),
    (
        0x0016_3158,
        a_apply_side_offset,
        "ChaseCameraAlgorithm_ApplySideOffset",
    ),
    (
        0x0016_3270,
        a_apply_camera_height,
        "ChaseCameraAlgorithm_ApplyCameraHeight",
    ),
    (0x0016_33b0, a_apply_fov, "ChaseCameraAlgorithm_ApplyFov"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chase_view::tests::{ALGO, STATE, apply_boundary, apply_machine};
    use crate::difftest::{GAME_GP, fresh, put_vec};
    use ssx3_ee_rt::cpu::reg::{A0, A1};
    use ssx3_game_base::tick;

    fn float(c: &mut Cpu, addr: u32, x: f32) {
        c.bus.write32(addr, x.to_bits());
    }

    fn quad(c: &mut Cpu, addr: u32, x: [f32; 4]) {
        put_vec(c, addr, x.map(f32::to_bits));
    }

    fn points(c: &mut Cpu) {
        abi::set_reg(c, A0, 0xcafe_1248_0000_0000 | u64::from(ALGO));
        abi::set_reg(c, A1, 0x56ab_abc1_0000_0000 | u64::from(STATE));
        quad(c, ALGO + 0x20, [3.25, -7.5, 53.0, 1.0]);
        quad(c, ALGO + 0x40, [8.0, 3.0, -5.25, -0.5]);
        quad(c, 0x004f_f160, [0.25, 0.75, -0.5, 0.125]);
        c.f[12..20].copy_from_slice(
            &[1.25_f32, 2.5, 0.75, -0.375, 0.625, 0.8125, 0.875, -7.25].map(f32::to_bits),
        );
    }

    /// Put the boost input over one of the algorithm's outputs.
    fn alias_boost(c: &mut Cpu, field: u32) -> u32 {
        let state = ALGO + field - 0x4c;
        abi::set_reg(c, A1, 0x89ab_cdef_0000_0000 | u64::from(state));
        state
    }

    fn height_inputs(c: &mut Cpu, shape: u32, slope_field: u32) {
        points(c);
        let state = if shape == 7 {
            alias_boost(c, slope_field)
        } else {
            STATE
        };
        // Equality at every speed threshold, both saturated ends, and air.
        let speed = [
            250.0, 833.3, 1031.5, 1388.9, 1666.7, 4971.0, 1719.0, 1432.0, 2000.0,
        ][shape as usize];
        float(c, state + 0x44, speed);
        float(c, state + 0x4c, if shape == 4 { 0.0 } else { 0.375 });
        float(c, state + 0x54, if shape == 5 { -3.5 } else { 0.875 });
        c.bus
            .write32(state + 0x60, if shape == 6 { 0x8000_0000 } else { 0 });
    }

    fn target_inputs(c: &mut Cpu, shape: u32) {
        float(c, GAME_GP - 0x6ae8, 1388.9);
        float(c, GAME_GP - 0x6ae4, 5.15e-4);
        float(c, ALGO + 0x208, -1.5);
        float(c, ALGO + 0x1e4, -3.625);
        height_inputs(c, shape, 0x208);
        if shape == 8 {
            // Speed ramp exactly at the upper clamp.
            float(c, GAME_GP - 0x6ae8, 1998.0);
            float(c, GAME_GP - 0x6ae4, 0.5);
        }
    }

    #[test]
    fn apply_target_height_boundary() {
        apply_boundary(
            0x0016_2b90,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_apply_target_height,
            9,
            target_inputs,
        );
    }

    fn camera_inputs(c: &mut Cpu, shape: u32) {
        float(c, GAME_GP - 0x6ac0, 1388.9);
        float(c, GAME_GP - 0x6abc, 833.3);
        float(c, GAME_GP - 0x6ab8, 1666.7);
        float(c, GAME_GP - 0x6ab4, 1e-4);
        float(c, ALGO + 0x204, 2.75);
        float(c, ALGO + 0x1d4, -1.875);
        height_inputs(c, shape, 0x204);
        if shape == 7 {
            c.f[15] = 1.5_f32.to_bits();
        } else if shape == 8 {
            // Both bonuses are exactly 0.75.
            float(c, STATE + 0x4c, 1.0);
            c.f[15] = 2.0_f32.to_bits();
        }
    }

    #[test]
    fn apply_camera_height_boundary() {
        apply_boundary(
            0x0016_3270,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_apply_camera_height,
            9,
            camera_inputs,
        );
    }

    fn follow_inputs(c: &mut Cpu, shape: u32) {
        points(c);
        let state = if shape == 7 {
            alias_boost(c, 0x1e8)
        } else {
            STATE
        };
        float(c, GAME_GP - 0x6ac4, 1e-4);
        c.f[12..19]
            .copy_from_slice(&[4.0_f32, 2.5, 120.0, 3.0, 0.25, 0.625, 0.875].map(f32::to_bits));
        // At shape 1 the speed equals the offset, the boost is unchanged,
        // the remaining bonus is exactly zero and the distance is unchanged.
        let (speed, boost, last, bonus, old) = match shape {
            0 => (50.0, 0.5, 1.0, 0.125, 11.5),
            1 => (120.0, 1.0, 1.0, 0.25, 4.0),
            2 => (620.0, 0.5, 0.125, 2.0, 5.0),
            3 => (3020.0, 0.25, 0.625, 0.75, 25.0),
            4 => {
                c.f[13] = (-2.5_f32).to_bits();
                (1120.0, 0.5, 0.25, 1.5, 1.75)
            }
            5 => (170.0, 0.125, 0.25, 3.25, 9.0),
            6 => (411.0, 0.5, 0.5, 0.125, 2.5),
            7 => (914.0, 0.25, 0.125, 0.75, 14.0),
            _ => {
                // Exactly five base lengths. The final MADD of length writes
                // vf4.x only. An extra lane would compute -4 + 1. Its value
                // is overwritten by the scale, leaving just sticky sign.
                float(c, GAME_GP - 0x6ac4, 1.0);
                c.f[13] = 2.0_f32.to_bits();
                quad(c, ALGO + 0x20, [100.0; 4]);
                c.vu0().set_acc([(-4.0_f32).to_bits(); 4]);
                c.vu0().set_vf(6, [1.0_f32.to_bits(); 4]);
                c.vu0().write_ctrl(16, 0);
                (124.0, 0.5, 0.75, 0.125, 2.0)
            }
        };
        let dir = match shape {
            5 => [0.0; 4],
            6 => [1e-25, -2e-25, 0.0, 1.0],
            8 => [1.0; 4],
            _ => [0.75, -0.25, 0.375, 0.125],
        };
        quad(c, state + 0x30, dir);
        float(c, ALGO + 0x1d0, old);
        float(c, ALGO + 0x1e8, bonus);
        float(c, ALGO + 0x1ec, last);
        float(c, state + 0x44, speed);
        float(c, state + 0x4c, boost);
    }

    #[test]
    fn apply_follow_distance_boundary() {
        apply_boundary(
            0x0016_3010,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_apply_follow_distance,
            9,
            follow_inputs,
        );
    }

    fn side_inputs(c: &mut Cpu, shape: u32) {
        points(c);
        c.f[13] = (-0.375_f32).to_bits();
        c.vu0()
            .set_vf(6, [2.0_f32, 3.0, -4.0, 5.0].map(f32::to_bits));
        match shape {
            0 => {}
            1 => quad(c, ALGO + 0x40, [3.25, -7.5, 53.0, 1.0]),
            2 => {
                // Nonzero parallel vectors and unequal w.
                quad(c, ALGO + 0x20, [8.5, 4.5, -6.25, 1.0]);
            }
            3 => {
                // The x square in the second length underflows.
                c.vu0().write_ctrl(16, 0);
                quad(c, ALGO + 0x20, [1e-25, 2.0, 3.0, 1.0]);
                quad(c, ALGO + 0x40, [0.0, 1.0, 1.0, 0.0]);
                quad(c, 0x004f_f160, [0.5, 1e-25, 0.25, 0.125]);
            }
            _ => {
                quad(c, 0x004f_f160, [0.0, 0.0, 1.0, 0.0]);
                c.f[12] = (-0.875_f32).to_bits();
            }
        }
    }

    #[test]
    fn apply_side_offset_boundary() {
        apply_boundary(
            0x0016_3158,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_apply_side_offset,
            5,
            side_inputs,
        );
    }

    fn fov_inputs(c: &mut Cpu, shape: u32) {
        points(c);
        float(c, GAME_GP - 0x6ab0, 1e-7);
        float(c, GAME_GP - 0x6aac, 0.999);
        float(c, GAME_GP - 0x6aa8, std::f32::consts::FRAC_PI_4);
        let state = if shape == 4 {
            alias_boost(c, 0x1dc)
        } else {
            STATE
        };
        float(c, ALGO, -1.5);
        float(c, ALGO + 0x1dc, 1.125);
        c.bus.write32(
            state + 0x40,
            [0, 1, 2, 0xffff_ffff, 0, 0x8000_0001][shape as usize],
        );
        float(c, state + 0x44, -2305.0);
        float(c, state + 0x4c, 0.625);
        c.f[15] = 0.8125_f32.to_bits();
        c.f[17] = 0.9375_f32.to_bits();
    }

    #[test]
    fn apply_fov_boundary() {
        apply_boundary(
            0x0016_33b0,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_apply_fov,
            6,
            fov_inputs,
        );
    }

    // Exact roots of 1/16 and 1/256 at each rate, then the linear decay
    // for a half-unit step. No production rate helper builds the expectations.
    const RATES: [(u32, f32, f32, f32); 3] = [
        (60, 0.0625, 0.00390625, 0.5),
        (120, 0.25, 0.0625, 0.25),
        (240, 0.5, 0.25, 0.125),
    ];

    fn at_rate(hz: u32, entry: u32, setup: fn(&mut Cpu, u32)) -> Box<Cpu> {
        let mut c = fresh();
        apply_machine(&mut c, entry, 7);
        setup(&mut c, 0);
        tick::set_for_test(&mut c, hz);
        c
    }

    #[test]
    fn target_height_follows_rate() {
        for (hz, keep, _, _) in RATES {
            let mut c = at_rate(hz, 0x0016_2b90, target_inputs);
            float(&mut c, ALGO + 0x1e4, 2.0);
            c.f[12..17].copy_from_slice(&[1.0_f32, 2.0, 0.0, 0.0, 0.0625].map(f32::to_bits));
            a_apply_target_height(&mut c);
            assert_eq!(c.bus.read32(ALGO + 0x1e4), (1.0 + keep).to_bits());
        }
    }

    #[test]
    fn camera_height_follows_rate() {
        for (hz, keep, _, _) in RATES {
            let mut c = at_rate(hz, 0x0016_3270, camera_inputs);
            float(&mut c, ALGO + 0x1d4, 2.0);
            c.f[12..17].copy_from_slice(&[2.0_f32, -1.0, 0.0, 1.5, 0.0625].map(f32::to_bits));
            a_apply_camera_height(&mut c);
            assert_eq!(c.bus.read32(ALGO + 0x1d4), (1.0 + keep).to_bits());
        }
    }

    #[test]
    fn follow_distance_growth_shrink_and_decay_follow_rate() {
        for (hz, grow, shrink, step) in RATES {
            for (old, keep) in [(2.0, grow), (4.0, shrink)] {
                let mut c = at_rate(hz, 0x0016_3010, follow_inputs);
                float(&mut c, ALGO + 0x1d0, old);
                float(&mut c, ALGO + 0x1e8, 2.0);
                c.f[12] = 1.0_f32.to_bits();
                c.f[16..19].copy_from_slice(&[0.5_f32, 0.0625, 0.00390625].map(f32::to_bits));
                a_apply_follow_distance(&mut c);
                let bonus = 2.0 - step;
                let distance = keep * old + (1.0 - keep) * (1.0 + bonus);
                assert_eq!(c.bus.read32(ALGO + 0x1e8), bonus.to_bits());
                assert_eq!(c.bus.read32(ALGO + 0x1d0), distance.to_bits());
            }
        }
    }

    #[test]
    fn side_offset_is_geometric_at_every_rate() {
        for (hz, _, _, _) in RATES {
            let mut c = at_rate(hz, 0x0016_3158, side_inputs);
            quad(&mut c, ALGO + 0x20, [3.0, 0.0, 0.0, 1.0]);
            quad(&mut c, ALGO + 0x40, [0.0, 0.0, 0.0, 1.0]);
            quad(&mut c, 0x004f_f160, [0.0, 1.0, 0.0, 0.0]);
            c.f[12] = 0.5_f32.to_bits();
            a_apply_side_offset(&mut c);
            assert_eq!(c.bus.read32(ALGO + 0x48), (-1.5_f32).to_bits());
            assert_eq!(c.bus.read32(ALGO + 0x28), 0.5625_f32.to_bits());
        }
    }

    #[test]
    fn fov_keeps_ground_or_pool_weight_and_holds_in_air() {
        for (hz, ground, other, _) in RATES {
            for (state, keep) in [(0, ground), (1, 1.0), (2, other)] {
                let mut c = at_rate(hz, 0x0016_33b0, fov_inputs);
                float(&mut c, GAME_GP - 0x6aac, 0.00390625);
                float(&mut c, ALGO + 0x1dc, 2.0);
                c.bus.write32(STATE + 0x40, state);
                float(&mut c, STATE + 0x44, 0.0);
                float(&mut c, STATE + 0x4c, 0.0);
                c.f[15] = 0.0625_f32.to_bits();
                a_apply_fov(&mut c);
                assert_eq!(c.bus.read32(ALGO + 0x1dc), (1.0 + keep).to_bits());
            }
        }
    }
}
