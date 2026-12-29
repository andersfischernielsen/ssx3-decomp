//! `src/ai/computer.cpp` (`cRider` and `cAI`, the rider AI), native (`docs/plans/single-loop.md`,
//! cluster n7, list `list-n7-ai-computer-13`): `Rider_InitTrackPaths` (0x112180,
//! `cRider::initPath`), `AI_ResetRiderRelations` (0x10f3b8, `cAI::RefreshGroupAI`),
//! `Rider_SnapToNearestAIPath` (0x112d58), `Rider_ResetMissionMetrix` (0x10f2b8),
//! `RiderBase_UpdateFX` (0x111948), `RiderBase_RenderFX` (0x1119f8), `RiderBase_LoadState`
//! (0x111d98) and `Rider_GetStartDistToFinish` (0x113130).
//!
//! The riders' fields go through the typed rider (`read_rider`, `with_rider`). The track path's distance goes
//! through `read_track_path`. The AI manager stays in guest RAM where the register-level code reads it, through the named
//! offsets below; so do the rider fields a callee reads or fills through a pointer. Everything the bodies call (the path
//! queries, the rider's virtuals, the FX objects, the save-state sub-objects and the save
//! stream's virtual `read`) is still register-level and stays a `gcall` / `gvcall` by address;
//! the arguments are the registers the old bodies left set (`t0` / `t1` of the path queries are
//! set before the call, `gcall` leaves them alone). The buffers the path queries fill and read
//! (`Rider_InitTrackPaths`, `Rider_SnapToNearestAIPath`, `RiderBase_LoadState`) are lent guest
//! memory (`scratch::lend`), only the words the callees receive.
//!
//! Floats: FPU arithmetic through [`FpuF32`] in the old operation order, the VU0 macro code
//! (vector difference, sum, scale and the squared length) through [`VuF32`] lane by lane, as the
//! other units of this crate. The literals the old bodies built with `lui` (1.0, 200.0, 796.0) are
//! plain constants; `.lit4` constants are read from guest memory (`gp - off`). The float
//! register the old code leaves for callees (`f12`) is set where the old body set it:
//! `Rider_InitTrackPaths` leaves `f12 = 0` for `Rider_Place` and `parameter + 796.0` for the last
//! path query; everything else leaves the caller's `f12` / `f13` alone.
//!
//! Not reproduced on purpose: cycle charges, event delivery in the loops, register saves, VU0
//! register / accumulator leftovers, FCC leftovers, the scratch float registers, the scratch
//! stores of the vector differences in `Rider_SnapToNearestAIPath` (`sp+0x30/0x40/0x50`: only
//! temporaries, never read by a callee), the stale `a1`..`a3` / `t*` of calls whose callee does
//! not read them. Kernel services: none. No tick-rate conversion applies: no value here is a
//! time step.

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{
    Ai, Rider, read_rider, read_track_path, with_hint, with_path_info, with_rider,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::world::find_patch;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ----------------------------------------------------

/// `gPaths`, the path data object every path query takes.
const PATHS: u32 = 0x004d_33a0;
/// `Rider_Place(rider, const Vec4 *pos, const Vec4 *dir, int mode)` (0x11d660); `f12` = 0.
const RIDER_PLACE: u32 = 0x0011_d660;
/// `float Path_GetClosestPointFrom(path, const Vec4 *pos, Vec4 *out_a, float *out_b, t0 = state,
/// t1 = 1)` (0x26a638): `f0` out.
const CLOSEST_POINT_FROM: u32 = 0x0026_a638;
/// `Path_GetPointAtDistance(Vec4 *out, path, 0)` with `f12` the distance (0x26ab20).
const POINT_AT_DISTANCE_F12: u32 = 0x0026_ab20;
/// `float Path_GetClosestPoint(path, const Vec4 *pos, Vec4 *out, float *distance, t0 = 1)`
/// (0x26a428): `f0` out.
const CLOSEST_POINT: u32 = 0x0026_a428;
/// `Path_FindMarkerBoundary(Vec4 *out, path, const float *distance)` (0x269f18).
const POINT_AT_DISTANCE: u32 = 0x0026_9f18;

/// The FX objects' per-frame update calls: (offset in the rider base, callee).
const UPDATE_FX_CALLS: [(u32, u32); 12] = [
    (0xd30, 0x0039_2d18),
    (0x3b0, 0x002d_d0b8),
    (0x470, 0x002d_abc8),
    (0x520, 0x002e_8938),
    (0x610, 0x002e_66b8),
    (0x9c0, 0x002e_add0),
    (0xad0, 0x002e_f6d0),
    (0xaf0, 0x002d_4c08),
    (0xb00, 0x002e_39d8),
    (0xb40, 0x002d_f920),
    (0xc70, 0x002f_1150),
    (0xd20, 0x002f_6518),
];

/// The FX objects' render calls.
const RENDER_FX_CALLS: [(u32, u32); 11] = [
    (0x3b0, 0x002d_dab8),
    (0x470, 0x002d_b478),
    (0x520, 0x002e_a480),
    (0x610, 0x002e_7a10),
    (0x9c0, 0x002e_b198),
    (0xad0, 0x002e_f950),
    (0xaf0, 0x002d_5048),
    (0xb00, 0x002e_3af8),
    (0xb40, 0x002e_24d0),
    (0xc70, 0x002f_1510),
    (0xd20, 0x002f_6908),
];

/// `RiderAnim_LoadState(anim, stream)`, `RiderModel_LoadState(model, stream)`,
/// `AirPredictor_LoadState(predictor, stream)`, `RiderMetrix_LoadState(metrix, stream)`.
const ANIM_LOAD_STATE: u32 = 0x0010_4de0;
const MODEL_LOAD_STATE: u32 = 0x0031_0ee0;
const AIR_PREDICTOR_LOAD_STATE: u32 = 0x0011_3ad8;
const METRIX_LOAD_STATE: u32 = 0x0011_74e8;
/// The sub-state load calls with the stream in `a1`: (offset in the rider base, callee).
const LOAD_STATE_SUBS_A: [(u32, u32); 14] = [
    (0x20, 0x0013_ace8),
    (0x30, 0x0013_8b10),
    (0xb0, 0x0013_c618),
    (0x110, 0x0013_99a8),
    (0x1d0, 0x0013_15d0),
    (0x210, 0x0012_fc28),
    (0x230, 0x0013_6230),
    (0x290, 0x0012_c590),
    (0x2b0, 0x0013_2878),
    (0x2c0, 0x0012_e740),
    (0x350, 0x0012_f5e8),
    (0x360, 0x0012_c9f8),
    (0x370, 0x0013_30f0),
    (0x390, 0x0013_6920),
];
/// The FX objects' load calls (the stream is not an argument).
const LOAD_STATE_SUBS_B: [(u32, u32); 9] = [
    (0x3b0, 0x002d_cf28),
    (0x470, 0x002d_aa78),
    (0x520, 0x002e_8560),
    (0x610, 0x002e_6640),
    (0x9c0, 0x002e_adc0),
    (0xad0, 0x002e_f6a0),
    (0xaf0, 0x002d_4be0),
    (0xb00, 0x002e_3930),
    (0xc70, 0x002f_1148),
];
const BUILD_BONE_MATRICES: u32 = 0x0031_03f0;
const UPDATE_SPHERE_TREE: u32 = 0x0010_6828;

// --- Guest data and struct offsets. ---------------------------------------------------------------

/// The FX switch (`gp + 0x1444`).
const GP_FX_SWITCH: u32 = 0x1444;
/// `.lit4`: the relation distance default (1e10) and the nearest-path score start.
const LIT_RELATION_DISTANCE: u32 = 0x7cb0;
const LIT_SCORE_START: u32 = 0x7c78;

/// The rider's relation table has six entries.
const RELATIONS: u32 = 6;
/// The handler's ground-motion `_vb$6cRider` word (`+0x18`, a typed `VbPtr` read with `vbase`),
/// and the rider offsets that stay raw: the current position (`+0x110`, a pointer handed to the
/// path queries) and the controller sub-object (`+0x6c0`, the vptr).
const R_PART: u32 = 0x18;
const R_POS: u32 = 0x110;
const R_CONTROLLER: u32 = 0x6c0;
/// Path cursor state: the cursor word (`+0x14`) reset to -1.
/// Marker record: position (`+8`), direction (`+0x14`), the two path objects (`+0x20`, `+0x24`).
const M_POS: u32 = 0x8;
const M_DIR: u32 = 0x14;
const M_TRACK_PATH: u32 = 0x20;
const M_AI_PATH: u32 = 0x24;
/// Rider aim data the path queries fill through pointers: the aim point (`+0x490`), the path
/// parameter (`+0x4c4`) and the query's second output (`+0x4c8`).
const R_AIM_POINT: u32 = 0x490;
const R_PARAM_B: u32 = 0x4c4;
const R_AIM_AUX: u32 = 0x4c8;

/// The rider controller's virtual at slot 8 (`+0x40`; the "refuses a path" / is-human query),
/// slot 9 (`+0x48`; the FX skip query) and the stream's `read(buf, len)` at slot 2 (`+0x10`).
const SLOT_CONTROLLER_QUERY: u32 = 8;
const SLOT_FX_SKIP: u32 = 9;
const SLOT_STREAM_READ: u32 = 2;

/// `200.0` and `796.0` (built with `lui`) and `1.0`'s bits.
const TWO_HUNDRED: FpuF32 = FpuF32(0x4348_0000);
const LOOK_AHEAD: FpuF32 = FpuF32(0x4447_0000);
const ONE_BITS: u32 = 0x3f80_0000;

// --- Helpers. ---------------------------------------------------------------------------------------

fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, sx(v));
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// The float the last callee left in `f0`.
fn f0(c: &Cpu) -> FpuF32 {
    FpuF32(c.f[0])
}

