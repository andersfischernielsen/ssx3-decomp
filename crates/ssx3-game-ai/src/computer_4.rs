//! `src/ai/computer.cpp` (`ComputerActorRider`, the rider AI) and the rider's path progress, native
//! (`docs/plans/single-loop.md`, cluster n7, list `list-n7-ai-computer-4`): the race and AI path
//! progress updates, the look-ahead helpers, the distance to the finish, the `AirPredictor`
//! constructor, the rider destructor, the jump marker search and the attack-back decision.
//!
//! The rider is the typed `race::Rider` (`read_rider` / `with_rider`); the paths are the typed `race::TrackPath` /
//! `AiPath` (`read_path`, `read_track_path`); the AI actor stays in guest RAM where the register-level code still reads them, through the named offsets
//! below, as do the rider fields handed to register-level callees by address. Calls into code that is still register-level (the
//! path queries, the path selection, the race event handler, the maths library, the rider's
//! virtual methods) stay `gcall`/`gvcall`s by address, so the call logs match the old bodies'. The
//! boundary oracle compares `f12` and `f13` at every call, so the typed bodies set them exactly
//! where the old ones did (and nowhere else).
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order; the `.lit4`
//! constants of the old bodies are read from guest memory (`gp - off`, the tick pass patches that
//! pool) except the ones the old bodies built with `li` (500, 200, 300, 25, 2).
//!
//! Tick rate (`ssx3_game_base::tick`): the "once a second" path reselect of the two progress
//! updates is `now % ticks_from_frames60(60) == 0` (60 at 60 Hz); the attack timer subtracts a
//! `.lit4` step and follows the rate by itself; the `% 6` of the attack search is a load spread and
//! stays in ticks.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (the buffers the old
//! bodies hand to register-level callees are lent guest memory, `scratch::lend`),
//! register and FCC leftovers, the stale argument registers of calls whose callee does not take
//! them (`Path_GetLength`, `Path_GetPointAtDistance`, `Rider_SelectRacePath`,
//! `Rider_SelectAIPath`, `Rider_OnSplitMarker`, `AirPredictor_Reset`, `Math_Atan`, `RandU`).

use crate::abi::{set_fret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields, with_computer_fields};
use ssx3_game_base::race::{
    Ai, GameModule, path_vcall, read_rider, read_track_path, with_air_predictor, with_path_info,
    with_rider,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ----------------------------------------------------

/// `Path_GetClosestPointFrom(path, pos, out, search, hint, flag)` (0x26a638): `f0` out.
const PATH_GET_CLOSEST_FROM: u32 = 0x0026_a638;
/// `Path_GetClosestPoint(path, pos, out, search, hint)` (0x26a428): `f0` out.
const PATH_GET_CLOSEST: u32 = 0x0026_a428;
/// `Math_Atan(x in f12)` (0x31c228): `f0` out.
const MATH_ATAN: u32 = 0x0031_c228;
/// `int AI_GetFrameCounter()` (0x1298c8).
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;
/// `u32 Rand_NextGame()` (0x317810).
const RAND_NEXT_GAME: u32 = 0x0031_7810;

// --- Guest data. ---------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals and `.lit4` constants are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The AI manager pointer, at `gp - 0x848`.
const AI_MANAGER_PTR: u32 = GP_BASE - 0x848;
/// The race-event record list shared by the riders (`D_004A5D60`, 16-byte records).
const RACE_EVENTS: u32 = 0x004a_5d60;
/// The split markers: `{?, float dist}` pairs, distance 0 ends the list.
const SPLITS: u32 = 0x004d_33b8;

// --- Field offsets. ------------------------------------------------------------------------------

/// The rider's fields the code hands to register-level callees by address: the position (vec4),
/// the nearest AI-path point and the AI search distance (outputs of the path query), the path
/// event entries, and the embedded interface object (virtual slot 7 answers the rider's index, slot
/// 8 whether it attacks).
const R_POSITION: u32 = 0x110;
const R_AI_POINT_TARGET: u32 = 0x490;
const R_AI_SEARCH_DIST: u32 = 0x4c8;
const R_RACE_ENTRIES: u32 = 0x4dc;
const R_IFACE: u32 = 0x6c0;
const SLOT_AI_INDEX: u32 = 7;
const SLOT_ATTACKING: u32 = 8;

const SLOT_SEGMENT: u32 = 1;
const SLOT_EVENT: u32 = 2;
const SLOT_MARKERS: u32 = 1;

/// The application's game module (`+0x84`, `race::GameModule`), whose `ai` is the AI manager
/// (`race::Ai`: the frame counter `tick`, the `riders` table and `riders_allocated`).
const AIM_HOLDER: u32 = 0x84;

/// The AI actor's rider (the virtual-base pointer in the ground motion part, `_vb$6cRider`: read
/// through `vbase`).
/// The attack-back timer and decision are `block_timer` / `should_i_block` and the jump marker's
/// take-off and landing points `start_jump_pos` / `end_jump_pos` of the computer's own fields.
const AI_RIDER: u32 = 0x18;
/// The rider's table of other riders (`relations`, 0x24 bytes each, at offset 0).
const LINK_SIZE: u32 = 0x24;
const LINK_DIST: u32 = 0x8;

/// Marker records: type (jump 0x10), flags, start and end distance.
const MARKER_JUMP: u32 = 0x10;
const MARKER_SIZE: u32 = 0x10;
const MARKER_MAX: u32 = 12;
/// `FindJumpMarker`'s lent buffer: the marker records at `+0` (12 * 0x10), the point result at
/// `+0xc0`.
const JUMP_BYTES: u32 = 0xd0;

// --- Helpers. ------------------------------------------------------------------------------------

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

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// An FPU constant.
fn fc(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// `div` remainder as the hardware leaves it (`d == 0`: `n`; `MIN / -1`: 0).
fn rem_s(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

/// A quadword as four floats (`lq`: the low four address bits are ignored).
fn read_quad(c: &mut Cpu, from: u32) -> [f32; 4] {
    let q = c.bus.read128(from);
    [0, 32, 64, 96].map(|s| f32::from_bits((q >> s) as u32))
}

/// The AI frame counter word: `manager->holder->ai->frame`.
fn ai_frame_counter(c: &mut Cpu) -> u32 {
    let ai = app_ai(c);
    c.read_object::<Ai, _>(ai, |a| a.tick) as u32
}

/// The AI manager: `app->game_module->ai`.
fn app_ai(c: &mut Cpu) -> u32 {
    let mgr = rd32(c, AI_MANAGER_PTR);
    let module = rd32(c, mgr.wrapping_add(AIM_HOLDER));
    c.read_object::<GameModule, _>(module, |g| g.ai)
}

/// The rider at `index` of the AI's rider table (a halt when the index is past it).
fn ai_rider(c: &mut Cpu, ai: u32, index: u32) -> R<u32> {
    match c.read_object::<Ai, _>(ai, |a| a.riders.get(index as usize).copied()) {
        Some(r) => Ok(r),
        None => {
            (c.hooks.fatal)(
                c,
                0x0010_da10,
                "ComputerActorRider_ShouldAttackBack: rider index past the AI's table",
            );
            Err(Unwound)
        }
    }
}

/// The "once a second" test the two path selections share: the AI frame counter modulo the period
/// (60 ticks at 60 Hz) is zero.
fn reselect_due(c: &mut Cpu) -> bool {
    let period = tick::ticks_from_frames60(c, 60);
    let now = ai_frame_counter(c);
    rem_s(now as i32, period as i32) == 0
}

/// The rider's distance to the finish now (`dist_to_finish`).
fn dist_to_finish(c: &mut Cpu, rider: u32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, rider, |x| x.dist_to_finish))
}

/// The rider's distance to the finish at the previous update (`min_distance_left`).
fn dist_prev(c: &mut Cpu, rider: u32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, rider, |x| x.min_distance_left))
}

/// The distance to `rider`'s `i`-th other rider (`relations[i].distance`); past the table the
/// old flat read.
fn relation_distance(c: &mut Cpu, rider: u32, i: u32) -> FpuF32 {
    let typed = read_rider(c, rider, |x| {
        x.relations.get(i as usize).map(|p| p.distance)
    });
    match typed {
        Some(d) => FpuF32::from_f32(d),
        None => rdf(
            c,
            rider
                .wrapping_add(LINK_SIZE.wrapping_mul(i))
                .wrapping_add(LINK_DIST),
        ),
    }
}

