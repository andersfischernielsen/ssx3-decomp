//! Lodge/challenge overlay lifecycle and widget handlers.
//!
//! The live UI objects retain their original layout. Candidate adapters are not
//! installed until their boundaries and remaining dynamic ABI edges are qualified.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

const VTABLE: u32 = 8;
const NAME: u32 = 0x0c;
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;
const TRANSITION: u32 = 0x48;
const PAUSE_MENU: u32 = 0x4c;
const CUT_SCENE: u32 = 0x50;
const REMOVE_PDA: u32 = 0x54;
const CHAT: u32 = 0x58;
const OVERLAY_ID: u32 = 0x98;
const CHALLENGE: u32 = 0x9c;
const BUSY: u32 = 0xa0;
const WIDGET_DATA: u32 = 0x18;
const WIDGET_NAME: u32 = 0x38;
const ENGINE_STACK: u32 = 0x18;
const APP_GAME: u32 = 0x84;
const GAME_CUT_SCENE: u32 = 0x64;
const GAME_OVERLAY: u32 = 0x200;
const OVERLAY_DONE: u32 = 8;
const SCRIPT_QUEUE: u32 = 0x1c4;
const SCRIPT_CHALLENGE: u32 = 0x2a0;
const APP: i32 = -0x848;
const SCRIPTS: i32 = 0xce8;
const SCREEN_DEPTH: i32 = -0x69c;
const SCREEN_ID: i32 = -0x6a0;
const TOP_TIMES: i32 = -0x9f4;
const ONLINE: i32 = -0x9f0;
const START_STATE: i32 = -0x172c;
const SCREEN_HISTORY: u32 = 0x0053_66e8;
const SCREEN_IDS: u32 = 0x0044_28f0;
const DEFAULT_CHAT: u32 = 0x004a_2088;
const OVERLAY_TABLE: u32 = 0x0047_4e08;
const ENTER_LODGE_TABLE: u32 = 0x0047_3760;
const BC_START_TABLE: u32 = 0x0047_3688;
const BC_FAIL_TABLE: u32 = 0x0047_35b0;
const TOP_TIMES_TABLE: u32 = 0x0047_34d0;
const HUD_EVENT_SLOT: u32 = 0xc0;
const NEXT_SLOT: u32 = 0xd0;

const HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const FIND_OBJECT: u32 = 0x0039_d860;
const FIND_FRAME: u32 = 0x0039_c778;
const ACTIVATE: u32 = 0x0039_e4c0;
const UI_CTOR: u32 = 0x0039_e2a0;
const UI_DTOR: u32 = 0x0039_e390;
const UI_SHUTDOWN: u32 = 0x0039_e4a0;
const OVERLAY_INIT: u32 = 0x0020_a380;
const OVERLAY_SHUTDOWN: u32 = 0x0020_a430;
const OPEN_PDA: u32 = 0x0020_d110;
const CLOSE_PDA: u32 = 0x0020_d190;
const POP_EVENT: u32 = 0x0030_c820;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const MISSION_TEXT: u32 = 0x0015_3c88;
const MISSION_REWARD: u32 = 0x0015_3d28;
const SET_WIDE: u32 = 0x003a_0e90;
const SET_WRAPPED_WIDE: u32 = 0x003a_0d00;
const SET_TEXT_ID: u32 = 0x003a_1000;
const SHOW_POPUP: u32 = 0x0020_ab50;
const FIND_STATE: u32 = 0x0039_f9d8;
const END_CUT_SCENE: u32 = 0x002e_a860;
const CLOSE_STATES: u32 = 0x0039_f190;
const IS_MISSION_ACTIVE: u32 = 0x0030_b8c0;
const START_MISSION: u32 = 0x0030_b540;
const RESTART_MISSION: u32 = 0x0030_b6f8;
const CANCEL_MISSION: u32 = 0x0030_b658;
const GET_AUDIO: u32 = 0x0028_b180;
const RESUME_AUDIO: u32 = 0x0029_d6d0;
const QUIT_TO_LOAD_SCREEN: u32 = 0x0023_0488;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn global(globals: u32, offset: i32) -> u32 {
    globals.wrapping_add_signed(offset)
}

// Several legacy continuations forward untouched lanes, notably GetInterface.
// Write only genuine preparations; neither zero missing arguments nor snapshot GPRs.
fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> R<u64> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn find_overlay_hud(c: &mut Cpu, stack: u64, name: u64) -> R<u64> {
    let hud = call(c, FIND_STATE, &[stack, name])?;
    // ClosePDA can forward a3 into a destructor when there is no HUD callback.
    c.g[A0 + 3][0] = hud;
    c.g[A0 + 1][0] = 4;
    Ok(hud)
}

fn call_destructor(c: &mut Cpu, this: u64, flags: u64, context: u64) -> Flow {
    c.g[A0 + 3][0] = context;
    call(c, UI_DTOR, &[this, flags])?;
    Ok(())
}

