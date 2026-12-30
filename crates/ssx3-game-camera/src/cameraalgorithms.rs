//! `src/camera/cameraalgorithms.cpp` and the chase controller's algorithm factory, native
//! (`docs/plans/single-loop.md`, cluster n6, list `list-n6-camera-cameraalgorithms-1`):
//! `GameCamera_SetCollisionFlag4a4`, `GameCamera_ResetAll`,
//! `GameCamera_ResetAllChaseAlgorithms` and `ChaseCamController_SetAlgorithm` (the factory that
//! builds the chase camera algorithm of one kind and pushes it on the controller).
//!
//! The game state stays in guest RAM where the register-level code still reads it, through
//! named offsets: `SSXApp` (at `gp - 0x848`) -> `Game` (`+0x84`) -> camera manager (`+0x84`:
//! `{ int count; Camera* slot0; Camera* slot1 }`); each camera has a controller word (`+0xa8`:
//! the chase controller with its own method table at `+0x14`), two state words (`+0x460`,
//! `+0x4a4`). The chase controller (`ChaseCamController`) keeps its flags at `+0x30`, its target
//! at `+0x20`. An algorithm object has its method table at `+0x10`: slot `+0x60` takes the
//! target, slot `+0x20` activates it.
//!
//! Calls into code that is still register-level (the algorithm constructors, the allocator, the
//! bound-object accessors, the controller's push) stay `gcall`s by address, so the call logs
//! match the old bodies'. The kind table (`0x45b5c0`, 98 words of jump targets) is a Rust
//! `match`: a kind past the table or one that maps to the common tail builds no algorithm
//! (`algo == 0`), and the common tail then runs on a null object exactly as the old body did
//! (reads of the words at `0x10`, `0x60`, `0x64`, calls through them), so the same calls happen.
//!
//! Floats: the relative camera's angle (`kind - 33` times the pi/4 literal) goes through
//! [`FpuF32`] (`cvt.s.w`, `mul.s`); the controller's blend is only compared as a flag and passed
//! on in `f12`. `f12`..`f15` are set where the old body set them (the ctor arguments and the
//! blend), so the stale values the following calls see are the old ones.
//!
//! Not reproduced on purpose: cycle charges, the callee-saved register and FPR spills, the frame of
//! the old body (the bound-object buffers the callees fill are lent guest memory, `scratch::lend`)
//! and the scratch values left in registers (the stale `a1`..`a3` a callee does not take). Kinds
//! with no handler (the jump table sends them to the tail) are converted, and reach the null-object
//! tail; there is no halt.

use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{GameCamera, GameModule, with_chase};
use ssx3_game_base::replay::{is_playback, replay_state};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::view_man::{read_view_man, view_camera};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

// The algorithm constructors: `ctor(mem, ...)` returns the object.
const CTOR_DEFAULT_3: u32 = 0x0017_6d68;
const CTOR_DEFAULT_4: u32 = 0x0017_7068;
const CTOR_DEFAULT_2: u32 = 0x0017_6a68;
const CTOR_IDLE: u32 = 0x0016_16a8;
const CTOR_MID_RIGHT: u32 = 0x0016_89c8;
const CTOR_MID_LEFT: u32 = 0x0016_8cd8;
const CTOR_MANUAL: u32 = 0x0016_0438;
const CTOR_LAZY: u32 = 0x0016_82b8;
const CTOR_LOOK_BACK: u32 = 0x0016_8650;
const CTOR_MATRIX: u32 = 0x0016_0760;
const CTOR_SPOKE: u32 = 0x0017_7e50;
/// `SplineCameraAlgorithm(mem, p0*, p1*, p2*, p3*, float, float, float, float)`: the four
/// floats in `f12`..`f15`, the fourth point in `t0`.
const CTOR_SPLINE: u32 = 0x0016_1060;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs; `SSXApp` is the pointer at `gp - 0x848`.
const GAME_GP: u32 = 0x004a_30f0;
const SSX_APP: u32 = GAME_GP - 0x848;
const APP_GAME: u32 = 0x84;
/// The view manager (`Game + 0x84`, `GameViewMan`): `num_players` and `cameras[2]`.
#[cfg(test)]
const GAME_CAMERA_MAN: u32 = 0x84;
#[cfg(test)]
const CM_COUNT: u32 = 0x0;
#[cfg(test)]
const CM_SLOT0: u32 = 0x4;
/// A camera: its controller word, and two words the reset clears and sets.
#[cfg(test)]
const CAM_CHASE: u32 = 0xa8;
#[cfg(test)]
const CAM_FOLLOW_STATE: u32 = 0x460;
#[cfg(test)]
const CAM_COLLISION_FLAG: u32 = 0x4a4;
/// The chase controller's method table word and its slot with the snap method.
const CHASE_VTABLE: u32 = 0x14;
const CHASE_VT_SNAP: u32 = 0x20;
/// The camera trigger manager (a global object).
const TRIGGER_MAN: u32 = 0x004c_5830;
/// `Game + 0x28`: pointer to the camera net's replay count.
#[cfg(test)]
const GAME_NET_COUNT: u32 = 0x28;

