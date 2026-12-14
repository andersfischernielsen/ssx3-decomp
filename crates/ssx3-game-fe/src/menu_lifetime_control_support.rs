//! Menu lifetime controls over layouts still shared with legacy readers.
//!
//! `OPEN` is deliberately not installable: those controls still reach
//! unassigned legacy descendants whose surviving input lanes need proving.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const STATE_VTABLE: u32 = 8;
const STATE_NAME: u32 = 0xc;
const STATE_ENGINE: u32 = 0x10;
const STATE_PAD_MASK: u32 = 0x15;
const STATE_USER: u32 = 0x44;
const LODGE_TABLE: u32 = 0x0047_3aa8;
const LODGE_NAME: u64 = 0x27;
const APP_GP: i32 = -0x848;
const APP_MODULE: u32 = 0x84;
const PDA_TEMPLATE_GP: i32 = -0x9e4;
const COMM_SYSTEM_GP: i32 = -0x238;
const BUDDY_GP: i32 = 0x238;
const VOIP_GP: i32 = 0x304;
const INTERFACE_VTABLE: u32 = 8;
const DESTRUCTOR_SLOT: u32 = 8;
const CONNECTION_TABLE: u32 = 0x0048_10c8;
const GAME_CONNECTION_TABLE: u32 = 0x0048_10b0;
const GAME_CONNECTION_VTABLE: u32 = 0x14;
const CLEAR_COLOR: u32 = 0x6ae0;
const IRRADIANCE_LOADED: u32 = 4;
const IRRADIANCE_DATA: u32 = 8;
const IRRADIANCE_INDEX: u32 = 0xc;
const OBJECT_EVENTS: u32 = 0x3c;
const OBJECT_SCREEN: u32 = 0x5c;
const NO_EVENT: u64 = 0xffff;

const BE_INTERFACE: u32 = 0x0014_dd58;
const PLAYER_INDEX: u32 = 0x0014_7318;
const REMOVE_NODE: u32 = 0x0039_7740;
const UPDATE_OVERLAY: u32 = 0x0023_1840;
const COMM_DTOR: u32 = 0x0025_59b0;
const BUDDY_CLEAR_LOGIN: u32 = 0x0026_1058;
const BUDDY_CLEAR_MESSAGES: u32 = 0x0026_1070;
const BUDDY_DISCONNECT: u32 = 0x0026_1408;
const BUDDY_DTOR: u32 = 0x0026_89b8;
const VOIP_DTOR: u32 = 0x0026_6d10;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

fn singleton(c: &mut Cpu, offset: i32) -> u64 {
    c.lw(global(c, offset))
}

// Only arguments actually prepared at the old call site are replaced.
// A legacy descendant can still consume an untouched lane, or change one
// before the continuation. This bridge preserves that boundary, not a proof
// that an upstream caller may omit those lanes.
fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn c_fe_state_lodge_ctor(c: &mut Cpu, state: u64, engine: u64) -> Result<u64, Unwound> {
    crate::ui_boundaries::ui_state_ctor(c, state, engine)?;
    c.sw(field(state, STATE_NAME), LODGE_NAME);
    c.sw(field(state, STATE_VTABLE), u64::from(LODGE_TABLE));
    let be = crate::profile_support::be_library_get_instance(c)?;
    let interface = legacy_call(c, BE_INTERFACE, &[be, 1])?;
    let index = legacy_call(c, PLAYER_INDEX, &[interface, 0])?;
    c.sb(field(state, STATE_USER), 0);
    let engine = c.lw(field(state, STATE_ENGINE));
    let module = c.lw(engine as u32);
    if module != 0 {
        let mask = (1u32 << (index as u32 & 31)) as u8;
        crate::fereal::fe_module_set_player_pad_mask(c, module as u32, 0, mask);
        c.sb(field(state, STATE_PAD_MASK), u64::from(mask));
    }
    Ok(state)
}

pub fn ov_screen_pda_template_close(c: &mut Cpu) -> Flow {
    let template = singleton(c, PDA_TEMPLATE_GP);
    if template != 0 {
        legacy_call(c, REMOVE_NODE, &[template])?;
        let template = singleton(c, PDA_TEMPLATE_GP);
        if template != 0 {
            let table = c.lw(field(template, INTERFACE_VTABLE));
            let delta = c.lh(field(table, DESTRUCTOR_SLOT)) as u32;
            let target = c.lw(field(table, DESTRUCTOR_SLOT + 4)) as u32;
            legacy_call(
                c,
                target,
                &[sx((template as u32).wrapping_add(delta)), 3, template],
            )?;
        }
    }
    c.sw(global(c, PDA_TEMPLATE_GP), 0);
    Ok(())
}

pub fn ov_state_overlay_update(c: &mut Cpu, state: u64) -> Flow {
    let app = singleton(c, APP_GP);
    let module = c.lw(field(app, APP_MODULE));
    legacy_call(c, UPDATE_OVERLAY, &[module, 1])?;
    crate::widget_support::ui_state_update(c, state)
}

pub fn c_comm_system_destroy(c: &mut Cpu) -> Flow {
    let system = singleton(c, COMM_SYSTEM_GP);
    if system != 0 {
        legacy_call(c, COMM_DTOR, &[system, 3])?;
        c.sw(global(c, COMM_SYSTEM_GP), 0);
    }
    Ok(())
}