fn named_screen(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let engine = c.lw(field(this, ENGINE));
    let hash = call(c, HASH, &[name as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    Ok(screen)
}

fn find_widget(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let hash = call(c, HASH, &[name as u64])?;
    let screen = c.lw(field(this, SCREEN));
    call(c, FIND_OBJECT, &[screen, hash])
}

pub fn enter_lodge_init(c: &mut Cpu, this: u64) -> Flow {
    named_screen(c, this, 0x0046_f4d0)?;
    call(c, OPEN_PDA, &[])?;
    call(c, OVERLAY_INIT, &[this])?;
    Ok(())
}

pub fn enter_lodge_activate(c: &mut Cpu, this: u64, previous: u64) -> Flow {
    for (name, value) in [(0x004a_23e0, 0), (0x004a_23e8, 1)] {
        let widget = find_widget(c, this, name)?;
        if widget != 0 {
            c.sw(field(widget, WIDGET_DATA), value);
        }
    }
    call(c, ACTIVATE, &[this, previous])?;
    Ok(())
}

pub fn enter_lodge_notify(notification: u64) -> u32 {
    if notification == 8 || notification == 9 {
        0x100
    } else {
        0x101
    }
}

pub fn bc_start_init(c: &mut Cpu, this: u64) -> Flow {
    named_screen(c, this, 0x0046_f4e0)?;
    call(c, OVERLAY_INIT, &[this])?;
    Ok(())
}

// After GetInterface returns at 0x1f7448, Hash/FindObject do not read a3.
// Present widgets reach MissionText/Reward: FindMission is also no-read, then
// those getters overwrite a2/a3 before their locale callback (0x153ca4/ca8;
// Reward has the corresponding sequence). With both widgets missing, a3 can
// return live. This concrete continuation is no-read, not an all-return kill.
pub fn bc_start_transition_in(c: &mut Cpu, this: u64, entering: u64) -> R<u32> {
    if entering != 0 {
        let backend = call(c, GET_BE, &[])?;
        let missions = call(c, GET_INTERFACE, &[backend, 10])?;
        let widget = find_widget(c, this, 0x0046_f4f0)?;
        if widget != 0 {
            let challenge = c.lw(field(this, CHALLENGE));
            let text = call(c, MISSION_TEXT, &[missions, challenge])?;
            call(c, SET_WIDE, &[widget, text])?;
        }
        let widget = find_widget(c, this, 0x004a_23f0)?;
        if widget != 0 {
            let challenge = c.lw(field(this, CHALLENGE));
            let reward = call(c, MISSION_REWARD, &[missions, challenge])?;
            call(c, SET_WRAPPED_WIDE, &[widget, reward])?;
        }
    }
    Ok(0)
}

fn challenge_widget_created(c: &mut Cpu, widget: u64, names: &[u32]) -> Flow {
    for (value, &name) in names.iter().enumerate() {
        // Each candidate captures the field before hashing; callbacks can change
        // the name for the following candidate, but not this comparison.
        let id = c.lw(field(widget, WIDGET_NAME));
        if id == call(c, HASH, &[name as u64])? {
            c.sw(field(widget, WIDGET_DATA), value as u64);
            break;
        }
    }
    Ok(())
}

pub fn bc_start_widget_created(c: &mut Cpu, widget: u64) -> Flow {
    challenge_widget_created(c, widget, &[0x004a_23e0, 0x004a_23e8])
}

pub fn bc_start_pop_event_arg(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let scripts = c.lw(global(globals, SCRIPTS));
    let event = call(c, POP_EVENT, &[sx(field(scripts, SCRIPT_QUEUE))])?;
    let value = if event == 0 {
        let scripts = c.lw(global(globals, SCRIPTS));
        c.lw(field(scripts, SCRIPT_CHALLENGE))
    } else {
        c.lw(event as u32)
    };
    c.sw(field(this, CHALLENGE), value);
    Ok(())
}

pub fn bc_start_notify(notification: u64) -> u32 {
    if notification == 6 {
        0x101
    } else {
        0
    }
}

pub fn bc_fail_init(c: &mut Cpu, this: u64) -> Flow {
    let hash = call(c, HASH, &[0x0046_f500])?;
    c.sw(field(this, NAME), hash);
    named_screen(c, this, 0x0046_f500)?;
    call(c, OVERLAY_INIT, &[this])?;
    Ok(())
}

pub fn bc_fail_pop_event_arg(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let scripts = c.lw(global(globals, SCRIPTS));
    let event = call(c, POP_EVENT, &[sx(field(scripts, SCRIPT_QUEUE))])?;
    // Unlike the start screen, the original deliberately has no null fallback.
    let value = c.lw(event as u32);
    c.sw(field(this, CHALLENGE), value);
    Ok(())
}

pub fn bc_fail_widget_created(c: &mut Cpu, widget: u64) -> Flow {
    challenge_widget_created(c, widget, &[0x004a_23e0, 0x004a_23e8, 0x004a_23f8])
}

pub fn bc_fail_notify(notification: u64) -> u32 {
    if notification == 6 {
        0x101
    } else {
        0
    }
}

pub fn top_times_widget_created(c: &mut Cpu, widget: u64, globals: u32) -> Flow {
    // The title path retains this original id across every hash call.
    let id = c.lw(field(widget, WIDGET_NAME));
    if id == call(c, HASH, &[0x0046_f578])? {
        let title = if c.lw(global(globals, ONLINE)) == 0 {
            0x0046_f588
        } else {
            0x0046_f598
        };
        let text = call(c, HASH, &[title])?;
        call(c, SET_TEXT_ID, &[widget, text])?;
        c.sw(field(widget, WIDGET_DATA), 0);
    } else if id == call(c, HASH, &[0x0046_f5a8])? {
        c.sw(field(widget, WIDGET_DATA), 1);
    }
    Ok(())
}

// 0x1f7f08 remains legacy: sprintf (0x417828) formats 0x4a2440/2428/2430/2438
// into the names consumed by PlayObjectAnim (0x20a6f0, animation 0x46e4e8).
// 0x1f7958 remains legacy: wide copy/conversion/formatting at
// 0x2c2508/2c2540/2c26d0 feeds SetWide (0x3a0e90); sprintf (0x417828) feeds
// Hash/FindObject (0x317670/39d860) and SetAscii (0x3a0c50).
// These producer-consumer chains lack complete owned composition here. A guest
// scratch buffer or fake-only formatter would not be a native conversion.

pub fn top_times_notify(notification: u64) -> u32 {
    if notification == 6 {
        0x101
    } else {
        0
    }
}

pub fn top_times_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    if widget != 0 && action == 5 {
        let table = c.lw(field(this, VTABLE)) as u32;
        let delta = c.lh(table.wrapping_add(NEXT_SLOT)) as u32;
        let target = c.lw(table.wrapping_add(NEXT_SLOT + 4)) as u32;
        let adjusted = sx((this as u32).wrapping_add(delta));
        call(c, target, &[adjusted, widget, action, this])?;
    }
    Ok(())
}

pub fn top_times_next(c: &mut Cpu, this: u64, widget: u64, globals: u32) -> Flow {
    if c.lw(field(this, BUSY)) == 0 {
        let selection = c.lw(field(widget, WIDGET_DATA));
        match selection {
            0 => {
                c.sw(field(this, BUSY), 1);
                c.sw(global(globals, TOP_TIMES), 1);
            }
            1 => {
                c.sw(field(this, BUSY), selection);
                call(c, SHOW_POPUP, &[0x13, selection])?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Held: the ForceOn/ClosePDA continuation must also be qualified by direct users.
///
/// The n13 held inventory names menu_ui_support, but neither its current source
/// nor HEAD exports a shutdown core to reuse. This candidate stays unregistered;
/// its scripted boundary does not close that shared continuation frontier.
pub fn overlay_shutdown(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let cut_scene = c.lw(field(this, CUT_SCENE));
    let app = c.lw(global(globals, APP));
    if cut_scene != 0 {
        let game = c.lw(field(app, APP_GAME));
        if game != 0 {
            let manager = c.lw(field(game, GAME_CUT_SCENE));
            call(c, END_CUT_SCENE, &[manager])?;
            c.sw(field(this, CUT_SCENE), 0);
        }
    }
    let engine = c.lw(field(this, ENGINE));
    let stack = sx(field(engine, ENGINE_STACK));
    let name = call(c, HASH, &[0x004a_20d0])?;
    let hud = find_overlay_hud(c, stack, name)?;
    if hud != 0 {
        let table = c.lw(field(hud, VTABLE)) as u32;
        let delta = c.lh(table.wrapping_add(HUD_EVENT_SLOT)) as u32;
        let target = c.lw(table.wrapping_add(HUD_EVENT_SLOT + 4)) as u32;
        call(
            c,
            target,
            &[sx((hud as u32).wrapping_add(delta)), 4, 0, hud],
        )?;
    }
    if c.lw(field(this, REMOVE_PDA)) != 0 {
        call(c, CLOSE_PDA, &[])?;
    }
    call(c, UI_SHUTDOWN, &[this])?;
    Ok(())
}

pub fn enter_lodge_shutdown(c: &mut Cpu, this: u64) -> Flow {
    c.sw(field(this, CUT_SCENE), 0);
    // The legacy bridge retains the same unresolved shutdown/PDA frontier.
    call(c, OVERLAY_SHUTDOWN, &[this])?;
    Ok(())
}

fn restore_screen(c: &mut Cpu, globals: u32, mark_top_times: bool) {
    let depth = c.lw(global(globals, SCREEN_DEPTH)) as u32;
    let previous = depth.wrapping_sub(1);
    if mark_top_times {
        c.sw(global(globals, TOP_TIMES), 3);
        // START reads the history entry before publishing the new depth.
        let index = c.lw(SCREEN_HISTORY.wrapping_add(previous.wrapping_mul(4))) as u32;
        c.sw(global(globals, SCREEN_DEPTH), sx(previous));
        let id = c.lw(SCREEN_IDS.wrapping_add(index.wrapping_mul(4)));
        c.sw(global(globals, SCREEN_ID), id);
    } else {
        // FAIL publishes the depth first, even if it aliases the history table.
        c.sw(global(globals, SCREEN_DEPTH), sx(previous));
        let index = c.lw(SCREEN_HISTORY.wrapping_add(previous.wrapping_mul(4))) as u32;
        let id = c.lw(SCREEN_IDS.wrapping_add(index.wrapping_mul(4)));
        c.sw(global(globals, SCREEN_ID), id);
    }
}

pub fn bc_start_action(c: &mut Cpu, this: u64, widget: u64, action: u64, globals: u32) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match action {
        5 if c.lw(field(widget, WIDGET_DATA)) == 0 => {
            let scripts = c.lw(global(globals, SCRIPTS));
            let active = call(c, IS_MISSION_ACTIVE, &[scripts])?;
            let scripts = c.lw(global(globals, SCRIPTS));
            if active == 0 {
                let challenge = c.lw(field(this, CHALLENGE));
                c.sw(field(scripts, SCRIPT_CHALLENGE), challenge);
                call(c, START_MISSION, &[scripts])?;
            } else {
                call(c, RESTART_MISSION, &[scripts])?;
            }
            restore_screen(c, globals, true);
            let audio = call(c, GET_AUDIO, &[3])?;
            call(c, RESUME_AUDIO, &[audio])?;
        }
        5 | 6 => {
            let challenge = c.lw(field(this, CHALLENGE));
            let scripts = c.lw(global(globals, SCRIPTS));
            c.sw(field(scripts, SCRIPT_CHALLENGE), challenge);
            call(c, CANCEL_MISSION, &[scripts])?;
            restore_screen(c, globals, true);
        }
        _ => {}
    }
    Ok(())
}

fn close_states(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, ENGINE));
    call(c, CLOSE_STATES, &[sx(field(engine, ENGINE_STACK)), 1])?;
    Ok(())
}

fn cancel_failed_challenge(c: &mut Cpu, this: u64, globals: u32, selection: Option<u64>) -> Flow {
    let scripts = c.lw(global(globals, SCRIPTS));
    if let Some(selection) = selection {
        call(c, CANCEL_MISSION, &[scripts, selection])?;
    } else {
        call(c, CANCEL_MISSION, &[scripts])?;
    }
    close_states(c, this)?;
    restore_screen(c, globals, false);
    Ok(())
}

pub fn bc_fail_action(c: &mut Cpu, this: u64, widget: u64, action: u64, globals: u32) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match action {
        5 => match c.lw(field(widget, WIDGET_DATA)) {
            0 => {
                let scripts = c.lw(global(globals, SCRIPTS));
                let challenge = c.lw(field(this, CHALLENGE));
                c.sw(field(scripts, SCRIPT_CHALLENGE), challenge);
                call(c, RESTART_MISSION, &[scripts, 0])?;
                close_states(c, this)?;
                restore_screen(c, globals, false);
                let audio = call(c, GET_AUDIO, &[])?;
                call(c, RESUME_AUDIO, &[audio])?;
            }
            2 => {
                call(c, SHOW_POPUP, &[0x1d, 2])?;
            }
            selection => cancel_failed_challenge(c, this, globals, Some(selection))?,
        },
        6 => {
            let hash = call(c, HASH, &[0x0046_e050])?;
            let screen = c.lw(field(this, SCREEN));
            let frame = call(c, FIND_FRAME, &[screen, hash])?;
            let cancel_input = if frame != 0xffff {
                let screen = c.lw(field(this, SCREEN));
                call(c, PLAY_FRAME, &[screen, frame & 0xffff, 1])?;
                None
            } else {
                // The masking delay slot also runs when PlayFrame is skipped.
                // Cancel's downstream a1 contract is not yet closed.
                Some(frame & 0xffff)
            };
            cancel_failed_challenge(c, this, globals, cancel_input)?;
        }
        _ => {}
    }
    Ok(())
}

fn overlay_dtor(c: &mut Cpu, this: u64, flags: u64, context: u64) -> Flow {
    c.sw(field(this, VTABLE), OVERLAY_TABLE as u64);
    call_destructor(c, this, flags, context)?;
    Ok(())
}

pub fn enter_lodge_dtor(c: &mut Cpu, this: u64, flags: u64, context: u64) -> Flow {
    overlay_dtor(c, this, flags, context)
}

fn overlay_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    overlay: u64,
    table: u32,
    pop_event: Option<u32>,
) -> R<u64> {
    call(c, UI_CTOR, &[this, engine])?;
    c.sw(field(this, OVERLAY_ID), overlay);
    c.sw(field(this, TRANSITION), 0);
    c.sw(field(this, VTABLE), OVERLAY_TABLE as u64);
    c.sw(field(this, PAUSE_MENU), 0);
    c.sw(field(this, REMOVE_PDA), 0);
    let chat = c.lhu(DEFAULT_CHAT);
    c.sw(field(this, VTABLE), table as u64);
    c.sh(field(this, CHAT), chat);
    if let Some(target) = pop_event {
        call(c, target, &[this, 0x004a_0000])?;
    }
    Ok(this)
}