/// A VU result as an FPU value (the bits move through `qmfc2` and `mtc1`).
fn as_fpu(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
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

/// A quadword store (`sq` / `sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `a + b`, lane by lane (`vadd`).
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `a - b`, lane by lane (`vsub`).
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `a * s` for a broadcast scalar (`vmul` with a `.x` broadcast).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane squared length the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x
/// plus lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

// --- Rider_GetStartDistToFinish. ----------------------------------------------------------------

/// `float Rider_GetStartDistToFinish(Rider *self)` (0x113130): the float at `+0x4d8`.
pub fn rider_get_start_dist_to_finish(c: &mut Cpu, this: u32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, this, |r| r.total_path_distance))
}

// --- Rider_ResetMissionMetrix. --------------------------------------------------------------------

/// `void Rider_ResetMissionMetrix(Rider *self)` (0x10f2b8, `cRider::flagEventMissionStart`): fire
/// the mission-start HUD event on the rider's metrics (`+0x790`). The result is the callee's.
pub fn rider_reset_mission_metrix(c: &mut Cpu, this: u32) -> R<u32> {
    let metrix = read_rider(c, this, |r| r.metrix);
    crate::ridermetrix_7::call_show_hud_msg_1a(c, metrix)
}

// --- RiderBase_UpdateFX / RiderBase_RenderFX. ---------------------------------------------------

/// The shape of both FX passes: when the FX switch (`gp + 0x1444`) is set, ask the rider's
/// controller (`self->rider + 0x6c0`, virtual slot 9) whether to skip (a nonzero 64-bit answer
/// skips); unless it says so, run every FX object's call with `a0 = self + offset`.
fn fx_pass(c: &mut Cpu, this: u32, calls: &[(u32, u32)]) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if rd32(c, at(gp, GP_FX_SWITCH)) != 0 {
        let rider = vbase(c, at(this, R_PART));
        gvcall(c, at(rider, R_CONTROLLER), 0, SLOT_FX_SKIP, &[])?;
        if c.g[V0][0] != 0 {
            return Ok(());
        }
    }
    for &(off, target) in calls {
        let object = at(this, off);
        c.lend_at(&[object], |c| gcall(c, target, [object]))?;
    }
    Ok(())
}

/// `void RiderBase_UpdateFX(RiderBase *self)` (0x111948): per-frame update of the rider's FX
/// objects (board trail, spray, wake ...), skipped when the FX switch is off or the rider says
/// to.
pub fn rider_base_update_fx(c: &mut Cpu, this: u32) -> R<()> {
    fx_pass(c, this, &UPDATE_FX_CALLS)
}

/// `void RiderBase_RenderFX(RiderBase *self)` (0x1119f8): the render pass of the same FX
/// objects.
pub fn rider_base_render_fx(c: &mut Cpu, this: u32) -> R<()> {
    fx_pass(c, this, &RENDER_FX_CALLS)
}

// --- AI_ResetRiderRelations. ---------------------------------------------------------------------

/// `void AI_ResetRiderRelations(AI *ai)` (0x10f3b8, `cAI::RefreshGroupAI`): for every rider `i`
/// below the rider count (`+0x78`, signed, read again each time) reset its six relation entries:
/// `valid` is whether rider `i` is loaded (0 for `j == i` and for `j` past the count), the is-human
/// word is the controller's virtual slot 8 of rider `j` (for `j` below the count), the distance
/// the `.lit4` default, the other words zero; then the rider's distance to the finish (`+0x4d8`)
/// and `-1` (`+0xe8`).
pub fn ai_reset_rider_relations(c: &mut Cpu, ai: u32) -> R<()> {
    let count = |c: &mut Cpu| c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
    let rider_at = |c: &mut Cpu, i: u32| -> R<u32> {
        match c.read_object::<Ai, _>(ai, |a| a.riders.get(i as usize).copied()) {
            Some(r) => Ok(r),
            None => {
                (c.hooks.fatal)(
                    c,
                    0x0010_f3b8,
                    "AI_ResetRiderRelations: rider index past the AI's table",
                );
                Err(Unwound)
            }
        }
    };
    if count(c) <= 0 {
        return Ok(());
    }
    let mut i: u32 = 0;
    loop {
        for j in 0..RELATIONS {
            let rider = rider_at(c, i)?;
            let slot = j as usize;
            let mut valid = 0;
            if i != j && (j as i32) < count(c) {
                crate::rider_accessors::call_is_loaded(c, rider)?;
                valid = (c.g[V0][0] != 0) as i32;
            }
            with_rider(c, rider, |r| r.relations[slot].valid = valid);
            if (j as i32) < count(c) {
                let other = rider_at(c, j)?;
                gvcall(c, at(other, R_CONTROLLER), 0, SLOT_CONTROLLER_QUERY, &[])?;
                let human = c.g[V0][0] as u32 as i32;
                let rider = rider_at(c, i)?;
                with_rider(c, rider, |r| r.relations[slot].is_human = human);
            }
            let distance = lit(c, LIT_RELATION_DISTANCE).to_f32();
            let rider = rider_at(c, i)?;
            with_rider(c, rider, |r| {
                let pair = &mut r.relations[slot];
                pair.distance = distance;
                pair.angle = 0.0;
                pair.collide_tick = 0;
                pair.overlap_tick = 0;
                pair.punch_tick = 0;
                pair.aggressive = 0;
                pair.last_taunt_tick = 0;
            });
        }
        let rider = rider_at(c, i)?;
        crate::computer_4::call_rider_get_dist_to_finish(c, rider)?;
        let dist = f0(c).to_f32();
        let rider = rider_at(c, i)?;
        with_rider(c, rider, |r| {
            r.total_path_distance = dist;
            r.prev_ranking = -1;
        });
        i += 1;
        if (i as i32) >= count(c) {
            return Ok(());
        }
    }
}

// --- Rider_InitTrackPaths. ----------------------------------------------------------------------

/// The lent buffer: the direction at `+0`, the position at `+0x10`, the first path query's second
/// output at `+0x20`.
const INIT_BYTES: u32 = 0x30;
const INIT_DIR: u32 = 0;
const INIT_POS: u32 = 0x10;
const INIT_OUT: u32 = 0x20;

