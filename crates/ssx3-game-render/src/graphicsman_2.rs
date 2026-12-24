//! `graphicsman_2` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-graphicsman-2`): the particle emitter descriptor bounds.
//!
//! `Emitter_ComputeDescBounds` (0x36d500, `tParticleEmitter_calcBoundBox`): builds the spawn
//! box from `X0 + Xr0*r1 + Xr1*r2 (+ Xi*NumParticles)`, the velocity box from
//! `V0 + Vr0*r1 + Vr1*r2 + Vr2*r3`, then adds each drag-trajectory corner
//! `start + Force*t + delta*drag` at `life = max(Life0 + LifeR, Life0 + 2*LifeR)` and at the
//! six positive per-axis turning times `(Force / (v - Force) - B) * 1/(2*A)`, clamping the
//! drag time to the drag maximum.
//!
//! The descriptor stays at the real `tParticleEmitter` layout (`+0x00`..`+0xe0`) and the bounds
//! stay at `bb` (`min` at `+0`, `max` at `+0x10`); only the bounding box x/y/z lanes are ever
//! updated after the initial quad stores. The `gp`-relative drag constants are read from guest
//! memory at the exact addresses the old body loads (the unrolled copies at `gp-0x2868`..
//! `gp-0x2814`); the fixtures seed them with independent values so every read stays checked.
//!
//! Floats: scalar FPU operations (`add_s`/`sub_s`/`mul_s`/`div_s`/`min_s` and the total-order
//! comparisons) run on [`FpuF32`] in the old operation order; the VU0 vector adds, subs and
//! scalar multiplications run lane by lane on [`VuF32`] / [`Vec4`] in the old `vadd`/`vsub`/
//! `vmul` order. The final VF3/VF4/VF5 values of the last `vadd` block are published through
//! `ps2f::vu0_scratch`, as the original leaves them.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved registers, the
//! FPU register leftovers and argument-register temporaries (`mfc1`/`qmtc2` scratch GPRs).
//! Kernel services: none.

use crate::abi::{arg, ret};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
use ssx3_ee_rt::funcs::GuestFn;

// --- Guest constants and field offsets. --------------------------------------------------------

/// `tParticleEmitter` layout (`include/render/particle.h`).
const EMITTER_NUM_PARTICLES: u32 = 0x00;
const EMITTER_LIFE_R: u32 = 0x14;
const EMITTER_LIFE_0: u32 = 0x1c;
const EMITTER_FORCE: u32 = 0x60;
const EMITTER_V0: u32 = 0x70;
const EMITTER_VR0: u32 = 0x80;
const EMITTER_VR1: u32 = 0x90;
const EMITTER_VR2: u32 = 0xa0;
const EMITTER_X0: u32 = 0xb0;
const EMITTER_XR0: u32 = 0xc0;
const EMITTER_XR1: u32 = 0xd0;
const EMITTER_XI: u32 = 0xe0;

/// `tBoundBox` layout: min at `+0`, max at `+0x10`; each is a `t4Vector` (x, y, z, w).
const BOX_MIN: u32 = 0x00;
const BOX_MAX: u32 = 0x10;

/// GP-relative drag constants read by the unrolled trajectories (`gp - offset`).
const GP_LIFE_TMAX: u32 = 0x2868;
const GP_LIFE_A: u32 = 0x2864;
const GP_LIFE_B: u32 = 0x2860;
const GP_TURN_B: u32 = 0x285c;
const GP_TURN_SCALE: u32 = 0x2858;
const GP_TX0_TMAX: u32 = 0x2854;
const GP_TX0_A: u32 = 0x2850;
const GP_TX1_TMAX: u32 = 0x284c;
const GP_TX1_A: u32 = 0x2848;
const GP_TX1_B: u32 = 0x2844;
const GP_TY0_TMAX: u32 = 0x2840;
const GP_TY0_A: u32 = 0x283c;
const GP_TY0_B: u32 = 0x2838;
const GP_TY1_TMAX: u32 = 0x2834;
const GP_TY1_A: u32 = 0x2830;
const GP_TY1_B: u32 = 0x282c;
const GP_TZ0_TMAX: u32 = 0x2828;
const GP_TZ0_A: u32 = 0x2824;
const GP_TZ0_B: u32 = 0x2820;
const GP_TZ1_TMAX: u32 = 0x281c;
const GP_TZ1_A: u32 = 0x2818;
const GP_TZ1_B: u32 = 0x2814;

