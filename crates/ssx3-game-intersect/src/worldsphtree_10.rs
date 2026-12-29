//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-10`): the nash rider's closest terrain contact
//! (`Nash_FindClosestContact`) and the teeter animation's spring step (`AnimTeeter_v15`).
//!
//! `Nash_FindClosestContact` asks the volume collision (`Nash_CollideVolume`) for up to 64 hits
//! in guest memory lent below `sp` (`scratch::lend`: the callee fills it), takes the query's reference parameter from its virtual slot 3 and keeps the hit
//! whose parameter is closest to it; on a tie an object hit beats an instance hit and the lower
//! id wins. The winning 0x80-byte hit goes to `out` as quadword pairs, in the old order, and its parameter at `+0x40` is the answer. The query, the hits, the
//! objects, the instances and the query's vtable stay in guest RAM, read through the named
//! offsets below, every one at the point the old body read it (after the volume collision and
//! the virtual call, which may change them). The tie-break reads are the old body's reads in the
//! old order.
//!
//! `AnimTeeter_v15` is the spring: the old position goes to `+0x38`, the frame time comes from
//! `World_GetFrameTime`, the step, the clamp, the new position and velocity, the bounce or the
//! stop at the ends, `AnimObject_FireEndScript` on the position field, and the fired bit in the
//! flags. All the arithmetic goes through `FpuF32` in the old operation order. The state words
//! stay in RAM (register-level code reads them); the fields are read after the frame time call
//! (it may change them), the flags after the end script call.
//!
//! Whole registers: `Nash_FindClosestContact` hands its first, second and fourth arguments on
//! to the volume collision as it got them (the fourth as `t0`), and takes the hit count as the
//! whole `v0`: zero (all 64 bits) is no contact, a negative count (never answered by the real
//! collision) behaves as one hit like the old loop, and a count above 64 (the old loop would run
//! past its array, or for ever for a count with high bits) stops the machine with a message.
//! The end script's answer is tested whole.
//!
//! Not reproduced on purpose: cycle charges, event delivery on the old loop back edges, stack
//! frames and saved registers, the old body's empty 64-step loop (it only copies `a3` to `t0`,
//! which is set once here), the stale argument registers the old bodies leave for callees that
//! do not read them, the FPU leftovers and condition bit, the stale `v0`/`v1` and the floats the
//! old bodies leave behind. No kernel service is used.

