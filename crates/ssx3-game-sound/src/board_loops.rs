//! The looping board sounds of a rider (base glide, surface and edge), native: the per-frame
//! callbacks of the three loops, the calculation of a loop's volume and pitch, and its part for
//! surface group 0.
//!
//! The audio system, the riders, the loop instances and the `.rodata` curves stay in guest
//! memory, because other code reads them there. A volume and pitch on their way from a
//! calculation to its update callback are a Rust value (`LoopParams`); the calculations also
//! still work through two guest pointers, for callers that have those.
//!
//! Floats go through [`FpuF32`] in the game's operation order. Calls to other functions go by
//! address; the two curves that `Audio_EvalCurve5` reads are lent on the stack. Left out on
//! purpose: stack frames, saved registers, the float registers the originals leave behind, and
//! cycle charges.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::guest_call::call_words;
use crate::ps2f::FpuF32;
use crate::sound_state::BankMonitorInstance;
use crate::{soundsys_9, soundsys_14, soundsys_20, soundsys_21};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_audio, with_audio};
use ssx3_game_base::race::{GameModule, Rider, read_rider, with_rider};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
const REPLAY_IS_PAUSED: u32 = 0x0027_0280;
const GET_GAME_MODULE: u32 = 0x0028_b1c8;
const AUDIO_EVAL_CURVE5: u32 = 0x0029_0b58;
const GET_SURFACE_SOUND_TYPE: u32 = 0x0029_1710;
const START_BOARD_SURFACE_LOOP: u32 = 0x0029_1c88;
const START_BOARD_EDGE_LOOP: u32 = 0x0029_2508;
const GET_SURFACE_GROUP: u32 = 0x0029_34d0;
const CALC_SURFACE_LOOP_GROUP0: u32 = 0x0029_3538;
const CALC_SURFACE_LOOP_GROUP1: u32 = 0x0029_3740;
const CALC_SURFACE_LOOP_GROUP2: u32 = 0x0029_3948;
const CALC_SURFACE_LOOP_REMOTE_GROUP0: u32 = 0x0029_3b50;
const CALC_SURFACE_LOOP_REMOTE_GROUP1: u32 = 0x0029_3b70;
const CALC_SURFACE_LOOP_REMOTE_GROUP2: u32 = 0x0029_3b90;
const CALC_EDGE_LOOP_GROUP0: u32 = 0x0029_3bb0;
const CALC_EDGE_LOOP_GROUP1: u32 = 0x0029_3dc0;
const CALC_EDGE_LOOP_GROUP2: u32 = 0x0029_3fc8;
const BANK_MONITOR_INSTANCE_RESET: u32 = 0x002a_bb38;
const BANK_MONITOR_INSTANCE_SET_PITCH: u32 = 0x002a_be78;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `BankMonitorInstance`: the volume and the rider the loop belongs to.
#[cfg(test)]
const INST_VOLUME: u32 = 0x64;
#[cfg(test)]
const INST_RIDER: u32 = 0x80;

/// `Rider`: the object with the sound-index virtual (`cBeing`, left in guest RAM).
const RIDER_OBJECT: u32 = 0x6c0;

/// The index into `Rider::last_snow_type` of the sound type the surface loop and the edge loop
/// play.
const SURFACE_TYPE: usize = 0;
const EDGE_TYPE: usize = 1;

/// The virtual slot (`{ short delta; short; fn }`) that answers a rider's index.
const SLOT_GET_INDEX: u32 = 0x38;

/// `Rider_GetMainState` answers.
const STATE_GROUND: u64 = 0;
const STATE_AIR: u64 = 1;
const STATE_WIPEOUT: u64 = 2;
const STATE_RAILSLIDE: u64 = 4;
const STATE_HANDPLANT: u64 = 5;

/// `SSXAudioSystem`: the eased edge and surface levels, one float per rider index.
#[cfg(test)]
const SYS_EDGE_LEVELS: u32 = 0x5990;
#[cfg(test)]
const SYS_SURFACE_LEVELS: u32 = 0x59b8;
/// Riders with a level of their own (`last_carve_edging`, `last_glide`).
const LEVEL_RIDERS: u32 = 10;

/// Which of the two eased levels.
#[derive(Clone, Copy)]
enum Level {
    Edge,
    Surface,
}

/// The rider `index`'s eased level (an index past the ten riders reads the next words, as the
/// original did).
fn level_get(c: &mut Cpu, this: u32, which: Level, index: u32) -> FpuF32 {
    if index < LEVEL_RIDERS {
        let i = index as usize;
        let bits = read_audio(c, this, |a| match which {
            Level::Edge => a.last_carve_edging[i],
            Level::Surface => a.last_glide[i],
        });
        return FpuF32::from_f32(bits);
    }
    rdf(c, level_slot(this, which, index))
}

fn level_set(c: &mut Cpu, this: u32, which: Level, index: u32, level: FpuF32) {
    if index < LEVEL_RIDERS {
        let i = index as usize;
        let value = level.to_f32();
        with_audio(c, this, |a| match which {
            Level::Edge => a.last_carve_edging[i] = value,
            Level::Surface => a.last_glide[i] = value,
        });
    } else {
        wr32(c, level_slot(this, which, index), level.0);
    }
}

/// The guest address of the level (past the ten riders only).
fn level_slot(this: u32, which: Level, index: u32) -> u32 {
    const EDGE: u32 = 0x5990;
    const SURFACE: u32 = 0x59b8;
    let base = match which {
        Level::Edge => EDGE,
        Level::Surface => SURFACE,
    };
    this.wrapping_add(base).wrapping_add(index << 2)
}

/// The game module's replay object.
#[cfg(test)]
const MODULE_REPLAY: u32 = 0x28;

/// The surface group whose sounds rail slides play, and the sound type outside every group that
/// replaces its types.
const GROUP_RAIL: u64 = 2;
const SOUND_TYPE_NONE: u32 = 9;

/// Below `gp`: the pause flags (bit 0: paused), and the float limits of the group-0 loops.
const GP_PAUSE_FLAGS: u32 = 0x6a0;
const GP_SURFACE_LIMIT: u32 = 0x45c4;
const GP_EDGE_LIMIT: u32 = 0x45b8;
const GP_EDGE_SLOW: u32 = 0x45b4;

/// `.rodata` curves (five keys, then five values), 8-byte aligned.
const BASE_VOLUME_CURVE: u32 = 0x0048_2af8;
const BASE_PITCH_CURVE: u32 = 0x0048_2b20;
const SURFACE_VOLUME_CURVE: u32 = 0x0048_2b78;
const SURFACE_PITCH_CURVE: u32 = 0x0048_2ba0;
const EDGE_VOLUME_CURVE: u32 = 0x0048_2c68;
const EDGE_PITCH_CURVE: u32 = 0x0048_2c90;

/// A curve is five keys and five values, copied as doublewords.
const CURVE_POINTS: u32 = 5;
const CURVE_SIZE: u32 = 2 * CURVE_POINTS * 4;
/// Where the pitch curve's copy sits in a frame (the volume curve's is at its bottom).
const FRAME_PITCH_CURVE: u32 = 0x30;

/// The lent memory of the two curves, with the doubleword after the pitch curve that the
/// originals' frames leave alone too.
const CURVES_LENT: u32 = FRAME_PITCH_CURVE + CURVE_SIZE + 8;

/// The pitch word a silent loop is given.
const SILENT_PITCH: u32 = 0x40;
/// The pitch word for normal speed, and the same as a float.
const UNITY_PITCH: u32 = 0x1000;
const F_4096: FpuF32 = FpuF32(0x4580_0000);
const F_TEN: FpuF32 = FpuF32(0x4120_0000);
const F_HALF: FpuF32 = FpuF32(0x3f00_0000);
const F_QUARTER: FpuF32 = FpuF32(0x3e80_0000);
const F_EIGHTH: FpuF32 = FpuF32(0x3e00_0000);

// --- A loop's volume and pitch. ----------------------------------------------------------------

/// The volume (0..127) and pitch (0x1000 is normal speed) of a loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LoopParams {
    volume: u32,
    pitch: u32,
}

/// What a loop that calculates nothing this frame plays with.
const SILENT: LoopParams = LoopParams {
    volume: 0,
    pitch: SILENT_PITCH,
};

/// Where a loop calculation puts its results: two guest words, or a Rust value.
pub(crate) enum LoopOutput<'a> {
    /// The two pointers, as whole argument registers.
    Guest {
        volume: u64,
        pitch: u64,
    },
    Owned(&'a mut LoopParams),
}

impl LoopOutput<'_> {
    /// The guest words at `volume` and `pitch`.
    pub(crate) fn words(volume: u32, pitch: u32) -> Self {
        LoopOutput::Guest {
            volume: sx(volume),
            pitch: sx(pitch),
        }
    }

    /// The volume and pitch pointers for a call that passes them on; 0 for an owned value.
    pub(crate) fn pointers(&self) -> [u64; 2] {
        match self {
            LoopOutput::Guest { volume, pitch } => [*volume, *pitch],
            LoopOutput::Owned(_) => [0, 0],
        }
    }

    pub(crate) fn set_volume(&mut self, c: &mut Cpu, v: u32) {
        match self {
            LoopOutput::Guest { volume, .. } => wr32(c, *volume as u32, v),
            LoopOutput::Owned(params) => params.volume = v,
        }
    }

    pub(crate) fn set_pitch(&mut self, c: &mut Cpu, v: u32) {
        match self {
            LoopOutput::Guest { pitch, .. } => wr32(c, *pitch as u32, v),
            LoopOutput::Owned(params) => params.pitch = v,
        }
    }

    /// The volume as it stands now (in guest memory a later store can have replaced it).
    pub(crate) fn volume(&self, c: &mut Cpu) -> u32 {
        match self {
            LoopOutput::Guest { volume, .. } => rd32(c, *volume as u32),
            LoopOutput::Owned(params) => params.volume,
        }
    }
}

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// One float field of the rider.
fn rider_f(c: &mut Cpu, rider: u32, field: impl FnOnce(&Rider) -> f32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, rider, field))
}

/// The float constant `below` bytes under the calling job's `gp`.
fn gp_float(c: &mut Cpu, below: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(below))
}

/// Copy a curve; both sides are 8-byte aligned.
fn copy_curve(c: &mut Cpu, from: u32, to: u32) {
    for off in (0..CURVE_SIZE).step_by(8) {
        let v = c.ld(from.wrapping_add(off));
        c.sd(to.wrapping_add(off), v);
    }
}

/// Copy a pitch curve to its place in `frame`. The game copies its fourth doubleword through
/// `v0`, and `Audio_EvalCurve5` answers in `f0` alone, so that doubleword is what the calculation
/// leaves in `v0`.
fn copy_pitch_curve(c: &mut Cpu, from: u32, frame: u32) {
    let to = frame.wrapping_add(FRAME_PITCH_CURVE);
    copy_curve(c, from, to);
    c.g[V0][0] = c.ld(to.wrapping_add(0x18));
}

/// `Audio_EvalCurve5` of the curve at `curve` for `x`.
fn eval_curve(c: &mut Cpu, curve: u32, x: FpuF32) -> R<FpuF32> {
    c.f[12] = x.0;
    call_words(c, AUDIO_EVAL_CURVE5, &[sx(curve)])?;
    Ok(FpuF32(c.f[0]))
}

/// The pitch word for a pitch factor.
fn pitch_word(factor: FpuF32) -> u32 {
    (factor * F_4096).to_i32() as u32
}

