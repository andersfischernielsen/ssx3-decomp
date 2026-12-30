//! The weights of an animation sequence: the fade of the whole sequence and
//! the ramps at both ends of each track's clip.

use crate::abi::{arg, farg, ret, set_fret, set_ret};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::{
    Cpu,
    cpu::reg::{GP, V0},
    funcs::GuestFn,
};
use ssx3_game_base::anim::{read_anim, read_database, read_sequence, read_source, with_sequence};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// AnimController_GetLayerAnimId called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_layer_anim_id(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_layer_anim_id)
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
        let id = layer_anim_id(c, x0, x1);
        set_ret(c, id);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_SetTrackAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_track_anim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313c50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(set_track_anim)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let gp = c.g[GP][0] as u32;
        let track = sequence_set_track_anim(c, x0, x1, x2, gp);
        set_ret(c, track);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_GetTrackBlendWeight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_track_blend_weight(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313d70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_track_blend_weight)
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
        let (sequence, index) = (x0, x1);
        let track = track_at(sequence, index);
        let weight = track_blend_weight(c, sequence, index);
        set_fret(c, weight);
        set_ret(c, track);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_UpdateWeightFade called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_weight_fade(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313800;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(update_weight_fade)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        c.g[V0][0] = sequence_update_weight_fade(c, x0, ssx3_game_base::ps2f::FpuF32(f0)) as u64;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_SetWeightFade called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_weight_fade(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313a10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(set_weight_fade)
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
        sequence_set_weight_fade(
            c,
            x0,
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_FadeOut called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fade_out(c: &mut Cpu, x0: u32, f0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313a20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fade_out)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        sequence_fade_out(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        c.g[V0][0] = 1;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_2aa0,
        get_layer_anim_id,
        "AnimController_GetLayerAnimId",
    ),
    (
        0x0031_3800,
        update_weight_fade,
        "AnimSequence_UpdateWeightFade",
    ),
    (0x0031_3a10, set_weight_fade, "AnimSequence_SetWeightFade"),
    (0x0031_3a20, fade_out, "AnimSequence_FadeOut"),
    (0x0031_3c50, set_track_anim, "AnimSequence_SetTrackAnim"),
    (
        0x0031_3d70,
        get_track_blend_weight,
        "AnimSequence_GetTrackBlendWeight",
    ),
];

// The sequence. Its tracks come first.
const WEIGHT: u32 = 0x94;
const RAMP_OUT: u32 = 0xa4;
const RAMP_IN: u32 = 0xa8;
const TRACKS_CHANGED: u32 = 0xc4;
/// `sizeof(AnimSequence)`.
const SEQUENCE_SIZE: u32 = 0xd0;

// A track.
const TRACK_SIZE: u32 = 0x1c;
const TRACK_ANIM: u32 = 0x4;
const TRACK_TIME: u32 = 0x8;
const TRACK_RATE: u32 = 0xc;
const TRACK_LENGTH: u32 = 0x10;
const TRACK_WEIGHT: u32 = 0x14;
const TRACK_ACTIVE: u32 = 0x18;
const TRACK_LOOP: u32 = 0x1c;

fn track_at(sequence: u32, index: u32) -> u32 {
    sequence.wrapping_add(index.wrapping_mul(TRACK_SIZE))
}

/// The animation playing on a layer of the controller.
fn layer_anim_id(c: &mut Cpu, controller: u32, layer: u32) -> u32 {
    if layer < 6 {
        read_anim(c, controller, |a| a.current_anim_id[layer as usize]) as u32
    } else {
        Addr(controller).off(layer << 2).read_u32(c)
    }
}

fn get_layer_anim_id(c: &mut Cpu) {
    adapt(c, get_layer_anim_id_entry)
}

fn get_layer_anim_id_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(layer_anim_id(c, a.w(0), a.w(1))))
}

/// Move the sequence's weight towards its target in proportion to the time
/// left. Returns true when a fade-out has just ended and the sequence should
/// go.
fn sequence_update_weight_fade(c: &mut Cpu, sequence: u32, dt: FpuF32) -> bool {
    let (left, target) = read_sequence(c, sequence, |s| {
        (
            FpuF32::from_f32(s.weight_timer),
            FpuF32::from_f32(s.target_weight),
        )
    });
    if left.eq_s(FpuF32::ZERO) {
        return false;
    }
    if left.le(dt) {
        return with_sequence(c, sequence, |s| {
            s.current_weight = target.to_f32();
            s.weight_timer = FpuF32::ZERO.to_f32();
            s.is_fade_out_expire != 0
        });
    }
    with_sequence(c, sequence, |s| {
        let weight = FpuF32::from_f32(s.current_weight);
        let change = dt.div(left) * (target - weight);
        s.weight_timer = (left - dt).to_f32();
        s.current_weight = (weight + change).to_f32();
    });
    false
}

