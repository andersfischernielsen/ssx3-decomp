//! Bonus-material widgets and video-player state construction.
//!
//! The UI still shares its objects with register-level readers. Only those layouts remain;
//! selection, call results and construction temporaries are ordinary Rust values.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const STATE_VTABLE: u32 = 0x08;
const STATE_KIND: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_SCREEN: u32 = 0x40;
const STATE_PLAYER: u32 = 0x44;
const WIDGET_SELECTION: u32 = 0x18;
const WIDGET_NAME_HASH: u32 = 0x38;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STATE_MANAGER: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const CUSTOM_NEXT_STATE_SLOT: u32 = 0x28;
const VIRTUAL_FUNCTION: u32 = 4;
const VIDEO_TITLE: u32 = 0x48;
const VIDEO_MOVIE: u32 = 0x148;
const VIDEO_HANDLE: u32 = 0x248;
const VIDEO_OPEN_PARAMS: u32 = 0x24c;
const VIDEO_OPEN_TITLE: u32 = 0x24c;
const VIDEO_OPEN_MOVIE: u32 = 0x250;
const VIDEO_ENABLED: u32 = 0x270;
const VIDEO_ELAPSED: u32 = 0x274;
const VIDEO_DURATION: u32 = 0x278;
const VIDEO_FINISHED: u32 = 0x27c;

const BONUS_VTABLE: u32 = 0x0046_b918;
const BASE_STATE_VTABLE: u32 = 0x0046_d0d0;
const VIDEO_VTABLE: u32 = 0x0046_9928;
const BONUS_SCREEN_NAME: u32 = 0x0046_0168;
const BONUS_WIDGET_NAMES: [u32; 3] = [0x004a_14f8, 0x004a_1500, 0x004a_1508];
const BONUS_CLIPS: u32 = 0x0044_1128;
const VIDEO_ALLOCATION_NAME: u32 = 0x0046_01d8;

const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const STATE_CTOR: u32 = 0x0039_e2a0;
const STATE_CTOR_WITH_OWNER: u32 = 0x0039_e318;
const STATE_DTOR: u32 = 0x0039_e390;
const STATE_ACTIVATE: u32 = 0x0039_e4c0;
const INIT_OPEN_PARAMS: u32 = 0x0025_3390;
const STRCPY: u32 = 0x0041_66f4;
const ALLOC: u32 = 0x0031_7d70;
const VIDEO_CTOR: u32 = 0x001d_22f0;
const VIDEO_SET_MOVIE: u32 = 0x001d_2598;
const PUSH_POPUP: u32 = 0x0039_f290;
const SWITCH_STATE: u32 = 0x0039_f400;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn pointer_field(object: u64, offset: u32) -> u64 {
    sx(field(object, offset))
}

// These callers compare and forward whole registers, including constructors' pointer returns.
fn gcall_wide(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn c_fe_state_bonus_material_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let name = gcall_wide(c, STR_HASH, &[BONUS_SCREEN_NAME as u64])?;
    let screen = gcall_wide(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        gcall_wide(c, START_SCREEN, &[screen, 0, 0])?;
    }
    Ok(())
}

pub fn c_fe_state_bonus_material_on_widget_created(c: &mut Cpu, menu: u64) -> Flow {
    for (selection, name) in BONUS_WIDGET_NAMES.into_iter().enumerate() {
        let current = c.lw(field(menu, WIDGET_NAME_HASH));
        let expected = gcall_wide(c, STR_HASH, &[name as u64])?;
        if current == expected {
            c.sw(field(menu, WIDGET_SELECTION), selection as u64);
        }
    }
    Ok(())
}

pub fn fe_state_bonus_material_on_widget_notify(key: u64) -> u32 {
    if (8..10).contains(&key) { 0x100 } else { 0x101 }
}

