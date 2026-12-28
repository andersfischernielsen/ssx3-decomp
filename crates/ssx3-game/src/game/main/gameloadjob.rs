//! `GameModule_Load` (0x22ebc8, C++ `cGame_load`) as a typed async function: the race's
//! managers are built in the same order and with the same guest calls as in the generated body, but
//! the locals are Rust variables and the code makes its calls through [`call`]. The only awaits are the AI set-up (`AI_Init`), the AI-load wait of the
//! replay set-up and the preload wait: a frame sleep each instead of `THREAD_yieldticks` /
//! `EAThread_Yield`.

use crate::call::{Callee, Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee as ee;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::exec::Ctx;
use ssx3_game_base::race::{Ai, GameModule};

pub(crate) const BE_GET_BE: u32 = 0x0014_dc80;

pub(crate) const BE_GET_INTERFACE: u32 = 0x0014_dd58;

/// The `cCrowdMan2d` and `cGameViewMan` constructors: the two
/// direct (same-shard) calls of `cGame_load`.
pub(crate) const CROWD_MAN_2D_CTOR: Callee = Callee {
    addr: 0x0022_9180,
    f: ee::s05::CrowdMan2d_ctor,
};

pub(crate) const GAME_VIEW_MAN_CTOR: Callee = Callee {
    addr: 0x0022_e3b8,
    f: ee::s05::GameViewMan_ctor,
};

pub(crate) const LOAD_PROGRESS_BEGIN: u32 = 0x0031_7530;

pub(crate) const LOAD_PROGRESS_SET: u32 = 0x0031_7550;

pub(crate) const OPERATOR_NEW: u32 = 0x0031_7d70;

/// `cBENetworkInterface_networkOpt` (`[0]` network game, `[2]` host, `[4]` latency) and
/// `cBENewRaceInterface_newRace` (`+0x48` mode, `+0x49` flag, `+0x4a` sub mode).
const NETWORK_OPT: u32 = 0x0053_4b30;
const NEW_RACE: u32 = 0x0053_5bc8;
/// The player count of the race set-up.
const PLAYER_COUNT: u32 = 0x0053_5bfc;
/// `AI_Init` and the yield calls the awaits replace.
const AI_INIT: u32 = 0x0012_8818;

/// A guest call: the given words go to `a0..a3` (zero when not listed), then `t0..t3` (the ones not
/// listed keep what they hold); the callee's `v0` comes back.
fn call(c: &mut Cpu, f: u32, args: &[u32]) -> Result<u32, Unwound> {
    for i in 0..4 {
        c.g[A0 + i][0] = sx(args.get(i).copied().unwrap_or(0));
    }
    for (i, &v) in args.iter().enumerate().skip(4) {
        c.g[T0 + i - 4][0] = sx(v);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// `operator new(size, name, flags, 0)`.
fn new(c: &mut Cpu, size: u32, name: u32, flags: u32) -> Result<u32, Unwound> {
    call(c, OPERATOR_NEW, &[size, name, flags, 0])
}

/// A direct (same-shard) call to a constructor.
fn call_direct(c: &mut Cpu, callee: Callee, args: &[u32]) -> Result<u32, Unwound> {
    for (i, v) in args.iter().enumerate() {
        c.g[A0 + i][0] = sx(*v);
    }
    callee.call(c, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

fn lw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// `LoadProgress_Set(appman + 0x38, pct)`: the percentage is a float constant in `f12`.
fn progress_set(c: &mut Cpu, gp: u32, pct_bits: u32) -> Result<(), Unwound> {
    let appman = lw(c, gp + 0x2a74);
    c.g[AT][0] = pct_bits as u64;
    c.mtc1(1, 12);
    call(c, LOAD_PROGRESS_SET, &[appman + 0x38])?;
    Ok(())
}

/// `cGame_load(this)`.
pub(crate) async fn game_module_load(cx: &mut Ctx, this: u32) -> Flow {
    let c = cx.cpu();
    let gp = c.g[GP][0] as u32;
    let base = 0x0048_0000u32; // names live at 0x480000 - x and 0x4a0000 + x

    // Locale, progress, the graphics manager's first virtual, the script engine.
    let appman = lw(c, gp + 0x2a74);
    c.lwc1(12, gp - 0x51c0);
    call(c, LOAD_PROGRESS_BEGIN, &[appman + 0x38])?; // 13.2
    progress_set(c, gp, 0x422e_0000)?; // 43.5
    let app = lw(c, gp - 0x848);
    let locale = lw(c, app + 0x8c);
    call(c, 0x0019_5de0, &[locale])?;
    let grman = lw(c, gp - 0x854);
    let vt = lw(c, grman + 0x10d8);
    let delta = c.lh(vt + 0x160) as u32;
    let method = lw(c, vt + 0x164);
    call(c, method, &[grman.wrapping_add(delta), 0, grman])?;
    let a0 = lw(c, gp - 0x84c);
    c.object::<GameModule>(this).stream_paused = 0;
    c.object::<GameModule>(this).flush_streamer = 0;
    call(c, 0x0027_8358, &[a0])?; // cSSXScriptEngine_Load

    // The 168-byte grid ("Nash"): 2x2x2 entries of 0x14 bytes, the word at +0x10 cleared.
    let grid = new(c, 0xa8, 0x4a_0000 + 0x2a58, 0)?;
    // The hash is typed from its allocation on (`ssx3_game_base::nash`).
    c.object::<ssx3_game_base::nash::NashHash>(grid);
    for k in 0..8usize {
        ssx3_game_base::nash::with_hash(c, grid, |h| h.roots[k].cell = 0);
    }
    c.object::<GameModule>(this).nash = grid;
    ssx3_game_base::nash::with_hash(c, grid, |h| {
        h.removals = 0;
        h.fwd_diff_cache = 0;
    });
    // (a0..a3 as the grid loops leave them; the removals' address goes along)
    let be = c.lend_at(&[grid + 0xa0], |c| {
        call(
            c,
            BE_GET_BE,
            &[0xffff_ffff, grid + 0xa0, 0xffff_ffff, grid + 0xa0],
        )
    })?;
    call(c, BE_GET_INTERFACE, &[be, 0])?;
    let font = new(c, 0x84, base - 0x4ab8, 0)?;
    let font = call(c, 0x0039_15e8, &[font, base - 0x4aa8, 0])?; // cFont_cFont (debug font)
    let comm = lw(c, gp - 0x204); // cGameComm_mGameComm
    c.object::<GameModule>(this).debug_font = font;
    if comm != 0 {
        call(c, 0x0025_8448, &[comm])?; // cGameComm_syncGame
    }

    // Stream, occlusion, world, lights, scripts, crowds, particles.
    let be = call(c, BE_GET_BE, &[])?;
    let iface = call(c, BE_GET_INTERFACE, &[be, 9])?;
    call(c, 0x0014_bd98, &[iface])?;
    let buckets = gp + 0x2898; // the bucket manager
    call(c, 0x0035_49e0, &[buckets, 9])?; // cBucketMan_init
    call(c, 0x0035_5260, &[buckets, 1])?; // cBucketMan_setsortflag
    call(c, 0x0016_c918, &[0x4c_0000 + 0x5830])?; // cCameraTriggerMan_init
    let stream_pause = call(c, 0x0024_2d10, &[])?; // cStreamPause_construct
    c.object::<GameModule>(this).stream_pause = stream_pause;
    let p = new(c, 0x114, base - 0x4a90, 0x2000_0000)?; // OcclusionMan
    let r = call(c, 0x0024_2500, &[p])?;
    c.object::<GameModule>(this).occlusion_man = r;
    let p = new(c, 0x18, 0x4a_0000 + 0x2a60, 0)?; // World
    let r = call(c, 0x003a_6688, &[p])?;
    GameModule::set_world(c, this, r);
    let p = new(c, 0x32a0, base - 0x4a80, 0x2000_0000)?; // WorldLightMan
    let nash = c.read_object::<GameModule, _>(this, |g| g.nash);
    let r = call(c, 0x002f_5180, &[p, nash])?;
    c.object::<GameModule>(this).world_light_man = r;
    let p = new(c, 0x498, base - 0x4a70, 0x2000_0000)?; // WScriptMan
    let r = call(c, 0x0030_87d0, &[p])?;
    c.object::<GameModule>(this).wscript_man = r;
    let p = new(c, 0x2720, base - 0x4a60, 0x2000_0000)?; // CrowdMan2d
    let r = call_direct(c, CROWD_MAN_2D_CTOR, &[p])?;
    c.object::<GameModule>(this).crowd_man_2d = r;
    let p = new(c, 0x9c4, base - 0x4a50, 0x2000_0000)?; // CrowdMan3d
    let r = call(c, 0x0034_3a68, &[p])?;
    c.object::<GameModule>(this).crowd_man_3d = r;
    let p = new(c, 0x10, base - 0x4a40, 0x2000_0000)?; // MultiParticleMan
    let r = call(c, 0x0035_79c8, &[p])?;
    c.object::<GameModule>(this).multi_particle_man = r;
    let p = new(c, 0x10, base - 0x4a28, 0x2000_0000)?; // InstancesMan
    let r = call(c, 0x0035_1030, &[p, 0x80, 0x40])?; // cWScriptCompile_parseKeywords
    c.object::<GameModule>(this).instance_man = r;
    call(c, 0x0038_acd0, &[0x50_0000 + 0x47f8])?; // cIrradianceDataBase_Load
    let p = new(c, 0x10, base - 0x6580, 0x2000_0000)?; // LoadIndicator
    let r = call(c, 0x001f_30c0, &[p])?;
    c.object::<GameModule>(this).load_indicator = r;
    let p = new(c, 8, 0x4a_0000 + 0x2a68, 0)?; // BigFile
    let r = call(c, 0x0031_6898, &[p])?;
    c.object::<GameModule>(this).track_big_file = r;
    call(c, 0x0022_f6b0, &[this])?; // cGame_loadTrack
    let p = new(c, 0x688, 0x4a_0000 + 0x2a70, 0)?; // Replay
    let r = call(c, 0x0026_efb8, &[p])?;
    c.object::<GameModule>(this).replay = r;
    let p = new(c, 1, base - 0x4a18, 0)?; // FXLoader
    let r = call(c, 0x002d_bd10, &[p, 0])?;
    c.object::<GameModule>(this).fx_loader = r;
    let app = lw(c, gp - 0x848);
    let a0 = lw(c, app + 0x78);
    call(c, BE_GET_INTERFACE, &[a0, 7])?; // network interface

    // The input-sync queue from the latency (network games), else seed the random generators.
    if lw(c, NETWORK_OPT) != 0 {
        let comm = lw(c, gp - 0x204);
        let app = lw(c, gp - 0x848);
        c.lwc1(1, comm + 0x120);
        c.cvt_s_w(1, 1);
        c.lwc1(0, NETWORK_OPT + 0x10);
        c.lwc1(2, app + 0x14);
        c.mul_s(1, 1, 2);
        c.add_s(0, 0, 1);
        c.div_s(0, 0, 2);
        c.cvt_w_s(1, 0);
        c.mfc1(T0, 1);
        let len = (c.g[T0][0] as u32).wrapping_add(2);
        let p = new(c, 0x44, base - 0x4a08, 0)?; // InputSync
        let comm = lw(c, gp - 0x204);
        let n = lw(c, comm + 0x120);
        let r = call(c, 0x0023_7060, &[p, len, n])?;
        c.object::<GameModule>(this).input_sync = r;
    } else {
        c.g[A0][0] = NETWORK_OPT as u64;
        let seed = call(c, 0x0031_77f0, &[NETWORK_OPT])?; // BXrand
        call(c, 0x0023_7cb0, &[seed])?; // GMsrand
    }

    // The AI (its set-up awaited), the playback manager, the replay.
    let p = new(c, 0xd0, 0x4a_0000 + 0x2a78, 0)?; // AI
    let ai = call(c, 0x0012_86a0, &[p])?;
    c.object::<GameModule>(this).ai = ai;
    let vt = lw(c, ai + Ai::VTABLE);
    let delta = c.lh(vt + 0x10) as u32;
    let method = lw(c, vt + 0x14);
    let ai_this = ai.wrapping_add(delta);
    if method == AI_INIT {
        c.g[A0][0] = sx(ai_this);
        c.g[A1][0] = sx(method);
        crate::game::ai::aijobs::ai_init(cx, ai_this).await?;
    } else {
        call(c, method, &[ai_this, method])?; // AI vtable slot 2
    }
    let c = cx.cpu();
    progress_set(c, gp, 0x425c_0000)?; // 55
    let p = new(c, 0x7c, base - 0x49f8, 0x2000_0000)?; // PlaybackMan
    let r = call(c, 0x0026_c458, &[p, 0x28])?;
    let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
    c.object::<GameModule>(this).playback_man = r;
    call(c, 0x0026_f180, &[replay])?; // cReplay_init
    let app = lw(c, gp - 0x848);
    let a0 = lw(c, app + 0x78);
    let save_iface = call(c, BE_GET_INTERFACE, &[a0, 5])?;
    let do_replay = lw(c, gp - 0x1ec8) != 0; // cBESaveInterface_bDoReplay

    if do_replay {
        // The AI riders and game mode, the podium actors, the AI actors (by mode and sub
        // mode), then wait until the AI is loaded.
        let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
        call(c, 0x0012_8958, &[ai])?; // cAI_initAIRiders
        let app = lw(c, gp - 0x848);
        let a0 = lw(c, app + 0xc0);
        let sub = c.lb(NEW_RACE + 0x4a) as u8;
        call(c, 0x0023_8160, &[a0, sub as u32])?; // cGameModeMan_initGameMode
        let buf = call(c, 0x0015_26d0, &[save_iface])?; // getGameReplayBuffer
        let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
        call(c, 0x0012_bac0, &[ai, buf.wrapping_add(0x20)])?; // cAI_setPodiumActorList
        let mode = c.lb(NEW_RACE + 0x48) as u8;
        let sub = c.lb(NEW_RACE + 0x4a) as u8;
        let mut start_actors = mode != 4;
        if start_actors {
            c.g[A1][0] = 5;
            if (mode == 5 && sub != 4) || (mode == 6 && sub != 5) {
                start_actors = false;
            }
        }
        if start_actors {
            let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
            if c.read_object::<Ai, _>(ai, |a| a.computers_allocated) == 0 {
                call(c, 0x0012_8998, &[ai, if mode != 0 { 2 } else { 0 }])?; // cAI_initAIActors
                let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
                c.object::<Ai>(ai).computer_actors_active = 0;
            }
        }
        loop {
            let c = cx.cpu();
            let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
            if call(c, 0x0012_a180, &[ai])? != 0 {
                break; // cAI_isAILoadedAndReady
            }
            let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
            call(c, 0x0012_96f8, &[ai])?; // cAI_loadRiders
            c.g[A0][0] = 1;
            cx.sleep(1).await; // THREAD_yieldticks(1)
        }
        let c = cx.cpu();
        let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
        call(c, 0x0027_0ef8, &[replay])?; // cReplay_initLoad
        let buf = call(c, 0x0015_26d0, &[save_iface])?;
        let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
        call(c, 0x0027_1758, &[replay, buf])?; // cReplay_load
        let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
        call(c, 0x0027_0f18, &[replay])?; // cReplay_purgeLoad
        call(c, 0x0015_2728, &[save_iface])?; // releaseReplayBuffer
    }
    let c = cx.cpu();

    // The view manager (the player count, or 1 for network games).
    let view_name = base - 0x49e8;
    let network = lw(c, NETWORK_OPT) != 0;
    let p = new(c, 0x38, view_name, 0x2000_0000)?;
    let players = if network { 1 } else { lw(c, PLAYER_COUNT) };
    let r = call_direct(c, GAME_VIEW_MAN_CTOR, &[p, players])?;
    c.object::<GameModule>(this).view_man = r;
    if lw(c, NETWORK_OPT) != 0 && lw(c, NETWORK_OPT + 8) == 0 {
        // Joined client: aim the chase camera at the second player's rider.
        let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
        let second = c.read_object::<Ai, _>(ai, |a| a.players[1]);
        let rider = if second != 0 { lw(c, second + 0x18) } else { 0 };
        let view = c.read_object::<GameModule, _>(this, |g| g.view_man);
        let a0 = lw(c, view + 4);
        call(c, 0x0015_edc8, &[a0, rider])?;
    }

    // Menu system, menu graphics.
    let p = new(c, 0x68, 0x4a_0000 + 0x2a80, 0)?; // MenuSys
    let menu = call(c, 0x002c_c018, &[p])?;
    let font = c.read_object::<GameModule, _>(this, |g| g.debug_font);
    c.object::<GameModule>(this).menu_sys = menu;
    c.sw(menu + 0x58, font as u64);
    let app = lw(c, gp - 0x848);
    let menu_sys = c.read_object::<GameModule, _>(this, |g| g.menu_sys);
    let v = lw(c, app + 0xb0);
    c.sw(menu_sys + 0x5c, v as u64);
    let file = call(c, 0x003e_18c8, &[base - 0x49d8, 0x100, menu_sys])?; // FILE_load("menu.ssh")
    let grman = lw(c, gp - 0x854);
    let off = lw(c, file + 0x14);
    let vt = lw(c, grman + 0x10d8);
    let delta = c.lh(vt + 0x160 + 0x10) as u32;
    let method = lw(c, vt + 0x174);
    let tex = call(
        c,
        method,
        &[
            grman.wrapping_add(delta),
            file.wrapping_add(off),
            0x4a_0000 + 0x2a88,
            0,
            1,        // owned: copy the texels, the file is freed below
            u32::MAX, // id -1: a fresh texture slot
        ],
    )?; // graphics vslot: texture from .ssh
    let menu_sys = c.read_object::<GameModule, _>(this, |g| g.menu_sys);
    c.object::<GameModule>(this).box_texture_id = tex as i32;
    c.sw(menu_sys + 0x60, tex as u64);
    if file != 0 {
        call(c, 0x0031_7e98, &[file])?; // cMemMan_free
    }
    progress_set(c, gp, 0x42ba_0000)?; // 93

    // Two transition managers and two splash managers.
    for i in 0..2u32 {
        let p = new(c, 0x84, base - 0x49c0, 0)?;
        let r = call(c, 0x002e_4228, &[p, 3, i])?; // cTransitionMan(3, i)
        c.object::<GameModule>(this).transition_man[i as usize] = r;
        let p = new(c, 0x1030, base - 0x49b0, 0)?;
        let r = call(c, 0x002f_3550, &[p, 2, i])?; // cSplashManager(2, i)
        c.object::<GameModule>(this).splash_manager[i as usize] = r;
    }

    // Cut-scene transitions, flags, snow, audio, the UI engine.
    let p = new(c, 0x48, base - 0x49a0, 0)?;
    let r = call(c, 0x002e_a670, &[p, 3])?; // cCutSceneTransitionMan
    c.object::<GameModule>(this).cut_scene_transition_man = r;
    let p = new(c, 0x1718, base - 0x4988, 0)?;
    let r = call(c, 0x0034_c428, &[p, 2])?; // cFlagManager
    c.object::<GameModule>(this).flag_manager = r;
    let p = new(c, 0x60, base - 0x4978, 0)?;
    let r = call(c, 0x002e_5920, &[p, 2])?; // cSnowFall
    let audio = lw(c, gp + 0x410); // gSSXAudio
    c.object::<GameModule>(this).update_tick = 0;
    c.object::<GameModule>(this).snow_fall = r;
    call(c, 0x0028_62a8, &[audio])?; // cSSXAudio_InGameLoad
    progress_set(c, gp, 0x42c6_0000)?; // 99
    let p = new(c, 0x70, base - 0x4968, 0)?; // UIEngine
    let ui = call(c, 0x0039_7b08, &[p])?;
    let app = lw(c, gp - 0x848);
    c.object::<GameModule>(this).ui_engine = ui;
    let locale = lw(c, app + 0x8c); // FELocale
    c.sw(ui + 0x10, locale as u64);
    let name = base - 0x4958;
    let b8 = c.lb(name + 8) as u32;
    let b10 = c.lb(name + 0xa) as u32;
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    call(c, 0x0039_7c40, &[ui, name, b10, b8])?; // cUIEngine_loadFile
    let input = new(c, 0x1c, base - 0x4948, 0)?; // OVUIInput (data)
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    c.sb(input + 4, 0);
    c.sw(input + 8, (0x47_0000u32 - 0x2e30) as u64); // cFEInput vtable
    c.sw(input + 0x18, 0);
    c.sw(input + 0xc, 0);
    c.sw(input + 0x10, 0);
    c.sw(input + 0x14, 0);
    c.sw(ui + 0xc, input as u64);
    let p = new(c, 8, base - 0x4938, 0)?; // OVUISound
    let r = call(c, 0x001a_2f38, &[p])?;
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    let app = lw(c, gp - 0x848);
    c.sw(ui + 0x14, r as u64);
    let fonts = lw(c, app + 0x88); // Fonts
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    c.sw(ui + 8, fonts as u64);
    let p = new(c, 0xc98, base - 0x4928, 0)?; // cOVStateHUD1P
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    let hud = call(c, 0x001e_9a30, &[p, ui, 0])?;
    let mode = (lw(c, hud + 0x1c) & 0xffff_c0ff) | 0x500; // mode 5
    c.sw(hud + 0x1c, mode as u64);
    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    call(c, 0x0039_f238, &[ui + 0x18, hud])?; // cUIStateStack_pushExplicit

    // The state machine fields start cleared; `cGameState_mpGame = self`.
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
    c.sw(gp - 0x488, this as u64);

    let first_state = if !do_replay {
        // Preload state 10 and wait for it.
        call(c, 0x0023_1278, &[this, 0xa])?; // cGame_setPreloadState
        loop {
            let c = cx.cpu();
            call(c, 0x0023_0f40, &[this])?; // cGame_updateState
            c.g[A0][0] = 0;
            cx.sleep(1).await; // EAThread_Yield(0)
            let c = cx.cpu();
            if call(c, 0x0023_12d8, &[this])? != 0 {
                break; // cGame_isPreloadedStateReady
            }
        }
        let c = cx.cpu();
        let comm = lw(c, gp - 0x204);
        if comm != 0 {
            call(c, 0x0025_86b0, &[comm])?; // cGameComm_syncWait
        }
        0xa
    } else {
        // Replay: hand the replay its seed, start state 0x10.
        let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
        let seed = lw(c, gp + 0x394);
        call(c, 0x0026_f898, &[replay, seed])?;
        0x10
    };
    let c = cx.cpu();
    call(c, 0x0023_1250, &[this, first_state, 0, 0])?; // cGame_setState

    // The three object nodes with their managers.
    let p = new(c, 0x14, base - 0x4918, 0)?; // AIVisualEffectsMan node
    call(c, 0x0035_4648, &[p, 6])?; // cObjNode_cObjNode1
    c.sw(p + 0xc, (base - 0x34a0) as u64);
    let r = call(c, 0x002f_0390, &[])?; // cAIVisualEffectsMan_construct
    c.object::<GameModule>(this).ai_visual_effects_man = p;
    c.sw(p + 0x10, r as u64);
    let p = new(c, 0x14, base - 0x4900, 0)?; // VisualEffectsMan node
    call(c, 0x0035_4648, &[p, 3])?;
    c.sw(p + 0xc, (base - 0x2f90) as u64);
    let r = call(c, 0x002f_0510, &[])?; // cVisualEffectsMan_construct
    c.object::<GameModule>(this).visual_effects_man = p;
    c.sw(p + 0x10, r as u64);
    let p = new(c, 0x14, base - 0x48e8, 0)?; // SSXStatsMan node
    call(c, 0x0035_4648, &[p, 4])?;
    c.sw(p + 0xc, (base - 0x3518) as u64);
    let r = call(c, 0x002d_2100, &[])?; // SSXStatsMan construct
    c.object::<GameModule>(this).stats_man = p;
    c.sw(p + 0x10, r as u64);
    Ok(())
}

/// `cGame_load` as a registered job (`WORKER_JOBS`).
pub fn game_module_load_native(
    mut cx: Ctx,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> {
    Box::pin(async move {
        let this = cx.cpu().g[A0][0] as u32;
        if game_module_load(&mut cx, this).await.is_err() {
            let c = cx.cpu();
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "GameModule_Load job unwound");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::mix;
    use crate::difftest::{DATA, GAME_GP, Rng, SP, fill, fresh, scramble, vectors};
    use ssx3_ee_rt::funcs::{FnEntry, register_functions};
    use std::cell::{Cell, RefCell};

    pub(crate) const AI_OBJ: u32 = DATA + 0x8_8000;

    pub(crate) const AI_VT: u32 = DATA + 0x8_9000;

    pub(crate) const APP: u32 = DATA + 0x8_0800;

    /// Stub controls (`DATA + 0x200000` and up).
    pub(crate) const CTRL: u32 = DATA + 0x20_0000;

    /// Fixture layout (all in `DATA..DATA+0xfffff`, above the fakes' pointer
    /// range `0x800000..0x840000`).
    pub(crate) const GAME: u32 = DATA + 0x8_0000;

    pub(crate) const GAME_COMM: u32 = DATA + 0x8_a000;

    pub(crate) const GRMAN: u32 = DATA + 0x8_4000;

    pub(crate) const GRMAN_VT: u32 = DATA + 0x8_6000;

    /// `cBENetworkInterface_networkOpt` and `cBENewRaceInterface_newRace`.
    pub(crate) const T_NETWORK_OPT: u32 = 0x0053_4b30;

    pub(crate) const T_NEW_RACE: u32 = 0x0053_5bc8;

    pub(crate) const SECOND_PLAYER: u32 = DATA + 0x8_9400;

    const CHILD_ENV: &str = "SSX3_GMLJOB_CHILD";
    static EMPTY: [FnEntry; 0] = [];

    thread_local! {
        /// (callee, a0..a3, f12, f13) of every recorded call.
        static LOG: RefCell<Vec<[u64; 7]>> = const { RefCell::new(Vec::new()) };
        /// The call index at which the callee unwinds.
        static UNWIND_AT: Cell<u32> = const { Cell::new(u32::MAX) };
        /// The world its constructor returned.
        static WORLD: Cell<u32> = const { Cell::new(0) };
    }

    /// Every callee misses the (empty) function table and lands here: record the call, return
    /// a hash pointer (or the fixture's forced result), clobber the caller-saved registers.
    /// The two yield functions the typed code replaces by a sleep are not recorded.
    fn rec(c: &mut Cpu, target: u32, ret: u32) {
        if target == 0x003e_5398 || target == 0x003e_52b0 {
            c.pc = ret;
            return;
        }
        let n = LOG.with(|l| l.borrow().len()) as u32;
        LOG.with(|l| {
            l.borrow_mut().push([
                target as u64,
                c.g[A0][0],
                c.g[A1][0],
                c.g[A2][0],
                c.g[A3][0],
                c.f[12] as u64,
                c.f[13] as u64,
            ])
        });
        let h = mix(target as u64 ^ (n as u64) << 40);
        let ready = |c: &mut Cpu, zeros: u32, count: u32| {
            let k = c.bus.read32(count);
            c.bus.write32(count, k + 1);
            k >= c.bus.read32(zeros)
        };
        let v0 = match target {
            0x0012_86a0 => AI_OBJ as u64,
            0x0012_a180 | 0x0023_12d8 => {
                let (z, k) = if target == 0x0012_a180 {
                    (CTRL, CTRL + 4)
                } else {
                    (CTRL + 8, CTRL + 0xc)
                };
                if ready(c, z, k) {
                    0x0080_0000 + (h & 0x3fff0)
                } else {
                    0
                }
            }
            0x003e_18c8 => {
                if c.bus.read32(CTRL + 0x10) != 0 {
                    0
                } else {
                    (DATA + 0x8_c000) as u64
                }
            }
            _ => 0x0080_0000 + (h & 0x3fff0),
        };
        match target {
            0x003a_6688 => WORLD.set(v0 as u32),
            // `cGame_loadTrack`: plugins look for the world from here on, in guest memory
            // (`docs/plugins.md`). Not to be made typed.
            0x0022_f6b0 => assert_eq!(c.bus.read32(GAME + 0x10), WORLD.get()),
            _ => {}
        }
        c.g[V0][0] = v0;
        c.g[V1][0] = mix(h);
        for (i, r) in [AT, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9]
            .into_iter()
            .enumerate()
        {
            c.g[r][0] = mix(h + i as u64);
        }
        c.pc = if n == UNWIND_AT.with(Cell::get) {
            0xdead_0000 | n << 4
        } else {
            ret
        };
    }

    fn rec_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        rec(c, target, ra)
    }

    fn rec_jump_out(c: &mut Cpu, pc: u32, _s: u32, _e: u32) {
        rec_miss(c, pc)
    }

    fn rec_syscall(c: &mut Cpu, at: u32) {
        let ret = c.pc;
        rec(c, at, ret)
    }

    /// Network or local, replay or not, every mode and sub-mode pair, the wait loops, a failing menu
    /// file load, unwinds at random call indices.
    fn setup(c: &mut Cpu, seed: u32) {
        register_functions(&EMPTY);
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ 0x22_ebc8);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        c.hooks.miss = rec_miss;
        c.hooks.jump_out = rec_jump_out;
        c.hooks.syscall = rec_syscall;
        UNWIND_AT.with(|u| {
            u.set(if r.next_u32() % 3 == 0 {
                r.next_u32() % 100
            } else {
                u32::MAX
            })
        });
        fill(c, &mut r, SP - 0x100, 0x40);
        let bits = r.next_u32();
        let gp = GAME_GP;
        c.pc = 0x0022_ebc8;
        c.g[A0][0] = GAME as u64;
        // The application object (gp - 0x848): clock step, back end, fonts, ...
        c.bus.write32(gp.wrapping_sub(0x848), APP);
        c.bus.write32(APP + 0x14, 0x3c88_8889); // 1/60
        for off in [0x78u32, 0x88, 0x8c, 0xb0, 0xc0] {
            c.bus.write32(APP + off, r.next_u32());
        }
        // Graphics manager (gp - 0x854) and its vtable slots (delta, method).
        c.bus.write32(gp.wrapping_sub(0x854), GRMAN);
        c.bus.write32(GRMAN + 0x10d8, GRMAN_VT);
        for off in [0x160u32, 0x170] {
            c.bus.write16(GRMAN_VT + off, (r.next_u32() & 0xfc) as u16);
            c.bus
                .write32(GRMAN_VT + off + 4, if bits & 1 == 0 { 0x4000 } else { 0 });
        }
        // Game comm (gp - 0x204), network options, replay flag.
        let comm = bits & 2 != 0;
        c.bus
            .write32(gp.wrapping_sub(0x204), if comm { GAME_COMM } else { 0 });
        c.bus.write32(GAME_COMM + 0x120, 2 + (bits >> 8) % 6);
        let network = bits & 4 != 0;
        c.bus.write32(T_NETWORK_OPT, network as u32);
        c.bus.write32(T_NETWORK_OPT + 8, (bits & 8 != 0) as u32); // bIsHost
        c.bus
            .write32(T_NETWORK_OPT + 0x10, 0x4220_0000 + (r.next_u32() & 0xffff)); // latency
        let replay = bits & 0x10 != 0;
        c.bus.write32(gp.wrapping_sub(0x1ec8), replay as u32);
        c.bus.write32(gp + 0x394, r.next_u32());
        // Race set-up bytes: mode, flag, sub mode.
        let modes: [(u8, u8); 8] = [
            (4, 0),
            (5, 4),
            (5, 1),
            (6, 5),
            (6, 2),
            (0, 0),
            (3, 1),
            (5, 5),
        ];
        let (mode, sub) = modes[((bits >> 5) & 7) as usize];
        c.bus.write8(T_NEW_RACE + 0x48, mode);
        c.bus.write8(T_NEW_RACE + 0x49, (bits >> 9 & 1) as u8);
        c.bus.write8(T_NEW_RACE + 0x4a, sub);
        c.bus.write32(0x0053_5bfc, 1 + (bits >> 10) % 4); // player count
        // AI object: vtable slot 2, "already has actors", second player.
        c.bus.write32(AI_OBJ + 0xcc, AI_VT);
        c.bus.write16(AI_VT + 0x10, 0);
        c.bus.write32(AI_VT + 0x14, 0x4000);
        c.bus.write32(AI_OBJ + 0x80, (bits >> 12 & 1) as u32);
        c.bus.write32(
            AI_OBJ + 0x44,
            if bits >> 13 & 1 != 0 {
                SECOND_PLAYER
            } else {
                0
            },
        );
        c.bus.write32(SECOND_PLAYER + 0x18, r.next_u32());
        // Controls: loops that go round 0..2 times, file load failing.
        c.bus.write32(CTRL, (bits >> 14) % 3);
        c.bus.write32(CTRL + 8, (bits >> 16) % 3);
        c.bus.write32(
            CTRL + 0x10,
            (bits >> 18 & 1 != 0 && bits >> 19 & 1 != 0) as u32,
        );
    }

    fn typed(c: &mut Cpu) {
        let this = c.g[A0][0] as u32;
        crate::difftest::run_job(c, move |mut cx| async move {
            let _ = game_module_load(&mut cx, this).await;
        });
    }

    /// One run: the machine after `f`, the calls it made, the stack window.
    fn run(f: fn(&mut Cpu), seed: u32) -> (Box<Cpu>, Vec<[u64; 7]>, std::ops::Range<u32>) {
        let mut c = fresh();
        setup(&mut c, seed);
        let sp = c.g[29][0] as u32;
        LOG.with(|l| l.borrow_mut().clear());
        f(&mut c);
        c.flush_objects();
        (
            c,
            LOG.with(|l| std::mem::take(&mut *l.borrow_mut())),
            sp - 0x1000..sp,
        )
    }

    fn child_run() {
        let seeds = crate::difftest::seed_count(160);
        let mut total = 0;
        for seed in 0..seeds {
            let (b, calls_b, skip) = run(typed, seed);
            if vectors::replay() {
                total += calls_b.len();
                let mut outcome = vectors::Digest::default();
                calls_b.iter().flatten().for_each(|v| outcome.u64(*v));
                outcome.ram(&b, &[skip]);
                vectors::check_outcome(seed, &outcome);
                continue;
            }
            let (a, calls_a, _) = run(ssx3_ee::s05::f_0022ebc8__generated, seed);
            total += calls_a.len();
            assert_eq!(calls_a.len(), calls_b.len(), "seed {seed}: number of calls");
            for (i, (x, y)) in calls_a.iter().zip(&calls_b).enumerate() {
                assert!(
                    crate::difftest::same_call(x, y),
                    "seed {seed}: call {i}: {x:x?} vs {y:x?}"
                );
            }
            let mut diffs = Vec::new();
            for page in (0..a.bus.ram.len().min(b.bus.ram.len()) / 4096).filter(|p| {
                a.bus.dirty[p / 64] >> (p % 64) & 1 != 0 || b.bus.dirty[p / 64] >> (p % 64) & 1 != 0
            }) {
                for i in (page * 4096..page * 4096 + 4096).step_by(4) {
                    if !skip.contains(&(i as u32)) && a.bus.ram[i..i + 4] != b.bus.ram[i..i + 4] {
                        diffs.push(format!(
                            "ram {i:#x}: {:02x?} vs {:02x?}",
                            &a.bus.ram[i..i + 4],
                            &b.bus.ram[i..i + 4]
                        ));
                    }
                }
            }
            assert!(
                diffs.is_empty(),
                "seed {seed}: {:#?}",
                &diffs[..diffs.len().min(8)]
            );
        }
        assert!(total > 0, "no calls recorded");
    }

    /// The typed `cGame_load` against the generated body over the machines of [`setup`]: the same
    /// guest calls with the same arguments (a0..a3, f12, f13) in the same order and the same RAM
    /// outside the stack window. Runs in a child process: the function table is empty so every
    /// callee lands in the recorder (the yield calls are not recorded: the typed code sleeps).
    #[test]
    fn game_module_load_typed_matches() {
        if std::env::var_os(CHILD_ENV).is_some() {
            return child_run();
        }
        let name = format!(
            "{}::game_module_load_typed_matches",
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