/// `void Rider_InitTrackPaths(Rider *self, int place)` (0x112180, `cRider::initPath`): find the
/// rider's start marker; with `place` (the whole 64-bit register is tested) put the rider at
/// `pos + dir * angle` facing `dir` (`Rider_Place`, `f12 = 0`); then bind the rider's two path
/// objects (`+0xab4` / `+0xab8`, from the marker), reset their cursors and compute the pace
/// distances (`+0x4d0`, `+0x4d4`), the path parameters (`+0x4c0`, `+0x4c4`) and the aim point
/// (`+0x4a0`).
pub fn rider_init_track_paths(c: &mut Cpu, this: u32, place: u64) -> R<()> {
    lend(c, INIT_BYTES, |c, fp| {
        let id = read_rider(c, this, |r| r.ai_index) as u32;
        let marker = ssx3_game_path::pathsys::call_find_marker(c, PATHS, 1, id)?;
        let dir = at(fp, INIT_DIR);
        let pos = at(fp, INIT_POS);
        if place != 0 {
            // The marker's direction (`w` = 0) and position (`w` = 1.0) as vectors in the buffer.
            for k in 0..3 {
                let w = rd32(c, at(marker, M_DIR + 4 * k));
                wr32(c, at(dir, 4 * k), w);
                let w = rd32(c, at(marker, M_POS + 4 * k));
                wr32(c, at(pos, 4 * k), w);
            }
            wr32(c, at(dir, 12), 0);
            wr32(c, at(pos, 12), ONE_BITS);
            crate::rider_24::call_rider_get_start_pose_angle(c, this)?;
            let angle = VuF32(c.f[0]);
            // pos += dir * angle (VU0: vmul with the angle's x broadcast, then vadd).
            let step = vscale(rdq(c, dir), angle);
            let placed = vadd(rdq(c, pos), step);
            wrq(c, pos, placed);
            c.f[12] = 0;
            gcall(c, RIDER_PLACE, [this, pos, dir, 5])?;
        }

        // Reset both cursors, take the path objects from the marker.
        let ai_state = read_rider(c, this, |r| r.ai_path_hint);
        with_path_info(c, ai_state, |p| p.node_id = -1);
        let track_state = read_rider(c, this, |r| r.track_path_hint);
        with_path_info(c, track_state, |p| p.node_id = -1);
        let track_path = rd32(c, at(marker, M_TRACK_PATH));
        let track_state = read_rider(c, this, |r| r.track_path_hint);
        with_rider(c, this, |r| r.track_path = track_path);
        let ai_path = rd32(c, at(marker, M_AI_PATH));
        with_rider(c, this, |r| r.ai_path = ai_path);
        // The query's input vector (0, 0, 0, 1.0), then the track path's pace distance:
        // length minus the distance travelled (not subtracted when it passes the length).
        for k in 0..3 {
            wr32(c, at(dir, 4 * k), 0);
        }
        wr32(c, at(dir, 12), ONE_BITS);
        let here = at(this, R_POS);
        c.g[T0][0] = sx(track_state);
        c.g[T1][0] = 1;
        gcall(
            c,
            CLOSEST_POINT_FROM,
            [track_path, here, dir, at(fp, INIT_OUT)],
        )?;
        let travelled = f0(c);
        let track_path = read_rider(c, this, |r| r.track_path);
        let length = FpuF32::from_f32(read_track_path(c, track_path, |p| p.base_distance_left));
        let subtracted = if length.lt(travelled) {
            FpuF32::ZERO
        } else {
            travelled
        };
        let pace = length - subtracted;

        let (ai_state, ai_path) = read_rider(c, this, |r| (r.ai_path_hint, r.ai_path));
        with_rider(c, this, |r| {
            r.dist_to_finish = pace.to_f32();
            r.min_distance_left = pace.to_f32();
        });
        c.g[T0][0] = sx(ai_state);
        c.g[T1][0] = 1;
        gcall(
            c,
            CLOSEST_POINT_FROM,
            [ai_path, here, at(this, R_AIM_POINT), at(this, R_AIM_AUX)],
        )?;
        // The aim point 796.0 further along the AI path (`f12` = parameter + 796.0).
        let param = f0(c);
        let ai_path = read_rider(c, this, |r| r.ai_path);
        c.f[12] = (param + LOOK_AHEAD).0;
        with_rider(c, this, |r| {
            r.path_param = param.to_f32();
            r.prev_path_param = param.to_f32();
        });
        gcall(c, POINT_AT_DISTANCE_F12, [pos, ai_path, 0])?;
        let aim = floats(rdq(c, pos));
        with_rider(c, this, |r| r.intersect_pos = aim);
        Ok(())
    })
}

// --- Rider_SnapToNearestAIPath. -----------------------------------------------------------------

/// The lent buffer: the candidate paths at `+0` (six words), the closest point at `+0x20`, the
/// aim point at `+0x30`, the look-ahead point at `+0x40`, the closest distance at `+0x50`, the
/// path parameters at `+0x54` / `+0x58` (one quadword, as in the old frame's `+0x60`).
const SNAP_BYTES: u32 = 0x60;
const SNAP_CLOSEST: u32 = 0x20;
const SNAP_AIM: u32 = 0x30;
const SNAP_AHEAD: u32 = 0x40;
const SNAP_DISTANCE: u32 = 0x50;
const SNAP_PARAM: u32 = 0x54;
const SNAP_PARAM_2: u32 = 0x58;
/// At most this many candidate paths are asked for.
const SNAP_MAX_PATHS: u32 = 6;

/// `void Rider_SnapToNearestAIPath(Rider *self)` (0x112d58): look up the AI paths near the rider
/// (up to six around `self + 0x110`) and score each by the squared distance from the rider to the
/// nearest point on the path plus the squared distance to the point 796 units along it (lower is
/// better; the best score starts at the `.lit4` value). A path the rider's controller refuses
/// (virtual slot 8 answers 0) is skipped when it is nearly finished (`length - 200 < distance`).
/// The best path replaces the rider's current one (`+0xab8`; unchanged when it is the current one
/// already) and the aim data is refreshed (`+0xabc`'s cursor, `+0x490`, `+0x4a0`, `+0x4c0`,
/// `+0x4c4`), but only when the rider had an AI path to begin with.
pub fn rider_snap_to_nearest_ai_path(c: &mut Cpu, this: u32) -> R<()> {
    lend(c, SNAP_BYTES, |c, fp| {
        let here = at(this, R_POS);
        let mut best_path = 0u32;

        ssx3_game_bx::bxstringctor_4::call_path_data_find_near_ai_paths_thunk(
            c,
            PATHS,
            here,
            fp,
            SNAP_MAX_PATHS,
        )?;
        let found = c.g[V0][0];
        let mut best = lit(c, LIT_SCORE_START);
        if (found as i64) > 0 {
            let mut k = 0u32;
            let mut left = found as u32;
            loop {
                let path = rd32(c, at(fp, 4 * k));
                c.g[T0][0] = 1;
                gcall(
                    c,
                    CLOSEST_POINT,
                    [path, here, at(fp, SNAP_CLOSEST), at(fp, SNAP_DISTANCE)],
                )?;
                let closest_dist = f0(c);
                let path = rd32(c, at(fp, 4 * k));
                ssx3_game_path::path_data::call_path_get_length(c, path)?;
                let length = f0(c);
                gvcall(c, at(this, R_CONTROLLER), 0, SLOT_CONTROLLER_QUERY, &[])?;
                let candidate = if c.g[V0][0] != 0 || !(length - TWO_HUNDRED).lt(closest_dist) {
                    Some(closest_dist + LOOK_AHEAD)
                } else {
                    // Refused and nearly finished: skipped.
                    None
                };
                left = left.wrapping_sub(1);
                if let Some(ahead_at) = candidate {
                    let path = rd32(c, at(fp, 4 * k));
                    wrf(c, at(fp, SNAP_PARAM), ahead_at);
                    gcall(
                        c,
                        POINT_AT_DISTANCE,
                        [at(fp, SNAP_AHEAD), path, at(fp, SNAP_PARAM)],
                    )?;
                    // The rider's position (typed; the old body loaded `self + 0x110` twice).
                    let pos = lanes(read_rider(c, this, |r| r.position));
                    let ahead = rdq(c, at(fp, SNAP_AHEAD));
                    let to_ahead = vsub(pos, ahead);
                    let closest = rdq(c, at(fp, SNAP_CLOSEST));
                    let to_closest = vsub(pos, closest);
                    let score =
                        as_fpu(vdot(to_closest, to_closest)) + as_fpu(vdot(to_ahead, to_ahead));
                    if score.lt(best) {
                        best_path = rd32(c, at(fp, 4 * k));
                        best = score;
                        if best_path == read_rider(c, this, |r| r.ai_path) {
                            best_path = 0;
                        }
                    }
                }
                k += 1;
                if left == 0 {
                    break;
                }
            }
        }

        // Only a rider that has an AI path is refreshed.
        if read_rider(c, this, |r| r.ai_path) == 0 {
            return Ok(());
        }
        if best_path != 0 {
            with_rider(c, this, |r| r.ai_path = best_path);
        }
        let state = read_rider(c, this, |r| r.ai_path_hint);
        with_path_info(c, state, |p| p.node_id = -1);
        let (path, state) = read_rider(c, this, |r| (r.ai_path, r.ai_path_hint));
        c.g[T0][0] = sx(state);
        c.g[T1][0] = 1;
        gcall(
            c,
            CLOSEST_POINT_FROM,
            [path, here, at(this, R_AIM_POINT), at(this, R_AIM_AUX)],
        )?;
        let param = f0(c);
        let aim = at(fp, SNAP_AIM);
        let path = read_rider(c, this, |r| r.ai_path);
        with_rider(c, this, |r| r.path_param = param.to_f32());
        ssx3_game_bx::bxstringctor_2::call_path_find_marker_boundary(
            c,
            aim,
            path,
            at(this, R_PARAM_B),
        )?;
        let param = FpuF32::from_f32(read_rider(c, this, |r| r.path_param));
        let point = floats(rdq(c, aim));
        let path = read_rider(c, this, |r| r.ai_path);
        with_rider(c, this, |r| r.path_pos = point);
        wrf(c, at(fp, SNAP_PARAM_2), param + LOOK_AHEAD);
        ssx3_game_bx::bxstringctor_2::call_path_find_marker_boundary(
            c,
            aim,
            path,
            at(fp, SNAP_PARAM_2),
        )?;
        let point = floats(rdq(c, aim));
        let param = FpuF32::from_f32(read_rider(c, this, |r| r.path_param));
        with_rider(c, this, |r| {
            r.intersect_pos = point;
            r.prev_path_param = param.to_f32();
        });
        Ok(())
    })
}

