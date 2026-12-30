//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-5`): the superpipe chase camera's constructor, eye drop,
//! tuning and rider reset, the post-race chase camera's update and rider reset, and the debug
//! menu's track / item / background helpers.
//!
//! The camera algorithms and the debug menu object stay in guest RAM where the register-level
//! code still reads them, through named offsets. Calls into code that is still register-level
//! (the camera bases, `GatherRiderState`, `Math_Cos`/`Math_SinCos`, the rig's position method,
//! the debug dispatch, the menu background remover, `EA_MemFree`/`__builtin_delete`) stay
//! `gcall` / `gvcall` / `call_ptr`s by address so the call logs match the old bodies'.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order and the VU0 macro
//! code of the post-race update (the quaternion rotation of the direction, the look-at and eye
//! vector arithmetic) through [`VuF32`] lane by lane in the old instruction order. Scratch that
//! a register-level callee fills (the gathered rider state, the `SinCos` sine/cosine pair, the
//! rig's position and the superpipe desired eye / look-at vectors) is lent guest memory
//! (`scratch::lend`), read back at once.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside guest-state loops, stack frames
//! (only the lent buffers above) and callee-saved spills, VU0 register/accumulator leftovers, FCC
//! leftovers, and the scratch registers the old bodies left in `a1`..`a3`. The old post-race update
//! ends with the `lq(2, sp+0xd0)` pair (the eye's x and y lanes) in `v0`, which the adapter keeps
//! whole. Kernel services: none.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::chase_post::{ChaseTuning, store_tuning};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::target_rider;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule, read_chase, with_chase};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

const GATHER_RIDER_STATE: u32 = 0x0016_2568;
const CHASE_CAMERA_RESET_FOR_RIDER: u32 = 0x0016_6c60;
const CHASE_CAMERA_INIT_FROM_RIDER: u32 = 0x0016_6550;
/// `SuperpipeChaseCameraAlgorithm_ComputeDesiredEye(out, this)` and
/// `_ComputeLookAt(out, this)`.
const SUPERPIPE_COMPUTE_DESIRED_EYE: u32 = 0x0017_85f0;
const SUPERPIPE_COMPUTE_LOOK_AT: u32 = 0x0017_8758;
/// `Math_Cos(x)` (`f12` in, `f0` out) and `Math_SinCos(float* sin, float* cos, float x)`.
const MATH_COS: u32 = 0x0031_c040;
/// `BELibrary_getInstance()`, `_getInterface(be, 0)` and
/// `BENewRaceInt_isStationTrackByIndex(iface, id)`.
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const IS_STATION_TRACK_BY_INDEX: u32 = 0x0014_4cc0;
/// `DebugMenu_DispatchItemOp(menu, index, op)`.
const DEBUG_MENU_DISPATCH_ITEM_OP: u32 = 0x0017_a158;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// World up (`0x4ff160`).
const WORLD_UP: u32 = 0x004f_f160;

// The chase algorithm (and the post-race / superpipe derived objects).
const ALGO_VTABLE: u32 = 0x10;
const ALGO_DIRECTION: u32 = 0x390;
const ALGO_DIRECTION_B: u32 = 0x3a0;
const ALGO_ORBIT_COUNTER: u32 = 0x3a0;

// The camera target / rig (the owner is `camera_target::RiderCameraTarget`'s rider).
#[cfg(test)]
const TARGET_OWNER: u32 = 0x4;
const OWNER_RIDER: u32 = 0x6c0;
const SLOT_RIDER_INDEX: u32 = 7;
const SLOT_POSITION: u32 = 1;
const SLOT_NOTIFY: u32 = 5;

/// The superpipe algorithm's tag and method table (`0x460000 - 0x33b0`).
const SUPERPIPE_TAG: u32 = 0x43;
const SUPERPIPE_VTABLE: u32 = 0x0045_cc50;
/// The post-race orbit: one turn every 1100 updates (`gp - 0x5d58` is 1/1100).
const POST_RACE_ORBIT_FRAMES: u32 = 1100;

// The post-race update's `.gp` constants (offsets below `gp`; `gp - 0x5d7c` .. `- 0x5d60` are
// the eight tuning floats of `GatherRiderState`).
const LIT_TAU: u32 = 0x5d5c;
const LIT_SHARE: u32 = 0x5d58;
const LIT_INV_TAU: u32 = 0x5d54;
const LIT_SWING_A: u32 = 0x5d50;
const LIT_SWING_B: u32 = 0x5d4c;
const LIT_RESET_BACK: u32 = 0x5d84;
/// `gp - 0x848`: the application (`SSXApp`) pointer; `+0x84` its game; `+0xc` the race;
/// `+0x78` the player count.
const SSX_APP: u32 = GP_BASE - 0x848;
const APP_GAME: u32 = 0x84;
/// `gp - 0x854`: the background manager.
const BACKGROUND_MANAGER: u32 = GP_BASE - 0x854;

// The debug menu (`DebugMenu`): item count at `+0`, item table at `+0x8c` (entry size `0x8c`,
// valid word at `+0`), the "present" word at `+0x8c08`.
const MENU_COUNT: u32 = 0x0;
const MENU_ITEMS: u32 = 0x8c;
const MENU_ITEM_SIZE: u32 = 0x8c;
const MENU_PRESENT: u32 = 0x8c08;
/// The background manager's remover table (`+0x10d8`) and its slot 50 (`0x190`/`0x194`).
const MGR_REMOVER_TABLE: u32 = 0x10d8;
const REMOVER_SLOT_BYTES: u32 = 50 * 8;
// The background list: ids at `+0`, count at `+4`, selected index at `+8`.
const BG_IDS: u32 = 0;
const BG_COUNT: u32 = 4;
const BG_SELECTED: u32 = 8;