fn update_weight_fade(c: &mut Cpu) {
    c.g[V0][0] = sequence_update_weight_fade(c, arg(c, 0), farg(c, 0)) as u64;
    ret(c);
}

/// Fade the sequence to `target` over `time` seconds and keep it afterwards.
fn sequence_set_weight_fade(c: &mut Cpu, sequence: u32, target: FpuF32, time: FpuF32) {
    with_sequence(c, sequence, |s| {
        s.target_weight = target.to_f32();
        s.weight_timer = time.to_f32();
        s.is_fade_out_expire = 0;
    });
}

fn set_weight_fade(c: &mut Cpu) {
    adapt(c, set_weight_fade_entry)
}

fn set_weight_fade_entry(c: &mut Cpu, a: &Args) -> Done {
    sequence_set_weight_fade(c, a.w(0), a.f(0), a.f(1));
    Ok(Out::VOID)
}

/// Fade the sequence to nothing over `time` seconds, then remove it. A fade
/// to nothing that already runs keeps the shorter time.
fn sequence_fade_out(c: &mut Cpu, sequence: u32, time: FpuF32) {
    with_sequence(c, sequence, |s| {
        let target = FpuF32::from_f32(s.target_weight);
        let left = FpuF32::from_f32(s.weight_timer);
        if !target.eq_s(FpuF32::ZERO) || left.eq_s(FpuF32::ZERO) || time.lt(left) {
            s.weight_timer = time.to_f32();
        }
        s.target_weight = 0.0;
        s.is_fade_out_expire = 1;
    });
}

fn fade_out(c: &mut Cpu) {
    sequence_fade_out(c, arg(c, 0), farg(c, 0));
    c.g[V0][0] = 1;
    ret(c);
}

/// Put an animation on a track, with the length its clip has. A track that
/// was not active starts from the beginning at full weight. Returns the
/// track.
///
/// The id holds the bank in its low byte and the clip above it. It is stored
/// before the bank is read.
fn sequence_set_track_anim(c: &mut Cpu, sequence: u32, index: u32, id: u32, gp: u32) -> u32 {
    const BANKS_GP: u32 = 0xd08;
    const FRAME_TIME_GP: u32 = 0x3224;
    const CLIP_SIZE: u32 = 0x14;
    const CLIP_FRAMES: u32 = 0xc;
    let banks = Addr(gp).off(BANKS_GP).read_u32(c);
    let frame_time = Addr(gp.wrapping_sub(FRAME_TIME_GP)).read_fpu(c);
    // The clip's length: `(frames - 1)` frame times. The id is stored before the bank is read.
    let length = |c: &mut Cpu| {
        let bank = match id & 0xff {
            b @ 0..=254 => read_database(c, banks, |d| d.data_sources[b as usize]),
            b => Addr(banks).off(4 * b).read_u32(c),
        };
        let clips = read_source(c, bank, |s| s.anims);
        let clip = Addr(clips).off(CLIP_SIZE * (id >> 8));
        let frames = clip.off(CLIP_FRAMES).read_u16(c) as i32;
        FpuF32::from_i32(frames - 1) * frame_time
    };
    let track = track_at(sequence, index);
    if index < 3 {
        let i = index as usize;
        with_sequence(c, sequence, |s| s.sub_anims[i].anim_id = id);
        let length = length(c);
        with_sequence(c, sequence, |s| {
            let t = &mut s.sub_anims[i];
            t.total_time = f32::from_bits(length.0);
            if t.is_active == 0 {
                t.time = 0.0;
                t.time_scale = 1.0;
                t.weight = 1.0;
                t.is_active = 1;
                t.kind = 0;
                s.check_triggers_at_current_frame = 1;
            }
        });
        return track;
    }
    // A track past the three: its words are the sequence's later fields (or past it), written
    // through a lend of the sequence as before.
    c.lend_span(sequence, SEQUENCE_SIZE, |c| {
        let track = Addr(track);
        track.off(TRACK_ANIM).write_u32(c, id);
        let length = length(c);
        track.off(TRACK_LENGTH).write_fpu(c, length);
        if track.off(TRACK_ACTIVE).read_u32(c) == 0 {
            track.off(TRACK_TIME).write_fpu(c, FpuF32::ZERO);
            track.off(TRACK_RATE).write_fpu(c, FpuF32::ONE);
            track.off(TRACK_WEIGHT).write_fpu(c, FpuF32::ONE);
            track.off(TRACK_ACTIVE).write_u32(c, 1);
            track.off(TRACK_LOOP).write_u32(c, 0);
            Addr(sequence).off(TRACKS_CHANGED).write_u32(c, 1);
        }
    });
    track
}