// --- RiderBase_LoadState. ------------------------------------------------------------------------

/// The lent buffer: the path ids at `+0`, the two resource ids at `+8` / `+0xc`.
const LOAD_BYTES: u32 = 0x10;
const LS_STRINGS: u32 = 0;
const LS_ID_A: u32 = 0x8;
const LS_ID_B: u32 = 0xc;
/// The rider part's fields: the model (`+0x780`), the animation (`+0x784`), the air predictor
/// (`+0x788`), the focus box (`+0x78c`), the metrics (`+0x790`), the two resource slots (`+0x864`,
/// `+0x868`), the block the stream fills first (`0x6c0` bytes).
const P_BLOCK_SIZE: u32 = 0x6c0;
/// The base block's tail words (`+0xde0`, `+0xde4`) and the cheat code object (`+0xd20`).
const R_TAIL_A: u32 = 0xde0;
const R_TAIL_B: u32 = 0xde4;
const R_CHEAT_CODE: u32 = 0xd20;
/// The size of the two path cursor records read from the stream and of the resource records.
const STATE_RECORD_SIZE: u32 = 0x20;
const RESOURCE_RECORD_SIZE: u32 = 0x10;

/// `stream->read(dst, len)`: the stream's virtual `read` (slot 2 of the vtable at `stream + 0`).
fn stream_read(c: &mut Cpu, stream: u32, dst: u32, len: u32) -> R<()> {
    // The stream fills the bytes in bulk (the rider's first 0x6c0 bytes on a replay load).
    c.lend_span(dst, len, |c| {
        gvcall(c, stream, 0, SLOT_STREAM_READ, &[dst, len])
    })?;
    Ok(())
}

/// One intersect hint of the stream: read the patch id (`-1` = none) and the hint (into the
/// hint at `part + slot`), then, unless it is none, point the hint at the looked-up patch.
fn read_resource(
    c: &mut Cpu,
    this: u32,
    stream: u32,
    fp: u32,
    id_at: u32,
    slot: fn(&Rider) -> u32,
) -> R<()> {
    wr32(c, at(fp, id_at), u32::MAX);
    stream_read(c, stream, at(fp, id_at), 4)?;
    let part = vbase(c, at(this, R_PART));
    let record = read_rider(c, part, slot);
    stream_read(c, stream, record, RESOURCE_RECORD_SIZE)?;
    let id = rd32(c, at(fp, id_at));
    if id != u32::MAX {
        let resource = find_patch(c, id);
        let part = vbase(c, at(this, R_PART));
        let record = read_rider(c, part, slot);
        with_hint(c, record, |h| h.patch = resource);
    }
    Ok(())
}

/// `void RiderBase_LoadState(RiderBase *self, Stream *s)` (0x111d98, `cRiderHandler::
/// readFromReplayFrame`): restore the rider from a save state: the 0x6c0-byte block of the part
/// (`+0x18`), the part's animation, model, air predictor and metrics, two resource ids (looked
/// up in the resource table and stored in the records at `+0x864` / `+0x868` of the part), the
/// tail words, the ground state, the sub-state objects, the FX objects, the cheat code, the two
/// path cursor records, two path ids (resolved to the track and AI paths), the focus box
/// (copied from the part's position), and finally the animation pose, the model's bone matrices
/// and the sphere tree.
pub fn rider_base_load_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    lend(c, LOAD_BYTES, |c, fp| {
        let part = vbase(c, at(this, R_PART));
        stream_read(c, stream, part, P_BLOCK_SIZE)?;
        let objects: [(fn(&Rider) -> u32, u32); 4] = [
            (|r| r.rider_anim, ANIM_LOAD_STATE),
            (|r| r.anim_model, MODEL_LOAD_STATE),
            (|r| r.air_predictor, AIR_PREDICTOR_LOAD_STATE),
            (|r| r.metrix, METRIX_LOAD_STATE),
        ];
        for (field, target) in objects {
            let part = vbase(c, at(this, R_PART));
            let object = read_rider(c, part, field);
            gcall(c, target, [object, stream])?;
        }
        read_resource(c, this, stream, fp, LS_ID_A, |r| r.line_hint)?;
        read_resource(c, this, stream, fp, LS_ID_B, |r| r.wall_hint)?;

        // Two words straight into the base block's tail.
        stream_read(c, stream, at(this, R_TAIL_A), 4)?;
        stream_read(c, stream, at(this, R_TAIL_B), 4)?;

        // The sub-state objects and the FX objects.
        c.lend_at(&[this], |c| {
            crate::handplantcontrol_6::call_rider_ground_state_load_state(c, this, stream)
        })?;
        for (off, target) in LOAD_STATE_SUBS_A {
            let sub = at(this, off);
            c.lend_at(&[sub], |c| gcall(c, target, [sub, stream]))?;
        }
        for (off, target) in LOAD_STATE_SUBS_B {
            let sub = at(this, off);
            c.lend_at(&[sub], |c| gcall(c, target, [sub]))?;
        }
        let cheat = at(this, R_CHEAT_CODE);
        c.lend_at(&[cheat], |c| {
            ssx3_game_visualfx::worldlightman_2::call_rider_base_load_cheat_code(c, cheat, stream)
        })?;

        // The two path cursor records, then the two path ids and their path objects.
        let part = vbase(c, at(this, R_PART));
        let record = read_rider(c, part, |r| r.ai_path_hint);
        stream_read(c, stream, record, STATE_RECORD_SIZE)?;
        let part = vbase(c, at(this, R_PART));
        let record = read_rider(c, part, |r| r.track_path_hint);
        stream_read(c, stream, record, STATE_RECORD_SIZE)?;
        stream_read(c, stream, at(fp, LS_STRINGS), 8)?;
        let id = rd32(c, at(fp, LS_STRINGS));
        let path = ssx3_game_bx::bxstringctor_3::call_path_data_get_track_path(c, PATHS, id)?;
        let part = vbase(c, at(this, R_PART));
        with_rider(c, part, |r| r.track_path = path);
        let id = rd32(c, at(fp, LS_STRINGS + 4));
        let path = ssx3_game_bx::bxstringctor_3::call_path_data_get_ai_path(c, PATHS, id)?;
        let part = vbase(c, at(this, R_PART));
        with_rider(c, part, |r| r.ai_path = path);

        // The focus box follows the part's position.
        let mut part = vbase(c, at(this, R_PART));
        let (focus, position) = read_rider(c, part, |r| (r.focus_box, r.position));
        if focus != 0 {
            wrq(c, focus, lanes(position));
            part = vbase(c, at(this, R_PART));
        }
        let anim = read_rider(c, part, |r| r.rider_anim);
        ssx3_game_animation::anim_pose::call_anim_controller_evaluate_pose(c, anim, 0)?;
        let part = vbase(c, at(this, R_PART));
        let model = read_rider(c, part, |r| r.anim_model);
        gcall(c, BUILD_BONE_MATRICES, [model])?;
        let part = vbase(c, at(this, R_PART));
        gcall(c, UPDATE_SPHERE_TREE, [part])?;
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------------

/// Return to the caller's `ra` (saved before the typed body ran) unless a callee unwound.
fn finish(c: &mut Cpu, ra: u64, ok: bool) {
    if ok {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_get_start_dist_to_finish(c: &mut Cpu) {
    let v = rider_get_start_dist_to_finish(c, arg(c, 0));
    c.f[0] = v.0;
    c.pc = c.g[RA][0] as u32;
}

fn a_rider_reset_mission_metrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    // `v0` stays exactly as the callee left it (all 64 bits), as in the old tail call.
    let r = rider_reset_mission_metrix(c, arg(c, 0));
    finish(c, ra, r.is_ok());
}

fn a_rider_base_update_fx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_update_fx(c, arg(c, 0));
    finish(c, ra, r.is_ok());
}

fn a_rider_base_render_fx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_render_fx(c, arg(c, 0));
    finish(c, ra, r.is_ok());
}

fn a_ai_reset_rider_relations(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ai_reset_rider_relations(c, arg(c, 0));
    finish(c, ra, r.is_ok());
}

fn a_rider_init_track_paths(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_init_track_paths(c, arg(c, 0), arg64(c, 1));
    finish(c, ra, r.is_ok());
}

fn a_rider_snap_to_nearest_ai_path(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_snap_to_nearest_ai_path(c, arg(c, 0));
    finish(c, ra, r.is_ok());
}

fn a_rider_base_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_load_state(c, arg(c, 0), arg(c, 1));
    finish(c, ra, r.is_ok());
}

