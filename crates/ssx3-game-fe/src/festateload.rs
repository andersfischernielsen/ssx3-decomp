//! Event selection and memory-card state lifecycle. Guest layouts remain shared with the
//! legacy UI; temporaries and control flow are native.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

mod state {
    pub const VTABLE: u32 = 0x08;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    pub const EVENT_SELECT: u32 = 0x48;
}

mod engine {
    pub const OWNER: u32 = 0;
    pub const STATE_LIST: u32 = 0x18;
}

mod flow {
    pub const VTABLE: u32 = 0x04;
    pub const CURRENT_STATE: u32 = 0x10;
    pub const NEXT_STATE: u32 = 0x20;
    pub const PREVIOUS_STATE: u32 = 0x28;
}

mod memcard {
    pub const ACTIVE: u32 = 0x0c;
    pub const POPUP: u32 = 0x19c;
    pub const F204: u32 = 0x204;
    pub const F22C: u32 = 0x22c;
    pub const F230: u32 = 0x230;
    pub const F234: u32 = 0x234;
    pub const F238: u32 = 0x238;
    pub const F23C: u32 = 0x23c;
    pub const F240: u32 = 0x240;
    pub const F244: u32 = 0x244;
}

mod manager {
    pub const ENABLE_120: u32 = 0x120;
    pub const ENABLE_124: u32 = 0x124;
    pub const ENABLE_12C: u32 = 0x12c;
    pub const PENDING_11C: u32 = 0x11c;
    pub const PENDING_128: u32 = 0x128;
    pub const CALLBACK_A4: u32 = 0xa4;
    pub const CALLBACK_38: u32 = 0x38;
    pub const CALLBACK_94: u32 = 0x94;
    pub const CALLBACK_AC: u32 = 0xac;
    pub const CALLBACK_90: u32 = 0x90;
    pub const CALLBACK_48: u32 = 0x48;
    pub const CALLBACK_3C: u32 = 0x3c;
    pub const CALLBACK_B0: u32 = 0xb0;
    pub const CALLBACK_5C: u32 = 0x5c;
}

const WIDGET_ID: u32 = 0x18;
const STATE_LEAVING_SLOT: u32 = 0xc0;
const EVENT_SELECT_VTABLE: u32 = 0x0046_bd28;
const EVENT_SELECT_DTOR_VTABLE: u32 = 0x0046_d0d0;
const MEM_CARD_VTABLE: u32 = 0x0046_b570;

const QUICK_FLOW: i32 = -0x1680;
const EVENT_SELECT_MODE: i32 = -0x0b5c;
const APP: i32 = -0x0848;
const CURRENT_MEM_CARD: i32 = -0x1c38;
const PROFILE_FILE: i32 = -0x1c3c;
const MEM_CARD_STAGE: i32 = -0x1c34;

const UI_ACTIVATE: u32 = 0x0039_e4c0;
const UI_SHUTDOWN: u32 = 0x0039_e4a0;
const UI_UPDATE: u32 = 0x0039_e510;
const UI_POST_INPUT: u32 = 0x0039_e508;
const UI_CTOR: u32 = 0x0039_e2a0;
const UI_DTOR: u32 = 0x0039_e390;
const PANEL_ACTIVATE: u32 = 0x0020_0ac0;
const PANEL_SHUTDOWN: u32 = 0x0020_0af0;
const PANEL_ACTION: u32 = 0x0020_18a8;
const PANEL_NOTIFY: u32 = 0x0020_2738;
const PANEL_INPUT: u32 = 0x0020_2768;
const PANEL_POST_INPUT: u32 = 0x0020_2770;
const PANEL_UPDATE: u32 = 0x0020_2828;
const PANEL_CTOR: u32 = 0x0020_06b8;
const PANEL_WIDGET_CREATED: u32 = 0x0020_09d0;
const PANEL_TRANSITION_IN: u32 = 0x0020_0a70;
const PANEL_INIT: u32 = 0x0020_0700;
const MEM_CARD_BASE_CTOR: u32 = 0x001d_53b0;
const MEM_CARD_BASE_DTOR: u32 = 0x001d_5428;
const MEM_CARD_MANAGER: u32 = 0x0022_7f80;
const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const LOOKUP_FRAME: u32 = 0x0039_c778;
const PLAY_FRAME: u32 = 0x0039_c870;
const CLOSE_STATES: u32 = 0x0039_f190;
const SWITCH_STATE: u32 = 0x0039_f400;
const MAIN_SCREEN_NAME: u32 = 0x004a_14b0;
const AUX_SCREEN_NAME: u32 = 0x0045_dc50;
const INTRO_NAME: u32 = 0x0045_dc60;

fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

