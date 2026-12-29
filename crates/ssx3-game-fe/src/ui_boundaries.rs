//! UI primitives used by the native FE state boundary.
//! Compatibility objects remain in guest RAM; temporaries and control flow are native.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const NODE_PREV: u32 = 0;
const NODE_NEXT: u32 = 4;
const NODE_VTABLE: u32 = 8;
const ENGINE_BANK: u32 = 4;
const BANK_SCREEN_TABLE: u32 = 0x0c;
const TABLE_COUNT: u32 = 0;
const TABLE_ENTRIES: u32 = 4;
const ENTRY_BYTES: u32 = 8;
const ENTRY_DATA: u32 = 4;
const SCREEN_DATA: u32 = 0x0c;
const SCREEN_PARSED_DATA: u32 = 0x10;
const SCREEN_ATTRIBUTES: u32 = 0x14;
const SCREEN_THREADS: u32 = 0x18;
const SCREEN_FRAMES: u32 = 0x34;
const SCREEN_OBJECT_DATA: u32 = 0x38;
const SCREEN_OBJECT_ARRAY: u32 = 0x3c;
const SCREEN_ROOT: u32 = 0x40;
const SCREEN_ROOT_VTABLE: u32 = 0x48;
const SCREEN_OBJECTS: u32 = 0xb4;
const SCREEN_OWNER: u32 = 0xd0;
const SCREEN_VTABLE: u32 = 0x0049_4670;
const SCREEN_ROOT_VTABLE_VALUE: u32 = 0x0049_49e8;
const SCREEN_NAME: u32 = 0x0049_3d80;
const PLAYBACK_FRAME: u32 = 0x0c;
const PLAYBACK_PREVIOUS_FRAME: u32 = 0x0e;
const PLAYBACK_END_FRAME: u32 = 0x10;
const PLAYBACK_STEP: u32 = 0x12;
const PLAYBACK_FLAGS: u32 = 0x10;
const PLAYBACK_PLAYING: u32 = 1 << 24;
const PLAYBACK_PRIMARY: u32 = 1 << 25;
const PLAYBACK_VTABLE: u32 = 0x0049_46a0;
const PLAYBACK_NAME: u32 = 0x0049_3e10;
const STATE_HASH_NAME: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_CURRENT_CONTROLLER: u32 = 0x14;
const STATE_CONTROLLER_BITS: u32 = 0x15;
const STATE_ATTRIBUTES: u32 = 0x1c;
const STATE_PARENT: u32 = 0x20;
const STATE_SCREENS: u32 = 0x24;
const STATE_SCREEN: u32 = 0x40;
const STATE_USER: u32 = 0x44;
const STATE_VTABLE: u32 = 0x0049_46c8;
const STATE_CAN_BE_COVERED: u32 = 1 << 5;
const STATE_COVER_BLOCKED: u32 = 1 << 6;
const STATE_PHASE_MASK: u32 = 0x3f00;
const STATE_COVERING: u32 = 0x680;
const STATE_ENTER_COVERED: u32 = 0x100;
const STATE_ENTER_VISIBLE: u32 = 0x220;
const LIST_VTABLE: u32 = 0x18;
const LIST_START: u32 = 0;
const LIST_END: u32 = 0x0c;
const LIST_VTABLE_VALUE: u32 = 0x0049_4c98;
const NODE_VTABLE_VALUE: u32 = 0x0049_4cc0;

const ALLOC_NAMED: u32 = 0x0031_7d70;
const ATTRIBUTES_CTOR: u32 = 0x001d_d580;
const LIST_CTOR: u32 = 0x0039_77e8;
const OBJECT_CTOR: u32 = 0x0039_fb30;
const SCREEN_SET_DATA: u32 = 0x0039_c688;
const STATE_ADD_SCREEN: u32 = 0x0039_e758;
const SCREEN_CREATE_OBJECTS: u32 = 0x0039_ced0;
const SCREEN_PRIMARY_PLAYBACK: u32 = 0x0039_c7c0;
const PLAYBACK_DESTROY: u32 = 0x0039_c518;
const LIST_PUSH_BACK: u32 = 0x0039_7910;
const LIST_FIRST: u32 = 0x0039_7840;
const LIST_PUSH_FRONT: u32 = 0x0039_78f0;
const LIST_DELETE_ALL: u32 = 0x0039_7948;
const NODE_DTOR: u32 = 0x003a_4868;
const DELETE: u32 = 0x0031_7e50;