pub fn buddy_man_destroy(c: &mut Cpu) -> Flow {
    if singleton(c, BUDDY_GP) != 0 {
        for target in [BUDDY_CLEAR_LOGIN, BUDDY_CLEAR_MESSAGES, BUDDY_DISCONNECT] {
            let buddy = singleton(c, BUDDY_GP);
            legacy_call(c, target, &[buddy])?;
        }
        let buddy = singleton(c, BUDDY_GP);
        if buddy != 0 {
            legacy_call(c, BUDDY_DTOR, &[buddy, 3])?;
        }
        c.sw(global(c, BUDDY_GP), 0);
    }
    Ok(())
}

fn connection_dtor(c: &mut Cpu, object: u64, flags: u64, table: u32, offset: u32) -> Flow {
    c.sw(field(object, offset), u64::from(table));
    if flags & 1 != 0 {
        ssx3_game_mem::delete::builtin_delete(c, object)?;
    }
    Ok(())
}

pub fn fe_net_hook_dtor(c: &mut Cpu, object: u64, flags: u64) -> Flow {
    connection_dtor(c, object, flags, CONNECTION_TABLE, INTERFACE_VTABLE)
}

pub fn fe_net_hook2_dtor(c: &mut Cpu, object: u64, flags: u64) -> Flow {
    connection_dtor(
        c,
        object,
        flags,
        GAME_CONNECTION_TABLE,
        GAME_CONNECTION_VTABLE,
    )
}

pub fn c_voip_man_destroy(c: &mut Cpu) -> Flow {
    let voip = singleton(c, VOIP_GP);
    if voip != 0 {
        legacy_call(c, VOIP_DTOR, &[voip, 3])?;
        c.sw(global(c, VOIP_GP), 0);
    }
    Ok(())
}

pub fn ps2_graphics_man_set_clear_color(c: &mut Cpu, graphics: u32, color: u32) {
    let color = [0, 4, 8].map(|offset| FpuF32(c.lw(color.wrapping_add(offset)) as u32));
    ps2_graphics_man_set_clear_color_value(c, graphics, color);
}

pub fn ps2_graphics_man_set_clear_color_value(c: &mut Cpu, graphics: u32, color: [FpuF32; 3]) {
    let component = |value: FpuF32| {
        let value = value * FpuF32(255.0f32.to_bits());
        ssx3_game_sys::softfp::fixunssfsi(value.0)
    };
    let [red, green, blue] = color.map(component);
    c.sw(
        graphics.wrapping_add(CLEAR_COLOR),
        u64::from(red | green.wrapping_shl(8) | blue.wrapping_shl(16)),
    );
}

pub fn irradiance_free(c: &mut Cpu, database: u32) -> Flow {
    if c.lw(database.wrapping_add(IRRADIANCE_LOADED)) != 0 {
        let index = c.lw(database.wrapping_add(IRRADIANCE_INDEX));
        if index != 0 {
            ssx3_game_mem::delete::ea_mem_free(c, index)?;
        }
        let data = c.lw(database.wrapping_add(IRRADIANCE_DATA));
        if data != 0 {
            ssx3_game_mem::delete::ea_mem_free(c, data)?;
        }
        c.sw(database.wrapping_add(IRRADIANCE_LOADED), 0);
        c.sw(database.wrapping_add(IRRADIANCE_INDEX), 0);
        c.sw(database.wrapping_add(IRRADIANCE_DATA), 0);
    }
    Ok(())
}

pub fn ui_object_start_event_thread(c: &mut Cpu, object: u32, event: i8) -> Result<bool, Unwound> {
    let events = c.lw(object.wrapping_add(OBJECT_EVENTS));
    if events == 0 {
        return Ok(false);
    }
    let at = (events as u32).wrapping_add((i32::from(event) as u32).wrapping_mul(2));
    let frame = c.lhu(at);
    if frame == NO_EVENT {
        return Ok(false);
    }
    let screen = c.lw(object.wrapping_add(OBJECT_SCREEN));
    if screen == 0 {
        return Ok(false);
    }
    // These are UI keyframe playbacks, not kernel threads.
    crate::ui_boundaries::ui_screen_start_thread(c, screen, frame as u16, 1)?;
    Ok(true)
}

