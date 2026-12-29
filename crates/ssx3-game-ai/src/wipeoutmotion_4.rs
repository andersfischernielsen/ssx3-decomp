//! `src/ai/motion/wipeoutmotion.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-wipeoutmotion-4`): the sliding rider's sphere against the world
//! (`RiderWipeoutState_PostUpdateGround`).
//!
//! The wipeout state and the hit record stay in guest RAM where the register-level code still
//! reads them, through the named offsets below; the state's rider pointer is its `_vb$6cRider`
//! word (a typed `VbPtr`, read with `vbase`) and the rider is the typed `Rider`. The callees that
//! are still register-level (the hull, the contact search, the bounds, the wall and rider collisions, the
//! rider translation and the hit owner's virtual method) are `gcall`s by address. The sphere and
//! the hit record, which the contact search fills and the owner's method reads, are lent guest
//! memory (`scratch::lend`, the hit at `+0`, the sphere at `+0x80`); the push-out vector is lent
//! to the translation alone.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`], the VU0 macro code (scale, subtract, add, the
//! four-lane dot product, the square root and reciprocal square root) through [`VuF32`] lane by
//! lane in the old instruction order. The vector scratch of the old body is a Rust value.
//!
//! Not reproduced on purpose: cycle charges, stack frames, saved registers, VU0 register and accumulator leftovers, FCC leftovers, the stale argument
//! registers of the old body that the callees ignore (the owner method's `a3`, which the old body
//! left as the wall hint a real contact search clobbers, is passed as 0).

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{read_wipeout_motion, with_wipeout_motion};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `CollHull_ctor(sphere, sphere tree, 1)` and `CollHull_dtor(sphere, flags)`.
const HULL_CTOR: u32 = 0x0032_f650;
const HULL_DTOR: u32 = 0x0032_f708;
/// `OverlapList_FindClosestContact(overlap, sphere, hit, wall hint)`: the depth in `f0`.
const FIND_CLOSEST_CONTACT: u32 = 0x0033_42d0;
/// `Rider_Translate(rider, offset)`.
const TRANSLATE: u32 = 0x0010_6538;
/// `Rider_UpdateBounds(rider, 0)`, `Rider_WallCollision(rider, 0)`, `Rider_RiderCollisions(rider)`.
const UPDATE_BOUNDS: u32 = 0x0011_e150;
const WALL_COLLISION: u32 = 0x0010_5398;
const RIDER_COLLISIONS: u32 = 0x0010_7888;

// --- Guest data. -------------------------------------------------------------------------------

/// The zero vector (`t4vect_Zero`).
const T4VECT_ZERO: u32 = 0x004f_f120;

/// The wipeout state's rider pointer (its `_vb$6cRider` word, a typed `VbPtr`; the state's named
/// fields are `WipeoutMotion`).
const WS_RIDER: u32 = 0x40;

/// The frame: the hit record (normal `+0x10`, contact velocity `+0x20`, hit object `+0x50`), the
/// sphere at `+0x80` (flag `+0x8`, direction `+0x10`) and the offset handed to the translation.
const LENT: u32 = 0x3a0;
const HIT: u32 = 0x0;
const HIT_NORMAL: u32 = 0x10;
const HIT_VEL: u32 = 0x20;
const HIT_OBJECT: u32 = 0x50;
const SPHERE: u32 = 0x80;
const SPHERE_FLAG: u32 = 0x8;
const SPHERE_DIR: u32 = 0x10;