/// VF register numbers used as scratch by the old VU0 macro ops (VF3/VF4 operands, VF5 result).
const VF_OP_A: usize = 3;
const VF_OP_B: usize = 4;
const VF_RESULT: usize = 5;

type VuLast = [Vec4; 3];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd_fpu(c: &mut Cpu, at: u32) -> FpuF32 {
    FpuF32(c.bus.read32(at))
}

fn wr_fpu(c: &mut Cpu, at: u32, v: FpuF32) {
    c.bus.write32(at, v.0);
}

fn rd_vec(c: &mut Cpu, at: u32) -> Vec4 {
    Vec4::from_bits(c.bus.read128(at))
}

fn wr_vec(c: &mut Cpu, at: u32, v: Vec4) {
    c.bus.write128(at, v.to_bits());
}

fn vadd(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
        w: a.w + b.w,
    }
}

fn vsub(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
        w: a.w - b.w,
    }
}

/// `vmul.xyzw vf5, v, scalar.x` (`qmtc2` moved the FPU scalar into a vector register).
fn vscale(v: Vec4, s: FpuF32) -> Vec4 {
    let s = VuF32(s.0);
    Vec4 {
        x: v.x * s,
        y: v.y * s,
        z: v.z * s,
        w: v.w * s,
    }
}

/// One conditional minimum update (`c.lt.s new, old` then `swc1`).
fn lane_min(c: &mut Cpu, base: u32, off: u32, new: VuF32) {
    let at = base.wrapping_add(off);
    let old = rd_fpu(c, at);
    if FpuF32(new.0).lt(old) {
        wr_fpu(c, at, FpuF32(new.0));
    }
}

/// One conditional maximum update (`c.lt.s old, new` then `swc1`).
fn lane_max(c: &mut Cpu, base: u32, off: u32, new: VuF32) {
    let at = base.wrapping_add(off);
    let old = rd_fpu(c, at);
    if old.lt(FpuF32(new.0)) {
        wr_fpu(c, at, FpuF32(new.0));
    }
}

/// `boxAdd_D500(bb, p)`: widen the guest box's x/y/z lanes; its w lanes stay from `boxInit`.
fn box_add_guest(c: &mut Cpu, bb: u32, p: Vec4) {
    lane_min(c, bb.wrapping_add(BOX_MIN), 0, p.x);
    lane_min(c, bb.wrapping_add(BOX_MIN), 4, p.y);
    lane_min(c, bb.wrapping_add(BOX_MIN), 8, p.z);
    lane_max(c, bb, BOX_MAX, p.x);
    lane_max(c, bb, BOX_MAX + 4, p.y);
    lane_max(c, bb, BOX_MAX + 8, p.z);
}

/// `boxAdd_D500` on the Rust-owned velocity box (the old body kept it on its stack).
fn box_add_local(min: &mut Vec4, max: &mut Vec4, p: Vec4) {
    if FpuF32(p.x.0).lt(FpuF32(min.x.0)) {
        min.x = p.x;
    }
    if FpuF32(p.y.0).lt(FpuF32(min.y.0)) {
        min.y = p.y;
    }
    if FpuF32(p.z.0).lt(FpuF32(min.z.0)) {
        min.z = p.z;
    }
    if FpuF32(max.x.0).lt(FpuF32(p.x.0)) {
        max.x = p.x;
    }
    if FpuF32(max.y.0).lt(FpuF32(p.y.0)) {
        max.y = p.y;
    }
    if FpuF32(max.z.0).lt(FpuF32(p.z.0)) {
        max.z = p.z;
    }
}

/// Publish the final `vadd` operands/result (`VF3`, `VF4`, `VF5`) of the last box-update block.
fn set_last(last: &mut VuLast, a: Vec4, b: Vec4) -> Vec4 {
    let p = vadd(a, b);
    *last = [a, b, p];
    p
}

fn add_guest_point(c: &mut Cpu, bb: u32, a: Vec4, b: Vec4, last: &mut VuLast) {
    let p = set_last(last, a, b);
    box_add_guest(c, bb, p);
}

