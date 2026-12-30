//! `gamerender` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gamerender-1`): the view-manager destructor, its camera reset and
//! stream-focus loops, the split-screen layout update, its constructor, and the game module
//! constructor.
//!
//! The view manager is the typed [`GameViewMan`] (`ssx3_game_base::view_man`): the constructor
//! adopts it before its first store, every other method reads and writes it through the
//! address-keyed helpers. The game module and the cameras are typed race objects; their vtable
//! words stay guest words. Calls into code that is still register-level go through `call_full`
//! by address with whole 64-bit argument lanes (same-unit calls included, so the call logs match
//! the generated bodies').
//!
//! Floats: the display-size conversions and the half-width multiply follow the generated
//! unsigned-to-float sequence (`(x >> 1) | (x & 1)`, `cvt.s.w`, double it when the low test is
//! negative) and the PS2 multiply order through [`FpuF32`], bit-exact for every value that
//! reaches view rectangles or camera far clips. The virtual camera init call receives the
//! same f12/f13/f14 lanes and `GameModule_ctor` does no float arithmetic. The old v0/v1/f20/f2
//! scratch leftovers are not reproduced.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! FPU/VU scratch leftovers, the stale argument registers left for callees that ignore them,
//! and event delivery at the old loop back edges (the loops are plain Rust loops). Kernel
//! services: none. No function is held out of `TYPED`.

use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{GameCamera, GameModule};
use ssx3_game_base::replay::replay_state;
use ssx3_game_base::section_cache::set_view_in_use;
use ssx3_game_base::view_man::{
    adopt_view_man, read_view_man, view_camera, view_count, with_view_man,
};
use ssx3_game_base::world::world_cache;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `operator delete(void*)` (0x317e50).
const DELETE: u32 = 0x0031_7e50;
/// `operator new(size, name, flags, d)` (0x317d70).
const OPERATOR_NEW: u32 = 0x0031_7d70;
/// `GameCamera_ctor(this, index)` (0x15dc70).
const CAMERA_CTOR: u32 = 0x0015_dc70;
/// `GameCamera_SetController(this, mode)` (0x15dfd8).
const CAMERA_SET_CONTROLLER: u32 = 0x0015_dfd8;
/// `GameCamera_UpdateStreamView(this)` (0x15ec98).
const UPDATE_STREAM_VIEW: u32 = 0x0015_ec98;
/// The game/module constructors.
const FADE_SCREEN_CTOR: u32 = 0x0023_1cd0;
const PAUSE_STATE_SET: u32 = 0x0024_4240;
const EVENT_START_STATE_CTOR: u32 = 0x0023_4188;
const FINISHLINE_STATE_CTOR: u32 = 0x0023_3c10;
const TRACK_START_STATE_CTOR: u32 = 0x0023_4ef8;
const SECTION_LOAD_STATE_CTOR: u32 = 0x0023_6868;
const USER_SELECT_STATE_CTOR: u32 = 0x0023_6208;

/// The `GameCamera` allocation tag (`0x480000 - 0x4ac8`) and flags.
const CAMERA_NAME: u64 = 0x0047_b538;
const CAMERA_SIZE: u64 = 0x0000_04b0;
const CAMERA_FLAGS: u64 = 0x2000_0000;

// --- Guest data, globals and layouts. ----------------------------------------------------------

/// `gp`-relative globals.
const GP_APP: i32 = -0x848;
const GP_DISPLAY: i32 = -0x854;
const GP_FAR_TWO_VIEWS: i32 = -0x51c8;
const GP_FAR_ONE_VIEW: i32 = -0x51c4;
const GP_FAR_DEFAULT: i32 = -0x51d4;
const GP_FAR_TWO_PLAYERS: i32 = -0x51d0;
const GP_CAMERA_FOV: i32 = -0x51cc;
const GP_MP_GAME: i32 = -0x488;
const GP_PAUSE_STACK: i32 = -0x69c;

/// `App`/`Game` chain offsets.
const APP_GAME: u32 = 0x84;

/// `PS2GraphicsMan::GetScreenWidth/Height` vtable slots.
const DISPLAY_VT: u32 = 0x10d8;
const DISPLAY_WIDTH_SLOT: u32 = 0x50;
const DISPLAY_HEIGHT_SLOT: u32 = 0x58;

/// `GameCamera` fields.
const CAM_VTABLE: u32 = 0x90;
const CAM_VSLOT_INIT: u32 = 0x10;
/// Controller vtable pointer and its `snapCurrent` slot (`delta` at +0x20, `fn` at +0x24).
const CONTROLLER_VTABLE: u32 = 0x14;
const CONTROLLER_SNAP_SLOT: u32 = 0x20;

/// `cGameState` object layout and `GameModule` fields.
const STATE_WORD_0: u32 = 0x00;
const STATE_WORD_4: u32 = 0x04;
const STATE_VTABLE: u32 = 0x0c;

const GM_VTABLE: u32 = 0x00;

const GM_STATE_PRE_RACE_LOAD: u32 = 0xb0;
const GM_STATE_PRE_RACE_MENU: u32 = 0xd0;
const GM_STATE_COUNTDOWN: u32 = 0xe0;
const GM_STATE_RACE: u32 = 0xf0;
const GM_STATE_FINISH: u32 = 0x100;
const GM_STATE_QUIT: u32 = 0x118;
const GM_STATE_RESULTS: u32 = 0x128;
const GM_STATE_IDLE: u32 = 0x138;
const GM_STATE_RESET_AI: u32 = 0x148;
const GM_STATE_RESET: u32 = 0x158;
const GM_STATE_EVENT_SWITCH: u32 = 0x178;
const GM_STATE_FINISH_CINEMATIC: u32 = 0x18c;
const GM_STATE_RESTART_RACE: u32 = 0x19c;
const GM_STATE_EVENT_SELECT: u32 = 0x1b8;
const GM_STATE_WARP_TO_EVENT: u32 = 0x1dc;
const GM_STATE_REPLAY: u32 = 0x1ec;

