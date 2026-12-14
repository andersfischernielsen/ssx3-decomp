//! Rewards-list popup actions and map selection, retaining only live UI compatibility fields.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::widget_support::ui_object_set_color_virtual;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const STATE_ENGINE: u32 = 0x10;
const STATE_SCREEN: u32 = 0x40;
const STATE_VTABLE: u32 = 0x08;
const OVERLAY_ID: u32 = 0x98;
const OVERLAY_SCREEN: u32 = 0x48;
const OVERLAY_PREVIOUS_SCREEN: u32 = 0x4c;
const OVERLAY_PENDING: u32 = 0x54;
const OVERLAY_FRAME: u32 = 0x58;
const WIDGET_SELECTION: u32 = 0x18;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STATES: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 0x04;
const CUSTOM_CREATE_SLOT: u32 = 0x20;
const CUSTOM_PREVIOUS_SLOT: u32 = 0x28;
const VIRTUAL_FUNCTION: u32 = 0x04;
const LOCATION_SEGMENT_ID: u32 = 0x54;
const MAP_STYLE_GP: i32 = -0xb5c;
const MAP_PEAK_GP: i32 = -0xb4c;

const SCREEN_NAME: u64 = 0x0047_04b8;
const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const OVERLAY_INIT: u32 = 0x0020_a380;
const BE_INSTANCE: u32 = 0x0014_dc80;
const BE_INTERFACE: u32 = 0x0014_dd58;
const BE_LOCATION: u32 = 0x0014_4bc0;
const SWITCH_STATE: u32 = 0x0039_f400;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const OVERLAY_VTABLE: u32 = 0x0047_4e08;
const REWARDS_VTABLE: u32 = 0x0047_21e0;
const OVERLAY_DEFAULT_FRAME: u32 = 0x004a_2088;
const RACE_LOCATIONS: u32 = 0x0047_81d0;
const FREESTYLE_LOCATIONS: u32 = 0x0047_86e0;
const FREERIDE_LOCATIONS: u32 = 0x0047_8d38;
const EVENT_RECORD_BYTES: u32 = 0x6c;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

