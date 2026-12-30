//! `src/ai/computer.cpp` (`ComputerActorRider`, the rider AI) and the rider event handlers, native
//! (`docs/plans/single-loop.md`, cluster n7, list `list-n7-ai-computer-10`):
//! `ComputerActorRider_LoadState`, the think handlers `ThinkBoardPress` and `ThinkRailslide`,
//! `HasPathEvent0F`, `GetAggressionMode`, `InitDifficulty`, `SetAttribsForPeak`,
//! `Rider_ReportRiderHit1` / `2` / `3` and the sound-event virtuals `Rider_v13` / `Rider_v14`.
//!
//! The rider's fields go through the typed `Rider`; the AI actor, the pad, the track, the stream
//! and the race settings stay in guest RAM where the register-level code reads them, through the
//! named offsets below. Everything the bodies
//! call (the stream and track virtuals, the marker searches, the steering helpers, the BE library,
//! the audio system, the aggression interface, the rider metrics) is still register-level and stays
//! a `gcall` / `gvcall` by address, so the call logs match the old bodies'. The floats the old bodies
//! leave in `f12` / `f13` for a callee are set where they set them (`HasPathEvent0F`'s track
//! position, `Rider_v13` / `Rider_v14`'s 1.0 volume, `Rider_ReportRiderHit3`'s boost, which is the
//! float the knockdown metric answered in `f0`); the `t0` the old bodies pass a callee is set where
//! the callee reads it.
//!
//! Floats: FPU arithmetic through [`FpuF32`] in the old operation order (the pad packing multiplies
//! by 31 and truncates with `cvt.w.s`), the VU0 macro code (the rider's speed: dot product and
//! square root) through [`VuF32`] as the other units of this crate. The `.lit4` constants are read
//! from guest memory (`gp - off`) where the old bodies loaded them (the tick pass patches that
//! pool); literals the old bodies built with `lui` (1.0, 31.0, 0.25, 100.0) are plain constants.
//!
//! The marker searches and the track query fill small buffers whose addresses they receive: those
//! are lent guest memory (`scratch::lend`), only as large as the callee's out words.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside `HasPathEvent0F`'s scan, register
//! saves, VU0 register / accumulator / `Q` leftovers, FCC leftovers, `f0`..`f3` and the other
//! scratch float registers, the stale `a1`..`a3` of calls whose callee does not take them (the
//! virtual getters get the vtable in `a1`, which they ignore), the up vector the old bodies spill
//! into the frame, and `GetAggressionMode`'s jump table (a `match`). Every callee's `v0` is taken as
//! its low 32 bits. No tick-rate conversion applies: no value here is a time step.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields, with_computer_fields};
use ssx3_game_base::race::{Rider, path_vcall, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ----------------------------------------------------

/// `int ComputerActorRider_FindBoardPressMarker(self, int *direction_out)` (0x10bbf8).
const FIND_BOARD_PRESS_MARKER: u32 = 0x0010_bbf8;
/// `int ComputerActorRider_FindJumpMarker(self, dist, o0 /*a2*/, o1 /*a3*/, o2 /*t0*/, o3 /*t1*/,
/// o4 /*t2*/)` (0x10b980).
const FIND_JUMP_MARKER: u32 = 0x0010_b980;
/// `ComputerActorRider_PlanAirTricks(self, o3, o4, o2, o1 /*t0*/)` (0x10bfa8).
const PLAN_AIR_TRICKS: u32 = 0x0010_bfa8;
/// `int ComputerActorRider_FindSpeedMarker(self, dist, int *out)` (0x10bb18).
const FIND_SPEED_MARKER: u32 = 0x0010_bb18;
/// `BELibrary_GetInstance()` (0x14dc80).
const GET_BE_INSTANCE: u32 = 0x0014_dc80;
/// `BELibrary_GetInterface(be, index)` (0x14dd58).
const GET_BE_INTERFACE: u32 = 0x0014_dd58;
/// `BENewPlayerInt_GetDifficulty(iface, is_race)` (0x147cb8).
const GET_DIFFICULTY: u32 = 0x0014_7cb8;
/// `BENewRaceInt_GetTrack(iface)` (0x144be0).
const GET_TRACK: u32 = 0x0014_4be0;
/// `BENewRaceInt_GetTrackPeak(iface)` (0x144c98).
const GET_TRACK_PEAK: u32 = 0x0014_4c98;
/// `short ComputerActorRider_GetAggressionMode(self, level, mode)` (0x10c450): in this file.
const GET_AGGRESSION_MODE: u32 = 0x0010_c450;
/// `SSXAudioSystem_GetInstance()` (0x28b180).
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `SSXAudioSystem_PlayRiderCollisionSound(audio, a, b)` (0x298488).
const PLAY_COLLISION_SOUND: u32 = 0x0029_8488;
/// `SSXAudioSystem_PlayRiderBumpSound(audio, a, b)` (0x298138).
const PLAY_BUMP_SOUND: u32 = 0x0029_8138;
/// `SSXAudioSystem_PlayHitBoostSound(audio, rider)` (0x298d00).
const PLAY_HIT_BOOST_SOUND: u32 = 0x0029_8d00;
/// `SSXAudioSystem_SpeechRiderCollision(audio, b, a, kind /*a3*/, variant /*t0*/)` (0x2a0a30).
const SPEECH_COLLISION: u32 = 0x002a_0a30;
/// `BEAggressionInt_GetInstance()` (0x155a50).
const AGGRESSION_GET_INSTANCE: u32 = 0x0015_5a50;
/// `BEAggressionInt_AddAggression(agg, rider, rival, event)` (0x155bf0).
const ADD_AGGRESSION: u32 = 0x0015_5bf0;
/// `SSXAudioSystem_PlayRiderSfx(audio, kind, rider, float volume /*f12*/)` (0x29ced8).
const PLAY_RIDER_SFX: u32 = 0x0029_ced8;
/// `SSXAudioSystem_ArcadeSay(audio, rider, line)` (0x2a3b18).
const ARCADE_SAY: u32 = 0x002a_3b18;

// --- Guest data and constants. -------------------------------------------------------------------

/// The AI manager pointer, at `gp - 0x848`.
const AI_MANAGER_PTR: u32 = 0x848;
/// The think-handler table (8-byte entries): `+0xf38` selects the entry copied to `+0xf44`.
const THINK_TABLE: u32 = 0x0043_cf20;
/// The race settings block (`D_00535BC8`): `+0x48` the race kind, `+0x4a` the aggression override.
const RACE_SETTINGS: u32 = 0x0053_5bc8;
const RACE_KIND: u32 = 0x48;
const RACE_OVERRIDE: u32 = 0x4a;
/// The cheat flags word (`D_005308D0`); bit 2 maxes the computer riders.
const CHEATS: u32 = 0x0053_08d0;

/// The `.lit4` constants (offsets below `gp`): the dead zone of the board-press balance, of the
/// railslide balance, the speed margin of the railslide and the course boost of tracks 2 and 3.
const LIT_PRESS_DEAD_ZONE: u32 = 0x7e2c;
const LIT_RAIL_DEAD_ZONE: u32 = 0x7e28;
const LIT_RAIL_SPEED_MARGIN: u32 = 0x7e24;
const LIT_COURSE_BOOST: u32 = 0x7d1c;

const NEG_ONE: FpuF32 = FpuF32(0xbf80_0000);
const THIRTY_ONE: FpuF32 = FpuF32(0x41f8_0000);
/// 0.25: the course boost of track 4.
const QUARTER: FpuF32 = FpuF32(0x3e80_0000);
/// 100.0 and -100.0: the max-AI cheat's skills and tune.
const HUNDRED: FpuF32 = FpuF32(0x42c8_0000);
const NEG_HUNDRED: FpuF32 = FpuF32(0xc2c8_0000);

// --- Field offsets. ------------------------------------------------------------------------------

/// The AI actor (`ComputerActorRider`): the rider it drives (the ground motion's `_vb$6cRider`
/// word, `+0x18`, a typed `VbPtr` read with `vbase`) and the think handler (`+0xf44`, eight bytes
/// of `cruiseLogic`, a member pointer `ComputerFields` skips on purpose: it stays a guest word).
/// The own fields after the handler (`+0xdf0`) are the typed `ComputerFields`.
const AI_RIDER: u32 = 0x18;
const AI_THINK: u32 = 0xf44;
/// The own fields' size (`ComputerFields`), for the spans lent to register-level callees.
const AI_OWN_SIZE: u32 = 0x160;
/// The AI block the stream loads (the first `0x150` bytes of the own fields).
const AI_BLOCK_SIZE: u32 = 0x150;

/// The rider's motion object (its vtable pointer at the first word); the rest of the rider is
/// the typed `Rider`.
const R_IFACE: u32 = 0x6c0;
/// The motion object's virtual slot "rider index".
const SLOT_INDEX: u32 = 7;
/// The stream's `Read` slot, the path's query slot.
const SLOT_READ: u32 = 2;
const SLOT_QUERY: u32 = 1;
/// The AI manager's game-mode manager (`+0xc0`: a `cGameModeMan *`; its `heat_num` is the mode).
const AIM_MODE: u32 = 0xc0;
/// The path event type `HasPathEvent0F` looks for.
const PATH_EVENT_0F: u32 = 0xf;
/// The pad: the control flags and the second word (the low six bits are the lean request).
const PAD_FLAGS: u32 = 0;
const PAD_LEAN: u32 = 4;

// --- Helpers. ------------------------------------------------------------------------------------

fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// The actor's own fields (`ComputerFields`).
fn own(this: u32) -> u32 {
    at(this, OWN_FIELDS)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The length of the vector (the dot product, `vsqrt`, `cfc2` of `Q`).
fn length(v: V4) -> FpuF32 {
    fp(VuF32::sqrt(vdot(v, v)))
}

/// The pad word with the six bits at `shift` replaced by `value * 31` truncated.
fn pack(word: u32, shift: u32, value: FpuF32) -> u32 {
    let level = ((value * THIRTY_ONE).to_i32() as u32) & 0x3f;
    (word & !(0x3f << shift)) | (level << shift)
}

/// `clamp(2 * up.z, -1, 1)`: the balance the board-press and railslide handlers press.
fn up_balance(c: &mut Cpu, rider: u32) -> FpuF32 {
    let up = lanes(read_rider(c, rider, |x| x.matrix[0]));
    let z = FpuF32(up[2].0);
    let twice = z + z;
    if NEG_ONE.le(twice) {
        twice.min(FpuF32::ONE)
    } else {
        NEG_ONE
    }
}

// --- ComputerActorRider_LoadState. ---------------------------------------------------------------

/// `void ComputerActorRider_LoadState(cComputer *this, Stream *s)` (0x10a8e8): the `cRiderHandler`
/// state (`RiderBase_LoadState`), then the AI block (`s->Read(this + 0xdf0, 0x150)`, slot 2 of the
/// stream), then re-point the think handler (`+0xf44`, eight bytes) at the table entry the loaded
/// index (`+0xf38`, a signed halfword) names.
pub fn computer_actor_rider_load_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    crate::computer_13::call_rider_base_load_state(c, this, stream)?;
    c.lend_span(own(this), AI_BLOCK_SIZE, |c| {
        gvcall(c, stream, 0, SLOT_READ, &[own(this), AI_BLOCK_SIZE])
    })?;
    let index = read_computer_fields(c, own(this), |f| f.cruise_logic_id) as i64 as u64;
    let entry = THINK_TABLE.wrapping_add((index as u32) << 3);
    let lo = rd32(c, entry);
    let hi = rd32(c, at(entry, 4));
    wr32(c, at(this, AI_THINK), lo);
    wr32(c, at(this, AI_THINK + 4), hi);
    with_computer_fields(c, own(this), |f| f.cruise_logic_id = index as i16);
    Ok(())
}

// --- ComputerActorRider_ThinkBoardPress. ---------------------------------------------------------

/// `void ComputerActorRider_ThinkBoardPress(cComputer *this, Pad *pad)` (0x10ad78): the CPU
/// rider's input during a board press. `FindBoardPressMarker` says whether there is a marker and
/// writes the press direction (nonzero: lean -1, else +1) to the frame; the steering
/// (`ComputeSteer` towards `GetSteerTarget`, times 31) goes into pad bits 18..23. With a marker:
/// the lean (times 31) into the second word's low six bits, and, when `clamp(2 * up.z, -1, 1)` is
/// beyond the dead zone, that balance (times 31) into pad bits 24..29; without a marker the lean
/// bits are cleared.
///
/// The lent buffer holds the steer target at `+0` and the marker's direction at `+0x10`.
pub fn computer_actor_rider_think_board_press(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    lend(c, 0x20, |c, buf| {
        let marker = gcall(c, FIND_BOARD_PRESS_MARKER, [this, at(buf, 0x10)])?;
        let direction = rd32(c, at(buf, 0x10));
        let lean = if direction != 0 { NEG_ONE } else { FpuF32::ONE };
        crate::computer_think::call_steer_target(c, buf, this)?;
        crate::computer::call_computer_actor_rider_compute_steer(c, this, buf)?;
        let steer = FpuF32(c.f[0]);
        let flags = pack(rd32(c, at(pad, PAD_FLAGS)), 18, steer);
        wr32(c, at(pad, PAD_FLAGS), flags);
        if marker == 0 {
            let word = rd32(c, at(pad, PAD_LEAN)) & !0x3f;
            wr32(c, at(pad, PAD_LEAN), word);
            return Ok(());
        }
        let word = pack(rd32(c, at(pad, PAD_LEAN)), 0, lean);
        wr32(c, at(pad, PAD_LEAN), word);
        let rider = vbase(c, at(this, AI_RIDER));
        let balance = up_balance(c, rider);
        let dead_zone = lit(c, LIT_PRESS_DEAD_ZONE);
        if dead_zone.lt(balance.abs()) {
            wr32(c, at(pad, PAD_FLAGS), pack(flags, 24, balance));
        }
        Ok(())
    })
}

// --- ComputerActorRider_ThinkRailslide. ----------------------------------------------------------

/// `void ComputerActorRider_ThinkRailslide(cComputer *this, Pad *pad)` (0x10aed8): the CPU rider's
/// input on a rail. `FindJumpMarker` (marker bit 2 goes to `to_rail`, `+0xe20`) fills five lent
/// words (`+0`..`+0x10`); pad bits 17..24 are pressed; with a marker and a trick to plan
/// (`+0` nonzero) bits 13 and 14 are pressed too and the air tricks are planned
/// (`PlanAirTricks`), done. Otherwise: balance (`clamp(2 * up.z, -1, 1)` times 31 into pad bits
/// 25..30 past the dead zone); lean (+-31 into the second word by the sign of `+0xe38`) unless the
/// rider is in state 3 or 4 or its layer-2 animation is 0xe; and, with a speed marker
/// (`FindSpeedMarker`, whose out word at `+0x14` is nonzero) whose speed (`+0xdf0` minus a margin)
/// is above the rider's, press bit 16.
pub fn computer_actor_rider_think_railslide(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    lend(c, 0x20, |c, buf| {
        let marker = own(this);
        // Without a marker nothing writes marker bit 2, but the trick plan reads it from `to_rail`.
        // The original finds what its stack held, nearly always 0.
        wr32(c, at(buf, 0x8), 0);
        c.g[T0][0] = sx(at(buf, 0x8));
        c.g[T1][0] = sx(at(buf, 0xc));
        c.g[T2][0] = sx(at(buf, 0x10));
        let found = c.lend_span(own(this), AI_OWN_SIZE, |c| {
            gcall(c, FIND_JUMP_MARKER, [this, marker, buf, at(buf, 0x4)])
        })?;
        let to_rail = rd32(c, at(buf, 0x8));
        with_computer_fields(c, own(this), |f| f.to_rail = to_rail as i32);
        let flags = rd32(c, at(pad, PAD_FLAGS)) | 0x01fe_0000;
        wr32(c, at(pad, PAD_FLAGS), flags);
        if found != 0 && rd32(c, buf) != 0 {
            let tricks = rd32(c, at(buf, 0xc));
            let height = rd32(c, at(buf, 0x10));
            let first = rd32(c, at(buf, 0x4));
            wr32(c, at(pad, PAD_FLAGS), flags | 0x6000);
            c.g[T0][0] = sx(first);
            c.lend_span(own(this), AI_OWN_SIZE, |c| {
                gcall(c, PLAN_AIR_TRICKS, [this, tricks, height, to_rail])
            })?;
            return Ok(());
        }

        // Balance.
        let rider = vbase(c, at(this, AI_RIDER));
        let balance = up_balance(c, rider);
        let dead_zone = lit(c, LIT_RAIL_DEAD_ZONE);
        if dead_zone.lt(balance.abs()) {
            let word = pack(rd32(c, at(pad, PAD_FLAGS)), 25, balance);
            wr32(c, at(pad, PAD_FLAGS), word);
        }

        // Lean, unless the rider is in state 3 or 4 or its layer-2 animation is 0xe.
        let rider = vbase(c, at(this, AI_RIDER));
        let (state, ctl) = read_rider(c, rider, |x| (x.railslide_mode as u32, x.rider_anim));
        if state.wrapping_sub(3) >= 2 {
            let layer = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, ctl, 2)?;
            if layer != 0xe {
                let side = FpuF32::from_f32(read_computer_fields(c, own(this), |f| f.spin_axis));
                let lean = if side.lt(FpuF32::ZERO) {
                    FpuF32::ONE
                } else {
                    NEG_ONE
                };
                let word = pack(rd32(c, at(pad, PAD_LEAN)), 0, lean);
                wr32(c, at(pad, PAD_LEAN), word);
            }
        }

        // The speed marker.
        let found = c.lend_span(own(this), AI_OWN_SIZE, |c| {
            gcall(c, FIND_SPEED_MARKER, [this, marker, at(buf, 0x14)])
        })?;
        let rider = vbase(c, at(this, AI_RIDER));
        let speed = length(lanes(read_rider(c, rider, |x| x.velocity)));
        let out = rd32(c, at(buf, 0x14));
        if found != 0 {
            if out == 0 {
                return Ok(());
            }
            let margin = lit(c, LIT_RAIL_SPEED_MARGIN);
            let wanted =
                FpuF32::from_f32(read_computer_fields(c, own(this), |f| f.desired_speed)) - margin;
            if speed.lt(wanted) {
                let word = rd32(c, at(pad, PAD_FLAGS)) | 0x1_0000;
                wr32(c, at(pad, PAD_FLAGS), word);
            }
        }
        Ok(())
    })
}