pub fn enter_lodge_ctor(c: &mut Cpu, this: u64, engine: u64, overlay: u64) -> R<u64> {
    overlay_ctor(c, this, engine, overlay, ENTER_LODGE_TABLE, None)
}

pub fn bc_start_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    overlay_ctor(c, this, 0, 0, BC_START_TABLE, None)
}

pub fn bc_start_ctor_with_engine(c: &mut Cpu, this: u64, engine: u64, overlay: u64) -> R<u64> {
    overlay_ctor(c, this, engine, overlay, BC_START_TABLE, Some(0x001f_7548))
}

pub fn bc_start_dtor(c: &mut Cpu, this: u64, flags: u64, context: u64) -> Flow {
    overlay_dtor(c, this, flags, context)
}

pub fn bc_fail_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    overlay_ctor(c, this, 0, 0, BC_FAIL_TABLE, None)
}

pub fn bc_fail_ctor_with_engine(c: &mut Cpu, this: u64, engine: u64, overlay: u64) -> R<u64> {
    overlay_ctor(c, this, engine, overlay, BC_FAIL_TABLE, Some(0x001f_7738))
}

pub fn bc_fail_dtor(c: &mut Cpu, this: u64, flags: u64, context: u64) -> Flow {
    overlay_dtor(c, this, flags, context)
}

pub fn top_times_dtor(c: &mut Cpu, this: u64, flags: u64, context: u64) -> Flow {
    overlay_dtor(c, this, flags, context)
}

pub fn top_times_ctor(c: &mut Cpu, this: u64, engine: u64, overlay: u64) -> R<u64> {
    overlay_ctor(c, this, engine, overlay, TOP_TIMES_TABLE, None)
}

pub fn enter_lodge_action(c: &mut Cpu, this: u64, widget: u64, action: u64, globals: u32) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match action {
        5 => {
            let app = c.lw(global(globals, APP));
            let game = c.lw(field(app, APP_GAME));
            let overlay = c.lw(field(game, GAME_OVERLAY));
            c.sw(field(overlay, OVERLAY_DONE), 1);
            match c.lw(field(widget, WIDGET_DATA)) {
                0 => {
                    // This is a second read: the preceding store can alias APP_GAME.
                    let game = c.lw(field(app, APP_GAME));
                    c.sw(global(globals, START_STATE), 0x27);
                    call(c, QUIT_TO_LOAD_SCREEN, &[game, 0, 1, this])?;
                }
                1 => {
                    let engine = c.lw(field(this, ENGINE));
                    c.sw(field(this, REMOVE_PDA), 1);
                    call(
                        c,
                        CLOSE_STATES,
                        &[sx(field(engine, ENGINE_STACK)), 1, 1, this],
                    )?;
                }
                _ => {}
            }
        }
        6 => {
            let app = c.lw(global(globals, APP));
            c.sw(field(this, REMOVE_PDA), 1);
            let game = c.lw(field(app, APP_GAME));
            let overlay = c.lw(field(game, GAME_OVERLAY));
            c.sw(field(overlay, OVERLAY_DONE), 1);
            let engine = c.lw(field(this, ENGINE));
            call(
                c,
                CLOSE_STATES,
                &[sx(field(engine, ENGINE_STACK)), 1, 1, this],
            )?;
        }
        _ => {}
    }
    Ok(())
}

fn adapt_void(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Flow) {
    let ra = c.g[RA][0];
    if body(c).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

macro_rules! unary_adapter {
    ($adapter:ident, $body:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let this = abi::arg64(c, 0);
            adapt_void(c, |c| $body(c, this));
        }
    };
}

macro_rules! widget_adapter {
    ($adapter:ident, $body:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let widget = abi::arg64(c, 1);
            adapt_void(c, |c| $body(c, widget));
        }
    };
}

macro_rules! global_adapter {
    ($adapter:ident, $body:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let (this, globals) = (abi::arg64(c, 0), c.g[GP][0] as u32);
            adapt_void(c, |c| $body(c, this, globals));
        }
    };
}

macro_rules! action_adapter {
    ($adapter:ident, $body:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let (this, widget, action, globals) = (
                abi::arg64(c, 0),
                abi::arg64(c, 1),
                abi::arg64(c, 2),
                c.g[GP][0] as u32,
            );
            adapt_void(c, |c| $body(c, this, widget, action, globals));
        }
    };
}

macro_rules! notify_adapter {
    ($adapter:ident, $body:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let result = $body(abi::arg64(c, 2));
            abi::set_ret(c, result);
            abi::ret(c);
        }
    };
}

unary_adapter!(enter_lodge_init_a, enter_lodge_init);
unary_adapter!(bc_start_init_a, bc_start_init);
unary_adapter!(bc_fail_init_a, bc_fail_init);
unary_adapter!(enter_lodge_shutdown_a, enter_lodge_shutdown);
widget_adapter!(bc_start_widget_created_a, bc_start_widget_created);
widget_adapter!(bc_fail_widget_created_a, bc_fail_widget_created);
global_adapter!(bc_start_pop_event_arg_a, bc_start_pop_event_arg);
global_adapter!(bc_fail_pop_event_arg_a, bc_fail_pop_event_arg);
global_adapter!(overlay_shutdown_a, overlay_shutdown);
notify_adapter!(enter_lodge_notify_a, enter_lodge_notify);
notify_adapter!(bc_start_notify_a, bc_start_notify);
notify_adapter!(bc_fail_notify_a, bc_fail_notify);
notify_adapter!(top_times_notify_a, top_times_notify);
action_adapter!(bc_start_action_a, bc_start_action);
action_adapter!(bc_fail_action_a, bc_fail_action);
action_adapter!(enter_lodge_action_a, enter_lodge_action);

pub fn enter_lodge_activate_a(c: &mut Cpu) {
    let (this, previous) = (abi::arg64(c, 0), abi::arg64(c, 1));
    adapt_void(c, |c| enter_lodge_activate(c, this, previous));
}

pub fn bc_start_transition_in_a(c: &mut Cpu) {
    let (this, entering, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(result) = bc_start_transition_in(c, this, entering) {
        abi::set_ret(c, result);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn top_times_widget_created_a(c: &mut Cpu) {
    let (widget, globals) = (abi::arg64(c, 1), c.g[GP][0] as u32);
    adapt_void(c, |c| top_times_widget_created(c, widget, globals));
}

pub fn top_times_action_a(c: &mut Cpu) {
    let (this, widget, action) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    adapt_void(c, |c| top_times_action(c, this, widget, action));
}

pub fn top_times_next_a(c: &mut Cpu) {
    let (this, widget, globals) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[GP][0] as u32);
    adapt_void(c, |c| top_times_next(c, this, widget, globals));
}

macro_rules! dtor_adapter {
    ($adapter:ident, $body:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let (this, flags, context) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 3));
            adapt_void(c, |c| $body(c, this, flags, context));
        }
    };
}

dtor_adapter!(enter_lodge_dtor_a, enter_lodge_dtor);
dtor_adapter!(bc_start_dtor_a, bc_start_dtor);
dtor_adapter!(bc_fail_dtor_a, bc_fail_dtor);
dtor_adapter!(top_times_dtor_a, top_times_dtor);