fn set_track_anim(c: &mut Cpu) {
    let gp = c.g[GP][0] as u32;
    let track = sequence_set_track_anim(c, arg(c, 0), arg(c, 1), arg(c, 2), gp);
    set_ret(c, track);
    ret(c);
}

/// The sequence's weight times the track's, limited by a ramp over the first
/// seconds of the clip and another over its last.
fn track_blend_weight(c: &mut Cpu, sequence: u32, index: u32) -> FpuF32 {
    let (time, track_weight, track_length, seq_weight, ramp_in, ramp_out) = if index < 3 {
        read_sequence(c, sequence, |s| {
            let t = &s.sub_anims[index as usize];
            (
                FpuF32::from_f32(t.time),
                FpuF32::from_f32(t.weight),
                FpuF32::from_f32(t.total_time),
                FpuF32::from_f32(s.current_weight),
                FpuF32::from_f32(s.start_fade_time),
                FpuF32::from_f32(s.end_fade_time),
            )
        })
    } else {
        // A track past the sequence's own three lies in other memory.
        let track = Addr(track_at(sequence, index));
        let sequence = Addr(sequence);
        (
            track.off(TRACK_TIME).read_fpu(c),
            track.off(TRACK_WEIGHT).read_fpu(c),
            track.off(TRACK_LENGTH).read_fpu(c),
            sequence.off(WEIGHT).read_fpu(c),
            sequence.off(RAMP_IN).read_fpu(c),
            sequence.off(RAMP_OUT).read_fpu(c),
        )
    };
    let mut weight = seq_weight * track_weight;
    if time.lt(ramp_in) {
        weight = time.div(ramp_in).min(weight);
    }
    let left = track_length - time;
    if left.lt(ramp_out) {
        weight = left.div(ramp_out).min(weight);
    }
    weight
}