// --- ComputerActorRider_HasPathEvent0F. ----------------------------------------------------------

/// `bool ComputerActorRider_HasPathEvent0F(cComputer *this)` (0x10bc98): query up to 12 track
/// events around the rider's track position (slot 1 of the track at `rider + 0xab8`, with the
/// rider's distance `+0x4c0` in `f12` and side `+0x4c4` in `f13`; 16-byte records in lent memory)
/// and answer whether one of the returned ones has type 0xf.
pub fn computer_actor_rider_has_path_event_0f(c: &mut Cpu, this: u32) -> R<bool> {
    lend(c, 0xc0, |c, buf| {
        let rider = vbase(c, at(this, AI_RIDER));
        let (track, side, dist) = read_rider(c, rider, |x| {
            (
                x.ai_path,
                x.path_param.to_bits(),
                x.prev_path_param.to_bits(),
            )
        });
        c.f[13] = side;
        c.f[12] = dist;
        let count = path_vcall(c, track, SLOT_QUERY, &[buf, 12])? as i32;
        for i in 0..count.max(0) as u32 {
            if rd32(c, at(buf, 16 * i)) == PATH_EVENT_0F {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

// --- ComputerActorRider_GetAggressionMode. -------------------------------------------------------

/// `short ComputerActorRider_GetAggressionMode(self, int level, int mode)` (0x10c450): how
/// aggressively a computer rider of difficulty `level` (1..5) plays in race `mode`. Levels 1 and
/// 2: 1 for modes 1 and 2, else 2; level 3: 0 for mode 1, else 1; level 4: 0 for modes 1 and 2,
/// else 1; level 5 and out-of-range levels: 0. (The old body jumps through a table of five
/// entries.)
pub fn computer_actor_rider_get_aggression_mode(level: u32, mode: u32) -> u32 {
    match level.wrapping_sub(1) {
        0 | 1 => {
            if mode == 1 || mode == 2 {
                1
            } else {
                2
            }
        }
        2 => (mode != 1) as u32,
        3 => (mode != 1 && mode != 2) as u32,
        _ => 0,
    }
}

// --- ComputerActorRider_InitDifficulty. ----------------------------------------------------------

/// `void ComputerActorRider_InitDifficulty(cComputer *self)` (0x10c758,
/// `cComputer_updateRiderDifficulty`): read the rider's difficulty level (its motion object's
/// rider-index virtual; -1 meaning level 1) and the mode (the heat number of the game-mode
/// manager at `manager + 0xc0`), set the
/// aggression mode (`GetAggressionMode`), the top-level flag (level 1 in mode 3) and the race flag
/// (race kinds 1, 5 and 6), apply the individual difficulty from the player interface, then the
/// overrides: aggression 0 or 2 for the settings' override 4 or 5, and the max-AI cheat (skills
/// 100 and 1.0, the rider's tune words -100, 100 and 2, top-level flag 1, aggression 2 for levels
/// 1 and 2, else 1) or a course boost of skill B (+25% on track 4, +10% on tracks 2 and 3), clamped
/// to 1.0.
pub fn computer_actor_rider_init_difficulty(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let manager = rd32(c, gp.wrapping_sub(AI_MANAGER_PTR));
    let rider = vbase(c, at(this, AI_RIDER));
    // The AI manager's game-mode manager (`cGameModeMan`): its heat number is the mode.
    let gmm = rd32(c, at(manager, AIM_MODE));
    let mode = read_game_mode_man(c, gmm, |m| m.heat_num) as u32;
    let got = gvcall(c, at(rider, R_IFACE), 0, SLOT_INDEX, &[])? as i32;
    let level = if got > -1 { got as u32 } else { 1 };
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let aggression = gcall(c, GET_AGGRESSION_MODE, [this, level, mode])?;
    let top_level = if level == 1 && mode == 3 { level } else { 0 };
    with_computer_fields(c, own(this), |f| {
        f.path_difficulty = aggression as i16;
        f.should_take_shortcuts = top_level as i32;
    });

    // Race kinds 1, 5 and 6 set the race flag.
    let be = gcall(c, GET_BE_INSTANCE, NO_ARGS)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, GET_BE_INTERFACE, [be, 0])?;
    let kind = c.lb(at(RACE_SETTINGS, RACE_KIND)) as u8;
    let race_flag = matches!(kind, 1 | 5 | 6) as i32;
    with_computer_fields(c, own(this), |f| f.should_be_random = race_flag);

    // The individual difficulty from the player interface.
    let be = gcall(c, GET_BE_INSTANCE, NO_ARGS)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let player = gcall(c, GET_BE_INTERFACE, [be, 1])?;
    let kind = c.lb(at(RACE_SETTINGS, RACE_KIND)) as u8;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let difficulty = gcall(c, GET_DIFFICULTY, [player, (kind == 0) as u32])?;
    crate::computer_2::call_computer_actor_rider_apply_difficulty(c, this, level, difficulty)?;
    let be = gcall(c, GET_BE_INSTANCE, NO_ARGS)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let race = gcall(c, GET_BE_INTERFACE, [be, 0])?;

    // The aggression override: 4 -> 0, 5 -> 2.
    match c.lb(at(RACE_SETTINGS, RACE_OVERRIDE)) as u8 {
        4 => with_computer_fields(c, own(this), |f| f.path_difficulty = 0),
        5 => with_computer_fields(c, own(this), |f| f.path_difficulty = 2),
        _ => {}
    }

    if (rd32(c, CHEATS) >> 2) & 1 != 0 {
        // The max-AI cheat.
        let rider = vbase(c, at(this, AI_RIDER));
        with_computer_fields(c, own(this), |f| {
            f.trick_difficulty = FpuF32::ONE.to_f32();
            f.rider_difficulty = HUNDRED.to_f32();
            f.should_take_shortcuts = 1;
        });
        with_rider(c, rider, |x| x.rubber_band_behind = NEG_HUNDRED.to_f32());
        let rider = vbase(c, at(this, AI_RIDER));
        with_rider(c, rider, |x| x.rubber_band_ahead = HUNDRED.to_f32());
        let rider = vbase(c, at(this, AI_RIDER));
        with_rider(c, rider, |x| x.glue_strength_level = 2);
        let weak = level.wrapping_sub(1) < 2;
        with_computer_fields(c, own(this), |f| {
            f.path_difficulty = if weak { 2 } else { 1 }
        });
        return Ok(());
    }

    // The course boost of skill B: +25% on track 4, +10% on tracks 2 and 3.
    let skill_b =
        |c: &mut Cpu| FpuF32::from_f32(read_computer_fields(c, own(this), |f| f.trick_difficulty));
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let boost = if gcall(c, GET_TRACK, [race])? == 4 {
        Some((skill_b(c), QUARTER))
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    } else if gcall(c, GET_TRACK, [race])? == 2 {
        let skill = skill_b(c);
        Some((skill, lit(c, LIT_COURSE_BOOST)))
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    } else if gcall(c, GET_TRACK, [race])? == 3 {
        let skill = skill_b(c);
        Some((skill, lit(c, LIT_COURSE_BOOST)))
    } else {
        None
    };
    if let Some((skill, factor)) = boost {
        let boosted = (skill + skill * factor).to_f32();
        with_computer_fields(c, own(this), |f| f.trick_difficulty = boosted);
    }
    let skill = skill_b(c);
    if FpuF32::ONE.lt(skill) {
        with_computer_fields(c, own(this), |f| f.trick_difficulty = FpuF32::ONE.to_f32());
    }
    Ok(())
}

// --- ComputerActorRider_SetAttribsForPeak. -------------------------------------------------------

/// `void ComputerActorRider_SetAttribsForPeak(cComputer *self)` (0x10c9a8): set all of the rider's
/// character attributes (interface 3, by the rider's index) for the current track's peak: level 7
/// on peak 2, 4 on peak 1, else 1.
pub fn computer_actor_rider_set_attribs_for_peak(c: &mut Cpu, this: u32) -> R<()> {
    let be = gcall(c, GET_BE_INSTANCE, NO_ARGS)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let attribs = gcall(c, GET_BE_INTERFACE, [be, 3])?;
    let be = gcall(c, GET_BE_INSTANCE, NO_ARGS)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let race = gcall(c, GET_BE_INTERFACE, [be, 0])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let level = if gcall(c, GET_TRACK_PEAK, [race])? == 2 {
        7
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    } else if gcall(c, GET_TRACK_PEAK, [race])? == 1 {
        4
    } else {
        1
    };
    let rider = vbase(c, at(this, AI_RIDER));
    let index = gvcall(c, at(rider, R_IFACE), 0, SLOT_INDEX, &[])?;
    ssx3_game_be::beintplayer_2::call_be_char_int_set_all_attribs(c, attribs, index, level)?;
    Ok(())
}

// --- Rider_ReportRiderHit1 / 2 / 3. --------------------------------------------------------------

/// The shape of `Rider_ReportRiderHit1` and `2`: rider `a` hit rider `b`; play `sound(audio, s1,
/// s2)`, the collision speech `(audio, b, a, kind, variant)`, and add aggression `event` from
/// `b`'s index towards `a`'s.
fn report_rider_hit(
    c: &mut Cpu,
    a: u32,
    b: u32,
    sound: (u32, u32, u32),
    speech: (u32, u32),
    event: u32,
) -> R<()> {
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, sound.0, [audio, sound.1, sound.2])?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    c.g[T0][0] = sx(speech.1);
    gcall(c, SPEECH_COLLISION, [audio, b, a, speech.0])?;
    let aggression = gcall(c, AGGRESSION_GET_INSTANCE, NO_ARGS)?;
    let index_b = gvcall(c, at(b, R_IFACE), 0, SLOT_INDEX, &[])?;
    let index_a = gvcall(c, at(a, R_IFACE), 0, SLOT_INDEX, &[])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, ADD_AGGRESSION, [aggression, index_b, index_a, event])?;
    Ok(())
}

/// `void Rider_ReportRiderHit1(Rider *a, Rider *b)` (0x10e2e8): rider `a` hit rider `b`: the
/// collision sound `(a, b)`, the collision speech (kind 1, variant 1), aggression event 1.
pub fn rider_report_rider_hit1(c: &mut Cpu, a: u32, b: u32) -> R<()> {
    report_rider_hit(c, a, b, (PLAY_COLLISION_SOUND, a, b), (1, 1), 1)
}

/// `void Rider_ReportRiderHit2(Rider *a, Rider *b)` (0x10e3a8): a bump: the bump sound `(b, a)`,
/// the collision speech (kind 0, variant 0), aggression event 2.
pub fn rider_report_rider_hit2(c: &mut Cpu, a: u32, b: u32) -> R<()> {
    report_rider_hit(c, a, b, (PLAY_BUMP_SOUND, b, a), (0, 0), 2)
}

/// `void Rider_ReportRiderHit3(Rider *a, Rider *b)` (0x10e468): rider `b` knocked rider `a` down:
/// the bump sound `(b, a)`, the collision speech (kind 0, variant 1), the hit-boost sound for `b`,
/// aggression event 3 from `b` towards `a`, then `b`'s knockdown metric and the boost it earns
/// (kind 2, the amount the metric answered in `f0`, passed in `f12`).
pub fn rider_report_rider_hit3(c: &mut Cpu, a: u32, b: u32) -> R<()> {
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, PLAY_BUMP_SOUND, [audio, b, a])?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    c.g[T0][0] = 1;
    gcall(c, SPEECH_COLLISION, [audio, b, a, 0])?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, PLAY_HIT_BOOST_SOUND, [audio, b])?;
    let aggression = gcall(c, AGGRESSION_GET_INSTANCE, NO_ARGS)?;
    let index_b = gvcall(c, at(b, R_IFACE), 0, SLOT_INDEX, &[])?;
    let index_a = gvcall(c, at(a, R_IFACE), 0, SLOT_INDEX, &[])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, ADD_AGGRESSION, [aggression, index_b, index_a, 3])?;
    let metrix = read_rider(c, b, |x| x.metrix);
    crate::ridermetrix_3::call_on_knockdown_opponent(c, metrix)?;
    crate::computer_3::call_rider_add_boost(c, b, 2, c.f[0])?;
    Ok(())
}

