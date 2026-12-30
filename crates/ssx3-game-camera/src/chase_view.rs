//! The chase view, from the rider's heading to camera pitch and yaw.
//!
//! The chase passes' vector helpers ([`Vu0Left`]) compute with [`VuF32`] in the game's operation
//! order. The game did that arithmetic on VU0, and the VU0 context savers copy the registers it
//! left (VF3 to VF6, ACC, Q) to memory, so the helpers record those registers and write them once
//! before the next call out or return. The status and MAC flags are not reproduced.

use crate::abi;
use crate::call::{Flow, VSlot};
use crate::camera_dispatch::velocity_value;
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, add4, mul4, sub4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, AT, GP, RA, V0, V1};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::camera_target::target_rider;
use ssx3_game_base::icall::{Args, icall};
use ssx3_game_base::race::{GameCamera, read_chase, read_rider, with_chase};
use ssx3_game_base::tick;

pub(crate) const WORLD_UP: Addr = Addr(0x004f_f160);
pub(crate) const CHECK_DISTANCE: u32 = 0x0016_8150;
const ASIN: u32 = 0x0031_c128;
const ATAN: u32 = 0x0031_c228;
const ZERO: FpuF32 = FpuF32::ZERO;
const ONE: FpuF32 = FpuF32::ONE;

/// Run `body` and return to the caller with its `ra` put back. If a callee unwinds, `ra` stays as
/// that call left it. The chase passes keep nothing on the guest stack (#408).
pub(crate) fn returning(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Flow) {
    let ra = abi::reg(c, RA);
    if body(c).is_ok() {
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

pub(crate) fn gp_float(c: &mut Cpu, below: u32) -> FpuF32 {
    Addr(abi::r32(c, GP).wrapping_sub(below)).read_fpu(c)
}

/// Preserve the same fraction of the old value per second.
pub(crate) fn per_tick_factor(c: &mut Cpu, keep: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        keep
    } else {
        FpuF32(f32::from_bits(keep.0).powf(60.0 / hz as f32).to_bits())
    }
}

pub(crate) fn per_tick_step(c: &mut Cpu, step: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        step
    } else {
        step * FpuF32((60.0 / hz as f32).to_bits())
    }
}

const ALL: u8 = 0b1111;
const XYZ: u8 = 0b1110;
const ONLY_X: u8 = 0b1000;

fn quad(v: Vec4) -> [VuF32; 4] {
    [v.x, v.y, v.z, v.w]
}

fn vec4([x, y, z, w]: [VuF32; 4]) -> Vec4 {
    Vec4 { x, y, z, w }
}

/// Lanes `dest` (x = 8, y = 4, z = 2, w = 1) of `v` into a register record.
fn merge(slot: &mut (u8, [VuF32; 4]), dest: u8, v: [VuF32; 4]) {
    for (l, lane) in slot.1.iter_mut().enumerate() {
        if dest & (8 >> l) != 0 {
            *lane = v[l];
        }
    }
    slot.0 |= dest;
}

/// The VU0 registers the chase helpers write (VF3 to VF6, ACC and Q), with the lanes written so
/// far. The helpers are plain [`VuF32`] math in the order of the game's VU0 code; [`flush`]
/// writes their residue for the next reader (a callee, a VU0 context saver), once. Flush before
/// every call out and at the end.
///
/// [`flush`]: Vu0Left::flush
#[derive(Default)]
pub(crate) struct Vu0Left {
    vf: [(u8, [VuF32; 4]); 4],
    acc: (u8, [VuF32; 4]),
    q: Option<VuF32>,
}

impl Vu0Left {
    fn set(&mut self, reg: usize, dest: u8, v: [VuF32; 4]) {
        merge(&mut self.vf[reg - 3], dest, v);
    }

    /// Write the registers recorded since the last flush.
    pub(crate) fn flush(&mut self, c: &mut Cpu) {
        let left = std::mem::take(self);
        for (i, (dest, v)) in left.vf.into_iter().enumerate() {
            if dest != 0 {
                vu0_scratch::set_vf(c, 3 + i, dest, vec4(v));
            }
        }
        if left.acc.0 != 0 {
            vu0_scratch::set_acc(c, left.acc.0, vec4(left.acc.1));
        }
        if let Some(q) = left.q {
            vu0_scratch::set_q(c, q);
        }
    }

    /// `vadd.xyzw vf5, vf3, vf4` with `a` in VF3 and `b` in VF4.
    pub(crate) fn add(&mut self, a: Vec4, b: Vec4) -> Vec4 {
        let (a, b) = (quad(a), quad(b));
        let sum = add4(a, b);
        self.set(3, ALL, a);
        self.set(4, ALL, b);
        self.set(5, ALL, sum);
        vec4(sum)
    }

    /// `vsub.xyzw vf5, vf3, vf4` with `a` in VF3 and `b` in VF4.
    pub(crate) fn sub(&mut self, a: Vec4, b: Vec4) -> Vec4 {
        let (a, b) = (quad(a), quad(b));
        let difference = sub4(a, b);
        self.set(3, ALL, a);
        self.set(4, ALL, b);
        self.set(5, ALL, difference);
        vec4(difference)
    }

    /// `vmulx.xyzw vf5, vf4, vf3` with `v` in VF4 and VF3 the quadword `qmtc2` makes of the
    /// sign-extended `mfc1` of `k`.
    pub(crate) fn scale(&mut self, v: Vec4, k: FpuF32) -> Vec4 {
        let v = quad(v);
        let scaled = mul4(v, [VuF32(k.0); 4]);
        self.set(4, ALL, v);
        self.set(3, ALL, quad(Vec4::from_bits(abi::mfc1(k).into())));
        self.set(5, ALL, scaled);
        vec4(scaled)
    }

    /// VF3 (`a`) times `b` into VF4, the four products summed in VF4.x: `vadd.x vf6, vf0, vf0w`
    /// (one), `vmul`, then `vadda.x` (x plus y), `vmadda.x` and `vmadd.x` by VF6.x (plus z, plus
    /// w). VF4's other lanes keep their products, ACC.x the sum of three.
    fn products(&mut self, a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
        let p = mul4(a, b);
        let three = VuF32::madd(p[0] + p[1], VuF32::ONE, p[2]);
        let all = [VuF32::madd(three, VuF32::ONE, p[3]), p[1], p[2], p[3]];
        self.set(6, ONLY_X, [VuF32::ONE; 4]);
        merge(&mut self.acc, ONLY_X, [three; 4]);
        self.set(4, ALL, all);
        all
    }

    /// The length of `v` (in VF3): its products, then `vsqrt Q, vf4x`.
    pub(crate) fn length(&mut self, v: Vec4) -> VuF32 {
        let v = quad(v);
        self.set(3, ALL, v);
        let q = VuF32::sqrt(self.products(v, v)[0]);
        self.q = Some(q);
        q
    }