// The chase controller (`ChaseCamController`).
const CTRL_TARGET: u32 = 0x20;
const CTRL_FLAGS: u32 = 0x30;
/// Flag bit 1: the new algorithm takes over at once (blend 1.0).
const CTRL_FLAG_CUT: u32 = 0x2;

// The `ctx` handed to the factory (a camera trigger action): the bound object at `+0x8` and the
// four spline floats.
const CTX_BOUND: u32 = 0x8;
const CTX_SPLINE_F15: u32 = 0x10;
const CTX_SPLINE_F13: u32 = 0x14;
const CTX_SPLINE_F12: u32 = 0x18;
const CTX_SPLINE_F14: u32 = 0x1c;
/// A bound object's kind word; kind 2 is a line bound.
const BOUND_KIND: u32 = 0x28;
const BOUND_KIND_LINE: u32 = 2;
/// The bounded algorithm remembers the `ctx` it was made from.
const BOUNDED_CTX: u32 = 0x80;

// An algorithm object: its method table, the target method and the activate method.
const ALGO_VTABLE: u32 = 0x10;
const ALGO_VT_SET_TARGET: u32 = 0x60;
const ALGO_VT_ACTIVATE: u32 = 0x20;

/// The jump table's extent: kinds `0..KIND_COUNT` have a table entry.
const KIND_COUNT: u32 = 0x62;
/// The allocation flags of every algorithm block.
const ALLOC_FLAGS: u32 = 0x2000_0000;
/// `.lit4` floats (`gp - off`): pi/4, then the four fixed relative angles.
const LIT_QUARTER_PI: u32 = 0x6cd4;
/// Kind 94 + i uses the literal at `gp - (0x6cd0 - 4 * i)`.
const LIT_RELATIVE_FIXED: u32 = 0x6cd0;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The sign-extended halfword at `a`, as a 32-bit value (a `this` adjustment).
fn rd16s(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// `Game + 0x84`: the view manager (`GameViewMan`).
fn camera_manager(c: &mut Cpu) -> u32 {
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app + APP_GAME);
    c.read_object::<GameModule, _>(game, |g| g.view_man)
}

/// `GameCamera + 0xa8`: the chase controller.
fn camera_chase(c: &mut Cpu, cam: u32) -> u32 {
    c.read_object::<GameCamera, _>(cam, |g| g.chase_controller)
}

/// Call the snap method of the chase controller `chase` (slot `+0x20` of its table at `+0x14`,
/// `this` adjusted).
fn snap_chase(c: &mut Cpu, chase: u32) -> R<()> {
    let vt = rd32(c, chase + CHASE_VTABLE);
    let delta = rd16s(c, vt + CHASE_VT_SNAP);
    let func = rd32(c, vt + CHASE_VT_SNAP + 4);
    gcall(c, func, [chase.wrapping_add(delta)])?;
    Ok(())
}

// --- The camera manager's resets. --------------------------------------------------------------

/// `void GameCamera_SetCollisionFlag4a4(void)` (0x15dac0, `cCamera_invalidateSafePosition`): set
/// the collision flag word of the first camera to 1.
pub fn game_camera_set_collision_flag4a4(c: &mut Cpu) {
    let man = camera_manager(c);
    let cam = view_camera(c, man, 0);
    c.object::<GameCamera>(cam).safe_position_invalid = 1;
}