fn add_local_point(min: &mut Vec4, max: &mut Vec4, a: Vec4, b: Vec4, last: &mut VuLast) {
    let p = set_last(last, a, b);
    box_add_local(min, max, p);
}

/// One `ADD_TRAJECTORY_D500` corner: `(base + Force*t) + delta*drag`.
fn add_corner(
    c: &mut Cpu,
    bb: u32,
    base: Vec4,
    force: Vec4,
    t: FpuF32,
    delta: Vec4,
    drag: FpuF32,
    last: &mut VuLast,
) {
    let ft = vscale(force, t);
    let a = vadd(base, ft);
    let b = vscale(delta, drag);
    add_guest_point(c, bb, a, b, last);
}

/// `ADD_TRAJECTORY_D500`: the four corners over `start.Min`/`start.Max` and `deltaMax`/`deltaMin`.
fn add_trajectory(
    c: &mut Cpu,
    bb: u32,
    start_min: Vec4,
    start_max: Vec4,
    force: Vec4,
    delta_max: Vec4,
    delta_min: Vec4,
    t: FpuF32,
    drag: FpuF32,
    last: &mut VuLast,
) {
    add_corner(c, bb, start_min, force, t, delta_max, drag, last);
    add_corner(c, bb, start_min, force, t, delta_min, drag, last);
    add_corner(c, bb, start_max, force, t, delta_max, drag, last);
    add_corner(c, bb, start_max, force, t, delta_min, drag, last);
}

/// Clamp one turning time to its drag maximum and evaluate `drag = td * (td*A + B)`.
fn turn_drag(
    c: &mut Cpu,
    gp: u32,
    turn: FpuF32,
    tmax_off: u32,
    a_off: u32,
    b_off: Option<u32>,
    b_inherited: FpuF32,
) -> (FpuF32, FpuF32) {
    let tmax = rd_fpu(c, gp.wrapping_sub(tmax_off));
    let drag_a = rd_fpu(c, gp.wrapping_sub(a_off));
    let drag_b = match b_off {
        Some(off) => rd_fpu(c, gp.wrapping_sub(off)),
        None => b_inherited,
    };
    let td = turn.min(tmax);
    let drag = td * (td * drag_a + drag_b);
    (td, drag)
}

// --- Emitter_ComputeDescBounds (0x36d500). -----------------------------------------------------