    /// VF4 after the products of `a` (VF3) and `b` (VF5): the dot product in x.
    pub(crate) fn dot(&mut self, a: Vec4, b: Vec4) -> Vec4 {
        let (a, b) = (quad(a), quad(b));
        self.set(3, ALL, a);
        self.set(5, ALL, b);
        vec4(self.products(a, b))
    }

    /// `vopmula.xyz ACC, vf4, vf5`, `vopmsub.xyz vf6, vf5, vf4` and `vsub.w vf6, vf6, vf6` with
    /// `up` in VF4 and `along` in VF5: the unnormalised `up x along`. Its w lane is the VU's
    /// self-subtraction, +0 for every input.
    pub(crate) fn cross(&mut self, up: Vec4, along: Vec4) -> Vec4 {
        let (s, t) = (quad(up), quad(along));
        let acc = [s[1] * t[2], s[2] * t[0], s[0] * t[1]];
        let cross = [
            VuF32::msub(acc[0], t[1], s[2]),
            VuF32::msub(acc[1], t[2], s[0]),
            VuF32::msub(acc[2], t[0], s[1]),
            VuF32::ZERO,
        ];
        self.set(4, ALL, s);
        self.set(5, ALL, t);
        merge(&mut self.acc, XYZ, [acc[0], acc[1], acc[2], VuF32::ZERO]);
        self.set(6, ALL, cross);
        vec4(cross)
    }

    /// `vdiv Q, vf0w, vf3x` with `divisor` in VF3, then `vmulq.xyzw vf5, vf4, Q` with `v` in VF4.
    pub(crate) fn over(&mut self, divisor: Vec4, v: Vec4) -> Vec4 {
        let q = VuF32::div(VuF32::ONE, divisor.x);
        let v = quad(v);
        let scaled = mul4(v, [q; 4]);
        self.set(3, ALL, quad(divisor));
        self.set(4, ALL, v);
        self.set(5, ALL, scaled);
        self.q = Some(q);
        vec4(scaled)
    }

    /// `d` (in VF3) times `vrsqrt Q, vf0w, vf4x` of its products, into VF5.
    pub(crate) fn unit(&mut self, d: Vec4) -> Vec4 {
        let d = quad(d);
        self.set(3, ALL, d);
        let q = VuF32::rsqrt(VuF32::ONE, self.products(d, d)[0]);
        let unit = mul4(d, [q; 4]);
        self.set(5, ALL, unit);
        self.q = Some(q);
        vec4(unit)
    }
}

/// [`Vu0Left::length`] for a caller with no other VU0 work: the registers are written at once.
pub(crate) fn length(c: &mut Cpu, v: Vec4) -> VuF32 {
    let mut vu = Vu0Left::default();
    let size = vu.length(v);
    vu.flush(c);
    size
}

fn dot(c: &mut Cpu, vu: &mut Vu0Left, a: Vec4, b: Vec4, dest: usize) -> FpuF32 {
    let result = vu.dot(a, b);
    abi::set_gpr128(c, dest, result.to_bits());
    FpuF32(result.x.0)
}

/// The second axis of the camera's orientation quaternion.
fn pitch(c: &mut Cpu, orientation: Vec4) -> Flow {
    abi::set_word(c, AT, ONE.0);
    let [x, y, z, w] =
        [orientation.x, orientation.y, orientation.z, orientation.w].map(|v| FpuF32(v.0));
    let side = y * x - w * z;
    let back = z * z + x * x;
    let up = y * z + w * x;
    let axis = Vec4 {
        x: VuF32((side + side).0),
        y: VuF32((ONE - (back + back)).0),
        z: VuF32((up + up).0),
        w: VuF32(0),
    };
    let size = length(c, axis);
    abi::set_word(c, V0, size.0);
    c.f[0] = axis.x.0;
    c.f[1] = axis.z.0;
    c.f[2] = x.0;
    c.f[3] = (w * z).0;
    c.f[4] = (back + back).0;
    c.f[5] = z.0;
    c.f[6] = (w * x).0;
    c.f[7] = axis.y.0;
    c.f[8] = (x * x).0;
    let sine = FpuF32(axis.z.0).div(FpuF32(size.0)).0;
    icall(
        c,
        ASIN,
        &Args::new().float(0, sine).returning_to(0x0015_d918),
    )?;
    Ok(())
}

fn a_get_pitch(c: &mut Cpu) {
    let orientation = Addr(abi::arg(c, 0)).off(0x30).read_vec4(c);
    returning(c, |c| pitch(c, orientation));
}

/// `ChaseCameraAlgorithm_Reset(algorithm)`, the default chase algorithm at the camera's `+0xc0`.
fn reset_default_chase(c: &mut Cpu, algorithm: Addr) -> Flow {
    icall(
        c,
        0x0016_6f28,
        &Args::whole(&[sx(algorithm.0)]).returning_to(0x0015_e040),
    )?;
    Ok(())
}

fn a_reset_default_chase(c: &mut Cpu) {
    let algorithm = Addr(abi::arg(c, 0)).off(0xc0);
    returning(c, |c| reset_default_chase(c, algorithm));
}

/// Rider_GetHipsPosition, expressed as a value so the caller doesn't
/// depend on a guest writing into its frame. The translation is the first
/// quadword in a 32-byte bone record. The target getters read by value
/// share table 0x45b7a8 with zero receiver adjustments.
fn hips(c: &mut Cpu, rider: Addr) -> Vec4 {
    let (model, index) = read_rider(c, rider.0, |r| (r.anim_model, r.bone_hips as u32));
    let bones = read_model(c, model, |m| m.bones);
    let hip = Addr(bones).off(index << 5);
    abi::set_reg(c, A1, bones as i32 as i64 as u64);
    abi::set_word(c, A2, hip.0);
    // The skeleton is a typed array: write it into its block (it stays typed) before reading it.
    c.sync_object(bones);
    hip.read_vec4(c)
}

/// The target's rider and the rider's forward row (`matrix[1]`, `+0x1b0`), what the game
/// reads through `RiderCameraTarget_GetForward`: one read of the target.
fn rider_forward(c: &mut Cpu, target: u32) -> (u32, Vec4) {
    let rider = target_rider(c, target);
    let forward = Vec4::from_f32s(read_rider(c, rider, |r| r.matrix[1]));
    (rider, forward)
}

fn vec4_of(lanes: [u32; 4]) -> Vec4 {
    let [x, y, z, w] = lanes.map(VuF32);
    Vec4 { x, y, z, w }
}

fn lanes_of(v: Vec4) -> [u32; 4] {
    [v.x.0, v.y.0, v.z.0, v.w.0]
}

fn view_direction(c: &mut Cpu, vu: &mut Vu0Left, algorithm: Addr) -> Vec4 {
    let (look, eye) = read_chase(c, algorithm.0, |a| {
        (vec4_of(a.target_pos), vec4_of(a.position))
    });
    let direction = vu.sub(look, eye);
    abi::set_gpr128(c, V0, direction.to_bits());
    direction
}