/// The key words (`kind`, `arg`) of the rider's `i`-th path event entry; past the 12 entries the old
/// flat read.
fn path_event_key(c: &mut Cpu, rider: u32, i: u32) -> (u32, u32) {
    let typed = read_rider(c, rider, |x| {
        x.path_events_cur
            .get(i as usize)
            .map(|e| (e.kind as u32, e.arg as u32))
    });
    typed.unwrap_or_else(|| {
        let at = rider.wrapping_add(R_RACE_ENTRIES).wrapping_add(i << 4);
        (rd32(c, at), rd32(c, at.wrapping_add(4)))
    })
}

// --- Rider_GetAIPathLookAheadDist / Rider_SaveAIPathLookAhead / Rider_ReturnZero_25b8. ---------

/// `float Rider_GetAIPathLookAheadDist(Rider *rider, int flag)` (0x112588): 796.0 when `flag` (the
/// whole 64-bit register) is set, 200.0 otherwise.
pub fn rider_get_ai_path_look_ahead_dist(_rider: u32, flag: u64) -> FpuF32 {
    if flag != 0 {
        FpuF32(0x4447_0000)
    } else {
        FpuF32(0x4348_0000)
    }
}

/// `void Rider_SaveAIPathLookAhead(Rider *rider)` (0x1125a8): copies the 16-byte look-ahead quad at
/// `+0x4a0` to `+0x4b0`.
pub fn rider_save_ai_path_look_ahead(c: &mut Cpu, rider: u32) {
    with_rider(c, rider, |x| x.aim_target_pos = x.intersect_pos);
}

/// `int Rider_ReturnZero_25b8(void *self)` (0x1125b8): a virtual method that always answers 0.
pub fn rider_return_zero_25b8() -> u32 {
    0
}

// --- Rider_GetDistToFinish. ----------------------------------------------------------------------

/// `float Rider_GetDistToFinish(Rider *r)` (0x113128): the rider's distance to the finish line, a
/// plain field read at `+0x4d0`.
pub fn rider_get_dist_to_finish(c: &mut Cpu, rider: u32) -> FpuF32 {
    dist_to_finish(c, rider)
}

// --- AirPredictor_ctor / Rider_dtorFree. ---------------------------------------------------------

/// `AirPredictor *AirPredictor_ctor(AirPredictor *self)` (0x113138): set `self->+0x30` to -1, run
/// `AirPredictor_Reset`, and return `self`.
pub fn air_predictor_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    with_air_predictor(c, this, |a| a.guess_land_patch_rid = 0xffff_ffff);
    crate::airpredictor::call_air_predictor_reset(c, this)?;
    Ok(this)
}