fn subobject(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

fn global(c: &Cpu, offset: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(offset as u32)
}

fn read(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

fn write(c: &mut Cpu, base: u64, field: u32, value: u32) {
    c.sw(at(base, field), value as u64);
}

// The UI passes whole pointer/handle registers and tests several answers as 64 bits.
// Keep that ABI at the remaining guest boundaries instead of truncating through gcall.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_method(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = read(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (subobject(object, delta as u32), target)
}

pub fn event_select_on_activate(c: &mut Cpu, this: u64) -> Flow {
    call(c, UI_ACTIVATE, &[this])?;
    call(c, PANEL_ACTIVATE, &[subobject(this, state::EVENT_SELECT)])?;
    Ok(())
}

pub fn event_select_shutdown(c: &mut Cpu, this: u64) -> Flow {
    call(c, UI_SHUTDOWN, &[this])?;
    call(c, PANEL_SHUTDOWN, &[subobject(this, state::EVENT_SELECT)])?;
    Ok(())
}

fn play_intro(c: &mut Cpu, this: u64) -> Flow {
    let hash = call(c, STR_HASH, &[INTRO_NAME as u64])?;
    let screen = read(c, this, state::SCREEN);
    let frame = call(c, LOOKUP_FRAME, &[screen, hash])?;
    if frame != 0xffff {
        let screen = read(c, this, state::SCREEN);
        call(c, PLAY_FRAME, &[screen, frame & 0xffff, 1])?;
    }
    Ok(())
}

pub fn event_select_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    let handled = call(
        c,
        PANEL_ACTION,
        &[subobject(this, state::EVENT_SELECT), widget, action],
    )?;
    if (action != 5 && action != 6) || handled != 1 {
        return Ok(());
    }
    let quick_flow = c.lw(global(c, QUICK_FLOW));
    if quick_flow == 1 {
        play_intro(c, this)?;
        let ui = read(c, this, state::ENGINE);
        call(c, CLOSE_STATES, &[subobject(ui, engine::STATE_LIST), 1])?;
        return Ok(());
    }

    let ui = read(c, this, state::ENGINE);
    let id = read(c, widget, WIDGET_ID);
    let owner = read(c, ui, engine::OWNER);
    let slot = if action == 5 {
        flow::NEXT_STATE
    } else {
        flow::PREVIOUS_STATE
    };
    let (receiver, target) = virtual_method(c, owner, flow::VTABLE, slot);
    let next = call(c, target, &[receiver, this, id, owner])?;
    if next == 0 {
        return Ok(());
    }

    let ui = read(c, this, state::ENGINE);
    let owner = read(c, ui, engine::OWNER);
    let top = read(c, owner, flow::CURRENT_STATE);
    if top != 0 {
        let (receiver, target) = virtual_method(c, top, state::VTABLE, STATE_LEAVING_SLOT);
        call(c, target, &[receiver, 1, 0, top])?;
    }
    play_intro(c, this)?;
    let ui = read(c, this, state::ENGINE);
    call(c, SWITCH_STATE, &[subobject(ui, engine::STATE_LIST), next])?;
    Ok(())
}

pub fn event_select_on_widget_notify(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    notification: u64,
) -> Result<u32, Unwound> {
    let answer = call(
        c,
        PANEL_NOTIFY,
        &[subobject(this, state::EVENT_SELECT), widget, notification],
    )?;
    Ok(if answer == 0 { 0 } else { 0x101 })
}

pub fn event_select_handle_input(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, PANEL_INPUT, &[subobject(this, state::EVENT_SELECT)])
}

pub fn event_select_post_input(c: &mut Cpu, this: u64, input: u64) -> Flow {
    call(
        c,
        PANEL_POST_INPUT,
        &[subobject(this, state::EVENT_SELECT), input],
    )?;
    call(c, UI_POST_INPUT, &[this, input])?;
    Ok(())
}

pub fn event_select_update(c: &mut Cpu, this: u64) -> Flow {
    call(c, UI_UPDATE, &[this])?;
    call(c, PANEL_UPDATE, &[subobject(this, state::EVENT_SELECT)])?;
    Ok(())
}

pub fn mem_card_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    write(c, this, state::VTABLE, MEM_CARD_VTABLE);
    let current = global(c, CURRENT_MEM_CARD);
    c.sw(current, 0);
    call(c, MEM_CARD_BASE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn event_select_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    write(c, this, state::VTABLE, EVENT_SELECT_DTOR_VTABLE);
    call(c, UI_DTOR, &[this, flags])?;
    Ok(())
}

pub fn event_select_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, UI_CTOR, &[this, 0])?;
    write(c, this, state::VTABLE, EVENT_SELECT_VTABLE);
    call(c, PANEL_CTOR, &[subobject(this, state::EVENT_SELECT)])?;
    Ok(this)
}

pub fn event_select_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Result<u64, Unwound> {
    call(
        c,
        PANEL_WIDGET_CREATED,
        &[subobject(this, state::EVENT_SELECT), widget],
    )
}

pub fn event_select_init(c: &mut Cpu, this: u64) -> Flow {
    let ui = read(c, this, state::ENGINE);
    let name = call(c, STR_HASH, &[MAIN_SCREEN_NAME as u64])?;
    let main = call(c, CREATE_SCREEN, &[ui, this, name, 0])?;
    write(c, this, state::SCREEN, main as u32);
    if main != 0 {
        call(c, PLAY_FRAME, &[main, 0, 0])?;
    }

    let ui = read(c, this, state::ENGINE);
    let name = call(c, STR_HASH, &[AUX_SCREEN_NAME as u64])?;
    let auxiliary = call(c, CREATE_SCREEN, &[ui, this, name, 0])?;
    if auxiliary != 0 {
        call(c, PLAY_FRAME, &[auxiliary, 0, 0])?;
    }

    let screen = read(c, this, state::SCREEN);
    let mode = global(c, EVENT_SELECT_MODE);
    c.sw(mode, 0);
    call(
        c,
        PANEL_INIT,
        &[subobject(this, state::EVENT_SELECT), screen, this],
    )?;
    Ok(())
}