fn gcall_wide(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for i in 0..arguments.len().max(4) {
        c.g[A0 + i][0] = arguments.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Cleanup's remaining legacy callees can forward untouched argument registers into
/// virtual destructors. Leave those live ABI values alone, including callee changes.
fn cleanup_call(c: &mut Cpu, target: u32, object: u64, context: Option<u64>) -> Flow {
    c.g[A0][0] = object;
    if let Some(context) = context {
        c.g[A0 + 3][0] = context;
    }
    call_ptr(c, target, JOB_RA)
}

fn hash_characters(bytes: impl Iterator<Item = u8>) -> u32 {
    let mut hash = 0u32;
    for character in bytes {
        let character = character as i8;
        if character == 0 {
            break;
        }
        hash = (hash << 4).wrapping_add(character as i32 as u32);
        let top = hash & 0xf000_0000;
        if top != 0 {
            hash ^= (top >> 23) ^ top;
        }
    }
    hash
}

pub fn str_hash(c: &mut Cpu, mut string: u32) -> u32 {
    hash_characters(std::iter::from_fn(|| {
        let character = c.lb(string) as u8;
        string = string.wrapping_add(1);
        Some(character)
    }))
}

pub fn str_hash_bytes(bytes: &[u8]) -> u32 {
    hash_characters(bytes.iter().copied())
}

pub fn ui_engine_create_screen(
    c: &mut Cpu,
    engine: u32,
    owner: u64,
    hash: u64,
    existing: u64,
) -> Result<u64, Unwound> {
    let bank = c.lw(engine.wrapping_add(ENGINE_BANK)) as u32;
    let table_offset = c.lw(bank.wrapping_add(BANK_SCREEN_TABLE)) as u32;
    let table = bank.wrapping_add(table_offset);
    let count = c.lw(table.wrapping_add(TABLE_COUNT));
    let mut entry = table.wrapping_add(TABLE_ENTRIES);
    let mut found = 0u32;
    let mut index = 0u32;
    if count != 0 {
        loop {
            if c.lw(entry) == hash {
                found = entry;
                break;
            }
            index = index.wrapping_add(1);
            entry = entry.wrapping_add(ENTRY_BYTES);
            if sx(index) >= count {
                break;
            }
        }
    }
    // The original also reads address 4 on a miss, rather than returning early.
    let offset = c.lw(found.wrapping_add(ENTRY_DATA)) as u32;
    let data = sx(table.wrapping_add(offset));
    let screen = if existing != 0 {
        existing
    } else {
        let screen = gcall_wide(c, ALLOC_NAMED, &[0xd4, SCREEN_NAME as u64, 0x100, 0])?;
        let base = screen as u32;
        c.sw(base.wrapping_add(NODE_VTABLE), SCREEN_VTABLE as u64);
        c.sw(base.wrapping_add(NODE_NEXT), screen);
        c.sw(base.wrapping_add(NODE_PREV), screen);
        c.sw(base.wrapping_add(SCREEN_DATA), 0);
        c.sw(base.wrapping_add(SCREEN_PARSED_DATA), 0);
        gcall_wide(
            c,
            ATTRIBUTES_CTOR,
            &[sx(base.wrapping_add(SCREEN_ATTRIBUTES))],
        )?;
        gcall_wide(c, LIST_CTOR, &[sx(base.wrapping_add(SCREEN_THREADS))])?;
        c.sw(base.wrapping_add(SCREEN_FRAMES), 0);
        c.sw(base.wrapping_add(SCREEN_OBJECT_DATA), 0);
        c.sw(base.wrapping_add(SCREEN_OBJECT_ARRAY), 0);
        gcall_wide(c, OBJECT_CTOR, &[sx(base.wrapping_add(SCREEN_ROOT)), 0, 0])?;
        c.sw(
            base.wrapping_add(SCREEN_ROOT_VTABLE),
            SCREEN_ROOT_VTABLE_VALUE as u64,
        );
        gcall_wide(c, LIST_CTOR, &[sx(base.wrapping_add(SCREEN_OBJECTS))])?;
        c.sw(base.wrapping_add(SCREEN_OWNER), owner);
        screen
    };
    gcall_wide(c, SCREEN_SET_DATA, &[screen, data])?;
    gcall_wide(c, STATE_ADD_SCREEN, &[owner, screen])?;
    gcall_wide(c, SCREEN_CREATE_OBJECTS, &[screen])?;
    Ok(screen)
}

/// A UI "thread" is an animation cursor in the screen's list, not a kernel task.
pub fn ui_screen_start_thread(
    c: &mut Cpu,
    screen: u64,
    frame: u16,
    flags: u64,
) -> Result<u64, Unwound> {
    let primary = flags == 0;
    if primary {
        let previous = gcall_wide(c, SCREEN_PRIMARY_PLAYBACK, &[screen])?;
        if previous != 0 {
            gcall_wide(c, PLAYBACK_DESTROY, &[previous])?;
        }
    }
    let playback = gcall_wide(c, ALLOC_NAMED, &[0x14, PLAYBACK_NAME as u64, 0x100, 0])?;
    let base = playback as u32;
    let attributes = c.lw(base.wrapping_add(PLAYBACK_FLAGS)) as u32;
    let attributes = (attributes & !(PLAYBACK_PLAYING | PLAYBACK_PRIMARY))
        | PLAYBACK_PLAYING
        | if primary { PLAYBACK_PRIMARY } else { 0 };
    c.sw(base.wrapping_add(PLAYBACK_FLAGS), attributes as u64);
    c.sh(base.wrapping_add(PLAYBACK_END_FRAME), u16::MAX as u64);
    c.sb(base.wrapping_add(PLAYBACK_STEP), 1);
    c.sw(base.wrapping_add(NODE_VTABLE), PLAYBACK_VTABLE as u64);
    c.sh(base.wrapping_add(PLAYBACK_FRAME), frame as u64);
    c.sh(base.wrapping_add(PLAYBACK_PREVIOUS_FRAME), u16::MAX as u64);
    c.sw(base.wrapping_add(NODE_NEXT), playback);
    c.sw(base.wrapping_add(NODE_PREV), playback);
    gcall_wide(
        c,
        LIST_PUSH_BACK,
        &[sx((screen as u32).wrapping_add(SCREEN_THREADS)), playback],
    )?;
    Ok(playback)
}

pub fn ui_state_ctor(c: &mut Cpu, state: u64, engine: u64) -> Result<u64, Unwound> {
    let base = state as u32;
    c.sb(base.wrapping_add(STATE_CURRENT_CONTROLLER), u8::MAX as u64);
    c.sw(base.wrapping_add(NODE_NEXT), state);
    c.sw(base.wrapping_add(NODE_PREV), state);
    c.sw(base.wrapping_add(STATE_HASH_NAME), 0);
    c.sw(base.wrapping_add(STATE_PARENT), 0);
    c.sw(base.wrapping_add(STATE_ENGINE), engine);
    c.sb(base.wrapping_add(STATE_CONTROLLER_BITS), 0x0f);
    c.sh(base.wrapping_add(STATE_ATTRIBUTES), 0x218);
    c.sw(base.wrapping_add(NODE_VTABLE), STATE_VTABLE as u64);
    gcall_wide(c, LIST_CTOR, &[sx(base.wrapping_add(STATE_SCREENS))])?;
    c.sb(base.wrapping_add(STATE_USER), u8::MAX as u64);
    c.sw(base.wrapping_add(STATE_SCREEN), 0);
    Ok(state)
}

pub fn ui_state_mgr_switch_state(c: &mut Cpu, stack: u64, state: u64) -> Flow {
    let top = gcall_wide(c, LIST_FIRST, &[stack])?;
    let covered = if top == 0 {
        false
    } else {
        let address = (top as u32).wrapping_add(STATE_ATTRIBUTES);
        let attributes = c.lw(address) as u32;
        if attributes & STATE_CAN_BE_COVERED != 0
            && attributes & STATE_COVER_BLOCKED == 0
            && (attributes & STATE_PHASE_MASK) >> 8 < 6
        {
            c.sw(
                address,
                ((attributes & !STATE_PHASE_MASK) | STATE_COVERING) as u64,
            );
            true
        } else {
            false
        }
    };
    // The target may be the previous top; read after its transition was written.
    let address = (state as u32).wrapping_add(STATE_ATTRIBUTES);
    let attributes = c.lw(address) as u32;
    let next = if covered {
        ((attributes & !STATE_PHASE_MASK) | STATE_ENTER_COVERED) & !STATE_CAN_BE_COVERED
    } else {
        (attributes & !STATE_PHASE_MASK) | STATE_ENTER_VISIBLE
    };
    c.sw(address, next as u64);
    gcall_wide(c, LIST_PUSH_FRONT, &[stack, state])?;
    Ok(())
}

/// `a3` is an opaque pass-through to the screen-list's virtual destructors.
/// `DeleteAll` overwrites `a2` itself, but does not define `a3` on that path.
pub fn ui_state_dtor(c: &mut Cpu, state: u64, flags: u64, context: u64) -> Flow {
    let base = state as u32;
    let screens = base.wrapping_add(STATE_SCREENS);
    c.sw(base.wrapping_add(NODE_VTABLE), STATE_VTABLE as u64);
    cleanup_call(c, LIST_DELETE_ALL, sx(screens), Some(context))?;
    c.sw(screens.wrapping_add(LIST_VTABLE), LIST_VTABLE_VALUE as u64);
    cleanup_call(c, LIST_DELETE_ALL, sx(screens), None)?;
    c.sw(
        screens.wrapping_add(LIST_END + NODE_VTABLE),
        NODE_VTABLE_VALUE as u64,
    );
    cleanup_call(c, NODE_DTOR, sx(screens.wrapping_add(LIST_END)), None)?;
    c.sw(
        screens.wrapping_add(LIST_START + NODE_VTABLE),
        NODE_VTABLE_VALUE as u64,
    );
    cleanup_call(c, NODE_DTOR, sx(screens.wrapping_add(LIST_START)), None)?;
    c.sw(base.wrapping_add(NODE_VTABLE), NODE_VTABLE_VALUE as u64);
    cleanup_call(c, NODE_DTOR, state, None)?;
    if flags & 1 != 0 {
        cleanup_call(c, DELETE, state, None)?;
    }
    Ok(())
}

fn str_hash_a(c: &mut Cpu) {
    let string = abi::arg(c, 0);
    let hash = str_hash(c, string);
    abi::set_ret(c, hash);
    abi::ret(c);
}

fn ui_engine_create_screen_a(c: &mut Cpu) {
    let (engine, owner, hash, existing) = (
        abi::arg(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        abi::arg64(c, 3),
    );
    let ra = c.g[RA][0];
    if let Ok(screen) = ui_engine_create_screen(c, engine, owner, hash, existing) {
        c.g[V0][0] = screen;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ui_screen_start_thread_a(c: &mut Cpu) {
    let (screen, frame, flags) = (abi::arg64(c, 0), abi::arg(c, 1) as u16, abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if let Ok(playback) = ui_screen_start_thread(c, screen, frame, flags) {
        c.g[V0][0] = playback;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ui_state_ctor_a(c: &mut Cpu) {
    let (state, engine) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(state) = ui_state_ctor(c, state, engine) {
        c.g[V0][0] = state;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ui_state_mgr_switch_state_a(c: &mut Cpu) {
    let (stack, state) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if ui_state_mgr_switch_state(c, stack, state).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ui_state_dtor_a(c: &mut Cpu) {
    let (state, flags, context) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 3));
    let ra = c.g[RA][0];
    if ui_state_dtor(c, state, flags, context).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_7670, str_hash_a, "StrHash"),
    (
        0x0039_7cc0,
        ui_engine_create_screen_a,
        "UIEngine_CreateScreen",
    ),
    (
        0x0039_c870,
        ui_screen_start_thread_a,
        "UIScreen_StartThread",
    ),
    (0x0039_e2a0, ui_state_ctor_a, "UIState_ctor"),
    (
        0x0039_f400,
        ui_state_mgr_switch_state_a,
        "UIStateMgr_SwitchState",
    ),
    (0x0039_e390, ui_state_dtor_a, "UIState_dtor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::T3;

    const GATE: u32 = DATA + 0x3f028;
    const MAGIC: u32 = 0x6e11_000b;
    const BASE: u32 = DATA + 0x58000;
    const RESULT: u32 = BASE;
    const ENTRY: u32 = BASE + 8;
    const COUNTER: u32 = BASE + 0x0c;
    const ALLOCATION: u32 = BASE + 0x10;
    const PREVIOUS_PLAYBACK: u32 = BASE + 0x18;
    const TOP_RESULT: u32 = BASE + 0x20;
    const NEXT_ATTRIBUTES: u32 = BASE + 0x28;
    const PUSHED_STATE: u32 = BASE + 0x2c;
    const DESTRUCTED_STATE: u32 = BASE + 0x30;
    const STRING: u32 = BASE + 0x100;
    const ENGINE: u32 = BASE + 0x300;
    const BANK: u32 = BASE + 0x400;
    const SCREEN_TABLE: u32 = BANK + 0x40;
    const SCREEN: u32 = BASE + 0x1000;
    const OWNER: u32 = BASE + 0x2000;
    const STATE: u32 = BASE + 0x3000;
    const STACK: u32 = BASE + 0x4000;
    const TOP: u32 = BASE + 0x4100;
    const OLD_PLAYBACK: u32 = BASE + 0x4400;
    const NEW_PLAYBACK: u32 = BASE + 0x4500;
    const JOURNAL: u32 = BASE + 0x6000;
    const HASH_ELF: u32 = 0x0031_7618;
    const PLAYBACK_DTOR: u32 = 0x003a_5b48;
    const SCREEN_DTOR: u32 = 0x0039_c558;

    fn wide_pointer(address: u32, seed: u32) -> u64 {
        ([0, 1, 0x8000_0000, u32::MAX][seed as usize % 4] as u64) << 32 | address as u64
    }

    fn record(c: &mut Cpu, target: u32, arguments: &[usize]) -> u32 {
        let n = c.bus.read32(COUNTER);
        assert!(n < 64);
        c.bus.write32(COUNTER, n + 1);
        let at = JOURNAL + n * 0x80;
        c.bus.write32(at, target);
        for &i in arguments {
            c.bus.write64(at + 8 + 8 * i as u32, c.g[A0 + i][0]);
        }
        at
    }

    fn snapshot(c: &mut Cpu, at: u32, object: u32, fields: &[u32]) {
        assert!(fields.len() <= 12);
        for (i, &field) in fields.iter().enumerate() {
            let value = c.bus.read32(object.wrapping_add(field));
            c.bus.write32(at + 0x50 + 4 * i as u32, value);
        }
    }

    fn finish_fake(c: &mut Cpu, target: u32, result: Option<u64>) {
        fakes::fake_call(c, target);
        if let Some(result) = result {
            c.g[V0][0] = result;
        }
        for register in A0..=T3 {
            c.g[register][0] = 0x9876_5432_0000_0000 | (target as u64 + register as u64);
        }
        for i in 12..16 {
            c.f[i] = 0x3f00_0000 ^ target ^ i as u32;
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $generated:ident
            $target:ident [$($argument:literal),*] |$c:ident, $at:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$generated);
                    }
                    let $at = record($c, $target, &[$($argument),*]);
                    let result: Option<u64> = $body;
                    finish_fake($c, $target, result);
                }
            )*

            fn arm_fakes(c: &mut Cpu) {
                $(hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                    $name,
                    prev_cell($name),
                );)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_allocate s10 OVERRIDE_00317D70 f_00317d70__generated
            ALLOC_NAMED [0, 1, 2, 3] |c, _at| Some(c.bus.read64(ALLOCATION));
        fake_attributes s04 OVERRIDE_001DD580 f_001dd580__generated
            ATTRIBUTES_CTOR [0] |c, at| {
                let base = (c.g[A0][0] as u32).wrapping_sub(SCREEN_ATTRIBUTES);
                snapshot(c, at, base, &[NODE_PREV, NODE_NEXT, NODE_VTABLE, SCREEN_DATA, SCREEN_PARSED_DATA]);
                let value = c.bus.read16(base + SCREEN_ATTRIBUTES);
                c.bus.write16(base + SCREEN_ATTRIBUTES, (value | 1) & !2);
                None
            };
        fake_list_ctor s13 OVERRIDE_003977E8 f_003977e8__generated
            LIST_CTOR [0] |c, at| {
                let list = c.g[A0][0] as u32;
                snapshot(c, at, list, &[0, 4, 8, 0xc, 0x10, 0x14, 0x18]);
                c.bus.write32(list, list);
                c.bus.write32(list + 4, list + 0xc);
                c.bus.write32(list + 0xc, list);
                c.bus.write32(list + 0x10, list + 0xc);
                if c.bus.read32(ENTRY) == 0x0039_e2a0 {
                    let state = list - STATE_SCREENS;
                    let engine = c.bus.read32(state + STATE_ENGINE);
                    let attributes = c.bus.read32(state + STATE_ATTRIBUTES);
                    c.bus.write32(at + 0x70, engine);
                    c.bus.write32(at + 0x74, attributes);
                    c.bus.write32(state + STATE_SCREEN, 0xfedc_ba98);
                    c.bus.write8(state + STATE_USER, 0x7d);
                }
                None
            };
        fake_object_ctor s13 OVERRIDE_0039FB30 f_0039fb30__generated
            OBJECT_CTOR [0, 1, 2] |c, at| {
                let base = (c.g[A0][0] as u32).wrapping_sub(SCREEN_ROOT);
                snapshot(c, at, base, &[SCREEN_FRAMES, SCREEN_OBJECT_DATA, SCREEN_OBJECT_ARRAY]);
                c.bus.write32(base + SCREEN_ROOT, base + SCREEN_ROOT);
                None
            };
        fake_set_data s13 OVERRIDE_0039C688 f_0039c688__generated
            SCREEN_SET_DATA [0, 1] |c, at| {
                let screen = c.g[A0][0] as u32;
                snapshot(c, at, screen, &[NODE_PREV, NODE_NEXT, NODE_VTABLE, SCREEN_ROOT_VTABLE, SCREEN_OWNER]);
                c.bus.write32(screen + SCREEN_PARSED_DATA, c.g[A0 + 1][0] as u32);
                // Later calls must still use the saved screen, owner and data.
                c.bus.write32(ENGINE + ENGINE_BANK, BANK + 0x100);
                c.bus.write32(screen + SCREEN_OWNER, OWNER + 0x100);
                None
            };
        fake_add_screen s13 OVERRIDE_0039E758 f_0039e758__generated
            STATE_ADD_SCREEN [0, 1] |c, at| {
                let screen = c.g[A0 + 1][0] as u32;
                snapshot(c, at, screen, &[SCREEN_PARSED_DATA, SCREEN_OWNER]);
                c.bus.write32(screen + SCREEN_OWNER, OWNER + 0x200);
                None
            };
        fake_create_objects s13 OVERRIDE_0039CED0 f_0039ced0__generated
            SCREEN_CREATE_OBJECTS [0] |c, at| {
                let screen = c.g[A0][0] as u32;
                snapshot(c, at, screen, &[SCREEN_PARSED_DATA, SCREEN_OWNER]);
                None
            };
        fake_primary s13 OVERRIDE_0039C7C0 f_0039c7c0__generated
            SCREEN_PRIMARY_PLAYBACK [0] |c, at| {
                let screen = c.g[A0][0] as u32;
                snapshot(c, at, screen, &[SCREEN_THREADS, SCREEN_THREADS + 4, SCREEN_THREADS + 0xc]);
                c.bus.write32(screen + SCREEN_THREADS + 8, 0xcafe_1234);
                Some(c.bus.read64(PREVIOUS_PLAYBACK))
            };
        fake_playback_dtor s13 OVERRIDE_003A5B48 f_003a5b48__generated
            PLAYBACK_DTOR [0, 1] |c, at| {
                let playback = c.g[A0][0] as u32;
                snapshot(c, at, playback, &[NODE_PREV, NODE_NEXT, NODE_VTABLE, PLAYBACK_FLAGS]);
                c.bus.write32(SCREEN + SCREEN_THREADS + 8, 0xfeed_5678);
                None
            };
        fake_push_back s13 OVERRIDE_00397910 f_00397910__generated
            LIST_PUSH_BACK [0, 1] |c, at| {
                let playback = c.g[A0 + 1][0] as u32;
                snapshot(c, at, playback, &[NODE_PREV, NODE_NEXT, NODE_VTABLE, PLAYBACK_FRAME, PLAYBACK_FLAGS]);
                let list = c.g[A0][0] as u32;
                c.bus.write32(list + 0xc, playback);
                None
            };
        fake_first s13 OVERRIDE_00397840 f_00397840__generated
            LIST_FIRST [0] |c, _at| {
                let state = c.bus.read32(PUSHED_STATE);
                let attributes = c.bus.read32(NEXT_ATTRIBUTES);
                c.bus.write32(state + STATE_ATTRIBUTES, attributes);
                Some(c.bus.read64(TOP_RESULT))
            };
        fake_push_front s13 OVERRIDE_003978F0 f_003978f0__generated
            LIST_PUSH_FRONT [0, 1] |c, at| {
                let state = c.g[A0 + 1][0] as u32;
                snapshot(c, at, state, &[STATE_ATTRIBUTES, NODE_PREV, NODE_NEXT]);
                let top = c.bus.read64(TOP_RESULT) as u32;
                if top != 0 {
                    let attributes = c.bus.read32(top + STATE_ATTRIBUTES);
                    c.bus.write32(at + 0x70, attributes);
                }
                c.bus.write32(c.g[A0][0] as u32 + NODE_NEXT, state);
                None
            };
        fake_screen_dtor s13 OVERRIDE_0039C558 f_0039c558__generated
            SCREEN_DTOR [0, 1, 3] |c, at| {
                let state = c.bus.read32(DESTRUCTED_STATE);
                snapshot(c, at, state, &[NODE_VTABLE, STATE_SCREENS + LIST_VTABLE]);
                c.bus.write32(state + STATE_SCREENS + LIST_VTABLE, 0x1234_5678);
                c.bus.write32(state + STATE_SCREENS + LIST_END + NODE_VTABLE, 0x8765_4321);
                None
            };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated
            DELETE [0] |c, at| {
                let state = c.g[A0][0] as u32;
                snapshot(c, at, state, &[
                    NODE_PREV, NODE_NEXT, NODE_VTABLE,
                    STATE_SCREENS + LIST_START + NODE_VTABLE,
                    STATE_SCREENS + LIST_END + NODE_VTABLE,
                    STATE_SCREENS + LIST_VTABLE,
                ]);
                None
            };
    }

    macro_rules! real_callees {
        ($($name:ident $shard:ident $slot:ident $generated:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                    }
                    // The port, on both sides (a replay has no generated code).
                    fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
            )*

            fn arm_real(c: &mut Cpu) {
                $(hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                    $name,
                    prev_cell($name),
                );)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    real_callees! {
        real_playback_destroy s13 OVERRIDE_0039C518 f_0039c518__generated;
        real_unlink s13 OVERRIDE_00397740 f_00397740__generated;
        real_list_reset s13 OVERRIDE_00397930 f_00397930__generated;
    }

    fn real_delete_all(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(real_delete_all),
                ssx3_ee::s13::f_00397948__generated,
            );
        }
        let at = record(c, LIST_DELETE_ALL, &[0, 3]);
        let state = (c.g[A0][0] as u32) - STATE_SCREENS;
        snapshot(c, at, state, &[NODE_VTABLE, STATE_SCREENS + LIST_VTABLE]);
        fall_back(
            c,
            prev_cell(real_delete_all),
            ssx3_ee::s13::f_00397948__generated,
        );
    }

    fn real_node_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(real_node_dtor),
                ssx3_ee::s13::f_003a4868__generated,
            );
        }
        let at = record(c, NODE_DTOR, &[0]);
        let node = c.g[A0][0] as u32;
        snapshot(c, at, node, &[NODE_PREV, NODE_NEXT, NODE_VTABLE]);
        fall_back(
            c,
            prev_cell(real_node_dtor),
            ssx3_ee::s13::f_003a4868__generated,
        );
    }

    fn hash_elf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(hash_elf), ssx3_ee::s10::f_00317618__generated);
        }
        fall_back(c, prev_cell(hash_elf), ssx3_ee::s10::f_00317618__generated);
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317618),
            hash_elf,
            prev_cell(hash_elf),
        );
        arm_fakes(c);
        arm_real(c);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397948),
            real_delete_all,
            prev_cell(real_delete_all),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A4868),
            real_node_dtor,
            prev_cell(real_node_dtor),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x6e11_000b_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        fill(c, &mut r, BASE, 0x8000);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(COUNTER, 0);
        r
    }

    fn old_hash(c: &mut Cpu) {
        ssx3_ee::s10::f_00317670__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_hash(c: &mut Cpu) {
        str_hash_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_hash_bytes(c: &mut Cpu) {
        let string = abi::arg(c, 0);
        let bytes: Vec<_> = (0..129)
            .map(|offset| c.lb(string.wrapping_add(offset)) as u8)
            .collect();
        let length = bytes.iter().position(|&byte| byte == 0).unwrap();
        let hash = str_hash_bytes(&bytes);
        assert_eq!(hash, str_hash_bytes(&bytes[..length]));
        abi::set_ret(c, hash);
        abi::ret(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn hash_map(c: &mut Cpu, call: &[u64; 7]) -> Map {
        if call[0] == HASH_ELF as u64 {
            // Compose the real old leaf; its private out word is now a Rust local.
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    // Empty strings, signed bytes, both top-nibble branches, long strings and an
    // embedded NUL. The old hash leaf really executes; only that internal call is mapped.
    #[test]
    fn str_hash_boundary() {
        for typed in [new_hash as GuestFn, new_hash_bytes] {
            fakes::boundary_mapped(
                old_hash,
                typed,
                48,
                &|c, seed| {
                    let mut r = setup(c, seed, 0x0031_7670);
                    let length = [0, 1, 2, 8, 31, 127][seed as usize % 6];
                    for i in 0..length {
                        let byte = match seed % 4 {
                            0 => 0xff,
                            1 => b'a' + (i % 26) as u8,
                            _ => (r.next_u32() as u8).max(1),
                        };
                        c.bus.write8(STRING + i, byte);
                    }
                    c.bus.write8(STRING + length, 0);
                    c.bus.write8(STRING + length + 1, 0xff);
                    c.g[A0][0] = (r.next_u32() as u64) << 32 | STRING as u64;
                },
                hash_map,
                &[],
            );
        }
    }

    fn old_create_screen(c: &mut Cpu) {
        ssx3_ee::s13::f_00397cc0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_create_screen(c: &mut Cpu) {
        ui_engine_create_screen_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Allocate/reuse; empty and unsuccessful searches; first, middle and last matches;
    // signed hashes and noncanonical whole-register hashes; wide allocation/owner/results.
    #[test]
    fn ui_engine_create_screen_boundary() {
        fakes::boundary(old_create_screen, new_create_screen, 64, &|c, seed| {
            let mut r = setup(c, seed, 0x0039_7cc0);
            c.bus.write32(ENGINE + ENGINE_BANK, BANK);
            c.bus.write32(BANK + BANK_SCREEN_TABLE, SCREEN_TABLE - BANK);
            let case = seed % 8;
            let count = if case == 0 { 0 } else { 3 };
            c.bus.write32(SCREEN_TABLE + TABLE_COUNT, count);
            let hashes = [0x1234_5678, 0x8765_4321, 0xfedc_ba98];
            for (i, hash) in hashes.into_iter().enumerate() {
                let entry = SCREEN_TABLE + TABLE_ENTRIES + ENTRY_BYTES * i as u32;
                c.bus.write32(entry, hash);
                c.bus.write32(entry + ENTRY_DATA, 0x100 + 0x40 * i as u32);
            }
            let hash = match case {
                0 | 1 => 0x7777_7777,
                2 | 5 => sx(hashes[0]),
                3 | 6 => sx(hashes[1]),
                4 => sx(hashes[2]),
                _ => hashes[1] as u64, // Same low word, not the sign-extended hash.
            };
            let screen = wide_pointer(SCREEN, seed / 2);
            c.bus.write64(ALLOCATION, screen);
            c.g[A0][0] = (r.next_u32() as u64) << 32 | ENGINE as u64;
            c.g[A0 + 1][0] = wide_pointer(OWNER, seed / 4);
            c.g[A0 + 2][0] = hash;
            c.g[A0 + 3][0] = if seed % 2 == 0 { 0 } else { screen };
        });
    }

    fn old_start_thread(c: &mut Cpu) {
        ssx3_ee::s13::f_0039c870__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_start_thread(c: &mut Cpu) {
        ui_screen_start_thread_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Primary with/without an old cursor, nonprimary (including high-word-only flags),
    // 16-bit frame truncation, all cursor flag bits and full-width allocator results.
    // Deletion uses the actual UIThread destructor slot, through the real Destroy/unlink.
    #[test]
    fn ui_screen_start_thread_boundary() {
        fakes::boundary(old_start_thread, new_start_thread, 48, &|c, seed| {
            let mut r = setup(c, seed, 0x0039_c870);
            crate::difftest::elf_image(c);
            // The real vtable's destructor slot (delta 0, the destructor), written here: the
            // synthetic image has hash words there.
            c.bus.write16(PLAYBACK_VTABLE + 8, 0);
            c.bus.write32(PLAYBACK_VTABLE + 0xc, PLAYBACK_DTOR);
            let previous = if seed % 4 == 0 {
                0
            } else {
                wide_pointer(OLD_PLAYBACK, seed / 4)
            };
            c.bus.write64(PREVIOUS_PLAYBACK, previous);
            c.bus.write32(OLD_PLAYBACK + NODE_PREV, OLD_PLAYBACK);
            c.bus.write32(OLD_PLAYBACK + NODE_NEXT, OLD_PLAYBACK);
            c.bus.write32(OLD_PLAYBACK + NODE_VTABLE, PLAYBACK_VTABLE);
            c.bus
                .write64(ALLOCATION, wide_pointer(NEW_PLAYBACK, seed / 4));
            c.g[A0][0] = wide_pointer(SCREEN, seed / 8);
            c.g[A0 + 1][0] = (r.next_u32() as u64) << 32
                | [0_u32, 1, 0xffff, 0x1_0001, 0xffff_fffe, 0x1234_5678][seed as usize % 6] as u64;
            c.g[A0 + 2][0] = match seed % 4 {
                0 | 1 => 0,
                2 => 1,
                _ => 1u64 << 32,
            };
        });
    }

    fn old_state_ctor(c: &mut Cpu) {
        ssx3_ee::s13::f_0039e2a0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_state_ctor(c: &mut Cpu) {
        ui_state_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Straight-line construction over random packed fields and wide this/engine values.
    // The list constructor clobbers volatile inputs and the two fields initialized after it.
    #[test]
    fn ui_state_ctor_boundary() {
        fakes::boundary(old_state_ctor, new_state_ctor, 32, &|c, seed| {
            let mut r = setup(c, seed, 0x0039_e2a0);
            let state = STATE + 0x80 * (seed % 4);
            c.g[A0][0] = wide_pointer(state, seed / 4);
            c.g[A0 + 1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        });
    }

    // Empty stack; cover permission off; covering blocked; phases 0, 5, 6, 63.
    // The query mutates the incoming state, which sometimes aliases the current top.
    #[test]
    fn ui_state_mgr_switch_state_boundary() {
        fakes::boundary(
            ssx3_ee::s13::f_0039f400__generated,
            ui_state_mgr_switch_state_a,
            56,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0039_f400);
                let case = seed % 7;
                let controlled = match case {
                    0 | 1 => 0,
                    2 => STATE_CAN_BE_COVERED | STATE_COVER_BLOCKED,
                    3 => STATE_CAN_BE_COVERED,
                    4 => STATE_CAN_BE_COVERED | 5 << 8,
                    5 => STATE_CAN_BE_COVERED | 6 << 8,
                    _ => STATE_CAN_BE_COVERED | 63 << 8,
                };
                let top_attributes = (r.next_u32()
                    & !(STATE_CAN_BE_COVERED | STATE_COVER_BLOCKED | STATE_PHASE_MASK))
                    | controlled;
                let state = if seed / 7 % 2 == 0 { STATE } else { TOP };
                let next_attributes = if state == TOP {
                    top_attributes
                } else {
                    r.next_u32()
                };
                c.bus.write32(TOP + STATE_ATTRIBUTES, top_attributes);
                c.bus.write32(NEXT_ATTRIBUTES, next_attributes);
                c.bus.write32(PUSHED_STATE, state);
                c.bus.write64(
                    TOP_RESULT,
                    if case == 0 {
                        0
                    } else {
                        wide_pointer(TOP, seed / 14)
                    },
                );
                c.g[A0][0] = wide_pointer(STACK, seed / 7);
                c.g[A0 + 1][0] = wide_pointer(state, seed / 14);
            },
        );
    }

    fn singleton(c: &mut Cpu, object: u32) {
        c.bus.write32(object + NODE_PREV, object);
        c.bus.write32(object + NODE_NEXT, object);
    }

    fn screen_list(c: &mut Cpu, state: u32, length: u32) {
        let start = state + STATE_SCREENS + LIST_START;
        let end = state + STATE_SCREENS + LIST_END;
        c.bus.write32(start + NODE_PREV, start);
        c.bus
            .write32(start + NODE_NEXT, if length == 0 { end } else { SCREEN });
        c.bus.write32(
            end + NODE_PREV,
            if length == 0 {
                start
            } else {
                SCREEN + (length - 1) * 0x100
            },
        );
        c.bus.write32(end + NODE_NEXT, end);
        for i in 0..length {
            let screen = SCREEN + i * 0x100;
            c.bus.write32(
                screen + NODE_PREV,
                if i == 0 { start } else { screen - 0x100 },
            );
            c.bus.write32(
                screen + NODE_NEXT,
                if i + 1 == length { end } else { screen + 0x100 },
            );
            c.bus.write32(screen + NODE_VTABLE, SCREEN_VTABLE);
        }
    }

    // Both delete-flag outcomes; empty, one-screen and two-screen lists; wide this and
    // incoming a3; real list traversal and destructor slot 1 from the actual screen table.
    // The first virtual destructor changes a3, so later cleanup must retain its live value.
    #[test]
    fn ui_state_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s13::f_0039e390__generated,
            ui_state_dtor_a,
            48,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0039_e390);
                crate::difftest::elf_image(c);
                // The real vtable's destructor slot (delta 0, the destructor), written here: the
                // synthetic image has hash words there.
                c.bus.write16(SCREEN_VTABLE + 8, 0);
                c.bus.write32(SCREEN_VTABLE + 0xc, SCREEN_DTOR);
                let state = STATE + 0x100 * (seed % 4);
                c.bus.write32(DESTRUCTED_STATE, state);
                singleton(c, state);
                screen_list(c, state, seed / 2 % 3);
                c.g[A0][0] = wide_pointer(state, seed / 6);
                c.g[A0 + 1][0] = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 1u64 << 32,
                    _ => u64::MAX,
                };
                c.g[A0 + 2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                c.g[A0 + 3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }
}