/// `void tParticleEmitter::calcBoundBox(tBoundBox* bb)` (0x36d500): compute the emitter's
/// world-space spawn, velocity and drag-trajectory bounding box into `bb`.
pub fn emitter_compute_desc_bounds(c: &mut Cpu, desc: u32, bb: u32) {
    // Life0 + LifeR against Life0 + 2*LifeR, with the tie taking the second.
    let life_r = rd_fpu(c, desc.wrapping_add(EMITTER_LIFE_R));
    let life_0 = rd_fpu(c, desc.wrapping_add(EMITTER_LIFE_0));
    let twice_life_r = life_r + life_r;
    let life_a = life_0 + life_r;
    let life_b = life_0 + twice_life_r;
    let life = if life_b.lt(life_a) { life_a } else { life_b };

    let force = rd_vec(c, desc.wrapping_add(EMITTER_FORCE));
    let v0 = rd_vec(c, desc.wrapping_add(EMITTER_V0));
    let vr0 = rd_vec(c, desc.wrapping_add(EMITTER_VR0));
    let vr1 = rd_vec(c, desc.wrapping_add(EMITTER_VR1));
    let vr2 = rd_vec(c, desc.wrapping_add(EMITTER_VR2));
    let x0 = rd_vec(c, desc.wrapping_add(EMITTER_X0));
    let xr0 = rd_vec(c, desc.wrapping_add(EMITTER_XR0));
    let xr1 = rd_vec(c, desc.wrapping_add(EMITTER_XR1));
    let xi = rd_vec(c, desc.wrapping_add(EMITTER_XI));

    let two = FpuF32(0x4000_0000);
    let mut last: VuLast = [Vec4::default(); 3];

    // Spawn box: boxInit(X0 + Xr0 + Xr1), then the remaining seven corners.
    let spawn0 = vadd(vadd(x0, xr0), xr1);
    wr_vec(c, bb.wrapping_add(BOX_MAX), spawn0);
    wr_vec(c, bb.wrapping_add(BOX_MIN), spawn0);

    let a = vadd(x0, vscale(xr0, two));
    add_guest_point(c, bb, a, xr1, &mut last);

    let a = vadd(x0, xr0);
    let b = vscale(xr1, two);
    add_guest_point(c, bb, a, b, &mut last);

    let a = vadd(x0, vscale(xr0, two));
    let b = vscale(xr1, two);
    add_guest_point(c, bb, a, b, &mut last);

    let count = FpuF32::from_i32(c.bus.read32(desc.wrapping_add(EMITTER_NUM_PARTICLES)) as i32);

    let base = vadd(vadd(x0, vscale(xr0, two)), xr1);
    let b = vscale(xi, count);
    add_guest_point(c, bb, base, b, &mut last);

    let base = vadd(vadd(x0, xr0), vscale(xr1, two));
    let b = vscale(xi, count);
    add_guest_point(c, bb, base, b, &mut last);

    let base = vadd(vadd(x0, vscale(xr0, two)), vscale(xr1, two));
    let b = vscale(xi, count);
    add_guest_point(c, bb, base, b, &mut last);

    // The spawn box is the trajectory start box (`start` on the old stack).
    let start_min = rd_vec(c, bb.wrapping_add(BOX_MIN));
    let start_max = rd_vec(c, bb.wrapping_add(BOX_MAX));

    // Velocity box: V0 + Vr0*r1 + Vr1*r2 + Vr2*r3, eight corners in the old order.
    let vel0 = vadd(vadd(vadd(v0, vr0), vr1), vr2);
    let mut vel_min = vel0;
    let mut vel_max = vel0;

    let a = vadd(vadd(v0, vscale(vr0, two)), vr1);
    add_local_point(&mut vel_min, &mut vel_max, a, vr2, &mut last);

    let a = vadd(vadd(v0, vr0), vscale(vr1, two));
    add_local_point(&mut vel_min, &mut vel_max, a, vr2, &mut last);

    let a = vadd(vadd(v0, vr0), vr1);
    let b = vscale(vr2, two);
    add_local_point(&mut vel_min, &mut vel_max, a, b, &mut last);

    let a = vadd(vadd(v0, vscale(vr0, two)), vscale(vr1, two));
    add_local_point(&mut vel_min, &mut vel_max, a, vr2, &mut last);

    let a = vadd(vadd(v0, vscale(vr0, two)), vr1);
    let b = vscale(vr2, two);
    add_local_point(&mut vel_min, &mut vel_max, a, b, &mut last);

    let a = vadd(vadd(v0, vr0), vscale(vr1, two));
    let b = vscale(vr2, two);
    add_local_point(&mut vel_min, &mut vel_max, a, b, &mut last);

    let a = vadd(vadd(v0, vscale(vr0, two)), vscale(vr1, two));
    let b = vscale(vr2, two);
    add_local_point(&mut vel_min, &mut vel_max, a, b, &mut last);

    // Trajectory extents from the velocity box.
    let delta_max = vsub(force, vel_max);
    let delta_min = vsub(force, vel_min);

    // Life trajectory at max(life) with the drag time clamped to its maximum.
    let gp = c.g[GP][0] as u32;
    let life_tmax = rd_fpu(c, gp.wrapping_sub(GP_LIFE_TMAX));
    let life_drag_a = rd_fpu(c, gp.wrapping_sub(GP_LIFE_A));
    let life_drag_b = rd_fpu(c, gp.wrapping_sub(GP_LIFE_B));
    let life_td = life.min(life_tmax);
    let life_drag = life_td * (life_td * life_drag_a + life_drag_b);
    add_trajectory(
        c, bb, start_min, start_max, force, delta_max, delta_min, life, life_drag, &mut last,
    );

    // The six per-axis turning times: (Force / (v - Force) - B) * 1/(2*A).
    let fx = FpuF32(force.x.0);
    let fy = FpuF32(force.y.0);
    let fz = FpuF32(force.z.0);
    let vmin_x = FpuF32(vel_min.x.0);
    let vmin_y = FpuF32(vel_min.y.0);
    let vmin_z = FpuF32(vel_min.z.0);
    let vmax_x = FpuF32(vel_max.x.0);
    let vmax_y = FpuF32(vel_max.y.0);
    let vmax_z = FpuF32(vel_max.z.0);
    let turn_b = rd_fpu(c, gp.wrapping_sub(GP_TURN_B));
    let turn_scale = rd_fpu(c, gp.wrapping_sub(GP_TURN_SCALE));
    let tx0 = (fx.div(vmin_x - fx) - turn_b) * turn_scale;
    let tx1 = (fx.div(vmax_x - fx) - turn_b) * turn_scale;
    let ty0 = (fy.div(vmin_y - fy) - turn_b) * turn_scale;
    let ty1 = (fy.div(vmax_y - fy) - turn_b) * turn_scale;
    let tz0 = (fz.div(vmin_z - fz) - turn_b) * turn_scale;
    let tz1 = (fz.div(vmax_z - fz) - turn_b) * turn_scale;

    if FpuF32::ZERO.lt(tx0) {
        let (td, drag) = turn_drag(c, gp, tx0, GP_TX0_TMAX, GP_TX0_A, None, turn_b);
        add_trajectory(
            c, bb, start_min, start_max, force, delta_max, delta_min, td, drag, &mut last,
        );
    }
    if FpuF32::ZERO.lt(tx1) {
        let (td, drag) = turn_drag(
            c,
            gp,
            tx1,
            GP_TX1_TMAX,
            GP_TX1_A,
            Some(GP_TX1_B),
            FpuF32::ZERO,
        );
        add_trajectory(
            c, bb, start_min, start_max, force, delta_max, delta_min, td, drag, &mut last,
        );
    }
    if FpuF32::ZERO.lt(ty0) {
        let (td, drag) = turn_drag(
            c,
            gp,
            ty0,
            GP_TY0_TMAX,
            GP_TY0_A,
            Some(GP_TY0_B),
            FpuF32::ZERO,
        );
        add_trajectory(
            c, bb, start_min, start_max, force, delta_max, delta_min, td, drag, &mut last,
        );
    }
    if FpuF32::ZERO.lt(ty1) {
        let (td, drag) = turn_drag(
            c,
            gp,
            ty1,
            GP_TY1_TMAX,
            GP_TY1_A,
            Some(GP_TY1_B),
            FpuF32::ZERO,
        );
        add_trajectory(
            c, bb, start_min, start_max, force, delta_max, delta_min, td, drag, &mut last,
        );
    }
    if FpuF32::ZERO.lt(tz0) {
        let (td, drag) = turn_drag(
            c,
            gp,
            tz0,
            GP_TZ0_TMAX,
            GP_TZ0_A,
            Some(GP_TZ0_B),
            FpuF32::ZERO,
        );
        add_trajectory(
            c, bb, start_min, start_max, force, delta_max, delta_min, td, drag, &mut last,
        );
    }
    if FpuF32::ZERO.lt(tz1) {
        let (td, drag) = turn_drag(
            c,
            gp,
            tz1,
            GP_TZ1_TMAX,
            GP_TZ1_A,
            Some(GP_TZ1_B),
            FpuF32::ZERO,
        );
        add_trajectory(
            c, bb, start_min, start_max, force, delta_max, delta_min, td, drag, &mut last,
        );
    }

    // The old body's last VU block left its final VADD operands and result in VF3/VF4/VF5.
    vu0_scratch::set_vf(c, VF_OP_A, 0b1111, last[0]);
    vu0_scratch::set_vf(c, VF_OP_B, 0b1111, last[1]);
    vu0_scratch::set_vf(c, VF_RESULT, 0b1111, last[2]);
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_emitter_compute_desc_bounds(c: &mut Cpu) {
    emitter_compute_desc_bounds(c, arg(c, 0), arg(c, 1));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0036_d500,
    a_emitter_compute_desc_bounds,
    "Emitter_ComputeDescBounds",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, machine};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `graphicsman_2`).
    const GATE: u32 = DATA + 0x37b0;
    const MAGIC: u32 = 0x5e25_000c;

    const ENTRY: u32 = 0x0036_d500;

    /// Private fixture range: `DATA + 0x9c_0000 .. DATA + 0xa0_0000`.
    const F: u32 = DATA + 0x9c_0000;
    const DESC: u32 = F + 0x0000;
    const BOX: u32 = F + 0x0200;
    const VUOUT: u32 = F + 0x0400;
    const RESULT: u32 = F + 0x0800;

    /// Seeds `0..200` drive random edge floats everywhere; the remaining `120` seeds are
    /// controlled branch classes.
    const RANDOM_SEEDS: u32 = 200;
    const SEEDS: u32 = 320;

    const GP_ALL: [u32; 22] = [
        GP_LIFE_TMAX,
        GP_LIFE_A,
        GP_LIFE_B,
        GP_TURN_B,
        GP_TURN_SCALE,
        GP_TX0_TMAX,
        GP_TX0_A,
        GP_TX1_TMAX,
        GP_TX1_A,
        GP_TX1_B,
        GP_TY0_TMAX,
        GP_TY0_A,
        GP_TY0_B,
        GP_TY1_TMAX,
        GP_TY1_A,
        GP_TY1_B,
        GP_TZ0_TMAX,
        GP_TZ0_A,
        GP_TZ0_B,
        GP_TZ1_TMAX,
        GP_TZ1_A,
        GP_TZ1_B,
    ];

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = sx(GAME_GP);
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        // Zero the old 0xb0-byte frame below sp so no stale word can be read.
        for off in (0..0xb0u32).step_by(4) {
            c.bus.write32(SP.wrapping_sub(0xb0).wrapping_add(off), 0);
        }
        r
    }

    fn put_edge_quad(c: &mut Cpu, r: &mut Rng, at: u32) {
        for lane in 0..4u32 {
            c.bus.write32(at + 4 * lane, r.edge_f32());
        }
    }

    fn put_f32_quad(c: &mut Cpu, at: u32, v: [f32; 4]) {
        for (lane, x) in v.into_iter().enumerate() {
            c.bus.write32(at + 4 * lane as u32, x.to_bits());
        }
    }

    fn store_vu(c: &mut Cpu) {
        for reg in 1..32usize {
            let v = c.bus.plat.vf(reg);
            for lane in 0..4u32 {
                c.bus
                    .write32(VUOUT + 0x10 * reg as u32 + 4 * lane, v[lane as usize]);
            }
        }
        let acc = c.bus.plat.acc();
        for lane in 0..4u32 {
            c.bus.write32(VUOUT + 0x200 + 4 * lane, acc[lane as usize]);
        }
        let ctrl_vif = c.bus.plat.read_ctrl(21);
        let ctrl_q = c.bus.plat.read_ctrl(22);
        c.bus.write32(VUOUT + 0x210, ctrl_vif);
        c.bus.write32(VUOUT + 0x214, ctrl_q);
    }

    /// Publish the final pc/sp/ra in fixture RAM so the boundary diff checks the return.
    fn finish(c: &mut Cpu, ra: u64) {
        let pc = c.pc;
        c.bus.write64(RESULT, pc as u64);
        c.bus.write64(RESULT + 8, c.g[ssx3_ee_rt::cpu::reg::SP][0]);
        c.bus.write64(RESULT + 0x10, c.g[RA][0]);
        c.bus.write64(RESULT + 0x18, ra);
    }

    fn old_entry(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s12::f_0036d500__generated(c);
        store_vu(c);
        finish(c, ra);
    }

    fn new_entry(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_emitter_compute_desc_bounds(c);
        store_vu(c);
        finish(c, ra);
    }

    /// Branches reached over the 320 seeds:
    /// - life `max(Life0 + LifeR, Life0 + 2*LifeR)`: both arms (controlled LifeR ±1 and random
    ///   edge inputs);
    /// - all six positive turning-time guards (`tx0`, `tx1`, `ty0`, `ty1`, `tz0`, `tz1`):
    ///   taken and skipped, with all eight controlled x/y/z sign patterns; positive turning
    ///   times hit both the clamped (> 2.7) and unclamped branches of `min_s`;
    /// - every boxAdd conditional lane store (spawn, velocity, life and every turning-time
    ///   trajectory) takes both store and skip outcomes across the random edge seeds; the
    ///   boxInit writes both min and max quads and the w lanes remain from boxInit;
    /// - final VF3/VF4/VF5 leftovers (and untouched ACC/Q/other VFs) are compared through
    ///   VUOUT.
    /// No branch is unreachable; randomized seeds also exercise mixed min/max turning-time
    /// signs per axis.
    #[test]
    fn emitter_compute_desc_bounds_boundary() {
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            SEEDS,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, BOX, 8);

                if seed < RANDOM_SEEDS {
                    c.bus.write32(DESC + EMITTER_NUM_PARTICLES, r.next_u32());
                    c.bus.write32(DESC + EMITTER_LIFE_R, r.edge_f32());
                    c.bus.write32(DESC + EMITTER_LIFE_0, r.edge_f32());
                    for off in [
                        EMITTER_FORCE,
                        EMITTER_V0,
                        EMITTER_VR0,
                        EMITTER_VR1,
                        EMITTER_VR2,
                        EMITTER_X0,
                        EMITTER_XR0,
                        EMITTER_XR1,
                        EMITTER_XI,
                    ] {
                        put_edge_quad(c, &mut r, DESC + off);
                    }
                    for off in GP_ALL {
                        c.bus.write32(GAME_GP.wrapping_sub(off), r.edge_f32());
                    }
                } else {
                    let ctrl = seed - RANDOM_SEEDS;
                    let pattern = (ctrl / 15) % 8;
                    let variant = ctrl % 15;
                    let pick = |positive: bool, clamp: bool| -> f32 {
                        if !positive {
                            0.0
                        } else if clamp {
                            1.25
                        } else {
                            2.0
                        }
                    };
                    let vx = pick(pattern & 1 != 0, variant & 2 != 0);
                    let vy = pick(pattern & 2 != 0, variant & 4 != 0);
                    let vz = pick(pattern & 4 != 0, variant & 8 != 0);
                    let life_r = if variant & 1 != 0 { 1.0f32 } else { -1.0f32 };

                    c.bus.write32(DESC + EMITTER_NUM_PARTICLES, 3);
                    c.bus.write32(DESC + EMITTER_LIFE_R, life_r.to_bits());
                    c.bus.write32(DESC + EMITTER_LIFE_0, 1.0f32.to_bits());
                    put_f32_quad(c, DESC + EMITTER_FORCE, [1.0, 1.0, 1.0, 0.0]);
                    put_f32_quad(c, DESC + EMITTER_V0, [vx, vy, vz, 0.0]);
                    put_f32_quad(c, DESC + EMITTER_VR0, [0.0, 0.0, 0.0, 0.0]);
                    put_f32_quad(c, DESC + EMITTER_VR1, [0.0, 0.0, 0.0, 0.0]);
                    put_f32_quad(c, DESC + EMITTER_VR2, [0.0, 0.0, 0.0, 0.0]);
                    put_f32_quad(c, DESC + EMITTER_X0, [0.0, 0.0, 0.0, 0.0]);
                    put_f32_quad(c, DESC + EMITTER_XR0, [1.0, 2.0, 3.0, 0.5]);
                    put_f32_quad(c, DESC + EMITTER_XR1, [4.0, 5.0, 6.0, -0.25]);
                    put_f32_quad(c, DESC + EMITTER_XI, [0.5, -0.25, 0.125, 1.0]);

                    for (off, val) in [
                        (GP_LIFE_TMAX, 2.7f32),
                        (GP_LIFE_A, 0.113),
                        (GP_LIFE_B, -0.73),
                        (GP_TURN_B, 0.0),
                        (GP_TURN_SCALE, 1.0),
                        (GP_TX0_TMAX, 2.7),
                        (GP_TX0_A, 0.113),
                        (GP_TX1_TMAX, 2.7),
                        (GP_TX1_A, 0.113),
                        (GP_TX1_B, -0.73),
                        (GP_TY0_TMAX, 2.7),
                        (GP_TY0_A, 0.113),
                        (GP_TY0_B, -0.73),
                        (GP_TY1_TMAX, 2.7),
                        (GP_TY1_A, 0.113),
                        (GP_TY1_B, -0.73),
                        (GP_TZ0_TMAX, 2.7),
                        (GP_TZ0_A, 0.113),
                        (GP_TZ0_B, -0.73),
                        (GP_TZ1_TMAX, 2.7),
                        (GP_TZ1_A, 0.113),
                        (GP_TZ1_B, -0.73),
                    ] {
                        c.bus.write32(GAME_GP.wrapping_sub(off), val.to_bits());
                    }
                }

                c.g[A0][0] = high_bits(&mut r, seed) | DESC as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2 + 1) | BOX as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