macro_rules! void_adapter {
    ($adapter:ident, $body:ident) => {
        fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            if $body(c).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

void_adapter!(pda_close_adapter, ov_screen_pda_template_close);
void_adapter!(comm_destroy_adapter, c_comm_system_destroy);
void_adapter!(buddy_destroy_adapter, buddy_man_destroy);
void_adapter!(voip_destroy_adapter, c_voip_man_destroy);

fn lodge_ctor_adapter(c: &mut Cpu) {
    let (state, engine) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = c_fe_state_lodge_ctor(c, state, engine) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn overlay_update_adapter(c: &mut Cpu) {
    let state = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if ov_state_overlay_update(c, state).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn net_hook_dtor_adapter(c: &mut Cpu) {
    adapt_dtor(c, fe_net_hook_dtor);
}

fn net_hook2_dtor_adapter(c: &mut Cpu) {
    adapt_dtor(c, fe_net_hook2_dtor);
}

fn adapt_dtor(c: &mut Cpu, body: fn(&mut Cpu, u64, u64) -> Flow) {
    let (object, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if body(c, object, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn clear_color_adapter(c: &mut Cpu) {
    let (graphics, color) = (abi::arg(c, 0), abi::arg(c, 1));
    ps2_graphics_man_set_clear_color(c, graphics, color);
    abi::ret(c);
}

fn irradiance_free_adapter(c: &mut Cpu) {
    let database = abi::arg(c, 0);
    let ra = c.g[RA][0];
    if irradiance_free(c, database).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn start_event_adapter(c: &mut Cpu) {
    let (object, event) = (abi::arg(c, 0), abi::arg(c, 1) as i8);
    let ra = c.g[RA][0];
    if let Ok(result) = ui_object_start_event_thread(c, object, event) {
        abi::set_ret(c, u32::from(result));
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001f_3700, lodge_ctor_adapter, "cFEStateLodge_ctor"),
    (0x0026_3678, net_hook_dtor_adapter, "FENetHook_dtor"),
    (0x0026_39b0, net_hook2_dtor_adapter, "FENetHook2_dtor"),
    (
        0x0038_9098,
        clear_color_adapter,
        "PS2GraphicsMan_SetClearColor",
    ),
    (0x0038_adb0, irradiance_free_adapter, "Irradiance_Free"),
    (
        0x0039_ffa0,
        start_event_adapter,
        "UIObject_StartEventThread",
    ),
];

/// Boundary-preserving candidates only; retain their installed legacy bodies.
pub const OPEN: &[(u32, GuestFn, &str)] = &[
    (0x0020_d190, pda_close_adapter, "OVScreenPDATemplate_Close"),
    (
        0x0020_e900,
        overlay_update_adapter,
        "cOVStateOverlay_Update",
    ),
    (0x0025_5898, comm_destroy_adapter, "cCommSystem_Destroy"),
    (0x0026_1008, buddy_destroy_adapter, "BuddyMan_Destroy"),
    (0x0026_6cd8, voip_destroy_adapter, "cVoipMan_Destroy"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f230;
    const MAGIC: u32 = 0x6e13_0014;
    const BASE: u32 = DATA + 0x560000;
    const ENTRY: u32 = BASE;
    const CASE: u32 = BASE + 4;
    const COUNT: u32 = BASE + 8;
    const UNWIND_AT: u32 = BASE + 12;
    const RESULT: u32 = BASE + 16;
    const OUTCOME: u32 = BASE + 24;
    const MUTATE: u32 = BASE + 28;
    const JOURNAL: u32 = BASE + 0x100;
    const OBJECT: u32 = BASE + 0x2000;
    const ENGINE: u32 = BASE + 0x2100;
    const ENGINE2: u32 = BASE + 0x2200;
    const MODULE: u32 = BASE + 0x2300;
    const MODULE2: u32 = BASE + 0x2400;
    const APP: u32 = BASE + 0x2500;
    const BUDDY2: u32 = BASE + 0x2600;
    const BUDDY3: u32 = BASE + 0x2700;
    const BUDDY4: u32 = BASE + 0x2800;
    const PAD: u32 = BASE + 0x2900;
    const PAD2: u32 = BASE + 0x2a00;
    const SCREEN: u32 = BASE + 0x2b00;
    const PLAYBACK: u32 = BASE + 0x2c00;
    const EVENTS: u32 = BASE + 0x3000;
    const COLOR: u32 = BASE + 0x10000;
    const DATABASE: u32 = BASE + 0x5000;
    const INDEX: u32 = BASE + 0x6000;
    const DATA_BLOCK: u32 = BASE + 0x6100;
    const DATA_BLOCK2: u32 = BASE + 0x6200;
    const GRAPHICS: u32 = BASE + 0x8000;
    const UI_STATE_CTOR: u32 = 0x0039_e2a0;
    const BE_INSTANCE: u32 = 0x0014_dc80;
    const PAD_MASK: u32 = 0x001a_1cb8;
    const UI_STATE_UPDATE: u32 = 0x0039_e510;
    const DELETE: u32 = 0x0031_7e50;
    const FREE: u32 = 0x0031_7e98;
    const FIXUNSSFSI: u32 = 0x0041_39f8;
    const START_PLAYBACK: u32 = 0x0039_c870;
    const LIST_CTOR: u32 = 0x0039_77e8;
    const ALLOCATE: u32 = 0x0031_7d70;
    const PUSH_BACK: u32 = 0x0039_7910;
    const MUTEX_LOCK: u32 = 0x003e_5700;
    const MUTEX_UNLOCK: u32 = 0x003e_5760;
    const FREE_INTERNAL: u32 = 0x0031_9b48;
    const FE_INPUT_TABLE: u32 = 0x0046_d1d0;
    const SET_PORT: u32 = 0x0018_0478;
    const HAS_BINDING: u32 = 0x0018_0498;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | [0, 0x1234_5678_0000_0000, 0xffff_ffff_0000_0000][seed as usize % 3]
    }

    fn record(c: &mut Cpu, target: u32, arguments: &[usize]) -> (u64, u32) {
        let first = c.g[A0][0];
        let index = c.bus.read32(COUNT);
        assert!(index < 32, "bounded menu lifetime fixture");
        c.bus.write32(COUNT, index + 1);
        let at = JOURNAL + index * 0x80;
        c.bus.write32(at, target);
        let mut hash = fakes::mix(u64::from(target) ^ u64::from(index) << 32);
        for &i in arguments {
            let value = c.g[A0 + i][0];
            c.bus.write64(at + 8 + i as u32 * 8, value);
            hash = fakes::mix(hash ^ value.rotate_left(i as u32 * 7));
        }
        for (i, offset) in [
            STATE_VTABLE,
            STATE_NAME,
            STATE_ENGINE,
            STATE_PAD_MASK,
            STATE_USER,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(OBJECT + offset);
            c.bus.write32(at + 0x40 + i as u32 * 4, value);
        }
        fakes::fake_call(c, target);
        if c.bus.read32(CASE) & 1 != 0 {
            for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.g[reg][0] = fakes::mix(hash ^ i as u64);
            }
            for i in 0..4 {
                c.f[12 + i] = fakes::mix(hash ^ (i + 8) as u64) as u32;
            }
        }
        c.g[V0][0] = hash;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
        (first, index)
    }

    fn answer(c: &mut Cpu, target: u32, first: u64, index: u32) {
        let case = c.bus.read32(CASE);
        let mutate = c.bus.read32(MUTATE) != 0;
        match target {
            LIST_CTOR => {
                let list = first as u32;
                c.bus.write32(list, list);
                c.bus.write32(list + 4, list + 0xc);
                c.bus.write32(list + 0xc, list);
                c.bus.write32(list + 0x10, list + 0xc);
            }
            BE_INTERFACE => c.g[V0][0] = wide(case, MODULE),
            PLAYER_INDEX => {
                c.g[V0][0] = wide(case, [0, 1, 7, 8, 31, 32, 255][case as usize % 7]);
                if mutate {
                    c.bus.write32(OBJECT + STATE_ENGINE, ENGINE2);
                    c.bus.write8(OBJECT + STATE_USER, 0x7d);
                }
            }
            REMOVE_NODE => {
                // Only the real null and remove-then-null paths are bounded.
                // No invented vtable target stands in for cPDATemplate.
                c.bus.write32(global(c, PDA_TEMPLATE_GP), 0);
            }
            UPDATE_OVERLAY => {
                if mutate {
                    c.bus.write32(OBJECT + STATE_ENGINE, ENGINE2);
                    c.bus.write32(global(c, APP_GP), APP + 0x100);
                }
            }
            COMM_DTOR => {
                if mutate {
                    c.bus.write32(global(c, COMM_SYSTEM_GP), BUDDY2);
                }
            }
            BUDDY_CLEAR_LOGIN => {
                if mutate {
                    c.bus.write32(global(c, BUDDY_GP), BUDDY2);
                }
            }
            BUDDY_CLEAR_MESSAGES => {
                if mutate {
                    c.bus.write32(global(c, BUDDY_GP), BUDDY3);
                }
            }
            BUDDY_DISCONNECT => {
                if mutate {
                    c.bus
                        .write32(global(c, BUDDY_GP), if case % 3 == 0 { 0 } else { BUDDY4 });
                }
            }
            BUDDY_DTOR => {
                c.bus.write32(global(c, BUDDY_GP), BUDDY2);
            }
            VOIP_DTOR => {
                if mutate {
                    c.bus.write32(global(c, VOIP_GP), BUDDY2);
                }
            }
            FREE_INTERNAL => {
                let entry = c.bus.read32(ENTRY);
                if entry == 0x0038_adb0 && first as u32 == INDEX && mutate {
                    c.bus.write32(
                        DATABASE + IRRADIANCE_DATA,
                        if case % 3 == 0 { 0 } else { DATA_BLOCK2 },
                    );
                    c.bus.write32(DATABASE + IRRADIANCE_LOADED, 0);
                }
                if entry == 0x0026_3678 {
                    assert_eq!(c.bus.read32(OBJECT + INTERFACE_VTABLE), CONNECTION_TABLE);
                }
                if entry == 0x0026_39b0 {
                    assert_eq!(
                        c.bus.read32(OBJECT + GAME_CONNECTION_VTABLE),
                        GAME_CONNECTION_TABLE
                    );
                }
            }
            ALLOCATE => {
                c.g[V0][0] = wide(case, PLAYBACK);
                if mutate {
                    c.bus.write32(OBJECT + OBJECT_SCREEN, SCREEN + 0x100);
                }
            }
            PUSH_BACK => {
                assert_eq!(first as u32, SCREEN + 0x18);
                let at = JOURNAL + index * 0x80;
                for (i, offset) in [0, 4, 8, 0xc, 0x10].into_iter().enumerate() {
                    let value = c.bus.read32(PLAYBACK + offset);
                    c.bus.write32(at + 0x58 + i as u32 * 4, value);
                }
            }
            HAS_BINDING => c.g[V0][0] = 0,
            _ => {}
        }
    }

    macro_rules! fake {
        ($name:ident, $previous:ident, $target:expr, $old:path, $arguments:expr) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);

            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $old);
                }
                let (first, index) = record(c, $target, $arguments);
                answer(c, $target, first, index);
            }
        };
    }

    fake!(
        fake_list_ctor,
        PREV_LIST_CTOR,
        LIST_CTOR,
        ee::s13::f_003977e8__generated,
        &[0]
    );
    fake!(
        fake_interface,
        PREV_INTERFACE,
        BE_INTERFACE,
        ee::s01::f_0014dd58__generated,
        &[1]
    );
    fake!(
        fake_index,
        PREV_INDEX,
        PLAYER_INDEX,
        ee::s01::f_00147318__generated,
        &[0, 1]
    );
    fake!(
        fake_remove,
        PREV_REMOVE,
        REMOVE_NODE,
        ee::s13::f_00397740__generated,
        &[0]
    );
    fake!(
        fake_overlay,
        PREV_OVERLAY,
        UPDATE_OVERLAY,
        ee::s06::f_00231840__generated,
        &[0, 1]
    );
    fake!(
        fake_comm,
        PREV_COMM,
        COMM_DTOR,
        ee::s06::f_002559b0__generated,
        &[0, 1]
    );
    fake!(
        fake_buddy_login,
        PREV_BUDDY_LOGIN,
        BUDDY_CLEAR_LOGIN,
        ee::s06::f_00261058__generated,
        &[0]
    );
    fake!(
        fake_buddy_messages,
        PREV_BUDDY_MESSAGES,
        BUDDY_CLEAR_MESSAGES,
        ee::s06::f_00261070__generated,
        &[0]
    );
    fake!(
        fake_buddy_disconnect,
        PREV_BUDDY_DISCONNECT,
        BUDDY_DISCONNECT,
        ee::s06::f_00261408__generated,
        &[0]
    );
    fake!(
        fake_buddy_dtor,
        PREV_BUDDY_DTOR,
        BUDDY_DTOR,
        ee::s07::f_002689b8__generated,
        &[0, 1]
    );
    fake!(
        fake_voip,
        PREV_VOIP,
        VOIP_DTOR,
        ee::s07::f_00266d10__generated,
        &[0, 1]
    );
    fake!(
        fake_lock,
        PREV_LOCK,
        MUTEX_LOCK,
        ee::s14::f_003e5700__generated,
        &[0]
    );
    fake!(
        fake_free,
        PREV_FREE,
        FREE_INTERNAL,
        ee::s10::f_00319b48__generated,
        &[0]
    );
    fake!(
        fake_unlock,
        PREV_UNLOCK,
        MUTEX_UNLOCK,
        ee::s14::f_003e5760__generated,
        &[0]
    );
    fake!(
        fake_allocate,
        PREV_ALLOCATE,
        ALLOCATE,
        ee::s10::f_00317d70__generated,
        &[0, 1, 2, 3]
    );
    fake!(
        fake_push_back,
        PREV_PUSH_BACK,
        PUSH_BACK,
        ee::s13::f_00397910__generated,
        &[0, 1]
    );
    fake!(
        fake_set_port,
        PREV_SET_PORT,
        SET_PORT,
        ee::s02::f_00180478__generated,
        &[0, 1]
    );
    fake!(
        fake_binding,
        PREV_BINDING,
        HAS_BINDING,
        ee::s02::f_00180498__generated,
        &[0]
    );

    macro_rules! owned {
        ($name:ident, $previous:ident, $old:path, |$c:ident| $body:expr) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);

            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back($c, &$previous, $old);
                }
                let ra = $c.g[RA][0];
                let result: Result<Option<u64>, Unwound> = $body;
                if let Ok(result) = result {
                    if let Some(result) = result {
                        $c.g[V0][0] = result;
                    }
                    $c.g[RA][0] = ra;
                    abi::ret($c);
                }
            }
        };
    }

    owned!(owned_ctor, PREV_CTOR, ee::s13::f_0039e2a0__generated, |c| {
        let (state, engine) = (abi::arg64(c, 0), abi::arg64(c, 1));
        crate::ui_boundaries::ui_state_ctor(c, state, engine).map(Some)
    });
    owned!(owned_be, PREV_BE, ee::s01::f_0014dc80__generated, |c| {
        crate::profile_support::be_library_get_instance(c).map(Some)
    });
    owned!(owned_mask, PREV_MASK, ee::s03::f_001a1cb8__generated, |c| {
        let (module, player, mask) = (abi::arg(c, 0), abi::arg(c, 1) as i8, abi::arg(c, 2) as u8);
        crate::fereal::fe_module_set_player_pad_mask(c, module, player, mask);
        Ok(None)
    });
    owned!(
        owned_update,
        PREV_UPDATE,
        ee::s13::f_0039e510__generated,
        |c| {
            let state = abi::arg64(c, 0);
            crate::widget_support::ui_state_update(c, state).map(|()| None)
        }
    );
    owned!(
        owned_delete,
        PREV_DELETE,
        ee::s10::f_00317e50__generated,
        |c| {
            let block = abi::arg64(c, 0);
            ssx3_game_mem::delete::builtin_delete(c, block).map(|()| None)
        }
    );
    owned!(
        owned_free,
        PREV_MEM_FREE,
        ee::s10::f_00317e98__generated,
        |c| {
            let block = abi::arg64(c, 0);
            ssx3_game_mem::delete::ea_mem_free(c, block).map(|()| None)
        }
    );
    owned!(owned_fix, PREV_FIX, ee::s15::f_004139f8__generated, |c| {
        Ok(Some(sx(ssx3_game_sys::softfp::fixunssfsi(c.f[12]))))
    });
    owned!(
        owned_playback,
        PREV_PLAYBACK,
        ee::s13::f_0039c870__generated,
        |c| {
            let (screen, frame, flags) =
                (abi::arg64(c, 0), abi::arg(c, 1) as u16, abi::arg64(c, 2));
            crate::ui_boundaries::ui_screen_start_thread(c, screen, frame, flags).map(Some)
        }
    );

    fn map(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            UI_STATE_CTOR | BE_INSTANCE | PAD_MASK | UI_STATE_UPDATE | DELETE | FREE
            | FIXUNSSFSI | START_PLAYBACK => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(CASE, seed);
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write64(RESULT, 0);
        c.bus.write32(OUTCOME, 0);
        c.bus.write32(MUTATE, (seed / 2) & 1);
        c.g[A0][0] = wide(seed, OBJECT);
        c.g[A1][0] = wide(seed + 1, ENGINE);
        for (i, reg) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = wide(seed + i as u32, 0x8172_6345 ^ seed ^ i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3f01_2345 ^ seed.rotate_left(i as u32 * 3);
        }
        c.bus.write32(OBJECT + STATE_ENGINE, ENGINE);
        c.bus.write8(OBJECT + STATE_PAD_MASK, 0xff);
        c.bus.write32(ENGINE, MODULE);
        c.bus.write32(ENGINE2, MODULE2);
        c.bus.write32(ENGINE + 0xc, PAD);
        c.bus.write32(ENGINE2 + 0xc, PAD2);
        c.bus.write32(PAD + INTERFACE_VTABLE, FE_INPUT_TABLE);
        c.bus.write32(PAD2 + INTERFACE_VTABLE, FE_INPUT_TABLE);
        assert_eq!(c.bus.read32(FE_INPUT_TABLE + 0x164), SET_PORT);
        assert_eq!(c.bus.read32(FE_INPUT_TABLE + 0x16c), HAS_BINDING);
        c.bus.write32(global(c, -0x1f04), MODULE);
        c.bus.write32(global(c, APP_GP), APP);
        c.bus.write32(APP + APP_MODULE, MODULE);
        c.bus.write32(global(c, PDA_TEMPLATE_GP), 0);
        c.bus.write32(global(c, COMM_SYSTEM_GP), OBJECT);
        c.bus.write32(global(c, BUDDY_GP), OBJECT);
        c.bus.write32(global(c, VOIP_GP), OBJECT);

        macro_rules! hook {
            ($shard:ident, $slot:ident, $function:ident, $previous:ident) => {
                fakes::hook(addr_of_mut!(ee::$shard::$slot), $function, &$previous);
            };
        }
        hook!(s13, OVERRIDE_0039E2A0, owned_ctor, PREV_CTOR);
        hook!(s01, OVERRIDE_0014DC80, owned_be, PREV_BE);
        hook!(s03, OVERRIDE_001A1CB8, owned_mask, PREV_MASK);
        hook!(s13, OVERRIDE_0039E510, owned_update, PREV_UPDATE);
        hook!(s10, OVERRIDE_00317E50, owned_delete, PREV_DELETE);
        hook!(s10, OVERRIDE_00317E98, owned_free, PREV_MEM_FREE);
        hook!(s15, OVERRIDE_004139F8, owned_fix, PREV_FIX);
        hook!(s13, OVERRIDE_0039C870, owned_playback, PREV_PLAYBACK);
        hook!(s13, OVERRIDE_003977E8, fake_list_ctor, PREV_LIST_CTOR);
        hook!(s01, OVERRIDE_0014DD58, fake_interface, PREV_INTERFACE);
        hook!(s01, OVERRIDE_00147318, fake_index, PREV_INDEX);
        hook!(s13, OVERRIDE_00397740, fake_remove, PREV_REMOVE);
        hook!(s06, OVERRIDE_00231840, fake_overlay, PREV_OVERLAY);
        hook!(s06, OVERRIDE_002559B0, fake_comm, PREV_COMM);
        hook!(s06, OVERRIDE_00261058, fake_buddy_login, PREV_BUDDY_LOGIN);
        hook!(
            s06,
            OVERRIDE_00261070,
            fake_buddy_messages,
            PREV_BUDDY_MESSAGES
        );
        hook!(
            s06,
            OVERRIDE_00261408,
            fake_buddy_disconnect,
            PREV_BUDDY_DISCONNECT
        );
        hook!(s07, OVERRIDE_002689B8, fake_buddy_dtor, PREV_BUDDY_DTOR);
        hook!(s07, OVERRIDE_00266D10, fake_voip, PREV_VOIP);
        hook!(s14, OVERRIDE_003E5700, fake_lock, PREV_LOCK);
        hook!(s10, OVERRIDE_00319B48, fake_free, PREV_FREE);
        hook!(s14, OVERRIDE_003E5760, fake_unlock, PREV_UNLOCK);
        hook!(s10, OVERRIDE_00317D70, fake_allocate, PREV_ALLOCATE);
        hook!(s13, OVERRIDE_00397910, fake_push_back, PREV_PUSH_BACK);
        hook!(s02, OVERRIDE_00180478, fake_set_port, PREV_SET_PORT);
        hook!(s02, OVERRIDE_00180498, fake_binding, PREV_BINDING);
    }

    fn finish(c: &mut Cpu, ra: u32, returns_value: bool) {
        if c.pc == ra {
            c.bus.write32(OUTCOME, 1);
            if returns_value {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        } else {
            c.bus.write32(OUTCOME, c.pc);
        }
    }

    macro_rules! oracle {
        ($old:ident, $new:ident, $generated:path, $adapter:ident, $result:expr) => {
            fn $old(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                $generated(c);
                finish(c, ra, $result);
            }

            fn $new(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                $adapter(c);
                finish(c, ra, $result);
            }
        };
    }

    oracle!(
        old_lodge,
        new_lodge,
        ee::s04::f_001f3700__generated,
        lodge_ctor_adapter,
        true
    );
    oracle!(
        old_pda,
        new_pda,
        ee::s05::f_0020d190__generated,
        pda_close_adapter,
        false
    );
    oracle!(
        old_overlay,
        new_overlay,
        ee::s05::f_0020e900__generated,
        overlay_update_adapter,
        false
    );
    oracle!(
        old_comm,
        new_comm,
        ee::s06::f_00255898__generated,
        comm_destroy_adapter,
        false
    );
    oracle!(
        old_buddy,
        new_buddy,
        ee::s06::f_00261008__generated,
        buddy_destroy_adapter,
        false
    );
    oracle!(
        old_net,
        new_net,
        ee::s07::f_00263678__generated,
        net_hook_dtor_adapter,
        false
    );
    oracle!(
        old_net2,
        new_net2,
        ee::s07::f_002639b0__generated,
        net_hook2_dtor_adapter,
        false
    );
    oracle!(
        old_voip,
        new_voip,
        ee::s07::f_00266cd8__generated,
        voip_destroy_adapter,
        false
    );
    oracle!(
        old_color,
        new_color,
        ee::s12::f_00389098__generated,
        clear_color_adapter,
        false
    );
    oracle!(
        old_irradiance,
        new_irradiance,
        ee::s12::f_0038adb0__generated,
        irradiance_free_adapter,
        false
    );
    oracle!(
        old_event,
        new_event,
        ee::s13::f_0039ffa0__generated,
        start_event_adapter,
        true
    );

    #[test]
    fn c_fe_state_lodge_ctor_boundary() {
        // No module/module, callback-replaced engine, masked shifts, full-width
        // self/result, and unwind at each of the three external calls.
        fakes::boundary_mapped(
            old_lodge,
            new_lodge,
            84,
            &|c, seed| {
                setup(c, seed, 0x001f_3700);
                if seed % 3 == 0 {
                    c.bus.write32(ENGINE, 0);
                    c.bus.write32(ENGINE2, 0);
                }
                if seed / 28 != 0 {
                    c.bus.write32(UNWIND_AT, (seed / 7) % 3);
                }
            },
            map,
            &[],
        );
    }

    #[test]
    fn ov_screen_pda_template_close_boundary() {
        // Null and removal clearing the singleton; the real dynamic destructor
        // branch remains OPEN until its production class/table is assigned.
        fakes::boundary_mapped(
            old_pda,
            new_pda,
            12,
            &|c, seed| {
                setup(c, seed, 0x0020_d190);
                if seed % 3 != 0 {
                    c.bus.write32(global(c, PDA_TEMPLATE_GP), OBJECT);
                }
                if seed % 3 == 2 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
            map,
            &[],
        );
    }

    #[test]
    fn ov_state_overlay_update_boundary() {
        // Update-before-input, callback-replaced state engine, two unavailable
        // input ports, and unwinds at the overlay and each input callback.
        fakes::boundary_mapped(
            old_overlay,
            new_overlay,
            30,
            &|c, seed| {
                setup(c, seed, 0x0020_e900);
                if seed >= 10 {
                    c.bus.write32(UNWIND_AT, seed % 5);
                }
            },
            map,
            &[],
        );
    }

    #[test]
    fn c_comm_system_destroy_boundary() {
        // Null, deletion, singleton changed by deletion, and unwind.
        fakes::boundary_mapped(
            old_comm,
            new_comm,
            16,
            &|c, seed| {
                setup(c, seed, 0x0025_5898);
                if seed % 4 == 0 {
                    c.bus.write32(global(c, COMM_SYSTEM_GP), 0);
                } else if seed % 4 == 3 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
            map,
            &[],
        );
    }

    #[test]
    fn buddy_man_destroy_boundary() {
        // Absent, reload after every callback, disconnect clearing the object,
        // optional deletion, live-lane preservation/clobbers, all four unwinds.
        fakes::boundary_mapped(
            old_buddy,
            new_buddy,
            48,
            &|c, seed| {
                setup(c, seed, 0x0026_1008);
                if seed % 8 == 0 {
                    c.bus.write32(global(c, BUDDY_GP), 0);
                }
                if seed >= 24 {
                    c.bus.write32(UNWIND_AT, seed % 4);
                }
            },
            map,
            &[],
        );
    }

    fn setup_dtor(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.g[A1][0] = wide(seed + 1, seed % 4);
        if seed >= 12 {
            c.bus.write32(UNWIND_AT, seed % 3);
        }
    }

    #[test]
    fn fe_net_hook_dtor_boundary() {
        // Flags 0..3, wide self/flags, table-before-delete, all free unwinds.
        fakes::boundary_mapped(
            old_net,
            new_net,
            24,
            &|c, seed| {
                setup_dtor(c, seed, 0x0026_3678);
            },
            map,
            &[],
        );
    }

    #[test]
    fn fe_net_hook2_dtor_boundary() {
        // Same deletion branches with the distinct +0x14 interface layout.
        fakes::boundary_mapped(
            old_net2,
            new_net2,
            24,
            &|c, seed| {
                setup_dtor(c, seed, 0x0026_39b0);
            },
            map,
            &[],
        );
    }

    #[test]
    fn c_voip_man_destroy_boundary() {
        // Null, deletion, callback-replaced singleton and unwind.
        fakes::boundary_mapped(
            old_voip,
            new_voip,
            16,
            &|c, seed| {
                setup(c, seed, 0x0026_6cd8);
                if seed % 4 == 0 {
                    c.bus.write32(global(c, VOIP_GP), 0);
                } else if seed % 4 == 3 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
            map,
            &[],
        );
    }

    #[test]
    fn ps2_graphics_man_set_clear_color_boundary() {
        // Component boundaries, negative/large/subnormal/nonfinite inputs,
        // packed unaligned-to-eight inputs, and output/input aliases.
        const VALUES: [u32; 16] = [
            0,
            0x8000_0000,
            0x3f80_0000,
            0x3f00_0000,
            0x3b80_8080,
            0x3b80_8081,
            0xbf80_0000,
            0x4000_0000,
            1,
            0x007f_ffff,
            0x7f7f_ffff,
            0xff7f_ffff,
            0x7f80_0000,
            0xff80_0000,
            0x7fc0_0001,
            0x3f7f_ffff,
        ];
        fakes::boundary_mapped(
            old_color,
            new_color,
            64,
            &|c, seed| {
                setup(c, seed, 0x0038_9098);
                let color = COLOR + (seed % 2) * 4;
                let output = if seed % 4 == 0 {
                    color + (seed % 3) * 4
                } else {
                    GRAPHICS + CLEAR_COLOR
                };
                c.g[A0][0] = wide(seed, output.wrapping_sub(CLEAR_COLOR));
                c.g[A1][0] = wide(seed + 1, color);
                for i in 0..3 {
                    c.bus.write32(
                        color + i * 4,
                        VALUES[(seed + i * 5) as usize % VALUES.len()],
                    );
                }
            },
            map,
            &[],
        );
    }

    #[test]
    fn irradiance_free_boundary() {
        // Not loaded; every nullable buffer combination; first free changing
        // the second pointer/loaded flag; and every inner free-call unwind.
        fakes::boundary_mapped(
            old_irradiance,
            new_irradiance,
            96,
            &|c, seed| {
                setup(c, seed, 0x0038_adb0);
                c.g[A0][0] = wide(seed, DATABASE);
                c.bus
                    .write32(DATABASE + IRRADIANCE_LOADED, u32::from(seed % 8 != 0));
                c.bus.write32(
                    DATABASE + IRRADIANCE_INDEX,
                    if seed & 1 != 0 { INDEX } else { 0 },
                );
                c.bus.write32(
                    DATABASE + IRRADIANCE_DATA,
                    if seed & 2 != 0 { DATA_BLOCK } else { 0 },
                );
                if seed >= 40 {
                    c.bus.write32(UNWIND_AT, (seed / 8) % 6);
                }
            },
            map,
            &[],
        );
    }

    #[test]
    fn ui_object_start_event_thread_boundary() {
        // No table, missing entry, no screen, signed event indices including
        // -128/-1/127, playback allocation mutation and both callback unwinds.
        fakes::boundary_mapped(
            old_event,
            new_event,
            64,
            &|c, seed| {
                setup(c, seed, 0x0039_ffa0);
                let event = [-128i8, -1, 0, 1, 127][seed as usize % 5];
                c.g[A1][0] = wide(seed + 1, event as i32 as u32);
                c.bus.write32(
                    OBJECT + OBJECT_EVENTS,
                    if seed % 8 == 0 { 0 } else { EVENTS },
                );
                c.bus.write32(
                    OBJECT + OBJECT_SCREEN,
                    if seed % 8 == 2 { 0 } else { SCREEN },
                );
                let at = EVENTS.wrapping_add((i32::from(event) as u32).wrapping_mul(2));
                c.bus.write16(
                    at,
                    if seed % 8 == 1 {
                        0xffff
                    } else {
                        (seed * 997) as u16
                    },
                );
                c.bus.write32(PLAYBACK + 0x10, 0xfffc_0000 | seed);
                if seed >= 32 {
                    c.bus.write32(UNWIND_AT, seed % 2);
                }
            },
            map,
            &[],
        );
    }
}