/// The vtables written by the constructor.
const GAME_VTABLE: u32 = 0x0047_d110;
const GAMESTATE_VTABLE: u32 = 0x0047_d6e8;
const PRE_RACE_MENU_VTABLE: u32 = 0x0047_d270;
const COUNTDOWN_VTABLE: u32 = 0x0047_d4d8;
const RACE_VTABLE: u32 = 0x0047_d480;
const QUIT_VTABLE: u32 = 0x0047_d690;
const RESULTS_VTABLE: u32 = 0x0047_d218;
const IDLE_VTABLE: u32 = 0x0047_d638;
const RESET_AI_VTABLE: u32 = 0x0047_d588;
const FINISH_CINEMATIC_VTABLE: u32 = 0x0047_d1c0;
const RESTART_RACE_VTABLE: u32 = 0x0047_d3d0;
const WARP_TO_EVENT_VTABLE: u32 = 0x0047_d378;
const REPLAY_VTABLE: u32 = 0x0047_d168;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_at(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn read_gp32(c: &mut Cpu, off: i32) -> u32 {
    let a = gp_at(c, off);
    c.lw(a) as u32
}

#[inline]
fn read_gp_bits(c: &mut Cpu, off: i32) -> u32 {
    let a = gp_at(c, off);
    c.bus.read32(a)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// Call a guest v-table slot (`{ i16 delta; i16; u32 fn }` at `vtable + slot`) with the
/// adjusted `this` and extra whole arguments.
fn call_virtual(c: &mut Cpu, vtable: u32, slot: u32, object: u32, extra: &[u64]) -> R<u64> {
    let at = vtable.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let method = c.lw(at.wrapping_add(4)) as u32;
    let mut regs = [0u64; 8];
    regs[0] = sx(object.wrapping_add(delta));
    for (i, v) in extra.iter().enumerate() {
        regs[1 + i] = *v;
    }
    call_full(c, method, regs)
}

/// The generated unsigned-int-to-float sequence: if `v0` tested as a signed 64-bit value is
/// negative, `(low >> 1) | (low & 1)` is converted and doubled; otherwise the low word is
/// converted directly.
#[inline]
fn screen_to_float(v0: u64) -> FpuF32 {
    let low = v0 as u32;
    if (v0 as i64) < 0 {
        let half = (low >> 1) | (low & 1);
        let f = FpuF32::from_i32(half as i32);
        f + f
    } else {
        FpuF32::from_i32(low as i32)
    }
}

// --- GameViewMan_dtor (0x0022e730). ------------------------------------------------------------

/// `void GameViewMan_dtor(self, flags)` (0x22e730): destroy each non-null player camera
/// (`PlayerCamera[i]` for `i < m_uiNumPlayers`, the count read again after each destructor)
/// through its vtable slot `+8` with flags 3, clear `m_uiNumView`, and delete `self` when bit 0
/// of `flags` is set. A count past the two cameras reads the neighbouring words, as the old body.
pub fn game_view_man_dtor(c: &mut Cpu, this_full: u64, flags: u64) -> R<()> {
    let this = this_full as u32;
    let count = read_view_man(c, this, |v| v.num_players);
    if count != 0 {
        let mut i: u32 = 0;
        loop {
            let entry = view_camera(c, this, i);
            if entry != 0 {
                let vt = c.lw(entry.wrapping_add(CAM_VTABLE)) as u32;
                let delta = c.lh(vt.wrapping_add(0x08)) as u32;
                let method = c.lw(vt.wrapping_add(0x0c)) as u32;
                call_full(
                    c,
                    method,
                    [sx(entry.wrapping_add(delta)), 3, 0, 0, 0, 0, 0, 0],
                )?;
            }
            i = i.wrapping_add(1);
            let count_now = read_view_man(c, this, |v| v.num_players);
            if !(sx(i) < sx(count_now)) {
                break;
            }
        }
    }
    with_view_man(c, this, |v| v.num_view = 0);
    if flags & 1 != 0 {
        call_full(c, DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- GameViewMan_ResetCameras (0x0022e7c8). ----------------------------------------------------

/// `void GameViewMan_ResetCameras(self)` (0x22e7c8): ask each active view camera's controller
/// to snap (`controller->vt[4](controller + delta)`).
pub fn game_view_man_reset_cameras(c: &mut Cpu, this: u32) -> R<()> {
    if view_count(c, this) == 0 {
        return Ok(());
    }
    let mut cam = view_camera(c, this, 0);
    let mut i: u32 = 0;
    loop {
        i = i.wrapping_add(1);
        let controller = c.read_object::<GameCamera, _>(cam, |g| g.controller);
        let vt = c.lw(controller.wrapping_add(CONTROLLER_VTABLE)) as u32;
        call_virtual(c, vt, CONTROLLER_SNAP_SLOT, controller, &[])?;
        // The count is read again after each snap; the next camera after the test.
        if !(sx(i) < sx(view_count(c, this))) {
            return Ok(());
        }
        cam = view_camera(c, this, i);
    }
}

// --- GameViewMan_PrefetchViews (0x0022e8b8). ---------------------------------------------------

/// `void GameViewMan_PrefetchViews(self)` (0x22e8b8): tell the streamer where every active view
/// camera looks (`GameCamera_UpdateStreamView` for views `0..count`).
pub fn game_view_man_prefetch_views(c: &mut Cpu, this: u32) -> R<()> {
    if view_count(c, this) == 0 {
        return Ok(());
    }
    let mut cam = view_camera(c, this, 0);
    let mut i: u32 = 0;
    loop {
        i = i.wrapping_add(1);
        call_full(c, UPDATE_STREAM_VIEW, [sx(cam), 0, 0, 0, 0, 0, 0, 0])?;
        // The count is read again after each call; the next camera after the test.
        if !(sx(i) < sx(view_count(c, this))) {
            return Ok(());
        }
        cam = view_camera(c, this, i);
    }
}

// --- GameViewMan_UpdateSplitScreen (0x0022e550). ----------------------------------------------

/// `void GameViewMan_UpdateSplitScreen(self)` (0x22e550): when the game state changed and no
/// replay is playing, store it, lay the views out (one full-screen view, or two half-width
/// views for states 3..5) from the display width/height, and clear the unused stream-focus
/// slots.
pub fn game_view_man_update_split_screen(c: &mut Cpu, this: u32) -> R<()> {
    let app = read_gp32(c, GP_APP);
    let game = c.lw(app.wrapping_add(APP_GAME)) as u32;
    let stored = read_view_man(c, this, |v| v.gf_state);
    let mode = c.read_object::<GameModule, _>(game, |g| g.current_state_id);
    if stored == mode {
        return Ok(());
    }
    let replay_ptr = c.read_object::<GameModule, _>(game, |g| g.replay);
    let replay = replay_state(c, replay_ptr) as i32 as i64;
    let busy = replay != 0 && replay < 10;
    if busy {
        return Ok(());
    }
    let players = with_view_man(c, this, |v| {
        v.gf_state = mode;
        v.num_players
    });
    if players == 1 {
        return Ok(());
    }

    let display = read_gp32(c, GP_DISPLAY);
    let vt = c.lw(display.wrapping_add(DISPLAY_VT)) as u32;
    let width_v0 = call_virtual(c, vt, DISPLAY_WIDTH_SLOT, display, &[])?;
    let display2 = read_gp32(c, GP_DISPLAY);
    let width = screen_to_float(width_v0);
    let vt2 = c.lw(display2.wrapping_add(DISPLAY_VT)) as u32;
    let height_v0 = call_virtual(c, vt2, DISPLAY_HEIGHT_SLOT, display2, &[])?;
    let height = screen_to_float(height_v0);

    let m = i64::from(read_view_man(c, this, |v| v.gf_state));
    let below_six = m < 6;
    let below_three = m < 3;
    let bits = f32::from_bits;
    if below_six && !below_three {
        let cam0 = view_camera(c, this, 0);
        let half = width * FpuF32(0x3f00_0000);
        let far = FpuF32(read_gp_bits(c, GP_FAR_TWO_VIEWS));
        with_view_man(c, this, |v| {
            v.num_view = 2;
            v.current_view = 0;
            v.view_rect[0] = [0.0, 0.0, bits(half.0), bits(height.0)];
            v.view_rect[1] = [bits(half.0), 0.0, bits(half.0), bits(height.0)];
        });
        c.object::<GameCamera>(cam0).max_far = far.0;
        let cam1 = view_camera(c, this, 1);
        c.object::<GameCamera>(cam1).max_far = far.0;
    } else {
        let cam0 = view_camera(c, this, 0);
        let far = FpuF32(read_gp_bits(c, GP_FAR_ONE_VIEW));
        with_view_man(c, this, |v| {
            v.num_view = 1;
            v.current_view = 0;
            v.view_rect[0] = [0.0, 0.0, bits(width.0), bits(height.0)];
        });
        c.object::<GameCamera>(cam0).max_far = far.0;
    }

    let views = view_count(c, this);
    let app2 = read_gp32(c, GP_APP);
    if views != 1 {
        let game = c.lw(app2.wrapping_add(APP_GAME)) as u32;
        let world = c.read_object::<GameModule, _>(game, |g| g.world);
        let cache = world_cache(c, world);
        set_view_in_use(c, cache, 0, false);
        set_view_in_use(c, cache, 1, false);
    } else {
        let cam1 = view_camera(c, this, 1);
        let app3 = read_gp32(c, GP_APP);
        let index = c.read_object::<GameCamera, _>(cam1, |g| g.stream_focus_id) as u32;
        let game = c.lw(app3.wrapping_add(APP_GAME)) as u32;
        let world = c.read_object::<GameModule, _>(game, |g| g.world);
        let cache = world_cache(c, world);
        set_view_in_use(c, cache, index, false);
    }
    Ok(())
}

// --- GameViewMan_ctor (0x0022e3b8). ------------------------------------------------------------

/// `GameViewMan* GameViewMan_ctor(self, count)` (0x22e3b8): create up to two cameras (far clip
/// 30000, or 20000 from two players on), initialise and select controller 2 for each, and
/// store the screen width/height in the first view rectangle. Returns `self` whole 64-bit.
pub fn game_view_man_ctor(c: &mut Cpu, this_full: u64, count: u64) -> R<u64> {
    let this = this_full as u32;
    adopt_view_man(c, this);
    let far = if count < 2 {
        FpuF32(read_gp_bits(c, GP_FAR_DEFAULT))
    } else {
        FpuF32(read_gp_bits(c, GP_FAR_TWO_PLAYERS))
    };
    with_view_man(c, this, |v| v.num_players = count as u32);

    for i in 0..2u32 {
        let stored = read_view_man(c, this, |v| v.num_players);
        let index = sx(i);
        if index < sx(stored) {
            let alloc = call_full(
                c,
                OPERATOR_NEW,
                [CAMERA_SIZE, CAMERA_NAME, CAMERA_FLAGS, 0, 0, 0, 0, 0],
            )?;
            let camera_full = call_full(c, CAMERA_CTOR, [alloc, index, 0, 0, 0, 0, 0, 0])?;
            with_view_man(c, this, |v| v.cameras[i as usize] = camera_full as u32);
            let camera = camera_full as u32;
            let vt = c.lw(camera.wrapping_add(CAM_VTABLE)) as u32;
            let fov = read_gp_bits(c, GP_CAMERA_FOV);
            c.f[12] = fov;
            c.f[13] = 0x41f0_0000;
            c.f[14] = far.0;
            call_virtual(c, vt, CAM_VSLOT_INIT, camera, &[index])?;
            // Read again after the init, as the old body did.
            let camera_now = view_camera(c, this, i);
            call_full(
                c,
                CAMERA_SET_CONTROLLER,
                [sx(camera_now), 2, 0, 0, 0, 0, 0, 0],
            )?;
        } else {
            with_view_man(c, this, |v| v.cameras[i as usize] = 0);
        }
    }

    with_view_man(c, this, |v| {
        v.gf_state = 0;
        v.num_view = 1;
        v.current_view = 0;
    });

    let display = read_gp32(c, GP_DISPLAY);
    let vt = c.lw(display.wrapping_add(DISPLAY_VT)) as u32;
    let width_v0 = call_virtual(c, vt, DISPLAY_WIDTH_SLOT, display, &[])?;
    let display2 = read_gp32(c, GP_DISPLAY);
    let width = screen_to_float(width_v0);
    let vt2 = c.lw(display2.wrapping_add(DISPLAY_VT)) as u32;
    let height_v0 = call_virtual(c, vt2, DISPLAY_HEIGHT_SLOT, display2, &[])?;
    let height = screen_to_float(height_v0);

    with_view_man(c, this, |v| {
        v.view_rect[0] = [0.0, 0.0, f32::from_bits(width.0), f32::from_bits(height.0)];
    });
    Ok(this_full)
}

// --- GameModule_ctor (0x0022e968). -------------------------------------------------------------

/// `Init_22E968`: base state fields, the shared `cGameState_mpGame` clear, and the vtable/id
/// overrides of one embedded game-flow state.
fn init_game_state(c: &mut Cpu, gp: u32, this: u32, off: u32, vtable: u32, id: u32) {
    let state = this.wrapping_add(off);
    c.sw(state.wrapping_add(STATE_VTABLE), GAMESTATE_VTABLE as u64);
    c.sw(state.wrapping_add(STATE_WORD_0), 0);
    c.sw(gp.wrapping_add(GP_MP_GAME as u32), 0);
    c.sw(state.wrapping_add(STATE_VTABLE), vtable as u64);
    c.sw(state.wrapping_add(STATE_WORD_4), 0);
    c.sw(state.wrapping_add(STATE_WORD_0), id as u64);
}

/// `GameModule* GameModule_ctor(self)` (0x22e968): construct the in-game module and its
/// embedded game-flow states, clear the subsystem pointers and the two player transition /
/// splash manager arrays, and return `self` whole 64-bit.
pub fn game_module_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;

    call_full(c, FADE_SCREEN_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    {
        let m = c.object::<GameModule>(this);
        m.ai = 0;
        m.debug_font = 0;
    }
    c.sw(this.wrapping_add(GM_VTABLE), GAME_VTABLE as u64);
    {
        let m = c.object::<GameModule>(this);
        m.ui_engine = 0;
        m.input_sync = 0;
    }
    c.sw(gp.wrapping_add(GP_PAUSE_STACK as u32), 0);
    call_full(c, PAUSE_STATE_SET, [0, 0, 0, 0, 0, 0, 0, 0])?;
    c.object::<GameModule>(this).view_man = 0;

    call_full(
        c,
        EVENT_START_STATE_CTOR,
        [
            sx(this.wrapping_add(GM_STATE_PRE_RACE_LOAD)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    init_game_state(c, gp, this, GM_STATE_PRE_RACE_MENU, PRE_RACE_MENU_VTABLE, 3);
    init_game_state(c, gp, this, GM_STATE_COUNTDOWN, COUNTDOWN_VTABLE, 4);
    init_game_state(c, gp, this, GM_STATE_RACE, RACE_VTABLE, 5);
    call_full(
        c,
        FINISHLINE_STATE_CTOR,
        [sx(this.wrapping_add(GM_STATE_FINISH)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    init_game_state(c, gp, this, GM_STATE_QUIT, QUIT_VTABLE, 8);
    init_game_state(c, gp, this, GM_STATE_RESULTS, RESULTS_VTABLE, 8);
    init_game_state(c, gp, this, GM_STATE_IDLE, IDLE_VTABLE, 11);
    init_game_state(c, gp, this, GM_STATE_RESET_AI, RESET_AI_VTABLE, 10);
    call_full(
        c,
        TRACK_START_STATE_CTOR,
        [sx(this.wrapping_add(GM_STATE_RESET)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        SECTION_LOAD_STATE_CTOR,
        [
            sx(this.wrapping_add(GM_STATE_EVENT_SWITCH)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    init_game_state(
        c,
        gp,
        this,
        GM_STATE_FINISH_CINEMATIC,
        FINISH_CINEMATIC_VTABLE,
        7,
    );

    // NextHeat/RestartRace state at +0x19c: base vtable, then its vtable and local words.
    let restart = this.wrapping_add(GM_STATE_RESTART_RACE);
    c.sw(restart.wrapping_add(STATE_VTABLE), GAMESTATE_VTABLE as u64);
    c.sw(restart.wrapping_add(STATE_WORD_0), 0);
    c.sw(gp.wrapping_add(GP_MP_GAME as u32), 0);
    c.sw(restart.wrapping_add(0x04), 3);
    c.sw(restart.wrapping_add(0x14), 0);
    c.sw(restart.wrapping_add(0x18), 0);
    c.sw(
        restart.wrapping_add(STATE_VTABLE),
        RESTART_RACE_VTABLE as u64,
    );
    c.sw(restart.wrapping_add(STATE_WORD_0), 1);
    call_full(
        c,
        USER_SELECT_STATE_CTOR,
        [
            sx(this.wrapping_add(GM_STATE_EVENT_SELECT)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    init_game_state(
        c,
        gp,
        this,
        GM_STATE_WARP_TO_EVENT,
        WARP_TO_EVENT_VTABLE,
        10,
    );
    init_game_state(c, gp, this, GM_STATE_REPLAY, REPLAY_VTABLE, 4);
    {
        let m = c.object::<GameModule>(this);
        m.pause_owner = -1;
        m.controller_unplugged = 0;
    }
    {
        let m = c.object::<GameModule>(this);
        m.transition_man = [0; 2];
        m.splash_manager = [0; 2];
    }
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_game_view_man_dtor(c: &mut Cpu) {
    adapt(c, e_game_view_man_dtor)
}

fn e_game_view_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    game_view_man_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_view_man_reset_cameras(c: &mut Cpu) {
    adapt(c, e_game_view_man_reset_cameras)
}

fn e_game_view_man_reset_cameras(c: &mut Cpu, a: &Args) -> Done {
    game_view_man_reset_cameras(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_game_view_man_prefetch_views(c: &mut Cpu) {
    adapt(c, e_game_view_man_prefetch_views)
}

fn e_game_view_man_prefetch_views(c: &mut Cpu, a: &Args) -> Done {
    game_view_man_prefetch_views(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_game_view_man_update_split_screen(c: &mut Cpu) {
    adapt(c, e_game_view_man_update_split_screen)
}

fn e_game_view_man_update_split_screen(c: &mut Cpu, a: &Args) -> Done {
    game_view_man_update_split_screen(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_game_view_man_ctor(c: &mut Cpu) {
    adapt(c, e_game_view_man_ctor)
}

fn e_game_view_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_view_man_ctor(c, a.d(0), a.d(1))?))
}

fn a_game_module_ctor(c: &mut Cpu) {
    adapt(c, e_game_module_ctor)
}

fn e_game_module_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_module_ctor(c, a.d(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// GameViewMan_UpdateSplitScreen called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_view_man_update_split_screen(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_view_man_update_split_screen)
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
        let r = game_view_man_update_split_screen(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameViewMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_view_man_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e730;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_view_man_dtor)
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
        let r = game_view_man_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameViewMan_ResetCameras called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_view_man_reset_cameras(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e7c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_view_man_reset_cameras)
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
        let r = game_view_man_reset_cameras(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameViewMan_PrefetchViews called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_view_man_prefetch_views(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e8b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_view_man_prefetch_views)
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
        let r = game_view_man_prefetch_views(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameViewMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_view_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0022e3b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_view_man_ctor)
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
        let r = game_view_man_ctor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_e730, a_game_view_man_dtor, "GameViewMan_dtor"),
    (
        0x0022_e7c8,
        a_game_view_man_reset_cameras,
        "GameViewMan_ResetCameras",
    ),
    (
        0x0022_e8b8,
        a_game_view_man_prefetch_views,
        "GameViewMan_PrefetchViews",
    ),
    (
        0x0022_e550,
        a_game_view_man_update_split_screen,
        "GameViewMan_UpdateSplitScreen",
    ),
    (0x0022_e3b8, a_game_view_man_ctor, "GameViewMan_ctor"),
    (0x0022_e968, a_game_module_ctor, "GameModule_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::view_man::{CAMERAS, GameViewMan, NUM_VIEW};
    use ssx3_game_base::world::World;

    /// `cGameViewMan`'s `m_uiNumPlayers` and `m_GFState` (the fixtures write the raw words).
    const NUM_PLAYERS: u32 = 0x00;
    const GF_STATE: u32 = 0x0c;

    /// Guest offsets the fixtures write (the code reads them through the typed structs).
    const CAM_CONTROLLER: u32 = 0xa0;
    const CAM_VIEW_INDEX: u32 = 0xb0;
    const CAM_FAR_CLIP: u32 = 0x14;
    const GAME_STATE: u32 = 0x214;
    const GAME_REPLAY: u32 = 0x28;
    const GAME_WORLD: u32 = 0x10;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x3500;
    const MAGIC: u32 = 0x5e24_0021;

    /// This module's private fixture range: DATA + 0xf0_0000 .. DATA + 0xf4_0000.
    const F: u32 = DATA + 0xf0_0000;
    const RESULT: u32 = F;
    const CTRL_WIDTH: u32 = F + 0x100;
    const CTRL_HEIGHT: u32 = F + 0x104;
    const CTRL_ALLOC_NEXT: u32 = F + 0x108;
    const CTRL_SWAP_DISPLAY: u32 = F + 0x10c;
    const REC_INIT: u32 = F + 0x200;
    const SELF: u32 = F + 0x1000;
    const CAM_BASE: u32 = F + 0x4000;
    const CAM_VT: u32 = F + 0x5000;
    // The display objects keep their vtable pointer at +0x10d8.
    const DISPLAY: u32 = F + 0x1_0000;
    const DVT: u32 = F + 0x1_2000;
    const SECOND_DISPLAY: u32 = F + 0x1_4000;
    const SECOND_DVT: u32 = F + 0x1_6000;
    const APP: u32 = F + 0x1_8000;
    const GAME: u32 = F + 0x1_8100;
    const REPLAY: u32 = F + 0x1_8200;
    const SLOTS: u32 = F + 0x1_c000;
    const TABLE: u32 = F + 0x1_9000;
    const GM: u32 = F + 0x2_0000;

    /// The real v-table implementations the display/camera fakes stand in for.
    const CAMERA_INIT: u32 = 0x0015_de60;
    const GET_SCREEN_WIDTH: u32 = 0x0039_5330;
    const GET_SCREEN_HEIGHT: u32 = 0x0039_5350;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($fake:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(fake_delete, 0x0031_7e50, s10, f_00317e50__generated);
    gated_fake!(fake_update_focus, 0x0015_ec98, s01, f_0015ec98__generated);
    gated_fake!(fake_set_controller, 0x0015_dfd8, s01, f_0015dfd8__generated);
    gated_fake!(fake_fade_screen, 0x0023_1cd0, s06, f_00231cd0__generated);
    gated_fake!(fake_pause_set, 0x0024_4240, s06, f_00244240__generated);
    gated_fake!(fake_event_start, 0x0023_4188, s06, f_00234188__generated);
    gated_fake!(fake_finishline, 0x0023_3c10, s06, f_00233c10__generated);
    gated_fake!(fake_track_start, 0x0023_4ef8, s06, f_00234ef8__generated);
    gated_fake!(fake_section_load, 0x0023_6868, s06, f_00236868__generated);
    gated_fake!(fake_user_select, 0x0023_6208, s06, f_00236208__generated);

    /// `operator new`: answer the next camera block in the fixture and advance its counter.
    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_7d70, ra);
        if c.pc == ra {
            let n = c.bus.read32(CTRL_ALLOC_NEXT);
            put32(c, CTRL_ALLOC_NEXT, n.wrapping_add(1));
            c.g[V0][0] = sx(CAM_BASE + 0x100 * (n & 3));
        }
    }

    /// `GameCamera_ctor`: return its `this` in `v0`.
    fn fake_camera_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0015_dc70, ra);
        if c.pc == ra {
            c.g[V0][0] = c.g[A0][0];
        }
    }

    /// `GameCamera_Init`: record the integer index and the three float lanes (`f14` is not in
    /// the boundary oracle's call log) into the fixture.
    fn fake_camera_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0015_de60, ra);
        if c.pc == ra {
            let idx = (c.g[A1][0] as u32) & 1;
            let base = REC_INIT + idx * 0x20;
            put32(c, base, c.g[A0][0] as u32);
            put32(c, base + 4, c.g[A1][0] as u32);
            put32(c, base + 8, c.f[12]);
            put32(c, base + 12, c.f[13]);
            put32(c, base + 16, c.f[14]);
        }
    }

    /// `GetScreenWidth`: answer the fixture word; optionally point the display global at the
    /// second display so the caller must reload it before the height call.
    fn fake_get_width(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0039_5330, ra);
        if c.pc == ra {
            c.g[V0][0] = sx(c.bus.read32(CTRL_WIDTH));
            let swap = c.bus.read32(CTRL_SWAP_DISPLAY);
            if swap != 0 {
                let a = gp_at(c, GP_DISPLAY);
                c.bus.write32(a, swap);
            }
        }
    }

    /// `GetScreenHeight`: answer the fixture word.
    fn fake_get_height(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0039_5350, ra);
        if c.pc == ra {
            c.g[V0][0] = sx(c.bus.read32(CTRL_HEIGHT));
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7e50, fake_delete);
            hook(0x0015_ec98, fake_update_focus);
            hook(0x0039_5330, fake_get_width);
            hook(0x0039_5350, fake_get_height);
            hook(0x0031_7d70, fake_operator_new);
            hook(0x0015_dc70, fake_camera_ctor);
            hook(0x0015_de60, fake_camera_init);
            hook(0x0015_dfd8, fake_set_controller);
            hook(0x0023_1cd0, fake_fade_screen);
            hook(0x0024_4240, fake_pause_set);
            hook(0x0023_4188, fake_event_start);
            hook(0x0023_3c10, fake_finishline);
            hook(0x0023_4ef8, fake_track_start);
            hook(0x0023_6868, fake_section_load);
            hook(0x0023_6208, fake_user_select);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn display_pair(c: &mut Cpu, display: u32, vt: u32, r: &mut Rng) {
        let dw = (r.next_u32() % 0x40) as i16 - 0x20;
        let dh = (r.next_u32() % 0x40) as i16 - 0x20;
        put32(c, display + DISPLAY_VT, vt);
        put16(c, vt + DISPLAY_WIDTH_SLOT, dw as u16);
        put32(c, vt + DISPLAY_WIDTH_SLOT + 4, GET_SCREEN_WIDTH);
        put16(c, vt + DISPLAY_HEIGHT_SLOT, dh as u16);
        put32(c, vt + DISPLAY_HEIGHT_SLOT + 4, GET_SCREEN_HEIGHT);
    }

    // --- GameViewMan_dtor. --------------------------------------------------------------------
    // Branches: count 0 (loop skipped), 1..2 with null and non-null entries (virtual slot +8,
    // flags 3, signed delta), free flag low bit 0 vs 1 (operator delete called with the whole
    // incoming `this`), and loop back edge. The event back edge and unwind returns are not
    // reached (events never due; `fake_det` always returns).

    fn new_dtor(c: &mut Cpu) {
        a_game_view_man_dtor(c);
    }

    #[test]
    fn game_view_man_dtor_boundary() {
        fakes::boundary(new_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0022_e730);
            let this_low = SELF;
            let this = ptr_hi(this_low, high_bits(&mut r, seed));
            let count = seed % 3;
            put32(c, this_low + NUM_PLAYERS, count);
            for i in 0..3u32 {
                let entry = if (seed >> (i + 1)) & 1 == 0 {
                    0
                } else {
                    F + 0x2000 + 0x100 * i
                };
                put32(c, this_low + CAMERAS + 4 * i, entry);
                if entry != 0 {
                    let vt = F + 0x3000 + 0x40 * i;
                    let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                    put32(c, entry + CAM_VTABLE, vt);
                    put16(c, vt + 0x08, delta as u16);
                    put32(c, vt + 0x0c, fakes::FAKE + 0x10 * i);
                }
            }
            put32(c, this_low + 0x10, r.next_u32());
            c.g[A0][0] = this;
            let flags = (high_bits(&mut r, seed ^ 1) & !1u64) | (seed % 2) as u64;
            c.g[A1][0] = flags;
            // Half of the seeds run over a live typed manager (stale guest bytes).
            if (seed / 6) % 2 == 1 {
                adopt_stale::<GameViewMan>(c, this_low);
            }
        });
    }

    // --- GameViewMan_ResetCameras. ------------------------------------------------------------
    // Branches: view count 0 (loop skipped) vs 1..2 (controller chain +0xa0 -> +0x14 vtable,
    // slot +0x20 with signed delta), loop back edge. Event and unwind branches are not reached.

    fn new_reset_cameras(c: &mut Cpu) {
        a_game_view_man_reset_cameras(c);
    }

    #[test]
    fn game_view_man_reset_cameras_boundary() {
        fakes::boundary(new_reset_cameras, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0022_e7c8);
            let this_low = SELF;
            let this = ptr_hi(this_low, high_bits(&mut r, seed));
            let count = seed % 3;
            put32(c, this_low + NUM_VIEW, count);
            for i in 0..3u32 {
                let cam = F + 0x2000 + 0x100 * i;
                let controller = F + 0x3000 + 0x100 * i;
                let vt = F + 0x4000 + 0x40 * i;
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                put32(c, this_low + CAMERAS + 4 * i, cam);
                put32(c, cam + CAM_CONTROLLER, controller);
                put32(c, controller + CONTROLLER_VTABLE, vt);
                put16(c, vt + CONTROLLER_SNAP_SLOT, delta as u16);
                put32(c, vt + CONTROLLER_SNAP_SLOT + 4, fakes::FAKE + 0x10 * i);
            }
            c.g[A0][0] = this;
            if (seed / 6) % 2 == 1 {
                adopt_stale::<GameViewMan>(c, this_low);
            }
        });
    }

    // --- GameViewMan_PrefetchViews. -----------------------------------------------------------
    // Branches: view count 0 (loop skipped) vs 1..3 (one call per view, whole view pointer in
    // a0), loop back edge. Event and unwind branches are not reached.

    fn new_prefetch_views(c: &mut Cpu) {
        a_game_view_man_prefetch_views(c);
    }

    #[test]
    fn game_view_man_prefetch_views_boundary() {
        fakes::boundary(new_prefetch_views, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0022_e8b8);
            let this_low = SELF;
            let this = ptr_hi(this_low, high_bits(&mut r, seed));
            let count = seed % 4;
            put32(c, this_low + NUM_VIEW, count);
            for i in 0..3u32 {
                let cam = F + 0x2000 + 0x100 * i;
                put32(c, this_low + CAMERAS + 4 * i, cam);
                put32(c, cam + 0x04, r.next_u32());
            }
            c.g[A0][0] = this;
            if (seed / 8) % 2 == 1 {
                adopt_stale::<GameViewMan>(c, this_low);
            }
        });
    }

    // --- GameViewMan_UpdateSplitScreen. -------------------------------------------------------
    // Branches: stored mode equal vs different; replay word 0, 1..9 (busy), >=10, negative;
    // count 1 (early return after the mode store) vs other; width/height results positive and
    // negative (the unsigned-to-float doubling path); mode <3, 3..5 (two half-width views),
    // >=6 and negative (single view); display reloaded/swapped after the width call; one-view
    // clear via cam1->index*0x50 vs two-view clears of both fixed offsets. Events are never
    // due in the fixture.

    fn new_update_split_screen(c: &mut Cpu) {
        a_game_view_man_update_split_screen(c);
    }

    #[test]
    fn game_view_man_update_split_screen_boundary() {
        fakes::boundary(new_update_split_screen, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0022_e550);
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(c, gp_at(c, GP_APP), APP);
            put32(c, APP + APP_GAME, GAME);
            let modes = [
                0u32,
                1,
                2,
                3,
                4,
                5,
                6,
                7,
                8,
                9,
                10,
                20,
                0xffff_ffff,
                0x7fff_ffff,
                0x8000_0000,
            ];
            let mode = modes[(seed / 7) as usize % modes.len()];
            put32(c, GAME + GAME_STATE, mode);
            put32(
                c,
                SELF + GF_STATE,
                if seed % 9 == 0 {
                    mode
                } else {
                    mode.wrapping_add(1)
                },
            );
            let replay_words = [0u32, 1, 5, 9, 10, 20, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff];
            put32(c, GAME + GAME_REPLAY, REPLAY);
            put32(
                c,
                REPLAY,
                replay_words[(seed / 3) as usize % replay_words.len()],
            );
            if seed % 2 == 0 {
                ssx3_game_base::replay::adopt_replay(c, REPLAY);
            }
            let counts = [0u32, 2, 1];
            put32(
                c,
                SELF + NUM_PLAYERS,
                counts[(seed / 5) as usize % counts.len()],
            );
            put32(c, SELF + CAMERAS, CAM_BASE);
            put32(c, SELF + CAMERAS + 4, CAM_BASE + 0x100);
            let width_words = [0x500u32, 0xffff_ffff, 0x8000_0001, 0x280, 0x8000_0000, 0];
            let height_words = [0x2d0u32, 0xffff_ffff, 0x8000_0001, 1, 0x7fff_ffff];
            put32(
                c,
                CTRL_WIDTH,
                width_words[(seed / 11) as usize % width_words.len()],
            );
            put32(
                c,
                CTRL_HEIGHT,
                height_words[(seed / 13) as usize % height_words.len()],
            );
            display_pair(c, DISPLAY, DVT, &mut r);
            display_pair(c, SECOND_DISPLAY, SECOND_DVT, &mut r);
            put32(
                c,
                CTRL_SWAP_DISPLAY,
                if seed % 5 == 0 { SECOND_DISPLAY } else { 0 },
            );
            put32(c, gp_at(c, GP_DISPLAY), DISPLAY);
            put32(
                c,
                gp_at(c, GP_FAR_TWO_VIEWS),
                if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    20000.0f32.to_bits()
                },
            );
            put32(
                c,
                gp_at(c, GP_FAR_ONE_VIEW),
                if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    30000.0f32.to_bits()
                },
            );
            put32(c, CAM_BASE + CAM_VIEW_INDEX, r.next_u32() % 2);
            put32(c, CAM_BASE + 0x100 + CAM_VIEW_INDEX, r.next_u32() % 2);
            put32(c, CAM_BASE + CAM_FAR_CLIP, r.next_u32());
            put32(c, CAM_BASE + 0x100 + CAM_FAR_CLIP, r.next_u32());
            put32(c, GAME + GAME_WORLD, SLOTS);
            put32(c, SLOTS, TABLE);
            hold_live::<World>(c, SLOTS);
            fill(c, &mut r, TABLE + 0x200, 0x80);
            c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            if (seed / 17) % 2 == 1 {
                adopt_stale::<GameViewMan>(c, SELF);
            }
        });
    }

    // --- GameViewMan_ctor. --------------------------------------------------------------------
    // Branches: player count 0/1 (far clip from gp-0x51d4) vs 2+ (gp-0x51d0), including high
    // 64-bit counts whose stored low word differs; per-slot alloc vs null store; camera virtual
    // init slot delta, f12/f13/f14 lanes (f14 recorded in the fixture); display reload and
    // width/height positive and negative conversion; whole-64-bit return. Events are never due.

    fn new_view_ctor(c: &mut Cpu) {
        a_game_view_man_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn game_view_man_ctor_boundary() {
        fakes::boundary(new_view_ctor, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0022_e3b8);
            let this_low = SELF;
            let this = ptr_hi(this_low, high_bits(&mut r, seed));
            let counts = [
                0u64,
                1,
                2,
                3,
                0xffff_ffff,
                0x0000_0001_0000_0000,
                0xffff_ffff_0000_0002,
                0x0000_0002_0000_0001,
            ];
            let count = counts[(seed / 3) as usize % counts.len()];
            fill(c, &mut r, this_low, 0x40 / 4);
            put32(c, gp_at(c, GP_FAR_DEFAULT), r.edge_f32());
            put32(c, gp_at(c, GP_FAR_TWO_PLAYERS), r.edge_f32());
            put32(c, gp_at(c, GP_CAMERA_FOV), r.edge_f32());
            for idx in 0..2u32 {
                let cam = CAM_BASE + 0x100 * idx;
                put32(c, cam + CAM_VTABLE, CAM_VT);
            }
            let delta = (r.next_u32() % 0x80) as i16 - 0x40;
            put16(c, CAM_VT + CAM_VSLOT_INIT, delta as u16);
            put32(c, CAM_VT + CAM_VSLOT_INIT + 4, CAMERA_INIT);
            let width_words = [0x500u32, 0xffff_ffff, 0x8000_0001, 0x280, 0x8000_0000, 0];
            let height_words = [0x2d0u32, 0xffff_ffff, 0x8000_0001, 1, 0x7fff_ffff];
            put32(
                c,
                CTRL_WIDTH,
                width_words[(seed / 5) as usize % width_words.len()],
            );
            put32(
                c,
                CTRL_HEIGHT,
                height_words[(seed / 7) as usize % height_words.len()],
            );
            display_pair(c, DISPLAY, DVT, &mut r);
            display_pair(c, SECOND_DISPLAY, SECOND_DVT, &mut r);
            put32(
                c,
                CTRL_SWAP_DISPLAY,
                if seed % 5 == 0 { SECOND_DISPLAY } else { 0 },
            );
            put32(c, gp_at(c, GP_DISPLAY), DISPLAY);
            put32(c, CTRL_ALLOC_NEXT, 0);
            c.g[A0][0] = this;
            c.g[A1][0] = count;
        });
    }

    // --- GameModule_ctor. ---------------------------------------------------------------------
    // Branches: all seven constructor/setup calls, every embedded state init (pre-race menu,
    // countdown, race, quit, results, idle, reset-ai, finish-cinematic, restart-race with its
    // local words, warp-to-event, replay-playback), the subsystem/global clears, the two
    // transition/splash clear iterations, whole-64-bit return. The loop back edge event delivery
    // is not reached in the boundary fixture (no event is due).

    fn new_module_ctor(c: &mut Cpu) {
        a_game_module_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn game_module_ctor_boundary() {
        fakes::boundary(new_module_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0022_e968);
            let self_low = GM;
            let this = ptr_hi(self_low, high_bits(&mut r, seed));
            fill(c, &mut r, self_low, 0x240 / 4);
            put32(c, gp_at(c, GP_PAUSE_STACK), r.next_u32() | 1);
            put32(c, gp_at(c, GP_MP_GAME), r.next_u32() | 1);
            c.g[A0][0] = this;
        });
    }
}
