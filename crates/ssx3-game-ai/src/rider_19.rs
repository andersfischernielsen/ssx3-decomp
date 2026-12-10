//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-19`): `Rider_ProbeGround`
//! (`cRider::probeGround`).
//!
//! The rider and the ground state it fills (poly id, normal, contact point, surface type, the
//! forward/side frame, the audio levels) stay in guest RAM at their layout, through the named
//! offsets below. The ray and the hit record (both filled by register-level callees) live in one
//! scratch frame of the old frame's size (`0x210`, at the same place below `sp`); every other
//! temporary of the old body (it round-tripped each vector through its stack frame) is a Rust
//! value.
//!
//! Floats: the VU0 macro code (the scaled and summed ray vectors, the four-lane dot product,
//! `sqrt`/`rsqrt` into Q, the cross product) goes through [`VuF32`] lane by lane in the old
//! instruction order; the FPU code (the ray reach, the braking and speed levels, every compare)
//! goes through [`FpuF32`]. The `.lit4` constants are read through `gp` as the old body does.
//!
//! Tick rate: the braking level (`+0x750`) and the speed level (`+0x75c`) come from the speed
//! gained since the last call and the speed, scaled by constants; neither is a per-tick step of
//! time, so they stay as they were.
//!
//! Not reproduced on purpose: cycle charges, the old frame's saves (`s0`..`s2`, `f20`, `ra`),
//! the stack scratch below the ray and hit record (the vector round trips), VU0 register,
//! accumulator and Q leftovers, FCC and FPR leftovers. `f12` is 0.5 from the ray constructor on
//! (as the old body leaves it) and the length of the hit's ground velocity for the landing
//! spray. Kernel services: none.

use crate::abi::arg;
use crate::call::{gcall, gvcall, Unwound};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `CollSegment* CollSegment_ctor(CollSegment*, const Vec4* from, const Vec4* to, int mask,
/// float radius /*f12*/)`.
const COLL_SEGMENT_CTOR: u32 = 0x0032_e100;
/// `float OverlapList_FindClosestContact(OverlapList*, const CollSegment*, Hit*, int)` (the
/// distance along the ray in `f0`; the hit record is filled in).
const FIND_CLOSEST_CONTACT: u32 = 0x0033_42d0;
/// `void RiderBase_TriggerDynamicSpray(void* obj, const Vec4* point, const Vec4* normal, int
/// surface, float speed /*f12*/)`.
const TRIGGER_DYNAMIC_SPRAY: u32 = 0x0011_1aa0;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The default ground frame (`.data`): the up normal and the ground velocity.
const DEFAULT_NORMAL: u32 = 0x004f_f160;
const DEFAULT_GROUND_VELOCITY: u32 = 0x004f_f120;

/// The rider's physics base (`+0x6c0`, vtable pointer at its `+0`; slot 2 is `GetVelocity`).
const R_BASE: u32 = 0x6c0;
const BASE_SLOT_VELOCITY: u32 = 0x10 / 8;
/// The model (`+0x780`; its `+0x140` is the half width) and the edge slew (`+0x1f0`).
const R_MODEL: u32 = 0x780;
const M_HALF_WIDTH: u32 = 0x140;
const R_EDGE_SLEW: u32 = 0x1f0;
/// The up vector of the rider (`+0x1b0`), the ground normal (`+0x370`, and its previous value
/// at `+0x380`), the ground forward and side vectors (`+0x3a0`, `+0x3b0`), the ground velocity
/// (`+0x3d0`) and the contact point (`+0x460`).
const R_UP: u32 = 0x1b0;
const R_GROUND_NORMAL: u32 = 0x370;
const R_GROUND_NORMAL_PREV: u32 = 0x380;
const R_GROUND_FORWARD: u32 = 0x3a0;
const R_GROUND_SIDE: u32 = 0x3b0;
const R_GROUND_VELOCITY: u32 = 0x3d0;
const R_CONTACT: u32 = 0x460;
/// The overlap list (`+0x860`) and the object the landing spray is told about (`+0x77c`).
const R_OVERLAP_LIST: u32 = 0x860;
const R_SPRAY_OBJ: u32 = 0x77c;
/// The ground poly id (`+0x430`), the hit's two floats (`+0xaac`, `+0xab0`), the hit object's
/// flags halfword (`+0x2d4`), the surface type (`+0x438`) and the height above the ground
/// (`+0x454`).
const R_GROUND_POLY: u32 = 0x430;
const R_HIT_U: u32 = 0xaac;
const R_HIT_V: u32 = 0xab0;
const R_POLY_FLAGS: u32 = 0x2d4;
const R_SURFACE: u32 = 0x438;
const R_HEIGHT: u32 = 0x454;
/// Landing spray enabled (`+0xafc`), grounded (`+0xb00`), the speed of the previous call
/// (`+0xb04`).
const R_SPRAY_ENABLE: u32 = 0xafc;
const R_GROUNDED: u32 = 0xb00;
const R_PREV_SPEED: u32 = 0xb04;
/// The audio levels: braking (`+0x750`), the zero word (`+0x754`), the board level (`+0x758`)
/// and the speed level (`+0x75c`).
const R_AUDIO_BRAKE: u32 = 0x750;
const R_AUDIO_754: u32 = 0x754;
const R_AUDIO_BOARD: u32 = 0x758;
const R_AUDIO_SPEED: u32 = 0x75c;