pub fn c_fe_state_video_player_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    owner: u64,
    player: u8,
) -> Result<u64, Unwound> {
    gcall_wide(c, STATE_CTOR_WITH_OWNER, &[this, engine, owner])?;
    c.sb(field(this, STATE_PLAYER), player as u64);
    c.sb(field(this, VIDEO_TITLE), 0);
    c.sb(field(this, VIDEO_MOVIE), 0);
    for offset in [VIDEO_ELAPSED, VIDEO_DURATION, VIDEO_FINISHED, VIDEO_HANDLE] {
        c.sw(field(this, offset), 0);
    }
    c.sw(field(this, STATE_VTABLE), VIDEO_VTABLE as u64);
    c.sw(field(this, STATE_KIND), 6);
    c.sw(field(this, VIDEO_ENABLED), 1);
    gcall_wide(
        c,
        INIT_OPEN_PARAMS,
        &[pointer_field(this, VIDEO_OPEN_PARAMS), 6],
    )?;
    c.sw(
        field(this, VIDEO_OPEN_TITLE),
        pointer_field(this, VIDEO_TITLE),
    );
    c.sw(
        field(this, VIDEO_OPEN_MOVIE),
        pointer_field(this, VIDEO_MOVIE),
    );
    Ok(this)
}

pub fn cfe_state_video_player_set_movie(c: &mut Cpu, this: u64, title: u64, movie: u64) -> Flow {
    gcall_wide(c, STRCPY, &[pointer_field(this, VIDEO_TITLE), title])?;
    if movie == 0 {
        c.sb(field(this, VIDEO_MOVIE), 0);
    } else {
        gcall_wide(c, STRCPY, &[pointer_field(this, VIDEO_MOVIE), movie])?;
    }
    Ok(())
}

pub fn c_fe_state_bonus_material_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    gcall_wide(c, STATE_CTOR, &[this, 0])?;
    c.sw(field(this, STATE_VTABLE), BONUS_VTABLE as u64);
    Ok(this)
}