fn check_distance(c: &mut Cpu, vu: &mut Vu0Left, algorithm: Addr) {
    abi::set_word(c, AT, 20f32.to_bits());
    let direction = view_direction(c, vu, algorithm);
    let distance = FpuF32(vu.length(direction).0);
    abi::set_word(c, V1, distance.0);
    c.f[1] = distance.0;
    if !abi::c_lt_s(c, distance, FpuF32(20f32.to_bits())) {
        let max = gp_float(c, 0x6778);
        c.f[0] = max.0;
        if !abi::c_lt_s(c, max, distance) {
            return;
        }
    }
    let target = read_chase(c, algorithm.0, |a| a.target);
    let (rider, forward) = rider_forward(c, target);
    let position = hips(c, Addr(rider));
    let behind = vu.scale(forward, FpuF32(200f32.to_bits()));
    let base = vu.sub(position, behind);
    let up = WORLD_UP.read_vec4(c);
    abi::set_word(c, AT, 50f32.to_bits());
    let lift = vu.scale(up, FpuF32(50f32.to_bits()));
    let eye = vu.add(base, lift);
    with_chase(c, algorithm.0, |a| {
        a.do_snap = 1;
        a.position = lanes_of(eye);
        a.target_pos = lanes_of(position);
    });
    abi::set_word(c, A0, 1);
    abi::set_gpr128(c, V0, position.to_bits());
    abi::set_gpr128(c, V1, eye.to_bits());
    c.f[0] = 200f32.to_bits();
    c.f[1] = 50f32.to_bits();
}

fn a_check_distance(c: &mut Cpu) {
    let algorithm = Addr(abi::arg(c, 0));
    let mut vu = Vu0Left::default();
    check_distance(c, &mut vu, algorithm);
    vu.flush(c);
    abi::ret(c);
}

fn init_from_rider(c: &mut Cpu, algorithm: Addr, forward: Vec4, reach: FpuF32, drop: FpuF32) {
    let mut vu = Vu0Left::default();
    let horizontal = vu.scale(forward, reach);
    with_chase(c, algorithm.0, |a| a.last_cam_dir = lanes_of(horizontal));
    let up = WORLD_UP.read_vec4(c);
    let vertical = vu.scale(up, drop);
    let direction = vu.sub(horizontal, vertical);
    let size = vu.length(direction);
    // The scalar moves retain the high halves of the last two quad loads.
    abi::set_gpr128(c, V0, vertical.to_bits());
    abi::set_gpr128(c, V1, forward.to_bits());
    abi::set_word(c, V0, size.0);
    abi::set_word(c, V1, size.0);
    c.f[0] = size.0;
    // VF3 is the quadword `qmtc2` makes of v1: the size, over forward's high half.
    let qword = ssx3_ee_rt::cpu::sx(size.0) as u128 | (forward.to_bits() >> 64) << 64;
    let unit = vu.over(Vec4::from_bits(qword), direction);
    with_chase(c, algorithm.0, |a| a.last_cam_dir = lanes_of(unit));
    vu.flush(c);
}

fn a_init_from_rider(c: &mut Cpu) {
    let algorithm = Addr(abi::arg(c, 0));
    let target = read_chase(c, algorithm.0, |a| a.target) as i32 as i64 as u64;
    let (rider, forward) = rider_forward(c, target as u32);
    let rider = rider as i32 as i64 as u64;
    let reach = FpuF32(ssx3_game_base::abi::farg(c, 0).0);
    abi::set_reg(c, A1, target);
    abi::set_reg(c, A2, rider);
    abi::set_reg(c, A0, abi::mfc1(reach));
    init_from_rider(
        c,
        algorithm,
        forward,
        reach,
        FpuF32(ssx3_game_base::abi::farg(c, 1).0),
    );
    abi::ret(c);
}

/// Heading is measured from the first reference axis. The second chooses
/// the half of the circle, including which epsilon and half-pi to use.
fn heading(c: &mut Cpu, vu: &mut Vu0Left, flat: Vec4) -> Flow {
    let side = Addr(0x004f_f150).read_vec4(c);
    let projection = dot(c, vu, flat, side, V0);
    let positive = abi::c_lt_s(c, ZERO, projection);
    abi::set_word(c, A0, 0x0050_0000);
    let axis = Addr(0x004f_f140).read_vec4(c);
    let distance_sq = dot(c, vu, flat, flat, V0);
    let axis_sq = dot(c, vu, axis, axis, V1);
    let denominator = (distance_sq * axis_sq).sqrt();
    let epsilon = gp_float(c, if positive { 0x68b4 } else { 0x68ac });
    c.f[2] = epsilon.0;
    let angle = if abi::c_lt_s(c, denominator, epsilon) {
        if positive {
            c.f[1] = denominator.0;
        }
        ZERO
    } else {
        let along = dot(c, vu, flat, axis, V0);
        let cos = along.div(denominator);
        let lo = -ONE;
        c.f[0] = along.0;
        c.f[1] = denominator.0;
        c.f[2] = lo.0;
        let within = lo.le(cos);
        abi::set_fcc(c, within);
        let sine = if within {
            abi::set_word(c, AT, ONE.0);
            c.f[0] = ONE.0;
            cos.min(ONE).0
        } else {
            abi::set_word(c, AT, lo.0);
            lo.0
        };
        vu.flush(c);
        let resume = if positive { 0x0016_67bc } else { 0x0016_6884 };
        let r = icall(c, ASIN, &Args::new().float(0, sine).returning_to(resume))?;
        let quarter = gp_float(c, if positive { 0x68b0 } else { 0x68a8 });
        if positive {
            c.f[1] = quarter.0;
        }
        quarter - FpuF32(r.f0)
    };
    c.f[0] = if positive {
        angle.0
    } else {
        c.f[1] = angle.0;
        (gp_float(c, 0x68a4) - angle).0
    };
    Ok(())
}

fn compute_angles(c: &mut Cpu, vu: &mut Vu0Left, algorithm: Addr) -> Flow {
    let mut flat = view_direction(c, vu, algorithm);
    let height = FpuF32(flat.z.0);
    flat.z = VuF32(0);
    let span = FpuF32(vu.length(flat).0);
    abi::set_word(c, V0, span.0);
    let ratio = height.div(span).0;
    vu.flush(c);
    let r = icall(
        c,
        ATAN,
        &Args::new().float(0, ratio).returning_to(0x0016_66b0),
    )?;
    c.f[3] = 0;
    c.f[0] = (-FpuF32(r.f0)).0;
    let pitch_bits = c.f[0];
    with_chase(c, algorithm.0, |a| a.pitch = pitch_bits);
    let yaw = if abi::c_lt_s(c, ZERO, span) {
        heading(c, vu, flat)?;
        c.f[0]
    } else {
        0
    };
    with_chase(c, algorithm.0, |a| a.heading = yaw);
    Ok(())
}

fn a_compute_angles(c: &mut Cpu) {
    let algorithm = Addr(abi::arg(c, 0));
    returning(c, |c| {
        let mut vu = Vu0Left::default();
        let flow = compute_angles(c, &mut vu, algorithm);
        vu.flush(c);
        flow
    });
}