fn get_track_blend_weight(c: &mut Cpu) {
    let (sequence, index) = (arg(c, 0), arg(c, 1));
    let track = track_at(sequence, index);
    let weight = track_blend_weight(c, sequence, index);
    set_fret(c, weight);
    set_ret(c, track);
    ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, Rng, fakes, fill, fresh, require_paths};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, SP};
    use std::collections::BTreeSet;

    const TARGET_WEIGHT: u32 = 0x98;
    /// Seconds left of the weight fade, zero when none runs.
    const FADE_TIME: u32 = 0x9c;
    const REMOVE_WHEN_FADED: u32 = 0xa0;
    const SEQUENCE: u32 = DATA + 0x1_0000;
    const RESULT: u32 = DATA + 0x30_0000;
    const ONE: u32 = 0x3f80_0000;

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, 0xb1e4_d000, 0);
        c.pc = entry;
        r
    }

    /// Set the low word of a register and keep the noise above it.
    fn set_low(c: &mut Cpu, reg: usize, value: u32) {
        c.g[reg][0] = (c.g[reg][0] & !0xffff_ffff) | value as u64;
    }

    fn journal(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
        c.bus.write32(RESULT + 16, c.pc);
    }

    fn journal_f0(c: &mut Cpu) {
        journal(c);
        c.bus.write32(RESULT + 20, c.f[0]);
    }

    macro_rules! boundary {
        ($typed:ident, $journal:ident, $seeds:expr, $setup:expr) => {
            fakes::boundary_mapped(
                |c| {
                    $typed(c);
                    $journal(c)
                },
                $seeds,
                $setup,
                fakes::kernel_map,
                &[],
            )
        };
    }

    /// The machine as the typed adapter leaves it.
    fn after(typed: GuestFn, setup: &dyn Fn(&mut Cpu, u32), seed: u32) -> Box<Cpu> {
        let mut c = fresh();
        setup(&mut c, seed);
        typed(&mut c);
        c
    }

    // The first layers, one before the table, and an index whose high bits
    // the shift drops.
    #[test]
    fn layer_anim_id_boundary() {
        const LAYERS: [u32; 5] = [0, 1, 15, u32::MAX, 0x4000_0002];
        const IDS: [u32; 3] = [0, 0x1234_5678, 0x8000_0001];
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x31_2aa0);
            fill(c, &mut r, SEQUENCE - 0x10, 0x20);
            let layer = LAYERS[seed as usize / 3];
            set_low(c, A0, SEQUENCE);
            set_low(c, A1, layer);
            let at = SEQUENCE.wrapping_add(layer.wrapping_mul(4));
            c.bus.write32(at, IDS[seed as usize % 3]);
        };
        boundary!(get_layer_anim_id, journal, 15, &setup);
        let ids: BTreeSet<u64> = (0..15)
            .map(|seed| after(get_layer_anim_id, &setup, seed).g[V0][0])
            .collect();
        assert_eq!(ids, BTreeSet::from([0, 0x1234_5678, 0xffff_ffff_8000_0001]));
    }

    // Each kind of time left against a step that is equal, one bit either
    // side, zero or huge, with the sequence kept and removed.
    #[test]
    fn sequence_update_weight_fade_boundary() {
        const LEFT: [u32; 8] = [
            0,
            0x8000_0000,
            1,
            0x0080_0000,
            0x3e80_0000,
            0xbf80_0000,
            0x7fc0_0000,
            0xff80_0000,
        ];
        const STEPS: u32 = 9;
        const REMOVE: [u32; 3] = [0, 1, 0x8000_0000];
        const SEEDS: u32 = LEFT.len() as u32 * STEPS * REMOVE.len() as u32;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x31_3800);
            let left = LEFT[(seed / STEPS / 3) as usize];
            set_low(c, A0, SEQUENCE);
            c.f[12] = match seed % STEPS {
                0 => left.wrapping_sub(1),
                1 => left,
                2 => left.wrapping_add(1),
                3 => 0,
                4 => 0x8000_0000,
                5 => 0x3c88_8889,
                6 => 0x7f80_0000,
                7 => 0xff80_0000,
                _ => r.edge_f32(),
            };
            for field in [WEIGHT, TARGET_WEIGHT] {
                c.bus.write32(SEQUENCE + field, r.edge_f32());
            }
            c.bus.write32(SEQUENCE + FADE_TIME, left);
            c.bus.write32(
                SEQUENCE + REMOVE_WHEN_FADED,
                REMOVE[(seed / STEPS % 3) as usize],
            );
        };
        boundary!(update_weight_fade, journal, SEEDS, &setup);
        // No fade, the end of one and a step of one.
        require_paths(SEEDS, &setup);
        // Times of 0.25: an equal step ends the fade and a smaller one does not.
        let quarter = 4 * STEPS * 3;
        let typed = update_weight_fade;
        assert_eq!(after(typed, &setup, quarter + STEPS + 1).g[V0][0], 1);
        assert_eq!(after(typed, &setup, quarter + 1).g[V0][0], 0);
        assert_eq!(after(typed, &setup, quarter + STEPS).g[V0][0], 0);
    }

    #[test]
    fn sequence_set_weight_fade_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x31_3a10);
            fill(c, &mut r, SEQUENCE + WEIGHT, 8);
            set_low(c, A0, SEQUENCE);
            if seed & 1 != 0 {
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            }
        };
        boundary!(set_weight_fade, journal, 24, &setup);
        let mut c = after(set_weight_fade, &setup, 0);
        assert_eq!(c.bus.read32(SEQUENCE + REMOVE_WHEN_FADED), 0);
    }

    // Targets and times that are and are not zero, and a new time that is
    // equal to the one left or one bit either side.
    #[test]
    fn sequence_fade_out_boundary() {
        const TARGETS: [u32; 6] = [0, 0x8000_0000, 0x007f_ffff, 0x0080_0000, ONE, 0xff80_0000];
        const LEFT: [u32; 6] = [0, 0x8000_0000, 1, 0x3e80_0000, 0xbf80_0000, 0x7fc0_0000];
        const TIMES: u32 = 6;
        const SEEDS: u32 = TIMES * (TARGETS.len() * LEFT.len()) as u32;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x31_3a20);
            fill(c, &mut r, SEQUENCE + WEIGHT, 8);
            let left = LEFT[(seed / TIMES % 6) as usize];
            set_low(c, A0, SEQUENCE);
            c.f[12] = match seed % TIMES {
                0 => left.wrapping_sub(1),
                1 => left,
                2 => left.wrapping_add(1),
                3 => 0x8000_0000,
                4 => 0x7f80_0000,
                _ => r.edge_f32(),
            };
            c.bus.write32(
                SEQUENCE + TARGET_WEIGHT,
                TARGETS[(seed / TIMES / 6) as usize],
            );
            c.bus.write32(SEQUENCE + FADE_TIME, left);
        };
        boundary!(fade_out, journal, SEEDS, &setup);
        // Another target, no fade, a longer time and a shorter one.
        require_paths(SEEDS, &setup);
    }

    const BANKS: u32 = DATA + 0x2_0000;
    const BANK: u32 = DATA + 0x3_0000;
    const CLIPS: u32 = DATA + 0x5_0000;
    const FRAME_TIME: u32 = 0x3d08_8889;

    /// Where a case of the track setter puts its tables.
    #[derive(Clone, Copy)]
    struct TrackCase {
        sequence: u32,
        index: u32,
        id: u32,
        banks: u32,
        bank: u32,
        clips: u32,
        frames: u16,
        active: u32,
        frame_time: u32,
    }

    const PLAIN: TrackCase = TrackCase {
        sequence: SEQUENCE,
        index: 1,
        id: 0x0001_2304,
        banks: BANKS,
        bank: BANK,
        clips: CLIPS,
        frames: 31,
        active: 0,
        frame_time: FRAME_TIME,
    };

    /// The clip length the generated body should compute.
    fn length(frames: i32) -> u32 {
        (FpuF32::from_i32(frames - 1) * FpuF32(FRAME_TIME)).0
    }

    #[test]
    fn sequence_set_track_anim_boundary() {
        // An id that is also a pointer to a second bank or clip table.
        const POINTER: u32 = DATA + 0x6_0010;
        const POINTED_FRAMES: u16 = 100;
        let track = track_at(PLAIN.sequence, PLAIN.index);
        let clip_of = |id: u32| 0x14 * (id >> 8) + 0xc;
        let mut cases = vec![
            // The stored id becomes the bank pointer, then the clip pointer.
            TrackCase {
                id: POINTER,
                banks: track + 4 - 4 * (POINTER & 0xff),
                ..PLAIN
            },
            TrackCase {
                id: POINTER,
                bank: track + 4 - 8,
                ..PLAIN
            },
            // The stored id becomes the frame count.
            TrackCase {
                clips: track + 4 - clip_of(PLAIN.id),
                ..PLAIN
            },
            // The bank table and the frame time are read before the id lands
            // on them.
            TrackCase {
                sequence: GAME_GP + 0xd08 - 4,
                index: 0,
                ..PLAIN
            },
            TrackCase {
                sequence: GAME_GP - 0x3224 - 4,
                index: 0,
                ..PLAIN
            },
        ];
        // The seventh track's last word is the sequence's changed flag.
        for index in [0, 1, 2, 6, u32::MAX] {
            for active in [0, 1, 0x8000_0000] {
                cases.push(TrackCase {
                    index,
                    active,
                    ..PLAIN
                });
            }
        }
        for frames in [0, 1, 2, 0x8000, 0xffff] {
            for frame_time in [FRAME_TIME, 0x8000_0000, 0x7fc0_0000] {
                cases.push(TrackCase {
                    frames,
                    frame_time,
                    ..PLAIN
                });
            }
        }
        for id in [0, 0xff, 0x100, 0x0003_ffff] {
            cases.push(TrackCase { id, ..PLAIN });
        }
        let setup = |c: &mut Cpu, seed: u32| {
            let case = cases[seed as usize];
            let mut r = start(c, seed, 0x31_3c50);
            fill(c, &mut r, case.sequence - 0x40, 0x60);
            c.bus.write32(GAME_GP + 0xd08, case.banks);
            c.bus.write32(GAME_GP - 0x3224, case.frame_time);
            let track = track_at(case.sequence, case.index);
            c.bus.write32(track + TRACK_ACTIVE, case.active);
            // The tables the id points to when it is read as a pointer.
            c.bus.write32(POINTER + 8, POINTER);
            c.bus.write16(POINTER + clip_of(POINTER), POINTED_FRAMES);
            // The tables as they are before the id is stored.
            c.bus.write32(case.banks + 4 * (case.id & 0xff), case.bank);
            c.bus.write32(case.bank + 8, case.clips);
            c.bus.write16(case.clips + clip_of(case.id), case.frames);
            set_low(c, A0, case.sequence);
            set_low(c, A1, case.index);
            set_low(c, A2, case.id);
        };
        let seeds = cases.len() as u32;
        boundary!(set_track_anim, journal, seeds, &setup);
        // A track that was active and one that starts.
        require_paths(seeds, &setup);
        let expected = [
            length(POINTED_FRAMES as i32),
            length(POINTED_FRAMES as i32),
            length((PLAIN.id & 0xffff) as i32),
            length(PLAIN.frames as i32),
            length(PLAIN.frames as i32),
        ];
        for (seed, expected) in expected.into_iter().enumerate() {
            let track = track_at(cases[seed].sequence, cases[seed].index);
            let mut c = after(set_track_anim, &setup, seed as u32);
            assert_eq!(c.bus.read32(track + TRACK_LENGTH), expected, "case {seed}");
        }
        // Seventh track, inactive: the loop word is cleared before the flag is set.
        let seventh = 5 + 3 * 3;
        assert_eq!(cases[seventh].index, 6);
        let mut c = after(set_track_anim, &setup, seventh as u32);
        assert_eq!(c.bus.read32(SEQUENCE + TRACKS_CHANGED), 1);
    }

    // The time against the ramp-in and the time left against the ramp-out,
    // each equal and one bit either side, with weights on both sides of the
    // ramps. One track weight makes the product equal to the ramp-in.
    #[test]
    fn track_blend_weight_boundary() {
        const RAMPS: [u32; 6] = [ONE, 0x3e80_0000, 0, 0x8000_0000, 0x7fc0_0000, 0xbf80_0000];
        const TIMES: u32 = 4;
        const ENDS: u32 = 5;
        const WEIGHTS: [u32; 4] = [ONE, 0x3a83_126f, 0x8000_0000, 0xbf80_0000];
        const TRACKS: [u32; 4] = [0, 1, 2, u32::MAX];
        const TRACK_WEIGHTS: [u32; 4] = [0x3f40_0000, 0, ONE, 0x8000_0000];
        const CASES: u32 = RAMPS.len() as u32 * TIMES * ENDS * WEIGHTS.len() as u32;
        const SEEDS: u32 = CASES * 5;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x31_3d70);
            fill(c, &mut r, SEQUENCE - 0x20, 0x40);
            let (kind, seed) = ((seed / CASES) as usize, seed % CASES);
            let ramp_in = RAMPS[seed as usize % 6];
            let seed = seed / 6;
            let time = match seed % TIMES {
                0 => ramp_in.wrapping_sub(1),
                1 => ramp_in,
                2 => ramp_in.wrapping_add(1),
                _ => r.edge_f32(),
            };
            let seed = seed / TIMES;
            let length = if seed % ENDS == 4 {
                r.edge_f32()
            } else {
                0x4040_0000
            };
            let left = (FpuF32(length) - FpuF32(time)).0;
            let ramp_out = match seed % ENDS {
                0 => left.wrapping_sub(1),
                1 => left,
                2 => left.wrapping_add(1),
                3 => 0,
                _ => r.edge_f32(),
            };
            let weight = WEIGHTS[(seed / ENDS) as usize];
            let index = TRACKS[r.next_u32() as usize % 4];
            let track = track_at(SEQUENCE, index);
            let ramp = FpuF32(time).div(FpuF32(ramp_in)).0;
            let track_weight = TRACK_WEIGHTS.get(kind).copied().unwrap_or(ramp);
            let weight = if kind == 4 { ONE } else { weight };
            for (at, value) in [
                (SEQUENCE + WEIGHT, weight),
                (SEQUENCE + RAMP_IN, ramp_in),
                (SEQUENCE + RAMP_OUT, ramp_out),
                (track + TRACK_TIME, time),
                (track + TRACK_LENGTH, length),
                (track + TRACK_WEIGHT, track_weight),
            ] {
                c.bus.write32(at, value);
            }
            set_low(c, A0, SEQUENCE);
            set_low(c, A1, index);
        };
        boundary!(get_track_blend_weight, journal_f0, SEEDS, &setup);
        // Neither ramp, one of them and both.
        require_paths(SEEDS, &setup);
    }
}