/// `void Rider_dtorFree(Rider *r, int flags)` (0x113170): `if (flags & 1) operator delete(r)`.
pub fn rider_dtor_free(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let free = flags & 1;
    if free != 0 {
        // The old body leaves `a1 = flags & 1` set for the call.
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- Rider_UpdateDistToFinish. -------------------------------------------------------------------

/// `void Rider_UpdateDistToFinish(Rider *r, float *a1, float *along_out, vec *a3)` (0x112fb0):
/// project the rider onto the course path, store the distance along it (`*along_out`) and the
/// distance to the finish (`+0x4d0`); when the rider got closer, fire `Rider_OnSplitMarker` for each
/// split marker (up to six) passed since the last update and update the segment cache with the new
/// range; otherwise only refresh it at the old distance.
///
/// `a1` and `a3` are handed to `Path_GetClosestPointFrom` as its search-distance and output
/// arguments (`a3`, `a1` in that order); the hint at `+0xac0` and the flag 1 go in `t0`, `t1`.
pub fn rider_update_dist_to_finish(
    c: &mut Cpu,
    rider: u32,
    a1: u32,
    along_out: u32,
    a3: u32,
) -> R<()> {
    let (path, hint) = read_rider(c, rider, |x| (x.track_path, x.track_path_hint));
    c.g[T0][0] = sx(hint);
    c.g[T1][0] = 1;
    gcall(
        c,
        PATH_GET_CLOSEST_FROM,
        [path, rider.wrapping_add(R_POSITION), a3, a1],
    )?;
    let along = FpuF32(c.f[0]);
    wrf(c, along_out, along);
    let (path, prev) = read_rider(c, rider, |x| (x.track_path, x.min_distance_left));
    let prev = FpuF32::from_f32(prev);
    c.f[12] = prev.0;
    let length = FpuF32::from_f32(read_track_path(c, path, |p| p.base_distance_left));
    let dist = length - along;
    with_rider(c, rider, |x| x.dist_to_finish = dist.to_f32());
    let segment = rider.wrapping_add(R_RACE_ENTRIES);

    if !dist.lt(prev) {
        // Not closer: refresh the segment cache at the old distance.
        c.f[13] = c.f[12];
        let r = path_vcall(c, path, SLOT_SEGMENT, &[segment, 0xc])?;
        with_rider(c, rider, |x| x.num_path_events_cur = r as i32);
        return Ok(());
    }

    // Closer: every split marker between the old and the new distance fires.
    let first = rdf(c, SPLITS.wrapping_add(4));
    if !first.eq_s(FpuF32::ZERO) && !first.lt(dist) {
        let mut marker = SPLITS;
        let mut count = 0u32;
        let mut at = first;
        loop {
            let prev_now = dist_prev(c, rider);
            if at.lt(prev_now) {
                crate::computer_3::call_rider_on_split_marker(c, rider, marker)?;
            }
            count += 1;
            let more = count < 6;
            marker = marker.wrapping_add(8);
            if !more {
                break;
            }
            let next = rdf(c, marker.wrapping_add(4));
            at = next;
            if next.eq_s(FpuF32::ZERO) {
                break;
            }
            let now = dist_to_finish(c, rider);
            if next.lt(now) {
                break;
            }
        }
    }

    // Update the segment cache over [dist, prev dist].
    let (path, prev, dist) = read_rider(c, rider, |x| {
        (x.track_path, x.min_distance_left, x.dist_to_finish)
    });
    c.f[12] = FpuF32::from_f32(prev).0;
    c.f[13] = FpuF32::from_f32(dist).0;
    let r = path_vcall(c, path, SLOT_SEGMENT, &[segment, 0xc])?;
    let now = dist_to_finish(c, rider);
    with_rider(c, rider, |x| {
        x.num_path_events_cur = r as i32;
        x.min_distance_left = now.to_f32();
    });
    Ok(())
}

// --- Rider_UpdateRaceProgress. -------------------------------------------------------------------

/// `void Rider_UpdateRaceProgress(Rider *r)` (0x112338): compares the shared race-event list with
/// the rider's snapshot, refreshes the distance to the finish, picks a new race path when the
/// current one is 500 units behind (once a second), ends within 200 units, or its event test
/// reports one, then tells the race-event handler about every entry (matched ones with `found`,
/// the unmatched shared list with 1, 0).
pub fn rider_update_race_progress(c: &mut Cpu, rider: u32) -> R<()> {
    // The lent buffer: the closest-point vec at `+0`, the two floats at `+0x10` / `+0x14`.
    lend(c, 0x20, |c, buf| race_progress(c, rider, buf))
}

fn race_progress(c: &mut Cpu, rider: u32, buf: u32) -> R<()> {
    let p_along = buf.wrapping_add(0x10);
    let p_other = buf.wrapping_add(0x14);
    let entries = rider.wrapping_add(R_RACE_ENTRIES);

    let n0 = read_rider(c, rider, |x| x.num_path_events_cur) as u32;
    // A bulk copy out of the rider's `path_events_cur`.
    c.peek_span(entries, n0 << 4, |c| {
        ssx3_game_libc::mem::call_ea_mem_copy(c, RACE_EVENTS, entries, n0 << 4)
    })?;
    let s3 = read_rider(c, rider, |x| x.num_path_events_cur);
    call_rider_update_dist_to_finish(c, rider, p_along, p_other, buf)?;

    let prev = dist_prev(c, rider);
    if FpuF32::ZERO.lt(prev) {
        // The path selection.
        let old_path = read_rider(c, rider, |x| x.track_path);
        let along = rdf(c, p_along);
        let mut selected = false;
        if fc(500.0).lt(along) && reselect_due(c) {
            crate::computer_5::call_rider_select_race_path(c, rider, 0)?;
            selected = true;
        }
        if !selected {
            // The path's own end check.
            let path = read_rider(c, rider, |x| x.track_path);
            ssx3_game_path::path_data::call_path_get_length(c, path)?;
            let length = FpuF32(c.f[0]);
            let other = rdf(c, p_other);
            let left = length - fc(200.0);
            if left.lt(other) {
                crate::computer_5::call_rider_select_race_path(c, rider, 1)?;
            } else {
                // The path's event test (virtual slot 2): distance now and its estimate.
                let (path, prev, dist) = read_rider(c, rider, |x| {
                    (x.track_path, x.min_distance_left, x.dist_to_finish)
                });
                c.f[12] = FpuF32::from_f32(prev).0;
                c.f[13] = FpuF32::from_f32(dist).0;
                let event = path_vcall(c, path, SLOT_EVENT, &[])?;
                if event != 0 {
                    crate::computer_5::call_rider_select_race_path(c, rider, 0)?;
                }
            }
        }
        // The path changed: reset the new path's cursor and re-measure.
        let (new_path, cursor) = read_rider(c, rider, |x| (x.track_path, x.track_path_hint));
        if new_path != old_path {
            with_path_info(c, cursor, |p| p.node_id = -1);
            call_rider_update_dist_to_finish(c, rider, p_along, p_other, buf)?;
        }
    }

    // The event loops: every entry of the rider against the shared list.
    let n = read_rider(c, rider, |x| x.num_path_events_cur);
    if n > 0 {
        let mut i: i32 = 0;
        loop {
            let off = (i as u32) << 4;
            let mut j: i32 = 0;
            if s3 > 0 {
                let (key_a, key_b) = path_event_key(c, rider, i as u32);
                let mut shared = RACE_EVENTS;
                loop {
                    let sa = rd32(c, shared);
                    if key_a != sa {
                        j += 1;
                    } else {
                        let sb = rd32(c, shared.wrapping_add(4));
                        if key_b != sb {
                            j += 1;
                        } else {
                            // Matched: the shared record is consumed.
                            wr32(c, shared, 0);
                            break;
                        }
                    }
                    shared = shared.wrapping_add(0x10);
                    if j >= s3 {
                        break;
                    }
                }
            }
            let _found = (j < s3) as u32;
            crate::computer_3::call_rider_handle_race_path_event(
                c,
                rider,
                entries.wrapping_add(off),
            )?;
            i += 1;
            let n = read_rider(c, rider, |x| x.num_path_events_cur);
            if i >= n {
                break;
            }
        }
    }

    // The leftover shared list.
    if s3 > 0 {
        let mut shared = RACE_EVENTS;
        let mut left = s3 as u32;
        loop {
            let key = rd32(c, shared);
            if key != 0 {
                crate::computer_3::call_rider_handle_race_path_event(c, rider, shared)?;
            }
            left = left.wrapping_sub(1);
            shared = shared.wrapping_add(0x10);
            if left == 0 {
                break;
            }
        }
    }
    Ok(())
}

// --- Rider_UpdateAIPathProgress. -----------------------------------------------------------------

/// The `.lit4` entries (offsets below `gp`) the heading's arctangent quadrant fix-up uses: the
/// angle when `dx == 0` and `dy < 0` / `0 <= dy`, the pi added when `dx < 0` and `0 < dy`, and
/// subtracted otherwise.
const LIT_HALF_NEG: u32 = 0x7c90;
const LIT_HALF_POS: u32 = 0x7c8c;
const LIT_PI_ADD: u32 = 0x7c88;
const LIT_PI_SUB: u32 = 0x7c84;

/// `void Rider_UpdateAIPathProgress(Rider *r)` (0x1125c0): keeps the AI path progress (arc length
/// along the AI path, `+0x4c4`) and its look-ahead point current, selects a new AI path when the
/// current one is 500 units behind (once a second), ends within 200 units or its event test fires,
/// then computes the AI heading (`+0x4cc`) from the look-ahead point's offset (`atan2(dy, dx)`).
pub fn rider_update_ai_path_progress(c: &mut Cpu, rider: u32) -> R<()> {
    // The lent buffer: the look-ahead point quad.
    lend(c, 0x10, |c, buf| ai_path_progress(c, rider, buf))
}

fn ai_path_progress(c: &mut Cpu, rider: u32, buf: u32) -> R<()> {
    let at = |off: u32| rider.wrapping_add(off);

    with_rider(c, rider, |x| x.prev_path_param = x.path_param);
    let zero = call_rider_return_zero_25b8(c)?;
    let search = zero ^ 1;

    let (path, cursor) = read_rider(c, rider, |x| (x.ai_path, x.ai_path_hint));
    if search != 0 {
        c.g[T0][0] = sx(cursor);
        c.g[T1][0] = sx(search);
        gcall(
            c,
            PATH_GET_CLOSEST_FROM,
            [
                path,
                at(R_POSITION),
                at(R_AI_POINT_TARGET),
                at(R_AI_SEARCH_DIST),
            ],
        )?;
    } else {
        c.g[T0][0] = 0;
        gcall(
            c,
            PATH_GET_CLOSEST,
            [
                path,
                at(R_POSITION),
                at(R_AI_POINT_TARGET),
                at(R_AI_SEARCH_DIST),
            ],
        )?;
    }
    let closest = FpuF32(c.f[0]);
    with_rider(c, rider, |x| x.path_param = closest.to_f32());

    // The look-ahead point.
    call_rider_get_ai_path_look_ahead_dist(c, rider, search)?;
    let look_ahead = FpuF32(c.f[0]);
    let (progress, path) = read_rider(c, rider, |x| (x.path_param, x.ai_path));
    ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(
        c,
        buf,
        path,
        0,
        (FpuF32::from_f32(progress) + look_ahead).0,
    )?;
    let point = Addr(buf).read_vec4(c).to_f32s();
    with_rider(c, rider, |x| x.intersect_pos = point);
    call_rider_save_ai_path_look_ahead(c, rider)?;

    let remaining = dist_prev(c, rider);
    if FpuF32::ZERO.lt(remaining) {
        // Re-select the AI path when it ends too soon.
        let search_dist = FpuF32::from_f32(read_rider(c, rider, |x| x.path_dist_xy));
        let mut selected = false;
        if fc(500.0).lt(search_dist) && reselect_due(c) {
            crate::computer_6::call_rider_select_ai_path(c, rider, 0)?;
            selected = true;
        }
        if !selected {
            // The path's own end check.
            let (path, progress) = read_rider(c, rider, |x| (x.ai_path, x.path_param));
            ssx3_game_path::path_data::call_path_get_length(c, path)?;
            let length = FpuF32(c.f[0]);
            c.f[13] = FpuF32::from_f32(progress).0;
            let left = length - fc(200.0);
            if left.lt(FpuF32(c.f[13])) {
                crate::computer_6::call_rider_select_ai_path(c, rider, 1)?;
            } else {
                // The path's event test: virtual slot 2 of the path, the arc length in `f12`.
                let (path, arc_len) = read_rider(c, rider, |x| (x.ai_path, x.prev_path_param));
                c.f[12] = FpuF32::from_f32(arc_len).0;
                let event = path_vcall(c, path, SLOT_EVENT, &[])?;
                if event != 0 {
                    crate::computer_6::call_rider_select_ai_path(c, rider, 0)?;
                }
            }
        }
    }

    // The AI heading from the look-ahead offset.
    let (point, target) = read_rider(c, rider, |x| (x.intersect_pos, x.path_pos));
    let dx = FpuF32::from_f32(point[0]) - FpuF32::from_f32(target[0]);
    let dy = FpuF32::from_f32(point[1]) - FpuF32::from_f32(target[1]);
    let heading = heading_angle(c, dx, dy)?;
    with_rider(c, rider, |x| x.path_heading = heading.to_f32());
    Ok(())
}

/// `atan2(dy, dx)` the way the AI code builds it: plus-minus pi/2 (or `dy` itself when it is zero)
/// for `dx == 0`, else `Math_Atan(dy / dx)` (`f12 = dy / dx` while it runs) with a pi fix-up for
/// `dx < 0`.
fn heading_angle(c: &mut Cpu, dx: FpuF32, dy: FpuF32) -> R<FpuF32> {
    if dx.eq_s(FpuF32::ZERO) {
        Ok(if dy.eq_s(FpuF32::ZERO) {
            dy
        } else if FpuF32::ZERO.le(dy) {
            lit(c, LIT_HALF_POS)
        } else {
            lit(c, LIT_HALF_NEG)
        })
    } else {
        c.f[12] = dy.div(dx).0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let a = FpuF32(c.f[0]);
        Ok(if dx.lt(FpuF32::ZERO) {
            if FpuF32::ZERO.lt(dy) {
                a + lit(c, LIT_PI_ADD)
            } else {
                a - lit(c, LIT_PI_SUB)
            }
        } else {
            a
        })
    }
}

// --- ComputerActorRider_FindJumpMarker. ----------------------------------------------------------

/// `bool ComputerActorRider_FindJumpMarker(ComputerActor *self, float *speed, int *below, int *f3,
/// int *f2, int *f1, int *f0)` (0x10b980): ask the track for up to 12 markers in the 300 units
/// ahead of the rider; for the first jump marker (type 0x10) report its speed (flags >> 4, times
/// the `.lit4` unit at `gp - 0x7e08`) and flag bits (bit 3 to `f3`, 2 to `f2`, 1 to `f1`, 0 to
/// `f0`), whether it starts at or behind the rider (`*below`), and store the track points of its
/// start (`+0xe50`) and end (`+0xe60`). False when there is none.
#[allow(clippy::too_many_arguments)]
pub fn computer_actor_rider_find_jump_marker(
    c: &mut Cpu,
    this: u32,
    speed_out: u32,
    below_out: u32,
    f3: u32,
    f2: u32,
    f1: u32,
    f0: u32,
) -> R<u32> {
    lend(c, JUMP_BYTES, |c, buf| {
        let mut outs = JumpOuts::guest(below_out, [f3, f2, f1, f0]);
        find_jump_marker(c, this, speed_out, &mut outs, buf)
    })
}

/// What `FindJumpMarker` reports besides the speed (which goes to the speed word it is given, a
/// live field of the AI actor): whether the marker starts at or behind the rider, and its flag
/// bits 3, 2, 1 and 0 (each 0 or 1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JumpMarker {
    pub below: u32,
    pub flags: [u32; 4],
}

/// `FindJumpMarker` for typed callers: the five out words as an owned value, `None` when there is
/// no jump marker ahead. The speed still goes to `speed_out` (the actor's `+0xdf0`, read later by
/// other steps), the points to the actor's `+0xe50` / `+0xe60`, at the same points as before.
pub fn computer_actor_rider_find_jump_marker_value(
    c: &mut Cpu,
    this: u32,
    speed_out: u32,
) -> R<Option<JumpMarker>> {
    lend(c, JUMP_BYTES, |c, buf| {
        let mut outs = JumpOuts::default();
        let found = find_jump_marker(c, this, speed_out, &mut outs, buf)?;
        Ok((found != 0).then_some(outs.value))
    })
}

/// Where the five out words go: the owned value, and also the guest words when a register-level
/// caller gave pointers (written at the old points, between the speed store and the point calls).
#[derive(Default)]
struct JumpOuts {
    guest: Option<(u32, [u32; 4])>,
    value: JumpMarker,
}

impl JumpOuts {
    fn guest(below: u32, flags: [u32; 4]) -> JumpOuts {
        JumpOuts {
            guest: Some((below, flags)),
            value: JumpMarker::default(),
        }
    }

    fn set_flags(&mut self, c: &mut Cpu, bits: [u32; 4]) {
        self.value.flags = bits;
        if let Some((_, flags)) = self.guest {
            for (at, bit) in flags.into_iter().zip(bits) {
                c.lend_at(&[at], |c| wr32(c, at, bit));
            }
        }
    }

    fn set_below(&mut self, c: &mut Cpu, below: u32) {
        self.value.below = below;
        if let Some((at, _)) = self.guest {
            c.lend_at(&[at], |c| wr32(c, at, below));
        }
    }
}

fn find_jump_marker(
    c: &mut Cpu,
    this: u32,
    speed_out: u32,
    outs: &mut JumpOuts,
    buf: u32,
) -> R<u32> {
    let point = buf.wrapping_add(0xc0);
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let (track, dist, x) = read_rider(c, rider, |x| (x.ai_path, x.path_param, x.prev_path_param));
    let (dist, x) = (FpuF32::from_f32(dist), FpuF32::from_f32(x));
    c.f[12] = x.0;
    c.f[13] = (dist + fc(300.0)).0;
    let count = path_vcall(c, track, SLOT_MARKERS, &[buf, MARKER_MAX])? as i32;
    if count <= 0 {
        return Ok(0);
    }
    let unit = lit(c, 0x7e08);
    for n in 0..count as u32 {
        let record = buf.wrapping_add(n * MARKER_SIZE);
        if rd32(c, record) != MARKER_JUMP {
            continue;
        }
        let flags = rd32(c, record.wrapping_add(4)) as i32;
        let start = rdf(c, record.wrapping_add(8));
        c.f[12] = start.0;
        let speed = FpuF32::from_i32(flags >> 4) * unit;
        // The speed word is the actor's own `desired_speed` (every caller hands it over by
        // address): the typed field, else the guest word through a window.
        let own = this.wrapping_add(OWN_FIELDS);
        if speed_out == own {
            with_computer_fields(c, own, |f| f.desired_speed = speed.to_f32());
        } else {
            c.lend_at(&[speed_out], |c| wrf(c, speed_out, speed));
        }
        outs.set_flags(
            c,
            [
                (flags >> 3) as u32 & 1,
                (flags >> 2) as u32 & 1,
                (flags >> 1) as u32 & 1,
                flags as u32 & 1,
            ],
        );
        let rider = vbase(c, this.wrapping_add(AI_RIDER));
        let now = FpuF32::from_f32(read_rider(c, rider, |x| x.path_param));
        outs.set_below(c, start.le(now) as u32);
        ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(c, point, track, 0, c.f[12])?;
        let from = read_quad(c, point);
        with_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| {
            f.start_jump_pos = from
        });
        let end = rdf(c, record.wrapping_add(0xc));
        ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(c, point, track, 0, end.0)?;
        let to = read_quad(c, point);
        with_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| f.end_jump_pos = to);
        return Ok(1);
    }
    Ok(0)
}