// --- Rider_v13 / Rider_v14. ----------------------------------------------------------------------

/// The shape of `Rider_v13` and `Rider_v14`: add `amount` to the rider's float `field`, play
/// rider sound `kind` at volume 1.0 (`f12`) and the arcade speech line `line`.
fn rider_sfx_event(
    c: &mut Cpu,
    rider: u32,
    amount: FpuF32,
    field: fn(&mut Rider) -> &mut f32,
    kind: u32,
    line: u32,
) -> R<()> {
    with_rider(c, rider, |x| {
        let f = field(x);
        *f = (FpuF32::from_f32(*f) + amount).to_f32();
    });
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    c.f[12] = FpuF32::ONE.0;
    gcall(c, PLAY_RIDER_SFX, [audio, kind, rider])?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, ARCADE_SAY, [audio, rider, line])?;
    Ok(())
}

/// `void Rider_v13(Rider *self, float amount)` (0x10e770): add `amount` to the float at `+0x2e8`,
/// play rider sound 0 and arcade line 1.
pub fn rider_v13(c: &mut Cpu, rider: u32, amount: FpuF32) -> R<()> {
    rider_sfx_event(c, rider, amount, |x| &mut x.power_up_boost_timer, 0, 1)
}

/// `void Rider_v14(Rider *self, float amount)` (0x10e7d0): add `amount` to the float at `+0x2ec`,
/// play rider sound 1 and arcade line 2.
pub fn rider_v14(c: &mut Cpu, rider: u32, amount: FpuF32) -> R<()> {
    rider_sfx_event(c, rider, amount, |x| &mut x.power_up_trick_timer, 1, 2)
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Put the caller's return address back (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_computer_actor_rider_load_state(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_load_state)
}