pub fn event_select_transition_in(c: &mut Cpu, this: u64, active: u64) -> Result<u64, Unwound> {
    call(
        c,
        PANEL_TRANSITION_IN,
        &[subobject(this, state::EVENT_SELECT), active],
    )
}

pub fn mem_card_ctor(c: &mut Cpu, this: u64, ui: u64) -> Result<u64, Unwound> {
    call(c, MEM_CARD_BASE_CTOR, &[this, ui, 2])?;
    let app = c.lw(global(c, APP));
    write(c, this, state::VTABLE, MEM_CARD_VTABLE);
    let current = global(c, CURRENT_MEM_CARD);
    c.sw(current, this);
    let profile = global(c, PROFILE_FILE);
    c.sw(profile, 0);
    let stage = global(c, MEM_CARD_STAGE);
    c.sw(stage, 0);
    for field in [memcard::F204, memcard::ACTIVE, memcard::F23C] {
        write(c, this, field, 1);
    }
    for field in [memcard::F230, memcard::F234, memcard::F240, memcard::F244] {
        write(c, this, field, 0);
    }
    write(c, this, memcard::POPUP, 0x1a);
    write(c, this, memcard::F238, u32::MAX);
    write(c, this, memcard::F22C, u32::MAX);

    let manager = call(c, MEM_CARD_MANAGER, &[app])?;
    for field in [
        manager::ENABLE_120,
        manager::ENABLE_12C,
        manager::ENABLE_124,
    ] {
        write(c, manager, field, 1);
    }
    for (field, callback) in [
        (manager::CALLBACK_A4, 0x0018_6f90),
        (manager::CALLBACK_38, 0x0018_7148),
        (manager::CALLBACK_94, 0x0018_7180),
        (manager::CALLBACK_AC, 0x0018_7230),
        (manager::CALLBACK_90, 0x0018_71a8),
        (manager::CALLBACK_48, 0x0018_6c98),
        (manager::CALLBACK_3C, 0x0018_6d60),
        (manager::CALLBACK_B0, 0x0018_6f40),
        (manager::CALLBACK_5C, 0x0018_7360),
    ] {
        write(c, manager, field, callback);
    }
    write(c, manager, manager::PENDING_11C, 0);
    write(c, manager, manager::PENDING_128, 0);
    Ok(this)
}

pub fn mem_card_on_widget_notify() -> u32 {
    0x100
}

pub fn event_select_v13() {}

macro_rules! flow_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if $native(c $(, $arg)*).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

