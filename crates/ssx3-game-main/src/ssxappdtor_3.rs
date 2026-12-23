//! `ssxappdtor_3` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-ssxappdtor-3`): the sim-step pause/AI/process-list update, the Conquer load
//! state's screen/widget init, the empty state and mode-handler leaves, and the two overlay-title
//! copy wrappers.
//!
//! `GameModule` (`crates/ssx3-game-main/src/ssxappdtor_3.rs` offsets below; `world.md` GameModule
//! fields) and the global objects stay in guest RAM at their real layouts because register-level
//! code still reads them: `+0x0c` raceMan, `+0x28` replay, `+0x30` scriptMan, `+0x34` playback,
//! `+0x38`/`+0x3c`/`+0x40` crowd2d/crowd3d/multiParticle, `+0x4c` worldSound, `+0x7c` inputSync,
//! `+0x84` views, `+0xac` frameTicks, `+0x214` curStateId; `gp+0x2898` process list,
//! `gp-0x6a0` pause flag word (`D_004A2A50`), `gp-0x84c` script engine (`D_004A28A4`).
//! The Conquer loader's `+0x10` engine word and `+0x40` screen pointer also stay in guest RAM.
//! Calls into code that is still register-level go through `call_full` by address with whole
//! 64-bit register lanes (same-unit calls included), so the call logs match the generated
//! bodies'. `GameModule_SimStep`'s final list walk keeps its structured-loop event back edge.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument lanes for callees that ignore them, and the incidental `v0` of
//! void paths. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::GameModule;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `InputSync_IsReady(inputSync)` (0x237950).
const INPUT_SYNC_IS_READY: u32 = 0x0023_7950;
/// `GameModule_ProcessStateChange(self)` (0x230f40).
const GAME_MODULE_PROCESS_STATE_CHANGE: u32 = 0x0023_0f40;
/// `ProcessList_MergePending(list, 1)` (0x354c98).
const PROCESS_LIST_MERGE_PENDING: u32 = 0x0035_4c98;
/// `func_0026F4A8(replay)` (0x26f4a8).
const REPLAY_UPDATE_A: u32 = 0x0026_f4a8;
/// `Replay_IsPaused(replay)` (0x270280).
const REPLAY_IS_PAUSED: u32 = 0x0027_0280;
/// `InputSync_ApplyInput(inputSync)` (0x2379c8).
const INPUT_SYNC_APPLY_INPUT: u32 = 0x0023_79c8;
/// `func_0026CE50(playback)` (0x26ce50).
const PLAYBACK_ACTIVE: u32 = 0x0026_ce50;
/// `ProcessList_UpdatePriority(list, priority)` (0x354f98).
const PROCESS_LIST_UPDATE_PRIORITY: u32 = 0x0035_4f98;
/// `ProcessList_PostUpdatePriority(list, 1)` (0x355028).
const PROCESS_LIST_POST_UPDATE_PRIORITY: u32 = 0x0035_5028;
/// `func_00309270(scriptMan)` (0x309270).
const SCRIPT_MAN_UPDATE: u32 = 0x0030_9270;
/// `func_002294C8(crowd2d)` (0x2294c8).
const CROWD2D_UPDATE: u32 = 0x0022_94c8;
/// `func_003440C8(crowd3d)` (0x3440c8).
const CROWD3D_UPDATE: u32 = 0x0034_40c8;
/// `func_00357BF8(multiParticle)` (0x357bf8).
const MULTIPARTICLE_UPDATE: u32 = 0x0035_7bf8;
/// `cGameViewMan_updateAll(views)` (0x22e840).
const VIEW_MAN_UPDATE_ALL: u32 = 0x0022_e840;
/// `func_002B7848(worldSound, view + 0x20, i)` (0x2b7848).
const WORLD_SOUND_UPDATE: u32 = 0x002b_7848;