// --- Helpers. ----------------------------------------------------------------------------------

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
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A VU result as an FPU value and back.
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

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`): the x, y, z lanes of `a x b`.
fn cross3(a: &V4, b: &V4) -> [VuF32; 3] {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
    ]
}

/// The VU0 quaternion rotation of the post-race update: `v + 2 cos(q x v) + 2 q x (q x v)` with
/// `q = (sin(angle / 2) * up, cos(angle / 2))`; the result's w lane is cleared.
fn quat_rotate(q: &V4, v: V4) -> V4 {
    let c1 = cross3(q, &v);
    let c2 = cross3(q, &[c1[0], c1[1], c1[2], VuF32::ZERO]);
    let one = VuF32::ONE;
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let mut acc = v[i] * one;
        acc = VuF32::madd(acc, c1[i], q[3]);
        acc = VuF32::madd(acc, c1[i], q[3]);
        acc = VuF32::madd(acc, c2[i], one);
        out[i] = VuF32::madd(acc, c2[i], one);
    }
    out[3] = VuF32::ZERO;
    out
}

/// A call `f(out, a1)` that fills the quadword at `out` (lent guest memory); returns it.
fn quad_out(c: &mut Cpu, f: u32, a1: u32) -> R<V4> {
    lend(c, 0x10, |c, out| -> R<V4> {
        gcall(c, f, [out, a1])?;
        Ok(rdq(c, out))
    })
}

/// The `div` instruction's remainder (`hi`), including the divide-by-zero and `MIN / -1` cases.
fn div_rem(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

/// A call passing two whole 64-bit registers, leaving the callee's whole `v0`.
fn raw_call2(c: &mut Cpu, target: u32, a0: u64, a1: u64) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&[a0, a1, 0, 0]))?.v0)
}

/// A call passing three whole 64-bit registers, leaving the callee's whole `v0`.
fn raw_call3(c: &mut Cpu, target: u32, a0: u64, a1: u64, a2: u64) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&[a0, a1, a2, 0]))?.v0)
}

/// Whether the camera target's rider (virtual method 7 of the object at `+0x6c0` of the
/// target's owner) is `id`, compared as the whole 64-bit value.
fn rider_matches(c: &mut Cpu, this: u32, id: u64) -> R<bool> {
    let target = read_chase(c, this, |a| a.target);
    let owner = target_rider(c, target);
    gvcall(
        c,
        owner.wrapping_add(OWNER_RIDER),
        0,
        SLOT_RIDER_INDEX,
        &NO_ARGS,
    )?;
    Ok(c.g[V0][0] == id)
}

/// `ChaseCameraAlgorithm_ResetForRider(this, id)` with the whole 64-bit id.
fn algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    let args = Args::whole(&[sx(this), id, 0, 0]);
    icall(c, CHASE_CAMERA_RESET_FOR_RIDER, &args)?;
    Ok(())
}

// --- SuperpipeChaseCameraAlgorithm. ------------------------------------------------------------

/// `SuperpipeChaseCameraAlgorithm_ctor(this, Vec4* a, Vec4* b)` (0x178520): build the chase
/// camera base, set tag `0x43` and vtable `0x45cc50`, and copy the two direction quads to
/// `+0x390` and `+0x3a0`. Returns `this`.
pub fn superpipe_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32, a: u32, b: u32) -> R<u32> {
    crate::cameratriggerfactory::call_chase_camera_algorithm_ctor(c, this)?;
    with_chase(c, this, |a| a.algorithm_type = SUPERPIPE_TAG as i32);
    wr32(c, this.wrapping_add(ALGO_VTABLE), SUPERPIPE_VTABLE);
    let qa = rdq(c, a);
    wrq(c, this.wrapping_add(ALGO_DIRECTION), qa);
    let qb = rdq(c, b);
    wrq(c, this.wrapping_add(ALGO_DIRECTION_B), qb);
    Ok(this)
}

/// `float SuperpipeChaseCameraAlgorithm_GetEyeDrop(void*)` (0x1785b0): the constant at
/// `gp - 0x5dc0` in `f0`.
pub fn superpipe_chase_camera_get_eye_drop(c: &mut Cpu) -> FpuF32 {
    lit(c, 0x5dc0)
}

/// `void SuperpipeChaseCameraAlgorithm_GetTuning(void*, CameraTuning* out)` (0x1785c0): the
/// four constants at `gp - 0x5dbc`, `- 0x5db8`, `- 0x5db4`, `- 0x5db0` go to
/// `out + 0x4`, `out + 0`, `out + 0xc`, `out + 0x8`; `out + 0x10 = 1`. Returns 1.
pub fn superpipe_chase_camera_get_tuning(c: &mut Cpu, out: u32) -> u32 {
    let t = superpipe_chase_camera_get_tuning_value(c);
    store_tuning(c, out, t);
    1
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly):
/// `(x, y, z, w)` = the constants at `gp - 0x5db8`, `- 0x5dbc`, `- 0x5db0`, `- 0x5db4`.
pub fn superpipe_chase_camera_get_tuning_value(c: &mut Cpu) -> ChaseTuning {
    let y = lit(c, 0x5dbc);
    let x = lit(c, 0x5db8);
    let w = lit(c, 0x5db4);
    let z = lit(c, 0x5db0);
    Some([x, y, z, w])
}

/// `void SuperpipeChaseCameraAlgorithm_ResetForRider(this, int64 id)` (0x178938): when `id` is
/// the target owner's rider id, compute the desired eye and look-at into the algorithm, reset
/// the chase base for the rider, initialise it with `gp - 0x5d84` and 300.0, and notify the
/// algorithm's method 5.
pub fn superpipe_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    if !rider_matches(c, this, id)? {
        return Ok(());
    }
    let eye = quad_out(c, SUPERPIPE_COMPUTE_DESIRED_EYE, this)?.map(|l| l.0);
    with_chase(c, this, |a| a.position = eye);
    let look_at = quad_out(c, SUPERPIPE_COMPUTE_LOOK_AT, this)?.map(|l| l.0);
    with_chase(c, this, |a| a.target_pos = look_at);
    algorithm_reset_for_rider(c, this, id)?;
    c.f[12] = lit(c, LIT_RESET_BACK).0;
    c.f[13] = 0x4396_0000;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, CHASE_CAMERA_INIT_FROM_RIDER, [this])?;
    gvcall(c, this, ALGO_VTABLE, SLOT_NOTIFY, &NO_ARGS)?;
    Ok(())
}

// --- Post_Race_1ChaseCameraAlgorithm. ---------------------------------------------------------

/// `void Post_Race_1ChaseCameraAlgorithm_Update(this)` (0x178bb0): gather the rider state,
/// advance and wrap the orbit counter at `+0x3a0` (modulo 1100), turn the direction at `+0x390`
/// by the swing angle about world up, store the look-at (the rig's position minus 3 along world
/// up) at `+0x20` and the eye (further back along the turned direction and above world up, with
/// wider offsets for two or more players) at `+0x40`. Returns the 64 bits the old body's final
/// `lq(2, sp+0xd0)` left in `v0` (the eye's x and y lanes).
pub fn post_race_1_chase_camera_update(c: &mut Cpu, this: u32) -> R<u64> {
    for (i, off) in [
        0x5d7cu32, 0x5d78, 0x5d74, 0x5d70, 0x5d6c, 0x5d68, 0x5d64, 0x5d60,
    ]
    .into_iter()
    .enumerate()
    {
        c.f[12 + i] = lit(c, off).0;
    }
    // The gathered state (`cChaseSetup`, 0x68 bytes) is filled through a pointer and not read
    // here: lent guest memory.
    lend(c, 0x70, |c, info| {
        gcall(c, GATHER_RIDER_STATE, [this, info])
    })?;

    // The orbit counter and its angle share, scaled to the game's rate.
    let f21 = lit(c, LIT_TAU);
    let share0 = lit(c, LIT_SHARE);
    let (modulus, share) = if tick::rate(c) != 60 {
        let n = tick::ticks_from_frames60(c, POST_RACE_ORBIT_FRAMES);
        let adjusted = share0 * FpuF32((POST_RACE_ORBIT_FRAMES as f32 / n as f32).to_bits());
        (n, adjusted)
    } else {
        (POST_RACE_ORBIT_FRAMES, share0)
    };
    let f22 = lit(c, LIT_INV_TAU);
    let f20 = FpuF32(0x3f00_0000);
    let num = rd32(c, this.wrapping_add(ALGO_ORBIT_COUNTER)).wrapping_add(1);
    let rem = div_rem(num as i32, modulus as i32);
    wr32(c, this.wrapping_add(ALGO_ORBIT_COUNTER), rem as u32);

    // angle = wrap(rem * share * 2π), wrapped into one turn.
    let f1 = FpuF32::from_i32(rem) * share * f21;
    let g = f1 * f22 + f20;
    let mut k = FpuF32::from_i32(g.to_i32());
    if g.lt(k) {
        k = k - FpuF32::ONE;
    }
    let wrapped = f1 - k * f21;

    // Math_Cos(wrapped) and the swing angle, wrapped the same way.
    c.f[12] = wrapped.0;
    gcall(c, MATH_COS, NO_ARGS)?;
    let cos = FpuF32(c.f[0]);
    let a = (FpuF32::ONE - cos) * lit(c, LIT_SWING_A) + lit(c, LIT_SWING_B);
    let g2 = a * f22 + f20;
    let mut k2 = FpuF32::from_i32(g2.to_i32());
    if g2.lt(k2) {
        k2 = k2 - FpuF32::ONE;
    }
    let half = (a - k2 * f21) * f20;

    // Math_SinCos(half, &sin, &cos) and the quaternion rotation about world up.
    c.f[12] = half.0;
    let (sin, cos_half) = lend(c, 0x10, |c, at| -> R<(FpuF32, FpuF32)> {
        ssx3_game_util::math_sincos::call_sin_cos(c, at, at.wrapping_add(4), c.f[12])?;
        Ok((rdf(c, at), rdf(c, at.wrapping_add(4))))
    })?;
    let up1 = rdq(c, WORLD_UP);
    let q = [
        vu(sin * FpuF32(up1[0].0)),
        vu(sin * FpuF32(up1[1].0)),
        vu(sin * FpuF32(up1[2].0)),
        vu(cos_half),
    ];
    let dir = rdq(c, this.wrapping_add(ALGO_DIRECTION));
    let v = quat_rotate(&q, dir);

    // The target's position (rig method slot 1) and look_at = pos - 3 * up.
    let rig = read_chase(c, this, |a| a.target);
    let vt = rd32(c, rig);
    let delta = c.lh(vt.wrapping_add(SLOT_POSITION * 8)) as u32;
    let get_pos = rd32(c, vt.wrapping_add(SLOT_POSITION * 8 + 4));
    let pos = quad_out(c, get_pos, rig.wrapping_add(delta))?;
    let up2 = rdq(c, WORLD_UP);
    let neg3 = VuF32(0xc040_0000);
    let raised = [up2[0] * neg3, up2[1] * neg3, up2[2] * neg3, up2[3] * neg3];
    let look_at = vadd(pos, raised);
    with_chase(c, this, |a| a.target_pos = look_at.map(|l| l.0));

    // Wider eye offsets with two or more players.
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let players = c.read_object::<Ai, _>(race, |a| a.riders_allocated);
    let multi = players >= 2;
    let h = if multi {
        FpuF32(0x4316_0000)
    } else {
        FpuF32::ZERO
    };
    let d = if multi {
        FpuF32(0x4348_0000)
    } else {
        FpuF32::ZERO
    };
    let d126 = d + FpuF32(0x42fc_0000);
    let h27 = h + FpuF32(0xc1d8_0000);

    // eye = look_at - v * (d + 126) + up * (h - 27).
    let vd = [
        v[0] * VuF32(d126.0),
        v[1] * VuF32(d126.0),
        v[2] * VuF32(d126.0),
        v[3] * VuF32(d126.0),
    ];
    let diff = vsub(look_at, vd);
    let up3 = rdq(c, WORLD_UP);
    let raised_h = [
        up3[0] * VuF32(h27.0),
        up3[1] * VuF32(h27.0),
        up3[2] * VuF32(h27.0),
        up3[3] * VuF32(h27.0),
    ];
    let eye = vadd(diff, raised_h);
    with_chase(c, this, |a| a.position = eye.map(|l| l.0));
    Ok((eye[0].0 as u64) | ((eye[1].0 as u64) << 32))
}

/// `void Post_Race_1ChaseCameraAlgorithm_ResetForRider(this, int64 id)` (0x178e90): when `id`
/// is the target owner's rider id, reset the chase base for the rider, initialise it with
/// 100.0 / 100.0 and notify the algorithm's method 5.
pub fn post_race_1_chase_camera_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    if !rider_matches(c, this, id)? {
        return Ok(());
    }
    algorithm_reset_for_rider(c, this, id)?;
    c.f[12] = 0x42c8_0000;
    c.f[13] = c.f[12];
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, CHASE_CAMERA_INIT_FROM_RIDER, [this])?;
    gvcall(c, this, ALGO_VTABLE, SLOT_NOTIFY, &NO_ARGS)?;
    Ok(())
}

// --- Debug menu. -------------------------------------------------------------------------------

/// `int DebugMenu_IsTrackSelectable(void* self, int64 track_id)` (0x179fc8): 1 when the BE
/// interface's station-track test answers exactly 1 or the low id is 0xe..0x10; otherwise 0.
pub fn debug_menu_is_track_selectable(c: &mut Cpu, holder: u32, id: u64) -> R<u32> {
    let be = raw_call2(c, BELIBRARY_GET_INSTANCE, sx(holder), id)?;
    let iface = raw_call2(c, BELIBRARY_GET_INTERFACE, be, 0)?;
    let matched = raw_call2(c, IS_STATION_TRACK_BY_INDEX, iface, id)?;
    if matched == 1 {
        return Ok(1);
    }
    if (id as u32).wrapping_sub(0xe) < 3 {
        return Ok(1);
    }
    Ok(0)
}

/// `int DebugMenu_NextEnabledItem(DebugMenu* menu, int start)` (0x17a028): the first enabled
/// entry after `start`, wrapping by the item count, or -1 when the menu is disabled. Scanning
/// stops only on an enabled entry (as the old loop does).
pub fn debug_menu_next_enabled_item(c: &mut Cpu, menu: u32, start: u32) -> u32 {
    if c.lw(menu.wrapping_add(MENU_PRESENT)) == 0 {
        return 0xffff_ffff;
    }
    let count = c.lw(menu.wrapping_add(MENU_COUNT)) as i32;
    let entries = menu.wrapping_add(MENU_ITEMS);
    let valid = |c: &mut Cpu, idx: i32| -> bool {
        let addr = entries.wrapping_add((idx as u32).wrapping_mul(MENU_ITEM_SIZE));
        c.lw(addr) != 0
    };
    let mut idx = div_rem(start.wrapping_add(1) as i32, count);
    if valid(c, idx) {
        return idx as u32;
    }
    loop {
        idx = div_rem(idx.wrapping_add(1), count);
        if valid(c, idx) {
            return idx as u32;
        }
    }
}

/// `int DebugMenu_PrevEnabledItem(DebugMenu* menu, int start)` (0x17a0b8): the first enabled
/// entry before `start`, wrapping backwards by the item count, or -1 when the menu is disabled.
pub fn debug_menu_prev_enabled_item(c: &mut Cpu, menu: u32, start: u32) -> u32 {
    if c.lw(menu.wrapping_add(MENU_PRESENT)) == 0 {
        return 0xffff_ffff;
    }
    let count = c.lw(menu.wrapping_add(MENU_COUNT)) as i32;
    let count_u = count as u32;
    let entries = menu.wrapping_add(MENU_ITEMS);
    let valid = |c: &mut Cpu, idx: i32| -> bool {
        let addr = entries.wrapping_add((idx as u32).wrapping_mul(MENU_ITEM_SIZE));
        c.lw(addr) != 0
    };
    let mut idx = div_rem(start.wrapping_add(count_u).wrapping_sub(1) as i32, count);
    if valid(c, idx) {
        return idx as u32;
    }
    loop {
        idx = div_rem(
            (idx as u32).wrapping_add(count_u).wrapping_sub(1) as i32,
            count,
        );
        if valid(c, idx) {
            return idx as u32;
        }
    }
}

/// `int DebugMenu_FindNextItem(DebugMenu* menu, int start, int op)` (0x17a220): starting at
/// `(start + 1) % count`, dispatch `op` on each item until one accepts it; -1 for an empty menu
/// or when none accepts.
pub fn debug_menu_find_next_item(c: &mut Cpu, menu: u32, start: u32, key: u64) -> R<u32> {
    let count = c.lw(menu.wrapping_add(MENU_COUNT)) as i32;
    if count <= 0 {
        return Ok(0xffff_ffff);
    }
    let mut idx = div_rem(start.wrapping_add(1) as i32, count);
    let mut n = 0u32;
    loop {
        let hit = raw_call3(
            c,
            DEBUG_MENU_DISPATCH_ITEM_OP,
            sx(menu),
            sx(idx as u32),
            key,
        )?;
        if hit != 0 {
            return Ok(idx as u32);
        }
        let count = c.lw(menu.wrapping_add(MENU_COUNT)) as i32;
        n = n.wrapping_add(1);
        idx = div_rem(idx.wrapping_add(1), count);
        if (n as i32) < count {
            continue;
        }
        return Ok(0xffff_ffff);
    }
}

/// `int DebugMenu_FindPrevItem(DebugMenu* menu, int start, int op)` (0x17a2c8): the backwards
/// counterpart of [`debug_menu_find_next_item`], starting at `(start + count - 1) % count`.
pub fn debug_menu_find_prev_item(c: &mut Cpu, menu: u32, start: u32, key: u64) -> R<u32> {
    let count = c.lw(menu.wrapping_add(MENU_COUNT)) as i32;
    if count <= 0 {
        return Ok(0xffff_ffff);
    }
    let count_u = count as u32;
    let mut idx = div_rem(start.wrapping_add(count_u).wrapping_sub(1) as i32, count);
    let mut n = 0u32;
    loop {
        let hit = raw_call3(
            c,
            DEBUG_MENU_DISPATCH_ITEM_OP,
            sx(menu),
            sx(idx as u32),
            key,
        )?;
        if hit != 0 {
            return Ok(idx as u32);
        }
        let count = c.lw(menu.wrapping_add(MENU_COUNT)) as i32;
        let count_u = count as u32;
        n = n.wrapping_add(1);
        idx = div_rem(
            (idx as u32).wrapping_add(count_u).wrapping_sub(1) as i32,
            count,
        );
        if (n as i32) < count {
            continue;
        }
        return Ok(0xffff_ffff);
    }
}

/// `DebugMenuBackgroundList* DebugMenu_InitBackgroundList(DebugMenuBackgroundList* self)`
/// (0x17abc8): clear the list (ids = 0, count = 0, selected = -1) and return the whole pointer.
pub fn debug_menu_init_background_list(c: &mut Cpu, this: u64) -> u64 {
    let addr = this as u32;
    wr32(c, addr.wrapping_add(BG_COUNT), 0);
    wr32(c, addr.wrapping_add(BG_SELECTED), 0xffff_ffff);
    wr32(c, addr, 0);
    this
}

/// `int DebugMenu_FreeBackgrounds(DebugMenuBackgroundList* self, int flags)` (0x17abe0):
/// release each nonnegative id through the background manager's slot 50, free the id array if
/// still present, then delete the list when `flags & 1`. Returns the old body's final `v0`
/// (0 when not deleting, otherwise the delete call's answer).
pub fn debug_menu_free_backgrounds(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    if c.lw(this.wrapping_add(BG_IDS)) != 0 {
        let count0 = c.lw(this.wrapping_add(BG_COUNT)) as i32;
        if count0 > 0 {
            let mut i = 0u32;
            let mut ids = rd32(c, this.wrapping_add(BG_IDS));
            loop {
                let entry = ids.wrapping_add(i.wrapping_shl(2));
                let id = c.lw(entry) as i32;
                let mgr = rd32(c, BACKGROUND_MANAGER);
                if id >= 0 {
                    let table = rd32(c, mgr.wrapping_add(MGR_REMOVER_TABLE));
                    let delta = c.lh(table.wrapping_add(REMOVER_SLOT_BYTES)) as u32;
                    let f = rd32(c, table.wrapping_add(REMOVER_SLOT_BYTES + 4));
                    gcall(c, f, [mgr.wrapping_add(delta), id as u32])?;
                }
                let count = c.lw(this.wrapping_add(BG_COUNT)) as i32;
                i = i.wrapping_add(1);
                if (i as i32) < count {
                    ids = rd32(c, this.wrapping_add(BG_IDS));
                } else {
                    break;
                }
            }
        }
        let ids = rd32(c, this.wrapping_add(BG_IDS));
        if ids != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, ids)?;
        }
    }
    if flags & 1 != 0 {
        return ssx3_game_mem::delete::call_builtin_delete_a(c, this);
    }
    Ok(0)
}

/// `int DebugMenu_SelectBackground(DebugMenuBackgroundList* self, int64 index)` (0x17ac98):
/// store `index` at `+8` when `0 <= index < count`; otherwise store -1. Returns 1.
pub fn debug_menu_select_background(c: &mut Cpu, this: u32, index: u64) -> u32 {
    let limit = c.lw(this.wrapping_add(BG_COUNT));
    let idx = index as i64;
    let stored = if idx < 0 || !(idx < limit as i64) {
        0xffff_ffff
    } else {
        index as u32
    };
    wr32(c, this.wrapping_add(BG_SELECTED), stored);
    1
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_superpipe_chase_camera_algorithm_ctor(c: &mut Cpu) {
    adapt(c, e_superpipe_chase_camera_algorithm_ctor)
}

fn e_superpipe_chase_camera_algorithm_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(superpipe_chase_camera_algorithm_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_superpipe_chase_camera_get_eye_drop(c: &mut Cpu) {
    adapt(c, e_superpipe_chase_camera_get_eye_drop)
}

fn e_superpipe_chase_camera_get_eye_drop(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::fpu(superpipe_chase_camera_get_eye_drop(c)))
}

fn a_superpipe_chase_camera_get_tuning(c: &mut Cpu) {
    adapt(c, e_superpipe_chase_camera_get_tuning)
}

fn e_superpipe_chase_camera_get_tuning(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(superpipe_chase_camera_get_tuning(c, a.w(1))))
}

fn a_superpipe_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_superpipe_chase_camera_algorithm_reset_for_rider)
}

fn e_superpipe_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    superpipe_chase_camera_algorithm_reset_for_rider(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_post_race_1_chase_camera_update(c: &mut Cpu) {
    adapt(c, e_post_race_1_chase_camera_update)
}

fn e_post_race_1_chase_camera_update(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(post_race_1_chase_camera_update(c, a.w(0))?))
}

fn a_post_race_1_chase_camera_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_post_race_1_chase_camera_reset_for_rider)
}

fn e_post_race_1_chase_camera_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    post_race_1_chase_camera_reset_for_rider(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_debug_menu_is_track_selectable(c: &mut Cpu) {
    adapt(c, e_debug_menu_is_track_selectable)
}

fn e_debug_menu_is_track_selectable(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(debug_menu_is_track_selectable(
        c,
        a.w(0),
        a.d(1),
    )?))
}

fn a_debug_menu_next_enabled_item(c: &mut Cpu) {
    adapt(c, e_debug_menu_next_enabled_item)
}

fn e_debug_menu_next_enabled_item(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(debug_menu_next_enabled_item(c, a.w(0), a.w(1))))
}

fn a_debug_menu_prev_enabled_item(c: &mut Cpu) {
    adapt(c, e_debug_menu_prev_enabled_item)
}

fn e_debug_menu_prev_enabled_item(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(debug_menu_prev_enabled_item(c, a.w(0), a.w(1))))
}

fn a_debug_menu_find_next_item(c: &mut Cpu) {
    adapt(c, e_debug_menu_find_next_item)
}

fn e_debug_menu_find_next_item(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(debug_menu_find_next_item(
        c,
        a.w(0),
        a.w(1),
        a.d(2),
    )?))
}

fn a_debug_menu_find_prev_item(c: &mut Cpu) {
    adapt(c, e_debug_menu_find_prev_item)
}

fn e_debug_menu_find_prev_item(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(debug_menu_find_prev_item(
        c,
        a.w(0),
        a.w(1),
        a.d(2),
    )?))
}

fn a_debug_menu_init_background_list(c: &mut Cpu) {
    adapt(c, e_debug_menu_init_background_list)
}

fn e_debug_menu_init_background_list(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(debug_menu_init_background_list(c, a.d(0))))
}

fn a_debug_menu_free_backgrounds(c: &mut Cpu) {
    adapt(c, e_debug_menu_free_backgrounds)
}

fn e_debug_menu_free_backgrounds(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(debug_menu_free_backgrounds(c, a.w(0), a.w(1))?))
}

fn a_debug_menu_select_background(c: &mut Cpu) {
    adapt(c, e_debug_menu_select_background)
}

fn e_debug_menu_select_background(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(debug_menu_select_background(c, a.w(0), a.d(1))))
}

/// The replacements of this unit: (address, adapter, name).
/// SuperpipeChaseCameraAlgorithm_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_superpipe_chase_camera_algorithm_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00178520;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_superpipe_chase_camera_algorithm_ctor)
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
        let ra = c.g[RA][0];
        let r = superpipe_chase_camera_algorithm_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DebugMenu_SelectBackground called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_debug_menu_select_background(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0017ac98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_debug_menu_select_background)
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
        let r = debug_menu_select_background(c, x0, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DebugMenu_NextEnabledItem called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_debug_menu_next_enabled_item(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0017a028;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_debug_menu_next_enabled_item)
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
        let r = debug_menu_next_enabled_item(c, x0, x1);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DebugMenu_PrevEnabledItem called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_debug_menu_prev_enabled_item(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0017a0b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_debug_menu_prev_enabled_item)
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
        let r = debug_menu_prev_enabled_item(c, x0, x1);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DebugMenu_FindNextItem called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_debug_menu_find_next_item(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0017a220;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_debug_menu_find_next_item)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = debug_menu_find_next_item(c, x0, x1, ssx3_ee_rt::cpu::sx(x2));
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DebugMenu_FindPrevItem called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_debug_menu_find_prev_item(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0017a2c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_debug_menu_find_prev_item)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = debug_menu_find_prev_item(c, x0, x1, ssx3_ee_rt::cpu::sx(x2));
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DebugMenu_FreeBackgrounds called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_debug_menu_free_backgrounds(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0017abe0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_debug_menu_free_backgrounds)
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
        let r = debug_menu_free_backgrounds(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_8520,
        a_superpipe_chase_camera_algorithm_ctor,
        "SuperpipeChaseCameraAlgorithm_ctor",
    ),
    (
        0x0017_85b0,
        a_superpipe_chase_camera_get_eye_drop,
        "SuperpipeChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0017_85c0,
        a_superpipe_chase_camera_get_tuning,
        "SuperpipeChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0017_8938,
        a_superpipe_chase_camera_algorithm_reset_for_rider,
        "SuperpipeChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0017_8bb0,
        a_post_race_1_chase_camera_update,
        "Post_Race_1ChaseCameraAlgorithm_Update",
    ),
    (
        0x0017_8e90,
        a_post_race_1_chase_camera_reset_for_rider,
        "Post_Race_1ChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0017_9fc8,
        a_debug_menu_is_track_selectable,
        "DebugMenu_IsTrackSelectable",
    ),
    (
        0x0017_a028,
        a_debug_menu_next_enabled_item,
        "DebugMenu_NextEnabledItem",
    ),
    (
        0x0017_a0b8,
        a_debug_menu_prev_enabled_item,
        "DebugMenu_PrevEnabledItem",
    ),
    (
        0x0017_a220,
        a_debug_menu_find_next_item,
        "DebugMenu_FindNextItem",
    ),
    (
        0x0017_a2c8,
        a_debug_menu_find_prev_item,
        "DebugMenu_FindPrevItem",
    ),
    (
        0x0017_abc8,
        a_debug_menu_init_background_list,
        "DebugMenu_InitBackgroundList",
    ),
    (
        0x0017_abe0,
        a_debug_menu_free_backgrounds,
        "DebugMenu_FreeBackgrounds",
    ),
    (
        0x0017_ac98,
        a_debug_menu_select_background,
        "DebugMenu_SelectBackground",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    const ALGO_TARGET: u32 = 0x20;
    const ALGO_RIG: u32 = 0x30;
    const ALGO_EYE: u32 = 0x40;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, maybe_stale};
    use ssx3_game_base::camera_target::RiderCameraTarget;

    const RACE_PLAYERS: u32 = 0x78;

    const GAME_RACE: u32 = 0xc;

    const SEEDS: u32 = 96;
    /// This module's gate word and magic (the real bodies run when the gate is off).
    const GATE: u32 = DATA + 0x4790;
    const MAGIC: u32 = 0x5e32_000a;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;
    const LOG: u32 = FIX + 0x200;
    const TAB: u32 = FIX + 0x800;
    const OBJ: u32 = FIX + 0x1000;
    const TARGET: u32 = FIX + 0x2000;
    const OWNER: u32 = FIX + 0x2200;
    const VT: u32 = FIX + 0x3000;
    const VT2: u32 = FIX + 0x3100;
    const RIG: u32 = FIX + 0x3300;
    const MENU: u32 = FIX + 0x4000;
    const OBJ2: u32 = FIX + 0x5000;
    const OBJ2B: u32 = FIX + 0x5100;
    const OBJ3: u32 = FIX + 0x2800;
    const OBJ4: u32 = FIX + 0x2a00;
    const A: u32 = FIX + 0x6000;
    const B: u32 = FIX + 0x6100;
    const OUT: u32 = FIX + 0x6200;
    const SELF: u32 = FIX + 0x6300;
    const APP: u32 = FIX + 0x7000;
    const GAME: u32 = FIX + 0x7100;
    const RACE: u32 = FIX + 0x7200;
    const BE_PTR: u32 = FIX + 0x7300;
    const IFACE_PTR: u32 = FIX + 0x7400;

    // Fixture counters and journals inside the private range.
    const GATHER_N: u32 = LOG;
    const GATHER_LOG: u32 = LOG + 0x20;
    const DES_N: u32 = LOG + 0x200;
    const LOOK_N: u32 = LOG + 0x204;
    const FREE_N: u32 = LOG + 0x210;
    const FREE_MODE: u32 = LOG + 0x214;
    const FREE_SELF: u32 = LOG + 0x218;
    const FREE_NEW_IDS: u32 = LOG + 0x21c;
    const FREE_NEW_COUNT: u32 = LOG + 0x220;
    const DISPATCH_HIT: u32 = LOG + 0x300;
    const HIT_VALUE: u32 = LOG + 0x308;
    const DISPATCH_NEW_COUNT: u32 = LOG + 0x310;
    const DISPATCH_N: u32 = LOG + 0x314;
    const STATION_ANS: u32 = LOG + 0x320;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_vec4(c: &mut Cpu, a: u32, v: [u32; 4]) {
        for i in 0..4 {
            put32(c, a + 4 * i as u32, v[i as usize]);
        }
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// A moderate float: ordinary values and signs, occasionally edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, 0.25, 0.5, 1.0, -1.0, 2.0, -2.0, 5.0, 10.0, 0.125, 3.5, -0.5,
                ],
            )
        }
    }

    fn next_call(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    fn store_old_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        c.bus.write64(RES, c.g[V0][0]);
    }

    fn store_old_f0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        c.bus.write32(RES, c.f[0]);
    }

    fn rider_answer() -> u64 {
        0x0080_0000 + (fakes::mix(fakes::FAKE as u64) & 0x3fff0)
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
            }
        };
    }

    gated_fakes! {
        fake_ctor s01 OVERRIDE_00162318 f_00162318__generated |c| answer(c, 0);
        fake_gather s01 OVERRIDE_00162568 f_00162568__generated |c| {
            let n = next_call(c, GATHER_N);
            let base = GATHER_LOG + 0x20 * (n % 8);
            for i in 0..8 {
                let v = c.f[12 + i as usize];
                c.bus.write32(base + 4 * i, v);
            }
            answer(c, 0)
        };
        fake_cos s10 OVERRIDE_0031C040 f_0031c040__generated |c| {
            let x = FpuF32(c.f[12]);
            let y = x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000);
            answer_f(c, y.0)
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let s = x * FpuF32(0x3f40_0000) + FpuF32(0xbe00_0000);
            let co = x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000);
            let sp = c.g[A0][0] as u32;
            let cp = c.g[A1][0] as u32;
            c.bus.write32(sp, s.0);
            c.bus.write32(cp, co.0);
            answer(c, 0)
        };
        fake_vector s02 OVERRIDE_001785B0 f_001785b0__generated |c| {
            let out = c.g[A0][0] as u32;
            let q = c.bus.read128(TAB);
            c.bus.write128(out, q);
            answer(c, 0)
        };
        fake_reset s02 OVERRIDE_00166C60 f_00166c60__generated |c| answer(c, 0);
        fake_init s02 OVERRIDE_00166550 f_00166550__generated |c| answer(c, 0);
        fake_desired s02 OVERRIDE_001785F0 f_001785f0__generated |c| {
            let n = next_call(c, DES_N);
            let out = c.g[A0][0] as u32;
            let q = c.bus.read128(TAB + 16 * (n & 1));
            c.bus.write128(out, q);
            answer(c, 0)
        };
        fake_lookat s02 OVERRIDE_00178758 f_00178758__generated |c| {
            let n = next_call(c, LOOK_N);
            let out = c.g[A0][0] as u32;
            let q = c.bus.read128(TAB + 0x40 + 16 * (n & 1));
            c.bus.write128(out, q);
            answer(c, 0)
        };
        fake_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| answer(c, BE_PTR);
        fake_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| answer(c, IFACE_PTR);
        fake_station s01 OVERRIDE_00144CC0 f_00144cc0__generated |c| {
            c.g[V0][0] = c.bus.read64(STATION_ANS);
            c.pc = c.g[RA][0] as u32;
        };
        fake_dispatch s02 OVERRIDE_0017A158 f_0017a158__generated |c| {
            let idx = c.g[A1][0] as u32;
            let target = c.bus.read32(DISPATCH_HIT);
            let val = if idx == target {
                c.bus.read64(HIT_VALUE)
            } else {
                0
            };
            c.g[V0][0] = val;
            let n = next_call(c, DISPATCH_N);
            if n == 0 {
                let new_count = c.bus.read32(DISPATCH_NEW_COUNT);
                if new_count != 0 {
                    let menu = c.g[A0][0] as u32;
                    c.bus.write32(menu, new_count);
                }
            }
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_slot s02 OVERRIDE_0017AC98 f_0017ac98__generated |c| {
            let n = next_call(c, FREE_N);
            if n == 0 {
                let mode = c.bus.read32(FREE_MODE);
                let this = c.bus.read32(FREE_SELF);
                if mode == 1 {
                    let ids = c.bus.read32(FREE_NEW_IDS);
                    c.bus.write32(this, ids);
                } else if mode == 2 {
                    let count = c.bus.read32(FREE_NEW_COUNT);
                    c.bus.write32(this + 4, count);
                }
            }
            answer(c, 0)
        };
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| answer(c, 0);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e32_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SuperpipeChaseCameraAlgorithm. --------------------------------------------------------

    fn sp_ctor_typed(c: &mut Cpu) {
        store_old_v0(c, a_superpipe_chase_camera_algorithm_ctor);
    }

    /// No branches: the base constructor call, tag 0x43, vtable 0x45cc50, and the two
    /// direction quads with the second (or both) aliasing the first destination.
    #[test]
    fn superpipe_chase_camera_algorithm_ctor_boundary() {
        run(sp_ctor_typed, 0x0017_8520, SEEDS, &|c, r, seed| {
            arm(c);
            for i in 0..(0x500 / 4) {
                put32(c, OBJ + 4 * i, r.next_u32());
            }
            for i in 0..4 {
                put32(c, A + 4 * i, r.next_u32());
                put32(c, B + 4 * i, r.next_u32());
            }
            let (pa, pb) = match seed % 4 {
                0 => (A, B),
                1 => (OBJ + 0x390, B),
                2 => (A, OBJ + 0x390),
                _ => (A, B),
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(pa);
            c.g[A2][0] = sx(pb);
        });
    }

    fn sp_eye_typed(c: &mut Cpu) {
        store_old_f0(c, a_superpipe_chase_camera_get_eye_drop);
    }

    /// Leaf, no branches: the `gp - 0x5dc0` float into `f0`, including edge bits.
    #[test]
    fn superpipe_chase_camera_get_eye_drop_boundary() {
        run(sp_eye_typed, 0x0017_85b0, SEEDS, &|c, r, _| {
            put32(c, GAME_GP.wrapping_sub(0x5dc0), rf(r));
        });
    }

    fn sp_tuning_typed(c: &mut Cpu) {
        store_old_v0(c, a_superpipe_chase_camera_get_tuning);
    }

    /// Leaf, no branches: the four constants written to `out + 4`, `+0`, `+0xc`, `+0x8`,
    /// `out + 0x10 = 1`, and return 1, on a garbage tuning record.
    #[test]
    fn superpipe_chase_camera_get_tuning_boundary() {
        run(sp_tuning_typed, 0x0017_85c0, SEEDS, &|c, r, _| {
            for off in [0x5dbcu32, 0x5db8, 0x5db4, 0x5db0] {
                put32(c, GAME_GP.wrapping_sub(off), rf(r));
            }
            for i in 0..8 {
                put32(c, OUT + 4 * i, r.next_u32());
            }
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(OUT);
        });
    }

    fn sp_reset_typed(c: &mut Cpu) {
        store_old_v0(c, a_superpipe_chase_camera_algorithm_reset_for_rider);
    }

    /// Both branches of the rider-id check (id matches, is one off, differs only in the high
    /// 32 bits, is zero, or random): the mismatch skips everything; the match calls
    /// ComputeDesiredEye / ComputeLookAt into the frame, copies the quads to `+0x40` / `+0x20`,
    /// runs `ResetForRider(this, id)`, `InitFromRider(this, gp - 0x5d84, 300)` and method 5.
    #[test]
    fn superpipe_chase_camera_algorithm_reset_for_rider_boundary() {
        run(sp_reset_typed, 0x0017_8938, SEEDS, &|c, r, seed| {
            arm(c);
            put32(c, DES_N, 0);
            put32(c, LOOK_N, 0);
            for i in 0..(0x500 / 4) {
                put32(c, OBJ + 4 * i, r.next_u32());
            }
            for i in 0..(0x100 / 4) {
                put32(c, TARGET + 4 * i, r.next_u32());
                put32(c, VT + 4 * i, r.next_u32());
                put32(c, VT2 + 4 * i, r.next_u32());
            }
            for i in 0..(0x800 / 4) {
                put32(c, OWNER + 4 * i, r.next_u32());
            }
            for i in 0..4 {
                put32(c, TAB + 4 * i, r.next_u32());
                put32(c, TAB + 0x10 + 4 * i, r.next_u32());
                put32(c, TAB + 0x40 + 4 * i, r.next_u32());
                put32(c, TAB + 0x50 + 4 * i, r.next_u32());
            }
            put32(c, OBJ + ALGO_RIG, TARGET);
            put32(c, TARGET + TARGET_OWNER, OWNER);
            put32(c, OWNER + OWNER_RIDER, VT);
            let d1 = (r.next_u32() as i16 & !3) as u16;
            c.bus.write16(VT + SLOT_RIDER_INDEX * 8, d1);
            put32(c, VT + SLOT_RIDER_INDEX * 8 + 4, fakes::FAKE);
            put32(c, OBJ + ALGO_VTABLE, VT2);
            let d2 = (r.next_u32() as i16 & !3) as u16;
            c.bus.write16(VT2 + SLOT_NOTIFY * 8, d2);
            put32(c, VT2 + SLOT_NOTIFY * 8 + 4, fakes::FAKE + 0x10);
            put32(c, GAME_GP.wrapping_sub(LIT_RESET_BACK), rf(r));
            let ans = rider_answer();
            let id = match seed % 6 {
                0 | 1 => ans,
                2 => ans.wrapping_add(1),
                3 => ans | (1u64 << 32),
                4 => 0,
                _ => (r.next_u32() as u64) | (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = id;
            // Half the seeds: the target is a live typed object with a wrong rider word.
            maybe_stale::<RiderCameraTarget>(c, r, TARGET);
        });
    }

    // --- Post_Race_1ChaseCameraAlgorithm. ------------------------------------------------------

    fn pr_update_typed(c: &mut Cpu) {
        store_old_v0(c, a_post_race_1_chase_camera_update);
    }

    fn post_race_fixture(c: &mut Cpu, r: &mut Rng, counter: u32, players: u32, wide_swing: bool) {
        arm(c);
        for i in 0..(0x400 / 4) {
            put32(c, OBJ + 4 * i, r.next_u32());
        }
        for off in [
            0x5d7cu32, 0x5d78, 0x5d74, 0x5d70, 0x5d6c, 0x5d68, 0x5d64, 0x5d60,
        ] {
            put32(c, GAME_GP.wrapping_sub(off), rf(r));
        }
        let tau = std::f32::consts::TAU;
        put32(c, GAME_GP.wrapping_sub(LIT_TAU), tau.to_bits());
        put32(
            c,
            GAME_GP.wrapping_sub(LIT_SHARE),
            (1.0f32 / 1100.0).to_bits(),
        );
        put32(
            c,
            GAME_GP.wrapping_sub(LIT_INV_TAU),
            (1.0f32 / tau).to_bits(),
        );
        if wide_swing {
            put32(c, GAME_GP.wrapping_sub(LIT_SWING_A), 10.0f32.to_bits());
            put32(c, GAME_GP.wrapping_sub(LIT_SWING_B), (-100.0f32).to_bits());
        } else {
            put32(
                c,
                GAME_GP.wrapping_sub(LIT_SWING_A),
                0.748_278_9f32.to_bits(),
            );
            put32(
                c,
                GAME_GP.wrapping_sub(LIT_SWING_B),
                (-0.748_278_9f32).to_bits(),
            );
        }
        put32(c, OBJ + ALGO_ORBIT_COUNTER, counter);
        put_vec4(c, OBJ + ALGO_DIRECTION, [rf(r), rf(r), rf(r), rf(r)]);
        put_vec4(c, 0x4ff160, [rf(r), rf(r), rf(r), rf(r)]);
        put_vec4(c, TAB, [rf(r), rf(r), rf(r), rf(r)]);
        put32(c, OBJ + ALGO_RIG, RIG);
        put32(c, RIG, VT);
        let d = (r.next_u32() as i16 & !3) as u16;
        c.bus.write16(VT + SLOT_POSITION * 8, d);
        put32(c, VT + SLOT_POSITION * 8 + 4, 0x0017_85b0);
        put32(c, GAME_GP.wrapping_sub(0x848), APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_RACE, RACE);
        put32(c, RACE + RACE_PLAYERS, players);
        put32(c, GATHER_N, 0);
        for i in 0..0x40 {
            put32(c, GATHER_LOG + 4 * i, 0);
        }
        c.g[A0][0] = sx(OBJ);
    }

    /// All eight combinations of the two wrap corrections (`g < trunc(g)` and `g2 <
    /// trunc(g2)`) and the single/multi-player offsets; the tuning `f12`..`f19`, the fake
    /// `Math_Cos` / `Math_SinCos` arguments and outputs, the rig position fake and the two
    /// stored quads are compared, including the old final `v0` (`d + 126` bits).
    #[test]
    fn post_race_1_chase_camera_update_boundary() {
        run(pr_update_typed, 0x0017_8bb0, SEEDS, &|c, r, seed| {
            let s = seed % 8;
            let counter = if s & 1 != 0 { 0xffff_fc00 } else { 0 };
            let wide_swing = s & 2 != 0;
            let multi = s & 4 != 0;
            let players = if multi {
                2 + (seed % 5)
            } else {
                [0u32, 1, 0xffff_ffff][((seed / 8) % 3) as usize]
            };
            post_race_fixture(c, r, counter, players, wide_swing);
        });
    }

    /// Rate behaviour (typed only): at 120 Hz the counter wraps at 2200 and each update turns
    /// half as far, so two 120 Hz updates leave the eye where one 60 Hz update does; 240 Hz
    /// wraps at 4400.
    #[test]
    fn post_race_1_chase_camera_update_follows_the_rate() {
        let run_rate = |hz: u32, ticks: u32, start: i32| -> (i32, [f32; 3]) {
            let mut boxed = crate::difftest::fresh();
            let c: &mut Cpu = &mut boxed;
            let mut r = fakes::machine(c, 7, 0x178bb1, 0);
            post_race_fixture(c, &mut r, start as u32, 1, false);
            tick::set_for_test(c, hz);
            let sp = c.g[SP][0];
            let ra = c.g[RA][0];
            for _ in 0..ticks {
                c.g[A0][0] = sx(OBJ);
                c.g[SP][0] = sp;
                c.g[RA][0] = ra;
                a_post_race_1_chase_camera_update(c);
                assert_eq!(c.pc, ra as u32, "returned");
            }
            let rel = [0u32, 1, 2].map(|i| {
                let eye = f32::from_bits(c.bus.read32(OBJ + ALGO_EYE + 4 * i));
                let target = f32::from_bits(c.bus.read32(OBJ + ALGO_TARGET + 4 * i));
                eye - target
            });
            (c.bus.read32(OBJ + ALGO_ORBIT_COUNTER) as i32, rel)
        };
        for start in [0, 100, 400, 1098] {
            let (n60, eye60) = run_rate(60, 1, start);
            assert_eq!(n60, start + 1);
            for hz in [120u32, 240] {
                let k = (hz / 60) as i32;
                let (n, eye) = run_rate(hz, k as u32, start * k);
                assert_eq!(n, (start + 1) * k % (1100 * k), "counter at {hz}");
                for i in 0..3 {
                    assert!(
                        (eye[i] - eye60[i]).abs() < 0.05,
                        "eye at {hz} from {start}: {eye:?}, at 60: {eye60:?}"
                    );
                }
            }
        }
        assert_eq!(run_rate(60, 1, 1099).0, 0);
        assert_eq!(run_rate(120, 1, 2199).0, 0);
        assert_eq!(run_rate(120, 1, 1099).0, 1100);
        assert_eq!(run_rate(240, 1, 4399).0, 0);
    }

    fn pr_reset_typed(c: &mut Cpu) {
        store_old_v0(c, a_post_race_1_chase_camera_reset_for_rider);
    }

    /// The rider-id check's match and mismatch branches; a match runs
    /// `ResetForRider(this, id)`, `InitFromRider(this, 100, 100)` and method 5.
    #[test]
    fn post_race_1_chase_camera_reset_for_rider_boundary() {
        run(pr_reset_typed, 0x0017_8e90, SEEDS, &|c, r, seed| {
            arm(c);
            for i in 0..(0x500 / 4) {
                put32(c, OBJ + 4 * i, r.next_u32());
            }
            for i in 0..(0x100 / 4) {
                put32(c, TARGET + 4 * i, r.next_u32());
                put32(c, VT + 4 * i, r.next_u32());
                put32(c, VT2 + 4 * i, r.next_u32());
            }
            for i in 0..(0x800 / 4) {
                put32(c, OWNER + 4 * i, r.next_u32());
            }
            put32(c, OBJ + ALGO_RIG, TARGET);
            put32(c, TARGET + TARGET_OWNER, OWNER);
            put32(c, OWNER + OWNER_RIDER, VT);
            let d1 = (r.next_u32() as i16 & !3) as u16;
            c.bus.write16(VT + SLOT_RIDER_INDEX * 8, d1);
            put32(c, VT + SLOT_RIDER_INDEX * 8 + 4, fakes::FAKE);
            put32(c, OBJ + ALGO_VTABLE, VT2);
            let d2 = (r.next_u32() as i16 & !3) as u16;
            c.bus.write16(VT2 + SLOT_NOTIFY * 8, d2);
            put32(c, VT2 + SLOT_NOTIFY * 8 + 4, fakes::FAKE + 0x10);
            let ans = rider_answer();
            let id = match seed % 6 {
                0 | 1 => ans,
                2 => ans.wrapping_add(1),
                3 => ans | (1u64 << 32),
                4 => 0,
                _ => (r.next_u32() as u64) | (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = id;
            // Half the seeds: the target is a live typed object with a wrong rider word.
            maybe_stale::<RiderCameraTarget>(c, r, TARGET);
        });
    }

    // --- Debug menu. ---------------------------------------------------------------------------

    fn is_track_typed(c: &mut Cpu) {
        store_old_v0(c, a_debug_menu_is_track_selectable);
    }

    /// All branches: the station test answers 1 (selectable), 0, or a noncanonical 64-bit
    /// value, with ids in 0xe..0x10, one outside, and random.
    #[test]
    fn debug_menu_is_track_selectable_boundary() {
        run(is_track_typed, 0x0017_9fc8, SEEDS, &|c, r, seed| {
            arm(c);
            let ans = match seed % 6 {
                0 => 1u64,
                1 => 0,
                2 => 0x1_0000_0001u64,
                _ => (r.next_u32() as u64) | (r.next_u32() as u64) << 32,
            };
            put64(c, STATION_ANS, ans);
            let id = match (seed / 6) % 5 {
                0 => 0xe,
                1 => 0x10,
                2 => 0xd,
                3 => 0x11,
                _ => r.next_u32() & 0x1f,
            };
            let id64 = if seed % 7 == 0 {
                (id as u64) | (0x1234_0000u64 << 32)
            } else {
                id as u64
            };
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = id64;
        });
    }

    fn next_item_typed(c: &mut Cpu) {
        store_old_v0(c, a_debug_menu_next_enabled_item);
    }

    /// Branches: menu disabled; initial entry enabled; scanning one or more zero entries
    /// (wrapping over the start index); the enabled entry found after a wrap. (A present menu
    /// with count 0/negative or no enabled entry, whose old scan never terminates, is not
    /// exercised.)
    #[test]
    fn debug_menu_next_enabled_item_boundary() {
        run(next_item_typed, 0x0017_a028, SEEDS, &|c, r, seed| {
            let present = seed % 5 != 0;
            let n = 2 + (seed % 4) as i32;
            let start = (seed as u32) % (n as u32 + 1);
            put32(
                c,
                MENU + MENU_COUNT,
                if present { n as u32 } else { r.next_u32() },
            );
            put32(
                c,
                MENU + MENU_PRESENT,
                if present { r.next_u32() | 1 } else { 0 },
            );
            let entries = MENU + MENU_ITEMS;
            for i in 0..n {
                put32(c, entries + i as u32 * MENU_ITEM_SIZE, 0);
            }
            if present {
                let mut idx = div_rem(start.wrapping_add(1) as i32, n);
                let steps = ((seed / 5) % (n as u32)) as i32;
                for _ in 0..steps {
                    idx = div_rem(idx.wrapping_add(1), n);
                }
                put32(c, entries + idx as u32 * MENU_ITEM_SIZE, 1);
            }
            c.g[A0][0] = sx(MENU);
            c.g[A1][0] = sx(start);
        });
    }

    fn prev_item_typed(c: &mut Cpu) {
        store_old_v0(c, a_debug_menu_prev_enabled_item);
    }

    /// Branches: menu disabled; initial entry enabled; backward scanning over one or more zero
    /// entries with wrap. (Count 0 and negative counts, whose old loops never terminate without
    /// an entry, are not exercised.)
    #[test]
    fn debug_menu_prev_enabled_item_boundary() {
        run(prev_item_typed, 0x0017_a0b8, SEEDS, &|c, r, seed| {
            let present = seed % 5 != 0;
            let n = 2 + (seed % 4) as i32;
            let start = (seed as u32) % n as u32;
            put32(
                c,
                MENU + MENU_COUNT,
                if present { n as u32 } else { r.next_u32() },
            );
            put32(
                c,
                MENU + MENU_PRESENT,
                if present { r.next_u32() | 1 } else { 0 },
            );
            let entries = MENU + MENU_ITEMS;
            for i in 0..n {
                put32(c, entries + i as u32 * MENU_ITEM_SIZE, 0);
            }
            if present {
                let count_u = n as u32;
                let mut idx = div_rem(start.wrapping_add(count_u).wrapping_sub(1) as i32, n);
                let steps = ((seed / 5) % (n as u32)) as i32;
                for _ in 0..steps {
                    idx = div_rem((idx as u32).wrapping_add(count_u).wrapping_sub(1) as i32, n);
                }
                put32(c, entries + idx as u32 * MENU_ITEM_SIZE, 1);
            }
            c.g[A0][0] = sx(MENU);
            c.g[A1][0] = sx(start);
        });
    }

    fn find_next_typed(c: &mut Cpu) {
        store_old_v0(c, a_debug_menu_find_next_item);
    }

    /// Branches: count 0 / negative; the first candidate accepted; a later candidate accepted;
    /// no candidate accepted (bounded); the dispatch's 64-bit answer checked whole; a guest
    /// dispatch that changes the menu count; a noncanonical 64-bit op; nonnegative and wrapped
    /// start indices.
    #[test]
    fn debug_menu_find_next_item_boundary() {
        run(find_next_typed, 0x0017_a220, SEEDS, &|c, r, seed| {
            arm(c);
            put32(c, DISPATCH_N, 0);
            put32(c, DISPATCH_NEW_COUNT, 0);
            let variant = seed % 5;
            let n = 2 + (seed % 3) as i32;
            let start = (seed as u32) % (n as u32 + 1);
            let (count, target) = match variant {
                0 => (0, 0),
                1 => (-2, 0),
                2 => {
                    let init = div_rem(start.wrapping_add(1) as i32, n);
                    (n, init as u32)
                }
                3 => {
                    let mut hit = div_rem(start.wrapping_add(1) as i32, n);
                    for _ in 0..1 + (seed % 2) {
                        hit = div_rem(hit.wrapping_add(1), n);
                    }
                    (n, hit as u32)
                }
                _ => (n, 0xffff_ffff),
            };
            put32(c, MENU + MENU_COUNT, count as u32);
            put32(c, DISPATCH_HIT, target);
            let hit_value = if seed % 6 == 0 {
                0x1_0000_0000u64
            } else {
                1u64
            };
            put64(c, HIT_VALUE, hit_value);
            let mutate = variant >= 3 && seed % 9 == 0;
            put32(
                c,
                DISPATCH_NEW_COUNT,
                if mutate {
                    if seed % 2 == 0 { 0 } else { 1 }
                } else {
                    0
                },
            );
            let key = match seed % 5 {
                0 => 1u64,
                1 => 6u64,
                2 => 0x41u64,
                3 => (1u64 << 32) | 3,
                _ => 7u64,
            };
            c.g[A0][0] = sx(MENU);
            c.g[A1][0] = sx(start);
            c.g[A2][0] = key;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    fn find_prev_typed(c: &mut Cpu) {
        store_old_v0(c, a_debug_menu_find_prev_item);
    }

    /// Branches: count 0 / negative; first candidate accepted; later candidate accepted; none
    /// accepted (bounded); 64-bit dispatch answer checked whole; dispatch changing the count;
    /// noncanonical 64-bit op; wrapped backward start indices.
    #[test]
    fn debug_menu_find_prev_item_boundary() {
        run(find_prev_typed, 0x0017_a2c8, SEEDS, &|c, r, seed| {
            arm(c);
            put32(c, DISPATCH_N, 0);
            put32(c, DISPATCH_NEW_COUNT, 0);
            let variant = seed % 5;
            let n = 2 + (seed % 3) as i32;
            let start = (seed as u32) % n as u32;
            let count_u = n as u32;
            let (count, target) = match variant {
                0 => (0, 0),
                1 => (-2, 0),
                2 => {
                    let init = div_rem(start.wrapping_add(count_u).wrapping_sub(1) as i32, n);
                    (n, init as u32)
                }
                3 => {
                    let mut hit = div_rem(start.wrapping_add(count_u).wrapping_sub(1) as i32, n);
                    for _ in 0..1 + (seed % 2) {
                        hit = div_rem((hit as u32).wrapping_add(count_u).wrapping_sub(1) as i32, n);
                    }
                    (n, hit as u32)
                }
                _ => (n, 0xffff_ffff),
            };
            put32(c, MENU + MENU_COUNT, count as u32);
            put32(c, DISPATCH_HIT, target);
            let hit_value = if seed % 6 == 0 {
                0x1_0000_0000u64
            } else {
                1u64
            };
            put64(c, HIT_VALUE, hit_value);
            let mutate = variant >= 3 && seed % 9 == 0;
            put32(
                c,
                DISPATCH_NEW_COUNT,
                if mutate {
                    if seed % 2 == 0 { 0 } else { 1 }
                } else {
                    0
                },
            );
            let key = match seed % 5 {
                0 => 1u64,
                1 => 6u64,
                2 => 0x41u64,
                3 => (1u64 << 32) | 3,
                _ => 7u64,
            };
            c.g[A0][0] = sx(MENU);
            c.g[A1][0] = sx(start);
            c.g[A2][0] = key;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    fn init_bg_typed(c: &mut Cpu) {
        store_old_v0(c, a_debug_menu_init_background_list);
    }

    /// Leaf, no branches: ids = 0, count = 0, selected = -1 and the whole incoming pointer
    /// (including a noncanonical high 32 bits) returned in `v0`.
    #[test]
    fn debug_menu_init_background_list_boundary() {
        run(init_bg_typed, 0x0017_abc8, SEEDS, &|c, r, seed| {
            for i in 0..4 {
                put32(c, OBJ + 4 * i, r.next_u32());
            }
            let high = if seed % 2 == 0 {
                (r.next_u32() as u64) << 32
            } else {
                0
            };
            c.g[A0][0] = high | OBJ as u64;
        });
    }

    fn free_bg_typed(c: &mut Cpu) {
        store_old_v0(c, a_debug_menu_free_backgrounds);
    }

    /// Branches: null ids; count <= 0; nonnegative and negative ids; the remover vtable slot
    /// with zero/negative/positive deltas; the callee changing `self->ids` or `self->count`
    /// (reloaded at the old points); ids present and absent after the scan (free or not);
    /// `flags & 1` set and clear (delete or not).
    #[test]
    fn debug_menu_free_backgrounds_boundary() {
        run(free_bg_typed, 0x0017_abe0, SEEDS, &|c, r, seed| {
            arm(c);
            put32(c, FREE_N, 0);
            put32(c, FREE_MODE, 0);
            for i in 0..(0x100 / 4) {
                put32(c, OBJ + 4 * i, r.next_u32());
                put32(c, OBJ2 + 4 * i, r.next_u32());
                put32(c, OBJ2B + 4 * i, r.next_u32());
            }
            for i in 0..(0x400 / 4) {
                put32(c, OBJ4 + 4 * i, r.next_u32());
            }
            put32(c, GAME_GP.wrapping_sub(0x854), OBJ3);
            put32(c, OBJ3 + MGR_REMOVER_TABLE, OBJ4);
            let d = (r.next_u32() as i16 & !3) as u16;
            c.bus.write16(OBJ4 + REMOVER_SLOT_BYTES, d);
            put32(c, OBJ4 + REMOVER_SLOT_BYTES + 4, 0x0017_ac98);
            let flags = (seed & 1) as u32;
            let variant = (seed / 2) % 6;
            match variant {
                0 => {
                    put32(c, OBJ + BG_IDS, 0);
                    put32(c, OBJ + BG_COUNT, 1 + (seed % 3));
                }
                1 => {
                    put32(c, OBJ + BG_IDS, OBJ2);
                    put32(c, OBJ + BG_COUNT, 0);
                }
                2 => {
                    put32(c, OBJ + BG_IDS, OBJ2);
                    put32(c, OBJ + BG_COUNT, 0xffff_ffff);
                }
                _ => {
                    let count = 1 + (seed % 4);
                    put32(c, OBJ + BG_IDS, OBJ2);
                    put32(c, OBJ + BG_COUNT, count);
                    for i in 0..count {
                        let id = if (seed + i) % 4 == 0 {
                            0xffff_ffff
                        } else {
                            (seed * i + i + 1) & 0x7fff_ffff
                        };
                        put32(c, OBJ2 + 4 * i, id);
                    }
                }
            }
            let mode = seed % 3;
            if mode != 0 && variant >= 3 {
                put32(c, FREE_SELF, OBJ);
                put32(c, FREE_MODE, mode);
                put32(c, FREE_NEW_IDS, OBJ2B);
                put32(c, FREE_NEW_COUNT, 1);
                for i in 0..4 {
                    put32(c, OBJ2B + 4 * i, 100 + i);
                }
            }
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(flags);
        });
    }

    fn select_bg_typed(c: &mut Cpu) {
        store_old_v0(c, a_debug_menu_select_background);
    }

    /// Branches: negative (64-bit) index; index == count; index < count; negative limit;
    /// noncanonical 64-bit indices (positive with a high word, and with bit 63 set); random
    /// index and limit. The selected word is written or -1; return 1.
    #[test]
    fn debug_menu_select_background_boundary() {
        run(select_bg_typed, 0x0017_ac98, SEEDS, &|c, r, seed| {
            for i in 0..4 {
                put32(c, OBJ + 4 * i, r.next_u32());
            }
            let (limit, index) = match seed % 8 {
                0 => (0xffff_ffffu32, 0u64),
                1 => (0u32, 0u64),
                2 => (5u32, 4u64),
                3 => (5u32, 5u64),
                4 => (5u32, u64::MAX),
                5 => (5u32, (1u64 << 32) | 0),
                6 => (10u32, (1u64 << 32) | 4),
                _ => (
                    r.next_u32(),
                    (r.next_u32() as u64) | (r.next_u32() as u64) << 32,
                ),
            };
            put32(c, OBJ + BG_COUNT, limit);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = index;
        });
    }
}
