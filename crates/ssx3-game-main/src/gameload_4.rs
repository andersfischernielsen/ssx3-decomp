//! `gameload_4` (main): `GameModule_Load` (0x22ebc8, C++ `cGame_load`) as a typed async job.
//!
//! The race's managers are built in the same order and with the same guest calls as the
//! register-level body, but the locals are Rust values, the guest objects stay in their original
//! layouts and are reached through the named offsets below, and the calls go through
//! [`gcall`]. The only awaits are the two waits (`AI_isAILoadedAndReady` in the replay set-up and
//! `cGame_isPreloadedStateReady`): a frame sleep instead of `THREAD_yieldticks(1)` /
//! `THREAD_yield(0)`. The register adapter in [`TYPED`] halts ("runs as a job"), as the worker's
//! native-job table runs this function as an async job.
//!
//! Floats: only the network input-sync length and the progress-bar percentages. The length runs
//! the original `lwc1`/`cvt.s.w`/`mul.s`/`add.s`/`div.s`/`cvt.w.s`/`mfc1` sequence on the machine's
//! FPU; the progress percentages are the `mtc1` moves into `f12` (and the first one is the
//! `lwc1 f12, gp-0x51c0` the old body does before the first call).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the stack
//! copy of the 11-byte UI file name (the old frame's scratch; the call still gets the global
//! pointer and its bytes), stale argument registers that the callees ignore, and the incidental
//! `v0`/register leftovers (this function returns nothing). Kernel services: the old body's
//! `THREAD_yieldticks`/`THREAD_yield` yields are the two `cx.sleep(1)` awaits.
//!
//! The old `cGamePath` test before the non-replay `cGame_setState` has two identical arms
//! (`setState(self, 10, 0, 0)` in both); the typed body calls it once. The AI vtable slot 2 is
//! called by address like every other callee (the installed native `AI_Init` owner is reached
//! through the function table).

