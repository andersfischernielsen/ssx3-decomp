//! `src/main/game.cpp` (section manager, game module, bezier passes and lens/fog rendering),
//! native (`docs/plans/single-loop.md`, cluster n24, list `list-n24-main-game-1`): the bezier
//! patch renderer and pass setup, the section-manager constructor/destructor, event-switch and
//! sky/queue helpers, and the fog-particle and lens-flare render passes.
//!
//! The game module, section manager, renderer and camera objects, the section/event tables and
//! the shared `.lit4` table stay in guest RAM where the register-level code still reads them,
//! through the named offsets below. Calls into code that is still register-level stay
//! `call_full` / `gcall` / `gvcall` by address, so the call logs match the old bodies' (whole
//! 64-bit argument lanes are forwarded where the old bodies forward them).
//!
//! Floats: `GameModule_DrawBezierPatch` and `GameModule_BeginBezierPass` keep the old FPU
//! operation order through [`FpuF32`], the bezier pass's VU0 `mul` through [`VuF32`] (all four
//! lanes of the view-matrix translation quad scaled by `-1.0`); every value that reaches guest
//! memory is bit-exact. No other function here does float arithmetic.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the levels and halfwords `GameModule_DrawBezierPatch` lends its virtual draw call,
//! `scratch::lend`), stale argument registers for callees that ignore them, VU0/FPU scratch register
//! leftovers (the `f12`/`f13` lanes the old bodies leave at their calls are set), and incidental
//! `v0` leftovers of void functions (the adapters leave the last callee's `v0` as the old bodies
//! do, except where a result is written explicitly). Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{Unwound, gcall, gvcall, typed_vcall};
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::fog::read_fog_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::lens::with_lens_views;
use ssx3_game_base::race::GameModule;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SECTION_MAN_INIT: u32 = 0x0022_cd40;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const SECTION_MAN_IS_EVENT_LOADED: u32 = 0x0022_d278;
const SECTION_MAN_REQUEST_ACTIVATE: u32 = 0x0022_d478;
const SECTION_MAN_PUSH_FREE_NODE: u32 = 0x0022_e288;
const GAME_MODULE_REQUEST_STATE: u32 = 0x0023_1250;
const GAME_MODULE_REQUEST_OVERLAY_STATE: u32 = 0x0023_1278;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const TRACK_INFO_PTR: u32 = 0x0014_4bc0;
const SECTION_SELECT_PEAK_LIGHTING: u32 = 0x0022_e180;
const FOG_PARTICLE_FINISH: u32 = 0x002d_bf98;
const LENS_CLEAR_SOURCES: u32 = 0x002e_2f98;
const LENS_ADD_SOURCES: u32 = 0x002e_2ff8;
const LENS_RENDER: u32 = 0x002e_30d0;

// --- Guest data and object layouts. ------------------------------------------------------------

/// `gp + 0x1158`: the camera.
const GP_CAMERA: u32 = 0x1158;
/// `gp - 0x854`: the renderer; its vtable pointer is at `+0x10d8`.
const GP_RENDERER: u32 = 0x854;
const RENDERER_VTABLE: u32 = 0x10d8;
/// The camera's vtable pointer is at `+0x4`; slots 0x40, 0x48 and 0x88.
const CAMERA_VTABLE: u32 = 0x4;
const CAMERA_SLOT_NEAR: u32 = 0x40 / 8;
const CAMERA_SLOT_FAR: u32 = 0x48 / 8;
const CAMERA_SLOT_BEGIN: u32 = 0x88 / 8;
/// The renderer's vtable slot 0x118 (the view matrix).
const RENDERER_SLOT_VIEW_MATRIX: u32 = 0x118 / 8;

/// The section/event global tables and their record fields.
const SECTION_TABLE: u32 = 0x0044_2168;
const SECTION_WORLD: u32 = 0x4;
const SECTION_STATE: u32 = 0x8;
const SECTION_STRIDE: u32 = 0x10;
const EVENT_TABLE: u32 = 0x0044_2488;
const EVENT_STRIDE: u32 = 0x28;
const EVENT_SECTION: u32 = 0x10;

/// `SectionMan` fields.
const SM_SKY_PENDING: u32 = 0x1a8;
const SM_SKY: u32 = 0x1ac;
const SM_NODE_COUNT: u32 = 0x1a0;
const SM_NODE_HEAD: u32 = 0x19c;
const SM_GAME: u32 = 0x1b0;
const SM_SWITCH: u32 = 0x1b4;
const SM_SWITCH_EVENT: u32 = 0x1b8;
const SM_LOCATION: u32 = 0x1bc;
const SM_READY: u32 = 0x1c0;
const SM_PENDING_OBJECT: u32 = 0x1cc;

/// `GameModule` fields.
#[cfg(test)]
const GM_FOG_MAN: u32 = 0x18;
#[cfg(test)]
const FOG_MAN_VTABLE: u32 = 0x4;
const FOG_SLOT_RENDER: u32 = 0x10 / 8;
#[cfg(test)]
const GM_LENS_FX: u32 = 0x1c;
/// Lens FX: the "rendering" flag around the render.
#[cfg(test)]
const LENS_FX_RENDERING: u32 = 0x6494;
/// World: fog volume lists (kind 0 at +0x78b4/+0x78b8, kind 2 at +0x7abc/+0x7ac0).
const WORLD_FOG_LISTS: [(u32, u32, u32); 2] = [(0x78b4, 0x78b8, 0), (0x7abc, 0x7ac0, 2)];
/// World: lens-flare source lists (kind 0 at +0x7bc0/+0x7bc4, kind 2 at +0x7fc4/+0x7fc8).
const WORLD_SOURCES: [(u32, u32, u32); 2] = [(0x7bc0, 0x7bc4, 0), (0x7fc4, 0x7fc8, 2)];

/// The context `GameModule_BeginBezierPass` fills: camera, eye position, depth fit, near/far.
const CTX_CAMERA: u32 = 0x0;
const CTX_EYE: u32 = 0x10;
const CTX_DEPTH_K: u32 = 0x20;
const CTX_DEPTH_C: u32 = 0x24;
const CTX_NEAR: u32 = 0x28;
const CTX_FAR: u32 = 0x2c;
/// The view-matrix translation quad offset.
const MATRIX_TRANSLATION: u32 = 0x30;

/// `D_00535C08` (the location slot written by `SectionMan_BeginEventSwitch`).
const D_LOCATION: u32 = 0x0053_5c08;
/// `D_004A11B8` = `gp - 0x1f38` (the preload flag).
const GP_PRELOAD_FLAG: u32 = 0x1f38;
/// `D_004A28A8` = `gp - 0x848` (the race manager).
const GP_RACE_MANAGER: u32 = 0x848;

/// The bezier patch's table of byte levels at `gp - 0x6e0`.
const GP_BEZIER_TABLE: u32 = 0x6e0;
/// The bezier patch's virtual draw slot.
const PATCH_VTABLE: u32 = 4;
const PATCH_DRAW_FN: u32 = 0xac;
const PATCH_DRAW_DELTA: u32 = 0xa8;

/// The interface vtable is at `iface+0xc`, slot 1 at `vt+8/+0xc`.
const IFACE_VTABLE: u32 = 0x0c;
const IFACE_VSLOT: u32 = 1;
const IFACE_SLOT_FN: u32 = 0x0c;
/// The race object's vtable is at `+0xcc`, slot 5 at `vt+0x28/+0x2c`.
const RACE_OBJECT_VTABLE: u32 = 0xcc;
const RACE_OBJECT_SLOT: u32 = 0x28 / 8;

/// The guest memory the patch lends its draw call: the levels at `+0..+3` and the halfwords at
/// `+0x10..+0x17` (the old frame's offsets).
const PATCH_LENT: u32 = 0x20;

