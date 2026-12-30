//! Native versions of the callees the n8 dropped-argument audit of the AI crate read
//! (`docs/porting/ai-dropped-args.tsv`, callees from 0x00310000): `AnimController_PlayAnim` and
//! `AnimSequence_SetTrackTime`. Their old bodies were register-level (`dispatch.rs`, `anim.rs`).
//!
//! The controller and its sequences stay in guest RAM where the register-level code still
//! reads them, through named offsets: the controller keeps its six `{count, head}` sequence
//! lists behind `+0x50`, its method table at `+0x58` and one result word per layer at
//! `+4 * layer`; a sequence has three 0x1c-byte tracks from `+0` (time at `+0x8`) and a dirty
//! flag at `+0xc4`.
//!
//! Calls into code that is still register-level (`AnimTable_GetEntry`,
//! `AnimController_PlayAnimImpl`, the controller's method table) stay `gcall` / `gvcall` by
//! address; float arguments of those calls are set where the old body set them.
//!
//! Not reproduced on purpose: cycle charges, stack frames, the saved registers, the `LO` / `HI`
//! the track index multiply leaves, and the scratch values the old bodies left in registers.
//! The call into the controller's method table (slot 4, the current-animation query) passes the
//! animation only: its one live implementation (`RiderAnim_v04`, the table of `RiderAnim_ctor`)
//! reads `this` and the animation, and the base table holds `__pure_virtual` there.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};