use crate::call::{Flow, Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::exec::Ctx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{NashHash, with_hash};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOAD_PROGRESS_BEGIN: u32 = 0x0031_7530;
const LOAD_PROGRESS_SET: u32 = 0x0031_7550;
const OPERATOR_NEW: u32 = 0x0031_7d70;
const FELOCALE_LOAD_OV: u32 = 0x0019_5de0;
const SCRIPT_ENGINE_LOAD: u32 = 0x0027_8358;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BOLT_REFRESH: u32 = 0x0014_bd98;
const FONT_CTOR: u32 = 0x0039_15e8;
const GAME_COMM_SYNC_GAME: u32 = 0x0025_8448;
const BUCKET_MAN_INIT: u32 = 0x0035_49e0;
const BUCKET_MAN_SETSORTFLAG: u32 = 0x0035_5260;
const CAMERA_TRIGGER_MAN_INIT: u32 = 0x0016_c918;
const STREAM_PAUSE_CONSTRUCT: u32 = 0x0024_2d10;
const OCCLUSION_MAN_CTOR: u32 = 0x0024_2500;
const WORLD_CTOR: u32 = 0x003a_6688;
const WORLD_LIGHT_MAN_CTOR: u32 = 0x002f_5180;
const WSCRIPT_MAN_CTOR: u32 = 0x0030_87d0;
const CROWD_MAN_2D_CTOR: u32 = 0x0022_9180;
const CROWD_MAN_3D_CTOR: u32 = 0x0034_3a68;
const MULTI_PARTICLE_MAN_CTOR: u32 = 0x0035_79c8;
const INSTANCE_MAN_CTOR: u32 = 0x0035_1030;
const IRRADIANCE_DATA_LOAD: u32 = 0x0038_acd0;
const LOAD_INDICATOR_CTOR: u32 = 0x001f_30c0;
const BIG_FILE_CTOR: u32 = 0x0031_6898;
const TRACK_LOAD: u32 = 0x0022_f6b0;
const REPLAY_CTOR: u32 = 0x0026_efb8;
const FX_LOADER_CTOR: u32 = 0x002d_bd10;
const INPUT_SYNC_CTOR: u32 = 0x0023_7060;
const BX_RAND: u32 = 0x0031_77f0;
const GM_SRAND: u32 = 0x0023_7cb0;
const AI_CTOR: u32 = 0x0012_86a0;
const PLAYBACK_MAN_CTOR: u32 = 0x0026_c458;
const REPLAY_INIT: u32 = 0x0026_f180;
const GAME_VIEW_MAN_CTOR: u32 = 0x0022_e3b8;
const CAMERA_SWITCH_CHASE_TARGET: u32 = 0x0015_edc8;
const MENU_SYS_CTOR: u32 = 0x002c_c018;
const FILE_LOAD: u32 = 0x003e_18c8;
const MEM_FREE: u32 = 0x0031_7e98;
const TRANSITION_MAN_CTOR: u32 = 0x002e_4228;
const SPLASH_MAN_CTOR: u32 = 0x002f_3550;
const CUTSCENE_TRANSITION_MAN_CTOR: u32 = 0x002e_a670;
const FLAG_MANAGER_CTOR: u32 = 0x0034_c428;
const SNOW_FALL_CTOR: u32 = 0x002e_5920;
const SSX_AUDIO_IN_GAME_LOAD: u32 = 0x0028_62a8;
const UI_ENGINE_CTOR: u32 = 0x0039_7b08;
const UI_ENGINE_LOAD_FILE: u32 = 0x0039_7c40;
const OV_SOUND_CTOR: u32 = 0x001a_2f38;
const OV_STATE_HUD1P_CTOR: u32 = 0x001e_9a30;
const UI_STATE_STACK_PUSH_EXPLICIT: u32 = 0x0039_f238;
const GAME_SET_PRELOAD_STATE: u32 = 0x0023_1278;
const GAME_UPDATE_STATE: u32 = 0x0023_0f40;
const GAME_IS_PRELOADED_STATE_READY: u32 = 0x0023_12d8;
const GAME_COMM_SYNC_WAIT: u32 = 0x0025_86b0;
const GAME_SET_STATE: u32 = 0x0023_1250;
const REPLAY_SET_PAD_NUM: u32 = 0x0026_f898;
const OBJ_NODE_CTOR: u32 = 0x0035_4648;
const AI_VFX_MAN_CONSTRUCT: u32 = 0x002f_0390;
const VFX_MAN_CONSTRUCT: u32 = 0x002f_0510;
const STATS_MAN_CONSTRUCT: u32 = 0x002d_2100;

// Replay set-up.
const AI_INIT_AI_RIDERS: u32 = 0x0012_8958;
const GAME_MODE_MAN_INIT_GAME_MODE: u32 = 0x0023_8160;
const SAVE_IFACE_GET_REPLAY_BUFFER: u32 = 0x0015_26d0;
const AI_SET_PODIUM_ACTOR_LIST: u32 = 0x0012_bac0;
const AI_INIT_AI_ACTORS: u32 = 0x0012_8998;
const AI_IS_LOADED_AND_READY: u32 = 0x0012_a180;
const AI_LOAD_RIDERS: u32 = 0x0012_96f8;
const REPLAY_INIT_LOAD: u32 = 0x0027_0ef8;
const REPLAY_LOAD: u32 = 0x0027_1758;
const REPLAY_PURGE_LOAD: u32 = 0x0027_0f18;
const SAVE_IFACE_RELEASE_REPLAY_BUFFER: u32 = 0x0015_2728;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `cAppMan_TheAppMan` (`gp + 0x2a74`), its load timer at `+0x38`, and the start percentage float
/// at `gp - 0x51c0`.
const GP_APPMAN_PTR: u32 = 0x2a74;
const LOAD_TIMER_OFFSET: u32 = 0x38;
const GP_LOAD_PROGRESS_START: u32 = 0x51c0;

/// `SSXApp` (`gp - 0x848`) and its fields.
const GP_SSXAPP: u32 = 0x848;
const APP_TIMER_PERIOD: u32 = 0x14;
const APP_BE: u32 = 0x78;
const APP_FONTS: u32 = 0x88;
const APP_FELOCALE: u32 = 0x8c;
const APP_INPUTS: u32 = 0xb0;
const APP_GAME_MODE_MAN: u32 = 0xc0;

/// `GrMan` (`gp - 0x854`), `ScriptEngine` (`gp - 0x84c`), the game comm (`gp - 0x204`), the
/// replay flag (`gp - 0x1ec8`), the pad number (`gp + 0x394`), `gSSXAudio` (`gp + 0x410`), the
/// bucket manager object (`gp + 0x2898`) and `cGameState_mpGame` (`gp - 0x488`).
const GP_GRMAN: u32 = 0x854;
const GP_SCRIPT_ENGINE: u32 = 0x84c;
const GP_GAME_COMM: u32 = 0x204;
const GP_DO_REPLAY: u32 = 0x1ec8;
const GP_REPLAY_PAD_NUM: u32 = 0x394;
const GP_SSX_AUDIO: u32 = 0x410;
const GP_BUCKET_MAN: u32 = 0x2898;
const GP_GAME_STATE_MP_GAME: u32 = 0x488;

/// Graphics manager vtable (`GrMan + 0x10d8`) and its slot offsets: the texture init slot
/// (`0x160`: delta, `0x164`: method) and the add-texture slot (`0x170`: delta, `0x174`: method).
const GRMAN_VTABLE: u32 = 0x10d8;
const GRMAN_INIT_SLOT: u32 = 0x160;
const GRMAN_ADD_TEXTURE_SLOT: u32 = 0x170;

/// Network options (`0x0053_4b30`) fields.
const NETWORK_OPT: u32 = 0x0053_4b30;
const NET_OPT_IS_HOST: u32 = 8;
const NET_OPT_LATENCY: u32 = 0x10;

/// `cBENewRaceInterface_newRace` (`0x0053_5bc8`) fields and the human player count (`+0x34`).
const NEW_RACE: u32 = 0x0053_5bc8;
const RACE_PLAYER_COUNT: u32 = 0x34;
const RACE_MODE: u32 = 0x48;
#[cfg(test)]
const RACE_GAME_PATH: u32 = 0x49;
const RACE_SUB_MODE: u32 = 0x4a;

/// `cGameComm` sample count field.
const COMM_SAMPLES: u32 = 0x120;

/// `cAI` fields used here.
const AI_VTABLE: u32 = 0xcc;
const AI_VTABLE_INIT_SLOT: u32 = 0x10;
/// `cPlayer::Rider` (the second player's rider pointer: the ground-motion part's virtual-base
/// pointer, read through `vbase`).
const PLAYER_RIDER: u32 = 0x18;

/// `cGameViewMan::PlayerCamera` offset.
const VIEW_PLAYER_CAMERA: u32 = 4;

/// `cMenuSys` fields.
const MENU_FONT: u32 = 0x58;
const MENU_INPUT: u32 = 0x5c;
const MENU_BOX_TEXTURE: u32 = 0x60;

/// `cUIEngine` fields.
const UI_FONTS: u32 = 8;
const UI_INPUT: u32 = 0xc;
const UI_FELOCALE: u32 = 0x10;
const UI_SOUND: u32 = 0x14;
const UI_STATE_STACK: u32 = 0x18;

/// `cFile` offset field used as the texture image address.
const FILE_OFFSET: u32 = 0x14;

/// `cOVUIInput` (a `cFEInput`) words: flag byte and vtable.
const UI_INPUT_FLAG: u32 = 4;
const UI_INPUT_VTABLE: u32 = 8;
const UI_INPUT_ZERO_C: u32 = 0xc;
const UI_INPUT_ZERO_10: u32 = 0x10;
const UI_INPUT_ZERO_14: u32 = 0x14;
const UI_INPUT_ZERO_18: u32 = 0x18;
const FE_INPUT_VTABLE: u32 = 0x0047_0000 - 0x2e30;

/// `cOVStateHUD1P` attribute word (`+0x1c`): clear the mode field and set mode 5.
const HUD_MODE: u32 = 0x1c;
const HUD_MODE_MASK: u32 = 0xffff_c0ff;
const HUD_MODE_5: u32 = 0x500;

/// `cObjNode` wrapper words: vtable at `+0xc`, driven manager at `+0x10`.
const OBJ_NODE_VTABLE: u32 = 0xc;
const OBJ_NODE_OBJECT: u32 = 0x10;

// The game object (`cGame`, `self`) fields.

/// Manager name strings (`0x0048_0000 - off`) and the ones in the `0x004a_0000` table.
/// `NashHash::removals`: the address the Backend getter is given.
const NASH_REMOVALS: u32 = 0xa0;
const STR_NASH: u32 = 0x004a_0000 + 0x2a58;
const STR_DEBUG_FONT: u32 = 0x0048_0000 - 0x4ab8;
const STR_DATA_FONTS_DEBUGFNT: u32 = 0x0048_0000 - 0x4aa8;
const STR_OCCLUSION_MAN: u32 = 0x0048_0000 - 0x4a90;
const STR_WORLD: u32 = 0x004a_0000 + 0x2a60;
const STR_WORLD_LIGHT_MAN: u32 = 0x0048_0000 - 0x4a80;
const STR_WSCRIPT_MAN: u32 = 0x0048_0000 - 0x4a70;
const STR_CROWD_MAN_2D: u32 = 0x0048_0000 - 0x4a60;
const STR_CROWD_MAN_3D: u32 = 0x0048_0000 - 0x4a50;
const STR_MULTI_PARTICLE_MAN: u32 = 0x0048_0000 - 0x4a40;
const STR_INSTANCES_MAN: u32 = 0x0048_0000 - 0x4a28;
const STR_LOAD_INDICATOR: u32 = 0x0048_0000 - 0x6580;
const STR_BIG_FILE: u32 = 0x004a_0000 + 0x2a68;
const STR_REPLAY: u32 = 0x004a_0000 + 0x2a70;
const STR_FX_LOADER: u32 = 0x0048_0000 - 0x4a18;
const STR_INPUT_SYNC: u32 = 0x0048_0000 - 0x4a08;
const STR_AI: u32 = 0x004a_0000 + 0x2a78;
const STR_PLAYBACK_MAN: u32 = 0x0048_0000 - 0x49f8;
const STR_GAME_VIEW_MAN: u32 = 0x0048_0000 - 0x49e8;
const STR_MENU_SYS: u32 = 0x004a_0000 + 0x2a80;
const STR_MENU_SSH: u32 = 0x0048_0000 - 0x49d8;
const STR_MENU_B: u32 = 0x004a_0000 + 0x2a88;
const STR_C_TRANSITION_MAN: u32 = 0x0048_0000 - 0x49c0;
const STR_C_SPLASH_MANAGER: u32 = 0x0048_0000 - 0x49b0;
const STR_CUTSCENE_TRANSITION_MAN: u32 = 0x0048_0000 - 0x49a0;
const STR_FLAG_MANAGER: u32 = 0x0048_0000 - 0x4988;
const STR_SNOW_FALL: u32 = 0x0048_0000 - 0x4978;
const STR_UI_ENGINE: u32 = 0x0048_0000 - 0x4968;
const STR_DATA_UI_OV: u32 = 0x0048_0000 - 0x4958;
const STR_OV_UI_INPUT: u32 = 0x0048_0000 - 0x4948;
const STR_OV_UI_SOUND: u32 = 0x0048_0000 - 0x4938;
const STR_OV_STATE_HUD1P: u32 = 0x0048_0000 - 0x4928;
const STR_AI_VFX_MAN: u32 = 0x0048_0000 - 0x4918;
const STR_VFX_MAN: u32 = 0x0048_0000 - 0x4900;
const STR_STATS_MAN: u32 = 0x0048_0000 - 0x48e8;

/// Manager v-tables written into the object nodes.
const VTBL_AI_VFX_OBJ_NODE: u32 = 0x0048_0000 - 0x34a0;
const VTBL_VFX_OBJ_NODE: u32 = 0x0048_0000 - 0x2f90;
const VTBL_STATS_OBJ_NODE: u32 = 0x0048_0000 - 0x3518;

/// Global manager objects passed by address.
const CAMERA_TRIGGER_MAN: u32 = 0x004c_0000 + 0x5830;
const IRRADIANCE_DATABASE: u32 = 0x0050_0000 + 0x47f8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn lw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// `operator new(size, name, flags, 0)`.
fn new(c: &mut Cpu, size: u32, name: u32, flags: u32) -> R<u32> {
    gcall(c, OPERATOR_NEW, [size, name, flags, 0])
}

/// `cLoadTimer_setnextpercent(&appman->LoadTimer, pct)`: the percentage is the float constant in
/// `f12`.
fn progress_set(c: &mut Cpu, gp: u32, pct_bits: u32) -> R<()> {
    let appman = lw(c, gp.wrapping_add(GP_APPMAN_PTR));
    c.g[AT][0] = sx(pct_bits);
    c.mtc1(AT, 12);
    gcall(
        c,
        LOAD_PROGRESS_SET,
        [appman.wrapping_add(LOAD_TIMER_OFFSET)],
    )?;
    Ok(())
}

// --- GameModule_Load (0x22ebc8). ---------------------------------------------------------------

/// `void cGame_load(cGame* self)` (0x22ebc8): builds every manager of a race, then starts the
/// replay or preloads the first state (10) and waits for it.
pub async fn game_module_load(cx: &mut Ctx, this: u32) -> Flow {
    let c = cx.cpu();
    let gp = c.g[GP][0] as u32;
    c.lwc1(12, gp.wrapping_sub(GP_LOAD_PROGRESS_START));
    let appman = lw(c, gp.wrapping_add(GP_APPMAN_PTR));
    gcall(
        c,
        LOAD_PROGRESS_BEGIN,
        [appman.wrapping_add(LOAD_TIMER_OFFSET)],
    )?; // 13.2
    progress_set(c, gp, 0x422e_0000)?; // 43.5
    let app = lw(c, gp.wrapping_sub(GP_SSXAPP));
    let locale = lw(c, app.wrapping_add(APP_FELOCALE));
    gcall(c, FELOCALE_LOAD_OV, [locale])?;
    let grman = lw(c, gp.wrapping_sub(GP_GRMAN));
    let vt = lw(c, grman.wrapping_add(GRMAN_VTABLE));
    let delta = c.lh(vt.wrapping_add(GRMAN_INIT_SLOT)) as u32;
    let method = lw(c, vt.wrapping_add(GRMAN_INIT_SLOT + 4));
    gcall(c, method, [grman.wrapping_add(delta), 0, grman])?;
    let script_engine = lw(c, gp.wrapping_sub(GP_SCRIPT_ENGINE));
    c.object::<GameModule>(this).stream_paused = 0;
    c.object::<GameModule>(this).flush_streamer = 0;
    gcall(c, SCRIPT_ENGINE_LOAD, [script_engine])?;

    // The 168-byte Nash grid: 8 entries of 0x14 bytes, the word at +0x10 cleared.
    let grid = new(c, 0xa8, STR_NASH, 0)?;
    c.object::<NashHash>(grid);
    with_hash(c, grid, |h| {
        for root in &mut h.roots {
            root.cell = 0;
        }
    });
    c.object::<GameModule>(this).nash = grid;
    with_hash(c, grid, |h| {
        h.removals = 0;
        h.fwd_diff_cache = 0;
    });
    let removals_at = grid.wrapping_add(NASH_REMOVALS);
    let be = c.lend_at(&[removals_at], |c| {
        gcall(
            c,
            BE_GET_BE,
            [0xffff_ffff, removals_at, 0xffff_ffff, removals_at],
        )
    })?;
    let _iface0 = gcall(c, BE_GET_INTERFACE, [be, 0])?;
    let font = new(c, 0x84, STR_DEBUG_FONT, 0)?;
    let font = gcall(c, FONT_CTOR, [font, STR_DATA_FONTS_DEBUGFNT, 0])?;
    let comm = lw(c, gp.wrapping_sub(GP_GAME_COMM));
    c.object::<GameModule>(this).debug_font = font;
    if comm != 0 {
        gcall(c, GAME_COMM_SYNC_GAME, [comm])?;
    }

    // Stream, occlusion, world, lights, scripts, crowds, particles.
    let be = gcall(c, BE_GET_BE, [])?;
    let iface = gcall(c, BE_GET_INTERFACE, [be, 9])?;
    gcall(c, BOLT_REFRESH, [iface])?;
    let buckets = gp.wrapping_add(GP_BUCKET_MAN);
    gcall(c, BUCKET_MAN_INIT, [buckets, 9])?;
    gcall(c, BUCKET_MAN_SETSORTFLAG, [buckets, 1])?;
    gcall(c, CAMERA_TRIGGER_MAN_INIT, [CAMERA_TRIGGER_MAN])?;
    let stream_pause = gcall(c, STREAM_PAUSE_CONSTRUCT, [])?;
    c.object::<GameModule>(this).stream_pause = stream_pause;
    let p = new(c, 0x114, STR_OCCLUSION_MAN, 0x2000_0000)?;
    let r = gcall(c, OCCLUSION_MAN_CTOR, [p])?;
    c.object::<GameModule>(this).occlusion_man = r;
    let p = new(c, 0x18, STR_WORLD, 0)?;
    let r = gcall(c, WORLD_CTOR, [p])?;
    GameModule::set_world(c, this, r);
    let p = new(c, 0x32a0, STR_WORLD_LIGHT_MAN, 0x2000_0000)?;
    let nash = c.read_object::<GameModule, _>(this, |g| g.nash);
    let r = gcall(c, WORLD_LIGHT_MAN_CTOR, [p, nash])?;
    c.object::<GameModule>(this).world_light_man = r;
    let p = new(c, 0x498, STR_WSCRIPT_MAN, 0x2000_0000)?;
    let r = gcall(c, WSCRIPT_MAN_CTOR, [p])?;
    c.object::<GameModule>(this).wscript_man = r;
    let p = new(c, 0x2720, STR_CROWD_MAN_2D, 0x2000_0000)?;
    let r = gcall(c, CROWD_MAN_2D_CTOR, [p, STR_CROWD_MAN_2D, 0x2000_0000, 0])?;
    c.object::<GameModule>(this).crowd_man_2d = r;
    let p = new(c, 0x9c4, STR_CROWD_MAN_3D, 0x2000_0000)?;
    let r = gcall(c, CROWD_MAN_3D_CTOR, [p])?;
    c.object::<GameModule>(this).crowd_man_3d = r;
    let p = new(c, 0x10, STR_MULTI_PARTICLE_MAN, 0x2000_0000)?;
    let r = gcall(c, MULTI_PARTICLE_MAN_CTOR, [p])?;
    c.object::<GameModule>(this).multi_particle_man = r;
    let p = new(c, 0x10, STR_INSTANCES_MAN, 0x2000_0000)?;
    let r = gcall(c, INSTANCE_MAN_CTOR, [p, 0x80, 0x40])?;
    c.object::<GameModule>(this).instance_man = r;
    gcall(c, IRRADIANCE_DATA_LOAD, [IRRADIANCE_DATABASE])?;
    let p = new(c, 0x10, STR_LOAD_INDICATOR, 0x2000_0000)?;
    let r = gcall(c, LOAD_INDICATOR_CTOR, [p])?;
    c.object::<GameModule>(this).load_indicator = r;
    let p = new(c, 8, STR_BIG_FILE, 0)?;
    let r = gcall(c, BIG_FILE_CTOR, [p])?;
    c.object::<GameModule>(this).track_big_file = r;
    gcall(c, TRACK_LOAD, [this])?;
    let p = new(c, 0x688, STR_REPLAY, 0)?;
    let r = gcall(c, REPLAY_CTOR, [p])?;
    c.object::<GameModule>(this).replay = r;
    let p = new(c, 1, STR_FX_LOADER, 0)?;
    let r = gcall(c, FX_LOADER_CTOR, [p, 0])?;
    c.object::<GameModule>(this).fx_loader = r;
    let app = lw(c, gp.wrapping_sub(GP_SSXAPP));
    let app_be = lw(c, app.wrapping_add(APP_BE));
    gcall(c, BE_GET_INTERFACE, [app_be, 7])?;

    // The input-sync queue from the latency in network games, else seed the random generators.
    if lw(c, NETWORK_OPT) != 0 {
        let comm = lw(c, gp.wrapping_sub(GP_GAME_COMM));
        let app = lw(c, gp.wrapping_sub(GP_SSXAPP));
        c.lwc1(1, comm.wrapping_add(COMM_SAMPLES));
        c.cvt_s_w(1, 1);
        c.lwc1(0, NETWORK_OPT.wrapping_add(NET_OPT_LATENCY));
        c.lwc1(2, app.wrapping_add(APP_TIMER_PERIOD));
        c.mul_s(1, 1, 2);
        c.add_s(0, 0, 1);
        c.div_s(0, 0, 2);
        c.cvt_w_s(1, 0);
        c.mfc1(T0, 1);
        let len = (c.g[T0][0] as u32).wrapping_add(2);
        let p = new(c, 0x44, STR_INPUT_SYNC, 0)?;
        let comm = lw(c, gp.wrapping_sub(GP_GAME_COMM));
        let n = lw(c, comm.wrapping_add(COMM_SAMPLES));
        let r = gcall(c, INPUT_SYNC_CTOR, [p, len, n])?;
        c.object::<GameModule>(this).input_sync = r;
    } else {
        let seed = gcall(c, BX_RAND, [NETWORK_OPT])?;
        gcall(c, GM_SRAND, [seed])?;
    }

    // The AI (its vtable slot 2 is `AI_Init`), the playback manager, the replay.
    let p = new(c, 0xd0, STR_AI, 0)?;
    let ai = gcall(c, AI_CTOR, [p])?;
    c.object::<GameModule>(this).ai = ai;
    let vt = lw(c, ai.wrapping_add(AI_VTABLE));
    let delta = c.lh(vt.wrapping_add(AI_VTABLE_INIT_SLOT)) as u32;
    let method = lw(c, vt.wrapping_add(AI_VTABLE_INIT_SLOT + 4));
    gcall(c, method, [ai.wrapping_add(delta), method])?;
    progress_set(c, gp, 0x425c_0000)?; // 55
    let p = new(c, 0x7c, STR_PLAYBACK_MAN, 0x2000_0000)?;
    let r = gcall(c, PLAYBACK_MAN_CTOR, [p, 0x28])?;
    let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
    c.object::<GameModule>(this).playback_man = r;
    gcall(c, REPLAY_INIT, [replay])?;
    let app = lw(c, gp.wrapping_sub(GP_SSXAPP));
    let app_be = lw(c, app.wrapping_add(APP_BE));
    let save_iface = gcall(c, BE_GET_INTERFACE, [app_be, 5])?;
    let is_replay = lw(c, gp.wrapping_sub(GP_DO_REPLAY)) != 0;

    if is_replay {
        let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
        gcall(c, AI_INIT_AI_RIDERS, [ai])?;
        let app = lw(c, gp.wrapping_sub(GP_SSXAPP));
        let mode_man = lw(c, app.wrapping_add(APP_GAME_MODE_MAN));
        let sub = c.lb(NEW_RACE.wrapping_add(RACE_SUB_MODE)) as u32;
        gcall(c, GAME_MODE_MAN_INIT_GAME_MODE, [mode_man, sub])?;
        let buf = gcall(c, SAVE_IFACE_GET_REPLAY_BUFFER, [save_iface])?;
        let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
        gcall(c, AI_SET_PODIUM_ACTOR_LIST, [ai, buf.wrapping_add(0x20)])?;
        let mode = c.lb(NEW_RACE.wrapping_add(RACE_MODE));
        let sub = c.lb(NEW_RACE.wrapping_add(RACE_SUB_MODE));
        let start_actors = mode != 4 && !(mode == 5 && sub != 4) && !(mode == 6 && sub != 5);
        if start_actors {
            let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
            if c.read_object::<Ai, _>(ai, |a| a.computers_allocated) as u32 == 0 {
                let actors = if mode != 0 { 2 } else { 0 };
                gcall(c, AI_INIT_AI_ACTORS, [ai, actors])?;
                let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
                c.object::<Ai>(ai).computer_actors_active = 0;
            }
        }
        loop {
            let ready = {
                let c = cx.cpu();
                let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
                if gcall(c, AI_IS_LOADED_AND_READY, [ai])? != 0 {
                    true
                } else {
                    let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
                    gcall(c, AI_LOAD_RIDERS, [ai])?;
                    false
                }
            };
            if ready {
                break;
            }
            cx.sleep(1).await;
        }
        let c = cx.cpu();
        let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
        gcall(c, REPLAY_INIT_LOAD, [replay])?;
        let buf = gcall(c, SAVE_IFACE_GET_REPLAY_BUFFER, [save_iface])?;
        let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
        gcall(c, REPLAY_LOAD, [replay, buf])?;
        let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
        gcall(c, REPLAY_PURGE_LOAD, [replay])?;
        gcall(c, SAVE_IFACE_RELEASE_REPLAY_BUFFER, [save_iface])?;
    }
    let c = cx.cpu();

    // The view manager (one view in network games), then the joined client's chase camera.
    let network = lw(c, NETWORK_OPT) != 0;
    let p = new(c, 0x38, STR_GAME_VIEW_MAN, 0x2000_0000)?;
    let players = if network {
        1
    } else {
        lw(c, NEW_RACE.wrapping_add(RACE_PLAYER_COUNT))
    };
    let r = gcall(c, GAME_VIEW_MAN_CTOR, [p, players, 0x2000_0000, 0])?;
    c.object::<GameModule>(this).view_man = r;
    if lw(c, NETWORK_OPT) != 0 && lw(c, NETWORK_OPT.wrapping_add(NET_OPT_IS_HOST)) == 0 {
        let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
        let second = c.read_object::<Ai, _>(ai, |a| a.players[1]);
        let rider = if second != 0 {
            vbase(c, second.wrapping_add(PLAYER_RIDER))
        } else {
            0
        };
        let view = c.read_object::<GameModule, _>(this, |g| g.view_man);
        let camera = lw(c, view.wrapping_add(VIEW_PLAYER_CAMERA));
        gcall(c, CAMERA_SWITCH_CHASE_TARGET, [camera, rider])?;
    }

    // Menu system, menu graphics.
    let p = new(c, 0x68, STR_MENU_SYS, 0)?;
    let menu = gcall(c, MENU_SYS_CTOR, [p])?;
    let debug_font = c.read_object::<GameModule, _>(this, |g| g.debug_font);
    c.object::<GameModule>(this).menu_sys = menu;
    c.sw(menu.wrapping_add(MENU_FONT), debug_font as u64);
    let app = lw(c, gp.wrapping_sub(GP_SSXAPP));
    let input = lw(c, app.wrapping_add(APP_INPUTS));
    c.sw(menu.wrapping_add(MENU_INPUT), input as u64);
    let file = gcall(c, FILE_LOAD, [STR_MENU_SSH, 0x100, menu])?;
    let grman = lw(c, gp.wrapping_sub(GP_GRMAN));
    let offset = lw(c, file.wrapping_add(FILE_OFFSET));
    let vt = lw(c, grman.wrapping_add(GRMAN_VTABLE));
    let delta = c.lh(vt.wrapping_add(GRMAN_ADD_TEXTURE_SLOT)) as u32;
    let method = lw(c, vt.wrapping_add(GRMAN_ADD_TEXTURE_SLOT + 4));
    let tex = gcall(
        c,
        method,
        [
            grman.wrapping_add(delta),
            file.wrapping_add(offset),
            STR_MENU_B,
            0,
            1,
            0xffff_ffff,
        ],
    )?;
    let menu = c.read_object::<GameModule, _>(this, |g| g.menu_sys);
    c.object::<GameModule>(this).box_texture_id = tex as i32;
    c.sw(menu.wrapping_add(MENU_BOX_TEXTURE), tex as u64);
    if file != 0 {
        gcall(c, MEM_FREE, [file])?;
    }
    progress_set(c, gp, 0x42ba_0000)?; // 93

    // Two transition managers and two splash managers.
    for i in 0..2u32 {
        let p = new(c, 0x84, STR_C_TRANSITION_MAN, 0)?;
        let r = gcall(c, TRANSITION_MAN_CTOR, [p, 3, i])?;
        c.object::<GameModule>(this).transition_man[i as usize] = r;
        let p = new(c, 0x1030, STR_C_SPLASH_MANAGER, 0)?;
        let r = gcall(c, SPLASH_MAN_CTOR, [p, 2, i])?;
        c.object::<GameModule>(this).splash_manager[i as usize] = r;
    }

    // Cut-scene transitions, flags, snow, audio, the UI engine.
    let p = new(c, 0x48, STR_CUTSCENE_TRANSITION_MAN, 0)?;
    let r = gcall(c, CUTSCENE_TRANSITION_MAN_CTOR, [p, 3])?;
    c.object::<GameModule>(this).cut_scene_transition_man = r;
    let p = new(c, 0x1718, STR_FLAG_MANAGER, 0)?;
    let r = gcall(c, FLAG_MANAGER_CTOR, [p, 2])?;
    c.object::<GameModule>(this).flag_manager = r;
    let p = new(c, 0x60, STR_SNOW_FALL, 0)?;
    let r = gcall(c, SNOW_FALL_CTOR, [p, 2])?;
    let audio = lw(c, gp.wrapping_add(GP_SSX_AUDIO));
    c.object::<GameModule>(this).update_tick = 0;
    c.object::<GameModule>(this).snow_fall = r;
    gcall(c, SSX_AUDIO_IN_GAME_LOAD, [audio])?;
    progress_set(c, gp, 0x42c6_0000)?; // 99
    let p = new(c, 0x70, STR_UI_ENGINE, 0)?;
    let ui = gcall(c, UI_ENGINE_CTOR, [p])?;
    c.object::<GameModule>(this).ui_engine = ui;
    let app = lw(c, gp.wrapping_sub(GP_SSXAPP));
    let locale = lw(c, app.wrapping_add(APP_FELOCALE));
    c.sw(ui.wrapping_add(UI_FELOCALE), locale as u64);
    let b8 = c.lb(STR_DATA_UI_OV.wrapping_add(8)) as u32;
    let b10 = c.lb(STR_DATA_UI_OV.wrapping_add(0xa)) as u32;
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    gcall(c, UI_ENGINE_LOAD_FILE, [ui, STR_DATA_UI_OV, b10, b8])?;
    let input = new(c, 0x1c, STR_OV_UI_INPUT, 0)?;
    c.sb(input.wrapping_add(UI_INPUT_FLAG), 0);
    c.sw(input.wrapping_add(UI_INPUT_VTABLE), FE_INPUT_VTABLE as u64);
    c.sw(input.wrapping_add(UI_INPUT_ZERO_18), 0);
    c.sw(input.wrapping_add(UI_INPUT_ZERO_C), 0);
    c.sw(input.wrapping_add(UI_INPUT_ZERO_10), 0);
    c.sw(input.wrapping_add(UI_INPUT_ZERO_14), 0);
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    c.sw(ui.wrapping_add(UI_INPUT), input as u64);
    let p = new(c, 8, STR_OV_UI_SOUND, 0)?;
    let sound = gcall(c, OV_SOUND_CTOR, [p])?;
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    c.sw(ui.wrapping_add(UI_SOUND), sound as u64);
    let app = lw(c, gp.wrapping_sub(GP_SSXAPP));
    let fonts = lw(c, app.wrapping_add(APP_FONTS));
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    c.sw(ui.wrapping_add(UI_FONTS), fonts as u64);
    let p = new(c, 0xc98, STR_OV_STATE_HUD1P, 0)?;
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    let hud = gcall(c, OV_STATE_HUD1P_CTOR, [p, ui, 0])?;
    let mode = (lw(c, hud.wrapping_add(HUD_MODE)) & HUD_MODE_MASK) | HUD_MODE_5;
    c.sw(hud.wrapping_add(HUD_MODE), mode as u64);
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    gcall(
        c,
        UI_STATE_STACK_PUSH_EXPLICIT,
        [ui.wrapping_add(UI_STATE_STACK), hud],
    )?;

    // The state-machine fields start cleared; `cGameState_mpGame = self`.
    {
        let g = c.object::<GameModule>(this);
        g.preloading_state = 0;
        g.prev_state = 0;
        g.current_state = 0;
        g.preload_state_id = 0;
        g.pending_preload_state_id = 0;
        g.prev_state_id = 0;
        g.current_state_id = 0;
        g.pending_state_id = 0;
        g.pending_state_startup = 0;
    }
    c.sw(gp.wrapping_sub(GP_GAME_STATE_MP_GAME), this as u64);
    if is_replay {
        let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
        let pad = lw(c, gp.wrapping_add(GP_REPLAY_PAD_NUM));
        gcall(c, REPLAY_SET_PAD_NUM, [replay, pad])?;
        gcall(c, GAME_SET_STATE, [this, 0x10, 0, 0])?;
    } else {
        gcall(c, GAME_SET_PRELOAD_STATE, [this, 0xa])?;
        loop {
            {
                let c = cx.cpu();
                gcall(c, GAME_UPDATE_STATE, [this])?;
            }
            cx.sleep(1).await;
            let ready = {
                let c = cx.cpu();
                gcall(c, GAME_IS_PRELOADED_STATE_READY, [this])? != 0
            };
            if ready {
                break;
            }
        }
        let c = cx.cpu();
        let comm = lw(c, gp.wrapping_sub(GP_GAME_COMM));
        if comm != 0 {
            gcall(c, GAME_COMM_SYNC_WAIT, [comm])?;
        }
        // Both arms of the old `cGamePath` test call `setState(self, 10, 0, 0)`.
        gcall(c, GAME_SET_STATE, [this, 0xa, 0, 0])?;
    }

    // The three object nodes with their managers.
    let c = cx.cpu();
    let p = new(c, 0x14, STR_AI_VFX_MAN, 0)?;
    gcall(c, OBJ_NODE_CTOR, [p, 6])?;
    c.sw(p.wrapping_add(OBJ_NODE_VTABLE), VTBL_AI_VFX_OBJ_NODE as u64);
    let r = gcall(c, AI_VFX_MAN_CONSTRUCT, [p])?;
    c.object::<GameModule>(this).ai_visual_effects_man = p;
    c.sw(p.wrapping_add(OBJ_NODE_OBJECT), r as u64);
    let p = new(c, 0x14, STR_VFX_MAN, 0)?;
    gcall(c, OBJ_NODE_CTOR, [p, 3])?;
    c.sw(p.wrapping_add(OBJ_NODE_VTABLE), VTBL_VFX_OBJ_NODE as u64);
    let r = gcall(c, VFX_MAN_CONSTRUCT, [p])?;
    c.object::<GameModule>(this).visual_effects_man = p;
    c.sw(p.wrapping_add(OBJ_NODE_OBJECT), r as u64);
    let p = new(c, 0x14, STR_STATS_MAN, 0)?;
    gcall(c, OBJ_NODE_CTOR, [p, 4])?;
    c.sw(p.wrapping_add(OBJ_NODE_VTABLE), VTBL_STATS_OBJ_NODE as u64);
    let r = gcall(c, STATS_MAN_CONSTRUCT, [p])?;
    c.object::<GameModule>(this).stats_man = p;
    c.sw(p.wrapping_add(OBJ_NODE_OBJECT), r as u64);
    Ok(())
}

// --- Register adapter. -------------------------------------------------------------------------

/// `GameModule_Load` runs as the worker's native async job; the synchronous guest entry halts.
fn a_game_module_load(c: &mut Cpu) {
    let pc = c.pc;
    (c.hooks.fatal)(
        c,
        pc,
        "GameModule_Load runs as a job (gameload_4::game_module_load)",
    );
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0022_ebc8, a_game_module_load, "GameModule_Load")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, maybe_stale, run_job};
    use ssx3_game_base::vbase::VbPtr;

    /// The AI's guest offsets (the typed `Ai` fields).
    const AI_SECOND_PLAYER: u32 = 0x44;
    const AI_COMPUTERS_ALLOCATED: u32 = 0x80;
    const AI_ACTORS_ACTIVE: u32 = 0x8c;
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::funcs::{FnEntry, register_functions};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gameload_4`).
    const GATE: u32 = DATA + 0x3460;
    const MAGIC: u32 = 0x5e24_0017;
    const ENTRY: u32 = 0x0022_ebc8;

    /// The private fixture range: `DATA + 0xc8_0000 .. DATA + 0xcc_0000`.
    const F: u32 = DATA + 0xc8_0000;
    const CFG: u32 = F;
    const SELF: u32 = F + 0x100;
    const AI_OBJ: u32 = F + 0x1000;
    const AI_VT: u32 = F + 0x1100;
    const VIEW_OBJ: u32 = F + 0x1200;
    const CROWD_OBJ: u32 = F + 0x1300;
    const FILE_OBJ: u32 = F + 0x1400;
    /// The world its constructor returns.
    const WORLD_OBJ: u32 = F + 0x1f00;
    const COMM_OBJ: u32 = F + 0x1500;
    const APP: u32 = F + 0x1700;
    const GRMAN: u32 = F + 0x1800;
    const APPMAN: u32 = F + 0x2900;
    const SCRIPT_ENGINE: u32 = F + 0x2a00;
    const AUDIO: u32 = F + 0x2b00;
    const GRMAN_VT: u32 = F + 0x3000;
    const SECOND_PLAYER: u32 = F + 0x3400;
    const CAMERA: u32 = F + 0x3480;
    const RIDER: u32 = F + 0x3490;

    /// Control words in `CFG`, and the texture-stub journal (`8` 64-bit lanes per call).
    const CFG_FILE_NULL: u32 = 0x00;
    const CFG_AI_READY_LIMIT: u32 = 0x04;
    const CFG_AI_READY_COUNT: u32 = 0x08;
    const CFG_PRELOAD_LIMIT: u32 = 0x0c;
    const CFG_PRELOAD_COUNT: u32 = 0x10;
    const CFG_TEX_JOURNAL_COUNT: u32 = 0x14;
    const CFG_TEX_JOURNAL: u32 = 0x40;

    /// The graphics slot methods (synthetic addresses: the empty-table miss hook records them,
    /// except the add-texture slot, which runs [`texture_stub`] and journals its six arguments
    /// and `f12`/`f13` into `CFG_TEX_JOURNAL`).
    const GRAPHICS_INIT_METHOD: u32 = fakes::FAKE + 0x200;
    const TEXTURE_METHOD: u32 = fakes::FAKE + 0x100;
    const AI_METHOD_ALT: u32 = fakes::FAKE + 0x300;

    /// The function table while the test runs: the two same-shard direct-call aliases (the old
    /// body calls them directly, so the typed side must go through the same alias wrappers) and
    /// the texture journal stub. Every other call misses the table and lands in the boundary's
    /// deterministic fake.
    static TABLE: [FnEntry; 3] = [
        FnEntry {
            start: TEXTURE_METHOD,
            end: TEXTURE_METHOD + 4,
            f: texture_stub,
        },
        FnEntry {
            start: 0x0022_9180,
            end: 0x0022_9278,
            f: ssx3_ee::s05::f_00229180,
        },
        FnEntry {
            start: 0x0022_e3b8,
            end: 0x0022_e54c,
            f: ssx3_ee::s05::f_0022e3b8,
        },
    ];

    /// Records all eight argument lanes of the add-texture virtual call (and `f12`/`f13`) into
    /// the fixture journal, then answers a fixed texture id.
    fn texture_stub(c: &mut Cpu) {
        let n = c.bus.read32(CFG + CFG_TEX_JOURNAL_COUNT);
        c.bus.write32(CFG + CFG_TEX_JOURNAL_COUNT, n + 1);
        let at = CFG + CFG_TEX_JOURNAL + 0x40 * n.min(3);
        let words = [
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            c.g[T0][0],
            c.g[T1][0],
            c.f[12] as u64,
            c.f[13] as u64,
        ];
        for (i, w) in words.into_iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, w);
        }
        c.g[V0][0] = sx(0x1234_5678);
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    /// The two direct-call aliases (`CrowdMan2d_ctor`, `GameViewMan_ctor`) return fixture objects
    /// when this test's gate is armed; otherwise the generated body runs.
    fn fake_crowd_man_2d_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_crowd_man_2d_ctor),
                ssx3_ee::s05::f_00229180__generated,
            );
        }
        c.g[V0][0] = sx(CROWD_OBJ);
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_game_view_man_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_view_man_ctor),
                ssx3_ee::s05::f_0022e3b8__generated,
            );
        }
        c.g[V0][0] = sx(VIEW_OBJ);
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00229180),
                fake_crowd_man_2d_ctor,
                prev_cell(fake_crowd_man_2d_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022E3B8),
                fake_game_view_man_ctor,
                prev_cell(fake_game_view_man_ctor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// The boundary map: the two yields are dropped (the typed side sleeps), the AI manager, the
    /// menu file and the two readiness polls return fixture answers (so every loop and branch is
    /// bounded and both arms are reached), everything else is the deterministic fake.
    fn boundary_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x003e_52b0 | 0x003e_5398 => Map::Drop(0), // THREAD_yieldticks / THREAD_yield
            0x0012_86a0 => Map::AsWith(*r, AI_OBJ as u64), // cAI_cAI
            WORLD_CTOR => Map::AsWith(*r, WORLD_OBJ as u64),
            TRACK_LOAD => {
                // Plugins look for the world from here on, in guest memory (`docs/plugins.md`). Not
                // to be made typed.
                assert_eq!(c.bus.read32(SELF + 0x10), WORLD_OBJ);
                Map::Keep
            }
            0x003e_18c8 => {
                let null = c.bus.read32(CFG + CFG_FILE_NULL) != 0;
                Map::AsWith(*r, if null { 0 } else { FILE_OBJ as u64 })
            }
            0x0012_a180 => {
                let n = c.bus.read32(CFG + CFG_AI_READY_COUNT);
                c.bus.write32(CFG + CFG_AI_READY_COUNT, n + 1);
                let limit = c.bus.read32(CFG + CFG_AI_READY_LIMIT);
                Map::AsWith(*r, if n >= limit { 1 } else { 0 })
            }
            0x0023_12d8 => {
                let n = c.bus.read32(CFG + CFG_PRELOAD_COUNT);
                c.bus.write32(CFG + CFG_PRELOAD_COUNT, n + 1);
                let limit = c.bus.read32(CFG + CFG_PRELOAD_LIMIT);
                Map::AsWith(*r, if n >= limit { 1 } else { 0 })
            }
            _ => Map::Keep,
        }
    }

    fn delta(r: &mut Rng, seed: u32, salt: u32) -> i16 {
        match seed.wrapping_add(salt) % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    /// The fixture:
    /// - comm present/absent (`gp - 0x204`), local vs network host/client, replay vs preload,
    ///   AI actors already allocated vs not, second player present vs absent, menu file present
    ///   vs null, both `cGamePath` values;
    /// - all 8 mode/sub-mode pairs (mode 4 skip, mode 5 with sub 4 run / other skip, mode 6 with
    ///   sub 5 run / other skip, mode 0 actors 0, modes 3 and negative mode actors 2);
    /// - AI wait loop 0 vs 2 not-ready rounds, preload wait loop 0 vs 1 not-ready rounds;
    /// - signed deltas in the graphics, texture and AI vtable slots;
    /// - the UI name bytes with the sign bit set (signed-byte arguments).
    fn setup(c: &mut Cpu, seed: u32) {
        register_functions(&TABLE);
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        for i in 0..(0x100u32 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);

        let comm = seed & 1 != 0;
        let network = seed & 2 != 0;
        let host = seed & 4 != 0;
        let replay = seed & 8 != 0;
        let actors = seed & 16 != 0;
        let second = seed & 32 != 0;
        let file_null = seed & 64 != 0;
        let modes: [(u8, u8); 8] = [
            (4, 0),
            (5, 4),
            (5, 1),
            (6, 5),
            (6, 2),
            (0, 0),
            (3, 1),
            (0xff, 0),
        ];
        let (mode, sub) = modes[(seed & 7) as usize];

        // Global pointers and fields.
        c.bus.write32(GAME_GP.wrapping_add(GP_APPMAN_PTR), APPMAN);
        c.bus.write32(GAME_GP.wrapping_sub(GP_SSXAPP), APP);
        c.bus.write32(GAME_GP.wrapping_sub(GP_GRMAN), GRMAN);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), SCRIPT_ENGINE);
        c.bus.write32(
            GAME_GP.wrapping_sub(GP_GAME_COMM),
            if comm { COMM_OBJ } else { 0 },
        );
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_DO_REPLAY), replay as u32);
        c.bus
            .write32(GAME_GP.wrapping_add(GP_REPLAY_PAD_NUM), r.next_u32());
        c.bus.write32(GAME_GP.wrapping_add(GP_SSX_AUDIO), AUDIO);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_LOAD_PROGRESS_START), 0x4153_3333);

        // SSXApp and cAppMan.
        c.bus.write32(APP + APP_TIMER_PERIOD, 0x3c88_8889);
        for off in [
            APP_BE,
            APP_FONTS,
            APP_FELOCALE,
            APP_INPUTS,
            APP_GAME_MODE_MAN,
        ] {
            c.bus.write32(APP + off, r.next_u32());
        }
        c.bus.write32(APPMAN + LOAD_TIMER_OFFSET, r.next_u32());

        // Graphics manager and its two virtual slots.
        c.bus.write32(GRMAN + GRMAN_VTABLE, GRMAN_VT);
        let gdelta = delta(&mut r, seed, 0);
        c.bus.write16(GRMAN_VT + GRMAN_INIT_SLOT, gdelta as u16);
        c.bus
            .write32(GRMAN_VT + GRMAN_INIT_SLOT + 4, GRAPHICS_INIT_METHOD);
        let tdelta = delta(&mut r, seed, 1);
        c.bus
            .write16(GRMAN_VT + GRMAN_ADD_TEXTURE_SLOT, tdelta as u16);
        c.bus
            .write32(GRMAN_VT + GRMAN_ADD_TEXTURE_SLOT + 4, TEXTURE_METHOD);

        // Comm samples, network options, race set-up, and pad.
        c.bus.write32(COMM_OBJ + COMM_SAMPLES, 2 + (seed % 6));
        c.bus.write32(NETWORK_OPT, network as u32);
        c.bus.write32(NETWORK_OPT + NET_OPT_IS_HOST, host as u32);
        c.bus.write32(
            NETWORK_OPT + NET_OPT_LATENCY,
            0x4220_0000 + (r.next_u32() & 0xffff),
        );
        c.bus.write8(NEW_RACE + RACE_MODE, mode);
        c.bus
            .write8(NEW_RACE + RACE_GAME_PATH, (seed >> 1 & 1) as u8);
        c.bus.write8(NEW_RACE + RACE_SUB_MODE, sub);
        c.bus.write32(NEW_RACE + RACE_PLAYER_COUNT, 1 + (seed % 4));

        // AI manager, its vtable slot 2, and the second player.
        c.bus.write32(AI_OBJ + AI_VTABLE, AI_VT);
        c.bus
            .write32(AI_OBJ + AI_COMPUTERS_ALLOCATED, if actors { 1 } else { 0 });
        c.bus.write32(AI_OBJ + AI_ACTORS_ACTIVE, 1);
        c.bus.write32(
            AI_OBJ + AI_SECOND_PLAYER,
            if second { SECOND_PLAYER } else { 0 },
        );
        c.bus.write32(SECOND_PLAYER + PLAYER_RIDER, RIDER);
        let aidelta = delta(&mut r, seed, 2);
        c.bus.write16(AI_VT + AI_VTABLE_INIT_SLOT, aidelta as u16);
        let aimethod = match seed % 4 {
            0 => 0x0012_8818,
            1 => AI_METHOD_ALT,
            2 => GRAPHICS_INIT_METHOD,
            _ => fakes::FAKE + 0x400,
        };
        c.bus.write32(AI_VT + AI_VTABLE_INIT_SLOT + 4, aimethod);

        // View, crowd, file and camera objects.
        c.bus.write32(VIEW_OBJ + VIEW_PLAYER_CAMERA, CAMERA);
        let file_off = 0x20 + (seed & 0x3f);
        c.bus.write32(FILE_OBJ + FILE_OFFSET, file_off);
        c.bus.write32(CFG + CFG_FILE_NULL, file_null as u32);
        c.bus.write32(
            CFG + CFG_AI_READY_LIMIT,
            if (seed >> 4) & 1 != 0 { 2 } else { 0 },
        );
        c.bus.write32(
            CFG + CFG_PRELOAD_LIMIT,
            if (seed >> 5) & 1 != 0 { 1 } else { 0 },
        );

        // The 11-byte UI name (signed bytes at +8/+9/+0xa).
        let name_bytes = [
            0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0xfe, 0x7f, 0x81,
        ];
        for (i, b) in name_bytes.into_iter().enumerate() {
            c.bus.write8(STR_DATA_UI_OV + i as u32, b);
        }

        // Half the seeds: the second player's rider word is a live typed virtual-base pointer.
        maybe_stale::<VbPtr>(c, &mut r, SECOND_PLAYER + PLAYER_RIDER);
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s05::f_0022ebc8__generated(c);
    }

    fn typed(c: &mut Cpu) {
        let this = abi::arg(c, 0);
        let stop = std::rc::Rc::new(std::cell::Cell::new(None));
        let stopped = stop.clone();
        run_job(c, move |mut cx| async move {
            if game_module_load(&mut cx, this).await.is_err() {
                stopped.set(Some(cx.cpu().pc));
            }
        });
        // Back to the caller, or the `pc` of a call that did not come back: the job's end keeps
        // neither.
        c.pc = stop.get().unwrap_or(crate::difftest::RA);
    }

    /// The boundary test: the generated body and the typed job over 128 fixtures covering the
    /// branches listed at [`setup`]. The two yields are dropped, the readiness polls are bounded
    /// (0/2 and 0/1 rounds), and the add-texture virtual call journals all eight argument lanes
    /// into the fixture RAM.
    ///
    /// Not reached: event back-edge delivery (the fixtures make no event due), and the old
    /// `cGamePath` branch has two identical arms (both values are in the fixture; the typed body
    /// collapses them).
    #[test]
    fn game_module_load_boundary() {
        const CHILD_ENV: &str = "SSX3_MAIN_GAMELOAD_4_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary_mapped(
                old,
                typed,
                128,
                &|c, seed| setup(c, seed),
                boundary_map,
                &[],
            );
            // And with each call in turn not coming back, in sixteen of the fixtures: every mode
            // pair twice, with other actors, players and files.
            fakes::boundary_mapped_unwinding(
                old,
                typed,
                16 * 127,
                127,
                &|c, seed| setup(c, seed / 127 * 9),
                boundary_map,
                &[],
            );
            return;
        }
        let name = format!(
            "{}::game_module_load_boundary",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }
}