const PRESETS: Addr = Addr(0x004c_53e0);
const FLAGS: Addr = Addr(0x004c_5430);

/// Ramp from zero at 60 to full strength at 120.
fn speed_factor(c: &mut Cpu, velocity: Vec4) -> FpuF32 {
    let magnitude = length(c, velocity);
    abi::set_word(c, V0, magnitude.0);
    let speed = FpuF32(magnitude.0) * gp_float(c, 0x6c7c);
    c.f[1] = speed.0;
    let start = FpuF32(60f32.to_bits());
    let full = FpuF32(120f32.to_bits());
    if !start.le(speed) {
        abi::set_word(c, AT, start.0);
        ZERO
    } else if speed.le(full) {
        abi::set_word(c, AT, full.0);
        (speed - start).div(start)
    } else {
        abi::set_word(c, AT, ONE.0);
        ONE
    }
}

fn request_shake(c: &mut Cpu, camera: u64, target: Addr, boost: FpuF32) -> Flow {
    // Fold the target's slot 3 (the rider interface's velocity, by value).
    let velocity = velocity_value(c, target)?;
    let strength = speed_factor(c, velocity);
    let high = gp_float(c, 0x6c78);
    c.f[0] = high.0;
    let (preset, resume) = if abi::c_lt_s(c, high, boost) {
        (3, 0x0015_e578)
    } else {
        let medium = gp_float(c, 0x6c74);
        c.f[0] = medium.0;
        if abi::c_lt_s(c, medium, boost) {
            (2, 0x0015_e5a0)
        } else {
            (1, 0x0015_e5b4)
        }
    };
    let args = Args::whole(&[camera, sx(preset)])
        .float(0, strength.0)
        .float(1, 0)
        .returning_to(resume);
    icall(c, 0x0015_e360, &args)?;
    Ok(())
}

/// The shake preset's three parameters in f12..f14, returning to `resume`.
fn shake_floats(args: Args, [p0, p1, p2]: [u32; 3], resume: u32) -> Args {
    args.float(0, p0)
        .float(1, p1)
        .float(2, p2)
        .returning_to(resume)
}

/// `mShaking` as the sign-extended word a load leaves in a register.
fn request_word(c: &mut Cpu, camera: u32) -> u64 {
    c.read_object::<GameCamera, _>(camera, |g| g.shaking) as i64 as u64
}

fn update_shake(c: &mut Cpu, camera: u64) -> Flow {
    let cam = Addr(camera as u32);
    let controller = Addr(c.read_object::<GameCamera, _>(camera as u32, |g| g.chase_controller));
    let target = controller.off(0x20).lw(c);
    let table = Addr(target as u32).lw(c);
    let method = VSlot::read(c, table, 0x88);
    abi::set_reg(c, V1, table);
    abi::set_reg(c, V0, method.func);
    let r = icall(
        c,
        method.func as u32,
        &Args::whole(&[method.this(target)]).returning_to(0x0015_e4a0),
    )?;
    let boost = FpuF32(r.f0);
    let disabled = Addr(abi::r32(c, GP).wrapping_sub(0x6a0)).read_u32(c) & 1;
    if disabled == 0 {
        let minimum = gp_float(c, 0x6c80);
        c.f[0] = minimum.0;
        if abi::c_lt_s(c, minimum, boost) {
            request_shake(c, camera, Addr(target as u32), boost)?;
        }
    }
    let (preset, strength) =
        c.read_object::<GameCamera, _>(camera as u32, |g| (g.shake_type, g.shake_variance));
    let flag_at = FLAGS.off(preset << 2);
    let flag = flag_at.lw(c);
    let settings = PRESETS.off(preset << 4);
    let parameters = [settings.read_u32(c), settings.off(4).read_u32(c), strength];
    let algorithm = cam.off(0xc0);
    let current = request_word(c, camera as u32);
    abi::set_word(c, V1, flag_at.0);
    abi::set_reg(c, V0, current);
    if current != 0 {
        let previous =
            c.read_object::<GameCamera, _>(camera as u32, |g| g.shaking_last_frame) as i64 as u64;
        abi::set_reg(c, V0, previous);
        if previous == 0 {
            let args = Args::whole(&[sx(algorithm.0), sx(PRESETS.0), sx(settings.0)]);
            icall(c, 0x0016_56b0, &shake_floats(args, parameters, 0x0015_e618))?;
        }
    }
    let active = request_word(c, camera as u32);
    let args = Args::whole(&[sx(algorithm.0), active, flag]);
    icall(c, 0x0016_5938, &shake_floats(args, parameters, 0x0015_e634))?;
    let last = request_word(c, camera as u32);
    abi::set_reg(c, V0, last);
    let state = c.object::<GameCamera>(camera as u32);
    state.shake_variance = 0;
    state.shaking_last_frame = last as u32 as i32;
    state.shaking = 0;
    Ok(())
}

fn a_update_shake(c: &mut Cpu) {
    let camera = abi::arg64(c, 0);
    returning(c, |c| update_shake(c, camera));
}