macro_rules! value_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if let Ok(value) = $native(c $(, $arg)*) {
                c.g[V0][0] = value as u64;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

flow_adapter!(on_activate_a, event_select_on_activate, this = 0);
flow_adapter!(shutdown_a, event_select_shutdown, this = 0);
flow_adapter!(
    on_widget_action_a,
    event_select_on_widget_action,
    this = 0,
    widget = 1,
    action = 2
);
value_adapter!(
    on_widget_notify_a,
    event_select_on_widget_notify,
    this = 0,
    widget = 1,
    notification = 2
);
value_adapter!(handle_input_a, event_select_handle_input, this = 0);
flow_adapter!(post_input_a, event_select_post_input, this = 0, input = 1);
flow_adapter!(update_a, event_select_update, this = 0);
flow_adapter!(mem_card_dtor_a, mem_card_dtor, this = 0, flags = 1);
flow_adapter!(event_select_dtor_a, event_select_dtor, this = 0, flags = 1);
value_adapter!(event_select_ctor_a, event_select_ctor, this = 0);
value_adapter!(
    on_widget_created_a,
    event_select_on_widget_created,
    this = 0,
    widget = 1
);
flow_adapter!(init_a, event_select_init, this = 0);
value_adapter!(
    transition_in_a,
    event_select_transition_in,
    this = 0,
    active = 1
);
value_adapter!(mem_card_ctor_a, mem_card_ctor, this = 0, ui = 1);

fn mem_card_on_widget_notify_a(c: &mut Cpu) {
    abi::set_ret(c, mem_card_on_widget_notify());
    abi::ret(c);
}

fn event_select_v13_a(c: &mut Cpu) {
    event_select_v13();
    abi::ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_6748, on_activate_a, "cFEStateEventSelect_OnActivate"),
    (0x0018_6778, shutdown_a, "cFEStateEventSelect_Shutdown"),
    (
        0x0018_67a8,
        on_widget_action_a,
        "cFEStateEventSelect_OnWidgetAction",
    ),
    (
        0x0018_6950,
        on_widget_notify_a,
        "cFEStateEventSelect_OnWidgetNotify",
    ),
    (
        0x0018_6978,
        handle_input_a,
        "cFEStateEventSelect_HandleInput",
    ),
    (0x0018_6998, post_input_a, "cFEStateEventSelect_PostInput"),
    (0x0018_69d8, update_a, "cFEStateEventSelect_Update"),
    (0x0018_6b18, mem_card_dtor_a, "cFEStateMemCard_dtor"),
    (0x001d_e528, event_select_dtor_a, "cFEStateEventSelect_dtor"),
    (
        0x001d_e4e8,
        event_select_ctor_a,
        "cFEStateEventSelect_ctor_2",
    ),
    (
        0x0018_6708,
        on_widget_created_a,
        "cFEStateEventSelect_OnWidgetCreated",
    ),
    (0x0018_6658, init_a, "cFEStateEventSelect_Init"),
    (
        0x0018_6728,
        transition_in_a,
        "cFEStateEventSelect_TransitionIn",
    ),
    (0x0018_6a08, mem_card_ctor_a, "cFEStateMemCard_ctor"),
    (
        0x0018_6b48,
        mem_card_on_widget_notify_a,
        "cFEStateMemCard_OnWidgetNotify",
    ),
    (0x001d_e550, event_select_v13_a, "cFEStateEventSelect_v13"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f008;
    const MAGIC: u32 = 0x6e11_0003;
    const THIS: u32 = DATA + 0x18000;
    const WIDGET: u32 = DATA + 0x18400;
    const ENGINE_A: u32 = DATA + 0x18500;
    const ENGINE_B: u32 = DATA + 0x18600;
    const ENGINE_C: u32 = DATA + 0x18700;
    const OWNER_A: u32 = DATA + 0x18800;
    const OWNER_B: u32 = DATA + 0x18900;
    const TOP: u32 = DATA + 0x18a00;
    const FLOW_TABLE: u32 = DATA + 0x18c00;
    const TOP_TABLE: u32 = DATA + 0x18d00;
    const SCREEN_A: u32 = DATA + 0x18e00;
    const SCREEN_B: u32 = DATA + 0x18f00;
    const SCREEN_C: u32 = DATA + 0x19000;
    const MANAGER: u32 = DATA + 0x19100;
    const RESULT: u32 = DATA + 0x19300;
    const ENTRY: u32 = DATA + 0x19400;
    const CALL_COUNT: u32 = DATA + 0x19404;
    const HASH_COUNT: u32 = DATA + 0x19408;
    const SCREEN_COUNT: u32 = DATA + 0x1940c;
    const UNWIND_AT: u32 = DATA + 0x19410;
    const ACTION_ANSWER: u32 = DATA + 0x19418;
    const NEXT_ANSWER: u32 = DATA + 0x19420;
    const FRAME_ANSWER: u32 = DATA + 0x19428;
    const LEAF_ANSWER: u32 = DATA + 0x19430;
    const MAIN_ANSWER: u32 = DATA + 0x19438;
    const AUX_ANSWER: u32 = DATA + 0x19440;
    const QUICK_ANSWER: u32 = DATA + 0x19448;
    const TOP_ANSWER: u32 = DATA + 0x1944c;
    const JOURNAL: u32 = DATA + 0x19800;
    const NEXT_METHOD: u32 = 0x001a_0830;
    const PREVIOUS_METHOD: u32 = 0x001a_16c0;
    const LEAVING_METHOD: u32 = 0x003a_5b40;
    const REAL_FLOW_TABLE: u32 = 0x0046_d810;

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $old);
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));)*
            }
        };
    }

    gated_fakes!(
        (
            fake_ui_activate,
            ssx3_ee::s13::OVERRIDE_0039E4C0,
            ssx3_ee::s13::f_0039e4c0__generated,
            UI_ACTIVATE
        ),
        (
            fake_ui_shutdown,
            ssx3_ee::s13::OVERRIDE_0039E4A0,
            ssx3_ee::s13::f_0039e4a0__generated,
            UI_SHUTDOWN
        ),
        (
            fake_ui_update,
            ssx3_ee::s13::OVERRIDE_0039E510,
            ssx3_ee::s13::f_0039e510__generated,
            UI_UPDATE
        ),
        (
            fake_ui_post_input,
            ssx3_ee::s13::OVERRIDE_0039E508,
            ssx3_ee::s13::f_0039e508__generated,
            UI_POST_INPUT
        ),
        (
            fake_ui_ctor,
            ssx3_ee::s13::OVERRIDE_0039E2A0,
            ssx3_ee::s13::f_0039e2a0__generated,
            UI_CTOR
        ),
        (
            fake_ui_dtor,
            ssx3_ee::s13::OVERRIDE_0039E390,
            ssx3_ee::s13::f_0039e390__generated,
            UI_DTOR
        ),
        (
            fake_panel_activate,
            ssx3_ee::s05::OVERRIDE_00200AC0,
            ssx3_ee::s05::f_00200ac0__generated,
            PANEL_ACTIVATE
        ),
        (
            fake_panel_shutdown,
            ssx3_ee::s05::OVERRIDE_00200AF0,
            ssx3_ee::s05::f_00200af0__generated,
            PANEL_SHUTDOWN
        ),
        (
            fake_panel_action,
            ssx3_ee::s05::OVERRIDE_002018A8,
            ssx3_ee::s05::f_002018a8__generated,
            PANEL_ACTION
        ),
        (
            fake_panel_notify,
            ssx3_ee::s05::OVERRIDE_00202738,
            ssx3_ee::s05::f_00202738__generated,
            PANEL_NOTIFY
        ),
        (
            fake_panel_input,
            ssx3_ee::s05::OVERRIDE_00202768,
            ssx3_ee::s05::f_00202768__generated,
            PANEL_INPUT
        ),
        (
            fake_panel_post_input,
            ssx3_ee::s05::OVERRIDE_00202770,
            ssx3_ee::s05::f_00202770__generated,
            PANEL_POST_INPUT
        ),
        (
            fake_panel_update,
            ssx3_ee::s05::OVERRIDE_00202828,
            ssx3_ee::s05::f_00202828__generated,
            PANEL_UPDATE
        ),
        (
            fake_panel_ctor,
            ssx3_ee::s05::OVERRIDE_002006B8,
            ssx3_ee::s05::f_002006b8__generated,
            PANEL_CTOR
        ),
        (
            fake_widget_created,
            ssx3_ee::s05::OVERRIDE_002009D0,
            ssx3_ee::s05::f_002009d0__generated,
            PANEL_WIDGET_CREATED
        ),
        (
            fake_transition_in,
            ssx3_ee::s05::OVERRIDE_00200A70,
            ssx3_ee::s05::f_00200a70__generated,
            PANEL_TRANSITION_IN
        ),
        (
            fake_panel_init,
            ssx3_ee::s05::OVERRIDE_00200700,
            ssx3_ee::s05::f_00200700__generated,
            PANEL_INIT
        ),
        (
            fake_mem_card_base_ctor,
            ssx3_ee::s04::OVERRIDE_001D53B0,
            ssx3_ee::s04::f_001d53b0__generated,
            MEM_CARD_BASE_CTOR
        ),
        (
            fake_mem_card_base_dtor,
            ssx3_ee::s04::OVERRIDE_001D5428,
            ssx3_ee::s04::f_001d5428__generated,
            MEM_CARD_BASE_DTOR
        ),
        (
            fake_mem_card_manager,
            ssx3_ee::s05::OVERRIDE_00227F80,
            ssx3_ee::s05::f_00227f80__generated,
            MEM_CARD_MANAGER
        ),
        (
            fake_hash,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_ee::s10::f_00317670__generated,
            STR_HASH
        ),
        (
            fake_create_screen,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_ee::s13::f_00397cc0__generated,
            CREATE_SCREEN
        ),
        (
            fake_lookup_frame,
            ssx3_ee::s13::OVERRIDE_0039C778,
            ssx3_ee::s13::f_0039c778__generated,
            LOOKUP_FRAME
        ),
        (
            fake_play_frame,
            ssx3_ee::s13::OVERRIDE_0039C870,
            ssx3_ee::s13::f_0039c870__generated,
            PLAY_FRAME
        ),
        (
            fake_close_states,
            ssx3_ee::s13::OVERRIDE_0039F190,
            ssx3_ee::s13::f_0039f190__generated,
            CLOSE_STATES
        ),
        (
            fake_switch_state,
            ssx3_ee::s13::OVERRIDE_0039F400,
            ssx3_ee::s13::f_0039f400__generated,
            SWITCH_STATE
        ),
        (
            fake_next_state,
            ssx3_ee::s03::OVERRIDE_001A0830,
            ssx3_ee::s03::f_001a0830__generated,
            NEXT_METHOD
        ),
        (
            fake_previous_state,
            ssx3_ee::s03::OVERRIDE_001A16C0,
            ssx3_ee::s03::f_001a16c0__generated,
            PREVIOUS_METHOD
        ),
        (
            fake_leaving_state,
            ssx3_ee::s13::OVERRIDE_003A5B40,
            ssx3_ee::s13::f_003a5b40__generated,
            LEAVING_METHOD
        ),
    );

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < 16, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let record = JOURNAL + n * 0x40;
        c.bus.write32(record, target);
        // Record whole supplied ABI values; leave the normal call journal completely intact.
        // These interfaces consume no incoming t0-t3 or f14-f15.
        let count = match target {
            CREATE_SCREEN | NEXT_METHOD | PREVIOUS_METHOD | LEAVING_METHOD => 4,
            PANEL_ACTION | PANEL_NOTIFY | PANEL_INIT | MEM_CARD_BASE_CTOR | PLAY_FRAME => 3,
            UI_CTOR | UI_DTOR | MEM_CARD_BASE_DTOR | PANEL_WIDGET_CREATED | PANEL_TRANSITION_IN
            | PANEL_POST_INPUT | UI_POST_INPUT | LOOKUP_FRAME | CLOSE_STATES | SWITCH_STATE => 2,
            _ => 1,
        };
        for i in 0..count {
            c.bus.write64(record + 8 + 8 * i as u32, c.g[A0 + i][0]);
        }
        if matches!(target, UI_DTOR | MEM_CARD_BASE_DTOR | PANEL_CTOR) {
            let vtable = c.bus.read32(THIS + state::VTABLE);
            c.bus.write32(record + 0x30, vtable);
            let current = global(c, CURRENT_MEM_CARD);
            let current = c.bus.read32(current);
            c.bus.write32(record + 0x34, current);
        }
        if target == PANEL_INIT {
            let mode = global(c, EVENT_SELECT_MODE);
            let mode = c.bus.read32(mode);
            c.bus.write32(record + 0x30, mode);
        }

        fakes::fake_call(c, target);
        let entry = c.bus.read32(ENTRY);
        let mut answer = 0x1234_5678_0000_0000 | target as u64;
        match target {
            UI_ACTIVATE | UI_SHUTDOWN | UI_UPDATE | UI_CTOR => {
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                c.bus.write32(THIS + state::SCREEN, SCREEN_B);
            }
            PANEL_ACTION => {
                answer = c.bus.read64(ACTION_ANSWER);
                let quick = global(c, QUICK_FLOW);
                let quick_answer = c.bus.read32(QUICK_ANSWER);
                c.bus.write32(quick, quick_answer);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                let id = c.bus.read32(WIDGET + WIDGET_ID);
                c.bus.write32(WIDGET + WIDGET_ID, id ^ 0x8ace_0000);
            }
            NEXT_METHOD | PREVIOUS_METHOD => {
                answer = c.bus.read64(NEXT_ANSWER);
                c.bus.write32(THIS + state::ENGINE, ENGINE_C);
                let top = c.bus.read32(TOP_ANSWER);
                c.bus.write32(OWNER_B + flow::CURRENT_STATE, top);
                c.bus.write32(THIS + state::SCREEN, SCREEN_B);
            }
            LEAVING_METHOD => {
                c.bus.write32(THIS + state::ENGINE, ENGINE_A);
                c.bus.write32(THIS + state::SCREEN, SCREEN_C);
            }
            STR_HASH => {
                let hash_index = c.bus.read32(HASH_COUNT);
                c.bus.write32(HASH_COUNT, hash_index + 1);
                answer = 0x1234_5678_9000_0000 | hash_index as u64;
                c.bus.write32(
                    THIS + state::ENGINE,
                    if hash_index == 0 { ENGINE_B } else { ENGINE_C },
                );
                if entry == 0x0018_67a8 {
                    c.bus.write32(THIS + state::SCREEN, SCREEN_B);
                }
            }
            CREATE_SCREEN => {
                let screen_index = c.bus.read32(SCREEN_COUNT);
                c.bus.write32(SCREEN_COUNT, screen_index + 1);
                answer = c.bus.read64(if screen_index == 0 {
                    MAIN_ANSWER
                } else {
                    AUX_ANSWER
                });
                c.bus.write32(THIS + state::ENGINE, ENGINE_C);
            }
            LOOKUP_FRAME => {
                answer = c.bus.read64(FRAME_ANSWER);
                c.bus.write32(THIS + state::SCREEN, SCREEN_C);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
            }
            PLAY_FRAME if entry == 0x0018_6658 => {
                c.bus.write32(THIS + state::SCREEN, SCREEN_C);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
            }
            PANEL_NOTIFY | PANEL_INPUT | PANEL_WIDGET_CREATED | PANEL_TRANSITION_IN => {
                answer = c.bus.read64(LEAF_ANSWER);
            }
            MEM_CARD_BASE_CTOR => {
                let app = global(c, APP);
                c.bus.write32(app, ENGINE_C);
                c.bus.write32(THIS + state::VTABLE, 0xdead_beef);
            }
            MEM_CARD_MANAGER => {
                answer = 0x1122_3344_0000_0000 | MANAGER as u64;
            }
            _ => {}
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn wide_pointer(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x6e11_0003_0000_0000 ^ entry as u64, 0);
        if entry == 0x0018_67a8 {
            difftest::elf_image(c);
        }
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        for offset in (0..0x4000).step_by(4) {
            c.bus.write32(THIS + offset, rng.next_u32());
        }
        c.bus.write32(ENTRY, entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(HASH_COUNT, 0);
        c.bus.write32(SCREEN_COUNT, 0);
        c.bus
            .write32(UNWIND_AT, if seed < 8 { u32::MAX } else { seed % 8 });
        c.bus.write32(THIS + state::ENGINE, ENGINE_A);
        c.bus.write32(THIS + state::SCREEN, SCREEN_A);
        for (ui, owner) in [
            (ENGINE_A, OWNER_A),
            (ENGINE_B, OWNER_A),
            (ENGINE_C, OWNER_B),
        ] {
            c.bus.write32(ui + engine::OWNER, owner);
        }
        let current = global(c, CURRENT_MEM_CARD);
        c.bus.write32(current, THIS);
        let profile = global(c, PROFILE_FILE);
        c.bus.write32(profile, 0x1122_3344);
        let stage = global(c, MEM_CARD_STAGE);
        c.bus.write32(stage, 0x5566_7788);
        let app = global(c, APP);
        c.bus.write32(app, ENGINE_A);
        let mode = global(c, EVENT_SELECT_MODE);
        c.bus.write32(mode, 0xface_feed);
        let quick = global(c, QUICK_FLOW);
        c.bus.write32(quick, 0xdead_beef);
        c.bus.write64(ACTION_ANSWER, 1);
        c.bus.write64(NEXT_ANSWER, 0);
        c.bus.write64(FRAME_ANSWER, 0xffff);
        let answers = [0, 1, 0x1234_5678_0000_0017, 0x1_0000_0000, u64::MAX];
        c.bus
            .write64(LEAF_ANSWER, answers[seed as usize % answers.len()]);
        c.bus.write64(MAIN_ANSWER, 0);
        c.bus.write64(AUX_ANSWER, 0);
        c.bus.write32(QUICK_ANSWER, 0);
        c.bus.write32(TOP_ANSWER, 0);
        c.g[A0][0] = wide_pointer(THIS, seed);
        c.g[A1][0] = wide_pointer(WIDGET, seed + 1);
        c.g[A2][0] = [6, 8, 9, 7, 0x1_0000_0006][seed as usize % 5];
        if matches!(entry, 0x0018_6b18 | 0x001d_e528) {
            c.g[A1][0] = [0, 1, 2, u64::MAX, 0x1_0000_0001][seed as usize % 5];
        }
        if entry == 0x0018_6728 {
            c.g[A1][0] = [0, 1, 0x1_0000_0000, u64::MAX][seed as usize % 4];
        }
        if entry == 0x0018_6658 {
            let screens = [
                0,
                SCREEN_A as u64,
                0x1_0000_0000 | SCREEN_B as u64,
                0x1_0000_0000,
            ];
            c.bus.write64(MAIN_ANSWER, screens[seed as usize % 4]);
            c.bus.write64(AUX_ANSWER, screens[(seed / 4) as usize % 4]);
            c.bus
                .write32(UNWIND_AT, if seed < 16 { u32::MAX } else { seed % 7 });
        }
        if entry == 0x0018_67a8 {
            action_setup(c, seed);
        }
    }

    fn action_setup(c: &mut Cpu, seed: u32) {
        // The real cFEUICustom slots 4/5 and UIState slot 24, not synthetic call targets.
        for (slot, target) in [
            (flow::NEXT_STATE, NEXT_METHOD),
            (flow::PREVIOUS_STATE, PREVIOUS_METHOD),
        ] {
            assert_eq!(c.bus.read32(REAL_FLOW_TABLE + slot + 4), target);
            c.bus
                .write16(FLOW_TABLE + slot, ((seed as i16 % 5 - 2) * 4) as u16);
            c.bus.write32(FLOW_TABLE + slot + 4, target);
        }
        assert_eq!(
            c.bus.read32(EVENT_SELECT_VTABLE + STATE_LEAVING_SLOT + 4),
            LEAVING_METHOD
        );
        c.bus.write16(
            TOP_TABLE + STATE_LEAVING_SLOT,
            ((seed as i16 % 3 - 1) * 4) as u16,
        );
        c.bus
            .write32(TOP_TABLE + STATE_LEAVING_SLOT + 4, LEAVING_METHOD);
        c.bus.write32(OWNER_A + flow::VTABLE, FLOW_TABLE);
        c.bus.write32(OWNER_B + flow::VTABLE, FLOW_TABLE);
        c.bus.write32(TOP + state::VTABLE, TOP_TABLE);
        c.bus.write32(WIDGET + WIDGET_ID, 0x8123_4000 | seed);
        let case = seed % 40;
        let action = match case {
            4 => 0,
            5 => 9,
            6 => 0x1_0000_0005,
            7 => 0x1_0000_0006,
            _ => {
                if case & 1 == 0 {
                    5
                } else {
                    6
                }
            }
        };
        c.g[A2][0] = action;
        c.bus.write64(
            ACTION_ANSWER,
            if case < 2 {
                0
            } else if case < 4 {
                0x1_0000_0001
            } else {
                1
            },
        );
        c.bus.write32(
            QUICK_ANSWER,
            if (8..12).contains(&case) {
                1
            } else if case >= 32 {
                u32::MAX
            } else if case & 4 == 0 {
                0
            } else {
                2
            },
        );
        c.bus.write64(
            NEXT_ANSWER,
            if case < 16 {
                0
            } else if case < 24 {
                0x1234_5678_0000_1234
            } else {
                0x1_0000_0000
            },
        );
        c.bus
            .write32(TOP_ANSWER, if case & 2 == 0 { 0 } else { TOP });
        c.bus.write64(
            FRAME_ANSWER,
            if case >= 24 {
                0x1_0000_ffff
            } else if (8..12).contains(&case) {
                if case & 2 == 0 {
                    0xffff
                } else {
                    0x1234_0002
                }
            } else if case & 4 == 0 {
                0xffff
            } else {
                0x1234_0002
            },
        );
        c.bus
            .write32(UNWIND_AT, if seed < 40 { u32::MAX } else { seed % 8 });
    }

    fn boundary(old: GuestFn, new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary(old, new, seeds, &|c, seed| setup(c, seed, entry));
    }

    macro_rules! return_pair {
        ($old:ident, $new:ident, $generated:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                $generated(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    return_pair!(
        old_notify,
        new_notify,
        ssx3_ee::s02::f_00186950__generated,
        on_widget_notify_a
    );
    return_pair!(
        old_input,
        new_input,
        ssx3_ee::s02::f_00186978__generated,
        handle_input_a
    );
    return_pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s04::f_001de4e8__generated,
        event_select_ctor_a
    );
    return_pair!(
        old_created,
        new_created,
        ssx3_ee::s02::f_00186708__generated,
        on_widget_created_a
    );
    return_pair!(
        old_transition,
        new_transition,
        ssx3_ee::s02::f_00186728__generated,
        transition_in_a
    );
    return_pair!(
        old_mem_ctor,
        new_mem_ctor,
        ssx3_ee::s02::f_00186a08__generated,
        mem_card_ctor_a
    );
    return_pair!(
        old_mem_notify,
        new_mem_notify,
        ssx3_ee::s02::f_00186b48__generated,
        mem_card_on_widget_notify_a
    );

    // Lifecycle fixtures clobber volatile arguments between calls and exercise early unwinds.
    #[test]
    fn event_select_on_activate_boundary() {
        boundary(
            ssx3_ee::s02::f_00186748__generated,
            on_activate_a,
            0x0018_6748,
            24,
        );
    }

    #[test]
    fn event_select_shutdown_boundary() {
        boundary(
            ssx3_ee::s02::f_00186778__generated,
            shutdown_a,
            0x0018_6778,
            24,
        );
    }

    // Accept/back and other (including noncanonical high-word) actions; panel answers 0/1/
    // high-word-only-non-1; quick/nonquick; absent/present next state and top; missing/present
    // intro and a noncanonical 0xffff answer. Mutating callees force every live reload.
    #[test]
    fn event_select_on_widget_action_boundary() {
        boundary(
            ssx3_ee::s02::f_001867a8__generated,
            on_widget_action_a,
            0x0018_67a8,
            80,
        );
    }

    // The notify answer is tested whole: zero, nonzero, and nonzero with a zero low word.
    #[test]
    fn event_select_on_widget_notify_boundary() {
        boundary(old_notify, new_notify, 0x0018_6950, 24);
    }

    #[test]
    fn event_select_handle_input_boundary() {
        boundary(old_input, new_input, 0x0018_6978, 24);
    }

    // The input and full original state pointer survive the panel's volatile clobbers.
    #[test]
    fn event_select_post_input_boundary() {
        boundary(
            ssx3_ee::s02::f_00186998__generated,
            post_input_a,
            0x0018_6998,
            24,
        );
    }

    #[test]
    fn event_select_update_boundary() {
        boundary(
            ssx3_ee::s02::f_001869d8__generated,
            update_a,
            0x0018_69d8,
            24,
        );
    }

    // Both destructor fixtures journal the vtable (and current-state word) at the base call.
    #[test]
    fn mem_card_dtor_boundary() {
        boundary(
            ssx3_ee::s02::f_00186b18__generated,
            mem_card_dtor_a,
            0x0018_6b18,
            24,
        );
    }

    #[test]
    fn event_select_dtor_boundary() {
        boundary(
            ssx3_ee::s04::f_001de528__generated,
            event_select_dtor_a,
            0x001d_e528,
            24,
        );
    }

    #[test]
    fn event_select_ctor_boundary() {
        boundary(old_ctor, new_ctor, 0x001d_e4e8, 24);
    }

    #[test]
    fn event_select_on_widget_created_boundary() {
        boundary(old_created, new_created, 0x0018_6708, 24);
    }

    // All four null/non-null resource combinations, wide non-null low-zero answers, cached
    // engines across hashing, a changed main screen, and unwinds at each load/start/init call.
    #[test]
    fn event_select_init_boundary() {
        boundary(ssx3_ee::s02::f_00186658__generated, init_a, 0x0018_6658, 40);
    }

    #[test]
    fn event_select_transition_in_boundary() {
        boundary(old_transition, new_transition, 0x0018_6728, 24);
    }

    // The base can change the app global; the manager answer and constructor result are wide.
    // All state defaults, nine callbacks, and five manager flags remain visible in guest RAM.
    #[test]
    fn mem_card_ctor_boundary() {
        boundary(old_mem_ctor, new_mem_ctor, 0x0018_6a08, 24);
    }

    #[test]
    fn mem_card_on_widget_notify_boundary() {
        fakes::boundary_mapped(
            old_mem_notify,
            new_mem_notify,
            12,
            &|c, seed| setup(c, seed, 0x0018_6b48),
            fakes::kernel_map,
            &[],
        );
    }

    fn old_v13(c: &mut Cpu) {
        ssx3_ee::s04::f_001de550__generated(c);
        c.bus.write32(RESULT, c.pc);
    }

    fn new_v13(c: &mut Cpu) {
        event_select_v13_a(c);
        c.bus.write32(RESULT, c.pc);
    }

    #[test]
    fn event_select_v13_boundary() {
        fakes::boundary_mapped(
            old_v13,
            new_v13,
            12,
            &|c, seed| {
                setup(c, seed, 0x001d_e550);
                c.g[RA][0] = 0x0040_0000 + 8 * seed as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
