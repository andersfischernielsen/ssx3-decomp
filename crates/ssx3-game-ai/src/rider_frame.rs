//! The rider's per-frame steps: pose, attached effects, race progress, surface
//! effects, lighting and shadow. A puppet rider (replay or script control)
//! skips its own animation and race bookkeeping.

use crate::abi::arg64;
use crate::guest_calls::{R, answer, call};
use crate::ps2f::FpuF32;
use crate::rider_accessors::rider_hips_position;
use ssx3_ee_rt::{
    Cpu,
    cpu::{
        reg::{A0, A1, A2, A3, GP, T0, V0, V1},
        sx,
    },
    funcs::GuestFn,
};
use ssx3_game_base::race::{GameModule, read_rider, with_rider};
use ssx3_game_base::scratch::lend;

/// Rider_UpdateAttachedFX called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_attached_fx(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00120e88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_update_attached_fx)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, ssx3_ee_rt::cpu::sx(x0), update_attached_fx);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_RefreshPose called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_refresh_pose(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00120ed8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_refresh_pose)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, ssx3_ee_rt::cpu::sx(x0), refresh_pose);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_FindNearbyLights called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_find_nearby_lights(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00122088;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_find_nearby_lights)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let gp = c.g[GP][0] as u32;
        adapt(c, ssx3_ee_rt::cpu::sx(x0), |c, rider| {
            find_nearby_lights(c, gp, rider)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_RenderAttachedFX called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_render_attached_fx(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00122638;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_render_attached_fx)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, ssx3_ee_rt::cpu::sx(x0), render_attached_fx);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_0e88,
        rider_update_attached_fx,
        "Rider_UpdateAttachedFX",
    ),
    (0x0012_0ed8, rider_refresh_pose, "Rider_RefreshPose"),
    (0x0012_1700, rider_update_animation, "Rider_UpdateAnimation"),
    (0x0012_1728, rider_update_pose, "Rider_UpdatePose"),
    (0x0012_17f8, rider_update_model, "Rider_UpdateModel"),
    (0x0012_1818, rider_update_progress, "Rider_UpdateProgress"),
    (
        0x0012_18d0,
        rider_update_surface_fx,
        "Rider_UpdateSurfaceFX",
    ),
    (
        0x0012_2088,
        rider_find_nearby_lights,
        "Rider_FindNearbyLights",
    ),
    (0x0012_25c0, rider_prepare_lighting, "Rider_PrepareLighting"),
    (0x0012_25f0, rider_render_shadow, "Rider_RenderShadow"),
    (
        0x0012_2638,
        rider_render_attached_fx,
        "Rider_RenderAttachedFX",
    ),
    (
        0x0012_2658,
        rider_clear_nearby_lights,
        "Rider_ClearNearbyLights",
    ),
];

const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
const TICK_ANIMATION: u32 = 0x0011_eb60;
const UPDATE_SKELETON: u32 = 0x0011_eb98;
const UPDATE_RACE_PROGRESS: u32 = 0x0011_2338;
const UPDATE_AI_PATH_PROGRESS: u32 = 0x0011_25c0;
const METRIX_UPDATE: u32 = 0x0011_7c28;
const UPDATE_FOCUS_BOX: u32 = 0x0012_0e30;
const BUILD_LIGHT_SET: u32 = 0x0012_20d8;
const DRAW_SHADOW: u32 = 0x0012_2898;
const CHECK_RACE_FINISH: u32 = 0x0012_5228;
const EMPTY_PROGRESS_HOOK: u32 = 0x0012_5ad0;
const FIND_LOGICAL_SECTION: u32 = 0x0022_e0e0;
const BOLT_ON_FX_UPDATE: u32 = 0x002e_cf78;
const WORLD_PAINTER_UPDATE_VIEW: u32 = 0x002e_d490;
const ATTACHED_FX_UPDATE: u32 = 0x002f_1a08;
const ATTACHED_FX_RENDER: u32 = 0x002f_2088;
const FIND_STRONGEST_LIGHTS: u32 = 0x002f_5b68;
const SCRIPT_ON_OBJECT_TRIGGER: u32 = 0x0030_a060;
const BUILD_BONE_MATRICES: u32 = 0x0031_03f0;
const FX_TRAIL_RESET: u32 = 0x0039_2d18;
const MEM_SET: u32 = 0x003e_6448;

// Rider fields not named by the typed rider, and addresses handed to callees.
/// The base subobject with the vtable, which virtual callees get.
const VBASE: u32 = 0x6c0;
const LIGHTS: u32 = 0x794;
const TRIGGER_VOLUME: u32 = 0x9e0;
const ATTACHED_OBJECT: u32 = 0xa30;
const TRIGGER_SOURCE: u32 = 0xa60;

const LIGHT_COUNT: u32 = 8;
/// The memory `find_nearby_lights` lends the light search: the hips position at `+0`, the
/// answers at `+0x10`.
const LIGHTS_LENT: u32 = 0x30;
const LIGHTS_SCRATCH: u32 = 0x10;
/// The handler's `cPlayerLights` (`FX_TRAIL_RESET` is `cPlayerLights::Clear`, misnamed).
const OWNER_POWER_UP_TRAIL: u32 = ssx3_game_base::lighting::HANDLER_PLAYER_LIGHTS;

const OBJECT_TRIGGER: u32 = 0xc;
const TRIGGER_VPTR: u32 = 0xc;
/// Vtable slots.
const ON_TRIGGER: u32 = 0x140;
const GET_INDEX: u32 = 0x38;

// Globals below and above gp.
const APP_GP: u32 = 0x848;
const NO_HEIGHT_GP: u32 = 0x7910;
const SCRIPT_MAN_GP: u32 = 0xce8;

const APP_GAME_MODULE: u32 = 0x84;

/// Whether the rider is a puppet (`mIsInNIS`), as the sign-extended word.
fn is_puppet(c: &mut Cpu, rider: u32) -> u64 {
    read_rider(c, rider, |r| r.is_in_nis) as i64 as u64
}

