//! `src/ai/computer.cpp` (`ComputerActorRider`, the rider AI), native (`docs/plans/single-loop.md`,
//! cluster n7, list `list-n7-ai-computer-11`): `Rider_DispatchEventTable` (0x10f1c0,
//! `cRider::flagEventWorld`) and `ComputerActorRider_ScorePathBranch` (0x10d410,
//! `cComputer::scorePath`).
//!
//! The rider's fields go through the typed `Rider`; the AI path's attributes go through `read_ai_path`; the AI actor and the
//! AI manager stay in guest RAM where the register-level code reads them, through the named offsets below. Everything the bodies call (the rider's
//! virtuals, `Rider_AddBoost`, `Rider_AwardBonusBoost`, `Rider_CheckResetPath`, the class weight,
//! the look-ahead distance, the closest-point query, the rider count and the game's random
//! generator) is still register-level and stays a `gcall` / `gvcall` by address; the arguments
//! are the registers the old bodies left set (the dispatcher hands `this` on in `a2` as well).
//!
//! Floats: FPU arithmetic through [`FpuF32`] in the old operation order, the VU0 macro code (the
//! vector length, the scaling and the sum) through [`VuF32`] lane by lane, as the other units of
//! this crate. The `.lit4` constants are read from guest memory (`gp - off`, the tick pass patches
//! that pool); the literals the old body built with `lui` (1.0, 2.0, 5.0, 22.0, 100.0, -1.0 and
//! 25.0) are plain constants. The closest-point query gets the three scratch words it fills (the
//! probe position, the output quad and the distance) in a small guest frame, at the old frame's
//! relative offsets.
//!
//! Not reproduced on purpose: cycle charges, event delivery in the final summing loop, register
//! saves, VU0 register / accumulator / `Q` leftovers, FCC leftovers, the scratch float registers
//! (`f0`..`f4`, `f20`..`f23`), the stale `a3` / `t*` of calls whose callee does not read them (the
//! event dispatcher's `a3`, `Rand_NextGame`'s `a0`..`a3`), the dead check `class < 9` (the class
//! is a three-bit field), the negative-remainder fix-up after `divu` (the remainder is below 100)
//! and the old frame's scratch `sc[7]` array (a Rust array). `f12` / `f13` are never touched, so
//! every callee sees the caller's. Kernel services: none. No tick-rate conversion applies: no
//! value here is a time step.