// Pointer/hash results and the callers' object arguments can occupy the whole register.
fn call_wide(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn popup_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let name = call_wide(c, STR_HASH, &[SCREEN_NAME])?;
    let screen = call_wide(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        call_wide(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    call_wide(c, OVERLAY_INIT, &[this])?;
    Ok(())
}

pub fn event_select_init(c: &mut Cpu, globals: u32) -> Flow {
    let style = c.lw(globals.wrapping_add_signed(MAP_STYLE_GP));
    if style >= 2 {
        let library = call_wide(c, BE_INSTANCE, &[])?;
        let interface = call_wide(c, BE_INTERFACE, &[library, 0])?;
        let location = call_wide(c, BE_LOCATION, &[interface])?;
        let peak = c.lw(field(location, LOCATION_SEGMENT_ID));
        c.sw(globals.wrapping_add_signed(MAP_PEAK_GP), peak);
    }
    Ok(())
}

pub fn event_record(c: &mut Cpu, dst: u64, peak: u32, goal: u32, kind: u64) -> u64 {
    let table = match kind {
        0 => Some((RACE_LOCATIONS, 0x1b0u32)),
        1 => Some((FREESTYLE_LOCATIONS, 0x21cu32)),
        2 => Some((FREERIDE_LOCATIONS, 0x360u32)),
        _ => None,
    };
    let source = table.map_or(RACE_LOCATIONS, |(base, stride)| {
        base.wrapping_add(peak.wrapping_mul(stride))
            .wrapping_add(goal.wrapping_mul(EVENT_RECORD_BYTES))
    });
    let aligned = (source | dst as u32) & 7 == 0;
    // Load each complete block before publishing it: a destination can overlap the table.
    for block in 0..3 {
        let source = source.wrapping_add(block * 0x20);
        let target = (dst as u32).wrapping_add(block * 0x20);
        let words: [u64; 4] = std::array::from_fn(|i| {
            let at = source.wrapping_add(i as u32 * 8);
            if aligned {
                c.ld(at)
            } else {
                Addr(at).read_u64_unaligned(c)
            }
        });
        for (i, word) in words.into_iter().enumerate() {
            let at = target.wrapping_add(i as u32 * 8);
            if aligned {
                c.sd(at, word);
            } else {
                Addr(at).write_u64_unaligned(c, word);
            }
        }
    }
    let last = Addr(source.wrapping_add(0x60)).read_u64_unaligned(c);
    let final_word = c.lw(source.wrapping_add(0x68));
    Addr((dst as u32).wrapping_add(0x60)).write_u64_unaligned(c, last);
    c.sw((dst as u32).wrapping_add(0x68), final_word);
    dst
}

fn custom_state(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    selection: u64,
    slot: u32,
) -> Result<u64, Unwound> {
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    let vtable = c.lw(field(custom, CUSTOM_VTABLE));
    let entry = field(vtable, slot);
    let delta = c.lh(entry) as u32;
    let target = c.lw(entry.wrapping_add(VIRTUAL_FUNCTION)) as u32;
    call_wide(
        c,
        target,
        &[
            sx((custom as u32).wrapping_add(delta)),
            this,
            selection,
            custom,
        ],
    )
}

pub fn popup_action(c: &mut Cpu, this: u64, item: u64, event: u64) -> Flow {
    if item == 0 {
        return Ok(());
    }
    match event {
        5 => {
            ui_object_set_color_virtual(c, item, [1.0, 1.0, 0.0, 0.0])?;
            let selection = c.lw(field(item, WIDGET_SELECTION));
            let next = if selection == 1 {
                let engine = c.lw(field(this, STATE_ENGINE));
                custom_state(c, this, engine, 1, CUSTOM_CREATE_SLOT)?
            } else {
                0
            };
            let engine = c.lw(field(this, STATE_ENGINE));
            call_wide(c, SWITCH_STATE, &[sx(field(engine, ENGINE_STATES)), next])?;
        }
        6 => {
            let engine = c.lw(field(this, STATE_ENGINE));
            let selection = c.lw(field(item, WIDGET_SELECTION));
            let next = custom_state(c, this, engine, selection, CUSTOM_PREVIOUS_SLOT)?;
            if next != 0 {
                let engine = c.lw(field(this, STATE_ENGINE));
                call_wide(c, SWITCH_STATE, &[sx(field(engine, ENGINE_STATES)), next])?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn init_overlay_fields(c: &mut Cpu, this: u64, overlay: u64) {
    c.sw(field(this, OVERLAY_ID), overlay);
    c.sw(field(this, OVERLAY_SCREEN), 0);
    c.sw(field(this, STATE_VTABLE), OVERLAY_VTABLE as u64);
    c.sw(field(this, OVERLAY_PREVIOUS_SCREEN), 0);
    c.sw(field(this, OVERLAY_PENDING), 0);
    let frame = c.lhu(OVERLAY_DEFAULT_FRAME);
    c.sw(field(this, STATE_VTABLE), REWARDS_VTABLE as u64);
    c.sh(field(this, OVERLAY_FRAME), frame);
}

pub fn popup_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call_wide(c, UI_STATE_CTOR, &[this, 0])?;
    init_overlay_fields(c, this, 0);
    Ok(this)
}

pub fn popup_ctor_with_engine(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    overlay: u64,
) -> Result<u64, Unwound> {
    call_wide(c, UI_STATE_CTOR, &[this, engine, overlay])?;
    init_overlay_fields(c, this, overlay);
    Ok(this)
}

pub fn popup_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, STATE_VTABLE), OVERLAY_VTABLE as u64);
    call_wide(c, UI_STATE_DTOR, &[this, flags])?;
    Ok(())
}

fn popup_init_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    if popup_init(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn event_select_init_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let globals = c.g[GP][0] as u32;
    if event_select_init(c, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn event_record_a(c: &mut Cpu) {
    let dst = abi::arg64(c, 0);
    let peak = abi::arg64(c, 1) as u32;
    let goal = abi::arg64(c, 2) as u32;
    let kind = abi::arg64(c, 3);
    c.g[V0][0] = event_record(c, dst, peak, goal, kind);
    abi::ret(c);
}

fn popup_action_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let item = abi::arg64(c, 1);
    let event = abi::arg64(c, 2);
    if popup_action(c, this, item, event).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn popup_ctor_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    if let Ok(value) = popup_ctor(c, this) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn popup_ctor_with_engine_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let engine = abi::arg64(c, 1);
    let overlay = abi::arg64(c, 2);
    if let Ok(value) = popup_ctor_with_engine(c, this, engine, overlay) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn popup_dtor_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let flags = abi::arg64(c, 1);
    if popup_dtor(c, this, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0020_0218, popup_init_a, "OVScreenRewardsListPopup_Init"),
    (0x0020_06b8, event_select_init_a, "EventSelect_ctor"),
    (0x0020_0388, event_record_a, "EventSelect_GetEventRecord"),
    (
        0x0020_0288,
        popup_action_a,
        "OVScreenRewardsListPopup_OnWidgetAction",
    ),
    (0x0022_2100, popup_ctor_a, "OVScreenRewardsListPopup_ctor"),
    (
        0x0022_2160,
        popup_ctor_with_engine_a,
        "OVScreenRewardsListPopup_ctor_2",
    ),
    (0x0022_21c8, popup_dtor_a, "OVScreenRewardsListPopup_dtor"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::DATA;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f048;
    const MAGIC: u32 = 0x6e12_0007;
    const OBJECT: u32 = DATA + 0x88000;
    const ENGINE: u32 = DATA + 0x88100;
    const ENGINE_AFTER_HASH: u32 = DATA + 0x88200;
    const SCREEN: u32 = DATA + 0x88300;
    const LOCATION: u32 = DATA + 0x88400;
    const LIBRARY: u32 = DATA + 0x88500;
    const INTERFACE: u32 = DATA + 0x88600;
    const ITEM: u32 = DATA + 0x88700;
    const ITEM_TABLE: u32 = DATA + 0x88800;
    const CUSTOM_TABLE: u32 = DATA + 0x88900;
    const ENGINE_AFTER_CUSTOM: u32 = DATA + 0x88a00;
    const CUSTOM: u32 = DATA + 0x88b00;
    const VERTEX_COLORS: u32 = DATA + 0x88c00;

    const ENTRY: u32 = DATA + 0x8a000;
    const HASH_RESULT: u32 = DATA + 0x8a008;
    const SCREEN_RESULT: u32 = DATA + 0x8a010;
    const RESULT: u32 = DATA + 0x8a018;
    const LIBRARY_RESULT: u32 = DATA + 0x8a020;
    const INTERFACE_RESULT: u32 = DATA + 0x8a028;
    const LOCATION_RESULT: u32 = DATA + 0x8a030;
    const NEXT_RESULT: u32 = DATA + 0x8a038;
    const DEFAULT_FRAME: u32 = DATA + 0x8a044;
    const UNWIND_CALL: u32 = DATA + 0x8a048;
    const ACTION_PC: u32 = DATA + 0x8a04c;
    const HASH_ARGS: u32 = DATA + 0x8a100;
    const CREATE_ARGS: u32 = DATA + 0x8a140;
    const PLAY_ARGS: u32 = DATA + 0x8a180;
    const OVERLAY_ARGS: u32 = DATA + 0x8a1c0;
    const BE_ARGS: u32 = DATA + 0x8a200;
    const CUSTOM_ARGS: u32 = DATA + 0x8a280;
    const SWITCH_ARGS: u32 = DATA + 0x8a2c0;
    const CTOR_ARGS: u32 = DATA + 0x8a300;
    const DTOR_ARGS: u32 = DATA + 0x8a340;

    const REAL_OBJECT_TABLE: u32 = 0x0049_4278;
    const REAL_VECTOR_TABLE: u32 = 0x0049_41b8;
    const REAL_CUSTOM_TABLE: u32 = 0x0046_d810;
    const OBJECT_SET_COLOR: u32 = 0x003a_4af8;
    const VECTOR_SET_COLOR: u32 = 0x003a_3398;
    const CREATE_STATE: u32 = 0x001a_0830;
    const PREVIOUS_STATE: u32 = 0x001a_16c0;
    const WIDGET_VTABLE: u32 = 0x08;
    const WIDGET_COLOR_SLOT: u32 = 0x58;
    const VECTOR_ATTRIBUTES: u32 = 0x74;
    const VECTOR_COLOR_ARRAY: u32 = 0x7c;

    fn record(c: &mut Cpu, at: u32, regs: &[usize]) {
        for (i, &reg) in regs.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, c.g[reg][0]);
        }
    }

    fn clobber(c: &mut Cpu, salt: u32) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = 0xded0_0000_0000_0000 | ((salt as u64) << 8) | i as u64;
        }
        for i in 12..16 {
            c.f[i] = 0x3e00_0000 ^ salt.wrapping_mul(0x101) ^ i as u32;
        }
    }

    macro_rules! gated {
        ($fake:ident, $generated:path, $body:expr) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), $generated);
                }
                ($body)(c);
            }
        };
    }

    gated!(
        fake_hash,
        ssx3_ee::s10::f_00317670__generated,
        |c: &mut Cpu| {
            record(c, HASH_ARGS, &[A0]);
            c.bus.write32(OBJECT + STATE_ENGINE, ENGINE_AFTER_HASH);
            let answer = c.bus.read64(HASH_RESULT);
            fakes::fake_call(c, STR_HASH);
            clobber(c, STR_HASH);
            c.g[V0][0] = answer;
        }
    );

    gated!(
        fake_create,
        ssx3_ee::s13::f_00397cc0__generated,
        |c: &mut Cpu| {
            record(c, CREATE_ARGS, &[A0, A1, A2, A3]);
            c.bus.write32(OBJECT + STATE_ENGINE, ENGINE);
            let answer = c.bus.read64(SCREEN_RESULT);
            fakes::fake_call(c, CREATE_SCREEN);
            clobber(c, CREATE_SCREEN);
            c.g[V0][0] = answer;
        }
    );

    gated!(
        fake_play,
        ssx3_ee::s13::f_0039c870__generated,
        |c: &mut Cpu| {
            record(c, PLAY_ARGS, &[A0, A1, A2]);
            let published = c.bus.read32(OBJECT + STATE_SCREEN);
            c.bus.write32(PLAY_ARGS + 24, published);
            c.bus.write32(OBJECT + STATE_SCREEN, SCREEN + 8);
            fakes::fake_call(c, PLAY_FRAME);
            clobber(c, PLAY_FRAME);
        }
    );

    gated!(
        fake_overlay,
        ssx3_ee::s05::f_0020a380__generated,
        |c: &mut Cpu| {
            record(c, OVERLAY_ARGS, &[A0]);
            let published = c.bus.read32(OBJECT + STATE_SCREEN);
            c.bus.write32(OVERLAY_ARGS + 8, published);
            fakes::fake_call(c, OVERLAY_INIT);
            clobber(c, OVERLAY_INIT);
        }
    );

    gated!(
        fake_be_instance,
        ssx3_ee::s01::f_0014dc80__generated,
        |c: &mut Cpu| {
            let answer = c.bus.read64(LIBRARY_RESULT);
            fakes::fake_call(c, BE_INSTANCE);
            clobber(c, BE_INSTANCE);
            c.g[V0][0] = answer;
        }
    );

    gated!(
        fake_be_interface,
        ssx3_ee::s01::f_0014dd58__generated,
        |c: &mut Cpu| {
            record(c, BE_ARGS, &[A0, A1]);
            let answer = c.bus.read64(INTERFACE_RESULT);
            fakes::fake_call(c, BE_INTERFACE);
            clobber(c, BE_INTERFACE);
            c.g[V0][0] = answer;
        }
    );

    gated!(
        fake_be_location,
        ssx3_ee::s01::f_00144bc0__generated,
        |c: &mut Cpu| {
            record(c, BE_ARGS + 16, &[A0]);
            let answer = c.bus.read64(LOCATION_RESULT);
            fakes::fake_call(c, BE_LOCATION);
            clobber(c, BE_LOCATION);
            c.g[V0][0] = answer;
        }
    );

    gated!(
        old_object_color,
        ssx3_ee::s13::f_003a4af8__generated,
        |c: &mut Cpu| {
            ssx3_ee::s13::f_003a4af8__generated(c);
        }
    );

    gated!(
        old_vector_color,
        ssx3_ee::s13::f_003a3398__generated,
        |c: &mut Cpu| {
            ssx3_ee::s13::f_003a3398__generated(c);
        }
    );

    fn custom_call(c: &mut Cpu, target: u32) {
        // a3 is explicitly loaded by this caller, even though these implementations
        // consume only this/descriptor/action; none consumes t0-t3/f14-f15.
        record(c, CUSTOM_ARGS, &[A0, A1, A2, A3]);
        let engine = c.bus.read32(OBJECT + STATE_ENGINE);
        c.bus.write32(CUSTOM_ARGS + 32, engine);
        c.bus.write32(OBJECT + STATE_ENGINE, ENGINE_AFTER_CUSTOM);
        let answer = c.bus.read64(NEXT_RESULT);
        fakes::fake_call(c, target);
        clobber(c, target);
        c.g[V0][0] = answer;
        if c.bus.read32(UNWIND_CALL) == target {
            c.pc = 0xdead_0000;
        }
    }

    gated!(
        fake_custom_create,
        ssx3_ee::s03::f_001a0830__generated,
        |c: &mut Cpu| {
            custom_call(c, CREATE_STATE);
        }
    );

    gated!(
        fake_custom_previous,
        ssx3_ee::s03::f_001a16c0__generated,
        |c: &mut Cpu| {
            custom_call(c, PREVIOUS_STATE);
        }
    );

    gated!(
        fake_switch,
        ssx3_ee::s13::f_0039f400__generated,
        |c: &mut Cpu| {
            record(c, SWITCH_ARGS, &[A0, A1]);
            fakes::fake_call(c, SWITCH_STATE);
            clobber(c, SWITCH_STATE);
            if c.bus.read32(UNWIND_CALL) == SWITCH_STATE {
                c.pc = 0xdead_0000;
            }
        }
    );

    gated!(
        fake_ctor,
        ssx3_ee::s13::f_0039e2a0__generated,
        |c: &mut Cpu| {
            record(c, CTOR_ARGS, &[A0, A1]);
            let this = c.g[A0][0];
            c.sw(field(this, STATE_ENGINE), c.g[A1][0]);
            for offset in [
                STATE_VTABLE,
                OVERLAY_ID,
                OVERLAY_SCREEN,
                OVERLAY_PREVIOUS_SCREEN,
                OVERLAY_PENDING,
            ] {
                c.sw(field(this, offset), 0x1234_5678);
            }
            let frame = c.bus.read16(DEFAULT_FRAME);
            c.bus.write16(OVERLAY_DEFAULT_FRAME, frame);
            fakes::fake_call(c, UI_STATE_CTOR);
            clobber(c, UI_STATE_CTOR);
            c.g[V0][0] = 0xfeed_4321_0080_1000;
        }
    );

    gated!(
        fake_dtor,
        ssx3_ee::s13::f_0039e390__generated,
        |c: &mut Cpu| {
            record(c, DTOR_ARGS, &[A0, A1]);
            let this = c.g[A0][0];
            let table = c.bus.read32(field(this, STATE_VTABLE));
            c.bus.write32(DTOR_ARGS + 16, table);
            c.sw(field(this, STATE_VTABLE), 0x0049_4cc0);
            fakes::fake_call(c, UI_STATE_DTOR);
            clobber(c, UI_STATE_DTOR);
        }
    );

    fn arm(c: &mut Cpu) {
        macro_rules! install {
            ($slot:path, $fake:ident) => {
                hook(addr_of_mut!($slot), $fake, prev_cell($fake));
            };
        }
        install!(ssx3_ee::s10::OVERRIDE_00317670, fake_hash);
        install!(ssx3_ee::s13::OVERRIDE_00397CC0, fake_create);
        install!(ssx3_ee::s13::OVERRIDE_0039C870, fake_play);
        install!(ssx3_ee::s05::OVERRIDE_0020A380, fake_overlay);
        install!(ssx3_ee::s01::OVERRIDE_0014DC80, fake_be_instance);
        install!(ssx3_ee::s01::OVERRIDE_0014DD58, fake_be_interface);
        install!(ssx3_ee::s01::OVERRIDE_00144BC0, fake_be_location);
        install!(ssx3_ee::s13::OVERRIDE_003A4AF8, old_object_color);
        install!(ssx3_ee::s13::OVERRIDE_003A3398, old_vector_color);
        install!(ssx3_ee::s03::OVERRIDE_001A0830, fake_custom_create);
        install!(ssx3_ee::s03::OVERRIDE_001A16C0, fake_custom_previous);
        install!(ssx3_ee::s13::OVERRIDE_0039F400, fake_switch);
        install!(ssx3_ee::s13::OVERRIDE_0039E2A0, fake_ctor);
        install!(ssx3_ee::s13::OVERRIDE_0039E390, fake_dtor);
        c.bus.write32(GATE, MAGIC);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x6e12_0007_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        for at in (0x88000..0x8c000).step_by(4) {
            c.bus.write32(DATA + at, 0);
        }
        for offset in (0..0x100).step_by(4) {
            c.bus.write32(OBJECT + offset, r.next_u32());
        }
        c.bus.write32(ENTRY, entry);
        c.bus.write32(OBJECT + STATE_ENGINE, ENGINE);
        c.bus.write64(HASH_RESULT, 0x1a2b_3c4d_eeff_1122);
        c.bus.write64(
            SCREEN_RESULT,
            match seed % 5 {
                0 => 0,
                1 => SCREEN as u64,
                2 => 0x1_0000_0000,
                3 => 0x1234_5678_0000_0000 | SCREEN as u64,
                _ => 0xffff_ffff_0000_0000 | SCREEN as u64,
            },
        );
        c.g[A0][0] = match seed % 3 {
            0 => OBJECT as u64,
            1 => 0x1234_5678_0000_0000 | OBJECT as u64,
            _ => 0xffff_ffff_0000_0000 | OBJECT as u64,
        };
        // None of these callees consumes t0-t3/f14-f15. They start live and are
        // clobbered along with a0-a3; the shared journal compares f12/f13.
        for i in 12..16 {
            c.f[i] = r.next_u32();
        }
    }

    // Null/present/wide non-null screens, engine cached before hashing, screen publication
    // before playback, playback mutation preserved, and all volatile argument clobbers.
    #[test]
    fn popup_init_boundary() {
        fakes::boundary(
            ssx3_ee::s05::f_00200218__generated,
            popup_init_a,
            30,
            &|c, seed| setup(c, seed, 0x0020_0218),
        );
    }

    // Styles 0/1 skip the lookup; 2, larger positive values and sign-extended negatives
    // perform the complete lookup. Whole-register pointer returns survive volatile clobbers.
    #[test]
    fn event_select_init_boundary() {
        fakes::boundary(
            ssx3_ee::s05::f_002006b8__generated,
            event_select_init_a,
            30,
            &|c, seed| {
                setup(c, seed, 0x0020_06b8);
                let gp = c.g[GP][0] as u32;
                let style = [0, 1, 2, 3, 0x8000_0000, u32::MAX][seed as usize % 6];
                c.bus.write32(gp.wrapping_add_signed(MAP_STYLE_GP), style);
                c.bus
                    .write32(gp.wrapping_add_signed(MAP_PEAK_GP), 0xfeed_1234);
                c.bus.write32(
                    LOCATION + LOCATION_SEGMENT_ID,
                    0xabcd_0000 ^ seed.wrapping_mul(0x9e37_79b9),
                );
                let high = if seed % 2 == 0 {
                    0
                } else {
                    0x1234_5678_0000_0000
                };
                c.bus.write64(LIBRARY_RESULT, high | LIBRARY as u64);
                c.bus.write64(INTERFACE_RESULT, high | INTERFACE as u64);
                c.bus.write64(LOCATION_RESULT, high | LOCATION as u64);
            },
        );
    }

    // Every kind/table and fallback (including high-word-only kinds), both copy
    // alignments, each peak/goal parity, identical/forward/backward overlapping buffers,
    // and wide destination returns. No guest calls are made.
    #[test]
    fn event_record_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s05::f_00200388__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn native(c: &mut Cpu) {
            event_record_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old,
            native,
            128,
            &|c, seed| {
                setup(c, seed, 0x0020_0388);
                let mut r = crate::difftest::Rng(0x2003_8800 ^ seed as u64);
                let kind = [
                    0,
                    1,
                    2,
                    3,
                    u64::MAX,
                    0x1_0000_0000,
                    0x1_0000_0001,
                    0x1_0000_0002,
                ][seed as usize % 8];
                let mut peak = (seed / 16) % 3;
                let mut goal = (seed / 8) % 4;
                let table = match kind {
                    0 => Some((RACE_LOCATIONS, 0x1b0)),
                    1 => Some((FREESTYLE_LOCATIONS, 0x21c)),
                    2 => Some((FREERIDE_LOCATIONS, 0x360)),
                    _ => None,
                };
                let copy_case = (seed / 8) % 8;
                let source = if let Some((base, stride)) = table {
                    if copy_case < 2 {
                        base + peak * stride + goal * EVENT_RECORD_BYTES
                    } else {
                        let source = DATA + 0x88e00 + 4 * (seed / 64 % 2);
                        // 27's inverse modulo 2^30 routes a wrapping record index into
                        // our fixture arena, so overlap objects never leave that arena.
                        peak = 0;
                        goal = ((source.wrapping_sub(base) >> 2).wrapping_mul(0x284b_da13))
                            & 0x3fff_ffff;
                        source
                    }
                } else {
                    RACE_LOCATIONS
                };
                crate::difftest::fill(c, &mut r, source - 0x20, 0x40);
                let dst = if table.is_none() {
                    DATA + 0x88d00 + 4 * (copy_case % 2)
                } else {
                    match copy_case {
                        0 => DATA + 0x88d00,
                        1 => DATA + 0x88d04,
                        2 => source,
                        3 => source + 4,
                        4 => source - 4,
                        5 => source + 8,
                        6 => source + 0x20,
                        _ => source - 0x20,
                    }
                };
                let high = if seed % 2 == 0 {
                    0
                } else {
                    0x1234_5678_0000_0000
                };
                c.g[A0][0] = high | dst as u64;
                c.g[A1][0] = high | peak as u64;
                c.g[A2][0] = high | goal as u64;
                c.g[A3][0] = kind;
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn map_internal_color(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            OBJECT_SET_COLOR | VECTOR_SET_COLOR => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    // Compose the actual old color methods; only their now-internal call entries are
    // mapped out. Null/5/6/default messages, signed deltas, selection aliased by the
    // color write, null/empty/populated vertex colors, null/wide state answers and
    // engine mutation by the external custom-state callback retain their full journals.
    // Custom-create, previous-state and switch unwinds compare the exit PC as well.
    #[test]
    fn popup_action_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s05::f_00200288__generated(c);
            c.bus.write32(ACTION_PC, c.pc);
        }
        fn native(c: &mut Cpu) {
            popup_action_a(c);
            c.bus.write32(ACTION_PC, c.pc);
        }
        fakes::boundary_mapped(
            old,
            native,
            48,
            &|c, seed| {
                setup(c, seed, 0x0020_0288);
                crate::difftest::elf_image(c);
                assert_eq!(
                    c.bus
                        .read32(REAL_OBJECT_TABLE + WIDGET_COLOR_SLOT + VIRTUAL_FUNCTION),
                    OBJECT_SET_COLOR,
                );
                assert_eq!(
                    c.bus
                        .read32(REAL_VECTOR_TABLE + WIDGET_COLOR_SLOT + VIRTUAL_FUNCTION),
                    VECTOR_SET_COLOR,
                );
                assert_eq!(
                    c.bus
                        .read32(REAL_CUSTOM_TABLE + CUSTOM_CREATE_SLOT + VIRTUAL_FUNCTION),
                    CREATE_STATE,
                );
                assert_eq!(
                    c.bus
                        .read32(REAL_CUSTOM_TABLE + CUSTOM_PREVIOUS_SLOT + VIRTUAL_FUNCTION),
                    PREVIOUS_STATE,
                );
                let color = if seed / 12 % 2 == 0 {
                    OBJECT_SET_COLOR
                } else {
                    VECTOR_SET_COLOR
                };
                let case = seed % 12;
                let delta = if case == 6 { -4i16 } else { 12i16 };
                c.bus.write32(ITEM + WIDGET_VTABLE, ITEM_TABLE);
                c.bus.write16(ITEM_TABLE + WIDGET_COLOR_SLOT, delta as u16);
                c.bus
                    .write32(ITEM_TABLE + WIDGET_COLOR_SLOT + VIRTUAL_FUNCTION, color);
                let adjusted_item = ITEM.wrapping_add_signed(delta as i32);
                c.bus
                    .write32(adjusted_item + VECTOR_ATTRIBUTES, (seed / 24 % 2) * 3 << 17);
                c.bus.write32(
                    adjusted_item + VECTOR_COLOR_ARRAY,
                    if case == 6 { 0 } else { VERTEX_COLORS },
                );
                for (slot, target) in [
                    (CUSTOM_CREATE_SLOT, CREATE_STATE),
                    (CUSTOM_PREVIOUS_SLOT, PREVIOUS_STATE),
                ] {
                    c.bus
                        .write16(CUSTOM_TABLE + slot, if seed % 2 == 0 { 4 } else { 0xfff0 });
                    c.bus
                        .write32(CUSTOM_TABLE + slot + VIRTUAL_FUNCTION, target);
                }
                c.bus.write32(CUSTOM + CUSTOM_VTABLE, CUSTOM_TABLE);
                c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
                let event = match case {
                    0 | 6 | 7 | 8 => 5,
                    1 | 9 | 10 | 11 => 6,
                    2 => 0,
                    3 => 7,
                    4 => 0x1_0000_0005,
                    _ => 0x1_0000_0006,
                };
                c.g[A1][0] = if case < 2 {
                    0
                } else {
                    0xabcd_1234_0000_0000 | ITEM as u64
                };
                c.g[A2][0] = event;
                c.bus.write32(
                    ITEM + WIDGET_SELECTION,
                    if matches!(case, 6..=8) {
                        1
                    } else {
                        0xffff_fff0 | (seed & 7)
                    },
                );
                c.bus.write64(
                    NEXT_RESULT,
                    match case {
                        7 | 9 => 0,
                        11 => 0x1_0000_0000,
                        _ => 0x8765_4321_0000_0000 | SCREEN as u64,
                    },
                );
                c.bus.write32(
                    UNWIND_CALL,
                    match (seed / 12, case) {
                        (2, 8) => CREATE_STATE,
                        (2, 10) => PREVIOUS_STATE,
                        (3, 8) => SWITCH_STATE,
                        _ => 0,
                    },
                );
            },
            map_internal_color,
            &[],
        );
    }

    fn ctor_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        let this = if seed % 3 == 0 {
            OBJECT
        } else {
            DATA + 0x88f00
        };
        let high = if seed % 2 == 0 {
            0
        } else {
            0xabcd_1234_0000_0000
        };
        c.g[A0][0] = high | this as u64;
        c.bus
            .write16(DEFAULT_FRAME, (0xe130 ^ seed.wrapping_mul(0x71)) as u16);
    }

    // Wide this, two object locations, ignored base-constructor answer, and a
    // default-frame word changed during construction rather than cached beforehand.
    #[test]
    fn popup_ctor_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s05::f_00222100__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn native(c: &mut Cpu) {
            popup_ctor_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary(old, native, 28, &|c, seed| ctor_setup(c, seed, 0x0022_2100));
    }

    // The engine is forwarded whole; overlay ids (including noncanonical high words)
    // survive constructor clobbers and are stored as words. The default frame is
    // changed during the base-constructor call, as in the default constructor.
    #[test]
    fn popup_ctor_with_engine_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s05::f_00222160__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn native(c: &mut Cpu) {
            popup_ctor_with_engine_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary(old, native, 28, &|c, seed| {
            ctor_setup(c, seed, 0x0022_2160);
            c.g[A1][0] = if seed % 3 == 0 {
                0
            } else {
                0x1234_5678_0000_0000 | ENGINE as u64
            };
            c.g[A2][0] = match seed % 4 {
                0 => 0,
                1 => 0xffff_ffff_8123_4567,
                2 => 0xabcd_1234_0000_0001,
                _ => 0x1_0000_0000,
            };
        });
    }

    // Both deletion-flag states, extra/high flag bits and whole-register this values;
    // the base table is visible before the call and the callee's mutation survives it.
    #[test]
    fn popup_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s05::f_002221c8__generated,
            popup_dtor_a,
            24,
            &|c, seed| {
                setup(c, seed, 0x0022_21c8);
                c.g[A1][0] = [0, 1, 2, 3, u64::MAX, 0x1234_5678_0000_0001][seed as usize % 6];
            },
        );
    }
}