/// Run `body` on `object` (the whole register `a0`).
fn adapt(c: &mut Cpu, object: u64, body: impl FnOnce(&mut Cpu, u64) -> R<u64>) {
    answer(c, |c| body(c, object));
}

/// The function in a vtable slot and the adjusted `this` it takes.
fn virtual_method(c: &mut Cpu, object: u32, vptr: u32, slot: u32) -> (u32, u64) {
    let entry = (c.lw(object.wrapping_add(vptr)) as u32).wrapping_add(slot);
    let delta = c.lh(entry) as u32;
    let target = c.lw(entry.wrapping_add(4)) as u32;
    (target, sx(object.wrapping_add(delta)))
}

fn game_module(c: &mut Cpu, gp: u32) -> u32 {
    let app = c.lw(gp.wrapping_sub(APP_GP)) as u32;
    c.lw(app.wrapping_add(APP_GAME_MODULE)) as u32
}

/// Update the attached emitters, then the bolt-on effects.
fn update_attached_fx(c: &mut Cpu, rider: u64) -> R<u64> {
    let at = rider as u32;
    let fx = sx(read_rider(c, at, |r| r.attached_emitter_fx));
    call(c, ATTACHED_FX_UPDATE, &[(A0, fx)])?;
    let fx = sx(read_rider(c, at, |r| r.bolt_on_fx));
    call(c, BOLT_ON_FX_UPDATE, &[(A0, fx)])
}

fn rider_update_attached_fx(c: &mut Cpu) {
    adapt(c, arg64(c, 0), update_attached_fx);
}

/// Rebuild the world matrix and, unless the rider is a puppet, advance the
/// animation by one whole step and pose the skeleton.
fn refresh_pose(c: &mut Cpu, rider: u64) -> R<u64> {
    let at = rider as u32;
    call(c, BUILD_WORLD_MATRIX, &[(A0, rider)])?;
    let puppet = is_puppet(c, at);
    if puppet != 0 {
        return Ok(puppet);
    }
    c.f[12] = FpuF32::ONE.0;
    call(c, TICK_ANIMATION, &[(A0, rider), (V0, puppet)])?;
    call(c, UPDATE_SKELETON, &[(A0, rider)])
}

fn rider_refresh_pose(c: &mut Cpu) {
    adapt(c, arg64(c, 0), refresh_pose);
}

/// Advance the animation by the rider's time scale, unless it is a puppet.
fn update_animation(c: &mut Cpu, rider: u64) -> R<u64> {
    let at = rider as u32;
    let puppet = is_puppet(c, at);
    if puppet != 0 {
        return Ok(puppet);
    }
    c.f[12] = read_rider(c, at, |r| r.time_scale.to_bits());
    call(c, TICK_ANIMATION, &[(A0, rider), (V0, puppet)])
}

fn rider_update_animation(c: &mut Cpu) {
    adapt(c, arg64(c, 0), update_animation);
}

/// Pose the skeleton, unless the rider is a puppet.
fn update_pose(c: &mut Cpu, rider: u64) -> R<u64> {
    let at = rider as u32;
    let puppet = is_puppet(c, at);
    if puppet != 0 {
        return Ok(puppet);
    }
    call(c, UPDATE_SKELETON, &[(A0, rider), (V0, puppet)])
}

fn rider_update_pose(c: &mut Cpu) {
    adapt(c, arg64(c, 0), update_pose);
}

/// Build the bone matrices of the rider's model.
fn update_model(c: &mut Cpu, rider: u64) -> R<u64> {
    let at = rider as u32;
    let model = sx(read_rider(c, at, |r| r.anim_model));
    call(c, BUILD_BONE_MATRICES, &[(A0, model)])
}

fn rider_update_model(c: &mut Cpu) {
    adapt(c, arg64(c, 0), update_model);
}

/// Fire the trigger of the object the rider is attached to (its own handler,
/// else the script manager's), then update race progress, the metrics and the
/// focus box. The focus box update sets no `v0` when the rider has no box, so
/// the result is then the previous callee's.
fn update_progress(c: &mut Cpu, gp: u32, rider: u64) -> R<u64> {
    let at = rider as u32;
    let object = c.lw(at.wrapping_add(ATTACHED_OBJECT)) as u32;
    if object != 0 {
        let trigger = c.lw(object.wrapping_add(OBJECT_TRIGGER)) as u32;
        let (target, this) = if trigger != 0 {
            virtual_method(c, trigger, TRIGGER_VPTR, ON_TRIGGER)
        } else {
            let script_man = c.lw(gp.wrapping_add(SCRIPT_MAN_GP));
            (SCRIPT_ON_OBJECT_TRIGGER, script_man)
        };
        let args = [
            (A0, this),
            (A1, sx(at.wrapping_add(TRIGGER_SOURCE))),
            (A2, sx(at.wrapping_add(TRIGGER_VOLUME))),
            (A3, sx(at.wrapping_add(VBASE))),
            (T0, sx(trigger)),
        ];
        call(c, target, &args)?;
    }
    call(c, EMPTY_PROGRESS_HOOK, &[(A0, rider)])?;
    let puppet = is_puppet(c, at);
    c.g[V0][0] = puppet;
    if puppet == 0 {
        call(c, UPDATE_RACE_PROGRESS, &[(A0, rider)])?;
    }
    call(c, UPDATE_AI_PATH_PROGRESS, &[(A0, rider)])?;
    call(c, CHECK_RACE_FINISH, &[(A0, rider)])?;
    let puppet = is_puppet(c, at);
    c.g[V1][0] = puppet;
    if puppet == 0 {
        let metrix = sx(read_rider(c, at, |r| r.metrix));
        call(c, METRIX_UPDATE, &[(A0, metrix)])?;
    }
    call(c, UPDATE_FOCUS_BOX, &[(A0, rider)])
}