macro_rules! overlay_ctor_adapter {
    ($adapter:ident, $body:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let (this, engine, overlay, ra) = (
                abi::arg64(c, 0),
                abi::arg64(c, 1),
                abi::arg64(c, 2),
                c.g[RA][0],
            );
            if let Ok(result) = $body(c, this, engine, overlay) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

overlay_ctor_adapter!(enter_lodge_ctor_a, enter_lodge_ctor);
overlay_ctor_adapter!(bc_start_ctor_with_engine_a, bc_start_ctor_with_engine);
overlay_ctor_adapter!(bc_fail_ctor_with_engine_a, bc_fail_ctor_with_engine);
overlay_ctor_adapter!(top_times_ctor_a, top_times_ctor);

pub fn bc_start_ctor_a(c: &mut Cpu) {
    let (this, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    if let Ok(result) = bc_start_ctor(c, this) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn bc_fail_ctor_a(c: &mut Cpu) {
    let (this, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    if let Ok(result) = bc_fail_ctor(c, this) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
    (0x001f_7198, enter_lodge_init_a, "OVScreenEnterLodge_Init"),
    (
        0x001f_72b8,
        enter_lodge_notify_a,
        "OVScreenEnterLodge_OnWidgetNotify",
    ),
    (0x001f_73a8, bc_start_init_a, "OVScreenBCStart_Init"),
    (
        0x001f_74e0,
        bc_start_widget_created_a,
        "OVScreenBCStart_OnWidgetCreated",
    ),
    (
        0x001f_7548,
        bc_start_pop_event_arg_a,
        "OVScreenBCStart_PopEventArg",
    ),
    (
        0x001f_7590,
        bc_start_notify_a,
        "OVScreenBCStart_OnWidgetNotify",
    ),
    (0x001f_76b8, bc_fail_init_a, "OVScreenBCFail_Init"),
    (
        0x001f_7738,
        bc_fail_pop_event_arg_a,
        "OVScreenBCFail_PopEventArg",
    ),
    (
        0x001f_7770,
        bc_fail_widget_created_a,
        "OVScreenBCFail_OnWidgetCreated",
    ),
    (
        0x001f_77f0,
        bc_fail_notify_a,
        "OVScreenBCFail_OnWidgetNotify",
    ),
    (
        0x001f_7e68,
        top_times_widget_created_a,
        "OVScreenTopTimes_OnWidgetCreated",
    ),
    (
        0x001f_80c8,
        top_times_notify_a,
        "OVScreenTopTimes_OnWidgetNotify",
    ),
    (0x001f_8118, top_times_next_a, "OVScreenTopTimes_v26"),
    (0x0022_0eb8, enter_lodge_dtor_a, "OVScreenEnterLodge_dtor"),
    (0x0022_0ee0, enter_lodge_ctor_a, "OVScreenEnterLodge_ctor"),
    (0x0022_0f48, bc_start_ctor_a, "OVScreenBCStart_ctor"),
    (
        0x0022_0fa8,
        bc_start_ctor_with_engine_a,
        "OVScreenBCStart_ctor_2",
    ),
    (0x0022_1018, bc_start_dtor_a, "OVScreenBCStart_dtor"),
    (0x0022_1040, bc_fail_ctor_a, "OVScreenBCFail_ctor"),
    (
        0x0022_10a0,
        bc_fail_ctor_with_engine_a,
        "OVScreenBCFail_ctor_2",
    ),
    (0x0022_1110, bc_fail_dtor_a, "OVScreenBCFail_dtor"),
    (0x0022_1138, top_times_dtor_a, "OVScreenTopTimes_dtor"),
    (0x0022_1160, top_times_ctor_a, "OVScreenTopTimes_ctor"),
    (
        0x001f_72e0,
        enter_lodge_action_a,
        "OVScreenEnterLodge_OnWidgetAction",
    ),
];

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x001f_7198, enter_lodge_init_a, "OVScreenEnterLodge_Init"),
    (
        0x001f_7210,
        enter_lodge_activate_a,
        "OVScreenEnterLodge_OnActivate",
    ),
    (
        0x001f_72b8,
        enter_lodge_notify_a,
        "OVScreenEnterLodge_OnWidgetNotify",
    ),
    (0x001f_73a8, bc_start_init_a, "OVScreenBCStart_Init"),
    (
        0x001f_7418,
        bc_start_transition_in_a,
        "OVScreenBCStart_TransitionIn",
    ),
    (
        0x001f_74e0,
        bc_start_widget_created_a,
        "OVScreenBCStart_OnWidgetCreated",
    ),
    (
        0x001f_7548,
        bc_start_pop_event_arg_a,
        "OVScreenBCStart_PopEventArg",
    ),
    (
        0x001f_7590,
        bc_start_notify_a,
        "OVScreenBCStart_OnWidgetNotify",
    ),
    (0x001f_76b8, bc_fail_init_a, "OVScreenBCFail_Init"),
    (
        0x001f_7738,
        bc_fail_pop_event_arg_a,
        "OVScreenBCFail_PopEventArg",
    ),
    (
        0x001f_7770,
        bc_fail_widget_created_a,
        "OVScreenBCFail_OnWidgetCreated",
    ),
    (
        0x001f_77f0,
        bc_fail_notify_a,
        "OVScreenBCFail_OnWidgetNotify",
    ),
    (
        0x001f_7e68,
        top_times_widget_created_a,
        "OVScreenTopTimes_OnWidgetCreated",
    ),
    (
        0x001f_80c8,
        top_times_notify_a,
        "OVScreenTopTimes_OnWidgetNotify",
    ),
    (
        0x001f_80d8,
        top_times_action_a,
        "OVScreenTopTimes_OnWidgetAction",
    ),
    (0x001f_8118, top_times_next_a, "OVScreenTopTimes_v26"),
    (0x0020_a430, overlay_shutdown_a, "cOVStateOverlay_Shutdown"),
    (
        0x001f_7298,
        enter_lodge_shutdown_a,
        "OVScreenEnterLodge_Shutdown",
    ),
    (
        0x001f_75a0,
        bc_start_action_a,
        "OVScreenBCStart_OnWidgetAction",
    ),
    (
        0x001f_7800,
        bc_fail_action_a,
        "OVScreenBCFail_OnWidgetAction",
    ),
    (0x0022_0eb8, enter_lodge_dtor_a, "OVScreenEnterLodge_dtor"),
    (0x0022_0ee0, enter_lodge_ctor_a, "OVScreenEnterLodge_ctor"),
    (0x0022_0f48, bc_start_ctor_a, "OVScreenBCStart_ctor"),
    (
        0x0022_0fa8,
        bc_start_ctor_with_engine_a,
        "OVScreenBCStart_ctor_2",
    ),
    (0x0022_1018, bc_start_dtor_a, "OVScreenBCStart_dtor"),
    (0x0022_1040, bc_fail_ctor_a, "OVScreenBCFail_ctor"),
    (
        0x0022_10a0,
        bc_fail_ctor_with_engine_a,
        "OVScreenBCFail_ctor_2",
    ),
    (0x0022_1110, bc_fail_dtor_a, "OVScreenBCFail_dtor"),
    (0x0022_1138, top_times_dtor_a, "OVScreenTopTimes_dtor"),
    (0x0022_1160, top_times_ctor_a, "OVScreenTopTimes_ctor"),
    (
        0x001f_72e0,
        enter_lodge_action_a,
        "OVScreenEnterLodge_OnWidgetAction",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, Rng};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const DATA: u32 = 0x0118_0000;
    const GATE: u32 = 0x0118_f000;
    const MAGIC: u32 = 0x4e31_3408;
    const BASE: u32 = DATA + 0x10000;
    const RESULT: u32 = BASE;
    const SEED: u32 = BASE + 8;
    const ENTRY: u32 = BASE + 0x0c;
    const CALLS: u32 = BASE + 0x10;
    const UNWIND: u32 = BASE + 0x14;
    const COUNTERS: u32 = BASE + 0x100;
    const STATE: u32 = BASE + 0x1000;
    const WIDGET: u32 = BASE + 0x2000;
    const OTHER_WIDGET: u32 = BASE + 0x2100;
    const UI_ENGINE: u32 = BASE + 0x3000;
    const OTHER_ENGINE: u32 = BASE + 0x3100;
    const UI_SCREEN: u32 = BASE + 0x4000;
    const OTHER_SCREEN: u32 = BASE + 0x4100;
    const SCRIPT_MANAGER: u32 = BASE + 0x5000;
    const OTHER_SCRIPTS: u32 = BASE + 0x6000;
    const EVENT: u32 = BASE + 0x7000;
    const APPLICATION: u32 = BASE + 0x8000;
    const GAME: u32 = BASE + 0x9000;
    const OVERLAY: u32 = BASE + 0xa000;
    const HUD: u32 = BASE + 0xb000;
    const BACKEND: u32 = BASE + 0xc000;
    const MISSION_INTERFACE: u32 = BASE + 0xd000;
    const TEXT: u32 = BASE + 0xe000;
    const JOURNAL: u32 = BASE + 0x10000;
    const RECORD_SIZE: u32 = 0x60;
    const HUD_TABLE: u32 = 0x0047_4160;
    const HUD_EVENT: u32 = 0x001e_c1f0;
    const TOP_NEXT: u32 = 0x001f_8118;
    const START_POP: u32 = 0x001f_7548;
    const FAIL_POP: u32 = 0x001f_7738;

    const TARGETS: &[u32] = &[
        HASH,
        CREATE_SCREEN,
        PLAY_FRAME,
        FIND_OBJECT,
        FIND_FRAME,
        ACTIVATE,
        UI_CTOR,
        UI_DTOR,
        UI_SHUTDOWN,
        OVERLAY_INIT,
        OVERLAY_SHUTDOWN,
        OPEN_PDA,
        CLOSE_PDA,
        POP_EVENT,
        GET_BE,
        GET_INTERFACE,
        MISSION_TEXT,
        MISSION_REWARD,
        SET_WIDE,
        SET_WRAPPED_WIDE,
        SET_TEXT_ID,
        SHOW_POPUP,
        FIND_STATE,
        END_CUT_SCENE,
        CLOSE_STATES,
        IS_MISSION_ACTIVE,
        START_MISSION,
        RESTART_MISSION,
        CANCEL_MISSION,
        GET_AUDIO,
        RESUME_AUDIO,
        QUIT_TO_LOAD_SCREEN,
        START_POP,
        FAIL_POP,
        TOP_NEXT,
        HUD_EVENT,
    ];

    fn wide(value: u32, seed: u32) -> u64 {
        u64::from(value)
            | if seed & 1 == 0 {
                0
            } else {
                0x9abc_0123_0000_0000
            }
    }

    fn globals(c: &Cpu) -> u32 {
        c.g[GP][0] as u32
    }

    fn next_counter(c: &mut Cpu, target: u32) -> u32 {
        let index = TARGETS
            .iter()
            .position(|&address| address == target)
            .unwrap();
        let address = COUNTERS + index as u32 * 4;
        let count = c.bus.read32(address);
        c.bus.write32(address, count + 1);
        count
    }

    fn consumed(target: u32) -> &'static [usize] {
        match target {
            HASH | UI_SHUTDOWN | OVERLAY_INIT | OVERLAY_SHUTDOWN | POP_EVENT | END_CUT_SCENE
            | IS_MISSION_ACTIVE | START_MISSION | RESTART_MISSION | CANCEL_MISSION
            | RESUME_AUDIO | SHOW_POPUP | START_POP | FAIL_POP => &[A0],
            FIND_OBJECT | FIND_FRAME | UI_CTOR | SET_WIDE | SET_WRAPPED_WIDE | SET_TEXT_ID
            | FIND_STATE | CLOSE_STATES | QUIT_TO_LOAD_SCREEN | TOP_NEXT | HUD_EVENT => &[A0, A1],
            CREATE_SCREEN => &[A0, A1, A2, A3],
            PLAY_FRAME => &[A0, A1, A2],
            UI_DTOR => &[A0, A1, A3],
            ACTIVATE => &[A0],
            GET_BE | OPEN_PDA | CLOSE_PDA | GET_AUDIO => &[],
            GET_INTERFACE => &[A1],
            MISSION_TEXT | MISSION_REWARD => &[A1],
            _ => panic!("missing fake ABI for {target:#x}"),
        }
    }

    fn map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let target = record[0] as u32;
        if !TARGETS.contains(&target) {
            return fakes::Map::Keep;
        }
        let mut normalized = *record;
        let inputs = consumed(target);
        for (index, word) in normalized.iter_mut().enumerate().take(5).skip(1) {
            if !inputs.contains(&(A0 + index - 1)) {
                *word = 0;
            }
        }
        normalized[5] = 0;
        normalized[6] = 0;
        // Keep unresolved call lanes in the call comparison, separately from
        // the proven-consumer RAM journal. This is not a fake-only certificate.
        // GetInterface is no-read but returns a3 live in its concrete closure.
        let open: &[usize] = match target {
            GET_INTERFACE | OVERLAY_INIT | OVERLAY_SHUTDOWN | END_CUT_SCENE | SET_TEXT_ID => &[A3],
            ACTIVATE | SET_WIDE | SET_WRAPPED_WIDE | SHOW_POPUP | FIND_STATE | TOP_NEXT
            | HUD_EVENT => &[A2, A3],
            UI_SHUTDOWN | CLOSE_PDA => &[A1, A3],
            IS_MISSION_ACTIVE | START_MISSION | RESTART_MISSION | CANCEL_MISSION => &[A1, A2, A3],
            _ => &[],
        };
        for &register in open {
            normalized[register - A0 + 1] = record[register - A0 + 1];
        }
        let _ = c;
        fakes::Map::As(normalized)
    }

    fn hash_answer(c: &mut Cpu, name: u32, seed: u32) -> u64 {
        let value = crate::ui_boundaries::str_hash(c, name);
        if seed % 11 == 10 {
            wide(value, 1)
        } else {
            sx(value)
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let seed = c.bus.read32(SEED);
        let entry = c.bus.read32(ENTRY);
        let call_index = c.bus.read32(CALLS);
        assert!(call_index < 32, "runaway fixture");
        c.bus.write32(CALLS, call_index + 1);
        let occurrence = next_counter(c, target);
        let record = JOURNAL + call_index * RECORD_SIZE;
        c.bus.write32(record, target);
        for (index, &register) in consumed(target).iter().enumerate() {
            c.bus
                .write64(record + 8 + index as u32 * 8, c.g[register][0]);
        }
        // No resolved direct interface consumes t0-t3/f14-f15. Unknown dynamic
        // descendants remain open; an invented journal is not a closure proof.
        let answer = match target {
            HASH => {
                let name = c.g[A0][0] as u32;
                let answer = hash_answer(c, name, seed);
                c.bus.write32(STATE + ENGINE, OTHER_ENGINE);
                c.bus.write32(STATE + SCREEN, OTHER_SCREEN);
                // Subsequent name comparisons must re-read; TopTimes must not.
                if seed % 7 == 6 {
                    let next_name = if occurrence == 0 {
                        0x004a_23e8
                    } else {
                        0x004a_23f8
                    };
                    let next_hash = crate::ui_boundaries::str_hash(c, next_name);
                    c.bus.write32(WIDGET + WIDGET_NAME, next_hash);
                }
                answer
            }
            CREATE_SCREEN => match seed % 4 {
                0 => 0,
                3 => 0x9abc_0123_0000_0000,
                _ => wide(UI_SCREEN, seed),
            },
            FIND_OBJECT => {
                c.bus.write32(STATE + CHALLENGE, 0x8000_0000 | seed);
                c.bus.write32(STATE + SCREEN, UI_SCREEN);
                match (seed % 8, occurrence) {
                    (0, _) | (1, 0) | (2, 1) => 0,
                    (3, _) => wide(STATE, seed),
                    (_, 0) => wide(WIDGET, seed),
                    _ => wide(OTHER_WIDGET, seed),
                }
            }
            FIND_FRAME => {
                c.bus.write32(STATE + SCREEN, UI_SCREEN);
                match (seed / 5) % 5 {
                    0 => 0xffff,
                    1 => 0x1234_5678_0000_ffff,
                    2 => 0,
                    3 => u64::MAX,
                    _ => 0x8000_0000_0000_0071,
                }
            }
            PLAY_FRAME => {
                c.bus.write32(STATE + SCREEN, OTHER_SCREEN);
                0
            }
            POP_EVENT => {
                let gp = globals(c);
                c.bus.write32(global(gp, SCRIPTS), OTHER_SCRIPTS);
                c.bus
                    .write32(OTHER_SCRIPTS + SCRIPT_CHALLENGE, 0x89ab_0000 | seed);
                match seed % 4 {
                    0 => 0,
                    1 => wide(EVENT, seed),
                    2 => wide(STATE + CHALLENGE, seed),
                    _ => 0x9abc_0123_0000_0000,
                }
            }
            GET_BE => wide(BACKEND, seed),
            GET_INTERFACE => wide(MISSION_INTERFACE, seed),
            MISSION_TEXT => wide(TEXT, seed),
            MISSION_REWARD => wide(TEXT + 0x100, seed),
            SET_WIDE | SET_WRAPPED_WIDE | SET_TEXT_ID => {
                c.bus.write32(STATE + CHALLENGE, 0x7654_0000 | seed);
                c.bus
                    .write32(c.g[A0][0] as u32 + WIDGET_DATA, 0xab00_0000 | seed);
                0
            }
            END_CUT_SCENE => {
                c.bus.write32(STATE + ENGINE, OTHER_ENGINE);
                c.bus.write32(STATE + REMOVE_PDA, (seed >> 1) & 1);
                0
            }
            FIND_STATE => {
                c.bus.write32(STATE + REMOVE_PDA, seed & 1);
                if seed % 3 == 0 {
                    0
                } else {
                    wide(HUD, seed)
                }
            }
            HUD_EVENT => {
                c.bus.write32(STATE + REMOVE_PDA, (seed >> 1) & 1);
                0
            }
            IS_MISSION_ACTIVE => {
                let gp = globals(c);
                c.bus.write32(global(gp, SCRIPTS), OTHER_SCRIPTS);
                c.bus.write32(STATE + CHALLENGE, 0xa5a5_0000 | seed);
                match seed % 3 {
                    0 => 0,
                    1 => 1,
                    _ => 0xabcd_0000_0000_0000,
                }
            }
            START_MISSION | RESTART_MISSION | CANCEL_MISSION | CLOSE_STATES => {
                let gp = globals(c);
                c.bus.write32(global(gp, SCREEN_DEPTH), 1 + (seed % 4));
                c.bus.write32(STATE + ENGINE, OTHER_ENGINE);
                if matches!(target, START_MISSION | RESTART_MISSION | CANCEL_MISSION) {
                    let challenge = c.bus.read32(c.g[A0][0] as u32 + SCRIPT_CHALLENGE);
                    c.bus.write32(record + 0x38, challenge);
                }
                0
            }
            UI_CTOR => {
                c.bus.write16(DEFAULT_CHAT, (0x8100 | seed) as u16);
                // Both arguments are consumed by the base; its callback writes
                // are visible before the derived constructor's compatibility stores.
                c.bus.write32(c.g[A0][0] as u32 + ENGINE, c.g[A1][0] as u32);
                c.bus.write32(c.g[A0][0] as u32 + CUT_SCENE, 0xabcdef01);
                c.g[A0][0]
            }
            UI_DTOR => {
                let table = c.bus.read32(c.g[A0][0] as u32 + VTABLE);
                c.bus.write32(record + 0x38, table);
                0
            }
            START_POP | FAIL_POP => {
                let this = c.g[A0][0] as u32;
                let table = c.bus.read32(this + VTABLE);
                let overlay = c.bus.read32(this + OVERLAY_ID);
                let chat = c.bus.read16(this + CHAT);
                c.bus.write32(record + 0x38, table);
                c.bus.write32(record + 0x3c, overlay);
                c.bus.write32(record + 0x40, u32::from(chat));
                c.bus.write32(this + CHALLENGE, 0x9988_0000 | seed);
                0
            }
            TOP_NEXT => {
                let selection = c.bus.read32(c.g[A1][0] as u32 + WIDGET_DATA);
                c.bus.write32(record + 0x38, selection);
                0
            }
            GET_AUDIO => wide(TEXT, seed),
            ACTIVATE | UI_SHUTDOWN | OVERLAY_INIT | OVERLAY_SHUTDOWN | OPEN_PDA | CLOSE_PDA
            | SHOW_POPUP | RESUME_AUDIO | QUIT_TO_LOAD_SCREEN => 0,
            _ => unreachable!(),
        };
        let return_pc = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        c.g[V0][0] = answer;
        if target == GET_INTERFACE {
            // Cached/default paths return a3 live; cold paths set it to zero.
            c.g[A2][0] = 0;
            if seed & 2 != 0 {
                c.g[A3][0] = 0;
            }
        } else {
            for (index, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                if !(seed & 1 == 0
                    && matches!(target, HASH | GET_BE | FIND_OBJECT)
                    && register == A3)
                {
                    c.g[register][0] =
                        fakes::mix((target as u64) << 24 ^ call_index as u64 ^ index as u64);
                }
            }
            c.f[12] = 0x3f00_0000 | call_index;
            c.f[13] = 0xbf00_0000 | call_index;
        }
        c.pc = if call_index == c.bus.read32(UNWIND) {
            0xdead_0000 | call_index << 4
        } else {
            return_pc
        };
        let _ = entry;
    }

    macro_rules! hooks {
        ($(($fake:ident, $previous:ident, $shard:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                static $previous: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, &$previous, ee::$shard::$old);
                    }
                    fake(c, $target);
                }
            )*
            fn install() {
                $(fakes::hook(addr_of_mut!(ee::$shard::$slot), $fake, &$previous);)*
            }
        };
    }

    hooks!(
        (
            hash,
            P_HASH,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            HASH
        ),
        (
            create,
            P_CREATE,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            CREATE_SCREEN
        ),
        (
            play,
            P_PLAY,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            PLAY_FRAME
        ),
        (
            find,
            P_FIND,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            FIND_OBJECT
        ),
        (
            frame,
            P_FRAME,
            s13,
            OVERRIDE_0039C778,
            f_0039c778__generated,
            FIND_FRAME
        ),
        (
            activate,
            P_ACTIVATE,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            ACTIVATE
        ),
        (
            ctor,
            P_CTOR,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            UI_CTOR
        ),
        (
            dtor,
            P_DTOR,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            UI_DTOR
        ),
        (
            shutdown,
            P_SHUTDOWN,
            s13,
            OVERRIDE_0039E4A0,
            f_0039e4a0__generated,
            UI_SHUTDOWN
        ),
        (
            init,
            P_INIT,
            s05,
            OVERRIDE_0020A380,
            f_0020a380__generated,
            OVERLAY_INIT
        ),
        (
            overlay_stop,
            P_OVERLAY_STOP,
            s05,
            OVERRIDE_0020A430,
            f_0020a430__generated,
            OVERLAY_SHUTDOWN
        ),
        (
            pda_open,
            P_PDA_OPEN,
            s05,
            OVERRIDE_0020D110,
            f_0020d110__generated,
            OPEN_PDA
        ),
        (
            pda_close,
            P_PDA_CLOSE,
            s05,
            OVERRIDE_0020D190,
            f_0020d190__generated,
            CLOSE_PDA
        ),
        (
            pop,
            P_POP,
            s10,
            OVERRIDE_0030C820,
            f_0030c820__generated,
            POP_EVENT
        ),
        (
            be,
            P_BE,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            GET_BE
        ),
        (
            interface,
            P_INTERFACE,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            GET_INTERFACE
        ),
        (
            text,
            P_TEXT,
            s01,
            OVERRIDE_00153C88,
            f_00153c88__generated,
            MISSION_TEXT
        ),
        (
            reward,
            P_REWARD,
            s01,
            OVERRIDE_00153D28,
            f_00153d28__generated,
            MISSION_REWARD
        ),
        (
            wide_text,
            P_WIDE,
            s13,
            OVERRIDE_003A0E90,
            f_003a0e90__generated,
            SET_WIDE
        ),
        (
            wrapped_wide,
            P_WRAPPED_WIDE,
            s13,
            OVERRIDE_003A0D00,
            f_003a0d00__generated,
            SET_WRAPPED_WIDE
        ),
        (
            text_id,
            P_ID,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            SET_TEXT_ID
        ),
        (
            popup,
            P_POPUP,
            s05,
            OVERRIDE_0020AB50,
            f_0020ab50__generated,
            SHOW_POPUP
        ),
        (
            find_state,
            P_FIND_STATE,
            s13,
            OVERRIDE_0039F9D8,
            f_0039f9d8__generated,
            FIND_STATE
        ),
        (
            cut_scene,
            P_CUT_SCENE,
            s09,
            OVERRIDE_002EA860,
            f_002ea860__generated,
            END_CUT_SCENE
        ),
        (
            close,
            P_CLOSE,
            s13,
            OVERRIDE_0039F190,
            f_0039f190__generated,
            CLOSE_STATES
        ),
        (
            mission,
            P_MISSION,
            s10,
            OVERRIDE_0030B8C0,
            f_0030b8c0__generated,
            IS_MISSION_ACTIVE
        ),
        (
            start,
            P_START,
            s10,
            OVERRIDE_0030B540,
            f_0030b540__generated,
            START_MISSION
        ),
        (
            restart,
            P_RESTART,
            s10,
            OVERRIDE_0030B6F8,
            f_0030b6f8__generated,
            RESTART_MISSION
        ),
        (
            cancel,
            P_CANCEL,
            s10,
            OVERRIDE_0030B658,
            f_0030b658__generated,
            CANCEL_MISSION
        ),
        (
            audio,
            P_AUDIO,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            GET_AUDIO
        ),
        (
            resume,
            P_RESUME,
            s08,
            OVERRIDE_0029D6D0,
            f_0029d6d0__generated,
            RESUME_AUDIO
        ),
        (
            quit,
            P_QUIT,
            s06,
            OVERRIDE_00230488,
            f_00230488__generated,
            QUIT_TO_LOAD_SCREEN
        ),
        (
            start_pop,
            P_START_POP,
            s04,
            OVERRIDE_001F7548,
            f_001f7548__generated,
            START_POP
        ),
        (
            fail_pop,
            P_FAIL_POP,
            s04,
            OVERRIDE_001F7738,
            f_001f7738__generated,
            FAIL_POP
        ),
        (
            next,
            P_NEXT,
            s04,
            OVERRIDE_001F8118,
            f_001f8118__generated,
            TOP_NEXT
        ),
        (
            hud,
            P_HUD,
            s04,
            OVERRIDE_001EC1F0,
            f_001ec1f0__generated,
            HUD_EVENT
        ),
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32, cases: u32, max_calls: u32) -> Rng {
        install();
        let mut rng = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 0);
        difftest::elf_image(c);
        difftest::fill(c, &mut rng, BASE, 0x12000 / 4);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SEED, seed);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(CALLS, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(
            UNWIND,
            if max_calls != 0 && seed >= cases * 2 {
                (seed / cases + seed % cases) % max_calls
            } else {
                u32::MAX
            },
        );
        for index in 0..TARGETS.len() as u32 {
            c.bus.write32(COUNTERS + index * 4, 0);
        }
        for address in (JOURNAL..JOURNAL + 32 * RECORD_SIZE).step_by(4) {
            c.bus.write32(address, 0);
        }
        let gp = globals(c);
        c.bus.write32(global(gp, APP), APPLICATION);
        c.bus.write32(global(gp, SCRIPTS), SCRIPT_MANAGER);
        c.bus.write32(global(gp, SCREEN_DEPTH), 1 + seed % 4);
        c.bus.write32(global(gp, ONLINE), seed & 1);
        c.bus.write32(STATE + ENGINE, UI_ENGINE);
        c.bus.write32(STATE + SCREEN, UI_SCREEN);
        c.bus.write32(STATE + CHALLENGE, 0x8765_0000 | seed);
        c.bus.write32(STATE + CUT_SCENE, seed & 1);
        c.bus.write32(STATE + REMOVE_PDA, (seed >> 1) & 1);
        c.bus.write32(STATE + BUSY, 0);
        c.bus.write32(APPLICATION + APP_GAME, GAME);
        c.bus.write32(GAME + GAME_CUT_SCENE, TEXT);
        c.bus.write32(GAME + GAME_OVERLAY, OVERLAY);
        c.bus
            .write32(SCRIPT_MANAGER + SCRIPT_CHALLENGE, 0x7654_0000 | seed);
        c.bus
            .write32(OTHER_SCRIPTS + SCRIPT_CHALLENGE, 0x1234_0000 | seed);
        c.bus.write32(EVENT, 0xabcd_0000 | seed);
        c.bus.write32(WIDGET + WIDGET_DATA, seed % 4);
        c.bus.write32(OTHER_WIDGET + WIDGET_DATA, 0x8765_4321);
        c.bus.write32(STATE + VTABLE, TOP_TIMES_TABLE);
        c.bus.write32(HUD + VTABLE, HUD_TABLE);
        // These are actual installed class tables, not synthetic substitutes.
        assert_eq!(c.bus.read32(TOP_TIMES_TABLE + NEXT_SLOT + 4), TOP_NEXT);
        assert_eq!(c.bus.read16(TOP_TIMES_TABLE + NEXT_SLOT), 0);
        assert_eq!(c.bus.read32(HUD_TABLE + HUD_EVENT_SLOT + 4), HUD_EVENT);
        assert_eq!(c.bus.read16(HUD_TABLE + HUD_EVENT_SLOT), 0);
        for index in 0..8 {
            c.bus.write32(SCREEN_HISTORY + index * 4, 7 - index);
            c.bus.write32(SCREEN_IDS + index * 4, 0x9988_0000 | index);
        }
        c.g[A0][0] = wide(STATE, seed);
        c.g[A1][0] = wide(WIDGET, seed ^ 1);
        c.g[A2][0] = wide(0x8765_4321, seed);
        c.g[A3][0] = 0x1234_5678_9abc_def0 ^ seed as u64;
        c.pc = entry;
        rng
    }

    fn boundary(old: GuestFn, typed: GuestFn, seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
        fakes::boundary_mapped(old, typed, seeds, setup, map, &[]);
    }

    fn returned(c: &mut Cpu, body: GuestFn) {
        body(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    macro_rules! value_pair {
        ($old:ident, $new:ident, $shard:ident, $generated:ident, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                returned(c, ee::$shard::$generated);
            }
            fn $new(c: &mut Cpu) {
                returned(c, $adapter);
            }
        };
    }

    // Missing/present and noncanonical-wide screens; pre-hash engine capture,
    // post-callback stores and unwind prefixes through the no-input PDA call.
    #[test]
    fn enter_lodge_init_boundary() {
        boundary(
            ee::s04::f_001f7198__generated,
            enter_lodge_init_a,
            48,
            &|c, seed| {
                setup(c, seed, 0x001f_7198, 4, 5);
            },
        );
    }

    // Independently missing buttons, alias with this, changing screens, wide
    // previous-state forwarding and unwind prefixes.
    #[test]
    fn enter_lodge_activate_boundary() {
        boundary(
            ee::s04::f_001f7210__generated,
            enter_lodge_activate_a,
            64,
            &|c, seed| {
                setup(c, seed, 0x001f_7210, 8, 5);
            },
        );
    }

    value_pair!(
        old_enter_notify,
        new_enter_notify,
        s04,
        f_001f72b8__generated,
        enter_lodge_notify_a
    );

    #[test]
    fn enter_lodge_notify_boundary() {
        boundary(old_enter_notify, new_enter_notify, 32, &|c, seed| {
            setup(c, seed, 0x001f_72b8, 8, 0);
            c.g[A2][0] = [0, 6, 7, 8, 9, 10, u64::MAX, 0x1234_5678_0000_0008][(seed % 8) as usize];
        });
    }

    #[test]
    fn bc_start_init_boundary() {
        boundary(
            ee::s04::f_001f73a8__generated,
            bc_start_init_a,
            40,
            &|c, seed| {
                setup(c, seed, 0x001f_73a8, 4, 4);
            },
        );
    }

    value_pair!(
        old_transition,
        new_transition,
        s04,
        f_001f7418__generated,
        bc_start_transition_in_a
    );

    // Zero/high-word-only/nonzero entry flag; independently absent text/reward
    // widgets; callback challenge rereads; whole mission answers; cached/default
    // GetInterface returning a3 live and cold paths clearing it.
    #[test]
    fn bc_start_transition_in_boundary() {
        boundary(old_transition, new_transition, 112, &|c, seed| {
            setup(c, seed, 0x001f_7418, 12, 10);
            c.g[A1][0] = match seed % 3 {
                0 => 0,
                1 => 1,
                _ => 0xabcd_0000_0000_0000,
            };
        });
    }

    // First/second/missing hash; callback name mutation and noncanonical-wide
    // hashes which cannot equal a sign-extended lw.
    #[test]
    fn bc_start_widget_created_boundary() {
        boundary(
            ee::s04::f_001f74e0__generated,
            bc_start_widget_created_a,
            56,
            &|c, seed| {
                setup(c, seed, 0x001f_74e0, 7, 2);
                let name =
                    [0x004a_23e0, 0x004a_23e8, 0x004a_23f8, 0x0046_f578][(seed % 4) as usize];
                let hash = crate::ui_boundaries::str_hash(c, name);
                c.bus.write32(WIDGET + WIDGET_NAME, hash);
                c.g[A1][0] = wide(WIDGET, seed);
            },
        );
    }

    // Null fallback reloads the global after the pop callback; nonnull, aliasing
    // event storage and high-word-only nonnull values follow the old load.
    #[test]
    fn bc_start_pop_event_arg_boundary() {
        boundary(
            ee::s04::f_001f7548__generated,
            bc_start_pop_event_arg_a,
            32,
            &|c, seed| {
                setup(c, seed, 0x001f_7548, 4, 1);
            },
        );
    }

    value_pair!(
        old_start_notify,
        new_start_notify,
        s04,
        f_001f7590__generated,
        bc_start_notify_a
    );

    #[test]
    fn bc_start_notify_boundary() {
        boundary(old_start_notify, new_start_notify, 24, &|c, seed| {
            setup(c, seed, 0x001f_7590, 6, 0);
            c.g[A2][0] = [0, 5, 6, 7, u64::MAX, 0x1234_0000_0000_0006][(seed % 6) as usize];
        });
    }

    #[test]
    fn bc_fail_init_boundary() {
        boundary(
            ee::s04::f_001f76b8__generated,
            bc_fail_init_a,
            48,
            &|c, seed| {
                setup(c, seed, 0x001f_76b8, 4, 5);
            },
        );
    }

    // Fail has no null fallback: address zero, event aliases and wide nonnull
    // results all retain their distinct old behavior.
    #[test]
    fn bc_fail_pop_event_arg_boundary() {
        boundary(
            ee::s04::f_001f7738__generated,
            bc_fail_pop_event_arg_a,
            32,
            &|c, seed| {
                setup(c, seed, 0x001f_7738, 4, 1);
            },
        );
    }

    #[test]
    fn bc_fail_widget_created_boundary() {
        boundary(
            ee::s04::f_001f7770__generated,
            bc_fail_widget_created_a,
            64,
            &|c, seed| {
                setup(c, seed, 0x001f_7770, 8, 3);
                let name =
                    [0x004a_23e0, 0x004a_23e8, 0x004a_23f8, 0x0046_f578][(seed % 4) as usize];
                let hash = crate::ui_boundaries::str_hash(c, name);
                c.bus.write32(WIDGET + WIDGET_NAME, hash);
                c.g[A1][0] = wide(WIDGET, seed);
            },
        );
    }

    value_pair!(
        old_fail_notify,
        new_fail_notify,
        s04,
        f_001f77f0__generated,
        bc_fail_notify_a
    );

    #[test]
    fn bc_fail_notify_boundary() {
        boundary(old_fail_notify, new_fail_notify, 24, &|c, seed| {
            setup(c, seed, 0x001f_77f0, 6, 0);
            c.g[A2][0] = [0, 5, 6, 7, u64::MAX, 0x1234_0000_0000_0006][(seed % 6) as usize];
        });
    }

    // Both title modes, other widget and unmatched id; original id retained
    // through callbacks; full hash comparisons and stores after SetTextId.
    #[test]
    fn top_times_widget_created_boundary() {
        boundary(
            ee::s04::f_001f7e68__generated,
            top_times_widget_created_a,
            64,
            &|c, seed| {
                setup(c, seed, 0x001f_7e68, 8, 4);
                let name =
                    [0x0046_f578, 0x0046_f578, 0x0046_f5a8, 0x004a_23e0][(seed % 4) as usize];
                let hash = crate::ui_boundaries::str_hash(c, name);
                c.bus.write32(WIDGET + WIDGET_NAME, hash);
                c.g[A1][0] = wide(WIDGET, seed);
            },
        );
    }

    value_pair!(
        old_top_notify,
        new_top_notify,
        s04,
        f_001f80c8__generated,
        top_times_notify_a
    );

    #[test]
    fn top_times_notify_boundary() {
        boundary(old_top_notify, new_top_notify, 24, &|c, seed| {
            setup(c, seed, 0x001f_80c8, 6, 0);
            c.g[A2][0] = [0, 5, 6, 7, u64::MAX, 0x1234_0000_0000_0006][(seed % 6) as usize];
        });
    }

    // Real TOPTIMES +0xd0 is handleNext, not an arbitrary UIObject slot.
    // Null widget, other/wide actions, signed this adjustments and callback unwind.
    #[test]
    fn top_times_action_boundary() {
        boundary(
            ee::s04::f_001f80d8__generated,
            top_times_action_a,
            48,
            &|c, seed| {
                setup(c, seed, 0x001f_80d8, 6, 1);
                c.g[A1][0] = if seed % 6 == 0 { 0 } else { wide(WIDGET, seed) };
                c.g[A2][0] = match seed % 3 {
                    0 | 1 => 5,
                    _ => 0x1234_0000_0000_0005,
                };
                if seed & 4 != 0 {
                    c.bus.write16(TOP_TIMES_TABLE + NEXT_SLOT, (-8i16) as u16);
                }
            },
        );
    }

    // Busy short-circuit, selection zero/one/other/signed and widget-state
    // aliasing; ShowPopup observes the busy store before it runs.
    #[test]
    fn top_times_next_boundary() {
        boundary(
            ee::s04::f_001f8118__generated,
            top_times_next_a,
            64,
            &|c, seed| {
                setup(c, seed, 0x001f_8118, 8, 1);
                c.bus
                    .write32(STATE + BUSY, if seed % 8 < 4 { 0 } else { seed });
                c.bus.write32(
                    WIDGET + WIDGET_DATA,
                    [0, 1, 2, u32::MAX][(seed % 4) as usize],
                );
                c.g[A1][0] = if seed % 7 == 6 {
                    wide(STATE + BUSY - WIDGET_DATA, seed)
                } else {
                    wide(WIDGET, seed)
                };
            },
        );
    }

    // No cutscene/null game/end cutscene; missing HUD or actual HUD1P slot24;
    // callback-mutated engine/PDA flag, signed delta and all unwind prefixes.
    #[test]
    fn overlay_shutdown_boundary() {
        boundary(
            ee::s05::f_0020a430__generated,
            overlay_shutdown_a,
            96,
            &|c, seed| {
                setup(c, seed, 0x0020_a430, 12, 6);
                if seed % 5 == 4 {
                    c.bus.write32(APPLICATION + APP_GAME, 0);
                }
                if seed & 8 != 0 {
                    c.bus.write16(HUD_TABLE + HUD_EVENT_SLOT, (-8i16) as u16);
                }
            },
        );
    }

    #[test]
    fn enter_lodge_shutdown_boundary() {
        boundary(
            ee::s04::f_001f7298__generated,
            enter_lodge_shutdown_a,
            24,
            &|c, seed| {
                setup(c, seed, 0x001f_7298, 3, 1);
            },
        );
    }

    // Null widget; unknown/wide action; confirm each selection and active/null/
    // high-word-only mission answers; cancel/back; real history/id tables and
    // mutation of the script global/depth/engine before the caller re-reads.
    #[test]
    fn bc_start_action_boundary() {
        boundary(
            ee::s04::f_001f75a0__generated,
            bc_start_action_a,
            160,
            &|c, seed| {
                setup(c, seed, 0x001f_75a0, 20, 4);
                c.g[A1][0] = if seed % 10 == 0 {
                    0
                } else {
                    wide(WIDGET, seed)
                };
                c.g[A2][0] = match seed % 5 {
                    0..=2 => 5,
                    3 => 6,
                    _ => 0x1234_0000_0000_0005,
                };
                let selection = (seed / 5) % 4;
                c.bus.write32(
                    WIDGET + WIDGET_DATA,
                    if selection == 3 { u32::MAX } else { selection },
                );
            },
        );
    }

    // Confirm retry/help/cancel; back with missing and wide low-ffff frame;
    // null widget/unknown message; callback mutation, live screen/engine/depth
    // reloads and every early unwind prefix.
    #[test]
    fn bc_fail_action_boundary() {
        boundary(
            ee::s04::f_001f7800__generated,
            bc_fail_action_a,
            160,
            &|c, seed| {
                setup(c, seed, 0x001f_7800, 20, 6);
                c.g[A1][0] = if seed % 10 == 0 {
                    0
                } else {
                    wide(WIDGET, seed)
                };
                c.g[A2][0] = match seed % 5 {
                    0..=2 => 5,
                    3 => 6,
                    _ => 0x1234_0000_0000_0005,
                };
                let selection = (seed / 5) % 4;
                c.bus.write32(
                    WIDGET + WIDGET_DATA,
                    if selection == 3 { u32::MAX } else { selection },
                );
            },
        );
    }

    macro_rules! dtor_boundary {
        ($test:ident, $old:ident, $adapter:ident, $entry:expr) => {
            #[test]
            fn $test() {
                boundary(ee::s05::$old, $adapter, 32, &|c, seed| {
                    setup(c, seed, $entry, 4, 1);
                    c.g[A1][0] = [0, 1, 2, u64::MAX][(seed % 4) as usize];
                });
            }
        };
    }

    // The real installed UIState destructor consumes a1 flags and forwards a3
    // into screen destructors. Neither is silently converted to a unary call.
    dtor_boundary!(
        enter_lodge_dtor_boundary,
        f_00220eb8__generated,
        enter_lodge_dtor_a,
        0x0022_0eb8
    );

    value_pair!(
        old_enter_ctor,
        new_enter_ctor,
        s05,
        f_00220ee0__generated,
        enter_lodge_ctor_a
    );

    fn ctor_setup(c: &mut Cpu, seed: u32, entry: u32, calls: u32) {
        setup(c, seed, entry, 4, calls);
        c.g[A1][0] = wide(UI_ENGINE, seed ^ 1);
        c.g[A2][0] = wide(0x8000_0000 | seed, seed);
    }

    // Full this/engine/id values and result; base callback changes default chat
    // before its read; derived stores precede the event-pop callback.
    #[test]
    fn enter_lodge_ctor_boundary() {
        boundary(old_enter_ctor, new_enter_ctor, 32, &|c, seed| {
            ctor_setup(c, seed, 0x0022_0ee0, 1);
        });
    }

    value_pair!(
        old_start_ctor,
        new_start_ctor,
        s05,
        f_00220f48__generated,
        bc_start_ctor_a
    );

    #[test]
    fn bc_start_ctor_boundary() {
        boundary(old_start_ctor, new_start_ctor, 32, &|c, seed| {
            ctor_setup(c, seed, 0x0022_0f48, 1);
        });
    }

    value_pair!(
        old_start_ctor2,
        new_start_ctor2,
        s05,
        f_00220fa8__generated,
        bc_start_ctor_with_engine_a
    );

    #[test]
    fn bc_start_ctor_with_engine_boundary() {
        boundary(old_start_ctor2, new_start_ctor2, 40, &|c, seed| {
            ctor_setup(c, seed, 0x0022_0fa8, 2);
        });
    }

    dtor_boundary!(
        bc_start_dtor_boundary,
        f_00221018__generated,
        bc_start_dtor_a,
        0x0022_1018
    );

    value_pair!(
        old_fail_ctor,
        new_fail_ctor,
        s05,
        f_00221040__generated,
        bc_fail_ctor_a
    );

    #[test]
    fn bc_fail_ctor_boundary() {
        boundary(old_fail_ctor, new_fail_ctor, 32, &|c, seed| {
            ctor_setup(c, seed, 0x0022_1040, 1);
        });
    }

    value_pair!(
        old_fail_ctor2,
        new_fail_ctor2,
        s05,
        f_002210a0__generated,
        bc_fail_ctor_with_engine_a
    );

    #[test]
    fn bc_fail_ctor_with_engine_boundary() {
        boundary(old_fail_ctor2, new_fail_ctor2, 40, &|c, seed| {
            ctor_setup(c, seed, 0x0022_10a0, 2);
        });
    }

    dtor_boundary!(
        bc_fail_dtor_boundary,
        f_00221110__generated,
        bc_fail_dtor_a,
        0x0022_1110
    );
    dtor_boundary!(
        top_times_dtor_boundary,
        f_00221138__generated,
        top_times_dtor_a,
        0x0022_1138
    );

    value_pair!(
        old_top_ctor,
        new_top_ctor,
        s05,
        f_00221160__generated,
        top_times_ctor_a
    );

    #[test]
    fn top_times_ctor_boundary() {
        boundary(old_top_ctor, new_top_ctor, 32, &|c, seed| {
            ctor_setup(c, seed, 0x0022_1160, 1);
        });
    }

    // Null/unknown/wide action, confirm quit/close/other and back; the done flag
    // can alias the next APP_GAME or widget-data read, so load/store order matters.
    #[test]
    fn enter_lodge_action_boundary() {
        boundary(
            ee::s04::f_001f72e0__generated,
            enter_lodge_action_a,
            128,
            &|c, seed| {
                setup(c, seed, 0x001f_72e0, 16, 1);
                c.g[A1][0] = if seed % 8 == 0 { 0 } else { wide(WIDGET, seed) };
                c.g[A2][0] = match seed % 4 {
                    0 | 1 => 5,
                    2 => 6,
                    _ => 0x1234_0000_0000_0005,
                };
                c.bus.write32(WIDGET + WIDGET_DATA, (seed / 4) % 4);
                if seed % 16 == 13 {
                    c.bus
                        .write32(GAME + GAME_OVERLAY, WIDGET + WIDGET_DATA - OVERLAY_DONE);
                } else if seed % 32 == 1 {
                    c.bus
                        .write32(GAME + GAME_OVERLAY, APPLICATION + APP_GAME - OVERLAY_DONE);
                }
            },
        );
    }
}