/// `void GameCamera_ResetAll(void)` (0x15db58, `cCamera_onRestart`): reset the trigger manager,
/// then each camera slot: the first always, the second when the manager counts two or more. A
/// slot's chase controller goes to its defaults and is snapped, its follow state is cleared
/// and (first slot only) its collision flag is set.
pub fn game_camera_reset_all(c: &mut Cpu) -> R<()> {
    crate::triggeralgorithms::call_camera_trigger_man_reset_active(c, TRIGGER_MAN)?;
    crate::cameratriggerman_4::call_camera_trigger_man_update_triggers_mask2(c, TRIGGER_MAN)?;
    let man = camera_manager(c);
    // The resets and snaps never touch the view manager: each slot is read once.
    let (count, cameras) = read_view_man(c, man, |v| (v.num_players as i32, v.cameras));
    let cam = cameras[0];
    let chase = camera_chase(c, cam);
    crate::camera::call_chase_cam_reset_to_default(c, chase)?;
    let chase = camera_chase(c, cam);
    snap_chase(c, chase)?;
    c.object::<GameCamera>(cam).last_ground_move = 0;
    c.object::<GameCamera>(cam).safe_position_invalid = 1;
    if count < 2 {
        return Ok(());
    }
    let cam = cameras[1];
    let chase = camera_chase(c, cam);
    crate::camera::call_chase_cam_reset_to_default(c, chase)?;
    let chase = camera_chase(c, cam);
    snap_chase(c, chase)?;
    c.object::<GameCamera>(cam).last_ground_move = 0;
    Ok(())
}

/// `void GameCamera_ResetAllChaseAlgorithms(void)` (0x15dae0, `cCamera_snapChaseControllers`):
/// snap the chase controller of slot 0, and of slot 1 when the manager counts two or more.
pub fn game_camera_reset_all_chase_algorithms(c: &mut Cpu) -> R<()> {
    let man = camera_manager(c);
    let (count, cameras) = read_view_man(c, man, |v| (v.num_players as i32, v.cameras));
    let chase = camera_chase(c, cameras[0]);
    snap_chase(c, chase)?;
    if count >= 2 {
        let cam = cameras[1];
        let chase = camera_chase(c, cam);
        snap_chase(c, chase)?;
    }
    Ok(())
}

// --- The chase controller's algorithm factory. -------------------------------------------------

/// `EA_MemAllocNamed(size, name, 0x20000000, 0)`; the name is the string at `0x460000 - back`.
fn alloc_block(c: &mut Cpu, size: u32, back: u32) -> R<u32> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        size,
        0x46_0000u32.wrapping_sub(back),
        ALLOC_FLAGS,
        0,
    )
}

/// The common shape: allocate, run the constructor on the block.
fn build_simple(c: &mut Cpu, size: u32, back: u32, ctor: u32) -> R<u32> {
    let mem = alloc_block(c, size, back)?;
    gcall(c, ctor, [mem])
}

/// `DirectionChaseAlgorithm(mem, dir)`, `dir` 0..8 (kinds 18..25).
fn build_direction(c: &mut Cpu, dir: u32) -> R<u32> {
    const BACK: [u32; 8] = [
        0x4c30, 0x4c08, 0x4be0, 0x4bb8, 0x4b90, 0x4b68, 0x4b40, 0x4b18,
    ];
    let mem = alloc_block(c, 0x3a0, BACK[dir as usize])?;
    crate::cameratriggerfactory_4::call_direction_ne_chase_camera_algorithm_ctor(c, mem, dir)
}

/// `RelativeChaseAlgorithm(mem, angle)` (the angle also left in `f12`), then the kind is stored
/// in the object (kinds 33..40 and 94..97).
fn build_relative_tail(c: &mut Cpu, mem: u32, kind: u32, angle: u32) -> R<u32> {
    let algo = crate::camera::call_relative_chase_camera_algorithm_ctor(c, mem, angle)?;
    with_chase(c, algo, |a| a.algorithm_type = kind as i32);
    Ok(algo)
}

/// Kinds 33..40: a relative camera at `(kind - 33) * pi/4`.
fn build_relative_step(c: &mut Cpu, kind: u32) -> R<u32> {
    let quarter = FpuF32(rd32(c, GAME_GP - LIT_QUARTER_PI));
    let angle = FpuF32::from_i32(kind.wrapping_sub(33) as i32) * quarter;
    let mem = alloc_block(c, 0x3c0, 0x4aa8)?;
    c.f[12] = angle.0;
    build_relative_tail(c, mem, kind, angle.0)
}