fn rider_update_progress(c: &mut Cpu) {
    let gp = c.g[GP][0] as u32;
    adapt(c, arg64(c, 0), |c, rider| update_progress(c, gp, rider));
}

/// Look up the material under the rider, move the world painter's view for
/// this rider to the ground contact and reset the power-up trail.
fn update_surface_fx(c: &mut Cpu, gp: u32, rider: u64) -> R<u64> {
    let at = rider as u32;
    const NO_POLY: u64 = u64::MAX;
    let poly = read_rider(c, at, |r| r.ground_poly_id);
    if sx(poly) != NO_POLY {
        // The lookup takes only the low byte of the id.
        let id = poly as u8 as u64;
        let module = game_module(c, gp);
        let sections = c.read_object::<GameModule, _>(module, |g| g.section_man);
        let sections = sx(sections);
        let material = call(c, FIND_LOGICAL_SECTION, &[(A0, sections), (A1, id)])?;
        with_rider(c, at, |r| r.ground_material = material as u32 as i32);
    }
    let base = at.wrapping_add(VBASE);
    let (get_index, this) = virtual_method(c, base, 0, GET_INDEX);
    let index = call(c, get_index, &[(A0, this), (A1, sx(base))])?;
    let (x, y) = read_rider(c, at, |r| {
        (
            r.ground_contact_point[0].to_bits(),
            r.ground_contact_point[1].to_bits(),
        )
    });
    c.f[12] = x;
    c.f[13] = y;
    c.f[14] = c.bus.read32(gp.wrapping_sub(NO_HEIGHT_GP));
    call(c, WORLD_PAINTER_UPDATE_VIEW, &[(A0, index)])?;
    let owner = sx(read_rider(c, at, |r| r.rider_handler));
    let trail = if owner == 0 {
        0
    } else {
        sx((owner as u32).wrapping_add(OWNER_POWER_UP_TRAIL))
    };
    // The trail reset has no result: the answer is the owner, not the painter's.
    call(c, FX_TRAIL_RESET, &[(A0, trail), (V0, owner)])
}

fn rider_update_surface_fx(c: &mut Cpu) {
    let gp = c.g[GP][0] as u32;
    adapt(c, arg64(c, 0), |c, rider| update_surface_fx(c, gp, rider));
}

/// Find the strongest world lights around the rider's hips. The callee reads
/// the position from lent memory and writes the eight light pointers after it; they are then
/// the rider's typed `active_lights`.
fn find_nearby_lights(c: &mut Cpu, gp: u32, rider: u64) -> R<u64> {
    let at = rider as u32;
    let hips = rider_hips_position(c, at);
    lend(c, LIGHTS_LENT, |c, lent| {
        c.bus.write128(lent, hips.to_bits());
        let position = sx(lent);
        let found = lent.wrapping_add(LIGHTS_SCRATCH);
        let app = c.lw(gp.wrapping_sub(APP_GP));
        let module = c.lw((app as u32).wrapping_add(APP_GAME_MODULE));
        let lights = sx(c.read_object::<GameModule, _>(module as u32, |g| g.world_light_man));
        let overlap = read_rider(c, at, |r| r.overlap_list);
        let args = [
            (A0, lights),
            (A1, position),
            (A2, sx(overlap)),
            (A3, sx(found)),
            (T0, LIGHT_COUNT as u64),
            // The answer when no light reaches the rider: the search then sets no result.
            (V0, module),
            (V1, app),
        ];
        let answer = call(c, FIND_STRONGEST_LIGHTS, &args)?;
        let lights: [u32; LIGHT_COUNT as usize] =
            std::array::from_fn(|i| c.bus.read32(found.wrapping_add(4 * i as u32)));
        with_rider(c, at, |r| r.active_lights = lights);
        Ok(answer)
    })
}

fn rider_find_nearby_lights(c: &mut Cpu) {
    let gp = c.g[GP][0] as u32;
    adapt(c, arg64(c, 0), |c, rider| find_nearby_lights(c, gp, rider));
}

/// Build the light set of a rider that is lit. Always answers 1.
fn prepare_lighting(c: &mut Cpu, rider: u64) -> R<u64> {
    let at = rider as u32;
    let flag = read_rider(c, at, |r| r.is_on_screen) as i64 as u64;
    if flag != 0 {
        call(c, BUILD_LIGHT_SET, &[(A0, rider), (V0, flag)])?;
    }
    Ok(1)
}

fn rider_prepare_lighting(c: &mut Cpu) {
    adapt(c, arg64(c, 0), prepare_lighting);
}

/// Draw the shadow of a rider that casts one.
fn render_shadow(c: &mut Cpu, rider: u64) -> R<u64> {
    let at = rider as u32;
    let flag = read_rider(c, at, |r| r.is_on_screen) as i64 as u64;
    if flag == 0 {
        return Ok(flag);
    }
    call(c, DRAW_SHADOW, &[(A0, rider), (V0, flag)])
}

fn rider_render_shadow(c: &mut Cpu) {
    adapt(c, arg64(c, 0), render_shadow);
}

/// Draw the attached emitters.
fn render_attached_fx(c: &mut Cpu, rider: u64) -> R<u64> {
    let at = rider as u32;
    let fx = sx(read_rider(c, at, |r| r.attached_emitter_fx));
    call(c, ATTACHED_FX_RENDER, &[(A0, fx)])
}

fn rider_render_attached_fx(c: &mut Cpu) {
    adapt(c, arg64(c, 0), render_attached_fx);
}

/// Forget the lights found around the rider.
fn clear_nearby_lights(c: &mut Cpu, rider: u64) -> R<u64> {
    let at = rider as u32;
    let args = [
        (A0, sx(at.wrapping_add(LIGHTS))),
        (A1, 0),
        (A2, 4 * LIGHT_COUNT as u64),
    ];
    // The clear is a bulk write into the rider's `active_lights`.
    c.lend_span(at.wrapping_add(LIGHTS), 4 * LIGHT_COUNT, |c| {
        call(c, MEM_SET, &args)
    })
}