/// GameCamera_ResetDefaultChase called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset_default_chase(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015e030;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset_default_chase)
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
        let algorithm = Addr(x0).off(0xc0);
        returning(c, |c| reset_default_chase(c, algorithm));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameCamera_UpdateShake called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_shake(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015e460;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_shake)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let camera = ssx3_ee_rt::cpu::sx(x0);
        returning(c, |c| update_shake(c, camera));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_ComputeAngles called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_compute_angles(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00166640;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_compute_angles)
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
        let algorithm = Addr(x0);
        returning(c, |c| {
            let mut vu = Vu0Left::default();
            let flow = compute_angles(c, &mut vu, algorithm);
            vu.flush(c);
            flow
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_CheckDistanceReset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_check_distance(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00168150;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_check_distance)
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
        let algorithm = Addr(x0);
        let mut vu = Vu0Left::default();
        check_distance(c, &mut vu, algorithm);
        vu.flush(c);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_InitFromRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init_from_rider(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00166550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init_from_rider)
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
        let algorithm = Addr(x0);
        let target = read_chase(c, algorithm.0, |a| a.target) as i32 as i64 as u64;
        let (rider, forward) = rider_forward(c, target as u32);
        let rider = rider as i32 as i64 as u64;
        let reach = FpuF32(ssx3_game_base::ps2f::FpuF32(f0).0);
        abi::set_reg(c, A1, target);
        abi::set_reg(c, A2, rider);
        abi::set_reg(c, A0, abi::mfc1(reach));
        init_from_rider(
            c,
            algorithm,
            forward,
            reach,
            FpuF32(ssx3_game_base::ps2f::FpuF32(f1).0),
        );
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_d880, a_get_pitch, "CameraBase_GetPitch"),
    (
        0x0015_e030,
        a_reset_default_chase,
        "GameCamera_ResetDefaultChase",
    ),
    (0x0015_e460, a_update_shake, "GameCamera_UpdateShake"),
    (
        0x0016_6550,
        a_init_from_rider,
        "ChaseCameraAlgorithm_InitFromRider",
    ),
    (
        0x0016_6640,
        a_compute_angles,
        "ChaseCameraAlgorithm_ComputeAngles",
    ),
    (
        CHECK_DISTANCE,
        a_check_distance,
        "ChaseCameraAlgorithm_CheckDistanceReset",
    ),
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::difftest::{
        DATA, GAME_GP, RA as CALLER, SP as STACK, adopt_stale, elf_image, fakes, fill, fresh,
        put_vec,
    };
    use ssx3_ee_rt::cpu::reg::{A3, RA, SP, T0, T1, T2, T3};
    use ssx3_ee_rt::vu0::{Src, W, X, Y, Z};
    use ssx3_game_base::camera_target::RiderCameraTarget;
    use std::cell::Cell;

    const TARGET_PTR: u32 = 0x30;
    const LOOK: u32 = 0x20;
    const EYE: u32 = 0x40;

    const PRESET: u32 = 0x450;
    const STRENGTH: u32 = 0x454;
    const REQUEST: u32 = 0x458;
    const LAST_REQUEST: u32 = 0x45c;

    const GATE: u32 = DATA + 0x72_0000;
    const MAGIC: u32 = 0x1681_505a;
    const CALLS: u32 = GATE + 4;
    const EXPECT: u32 = GATE + 8;
    const STOP: u32 = GATE + 12;
    const EARLY: u32 = GATE + 16;
    const PRESERVE: u32 = GATE + 20;
    const BOOST: u32 = GATE + 24;
    pub(crate) const RAIL: u32 = GATE + 28;
    const RESULT: u32 = GATE + 0x1800;
    pub(crate) const ALGO: u32 = GATE + 0x2000;
    pub(crate) const STATE: u32 = GATE + 0x3000;
    const TARGET: u32 = GATE + 0x4000;
    const RIDER: u32 = GATE + 0x5000;
    const POSE: u32 = GATE + 0x6000;
    const BONES: u32 = GATE + 0x7000;
    const VELOCITY: u32 = GATE + 0x8000;
    /// The rider's forward row (`matrix[1]`).
    const FORWARD: u32 = 0x1b0;

    /// A register as the journals record it: a stack address (anywhere in the window below the
    /// fixture's `sp`, or at it) is one token; the old bodies open frames there, the typed ones
    /// keep nothing on the guest stack (#408).
    pub(crate) fn stack_token(v: u128) -> u128 {
        let lo = v as u64;
        let sign = lo >> 32;
        let at = lo as u32;
        if (sign == 0 || sign == 0xffff_ffff) && (STACK - 0x4000..=STACK).contains(&at) {
            (v & !u128::from(u64::MAX)) | u128::from(STACK)
        } else {
            v
        }
    }

    fn journal(c: &mut Cpu, at: u32) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3, V0, V1, AT, SP, RA]
            .into_iter()
            .enumerate()
        {
            let value = stack_token(abi::gpr128(c, reg));
            c.bus.write128(at + i as u32 * 16, value);
        }
        for i in 0..20 {
            c.bus.write32(at + 0xd0 + 4 * i as u32, c.f[i]);
        }
        c.bus.write32(at + 0x120, c.fcr31);
        c.bus.write32(at + 0x124, c.pc);
        for i in 1..32 {
            let quad = c.vu0().vf(i);
            put_vec(c, at + 0x140 + 16 * i as u32, quad);
        }
        let acc = c.vu0().acc();
        put_vec(c, at + 0x340, acc);
        // The status, MAC and clip flags (16 to 18) are not reproduced: the harness compares
        // them softly.
        for i in (1..=15).chain([19, 20, 21, 22, 23, 27]) {
            let value = c.vu0().read_ctrl(i);
            c.bus.write32(at + 0x350 + 4 * i, value);
        }
    }

    fn callee(c: &mut Cpu, pc: u32) {
        assert_eq!(c.pc, pc);
        let n = c.bus.read32(CALLS) + 1;
        assert!(n <= 5);
        c.bus.write32(CALLS, n);
        journal(c, GATE + n * 0x400);
        let stop = c.bus.read32(STOP) == n;
        if !stop || c.bus.read32(EARLY) == 0 {
            let keep = c.bus.read32(PRESERVE) != 0;
            let mut result = 0xfedc_ba98_7000_0000 | u64::from(n);
            match pc {
                0x15f908 => result = u64::from(c.bus.read32(RAIL)),
                0x15f700 => c.f[0] = c.bus.read32(BOOST),
                0x140910 => {
                    let ptr = if keep { pc } else { VELOCITY };
                    let velocity = c.bus.read128(VELOCITY + 16);
                    c.bus.write128(ptr, velocity);
                    result = ptr.into();
                }
                0x15e360 => {
                    let camera = abi::arg(c, 0);
                    c.bus.write32(camera + PRESET, abi::arg(c, 1));
                    c.bus.write32(camera + STRENGTH, c.f[12]);
                    c.bus.write32(camera + REQUEST, 0x8023_1234);
                }
                0x1656b0 | 0x165938 => {
                    let camera = abi::arg(c, 0).wrapping_sub(0xc0);
                    c.bus.write32(camera + REQUEST, 0x8712_0000 + n);
                    c.bus.write32(camera + STRENGTH, 0x4567_1234);
                }
                ASIN | ATAN => c.f[0] = (0.3125 * n as f32).to_bits(),
                _ => {}
            }
            if !keep {
                abi::set_reg(c, V0, result);
                abi::set_reg(c, V1, !result);
            }
        }
        if stop {
            c.pc = 0xdead_0000 + 16 * n;
        } else {
            abi::ret(c);
        }
    }

    macro_rules! callees {
        ($($name:ident $shard:ident $slot:ident $body:ident $pc:expr;)*)=>{
            $(fn $name(c:&mut Cpu) {
                if c.bus.read32(GATE)!=MAGIC {
                    return fakes::fall_back(c);
                }
                callee(c,$pc);
            })*
            fn hook() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($shard::$slot)),$name);)*
            }
        };
    }

    callees! {
        distance s02 OVERRIDE_00168150 f_00168150__generated CHECK_DISTANCE;
        rail s01 OVERRIDE_0015F908 f_0015f908__generated 0x15f908;
        boost s01 OVERRIDE_0015F700 f_0015f700__generated 0x15f700;
        velocity s01 OVERRIDE_00140910 f_00140910__generated 0x140910;
        request s01 OVERRIDE_0015E360 f_0015e360__generated 0x15e360;
        start s01 OVERRIDE_001656B0 f_001656b0__generated 0x1656b0;
        apply s01 OVERRIDE_00165938 f_00165938__generated 0x165938;
        reset s02 OVERRIDE_00166F28 f_00166f28__generated 0x166f28;
        asin s10 OVERRIDE_0031C128 f_0031c128__generated ASIN;
        atan s10 OVERRIDE_0031C228 f_0031c228__generated ATAN;
    }

    pub(crate) fn apply_machine(c: &mut Cpu, entry: u32, seed: u32) {
        hook();
        let mut rng = fakes::machine(c, seed, entry.into(), 0);
        elf_image(c);
        tick::set_for_test(c, 60);
        c.pc = entry;
        c.g[RA][0] |= 0xaec0_1234_0000_0000;
        for i in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(
                i,
                if i == 16 && seed % 2 == 0 {
                    0
                } else {
                    rng.next_u32()
                },
            );
        }
        fill(c, &mut rng, ALGO, 0x120);
        fill(c, &mut rng, STATE, 0x40);
        c.bus.write32(GATE, MAGIC);
        abi::set_word(c, A0, ALGO);
        abi::set_word(c, A1, STATE);
        c.bus.write32(ALGO + TARGET_PTR, TARGET);
        c.bus.write32(TARGET, 0x45b7a8);
        c.bus.write32(TARGET + 4, RIDER);
        c.bus.write32(RIDER + 0x6c0, 0x459c18);
        put_vec(c, 0x4ff120, [0; 4]);
        put_vec(c, WORLD_UP.0, [0, 0, ONE.0, 0]);
    }

    /// The target's vtable entry at `slot` as the game has it (`0x45b7a8`: every delta 0),
    /// over the synthetic image.
    pub(crate) fn target_slot(c: &mut Cpu, slot: u32, method: u32) {
        c.bus.write16(0x45b7a8 + slot, 0);
        c.bus.write32(0x45b7a8 + slot + 4, method);
    }

    fn folded(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] {
            0x15f568 | 0x11ff48 | 0x15f5f8 | 0x15f5b0 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    // The boundary runner takes function pointers, so bind the two entries
    // to this test thread while the same journal wraps each side.
    thread_local! {
        static ENTRIES:Cell<Option<[GuestFn;2]>>=const {Cell::new(None)};
    }

    fn run(c: &mut Cpu, side: usize) {
        ENTRIES.with(|pair| pair.get().unwrap()[side])(c);
        let stop = c.bus.read32(STOP);
        let count = c.bus.read32(CALLS);
        if stop == 0 {
            assert_eq!(c.pc, CALLER);
            assert_eq!(count, c.bus.read32(EXPECT));
        } else {
            assert_eq!(c.pc, 0xdead_0000 + 16 * stop);
            assert_eq!(count, stop);
        }
        journal(c, RESULT);
    }

    // The journal includes the scratch lanes produced by these folded
    // getters. Chain to the installed slots for other fixtures.
    fn reference_getters() {
        macro_rules! getter {
            ($name:ident,$shard:ident,$slot:ident,$generated:ident) => {
                fn $name(c: &mut Cpu) {
                    let body = ssx3_game_base::difftest::fakes::deleted_body;
                    if c.bus.read32(GATE) == MAGIC {
                        body(c)
                    } else {
                        fakes::fall_back(c)
                    }
                }
                fakes::hook(
                    ssx3_game_base::ports::named(stringify!($shard::$slot)),
                    $name,
                );
            };
        }
        getter!(position, s01, OVERRIDE_0015F568, f_0015f568__generated);
        getter!(rider_hips, s00, OVERRIDE_0011FF48, f_0011ff48__generated);
        getter!(forward, s01, OVERRIDE_0015F5F8, f_0015f5f8__generated);
    }

    fn boundary(
        entry: u32,
        old: GuestFn,
        typed: GuestFn,
        shapes: u32,
        calls: fn(u32) -> u32,
        setup: fn(&mut Cpu, u32),
    ) {
        let cases: Vec<_> = (0..shapes)
            .flat_map(|shape| {
                let n = calls(shape);
                (0..if n == 0 { 1 } else { 2 + 3 * n }).map(move |variant| (shape, n, variant))
            })
            .collect();
        ENTRIES.with(|pair| pair.set(Some([old, typed])));
        fakes::boundary_mapped(
            |c| run(c, 1),
            cases.len() as u32,
            &|c, seed| {
                let (shape, n, variant) = cases[seed as usize];
                apply_machine(c, entry, seed);
                if matches!(entry, CHECK_DISTANCE | 0x166550) {
                    reference_getters();
                    for (slot, method) in [(8, 0x0015_f568), (0x20, 0x0015_f5f8)] {
                        c.bus.write16(0x45b7a8 + slot, 0);
                        c.bus.write32(0x45b7a8 + slot + 4, method);
                    }
                }
                c.bus.write32(EXPECT, n);
                if variant >= 2 {
                    c.bus.write32(STOP, 1 + (variant - 2) / 3);
                    c.bus.write32(EARLY, u32::from(variant % 3 == 2));
                }
                c.bus.write32(PRESERVE, u32::from(variant % 3 == 1));
                setup(c, shape);
                // Half the seeds of this file's target readers: the target is a live typed
                // object with a wrong rider word behind it.
                if seed % 2 == 1 && matches!(entry, CHECK_DISTANCE | 0x166550 | 0x15e460) {
                    adopt_stale::<RiderCameraTarget>(c, TARGET);
                }
            },
            folded,
            &[],
        );
    }

    pub(crate) fn apply_boundary(
        entry: u32,
        old: GuestFn,
        typed: GuestFn,
        shapes: u32,
        setup: fn(&mut Cpu, u32),
    ) {
        let calls: fn(u32) -> u32 = if entry == 0x1641c0 { |_| 2 } else { |_| 1 };
        boundary(entry, old, typed, shapes, calls, setup);
    }

    fn skeleton(c: &mut Cpu, index: u32) {
        c.bus.write32(RIDER + 0x780, POSE);
        c.bus.write32(RIDER + 0x89c, index);
        c.bus.write32(POSE + 0x2c, BONES);
        put_vec(
            c,
            BONES + 32 * index,
            [1.25f32, -2.5, 3.75, 1.0].map(f32::to_bits),
        );
    }

    /// The game's VU0 code of each helper, run on the VU model: what the helpers did before
    /// they were plain arithmetic.
    #[derive(Clone, Copy, Debug)]
    enum Op {
        Add(Vec4, Vec4),
        Sub(Vec4, Vec4),
        Scale(Vec4, FpuF32),
        Length(Vec4),
        Dot(Vec4, Vec4),
        Cross(Vec4, Vec4),
        Over(Vec4, Vec4),
        Unit(Vec4),
    }

    fn vu_set(c: &mut Cpu, reg: usize, v: Vec4) {
        c.vu0().set_vf(reg, lanes_of(v));
    }

    fn vu_get(c: &mut Cpu, reg: usize) -> Vec4 {
        vec4_of(c.vu0().vf(reg))
    }

    fn vu_products(c: &mut Cpu, rhs: Src) {
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, rhs);
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    }

    fn on_vu0(c: &mut Cpu, op: Op) -> Vec4 {
        match op {
            Op::Add(a, b) | Op::Sub(a, b) => {
                vu_set(c, 3, a);
                vu_set(c, 4, b);
                if matches!(op, Op::Add(..)) {
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                } else {
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                }
                vu_get(c, 5)
            }
            Op::Scale(v, k) => {
                vu_set(c, 4, v);
                vu_set(c, 3, Vec4::from_bits(abi::mfc1(k).into()));
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                vu_get(c, 5)
            }
            Op::Length(v) => {
                vu_set(c, 3, v);
                vu_products(c, Src::Vec(3));
                c.vu0().sqrt(4, 0);
                c.vu0().waitq();
                Vec4 {
                    x: VuF32(c.vu0().read_ctrl(22)),
                    ..Vec4::default()
                }
            }
            Op::Dot(a, b) => {
                vu_set(c, 3, a);
                vu_set(c, 5, b);
                vu_products(c, Src::Vec(5));
                vu_get(c, 4)
            }
            Op::Cross(up, along) => {
                vu_set(c, 4, up);
                vu_set(c, 5, along);
                c.vu0().opmula(4, 5);
                c.vu0().opmsub(6, 5, 4);
                c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                vu_get(c, 6)
            }
            Op::Over(divisor, v) => {
                vu_set(c, 3, divisor);
                c.vu0().div(0, 3, 3, 0);
                vu_set(c, 4, v);
                c.vu0().waitq();
                c.vu0().mul(0b1111, 5, 4, Src::Q);
                vu_get(c, 5)
            }
            Op::Unit(d) => {
                vu_set(c, 3, d);
                vu_products(c, Src::Vec(3));
                c.vu0().rsqrt(0, 3, 4, 0);
                c.vu0().waitq();
                c.vu0().mul(0b1111, 5, 3, Src::Q);
                vu_get(c, 5)
            }
        }
    }

    fn native(vu: &mut Vu0Left, op: Op) -> Vec4 {
        match op {
            Op::Add(a, b) => vu.add(a, b),
            Op::Sub(a, b) => vu.sub(a, b),
            Op::Scale(v, k) => vu.scale(v, k),
            Op::Length(v) => Vec4 {
                x: vu.length(v),
                ..Vec4::default()
            },
            Op::Dot(a, b) => vu.dot(a, b),
            Op::Cross(up, along) => vu.cross(up, along),
            Op::Over(divisor, v) => vu.over(divisor, v),
            Op::Unit(d) => vu.unit(d),
        }
    }

    fn edge_lanes(r: &mut Rng) -> [u32; 4] {
        [(); 4].map(|()| r.edge_f32())
    }

    fn any_op(r: &mut Rng) -> Op {
        let mut v = || vec4_of(edge_lanes(r));
        let (a, b) = (v(), v());
        match r.next_u32() % 8 {
            0 => Op::Add(a, b),
            1 => Op::Sub(a, b),
            2 => Op::Scale(a, FpuF32(b.x.0)),
            3 => Op::Length(a),
            4 => Op::Dot(a, b),
            5 => Op::Cross(a, b),
            6 => Op::Over(a, b),
            _ => Op::Unit(a),
        }
    }

    /// The helpers' results and the registers they leave (VF0 to VF31, ACC, Q) against the game's
    /// VU0 code, over edge-valued inputs and registers, one to three helpers per flush.
    #[test]
    fn helpers_match_the_vu0_code() {
        let (mut old, mut new) = (fresh(), fresh());
        let mut r = Rng(0x0410_1681_50c4_a5e1);
        for case in 0..20_000u32 {
            for reg in 1..32 {
                let v = edge_lanes(&mut r);
                old.vu0().set_vf(reg, v);
                new.vu0().set_vf(reg, v);
            }
            let acc = edge_lanes(&mut r);
            old.vu0().set_acc(acc);
            new.vu0().set_acc(acc);
            let q = r.edge_f32();
            old.vu0().write_ctrl(22, q);
            new.vu0().write_ctrl(22, q);
            let mut vu = Vu0Left::default();
            for _ in 0..1 + case % 3 {
                let op = any_op(&mut r);
                let expected = on_vu0(&mut old, op);
                let got = native(&mut vu, op);
                assert_eq!(expected.to_bits(), got.to_bits(), "case {case}: {op:?}");
            }
            vu.flush(&mut new);
            for reg in 0..32 {
                assert_eq!(old.vu0().vf(reg), new.vu0().vf(reg), "case {case}: vf{reg}");
            }
            assert_eq!(old.vu0().acc(), new.vu0().acc(), "case {case}: acc");
            let q = [&mut old, &mut new].map(|c| c.vu0().read_ctrl(22));
            assert_eq!(q[0], q[1], "case {case}: q");
        }
    }

    #[test]
    fn original_rate_preserves_coefficient_bits() {
        let mut c = fresh();
        tick::set_for_test(&mut c, 60);
        // No multiply or host powf on the original path, including EE
        // words that host arithmetic would flush or treat as NaNs.
        for bits in [1, 0x7f80_0001, 0x8000_0000, 0x3f40_0000] {
            assert_eq!(per_tick_factor(&mut c, FpuF32(bits)).0, bits);
            assert_eq!(per_tick_step(&mut c, FpuF32(bits)).0, bits);
        }
    }

    /// The typed read's position and its `a1`/`a2` are the outcome.
    #[test]
    fn hips_matches_rider_get_hips_position() {
        use crate::difftest::vectors::{self, Digest};
        for (n, index) in [0, 1, 7, 19].into_iter().enumerate() {
            let mut c = fresh();
            apply_machine(&mut c, 0x11ff48, index);
            skeleton(&mut c, index);
            abi::set_reg(&mut c, A0, 0xaecd_abed_0000_0000 | u64::from(STATE));
            abi::set_word(&mut c, A1, RIDER);
            abi::set_word(&mut c, A1, RIDER);
            abi::set_word(&mut c, A2, 0x1234);
            let hip = hips(&mut c, Addr(RIDER)).to_bits();
            let regs = [abi::reg(&c, A1), abi::reg(&c, A2)];
            let mut d = Digest::default();
            d.u64(hip as u64);
            d.u64((hip >> 64) as u64);
            for r in regs {
                d.u64(r);
            }
            vectors::check_outcome(n as u32, &d);
        }
    }

    /// Stands in for the typed skeleton, whose type is in a crate this one does not use: the
    /// position of bone [`TYPED_BONE`].
    struct Skeleton([u32; 4]);
    const TYPED_BONE: u32 = 3;

    impl ssx3_ee_rt::GuestObject for Skeleton {
        fn load(bus: &mut ssx3_ee_rt::Bus, addr: u32) -> Self {
            Skeleton([0, 4, 8, 12].map(|at| bus.read32(addr + 32 * TYPED_BONE + at)))
        }
        fn store(&self, bus: &mut ssx3_ee_rt::Bus, addr: u32) {
            for (at, word) in [0, 4, 8, 12].into_iter().zip(self.0) {
                bus.write32(addr + 32 * TYPED_BONE + at, word);
            }
        }
    }

    #[test]
    fn hips_come_from_the_typed_skeleton() {
        let mut c = fresh();
        skeleton(&mut c, TYPED_BONE);
        let moved = [40f32, 50.0, -60.0, 1.0].map(f32::to_bits);
        c.object::<Skeleton>(BONES).0 = moved;
        let hip = hips(&mut c, Addr(RIDER));
        assert_eq!([hip.x.0, hip.y.0, hip.z.0, hip.w.0], moved);
    }

    #[test]
    fn check_distance_inclusive_limits_and_snap() {
        boundary(
            CHECK_DISTANCE,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_check_distance,
            8,
            |_| 0,
            |c, shape| {
                skeleton(c, shape + 1);
                c.note_block(BONES, 32 * (shape + 2));
                let x =
                    [0f32, 19.999, 20.0, 20.001, 249.999, 250.0, 250.001, 400.0][shape as usize];
                c.bus.write32(GAME_GP - 0x6778, 250f32.to_bits());
                put_vec(c, ALGO + LOOK, [x, 0., 0., 1.].map(f32::to_bits));
                put_vec(c, ALGO + EYE, [0, 0, 0, ONE.0]);
                put_vec(
                    c,
                    RIDER + FORWARD,
                    [0.5f32, -0.25, 0.75, -1.0].map(f32::to_bits),
                );
                if shape == 7 {
                    let alias = ALGO + LOOK - 32 * (shape + 1);
                    c.note_block(alias, 32 * (shape + 2));
                    c.bus.write32(POSE + 0x2c, alias);
                }
            },
        );
    }

    #[test]
    fn init_heading_and_zero_length() {
        boundary(
            0x166550,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_init_from_rider,
            5,
            |_| 0,
            |c, shape| {
                let forward = match shape {
                    0 => [0f32; 4],
                    1 => [1., 0., 0., 0.],
                    2 => [0., 0., 1., 0.],
                    3 => [0.75, -1.5, 0.25, 0.125],
                    _ => [0.5, 0.5, 0.5, -0.5],
                };
                put_vec(c, RIDER + FORWARD, forward.map(f32::to_bits));
                c.f[12] = (-2.5f32).to_bits();
                c.f[13] = [0f32, -0.5, -2.5, 2.0, 0.25][shape as usize].to_bits();
            },
        );
    }

    #[test]
    fn pitch_axis_and_asin() {
        boundary(
            0x15d880,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_get_pitch,
            4,
            |_| 1,
            |c, shape| {
                let orientation = match shape {
                    0 => [0f32, 0., 0., 1.],
                    1 => [0.5, 0.5, 0.5, 0.5],
                    2 => [0.25, -0.75, 0.625, -0.5],
                    _ => [-1.75, 0.0625, -0.5, 0.25],
                };
                put_vec(c, ALGO + 0x30, orientation.map(f32::to_bits));
            },
        );
    }

    #[test]
    fn reset_embedded_algorithm() {
        boundary(
            0x15e030,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_reset_default_chase,
            1,
            |_| 1,
            |_, _| {},
        );
    }

    #[test]
    fn angles_vertical_epsilon_and_both_half_circles() {
        boundary(
            0x166640,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_compute_angles,
            13,
            |shape| if shape < 3 { 1 } else { 2 },
            |c, shape| {
                let [x, y] = [
                    [0f32, 0.],
                    [0., 0.25],
                    [0., -0.25],
                    [0., 0.5],
                    [0., -0.75],
                    [1., 0.],
                    [-1., 0.],
                    [3., 4.],
                    [-3., 4.],
                    [3., -4.],
                    [-3., -4.],
                    // Saturation of the squared length puts the quotient
                    // below -1 in both halves of the circle.
                    [-1e25, 1.],
                    [-1e25, -1.],
                ][shape as usize];
                put_vec(c, ALGO + LOOK, [x, y, 2.5, 1.].map(f32::to_bits));
                put_vec(c, ALGO + EYE, [0, 0, 0, ONE.0]);
                put_vec(c, 0x4ff140, [ONE.0, 0, 0, 0]);
                put_vec(c, 0x4ff150, [0, ONE.0, 0, 0]);
                for (off, k) in [
                    (0x68b4, 0.5f32),
                    (0x68b0, 1.5625),
                    (0x68ac, 0.75),
                    (0x68a8, 1.53125),
                    (0x68a4, 6.25),
                ] {
                    c.bus.write32(GAME_GP - off, k.to_bits());
                }
            },
        );
    }

    #[test]
    fn shake_thresholds_and_request_reloads() {
        boundary(
            0x15e460,
            ssx3_game_base::difftest::fakes::deleted_body,
            a_update_shake,
            10,
            |shape| match shape {
                0 | 2 => 2,
                1 => 3,
                3 | 6 | 9 => 4,
                _ => 5,
            },
            |c, shape| {
                // The target's boost and velocity getters, and the rider interface's velocity
                // getter behind the latter (`0x459c18 + 0x10`), as the game has them.
                target_slot(c, 0x88, 0x15f700);
                target_slot(c, 0x18, 0x15f5b0);
                c.bus.write16(0x459c18 + 0x10, -0x6c0i16 as u16);
                c.bus.write32(0x459c18 + 0x14, 0x140910);
                c.bus.write32(ALGO + 0xa8, STATE);
                c.bus.write32(STATE + 0x20, TARGET);
                c.bus.write32(GAME_GP - 0x6a0, 2 + u32::from(shape == 0));
                for (off, k) in [
                    (0x6c80, 0.125f32),
                    (0x6c7c, 2.0),
                    (0x6c78, 0.75),
                    (0x6c74, 0.5),
                ] {
                    c.bus.write32(GAME_GP - off, k.to_bits());
                }
                let boost =
                    [1f32, 0.125, 0., 0.25, 0.5, 0.625, 0.75, 0.875, 1., 1.25][shape as usize];
                c.bus.write32(BOOST, boost.to_bits());
                let speed = [20f32, 30., 45., 60., 70.][shape as usize % 5];
                put_vec(c, VELOCITY + 16, [speed.to_bits(), 0, 0, 0]);
                c.bus.write128(VELOCITY, u128::MAX);
                c.bus.write32(ALGO + PRESET, 0);
                c.bus.write32(
                    ALGO + REQUEST,
                    if shape == 1 {
                        0x1_0000
                    } else {
                        u32::from(shape != 0)
                    },
                );
                c.bus.write32(
                    ALGO + LAST_REQUEST,
                    if shape == 2 {
                        0x1_0000
                    } else {
                        u32::from(matches!(shape, 3 | 6 | 9))
                    },
                );
                for i in 0..4 {
                    c.bus
                        .write32(PRESETS.0 + 16 * i, (1.25 + i as f32).to_bits());
                    c.bus
                        .write32(PRESETS.0 + 16 * i + 4, (6.5 + i as f32).to_bits());
                    c.bus.write32(FLAGS.0 + 4 * i, 0xfabc_0001 + i);
                }
            },
        );
    }
}
