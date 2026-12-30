//! Overlay construction and the UI update/menu/list boundaries used by FE states.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;

const VTABLE: u32 = 8;
const OVERLAY_PDA: u32 = 0x54;
const APP_GAME: u32 = 0x84;
const ENGINE_STATES: u32 = 0x18;
const APP_GLOBAL: i32 = -0x848;
const HASH: u32 = 0x0031_7670;
#[cfg(test)]
const GAME_ENGINE: u32 = 0x48;
const STATE_FLAGS: u32 = 0x1c;
const STATE_NAME: u32 = 0x0c;
const OVERLAY_ID: u32 = 0x98;
const OVERLAY_TRANSITION: u32 = 0x48;
const OVERLAY_ALLOW_PAUSE: u32 = 0x4c;
const OVERLAY_CHAT: u32 = 0x58;
const OVERLAY_DIALOG: u32 = 0x9c;
const OVERLAY_CAN_CONTINUE: u32 = 0xa0;
const OVERLAY_THREAD: u32 = 0xc4;
const EMPTY_CHAT: u32 = 0x004a_2088;
const OVERLAY_NAME: u64 = 0x0047_1a30;
const FINISH_NAME: u64 = 0x0046_e340;
const ALLOCATE: u32 = 0x0031_7d70;
const STATE_CTOR: u32 = 0x0039_e2a0;
const SAVE_REPLAY_CTOR: u32 = 0x001f_dbf0;
const SAVE_RECORDS_CTOR: u32 = 0x001f_e968;
const MESSAGE_CTOR: u32 = 0x001e_3c00;
const PROFILE_CTOR: u32 = 0x0021_1088;
const AUTOSAVE_CTOR: u32 = 0x0021_2138;
const CHALLENGE_START_DATA: u32 = 0x001f_7548;
const CHALLENGE_FAIL_DATA: u32 = 0x001f_7738;
const EVENT_SELECT_CTOR: u32 = 0x0020_06b8;
const SWITCH_STATE: u32 = 0x0039_f320;
const ENGINE_INPUT: u32 = 0x0c;
const INPUT_POLL_SLOT: u32 = 0x170;
const UPDATE_STATES: u32 = 0x0039_f100;
const OBJECT_FLAGS: u32 = 0x14;
const OBJECT_SCREEN: u32 = 0x5c;
const SCREEN_OWNER: u32 = 0xd0;
const MENU_ITEMS: u32 = 0x74;
const MENU_SELECTION: u32 = 0x95;
const MENU_VISIBLE_ROWS: u32 = 0x97;
const MENU_TOP: u32 = 0x98;
const MENU_PENDING_SELECTION: u32 = 0xa4;
const WIDGET_NOTIFY_SLOT: u32 = 0xa0;
const LIST_GET_AT: u32 = 0x0039_7870;
const SET_CURRENT_ITEM: u32 = 0x0039_ad38;
const STATE_INIT_SLOT: u32 = 0x20;
const BACKGROUND_STATES: u32 = 0x1c;
const LIST_PUSH_BACK: u32 = 0x0039_7910;
const LIST_VTABLE: u32 = 0x18;
const LIST_END: u32 = 0x0c;
const LIST_TABLE: u64 = 0x0049_4c98;
const NODE_TABLE: u64 = 0x0049_4cc0;
const LIST_DELETE_ALL: u32 = 0x0039_7948;
const NODE_DTOR: u32 = 0x003a_4868;
const DELETE: u32 = 0x0031_7e50;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

// Unclosed legacy edges may still depend on the preceding callee's live lanes.
fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// Only concrete owners with a proved fixed contract use this bridge.
fn call_fixed(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    for index in arguments.len()..4 {
        c.g[A0 + index][0] = 0;
    }
    call(c, target, arguments)
}