/// `.lit4` constants at `gp - off`: the normal's lean limit, the push-out factor, the bounce
/// floor and ceiling.
const LIT_LEAN: u32 = 0x722c;
const LIT_PUSH: u32 = 0x7228;
const LIT_BOUNCE_LO: u32 = 0x7224;
const LIT_BOUNCE_HI: u32 = 0x7220;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    FpuF32(rd32(c, gp.wrapping_sub(off)))
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`) and back.
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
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

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// Every lane times a scalar (`vmulx` / `vmulq`).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- PostUpdateGround. -------------------------------------------------------------------------

/// `void RiderWipeoutState_PostUpdateGround(state)` (0x138640): the sliding rider's sphere (along
/// the ground normal) against the world. A contact at depth `d >= 0` whose normal is not opposite
/// the ground (`ground . n > k`): a normal leaning into the ground is flattened (the ground part
/// removed, renormalised), the hit object's owner is told (vtable slot 0x150), the rider moves out
/// by `n * k2 * d`, and moving into the contact (`-n . (vel - contact vel) >= 0`) bounces him
/// (`vel += n * (v + clamp(v / 2, lo, hi))`). Then bounds, wall and rider collisions; a pending
/// flag becomes the landed flag; a velocity slower than 50 stops; the hull is destroyed.
pub fn post_update_ground(c: &mut Cpu, state: u32) -> R<()> {
    lend(c, LENT, |c, buf| ground_step(c, state, buf))
}

fn ground_step(c: &mut Cpu, state: u32, buf: u32) -> R<()> {
    let hit = buf + HIT;
    let sphere = buf + SPHERE;
    let rider = vbase(c, state + WS_RIDER);
    let tree = read_rider(c, rider, |r| r.sphere_tree);
    gcall(c, HULL_CTOR, [sphere, tree, 1])?;

    // The sphere sweeps along the ground normal.
    let rider = vbase(c, state + WS_RIDER);
    wr32(c, sphere + SPHERE_FLAG, 1);
    let (ground, hint, overlap) =
        read_rider(c, rider, |r| (r.ground_normal, r.wall_hint, r.overlap_list));
    wrq(c, sphere + SPHERE_DIR, lanes(ground));
    gcall(c, FIND_CLOSEST_CONTACT, [overlap, sphere, hit, hint])?;
    let depth = FpuF32(c.f[0]);
    if FpuF32::ZERO.le(depth) {
        contact(c, state, buf, depth)?;
    }

    let rider = vbase(c, state + WS_RIDER);
    gcall(c, UPDATE_BOUNDS, [rider, 0])?;
    let rider = vbase(c, state + WS_RIDER);
    gcall(c, WALL_COLLISION, [rider, 0])?;
    let rider = vbase(c, state + WS_RIDER);
    gcall(c, RIDER_COLLISIONS, [rider])?;
    if read_wipeout_motion(c, state, |s| s.force_natural_air) != 0 {
        with_wipeout_motion(c, state, |s| {
            s.force_natural_air = 0;
            s.wipeout_motion_state = 1;
        });
    }

    // Stop below 50.
    let rider = vbase(c, state + WS_RIDER);
    let vel = lanes(read_rider(c, rider, |r| r.velocity));
    let speed = fp(VuF32::sqrt(vdot(vel, vel)));
    if speed.lt(FpuF32(0x4248_0000)) {
        let zero = floats(rdq(c, T4VECT_ZERO));
        with_rider(c, rider, |r| r.velocity = zero);
    }
    gcall(c, HULL_DTOR, [sphere, 2])?;
    Ok(())
}

/// The contact (`depth >= 0`).
fn contact(c: &mut Cpu, state: u32, buf: u32, depth: FpuF32) -> R<()> {
    let hit = buf + HIT;
    let rider = vbase(c, state + WS_RIDER);
    let lean = lit(c, LIT_LEAN);
    let ground = lanes(read_rider(c, rider, |r| r.ground_normal));
    let normal = rdq(c, hit + HIT_NORMAL);
    let facing = fp(vdot(ground, normal));
    if !lean.lt(facing) {
        return Ok(());
    }
    let mut object = rd32(c, hit + HIT_OBJECT);
    if facing.lt(FpuF32::ZERO) {
        // `n = normalize(n - ground * (ground . n))`.
        let part = vscale(ground, vu(facing));
        let flat = vsub(normal, part);
        let q = VuF32::rsqrt(VuF32::ONE, vdot(flat, flat));
        wrq(c, hit + HIT_NORMAL, vscale(flat, q));
        object = rd32(c, hit + HIT_OBJECT);
    }

    // `hit.object->owner->OnContact(&hit)` (vtable slot 0x150 / 0x154).
    if object != 0 {
        let owner = rd32(c, object + 0xc);
        if owner != 0 {
            let vt = rd32(c, owner + 0xc);
            let delta = c.lh(vt.wrapping_add(0x150)) as u32;
            let method = rd32(c, vt.wrapping_add(0x154));
            gcall(c, method, [owner.wrapping_add(delta), hit, owner])?;
        }
    }

    // Move out: `n * k2 * d`.
    let k = lit(c, LIT_PUSH);
    let normal = rdq(c, hit + HIT_NORMAL);
    let push = vscale(vscale(normal, vu(k)), vu(depth));
    let rider = vbase(c, state + WS_RIDER);
    lend(c, 0x10, |c, at| {
        wrq(c, at, push);
        gcall(c, TRANSLATE, [rider, at])
    })?;

    // `v = -n . (vel - contact vel)`: moving into the contact bounces.
    let rider = vbase(c, state + WS_RIDER);
    let vel = lanes(read_rider(c, rider, |r| r.velocity));
    let contact_vel = rdq(c, hit + HIT_VEL);
    let relative = vsub(vel, contact_vel);
    let normal = rdq(c, hit + HIT_NORMAL);
    let against = vscale(normal, vu(FpuF32(0xbf80_0000)));
    let v = fp(vdot(against, relative));
    if !FpuF32::ZERO.le(v) {
        return Ok(());
    }
    // `vel += n * (v + clamp(v / 2, lo, hi))`.
    let half = v * FpuF32(0x3f00_0000);
    let lo = lit(c, LIT_BOUNCE_LO);
    let hi = lit(c, LIT_BOUNCE_HI);
    let mut k = lo;
    if lo.le(half) {
        k = half.min(hi);
    }
    let along = v + k;
    let normal = rdq(c, hit + HIT_NORMAL);
    let impulse = vscale(normal, vu(along));
    let rider = vbase(c, state + WS_RIDER);
    let vel = lanes(read_rider(c, rider, |r| r.velocity));
    let moved = floats(vadd(vel, impulse));
    with_rider(c, rider, |r| r.velocity = moved);
    Ok(())
}

fn a_post_update_ground(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = post_update_ground(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0013_8640,
    a_post_update_ground,
    "RiderWipeoutState_PostUpdateGround",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;

    /// The wipeout part's pending flag the fixtures write raw.
    const WS_PENDING: u32 = 0x4;

    // The rider's offsets, for the fixtures.
    const R_VELOCITY: u32 = 0x1e0;
    const R_GROUND_NORMAL: u32 = 0x370;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};

    const SEEDS: u32 = 400;
    /// The gate word of the fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0x6630;
    const MAGIC: u32 = 0x5e07_0063;

    /// The fixture area.
    const FIX: u32 = DATA + 0x1_0000;
    /// What the fakes record: a counter and 0x60-byte entries.
    const SINK_N: u32 = FIX;
    const SINK: u32 = FIX + 0x40;
    const SINK_STRIDE: u32 = 0x60;
    /// The script of the fakes: the depth the contact search answers.
    const CFG_DEPTH: u32 = FIX + 0x1100;
    /// The wipeout state, the rider, the hit record the contact search writes, the hit object,
    /// its owner and the owner's vtable.
    const STATE: u32 = FIX + 0x2000;
    const RIDER: u32 = FIX + 0x3000;
    const HIT_SRC: u32 = FIX + 0x4000;
    const OBJ: u32 = FIX + 0x4100;
    const OWNER: u32 = FIX + 0x4200;
    const VT_OWNER: u32 = FIX + 0x4400;

    /// A guest function with an override slot, used as the target of the virtual call.
    const SLOT_METHOD: u32 = 0x0015_d050;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i].to_bits()
    }

    fn quad(c: &mut Cpu, at: u32) -> [u32; 4] {
        let q = c.bus.read128(at);
        [
            q as u32,
            (q >> 32) as u32,
            (q >> 64) as u32,
            (q >> 96) as u32,
        ]
    }

    /// Record words in the next sink entry.
    fn sink(c: &mut Cpu, words: &[u32]) {
        let n = c.bus.read32(SINK_N);
        let at = SINK + SINK_STRIDE * n;
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, *w);
        }
        c.bus.write32(SINK_N, n + 1);
    }

    /// Return as a real callee does: the result, the argument registers clobbered.
    fn clobber(c: &mut Cpu) {
        for r in [A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        clobber(c);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        clobber(c);
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The low word of a register; a pointer into the stack window as one token (the two sides
    /// lay their stack buffers out differently).
    fn reg(c: &Cpu, r: usize) -> u32 {
        let v = c.g[r][0] as u32;
        let sp = crate::difftest::SP;
        if (sp - 0x4000..sp).contains(&v) {
            0x5ac
        } else {
            v
        }
    }

    /// The low word of a register as it is (a pointer the fake writes or reads through).
    fn ptr(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_hull_ctor s11 OVERRIDE_0032F650 f_0032f650__generated |c| {
            let (sphere, tree, flag, a3) = (reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3));
            sink(c, &[sphere, tree, flag, a3]);
            answer(c, 0)
        };
        fake_hull_dtor s11 OVERRIDE_0032F708 f_0032f708__generated |c| {
            let (sphere, flags) = (reg(c, A0), reg(c, A1));
            sink(c, &[sphere, flags]);
            answer(c, 0)
        };
        fake_closest s11 OVERRIDE_003342D0 f_003342d0__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            // The sphere as the typed body built it: the flag and the direction.
            let sphere = ptr(c, A1);
            let flag = c.bus.read32(sphere + SPHERE_FLAG);
            let dir = quad(c, sphere + SPHERE_DIR);
            sink(c, &[regs[0], regs[1], regs[2], regs[3], flag, dir[0], dir[1], dir[2], dir[3]]);
            let hit = ptr(c, A2);
            for i in 0..0x18u32 {
                let w = c.bus.read32(HIT_SRC + 4 * i);
                c.bus.write32(hit + 4 * i, w);
            }
            let depth = c.bus.read32(CFG_DEPTH);
            answer_f(c, depth)
        };
        fake_translate s00 OVERRIDE_00106538 f_00106538__generated |c| {
            let (rider, off) = (reg(c, A0), reg(c, A1));
            let v = quad(c, ptr(c, A1));
            sink(c, &[rider, off, v[0], v[1], v[2], v[3]]);
            answer(c, 0)
        };
        fake_bounds s00 OVERRIDE_0011E150 f_0011e150__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            sink(c, &regs);
            answer(c, 0)
        };
        fake_wall s00 OVERRIDE_00105398 f_00105398__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            sink(c, &regs);
            answer(c, 0)
        };
        fake_riders s00 OVERRIDE_00107888 f_00107888__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            sink(c, &regs);
            answer(c, 0)
        };
        fake_method s01 OVERRIDE_0015D050 f_0015d050__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            // The hit record as the owner sees it (the normal may be flattened).
            let n = quad(c, ptr(c, A1) + HIT_NORMAL);
            sink(c, &[regs[0], regs[1], regs[2], regs[3], n[0], n[1], n[2], n[3]]);
            answer(c, 0)
        };
    }

    /// Small lanes now and then, ordinary and large ones otherwise.
    fn vec3(c: &mut Cpu, r: &mut Rng, at: u32, comps: &[f32]) {
        let mut v = [0u32; 4];
        for lane in v.iter_mut().take(3) {
            *lane = pickf(r, comps);
        }
        v[3] = pickf(r, &[0.0, 1.0]);
        put_vec(c, at, v);
    }

    fn unit(c: &mut Cpu, r: &mut Rng, at: u32) {
        let dirs: [[f32; 3]; 7] = [
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [0.6, 0.0, 0.8],
            [0.6, 0.0, -0.8],
            [1.0, 0.0, 0.0],
            [0.0, 0.8, 0.6],
            [0.28, 0.0, 0.96],
        ];
        let d = dirs[r.next_u32() as usize % dirs.len()];
        put_vec(c, at, [d[0].to_bits(), d[1].to_bits(), d[2].to_bits(), 0]);
    }

    /// No contact (the search answers a negative depth); a contact opposite the ground (`n` not
    /// past the lean limit), one leaning into the ground (flattened, including a normal equal to
    /// the ground: a zero vector) and one not; a hit object none / ownerless / owned (the method's
    /// delta random); moving into the contact (the bounce: the floor taken, the half speed taken,
    /// the ceiling taken) and away; the pending flag set and clear; a fast and a slow rider (the
    /// velocity zeroed); random edge values in the normals now and then.
    #[test]
    fn post_update_ground_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s01::f_00138640__generated,
            a_post_update_ground,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0063, 0);
                c.pc = 0x0013_8640;
                arm(c);
                put32(c, SINK_N, 0);
                fill(c, &mut r, STATE, 0x40);
                fill(c, &mut r, RIDER, 0x2c0);
                put32(c, STATE + WS_RIDER, RIDER);
                let pending = [0, 1, 0x1234][r.next_u32() as usize % 3];
                put32(c, STATE + WS_PENDING, pending);

                // The rider's velocity: slow (stopped) now and then, else ordinary or large.
                let comps: &[f32] = if r.next_u32() % 3 == 0 {
                    &[-3.0, -1.0, -0.5, 0.0, 0.5, 1.0, 3.0]
                } else {
                    &[-700.0, -60.0, -1.0, -0.5, 0.0, 0.5, 1.0, 3.0, 60.0, 700.0]
                };
                vec3(c, &mut r, RIDER + R_VELOCITY, comps);
                unit(c, &mut r, RIDER + R_GROUND_NORMAL);
                if r.next_u32() % 12 == 0 {
                    put_vec(
                        c,
                        RIDER + R_GROUND_NORMAL,
                        [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                    );
                }

                // The hit record the search writes: a normal, the contact velocity, the object.
                fill(c, &mut r, HIT_SRC, 0x18);
                match r.next_u32() % 3 {
                    0 => put_vec(c, HIT_SRC + HIT_NORMAL, [0, 0, 0, 0]),
                    _ => unit(c, &mut r, HIT_SRC + HIT_NORMAL),
                }
                if r.next_u32() % 5 == 0 {
                    // A normal equal to the ground (flattening it gives zero).
                    let q = c.bus.read128(RIDER + R_GROUND_NORMAL);
                    c.bus.write128(HIT_SRC + HIT_NORMAL, q);
                }
                if r.next_u32() % 12 == 0 {
                    put_vec(
                        c,
                        HIT_SRC + HIT_NORMAL,
                        [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                    );
                }
                vec3(
                    c,
                    &mut r,
                    HIT_SRC + HIT_VEL,
                    &[-700.0, -60.0, -1.0, 0.0, 1.0, 60.0, 700.0],
                );
                fill(c, &mut r, OBJ, 0x10);
                fill(c, &mut r, OWNER, 0x10);
                fill(c, &mut r, VT_OWNER, 0x80);
                let object = match r.next_u32() % 3 {
                    0 => 0,
                    1 => {
                        put32(c, OBJ + 0xc, 0);
                        OBJ
                    }
                    _ => {
                        put32(c, OBJ + 0xc, OWNER);
                        OBJ
                    }
                };
                put32(c, HIT_SRC + HIT_OBJECT, object);
                put32(c, OWNER + 0xc, VT_OWNER);
                let delta = (r.next_u32() as i16 as i32 & !3) as u16;
                c.bus.write16(VT_OWNER + 0x150, delta);
                put32(c, VT_OWNER + 0x154, SLOT_METHOD);

                // The literals (the game's values, now and then something else).
                let lean = pickf(&mut r, &[-0.5, 0.0, 0.3, -2.0, 0.8]);
                put32(c, GAME_GP - LIT_LEAN, lean);
                let push = pickf(&mut r, &[1.0, 1.1, 0.5, 0.0]);
                put32(c, GAME_GP - LIT_PUSH, push);
                let lo = pickf(&mut r, &[27.77778, 0.0, 100.0, -5.0, 600.0]);
                put32(c, GAME_GP - LIT_BOUNCE_LO, lo);
                let hi = pickf(&mut r, &[100.0, 300.0, 10.0, -1.0, 1000.0]);
                put32(c, GAME_GP - LIT_BOUNCE_HI, hi);
                // The zero vector (the real one is zero; anything shows that it is read).
                fill(c, &mut r, T4VECT_ZERO, 0x10);

                let depth = if r.next_u32() % 8 == 0 {
                    r.edge_f32()
                } else {
                    pickf(&mut r, &[-1.0, 0.0, 0.25, 2.0, 2.0, 0.5, -0.0001])
                };
                put32(c, CFG_DEPTH, depth);

                // The caller's registers: only `a0` is an argument.
                for reg in [A1, A2, A3, T0, T1, T2, T3] {
                    c.g[reg][0] = 0;
                }
                c.g[A0][0] = sx(STATE);
                // Odd seeds: the state's `_vb$6cRider` word is a live typed word with wrong
                // bytes behind it (after every raw write), so a raw read of it fails the test.
                if seed % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                        c,
                        STATE + WS_RIDER,
                    );
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