fn main_state(c: &mut Cpu, rider: u64) -> R<u64> {
    call_words(c, RIDER_GET_MAIN_STATE, &[rider])
}

/// The rider's index, from the virtual method in slot 0x38 of its object at `+0x6c0`. The
/// originals leave the two output pointers in `a2` and `a3`; an owned output has none and passes
/// 0, which is safe because the only implementation in the game (`Rider_GetIndex`, 0x140b80)
/// reads its `this` alone.
fn rider_index(c: &mut Cpu, rider: u32, out: &LoopOutput<'_>) -> R<u32> {
    let object = rider.wrapping_add(RIDER_OBJECT);
    let vtable = rd32(c, object);
    let delta = c.lh(vtable.wrapping_add(SLOT_GET_INDEX)) as u32;
    let method = rd32(c, vtable.wrapping_add(SLOT_GET_INDEX + 4));
    let [volume, pitch] = out.pointers();
    let this = object.wrapping_add(delta);
    c.g[V0][0] = sx(method);
    Ok(call_words(c, method, &[sx(this), sx(object), volume, pitch])? as u32)
}

/// The next eased level: `level` itself while it is within `limit` of `previous`, else only the
/// part `fall` (or `rise`) of the way down (or up) from `previous`.
fn ease(previous: FpuF32, level: FpuF32, limit: FpuF32, fall: FpuF32, rise: FpuF32) -> FpuF32 {
    let drop = previous - level;
    if !limit.lt(drop.abs()) {
        level
    } else if level.lt(previous) {
        previous - drop * fall
    } else if previous.lt(level) {
        previous + (level - previous) * rise
    } else {
        level
    }
}

// --- Board base loop. --------------------------------------------------------------------------

/// `void SSXAudioSystem_CalcBoardBaseLoopParams(SSXAudioSystem* self, Rider* rider, int* volume,
/// int* pitch)` (0x293168): the volume and pitch of the board's glide sound, from two curves
/// over the rider's speed. `self` is not used.
pub fn calc_board_base_loop_params(c: &mut Cpu, rider: u32, volume: u32, pitch: u32) -> R<()> {
    board_base_loop(c, rider, &mut LoopOutput::words(volume, pitch))
}

fn board_base_loop(c: &mut Cpu, rider: u32, out: &mut LoopOutput<'_>) -> R<()> {
    lend(c, CURVES_LENT, |c, frame| {
        let speed = rider_f(c, rider, |x| x.audio_speed);
        copy_curve(c, BASE_VOLUME_CURVE, frame);
        copy_pitch_curve(c, BASE_PITCH_CURVE, frame);
        let volume = eval_curve(c, frame, speed)?;
        out.set_volume(c, volume.to_i32() as u32);
        let pitch = eval_curve(c, frame + FRAME_PITCH_CURVE, speed)?;
        out.set_pitch(c, pitch_word(pitch));
        Ok(())
    })
}

// --- Surface and edge loops: by surface group. -------------------------------------------------

/// A loop calculation for one surface group with an owned output:
/// `(self, rider, output)`.
type OwnedGroup = fn(&mut Cpu, u64, u64, &mut LoopParams) -> R<()>;

/// The calculations of a loop for surface groups 0, 1 and 2.
struct LoopGroups {
    /// The guest functions, `(self, rider, int* volume, int* pitch)`.
    by_address: [u32; 3],
    /// The same with an owned output.
    owned: [OwnedGroup; 3],
}

const SURFACE_GROUPS: LoopGroups = LoopGroups {
    by_address: [
        CALC_SURFACE_LOOP_GROUP0,
        CALC_SURFACE_LOOP_GROUP1,
        CALC_SURFACE_LOOP_GROUP2,
    ],
    owned: [
        owned_surface_group0,
        owned_surface_group1,
        owned_surface_group2,
    ],
};

/// The remote functions only forward to the ones of [`SURFACE_GROUPS`].
const SURFACE_REMOTE_GROUPS: LoopGroups = LoopGroups {
    by_address: [
        CALC_SURFACE_LOOP_REMOTE_GROUP0,
        CALC_SURFACE_LOOP_REMOTE_GROUP1,
        CALC_SURFACE_LOOP_REMOTE_GROUP2,
    ],
    owned: SURFACE_GROUPS.owned,
};

const EDGE_GROUPS: LoopGroups = LoopGroups {
    by_address: [
        CALC_EDGE_LOOP_GROUP0,
        CALC_EDGE_LOOP_GROUP1,
        CALC_EDGE_LOOP_GROUP2,
    ],
    owned: [owned_edge_group0, owned_edge_group1, owned_edge_group2],
};

fn owned_surface_group0(c: &mut Cpu, this: u64, rider: u64, out: &mut LoopParams) -> R<()> {
    surface_loop_group0(c, this as u32, rider as u32, &mut LoopOutput::Owned(out))
}

fn owned_surface_group1(c: &mut Cpu, this: u64, rider: u64, out: &mut LoopParams) -> R<()> {
    soundsys_9::surface_loop_group1(c, this as u32, rider as u32, &mut LoopOutput::Owned(out))
}

fn owned_surface_group2(c: &mut Cpu, this: u64, rider: u64, out: &mut LoopParams) -> R<()> {
    soundsys_20::surface_loop_group2(c, this as u32, rider as u32, &mut LoopOutput::Owned(out))
}

fn owned_edge_group0(c: &mut Cpu, this: u64, rider: u64, out: &mut LoopParams) -> R<()> {
    edge_loop_group0(c, this as u32, rider as u32, &mut LoopOutput::Owned(out))
}

fn owned_edge_group1(c: &mut Cpu, this: u64, rider: u64, out: &mut LoopParams) -> R<()> {
    soundsys_14::edge_loop_group1(c, this as u32, rider as u32, &mut LoopOutput::Owned(out))
}

fn owned_edge_group2(c: &mut Cpu, this: u64, rider: u64, out: &mut LoopParams) -> R<()> {
    soundsys_21::edge_loop_group2(c, this as u32, rider as u32, &mut LoopOutput::Owned(out))
}

/// Volume 0 and normal pitch, then what the sound type's surface group calculates; a group other
/// than 0, 1 and 2 leaves the two as they are. A guest group function gets `t0..t3` as they came.
/// Returns the group function's `v0`, or 2 without one.
fn loop_params(
    c: &mut Cpu,
    [this, sound_type, rider]: [u64; 3],
    out: &mut LoopOutput<'_>,
    groups: &LoopGroups,
) -> R<u64> {
    out.set_volume(c, 0);
    out.set_pitch(c, UNITY_PITCH);
    let group = call_words(c, GET_SURFACE_GROUP, &[this, sound_type, rider])?;
    if group > 2 {
        return Ok(2);
    }
    let group = group as usize;
    match out {
        LoopOutput::Guest { volume, pitch } => {
            // A group function may leave `v0` alone; the game has the number of its last
            // comparison in it.
            c.g[V0][0] = if group == 0 { 1 } else { 2 };
            call_words(c, groups.by_address[group], &[this, rider, *volume, *pitch])
        }
        LoopOutput::Owned(params) => {
            groups.owned[group](c, this, rider, params)?;
            Ok(c.g[V0][0])
        }
    }
}

/// `void SSXAudioSystem_CalcSurfaceLoopParams(SSXAudioSystem* self, int soundType, Rider* rider,
/// int* volume, int* pitch)` (0x293290): the volume and pitch of the surface loop. They start as
/// silent and normal speed; then the calculation for the sound type's surface group (0, 1 or 2)
/// fills them. Arguments are whole registers, as the original forwards them; the result is what
/// it leaves in `v0`.
pub fn calc_surface_loop_params(
    c: &mut Cpu,
    this: u64,
    sound_type: u64,
    rider: u64,
    volume: u64,
    pitch: u64,
) -> R<u64> {
    let mut out = LoopOutput::Guest { volume, pitch };
    let args = [this, sound_type, rider];
    loop_params(c, args, &mut out, &SURFACE_GROUPS)
}

/// `void SSXAudioSystem_CalcSurfaceLoopParamsRemote(SSXAudioSystem* self, int soundType,
/// Rider* rider, int* volume, int* pitch)` (0x293350): [`calc_surface_loop_params`] through the
/// forwarding functions for remote riders.
pub fn calc_surface_loop_params_remote(
    c: &mut Cpu,
    this: u64,
    sound_type: u64,
    rider: u64,
    volume: u64,
    pitch: u64,
) -> R<u64> {
    let mut out = LoopOutput::Guest { volume, pitch };
    let args = [this, sound_type, rider];
    loop_params(c, args, &mut out, &SURFACE_REMOTE_GROUPS)
}

/// `void SSXAudioSystem_CalcEdgeLoopParams(SSXAudioSystem* self, int soundType, Rider* rider,
/// int* volume, int* pitch)` (0x293410): [`calc_surface_loop_params`] for the edge loop, with the
/// edge calculations of the three surface groups.
pub fn calc_edge_loop_params(
    c: &mut Cpu,
    this: u64,
    sound_type: u64,
    rider: u64,
    volume: u64,
    pitch: u64,
) -> R<u64> {
    let mut out = LoopOutput::Guest { volume, pitch };
    let args = [this, sound_type, rider];
    loop_params(c, args, &mut out, &EDGE_GROUPS)
}

// --- Surface group 0. --------------------------------------------------------------------------

/// `void SSXAudioSystem_CalcSurfaceLoopGroup0(SSXAudioSystem* self, Rider* rider, int* volume,
/// int* pitch)` (0x293538): the surface loop on group-0 surfaces. The level is the board's
/// pressure times what edging and braking leave of 1, and below the speed limit also times ten
/// times the speed. When it is further than the same limit from the rider's previous level it
/// moves only a quarter of the way. The level is remembered, and two curves over it give the
/// volume and pitch. The pointers are whole registers because the rider's index method gets
/// them as they came.
pub fn calc_surface_loop_group0(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    volume: u64,
    pitch: u64,
) -> R<()> {
    surface_loop_group0(c, this, rider, &mut LoopOutput::Guest { volume, pitch })
}

fn surface_loop_group0(c: &mut Cpu, this: u32, rider: u32, out: &mut LoopOutput<'_>) -> R<()> {
    lend(c, CURVES_LENT, |c, frame| {
        let limit = gp_float(c, GP_SURFACE_LIMIT);
        let (edging, braking, speed, pressure) = read_rider(c, rider, |x| {
            (
                FpuF32::from_f32(x.audio_edging),
                FpuF32::from_f32(x.audio_braking),
                FpuF32::from_f32(x.audio_speed),
                FpuF32::from_f32(x.audio_pressure),
            )
        });
        let mut level = pressure * (FpuF32::ONE - (edging + braking));
        if speed.lt(limit) {
            level = level * speed * F_TEN;
        }
        c.f[12] = speed.0;
        let index = rider_index(c, rider, out)?;
        let previous = level_get(c, this, Level::Surface, index);
        let level = ease(previous, level, limit, F_QUARTER, F_QUARTER);
        copy_curve(c, SURFACE_VOLUME_CURVE, frame);
        level_set(c, this, Level::Surface, index, level);
        copy_pitch_curve(c, SURFACE_PITCH_CURVE, frame);
        let volume = eval_curve(c, frame, level)?;
        out.set_volume(c, volume.to_i32() as u32);
        let pitch = eval_curve(c, frame + FRAME_PITCH_CURVE, level)?;
        out.set_pitch(c, pitch_word(pitch));
        Ok(())
    })
}