fn virtual_target(c: &mut Cpu, object: u64, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, VTABLE));
    let delta = c.lh(field(table, slot));
    let target = c.lw(field(table, slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

fn overlay_layout(kind: u64) -> Option<(u32, u32)> {
    Some(match kind {
        1 => (0x114, 0x0047_3098),
        2 => (0x114, 0x0047_2fc0),
        3 => (0x114, 0x0047_2ee8),
        4 => (0x114, 0x0047_2e10),
        5 => (0x114, 0x0047_2d38),
        6 => (0x114, 0x0047_2c60),
        7 => (0x9c, 0x0047_2b88),
        8 => (0x9c, 0x0047_2850),
        9 => (0x9c, 0x0047_2778),
        10 => (0x9c, 0x0047_4088),
        11 => (0xa0, 0x0047_3fb0),
        12 => (0xa4, 0x0047_3e00),
        13 => (0xa4, 0x0047_3d28),
        14 => (0x9c, 0x0047_4b80),
        15 => (0xa4, 0x0047_34d0),
        16 => (0xa0, 0x0047_2108),
        17 => (0xb8, 0x0047_4aa8),
        18 | 19 => (0x274, 0),
        20 => (0x9c, 0x0047_25c8),
        21 => (0x9c, 0x0047_26a0),
        22 => (0x9c, 0x0047_3ed8),
        23 => (0xa0, 0x0047_49d0),
        24 => (0xa0, 0x0047_48f8),
        25 => (0xa0, 0x0047_4820),
        26 => (0xa0, 0x0047_4748),
        27 => (0xa0, 0x0047_4670),
        28 => (0xa0, 0x0047_4598),
        29 => (0xa0, 0x0047_3688),
        30 => (0xa4, 0x0047_35b0),
        31 => (0x9c, 0x0047_3760),
        32 => (0x1d4, 0x0047_3320),
        33 => (0x390, 0x0047_33f8),
        34 => (0x180, 0),
        35 => (0x9c, 0x0047_3c50),
        36 => (0x27c, 0),
        37 => (0x234, 0),
        38 => (0xa0, 0x0047_44c0),
        39 => (0xa4, 0x0047_2ab0),
        40 => (0xe4, 0x0047_3248),
        _ => return None,
    })
}

fn construct_overlay(
    c: &mut Cpu,
    kind: u64,
    engine: u64,
    size: u32,
    table: u32,
) -> Result<u64, Unwound> {
    let object = call(c, ALLOCATE, &[u64::from(size), OVERLAY_NAME, 0, 0])?;
    let constructor = match kind {
        18 => Some(SAVE_REPLAY_CTOR),
        19 => Some(SAVE_RECORDS_CTOR),
        34 => Some(MESSAGE_CTOR),
        36 => return call(c, PROFILE_CTOR, &[object, engine, kind, 42]),
        37 => Some(AUTOSAVE_CTOR),
        _ => None,
    };
    if let Some(constructor) = constructor {
        return call(c, constructor, &[object, engine, kind]);
    }

    call_fixed(c, STATE_CTOR, &[object, engine])?;
    let chat = c.lhu(EMPTY_CHAT);
    c.sw(field(object, VTABLE), u64::from(table));
    c.sh(field(object, OVERLAY_CHAT), chat);
    c.sw(field(object, OVERLAY_ID), kind);
    for offset in [OVERLAY_TRANSITION, OVERLAY_ALLOW_PAUSE, OVERLAY_PDA] {
        c.sw(field(object, offset), 0);
    }
    match kind {
        1..=6 => c.sw(field(object, OVERLAY_THREAD), 0),
        12 | 13 => {
            c.sw(field(object, OVERLAY_CAN_CONTINUE), 1);
            let hash = call_fixed(c, HASH, &[FINISH_NAME])?;
            c.sw(field(object, STATE_NAME), hash);
        }
        23..=28 => c.sw(field(object, OVERLAY_DIALOG), kind - 23),
        29 | 30 => {
            let target = if kind == 29 {
                CHALLENGE_START_DATA
            } else {
                CHALLENGE_FAIL_DATA
            };
            call(c, target, &[object, chat])?;
        }
        33 => {
            call(
                c,
                EVENT_SELECT_CTOR,
                &[sx(field(object, OVERLAY_DIALOG)), chat],
            )?;
        }
        38 => c.sw(field(object, OVERLAY_DIALOG), 6),
        39 => {
            c.sw(field(object, OVERLAY_CAN_CONTINUE), 1);
            c.sw(field(object, OVERLAY_DIALOG), 0);
        }
        _ => {}
    }
    // Kind 32's eight empty inline constructors have no observable work.
    Ok(object)
}

pub fn game_ui_open_screen(c: &mut Cpu, kind: u64, globals: u32) -> Flow {
    let app = c.lw(globals.wrapping_add_signed(APP_GLOBAL));
    let game = c.lw(field(app, APP_GAME));
    let engine = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ui_engine));
    let state = match overlay_layout(kind) {
        Some((size, table)) => construct_overlay(c, kind, engine, size, table)?,
        // The original explicitly initializes its result to null and still
        // performs the final flag update/switch for an unknown overlay id.
        None => 0,
    };
    let flags = c.lw(field(state, STATE_FLAGS));
    c.sw(field(state, STATE_FLAGS), (flags & !0x3f00) | 0x100);
    call(
        c,
        SWITCH_STATE,
        &[sx(field(engine, ENGINE_STATES)), state, 0, 0, state],
    )?;
    Ok(())
}