/// Kinds 94..97: a relative camera at a fixed angle (a `.lit4` word).
fn build_relative_fixed(c: &mut Cpu, kind: u32) -> R<u32> {
    let mem = alloc_block(c, 0x3c0, 0x4aa8)?;
    let lit = LIT_RELATIVE_FIXED - 4 * (kind - 94);
    let angle = rd32(c, GAME_GP - lit);
    c.f[12] = angle;
    build_relative_tail(c, mem, kind, angle)
}

/// Kind 91: the superpipe camera when the camera net is not busy and the context's bound is a
/// line; otherwise the bounded camera, which keeps the context.
fn build_superpipe_or_bounded(c: &mut Cpu, ctx: u32) -> R<u32> {
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app + APP_GAME);
    let net = c.read_object::<GameModule, _>(game, |g| g.replay);
    let busy = is_playback(replay_state(c, net));
    if !busy {
        let bound = rd32(c, ctx + CTX_BOUND);
        if rd32(c, bound + BOUND_KIND) == BOUND_KIND_LINE {
            let mem = alloc_block(c, 0x3b0, 0x4db0)?;
            // The line's start and end points, filled and read through pointers: lent memory.
            return lend(c, 0x20, |c, buf| -> R<u32> {
                crate::cameratriggerman_3::call_camera_line_bound_world_start(c, buf, bound)?;
                crate::cameratriggerman_3::call_camera_line_bound_world_end(c, buf + 0x10, bound)?;
                crate::cameratriggerfactory_5::call_superpipe_chase_camera_algorithm_ctor(
                    c,
                    mem,
                    buf,
                    buf + 0x10,
                )
            });
        }
    }
    let mem = alloc_block(c, 0x90, 0x4d88)?;
    let algo = crate::cameratriggerfactory::call_bounded_camera_algorithm_ctor(c, mem)?;
    wr32(c, algo + BOUNDED_CTX, ctx);
    Ok(algo)
}

/// Kind 92: the spline camera: four points of the bound (`GetWorldPoint(&p, bound, i)`) and
/// four floats of the context.
fn build_spline(c: &mut Cpu, ctx: u32) -> R<u32> {
    let bound = rd32(c, ctx + CTX_BOUND);
    let mem = alloc_block(c, 0x3d0, 0x4d68)?;
    // The four points, filled and read through pointers: lent guest memory.
    lend(c, 0x40, |c, buf| -> R<u32> {
        for i in 0..4 {
            crate::cameratriggerman_4::call_camera_bound_obj_get_world_point(
                c,
                buf + 0x10 * i,
                bound,
                i,
            )?;
        }
        c.f[15] = rd32(c, ctx + CTX_SPLINE_F15);
        c.f[12] = rd32(c, ctx + CTX_SPLINE_F12);
        c.f[13] = rd32(c, ctx + CTX_SPLINE_F13);
        c.f[14] = rd32(c, ctx + CTX_SPLINE_F14);
        c.g[T0][0] = sx(buf + 0x30);
        gcall(c, CTOR_SPLINE, [mem, buf, buf + 0x10, buf + 0x20])
    })
}

/// The algorithm of `kind` (the table at `0x45b5c0`), or 0 for the kinds that map to the tail.
fn build_algorithm(c: &mut Cpu, ctrl: u32, kind: u32, ctx: u32) -> R<u32> {
    if kind >= KIND_COUNT {
        return Ok(0);
    }
    match kind {
        1 | 62 => build_simple(c, 0x390, 0x4d00, CTOR_DEFAULT_4),
        2 | 60 => build_simple(c, 0x390, 0x4d28, CTOR_DEFAULT_2),
        7 => build_simple(c, 0x390, 0x4cd8, CTOR_IDLE),
        9 => build_simple(c, 0x390, 0x4cb8, CTOR_MID_RIGHT),
        10 => build_simple(c, 0x390, 0x4c90, CTOR_MID_LEFT),
        11 => build_simple(c, 0x390, 0x4c70, CTOR_MANUAL),
        13 => build_simple(c, 0x390, 0x4c50, CTOR_LAZY),
        18..=25 => build_direction(c, kind - 18),
        32 => build_simple(c, 0x390, 0x4af0, CTOR_LOOK_BACK),
        33..=40 => build_relative_step(c, kind),
        41 => build_simple(c, 0x3a0, 0x4ac8, CTOR_MATRIX),
        66 => build_simple(c, 0x3a0, 0x4a88, CTOR_SPOKE),
        // No algorithm.
        67 => Ok(0),
        68 => {
            let mem = alloc_block(c, 0x3b0, 0x4a68)?;
            let target = rd32(c, ctrl + CTRL_TARGET);
            crate::cameratriggerfactory_13::call_post_race_1_chase_camera_algorithm_ctor(
                c, mem, target,
            )
        }
        91 => build_superpipe_or_bounded(c, ctx),
        92 => build_spline(c, ctx),
        94..=97 => build_relative_fixed(c, kind),
        // The jump table's other entries, and the kinds it sends straight to the tail.
        69..=73 | 75..=90 | 93 => Ok(0),
        // The table's default entry: the third default camera.
        _ => build_simple(c, 0x390, 0x4d50, CTOR_DEFAULT_3),
    }
}