// --- ComputerActorRider_ShouldAttackBack. --------------------------------------------------------

/// `int ComputerActorRider_ShouldAttackBack(ComputerActorRider *self)` (0x10da10): whether an AI
/// rider hits back at a rider that is attacking it. A running decision is kept for its timer (2 s),
/// counted down by one tick (`.lit4` `gp - 0x7ce4`) per call; a negative timer is clamped to 0 and
/// answers no. With no decision, every 6th AI frame scans the riders: the first other rider whose
/// interface reports an attack (vtable slot 8), closer than 200 and playing animation-entry kind 13
/// on layer 1 makes a new decision: attack with a 25% chance (`Rand_NextGame() % 100 < 25`).
pub fn computer_actor_rider_should_attack_back(c: &mut Cpu, this: u32) -> R<u32> {
    let own = this.wrapping_add(OWN_FIELDS);
    let timer = read_computer_fields(c, own, |f| FpuF32::from_f32(f.block_timer));
    let zero = FpuF32::ZERO;
    if timer.lt(zero) {
        with_computer_fields(c, own, |f| f.block_timer = zero.to_f32());
        return Ok(0);
    }
    if zero.lt(timer) {
        let tick_step = lit(c, 0x7ce4);
        let decision = read_computer_fields(c, own, |f| f.should_i_block as u32);
        with_computer_fields(c, own, |f| f.block_timer = (timer - tick_step).to_f32());
        return Ok(decision);
    }

    // No decision: every 6th AI frame, scan the other riders.
    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)?;
    if rem_s(now as i32, 6) != 0 {
        return Ok(0);
    }
    let ai = app_ai(c);
    let count = c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
    if count <= 0 {
        return Ok(0);
    }
    let mut i: u32 = 0;
    loop {
        // The index of the rider this AI rides (slot 7 of its interface).
        let mine = vbase(c, this.wrapping_add(AI_RIDER));
        let index = gvcall(c, mine.wrapping_add(R_IFACE), 0, SLOT_AI_INDEX, &[])?;
        if i != index {
            // Is rider i attacking (slot 8 of its interface)?
            let other = ai_rider(c, ai, i)?;
            let attacking = gvcall(c, other.wrapping_add(R_IFACE), 0, SLOT_ATTACKING, &[])?;
            if attacking != 0 {
                // Distance to rider i from my rider's table.
                let table = vbase(c, this.wrapping_add(AI_RIDER));
                let dist = relation_distance(c, table, i);
                if dist.lt(fc(200.0)) {
                    let other = ai_rider(c, ai, i)?;
                    let ctl = read_rider(c, other, |x| x.rider_anim);
                    let kind =
                        ssx3_game_animation::root_rotation::call_layer_anim_entry(c, ctl, 1)?;
                    if kind == 0xd {
                        // New decision: 25% attack, for 2 s.
                        let r = gcall(c, RAND_NEXT_GAME, NO_ARGS)?;
                        let roll = FpuF32::from_i32((r % 100) as i32);
                        let attack = roll.lt(fc(25.0)) as u32;
                        with_computer_fields(c, own, |f| {
                            f.should_i_block = attack as i32;
                            f.block_timer = 2.0;
                        });
                        return Ok(read_computer_fields(c, own, |f| f.should_i_block as u32));
                    }
                }
            }
        }
        i = i.wrapping_add(1);
        let count = c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
        if (i as i32) >= count {
            break;
        }
    }
    Ok(0)
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Put the caller's return address back (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_update_race_progress(c: &mut Cpu) {
    adapt(c, e_rider_update_race_progress)
}