fn open_screen_adapter(c: &mut Cpu) {
    let (kind, globals, ra) = (abi::arg64(c, 0), c.g[GP][0] as u32, c.g[RA][0]);
    if game_ui_open_screen(c, kind, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn ui_engine_update(c: &mut Cpu, engine: u64) -> Flow {
    let input = c.lw(field(engine, ENGINE_INPUT));
    let (adjusted, target) = virtual_target(c, input, INPUT_POLL_SLOT);
    call(c, target, &[adjusted, input])?;
    call(c, UPDATE_STATES, &[sx(field(engine, ENGINE_STATES))])?;
    Ok(())
}

fn engine_update_adapter(c: &mut Cpu) {
    let (engine, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    if ui_engine_update(c, engine).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn notify_menu(c: &mut Cpu, screen: u64, menu: u64, event: u64, row: u8) -> Flow {
    let owner = c.lw(field(screen, SCREEN_OWNER));
    let (adjusted, target) = virtual_target(c, owner, WIDGET_NOTIFY_SLOT);
    call(c, target, &[adjusted, menu, event, u64::from(row), owner])?;
    Ok(())
}

/// Held prototype: the outgoing list/current-item argument closure is incomplete.
pub fn ui_menu_set_selection(c: &mut Cpu, menu: u64, selection: u8) -> Flow {
    let screen = if c.lw(field(menu, OBJECT_FLAGS)) & 0x10 != 0 {
        let screen = c.lw(field(menu, OBJECT_SCREEN));
        let owner = c.lw(field(screen, SCREEN_OWNER));
        (c.lw(field(owner, STATE_FLAGS)) & 0x20 != 0).then_some(screen)
    } else {
        None
    };
    let Some(screen) = screen else {
        c.sb(field(menu, MENU_PENDING_SELECTION), u64::from(selection));
        return Ok(());
    };
    let top = c.lbu(field(menu, MENU_TOP)) as u8;
    let visible = c.lbu(field(menu, MENU_VISIBLE_ROWS)) as u8;
    c.sb(field(menu, MENU_SELECTION), u64::from(selection));
    let notification = if u32::from(selection) >= u32::from(top) + u32::from(visible) {
        Some((3, selection.wrapping_sub(visible).wrapping_add(1)))
    } else if selection < top {
        Some((2, selection))
    } else {
        None
    };
    if let Some((event, new_top)) = notification {
        c.sb(field(menu, MENU_TOP), u64::from(new_top));
        notify_menu(c, screen, menu, event, new_top)?;
        let screen = c.lw(field(menu, OBJECT_SCREEN));
        let new_top = c.lbu(field(menu, MENU_TOP)) as u8;
        notify_menu(c, screen, menu, 4, new_top)?;
    }
    let top = c.lbu(field(menu, MENU_TOP)) as u32;
    let index = sx(u32::from(selection).wrapping_sub(top));
    let item = call_fixed(c, LIST_GET_AT, &[sx(field(menu, MENU_ITEMS)), index])?;
    call(c, SET_CURRENT_ITEM, &[menu, item, 1])?;
    Ok(())
}

#[cfg(test)]
fn selection_adapter(c: &mut Cpu) {
    let (menu, selection, ra) = (abi::arg64(c, 0), abi::arg64(c, 1) as u8, c.g[RA][0]);
    if ui_menu_set_selection(c, menu, selection).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn ui_state_mgr_add_background_state(c: &mut Cpu, manager: u64, state: u64) -> Flow {
    let flags = c.lw(field(state, STATE_FLAGS));
    let table = c.lw(field(state, VTABLE));
    c.sw(field(state, STATE_FLAGS), flags | 0x60);
    let delta = c.lh(field(table, STATE_INIT_SLOT));
    let target = c.lw(field(table, STATE_INIT_SLOT + 4)) as u32;
    call_fixed(c, target, &[sx((state as u32).wrapping_add(delta as u32))])?;
    call_fixed(
        c,
        LIST_PUSH_BACK,
        &[sx(field(manager, BACKGROUND_STATES)), state],
    )?;
    Ok(())
}

fn background_adapter(c: &mut Cpu) {
    let (manager, state, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if ui_state_mgr_add_background_state(c, manager, state).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// Held prototype: DeleteAll's omitted argument lanes are not closed.
pub fn ui_list_dtor(c: &mut Cpu, list: u64, flags: u64) -> Flow {
    c.sw(field(list, LIST_VTABLE), LIST_TABLE);
    call_fixed(c, LIST_DELETE_ALL, &[list])?;
    c.sw(field(list, LIST_END + VTABLE), NODE_TABLE);
    call(c, NODE_DTOR, &[sx(field(list, LIST_END))])?;
    c.sw(field(list, VTABLE), NODE_TABLE);
    call(c, NODE_DTOR, &[list])?;
    if flags & 1 != 0 {
        call(c, DELETE, &[list])?;
    }
    Ok(())
}

#[cfg(test)]
fn list_dtor_adapter(c: &mut Cpu) {
    let (list, flags, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if ui_list_dtor(c, list, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// GameUI_OpenScreen called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_open_screen_adapter(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0020ab50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(open_screen_adapter)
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
        let (kind, globals, ra) = (ssx3_ee_rt::cpu::sx(x0), c.g[GP][0] as u32, c.g[RA][0]);
        if game_ui_open_screen(c, kind, globals).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UIEngine_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_engine_update_adapter(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00398038;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(engine_update_adapter)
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
        let (engine, ra) = (ssx3_ee_rt::cpu::sx(x0), c.g[RA][0]);
        if ui_engine_update(c, engine).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UIStateMgr_AddBackgroundState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_background_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0039f238;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(background_adapter)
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
        let (manager, state, ra) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1), c.g[RA][0]);
        if ui_state_mgr_add_background_state(c, manager, state).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    // Old overlay shutdown stays installed until its ClosePDA contract is proved.
    // Menu selection and list destruction retain legacy owners while ABI holds remain.
    (0x0020_ab50, open_screen_adapter, "GameUI_OpenScreen"),
    (0x0039_8038, engine_update_adapter, "UIEngine_Update"),
    (
        0x0039_f238,
        background_adapter,
        "UIStateMgr_AddBackgroundState",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use fakes::{fall_back, fall_back_from, hook};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f1a0;
    const MAGIC: u32 = 0x6e13_000b;
    const BASE: u32 = DATA + 0x340000;
    const COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const MUTATE: u32 = BASE + 8;
    const PRESERVE: u32 = BASE + 12;
    const OUTCOME: u32 = BASE + 16;
    const OUTCOME_PC: u32 = BASE + 20;
    const RESULT: u32 = BASE + 24;
    const ANSWER: u32 = BASE + 32;
    const ALLOCATION: u32 = BASE + 40;
    const CONSTRUCTED: u32 = BASE + 48;
    const SELF: u32 = BASE + 0x1000;
    const APP: u32 = BASE + 0x2000;
    const GAME: u32 = BASE + 0x3000;
    const ENGINE: u32 = BASE + 0x4000;
    const ENGINE_TWO: u32 = BASE + 0x5000;
    const STATE: u32 = BASE + 0x6000;
    const TABLE: u32 = BASE + 0x7000;
    const TABLE_TWO: u32 = BASE + 0x8000;
    const ITEM: u32 = BASE + 0x9000;
    const JOURNAL: u32 = BASE + 0x10000;
    const STATE_ENGINE: u32 = 0x10;
    const POLL_INPUT: u32 = 0x0018_04b8;
    const POLL_BASE: u32 = 0x001e_12a8;
    const INPUT_TABLE: u32 = 0x0046_d1d0;
    const BASE_INPUT_TABLE: u32 = 0x0046_dba8;
    const MENU_NOTIFY: u32 = 0x0019_6b08;
    const AUDIO_OPTIONS_TABLE: u32 = 0x0046_9448;
    const STATE_INIT: u32 = 0x003a_5aa8;
    const TITLE_INIT: u32 = 0x0019_4778;
    const TITLE_TABLE: u32 = 0x0046_bab8;
    const BASE_STATE_TABLE: u32 = 0x0049_46c8;
    const CHILD_DTOR: u32 = 0x0039_e390;
    const LIST_RESET: u32 = 0x0039_7930;
    const NODE_PREV: u32 = 0;
    const NODE_NEXT: u32 = 4;
    const ARGUMENTS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | (u64::from([0, 0x8123_4567, u32::MAX][seed as usize % 3]) << 32)
    }

    fn record(c: &mut Cpu, target: u32, lanes: &[usize]) -> u32 {
        let index = c.bus.read32(COUNT);
        assert!(index < 512, "bounded menu/UI fixture");
        c.bus.write32(COUNT, index + 1);
        let at = JOURNAL + index * 0x80;
        c.bus.write32(at, target);
        for (i, &lane) in lanes.iter().enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, c.g[lane][0]);
        }
        index
    }

    fn finish_callback(c: &mut Cpu, target: u32, index: u32, answer: u64) {
        let arguments = ARGUMENTS.map(|reg| c.g[reg][0]);
        let floats = [c.f[12], c.f[13], c.f[14], c.f[15]];
        // The base-slot stubs have no input reads. Other entries
        // retain their actual consumed lanes, including the sparse ones.
        let arity = match target {
            STATE_INIT | POLL_BASE => 0,
            HASH | CHALLENGE_START_DATA | CHALLENGE_FAIL_DATA | EVENT_SELECT_CTOR | POLL_INPUT
            | UPDATE_STATES | TITLE_INIT | DELETE => 1,
            STATE_CTOR | LIST_GET_AT | LIST_PUSH_BACK | CHILD_DTOR => 2,
            SAVE_REPLAY_CTOR | SAVE_RECORDS_CTOR | MESSAGE_CTOR | AUTOSAVE_CTOR
            | SET_CURRENT_ITEM => 3,
            ALLOCATE | PROFILE_CTOR | SWITCH_STATE | MENU_NOTIFY => 4,
            _ => panic!("missing concrete callback contract {target:#x}"),
        };
        for lane in arity..4 {
            c.g[A0 + lane][0] = 0;
        }
        if target == MENU_NOTIFY {
            c.g[A1][0] = 0;
        }
        fakes::fake_call(c, target);
        if c.bus.read32(PRESERVE) != 0 {
            for (reg, argument) in ARGUMENTS.into_iter().zip(arguments) {
                c.g[reg][0] = argument;
            }
            c.f[12..16].copy_from_slice(&floats);
        } else {
            for (i, reg) in ARGUMENTS.into_iter().enumerate() {
                c.g[reg][0] = fakes::mix(u64::from(target) ^ u64::from(index) << 32 ^ i as u64);
            }
            for i in 0..4 {
                c.f[12 + i] =
                    fakes::mix(u64::from(target) ^ u64::from(index) << 24 ^ i as u64) as u32;
            }
        }
        c.g[V0][0] = answer;
        if c.bus.read32(UNWIND_AT) == index {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    macro_rules! fake {
        ($name:ident, $old:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    fake!(hash, ssx3_game_base::difftest::fakes::deleted_body, |c| {
        let index = record(c, HASH, &[A0]);
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write32(SELF + STATE_ENGINE, ENGINE);
        }
        finish_callback(c, HASH, index, 0x8765_4321_9876_5432);
    });

    fake!(
        allocate,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, ALLOCATE, &[A0, A1, A2, A3]);
            let answer = c.bus.read64(ALLOCATION);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(GAME + GAME_ENGINE, ENGINE_TWO);
                c.bus.write16(EMPTY_CHAT, 0x81ab);
            }
            finish_callback(c, ALLOCATE, index, answer);
        }
    );

    fn constructor(c: &mut Cpu, target: u32, lanes: &[usize]) {
        let index = record(c, target, lanes);
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write16(EMPTY_CHAT, 0x9abc);
            c.bus.write32(SELF + STATE_FLAGS, 0xfedc_ba98);
        }
        let answer = c.bus.read64(CONSTRUCTED);
        finish_callback(c, target, index, answer);
    }

    fake!(
        state_ctor,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            constructor(c, STATE_CTOR, &[A0, A1]);
        }
    );
    fake!(
        save_replay,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            constructor(c, SAVE_REPLAY_CTOR, &[A0, A1, A2]);
        }
    );
    fake!(
        save_records,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            constructor(c, SAVE_RECORDS_CTOR, &[A0, A1, A2]);
        }
    );
    fake!(
        message,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            constructor(c, MESSAGE_CTOR, &[A0, A1, A2]);
        }
    );
    fake!(
        profile,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            constructor(c, PROFILE_CTOR, &[A0, A1, A2, A3]);
        }
    );
    fake!(
        autosave,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            constructor(c, AUTOSAVE_CTOR, &[A0, A1, A2]);
        }
    );

    fn initialized_overlay(c: &mut Cpu, target: u32) {
        let index = record(c, target, &[A0]);
        let object = if target == EVENT_SELECT_CTOR {
            (c.g[A0][0] as u32).wrapping_sub(OVERLAY_DIALOG)
        } else {
            c.g[A0][0] as u32
        };
        let at = JOURNAL + index * 0x80 + 0x30;
        for (i, offset) in [
            VTABLE,
            STATE_NAME,
            STATE_FLAGS,
            OVERLAY_ID,
            OVERLAY_CHAT,
            OVERLAY_TRANSITION,
            OVERLAY_ALLOW_PAUSE,
            OVERLAY_PDA,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(object.wrapping_add(offset));
            c.bus.write32(at + i as u32 * 4, value);
        }
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write32(object + STATE_FLAGS, 0x8123_4567);
        }
        finish_callback(c, target, index, 0x1234_5678_8765_4321);
    }

    fake!(
        start_data,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            initialized_overlay(c, CHALLENGE_START_DATA);
        }
    );
    fake!(
        fail_data,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            initialized_overlay(c, CHALLENGE_FAIL_DATA);
        }
    );
    fake!(
        event_select,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            initialized_overlay(c, EVENT_SELECT_CTOR);
        }
    );
    fake!(
        switch_state,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, SWITCH_STATE, &[A0, A1, A2, A3]);
            let object = c.g[A1][0] as u32;
            let at = JOURNAL + index * 0x80 + 0x30;
            for (i, offset) in [
                VTABLE,
                STATE_NAME,
                STATE_FLAGS,
                OVERLAY_ID,
                OVERLAY_CHAT,
                OVERLAY_DIALOG,
                OVERLAY_CAN_CONTINUE,
                OVERLAY_THREAD,
            ]
            .into_iter()
            .enumerate()
            {
                let value = c.bus.read32(object.wrapping_add(offset));
                c.bus.write32(at + i as u32 * 4, value);
            }
            finish_callback(c, SWITCH_STATE, index, 0);
        }
    );

    fn input_poll(c: &mut Cpu, target: u32) {
        let index = record(c, target, if target == POLL_BASE { &[] } else { &[A0] });
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write32(SELF + ENGINE_INPUT, ENGINE_TWO);
            c.bus.write32(SELF + ENGINE_STATES, 0x8765_4321);
            c.bus.write32(ENGINE + VTABLE, TABLE_TWO);
        }
        finish_callback(c, target, index, 0x8000_0000_0000_0000);
    }

    fake!(
        poll_input,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            input_poll(c, POLL_INPUT);
        }
    );
    fake!(
        poll_base,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            input_poll(c, POLL_BASE);
        }
    );
    fake!(
        update_states,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, UPDATE_STATES, &[A0]);
            let manager_word = c.bus.read32(c.g[A0][0] as u32);
            c.bus.write32(JOURNAL + index * 0x80 + 0x30, manager_word);
            finish_callback(c, UPDATE_STATES, index, 0);
        }
    );

    fn menu_snapshot(c: &mut Cpu, index: u32) {
        let at = JOURNAL + index * 0x80 + 0x30;
        for (i, offset) in [
            MENU_SELECTION,
            MENU_TOP,
            MENU_VISIBLE_ROWS,
            MENU_PENDING_SELECTION,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read8(SELF + offset);
            c.bus.write8(at + i as u32, value);
        }
    }

    fake!(
        menu_notify,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, MENU_NOTIFY, &[A0, A2, A3]);
            menu_snapshot(c, index);
            if c.bus.read32(MUTATE) != 0 {
                c.bus
                    .write8(SELF + MENU_TOP, if index == 0 { 200 } else { 217 });
                c.bus.write8(SELF + MENU_SELECTION, 199);
                c.bus.write32(SELF + OBJECT_SCREEN, ENGINE_TWO);
                c.bus.write32(ENGINE_TWO + SCREEN_OWNER, APP);
                c.bus.write32(STATE + VTABLE, TABLE_TWO);
                c.bus.write16(TABLE + WIDGET_NOTIFY_SLOT, (-48i16) as u16);
                c.bus.write32(SELF + OBJECT_FLAGS, 0);
            }
            finish_callback(c, MENU_NOTIFY, index, 0x8000_0000_0000_0000);
        }
    );

    fake!(
        list_get_at,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, LIST_GET_AT, &[A0, A1]);
            menu_snapshot(c, index);
            let answer = c.bus.read64(ANSWER);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write8(SELF + MENU_TOP, 251);
            }
            finish_callback(c, LIST_GET_AT, index, answer);
        }
    );

    fake!(
        set_current_item,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, SET_CURRENT_ITEM, &[A0, A1, A2]);
            menu_snapshot(c, index);
            finish_callback(c, SET_CURRENT_ITEM, index, 0);
        }
    );

    fn initialize_state(c: &mut Cpu, target: u32) {
        let index = record(c, target, if target == STATE_INIT { &[] } else { &[A0] });
        let flags = c.bus.read32(STATE + STATE_FLAGS);
        c.bus.write32(JOURNAL + index * 0x80 + 0x30, flags);
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write32(STATE + STATE_FLAGS, 0x8123_4567);
            c.bus.write32(STATE + VTABLE, TABLE_TWO);
            c.bus.write32(SELF + BACKGROUND_STATES, ITEM);
            c.bus.write32(SELF + VTABLE, TABLE_TWO);
        }
        finish_callback(c, target, index, 0);
    }

    fake!(
        state_init,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            initialize_state(c, STATE_INIT);
        }
    );
    fake!(
        title_init,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            initialize_state(c, TITLE_INIT);
        }
    );
    fake!(
        push_back,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, LIST_PUSH_BACK, &[A0, A1]);
            let flags = c.bus.read32(c.g[A1][0] as u32 + STATE_FLAGS);
            let list = c.bus.read32(c.g[A0][0] as u32);
            c.bus.write32(JOURNAL + index * 0x80 + 0x30, flags);
            c.bus.write32(JOURNAL + index * 0x80 + 0x34, list);
            finish_callback(c, LIST_PUSH_BACK, index, 0);
        }
    );

    fn list_snapshot(c: &mut Cpu, index: u32) {
        let at = JOURNAL + index * 0x80 + 0x40;
        for (i, offset) in [
            NODE_PREV,
            NODE_NEXT,
            VTABLE,
            LIST_END,
            LIST_END + NODE_NEXT,
            LIST_END + VTABLE,
            LIST_VTABLE,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(SELF + offset);
            c.bus.write32(at + i as u32 * 4, value);
        }
    }

    fn unwind_real(c: &mut Cpu, index: u32) -> bool {
        if c.bus.read32(UNWIND_AT) == index {
            c.pc = 0xdead_0000 | index << 4;
            true
        } else {
            false
        }
    }

    fn native_list(c: &mut Cpu, target: u32) {
        let implementation = ssx3_game_util::list::TYPED
            .iter()
            .find_map(|&(address, implementation, _)| (address == target).then_some(implementation))
            .expect("installed native UIList owner");
        implementation(c);
    }

    fake!(
        delete_all,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, LIST_DELETE_ALL, &[A0]);
            list_snapshot(c, index);
            if !unwind_real(c, index) {
                native_list(c, LIST_DELETE_ALL);
            }
        }
    );

    fake!(
        node_dtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, NODE_DTOR, &[A0]);
            list_snapshot(c, index);
            if !unwind_real(c, index) {
                // The node dtor's port (the slot's body before the hook): both sides run
                // no generated callee, so the typed side replays without the oracle.
                fall_back_from(c, node_dtor);
            }
        }
    );

    fake!(
        list_reset,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            native_list(c, LIST_RESET);
        }
    );
    fake!(unlink, ssx3_game_base::difftest::fakes::deleted_body, |c| {
        fall_back_from(c, unlink);
    });

    fake!(
        child_dtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let index = record(c, CHILD_DTOR, &[A0, A1]);
            list_snapshot(c, index);
            let object = c.g[A0][0] as u32;
            let previous = c.bus.read32(object + NODE_PREV);
            let next = c.bus.read32(object + NODE_NEXT);
            c.bus.write32(previous + NODE_NEXT, next);
            c.bus.write32(next + NODE_PREV, previous);
            c.bus.write32(object + NODE_PREV, object);
            c.bus.write32(object + NODE_NEXT, object);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(SELF + LIST_VTABLE, 0x8123_4567);
                c.bus.write32(SELF + LIST_END + VTABLE, 0x8765_4321);
            }
            finish_callback(c, CHILD_DTOR, index, 0);
        }
    );

    fake!(delete, ssx3_game_base::difftest::fakes::deleted_body, |c| {
        let index = record(c, DELETE, &[A0]);
        list_snapshot(c, index);
        finish_callback(c, DELETE, index, 0);
    });

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        for word in [COUNT, MUTATE, OUTCOME, OUTCOME_PC] {
            c.bus.write32(word, 0);
        }
        c.bus.write64(RESULT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(PRESERVE, seed / 16 % 2);
        c.g[A0][0] = wide(seed, SELF);
        for (i, lane) in [A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[lane][0] = wide(seed + i as u32, 0x8765_4321 ^ i as u32);
        }
    }

    fn run_void(c: &mut Cpu, implementation: GuestFn) {
        let ra = c.g[RA][0] as u32;
        implementation(c);
        c.bus.write32(OUTCOME, u32::from(c.pc == ra) + 1);
        if c.pc != ra {
            c.bus.write32(OUTCOME_PC, c.pc);
        }
    }

    fn new_open_screen(c: &mut Cpu) {
        run_void(c, open_screen_adapter);
    }

    #[test]
    fn game_ui_open_screen_boundary() {
        // All forty ids, null/invalid/wide ids, noncanonical whole pointer
        // returns and distinct constructor returns. Engine captured before
        // allocation; chat/flags live after callbacks; every unwind point.
        fakes::boundary(new_open_screen, 448, &|c, seed| {
            setup(c, seed, 0x0020_ab50);
            macro_rules! install {
                ($slot:path, $callback:ident) => {
                    hook(ssx3_game_base::ports::named(stringify!($slot)), $callback);
                };
            }
            install!(ee::s10::OVERRIDE_00317D70, allocate);
            install!(ee::s13::OVERRIDE_0039E2A0, state_ctor);
            install!(ee::s10::OVERRIDE_00317670, hash);
            install!(ee::s05::OVERRIDE_001FDBF0, save_replay);
            install!(ee::s05::OVERRIDE_001FE968, save_records);
            install!(ee::s04::OVERRIDE_001E3C00, message);
            install!(ee::s05::OVERRIDE_00211088, profile);
            install!(ee::s05::OVERRIDE_00212138, autosave);
            install!(ee::s04::OVERRIDE_001F7548, start_data);
            install!(ee::s04::OVERRIDE_001F7738, fail_data);
            install!(ee::s05::OVERRIDE_002006B8, event_select);
            install!(ee::s13::OVERRIDE_0039F320, switch_state);
            let case = seed % 64;
            c.g[A0][0] = match case {
                0..=40 => u64::from(case),
                41 => u64::MAX,
                42 => 0x8000_0000_0000_0001,
                43 => 0xffff_ffff_0000_0024,
                _ => u64::from(case),
            };
            let globals = c.g[GP][0] as u32;
            c.bus.write32(globals.wrapping_add_signed(APP_GLOBAL), APP);
            c.bus.write32(APP + APP_GAME, GAME);
            c.bus.write32(GAME + GAME_ENGINE, ENGINE);
            c.bus.write16(EMPTY_CHAT, 0x82cd);
            c.bus.write32(STATE_FLAGS, 0x8123_4567);
            c.bus.write32(SELF + STATE_FLAGS, 0xfedc_ba98);
            c.bus.write32(ITEM + STATE_FLAGS, 0x89ab_cdef);
            c.bus.write64(ALLOCATION, wide(seed / 3, SELF));
            c.bus.write64(CONSTRUCTED, wide(seed / 5, ITEM));
            let variant = seed / 64;
            c.bus.write32(PRESERVE, u32::from(variant != 1));
            c.bus.write32(MUTATE, u32::from(variant == 2));
            c.bus
                .write32(UNWIND_AT, if variant >= 3 { variant - 3 } else { u32::MAX });
        });
    }

    fn new_engine_update(c: &mut Cpu) {
        run_void(c, engine_update_adapter);
    }

    #[test]
    fn ui_engine_update_boundary() {
        // Both actual slot-46 implementations, positive/negative deltas,
        // wide engine values, preserving/clobbering input callbacks, live
        // manager mutation, and unwind from either call.
        fakes::boundary(new_engine_update, 96, &|c, seed| {
            setup(c, seed, 0x0039_8038);
            hook(0x0018_04b8, poll_input);
            hook(0x001e_12a8, poll_base);
            hook(0x0039_f100, update_states);
            // The two real input tables' poll slots, as the shipped tables have them.
            for (table, target) in [(INPUT_TABLE, POLL_INPUT), (BASE_INPUT_TABLE, POLL_BASE)] {
                crate::slot(c, table, INPUT_POLL_SLOT, target, 0);
            }
            let target = if seed & 1 == 0 { POLL_INPUT } else { POLL_BASE };
            c.bus.write32(SELF + ENGINE_INPUT, ENGINE);
            c.bus.write32(SELF + ENGINE_STATES, 0x1234_5678);
            c.bus.write32(ENGINE + VTABLE, TABLE);
            c.bus.write16(
                TABLE + INPUT_POLL_SLOT,
                [0i16, -32, 16][seed as usize % 3] as u16,
            );
            c.bus.write32(TABLE + INPUT_POLL_SLOT + 4, target);
            c.bus.write32(MUTATE, (seed / 2) & 1);
            c.bus.write32(PRESERVE, (seed / 4) & 1);
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 1][seed as usize / 8 % 3]);
        });
    }

    fn new_selection(c: &mut Cpu) {
        run_void(c, selection_adapter);
    }

    #[test]
    fn ui_menu_set_selection_boundary() {
        // Deferred selection (both gates), in-window, above and below;
        // zero/255 visible rows, sums above 255 and byte-wrapped top.
        // Nonzero wide entry a3 is dead: every path that reads a3 first
        // loads screen into it. Actual audio-options notify consumes a3.
        // Notify changes screen/owner/delta/top, GetAt changes top, and
        // every callback can preserve, clobber or unwind.
        fakes::boundary_mapped(
            new_selection,
            256,
            &|c, seed| {
                setup(c, seed, 0x0039_b960);
                hook(0x0019_6b08, menu_notify);
                hook(0x0039_7870, list_get_at);
                hook(0x0039_ad38, set_current_item);
                // The audio-options table's notify slot, as the shipped table has it.
                crate::slot(c, AUDIO_OPTIONS_TABLE, WIDGET_NOTIFY_SLOT, MENU_NOTIFY, 0);
                let case = seed % 16;
                let (selection, top, visible) = [
                    (9u8, 3u8, 5u8),
                    (9, 3, 5),
                    (3, 3, 5),
                    (7, 3, 5),
                    (2, 3, 5),
                    (8, 3, 5),
                    (255, 0, 0),
                    (0, 0, 0),
                    (255, 250, 10),
                    (255, 0, 255),
                    (0, 255, 0),
                    (250, 255, 255),
                    (0, 0, 1),
                    (1, 0, 1),
                    (127, 128, 1),
                    (254, 250, 3),
                ][case as usize];
                c.g[A1][0] = wide(seed / 3, 0x8123_4500 | u32::from(selection));
                c.bus
                    .write32(SELF + OBJECT_FLAGS, if case == 0 { 0 } else { 0x10 });
                c.bus.write32(SELF + OBJECT_SCREEN, ENGINE);
                c.bus.write32(ENGINE + SCREEN_OWNER, STATE);
                c.bus.write32(ENGINE_TWO + SCREEN_OWNER, APP);
                c.bus
                    .write32(STATE + STATE_FLAGS, if case == 1 { 0 } else { 0x20 });
                c.bus.write32(STATE + VTABLE, TABLE);
                c.bus.write32(APP + VTABLE, TABLE_TWO);
                for (table, delta) in [(TABLE, -16i16), (TABLE_TWO, 32i16)] {
                    c.bus.write16(table + WIDGET_NOTIFY_SLOT, delta as u16);
                    c.bus.write32(table + WIDGET_NOTIFY_SLOT + 4, MENU_NOTIFY);
                }
                c.bus.write8(SELF + MENU_SELECTION, 88);
                c.bus.write8(SELF + MENU_PENDING_SELECTION, 99);
                c.bus.write8(SELF + MENU_TOP, top);
                c.bus.write8(SELF + MENU_VISIBLE_ROWS, visible);
                c.bus.write64(ANSWER, wide(seed / 5, ITEM));
                let variant = seed / 16;
                c.bus.write32(MUTATE, variant & 1);
                c.bus.write32(PRESERVE, (variant / 2) & 1);
                c.bus
                    .write32(UNWIND_AT, [u32::MAX, 0, 1, 2, 3][variant as usize / 2 % 5]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_background(c: &mut Cpu) {
        run_void(c, background_adapter);
    }

    #[test]
    fn ui_state_mgr_add_background_state_boundary() {
        // Actual base/title Init slots; wide state/manager, sign-bit flags,
        // signed this adjustments; Init mutates flags/table/list, preserves
        // or clobbers lanes; unwind before and during insertion.
        fakes::boundary(new_background, 96, &|c, seed| {
            setup(c, seed, 0x0039_f238);
            hook(0x003a_5aa8, state_init);
            hook(0x0019_4778, title_init);
            hook(0x0039_7910, push_back);
            // The base and title state tables' Init slots, as the shipped tables have them.
            for (table, target) in [(BASE_STATE_TABLE, STATE_INIT), (TITLE_TABLE, TITLE_INIT)] {
                crate::slot(c, table, STATE_INIT_SLOT, target, 0);
            }
            c.g[A1][0] = wide(seed / 3, STATE);
            c.bus.write32(STATE + VTABLE, TABLE);
            c.bus.write16(
                TABLE + STATE_INIT_SLOT,
                [0i16, -16, 32][seed as usize % 3] as u16,
            );
            c.bus.write32(
                TABLE + STATE_INIT_SLOT + 4,
                if seed & 1 == 0 {
                    STATE_INIT
                } else {
                    TITLE_INIT
                },
            );
            c.bus.write32(
                STATE + STATE_FLAGS,
                [0, 0x60, 0x8000_0000, u32::MAX][seed as usize % 4],
            );
            c.bus.write32(SELF + BACKGROUND_STATES, ENGINE);
            c.bus.write32(MUTATE, (seed / 2) & 1);
            c.bus.write32(PRESERVE, (seed / 4) & 1);
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 1][seed as usize / 8 % 3]);
        });
    }

    fn new_list_dtor(c: &mut Cpu) {
        run_void(c, list_dtor_adapter);
    }

    #[test]
    fn ui_list_dtor_boundary() {
        // Empty/one/two/three-node lists and both deletion-flag outcomes;
        // native DeleteAll/reset and real node destruction/unlink, exact
        // State dtor slot +8, full-width this/flags and callback mutation.
        // DeleteAll kills the unused entry a3 before any child or Reset;
        // every numbered real/fake callback can unwind before the next write.
        fakes::boundary(new_list_dtor, 256, &|c, seed| {
            setup(c, seed, 0x003a_4888);
            macro_rules! install {
                ($slot:path, $callback:ident) => {
                    hook(ssx3_game_base::ports::named(stringify!($slot)), $callback);
                };
            }
            install!(ee::s13::OVERRIDE_00397948, delete_all);
            install!(ee::s13::OVERRIDE_003A4868, node_dtor);
            install!(ee::s13::OVERRIDE_00397930, list_reset);
            install!(ee::s13::OVERRIDE_00397740, unlink);
            install!(ee::s13::OVERRIDE_0039E390, child_dtor);
            install!(ee::s10::OVERRIDE_00317E50, delete);
            // The base state table's dtor slot (+8), which DeleteAll calls on each node.
            crate::slot(c, BASE_STATE_TABLE, 8, CHILD_DTOR, 0);
            let length = seed % 4;
            let end = SELF + LIST_END;
            c.bus.write32(SELF + NODE_PREV, SELF);
            c.bus
                .write32(SELF + NODE_NEXT, if length == 0 { end } else { STATE });
            c.bus.write32(SELF + VTABLE, NODE_TABLE as u32);
            c.bus.write32(
                end + NODE_PREV,
                if length == 0 {
                    SELF
                } else {
                    STATE + (length - 1) * 0x100
                },
            );
            c.bus.write32(end + NODE_NEXT, end);
            c.bus.write32(end + VTABLE, NODE_TABLE as u32);
            c.bus.write32(SELF + LIST_VTABLE, LIST_TABLE as u32);
            for i in 0..length {
                let node = STATE + i * 0x100;
                c.bus
                    .write32(node + NODE_PREV, if i == 0 { SELF } else { node - 0x100 });
                c.bus.write32(
                    node + NODE_NEXT,
                    if i + 1 == length { end } else { node + 0x100 },
                );
                c.bus.write32(node + VTABLE, BASE_STATE_TABLE);
            }
            c.g[A1][0] = [0, 1, 0x8000_0000_0000_0000, u64::MAX][seed as usize / 4 % 4];
            let variant = seed / 16;
            c.bus.write32(MUTATE, variant & 1);
            c.bus.write32(PRESERVE, (variant / 2) & 1);
            c.bus
                .write32(UNWIND_AT, if variant >= 4 { variant - 4 } else { u32::MAX });
        });
    }
}