fn e_computer_actor_rider_load_state(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_load_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_think_board_press(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_think_board_press)
}

fn e_computer_actor_rider_think_board_press(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_think_board_press(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_think_railslide(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_think_railslide)
}

fn e_computer_actor_rider_think_railslide(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_think_railslide(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_has_path_event_0f(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_has_path_event_0f)
}

fn e_computer_actor_rider_has_path_event_0f(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        computer_actor_rider_has_path_event_0f(c, a.w(0))? as u32,
    ))
}

fn a_computer_actor_rider_get_aggression_mode(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_get_aggression_mode)
}

fn e_computer_actor_rider_get_aggression_mode(c: &mut Cpu, a: &Args) -> Done {
    let v = computer_actor_rider_get_aggression_mode(a.w(1), a.w(2));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_computer_actor_rider_init_difficulty(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_init_difficulty)
}

fn e_computer_actor_rider_init_difficulty(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_init_difficulty(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_set_attribs_for_peak(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_set_attribs_for_peak)
}

fn e_computer_actor_rider_set_attribs_for_peak(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_set_attribs_for_peak(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_report_rider_hit1(c: &mut Cpu) {
    adapt(c, e_rider_report_rider_hit1)
}

fn e_rider_report_rider_hit1(c: &mut Cpu, a: &Args) -> Done {
    rider_report_rider_hit1(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_report_rider_hit2(c: &mut Cpu) {
    adapt(c, e_rider_report_rider_hit2)
}

fn e_rider_report_rider_hit2(c: &mut Cpu, a: &Args) -> Done {
    rider_report_rider_hit2(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_report_rider_hit3(c: &mut Cpu) {
    adapt(c, e_rider_report_rider_hit3)
}

fn e_rider_report_rider_hit3(c: &mut Cpu, a: &Args) -> Done {
    rider_report_rider_hit3(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_v13(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let amount = FpuF32(c.f[12]);
    let r = rider_v13(c, arg(c, 0), amount);
    done_void(c, ra, r);
}

fn a_rider_v14(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let amount = FpuF32(c.f[12]);
    let r = rider_v14(c, arg(c, 0), amount);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// ComputerActorRider_InitDifficulty called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_init_difficulty(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010c758;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_init_difficulty)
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
        let ra = c.g[RA][0];
        let r = computer_actor_rider_init_difficulty(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_SetAttribsForPeak called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_set_attribs_for_peak(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010c9a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_set_attribs_for_peak)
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
        let ra = c.g[RA][0];
        let r = computer_actor_rider_set_attribs_for_peak(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_GetAggressionMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_get_aggression_mode(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010c450;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_get_aggression_mode)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = computer_actor_rider_get_aggression_mode(x1, x2);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_a8e8,
        a_computer_actor_rider_load_state,
        "ComputerActorRider_LoadState",
    ),
    (
        0x0010_ad78,
        a_computer_actor_rider_think_board_press,
        "ComputerActorRider_ThinkBoardPress",
    ),
    (
        0x0010_aed8,
        a_computer_actor_rider_think_railslide,
        "ComputerActorRider_ThinkRailslide",
    ),
    (
        0x0010_bc98,
        a_computer_actor_rider_has_path_event_0f,
        "ComputerActorRider_HasPathEvent0F",
    ),
    (
        0x0010_c450,
        a_computer_actor_rider_get_aggression_mode,
        "ComputerActorRider_GetAggressionMode",
    ),
    (
        0x0010_c758,
        a_computer_actor_rider_init_difficulty,
        "ComputerActorRider_InitDifficulty",
    ),
    (
        0x0010_c9a8,
        a_computer_actor_rider_set_attribs_for_peak,
        "ComputerActorRider_SetAttribsForPeak",
    ),
    (
        0x0010_e2e8,
        a_rider_report_rider_hit1,
        "Rider_ReportRiderHit1",
    ),
    (
        0x0010_e3a8,
        a_rider_report_rider_hit2,
        "Rider_ReportRiderHit2",
    ),
    (
        0x0010_e468,
        a_rider_report_rider_hit3,
        "Rider_ReportRiderHit3",
    ),
    (0x0010_e770, a_rider_v13, "Rider_v13"),
    (0x0010_e7d0, a_rider_v14, "Rider_v14"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The actor's raw offsets the fixtures write (the typed fields sit at `OWN_FIELDS` + ...).
    const AI_MARKER_DIST: u32 = 0xdf0;
    const AI_LEAN: u32 = 0xe38;
    const AI_SKILL_B: u32 = 0xdfc;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, elf_image, fill};

    /// The gate word of this unit's fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0x6240;
    const MAGIC: u32 = 0x5e07_0024;

    // Fake call counters (words at `CNT`) and record slots (`REC + 0x100 * k`).
    const C_READ: u32 = 0;
    const C_BASE: u32 = 1;
    const C_MARKER: u32 = 2;
    const C_TARGET: u32 = 3;
    const C_STEER: u32 = 4;
    const C_JUMP: u32 = 5;
    const C_PLAN: u32 = 6;
    const C_SPEED: u32 = 7;
    const C_LAYER: u32 = 8;
    const C_QUERY: u32 = 9;
    const C_DIFF: u32 = 10;
    const C_TRACK: u32 = 11;
    const C_AGGR: u32 = 12;
    const C_APPLY: u32 = 13;
    const C_LEVEL: u32 = 14;
    const C_PEAK: u32 = 15;
    const C_SETALL: u32 = 16;
    const C_COLL: u32 = 17;
    const C_BUMP: u32 = 18;
    const C_BOOST_SOUND: u32 = 19;
    const C_SPEECH: u32 = 20;
    const C_ADD_AGGR: u32 = 21;
    const C_KNOCK: u32 = 22;
    const C_ADD_BOOST: u32 = 23;
    const C_SFX: u32 = 24;
    const C_SAY: u32 = 25;
    const C_IFACE: u32 = 26;

    /// Fixture data (`DATA + 0x10000..0x40000`).
    const F: u32 = DATA + 0x10000;
    const TBL: u32 = DATA + 0x30000;
    const REC: u32 = DATA + 0x3a000;
    const CNT: u32 = DATA + 0x3f000;
    const RET: u32 = DATA + 0x3f100;

    // The answer tables (eight words each; the events 24, the jump outputs five tables).
    const T_IDX: u32 = TBL;
    const T_MARK: u32 = TBL + 0x20;
    const T_DIR: u32 = TBL + 0x40;
    const T_STEER: u32 = TBL + 0x60;
    const T_FOUND: u32 = TBL + 0x80;
    const T_SFOUND: u32 = TBL + 0xa0;
    const T_SOUT: u32 = TBL + 0xc0;
    const T_LAYER: u32 = TBL + 0xe0;
    const T_COUNT: u32 = TBL + 0x100;
    const T_DIFFICULTY: u32 = TBL + 0x120;
    const T_TRACK: u32 = TBL + 0x140;
    const T_AGGR: u32 = TBL + 0x160;
    const T_LEVEL: u32 = TBL + 0x180;
    const T_PEAK: u32 = TBL + 0x1a0;
    const T_KNOCK: u32 = TBL + 0x1c0;
    const T_EVENT: u32 = TBL + 0x200;
    const T_OUT: u32 = TBL + 0x400;

    // The objects.
    const THIS: u32 = F;
    const RIDER: u32 = F + 0x1000;
    const R_UP: u32 = 0x1a0;
    const R_VELOCITY: u32 = 0x1e0;
    const R_STATE: u32 = 0x328;
    const R_METRIX: u32 = 0x790;
    const R_TRACK: u32 = 0xab8;
    const R_SCORE_A: u32 = 0x2e8;
    const R_SCORE_B: u32 = 0x2ec;
    const RIDER_B: u32 = F + 0x2000;
    const TRACK: u32 = F + 0x3000;
    /// The path's vtable word (`PathCore::vtable`) and the fixture's vtable.
    const TRACK_VT: u32 = 0x34;
    const TRACK_VT_ADDR: u32 = F + 0x3100;
    const VT: u32 = F + 0x3200;
    const STREAM: u32 = F + 0x3300;
    const STREAM_VT: u32 = F + 0x3340;
    const PAD: u32 = F + 0x3400;
    const MANAGER: u32 = F + 0x3440;
    /// The game-mode manager (`cGameModeMan`, 0xa0 bytes: nothing else in its extent).
    const MODE_HOLDER: u32 = F + 0x3800;
    const AUDIO: u32 = F + 0x3580;
    const AGGR: u32 = F + 0x35c0;
    const METRIX: u32 = F + 0x3600;
    const BE: u32 = F + 0x3640;
    const IF_RACE: u32 = F + 0x3680;
    const IF_PLAYER: u32 = F + 0x36c0;
    const IF_ATTRIBS: u32 = F + 0x3700;

    /// Guest functions the fixtures' vtables point at (all faked here): the stream's `Read`, the
    /// track's query, the rider index of the hit tests (the answer depends on `this`) and the rider
    /// index of the difficulty tests (a table answer).
    const FN_READ: u32 = 0x0014_0700;
    const FN_QUERY: u32 = 0x0014_06b0;
    const FN_INDEX_THIS: u32 = 0x0014_06f0;
    const FN_INDEX_TABLE: u32 = 0x0014_06f8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// A float's bits from a pool of ordinary values and zeros, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 12 == 0 {
            return r.edge_f32();
        }
        const POOL: [f32; 16] = [
            0.0, 0.0, 1.0, -1.0, 2.0, -2.0, 0.5, -0.5, 3.0, -3.0, 100.0, -100.0, 0.25, 7.0, 0.3,
            -0.8,
        ];
        POOL[r.next_u32() as usize % POOL.len()].to_bits()
    }

    /// A float from `pool`, now and then arbitrary edge bits.
    fn rp(r: &mut Rng, pool: &[f32]) -> u32 {
        if r.next_u32() % 16 == 0 {
            return r.edge_f32();
        }
        pool[r.next_u32() as usize % pool.len()].to_bits()
    }

    fn rq(c: &mut Cpu, r: &mut Rng, a: u32) {
        for k in 0..4 {
            let v = rf(r);
            put32(c, a + 4 * k, v);
        }
    }

    fn put_lit(c: &mut Cpu, off: u32, v: f32) {
        put32(c, GAME_GP - off, v.to_bits());
    }

    /// The vtable slot `slot` of `vt` (`{ short delta; short; fn }`) at a random aligned `this`
    /// delta, pointing at `f`.
    fn put_slot(c: &mut Cpu, r: &mut Rng, vt: u32, slot: u32, f: u32) {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(vt + slot * 8, delta as u16);
        put32(c, vt + slot * 8 + 4, f);
    }

    /// The old body's result word, stored where the typed side's wrapper stores it.
    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RET, v);
    }

    fn new_has_path(c: &mut Cpu) {
        a_computer_actor_rider_has_path_event_0f(c);
        store_v0(c);
    }

    fn new_aggr(c: &mut Cpu) {
        a_computer_actor_rider_get_aggression_mode(c);
        store_v0(c);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0024_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fix(c, &mut r);
                maybe_adopt(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// About half of the runs (a hash of the seed, so it does not follow the fixtures' cases),
    /// after every raw write of the fixture: the actor's `_vb$6cRider` word (when it names
    /// `RIDER`) and the game-mode manager (when the AI manager names it) are live typed objects
    /// with wrong bytes behind them.
    fn maybe_adopt(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 0 {
            return;
        }
        if c.bus.read32(THIS + AI_RIDER) == RIDER {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, THIS + AI_RIDER);
        }
        if c.bus.read32(MANAGER + AIM_MODE) == MODE_HOLDER {
            crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, MODE_HOLDER);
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

    fn reg(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// A pointer into the stack window as one token: the two sides lay their stack buffers out
    /// differently.
    fn tok(p: u32) -> u32 {
        if (STACK - 0x4000..STACK).contains(&p) {
            0x5ac
        } else {
            p
        }
    }

    /// Record the words `vals` of the next call of fake `k` (stack pointers as [`tok`]); the call
    /// index is returned.
    fn record(c: &mut Cpu, k: u32, vals: &[u32]) -> u32 {
        let n = next_call(c, k);
        let base = REC + 0x100 * k + 0x20 * (n % 8);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(base + 4 * i as u32, tok(*v));
        }
        n
    }

    /// Table word `n % 8` of `table`.
    fn word(c: &mut Cpu, table: u32, n: u32) -> u32 {
        c.bus.read32(table + 4 * (n % 8))
    }

    /// `Stream::Read(this, buf, size)`: records the call and loads a think index into the AI
    /// block (`this + 0xf38` is `buf + 0x148`), so the typed body must read it after the call.
    fn fake_read(c: &mut Cpu) {
        let (a0, a1, a2) = (reg(c, A0), reg(c, A1), reg(c, A2));
        let n = record(c, C_READ, &[a0, a1, a2]);
        let v = word(c, T_IDX, n);
        c.bus.write16(a1 + 0x148, v as u16);
        answer(c, 0);
    }

    fn fake_base(c: &mut Cpu) {
        let (a0, a1) = (reg(c, A0), reg(c, A1));
        record(c, C_BASE, &[a0, a1]);
        answer(c, 0);
    }

    /// `FindBoardPressMarker(self, &direction)`: writes the direction, answers the marker flag.
    fn fake_marker(c: &mut Cpu) {
        let (a0, a1) = (reg(c, A0), reg(c, A1));
        let n = record(c, C_MARKER, &[a0, a1]);
        let d = word(c, T_DIR, n);
        c.bus.write32(a1, d);
        let v = word(c, T_MARK, n);
        answer(c, v);
    }

    fn fake_target(c: &mut Cpu) {
        let (a0, a1) = (reg(c, A0), reg(c, A1));
        record(c, C_TARGET, &[a0, a1]);
        answer(c, 0);
    }

    fn fake_steer(c: &mut Cpu) {
        let (a0, a1) = (reg(c, A0), reg(c, A1));
        let n = record(c, C_STEER, &[a0, a1]);
        let v = word(c, T_STEER, n);
        answer_f(c, v);
    }

    /// `FindJumpMarker`: records `a0`..`a3` and `t0`..`t2`, writes the five out words, answers.
    fn fake_jump(c: &mut Cpu) {
        let regs = [A0, A1, A2, A3, T0, T1, T2].map(|r| reg(c, r));
        let n = record(c, C_JUMP, &regs);
        // As the real one: without a marker the out words stay as they are.
        let found = word(c, T_FOUND, n);
        if found != 0 {
            for (k, out) in regs[2..].iter().enumerate() {
                let v = word(c, T_OUT + 0x20 * k as u32, n);
                c.bus.write32(*out, v);
            }
        }
        answer(c, found);
    }

    /// `PlanAirTricks`: records `a0`..`a3` and `t0`.
    fn fake_plan(c: &mut Cpu) {
        let regs = [A0, A1, A2, A3, T0].map(|r| reg(c, r));
        record(c, C_PLAN, &regs);
        answer(c, 0);
    }

    /// `FindSpeedMarker(self, dist, &out)`.
    fn fake_speed(c: &mut Cpu) {
        let regs = [A0, A1, A2].map(|r| reg(c, r));
        let n = record(c, C_SPEED, &regs);
        let v = word(c, T_SOUT, n);
        c.bus.write32(regs[2], v);
        let v = word(c, T_SFOUND, n);
        answer(c, v);
    }

    fn fake_layer(c: &mut Cpu) {
        let (a0, a1) = (reg(c, A0), reg(c, A1));
        let n = record(c, C_LAYER, &[a0, a1]);
        let v = word(c, T_LAYER, n);
        answer(c, v);
    }

    /// The track's query: records `a0`..`a2`, `f12`, `f13`, writes the twelve event records,
    /// answers how many there are.
    fn fake_query(c: &mut Cpu) {
        let (a0, a1, a2) = (reg(c, A0), reg(c, A1), reg(c, A2));
        let (f12, f13) = (c.f[12], c.f[13]);
        let n = record(c, C_QUERY, &[a0, a1, a2, f12, f13]);
        for i in 0..12 {
            let v = c.bus.read32(T_EVENT + 4 * ((3 * n + i) % 24));
            c.bus.write32(a1 + 16 * i, v);
        }
        let v = word(c, T_COUNT, n);
        answer(c, v);
    }

    fn fake_difficulty(c: &mut Cpu) {
        let (a0, a1) = (reg(c, A0), reg(c, A1));
        let n = record(c, C_DIFF, &[a0, a1]);
        let v = word(c, T_DIFFICULTY, n);
        answer(c, v);
    }

    fn fake_track(c: &mut Cpu) {
        let a0 = reg(c, A0);
        let n = record(c, C_TRACK, &[a0]);
        let v = word(c, T_TRACK, n);
        answer(c, v);
    }

    fn fake_aggr(c: &mut Cpu) {
        let regs = [A0, A1, A2].map(|r| reg(c, r));
        let n = record(c, C_AGGR, &regs);
        let v = word(c, T_AGGR, n);
        answer(c, v);
    }

    fn fake_apply(c: &mut Cpu) {
        let regs = [A0, A1, A2].map(|r| reg(c, r));
        record(c, C_APPLY, &regs);
        answer(c, 0);
    }

    /// The rider-index virtual of the difficulty tests: a table answer.
    fn fake_level(c: &mut Cpu) {
        let a0 = reg(c, A0);
        let n = record(c, C_LEVEL, &[a0]);
        let v = word(c, T_LEVEL, n);
        answer(c, v);
    }

    fn fake_peak(c: &mut Cpu) {
        let a0 = reg(c, A0);
        let n = record(c, C_PEAK, &[a0]);
        let v = word(c, T_PEAK, n);
        answer(c, v);
    }

    fn fake_set_all(c: &mut Cpu) {
        let regs = [A0, A1, A2].map(|r| reg(c, r));
        record(c, C_SETALL, &regs);
        answer(c, 0);
    }

    /// The interface getter: the interface the index names.
    fn fake_interface(c: &mut Cpu) {
        let (a0, a1) = (reg(c, A0), reg(c, A1));
        record(c, C_IFACE, &[a0, a1]);
        let v = match a1 {
            0 => IF_RACE,
            1 => IF_PLAYER,
            _ => IF_ATTRIBS,
        };
        answer(c, v);
    }

    fn fake_sound(c: &mut Cpu, k: u32) {
        let regs = [A0, A1, A2].map(|r| reg(c, r));
        record(c, k, &regs);
        answer(c, 0);
    }

    fn fake_speech(c: &mut Cpu) {
        let regs = [A0, A1, A2, A3, T0].map(|r| reg(c, r));
        record(c, C_SPEECH, &regs);
        answer(c, 0);
    }

    fn fake_add_aggr(c: &mut Cpu) {
        let regs = [A0, A1, A2, A3].map(|r| reg(c, r));
        record(c, C_ADD_AGGR, &regs);
        answer(c, 0);
    }

    fn fake_knock(c: &mut Cpu) {
        let a0 = reg(c, A0);
        let n = record(c, C_KNOCK, &[a0]);
        let v = word(c, T_KNOCK, n);
        answer_f(c, v);
    }

    fn fake_add_boost(c: &mut Cpu) {
        let (a0, a1, f12) = (reg(c, A0), reg(c, A1), c.f[12]);
        record(c, C_ADD_BOOST, &[a0, a1, f12]);
        answer(c, 0);
    }

    fn fake_sfx(c: &mut Cpu) {
        let (a0, a1, a2, f12) = (reg(c, A0), reg(c, A1), reg(c, A2), c.f[12]);
        record(c, C_SFX, &[a0, a1, a2, f12]);
        answer(c, 0);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                for k in 0..32 {
                    c.bus.write32(CNT + 4 * k, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_base_slot s00 OVERRIDE_00111D98 f_00111d98__generated |c| fake_base(c);
        fake_read_slot s01 OVERRIDE_00140700 f_00140700__generated |c| fake_read(c);
        fake_marker_slot s00 OVERRIDE_0010BBF8 f_0010bbf8__generated |c| fake_marker(c);
        fake_target_slot s00 OVERRIDE_00100610 f_00100610__generated |c| fake_target(c);
        fake_steer_slot s00 OVERRIDE_00100348 f_00100348__generated |c| fake_steer(c);
        fake_jump_slot s00 OVERRIDE_0010B980 f_0010b980__generated |c| fake_jump(c);
        fake_plan_slot s00 OVERRIDE_0010BFA8 f_0010bfa8__generated |c| fake_plan(c);
        fake_speed_slot s00 OVERRIDE_0010BB18 f_0010bb18__generated |c| fake_speed(c);
        fake_layer_slot s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| fake_layer(c);
        fake_query_slot s01 OVERRIDE_001406B0 f_001406b0__generated |c| fake_query(c);
        fake_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| answer(c, BE);
        fake_interface_slot s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| fake_interface(c);
        fake_difficulty_slot s01 OVERRIDE_00147CB8 f_00147cb8__generated |c| fake_difficulty(c);
        fake_track_slot s01 OVERRIDE_00144BE0 f_00144be0__generated |c| fake_track(c);
        fake_peak_slot s01 OVERRIDE_00144C98 f_00144c98__generated |c| fake_peak(c);
        fake_set_all_slot s01 OVERRIDE_00148AA8 f_00148aa8__generated |c| fake_set_all(c);
        fake_aggr_slot s00 OVERRIDE_0010C450 f_0010c450__generated |c| fake_aggr(c);
        fake_apply_slot s00 OVERRIDE_0010C4F8 f_0010c4f8__generated |c| fake_apply(c);
        fake_index_this s01 OVERRIDE_001406F0 f_001406f0__generated |c| {
            let v = reg(c, A0) ^ 0x1234_5678;
            answer(c, v)
        };
        fake_index_table s01 OVERRIDE_001406F8 f_001406f8__generated |c| fake_level(c);
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated |c| answer(c, AUDIO);
        fake_coll s08 OVERRIDE_00298488 f_00298488__generated |c| fake_sound(c, C_COLL);
        fake_bump s08 OVERRIDE_00298138 f_00298138__generated |c| fake_sound(c, C_BUMP);
        fake_boost_sound s08 OVERRIDE_00298D00 f_00298d00__generated |c| {
            let (a0, a1) = (reg(c, A0), reg(c, A1));
            record(c, C_BOOST_SOUND, &[a0, a1]);
            answer(c, 0)
        };
        fake_speech_slot s08 OVERRIDE_002A0A30 f_002a0a30__generated |c| fake_speech(c);
        fake_aggr_inst s01 OVERRIDE_00155A50 f_00155a50__generated |c| answer(c, AGGR);
        fake_add_aggr_slot s01 OVERRIDE_00155BF0 f_00155bf0__generated |c| fake_add_aggr(c);
        fake_knock_slot s00 OVERRIDE_00119400 f_00119400__generated |c| fake_knock(c);
        fake_add_boost_slot s00 OVERRIDE_0010E098 f_0010e098__generated |c| fake_add_boost(c);
        fake_sfx_slot s08 OVERRIDE_0029CED8 f_0029ced8__generated |c| fake_sfx(c);
        fake_say s08 OVERRIDE_002A3B18 f_002a3b18__generated |c| fake_sound(c, C_SAY);
    }

    /// The answer tables the fakes read, from the seed's random stream.
    fn tables(c: &mut Cpu, r: &mut Rng) {
        for k in 0..8 {
            let v = pick(r, &[0, 1, 2, 3, 0xffff, 0x40, 0x1f, 0x8000]);
            put32(c, T_IDX + 4 * k, v);
            let v = pick(r, &[0, 1, 1, 7]);
            put32(c, T_MARK + 4 * k, v);
            let v = pick(r, &[0, 1, 0xffff_ffff, 5]);
            put32(c, T_DIR + 4 * k, v);
            let v = rp(r, &[0.0, 0.5, -0.5, 1.0, -1.0, 2.0, -2.0, 0.03, 100.0, 7.5]);
            put32(c, T_STEER + 4 * k, v);
            let v = pick(r, &[0, 1, 1, 3]);
            put32(c, T_FOUND + 4 * k, v);
            for j in 0..5 {
                let v = pick(r, &[0, 1, 5, 0x1234, 0xffff_ffff]);
                put32(c, T_OUT + 0x20 * j + 4 * k, v);
            }
            let v = pick(r, &[0, 1, 1, 2]);
            put32(c, T_SFOUND + 4 * k, v);
            let v = pick(r, &[0, 1, 9]);
            put32(c, T_SOUT + 4 * k, v);
            let v = pick(r, &[0xe, 0xe, 1, 0, 0x1f]);
            put32(c, T_LAYER + 4 * k, v);
            let v = pick(r, &[0, 1, 3, 12, 5, 0xffff_ffff, 2, 12]);
            put32(c, T_COUNT + 4 * k, v);
            let v = pick(r, &[0, 1, 2, 5, 0xffff_ffff]);
            put32(c, T_DIFFICULTY + 4 * k, v);
            let v = pick(r, &[4, 2, 3, 0, 1, 4, 2, 3]);
            put32(c, T_TRACK + 4 * k, v);
            let v = pick(r, &[0, 1, 2, 3, 0x12345]);
            put32(c, T_AGGR + 4 * k, v);
            let v = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4, 5, 6]);
            put32(c, T_LEVEL + 4 * k, v);
            let v = pick(r, &[2, 1, 0, 3, 2, 1, 7, 0xffff_ffff]);
            put32(c, T_PEAK + 4 * k, v);
            let v = rf(r);
            put32(c, T_KNOCK + 4 * k, v);
        }
        for k in 0..24 {
            let v = pick(r, &[0, 1, 5, 0xf, 2, 0xe, 0x10, 0xf, 0, 3]);
            put32(c, T_EVENT + 4 * k, v);
        }
    }

    // --- LoadState. --------------------------------------------------------------------------------

    /// Straight-line: the stream's vtable at a random `this` delta, the loaded think index from a
    /// table (0, 1, 2, 3, -1, 0x40, 0x1f, 0x8000 = -32768), the table entries random words.
    #[test]
    fn computer_actor_rider_load_state_boundary() {
        run(
            a_computer_actor_rider_load_state,
            0x0010_a8e8,
            300,
            &|c, r| {
                arm(c);
                tables(c, r);
                fill(c, r, THIS, 0x400);
                fill(c, r, THINK_TABLE, 0x100);
                put32(c, STREAM, STREAM_VT);
                put_slot(c, r, STREAM_VT, SLOT_READ, FN_READ);
                args(c, &[THIS, STREAM]);
            },
        );
    }

    // --- ThinkBoardPress. --------------------------------------------------------------------------

    /// Every branch: a marker and none; the direction word zero and nonzero (lean +1 / -1); the
    /// steering from a table (zero, small, large, negative); the balance `clamp(2 * z, -1, 1)`
    /// below -1, inside, above 1, and inside / outside the dead zone (0.1) including the zero
    /// vector and edge floats; random pad words.
    #[test]
    fn computer_actor_rider_think_board_press_boundary() {
        run(
            a_computer_actor_rider_think_board_press,
            0x0010_ad78,
            1500,
            &|c, r| {
                arm(c);
                tables(c, r);
                fill(c, r, THIS, 0x400);
                fill(c, r, RIDER, 0x400);
                fill(c, r, PAD, 4);
                put32(c, THIS + AI_RIDER, RIDER);
                rq(c, r, RIDER + R_UP);
                put_lit(c, LIT_PRESS_DEAD_ZONE, 0.1);
                args(c, &[THIS, PAD]);
            },
        );
    }

    // --- ThinkRailslide. ---------------------------------------------------------------------------

    /// The adapter with other leftovers on the stack than the original finds (0): without a
    /// marker, marker bit 2 (`to_rail`) must not come from there.
    fn think_railslide_on_used_stack(c: &mut Cpu) {
        for a in (STACK - 0x400..STACK).step_by(4) {
            c.bus.write32(a, 0xffff_ffff);
        }
        a_computer_actor_rider_think_railslide(c);
    }

    /// Every branch: a jump marker found with a trick to plan (the plan call with its five
    /// registers) and without (the trick word zero) and none found; the balance as above with the
    /// dead zone 0.1; the rider in states 3, 4 and others (lean skipped or taken), the layer
    /// animation 0xe or not, the lean side negative, positive, zero and edge floats; the speed
    /// marker found with the out word zero and nonzero, the rider's speed (random vectors, zero
    /// included) below and above the marker's speed minus the margin (2.0), none found.
    #[test]
    fn computer_actor_rider_think_railslide_boundary() {
        run(think_railslide_on_used_stack, 0x0010_aed8, 3000, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, THIS, 0x400);
            fill(c, r, RIDER, 0x400);
            fill(c, r, PAD, 4);
            put32(c, THIS + AI_RIDER, RIDER);
            rq(c, r, RIDER + R_UP);
            rq(c, r, RIDER + R_VELOCITY);
            let state = pick(r, &[3, 4, 0, 1, 2, 5, 0xffff_ffff]);
            put32(c, RIDER + R_STATE, state);
            let m = rp(r, &[0.0, 1.0, 5.0, 10.0, -3.0, 2.0, 100.0]);
            put32(c, THIS + AI_MARKER_DIST, m);
            let lean = rf(r);
            put32(c, THIS + AI_LEAN, lean);
            put_lit(c, LIT_RAIL_DEAD_ZONE, 0.1);
            put_lit(c, LIT_RAIL_SPEED_MARGIN, 2.0);
            args(c, &[THIS, PAD]);
        });
    }

    // --- HasPathEvent0F. ---------------------------------------------------------------------------

    /// Every branch: the query's count zero, negative, in 1..12 (the 0xf record before, at and after
    /// the count: events past the count are not looked at) and 12; the track's vtable at a random
    /// `this` delta, `f12` / `f13` recorded.
    #[test]
    fn computer_actor_rider_has_path_event_0f_boundary() {
        run(new_has_path, 0x0010_bc98, 800, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, THIS, 0x400);
            fill(c, r, RIDER, 0x400);
            fill(c, r, TRACK, 0x40);
            put32(c, THIS + AI_RIDER, RIDER);
            put32(c, RIDER + R_TRACK, TRACK);
            put32(c, TRACK + TRACK_VT, TRACK_VT_ADDR);
            put_slot(c, r, TRACK_VT_ADDR, SLOT_QUERY, FN_QUERY);
            args(c, &[THIS]);
        });
    }

    // --- GetAggressionMode. ------------------------------------------------------------------------

    /// Every level (0..6, -1, a large one) with every mode (-1..4): the jump table is the game's
    /// (the ELF image).
    #[test]
    fn computer_actor_rider_get_aggression_mode_boundary() {
        run(new_aggr, 0x0010_c450, 600, &|c, r| {
            elf_image(c);
            let level = pick(r, &[0, 1, 2, 3, 4, 5, 6, 0xffff_ffff, 100, 1, 2, 3, 4]);
            let mode = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4, 1, 2]);
            args(c, &[THIS, level, mode]);
        });
    }

    // --- InitDifficulty. ---------------------------------------------------------------------------

    /// Every branch: the rider index -1 (level 1) and 0..6; the world mode 0..4 (the top-level flag
    /// for level 1 in mode 3); race kinds 0 (the player difficulty's `is_race`), 1, 5, 6 (race flag),
    /// others and a negative byte; the override byte 0, 4, 5, other; the max-AI cheat bit set (levels
    /// 1 and 2: aggression 2, else 1) and clear; tracks 4, 2, 3 and none (the course boost through
    /// the three track calls) with skill B from a pool (below and above 1.0 after the boost, edge
    /// floats). The fake aggression answers a table (stored as a halfword).
    #[test]
    fn computer_actor_rider_init_difficulty_boundary() {
        run(
            a_computer_actor_rider_init_difficulty,
            0x0010_c758,
            3000,
            &|c, r| {
                arm(c);
                tables(c, r);
                fill(c, r, THIS, 0x400);
                fill(c, r, RIDER, 0x400);
                put32(c, THIS + AI_RIDER, RIDER);
                put32(c, RIDER + R_IFACE, VT);
                put_slot(c, r, VT, SLOT_INDEX, FN_INDEX_TABLE);
                put32(c, GAME_GP - AI_MANAGER_PTR, MANAGER);
                put32(c, MANAGER + AIM_MODE, MODE_HOLDER);
                let mode = pick(r, &[0, 1, 2, 3, 3, 4]);
                put32(c, MODE_HOLDER, mode);
                let kind = pick(r, &[0, 1, 2, 3, 5, 6, 7, 0xff]);
                c.bus.write8(RACE_SETTINGS + RACE_KIND, kind as u8);
                let over = pick(r, &[0, 4, 5, 9]);
                c.bus.write8(RACE_SETTINGS + RACE_OVERRIDE, over as u8);
                let cheats = pick(r, &[0, 4, 0x1b, 0xffff_ffff, 0x10, 0]);
                put32(c, CHEATS, cheats);
                let skill = rp(
                    r,
                    &[0.0, 0.5, 0.75, 0.9, 0.95, 1.0, 1.5, -1.0, 0.25, 0.8, 0.85],
                );
                put32(c, THIS + AI_SKILL_B, skill);
                put_lit(c, LIT_COURSE_BOOST, 0.1);
                args(c, &[THIS]);
            },
        );
    }

    // --- SetAttribsForPeak. ------------------------------------------------------------------------

    /// Every branch: the peak 2 (level 7), 1 (level 4: a second peak call) and others (level 1,
    /// with a negative and a large peak); the interface 3 and the rider index recorded.
    #[test]
    fn computer_actor_rider_set_attribs_for_peak_boundary() {
        run(
            a_computer_actor_rider_set_attribs_for_peak,
            0x0010_c9a8,
            400,
            &|c, r| {
                arm(c);
                tables(c, r);
                fill(c, r, THIS, 0x400);
                fill(c, r, RIDER, 0x400);
                put32(c, THIS + AI_RIDER, RIDER);
                put32(c, RIDER + R_IFACE, VT);
                put_slot(c, r, VT, SLOT_INDEX, FN_INDEX_TABLE);
                args(c, &[THIS]);
            },
        );
    }

    // --- Rider_ReportRiderHit1 / 2 / 3. ------------------------------------------------------------

    /// The hit fixture: two riders whose interface objects sit at random `this` deltas (the index
    /// fake answers from its `this`, so swapping the riders is caught) and a metrics pointer.
    fn hit_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        tables(c, r);
        fill(c, r, RIDER, 0x400);
        fill(c, r, RIDER_B, 0x400);
        put32(c, RIDER + R_IFACE, VT);
        put32(c, RIDER_B + R_IFACE, VT);
        put_slot(c, r, VT, SLOT_INDEX, FN_INDEX_THIS);
        put32(c, RIDER_B + R_METRIX, METRIX);
        args(c, &[RIDER, RIDER_B]);
    }

    /// Straight-line: the sound `(a, b)`, the speech's `a3` / `t0` of 1 / 1, event 1.
    #[test]
    fn rider_report_rider_hit1_boundary() {
        run(a_rider_report_rider_hit1, 0x0010_e2e8, 60, &hit_fixture);
    }

    /// Straight-line: the sound `(b, a)`, the speech's `a3` / `t0` of 0 / 0, event 2.
    #[test]
    fn rider_report_rider_hit2_boundary() {
        run(a_rider_report_rider_hit2, 0x0010_e3a8, 60, &hit_fixture);
    }

    /// Straight-line: the bump sound, the speech's `a3` / `t0` of 0 / 1, the hit-boost sound, event
    /// 3, the knockdown metric's boost (a random float, `f0`) passed in `f12` of the boost.
    #[test]
    fn rider_report_rider_hit3_boundary() {
        run(a_rider_report_rider_hit3, 0x0010_e468, 100, &|c, r| {
            hit_fixture(c, r);
            put32(c, RIDER_B + R_METRIX, METRIX + 0x40 * (r.next_u32() % 4));
        });
    }

    // --- Rider_v13 / Rider_v14. --------------------------------------------------------------------

    fn sfx_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        tables(c, r);
        fill(c, r, RIDER, 0x400);
        let (a, b) = (rf(r), rf(r));
        put32(c, RIDER + R_SCORE_A, a);
        put32(c, RIDER + R_SCORE_B, b);
        c.f[12] = rf(r);
        c.f[13] = rf(r);
        args(c, &[RIDER]);
    }

    /// Straight-line: the amount (random floats, edge floats, zero) added to `+0x2e8`, the volume
    /// 1.0 in `f12` of the sound, the rider and line passed to the speech.
    #[test]
    fn rider_v13_boundary() {
        run(a_rider_v13, 0x0010_e770, 200, &sfx_fixture);
    }

    /// The same for `+0x2ec`, sound 1 and line 2.
    #[test]
    fn rider_v14_boundary() {
        run(a_rider_v14, 0x0010_e7d0, 200, &sfx_fixture);
    }
}