fn e_rider_update_race_progress(c: &mut Cpu, a: &Args) -> Done {
    rider_update_race_progress(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_get_ai_path_look_ahead_dist(c: &mut Cpu) {
    adapt(c, e_rider_get_ai_path_look_ahead_dist)
}

fn e_rider_get_ai_path_look_ahead_dist(c: &mut Cpu, a: &Args) -> Done {
    let v = rider_get_ai_path_look_ahead_dist(a.w(0), a.d(1));
    set_fret(c, v);
    Ok(Out::VOID)
}

fn a_rider_save_ai_path_look_ahead(c: &mut Cpu) {
    adapt(c, e_rider_save_ai_path_look_ahead)
}

fn e_rider_save_ai_path_look_ahead(c: &mut Cpu, a: &Args) -> Done {
    rider_save_ai_path_look_ahead(c, a.w(0));
    Ok(Out::VOID)
}

fn a_rider_return_zero_25b8(c: &mut Cpu) {
    adapt(c, e_rider_return_zero_25b8)
}

fn e_rider_return_zero_25b8(c: &mut Cpu, _: &Args) -> Done {
    let v = rider_return_zero_25b8();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_rider_update_ai_path_progress(c: &mut Cpu) {
    adapt(c, e_rider_update_ai_path_progress)
}

fn e_rider_update_ai_path_progress(c: &mut Cpu, a: &Args) -> Done {
    rider_update_ai_path_progress(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_get_dist_to_finish(c: &mut Cpu) {
    adapt(c, e_rider_get_dist_to_finish)
}

fn e_rider_get_dist_to_finish(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_get_dist_to_finish(c, a.w(0))))
}

fn a_air_predictor_ctor(c: &mut Cpu) {
    adapt(c, e_air_predictor_ctor)
}

fn e_air_predictor_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(air_predictor_ctor(c, a.w(0))?))
}

fn a_rider_dtor_free(c: &mut Cpu) {
    adapt(c, e_rider_dtor_free)
}

fn e_rider_dtor_free(c: &mut Cpu, a: &Args) -> Done {
    rider_dtor_free(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_update_dist_to_finish(c: &mut Cpu) {
    adapt(c, e_rider_update_dist_to_finish)
}

fn e_rider_update_dist_to_finish(c: &mut Cpu, a: &Args) -> Done {
    rider_update_dist_to_finish(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_find_jump_marker(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_find_jump_marker)
}

fn e_computer_actor_rider_find_jump_marker(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_find_jump_marker(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        a.w(6),
    )?))
}

fn a_computer_actor_rider_should_attack_back(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_should_attack_back)
}

fn e_computer_actor_rider_should_attack_back(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_should_attack_back(
        c,
        a.w(0),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_GetAIPathLookAheadDist called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_ai_path_look_ahead_dist(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00112588;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_ai_path_look_ahead_dist)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = rider_get_ai_path_look_ahead_dist(x0, ssx3_ee_rt::cpu::sx(x1));
        set_fret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_GetDistToFinish called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_dist_to_finish(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_dist_to_finish)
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
        let v = rider_get_dist_to_finish(c, x0);
        set_fret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_dtorFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_dtor_free(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113170;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_dtor_free)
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
        let ra = c.g[RA][0];
        let r = rider_dtor_free(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AirPredictor_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_air_predictor_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113138;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_air_predictor_ctor)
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
        let r = air_predictor_ctor(c, x0);
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_FindJumpMarker called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_find_jump_marker(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    x6: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010b980;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_find_jump_marker)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5, x6]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, x6 as u64, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::T2][0] = ssx3_ee_rt::cpu::sx(x6);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = computer_actor_rider_find_jump_marker(c, x0, x1, x2, x3, x4, x5, x6);
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SaveAIPathLookAhead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_save_ai_path_look_ahead(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001125a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_save_ai_path_look_ahead)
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
        rider_save_ai_path_look_ahead(c, x0);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_ReturnZero_25b8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_return_zero_25b8(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001125b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_return_zero_25b8)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = rider_return_zero_25b8();
        set_ret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateDistToFinish called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_dist_to_finish(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00112fb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_dist_to_finish)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = rider_update_dist_to_finish(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_b980,
        a_computer_actor_rider_find_jump_marker,
        "ComputerActorRider_FindJumpMarker",
    ),
    (
        0x0010_da10,
        a_computer_actor_rider_should_attack_back,
        "ComputerActorRider_ShouldAttackBack",
    ),
    (
        0x0011_2338,
        a_rider_update_race_progress,
        "Rider_UpdateRaceProgress",
    ),
    (
        0x0011_2588,
        a_rider_get_ai_path_look_ahead_dist,
        "Rider_GetAIPathLookAheadDist",
    ),
    (
        0x0011_25a8,
        a_rider_save_ai_path_look_ahead,
        "Rider_SaveAIPathLookAhead",
    ),
    (
        0x0011_25b8,
        a_rider_return_zero_25b8,
        "Rider_ReturnZero_25b8",
    ),
    (
        0x0011_25c0,
        a_rider_update_ai_path_progress,
        "Rider_UpdateAIPathProgress",
    ),
    (
        0x0011_2fb0,
        a_rider_update_dist_to_finish,
        "Rider_UpdateDistToFinish",
    ),
    (
        0x0011_3128,
        a_rider_get_dist_to_finish,
        "Rider_GetDistToFinish",
    ),
    (0x0011_3138, a_air_predictor_ctor, "AirPredictor_ctor"),
    (0x0011_3170, a_rider_dtor_free, "Rider_dtorFree"),
];