/// `void SSXAudioSystem_CalcEdgeLoopGroup0(SSXAudioSystem* self, Rider* rider, int* volume,
/// int* pitch)` (0x293bb0): the edge loop on group-0 surfaces. The level is edging plus braking;
/// when it is further than a limit from the rider's previous level it moves only half of the way
/// down or an eighth of the way up. The level is remembered and gives the volume, the board's
/// pressure gives the pitch. Below a speed limit the volume is then scaled by ten times the
/// speed; it is read back for that, so with both pointers equal the pitch is scaled. The pointers
/// are whole registers because the rider's index method gets them as they came.
pub fn calc_edge_loop_group0(c: &mut Cpu, this: u32, rider: u32, volume: u64, pitch: u64) -> R<()> {
    edge_loop_group0(c, this, rider, &mut LoopOutput::Guest { volume, pitch })
}

fn edge_loop_group0(c: &mut Cpu, this: u32, rider: u32, out: &mut LoopOutput<'_>) -> R<()> {
    lend(c, CURVES_LENT, |c, frame| {
        let (pressure, edging, braking) = read_rider(c, rider, |x| {
            (
                FpuF32::from_f32(x.audio_pressure),
                FpuF32::from_f32(x.audio_edging),
                FpuF32::from_f32(x.audio_braking),
            )
        });
        let index = rider_index(c, rider, out)?;
        let limit = gp_float(c, GP_EDGE_LIMIT);
        let previous = level_get(c, this, Level::Edge, index);
        let level = ease(previous, edging + braking, limit, F_HALF, F_EIGHTH);
        copy_curve(c, EDGE_VOLUME_CURVE, frame);
        level_set(c, this, Level::Edge, index, level);
        copy_pitch_curve(c, EDGE_PITCH_CURVE, frame);
        let volume = eval_curve(c, frame, level)?;
        out.set_volume(c, volume.to_i32() as u32);
        let pitch = eval_curve(c, frame + FRAME_PITCH_CURVE, pressure)?;
        let slow = gp_float(c, GP_EDGE_SLOW);
        out.set_pitch(c, pitch_word(pitch));
        let speed = rider_f(c, rider, |x| x.audio_speed);
        if speed.lt(slow) {
            let volume = FpuF32::from_i32(out.volume(c) as i32);
            out.set_volume(c, (volume * speed * F_TEN).to_i32() as u32);
        }
        Ok(())
    })
}

// --- The per-frame updates. --------------------------------------------------------------------

/// Whether the game (bit 0 of the pause flags) or the replay is paused.
fn is_paused(c: &mut Cpu) -> R<bool> {
    let flags = (c.g[GP][0] as u32).wrapping_sub(GP_PAUSE_FLAGS);
    if rd32(c, flags) & 1 != 0 {
        return Ok(true);
    }
    let module = call_words(c, GET_GAME_MODULE, &[])? as u32;
    let replay = sx(c.read_object::<GameModule, _>(module, |g| g.replay));
    Ok(call_words(c, REPLAY_IS_PAUSED, &[replay])? != 0)
}

/// The end of every update: silent while paused; stores the volume in the loop instance and sets
/// the instance's pitch. Returns the last call's `v0`.
fn apply(c: &mut Cpu, inst: u64, mut params: LoopParams) -> R<u64> {
    if is_paused(c)? {
        params.volume = 0;
    }
    c.object::<BankMonitorInstance>(inst as u32).volume = params.volume;
    // The setter may leave `v0` alone; the game has the volume in it.
    c.g[V0][0] = sx(params.volume);
    let args = [inst, sx(params.pitch)];
    call_words(c, BANK_MONITOR_INSTANCE_SET_PITCH, &args)
}

/// The sound type a loop last played (`SURFACE_TYPE` or `EDGE_TYPE`), as `lw` loads it.
fn playing_type(c: &mut Cpu, rider: u64, which: usize) -> u64 {
    read_rider(c, rider as u32, |x| x.last_snow_type[which]) as i64 as u64
}

fn set_playing_type(c: &mut Cpu, rider: u64, which: usize, sound_type: u32) {
    with_rider(c, rider as u32, |x| {
        x.last_snow_type[which] = sound_type as i32
    });
}

/// Off the ground (in the air or in a handplant) a loop that last played a rail sound forgets
/// its sound type (`which`), so that the next landing starts a new loop.
fn forget_rail_type(c: &mut Cpu, this: u64, rider: u64, which: usize) -> R<()> {
    let sound_type = playing_type(c, rider, which);
    if call_words(c, GET_SURFACE_GROUP, &[this, sound_type, rider])? == GROUP_RAIL {
        set_playing_type(c, rider, which, SOUND_TYPE_NONE);
    }
    Ok(())
}

/// `void SSXAudioSystem_UpdateBoardBaseLoop(SSXAudioSystem* self, BankMonitorInstance* inst)`
/// (0x292cb8): the per-frame callback of a rider's glide loop. On the ground the rider's speed
/// gives the volume and pitch ([`calc_board_base_loop_params`]); in any other state the loop is
/// silent. It is also silent after the rider's finish and while the game or the replay is paused.
/// `self` is not used. `inst` is the whole register, which the pitch setter gets; the result is
/// what that leaves in `v0`.
pub fn update_board_base_loop(c: &mut Cpu, inst: u64) -> R<u64> {
    let rider = sx(c.read_object::<BankMonitorInstance, _>(inst as u32, |i| i.owner));
    let mut params = SILENT;
    if main_state(c, rider)? == STATE_GROUND {
        board_base_loop(c, rider as u32, &mut LoopOutput::Owned(&mut params))?;
    }
    if main_state(c, rider)? == STATE_WIPEOUT {
        params.volume = 0;
    }
    let finish_timer = rider_f(c, rider as u32, |x| x.finish_time);
    if FpuF32::ZERO.le(finish_timer) {
        params.volume = 0;
    }
    apply(c, inst, params)
}

/// `void SSXAudioSystem_UpdateBoardSurfaceLoop(SSXAudioSystem* self, BankMonitorInstance* inst)`
/// (0x292da0): the per-frame callback of a rider's surface loop. It remembers the rider's main
/// state. In the air and in a handplant the loop is silent and forgets a rail sound type. In the
/// other states a new sound type stops the loop and starts the one for that type (silent this
/// frame), and an unchanged one gives the volume and pitch ([`calc_surface_loop_params`]). A
/// wipeout and a paused game or replay silence it. The arguments are whole registers, which the
/// callees get; the result is what the pitch setter leaves in `v0`.
pub fn update_board_surface_loop(c: &mut Cpu, this: u64, inst: u64) -> R<u64> {
    let rider = sx(c.read_object::<BankMonitorInstance, _>(inst as u32, |i| i.owner));
    let state = remember_state(c, rider)?;
    let mut params = SILENT;
    if state == STATE_AIR || state == STATE_HANDPLANT {
        forget_rail_type(c, this, rider, SURFACE_TYPE)?;
    } else {
        let sound_type = call_words(c, GET_SURFACE_SOUND_TYPE, &[this, rider])?;
        if sound_type != playing_type(c, rider, SURFACE_TYPE) {
            set_playing_type(c, rider, SURFACE_TYPE, sound_type as u32);
            call_words(c, BANK_MONITOR_INSTANCE_RESET, &[inst])?;
            call_words(c, START_BOARD_SURFACE_LOOP, &[this, rider, sound_type])?;
        } else {
            let sound_type = call_words(c, GET_SURFACE_SOUND_TYPE, &[this, rider])?;
            let mut out = LoopOutput::Owned(&mut params);
            let args = [this, sound_type, rider];
            loop_params(c, args, &mut out, &SURFACE_GROUPS)?;
        }
    }
    if main_state(c, rider)? == STATE_WIPEOUT {
        params.volume = 0;
    }
    apply(c, inst, params)
}

/// The rider's main state, also kept in the rider for the loops (written only when it changed).
fn remember_state(c: &mut Cpu, rider: u64) -> R<u64> {
    let state = main_state(c, rider)?;
    let kept = read_rider(c, rider as u32, |x| x.last_motion_type[0]) as i64 as u64;
    if state != kept {
        with_rider(c, rider as u32, |x| x.last_motion_type[0] = state as i32);
    }
    Ok(state)
}

/// `void SSXAudioSystem_UpdateBoardSurfaceLoopRemote(SSXAudioSystem* self,
/// BankMonitorInstance* inst)` (0x292ef8): [`update_board_surface_loop`] for a remote rider. Only
/// the ground and rail slides make a sound: there a new sound type restarts the loop, and the
/// volume and pitch are calculated in the same frame either way
/// ([`calc_surface_loop_params_remote`]). A paused game or replay silences it.
pub fn update_board_surface_loop_remote(c: &mut Cpu, this: u64, inst: u64) -> R<u64> {
    let rider = sx(c.read_object::<BankMonitorInstance, _>(inst as u32, |i| i.owner));
    let state = remember_state(c, rider)?;
    let mut params = SILENT;
    if state == STATE_GROUND || state == STATE_RAILSLIDE {
        let sound_type = call_words(c, GET_SURFACE_SOUND_TYPE, &[this, rider])?;
        if sound_type != playing_type(c, rider, SURFACE_TYPE) {
            set_playing_type(c, rider, SURFACE_TYPE, sound_type as u32);
            call_words(c, BANK_MONITOR_INSTANCE_RESET, &[inst])?;
            let sound_type = call_words(c, GET_SURFACE_SOUND_TYPE, &[this, rider])?;
            call_words(c, START_BOARD_SURFACE_LOOP, &[this, rider, sound_type])?;
        }
        let sound_type = call_words(c, GET_SURFACE_SOUND_TYPE, &[this, rider])?;
        let mut out = LoopOutput::Owned(&mut params);
        let args = [this, sound_type, rider];
        loop_params(c, args, &mut out, &SURFACE_REMOTE_GROUPS)?;
    }
    apply(c, inst, params)
}