/// `void ChaseCamController_SetAlgorithm(Controller* self, int kind, Ctx* ctx, float blend)`
/// (0x15d078, `createChaseAlgorithmBlend`): build the chase camera algorithm of `kind`, give it
/// the controller's target, push it on the controller with the blend (1.0 if the controller's
/// cut flag is set) and activate it.
pub fn chase_cam_controller_set_algorithm(
    c: &mut Cpu,
    ctrl: u32,
    kind: u32,
    ctx: u32,
    blend: FpuF32,
) -> R<()> {
    let flags = rd32(c, ctrl + CTRL_FLAGS);
    let blend = if flags & CTRL_FLAG_CUT != 0 {
        FpuF32::ONE
    } else {
        blend
    };
    let algo = build_algorithm(c, ctrl, kind, ctx)?;
    // `algo->setTarget(ctrl->target)`.
    let vt = rd32(c, algo + ALGO_VTABLE);
    let target = rd32(c, ctrl + CTRL_TARGET);
    let delta = rd16s(c, vt + ALGO_VT_SET_TARGET);
    let func = rd32(c, vt + ALGO_VT_SET_TARGET + 4);
    gcall(c, func, [algo.wrapping_add(delta), target])?;
    // `ctrl->push(algo, blend)`.
    crate::camera::call_chase_cam_controller_push_algorithm(c, ctrl, algo, blend.0)?;
    // `algo->activate()`.
    let vt = rd32(c, algo + ALGO_VTABLE);
    let delta = rd16s(c, vt + ALGO_VT_ACTIVATE);
    let func = rd32(c, vt + ALGO_VT_ACTIVATE + 4);
    gcall(c, func, [algo.wrapping_add(delta)])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// [`done`] for a function without a result: put the caller's return address back (nothing if a
/// callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_game_camera_set_collision_flag4a4(c: &mut Cpu) {
    adapt(c, e_game_camera_set_collision_flag4a4)
}

fn e_game_camera_set_collision_flag4a4(c: &mut Cpu, _: &Args) -> Done {
    game_camera_set_collision_flag4a4(c);
    Ok(Out::VOID)
}

fn a_game_camera_reset_all(c: &mut Cpu) {
    adapt(c, e_game_camera_reset_all)
}

fn e_game_camera_reset_all(c: &mut Cpu, _: &Args) -> Done {
    game_camera_reset_all(c)?;
    Ok(Out::VOID)
}

fn a_game_camera_reset_all_chase_algorithms(c: &mut Cpu) {
    adapt(c, e_game_camera_reset_all_chase_algorithms)
}

fn e_game_camera_reset_all_chase_algorithms(c: &mut Cpu, _: &Args) -> Done {
    game_camera_reset_all_chase_algorithms(c)?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_set_algorithm(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_set_algorithm)
}