/// The hit object: its poly id (`+0x150`) and flags halfword (`+0xa`).
const OBJ_POLY: u32 = 0x150;
const OBJ_FLAGS: u32 = 0xa;

/// The scratch frame: the ray's centre (`+0x00`), low end (`+0x10`) and high end (`+0x20`), the
/// hit record (`+0x50`: contact point, normal at `+0x60`, ground velocity at `+0x70`, surface
/// type at `+0x9c`, hit object at `+0xa4`, two floats at `+0xbc` and `+0xc0`) and the ray itself
/// (`+0xd0`). The old body's frame is `0x210` bytes; the ray constructor writes into it.
const FRAME: u32 = 0x210;
const F_CENTER: u32 = 0x00;
const F_LOW: u32 = 0x10;
const F_HIGH: u32 = 0x20;
const F_HIT: u32 = 0x50;
const F_HIT_NORMAL: u32 = 0x60;
const F_HIT_VELOCITY: u32 = 0x70;
const F_HIT_SURFACE: u32 = 0x9c;
const F_HIT_OBJ: u32 = 0xa4;
const F_HIT_U: u32 = 0xbc;
const F_HIT_V: u32 = 0xc0;
const F_RAY: u32 = 0xd0;

/// `.lit4` words (`gp`-relative): the braking scale (0.0036), the speed scale (0.00072) and
/// the board level (0.3).
const LIT_BRAKE_SCALE: u32 = 0x789c;
const LIT_SPEED_SCALE: u32 = 0x7898;
const LIT_BOARD_LEVEL: u32 = 0x7894;