/// `GetAnimTableEntry` (in `ssx3-game-ai`, which depends on this crate).
const GET_ANIM_TABLE_ENTRY: u32 = 0x0031_15c8;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{
    NUM_GAME_ANIMS, read_anim, read_game_anim_map, with_anim, with_sequence,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

/// `AnimController_PlayAnimImpl(this, list, anim, clip)` with the blend in `f12`, the flags in
/// `t0` and the layer's user word in `t1`.
const PLAY_ANIM_IMPL: u32 = 0x0031_1f00;

const GP: u32 = 0x004a_30f0;
/// `u32**` (`gp + 0xd8c`): per layer a table whose word at `+0x1030 + 4 * anim` packs an
/// animation's clip and bank.
const LAYER_TABLES: u32 = GP + 0xd8c;
/// The user word of each layer (one word per layer).
const LAYER_USER_TABLE: u32 = 0x0049_0000 - 0x27f8;

// The controller (`AnimController`).
const AC_VTABLE: u32 = 0x58;
/// The method-table slot of the current-animation query (`+0x20`).
const AC_SLOT_CURRENT_ANIM: u32 = 4;
/// What the current-animation query answers when the layer plays nothing.
const NO_ANIM: u32 = 0x207;
/// What `PlayAnim` answers then.
const EMPTY_LAYER: u32 = 0x1b6;

// An anim table entry.
const ENTRY_LAYER: u32 = 0xc;
const ENTRY_BLEND_TIME: u32 = 0x10;

// A sequence (`AnimSequence`): the track stride and the time's offset in it, for a track
// index outside the three tracks.
const SEQ_TRACK_SIZE: u32 = 0x1c;
const TRACK_TIME: u32 = 0x8;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn set_t(c: &mut Cpu, i: usize, v: u32) {
    c.g[[T0, T1, T2, T3][i]][0] = sx(v);
}

/// `current_anim_id[layer] = id`; the words after the six (`is_flipped`, `frame_rate_factor`) are
/// what an out-of-range layer lands on.
fn set_layer_anim(c: &mut Cpu, this: u32, layer: u32, id: u32) {
    match layer {
        0..=5 => with_anim(c, this, |a| a.current_anim_id[layer as usize] = id as i32),
        6 => with_anim(c, this, |a| a.is_flipped = id as i32),
        7 => with_anim(c, this, |a| a.frame_rate_factor = f32::from_bits(id)),
        _ => wr32(c, this.wrapping_add(layer.wrapping_shl(2)), id),
    }
}

/// `int AnimController_PlayAnim(AnimController* this, int anim, int flags, float blend)`
/// (0x3128e8): the layer the method table's current-animation query answers for `anim` (0x207:
/// none, answers 0x1b6 without playing); a negative `blend` takes the anim table entry's blend
/// time; starts it with `PlayAnimImpl` on the list of the entry's layer (the packed clip word of
/// the layer table, the flags, the layer's user word) and stores the result at `this + 4 *
/// layer` of the entry.
pub fn anim_controller_play_anim(
    c: &mut Cpu,
    this: u32,
    anim: u32,
    flags: u32,
    blend: FpuF32,
) -> R<u32> {
    let cur = gvcall(c, this, AC_VTABLE, AC_SLOT_CURRENT_ANIM, &[anim])?;
    if cur == NO_ANIM {
        return Ok(EMPTY_LAYER);
    }
    let mut blend = blend;
    if blend.lt(FpuF32::ZERO) {
        let entry = gcall(c, GET_ANIM_TABLE_ENTRY, [anim])?;
        blend = FpuF32(rd32(c, entry.wrapping_add(ENTRY_BLEND_TIME)));
    }
    let tables = rd32(c, LAYER_TABLES);
    let packed = if (cur as usize) < NUM_GAME_ANIMS {
        read_game_anim_map(c, tables, |m| m.map[cur as usize])
    } else {
        rd32(
            c,
            tables
                .wrapping_add(cur.wrapping_shl(2))
                .wrapping_add(0x1030),
        )
    };
    let entry = gcall(c, GET_ANIM_TABLE_ENTRY, [anim])?;
    let layer = rd32(c, entry.wrapping_add(ENTRY_LAYER));
    let lists = read_anim(c, this, |a| a.sequencer);
    let user = rd32(c, LAYER_USER_TABLE.wrapping_add(layer.wrapping_shl(2)));
    c.f[12] = blend.0;
    set_t(c, 0, flags);
    set_t(c, 1, user);
    let r = gcall(
        c,
        PLAY_ANIM_IMPL,
        [
            this,
            lists.wrapping_add(layer.wrapping_shl(3)),
            anim,
            packed,
        ],
    )?;
    set_layer_anim(c, this, layer, r);
    Ok(r)
}

/// `void AnimSequence_SetTrackTime(AnimSequence* seq, int track, float time)` (0x313cf0): the
/// track's playback time, and the sequence's dirty flag.
pub fn anim_sequence_set_track_time(c: &mut Cpu, seq: u32, track: u32, time: FpuF32) {
    match track {
        0..=2 => with_sequence(c, seq, |s| {
            s.sub_anims[track as usize].time = time.to_f32();
            s.check_triggers_at_current_frame = 1;
        }),
        // Past the three tracks: the word after them (`unk_058[1]`), or outside the object.
        3 => with_sequence(c, seq, |s| {
            s.unk_058[1] = time.0;
            s.check_triggers_at_current_frame = 1;
        }),
        _ => {
            let at = seq.wrapping_add(track.wrapping_mul(SEQ_TRACK_SIZE));
            wr32(c, at.wrapping_add(TRACK_TIME), time.0);
            with_sequence(c, seq, |s| s.check_triggers_at_current_frame = 1);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound) and leave the integer result.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_anim_controller_play_anim(c: &mut Cpu) {
    adapt(c, e_anim_controller_play_anim)
}

fn e_anim_controller_play_anim(c: &mut Cpu, a: &Args) -> Done {
    let blend = a.f(0);
    Ok(Out::word(anim_controller_play_anim(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        blend,
    )?))
}

fn a_anim_sequence_set_track_time(c: &mut Cpu) {
    adapt(c, e_anim_sequence_set_track_time)
}

fn e_anim_sequence_set_track_time(c: &mut Cpu, a: &Args) -> Done {
    let time = a.f(0);
    anim_sequence_set_track_time(c, a.w(0), a.w(1), time);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AnimController_PlayAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_play_anim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003128e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_play_anim)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let blend = ssx3_game_base::ps2f::FpuF32(f0);
        let r = anim_controller_play_anim(c, x0, x1, x2, blend);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_SetTrackTime called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_sequence_set_track_time(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313cf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_sequence_set_track_time)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let time = ssx3_game_base::ps2f::FpuF32(f0);
        anim_sequence_set_track_time(c, x0, x1, time);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_28e8,
        a_anim_controller_play_anim,
        "AnimController_PlayAnim",
    ),
    (
        0x0031_3cf0,
        a_anim_sequence_set_track_time,
        "AnimSequence_SetTrackTime",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const SEEDS: u32 = 200;
    /// The controller's sequencer block pointer.
    const AC_LISTS: u32 = 0x50;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x7f8;
    const MAGIC: u32 = 0x4e38_4101;
    /// Where the wrapper stores `v0`, and what the faked callees record and answer.
    const RES: u32 = DATA + 0x3_0000;
    const VANS: u32 = DATA + 0x3_0004;
    const ANS_IMPL: u32 = DATA + 0x3_0008;
    const REC_T0: u32 = DATA + 0x3_000c;
    const REC_T1: u32 = DATA + 0x3_0010;
    const REC_COUNT: u32 = DATA + 0x3_0014;
    /// The controller, its method table, the six lists, the layer table, the table entries.
    const SELF: u32 = DATA + 0x3_0100;
    const VT: u32 = DATA + 0x3_0300;
    const LISTS: u32 = DATA + 0x3_0400;
    const TABLE: u32 = DATA + 0x3_1000;
    const ENTRIES: u32 = DATA + 0x3_2000;
    /// A sequence with room for tracks before and after it.
    const SEQ: u32 = DATA + 0x3_3000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// The controller's method-table call (target `FAKE`) answers the word at `VANS`; the rest
    /// maps as the kernel boundary does.
    fn vmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] == fakes::FAKE as u64 {
            return Map::AsWith(*r, c.bus.read32(VANS) as i32 as i64 as u64);
        }
        fakes::kernel_map(c, r)
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Fake callees, gated by `GATE`: the real bodies run when it is off. `PlayAnimImpl`
    /// records `t0` and `t1` (the oracle compares only `a0`..`a3`, `f12` and `f13`).
    fn fake_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.g[A0][0] as u32 & 7;
        answer(c, ENTRIES + 0x40 * n);
    }

    fn fake_impl(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let t0 = c.g[T0][0] as u32;
        let t1 = c.g[T1][0] as u32;
        let n = c.bus.read32(REC_COUNT);
        c.bus.write32(REC_T0 + 8 * n, t0);
        c.bus.write32(REC_T1 + 8 * n, t1);
        c.bus.write32(REC_COUNT, n + 1);
        let v = c.bus.read32(ANS_IMPL);
        answer(c, v);
    }

    /// Hook the fakes into the override slots (once per process) and open the gate for this
    /// machine.
    fn arm(c: &mut Cpu) {
        hook(0x0031_15c8, fake_entry);
        hook(0x0031_1f00, fake_impl);
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// The query answers 0x207 (nothing: 0x1b6 and no further call), or a random anim index
    /// whose packed word is in the layer table; `blend` negative (the entry's blend time and a
    /// second table lookup), zero, denormal and positive edges; layers 0..8 from the entry (the
    /// user word per layer and the list stride); a random result of `PlayAnimImpl`; the flags
    /// and the user word reach `PlayAnimImpl` in `t0` and `t1`.
    #[test]
    fn anim_controller_play_anim_boundary() {
        store_v0!(t, a_anim_controller_play_anim);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0031_28e8;
                let mut r = fakes::machine(c, seed, 0x4e38_4101 ^ 0x28e8, 0);
                arm(c);
                fill(c, &mut r, SELF, 0x20);
                put32(c, SELF + AC_VTABLE, VT);
                put32(c, SELF + AC_LISTS, LISTS.wrapping_add(r.next_u32() & 0xff0));
                c.bus.write16(VT + 0x20, (r.next_u32() % 8 * 4) as u16);
                put32(c, VT + 0x24, fakes::FAKE);
                let cur = if seed % 4 == 0 {
                    NO_ANIM
                } else {
                    r.next_u32() % 16
                };
                put32(c, VANS, cur);
                put32(c, GAME_GP + 0xd8c, TABLE);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, TABLE + 0x1030 + 4 * i, w);
                }
                let rnd = r.next_u32();
                let anim = pick(&mut r, &[0, 1, 2, 5, 7, rnd, seed]);
                for e in 0..8 {
                    let layer = r.next_u32() % 8;
                    put32(c, ENTRIES + 0x40 * e + ENTRY_LAYER, layer);
                    let bt = pickf(&mut r, &[0.5, 2.0, -1.0, 0.0, 1e-40]);
                    put32(c, ENTRIES + 0x40 * e + ENTRY_BLEND_TIME, bt);
                }
                for l in 0..8 {
                    let w = r.next_u32();
                    put32(c, LAYER_USER_TABLE + 4 * l, w);
                }
                put32(c, ANS_IMPL, r.next_u32());
                put32(c, REC_COUNT, 0);
                c.f[12] = pickf(
                    &mut r,
                    &[1.5, -2.5, 0.0, -0.0, 1e-40, -1e-40, 1.0e9, -1.0, 0.25],
                );
                let rnd = r.next_u32();
                let flags = pick(&mut r, &[0, 1, 2, 0x80, rnd]);
                args(c, &[SELF, anim, flags]);
            },
            vmap,
            &[],
        );
    }

    /// Tracks 0..3 and a wrapped negative one, edge-value times (zero, denormal, negative, large),
    /// a sequence of random words around it (the dirty flag and the neighbouring tracks).
    #[test]
    fn anim_sequence_set_track_time_boundary() {
        fakes::boundary_mapped(
            a_anim_sequence_set_track_time,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0031_3cf0;
                let mut r = fakes::machine(c, seed, 0x4e38_4101 ^ 0x3cf0, 0);
                fill(c, &mut r, SEQ - 0x40, 0xa0);
                let track = pick(&mut r, &[0, 1, 2, 3, u32::MAX]);
                c.f[12] = pickf(&mut r, &[0.0, -0.0, 1e-40, -3.5, 2.25, 1.0e9]);
                args(c, &[SEQ, track]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