fn e_chase_cam_controller_set_algorithm(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_set_algorithm(c, a.w(0), a.w(1), a.w(2), a.f(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// GameCamera_ResetAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_camera_reset_all(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015db58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_camera_reset_all)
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
        let ra = c.g[RA][0];
        let r = game_camera_reset_all(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_SetAlgorithm called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_cam_controller_set_algorithm(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015d078;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_cam_controller_set_algorithm)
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
        let r = chase_cam_controller_set_algorithm(c, x0, x1, x2, ssx3_game_base::ps2f::FpuF32(f0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_dac0,
        a_game_camera_set_collision_flag4a4,
        "GameCamera_SetCollisionFlag4a4",
    ),
    (0x0015_db58, a_game_camera_reset_all, "GameCamera_ResetAll"),
    (
        0x0015_d078,
        a_chase_cam_controller_set_algorithm,
        "ChaseCamController_SetAlgorithm",
    ),
    (
        0x0015_dae0,
        a_game_camera_reset_all_chase_algorithms,
        "GameCamera_ResetAllChaseAlgorithms",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image};
    use ssx3_game_base::replay::adopt_replay;

    /// The gate word of the fakes.
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0xca12_0001;
    /// The block the faked allocator hands out (its method table is set up by the fixture).
    const NEWMEM: u32 = DATA + 0x4000;
    /// The controller, the context, the bound object, the camera net.
    const CTRL: u32 = DATA + 0x100;
    const CTX: u32 = DATA + 0x200;
    const BOUND: u32 = DATA + 0x300;
    /// The camera net is a replay: its 0x688 bytes are kept clear of the other fixtures.
    const NET: u32 = DATA + 0x1000;
    /// `SSXApp`, `Game`, the camera manager and two cameras (0x800 apart), their chase
    /// controllers and method tables.
    const APP: u32 = DATA + 0x6000;
    const GAME: u32 = DATA + 0x6100;
    const MAN: u32 = DATA + 0x6200;
    const CAMS: u32 = DATA + 0x8000;
    const CHASES: u32 = DATA + 0x7000;
    const VTABLES: u32 = DATA + 0x7800;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Boundary run: a scrambled machine at `entry` (the dispatcher needs `pc`), the game's
    /// image (the jump table and the literal pool), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0xca12_0000 ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    answer($c, v);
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
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| NEWMEM;
        fake_trigger_reset s02 OVERRIDE_0016C968 f_0016c968__generated |c| 0;
        fake_trigger_mask s02 OVERRIDE_0016D1B8 f_0016d1b8__generated |c| 0;
        fake_reset_default s01 OVERRIDE_00162170 f_00162170__generated |c| 0;
        fake_push s01 OVERRIDE_00161E58 f_00161e58__generated |c| 0;
        fake_line_start s02 OVERRIDE_00170240 f_00170240__generated |c| 0;
        fake_line_end s02 OVERRIDE_001707B0 f_001707b0__generated |c| 0;
        fake_world_point s02 OVERRIDE_00170D20 f_00170d20__generated |c| 0;
        fake_ctor_default3 s02 OVERRIDE_00176D68 f_00176d68__generated |c| c.g[A0][0] as u32;
        fake_ctor_default4 s02 OVERRIDE_00177068 f_00177068__generated |c| c.g[A0][0] as u32;
        fake_ctor_default2 s02 OVERRIDE_00176A68 f_00176a68__generated |c| c.g[A0][0] as u32;
        fake_ctor_idle s01 OVERRIDE_001616A8 f_001616a8__generated |c| c.g[A0][0] as u32;
        fake_ctor_mid_right s02 OVERRIDE_001689C8 f_001689c8__generated |c| c.g[A0][0] as u32;
        fake_ctor_mid_left s02 OVERRIDE_00168CD8 f_00168cd8__generated |c| c.g[A0][0] as u32;
        fake_ctor_manual s01 OVERRIDE_00160438 f_00160438__generated |c| c.g[A0][0] as u32;
        fake_ctor_lazy s02 OVERRIDE_001682B8 f_001682b8__generated |c| c.g[A0][0] as u32;
        fake_ctor_direction s02 OVERRIDE_001774C0 f_001774c0__generated |c| c.g[A0][0] as u32;
        fake_ctor_look_back s02 OVERRIDE_00168650 f_00168650__generated |c| c.g[A0][0] as u32;
        fake_ctor_matrix s01 OVERRIDE_00160760 f_00160760__generated |c| c.g[A0][0] as u32;
        fake_ctor_relative s01 OVERRIDE_00160B70 f_00160b70__generated |c| c.g[A0][0] as u32;
        fake_ctor_spoke s02 OVERRIDE_00177E50 f_00177e50__generated |c| c.g[A0][0] as u32;
        fake_ctor_post_race s02 OVERRIDE_001789E8 f_001789e8__generated |c| c.g[A0][0] as u32;
        fake_ctor_bounded s02 OVERRIDE_00174190 f_00174190__generated |c| c.g[A0][0] as u32;
        fake_ctor_superpipe s02 OVERRIDE_00178520 f_00178520__generated |c| c.g[A0][0] as u32;
        fake_ctor_spline s01 OVERRIDE_00161060 f_00161060__generated |c| c.g[A0][0] as u32;
    }

    /// A method table at `vt` with `{delta, FAKE + 0x10 * n}` at slot `off`.
    fn slot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, n: u32) {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * n);
    }

    /// The path `SSXApp -> Game -> camera manager`, with `count` cameras' worth (slot words
    /// always set), each camera with a chase controller whose snap method is a fake and the
    /// words the reset writes holding random values.
    fn camera_chain(c: &mut Cpu, r: &mut Rng, count: u32) {
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_CAMERA_MAN, MAN);
        put32(c, MAN + CM_COUNT, count);
        for k in 0..2u32 {
            let cam = CAMS + 0x800 * k;
            let chase = CHASES + 0x40 * k;
            let vt = VTABLES + 0x40 * k;
            put32(c, MAN + CM_SLOT0 + 4 * k, cam);
            put32(c, cam + CAM_CHASE, chase);
            put32(c, chase + CHASE_VTABLE, vt);
            slot(c, r, vt, CHASE_VT_SNAP, k);
            let junk = r.next_u32();
            put32(c, cam + CAM_FOLLOW_STATE, junk);
            let junk = r.next_u32();
            put32(c, cam + CAM_COLLISION_FLAG, junk);
        }
        // Half the seeds: the view manager is a live typed object with wrong bytes behind it.
        if r.next_u32() % 2 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, MAN);
        }
    }

    #[test]
    fn game_camera_set_collision_flag4a4_boundary() {
        run(
            a_game_camera_set_collision_flag4a4,
            0x0015_dac0,
            60,
            &|c, r, _| camera_chain(c, r, 2),
        );
    }

    /// One camera, two, three and a negative count (below two: only the first slot); every
    /// slot's state words start random.
    #[test]
    fn game_camera_reset_all_boundary() {
        run(a_game_camera_reset_all, 0x0015_db58, 80, &|c, r, _| {
            let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            camera_chain(c, r, count);
        });
    }

    #[test]
    fn game_camera_reset_all_chase_algorithms_boundary() {
        run(
            a_game_camera_reset_all_chase_algorithms,
            0x0015_dae0,
            80,
            &|c, r, _| {
                let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
                camera_chain(c, r, count);
            },
        );
    }

    /// Every kind 0..99 (the whole table, the kinds past it, the kinds that reach the tail with
    /// no algorithm: there the tail reads and calls through the words at 0x10, 0x60, 0x64 of
    /// address 0, all zero) with the controller's cut flag set and clear, any blend. Kind 91
    /// takes every path (busy, idle with a line bound, idle with another bound); kind 92 reads
    /// four spline floats; the algorithm block of the faked allocator has a method table whose
    /// slots 0x60 and 0x20 are fakes.
    #[test]
    fn chase_cam_controller_set_algorithm_boundary() {
        run(
            a_chase_cam_controller_set_algorithm,
            0x0015_d078,
            400,
            &|c, r, seed| {
                let kind = seed % 100;
                put32(c, CTRL + CTRL_FLAGS, pick(r, &[0, 2, 1, 3, 0xffff_fffe]));
                put32(c, CTRL + CTRL_TARGET, DATA + 0x500);
                put32(c, CTX + CTX_BOUND, BOUND);
                for off in [
                    CTX_SPLINE_F12,
                    CTX_SPLINE_F13,
                    CTX_SPLINE_F14,
                    CTX_SPLINE_F15,
                ] {
                    let v = r.edge_f32();
                    put32(c, CTX + off, v);
                }
                put32(c, BOUND + BOUND_KIND, pick(r, &[2, 2, 0, 1, 3]));
                put32(c, SSX_APP, APP);
                put32(c, APP + APP_GAME, GAME);
                put32(c, GAME + GAME_NET_COUNT, NET);
                put32(c, NET, pick(r, &[0, 0, 3, 9, 10, 25, 0xffff_ffff]));
                let vt = DATA + 0x4800;
                put32(c, NEWMEM + ALGO_VTABLE, vt);
                slot(c, r, vt, ALGO_VT_SET_TARGET, 0);
                slot(c, r, vt, ALGO_VT_ACTIVATE, 1);
                c.f[12] = match r.next_u32() % 3 {
                    0 => 0x3f80_0000,
                    1 => 0x3e80_0000,
                    _ => r.edge_f32(),
                };
                args(c, &[CTRL, kind, CTX]);
                // Half the seeds adopt the net after its last raw write.
                if seed % 2 == 1 {
                    adopt_replay(c, NET);
                }
            },
        );
    }
}