#[cfg(test)]
mod tests {
    // The guest layouts the fixtures write (the code reads `race::Ai`/`race::GameModule`).
    const PATH_VTABLE: u32 = 0x34;
    const PATH_LENGTH: u32 = 0x38;
    const R_RACE_ENTRY_COUNT: u32 = 0x59c;
    const R_DIST: u32 = 0x4d0;
    const R_DIST_PREV: u32 = 0x4d4;
    const R_RACE_PATH: u32 = 0xab4;
    const R_AI_PATH: u32 = 0xab8;
    const R_AI_PATH_CURSOR: u32 = 0xabc;
    const R_RACE_PATH_CURSOR: u32 = 0xac0;
    const R_AI_PROGRESS: u32 = 0x4c4;
    const R_TRACK: u32 = 0xab8;
    const R_TRACK_X: u32 = 0x4c0;
    const R_TRACK_DIST: u32 = 0x4c4;
    const R_ANIM_CTL: u32 = 0x784;
    const HOLDER_AI: u32 = 0xc;
    const AI_FRAME: u32 = 0x8;
    const AI_RIDERS: u32 = 0x28;
    const AI_COUNT: u32 = 0x78;
    use super::*;
    // The computer's own fields the fixtures write raw (`block_timer`, `should_i_block`).
    const AI_ATTACK_TIMER: u32 = 0xf30;
    const AI_ATTACK_DECISION: u32 = 0xf34;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fill, put_vec};

    /// The gate word of this unit's fakes (the real bodies run when it is off), the words where
    /// the wrappers store `f0` and `v0`, and the call counters of the fakes.
    const GATE: u32 = DATA + 0x62a0;
    const MAGIC: u32 = 0x5e07_002a;
    const RESF: u32 = DATA + 0x62a4;
    const RES: u32 = DATA + 0x62a8;
    const CNT: u32 = DATA + 0x62d0;
    /// Fixture data (`DATA + 0x10000..0x40000`): the answers the fakes give.
    const ANS: u32 = DATA + 0x30000;
    const A_ALONG: u32 = ANS;
    const A_OTHER: u32 = ANS + 4;
    const A_LEN: u32 = ANS + 8;
    const A_CLOSE_FROM: u32 = ANS + 12;
    const A_CLOSE: u32 = ANS + 16;
    const A_LOOK: u32 = ANS + 20;
    const A_ZERO_V0: u32 = ANS + 24;
    const A_EVENT: u32 = ANS + 28;
    const A_SEG: u32 = ANS + 32;
    const A_COUNT: u32 = ANS + 36;
    const A_FRAME: u32 = ANS + 40;
    const A_ANIM: u32 = ANS + 44;
    const A_IDX: u32 = ANS + 48;
    const A_AI_TARGET: u32 = ANS + 52;
    /// Tables the fakes index by their call counter.
    const T_PATHS: u32 = ANS + 0x40;
    const T_POINT: u32 = ANS + 0x60;
    const T_ATTACK: u32 = ANS + 0x80;
    const T_RAND: u32 = ANS + 0xa0;
    /// The objects.
    const F: u32 = DATA + 0x10000;
    const RIDER: u32 = F;
    const PATH1: u32 = F + 0x1400;
    const PATH2: u32 = F + 0x1500;
    const VT_PATH: u32 = F + 0x1600;
    const CURSOR: u32 = F + 0x1700;
    const AIMGR: u32 = F + 0x1800;
    const HOLDER: u32 = F + 0x1900;
    const AIOBJ: u32 = F + 0x1a00;
    const OUT: u32 = F + 0x2000;
    const AI: u32 = F + 0x4000;
    const RIDER2: u32 = F + 0x5000;
    const TRACK: u32 = F + 0x6000;
    const VT_TRACK: u32 = F + 0x6100;
    const MARKERS: u32 = F + 0x6200;
    const OUTS: u32 = F + 0x7000;
    const VT_ME: u32 = F + 0x7100;
    const VT_OTHER: u32 = F + 0x7200;
    const OTHERS: u32 = F + 0x8000;
    /// Guest functions with an override slot, used as the targets of the virtual methods.
    const EVENT_FN: u32 = 0x0010_bc98;
    const SEGMENT_FN: u32 = 0x0010_bb18;
    const QUERY_FN: u32 = 0x0010_bd10;
    const IDX_FN: u32 = 0x0010_c140;
    const ATTACK_FN: u32 = 0x0010_c0a8;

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

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i].to_bits()
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, -0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 199.0, 200.0, 201.0, 300.0,
                    499.0, 500.0, 501.0, 800.0, 1000.0, 5.0, -2.5,
                ],
            )
        }
    }

    fn put_lit(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP - off, v);
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESF, v);
            }
        };
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_2a00 ^ entry as u64, 0);
                c.pc = entry;
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                c.bus.write64(RES, 0);
                c.bus.write32(RESF, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ---------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The next call index of fake counter `k`.
    fn next_call(c: &mut Cpu, k: u32) -> u32 {
        let n = c.bus.read32(CNT + 4 * k);
        c.bus.write32(CNT + 4 * k, n + 1);
        n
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
                for k in 0..8 {
                    c.bus.write32(CNT + 4 * k, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_mem_copy s14 OVERRIDE_003E6574 f_003e6574__generated |c| answer(c, 0);
        fake_upd_dist s00 OVERRIDE_00112FB0 f_00112fb0__generated |c| {
            let (p1, p2) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
            let (v1, v2) = (c.bus.read32(A_ALONG), c.bus.read32(A_OTHER));
            c.bus.write32(p1, v1);
            c.bus.write32(p2, v2);
            answer(c, 0)
        };
        fake_select_race s00 OVERRIDE_001127F0 f_001127f0__generated |c| {
            let n = next_call(c, 0);
            let p = c.bus.read32(T_PATHS + 4 * (n % 4));
            let rider = c.g[A0][0] as u32;
            c.bus.write32(rider + R_RACE_PATH, p);
            answer(c, 0)
        };
        fake_select_ai s00 OVERRIDE_00112A50 f_00112a50__generated |c| {
            let rider = c.g[A0][0] as u32;
            let v = c.bus.read32(A_AI_TARGET);
            c.bus.write32(rider + R_AI_POINT_TARGET, v);
            answer(c, 0)
        };
        fake_handle s00 OVERRIDE_0010E5D8 f_0010e5d8__generated |c| answer(c, 0);
        fake_length s07 OVERRIDE_0026AC48 f_0026ac48__generated |c| {
            let v = c.bus.read32(A_LEN);
            answer_f(c, v)
        };
        fake_close_from s07 OVERRIDE_0026A638 f_0026a638__generated |c| {
            let v = c.bus.read32(A_CLOSE_FROM);
            answer_f(c, v)
        };
        fake_close s07 OVERRIDE_0026A428 f_0026a428__generated |c| {
            let v = c.bus.read32(A_CLOSE);
            answer_f(c, v)
        };
        fake_point_at s07 OVERRIDE_0026AB20 f_0026ab20__generated |c| {
            let out = c.g[A0][0] as u32;
            let w = [
                c.f[12],
                c.bus.read32(T_POINT),
                c.bus.read32(T_POINT + 4),
                c.bus.read32(T_POINT + 8),
            ];
            put_vec(c, out, w);
            answer(c, 0)
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.5) + fc(0.25)).0)
        };
        fake_look s00 OVERRIDE_00112588 f_00112588__generated |c| {
            let v = c.bus.read32(A_LOOK);
            answer_f(c, v)
        };
        fake_save s00 OVERRIDE_001125A8 f_001125a8__generated |c| answer(c, 0);
        fake_zero s00 OVERRIDE_001125B8 f_001125b8__generated |c| {
            let v = c.bus.read32(A_ZERO_V0);
            answer(c, v)
        };
        fake_split s00 OVERRIDE_0010E558 f_0010e558__generated |c| answer(c, 0);
        fake_air_reset s00 OVERRIDE_00113198 f_00113198__generated |c| answer(c, 0);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_frame s00 OVERRIDE_001298C8 f_001298c8__generated |c| {
            let v = c.bus.read32(A_FRAME);
            answer(c, v)
        };
        fake_rand s10 OVERRIDE_00317810 f_00317810__generated |c| {
            let n = next_call(c, 1);
            let r = c.bus.read32(T_RAND + 4 * (n % 4));
            answer(c, r)
        };
        fake_anim s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let v = c.bus.read32(A_ANIM);
            answer(c, v)
        };
        fake_event s00 OVERRIDE_0010BC98 f_0010bc98__generated |c| {
            let v = c.bus.read32(A_EVENT);
            answer(c, v)
        };
        fake_segment s00 OVERRIDE_0010BB18 f_0010bb18__generated |c| {
            let out = c.g[A1][0] as u32;
            let (x, y) = (c.f[12], c.f[13]);
            c.bus.write32(out, x);
            c.bus.write32(out + 4, y);
            let v = c.bus.read32(A_SEG);
            answer(c, v)
        };
        fake_query s00 OVERRIDE_0010BD10 f_0010bd10__generated |c| {
            let out = c.g[A1][0] as u32;
            for i in 0..0x30 {
                let w = c.bus.read32(MARKERS + 4 * i);
                c.bus.write32(out + 4 * i, w);
            }
            let v = c.bus.read32(A_COUNT);
            answer(c, v)
        };
        fake_idx s00 OVERRIDE_0010C140 f_0010c140__generated |c| {
            let v = c.bus.read32(A_IDX);
            answer(c, v)
        };
        fake_attack s00 OVERRIDE_0010C0A8 f_0010c0a8__generated |c| {
            let n = next_call(c, 2);
            let v = c.bus.read32(T_ATTACK + 4 * (n % 4));
            answer(c, v)
        };
    }

    /// The given slots of the vtable at `vt` (`{ short delta; short; fn }`, each at a random
    /// aligned `this` delta) pointing at the given functions.
    fn put_vt(c: &mut Cpu, r: &mut Rng, vt: u32, slots: &[(u32, u32)]) {
        for &(slot, f) in slots {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(vt + slot * 8, delta as u16);
            put32(c, vt + slot * 8 + 4, f);
        }
    }

    /// The paths of the progress updates: two path objects sharing one vtable (slot 1: segment
    /// query, slot 2: event test), their lengths, and the manager chain with its frame counter.
    fn path_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        for p in [PATH1, PATH2] {
            fill(c, r, p, 0x20);
            put32(c, p + PATH_VTABLE, VT_PATH);
            let len = rf(r);
            put32(c, p + PATH_LENGTH, len);
        }
        put_vt(c, r, VT_PATH, &[(1, SEGMENT_FN), (2, EVENT_FN)]);
        put32(c, AI_MANAGER_PTR, AIMGR);
        put32(c, AIMGR + AIM_HOLDER, HOLDER);
        put32(c, HOLDER + HOLDER_AI, AIOBJ);
        let frame = pick(r, &[0, 60, 120, 1, 59, 0xffff_ffc4, 180, 7]);
        put32(c, AIOBJ + AI_FRAME, frame);
        put32(c, A_EVENT, pick(r, &[0, 1, 0xffff_ffff, 0x1234]));
        for i in 0..4 {
            let p = pick(r, &[PATH1, PATH2]);
            put32(c, T_PATHS + 4 * i, p);
        }
        put32(c, A_LEN, rf(r));
        put32(c, A_ALONG, rf(r));
        put32(c, A_OTHER, rf(r));
        for i in 0..3 {
            let w = rf(r);
            put32(c, T_POINT + 4 * i, w);
        }
    }

    // --- Rider_UpdateRaceProgress. -----------------------------------------------------------------

    /// Every branch: the path selection runs (previous distance positive) or not; far (500 units)
    /// with the second boundary (frame counter) or near; the end check selects (path length minus
    /// 200 below the second float) or the event test answers; the new path equals the old one or
    /// not (the select fake writes one of two paths); entry counts from none to five and a
    /// negative one; shared-list records matching the rider's entries or not (the pools overlap),
    /// empty or not for the leftover loop.
    #[test]
    fn update_race_progress_boundary() {
        run(
            a_rider_update_race_progress,
            0x0011_2338,
            1500,
            &|c, r, _| {
                path_fixture(c, r);
                fill(c, r, RIDER, 0x400);
                fill(c, r, RACE_EVENTS, 24);
                let count = pick(r, &[0, 1, 2, 3, 4, 5, 3, 2, 0xffff_ffff]);
                put32(c, RIDER + R_RACE_ENTRY_COUNT, count);
                for i in 0..6 {
                    let a = pick(r, &[0, 1, 2, 3]);
                    let b = pick(r, &[0, 1, 2]);
                    put32(c, RIDER + R_RACE_ENTRIES + 16 * i, a);
                    put32(c, RIDER + R_RACE_ENTRIES + 16 * i + 4, b);
                    let a = pick(r, &[0, 1, 2, 3]);
                    let b = pick(r, &[0, 1, 2]);
                    put32(c, RACE_EVENTS + 16 * i, a);
                    put32(c, RACE_EVENTS + 16 * i + 4, b);
                }
                let prev = pickf(r, &[-5.0, 0.0, 10.0, 1000.0, 3.0]);
                put32(c, RIDER + R_DIST_PREV, prev);
                put32(c, RIDER + R_DIST, rf(r));
                let path = pick(r, &[PATH1, PATH2]);
                put32(c, RIDER + R_RACE_PATH, path);
                put32(c, RIDER + R_RACE_PATH_CURSOR, CURSOR);
                args(c, &[RIDER]);
            },
        );
    }

    // --- Rider_UpdateAIPathProgress. ---------------------------------------------------------------

    /// Every branch: the search flag from the zero method (0 / 1 / other); the path selection
    /// (previous distance positive or not; far with the second boundary, the end check, the event
    /// test, each selecting or not; the select fake rewrites the look-ahead target); the heading
    /// for `dx` zero (with `dy` zero, positive, negative), `dx` positive and negative (with `dy`
    /// positive and not).
    #[test]
    fn update_ai_path_progress_boundary() {
        run(
            a_rider_update_ai_path_progress,
            0x0011_25c0,
            1800,
            &|c, r, _| {
                path_fixture(c, r);
                fill(c, r, RIDER, 0x400);
                put32(c, RIDER + R_AI_PATH, pick(r, &[PATH1, PATH2]));
                put32(c, RIDER + R_AI_PATH_CURSOR, CURSOR);
                put32(c, RIDER + R_AI_PROGRESS, rf(r));
                put32(c, RIDER + R_AI_SEARCH_DIST, rf(r));
                put32(c, RIDER + R_DIST_PREV, pickf(r, &[-5.0, 0.0, 10.0, 1000.0]));
                let pool = [0.0, 1.0, -1.0, 5.0, -2.5, 0.0];
                put32(c, RIDER + R_AI_POINT_TARGET, pickf(r, &pool));
                put32(c, RIDER + R_AI_POINT_TARGET + 4, pickf(r, &pool));
                put32(c, A_AI_TARGET, pickf(r, &pool));
                put32(c, A_CLOSE_FROM, rf(r));
                put32(c, A_CLOSE, rf(r));
                put32(c, A_LOOK, pickf(r, &[796.0, 200.0, 0.0, -10.0, 3.0]));
                put32(c, A_ZERO_V0, pick(r, &[0, 1, 2, 0xffff_ffff]));
                // The point's lanes through the fake (x is `f12`, the rest from the table).
                put32(c, T_POINT, pickf(r, &pool));
                put32(c, T_POINT + 4, pickf(r, &pool));
                put_lit(c, LIT_HALF_NEG, 1.25f32.to_bits());
                put_lit(c, LIT_HALF_POS, 2.25f32.to_bits());
                put_lit(c, LIT_PI_ADD, 3.25f32.to_bits());
                put_lit(c, LIT_PI_SUB, 4.5f32.to_bits());
                args(c, &[RIDER]);
            },
        );
    }

    // --- Rider_GetAIPathLookAheadDist and the other leaves. ----------------------------------------

    #[test]
    fn get_ai_path_look_ahead_dist_boundary() {
        store_f0!(t, a_rider_get_ai_path_look_ahead_dist);
        run(t, 0x0011_2588, 40, &|c, r, _| {
            let flag = pick(r, &[0, 1, 0xffff_ffff, 0x8000_0000, 7]);
            args(c, &[RIDER, flag]);
            if r.next_u32() % 4 == 0 {
                // A nonzero upper half with a zero lower half (a 64-bit test).
                c.g[A1][0] = 0x1_0000_0000;
            }
        });
    }

    #[test]
    fn get_ai_path_look_ahead_dist_values() {
        assert_eq!(rider_get_ai_path_look_ahead_dist(0, 1).to_f32(), 796.0);
        assert_eq!(rider_get_ai_path_look_ahead_dist(0, 0).to_f32(), 200.0);
        assert_eq!(
            rider_get_ai_path_look_ahead_dist(0, 1 << 32).to_f32(),
            796.0
        );
    }

    #[test]
    fn save_ai_path_look_ahead_boundary() {
        fakes::boundary_mapped(
            a_rider_save_ai_path_look_ahead,
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_2a01, 0);
                c.pc = 0x0011_25a8;
                fill(c, &mut r, RIDER + 0x480, 0x40);
                args(c, &[RIDER]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn return_zero_25b8_boundary() {
        store_v0!(t, a_rider_return_zero_25b8);
        run(t, 0x0011_25b8, 20, &|c, _, _| args(c, &[RIDER]));
    }

    #[test]
    fn get_dist_to_finish_boundary() {
        store_f0!(t, a_rider_get_dist_to_finish);
        run(t, 0x0011_3128, 60, &|c, r, _| {
            fill(c, r, RIDER + 0x4c0, 0x10);
            let v = rf(r);
            put32(c, RIDER + R_DIST, v);
            args(c, &[RIDER]);
        });
    }

    /// The path choice comes round once a second at every rate.
    #[test]
    fn reselect_follows_the_rate() {
        for hz in [60u32, 120, 240] {
            for now in [0, hz / 2, hz - 1, hz, hz + 1, 2 * hz] {
                let mut c = crate::difftest::fresh();
                tick::set_for_test(&mut c, hz);
                put32(&mut c, AI_MANAGER_PTR, AIMGR);
                put32(&mut c, AIMGR + AIM_HOLDER, HOLDER);
                put32(&mut c, HOLDER + HOLDER_AI, AIOBJ);
                put32(&mut c, AIOBJ + AI_FRAME, now);
                assert_eq!(reselect_due(&mut c), now % hz == 0, "{hz} Hz, tick {now}");
            }
        }
    }

    // --- AirPredictor_ctor and Rider_dtorFree. -----------------------------------------------------

    #[test]
    fn air_predictor_ctor_boundary() {
        store_v0!(t, a_air_predictor_ctor);
        run(t, 0x0011_3138, 60, &|c, r, _| {
            arm(c);
            fill(c, r, F + 0x100, 0x40);
            let this = pick(r, &[F + 0x100, F + 0x140, F + 0x180]);
            args(c, &[this]);
        });
    }

    #[test]
    fn rider_dtor_free_boundary() {
        run(a_rider_dtor_free, 0x0011_3170, 100, &|c, r, _| {
            arm(c);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0001]);
            args(c, &[RIDER, flags]);
        });
    }

    // --- Rider_UpdateDistToFinish. -----------------------------------------------------------------

    /// Not closer, closer with no split list / all markers ahead / markers walked (the list is
    /// cut by a zero distance, by a marker ahead of the rider, or by the sixth entry), the segment
    /// query through the path's vtable (random `this` delta).
    #[test]
    fn update_dist_to_finish_boundary() {
        run(
            a_rider_update_dist_to_finish,
            0x0011_2fb0,
            2000,
            &|c, r, _| {
                path_fixture(c, r);
                fill(c, r, RIDER, 0x400);
                put32(c, RIDER + R_RACE_PATH, pick(r, &[PATH1, PATH2]));
                put32(c, RIDER + R_RACE_PATH_CURSOR, pick(r, &[CURSOR, 0x1234]));
                let pool = [0.0, 50.0, 200.0, 600.0, 1500.0, 300.0, 2000.0];
                put32(
                    c,
                    RIDER + R_DIST_PREV,
                    pickf(r, &[0.0, 100.0, 700.0, 1800.0, 2500.0]),
                );
                put32(
                    c,
                    A_CLOSE_FROM,
                    pickf(r, &[0.0, 300.0, 900.0, 1700.0, 2400.0, 5000.0]),
                );
                put32(
                    c,
                    PATH1 + PATH_LENGTH,
                    pickf(r, &[1000.0, 2000.0, 3000.0, 2500.0]),
                );
                put32(
                    c,
                    PATH2 + PATH_LENGTH,
                    pickf(r, &[1000.0, 2000.0, 3000.0, 2500.0]),
                );
                put32(c, A_SEG, pick(r, &[0, 1, 0xffff_ffff, 77]));
                let k = pick(r, &[0, 1, 2, 3, 6]);
                for i in 0..6u32 {
                    let w0 = r.next_u32();
                    put32(c, SPLITS + 8 * i, w0);
                    let d = if i == 0 && k == 0 { 0 } else { pickf(r, &pool) };
                    put32(c, SPLITS + 8 * i + 4, d);
                }
                args(c, &[RIDER, OUT + 0x100, OUT + 0x104, OUT + 0x110]);
            },
        );
    }

    // --- ComputerActorRider_FindJumpMarker. --------------------------------------------------------

    /// Marker counts (none, negative, some, the maximum), a jump marker at any position (or none),
    /// the start before / after the rider, flags with every bit pattern, the track's marker query
    /// through the vtable (random `this` delta).
    #[test]
    fn find_jump_marker_boundary() {
        store_v0!(t, a_computer_actor_rider_find_jump_marker);
        run(t, 0x0010_b980, 1500, &|c, r, seed| {
            arm(c);
            fill(c, r, AI, 0x400);
            fill(c, r, RIDER2, 0x400);
            fill(c, r, OUTS, 0x40);
            put32(c, AI + AI_RIDER, RIDER2);
            put32(c, RIDER2 + R_TRACK, TRACK);
            put32(c, RIDER2 + R_TRACK_X, rf(r));
            put32(
                c,
                RIDER2 + R_TRACK_DIST,
                pickf(r, &[0.0, 50.0, 100.0, -10.0, 300.0]),
            );
            put32(c, TRACK + PATH_VTABLE, VT_TRACK);
            put_vt(c, r, VT_TRACK, &[(1, QUERY_FN)]);
            put32(c, A_COUNT, pick(r, &[0, 0xffff_ffff, 1, 2, 3, 5, 12, 12]));
            for i in 0..12u32 {
                let ty = pick(r, &[0x10, 0x10, 0, 1, 2, 0x10]);
                put32(c, MARKERS + 16 * i, ty);
                put32(c, MARKERS + 16 * i + 4, r.next_u32());
                put32(
                    c,
                    MARKERS + 16 * i + 8,
                    pickf(r, &[0.0, 40.0, 100.0, 200.0, -5.0, 60.0]),
                );
                put32(c, MARKERS + 16 * i + 12, rf(r));
            }
            for i in 0..3 {
                let w = rf(r);
                put32(c, T_POINT + 4 * i, w);
            }
            put_lit(c, 0x7e08, pickf(r, &[27.77778, 1.0, 0.5]));
            // Seeds 1 and 2 (mod 4): the speed goes to the actor's own `desired_speed`, as the
            // game's callers hand it over; odd seeds adopt the `_vb$6cRider` word and the
            // actor's own fields as live typed objects with wrong bytes behind them (after every
            // raw write).
            let speed_out = if matches!(seed % 4, 1 | 2) {
                AI + OWN_FIELDS
            } else {
                OUTS
            };
            if seed % 2 == 1 {
                adopt_actor(c);
            }
            args(
                c,
                &[
                    AI,
                    speed_out,
                    OUTS + 0x10,
                    OUTS + 0x20,
                    OUTS + 0x30,
                    OUTS + 0x40,
                    OUTS + 0x50,
                ],
            );
        });
    }

    /// The actor's `_vb$6cRider` word and its own fields (`ComputerFields`) as live typed objects
    /// with wrong bytes behind them: after every raw write of the fixture.
    fn adopt_actor(c: &mut Cpu) {
        crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, AI + AI_RIDER);
        crate::difftest::adopt_stale::<ssx3_game_base::race::rider_owner::ComputerFields>(
            c,
            AI + OWN_FIELDS,
        );
    }

    // --- ComputerActorRider_ShouldAttackBack. ------------------------------------------------------

    /// The timer negative / running / expired; the frame phase; no riders, riders with the AI's own
    /// index, not attacking, attacking but far, with another animation kind, with the right kind
    /// and every roll (below, at and above 25, and a huge one).
    #[test]
    fn should_attack_back_boundary() {
        store_v0!(t, a_computer_actor_rider_should_attack_back);
        run(t, 0x0010_da10, 2500, &|c, r, seed| {
            arm(c);
            fill(c, r, AI, 0x400);
            fill(c, r, RIDER2, 0x400);
            put32(c, AI + AI_RIDER, RIDER2);
            let timer = pickf(r, &[-1.0, 0.0, 0.0, 0.0, 0.5, 2.0, -0.0]);
            put32(c, AI + AI_ATTACK_TIMER, timer);
            put32(c, AI + AI_ATTACK_DECISION, pick(r, &[0, 1, 0xffff_ffff, 5]));
            put_lit(c, 0x7ce4, pickf(r, &[0.0166667, 1.0, 0.25]));
            put32(c, AI_MANAGER_PTR, AIMGR);
            put32(c, AIMGR + AIM_HOLDER, HOLDER);
            put32(c, HOLDER + HOLDER_AI, AIOBJ);
            fill(c, r, AIOBJ, 0x40);
            put32(c, AIOBJ + AI_COUNT, pick(r, &[0, 1, 2, 3, 4, 4, 3]));
            put32(c, A_FRAME, pick(r, &[0, 6, 12, 1, 5, 0xffff_fffa, 7, 0]));
            put32(c, A_ANIM, pick(r, &[0xd, 0xd, 0, 5]));
            put32(c, A_IDX, pick(r, &[0, 1, 2, 3, 9]));
            for i in 0..4 {
                let v = pick(r, &[0, 1, 1, 0xffff_ffff]);
                put32(c, T_ATTACK + 4 * i, v);
                let v = pick(
                    r,
                    &[0, 24, 25, 99, 100, 12345, 0xffff_ffff, 0x8000_0000, 124],
                );
                put32(c, T_RAND + 4 * i, v);
            }
            // My rider: its interface (slot 7) and the distance table.
            put32(c, RIDER2 + R_IFACE, VT_ME);
            put_vt(c, r, VT_ME, &[(7, IDX_FN)]);
            for i in 0..4u32 {
                let d = pickf(r, &[0.0, 100.0, 199.0, 200.0, 300.0]);
                put32(c, RIDER2 + LINK_SIZE * i + LINK_DIST, d);
                // The other riders: their interface (slot 8) and animation controller.
                let o = OTHERS + 0x1000 * i;
                fill(c, r, o + 0x6c0, 8);
                fill(c, r, o + 0x780, 4);
                put32(c, o + R_IFACE, VT_OTHER);
                put32(c, o + R_ANIM_CTL, 0x1000 + i);
                put32(c, AIOBJ + AI_RIDERS + 4 * i, o);
            }
            put_vt(c, r, VT_OTHER, &[(8, ATTACK_FN)]);
            // Odd seeds: the `_vb$6cRider` word and the actor's own fields are live typed objects
            // with wrong bytes behind them (after every raw write).
            if seed % 2 == 1 {
                adopt_actor(c);
            }
            args(c, &[AI]);
        });
    }
}