/// The replacements of this unit: (address, adapter, name).
/// AI_ResetRiderRelations called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_reset_rider_relations(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010f3b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_reset_rider_relations)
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
        let r = ai_reset_rider_relations(c, x0);
        finish(c, ra, r.is_ok());
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_UpdateFX called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_update_fx(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111948;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_update_fx)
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
        let r = rider_base_update_fx(c, x0);
        finish(c, ra, r.is_ok());
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_RenderFX called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_render_fx(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001119f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_render_fx)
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
        let r = rider_base_render_fx(c, x0);
        finish(c, ra, r.is_ok());
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_LoadState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_load_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111d98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_load_state)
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
        let r = rider_base_load_state(c, x0, x1);
        finish(c, ra, r.is_ok());
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_ResetMissionMetrix called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_reset_mission_metrix(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010f2b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_reset_mission_metrix)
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
        // `v0` stays exactly as the callee left it (all 64 bits), as in the old tail call.
        let r = rider_reset_mission_metrix(c, x0);
        finish(c, ra, r.is_ok());
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_GetStartDistToFinish called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_start_dist_to_finish(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113130;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_start_dist_to_finish)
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
        let v = rider_get_start_dist_to_finish(c, x0);
        c.f[0] = v.0;
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_InitTrackPaths called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_init_track_paths(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00112180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_init_track_paths)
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
        let ra = c.g[RA][0];
        let r = rider_init_track_paths(c, x0, ssx3_ee_rt::cpu::sx(x1));
        finish(c, ra, r.is_ok());
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SnapToNearestAIPath called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_snap_to_nearest_ai_path(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00112d58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_snap_to_nearest_ai_path)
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
        let r = rider_snap_to_nearest_ai_path(c, x0);
        finish(c, ra, r.is_ok());
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_2180,
        a_rider_init_track_paths,
        "Rider_InitTrackPaths",
    ),
    (
        0x0010_f3b8,
        a_ai_reset_rider_relations,
        "AI_ResetRiderRelations",
    ),
    (
        0x0011_2d58,
        a_rider_snap_to_nearest_ai_path,
        "Rider_SnapToNearestAIPath",
    ),
    (
        0x0010_f2b8,
        a_rider_reset_mission_metrix,
        "Rider_ResetMissionMetrix",
    ),
    (0x0011_1948, a_rider_base_update_fx, "RiderBase_UpdateFX"),
    (0x0011_19f8, a_rider_base_render_fx, "RiderBase_RenderFX"),
    (0x0011_1d98, a_rider_base_load_state, "RiderBase_LoadState"),
    (
        0x0011_3130,
        a_rider_get_start_dist_to_finish,
        "Rider_GetStartDistToFinish",
    ),
];