use crate::abi::{arg, arg64, set_fret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{node_flags, read_anim_node, set_node_flags, with_anim_node};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Nash_CollideVolume(grid, query, hits, 64; t0 = hint)`: writes the hits, answers their count
/// (the whole `v0`).
const COLLIDE_VOLUME: u32 = 0x0033_5d78;
/// `World_GetFrameTime()`: the seconds of a tick in `f0`.
const GET_FRAME_TIME: u32 = 0x002d_1c70;
/// `AnimObject_FireEndScript(position field)`: nonzero when the end script fired (the whole
/// `v0`).
const FIRE_END_SCRIPT: u32 = 0x0034_eba0;

// --- Guest data. -----------------------------------------------------------------------------

/// The most hits `Nash_CollideVolume` is asked for.
const HIT_CAPACITY: u32 = 0x40;
/// One hit: the parameter at `+0x40` (float), the object at `+0x50` and the instance at `+0x54`
/// (pointers).
const HIT_SIZE: u32 = 0x80;
const HIT_DIST: u32 = 0x40;
const HIT_OBJECT: u32 = 0x50;
const HIT_INSTANCE: u32 = 0x54;
/// The id word of a hit's object and of a hit's instance.
const OBJECT_ID: u32 = 0x78;
const INSTANCE_ID: u32 = 0x150;
/// The query's vtable pointer, and the slot of its reference parameter in the vtable: the
/// `this` adjustment (halfword) at `+0x18`, the function at `+0x1c`.
const QUERY_VTABLE: u32 = 0x50;
const REF_PARAM_SLOT: u32 = 0x18;
/// The answer for no hit.
const NO_CONTACT: FpuF32 = FpuF32(0xbf80_0000);

/// The teeter state (`AnimTeeter_v15`'s `a0`).
const TEETER_FORCE: u32 = 0x00;
const TEETER_STEP: u32 = 0x04;
const TEETER_GAIN: u32 = 0x08;
const TEETER_BOUNCE: u32 = 0x0c;
const TEETER_MIN: u32 = 0x10;
const TEETER_MAX: u32 = 0x14;
const TEETER_MAX_STEP: u32 = 0x18;
const TEETER_DAMPING: u32 = 0x1c;
const TEETER_STIFFNESS: u32 = 0x20;
const TEETER_REST: u32 = 0x24;
const TEETER_VEL: u32 = 0x28;
/// The teeter's `cAnimNode` (position, copy, previous position and position copy are its
/// `curr_time`, `cache_time`, `frame_start` and `frame_end`) and its node (the flags, bit 0 set
/// when the end script fired).
const TEETER_ANIM: u32 = 0x30;
const TEETER_NODE: u32 = 0x44;
#[cfg(test)]
const TEETER_POS: u32 = 0x30;
#[cfg(test)]
const TEETER_POS_OUT: u32 = 0x34;
#[cfg(test)]
const TEETER_PREV: u32 = 0x38;
#[cfg(test)]
const TEETER_POS_COPY: u32 = 0x3c;
/// The node's flags halfword (test fixtures).
#[cfg(test)]
const TEETER_FLAGS: u32 = 0x56;
const FLAG_FIRED: u16 = 0x1;

/// The game's `gp`: the speed limits below which a bounce stops are read at `gp - off`.
const GP_BASE: u32 = 0x004a_30f0;
const GP_STOP_AT_MIN: u32 = 0x2b5c;
const GP_STOP_AT_MAX: u32 = 0x2b58;

// --- Helpers. --------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A constant at `gp - off`.
fn gp_float(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A guest call whose argument registers are whole 64-bit words (the registers `t0`.. are the
/// caller's to set); its `v0`, all 64 bits.
fn gcall64(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Stop the machine with a diagnostic at `pc`; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, pc: u32, msg: &str) -> Unwound {
    c.fatal(pc, msg);
    Unwound
}

// --- Nash_FindClosestContact. ----------------------------------------------------------------

/// Whether `hit` (parameter equal to the best's) beats `best` on the tie-break: an object hit
/// beats an instance hit, two object hits go by the lower object id, two instance hits by the
/// lower instance id (unsigned compares). The reads are the old body's, in its order.
fn wins_tie(c: &mut Cpu, hit: u32, best: u32) -> bool {
    let object = rd32(c, hit.wrapping_add(HIT_OBJECT));
    let best_object = rd32(c, best.wrapping_add(HIT_OBJECT));
    if object != 0 {
        if best_object == 0 {
            return true;
        }
        let id = rd32(c, object.wrapping_add(OBJECT_ID));
        let best_id = rd32(c, best_object.wrapping_add(OBJECT_ID));
        id < best_id
    } else if best_object != 0 {
        false
    } else {
        let best_instance = rd32(c, best.wrapping_add(HIT_INSTANCE));
        let instance = rd32(c, hit.wrapping_add(HIT_INSTANCE));
        let best_id = rd32(c, best_instance.wrapping_add(INSTANCE_ID));
        let id = rd32(c, instance.wrapping_add(INSTANCE_ID));
        id < best_id
    }
}

/// `float Nash_FindClosestContact(grid, query, out, hint)`: the hit nearest the query's
/// reference parameter is copied to `out` and its parameter answered; -1.0 when there is no hit.
fn nash_find_closest_contact(c: &mut Cpu, grid: u64, query: u64, out: u32, hint: u64) -> R<FpuF32> {
    lend(c, HIT_CAPACITY * HIT_SIZE, |c, hits| {
        c.g[T0][0] = hint;
        let count = gcall64(
            c,
            COLLIDE_VOLUME,
            [grid, query, sx(hits), HIT_CAPACITY as u64],
        )? as i64;
        if count == 0 {
            return Ok(NO_CONTACT);
        }
        if count > HIT_CAPACITY as i64 {
            return Err(halt(
                c,
                0x0033_6850,
                "Nash_FindClosestContact: the volume query answered more hits than the buffer holds",
            ));
        }

        // The reference parameter: the query's virtual slot 3, with its `this` adjustment.
        let query = query as u32;
        let table = rd32(c, query.wrapping_add(QUERY_VTABLE));
        let delta = c.lh(table.wrapping_add(REF_PARAM_SLOT)) as u32;
        let target = rd32(c, table.wrapping_add(REF_PARAM_SLOT + 4));
        gcall64(c, target, [sx(query.wrapping_add(delta)), 0, 0, 0])?;
        let reference = FpuF32(c.f[0]);

        let mut best = 0;
        let mut best_gap = (rdf(c, hits.wrapping_add(HIT_DIST)) - reference).abs();
        for i in 1..count.max(0) as u32 {
            let hit = hits.wrapping_add(HIT_SIZE * i);
            let gap = (rdf(c, hit.wrapping_add(HIT_DIST)) - reference).abs();
            if gap.lt(best_gap) {
                best_gap = gap;
                best = i;
            } else if gap.eq_s(best_gap) && wins_tie(c, hit, hits.wrapping_add(HIT_SIZE * best)) {
                best = i;
            }
        }

        // Two quadwords at a time, as the old copy did.
        let from = hits.wrapping_add(HIT_SIZE * best);
        for k in 0..4 {
            let at = 0x20 * k;
            let lo = c.bus.read128(from.wrapping_add(at));
            let hi = c.bus.read128(from.wrapping_add(at + 0x10));
            c.bus.write128(out.wrapping_add(at), lo);
            c.bus.write128(out.wrapping_add(at + 0x10), hi);
        }
        Ok(rdf(c, out.wrapping_add(HIT_DIST)))
    })
}

// --- AnimTeeter_v15. -------------------------------------------------------------------------

/// `int AnimTeeter_v15(s)`: one step of the teeter's spring, then the end script; 1 when it
/// fired (and the fired flag is set), else 0.
///
/// The force is applied (negated for a negative gain) with the spring (`-stiffness * (pos -
/// rest)`) and the damping (`-damping * velocity`); the step is the velocity times the frame
/// time, limited to the maximum step; position and velocity advance, and past either end the
/// position is clamped and the velocity bounces (scaled) or, below the end's stop speed, stops
/// with the step.
fn anim_teeter_v15(c: &mut Cpu, s: u32) -> R<u32> {
    let at = |off: u32| s.wrapping_add(off);

    let anim = at(TEETER_ANIM);
    let pos = FpuF32(read_anim_node(c, anim, |a| a.curr_time.to_bits()));
    with_anim_node(c, anim, |a| a.frame_start = f32::from_bits(pos.0));
    gcall64(c, GET_FRAME_TIME, [0; 4])?;
    let dt = FpuF32(c.f[0]);

    let gain = rdf(c, at(TEETER_GAIN));
    let force = rdf(c, at(TEETER_FORCE));
    let mut push = gain * force;
    if gain.lt(FpuF32::ZERO) {
        push = -push;
    }

    let rest = rdf(c, at(TEETER_REST));
    let stiffness = rdf(c, at(TEETER_STIFFNESS));
    let pos = FpuF32(read_anim_node(c, anim, |a| a.curr_time.to_bits()));
    let damping = rdf(c, at(TEETER_DAMPING));
    let vel = rdf(c, at(TEETER_VEL));
    let max_step = rdf(c, at(TEETER_MAX_STEP));
    let mut step = vel * dt;
    let spring = (-stiffness) * (pos - rest);
    let drag = (-damping) * vel;
    let accel = (spring + push) + drag;
    if max_step.lt(step.abs()) {
        step = if step.lt(FpuF32::ZERO) {
            -max_step
        } else {
            max_step
        };
    }
    wrf(c, at(TEETER_STEP), step);

    let min = rdf(c, at(TEETER_MIN));
    let new_pos = pos + step;
    let new_vel = vel + accel * dt;
    with_anim_node(c, anim, |a| {
        a.curr_time = f32::from_bits(new_pos.0);
        a.frame_end = f32::from_bits(new_pos.0);
    });
    wrf(c, at(TEETER_VEL), new_vel);

    // Past an end: the position is clamped to it, the velocity bounces or stops.
    let end = if new_pos.lt(min) {
        Some((min, GP_STOP_AT_MIN))
    } else {
        let max = rdf(c, at(TEETER_MAX));
        max.lt(new_pos).then_some((max, GP_STOP_AT_MAX))
    };
    let mut pos = new_pos;
    if let Some((limit, stop_at)) = end {
        let stop = gp_float(c, stop_at);
        with_anim_node(c, anim, |a| a.curr_time = f32::from_bits(limit.0));
        pos = limit;
        if stop.lt(new_vel.abs()) {
            let bounce = rdf(c, at(TEETER_BOUNCE));
            wrf(c, at(TEETER_VEL), new_vel * bounce);
        } else {
            wr32(c, at(TEETER_STEP), 0);
            wr32(c, at(TEETER_VEL), 0);
        }
    }

    wr32(c, at(TEETER_FORCE), 0);
    with_anim_node(c, anim, |a| a.cache_time = f32::from_bits(pos.0));
    let fired = gcall64(c, FIRE_END_SCRIPT, [sx(anim), 0, 0, 0])?;
    if fired == 0 {
        return Ok(0);
    }
    let node = at(TEETER_NODE);
    let flags = node_flags(c, node) | FLAG_FIRED;
    set_node_flags(c, node, flags);
    Ok(1)
}

// --- Adapters. -------------------------------------------------------------------------------

fn a_nash_find_closest_contact(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = nash_find_closest_contact(c, arg64(c, 0), arg64(c, 1), arg(c, 2), arg64(c, 3));
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_anim_teeter_v15(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_teeter_v15(c, arg(c, 0));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// Nash_FindClosestContact called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_nash_find_closest_contact(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00336850;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_nash_find_closest_contact)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = nash_find_closest_contact(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            x2,
            ssx3_ee_rt::cpu::sx(x3),
        );
        if let Ok(v) = r {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0033_6850,
        a_nash_find_closest_contact,
        "Nash_FindClosestContact",
    ),
    (0x0034_2358, a_anim_teeter_v15, "AnimTeeter_v15"),
];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, SP as STACK, elf_image, fill, fresh};

    const SEEDS: u32 = 300;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x8110;
    const MAGIC: u32 = 0x5e0a_0011;
    const SALT: u64 = MAGIC as u64;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the fake call counter, the call
    // index that unwinds (none: all ones), the effect switches of the fakes, the number of hits
    // the volume fake writes, the cell the wrappers store the result in, the teeter state's
    // address and the frame time for the fakes, the two whole answers (the hit count, the end
    // script's), the words the effects write (16) and the journal: one 0x80-byte record per fake
    // call (the id, the eight argument registers `a0..a3`, `t0..t3` whole at +0x08, the words
    // the fake looked at from +0x48).
    const COUNTER: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const MUTATE: u32 = DATA + 0x1_0008;
    const WRITTEN: u32 = DATA + 0x1_000c;
    const RESULT: u32 = DATA + 0x1_0010;
    const SELF: u32 = DATA + 0x1_0014;
    const FRAME_TIME: u32 = DATA + 0x1_0018;
    const ANS: u32 = DATA + 0x1_0020;
    const MUT_WORDS: u32 = DATA + 0x1_0040;
    const JOURNAL: u32 = DATA + 0x1_0100;
    /// The effect switches: the volume fake swaps the query's vtable; the reference fakes
    /// change the first hit's parameter and the first object's id; the frame time fake changes
    /// the teeter state; the end script fake changes the flags.
    const MUT_VTABLE: u32 = 1;
    const MUT_DIST: u32 = 2;
    const MUT_ID: u32 = 4;
    const MUT_FIELDS: u32 = 8;
    const MUT_FLAGS: u32 = 16;

    // Fixture data: the scripted hits the volume fake copies, the output, four objects and four
    // instances, the grid, the two vtables of the query, the query, the teeter state.
    const HITS_SRC: u32 = DATA + 0x2_0000;
    const OUT: u32 = DATA + 0x2_3000;
    const OBJS: u32 = DATA + 0x2_4000;
    const INSTS: u32 = DATA + 0x2_5000;
    const GRID: u32 = DATA + 0x2_6000;
    const TEETER: u32 = DATA + 0x2_8000;
    const VT_A: u32 = DATA + 0x2_c000;
    const VT_B: u32 = DATA + 0x2_c100;
    const QUERY: u32 = DATA + 0x3_0000;

    /// The real slot-3 implementations the query's vtables point at: `CollSegment_GetDiameter`
    /// (`f0 = *(a0 + 0xa0)`) and `CollSphere_GetDiameter` (-1.0 when `*a0` is zero, else twice
    /// `*(a0 + 0x70)`); neither reads an argument register but `a0`.
    const REF_LINE: u32 = 0x0034_0a10;
    const REF_SPHERE: u32 = 0x0034_0a18;

    /// Object and instance ids: equal ones, the top bit (the compares are unsigned), all ones.
    const IDS: [u32; 6] = [0, 1, 2, 3, 0x8000_0000, 0xffff_ffff];
    /// The `this` adjustments of the vtable slots (halfwords, some negative).
    const DELTAS: [i32; 7] = [0, 0x10, -0x10, 0x100, -0x100, 0x7ff0, -0x8000];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_f(c: &mut Cpu, a: u32, x: f32) {
        c.bus.write32(a, x.to_bits());
    }

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    // The upper half of a register word: random on one seed in four (a word the old body only
    // uses as an address has no upper half to carry), else 0.
    fn high(r: &mut Rng) -> u64 {
        if r.next_u32() % 4 == 0 {
            (r.next_u32() as u64) << 32
        } else {
            0
        }
    }

    // A float's bits: one of `of`, one time in eight an edge case (zeros, denormals, the
    // exponent 255, ...).
    fn fl(r: &mut Rng, of: &[f32]) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            pick(r, of).to_bits()
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). -----------------

    // One journal record: the fake's id, the argument registers its real callee reads (the
    // first `a` of `a0..a3`, the first `t` of `t0..t3`, whole 64 bits; the others are not
    // recorded: a stale register the callee never reads may differ) and the words the fake
    // looked at; the call's number. The two sides must write the same record.
    /// A register value, or one token for a pointer into the frames below the fixture's `sp`
    /// (the two sides lay them out differently), as [`fakes::boundary`] counts them.
    fn token(v: u64) -> u64 {
        crate::difftest::vectors::value_or_stack(v, &(STACK - 0x4000..STACK))
    }

    fn journal(c: &mut Cpu, id: u64, a: usize, t: usize, seen: &[u32]) -> u32 {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n.wrapping_add(1));
        let at = JOURNAL + 0x80 * (n % 16);
        put64(c, at, id);
        for i in 0..8 {
            let (reg, read) = if i < 4 {
                (A0 + i, i < a)
            } else {
                (T0 + i - 4, i - 4 < t)
            };
            let v = if read { token(c.g[reg][0]) } else { 0 };
            put64(c, at + 8 + 8 * i as u32, v);
        }
        for i in 0..14 {
            let w = seen.get(i).copied().unwrap_or(0);
            put32(c, at + 0x48 + 4 * i as u32, w);
        }
        n
    }

    // Return the answer `v` (all of `v0`, if any), or unwind when this is the call the fixture
    // picked.
    fn finish(c: &mut Cpu, n: u32, v: Option<u64>) {
        if let Some(v) = v {
            c.g[V0][0] = v;
        }
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | (n << 4)
        } else {
            c.g[RA][0] as u32
        };
    }

    // `Nash_CollideVolume` (reads `a0..a3` and `t0`): the scripted hits are written to `a2`
    // (a callee that writes memory the caller reads again), the query's vtable may change, and
    // the whole `v0` is the scripted count.
    fn body_collide(c: &mut Cpu) {
        let n = journal(c, 1, 4, 1, &[]);
        let out = c.g[A2][0] as u32;
        for i in 0..c.bus.read32(WRITTEN) * 0x20 {
            let w = c.bus.read32(HITS_SRC + 4 * i);
            put32(c, out.wrapping_add(4 * i), w);
        }
        if c.bus.read32(MUTATE) & MUT_VTABLE != 0 {
            put32(c, QUERY + QUERY_VTABLE, VT_B);
        }
        let v = c.bus.read64(ANS);
        finish(c, n, Some(v));
    }

    // What the query's reference implementations may change (they see the hit buffer at `sp`:
    // both bodies lend it there): the first hit's parameter and the first object's id.
    fn change_hits(c: &mut Cpu) {
        let m = c.bus.read32(MUTATE);
        if m & MUT_DIST != 0 {
            let buf = c.g[SP][0] as u32;
            let w = c.bus.read32(MUT_WORDS);
            put32(c, buf.wrapping_add(HIT_DIST), w);
        }
        if m & MUT_ID != 0 {
            let w = c.bus.read32(MUT_WORDS + 4);
            put32(c, OBJS + OBJECT_ID, w);
        }
    }

    // `CollSegment_GetDiameter` (reads `a0`): `f0 = *(a0 + 0xa0)`.
    fn body_ref_line(c: &mut Cpu) {
        let n = journal(c, 2, 1, 0, &[]);
        change_hits(c);
        let a0 = c.g[A0][0] as u32;
        c.f[0] = c.bus.read32(a0.wrapping_add(0xa0));
        finish(c, n, None);
    }

    // `CollSphere_GetDiameter` (reads `a0`): -1.0 when `*a0` is zero, else twice `*(a0 + 0x70)`.
    fn body_ref_sphere(c: &mut Cpu) {
        let n = journal(c, 3, 1, 0, &[]);
        change_hits(c);
        let a0 = c.g[A0][0] as u32;
        c.f[0] = if c.bus.read32(a0) == 0 {
            NO_CONTACT.0
        } else {
            let half = FpuF32(c.bus.read32(a0.wrapping_add(0x70)));
            (half + half).0
        };
        finish(c, n, None);
    }

    // `World_GetFrameTime` (reads no register): the scripted frame time in `f0`, and the
    // teeter's state may change (the old body reads its fields after the call). The journal
    // keeps the position and the previous position as the call sees them.
    fn body_frame_time(c: &mut Cpu) {
        let s = c.bus.read32(SELF);
        let seen = [c.bus.read32(s + TEETER_POS), c.bus.read32(s + TEETER_PREV)];
        let n = journal(c, 4, 0, 0, &seen);
        if c.bus.read32(MUTATE) & MUT_FIELDS != 0 {
            let fields = [
                TEETER_FORCE,
                TEETER_GAIN,
                TEETER_BOUNCE,
                TEETER_MIN,
                TEETER_MAX,
                TEETER_MAX_STEP,
                TEETER_DAMPING,
                TEETER_STIFFNESS,
                TEETER_REST,
                TEETER_VEL,
                TEETER_POS,
            ];
            for (i, off) in fields.into_iter().enumerate() {
                let w = c.bus.read32(MUT_WORDS + 4 * i as u32);
                put32(c, s + off, w);
            }
        }
        c.f[0] = c.bus.read32(FRAME_TIME);
        finish(c, n, None);
    }

    // `AnimObject_FireEndScript` (reads `a0`): the scripted whole `v0`; the journal keeps the
    // state words the call sees (all the writes before it must be done), and the flags may
    // change (the old body reads them after the call).
    fn body_fire(c: &mut Cpu) {
        let s = c.bus.read32(SELF);
        let seen = [
            c.bus.read32(s + TEETER_FORCE),
            c.bus.read32(s + TEETER_STEP),
            c.bus.read32(s + TEETER_VEL),
            c.bus.read32(s + TEETER_POS),
            c.bus.read32(s + TEETER_POS_OUT),
            c.bus.read32(s + TEETER_PREV),
            c.bus.read32(s + TEETER_POS_COPY),
        ];
        let n = journal(c, 5, 1, 0, &seen);
        if c.bus.read32(MUTATE) & MUT_FLAGS != 0 {
            let w = c.bus.read32(MUT_WORDS + 0x30) as u16;
            c.bus.write16(s + TEETER_FLAGS, w);
        }
        let v = c.bus.read64(ANS + 8);
        finish(c, n, Some(v));
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name));
                    }
                    $body(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_collide body_collide s11 OVERRIDE_00335D78 f_00335d78__generated;
        fake_ref_line body_ref_line s11 OVERRIDE_00340A10 f_00340a10__generated;
        fake_ref_sphere body_ref_sphere s11 OVERRIDE_00340A18 f_00340a18__generated;
        fake_frame_time body_frame_time s09 OVERRIDE_002D1C70 f_002d1c70__generated;
        fake_fire body_fire s11 OVERRIDE_0034EBA0 f_0034eba0__generated;
    }

    // A scrambled machine at `entry` (the game image for the `.sdata`), the fakes armed, the
    // bookkeeping cleared; on one seed in seven the fake call numbered `(seed / 7) % calls`
    // unwinds (`calls`: the most fake calls the function makes).
    fn prepare(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
        c.pc = entry;
        elf_image(c);
        arm(c);
        for cell in [COUNTER, MUTATE, WRITTEN] {
            put32(c, cell, 0);
        }
        let unwind = if seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, unwind);
        r
    }

    fn run(typed: fn(&mut Cpu), entry: u32, calls: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = prepare(c, seed, entry, calls);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            // The whole stack window: the hit array lent below `sp` (0x2000 bytes) reaches past
            // the 0x1000 bytes the harness skips, at another address than the old frame's.
            &[STACK - 0x4000..STACK],
        );
    }

    // The result goes to RAM (the oracle compares RAM, not registers) when the function came
    // back (an unwound call leaves no result).
    macro_rules! wrapped_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                if c.pc == ra {
                    let v = c.f[0];
                    c.bus.write32(RESULT, v);
                }
            }
        };
    }

    macro_rules! wrapped_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                if c.pc == ra {
                    let v = c.g[V0][0];
                    c.bus.write64(RESULT, v);
                }
            }
        };
    }

    wrapped_f0!(new_nash, a_nash_find_closest_contact);
    wrapped_v0!(new_teeter, a_anim_teeter_v15);

    // --- Nash_FindClosestContact. ------------------------------------------------------------

    // The hit count (the volume fake's whole `v0`) by `seed % 8`: none (the old body returns
    // -1.0 and copies nothing; hits are written anyway), one, a negative count (top bit, all
    // ones, only the high word: the old loop does not run and the stale first hit is copied;
    // zero to two hits written), two, the full 64 and a random 2..=64. Per seed, at random:
    // the distances (random, a pool around the reference so that many tie, one value for all, edge
    // floats with duplicates: zeros, denormals, the exponent 255), the hits' objects (none,
    // all, mixed) and instances with ids from a small pool (equal ids, the top bit, all ones),
    // the query's vtable (the line or the sphere implementation, `this` adjustments positive and
    // negative, the sphere active or not), the effects (the volume fake swaps the vtable, the
    // reference fake changes the first hit's parameter and the first object's id: the old body
    // reads them after the calls), `out` (aligned, unaligned, at quadword offsets;
    // it cannot overlap the lent hit array), `a0`..`a3` with high words (`a3` whole reaches `t0`).
    // One seed in seven unwinds the volume call or the reference call.
    #[test]
    fn nash_find_closest_contact_boundary() {
        run(new_nash, 0x0033_6850, 2, &|c, r, seed| {
            let line_ref = pick(r, &[0.0f32, 1.0, 3.5, -2.0, 100.0]);
            let half = pick(r, &[0.0f32, 0.25, 0.5, 1.0, 2.0, 3.0]);
            let active = if r.next_u32() % 4 == 0 {
                0
            } else {
                pick(r, &[1u32, 0x8000_0000, 0xffff_ffff])
            };

            fill(c, r, OBJS, 0x100);
            fill(c, r, INSTS, 0x200);
            for k in 0..4 {
                let (object, instance) = (pick(r, &IDS), pick(r, &IDS));
                put32(c, OBJS + 0x100 * k + OBJECT_ID, object);
                put32(c, INSTS + 0x200 * k + INSTANCE_ID, instance);
            }

            fill(c, r, QUERY, 0x40);
            let mut adjusted = [0u32; 2];
            for (k, (vt, target)) in [(VT_A, REF_LINE), (VT_B, REF_SPHERE)]
                .into_iter()
                .enumerate()
            {
                fill(c, r, vt, 0x20);
                let delta = pick(r, &DELTAS);
                c.bus.write16(vt + REF_PARAM_SLOT, delta as u16);
                put32(c, vt + REF_PARAM_SLOT + 4, target);
                adjusted[k] = QUERY.wrapping_add(delta as u32);
            }
            put_f(c, adjusted[0] + 0xa0, line_ref);
            put32(c, adjusted[1], active);
            put_f(c, adjusted[1] + 0x70, half);
            let vtable = if r.next_u32() % 2 == 0 { VT_A } else { VT_B };
            put32(c, QUERY + QUERY_VTABLE, vtable);

            let (count, written) = match seed % 8 {
                0 => (0, 1 + r.next_u32() % 3),
                1 => (1, 1),
                2 => (
                    pick(
                        r,
                        &[u64::MAX, sx(0x8000_0000), 1 << 63, 0xffff_ffff_0000_0000],
                    ),
                    r.next_u32() % 3,
                ),
                3 => (2, 2),
                4 => (64, 64),
                _ => {
                    let n = 2 + r.next_u32() % 63;
                    (n as u64, n)
                }
            };
            put64(c, ANS, count);
            put32(c, WRITTEN, written);

            let style = r.next_u32() % 4;
            let objects = r.next_u32() % 3;
            let one = r.f32(10.0);
            let flat = [r.edge_f32(), r.edge_f32(), r.edge_f32()];
            for i in 0..written {
                let hit = HITS_SRC + 0x80 * i;
                fill(c, r, hit, 0x20);
                let gap = pick(r, &[0.0f32, 0.5, 1.0, 2.0]);
                let sign = pick(r, &[1.0f32, -1.0]);
                let dist = match style {
                    0 => r.f32(10.0),
                    1 => (line_ref + sign * gap).to_bits(),
                    2 => one,
                    _ => pick(r, &flat),
                };
                let object = OBJS + 0x100 * (r.next_u32() % 4);
                let object = match objects {
                    0 => 0,
                    1 => object,
                    _ => pick(r, &[0, object]),
                };
                put32(c, hit + HIT_DIST, dist);
                put32(c, hit + HIT_OBJECT, object);
                put32(c, hit + HIT_INSTANCE, INSTS + 0x200 * (r.next_u32() % 4));
            }

            let mut mutate = 0;
            if r.next_u32() % 3 == 0 {
                mutate |= MUT_VTABLE;
            }
            if r.next_u32() % 3 == 0 {
                mutate |= MUT_DIST;
            }
            if r.next_u32() % 4 == 0 {
                mutate |= MUT_ID;
            }
            put32(c, MUTATE, mutate);
            let gap = pick(r, &[0.0f32, 0.5, 1.0, 2.0]);
            put_f(c, MUT_WORDS, line_ref + gap);
            put32(c, MUT_WORDS + 4, pick(r, &IDS));

            fill(c, r, OUT, 0x80);
            let out = match r.next_u32() % 6 {
                0 | 1 => OUT,
                2 => OUT + 4,
                3 => OUT + 0xc,
                4 => OUT + 0x10 * (1 + r.next_u32() % 8),
                _ => OUT + 0x30,
            };
            let junk = word64(r);
            let hint = pick(
                r,
                &[
                    0u64,
                    1,
                    0x8000_0000,
                    sx(0x8000_0000),
                    u64::MAX,
                    0x1_0000_0000,
                    junk,
                ],
            );
            c.g[A0][0] = GRID as u64 | high(r);
            c.g[A1][0] = QUERY as u64 | high(r);
            c.g[A2][0] = out as u64 | high(r);
            c.g[A3][0] = hint;
        });
    }

    // A hit count above the buffer (the old loop would read past the array, or never end for a
    // count with high bits): the typed body stops the machine with a message.
    #[test]
    fn nash_find_closest_contact_overfull_halts() {
        for count in [65u64, 0x7fff_ffff, 0x1_0000_0000, 0x7fff_ffff_ffff_ffff] {
            let mut c = fresh();
            prepare(&mut c, 0, 0x0033_6850, 2);
            put64(&mut c, ANS, count);
            put32(&mut c, WRITTEN, 0);
            c.hooks.fatal = |c, _, _| c.cop0[0] = 0xdead;
            let r = super::nash_find_closest_contact(&mut c, GRID as u64, QUERY as u64, OUT, 0);
            assert!(r.is_err());
            assert_eq!(c.cop0[0], 0xdead);
        }
    }

    // --- AnimTeeter_v15. ---------------------------------------------------------------------

    // The position by `seed % 6`: below the minimum, above the maximum, in between, exactly the
    // minimum or the maximum with a zero velocity (the end compares meet equal operands), random.
    // Per seed, at random: the gain's sign (and zeros), the force, the rest, stiffness, damping,
    // velocity, a maximum step that clamps (either sign of the step; zero or negative maxima) or
    // not, the bounce, the stop speeds in `.sdata` (zero: always bounces; 1000: always stops),
    // the frame time (zero and negative too), maxima below the minima, edge floats; the frame
    // time fake changes the state (the old body reads the fields after the call, the old
    // position before it), the end script answers zero, nonzero, nonzero only in its high word
    // or all ones and may change the flags (read after the call). The journal holds the state
    // words as the end script sees them. One seed in seven unwinds the frame time call or the end
    // script call. `a0` carries a high word.
    #[test]
    fn anim_teeter_v15_boundary() {
        run(new_teeter, 0x0034_2358, 2, &|c, r, seed| {
            fill(c, r, TEETER, 0x20);
            put32(c, SELF, TEETER);
            let min = pick(r, &[-1.0f32, -0.5, 0.0, -10.0, 3.0]);
            let width = pick(r, &[0.0f32, 0.5, 2.0, 10.0, -1.0]);
            let max = min + width;
            let pos = match seed % 6 {
                0 => min - pick(r, &[0.5f32, 2.0, 20.0]),
                1 => max + pick(r, &[0.5f32, 2.0, 20.0]),
                2 => (min + max) / 2.0,
                3 => min,
                4 => max,
                _ => f32::from_bits(r.f32(5.0)),
            };
            let still = matches!(seed % 6, 3 | 4);
            let vels = [0.0f32, 0.5, -0.5, 2.0, -2.0, 10.0, -10.0, 100.0];
            let vel = if still { 0 } else { fl(r, &vels) };
            let fields = [
                (TEETER_FORCE, fl(r, &[0.0, 1.0, -3.0, 0.25, 10.0])),
                (TEETER_GAIN, fl(r, &[1.0, -1.0, 0.0, -0.0, 0.5, -2.0])),
                (TEETER_BOUNCE, fl(r, &[0.5, -0.5, 0.0, 1.0])),
                (TEETER_MIN, fl(r, &[min])),
                (TEETER_MAX, fl(r, &[max])),
                (TEETER_MAX_STEP, fl(r, &[0.0, 0.01, 0.1, 1.0, 100.0, -0.5])),
                (TEETER_DAMPING, fl(r, &[0.0, 0.1, 1.0, 5.0])),
                (TEETER_STIFFNESS, fl(r, &[0.0, 1.0, 10.0, 100.0])),
                (TEETER_REST, fl(r, &[0.0, 0.5, -0.5, 1.0])),
                (TEETER_VEL, vel),
                (TEETER_POS, pos.to_bits()),
            ];
            for (off, bits) in fields {
                put32(c, TEETER + off, bits);
            }
            let stops = [0.0f32, 0.1, 1.0, 5.0, 1000.0];
            let (stop_min, stop_max) = (fl(r, &stops), fl(r, &stops));
            put32(c, GP_BASE - GP_STOP_AT_MIN, stop_min);
            put32(c, GP_BASE - GP_STOP_AT_MAX, stop_max);
            let dt = fl(r, &[1.0 / 60.0, 1.0 / 30.0, 0.25, 0.0, 1.0, -1.0 / 60.0]);
            put32(c, FRAME_TIME, dt);

            let mut mutate = 0;
            if r.next_u32() % 4 == 0 {
                mutate |= MUT_FIELDS;
                for i in 0..11 {
                    let w = r.f32(3.0);
                    put32(c, MUT_WORDS + 4 * i, w);
                }
            }
            if r.next_u32() % 3 == 0 {
                mutate |= MUT_FLAGS;
                let w = r.next_u32();
                put32(c, MUT_WORDS + 0x30, w);
            }
            put32(c, MUTATE, mutate);
            let junk = word64(r);
            let fired = pick(
                r,
                &[0u64, 0, 1, 1, 0x1_0000_0000, 0xffff_ffff, u64::MAX, junk],
            );
            put64(c, ANS + 8, fired);
            c.g[A0][0] = TEETER as u64 | high(r);
        });
    }
}