/// `void SSXAudioSystem_UpdateBoardEdgeLoop(SSXAudioSystem* self, BankMonitorInstance* inst)`
/// (0x293018): the per-frame callback of a rider's edge loop: [`update_board_surface_loop`] with
/// the edge loop's own sound type, start function and calculation ([`calc_edge_loop_params`]),
/// and without remembering the main state.
pub fn update_board_edge_loop(c: &mut Cpu, this: u64, inst: u64) -> R<u64> {
    let rider = sx(c.read_object::<BankMonitorInstance, _>(inst as u32, |i| i.owner));
    let mut params = SILENT;
    let state = main_state(c, rider)?;
    if state == STATE_AIR || state == STATE_HANDPLANT {
        forget_rail_type(c, this, rider, EDGE_TYPE)?;
    } else {
        let sound_type = call_words(c, GET_SURFACE_SOUND_TYPE, &[this, rider])?;
        if sound_type != playing_type(c, rider, EDGE_TYPE) {
            set_playing_type(c, rider, EDGE_TYPE, sound_type as u32);
            call_words(c, BANK_MONITOR_INSTANCE_RESET, &[inst])?;
            let sound_type = call_words(c, GET_SURFACE_SOUND_TYPE, &[this, rider])?;
            call_words(c, START_BOARD_EDGE_LOOP, &[this, rider, sound_type])?;
        } else {
            let sound_type = call_words(c, GET_SURFACE_SOUND_TYPE, &[this, rider])?;
            let mut out = LoopOutput::Owned(&mut params);
            let args = [this, sound_type, rider];
            loop_params(c, args, &mut out, &EDGE_GROUPS)?;
        }
    }
    if main_state(c, rider)? == STATE_WIPEOUT {
        params.volume = 0;
    }
    apply(c, inst, params)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Return to the caller unless the call unwound; `v0` stays as the last call left it.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_update_board_base_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update_board_base_loop(c, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_update_board_surface_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update_board_surface_loop(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_update_board_surface_loop_remote(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update_board_surface_loop_remote(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_update_board_edge_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update_board_edge_loop(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_calc_board_base_loop_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = calc_board_base_loop_params(c, arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_calc_surface_loop_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [this, sound_type, rider, volume, pitch] = [0, 1, 2, 3, 4].map(|i| arg64(c, i));
    let r = calc_surface_loop_params(c, this, sound_type, rider, volume, pitch);
    done_u64(c, ra, r);
}

fn a_calc_surface_loop_params_remote(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [this, sound_type, rider, volume, pitch] = [0, 1, 2, 3, 4].map(|i| arg64(c, i));
    let r = calc_surface_loop_params_remote(c, this, sound_type, rider, volume, pitch);
    done_u64(c, ra, r);
}

fn a_calc_edge_loop_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [this, sound_type, rider, volume, pitch] = [0, 1, 2, 3, 4].map(|i| arg64(c, i));
    let r = calc_edge_loop_params(c, this, sound_type, rider, volume, pitch);
    done_u64(c, ra, r);
}

fn a_calc_surface_loop_group0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = calc_surface_loop_group0(c, arg(c, 0), arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_calc_edge_loop_group0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = calc_edge_loop_group0(c, arg(c, 0), arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_2cb8,
        a_update_board_base_loop,
        "SSXAudioSystem_UpdateBoardBaseLoop",
    ),
    (
        0x0029_2da0,
        a_update_board_surface_loop,
        "SSXAudioSystem_UpdateBoardSurfaceLoop",
    ),
    (
        0x0029_2ef8,
        a_update_board_surface_loop_remote,
        "SSXAudioSystem_UpdateBoardSurfaceLoopRemote",
    ),
    (
        0x0029_3018,
        a_update_board_edge_loop,
        "SSXAudioSystem_UpdateBoardEdgeLoop",
    ),
    (
        0x0029_3168,
        a_calc_board_base_loop_params,
        "SSXAudioSystem_CalcBoardBaseLoopParams",
    ),
    (
        0x0029_3290,
        a_calc_surface_loop_params,
        "SSXAudioSystem_CalcSurfaceLoopParams",
    ),
    (
        0x0029_3350,
        a_calc_surface_loop_params_remote,
        "SSXAudioSystem_CalcSurfaceLoopParamsRemote",
    ),
    (
        0x0029_3410,
        a_calc_edge_loop_params,
        "SSXAudioSystem_CalcEdgeLoopParams",
    ),
    (
        0x0029_3538,
        a_calc_surface_loop_group0,
        "SSXAudioSystem_CalcSurfaceLoopGroup0",
    ),
    (
        0x0029_3bb0,
        a_calc_edge_loop_group0,
        "SSXAudioSystem_CalcEdgeLoopGroup0",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, mix, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill, vectors};
    use std::cell::RefCell;
    use std::sync::atomic::AtomicUsize;

    const SEEDS: u32 = 600;

    // Raw rider offsets the fixtures write.
    const RIDER_FINISH_TIMER: u32 = 0x470;
    const RIDER_BRAKING: u32 = 0x750;
    const RIDER_EDGING: u32 = 0x754;
    const RIDER_PRESSURE: u32 = 0x758;
    const RIDER_SPEED: u32 = 0x75c;
    const RIDER_LOOP_STATE: u32 = 0x760;
    const RIDER_SURFACE_TYPE: u32 = 0x768;
    const RIDER_EDGE_TYPE: u32 = 0x76c;

    /// This module's gate word and magic, and its private fixture range (`DATA + 0x64_0000` ..
    /// `+ 0x65_0000`).
    const BASE: u32 = DATA + 0x64_0000;
    const SPAN: u32 = 0x1_0000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x5d10_0007;
    /// The fakes' call counter, the call that unwinds, the call that stores `MUT_VAL` at
    /// `MUT_ADDR` (a callee changing the caller's objects), whether the loop calculations run as
    /// generated code below the function under test, whether the curves are really evaluated, and
    /// the oracle's outputs.
    const FAKE_N: u32 = BASE + 0x4;
    const UNWIND_AT: u32 = BASE + 0x8;
    const MUT_AT: u32 = BASE + 0xc;
    const MUT_ADDR: u32 = BASE + 0x10;
    const MUT_VAL: u32 = BASE + 0x14;
    const COMPOSED: u32 = BASE + 0x18;
    const REAL_CURVES: u32 = BASE + 0x1c;
    const RESULT: u32 = BASE + 0x20;
    /// The kinds of callee (a bit each) that leave `v0` as they find it.
    const KEEP_V0: u32 = BASE + 0x3c;
    /// The `v0` answers (16 doublewords for each kind of callee), the calls of each kind so far,
    /// the curve callee's `f0` answers and the two words a group function stores.
    const ANSWERS: u32 = BASE + 0x400;
    const COUNTS: u32 = BASE + 0xc00;
    const FLOATS: u32 = BASE + 0xc40;
    const THROUGH: u32 = BASE + 0xc80;
    /// One record for each call.
    const JOURNAL: u32 = BASE + 0xc000;
    const JOURNAL_ENTRY: u32 = 0x100;
    const MAX_CALLS: u32 = 32;

    /// Fixture objects. `ALT_GP` is a `gp` whose words lie in the fixture range.
    const SYS: u32 = BASE + 0x2000;
    const RIDER: u32 = BASE + 0x9000;
    const INST: u32 = BASE + 0xa000;
    const VOLUME: u32 = BASE + 0xb000;
    const PITCH: u32 = BASE + 0xb010;
    const VTABLE: u32 = BASE + 0xb100;
    const MODULE: u32 = BASE + 0xb200;
    const REPLAY: u32 = BASE + 0xb300;
    const ALT_GP: u32 = BASE + 0xfff0;

    /// A real rider vtable (slot 0x38: `Rider_GetIndex`, delta -0x6c0).
    const RIDER_VTABLE: u32 = 0x0045_8288;
    const RIDER_GET_INDEX: u32 = 0x0014_0b80;

    /// The kinds of callee (the index of their answers).
    const STATE: u32 = 0;
    const TYPE: u32 = 1;
    const GROUP: u32 = 2;
    const INDEX: u32 = 3;
    const CURVE: u32 = 4;
    const GAME: u32 = 5;
    const PAUSED: u32 = 6;
    const SETTER: u32 = 7;
    const GROUP_FN: u32 = 8;

    /// What a fake stores: words its real callee stores through the same pointers.
    #[derive(Clone, Copy, PartialEq)]
    enum Effect {
        Nothing,
        /// `BankMonitorInstance_Reset`: words of the instance in `a0`.
        ResetInstance,
        /// `BankMonitorInstance_SetPitch`: the pitch into the instance in `a0`.
        StorePitch,
        /// A group function: the words behind `a2` and `a3`.
        StoreOutputs,
        /// `Audio_EvalCurve5`: nothing, but the curve in `a0` and the doubleword behind it go
        /// into the journal.
        ReadCurve,
    }

    #[derive(Clone, Copy)]
    struct Fake {
        target: u32,
        kind: u32,
        /// How many of `a0..a3`, `t0..t3` go into the journal, as whole registers.
        lanes: usize,
        /// Whether `f12..f15` do as well.
        floats: bool,
        effect: Effect,
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    thread_local! {
        /// The fixture range as the unwinding fake left it.
        static AT_UNWIND: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
        /// The curve the last curve call was given (`a0`), as the run's side laid it out.
        static LAST_CURVE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn snapshot(c: &mut Cpu) -> Vec<u32> {
        // The typed side keeps the loop instance in Rust until a flush: compare the same bytes.
        c.flush_objects();
        (0..SPAN / 4).map(|i| c.bus.read32(BASE + 4 * i)).collect()
    }

    /// A gated fake: counts its call, journals what its real callee reads, stores what that
    /// stores and the fixture's mutation at the chosen call, clobbers the caller-saved
    /// registers, answers the next doubleword of its kind in `v0` and returns, or unwinds at the
    /// chosen call. The surface-group fake leaves `t0..t3` alone as the real function does: they
    /// pass on to the remote group functions. With the gate off it runs what the slot held; the
    /// group functions do so too while they belong to the function under test (`COMPOSED`).
    fn fake_common(c: &mut Cpu, generated: fn(&mut Cpu), prev: &'static AtomicUsize, fake: Fake) {
        let composed = c.bus.read32(COMPOSED) != 0;
        if c.bus.read32(GATE) == MAGIC
            && composed
            && matches!(
                fake.target,
                CALC_SURFACE_LOOP_REMOTE_GROUP0
                    | CALC_SURFACE_LOOP_REMOTE_GROUP1
                    | CALC_SURFACE_LOOP_REMOTE_GROUP2
            )
        {
            // The guard words just above the curve depend on its producer's frame.
            return generated(c);
        }
        if c.bus.read32(GATE) != MAGIC || (composed && fake.kind == GROUP_FN) {
            return fall_back(c, prev, generated);
        }
        let n = c.bus.read32(FAKE_N);
        assert!(n < MAX_CALLS, "too many calls");
        put32(c, FAKE_N, n + 1);
        let k = c.bus.read32(COUNTS + 4 * fake.kind);
        put32(c, COUNTS + 4 * fake.kind, k + 1);
        let k = k.min(15);

        let at = JOURNAL + JOURNAL_ENTRY * n;
        put32(c, at, fake.target);
        put32(c, at + 4, c.pc);
        for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3]
            .into_iter()
            .enumerate()
            .take(fake.lanes)
        {
            // Below an update function the originals leave two stack pointers in `a2`/`a3` of the
            // index method, which does not read them; the native side passes 0.
            let v = if composed && fake.kind == INDEX && i >= 2 {
                0
            } else {
                c.g[r][0]
            };
            // A pointer into the frames below the fixture's `sp` (a lent curve) is one token:
            // each side lays out its stack as it likes.
            put64(c, at + 8 + 8 * i as u32, vectors::value_or_stack(v, &STACK));
        }
        if fake.floats {
            for i in 0..4 {
                let v = c.f[12 + i];
                put32(c, at + 0x48 + 4 * i as u32, v);
            }
        }
        let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let (a2, a3) = (c.g[A2][0] as u32, c.g[A3][0] as u32);
        if fake.kind == CURVE {
            LAST_CURVE.with(|l| l.set(a0));
        }
        match fake.effect {
            Effect::Nothing => {}
            Effect::ResetInstance => {
                // The reset is a typed function now: only the live value on the typed
                // side, only RAM on the generated side.
                if let Some(obj) = c.live_object::<BankMonitorInstance>(a0) {
                    obj.kind = 0;
                    obj.sent_pitch = 0x8000;
                    obj.sent_pan = 0xffff;
                } else {
                    put32(c, a0, 0);
                    put32(c, a0 + 0xb0, 0x8000);
                    put32(c, a0 + 0xb8, 0xffff);
                }
            }
            Effect::StorePitch => {
                if let Some(obj) = c.live_object::<BankMonitorInstance>(a0) {
                    obj.sent_pitch = a1;
                } else {
                    put32(c, a0 + 0xb0, a1);
                }
            }
            Effect::StoreOutputs => {
                let v = c.bus.read32(THROUGH);
                put32(c, a2, v);
                let v = c.bus.read32(THROUGH + 4);
                put32(c, a3, v);
            }
            Effect::ReadCurve => {
                // The curve, and the doubleword behind it, which its copy must not touch: as
                // the fixture left it, that counts the same wherever the curve lies.
                for i in 0..CURVE_SIZE / 4 + 2 {
                    let word = a0 + 4 * i;
                    let v = c.bus.read32(word);
                    let behind = i >= CURVE_SIZE / 4;
                    let v = if behind && v == guard(word) { GUARD } else { v };
                    put32(c, at + 0x58 + 4 * i, v);
                }
            }
        }
        if n == c.bus.read32(MUT_AT) {
            let a = c.bus.read32(MUT_ADDR);
            let v = c.bus.read32(MUT_VAL);
            // A callee changing the instance: only the live value on the typed side,
            // only RAM on the generated side.
            if (INST..INST + 0xc0).contains(&a) {
                if let Some(obj) = c.live_object::<BankMonitorInstance>(INST) {
                    match a - INST {
                        0x00 => obj.kind = v,
                        0x04 => obj.handle = v,
                        0x08 => obj.playing = v,
                        0x0c => obj.bank = v,
                        0x54 => obj.fading = v,
                        0x58 => obj.locked = v,
                        0x5c => obj.distance = v,
                        0x60 => obj.gain_ptr = v,
                        0x64 => obj.volume = v,
                        0x68 => obj.position = v,
                        0x80 => obj.owner = v,
                        0x84 => obj.player = v,
                        0x88 => obj.radius = v,
                        0x8c => obj.range = v,
                        0x90 => obj.gain = v,
                        0x94 => obj.fixed_volume = v,
                        0x98 => obj.volume_scale = v,
                        0x9c => obj.close_on_end = v,
                        0xa0 => obj.word_a0 = v,
                        0xa4 => obj.word_a4 = v,
                        0xb0 => obj.sent_pitch = v,
                        0xb4 => obj.sent_volume = v,
                        0xb8 => obj.sent_pan = v,
                        _ => put32(c, a, v),
                    }
                } else {
                    put32(c, a, v);
                }
            } else {
                put32(c, a, v);
            }
        }
        let unwind = n == c.bus.read32(UNWIND_AT);
        if unwind {
            let s = snapshot(c);
            AT_UNWIND.with(|a| *a.borrow_mut() = s);
        } else if fake.kind == CURVE && c.bus.read32(REAL_CURVES) == 2 {
            return fall_back(c, prev, generated);
        } else if fake.kind == CURVE && c.bus.read32(REAL_CURVES) != 0 {
            // Without the oracle (replay, record) the evaluator's port stands in for its
            // generated body.
            if vectors::replay() {
                return fall_back(c, prev, generated);
            }
            return generated(c);
        }
        for (i, r) in [AT, V1, A0, A1, A2, A3, T0, T1, T2, T3]
            .into_iter()
            .enumerate()
        {
            if fake.kind == GROUP && i >= 6 {
                break;
            }
            c.g[r][0] = 0x0000_1111_0000_1000u64 + ((i as u64) << 32) + 0x10 * n as u64;
        }
        for (i, r) in [1, 2, 3, 12, 13, 14, 15].into_iter().enumerate() {
            c.f[r] = 0x4000_0001 + 0x100 * i as u32 + n;
        }
        c.f[0] = if fake.kind == CURVE {
            c.bus.read32(FLOATS + 4 * k)
        } else {
            0x3f80_0001 + n
        };
        if c.bus.read32(KEEP_V0) >> fake.kind & 1 == 0 {
            c.g[V0][0] = c.bus.read64(ANSWERS + 0x80 * fake.kind + 8 * k);
        }
        c.pc = if unwind {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $shard:ident, $generated:ident, $slot:ident, $target:expr, $kind:expr,
            $lanes:expr, $floats:expr, $effect:ident $(,)?)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    let fake = Fake {
                        target: $target,
                        kind: $kind,
                        lanes: $lanes,
                        floats: $floats,
                        effect: Effect::$effect,
                    };
                    fake_common(c, ssx3_ee::$shard::$generated, prev_cell($fake), fake);
                }
            )*
            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    use std::ptr::addr_of_mut;
                    $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $fake, prev_cell($fake));)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Every callee of the module at its override slot, with the argument registers it reads. The
    // index method reads `a0` alone, but its other lanes are journalled too, since the originals
    // hand them on; the remote group functions hand on all eight.
    gated_fakes!(
        (
            fake_main_state,
            s00,
            f_0011fe98__generated,
            OVERRIDE_0011FE98,
            RIDER_GET_MAIN_STATE,
            STATE,
            1,
            false,
            Nothing
        ),
        (
            fake_index,
            s01,
            f_00140b80__generated,
            OVERRIDE_00140B80,
            RIDER_GET_INDEX,
            INDEX,
            4,
            true,
            Nothing
        ),
        (
            fake_replay_paused,
            s07,
            f_00270280__generated,
            OVERRIDE_00270280,
            REPLAY_IS_PAUSED,
            PAUSED,
            1,
            false,
            Nothing
        ),
        (
            fake_game_module,
            s07,
            f_0028b1c8__generated,
            OVERRIDE_0028B1C8,
            GET_GAME_MODULE,
            GAME,
            0,
            false,
            Nothing
        ),
        (
            fake_eval_curve,
            s07,
            f_00290b58__generated,
            OVERRIDE_00290B58,
            AUDIO_EVAL_CURVE5,
            CURVE,
            0,
            true,
            ReadCurve
        ),
        (
            fake_sound_type,
            s07,
            f_00291710__generated,
            OVERRIDE_00291710,
            GET_SURFACE_SOUND_TYPE,
            TYPE,
            2,
            false,
            Nothing
        ),
        (
            fake_start_surface,
            s07,
            f_00291c88__generated,
            OVERRIDE_00291C88,
            START_BOARD_SURFACE_LOOP,
            SETTER,
            3,
            false,
            Nothing
        ),
        (
            fake_start_edge,
            s07,
            f_00292508__generated,
            OVERRIDE_00292508,
            START_BOARD_EDGE_LOOP,
            SETTER,
            3,
            false,
            Nothing
        ),
        (
            fake_surface_group,
            s07,
            f_002934d0__generated,
            OVERRIDE_002934D0,
            GET_SURFACE_GROUP,
            GROUP,
            3,
            false,
            Nothing
        ),
        (
            fake_surface_group0,
            s07,
            f_00293538__generated,
            OVERRIDE_00293538,
            CALC_SURFACE_LOOP_GROUP0,
            GROUP_FN,
            4,
            true,
            StoreOutputs
        ),
        (
            fake_surface_group1,
            s07,
            f_00293740__generated,
            OVERRIDE_00293740,
            CALC_SURFACE_LOOP_GROUP1,
            GROUP_FN,
            4,
            true,
            StoreOutputs
        ),
        (
            fake_surface_group2,
            s07,
            f_00293948__generated,
            OVERRIDE_00293948,
            CALC_SURFACE_LOOP_GROUP2,
            GROUP_FN,
            4,
            true,
            StoreOutputs
        ),
        (
            fake_remote_group0,
            s07,
            f_00293b50__generated,
            OVERRIDE_00293B50,
            CALC_SURFACE_LOOP_REMOTE_GROUP0,
            GROUP_FN,
            8,
            true,
            StoreOutputs
        ),
        (
            fake_remote_group1,
            s07,
            f_00293b70__generated,
            OVERRIDE_00293B70,
            CALC_SURFACE_LOOP_REMOTE_GROUP1,
            GROUP_FN,
            8,
            true,
            StoreOutputs
        ),
        (
            fake_remote_group2,
            s07,
            f_00293b90__generated,
            OVERRIDE_00293B90,
            CALC_SURFACE_LOOP_REMOTE_GROUP2,
            GROUP_FN,
            8,
            true,
            StoreOutputs
        ),
        (
            fake_edge_group0,
            s07,
            f_00293bb0__generated,
            OVERRIDE_00293BB0,
            CALC_EDGE_LOOP_GROUP0,
            GROUP_FN,
            4,
            true,
            StoreOutputs
        ),
        (
            fake_edge_group1,
            s07,
            f_00293dc0__generated,
            OVERRIDE_00293DC0,
            CALC_EDGE_LOOP_GROUP1,
            GROUP_FN,
            4,
            true,
            StoreOutputs
        ),
        (
            fake_edge_group2,
            s07,
            f_00293fc8__generated,
            OVERRIDE_00293FC8,
            CALC_EDGE_LOOP_GROUP2,
            GROUP_FN,
            4,
            true,
            StoreOutputs
        ),
        (
            fake_reset_instance,
            s08,
            f_002abb38__generated,
            OVERRIDE_002ABB38,
            BANK_MONITOR_INSTANCE_RESET,
            SETTER,
            1,
            false,
            ResetInstance
        ),
        (
            fake_set_pitch,
            s08,
            f_002abe78__generated,
            OVERRIDE_002ABE78,
            BANK_MONITOR_INSTANCE_SET_PITCH,
            SETTER,
            2,
            false,
            StorePitch
        ),
    );

    type Fix = dyn Fn(&mut Cpu, &mut Rng, u32);

    /// The seed's independent choice number `salt` out of `of`.
    fn choice<T: Copy>(seed: u32, salt: u64, of: &[T]) -> T {
        of[(mix((seed as u64) << 8 | salt) % of.len() as u64) as usize]
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32, composed: bool, fix: &Fix) {
        let mut r = fakes::machine(c, seed, (MAGIC ^ entry) as u64, 0);
        elf_image(c);
        c.pc = entry;
        arm(c);
        LAST_CURVE.with(|l| l.set(0));
        put32(c, FAKE_N, 0);
        put32(c, UNWIND_AT, u32::MAX);
        put32(c, MUT_AT, u32::MAX);
        put32(c, COMPOSED, composed as u32);
        put32(c, REAL_CURVES, choice(seed, 0x81, &[0, 0, 0, 1]));
        for (at, words) in [
            (ANSWERS, 0x200),
            (THROUGH, 2),
            (SYS + 0x5980, 0x20),
            (RIDER, 0x220),
            (INST, 0x40),
            (VOLUME, 8),
            (VTABLE, 0x20),
            (MODULE, 0x10),
            (REPLAY, 0x10),
        ] {
            fill(c, &mut r, at, words);
        }
        for k in 0..16 {
            let edge = r.edge_f32();
            // Truncation both ways, a sign, and values past the integer range (as they are, or
            // only times 4096).
            let v = [
                0,
                1.5f32.to_bits(),
                (-2.25f32).to_bits(),
                127.9f32.to_bits(),
                (-0.5f32).to_bits(),
                100.25f32.to_bits(),
                3e9f32.to_bits(),
                (-1e6f32).to_bits(),
                edge,
            ][r.next_u32() as usize % 9];
            put32(c, FLOATS + 4 * k, v);
        }
        // The job's own `gp`, with different words for every limit.
        let gp = choice(seed, 0x82, &[GAME_GP, GAME_GP, ALT_GP]);
        c.g[GP][0] = gp as u64;
        let negative = choice(seed, 0x83, &[true, false, false, false, false, false]);
        for i in 0..8 {
            put32(
                c,
                limit_at(gp, i),
                if negative { MINUS_ONE } else { limit(i) },
            );
        }
        let flags = choice(seed, 0x84, &[0, 0, 2, 0xffff_fffe, 1, 3]);
        put32(c, gp - GP_PAUSE_FLAGS, flags);
        // The stack the frames will lie on: no zeros where a copy could run past its end.
        for at in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
            put32(c, at, guard(at));
        }
        fix(c, &mut r, seed);
    }

    const MINUS_ONE: u32 = 0xbf80_0000;

    /// The frames below the fixture's `sp`, laid out as each side likes.
    const STACK: std::ops::Range<u32> = crate::difftest::SP - 0x4000..crate::difftest::SP;

    /// What the fixture leaves in the stack word at `at`, and the journal's token for it.
    fn guard(at: u32) -> u32 {
        0xc0de_0000 | at & 0xffff
    }
    const GUARD: u32 = 0x600d_600d;

    /// The eight float limits at `gp - 0x45c4` .. `gp - 0x45a8`: surface groups 0, 1, 2 (one for
    /// speed and easing), edge group 0 (easing, speed), edge group 1 (both), edge group 2
    /// (easing, speed). None is the game's 0.1, where scaling by ten times the speed would not
    /// show.
    fn limit(i: u32) -> u32 {
        (0.15f32 + 0.02 * i as f32).to_bits()
    }

    fn limit_at(gp: u32, i: u32) -> u32 {
        gp - GP_SURFACE_LIMIT + 4 * i
    }

    /// A whole register with this low word: sign-extended, or with an upper half of its own.
    fn whole(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            1 => 0x8000_0000_0000_0000 | v as u64,
            _ => sx(v),
        }
    }

    fn answer(c: &mut Cpu, kind: u32, k: u32, v: u64) {
        put64(c, ANSWERS + 0x80 * kind + 8 * k, v);
    }

    /// The rider's audio factors, index method and previous levels for a calculation with these
    /// limits (indices of [`limit`]).
    ///
    /// Level 0 (no pressure, no edging or braking) with a previous level at the easing limit, one
    /// step above and below it, and negative past, at and inside it; the previous level equal to
    /// it (with a negative limit this takes neither easing arm); a level from three different
    /// factors falling, rising and close; anything. The speed is at the speed limit, one step
    /// above and below it, low, high, negative or anything.
    fn factors(c: &mut Cpu, r: &mut Rng, seed: u32, ease_limit: u32, speed_limit: u32) {
        let (near, slow) = (limit(ease_limit), limit(speed_limit));
        let sign = 0x8000_0000;
        let case = choice(seed, 0x91, &[0, 1, 2, 3, 4, 5, 6, 7, 7, 8, 8, 9, 10, 10]);
        let (edging, braking, pressure) = match case {
            0..=6 => (0, 0, 0),
            10 => (r.edge_f32(), r.edge_f32(), r.edge_f32()),
            _ => (0x3e80_0000, 0x3f00_0000, 0x3f40_0000), // 0.25, 0.5, 0.75
        };
        let previous = match case {
            0 => near,
            1 => near + 1,
            2 => near - 1,
            3 => sign | (near + 1),
            4 => sign | near,
            5 => sign | (near - 1),
            6 => 0,
            7 => 3f32.to_bits(),
            8 => (-3f32).to_bits(),
            9 => 0.2f32.to_bits(),
            _ => r.edge_f32(),
        };
        let any = r.edge_f32();
        let speeds = [
            slow,
            slow + 1,
            slow - 1,
            0.05f32.to_bits(),
            0.9f32.to_bits(),
            (-0.2f32).to_bits(),
            any,
        ];
        let speed = choice(seed, 0x92, &speeds);
        put32(c, RIDER + RIDER_EDGING, edging);
        put32(c, RIDER + RIDER_BRAKING, braking);
        put32(c, RIDER + RIDER_PRESSURE, pressure);
        put32(c, RIDER + RIDER_SPEED, speed);

        let index = r.next_u32() % 10;
        let v = whole(r, index);
        answer(c, INDEX, 0, v);
        put32(c, SYS + SYS_EDGE_LEVELS + 4 * index, previous);
        put32(c, SYS + SYS_SURFACE_LEVELS + 4 * index, previous);

        // The real vtable, or one of the fixture's with another adjustment.
        let vtable = choice(seed, 0x93, &[RIDER_VTABLE, VTABLE]);
        put32(c, RIDER + RIDER_OBJECT, vtable);
        let delta = [-0x6c0i16, 0, 0x20, -4][r.next_u32() as usize % 4];
        c.bus.write16(VTABLE + SLOT_GET_INDEX, delta as u16);
        put32(c, VTABLE + SLOT_GET_INDEX + 4, RIDER_GET_INDEX);
    }

    /// Half the seeds: one of the first `calls` calls stores one of `words` (address, value).
    fn mutate(c: &mut Cpu, seed: u32, calls: u32, words: &[(u32, u32)]) {
        if choice(seed, 0xa1, &[true, false]) {
            let at = mix((seed as u64) << 8 | 0xa2) % calls as u64;
            let (address, value) = choice(seed, 0xa3, words);
            put32(c, MUT_AT, at as u32);
            put32(c, MUT_ADDR, address);
            put32(c, MUT_VAL, value);
        }
    }

    /// The two output pointers: apart (`others` empty or by choice), equal, or one of them on
    /// one of the words `others`, which the calculation reads.
    fn outputs(r: &mut Rng, seed: u32, others: &[u32]) -> [u64; 2] {
        let mut pairs = vec![
            (VOLUME, PITCH),
            (PITCH, VOLUME),
            (VOLUME, PITCH + 4),
            (VOLUME, VOLUME),
        ];
        for &at in others {
            pairs.push((at, PITCH));
            pairs.push((VOLUME, at));
        }
        let (volume, pitch) = choice(seed, 0xb1, &pairs);
        [whole(r, volume), whole(r, pitch)]
    }

    /// Whole `v0` and `pc` into `RESULT`. Not `sp`: after an unwind the originals leave their
    /// frames open, the typed side has none or has given back what it lent.
    ///
    /// The generated evaluator can leave a pointer into the curve it was given in `v0` (a key of
    /// a lent copy, in the frames below the fixture's `sp`): each side lays out its stack as it
    /// likes, so such a `v0` counts as its offset into that curve, and any other one into those
    /// frames as one token.
    fn finish(c: &mut Cpu) {
        let (v0, pc) = (c.g[V0][0], c.pc);
        let curve = LAST_CURVE.with(|l| l.get());
        let into_curve = (v0 as u32).wrapping_sub(curve);
        let v0 = if STACK.contains(&curve) && into_curve < CURVE_SIZE {
            ((v0 & !0xffff_ffff) ^ 0x5ac0_0000_0000_0000) | u64::from(into_curve)
        } else {
            vectors::value_or_stack(v0, &STACK)
        };
        put64(c, RESULT, v0);
        put32(c, RESULT + 8, pc);
    }

    macro_rules! with_outputs {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                finish(c);
            }
        };
    }

    /// The oracle's call list: below an update function the calculations are Rust calls, so the
    /// originals' calls between them do not count, and the index method has no output pointers.
    /// The curve callee reads `a0` and `f12`; the rest of its lanes are stale on both sides.
    /// Everything those calculations call in turn is compared.
    fn composed_map(c: &mut Cpu, call: &[u64; 7]) -> Map {
        match call[0] as u32 {
            0x0029_3168
            | 0x0029_3290
            | 0x0029_3350
            | 0x0029_3410
            | CALC_SURFACE_LOOP_GROUP0
            | CALC_SURFACE_LOOP_GROUP1
            | CALC_SURFACE_LOOP_GROUP2
            | CALC_SURFACE_LOOP_REMOTE_GROUP0
            | CALC_SURFACE_LOOP_REMOTE_GROUP1
            | CALC_SURFACE_LOOP_REMOTE_GROUP2
            | CALC_EDGE_LOOP_GROUP0
            | CALC_EDGE_LOOP_GROUP1
            | CALC_EDGE_LOOP_GROUP2 => Map::Drop(0),
            RIDER_GET_INDEX => {
                let [target, a0, a1, _, _, f12, f13] = *call;
                Map::As([target, a0, a1, 0, 0, f12, f13])
            }
            AUDIO_EVAL_CURVE5 => {
                let [target, a0, _, _, _, f12, f13] = *call;
                Map::As([target, a0, 0, 0, 0, f12, f13])
            }
            _ => fakes::kernel_map(c, call),
        }
    }

    fn run(entry: u32, old: fn(&mut Cpu), typed: fn(&mut Cpu), composed: bool, fix: &Fix) {
        let map: fakes::MapFn = if composed {
            composed_map
        } else {
            fakes::kernel_map
        };
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| setup(c, seed, entry, composed, fix),
            map,
            &[],
        );
    }

    /// Forced unwinds: for every call index below `calls` and 60 seeds, the fake at that index
    /// unwinds. Where the run reaches that call, it must stop there on both sides: no later
    /// call, nothing stored after it, `pc` the unwind address, and the same `v0` and fixture
    /// range (the same calls, journalled, and stores before it). Not `sp`: the originals leave
    /// their frames open, the typed side has none or has given back what it lent. Every index
    /// must be reached on some seed.
    fn unwinds(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        composed: bool,
        fix: &Fix,
        calls: u32,
    ) {
        unwinds_at(entry, old, typed, composed, fix, 0..calls);
    }

    /// [`unwinds`] at the call indices `calls` only.
    fn unwinds_at(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        composed: bool,
        fix: &Fix,
        calls: std::ops::Range<u32>,
    ) {
        let first = calls.start as usize;
        let mut reached = vec![0u32; calls.end as usize];
        for seed in 0..60 {
            for n in calls.clone() {
                let mut ends = Vec::new();
                for (side, f) in [("old", old), ("typed", typed)] {
                    let mut c = crate::difftest::fresh();
                    if side == "old" && vectors::replay() {
                        continue;
                    }
                    setup(&mut c, seed, entry, composed, fix);
                    put32(&mut c, UNWIND_AT, n);
                    AT_UNWIND.with(|a| a.borrow_mut().clear());
                    f(&mut c);
                    let made = c.bus.read32(FAKE_N);
                    if made <= n {
                        continue;
                    }
                    let at = format!("{side} seed {seed} unwind at call {n}");
                    assert_eq!(made, n + 1, "{at}: calls after the unwind");
                    assert_eq!(c.pc, 0xdead_0000 | n << 4, "{at}: pc");
                    let then = AT_UNWIND.with(|a| a.take());
                    let now = snapshot(&mut c);
                    let moved: Vec<u32> = (0..SPAN / 4)
                        .filter(|&i| then[i as usize] != now[i as usize])
                        .map(|i| BASE + 4 * i)
                        .collect();
                    assert!(moved.is_empty(), "{at}: stored after it at {moved:x?}");
                    if side == "typed" {
                        let mut d = vectors::Digest::default();
                        d.u64(c.g[V0][0]);
                        vectors::check_outcome(seed * MAX_CALLS + n, &d);
                    }
                    reached[n as usize] += 1;
                    ends.push((c.g[V0][0], now));
                }
                if let [a, b] = &ends[..] {
                    let at = format!("seed {seed} unwind at call {n}");
                    assert_eq!(a.0, b.0, "{at}: v0");
                    assert!(a.1 == b.1, "{at}: old and typed memory differ");
                } else {
                    assert!(
                        ends.is_empty() || vectors::replay(),
                        "seed {seed} call {n}: one side only"
                    );
                }
            }
        }
        assert!(
            reached[first..].iter().all(|&k| k > 0),
            "unwind sites reached {reached:?}"
        );
    }

    /// The comparison and the unwinds again with callees of the `kinds` that leave `v0` alone, as
    /// their real bodies can: the caller, or whoever sees the unwind, then finds what the function
    /// put there. (For the index method that is its own address, which then is the "index".)
    fn keeps_v0(
        entry: u32,
        [old, typed]: [fn(&mut Cpu); 2],
        [old_kept, typed_kept]: [fn(&mut Cpu); 2],
        composed: bool,
        kinds: &[u32],
        fix: &'static Fix,
        calls: std::ops::Range<u32>,
    ) {
        let kinds = kinds.iter().fold(0, |bits, kind| bits | 1 << kind);
        let keep = move |c: &mut Cpu, r: &mut Rng, seed: u32| {
            fix(c, r, seed);
            put32(c, KEEP_V0, kinds);
            // The generated evaluator leaves values of its own in `v0`.
            put32(c, REAL_CURVES, 0);
        };
        run(entry, old_kept, typed_kept, composed, &keep);
        unwinds_at(entry, old, typed, composed, &keep, calls);
    }

    // --- The calculations with guest pointers. ------------------------------------------------

    /// Calls: 0 and 1, the two curves over the speed. No branches. Pointers equal, and either on
    /// the speed, which is read once.
    fn base_params_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        factors(c, r, seed, 0, 0);
        let others = [RIDER + RIDER_SPEED];
        let [volume, pitch] = outputs(r, seed, &others);
        c.g[A1][0] = whole(r, RIDER);
        c.g[A2][0] = volume;
        c.g[A3][0] = pitch;
        let words = [
            (RIDER + RIDER_SPEED, 0.3f32.to_bits()),
            (VOLUME, 0x1234_5678),
        ];
        mutate(c, seed, 2, &words);
    }

    with_outputs!(old_base_params, ssx3_ee::s07::f_00293168__generated);
    with_outputs!(new_base_params, a_calc_board_base_loop_params);

    #[test]
    fn calc_board_base_loop_params_boundary() {
        let entry = 0x0029_3168;
        run(
            entry,
            old_base_params,
            new_base_params,
            false,
            &base_params_fix,
        );
        unwinds(
            entry,
            ssx3_ee::s07::f_00293168__generated,
            a_calc_board_base_loop_params,
            false,
            &base_params_fix,
            2,
        );
        keeps_v0(
            entry,
            [
                ssx3_ee::s07::f_00293168__generated,
                a_calc_board_base_loop_params,
            ],
            [old_base_params, new_base_params],
            false,
            &[CURVE],
            &base_params_fix,
            0..2,
        );
    }

    /// Calls: 0 the surface group, 1 the group's function. Groups 0, 1 and 2, and none (3, and
    /// numbers that are 0, 1 or 2 only in their low word). Pointers equal (the pitch store comes
    /// second).
    fn loop_params_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let groups = [
            0,
            0,
            1,
            1,
            2,
            2,
            3,
            0x1_0000_0000,
            0x1_0000_0001,
            0x1_0000_0002,
            u64::MAX,
        ];
        answer(c, GROUP, 0, choice(seed, 1, &groups));
        let [volume, pitch] = outputs(r, seed, &[]);
        let sound_type = r.next_u32() % 10;
        c.g[A0][0] = whole(r, SYS);
        c.g[A1][0] = whole(r, sound_type);
        c.g[A2][0] = whole(r, RIDER);
        c.g[A3][0] = volume;
        c.g[T0][0] = pitch;
        mutate(c, seed, 2, &[(VOLUME, 0x55), (PITCH, 0x66)]);
    }

    with_outputs!(old_surface_params, ssx3_ee::s07::f_00293290__generated);
    with_outputs!(new_surface_params, a_calc_surface_loop_params);

    #[test]
    fn calc_surface_loop_params_boundary() {
        let entry = 0x0029_3290;
        run(
            entry,
            old_surface_params,
            new_surface_params,
            false,
            &loop_params_fix,
        );
        unwinds(
            entry,
            ssx3_ee::s07::f_00293290__generated,
            a_calc_surface_loop_params,
            false,
            &loop_params_fix,
            2,
        );
        keeps_v0(
            entry,
            [
                ssx3_ee::s07::f_00293290__generated,
                a_calc_surface_loop_params,
            ],
            [old_surface_params, new_surface_params],
            false,
            &[GROUP_FN],
            &loop_params_fix,
            1..2,
        );
    }

    with_outputs!(old_remote_params, ssx3_ee::s07::f_00293350__generated);
    with_outputs!(new_remote_params, a_calc_surface_loop_params_remote);

    /// `t0..t3` reach the group functions as whole registers (the scrambled ones).
    #[test]
    fn calc_surface_loop_params_remote_boundary() {
        let entry = 0x0029_3350;
        run(
            entry,
            old_remote_params,
            new_remote_params,
            false,
            &loop_params_fix,
        );
        unwinds(
            entry,
            ssx3_ee::s07::f_00293350__generated,
            a_calc_surface_loop_params_remote,
            false,
            &loop_params_fix,
            2,
        );
        keeps_v0(
            entry,
            [
                ssx3_ee::s07::f_00293350__generated,
                a_calc_surface_loop_params_remote,
            ],
            [old_remote_params, new_remote_params],
            false,
            &[GROUP_FN],
            &loop_params_fix,
            1..2,
        );
    }

    with_outputs!(old_edge_params, ssx3_ee::s07::f_00293410__generated);
    with_outputs!(new_edge_params, a_calc_edge_loop_params);

    #[test]
    fn calc_edge_loop_params_boundary() {
        let entry = 0x0029_3410;
        run(
            entry,
            old_edge_params,
            new_edge_params,
            false,
            &loop_params_fix,
        );
        unwinds(
            entry,
            ssx3_ee::s07::f_00293410__generated,
            a_calc_edge_loop_params,
            false,
            &loop_params_fix,
            2,
        );
        keeps_v0(
            entry,
            [ssx3_ee::s07::f_00293410__generated, a_calc_edge_loop_params],
            [old_edge_params, new_edge_params],
            false,
            &[GROUP_FN],
            &loop_params_fix,
            1..2,
        );
    }

    /// The arguments and mutations of a group function; `slow` is the word its speed limit
    /// comes from. The words behind the pointers: the speed (edge group 0 reads it after the
    /// pitch store) and the speed limit (which it reads before).
    fn group_args(c: &mut Cpu, r: &mut Rng, seed: u32, slow: u32) {
        let gp = c.g[GP][0] as u32;
        let slow = limit_at(gp, slow);
        let [volume, pitch] = outputs(r, seed, &[RIDER + RIDER_SPEED, slow]);
        c.g[A0][0] = whole(r, SYS);
        c.g[A1][0] = whole(r, RIDER);
        c.g[A2][0] = volume;
        c.g[A3][0] = pitch;
        let words = [
            (VOLUME, 0x55),
            (slow, 0x4100_0000),
            (limit_at(gp, 0), 0x4000_0000),
            (limit_at(gp, 3), 0x4000_0000),
            (RIDER + RIDER_SPEED, 0x3d00_0000),
            (RIDER + RIDER_PRESSURE, 0x3e00_0000),
            (RIDER + RIDER_EDGING, 0x3f00_0000),
        ];
        mutate(c, seed, 3, &words);
    }

    /// Calls: 0 the index method, 1 and 2 the curves. Branches: slow or not; the level kept
    /// (inside the limit, or equal under a negative limit), falling and rising.
    fn surface_group0_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        factors(c, r, seed, 0, 0);
        group_args(c, r, seed, 0);
    }

    with_outputs!(old_surface_group0, ssx3_ee::s07::f_00293538__generated);
    with_outputs!(new_surface_group0, a_calc_surface_loop_group0);

    #[test]
    fn calc_surface_loop_group0_boundary() {
        let entry = CALC_SURFACE_LOOP_GROUP0;
        run(
            entry,
            old_surface_group0,
            new_surface_group0,
            false,
            &surface_group0_fix,
        );
        unwinds(
            entry,
            ssx3_ee::s07::f_00293538__generated,
            a_calc_surface_loop_group0,
            false,
            &surface_group0_fix,
            3,
        );
        keeps_v0(
            entry,
            [
                ssx3_ee::s07::f_00293538__generated,
                a_calc_surface_loop_group0,
            ],
            [old_surface_group0, new_surface_group0],
            false,
            &[INDEX, CURVE],
            &surface_group0_fix,
            0..3,
        );
    }

    /// Calls: 0 the index method, 1 and 2 the curves. Branches: the level kept, falling and
    /// rising; the volume scaled at low speed or not (with the pointers equal, the pitch).
    fn edge_group0_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        factors(c, r, seed, 3, 4);
        group_args(c, r, seed, 4);
    }

    with_outputs!(old_edge_group0, ssx3_ee::s07::f_00293bb0__generated);
    with_outputs!(new_edge_group0, a_calc_edge_loop_group0);

    #[test]
    fn calc_edge_loop_group0_boundary() {
        let entry = CALC_EDGE_LOOP_GROUP0;
        run(
            entry,
            old_edge_group0,
            new_edge_group0,
            false,
            &edge_group0_fix,
        );
        unwinds(
            entry,
            ssx3_ee::s07::f_00293bb0__generated,
            a_calc_edge_loop_group0,
            false,
            &edge_group0_fix,
            3,
        );
        keeps_v0(
            entry,
            [ssx3_ee::s07::f_00293bb0__generated, a_calc_edge_loop_group0],
            [old_edge_group0, new_edge_group0],
            false,
            &[INDEX, CURVE],
            &edge_group0_fix,
            0..3,
        );
    }

    /// The guest entries of the calculations for groups 1 and 2, unwound at each call: the same
    /// curves lent from the index method on, the same levels and outputs stored so far, and the
    /// same `v0`, also below an evaluator that leaves it alone.
    #[test]
    fn groups_1_and_2_keep_the_frame_and_v0() {
        fn ret_void(c: &mut Cpu, ra: u64, r: R<()>) {
            if r.is_ok() {
                c.g[RA][0] = ra;
                c.pc = ra as u32;
            }
        }
        macro_rules! guest_entry {
            ($name:ident, $body:path) => {
                fn $name(c: &mut Cpu) {
                    let ra = c.g[RA][0];
                    let r = $body(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
                    ret_void(c, ra, r);
                }
            };
        }
        guest_entry!(
            surface1,
            soundsys_9::ssx_audio_system_calc_surface_loop_group1
        );
        guest_entry!(
            surface2,
            soundsys_20::ssx_audio_system_calc_surface_loop_group2
        );
        guest_entry!(edge1, soundsys_14::ssx_audio_system_calc_edge_loop_group1);
        fn edge2(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let [this, rider, volume, pitch] = [0, 1, 2, 3].map(|i| arg64(c, i));
            let r =
                soundsys_21::ssx_audio_system_calc_edge_loop_group2(c, this, rider, volume, pitch);
            ret_void(c, ra, r);
        }
        // These take the two pointers as words.
        fn words(c: &mut Cpu) {
            for reg in [A2, A3] {
                c.g[reg][0] = sx(c.g[reg][0] as u32);
            }
        }
        fn surface(c: &mut Cpu, r: &mut Rng, seed: u32) {
            surface_group0_fix(c, r, seed);
            words(c);
        }
        fn edge(c: &mut Cpu, r: &mut Rng, seed: u32) {
            edge_group0_fix(c, r, seed);
            words(c);
        }
        use ssx3_ee::s07::*;
        with_outputs!(old_surface1, f_00293740__generated);
        with_outputs!(new_surface1, surface1);
        with_outputs!(old_surface2, f_00293948__generated);
        with_outputs!(new_surface2, surface2);
        with_outputs!(old_edge1, f_00293dc0__generated);
        with_outputs!(new_edge1, edge1);
        with_outputs!(old_edge2, f_00293fc8__generated);
        with_outputs!(new_edge2, edge2);
        type Side = [fn(&mut Cpu); 2];
        let surfaces: [(u32, Side, Side, u32); 2] = [
            (
                CALC_SURFACE_LOOP_GROUP1,
                [f_00293740__generated, surface1],
                [old_surface1, new_surface1],
                3,
            ),
            (
                CALC_SURFACE_LOOP_GROUP2,
                [f_00293948__generated, surface2],
                [old_surface2, new_surface2],
                3,
            ),
        ];
        let edges: [(u32, Side, Side, u32); 2] = [
            (
                CALC_EDGE_LOOP_GROUP1,
                [f_00293dc0__generated, edge1],
                [old_edge1, new_edge1],
                3,
            ),
            (
                CALC_EDGE_LOOP_GROUP2,
                [f_00293fc8__generated, edge2],
                [old_edge2, new_edge2],
                2,
            ),
        ];
        // `composed`: the curve callee's stale lanes and the index method's pointers are not
        // compared, as below the updates.
        for (entry, sides, kept, calls) in surfaces {
            unwinds(entry, sides[0], sides[1], false, &surface, calls);
            keeps_v0(entry, sides, kept, true, &[CURVE], &surface, 0..calls);
        }
        for (entry, sides, kept, calls) in edges {
            unwinds(entry, sides[0], sides[1], false, &edge, calls);
            keeps_v0(entry, sides, kept, true, &[CURVE], &edge, 0..calls);
        }
    }

    // --- The updates, with everything they calculate. ------------------------------------------

    /// Main states: each one, and 0, 1, 2, 4 and 5 in the low word alone.
    const HIGH: u64 = 0x1_0000_0000;

    /// The parts every update shares: the instance, the finish timer (negative, both zeros,
    /// denormals, which count as zero, positive), the pause answers, the second state answer
    /// (wipeout or not, and 2 in the low word alone), the surface group with its limits, and a
    /// callee that changes something the update has read or will read.
    fn update_fix(c: &mut Cpu, r: &mut Rng, seed: u32, states: &[u64], edge: bool) {
        let gp = c.g[GP][0] as u32;
        put32(c, INST + INST_RIDER, RIDER);
        let timers = [
            MINUS_ONE,
            MINUS_ONE,
            MINUS_ONE,
            0x8080_0000,
            0,
            0x8000_0000,
            0x8000_0001,
            1,
            0x3f80_0000,
        ];
        put32(c, RIDER + RIDER_FINISH_TIMER, choice(seed, 1, &timers));

        answer(c, STATE, 0, choice(seed, 2, states));
        let later = [0, 1, 0, 4, STATE_WIPEOUT, HIGH | STATE_WIPEOUT];
        answer(c, STATE, 1, choice(seed, 3, &later));

        let module = whole(r, MODULE);
        answer(c, GAME, 0, module);
        put32(
            c,
            MODULE + MODULE_REPLAY,
            choice(seed, 4, &[REPLAY, 0x8000_0010]),
        );
        answer(c, PAUSED, 0, choice(seed, 5, &[0, 0, 0, 1, HIGH]));

        // The surface group: 0, 1, 2, or none (also 0 and 2 in the low word alone).
        let group = choice(seed, 6, &[0, 0, 1, 1, 2, 2, 3, HIGH, HIGH | 2]);
        answer(c, GROUP, 0, group);
        let (ease_limit, speed_limit) = match (edge, group) {
            (false, 1) => (1, 1),
            (false, 2) => (2, 2),
            (false, _) => (0, 0),
            (true, 1) => (5, 5),
            (true, 2) => (6, 7),
            (true, _) => (3, 4),
        };
        factors(c, r, seed, ease_limit, speed_limit);

        c.g[A0][0] = whole(r, SYS);
        c.g[A1][0] = whole(r, INST);
        let words = [
            (INST + INST_RIDER, RIDER + 0x40),
            (INST + INST_VOLUME, 0x55),
            (RIDER + RIDER_SURFACE_TYPE, 2),
            (RIDER + RIDER_EDGE_TYPE, 2),
            (RIDER + RIDER_LOOP_STATE, 7),
            (RIDER + RIDER_FINISH_TIMER, 0x3f80_0000),
            (RIDER + RIDER_FINISH_TIMER, MINUS_ONE),
            (RIDER + RIDER_SPEED, 0x3d00_0000),
            (RIDER + RIDER_PRESSURE, 0x3e00_0000),
            (RIDER + RIDER_EDGING, 0x3f00_0000),
            (gp - GP_PAUSE_FLAGS, 1),
            (gp - GP_PAUSE_FLAGS, 0),
            (limit_at(gp, 4), 0x4100_0000),
            (limit_at(gp, 7), 0x4100_0000),
            (MODULE + MODULE_REPLAY, 0x1234),
        ];
        mutate(c, seed, 13, &words);
    }

    /// The three sound-type answers and the type the loop plays (`rider + field`): 2; equal to
    /// the first answer, other, or equal in the low word alone. The later answers differ from the
    /// first.
    fn sound_types(c: &mut Cpu, seed: u32, field: u32) {
        let (first, playing) = choice(
            seed,
            0x11,
            &[
                (2, 2),
                (0, 0),
                (0xffff_ffff_ffff_fffe, 0xffff_fffe),
                (2, 3),
                (5, 9),
                (HIGH | 2, 2),
            ],
        );
        answer(c, TYPE, 0, first);
        answer(c, TYPE, 1, choice(seed, 0x12, &[6, HIGH | 7]));
        answer(c, TYPE, 2, choice(seed, 0x13, &[4, HIGH | 8]));
        put32(c, RIDER + field, playing);
    }

    /// Calls on the longest path: 0 the main state, 1 and 2 the curves, 3 the main state, 4 the
    /// game module, 5 the replay, 6 the pitch.
    ///
    /// Branches: on the ground or not (0 in the low word alone is not); wipeout; finished; paused
    /// by the flag, by the replay, or neither.
    fn base_loop_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let states = [0, 0, 0, 1, 2, 4, HIGH];
        update_fix(c, r, seed, &states, false);
    }

    with_outputs!(old_base_loop, ssx3_ee::s07::f_00292cb8__generated);
    with_outputs!(new_base_loop, a_update_board_base_loop);

    #[test]
    fn update_board_base_loop_boundary() {
        let entry = 0x0029_2cb8;
        run(entry, old_base_loop, new_base_loop, true, &base_loop_fix);
        unwinds(
            entry,
            ssx3_ee::s07::f_00292cb8__generated,
            a_update_board_base_loop,
            true,
            &base_loop_fix,
            7,
        );
        keeps_v0(
            entry,
            [
                ssx3_ee::s07::f_00292cb8__generated,
                a_update_board_base_loop,
            ],
            [old_base_loop, new_base_loop],
            true,
            &[CURVE, SETTER],
            &base_loop_fix,
            6..7,
        );
    }

    /// Calls on the longest path: 0 the main state, 1 and 2 the sound type, 3 the surface group,
    /// 4 the index, 5 and 6 the curves, 7 the main state, 8 the game module, 9 the replay, 10 the
    /// pitch.
    ///
    /// Branches: main state remembered, equal to the kept one or not; air and handplant (not
    /// their low words alone) with a rail type (not its low word alone) and without; the type
    /// changed and unchanged; each group and none; wipeout; paused by the flag, the replay, or
    /// neither. The groups' own branches come from [`factors`].
    fn surface_loop_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let states = [0, 0, 2, 3, 4, 4, 1, 5, HIGH | 1, HIGH | 5];
        update_fix(c, r, seed, &states, false);
        put32(c, RIDER + RIDER_LOOP_STATE, choice(seed, 0x14, &[0, 1, 4]));
        sound_types(c, seed, RIDER_SURFACE_TYPE);
    }

    with_outputs!(old_surface_loop, ssx3_ee::s07::f_00292da0__generated);
    with_outputs!(new_surface_loop, a_update_board_surface_loop);

    #[test]
    fn update_board_surface_loop_boundary() {
        let entry = 0x0029_2da0;
        run(
            entry,
            old_surface_loop,
            new_surface_loop,
            true,
            &surface_loop_fix,
        );
        unwinds(
            entry,
            ssx3_ee::s07::f_00292da0__generated,
            a_update_board_surface_loop,
            true,
            &surface_loop_fix,
            11,
        );
        keeps_v0(
            entry,
            [
                ssx3_ee::s07::f_00292da0__generated,
                a_update_board_surface_loop,
            ],
            [old_surface_loop, new_surface_loop],
            true,
            &[CURVE, SETTER],
            &surface_loop_fix,
            10..11,
        );
    }

    /// Calls on the longest path: 0 the main state, 1 the sound type, 2 the reset, 3 the sound
    /// type, 4 the start, 5 the sound type, 6 the surface group, 7 the index, 8 and 9 the curves,
    /// 10 the game module, 11 the replay, 12 the pitch.
    ///
    /// Branches: ground and rail slide (not their low words alone) or another state; the type
    /// changed and unchanged; each group and none; paused by the flag, the replay, or neither.
    fn remote_loop_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        // Evaluate real curves with the installed function on both sides.
        if c.bus.read32(REAL_CURVES) != 0 {
            put32(c, REAL_CURVES, 2);
        }
        let states = [0, 0, 0, 4, 4, 4, 1, 2, 5, HIGH, HIGH | 4];
        update_fix(c, r, seed, &states, false);
        put32(c, RIDER + RIDER_LOOP_STATE, choice(seed, 0x14, &[0, 1, 4]));
        sound_types(c, seed, RIDER_SURFACE_TYPE);
    }

    with_outputs!(old_remote_loop, ssx3_ee::s07::f_00292ef8__generated);
    with_outputs!(new_remote_loop, a_update_board_surface_loop_remote);

    #[test]
    fn update_board_surface_loop_remote_boundary() {
        let entry = 0x0029_2ef8;
        run(
            entry,
            old_remote_loop,
            new_remote_loop,
            true,
            &remote_loop_fix,
        );
        unwinds(
            entry,
            ssx3_ee::s07::f_00292ef8__generated,
            a_update_board_surface_loop_remote,
            true,
            &remote_loop_fix,
            13,
        );
        keeps_v0(
            entry,
            [
                ssx3_ee::s07::f_00292ef8__generated,
                a_update_board_surface_loop_remote,
            ],
            [old_remote_loop, new_remote_loop],
            true,
            &[CURVE, SETTER],
            &remote_loop_fix,
            12..13,
        );
    }

    /// Calls and branches as for the surface loop, without the kept main state; the restart asks
    /// for the sound type again before it starts the loop.
    fn edge_loop_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let states = [0, 0, 2, 3, 4, 4, 1, 5, HIGH | 1, HIGH | 5];
        update_fix(c, r, seed, &states, true);
        sound_types(c, seed, RIDER_EDGE_TYPE);
    }

    with_outputs!(old_edge_loop, ssx3_ee::s07::f_00293018__generated);
    with_outputs!(new_edge_loop, a_update_board_edge_loop);

    #[test]
    fn update_board_edge_loop_boundary() {
        let entry = 0x0029_3018;
        run(entry, old_edge_loop, new_edge_loop, true, &edge_loop_fix);
        unwinds(
            entry,
            ssx3_ee::s07::f_00293018__generated,
            a_update_board_edge_loop,
            true,
            &edge_loop_fix,
            11,
        );
        keeps_v0(
            entry,
            [
                ssx3_ee::s07::f_00293018__generated,
                a_update_board_edge_loop,
            ],
            [old_edge_loop, new_edge_loop],
            true,
            &[CURVE, SETTER],
            &edge_loop_fix,
            10..11,
        );
    }
}