/// 45.0 (the reach per unit of slew), -100.0 and 200.0 (the ray's ends along the normal), the
/// ray's radius (0.5) and mask word, 1.0 and 0.0.
const REACH_PER_SLEW: FpuF32 = FpuF32(0x4234_0000);
const BELOW: VuF32 = VuF32(0xc2c8_0000);
const ABOVE: VuF32 = VuF32(0x4348_0000);
const RAY_RADIUS: u32 = 0x3f00_0000;
const RAY_MASK: u32 = 2;
const ONE: FpuF32 = FpuF32(0x3f80_0000);
const ZERO: FpuF32 = FpuF32(0);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// A quadword copied as it is (`lq` then `sq`).
fn copyq(c: &mut Cpu, from: u32, to: u32) {
    let q = c.bus.read128(from);
    c.bus.write128(to, q);
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`) and `w = 0`: the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The ground frame from the rider's up vector and the ground normal `n`: forward =
/// `(up - n * (up . n))` times `1/sqrt(len2)` (all four lanes, through `rsqrt`) to `+0x3a0`,
/// side = `n x forward` (`w` = 0) to `+0x3b0`.
fn ground_frame(c: &mut Cpu, r: u32, up: V4, n: V4) {
    let d = vdot(up, n);
    let rest = vsub(up, vscale(n, d));
    let inv = VuF32::rsqrt(VuF32::ONE, vdot(rest, rest));
    let forward = vscale(rest, inv);
    wrq(c, r.wrapping_add(R_GROUND_FORWARD), forward);
    let side = vcross(n, forward);
    wrq(c, r.wrapping_add(R_GROUND_SIDE), side);
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads and fills); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- Rider_ProbeGround. ------------------------------------------------------------------------

/// `void Rider_ProbeGround(cRider* self, const Vec4* pos)` (0x1242b0): cast a ray along the
/// ground normal (from 200 above to 100 below `pos`, shifted sideways by the edge slew) through
/// the rider's overlap list. A hit sets the ground poly, normal, contact point, surface type,
/// forward/side frame, the height above ground and the audio braking/speed levels (and fires the
/// landing spray once); a miss resets the ground to the default up frame and silences the board
/// audio. Keeps the speed for the next frame (`+0xb04`).
pub fn rider_probe_ground(c: &mut Cpu, r: u32, pos: u32) -> R<()> {
    framed(c, FRAME, |c, buf| {
        // speed = |GetVelocity()| (vtable slot of the rider's physics base; `a1` is the base).
        let base = r.wrapping_add(R_BASE);
        let vel_at = gvcall(c, base, 0, BASE_SLOT_VELOCITY, &[base])?;
        let vel = rdq(c, vel_at);
        let speed = FpuF32(VuF32::sqrt(vdot(vel, vel)).0);

        // The ray's centre: pos + side * (half width * (slew * 45)); its ends are the centre
        // 100 below and 200 above, along the ground normal.
        let slew = rdf(c, r.wrapping_add(R_EDGE_SLEW));
        let reach = slew * REACH_PER_SLEW;
        let model = rd32(c, r.wrapping_add(R_MODEL));
        let half_width = rdf(c, model.wrapping_add(M_HALF_WIDTH));
        let shift = VuF32((half_width * reach).0);
        c.f[12] = RAY_RADIUS;
        let side = rdq(c, r.wrapping_add(R_GROUND_SIDE));
        let at = rdq(c, pos);
        let centre = vadd(at, vscale(side, shift));
        wrq(c, buf + F_CENTER, centre);
        let normal = rdq(c, r.wrapping_add(R_GROUND_NORMAL));
        let low = vadd(centre, vscale(normal, BELOW));
        wrq(c, buf + F_LOW, low);
        let high = vadd(centre, vscale(normal, ABOVE));
        wrq(c, buf + F_HIGH, high);
        gcall(
            c,
            COLL_SEGMENT_CTOR,
            [buf + F_RAY, buf + F_LOW, buf + F_HIGH, RAY_MASK],
        )?;
        let list = rd32(c, r.wrapping_add(R_OVERLAP_LIST));
        gcall(c, FIND_CLOSEST_CONTACT, [list, buf + F_RAY, buf + F_HIT, 0])?;
        let dist = FpuF32(c.f[0]);
        copyq(
            c,
            r.wrapping_add(R_GROUND_NORMAL),
            r.wrapping_add(R_GROUND_NORMAL_PREV),
        );

        // The hit object (poly id, the two floats, flags halfword), or no poly.
        let mut hit_obj = false;
        if ZERO.lt(dist) {
            let obj = rd32(c, buf + F_HIT_OBJ);
            if obj != 0 {
                hit_obj = true;
                let poly = rd32(c, obj.wrapping_add(OBJ_POLY));
                let u = rd32(c, buf + F_HIT_U);
                let v = rd32(c, buf + F_HIT_V);
                wr32(c, r.wrapping_add(R_GROUND_POLY), poly);
                wr32(c, r.wrapping_add(R_HIT_U), u);
                wr32(c, r.wrapping_add(R_HIT_V), v);
                let flags = c.lhu(obj.wrapping_add(OBJ_FLAGS));
                c.sh(r.wrapping_add(R_POLY_FLAGS), flags);
            }
        }
        if !hit_obj {
            wr32(c, r.wrapping_add(R_GROUND_POLY), u32::MAX);
        }

        if dist.lt(ZERO) {
            // No ground: the default up frame, audio silent.
            wr32(c, r.wrapping_add(R_GROUNDED), 0);
            let up = rdq(c, r.wrapping_add(R_UP));
            copyq(c, DEFAULT_NORMAL, r.wrapping_add(R_GROUND_NORMAL));
            copyq(
                c,
                DEFAULT_GROUND_VELOCITY,
                r.wrapping_add(R_GROUND_VELOCITY),
            );
            let n = rdq(c, r.wrapping_add(R_GROUND_NORMAL));
            ground_frame(c, r, up, n);
            wr32(c, r.wrapping_add(R_PREV_SPEED), speed.0);
            wr32(c, r.wrapping_add(R_AUDIO_SPEED), 0);
            wr32(c, r.wrapping_add(R_SURFACE), 0);
            wr32(c, r.wrapping_add(R_AUDIO_BRAKE), 0);
            wr32(c, r.wrapping_add(R_AUDIO_754), 0);
            wr32(c, r.wrapping_add(R_AUDIO_BOARD), 0);
        } else {
            // Landing: the spray, once (when enabled and not grounded yet).
            if rd32(c, r.wrapping_add(R_SPRAY_ENABLE)) != 0
                && rd32(c, r.wrapping_add(R_GROUNDED)) == 0
            {
                let obj = rd32(c, r.wrapping_add(R_SPRAY_OBJ));
                let vel = rdq(c, buf + F_HIT_VELOCITY);
                let level = VuF32::sqrt(vdot(vel, vel));
                let surface = rd32(c, buf + F_HIT_SURFACE);
                c.f[12] = level.0;
                gcall(
                    c,
                    TRIGGER_DYNAMIC_SPRAY,
                    [obj, buf + F_HIT, buf + F_HIT_NORMAL, surface],
                )?;
            }
            // Grounded; the surface type (-1 -> 0).
            let surface = rd32(c, buf + F_HIT_SURFACE);
            wr32(c, r.wrapping_add(R_GROUNDED), 1);
            wr32(c, r.wrapping_add(R_SURFACE), surface);
            if surface == u32::MAX {
                wr32(c, r.wrapping_add(R_SURFACE), 0);
            }
            // Normal, contact point and ground velocity from the hit; the ground frame.
            copyq(c, buf + F_HIT_NORMAL, r.wrapping_add(R_GROUND_NORMAL));
            copyq(c, buf + F_HIT, r.wrapping_add(R_CONTACT));
            copyq(c, buf + F_HIT_VELOCITY, r.wrapping_add(R_GROUND_VELOCITY));
            let up = rdq(c, r.wrapping_add(R_UP));
            let n = rdq(c, r.wrapping_add(R_GROUND_NORMAL));
            ground_frame(c, r, up, n);
            // Height above ground: (centre - contact) . normal.
            let centre = rdq(c, buf + F_CENTER);
            let contact = rdq(c, buf + F_HIT);
            let diff = vsub(centre, contact);
            let n = rdq(c, r.wrapping_add(R_GROUND_NORMAL));
            let height = vdot(diff, n);
            let prev = rdf(c, r.wrapping_add(R_PREV_SPEED));
            let lost = prev - speed;
            wr32(c, r.wrapping_add(R_AUDIO_BRAKE), 0);
            wr32(c, r.wrapping_add(R_HEIGHT), height.0);
            // Braking: the speed gained since last call * 0.0036, up to 1.
            if lost.lt(ZERO) {
                let scale = lit(c, LIT_BRAKE_SCALE);
                let brake = (-lost) * scale;
                wr32(c, r.wrapping_add(R_AUDIO_BRAKE), brake.0);
                if ONE.lt(brake) {
                    wr32(c, r.wrapping_add(R_AUDIO_BRAKE), ONE.0);
                }
            }
            // Speed level: speed * 0.00072, up to 1.
            let scale = lit(c, LIT_SPEED_SCALE);
            let level = speed * scale;
            wr32(c, r.wrapping_add(R_AUDIO_SPEED), level.0);
            if ONE.lt(level) {
                wr32(c, r.wrapping_add(R_AUDIO_SPEED), ONE.0);
            }
            let board = lit(c, LIT_BOARD_LEVEL);
            wr32(c, r.wrapping_add(R_PREV_SPEED), speed.0);
            wr32(c, r.wrapping_add(R_AUDIO_BOARD), board.0);
            wr32(c, r.wrapping_add(R_AUDIO_754), 0);
        }
        Ok(())
    })
}

fn a_rider_probe_ground(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_probe_ground(c, arg(c, 0), arg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0012_42b0, a_rider_probe_ground, "Rider_ProbeGround")];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, DATA, GAME_GP};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6480;
    const MAGIC: u32 = 0x5e07_0048;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x2_0000;
    const VTABLE: u32 = DATA + 0x2_1000;
    const VELOCITY: u32 = DATA + 0x2_2000;
    const MODEL: u32 = DATA + 0x2_3000;
    const POS: u32 = DATA + 0x2_4000;
    const HIT_OBJ: u32 = DATA + 0x2_5000;
    /// What the fakes answer: the velocity pointer and the ray distance (`f0`).
    const FX_VEL_PTR: u32 = DATA + 0x2_6000;
    const FX_DIST: u32 = DATA + 0x2_6004;
    /// What the fakes record their calls to.
    const REC: u32 = DATA + 0x3_8000;
    const REC_NEXT: u32 = DATA + 0x3_7ff0;
    /// The function the rider's velocity slot points at (faked, to answer the velocity).
    const GET_VELOCITY: u32 = 0x0011_fee8;
    /// The difftest stack constant (the register index is `SP` in the parent module).
    const STACK: u32 = crate::difftest::SP;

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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake records only the registers its callee reads, and `f12` (the value the old body
    // leaves in it is part of what is compared).
    gated_fakes! {
        fake_velocity s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[1, a0, a1, f12]);
            c.bus.read32(FX_VEL_PTR)
        }
        fake_ctor s11 OVERRIDE_0032E100 f_0032e100__generated |c| {
            let (a0, a1, a2, a3, f12) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), c.f[12]);
            rec_words(c, &[2, a0, a1, a2, a3, f12]);
            a0
        }
        fake_closest s11 OVERRIDE_003342D0 f_003342d0__generated |c| {
            let (a0, a1, a2, a3, f12) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), c.f[12]);
            rec_words(c, &[3, a0, a1, a2, a3, f12]);
            // The distance is the callee's float result.
            c.f[0] = c.bus.read32(FX_DIST);
            0
        }
        fake_spray s00 OVERRIDE_00111AA0 f_00111aa0__generated |c| {
            let (a0, a1, a2, a3, f12) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), c.f[12]);
            rec_words(c, &[4, a0, a1, a2, a3, f12]);
            0
        }
    }

    fn old_probe(c: &mut Cpu) {
        ssx3_ee::s00::f_001242b0__generated(c);
    }

    fn new_probe(c: &mut Cpu) {
        a_rider_probe_ground(c);
    }

    fn put_words(c: &mut Cpu, at: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, *w);
        }
    }

    /// `Rider_ProbeGround`. By seed: the ray distance answers a hit (positive), a miss
    /// (negative), exactly 0 (not ahead, not missed) and small values; the hit record's object
    /// is null (no poly) or set (poly id, flags halfword, the two floats); the surface type is
    /// -1, 0 or a small number; the spray flag and the grounded flag take all four combinations
    /// (the landing spray fires, and is skipped both ways); the previous speed is above the
    /// speed (no braking), a little below it (small braking level) and far below it (the braking
    /// level clamps to 1); the speed is low, middle and high (the speed level clamps to 1); the
    /// velocity slot's delta is 0 or 0x10; one seed in nine has the up vector equal to the
    /// ground normal (the forward vector degenerates to zero: `rsqrt` of 0). Random vectors,
    /// slew and half width. Not reachable: none (the callees are faked; a callee unwinding is
    /// covered by the machine's unwind index).
    #[test]
    fn rider_probe_ground_boundary() {
        fakes::boundary_mapped(
            old_probe,
            new_probe,
            600,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0048_0000 ^ 0x12_42b0, 4);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0012_42b0;
                // The `a2`/`a3` the velocity call carries on (the old body never sets them).
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                // Nothing stale on the stack window the old frame reads before it writes.
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                let degenerate = seed % 9 == 0;
                let dist = [3.0f32, -2.0, 0.0, 0.5, -0.25, 40.0][(seed % 6) as usize];
                c.bus.write32(FX_DIST, dist.to_bits());
                // The rider and its velocity slot.
                c.bus.write32(RIDER + R_BASE, VTABLE);
                c.bus
                    .write16(VTABLE + 0x10, if seed / 6 % 2 == 0 { 0 } else { 0x10 });
                c.bus.write32(VTABLE + 0x14, GET_VELOCITY);
                c.bus.write32(FX_VEL_PTR, VELOCITY);
                let speed = [10.0f32, 500.0, 2000.0][(seed / 12 % 3) as usize];
                put_words(c, VELOCITY, &[speed.to_bits(), r.f32(50.0), r.f32(50.0), 0]);
                c.bus.write32(RIDER + R_EDGE_SLEW, r.f32(1.0));
                c.bus.write32(RIDER + R_MODEL, MODEL);
                c.bus.write32(MODEL + M_HALF_WIDTH, r.f32(2.0));
                let up_vec = [0, 0x3f80_0000, 0, 0];
                for off in [R_GROUND_SIDE, R_GROUND_NORMAL, R_UP] {
                    let v = [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0x3f80_0000];
                    put_words(c, RIDER + off, &v);
                }
                if degenerate {
                    put_words(c, RIDER + R_UP, &up_vec);
                    put_words(c, RIDER + R_GROUND_NORMAL, &up_vec);
                }
                let stale = r.next_u32();
                put_words(c, RIDER + R_GROUND_NORMAL_PREV, &[stale; 4]);
                c.bus.write32(RIDER + R_OVERLAP_LIST, r.next_u32());
                c.bus.write32(RIDER + R_SPRAY_OBJ, r.next_u32());
                c.bus
                    .write32(RIDER + R_SPRAY_ENABLE, (seed / 36 % 2) as u32);
                c.bus.write32(RIDER + R_GROUNDED, (seed / 72 % 2) as u32);
                let prev = [speed + 400.0, speed - 10.0, speed - 500.0][(seed / 144 % 3) as usize];
                c.bus.write32(RIDER + R_PREV_SPEED, prev.to_bits());
                for off in [
                    R_GROUND_POLY,
                    R_SURFACE,
                    R_HEIGHT,
                    R_AUDIO_BRAKE,
                    R_AUDIO_754,
                    R_AUDIO_BOARD,
                    R_AUDIO_SPEED,
                    R_HIT_U,
                    R_HIT_V,
                    R_POLY_FLAGS,
                ] {
                    c.bus.write32(RIDER + off, r.next_u32());
                }
                for off in [R_CONTACT, R_GROUND_VELOCITY] {
                    let w = r.next_u32();
                    put_words(c, RIDER + off, &[w; 4]);
                }
                put_words(
                    c,
                    POS,
                    &[r.f32(100.0), r.f32(100.0), r.f32(100.0), 0x3f80_0000],
                );
                // The `.lit4` constants and the default ground vectors.
                c.bus
                    .write32(GAME_GP - LIT_BRAKE_SCALE, 0.0036f32.to_bits());
                c.bus
                    .write32(GAME_GP - LIT_SPEED_SCALE, 0.00072f32.to_bits());
                c.bus.write32(GAME_GP - LIT_BOARD_LEVEL, 0.3f32.to_bits());
                put_words(c, DEFAULT_NORMAL, &up_vec);
                put_words(c, DEFAULT_GROUND_VELOCITY, &[0, 0, 0x3f80_0000, 0]);
                // The hit record the query fills (in the caller's frame).
                let frame = STACK - FRAME;
                for i in 0..0x20 {
                    c.bus.write32(frame + F_HIT + 4 * i, r.f32(5.0));
                }
                if degenerate {
                    put_words(c, frame + F_HIT_NORMAL, &up_vec);
                }
                c.bus.write32(HIT_OBJ + OBJ_POLY, r.next_u32());
                c.bus.write16(HIT_OBJ + OBJ_FLAGS, r.next_u32() as u16);
                let obj = if seed / 3 % 4 == 0 { 0 } else { HIT_OBJ };
                c.bus.write32(frame + F_HIT_OBJ, obj);
                let surface = match seed / 5 % 3 {
                    0 => u32::MAX,
                    1 => 0,
                    _ => r.next_u32() % 8,
                };
                c.bus.write32(frame + F_HIT_SURFACE, surface);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(POS);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