pub fn c_fe_state_bonus_material_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, STATE_VTABLE), BASE_STATE_VTABLE as u64);
    gcall_wide(c, STATE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn bonus_material_on_activate(c: &mut Cpu, this: u64) -> Flow {
    gcall_wide(c, STATE_ACTIVATE, &[this])?;
    Ok(())
}

pub fn bonus_material_on_widget_action(c: &mut Cpu, this: u64, item: u64, event: u64) -> Flow {
    if item == 0 {
        return Ok(());
    }
    match event {
        5 => {
            let allocation = gcall_wide(c, ALLOC, &[0x280, VIDEO_ALLOCATION_NAME as u64, 0, 0])?;
            let player = c.lb(field(this, STATE_PLAYER));
            let engine = c.lw(field(this, STATE_ENGINE));
            let popup = gcall_wide(c, VIDEO_CTOR, &[allocation, engine, this, player])?;
            let selection = c.lw(field(item, WIDGET_SELECTION)) as u32;
            let clip_entry = BONUS_CLIPS.wrapping_add(selection.wrapping_mul(4));
            let clip = c.lw(clip_entry);
            gcall_wide(c, VIDEO_SET_MOVIE, &[popup, clip, 0])?;
            let engine = c.lw(field(this, STATE_ENGINE));
            gcall_wide(
                c,
                PUSH_POPUP,
                &[pointer_field(engine, ENGINE_STATE_MANAGER), popup],
            )?;
        }
        6 => {
            let engine = c.lw(field(this, STATE_ENGINE));
            let selection = c.lw(field(item, WIDGET_SELECTION));
            let custom = c.lw(field(engine, ENGINE_CUSTOM));
            let vtable = c.lw(field(custom, CUSTOM_VTABLE));
            let entry = field(vtable, CUSTOM_NEXT_STATE_SLOT);
            let delta = c.lh(entry) as u32;
            let target = c.lw(entry.wrapping_add(VIRTUAL_FUNCTION)) as u32;
            let adjusted = sx((custom as u32).wrapping_add(delta));
            let next = gcall_wide(c, target, &[adjusted, this, selection])?;
            if next != 0 {
                let engine = c.lw(field(this, STATE_ENGINE));
                gcall_wide(
                    c,
                    SWITCH_STATE,
                    &[pointer_field(engine, ENGINE_STATE_MANAGER), next],
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

macro_rules! void_adapter {
    ($name:ident, $body:ident, [$($arg:literal),*]) => {
        fn $name(c: &mut Cpu) {
            let args = [$(abi::arg64(c, $arg)),*];
            let ra = c.g[RA][0];
            if $body(c, $(args[$arg]),*).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

void_adapter!(init_a, c_fe_state_bonus_material_init, [0]);

fn widget_created_a(c: &mut Cpu) {
    let menu = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if c_fe_state_bonus_material_on_widget_created(c, menu).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn widget_notify_a(c: &mut Cpu) {
    let result = fe_state_bonus_material_on_widget_notify(abi::arg64(c, 2));
    abi::set_ret(c, result);
    abi::ret(c);
}

fn video_ctor_a(c: &mut Cpu) {
    let (this, engine, owner, player) = (
        abi::arg64(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        abi::arg(c, 3) as u8,
    );
    let ra = c.g[RA][0];
    if let Ok(result) = c_fe_state_video_player_ctor(c, this, engine, owner, player) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

void_adapter!(set_movie_a, cfe_state_video_player_set_movie, [0, 1, 2]);

fn bonus_ctor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if let Ok(result) = c_fe_state_bonus_material_ctor_2(c, this) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

void_adapter!(bonus_dtor_a, c_fe_state_bonus_material_dtor, [0, 1]);
void_adapter!(activate_a, bonus_material_on_activate, [0]);
void_adapter!(widget_action_a, bonus_material_on_widget_action, [0, 1, 2]);

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0019_54d8, init_a, "cFEStateBonusMaterial_Init"),
    (
        0x0019_5540,
        widget_created_a,
        "cFEStateBonusMaterial_OnWidgetCreated",
    ),
    (
        0x0019_55b8,
        widget_notify_a,
        "cFEStateBonusMaterial_OnWidgetNotify",
    ),
    (VIDEO_CTOR, video_ctor_a, "cFEStateVideoPlayer_ctor"),
    (VIDEO_SET_MOVIE, set_movie_a, "cFEStateVideoPlayer_SetMovie"),
    (0x001d_e750, bonus_ctor_a, "cFEStateBonusMaterial_ctor_2"),
    (0x001d_e788, bonus_dtor_a, "cFEStateBonusMaterial_dtor"),
    (0x0019_55e0, activate_a, "cFEStateBonusMaterial_OnActivate"),
    (
        0x0019_5600,
        widget_action_a,
        "cFEStateBonusMaterial_OnWidgetAction",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f01c;
    const MAGIC: u32 = 0x6e11_0008;
    const BASE: u32 = DATA + 0x2c000;
    const SELF: u32 = BASE;
    const MENU: u32 = BASE + 0x400;
    const ENGINE: u32 = BASE + 0x800;
    const ENGINE2: u32 = BASE + 0x900;
    const CUSTOM: u32 = BASE + 0xa00;
    const TABLE: u32 = BASE + 0xc00;
    const POPUP: u32 = BASE + 0x1000;
    const TITLE: u32 = BASE + 0x1400;
    const MOVIE: u32 = BASE + 0x1500;
    const COUNT: u32 = BASE + 0x1800;
    const FLAGS: u32 = BASE + 0x1804;
    const HASH_INDEX: u32 = BASE + 0x1808;
    const UNWIND_AT: u32 = BASE + 0x180c;
    const SCREEN_ANSWER: u32 = BASE + 0x1810;
    const NEXT_ANSWER: u32 = BASE + 0x1818;
    const POPUP_ANSWER: u32 = BASE + 0x1820;
    const ALLOC_ANSWER: u32 = BASE + 0x1828;
    const RESULT: u32 = BASE + 0x1830;
    const HASH_ANSWERS: u32 = BASE + 0x1900;
    const HASH_NAMES_AFTER_CALL: u32 = BASE + 0x1940;
    const JOURNAL: u32 = BASE + 0x2000;
    const MUTATE_HASH: u32 = 1;
    const MUTATE_ENGINE: u32 = 2;
    const MUTATE_ACTION: u32 = 4;
    const FE_CUSTOM_VTABLE: u32 = 0x0046_d810;
    const BASE_CUSTOM_VTABLE: u32 = 0x0046_dd28;
    const FE_NEXT_STATE: u32 = 0x001a_16c0;
    const BASE_NEXT_STATE: u32 = 0x001e_1100;

    fn wide(seed: u32, value: u32) -> u64 {
        value as u64
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    // Keep every supplied argument in the journal, including unused allocator labels. Only
    // genuinely unconsumed trailing registers are omitted from fake_call's ABI comparison.
    // None of these interfaces consumes t0-t3 or f14-f15.
    fn record(c: &mut Cpu, target: u32, argc: usize) -> [u64; 4] {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let n = c.bus.read32(COUNT);
        assert!(n < 16);
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x30;
        c.bus.write32(at, target);
        for (i, value) in args.into_iter().enumerate() {
            if i < argc {
                c.bus.write64(at + 8 + i as u32 * 8, value);
            } else {
                c.g[A0 + i][0] = 0;
            }
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
        args
    }

    macro_rules! fake {
        ($name:ident, $previous:ident, $slot:path, $generated:path, $body:expr) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $generated);
                }
                ($body)(c);
            }
        };
    }

    fake!(
        hash,
        PREV_HASH,
        ee::s10::OVERRIDE_00317670,
        ee::s10::f_00317670__generated,
        |c: &mut Cpu| {
            record(c, STR_HASH, 1);
            let n = c.bus.read32(HASH_INDEX);
            c.bus.write32(HASH_INDEX, n + 1);
            c.g[V0][0] = c.bus.read64(HASH_ANSWERS + (n % 3) * 8);
            let flags = c.bus.read32(FLAGS);
            if flags & MUTATE_HASH != 0 {
                let next = c.bus.read32(HASH_NAMES_AFTER_CALL + (n % 3) * 4);
                c.bus.write32(MENU + WIDGET_NAME_HASH, next);
            }
            if flags & MUTATE_ENGINE != 0 {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
            }
        }
    );

    fake!(
        create_screen,
        PREV_CREATE_SCREEN,
        ee::s13::OVERRIDE_00397CC0,
        ee::s13::f_00397cc0__generated,
        |c: &mut Cpu| {
            record(c, CREATE_SCREEN, 4);
            c.g[V0][0] = c.bus.read64(SCREEN_ANSWER);
        }
    );

    fake!(
        start_screen,
        PREV_START_SCREEN,
        ee::s13::OVERRIDE_0039C870,
        ee::s13::f_0039c870__generated,
        |c: &mut Cpu| {
            record(c, START_SCREEN, 3);
        }
    );

    fn base_ctor(c: &mut Cpu, with_owner: bool) {
        let args = record(
            c,
            if with_owner {
                STATE_CTOR_WITH_OWNER
            } else {
                STATE_CTOR
            },
            if with_owner { 3 } else { 2 },
        );
        for offset in 0..0x280 {
            c.bus.write8((args[0] as u32).wrapping_add(offset), 0xa5);
        }
        c.bus.write32(field(args[0], STATE_ENGINE), args[1] as u32);
    }

    fake!(
        state_ctor,
        PREV_STATE_CTOR,
        ee::s13::OVERRIDE_0039E2A0,
        ee::s13::f_0039e2a0__generated,
        |c: &mut Cpu| base_ctor(c, false)
    );
    fake!(
        state_ctor_with_owner,
        PREV_STATE_CTOR_WITH_OWNER,
        ee::s13::OVERRIDE_0039E318,
        ee::s13::f_0039e318__generated,
        |c: &mut Cpu| base_ctor(c, true)
    );
    fake!(
        open_params,
        PREV_OPEN_PARAMS,
        ee::s06::OVERRIDE_00253390,
        ee::s06::f_00253390__generated,
        |c: &mut Cpu| {
            // The caller explicitly supplies the state kind even though this leaf ignores it.
            let args = record(c, INIT_OPEN_PARAMS, 2);
            for offset in (0..=0x20).step_by(4) {
                c.bus
                    .write32((args[0] as u32).wrapping_add(offset), 0xface_0000 | offset);
            }
        }
    );
    fake!(
        copy_string,
        PREV_COPY_STRING,
        ee::s15::OVERRIDE_004166F4,
        ee::s15::f_004166f4__generated,
        |c: &mut Cpu| {
            let args = record(c, STRCPY, 2);
            for i in 0..0x100 {
                let byte = c.bus.read8((args[1] as u32).wrapping_add(i));
                c.bus.write8((args[0] as u32).wrapping_add(i), byte);
                if byte == 0 {
                    return;
                }
            }
            panic!("unterminated fixture string");
        }
    );
    fake!(
        state_dtor,
        PREV_STATE_DTOR,
        ee::s13::OVERRIDE_0039E390,
        ee::s13::f_0039e390__generated,
        |c: &mut Cpu| {
            let args = record(c, STATE_DTOR, 2);
            let vtable = c.bus.read32(field(args[0], STATE_VTABLE));
            c.bus.write32(JOURNAL + 0x380, vtable);
        }
    );
    fake!(
        activate,
        PREV_ACTIVATE,
        ee::s13::OVERRIDE_0039E4C0,
        ee::s13::f_0039e4c0__generated,
        |c: &mut Cpu| {
            record(c, STATE_ACTIVATE, 1);
        }
    );
    fake!(
        allocate,
        PREV_ALLOCATE,
        ee::s10::OVERRIDE_00317D70,
        ee::s10::f_00317d70__generated,
        |c: &mut Cpu| {
            record(c, ALLOC, 4);
            if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
                c.bus.write8(SELF + STATE_PLAYER, 0x80);
            }
            c.g[V0][0] = c.bus.read64(ALLOC_ANSWER);
        }
    );
    fake!(
        video_ctor,
        PREV_VIDEO_CTOR,
        ee::s04::OVERRIDE_001D22F0,
        ee::s04::f_001d22f0__generated,
        |c: &mut Cpu| {
            record(c, VIDEO_CTOR, 4);
            if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
                c.bus.write32(MENU + WIDGET_SELECTION, 2);
                c.bus.write32(SELF + STATE_ENGINE, ENGINE);
            }
            c.g[V0][0] = c.bus.read64(POPUP_ANSWER);
        }
    );
    fake!(
        set_movie,
        PREV_SET_MOVIE,
        ee::s04::OVERRIDE_001D2598,
        ee::s04::f_001d2598__generated,
        |c: &mut Cpu| {
            record(c, VIDEO_SET_MOVIE, 3);
            if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
            }
        }
    );
    fake!(
        push_popup,
        PREV_PUSH_POPUP,
        ee::s13::OVERRIDE_0039F290,
        ee::s13::f_0039f290__generated,
        |c: &mut Cpu| {
            record(c, PUSH_POPUP, 2);
        }
    );
    fake!(
        switch_state,
        PREV_SWITCH_STATE,
        ee::s13::OVERRIDE_0039F400,
        ee::s13::f_0039f400__generated,
        |c: &mut Cpu| {
            record(c, SWITCH_STATE, 2);
        }
    );

    fn next_state(c: &mut Cpu, target: u32) {
        record(c, target, 3);
        if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
            c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
        }
        c.g[V0][0] = c.bus.read64(NEXT_ANSWER);
    }

    fake!(
        fe_next_state,
        PREV_FE_NEXT_STATE,
        ee::s03::OVERRIDE_001A16C0,
        ee::s03::f_001a16c0__generated,
        |c: &mut Cpu| next_state(c, FE_NEXT_STATE)
    );
    fake!(
        base_next_state,
        PREV_BASE_NEXT_STATE,
        ee::s04::OVERRIDE_001E1100,
        ee::s04::f_001e1100__generated,
        |c: &mut Cpu| next_state(c, BASE_NEXT_STATE)
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        macro_rules! hook {
            ($slot:path, $fake:ident, $previous:ident) => {
                fakes::hook(
                    ssx3_game_base::ports::named(stringify!($slot)),
                    $fake,
                    &$previous,
                );
            };
        }
        hook!(ee::s10::OVERRIDE_00317670, hash, PREV_HASH);
        hook!(
            ee::s13::OVERRIDE_00397CC0,
            create_screen,
            PREV_CREATE_SCREEN
        );
        hook!(ee::s13::OVERRIDE_0039C870, start_screen, PREV_START_SCREEN);
        hook!(ee::s13::OVERRIDE_0039E2A0, state_ctor, PREV_STATE_CTOR);
        hook!(
            ee::s13::OVERRIDE_0039E318,
            state_ctor_with_owner,
            PREV_STATE_CTOR_WITH_OWNER
        );
        hook!(ee::s06::OVERRIDE_00253390, open_params, PREV_OPEN_PARAMS);
        hook!(ee::s15::OVERRIDE_004166F4, copy_string, PREV_COPY_STRING);
        hook!(ee::s13::OVERRIDE_0039E390, state_dtor, PREV_STATE_DTOR);
        hook!(ee::s13::OVERRIDE_0039E4C0, activate, PREV_ACTIVATE);
        hook!(ee::s10::OVERRIDE_00317D70, allocate, PREV_ALLOCATE);
        hook!(ee::s04::OVERRIDE_001D22F0, video_ctor, PREV_VIDEO_CTOR);
        hook!(ee::s04::OVERRIDE_001D2598, set_movie, PREV_SET_MOVIE);
        hook!(ee::s13::OVERRIDE_0039F290, push_popup, PREV_PUSH_POPUP);
        hook!(ee::s13::OVERRIDE_0039F400, switch_state, PREV_SWITCH_STATE);
        hook!(
            ee::s03::OVERRIDE_001A16C0,
            fe_next_state,
            PREV_FE_NEXT_STATE
        );
        hook!(
            ee::s04::OVERRIDE_001E1100,
            base_next_state,
            PREV_BASE_NEXT_STATE
        );
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE);
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(ENGINE2 + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(CUSTOM + CUSTOM_VTABLE, TABLE);
        c.bus.write64(ALLOC_ANSWER, wide(seed, POPUP + 0x300));
        c.bus.write64(POPUP_ANSWER, wide(seed + 1, POPUP));
        for i in 0..3 {
            c.bus.write64(HASH_ANSWERS + i * 8, sx(0x8123_4000 + i));
            c.bus.write32(BONUS_CLIPS + i * 4, TITLE + i * 0x10);
        }
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed + 1, MENU);
        c.g[A2][0] = wide(seed + 2, ENGINE);
        c.g[A3][0] = wide(seed, 0x1234_56ff);
    }

    fn sometimes_unwind(c: &mut Cpu, seed: u32, calls: u32) {
        if seed % 5 == 4 {
            c.bus.write32(UNWIND_AT, seed / 5 % calls);
        }
    }

    fn save_result(c: &mut Cpu, body: GuestFn) {
        let ra = c.g[RA][0] as u32;
        body(c);
        if c.pc == ra {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    macro_rules! result_wrappers {
        ($old:ident, $new:ident, $generated:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                save_result(c, $generated);
            }
            fn $new(c: &mut Cpu) {
                save_result(c, $adapter);
            }
        };
    }

    // Null, ordinary and noncanonical-wide screens; a hash callback changes the engine,
    // which must already have been cached. Each call site can unwind.
    #[test]
    fn bonus_material_init_boundary() {
        fakes::boundary(ee::s02::f_001954d8__generated, init_a, 48, &|c, seed| {
            setup(c, seed, 0x0019_54d8);
            c.bus.write32(FLAGS, MUTATE_ENGINE);
            let screen = match seed % 4 {
                0 => 0,
                1 => POPUP as u64,
                2 => wide(1, POPUP),
                _ => 1u64 << 32,
            };
            c.bus.write64(SCREEN_ANSWER, screen);
            sometimes_unwind(c, seed, 3);
        });
    }

    // Each match, no match, all three matches after callbacks change the name, and a
    // noncanonical-wide hash result with the same low word (not equal to lw's signed result).
    #[test]
    fn bonus_material_widget_created_boundary() {
        fakes::boundary(
            ee::s02::f_00195540__generated,
            widget_created_a,
            60,
            &|c, seed| {
                setup(c, seed, 0x0019_5540);
                let mode = seed % 6;
                let name = if mode < 3 {
                    0x8123_4000 + mode
                } else {
                    0xfeed_beef
                };
                c.bus.write32(MENU + WIDGET_NAME_HASH, name);
                c.bus.write32(MENU + WIDGET_SELECTION, 0x1234_5678);
                if mode == 4 {
                    c.bus.write32(FLAGS, MUTATE_HASH);
                    c.bus.write32(MENU + WIDGET_NAME_HASH, 0x8123_4000);
                    for i in 0..3 {
                        c.bus
                            .write32(HASH_NAMES_AFTER_CALL + i * 4, 0x8123_4001 + i);
                    }
                } else if mode == 5 {
                    c.bus.write32(MENU + WIDGET_NAME_HASH, 0x8123_4000);
                    c.bus.write64(HASH_ANSWERS, 0x0000_0000_8123_4000);
                }
                sometimes_unwind(c, seed, 3);
            },
        );
    }

    result_wrappers!(
        old_notify,
        new_notify,
        ee::s02::f_001955b8__generated,
        widget_notify_a
    );

    // Both thresholds, negative/wide keys, and all small ignored keys; a leaf has no calls.
    #[test]
    fn bonus_material_widget_notify_boundary() {
        fakes::boundary_mapped(
            old_notify,
            new_notify,
            28,
            &|c, seed| {
                setup(c, seed, 0x0019_55b8);
                c.g[A2][0] = match seed % 14 {
                    12 => u64::MAX,
                    13 => 0x0000_0001_0000_0008,
                    key => key as u64,
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    result_wrappers!(
        old_video_ctor,
        new_video_ctor,
        ee::s04::f_001d22f0__generated,
        video_ctor_a
    );

    // Signed-byte player truncation, whole-register this/engine/owner, overwritten base
    // fields, and open-parameter writes extending through +0x20. Both calls can unwind.
    #[test]
    fn video_player_ctor_boundary() {
        fakes::boundary(old_video_ctor, new_video_ctor, 48, &|c, seed| {
            setup(c, seed, VIDEO_CTOR);
            c.g[A1][0] = wide(seed + 1, ENGINE);
            c.g[A2][0] = wide(seed + 2, MENU);
            c.g[A3][0] = wide(seed, [0, 0x7f, 0x80, 0xff][seed as usize % 4]);
            sometimes_unwind(c, seed, 2);
        });
    }

    // Optional source absent/present, empty/nonempty strings, wide source registers, and
    // an upper-only nonnull source. The first copy clobbers every volatile argument.
    #[test]
    fn video_player_set_movie_boundary() {
        fakes::boundary(
            ee::s04::f_001d2598__generated,
            set_movie_a,
            48,
            &|c, seed| {
                setup(c, seed, VIDEO_SET_MOVIE);
                for (base, len) in [(TITLE, seed % 31), (MOVIE, seed % 23)] {
                    for i in 0..len {
                        c.bus.write8(base + i, b'a' + (i % 26) as u8);
                    }
                    c.bus.write8(base + len, 0);
                }
                c.bus.write8(SELF + VIDEO_MOVIE, 0xa5);
                c.g[A1][0] = wide(seed + 1, TITLE);
                c.g[A2][0] = match seed % 4 {
                    0 => 0,
                    1 => wide(seed + 2, MOVIE),
                    2 => wide(seed + 1, MOVIE),
                    _ => 1u64 << 32,
                };
                sometimes_unwind(c, seed, 2);
            },
        );
    }

    result_wrappers!(
        old_bonus_ctor,
        new_bonus_ctor,
        ee::s04::f_001de750__generated,
        bonus_ctor_a
    );

    #[test]
    fn bonus_material_ctor_boundary() {
        fakes::boundary(old_bonus_ctor, new_bonus_ctor, 24, &|c, seed| {
            setup(c, seed, 0x001d_e750);
            sometimes_unwind(c, seed, 1);
        });
    }

    // The base destructor observes the new vtable and all 64 flag bits.
    #[test]
    fn bonus_material_dtor_boundary() {
        fakes::boundary(
            ee::s04::f_001de788__generated,
            bonus_dtor_a,
            24,
            &|c, seed| {
                setup(c, seed, 0x001d_e788);
                c.g[A1][0] = wide(seed, seed % 4);
                sometimes_unwind(c, seed, 1);
            },
        );
    }

    #[test]
    fn bonus_material_activate_boundary() {
        fakes::boundary(
            ee::s02::f_001955e0__generated,
            activate_a,
            24,
            &|c, seed| {
                setup(c, seed, 0x0019_55e0);
                sometimes_unwind(c, seed, 1);
            },
        );
    }

    // No item, ignored events below/above 5, wide events with low word 5/6, video popup,
    // and both actual next-state interface implementations with null/non-null/wide results.
    // Callbacks change the engine, item selection and player byte between their live loads.
    #[test]
    fn bonus_material_widget_action_boundary() {
        fakes::boundary(
            ee::s02::f_00195600__generated,
            widget_action_a,
            112,
            &|c, seed| {
                setup(c, seed, 0x0019_5600);
                let mode = seed % 14;
                c.bus.write8(SELF + STATE_PLAYER, (seed * 17) as u8);
                c.bus.write32(
                    MENU + WIDGET_SELECTION,
                    if (4..=9).contains(&mode) && seed % 2 != 0 {
                        0xffff_fffe
                    } else {
                        seed % 3
                    },
                );
                c.bus.write32(FLAGS, MUTATE_ACTION);
                c.g[A1][0] = if mode == 0 { 0 } else { wide(seed + 1, MENU) };
                c.g[A2][0] = match mode {
                    0..=3 => 5,
                    4..=9 => 6,
                    10 => 4,
                    11 => 7,
                    12 => 0x0000_0001_0000_0005,
                    _ => 0x0000_0001_0000_0006,
                };
                let (vtable, target) = if mode % 2 == 0 {
                    (FE_CUSTOM_VTABLE, FE_NEXT_STATE)
                } else {
                    (BASE_CUSTOM_VTABLE, BASE_NEXT_STATE)
                };
                // The fake implements the actual next-state slot. The synthetic image has hash
                // words in the real vtable, so its slot's target is written here.
                c.bus
                    .write32(vtable + CUSTOM_NEXT_STATE_SLOT + VIRTUAL_FUNCTION, target);
                for i in 0..0x38 {
                    let byte = c.bus.read8(vtable + i);
                    c.bus.write8(TABLE + i, byte);
                }
                let delta = [-0x20i16, 0, 0x18][seed as usize % 3];
                c.bus.write16(TABLE + CUSTOM_NEXT_STATE_SLOT, delta as u16);
                let answer = match mode {
                    4 | 5 => 0,
                    6 | 7 => wide(seed, POPUP),
                    _ => 1u64 << 32,
                };
                c.bus.write64(NEXT_ANSWER, answer);
                sometimes_unwind(c, seed, if mode <= 3 { 4 } else { 2 });
            },
        );
    }
}