const NEG_ONE: VuF32 = VuF32(0xbf80_0000);
/// The limits of the patch levels, 1 and 3.
const BEZIER_NEAR: FpuF32 = FpuF32(0x3f80_0000);
const BEZIER_FAR: FpuF32 = FpuF32(0x4040_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

fn quad(lanes: [u32; 4]) -> u128 {
    lanes[0] as u128
        | (lanes[1] as u128) << 32
        | (lanes[2] as u128) << 64
        | (lanes[3] as u128) << 96
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`); answer `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// What `GameModule_BeginBezierPass` works out for the patches of one pass.
pub(crate) struct BezierPass {
    /// The camera pointer as `lw` leaves it.
    pub(crate) camera: u64,
    eye: [FpuF32; 3],
    depth_k: FpuF32,
    depth_c: FpuF32,
    near: FpuF32,
    far: FpuF32,
}

impl BezierPass {
    fn load(c: &mut Cpu, ctx: u32) -> BezierPass {
        let mut float = |at: u32| rdf(c, ctx.wrapping_add(at));
        let eye = [float(CTX_EYE), float(CTX_EYE + 4), float(CTX_EYE + 8)];
        let (depth_k, depth_c) = (float(CTX_DEPTH_K), float(CTX_DEPTH_C));
        let (near, far) = (float(CTX_NEAR), float(CTX_FAR));
        BezierPass {
            camera: c.lw(ctx.wrapping_add(CTX_CAMERA)),
            eye,
            depth_k,
            depth_c,
            near,
            far,
        }
    }
}

// --- GameModule_DrawBezierPatch (0x22c410). ----------------------------------------------------

/// `void GameModule_DrawBezierPatch(Context* context, Record* record, int list)` (0x22c410):
/// draw one patch of a pass. Each of its four edges gets a level from the squared distances of
/// the edge's two corners (+0x170..+0x19c) to the pass's eye, `depth_c + depth_k * (d_a + d_b)`,
/// kept between the pass's near and far. The byte table at `gp - 0x6e0` turns the levels into
/// the four bytes the manager's draw method takes, beside the record's halfwords at
/// +0x1a0 and +0x1a2.
pub fn game_module_draw_bezier_patch(c: &mut Cpu, context: u32, record: u64, list: u64) -> R<()> {
    let pass = BezierPass::load(c, context);
    draw_bezier_patch(c, &pass, record, list)
}

/// [`game_module_draw_bezier_patch`] for a pass the caller owns.
pub(crate) fn draw_bezier_patch(c: &mut Cpu, pass: &BezierPass, record: u64, list: u64) -> R<()> {
    let at = record as u32;
    let [cx, cy, cz] = pass.eye;
    let lod_min = pass.near;
    let mut level01 = lod_min;
    let ax = rdf(c, at.wrapping_add(0x170));
    let ay = rdf(c, at.wrapping_add(0x174));
    let dx0 = cx - ax;
    let dy0 = cy - ay;
    let az = rdf(c, at.wrapping_add(0x178));
    let bx = rdf(c, at.wrapping_add(0x17c));
    let by = rdf(c, at.wrapping_add(0x180));
    let dz0 = cz - az;
    let dx0sq = dx0 * dx0;
    let bz = rdf(c, at.wrapping_add(0x184));
    let dy0sq = dy0 * dy0;
    let ex = rdf(c, at.wrapping_add(0x188));
    let dx1 = cx - bx;
    let ey = rdf(c, at.wrapping_add(0x18c));
    let dy1 = cy - by;
    let ez = rdf(c, at.wrapping_add(0x190));
    let dz0sq = dz0 * dz0;
    let gx = rdf(c, at.wrapping_add(0x194));
    let dz1 = cz - bz;
    let gy = rdf(c, at.wrapping_add(0x198));
    let dy1sq = dy1 * dy1;
    let gz = rdf(c, at.wrapping_add(0x19c));
    let dx1sq = dx1 * dx1;
    let k = pass.depth_k;
    let dx2 = cx - ex;
    let bias = pass.depth_c;
    let dy2 = cy - ey;
    let lod_max = pass.far;
    let dz1sq = dz1 * dz1;
    let dz2 = cz - ez;
    let dx2sq = dx2 * dx2;
    let dy2sq = dy2 * dy2;
    let dx3 = cx - gx;
    let dy3 = cy - gy;
    let d1xy = dx1sq + dy1sq;
    let dz2sq = dz2 * dz2;
    let d0xy = dx0sq + dy0sq;
    let dy3sq = dy3 * dy3;
    let dz3 = cz - gz;
    let dx3sq = dx3 * dx3;
    let d0 = d0xy + dz0sq;
    let d1 = d1xy + dz1sq;
    let d2xy = dx2sq + dy2sq;
    let d3xy = dx3sq + dy3sq;
    let dz3sq = dz3 * dz3;
    let s01 = d0 + d1;
    let d2 = d2xy + dz2sq;
    let d3 = d3xy + dz3sq;
    let s01k = k * s01;
    let s02 = d0 + d2;
    let s13 = d1 + d3;
    let s23 = d2 + d3;
    let e01 = bias + s01k;
    let s13k = k * s13;
    let s23k = k * s23;
    let s02k = k * s02;
    let in01 = lod_min.le(e01);
    let e13 = bias + s13k;
    let e23 = bias + s23k;
    let e02 = bias + s02k;
    if in01 {
        level01 = e01.min(lod_max);
    }
    let in23 = lod_min.le(e23);
    let lvl01 = level01;
    let mut level23 = lod_min;
    if in23 {
        level23 = e23.min(lod_max);
    }
    let in02 = lod_min.le(e02);
    let lvl23 = level23;
    let mut level02 = lod_min;
    if in02 {
        level02 = e02.min(lod_max);
    }
    let in13 = lod_min.le(e13);
    let lvl02 = level02;
    let mut level13 = lod_min;
    if in13 {
        level13 = e13.min(lod_max);
    }

    let lvl01_i = lvl01.to_i32();
    let lvl23_i = lvl23.to_i32();
    let lvl02_i = lvl02.to_i32();
    let level13_i = level13.to_i32();
    let gp = c.g[GP][0] as u32;
    let table = gp.wrapping_sub(GP_BEZIER_TABLE);
    let t3 = c.lh(at.wrapping_add(0x1a0));
    let t2 = c.lh(at.wrapping_add(0x1a2));
    let byte01 = c.lbu(table.wrapping_add(lvl01_i as u32));
    let byte23 = c.lbu(table.wrapping_add(lvl23_i as u32));
    let byte13 = c.lbu(table.wrapping_add(level13_i as u32));
    let byte02 = c.lbu(table.wrapping_add(lvl02_i as u32));

    lend(c, PATCH_LENT, |c, buf| {
        c.sw(buf.wrapping_add(0x10), t3);
        c.sb(buf, byte01);
        c.sb(buf.wrapping_add(1), byte23);
        c.sb(buf.wrapping_add(3), byte13);
        c.sw(buf.wrapping_add(0x14), t2);
        c.sb(buf.wrapping_add(2), byte02);

        let obj_lw = pass.camera;
        let obj = obj_lw as u32;
        let vt = c.lw(obj.wrapping_add(PATCH_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(PATCH_DRAW_DELTA));
        let target = c.lw(vt.wrapping_add(PATCH_DRAW_FN)) as u32;
        let this = sx(obj.wrapping_add(delta as u32));
        // The old body leaves the scratch FPU registers f12 (gy) and f13 (dz1^2) live.
        c.f[12] = gy.0;
        c.f[13] = dz1sq.0;
        call_full(
            c,
            target,
            [
                this,
                record,
                sx(buf),
                sx(buf.wrapping_add(0x10)),
                list,
                obj_lw,
                t2,
                t3,
            ],
        )?;
        Ok(())
    })
}

// --- SectionMan_ctor (0x22cce8). ---------------------------------------------------------------

/// `SectionMan* SectionMan_ctor(SectionMan* self, void* game)` (0x22cce8): remember the game
/// object at +0x1b0, initialise the section tables and return `self` (whole 64-bit register).
pub fn section_man_ctor(c: &mut Cpu, this: u64, game: u64) -> R<u64> {
    c.sw((this as u32).wrapping_add(SM_GAME), game);
    call_full(c, SECTION_MAN_INIT, [this, game, 0, 0, 0, 0, 0, 0])?;
    Ok(this)
}

// --- SectionMan_dtor (0x22cd18). ---------------------------------------------------------------

/// `void SectionMan_dtor(SectionMan* self, int flags)` (0x22cd18): free `self` when bit 0 of
/// `flags` is set.
pub fn section_man_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let bit = flags & 1;
    if bit == 0 {
        return Ok(());
    }
    call_full(c, OPERATOR_DELETE, [this, bit, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- SectionMan_IsEventReady (0x22d390). -------------------------------------------------------

/// `bool SectionMan_IsEventReady(SectionMan* self, int event)` (0x22d390): true when the event
/// is loaded and the ready flag at +0x1c0 is nonzero. `a1` (the event id) travels on to
/// `SectionMan_IsEventLoaded`.
pub fn section_man_is_event_ready(c: &mut Cpu, this: u64, event: u64) -> R<u32> {
    let loaded = call_full(
        c,
        SECTION_MAN_IS_EVENT_LOADED,
        [this, event, 0, 0, 0, 0, 0, 0],
    )?;
    if loaded == 0 {
        return Ok(0);
    }
    let ready = c.lw((this as u32).wrapping_add(SM_READY));
    Ok((0u64 < ready) as u32)
}

// --- SectionMan_StartEventSwitch (0x22d640). ---------------------------------------------------

/// `void SectionMan_StartEventSwitch(SectionMan* self, uint event)` (0x22d640): when `event` is
/// nonzero, arm the event switch (when none is pending) and leave `v0 = 1`; on `event == 0`
/// `v0` is left untouched.
pub fn section_man_start_event_switch(c: &mut Cpu, this: u32, event: u64) -> Option<u32> {
    if event == 0 {
        return None;
    }
    let pending = c.lw(this.wrapping_add(SM_SWITCH));
    if pending == 0 {
        c.sw(this.wrapping_add(SM_SWITCH_EVENT), event);
        c.sw(this.wrapping_add(SM_SWITCH), 1);
    }
    Some(1)
}

// --- SectionMan_RequestSky (0x22de58). ---------------------------------------------------------

/// `void SectionMan_RequestSky(SectionMan* self, uint sky)` (0x22de58): when the requested sky
/// (+0x1ac) differs, store it, request activation and set the pending flag (+0x1a8 = 1).
/// Answers the old sky word (sign-extended) when unchanged, 1 otherwise.
pub fn section_man_request_sky(c: &mut Cpu, this: u64, sky: u64) -> R<u64> {
    let this_lo = this as u32;
    let old = c.lw(this_lo.wrapping_add(SM_SKY));
    if old == sky {
        return Ok(old);
    }
    c.sw(this_lo.wrapping_add(SM_SKY), sky);
    call_full(
        c,
        SECTION_MAN_REQUEST_ACTIVATE,
        [this, sky, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this_lo.wrapping_add(SM_SKY_PENDING), 1);
    Ok(1)
}

// --- SectionMan_BeginEventSwitch (0x22df50). ---------------------------------------------------

/// `void SectionMan_BeginEventSwitch(SectionMan* self)` (0x22df50): request game state 0xb with
/// the preload flag, publish the location and set the preload flag, call the interface's
/// virtual slot 1, then request overlay state 0xa.
pub fn section_man_begin_event_switch(c: &mut Cpu, this: u32) -> R<()> {
    let game = c.lw(this.wrapping_add(SM_GAME));
    call_full(c, GAME_MODULE_REQUEST_STATE, [game, 0xb, 0, 1, 0, 0, 0, 0])?;
    let be = call_full(c, BE_LIBRARY_GET_INSTANCE, [0; 8])?;
    let iface = call_full(c, BE_LIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let iface_lo = iface as u32;
    let location = c.lw(this.wrapping_add(SM_LOCATION));
    let one = 1u64;
    c.sw(D_LOCATION, location);
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_sub(GP_PRELOAD_FLAG), one);
    let vt = c.lw(iface_lo.wrapping_add(IFACE_VTABLE)) as u32;
    let fn_loaded = c.lw(vt.wrapping_add(IFACE_SLOT_FN));
    gvcall(c, iface_lo, IFACE_VTABLE, IFACE_VSLOT, &[fn_loaded as u32])?;
    let game = c.lw(this.wrapping_add(SM_GAME));
    call_full(
        c,
        GAME_MODULE_REQUEST_OVERLAY_STATE,
        [game, 0xa, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- SectionMan_FinishEventSwitch (0x22dff0). --------------------------------------------------

/// `void SectionMan_FinishEventSwitch(SectionMan* self)` (0x22dff0): select peak lighting from
/// the track's first word, drop the pending object (+0x1cc) and its virtual slot 5 with `3` when
/// present, then request game state 0xa with zero flags.
pub fn section_man_finish_event_switch(c: &mut Cpu, this: u64) -> R<()> {
    let this_lo = this as u32;
    let be = call_full(c, BE_LIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let iface = call_full(c, BE_LIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let track = call_full(c, TRACK_INFO_PTR, [iface, 0, 0, 0, 0, 0, 0, 0])?;
    let track_id = c.lw(track as u32);
    call_full(
        c,
        SECTION_SELECT_PEAK_LIGHTING,
        [this, track_id, 0, 0, 0, 0, 0, 0],
    )?;
    let pending = c.lw(this_lo.wrapping_add(SM_PENDING_OBJECT));
    if pending != 0 {
        c.sw(this_lo.wrapping_add(SM_PENDING_OBJECT), 0);
        let gp = c.g[GP][0] as u32;
        let manager = c.lw(gp.wrapping_sub(GP_RACE_MANAGER)) as u32;
        let record = c.lw(manager.wrapping_add(0x84)) as u32;
        let obj = c.read_object::<GameModule, _>(record, |g| g.ai);
        gvcall(c, obj, RACE_OBJECT_VTABLE, RACE_OBJECT_SLOT, &[3])?;
    }
    let game = c.lw(this_lo.wrapping_add(SM_GAME));
    call_full(c, GAME_MODULE_REQUEST_STATE, [game, 0xa, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- SectionMan_IsSectionLoaded (0x22e078). ----------------------------------------------------

/// `bool SectionMan_IsSectionLoaded(int index)` (0x22e078): true when the state word (`+8`) of
/// section record `index` (0x442168 + index*16) is 1 or 2.
pub fn section_man_is_section_loaded(c: &mut Cpu, index: u32) -> u32 {
    let base = SECTION_TABLE.wrapping_add(index.wrapping_mul(SECTION_STRIDE));
    let state = c.lw(base.wrapping_add(SECTION_STATE)) as u32;
    (state.wrapping_sub(1) < 2) as u32
}

// --- SectionMan_GetEventWorldSection (0x22e098). -----------------------------------------------

/// `int SectionMan_GetEventWorldSection(int event)` (0x22e098): the world section word (`+4`)
/// of the section record named by event record `event` (`0x442488 + event*0x28`, `+0x10`).
pub fn section_man_get_event_world_section(c: &mut Cpu, event: u32) -> u32 {
    let event_index = event.wrapping_mul(EVENT_STRIDE);
    let record = EVENT_TABLE.wrapping_add(event_index);
    let section_index = c.lw(record.wrapping_add(EVENT_SECTION)) as u32;
    let section = SECTION_TABLE.wrapping_add(section_index.wrapping_mul(SECTION_STRIDE));
    c.lw(section.wrapping_add(SECTION_WORLD)) as u32
}

// --- SectionMan_GetWorldSectionIndex (0x22e0c8). -----------------------------------------------

/// `int SectionMan_GetWorldSectionIndex(int index)` (0x22e0c8): the world section word (`+4`)
/// of section record `index` (0x442168 + index*16).
pub fn section_man_get_world_section_index(c: &mut Cpu, index: u32) -> u32 {
    let base = SECTION_TABLE.wrapping_add(index.wrapping_mul(SECTION_STRIDE));
    c.lw(base.wrapping_add(SECTION_WORLD)) as u32
}

// --- SectionMan_DequeueSection (0x22e360). -----------------------------------------------------

/// `void SectionMan_DequeueSection(SectionMan* self, Node* prev, Node* node)` (0x22e360): unlink
/// `node` (record its `+4` word on the tail at +0x19c when `prev` is zero, else at `prev+4`),
/// push it onto the free list, decrement the count at +0x1a0 and answer the new count word
/// (sign-extended 64-bit).
pub fn section_man_dequeue_section(c: &mut Cpu, this: u64, prev: u64, node: u64) -> R<u64> {
    let this_lo = this as u32;
    let node_lo = node as u32;
    let next = c.lw(node_lo.wrapping_add(4));
    if prev == 0 {
        c.sw(this_lo.wrapping_add(SM_NODE_HEAD), next);
    } else {
        c.sw((prev as u32).wrapping_add(4), next);
    }
    call_full(
        c,
        SECTION_MAN_PUSH_FREE_NODE,
        [this, node, 0, 0, 0, 0, 0, 0],
    )?;
    let old = c.lw(this_lo.wrapping_add(SM_NODE_COUNT));
    let new = sx((old as u32).wrapping_sub(1));
    c.sw(this_lo.wrapping_add(SM_NODE_COUNT), new);
    Ok(new)
}

// --- GameModule_BeginBezierPass (0x22c1b0). ----------------------------------------------------

/// `Ctx* GameModule_BeginBezierPass(Ctx* ctx)` (0x22c1b0): store the camera, take the renderer's
/// view matrix, negate its translation quad (all four lanes) into `ctx+0x10`, take the view
/// matrix again, transform the eye into view space and write `ctx+0x10..0x1c` (w = 1),
/// store near/far = 1/3, ask the camera for its near and far planes and fit
/// `k = (near - far) / (2 far^2 - 2 near^2)`, `c = far - k * 2 near^2` into `ctx+0x20/+0x24`,
/// then begin the camera's pass. Returns `ctx` whole.
pub fn game_module_begin_bezier_pass(c: &mut Cpu, ctx: u64) -> R<u64> {
    let ctx_lo = ctx as u32;
    let gp = c.g[GP][0] as u32;
    let camera0 = c.lw(gp.wrapping_add(GP_CAMERA));
    c.sw(ctx_lo.wrapping_add(CTX_CAMERA), camera0);

    let matrix = view_matrix(c)?;
    let eye = negated_translation(c, matrix);
    let eye_at = ctx_lo.wrapping_add(CTX_EYE);
    c.bus.write128(eye_at, quad(eye.map(|v| v.0)));

    let matrix = view_matrix(c)?;
    let eye = [0, 4, 8, 0xc].map(|lane| rdf(c, eye_at.wrapping_add(lane)));
    let [x, y, z] = eye_in_view(c, eye, matrix);
    wrf(c, ctx_lo.wrapping_add(CTX_NEAR), BEZIER_NEAR);
    let camera = c.lw(ctx_lo);
    wrf(c, ctx_lo.wrapping_add(CTX_FAR), BEZIER_FAR);
    c.bus.write128(eye_at, quad([x.0, y.0, z.0, FpuF32::ONE.0]));

    let near = camera_plane(c, camera, CAMERA_SLOT_NEAR)?;
    let camera = c.lw(ctx_lo);
    let far = camera_plane(c, camera, CAMERA_SLOT_FAR)?;
    let limits = [CTX_NEAR, CTX_FAR].map(|at| rdf(c, ctx_lo.wrapping_add(at)));
    let camera = c.lw(ctx_lo);
    let (k, bias) = depth_fit(near, far, limits);
    wrf(c, ctx_lo.wrapping_add(CTX_DEPTH_K), k);
    wrf(c, ctx_lo.wrapping_add(CTX_DEPTH_C), bias);
    begin_camera_pass(c, camera)?;
    Ok(ctx)
}

/// [`game_module_begin_bezier_pass`] for a caller that owns the pass.
pub(crate) fn begin_bezier_pass(c: &mut Cpu) -> R<BezierPass> {
    let gp = c.g[GP][0] as u32;
    let camera = c.lw(gp.wrapping_add(GP_CAMERA));
    let matrix = view_matrix(c)?;
    let eye = negated_translation(c, matrix);
    let matrix = view_matrix(c)?;
    let eye = eye_in_view(c, eye, matrix);
    let near = camera_plane(c, camera, CAMERA_SLOT_NEAR)?;
    let far = camera_plane(c, camera, CAMERA_SLOT_FAR)?;
    let (depth_k, depth_c) = depth_fit(near, far, [BEZIER_NEAR, BEZIER_FAR]);
    begin_camera_pass(c, camera)?;
    Ok(BezierPass {
        camera,
        eye,
        depth_k,
        depth_c,
        near: BEZIER_NEAR,
        far: BEZIER_FAR,
    })
}

/// The renderer's current view matrix.
fn view_matrix(c: &mut Cpu) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let renderer = c.lw(gp.wrapping_sub(GP_RENDERER)) as u32;
    let matrix = gvcall(
        c,
        renderer,
        RENDERER_VTABLE,
        RENDERER_SLOT_VIEW_MATRIX,
        &[renderer],
    )?;
    Ok(matrix as u32)
}

/// The matrix's translation row times -1, as the original's VU0 multiply leaves it.
fn negated_translation(c: &mut Cpu, matrix: u32) -> [FpuF32; 4] {
    let q = c.bus.read128(matrix.wrapping_add(MATRIX_TRANSLATION));
    let v = Vec4::from_bits(q);
    [v.x, v.y, v.z, v.w].map(|lane| FpuF32((lane * NEG_ONE).0))
}

/// `eye` through the view matrix, summed in the original's order. Also sets `f12` and `f13`,
/// which the original leaves at the calls that follow.
fn eye_in_view(c: &mut Cpu, eye: [FpuF32; 4], matrix: u32) -> [FpuF32; 3] {
    let [x, y, z, w] = eye;
    let view = [0, 0x10, 0x20].map(|row| {
        let [m0, m1, m2, m3] = [0, 4, 8, 0xc].map(|at| rdf(c, matrix.wrapping_add(row + at)));
        ((x * m0 + y * m1) + z * m2) + w * m3
    });
    c.f[12] = (w * rdf(c, matrix.wrapping_add(0x3c))).0;
    c.f[13] = FpuF32::ONE.0;
    view
}

/// Ask the camera for one of its clip planes.
fn camera_plane(c: &mut Cpu, camera: u64, slot: u32) -> R<FpuF32> {
    gvcall(c, camera as u32, CAMERA_VTABLE, slot, &[camera as u32])?;
    Ok(FpuF32(c.f[0]))
}

fn begin_camera_pass(c: &mut Cpu, camera: u64) -> R<()> {
    let camera = camera as u32;
    gvcall(c, camera, CAMERA_VTABLE, CAMERA_SLOT_BEGIN, &[camera])?;
    Ok(())
}

/// `k` and `c` of the fit `level = c + k * squared distance` between the two planes.
fn depth_fit(near: FpuF32, far: FpuF32, limits: [FpuF32; 2]) -> (FpuF32, FpuF32) {
    let near2 = near * near;
    let far2 = far * far;
    let two_near2 = near2 + near2;
    let k = (limits[0] - limits[1]).div((far2 + far2) - two_near2);
    (k, limits[1] - k * two_near2)
}

// --- GameModule_RenderFogParticles (0x22c708). ------------------------------------------------

/// `void GameModule_RenderFogParticles(GameModule* self, World* world)` (0x22c708): hand each
/// non-empty fog volume list of the world to the fog manager's virtual slot 2 (kind 0 at
/// +0x78b4/+0x78b8, kind 2 at +0x7abc/+0x7ac0), then finish the manager's frame.
pub fn game_module_render_fog_particles(c: &mut Cpu, this: u32, world: u32) -> R<()> {
    for (count_off, list_off, kind) in WORLD_FOG_LISTS {
        let count = c.lw(world.wrapping_add(count_off));
        if count != 0 {
            let list = sx(world.wrapping_add(list_off));
            let manager = c.read_object::<GameModule, _>(this, |g| g.fog_man);
            let vtable = read_fog_man(c, manager, |m| m.vptr);
            typed_vcall(
                c,
                manager,
                vtable,
                FOG_SLOT_RENDER,
                &[list as u32, count as u32, kind],
            )?;
        }
    }
    let manager = c.read_object::<GameModule, _>(this, |g| g.fog_man);
    gcall(c, FOG_PARTICLE_FINISH, [manager])?;
    Ok(())
}

// --- GameModule_RenderLensFlares (0x22c790). ---------------------------------------------------

/// `void GameModule_RenderLensFlares(GameModule* this, World* world, View* view)` (0x22c790):
/// set the lens FX's rendering flag, clear its sources for `view`, add the world's source lists
/// (kinds 0 and 2), render for `view`, clear the flag and answer the lens FX pointer
/// (sign-extended 64-bit; on unwind the callee's `v0` is left, as the old body leaves it).
pub fn game_module_render_lens_flares(c: &mut Cpu, this: u32, world: u32, view: u64) -> R<u64> {
    let fx = c.read_object::<GameModule, _>(this, |g| g.lens_fx_man);
    with_lens_views(c, fx, |v| v.busy = 1);
    let fx = sx(c.read_object::<GameModule, _>(this, |g| g.lens_fx_man));
    call_full(c, LENS_CLEAR_SOURCES, [fx, view, 0, 0, 0, 0, 0, 0])?;
    for (count_off, list_off, kind) in WORLD_SOURCES {
        let count = c.lw(world.wrapping_add(count_off));
        if count != 0 {
            let fx = sx(c.read_object::<GameModule, _>(this, |g| g.lens_fx_man));
            let list = sx(world.wrapping_add(list_off));
            call_full(
                c,
                LENS_ADD_SOURCES,
                [fx, list, count, kind as u64, view, 0, 0, 0],
            )?;
        }
    }
    let fx = sx(c.read_object::<GameModule, _>(this, |g| g.lens_fx_man));
    call_full(c, LENS_RENDER, [fx, view, 0, 0, 0, 0, 0, 0])?;
    let fx = c.read_object::<GameModule, _>(this, |g| g.lens_fx_man);
    with_lens_views(c, fx, |v| v.busy = 0);
    Ok(sx(fx))
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_game_module_draw_bezier_patch(c: &mut Cpu) {
    adapt(c, e_game_module_draw_bezier_patch)
}

fn e_game_module_draw_bezier_patch(c: &mut Cpu, a: &Args) -> Done {
    game_module_draw_bezier_patch(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_section_man_ctor(c: &mut Cpu) {
    adapt(c, e_section_man_ctor)
}

fn e_section_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(section_man_ctor(c, a.d(0), a.d(1))?))
}

fn a_section_man_dtor(c: &mut Cpu) {
    adapt(c, e_section_man_dtor)
}

fn e_section_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    section_man_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_section_man_is_event_ready(c: &mut Cpu) {
    adapt(c, e_section_man_is_event_ready)
}

fn e_section_man_is_event_ready(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(section_man_is_event_ready(c, a.d(0), a.d(1))?))
}

fn a_section_man_start_event_switch(c: &mut Cpu) {
    let v = section_man_start_event_switch(c, arg(c, 0), arg64(c, 1));
    if let Some(v) = v {
        c.g[V0][0] = v as u64;
    }
    c.pc = c.g[RA][0] as u32;
}

fn a_section_man_request_sky(c: &mut Cpu) {
    adapt(c, e_section_man_request_sky)
}

fn e_section_man_request_sky(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(section_man_request_sky(c, a.d(0), a.d(1))?))
}

fn a_section_man_begin_event_switch(c: &mut Cpu) {
    adapt(c, e_section_man_begin_event_switch)
}

fn e_section_man_begin_event_switch(c: &mut Cpu, a: &Args) -> Done {
    section_man_begin_event_switch(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_section_man_finish_event_switch(c: &mut Cpu) {
    adapt(c, e_section_man_finish_event_switch)
}

fn e_section_man_finish_event_switch(c: &mut Cpu, a: &Args) -> Done {
    section_man_finish_event_switch(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_section_man_is_section_loaded(c: &mut Cpu) {
    adapt(c, e_section_man_is_section_loaded)
}

fn e_section_man_is_section_loaded(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(section_man_is_section_loaded(c, a.w(1))))
}

fn a_section_man_get_event_world_section(c: &mut Cpu) {
    adapt(c, e_section_man_get_event_world_section)
}

fn e_section_man_get_event_world_section(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(section_man_get_event_world_section(c, a.w(1))))
}

fn a_section_man_get_world_section_index(c: &mut Cpu) {
    adapt(c, e_section_man_get_world_section_index)
}

fn e_section_man_get_world_section_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(section_man_get_world_section_index(c, a.w(1))))
}

fn a_section_man_dequeue_section(c: &mut Cpu) {
    adapt(c, e_section_man_dequeue_section)
}

fn e_section_man_dequeue_section(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(section_man_dequeue_section(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_game_module_begin_bezier_pass(c: &mut Cpu) {
    adapt(c, e_game_module_begin_bezier_pass)
}

fn e_game_module_begin_bezier_pass(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_module_begin_bezier_pass(c, a.d(0))?))
}

fn a_game_module_render_fog_particles(c: &mut Cpu) {
    adapt(c, e_game_module_render_fog_particles)
}

fn e_game_module_render_fog_particles(c: &mut Cpu, a: &Args) -> Done {
    game_module_render_fog_particles(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_game_module_render_lens_flares(c: &mut Cpu) {
    adapt(c, e_game_module_render_lens_flares)
}

fn e_game_module_render_lens_flares(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_module_render_lens_flares(
        c,
        a.w(0),
        a.w(1),
        a.d(2),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// SectionMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022cce8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_man_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let r = section_man_ctor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SectionMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_man_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022cd18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_man_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let r = section_man_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SectionMan_GetEventWorldSection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_man_get_event_world_section(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e098;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_man_get_event_world_section)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = section_man_get_event_world_section(c, x1);
        set_ret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SectionMan_GetWorldSectionIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_man_get_world_section_index(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e0c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_man_get_world_section_index)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = section_man_get_world_section_index(c, x1);
        set_ret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0022_c410,
        a_game_module_draw_bezier_patch,
        "GameModule_DrawBezierPatch",
    ),
    (0x0022_cce8, a_section_man_ctor, "SectionMan_ctor"),
    (0x0022_cd18, a_section_man_dtor, "SectionMan_dtor"),
    (
        0x0022_d390,
        a_section_man_is_event_ready,
        "SectionMan_IsEventReady",
    ),
    (
        0x0022_d640,
        a_section_man_start_event_switch,
        "SectionMan_StartEventSwitch",
    ),
    (
        0x0022_de58,
        a_section_man_request_sky,
        "SectionMan_RequestSky",
    ),
    (
        0x0022_df50,
        a_section_man_begin_event_switch,
        "SectionMan_BeginEventSwitch",
    ),
    (
        0x0022_dff0,
        a_section_man_finish_event_switch,
        "SectionMan_FinishEventSwitch",
    ),
    (
        0x0022_e078,
        a_section_man_is_section_loaded,
        "SectionMan_IsSectionLoaded",
    ),
    (
        0x0022_e098,
        a_section_man_get_event_world_section,
        "SectionMan_GetEventWorldSection",
    ),
    (
        0x0022_e0c8,
        a_section_man_get_world_section_index,
        "SectionMan_GetWorldSectionIndex",
    ),
    (
        0x0022_e360,
        a_section_man_dequeue_section,
        "SectionMan_DequeueSection",
    ),
    (
        0x0022_c1b0,
        a_game_module_begin_bezier_pass,
        "GameModule_BeginBezierPass",
    ),
    (
        0x0022_c708,
        a_game_module_render_fog_particles,
        "GameModule_RenderFogParticles",
    ),
    (
        0x0022_c790,
        a_game_module_render_lens_flares,
        "GameModule_RenderLensFlares",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `game`).
    const GATE: u32 = DATA + 0x3400;
    const MAGIC: u32 = 0x5e24_0011;

    /// The private fixture range: DATA + 0xb0_0000 .. DATA + 0xb4_0000.
    const BASE: u32 = DATA + 0xb0_0000;
    const RESULT: u32 = BASE;
    const CFG_UNWIND: u32 = BASE + 0x10;
    const CFG_LOADED: u32 = BASE + 0x14;
    const COUNTER: u32 = BASE + 0x20;
    const VM_COUNTER: u32 = BASE + 0x24;
    const JOURNAL: u32 = BASE + 0x28;
    const SCRIPT_V0: u32 = BASE + 0x30;
    const SCRIPT_F0: u32 = BASE + 0x50;

    const PATCH: u32 = BASE + 0x100;
    const VIEW: u32 = BASE + 0x200;
    const VT: u32 = BASE + 0x400;
    const OBJ: u32 = BASE + 0x500;
    const SELF: u32 = BASE + 0x600;
    const CTX: u32 = BASE + 0x700;
    const NODE: u32 = BASE + 0x900;
    const PREV: u32 = BASE + 0xa00;
    const ARG2: u32 = BASE + 0xb00;
    const MATRIX: u32 = BASE + 0x1000;
    const RENDERER: u32 = BASE + 0x1100;
    const CAMERA: u32 = BASE + 0x2400;
    const VT_RENDERER: u32 = BASE + 0x2600;
    const VT_CAMERA: u32 = BASE + 0x2800;
    const TRACK: u32 = BASE + 0x3000;
    const BE_PTR: u32 = BASE + 0x3100;
    const IFACE: u32 = BASE + 0x3200;
    const VT_IFACE: u32 = BASE + 0x3300;
    const RACE_MGR: u32 = BASE + 0x3400;
    const RACE_REC: u32 = BASE + 0x3500;
    const RACE_OBJ: u32 = BASE + 0x3600;
    const VT_RACE: u32 = BASE + 0x3700;
    const GAME: u32 = BASE + 0x3800;
    const WORLD: u32 = BASE + 0x10000;
    const LENSFX: u32 = BASE + 0x18000;
    const FOGMAN: u32 = BASE + 0x20000;
    /// Outside the fog manager's 0x3010-byte extent (`FOGMAN`..`FOGMAN + 0x3010`).
    const VT_FOG: u32 = BASE + 0x24000;
    /// A real leaf (`return 0`) used as the vtable method target; its body reads no arguments.
    const VMETH: u32 = 0x0020_2768;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick_i(r: &mut Rng, n: usize) -> usize {
        (r.next_u32() as usize) % n
    }

    fn begin_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        n
    }

    fn unwind_now(c: &mut Cpu, n: u32) -> bool {
        if c.bus.read32(CFG_UNWIND) == n {
            c.pc = 0xdead_0000;
            true
        } else {
            false
        }
    }

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    gated_fake!(
        fake_vmeth,
        s05,
        OVERRIDE_00202768,
        f_00202768__generated,
        |c| {
            let n = begin_call(c);
            let k = c.bus.read32(VM_COUNTER);
            c.bus.write32(VM_COUNTER, k + 1);
            let v = c.bus.read32(SCRIPT_V0 + 4 * (k % 8));
            let f = c.bus.read32(SCRIPT_F0 + 4 * (k % 8));
            c.g[V0][0] = sx(v);
            c.f[0] = f;
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_section_man_init,
        s05,
        OVERRIDE_0022CD40,
        f_0022cd40__generated,
        |c| {
            // The way of plugins from here to the game module, in guest memory (`docs/plugins.md`):
            // not to be made typed.
            let module = c.bus.read32(c.g[A0][0] as u32 + 0x1b0);
            assert_eq!(module, c.g[A1][0] as u32);
            let n = begin_call(c);
            c.g[V0][0] = sx(0x1234);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_delete,
        s10,
        OVERRIDE_00317E50,
        f_00317e50__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(0x2345);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_event_loaded,
        s05,
        OVERRIDE_0022D278,
        f_0022d278__generated,
        |c| {
            let n = begin_call(c);
            let v = c.bus.read32(CFG_LOADED);
            c.g[V0][0] = sx(v);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_request_activate,
        s05,
        OVERRIDE_0022D478,
        f_0022d478__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(0x3456);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_push_free,
        s05,
        OVERRIDE_0022E288,
        f_0022e288__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(0x4567);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_request_state,
        s06,
        OVERRIDE_00231250,
        f_00231250__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(0x5678);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_request_overlay,
        s06,
        OVERRIDE_00231278,
        f_00231278__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(0x6789);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_be_instance,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(BE_PTR);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_be_interface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(IFACE);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_track,
        s01,
        OVERRIDE_00144BC0,
        f_00144bc0__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(TRACK);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_select_peak,
        s05,
        OVERRIDE_0022E180,
        f_0022e180__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(0x789a);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_fog_finish,
        s09,
        OVERRIDE_002DBF98,
        f_002dbf98__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(0x89ab);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_clear_sources,
        s09,
        OVERRIDE_002E2F98,
        f_002e2f98__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(0x9abc);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_add_sources,
        s09,
        OVERRIDE_002E2FF8,
        f_002e2ff8__generated,
        |c| {
            let n = begin_call(c);
            let t0 = c.g[T0][0];
            c.bus.write64(JOURNAL, t0);
            c.g[V0][0] = sx(0xabcd);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_render_flares,
        s09,
        OVERRIDE_002E30D0,
        f_002e30d0__generated,
        |c| {
            let n = begin_call(c);
            c.g[V0][0] = sx(0xbcde);
            if unwind_now(c, n) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        }
    );

    /// Hook the gated fakes (once per process) and open this machine's gate.
    fn arm(c: &mut Cpu) {
        hook(0x0020_2768, fake_vmeth);
        hook(0x0022_cd40, fake_section_man_init);
        hook(0x0031_7e50, fake_delete);
        hook(0x0022_d278, fake_event_loaded);
        hook(0x0022_d478, fake_request_activate);
        hook(0x0022_e288, fake_push_free);
        hook(0x0023_1250, fake_request_state);
        hook(0x0023_1278, fake_request_overlay);
        hook(0x0014_dc80, fake_be_instance);
        hook(0x0014_dd58, fake_be_interface);
        hook(0x0014_4bc0, fake_track);
        hook(0x0022_e180, fake_select_peak);
        hook(0x002d_bf98, fake_fog_finish);
        hook(0x002e_2f98, fake_clear_sources);
        hook(0x002e_2ff8, fake_add_sources);
        hook(0x002e_30d0, fake_render_flares);
        c.bus.write32(GATE, MAGIC);
    }

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        c.bus.write64(RESULT, 0);
        c.bus.write32(CFG_UNWIND, u32::MAX);
        c.bus.write32(CFG_LOADED, 0);
        c.bus.write32(COUNTER, 0);
        c.bus.write32(VM_COUNTER, 0);
        c.bus.write64(JOURNAL, 0);
        for i in 0..8u32 {
            c.bus.write32(SCRIPT_V0 + 4 * i, 0);
            c.bus.write32(SCRIPT_F0 + 4 * i, 0);
        }
        r
    }

    macro_rules! wrapped_u64 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- GameModule_DrawBezierPatch (0x22c410). -------------------------------------------------
    // Branches: the four clamp comparisons (edge level below lod_min / inside [min,max] clamped
    // at lod_max / above max), the byte-table lookups for all four levels, the virtual draw call
    // with view in a1, the stack level/halfword buffer in a2/a3, a2 in t0, the object in t1, the
    // two halfwords in t2/t3, and an unwinding draw call (seed % 7 == 0). The fixture cycles the
    // corner distances over 0/1/2/4 with clamps on both sides of the four edge levels, plus PS2
    // edge floats, random k/bias, the table bytes at gp-0x6e0, and high-word garbage on the
    // whole-view a1 lane and the t0 argument. Not reached: nothing.

    #[test]
    fn game_module_draw_bezier_patch_boundary() {
        fakes::boundary_mapped(
            a_game_module_draw_bezier_patch,
            128,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_c410);
                fill(c, &mut r, GAME_GP.wrapping_sub(GP_BEZIER_TABLE), 64);
                fill(c, &mut r, PATCH, 0x30 / 4);
                fill(c, &mut r, VIEW, 0x1b0 / 4);
                put32(c, PATCH, OBJ);
                let mode = seed % 8;
                let k = (seed / 8) as usize;
                let mins = [0.0f32, 0.5, 1.5, 3.0, 5.0];
                let maxs = [0.0f32, 0.5, 2.0, 4.0, 10.0, 1.0e30];
                put32(c, PATCH + 0x28, mins[k % mins.len()].to_bits());
                put32(c, PATCH + 0x2c, maxs[k % maxs.len()].to_bits());
                if mode < 7 {
                    // Deterministic corner distances 0, 1, 2 or 4 for the four clamp arms.
                    let (a, b, cc, d) = match mode {
                        0 => (0.0f32, 0.0, 0.0, 0.0),
                        1 => (1.0, 0.0, 0.0, 0.0),
                        2 => (0.0, 1.0, 0.0, 0.0),
                        3 => (0.0, 0.0, 1.0, 0.0),
                        4 => (0.0, 0.0, 0.0, 1.0),
                        5 => (1.0, 1.0, 1.0, 1.0),
                        _ => (2.0, 0.0, 0.0, 0.0),
                    };
                    for off in [0x10u32, 0x14, 0x18] {
                        put32(c, PATCH + off, 0.0f32.to_bits());
                    }
                    let corners = [
                        (a, 0.0f32, 0.0f32),
                        (0.0, b, 0.0),
                        (0.0, 0.0, cc),
                        (d, 0.0, 0.0),
                    ];
                    for (i, (x, y, zz)) in corners.into_iter().enumerate() {
                        put32(c, VIEW + 0x170 + 12 * i as u32, x.to_bits());
                        put32(c, VIEW + 0x174 + 12 * i as u32, y.to_bits());
                        put32(c, VIEW + 0x178 + 12 * i as u32, zz.to_bits());
                    }
                    put32(c, PATCH + 0x20, 1.0f32.to_bits());
                    put32(c, PATCH + 0x24, 0.0f32.to_bits());
                } else {
                    let ks = [0.0f32, 0.25, 1.0, 4.0, -1.0];
                    let biases = [0.0f32, 0.5, -1.0, 3.0];
                    put32(c, PATCH + 0x20, ks[pick_i(&mut r, ks.len())].to_bits());
                    put32(
                        c,
                        PATCH + 0x24,
                        biases[pick_i(&mut r, biases.len())].to_bits(),
                    );
                    for off in [0x10u32, 0x14, 0x18] {
                        put32(c, PATCH + off, r.edge_f32());
                    }
                    for i in 0..12u32 {
                        put32(c, VIEW + 0x170 + 4 * i, r.edge_f32());
                    }
                }
                put32(c, VIEW + 0x1a0, r.next_u32());
                put32(c, OBJ + 4, VT);
                let deltas = [0u16, 4, (-4i16) as u16, 0x8000, 0x7fff];
                let delta = if seed % 2 == 0 {
                    r.next_u32() as u16
                } else {
                    deltas[pick_i(&mut r, deltas.len())]
                };
                c.bus.write16(VT + PATCH_DRAW_DELTA, delta);
                put32(c, VT + PATCH_DRAW_FN, VMETH);
                let hi_patch = if seed % 3 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                };
                let hi_view = if seed % 3 == 1 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_arg = if seed % 3 == 2 {
                    0x5555_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi_patch | PATCH as u64;
                c.g[A1][0] = hi_view | VIEW as u64;
                c.g[A2][0] = hi_arg | ARG2 as u64;
                c.g[A3][0] = r.next_u32() as u64;
                if seed % 7 == 0 {
                    c.bus.write32(CFG_UNWIND, 0);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_ctor (0x22cce8). ------------------------------------------------------------
    // Branches: straight-line store of the game word at +0x1b0, the init call with self in a0 and
    // game in a1 (both whole 64-bit, high garbage exercised), the returned self whole 64-bit,
    // and an unwinding init (seed % 7 == 0) that leaves the callee's v0.

    wrapped_u64!(new_ctor, a_section_man_ctor);

    #[test]
    fn section_man_ctor_boundary() {
        fakes::boundary_mapped(
            new_ctor,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_cce8);
                fill(c, &mut r, SELF, 0x40 / 4);
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_game = if seed % 3 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = hi_game | r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                if seed % 7 == 0 {
                    c.bus.write32(CFG_UNWIND, 0);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_dtor (0x22cd18). ------------------------------------------------------------
    // Branches: bit 0 of flags clear (no call, no writes) and set (operator delete called with
    // self whole and the masked flag in a1), flags with high garbage/other bits, and an unwinding
    // delete (seed % 7 == 0).

    #[test]
    fn section_man_dtor_boundary() {
        fakes::boundary_mapped(
            a_section_man_dtor,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_cd18);
                let flags = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0x1_0000_0001,
                    5 => 0xffff_ffff_ffff_ffff,
                    6 => 0x1234_5678_0000_0000,
                    _ => r.next_u32() as u64,
                };
                let hi = if seed % 2 == 0 {
                    0xdead_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = flags;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                if seed % 7 == 0 {
                    c.bus.write32(CFG_UNWIND, 0);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_IsEventReady (0x22d390). ----------------------------------------------------
    // Branches: IsEventLoaded answers zero (returns 0 without touching +0x1c0) or nonzero (reads
    // +0x1c0: zero -> 0, nonzero including 0x80000000/0xffffffff -> 1), high garbage on self and
    // the forwarded event id, and an unwinding load (seed % 7 == 0).

    wrapped_u64!(new_event_ready, a_section_man_is_event_ready);

    #[test]
    fn section_man_is_event_ready_boundary() {
        fakes::boundary_mapped(
            new_event_ready,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_d390);
                fill(c, &mut r, SELF, 0x200 / 4);
                let words = [0u32, 1, 2, 0xffff_ffff, 0x8000_0000, 0x0000_0001];
                put32(c, SELF + SM_READY, words[pick_i(&mut r, words.len())]);
                c.bus.write32(CFG_LOADED, if seed % 2 == 0 { 0 } else { 1 });
                let hi_self = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_id = if seed % 3 == 1 {
                    0x5555_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi_self | SELF as u64;
                c.g[A1][0] = hi_id | r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                if seed % 7 == 0 {
                    c.bus.write32(CFG_UNWIND, 0);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_StartEventSwitch (0x22d640). ------------------------------------------------
    // Branches: event == 0 (full 64-bit zero, high half nonzero counted as nonzero; v0 left
    // untouched), event nonzero with pending zero (stores event +0x1b8 and 1 at +0x1b4), event
    // nonzero with pending nonzero (no stores, v0 = 1).

    wrapped_u64!(new_start_switch, a_section_man_start_event_switch);

    #[test]
    fn section_man_start_event_switch_boundary() {
        fakes::boundary_mapped(
            new_start_switch,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_d640);
                fill(c, &mut r, SELF, 0x200 / 4);
                let events = [
                    0u64,
                    1,
                    2,
                    0x1_0000_0000,
                    0xffff_ffff_0000_0000,
                    0x8000_0000,
                    0xffff_ffff_ffff_ffff,
                ];
                let event = events[pick_i(&mut r, events.len())];
                let pending = [0u32, 1, 2, 0x8000_0000];
                put32(c, SELF + SM_SWITCH, pending[pick_i(&mut r, pending.len())]);
                c.g[A0][0] = (if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | SELF as u64;
                c.g[A1][0] = event;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_RequestSky (0x22de58). -----------------------------------------------------
    // Branches: sky equal to the stored word (sign-extended 64-bit equal -> no writes/call,
    // returns the loaded word) or different (zero-extended/high-garbage mismatch -> stores sky,
    // calls request-activate with self/sky whole, sets +0x1a8 = 1, returns 1), and an unwinding
    // activate (seed % 7 == 0; +0x1a8 not written).

    wrapped_u64!(new_request_sky, a_section_man_request_sky);

    #[test]
    fn section_man_request_sky_boundary() {
        fakes::boundary_mapped(
            new_request_sky,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_de58);
                fill(c, &mut r, SELF, 0x200 / 4);
                let old_words = [0u32, 1, 0x8000_0000, 0xffff_ffff, 0x1234_5678];
                let old_word = old_words[seed as usize % old_words.len()];
                put32(c, SELF + SM_SKY, old_word);
                let sign_ext = old_word as i32 as i64 as u64;
                let sky = match seed % 6 {
                    0 => sign_ext,
                    1 => old_word as u64,
                    2 => 0,
                    3 => (old_word ^ 1) as u64,
                    4 => 0xdead_beef_0000_0000u64 | sign_ext,
                    _ => r.next_u32() as i32 as i64 as u64,
                };
                let hi = if seed % 3 == 0 {
                    0x1234_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = sky;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                if seed % 7 == 0 {
                    c.bus.write32(CFG_UNWIND, 0);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_BeginEventSwitch (0x22df50). -----------------------------------------------
    // Branches: the five calls in order (request state 0xb/0/1, BE instance, BE interface,
    // interface virtual slot 1 with the target address in a1, request overlay 0xa) and an unwind
    // at each of the five call positions ((seed / 2) % 6 = 0..4; 5 = no unwind). Fixture writes
    // D_00535C08 and D_004A11B8 with the location and 1.

    #[test]
    fn section_man_begin_event_switch_boundary() {
        fakes::boundary_mapped(
            a_section_man_begin_event_switch,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_df50);
                fill(c, &mut r, SELF, 0x200 / 4);
                put32(c, SELF + SM_GAME, GAME);
                put32(c, SELF + SM_LOCATION, 0x40 + (r.next_u32() % 8));
                put32(c, IFACE + IFACE_VTABLE, VT_IFACE);
                let deltas = [0u16, 4, (-4i16) as u16, 0x8000, 0x7fff];
                let delta = deltas[pick_i(&mut r, deltas.len())];
                c.bus.write16(VT_IFACE + 8, delta);
                put32(c, VT_IFACE + 0xc, VMETH);
                c.g[A0][0] = (if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus.write32(CFG_UNWIND, (seed / 2) % 6);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_FinishEventSwitch (0x22dff0). ----------------------------------------------
    // Branches: pending object word (+0x1cc) zero (skips the clear and virtual slot 5 call) or
    // nonzero (clears it and calls the race object's virtual slot 5 with 3), six call positions
    // with an unwind at each ((seed / 2) % 7 = 0..5; 6 = no unwind). Self is forwarded whole in
    // a0 to SelectPeakLighting and to BE_GetInstance.

    #[test]
    fn section_man_finish_event_switch_boundary() {
        fakes::boundary_mapped(
            a_section_man_finish_event_switch,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_dff0);
                fill(c, &mut r, SELF, 0x200 / 4);
                put32(c, SELF + SM_GAME, GAME);
                put32(
                    c,
                    SELF + SM_PENDING_OBJECT,
                    if seed % 2 == 0 { 0 } else { 1 },
                );
                put32(c, TRACK, r.next_u32());
                put32(c, GAME_GP.wrapping_sub(GP_RACE_MANAGER), RACE_MGR);
                put32(c, RACE_MGR + 0x84, RACE_REC);
                put32(c, RACE_REC + 0x0c, RACE_OBJ);
                put32(c, RACE_OBJ + RACE_OBJECT_VTABLE, VT_RACE);
                let deltas = [0u16, 8, (-8i16) as u16, 0x8000, 0x7fff];
                c.bus
                    .write16(VT_RACE + 0x28, deltas[pick_i(&mut r, deltas.len())]);
                put32(c, VT_RACE + 0x2c, VMETH);
                c.g[A0][0] = (if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus.write32(CFG_UNWIND, (seed / 2) % 7);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_IsSectionLoaded (0x22e078). ------------------------------------------------
    // Branches: state word 1 or 2 -> 1; state 0, 3, 0xffffffff, 0x80000000 and random -> 0;
    // high garbage in the index word ignored by the old shift.

    wrapped_u64!(new_is_loaded, a_section_man_is_section_loaded);

    #[test]
    fn section_man_is_section_loaded_boundary() {
        fakes::boundary_mapped(
            new_is_loaded,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_e078);
                fill(c, &mut r, 0x0044_2000, 0x400);
                let states = [0u32, 1, 2, 3, 0xffff_ffff, 0x8000_0000, 1, 2];
                for i in 0..8u32 {
                    let idx = (seed + i) % 8;
                    put32(
                        c,
                        0x0044_2168u32
                            .wrapping_add(idx << 4)
                            .wrapping_add(SECTION_STATE),
                        states[((i + seed) as usize) % states.len()],
                    );
                }
                let indices = [
                    0u32,
                    1,
                    2,
                    3,
                    4,
                    5,
                    7,
                    0x0fff_ffff,
                    0x8000_0000,
                    r.next_u32(),
                ];
                let idx = indices[pick_i(&mut r, indices.len())];
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = (if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_GetEventWorldSection (0x22e098). -------------------------------------------
    // Branches: straight-line event*0x28 (signed low-word multiply), event record +0x10,
    // section record +4; small and wrapping event ids, fields pointing at section 1/2/3/negative,
    // and the full sign-extended answer.

    wrapped_u64!(new_event_section, a_section_man_get_event_world_section);

    #[test]
    fn section_man_get_event_world_section_boundary() {
        fakes::boundary_mapped(
            new_event_section,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_e098);
                fill(c, &mut r, 0x0044_2000, 0x400);
                let events = [
                    0u32,
                    1,
                    2,
                    3,
                    4,
                    5,
                    7,
                    0xffff_ffff,
                    0x8000_0000,
                    0x4000_0000,
                    r.next_u32(),
                ];
                let sections = [0u32, 1, 2, 3, 7, 0xffff_fffe, 0x8000_0000];
                for (k, &e) in events.iter().enumerate() {
                    let rec = 0x0044_2488u32.wrapping_add(e.wrapping_mul(EVENT_STRIDE));
                    if (0x0044_2000..0x0044_3000).contains(&rec) {
                        put32(
                            c,
                            rec.wrapping_add(EVENT_SECTION),
                            sections[(seed as usize + k) % sections.len()],
                        );
                    }
                }
                for i in 0..8u32 {
                    put32(
                        c,
                        0x0044_2168u32
                            .wrapping_add(i << 4)
                            .wrapping_add(SECTION_WORLD),
                        r.next_u32(),
                    );
                }
                let ev = events[pick_i(&mut r, events.len())];
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = (if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | ev as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_GetWorldSectionIndex (0x22e0c8). -------------------------------------------
    // Branches: straight-line section record +4; small and wrapping indexes, high-word garbage
    // ignored, full sign-extended answer.

    wrapped_u64!(new_world_index, a_section_man_get_world_section_index);

    #[test]
    fn section_man_get_world_section_index_boundary() {
        fakes::boundary_mapped(
            new_world_index,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_e0c8);
                fill(c, &mut r, 0x0044_2000, 0x400);
                for i in 0..8u32 {
                    put32(
                        c,
                        0x0044_2168u32
                            .wrapping_add(i << 4)
                            .wrapping_add(SECTION_WORLD),
                        r.next_u32(),
                    );
                }
                let indices = [
                    0u32,
                    1,
                    2,
                    3,
                    4,
                    5,
                    7,
                    0x0fff_ffff,
                    0x8000_0000,
                    r.next_u32(),
                ];
                let idx = indices[pick_i(&mut r, indices.len())];
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = (if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_DequeueSection (0x22e360). --------------------------------------------------
    // Branches: prev equal to 0 in all 64 bits (stores the node's +4 word at self+0x19c) or
    // nonzero (stores it at prev_low+4; includes high garbage and a low-zero/high-nonzero prev),
    // node/self whole lanes, the push-free call, the 32-bit count decrement (0, positive,
    // 0x80000000, 0xffffffff), the sign-extended returned count, and an unwinding push-free
    // (seed % 7 == 0; count not decremented).

    wrapped_u64!(new_dequeue, a_section_man_dequeue_section);

    #[test]
    fn section_man_dequeue_section_boundary() {
        fakes::boundary_mapped(
            new_dequeue,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_e360);
                fill(c, &mut r, SELF, 0x200 / 4);
                fill(c, &mut r, NODE, 0x20 / 4);
                fill(c, &mut r, PREV, 0x20 / 4);
                let counts = [0u32, 1, 2, 0x8000_0000, 0xffff_ffff, r.next_u32()];
                put32(
                    c,
                    SELF + SM_NODE_COUNT,
                    counts[pick_i(&mut r, counts.len())],
                );
                let prev = match seed % 5 {
                    0 => 0u64,
                    1 => PREV as u64,
                    2 => 0xdead_beef_0000_0000u64 | PREV as u64,
                    3 => 0x1_0000_0000u64,
                    _ => (BASE + 0x3000 + 4 * (r.next_u32() % 0x10)) as u64,
                };
                let hi_self = if seed % 3 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                };
                let hi_node = if seed % 3 == 1 {
                    0x5555_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi_self | SELF as u64;
                c.g[A1][0] = prev;
                c.g[A2][0] = hi_node | NODE as u64;
                c.g[A3][0] = r.next_u32() as u64;
                if seed % 7 == 0 {
                    c.bus.write32(CFG_UNWIND, 0);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModule_BeginBezierPass (0x22c1b0). ------------------------------------------------
    // Branches: the two renderer view-matrix calls, the camera near/far/begin calls, and an
    // unwind at each of the five virtual calls ((seed / 2) % 6 = 0..4; 5 = no unwind). The
    // fixture varies the matrix quad (moderate/PS2 edge floats), near/far values (including zero
    // and equal values for the depth fit), the vtable deltas, and high garbage in ctx (returned
    // whole). The scripted VMETH answers the matrix pointer for the first two calls and the near
    // and far floats for the next two; the fakes' f12/f13 are set where the old body sets them
    // (1.0 after the second matrix call, ew*m15 after the near store).

    wrapped_u64!(new_begin_bezier, a_game_module_begin_bezier_pass);

    #[test]
    fn game_module_begin_bezier_pass_boundary() {
        fakes::boundary_mapped(
            new_begin_bezier,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_c1b0);
                fill(c, &mut r, CTX, 0x40 / 4);
                put32(c, GAME_GP.wrapping_add(GP_CAMERA), CAMERA);
                put32(c, GAME_GP.wrapping_sub(GP_RENDERER), RENDERER);
                put32(c, RENDERER + RENDERER_VTABLE, VT_RENDERER);
                let deltas = [0u16, 4, (-4i16) as u16, 0x8000, 0x7fff];
                c.bus
                    .write16(VT_RENDERER + 0x118, deltas[pick_i(&mut r, deltas.len())]);
                put32(c, VT_RENDERER + 0x11c, VMETH);
                put32(c, CAMERA + CAMERA_VTABLE, VT_CAMERA);
                for off in [0x40u32, 0x48, 0x88] {
                    c.bus
                        .write16(VT_CAMERA + off, deltas[pick_i(&mut r, deltas.len())]);
                    put32(c, VT_CAMERA + off + 4, VMETH);
                }
                for i in 0..16u32 {
                    let v = if seed % 4 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(5.0)
                    };
                    put32(c, MATRIX + 4 * i, v);
                }
                let nears = [0.0f32, 0.5, 1.0, 3.0, -1.0, 100.0];
                let fars = [0.5f32, 1.0, 3.0, 10.0, 0.0, -2.0];
                let near = nears[pick_i(&mut r, nears.len())].to_bits();
                let far = fars[pick_i(&mut r, fars.len())].to_bits();
                put32(c, SCRIPT_V0, MATRIX);
                put32(c, SCRIPT_V0 + 4, MATRIX);
                put32(c, SCRIPT_F0 + 8, near);
                put32(c, SCRIPT_F0 + 12, far);
                c.g[A0][0] = (if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | CTX as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus.write32(CFG_UNWIND, (seed / 2) % 6);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModule_RenderFogParticles (0x22c708). ---------------------------------------------
    // Branches: each of the two fog lists empty or non-empty (all four combinations), the
    // manager virtual slot 2 call with the list/count/kind, the kind-2 branch, and an unwind at
    // each of the up-to-three call positions ((seed / 2) % 4; 3 = no unwind or beyond).

    #[test]
    fn game_module_render_fog_particles_boundary() {
        fakes::boundary_mapped(
            a_game_module_render_fog_particles,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_c708);
                fill(c, &mut r, SELF, 0x40 / 4);
                put32(c, SELF + GM_FOG_MAN, FOGMAN);
                put32(c, FOGMAN + FOG_MAN_VTABLE, VT_FOG);
                let deltas = [0u16, 8, (-8i16) as u16, 0x8000, 0x7fff];
                c.bus
                    .write16(VT_FOG + 0x10, deltas[pick_i(&mut r, deltas.len())]);
                put32(c, VT_FOG + 0x14, VMETH);
                let counts = [0u32, 1, 2, 0xffff_ffff, 0x8000_0000];
                put32(c, WORLD + 0x78b4, counts[pick_i(&mut r, counts.len())]);
                put32(c, WORLD + 0x7abc, counts[pick_i(&mut r, counts.len())]);
                put32(c, WORLD + 0x78b8, r.next_u32());
                put32(c, WORLD + 0x7ac0, r.next_u32());
                c.g[A0][0] = (if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | SELF as u64;
                c.g[A1][0] = (if seed % 3 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                }) | WORLD as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus.write32(CFG_UNWIND, (seed / 2) % 4);
                // About half the seeds adopt the fog manager (after every raw write).
                if seed & 0x10 != 0 {
                    c.note_block(FOGMAN, 0x3010);
                    c.object::<ssx3_game_base::fog::FogParticleMan>(FOGMAN);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModule_RenderLensFlares (0x22c790). ------------------------------------------------
    // Branches: each source list empty or non-empty (all four combinations), the clear/add-kind-0/
    // add-kind-2/render calls with the view whole 64-bit in a1 and t0 (journaled by the add fake),
    // the flag set/clear, the returned lens FX pointer (sign-extended), and an unwind at each
    // call position ((seed / 2) % 5 = 0..3; 4 = no unwind/after the last call); an unwind leaves
    // the flag set.

    wrapped_u64!(new_lens_flares, a_game_module_render_lens_flares);

    #[test]
    fn game_module_render_lens_flares_boundary() {
        fakes::boundary_mapped(
            new_lens_flares,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0022_c790);
                fill(c, &mut r, SELF, 0x40 / 4);
                put32(c, SELF + GM_LENS_FX, LENSFX);
                put32(
                    c,
                    LENSFX + LENS_FX_RENDERING,
                    if seed % 2 == 0 { 0 } else { 1 },
                );
                let counts = [0u32, 1, 2, 0xffff_ffff];
                put32(c, WORLD + 0x7bc0, counts[pick_i(&mut r, counts.len())]);
                put32(c, WORLD + 0x7fc4, counts[pick_i(&mut r, counts.len())]);
                put32(c, WORLD + 0x7bc4, r.next_u32());
                put32(c, WORLD + 0x7fc8, r.next_u32());
                c.g[A0][0] = (if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | SELF as u64;
                c.g[A1][0] = (if seed % 3 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                }) | WORLD as u64;
                c.g[A2][0] = (if seed % 3 == 1 {
                    0x5555_0000_0000_0000u64
                } else {
                    0
                }) | VIEW as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus.write32(CFG_UNWIND, (seed / 2) % 5);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