/// `GetHashValue32(name)` (0x317670).
const GET_HASH_VALUE_32: u32 = 0x0031_7670;
/// `cUIEngine_addScreenByHashName(engine, self, hash, 0)` (0x397cc0).
const ADD_SCREEN_BY_HASH_NAME: u32 = 0x0039_7cc0;
/// `cUIScreen_playFrame(screen, 0, 0)` (0x39c870).
const PLAY_FRAME: u32 = 0x0039_c870;
/// `cBE_getBE()` (0x14dc80).
const BE_GET_BE: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, 1)` (0x14dd58).
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `func_00147618(iface, 0)` (0x147618).
const CONTROLLER_MAPPING: u32 = 0x0014_7618;
/// `cUIScreen_getObjectByHashName(screen, hash)` (0x39d860).
const GET_OBJECT_BY_HASH_NAME: u32 = 0x0039_d860;

/// `func_002C2508(overlay + 0x276, src)` (0x2c2508).
const OVERLAY_SET_TITLE_W: u32 = 0x002c_2508;
/// `func_002C2540(overlay + 0x276, src)` (0x2c2540).
const OVERLAY_SET_TITLE_A: u32 = 0x002c_2540;

// --- GameModule, globals and loader offsets. --------------------------------------------------

/// GameModule fields (`world.md`).
#[cfg(all(test, feature = "ee-reference"))]
const GM_RACE_MAN: u32 = 0x0c;
#[cfg(all(test, feature = "ee-reference"))]
const GM_REPLAY: u32 = 0x28;
#[cfg(all(test, feature = "ee-reference"))]
const GM_SCRIPT_MAN: u32 = 0x30;
#[cfg(all(test, feature = "ee-reference"))]
const GM_PLAYBACK: u32 = 0x34;
#[cfg(all(test, feature = "ee-reference"))]
const GM_CROWD2D: u32 = 0x38;
#[cfg(all(test, feature = "ee-reference"))]
const GM_CROWD3D: u32 = 0x3c;
#[cfg(all(test, feature = "ee-reference"))]
const GM_MULTIPARTICLE: u32 = 0x40;
#[cfg(all(test, feature = "ee-reference"))]
const GM_WORLD_SOUND: u32 = 0x4c;
#[cfg(all(test, feature = "ee-reference"))]
const GM_INPUT_SYNC: u32 = 0x7c;
#[cfg(all(test, feature = "ee-reference"))]
const GM_VIEWS: u32 = 0x84;
#[cfg(all(test, feature = "ee-reference"))]
const GM_FRAME_TICKS: u32 = 0xac;
#[cfg(all(test, feature = "ee-reference"))]
const GM_CUR_STATE_ID: u32 = 0x214;

/// `D_004A2A50` / `D_004A5988` / `D_004A28A4` gp-relative slots.
const GP_PAUSE_FLAGS: u32 = 0x6a0;
const GP_PROCESS_LIST: u32 = 0x2898;
const GP_SCRIPT_ENGINE: u32 = 0x84c;

/// Pause/AI flag bits in `D_004A2A50`.
const PAUSE_FLAG_1: u32 = 0x1;
const PAUSE_FLAG_2: u32 = 0x2;
const PAUSE_FLAG_4: u32 = 0x4;
const PAUSE_FLAG_8: u32 = 0x8;
const PAUSE_FLAG_10: u32 = 0x10;

/// `raceMan` virtual slot: vtable at `+0xcc`, slot at `+0x18` (delta) / `+0x1c` (fn).
const RACE_MAN_VTABLE: u32 = 0xcc;
const RACE_MAN_UPDATE_SLOT: u32 = 0x18;
/// Script-engine global virtual slot: vtable at `+0x2a8`, slot at `+0x28` / `+0x2c`.
const ENGINE_VTABLE: u32 = 0x2a8;
const ENGINE_VIRTUAL_SLOT: u32 = 0x28;

/// `GameModule_SimStep` list-walk back edge.
const SIM_STEP_LOOP_HEAD: u32 = 0x0024_50c8;

/// `cGameLoadStateConquer_Init` self fields (engine world pointer and screen pointer).
const CONQUER_SELF_ENGINE: u32 = 0x10;
const CONQUER_SELF_SCREEN: u32 = 0x40;
/// Hash-string globals hashed by Conquer init (`D_0047BCE8`, `D_0047BCF8` and friends).
const HASH_SCREEN_NAME: u32 = 0x0047_bcd8;
const HASH_CTRL_DEFAULT: u32 = 0x0047_bce8;
const HASH_CTRL_DEFAULT_2: u32 = 0x0047_bd08;
const HASH_CTRL_PRO: u32 = 0x0047_bcf8;
const HASH_CTRL_PRO_2: u32 = 0x0047_bd18;
/// Widget object's vtable pointer (`+0x8`) and `setVisible` slot (`+0x48` / `+0x4c`).
const WIDGET_VTABLE: u32 = 0x08;
const WIDGET_SET_VISIBLE_SLOT: u32 = 0x48;
/// Overlay manager title field offset (`overlay + 0x276`).
const OVERLAY_TITLE: u32 = 0x276;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn read32(c: &mut Cpu, addr: u32) -> u32 {
    c.lw(addr) as u32
}

#[inline]
fn gp_low(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

#[inline]
fn process_list(c: &Cpu) -> u64 {
    sx(gp_low(c).wrapping_add(GP_PROCESS_LIST))
}

#[inline]
fn pause_flags(c: &mut Cpu) -> u32 {
    let gp = gp_low(c);
    read32(c, gp.wrapping_sub(GP_PAUSE_FLAGS))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- GameModule_SimStep (0x00244e60). ---------------------------------------------------------

/// `void GameModule_SimStep(GameModule *self)` (0x244e60): the input-sync ready gate, the state-3
/// pending merge, the pause/flag-driven process-list priority updates, the race-manager and
/// script-engine virtual updates, the view counter, and the per-view world-sound update walk.
///
/// `this_full` is the whole incoming `a0` (forwarded whole to `GameModule_ProcessStateChange`);
/// memory accesses use its low word as the generated body does.
pub fn game_module_sim_step(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let process_list = process_list(c);

    let mut run_body = true;
    let input_sync = sx(c.read_object::<GameModule, _>(this, |g| g.input_sync));
    if input_sync != 0 {
        let ready = call_full(c, INPUT_SYNC_IS_READY, [input_sync, 0, 0, 0, 0, 0, 0, 0])?;
        if ready == 0 {
            run_body = false;
        }
    }

    if run_body {
        let cur_state = sx(c.read_object::<GameModule, _>(this, |g| g.current_state_id as u32));
        if cur_state == 3 {
            call_full(
                c,
                GAME_MODULE_PROCESS_STATE_CHANGE,
                [this_full, 0, 0, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                PROCESS_LIST_MERGE_PENDING,
                [process_list, 1, 0, 0, 0, 0, 0, 0],
            )?;
        } else {
            call_full(
                c,
                GAME_MODULE_PROCESS_STATE_CHANGE,
                [this_full, 0, 0, 0, 0, 0, 0, 0],
            )?;
        }

        let flags = pause_flags(c);
        if flags & PAUSE_FLAG_1 == 0 {
            let replay = sx(c.read_object::<GameModule, _>(this, |g| g.replay));
            call_full(c, REPLAY_UPDATE_A, [replay, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let replay = sx(c.read_object::<GameModule, _>(this, |g| g.replay));
        let paused = call_full(c, REPLAY_IS_PAUSED, [replay, 0, 0, 0, 0, 0, 0, 0])?;
        if paused == 0 {
            let flags = pause_flags(c);
            if flags & PAUSE_FLAG_8 == 0 {
                let gp = gp_low(c);
                let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
                let engine_low = engine as u32;
                let vt = read32(c, engine_low.wrapping_add(ENGINE_VTABLE));
                let delta = c.lh(vt.wrapping_add(ENGINE_VIRTUAL_SLOT));
                let target = read32(c, vt.wrapping_add(ENGINE_VIRTUAL_SLOT + 4));
                let recv = sx(engine_low.wrapping_add(delta as u32));
                call_full(c, target, [recv, 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
    }

    let flags = pause_flags(c);
    let mut skip = flags & PAUSE_FLAG_1 != 0;
    if !skip {
        let replay = sx(c.read_object::<GameModule, _>(this, |g| g.replay));
        let paused = call_full(c, REPLAY_IS_PAUSED, [replay, 0, 0, 0, 0, 0, 0, 0])?;
        if paused != 0 {
            skip = true;
        }
    }

    if skip {
        call_full(
            c,
            PROCESS_LIST_UPDATE_PRIORITY,
            [process_list, 5, 0, 0, 0, 0, 0, 0],
        )?;
        let flags = pause_flags(c);
        if flags & PAUSE_FLAG_4 == 0 {
            call_full(
                c,
                PROCESS_LIST_UPDATE_PRIORITY,
                [process_list, 3, 0, 0, 0, 0, 0, 0],
            )?;
        }
    } else {
        let mut inner_skip = false;
        let mut check_playback = true;
        let input_sync = sx(c.read_object::<GameModule, _>(this, |g| g.input_sync));
        if input_sync != 0 {
            let applied = call_full(c, INPUT_SYNC_APPLY_INPUT, [input_sync, 0, 0, 0, 0, 0, 0, 0])?;
            if applied == 0 {
                inner_skip = true;
                check_playback = false;
            }
        }
        if check_playback {
            let playback = sx(c.read_object::<GameModule, _>(this, |g| g.playback_man));
            let active = call_full(c, PLAYBACK_ACTIVE, [playback, 0, 0, 0, 0, 0, 0, 0])?;
            if active != 0 {
                inner_skip = true;
            }
        }

        if inner_skip {
            call_full(
                c,
                PROCESS_LIST_UPDATE_PRIORITY,
                [process_list, 5, 0, 0, 0, 0, 0, 0],
            )?;
            let flags = pause_flags(c);
            if flags & PAUSE_FLAG_4 == 0 {
                call_full(
                    c,
                    PROCESS_LIST_UPDATE_PRIORITY,
                    [process_list, 3, 0, 0, 0, 0, 0, 0],
                )?;
            }
        } else {
            let flags = pause_flags(c);
            if flags & PAUSE_FLAG_2 == 0 {
                call_full(
                    c,
                    PROCESS_LIST_UPDATE_PRIORITY,
                    [process_list, 1, 0, 0, 0, 0, 0, 0],
                )?;
            }
            call_full(
                c,
                PROCESS_LIST_UPDATE_PRIORITY,
                [process_list, 5, 0, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                PROCESS_LIST_UPDATE_PRIORITY,
                [process_list, 6, 0, 0, 0, 0, 0, 0],
            )?;
            let flags = pause_flags(c);
            if flags & PAUSE_FLAG_2 == 0 {
                call_full(
                    c,
                    PROCESS_LIST_POST_UPDATE_PRIORITY,
                    [process_list, 1, 0, 0, 0, 0, 0, 0],
                )?;
            }

            let race_man = sx(c.read_object::<GameModule, _>(this, |g| g.ai));
            let race_man_low = race_man as u32;
            let vt = read32(c, race_man_low.wrapping_add(RACE_MAN_VTABLE));
            let delta = c.lh(vt.wrapping_add(RACE_MAN_UPDATE_SLOT));
            let target = read32(c, vt.wrapping_add(RACE_MAN_UPDATE_SLOT + 4));
            let recv = sx(race_man_low.wrapping_add(delta as u32));
            call_full(c, target, [recv, 0, 0, 0, 0, 0, 0, 0])?;

            let flags = pause_flags(c);
            let flags = if flags & PAUSE_FLAG_10 == 0 {
                call_full(
                    c,
                    PROCESS_LIST_UPDATE_PRIORITY,
                    [process_list, 2, 0, 0, 0, 0, 0, 0],
                )?;
                pause_flags(c)
            } else {
                flags
            };
            if flags & PAUSE_FLAG_4 == 0 {
                call_full(
                    c,
                    PROCESS_LIST_UPDATE_PRIORITY,
                    [process_list, 3, 0, 0, 0, 0, 0, 0],
                )?;
            }

            let script_man = sx(c.read_object::<GameModule, _>(this, |g| g.wscript_man));
            call_full(c, SCRIPT_MAN_UPDATE, [script_man, 0, 0, 0, 0, 0, 0, 0])?;
            let crowd2d = sx(c.read_object::<GameModule, _>(this, |g| g.crowd_man_2d));
            call_full(c, CROWD2D_UPDATE, [crowd2d, 0, 0, 0, 0, 0, 0, 0])?;
            let crowd3d = sx(c.read_object::<GameModule, _>(this, |g| g.crowd_man_3d));
            call_full(c, CROWD3D_UPDATE, [crowd3d, 0, 0, 0, 0, 0, 0, 0])?;
            let multi_particle = sx(c.read_object::<GameModule, _>(this, |g| g.multi_particle_man));
            call_full(
                c,
                MULTIPARTICLE_UPDATE,
                [multi_particle, 0, 0, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                PROCESS_LIST_MERGE_PENDING,
                [process_list, 1, 0, 0, 0, 0, 0, 0],
            )?;
        }
    }

    call_full(
        c,
        PROCESS_LIST_UPDATE_PRIORITY,
        [process_list, 4, 0, 0, 0, 0, 0, 0],
    )?;

    let replay = sx(c.read_object::<GameModule, _>(this, |g| g.replay));
    let mode = c.lw(replay as u32) as i64;
    let paused_at_three = mode != 0 && mode < 10 && (mode ^ 3) == 0;
    if !paused_at_three {
        let views = sx(c.read_object::<GameModule, _>(this, |g| g.view_man));
        call_full(c, VIEW_MAN_UPDATE_ALL, [views, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let ticks = sx(c.read_object::<GameModule, _>(this, |g| g.update_tick as u32)) as u32;
    c.object::<GameModule>(this).update_tick = ticks.wrapping_add(1) as i32;

    let views = sx(c.read_object::<GameModule, _>(this, |g| g.view_man));
    let count = c.lw((views as u32).wrapping_add(0x10));
    if count != 0 {
        let mut item_base = sx(c.read_object::<GameModule, _>(this, |g| g.view_man)) as u32;
        let mut i: u32 = 0;
        loop {
            let item_addr = item_base.wrapping_add(i.wrapping_shl(2));
            let world_sound = sx(c.read_object::<GameModule, _>(this, |g| g.world_sound));
            let index = sx(i);
            let next_i = i.wrapping_add(1);
            let item = c.lw(item_addr.wrapping_add(4));
            let view = sx((item as u32).wrapping_add(0x20));
            call_full(
                c,
                WORLD_SOUND_UPDATE,
                [world_sound, view, index, 0, 0, 0, 0, 0],
            )?;
            i = next_i;
            let views_now = sx(c.read_object::<GameModule, _>(this, |g| g.view_man));
            let count_now = c.lw((views_now as u32).wrapping_add(0x10));
            if sx(i) < count_now {
                item_base = sx(c.read_object::<GameModule, _>(this, |g| g.view_man)) as u32;
                if event_due(c) {
                    deliver_event_here(c, SIM_STEP_LOOP_HEAD);
                }
            } else {
                break;
            }
        }
    }
    Ok(())
}

// --- cGameLoadStateConquer_Init (0x00245730). -------------------------------------------------

/// `void cGameLoadStateConquer_Init(self)` (0x245730): create the `110ctrl_load` UI screen and
/// play frame 0, then show the PS2 default or pro controller widgets (two each) according to
/// player interface 0's controller mapping (`r == 0` / `r != 0`).
///
/// `this_full` is the whole incoming `a0` (forwarded whole as the screen-owner argument); memory
/// accesses use its low word.
pub fn c_game_load_state_conquer_init(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let engine = c.lw(this.wrapping_add(CONQUER_SELF_ENGINE));
    let hash = call_full(
        c,
        GET_HASH_VALUE_32,
        [sx(HASH_SCREEN_NAME), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let screen = call_full(
        c,
        ADD_SCREEN_BY_HASH_NAME,
        [engine, this_full, hash, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(CONQUER_SELF_SCREEN), screen);
    if screen != 0 {
        call_full(c, PLAY_FRAME, [screen, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let be = call_full(c, BE_GET_BE, [0; 8])?;
    let iface = call_full(c, BE_GET_INTERFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
    let mapping = call_full(c, CONTROLLER_MAPPING, [iface, 0, 0, 0, 0, 0, 0, 0])?;

    let hash = call_full(
        c,
        GET_HASH_VALUE_32,
        [sx(HASH_CTRL_DEFAULT), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let screen = c.lw(this.wrapping_add(CONQUER_SELF_SCREEN));
    let object = call_full(c, GET_OBJECT_BY_HASH_NAME, [screen, hash, 0, 0, 0, 0, 0, 0])?;
    let visible = (mapping < 1) as u64;
    conquer_set_visible(c, object, visible)?;

    let hash = call_full(
        c,
        GET_HASH_VALUE_32,
        [sx(HASH_CTRL_DEFAULT_2), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let screen = c.lw(this.wrapping_add(CONQUER_SELF_SCREEN));
    let object = call_full(c, GET_OBJECT_BY_HASH_NAME, [screen, hash, 0, 0, 0, 0, 0, 0])?;
    let visible = (mapping < 1) as u64;
    conquer_set_visible(c, object, visible)?;

    let hash = call_full(
        c,
        GET_HASH_VALUE_32,
        [sx(HASH_CTRL_PRO), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let screen = c.lw(this.wrapping_add(CONQUER_SELF_SCREEN));
    let object = call_full(c, GET_OBJECT_BY_HASH_NAME, [screen, hash, 0, 0, 0, 0, 0, 0])?;
    let visible = (0u64 < mapping) as u64;
    conquer_set_visible(c, object, visible)?;

    let hash = call_full(
        c,
        GET_HASH_VALUE_32,
        [sx(HASH_CTRL_PRO_2), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let screen = c.lw(this.wrapping_add(CONQUER_SELF_SCREEN));
    let object = call_full(c, GET_OBJECT_BY_HASH_NAME, [screen, hash, 0, 0, 0, 0, 0, 0])?;
    let visible = (0u64 < mapping) as u64;
    conquer_set_visible(c, object, visible)?;

    Ok(())
}

/// Call the widget's `setVisible` virtual slot (`vtable` at `obj + 0x8`, slot `+0x48`/`+0x4c`)
/// with `this = obj + delta` and the visibility flag when the object is nonzero.
fn conquer_set_visible(c: &mut Cpu, object: u64, visible: u64) -> R<()> {
    if object == 0 {
        return Ok(());
    }
    let object_low = object as u32;
    let vt = read32(c, object_low.wrapping_add(WIDGET_VTABLE));
    let delta = c.lh(vt.wrapping_add(WIDGET_SET_VISIBLE_SLOT));
    let target = read32(c, vt.wrapping_add(WIDGET_SET_VISIBLE_SLOT + 4));
    let recv = sx(object_low.wrapping_add(delta as u32));
    call_full(c, target, [recv, visible, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Empty state / mode-handler leaves (0x00243ab0..0x00244628, 0x00245690, 0x002458b0). -------

/// `void PreStartScreen_Load(void)` (0x243ab0): empty leaf.
pub fn pre_start_screen_load() {}

/// `void GameState_OverlayEnter(void)` (0x243cb0): empty leaf.
pub fn game_state_overlay_enter() {}

/// `void GameState_OverlayUpdate(void)` (0x243cb8): empty leaf.
pub fn game_state_overlay_update() {}

/// `void GameState_OverlayExit(void)` (0x243cc0): empty leaf.
pub fn game_state_overlay_exit() {}

/// `void GameState_Enter(void)` (0x243cc8): empty leaf.
pub fn game_state_enter() {}

/// `void GameState_Update(void)` (0x243cd0): empty leaf.
pub fn game_state_update() {}

/// `void GameState_Exit(void)` (0x243cd8): empty leaf.
pub fn game_state_exit() {}

/// `bool GameState_v08(void)` (0x243ce0): return true.
pub fn game_state_v08() -> u64 {
    1
}

/// `void GameState_v09(void)` (0x243ce8): empty leaf.
pub fn game_state_v09() {}

/// `bool GenericStreamPause_v03(void)` (0x2443f8): return true.
pub fn generic_stream_pause_v03() -> u64 {
    1
}

/// `void GMHandler_Reset(void)` (0x244528): empty leaf.
pub fn gm_handler_reset() {}

/// `bool GMHandler_v06(void)` (0x244530): return true.
pub fn gm_handler_v06() -> u64 {
    1
}

/// `void GMHandler_v07(void)` (0x244538): empty leaf.
pub fn gm_handler_v07() {}

/// `void GMHandler_OnRiderFinished(void)` (0x244540): empty leaf.
pub fn gm_handler_on_rider_finished() {}

/// `int GMHandler_v09(void)` (0x244548): return zero.
pub fn gm_handler_v09() -> u64 {
    0
}

/// `void GMHandler_SaveState(void)` (0x244550): empty leaf.
pub fn gm_handler_save_state() {}

/// `void GMHandler_LoadState(void)` (0x244558): empty leaf.
pub fn gm_handler_load_state() {}

/// `void GMHandler9_SaveState(void)` (0x244620): empty leaf.
pub fn gm_handler9_save_state() {}

/// `void GMHandler9_LoadState(void)` (0x244628): empty leaf.
pub fn gm_handler9_load_state() {}

/// `void cGameLoadStateOutLodge_OnWidgetCreated(void)` (0x245690): empty leaf.
pub fn c_game_load_state_out_lodge_on_widget_created() {}

/// `void cGameLoadStateConquer_OnWidgetCreated(void)` (0x2458b0): empty leaf.
pub fn c_game_load_state_conquer_on_widget_created() {}

// --- GMHandler_SetTitleW / A (0x002447f0 / 0x00244810). -----------------------------------------

/// `void GMHandler_SetTitleW(overlay, src)` (0x2447f0): copy the wide title source (`a1`, whole
/// 64-bit) to `overlay + 0x276`.
pub fn gm_handler_set_title_w(c: &mut Cpu, overlay_low: u32, src: u64) -> R<()> {
    let dest = sx(overlay_low.wrapping_add(OVERLAY_TITLE));
    call_full(c, OVERLAY_SET_TITLE_W, [dest, src, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void GMHandler_SetTitleA(overlay, src)` (0x244810): copy the narrow title source (`a1`, whole
/// 64-bit) to `overlay + 0x276`.
pub fn gm_handler_set_title_a(c: &mut Cpu, overlay_low: u32, src: u64) -> R<()> {
    let dest = sx(overlay_low.wrapping_add(OVERLAY_TITLE));
    call_full(c, OVERLAY_SET_TITLE_A, [dest, src, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_game_module_sim_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_sim_step(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_load_state_conquer_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_state_conquer_init(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_pre_start_screen_load(c: &mut Cpu) {
    pre_start_screen_load();
    ret(c);
}

fn a_game_state_overlay_enter(c: &mut Cpu) {
    game_state_overlay_enter();
    ret(c);
}

fn a_game_state_overlay_update(c: &mut Cpu) {
    game_state_overlay_update();
    ret(c);
}

fn a_game_state_overlay_exit(c: &mut Cpu) {
    game_state_overlay_exit();
    ret(c);
}

fn a_game_state_enter(c: &mut Cpu) {
    game_state_enter();
    ret(c);
}

fn a_game_state_update(c: &mut Cpu) {
    game_state_update();
    ret(c);
}

fn a_game_state_exit(c: &mut Cpu) {
    game_state_exit();
    ret(c);
}

fn a_game_state_v08(c: &mut Cpu) {
    let v = game_state_v08();
    c.g[V0][0] = v;
    ret(c);
}

fn a_game_state_v09(c: &mut Cpu) {
    game_state_v09();
    ret(c);
}

fn a_generic_stream_pause_v03(c: &mut Cpu) {
    let v = generic_stream_pause_v03();
    c.g[V0][0] = v;
    ret(c);
}

fn a_gm_handler_reset(c: &mut Cpu) {
    gm_handler_reset();
    ret(c);
}

fn a_gm_handler_v06(c: &mut Cpu) {
    let v = gm_handler_v06();
    c.g[V0][0] = v;
    ret(c);
}

fn a_gm_handler_v07(c: &mut Cpu) {
    gm_handler_v07();
    ret(c);
}

fn a_gm_handler_on_rider_finished(c: &mut Cpu) {
    gm_handler_on_rider_finished();
    ret(c);
}

fn a_gm_handler_v09(c: &mut Cpu) {
    let v = gm_handler_v09();
    c.g[V0][0] = v;
    ret(c);
}

fn a_gm_handler_save_state(c: &mut Cpu) {
    gm_handler_save_state();
    ret(c);
}

fn a_gm_handler_load_state(c: &mut Cpu) {
    gm_handler_load_state();
    ret(c);
}

fn a_gm_handler9_save_state(c: &mut Cpu) {
    gm_handler9_save_state();
    ret(c);
}

fn a_gm_handler9_load_state(c: &mut Cpu) {
    gm_handler9_load_state();
    ret(c);
}

fn a_gm_handler_set_title_w(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler_set_title_w(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler_set_title_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler_set_title_a(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_game_load_state_out_lodge_on_widget_created(c: &mut Cpu) {
    c_game_load_state_out_lodge_on_widget_created();
    ret(c);
}

fn a_c_game_load_state_conquer_on_widget_created(c: &mut Cpu) {
    c_game_load_state_conquer_on_widget_created();
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0024_4e60, a_game_module_sim_step, "GameModule_SimStep"),
    (
        0x0024_5730,
        a_c_game_load_state_conquer_init,
        "cGameLoadStateConquer_Init",
    ),
    (0x0024_3ab0, a_pre_start_screen_load, "PreStartScreen_Load"),
    (
        0x0024_3cb0,
        a_game_state_overlay_enter,
        "GameState_OverlayEnter",
    ),
    (
        0x0024_3cb8,
        a_game_state_overlay_update,
        "GameState_OverlayUpdate",
    ),
    (
        0x0024_3cc0,
        a_game_state_overlay_exit,
        "GameState_OverlayExit",
    ),
    (0x0024_3cc8, a_game_state_enter, "GameState_Enter"),
    (0x0024_3cd0, a_game_state_update, "GameState_Update"),
    (0x0024_3cd8, a_game_state_exit, "GameState_Exit"),
    (0x0024_3ce0, a_game_state_v08, "GameState_v08"),
    (0x0024_3ce8, a_game_state_v09, "GameState_v09"),
    (
        0x0024_43f8,
        a_generic_stream_pause_v03,
        "GenericStreamPause_v03",
    ),
    (0x0024_4528, a_gm_handler_reset, "GMHandler_Reset"),
    (0x0024_4530, a_gm_handler_v06, "GMHandler_v06"),
    (0x0024_4538, a_gm_handler_v07, "GMHandler_v07"),
    (
        0x0024_4540,
        a_gm_handler_on_rider_finished,
        "GMHandler_OnRiderFinished",
    ),
    (0x0024_4548, a_gm_handler_v09, "GMHandler_v09"),
    (0x0024_4550, a_gm_handler_save_state, "GMHandler_SaveState"),
    (0x0024_4558, a_gm_handler_load_state, "GMHandler_LoadState"),
    (
        0x0024_4620,
        a_gm_handler9_save_state,
        "GMHandler9_SaveState",
    ),
    (
        0x0024_4628,
        a_gm_handler9_load_state,
        "GMHandler9_LoadState",
    ),
    (0x0024_47f0, a_gm_handler_set_title_w, "GMHandler_SetTitleW"),
    (0x0024_4810, a_gm_handler_set_title_a, "GMHandler_SetTitleA"),
    (
        0x0024_5690,
        a_c_game_load_state_out_lodge_on_widget_created,
        "cGameLoadStateOutLodge_OnWidgetCreated",
    ),
    (
        0x0024_58b0,
        a_c_game_load_state_conquer_on_widget_created,
        "cGameLoadStateConquer_OnWidgetCreated",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`, row `ssxappdtor_3`).
    const GATE: u32 = DATA + 0x3650;
    const MAGIC: u32 = 0x5e24_0036;

    /// This module's private fixture range: DATA + 0x144_0000 .. DATA + 0x148_0000.
    const F: u32 = DATA + 0x144_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x1000;
    const CFG_SEQ: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 0x04;
    const CFG_PATTERNS: u32 = CFG + 0x10;
    const CFG_COUNTERS: u32 = CFG + 0x80;
    const JOURNAL: u32 = F + 0x2000;
    const THIS: u32 = F + 0x4000;
    const SYNC: u32 = F + 0x5000;
    const M_PTR: u32 = F + 0x5100;
    const SCRIPT: u32 = F + 0x5200;
    const SCRIPT_VT: u32 = F + 0x5300;
    const GLOBAL_OBJ: u32 = F + 0x5400;
    const GLOBAL_VT: u32 = F + 0x5500;
    const VIEWS: u32 = F + 0x5600;
    const ITEM_BASE: u32 = F + 0x5800;
    const CONQUER_THIS: u32 = F + 0x6000;
    const BE_PTR: u32 = F + 0x6100;
    const IFACE_PTR: u32 = F + 0x6200;
    const SCREEN_PTR: u32 = F + 0x6300;
    const WIDGET_BASE: u32 = F + 0x6400;
    const WIDGET_VT_BASE: u32 = F + 0x6500;
    const WIDGET_STRIDE: u32 = 0x40;
    const WIDGET_VT_STRIDE: u32 = 0x80;
    const TITLE_THIS: u32 = F + 0x7000;

    const UNWOUND: u32 = 0xdead_0000;

    const SLOT_IS_READY: u32 = 0;
    const SLOT_REPLAY_PAUSED: u32 = 1;
    const SLOT_APPLY_INPUT: u32 = 2;
    const SLOT_PLAYBACK_ACTIVE: u32 = 3;
    const SLOT_ADD_SCREEN: u32 = 4;
    const SLOT_GET_OBJECT: u32 = 5;
    const SLOT_MAPPING: u32 = 6;

    const ENTRY_SIM_STEP: u32 = 0x0024_4e60;
    const ENTRY_CONQUER_INIT: u32 = 0x0024_5730;
    const ENTRY_TITLE_W: u32 = 0x0024_47f0;
    const ENTRY_TITLE_A: u32 = 0x0024_4810;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn pattern(seed: u32, salt: u32) -> u32 {
        fakes::mix(((seed as u64) << 32) ^ (salt as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)) as u32
    }

    fn raw(seed: u32, salt: u32) -> u32 {
        match (seed / 3 + salt) % 5 {
            0 => 0,
            1 => u32::MAX,
            2 => 0x8000_0000 | salt,
            3 => 0x5555_5555 ^ salt,
            _ => fakes::mix(((seed as u64) << 32) ^ (salt as u64)) as u32,
        }
    }

    fn reset_cfg(c: &mut Cpu, seed: u32, unwind: u32) {
        for i in 0..0x100u32 / 4 {
            put32(c, CFG + 4 * i, pattern(seed, i + 1));
        }
        put32(c, CFG_SEQ, 0);
        put32(c, CFG_UNWIND, unwind);
        for i in 0..32u32 {
            put32(c, CFG_COUNTERS + 4 * i, 0);
        }
        for i in 0..0x1000u32 / 4 {
            put32(c, JOURNAL + 4 * i, 0);
        }
    }

    fn begin_fake(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG_SEQ);
        put32(c, CFG_SEQ, n.wrapping_add(1));
        n
    }

    fn end_fake(c: &mut Cpu, n: u32, value: u64) {
        c.g[V0][0] = value;
        let unwind = c.bus.read32(CFG_UNWIND);
        c.pc = if n == unwind {
            UNWOUND
        } else {
            c.g[RA][0] as u32
        };
    }

    fn record(c: &mut Cpu, n: u32, idx: u32, value: u64) {
        put64(c, JOURNAL + (n & 63) * 64 + idx * 8, value);
    }

    fn next_bits(c: &mut Cpu, slot: u32, bits: u32) -> u32 {
        let pat = c.bus.read32(CFG_PATTERNS + slot * 4);
        let ctr = CFG_COUNTERS + slot * 4;
        let n = c.bus.read32(ctr);
        put32(c, ctr, n.wrapping_add(1));
        let shift = (n * bits) & 31;
        (pat >> shift) & ((1u32 << bits) - 1)
    }

    fn choice_value(choice: u32) -> u64 {
        match choice {
            0 => 0,
            1 => 1,
            2 => 1u64 << 32,
            _ => u64::MAX,
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_input_sync_is_ready s06 OVERRIDE_00237950 f_00237950__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            let value = choice_value(next_bits(c, SLOT_IS_READY, 2));
            end_fake(c, n, value);
        };
        fake_process_state_change s06 OVERRIDE_00230F40 f_00230f40__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            end_fake(c, n, 0);
        };
        fake_process_list_merge_pending s11 OVERRIDE_00354C98 f_00354c98__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            end_fake(c, n, 0);
        };
        fake_26f4a8 s07 OVERRIDE_0026F4A8 f_0026f4a8__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            end_fake(c, n, 0);
        };
        fake_270280 s07 OVERRIDE_00270280 f_00270280__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            let value = choice_value(next_bits(c, SLOT_REPLAY_PAUSED, 2));
            end_fake(c, n, value);
        };
        fake_input_sync_apply_input s06 OVERRIDE_002379C8 f_002379c8__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            let value = choice_value(next_bits(c, SLOT_APPLY_INPUT, 2));
            end_fake(c, n, value);
        };
        fake_26ce50 s07 OVERRIDE_0026CE50 f_0026ce50__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            let value = choice_value(next_bits(c, SLOT_PLAYBACK_ACTIVE, 2));
            end_fake(c, n, value);
        };
        fake_354f98 s11 OVERRIDE_00354F98 f_00354f98__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            end_fake(c, n, 0);
        };
        fake_355028 s11 OVERRIDE_00355028 f_00355028__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            end_fake(c, n, 0);
        };
        fake_309270 s10 OVERRIDE_00309270 f_00309270__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            end_fake(c, n, 0);
        };
        fake_2294c8 s05 OVERRIDE_002294C8 f_002294c8__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            end_fake(c, n, 0);
        };
        fake_3440c8 s11 OVERRIDE_003440C8 f_003440c8__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            end_fake(c, n, 0);
        };
        fake_357bf8 s11 OVERRIDE_00357BF8 f_00357bf8__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            end_fake(c, n, 0);
        };
        fake_22e840 s05 OVERRIDE_0022E840 f_0022e840__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            end_fake(c, n, 0);
        };
        fake_2b7848 s08 OVERRIDE_002B7848 f_002b7848__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            record(c, n, 2, a2);
            end_fake(c, n, 0);
        };
        fake_2c2508 s08 OVERRIDE_002C2508 f_002c2508__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            end_fake(c, n, 0);
        };
        fake_2c2540 s08 OVERRIDE_002C2540 f_002c2540__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            end_fake(c, n, 0);
        };
        fake_get_hash_32 s10 OVERRIDE_00317670 f_00317670__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            record(c, n, 0, a0);
            let value = 0xfeed_face_0000_0000u64 | (a0 as u32 as u64);
            end_fake(c, n, value);
        };
        fake_add_screen s13 OVERRIDE_00397CC0 f_00397cc0__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            record(c, n, 2, a2);
            record(c, n, 3, a3);
            let value = match next_bits(c, SLOT_ADD_SCREEN, 2) {
                0 => 0,
                1 => SCREEN_PTR as u64,
                2 => 0xdead_beef_0000_0000u64 | SCREEN_PTR as u64,
                _ => 0xbad0_0000_0000_0000u64,
            };
            end_fake(c, n, value);
        };
        fake_play_frame s13 OVERRIDE_0039C870 f_0039c870__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            record(c, n, 2, a2);
            end_fake(c, n, 0);
        };
        fake_be_get s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let n = begin_fake(c);
            end_fake(c, n, 0xbeef_0000_0000_0000u64 | BE_PTR as u64);
        };
        fake_be_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            end_fake(c, n, 0xface_0000_0000_0000u64 | IFACE_PTR as u64);
        };
        fake_147618 s01 OVERRIDE_00147618 f_00147618__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            let value = choice_value(next_bits(c, SLOT_MAPPING, 2));
            end_fake(c, n, value);
        };
        fake_get_object s13 OVERRIDE_0039D860 f_0039d860__generated |c| {
            let n = begin_fake(c);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            record(c, n, 0, a0);
            record(c, n, 1, a1);
            let hash = a1 as u32;
            let idx = if hash == HASH_CTRL_DEFAULT {
                0
            } else if hash == HASH_CTRL_DEFAULT_2 {
                1
            } else if hash == HASH_CTRL_PRO {
                2
            } else {
                3
            };
            let object = WIDGET_BASE + idx * WIDGET_STRIDE;
            let value = match next_bits(c, SLOT_GET_OBJECT, 2) {
                0 => 0,
                1 => object as u64,
                2 => 0xdead_beef_0000_0000u64 | object as u64,
                _ => 0xffff_ffff_0000_0000u64 | object as u64,
            };
            end_fake(c, n, value);
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    fn leaf_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        put64(c, RESULT, 0);
    }

    fn title_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let unwind = if seed % 5 == 4 {
            (seed / 5) % 2
        } else {
            u32::MAX
        };
        reset_cfg(c, seed, unwind);
        put64(c, RESULT, 0);
        let this = TITLE_THIS + 0x100 * (seed % 4);
        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | (F + 0x7100) as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    fn sim_step_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_SIM_STEP);
        let unwind = if seed % 7 == 6 {
            (seed / 7) % 36
        } else {
            u32::MAX
        };
        reset_cfg(c, seed, unwind);
        put64(c, RESULT, 0);

        let q = seed / 32;
        fill(c, &mut r, THIS, 0x218 / 4);
        let sync = if q % 3 == 0 {
            0
        } else if q % 2 == 0 {
            SYNC
        } else {
            0x8000_0001
        };
        put32(c, THIS + GM_INPUT_SYNC, sync);
        let states = [3u32, 0, 1, 2, 3, 4, 5, 3];
        put32(c, THIS + GM_CUR_STATE_ID, states[(q % 8) as usize]);
        put32(c, THIS + GM_REPLAY, M_PTR);
        put32(c, THIS + GM_PLAYBACK, raw(seed, 1));
        put32(c, THIS + GM_SCRIPT_MAN, raw(seed, 2));
        put32(c, THIS + GM_CROWD2D, raw(seed, 3));
        put32(c, THIS + GM_CROWD3D, raw(seed, 4));
        put32(c, THIS + GM_MULTIPARTICLE, raw(seed, 5));
        put32(c, THIS + GM_WORLD_SOUND, raw(seed, 6));
        put32(c, THIS + GM_RACE_MAN, SCRIPT);
        put32(c, THIS + GM_VIEWS, VIEWS);
        let ticks = [0u32, 1, 0x7fff_ffff, 0xffff_ffff][((seed / 2) % 4) as usize];
        put32(c, THIS + GM_FRAME_TICKS, ticks);

        let modes = [0u32, 3, 5, 9, 10, 0xffff_ffff, 0x8000_0000, 3];
        put32(c, M_PTR, modes[(q % 8) as usize]);

        put32(c, SCRIPT + 0xcc, SCRIPT_VT);
        let delta = [0i16, 8, -8, 0x10][(seed % 4) as usize];
        put16(c, SCRIPT_VT + 0x18, delta as u16);
        put32(c, SCRIPT_VT + 0x1c, fakes::FAKE);

        put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), GLOBAL_OBJ);
        put32(c, GLOBAL_OBJ + ENGINE_VTABLE, GLOBAL_VT);
        let gdelta = [0i16, 4, -4, 12][((seed / 4) % 4) as usize];
        put16(c, GLOBAL_VT + ENGINE_VIRTUAL_SLOT, gdelta as u16);
        put32(c, GLOBAL_VT + ENGINE_VIRTUAL_SLOT + 4, fakes::FAKE);

        fill(c, &mut r, VIEWS, 0x20 / 4);
        let count = [0u32, 1, 2, 3][(q % 4) as usize];
        put32(c, VIEWS + 0x10, count);
        for k in 0..3u32 {
            put32(c, VIEWS + 4 + 4 * k, ITEM_BASE + 0x20 * k);
        }

        let flags = (r.next_u32() & !0x1f) | (seed & 0x1f);
        put32(c, GAME_GP.wrapping_sub(GP_PAUSE_FLAGS), flags);

        let high = high_bits(&mut r, seed);
        c.g[A0][0] = high | THIS as u64;
    }

    fn conquer_init_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_CONQUER_INIT);
        let unwind = if seed % 7 == 6 {
            (seed / 7) % 16
        } else {
            u32::MAX
        };
        reset_cfg(c, seed, unwind);
        put64(c, RESULT, 0);
        fill(c, &mut r, CONQUER_THIS, 0x50 / 4);
        let engines = [BE_PTR as u32, 0x8000_0000, 0xffff_ffff, IFACE_PTR as u32];
        put32(
            c,
            CONQUER_THIS + CONQUER_SELF_ENGINE,
            engines[(seed % 4) as usize],
        );
        for idx in 0..4u32 {
            let object = WIDGET_BASE + idx * WIDGET_STRIDE;
            let vt = WIDGET_VT_BASE + idx * WIDGET_VT_STRIDE;
            put32(c, object + WIDGET_VTABLE, vt);
            let delta = [0i16, 8, -8, 0x10][((seed + idx) % 4) as usize];
            put16(c, vt + WIDGET_SET_VISIBLE_SLOT, delta as u16);
            put32(c, vt + WIDGET_SET_VISIBLE_SLOT + 4, fakes::FAKE);
        }
        let high = high_bits(&mut r, seed);
        c.g[A0][0] = high | CONQUER_THIS as u64;
    }

    macro_rules! pair_result {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- GameModule_SimStep. -------------------------------------------------------------------
    // Branches: inputSync null / non-null with IsReady zero and nonzero and 4 choice values; state
    // id 3 (MergePending) vs others; pause flag bits 1,2,4,8,0x10 each zero and set; Replay_IsPaused
    // zero/nonzero at both call sites (including high-only 64-bit nonzero); script-engine virtual
    // call; ApplyInput called/not with zero/nonzero; playback active zero/nonzero; skip and
    // inner-skip paths with UpdatePriority(1,2,3,4,5,6) and PostUpdatePriority(1); race-man virtual
    // call; mode 0, 3 (skip updateAll), 5, 9, 10, -1, INT_MIN; view count 0 and 1..3 with the list
    // walk and item arguments; counter wraparound; fake unwinds at varied call indices. Not
    // reached: the loop back-edge event delivery (60 Hz fixtures never make an event due) and a
    // negative view count (old loop is an unsigned 64-bit count, effectively huge).

    pair_void!(
        old_sim_step,
        new_sim_step,
        ssx3_ee::s06::f_00244e60__generated,
        a_game_module_sim_step
    );

    #[test]
    fn game_module_sim_step_boundary() {
        fakes::boundary(old_sim_step, new_sim_step, 320, &|c, seed| {
            sim_step_fixture(c, seed);
        });
    }

    // --- cGameLoadStateConquer_Init. -----------------------------------------------------------
    // Branches: addScreen returns zero / screen / high+screen / high-only (full 64-bit null test,
    // playFrame called or not, stored low screen word); controller mapping 0/1/high-only/max
    // (r==0 vs r!=0 comparisons); each of the four hash lookups returns zero, object, or high+
    // object (null test and virtual setVisible call with signed vtable deltas). Fake unwinds at
    // varied call indices. Not reached: unwind paths for none beyond the listed call indices.

    pair_void!(
        old_conquer_init,
        new_conquer_init,
        ssx3_ee::s06::f_00245730__generated,
        a_c_game_load_state_conquer_init
    );

    #[test]
    fn c_game_load_state_conquer_init_boundary() {
        fakes::boundary(old_conquer_init, new_conquer_init, 96, &|c, seed| {
            conquer_init_fixture(c, seed);
        });
    }

    // --- Leaves. -------------------------------------------------------------------------------
    // Each leaf takes no branches and makes no calls; the pair writes `v0` into RESULT so the
    // preserved incoming `v0` (or the constant 1/0) is compared, and boundary_mapped avoids the
    // fake-call coverage floor. Incoming a0-a3 are whole 64-bit scrambled values.

    macro_rules! leaf_test {
        ($test:ident, $old:ident, $new:ident, $oldf:expr, $adm:ident, $entry:expr) => {
            pair_result!($old, $new, $oldf, $adm);

            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $old,
                    $new,
                    16,
                    &|c, seed| leaf_fixture(c, seed, $entry),
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    leaf_test!(
        pre_start_screen_load_00243ab0_boundary,
        old_pre_start_screen_load,
        new_pre_start_screen_load,
        ssx3_ee::s06::f_00243ab0__generated,
        a_pre_start_screen_load,
        0x0024_3ab0
    );
    leaf_test!(
        game_state_overlay_enter_00243cb0_boundary,
        old_game_state_overlay_enter,
        new_game_state_overlay_enter,
        ssx3_ee::s06::f_00243cb0__generated,
        a_game_state_overlay_enter,
        0x0024_3cb0
    );
    leaf_test!(
        game_state_overlay_update_00243cb8_boundary,
        old_game_state_overlay_update,
        new_game_state_overlay_update,
        ssx3_ee::s06::f_00243cb8__generated,
        a_game_state_overlay_update,
        0x0024_3cb8
    );
    leaf_test!(
        game_state_overlay_exit_00243cc0_boundary,
        old_game_state_overlay_exit,
        new_game_state_overlay_exit,
        ssx3_ee::s06::f_00243cc0__generated,
        a_game_state_overlay_exit,
        0x0024_3cc0
    );
    leaf_test!(
        game_state_enter_00243cc8_boundary,
        old_game_state_enter,
        new_game_state_enter,
        ssx3_ee::s06::f_00243cc8__generated,
        a_game_state_enter,
        0x0024_3cc8
    );
    leaf_test!(
        game_state_update_00243cd0_boundary,
        old_game_state_update,
        new_game_state_update,
        ssx3_ee::s06::f_00243cd0__generated,
        a_game_state_update,
        0x0024_3cd0
    );
    leaf_test!(
        game_state_exit_00243cd8_boundary,
        old_game_state_exit,
        new_game_state_exit,
        ssx3_ee::s06::f_00243cd8__generated,
        a_game_state_exit,
        0x0024_3cd8
    );
    leaf_test!(
        game_state_v08_00243ce0_boundary,
        old_game_state_v08,
        new_game_state_v08,
        ssx3_ee::s06::f_00243ce0__generated,
        a_game_state_v08,
        0x0024_3ce0
    );
    leaf_test!(
        game_state_v09_00243ce8_boundary,
        old_game_state_v09,
        new_game_state_v09,
        ssx3_ee::s06::f_00243ce8__generated,
        a_game_state_v09,
        0x0024_3ce8
    );
    leaf_test!(
        generic_stream_pause_v03_002443f8_boundary,
        old_generic_stream_pause_v03,
        new_generic_stream_pause_v03,
        ssx3_ee::s06::f_002443f8__generated,
        a_generic_stream_pause_v03,
        0x0024_43f8
    );
    leaf_test!(
        gm_handler_reset_00244528_boundary,
        old_gm_handler_reset,
        new_gm_handler_reset,
        ssx3_ee::s06::f_00244528__generated,
        a_gm_handler_reset,
        0x0024_4528
    );
    leaf_test!(
        gm_handler_v06_00244530_boundary,
        old_gm_handler_v06,
        new_gm_handler_v06,
        ssx3_ee::s06::f_00244530__generated,
        a_gm_handler_v06,
        0x0024_4530
    );
    leaf_test!(
        gm_handler_v07_00244538_boundary,
        old_gm_handler_v07,
        new_gm_handler_v07,
        ssx3_ee::s06::f_00244538__generated,
        a_gm_handler_v07,
        0x0024_4538
    );
    leaf_test!(
        gm_handler_on_rider_finished_00244540_boundary,
        old_gm_handler_on_rider_finished,
        new_gm_handler_on_rider_finished,
        ssx3_ee::s06::f_00244540__generated,
        a_gm_handler_on_rider_finished,
        0x0024_4540
    );
    leaf_test!(
        gm_handler_v09_00244548_boundary,
        old_gm_handler_v09,
        new_gm_handler_v09,
        ssx3_ee::s06::f_00244548__generated,
        a_gm_handler_v09,
        0x0024_4548
    );
    leaf_test!(
        gm_handler_save_state_00244550_boundary,
        old_gm_handler_save_state,
        new_gm_handler_save_state,
        ssx3_ee::s06::f_00244550__generated,
        a_gm_handler_save_state,
        0x0024_4550
    );
    leaf_test!(
        gm_handler_load_state_00244558_boundary,
        old_gm_handler_load_state,
        new_gm_handler_load_state,
        ssx3_ee::s06::f_00244558__generated,
        a_gm_handler_load_state,
        0x0024_4558
    );
    leaf_test!(
        gm_handler9_save_state_00244620_boundary,
        old_gm_handler9_save_state,
        new_gm_handler9_save_state,
        ssx3_ee::s06::f_00244620__generated,
        a_gm_handler9_save_state,
        0x0024_4620
    );
    leaf_test!(
        gm_handler9_load_state_00244628_boundary,
        old_gm_handler9_load_state,
        new_gm_handler9_load_state,
        ssx3_ee::s06::f_00244628__generated,
        a_gm_handler9_load_state,
        0x0024_4628
    );

    // --- GMHandler_SetTitleW / A. --------------------------------------------------------------
    // Branches: none (one unconditional copy call). Fixture varies the overlay pointer's upper
    // half, the title source's whole 64-bit value, stale a2/a3, and fake unwinds at call index
    // 0/1; v0 is compared.

    pair_result!(
        old_set_title_w,
        new_set_title_w,
        ssx3_ee::s06::f_002447f0__generated,
        a_gm_handler_set_title_w
    );

    #[test]
    fn gm_handler_set_title_w_boundary() {
        fakes::boundary(old_set_title_w, new_set_title_w, 32, &|c, seed| {
            title_fixture(c, seed, ENTRY_TITLE_W);
        });
    }

    pair_result!(
        old_set_title_a,
        new_set_title_a,
        ssx3_ee::s06::f_00244810__generated,
        a_gm_handler_set_title_a
    );

    #[test]
    fn gm_handler_set_title_a_boundary() {
        fakes::boundary(old_set_title_a, new_set_title_a, 32, &|c, seed| {
            title_fixture(c, seed, ENTRY_TITLE_A);
        });
    }

    // --- Widget-created leaves. ----------------------------------------------------------------
    leaf_test!(
        c_game_load_state_out_lodge_on_widget_created_00245690_boundary,
        old_out_lodge_on_widget_created,
        new_out_lodge_on_widget_created,
        ssx3_ee::s06::f_00245690__generated,
        a_c_game_load_state_out_lodge_on_widget_created,
        0x0024_5690
    );
    leaf_test!(
        c_game_load_state_conquer_on_widget_created_002458b0_boundary,
        old_conquer_on_widget_created,
        new_conquer_on_widget_created,
        ssx3_ee::s06::f_002458b0__generated,
        a_c_game_load_state_conquer_on_widget_created,
        0x0024_58b0
    );
}