#[cfg(test)]
mod tests {
    /// `TrackPath::base_distance_left`.
    const PATH_LENGTH_FIELD: u32 = 0x38;
    // The rider's fields the fixtures place by offset.
    const R_DIST_TO_FINISH: u32 = 0x4d8;
    const R_AI_PATH: u32 = 0xab8;
    const R_AI_STATE: u32 = 0xabc;
    const R_TRACK_STATE: u32 = 0xac0;
    const P_MODEL: u32 = 0x780;
    const P_ANIM: u32 = 0x784;
    const P_AIR_PREDICTOR: u32 = 0x788;
    const P_FOCUS_BOX: u32 = 0x78c;
    const P_METRIX: u32 = 0x790;
    const P_RESOURCE_A: u32 = 0x864;
    const P_RESOURCE_B: u32 = 0x868;
    // The AI manager's guest layout the fixture writes (the code reads `race::Ai`).
    const AI_RIDER_COUNT: u32 = 0x78;
    const AI_RIDERS: u32 = 0x28;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fill};
    use ssx3_game_base::world::World;

    const GP_RESOURCE_TABLE: u32 = 0x16c8;

    /// The gate word of this unit's fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6270;
    const MAGIC: u32 = 0x5e07_0027;

    /// Fixture data (`DATA + 0x10000..0x40000`).
    const F: u32 = DATA + 0x1_0000;
    /// The answers the fakes give: 64 `u64` words (`v0`), 64 float words (`f0`), 64 quads, the
    /// near-path counts and the near-path pointers; the call counter; the result word of the
    /// wrappers.
    const ANS_V: u32 = DATA + 0x3_0000;
    const ANS_F: u32 = DATA + 0x3_0200;
    const ANS_Q: u32 = DATA + 0x3_0400;
    const ANS_COUNT: u32 = DATA + 0x3_0800;
    const ANS_PATHS: u32 = DATA + 0x3_0840;
    const CNT: u32 = DATA + 0x3_0880;
    const RET: u32 = DATA + 0x3_08a0;
    /// What the fakes record their calls to.
    const REC_NEXT: u32 = DATA + 0x3_7ff0;
    const REC: u32 = DATA + 0x3_8000;

    // The objects.
    const THIS: u32 = F;
    const RIDER: u32 = F + 0x2000;
    const VT: u32 = F + 0x3000;
    const MARKER: u32 = F + 0x3100;
    const PATH_A: u32 = F + 0x3200;
    const PATH_B: u32 = F + 0x3300;
    const STATE_A: u32 = F + 0x3400;
    const STATE_B: u32 = F + 0x3500;
    const AI: u32 = F + 0x3600;
    const RIDERS: u32 = F + 0x4000;
    const PART: u32 = F + 0xc000;
    const STREAM: u32 = F + 0x3700;
    const STREAM_VT: u32 = F + 0x3780;
    const RECORDS: u32 = F + 0x3900;
    const FOCUS: u32 = F + 0x3a00;
    const TABLE: u32 = F + 0x3b00;
    const GLOBAL: u32 = F + 0x3b80;
    const ENTRIES: u32 = F + 0x3c00;
    const ENTRY: u32 = F + 0x3d00;
    const SLOTS: u32 = F + 0x3e00;

    /// The controller's query virtual and the stream's `read` (any functions with override slots).
    const VFN: u32 = 0x0010_e7d0;
    const STREAM_FN: u32 = 0x0010_e830;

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

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ---------------------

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

    /// Record `tag`, the first `n` of `a0`..`a3`, `t0` / `t1` (`t` of them), `f12` / `f13` and
    /// the quadword each register in `deref` points at (only the registers the callee really
    /// reads: the others are stale).
    fn snap(c: &mut Cpu, tag: u32, n: usize, t: usize, deref: &[usize]) {
        // A pointer into the stack window as one token: the two sides lay their stack buffers
        // out differently.
        let tok = |p: u32| {
            if (STACK - 0x4000..STACK).contains(&p) {
                0x5ac
            } else {
                p
            }
        };
        let mut w = vec![tag];
        for r in [A0, A1, A2, A3].into_iter().take(n) {
            w.push(tok(c.g[r][0] as u32));
        }
        for r in [T0, T1].into_iter().take(t) {
            w.push(tok(c.g[r][0] as u32));
        }
        w.push(c.f[12]);
        w.push(c.f[13]);
        for &r in deref {
            let q = c.bus.read128(c.g[r][0] as u32);
            for k in 0..4 {
                w.push((q >> (32 * k)) as u32);
            }
        }
        rec_words(c, &w);
    }

    /// The next call number (the answers follow it).
    fn nth(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n + 1);
        n % 64
    }

    fn ans_v(c: &mut Cpu, n: u32) -> u64 {
        c.bus.read64(ANS_V + 8 * n)
    }

    fn ans_f(c: &mut Cpu, n: u32) -> u32 {
        c.bus.read32(ANS_F + 4 * n)
    }

    fn ans_q(c: &mut Cpu, n: u32) -> u128 {
        c.bus.read128(ANS_Q + 16 * n)
    }

    /// Return `v0` to the caller of the fake.
    fn done(c: &mut Cpu, v0: u64) {
        c.g[V0][0] = v0;
        c.pc = c.g[RA][0] as u32;
    }

    fn leaf(c: &mut Cpu, tag: u32, n: usize) {
        snap(c, tag, n, 0, &[]);
        let k = nth(c);
        let v = ans_v(c, k);
        done(c, v);
    }

    fn leaf_f(c: &mut Cpu, tag: u32, n: usize) {
        snap(c, tag, n, 0, &[]);
        let k = nth(c);
        c.f[0] = ans_f(c, k);
        let v = ans_v(c, k);
        done(c, v);
    }

    fn fake_find_marker(c: &mut Cpu) {
        snap(c, 0x26b5e0, 3, 0, &[]);
        done(c, MARKER as u64);
    }

    fn fake_place(c: &mut Cpu) {
        snap(c, 0x11d660, 4, 0, &[A1, A2]);
        let k = nth(c);
        let v = ans_v(c, k);
        done(c, v);
    }

    /// `Path_GetClosestPointFrom(path, &pos, &out_a, &out_b, t0, t1)`: fills the quad and the
    /// word, answers a float.
    fn fake_closest_from(c: &mut Cpu) {
        snap(c, 0x26a638, 4, 2, &[A1]);
        let k = nth(c);
        let q = ans_q(c, k);
        let out = c.g[A2][0] as u32;
        c.bus.write128(out, q);
        let w = ans_f(c, (k + 7) % 64);
        let out_b = c.g[A3][0] as u32;
        c.bus.write32(out_b, w);
        c.f[0] = ans_f(c, k);
        let v = ans_v(c, k);
        done(c, v);
    }

    /// `Path_GetPointAtDistance(out, path, 0)` with `f12`: fills the quad.
    fn fake_point_f12(c: &mut Cpu) {
        snap(c, 0x26ab20, 3, 0, &[]);
        let k = nth(c);
        let q = ans_q(c, k);
        let out = c.g[A0][0] as u32;
        c.bus.write128(out, q);
        let v = ans_v(c, k);
        done(c, v);
    }

    /// `Path_FindMarkerBoundary(out, path, &distance)`: records the distance, fills the quad.
    fn fake_point(c: &mut Cpu) {
        snap(c, 0x269f18, 3, 0, &[A2]);
        let k = nth(c);
        let q = ans_q(c, k);
        let out = c.g[A0][0] as u32;
        c.bus.write128(out, q);
        let v = ans_v(c, k);
        done(c, v);
    }

    /// `PathData_FindNearAIPaths(paths, &pos, out, 6)`: the count from the answer table, the
    /// paths from the path table.
    fn fake_find_near(c: &mut Cpu) {
        snap(c, 0x26af98, 4, 0, &[A1]);
        let n = c.bus.read64(ANS_COUNT);
        let out = c.g[A2][0] as u32;
        for k in 0..(n as i64).clamp(0, 6) as u32 {
            let p = c.bus.read32(ANS_PATHS + 4 * k);
            c.bus.write32(out + 4 * k, p);
        }
        done(c, n);
    }

    /// `Path_GetClosestPoint(path, &pos, &out, &distance, t0)`: fills the quad and the distance,
    /// answers a float.
    fn fake_closest(c: &mut Cpu) {
        snap(c, 0x26a428, 4, 1, &[A1]);
        let k = nth(c);
        let q = ans_q(c, k);
        let out = c.g[A2][0] as u32;
        c.bus.write128(out, q);
        let w = ans_f(c, (k + 11) % 64);
        let dist = c.g[A3][0] as u32;
        c.bus.write32(dist, w);
        c.f[0] = ans_f(c, k);
        let v = ans_v(c, k);
        done(c, v);
    }

    /// The stream's `read(this, dst, len)`: records the call and writes `min(len, 8)` bytes of
    /// an answer into `dst`.
    fn fake_stream_read(c: &mut Cpu) {
        snap(c, 0x10e830, 3, 0, &[]);
        let k = nth(c);
        let v = ans_v(c, k);
        let dst = c.g[A1][0] as u32;
        let len = (c.g[A2][0] as u32).min(8);
        for i in 0..len {
            c.bus.write8(dst + i, (v >> (8 * i)) as u8);
        }
        done(c, 0);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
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
        fk_00392d18 s13 OVERRIDE_00392D18 f_00392d18__generated |c| leaf(c, 0x392d18, 1);
        fk_002dd0b8 s09 OVERRIDE_002DD0B8 f_002dd0b8__generated |c| leaf(c, 0x2dd0b8, 1);
        fk_002dabc8 s09 OVERRIDE_002DABC8 f_002dabc8__generated |c| leaf(c, 0x2dabc8, 1);
        fk_002e8938 s09 OVERRIDE_002E8938 f_002e8938__generated |c| leaf(c, 0x2e8938, 1);
        fk_002e66b8 s09 OVERRIDE_002E66B8 f_002e66b8__generated |c| leaf(c, 0x2e66b8, 1);
        fk_002eadd0 s09 OVERRIDE_002EADD0 f_002eadd0__generated |c| leaf(c, 0x2eadd0, 1);
        fk_002ef6d0 s09 OVERRIDE_002EF6D0 f_002ef6d0__generated |c| leaf(c, 0x2ef6d0, 1);
        fk_002d4c08 s09 OVERRIDE_002D4C08 f_002d4c08__generated |c| leaf(c, 0x2d4c08, 1);
        fk_002e39d8 s09 OVERRIDE_002E39D8 f_002e39d8__generated |c| leaf(c, 0x2e39d8, 1);
        fk_002df920 s09 OVERRIDE_002DF920 f_002df920__generated |c| leaf(c, 0x2df920, 1);
        fk_002f1150 s09 OVERRIDE_002F1150 f_002f1150__generated |c| leaf(c, 0x2f1150, 1);
        fk_002f6518 s09 OVERRIDE_002F6518 f_002f6518__generated |c| leaf(c, 0x2f6518, 1);
        fk_002ddab8 s09 OVERRIDE_002DDAB8 f_002ddab8__generated |c| leaf(c, 0x2ddab8, 1);
        fk_002db478 s09 OVERRIDE_002DB478 f_002db478__generated |c| leaf(c, 0x2db478, 1);
        fk_002ea480 s09 OVERRIDE_002EA480 f_002ea480__generated |c| leaf(c, 0x2ea480, 1);
        fk_002e7a10 s09 OVERRIDE_002E7A10 f_002e7a10__generated |c| leaf(c, 0x2e7a10, 1);
        fk_002eb198 s09 OVERRIDE_002EB198 f_002eb198__generated |c| leaf(c, 0x2eb198, 1);
        fk_002ef950 s09 OVERRIDE_002EF950 f_002ef950__generated |c| leaf(c, 0x2ef950, 1);
        fk_002d5048 s09 OVERRIDE_002D5048 f_002d5048__generated |c| leaf(c, 0x2d5048, 1);
        fk_002e3af8 s09 OVERRIDE_002E3AF8 f_002e3af8__generated |c| leaf(c, 0x2e3af8, 1);
        fk_002e24d0 s09 OVERRIDE_002E24D0 f_002e24d0__generated |c| leaf(c, 0x2e24d0, 1);
        fk_002f1510 s09 OVERRIDE_002F1510 f_002f1510__generated |c| leaf(c, 0x2f1510, 1);
        fk_002f6908 s09 OVERRIDE_002F6908 f_002f6908__generated |c| leaf(c, 0x2f6908, 1);
        fk_002dcf28 s09 OVERRIDE_002DCF28 f_002dcf28__generated |c| leaf(c, 0x2dcf28, 1);
        fk_002daa78 s09 OVERRIDE_002DAA78 f_002daa78__generated |c| leaf(c, 0x2daa78, 1);
        fk_002e8560 s09 OVERRIDE_002E8560 f_002e8560__generated |c| leaf(c, 0x2e8560, 1);
        fk_002e6640 s09 OVERRIDE_002E6640 f_002e6640__generated |c| leaf(c, 0x2e6640, 1);
        fk_002eadc0 s09 OVERRIDE_002EADC0 f_002eadc0__generated |c| leaf(c, 0x2eadc0, 1);
        fk_002ef6a0 s09 OVERRIDE_002EF6A0 f_002ef6a0__generated |c| leaf(c, 0x2ef6a0, 1);
        fk_002d4be0 s09 OVERRIDE_002D4BE0 f_002d4be0__generated |c| leaf(c, 0x2d4be0, 1);
        fk_002e3930 s09 OVERRIDE_002E3930 f_002e3930__generated |c| leaf(c, 0x2e3930, 1);
        fk_002f1148 s09 OVERRIDE_002F1148 f_002f1148__generated |c| leaf(c, 0x2f1148, 1);
        fk_003103f0 s10 OVERRIDE_003103F0 f_003103f0__generated |c| leaf(c, 0x3103f0, 1);
        fk_00106828 s00 OVERRIDE_00106828 f_00106828__generated |c| leaf(c, 0x106828, 1);
        fk_0011a0e0 s00 OVERRIDE_0011A0E0 f_0011a0e0__generated |c| leaf(c, 0x11a0e0, 1);
        fk_0011d640 s00 OVERRIDE_0011D640 f_0011d640__generated |c| leaf(c, 0x11d640, 1);
        fk_0010e7d0 s00 OVERRIDE_0010E7D0 f_0010e7d0__generated |c| leaf(c, 0x10e7d0, 1);
        fk_0013ace8 s01 OVERRIDE_0013ACE8 f_0013ace8__generated |c| leaf(c, 0x13ace8, 2);
        fk_00138b10 s01 OVERRIDE_00138B10 f_00138b10__generated |c| leaf(c, 0x138b10, 2);
        fk_0013c618 s01 OVERRIDE_0013C618 f_0013c618__generated |c| leaf(c, 0x13c618, 2);
        fk_001399a8 s01 OVERRIDE_001399A8 f_001399a8__generated |c| leaf(c, 0x1399a8, 2);
        fk_001315d0 s00 OVERRIDE_001315D0 f_001315d0__generated |c| leaf(c, 0x1315d0, 2);
        fk_0012fc28 s00 OVERRIDE_0012FC28 f_0012fc28__generated |c| leaf(c, 0x12fc28, 2);
        fk_00136230 s01 OVERRIDE_00136230 f_00136230__generated |c| leaf(c, 0x136230, 2);
        fk_0012c590 s00 OVERRIDE_0012C590 f_0012c590__generated |c| leaf(c, 0x12c590, 2);
        fk_00132878 s01 OVERRIDE_00132878 f_00132878__generated |c| leaf(c, 0x132878, 2);
        fk_0012e740 s00 OVERRIDE_0012E740 f_0012e740__generated |c| leaf(c, 0x12e740, 2);
        fk_0012f5e8 s00 OVERRIDE_0012F5E8 f_0012f5e8__generated |c| leaf(c, 0x12f5e8, 2);
        fk_0012c9f8 s00 OVERRIDE_0012C9F8 f_0012c9f8__generated |c| leaf(c, 0x12c9f8, 2);
        fk_001330f0 s01 OVERRIDE_001330F0 f_001330f0__generated |c| leaf(c, 0x1330f0, 2);
        fk_00136920 s01 OVERRIDE_00136920 f_00136920__generated |c| leaf(c, 0x136920, 2);
        fk_00104de0 s00 OVERRIDE_00104DE0 f_00104de0__generated |c| leaf(c, 0x104de0, 2);
        fk_00310ee0 s10 OVERRIDE_00310EE0 f_00310ee0__generated |c| leaf(c, 0x310ee0, 2);
        fk_00113ad8 s00 OVERRIDE_00113AD8 f_00113ad8__generated |c| leaf(c, 0x113ad8, 2);
        fk_001174e8 s00 OVERRIDE_001174E8 f_001174e8__generated |c| leaf(c, 0x1174e8, 2);
        fk_0013f880 s01 OVERRIDE_0013F880 f_0013f880__generated |c| leaf(c, 0x13f880, 2);
        fk_002f6a90 s09 OVERRIDE_002F6A90 f_002f6a90__generated |c| leaf(c, 0x2f6a90, 2);
        fk_00312598 s10 OVERRIDE_00312598 f_00312598__generated |c| leaf(c, 0x312598, 2);
        fk_0026af70 s07 OVERRIDE_0026AF70 f_0026af70__generated |c| leaf(c, 0x26af70, 2);
        fk_0026af88 s07 OVERRIDE_0026AF88 f_0026af88__generated |c| leaf(c, 0x26af88, 2);
        fk_00113128 s00 OVERRIDE_00113128 f_00113128__generated |c| leaf_f(c, 0x113128, 1);
        fk_00115b08 s00 OVERRIDE_00115B08 f_00115b08__generated |c| leaf_f(c, 0x115b08, 1);
        fk_0026ac48 s07 OVERRIDE_0026AC48 f_0026ac48__generated |c| leaf_f(c, 0x26ac48, 1);
        fk_0026b5e0 s07 OVERRIDE_0026B5E0 f_0026b5e0__generated |c| fake_find_marker(c);
        fk_0011d660 s00 OVERRIDE_0011D660 f_0011d660__generated |c| fake_place(c);
        fk_0026a638 s07 OVERRIDE_0026A638 f_0026a638__generated |c| fake_closest_from(c);
        fk_0026ab20 s07 OVERRIDE_0026AB20 f_0026ab20__generated |c| fake_point_f12(c);
        fk_0026af98 s07 OVERRIDE_0026AF98 f_0026af98__generated |c| fake_find_near(c);
        fk_0026a428 s07 OVERRIDE_0026A428 f_0026a428__generated |c| fake_closest(c);
        fk_00269f18 s07 OVERRIDE_00269F18 f_00269f18__generated |c| fake_point(c);
        fk_0010e830 s00 OVERRIDE_0010E830 f_0010e830__generated |c| fake_stream_read(c);
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), the answer tables, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0027_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                for k in 0..64 {
                    let v = r.next_u32() as u64;
                    c.bus.write64(ANS_V + 8 * k, v);
                    let w = r.next_u32();
                    c.bus.write32(ANS_F + 4 * k, w);
                    for l in 0..4 {
                        let w = r.next_u32();
                        c.bus.write32(ANS_Q + 16 * k + 4 * l, w);
                    }
                }
                fix(c, &mut r);
                // About half of the runs (a hash of the seed, so it does not follow the
                // fixtures' cases), after every raw write: when the handler names one of the
                // fixture's riders, its `_vb$6cRider` word is a live typed word with wrong bytes
                // behind it.
                if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1
                    && matches!(c.bus.read32(THIS + R_PART), RIDER | PART)
                {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, THIS + R_PART);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// 64-bit answers of the controller virtuals and `Rider_IsLoaded`: zero, one, a word with
    /// only the upper half set (a nonzero 64-bit register), all ones, and more.
    fn fill_answers_v(c: &mut Cpu, r: &mut Rng, pool: &[u64]) {
        for k in 0..64 {
            let v = pool[r.next_u32() as usize % pool.len()];
            c.bus.write64(ANS_V + 8 * k, v);
        }
    }

    /// Float answers from `pool` (and edge values).
    fn fill_answers_f(c: &mut Cpu, r: &mut Rng, pool: &[f32]) {
        for k in 0..64 {
            let w = rp(r, pool);
            put32(c, ANS_F + 4 * k, w);
        }
    }

    /// Quad answers: four floats from `pool` (w from the pool as well).
    fn fill_answers_q(c: &mut Cpu, r: &mut Rng, pool: &[f32]) {
        for k in 0..64 {
            for l in 0..4 {
                let w = rp(r, pool);
                put32(c, ANS_Q + 16 * k + 4 * l, w);
            }
        }
    }

    const FLOATS: [f32; 12] = [
        0.0, 1.0, -1.0, 50.0, 100.0, 199.0, 200.0, 500.0, 796.0, 1000.0, 1.0e4, -300.0,
    ];
    const SMALL: [f32; 8] = [0.0, 1.0, -1.0, 2.5, 10.0, -10.0, 100.0, 0.25];

    fn put_vtable_slot(c: &mut Cpu, vt: u32, slot: u32, delta: u32, f: u32) {
        c.bus.write16(vt + 8 * slot, delta as u16);
        put32(c, vt + 8 * slot + 4, f);
    }

    fn store_f0(c: &mut Cpu) {
        let v = c.f[0];
        c.bus.write32(RET, v);
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RET, v);
    }

    // --- Rider_GetStartDistToFinish. -------------------------------------------------------------

    fn new_dist(c: &mut Cpu) {
        a_rider_get_start_dist_to_finish(c);
        store_f0(c);
    }

    /// A leaf: the float at `+0x4d8` of random riders (any bits, NaN and infinity included; four
    /// alignments of the rider within its words).
    #[test]
    fn rider_get_start_dist_to_finish_boundary() {
        run(new_dist, 0x0011_3130, 60, &|c, r| {
            fill(c, r, THIS, 0x400);
            c.g[A0][0] = sx(THIS + 4 * (r.next_u32() % 4));
            let w = rp(r, &FLOATS);
            put32(c, THIS + 4 * (r.next_u32() % 4) + R_DIST_TO_FINISH, w);
        });
    }

    // --- Rider_ResetMissionMetrix. ---------------------------------------------------------------

    fn new_metrix(c: &mut Cpu) {
        a_rider_reset_mission_metrix(c);
        store_v0(c);
    }

    /// The metrics object pointer (any word) goes to `RiderMetrix_ShowHUDMsg1A` and its answer is
    /// the function's (zero, small, upper-half-only, all ones are all stored in `v0` as the
    /// callee left them).
    #[test]
    fn rider_reset_mission_metrix_boundary() {
        run(new_metrix, 0x0010_f2b8, 60, &|c, r| {
            fill(c, r, THIS, 0x400);
            fill_answers_v(c, r, &[0, 1, 0x40, 0x1_0000_0000, u64::MAX, 0x8000_0000]);
            c.g[A0][0] = sx(THIS);
        });
    }

    // --- RiderBase_UpdateFX / RiderBase_RenderFX. ------------------------------------------------

    fn fx_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, THIS, 0x400);
        fill(c, r, RIDER, 0x200);
        put32(c, THIS + R_PART, RIDER);
        put32(c, RIDER + R_CONTROLLER, VT);
        let delta = pick(r, &[0, 4, 8, 0xfff8]);
        put_vtable_slot(c, VT, SLOT_FX_SKIP, delta, VFN);
        let switch = pick(r, &[0, 1, 1, 0x1234_0000]);
        put32(c, GAME_GP + GP_FX_SWITCH, switch);
        // The skip answer: zero (run the FX), one, and nonzero words whose low half is zero.
        fill_answers_v(
            c,
            r,
            &[0, 0, 0, 1, 0x1_0000_0000, u64::MAX, 0x8000_0000_0000_0000],
        );
        c.g[A0][0] = sx(THIS);
    }

    /// The FX switch (`gp + 0x1444`) off, or on with the controller's skip virtual (the delta
    /// halfword 0, 4, 8 and -8) answering 0 (all twelve FX calls), 1 or a 64-bit word nonzero
    /// only above the low half (skipped): both branches. The FX objects' calls take `self +
    /// offset` only.
    #[test]
    fn rider_base_update_fx_boundary() {
        run(a_rider_base_update_fx, 0x0011_1948, 200, &fx_fixture);
    }

    /// As the update pass, over the eleven render calls.
    #[test]
    fn rider_base_render_fx_boundary() {
        run(a_rider_base_render_fx, 0x0011_19f8, 200, &fx_fixture);
    }

    // --- AI_ResetRiderRelations. -----------------------------------------------------------------

    /// The rider count -3..8 (negative and zero: nothing; 1..6 with the other entries beyond the
    /// count; counts past the AI's six riders halt in the typed body and are not fed), every rider with its controller
    /// virtual (the is-human answer: 0, 1, upper-half-only, all ones), `Rider_IsLoaded` answering
    /// zero or nonzero (also upper-half-only), the distance to the finish any float and the
    /// default distance any word.
    #[test]
    fn ai_reset_rider_relations_boundary() {
        run(a_ai_reset_rider_relations, 0x0010_f3b8, 200, &|c, r| {
            fill(c, r, AI, 0x40);
            let count = pick(r, &[0, 1, 2, 3, 4, 5, 6, 6, 0xffff_fffd, 0xffff_ffff]);
            put32(c, AI + AI_RIDER_COUNT, count);
            put32(c, GAME_GP - LIT_RELATION_DISTANCE, 0x501502f9);
            for i in 0..8 {
                let rider = RIDERS + 0x1000 * i;
                fill(c, r, rider, 0x200);
                put32(c, AI + AI_RIDERS + 4 * i, rider);
                put32(c, rider + R_CONTROLLER, VT);
            }
            let delta = pick(r, &[0, 4, 8, 0xfff8]);
            put_vtable_slot(c, VT, SLOT_CONTROLLER_QUERY, delta, VFN);
            fill_answers_v(c, r, &[0, 1, 2, 0x1_0000_0000, u64::MAX, 0x8000_0000, 0x40]);
            fill_answers_f(c, r, &FLOATS);
            c.g[A0][0] = sx(AI);
        });
    }

    // --- Rider_InitTrackPaths. -------------------------------------------------------------------

    fn rider_with_paths(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, THIS, 0x400);
        fill(c, r, MARKER, 0x10);
        fill(c, r, PATH_A, 0x20);
        fill(c, r, PATH_B, 0x20);
        fill(c, r, STATE_A, 0x10);
        fill(c, r, STATE_B, 0x10);
        put32(c, THIS + R_AI_STATE, STATE_A);
        put32(c, THIS + R_TRACK_STATE, STATE_B);
        put32(c, MARKER + M_TRACK_PATH, PATH_A);
        put32(c, MARKER + M_AI_PATH, PATH_B);
        for k in 0..3 {
            let w = rp(r, &SMALL);
            put32(c, MARKER + M_DIR + 4 * k, w);
            let w = rp(r, &SMALL);
            put32(c, MARKER + M_POS + 4 * k, w);
        }
        let len = rp(r, &FLOATS);
        put32(c, PATH_A + PATH_LENGTH_FIELD, len);
    }

    /// `place` zero (no placement), nonzero (1, 2, 0x1_0000_0000: only the upper half set,
    /// all ones), the marker's direction and position any small floats (and edge values) scaled
    /// by the angle the pose fake answers, the first path query's distance below and above the
    /// path length (the pace distance is the length either way minus a clamped distance), the
    /// stale `f12` any bits (kept for the first path query when nothing is placed, 0 after
    /// `Rider_Place`).
    #[test]
    fn rider_init_track_paths_boundary() {
        run(a_rider_init_track_paths, 0x0011_2180, 260, &|c, r| {
            rider_with_paths(c, r);
            fill_answers_f(c, r, &FLOATS);
            fill_answers_q(c, r, &SMALL);
            fill_answers_v(c, r, &[0, 1, 0x80_0000]);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = [0u64, 1, 2, 0x1_0000_0000, u64::MAX, 0, 1, 0xffff_ffff]
                [(r.next_u32() % 8) as usize];
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- Rider_SnapToNearestAIPath. --------------------------------------------------------------

    /// The near-path count -1, 0, 1..6 (and 7: the fake gives six), the paths from a pool of five
    /// (including the rider's current path, so the best one can equal it, and the rider having
    /// no AI path at all: nothing but the search happens), the controller's refusal answer 0 /
    /// nonzero (also upper-half-only), the path lengths and the closest distances around the
    /// 200 margin, the best score's start low or high (a candidate beats it or not), the
    /// candidate's squared distances from any small floats and the quads the fakes fill.
    #[test]
    fn rider_snap_to_nearest_ai_path_boundary() {
        run(
            a_rider_snap_to_nearest_ai_path,
            0x0011_2d58,
            400,
            &|c, r| {
                rider_with_paths(c, r);
                put32(c, THIS + R_CONTROLLER, VT);
                let delta = pick(r, &[0, 4, 8, 0xfff8]);
                put_vtable_slot(c, VT, SLOT_CONTROLLER_QUERY, delta, VFN);
                let pool = [PATH_A, PATH_B, STATE_A, STATE_B, MARKER];
                for k in 0..8 {
                    put32(c, ANS_PATHS + 4 * k, pick(r, &pool));
                }
                let current = pick(r, &[PATH_A, PATH_B, STATE_A, 0, MARKER]);
                put32(c, THIS + R_AI_PATH, current);
                let count = pick(r, &[0, 1, 2, 3, 4, 5, 6, 6, 0xffff_ffff, 7]) as u64;
                c.bus.write64(
                    ANS_COUNT,
                    if count == 0xffff_ffff {
                        u64::MAX
                    } else {
                        count
                    },
                );
                let start = [1.0e3f32, 1.0e5, 50.0, 1.0e9, 1.0e-3][(r.next_u32() % 5) as usize];
                put32(c, GAME_GP - LIT_SCORE_START, start.to_bits());
                fill_answers_v(c, r, &[0, 1, 0x1_0000_0000, u64::MAX, 0, 1]);
                fill_answers_f(c, r, &FLOATS);
                fill_answers_q(c, r, &SMALL);
                c.g[A0][0] = sx(THIS);
            },
        );
    }

    // --- RiderBase_LoadState. --------------------------------------------------------------------

    /// Stream ids from the answer table: none (`-1`), and ids whose index / slot name present or
    /// missing resources (an empty entry, a zero slot word, a slot word whose pointer part is
    /// zero), the focus box present or absent, the string ids any words. The stream's `read`
    /// writes the answer into each destination, so the two resource records, the tail words, the
    /// cursor records and the ids all take values.
    #[test]
    fn rider_base_load_state_boundary() {
        run(a_rider_base_load_state, 0x0011_1d98, 220, &|c, r| {
            fill(c, r, THIS, 0x400);
            fill(c, r, PART, 0x400);
            put32(c, THIS + R_PART, PART);
            for (k, off) in [P_MODEL, P_ANIM, P_AIR_PREDICTOR, P_METRIX]
                .into_iter()
                .enumerate()
            {
                put32(c, PART + off, F + 0x5000 + 0x100 * k as u32);
            }
            let focus = pick(r, &[0, FOCUS]);
            put32(c, PART + P_FOCUS_BOX, focus);
            put32(c, PART + P_RESOURCE_A, RECORDS);
            put32(c, PART + P_RESOURCE_B, RECORDS + 0x20);
            put32(c, PART + R_AI_STATE, RECORDS + 0x40);
            put32(c, PART + R_TRACK_STATE, RECORDS + 0x80);
            // The resource table: `gp[0x16c8]` -> global -> table -> entries (index 0, 2:
            // entries; 1: empty; 3: entry with the slots).
            put32(c, GAME_GP + GP_RESOURCE_TABLE, GLOBAL);
            put32(c, GLOBAL, TABLE);
            hold_live::<World>(c, GLOBAL);
            put32(c, TABLE + 8, ENTRIES);
            for (i, e) in [ENTRY, 0, ENTRY, ENTRY].into_iter().enumerate() {
                put32(c, ENTRIES + 4 * i as u32, e);
            }
            put32(c, ENTRY + 0xc, SLOTS);
            for i in 0..4 {
                let any = r.next_u32();
                let w = pick(r, &[0, 0x0000_0100, 0x1234_5600, 0x0000_00ff, any]);
                put32(c, SLOTS + 4 * i, w);
            }
            // The stream and its `read`.
            put32(c, STREAM, STREAM_VT);
            let delta = pick(r, &[0, 4, 8, 0xfff8]);
            put_vtable_slot(c, STREAM_VT, SLOT_STREAM_READ, delta, STREAM_FN);
            let ids = [
                0xffff_ffffu64,
                0,
                0x0102,
                0x0201,
                0x0003,
                0x0300,
                0x0100,
                0xffff_ffff,
                0x0203,
            ];
            fill_answers_v(c, r, &ids);
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(STREAM);
        });
    }
}