fn rider_clear_nearby_lights(c: &mut Cpu) {
    adapt(c, arg64(c, 0), clear_nearby_lights);
}

/// Scripted callees for the rider tests. A fixture lists the calls it expects;
/// each fake checks its turn, journals its arguments in RAM for the comparison
/// of the two sides, and answers, writes memory or unwinds as scripted.
#[cfg(test)]
pub(crate) mod scripted {
    use super::{FIND_STRONGEST_LIGHTS, MEM_SET};
    use crate::difftest::fakes::{self, MapFn, fall_back, hook, mix};
    use crate::difftest::{DATA, RA as CALLER, Rng, fresh};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, V0, V1};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeSet;

    const GATE: u32 = DATA + 0x6_0000;
    const OPEN: u32 = 0x5c21_97ed;
    const JOURNAL: u32 = DATA + 0x7_0000;
    const JOURNAL_ENTRY: u32 = 0x80;
    const RESULT: u32 = DATA + 0x8_0000;
    const UNWOUND: u32 = 0xdead_0000;

    /// A register that points into the stack (`sp` itself, a lent buffer) as one token: the two
    /// sides lay out their frames differently, and the typed side lowers `sp` only to lend.
    fn stack_token(v: u64) -> u64 {
        let sp = crate::difftest::SP;
        let on_stack = v == v as u32 as i32 as u64 && (sp - 0x4000..=sp).contains(&(v as u32));
        if on_stack { 0x5ac } else { v }
    }

    /// Words with both signs, for flags and for pointers passed through.
    pub const WORDS: [u32; 4] = [0, 1, 0x8000_0000, 0xffff_ffff];
    /// Results whose low half alone would mislead a 32-bit test.
    pub const ANSWERS: [u64; 4] = [0, 1 << 32, u64::MAX, 0xffff_ffff_8000_0000];

    pub fn put(c: &mut Cpu, addr: u32, value: u32) {
        c.bus.write32(addr, value);
    }

    /// `addr` in a register: sign-extended, or with noise in the upper half.
    pub fn pointer(r: &mut Rng, addr: u32) -> u64 {
        match r.next_u32() {
            n if n & 1 == 0 => addr as i32 as u64,
            n => (n as u64) << 32 | addr as u64,
        }
    }

    /// One expected call. By default it answers 64 bits of noise.
    #[derive(Clone)]
    pub struct Call {
        target: u32,
        v0: Option<u64>,
        writes: Vec<(u32, u32)>,
    }

    impl Call {
        pub fn new(target: u32) -> Self {
            Self {
                target,
                v0: Some(mix(1u64 << 40 | target as u64)),
                writes: Vec::new(),
            }
        }

        pub fn answers(mut self, v0: u64) -> Self {
            self.v0 = Some(v0);
            self
        }

        pub fn keeps_v0(mut self) -> Self {
            self.v0 = None;
            self
        }

        /// Without a result, like a callee that is `void`, when `quiet`.
        pub fn quiet_if(self, quiet: bool) -> Self {
            if quiet { self.keeps_v0() } else { self }
        }

        pub fn writes(mut self, addr: u32, value: u32) -> Self {
            self.writes.push((addr, value));
            self
        }
    }

    #[derive(Default)]
    struct Run {
        script: Vec<Call>,
        made: usize,
        /// The call, counted from 1, that unwinds; 0 for none.
        unwind_at: usize,
    }

    type Sides = [fn(&mut Cpu); 2];

    thread_local! {
        static RUN: RefCell<Run> = RefCell::default();
        static SIDES: Cell<Option<Sides>> = const { Cell::new(None) };
        static TYPED: Cell<bool> = const { Cell::new(false) };
    }

    fn callee(c: &mut Cpu, target: u32) {
        let (call, n, unwinds, last) = RUN.with(|run| {
            let mut run = run.borrow_mut();
            run.made += 1;
            let n = run.made;
            let Some(call) = run.script.get(n - 1).cloned() else {
                panic!("call {n} to {target:#x} is not in the script");
            };
            (call, n, run.unwind_at == n, run.script.len() == n)
        });
        assert_eq!(target, call.target, "target of call {n}");
        let at = JOURNAL + JOURNAL_ENTRY * n as u32;
        c.bus.write32(at, target);
        for (i, r) in [SP, A0, A1, A2, A3].into_iter().enumerate() {
            // The light search's out buffer is compared by what lands in the rider's lights
            // (the old body hands it the rider's `active_lights`, the typed one a scratch).
            let v = if target == FIND_STRONGEST_LIGHTS && r == A3 {
                0
            } else {
                stack_token(c.g[r][0])
            };
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
        for i in 0..3 {
            c.bus.write32(at + 0x30 + 4 * i, c.f[12 + i as usize]);
        }
        c.bus.write64(at + 0x40, c.g[T0][0]);
        if last {
            // What the caller answers if this callee has no result.
            c.bus.write64(at + 0x60, c.g[V0][0]);
            c.bus.write64(at + 0x68, c.g[V1][0]);
        }
        if target == FIND_STRONGEST_LIGHTS {
            let position = c.bus.read128(c.g[A1][0] as u32);
            c.bus.write128(at + 0x50, position);
        }
        if let Some(v0) = call.v0 {
            c.g[V0][0] = v0;
        }
        if unwinds {
            c.pc = UNWOUND | n as u32;
            return;
        }
        match target {
            FIND_STRONGEST_LIGHTS => {
                for i in 0..c.g[T0][0] as u32 & 0xf {
                    c.bus
                        .write32((c.g[A3][0] as u32).wrapping_add(4 * i), 0xa000_0000 | i);
                }
            }
            MEM_SET => {
                for i in 0..c.g[A2][0] as u32 & 0xff {
                    c.bus
                        .write8((c.g[A0][0] as u32).wrapping_add(i), c.g[A1][0] as u8);
                }
            }
            _ => (),
        }
        for (addr, value) in call.writes {
            c.bus.write32(addr, value);
        }
        let noise = |i: usize| mix(1u64 << 41 | (n << 8 | i) as u64);
        for (i, r) in [V1, A0, A1, A2, A3, T0].into_iter().enumerate() {
            c.g[r][0] = noise(i);
        }
        for f in [0, 12, 13, 14] {
            c.f[f] = noise(0x20 + f) as u32;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// Only the reference body of the light search still calls this one.
    fn get_hips_position(c: &mut Cpu) {
        if c.bus.read32(GATE) == OPEN {
            assert!(
                !TYPED.with(|typed| typed.get()),
                "a guest call for the hips"
            );
        }
        fall_back(c)
    }

    macro_rules! callees {
        ($($name:ident $shard:ident $slot:ident $body:ident $target:literal;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != OPEN {
                        return fall_back(c);
                    }
                    callee(c, $target)
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                hook(
                    0x0011_ff48,
                    get_hips_position);
                c.bus.write32(GATE, OPEN);
                c.hooks.miss = callee;
            }
        };
    }

    callees! {
        exit_main_state s00 OVERRIDE_001112F8 f_001112f8__generated 0x0011_12f8;
        enter_main_state s00 OVERRIDE_00111380 f_00111380__generated 0x0011_1380;
        update_race_progress s00 OVERRIDE_00112338 f_00112338__generated 0x0011_2338;
        update_ai_path_progress s00 OVERRIDE_001125C0 f_001125c0__generated 0x0011_25c0;
        metrix_update s00 OVERRIDE_00117C28 f_00117c28__generated 0x0011_7c28;
        build_world_matrix s00 OVERRIDE_0011E098 f_0011e098__generated 0x0011_e098;
        update_bounds s00 OVERRIDE_0011E150 f_0011e150__generated 0x0011_e150;
        tick_animation s00 OVERRIDE_0011EB60 f_0011eb60__generated 0x0011_eb60;
        update_skeleton s00 OVERRIDE_0011EB98 f_0011eb98__generated 0x0011_eb98;
        get_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated 0x0011_fe98;
        set_sub_state s00 OVERRIDE_0011FEC8 f_0011fec8__generated 0x0011_fec8;
        get_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated 0x0011_fee8;
        update_focus_box s00 OVERRIDE_00120E30 f_00120e30__generated 0x0012_0e30;
        build_light_set s00 OVERRIDE_001220D8 f_001220d8__generated 0x0012_20d8;
        draw_shadow s00 OVERRIDE_00122898 f_00122898__generated 0x0012_2898;
        check_race_finish s00 OVERRIDE_00125228 f_00125228__generated 0x0012_5228;
        progress_hook s00 OVERRIDE_00125AD0 f_00125ad0__generated 0x0012_5ad0;
        rider_get_index s01 OVERRIDE_00140B80 f_00140b80__generated 0x0014_0b80;
        board_press_cancel s00 OVERRIDE_00131348 f_00131348__generated 0x0013_1348;
        wipeout_update_root s01 OVERRIDE_00136F30 f_00136f30__generated 0x0013_6f30;
        wipeout_post_update_root s01 OVERRIDE_00137138 f_00137138__generated 0x0013_7138;
        wipeout_update_air s01 OVERRIDE_00137750 f_00137750__generated 0x0013_7750;
        wipeout_post_update_air s01 OVERRIDE_00137860 f_00137860__generated 0x0013_7860;
        wipeout_update_ground s01 OVERRIDE_00137D18 f_00137d18__generated 0x0013_7d18;
        wipeout_post_update_ground s01 OVERRIDE_00138640 f_00138640__generated 0x0013_8640;
        find_logical_section s05 OVERRIDE_0022E0E0 f_0022e0e0__generated 0x0022_e0e0;
        bolt_on_fx_update s09 OVERRIDE_002ECF78 f_002ecf78__generated 0x002e_cf78;
        world_painter_update_view s09 OVERRIDE_002ED490 f_002ed490__generated 0x002e_d490;
        attached_fx_update s09 OVERRIDE_002F1A08 f_002f1a08__generated 0x002f_1a08;
        attached_fx_render s09 OVERRIDE_002F2088 f_002f2088__generated 0x002f_2088;
        find_strongest_lights s09 OVERRIDE_002F5B68 f_002f5b68__generated 0x002f_5b68;
        record_cheat_input s09 OVERRIDE_002F6AC8 f_002f6ac8__generated 0x002f_6ac8;
        script_on_object_trigger s10 OVERRIDE_0030A060 f_0030a060__generated 0x0030_a060;
        build_bone_matrices s10 OVERRIDE_003103F0 f_003103f0__generated 0x0031_03f0;
        world_obj_on_trigger s12 OVERRIDE_003609F0 f_003609f0__generated 0x0036_09f0;
        fx_trail_reset s13 OVERRIDE_00392D18 f_00392d18__generated 0x0039_2d18;
        mem_set s14 OVERRIDE_003E6448 f_003e6448__generated 0x003e_6448;
    }

    /// Run one side, check that it made exactly the scripted calls and leave
    /// its results in RAM.
    fn run_side(c: &mut Cpu, side: usize) {
        let sides = SIDES.with(|s| s.get()).expect("a case is running");
        TYPED.with(|typed| typed.set(side == 1));
        sides[side](c);
        RUN.with(|run| {
            let run = run.borrow();
            if run.unwind_at == 0 {
                assert_eq!(c.pc, CALLER);
                assert_eq!(run.made, run.script.len(), "calls made");
                c.bus.write64(RESULT + 0x10, c.g[RA][0]);
            } else {
                assert_eq!(c.pc, UNWOUND | run.unwind_at as u32);
                assert_eq!(run.made, run.unwind_at, "a call ran after the unwind");
            }
        });
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, stack_token(c.g[SP][0]));
        c.bus.write32(RESULT + 0x18, c.pc);
        c.bus.write32(RESULT + 0x1c, c.f[12]);
    }

    /// An entry point: its reference body, its replacement and `seeds` fixtures.
    /// A fixture sets up the machine and returns the calls it expects.
    pub struct Entry {
        pub address: u32,
        pub old: fn(&mut Cpu),
        pub typed: fn(&mut Cpu),
        pub seeds: u32,
        pub fixture: fn(&mut Cpu, &mut Rng, u32) -> Vec<Call>,
        pub map: MapFn,
    }

    impl Entry {
        fn prepare(&self, c: &mut Cpu, seed: u32, unwind_at: usize) {
            let mut r = fakes::machine(c, seed, 0x51deu64 << 32 | self.address as u64, 0);
            c.pc = self.address;
            arm(c);
            let script = (self.fixture)(c, &mut r, seed);
            RUN.with(|run| {
                *run.borrow_mut() = Run {
                    script,
                    made: 0,
                    unwind_at,
                }
            });
        }

        fn run(&self, cases: &[(u32, usize)]) {
            assert!(!cases.is_empty());
            SIDES.with(|s| s.set(Some([self.old, self.typed])));
            fakes::boundary_mapped(
                |c| run_side(c, 1),
                cases.len() as u32,
                &|c, i| {
                    let (seed, unwind_at) = cases[i as usize];
                    self.prepare(c, seed, unwind_at);
                },
                self.map,
                &[],
            );
        }

        pub fn boundary(&self) {
            let cases: Vec<_> = (0..self.seeds).map(|seed| (seed, 0)).collect();
            self.run(&cases);
        }

        /// Unwind at every call of every distinct sequence of callees, with and without results.
        pub fn unwinds(&self) {
            let mut sequences = BTreeSet::new();
            let mut cases = Vec::new();
            for seed in 0..self.seeds {
                self.prepare(&mut fresh(), seed, 0);
                let sequence: Vec<(u32, bool)> = RUN.with(|run| {
                    let script = &run.borrow().script;
                    script.iter().map(|k| (k.target, k.v0.is_none())).collect()
                });
                let calls = sequence.len();
                if sequences.insert(sequence) {
                    cases.extend((1..=calls).map(|k| (seed, k)));
                }
            }
            self.run(&cases);
        }
    }

    /// A boundary test and an unwind test per entry.
    macro_rules! entry_tests {
        ($($boundary:ident $unwinds:ident $address:literal $shard:ident $old:ident $typed:ident
            $seeds:literal $fixture:expr;)*) => {
            $(
                #[test]
                fn $boundary() {
                    entry_tests!(@entry $address $shard $old $typed $seeds $fixture).boundary();
                }

                #[test]
                fn $unwinds() {
                    entry_tests!(@entry $address $shard $old $typed $seeds $fixture).unwinds();
                }
            )*
        };
        (@entry $address:literal $shard:ident $old:ident $typed:ident $seeds:literal $fixture:expr) => {
            $crate::rider_frame::scripted::Entry {
                address: $address,
                old: ssx3_game_base::difftest::fakes::deleted_body,
                typed: $typed,
                seeds: $seeds,
                fixture: $fixture,
                map: $crate::difftest::fakes::kernel_map,
            }
        };
    }
    pub(crate) use entry_tests;
}

#[cfg(test)]
mod tests {
    const MODULE_SECTIONS: u32 = 0x78;
    const MODULE_LIGHTS: u32 = 0x90;
    use super::scripted::{ANSWERS, Call, Entry, WORDS, entry_tests, pointer, put};
    use super::*;
    use crate::difftest::fakes::{self, FAKE, Map};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, hold_live};

    const TIME_SCALE: u32 = 0x300;
    const GROUND_POLY_ID: u32 = 0x430;
    const GROUND_CONTACT_X: u32 = 0x460;
    const GROUND_CONTACT_Y: u32 = 0x464;
    const OWNER: u32 = 0x77c;
    const MODEL: u32 = 0x780;
    const METRIX: u32 = 0x790;
    const OVERLAP_LIST: u32 = 0x860;
    const ATTACHED_FX: u32 = 0x88c;
    const BOLT_ON_FX: u32 = 0x890;
    const IS_PUPPET: u32 = 0xac4;
    const SHADOW_FLAG: u32 = 0xb18;

    const RIDER: u32 = DATA + 0x1_0000;
    const RIDER_WORDS: u32 = 0xe00 / 4;
    const APP: u32 = DATA + 0x2_0000;
    const MODULE: u32 = DATA + 0x2_1000;
    const OBJECT: u32 = DATA + 0x2_2000;
    const TRIGGER: u32 = DATA + 0x2_3000;
    const VTABLE: u32 = DATA + 0x2_4000;
    const STALE_VTABLE: u32 = DATA + 0x2_5000;
    const RIDER_MODEL: u32 = DATA + 0x2_6000;
    const BONES: u32 = DATA + 0x2_7000;

    /// The rider, half of the time in a register with a dirty upper half.
    fn rider(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, RIDER, RIDER_WORDS);
        c.g[A0][0] = pointer(r, RIDER);
    }

    fn word(seed: u32) -> u32 {
        WORDS[seed as usize % 4]
    }

    /// Point a vtable slot at `target` with a `this` adjustment.
    fn put_method(c: &mut Cpu, slot: u32, delta: i16, target: u32) {
        put(c, slot, 0x5a5a_0000 | delta as u16 as u32);
        put(c, slot + 4, target);
    }

    /// The first update replaces the bolt-on effects the second one gets.
    fn attached_fx(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        rider(c, r);
        put(c, RIDER + ATTACHED_FX, word(seed));
        vec![
            Call::new(ATTACHED_FX_UPDATE).writes(RIDER + BOLT_ON_FX, word(7 - seed)),
            Call::new(BOLT_ON_FX_UPDATE).quiet_if(seed >= 4),
        ]
    }

    /// The matrix callee flips the puppet flag, so the flag must be read after it. The last seeds
    /// have a skeleton update, then also an animation step, without a result.
    fn pose_refresh(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        rider(c, r);
        let puppet = word(seed);
        put(c, RIDER + IS_PUPPET, (puppet == 0) as u32);
        let mut calls = vec![Call::new(BUILD_WORLD_MATRIX).writes(RIDER + IS_PUPPET, puppet)];
        if puppet == 0 {
            calls.push(Call::new(TICK_ANIMATION).quiet_if(seed >= 20));
            let skeleton = Call::new(UPDATE_SKELETON).answers(ANSWERS[seed as usize / 4 % 4]);
            calls.push(skeleton.quiet_if(seed >= 16));
        }
        calls
    }

    /// One call behind a flag word: every flag with every answer, then with a callee without one.
    fn guarded(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        flag: u32,
        calls_when_set: bool,
        target: u32,
    ) -> Vec<Call> {
        rider(c, r);
        put(c, RIDER + flag, word(seed));
        if (word(seed) != 0) == calls_when_set {
            let call = Call::new(target).answers(ANSWERS[seed as usize / 4 % 4]);
            vec![call.quiet_if(seed >= 16)]
        } else {
            vec![]
        }
    }

    fn animation(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        const SCALES: [u32; 4] = [0x3f80_0000, 0x8000_0000, 1, 0xffc0_0001];
        let calls = guarded(c, r, seed, IS_PUPPET, false, TICK_ANIMATION);
        put(c, RIDER + TIME_SCALE, SCALES[seed as usize / 4 % 4]);
        calls
    }

    /// One call on a pointer field.
    fn forwarded(c: &mut Cpu, r: &mut Rng, seed: u32, field: u32, target: u32) -> Vec<Call> {
        rider(c, r);
        put(c, RIDER + field, word(seed));
        vec![Call::new(target).quiet_if(seed >= 4)]
    }

    fn clear_lights(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        rider(c, r);
        vec![Call::new(MEM_SET).quiet_if(seed >= 4)]
    }

    /// The game's own vtables with the slots used here, as (`this` adjustment, function).
    const WORLD_OBJ_VTABLE: u32 = 0x0048_f6d8;
    const WORLD_OBJ_ON_TRIGGER: (i16, u32) = (0, 0x0036_09f0);
    const RIDER_VTABLE: u32 = 0x0045_8288;
    const RIDER_GET_INDEX: (i16, u32) = (-0x6c0, 0x0014_0b80);

    /// No object, a scripted object and an object with its own trigger (a synthetic one, then the
    /// game's), with each puppet read on its own, and the last callee setting or keeping `v0`. In
    /// the last seeds every call after the hook keeps it.
    fn progress(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        rider(c, r);
        let attached = seed % 3;
        let race_puppet = [0, 0x8000_0000][seed as usize / 3 % 2];
        let metrix_puppet = [0, u32::MAX][seed as usize / 6 % 2];
        put(
            c,
            RIDER + ATTACHED_OBJECT,
            if attached == 0 { 0 } else { OBJECT },
        );
        put(
            c,
            OBJECT + OBJECT_TRIGGER,
            if attached == 2 { TRIGGER } else { 0 },
        );
        let (vtable, (delta, on_trigger)) = if seed / 12 == 1 {
            (WORLD_OBJ_VTABLE, WORLD_OBJ_ON_TRIGGER)
        } else {
            (VTABLE, (-0x24, FAKE))
        };
        let quiet = seed >= 24;
        put(c, TRIGGER + TRIGGER_VPTR, vtable);
        put_method(c, vtable + ON_TRIGGER, delta, on_trigger);
        put(c, GAME_GP + SCRIPT_MAN_GP, 0x8765_0000);
        put(c, RIDER + IS_PUPPET, (race_puppet == 0) as u32);
        let mut calls = match attached {
            0 => vec![],
            1 => vec![Call::new(SCRIPT_ON_OBJECT_TRIGGER)],
            _ => vec![Call::new(on_trigger)],
        };
        calls.push(Call::new(EMPTY_PROGRESS_HOOK).writes(RIDER + IS_PUPPET, race_puppet));
        if race_puppet == 0 {
            calls.push(Call::new(UPDATE_RACE_PROGRESS).quiet_if(quiet));
        }
        calls.push(Call::new(UPDATE_AI_PATH_PROGRESS).quiet_if(quiet));
        calls.push(
            Call::new(CHECK_RACE_FINISH)
                .quiet_if(quiet)
                .writes(RIDER + IS_PUPPET, metrix_puppet)
                .writes(RIDER + METRIX, 0x9000_0010),
        );
        if metrix_puppet == 0 {
            calls.push(Call::new(METRIX_UPDATE).quiet_if(quiet));
        }
        let focus = Call::new(UPDATE_FOCUS_BOX);
        calls.push(focus.quiet_if(quiet || seed < 12));
        calls
    }

    /// Ids at -1 and beside it, and one whose low byte alone is -1. Each callee
    /// replaces what the next step reads: the vtable, the contact, the owner. The trail reset has
    /// a result in the first seeds only: the game's own has none.
    fn surface_fx(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        const IDS: [u32; 5] = [u32::MAX, 0, 0xff, 0xffff_fffe, 0x8000_0180];
        // The third owner's trail lies past the sign bit, the fourth one itself.
        const OWNERS: [u32; 4] = [0, DATA, 0x7fff_ffff, 0x9000_0000];
        // The game's word and two that no constant in the code could stand for.
        const NO_HEIGHTS: [u32; 3] = [0xc7c3_4f80, 0x42c8_0000, 0xffc0_0001];
        rider(c, r);
        let id = IDS[seed as usize % 5];
        put(c, RIDER + GROUND_POLY_ID, id);
        put(c, GAME_GP - APP_GP, APP);
        put(c, APP + APP_GAME_MODULE, MODULE);
        put(c, MODULE + MODULE_SECTIONS, word(seed));
        put(c, GAME_GP - NO_HEIGHT_GP, NO_HEIGHTS[seed as usize % 3]);
        let (vtable, (delta, get_index)) = if seed >= 40 {
            (RIDER_VTABLE, RIDER_GET_INDEX)
        } else {
            (VTABLE, (0x34, FAKE))
        };
        put_method(c, vtable + GET_INDEX, delta, get_index);
        put_method(c, STALE_VTABLE + GET_INDEX, 0x44, FAKE + 0x10);
        let mut calls = vec![];
        if id == u32::MAX {
            put(c, RIDER + VBASE, vtable);
        } else {
            put(c, RIDER + VBASE, STALE_VTABLE);
            calls.push(Call::new(FIND_LOGICAL_SECTION).writes(RIDER + VBASE, vtable));
        }
        calls.push(
            Call::new(get_index)
                .answers(ANSWERS[seed as usize % 4])
                .writes(RIDER + GROUND_CONTACT_X, 0xffc0_0001)
                .writes(RIDER + GROUND_CONTACT_Y, 0x4120_0000),
        );
        calls.push(
            Call::new(WORLD_PAINTER_UPDATE_VIEW)
                .writes(RIDER + OWNER, OWNERS[seed as usize / 5 % 4]),
        );
        calls.push(Call::new(FX_TRAIL_RESET).quiet_if(seed >= 20));
        calls
    }

    fn lights(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        const HIPS_BONE: u32 = 0x89c;
        const MODEL_BONES: u32 = 0x2c;
        rider(c, r);
        // The skeleton is a typed array: a block of 64 bones, the hips bone inside it.
        fill(c, r, BONES - 0x40, 0x40 + 64 * 32);
        c.note_block(BONES, 64 * 32);
        put(c, RIDER + MODEL, RIDER_MODEL);
        put(c, RIDER_MODEL + MODEL_BONES, BONES);
        put(c, RIDER + HIPS_BONE, [0, 3, 31, 63][seed as usize % 4]);
        put(c, RIDER + OVERLAP_LIST, word(seed));
        put(c, GAME_GP - APP_GP, APP);
        put(c, APP + APP_GAME_MODULE, MODULE);
        put(c, MODULE + MODULE_LIGHTS, word(7 - seed));
        // Half the seeds: the rider typed, as in a race.
        if (seed / 2) % 2 == 1 {
            hold_live::<ssx3_game_base::race::Rider>(c, RIDER);
        }
        // Without a light in reach the search has no result.
        vec![Call::new(FIND_STRONGEST_LIGHTS).quiet_if(seed >= 4)]
    }

    entry_tests! {
        update_attached_fx_boundary update_attached_fx_unwinds
            0x0012_0e88 s00 f_00120e88__generated rider_update_attached_fx 8 attached_fx;
        refresh_pose_boundary refresh_pose_unwinds
            0x0012_0ed8 s00 f_00120ed8__generated rider_refresh_pose 24 pose_refresh;
        update_animation_boundary update_animation_unwinds
            0x0012_1700 s00 f_00121700__generated rider_update_animation 20 animation;
        update_pose_boundary update_pose_unwinds
            0x0012_1728 s00 f_00121728__generated rider_update_pose 20
            |c, r, seed| guarded(c, r, seed, IS_PUPPET, false, UPDATE_SKELETON);
        update_model_boundary update_model_unwinds
            0x0012_17f8 s00 f_001217f8__generated rider_update_model 8
            |c, r, seed| forwarded(c, r, seed, MODEL, BUILD_BONE_MATRICES);
        update_progress_boundary update_progress_unwinds
            0x0012_1818 s00 f_00121818__generated rider_update_progress 36 progress;
        update_surface_fx_boundary update_surface_fx_unwinds
            0x0012_18d0 s00 f_001218d0__generated rider_update_surface_fx 60 surface_fx;
        prepare_lighting_boundary prepare_lighting_unwinds
            0x0012_25c0 s00 f_001225c0__generated rider_prepare_lighting 20
            |c, r, seed| guarded(c, r, seed, SHADOW_FLAG, true, BUILD_LIGHT_SET);
        render_shadow_boundary render_shadow_unwinds
            0x0012_25f0 s00 f_001225f0__generated rider_render_shadow 20
            |c, r, seed| guarded(c, r, seed, SHADOW_FLAG, true, DRAW_SHADOW);
        render_attached_fx_boundary render_attached_fx_unwinds
            0x0012_2638 s00 f_00122638__generated rider_render_attached_fx 8
            |c, r, seed| forwarded(c, r, seed, ATTACHED_FX, ATTACHED_FX_RENDER);
        clear_nearby_lights_boundary clear_nearby_lights_unwinds
            0x0012_2658 s00 f_00122658__generated rider_clear_nearby_lights 8 clear_lights;
    }

    /// The reference body fetches the hips position with a guest call that the
    /// replacement does not make; the light search's out pointer (the rider's lights, a scratch
    /// on the typed side) is compared by the words that land in the rider.
    fn without_hips_call(c: &mut Cpu, row: &[u64; 7]) -> Map {
        const GET_HIPS_POSITION: u64 = 0x0011_ff48;
        if row[0] == GET_HIPS_POSITION {
            Map::Drop(0)
        } else if row[0] == FIND_STRONGEST_LIGHTS as u64 {
            Map::As([row[0], row[1], row[2], row[3], 0x5757_0000, row[5], row[6]])
        } else {
            fakes::kernel_map(c, row)
        }
    }

    const FIND_NEARBY_LIGHTS: Entry = Entry {
        address: 0x0012_2088,
        old: ssx3_game_base::difftest::fakes::deleted_body,
        typed: rider_find_nearby_lights,
        seeds: 8,
        fixture: lights,
        map: without_hips_call,
    };

    #[test]
    fn find_nearby_lights_boundary() {
        FIND_NEARBY_LIGHTS.boundary();
    }

    #[test]
    fn find_nearby_lights_unwinds() {
        FIND_NEARBY_LIGHTS.unwinds();
    }
}