use crate::abi::{arg, arg64, farg, set_fret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields};
use ssx3_game_base::race::{Ai, GameModule, read_ai_path, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ----------------------------------------------------

/// `Rider_AddBoost(rider, kind, float amount /*f12*/)` (0x10e098).
const ADD_BOOST: u32 = 0x0010_e098;
/// `Rider_AwardBonusBoost(rider, int bonus)` (0x10e8b8).
const AWARD_BONUS_BOOST: u32 = 0x0010_e8b8;
/// `Rider_CheckResetPath(rider, int, int reason)` (0x116120).
const CHECK_RESET_PATH: u32 = 0x0011_6120;
/// `float ComputerActorRider_GetPathClassWeight(self, int, int, int)` (0x10d870): `f0` out.
const CLASS_WEIGHT: u32 = 0x0010_d870;
/// `float Rider_GetAIPathLookAheadDist(rider, int)` (0x112588): `f0` out.
const LOOK_AHEAD: u32 = 0x0011_2588;
/// `Path_GetClosestPoint(path, const Vec4 *pos, Vec4 *out, float *distance, int /*t0*/)`
/// (0x26a428).
const CLOSEST_POINT: u32 = 0x0026_a428;
/// `int AI_CountRidersOnPath(ai, path)` (0x10fc30).
const COUNT_RIDERS: u32 = 0x0010_fc30;
/// `u32 Rand_NextGame()` (0x317810).
const RAND: u32 = 0x0031_7810;

// --- Guest data and struct offsets. ---------------------------------------------------------------

/// The AI manager pointer chain: `gp - 0x848` is the application, `+0x84` its `GameModule`,
/// whose `ai` is the AI manager (`race::Ai`, rider list `riders`).
const WORLD_PTR: u32 = 0x848;
const WORLD_GAME: u32 = 0x84;

/// The event jump table (kinds 0..7, in `.rodata`) maps the kinds to: 1..3 the controller's
/// virtuals, 4 `Rider_AddBoost`, 5 `Rider_CheckResetPath`, 6 `Rider_AwardBonusBoost`, 0 and 7
/// nothing.
const EVENT_KINDS: u64 = 8;
/// The rider controller sub-object (`+0x6c0`) whose virtuals 13..15 (`+0x68`, `+0x70`, `+0x78`)
/// kinds 1..3 call.
const R_CONTROLLER: u32 = 0x6c0;
const CONTROLLER_FIRST_SLOT: u32 = 12;
/// The boost kind kind 4 adds, and the reset reason kind 5 passes.
const BOOST_KIND: u32 = 8;
const RESET_REASON: u32 = 4;

/// The computer's rider (`+0x18`, the ground motion's `_vb$6cRider` word, a typed `VbPtr` read
/// with `vbase`; the solo-path permission and the
/// random-bonus switch are `ComputerFields::should_take_shortcuts` / `should_be_random`).
const AI_RIDER: u32 = 0x18;

/// The `.lit4` constants (offsets below `gp`): the velocity-to-speed factor, the closeness falloff,
/// the beyond-reach distance (5000), the closeness weight (5/22) and the level weight (1/3).
const LIT_SPEED_SCALE: u32 = 0x7cfc;
const LIT_FALLOFF: u32 = 0x7cf8;
const LIT_TOO_FAR: u32 = 0x7cf4;
const LIT_CLOSE_WEIGHT: u32 = 0x7cf0;
const LIT_LEVEL_WEIGHT: u32 = 0x7cec;

const TWENTY_TWO: FpuF32 = FpuF32(0x41b0_0000);
const HUNDRED: FpuF32 = FpuF32(0x42c8_0000);
const TWENTY_FIVE: FpuF32 = FpuF32(0x41c8_0000);
const FIVE: FpuF32 = FpuF32(0x40a0_0000);
const TWO: FpuF32 = FpuF32(0x4000_0000);
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);

/// The guest scratch frame for the closest-point query: the probe position at `+0x20`, the output
/// quad at `+0x30` and the distance at `+0x50` (the old frame's relative layout).
const PROBE_FRAME: u32 = 0x60;
const PROBE_POS: u32 = 0x20;
const PROBE_OUT: u32 = 0x30;
const PROBE_DIST: u32 = 0x50;

// --- Helpers. ---------------------------------------------------------------------------------------

fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `cfc2` and `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// A quadword store (`sq` / `sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `a + b`, lane by lane (`vadd`).
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `a * s` for a broadcast scalar (`vmul` with a `.x` broadcast).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// `|v|` with the game's VU0 length macro (`vsqrt` of the dot product, `Q` moved to a register).
fn vlength(v: V4) -> FpuF32 {
    fp(VuF32::sqrt(vdot(v, v)))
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

/// The speed class's limit: 20, 40, 60, 80, 100 and 120 for classes 1 to 6, else 0.
fn speed_limit(class: u32) -> FpuF32 {
    let limit = match class {
        1 => 0x14,
        2 => 0x28,
        3 => 0x3c,
        4 => 0x50,
        5 => 0x64,
        6 => 0x78,
        _ => 0,
    };
    FpuF32::from_i32(limit)
}

// --- Rider_DispatchEventTable. ----------------------------------------------------------------------

/// `void Rider_DispatchEventTable(Rider *self, int kind, float amount /*f12*/)` (0x10f1c0): run a
/// course event on the rider. Kinds 1..3 call the rider controller's virtuals +0x68/+0x70/+0x78
/// (`Rider_v13..v15`; `a1` the controller, `a2` the rider), 4 adds boost (kind 8), 5 resets the
/// rider to the path (reason 4), 6 awards a bonus boost of `(int)amount`; 0, 7 and out-of-range
/// kinds (the whole 64-bit register is compared) do nothing. `a2` is the rider in every call.
pub fn rider_dispatch_event_table(c: &mut Cpu, this: u32, kind: u64, amount: FpuF32) -> R<()> {
    if kind >= EVENT_KINDS {
        return Ok(());
    }
    match kind {
        1..=3 => {
            let ctl = at(this, R_CONTROLLER);
            gvcall(c, ctl, 0, CONTROLLER_FIRST_SLOT + kind as u32, &[ctl, this])?;
        }
        4 => {
            gcall(c, ADD_BOOST, [this, BOOST_KIND, this])?;
        }
        5 => {
            gcall(c, CHECK_RESET_PATH, [this, 0, RESET_REASON])?;
        }
        6 => {
            gcall(c, AWARD_BONUS_BOOST, [this, amount.to_i32() as u32, this])?;
        }
        _ => {}
    }
    Ok(())
}

// --- ComputerActorRider_ScorePathBranch. ----------------------------------------------------------

/// `float ComputerActorRider_ScorePathBranch(ComputerActorRider *self, Path *path)` (0x10d410):
/// how much the computer rider wants to take `path` at a branch. 0 when its class weight is not
/// above 0, a solo path it may not take, or its speed (`|vel| * k`) is above the path's top limit
/// (level 0) or below its minimum (level 3); -1 when the path is more than 5000 away from where
/// the rider will be; 100 when the rider it chases is on it. Otherwise the sum of seven terms
/// over 22: closeness, the level, the crowding (100 / 25 / 0 by the other riders on the path),
/// the class weight, a solo bonus and a random bonus.
pub fn computer_actor_rider_score_path_branch(c: &mut Cpu, this: u32, path: u32) -> R<FpuF32> {
    let gp = c.g[GP][0] as u32;
    let world = rd32(c, gp.wrapping_sub(WORLD_PTR));
    let game = rd32(c, at(world, WORLD_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);

    // Unpack the path flags.
    let flags = read_ai_path(c, path, |p| p.attributes) as u32;
    let class = (flags >> 7) & 7;
    let level = (flags >> 4) & 7;
    let solo = flags & 1 != 0;

    c.lend_at(&[this], |c| {
        gcall(
            c,
            CLASS_WEIGHT,
            [this, (flags >> 3) & 1, (flags >> 2) & 1, (flags >> 1) & 1],
        )
    })?;
    let weight = FpuF32(c.f[0]);
    if weight.le(FpuF32::ZERO) {
        return Ok(FpuF32::ZERO);
    }
    if read_computer_fields(c, at(this, OWN_FIELDS), |f| f.should_take_shortcuts) == 0 && solo {
        return Ok(FpuF32::ZERO);
    }

    // Speed = |velocity| * k against the class limit of the level 0 / 3 paths.
    let rider = vbase(c, at(this, AI_RIDER));
    let velocity = lanes(read_rider(c, rider, |x| x.velocity));
    let scale = lit(c, LIT_SPEED_SCALE);
    let speed = vlength(velocity) * scale;
    match level {
        0 if speed_limit(class).lt(speed) => return Ok(FpuF32::ZERO),
        3 if speed.lt(speed_limit(class)) => return Ok(FpuF32::ZERO),
        _ => {}
    }

    // Where the rider will be: pos + vel * (look_ahead / |vel|), and how far the path is from it.
    let velocity = lanes(read_rider(c, rider, |x| x.velocity));
    let length = vlength(velocity);
    gcall(c, LOOK_AHEAD, [rider, 1])?;
    let look_ahead = FpuF32(c.f[0]);
    let rider = vbase(c, at(this, AI_RIDER));
    let velocity = lanes(read_rider(c, rider, |x| x.velocity));
    let step = vscale(velocity, VuF32(look_ahead.div(length).0));
    let rider = vbase(c, at(this, AI_RIDER));
    let position = lanes(read_rider(c, rider, |x| x.position));
    let ahead = vadd(position, step);
    let distance = framed(c, PROBE_FRAME, |c, buf| {
        wrq(c, at(buf, PROBE_POS), ahead);
        wrq(c, at(buf, PROBE_OUT), step);
        c.g[T0][0] = 1;
        gcall(
            c,
            CLOSEST_POINT,
            [
                path,
                at(buf, PROBE_POS),
                at(buf, PROBE_OUT),
                at(buf, PROBE_DIST),
            ],
        )?;
        Ok(rdf(c, at(buf, PROBE_DIST)))
    })?;

    // closeness = max(100 - d * d * k, 0); beyond 5000: -1.
    let falloff = lit(c, LIT_FALLOFF);
    let mut closeness = HUNDRED - (distance * distance) * falloff;
    if closeness.lt(FpuF32::ZERO) {
        closeness = FpuF32::ZERO;
    }
    let too_far = lit(c, LIT_TOO_FAR);
    if too_far.lt(distance) {
        return Ok(MINUS_ONE);
    }
    let mut sc = [FpuF32::ZERO; 7];
    let weight_close = lit(c, LIT_CLOSE_WEIGHT);
    sc[0] = closeness * weight_close;

    // Chasing a rider that is on this path: 100.
    let rider = vbase(c, at(this, AI_RIDER));
    let (chasing, target) = read_rider(c, rider, |x| (x.pissed_off, x.pissed_ai_index as u32));
    if chasing != 0 {
        let Some(other) = c.read_object::<Ai, _>(ai, |a| a.riders.get(target as usize).copied())
        else {
            (c.hooks.fatal)(
                c,
                0x0010_d410,
                "ComputerActorRider_ScorePathBranch: chased rider index past the AI's table",
            );
            return Err(Unwound);
        };
        if read_rider(c, other, |x| x.ai_path) == path {
            return Ok(HUNDRED);
        }
    }

    // sc[1] = 0, sc[2] = level * (1/22 * k), then the crowding on the path.
    let unit = FpuF32::ONE.div(TWENTY_TWO);
    let level_weight = lit(c, LIT_LEVEL_WEIGHT);
    sc[2] = FpuF32::from_i32(level as i32) * (unit * level_weight);
    let on_path = gcall(c, COUNT_RIDERS, [ai, path])?;
    let rider = vbase(c, at(this, AI_RIDER));
    let mine = (read_rider(c, rider, |x| x.ai_path) == path) as u32;
    let others = on_path.wrapping_sub(mine) as i32;
    let crowding = if others <= 0 {
        HUNDRED
    } else if others == 1 {
        TWENTY_FIVE
    } else {
        FpuF32::ZERO
    };

    // sc[3] = crowding * 5/22, sc[4] = weight / 22, sc[5] = the solo bonus.
    let five = FIVE.div(TWENTY_TWO);
    sc[3] = crowding * five;
    sc[4] = weight.div(TWENTY_TWO);
    if read_computer_fields(c, at(this, OWN_FIELDS), |f| f.should_take_shortcuts) != 0 && solo {
        sc[5] = five * HUNDRED;
    }

    // sc[6] = (rand % 100) * 2/22.
    let two = TWO.div(TWENTY_TWO);
    if read_computer_fields(c, at(this, OWN_FIELDS), |f| f.should_be_random) != 0 {
        let roll = gcall(c, RAND, NO_ARGS)? % 100;
        sc[6] = FpuF32::from_i32(roll as i32) * two;
    }

    // The sum of the seven terms, in order.
    let mut sum = FpuF32::ZERO;
    for term in sc {
        sum = sum + term;
    }
    Ok(sum)
}

// --- Adapters. ---------------------------------------------------------------------------------------

fn a_rider_dispatch_event_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_dispatch_event_table(c, arg(c, 0), arg64(c, 1), farg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_computer_actor_rider_score_path_branch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = computer_actor_rider_score_path_branch(c, arg(c, 0), arg(c, 1)) {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_f1c0,
        a_rider_dispatch_event_table,
        "Rider_DispatchEventTable",
    ),
    (
        0x0010_d410,
        a_computer_actor_rider_score_path_branch,
        "ComputerActorRider_ScorePathBranch",
    ),
];

#[cfg(test)]
mod tests {
    /// `AiPath::attributes`: solo (bit 0), the three class bits (1-3), level (bits 4-6: 0 = top
    /// speed limit, 3 = minimum speed), speed class (bits 7-9).
    const PATH_FLAGS: u32 = 0x38;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    // The guest layout the fixture writes (the code reads `race::GameModule`/`race::Ai`).
    const GAME_AI: u32 = 0xc;
    const AI_RIDERS: u32 = 0x28;
    const R_POS: u32 = 0x110;
    const R_VEL: u32 = 0x1e0;
    const R_CHASING: u32 = 0xf0;
    const R_TARGET: u32 = 0xf8;
    const R_PATH: u32 = 0xab8;
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fill};

    /// The gate word of this unit's fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0x6250;
    const MAGIC: u32 = 0x5e07_0025;

    /// Fixture data (`DATA + 0x10000..0x40000`).
    const F: u32 = DATA + 0x10000;
    /// The answers the fakes give, their call counters and the records of their registers.
    const ANS: u32 = DATA + 0x30000;
    const RET: u32 = ANS + 0x60;
    const CNT: u32 = ANS + 0x80;
    const REC: u32 = ANS + 0x1000;
    /// Counter slots, one per fake.
    const C_ADD: u32 = 0;
    const C_AWARD: u32 = 1;
    const C_RESET: u32 = 2;
    const C_VIRT: u32 = 3;
    const C_WEIGHT: u32 = 4;
    const C_LOOK: u32 = 5;
    const C_CLOSEST: u32 = 6;
    const C_COUNT: u32 = 7;
    const C_RAND: u32 = 8;
    /// Answer words of the score fakes.
    const T_WEIGHT: u32 = ANS + 0x100;
    const T_LOOK: u32 = ANS + 0x120;
    const T_DIST: u32 = ANS + 0x140;
    const T_COUNT: u32 = ANS + 0x160;
    const T_RAND: u32 = ANS + 0x180;
    const T_OUT: u32 = ANS + 0x1a0;

    // The objects.
    const THIS: u32 = F;
    const RIDER: u32 = F + 0x2000;
    const PATH: u32 = F + 0x3000;
    const OTHER_PATH: u32 = F + 0x3100;
    const WORLD: u32 = F + 0x3200;
    const GAME: u32 = F + 0x3300;
    const AI: u32 = F + 0x3400;
    const VT: u32 = F + 0x3800;
    const RIVALS: u32 = F + 0x4000;

    /// The event jump table in `.rodata` (read by the old body, zero in the test machine).
    const EVENT_TABLE: u32 = 0x0045_6af0;
    const EVENT_TABLE_WORDS: [u32; 8] = [
        0x0010_f274,
        0x0010_f1f0,
        0x0010_f204,
        0x0010_f218,
        0x0010_f238,
        0x0010_f264,
        0x0010_f24c,
        0x0010_f274,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits from `pool`, now and then arbitrary edge bits.
    fn rp(r: &mut Rng, pool: &[f32]) -> u32 {
        if r.next_u32() % 16 == 0 {
            return r.edge_f32();
        }
        pool[r.next_u32() as usize % pool.len()].to_bits()
    }

    fn store_f0(c: &mut Cpu) {
        let v = c.f[0];
        c.bus.write32(RET, v);
    }

    fn old_score(c: &mut Cpu) {
        ssx3_ee::s00::f_0010d410__generated(c);
        store_f0(c);
    }

    fn new_score(c: &mut Cpu) {
        a_computer_actor_rider_score_path_branch(c);
        store_f0(c);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0025_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fix(c, &mut r);
                maybe_adopt_vbase(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// About half of the runs (a hash of the seed, so it does not follow the fixtures' cases),
    /// after every raw write of the fixture: when the actor names `RIDER`, its `_vb$6cRider` word
    /// is a live typed word with wrong bytes behind it.
    fn maybe_adopt_vbase(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 && c.bus.read32(THIS + AI_RIDER) == RIDER {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, THIS + AI_RIDER);
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ---------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A float answer in `f0` (a function of the call, never a register leftover).
    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        answer(c, 0);
    }

    /// The next call index of fake counter `k`.
    fn next_call(c: &mut Cpu, k: u32) -> u32 {
        let n = c.bus.read32(CNT + 4 * k);
        c.bus.write32(CNT + 4 * k, n + 1);
        n
    }

    /// Record `tag`, the first `nargs` of `a0`..`a3` and `f12` / `f13` of a call of the fake with
    /// counter `k` (only the registers the callee really reads: the others are stale); the call
    /// index.
    fn record(c: &mut Cpu, k: u32, tag: u32, nargs: usize) -> u32 {
        let n = next_call(c, k);
        let base = REC + 0x80 * k + 0x20 * (n % 4);
        c.bus.write32(base, tag);
        for (i, r) in [A0, A1, A2, A3].into_iter().take(nargs).enumerate() {
            let v = c.g[r][0] as u32;
            c.bus.write32(base + 4 + 4 * i as u32, v);
        }
        let (f12, f13) = (c.f[12], c.f[13]);
        c.bus.write32(base + 0x14, f12);
        c.bus.write32(base + 0x18, f13);
        n
    }

    /// The rider virtuals, `Rider_AddBoost`, `Rider_AwardBonusBoost`, `Rider_CheckResetPath`:
    /// record `a0`..`a2` and answer a word of the call.
    fn fake_logged(c: &mut Cpu, k: u32, tag: u32) {
        let n = record(c, k, tag, 3);
        answer(c, 0x40 + n);
    }

    fn fake_weight(c: &mut Cpu) {
        let n = record(c, C_WEIGHT, 0xd870, 4);
        let v = c.bus.read32(T_WEIGHT + 4 * (n % 8));
        answer_f(c, v);
    }

    fn fake_look(c: &mut Cpu) {
        let n = record(c, C_LOOK, 0x2588, 2);
        let v = c.bus.read32(T_LOOK + 4 * (n % 8));
        answer_f(c, v);
    }

    /// `Path_GetClosestPoint(path, &pos, &out, &distance, 1)`: records the path, the probe
    /// position (its contents, not the stack address) and `t0`, fills the output quad and the
    /// distance.
    fn fake_closest(c: &mut Cpu) {
        let n = record(c, C_CLOSEST, 0xa428, 1);
        let base = REC + 0x80 * C_CLOSEST + 0x20 * (n % 4);
        let pos = c.g[A1][0] as u32;
        let out = c.g[A2][0] as u32;
        let dist = c.g[A3][0] as u32;
        let q = c.bus.read128(pos);
        c.bus.write128(REC + 0x400 + 0x10 * (n % 4), q);
        let t0 = c.g[T0][0] as u32;
        c.bus.write32(base + 0x1c, t0);
        let q = c.bus.read128(T_OUT);
        c.bus.write128(out, q);
        let d = c.bus.read32(T_DIST + 4 * (n % 8));
        c.bus.write32(dist, d);
        answer(c, 0);
    }

    fn fake_count(c: &mut Cpu) {
        let n = record(c, C_COUNT, 0xfc30, 2);
        let v = c.bus.read32(T_COUNT + 4 * (n % 8));
        answer(c, v);
    }

    fn fake_rand(c: &mut Cpu) {
        let n = next_call(c, C_RAND);
        let v = c.bus.read32(T_RAND + 4 * (n % 8));
        answer(c, v);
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
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
                for k in 0..16 {
                    c.bus.write32(CNT + 4 * k, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated |c| fake_logged(c, C_ADD, 0xe098);
        fake_award s00 OVERRIDE_0010E8B8 f_0010e8b8__generated |c| fake_logged(c, C_AWARD, 0xe8b8);
        fake_reset s00 OVERRIDE_00116120 f_00116120__generated |c| fake_logged(c, C_RESET, 0x6120);
        fake_v13 s00 OVERRIDE_0010E770 f_0010e770__generated |c| fake_logged(c, C_VIRT, 0xe770);
        fake_v14 s00 OVERRIDE_0010E7D0 f_0010e7d0__generated |c| fake_logged(c, C_VIRT, 0xe7d0);
        fake_v15 s00 OVERRIDE_0010E830 f_0010e830__generated |c| fake_logged(c, C_VIRT, 0xe830);
        fake_weight_slot s00 OVERRIDE_0010D870 f_0010d870__generated |c| fake_weight(c);
        fake_look_slot s00 OVERRIDE_00112588 f_00112588__generated |c| fake_look(c);
        fake_closest_slot s07 OVERRIDE_0026A428 f_0026a428__generated |c| fake_closest(c);
        fake_count_slot s00 OVERRIDE_0010FC30 f_0010fc30__generated |c| fake_count(c);
        fake_rand_slot s10 OVERRIDE_00317810 f_00317810__generated |c| fake_rand(c);
    }

    // --- Rider_DispatchEventTable. ----------------------------------------------------------------

    /// Every event kind 0..9, a huge one and one with only the upper half of the register set
    /// (compared as 64 bits): the three controller virtuals (the delta halfword 0, 4, 8 and -8),
    /// `Rider_AddBoost`, `Rider_CheckResetPath` and `Rider_AwardBonusBoost` (the amount any
    /// float: ordinary, huge, negative, NaN, infinite), and the kinds that do nothing (0, 7, 8,
    /// 9, 2^64 - 1, 2^32 + 3). The old stale `a3` is zeroed (the callees take at most `a2`).
    #[test]
    fn rider_dispatch_event_table_boundary() {
        run(
            ssx3_ee::s00::f_0010f1c0__generated,
            a_rider_dispatch_event_table,
            0x0010_f1c0,
            220,
            &|c, r| {
                arm(c);
                for (i, w) in EVENT_TABLE_WORDS.into_iter().enumerate() {
                    put32(c, EVENT_TABLE + 4 * i as u32, w);
                }
                fill(c, r, THIS, 0x600);
                put32(c, THIS + R_CONTROLLER, VT);
                for (slot, f) in [
                    (0x68u32, 0x0010_e770u32),
                    (0x70, 0x0010_e7d0),
                    (0x78, 0x0010_e830),
                ] {
                    let delta = pick(r, &[0, 4, 8, 0xfff8]);
                    c.bus.write16(VT + slot, delta as u16);
                    put32(c, VT + slot + 4, f);
                }
                let kinds: [u64; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, u64::MAX, (1 << 32) + 3];
                c.g[A0][0] = THIS as u64;
                c.g[A1][0] = kinds[r.next_u32() as usize % kinds.len()];
                c.g[A3][0] = 0;
                c.f[12] = rp(
                    r,
                    &[
                        0.0, 1.0, -1.0, 2.5, 100.0, -100.0, 3.0e9, -3.0e9, 7.9, -7.9, 1.0e-3,
                    ],
                );
            },
        );
    }

    // --- ScorePathBranch. ---------------------------------------------------------------------------

    /// The `.lit4` floats the old body loads through `gp` (zero in the test machine otherwise).
    fn consts(c: &mut Cpu) {
        for (off, v) in [
            (LIT_SPEED_SCALE, 0x3d13_74bcu32),
            (LIT_FALLOFF, 0x3786_37bd),
            (LIT_TOO_FAR, 0x459c_4000),
            (LIT_CLOSE_WEIGHT, 0x3e68_ba2f),
            (LIT_LEVEL_WEIGHT, 0x3eaa_aaab),
        ] {
            put32(c, GAME_GP - off, v);
        }
    }

    /// Every flag combination (the class weight fake answers 0, negative, ordinary; solo paths
    /// with and without the permission; level 0 and 3 against every speed class 0..7 and speeds
    /// from 0 to far above every limit; levels 1, 2, 4..7 unchecked), the probe distance 0, 50,
    /// 100, 1000, 4999, exactly 5000, 6000 and edge values (closeness clamped, the -1 result),
    /// the look-ahead 0, ordinary, negative and edge (a zero length divides too), chasing a rider
    /// that is on the path (100) or not, 0..4 other riders on the path (crowding 100, 25, 0, the
    /// rider's own path subtracted), the solo and the random bonus (`rand % 100` for assorted
    /// words, including multiples of 100). The class weight, look-ahead, closest-point query,
    /// rider count and `rand` are logged fakes; the old stale `a3` / `t*` of the callees is not
    /// compared.
    #[test]
    fn computer_actor_rider_score_path_branch_boundary() {
        run(old_score, new_score, 0x0010_d410, 1800, &|c, r| {
            arm(c);
            consts(c);
            fill(c, r, THIS, 0x400);
            fill(c, r, RIDER, 0x400);
            put32(c, THIS + AI_RIDER, RIDER);
            let flags = r.next_u32() & 0x3ff;
            put32(c, PATH + PATH_FLAGS, flags);
            put32(c, THIS + OWN_FIELDS + 0x14, r.next_u32() % 2);
            put32(c, THIS + OWN_FIELDS + 0x18, r.next_u32() % 2);
            let speed =
                [0.0f32, 300.0, 700.0, 1200.0, 2000.0, 5000.0, 9000.0][r.next_u32() as usize % 7];
            let mut lanes = [speed.to_bits(), 0, 0, 0];
            if r.next_u32() % 4 == 0 {
                lanes = [r.f32(100.0), r.f32(100.0), r.f32(100.0), 0];
            }
            for (k, v) in lanes.into_iter().enumerate() {
                put32(c, RIDER + R_VEL + 4 * k as u32, v);
            }
            for k in 0..3 {
                let v = r.f32(100.0);
                put32(c, RIDER + R_POS + 4 * k, v);
            }
            put32(c, RIDER + R_POS + 12, 0);
            put32(c, RIDER + R_CHASING, r.next_u32() % 2);
            put32(c, RIDER + R_TARGET, r.next_u32() % 4);
            let mine = pick(r, &[PATH, OTHER_PATH]);
            put32(c, RIDER + R_PATH, mine);
            put32(c, GAME_GP - WORLD_PTR, WORLD);
            put32(c, WORLD + WORLD_GAME, GAME);
            put32(c, GAME + GAME_AI, AI);
            for i in 0..4 {
                let other = RIVALS + 0x1000 * i;
                put32(c, AI + AI_RIDERS + 4 * i, other);
                let p = pick(r, &[PATH, OTHER_PATH]);
                put32(c, other + R_PATH, p);
            }
            for k in 0..8 {
                let v = rp(r, &[0.0, 33.3, 66.6, 99.9, -1.0, 100.0, 0.5, -33.3]);
                put32(c, T_WEIGHT + 4 * k, v);
                let v = rp(r, &[0.0, 100.0, 500.0, 2000.0, -50.0, 1.0e6]);
                put32(c, T_LOOK + 4 * k, v);
                let v = rp(r, &[0.0, 50.0, 100.0, 1000.0, 5000.0, 6000.0, 4999.0]);
                put32(c, T_DIST + 4 * k, v);
                let v = pick(r, &[0, 1, 2, 3, 4]);
                put32(c, T_COUNT + 4 * k, v);
                let any = r.next_u32();
                let v = pick(r, &[0, 99, 100, 101, 12345, 0xffff_fffe, any]);
                put32(c, T_RAND + 4 * k, v);
            }
            for k in 0..4 {
                let v = r.next_u32();
                put32(c, T_OUT + 4 * k, v);
            }
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(PATH);
        });
    }
}
